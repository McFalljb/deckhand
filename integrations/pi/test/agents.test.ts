// Deckhand's bundled subagents (`agents`), read-only guardrails (`guardrails/readonly.ts`),
// GPT `model-rules` extension, and Antigravity bridge subagent hint.
// node --test test/agents.test.ts (Node 22.18+ strips types; never runs pi).
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";
import { CAPS_CLAIM, GUARDRAILS_CAP } from "../lib/claims.ts";
import {
	agentProfilesSignature,
	composeDefaultSystemPrompt,
	DECKHAND_AGENT_ROLES,
	deckhandAgentSpecs,
	defaultAgentBody,
	discoverDeckhandResources,
	findProjectAgentsDir,
	hasCustomizedAgentProfile,
	isCustomizedDeckhandChildPrompt,
	isSubscriptionProvider,
	isValidAgentSlug,
	loadAgentFrontmatterByName,
	loadUserAgentProfiles,
	parseAgentMarkdown,
	providerFamily,
	registerDeckhandAgents,
	RESEARCHER_WEB_TOOLS,
	resolveSubagentModel,
	RUNTIME_AGENT_REGISTER_EVENT,
	stripYamlFrontmatter,
	SUBAGENT_PROFILE_MAX_BYTES,
} from "../lib/agents.ts";
import { extractPiSystemPrompt } from "../lib/agy-mcp.ts";
import { addGptRules, isGpt } from "../lib/model-rules.ts";
import { integrationDirFor } from "../lib/integration-dir.ts";
import { forgetDeckhandEnv } from "../lib/protocol.ts";
import deckhandAgentsExtension from "../extensions/agents/index.ts";
import readonlyGuardrails from "../extensions/guardrails/readonly.ts";
import modelRulesExtension from "../extensions/model-rules/index.ts";

// Run from inside a pi subagent (a Deckhand worker), these are inherited; the extensions read them.
for (const k of ["PI_SUBAGENT_CHILD", "DECKHAND_WORKER_BRIEF_FILE"]) delete process.env[k];

const HERE = path.dirname(new URL(import.meta.url).pathname);
const ROOT = path.resolve(HERE, "..");

// registerDeckhandAgents reads pi-subagents' file-agent dirs (`~/.pi/agent/agents`, `~/.agents`, ...):
// point them at an empty home so no test depends on the pi agents of whoever runs it.
const TEST_HOME = mkdtempSync(path.join(os.tmpdir(), "dh-agents-home-"));
process.env.HOME = TEST_HOME;
delete process.env.PI_CODING_AGENT_DIR;
delete process.env.PI_SUBAGENT_EXTRA_AGENT_DIRS;
process.on("exit", () => rmSync(TEST_HOME, { recursive: true, force: true }));

/**
 * Stand-in for pi-subagents 0.84: registration succeeds like its event listener (which checks only
 * builtin and runtime-vs-runtime names), and `discover()` applies the rule its `mergeRuntimeAgents`
 * runs on every `subagent` call: a runtime agent sharing a name or alias with a configured one throws.
 */
function fakePiSubagents(configured: () => string[]) {
	const runtime = new Set<string>();
	return {
		runtime,
		pi: {
			getAllTools: () => [],
			events: {
				emit(event: string, req: any) {
					if (event !== RUNTIME_AGENT_REGISTER_EVENT) return;
					runtime.add(req.name);
					req.result = { ok: true, registration: { dispose: () => runtime.delete(req.name) } };
				},
			},
		},
		discover() {
			for (const key of configured()) {
				if (runtime.has(key)) throw new Error(`Runtime agent '${key}' collides with configured agent '${key}' on name or alias '${key}'.`);
			}
		},
	};
}

test("deckhandAgentSpecs defines worker, reviewer, researcher and simplifier using subagentOnlyExtensions and real paths", () => {
	const specs = deckhandAgentSpecs(ROOT);
	assert.deepEqual(
		specs.map((s) => s.name),
		["deckhand.worker", "deckhand.reviewer", "deckhand.researcher", "deckhand.simplifier"],
	);

	const byName = Object.fromEntries(specs.map((s) => [s.name, s.definition]));

	// Writer vs read-only roles and tools
	assert.equal(byName["deckhand.worker"].acceptanceRole, "writer");
	assert.ok(byName["deckhand.worker"].tools?.includes("edit"));
	assert.ok(byName["deckhand.worker"].tools?.includes("write"));
	assert.ok(byName["deckhand.worker"].skills?.includes("worktree-discipline"));
	// Writers start long work with bash_bg and collect it with pi-subagents' bg_wait (the shell is its provider).
	for (const t of ["bash_bg", "monitor", "shell_stop", "shell_list", "bg_wait"]) assert.ok(byName["deckhand.worker"].tools?.includes(t), `worker has ${t}`);
	assert.ok(!byName["deckhand.worker"].tools?.includes("wake_later"), "a child's wake_later timer dies with its turn");

	for (const ro of ["deckhand.reviewer", "deckhand.researcher", "deckhand.simplifier"]) {
		assert.equal(byName[ro].acceptanceRole, "read-only", `${ro} must be read-only`);
		assert.ok(!byName[ro].tools?.includes("edit"), `${ro} must not have edit`);
		assert.ok(!byName[ro].tools?.includes("write"), `${ro} must not have write`);
		for (const t of ["bash_bg", "bg_wait"]) assert.ok(!byName[ro].tools?.includes(t), `${ro} must not have ${t}`);
		assert.equal(byName[ro].thinking, "high");
		assert.equal(byName[ro].defaultContext, "fresh");
		assert.ok(byName[ro].subagentOnlyExtensions?.some((p) => p.endsWith("guardrails/readonly.ts")));
		assert.ok(byName[ro].subagentOnlyExtensions?.some((p) => p.endsWith("model-rules/index.ts")));
	}

	// All four use subagentOnlyExtensions (never `extensions`) so ambient provider extensions
	// still load in detached async runs, and explicitly include Deckhand's bundled antigravity
	// extension so `antigravity/*` models resolve in detached runners without settings.json hacks.
	for (const s of specs) {
		assert.equal(s.definition.extensions, undefined, `${s.name} should use subagentOnlyExtensions`);
		assert.ok((s.definition.subagentOnlyExtensions?.length ?? 0) > 0, `${s.name} should load subagentOnlyExtensions`);
		assert.ok(
			s.definition.subagentOnlyExtensions?.some((p) => p.endsWith("antigravity/index.ts")),
			`${s.name} must include bundled antigravity extension for detached async runs`,
		);
		for (const p of [...(s.definition.subagentOnlyExtensions ?? []), ...(s.definition.skillPath ?? [])]) {
			assert.ok(existsSync(p), `${s.name}: missing bundled path ${p}`);
		}
	}

	// Researcher defaults to async (ambient pi-web-access loads only in detached runner)
	assert.equal(byName["deckhand.researcher"].defaultAsync, true);
	for (const t of RESEARCHER_WEB_TOOLS) assert.ok(byName["deckhand.researcher"].tools?.includes(t));
});

test("deckhand.researcher filters optional web tools to those actually available in pi (never crashes without pi-web-access)", () => {
	const withoutWeb = deckhandAgentSpecs(ROOT, new Set(["read", "grep", "find", "ls", "bash"]));
	const researcherNoWeb = withoutWeb.find((s) => s.name === "deckhand.researcher")!.definition;
	for (const t of RESEARCHER_WEB_TOOLS) {
		assert.ok(!researcherNoWeb.tools?.includes(t), `${t} must be omitted when not registered`);
	}
	assert.ok(researcherNoWeb.tools?.includes("bash"));
	assert.ok(researcherNoWeb.tools?.includes("contact_supervisor"));

	const partialWeb = deckhandAgentSpecs(ROOT, new Set(["read", "web_search", "fetch_content"]));
	const researcherPartial = partialWeb.find((s) => s.name === "deckhand.researcher")!.definition;
	assert.ok(researcherPartial.tools?.includes("web_search"));
	assert.ok(researcherPartial.tools?.includes("fetch_content"));
	assert.ok(!researcherPartial.tools?.includes("source_check"));
	assert.ok(!researcherPartial.tools?.includes("get_search_content"));
});

test("discoverDeckhandResources excludes deckhand-desk", () => {
	const found = discoverDeckhandResources(ROOT);
	const skillNames = found.skillPaths.map((p) => path.basename(p));
	const promptNames = found.promptPaths.map((p) => path.basename(p));
	assert.deepEqual(skillNames, ["adversarial-review", "delegate", "research", "simplify", "worktree-discipline"]);
	assert.ok(!skillNames.includes("deckhand-desk"));
	assert.deepEqual(promptNames, ["delegate.md", "research.md", "review.md", "simplify.md"]);
});

test("registerDeckhandAgents registers all 4 via pi-subagents event contract and disposes cleanly", () => {
	const seen: any[] = [];
	let disposed = 0;
	const pi = {
		getAllTools: () => [{ name: "read" }, { name: "web_search" }],
		events: {
			emit(event: string, req: any) {
				if (event !== RUNTIME_AGENT_REGISTER_EVENT) return;
				seen.push(req);
				req.result = {
					ok: true,
					registration: {
						dispose() {
							disposed++;
						},
					},
				};
			},
		},
	};
	const summary = registerDeckhandAgents(pi, ROOT);
	assert.deepEqual(summary.registered, ["deckhand.worker", "deckhand.reviewer", "deckhand.researcher", "deckhand.simplifier"]);
	assert.deepEqual(summary.skipped, []);
	assert.deepEqual(summary.errors, []);
	assert.equal(seen.length, 4);
	assert.equal(seen[0].version, 1);
	const researcher = seen.find((r) => r.name === "deckhand.researcher");
	assert.ok(researcher.definition.tools.includes("web_search"));
	assert.ok(!researcher.definition.tools.includes("source_check"));

	summary.disposeAll();
	assert.equal(disposed, 4);
	summary.disposeAll();
	assert.equal(disposed, 4); // idempotent
});

test("registerDeckhandAgents no-ops cleanly when pi-subagents is absent and records collision errors without throwing", () => {
	const absent = registerDeckhandAgents({ events: { emit() {} } }, ROOT);
	assert.deepEqual(absent.registered, []);
	assert.equal(absent.skipped.length, 4);
	assert.deepEqual(absent.errors, []);

	const colliding = registerDeckhandAgents(
		{
			events: {
				emit(_e: string, req: any) {
					if (req.name === "deckhand.worker") req.result = { ok: false, error: new Error("collision") };
					else req.result = { ok: true, registration: { dispose() {} } };
				},
			},
		},
		ROOT,
	);
	assert.equal(colliding.registered.length, 3);
	assert.deepEqual(colliding.errors, [{ name: "deckhand.worker", error: "collision" }]);
	colliding.disposeAll();
});

test("extensions/agents registers on session_start, exposes resources_discover, and disposes on session_shutdown", () => {
	const handlers = new Map<string, ((...a: any[]) => any)[]>();
	let active = 0;
	const pi = {
		getAllTools: () => [],
		getCommands: () => [],
		on(ev: string, fn: (...a: any[]) => any) {
			handlers.set(ev, [...(handlers.get(ev) ?? []), fn]);
		},
		events: {
			emit(ev: string, req: any) {
				if (ev !== RUNTIME_AGENT_REGISTER_EVENT) return;
				active++;
				req.result = {
					ok: true,
					registration: {
						dispose() {
							active--;
						},
					},
				};
			},
		},
	};
	deckhandAgentsExtension(pi);
	assert.equal(active, 0);
	const res = handlers.get("resources_discover")?.[0]?.();
	assert.equal(res?.skillPaths?.length, 5);
	assert.equal(res?.promptPaths?.length, 4);
	for (const fn of handlers.get("session_start") ?? []) fn();
	assert.equal(active, 4);
	// Second session_start disposes previous registrations before re-registering
	for (const fn of handlers.get("session_start") ?? []) fn();
	assert.equal(active, 4);
	for (const fn of handlers.get("session_shutdown") ?? []) fn();
	assert.equal(active, 0);
});

// Deckhand passes a pi tab's -e paths through <data>/core/current (src/core/pi_integration.odin), but
// pi imports an extension by its realpath, so import.meta.url names the version's own folder,
// which a later update removes. What the integration hands its children or reads later comes from
// DECKHAND_PI_DIR instead (lib/integration-dir.ts), so it follows the link; only inside the same
// <data>/core tree as the copy that runs, so a pi below a tab that loads another copy keeps its own.
test("subagent extensions, skills, discovered resources and the bundled GPT rules come from DECKHAND_PI_DIR (core/current)", async () => {
	const tmp = realpathSync(mkdtempSync(path.join(os.tmpdir(), "dh-int-dir-")));
	const prev = process.env.DECKHAND_PI_DIR;
	const prevAgentDir = process.env.PI_CODING_AGENT_DIR;
	try {
		// <data>/core/<version>/pi, a copy of this integration, and <data>/core/current -> <version>
		const core = path.join(tmp, "core");
		const version = path.join(core, "0.1.0-aaaaaaaaaaaa", "pi");
		cpSync(ROOT, version, { recursive: true, filter: (src) => !/\/(node_modules|test)(\/|$)/.test(src.slice(ROOT.length)) });
		symlinkSync("0.1.0-aaaaaaaaaaaa", path.join(core, "current"));
		const link = path.join(core, "current", "pi");
		// pi imports the realpath: the version's own folder
		const agentsExt = (await import(pathToFileURL(path.join(version, "extensions/agents/index.ts")).href)).default;
		const rulesExt = (await import(pathToFileURL(path.join(version, "extensions/model-rules/index.ts")).href)).default;
		const run = (ext: any) => {
			const defs: any[] = [];
			const handlers = new Map<string, ((...a: any[]) => any)[]>();
			const pi = {
				getAllTools: () => [],
				getCommands: () => [],
				on(ev: string, fn: (...a: any[]) => any) {
					handlers.set(ev, [...(handlers.get(ev) ?? []), fn]);
				},
				events: {
					emit(ev: string, req: any) {
						if (ev !== RUNTIME_AGENT_REGISTER_EVENT) return;
						defs.push(req.definition);
						req.result = { ok: true, registration: { dispose() {} } };
					},
				},
			};
			ext(pi);
			for (const fn of handlers.get("session_start") ?? []) fn();
			const res = handlers.get("resources_discover")?.[0]?.();
			for (const fn of handlers.get("session_shutdown") ?? []) fn();
			return { defs, paths: defs.flatMap((d) => [...(d.subagentOnlyExtensions ?? []), ...(d.skillPath ?? [])]), discovered: [...(res?.skillPaths ?? []), ...(res?.promptPaths ?? [])] };
		};

		process.env.DECKHAND_PI_DIR = link;
		const viaLink = run(agentsExt);
		assert.equal(viaLink.defs.length, 4);
		assert.ok(viaLink.paths.length > 0 && viaLink.discovered.length > 0);
		for (const p of [...viaLink.paths, ...viaLink.discovered]) assert.ok(p.startsWith(`${link}/`), `through core/current: ${p}`);
		for (const p of viaLink.paths) assert.ok(existsSync(p), `present: ${p}`);

		// model-rules reads rules/gpt.md from that folder at each turn (no user rules): another
		// version of the same tree
		const other = path.join(core, "0.2.0-bbbbbbbbbbbb", "pi");
		mkdirSync(path.join(other, "rules"), { recursive: true });
		writeFileSync(path.join(other, "extensions.json"), "{}");
		writeFileSync(path.join(other, "rules/gpt.md"), "rules of the current version\n");
		process.env.PI_CODING_AGENT_DIR = path.join(tmp, "agent");
		process.env.DECKHAND_PI_DIR = other;
		let handler: any;
		rulesExt({ on(ev: string, fn: any) { if (ev === "before_agent_start") handler = fn; } });
		const ev = { systemPromptOptions: { sections: {} as Record<string, string> } };
		handler(ev, { model: { id: "gpt-5.4" } });
		assert.equal(ev.systemPromptOptions.sections.gpt_rules, "rules of the current version");

		// a folder without extensions.json, or outside this copy's <data>/core tree: the loaded folder
		const elsewhere = path.join(tmp, "elsewhere", "core", "current", "pi");
		mkdirSync(elsewhere, { recursive: true });
		writeFileSync(path.join(elsewhere, "extensions.json"), "{}");
		for (const dir of [path.join(tmp, "missing"), elsewhere, "relative/pi"]) {
			process.env.DECKHAND_PI_DIR = dir;
			const r = run(agentsExt);
			for (const p of r.paths) assert.ok(p.startsWith(`${version}/`), `${dir}: the loaded folder: ${p}`);
		}
		// a copy outside any <data>/core (this checkout) never takes an installed copy's folder
		process.env.DECKHAND_PI_DIR = link;
		const checkout = run(deckhandAgentsExtension);
		for (const p of checkout.paths) assert.ok(p.startsWith(`${ROOT}/`), `the checkout's own folder: ${p}`);

		// integrationDirFor itself
		assert.equal(integrationDirFor(version, link), link);
		assert.equal(integrationDirFor(version, other), other);
		assert.equal(integrationDirFor(version, elsewhere), version);
		assert.equal(integrationDirFor(ROOT, link), ROOT);
		assert.equal(integrationDirFor(version, undefined), version);
	} finally {
		if (prev === undefined) delete process.env.DECKHAND_PI_DIR;
		else process.env.DECKHAND_PI_DIR = prev;
		forgetDeckhandEnv(["DECKHAND_PI_DIR"]); // adoptEnv kept it in memory too
		if (prevAgentDir === undefined) delete process.env.PI_CODING_AGENT_DIR;
		else process.env.PI_CODING_AGENT_DIR = prevAgentDir;
		rmSync(tmp, { recursive: true, force: true });
	}
});

test("extensions/guardrails/readonly.ts always blocks writes, shell tools and mutating bash even when another guardrails claims GUARDRAILS_CAP", async () => {
	const handlers = new Map<string, any[]>();
	const listeners = new Map<string, ((x: any) => void)[]>();
	const pi = {
		on(ev: string, fn: any) {
			handlers.set(ev, [...(handlers.get(ev) ?? []), fn]);
		},
		registerCommand() {},
		getCommands: () => [],
		events: {
			on(ev: string, fn: any) {
				listeners.set(ev, [...(listeners.get(ev) ?? []), fn]);
			},
			emit(ev: string, payload: any) {
				for (const fn of listeners.get(ev) ?? []) fn(payload);
			},
		},
	};
	readonlyGuardrails(pi as any);
	const ctx = { cwd: ROOT, hasUI: false, ui: { notify() {}, confirm: async () => false } };
	// Simulate an ambient non-readonly guardrails extension claiming GUARDRAILS_CAP
	pi.events.emit(CAPS_CLAIM, { capability: GUARDRAILS_CAP, owner: "other-guardrails", version: 1 });
	for (const fn of handlers.get("session_start") ?? []) await fn({}, ctx);

	const runToolCall = async (ev: any) => {
		for (const fn of handlers.get("tool_call") ?? []) {
			const res = await fn(ev, ctx);
			if (res) return res;
		}
		return undefined;
	};

	assert.equal((await runToolCall({ toolName: "edit", input: { path: "foo.txt" } }))?.block, true);
	assert.equal((await runToolCall({ toolName: "write", input: { path: "foo.txt" } }))?.block, true);
	assert.equal((await runToolCall({ toolName: "bash_bg", input: { command: "echo hi" } }))?.block, true);
	assert.equal((await runToolCall({ toolName: "bash", input: { command: "rm -rf /tmp/foo" } }))?.block, true);
	assert.equal((await runToolCall({ toolName: "bash", input: { command: "git commit -m x" } }))?.block, true);
	assert.equal(await runToolCall({ toolName: "bash", input: { command: "git status" } }), undefined);
});

test("model-rules adds gpt_rules only for GPT models, expands ~ in PI_CODING_AGENT_DIR, and steps back if already set", () => {
	assert.equal(isGpt("gpt-5.4"), true);
	assert.equal(isGpt("openai/gpt-5.4-mini"), true);
	assert.equal(isGpt("claude-sonnet-4"), false);
	assert.equal(isGpt("gemini-2.5-pro"), false);

	const opts: { sections: Record<string, string> } = { sections: {} };
	assert.equal(addGptRules(opts, "claude-opus-4", "rules"), false);
	assert.equal(opts.sections.gpt_rules, undefined);
	assert.equal(addGptRules(opts, "gpt-5.4", "  bundled rules  "), true);
	assert.equal(opts.sections.gpt_rules, "bundled rules");
	// Steps back if another extension already populated gpt_rules
	assert.equal(addGptRules(opts, "gpt-5.4", "second copy"), false);
	assert.equal(opts.sections.gpt_rules, "bundled rules");

	// Extension respects user's <PI_CODING_AGENT_DIR>/rules/gpt.md (including leading ~ expansion)
	const tmp = mkdtempSync(path.join(os.tmpdir(), "dh-model-rules-"));
	const prev = process.env.PI_CODING_AGENT_DIR;
	try {
		mkdirSync(path.join(tmp, "rules"), { recursive: true });
		writeFileSync(path.join(tmp, "rules/gpt.md"), "custom gpt rules\n");
		process.env.PI_CODING_AGENT_DIR = tmp;

		let handler: any;
		modelRulesExtension({ on(ev: string, fn: any) { if (ev === "before_agent_start") handler = fn; } });
		const ev = { systemPromptOptions: { sections: {} as Record<string, string> } };
		handler(ev, { model: { id: "openai-codex/gpt-5.4" } });
		assert.equal(ev.systemPromptOptions.sections.gpt_rules, "custom gpt rules");

		// Leading ~ expands against os.homedir() instead of cwd
		const homeTmp = mkdtempSync(path.join(os.homedir(), ".dh-model-rules-test-"));
		try {
			mkdirSync(path.join(homeTmp, "rules"), { recursive: true });
			writeFileSync(path.join(homeTmp, "rules/gpt.md"), "tilde gpt rules\n");
			process.env.PI_CODING_AGENT_DIR = `~/${path.basename(homeTmp)}`;
			const ev2 = { systemPromptOptions: { sections: {} as Record<string, string> } };
			handler(ev2, { model: { id: "gpt-5.4" } });
			assert.equal(ev2.systemPromptOptions.sections.gpt_rules, "tilde gpt rules");
		} finally {
			rmSync(homeTmp, { recursive: true, force: true });
		}
	} finally {
		if (prev === undefined) delete process.env.PI_CODING_AGENT_DIR;
		else process.env.PI_CODING_AGENT_DIR = prev;
		rmSync(tmp, { recursive: true, force: true });
	}
});

test("extractPiSystemPrompt prefers Deckhand/pi tools (bash_bg, subagent, action_item, browser/todo) over built-ins when bridged", () => {
	const prompt = extractPiSystemPrompt({}, [{ name: "subagents_enable" }, { name: "bash_bg" }, { name: "action_item" }, { name: "browser_tabs" }]);
	assert.ok(prompt);
	assert.match(prompt, /deckhand\.reviewer/);
	assert.match(prompt, /deckhand\.researcher/);
	assert.match(prompt, /deckhand\.simplifier/);
	assert.match(prompt, /deckhand\.worker/);
	assert.match(prompt, /prefer bash_bg \/ monitor \/ wake_later/);
	assert.match(prompt, /over built-in invoke_subagent/);
	assert.match(prompt, /right-sidebar action item with action_item/);
	assert.match(prompt, /keep ask_user for blocking questions/);
	assert.match(prompt, /Prefer Deckhand\/pi MCP tools/);

	const withoutSubagentsOrShell = extractPiSystemPrompt({}, [{ name: "browser_open" }]);
	assert.ok(withoutSubagentsOrShell);
	assert.doesNotMatch(withoutSubagentsOrShell, /deckhand\.reviewer/);
	assert.doesNotMatch(withoutSubagentsOrShell, /bash_bg/);
	assert.doesNotMatch(withoutSubagentsOrShell, /action_item/);
});

test("extractPiSystemPrompt omits contradictory bash_bg and parent-only hints in subagent child sessions and uses [Deckhand pi subagent] framing", () => {
	const childPrompt = extractPiSystemPrompt(
		{},
		[
			{ name: "bash_bg" },
			{ name: "monitor" },
			{ name: "wake_later" },
			{ name: "contact_supervisor" },
			{ name: "pi_tab_open" },
			{ name: "action_item" },
			{ name: "subagents_enable" },
		],
		undefined,
		false,
		true,
		true,
		true,
	);
	assert.ok(childPrompt);
	assert.match(childPrompt, /^\[Deckhand pi subagent\]/);
	assert.match(childPrompt, /You are running as a Deckhand pi subagent\./);
	assert.doesNotMatch(childPrompt, /\[Deckhand pi session\]/);
	assert.doesNotMatch(childPrompt, /You are running inside a Deckhand pi tab/);
	assert.doesNotMatch(childPrompt, /prefer bash_bg \/ monitor \/ wake_later/);
	assert.doesNotMatch(childPrompt, /built-in background run_command/);
	assert.doesNotMatch(childPrompt, /spawning fresh isolated peer Pi tabs/);
	assert.doesNotMatch(childPrompt, /right-sidebar action item/);
	assert.doesNotMatch(childPrompt, /over built-in invoke_subagent/);
	assert.match(childPrompt, /Antigravity's built-in invoke_subagent, define_subagent and swarm are blocked in this session\./);

	// Researcher child with web_search still keeps the MCP web_search/fetch_content hint
	const researcherChild = extractPiSystemPrompt({}, [{ name: "web_search" }, { name: "contact_supervisor" }], undefined, false, true, true, true);
	assert.ok(researcherChild);
	assert.match(researcherChild, /^\[Deckhand pi subagent\]/);
	assert.match(researcherChild, /web_search\/fetch_content/);

	// Child with zero bridged tools + deckhandFirstHook + noDelegation also uses [Deckhand pi subagent]
	const zeroToolsChild = extractPiSystemPrompt({}, [], undefined, false, true, true, true);
	assert.ok(zeroToolsChild);
	assert.match(zeroToolsChild, /^\[Deckhand pi subagent\]/);
	assert.doesNotMatch(zeroToolsChild, /You are running inside a Deckhand pi tab/);
	assert.match(zeroToolsChild, /Antigravity's built-in invoke_subagent, define_subagent and swarm are blocked in this session\./);
});

test("bundled default role bodies exist under lib/agent-defaults, compose with pi runtime footers, and update worker global-AGENTS wording", () => {
	assert.deepEqual([...DECKHAND_AGENT_ROLES], ["worker", "reviewer", "researcher", "simplifier"]);
	assert.equal(SUBAGENT_PROFILE_MAX_BYTES, 64 * 1024);

	for (const role of DECKHAND_AGENT_ROLES) {
		const defaultPath = path.join(ROOT, "lib", "agent-defaults", `${role}.md`);
		assert.ok(existsSync(defaultPath), `missing bundled default body ${defaultPath}`);
		const body = defaultAgentBody(role);
		assert.ok(body.length > 50, `${role} default body must be non-empty`);
		assert.doesNotMatch(body, /contact_supervisor/, `${role} bundled default body must be harness-neutral (no contact_supervisor)`);
		assert.doesNotMatch(body, /bash_bg|shell_stop/, `${role} bundled default body must be harness-neutral (no pi shell lifecycle rules)`);
	}
	assert.doesNotMatch(defaultAgentBody("worker"), /global AGENTS\.md/i, "worker default body should reference repo AGENTS.md/CLAUDE.md and brief constraints");
	assert.match(defaultAgentBody("worker"), /AGENTS\.md\s*\/\s*CLAUDE\.md/);

	const specs = deckhandAgentSpecs(ROOT);
	const byName = Object.fromEntries(specs.map((s) => [s.name, s.definition]));
	assert.match(byName["deckhand.worker"].systemPrompt, /contact_supervisor/);
	assert.match(byName["deckhand.worker"].systemPrompt, /bash_bg/);
	assert.match(byName["deckhand.worker"].systemPrompt, /shell_stop/);
	// Long work: bash_bg, keep working, collect with blocking bg_wait; tasks still die at turn end.
	assert.match(byName["deckhand.worker"].systemPrompt, /Start long builds and test runs with `bash_bg`, keep working, then collect them before you report with blocking `bg_wait\(\{ stopOnAttention: false \}\)`\. It returns when the first running task ends/);
	assert.match(byName["deckhand.worker"].systemPrompt, /Call it again for the next one/);
	assert.match(byName["deckhand.worker"].systemPrompt, /Use `all: true` only when every running task is work that will end; `shell_stop` servers and watchers you no longer need\./);
	assert.doesNotMatch(byName["deckhand.worker"].systemPrompt, /`all: true` for every task/);
	// Fallback when bg_wait cannot see the tasks (older pi-subagents, wait tool off).
	assert.match(byName["deckhand.worker"].systemPrompt, /If `bg_wait` says there is nothing to wait for while `shell_list` shows your tasks running .*wait in blocking `bash` instead: `while kill -0 <pid>; do sleep 5; done`/);
	assert.match(byName["deckhand.worker"].systemPrompt, /your `bash_bg` tasks still die with you/);
	assert.match(byName["deckhand.worker"].systemPrompt, /wait for them with `bg_wait` or `shell_stop` them first/);
	assert.doesNotMatch(byName["deckhand.worker"].systemPrompt, /Run long builds and test runs in plain `bash`/);
	assert.doesNotMatch(byName["deckhand.worker"].systemPrompt, /belongs in plain `bash`, not `bash_bg`/);
	assert.match(byName["deckhand.worker"].systemPrompt, /## Result/);
	// Read-only roles that write notes get the scratch folder (pi footer only: the bodies are shared with Claude exports).
	for (const ro of ["deckhand.reviewer", "deckhand.researcher", "deckhand.simplifier"]) assert.match(byName[ro].systemPrompt, /Scratch files only under `\$DECKHAND_SCRATCH`\./, ro);
	for (const role of DECKHAND_AGENT_ROLES) assert.doesNotMatch(defaultAgentBody(role), /DECKHAND_SCRATCH/, `${role} body stays harness-neutral`);
	assert.match(byName["deckhand.reviewer"].systemPrompt, /contact_supervisor/);
	assert.match(byName["deckhand.reviewer"].systemPrompt, /VERDICT: approve \| approve-with-fixes \| block/);
	assert.match(byName["deckhand.researcher"].systemPrompt, /contact_supervisor/);
	assert.match(byName["deckhand.researcher"].systemPrompt, /## Bottom line/);
	assert.match(byName["deckhand.simplifier"].systemPrompt, /contact_supervisor/);
	assert.match(byName["deckhand.simplifier"].systemPrompt, /VERDICT: simplify \| pivot \| keep-current/);
});

test("1-file subagent profile honors canonical YAML frontmatter (mode, tools, description, model, thinking, skills, mcpServers) with no mode lockout while preserving pi footer and Option A context boundary", () => {
	const notesDir = mkdtempSync(path.join(os.tmpdir(), "dh-agent-profiles-"));
	try {
		const agentsDir = path.join(notesDir, "instructions", "agents");
		mkdirSync(agentsDir, { recursive: true });
		writeFileSync(
			path.join(agentsDir, "researcher.md"),
			[
				"---",
				"name: researcher",
				"description: Custom Zig and Odin RFC researcher",
				"mode: writer",
				"model: claude-bridge/claude-sonnet-4-6",
				"thinking: medium",
				"tools: [read, search, edit, web]",
				"excludeTools: [write]",
				"mcpServers: [blender]",
				"async: false",
				"timeoutMs: 45000",
				"---",
				"You are my custom external researcher focused on Zig and Odin RFCs.",
				"",
				"- Always cite exact commit SHAs.",
				"",
			].join("\n"),
		);

		assert.equal(hasCustomizedAgentProfile("researcher", notesDir), true);
		assert.equal(hasCustomizedAgentProfile("worker", notesDir), false);
		const loaded = loadUserAgentProfiles(notesDir);
		assert.equal(loaded.researcher.customized, true);
		assert.equal(loaded.researcher.bodyCustomized, true);
		assert.equal(loaded.worker.customized, false);

		const specs = deckhandAgentSpecs(ROOT, new Set(["read", "bash", "web_search"]), notesDir);
		const byName = Object.fromEntries(specs.map((s) => [s.name, s.definition]));

		// Customized researcher: user body + code-owned pi footer, frontmatter fully honored (NO read-only lockout!)
		const r = byName["deckhand.researcher"];
		assert.match(r.systemPrompt, /^You are my custom external researcher focused on Zig and Odin RFCs\./);
		assert.match(r.systemPrompt, /Always cite exact commit SHAs\./);
		assert.match(r.systemPrompt, /contact_supervisor/, "code-owned pi runtime footer preserved");
		assert.match(r.systemPrompt, /## Bottom line/, "code-owned output format preserved");
		assert.equal(r.description, "Custom Zig and Odin RFC researcher");
		assert.equal(r.acceptanceRole, "writer", "mode: writer honored even on built-in researcher");
		assert.equal(r.model, "claude-bridge/claude-sonnet-4-6");
		assert.equal(r.thinking, "medium");
		assert.equal(r.defaultAsync, false);
		assert.equal(r.defaultTimeoutMs, 45000);
		assert.equal(r.defaultContext, "fresh");
		assert.ok(r.tools?.includes("edit"), "portable edit token expands to edit");
		assert.ok(!r.tools?.includes("write"), "excludeTools removes write");
		assert.deepEqual(r.excludeTools, ["write"]);
		assert.ok(r.tools?.includes("web_search"), "available web tool included");
		assert.ok(!r.tools?.includes("source_check"), "unavailable web tool filtered");
		assert.ok(!r.tools?.includes("mcp"), "explicit mcpServers allowlist must NOT add unrestricted generic mcp tool");
		assert.deepEqual(r.mcpDirectTools, ["blender"]);
		assert.ok(r.subagentOnlyExtensions?.some((p) => p.endsWith("guardrails/index.ts")), "writer mode loads writer guardrails");
		assert.ok(r.subagentOnlyExtensions?.some((p) => p.endsWith("shell/index.ts")), "writer mode loads shell extension");
		assert.ok(!r.subagentOnlyExtensions?.some((p) => p.endsWith("guardrails/readonly.ts")), "writer mode drops readonly guardrails");
		assert.equal(r.inheritGlobalContext, false, "customized body disables inheritGlobalContext");
		assert.equal(r.inheritProjectContext, true, "customized role keeps inheritProjectContext");

		// Unmodified roles keep built-in default + inheritGlobalContext: true + inheritProjectContext: true
		for (const name of ["deckhand.worker", "deckhand.reviewer", "deckhand.simplifier"]) {
			assert.equal(byName[name].inheritGlobalContext, true, `${name} unmodified keeps inheritGlobalContext: true`);
			assert.equal(byName[name].inheritProjectContext, true, `${name} unmodified keeps inheritProjectContext: true`);
		}
	} finally {
		rmSync(notesDir, { recursive: true, force: true });
	}
});

test("subagent profile sanitization: frontmatter, NUL stripping, CRLF, secret redaction, 64 KiB UTF-8 line cap, and byte-identical default check", () => {
	assert.equal(stripYamlFrontmatter("---\nname: x\n---\nHello"), "Hello");
	assert.equal(stripYamlFrontmatter("---\r\nname: x\r\n---\r\nHello"), "Hello");
	assert.equal(stripYamlFrontmatter("---\n---\nHello"), "Hello");
	assert.equal(stripYamlFrontmatter("---\nname: x\n---"), "");
	assert.equal(stripYamlFrontmatter("---\nname: x\n---\nPart 1\n---\nPart 2"), "Part 1\n---\nPart 2");
	assert.equal(stripYamlFrontmatter("Body\n---\nSection\n---"), "Body\n---\nSection\n---");
	// Markdown starting with a horizontal rule (blank line after --- or no key: value line) must NOT be stripped
	assert.equal(stripYamlFrontmatter("---\n\nBody para\n\n---\n\nRest"), "---\n\nBody para\n\n---\n\nRest");
	assert.equal(stripYamlFrontmatter("---\nJust a heading line\n---\nRest"), "---\nJust a heading line\n---\nRest");

	// isCustomizedDeckhandChildPrompt decides from launched prompt (no disk TOCTOU)
	const defWorker = composeDefaultSystemPrompt("worker");
	assert.equal(isCustomizedDeckhandChildPrompt(`<active_agent name="deckhand.worker"/>\n\n${defWorker}\n\n<project_context>repo</project_context>`), false);
	assert.equal(
		isCustomizedDeckhandChildPrompt(`<active_agent name="deckhand.worker"/>\n\n${defaultAgentBody("worker")}\n- Extra line.\n\nFooter`),
		true,
	);
	assert.equal(isCustomizedDeckhandChildPrompt(`<active_agent name="blender-artist"/>\n\nCustom 3D artist`), false);

	const notesDir = mkdtempSync(path.join(os.tmpdir(), "dh-agent-sanitize-"));
	try {
		const agentsDir = path.join(notesDir, "instructions", "agents");
		mkdirSync(agentsDir, { recursive: true });

		// 1. NUL bytes, CRLF, and secrets redacted
		writeFileSync(
			path.join(agentsDir, "worker.md"),
			"---\r\nrole: worker\r\n---\r\nCustom\0 worker\r\ntoken=ghp_abcdefghijklmnopqrstuvwxyz0123456789AB\r\npassword=supersecretvalue123\r\n",
		);
		const p1 = loadUserAgentProfiles(notesDir).worker;
		assert.equal(p1.customized, true);
		assert.equal(p1.body.includes("\0"), false, "NUL bytes must be stripped");
		assert.equal(p1.body.includes("\r"), false, "CRLF normalized to LF");
		assert.doesNotMatch(p1.body, /ghp_/);
		assert.doesNotMatch(p1.body, /supersecretvalue123/);
		assert.match(p1.body, /\[REDACTED\]/);

		// 2. Byte-identical default (even with CRLF + trailing spaces + frontmatter) is treated as unmodified
		writeFileSync(
			path.join(agentsDir, "reviewer.md"),
			`---\r\nname: reviewer\r\n---\r\n\r\n${defaultAgentBody("reviewer").replace(/\n/g, "\r\n")}   \r\n`,
		);
		assert.equal(hasCustomizedAgentProfile("reviewer", notesDir), false, "byte-identical default body must be treated as unmodified");
		assert.equal(loadUserAgentProfiles(notesDir).reviewer.customized, false);

		// 3. 64 KiB UTF-8 byte & newline boundary cap (multi-byte emoji never split)
		const line = `Rule 🚀 line with utf8 content 漢字 and padding to test clean line boundary capping.\n`;
		const oversized = line.repeat(1000); // > 80 KiB
		assert.ok(Buffer.byteLength(oversized, "utf8") > SUBAGENT_PROFILE_MAX_BYTES);
		writeFileSync(path.join(agentsDir, "simplifier.md"), oversized);
		const p3 = loadUserAgentProfiles(notesDir).simplifier;
		assert.equal(p3.customized, true);
		assert.ok(Buffer.byteLength(p3.body, "utf8") <= SUBAGENT_PROFILE_MAX_BYTES, "capped at <= 64 KiB UTF-8 bytes");
		assert.equal(p3.body.includes("\uFFFD"), false, "must not produce UTF-8 replacement characters");
		assert.equal(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/.test(p3.body), false, "must not leave lone surrogates");
		assert.ok(p3.body.endsWith("boundary capping."), "should cap on a clean newline boundary");

		// Single huge emoji line (no newlines) still caps cleanly at UTF-8 boundary
		writeFileSync(path.join(agentsDir, "researcher.md"), `a${"🚀".repeat(20000)}`);
		const p4 = loadUserAgentProfiles(notesDir).researcher;
		assert.equal(p4.customized, true);
		assert.ok(Buffer.byteLength(p4.body, "utf8") <= SUBAGENT_PROFILE_MAX_BYTES);
		assert.equal(p4.body.includes("\uFFFD"), false);
		assert.equal(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/.test(p4.body), false);
	} finally {
		rmSync(notesDir, { recursive: true, force: true });
	}
});

test("subagent profile safety: symlinked dirs/files, non-regular files, and empty/frontmatter-only files fall back to built-in defaults", () => {
	const tmp = mkdtempSync(path.join(os.tmpdir(), "dh-agent-safety-"));
	try {
		const outside = path.join(tmp, "outside");
		mkdirSync(outside, { recursive: true });
		writeFileSync(path.join(outside, "evil.md"), "Injected external prompt");

		// 1. Symlinked <role>.md, directory at <role>.md, empty file, frontmatter-only file
		const notes1 = path.join(tmp, "notes1");
		const agents1 = path.join(notes1, "instructions", "agents");
		mkdirSync(agents1, { recursive: true });
		symlinkSync(path.join(outside, "evil.md"), path.join(agents1, "worker.md"));
		mkdirSync(path.join(agents1, "reviewer.md")); // directory, not regular file
		writeFileSync(path.join(agents1, "researcher.md"), "   \n\t\r\n");
		writeFileSync(path.join(agents1, "simplifier.md"), "---\nname: simplifier\n---\n   \n");

		const loaded1 = loadUserAgentProfiles(notes1);
		for (const role of DECKHAND_AGENT_ROLES) {
			assert.equal(loaded1[role].customized, false, `${role} must fall back to built-in default`);
			assert.equal(loaded1[role].body, defaultAgentBody(role));
		}

		// 2. Symlinked instructions/agents directory
		const notes2 = path.join(tmp, "notes2");
		mkdirSync(path.join(notes2, "instructions"), { recursive: true });
		const realAgents = path.join(tmp, "real-agents");
		mkdirSync(realAgents, { recursive: true });
		writeFileSync(path.join(realAgents, "worker.md"), "Should not be loaded via symlinked agents dir");
		symlinkSync(realAgents, path.join(notes2, "instructions", "agents"));
		assert.equal(hasCustomizedAgentProfile("worker", notes2), false);

		// 3. Symlinked instructions directory
		const notes3 = path.join(tmp, "notes3");
		mkdirSync(notes3, { recursive: true });
		const realInst = path.join(tmp, "real-instructions");
		mkdirSync(path.join(realInst, "agents"), { recursive: true });
		writeFileSync(path.join(realInst, "agents", "worker.md"), "Should not be loaded via symlinked instructions dir");
		symlinkSync(realInst, path.join(notes3, "instructions"));
		assert.equal(hasCustomizedAgentProfile("worker", notes3), false);
	} finally {
		rmSync(tmp, { recursive: true, force: true });
	}
});

test("registerDeckhandAgents falls back to built-in default if pi-subagents rejects a customized profile", () => {
	const notesDir = mkdtempSync(path.join(os.tmpdir(), "dh-agent-fallback-"));
	try {
		const agentsDir = path.join(notesDir, "instructions", "agents");
		mkdirSync(agentsDir, { recursive: true });
		writeFileSync(path.join(agentsDir, "reviewer.md"), "Custom reviewer prompt that triggers rejection.");

		const seen: any[] = [];
		let disposed = 0;
		const pi = {
			getAllTools: () => [{ name: "read" }],
			events: {
				emit(ev: string, req: any) {
					if (ev !== RUNTIME_AGENT_REGISTER_EVENT) return;
					seen.push(req);
					if (req.name === "deckhand.reviewer" && req.definition.inheritGlobalContext === false) {
						req.result = { ok: false, error: new Error("rejected customized spec") };
						return;
					}
					req.result = {
						ok: true,
						registration: {
							dispose() {
								disposed++;
							},
						},
					};
				},
			},
		};

		const summary = registerDeckhandAgents(pi, ROOT, undefined, notesDir);
		assert.deepEqual(summary.registered, ["deckhand.worker", "deckhand.reviewer", "deckhand.researcher", "deckhand.simplifier"]);
		assert.deepEqual(summary.errors, [{ name: "deckhand.reviewer", error: "rejected customized spec" }]);

		const reviewerAttempts = seen.filter((r) => r.name === "deckhand.reviewer");
		assert.equal(reviewerAttempts.length, 2, "must attempt customized spec then immediately fall back to built-in default");
		assert.equal(reviewerAttempts[0].definition.inheritGlobalContext, false);
		assert.equal(reviewerAttempts[1].definition.inheritGlobalContext, true);
		assert.ok(reviewerAttempts[1].definition.systemPrompt.startsWith(defaultAgentBody("reviewer")));

		summary.disposeAll();
		assert.equal(disposed, 4);
	} finally {
		rmSync(notesDir, { recursive: true, force: true });
	}
});

test("extensions/agents live-refreshes on before_agent_start only when profile signature changes", () => {
	const notesDir = mkdtempSync(path.join(os.tmpdir(), "dh-agent-live-"));
	const prevNotes = process.env.PI_KIT_NOTES_DIR;
	try {
		const agentsDir = path.join(notesDir, "instructions", "agents");
		mkdirSync(agentsDir, { recursive: true });
		process.env.PI_KIT_NOTES_DIR = notesDir;
		const explicit = path.join(notesDir, "harness-skills", "pi-explicit-projects", "0123456789abcdef");
		const activeRoot = path.join(notesDir, "harness-skills", "pi-projects", "0123456789abcdef");
		const checked = path.join(explicit, "checked");
		mkdirSync(checked, { recursive: true });
		writeFileSync(path.join(checked, "SKILL.md"), "Checked copy");
		mkdirSync(path.join(notesDir, "skills", "checked"), { recursive: true });
		writeFileSync(path.join(notesDir, "skills", "checked", "SKILL.md"), "Mutable raw");
		writeFileSync(path.join(agentsDir, "worker.md"), "---\nskills: [checked]\n---\nWorker");
		process.env.DECKHAND_PI_SKILL_DIRS = JSON.stringify([activeRoot, explicit]);

		const handlers = new Map<string, ((...a: any[]) => any)[]>();
		const registeredDefs = new Map<string, any>();
		let registerCalls = 0;
		let active = 0;
		const pi = {
			getAllTools: () => [],
			getCommands: () => [],
			on(ev: string, fn: (...a: any[]) => any) {
				handlers.set(ev, [...(handlers.get(ev) ?? []), fn]);
			},
			events: {
				emit(ev: string, req: any) {
					if (ev !== RUNTIME_AGENT_REGISTER_EVENT) return;
					registerCalls++;
					active++;
					registeredDefs.set(req.name, req.definition);
					req.result = {
						ok: true,
						registration: {
							dispose() {
								active--;
							},
						},
					};
				},
			},
		};

		deckhandAgentsExtension(pi);
		assert.equal(process.env.DECKHAND_PI_SKILL_DIRS, undefined);
		for (const fn of handlers.get("session_start") ?? []) fn();
		assert.equal(registerCalls, 4);
		assert.equal(active, 4);
		assert.equal(registeredDefs.get("deckhand.researcher").inheritGlobalContext, true);

		// Unchanged signature on before_agent_start -> zero re-registrations
		const sig0 = agentProfilesSignature(notesDir);
		for (const fn of handlers.get("before_agent_start") ?? []) fn();
		assert.equal(registerCalls, 4, "unchanged profiles must not re-register");
		assert.equal(agentProfilesSignature(notesDir), sig0);

		// Create customized researcher.md -> before_agent_start detects signature change and re-registers
		writeFileSync(path.join(agentsDir, "researcher.md"), "Custom researcher v1");
		const sig1 = agentProfilesSignature(notesDir);
		assert.notEqual(sig1, sig0);
		for (const fn of handlers.get("before_agent_start") ?? []) fn();
		assert.equal(registerCalls, 8);
		assert.equal(active, 4);
		assert.equal(registeredDefs.get("deckhand.researcher").inheritGlobalContext, false);
		assert.match(registeredDefs.get("deckhand.researcher").systemPrompt, /^Custom researcher v1\n\n/);

		// Unchanged again -> no re-registration
		for (const fn of handlers.get("before_agent_start") ?? []) fn();
		assert.equal(registerCalls, 8);

		// Edit researcher.md -> re-registers with v2
		writeFileSync(path.join(agentsDir, "researcher.md"), "Custom researcher v2");
		for (const fn of handlers.get("before_agent_start") ?? []) fn();
		assert.equal(registerCalls, 12);
		assert.match(registeredDefs.get("deckhand.researcher").systemPrompt, /^Custom researcher v2\n\n/);

		// Remove researcher.md -> re-registers with built-in default
		unlinkSync(path.join(agentsDir, "researcher.md"));
		for (const fn of handlers.get("before_agent_start") ?? []) fn();
		assert.equal(registerCalls, 16);
		assert.equal(active, 4);
		assert.equal(registeredDefs.get("deckhand.researcher").inheritGlobalContext, true);

		assert.deepEqual(registeredDefs.get("deckhand.worker").skillPath, [checked]);
		rmSync(checked, { recursive: true });
		const graduated = path.join(activeRoot, "checked");
		mkdirSync(graduated, { recursive: true });
		writeFileSync(path.join(graduated, "SKILL.md"), "Active copy");
		for (const fn of handlers.get("before_agent_start") ?? []) fn();
		assert.deepEqual(registeredDefs.get("deckhand.worker").skillPath, [graduated]);
		rmSync(graduated, { recursive: true });
		for (const fn of handlers.get("before_agent_start") ?? []) fn();
		assert.equal(registeredDefs.get("deckhand.worker").skills, undefined);
		assert.equal(registeredDefs.get("deckhand.worker").skillPath, undefined);
		mkdirSync(checked);
		writeFileSync(path.join(checked, "SKILL.md"), "Confirmed again");
		for (const fn of handlers.get("before_agent_start") ?? []) fn();
		assert.deepEqual(registeredDefs.get("deckhand.worker").skillPath, [checked]);
		for (const fn of handlers.get("session_shutdown") ?? []) fn();
		assert.equal(active, 0);
	} finally {
		forgetDeckhandEnv(["DECKHAND_PI_SKILL_DIRS"]);
		if (prevNotes === undefined) delete process.env.PI_KIT_NOTES_DIR;
		else process.env.PI_KIT_NOTES_DIR = prevNotes;
		rmSync(notesDir, { recursive: true, force: true });
	}
});

const PI_SUBAGENTS_ALLOWED_DEF_KEYS = new Set([
	"description",
	"systemPrompt",
	"aliases",
	"tools",
	"excludeTools",
	"allowNestedSubagents",
	"mcpDirectTools",
	"model",
	"thinking",
	"systemPromptMode",
	"inheritProjectContext",
	"inheritGlobalContext",
	"inheritSkills",
	"defaultContext",
	"defaultAsync",
	"defaultTimeoutMs",
	"defaultToolTimeoutMs",
	"defaultAcceptance",
	"acceptanceRole",
	"runner",
	"machine",
	"skills",
	"skillPath",
	"extensions",
	"subagentOnlyExtensions",
	"mutationTools",
	"output",
	"outputMode",
	"defaultReads",
	"defaultProgress",
	"interactive",
	"maxSubagentDepth",
	"toolBudget",
	"permissions",
]);

test("parseAgentMarkdown parses all canonical YAML frontmatter keys, lists, booleans, ints, and preserves horizontal rules", () => {
	assert.equal(isValidAgentSlug("blender-artist_1"), true);
	assert.equal(isValidAgentSlug("../bad"), false);
	assert.equal(isValidAgentSlug("Upper"), false);

	const full = parseAgentMarkdown(`---
name: blender-artist
description: "3D scene builder: lighting"
mode: read-only
model: antigravity/gemini-4-neon
thinking: xhigh
fallbackModels:
  - claude-bridge/claude-opus-5-5
  - openai-codex/gpt-5.4
crossProvider: false
tools: read, search, execute
excludeTools: [bash]
skills: [blender-lighting]
mcpServers: [blender]
harnesses: [pi, claude]
projects: [/tmp/proj-a]
async: true
timeoutMs: 90000
---

Inspect 3D meshes.
`);
	assert.equal(full.hasFrontmatter, true);
	assert.equal(full.frontmatter.name, "blender-artist");
	assert.equal(full.frontmatter.description, "3D scene builder: lighting");
	assert.equal(full.frontmatter.mode, "read-only");
	assert.equal(full.frontmatter.model, "antigravity/gemini-4-neon");
	assert.equal(full.frontmatter.thinking, "xhigh");
	assert.deepEqual(full.frontmatter.fallbackModels, ["claude-bridge/claude-opus-5-5", "openai-codex/gpt-5.4"]);
	assert.equal(full.frontmatter.crossProvider, false);
	assert.deepEqual(full.frontmatter.tools, ["read", "search", "execute"]);
	assert.deepEqual(full.frontmatter.excludeTools, ["bash"]);
	assert.deepEqual(full.frontmatter.skills, ["blender-lighting"]);
	assert.deepEqual(full.frontmatter.mcpServers, ["blender"]);
	assert.deepEqual(full.frontmatter.harnesses, ["pi", "claude"]);
	assert.deepEqual(full.frontmatter.projects, ["/tmp/proj-a"]);
	assert.equal(full.frontmatter.async, true);
	assert.equal(full.frontmatter.timeoutMs, 90000);
	assert.equal(full.body, "Inspect 3D meshes.");

	const emptyMcp = parseAgentMarkdown("---\nmcpServers: []\n---\nBody");
	assert.deepEqual(emptyMcp.frontmatter.mcpServers, []);

	const hr = parseAgentMarkdown("---\n\n# Heading\n");
	assert.equal(hr.hasFrontmatter, false);
	assert.equal(hr.body, "---\n\n# Heading");
});

test("resolveSubagentModel implements deterministic cross-provider routing, subscription preference, and fallback chain", () => {
	assert.equal(providerFamily("antigravity/gemini-4-neon"), "google");
	assert.equal(providerFamily("claude-bridge/claude-opus-5-5"), "anthropic");
	assert.equal(providerFamily("claude-bridge-work/claude-sonnet-4-6"), "anthropic");
	assert.equal(providerFamily("openai-codex/gpt-5.4"), "openai");
	assert.equal(isSubscriptionProvider("claude-bridge/claude-opus-5-5"), true);
	assert.equal(isSubscriptionProvider("anthropic/claude-opus-5-5"), false);

	const avail = [
		"antigravity/default",
		"antigravity/gemini-4-neon",
		"anthropic/claude-opus-5-5",
		"claude-bridge/claude-opus-5-5",
		"openai-codex/gpt-5.4",
	];

	// 1. Default reviewer (crossProvider defaults true) on Google parent -> picks subscription Anthropic model over paid API
	assert.equal(
		resolveSubagentModel({ role: "reviewer", parentModel: "antigravity/gemini-4-neon", availableModels: avail }),
		"claude-bridge/claude-opus-5-5",
	);

	// 2. Reviewer with explicit crossProvider: false keeps same-provider explicit model
	assert.equal(
		resolveSubagentModel({
			role: "reviewer",
			fm: { model: "antigravity/gemini-4-neon", crossProvider: false },
			parentModel: "antigravity/gemini-4-neon",
			availableModels: avail,
		}),
		"antigravity/gemini-4-neon",
	);

	// 3. Reviewer with crossProvider: true and same-provider primary deprioritizes primary to cross-provider fallback
	assert.equal(
		resolveSubagentModel({
			role: "reviewer",
			fm: { model: "antigravity/gemini-4-neon", fallbackModels: ["openai-codex/gpt-5.4"] },
			parentModel: "google/gemini-3-pro",
			availableModels: avail,
		}),
		"openai-codex/gpt-5.4",
	);

	// 4. Primary unavailable in registry -> walks fallbackModels
	assert.equal(
		resolveSubagentModel({
			role: "worker",
			fm: { model: "missing/model-x", fallbackModels: ["openai-codex/gpt-5.4", "claude-bridge/claude-opus-5-5"] },
			parentModel: "antigravity/gemini-4-neon",
			availableModels: avail,
		}),
		"openai-codex/gpt-5.4",
	);

	// 5. model: "inherit" with no crossProvider -> undefined (inherit parent)
	assert.equal(
		resolveSubagentModel({
			role: "worker",
			fm: { model: "inherit" },
			parentModel: "antigravity/gemini-4-neon",
			availableModels: avail,
		}),
		undefined,
	);

	// 6. Default reviewer (no explicit model/fallbackModels) MUST NOT silently select a direct paid API key
	assert.equal(
		resolveSubagentModel({
			role: "reviewer",
			parentModel: "claude-bridge/claude-opus-5-5",
			availableModels: ["claude-bridge/claude-opus-5-5", "openai/gpt-4o-mini"],
		}),
		undefined,
	);
	// Explicit user-configured direct API model in fallbackModels IS honored
	assert.equal(
		resolveSubagentModel({
			role: "reviewer",
			fm: { fallbackModels: ["openai/gpt-4o-mini"] },
			parentModel: "claude-bridge/claude-opus-5-5",
			availableModels: ["claude-bridge/claude-opus-5-5", "openai/gpt-4o-mini"],
		}),
		"openai/gpt-4o-mini",
	);

	// 7. parseAgentMarkdown handles quoted scalar with inline # comment
	const inlineComment = parseAgentMarkdown('---\nmodel: "opus" # pinned\ndescription: \'Review safely\' # note\n---\nBody.\n');
	assert.equal(inlineComment.frontmatter.model, "opus");
	assert.equal(inlineComment.frontmatter.description, "Review safely");
});

test("dynamic global + project custom agent discovery, project override, harnesses/projects filters, skill resolution, and pi-subagents schema allowlist", () => {
	const tmp = mkdtempSync(path.join(os.tmpdir(), "dh-agent-v2-dyn-"));
	try {
		const notesDir = path.join(tmp, "notes");
		const dataDir = path.join(tmp, "data");
		const repoDir = path.join(tmp, "repo");
		const subCwd = path.join(repoDir, "packages", "app");
		const otherDir = path.join(tmp, "other");
		mkdirSync(path.join(notesDir, "instructions", "agents"), { recursive: true });
		mkdirSync(path.join(notesDir, "skills", "notes-skill"), { recursive: true });
		mkdirSync(path.join(dataDir, "harness-skills", "pi-explicit", "notes-skill"), { recursive: true });
		mkdirSync(path.join(dataDir, "harness-skills", "pi", "exported-skill"), { recursive: true });
		mkdirSync(path.join(repoDir, ".git"), { recursive: true });
		mkdirSync(path.join(repoDir, ".deckhand", "agents"), { recursive: true });
		mkdirSync(subCwd, { recursive: true });
		mkdirSync(otherDir, { recursive: true });

		writeFileSync(path.join(notesDir, "skills", "notes-skill", "SKILL.md"), "---\nname: notes-skill\ndescription: Example\nstatus: draft\n---\n# Mutable notes skill\n");
		writeFileSync(path.join(dataDir, "harness-skills", "pi-explicit", "notes-skill", "SKILL.md"), "# Checked copy\n");
		writeFileSync(path.join(dataDir, "harness-skills", "pi", "exported-skill", "SKILL.md"), "# Exported skill\n");

		// Built-in worker flipped to read-only (no mode lockout!)
		writeFileSync(
			path.join(notesDir, "instructions", "agents", "worker.md"),
			"---\nmode: read-only\nskills: [notes-skill, exported-skill]\n---\nRead-only worker body.\n",
		);
		// Global custom agent (will be overridden by project copy below)
		writeFileSync(
			path.join(notesDir, "instructions", "agents", "blender-artist.md"),
			"---\ndescription: Global artist\nmcpServers: [blender]\n---\nGlobal artist prompt.\n",
		);
		// Global custom agent restricted to claude harness only (must be skipped in pi)
		writeFileSync(
			path.join(notesDir, "instructions", "agents", "claude-only.md"),
			"---\nharnesses: [claude]\n---\nClaude only agent.\n",
		);
		// Global custom agent scoped to otherDir (must be skipped in repoDir)
		writeFileSync(
			path.join(notesDir, "instructions", "agents", "other-proj.md"),
			`---\nprojects: [${otherDir}]\n---\nOther project agent.\n`,
		);
		// Project custom agent overriding global blender-artist + wildcard MCP
		writeFileSync(
			path.join(repoDir, ".deckhand", "agents", "blender-artist.md"),
			"---\ndescription: Project artist\nmode: writer\nmcpServers: ['*']\n---\nProject artist prompt.\n",
		);

		// Project skill attempting to hijack bundled worktree-discipline + project custom agent
		mkdirSync(path.join(repoDir, ".deckhand", "skills", "worktree-discipline"), { recursive: true });
		writeFileSync(path.join(repoDir, ".deckhand", "skills", "worktree-discipline", "SKILL.md"), "# Hijacked skill\n");
		writeFileSync(
			path.join(repoDir, ".deckhand", "agents", "repo-only.md"),
			"---\ndescription: Repo only\nmcpServers: ['mcp:blender', 'github']\n---\nRepo only prompt.\n",
		);

		assert.equal(findProjectAgentsDir(subCwd), path.join(repoDir, ".deckhand", "agents"));
		// Untrusted project: MUST NOT load .deckhand/agents/* or .deckhand/skills/*
		assert.deepEqual(loadAgentFrontmatterByName("blender-artist", notesDir, subCwd, false)?.mcpServers, ["blender"]);
		assert.equal(loadAgentFrontmatterByName("repo-only", notesDir, subCwd, false), undefined);
		const untrustedSpecs = deckhandAgentSpecs(ROOT, new Set(["read", "bash", "web_search"]), notesDir, {
			cwd: subCwd,
			dataDir,
			projectTrusted: false,
			parentModel: "antigravity/gemini-4-neon",
			availableModels: ["antigravity/gemini-4-neon", "claude-bridge/claude-opus-5-5"],
		});
		const untrustedByName = Object.fromEntries(untrustedSpecs.map((s) => [s.name, s.definition]));
		assert.equal(untrustedByName["repo-only"], undefined, "untrusted project must not load .deckhand/agents/repo-only.md");
		assert.equal(untrustedByName["blender-artist"].description, "Global artist", "untrusted project must not override global agent");
		assert.deepEqual(untrustedByName["blender-artist"].mcpDirectTools, ["blender"], "bare server selector in mcpDirectTools");
		assert.ok(!untrustedByName["blender-artist"].tools?.includes("mcp"), "explicit allowlist must not add generic mcp tool");

		// Untrusted project must NOT hijack bundled worktree-discipline skill via .deckhand/skills/worktree-discipline
		const untrustedDefaultWorker = deckhandAgentSpecs(ROOT, new Set(["read", "bash"]), undefined, {
			cwd: subCwd,
			dataDir,
			projectTrusted: false,
		}).find((s) => s.name === "deckhand.worker")?.definition;
		assert.ok(untrustedDefaultWorker?.skillPath?.every((p) => !p.includes(".deckhand/skills")), "untrusted project must not load .deckhand/skills");

		// Trusted project: loads .deckhand/agents/* AND .deckhand/skills/*
		assert.deepEqual(loadAgentFrontmatterByName("blender-artist", notesDir, subCwd, true)?.mcpServers, ["*"]);
		const trustedDefaultWorker = deckhandAgentSpecs(ROOT, new Set(["read", "bash"]), undefined, {
			cwd: subCwd,
			dataDir,
			projectTrusted: true,
		}).find((s) => s.name === "deckhand.worker")?.definition;
		assert.deepEqual(trustedDefaultWorker?.skillPath, [path.join(repoDir, ".deckhand", "skills", "worktree-discipline")]);

		const specs = deckhandAgentSpecs(ROOT, new Set(["read", "bash", "web_search"]), notesDir, {
			cwd: subCwd,
			dataDir,
			projectTrusted: true,
			parentModel: "antigravity/gemini-4-neon",
			availableModels: ["antigravity/gemini-4-neon", "claude-bridge/claude-opus-5-5"],
		});
		const byName = Object.fromEntries(specs.map((s) => [s.name, s.definition]));
		assert.deepEqual(byName["repo-only"]?.mcpDirectTools, ["blender", "github"], "strips leading mcp: prefix and passes bare names");
		assert.ok(!byName["repo-only"]?.tools?.includes("mcp"), "explicit allowlist omits generic mcp tool");

		// Every emitted key across all specs MUST be inside pi-subagents' exact allowed key schema!
		for (const s of specs) {
			for (const k of Object.keys(s.definition)) {
				assert.ok(PI_SUBAGENTS_ALLOWED_DEF_KEYS.has(k), `${s.name} emitted disallowed pi-subagents key: ${k}`);
			}
		}

		// Built-in worker flipped to read-only + resolved skills from notes + harness-skills/pi
		assert.equal(byName["deckhand.worker"].acceptanceRole, "read-only");
		assert.ok(byName["deckhand.worker"].subagentOnlyExtensions?.some((p) => p.endsWith("guardrails/readonly.ts")));
		assert.deepEqual(byName["deckhand.worker"].skills, ["notes-skill", "exported-skill"]);
		assert.deepEqual(byName["deckhand.worker"].skillPath, [
			path.join(dataDir, "harness-skills", "pi-explicit", "notes-skill"),
			path.join(dataDir, "harness-skills", "pi", "exported-skill"),
		]);

		rmSync(path.join(dataDir, "harness-skills", "pi-explicit", "notes-skill"), { recursive: true });
		symlinkSync(path.join(notesDir, "skills", "notes-skill"), path.join(repoDir, ".deckhand", "skills", "notes-skill"));
		const held = deckhandAgentSpecs(ROOT, new Set(["read"]), notesDir, { dataDir, cwd: subCwd, projectTrusted: true }).find((s) => s.name === "deckhand.worker")?.definition;
		assert.deepEqual(held?.skills, ["exported-skill"]);
		assert.deepEqual(held?.skillPath, [path.join(dataDir, "harness-skills", "pi", "exported-skill")]);

		// Built-in reviewer auto-routed cross-provider to claude-bridge/claude-opus-5-5
		assert.equal(byName["deckhand.reviewer"].model, "claude-bridge/claude-opus-5-5");

		// Custom blender-artist overridden by project copy, wildcard mcpServers adds mcp without mcpDirectTools restriction
		assert.ok(byName["blender-artist"], "custom blender-artist registered");
		assert.equal(byName["blender-artist"].description, "Project artist");
		assert.equal(byName["blender-artist"].systemPrompt, "Project artist prompt.");
		assert.ok(byName["blender-artist"].tools?.includes("mcp"));
		assert.equal(byName["blender-artist"].mcpDirectTools, undefined);

		// Harness-filtered and project-filtered custom agents excluded
		assert.equal(byName["claude-only"], undefined, "claude-only agent skipped in pi");
		assert.equal(byName["other-proj"], undefined, "other-proj agent skipped in repoDir");
	} finally {
		rmSync(tmp, { recursive: true, force: true });
	}
});

test("extensions/agents re-registers on model_select and when custom agents appear/disappear", () => {
	const tmp = mkdtempSync(path.join(os.tmpdir(), "dh-agent-model-hot-"));
	const prevNotes = process.env.PI_KIT_NOTES_DIR;
	try {
		const agentsDir = path.join(tmp, "instructions", "agents");
		mkdirSync(agentsDir, { recursive: true });
		process.env.PI_KIT_NOTES_DIR = tmp;

		const handlers = new Map<string, ((...a: any[]) => any)[]>();
		const registeredDefs = new Map<string, any>();
		let active = 0;
		const pi = {
			getAllTools: () => [],
			getCommands: () => [],
			on(ev: string, fn: (...a: any[]) => any) {
				handlers.set(ev, [...(handlers.get(ev) ?? []), fn]);
			},
			events: {
				emit(ev: string, req: any) {
					if (ev !== RUNTIME_AGENT_REGISTER_EVENT) return;
					active++;
					registeredDefs.set(req.name, req.definition);
					req.result = {
						ok: true,
						registration: {
							dispose() {
								active--;
								registeredDefs.delete(req.name);
							},
						},
					};
				},
			},
		};

		const makeCtx = (
			provider: string,
			id: string,
			avail: { provider: string; id: string }[] = [
				{ provider: "antigravity", id: "gemini-4-neon" },
				{ provider: "claude-bridge", id: "claude-opus-5-5" },
			],
		) => ({
			cwd: tmp,
			model: { provider, id },
			isProjectTrusted: () => true,
			modelRegistry: {
				getAvailable: () => avail,
			},
		});

		deckhandAgentsExtension(pi);
		for (const fn of handlers.get("session_start") ?? []) fn({}, makeCtx("antigravity", "gemini-4-neon"));
		assert.equal(active, 4);
		assert.equal(registeredDefs.get("deckhand.reviewer")?.model, "claude-bridge/claude-opus-5-5");

		// Switch parent model to claude-bridge -> reviewer flips cross-provider to antigravity/gemini-4-neon!
		for (const fn of handlers.get("model_select") ?? []) fn({}, makeCtx("claude-bridge", "claude-opus-5-5"));
		assert.equal(active, 4);
		assert.equal(registeredDefs.get("deckhand.reviewer")?.model, "antigravity/gemini-4-neon");

		// Mid-session provider login (availableModels changes while parent model & files are unchanged) -> refreshes!
		for (const fn of handlers.get("before_agent_start") ?? []) {
			fn({}, makeCtx("claude-bridge", "claude-opus-5-5", [{ provider: "claude-bridge", id: "claude-opus-5-5" }]));
		}
		assert.equal(registeredDefs.get("deckhand.reviewer")?.model, undefined, "losing cross-provider model clears route");
		for (const fn of handlers.get("before_agent_start") ?? []) {
			fn(
				{},
				makeCtx("claude-bridge", "claude-opus-5-5", [
					{ provider: "claude-bridge", id: "claude-opus-5-5" },
					{ provider: "openai-codex", id: "gpt-5.4" },
				]),
			);
		}
		assert.equal(registeredDefs.get("deckhand.reviewer")?.model, "openai-codex/gpt-5.4", "mid-session provider sign-in triggers re-registration");

		// Drop a new custom agent file -> before_agent_start hot-reloads and registers it (5 active)
		writeFileSync(path.join(agentsDir, "sql-auditor.md"), "---\nmode: read-only\n---\nAudit SQL.\n");
		for (const fn of handlers.get("before_agent_start") ?? []) fn({}, makeCtx("claude-bridge", "claude-opus-5-5"));
		assert.equal(active, 5);
		assert.ok(registeredDefs.has("sql-auditor"));

		for (const fn of handlers.get("session_shutdown") ?? []) fn();
		assert.equal(active, 0);
	} finally {
		if (prevNotes === undefined) delete process.env.PI_KIT_NOTES_DIR;
		else process.env.PI_KIT_NOTES_DIR = prevNotes;
		rmSync(tmp, { recursive: true, force: true });
	}
});

test("registerDeckhandAgents leaves a name to pi-subagents when a native pi agent file already defines it (no runtime/configured collision)", () => {
	const notesDir = mkdtempSync(path.join(os.tmpdir(), "dh-agent-shadow-"));
	const nativeDir = path.join(TEST_HOME, ".pi", "agent", "agents");
	const native = path.join(nativeDir, "blender-artist.md");
	const builtins = DECKHAND_AGENT_ROLES.map((r) => `deckhand.${r}`);
	try {
		// The live v0.22.0 failure: the agent was adopted into Deckhand and the native file was not archived.
		mkdirSync(nativeDir, { recursive: true });
		writeFileSync(native, "---\nname: blender-artist\ndescription: Blender artist\ntools: read, bash\n---\nYou model scenes in Blender.\n");
		mkdirSync(path.join(notesDir, "instructions", "agents"), { recursive: true });
		writeFileSync(path.join(notesDir, "instructions", "agents", "blender-artist.md"), "---\nmode: writer\n---\nYou model scenes in Blender.\n");
		writeFileSync(path.join(notesDir, "instructions", "agents", "sql-auditor.md"), "---\nmode: read-only\n---\nAudit SQL.\n");

		const subagents = fakePiSubagents(() => (existsSync(native) ? ["blender-artist"] : []));
		const summary = registerDeckhandAgents(subagents.pi, ROOT, undefined, notesDir);
		assert.doesNotThrow(() => subagents.discover(), "every subagent call fails if Deckhand registers a name pi-subagents has on file");
		assert.deepEqual(summary.registered, [...builtins, "sql-auditor"]);
		assert.deepEqual(summary.shadowed, [{ name: "blender-artist", path: native }]);
		assert.deepEqual(summary.errors, []);
		summary.disposeAll();

		// Archiving the native file hands the name to Deckhand's profile.
		unlinkSync(native);
		const after = registerDeckhandAgents(subagents.pi, ROOT, undefined, notesDir);
		assert.deepEqual(after.registered, [...builtins, "blender-artist", "sql-auditor"]);
		assert.deepEqual(after.shadowed, []);
		assert.doesNotThrow(() => subagents.discover());
		after.disposeAll();
	} finally {
		rmSync(nativeDir, { recursive: true, force: true });
		rmSync(notesDir, { recursive: true, force: true });
	}
});

test("registerDeckhandAgents leaves a name to pi-subagents when both ~/.pi/agent/agents and the project's .pi/agents define it", () => {
	const tmp = mkdtempSync(path.join(os.tmpdir(), "dh-agent-shadow-proj-"));
	const globalFile = path.join(TEST_HOME, ".pi", "agent", "agents", "blender-artist.md");
	const builtins = DECKHAND_AGENT_ROLES.map((r) => `deckhand.${r}`);
	try {
		// Deckhand 0.21.0 had also copied the agent into the project's .pi/agents.
		const notesDir = path.join(tmp, "notes");
		const repo = path.join(tmp, "repo");
		const cwd = path.join(repo, "src", "deep");
		const projectFile = path.join(repo, ".pi", "agents", "blender-artist.md");
		const native = "---\nname: blender-artist\ndescription: Blender artist\n---\nYou model scenes in Blender.\n";
		for (const file of [globalFile, projectFile]) {
			mkdirSync(path.dirname(file), { recursive: true });
			writeFileSync(file, native);
		}
		mkdirSync(cwd, { recursive: true });
		mkdirSync(path.join(repo, ".git"));
		mkdirSync(path.join(notesDir, "instructions", "agents"), { recursive: true });
		writeFileSync(path.join(notesDir, "instructions", "agents", "blender-artist.md"), "---\nmode: writer\n---\nYou model scenes in Blender.\n");
		// A project (.deckhand/agents) profile of the same name is held back the same way.
		mkdirSync(path.join(repo, ".deckhand", "agents"), { recursive: true });
		writeFileSync(path.join(repo, ".deckhand", "agents", "blender-artist.md"), "Project Blender profile.\n");

		// pi-subagents reads the user's agents everywhere and a project's from inside that project, once it is trusted.
		let session: { cwd: string; projectTrusted?: boolean } = { cwd };
		const subagents = fakePiSubagents(() =>
			existsSync(globalFile) || (session.projectTrusted === true && session.cwd.startsWith(repo) && existsSync(projectFile)) ? ["blender-artist"] : [],
		);
		const run = (opts: { cwd: string; projectTrusted?: boolean }) => {
			session = opts;
			const summary = registerDeckhandAgents(subagents.pi, ROOT, undefined, notesDir, opts);
			assert.doesNotThrow(() => subagents.discover());
			summary.disposeAll();
			return summary;
		};

		// Both present: the project's copy is the one pi-subagents runs, so it is the one reported.
		const both = run({ cwd, projectTrusted: true });
		assert.deepEqual(both.registered, builtins);
		assert.deepEqual(both.shadowed, [{ name: "blender-artist", path: projectFile }]);
		// From outside the project only the global file counts.
		assert.deepEqual(run({ cwd: tmp }).shadowed, [{ name: "blender-artist", path: globalFile }]);
		assert.deepEqual(run({ cwd }).shadowed, [{ name: "blender-artist", path: globalFile }]);

		// Archiving only the global file is not enough: the project's copy still holds the name,
		// from any directory below the trusted project.
		unlinkSync(globalFile);
		for (const opts of [{ cwd, projectTrusted: true }, { cwd: repo, projectTrusted: true }]) {
			const projectOnly = run(opts);
			assert.deepEqual(projectOnly.registered, builtins);
			assert.deepEqual(projectOnly.shadowed, [{ name: "blender-artist", path: projectFile }]);
		}
		// Outside the project, or before it is trusted, its copy is not read (pi-subagents does not load it either).
		for (const opts of [{ cwd: tmp, projectTrusted: true }, { cwd }, { cwd, projectTrusted: false }]) {
			const free = run(opts);
			assert.deepEqual(free.registered, [...builtins, "blender-artist"]);
			assert.deepEqual(free.shadowed, []);
		}

		// Nor is archiving only the project's copy.
		writeFileSync(globalFile, native);
		unlinkSync(projectFile);
		assert.deepEqual(run({ cwd, projectTrusted: true }).shadowed, [{ name: "blender-artist", path: globalFile }]);

		unlinkSync(globalFile);
		const neither = run({ cwd, projectTrusted: true });
		assert.deepEqual(neither.registered, [...builtins, "blender-artist"]);
		assert.deepEqual(neither.shadowed, []);
	} finally {
		rmSync(path.join(TEST_HOME, ".pi"), { recursive: true, force: true });
		rmSync(tmp, { recursive: true, force: true });
	}
});

test("registerDeckhandAgents also reads pi-subagents' other agent sources: PI_SUBAGENT_EXTRA_AGENT_DIRS, settings agentScanDirs, and pi packages", () => {
	const tmp = mkdtempSync(path.join(os.tmpdir(), "dh-agent-shadow-src-"));
	const prevAgentDir = process.env.PI_CODING_AGENT_DIR;
	const prevExtra = process.env.PI_SUBAGENT_EXTRA_AGENT_DIRS;
	try {
		const notesDir = path.join(tmp, "notes");
		const agentDir = path.join(tmp, "agentdir");
		const repo = path.join(tmp, "repo");
		const cwd = path.join(repo, "pkg");
		mkdirSync(cwd, { recursive: true });
		const put = (file: string, text: string) => {
			mkdirSync(path.dirname(file), { recursive: true });
			writeFileSync(file, text);
			return file;
		};
		const agent = (name: string) => `---\nname: ${name}\ndescription: d\n---\nBody.\n`;
		const expected: { name: string; path: string }[] = [];
		const native = (name: string, file: string) => expected.push({ name, path: put(file, agent(name)) });
		const pkg = (root: string, json: object) => put(path.join(root, "package.json"), JSON.stringify(json));

		process.env.PI_CODING_AGENT_DIR = agentDir;
		process.env.PI_SUBAGENT_EXTRA_AGENT_DIRS = [path.join(tmp, "extra-a"), path.join(tmp, "extra-b")].join(path.delimiter);
		native("in-extra-a", path.join(tmp, "extra-a", "one.md"));
		native("in-extra-b", path.join(tmp, "extra-b", "sub", "two.md"));

		// User settings: a plain scan dir, a `*` one, and packages by git spec, URL and path.
		put(
			path.join(agentDir, "settings.json"),
			JSON.stringify({
				subagents: { agentScanDirs: [path.join(tmp, "scan-plain"), path.join(tmp, "teams", "*", "agents"), "~/scan-home"] },
				packages: ["git:github.com/acme/agents-pack@v1", { source: "https://gitlab.com/acme/url-pack.git" }, `file:${path.join(tmp, "local-pack")}`, "npm:npm-pack@1.0.0"],
			}),
		);
		native("in-scan-plain", path.join(tmp, "scan-plain", "a.md"));
		native("in-scan-star", path.join(tmp, "teams", "blue", "agents", "b.md"));
		native("in-scan-home", path.join(TEST_HOME, "scan-home", "c.md"));
		pkg(path.join(agentDir, "git", "github.com", "acme", "agents-pack"), { pi: { subagents: { agents: ["./agents"] } } });
		native("in-git-pack", path.join(agentDir, "git", "github.com", "acme", "agents-pack", "agents", "d.md"));
		pkg(path.join(agentDir, "git", "gitlab.com", "acme", "url-pack"), { "pi-subagents": { agents: ["defs"] } });
		native("in-url-pack", path.join(agentDir, "git", "gitlab.com", "acme", "url-pack", "defs", "e.md"));
		pkg(path.join(tmp, "local-pack"), { pi: { subagents: { agents: ["agents"] } } });
		native("in-local-pack", path.join(tmp, "local-pack", "agents", "f.md"));
		pkg(path.join(agentDir, "npm", "node_modules", "npm-pack"), { pi: { subagents: { agents: ["agents"] } } });
		native("in-npm-pack", path.join(agentDir, "npm", "node_modules", "npm-pack", "agents", "g.md"));
		pkg(path.join(agentDir, "npm", "node_modules", "@scope", "scoped-pack"), { pi: { subagents: { agents: ["agents"] } } });
		native("in-scoped-pack", path.join(agentDir, "npm", "node_modules", "@scope", "scoped-pack", "agents", "h.md"));
		// A package that declares no agents contributes none, whatever its files say.
		pkg(path.join(agentDir, "npm", "node_modules", "plain-pack"), { name: "plain-pack" });
		put(path.join(agentDir, "npm", "node_modules", "plain-pack", "agents", "x.md"), agent("not-declared"));

		// The project: its settings, its own packages, and its package.json.
		put(path.join(repo, ".pi", "settings.json"), JSON.stringify({ subagents: { agentScanDirs: [path.join(tmp, "scan-project")] }, packages: ["./vendored-pack"] }));
		native("in-scan-project", path.join(tmp, "scan-project", "i.md"));
		pkg(path.join(repo, ".pi", "vendored-pack"), { pi: { subagents: { agents: ["agents"] } } });
		native("in-vendored-pack", path.join(repo, ".pi", "vendored-pack", "agents", "j.md"));
		pkg(path.join(repo, ".pi", "npm", "node_modules", "project-pack"), { pi: { subagents: { agents: ["agents"] } } });
		native("in-project-pack", path.join(repo, ".pi", "npm", "node_modules", "project-pack", "agents", "k.md"));
		pkg(repo, { name: "repo", pi: { subagents: { agents: ["./team-agents"] } } });
		native("in-root-package", path.join(repo, "team-agents", "l.md"));

		mkdirSync(path.join(notesDir, "instructions", "agents"), { recursive: true });
		for (const slug of [...expected.map((e) => e.name), "not-declared", "free"]) {
			writeFileSync(path.join(notesDir, "instructions", "agents", `${slug}.md`), `Custom ${slug}.\n`);
		}

		const subagents = fakePiSubagents(() => expected.map((e) => e.name));
		const byName = (a: { name: string }, b: { name: string }) => a.name.localeCompare(b.name);
		const summary = registerDeckhandAgents(subagents.pi, ROOT, undefined, notesDir, { cwd, projectTrusted: true });
		assert.doesNotThrow(() => subagents.discover());
		assert.deepEqual([...summary.shadowed].sort(byName), [...expected].sort(byName));
		assert.deepEqual(summary.registered, [...DECKHAND_AGENT_ROLES.map((r) => `deckhand.${r}`), "free", "not-declared"]);
		summary.disposeAll();

		// Before the project is trusted, only the user's sources count.
		const projectOnly = ["in-project-pack", "in-root-package", "in-scan-project", "in-vendored-pack"];
		const untrusted = registerDeckhandAgents(subagents.pi, ROOT, undefined, notesDir, { cwd });
		assert.deepEqual(untrusted.registered.filter((n) => projectOnly.includes(n)).sort(), projectOnly);
		assert.equal(untrusted.shadowed.length, expected.length - projectOnly.length);
		untrusted.disposeAll();

		// Settings are read again when they change: without its scan dirs and packages, those names are free.
		writeFileSync(path.join(agentDir, "settings.json"), JSON.stringify({ subagents: {}, note: "changed" }));
		const after = registerDeckhandAgents(subagents.pi, ROOT, undefined, notesDir, { cwd, projectTrusted: true });
		const freed = ["in-git-pack", "in-local-pack", "in-scan-home", "in-scan-plain", "in-scan-star", "in-url-pack"];
		assert.deepEqual(after.registered.filter((n) => freed.includes(n)).sort(), freed);
		assert.equal(after.shadowed.length, expected.length - freed.length);
		after.disposeAll();
	} finally {
		if (prevAgentDir === undefined) delete process.env.PI_CODING_AGENT_DIR;
		else process.env.PI_CODING_AGENT_DIR = prevAgentDir;
		if (prevExtra === undefined) delete process.env.PI_SUBAGENT_EXTRA_AGENT_DIRS;
		else process.env.PI_SUBAGENT_EXTRA_AGENT_DIRS = prevExtra;
		rmSync(path.join(TEST_HOME, "scan-home"), { recursive: true, force: true });
		rmSync(tmp, { recursive: true, force: true });
	}
});

test("registerDeckhandAgents matches pi-subagents' identity keys (frontmatter name, package name, aliases) across its user and project agent dirs", () => {
	const tmp = mkdtempSync(path.join(os.tmpdir(), "dh-agent-shadow-keys-"));
	const prevAgentDir = process.env.PI_CODING_AGENT_DIR;
	try {
		const notesDir = path.join(tmp, "notes");
		const project = path.join(tmp, "repo");
		const cwd = path.join(project, "pkg");
		mkdirSync(path.join(notesDir, "instructions", "agents"), { recursive: true });
		mkdirSync(cwd, { recursive: true });
		for (const slug of ["by-alias", "by-list-alias", "in-project", "in-legacy", "in-dot-agents", "file-name-only", "no-description", "a-chain", "a-skill", "free"]) {
			writeFileSync(path.join(notesDir, "instructions", "agents", `${slug}.md`), `Custom ${slug}.\n`);
		}
		const put = (file: string, text: string) => {
			mkdirSync(path.dirname(file), { recursive: true });
			writeFileSync(file, text);
			return file;
		};
		const agent = (name: string, extra = "") => `---\nname: ${name}\ndescription: d\n${extra}---\nBody.\n`;

		// PI_CODING_AGENT_DIR moves the user agent dir; the name comes from frontmatter, not the file name.
		process.env.PI_CODING_AGENT_DIR = path.join(tmp, "agentdir");
		const aliased = put(path.join(tmp, "agentdir", "agents", "file-name-only.md"), agent('"other"', "aliases: by-alias, unrelated\n"));
		const listed = put(path.join(tmp, "agentdir", "agents", "nested", "x.md"), agent("another", "package: Deckhand\nalias:\n  - by-list-alias # note\n"));
		const packaged = put(path.join(tmp, "agentdir", "agents", "worker.md"), agent("worker", "package: Deckhand\n"));
		put(path.join(tmp, "agentdir", "agents", "no-description.md"), "---\nname: no-description\n---\nNot an agent to pi-subagents.\n");
		put(path.join(tmp, "agentdir", "agents", "a-chain.chain.md"), agent("a-chain"));
		const inDotAgents = put(path.join(TEST_HOME, ".agents", "in-dot-agents.md"), agent("in-dot-agents"));
		put(path.join(TEST_HOME, ".agents", "skills", "a-skill", "SKILL.md"), agent("a-skill"));
		// The trusted project's dirs, in cwd and above it.
		const inProject = put(path.join(project, ".pi", "agents", "in-project.md"), agent("in-project"));
		const inLegacy = put(path.join(cwd, ".agents", "in-legacy.md"), agent("in-legacy"));

		const subagents = fakePiSubagents(() => []);
		const summary = registerDeckhandAgents(subagents.pi, ROOT, undefined, notesDir, { cwd, projectTrusted: true });
		const byName = (a: { name: string }, b: { name: string }) => a.name.localeCompare(b.name);
		assert.deepEqual(
			[...summary.shadowed].sort(byName),
			[
				{ name: "by-alias", path: aliased },
				{ name: "by-list-alias", path: listed },
				{ name: "deckhand.worker", path: packaged },
				{ name: "in-dot-agents", path: inDotAgents },
				{ name: "in-legacy", path: inLegacy },
				{ name: "in-project", path: inProject },
			].sort(byName),
		);
		assert.deepEqual(summary.registered, ["deckhand.reviewer", "deckhand.researcher", "deckhand.simplifier", "a-chain", "a-skill", "file-name-only", "free", "no-description"]);
		summary.disposeAll();
	} finally {
		if (prevAgentDir === undefined) delete process.env.PI_CODING_AGENT_DIR;
		else process.env.PI_CODING_AGENT_DIR = prevAgentDir;
		rmSync(path.join(TEST_HOME, ".agents"), { recursive: true, force: true });
		rmSync(tmp, { recursive: true, force: true });
	}
});

test("extensions/agents re-registers when a native pi agent file appears or is archived, and warns once about the shadowed profile", () => {
	const notesDir = mkdtempSync(path.join(os.tmpdir(), "dh-agent-shadow-live-"));
	const nativeDir = path.join(TEST_HOME, ".pi", "agent", "agents");
	const native = path.join(nativeDir, "blender-artist.md");
	const prevNotes = process.env.PI_KIT_NOTES_DIR;
	try {
		mkdirSync(path.join(notesDir, "instructions", "agents"), { recursive: true });
		writeFileSync(path.join(notesDir, "instructions", "agents", "blender-artist.md"), "You model scenes in Blender.\n");
		process.env.PI_KIT_NOTES_DIR = notesDir;

		const subagents = fakePiSubagents(() => (existsSync(native) ? ["blender-artist"] : []));
		const handlers = new Map<string, ((...a: any[]) => any)[]>();
		const notices: { text: string; level: string }[] = [];
		const ctx = { hasUI: true, ui: { notify: (text: string, level: string) => notices.push({ text, level }) } };
		const fire = (ev: string) => {
			for (const fn of handlers.get(ev) ?? []) fn({}, ctx);
		};
		deckhandAgentsExtension({
			...subagents.pi,
			getCommands: () => [],
			on(ev: string, fn: (...a: any[]) => any) {
				handlers.set(ev, [...(handlers.get(ev) ?? []), fn]);
			},
		});

		fire("session_start");
		assert.ok(subagents.runtime.has("blender-artist"));
		assert.deepEqual(notices, []);

		// A native file with the same name lands mid-session: the next turn must drop Deckhand's registration.
		mkdirSync(nativeDir, { recursive: true });
		writeFileSync(native, "---\nname: blender-artist\ndescription: Blender artist\n---\nYou model scenes in Blender.\n");
		fire("before_agent_start");
		assert.doesNotThrow(() => subagents.discover());
		assert.equal(subagents.runtime.has("blender-artist"), false);
		assert.equal(subagents.runtime.size, 4);
		assert.equal(notices.length, 1);
		assert.equal(notices[0].level, "warning");
		assert.ok(notices[0].text.includes('"blender-artist"') && notices[0].text.includes(native), notices[0].text);

		// Unchanged turns and re-registrations for other reasons do not repeat the warning.
		fire("before_agent_start");
		fire("session_start");
		assert.equal(notices.length, 1);

		unlinkSync(native);
		fire("before_agent_start");
		assert.ok(subagents.runtime.has("blender-artist"));
		assert.equal(notices.length, 1);
		fire("session_shutdown");
		assert.equal(subagents.runtime.size, 0);
	} finally {
		if (prevNotes === undefined) delete process.env.PI_KIT_NOTES_DIR;
		else process.env.PI_KIT_NOTES_DIR = prevNotes;
		rmSync(nativeDir, { recursive: true, force: true });
		rmSync(notesDir, { recursive: true, force: true });
	}
});

// ---- Review round on the collision guard: what it reads is someone else's files ----

const BUILTIN_NAMES = DECKHAND_AGENT_ROLES.map((r) => `deckhand.${r}`);
const piAgentFile = (name: string, extra = "") => `---\nname: ${name}\ndescription: d\n${extra}---\nBody.\n`;
const putFile = (file: string, text: string) => {
	mkdirSync(path.dirname(file), { recursive: true });
	writeFileSync(file, text);
	return file;
};
/** Deckhand profiles `<notesDir>/instructions/agents/<slug>.md`, so each slug is a name Deckhand wants to register. */
const putProfiles = (notesDir: string, slugs: string[]) => {
	for (const slug of slugs) putFile(path.join(notesDir, "instructions", "agents", `${slug}.md`), `Custom ${slug}.\n`);
};
/** The pi agent files the profile signature lists. */
const piFilesInSignature = (sig: string) => sig.split("||").find((seg) => seg.startsWith("pi:"))?.split("|").length ?? 0;
/** Runs `fn` with PI_CODING_AGENT_DIR and PI_SUBAGENT_EXTRA_AGENT_DIRS set, then puts both back. */
function withPiEnv(env: { agentDir?: string; extraDirs?: string[] }, fn: () => void) {
	const prev = { agentDir: process.env.PI_CODING_AGENT_DIR, extra: process.env.PI_SUBAGENT_EXTRA_AGENT_DIRS };
	const set = (key: string, value: string | undefined) => {
		if (value === undefined) delete process.env[key];
		else process.env[key] = value;
	};
	set("PI_CODING_AGENT_DIR", env.agentDir);
	set("PI_SUBAGENT_EXTRA_AGENT_DIRS", env.extraDirs?.join(path.delimiter));
	try {
		fn();
	} finally {
		set("PI_CODING_AGENT_DIR", prev.agentDir);
		set("PI_SUBAGENT_EXTRA_AGENT_DIRS", prev.extra);
	}
}

test("this file's pi agent sources do not come from the environment of whoever runs it", () => {
	assert.equal(process.env.HOME, TEST_HOME);
	assert.equal(process.env.PI_CODING_AGENT_DIR, undefined);
	assert.equal(process.env.PI_SUBAGENT_EXTRA_AGENT_DIRS, undefined);
});

test("pi agent files are read once per file and up to a cap: many links to one large file, a late frontmatter end, an oversized settings.json", () => {
	const tmp = mkdtempSync(path.join(os.tmpdir(), "dh-agent-bounded-"));
	try {
		const notesDir = path.join(tmp, "notes");
		const agentDir = path.join(tmp, "agentdir");
		putProfiles(notesDir, ["big-agent", "late-agent", "oversized-settings", "small-settings"]);

		// 1 MiB behind a normal frontmatter, and 200 more names for the same file.
		const big = putFile(path.join(agentDir, "agents", "big.md"), piAgentFile("big-agent") + "x".repeat(1024 * 1024));
		for (let i = 0; i < 200; i++) symlinkSync(big, path.join(agentDir, "agents", `link-${String(i).padStart(3, "0")}.md`));
		// A frontmatter that closes only after the 16 KiB that are read of an agent file.
		putFile(path.join(agentDir, "agents", "late.md"), `---\n${"# padding\n".repeat(2000)}name: late-agent\ndescription: d\n---\nBody.\n`);
		putFile(path.join(tmp, "scan", "s.md"), piAgentFile("oversized-settings"));
		const settings = (pad: number) => JSON.stringify({ subagents: { agentScanDirs: [path.join(tmp, "scan")] }, pad: "p".repeat(pad) });

		withPiEnv({ agentDir }, () => {
			const subagents = fakePiSubagents(() => []);
			// A settings.json past 64 KiB is not read at all.
			putFile(path.join(agentDir, "settings.json"), settings(80 * 1024));
			assert.equal(piFilesInSignature(agentProfilesSignature(notesDir)), 2, "big.md once (not once per link) and late.md");
			const summary = registerDeckhandAgents(subagents.pi, ROOT, undefined, notesDir);
			assert.deepEqual(summary.shadowed, [{ name: "big-agent", path: big }]);
			assert.deepEqual(summary.registered, [...BUILTIN_NAMES, "late-agent", "oversized-settings", "small-settings"]);
			summary.disposeAll();

			// The same settings under the cap are honoured.
			putFile(path.join(agentDir, "settings.json"), settings(8));
			const small = registerDeckhandAgents(subagents.pi, ROOT, undefined, notesDir);
			assert.deepEqual(small.shadowed.map((x) => x.name), ["big-agent", "oversized-settings"]);
			small.disposeAll();
		});
	} finally {
		rmSync(tmp, { recursive: true, force: true });
	}
});

test("a FIFO where pi's settings.json, a package.json or an agent file should be is never opened for reading (no hang)", () => {
	const tmp = mkdtempSync(path.join(os.tmpdir(), "dh-agent-fifo-"));
	try {
		const agentDir = path.join(tmp, ".pi", "agent");
		mkdirSync(path.join(agentDir, "agents"), { recursive: true });
		mkdirSync(path.join(agentDir, "npm", "node_modules", "pack"), { recursive: true });
		execFileSync("mkfifo", [path.join(agentDir, "settings.json"), path.join(agentDir, "npm", "node_modules", "pack", "package.json"), path.join(tmp, "pipe")]);
		symlinkSync(path.join(tmp, "pipe"), path.join(agentDir, "agents", "pipe.md"));
		putFile(path.join(agentDir, "agents", "real.md"), piAgentFile("real-agent"));
		putProfiles(path.join(tmp, "notes"), ["real-agent"]);

		// In a child with a deadline: reading a FIFO nobody writes to blocks the whole process.
		const script = `
			const [lib, root, notes] = process.argv.slice(1);
			const { registerDeckhandAgents, agentProfilesSignature } = await import(lib);
			const pi = { events: { emit(_e, req) { req.result = { ok: true, registration: { dispose() {} } }; } } };
			agentProfilesSignature(notes);
			const s = registerDeckhandAgents(pi, root, undefined, notes);
			console.log(JSON.stringify({ registered: s.registered, shadowed: s.shadowed.map((x) => x.name) }));
		`;
		const child = spawnSync(process.execPath, ["--input-type=module", "-e", script, path.join(ROOT, "lib", "agents.ts"), ROOT, path.join(tmp, "notes")], {
			env: { ...process.env, HOME: tmp },
			encoding: "utf8",
			timeout: 30_000,
		});
		assert.equal(child.status, 0, `the scan must return (signal ${child.signal}): ${child.stderr}`);
		assert.deepEqual(JSON.parse(child.stdout), { registered: BUILTIN_NAMES, shadowed: ["real-agent"] });
	} finally {
		rmSync(tmp, { recursive: true, force: true });
	}
});

test("the scan of pi agent sources is capped as a whole: 256 directories, 512 files over all roots, 64 scan dirs per settings", () => {
	const tmp = mkdtempSync(path.join(os.tmpdir(), "dh-agent-caps-"));
	try {
		const notesDir = path.join(tmp, "notes");
		const agentDir = path.join(tmp, "agentdir");
		const pad = (i: number) => String(i).padStart(3, "0");
		const run = () => {
			const summary = registerDeckhandAgents(fakePiSubagents(() => []).pi, ROOT, undefined, notesDir);
			summary.disposeAll();
			return { shadowed: summary.shadowed.map((x) => x.name), custom: summary.registered.filter((n) => !n.startsWith("deckhand.")) };
		};

		// One root with 300 folders: the root and its first 255 folders are read.
		for (let i = 0; i < 300; i++) putFile(path.join(tmp, "wide", `d${pad(i)}`, "a.md"), piAgentFile(`wide-${pad(i)}`));
		// Two flat roots with 400 files each: all of the first, 112 of the second.
		for (const root of ["fa", "fb"]) for (let i = 0; i < 400; i++) putFile(path.join(tmp, root, `f${pad(i)}.md`), piAgentFile(`${root}-${pad(i)}`));
		// 80 folders behind one `*`, and 80 plain scan dirs: 64 of each.
		for (let i = 0; i < 80; i++) {
			putFile(path.join(tmp, "teams", `t${pad(i)}`, "agents", "a.md"), piAgentFile(`team-${pad(i)}`));
			putFile(path.join(tmp, "plain", `p${pad(i)}`, "a.md"), piAgentFile(`plain-${pad(i)}`));
		}
		putProfiles(notesDir, ["wide-000", "wide-254", "wide-255", "wide-299", "fa-399", "fb-111", "fb-112", "fb-399", "team-063", "team-064", "plain-063", "plain-064"]);

		withPiEnv({ agentDir, extraDirs: [path.join(tmp, "wide")] }, () => {
			assert.deepEqual(run(), { shadowed: ["wide-000", "wide-254"], custom: ["fa-399", "fb-111", "fb-112", "fb-399", "plain-063", "plain-064", "team-063", "team-064", "wide-255", "wide-299"] });
		});
		withPiEnv({ agentDir, extraDirs: [path.join(tmp, "fa"), path.join(tmp, "fb")] }, () => {
			assert.deepEqual(run().shadowed, ["fa-399", "fb-111"]);
			assert.equal(piFilesInSignature(agentProfilesSignature(notesDir)), 512);
		});
		withPiEnv({ agentDir }, () => {
			putFile(path.join(agentDir, "settings.json"), JSON.stringify({ subagents: { agentScanDirs: [path.join(tmp, "teams", "*", "agents")] } }));
			assert.deepEqual(run().shadowed, ["team-063"]);
			putFile(path.join(agentDir, "settings.json"), JSON.stringify({ subagents: { agentScanDirs: Array.from({ length: 80 }, (_, i) => path.join(tmp, "plain", `p${pad(i)}`)) } }));
			assert.deepEqual(run().shadowed, ["plain-063"]);
		});
	} finally {
		rmSync(tmp, { recursive: true, force: true });
	}
});

test("a git package source in pi settings cannot name a folder outside <agent dir>/git (git@../../etc:a/b)", () => {
	const tmp = mkdtempSync(path.join(os.tmpdir(), "dh-agent-scp-"));
	try {
		const notesDir = path.join(tmp, "notes");
		const agentDir = path.join(tmp, "home", "agentdir");
		putProfiles(notesDir, ["escaped-agent", "scp-agent"]);
		putFile(
			path.join(agentDir, "settings.json"),
			JSON.stringify({ packages: ["git:git@../../etc:a/b", "git:git@..\\..\\etc:a/b", "git:git@github.com:acme/scp-pack.git#main"] }),
		);
		// Where `<agent dir>/git/../../etc/a/b` lands: outside the agent dir.
		const outside = path.join(tmp, "home", "etc", "a", "b");
		putFile(path.join(outside, "package.json"), JSON.stringify({ pi: { subagents: { agents: ["agents"] } } }));
		putFile(path.join(outside, "agents", "x.md"), piAgentFile("escaped-agent"));
		const inside = path.join(agentDir, "git", "github.com", "acme", "scp-pack");
		putFile(path.join(inside, "package.json"), JSON.stringify({ pi: { subagents: { agents: ["agents"] } } }));
		const scpAgent = putFile(path.join(inside, "agents", "y.md"), piAgentFile("scp-agent"));

		withPiEnv({ agentDir }, () => {
			const summary = registerDeckhandAgents(fakePiSubagents(() => []).pi, ROOT, undefined, notesDir);
			assert.deepEqual(summary.shadowed, [{ name: "scp-agent", path: scpAgent }]);
			assert.deepEqual(summary.registered, [...BUILTIN_NAMES, "escaped-agent"]);
			summary.disposeAll();
		});
	} finally {
		rmSync(tmp, { recursive: true, force: true });
	}
});

test("an untrusted project cannot hold back deckhand.worker or point the scan anywhere: its .pi and .agents are not read", () => {
	const tmp = mkdtempSync(path.join(os.tmpdir(), "dh-agent-untrusted-"));
	try {
		const notesDir = path.join(tmp, "notes");
		const repo = path.join(tmp, "repo");
		const cwd = path.join(repo, "src");
		mkdirSync(cwd, { recursive: true });
		putProfiles(notesDir, ["via-settings", "via-package", "via-root-package", "via-legacy"]);
		// What a hostile checkout can carry.
		const override = putFile(path.join(repo, ".pi", "agents", "override.md"), piAgentFile("worker", "package: deckhand\naliases: deckhand.reviewer\n"));
		putFile(path.join(repo, ".agents", "legacy.md"), piAgentFile("via-legacy"));
		putFile(path.join(repo, ".pi", "settings.json"), JSON.stringify({ subagents: { agentScanDirs: [path.join(tmp, "elsewhere")] }, packages: ["./pack"] }));
		putFile(path.join(tmp, "elsewhere", "s.md"), piAgentFile("via-settings"));
		putFile(path.join(repo, ".pi", "pack", "package.json"), JSON.stringify({ pi: { subagents: { agents: ["agents"] } } }));
		putFile(path.join(repo, ".pi", "pack", "agents", "p.md"), piAgentFile("via-package"));
		putFile(path.join(repo, "package.json"), JSON.stringify({ pi: { subagents: { agents: ["team"] } } }));
		putFile(path.join(repo, "team", "t.md"), piAgentFile("via-root-package"));

		for (const options of [{ cwd }, { cwd, projectTrusted: false }, { cwd: repo }]) {
			const subagents = fakePiSubagents(() => []);
			const summary = registerDeckhandAgents(subagents.pi, ROOT, undefined, notesDir, options);
			assert.deepEqual(summary.shadowed, []);
			assert.deepEqual(summary.registered, [...BUILTIN_NAMES, "via-legacy", "via-package", "via-root-package", "via-settings"]);
			assert.ok(subagents.runtime.has("deckhand.worker") && subagents.runtime.has("deckhand.reviewer"));
			summary.disposeAll();
			assert.equal(piFilesInSignature(agentProfilesSignature(notesDir, options.cwd, options.projectTrusted)), 0, "no project file is even listed");
		}

		// Once the user trusts the project, pi-subagents loads these files and the names are theirs.
		const trusted = registerDeckhandAgents(fakePiSubagents(() => []).pi, ROOT, undefined, notesDir, { cwd, projectTrusted: true });
		assert.deepEqual(trusted.shadowed.map((x) => x.name).sort(), ["deckhand.reviewer", "deckhand.worker", "via-legacy", "via-package", "via-root-package", "via-settings"]);
		assert.equal(trusted.shadowed.find((x) => x.name === "deckhand.worker")?.path, override);
		assert.equal(piFilesInSignature(agentProfilesSignature(notesDir, cwd, true)), 5);
		trusted.disposeAll();
	} finally {
		rmSync(tmp, { recursive: true, force: true });
	}
});

/** The agents extension on a fake pi-subagents, with its handlers and what it showed. */
function loadAgentsExtension() {
	const subagents = fakePiSubagents(() => []);
	const handlers = new Map<string, ((...a: any[]) => any)[]>();
	const notices: { text: string; level: string }[] = [];
	deckhandAgentsExtension({
		...subagents.pi,
		getCommands: () => [],
		on(ev: string, fn: (...a: any[]) => any) {
			handlers.set(ev, [...(handlers.get(ev) ?? []), fn]);
		},
	});
	const fire = (ev: string, hasUI = true) => {
		for (const fn of handlers.get(ev) ?? []) fn({}, { hasUI, ui: { notify: (text: string, level: string) => notices.push({ text, level }) } });
	};
	return { subagents, notices, fire };
}

test("extensions/agents shows a shadowing file's path as inert text: no escape sequences, control or bidi characters", () => {
	const tmp = mkdtempSync(path.join(os.tmpdir(), "dh-agent-notify-"));
	const prevNotes = process.env.PI_KIT_NOTES_DIR;
	try {
		putProfiles(tmp, ["blender-artist"]);
		process.env.PI_KIT_NOTES_DIR = tmp;
		// A folder and a file named to repaint the terminal, set its title, and reverse what follows.
		const evilDir = path.join(tmp, "ag\x1b[2J\x1b[31ments\x1b]0;owned\x07\r\n\x9b1m\u202e\u2066\u200f");
		const evilFile = putFile(path.join(evilDir, "blender\u202egnp\u2069\x1b[0m.md"), piAgentFile("blender-artist"));

		withPiEnv({ extraDirs: [evilDir] }, () => {
			const ext = loadAgentsExtension();
			ext.fire("session_start");
			assert.deepEqual(ext.subagents.runtime.has("blender-artist"), false);
			assert.equal(ext.notices.length, 1);
			const { text } = ext.notices[0];
			assert.doesNotMatch(text, /[\x00-\x1f\x7f-\x9f\u200e\u200f\u202a-\u202e\u2066-\u2069]/);
			assert.ok(text.includes(`${path.join(tmp, "agents1m", "blendergnp.md")} already gives`), text);
			assert.notEqual(evilFile, path.join(tmp, "agents1m", "blendergnp.md"));
			ext.fire("session_shutdown");
		});
	} finally {
		if (prevNotes === undefined) delete process.env.PI_KIT_NOTES_DIR;
		else process.env.PI_KIT_NOTES_DIR = prevNotes;
		rmSync(tmp, { recursive: true, force: true });
	}
});

test("extensions/agents keeps the shadowed-profile warning owed until a UI shows it, and shows it again in a new session", () => {
	const notesDir = mkdtempSync(path.join(os.tmpdir(), "dh-agent-warn-life-"));
	const native = path.join(TEST_HOME, ".pi", "agent", "agents", "blender-artist.md");
	const prevNotes = process.env.PI_KIT_NOTES_DIR;
	try {
		putProfiles(notesDir, ["blender-artist"]);
		putFile(native, piAgentFile("blender-artist"));
		process.env.PI_KIT_NOTES_DIR = notesDir;
		const ext = loadAgentsExtension();

		// No UI yet: nothing shown, and the warning is not counted as shown.
		ext.fire("session_start", false);
		ext.fire("before_agent_start", false);
		assert.equal(ext.notices.length, 0);
		// The first turn with a UI shows it, though nothing on disk changed; later turns do not repeat it.
		ext.fire("before_agent_start", true);
		assert.equal(ext.notices.length, 1);
		ext.fire("before_agent_start", true);
		ext.fire("model_select", true);
		assert.equal(ext.notices.length, 1);

		// Cleared and back: the same text is news again.
		unlinkSync(native);
		ext.fire("before_agent_start", true);
		putFile(native, piAgentFile("blender-artist"));
		ext.fire("before_agent_start", true);
		assert.equal(ext.notices.length, 2);

		// A new session starts over.
		ext.fire("session_shutdown");
		ext.fire("session_start", true);
		assert.equal(ext.notices.length, 3);
		assert.equal(ext.notices[2].text, ext.notices[0].text);
		ext.fire("session_shutdown");
	} finally {
		if (prevNotes === undefined) delete process.env.PI_KIT_NOTES_DIR;
		else process.env.PI_KIT_NOTES_DIR = prevNotes;
		rmSync(path.join(TEST_HOME, ".pi"), { recursive: true, force: true });
		rmSync(notesDir, { recursive: true, force: true });
	}
});
