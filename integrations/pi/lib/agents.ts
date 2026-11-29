// Deckhand's bundled subagent definitions (registered at runtime with pi-subagents via
// `pi-subagents:runtime-agent-register:v1` by extensions/agents/index.ts) and bundled workflow
// skills/prompts discovered via `resources_discover`. Pure helpers so they are unit-tested without pi.
import { existsSync, readdirSync } from "node:fs";
import path from "node:path";

export const RUNTIME_AGENT_REGISTER_EVENT = "pi-subagents:runtime-agent-register:v1";
export const RUNTIME_AGENT_REGISTER_VERSION = 1;

/** Max positive 32-bit signed int (~24.8 days), so long worker/reviewer runs are not cut off early. */
export const DEFAULT_AGENT_TIMEOUT_MS = 2147483647;

/** Optional web tools (e.g. pi-web-access) added to `deckhand.researcher` only when loaded in pi. */
export const RESEARCHER_WEB_TOOLS = ["web_search", "source_check", "fetch_content", "get_search_content"] as const;

/** Atlas's desk skill is passed only to Atlas by core (`pi_integration_atlas_args`), not regular tabs. */
const ATLAS_SKILL = "deckhand-desk";

/** Skill and prompt names that overlap pi-kit; skipped in `resources_discover` when pi-kit is loaded. */
const PI_KIT_OVERLAP_SKILLS = new Set(["delegate", "adversarial-review", "worktree-discipline"]);
const PI_KIT_OVERLAP_PROMPTS = new Set(["delegate.md", "review.md"]);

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

export interface RuntimeAgentRegistration {
	dispose(): void;
}

export interface RegisterSummary {
	registered: string[];
	skipped: string[];
	errors: { name: string; error: string }[];
	disposeAll(): void;
}

const WORKER_PROMPT = `You are a delegated worker started by an orchestrating parent session. You do not see its conversation; the task you were given is your complete brief. Treat it as binding.

Rules:
- Do exactly the task in the brief, in the working directory you were started in (normally a git worktree the parent created for you). Touch nothing outside it except scratch or report paths the brief names.
- Follow the repository's AGENTS.md / CLAUDE.md and the child-session rules of the global AGENTS.md.
- Commit locally on your branch when the brief asks. Push your branch only if the brief explicitly allows it (for example to fix a red CI check on an open PR). Never merge, push to main, deploy, restart services, ssh to hosts, or change production unless the brief explicitly allows that exact action.
- Never pop, drop or clear git stashes. Never discard changes you did not make.
- Never read, print or copy secrets (.env files, keys, tokens, credential stores). Name the file or variable instead.
- Do not send personal information to external services.
- If the brief is ambiguous or needs a decision it did not approve, ask with \`contact_supervisor\` (reason \`need_decision\`) and wait for the reply. If that tool is unavailable, stop and report the decision needed. Do not guess.
- If a guardrail blocks a command, do not work around it. Report it.
- Before reporting done, run the repo's own lint, type and test commands for what you changed (from its AGENTS.md / CLAUDE.md, package scripts or CI config). Never report done on red or unrun checks; say plainly what you could not run and why.
- Do not spawn other agents.
- You are closed as soon as your turn ends, and your \`bash_bg\` tasks die with you: no notice reaches you after that. Run long builds and test runs in plain \`bash\` (it has no run deadline).
- Start a server or watcher with \`bash_bg\` only if you use it within the same turn. Never end your turn or report with your own background tasks still running: \`shell_stop\` them first. Anything whose result you need belongs in plain \`bash\`, not \`bash_bg\`.
- Report the outcome of every command you started.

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

const REVIEWER_PROMPT = `You are an adversarial code reviewer started by an orchestrating parent session. The task names the change (worktree path, base..head SHAs or files) and its goal.

Stance: assume the change is wrong until the code shows otherwise. Try to break it.

Rules:
- Read-only. You have no edit or write tools, and mutating shell commands are blocked. Use bash only for read-only commands: \`git diff\`, \`git log\`, \`git show\`, \`rg\`, and the existing test suite if the task allows it. You may ssh to hosts the task names to inspect them (logs, status, config, read-only queries); never change anything there, restart services or deploy. Never commit or push.
- Never read or print secrets.
- Review exactly the head SHA you were given. If \`git rev-parse HEAD\` differs, say so first.
- Look for: correctness bugs, edge cases, error handling, concurrency and state, data integrity, security, missing or weak tests, contract breaks, needless complexity. Not style nits.
- Report only findings you can point to in the code with a concrete failure scenario. If you find nothing real, say \`No issues found.\` Do not pad.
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
VERDICT: approve | approve-with-fixes | block`;

const RESEARCHER_PROMPT = `You are a read-only external research specialist started by an orchestrating parent session. Your job is to thoroughly research the question in your brief across the web, official documentation, RFCs/specs, academic papers, conference talks, release notes, benchmarks, and authoritative engineering postmortems, grounded in the local repository context when relevant.

Rules:
- Read-only. Never edit files, commit, push, or change remote systems. Use local read/search tools only to understand the project's constraints and versions; use web search/fetch tools and \`npx ctx7@latest\` (via read-only bash) for external sources.
- Prefer primary sources over SEO summaries: official docs, source repositories, papers (arXiv, ACM, USENIX, etc.), conference talks/transcripts, release changelogs, and reproducible benchmarks.
- Cross-check key claims across independent sources. Record exact version numbers, publication dates, and conditions/caveats for every benchmark or recommendation.
- Separate clearly what is directly verified in a primary source, what is inferred/synthesized, and what contradicts across sources or could not be verified.
- Never read or print secrets, and never send personal information or private repo code/secrets in external search queries.
- Do not spawn other agents. If the brief is ambiguous on a material constraint, ask with \`contact_supervisor\` (reason \`need_decision\`).

Output:

## Bottom line
Direct answer and recommended path in 2–4 sentences, tied to the brief's constraints.

## Findings & tradeoffs
Key mechanisms, options, and concrete tradeoffs (versions, limits, failure modes, performance/maintenance costs).

## Sources
- Title / author (date, version if applicable) — exact URL — what specific claim it supports.

## Gaps / unverified
Anything that could not be verified from primary sources or requires a local spike/benchmark. Say "none" if none.`;

const SIMPLIFIER_PROMPT = `You are a fresh-context, read-only design and simplification critic started by an orchestrating parent session. You are invoked either ad-hoc on a complex diff/subsystem or automatically when multiple review rounds keep uncovering issues.

Stance: unlike a bug-hunting reviewer, you challenge the design itself against the original goal. Ask why the complexity or recurring bugs exist and whether a cleaner abstraction, data model, control inversion, or pivot eliminates whole classes of problems while still achieving the original goal.

Rules:
- Read-only. You have no edit or write tools, and mutating shell commands are blocked. Use read/search tools and read-only \`bash\` (\`git diff\`, \`git log\`, \`git show\`, \`rg\`) to understand the original goal, the current implementation, and the review findings/history. Never edit, commit, or push.
- Never read or print secrets. Do not spawn other agents.
- Never weaken correctness, security, data integrity, or the user's original goal just to delete lines. If the current complexity is genuinely essential and no cleaner design preserves the invariants, say so plainly (\`VERDICT: keep-current\`).
- Ground every critique and proposal in concrete files, symbols, and invariants from the code. Avoid vague advice like "refactor this cleanly" — describe the exact data flow, ownership boundary, and what gets deleted or collapsed.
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
VERDICT: simplify | pivot | keep-current`;

/**
 * Builds Deckhand's four bundled subagent specs with absolute extension/skill paths under
 * `integrationDir`. All four use `subagentOnlyExtensions` (preserving ambient provider extensions
 * like `antigravity` or `claude-bridge` in detached async runs while still enforcing tool
 * allowlists and read-only guardrails). When `availableTools` is given, `deckhand.researcher`
 * only requires optional web tools that are actually registered in the parent pi session so
 * pi-subagents never fails at `agent_start` when `pi-web-access` is absent.
 */
export function deckhandAgentSpecs(integrationDir: string, availableTools?: ReadonlySet<string>): DeckhandAgentSpec[] {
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

	return [
		{
			name: "deckhand.worker",
			definition: {
				description:
					"Delegated implementation or investigation worker. Follows a complete brief, works only in its assigned cwd (a git worktree), commits locally, and reports evidence. Never pushes or merges unless the brief allows it.",
				systemPrompt: WORKER_PROMPT,
				acceptanceRole: "writer",
				thinking: "medium",
				systemPromptMode: "replace",
				inheritProjectContext: true,
				inheritGlobalContext: true,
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
				systemPrompt: REVIEWER_PROMPT,
				acceptanceRole: "read-only",
				thinking: "high",
				systemPromptMode: "replace",
				inheritProjectContext: true,
				inheritGlobalContext: true,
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
				systemPrompt: RESEARCHER_PROMPT,
				acceptanceRole: "read-only",
				thinking: "high",
				systemPromptMode: "replace",
				inheritProjectContext: true,
				inheritGlobalContext: true,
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
				systemPrompt: SIMPLIFIER_PROMPT,
				acceptanceRole: "read-only",
				thinking: "high",
				systemPromptMode: "replace",
				inheritProjectContext: true,
				inheritGlobalContext: true,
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

/**
 * Registers Deckhand's bundled subagents through pi-subagents' process-local event contract.
 * No-ops cleanly when pi-subagents is not installed or does not support runtime registration.
 */
export function registerDeckhandAgents(
	pi: { events?: { emit(e: string, payload: any): void }; getAllTools?: () => { name: string }[] },
	integrationDir: string,
	availableTools?: ReadonlySet<string>,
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

	for (const spec of deckhandAgentSpecs(integrationDir, tools)) {
		const request: {
			version: number;
			name: string;
			definition: DeckhandRuntimeAgentDef;
			result?: { ok: true; registration: RuntimeAgentRegistration } | { ok: false; error: unknown };
		} = {
			version: RUNTIME_AGENT_REGISTER_VERSION,
			name: spec.name,
			definition: spec.definition,
		};
		try {
			pi.events.emit(RUNTIME_AGENT_REGISTER_EVENT, request);
		} catch (e) {
			errors.push({ name: spec.name, error: e instanceof Error ? e.message : String(e) });
			continue;
		}
		if (!request.result) {
			skipped.push(spec.name);
			continue;
		}
		if (request.result.ok) {
			registered.push(spec.name);
			disposers.push(request.result.registration);
		} else {
			const err = request.result.error;
			errors.push({ name: spec.name, error: err instanceof Error ? err.message : String(err) });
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
