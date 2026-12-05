// Deckhand's bundled subagents (`agents`), read-only guardrails (`guardrails/readonly.ts`),
// GPT `model-rules` extension, and Antigravity bridge subagent hint.
// node --test test/agents.test.ts (Node 22.18+ strips types; never runs pi).
import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { CAPS_CLAIM, GUARDRAILS_CAP } from "../lib/claims.ts";
import {
	deckhandAgentSpecs,
	discoverDeckhandResources,
	registerDeckhandAgents,
	RESEARCHER_WEB_TOOLS,
	RUNTIME_AGENT_REGISTER_EVENT,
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
