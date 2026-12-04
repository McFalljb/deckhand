/**
 * Deckhand's guardrails (the optional `guardrails` extension, and the command gate of `shell`), from
 * pi-kit's extensions/guardrails/core.ts: best-effort safety rails, not a sandbox. Same config
 * files, presets and PI_KIT_READONLY as pi-kit's, so a user's rules apply to either copy.
 * Differences: warnings say "Deckhand guardrails", and the hooks step back for another guardrails
 * extension (register below; lib/claims.ts).
 *
 * - Command rules are opt-in: with no config no command asks or is blocked. The user turns on
 *   named presets (destructive git, rm -rf, deploys, cluster/infra changes, alert silencing, SQL
 *   drops, ...) or adds their own regex rules, each with action `ask` or `block`, in
 *   <agent-dir>/extensions/guardrails/config.json and, per project, <cwd>/.pi/guardrails.json.
 *   The project file is tighten-only: it can add rules and raise `ask` to `block`, never turn off
 *   or weaken what the global file enabled (a repo or an agent could write it). `ask` confirms
 *   with a UI; without one (print/json mode, subagent children) it blocks. Bad config warns once
 *   and keeps the valid rules.
 * - In read-only sessions blocks file edits and mutating bash commands (always on).
 * - Redacts secret-shaped strings from tool output before the model sees it (always on).
 *
 * checkCommand() is the one command gate; extensions/shell calls it for its background tools.
 *
 * Entry point: extensions/guardrails/index.ts (read-only when PI_KIT_READONLY=1).
 *
 * Pattern matching on shell text is bypassable (aliases, scripts, eval, base64). For a real
 * boundary run pi in a container or VM; see pi's docs/security.md and docs/containerization.md.
 * Commands the user types with `!` go through user_bash, not tool_call, and are not gated.
 */

import { closeSync, constants, existsSync, fstatSync, openSync, readSync } from "node:fs";
import os from "node:os";
import path from "node:path";
// Type-only import, so the pure functions here load under plain node for test/unit.test.ts.
import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";
import { CAPS_CLAIM, CAPS_QUERY, commandPaths, GUARDRAILS_CAP, loadedCommands, parseClaim } from "./claims.ts";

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

// Read-only command scanner (PI_KIT_READONLY=1 / read-only subagents and jobs).
//
// Scope: catches accidental mutation by a well-behaved agent; this is NOT a sandbox.
// Interpreters (`python3 -c`, `node -e`, `ruby -e`, script files) can write files and are
// allowed, as before. Anything the scanner cannot parse with confidence (unbalanced quotes,
// unterminated heredoc or substitution, excessive nesting, or non-literal shell-wrapper
// command strings) fails closed as mutating.
const MAX_SCAN_DEPTH = 32;

const MUTATING_COMMANDS = new Set([
	"sudo",
	"doas",
	"rm",
	"mv",
	"cp",
	"chmod",
	"chown",
	"touch",
	"mkdir",
	"tee",
	"rmdir",
	"ln",
	"truncate",
	"dd",
	"install",
	"rsync",
	"trash",
]);

const GIT_GLOBAL_ARG_OPTS = new Set(["-C", "-c", "--git-dir", "--work-tree", "--namespace", "--config-env", "--super-prefix", "--attr-source"]);
const GIT_MUTATING_REMOTE = new Set(["add", "remove", "rm", "rename", "set-url", "prune", "update", "set-head", "set-branches"]);

const firstNonFlag = (args: string[]): string | undefined => args.find((a) => !a.startsWith("-"));
const firstGitNotesAction = (args: string[]): string | undefined => {
	for (let i = 0; i < args.length; i++) {
		const a = args[i];
		if (a === "--ref") {
			i++;
			continue;
		}
		if (a.startsWith("-")) continue;
		return a;
	}
	return undefined;
};

const isMutatingGitApply = (args: string[]): boolean => {
	let hasDryRun = false;
	for (const a of args) {
		if (a === "--") break;
		if (a === "--apply") return true;
		if (a === "--check" || a === "--stat" || a === "--numstat" || a === "--summary") hasDryRun = true;
	}
	return !hasDryRun;
};

const isMutatingGitTag = (args: string[]): boolean => {
	if (args.length === 0) return false;
	let hasListing = false;
	for (const a of args) {
		if (a === "--") break;
		if (!a.startsWith("-") || a === "-") continue;
		if (a.startsWith("--")) {
			const name = a.includes("=") ? a.slice(0, a.indexOf("=")) : a;
			if (name === "--delete" || name === "--annotate" || name === "--sign" || name === "--local-user" || name === "--force" || name === "--message" || name === "--file" || name === "--edit" || name === "--create-reflog") {
				return true;
			}
			if (name === "--list" || name === "--contains" || name === "--no-contains" || name === "--points-at" || name === "--merged" || name === "--no-merged" || name === "--sort" || name === "--format" || name === "--verify") {
				hasListing = true;
			}
			continue;
		}
		for (let j = 1; j < a.length; j++) {
			const c = a[j];
			if (c === "d" || c === "a" || c === "s" || c === "u" || c === "f" || c === "m" || c === "F" || c === "e") return true;
			if (c === "l" || c === "v") hasListing = true;
			if (c === "n") {
				hasListing = true;
				break; // digits may follow -n (e.g. -n5)
			}
		}
	}
	return !hasListing;
};

const isMutatingGitBranch = (args: string[]): boolean => {
	if (args.length === 0) return false;
	let hasListing = false;
	for (const a of args) {
		if (a === "--") break;
		if (!a.startsWith("-") || a === "-") continue;
		if (a.startsWith("--")) {
			const name = a.includes("=") ? a.slice(0, a.indexOf("=")) : a;
			if (name === "--delete" || name === "--move" || name === "--copy" || name === "--force" || name === "--set-upstream-to" || name === "--unset-upstream" || name === "--edit-description" || name === "--track" || name === "--no-track" || name === "--create-reflog") {
				return true;
			}
			if (name === "--all" || name === "--remotes" || name === "--list" || name === "--verbose" || name === "--show-current" || name === "--contains" || name === "--no-contains" || name === "--merged" || name === "--no-merged" || name === "--format" || name === "--sort" || name === "--points-at") {
				hasListing = true;
			}
			continue;
		}
		for (let j = 1; j < a.length; j++) {
			const c = a[j];
			if (c === "d" || c === "D" || c === "m" || c === "M" || c === "c" || c === "C" || c === "f" || c === "u" || c === "t") return true;
			if (c === "a" || c === "r" || c === "l" || c === "v") hasListing = true;
		}
	}
	return !hasListing;
};

const isMutatingGitConfig = (args: string[]): boolean => {
	let hasRead = false;
	for (const a of args) {
		if (a === "--") break;
		if (a === "--unset" || a === "--unset-all" || a === "--add" || a === "--replace-all" || a === "--remove-section" || a === "--rename-section" || a === "-e" || a === "--edit") {
			return true;
		}
		if (a === "-l" || a === "--list" || a === "--get" || a.startsWith("--get-")) hasRead = true;
	}
	return !hasRead;
};

// Every git subcommand that can mutate the repository or working tree; every other subcommand
// (merge-base, diff, log, show, status, fetch, rev-parse, ...) is treated as read-only.
const GIT_MUTATING: Record<string, true | ((args: string[]) => boolean)> = {
	commit: true,
	push: true,
	pull: true,
	merge: true,
	rebase: true,
	reset: true,
	checkout: true,
	switch: true,
	restore: true,
	am: true,
	"cherry-pick": true,
	revert: true,
	clean: true,
	gc: true,
	prune: true,
	add: true,
	rm: true,
	mv: true,
	init: true,
	clone: true,
	"update-ref": true,
	"update-index": true,
	"write-tree": true,
	"commit-tree": true,
	"filter-branch": true,
	replace: true,
	apply: isMutatingGitApply,
	stash: (args) => args[0] !== "list" && args[0] !== "show",
	tag: isMutatingGitTag,
	branch: isMutatingGitBranch,
	worktree: (args) => args[0] !== "list",
	submodule: (args) => {
		const sub = firstNonFlag(args);
		return sub !== "status" && sub !== "summary";
	},
	bisect: (args) => args[0] !== "log" && args[0] !== "view",
	reflog: (args) => args[0] === "expire" || args[0] === "delete",
	notes: (args) => {
		const sub = firstGitNotesAction(args);
		return sub !== "list" && sub !== "show";
	},
	config: isMutatingGitConfig,
	remote: (args) => GIT_MUTATING_REMOTE.has(firstNonFlag(args) ?? ""),
};

function isMutatingGit(args: string[]): boolean {
	let i = 0;
	while (i < args.length) {
		const a = args[i];
		if (!a.startsWith("-")) break;
		if (a === "--") return false;
		if (GIT_GLOBAL_ARG_OPTS.has(a)) {
			i += 2;
			continue;
		}
		i++;
	}
	if (i >= args.length) return false;
	const sub = args[i];
	if (!Object.hasOwn(GIT_MUTATING, sub)) return false;
	const rule = GIT_MUTATING[sub];
	return rule === true ? true : rule(args.slice(i + 1));
}

function isMutatingSed(args: string[]): boolean {
	for (let i = 0; i < args.length; i++) {
		const a = args[i];
		if (a === "--") break;
		if (a === "--in-place" || a.startsWith("--in-place=")) return true;
		if (a === "--expression" || a === "--file") {
			i++;
			continue;
		}
		if (a.startsWith("--") || !a.startsWith("-") || a.length === 1) continue;
		for (let j = 1; j < a.length; j++) {
			const c = a[j];
			if (c === "i") return true;
			if (c === "e" || c === "f") {
				if (j === a.length - 1) i++;
				break;
			}
		}
	}
	return false;
}

function isMutatingPerl(args: string[]): boolean {
	let sawEval = false;
	for (let i = 0; i < args.length; i++) {
		const a = args[i];
		if (a === "--") break;
		if (!a.startsWith("-") || a === "-") {
			if (!sawEval) break;
			continue;
		}
		if (a.startsWith("--")) continue;
		for (let j = 1; j < a.length; j++) {
			const c = a[j];
			if (c === "i") return true;
			if (c === "e" || c === "E") {
				sawEval = true;
				if (j === a.length - 1) i++;
				break;
			}
			if (c === "I" || c === "M" || c === "m" || c === "d" || c === "C" || c === "F" || c === "l" || c === "0") {
				if (c === "I" && j === a.length - 1) i++;
				break;
			}
		}
	}
	return false;
}

function isMutatingAwk(args: string[]): boolean {
	for (let i = 0; i < args.length; i++) {
		const a = args[i];
		if (a === "--" || !a.startsWith("-") || a === "-") break;
		if (a === "-i" || a === "--include") {
			if (/^inplace(?:\.awk)?$/.test(args[i + 1] ?? "")) return true;
			i++;
			continue;
		}
		if (a.startsWith("-i") && /^inplace(?:\.awk)?$/.test(a.slice(2))) return true;
		if (a.startsWith("--include=") && /^inplace(?:\.awk)?$/.test(a.slice("--include=".length))) return true;
		if (a === "-f" || a === "--file" || a === "-e" || a === "--source" || a === "-F" || a === "--field-separator" || a === "-v" || a === "--assign" || a === "-E" || a === "--exec" || a === "-l" || a === "--load") {
			i++;
		}
	}
	return false;
}

const FIND_ONE_ARG_TESTS = new Set([
	"-name", "-iname", "-path", "-ipath", "-wholename", "-iwholename",
	"-regex", "-iregex", "-lname", "-ilname", "-type", "-xtype",
	"-maxdepth", "-mindepth", "-user", "-group", "-uid", "-gid",
	"-perm", "-size", "-mtime", "-atime", "-ctime", "-mmin", "-amin", "-cmin",
	"-newer", "-anewer", "-cnewer", "-samefile", "-inum", "-links",
	"-fstype", "-printf", "-context", "-regextype", "-files0-from",
]);

function isMutatingFind(args: Word[], depth: number): boolean {
	for (let i = 0; i < args.length; i++) {
		const a = args[i].text;
		if (a === "-delete" || a === "-fls" || a === "-fprint" || a === "-fprint0" || a === "-fprintf") return true;
		if (a === "-exec" || a === "-execdir" || a === "-ok" || a === "-okdir") {
			const sub: Word[] = [];
			i++;
			while (i < args.length && args[i].text !== ";" && args[i].text !== "+") {
				sub.push(args[i]);
				i++;
			}
			if (sub.length === 0 || depth + 1 > MAX_SCAN_DEPTH) return true;
			if (isMutatingSimpleCommand(sub, depth + 1)) return true;
			continue;
		}
		if (FIND_ONE_ARG_TESTS.has(a)) i++;
	}
	return false;
}

const XARGS_ARG_SHORT = new Set(["a", "d", "E", "I", "J", "L", "n", "P", "R", "S", "s"]);
const XARGS_ARG_LONG = new Set(["--arg-file", "--delimiter", "--eof", "--replace", "--max-lines", "--max-args", "--max-procs", "--max-chars", "--process-slot-var"]);
const SSH_ARG_OPTS = new Set(["B", "b", "c", "D", "E", "e", "F", "I", "i", "J", "L", "l", "m", "O", "o", "p", "P", "Q", "R", "S", "W", "w"]);
const SHELL_WRAPPERS = new Set(["bash", "sh", "zsh", "dash", "ksh"]);
const LEADING_KEYWORDS = new Set(["!", "if", "then", "elif", "else", "do", "while", "until", "coproc"]);

interface Word {
	text: string;
	hasExpansion: boolean;
	quoted: boolean;
	isAssignment: boolean;
}

interface PendingHeredoc {
	delim: string;
	stripTabs: boolean;
	quoted: boolean;
}

const baseName = (s: string): string => {
	const slash = s.lastIndexOf("/");
	return slash >= 0 ? s.slice(slash + 1) : s;
};

const skipSimpleOpts = (words: Word[], idx: number, argOpts?: Set<string>): number => {
	while (idx < words.length && words[idx].text.startsWith("-")) {
		const a = words[idx].text;
		if (a === "--") return idx + 1;
		idx += argOpts?.has(a) ? 2 : 1;
	}
	return idx;
};

const NICE_ARG_OPTS = new Set(["-n", "--adjustment"]);
const TIMEOUT_ARG_OPTS = new Set(["-k", "--kill-after", "-s", "--signal"]);
const STDBUF_ARG_OPTS = new Set(["-i", "--input", "-o", "--output", "-e", "--error"]);
const EXEC_ARG_OPTS = new Set(["-a"]);
const ENV_ARG_OPTS = new Set(["-u", "--unset", "-C", "--chdir", "-P", "-a", "--argv0"]);

function isMutatingSimpleCommand(words: Word[], depth: number): boolean {
	let idx = 0;
	while (idx < words.length && words[idx].isAssignment) idx++;
	if (idx >= words.length) return false;

	// Strip transparent command wrappers in order.
	while (idx < words.length) {
		const cmd = baseName(words[idx].text);
		if (cmd === "env") {
			idx++;
			while (idx < words.length) {
				const a = words[idx].text;
				if (a === "--") {
					idx++;
					break;
				}
				if (a === "-") {
					idx++;
					continue;
				}
				if (a === "-S" || a === "--split-string") {
					const next = words[idx + 1];
					if (!next || next.hasExpansion || scanShell(next.text, depth + 1)) return true;
					idx += 2;
					continue;
				}
				if (a.startsWith("-S") && a.length > 2) {
					if (words[idx].hasExpansion || scanShell(a.slice(2), depth + 1)) return true;
					idx++;
					continue;
				}
				if (a.startsWith("--split-string=")) {
					if (words[idx].hasExpansion || scanShell(a.slice("--split-string=".length), depth + 1)) return true;
					idx++;
					continue;
				}
				if (ENV_ARG_OPTS.has(a)) {
					idx += 2;
					continue;
				}
				if (a.startsWith("-")) {
					idx++;
					continue;
				}
				break;
			}
			while (idx < words.length && /^[A-Za-z_][A-Za-z0-9_]*=/.test(words[idx].text)) idx++;
			if (idx >= words.length) return false;
			continue;
		}
		if (cmd === "command") {
			idx++;
			while (idx < words.length && words[idx].text.startsWith("-")) {
				const a = words[idx].text;
				if (a === "--") {
					idx++;
					break;
				}
				if (!a.startsWith("--") && (a.includes("v") || a.includes("V"))) return false;
				idx++;
			}
			if (idx >= words.length) return false;
			continue;
		}
		if (cmd === "builtin" || cmd === "nohup") {
			idx++;
			if (idx < words.length && words[idx].text === "--") idx++;
			if (idx >= words.length) return false;
			continue;
		}
		if (cmd === "nice") {
			idx = skipSimpleOpts(words, idx + 1, NICE_ARG_OPTS);
			if (idx >= words.length) return false;
			continue;
		}
		if (cmd === "time") {
			idx++;
			while (idx < words.length && words[idx].text.startsWith("-")) {
				const a = words[idx].text;
				if (a === "--") {
					idx++;
					break;
				}
				if (a === "-o" || a === "--output" || a.startsWith("--output=") || (!a.startsWith("--") && a.includes("o"))) return true;
				idx += a === "-f" || a === "--format" ? 2 : 1;
			}
			if (idx >= words.length) return false;
			continue;
		}
		if (cmd === "timeout") {
			idx = skipSimpleOpts(words, idx + 1, TIMEOUT_ARG_OPTS) + 1; // +1 skips <duration>
			if (idx >= words.length) return false;
			continue;
		}
		if (cmd === "stdbuf") {
			idx = skipSimpleOpts(words, idx + 1, STDBUF_ARG_OPTS);
			if (idx >= words.length) return false;
			continue;
		}
		if (cmd === "exec") {
			idx = skipSimpleOpts(words, idx + 1, EXEC_ARG_OPTS);
			if (idx >= words.length) return false;
			continue;
		}
		if (cmd === "xargs") {
			idx++;
			while (idx < words.length && words[idx].text.startsWith("-") && words[idx].text.length > 1) {
				const a = words[idx].text;
				if (a === "--") {
					idx++;
					break;
				}
				if (a.startsWith("--")) {
					idx += !a.includes("=") && XARGS_ARG_LONG.has(a) ? 2 : 1;
					continue;
				}
				let tookNext = false;
				for (let j = 1; j < a.length; j++) {
					if (XARGS_ARG_SHORT.has(a[j])) {
						if (j === a.length - 1) tookNext = true;
						break;
					}
				}
				idx += tookNext ? 2 : 1;
			}
			if (idx >= words.length) return false;
			continue;
		}
		break;
	}

	const cmd = baseName(words[idx].text);
	const args = words.slice(idx + 1);
	if (MUTATING_COMMANDS.has(cmd)) return true;
	if (cmd === "git") return isMutatingGit(args.map((w) => w.text));
	if (cmd === "sed" || cmd === "gsed") return isMutatingSed(args.map((w) => w.text));
	if (cmd === "perl") return isMutatingPerl(args.map((w) => w.text));
	if (cmd === "find" || cmd === "gfind") return isMutatingFind(args, depth);
	if (cmd === "awk" || cmd === "gawk" || cmd === "nawk" || cmd === "mawk") return isMutatingAwk(args.map((w) => w.text));

	if (SHELL_WRAPPERS.has(cmd)) {
		let hasC = false;
		let i = 0;
		for (; i < args.length; i++) {
			const a = args[i].text;
			if (a === "--") {
				i++;
				break;
			}
			if (a === "-o" || a === "+o" || a === "--rcfile" || a === "--init-file") {
				i++;
				continue;
			}
			if (a.startsWith("--")) continue;
			if ((a.startsWith("-") || a.startsWith("+")) && a.length > 1) {
				if (a.startsWith("-") && a.slice(1).includes("c")) hasC = true;
				continue;
			}
			break;
		}
		if (!hasC) return false;
		const cmdWord = args[i];
		if (!cmdWord || cmdWord.hasExpansion) return true;
		return scanShell(cmdWord.text, depth + 1);
	}

	if (cmd === "eval") {
		let start = 0;
		if (start < args.length && args[start].text === "--") start++;
		const rest = args.slice(start);
		if (rest.length === 0) return false;
		if (rest.some((w) => w.hasExpansion)) return true;
		return scanShell(rest.map((w) => w.text).join(" "), depth + 1);
	}

	if (cmd === "ssh") {
		let i = 0;
		while (i < args.length && args[i].text.startsWith("-") && args[i].text.length > 1) {
			const a = args[i].text;
			if (a === "--") {
				i++;
				break;
			}
			let tookNext = false;
			for (let j = 1; j < a.length; j++) {
				if (SSH_ARG_OPTS.has(a[j])) {
					if (j === a.length - 1) tookNext = true;
					break;
				}
			}
			i += tookNext ? 2 : 1;
		}
		// Skip destination ([user@]host); any remaining args run on the remote shell.
		const remote = args.slice(i + 1);
		if (remote.length === 0) return false;
		if (remote.some((w) => w.hasExpansion)) return true;
		return scanShell(remote.map((w) => w.text).join(" "), depth + 1);
	}

	return false;
}

const isVarStart = (ch: string): boolean => /[A-Za-z_@*#?$!0-9-]/.test(ch);
const isWordBreak = (ch: string): boolean => ch === " " || ch === "\t" || ch === "\r" || ch === "\n" || ch === "|" || ch === "&" || ch === ";" || ch === "<" || ch === ">" || ch === "(" || ch === ")";

function scanShell(src: string, depth = 0, mode: "command" | "heredoc" = "command"): boolean {
	if (depth > MAX_SCAN_DEPTH) return true;
	let i = 0;
	const heredocs: PendingHeredoc[] = [];

	const skipHoriz = (): boolean => {
		while (i < src.length) {
			const ch = src[i];
			if (ch === " " || ch === "\t" || ch === "\r") {
				i++;
				continue;
			}
			if (ch === "\\") {
				if (i + 1 >= src.length) return true; // dangling trailing backslash
				if (src[i + 1] === "\n") {
					i += 2;
					continue;
				}
			}
			break;
		}
		return false;
	};

	const consumeSingleQuote = (): string | undefined => {
		i++; // opening '
		const end = src.indexOf("'", i);
		if (end < 0) return undefined;
		const body = src.slice(i, end);
		i = end + 1;
		return body;
	};

	const consumeAnsiCQuote = (): string | undefined => {
		i += 2; // $'
		let out = "";
		while (i < src.length) {
			const ch = src[i];
			if (ch === "'") {
				i++;
				return out;
			}
			if (ch === "\\") {
				if (i + 1 >= src.length) return undefined;
				const n = src[i + 1];
				out += n === "n" ? "\n" : n === "t" ? "\t" : n === "r" ? "\r" : n;
				i += 2;
				continue;
			}
			out += ch;
			i++;
		}
		return undefined;
	};

	const consumeBacktick = (inDoubleQuotes: boolean, d: number): boolean => {
		if (d + 1 > MAX_SCAN_DEPTH) return true;
		i++; // opening `
		let body = "";
		while (i < src.length) {
			const ch = src[i];
			if (ch === "`") {
				i++;
				return scanShell(body, d + 1);
			}
			if (ch === "\\") {
				if (i + 1 >= src.length) return true;
				const n = src[i + 1];
				if (n === "$" || n === "`" || n === "\\" || (inDoubleQuotes && n === '"')) {
					body += n;
				} else {
					body += "\\" + n;
				}
				i += 2;
				continue;
			}
			body += ch;
			i++;
		}
		return true; // unterminated backtick
	};

	const consumeDoubleQuote = (d: number): { text: string; hasExpansion: boolean; mutating: boolean } => {
		i++; // opening "
		let text = "";
		let hasExpansion = false;
		while (i < src.length) {
			const ch = src[i];
			if (ch === '"') {
				i++;
				return { text, hasExpansion, mutating: false };
			}
			if (ch === "\\") {
				if (i + 1 >= src.length) return { text, hasExpansion, mutating: true };
				const n = src[i + 1];
				if (n === "\n") {
					i += 2;
					continue;
				}
				if (n === '"' || n === "\\" || n === "$" || n === "`") {
					text += n;
				} else {
					text += "\\" + n;
				}
				i += 2;
				continue;
			}
			if (ch === "$") {
				if (src[i + 1] === "(" && src[i + 2] === "(") {
					hasExpansion = true;
					if (consumeDoubleParen(3, d)) return { text, hasExpansion, mutating: true };
					continue;
				}
				if (src[i + 1] === "(") {
					hasExpansion = true;
					if (consumeCmdSubst(d)) return { text, hasExpansion, mutating: true };
					continue;
				}
				if (src[i + 1] === "{") {
					hasExpansion = true;
					if (consumeParamExpansion(d)) return { text, hasExpansion, mutating: true };
					continue;
				}
				if (i + 1 < src.length && isVarStart(src[i + 1])) {
					hasExpansion = true;
					text += "$" + src[i + 1];
					i += 2;
					continue;
				}
				text += "$";
				i++;
				continue;
			}
			if (ch === "`") {
				hasExpansion = true;
				if (consumeBacktick(true, d)) return { text, hasExpansion, mutating: true };
				continue;
			}
			const start = i;
			while (i < src.length && src[i] !== '"' && src[i] !== "\\" && src[i] !== "$" && src[i] !== "`") i++;
			text += src.slice(start, i);
		}
		return { text, hasExpansion, mutating: true }; // unterminated double quote
	};

	const consumeParamExpansion = (d: number): boolean => {
		if (d + 1 > MAX_SCAN_DEPTH) return true;
		i += 2; // ${
		let braces = 1;
		while (i < src.length && braces > 0) {
			const ch = src[i];
			if (ch === "\\") {
				if (i + 1 >= src.length) return true;
				i += 2;
			} else if (ch === "'") {
				if (consumeSingleQuote() === undefined) return true;
			} else if (ch === '"') {
				if (consumeDoubleQuote(d + 1).mutating) return true;
			} else if (ch === "$" && src[i + 1] === "(" && src[i + 2] === "(") {
				if (consumeDoubleParen(3, d + 1)) return true;
			} else if (ch === "$" && src[i + 1] === "(") {
				if (consumeCmdSubst(d + 1)) return true;
			} else if (ch === "`") {
				if (consumeBacktick(false, d + 1)) return true;
			} else if (ch === "{") {
				braces++;
				i++;
			} else if (ch === "}") {
				braces--;
				i++;
			} else {
				i++;
			}
		}
		return braces !== 0;
	};

	const consumeDoubleParen = (advance: number, d: number): boolean => {
		if (d + 1 > MAX_SCAN_DEPTH) return true;
		i += advance; // (( or $((
		let parens = 0;
		while (i < src.length) {
			if (parens === 0 && src[i] === ")" && src[i + 1] === ")") {
				i += 2;
				return false;
			}
			const ch = src[i];
			if (ch === "\\") {
				if (i + 1 >= src.length) return true;
				i += 2;
			} else if (ch === "'") {
				if (consumeSingleQuote() === undefined) return true;
			} else if (ch === '"') {
				if (consumeDoubleQuote(d + 1).mutating) return true;
			} else if (ch === "$" && src[i + 1] === "(" && src[i + 2] === "(") {
				if (consumeDoubleParen(3, d + 1)) return true;
			} else if (ch === "$" && src[i + 1] === "(") {
				if (consumeCmdSubst(d + 1)) return true;
			} else if (ch === "$" && src[i + 1] === "{") {
				if (consumeParamExpansion(d + 1)) return true;
			} else if (ch === "`") {
				if (consumeBacktick(false, d + 1)) return true;
			} else if (ch === "(") {
				parens++;
				i++;
			} else if (ch === ")") {
				if (parens === 0) return true;
				parens--;
				i++;
			} else {
				i++;
			}
		}
		return true;
	};

	const consumeCmdSubst = (d: number): boolean => {
		if (d + 1 > MAX_SCAN_DEPTH) return true;
		i += 2; // $(
		return parseList(")", d + 1, []).mutating;
	};

	const consumeHeredocs = (queue: PendingHeredoc[], d: number): boolean => {
		const pending = queue.splice(0);
		for (const hd of pending) {
			let body = "";
			let closed = false;
			while (i < src.length) {
				const nl = src.indexOf("\n", i);
				const lineEnd = nl < 0 ? src.length : nl;
				const line = src.slice(i, lineEnd);
				i = nl < 0 ? src.length : nl + 1;
				const check = hd.stripTabs ? line.replace(/^\t+/, "") : line;
				if (check === hd.delim) {
					closed = true;
					break;
				}
				body += line + "\n";
			}
			if (!closed) return true; // unterminated heredoc
			if (!hd.quoted && scanShell(body, d + 1, "heredoc")) return true;
		}
		return false;
	};

	const readWord = (d: number): { word?: Word; mutating: boolean } => {
		let text = "";
		let hasExpansion = false;
		let quoted = false;
		let started = false;
		let isAssignment = false;
		let eqPos = -1;

		while (i < src.length) {
			const ch = src[i];
			if (ch === "(" && isAssignment && i === eqPos + 1) {
				// Array literal assignment: arr=(a b c)
				i++;
				while (i < src.length) {
					if (skipHoriz()) return { mutating: true };
					if (i >= src.length) return { mutating: true };
					if (src[i] === ")") {
						i++;
						break;
					}
					if (src[i] === "\n") {
						i++;
						continue;
					}
					if (src[i] === "#") {
						const nl = src.indexOf("\n", i);
						i = nl < 0 ? src.length : nl;
						continue;
					}
					const elem = readWord(d);
					if (elem.mutating) return { mutating: true };
					if (!elem.word) return { mutating: true };
				}
				continue;
			}
			if (isWordBreak(ch)) break;
			started = true;
			if (ch === "'") {
				quoted = true;
				const s = consumeSingleQuote();
				if (s === undefined) return { mutating: true };
				text += s;
			} else if (ch === '"') {
				quoted = true;
				const r = consumeDoubleQuote(d);
				if (r.mutating) return { mutating: true };
				text += r.text;
				if (r.hasExpansion) hasExpansion = true;
			} else if (ch === "\\") {
				if (i + 1 >= src.length) return { mutating: true };
				if (src[i + 1] === "\n") {
					i += 2;
					continue;
				}
				quoted = true;
				text += src[i + 1];
				i += 2;
			} else if (ch === "$" && src[i + 1] === "'") {
				quoted = true;
				const s = consumeAnsiCQuote();
				if (s === undefined) return { mutating: true };
				text += s;
			} else if (ch === "$" && src[i + 1] === '"') {
				quoted = true;
				i++; // skip $
				const r = consumeDoubleQuote(d);
				if (r.mutating) return { mutating: true };
				text += r.text;
				if (r.hasExpansion) hasExpansion = true;
			} else if (ch === "$" && src[i + 1] === "(" && src[i + 2] === "(") {
				hasExpansion = true;
				if (consumeDoubleParen(3, d)) return { mutating: true };
			} else if (ch === "$" && src[i + 1] === "(") {
				hasExpansion = true;
				if (consumeCmdSubst(d)) return { mutating: true };
			} else if (ch === "$" && src[i + 1] === "{") {
				hasExpansion = true;
				if (consumeParamExpansion(d)) return { mutating: true };
			} else if (ch === "$" && i + 1 < src.length && isVarStart(src[i + 1])) {
				hasExpansion = true;
				text += "$" + src[i + 1];
				i += 2;
			} else if (ch === "`") {
				hasExpansion = true;
				if (consumeBacktick(false, d)) return { mutating: true };
			} else {
				if (ch === "=" && !isAssignment && !quoted && /^[A-Za-z_][A-Za-z0-9_]*(?:\[[^\]]*\])?\+?$/.test(text)) {
					isAssignment = true;
					eqPos = i;
				}
				text += ch;
				i++;
			}
		}

		if (!started) return { mutating: false };
		return { word: { text, hasExpansion, quoted, isAssignment }, mutating: false };
	};

	const consumeDoubleBracket = (queue: PendingHeredoc[], d: number): boolean => {
		while (i < src.length) {
			if (skipHoriz()) return true;
			if (i >= src.length) return true;
			if (src[i] === "\n") {
				i++;
				if (queue.length > 0 && consumeHeredocs(queue, d)) return true;
				continue;
			}
			if (src[i] === "]" && src[i + 1] === "]" && (i + 2 >= src.length || isWordBreak(src[i + 2]))) {
				i += 2;
				return false;
			}
			const ch = src[i];
			if (ch === "'") {
				if (consumeSingleQuote() === undefined) return true;
			} else if (ch === '"') {
				if (consumeDoubleQuote(d).mutating) return true;
			} else if (ch === "\\") {
				if (i + 1 >= src.length) return true;
				i += 2;
			} else if (ch === "$" && src[i + 1] === "'") {
				if (consumeAnsiCQuote() === undefined) return true;
			} else if (ch === "$" && src[i + 1] === "(" && src[i + 2] === "(") {
				if (consumeDoubleParen(3, d)) return true;
			} else if (ch === "$" && src[i + 1] === "(") {
				if (consumeCmdSubst(d)) return true;
			} else if (ch === "$" && src[i + 1] === "{") {
				if (consumeParamExpansion(d)) return true;
			} else if (ch === "`") {
				if (consumeBacktick(false, d)) return true;
			} else {
				i++;
			}
		}
		return true; // unterminated [[
	};

	const consumeCase = (queue: PendingHeredoc[], d: number): boolean => {
		if (d + 1 > MAX_SCAN_DEPTH) return true;
		if (skipHoriz()) return true;
		const subject = readWord(d);
		if (subject.mutating || !subject.word) return true;
		const skipCaseSep = (): boolean => {
			while (i < src.length) {
				if (skipHoriz()) return true;
				if (i >= src.length) break;
				if (src[i] === "#") {
					const nl = src.indexOf("\n", i);
					i = nl < 0 ? src.length : nl;
					continue;
				}
				if (src[i] === "\n") {
					i++;
					if (queue.length > 0 && consumeHeredocs(queue, d)) return true;
					continue;
				}
				break;
			}
			return false;
		};
		if (skipCaseSep()) return true;
		const inWord = readWord(d);
		if (inWord.mutating || !inWord.word || inWord.word.quoted || inWord.word.text !== "in") return true;

		while (true) {
			if (skipCaseSep()) return true;
			if (i >= src.length) return true; // missing esac
			if (src[i] === "(") i++;
			let first = true;
			while (true) {
				if (skipHoriz()) return true;
				if (i >= src.length) return true;
				const pat = readWord(d);
				if (pat.mutating || !pat.word) return true;
				if (first && !pat.word.quoted && pat.word.text === "esac") return false;
				first = false;
				if (skipHoriz()) return true;
				if (src[i] === "|") {
					i++;
					continue;
				}
				if (src[i] === ")") {
					i++;
					break;
				}
				return true;
			}
			const body = parseList("case-end", d + 1, queue);
			if (body.mutating) return true;
			if (body.hitEsac) return false;
		}
	};

	const parseRedir = (queue: PendingHeredoc[], d: number): boolean => {
		// Optional &>, &>>
		if (src[i] === "&" && src[i + 1] === ">") {
			i += src[i + 2] === ">" ? 3 : 2;
			if (skipHoriz()) return true;
			const target = readWord(d);
			if (target.mutating || !target.word) return true;
			return target.word.hasExpansion || target.word.text !== "/dev/null";
		}
		// Optional leading digits (fd) or {var}
		let start = i;
		if (src[start] === "{") {
			const m = /^\{[A-Za-z_][A-Za-z0-9_]*\}(?=[<>])/.exec(src.slice(start, start + 64));
			if (m) start += m[0].length;
		} else {
			while (start < src.length && src[start] >= "0" && src[start] <= "9") start++;
		}
		i = start;
		const ch = src[i];
		if (ch === "<") {
			if (src[i + 1] === "<" && src[i + 2] === "<") {
				// Here-string <<<
				i += 3;
				if (skipHoriz()) return true;
				const w = readWord(d);
				return w.mutating || !w.word;
			}
			if (src[i + 1] === "<") {
				// Heredoc << or <<-
				const stripTabs = src[i + 2] === "-";
				i += stripTabs ? 3 : 2;
				if (skipHoriz()) return true;
				const delim = readWord(d);
				if (delim.mutating || !delim.word) return true;
				queue.push({ delim: delim.word.text, stripTabs, quoted: delim.word.quoted });
				return false;
			}
			if (src[i + 1] === ">") {
				// Read-write <>
				i += 2;
				if (skipHoriz()) return true;
				const target = readWord(d);
				if (target.mutating || !target.word) return true;
				return target.word.hasExpansion || target.word.text !== "/dev/null";
			}
			if (src[i + 1] === "&") {
				// Input fd dup <&
				i += 2;
				if (skipHoriz()) return true;
				const target = readWord(d);
				return target.mutating || !target.word;
			}
			// Plain input redirection <
			i += 1;
			if (skipHoriz()) return true;
			const target = readWord(d);
			return target.mutating || !target.word;
		}
		// Output redirection: >&, >>, >|, >
		if (src[i + 1] === "&") {
			i += 2;
			if (skipHoriz()) return true;
			const target = readWord(d);
			if (target.mutating || !target.word) return true;
			if (target.word.hasExpansion) return true;
			return target.word.text !== "/dev/null" && !/^(?:\d+-?|-)$/.test(target.word.text);
		}
		i += src[i + 1] === ">" || src[i + 1] === "|" ? 2 : 1;
		if (skipHoriz()) return true;
		const target = readWord(d);
		if (target.mutating || !target.word) return true;
		return target.word.hasExpansion || target.word.text !== "/dev/null";
	};

	const startsRedir = (): boolean => {
		if (src[i] === "&" && src[i + 1] === ">") return true;
		if ((src[i] === "<" || src[i] === ">") && src[i + 1] !== "(") return true;
		if (src[i] >= "0" && src[i] <= "9") {
			let k = i;
			while (k < src.length && src[k] >= "0" && src[k] <= "9") k++;
			return (src[k] === "<" || src[k] === ">") && src[k + 1] !== "(";
		}
		if (src[i] === "{") {
			return /^\{[A-Za-z_][A-Za-z0-9_]*\}[<>](?!\()/.test(src.slice(i, i + 64));
		}
		return false;
	};

	const parseList = (stopAt: ")" | "case-end" | undefined, d: number, queue: PendingHeredoc[]): { mutating: boolean; hitEsac?: boolean } => {
		let words: Word[] = [];
		const flush = (): boolean => {
			if (words.length === 0) return false;
			const bad = isMutatingSimpleCommand(words, d);
			words = [];
			return bad;
		};

		while (true) {
			if (skipHoriz()) return { mutating: true };
			if (i >= src.length) {
				if (flush()) return { mutating: true };
				if (stopAt !== undefined) return { mutating: true };
				if (queue.length > 0) return { mutating: true };
				return { mutating: false };
			}

			const ch = src[i];
			if (ch === "#") {
				const nl = src.indexOf("\n", i);
				i = nl < 0 ? src.length : nl;
				continue;
			}
			if (ch === "\n") {
				if (flush()) return { mutating: true };
				i++;
				if (queue.length > 0 && consumeHeredocs(queue, d)) return { mutating: true };
				continue;
			}
			if (ch === ";") {
				if (flush()) return { mutating: true };
				if (src[i + 1] === ";") {
					if (stopAt !== "case-end") return { mutating: true };
					i += src[i + 2] === "&" ? 3 : 2;
					return { mutating: false };
				}
				if (src[i + 1] === "&") {
					if (stopAt !== "case-end") return { mutating: true };
					i += 2;
					return { mutating: false };
				}
				i++;
				continue;
			}
			if (ch === "|") {
				if (flush()) return { mutating: true };
				i += src[i + 1] === "|" || src[i + 1] === "&" ? 2 : 1;
				continue;
			}
			if (ch === "&" && src[i + 1] !== ">") {
				if (flush()) return { mutating: true };
				i += src[i + 1] === "&" ? 2 : 1;
				continue;
			}
			if (ch === ")") {
				if (flush()) return { mutating: true };
				if (stopAt === ")") {
					if (queue.length > 0) return { mutating: true };
					i++;
					return { mutating: false };
				}
				return { mutating: true }; // unmatched )
			}
			if (ch === "(") {
				if (src[i + 1] === "(") {
					if (consumeDoubleParen(2, d)) return { mutating: true };
					continue;
				}
				if (words.length === 1 && src[i + 1] === ")") {
					// Function definition `name() { ... }`
					words = [];
					i += 2;
					continue;
				}
				if (flush()) return { mutating: true };
				if (d + 1 > MAX_SCAN_DEPTH) return { mutating: true };
				i++;
				if (parseList(")", d + 1, []).mutating) return { mutating: true };
				continue;
			}
			if ((ch === "<" || ch === ">") && src[i + 1] === "(") {
				// Process substitution <(...) or >(...)
				if (d + 1 > MAX_SCAN_DEPTH) return { mutating: true };
				i += 2;
				if (parseList(")", d + 1, []).mutating) return { mutating: true };
				words.push({ text: "/dev/fd/procsub", hasExpansion: true, quoted: false, isAssignment: false });
				continue;
			}
			if (startsRedir()) {
				if (parseRedir(queue, d)) return { mutating: true };
				continue;
			}

			const r = readWord(d);
			if (r.mutating || !r.word) return { mutating: true };
			const w = r.word;

			if (words.length === 0 && !w.quoted) {
				if (stopAt === "case-end" && w.text === "esac") {
					return { mutating: false, hitEsac: true };
				}
				if (w.text === "[[") {
					if (consumeDoubleBracket(queue, d)) return { mutating: true };
					continue;
				}
				if (w.text === "case") {
					if (consumeCase(queue, d)) return { mutating: true };
					continue;
				}
				if (w.text === "{" || w.text === "}") {
					continue;
				}
				if (w.text === "function") {
					if (skipHoriz()) return { mutating: true };
					const fn = readWord(d);
					if (fn.mutating || !fn.word) return { mutating: true };
					if (skipHoriz()) return { mutating: true };
					if (src[i] === "(" && src[i + 1] === ")") i += 2;
					continue;
				}
				if (LEADING_KEYWORDS.has(w.text)) {
					continue;
				}
			}
			words.push(w);
		}
	};

	if (mode === "heredoc") {
		while (i < src.length) {
			const ch = src[i];
			if (ch === "\\") {
				const n = src[i + 1];
				i += n === "$" || n === "`" || n === "\\" || n === "\n" ? 2 : 1;
			} else if (ch === "$" && src[i + 1] === "(" && src[i + 2] === "(") {
				if (consumeDoubleParen(3, depth)) return true;
			} else if (ch === "$" && src[i + 1] === "(") {
				if (consumeCmdSubst(depth)) return true;
			} else if (ch === "$" && src[i + 1] === "{") {
				if (consumeParamExpansion(depth)) return true;
			} else if (ch === "`") {
				if (consumeBacktick(false, depth)) return true;
			} else {
				i++;
			}
		}
		return false;
	}

	return parseList(undefined, depth, heredocs).mutating;
}

/**
 * Whether `cmd` is mutating (or cannot be parsed with confidence, failing closed) for a read-only
 * session. Catches accidental mutation by a well-behaved agent; not a sandbox.
 */
export function isMutatingCommand(cmd: string): boolean {
	return scanShell(cmd, 0);
}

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

/**
 * Pure verdict for one shell command against the active rules: a block reason, or the reasons it
 * needs confirmation. Read-only sessions block mutating commands whatever the rules say.
 */
export function commandVerdict(cmd: string, readonly: boolean, rules: Rule[] = []): { block?: string; confirm: string[] } {
	if (readonly && isMutatingCommand(cmd)) {
		return { block: "Read-only session: mutating commands are not allowed.", confirm: [] };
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
export async function checkCommand(cmd: string, readonly: boolean, ctx: Pick<ExtensionContext, "hasUI" | "ui" | "cwd">): Promise<string | undefined> {
	const { rules, warnings } = loadRules(configPaths(ctx.cwd));
	warnOnce(warnings, ctx);
	const v = commandVerdict(cmd, readonly, rules);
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
	if (readonly) out.push("Read-only session: mutating commands and file edits are blocked.");
	if (rules.length === 0) out.push("No command rules are on: no command asks or is blocked.");
	else for (const r of rules) out.push(`- ${r.action} ${r.name}: ${r.reason} [${r.source}]`);
	if (warnings.length) out.push("Warnings:", ...warnings.map((w) => `- ${w}`));
	out.push(`Presets: ${Object.keys(PRESETS).join(", ")} (or "all"). Example: {"enable": {"force-push": "ask"}}`);
	return out.join("\n");
}

// The kit's background shell tools (extensions/shell). They gate their own commands with
// checkCommand; here they are blocked outright in read-only sessions and get bash-level redaction.
const SHELL_TOOLS = new Set(["bash_bg", "monitor", "shell_stop", "shell_list", "wake_later"]);

/**
 * Whether `file` is one of pi-kit's guardrails entry files: extensions/guardrails/index.ts or
 * readonly.ts with pi-kit's core.ts beside it (ours has no core.ts: its code is lib/guardrails.ts).
 */
export function isKitGuardrails(file: string | undefined): boolean {
	if (!file || !/[\\/]extensions[\\/]guardrails[\\/](?:index|readonly)\.ts$/.test(file)) return false;
	try {
		return existsSync(path.join(path.dirname(file), "core.ts"));
	} catch {
		return false;
	}
}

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

export function guardrails(readonly: boolean, opts?: { forceReadOnly?: boolean }): (pi: ExtensionAPI) => void {
	return (pi) => register(pi, readonly, opts?.forceReadOnly === true);
}

function register(pi: ExtensionAPI, readonly: boolean, forceReadOnly: boolean): void {
	// Why this copy stepped back ("" = it acts). Another guardrails extension's hooks would run next
	// to ours (pi runs every copy's), asking twice for one command: one that claims GUARDRAILS_CAP
	// (then or later), or pi-kit's, which makes no claim: its /guardrails registered from its own
	// entry file (isKitGuardrails). Any other /guardrails leaves ours on.
	let yielded = "";
	let told = false; // the step-back notice was shown
	let redactedHere = false; // this session's redaction hid something (markerWrite)
	pi.events.on(CAPS_CLAIM, (c) => {
		const claim = parseClaim(c);
		if (claim?.capability === GUARDRAILS_CAP) yielded ||= `${claim.owner} provides guardrails`;
	});
	const standing = () => {
		const kit = yielded ? undefined : commandPaths(pi, "guardrails").find(isKitGuardrails);
		if (kit) yielded = `pi-kit's guardrails is loaded (${kit}): its rules apply`;
		return !yielded;
	};

	// /guardrails: at session_start, and only when no other copy is loaded (pi would name two
	// `/guardrails:1` and `/guardrails:2`; lib/claims.ts). Next to pi-kit's, pi-kit's is the one.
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
		// Forced read-only entry points (extensions/guardrails/readonly.ts for read-only subagents)
		// never yield read-only blocking to an ambient non-readonly guardrails extension.
		if (forceReadOnly && readonly) {
			if (event.toolName === "edit" || event.toolName === "write") {
				return { block: true, reason: "This is a read-only session; file changes are not allowed." };
			}
			if (SHELL_TOOLS.has(event.toolName)) {
				return { block: true, reason: "This is a read-only session; background shell tools are not allowed." };
			}
		}
		if (!standing()) {
			if (forceReadOnly && readonly && event.toolName === "bash") {
				const v = commandVerdict(String((event.input as { command?: unknown }).command ?? ""), true, []);
				if (v.block) return { block: true, reason: v.block };
			}
			return undefined;
		}
		const marker = markerWrite(event.toolName, event.input, redactedHere);
		if (marker) return { block: true, reason: marker };
		if (readonly && (event.toolName === "edit" || event.toolName === "write")) {
			return { block: true, reason: "This is a read-only session; file changes are not allowed." };
		}
		if (readonly && SHELL_TOOLS.has(event.toolName)) {
			return { block: true, reason: "This is a read-only session; background shell tools are not allowed." };
		}

		if (event.toolName !== "bash") return undefined;
		const reason = await checkCommand(String((event.input as { command?: unknown }).command ?? ""), readonly, ctx);
		return reason ? { block: true, reason } : undefined;
	});

	pi.on("tool_result", async (event, ctx) => {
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
	});
}
