// Deckhand's bundled and custom subagent definitions (registered at runtime with pi-subagents via
// `pi-subagents:runtime-agent-register:v1` by extensions/agents/index.ts), canonical YAML
// frontmatter parser, cross-provider/fallback model router, and bundled workflow skills/prompts
// discovered via `resources_discover`. Pure helpers so they are unit-tested without pi.
import { closeSync, constants, existsSync, fstatSync, lstatSync, opendirSync, openSync, readdirSync, readFileSync, readSync, realpathSync, statSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { redact } from "./guardrails.ts";
import { integrationDir } from "./integration-dir.ts";
import { deckhandEnv } from "./protocol.ts";

export const RUNTIME_AGENT_REGISTER_EVENT = "pi-subagents:runtime-agent-register:v1";
export const RUNTIME_AGENT_REGISTER_VERSION = 1;

export const DECKHAND_AGENT_ROLES = ["worker", "reviewer", "researcher", "simplifier"] as const;
export type DeckhandAgentRole = (typeof DECKHAND_AGENT_ROLES)[number];

/** Maximum UTF-8 byte length of a user-customized subagent role file (64 KiB). */
export const SUBAGENT_PROFILE_MAX_BYTES = 64 * 1024;
/** Bounded raw read cap so oversized files cannot exhaust memory before frontmatter parsing/capping. */
const RAW_PROFILE_READ_CAP = SUBAGENT_PROFILE_MAX_BYTES * 2;
const MAX_CUSTOM_AGENTS_PER_DIR = 64;
/**
 * Bounds on one scan of pi-subagents' own agent sources (`piConfiguredAgentFiles`). The file,
 * directory and package counts are totals over every source together, not per source.
 */
const PI_AGENT_SCAN_MAX_FILES = 512;
const PI_AGENT_SCAN_MAX_DIRS = 256;
const PI_AGENT_SCAN_MAX_DEPTH = 8;
/** Entries looked at in one directory. */
const PI_AGENT_SCAN_MAX_DIR_ENTRIES = 4096;
/** Entries taken from one list: a settings array, the matches of a `*`, a package's `agents`, the extra-dirs variable. */
const PI_AGENT_SCAN_MAX_LIST = 64;
const PI_AGENT_SCAN_MAX_PACKAGES = 1024;
const PI_AGENT_SCAN_PRUNED_DIRS = new Set([".git", "node_modules", ".pi", "sync-backups"]);
/** Bytes read of a pi `settings.json` or a `package.json`; a larger one is ignored. */
const PI_JSON_READ_CAP = 64 * 1024;
/** Bytes read of a pi agent file: its frontmatter has to end within them. */
const PI_AGENT_FRONTMATTER_READ_CAP = 16 * 1024;

/** Max positive 32-bit signed int (~24.8 days), so long worker/reviewer runs are not cut off early. */
export const DEFAULT_AGENT_TIMEOUT_MS = 2147483647;

/** Optional web tools (e.g. pi-web-access) added when loaded in pi. */
export const RESEARCHER_WEB_TOOLS = ["web_search", "source_check", "fetch_content", "get_search_content"] as const;

const VALID_HARNESSES = new Set(["pi", "claude", "agy", "copilot", "codex"]);
const VALID_THINKING_LEVELS = new Set(["off", "minimal", "low", "medium", "high", "xhigh", "max"]);
const AGENT_SLUG_RE = /^[a-z0-9][a-z0-9_-]{0,63}$/;

/** Atlas's desk skill is passed only to Atlas by core (`pi_integration_atlas_args`), not regular tabs. */
const ATLAS_SKILL = "deckhand-desk";


const YAML_EMPTY_FRONTMATTER_RE = /^\uFEFF?---[ \t]*\r?\n---[ \t]*(?:\r?\n|$)/;
const YAML_FRONTMATTER_RE = /^\uFEFF?---[ \t]*\r?\n(?![ \t]*\r?\n)([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/;
const YAML_KEY_LINE_RE = /^[A-Za-z_][A-Za-z0-9_-]*[ \t]*:/m;
const ACTIVE_DECKHAND_AGENT_RE = /<active_agent\s+name="deckhand\.(worker|reviewer|researcher|simplifier)"\s*\/>/;

const defaultBodyCache: Partial<Record<DeckhandAgentRole, string>> = {};

export interface AgentFrontmatter {
	name?: string;
	description?: string;
	mode?: "writer" | "read-only";
	model?: string;
	thinking?: string;
	fallbackModels?: string[];
	crossProvider?: boolean;
	tools?: string[];
	excludeTools?: string[];
	skills?: string[];
	mcpServers?: string[];
	harnesses?: string[];
	projects?: string[];
	async?: boolean;
	timeoutMs?: number;
}

export interface ParsedAgentMarkdown {
	frontmatter: AgentFrontmatter;
	body: string;
	hasFrontmatter: boolean;
}

export interface DeckhandRuntimeAgentDef {
	description: string;
	systemPrompt: string;
	tools?: readonly string[];
	excludeTools?: readonly string[];
	mcpDirectTools?: readonly string[];
	model?: string;
	thinking?: string | false;
	systemPromptMode?: "append" | "replace";
	inheritProjectContext?: boolean;
	inheritGlobalContext?: boolean;
	inheritSkills?: boolean;
	defaultContext?: "fresh" | "fork";
	defaultAsync?: boolean;
	defaultTimeoutMs?: number;
	acceptanceRole?: "writer" | "read-only";
	skills?: readonly string[];
	skillPath?: readonly string[];
	extensions?: readonly string[];
	subagentOnlyExtensions?: readonly string[];
}

export interface DeckhandAgentSpec {
	name: string;
	definition: DeckhandRuntimeAgentDef;
}

export interface LoadedUserAgentProfile {
	role: DeckhandAgentRole;
	body: string;
	customized: boolean;
	bodyCustomized: boolean;
	frontmatter: AgentFrontmatter;
	hasFrontmatter: boolean;
	path?: string;
	truncated?: boolean;
}

export interface ModelRef {
	provider?: string;
	id: string;
}

export interface ResolveSubagentModelInput {
	role?: string;
	fm?: Partial<AgentFrontmatter>;
	parentModel?: string | { provider?: string; id?: string };
	availableModels?: readonly (string | ModelRef)[];
}

export interface DeckhandAgentSpecsOptions {
	cwd?: string;
	dataDir?: string;
	projectTrusted?: boolean;
	parentModel?: string | { provider?: string; id?: string };
	availableModels?: readonly (string | ModelRef)[];
}

export interface RuntimeAgentRegistration {
	dispose(): void;
}

export interface RegisterSummary {
	registered: string[];
	skipped: string[];
	/** Specs left unregistered because the pi agent file at `path` already gives pi-subagents that name. */
	shadowed: { name: string; path: string }[];
	errors: { name: string; error: string }[];
	disposeAll(): void;
}

interface BuiltinRoleDefaults {
	description: string;
	mode: "writer" | "read-only";
	thinking: string;
	crossProvider: boolean;
	async: boolean;
	skills: readonly string[];
	webToolsByDefault: boolean;
}

const BUILTIN_DEFAULTS: Record<DeckhandAgentRole, BuiltinRoleDefaults> = {
	worker: {
		description:
			"Delegated implementation or investigation worker. Follows a complete brief, works only in its assigned cwd (a git worktree), commits locally, and reports evidence. Never pushes or merges unless the brief allows it.",
		mode: "writer",
		thinking: "medium",
		crossProvider: false,
		async: false,
		skills: ["worktree-discipline"],
		webToolsByDefault: false,
	},
	reviewer: {
		description:
			"Read-only adversarial reviewer for a change at an exact commit. Tries to break it and reports only evidenced findings with a verdict. Run it on a different model, ideally a different provider, than the author.",
		mode: "read-only",
		thinking: "high",
		crossProvider: true,
		async: false,
		skills: [],
		webToolsByDefault: false,
	},
	researcher: {
		description:
			"Read-only external research specialist for web, official docs, RFCs, papers, conference talks, and benchmarks, grounded in repo constraints with cited primary sources and tradeoffs.",
		mode: "read-only",
		thinking: "high",
		crossProvider: false,
		async: true,
		skills: [],
		webToolsByDefault: true,
	},
	simplifier: {
		description:
			"Fresh-context, read-only design and simplification critic. Called ad-hoc or automatically when multiple review rounds keep surfacing issues; steps back to propose a simpler design or pivot that still achieves the original goal.",
		mode: "read-only",
		thinking: "high",
		crossProvider: false,
		async: false,
		skills: [],
		webToolsByDefault: false,
	},
};

function workerFooter(waitTool: "subagent_wait" | "bg_wait" = "subagent_wait"): string {
	return `Runtime rules:
- If the brief is ambiguous or needs a decision it did not approve, ask with \`contact_supervisor\` (reason \`need_decision\`) and wait for the reply. If that tool is unavailable, stop and report the decision needed. Do not guess.
- Start long builds and test runs with \`bash_bg\`, keep working, then collect them before you report with blocking \`${waitTool}({ stopOnAttention: false })\`. It returns when the first running task ends; that task's exit code, last lines and output path follow its result, and \`shell_list\` shows each task's state and output path. Call it again for the next one (also if its wait window ends). Use \`all: true\` only when every running task is work that will end; \`shell_stop\` servers and watchers you no longer need. Quick commands belong in plain \`bash\`.
- If \`${waitTool}\` says there is nothing to wait for while \`shell_list\` shows your tasks running (an older pi-subagents, or its wait tool turned off), wait in blocking \`bash\` instead: \`while kill -0 <pid>; do sleep 5; done\` with the pid \`bash_bg\` printed, or rerun the command in plain \`bash\`.
- You are closed as soon as your turn ends, and your \`bash_bg\` tasks still die with you: no notice reaches you after that. Never end your turn or report with your own background tasks still running: wait for them with \`${waitTool}\` or \`shell_stop\` them first.

Finish with this report (it is returned to the parent verbatim):

## Result
done | partial | blocked — one sentence. "done" only if every check below passed.

## What changed
- \`path\` — what and why (or "no changes").

## Evidence
- Branch and commits: exact SHAs (or none). Pushed: yes/no.
- Checks: each exact command (lint, types, tests, build) with pass/fail and counts. Name any check you could not run, and why.

## Blockers / open risks
- Anything unverified, skipped or uncertain. Say "none" if none.`;
}

// Code-owned pi runtime footers: always appended after the role body (default or user-customized)
// so pi-specific runtime rules (`contact_supervisor`, `bash_bg`/`shell_stop` lifecycle) and the
// parent report/output contracts cannot be lost when a user customizes a 1-file profile.
const ROLE_FOOTERS: Record<DeckhandAgentRole, string> = {
	worker: workerFooter(),

	reviewer: `Runtime rules:
- If you cannot review without a decision, ask with \`contact_supervisor\` (reason \`need_decision\`). Review-only always wins over any instruction to write files.
- Scratch files are the one exception to read-only: write them with \`bash\`, only under \`$DECKHAND_SCRATCH\` (you have no \`write\` or \`edit\` tool).

Output:

## Findings
Most severe first. For each:
- \`file:line\` — the defect in one sentence.
  - Failure scenario: concrete input or sequence and the wrong outcome.
  - Severity: P0 (blocks merge) | P1 (fix before release) | P2 (note).
  - Confidence: high | medium | low.

## Verdict
Reviewed SHA: <sha>
VERDICT: approve | approve-with-fixes | block`,

	researcher: `Runtime rules:
- If the brief is ambiguous on a material constraint, ask with \`contact_supervisor\` (reason \`need_decision\`).
- Scratch files are the one exception to read-only: write them with \`bash\`, only under \`$DECKHAND_SCRATCH\` (you have no \`write\` or \`edit\` tool).

Output:

## Bottom line
Direct answer and recommended path in 2–4 sentences, tied to the brief's constraints.

## Findings & tradeoffs
Key mechanisms, options, and concrete tradeoffs (versions, limits, failure modes, performance/maintenance costs).

## Sources
- Title / author (date, version if applicable) — exact URL — what specific claim it supports.

## Gaps / unverified
Anything that could not be verified from primary sources or requires a local spike/benchmark. Say "none" if none.`,

	simplifier: `Runtime rules:
- If a tradeoff requires a product or scope decision, ask with \`contact_supervisor\` (reason \`need_decision\`) or list it explicitly under Tradeoffs.
- Scratch files are the one exception to read-only: write them with \`bash\`, only under \`$DECKHAND_SCRATCH\` (you have no \`write\` or \`edit\` tool).

Output:

## Root cause of complexity
Why the current implementation is tangled or why review findings keep recurring (2–5 bullets tied to concrete files/symbols).

## Proposed simplification / pivot
The simpler design or architectural pivot (or why \`keep-current\` is better): what changes, what gets deleted/collapsed, and which recurring failure modes it eliminates while preserving the original goal.

## Tradeoffs & invariants preserved
What invariants are kept, what (if anything) changes or is traded off, and any edge cases to watch.

## Bounded implementation sketch
Concrete file-level steps a worker can execute if the parent approves (omit if \`keep-current\`).

## Verdict
VERDICT: simplify | pivot | keep-current`,
};

export function isValidAgentSlug(slug: string): boolean {
	return AGENT_SLUG_RE.test(slug);
}

/** Returns the bundled harness-neutral default role body from `lib/agent-defaults/<role>.md`. */
export function defaultAgentBody(role: DeckhandAgentRole): string {
	const cached = defaultBodyCache[role];
	if (cached !== undefined) return cached;
	const filePath = path.join(integrationDir(), "lib", "agent-defaults", `${role}.md`); // through core/current (integration-dir.ts)
	const text = readFileSync(filePath, "utf8").replace(/\r\n/g, "\n").trim();
	if (!text) throw new Error(`Bundled default agent body is empty: ${filePath}`);
	defaultBodyCache[role] = text;
	return text;
}

/**
 * Strips optional leading YAML frontmatter (`--- ... ---`) from markdown text.
 * Leaves ordinary markdown starting with a horizontal rule (`---\n\n...`) untouched by requiring
 * either an empty frontmatter block (`---\n---`) or a non-blank first line with at least one `key:` line.
 */
export function stripYamlFrontmatter(text: string): string {
	if (YAML_EMPTY_FRONTMATTER_RE.test(text)) {
		return text.replace(YAML_EMPTY_FRONTMATTER_RE, "");
	}
	const m = YAML_FRONTMATTER_RE.exec(text);
	if (!m || !YAML_KEY_LINE_RE.test(m[1])) return text;
	return text.slice(m[0].length);
}

// ---- YAML frontmatter parser ----

function stripInlineComment(raw: string): string {
	const s = raw.trim();
	if (!s) return "";
	if (s[0] === '"' || s[0] === "'") return s;
	for (let i = 0; i < s.length; i++) {
		if (s[i] === "#" && (i === 0 || s[i - 1] === " " || s[i - 1] === "\t")) {
			return s.slice(0, i).trim();
		}
	}
	return s;
}

function unquoteYaml(raw: string): string {
	const s = raw.trim();
	if (s.length >= 2 && s[0] === '"') {
		let out = "";
		let i = 1;
		let closed = false;
		while (i < s.length) {
			if (s[i] === "\\" && i + 1 < s.length) {
				const nx = s[i + 1];
				if (nx === '"') out += '"';
				else if (nx === "\\") out += "\\";
				else if (nx === "n") out += "\n";
				else if (nx === "r") out += "\r";
				else if (nx === "t") out += "\t";
				else out += nx;
				i += 2;
			} else if (s[i] === '"') {
				closed = true;
				i += 1;
				break;
			} else {
				out += s[i];
				i += 1;
			}
		}
		if (closed) {
			const rest = s.slice(i).trimStart();
			if (!rest || rest.startsWith("#")) return out;
		}
	}
	if (s.length >= 2 && s[0] === "'") {
		let out = "";
		let i = 1;
		let closed = false;
		while (i < s.length) {
			if (s[i] === "'") {
				if (i + 1 < s.length && s[i + 1] === "'") {
					out += "'";
					i += 2;
				} else {
					closed = true;
					i += 1;
					break;
				}
			} else {
				out += s[i];
				i += 1;
			}
		}
		if (closed) {
			const rest = s.slice(i).trimStart();
			if (!rest || rest.startsWith("#")) return out;
		}
	}
	return stripInlineComment(s);
}

function parseYamlBool(raw: string): boolean | undefined {
	const s = unquoteYaml(raw).toLowerCase();
	if (s === "true" || s === "yes") return true;
	if (s === "false" || s === "no") return false;
	return undefined;
}

function parseYamlInlineList(raw: string): string[] {
	const s = stripInlineComment(raw);
	if (!s) return [];
	if (s.length >= 2 && s[0] === "[" && s[s.length - 1] === "]") {
		const inner = s.slice(1, -1).trim();
		if (!inner) return [];
		const out: string[] = [];
		let i = 0;
		while (i < inner.length) {
			while (i < inner.length && (inner[i] === " " || inner[i] === "\t" || inner[i] === ",")) i++;
			if (i >= inner.length) break;
			if (inner[i] === '"' || inner[i] === "'") {
				const q = inner[i];
				const start = i++;
				while (i < inner.length) {
					if (q === '"' && inner[i] === "\\" && i + 1 < inner.length) {
						i += 2;
						continue;
					}
					if (q === "'" && inner[i] === "'" && inner[i + 1] === "'") {
						i += 2;
						continue;
					}
					if (inner[i] === q) {
						i++;
						break;
					}
					i++;
				}
				const item = unquoteYaml(inner.slice(start, i));
				if (item) out.push(item);
			} else {
				const start = i;
				while (i < inner.length && inner[i] !== ",") i++;
				const item = inner.slice(start, i).trim();
				if (item) out.push(item);
			}
		}
		return out;
	}
	return s
		.split(",")
		.map((part) => unquoteYaml(part))
		.filter((item) => item.length > 0);
}

function parseYamlBlockList(lines: readonly string[], startIdx: number): { items: string[]; nextIdx: number } {
	const items: string[] = [];
	let j = startIdx;
	while (j < lines.length) {
		const lt = lines[j].trim();
		if (!lt || lt.startsWith("#")) {
			j++;
			continue;
		}
		if (lt.startsWith("- ")) {
			const item = unquoteYaml(lt.slice(2));
			if (item) items.push(item);
			j++;
			continue;
		}
		if (lt === "-") {
			j++;
			continue;
		}
		break;
	}
	return { items, nextIdx: j };
}

function parseBlockScalarHeader(v: string): { folded: boolean; explicitIndent: number } | undefined {
	if (!v || (v[0] !== ">" && v[0] !== "|")) return undefined;
	const folded = v[0] === ">";
	const rest = v.slice(1);
	let seenChomp = false;
	let seenIndent = false;
	let explicitIndent = 0;
	let i = 0;
	while (i < rest.length) {
		const c = rest[i];
		if ((c === "-" || c === "+") && !seenChomp) {
			seenChomp = true;
			i++;
		} else if (c >= "1" && c <= "9" && !seenIndent) {
			seenIndent = true;
			explicitIndent = Number(c);
			i++;
		} else {
			break;
		}
	}
	const tail = rest.slice(i).trim();
	if (tail && !tail.startsWith("#")) return undefined;
	return { folded, explicitIndent };
}

function parseYamlBlockScalar(
	lines: readonly string[],
	startIdx: number,
	folded: boolean,
	explicitIndent: number,
): { value: string; nextIdx: number } {
	let j = startIdx;
	while (j < lines.length) {
		const l = lines[j];
		if (!l.trim() || l[0] === " " || l[0] === "\t") {
			j++;
			continue;
		}
		break;
	}
	let last = j;
	while (last > startIdx && !lines[last - 1].trim()) last--;
	if (last <= startIdx) return { value: "", nextIdx: j };

	let baseIndent = explicitIndent;
	if (baseIndent <= 0) {
		let minInd = -1;
		for (let k = startIdx; k < last; k++) {
			const l = lines[k];
			if (!l.trim()) continue;
			let ind = 0;
			while (ind < l.length && (l[ind] === " " || l[ind] === "\t")) ind++;
			if (minInd < 0 || ind < minInd) minInd = ind;
		}
		baseIndent = Math.max(0, minInd);
	}

	const stripIndent = (l: string) => {
		const cap = Math.min(baseIndent, l.length);
		let s = 0;
		while (s < cap && (l[s] === " " || l[s] === "\t")) s++;
		return l.slice(s);
	};

	if (folded) {
		let out = "";
		let prevText = false;
		let blanks = 0;
		for (let k = startIdx; k < last; k++) {
			const l = lines[k];
			if (!l.trim()) {
				if (prevText) blanks++;
				continue;
			}
			if (prevText) out += blanks === 0 ? " " : "\n".repeat(blanks);
			out += stripIndent(l);
			prevText = true;
			blanks = 0;
		}
		return { value: out, nextIdx: j };
	}

	const outLines: string[] = [];
	for (let k = startIdx; k < last; k++) {
		const l = lines[k];
		outLines.push(l.trim() ? stripIndent(l) : "");
	}
	return { value: outLines.join("\n"), nextIdx: j };
}

/**
 * Parses a canonical Deckhand subagent `.md` file into structured YAML frontmatter + body.
 * Leaves plain markdown and horizontal rules (`---\n\n...`) untouched (`hasFrontmatter: false`).
 */
export function parseAgentMarkdown(raw: string): ParsedAgentMarkdown {
	const cleaned = raw.replace(/\0/g, "").replace(/^\uFEFF/, "").replace(/\r\n/g, "\n").replace(/\r/g, "\n");
	if (YAML_EMPTY_FRONTMATTER_RE.test(cleaned)) {
		return {
			frontmatter: {},
			body: cleaned.replace(YAML_EMPTY_FRONTMATTER_RE, "").trim(),
			hasFrontmatter: true,
		};
	}
	const m = YAML_FRONTMATTER_RE.exec(cleaned);
	if (!m || !YAML_KEY_LINE_RE.test(m[1])) {
		return { frontmatter: {}, body: cleaned.trim(), hasFrontmatter: false };
	}

	const fmLines = m[1].split("\n");
	const fm: AgentFrontmatter = {};
	const parseList = (v: string, idx: number): { items: string[]; nextIdx: number } => {
		const vc = stripInlineComment(v);
		if (!vc) return parseYamlBlockList(fmLines, idx + 1);
		return { items: parseYamlInlineList(vc), nextIdx: idx + 1 };
	};

	let i = 0;
	while (i < fmLines.length) {
		const l = fmLines[i];
		const lt = l.trim();
		if (!lt || lt.startsWith("#") || l[0] === " " || l[0] === "\t") {
			i++;
			continue;
		}
		const colon = lt.indexOf(":");
		if (colon <= 0) {
			i++;
			continue;
		}
		const k = lt.slice(0, colon).trim().toLowerCase();
		const v = lt.slice(colon + 1).trim();

		switch (k) {
			case "name":
				fm.name = unquoteYaml(v);
				i++;
				break;
			case "description": {
				const blk = parseBlockScalarHeader(v);
				if (blk) {
					const parsed = parseYamlBlockScalar(fmLines, i + 1, blk.folded, blk.explicitIndent);
					fm.description = parsed.value;
					i = parsed.nextIdx;
				} else {
					fm.description = unquoteYaml(v);
					i++;
				}
				break;
			}
			case "mode": {
				const norm = unquoteYaml(v).toLowerCase();
				if (norm === "writer") fm.mode = "writer";
				else if (norm === "read-only" || norm === "readonly") fm.mode = "read-only";
				i++;
				break;
			}
			case "model":
				fm.model = unquoteYaml(v);
				i++;
				break;
			case "thinking": {
				const norm = unquoteYaml(v).toLowerCase();
				if (VALID_THINKING_LEVELS.has(norm)) fm.thinking = norm;
				i++;
				break;
			}
			case "fallbackmodels":
			case "fallback_models": {
				const parsed = parseList(v, i);
				fm.fallbackModels = parsed.items;
				i = parsed.nextIdx;
				break;
			}
			case "crossprovider":
			case "cross_provider": {
				const b = parseYamlBool(v);
				if (b !== undefined) fm.crossProvider = b;
				i++;
				break;
			}
			case "tools": {
				const parsed = parseList(v, i);
				fm.tools = parsed.items;
				i = parsed.nextIdx;
				break;
			}
			case "excludetools":
			case "exclude_tools": {
				const parsed = parseList(v, i);
				fm.excludeTools = parsed.items;
				i = parsed.nextIdx;
				break;
			}
			case "skills": {
				const parsed = parseList(v, i);
				fm.skills = parsed.items;
				i = parsed.nextIdx;
				break;
			}
			case "mcpservers":
			case "mcp_servers": {
				const parsed = parseList(v, i);
				fm.mcpServers = parsed.items;
				i = parsed.nextIdx;
				break;
			}
			case "harnesses": {
				const parsed = parseList(v, i);
				const valid: string[] = [];
				for (const h of parsed.items) {
					const nh = h.toLowerCase();
					if (VALID_HARNESSES.has(nh) && !valid.includes(nh)) valid.push(nh);
				}
				fm.harnesses = valid;
				i = parsed.nextIdx;
				break;
			}
			case "projects": {
				const parsed = parseList(v, i);
				fm.projects = parsed.items;
				i = parsed.nextIdx;
				break;
			}
			case "async": {
				const b = parseYamlBool(v);
				if (b !== undefined) fm.async = b;
				i++;
				break;
			}
			case "timeoutms":
			case "timeout_ms": {
				const n = Number(unquoteYaml(v));
				if (Number.isInteger(n) && n >= 0) fm.timeoutMs = n;
				i++;
				break;
			}
			default:
				i++;
				break;
		}
	}

	return {
		frontmatter: fm,
		body: cleaned.slice(m[0].length).trim(),
		hasFrontmatter: true,
	};
}

// ---- Cross-provider & fallback model router ----

function formatModelRef(m: string | { provider?: string; id?: string } | undefined): string {
	if (!m) return "";
	if (typeof m === "string") return m.trim();
	const id = typeof m.id === "string" ? m.id.trim() : "";
	if (!id) return "";
	const prov = typeof m.provider === "string" ? m.provider.trim() : "";
	return prov && !id.includes("/") ? `${prov}/${id}` : id;
}

/**
 * Maps a model or provider string to its canonical provider family (`google`, `anthropic`,
 * `openai`, or the lowercased provider prefix).
 */
export function providerFamily(modelOrProvider: string): string {
	const s = modelOrProvider.trim().toLowerCase();
	if (!s) return "";
	const slash = s.indexOf("/");
	const prov = slash >= 0 ? s.slice(0, slash) : "";
	const id = slash >= 0 ? s.slice(slash + 1) : s;

	if (prov) {
		if (
			prov === "google" ||
			prov === "google-gemini-cli" ||
			prov === "google-vertex" ||
			prov === "google-antigravity" ||
			prov === "antigravity" ||
			prov.startsWith("antigravity-") ||
			prov.startsWith("antigravity:") ||
			prov === "agy"
		) {
			return "google";
		}
		if (prov === "anthropic" || prov === "claude-bridge" || prov.startsWith("claude-bridge-")) {
			return "anthropic";
		}
		if (prov === "openai" || prov === "openai-codex" || prov === "github-copilot" || prov === "copilot") {
			return "openai";
		}
		return prov;
	}

	if (id.startsWith("gemini")) return "google";
	if (id.startsWith("claude") || id === "sonnet" || id === "opus" || id === "haiku") return "anthropic";
	if (id.startsWith("gpt") || id.startsWith("o1") || id.startsWith("o3") || id.startsWith("o4") || id.includes("codex")) {
		return "openai";
	}
	return id;
}

/** Returns true for subscription-backed providers preferred over direct paid API providers. */
export function isSubscriptionProvider(model: string): boolean {
	const s = model.trim().toLowerCase();
	const slash = s.indexOf("/");
	if (slash < 0) return false;
	const prov = s.slice(0, slash);
	return (
		prov === "claude-bridge" ||
		prov.startsWith("claude-bridge-") ||
		prov === "antigravity" ||
		prov.startsWith("antigravity-") ||
		prov === "openai-codex" ||
		prov === "github-copilot"
	);
}

function matchAvailableModel(candidate: string, available: readonly string[]): string | undefined {
	const c = candidate.trim();
	if (!c) return undefined;
	const cLow = c.toLowerCase();

	// 1. Exact full match
	for (const a of available) {
		if (a.toLowerCase() === cLow) return a;
	}

	// 2. Bare model id or alias (e.g. "sonnet", "claude-opus-4-6") when candidate has no "/"
	if (!c.includes("/")) {
		const exactIdMatches: string[] = [];
		const aliasMatches: string[] = [];
		for (const a of available) {
			const slash = a.indexOf("/");
			const aid = (slash >= 0 ? a.slice(slash + 1) : a).toLowerCase();
			if (aid === cLow) exactIdMatches.push(a);
			else if (aid.includes(cLow)) aliasMatches.push(a);
		}
		const pickBest = (list: string[]): string | undefined => {
			if (!list.length) return undefined;
			const sub = list.find((m) => isSubscriptionProvider(m));
			return sub ?? list[0];
		};
		return pickBest(exactIdMatches) ?? pickBest(aliasMatches);
	}

	return undefined;
}

/**
 * Deterministic cross-provider & fallback model router:
 * - Starts from `fm.model` (unless empty or `"inherit"`) + `fm.fallbackModels`.
 * - Resolves against `availableModels` when provided, walking `fallbackModels` if the primary is absent.
 * - When `crossProvider` is enabled (explicit `fm.crossProvider: true`, or default `true` for
 *   built-in `reviewer` unless overridden by `crossProvider: false`), deprioritizes candidates
 *   sharing the parent session's provider family in favor of a different-provider candidate from
 *   `fallbackModels` or `availableModels` (preferring subscription providers over direct paid APIs).
 */
export function resolveSubagentModel(input: ResolveSubagentModelInput): string | undefined {
	const role = input.role?.trim().toLowerCase() ?? "";
	const fm = input.fm ?? {};
	const wantCrossProvider = fm.crossProvider !== undefined ? fm.crossProvider : role === "reviewer";
	const parentStr = formatModelRef(input.parentModel);
	const parentFam = parentStr ? providerFamily(parentStr) : "";

	const available: string[] | undefined =
		input.availableModels !== undefined
			? input.availableModels.map((m) => formatModelRef(m)).filter((s) => s.length > 0)
			: undefined;

	const rawCandidates: string[] = [];
	const pushUnique = (val: string | undefined) => {
		const t = val?.trim() ?? "";
		if (!t || t.toLowerCase() === "inherit") return;
		if (!rawCandidates.includes(t)) rawCandidates.push(t);
	};
	pushUnique(fm.model);
	for (const fb of fm.fallbackModels ?? []) pushUnique(fb);

	const resolvedCandidates: string[] = [];
	if (available && available.length > 0) {
		for (const c of rawCandidates) {
			const matched = matchAvailableModel(c, available);
			if (matched && !resolvedCandidates.includes(matched)) resolvedCandidates.push(matched);
		}
	} else {
		resolvedCandidates.push(...rawCandidates);
	}

	if (wantCrossProvider && parentFam) {
		// 1. Prefer the first explicit candidate from a different provider family.
		const crossCandidate = resolvedCandidates.find((c) => {
			const fam = providerFamily(c);
			return fam !== "" && fam !== parentFam;
		});
		if (crossCandidate) return crossCandidate;

		// 2. Otherwise auto-select from availableModels in a different provider family ONLY among
		//    subscription providers (claude-bridge/*, antigravity/*, openai-codex/*) so we NEVER
		//    silently bill a direct paid API key the user did not explicitly configure.
		if (available && available.length > 0) {
			const diffFamily = available.filter((m) => {
				const fam = providerFamily(m);
				return fam !== "" && fam !== parentFam;
			});
			if (diffFamily.length > 0) {
				const concreteSub = diffFamily.find((m) => isSubscriptionProvider(m) && !m.toLowerCase().endsWith("/default"));
				if (concreteSub) return concreteSub;
				const anySub = diffFamily.find((m) => isSubscriptionProvider(m));
				if (anySub) return anySub;
			}
		}

		// 3. No configured or subscription different-provider model exists; fall back to first
		//    available explicit candidate (or undefined to inherit cleanly).
		return resolvedCandidates[0];
	}

	return resolvedCandidates[0];
}

// ---- System prompt & file-safety helpers ----

function isValidSystemPrompt(prompt: unknown): prompt is string {
	return typeof prompt === "string" && prompt.trim().length > 0 && !prompt.includes("\0");
}

function composeSystemPrompt(
	role: DeckhandAgentRole,
	body: string,
	waitTool: "subagent_wait" | "bg_wait" = "subagent_wait",
): string {
	const footer = role === "worker" ? workerFooter(waitTool) : ROLE_FOOTERS[role];
	return `${body.trim()}\n\n${footer}`;
}

/** Composes the built-in default system prompt (default role body + code-owned pi runtime footer). */
export function composeDefaultSystemPrompt(role: DeckhandAgentRole): string {
	return composeSystemPrompt(role, defaultAgentBody(role));
}

/**
 * Determines from a subagent child's actual launched system prompt whether it is running a
 * customized `deckhand.<role>` 1-file profile (so parent and child always agree even if disk files
 * change mid-turn). Returns `false` for unmodified Deckhand roles and non-Deckhand agents.
 */
export function isCustomizedDeckhandChildPrompt(prompt: unknown): boolean {
	if (typeof prompt !== "string") return false;
	const m = ACTIVE_DECKHAND_AGENT_RE.exec(prompt);
	if (!m) return false;
	const role = m[1] as DeckhandAgentRole;
	const afterTag = prompt
		.slice(m.index + m[0].length)
		.replace(/\r\n/g, "\n")
		.trimStart();
	const def = composeDefaultSystemPrompt(role);
	return !afterTag.startsWith(def);
}

function trimIncompleteTrailingUtf8(buf: Buffer): Buffer {
	if (buf.length === 0) return buf;
	let i = buf.length - 1;
	let cont = 0;
	while (i > 0 && cont < 3 && (buf[i] & 0xc0) === 0x80) {
		i--;
		cont++;
	}
	const lead = buf[i];
	let expected = 1;
	if (lead < 0x80) expected = 1;
	else if ((lead & 0xe0) === 0xc0) expected = 2;
	else if ((lead & 0xf0) === 0xe0) expected = 3;
	else if ((lead & 0xf8) === 0xf0) expected = 4;
	else return buf.subarray(0, i);
	return i + expected > buf.length ? buf.subarray(0, i) : buf;
}

function truncateUtf8AtLineBoundary(text: string, maxBytes: number): { text: string; truncated: boolean } {
	if (maxBytes <= 0) return { text: "", truncated: text.length > 0 };
	const buf = Buffer.from(text, "utf8");
	if (buf.length <= maxBytes) return { text, truncated: false };
	let end = maxBytes;
	while (end > 0 && (buf[end] & 0xc0) === 0x80) end--;
	let prefix = buf.subarray(0, end).toString("utf8");
	const nl = prefix.lastIndexOf("\n");
	if (nl > 0 && nl >= Math.floor(prefix.length * 0.5)) {
		prefix = prefix.slice(0, nl);
	}
	return { text: prefix.trimEnd(), truncated: true };
}

function verifyNonSymlinkDir(dirPath: string): { dev: bigint; ino: bigint } | undefined {
	let lst: ReturnType<typeof lstatSync>;
	try {
		lst = lstatSync(dirPath, { bigint: true });
	} catch {
		return undefined;
	}
	if (lst.isSymbolicLink() || !lst.isDirectory()) return undefined;
	let fd: number;
	try {
		fd = openSync(dirPath, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_DIRECTORY ?? 0));
	} catch {
		return undefined;
	}
	try {
		const fst = fstatSync(fd, { bigint: true });
		if (!fst.isDirectory() || fst.dev !== lst.dev || fst.ino !== lst.ino) return undefined;
		return { dev: fst.dev, ino: fst.ino };
	} catch {
		return undefined;
	} finally {
		closeSync(fd);
	}
}

function readAgentFileSafeInDirs(
	parentDir: string,
	agentsDir: string,
	slug: string,
): { raw: string; path: string } | undefined {
	if (!isValidAgentSlug(slug)) return undefined;
	const parentId = verifyNonSymlinkDir(parentDir);
	if (!parentId) return undefined;
	const agentsId = verifyNonSymlinkDir(agentsDir);
	if (!agentsId) return undefined;

	const filePath = path.join(agentsDir, `${slug}.md`);
	let fd: number;
	try {
		fd = openSync(filePath, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0));
	} catch {
		return undefined;
	}
	try {
		const st = fstatSync(fd);
		if (!st.isFile()) return undefined;

		const buf = Buffer.alloc(RAW_PROFILE_READ_CAP);
		let n = 0;
		for (let r: number; n < buf.length && (r = readSync(fd, buf, n, buf.length - n, n)) > 0; ) {
			n += r;
		}

		// Re-verify parent directories did not change between dir check and file open.
		const parentAfter = lstatSync(parentDir, { bigint: true });
		const agentsAfter = lstatSync(agentsDir, { bigint: true });
		if (
			parentAfter.isSymbolicLink() ||
			!parentAfter.isDirectory() ||
			parentAfter.dev !== parentId.dev ||
			parentAfter.ino !== parentId.ino ||
			agentsAfter.isSymbolicLink() ||
			!agentsAfter.isDirectory() ||
			agentsAfter.dev !== agentsId.dev ||
			agentsAfter.ino !== agentsId.ino
		) {
			return undefined;
		}

		let slice = buf.subarray(0, n);
		if (n === buf.length) slice = trimIncompleteTrailingUtf8(slice);
		return { raw: slice.toString("utf8"), path: filePath };
	} catch {
		return undefined;
	} finally {
		closeSync(fd);
	}
}

function readProfileFileSafe(notesDir: string, slug: string): { raw: string; path: string } | undefined {
	const root = notesDir.trim();
	if (!root) return undefined;
	const instructionsDir = path.join(root, "instructions");
	const agentsDir = path.join(instructionsDir, "agents");
	return readAgentFileSafeInDirs(instructionsDir, agentsDir, slug);
}

/**
 * Walks up from `cwd` to the nearest git root (directory containing `.git`) and returns the
 * `<root>/.deckhand/agents` directory if `.deckhand` and `.deckhand/agents` exist as verified
 * non-symlink directories. Outside a git repo, checks `<cwd>/.deckhand/agents` only.
 */
export function findProjectAgentsDir(cwd?: string): string | undefined {
	const trimmed = cwd?.trim();
	if (!trimmed) return undefined;
	let dir: string;
	try {
		dir = path.resolve(trimmed);
	} catch {
		return undefined;
	}

	// Walk up to git root (or stop at filesystem root)
	let cur = dir;
	let gitRoot: string | undefined;
	for (let depth = 0; depth < 64; depth++) {
		if (existsSync(path.join(cur, ".git"))) {
			gitRoot = cur;
			break;
		}
		const parent = path.dirname(cur);
		if (parent === cur) break;
		cur = parent;
	}

	const checkRoot = (root: string): string | undefined => {
		const dh = path.join(root, ".deckhand");
		const ag = path.join(dh, "agents");
		if (verifyNonSymlinkDir(dh) && verifyNonSymlinkDir(ag)) return ag;
		return undefined;
	};

	if (gitRoot) {
		// Check from cwd up to gitRoot (nearest wins)
		let p = dir;
		for (let depth = 0; depth < 64; depth++) {
			const found = checkRoot(p);
			if (found) return found;
			if (p === gitRoot) break;
			const parent = path.dirname(p);
			if (parent === p) break;
			p = parent;
		}
		return undefined;
	}
	return checkRoot(dir);
}

function canonicalPath(p: string): string {
	let s = p.trim();
	if (s === "~") s = os.homedir();
	else if (s.startsWith("~/")) s = path.join(os.homedir(), s.slice(2));
	try {
		return realpathSync(s).replace(/\/+$/, "");
	} catch {
		return path.resolve(s).replace(/\/+$/, "");
	}
}

function matchesProjectScope(projects: readonly string[] | undefined, cwd?: string): boolean {
	if (!projects || projects.length === 0) return true;
	if (!cwd?.trim()) return false;
	const canonCwd = canonicalPath(cwd);
	for (const proj of projects) {
		if (!proj.trim()) continue;
		const canonProj = canonicalPath(proj);
		if (canonCwd === canonProj || canonCwd.startsWith(`${canonProj}${path.sep}`)) return true;
	}
	return false;
}

function matchesPiHarness(harnesses: readonly string[] | undefined): boolean {
	if (!harnesses || harnesses.length === 0) return true;
	return harnesses.includes("pi");
}

function stringArraysEqual(a: readonly string[] | undefined, b: readonly string[]): boolean {
	if (!a) return b.length === 0;
	if (a.length !== b.length) return false;
	for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
	return true;
}

function frontmatterOverridesBuiltin(role: DeckhandAgentRole, fm: AgentFrontmatter): boolean {
	const def = BUILTIN_DEFAULTS[role];
	if (fm.description && fm.description !== def.description) return true;
	if (fm.mode && fm.mode !== def.mode) return true;
	if (fm.model && fm.model.trim() !== "") return true;
	if (fm.thinking && fm.thinking !== def.thinking) return true;
	if (fm.fallbackModels && fm.fallbackModels.length > 0) return true;
	if (fm.crossProvider !== undefined && fm.crossProvider !== def.crossProvider) return true;
	if (fm.tools && fm.tools.length > 0) return true;
	if (fm.excludeTools && fm.excludeTools.length > 0) return true;
	if (fm.skills !== undefined && !stringArraysEqual(fm.skills, def.skills)) return true;
	if (fm.mcpServers !== undefined) return true;
	if (fm.harnesses && fm.harnesses.length > 0) return true;
	if (fm.projects && fm.projects.length > 0) return true;
	if (fm.async !== undefined && fm.async !== def.async) return true;
	if (fm.timeoutMs !== undefined && fm.timeoutMs > 0) return true;
	return false;
}

function loadUserAgentProfile(role: DeckhandAgentRole, notesDir?: string): LoadedUserAgentProfile {
	const fallbackBody = defaultAgentBody(role);
	if (!notesDir?.trim()) {
		return { role, body: fallbackBody, customized: false, bodyCustomized: false, frontmatter: {}, hasFrontmatter: false };
	}

	const read = readProfileFileSafe(notesDir, role);
	if (!read) {
		return { role, body: fallbackBody, customized: false, bodyCustomized: false, frontmatter: {}, hasFrontmatter: false };
	}

	const parsed = parseAgentMarkdown(read.raw);
	let body = parsed.body;
	let truncated = false;
	if (body) {
		body = redact(body, true);
		const capped = truncateUtf8AtLineBoundary(body, SUBAGENT_PROFILE_MAX_BYTES);
		body = capped.text.trim();
		truncated = capped.truncated;
	}

	const fmCustomized = parsed.hasFrontmatter && frontmatterOverridesBuiltin(role, parsed.frontmatter);
	const bodyCustomized = body.length > 0 && body !== fallbackBody.trim();
	const effectiveBody = bodyCustomized ? body : fallbackBody;
	const customized = fmCustomized || bodyCustomized;

	return {
		role,
		body: effectiveBody,
		customized,
		bodyCustomized,
		frontmatter: parsed.frontmatter,
		hasFrontmatter: parsed.hasFrontmatter,
		...(customized ? { path: read.path } : {}),
		...(truncated ? { truncated: true } : {}),
	};
}

/**
 * Loads all 4 Deckhand subagent role profiles from `<notesDir>/instructions/agents/<role>.md`.
 * Missing, symlinked, non-regular, empty, or byte-identical-to-default files fall back cleanly to
 * the bundled defaults with `customized: false`.
 */
export function loadUserAgentProfiles(notesDir?: string): Record<DeckhandAgentRole, LoadedUserAgentProfile> {
	return {
		worker: loadUserAgentProfile("worker", notesDir),
		reviewer: loadUserAgentProfile("reviewer", notesDir),
		researcher: loadUserAgentProfile("researcher", notesDir),
		simplifier: loadUserAgentProfile("simplifier", notesDir),
	};
}

/** Returns true iff `<notesDir>/instructions/agents/<role>.md` is a valid customized profile. */
export function hasCustomizedAgentProfile(role: DeckhandAgentRole, notesDir?: string): boolean {
	return loadUserAgentProfile(role, notesDir).customized;
}

interface LoadedCustomAgent {
	project?: boolean;
	slug: string;
	body: string;
	frontmatter: AgentFrontmatter;
	path: string;
}

function scanCustomAgentsInDir(parentDir: string, agentsDir: string): LoadedCustomAgent[] {
	if (!verifyNonSymlinkDir(parentDir) || !verifyNonSymlinkDir(agentsDir)) return [];
	let entries: string[];
	try {
		entries = readdirSync(agentsDir)
			.filter((name) => !name.startsWith(".") && name.endsWith(".md"))
			.sort();
	} catch {
		return [];
	}

	const builtinSet = new Set<string>(DECKHAND_AGENT_ROLES);
	const out: LoadedCustomAgent[] = [];
	for (const name of entries) {
		if (out.length >= MAX_CUSTOM_AGENTS_PER_DIR) break;
		const slug = name.slice(0, -3);
		if (!isValidAgentSlug(slug) || builtinSet.has(slug)) continue;
		const read = readAgentFileSafeInDirs(parentDir, agentsDir, slug);
		if (!read) continue;
		const parsed = parseAgentMarkdown(read.raw);
		const redacted = parsed.body ? redact(parsed.body, true) : "";
		const capped = truncateUtf8AtLineBoundary(redacted, SUBAGENT_PROFILE_MAX_BYTES).text.trim();
		if (!capped) continue;
		out.push({ slug, body: capped, frontmatter: parsed.frontmatter, path: read.path });
	}
	return out;
}

function discoverCustomAgents(notesDir?: string, cwd?: string, projectTrusted?: boolean): LoadedCustomAgent[] {
	const bySlug = new Map<string, LoadedCustomAgent>();

	// 1. Global custom agents: <notesDir>/instructions/agents/*.md
	if (notesDir?.trim()) {
		const instDir = path.join(notesDir.trim(), "instructions");
		const agDir = path.join(instDir, "agents");
		for (const ag of scanCustomAgentsInDir(instDir, agDir)) {
			bySlug.set(ag.slug, ag);
		}
	}

	// 2. Project custom agents: <projectRoot>/.deckhand/agents/*.md (ONLY when project is trusted!)
	if (projectTrusted === true) {
		const projAgentsDir = findProjectAgentsDir(cwd);
		if (projAgentsDir) {
			const projDhDir = path.dirname(projAgentsDir);
			for (const ag of scanCustomAgentsInDir(projDhDir, projAgentsDir)) {
				bySlug.set(ag.slug, { ...ag, project: true });
			}
		}
	}

	return [...bySlug.values()].sort((a, b) => a.slug.localeCompare(b.slug));
}

/**
 * Loads the parsed canonical YAML frontmatter for an active agent name (e.g. `"deckhand.worker"`
 * or a custom slug `"blender-artist"`). Used by Antigravity MCP scoping in child sessions.
 * Only checks `<projectRoot>/.deckhand/agents/` when `projectTrusted === true`.
 */
export function loadAgentFrontmatterByName(
	agentName: string,
	notesDir?: string,
	cwd?: string,
	projectTrusted?: boolean,
): AgentFrontmatter | undefined {
	const name = agentName.trim();
	if (!name) return undefined;
	if (name.startsWith("deckhand.")) {
		const role = name.slice("deckhand.".length) as DeckhandAgentRole;
		if ((DECKHAND_AGENT_ROLES as readonly string[]).includes(role)) {
			const prof = loadUserAgentProfile(role, notesDir);
			return prof.hasFrontmatter ? prof.frontmatter : undefined;
		}
	}
	if (!isValidAgentSlug(name)) return undefined;
	if (projectTrusted === true) {
		const projAgentsDir = findProjectAgentsDir(cwd);
		if (projAgentsDir) {
			const read = readAgentFileSafeInDirs(path.dirname(projAgentsDir), projAgentsDir, name);
			if (read) {
				const parsed = parseAgentMarkdown(read.raw);
				return parsed.hasFrontmatter ? parsed.frontmatter : undefined;
			}
		}
	}
	if (notesDir?.trim()) {
		const read = readProfileFileSafe(notesDir, name);
		if (read) {
			const parsed = parseAgentMarkdown(read.raw);
			return parsed.hasFrontmatter ? parsed.frontmatter : undefined;
		}
	}
	return undefined;
}

function dirSignature(prefix: string, parentDir: string, agentsDir: string): string {
	let parentPart: string;
	try {
		const st = lstatSync(parentDir, { bigint: true });
		if (st.isSymbolicLink()) return `${prefix}:parent:symlink:${st.dev}:${st.ino}:${st.mtimeNs}`;
		if (!st.isDirectory()) return `${prefix}:parent:other:${st.mode}:${st.dev}:${st.ino}`;
		parentPart = `${prefix}:parent:dir:${st.dev}:${st.ino}`;
	} catch {
		return `${prefix}:parent:missing`;
	}

	let agentsPart: string;
	try {
		const st = lstatSync(agentsDir, { bigint: true });
		if (st.isSymbolicLink()) return `${parentPart}|${prefix}:agents:symlink:${st.dev}:${st.ino}:${st.mtimeNs}`;
		if (!st.isDirectory()) return `${parentPart}|${prefix}:agents:other:${st.mode}:${st.dev}:${st.ino}`;
		agentsPart = `${prefix}:agents:dir:${st.dev}:${st.ino}:${st.mtimeNs}`;
	} catch {
		return `${parentPart}|${prefix}:agents:missing`;
	}

	const parts = [parentPart, agentsPart];
	let files: string[];
	try {
		files = readdirSync(agentsDir)
			.filter((n) => !n.startsWith(".") && n.endsWith(".md"))
			.sort();
	} catch {
		return parts.join("|");
	}
	for (const name of files) {
		const p = path.join(agentsDir, name);
		try {
			const st = lstatSync(p, { bigint: true });
			if (st.isSymbolicLink()) parts.push(`${name}:symlink:${st.dev}:${st.ino}:${st.mtimeNs}`);
			else if (!st.isFile()) parts.push(`${name}:other:${st.mode}:${st.dev}:${st.ino}`);
			else parts.push(`${name}:file:${st.dev}:${st.ino}:${st.size}:${st.mtimeNs}:${st.ctimeNs}`);
		} catch {
			parts.push(`${name}:missing`);
		}
	}
	return parts.join("|");
}

// ---- pi-subagents' configured file agents ----
//
// pi-subagents accepts a runtime registration whose name one of its configured (file) agents
// already uses, then throws "Runtime agent 'x' collides with configured agent 'x'" from
// `mergeRuntimeAgents` on every later discovery, which fails every `subagent` call in the session,
// Deckhand's built-in roles included. It has no override or conflict API, so the only way to keep
// the tool working is not to register that name. The usual cause is a pi agent adopted into
// `<notesDir>/instructions/agents/` whose `~/.pi/agent/agents/<slug>.md`, or a copy in a project's
// `.pi/agents/`, was left in place: the native file then keeps serving the name and Deckhand's
// profile waits until it is archived.
//
// Everything read here is someone else's file, a trusted project's included: reads are capped
// (`readRegularFileCapped`), and so is the scan as a whole (the PI_AGENT_SCAN_* bounds).

function expandHome(p: string): string {
	return p === "~" ? os.homedir() : p.startsWith("~/") ? path.join(os.homedir(), p.slice(2)) : p;
}

function piAgentDir(): string {
	return expandHome(process.env.PI_CODING_AGENT_DIR || path.join(os.homedir(), ".pi", "agent"));
}

/**
 * Up to `cap` bytes of a regular file, or undefined when it cannot be opened or is not one. These
 * paths follow symlinks, as pi-subagents does, so what a name leads to is checked on the open file:
 * a FIFO or a device is never read (O_NONBLOCK keeps the open itself from waiting on one), and a
 * large file costs `cap` bytes at most.
 */
function readRegularFileCapped(file: string, cap: number): { text: string; truncated: boolean } | undefined {
	let fd: number;
	try {
		fd = openSync(file, constants.O_RDONLY | (constants.O_NONBLOCK ?? 0));
	} catch {
		return undefined;
	}
	try {
		const st = fstatSync(fd);
		if (!st.isFile()) return undefined;
		const buf = Buffer.allocUnsafe(cap);
		let n = 0;
		for (let r: number; n < cap && (r = readSync(fd, buf, n, cap - n, n)) > 0; ) n += r;
		return { text: buf.toString("utf8", 0, n), truncated: st.size > cap };
	} catch {
		return undefined;
	} finally {
		closeSync(fd);
	}
}

/** The first PI_AGENT_SCAN_MAX_DIR_ENTRIES entries of a directory (none when it cannot be read), by name. */
function listDirCapped(dir: string) {
	const entries = [];
	let handle;
	try {
		handle = opendirSync(dir);
		for (let entry; entries.length < PI_AGENT_SCAN_MAX_DIR_ENTRIES && (entry = handle.readSync()); ) entries.push(entry);
	} catch {
		// unreadable: keep what was read
	} finally {
		try {
			handle?.closeSync();
		} catch {
			// already closed
		}
	}
	return entries.sort((x, y) => x.name.localeCompare(y.name));
}

/** Names of the directories (or links, which may lead to one) in `dir`. */
function subdirNames(dir: string): string[] {
	return listDirCapped(dir)
		.filter((entry) => entry.isDirectory() || entry.isSymbolicLink())
		.map((entry) => entry.name);
}

/** The first PI_AGENT_SCAN_MAX_LIST non-empty strings of a JSON array. */
function stringList(value: unknown): string[] {
	if (!Array.isArray(value)) return [];
	return value.filter((entry): entry is string => typeof entry === "string" && entry.trim() !== "").slice(0, PI_AGENT_SCAN_MAX_LIST);
}

const piJsonCache = new Map<string, { sig: string; value: unknown }>();

/**
 * What `pick` takes from a JSON file, read again only when the file's stat changes: undefined when
 * the file is missing, malformed, not a regular file, or larger than PI_JSON_READ_CAP. Only the
 * picked part is kept.
 */
function readJsonCached<T>(file: string, pick: (json: any) => T): T | undefined {
	let sig: string;
	try {
		const st = statSync(file, { bigint: true });
		sig = `${st.dev}:${st.ino}:${st.size}:${st.mtimeNs}`;
	} catch {
		piJsonCache.delete(file);
		return undefined;
	}
	const hit = piJsonCache.get(file);
	if (hit?.sig === sig) return hit.value as T | undefined;
	let value: T | undefined;
	try {
		const read = readRegularFileCapped(file, PI_JSON_READ_CAP);
		if (read && !read.truncated) value = pick(JSON.parse(read.text));
	} catch {
		value = undefined;
	}
	piJsonCache.set(file, { sig, value });
	return value;
}

/** What a pi `settings.json` says about agent sources: `subagents.agentScanDirs` and the `packages` sources. */
function pickPiSettings(json: any): { scanDirs: string[]; packages: string[] } {
	const packages = Array.isArray(json?.packages) ? json.packages.map((entry: any) => (typeof entry === "string" ? entry : entry?.source)) : [];
	return { scanDirs: stringList(json?.subagents?.agentScanDirs), packages: stringList(packages) };
}

/** The `agents` directories a pi package declares in its package.json (`pi-subagents` or `pi.subagents`). */
function pickPackageAgentDirs(json: any): string[] {
	return [json?.["pi-subagents"], json?.pi?.subagents].flatMap((declared) => stringList(declared?.agents));
}

/** One `subagents.agentScanDirs` entry of pi settings: a directory, or one `*` standing for each folder at that level. */
function expandAgentScanDir(pattern: string): string[] {
	const expanded = expandHome(pattern.trim()).replace(/[\\/]+/g, path.sep);
	if (!expanded) return [];
	const parts = expanded.split(path.sep);
	const star = parts.findIndex((part) => part.includes("*"));
	if (star < 0) return [path.resolve(expanded)];
	if (parts[star] !== "*" || expanded.indexOf("*") !== expanded.lastIndexOf("*")) return [];
	const base = path.resolve(parts.slice(0, star).join(path.sep) || path.sep);
	return subdirNames(base)
		.slice(0, PI_AGENT_SCAN_MAX_LIST)
		.map((name) => path.join(base, name, ...parts.slice(star + 1)));
}

/** One path segment taken from a package source in settings: plain name characters only, so a join cannot leave its folder. */
function safePathPart(part: string): boolean {
	return /^[A-Za-z0-9@._~-]+$/.test(part) && part !== "." && !part.includes("..");
}

/** Where pi keeps a `packages` entry of its settings: an `npm:` name, a `git:` spec or URL, or a path. */
function settingsPackageRoot(source: string, configDir: string): string | undefined {
	const spec = source.trim();
	if (spec.startsWith("npm:")) {
		const name = (/^@?[^@]+/.exec(spec.slice(4).trim())?.[0] ?? "").split("/");
		return name.length <= 2 && name.every(safePathPart) ? path.join(configDir, "npm", "node_modules", ...name) : undefined;
	}
	const git = spec.startsWith("git:") ? spec.slice(4).trim() : /^https?:\/\//i.test(spec) ? spec : undefined;
	if (git !== undefined) {
		let host: string;
		let repo: string;
		const scp = /^git@([^:]+):(.+)$/.exec(git);
		if (scp) {
			[, host, repo] = scp;
		} else if (/^[a-z][a-z0-9+.-]*:\/\//i.test(git)) {
			try {
				const url = new URL(git);
				host = url.hostname;
				repo = url.pathname;
			} catch {
				return undefined;
			}
		} else {
			const slash = git.indexOf("/");
			if (slash < 0) return undefined;
			host = git.slice(0, slash);
			repo = git.slice(slash + 1);
		}
		// The host too: `git@../../etc:a/b` must not name a folder outside `<config dir>/git`.
		const segments = [host, ...repo.replace(/^\/+/, "").replace(/[@#].*$/, "").replace(/\.git$/, "").split("/")];
		return segments.length >= 3 && segments.every(safePathPart) ? path.join(configDir, "git", ...segments) : undefined;
	}
	const file = expandHome(spec.startsWith("file:") ? spec.slice(5) : spec);
	if (path.isAbsolute(file)) return file;
	return /^\.\.?(\/|$)/.test(file) ? path.resolve(configDir, file) : undefined;
}

/**
 * The directories pi-subagents (0.84) loads file agents from, for a session in `cwd`.
 *
 * The user's own, always: `<agent dir>/agents` and `~/.agents`; `PI_SUBAGENT_EXTRA_AGENT_DIRS`;
 * `subagents.agentScanDirs` of `<agent dir>/settings.json`; and the `agents` directories that pi
 * packages declare in package.json, for the packages under `<agent dir>/npm` and those the settings
 * list.
 *
 * The project's, only when `projectTrusted === true`: `.pi/agents` and `.agents`, the scan dirs and
 * packages of `.pi/settings.json` and `.pi/npm`, and the project's own package.json. Without trust
 * nothing below `cwd` or above it is read: pi-subagents' `subagent` tool does not load an untrusted
 * project's agents either, and a repository must not be able to hold back `deckhand.worker` or send
 * this scan anywhere by what it checks in.
 *
 * For a trusted project this is deliberately a superset where that is cheaper than mirroring
 * pi-subagents: every directory from `cwd` up to home counts as a possible project root (its choice
 * depends on `projectRootResolution`), and `agentExcludeDirs` is not applied. Leaving a name
 * unregistered costs one profile; missing a collision costs every `subagent` call. Not covered:
 * packages in npm's global root, which pi-subagents finds by running `npm root -g`.
 */
function piConfiguredAgentDirs(cwd?: string, projectTrusted?: boolean): string[] {
	// A pi config dir (the agent dir, or a project's `.pi`): its settings' scan dirs and its packages,
	// those the settings name apart from the rest of `npm/node_modules` (mostly their dependencies).
	const seenScopeDirs = new Set<string>();
	const sourcesOf = (configDir: string, installedBudget: number) => {
		const settings = readJsonCached(path.join(configDir, "settings.json"), pickPiSettings);
		const modules = path.join(configDir, "npm", "node_modules");
		const installed: string[] = [];
		if (installedBudget > 0) {
			for (const name of subdirNames(modules).filter((n) => !n.startsWith("."))) {
				if (installed.length >= installedBudget) break;
				if (!name.startsWith("@")) {
					installed.push(path.join(modules, name));
				} else {
					if (seenScopeDirs.size >= PI_AGENT_SCAN_MAX_DIRS) continue;
					const scopeDir = path.join(modules, name);
					let scopeReal: string;
					try {
						scopeReal = realpathSync(scopeDir);
					} catch {
						continue;
					}
					if (seenScopeDirs.has(scopeReal)) continue;
					seenScopeDirs.add(scopeReal);
					for (const scoped of subdirNames(scopeDir)) {
						if (installed.length >= installedBudget) break;
						if (!scoped.startsWith(".")) installed.push(path.join(scopeDir, scoped));
					}
				}
			}
		}
		return {
			scanDirs: (settings?.scanDirs ?? []).flatMap(expandAgentScanDir).slice(0, PI_AGENT_SCAN_MAX_LIST),
			named: (settings?.packages ?? []).flatMap((source) => settingsPackageRoot(source, configDir) ?? []),
			installed,
		};
	};

	// Directories in pi-subagents' order of precedence (project, then user), so the first file found
	// for a name is the one it runs. Packages the other way round and the named ones first, so the
	// package and scope-dir caps are spent on the user's own before a project's `node_modules`.
	const user = sourcesOf(piAgentDir(), PI_AGENT_SCAN_MAX_PACKAGES);
	const dirs: string[] = [];
	const projectNamed: string[] = [];
	const projectInstalled: string[] = [];
	if (projectTrusted === true && cwd?.trim()) {
		const home = canonicalPath(os.homedir());
		let cur = path.resolve(cwd.trim());
		for (let depth = 0; depth < 64 && canonicalPath(cur) !== home; depth++) {
			const project = sourcesOf(path.join(cur, ".pi"), PI_AGENT_SCAN_MAX_PACKAGES - projectInstalled.length);
			dirs.push(path.join(cur, ".pi", "agents"), path.join(cur, ".agents"), ...project.scanDirs);
			projectNamed.push(cur, ...project.named);
			projectInstalled.push(...project.installed);
			const parent = path.dirname(cur);
			if (parent === cur) break;
			cur = parent;
		}
	}
	const extra = (process.env.PI_SUBAGENT_EXTRA_AGENT_DIRS ?? "")
		.split(path.delimiter)
		.map((dir) => dir.trim())
		.filter(Boolean)
		.slice(0, PI_AGENT_SCAN_MAX_LIST);
	dirs.push(path.join(piAgentDir(), "agents"), path.join(os.homedir(), ".agents"), ...user.scanDirs, ...extra);
	for (const root of [...user.named, ...projectNamed, ...user.installed, ...projectInstalled].slice(0, PI_AGENT_SCAN_MAX_PACKAGES)) {
		for (const entry of readJsonCached(path.join(root, "package.json"), pickPackageAgentDirs) ?? []) dirs.push(path.resolve(root, entry));
	}
	return dirs;
}

/**
 * The `.md` files under `piConfiguredAgentDirs`, each directory scanned recursively as pi-subagents
 * does (minus `.chain.md` and `.agents/skills`), with `sig` changing when the file does. A file
 * reached by several names (links) is listed once, under the first. The scan stops at
 * PI_AGENT_SCAN_MAX_DIRS directories read or PI_AGENT_SCAN_MAX_FILES files found, over all of them.
 */
function piConfiguredAgentFiles(cwd?: string, projectTrusted?: boolean): { path: string; sig: string }[] {
	const files: { path: string; sig: string }[] = [];
	const seenDirs = new Set<string>();
	const seenFiles = new Set<string>();
	let dirsRead = 0;
	const visit = (dir: string, depth: number) => {
		if (dirsRead >= PI_AGENT_SCAN_MAX_DIRS) return;
		try {
			const real = realpathSync(dir);
			if (seenDirs.has(real)) return;
			seenDirs.add(real);
		} catch {
			return;
		}
		dirsRead++;
		for (const entry of listDirCapped(dir)) {
			if (files.length >= PI_AGENT_SCAN_MAX_FILES) return;
			const p = path.join(dir, entry.name);
			const md = entry.name.endsWith(".md") && !entry.name.endsWith(".chain.md");
			let st;
			if (entry.isSymbolicLink() || (md && entry.isFile())) {
				// pi-subagents follows symlinks here; only names are taken from these files, never prompt text.
				try {
					st = statSync(p, { bigint: true });
				} catch {
					continue;
				}
			}
			if (st ? st.isDirectory() : entry.isDirectory()) {
				const skills = entry.name === "skills" && path.basename(dir).toLowerCase() === ".agents";
				if (depth < PI_AGENT_SCAN_MAX_DEPTH && !PI_AGENT_SCAN_PRUNED_DIRS.has(entry.name) && !skills) visit(p, depth + 1);
			} else if (md && st?.isFile()) {
				const id = `${st.dev}:${st.ino}`;
				if (seenFiles.has(id)) continue;
				seenFiles.add(id);
				files.push({ path: p, sig: `${id}:${st.size}:${st.mtimeNs}` });
			}
		}
	};
	for (const dir of piConfiguredAgentDirs(cwd, projectTrusted)) {
		if (dirsRead >= PI_AGENT_SCAN_MAX_DIRS || files.length >= PI_AGENT_SCAN_MAX_FILES) break;
		visit(dir, 0);
	}
	return files;
}

/**
 * The names pi-subagents would know one agent file by, i.e. the keys its collision check compares
 * (`identityKeys` in its runtime-agent-registry): frontmatter `name`, `<package>.<name>`, and
 * `aliases`/`alias`. Follows its line-based frontmatter reader, not YAML: a file without both
 * `name` and `description` is not an agent to it.
 */
function piAgentFileIdentityKeys(raw: string): string[] {
	const text = raw.replace(/\r\n/g, "\n");
	if (!text.startsWith("---")) return [];
	const end = text.indexOf("\n---", 3);
	if (end < 0) return [];
	const fm: Record<string, string> = {};
	let block: string | undefined; // key whose value continues on the indented lines below it
	for (const line of text.slice(4, end).split("\n")) {
		const trimmed = line.trim();
		if (!trimmed || trimmed.startsWith("#")) continue;
		const m = /^([\w-]+):\s*(.*)$/.exec(line);
		if (m) {
			const v = m[2].trim();
			block = v === "" || /^[>|]-?$/.test(v) ? m[1] : undefined;
			fm[m[1]] = block ? "" : v.length > 1 && (v[0] === '"' || v[0] === "'") && v.endsWith(v[0]) ? v.slice(1, -1) : v;
		} else if (!/^\s/.test(line)) {
			block = undefined;
		} else if (block) {
			fm[block] += `${trimmed}\n`;
		}
	}
	const name = fm.name?.trim();
	if (!name || !fm.description) return [];
	const pkg = (fm.package ?? "")
		.trim()
		.toLowerCase()
		.replace(/\s+/g, "-")
		.replace(/[^a-z0-9.-]/g, "")
		.replace(/-+/g, "-")
		.replace(/\.+/g, ".")
		.replace(/^[-.]+|[-.]+$/g, "");
	const aliases = (fm.aliases ?? fm.alias ?? "")
		.split("\n")
		.flatMap((item) => {
			const listItem = /^-\s+(.+)$/.exec(item.trim())?.[1];
			return (listItem === undefined ? item : /^["']/.test(listItem) ? listItem : listItem.replace(/(?:^|\s)#.*$/, "")).split(",");
		})
		.map((alias) => alias.trim())
		.filter(Boolean);
	return [name, ...(pkg ? [`${pkg}.${name}`] : []), ...aliases];
}

/** Every name or alias pi-subagents' file agents hold for a session in `cwd`, mapped to the defining file. */
function piConfiguredAgentKeys(cwd?: string, projectTrusted?: boolean): Map<string, string> {
	const keys = new Map<string, string>();
	for (const file of piConfiguredAgentFiles(cwd, projectTrusted)) {
		const read = readRegularFileCapped(file.path, PI_AGENT_FRONTMATTER_READ_CAP);
		for (const key of read ? piAgentFileIdentityKeys(read.text) : []) {
			if (!keys.has(key)) keys.set(key, file.path);
		}
	}
	return keys;
}

/**
 * Returns a lightweight `lstat`-based signature over `<notesDir>/instructions/agents/*.md` and
 * (when `projectTrusted === true`) `<projectRoot>/.deckhand/agents/*.md` so `extensions/agents/index.ts`
 * live-refreshes only when changed. pi-subagents' own agent files are part of it (the project's
 * only when `projectTrusted === true`): one appearing or being archived changes which names
 * Deckhand may register.
 */
export function agentProfilesSignature(notesDir?: string, cwd?: string, projectTrusted?: boolean): string {
	const segs: string[] = [];
	const root = notesDir?.trim();
	if (root) {
		const instructionsDir = path.join(root, "instructions");
		const agentsDir = path.join(instructionsDir, "agents");
		segs.push(dirSignature("global", instructionsDir, agentsDir));
	}
	if (projectTrusted === true) {
		const projAgents = findProjectAgentsDir(cwd);
		if (projAgents) {
			segs.push(dirSignature("proj", path.dirname(projAgents), projAgents));
		}
	}
	// Core atomically rotates and withdraws slug directories. Include the
	// parent stamps so an unchanged profile drops (or regains) its selection.
	for (const dir of managedSkillDirs()) {
		try {
			const st = lstatSync(dir, { bigint: true });
			segs.push(`skills:${dir}:${st.dev}:${st.ino}:${st.mtimeNs}`);
		} catch {
			segs.push(`skills:${dir}:missing`);
		}
	}
	const piFiles = piConfiguredAgentFiles(cwd, projectTrusted).map((file) => `${file.path}:${file.sig}`);
	if (piFiles.length > 0) segs.push(`pi:${piFiles.join("|")}`);
	return segs.join("||");
}

// Read the launch snapshot after protocol.ts has taken the environment into
// memory. A standalone pi has no Deckhand assignment filter. ["*"] means
// core could not read the catalog; even resources discovered on reload stay off.
export function launchOmissions(): Set<string> {
	try {
		const ids: unknown = JSON.parse(deckhandEnv("DECKHAND_TOOLS_OFF") || "[]");
		return new Set(Array.isArray(ids) ? ids.filter((id) => typeof id === "string") : []);
	} catch {
		return new Set();
	}
}

// ---- Tool & skill compilation ----

// Only core may grant managed mounts. In particular, never reconstruct a
// capability from a socket, a default data directory or a mutable Notes path.
export function managedSkillDirs(dataDir?: string): string[] {
	if (dataDir?.trim()) return ["pi", "pi-explicit"].map((d) => path.join(dataDir, "harness-skills", d));
	try {
		const dirs: unknown = JSON.parse(deckhandEnv("DECKHAND_PI_SKILL_DIRS") || "[]");
		return Array.isArray(dirs) ? dirs.filter((d) => typeof d === "string" && path.isAbsolute(d)) : [];
	} catch {
		return [];
	}
}

function isSkillDirSafe(dir: string, notesDir?: string): boolean {
	try {
		const lst = lstatSync(dir);
		if (lst.isSymbolicLink() || !lst.isDirectory() || lstatSync(path.dirname(dir)).isSymbolicLink()) return false;
		// A trusted project or bundled parent can itself alias Notes.
		if (notesDir && realpathSync(dir).startsWith(canonicalPath(path.join(notesDir, "skills")) + path.sep)) return false;
		const md = path.join(dir, "SKILL.md");
		const mdSt = lstatSync(md);
		return !mdSt.isSymbolicLink() && mdSt.isFile() && mdSt.nlink === 1;
	} catch {
		return false;
	}
}

function resolveSkillPaths(
	skills: readonly string[],
	integrationDir: string,
	notesDir?: string,
	dataDir?: string,
	cwd?: string,
	projectTrusted?: boolean,
): { skills: string[]; skillPath: string[] } {
	const outSkills: string[] = [];
	const outPaths: string[] = [];
	const seenPaths = new Set<string>();
	let projRoot: string | undefined;
	if (projectTrusted === true) {
		const projAgents = findProjectAgentsDir(cwd);
		projRoot = projAgents ? path.dirname(path.dirname(projAgents)) : cwd?.trim() ? path.resolve(cwd.trim()) : undefined;
	}
	const managed = managedSkillDirs(dataDir);
	const off = launchOmissions();

	for (const raw of skills) {
		const slug = raw.trim();
		if (!isValidAgentSlug(slug) || off.has(`skill:${slug}`)) continue;

		const candidates = [
			projRoot ? path.join(projRoot, ".deckhand", "skills", slug) : undefined,
			...managed.map((dir) => path.join(dir, slug)),
			path.resolve(integrationDir, "skills", slug),
		];
		for (const cand of candidates) {
			if (!cand) continue;
			if (isSkillDirSafe(cand, notesDir)) {
				if (!outSkills.includes(slug)) outSkills.push(slug);
				if (!seenPaths.has(cand)) {
					seenPaths.add(cand);
					outPaths.push(cand);
				}
				break;
			}
		}
	}
	return { skills: outSkills, skillPath: outPaths };
}

function expandPiToolToken(
	token: string,
	webTools: readonly string[],
	waitTool: "subagent_wait" | "bg_wait" = "subagent_wait",
): string[] {
	switch (token) {
		case "read":
			return ["read", "ls"];
		case "search":
			return ["grep", "find"];
		case "edit":
			return ["edit", "write"];
		case "execute":
			return ["bash"];
		case "web":
			return [...webTools];
		case "bg_wait":
		case "subagent_wait":
			return [waitTool];
		default:
			return [token];
	}
}

function compileAgentDef(params: {
	role?: DeckhandAgentRole;
	slug: string;
	description: string;
	systemPrompt: string;
	inheritGlobalContext: boolean;
	fm: AgentFrontmatter;
	integrationDir: string;
	webTools: readonly string[];
	waitTool: "subagent_wait" | "bg_wait";
	notesDir?: string;
	options?: DeckhandAgentSpecsOptions;
}): DeckhandRuntimeAgentDef {
	const { role, fm, integrationDir, webTools, waitTool, notesDir, options } = params;
	const builtinDef = role ? BUILTIN_DEFAULTS[role] : undefined;
	const ext = (rel: string) => path.resolve(integrationDir, "extensions", rel);
	const guardrailsIndex = ext("guardrails/index.ts");
	const guardrailsReadonly = ext("guardrails/readonly.ts");
	const shellIndex = ext("shell/index.ts");
	const modelRulesIndex = ext("model-rules/index.ts");
	const antigravityIndex = ext("antigravity/index.ts");

	const mode: "writer" | "read-only" = fm.mode ?? builtinDef?.mode ?? "writer";
	const thinking = fm.thinking ?? builtinDef?.thinking;
	const defaultAsync = fm.async !== undefined ? fm.async : builtinDef?.async ? true : undefined;
	const defaultTimeoutMs = fm.timeoutMs && fm.timeoutMs > 0 ? fm.timeoutMs : DEFAULT_AGENT_TIMEOUT_MS;

	// Expand excludeTools (portable tokens + explicit names)
	const excluded: string[] = [];
	for (const ex of fm.excludeTools ?? []) {
		for (const t of expandPiToolToken(ex, webTools, waitTool)) {
			if (!excluded.includes(t)) excluded.push(t);
		}
	}
	const excludedSet = new Set(excluded);

	// Compile tools
	const tools: string[] = [];
	const pushTool = (t: string) => {
		if (!t || excludedSet.has(t) || tools.includes(t)) return;
		// A generic dispatcher would undo the allowlist, even if explicitly listed in tools.
		if (t === "mcp" && fm.mcpServers && !fm.mcpServers.includes("*")) return;
		tools.push(t);
	};

	if (fm.tools && fm.tools.length > 0) {
		for (const tok of fm.tools) {
			for (const expanded of expandPiToolToken(tok, webTools, waitTool)) {
				pushTool(expanded);
			}
		}
		if (role) pushTool("contact_supervisor");
	} else if (mode === "writer") {
		for (const t of [
			"read",
			"grep",
			"find",
			"ls",
			"bash",
			"edit",
			"write",
			"bash_bg",
			"monitor",
			"shell_stop",
			"shell_list",
			// pi-subagents' wait: the shell lists running bash_bg tasks as its background work. Not
			// wake_later: a child's timer dies with its turn, and nothing waits on it.
			waitTool,
			"contact_supervisor",
		]) {
			pushTool(t);
		}
	} else {
		for (const t of ["read", "grep", "find", "ls", "bash"]) pushTool(t);
		if (builtinDef?.webToolsByDefault) {
			for (const t of webTools) pushTool(t);
		}
		pushTool("contact_supervisor");
	}

	// Wire mcpServers:
	// - Wildcard (`"*"`) exposes the unrestricted generic `"mcp"` dispatcher tool.
	// - Explicit allowlist (e.g. `["blender"]`) passes bare server selectors (stripped of any
	//   leading `"mcp:"` prefix, matching pi-subagents' `mcpDirectTools` contract) and does NOT
	//   expose the unrestricted generic `"mcp"` dispatcher tool.
	let mcpDirectTools: string[] | undefined;
	if (fm.mcpServers && fm.mcpServers.length > 0) {
		const hasWildcard = fm.mcpServers.some((srv) => srv.trim() === "*");
		if (hasWildcard) {
			pushTool("mcp");
		} else {
			const direct: string[] = [];
			for (const srv of fm.mcpServers) {
				const s = srv.trim();
				if (!s) continue;
				const bare = s.startsWith("mcp:") ? s.slice(4).trim() : s;
				if (bare && !direct.includes(bare)) direct.push(bare);
			}
			if (direct.length > 0) mcpDirectTools = direct;
		}
	}

	// Resolve skills (only consults <projectRoot>/.deckhand/skills/ when projectTrusted === true)
	const requestedSkills = fm.skills !== undefined ? fm.skills : builtinDef?.skills ?? [];
	const resolvedSkills =
		requestedSkills.length > 0
			? resolveSkillPaths(requestedSkills, integrationDir, notesDir, options?.dataDir, options?.cwd, options?.projectTrusted)
			: { skills: [], skillPath: [] };

	// Resolve model (cross-provider & fallback chain)
	const resolvedModel = resolveSubagentModel({
		role,
		fm,
		parentModel: options?.parentModel,
		availableModels: options?.availableModels,
	});

	// Mode-appropriate subagent extensions (NEVER locked out on built-ins!)
	const subagentOnlyExtensions =
		mode === "writer"
			? [guardrailsIndex, shellIndex, modelRulesIndex, antigravityIndex]
			: [guardrailsReadonly, modelRulesIndex, antigravityIndex];

	const desc = fm.description ? redact(fm.description, true).trim() || params.description : params.description;

	const def: DeckhandRuntimeAgentDef = {
		description: desc,
		systemPrompt: params.systemPrompt,
		acceptanceRole: mode,
		...(resolvedModel ? { model: resolvedModel } : {}),
		...(thinking !== undefined ? { thinking } : {}),
		systemPromptMode: "replace",
		inheritProjectContext: true,
		inheritGlobalContext: params.inheritGlobalContext,
		inheritSkills: false,
		...(resolvedSkills.skills.length > 0 ? { skills: resolvedSkills.skills } : {}),
		...(resolvedSkills.skillPath.length > 0 ? { skillPath: resolvedSkills.skillPath } : {}),
		defaultContext: "fresh",
		...(defaultAsync !== undefined ? { defaultAsync } : {}),
		defaultTimeoutMs,
		tools,
		...(excluded.length > 0 ? { excludeTools: excluded } : {}),
		...(mcpDirectTools ? { mcpDirectTools } : {}),
		subagentOnlyExtensions,
	};
	return def;
}

function buildRolePrompt(
	role: DeckhandAgentRole,
	profile: LoadedUserAgentProfile,
	waitTool: "subagent_wait" | "bg_wait" = "subagent_wait",
): { systemPrompt: string; bodyCustomized: boolean } {
	if (profile.bodyCustomized) {
		const candidate = composeSystemPrompt(role, profile.body, waitTool);
		if (isValidSystemPrompt(candidate)) {
			return { systemPrompt: candidate, bodyCustomized: true };
		}
	}
	return { systemPrompt: composeSystemPrompt(role, defaultAgentBody(role), waitTool), bodyCustomized: false };
}

/**
 * Resolves the pi-subagents wait tool name for this session: `subagent_wait` on pi-subagents 0.91+
 * (and by default when tools are unknown), falling back to `bg_wait` only when an older pi-subagents
 * explicitly registers `bg_wait` without `subagent_wait`.
 */
export function resolveSubagentWaitTool(availableTools?: ReadonlySet<string>): "subagent_wait" | "bg_wait" {
	return availableTools?.has("bg_wait") && !availableTools.has("subagent_wait") ? "bg_wait" : "subagent_wait";
}

/**
 * Builds Deckhand's built-in (`deckhand.{worker,reviewer,researcher,simplifier}`) AND custom
 * Deckhand-managed subagent specs from `<notesDir>/instructions/agents/*.md` and
 * `<projectRoot>/.deckhand/agents/*.md`, honoring canonical YAML frontmatter (`mode`, `model`,
 * `thinking`, `fallbackModels`, `crossProvider`, `tools`, `excludeTools`, `skills`, `mcpServers`,
 * `harnesses`, `projects`, `async`, `timeoutMs`).
 */
export function deckhandAgentSpecs(
	integrationDir: string,
	availableTools?: ReadonlySet<string>,
	notesDir?: string,
	options?: DeckhandAgentSpecsOptions,
): DeckhandAgentSpec[] {
	const webTools = availableTools
		? RESEARCHER_WEB_TOOLS.filter((name) => availableTools.has(name))
		: [...RESEARCHER_WEB_TOOLS];
	const waitTool = resolveSubagentWaitTool(availableTools);

	const off = launchOmissions();
	if (off.has("*")) return [];
	const profiles = loadUserAgentProfiles(notesDir);
	const specs: DeckhandAgentSpec[] = [];

	// 1. Built-in roles -> registered as `deckhand.<role>`
	for (const role of DECKHAND_AGENT_ROLES) {
		if (off.has(`subagent:${role}`)) continue;
		const prof = profiles[role];
		if (!matchesPiHarness(prof.frontmatter.harnesses)) continue;
		if (!matchesProjectScope(prof.frontmatter.projects, options?.cwd)) continue;
		const prompt = buildRolePrompt(role, prof, waitTool);
		specs.push({
			name: `deckhand.${role}`,
			definition: compileAgentDef({
				role,
				slug: role,
				description: BUILTIN_DEFAULTS[role].description,
				systemPrompt: prompt.systemPrompt,
				inheritGlobalContext: !prompt.bodyCustomized,
				fm: prof.frontmatter,
				integrationDir,
				webTools,
				waitTool,
				notesDir,
				options,
			}),
		});
	}

	// 2. Custom Deckhand agents (global + trusted project; project overrides global) -> registered as `<slug>`
	for (const custom of discoverCustomAgents(notesDir, options?.cwd, options?.projectTrusted)) {
		if (off.has(`${custom.project ? "profile:project" : "subagent"}:${custom.slug}`)) continue;
		if (!matchesPiHarness(custom.frontmatter.harnesses)) continue;
		if (!matchesProjectScope(custom.frontmatter.projects, options?.cwd)) continue;
		if (!isValidSystemPrompt(custom.body)) continue;
		specs.push({
			name: custom.slug,
			definition: compileAgentDef({
				slug: custom.slug,
				description: `Custom subagent: ${custom.slug}`,
				systemPrompt: custom.body,
				inheritGlobalContext: false,
				fm: custom.frontmatter,
				integrationDir,
				webTools,
				waitTool,
				notesDir,
				options,
			}),
		});
	}

	return specs;
}

/**
 * Returns bundled workflow skill and prompt template paths under `integrationDir` for pi's
 * `resources_discover` hook. Excludes Atlas's `deckhand-desk` skill.
 */
export function discoverDeckhandResources(integrationDir: string): { skillPaths: string[]; promptPaths: string[] } {
	const skillPaths: string[] = [];
	const promptPaths: string[] = [];
	const off = launchOmissions();
	if (off.has("*")) return { skillPaths, promptPaths };

	const skillsDir = path.resolve(integrationDir, "skills");
	if (existsSync(skillsDir)) {
		try {
			const entries = readdirSync(skillsDir, { withFileTypes: true })
				.filter((e) => e.isDirectory() && e.name !== ATLAS_SKILL)
				.map((e) => e.name)
				.sort();
			for (const name of entries) {
				const dir = path.join(skillsDir, name);
				if (!off.has(`skill:${name}`) && existsSync(path.join(dir, "SKILL.md"))) skillPaths.push(dir);
			}
		} catch {
			// unreadable directory: leave empty
		}
	}

	const promptsDir = path.resolve(integrationDir, "prompts");
	if (existsSync(promptsDir)) {
		try {
			const files = readdirSync(promptsDir, { withFileTypes: true })
				.filter((e) => e.isFile() && e.name.endsWith(".md"))
				.map((e) => e.name)
				.sort();
			for (const name of files) {
				if (!off.has(`prompt:pi:${name.slice(0, -3)}`)) promptPaths.push(path.join(promptsDir, name));
			}
		} catch {
			// unreadable directory: leave empty
		}
	}

	return { skillPaths, promptPaths };
}

interface RegisterRequest {
	version: number;
	name: string;
	definition: DeckhandRuntimeAgentDef;
	result?: { ok: true; registration: RuntimeAgentRegistration } | { ok: false; error: unknown };
}

/**
 * Registers Deckhand's bundled and custom subagents through pi-subagents' process-local event contract.
 * No-ops cleanly when pi-subagents is not installed or does not support runtime registration.
 * If a customized built-in role fails validation or is rejected by pi-subagents, records the error
 * and immediately falls back to registering the built-in default spec so no built-in role vanishes.
 * Custom agent collisions are recorded cleanly without throwing.
 * A spec whose name a pi agent file already holds as its name or an alias is not registered at all
 * and is listed in `shadowed` (see `piConfiguredAgentDirs` for why): pi-subagents keeps running
 * that file under the name.
 */
export function registerDeckhandAgents(
	pi: { events?: { emit(e: string, payload: any): void }; getAllTools?: () => { name: string }[] },
	integrationDir: string,
	availableTools?: ReadonlySet<string>,
	notesDir?: string,
	options?: DeckhandAgentSpecsOptions,
): RegisterSummary {
	const registered: string[] = [];
	const skipped: string[] = [];
	const shadowed: { name: string; path: string }[] = [];
	const errors: { name: string; error: string }[] = [];
	const disposers: RuntimeAgentRegistration[] = [];

	if (!pi?.events?.emit) {
		return { registered, skipped, shadowed, errors, disposeAll: () => {} };
	}

	let tools = availableTools;
	if (!tools && typeof pi.getAllTools === "function") {
		try {
			const listed = pi.getAllTools();
			if (Array.isArray(listed)) tools = new Set(listed.map((t) => t?.name).filter((n): n is string => typeof n === "string"));
		} catch {
			// getAllTools may throw if called before initialization; fall back to undefined
		}
	}

	let defaultSpecsByName: Map<string, DeckhandAgentSpec> | undefined;
	const getDefaultSpec = (name: string): DeckhandAgentSpec | undefined => {
		if (!defaultSpecsByName) {
			defaultSpecsByName = new Map(deckhandAgentSpecs(integrationDir, tools).map((s) => [s.name, s]));
		}
		return defaultSpecsByName.get(name);
	};

	const emitSpec = (spec: DeckhandAgentSpec): "registered" | "skipped" | "failed" => {
		if (!isValidSystemPrompt(spec.definition.systemPrompt)) {
			errors.push({ name: spec.name, error: "invalid systemPrompt" });
			return "failed";
		}
		const request: RegisterRequest = {
			version: RUNTIME_AGENT_REGISTER_VERSION,
			name: spec.name,
			definition: spec.definition,
		};
		try {
			pi.events!.emit(RUNTIME_AGENT_REGISTER_EVENT, request);
		} catch (e) {
			errors.push({ name: spec.name, error: e instanceof Error ? e.message : String(e) });
			return "failed";
		}
		if (!request.result) {
			skipped.push(spec.name);
			return "skipped";
		}
		if (request.result.ok) {
			registered.push(spec.name);
			disposers.push(request.result.registration);
			return "registered";
		}
		const err = request.result.error;
		errors.push({ name: spec.name, error: err instanceof Error ? err.message : String(err) });
		return "failed";
	};

	const profiles = loadUserAgentProfiles(notesDir);
	const configured = piConfiguredAgentKeys(options?.cwd, options?.projectTrusted);
	for (const spec of deckhandAgentSpecs(integrationDir, tools, notesDir, options)) {
		const configuredAt = configured.get(spec.name);
		if (configuredAt) {
			shadowed.push({ name: spec.name, path: configuredAt });
			continue;
		}
		const isBuiltin = spec.name.startsWith("deckhand.");
		const role = isBuiltin ? (spec.name.slice("deckhand.".length) as DeckhandAgentRole) : undefined;
		const isCustomizedBuiltin = role ? profiles[role]?.customized === true : false;
		const status = emitSpec(spec);
		if (status === "failed" && isCustomizedBuiltin) {
			const fallbackSpec = getDefaultSpec(spec.name);
			if (fallbackSpec) {
				emitSpec(fallbackSpec);
			}
		}
	}

	return {
		registered,
		skipped,
		shadowed,
		errors,
		disposeAll() {
			for (const d of disposers.splice(0)) {
				try {
					d.dispose();
				} catch {
					// best-effort cleanup on shutdown
				}
			}
		},
	};
}
