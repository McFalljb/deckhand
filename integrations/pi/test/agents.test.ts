// Deckhand's bundled subagents (`agents`), read-only guardrails, GPT `model-rules`, Antigravity
// subagent prompt hints, profile customization/sanitization, and native pi-subagents collision guard.
import "./subagent-env.ts"; // first: a home, temp folder and environment of its own
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, unlinkSync } from "node:fs";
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
import { integrationDirFor } from "../lib/integration-dir.ts";
import { addGptRules, isGpt } from "../lib/model-rules.ts";
import deckhandAgentsExtension from "../extensions/agents/index.ts";
import readonlyGuardrails from "../extensions/guardrails/readonly.ts";
import modelRulesExtension from "../extensions/model-rules/index.ts";
import { putFile, withScope, withScopeSync, witnesses } from "./pi-suite-helpers.ts";

for (const k of ["PI_SUBAGENT_CHILD", "DECKHAND_WORKER_BRIEF_FILE"]) delete process.env[k];

const ROOT = path.resolve(import.meta.dirname, "..");
const TEST_HOME = mkdtempSync(path.join(os.tmpdir(), "dh-agents-home-"));
process.env.HOME = TEST_HOME;
delete process.env.PI_CODING_AGENT_DIR;
delete process.env.PI_SUBAGENT_EXTRA_AGENT_DIRS;
process.on("exit", () => rmSync(TEST_HOME, { recursive: true, force: true }));

const BUILTIN_NAMES = DECKHAND_AGENT_ROLES.map((r) => `deckhand.${r}`);
const PI_SUBAGENTS_ALLOWED_DEF_KEYS = new Set([
	"description", "systemPrompt", "aliases", "tools", "excludeTools", "allowNestedSubagents",
	"mcpDirectTools", "model", "thinking", "systemPromptMode", "inheritProjectContext",
	"inheritGlobalContext", "inheritSkills", "defaultContext", "defaultAsync", "defaultTimeoutMs",
	"defaultToolTimeoutMs", "defaultAcceptance", "acceptanceRole", "runner", "machine",
	"skills", "skillPath", "extensions", "subagentOnlyExtensions", "mutationTools", "output",
	"outputMode", "defaultReads", "defaultProgress", "interactive", "maxSubagentDepth",
	"toolBudget", "permissions",
]);

const piAgentFile = (name: string, extra = "") => `---\nname: ${name}\ndescription: d\n${extra}---\nBody.\n`;
const putProfiles = (notesDir: string, slugs: string[]) => {
	for (const slug of slugs) putFile(path.join(notesDir, "instructions", "agents", `${slug}.md`), `Custom ${slug}.\n`);
};
const piFilesInSignature = (sig: string) => sig.split("||").find((seg) => seg.startsWith("pi:"))?.split("|").length ?? 0;

/** Pure read-only schema invariant checker: every emitted agent spec uses only pi-subagents allowed keys. */
function checkAgentSpecsInvariants(specs: ReturnType<typeof deckhandAgentSpecs>) {
	const seen = new Set<string>();
	for (const s of specs) {
		assert.equal(seen.has(s.name), false, `duplicate agent spec: ${s.name}`);
		seen.add(s.name);
		assert.equal(s.definition.extensions, undefined, `${s.name} must use subagentOnlyExtensions`);
		for (const k of Object.keys(s.definition)) {
			assert.ok(PI_SUBAGENTS_ALLOWED_DEF_KEYS.has(k), `${s.name} emitted disallowed pi-subagents key: ${k}`);
		}
	}
}

/** Stand-in for pi-subagents 0.84: runtime registration + mergeRuntimeAgents collision check on discover(). */
function fakePiSubagents(configured: () => string[] = () => []) {
	const runtime = new Set<string>();
	const defs = new Map<string, any>();
	const seen: any[] = [];
	let registerCalls = 0;
	return {
		runtime,
		defs,
		seen,
		registerCalls: () => registerCalls,
		pi: {
			getAllTools: () => [],
			getCommands: () => [],
			events: {
				emit(event: string, req: any) {
					if (event !== RUNTIME_AGENT_REGISTER_EVENT) return;
					registerCalls++;
					seen.push(req);
					runtime.add(req.name);
					defs.set(req.name, req.definition);
					req.result = {
						ok: true,
						registration: {
							dispose: () => {
								runtime.delete(req.name);
								defs.delete(req.name);
							},
						},
					};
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

function mountAgentsExt(ext = deckhandAgentsExtension, configured: () => string[] = () => []) {
	const subagents = fakePiSubagents(configured);
	const handlers = new Map<string, ((...a: any[]) => any)[]>();
	const notices: { text: string; level: string }[] = [];
	ext({
		...subagents.pi,
		on(ev: string, fn: (...a: any[]) => any) {
			handlers.set(ev, [...(handlers.get(ev) ?? []), fn]);
		},
	});
	const fire = (ev: string, ctx?: any) =>
		(handlers.get(ev) ?? []).map((fn) =>
			fn({}, ctx ?? { hasUI: true, ui: { notify: (text: string, level: string) => notices.push({ text, level }) } }),
		);
	return { subagents, handlers, notices, fire };
}

test("bundled agent specs, default bodies, pi footers, web-tool filtering, and resource discovery", () => {
	assert.equal(process.env.HOME, TEST_HOME);
	assert.equal(process.env.PI_CODING_AGENT_DIR, undefined);
	assert.equal(process.env.PI_SUBAGENT_EXTRA_AGENT_DIRS, undefined);
	assert.deepEqual([...DECKHAND_AGENT_ROLES], ["worker", "reviewer", "researcher", "simplifier"]);
	assert.equal(SUBAGENT_PROFILE_MAX_BYTES, 64 * 1024);

	const specs = deckhandAgentSpecs(ROOT);
	checkAgentSpecsInvariants(specs);
	assert.deepEqual(specs.map((s) => s.name), BUILTIN_NAMES);
	const byName = Object.fromEntries(specs.map((s) => [s.name, s.definition]));

	// Writer vs read-only roles & tools.
	assert.equal(byName["deckhand.worker"].acceptanceRole, "writer");
	for (const t of ["edit", "write", "bash_bg", "monitor", "shell_stop", "shell_list", "subagent_wait"]) assert.ok(byName["deckhand.worker"].tools?.includes(t), t);
	assert.ok(!byName["deckhand.worker"].tools?.includes("bg_wait"));
	assert.ok(!byName["deckhand.worker"].tools?.includes("wake_later"));
	assert.ok(byName["deckhand.worker"].skills?.includes("worktree-discipline"));

	// Legacy pi-subagents (<=0.90) fallback: when bg_wait is registered without subagent_wait, worker uses bg_wait.
	const legacyWorker = deckhandAgentSpecs(ROOT, new Set(["read", "bash", "bg_wait"])).find((s) => s.name === "deckhand.worker")!.definition;
	assert.ok(legacyWorker.tools?.includes("bg_wait") && !legacyWorker.tools?.includes("subagent_wait"));
	assert.match(legacyWorker.systemPrompt, /blocking `bg_wait\(\{ stopOnAttention: false \}\)`/);

	for (const ro of ["deckhand.reviewer", "deckhand.researcher", "deckhand.simplifier"]) {
		assert.equal(byName[ro].acceptanceRole, "read-only", ro);
		for (const forbid of ["edit", "write", "bash_bg", "monitor", "subagent_wait", "bg_wait"]) assert.ok(!byName[ro].tools?.includes(forbid), `${ro} !${forbid}`);
		assert.equal(byName[ro].thinking, "high");
		assert.equal(byName[ro].defaultContext, "fresh");
		assert.ok(byName[ro].subagentOnlyExtensions?.some((p) => p.endsWith("guardrails/readonly.ts")));
		assert.ok(byName[ro].subagentOnlyExtensions?.some((p) => p.endsWith("model-rules/index.ts")));
	}
	for (const s of specs) {
		assert.ok((s.definition.subagentOnlyExtensions?.length ?? 0) > 0);
		assert.ok(s.definition.subagentOnlyExtensions?.some((p) => p.endsWith("antigravity/index.ts")));
		for (const p of [...(s.definition.subagentOnlyExtensions ?? []), ...(s.definition.skillPath ?? [])]) assert.ok(existsSync(p), p);
	}

	// Researcher web-tool filtering.
	assert.equal(byName["deckhand.researcher"].defaultAsync, true);
	for (const t of RESEARCHER_WEB_TOOLS) assert.ok(byName["deckhand.researcher"].tools?.includes(t));
	const noWeb = deckhandAgentSpecs(ROOT, new Set(["read", "grep", "find", "ls", "bash"])).find((s) => s.name === "deckhand.researcher")!.definition;
	for (const t of RESEARCHER_WEB_TOOLS) assert.ok(!noWeb.tools?.includes(t));
	assert.ok(noWeb.tools?.includes("bash") && noWeb.tools?.includes("contact_supervisor"));
	const partialWeb = deckhandAgentSpecs(ROOT, new Set(["read", "web_search", "fetch_content"])).find((s) => s.name === "deckhand.researcher")!.definition;
	assert.ok(partialWeb.tools?.includes("web_search") && partialWeb.tools?.includes("fetch_content"));
	assert.ok(!partialWeb.tools?.includes("source_check") && !partialWeb.tools?.includes("get_search_content"));

	// Resource discovery excludes deckhand-desk.
	const found = discoverDeckhandResources(ROOT);
	assert.deepEqual(found.skillPaths.map((p) => path.basename(p)), ["adversarial-review", "delegate", "peer", "research", "simplify", "worktree-discipline"]);
	assert.deepEqual(found.promptPaths.map((p) => path.basename(p)), ["delegate.md", "research.md", "review.md", "simplify.md"]);

	// Default role bodies are harness-neutral; pi footers add runtime rules.
	for (const role of DECKHAND_AGENT_ROLES) {
		assert.ok(existsSync(path.join(ROOT, "lib", "agent-defaults", `${role}.md`)));
		const body = defaultAgentBody(role);
		assert.ok(body.length > 50);
		assert.doesNotMatch(body, /contact_supervisor|bash_bg|shell_stop|DECKHAND_SCRATCH/);
	}
	assert.doesNotMatch(defaultAgentBody("worker"), /global AGENTS\.md/i);
	assert.match(defaultAgentBody("worker"), /AGENTS\.md\s*\/\s*CLAUDE\.md/);

	const wp = byName["deckhand.worker"].systemPrompt;
	for (const re of [
		/contact_supervisor/, /bash_bg/, /shell_stop/, /## Result/,
		/Start long builds and test runs with `bash_bg`, keep working, then collect them before you report with blocking `subagent_wait\(\{ stopOnAttention: false \}\)`\. It returns when the first running task ends/,
		/Call it again for the next one/,
		/Use `all: true` only when every running task is work that will end; `shell_stop` servers and watchers you no longer need\./,
		/If `subagent_wait` says there is nothing to wait for while `shell_list` shows your tasks running .*wait in blocking `bash` instead: `while kill -0 <pid>; do sleep 5; done`/,
		/your `bash_bg` tasks still die with you/,
		/wait for them with `subagent_wait` or `shell_stop` them first/,
	]) assert.match(wp, re);
	assert.doesNotMatch(wp, /`all: true` for every task|Run long builds and test runs in plain `bash`|belongs in plain `bash`, not `bash_bg`/);
	for (const ro of ["deckhand.reviewer", "deckhand.researcher", "deckhand.simplifier"]) {
		assert.match(byName[ro].systemPrompt, /Scratch files are the one exception to read-only: write them with `bash`, only under `\$DECKHAND_SCRATCH` \(you have no `write` or `edit` tool\)\./, ro);
		// what else the prompt says of these tools (the shared body) must not differ
		for (const line of byName[ro].systemPrompt.split("\n").filter((l) => /\b(?:edit\W+or\W+write|write\W+(?:and|or)\W+edit)\b/.test(l))) assert.match(line, /you have no /i, `${ro}: ${line}`);
	}
	assert.match(byName["deckhand.reviewer"].systemPrompt, /contact_supervisor[\s\S]*VERDICT: approve \| approve-with-fixes \| block/);
	assert.match(byName["deckhand.researcher"].systemPrompt, /contact_supervisor[\s\S]*## Bottom line/);
	assert.match(byName["deckhand.simplifier"].systemPrompt, /contact_supervisor[\s\S]*VERDICT: simplify \| pivot \| keep-current/);
});

test("registerDeckhandAgents, extensions/agents lifecycle, DECKHAND_PI_DIR resolution, readonly guardrails, model-rules, and Antigravity hints", async () => {
	// 1. registerDeckhandAgents: happy path + idempotent dispose + absent pi-subagents + collision error.
	const seen: any[] = [];
	let disposed = 0;
	const summary = registerDeckhandAgents({
		getAllTools: () => [{ name: "read" }, { name: "web_search" }],
		events: {
			emit(ev: string, req: any) {
				if (ev !== RUNTIME_AGENT_REGISTER_EVENT) return;
				seen.push(req);
				req.result = { ok: true, registration: { dispose: () => { disposed++; } } };
			},
		},
	}, ROOT);
	assert.deepEqual(summary.registered, BUILTIN_NAMES);
	assert.deepEqual(summary.skipped, []);
	assert.deepEqual(summary.errors, []);
	assert.equal(seen.length, 4);
	assert.equal(seen[0].version, 1);
	const rSeen = seen.find((r) => r.name === "deckhand.researcher");
	assert.ok(rSeen.definition.tools.includes("web_search") && !rSeen.definition.tools.includes("source_check"));
	summary.disposeAll();
	summary.disposeAll();
	assert.equal(disposed, 4);

	const absent = registerDeckhandAgents({ events: { emit() {} } }, ROOT);
	assert.deepEqual([absent.registered, absent.skipped.length, absent.errors], [[], 4, []]);
	const colliding = registerDeckhandAgents({
		events: {
			emit(_e: string, req: any) {
				req.result = req.name === "deckhand.worker" ? { ok: false, error: new Error("collision") } : { ok: true, registration: { dispose() {} } };
			},
		},
	}, ROOT);
	assert.equal(colliding.registered.length, 3);
	assert.deepEqual(colliding.errors, [{ name: "deckhand.worker", error: "collision" }]);
	colliding.disposeAll();

	// 2. extensions/agents lifecycle.
	const ext = mountAgentsExt();
	assert.equal(ext.subagents.runtime.size, 0);
	const disc = ext.fire("resources_discover")[0];
	assert.equal(disc?.skillPaths?.length, 6);
	assert.equal(disc?.promptPaths?.length, 4);
	ext.fire("session_start");
	assert.equal(ext.subagents.runtime.size, 4);
	ext.fire("session_start");
	assert.equal(ext.subagents.runtime.size, 4);
	ext.fire("session_shutdown");
	assert.equal(ext.subagents.runtime.size, 0);

	// 3. DECKHAND_PI_DIR (core/current) for agents + model-rules.
	await withScope(async (s) => {
		const tmp = realpathSync(s.tempDir("dh-int-dir-"));
		const core = path.join(tmp, "core");
		const version = path.join(core, "0.1.0-aaaaaaaaaaaa", "pi");
		cpSync(ROOT, version, { recursive: true, filter: (src) => !/\/(node_modules|test)(\/|$)/.test(src.slice(ROOT.length)) });
		symlinkSync("0.1.0-aaaaaaaaaaaa", path.join(core, "current"));
		const link = path.join(core, "current", "pi");
		const agentsExt = (await import(pathToFileURL(path.join(version, "extensions/agents/index.ts")).href)).default;
		const rulesExt = (await import(pathToFileURL(path.join(version, "extensions/model-rules/index.ts")).href)).default;
		const run = (targetExt: any) => {
			const m = mountAgentsExt(targetExt);
			m.fire("session_start");
			const res = m.fire("resources_discover")[0];
			const defs = m.subagents.seen.map((x) => x.definition);
			m.fire("session_shutdown");
			return { defs, paths: defs.flatMap((d) => [...(d.subagentOnlyExtensions ?? []), ...(d.skillPath ?? [])]), discovered: [...(res?.skillPaths ?? []), ...(res?.promptPaths ?? [])] };
		};

		s.deckhandEnv({ DECKHAND_PI_DIR: link, PI_CODING_AGENT_DIR: path.join(tmp, "agent") });
		const viaLink = run(agentsExt);
		assert.equal(viaLink.defs.length, 4);
		assert.ok(viaLink.paths.length > 0 && viaLink.discovered.length > 0);
		for (const p of [...viaLink.paths, ...viaLink.discovered]) assert.ok(p.startsWith(`${link}/`), p);
		for (const p of viaLink.paths) assert.ok(existsSync(p), p);

		const other = path.join(core, "0.2.0-bbbbbbbbbbbb", "pi");
		putFile(path.join(other, "extensions.json"), "{}");
		putFile(path.join(other, "rules/gpt.md"), "rules of the current version\n");
		process.env.DECKHAND_PI_DIR = other;
		let handler: any;
		rulesExt({ on(ev: string, fn: any) { if (ev === "before_agent_start") handler = fn; } });
		const ev = { systemPromptOptions: { sections: {} as Record<string, string> } };
		handler(ev, { model: { id: "gpt-5.4" } });
		assert.equal(ev.systemPromptOptions.sections.gpt_rules, "rules of the current version");

		const elsewhere = path.join(tmp, "elsewhere", "core", "current", "pi");
		putFile(path.join(elsewhere, "extensions.json"), "{}");
		for (const dir of [path.join(tmp, "missing"), elsewhere, "relative/pi"]) {
			process.env.DECKHAND_PI_DIR = dir;
			for (const p of run(agentsExt).paths) assert.ok(p.startsWith(`${version}/`), `${dir}: ${p}`);
		}
		process.env.DECKHAND_PI_DIR = link;
		for (const p of run(deckhandAgentsExtension).paths) assert.ok(p.startsWith(`${ROOT}/`), p);

		assert.equal(integrationDirFor(version, link), link);
		assert.equal(integrationDirFor(version, other), other);
		assert.equal(integrationDirFor(version, elsewhere), version);
		assert.equal(integrationDirFor(ROOT, link), ROOT);
		assert.equal(integrationDirFor(version, undefined), version);
	});

	// 4. extensions/guardrails/readonly.ts ignores CAPS_CLAIM and enforces read-only.
	{
		const handlers = new Map<string, any[]>();
		const listeners = new Map<string, ((x: any) => void)[]>();
		const pi = {
			on: (ev: string, fn: any) => handlers.set(ev, [...(handlers.get(ev) ?? []), fn]),
			registerCommand() {},
			getCommands: () => [],
			events: {
				on: (ev: string, fn: any) => listeners.set(ev, [...(listeners.get(ev) ?? []), fn]),
				emit: (ev: string, payload: any) => { for (const fn of listeners.get(ev) ?? []) fn(payload); },
			},
		};
		readonlyGuardrails(pi as any);
		const ctx = { cwd: ROOT, hasUI: false, ui: { notify() {}, confirm: async () => false } };
		pi.events.emit(CAPS_CLAIM, { capability: GUARDRAILS_CAP, owner: "other-guardrails", version: 1 });
		for (const fn of handlers.get("session_start") ?? []) await fn({}, ctx);
		const call = async (ev: any) => {
			for (const fn of handlers.get("tool_call") ?? []) { const r = await fn(ev, ctx); if (r) return r; }
			return undefined;
		};
		for (const toolName of ["edit", "write"]) assert.match((await call({ toolName, input: { path: "foo.txt" } }))?.reason, /Write scratch files with bash, under \$DECKHAND_SCRATCH/);
		for (const ev of [
			{ toolName: "bash_bg", input: { command: "echo hi" } },
			{ toolName: "bash", input: { command: "rm -rf /tmp/foo" } },
			{ toolName: "bash", input: { command: "git commit -m x" } },
		]) assert.equal((await call(ev))?.block, true, ev.toolName);
		assert.equal(await call({ toolName: "bash", input: { command: "git status" } }), undefined);
	}

	// 5. model-rules + ~ expansion + step-back.
	assert.equal(isGpt("gpt-5.4"), true);
	assert.equal(isGpt("openai/gpt-5.4-mini"), true);
	assert.equal(isGpt("claude-sonnet-4"), false);
	assert.equal(isGpt("gemini-2.5-pro"), false);
	const opts: { sections: Record<string, string> } = { sections: {} };
	assert.equal(addGptRules(opts, "claude-opus-4", "rules"), false);
	assert.equal(addGptRules(opts, "gpt-5.4", "  bundled rules  "), true);
	assert.equal(opts.sections.gpt_rules, "bundled rules");
	assert.equal(addGptRules(opts, "gpt-5.4", "second copy"), false);
	assert.equal(opts.sections.gpt_rules, "bundled rules");
	withScopeSync((s) => {
		const tmp = s.tempDir("dh-model-rules-");
		const homeTmp = s.tempDir(".dh-model-rules-test-", os.homedir());
		putFile(path.join(tmp, "rules/gpt.md"), "custom gpt rules\n");
		putFile(path.join(homeTmp, "rules/gpt.md"), "tilde gpt rules\n");
		let handler: any;
		modelRulesExtension({ on(ev: string, fn: any) { if (ev === "before_agent_start") handler = fn; } });
		s.env({ PI_CODING_AGENT_DIR: tmp });
		const ev1 = { systemPromptOptions: { sections: {} as Record<string, string> } };
		handler(ev1, { model: { id: "openai-codex/gpt-5.4" } });
		assert.equal(ev1.systemPromptOptions.sections.gpt_rules, "custom gpt rules");
		process.env.PI_CODING_AGENT_DIR = `~/${path.basename(homeTmp)}`;
		const ev2 = { systemPromptOptions: { sections: {} as Record<string, string> } };
		handler(ev2, { model: { id: "gpt-5.4" } });
		assert.equal(ev2.systemPromptOptions.sections.gpt_rules, "tilde gpt rules");
	});

	// 6. extractPiSystemPrompt parent vs subagent child framing.
	const parentPrompt = extractPiSystemPrompt({}, [{ name: "subagents_enable" }, { name: "bash_bg" }, { name: "action_item" }, { name: "browser_tabs" }])!;
	for (const re of [/deckhand\.reviewer/, /deckhand\.researcher/, /deckhand\.simplifier/, /deckhand\.worker/, /prefer bash_bg \/ monitor \/ wake_later/, /over built-in invoke_subagent/, /right-sidebar action item with action_item/, /keep ask_user for blocking questions/, /Prefer Deckhand\/pi MCP tools/]) {
		assert.match(parentPrompt, re);
	}
	const minimalParent = extractPiSystemPrompt({}, [{ name: "browser_open" }])!;
	assert.doesNotMatch(minimalParent, /deckhand\.reviewer|bash_bg|action_item/);

	const childPrompt = extractPiSystemPrompt({}, [{ name: "bash_bg" }, { name: "monitor" }, { name: "wake_later" }, { name: "contact_supervisor" }, { name: "pi_tab_open" }, { name: "action_item" }, { name: "subagents_enable" }], undefined, undefined, true, true, true)!;
	assert.match(childPrompt, /^\[Deckhand pi subagent\]/);
	assert.match(childPrompt, /You are running as a Deckhand pi subagent\./);
	assert.match(childPrompt, /Antigravity's built-in invoke_subagent, define_subagent and swarm are blocked in this session\./);
	assert.doesNotMatch(childPrompt, /\[Deckhand pi session\]|You are running inside a Deckhand pi tab|prefer bash_bg \/ monitor \/ wake_later|built-in background run_command|spawning fresh isolated peer Pi tabs|right-sidebar action item|over built-in invoke_subagent/);
	const researcherChild = extractPiSystemPrompt({}, [{ name: "web_search" }, { name: "contact_supervisor" }], undefined, undefined, true, true, true)!;
	assert.match(researcherChild, /^\[Deckhand pi subagent\][\s\S]*web_search\/fetch_content/);
	const zeroToolsChild = extractPiSystemPrompt({}, [], undefined, undefined, true, true, true)!;
	assert.match(zeroToolsChild, /^\[Deckhand pi subagent\][\s\S]*Antigravity's built-in invoke_subagent, define_subagent and swarm are blocked in this session\./);
	assert.doesNotMatch(zeroToolsChild, /You are running inside a Deckhand pi tab/);
});

test("profiles: frontmatter parsing, customization, sanitization/safety, cross-provider routing, dynamic discovery, and live hot-reload", () => {
	// 1. parseAgentMarkdown, stripYamlFrontmatter, isValidAgentSlug, isCustomizedDeckhandChildPrompt.
	assert.equal(isValidAgentSlug("blender-artist_1"), true);
	assert.equal(isValidAgentSlug("../bad"), false);
	assert.equal(isValidAgentSlug("Upper"), false);
	const full = parseAgentMarkdown(`---\nname: blender-artist\ndescription: "3D scene builder: lighting"\nmode: read-only\nmodel: antigravity/gemini-4-neon\nthinking: xhigh\nfallbackModels:\n  - claude-bridge/claude-opus-5-5\n  - openai-codex/gpt-5.4\ncrossProvider: false\ntools: read, search, execute\nexcludeTools: [bash]\nskills: [blender-lighting]\nmcpServers: [blender]\nharnesses: [pi, claude]\nprojects: [/tmp/proj-a]\nasync: true\ntimeoutMs: 90000\n---\n\nInspect 3D meshes.\n`);
	assert.equal(full.hasFrontmatter, true);
	assert.deepEqual(full.frontmatter, {
		name: "blender-artist", description: "3D scene builder: lighting", mode: "read-only", model: "antigravity/gemini-4-neon",
		thinking: "xhigh", fallbackModels: ["claude-bridge/claude-opus-5-5", "openai-codex/gpt-5.4"], crossProvider: false,
		tools: ["read", "search", "execute"], excludeTools: ["bash"], skills: ["blender-lighting"], mcpServers: ["blender"],
		harnesses: ["pi", "claude"], projects: ["/tmp/proj-a"], async: true, timeoutMs: 90000,
	});
	assert.equal(full.body, "Inspect 3D meshes.");
	assert.deepEqual(parseAgentMarkdown("---\nmcpServers: []\n---\nBody").frontmatter.mcpServers, []);
	assert.deepEqual(parseAgentMarkdown("---\n\n# Heading\n"), { hasFrontmatter: false, frontmatter: {}, body: "---\n\n# Heading" });
	const inlineComment = parseAgentMarkdown('---\nmodel: "opus" # pinned\ndescription: \'Review safely\' # note\n---\nBody.\n');
	assert.equal(inlineComment.frontmatter.model, "opus");
	assert.equal(inlineComment.frontmatter.description, "Review safely");

	for (const [inp, want] of [
		["---\nname: x\n---\nHello", "Hello"], ["---\r\nname: x\r\n---\r\nHello", "Hello"], ["---\n---\nHello", "Hello"],
		["---\nname: x\n---", ""], ["---\nname: x\n---\nPart 1\n---\nPart 2", "Part 1\n---\nPart 2"],
		["Body\n---\nSection\n---", "Body\n---\nSection\n---"], ["---\n\nBody para\n\n---\n\nRest", "---\n\nBody para\n\n---\n\nRest"],
		["---\nJust a heading line\n---\nRest", "---\nJust a heading line\n---\nRest"],
	]) assert.equal(stripYamlFrontmatter(inp), want);

	assert.equal(isCustomizedDeckhandChildPrompt(`<active_agent name="deckhand.worker"/>\n\n${composeDefaultSystemPrompt("worker")}\n\n<project_context>repo</project_context>`), false);
	assert.equal(isCustomizedDeckhandChildPrompt(`<active_agent name="deckhand.worker"/>\n\n${defaultAgentBody("worker")}\n- Extra line.\n\nFooter`), true);
	assert.equal(isCustomizedDeckhandChildPrompt(`<active_agent name="blender-artist"/>\n\nCustom 3D artist`), false);

	// 2. resolveSubagentModel routing matrix.
	assert.equal(providerFamily("antigravity/gemini-4-neon"), "google");
	assert.equal(providerFamily("claude-bridge/claude-opus-5-5"), "anthropic");
	assert.equal(providerFamily("claude-bridge-work/claude-sonnet-4-6"), "anthropic");
	assert.equal(providerFamily("openai-codex/gpt-5.4"), "openai");
	assert.equal(isSubscriptionProvider("claude-bridge/claude-opus-5-5"), true);
	assert.equal(isSubscriptionProvider("anthropic/claude-opus-5-5"), false);
	const avail = ["antigravity/default", "antigravity/gemini-4-neon", "anthropic/claude-opus-5-5", "claude-bridge/claude-opus-5-5", "openai-codex/gpt-5.4"];
	const routeCases: [string, Parameters<typeof resolveSubagentModel>[0], string | undefined][] = [
		["reviewer subscription cross-provider", { role: "reviewer", parentModel: "antigravity/gemini-4-neon", availableModels: avail }, "claude-bridge/claude-opus-5-5"],
		["crossProvider false keeps explicit", { role: "reviewer", fm: { model: "antigravity/gemini-4-neon", crossProvider: false }, parentModel: "antigravity/gemini-4-neon", availableModels: avail }, "antigravity/gemini-4-neon"],
		["same-provider primary deprioritized", { role: "reviewer", fm: { model: "antigravity/gemini-4-neon", fallbackModels: ["openai-codex/gpt-5.4"] }, parentModel: "google/gemini-3-pro", availableModels: avail }, "openai-codex/gpt-5.4"],
		["unavailable primary walks fallback", { role: "worker", fm: { model: "missing/model-x", fallbackModels: ["openai-codex/gpt-5.4", "claude-bridge/claude-opus-5-5"] }, parentModel: "antigravity/gemini-4-neon", availableModels: avail }, "openai-codex/gpt-5.4"],
		["inherit returns undefined", { role: "worker", fm: { model: "inherit" }, parentModel: "antigravity/gemini-4-neon", availableModels: avail }, undefined],
		["never auto-picks paid direct API", { role: "reviewer", parentModel: "claude-bridge/claude-opus-5-5", availableModels: ["claude-bridge/claude-opus-5-5", "openai/gpt-4o-mini"] }, undefined],
		["explicit direct API fallback honored", { role: "reviewer", fm: { fallbackModels: ["openai/gpt-4o-mini"] }, parentModel: "claude-bridge/claude-opus-5-5", availableModels: ["claude-bridge/claude-opus-5-5", "openai/gpt-4o-mini"] }, "openai/gpt-4o-mini"],
	];
	for (const [name, input, want] of routeCases) assert.equal(resolveSubagentModel(input), want, name);

	// 3. Customization, sanitization, 64 KiB UTF-8 cap, symlink/dir/empty safety fallbacks, and rejected-spec fallback.
	withScopeSync((s) => {
		const tmp = s.tempDir("dh-prof-");
		const notesDir = path.join(tmp, "notes");
		putFile(path.join(notesDir, "instructions/agents/researcher.md"), [
			"---", "name: researcher", "description: Custom Zig and Odin RFC researcher", "mode: writer",
			"model: claude-bridge/claude-sonnet-4-6", "thinking: medium", "tools: [read, search, edit, web, mcp]",
			"excludeTools: [write]", "mcpServers: [blender]", "async: false", "timeoutMs: 45000", "---",
			"You are my custom external researcher focused on Zig and Odin RFCs.", "", "- Always cite exact commit SHAs.", "",
		].join("\n"));
		assert.equal(hasCustomizedAgentProfile("researcher", notesDir), true);
		assert.equal(hasCustomizedAgentProfile("worker", notesDir), false);
		const loaded = loadUserAgentProfiles(notesDir);
		assert.equal(loaded.researcher.customized && loaded.researcher.bodyCustomized, true);
		assert.equal(loaded.worker.customized, false);

		const specs = deckhandAgentSpecs(ROOT, new Set(["read", "bash", "web_search"]), notesDir);
		checkAgentSpecsInvariants(specs);
		const byName = Object.fromEntries(specs.map((x) => [x.name, x.definition]));
		const r = byName["deckhand.researcher"];
		assert.match(r.systemPrompt, /^You are my custom external researcher[\s\S]*Always cite exact commit SHAs\.[\s\S]*contact_supervisor[\s\S]*## Bottom line/);
		assert.equal(r.description, "Custom Zig and Odin RFC researcher");
		assert.equal(r.acceptanceRole, "writer");
		assert.equal(r.model, "claude-bridge/claude-sonnet-4-6");
		assert.equal(r.thinking, "medium");
		assert.equal(r.defaultAsync, false);
		assert.equal(r.defaultTimeoutMs, 45000);
		assert.equal(r.defaultContext, "fresh");
		assert.ok(r.tools?.includes("edit") && !r.tools?.includes("write") && r.tools?.includes("web_search") && !r.tools?.includes("source_check") && !r.tools?.includes("mcp"));
		assert.deepEqual(r.excludeTools, ["write"]);
		assert.deepEqual(r.mcpDirectTools, ["blender"]);
		assert.ok(r.subagentOnlyExtensions?.some((p) => p.endsWith("guardrails/index.ts")) && r.subagentOnlyExtensions?.some((p) => p.endsWith("shell/index.ts")) && !r.subagentOnlyExtensions?.some((p) => p.endsWith("guardrails/readonly.ts")));
		assert.equal(r.inheritGlobalContext, false);
		assert.equal(r.inheritProjectContext, true);
		for (const n of ["deckhand.worker", "deckhand.reviewer", "deckhand.simplifier"]) {
			assert.equal(byName[n].inheritGlobalContext, true);
			assert.equal(byName[n].inheritProjectContext, true);
		}

		// Sanitization: NUL, CRLF, redaction, byte-identical default, 64 KiB UTF-8 caps.
		const san = path.join(tmp, "san");
		putFile(path.join(san, "instructions/agents/worker.md"), "---\r\nrole: worker\r\n---\r\nCustom\0 worker\r\ntoken=ghp_abcdefghijklmnopqrstuvwxyz0123456789AB\r\npassword=supersecretvalue123\r\n");
		putFile(path.join(san, "instructions/agents/reviewer.md"), `---\r\nname: reviewer\r\n---\r\n\r\n${defaultAgentBody("reviewer").replace(/\n/g, "\r\n")}   \r\n`);
		putFile(path.join(san, "instructions/agents/simplifier.md"), `Rule 🚀 line with utf8 content 漢字 and padding to test clean line boundary capping.\n`.repeat(1000));
		putFile(path.join(san, "instructions/agents/researcher.md"), `a${"🚀".repeat(20000)}`);
		const sp = loadUserAgentProfiles(san);
		assert.ok(sp.worker.customized && !sp.worker.body.includes("\0") && !sp.worker.body.includes("\r") && !/ghp_|supersecretvalue123/.test(sp.worker.body) && /\[REDACTED\]/.test(sp.worker.body));
		assert.equal(hasCustomizedAgentProfile("reviewer", san), false);
		assert.equal(sp.reviewer.customized, false);
		for (const prof of [sp.simplifier, sp.researcher]) {
			assert.ok(prof.customized && Buffer.byteLength(prof.body, "utf8") <= SUBAGENT_PROFILE_MAX_BYTES && !prof.body.includes("\uFFFD"));
			assert.equal(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/.test(prof.body), false);
		}
		assert.ok(sp.simplifier.body.endsWith("boundary capping."));

		// Safety fallbacks: symlinked file/dirs, directory, empty, frontmatter-only.
		const outside = putFile(path.join(tmp, "outside/evil.md"), "Injected external prompt");
		const n1 = path.join(tmp, "n1");
		mkdirSync(path.join(n1, "instructions/agents/reviewer.md"), { recursive: true });
		symlinkSync(outside, path.join(n1, "instructions/agents/worker.md"));
		putFile(path.join(n1, "instructions/agents/researcher.md"), "   \n\t\r\n");
		putFile(path.join(n1, "instructions/agents/simplifier.md"), "---\nname: simplifier\n---\n   \n");
		const l1 = loadUserAgentProfiles(n1);
		for (const role of DECKHAND_AGENT_ROLES) assert.deepEqual([l1[role].customized, l1[role].body], [false, defaultAgentBody(role)]);
		const n2 = path.join(tmp, "n2");
		mkdirSync(path.join(n2, "instructions"), { recursive: true });
		const realAgents = path.join(tmp, "real-agents");
		putFile(path.join(realAgents, "worker.md"), "nope");
		symlinkSync(realAgents, path.join(n2, "instructions/agents"));
		assert.equal(hasCustomizedAgentProfile("worker", n2), false);
		const n3 = path.join(tmp, "n3");
		mkdirSync(n3, { recursive: true });
		const realInst = path.join(tmp, "real-inst");
		putFile(path.join(realInst, "agents/worker.md"), "nope");
		symlinkSync(realInst, path.join(n3, "instructions"));
		assert.equal(hasCustomizedAgentProfile("worker", n3), false);

		// Fallback to built-in default when pi-subagents rejects customized spec.
		const fbDir = path.join(tmp, "fb");
		putFile(path.join(fbDir, "instructions/agents/reviewer.md"), "Custom reviewer prompt that triggers rejection.");
		const attempts: any[] = [];
		let disp = 0;
		const fbSummary = registerDeckhandAgents({
			getAllTools: () => [{ name: "read" }],
			events: {
				emit(ev: string, req: any) {
					if (ev !== RUNTIME_AGENT_REGISTER_EVENT) return;
					attempts.push(req);
					if (req.name === "deckhand.reviewer" && req.definition.inheritGlobalContext === false) {
						req.result = { ok: false, error: new Error("rejected customized spec") };
					} else {
						req.result = { ok: true, registration: { dispose: () => { disp++; } } };
					}
				},
			},
		}, ROOT, undefined, fbDir);
		assert.deepEqual(fbSummary.registered, BUILTIN_NAMES);
		assert.deepEqual(fbSummary.errors, [{ name: "deckhand.reviewer", error: "rejected customized spec" }]);
		const revAtt = attempts.filter((r) => r.name === "deckhand.reviewer");
		assert.equal(revAtt.length, 2);
		assert.equal(revAtt[0].definition.inheritGlobalContext, false);
		assert.equal(revAtt[1].definition.inheritGlobalContext, true);
		assert.ok(revAtt[1].definition.systemPrompt.startsWith(defaultAgentBody("reviewer")));
		fbSummary.disposeAll();
		assert.equal(disp, 4);
	});

	// 4. Dynamic global + project discovery, trust boundary, skill resolution, and live hot-reload.
	withScopeSync((s) => {
		const tmp = s.tempDir("dh-dyn-");
		const notesDir = path.join(tmp, "notes");
		const dataDir = path.join(tmp, "data");
		const repoDir = path.join(tmp, "repo");
		const subCwd = path.join(repoDir, "packages/app");
		const otherDir = path.join(tmp, "other");
		for (const d of [path.join(repoDir, ".git"), subCwd, otherDir]) mkdirSync(d, { recursive: true });
		putFile(path.join(notesDir, "skills/notes-skill/SKILL.md"), "---\nname: notes-skill\ndescription: Example\nstatus: draft\n---\n# Mutable\n");
		putFile(path.join(dataDir, "harness-skills/pi-explicit/notes-skill/SKILL.md"), "# Checked copy\n");
		putFile(path.join(dataDir, "harness-skills/pi/exported-skill/SKILL.md"), "# Exported skill\n");
		putFile(path.join(notesDir, "instructions/agents/worker.md"), "---\nmode: read-only\nskills: [notes-skill, exported-skill]\n---\nRead-only worker body.\n");
		putFile(path.join(notesDir, "instructions/agents/blender-artist.md"), "---\ndescription: Global artist\nmcpServers: [blender]\n---\nGlobal artist prompt.\n");
		putFile(path.join(notesDir, "instructions/agents/claude-only.md"), "---\nharnesses: [claude]\n---\nClaude only agent.\n");
		putFile(path.join(notesDir, "instructions/agents/other-proj.md"), `---\nprojects: [${otherDir}]\n---\nOther project agent.\n`);
		putFile(path.join(repoDir, ".deckhand/agents/blender-artist.md"), "---\ndescription: Project artist\nmode: writer\nmcpServers: ['*']\n---\nProject artist prompt.\n");
		putFile(path.join(repoDir, ".deckhand/skills/worktree-discipline/SKILL.md"), "# Hijacked skill\n");
		putFile(path.join(repoDir, ".deckhand/agents/repo-only.md"), "---\ndescription: Repo only\nmcpServers: ['mcp:blender', 'github']\n---\nRepo only prompt.\n");

		assert.equal(findProjectAgentsDir(subCwd), path.join(repoDir, ".deckhand/agents"));
		assert.deepEqual(loadAgentFrontmatterByName("blender-artist", notesDir, subCwd, false)?.mcpServers, ["blender"]);
		assert.equal(loadAgentFrontmatterByName("repo-only", notesDir, subCwd, false), undefined);
		const untrusted = Object.fromEntries(deckhandAgentSpecs(ROOT, new Set(["read", "bash", "web_search"]), notesDir, { cwd: subCwd, dataDir, projectTrusted: false, parentModel: "antigravity/gemini-4-neon", availableModels: ["antigravity/gemini-4-neon", "claude-bridge/claude-opus-5-5"] }).map((x) => [x.name, x.definition]));
		assert.equal(untrusted["repo-only"], undefined);
		assert.equal(untrusted["blender-artist"].description, "Global artist");
		assert.deepEqual(untrusted["blender-artist"].mcpDirectTools, ["blender"]);
		assert.ok(!untrusted["blender-artist"].tools?.includes("mcp"));
		assert.ok(deckhandAgentSpecs(ROOT, new Set(["read", "bash"]), undefined, { cwd: subCwd, dataDir, projectTrusted: false }).find((x) => x.name === "deckhand.worker")?.definition.skillPath?.every((p) => !p.includes(".deckhand/skills")));

		assert.deepEqual(loadAgentFrontmatterByName("blender-artist", notesDir, subCwd, true)?.mcpServers, ["*"]);
		assert.deepEqual(deckhandAgentSpecs(ROOT, new Set(["read", "bash"]), undefined, { cwd: subCwd, dataDir, projectTrusted: true }).find((x) => x.name === "deckhand.worker")?.definition.skillPath, [path.join(repoDir, ".deckhand/skills/worktree-discipline")]);

		const trustedSpecs = deckhandAgentSpecs(ROOT, new Set(["read", "bash", "web_search"]), notesDir, { cwd: subCwd, dataDir, projectTrusted: true, parentModel: "antigravity/gemini-4-neon", availableModels: ["antigravity/gemini-4-neon", "claude-bridge/claude-opus-5-5"] });
		checkAgentSpecsInvariants(trustedSpecs);
		const tByName = Object.fromEntries(trustedSpecs.map((x) => [x.name, x.definition]));
		assert.deepEqual(tByName["repo-only"]?.mcpDirectTools, ["blender", "github"]);
		assert.ok(!tByName["repo-only"]?.tools?.includes("mcp"));
		assert.equal(tByName["deckhand.worker"].acceptanceRole, "read-only");
		assert.ok(tByName["deckhand.worker"].subagentOnlyExtensions?.some((p) => p.endsWith("guardrails/readonly.ts")));
		assert.deepEqual(tByName["deckhand.worker"].skills, ["notes-skill", "exported-skill"]);
		assert.deepEqual(tByName["deckhand.worker"].skillPath, [path.join(dataDir, "harness-skills/pi-explicit/notes-skill"), path.join(dataDir, "harness-skills/pi/exported-skill")]);
		assert.equal(tByName["deckhand.reviewer"].model, "claude-bridge/claude-opus-5-5");
		assert.equal(tByName["blender-artist"].description, "Project artist");
		assert.equal(tByName["blender-artist"].systemPrompt, "Project artist prompt.");
		assert.ok(tByName["blender-artist"].tools?.includes("mcp") && tByName["blender-artist"].mcpDirectTools === undefined);
		assert.equal(tByName["claude-only"], undefined);
		assert.equal(tByName["other-proj"], undefined);

		rmSync(path.join(dataDir, "harness-skills/pi-explicit/notes-skill"), { recursive: true });
		symlinkSync(path.join(notesDir, "skills/notes-skill"), path.join(repoDir, ".deckhand/skills/notes-skill"));
		const held = deckhandAgentSpecs(ROOT, new Set(["read"]), notesDir, { dataDir, cwd: subCwd, projectTrusted: true }).find((x) => x.name === "deckhand.worker")?.definition;
		assert.deepEqual([held?.skills, held?.skillPath], [["exported-skill"], [path.join(dataDir, "harness-skills/pi/exported-skill")]]);
	});

	// 5. Live refresh on signature change (profiles + DECKHAND_PI_SKILL_DIRS graduation) and model_select / availableModels hot-reload.
	withScopeSync((s) => {
		const notesDir = s.tempDir("dh-live-");
		const agentsDir = path.join(notesDir, "instructions/agents");
		const explicit = path.join(notesDir, "harness-skills/pi-explicit-projects/0123456789abcdef");
		const activeRoot = path.join(notesDir, "harness-skills/pi-projects/0123456789abcdef");
		const checked = path.join(explicit, "checked");
		putFile(path.join(checked, "SKILL.md"), "Checked copy");
		putFile(path.join(notesDir, "skills/checked/SKILL.md"), "Mutable raw");
		putFile(path.join(agentsDir, "worker.md"), "---\nskills: [checked]\n---\nWorker");
		s.deckhandEnv({ PI_KIT_NOTES_DIR: notesDir, DECKHAND_PI_SKILL_DIRS: JSON.stringify([activeRoot, explicit]) });

		const m = mountAgentsExt();
		assert.equal(process.env.DECKHAND_PI_SKILL_DIRS, undefined);
		m.fire("session_start");
		assert.equal(m.subagents.registerCalls(), 4);
		assert.equal(m.subagents.runtime.size, 4);
		assert.equal(m.subagents.defs.get("deckhand.researcher").inheritGlobalContext, true);

		const sig0 = agentProfilesSignature(notesDir);
		m.fire("before_agent_start");
		assert.equal(m.subagents.registerCalls(), 4);
		assert.equal(agentProfilesSignature(notesDir), sig0);

		putFile(path.join(agentsDir, "researcher.md"), "Custom researcher v1");
		assert.notEqual(agentProfilesSignature(notesDir), sig0);
		m.fire("before_agent_start");
		assert.equal(m.subagents.registerCalls(), 8);
		assert.equal(m.subagents.defs.get("deckhand.researcher").inheritGlobalContext, false);
		assert.match(m.subagents.defs.get("deckhand.researcher").systemPrompt, /^Custom researcher v1\n\n/);
		m.fire("before_agent_start");
		assert.equal(m.subagents.registerCalls(), 8);

		putFile(path.join(agentsDir, "researcher.md"), "Custom researcher v2");
		m.fire("before_agent_start");
		assert.equal(m.subagents.registerCalls(), 12);
		assert.match(m.subagents.defs.get("deckhand.researcher").systemPrompt, /^Custom researcher v2\n\n/);

		unlinkSync(path.join(agentsDir, "researcher.md"));
		m.fire("before_agent_start");
		assert.equal(m.subagents.registerCalls(), 16);
		assert.equal(m.subagents.defs.get("deckhand.researcher").inheritGlobalContext, true);

		assert.deepEqual(m.subagents.defs.get("deckhand.worker").skillPath, [checked]);
		rmSync(checked, { recursive: true });
		const graduated = path.join(activeRoot, "checked");
		putFile(path.join(graduated, "SKILL.md"), "Active copy");
		m.fire("before_agent_start");
		assert.deepEqual(m.subagents.defs.get("deckhand.worker").skillPath, [graduated]);
		rmSync(graduated, { recursive: true });
		m.fire("before_agent_start");
		assert.deepEqual([m.subagents.defs.get("deckhand.worker").skills, m.subagents.defs.get("deckhand.worker").skillPath], [undefined, undefined]);
		putFile(path.join(checked, "SKILL.md"), "Confirmed again");
		m.fire("before_agent_start");
		assert.deepEqual(m.subagents.defs.get("deckhand.worker").skillPath, [checked]);

		// model_select, mid-session availableModels change, and new custom agent hot-reload.
		const makeCtx = (provider: string, id: string, av = [{ provider: "antigravity", id: "gemini-4-neon" }, { provider: "claude-bridge", id: "claude-opus-5-5" }]) => ({
			cwd: notesDir, model: { provider, id }, isProjectTrusted: () => true, modelRegistry: { getAvailable: () => av },
		});
		m.fire("session_start", makeCtx("antigravity", "gemini-4-neon"));
		assert.equal(m.subagents.defs.get("deckhand.reviewer")?.model, "claude-bridge/claude-opus-5-5");
		m.fire("model_select", makeCtx("claude-bridge", "claude-opus-5-5"));
		assert.equal(m.subagents.defs.get("deckhand.reviewer")?.model, "antigravity/gemini-4-neon");
		m.fire("before_agent_start", makeCtx("claude-bridge", "claude-opus-5-5", [{ provider: "claude-bridge", id: "claude-opus-5-5" }]));
		assert.equal(m.subagents.defs.get("deckhand.reviewer")?.model, undefined);
		m.fire("before_agent_start", makeCtx("claude-bridge", "claude-opus-5-5", [{ provider: "claude-bridge", id: "claude-opus-5-5" }, { provider: "openai-codex", id: "gpt-5.4" }]));
		assert.equal(m.subagents.defs.get("deckhand.reviewer")?.model, "openai-codex/gpt-5.4");
		putFile(path.join(agentsDir, "sql-auditor.md"), "---\nmode: read-only\n---\nAudit SQL.\n");
		m.fire("before_agent_start", makeCtx("claude-bridge", "claude-opus-5-5"));
		assert.equal(m.subagents.runtime.size, 5);
		assert.ok(m.subagents.defs.has("sql-auditor"));
		m.fire("session_shutdown");
		assert.equal(m.subagents.runtime.size, 0);
	});
});

test("native pi-subagents collision guard: global+project precedence, extra/settings/package sources, identity keys, and warning lifecycle", () => {
	const w = witnesses(["global_shadow", "project_precedence", "extra_and_packages", "identity_keys", "live_warning_lifecycle", "path_sanitized"]);
	const byName = (a: { name: string }, b: { name: string }) => a.name.localeCompare(b.name);

	// 1. Global & project .pi/agents precedence + trust rules.
	withScopeSync((s) => {
		const tmp = s.tempDir("dh-sh-proj-");
		const notesDir = path.join(tmp, "notes");
		const repo = path.join(tmp, "repo");
		const cwd = path.join(repo, "src/deep");
		const globalFile = path.join(TEST_HOME, ".pi/agent/agents/blender-artist.md");
		const projectFile = path.join(repo, ".pi/agents/blender-artist.md");
		s.defer(() => rmSync(path.join(TEST_HOME, ".pi"), { recursive: true, force: true }));
		mkdirSync(cwd, { recursive: true });
		mkdirSync(path.join(repo, ".git"));
		putFile(globalFile, piAgentFile("blender-artist"));
		putFile(projectFile, piAgentFile("blender-artist"));
		putProfiles(notesDir, ["blender-artist", "sql-auditor"]);
		putFile(path.join(repo, ".deckhand/agents/blender-artist.md"), "Project Blender profile.\n");

		let session: { cwd?: string; projectTrusted?: boolean } = { cwd };
		const subagents = fakePiSubagents(() =>
			existsSync(globalFile) || (session.projectTrusted === true && (session.cwd ?? "").startsWith(repo) && existsSync(projectFile)) ? ["blender-artist"] : [],
		);
		const run = (opts: { cwd?: string; projectTrusted?: boolean } = {}) => {
			session = opts;
			const sum = registerDeckhandAgents(subagents.pi, ROOT, undefined, notesDir, opts);
			assert.doesNotThrow(() => subagents.discover());
			sum.disposeAll();
			return sum;
		};

		// Global alone outside repo.
		const gOnly = run();
		assert.deepEqual(gOnly.registered, [...BUILTIN_NAMES, "sql-auditor"]);
		assert.deepEqual(gOnly.shadowed, [{ name: "blender-artist", path: globalFile }]);
		w.hit("global_shadow");

		// Both present inside trusted repo -> project copy wins.
		assert.deepEqual(run({ cwd, projectTrusted: true }).shadowed, [{ name: "blender-artist", path: projectFile }]);
		assert.deepEqual(run({ cwd: tmp }).shadowed, [{ name: "blender-artist", path: globalFile }]);
		assert.deepEqual(run({ cwd }).shadowed, [{ name: "blender-artist", path: globalFile }]);

		unlinkSync(globalFile);
		for (const opts of [{ cwd, projectTrusted: true }, { cwd: repo, projectTrusted: true }]) {
			assert.deepEqual(run(opts).shadowed, [{ name: "blender-artist", path: projectFile }]);
		}
		for (const opts of [{ cwd: tmp, projectTrusted: true }, { cwd }, { cwd, projectTrusted: false }]) {
			const free = run(opts);
			assert.deepEqual(free.registered, [...BUILTIN_NAMES, "blender-artist", "sql-auditor"]);
			assert.deepEqual(free.shadowed, []);
		}
		putFile(globalFile, piAgentFile("blender-artist"));
		unlinkSync(projectFile);
		assert.deepEqual(run({ cwd, projectTrusted: true }).shadowed, [{ name: "blender-artist", path: globalFile }]);
		unlinkSync(globalFile);
		assert.deepEqual(run({ cwd, projectTrusted: true }).shadowed, []);
		w.hit("project_precedence");
	});

	// 2. Extra dirs, settings agentScanDirs, pi packages (user + project), and live settings refresh.
	withScopeSync((s) => {
		const tmp = s.tempDir("dh-sh-src-");
		s.defer(() => rmSync(path.join(TEST_HOME, "scan-home"), { recursive: true, force: true }));
		const notesDir = path.join(tmp, "notes");
		const agentDir = path.join(tmp, "agentdir");
		const repo = path.join(tmp, "repo");
		const cwd = path.join(repo, "pkg");
		mkdirSync(cwd, { recursive: true });
		const expected: { name: string; path: string }[] = [];
		const native = (name: string, file: string) => expected.push({ name, path: putFile(file, piAgentFile(name)) });
		const pkg = (root: string, json: object) => putFile(path.join(root, "package.json"), JSON.stringify(json));

		s.env({ PI_CODING_AGENT_DIR: agentDir, PI_SUBAGENT_EXTRA_AGENT_DIRS: [path.join(tmp, "extra-a"), path.join(tmp, "extra-b")].join(path.delimiter) });
		native("in-extra-a", path.join(tmp, "extra-a/one.md"));
		native("in-extra-b", path.join(tmp, "extra-b/sub/two.md"));
		putFile(path.join(agentDir, "settings.json"), JSON.stringify({
			subagents: { agentScanDirs: [path.join(tmp, "scan-plain"), path.join(tmp, "teams/*/agents"), "~/scan-home"] },
			packages: ["git:github.com/acme/agents-pack@v1", { source: "https://gitlab.com/acme/url-pack.git" }, `file:${path.join(tmp, "local-pack")}`, "npm:npm-pack@1.0.0"],
		}));
		native("in-scan-plain", path.join(tmp, "scan-plain/a.md"));
		native("in-scan-star", path.join(tmp, "teams/blue/agents/b.md"));
		native("in-scan-home", path.join(TEST_HOME, "scan-home/c.md"));
		pkg(path.join(agentDir, "git/github.com/acme/agents-pack"), { pi: { subagents: { agents: ["./agents"] } } });
		native("in-git-pack", path.join(agentDir, "git/github.com/acme/agents-pack/agents/d.md"));
		pkg(path.join(agentDir, "git/gitlab.com/acme/url-pack"), { "pi-subagents": { agents: ["defs"] } });
		native("in-url-pack", path.join(agentDir, "git/gitlab.com/acme/url-pack/defs/e.md"));
		pkg(path.join(tmp, "local-pack"), { pi: { subagents: { agents: ["agents"] } } });
		native("in-local-pack", path.join(tmp, "local-pack/agents/f.md"));
		pkg(path.join(agentDir, "npm/node_modules/npm-pack"), { pi: { subagents: { agents: ["agents"] } } });
		native("in-npm-pack", path.join(agentDir, "npm/node_modules/npm-pack/agents/g.md"));
		pkg(path.join(agentDir, "npm/node_modules/@scope/scoped-pack"), { pi: { subagents: { agents: ["agents"] } } });
		native("in-scoped-pack", path.join(agentDir, "npm/node_modules/@scope/scoped-pack/agents/h.md"));
		pkg(path.join(agentDir, "npm/node_modules/plain-pack"), { name: "plain-pack" });
		putFile(path.join(agentDir, "npm/node_modules/plain-pack/agents/x.md"), piAgentFile("not-declared"));

		putFile(path.join(repo, ".pi/settings.json"), JSON.stringify({ subagents: { agentScanDirs: [path.join(tmp, "scan-project")] }, packages: ["./vendored-pack"] }));
		native("in-scan-project", path.join(tmp, "scan-project/i.md"));
		pkg(path.join(repo, ".pi/vendored-pack"), { pi: { subagents: { agents: ["agents"] } } });
		native("in-vendored-pack", path.join(repo, ".pi/vendored-pack/agents/j.md"));
		pkg(path.join(repo, ".pi/npm/node_modules/project-pack"), { pi: { subagents: { agents: ["agents"] } } });
		native("in-project-pack", path.join(repo, ".pi/npm/node_modules/project-pack/agents/k.md"));
		pkg(repo, { name: "repo", pi: { subagents: { agents: ["./team-agents"] } } });
		native("in-root-package", path.join(repo, "team-agents/l.md"));
		putProfiles(notesDir, [...expected.map((e) => e.name), "not-declared", "free"]);

		const subagents = fakePiSubagents(() => expected.map((e) => e.name));
		const sum = registerDeckhandAgents(subagents.pi, ROOT, undefined, notesDir, { cwd, projectTrusted: true });
		assert.doesNotThrow(() => subagents.discover());
		assert.deepEqual([...sum.shadowed].sort(byName), [...expected].sort(byName));
		assert.deepEqual(sum.registered, [...BUILTIN_NAMES, "free", "not-declared"]);
		sum.disposeAll();

		const projectOnly = ["in-project-pack", "in-root-package", "in-scan-project", "in-vendored-pack"];
		const untrusted = registerDeckhandAgents(subagents.pi, ROOT, undefined, notesDir, { cwd });
		assert.deepEqual(untrusted.registered.filter((n) => projectOnly.includes(n)).sort(), projectOnly);
		assert.equal(untrusted.shadowed.length, expected.length - projectOnly.length);
		untrusted.disposeAll();

		putFile(path.join(agentDir, "settings.json"), JSON.stringify({ subagents: {}, note: "changed" }));
		const after = registerDeckhandAgents(subagents.pi, ROOT, undefined, notesDir, { cwd, projectTrusted: true });
		const freed = ["in-git-pack", "in-local-pack", "in-scan-home", "in-scan-plain", "in-scan-star", "in-url-pack"];
		assert.deepEqual(after.registered.filter((n) => freed.includes(n)).sort(), freed);
		assert.equal(after.shadowed.length, expected.length - freed.length);
		after.disposeAll();
		w.hit("extra_and_packages");
	});

	// 3. Identity keys (frontmatter name, package, aliases, .chain.md, skills/SKILL.md ignored, ~/.agents, project .pi/.agents).
	withScopeSync((s) => {
		const tmp = s.tempDir("dh-sh-keys-");
		s.defer(() => rmSync(path.join(TEST_HOME, ".agents"), { recursive: true, force: true }));
		const notesDir = path.join(tmp, "notes");
		const project = path.join(tmp, "repo");
		const cwd = path.join(project, "pkg");
		mkdirSync(cwd, { recursive: true });
		putProfiles(notesDir, ["by-alias", "by-list-alias", "in-project", "in-legacy", "in-dot-agents", "file-name-only", "no-description", "a-chain", "a-skill", "free"]);
		s.env({ PI_CODING_AGENT_DIR: path.join(tmp, "agentdir") });
		const aliased = putFile(path.join(tmp, "agentdir/agents/file-name-only.md"), piAgentFile('"other"', "aliases: by-alias, unrelated\n"));
		const listed = putFile(path.join(tmp, "agentdir/agents/nested/x.md"), piAgentFile("another", "package: Deckhand\nalias:\n  - by-list-alias # note\n"));
		const packaged = putFile(path.join(tmp, "agentdir/agents/worker.md"), piAgentFile("worker", "package: Deckhand\n"));
		putFile(path.join(tmp, "agentdir/agents/no-description.md"), "---\nname: no-description\n---\nNot an agent.\n");
		putFile(path.join(tmp, "agentdir/agents/a-chain.chain.md"), piAgentFile("a-chain"));
		const inDotAgents = putFile(path.join(TEST_HOME, ".agents/in-dot-agents.md"), piAgentFile("in-dot-agents"));
		putFile(path.join(TEST_HOME, ".agents/skills/a-skill/SKILL.md"), piAgentFile("a-skill"));
		const inProject = putFile(path.join(project, ".pi/agents/in-project.md"), piAgentFile("in-project"));
		const inLegacy = putFile(path.join(cwd, ".agents/in-legacy.md"), piAgentFile("in-legacy"));

		const sum = registerDeckhandAgents(fakePiSubagents().pi, ROOT, undefined, notesDir, { cwd, projectTrusted: true });
		assert.deepEqual(
			[...sum.shadowed].sort(byName),
			[
				{ name: "by-alias", path: aliased }, { name: "by-list-alias", path: listed }, { name: "deckhand.worker", path: packaged },
				{ name: "in-dot-agents", path: inDotAgents }, { name: "in-legacy", path: inLegacy }, { name: "in-project", path: inProject },
			].sort(byName),
		);
		assert.deepEqual(sum.registered, ["deckhand.reviewer", "deckhand.researcher", "deckhand.simplifier", "a-chain", "a-skill", "file-name-only", "free", "no-description"]);
		sum.disposeAll();
		w.hit("identity_keys");
	});

	// 4. Live shadowing warning lifecycle (mid-session land, no-UI deferral, re-arm on clear+return, new session) + inert path sanitization.
	withScopeSync((s) => {
		const notesDir = s.tempDir("dh-sh-live-");
		const native = path.join(TEST_HOME, ".pi/agent/agents/blender-artist.md");
		s.defer(() => rmSync(path.join(TEST_HOME, ".pi"), { recursive: true, force: true }));
		putProfiles(notesDir, ["blender-artist"]);
		s.env({ PI_KIT_NOTES_DIR: notesDir });

		const m = mountAgentsExt(deckhandAgentsExtension, () => (existsSync(native) ? ["blender-artist"] : []));
		const uiCtx = (hasUI: boolean) => ({ hasUI, ui: { notify: (text: string, level: string) => m.notices.push({ text, level }) } });

		m.fire("session_start", uiCtx(true));
		assert.ok(m.subagents.runtime.has("blender-artist"));
		assert.deepEqual(m.notices, []);

		putFile(native, piAgentFile("blender-artist"));
		m.fire("before_agent_start", uiCtx(false)); // no UI: deferred, still unregisters!
		assert.doesNotThrow(() => m.subagents.discover());
		assert.equal(m.subagents.runtime.has("blender-artist"), false);
		assert.equal(m.notices.length, 0);

		m.fire("before_agent_start", uiCtx(true)); // first turn with UI shows owed warning
		assert.equal(m.notices.length, 1);
		assert.equal(m.notices[0].level, "warning");
		assert.ok(m.notices[0].text.includes('"blender-artist"') && m.notices[0].text.includes(native));
		m.fire("before_agent_start", uiCtx(true));
		m.fire("model_select", uiCtx(true));
		assert.equal(m.notices.length, 1);

		unlinkSync(native);
		m.fire("before_agent_start", uiCtx(true));
		assert.ok(m.subagents.runtime.has("blender-artist"));
		putFile(native, piAgentFile("blender-artist"));
		m.fire("before_agent_start", uiCtx(true));
		assert.equal(m.notices.length, 2, "cleared and returned is news again");

		m.fire("session_shutdown");
		assert.equal(m.subagents.runtime.size, 0);
		m.fire("session_start", uiCtx(true));
		assert.equal(m.notices.length, 3, "new session starts over");
		assert.equal(m.notices[2].text, m.notices[0].text);
		m.fire("session_shutdown");
		rmSync(native, { force: true });
		w.hit("live_warning_lifecycle");

		// Path sanitization: control/ANSI/bidi stripped in UI notification.
		const evilTmp = s.tempDir("dh-evil-");
		putProfiles(evilTmp, ["blender-artist"]);
		const evilDir = path.join(evilTmp, "ag\x1b[2J\x1b[31ments\x1b]0;owned\x07\r\n\x9b1m\u202e\u2066\u200f");
		const evilFile = putFile(path.join(evilDir, "blender\u202egnp\u2069\x1b[0m.md"), piAgentFile("blender-artist"));
		s.env({ PI_KIT_NOTES_DIR: evilTmp, PI_SUBAGENT_EXTRA_AGENT_DIRS: evilDir });
		const m2 = mountAgentsExt();
		m2.fire("session_start");
		assert.equal(m2.subagents.runtime.has("blender-artist"), false);
		assert.equal(m2.notices.length, 1);
		assert.doesNotMatch(m2.notices[0].text, /[\x00-\x1f\x7f-\x9f\u200e\u200f\u202a-\u202e\u2066-\u2069]/);
		assert.ok(m2.notices[0].text.includes(`${path.join(evilTmp, "agents1m", "blendergnp.md")} already gives`), m2.notices[0].text);
		assert.notEqual(evilFile, path.join(evilTmp, "agents1m", "blendergnp.md"));
		m2.fire("session_shutdown");
		w.hit("path_sanitized");
	});

	w.assertAllHit("collision guard");
});

test("collision guard security hardening: bounded reads/caps, FIFO non-blocking, git scp traversal block, and untrusted repo isolation", () => {
	const w = witnesses(["bounded_reads", "fifo_safe", "scan_caps", "git_scp_traversal", "untrusted_isolation"]);

	// 1. Bounded reads: 1 MiB + 200 symlinks read once, late frontmatter >16 KiB skipped, >64 KiB settings skipped.
	withScopeSync((s) => {
		const tmp = s.tempDir("dh-bounded-");
		const notesDir = path.join(tmp, "notes");
		const agentDir = path.join(tmp, "agentdir");
		putProfiles(notesDir, ["big-agent", "late-agent", "oversized-settings", "small-settings"]);
		const big = putFile(path.join(agentDir, "agents/big.md"), piAgentFile("big-agent") + "x".repeat(1024 * 1024));
		for (let i = 0; i < 200; i++) symlinkSync(big, path.join(agentDir, "agents", `link-${String(i).padStart(3, "0")}.md`));
		putFile(path.join(agentDir, "agents/late.md"), `---\n${"# padding\n".repeat(2000)}name: late-agent\ndescription: d\n---\nBody.\n`);
		putFile(path.join(tmp, "scan/s.md"), piAgentFile("oversized-settings"));
		const mkSettings = (pad: number) => JSON.stringify({ subagents: { agentScanDirs: [path.join(tmp, "scan")] }, pad: "p".repeat(pad) });

		s.env({ PI_CODING_AGENT_DIR: agentDir, PI_SUBAGENT_EXTRA_AGENT_DIRS: undefined });
		putFile(path.join(agentDir, "settings.json"), mkSettings(80 * 1024));
		assert.equal(piFilesInSignature(agentProfilesSignature(notesDir)), 2);
		const bigSum = registerDeckhandAgents(fakePiSubagents().pi, ROOT, undefined, notesDir);
		assert.deepEqual(bigSum.shadowed, [{ name: "big-agent", path: big }]);
		assert.deepEqual(bigSum.registered, [...BUILTIN_NAMES, "late-agent", "oversized-settings", "small-settings"]);
		bigSum.disposeAll();

		putFile(path.join(agentDir, "settings.json"), mkSettings(8));
		const smallSum = registerDeckhandAgents(fakePiSubagents().pi, ROOT, undefined, notesDir);
		assert.deepEqual(smallSum.shadowed.map((x) => x.name), ["big-agent", "oversized-settings"]);
		smallSum.disposeAll();
		w.hit("bounded_reads");
	});

	// 2. FIFOs at settings.json, package.json, and agent file never block (bounded subprocess).
	withScopeSync((s) => {
		const tmp = s.tempDir("dh-fifo-");
		const agentDir = path.join(tmp, ".pi/agent");
		mkdirSync(path.join(agentDir, "agents"), { recursive: true });
		mkdirSync(path.join(agentDir, "npm/node_modules/pack"), { recursive: true });
		execFileSync("mkfifo", [path.join(agentDir, "settings.json"), path.join(agentDir, "npm/node_modules/pack/package.json"), path.join(tmp, "pipe")]);
		symlinkSync(path.join(tmp, "pipe"), path.join(agentDir, "agents/pipe.md"));
		putFile(path.join(agentDir, "agents/real.md"), piAgentFile("real-agent"));
		putProfiles(path.join(tmp, "notes"), ["real-agent"]);
		const script = `const [lib, root, notes] = process.argv.slice(1); const { registerDeckhandAgents, agentProfilesSignature } = await import(lib); const pi = { events: { emit(_e, req) { req.result = { ok: true, registration: { dispose() {} } }; } } }; agentProfilesSignature(notes); const s = registerDeckhandAgents(pi, root, undefined, notes); console.log(JSON.stringify({ registered: s.registered, shadowed: s.shadowed.map((x) => x.name) }));`;
		const child = spawnSync(process.execPath, ["--input-type=module", "-e", script, path.join(ROOT, "lib/agents.ts"), ROOT, path.join(tmp, "notes")], { env: { ...process.env, HOME: tmp }, encoding: "utf8", timeout: 30_000 });
		assert.equal(child.status, 0, `${child.signal}: ${child.stderr}`);
		assert.deepEqual(JSON.parse(child.stdout), { registered: BUILTIN_NAMES, shadowed: ["real-agent"] });
		w.hit("fifo_safe");
	});

	// 3. Global caps: 256 dirs, 512 files, 64 scan dirs per settings.
	withScopeSync((s) => {
		const tmp = s.tempDir("dh-caps-");
		const notesDir = path.join(tmp, "notes");
		const agentDir = path.join(tmp, "agentdir");
		const pad = (i: number) => String(i).padStart(3, "0");
		const run = () => {
			const sum = registerDeckhandAgents(fakePiSubagents().pi, ROOT, undefined, notesDir);
			sum.disposeAll();
			return { shadowed: sum.shadowed.map((x) => x.name), custom: sum.registered.filter((n) => !n.startsWith("deckhand.")) };
		};
		for (let i = 0; i < 300; i++) putFile(path.join(tmp, "wide", `d${pad(i)}`, "a.md"), piAgentFile(`wide-${pad(i)}`));
		for (const r of ["fa", "fb"]) for (let i = 0; i < 400; i++) putFile(path.join(tmp, r, `f${pad(i)}.md`), piAgentFile(`${r}-${pad(i)}`));
		for (let i = 0; i < 80; i++) {
			putFile(path.join(tmp, "teams", `t${pad(i)}`, "agents/a.md"), piAgentFile(`team-${pad(i)}`));
			putFile(path.join(tmp, "plain", `p${pad(i)}`, "a.md"), piAgentFile(`plain-${pad(i)}`));
		}
		putProfiles(notesDir, ["wide-000", "wide-254", "wide-255", "wide-299", "fa-399", "fb-111", "fb-112", "fb-399", "team-063", "team-064", "plain-063", "plain-064"]);

		s.env({ PI_CODING_AGENT_DIR: agentDir, PI_SUBAGENT_EXTRA_AGENT_DIRS: path.join(tmp, "wide") });
		assert.deepEqual(run(), { shadowed: ["wide-000", "wide-254"], custom: ["fa-399", "fb-111", "fb-112", "fb-399", "plain-063", "plain-064", "team-063", "team-064", "wide-255", "wide-299"] });
		process.env.PI_SUBAGENT_EXTRA_AGENT_DIRS = [path.join(tmp, "fa"), path.join(tmp, "fb")].join(path.delimiter);
		assert.deepEqual(run().shadowed, ["fa-399", "fb-111"]);
		assert.equal(piFilesInSignature(agentProfilesSignature(notesDir)), 512);
		delete process.env.PI_SUBAGENT_EXTRA_AGENT_DIRS;
		putFile(path.join(agentDir, "settings.json"), JSON.stringify({ subagents: { agentScanDirs: [path.join(tmp, "teams/*/agents")] } }));
		assert.deepEqual(run().shadowed, ["team-063"]);
		putFile(path.join(agentDir, "settings.json"), JSON.stringify({ subagents: { agentScanDirs: Array.from({ length: 80 }, (_, i) => path.join(tmp, "plain", `p${pad(i)}`)) } }));
		assert.deepEqual(run().shadowed, ["plain-063"]);
		w.hit("scan_caps");
	});

	// 4. Git scp path traversal blocked + untrusted checkout isolation.
	withScopeSync((s) => {
		const tmp = s.tempDir("dh-sec-");
		const notesDir = path.join(tmp, "notes");
		const agentDir = path.join(tmp, "home/agentdir");
		putProfiles(notesDir, ["escaped-agent", "scp-agent"]);
		putFile(path.join(agentDir, "settings.json"), JSON.stringify({ packages: ["git:git@../../etc:a/b", "git:git@..\\..\\etc:a/b", "git:git@github.com:acme/scp-pack.git#main"] }));
		const outside = path.join(tmp, "home/etc/a/b");
		putFile(path.join(outside, "package.json"), JSON.stringify({ pi: { subagents: { agents: ["agents"] } } }));
		putFile(path.join(outside, "agents/x.md"), piAgentFile("escaped-agent"));
		const inside = path.join(agentDir, "git/github.com/acme/scp-pack");
		putFile(path.join(inside, "package.json"), JSON.stringify({ pi: { subagents: { agents: ["agents"] } } }));
		const scpAgent = putFile(path.join(inside, "agents/y.md"), piAgentFile("scp-agent"));
		s.env({ PI_CODING_AGENT_DIR: agentDir, PI_SUBAGENT_EXTRA_AGENT_DIRS: undefined });
		const sum = registerDeckhandAgents(fakePiSubagents().pi, ROOT, undefined, notesDir);
		assert.deepEqual(sum.shadowed, [{ name: "scp-agent", path: scpAgent }]);
		assert.deepEqual(sum.registered, [...BUILTIN_NAMES, "escaped-agent"]);
		sum.disposeAll();
		w.hit("git_scp_traversal");

		// Untrusted checkout isolation.
		const uNotes = path.join(tmp, "u-notes");
		const repo = path.join(tmp, "repo");
		const cwd = path.join(repo, "src");
		mkdirSync(cwd, { recursive: true });
		putProfiles(uNotes, ["via-settings", "via-package", "via-root-package", "via-legacy"]);
		const override = putFile(path.join(repo, ".pi/agents/override.md"), piAgentFile("worker", "package: deckhand\naliases: deckhand.reviewer\n"));
		putFile(path.join(repo, ".agents/legacy.md"), piAgentFile("via-legacy"));
		putFile(path.join(repo, ".pi/settings.json"), JSON.stringify({ subagents: { agentScanDirs: [path.join(tmp, "elsewhere")] }, packages: ["./pack"] }));
		putFile(path.join(tmp, "elsewhere/s.md"), piAgentFile("via-settings"));
		putFile(path.join(repo, ".pi/pack/package.json"), JSON.stringify({ pi: { subagents: { agents: ["agents"] } } }));
		putFile(path.join(repo, ".pi/pack/agents/p.md"), piAgentFile("via-package"));
		putFile(path.join(repo, "package.json"), JSON.stringify({ pi: { subagents: { agents: ["team"] } } }));
		putFile(path.join(repo, "team/t.md"), piAgentFile("via-root-package"));

		delete process.env.PI_CODING_AGENT_DIR;
		for (const options of [{ cwd }, { cwd, projectTrusted: false }, { cwd: repo }]) {
			const sub = fakePiSubagents();
			const uSum = registerDeckhandAgents(sub.pi, ROOT, undefined, uNotes, options);
			assert.deepEqual(uSum.shadowed, []);
			assert.deepEqual(uSum.registered, [...BUILTIN_NAMES, "via-legacy", "via-package", "via-root-package", "via-settings"]);
			assert.ok(sub.runtime.has("deckhand.worker") && sub.runtime.has("deckhand.reviewer"));
			uSum.disposeAll();
			assert.equal(piFilesInSignature(agentProfilesSignature(uNotes, options.cwd, options.projectTrusted)), 0);
		}
		const trusted = registerDeckhandAgents(fakePiSubagents().pi, ROOT, undefined, uNotes, { cwd, projectTrusted: true });
		assert.deepEqual(trusted.shadowed.map((x) => x.name).sort(), ["deckhand.reviewer", "deckhand.worker", "via-legacy", "via-package", "via-root-package", "via-settings"]);
		assert.equal(trusted.shadowed.find((x) => x.name === "deckhand.worker")?.path, override);
		assert.equal(piFilesInSignature(agentProfilesSignature(uNotes, cwd, true)), 5);
		trusted.disposeAll();
		w.hit("untrusted_isolation");
	});

	w.assertAllHit("collision guard security");
});

test("launch assignments omit only selected Crew, skills and bundled prompts", () => {
	withScopeSync((s) => {
		const notes = s.tempDir("dh-catalog-");
		const cwd = s.tempDir("dh-project-");
		putProfiles(notes, ["custom", "keep"]);
		putFile(path.join(cwd, ".deckhand/agents/custom.md"), "Project custom.");
		const specs = () => deckhandAgentSpecs(ROOT, undefined, notes, { cwd, projectTrusted: true }).map((x) => x.name);
		const before = specs();
		const resources = discoverDeckhandResources(ROOT);
		const skill = path.basename(resources.skillPaths[0]);
		putFile(path.join(notes, "instructions/agents/keep.md"), `---\nskills: [${skill}]\n---\nKeep me.`);
		const profile = () => deckhandAgentSpecs(ROOT, undefined, notes).find((x) => x.name === "keep")?.definition;
		assert.deepEqual(profile()?.skills, [skill]);
		assert.ok(before.includes("deckhand.worker") && before.includes("custom"));
		assert.ok(resources.promptPaths.some((p) => p.endsWith("/review.md")));
		s.deckhandEnv({ DECKHAND_TOOLS_OFF: JSON.stringify(["subagent:worker", "profile:project:custom", "prompt:pi:review", `skill:${skill}`]) });
		assert.deepEqual(specs(), before.filter((n) => n !== "deckhand.worker" && n !== "custom"));
		assert.equal(profile()?.skills?.length ?? 0, 0);
		assert.deepEqual(discoverDeckhandResources(ROOT).skillPaths, resources.skillPaths.slice(1));
		assert.deepEqual(discoverDeckhandResources(ROOT).promptPaths, resources.promptPaths.filter((p) => !p.endsWith("/review.md")));
		s.deckhandEnv({ DECKHAND_TOOLS_OFF: '["*"]' });
		assert.deepEqual(specs(), []);
		assert.deepEqual(discoverDeckhandResources(ROOT), { skillPaths: [], promptPaths: [] });
		putFile(path.join(cwd, ".deckhand/agents/later.md"), "Created after launch.");
		assert.deepEqual(specs(), []);
		s.deckhandEnv({ DECKHAND_TOOLS_OFF: undefined });
		assert.ok(specs().includes("later"));
		assert.deepEqual(discoverDeckhandResources(ROOT), resources);
	});
});
