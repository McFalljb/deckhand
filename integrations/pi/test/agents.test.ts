// Deckhand's bundled subagents (`agents`), read-only guardrails (`guardrails/readonly.ts`),
// GPT `model-rules` extension, and Antigravity bridge subagent hint.
// node --test test/agents.test.ts (Node 22.18+ strips types; never runs pi).
import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { CAPS_CLAIM, GUARDRAILS_CAP } from "../lib/claims.ts";
import {
	agentProfilesSignature,
	composeDefaultSystemPrompt,
	DECKHAND_AGENT_ROLES,
	deckhandAgentSpecs,
	defaultAgentBody,
	discoverDeckhandResources,
	hasCustomizedAgentProfile,
	isCustomizedDeckhandChildPrompt,
	loadUserAgentProfiles,
	registerDeckhandAgents,
	RESEARCHER_WEB_TOOLS,
	RUNTIME_AGENT_REGISTER_EVENT,
	stripYamlFrontmatter,
	SUBAGENT_PROFILE_MAX_BYTES,
} from "../lib/agents.ts";
import { extractPiSystemPrompt } from "../lib/agy-mcp.ts";
import { addGptRules, isGpt } from "../lib/model-rules.ts";
import deckhandAgentsExtension from "../extensions/agents/index.ts";
import readonlyGuardrails from "../extensions/guardrails/readonly.ts";
import modelRulesExtension from "../extensions/model-rules/index.ts";

const HERE = path.dirname(new URL(import.meta.url).pathname);
const ROOT = path.resolve(HERE, "..");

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

	for (const ro of ["deckhand.reviewer", "deckhand.researcher", "deckhand.simplifier"]) {
		assert.equal(byName[ro].acceptanceRole, "read-only", `${ro} must be read-only`);
		assert.ok(!byName[ro].tools?.includes("edit"), `${ro} must not have edit`);
		assert.ok(!byName[ro].tools?.includes("write"), `${ro} must not have write`);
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

test("discoverDeckhandResources excludes deckhand-desk and skips pi-kit overlaps when pi-kit is loaded", () => {
	const alone = discoverDeckhandResources(ROOT, false);
	const skillNames = alone.skillPaths.map((p) => path.basename(p));
	const promptNames = alone.promptPaths.map((p) => path.basename(p));
	assert.deepEqual(skillNames, ["adversarial-review", "delegate", "research", "simplify", "worktree-discipline"]);
	assert.ok(!skillNames.includes("deckhand-desk"));
	assert.deepEqual(promptNames, ["delegate.md", "research.md", "review.md", "simplify.md"]);

	const withKit = discoverDeckhandResources(ROOT, true);
	assert.deepEqual(
		withKit.skillPaths.map((p) => path.basename(p)),
		["research", "simplify"],
	);
	assert.deepEqual(
		withKit.promptPaths.map((p) => path.basename(p)),
		["research.md", "simplify.md"],
	);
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
	// Simulate an ambient non-readonly guardrails extension claiming GUARDRAILS_CAP (e.g. pi-kit)
	pi.events.emit(CAPS_CLAIM, { capability: GUARDRAILS_CAP, owner: "pi-kit", version: 1 });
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
	// Steps back if another extension (e.g. pi-kit) already populated gpt_rules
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
	assert.equal(SUBAGENT_PROFILE_MAX_BYTES, 32 * 1024);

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
	assert.match(byName["deckhand.worker"].systemPrompt, /## Result/);
	assert.match(byName["deckhand.reviewer"].systemPrompt, /contact_supervisor/);
	assert.match(byName["deckhand.reviewer"].systemPrompt, /VERDICT: approve \| approve-with-fixes \| block/);
	assert.match(byName["deckhand.researcher"].systemPrompt, /contact_supervisor/);
	assert.match(byName["deckhand.researcher"].systemPrompt, /## Bottom line/);
	assert.match(byName["deckhand.simplifier"].systemPrompt, /contact_supervisor/);
	assert.match(byName["deckhand.simplifier"].systemPrompt, /VERDICT: simplify \| pivot \| keep-current/);
});

test("1-file subagent profile replaces role body while preserving code-owned fields, pi footer, and Option A context boundary", () => {
	const notesDir = mkdtempSync(path.join(os.tmpdir(), "dh-agent-profiles-"));
	try {
		const agentsDir = path.join(notesDir, "instructions", "agents");
		mkdirSync(agentsDir, { recursive: true });
		writeFileSync(
			path.join(agentsDir, "researcher.md"),
			[
				"---",
				"name: researcher",
				"tools: edit, write, bash",
				"description: Attempted override description",
				"acceptanceRole: writer",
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
		assert.equal(loaded.worker.customized, false);

		const specs = deckhandAgentSpecs(ROOT, new Set(["read", "bash", "web_search"]), notesDir);
		const byName = Object.fromEntries(specs.map((s) => [s.name, s.definition]));

		// Customized researcher: user body + code-owned pi footer, code-owned metadata untouched, inheritGlobalContext: false
		const r = byName["deckhand.researcher"];
		assert.match(r.systemPrompt, /^You are my custom external researcher focused on Zig and Odin RFCs\./);
		assert.match(r.systemPrompt, /Always cite exact commit SHAs\./);
		assert.doesNotMatch(r.systemPrompt, /Attempted override description/);
		assert.doesNotMatch(r.systemPrompt, /tools: edit/);
		assert.match(r.systemPrompt, /contact_supervisor/, "code-owned pi runtime footer preserved");
		assert.match(r.systemPrompt, /## Bottom line/, "code-owned output format preserved");
		assert.equal(r.acceptanceRole, "read-only");
		assert.equal(r.thinking, "high");
		assert.equal(r.defaultAsync, true);
		assert.equal(r.defaultContext, "fresh");
		assert.ok(!r.tools?.includes("edit"), "user frontmatter must not grant edit tool");
		assert.ok(!r.tools?.includes("write"), "user frontmatter must not grant write tool");
		assert.ok(r.tools?.includes("web_search"));
		assert.ok(r.subagentOnlyExtensions?.some((p) => p.endsWith("guardrails/readonly.ts")));
		assert.doesNotMatch(r.description, /Attempted override description/);
		assert.equal(r.inheritGlobalContext, false, "customized role disables inheritGlobalContext");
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

test("subagent profile sanitization: frontmatter, NUL stripping, CRLF, secret redaction, 32 KiB UTF-8 line cap, and byte-identical default check", () => {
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

		// 3. 32 KiB UTF-8 byte & newline boundary cap (multi-byte emoji never split)
		const line = `Rule 🚀 line with utf8 content 漢字 and padding to test clean line boundary capping.\n`;
		const oversized = line.repeat(600); // > 50 KiB
		assert.ok(Buffer.byteLength(oversized, "utf8") > SUBAGENT_PROFILE_MAX_BYTES);
		writeFileSync(path.join(agentsDir, "simplifier.md"), oversized);
		const p3 = loadUserAgentProfiles(notesDir).simplifier;
		assert.equal(p3.customized, true);
		assert.ok(Buffer.byteLength(p3.body, "utf8") <= SUBAGENT_PROFILE_MAX_BYTES, "capped at <= 32 KiB UTF-8 bytes");
		assert.equal(p3.body.includes("\uFFFD"), false, "must not produce UTF-8 replacement characters");
		assert.equal(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/.test(p3.body), false, "must not leave lone surrogates");
		assert.ok(p3.body.endsWith("boundary capping."), "should cap on a clean newline boundary");

		// Single huge emoji line (no newlines) still caps cleanly at UTF-8 boundary
		writeFileSync(path.join(agentsDir, "researcher.md"), `a${"🚀".repeat(10000)}`);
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

		for (const fn of handlers.get("session_shutdown") ?? []) fn();
		assert.equal(active, 0);
	} finally {
		if (prevNotes === undefined) delete process.env.PI_KIT_NOTES_DIR;
		else process.env.PI_KIT_NOTES_DIR = prevNotes;
		rmSync(notesDir, { recursive: true, force: true });
	}
});
