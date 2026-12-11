// A pi tab that outlives its core version: lib/core-paths.ts's livePath, and the subagent
// definitions, skills and resources built from it. A temp `<data>/core/` layout; never runs pi.
// node --test test/core-paths.test.ts
import "./temp-home.ts"; // HOME (Deckhand's data dir, its harness-skills) in a temp folder
import assert from "node:assert/strict";
import { cpSync, existsSync, mkdirSync, mkdtempSync, realpathSync, renameSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";
import { deckhandAgentSpecs, discoverDeckhandResources, RUNTIME_AGENT_REGISTER_EVENT } from "../lib/agents.ts";
import { INTEGRATION_SENTINEL, livePath } from "../lib/core-paths.ts";

const HERE = path.dirname(new URL(import.meta.url).pathname);
const PI_DIR = path.resolve(HERE, "..");
const OLD = "0.23.0-8855fd1a188d";
const NEW = "0.23.2-500e87150238";
const NEWER = "0.23.3-0123456789ab";
const REL = path.join("Deckhand Core.app", "Contents", "Resources", "integrations", "pi");

/** Installs a minimal integration (skills, a prompt, the shell and agents extensions) as core/<key>. */
function installVersion(core: string, key: string) {
	const newPi = path.join(core, key, REL);
	for (const slug of ["worktree-discipline", "delegate"]) {
		mkdirSync(path.join(newPi, "skills", slug), { recursive: true });
		writeFileSync(path.join(newPi, "skills", slug, "SKILL.md"), `---\nname: ${slug}\n---\n`);
	}
	mkdirSync(path.join(newPi, "prompts"), { recursive: true });
	writeFileSync(path.join(newPi, "prompts", "delegate.md"), "delegate\n");
	mkdirSync(path.join(newPi, "extensions", "shell"), { recursive: true });
	writeFileSync(path.join(newPi, "extensions", "shell", "index.ts"), "export default () => {};\n");
	mkdirSync(path.dirname(path.join(newPi, INTEGRATION_SENTINEL)), { recursive: true });
	writeFileSync(path.join(newPi, INTEGRATION_SENTINEL), "export default () => {};\n");
}

/** A data dir with `core/<NEW>/…/integrations/pi` (installVersion) and `core/current -> <NEW>`. */
function layout(): { data: string; core: string; oldPi: string; currentPi: string; cleanup: () => void } {
	const data = mkdtempSync(path.join(realpathSync(os.tmpdir()), "deckhand-core-paths-"));
	const core = path.join(data, "core");
	installVersion(core, NEW);
	symlinkSync(NEW, path.join(core, "current"));
	return {
		data,
		core,
		oldPi: path.join(core, OLD, REL),
		currentPi: path.join(core, "current", REL),
		cleanup: () => rmSync(data, { recursive: true, force: true }),
	};
}

test("livePath: an existing versioned path is unchanged", () => {
	const l = layout();
	try {
		const p = path.join(l.core, NEW, REL, "extensions", "shell", "index.ts");
		assert.equal(livePath(p), p);
		assert.equal(livePath(path.join(l.core, NEW, REL)), path.join(l.core, NEW, REL));
	} finally {
		l.cleanup();
	}
});

test("livePath: a removed version maps to the same path under core/current, not its realpath", () => {
	const l = layout();
	try {
		const p = path.join(l.oldPi, "extensions", "shell", "index.ts");
		assert.equal(livePath(p), path.join(l.currentPi, "extensions", "shell", "index.ts"));
		assert.equal(livePath(l.oldPi), l.currentPi);
		// a development build's key
		assert.equal(livePath(path.join(l.core, "dev-0123456789ab", REL, "skills")), path.join(l.currentPi, "skills"));
	} finally {
		l.cleanup();
	}
});

test("livePath with a sentinel: a version folder left half-removed (or emptied) maps to core/current", () => {
	const l = layout();
	try {
		mkdirSync(path.join(l.oldPi, "extensions", "shell"), { recursive: true }); // a husk: the folder, not its files
		assert.equal(livePath(l.oldPi, INTEGRATION_SENTINEL), l.currentPi);
		assert.equal(livePath(l.oldPi), l.oldPi, "without a sentinel the folder counts");
		const own = path.join(l.core, NEW, REL);
		assert.equal(livePath(own, INTEGRATION_SENTINEL), own);
		// current lacks the sentinel too: the original
		rmSync(path.join(own, INTEGRATION_SENTINEL));
		assert.equal(livePath(l.oldPi, INTEGRATION_SENTINEL), l.oldPi);
	} finally {
		l.cleanup();
	}
});

test("deckhandAgentSpecs: an emptied old version folder still maps to core/current", () => {
	const l = layout();
	try {
		mkdirSync(l.oldPi, { recursive: true });
		const specs = new Map(deckhandAgentSpecs(l.oldPi, new Set()).map((s) => [s.name, s.definition]));
		assert.equal(specs.get("deckhand.worker")?.subagentOnlyExtensions?.[1], path.join(l.currentPi, "extensions", "shell", "index.ts"));
		assert.deepEqual(discoverDeckhandResources(l.oldPi, false).promptPaths, [path.join(l.currentPi, "prompts", "delegate.md")]);
	} finally {
		l.cleanup();
	}
});

test("livePath: neither the version nor current has it -> the original path", () => {
	const l = layout();
	try {
		const gone = path.join(l.oldPi, "extensions", "removed-since", "index.ts");
		assert.equal(livePath(gone), gone);
		unlinkSync(path.join(l.core, "current"));
		const p = path.join(l.oldPi, "extensions", "shell", "index.ts");
		assert.equal(livePath(p), p);
	} finally {
		l.cleanup();
	}
});

test("livePath: a path outside core/<version>/ is unchanged", () => {
	const l = layout();
	try {
		// missing, beside core/: no mapping
		const outside = path.join(l.data, "elsewhere", REL, "extensions", "shell", "index.ts");
		assert.equal(livePath(outside), outside);
		// under core/ but not a version folder's name
		const notKey = path.join(l.core, "not-a-version", REL, "extensions", "shell", "index.ts");
		assert.equal(livePath(notKey), notKey);
		assert.equal(livePath(""), "");
	} finally {
		l.cleanup();
	}
});

test("deckhandAgentSpecs and discoverDeckhandResources use core/current once the tab's version is gone", () => {
	const l = layout();
	try {
		const specs = new Map(deckhandAgentSpecs(l.oldPi, new Set()).map((s) => [s.name, s.definition]));
		const ext = (rel: string) => path.join(l.currentPi, "extensions", rel);
		assert.deepEqual(specs.get("deckhand.worker")?.subagentOnlyExtensions, [
			ext("guardrails/index.ts"),
			ext("shell/index.ts"),
			ext("model-rules/index.ts"),
			ext("antigravity/index.ts"),
		]);
		assert.deepEqual(specs.get("deckhand.reviewer")?.subagentOnlyExtensions, [
			ext("guardrails/readonly.ts"),
			ext("model-rules/index.ts"),
			ext("antigravity/index.ts"),
		]);
		assert.deepEqual(specs.get("deckhand.worker")?.skillPath, [path.join(l.currentPi, "skills", "worktree-discipline")]);

		const res = discoverDeckhandResources(l.oldPi, false);
		assert.deepEqual(res.skillPaths, [path.join(l.currentPi, "skills", "delegate"), path.join(l.currentPi, "skills", "worktree-discipline")]);
		assert.deepEqual(res.promptPaths, [path.join(l.currentPi, "prompts", "delegate.md")]);

		// The tab's own version still there: its paths, unchanged.
		const own = new Map(deckhandAgentSpecs(path.join(l.core, NEW, REL), new Set()).map((s) => [s.name, s.definition]));
		assert.equal(own.get("deckhand.worker")?.subagentOnlyExtensions?.[1], path.join(l.core, NEW, REL, "extensions", "shell", "index.ts"));
	} finally {
		l.cleanup();
	}
});

test("extensions/agents: a subagent call after the tab's version is removed re-registers with core/current paths, and blocks when none is left", async () => {
	const l = layout();
	try {
		// The tab: this integration installed as an old version, loaded from there.
		const oldPi = l.oldPi;
		mkdirSync(oldPi, { recursive: true });
		for (const part of ["package.json", "lib", "extensions/agents"]) cpSync(path.join(PI_DIR, part), path.join(oldPi, part), { recursive: true });
		const mod = await import(pathToFileURL(path.join(oldPi, "extensions", "agents", "index.ts")).href);

		const handlers = new Map<string, ((...a: any[]) => any)[]>();
		const defs = new Map<string, any>();
		let registerCalls = 0;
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
					defs.set(req.name, req.definition);
					req.result = { ok: true, registration: { dispose() {} } };
				},
			},
		};
		const fire = (ev: string, event: any = {}) => (handlers.get(ev) ?? []).map((fn) => fn(event, {}));
		mod.default(pi);
		fire("session_start");
		assert.equal(registerCalls, 4);
		assert.equal(defs.get("deckhand.worker").subagentOnlyExtensions[1], path.join(oldPi, "extensions", "shell", "index.ts"));

		// Its version still there: a subagent call registers nothing new.
		const call = { toolName: "subagent", input: { agent: "deckhand.worker", task: "x" } };
		assert.deepEqual(fire("tool_call", call), [undefined]);
		assert.equal(registerCalls, 4);

		// An update removes it (core/current is another version): the next call re-registers first.
		renameSync(path.join(l.core, OLD), path.join(l.data, "removed"));
		assert.deepEqual(fire("tool_call", call), [undefined]);
		assert.equal(registerCalls, 8);
		assert.equal(defs.get("deckhand.worker").subagentOnlyExtensions[1], path.join(l.currentPi, "extensions", "shell", "index.ts"));
		assert.deepEqual(defs.get("deckhand.worker").skillPath, [path.join(l.currentPi, "skills", "worktree-discipline")]);

		// A second update: current now names another version and NEW is removed. The registered
		// paths go through the link, so they still resolve and nothing is registered again.
		installVersion(l.core, NEWER);
		unlinkSync(path.join(l.core, "current"));
		symlinkSync(NEWER, path.join(l.core, "current"));
		rmSync(path.join(l.core, NEW), { recursive: true, force: true });
		assert.deepEqual(fire("tool_call", call), [undefined]);
		assert.equal(registerCalls, 8);
		for (const p of [...defs.get("deckhand.worker").subagentOnlyExtensions.slice(1, 2), ...defs.get("deckhand.worker").skillPath]) assert.ok(existsSync(p), p);

		// No current either: a call that runs a Deckhand agent is blocked with a restart message.
		unlinkSync(path.join(l.core, "current"));
		const [blocked] = fire("tool_call", { toolName: "subagent", input: { tasks: [{ agent: "scout", task: "a" }, { agent: "deckhand.reviewer", task: "b" }] } });
		assert.equal(blocked?.block, true);
		assert.match(blocked.reason, /restart this pi tab: the Deckhand version it started with was removed/);
		assert.match(blocked.reason, /deckhand\.reviewer/);
		const [chained] = fire("tool_call", { toolName: "subagent", input: { chain: [{ agent: "scout", task: "a" }, { agent: "deckhand.worker", task: "{previous}" }] } });
		assert.equal(chained?.block, true);
		assert.match(chained.reason, /deckhand\.worker/);
		assert.doesNotMatch(chained.reason, /scout/);
		// Other agents, management actions and other tools are left alone.
		assert.deepEqual(fire("tool_call", { toolName: "subagent", input: { agent: "scout", task: "a" } }), [undefined]);
		assert.deepEqual(fire("tool_call", { toolName: "subagent", input: { action: "get", agent: "deckhand.worker" } }), [undefined]);
		assert.deepEqual(fire("tool_call", { toolName: "bash", input: { command: "true" } }), [undefined]);
		fire("session_shutdown");
	} finally {
		l.cleanup();
	}
});

test("lazy reads in the tab: the bundled GPT rules and agy's MCP shim come from core/current once the tab's version is gone", async () => {
	const l = layout();
	try {
		const oldPi = l.oldPi;
		mkdirSync(oldPi, { recursive: true });
		for (const part of ["package.json", "lib", "extensions/model-rules", "rules"]) cpSync(path.join(PI_DIR, part), path.join(oldPi, part), { recursive: true });
		const rules = await import(pathToFileURL(path.join(oldPi, "extensions", "model-rules", "index.ts")).href);
		const agyMcp = await import(pathToFileURL(path.join(oldPi, "lib", "agy-mcp.ts")).href);
		const newPi = path.join(l.core, NEW, REL);
		mkdirSync(path.join(newPi, "rules"), { recursive: true });
		writeFileSync(path.join(newPi, "rules", "gpt.md"), "rules from current\n");
		mkdirSync(path.join(newPi, "lib"), { recursive: true });
		writeFileSync(path.join(newPi, "lib", "agy-mcp-stdio.mjs"), "\n");
		renameSync(path.join(l.core, OLD), path.join(l.data, "removed"));

		let onStart: ((event: any, ctx: any) => void) | undefined;
		rules.default({ on: (ev: string, fn: any) => ev === "before_agent_start" && (onStart = fn) });
		const event = { systemPromptOptions: { sections: {} as Record<string, string> } };
		onStart!(event, { model: { id: "gpt-5.4" } });
		assert.equal(event.systemPromptOptions.sections.gpt_rules, "rules from current");

		const bridge = await agyMcp.createPiToolBridge([], async () => ({ content: [] }));
		try {
			assert.equal(bridge.mcpServerSpec.args[0], path.join(l.currentPi, "lib", "agy-mcp-stdio.mjs"));
		} finally {
			await bridge.close();
		}
	} finally {
		l.cleanup();
	}
});
