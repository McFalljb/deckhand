/**
 * Deckhand's guardrails (the optional `guardrails` extension, and the command gate of `shell`):
 * best-effort safety rails, not a sandbox. The hooks step back for another guardrails extension
 * (register below; lib/claims.ts).
 *
 * - Command rules are opt-in: with no config no command asks or is blocked. The user turns on
 *   named presets (destructive git, rm -rf, deploys, cluster/infra changes, alert silencing, SQL
 *   drops, ...) or adds their own regex rules, each with action `ask` or `block`, in
 *   <agent-dir>/extensions/guardrails/config.json and, per project, <cwd>/.pi/guardrails.json.
 *   The project file is tighten-only: it can add rules and raise `ask` to `block`, never turn off
 *   or weaken what the global file enabled (a repo or an agent could write it). `ask` confirms
 *   with a UI; without one (print/json mode, subagent children) it blocks. Bad config warns once
 *   and keeps the valid rules.
 * - Read-only sessions (always on) change files only in their scratch folder, and only with `bash`:
 *   `write` and `edit` are refused. Each `bash` command runs confined by the operating system where
 *   it can be (lib/confine.ts); the text guard (lib/shell-scanner.ts) then only answers early for
 *   commands that act elsewhere. Where it can't, the text guard alone refuses mutating commands.
 * - Gives every session (pi tabs and subagent children, writers too) a private scratch folder
 *   (makeScratch, 0700). Its shells get it as DECKHAND_SCRATCH and TMPDIR (scratchPrefix for bash,
 *   scratchEnv for bash_bg and monitor).
 * - Redacts secret-shaped strings from tool output before the model sees it (always on).
 * - Sibling tool calls in one message (lib/tool-batch.ts, always on, even when the rules step back):
 *   a read that races a sibling bash creating its file waits and reads again; a subagent whose cwd a
 *   running sibling bash names is held back; an oversized subagent input has long briefs moved to files.
 *
 * checkCommand() is the one command gate; extensions/shell calls it for its background tools.
 *
 * Entry point: extensions/guardrails/index.ts (read-only when PI_KIT_READONLY=1).
 *
 * Pattern matching on shell text (the command rules, and the text guard where nothing confines the
 * command) is bypassable (aliases, scripts, eval, base64). For a real boundary run pi in a container or VM; see pi's docs/security.md and docs/containerization.md.
 * Commands the user types with `!` go through user_bash, not tool_call, and are not gated.
 */

import { chmodSync, closeSync, constants, fstatSync, lstatSync, lutimesSync, mkdirSync, openSync, readSync, readdirSync, rmSync } from "node:fs";
import os from "node:os";
import path from "node:path";
// Type-only import, so the pure functions here load under plain node for test/unit.test.ts.
import type { ExtensionAPI, ExtensionContext, ToolCallEvent, ToolResultEvent } from "@earendil-works/pi-coding-agent";
import { CAPS_CLAIM, CAPS_QUERY, GUARDRAILS_CAP, loadedCommands, parseClaim } from "./claims.ts";
import { type Confine, confinement, READ_ONLY_HINT, realScratch, shellQuote } from "./confine.ts";
import { isMutatingCommand, mutatingReason } from "./shell-scanner.ts";
import { registerToolBatch } from "./tool-batch.ts";

export { isMutatingCommand, mutatingReason };

// Opt-in presets: name -> [pattern, why], each matched against the whole bash command.
// None is on unless the user's config enables it (e.g. "enable": {"force-push": "ask"}).
export const PRESETS: Record<string, [RegExp, string][]> = {
	"rm-rf": [[/\brm\b(?=[^|;&]*\s(?:-[a-zA-Z]*[rR]|--recursive))(?=[^|;&]*\s(?:-[a-zA-Z]*f|--force))/, "recursive force delete"]],
	"force-push": [[/\bgit\b[^|;&]*\bpush\b[^|;&]*(?:\s--force(?:-with-lease)?\b|\s-[a-zA-Z]*f\b|\s\+\S)/, "force push"]],
	"push-main": [[/\bgit\b[^|;&]*\bpush\b[^|;&]*\b(?:main|master)\b/, "push to main/master (a merge to main may be a production deploy)"]],
	"pr-merge": [[/\bgh\s+pr\s+merge\b/, "merge a pull request (may deploy)"]],
	"git-destructive": [
		[/\bgit\b[^|;&]*\bstash\s+(?:drop|pop|clear)\b/, "drops or pops a stash"],
		[/\bgit\b[^|;&]*\breset\s+[^|;&]*--hard\b/, "hard reset discards changes"],
		[/\bgit\b[^|;&]*\bclean\s+-[a-zA-Z]*f/, "git clean deletes untracked files"],
		[/\bgit\b[^|;&]*\bbranch\s+[^|;&]*-D\b/, "force-deletes a branch"],
		[/\bgit\b[^|;&]*\b(?:checkout|restore)\s+(?:--\s+)?\.(?:\s|$)/, "discards working-tree changes"],
		[/\bgit\b[^|;&]*\bworktree\s+remove\b[^|;&]*--force\b/, "force-removes a worktree"],
	],
	kubernetes: [[/\bkubectl\b[^|;&]*\b(?:delete|apply|replace|patch|scale|drain|cordon|edit|rollout\s+(?:restart|undo)|set\s+image)\b/, "changes a cluster"]],
	helm: [[/\bhelm\s+(?:install|upgrade|uninstall|rollback|delete)\b/, "changes a Helm release"]],
	terraform: [[/\b(?:terraform|tofu)\s+(?:apply|destroy|import|state\s+rm)\b/, "changes infrastructure"]],
	docker: [[/\bdocker\b[^|;&]*\b(?:down|rm|rmi|prune|kill)\b/, "removes containers, images or volumes"]],
	systemctl: [[/\bsystemctl\s+(?:restart|stop|disable|kill)\b/, "restarts or stops a service"]],
	deploy: [[/(?:^|[;&|]\s*)(?:\S*\/)?deploy[\w.-]*(?:\s|$)|\b(?:make|just|npm\s+run|pnpm|yarn)\s+deploy\b/, "runs a deploy"]],
	alerts: [[/\b(?:amtool\s+silence|api\/v[12]\/silences?|alerts?\s+ack)\b/i, "silences or acknowledges alerts"]],
	"sql-destructive": [[/\b(?:drop|truncate)\s+(?:table|database|schema)\b|\bdelete\s+from\b/i, "destructive SQL"]],
	"raw-disk": [[/\b(?:mkfs|dd\s+if=)/, "writes raw disks"]],
	"npm-publish": [[/\b(?:npm|pnpm|yarn)\s+publish\b/, "publishes a package"]],
	"curl-pipe-sh": [[/\bcurl\b[^|]*\|\s*(?:ba|z)?sh\b/, "pipes a download into a shell"]],
	// ssh and sudo have no preset: they prompted on every remote or root command and blocked
	// headless children outright. Remote and root work is governed by AGENTS.md instead.
};

export type Action = "ask" | "block";
/** One active command rule; `source` says where it was turned on (shown by /guardrails). */
export interface Rule {
	name: string;
	pattern: RegExp;
	reason: string;
	action: Action;
	source: string;
	/** A user-written rule (not a preset): tested only against the first MAX_TESTED chars. */
	custom?: boolean;
}

type Setting = Action | "off";
const SETTINGS = new Set(["ask", "block", "off"]);
interface CustomRule {
	pattern: RegExp;
	reason: string;
	action: Setting;
}
/** One parsed config file. */
export interface Layer {
	source: string;
	/** A project file: may add rules or raise ask to block, never turn off or weaken earlier layers. */
	tightenOnly?: boolean;
	enable: Record<string, Setting>;
	rules: [string, CustomRule][];
}

/**
 * Parses one config file. Every problem becomes a warning and only the bad entry is skipped;
 * invalid JSON (or a non-object) yields no layer and an `error` instead.
 *
 * {"enable": {"<preset>" | "all": "ask" | "block" | "off"},
 *  "rules": [{"name"?, "pattern", "reason"?, "action"?: "ask" | "block" | "off", "flags"?}]}
 */
export function parseConfig(text: string, source: string): { layer?: Layer; error?: string; warnings: string[] } {
	const warnings: string[] = [];
	const warn = (m: string) => warnings.push(`${source}: ${m}`);
	let raw: unknown;
	try {
		raw = JSON.parse(text);
	} catch (e) {
		return { error: `invalid JSON (${(e as Error).message})`, warnings };
	}
	if (!raw || typeof raw !== "object" || Array.isArray(raw)) return { error: "expected a JSON object", warnings };
	const obj = raw as Record<string, unknown>;
	for (const k of Object.keys(obj)) if (k !== "enable" && k !== "rules" && !k.startsWith("//")) warn(`unknown key "${k}" ignored (expected "enable" and "rules")`);
	const layer: Layer = { source, enable: {}, rules: [] };

	if (obj.enable !== undefined) {
		if (!obj.enable || typeof obj.enable !== "object" || Array.isArray(obj.enable)) warn(`"enable" must be an object like {"force-push": "ask"}; ignored`);
		else
			for (const [name, v] of Object.entries(obj.enable as Record<string, unknown>)) {
				if (name !== "all" && !Object.hasOwn(PRESETS, name)) warn(`unknown preset "${name}" ignored (presets: ${Object.keys(PRESETS).join(", ")})`);
				else if (typeof v !== "string" || !SETTINGS.has(v)) warn(`preset "${name}": action must be "ask", "block" or "off"; ignored`);
				else layer.enable[name] = v as Setting;
			}
	}

	if (obj.rules !== undefined) {
		if (!Array.isArray(obj.rules)) warn(`"rules" must be an array; ignored`);
		else
			obj.rules.forEach((r: unknown, i: number) => {
				const at = `rule ${i + 1}`;
				if (!r || typeof r !== "object" || Array.isArray(r)) return warn(`${at}: must be an object; skipped`);
				const { name, pattern, reason, action = "ask", flags = "" } = r as Record<string, unknown>;
				const label = typeof name === "string" && name ? `rule "${name}"` : at;
				if (typeof pattern !== "string" || !pattern) return warn(`${label}: "pattern" must be a non-empty string; skipped`);
				if (typeof action !== "string" || !SETTINGS.has(action)) return warn(`${label}: action must be "ask", "block" or "off"; skipped`);
				if (typeof flags !== "string") return warn(`${label}: "flags" must be a string; skipped`);
				if (reason !== undefined && typeof reason !== "string") return warn(`${label}: "reason" must be a string; skipped`);
				let re: RegExp;
				try {
					// g and y make test() stateful; drop them.
					re = new RegExp(pattern, flags.replace(/[gy]/g, ""));
				} catch (e) {
					return warn(`${label}: bad regex (${(e as Error).message}); skipped, the other rules still apply`);
				}
				const key = typeof name === "string" && name ? name : `${source}#${i + 1}`;
				layer.rules.push([key, { pattern: re, reason: (reason as string | undefined) || `matches /${pattern}/`, action: action as Setting }]);
			});
	}
	return { layer, warnings };
}

const RANK: Record<Setting, number> = { off: 0, ask: 1, block: 2 };

/**
 * Active rules from layers in order (global, then project). For a preset, the last layer that sets
 * it (by name, else through "all") wins, and a custom rule replaces an earlier one of the same
 * name ("off" removes it). A tightenOnly layer may only add or raise ask to block: an entry that
 * would turn off or weaken a preset or rule from a trusted layer (or swap a rule's pattern) is
 * ignored, and the layer gets one warning listing them, pushed to `warnings`.
 */
export function mergeLayers(layers: Layer[], warnings: string[] = []): Rule[] {
	const ignored = new Map<Layer, string[]>();
	const ignore = (l: Layer, what: string) => ignored.set(l, [...(ignored.get(l) ?? []), what]);

	const rules: Rule[] = [];
	for (const [name, patterns] of Object.entries(PRESETS)) {
		let set: Setting = "off";
		let source = "";
		for (const l of layers) {
			const named = l.enable[name];
			const v = named ?? l.enable.all;
			if (!v) continue;
			if (l.tightenOnly && RANK[v] < RANK[set]) {
				// Through "all" only "off" is worth a warning; "all": "ask" just leaves block presets at block.
				if (named || v === "off") ignore(l, `"${name}": "${v}"`);
				continue;
			}
			[set, source] = [v, l.source];
		}
		if (set !== "off") for (const [pattern, reason] of patterns) rules.push({ name, pattern, reason, action: set, source });
	}

	const custom = new Map<string, Rule>();
	const trusted = new Map<string, Rule>(); // custom rules as the trusted (non-tightenOnly) layers left them
	for (const l of layers) {
		for (const [name, r] of l.rules) {
			const t = trusted.get(name);
			if (l.tightenOnly && t && (r.action === "off" || RANK[r.action] < RANK[t.action] || r.pattern.source !== t.pattern.source || r.pattern.flags !== t.pattern.flags)) {
				ignore(l, `rule "${name}"`);
				continue;
			}
			custom.delete(name);
			if (r.action !== "off") custom.set(name, { name, pattern: r.pattern, reason: r.reason, action: r.action, source: l.source, custom: true });
		}
		if (!l.tightenOnly) {
			trusted.clear();
			for (const [k, v] of custom) trusted.set(k, v);
		}
	}

	for (const [l, what] of ignored) {
		warnings.push(`${l.source}: ignored ${what.join(", ")}: a project file can add rules or raise "ask" to "block", but not turn off or weaken the global config`);
	}
	return [...rules, ...custom.values()];
}

function agentDir(): string {
	const e = process.env.PI_CODING_AGENT_DIR;
	if (!e) return path.join(os.homedir(), ".pi", "agent");
	return e === "~" ? os.homedir() : e.startsWith("~/") ? path.join(os.homedir(), e.slice(2)) : e;
}

/** The config files, in merge order: global, then the project's (relative to the session cwd; tighten-only). */
export function configPaths(cwd: string): string[] {
	return [path.join(agentDir(), "extensions", "guardrails", "config.json"), path.join(cwd, ".pi", "guardrails.json")];
}

export const MAX_CONFIG = 64 * 1024;

/**
 * Reads a config file without ever blocking or reading without bound: opens it non-blocking (a
 * FIFO would otherwise wait for a writer), then reads only a regular file of at most MAX_CONFIG
 * bytes. undefined text means the file does not exist.
 */
function readConfig(f: string): { text?: string; error?: string } {
	let fd: number;
	try {
		fd = openSync(f, constants.O_RDONLY | (constants.O_NONBLOCK ?? 0));
	} catch (e) {
		const code = (e as NodeJS.ErrnoException).code;
		return code === "ENOENT" || code === "ENOTDIR" ? {} : { error: `cannot read (${(e as Error).message})` };
	}
	try {
		const st = fstatSync(fd);
		if (!st.isFile()) return { error: "not a regular file" };
		if (st.size > MAX_CONFIG) return { error: `larger than ${MAX_CONFIG / 1024} KB` };
		const buf = Buffer.alloc(MAX_CONFIG + 1);
		let n = 0;
		for (let r; n < buf.length && (r = readSync(fd, buf, n, buf.length - n, n)) > 0; ) n += r;
		if (n > MAX_CONFIG) return { error: `larger than ${MAX_CONFIG / 1024} KB` };
		return { text: buf.subarray(0, n).toString("utf8") };
	} catch (e) {
		return { error: `cannot read (${(e as Error).message})` };
	} finally {
		closeSync(fd);
	}
}

// Parsed files by path, re-parsed only when the text changes, so an edit applies to the next command.
const parsed = new Map<string, { text: string; layer?: Layer; error?: string; warnings: string[] }>();
// The last layer each path parsed to, kept while the file is unreadable or half-written.
const lastGood = new Map<string, Layer>();

/**
 * Reads and merges the config files. A missing file is no layer. A file that cannot be read or
 * parsed keeps that path's last good rules for this process (or none) and warns. Never throws.
 */
export function loadRules(files: string[]): { rules: Rule[]; warnings: string[] } {
	const layers: Layer[] = [];
	const warnings: string[] = [];
	for (const [i, f] of files.entries()) {
		const { text, error: readError } = readConfig(f);
		let layer: Layer | undefined;
		let error = readError;
		if (text === undefined && !readError) {
			lastGood.delete(f); // deleted on purpose: its rules go
			continue;
		}
		if (text !== undefined) {
			let p = parsed.get(f);
			if (!p || p.text !== text) parsed.set(f, (p = { text, ...parseConfig(text, f) }));
			warnings.push(...p.warnings);
			layer = p.layer;
			error = p.error;
			if (layer) lastGood.set(f, layer);
		}
		if (error) {
			layer = lastGood.get(f);
			warnings.push(`${f}: ${error}; ${layer ? "keeping its last good rules until it is fixed" : "none of its rules apply until it is fixed"}`);
		}
		// Every file after the first (global) one is a project file: tighten-only.
		if (layer) layers.push({ ...layer, tightenOnly: i > 0 });
	}
	return { rules: mergeLayers(layers, warnings), warnings };
}

// Warnings shown and still current: each is shown once while it persists, and again if it comes
// back after a load without it.
let warned = new Set<string>();
/** Shows new config warnings from a full, current list: a UI notice, or stderr without a UI. */
export function warnOnce(warnings: string[], ctx: Pick<ExtensionContext, "hasUI" | "ui">): void {
	for (const w of new Set(warnings)) {
		if (warned.has(w)) continue;
		if (ctx.hasUI) ctx.ui.notify(`Deckhand guardrails: ${w}`, "warning");
		else console.error(`Deckhand guardrails: ${w}`);
	}
	warned = new Set(warnings);
}

// Read-only mutation checking lives in lib/shell-scanner.ts (mutatingReason / isMutatingCommand).

/** Whether `p` (relative to `cwd`) is a background shell output file (extensions/shell). */
export function isShellLog(p: string, cwd: string): boolean {
	const rel = path.relative(os.tmpdir(), path.resolve(cwd, p));
	return /^pi-shell-[^/\\]+[/\\][^/\\]+\.log$/.test(rel);
}

// High-confidence token shapes, applied to every tool result.
const TOKEN_PATTERNS: [RegExp, string][] = [
	[/-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----/g, "[REDACTED PRIVATE KEY]"],
	[/\bAKIA[0-9A-Z]{16}\b/g, "[REDACTED]"],
	[/\bgh[pousr]_[A-Za-z0-9]{36,}\b|\bgithub_pat_[A-Za-z0-9_]{40,}\b/g, "[REDACTED]"],
	[/\bsk-(?:ant-|proj-)?[A-Za-z0-9_-]{20,}/g, "[REDACTED]"],
	[/\bxox[abprs]-[A-Za-z0-9-]{10,}/g, "[REDACTED]"],
	[/\bAIza[0-9A-Za-z_-]{35}\b/g, "[REDACTED]"],
	[/\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}/g, "[REDACTED JWT]"],
	[/(\b[a-z][a-z0-9+.-]*:\/\/[^:/\s@]+:)([^@\s]+)(@)/g, "$1[REDACTED]$3"],
];
// key=value secrets: only for bash output, since applying it to source files would corrupt edits.
const ASSIGNMENT: [RegExp, string] = [
	/((?:password|passwd|secret|token|api[_-]?key|access[_-]?key|auth)["']?\s*[:=]\s*["']?)([A-Za-z0-9_\-+/=.]{12,})/gi,
	"$1[REDACTED]",
];

export function redact(s: string, assignments: boolean): string {
	let out = s;
	for (const [r, rep] of TOKEN_PATTERNS) out = out.replace(r, rep);
	if (assignments) out = out.replace(ASSIGNMENT[0], ASSIGNMENT[1]);
	return out;
}

export const MAX_TESTED = 64 * 1024;

// A refusal for writing a file (a redirect, or a command the scratch folder allows), which the
// scratch folder may answer.
const SCRATCH_WRITE_REASON = /^(?:redirects |tee writes |(?:mkdir|rm|cp|touch)$)/;
const SCRATCH_HINT = 'write scratch files under $DECKHAND_SCRATCH (absolute paths, e.g. > "$DECKHAND_SCRATCH/out.txt")';
const NO_FILE_TOOLS = "This is a read-only session; file changes are not allowed. Write scratch files with bash, under $DECKHAND_SCRATCH.";
// How a program reports a write the system refused (macOS; bwrap; Node and npm).
const WRITE_DENIED = /Operation not permitted|Read-only file system|\b(?:EPERM|EROFS)\b/;
const SCRATCH_MAX_AGE_MS = 7 * 86400_000;

/**
 * Pure verdict for one shell command against the active rules: a block reason, or the reasons it
 * needs confirmation. Read-only sessions block mutating commands whatever the rules say, except
 * writes under `scratch` (the session's scratch folder, makeScratch); `confined`: the command will
 * run with its writes limited to it, so local ones are not refused here.
 */
export function commandVerdict(cmd: string, readonly: boolean, rules: Rule[] = [], scratch?: string, confined = false): { block?: string; confirm: string[] } {
	if (readonly) {
		const reason = mutatingReason(cmd, { scratch, confined });
		if (reason) {
			const clean = redact(reason, true).replace(/[\u0000-\u001f\u007f]/g, " ").replace(/\s+/g, " ").trim();
			const clipped = clean.length > 80 ? `${clean.slice(0, 79)}…` : clean;
			const hint = scratch && SCRATCH_WRITE_REASON.test(reason) ? ` ${SCRATCH_HINT}` : "";
			return { block: `Read-only session: mutating commands are not allowed. (${clipped})${hint}`, confirm: [] };
		}
	}
	// User regexes see at most the first MAX_TESTED chars, so a slow pattern cannot stall on a huge command.
	const head = cmd.length > MAX_TESTED ? cmd.slice(0, MAX_TESTED) : cmd;
	const hits = rules.filter((r) => r.pattern.test(r.custom ? head : cmd));
	const blocked = hits.filter((r) => r.action === "block").map((r) => r.reason);
	if (blocked.length) return { block: `Blocked by a guardrails rule (${blocked.join("; ")}). Report it to the orchestrator or ask the user instead.`, confirm: [] };
	return { confirm: hits.map((r) => r.reason) };
}

/**
 * The gate every shell command goes through (the `bash` tool here, and the kit's background shell
 * tools in extensions/shell). Returns a block reason, or undefined when the command may run.
 * Rules come from the config files (configPaths), read again for each command.
 */
export async function checkCommand(cmd: string, readonly: boolean, ctx: Pick<ExtensionContext, "hasUI" | "ui" | "cwd">, scratch?: string, confined = false): Promise<string | undefined> {
	const { rules, warnings } = loadRules(configPaths(ctx.cwd));
	warnOnce(warnings, ctx);
	const v = commandVerdict(cmd, readonly, rules, scratch, confined);
	if (v.block) return v.block;
	if (v.confirm.length === 0) return undefined;
	const why = v.confirm.join("; ");
	if (!ctx.hasUI) return `Needs user approval (${why}), and no UI is available. Report it to the orchestrator instead.`;
	const ok = await ctx.ui.confirm("Allow this command?", `${cmd}\n\nReason: ${why}`);
	return ok ? undefined : `User declined: ${why}`;
}

/** Text for /guardrails: the files read, the active rules and where each came from. */
export function describeRules(files: string[], rules: Rule[], warnings: string[], readonly: boolean): string {
	const out = [`Guardrails config (global, then project; the project file can only add or tighten): ${files.join(", ")}`];
	if (readonly) out.push("Read-only session: files can be changed only in its scratch folder ($DECKHAND_SCRATCH); mutating commands are blocked.");
	if (rules.length === 0) out.push("No command rules are on: no command asks or is blocked.");
	else for (const r of rules) out.push(`- ${r.action} ${r.name}: ${r.reason} [${r.source}]`);
	if (warnings.length) out.push("Warnings:", ...warnings.map((w) => `- ${w}`));
	out.push(`Presets: ${Object.keys(PRESETS).join(", ")} (or "all"). Example: {"enable": {"force-push": "ask"}}`);
	return out.join("\n");
}

// The kit's background shell tools (extensions/shell). They gate their own commands with
// checkCommand; here they are blocked outright in read-only sessions and get bash-level redaction.
const SHELL_TOOLS = new Set(["bash_bg", "monitor", "shell_stop", "shell_list", "wake_later", "bg_shell", "bg_control"]);

/** The marker redact() puts in place of a secret ("[REDACTED]", "[REDACTED JWT]", …). */
const MARKER = /\[REDACTED(?: [A-Z ]+)?\]/;

/**
 * Why a write or edit must not run: it would put a redaction marker this session's redaction made
 * into a file, destroying the real value it hid (the model read the file through redaction and
 * writes it back). undefined: fine.
 */
export function markerWrite(toolName: string, input: unknown, redactedHere: boolean): string | undefined {
	if (!redactedHere || (toolName !== "write" && toolName !== "edit")) return undefined;
	const { path: _p, ...rest } = (input ?? {}) as Record<string, unknown>;
	let text: string;
	try {
		text = JSON.stringify(rest) ?? "";
	} catch {
		return undefined;
	}
	if (!MARKER.test(text)) return undefined;
	return "This would write a [REDACTED] marker into the file. Guardrails hid a secret from you when you read it, so writing the marker back would destroy the real value. Leave that part of the file as it is (edit only around it), or ask the user to change it.";
}

// The scratch folder is also its shells' TMPDIR, where programs make Unix sockets, whose whole path
// must fit in 104 bytes. macOS's own $TMPDIR (49) with a session id under it leaves no room: a long
// one gives way to /tmp.
export const SCRATCH_TMP_MAX = 40;
// (the symbol: tests lift the limit, so that none of their folders is made among the user's in /tmp)
const tmpMax = (): number => (globalThis as any)[Symbol.for("test.deckhand.scratchTmpMax")] ?? SCRATCH_TMP_MAX;
export const scratchTmp = (tmp = os.tmpdir(), max = tmpMax()): string => (tmp.length > max ? "/tmp" : tmp);
/** The folder in `tmp` that holds the sessions' scratch folders; users share /tmp, so there it names the user. */
export const scratchRoot = (tmp: string, uid = process.getuid?.()): string => path.join(tmp, tmp === "/tmp" ? `deckhand-scratch-${uid}` : "deckhand-scratch");

/**
 * Makes a session's private scratch folder, `<session-id>` in scratchRoot(tmp), both levels mode
 * 0700, real directories this user (`uid`) owns; a looser mode is tightened. Then
 * removes this user's other session folders there not changed for 7 days (a symlink entry is left
 * alone, and removal never follows one; a live session refreshes its folder's time with each
 * command, keepScratch). undefined: it could not be made safely.
 */
export function makeScratch(sessionId: string, tmp = scratchTmp(), uid = process.getuid?.()): string | undefined {
	const id = sessionId.replace(/[^A-Za-z0-9_-]/g, "_").slice(0, 128) || `pid-${process.pid}`;
	const root = scratchRoot(tmp, uid);
	try {
		for (const d of [root, path.join(root, id)]) {
			try {
				mkdirSync(d, { mode: 0o700 });
			} catch (e) {
				if ((e as NodeJS.ErrnoException).code !== "EEXIST") throw e;
			}
			const st = lstatSync(d);
			if (!st.isDirectory() || st.uid !== uid) return undefined;
			chmodSync(d, 0o700);
		}
	} catch {
		return undefined;
	}
	let names: string[] = [];
	try { names = readdirSync(root); } catch {}
	for (const name of names) {
		if (name === id) continue;
		const d = path.join(root, name);
		try {
			const st = lstatSync(d);
			if (st.isDirectory() && st.uid === uid && Date.now() - st.mtimeMs > SCRATCH_MAX_AGE_MS) rmSync(d, { recursive: true, force: true });
		} catch {} // pruning is best effort, one folder at a time
	}
	return path.join(root, id);
}

/**
 * Before a session's command: refreshes its scratch folder's time (so another session's
 * prune leaves it), or makes it again when it is gone. Returns the folder (or the old path if it
 * could not be made: the scanner then refuses writes there).
 */
function keepScratch(scratch: string): string {
	const now = new Date();
	try {
		lutimesSync(scratch, now, now);
		return scratch;
	} catch (e) {
		if ((e as NodeJS.ErrnoException).code !== "ENOENT") return scratch;
	}
	return makeScratch(path.basename(scratch), path.dirname(path.dirname(scratch))) ?? scratch;
}

/** The session's scratch folder (made if needed) as its background shells' environment; {} when it could not be made. */
export function scratchEnv(sessionId: string | undefined): Record<string, string> {
	const dir = makeScratch(sessionId ?? "");
	return dir ? { DECKHAND_SCRATCH: keepScratch(dir), TMPDIR: dir } : {};
}

/**
 * The same for a `bash` call, put before its command on the same line. Not in process.env: one
 * process may host several child sessions, each with its own folder, and pi and pi-subagents find
 * their shared files through its TMPDIR. TMPDIR only where the folder exists (a bash tool may run
 * its commands on another machine).
 */
function scratchPrefix(dir: string): string {
	const q = shellQuote(dir);
	return `export DECKHAND_SCRATCH=${q}; [ ! -d ${q} ] || export TMPDIR=${q}; `;
}

type GuardOptions = {
	forceReadOnly?: boolean;
	current?: () => boolean;
	builtin?: () => boolean;
	checked?(id: string, command: string): void;
};
export function guardrails(readonly: boolean, opts: GuardOptions = {}): (pi: ExtensionAPI) => void {
	return (pi) => register(pi, readonly, opts);
}

function register(pi: ExtensionAPI, readonly: boolean, { forceReadOnly, current, builtin: wrappedBuiltin, checked }: GuardOptions): void {
	let retired = false;
	pi.on("session_shutdown", () => { retired = true; });
	// First, so a read it runs again is redacted by the tool_result hook below.
	registerToolBatch(pi);
	// Why this copy stepped back ("" = it acts). Another guardrails extension's hooks would run next
	// to ours (pi runs every copy's), asking twice for one command: one that claims GUARDRAILS_CAP
	// (then or later). Another /guardrails alone leaves ours on.
	let yielded = "";
	let told = false; // the step-back notice was shown
	let redactedHere = false; // this session's redaction hid something (markerWrite)
	let scratch: string | undefined; // makeScratch's folder
	let confine: Confine | undefined; // how a read-only session's commands are limited to it (lib/confine.ts)
	let confineAsked = false;
	const confinedCalls = new Set<string>(); // running ones, by tool call id

	/** Rewrites a command to run confined to the scratch folder, when it can. Finds out how at the first one, and says once when it can't. */
	const confinedTo = (ctx: ExtensionContext): ((command: string) => string) | undefined => {
		if (!readonly) return undefined;
		const real = scratch && realScratch(scratch);
		let builtin = false;
		try { builtin = wrappedBuiltin?.() || pi.getAllTools().find((t) => t.name === "bash")?.sourceInfo?.source === "builtin"; } catch {}
		if (!confineAsked) {
			confineAsked = true;
			confine = real && builtin ? confinement(real) : undefined;
			if (!confine) {
				const note = "Deckhand guardrails: this read-only session's commands can't be confined by the operating system here; they are checked by their text instead, which is best effort.";
				if (ctx.hasUI) ctx.ui.notify(note, "warning");
				else console.error(note);
			}
		}
		const how = confine;
		return how && real && builtin ? (command) => how(command, real) : undefined;
	};
	pi.events.on(CAPS_CLAIM, (c) => {
		const claim = parseClaim(c);
		if (claim?.capability === GUARDRAILS_CAP) yielded ||= `${claim.owner} provides guardrails`;
	});
	const standing = () => !yielded;

	// /guardrails: at session_start, and only when no other copy is loaded (pi would name two
	// `/guardrails:1` and `/guardrails:2`; lib/claims.ts).
	let registered = false;
	const registerCommand = () => {
		registered = true;
		if (loadedCommands(pi, ["guardrails"]).size) return;
		pi.registerCommand("guardrails", {
			description: "Show the active guardrails command rules and where they come from",
			handler: async (_args, ctx) => {
				if (!standing()) return ctx.ui.notify(`Deckhand's guardrails stepped back: ${yielded}.`, "info");
				const files = configPaths(ctx.cwd);
				const { rules, warnings } = loadRules(files);
				ctx.ui.notify(describeRules(files, rules, warnings, readonly), warnings.length ? "warning" : "info");
			},
		});
	};

	// Show config problems at startup, not only at the first command.
	pi.on("session_start", (_e, ctx) => {
		scratch = makeScratch(String(ctx.sessionManager?.getSessionId?.() ?? ""));
		pi.events.emit(CAPS_QUERY, { from: "deckhand", capabilities: [GUARDRAILS_CAP] });
		const stands = standing();
		if (!registered) registerCommand();
		if (stands) return warnOnce(loadRules(configPaths(ctx.cwd)).warnings, ctx);
		if (told) return;
		told = true;
		try {
			if (ctx.hasUI) ctx.ui.notify(`Deckhand's guardrails stepped back: ${yielded}.`, "info");
		} catch {}
	});

	pi.on("tool_call", async (event, ctx) => {
		if (scratch && event.toolName === "bash") scratch = keepScratch(scratch);
		// Decided once, before the gate may wait for the user: a command checked as a confined one runs
		// confined, whatever is claimed or restarted meanwhile.
		const stands = standing();
		// Not next to another guardrails extension, whose rules would then judge our prefix too.
		const ours = event.toolName === "bash" && (stands || forceReadOnly);
		const dir = ours ? scratch : undefined;
		const confined = ours ? confinedTo(ctx) : undefined; // only with a dir
		const input = event.input as { command?: unknown };
		const command = input?.command, session = ctx.sessionManager?.getSessionId?.();
		const real = confined && dir ? realScratch(dir) : undefined;
		const wrapped = confined?.(String(command ?? ""));
		const blocked = await gate(event, ctx, stands, confined !== undefined);
		const lostWrapper = confined && dir && (!real || real !== realScratch(dir) || (current && (dir !== scratch || !confinedTo(ctx))));
		if (retired || current?.() === false || session !== ctx.sessionManager?.getSessionId?.() || event.input !== input || input?.command !== command || lostWrapper) {
			return { block: true, reason: "The command or its session changed while it was being checked. Try again." };
		}
		if (!blocked && dir) {
			if (confined) confinedCalls.add(event.toolCallId);
			// npm (npx) can't run without a cache it may write
			input.command = scratchPrefix(dir) + (confined ? `export npm_config_cache="$DECKHAND_SCRATCH/.npm"; ${wrapped}` : String(command ?? "")); // pi runs this copy; the transcript keeps the agent's
		}
		if (ours && !blocked) checked?.(event.toolCallId, String(input.command));
		return blocked;
	});

	async function gate(event: ToolCallEvent, ctx: ExtensionContext, stands: boolean, confined: boolean): Promise<{ block: true; reason: string } | undefined> {
		// Forced read-only entry points (extensions/guardrails/readonly.ts for read-only subagents)
		// never yield read-only blocking to an ambient non-readonly guardrails extension.
		if (forceReadOnly && readonly) {
			if (event.toolName === "edit" || event.toolName === "write") {
				return { block: true, reason: NO_FILE_TOOLS };
			}
			if (SHELL_TOOLS.has(event.toolName)) {
				return { block: true, reason: "This is a read-only session; background shell tools are not allowed." };
			}
		}
		if (!stands) {
			if (forceReadOnly && readonly && event.toolName === "bash") {
				const v = commandVerdict(String((event.input as { command?: unknown }).command ?? ""), true, [], scratch, confined);
				if (v.block) return { block: true, reason: v.block };
			}
			return undefined;
		}
		const marker = markerWrite(event.toolName, event.input, redactedHere);
		if (marker) return { block: true, reason: marker };
		if (readonly && (event.toolName === "edit" || event.toolName === "write")) {
			return { block: true, reason: NO_FILE_TOOLS };
		}
		if (readonly && SHELL_TOOLS.has(event.toolName)) {
			return { block: true, reason: "This is a read-only session; background shell tools are not allowed." };
		}

		if (event.toolName !== "bash") return undefined;
		const reason = await checkCommand(String((event.input as { command?: unknown }).command ?? ""), readonly, ctx, scratch, confined);
		return reason ? { block: true, reason } : undefined;
	}

	pi.on("tool_result", async (event, ctx) => {
		// The system's refusal does not say why: tell the agent.
		if (confinedCalls.delete(event.toolCallId) && event.content.some((part) => part.type === "text" && WRITE_DENIED.test(part.text))) {
			event.content = [...event.content, { type: "text", text: `[${READ_ONLY_HINT}]` }];
			return (await redactResult(event, ctx)) ?? { content: event.content, structuredContent: event.structuredContent };
		}
		return redactResult(event, ctx);
	});

	async function redactResult(event: ToolResultEvent, ctx: ExtensionContext) {
		if (!standing()) return undefined;
		// Shell output files hold raw command output, so reading one is redacted like bash output.
		const p = (event.input as { path?: unknown }).path;
		const assignments = event.toolName === "bash" || SHELL_TOOLS.has(event.toolName) || (event.toolName === "read" && typeof p === "string" && isShellLog(p, ctx.cwd));
		let changed = false;
		const content = event.content.map((part) => {
			if (part.type !== "text") return part;
			const t = redact(part.text, assignments);
			if (t !== part.text) changed = true;
			return { ...part, text: t };
		});
		if (!changed) return undefined;
		redactedHere = true;
		// Replacing content without structuredContent would drop it; redact it too.
		const structuredContent =
			event.structuredContent === undefined ? undefined : JSON.parse(redact(JSON.stringify(event.structuredContent), assignments));
		return { content, structuredContent };
	}
}
