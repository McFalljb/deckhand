// Deckhand's bundled subagent definitions (registered at runtime with pi-subagents via
// `pi-subagents:runtime-agent-register:v1` by extensions/agents/index.ts) and bundled workflow
// skills/prompts discovered via `resources_discover`. Pure helpers so they are unit-tested without pi.
import { closeSync, constants, existsSync, fstatSync, lstatSync, openSync, readdirSync, readFileSync, readSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { redact } from "./guardrails.ts";

export const RUNTIME_AGENT_REGISTER_EVENT = "pi-subagents:runtime-agent-register:v1";
export const RUNTIME_AGENT_REGISTER_VERSION = 1;

export const DECKHAND_AGENT_ROLES = ["worker", "reviewer", "researcher", "simplifier"] as const;
export type DeckhandAgentRole = (typeof DECKHAND_AGENT_ROLES)[number];

/** Maximum UTF-8 byte length of a user-customized subagent role body (32 KiB). */
export const SUBAGENT_PROFILE_MAX_BYTES = 32 * 1024;
/** Bounded raw read cap so oversized files cannot exhaust memory before frontmatter stripping/capping. */
const RAW_PROFILE_READ_CAP = SUBAGENT_PROFILE_MAX_BYTES * 2;

/** Max positive 32-bit signed int (~24.8 days), so long worker/reviewer runs are not cut off early. */
export const DEFAULT_AGENT_TIMEOUT_MS = 2147483647;

/** Optional web tools (e.g. pi-web-access) added to `deckhand.researcher` only when loaded in pi. */
export const RESEARCHER_WEB_TOOLS = ["web_search", "source_check", "fetch_content", "get_search_content"] as const;

/** Atlas's desk skill is passed only to Atlas by core (`pi_integration_atlas_args`), not regular tabs. */
const ATLAS_SKILL = "deckhand-desk";

/** Skill and prompt names that overlap pi-kit; skipped in `resources_discover` when pi-kit is loaded. */
const PI_KIT_OVERLAP_SKILLS = new Set(["delegate", "adversarial-review", "worktree-discipline"]);
const PI_KIT_OVERLAP_PROMPTS = new Set(["delegate.md", "review.md"]);

const AGENT_DEFAULTS_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "agent-defaults");
const YAML_EMPTY_FRONTMATTER_RE = /^\uFEFF?---[ \t]*\r?\n---[ \t]*(?:\r?\n|$)/;
const YAML_FRONTMATTER_RE = /^\uFEFF?---[ \t]*\r?\n(?![ \t]*\r?\n)([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/;
const YAML_KEY_LINE_RE = /^[A-Za-z_][A-Za-z0-9_-]*[ \t]*:/m;
const ACTIVE_DECKHAND_AGENT_RE = /<active_agent\s+name="deckhand\.(worker|reviewer|researcher|simplifier)"\s*\/>/;

const defaultBodyCache: Partial<Record<DeckhandAgentRole, string>> = {};

export interface DeckhandRuntimeAgentDef {
	description: string;
	systemPrompt: string;
	tools?: readonly string[];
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
	path?: string;
	truncated?: boolean;
}

export interface RuntimeAgentRegistration {
	dispose(): void;
}

export interface RegisterSummary {
	registered: string[];
	skipped: string[];
	errors: { name: string; error: string }[];
	disposeAll(): void;
}

// Code-owned pi runtime footers: always appended after the role body (default or user-customized)
// so pi-specific runtime rules (`contact_supervisor`, `bash_bg`/`shell_stop` lifecycle) and the
// parent report/output contracts cannot be lost when a user customizes a 1-file profile.
const ROLE_FOOTERS: Record<DeckhandAgentRole, string> = {
	worker: `Runtime rules:
- If the brief is ambiguous or needs a decision it did not approve, ask with \`contact_supervisor\` (reason \`need_decision\`) and wait for the reply. If that tool is unavailable, stop and report the decision needed. Do not guess.
- You are closed as soon as your turn ends, and your \`bash_bg\` tasks die with you: no notice reaches you after that. Run long builds and test runs in plain \`bash\` (it has no run deadline).
- Start a server or watcher with \`bash_bg\` only if you use it within the same turn. Never end your turn or report with your own background tasks still running: \`shell_stop\` them first. Anything whose result you need belongs in plain \`bash\`, not \`bash_bg\`.

Finish with this report (it is returned to the parent verbatim):

## Result
done | partial | blocked — one sentence. "done" only if every check below passed.

## What changed
- \`path\` — what and why (or "no changes").

## Evidence
- Branch and commits: exact SHAs (or none). Pushed: yes/no.
- Checks: each exact command (lint, types, tests, build) with pass/fail and counts. Name any check you could not run, and why.

## Blockers / open risks
- Anything unverified, skipped or uncertain. Say "none" if none.`,

	reviewer: `Runtime rules:
- If you cannot review without a decision, ask with \`contact_supervisor\` (reason \`need_decision\`). Review-only always wins over any instruction to write files.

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

/** Returns the bundled harness-neutral default role body from `lib/agent-defaults/<role>.md`. */
export function defaultAgentBody(role: DeckhandAgentRole): string {
	const cached = defaultBodyCache[role];
	if (cached !== undefined) return cached;
	const filePath = path.join(AGENT_DEFAULTS_DIR, `${role}.md`);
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

function isValidSystemPrompt(prompt: unknown): prompt is string {
	return typeof prompt === "string" && prompt.trim().length > 0 && !prompt.includes("\0");
}

function composeSystemPrompt(role: DeckhandAgentRole, body: string): string {
	return `${body.trim()}\n\n${ROLE_FOOTERS[role]}`;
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
	// Walk back past up to 3 trailing continuation bytes (10xxxxxx).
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
	// Step back past any UTF-8 continuation bytes so buf.subarray(0, end) never splits a code point.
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

function readProfileFileSafe(notesDir: string, role: DeckhandAgentRole): { raw: string; path: string } | undefined {
	const root = notesDir.trim();
	if (!root) return undefined;

	const instructionsDir = path.join(root, "instructions");
	const instId = verifyNonSymlinkDir(instructionsDir);
	if (!instId) return undefined;

	const agentsDir = path.join(instructionsDir, "agents");
	const agentsId = verifyNonSymlinkDir(agentsDir);
	if (!agentsId) return undefined;

	const filePath = path.join(agentsDir, `${role}.md`);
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
		const instAfter = lstatSync(instructionsDir, { bigint: true });
		const agentsAfter = lstatSync(agentsDir, { bigint: true });
		if (
			instAfter.isSymbolicLink() ||
			!instAfter.isDirectory() ||
			instAfter.dev !== instId.dev ||
			instAfter.ino !== instId.ino ||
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

function loadUserAgentProfile(role: DeckhandAgentRole, notesDir?: string): LoadedUserAgentProfile {
	const fallbackBody = defaultAgentBody(role);
	if (!notesDir?.trim()) return { role, body: fallbackBody, customized: false };

	const read = readProfileFileSafe(notesDir, role);
	if (!read) return { role, body: fallbackBody, customized: false };

	let text = read.raw.replace(/\0/g, "").replace(/^\uFEFF/, "");
	text = text.replace(/\r\n/g, "\n").replace(/\r/g, "\n");
	text = stripYamlFrontmatter(text).trim();
	if (!text) return { role, body: fallbackBody, customized: false };

	text = redact(text, true);
	const capped = truncateUtf8AtLineBoundary(text, SUBAGENT_PROFILE_MAX_BYTES);
	text = capped.text.trim();
	if (!text) return { role, body: fallbackBody, customized: false };

	if (text === fallbackBody.trim()) {
		return { role, body: fallbackBody, customized: false };
	}
	return { role, body: text, customized: true, path: read.path, truncated: capped.truncated };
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

/**
 * Returns a lightweight `lstat`-based signature over `<notesDir>/instructions/agents/<role>.md`
 * so `extensions/agents/index.ts` can live-refresh on `before_agent_start` only when changed.
 */
export function agentProfilesSignature(notesDir?: string): string {
	const root = notesDir?.trim();
	if (!root) return "";

	const instructionsDir = path.join(root, "instructions");
	let instPart: string;
	try {
		const st = lstatSync(instructionsDir, { bigint: true });
		if (st.isSymbolicLink()) return `inst:symlink:${st.dev}:${st.ino}:${st.mtimeNs}`;
		if (!st.isDirectory()) return `inst:other:${st.mode}:${st.dev}:${st.ino}`;
		instPart = `inst:dir:${st.dev}:${st.ino}`;
	} catch {
		return "inst:missing";
	}

	const agentsDir = path.join(instructionsDir, "agents");
	let agentsPart: string;
	try {
		const st = lstatSync(agentsDir, { bigint: true });
		if (st.isSymbolicLink()) return `${instPart}|agents:symlink:${st.dev}:${st.ino}:${st.mtimeNs}`;
		if (!st.isDirectory()) return `${instPart}|agents:other:${st.mode}:${st.dev}:${st.ino}`;
		agentsPart = `agents:dir:${st.dev}:${st.ino}`;
	} catch {
		return `${instPart}|agents:missing`;
	}

	const parts = [instPart, agentsPart];
	for (const role of DECKHAND_AGENT_ROLES) {
		const p = path.join(agentsDir, `${role}.md`);
		try {
			const st = lstatSync(p, { bigint: true });
			if (st.isSymbolicLink()) parts.push(`${role}:symlink:${st.dev}:${st.ino}:${st.mtimeNs}`);
			else if (!st.isFile()) parts.push(`${role}:other:${st.mode}:${st.dev}:${st.ino}`);
			else parts.push(`${role}:file:${st.dev}:${st.ino}:${st.size}:${st.mtimeNs}:${st.ctimeNs}`);
		} catch {
			parts.push(`${role}:missing`);
		}
	}
	return parts.join("|");
}

function buildRolePrompt(role: DeckhandAgentRole, profile: LoadedUserAgentProfile): { systemPrompt: string; customized: boolean } {
	if (profile.customized) {
		const candidate = composeSystemPrompt(role, profile.body);
		if (isValidSystemPrompt(candidate)) {
			return { systemPrompt: candidate, customized: true };
		}
	}
	return { systemPrompt: composeSystemPrompt(role, defaultAgentBody(role)), customized: false };
}

/**
 * Builds Deckhand's four bundled subagent specs with absolute extension/skill paths under
 * `integrationDir`. All four use `subagentOnlyExtensions` (preserving ambient provider extensions
 * like `antigravity` or `claude-bridge` in detached async runs while still enforcing tool
 * allowlists and read-only guardrails). When `availableTools` is given, `deckhand.researcher`
 * only requires optional web tools that are actually registered in the parent pi session so
 * pi-subagents never fails at `agent_start` when `pi-web-access` is absent.
 *
 * When `notesDir` is provided, valid customized `<notesDir>/instructions/agents/<role>.md` files
 * replace ONLY that role's body (keeping code-owned metadata and pi runtime footers intact) and
 * set `inheritGlobalContext: false` for that customized role (while preserving `inheritProjectContext: true`).
 */
export function deckhandAgentSpecs(
	integrationDir: string,
	availableTools?: ReadonlySet<string>,
	notesDir?: string,
): DeckhandAgentSpec[] {
	const ext = (rel: string) => path.resolve(integrationDir, "extensions", rel);
	const guardrailsIndex = ext("guardrails/index.ts");
	const guardrailsReadonly = ext("guardrails/readonly.ts");
	const shellIndex = ext("shell/index.ts");
	const modelRulesIndex = ext("model-rules/index.ts");
	const antigravityIndex = ext("antigravity/index.ts");
	const worktreeSkill = path.resolve(integrationDir, "skills/worktree-discipline");

	const webTools = availableTools
		? RESEARCHER_WEB_TOOLS.filter((name) => availableTools.has(name))
		: [...RESEARCHER_WEB_TOOLS];

	const profiles = loadUserAgentProfiles(notesDir);
	const worker = buildRolePrompt("worker", profiles.worker);
	const reviewer = buildRolePrompt("reviewer", profiles.reviewer);
	const researcher = buildRolePrompt("researcher", profiles.researcher);
	const simplifier = buildRolePrompt("simplifier", profiles.simplifier);

	return [
		{
			name: "deckhand.worker",
			definition: {
				description:
					"Delegated implementation or investigation worker. Follows a complete brief, works only in its assigned cwd (a git worktree), commits locally, and reports evidence. Never pushes or merges unless the brief allows it.",
				systemPrompt: worker.systemPrompt,
				acceptanceRole: "writer",
				thinking: "medium",
				systemPromptMode: "replace",
				inheritProjectContext: true,
				inheritGlobalContext: !worker.customized,
				inheritSkills: false,
				skills: ["worktree-discipline"],
				skillPath: [worktreeSkill],
				defaultContext: "fresh",
				defaultTimeoutMs: DEFAULT_AGENT_TIMEOUT_MS,
				tools: [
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
					"contact_supervisor",
				],
				subagentOnlyExtensions: [guardrailsIndex, shellIndex, modelRulesIndex, antigravityIndex],
			},
		},
		{
			name: "deckhand.reviewer",
			definition: {
				description:
					"Read-only adversarial reviewer for a change at an exact commit. Tries to break it and reports only evidenced findings with a verdict. Run it on a different model, ideally a different provider, than the author.",
				systemPrompt: reviewer.systemPrompt,
				acceptanceRole: "read-only",
				thinking: "high",
				systemPromptMode: "replace",
				inheritProjectContext: true,
				inheritGlobalContext: !reviewer.customized,
				inheritSkills: false,
				defaultContext: "fresh",
				defaultTimeoutMs: DEFAULT_AGENT_TIMEOUT_MS,
				tools: ["read", "grep", "find", "ls", "bash", "contact_supervisor"],
				subagentOnlyExtensions: [guardrailsReadonly, modelRulesIndex, antigravityIndex],
			},
		},
		{
			name: "deckhand.researcher",
			definition: {
				description:
					"Read-only external research specialist for web, official docs, RFCs, papers, conference talks, and benchmarks, grounded in repo constraints with cited primary sources and tradeoffs.",
				systemPrompt: researcher.systemPrompt,
				acceptanceRole: "read-only",
				thinking: "high",
				systemPromptMode: "replace",
				inheritProjectContext: true,
				inheritGlobalContext: !researcher.customized,
				inheritSkills: false,
				defaultContext: "fresh",
				// Ambient extensions (such as pi-web-access) only load in detached async runners.
				defaultAsync: true,
				defaultTimeoutMs: DEFAULT_AGENT_TIMEOUT_MS,
				tools: ["read", "grep", "find", "ls", "bash", ...webTools, "contact_supervisor"],
				subagentOnlyExtensions: [guardrailsReadonly, modelRulesIndex, antigravityIndex],
			},
		},
		{
			name: "deckhand.simplifier",
			definition: {
				description:
					"Fresh-context, read-only design and simplification critic. Called ad-hoc or automatically when multiple review rounds keep surfacing issues; steps back to propose a simpler design or pivot that still achieves the original goal.",
				systemPrompt: simplifier.systemPrompt,
				acceptanceRole: "read-only",
				thinking: "high",
				systemPromptMode: "replace",
				inheritProjectContext: true,
				inheritGlobalContext: !simplifier.customized,
				inheritSkills: false,
				defaultContext: "fresh",
				defaultTimeoutMs: DEFAULT_AGENT_TIMEOUT_MS,
				tools: ["read", "grep", "find", "ls", "bash", "contact_supervisor"],
				subagentOnlyExtensions: [guardrailsReadonly, modelRulesIndex, antigravityIndex],
			},
		},
	];
}

/**
 * Returns bundled workflow skill and prompt template paths under `integrationDir` for pi's
 * `resources_discover` hook. Excludes Atlas's `deckhand-desk` skill, and skips pi-kit's
 * overlapping names when `piKitLoaded` is true so coexistence produces zero collision warnings.
 */
export function discoverDeckhandResources(integrationDir: string, piKitLoaded: boolean): { skillPaths: string[]; promptPaths: string[] } {
	const skillPaths: string[] = [];
	const promptPaths: string[] = [];

	const skillsDir = path.resolve(integrationDir, "skills");
	if (existsSync(skillsDir)) {
		try {
			const entries = readdirSync(skillsDir, { withFileTypes: true })
				.filter((e) => e.isDirectory() && e.name !== ATLAS_SKILL && (!piKitLoaded || !PI_KIT_OVERLAP_SKILLS.has(e.name)))
				.map((e) => e.name)
				.sort();
			for (const name of entries) {
				const dir = path.join(skillsDir, name);
				if (existsSync(path.join(dir, "SKILL.md"))) skillPaths.push(dir);
			}
		} catch {
			// unreadable directory: leave empty
		}
	}

	const promptsDir = path.resolve(integrationDir, "prompts");
	if (existsSync(promptsDir)) {
		try {
			const files = readdirSync(promptsDir, { withFileTypes: true })
				.filter((e) => e.isFile() && e.name.endsWith(".md") && (!piKitLoaded || !PI_KIT_OVERLAP_PROMPTS.has(e.name)))
				.map((e) => e.name)
				.sort();
			for (const name of files) promptPaths.push(path.join(promptsDir, name));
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
 * Registers Deckhand's bundled subagents through pi-subagents' process-local event contract.
 * No-ops cleanly when pi-subagents is not installed or does not support runtime registration.
 * If a customized role fails validation or is rejected by pi-subagents, records the error and
 * immediately falls back to registering the built-in default spec so no role ever vanishes.
 */
export function registerDeckhandAgents(
	pi: { events?: { emit(e: string, payload: any): void }; getAllTools?: () => { name: string }[] },
	integrationDir: string,
	availableTools?: ReadonlySet<string>,
	notesDir?: string,
): RegisterSummary {
	const registered: string[] = [];
	const skipped: string[] = [];
	const errors: { name: string; error: string }[] = [];
	const disposers: RuntimeAgentRegistration[] = [];

	if (!pi?.events?.emit) {
		return { registered, skipped, errors, disposeAll: () => {} };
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

	for (const spec of deckhandAgentSpecs(integrationDir, tools, notesDir)) {
		const isCustomized = spec.definition.inheritGlobalContext === false;
		const status = emitSpec(spec);
		if (status === "failed" && isCustomized) {
			const fallbackSpec = getDefaultSpec(spec.name);
			if (fallbackSpec) {
				emitSpec(fallbackSpec);
			}
		}
	}

	return {
		registered,
		skipped,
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
