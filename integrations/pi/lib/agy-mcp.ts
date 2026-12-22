// MCP bridge that exposes pi's active extension tools and system instructions to Google
// Antigravity (`agy acp`) over ACP `session/new` / `session/resume` `mcpServers`.
//
// Like pi-claude-bridge's MCP server:
// - Extracts pi's current tools from pi 1.5's transcript system messages (`toolsAdded`/`toolsRemoved`)
//   or `context.tools`, excluding pi's built-in file/shell tools (which agy already runs natively)
//   and the `antigravity` delegate tool (no recursion).
// - Flattens top-level JSON Schema combinators (`anyOf`/`oneOf`/`allOf`) so every extension tool's
//   schema is a clean `type: "object"` schema on the wire.
// - Serves those tools over an authenticated loopback TCP bridge reached by `agy-mcp-stdio.mjs`
//   (no secrets in argv, no Unix-socket 104-byte path limit, no extra env reads).
// - Each `tools/call` invokes `onToolCall(name, args)`, which in `lib/antigravity.ts` emits a real
//   pi `toolCall` (`stopReason: "toolUse"`) and parks the MCP response until pi executes the tool
//   (with full Deckhand tokens, guardrails, panels and TUI rendering) and returns its `toolResult`
//   on the next `streamSimple` call.
import crypto from "node:crypto";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { loadAgentFrontmatterByName } from "./agents.ts";
import { integrationDir } from "./integration-dir.ts";
import { isTodoRestatementText } from "./rows.ts";

export const BRIDGE_MCP_SERVER = "deckhand-pi";

/** Gateway tool served by the bridge itself when bridged tools exceed `BRIDGE_EAGER_BUDGET_BYTES`. */
export const BRIDGE_GATEWAY_TOOL = "deckhand_tool";

/**
 * Conservative byte budget for eagerly declared `deckhand-pi` tool schemas (measured in the same
 * `{"name","description","parameters"}` JSON shape agy stores on disk). agy 1.5.18 enforces a
 * shared session budget (~51-60 KB) by packing smallest schemas first and silently dropping the
 * rest; staying under 32 KB keeps all direct tools and the gateway safely declared.
 */
export const BRIDGE_EAGER_BUDGET_BYTES = 32_000;

/**
 * Ordered priority list of core Deckhand/pi tools declared directly before non-priority tools.
 * Highest priority first; any priority tool that does not fit is skipped while later ones are still tried.
 */
export const BRIDGE_PRIORITY_TOOLS: readonly string[] = [
	"subagent",
	"todo",
	"ask_user",
	"action_item",
	"bash_bg",
	"monitor",
	"subagent_wait",
	"shell_list",
	"shell_stop",
	"wake_later",
	"desk_show",
	"subagent_reply",
	"contact_supervisor",
	"peer",
	"pi_tab_open",
	"pi_tab_status",
	"pi_tab_send",
	"pi_tab_close",
	"subagent_status",
	"subagent_resume",
	"subagent_steer",
	"subagent_stop",
	"subagent_workflow",
	"subagent_agents",
	"mcp",
	"memory_search",
	"web_search",
	"fetch_content",
	"intercom",
	"memory_note",
	"remember",
	"bg_wait",
	"subagent_supervisor",
];

/** Maximum UTF-8 bytes for the comma-separated tool-name list in `deckhand_tool`'s description. */
export const BRIDGE_GATEWAY_NAMES_MAX_BYTES = 4_000;

/** Maximum UTF-8 bytes for the comma-separated tool-name list in `[Deckhand pi session]` instructions. */
export const BRIDGE_INSTRUCTIONS_NAMES_MAX_BYTES = 4_000;

/** Hidden internal proxy tool used to invoke pi's `exposure: "deferred"` tools via `ctx.executeTool()`. */
export const DEFERRED_PROXY_TOOL = "antigravity_deferred_tool";

/** Pi's built-in file/shell tools that agy already provides natively (avoid exposing duplicates). */
export const PI_BUILTIN_TOOLS = new Set(["read", "write", "edit", "bash", "grep", "find", "ls"]);

/** Tools excluded from the bridge: pi's built-ins, `antigravity` itself, our internal deferred proxy, and our bridge gateway name. */
export const EXCLUDED_TOOLS = new Set([...PI_BUILTIN_TOOLS, "antigravity", DEFERRED_PROXY_TOOL, BRIDGE_GATEWAY_TOOL]);

/** Environment variable carrying the per-session deny-list file path to agy's `deckhand-first` PreToolUse hook. */
export const DECKHAND_AGY_FIRST_ENV = "DECKHAND_AGY_FIRST";

/** Entry key written into a managed agy profile's `<geminiHome>/config/hooks.json`. */
export const DECKHAND_FIRST_HOOK_NAME = "deckhand-first";

/** Prefix in the per-session `deny-tools` file marking a no-delegation denial (read-only or child session). */
export const NO_DELEGATE_PREFIX = "nodelegate:";

export interface AgyBuiltinReplacement {
	/** agy built-in tool name blocked while `replacement` is callable through the bridge. */
	readonly builtin: string;
	/** Deckhand/pi tool name that replaces `builtin`. */
	readonly replacement: string;
	/** Deny reason returned to the model by the PreToolUse hook when replaced by a Deckhand tool. */
	readonly reason: string;
	/** Deny reason returned when delegation is forbidden in this session and no Deckhand replacement is reachable. */
	readonly noDelegateReason?: string;
}

const SUBAGENT_DENY_REASON =
	"Deckhand: use the Deckhand subagent tool instead (mcp_deckhand-pi_subagent, or call subagent through deckhand_tool if not declared directly; agents such as deckhand.worker and deckhand.reviewer) so the run is tracked in Deckhand's Subagents panel.";

export const NO_DELEGATE_DENY_REASON =
	"Deckhand: this session may not start subagents (it is read-only or is itself a subagent). Do the work in this session, or report to the supervisor.";

export const NO_DELEGATE_DENY_WRITE_ERROR =
	"Deckhand could not write the Antigravity deny list; not starting agy in a read-only/subagent session";

/**
 * agy built-in tools blocked by the `deckhand-first` PreToolUse hook while their Deckhand
 * replacement is callable and reachable by a connected agy MCP client (direct or via
 * `deckhand_tool`), or unconditionally via `nodelegate:<tool>` in read-only and pi-subagents child
 * sessions.
 */
export const AGY_DECKHAND_FIRST_RULES: readonly AgyBuiltinReplacement[] = [
	{ builtin: "invoke_subagent", replacement: "subagent", reason: SUBAGENT_DENY_REASON, noDelegateReason: NO_DELEGATE_DENY_REASON },
	{ builtin: "define_subagent", replacement: "subagent", reason: SUBAGENT_DENY_REASON, noDelegateReason: NO_DELEGATE_DENY_REASON },
	{ builtin: "swarm", replacement: "subagent", reason: SUBAGENT_DENY_REASON, noDelegateReason: NO_DELEGATE_DENY_REASON },
];

/**
 * Returns the `deny-tools` lines for the current session: plain `<tool>` when its Deckhand
 * replacement is reachable via `hasTool`, else `nodelegate:<tool>` when `opts.noDelegate` is true.
 */
export function deniedAgyBuiltins(hasTool: (name: string) => boolean, opts?: { noDelegate?: boolean }): string[] {
	const out: string[] = [];
	for (const rule of AGY_DECKHAND_FIRST_RULES) {
		if (hasTool(rule.replacement)) out.push(rule.builtin);
		else if (opts?.noDelegate && rule.noDelegateReason) out.push(`${NO_DELEGATE_PREFIX}${rule.builtin}`);
	}
	return out;
}

function shSingleQuote(value: string): string {
	return `'${value.replace(/'/g, "'\\''")}'`;
}

/**
 * Builds the pure-POSIX `sh` PreToolUse hook command for one `AGY_DECKHAND_FIRST_RULES` entry.
 *
 * Uses only POSIX `sh` built-ins (no external `cat` or `grep`, so it works even with an empty
 * `PATH`): drains stdin, scans `$DECKHAND_AGY_FIRST` line-by-line, and always exits `0` on every
 * branch. Plain `<tool>` (Deckhand-first replacement) always takes precedence over
 * `nodelegate:<tool>` (read-only / pi-subagents child session) regardless of line order; otherwise
 * prints `{"decision":"allow"}`. Only compile-time constants are embedded in the command.
 *
 * Live-verified agy 1.5.25 PreToolUse command hook semantics:
 * - Fail-open on errors, missing binaries, non-zero exit codes, or timeouts: every branch must
 *   explicitly print valid JSON and `exit 0` so safety denials cannot be bypassed.
 * - stdout `{"decision":"allow"}` + exit 0: proceeds to agy's normal policy (not an auto-approve;
 *   permission requests still fire for tools that need one, and `invoke_subagent` behaves
 *   identically with and without the hook).
 * - stdout `{}`: agy DENIES the call with an empty reason (`tool call denied by pre-tool hook: `).
 *   Never print `{}` from a PreToolUse hook.
 * - empty stdout: proceeds to agy's normal policy; we print explicit `{"decision":"allow"}`.
 * - `invoke_subagent` does not trigger a permission request in ACP sessions either way.
 */
export function buildDeckhandFirstHookCommand(rule: AgyBuiltinReplacement): string {
	const denyJson = JSON.stringify({ decision: "deny", reason: rule.reason });
	const allowJson = JSON.stringify({ decision: "allow" });
	const noDelCase = rule.noDelegateReason
		? `${shSingleQuote(`${NO_DELEGATE_PREFIX}${rule.builtin}`)}) m=1 ;; `
		: "";
	const noDelAfter = rule.noDelegateReason
		? `if [ "$m" -eq 1 ]; then printf '%s\\n' ${shSingleQuote(JSON.stringify({ decision: "deny", reason: rule.noDelegateReason }))}; exit 0; fi; `
		: "";
	return (
		`while IFS= read -r _; do :; done; ` +
		`f="\${${DECKHAND_AGY_FIRST_ENV}:-}"; ` +
		`if [ -n "$f" ] && [ -f "$f" ] && [ -r "$f" ]; then ` +
		`${rule.noDelegateReason ? "m=0; " : ""}` +
		`while IFS= read -r l || [ -n "$l" ]; do ` +
		`case "$l" in ` +
		`${shSingleQuote(rule.builtin)}) printf '%s\\n' ${shSingleQuote(denyJson)}; exit 0 ;; ` +
		`${noDelCase}` +
		`esac; ` +
		`done < "$f" 2>/dev/null; ` +
		`${noDelAfter}` +
		`fi; ` +
		`printf '%s\\n' ${shSingleQuote(allowJson)}; exit 0`
	);
}

/** Builds the `deckhand-first` entry for a managed profile's `<geminiHome>/config/hooks.json`. */
export function buildDeckhandFirstHookEntry() {
	return {
		PreToolUse: AGY_DECKHAND_FIRST_RULES.map((rule) => ({
			matcher: `^${rule.builtin}$`,
			hooks: [
				{
					type: "command" as const,
					command: buildDeckhandFirstHookCommand(rule),
					timeout: 5,
				},
			],
		})),
	};
}


export interface PiToolDef {
	name: string;
	description?: string;
	parameters?: Record<string, unknown>;
}

export type McpContentBlock =
	| { type: "text"; text: string }
	| { type: "image"; data: string; mimeType: string };

export interface McpCallResult {
	content: McpContentBlock[];
	isError?: boolean;
}

export interface ExtractedToolResult {
	toolCallId: string;
	content: McpContentBlock[];
	isError?: boolean;
}

export interface AcpMcpServerSpec {
	name: string;
	command: string;
	args: string[];
	env: { name: string; value: string }[];
}

export interface DenyListFile {
	/** Path to the 0600 per-session `deny-tools` file inside its 0700 directory. */
	readonly path: string;
	/** Whether at least one write succeeded and the deny file currently exists on disk. */
	readonly ready: boolean;
	/** Atomically rewrites `deny-tools` when `lines` changed (or after a prior write failure). Returns true when written/up to date, false on write error. */
	update(lines: readonly string[]): boolean;
	/** Synchronous cleanup of the temp directory when owned by this holder. */
	cleanupSync(): void;
}

/**
 * Manages the per-session 0600 `deny-tools` file read by the `deckhand-first` PreToolUse hook.
 * When `dir` is omitted, creates and owns a dedicated 0700 temp dir (`dh-agydeny-*`) for sessions
 * that have no MCP tool bridge; otherwise writes inside the caller's existing 0700 temp dir.
 *
 * On write failure:
 * - Ordinary sessions (`noDelegate` false) fail open by removing any stale `deny-tools` file.
 * - No-delegation sessions (`noDelegate` true, or `lines` containing a `nodelegate:` entry) keep
 *   any existing `deny-tools` file in place so the denial is not silently dropped, log one line
 *   to stderr, and retry on the next `update()` call.
 */
export function createDenyListFile(
	opts: {
		dir?: string;
		noDelegate?: boolean;
		writeDenyFile?: (tmp: string, dest: string, content: string) => void;
		onWriteError?: (err: unknown, dest: string) => void;
	} = {},
): DenyListFile {
	const ownDir = !opts.dir;
	const dir =
		opts.dir ??
		(() => {
			const d = fs.mkdtempSync(path.join(os.tmpdir(), "dh-agydeny-"));
			fs.chmodSync(d, 0o700);
			return d;
		})();
	const dest = path.join(dir, "deny-tools");
	const noDelegate = opts.noDelegate === true;
	const writeFile =
		opts.writeDenyFile ??
		((tmp: string, target: string, content: string) => {
			fs.writeFileSync(tmp, content, { mode: 0o600 });
			fs.renameSync(tmp, target);
		});
	const onWriteError =
		opts.onWriteError ??
		((err: unknown, target: string) => {
			const msg = String((err as Error)?.message ?? err).replace(/[\r\n]+/g, " ");
			process.stderr.write(`deckhand-agy: failed to write deny list (${target}): ${msg}\n`);
		});
	let lastContent: string | undefined;
	let wroteOnce = false;
	let writeSeq = 0;
	let cleaned = false;

	return {
		path: dest,
		get ready() {
			return !cleaned && wroteOnce && fs.existsSync(dest);
		},
		update(lines: readonly string[]): boolean {
			if (cleaned) return false;
			const content = lines.length > 0 ? `${lines.join("\n")}\n` : "";
			// Unchanged, and still on disk: a file removed behind our back (a temp-folder purge) is written again,
			// and if its folder is gone the write fails, so a no-delegation session does not start agy without it.
			if (content === lastContent && fs.existsSync(dest)) return true;
			const tmp = path.join(dir, `.deny-tools.tmp-${process.pid}-${++writeSeq}`);
			try {
				writeFile(tmp, dest, content);
				lastContent = content;
				wroteOnce = true;
				return true;
			} catch (err) {
				lastContent = undefined;
				try {
					fs.rmSync(tmp, { force: true });
				} catch {}
				if (noDelegate || lines.some((l) => l.startsWith(NO_DELEGATE_PREFIX))) {
					// Preserve any existing deny file so a failed rewrite never silently drops a
					// session's no-delegation block; the next update retries.
					try {
						onWriteError(err, dest);
					} catch {}
				} else {
					// Fail open for Deckhand-first lines: remove any stale deny list so denials
					// cannot outlive a removed tool.
					try {
						fs.rmSync(dest, { force: true });
					} catch {}
				}
				return false;
			}
		},
		cleanupSync() {
			if (cleaned) return;
			cleaned = true;
			if (ownDir) {
				try {
					fs.rmSync(dir, { recursive: true, force: true });
				} catch {}
			}
		},
	};
}

export interface PiToolBridge {
	readonly serverName: string;
	readonly mcpServerSpec: AcpMcpServerSpec;
	/** Path to the 0600 per-session deny list file inside the bridge's 0700 temp directory. */
	readonly denyListPath: string;
	/** Updates the MCP `initialize` instructions returned to connecting clients. */
	setInstructions(instructions: string | undefined): void;
	/** Updates the exposed tool list and notifies connected MCP clients when it changed. Returns true if changed. */
	setTools(tools: PiToolDef[], opts?: { deferredTools?: ReadonlySet<string> }): boolean;
	/** Whether at least one authenticated MCP client is currently connected to this bridge. */
	hasClient(): boolean;
	/** Whether no connected authenticated client has listed the latest tool version. */
	isStale(): boolean;
	/** Waits up to `timeoutMs` (or until `signal` aborts) for an authenticated client to fetch `tools/list` at the latest tool version. */
	waitForRefresh(timeoutMs?: number, signal?: AbortSignal): Promise<boolean>;
	/** Closes any currently connected client sockets (used when tearing down an old agy session before remounting). */
	disconnectClients(): void;
	/** Whether `name` is currently exposed by this bridge. */
	hasTool(name: string): boolean;
	/** Closes the TCP server and removes the temporary 0600 config file and 0700 folder. */
	close(): Promise<void>;
	/** Synchronous cleanup of the temp config dir (process exit). */
	cleanupSync(): void;
}

const isRecord = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

const textOf = (content: unknown): string =>
	typeof content === "string"
		? content
		: Array.isArray(content)
			? content
					.filter((b: any) => b?.type === "text" && typeof b.text === "string")
					.map((b: any) => b.text)
					.join("\n")
			: "";

// ---- pi 1.5 transcript extraction (zero dependency on @earendil-works/pi-ai) ----

/**
 * Extracts pi's currently active non-built-in extension tools from `context`.
 * Seeds from `context.tools` when present and replays pi 1.5 system-message `toolsRemoved` /
 * `toolsAdded` deltas in order (matching pi-ai's `normalizeContext` + `getCurrentTools`).
 * Excludes pi's built-in file/shell tools, `antigravity`, and the internal deferred proxy.
 */
export function extractPiTools(context: any): PiToolDef[] {
	const map = new Map<string, PiToolDef>();
	if (Array.isArray(context?.tools)) {
		for (const t of context.tools) if (typeof t?.name === "string" && t.name) map.set(t.name, t);
	}
	for (const m of Array.isArray(context?.messages) ? context.messages : []) {
		if (m?.role !== "system") continue;
		if (Array.isArray(m.toolsRemoved)) {
			for (const t of m.toolsRemoved) {
				const name = typeof t === "string" ? t : typeof t?.name === "string" ? t.name : "";
				if (name) map.delete(name);
			}
		}
		if (Array.isArray(m.toolsAdded)) {
			for (const t of m.toolsAdded) if (typeof t?.name === "string" && t.name) map.set(t.name, t);
		}
	}
	return [...map.values()].filter((t) => !EXCLUDED_TOOLS.has(t.name));
}

/** Pi built-in system prompt sections that agy already supplies itself. (`preamble` is filtered separately so custom/subagent preambles survive.) */
const AGY_NATIVE_SECTIONS = new Set(["tools", "rules", "docs", "cwd", "project_context"]);

/** Matches pi's generic built-in preamble (as opposed to custom or `<active_agent .../>` agent preambles). */
const PI_BUILTIN_PREAMBLE_RE = /^(?:You are pi\.?$|You are (?:a |an expert )?coding assistant\b)/i;

function isPiBuiltinPreamble(text: string): boolean {
	const trimmed = text.trim();
	if (!trimmed) return true;
	if (/<active_agent\b/i.test(trimmed)) return false;
	return PI_BUILTIN_PREAMBLE_RE.test(trimmed);
}

const PI_HAS_TAGGED_SECTIONS_RE = /(?:^|\r?\n)<(?:tools|rules|docs|addendum|project_context|skills|cwd)>\r?\n/;
const PI_TAGGED_NATIVE_SECTION_RE = /(?:^|\r?\n+)<(tools|rules|docs|project_context|cwd)>\r?\n[\s\S]*?\r?\n<\/\1>(?=\r?\n|$)/g;
const PI_TRAILING_SECTION_TAGS = new Set([
	"tools",
	"rules",
	"docs",
	"addendum",
	"project_context",
	"skills",
	"available_skills",
	"cwd",
	"deckhand_memory",
	"gpt_rules",
	"autoresearch",
	"runtime_policies",
	"tool_guidance",
]);

function hasOddFenceCount(text: string): boolean {
	let count = 0;
	for (const line of text.split(/\r?\n/)) {
		if (/^\s*`{3,}/.test(line)) count += 1;
	}
	return count % 2 === 1;
}

/**
 * Strips pi's native tagged sections from the trailing pi-appended section sequence at the end
 * of a flattened custom/replace-mode prompt, leaving `<rules>` or code-fenced `<cwd>` examples
 * inside the custom agent's preamble body intact.
 */
function stripTrailingPiNativeSections(text: string): string {
	let head = text.trimEnd();
	let untaggedTail = "";

	// Preserve an untagged `# Deckhand Managed Instructions` / `# Deckhand Loaded Memory` tail
	// appended after pi's last tagged section (e.g. `</cwd>\n\n# Deckhand Loaded Memory...`).
	const tailMatch = /([\s\S]*\r?\n<\/[a-z][a-z0-9_]*>)\r?\n+(# Deckhand (?:Managed Instructions|Loaded Memory)\b[\s\S]*)$/.exec(head);
	if (tailMatch) {
		head = tailMatch[1];
		untaggedTail = tailMatch[2];
	}

	const trailing: { tag: string; raw: string }[] = [];
	while (head.length > 0) {
		const closeMatch = /\r?\n<\/([a-z][a-z0-9_]*)>$/.exec(head);
		if (!closeMatch) break;
		const tag = closeMatch[1];
		if (!PI_TRAILING_SECTION_TAGS.has(tag)) break;
		const beforeClose = head.slice(0, closeMatch.index);

		// Find the LAST line-aligned `<tag>\n` before `</tag>` so a lone `<cwd>` inside an
		// earlier code fence can never span down to pi's real trailing `</cwd>`.
		const openRe = new RegExp(`(?:^|\\r?\\n)<${tag}>\\r?\\n`, "g");
		let lastOpen: RegExpExecArray | null = null;
		for (let m = openRe.exec(beforeClose); m !== null; m = openRe.exec(beforeClose)) {
			lastOpen = m;
		}
		if (!lastOpen) break;

		const blockStart = lastOpen[0].startsWith("\r\n")
			? lastOpen.index + 2
			: lastOpen[0].startsWith("\n") || lastOpen[0].startsWith("\r")
				? lastOpen.index + 1
				: lastOpen.index;
		const inner = beforeClose.slice(lastOpen.index + lastOpen[0].length);
		if (hasOddFenceCount(inner) || hasOddFenceCount(head.slice(0, blockStart))) break;

		trailing.push({ tag, raw: head.slice(blockStart) });
		head = head.slice(0, blockStart).trimEnd();
	}

	if (trailing.length === 0) return text;
	trailing.reverse();

	// In replace-mode prompts, pi replaces preamble/tools/rules/docs and appends project_context/
	// skills/cwd. Only drop a trailing `<rules>` block when `<tools>` or `<docs>` is also in the
	// trailing sequence, so a custom agent body ending with `<rules>...</rules>` stays intact.
	const hasPiHeaderTags = trailing.some((s) => s.tag === "tools" || s.tag === "docs");
	const kept: string[] = [];
	if (head) kept.push(head);
	for (const sec of trailing) {
		if (sec.tag === "project_context" || sec.tag === "cwd" || sec.tag === "tools" || sec.tag === "docs") {
			continue;
		}
		if (sec.tag === "rules" && hasPiHeaderTags) {
			continue;
		}
		kept.push(sec.raw);
	}
	if (untaggedTail) kept.push(untaggedTail);
	return kept.join("\n\n");
}

/**
 * Filters out `<skill>` blocks inside `<available_skills>` whose `<name>` is already loaded
 * natively by `agy`'s `deckhand-skills` plugin, preventing duplicate skill entries in pi tabs
 * running `antigravity/*` models. Drops empty `<available_skills>` wrappers cleanly.
 */
export function filterAvailableSkills(text: string, nativePluginSkills?: ReadonlySet<string>): string {
	if (!nativePluginSkills || nativePluginSkills.size === 0 || !text.includes("<available_skills>")) {
		return text;
	}
	return text.replace(/<available_skills>([\s\S]*?)<\/available_skills>/g, (full, inner: string) => {
		let keptCount = 0;
		const filtered = inner.replace(/<skill>([\s\S]*?)<\/skill>\s*/g, (skillBlock: string, body: string) => {
			const nameMatch = /<name>\s*([^<\s][^<]*?)\s*<\/name>/i.exec(body);
			if (nameMatch && nativePluginSkills.has(nameMatch[1].trim())) {
				return "";
			}
			keptCount += 1;
			return skillBlock;
		});
		if (keptCount === 0 && !/<skill>/i.test(filtered)) {
			return "";
		}
		return `<available_skills>${filtered}</available_skills>`;
	}).replace(/\n{3,}/g, "\n\n").trim();
}

/**
 * Extracts custom/addendum/skill instructions from a flattened plain pi system prompt (used when
 * older pi or a third-party `before_agent_start` handler returns `{ systemPrompt }` and collapses
 * structured `sections` into one string). Strips only pi's built-in header (`preamble`/`tools`/
 * `rules`/`docs`) and `project_context` so `--append-system-prompt` content (e.g. `ATLAS.md`,
 * `APPEND_SYSTEM.md`, Deckhand guide) before `<available_skills>` is preserved.
 */
function extractPlainPiSystemPrompt(joined: string, nativePluginSkills?: ReadonlySet<string>): string {
	if (joined.length <= 40 || /^You are pi\.?$/i.test(joined)) return "";
	let body = joined;
	const hasTaggedSections = PI_HAS_TAGGED_SECTIONS_RE.test(joined);
	if (/^You are (?:a |an expert )?coding assistant\b/i.test(joined) && !/<active_agent\b/i.test(joined)) {
		// Current pi (1.7+) wraps every non-preamble section in `<name>\n...\n</name>` tags.
		// Strip the leading preamble and whole tagged native sections (`tools`, `rules`, `docs`,
		// `project_context`, `cwd`) so `<addendum>` (ATLAS.md, APPEND_SYSTEM.md, guide), `<skills>`,
		// and custom/appended sections survive cleanly.
		if (hasTaggedSections) {
			body = joined.replace(/^You are (?:a |an expert )?coding assistant[^\n]*(?:\n+|$)/i, "");
			body = body.replace(PI_TAGGED_NATIVE_SECTION_RE, "\n\n");
		} else {
			// Untagged older pi fallback.
			const headerEndMatchers = [
				/(?:^|\n)Pi documentation\b[\s\S]*?following related cross-references\./,
				/<\/rules>/,
				/(?:^|\n)- Show file paths clearly when working with files\b/,
			];
			let cut = -1;
			for (const re of headerEndMatchers) {
				const m = re.exec(joined);
				if (m) {
					cut = m.index + m[0].length;
					break;
				}
			}
			if (cut >= 0) {
				body = joined.slice(cut).trim();
			} else {
				const skillsIdx = joined.indexOf("<available_skills>");
				if (skillsIdx < 0) return "";
				body = joined.slice(skillsIdx).trim();
			}
			body = body.replace(
				/(?:^|\n{2,})Project-specific instructions and guidelines:\s*(?:<project_instructions\b[^>]*>[\s\S]*?<\/project_instructions>\s*)+/g,
				"\n\n",
			);
		}
	} else if (hasTaggedSections) {
		// Flattened `systemPromptMode: "replace"` prompts (e.g. `<active_agent name="..."/>`)
		// still carry pi's trailing tagged native blocks (`<project_context>`, `<cwd>`, etc.).
		// Strip only from the trailing pi-appended sequence so `<rules>` or code-fenced `<cwd>`
		// examples inside the custom agent's body stay intact.
		body = stripTrailingPiNativeSections(body);
	}
	return filterAvailableSkills(body, nativePluginSkills).replace(/\n{3,}/g, "\n\n").trim();
}

/**
 * Extracts pi's non-built-in system prompt sections (skills, addendum, custom extension sections)
 * as a section-name -> text map, excluding `AGY_NATIVE_SECTIONS` and the bridged tool-name list.
 * Flattened plain prompts (without structured `sections`) return a single `"__plain__"` entry when
 * non-empty.
 */
export function extractPiSystemPromptSectionMap(context: any, nativePluginSkills?: ReadonlySet<string>): Map<string, string> {
	const sections = new Map<string, string>();
	let sawSections = false;
	const plainParts: string[] = [];

	for (const m of Array.isArray(context?.messages) ? context.messages : []) {
		if (m?.role !== "system") continue;
		if (isRecord(m.sections)) {
			sawSections = true;
			for (const [k, v] of Object.entries(m.sections)) {
				if (v === null) sections.delete(k);
				else if (typeof v === "string") sections.set(k, v);
			}
		} else {
			const t = textOf(m.content).trim();
			if (t) plainParts.push(t);
		}
	}
	if (!sawSections && !plainParts.length && typeof context?.systemPrompt === "string" && context.systemPrompt.trim()) {
		plainParts.push(context.systemPrompt.trim());
	}

	const out = new Map<string, string>();
	if (sawSections) {
		// Preserve custom/subagent preambles, pi's addendum, skills (e.g. Atlas's deckhand-desk),
		// and every custom extension section while dropping pi's generic built-in sections.
		for (const [name, value] of sections) {
			if (AGY_NATIVE_SECTIONS.has(name)) continue;
			if (name === "preamble" && isPiBuiltinPreamble(value)) continue;
			const trimmed = filterAvailableSkills(value.trim(), nativePluginSkills);
			if (trimmed) out.set(name, trimmed);
		}
	} else if (plainParts.length) {
		const extracted = extractPlainPiSystemPrompt(plainParts.join("\n\n"), nativePluginSkills);
		if (extracted) out.set("__plain__", extracted);
	}
	return out;
}

/**
 * Strips the volatile `# Deckhand Loaded Memory...` data block from `deckhand_memory` (and
 * flattened `__plain__` fallback prompts) so per-session `## Recent Sessions` / `Timeline`
 * changes between restarts never trigger spurious resends, while `# Deckhand Managed Instructions`
 * (`AGENTS.md`, `pi.md`) changes still trigger focused delta updates.
 */
export function stripVolatileLoadedMemory(sectionName: string, text: string): string {
	if (sectionName !== "deckhand_memory" && sectionName !== "__plain__") return text;
	const m = /^# Deckhand Loaded Memory\b/m.exec(text);
	if (!m) return text;
	const before = text.slice(0, m.index);
	if (sectionName === "deckhand_memory") return before.trim();
	const rest = text.slice(m.index);
	const closeMatch = /\r?\n<\/deckhand_memory>(?=\r?\n|$)/.exec(rest);
	if (!closeMatch) {
		// Fail closed on untagged flat prompts: never guess a heading/tag boundary inside
		// Loaded Memory, since USER.md / Timeline can legitimately contain `# Heading` or
		// `<tag>` lines and must never leak outside the "treat strictly as data" header.
		return before.trim();
	}
	const after = rest.slice(closeMatch.index);
	return `${before.trimEnd()}${after}`
		.replace(/(?:^|\r?\n+)<deckhand_memory>\s*<\/deckhand_memory>(?=\r?\n|$)/g, "\n\n")
		.replace(/\n{3,}/g, "\n\n")
		.trim();
}

/**
 * Extracts only pi's non-built-in system prompt sections (skills, addendum, custom extension
 * sections), excluding the bridged tool-name list. Used both by `extractPiSystemPrompt` and to
 * detect mid-session instruction changes (e.g. `/autoresearch`) without triggering spurious
 * resends when background MCP servers connect.
 */
export function extractPiSystemPromptSections(context: any, nativePluginSkills?: ReadonlySet<string>): string | undefined {
	const map = extractPiSystemPromptSectionMap(context, nativePluginSkills);
	const text = [...map.values()].join("\n\n").trim();
	return text || undefined;
}

const ACTIVE_AGENT_TAG_RE = /<active_agent\s+name="([^"]+)"\s*\/?>/;

/**
 * Extracts the `<active_agent name="..."/>` identifier from a `pi-subagents` child system prompt.
 */
export function extractActiveAgentName(context: any): string | undefined {
	const check = (s: unknown): string | undefined => {
		if (typeof s !== "string" || !s.includes("<active_agent")) return undefined;
		const m = ACTIVE_AGENT_TAG_RE.exec(s);
		return m?.[1]?.trim() || undefined;
	};
	for (const m of Array.isArray(context?.messages) ? context.messages : []) {
		if (m?.role !== "system") continue;
		if (isRecord(m.sections)) {
			const fromPre = check(m.sections.preamble);
			if (fromPre) return fromPre;
			for (const v of Object.values(m.sections)) {
				const found = check(v);
				if (found) return found;
			}
		}
		const fromContent = check(textOf(m.content));
		if (fromContent) return fromContent;
	}
	return check(context?.systemPrompt);
}

/**
 * Resolves explicit `mcpServers` scoping for an Antigravity `pi-subagents` child by extracting
 * `<active_agent name="..."/>` and reading that Deckhand agent's YAML frontmatter `mcpServers`
 * list if explicitly configured. Returns `undefined` when no explicit `mcpServers` scoping applies.
 */
export function resolveSubagentMcpServers(
	context: any,
	opts?: { notesDir?: string; cwd?: string; projectTrusted?: boolean },
): readonly string[] | undefined {
	const agentName = extractActiveAgentName(context);
	if (!agentName) return undefined;
	const notesDir = opts?.notesDir !== undefined ? opts.notesDir : process.env.PI_KIT_NOTES_DIR?.trim() || undefined;
	const fm = loadAgentFrontmatterByName(agentName, notesDir, opts?.cwd, opts?.projectTrusted);
	if (fm && fm.mcpServers !== undefined) return fm.mcpServers;
	return undefined;
}

function normMcpServerName(s: string): string {
	return s.trim().toLowerCase().replace(/-/g, "_");
}

/**
 * Filters bridged pi tools according to a subagent role's explicit `mcpServers` allowlist:
 * - `undefined` or containing `"*"`: leaves tools unchanged (including the generic `"mcp"` tool).
 * - `[]`: removes the `mcp` dispatcher tool and any external direct `mcp__*` / `mcp:*` tools.
 * - Non-empty allowlist (e.g. `["blender"]`): drops the unrestricted generic `"mcp"` dispatcher
 *   tool (matching `compileAgentDef`) and keeps only direct MCP tools whose server is in the
 *   allowlist (normalizing `-` -> `_`), leaving non-MCP pi extension tools untouched.
 */
export function filterToolsForSubagentMcp(
	tools: readonly PiToolDef[],
	mcpServers: readonly string[] | undefined,
): PiToolDef[] {
	if (mcpServers === undefined || mcpServers.includes("*")) return [...tools];
	const bridgeNorm = normMcpServerName(BRIDGE_MCP_SERVER);
	const allowed = new Set(mcpServers.map(normMcpServerName).filter(Boolean));
	return tools.filter((t) => {
		const name = t?.name ?? "";
		if (!name) return false;
		if (name === "mcp") return false;
		const dunder = /^mcp__([^_][^]*?)__/.exec(name);
		if (dunder) {
			const srv = normMcpServerName(dunder[1]);
			if (srv === bridgeNorm) return true;
			return allowed.has(srv);
		}
		const colon = /^mcp:([^:]+)/.exec(name);
		if (colon) {
			const srv = normMcpServerName(colon[1]);
			if (srv === bridgeNorm) return true;
			return allowed.has(srv);
		}
		return true;
	});
}

/**
 * Extracts pi's session-specific instructions (skills such as Atlas's `deckhand-desk`, appended
 * instructions, and custom extension sections) plus guidance about the bridged `deckhand-pi` MCP
 * tools. Returns undefined when there is nothing to add.
 *
 * When `hasGateway` is omitted, it is inferred by planning `bridgedTools`. The gateway sentence is
 * included only when a gateway is planned, using conditional wording ("If deckhand_tool is
 * declared...") so it stays accurate even if mid-session tool updates later flip the plan.
 */
export function extractPiSystemPrompt(
	context: any,
	bridgedTools: readonly PiToolDef[],
	nativePluginSkills?: ReadonlySet<string>,
	hasGateway?: boolean,
	deckhandFirstHook?: boolean,
	noDelegation?: boolean,
	isSubagentChild?: boolean,
	subagentMcpServers?: readonly string[],
): string | undefined {
	const out: string[] = [];
	const core = extractPiSystemPromptSections(context, nativePluginSkills);
	if (core) out.push(core);

	const effectiveTools = bridgedTools.filter((t) => t?.name && t.name !== BRIDGE_GATEWAY_TOOL);
	const header = isSubagentChild ? "[Deckhand pi subagent]" : "[Deckhand pi session]";
	const intro = isSubagentChild
		? "You are running as a Deckhand pi subagent."
		: "You are running inside a Deckhand pi tab.";
	const sessionLabel = isSubagentChild ? "this subagent's" : "this pi session's";
	const hasExplicitMcpScope =
		isSubagentChild === true && subagentMcpServers !== undefined && !subagentMcpServers.includes("*");
	const mcpScopeNote = !hasExplicitMcpScope
		? ""
		: subagentMcpServers.length === 0
			? " External MCP servers are disabled for this subagent role; do not call external MCP tools."
			: ` Allowed external MCP servers for this subagent: ${subagentMcpServers.join(", ")}. Do not use other external MCP servers.`;
	if (effectiveTools.length > 0) {
		const toolSet = new Set(effectiveTools.map((t) => t.name));
		const gatewayActive = hasGateway ?? planBridgeTools(effectiveTools).gateway !== undefined;
		const sortedNames = [...toolSet].sort(cmpName);
		const names = formatBoundedToolNameList(
			sortedNames,
			sortedNames.length,
			BRIDGE_INSTRUCTIONS_NAMES_MAX_BYTES,
			(omitted) =>
				gatewayActive
					? `...and ${omitted} more; use ${BRIDGE_GATEWAY_TOOL} with action "search"`
					: `...and ${omitted} more`,
		);
		const hints: string[] = [];
		if (!isSubagentChild && (toolSet.has("bash_bg") || toolSet.has("monitor") || toolSet.has("wake_later"))) {
			hints.push(
				"For long commands (>a few seconds: servers, watchers, builds, test suites) or timers, prefer bash_bg / monitor / wake_later over built-in background run_command or schedule (run quick searches/listings synchronously): built-in background tasks block the pi turn, while bash_bg releases it and shows in Shells.",
			);
		}
		if (!isSubagentChild && (toolSet.has("subagent") || toolSet.has("subagents_enable"))) {
			const enableHint =
				!toolSet.has("subagent") && toolSet.has("subagents_enable")
					? "; call subagents_enable({}) first only if subagent is not yet listed"
					: "";
			hints.push(
				`For delegation, external web research, cross-provider adversarial reviews, and simplification, prefer pi's subagent tool (deckhand.worker, deckhand.reviewer, deckhand.researcher, deckhand.simplifier${enableHint}) over built-in invoke_subagent.`,
			);
		}
		if (!isSubagentChild && toolSet.has("pi_tab_open")) {
			hints.push(
				"For spawning fresh isolated peer Pi tabs (e.g. running /autoresearch or separate agent arms), use pi_tab_open / pi_tab_status / pi_tab_send / pi_tab_close; native wakeups arrive automatically when peers finish.",
			);
		}
		if (!isSubagentChild && toolSet.has("peer")) {
			hints.push(
				"For messaging other live Deckhand agent tabs (Pi, Antigravity-in-Pi, Claude Code, Codex, Copilot) in this or linked projects, use the peer tool (list/send/ask/wait/reply/cancel/pending/read); ask returns ask_id immediately and peer replies arrive automatically.",
			);
		}
		if (!isSubagentChild && toolSet.has("action_item")) {
			hints.push(
				"For non-blocking questions, choices, or clarifications while you still have independent work to do, file a right-sidebar action item with action_item (answers arrive automatically when your turn ends or when idle — never poll list); keep ask_user for blocking questions where you cannot proceed.",
			);
		}
		if (toolSet.has("todo") || toolSet.has("browser_tabs") || toolSet.has("desk_show") || toolSet.has("web_search")) {
			hints.push(
				"Prefer Deckhand/pi MCP tools (browser_*, desk_show, app_*, todo, ask_user, web_search/fetch_content) over overlapping built-in equivalents so panels, browser tabs, and policies stay integrated with Deckhand.",
			);
		}
		const gatewayNote = gatewayActive
			? ` If ${BRIDGE_GATEWAY_TOOL} is declared, tools not declared directly are reached through it (call describe to inspect a tool's schema, then call to run it); they are just as much Deckhand tools as the directly declared ones.`
			: "";
		const showDeckhandFirstNote = deckhandFirstHook && (!noDelegation || toolSet.has("subagent"));
		const showNoDelegationNote = deckhandFirstHook && noDelegation;
		const deckhandFirstNote =
			(showDeckhandFirstNote
				? " Antigravity's built-in invoke_subagent, define_subagent and swarm are blocked in this tab when the Deckhand subagent tool is available."
				: "") +
			(showNoDelegationNote
				? " Antigravity's built-in invoke_subagent, define_subagent and swarm are blocked in this session."
				: "");
		out.push(
			`${header}\n${intro} The "${BRIDGE_MCP_SERVER}" MCP server exposes ${sessionLabel} live Deckhand and pi extension tools (${names}). Always prefer these Deckhand/pi MCP tools over overlapping built-in tools.${gatewayNote}${deckhandFirstNote}${mcpScopeNote}${hints.length ? `\n${hints.map((h) => `- ${h}`).join("\n")}` : ""}`,
		);
	} else if ((deckhandFirstHook && noDelegation) || mcpScopeNote) {
		const noDel =
			deckhandFirstHook && noDelegation
				? " Antigravity's built-in invoke_subagent, define_subagent and swarm are blocked in this session."
				: "";
		out.push(`${header}\n${intro}${noDel}${mcpScopeNote}`);
	}

	const text = out.join("\n\n").trim();
	return text || undefined;
}

/** Converts a pi `toolResult` message's content into MCP content blocks (preserving text and images). */
export function toolResultToMcpContent(content: unknown): McpContentBlock[] {
	if (typeof content === "string") return [{ type: "text", text: content }];
	if (!Array.isArray(content)) return [{ type: "text", text: "" }];
	const blocks: McpContentBlock[] = [];
	for (const b of content) {
		if (b?.type === "text" && typeof b.text === "string" && b.text) blocks.push({ type: "text", text: b.text });
		else if (b?.type === "image" && typeof b.data === "string" && b.data && typeof b.mimeType === "string" && b.mimeType)
			blocks.push({ type: "image", data: b.data, mimeType: b.mimeType });
	}
	return blocks.length ? blocks : [{ type: "text", text: "" }];
}

/**
 * Walks backward from the end of `messages` until the nearest assistant message, collecting
 * trailing `toolResult` messages, any user steer text injected between them, and any Deckhand
 * todo restatements (kept separate so they are not mislabeled as user steer).
 */
export function extractTrailingToolResults(messages: readonly any[]): { results: ExtractedToolResult[]; steerText: string; noteText: string } {
	const results: ExtractedToolResult[] = [];
	const steers: string[] = [];
	const notes: string[] = [];
	for (let i = messages.length - 1; i >= 0; i--) {
		const m = messages[i];
		if (m?.role === "toolResult" && typeof m.toolCallId === "string" && m.toolCallId) {
			results.unshift({ toolCallId: m.toolCallId, content: toolResultToMcpContent(m.content), isError: m.isError === true });
		} else if (m?.role === "assistant") {
			break;
		} else if (m?.role === "user") {
			const t = textOf(m.content).trim();
			if (!t) continue;
			if (isTodoRestatementText(t)) notes.unshift(t);
			else steers.unshift(t);
		}
	}
	return { results, steerText: steers.join("\n"), noteText: notes.join("\n") };
}

// ---- JSON Schema flattening (for MCP tool definitions) ----

const ROOT_COMBINATORS = ["anyOf", "oneOf", "allOf"] as const;

function resolveLocalRef(branch: unknown, root: Record<string, unknown>): unknown {
	if (!isRecord(branch) || typeof branch.$ref !== "string") return branch;
	const m = /^#\/(\$defs|definitions)\/([^/]+)$/.exec(branch.$ref);
	const defs = m && root[m[1]];
	const target = m && isRecord(defs) ? defs[m[2]] : undefined;
	return isRecord(target) ? target : branch;
}

function branchGroup(branch: unknown): string | null {
	if (!isRecord(branch)) return null;
	if (Array.isArray(branch.required) && branch.required.length && branch.required.every((k) => typeof k === "string")) return branch.required.join(", ");
	const keys = isRecord(branch.properties) ? Object.keys(branch.properties) : [];
	return keys.length ? keys.join(", ") : null;
}

function combinatorNote(combinators: readonly string[], branchesOf: (k: string) => unknown[]): string {
	if (!combinators.includes("anyOf") && !combinators.includes("oneOf")) {
		return "Input constraint: all listed parameters apply together (flattened from a JSON Schema allOf).";
	}
	const key = combinators.includes("oneOf") ? "oneOf" : "anyOf";
	const rule = key === "oneOf" ? "Provide parameters for exactly one of" : "Provide parameters for at least one of";
	const groups = [...new Set(branchesOf(key).map(branchGroup).filter((g): g is string => g !== null))];
	if (!groups.length) return `Input constraint: ${rule} the documented parameter groups (flattened from a JSON Schema ${key}).`;
	return `Input constraint: ${rule}: ${groups.map((g) => `(${g})`).join(" or ")}.`;
}

/** Flattens top-level `anyOf`/`oneOf`/`allOf` into a plain `type: "object"` JSON Schema for MCP. */
export function flattenSchema(raw: unknown): { schema: Record<string, unknown>; note?: string } {
	const base: Record<string, unknown> = isRecord(raw) ? raw : { type: "object", properties: {} };
	const combinators = ROOT_COMBINATORS.filter((k) => k in base);
	if (!combinators.length) {
		return { schema: base.type === "object" ? base : { ...base, type: "object", properties: isRecord(base.properties) ? base.properties : {} } };
	}
	const { anyOf: _a, oneOf: _o, allOf: _l, ...rest } = base;
	const branchesOf = (k: string) => (Array.isArray(base[k]) ? (base[k] as unknown[]).map((b) => resolveLocalRef(b, base)) : []);
	const properties: Record<string, unknown> = {};
	const required: string[] = [];
	const addProps = (src: unknown) => {
		if (!isRecord(src) || !isRecord(src.properties)) return;
		for (const [k, v] of Object.entries(src.properties)) if (!(k in properties)) properties[k] = v;
	};
	const addReq = (src: unknown) => {
		if (!isRecord(src) || !Array.isArray(src.required)) return;
		for (const k of src.required) if (typeof k === "string" && !required.includes(k)) required.push(k);
	};
	addProps(base);
	for (const k of combinators) for (const b of branchesOf(k)) addProps(b);
	addReq(base);
	for (const b of branchesOf("allOf")) addReq(b);
	const flat: Record<string, unknown> = { ...rest, type: "object", properties };
	if (required.length) flat.required = required;
	else delete flat.required;
	return { schema: flat, note: combinatorNote(combinators, branchesOf) };
}

// ---- detecting bridge MCP tool calls in agy permission requests ----

/**
 * Whether an agy permission request's `toolCall` is invoking a tool on our own `deckhand-pi` MCP
 * bridge (so `agy-approvals.ts` auto-allows it and lets pi execute it under pi's own policies).
 */
export function isBridgeMcpCall(tc: any, bridge: { server: string; hasTool: (name: string) => boolean } | undefined): string | undefined {
	if (!bridge || !tc || typeof tc !== "object") return undefined;
	const input = isRecord(tc.rawInput) ? tc.rawInput : undefined;
	const str = (v: unknown) => (typeof v === "string" && v.trim() ? v.trim() : undefined);
	const server = str(input?.ServerName) ?? str(input?.serverName) ?? str(input?.server_name) ?? str(input?.server);
	const tool = str(input?.ToolName) ?? str(input?.toolName) ?? str(input?.tool_name) ?? str(input?.tool);
	if (server === bridge.server && tool && bridge.hasTool(tool)) return tool;
	// MCP tool name formatted as `mcp__<server>__<tool>` or `<server>:<tool>` / `<server>/<tool>`
	for (const raw of [tool, str(tc.title), str(tc.name), str(tc._meta?.toolName)]) {
		if (!raw) continue;
		const clean = raw.replace(/^run\s+/i, "").replace(/^mcp tool\s+/i, "").replace(/\?$/, "").trim();
		for (const prefix of [`mcp__${bridge.server}__`, `mcp_${bridge.server}_`, `${bridge.server}:`, `${bridge.server}/`]) {
			if (clean.startsWith(prefix)) {
				const name = clean.slice(prefix.length);
				if (bridge.hasTool(name)) return name;
			}
		}
		// agy sometimes titles an MCP call directly with the tool name (when kind is other / absent and no CommandLine)
		if (!input?.CommandLine && !input?.command && !input?.command_line && !input?.commandLine && (!tc.kind || tc.kind === "other")) {
			if (bridge.hasTool(clean)) return clean;
		}
	}
	return undefined;
}

// ---- budget-aware tool planning & gateway ----

export interface WireToolDef {
	name: string;
	description: string;
	inputSchema: Record<string, unknown>;
}

export interface BridgeToolPlan {
	/** Tools declared directly on MCP `tools/list` (excluding the gateway tool). */
	direct: WireToolDef[];
	/** Tools reachable through `deckhand_tool` (sorted by name). */
	gatewayOnly: WireToolDef[];
	/** The `deckhand_tool` gateway definition when `gatewayOnly.length > 0`, else undefined. */
	gateway?: WireToolDef;
	/** Exact MCP `tools/list` wire definitions (`direct`, plus `gateway` when present). */
	wireTools: WireToolDef[];
	/** Sum of `measureWireToolBytes` across `wireTools` (including `gateway` when present). */
	directBytes: number;
	/** Sum of `measureWireToolBytes` across all input tools before budgeting. */
	totalInputBytes: number;
}

const MAX_GATEWAY_SEARCH_RESULTS = 20;

/** Top-level keys a gateway `call` may carry (`toolSummary` is injected by agy). `query` belongs to `search` only. */
const GATEWAY_CALL_KEYS = new Set(["action", "name", "arguments", "toolSummary"]);

const GATEWAY_PARAMETERS: Record<string, unknown> = {
	type: "object",
	properties: {
		action: {
			type: "string",
			enum: ["search", "describe", "call"],
			description: "search: find tools by keyword; describe: get full parameter schema; call: execute a tool",
		},
		query: {
			type: "string",
			description: "Search text (for action: search)",
		},
		name: {
			type: "string",
			description: "Tool name (for action: describe or call)",
		},
		arguments: {
			type: "object",
			additionalProperties: true,
			description: "Tool arguments object (for action: call)",
		},
	},
	required: ["action"],
};

const cmpName = (a: string, b: string): number => (a < b ? -1 : a > b ? 1 : 0);

function toWireTool(t: PiToolDef): WireToolDef {
	const { schema, note } = flattenSchema(t.parameters);
	return {
		name: t.name,
		description: [note, t.description ?? ""].filter(Boolean).join("\n\n"),
		inputSchema: schema,
	};
}

/** Measures a wire tool definition in the exact `{"name","description","parameters"}` JSON byte shape agy stores. */
export function measureWireToolBytes(wire: Pick<WireToolDef, "name" | "description" | "inputSchema">): number {
	return Buffer.byteLength(
		JSON.stringify({ name: wire.name, description: wire.description, parameters: wire.inputSchema }),
		"utf8",
	);
}

/** Measures a pi tool definition after flattening/defaults, matching agy's on-disk schema byte size. */
export function measureToolBytes(tool: PiToolDef): number {
	return measureWireToolBytes(toWireTool(tool));
}

function formatBoundedToolNameList(
	names: Iterable<string>,
	totalCount: number,
	maxBytes: number,
	suffixFn: (omitted: number) => string,
): string {
	if (totalCount <= 0) return "";
	const included: string[] = [];
	const itemBytes: number[] = [];
	let usedBytes = 0;
	let overflowed = false;

	for (const name of names) {
		const sep = included.length === 0 ? 0 : 2;
		const b = Buffer.byteLength(name, "utf8");
		if (usedBytes + sep + b > maxBytes) {
			overflowed = true;
			break;
		}
		included.push(name);
		itemBytes.push(b);
		usedBytes += sep + b;
	}

	if (!overflowed) return included.join(", ");

	while (included.length > 0) {
		const omitted = totalCount - included.length;
		const suffixBytes = Buffer.byteLength(`, ${suffixFn(omitted)}`, "utf8");
		if (usedBytes + suffixBytes <= maxBytes) break;
		const poppedBytes = itemBytes.pop()!;
		included.pop();
		usedBytes -= poppedBytes + (included.length > 0 ? 2 : 0);
	}
	const omitted = totalCount - included.length;
	const suffix = suffixFn(omitted);
	return included.length > 0 ? `${included.join(", ")}, ${suffix}` : suffix;
}

function buildGatewayWireTool(gatewayOnlyNames: Iterable<string>, totalCount: number): WireToolDef {
	const nameList = formatBoundedToolNameList(
		gatewayOnlyNames,
		totalCount,
		BRIDGE_GATEWAY_NAMES_MAX_BYTES,
		(omitted) => `...and ${omitted} more; use action "search"`,
	);
	return {
		name: BRIDGE_GATEWAY_TOOL,
		description:
			`Gateway to additional real Deckhand/pi tools in this session that are callable only through this tool. ` +
			`Use action "describe" with name to inspect a tool's schema (or "search" with query to find tools), ` +
			`then "call" with name and arguments to run it. ` +
			`Available tools: ${nameList}`,
		inputSchema: GATEWAY_PARAMETERS,
	};
}

function* keysWithout(keys: Iterable<string>, exclude: string): Generator<string> {
	for (const k of keys) {
		if (k !== exclude) yield k;
	}
}

/**
 * Deterministically plans which bridged tools are declared directly on MCP `tools/list` within
 * `budgetBytes` and which remain reachable through the `deckhand_tool` gateway.
 *
 * - When all tools (active + deferred) fit within `budgetBytes`, every tool is declared directly
 *   (sorted by name) and no gateway tool is added.
 * - Otherwise, room is reserved for `deckhand_tool`, priority tools are taken in `priorityTools`
 *   order while they fit regardless of exposure (skipping any that do not fit and still trying
 *   later ones), and remaining space is filled with active (non-deferred) non-priority tools
 *   smallest-first (ties broken by name). All other deferred tools stay gateway-only.
 */
export function planBridgeTools(
	tools: readonly PiToolDef[],
	opts: { budgetBytes?: number; priorityTools?: readonly string[]; deferredTools?: ReadonlySet<string> } = {},
): BridgeToolPlan {
	const budgetBytes = opts.budgetBytes ?? BRIDGE_EAGER_BUDGET_BYTES;
	const priorityTools = opts.priorityTools ?? BRIDGE_PRIORITY_TOOLS;
	const deferredTools = opts.deferredTools;

	const byName = new Map<string, { wire: WireToolDef; bytes: number }>();
	for (const t of tools) {
		if (!t?.name || t.name === BRIDGE_GATEWAY_TOOL) continue;
		const wire = toWireTool(t);
		byName.set(wire.name, { wire, bytes: measureWireToolBytes(wire) });
	}
	const entries = [...byName.values()].sort((a, b) => cmpName(a.wire.name, b.wire.name));
	const totalInputBytes = entries.reduce((sum, e) => sum + e.bytes, 0);

	if (totalInputBytes <= budgetBytes) {
		const direct = entries.map((e) => e.wire);
		return {
			direct,
			gatewayOnly: [],
			gateway: undefined,
			wireTools: direct,
			directBytes: totalInputBytes,
			totalInputBytes,
		};
	}

	const remaining = new Map(entries.map((e) => [e.wire.name, e]));
	const direct: WireToolDef[] = [];
	let directBytesOnly = 0;
	const minGatewayBytes = measureWireToolBytes(buildGatewayWireTool([], 0));

	const tryTake = (name: string): boolean => {
		const entry = remaining.get(name);
		if (!entry) return false;
		if (directBytesOnly + entry.bytes + minGatewayBytes > budgetBytes) return false;
		const gwBytes = measureWireToolBytes(buildGatewayWireTool(keysWithout(remaining.keys(), name), remaining.size - 1));
		if (directBytesOnly + entry.bytes + gwBytes <= budgetBytes) {
			remaining.delete(name);
			direct.push(entry.wire);
			directBytesOnly += entry.bytes;
			return true;
		}
		return false;
	};

	const prioritySet = new Set(priorityTools);
	for (const name of priorityTools) {
		tryTake(name);
	}

	const nonPriorityActive = [...remaining.values()]
		.filter((e) => !prioritySet.has(e.wire.name) && !deferredTools?.has(e.wire.name))
		.sort((a, b) => a.bytes - b.bytes || cmpName(a.wire.name, b.wire.name));
	for (const entry of nonPriorityActive) {
		if (directBytesOnly + entry.bytes + minGatewayBytes > budgetBytes) break;
		tryTake(entry.wire.name);
	}

	const gatewayOnly = [...remaining.values()].map((e) => e.wire);
	const gateway = buildGatewayWireTool(remaining.keys(), remaining.size);
	const gatewayBytes = measureWireToolBytes(gateway);

	return {
		direct,
		gatewayOnly,
		gateway,
		wireTools: [...direct, gateway],
		directBytes: directBytesOnly + gatewayBytes,
		totalInputBytes,
	};
}

function summarizeDescription(desc: string, maxLen = 160): string {
	const clean = desc.replace(/\s+/g, " ").trim();
	if (!clean) return "(no description)";
	const sentenceEnd = /[.!?](?:\s|$)/.exec(clean);
	if (sentenceEnd && sentenceEnd.index + 1 <= maxLen) return clean.slice(0, sentenceEnd.index + 1);
	return clean.length > maxLen ? `${clean.slice(0, maxLen - 1)}…` : clean;
}

function editDistance(a: string, b: string): number {
	const m = a.length;
	const n = b.length;
	let prev = Array.from({ length: n + 1 }, (_, j) => j);
	let curr = new Array<number>(n + 1);
	for (let i = 1; i <= m; i++) {
		curr[0] = i;
		const ca = a.charCodeAt(i - 1);
		for (let j = 1; j <= n; j++) {
			const cost = ca === b.charCodeAt(j - 1) ? 0 : 1;
			curr[j] = Math.min(prev[j] + 1, curr[j - 1] + 1, prev[j - 1] + cost);
		}
		[prev, curr] = [curr, prev];
	}
	return prev[n];
}

function findCloseToolMatches(target: string, candidates: readonly string[], limit = 5): string[] {
	const q = target.toLowerCase();
	if (!q) return candidates.slice(0, limit);
	const qTokens = new Set(q.split(/[_-]+/).filter(Boolean));
	const scored: { name: string; score: number }[] = [];
	for (const name of candidates) {
		const c = name.toLowerCase();
		if (c === q) {
			scored.push({ name, score: 0 });
			continue;
		}
		if (c.startsWith(q) || q.startsWith(c)) {
			scored.push({ name, score: 1 });
			continue;
		}
		if (c.includes(q) || q.includes(c)) {
			scored.push({ name, score: 2 });
			continue;
		}
		const cTokens = c.split(/[_-]+/).filter(Boolean);
		const shared = cTokens.filter((t) => qTokens.has(t)).length;
		if (shared > 0) {
			scored.push({ name, score: 3 - Math.min(shared, 2) * 0.25 });
			continue;
		}
		const maxLen = Math.max(q.length, c.length);
		const maxDist = Math.max(2, Math.floor(maxLen * 0.4));
		if (Math.abs(q.length - c.length) <= maxDist) {
			const d = editDistance(q, c);
			if (d <= maxDist) scored.push({ name, score: 4 + d / maxLen });
		}
	}
	scored.sort((a, b) => a.score - b.score || cmpName(a.name, b.name));
	return scored.slice(0, limit).map((s) => s.name);
}

function formatUnknownToolError(target: string, allCallableNames: readonly string[]): string {
	const close = findCloseToolMatches(target, allCallableNames);
	return close.length
		? `Unknown pi tool: "${target}". Close matches: ${close.join(", ")}.`
		: `Unknown pi tool: "${target}".`;
}

// ---- loopback TCP MCP bridge ----

/**
 * Starts a local authenticated TCP MCP server and writes a 0600 config file for `agy-mcp-stdio.mjs`.
 * `onToolCall(name, args)` is called for each MCP `tools/call` and may park until pi returns the result.
 */
export async function createPiToolBridge(
	initialTools: PiToolDef[],
	onToolCall: (name: string, args: Record<string, unknown>) => Promise<McpCallResult>,
	opts: {
		serverName?: string;
		instructions?: string;
		budgetBytes?: number;
		priorityTools?: readonly string[];
		deferredTools?: ReadonlySet<string>;
		/** Block agy's built-in subagent tools via `nodelegate:<tool>` whenever no Deckhand replacement is reachable. */
		noDelegate?: boolean;
		/** Optional existing per-session deny-list holder (reused when a no-delegation session started without a bridge). */
		denyFile?: DenyListFile;
		/** Optional atomic write override for tests (defaults to writeFileSync 0600 + renameSync). */
		writeDenyFile?: (tmp: string, dest: string, content: string) => void;
		/** Optional error callback for tests when writing a no-delegation deny file fails. */
		onDenyWriteError?: (err: unknown, dest: string) => void;
	} = {},
): Promise<PiToolBridge> {
	const serverName = opts.serverName ?? BRIDGE_MCP_SERVER;
	let currentInstructions = opts.instructions;
	let currentDeferredTools = opts.deferredTools;
	const planWith = (list: readonly PiToolDef[], deferredTools = currentDeferredTools) =>
		planBridgeTools(list, { budgetBytes: opts.budgetBytes, priorityTools: opts.priorityTools, deferredTools });
	let plan = planWith(initialTools);
	let directByName = new Map<string, WireToolDef>();
	let gatewayOnlyByName = new Map<string, WireToolDef>();
	let allByName = new Map<string, WireToolDef>();
	const applyPlan = (nextPlan: BridgeToolPlan) => {
		plan = nextPlan;
		directByName = new Map(plan.direct.map((t) => [t.name, t]));
		gatewayOnlyByName = new Map(plan.gatewayOnly.map((t) => [t.name, t]));
		allByName = new Map([...directByName, ...gatewayOnlyByName]);
	};
	applyPlan(plan);
	let toolKey = JSON.stringify(plan.wireTools);
	let toolsVersion = 1;
	const listWaiters = new Set<{ target: number; resolve: (ok: boolean) => void; timer: NodeJS.Timeout }>();
	const token = crypto.randomBytes(24).toString("hex");
	const sockets = new Set<net.Socket>();
	/** Authenticated client sockets mapped to the last `tools/list` snapshot served on that socket. */
	const authed = new Map<net.Socket, { version: number; directTools: ReadonlySet<string>; hasGateway: boolean }>();
	let syncDenyList = () => {};

	const maxListedVersion = (): number => {
		let max = 0;
		for (const v of authed.values()) if (v.version > max) max = v.version;
		return max;
	};

	const settleWaiters = (ok: boolean) => {
		for (const w of [...listWaiters]) {
			if (!ok || maxListedVersion() >= w.target) {
				clearTimeout(w.timer);
				listWaiters.delete(w);
				w.resolve(ok);
			}
		}
	};

	const notifyListWaiters = () => settleWaiters(true);

	const send = (sock: net.Socket, msg: unknown) => {
		if (!sock.destroyed) sock.write(`${JSON.stringify(msg)}\n`);
	};

	const invokeTool = async (name: string, args: Record<string, unknown>): Promise<McpCallResult> => {
		try {
			const res = await onToolCall(name, args);
			return {
				content: res.content.length ? res.content : [{ type: "text", text: "" }],
				...(res.isError ? { isError: true } : {}),
			};
		} catch (e) {
			return {
				content: [{ type: "text", text: `Error running ${name}: ${(e as Error)?.message ?? e}` }],
				isError: true,
			};
		}
	};

	const handleGatewayCall = async (args: Record<string, unknown>): Promise<McpCallResult> => {
		const action = typeof args.action === "string" ? args.action.trim() : "";
		const allCallableNames = [...allByName.keys()].sort(cmpName);

		if (action === "search") {
			const rawQuery = typeof args.query === "string" ? args.query.trim() : "";
			const q = rawQuery.toLowerCase();
			const terms = q ? q.split(/\s+/).filter(Boolean) : [];
			const searchPool = plan.gatewayOnly.length > 0 ? plan.gatewayOnly : plan.direct;
			const nameMatches: WireToolDef[] = [];
			const descMatches: WireToolDef[] = [];
			for (const t of searchPool) {
				if (terms.length === 0) {
					nameMatches.push(t);
					continue;
				}
				const nl = t.name.toLowerCase();
				const haystack = `${nl}\n${t.description.toLowerCase()}`;
				if (!terms.every((term) => haystack.includes(term))) continue;
				if (terms.every((term) => nl.includes(term))) nameMatches.push(t);
				else descMatches.push(t);
			}
			const matches = [...nameMatches, ...descMatches];
			if (matches.length === 0) {
				const close = findCloseToolMatches(rawQuery, searchPool.map((t) => t.name));
				const hint = close.length ? ` Close matches: ${close.join(", ")}.` : "";
				return { content: [{ type: "text", text: `No gateway tools matched "${rawQuery}".${hint}` }] };
			}
			const shown = matches.slice(0, MAX_GATEWAY_SEARCH_RESULTS);
			const lines = shown.map((t) => `- ${t.name}: ${summarizeDescription(t.description)}`);
			if (matches.length > shown.length) {
				lines.push(`... and ${matches.length - shown.length} more match(es); refine your query.`);
			}
			return { content: [{ type: "text", text: lines.join("\n") }] };
		}

		if (action === "describe") {
			const target = typeof args.name === "string" ? args.name.trim() : "";
			if (!target) {
				return { content: [{ type: "text", text: 'Missing required parameter "name" for action "describe".' }], isError: true };
			}
			const gw = gatewayOnlyByName.get(target);
			if (gw) {
				return {
					content: [
						{
							type: "text",
							text: JSON.stringify({ name: gw.name, description: gw.description, parameters: gw.inputSchema }, null, 2),
						},
					],
				};
			}
			const direct = directByName.get(target);
			if (direct) {
				return {
					content: [
						{
							type: "text",
							text: `Tool "${direct.name}" is declared directly as mcp_${serverName}_${direct.name}.\n\n${JSON.stringify({ name: direct.name, description: direct.description, parameters: direct.inputSchema }, null, 2)}`,
						},
					],
				};
			}
			return { content: [{ type: "text", text: formatUnknownToolError(target, allCallableNames) }], isError: true };
		}

		if (action === "call") {
			const target = typeof args.name === "string" ? args.name.trim() : "";
			if (!target) {
				return { content: [{ type: "text", text: 'Missing required parameter "name" for action "call".' }], isError: true };
			}
			if (target === BRIDGE_GATEWAY_TOOL || !allByName.has(target)) {
				return { content: [{ type: "text", text: formatUnknownToolError(target, allCallableNames) }], isError: true };
			}
			const strayKeys = Object.keys(args).filter((k) => !GATEWAY_CALL_KEYS.has(k)).sort(cmpName);
			const expectedShape = `{"action":"call","name":"${target}","arguments":{...}}`;
			// A tool parameter placed beside `arguments` would be dropped silently: refuse instead, whatever `arguments` holds.
			if (strayKeys.length > 0) {
				return {
					content: [{ type: "text", text: `Unexpected top-level keys (${strayKeys.join(", ")}) in ${BRIDGE_GATEWAY_TOOL} call for "${target}". Pass tool parameters inside "arguments": ${expectedShape}.` }],
					isError: true,
				};
			}
			const rawArgs = args.arguments;
			let toolArgs: Record<string, unknown>;
			if (isRecord(rawArgs)) {
				toolArgs = rawArgs;
			} else if (typeof rawArgs === "string") {
				let parsed: unknown;
				try {
					parsed = JSON.parse(rawArgs);
				} catch {
					return {
						content: [{ type: "text", text: `Invalid "arguments" string for "${target}" (must parse to a JSON object). Expected ${expectedShape}.` }],
						isError: true,
					};
				}
				if (!isRecord(parsed)) {
					return {
						content: [{ type: "text", text: `Invalid "arguments" for "${target}" (parsed JSON must be an object). Expected ${expectedShape}.` }],
						isError: true,
					};
				}
				toolArgs = parsed;
			} else if (rawArgs === undefined) {
				toolArgs = {};
			} else {
				return {
					content: [{ type: "text", text: `Invalid "arguments" for "${target}" (must be an object). Expected ${expectedShape}.` }],
					isError: true,
				};
			}
			return invokeTool(target, toolArgs);
		}

		return {
			content: [{ type: "text", text: `Invalid ${BRIDGE_GATEWAY_TOOL} action "${action}". Expected "search", "describe", or "call".` }],
			isError: true,
		};
	};

	const handleJsonRpc = async (sock: net.Socket, msg: any) => {
		const id = msg?.id;
		const method = msg?.method;
		if (typeof method !== "string") return;
		if (method === "notifications/initialized" || method === "notifications/cancelled") return;
		if (method === "initialize") {
			return send(sock, {
				jsonrpc: "2.0",
				id,
				result: {
					protocolVersion: typeof msg?.params?.protocolVersion === "string" ? msg.params.protocolVersion : "2024-11-05",
					capabilities: { tools: { listChanged: true } },
					serverInfo: { name: serverName, version: "0.1.0" },
					...(currentInstructions ? { instructions: currentInstructions } : {}),
				},
			});
		}
		if (method === "ping") return send(sock, { jsonrpc: "2.0", id, result: {} });
		if (method === "tools/list") {
			const ver = toolsVersion;
			send(sock, { jsonrpc: "2.0", id, result: { tools: plan.wireTools } });
			const prev = authed.get(sock);
			if (prev) {
				authed.set(sock, {
					version: Math.max(prev.version, ver),
					directTools: new Set(directByName.keys()),
					hasGateway: plan.gateway !== undefined,
				});
				syncDenyList();
				if (ver > prev.version) notifyListWaiters();
			}
			return;
		}
		if (method === "tools/call") {
			const name = String(msg?.params?.name ?? "");
			const args = isRecord(msg?.params?.arguments) ? msg.params.arguments : {};
			if (name === BRIDGE_GATEWAY_TOOL && allByName.size > 0) {
				const res = await handleGatewayCall(args);
				return send(sock, { jsonrpc: "2.0", id, result: res });
			}
			if (!allByName.has(name)) {
				return send(sock, {
					jsonrpc: "2.0",
					id,
					result: { content: [{ type: "text", text: `Unknown pi tool: ${name}` }], isError: true },
				});
			}
			const res = await invokeTool(name, args);
			send(sock, { jsonrpc: "2.0", id, result: res });
			return;
		}
		if (id !== undefined) send(sock, { jsonrpc: "2.0", id, error: { code: -32601, message: `Method not found: ${method}` } });
	};

	const server = net.createServer((sock) => {
		sockets.add(sock);
		sock.setEncoding("utf8");
		let buf = "";
		let isAuthed = false;
		sock.on("data", (chunk: string) => {
			buf += chunk;
			for (;;) {
				const nl = buf.indexOf("\n");
				if (nl < 0) break;
				const line = buf.slice(0, nl).trim();
				buf = buf.slice(nl + 1);
				if (!line) continue;
				let parsed: any;
				try {
					parsed = JSON.parse(line);
				} catch {
					continue;
				}
				if (!isAuthed) {
					if (parsed?.auth === token) {
						isAuthed = true;
						authed.set(sock, { version: 0, directTools: new Set(), hasGateway: false });
					} else {
						sock.destroy();
						return;
					}
					continue;
				}
				void handleJsonRpc(sock, parsed);
			}
		});
		const dropSocket = () => {
			sockets.delete(sock);
			if (authed.delete(sock)) syncDenyList();
		};
		sock.on("close", dropSocket);
		sock.on("error", dropSocket);
	});

	await new Promise<void>((resolve, reject) => {
		server.once("error", reject);
		server.listen(0, "127.0.0.1", () => {
			server.off("error", reject);
			resolve();
		});
	});
	const addr = server.address();
	const port = typeof addr === "object" && addr ? addr.port : 0;

	const dir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-agymcp-"));
	fs.chmodSync(dir, 0o700);
	const cfgPath = path.join(dir, "mcp.json");
	fs.writeFileSync(cfgPath, `${JSON.stringify({ port, token })}\n`, { mode: 0o600 });

	const hasTool = (name: string) => allByName.has(name) || (allByName.size > 0 && name === BRIDGE_GATEWAY_TOOL);
	const isReplacementReachable = (name: string): boolean => {
		if (!allByName.has(name)) return false;
		for (const view of authed.values()) {
			if (view.version > 0 && (view.hasGateway || view.directTools.has(name))) return true;
		}
		return false;
	};

	const noDelegate = opts.noDelegate === true;
	const externalDenyFile = opts.denyFile;
	const denyFile =
		externalDenyFile ??
		createDenyListFile({
			dir,
			noDelegate,
			writeDenyFile: opts.writeDenyFile,
			onWriteError: opts.onDenyWriteError,
		});
	const denyListPath = denyFile.path;
	let cleaned = false;
	const writeDenyList = (): boolean => {
		if (cleaned) return false;
		return denyFile.update(deniedAgyBuiltins(isReplacementReachable, { noDelegate }));
	};
	syncDenyList = () => {
		writeDenyList();
	};
	if (!writeDenyList() && noDelegate && !denyFile.ready) {
		cleaned = true;
		if (!externalDenyFile) denyFile.cleanupSync();
		try {
			fs.rmSync(dir, { recursive: true, force: true });
		} catch {}
		await new Promise<void>((resolve) => server.close(() => resolve()));
		throw new Error(NO_DELEGATE_DENY_WRITE_ERROR);
	}

	const cleanupSync = () => {
		if (cleaned) return;
		cleaned = true;
		if (!externalDenyFile) denyFile.cleanupSync();
		try {
			fs.rmSync(dir, { recursive: true, force: true });
		} catch {}
	};

	return {
		serverName,
		mcpServerSpec: {
			name: serverName,
			command: process.execPath,
			args: [path.join(integrationDir(), "lib", "agy-mcp-stdio.mjs"), cfgPath], // through core/current (integration-dir.ts)
			env: [],
		},
		denyListPath,
		setInstructions(instructions: string | undefined) {
			currentInstructions = instructions;
		},
		setTools(next: PiToolDef[], setOpts?: { deferredTools?: ReadonlySet<string> }) {
			if (setOpts !== undefined) currentDeferredTools = setOpts.deferredTools;
			const nextPlan = planWith(next);
			applyPlan(nextPlan);
			writeDenyList();
			const nextKey = JSON.stringify(nextPlan.wireTools);
			if (nextKey !== toolKey) {
				toolKey = nextKey;
				toolsVersion += 1;
				for (const sock of authed.keys()) send(sock, { jsonrpc: "2.0", method: "notifications/tools/list_changed" });
				return true;
			}
			return false;
		},
		hasClient() {
			return authed.size > 0;
		},
		isStale() {
			return maxListedVersion() < toolsVersion;
		},
		waitForRefresh(timeoutMs = 1500, signal?: AbortSignal) {
			const target = toolsVersion;
			if (maxListedVersion() >= target || timeoutMs <= 0 || signal?.aborted) {
				return Promise.resolve(maxListedVersion() >= target);
			}
			return new Promise<boolean>((resolve) => {
				const finish = (ok: boolean) => {
					clearTimeout(w.timer);
					listWaiters.delete(w);
					signal?.removeEventListener("abort", onAbort);
					resolve(ok);
				};
				const onAbort = () => finish(maxListedVersion() >= target);
				const w = {
					target,
					resolve: finish,
					timer: setTimeout(() => finish(maxListedVersion() >= target), timeoutMs),
				};
				w.timer.unref?.();
				signal?.addEventListener("abort", onAbort, { once: true });
				listWaiters.add(w);
			});
		},
		disconnectClients() {
			settleWaiters(false);
			for (const sock of [...sockets]) sock.destroy();
			sockets.clear();
			if (authed.size > 0) {
				authed.clear();
				writeDenyList();
			}
		},
		hasTool,
		async close() {
			for (const w of [...listWaiters]) {
				clearTimeout(w.timer);
				listWaiters.delete(w);
				w.resolve(false);
			}
			for (const sock of sockets) sock.destroy();
			sockets.clear();
			authed.clear();
			await new Promise<void>((resolve) => server.close(() => resolve()));
			cleanupSync();
		},
		cleanupSync,
	};
}
