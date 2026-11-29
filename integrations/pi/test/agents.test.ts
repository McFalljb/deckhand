// Deckhand's bundled subagents (`agents`), read-only guardrails (`guardrails/readonly.ts`),
// GPT `model-rules` extension, and Antigravity bridge subagent hint.
// node --test test/agents.test.ts (Node 22.18+ strips types; never runs pi).
import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { deckhandAgentSpecs, registerDeckhandAgents, RUNTIME_AGENT_REGISTER_EVENT } from "../lib/agents.ts";
import { extractPiSystemPrompt } from "../lib/agy-mcp.ts";
import { addGptRules, isGpt } from "../lib/model-rules.ts";
import deckhandAgentsExtension from "../extensions/agents/index.ts";
import readonlyGuardrails from "../extensions/guardrails/readonly.ts";
import modelRulesExtension from "../extensions/model-rules/index.ts";

const HERE = path.dirname(new URL(import.meta.url).pathname);
const ROOT = path.resolve(HERE, "..");

test("deckhandAgentSpecs defines worker, reviewer, researcher and simplifier with real paths on disk", () => {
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
	}

	// Researcher keeps ambient extensions via subagentOnlyExtensions so pi-web-access loads
	assert.equal(byName["deckhand.researcher"].extensions, undefined);
	assert.ok(byName["deckhand.researcher"].subagentOnlyExtensions?.some((p) => p.endsWith("guardrails/readonly.ts")));
	assert.ok(byName["deckhand.researcher"].tools?.includes("web_search"));
	assert.ok(byName["deckhand.researcher"].tools?.includes("fetch_content"));

	// Reviewer and simplifier lock down extensions to readonly guardrails + model-rules
	for (const locked of ["deckhand.reviewer", "deckhand.simplifier"]) {
		assert.ok(byName[locked].extensions?.some((p) => p.endsWith("guardrails/readonly.ts")));
		assert.ok(byName[locked].extensions?.some((p) => p.endsWith("model-rules/index.ts")));
	}

	// Every extension and skill path referenced by any agent exists in integrations/pi/
	for (const s of specs) {
		for (const p of [...(s.definition.extensions ?? []), ...(s.definition.subagentOnlyExtensions ?? []), ...(s.definition.skillPath ?? [])]) {
			assert.ok(existsSync(p), `${s.name}: missing bundled path ${p}`);
		}
	}
});

test("registerDeckhandAgents registers all 4 via pi-subagents event contract and disposes cleanly", () => {
	const seen: any[] = [];
	let disposed = 0;
	const pi = {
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

test("extensions/agents registers on session_start, re-registers cleanly, and disposes on session_shutdown", () => {
	const handlers = new Map<string, (() => void)[]>();
	let active = 0;
	const pi = {
		on(ev: string, fn: () => void) {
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
	for (const fn of handlers.get("session_start") ?? []) fn();
	assert.equal(active, 4);
	// Second session_start disposes previous registrations before re-registering
	for (const fn of handlers.get("session_start") ?? []) fn();
	assert.equal(active, 4);
	for (const fn of handlers.get("session_shutdown") ?? []) fn();
	assert.equal(active, 0);
});

test("extensions/guardrails/readonly.ts always blocks mutating bash commands and writes", async () => {
	const handlers = new Map<string, any[]>();
	const pi = {
		on(ev: string, fn: any) {
			handlers.set(ev, [...(handlers.get(ev) ?? []), fn]);
		},
		registerCommand() {},
		getCommands: () => [],
		events: { on() {}, emit() {} },
	};
	readonlyGuardrails(pi as any);
	const ctx = { cwd: ROOT, hasUI: false, ui: { notify() {}, confirm: async () => false } };
	for (const fn of handlers.get("session_start") ?? []) await fn({}, ctx);

	const runToolCall = async (ev: any) => {
		for (const fn of handlers.get("tool_call") ?? []) {
			const res = await fn(ev, ctx);
			if (res) return res;
		}
		return undefined;
	};

	const editRes = await runToolCall({ toolName: "edit", input: { path: "foo.txt" } });
	assert.equal(editRes?.block, true);

	const rmRes = await runToolCall({ toolName: "bash", input: { command: "rm -rf /tmp/foo" } });
	assert.equal(rmRes?.block, true);

	const roRes = await runToolCall({ toolName: "bash", input: { command: "git status" } });
	assert.equal(roRes, undefined);
});

test("model-rules adds gpt_rules only for GPT models, respects user override, and steps back if already set", () => {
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

	// Extension respects user's <PI_CODING_AGENT_DIR>/rules/gpt.md over bundled rules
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
	} finally {
		if (prev === undefined) delete process.env.PI_CODING_AGENT_DIR;
		else process.env.PI_CODING_AGENT_DIR = prev;
		rmSync(tmp, { recursive: true, force: true });
	}
});

test("extractPiSystemPrompt includes Deckhand subagents hint when subagents_enable is bridged", () => {
	const prompt = extractPiSystemPrompt({}, [{ name: "subagents_enable" }, { name: "browser_open" }]);
	assert.ok(prompt);
	assert.match(prompt, /deckhand\.reviewer/);
	assert.match(prompt, /deckhand\.researcher/);
	assert.match(prompt, /deckhand\.simplifier/);
	assert.match(prompt, /deckhand\.worker/);

	const withoutSubagents = extractPiSystemPrompt({}, [{ name: "browser_open" }]);
	assert.ok(withoutSubagents);
	assert.doesNotMatch(withoutSubagents, /deckhand\.reviewer/);
});
