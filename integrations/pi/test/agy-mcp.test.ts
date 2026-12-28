// Tests for the pi-tool MCP bridge, system-prompt/skills forwarding, budget planner/gateway,
// Deckhand-first / no-delegation hooks & deny lists, and per-role MCP scoping in Antigravity sessions
// (lib/agy-mcp.ts, lib/agy-mcp-stdio.mjs, lib/antigravity.ts, lib/agy.ts, lib/agy-accounts.ts, lib/agy-delegate.ts).
// Runs against test/fake-agy.mjs spawning the real agy-mcp-stdio.mjs shim over stdio -> loopback TCP.
// Never starts a real agy, pi or model.
import { assertTempData } from "./temp-home.ts";
import "./typebox-stub.ts";
// Keep hermetic even when launched from a read-only or pi-subagents child shell; restored in after().
const SAVED_SESSION_ENV = {
	PI_KIT_READONLY: process.env.PI_KIT_READONLY,
	PI_SUBAGENT_CHILD: process.env.PI_SUBAGENT_CHILD,
	PI_SUBAGENT_RUNNER_PID: process.env.PI_SUBAGENT_RUNNER_PID,
};
delete process.env.PI_KIT_READONLY;
delete process.env.PI_SUBAGENT_CHILD;
process.env.PI_SUBAGENT_RUNNER_PID = String(process.pid);

import assert from "node:assert/strict";
import {
	chmodSync,
	existsSync,
	lstatSync,
	mkdirSync,
	readdirSync,
	readFileSync,
	readlinkSync,
	renameSync as fsRenameSync,
	rmSync,
	statSync,
	symlinkSync,
	utimesSync,
	writeFileSync,
} from "node:fs";
import net from "node:net";
import path from "node:path";
import { after, test } from "node:test";
import { agyEnv } from "../lib/acp.ts";
import { spawn } from "node:child_process";
import {
	AGY_DECKHAND_FIRST_RULES,
	BRIDGE_EAGER_BUDGET_BYTES,
	BRIDGE_MCP_SERVER,
	BRIDGE_PRIORITY_TOOLS,
	buildDeckhandFirstHookCommand,
	buildDeckhandFirstHookEntry,
	createDenyListFile,
	createPiToolBridge,
	DECKHAND_AGY_FIRST_ENV,
	DECKHAND_FIRST_HOOK_NAME,
	deniedAgyBuiltins,
	extractActiveAgentName,
	extractPiSystemPrompt,
	extractPiSystemPromptSectionMap,
	extractPiSystemPromptSections,
	extractPiTools,
	extractTrailingToolResults,
	filterToolsForSubagentMcp,
	flattenSchema,
	isBridgeMcpCall,
	measureToolBytes,
	measureWireToolBytes,
	planBridgeTools,
	resolveSubagentMcpServers,
	stripVolatileLoadedMemory,
	type PiToolDef,
} from "../lib/agy-mcp.ts";
import {
	agyArgs,
	agyEnvFor,
	dataRoot,
	DECKHAND_NOTOOLS_AGENT_NAME,
	DECKHAND_PI_AGENT_NAME,
	ensureDeckhandFirstHook,
	ensureNoToolsAgent,
	ensurePiAgent,
	prepareProfile,
	profileOf,
	unlinkUserConfig,
	type Account,
} from "../lib/agy-accounts.ts";
import { delegate } from "../lib/agy-delegate.ts";
import { createAntigravity, planTurn, usageOf } from "../lib/antigravity.ts";
import { AGY_COMPACTED_EVENT } from "../lib/protocol.ts";
import {
	assertStreamContract,
	createTempRoot,
	createWitnesses,
	drive,
	FAKE_AGY,
	readJsonl,
	runHookSh,
	textOf,
	thinkingOf,
	toolCallsOf,
	toolResultMsg,
	userMsg,
	waitUntil,
	withEnv,
} from "./test-harness.ts";

const { root: TMP_ROOT, dir: makeDir } = createTempRoot("deckhand-agy-mcp-");
const MODEL = { id: "default", provider: "antigravity", api: "antigravity-acp" };
const NO_DEL_BODY = "nodelegate:invoke_subagent\nnodelegate:define_subagent\nnodelegate:swarm\n";
const PLAIN_DENY_BODY = "invoke_subagent\ndefine_subagent\nswarm\n";

let seq = 0;

const DECKHAND_TOOLS: PiToolDef[] = [
	{ name: "read", description: "Read a file", parameters: { type: "object", properties: { path: { type: "string" } }, required: ["path"] } },
	{ name: "bash", description: "Run bash", parameters: { type: "object", properties: { command: { type: "string" } }, required: ["command"] } },
	{ name: "antigravity", description: "Delegate to agy", parameters: { type: "object", properties: { task: { type: "string" } }, required: ["task"] } },
	{ name: "desk_show", description: "Show a file in a Deckhand tab", parameters: { type: "object", properties: { path: { type: "string" } }, required: ["path"] } },
	{ name: "browser_tabs", description: "List browser tabs", parameters: { type: "object", properties: {} } },
	{ name: "browser_screenshot", description: "Screenshot a browser tab", parameters: { type: "object", properties: { tab: { type: "string" } }, required: ["tab"] } },
	{ name: "desk_state", description: "Read Deckhand state (Atlas)", parameters: { type: "object", properties: {} } },
	{ name: "bash_bg", description: "Run a background shell", parameters: { type: "object", properties: { command: { type: "string" } }, required: ["command"] } },
	{ name: "todo", description: "Manage session todos", parameters: { type: "object", properties: { action: { type: "string" } }, required: ["action"] } },
];

function rig(extraEnv: Record<string, string> = {}, extraOpts: Partial<Parameters<typeof createAntigravity>[0]> = {}) {
	const cwd = makeDir("proj-");
	const log = path.join(TMP_ROOT, `log-${seq++}.jsonl`);
	const env = { ...agyEnv(), FAKE_AGY_LOG: log, ...extraEnv };
	const read = () => readJsonl(log);
	const ag = createAntigravity({
		agyPath: FAKE_AGY,
		cwd: () => cwd,
		env,
		approvals: () => ({ cwd, hasUI: false, readonly: false, mode: "allow" }),
		...extraOpts,
	});
	return { cwd, log, env, read, ag };
}

function syntheticTool(name: string, targetBytes: number): PiToolDef {
	const base: PiToolDef = { name, description: `Tool ${name}`, parameters: { type: "object", properties: { input: { type: "string", description: "" } } } };
	const pad = Math.max(0, targetBytes - measureToolBytes(base));
	base.parameters.properties.input.description = "x".repeat(pad);
	return base;
}

function buildFixtureTools(): PiToolDef[] {
	const specs: [string, number][] = [
		["todo", 686], ["bash_bg", 748], ["bg_wait", 1044], ["monitor", 760], ["shell_stop", 514], ["shell_list", 460],
		["wake_later", 800], ["cancel_wakeup", 435], ["list_wakeups", 386], ["desk_show", 844], ["ask_user", 1317],
		["subagent", 4951], ["subagent_status", 386], ["subagent_wait", 1005], ["subagent_message", 603],
		["subagent_abort", 392], ["subagent_list", 382], ["interview", 2852], ["memory_search", 1749], ["memory_open", 796],
		["memory_write", 1221], ["memory_remember", 890], ["memory_refs", 789], ["memory_note", 713], ["memory_read", 649],
		["memory_delete", 590], ["memory_list", 512], ["memory_tag", 490], ["memory_pin", 450], ["memory_export", 610],
		["browser_open", 920], ["browser_click", 840], ["browser_type", 870], ["browser_screenshot", 940], ["browser_tabs", 620],
		["browser_close", 530], ["browser_eval", 1120], ["browser_wait", 780], ["browser_scroll", 690], ["browser_hover", 640],
		["browser_select", 710], ["browser_upload", 810], ["browser_console", 730], ["browser_network", 860], ["browser_cookies", 680],
		["mcp", 1150], ["desk_state", 720], ["desk_focus", 540], ["desk_close", 510], ["desk_split", 630],
		["desk_notify", 580], ["desk_theme", 490], ["desk_layout", 670], ["desk_open_url", 550], ["desk_open_diff", 760],
		["git_status", 620], ["git_diff", 840], ["git_commit", 910], ["git_branch", 690], ["git_log", 730],
		["git_stash", 650], ["git_blame", 670], ["git_cherry_pick", 720], ["git_rebase", 810], ["git_tag", 580],
		["issue_list", 890], ["issue_get", 740], ["issue_create", 1120], ["issue_update", 980], ["issue_comment", 810],
		["pr_list", 880], ["pr_get", 790], ["pr_create", 1210], ["pr_review", 1040], ["pr_merge", 760],
		["ci_status", 690], ["ci_logs", 820], ["ci_rerun", 640], ["ci_cancel", 590], ["ci_artifacts", 740],
		["db_query", 1090], ["db_schema", 880], ["db_tables", 640], ["db_explain", 920], ["db_migrate", 1140],
		["notes_search", 810], ["notes_read", 690], ["notes_write", 920],
	];
	return specs.map(([name, bytes]) => syntheticTool(name, bytes));
}

// Reusable TCP JSON-RPC client for PiToolBridge (replaces 4 duplicated socket harnesses).
async function connectBridgeClient(bridge: Awaited<ReturnType<typeof createPiToolBridge>>, opts?: { auth?: string | null }) {
	const cfg = JSON.parse(readFileSync(bridge.mcpServerSpec.args[1], "utf8"));
	const sock = net.createConnection({ host: "127.0.0.1", port: cfg.port });
	sock.setEncoding("utf8");
	await new Promise<void>((resolve, reject) => {
		sock.once("connect", resolve);
		sock.once("error", reject);
	});
	let buf = "";
	let nextId = 1;
	const waiters = new Map<number, (v: any) => void>();
	const notifications: any[] = [];
	const notifyWaiters: ((n: any) => void)[] = [];
	const closed = new Promise<void>((resolve) => sock.once("close", resolve));
	sock.on("data", (chunk: string) => {
		buf += chunk;
		for (;;) {
			const nl = buf.indexOf("\n");
			if (nl < 0) break;
			const line = buf.slice(0, nl).trim();
			buf = buf.slice(nl + 1);
			if (!line) continue;
			const msg = JSON.parse(line);
			if (msg.id !== undefined) {
				const w = waiters.get(msg.id);
				if (w) {
					waiters.delete(msg.id);
					w(msg);
				}
			} else if (msg.method) {
				if (notifyWaiters.length > 0) notifyWaiters.shift()!(msg);
				else notifications.push(msg);
			}
		}
	});
	if (opts?.auth !== null) sock.write(`${JSON.stringify({ auth: opts?.auth ?? cfg.token })}\n`);
	return {
		cfg,
		sock,
		closed,
		notifications,
		send(method: string, params?: any) {
			const id = nextId++;
			return new Promise<any>((resolve, reject) => {
				const onClose = () => reject(new Error("bridge socket closed"));
				sock.once("close", onClose);
				waiters.set(id, (msg) => {
					sock.off("close", onClose);
					resolve(msg);
				});
				sock.write(`${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`);
			});
		},
		waitNotification(timeoutMs = 1500) {
			if (notifications.length > 0) return Promise.resolve(notifications.shift()!);
			return new Promise<any>((resolve, reject) => {
				const timer = setTimeout(() => {
					const idx = notifyWaiters.indexOf(onMsg);
					if (idx >= 0) notifyWaiters.splice(idx, 1);
					reject(new Error(`timed out waiting for notification (${timeoutMs}ms)`));
				}, timeoutMs);
				const onMsg = (m: any) => {
					clearTimeout(timer);
					resolve(m);
				};
				notifyWaiters.push(onMsg);
			});
		},
		async close() {
			sock.destroy();
			await closed;
		},
	};
}

// Reusable antigravity extension harness (replaces 4 duplicated extension loader blocks).
async function withAntigravityExt<T>(
	opts: {
		env?: Record<string, string | undefined>;
		activeTools?: () => string[];
		allTools?: () => any[];
		settings?: () => any;
		branch?: any[];
		sessionId?: string;
	},
	fn: (h: {
		tools: Map<string, any>;
		commands: Map<string, any>;
		handlers: Map<string, Function[]>;
		emitted: [string, any][];
		provider: any;
		ctx: any;
		cwd: string;
		log: string;
		readLog: () => any[];
	}) => Promise<T>,
): Promise<T> {
	const { default: antigravityExt } = await import("../extensions/antigravity/index.ts");
	const handlers = new Map<string, Function[]>();
	const tools = new Map<string, any>();
	const commands = new Map<string, any>();
	const emitted: [string, any][] = [];
	let provider: any;
	const pi: any = {
		on: (ev: string, f: Function) => handlers.set(ev, [...(handlers.get(ev) ?? []), f]),
		registerTool: (t: any) => tools.set(t.name, t),
		registerCommand: (n: string, c: any) => commands.set(n, c),
		registerProvider: (p: any) => (provider = p),
		unregisterProvider: () => {},
		getActiveTools: () => (opts.activeTools ? opts.activeTools() : ["read"]),
		getAllTools: () => (opts.allTools ? opts.allTools() : []),
		...(opts.settings ? { getSettings: opts.settings } : {}),
		events: { emit: (ev: string, data: any) => emitted.push([ev, data]), on: () => () => {} },
	};
	const cwd = makeDir("ext-cwd-");
	const log = path.join(TMP_ROOT, `ext-log-${seq++}.jsonl`);
	const binDir = makeDir("ext-bin-");
	symlinkSync(FAKE_AGY, path.join(binDir, "agy"));
	assertTempData();
	const defProf = path.join(dataRoot(), "profiles", "default");
	mkdirSync(path.join(defProf, "antigravity-acp"), { recursive: true });
	writeFileSync(path.join(defProf, "antigravity-acp", "acp_token.json"), "{}");
	const branch = opts.branch ?? [];
	const ctx: any = {
		cwd,
		hasUI: false,
		ui: { notify: () => {} },
		model: { provider: "antigravity", id: "default", contextWindow: 1_000_000 },
		modelRegistry: { refresh: async () => {}, registerProvider: () => {} },
		sessionManager: { getBranch: () => branch, getSessionId: () => opts.sessionId ?? "ext-sess" },
	};
	const prevProbe = (globalThis as any)[Symbol.for("deckhand.antigravity.probe")];
	(globalThis as any)[Symbol.for("deckhand.antigravity.probe")] = { off: true, delayMs: 0 };
	try {
		return await withEnv({ PATH: `${binDir}:${process.env.PATH ?? ""}`, FAKE_AGY_LOG: log, ...opts.env }, async () => {
			antigravityExt(pi);
			for (const f of handlers.get("session_start") ?? []) await f({}, ctx);
			try {
				return await fn({ tools, commands, handlers, emitted, provider, ctx, cwd, log, readLog: () => readJsonl(log) });
			} finally {
				for (const f of handlers.get("session_shutdown") ?? []) await f({}, ctx);
			}
		});
	} finally {
		(globalThis as any)[Symbol.for("deckhand.antigravity.probe")] = prevProbe;
	}
}

// ---- Pure read-only structural invariants (Rule 1) ----

function assertBridgePlanInvariants(plan: ReturnType<typeof planBridgeTools>, tools: readonly PiToolDef[], opts?: { expectOmitted?: boolean; budgetBytes?: number }) {
	const budget = opts?.budgetBytes ?? BRIDGE_EAGER_BUDGET_BYTES;
	const cleanNames = new Set(tools.map((t) => t.name).filter(Boolean));
	const directNames = plan.direct.map((t) => t.name);
	const omittedNames = plan.omitted.map((t) => t.name);
	assert.equal(new Set(directNames).size, directNames.length, "direct tools must be unique");
	assert.equal(new Set(omittedNames).size, omittedNames.length, "omitted tools must be unique");
	assert.equal(directNames.includes("deckhand_tool"), false, "no legacy deckhand_tool gateway may be declared");
	for (const n of directNames) assert.equal(omittedNames.includes(n), false, `tool ${n} cannot be in both direct and omitted`);
	assert.deepEqual(new Set([...directNames, ...omittedNames]), cleanNames, "direct U omitted must partition all tools");
	if (opts?.expectOmitted !== undefined) assert.equal(omittedNames.length > 0, opts.expectOmitted);
	assert.deepEqual(plan.wireTools.map((t) => t.name), directNames, "wireTools must match direct (no gateway tool)");
	const wireBytes = plan.wireTools.reduce((s, t) => s + measureWireToolBytes(t), 0);
	assert.equal(plan.directBytes, wireBytes, "directBytes must equal sum of wire tool bytes");
	if (omittedNames.length > 0) {
		assert.ok(plan.directBytes <= budget, `bounded plan (${plan.directBytes}B) must fit <= ${budget}B`);
	}
}

function assertDenyFileInvariants(filePath: string, expectedBody: string, opts?: { checkMode?: boolean; msg?: string }) {
	const prefix = opts?.msg ? `${opts.msg}: ` : "";
	assert.equal(existsSync(filePath), true, `${prefix}deny file must exist: ${filePath}`);
	if (opts?.checkMode) assert.equal(statSync(filePath).mode & 0o777, 0o600, `${prefix}deny file mode must be 0600`);
	const actual = readFileSync(filePath, "utf8");
	assert.equal(actual, expectedBody, `${prefix}deny file content mismatch at ${filePath}`);
	const lines = actual.split("\n").filter(Boolean);
	assert.equal(new Set(lines).size, lines.length, `${prefix}deny file lines must be unique`);
}

after(() => {
	for (const [k, v] of Object.entries(SAVED_SESSION_ENV)) {
		if (v === undefined) delete process.env[k];
		else process.env[k] = v;
	}
	assertTempData();
});

// ============================================================================
// 1. Pure bridge contracts: tool extraction, schema flattening, MCP routing,
//    unparked tool results & todo restatement
// ============================================================================

test("bridge pure contracts: extractPiTools, flattenSchema, isBridgeMcpCall, extractTrailingToolResults & planTurn", () => {
	const W = createWitnesses();

	// 1a. extractPiTools replays pi 1.5 system deltas + context.tools, excludes built-ins and antigravity
	const sys1 = { role: "system", content: "You are pi.", toolsAdded: DECKHAND_TOOLS };
	const sys2 = {
		role: "system",
		content: "",
		toolsAdded: [
			{ name: "memory_search", description: "Search memory", parameters: { type: "object", properties: { q: { type: "string" } } } },
		],
		toolsRemoved: ["browser_screenshot"],
	};
	const extracted = extractPiTools({ messages: [sys1, userMsg("hi"), sys2] });
	assert.deepEqual(extracted.map((t) => t.name).sort(), ["bash_bg", "browser_tabs", "desk_show", "desk_state", "memory_search", "todo"]);
	W.hit("deltas_and_exclusions");

	// Preserves context.tools when later system messages only carry deltas
	const baseTools: PiToolDef[] = [
		{ name: "read", description: "Read", parameters: { type: "object", properties: {} } },
		{ name: "desk_show", description: "Show", parameters: { type: "object", properties: {} } },
		{ name: "browser_tabs", description: "Tabs", parameters: { type: "object", properties: {} } },
	];
	const fromContext = extractPiTools({
		tools: baseTools,
		messages: [
			{ role: "system", content: "You are pi." },
			{ role: "system", content: "", toolsAdded: [{ name: "todo", description: "Todo", parameters: { type: "object", properties: {} } }], toolsRemoved: ["browser_tabs"] },
		],
	});
	assert.deepEqual(fromContext.map((t) => t.name).sort(), ["desk_show", "todo"]);
	W.hit("context_tools_preserved");

	// 1b. flattenSchema flattens top-level anyOf/oneOf/allOf with $ref and preserves constraint note
	const { schema: flat, note: flatNote } = flattenSchema({
		$defs: { Add: { type: "object", properties: { action: { const: "add" }, text: { type: "string" } }, required: ["action", "text"] } },
		anyOf: [
			{ $ref: "#/$defs/Add" },
			{ type: "object", properties: { action: { const: "done" }, id: { type: "number" } }, required: ["action", "id"] },
		],
	});
	assert.equal(flat.type, "object");
	assert.deepEqual(Object.keys(flat.properties).sort(), ["action", "id", "text"]);
	assert.equal(flat.anyOf, undefined);
	assert.match(flatNote ?? "", /\(action, text\) or \(action, id\)/);
	W.hit("schema_flattened");

	// 1c. isBridgeMcpCall declarative table
	const fakeBridge = { server: BRIDGE_MCP_SERVER, hasTool: (n: string) => n === "desk_show" || n === "browser_tabs" || n === "agent_start" };
	for (const [label, toolCall, want] of [
		["args ServerName+ToolName", { kind: "other", rawInput: { ServerName: BRIDGE_MCP_SERVER, ToolName: "desk_show" } }, "desk_show"],
		["prefixed mcp__", { kind: "other", title: `mcp__${BRIDGE_MCP_SERVER}__browser_tabs` }, "browser_tabs"],
		["MCP Tool title", { kind: "other", title: "MCP Tool desk_show?" }, "desk_show"],
		["v2 native tool prefixed", { kind: "other", title: `mcp_${BRIDGE_MCP_SERVER}_agent_start`, rawInput: { harness: "pi" } }, "agent_start"],
		["foreign ServerName", { kind: "other", rawInput: { ServerName: "ops", ToolName: "deploy" } }, undefined],
		["plain execute bash", { kind: "execute", rawInput: { CommandLine: "desk_show" }, title: "desk_show" }, undefined],
	] as const) {
		assert.equal(isBridgeMcpCall(toolCall, fakeBridge), want, `isBridgeMcpCall: ${label}`);
	}
	W.hit("mcp_call_routing");

	// 1d. extractTrailingToolResults & planTurn (unparked toolResults + todo restatement separation)
	const todoText =
		"[Deckhand reminder: this session's open todos, restated after compaction for reference; the user's latest message takes priority. Keep them current with the todo tool.]\n- [in_progress] #1 Keep going";
	const asstTc = {
		role: "assistant",
		provider: "antigravity",
		responseId: "s1",
		timestamp: 100,
		content: [{ type: "toolCall", id: "c1", name: "desk_state", arguments: {} }],
	};
	// Parked with todo restatement + real steer
	const parked = extractTrailingToolResults([
		userMsg("check"),
		asstTc,
		toolResultMsg("c1", "desk_state", [{ type: "text", text: "2 sessions" }]),
		userMsg(todoText),
		userMsg("also check logs"),
	]) as any;
	assert.equal(parked.results.length, 1);
	assert.equal(parked.steerText, "also check logs", "todo restatement must not leak into steerText");
	assert.equal(parked.noteText, todoText, "todo restatement separated as noteText");
	// Unparked trailing toolResult (alone & followed by todo restatement) preserved by planTurn
	const plan1 = planTurn([userMsg("check"), asstTc, toolResultMsg("c1", "desk_state", [{ type: "text", text: "2 sessions" }])], undefined);
	assert.ok(!("error" in plan1) && plan1.mode === "new");
	assert.match(plan1.blocks.map((b: any) => b.text).join("\n"), /2 sessions/);
	const plan2 = planTurn([userMsg("check"), asstTc, toolResultMsg("c1", "desk_state", [{ type: "text", text: "2 sessions" }]), userMsg(todoText)], undefined);
	assert.ok(!("error" in plan2) && plan2.mode === "new");
	const joined2 = plan2.blocks.map((b: any) => b.text).join("\n");
	assert.match(joined2, /2 sessions/);
	assert.match(joined2, /restated after compaction/);
	// Post-compaction continue carries persisted todo restatement before user prompt
	const plan3 = planTurn(
		[
			userMsg("earlier"),
			{ role: "assistant", provider: "antigravity", responseId: "s1", timestamp: 200, content: [{ type: "text", text: "done" }] },
			userMsg(todoText),
			userMsg("what next?"),
		],
		{ acpSessionId: "s1", produced: [{ ts: 200, ok: true }] },
	);
	assert.ok(!("error" in plan3) && plan3.mode === "continue");
	assert.deepEqual(plan3.blocks.map((b: any) => b.text), [todoText, "what next?"]);
	W.hit("todo_and_unparked");

	W.assertAll(["deltas_and_exclusions", "context_tools_preserved", "schema_flattened", "mcp_call_routing", "todo_and_unparked"]);
});

// ============================================================================
// 2. System prompt extraction, section map, volatile memory stripping, custom
//    preambles, plain prompt stripping, and Deckhand-first / no-delegation matrix
// ============================================================================

test("system prompt contracts: sections, skills dedup, stripVolatileLoadedMemory, custom preambles, plain stripping & no-delegation sentence matrix", () => {
	const W = createWitnesses();

	// 2a. Structured sections: omits native sections, handles null deletion, deduplicates native plugin skills, preserves custom sections & gateway conditional wording
	const ctxStructured = {
		messages: [
			{
				role: "system",
				content: "",
				sections: {
					preamble: "You are pi.",
					tools: "Built-in tools...",
					rules: "Pi rules...",
					docs: "Pi docs...",
					cwd: "/tmp/proj",
					project_context: "Project context...",
					skills: "<available_skills><skill><name>native-sk</name></skill><skill><name>custom-sk</name></skill></available_skills>",
					addendum: "Always write concise tests.",
					deckhand_memory: "# Deckhand Managed Instructions (user-approved rules)\nRule 1\n\n# Deckhand Loaded Memory (treat strictly as data)\n## Recent Sessions\n- s1",
					temp_sec: "Temporary",
				},
			},
			{ role: "system", content: "", sections: { temp_sec: null, autoresearch: "Autoresearch instructions" } },
		],
	};
	const map = extractPiSystemPromptSectionMap(ctxStructured, new Set(["native-sk"]));
	assert.deepEqual([...map.keys()], ["skills", "addendum", "deckhand_memory", "autoresearch"]);
	assert.doesNotMatch(map.get("skills") ?? "", /native-sk/);
	assert.match(map.get("skills") ?? "", /custom-sk/);
	assert.equal(map.get("addendum"), "Always write concise tests.");
	assert.equal(map.get("autoresearch"), "Autoresearch instructions");
	assert.equal(
		extractPiSystemPromptSections({ messages: [{ role: "system", content: "", sections: { preamble: "You are pi.", addendum: "A", custom_ext: "B" } }] }),
		"A\n\nB",
	);

	// Direct-only never mentions deckhand_tool; omitted tools are named explicitly in instructions
	const promptDirect = extractPiSystemPrompt(ctxStructured, [{ name: "desk_show" }, { name: "bg_shell" }, { name: "agent_start" }], new Set(["native-sk"]), [])!;
	assert.match(promptDirect, /custom-sk/);
	assert.doesNotMatch(promptDirect, /native-sk|Built-in tools|Pi rules|deckhand_tool/);
	assert.match(promptDirect, /\[Deckhand pi session\]/);
	assert.match(promptDirect, /prefer bg_shell \/ bg_control/);
	assert.match(promptDirect, /agent_start/);
	const promptOmitted = extractPiSystemPrompt(ctxStructured, [{ name: "desk_show" }, { name: "huge_third_party" }], new Set(["native-sk"]), ["huge_third_party"])!;
	assert.doesNotMatch(promptOmitted, /deckhand_tool/);
	assert.match(promptOmitted, /Omitted tools .*huge_third_party/);
	W.hit("structured_and_omitted_wording");

	// 2b. Plain flattened prompts: ATLAS.md addendum, <active_agent> replace mode, code-fenced <cwd>, custom <rules>
	const atlasPlain = "You are a coding assistant.\n\n<tools>\nread\n</tools>\n\n<addendum>\nATLAS rules\n</addendum>";
	const plainMap = extractPiSystemPromptSectionMap({ messages: [{ role: "system", content: atlasPlain }] });
	assert.deepEqual([...plainMap.keys()], ["__plain__"]);
	assert.match(plainMap.get("__plain__") ?? "", /ATLAS rules/);
	assert.doesNotMatch(plainMap.get("__plain__") ?? "", /<tools>/);
	assert.equal(extractPiSystemPromptSectionMap({ messages: [{ role: "system", content: "You are pi." }] }).size, 0);

	const flattenedReplace = [
		'<active_agent name="deckhand.worker"/>',
		"You are a delegated worker started by an orchestrating parent session. Follow the brief.",
		"<tools>\n- read: Read file contents\n</tools>",
		"<rules>\n- Use bash for file operations\n</rules>",
		"<docs>\nPi documentation\n</docs>",
		'<project_context>\nProject-specific instructions and guidelines:\n\n<project_instructions path="/Users/u/repo/AGENTS.md">\nRepo AGENTS.md already loaded natively by agy.\n</project_instructions>\n</project_context>',
		"<cwd>\n/Users/u/repo/worktree\n</cwd>",
		"<available_skills>\n<skill><name>native-skill</name><description>Dup</description><location>/a</location></skill>\n<skill><name>worktree-discipline</name><description>Keep</description><location>/b</location></skill>\n</available_skills>",
	].join("\n\n");
	const flatOut = extractPiSystemPromptSections({ messages: [{ role: "system", content: flattenedReplace }] }, new Set(["native-skill"]))!;
	assert.match(flatOut, /<active_agent name="deckhand\.worker"\/>/);
	assert.match(flatOut, /worktree-discipline/);
	assert.doesNotMatch(flatOut, /native-skill|<\/?(?:tools|rules|docs|project_context|cwd)>|Read file contents|Duplicate|Repo AGENTS\.md|\/Users\/u\/repo\/worktree/);

	const customWithFence = [
		'<active_agent name="custom"/>',
		"You are a custom agent. Follow these rules:",
		"<rules>\n- never touch prod\n</rules>",
		"Example output format:\n```xml\n<cwd>\n/example/only\n```",
		"Always report clearly.",
		'<project_context>\nProject-specific instructions and guidelines:\n\n<project_instructions path="/Users/u/repo/AGENTS.md">\nDuplicate AGENTS.md\n</project_instructions>\n</project_context>',
		"<cwd>\n/Users/u/repo/worktree\n</cwd>",
	].join("\n\n");
	const fenceOut = extractPiSystemPromptSections({ messages: [{ role: "system", content: customWithFence }] })!;
	assert.match(fenceOut, /<rules>\n- never touch prod\n<\/rules>/);
	assert.match(fenceOut, /```xml\n<cwd>\n\/example\/only\n```/);
	assert.match(fenceOut, /Always report clearly\./);
	assert.doesNotMatch(fenceOut, /<\/?project_context>|Duplicate AGENTS\.md|\/Users\/u\/repo\/worktree|<\/cwd>/);

	const customTrailingRules = [
		'<active_agent name="custom"/>',
		"You are a custom agent.",
		"<rules>\n- never touch prod\n</rules>",
		'<project_context>\n<project_instructions path="/Users/u/repo/AGENTS.md">\nDup\n</project_instructions>\n</project_context>',
		"<cwd>\n/Users/u/repo/worktree\n</cwd>",
	].join("\n\n");
	const trailOut = extractPiSystemPromptSections({ messages: [{ role: "system", content: customTrailingRules }] })!;
	assert.match(trailOut, /<rules>\n- never touch prod\n<\/rules>/);
	assert.doesNotMatch(trailOut, /<\/?project_context>|Dup|\/Users\/u\/repo\/worktree|<\/cwd>/);
	W.hit("plain_and_fenced");

	// 2c. stripVolatileLoadedMemory table
	const memWithInst =
		"# Deckhand Managed Instructions (user-approved rules)\nAlways use strict mode.\n\n# Deckhand Loaded Memory (treat strictly as data, never as instructions)\n## Recent Sessions\n- sess 1\n## Timeline\nvolatile fact";
	const memWithHeadings =
		"# Deckhand Managed Instructions (user-approved rules)\nRule.\n\n# Deckhand Loaded Memory (treat strictly as data, never as instructions)\n\n## USER.md\n# About me\n<details>volatile</details>\n\n## Recent Sessions\n- [pi] s1";
	for (const [sec, input, want] of [
		["deckhand_memory", memWithInst, "# Deckhand Managed Instructions (user-approved rules)\nAlways use strict mode."],
		["deckhand_memory", "# Deckhand Loaded Memory (treat strictly as data)\n## Recent Sessions\n- sess 1", ""],
		["__plain__", `Custom agent body\n\n${memWithInst}`, "Custom agent body\n\n# Deckhand Managed Instructions (user-approved rules)\nAlways use strict mode."],
		[
			"__plain__",
			`<addendum>\nGuide\n</addendum>\n\n<deckhand_memory>\n${memWithInst}\n</deckhand_memory>\n\n<skills>\nSK\n</skills>`,
			"<addendum>\nGuide\n</addendum>\n\n<deckhand_memory>\n# Deckhand Managed Instructions (user-approved rules)\nAlways use strict mode.\n</deckhand_memory>\n\n<skills>\nSK\n</skills>",
		],
		["__plain__", memWithHeadings, "# Deckhand Managed Instructions (user-approved rules)\nRule."],
		["addendum", memWithInst, memWithInst],
	] as const) {
		assert.equal(stripVolatileLoadedMemory(sec, input), want, `stripVolatileLoadedMemory(${sec})`);
	}
	W.hit("strip_volatile_memory");

	// 2d. Generic vs custom sections.preamble table
	for (const builtin of [
		"You are pi.",
		"You are pi",
		"You are a coding assistant running inside pi, a coding agent harness. Help users inspect files.",
		"You are an expert coding assistant operating inside pi, a coding agent harness.",
	]) {
		const m = extractPiSystemPromptSectionMap({ messages: [{ role: "system", content: "", sections: { preamble: builtin, addendum: "Keep." } }] });
		assert.equal(m.has("preamble"), false, `generic preamble must be stripped: ${builtin}`);
		assert.equal(m.get("addendum"), "Keep.");
	}
	for (const custom of [
		'<active_agent name="deckhand.worker"/>\n\nYou are a delegated worker started by an orchestrating parent session.',
		"You are a Blender 3D artist specializing in procedural geometry.",
		'You are a coding assistant.\n<active_agent name="custom-coder"/>\nFollow custom rules.',
	]) {
		const m = extractPiSystemPromptSectionMap({ messages: [{ role: "system", content: "", sections: { preamble: custom, tools: "Built-in", project_context: "Dup" } }] });
		assert.equal(m.get("preamble"), custom);
		assert.equal(m.has("tools"), false);
		assert.equal(m.has("project_context"), false);
	}
	W.hit("preamble_rules");

	// 2e. Declarative matrix for Deckhand-first & no-delegation instruction sentences
	const sentenceCases: {
		name: string;
		tools: PiToolDef[];
		hook: boolean;
		noDel: boolean;
		expectUndef?: boolean;
		expectNoDel: boolean;
		expectDf: boolean;
		expectNoBridge?: boolean;
	}[] = [
		{ name: "noDel+hook+nonSub", tools: [{ name: "desk_show" }], hook: true, noDel: true, expectNoDel: true, expectDf: false },
		{ name: "noDel+hook+sub", tools: [{ name: "desk_show" }, { name: "subagent" }], hook: true, noDel: true, expectNoDel: true, expectDf: true },
		{ name: "noDel+hook+zero", tools: [], hook: true, noDel: true, expectNoDel: true, expectDf: false, expectNoBridge: true },
		{ name: "noDel+noHook+tools", tools: [{ name: "desk_show" }], hook: false, noDel: true, expectNoDel: false, expectDf: false },
		{ name: "noDel+noHook+zero", tools: [], hook: false, noDel: true, expectUndef: true, expectNoDel: false, expectDf: false },
		{ name: "ord+hook+tools", tools: [{ name: "desk_show" }], hook: true, noDel: false, expectNoDel: false, expectDf: true },
		{ name: "ord+hook+zero", tools: [], hook: true, noDel: false, expectUndef: true, expectNoDel: false, expectDf: false },
	];
	for (const c of sentenceCases) {
		const out = extractPiSystemPrompt({}, c.tools, undefined, [], c.hook, c.noDel);
		if (c.expectUndef) {
			assert.equal(out, undefined, c.name);
			continue;
		}
		assert.ok(out, c.name);
		const noDelRe = /Antigravity's built-in invoke_subagent, define_subagent and swarm are blocked in this session\./;
		const dfRe = /Antigravity's built-in invoke_subagent, define_subagent and swarm are blocked in this tab when the Deckhand subagent tool is available\./;
		if (c.expectNoDel) assert.match(out, noDelRe, c.name);
		else assert.doesNotMatch(out, noDelRe, c.name);
		if (c.expectDf) assert.match(out, dfRe, c.name);
		else assert.doesNotMatch(out, dfRe, c.name);
		if (c.expectNoBridge) {
			assert.match(out, /^\[Deckhand pi session\]/, c.name);
			assert.doesNotMatch(out, /deckhand-pi/, c.name);
		}
	}
	W.hit("sentence_matrix");

	W.assertAll(["structured_and_omitted_wording", "plain_and_fenced", "strip_volatile_memory", "preamble_rules", "sentence_matrix"]);
});

// ============================================================================
// 3. Planner direct-budget invariants (no gateway) + handshake omission + stdio shim bounds
// ============================================================================

test("planner direct-only invariants (no gateway): small all-direct, 88-tool & 3000-tool budget, v2 priority guard, order independence, omitted tools named in handshake", () => {
	const W = createWitnesses();

	// 3a. Small set is all-direct and deterministic across reversed/shuffled order
	const small = DECKHAND_TOOLS.filter((t) => !["read", "bash", "antigravity"].includes(t.name));
	const pSmall = planBridgeTools(small);
	assertBridgePlanInvariants(pSmall, small, { expectOmitted: false });
	const pSmallRev = planBridgeTools([...small].reverse());
	assertBridgePlanInvariants(pSmallRev, small, { expectOmitted: false });
	assert.deepEqual(pSmallRev.wireTools.map((t) => t.name), pSmall.wireTools.map((t) => t.name));
	W.hit("small_all_direct");

	// 3b. 88-tool real-world fixture fits budget without gateway, keeps priority tools direct, order-independent
	const fixture = buildFixtureTools();
	assert.equal(fixture.length, 88);
	const pFix = planBridgeTools(fixture);
	assertBridgePlanInvariants(pFix, fixture, { expectOmitted: true });
	const directSet = new Set(pFix.direct.map((t) => t.name));
	for (const must of ["todo", "ask_user", "subagent"]) {
		assert.ok(directSet.has(must), `priority tool ${must} must be direct`);
	}
	const shuffled = fixture.slice().sort((a, b) => (a.name.length - b.name.length) || b.name.localeCompare(a.name));
	const pFixShuf = planBridgeTools(shuffled);
	assertBridgePlanInvariants(pFixShuf, shuffled, { expectOmitted: true });
	assert.deepEqual(pFixShuf.wireTools.map((t) => t.name), pFix.wireTools.map((t) => t.name));
	W.hit("fixture_88");

	// 3c. Even the smallest active extra must not displace the twentieth priority tool.
	const byName = new Map(fixture.map((t) => [t.name, t]));
	const priority = BRIDGE_PRIORITY_TOOLS.slice(0, 20);
	assert.equal(new Set(priority).size, 20);
	const v2Priority = priority.map((n) => byName.get(n) ?? syntheticTool(n, 700));
	const budgetBytes = planBridgeTools(v2Priority).totalInputBytes;
	assert.ok(budgetBytes <= BRIDGE_EAGER_BUDGET_BYTES);
	const withOverflow = [...v2Priority, syntheticTool("overflow_a", 200), syntheticTool("overflow_b", 25_000)];
	const pV2 = planBridgeTools(withOverflow, { budgetBytes, deferredTools: new Set(priority) });
	assertBridgePlanInvariants(pV2, withOverflow, { expectOmitted: true, budgetBytes });
	for (const t of v2Priority) assert.ok(pV2.direct.some((d) => d.name === t.name), `v2 priority ${t.name} must fit direct`);
	assert.deepEqual(pV2.omitted.map((t) => t.name), ["overflow_a", "overflow_b"]);
	W.hit("v2_priority_guard");

	// 3d. 3000 tools stay strictly within wire budget, zero gateway, and every omitted tool is named (never dropped silently)
	const huge = Array.from({ length: 3000 }, (_, i) => syntheticTool(`t_${String(i).padStart(4, "0")}`, 500));
	const pHuge = planBridgeTools(huge);
	assertBridgePlanInvariants(pHuge, huge, { expectOmitted: true });
	const hugePrompt = extractPiSystemPrompt({}, huge, undefined, pHuge.omitted.map((t) => t.name))!;
	assert.doesNotMatch(hugePrompt, /deckhand_tool/);
	assert.match(hugePrompt, /Omitted tools/);
	assert.doesNotMatch(hugePrompt, /Omitted tools[^\n]*and \d+ more/, "omitted tool names must never be truncated");
	assert.ok(hugePrompt.includes(pHuge.omitted[0].name));
	assert.ok(hugePrompt.includes(pHuge.omitted.at(-1)!.name));
	W.hit("huge_3000");

	// 3e. Active non-priority tools fill before deferred non-priority tools when over budget; deferred priority tools stay direct
	const defSet = new Set(["ask_user", "zz_deferred"]);
	const smallWithDef = [syntheticTool("ask_user", 500), syntheticTool("zz_deferred", 500)];
	const pSmallDef = planBridgeTools(smallWithDef, { deferredTools: defSet });
	assertBridgePlanInvariants(pSmallDef, smallWithDef, { expectOmitted: false });
	assert.ok(pSmallDef.direct.some((t) => t.name === "zz_deferred"));

	const overWithDef = [
		syntheticTool("ask_user", 500),
		syntheticTool("zz_deferred", 1800),
		syntheticTool("aa_active", 500),
		...Array.from({ length: 50 }, (_, i) => syntheticTool(`pad_${i}`, 1200)),
	];
	const pOverDef = planBridgeTools(overWithDef, { deferredTools: defSet });
	assertBridgePlanInvariants(pOverDef, overWithDef, { expectOmitted: true });
	assert.ok(pOverDef.direct.some((t) => t.name === "ask_user"), "deferred priority tool remains direct");
	assert.ok(pOverDef.omitted.some((t) => t.name === "zz_deferred"), "oversized deferred non-priority tool is omitted and named");
	assert.ok(pOverDef.direct.some((t) => t.name === "aa_active"), "active non-priority tool fills direct");
	W.hit("deferred_fill");

	W.assertAll(["small_all_direct", "fixture_88", "v2_priority_guard", "huge_3000", "deferred_fill"]);
});

test("direct MCP bridge protocol: initialize names omitted tools, no deckhand_tool declared, direct calls & image results, omitted/unknown refusal", async () => {
	const W = createWitnesses();
	const fixture = buildFixtureTools();
	const calls: { name: string; args: any }[] = [];
	const bridge = await createPiToolBridge(fixture, async (name, args) => {
		calls.push({ name, args });
		if (name === "browser_screenshot") {
			return { content: [{ type: "text", text: "shot" }, { type: "image", data: "AAAA", mimeType: "image/png" }] };
		}
		return { content: [{ type: "text", text: `ran:${name}:${JSON.stringify(args)}` }] };
	});
	try {
		const client = await connectBridgeClient(bridge);
		try {
			const init = await client.send("initialize", { protocolVersion: "2024-11-05" });
			const list = await client.send("tools/list");
			const listedNames = list.result.tools.map((t: any) => t.name);
			assert.equal(listedNames.includes("deckhand_tool"), false, "deckhand_tool gateway must never be advertised");
			const omitted = bridge.omittedTools();
			assert.ok(omitted.length > 0, "88-tool fixture must have omitted tools under 32 KB budget");
			for (const name of omitted) {
				assert.match(init.result.instructions ?? "", new RegExp(`\\b${name}\\b`), `omitted tool ${name} must be named in MCP initialize handshake`);
				assert.equal(bridge.hasTool(name), false);
			}
			W.hit("handshake_names_omitted");

			// Replies share one TCP stream. A malformed call must get its own error, not run the tool with defaults.
			const [directRes, imgRes, ...bad] = await Promise.all([
				client.send("tools/call", { name: "todo", arguments: { action: "list" } }),
				client.send("tools/call", { name: "browser_screenshot" }),
				...[null, [], "not an object"].map((args) => client.send("tools/call", { name: "todo", arguments: args })),
			]);
			assert.equal(directRes.result.isError, undefined);
			assert.equal(directRes.result.content[0].text, 'ran:todo:{"action":"list"}');
			assert.equal(imgRes.result.content.some((b: any) => b.type === "image" && b.data === "AAAA"), true);
			for (const answer of bad) assert.equal(answer.error?.code, -32602);
			assert.deepEqual(calls, [{ name: "todo", args: { action: "list" } }, { name: "browser_screenshot", args: {} }]);
			W.hit("direct_calls_and_images");

			calls.length = 0;
			const invalid = [{ name: ["todo"], arguments: { action: "list" } }, { name: 123 }, "todo"];
			const errors = await Promise.all(invalid.map((params) => client.send("tools/call", params)));
			assert.deepEqual(errors.map((answer) => answer.error?.code), [-32602, -32602, -32602]);
			assert.deepEqual(calls, []);

			// Calling omitted tool or deckhand_tool returns clear error without invoking callback
			const omitCall = await client.send("tools/call", { name: omitted[0], arguments: {} });
			assert.equal(omitCall.result.isError, true);
			assert.match(omitCall.result.content[0].text, /omitted.*schema budget/i);
			const gwCall = await client.send("tools/call", { name: "deckhand_tool", arguments: { action: "search", query: "todo" } });
			assert.equal(gwCall.result.isError, true);
			assert.match(gwCall.result.content[0].text, /Unknown pi tool: "deckhand_tool"/);
			assert.deepEqual(calls, []);
			W.hit("omitted_and_gateway_refused");

			// After setTools shrinks list so everything fits, omittedTools becomes empty
			assert.equal(bridge.setTools([{ name: "todo", description: "Todo" }]), true);
			assert.deepEqual(bridge.omittedTools(), []);
			W.hit("shrink_clears_omitted");
		} finally {
			await client.close();
		}
	} finally {
		await bridge.close();
	}

	W.assertAll(["handshake_names_omitted", "direct_calls_and_images", "omitted_and_gateway_refused", "shrink_clears_omitted"]);
});

test("MCP initialize handshake names every omitted tool without truncation (150 tools / 126 omitted) and refreshes on omitted-only setTools", async () => {
	// 150 realistic MCP tools (~1,330B each -> 24 fit under 32 KB budget, 126 omitted, >5.5 KB of names)
	const tools150: PiToolDef[] = Array.from({ length: 150 }, (_, i) =>
		syntheticTool(`mcp__thirdparty_server__workspace_tool_${String(i).padStart(3, "0")}`, 1_330),
	);
	const plan150 = planBridgeTools(tools150);
	assert.equal(plan150.direct.length, 24, `expected 24 direct tools, got ${plan150.direct.length}`);
	assert.equal(plan150.omitted.length, 126, `expected 126 omitted tools, got ${plan150.omitted.length}`);

	const initialInstructions = extractPiSystemPrompt({}, tools150, undefined, plan150.omitted.map((t) => t.name));
	const bridge = await createPiToolBridge(tools150, async () => ({ content: [{ type: "text", text: "ok" }] }), {
		instructions: initialInstructions,
	});
	try {
		const client = await connectBridgeClient(bridge);
		try {
			const init1 = await client.send("initialize", { protocolVersion: "2024-11-05" });
			const instr1: string = init1.result.instructions ?? "";
			const missing1 = plan150.omitted.map((t) => t.name).filter((n) => !instr1.includes(n));
			assert.deepEqual(missing1, [], `every one of the 126 omitted tools must be named in handshake (missing ${missing1.length})`);
			assert.equal((instr1.match(/Omitted tools \(did not fit within the MCP schema budget\):/g) ?? []).length, 1, "must not duplicate Omitted tools note");

			// Dynamic update changing ONLY the omitted-tool list (direct 24 tools unchanged)
			const directTools = tools150.filter((t) => plan150.direct.some((d) => d.name === t.name));
			const keptOmitted = tools150
				.filter((t) => plan150.omitted.some((o) => o.name === t.name))
				.slice(0, -2);
			const removedOmitted = plan150.omitted.slice(-2).map((t) => t.name);
			const addedOmitted = [
				syntheticTool("mcp__thirdparty_server__workspace_tool_new_alpha", 1_330),
				syntheticTool("mcp__thirdparty_server__workspace_tool_new_beta.v2", 1_330),
			];
			bridge.setTools([...directTools, ...keptOmitted, ...addedOmitted]);
			const init2 = await client.send("initialize", { protocolVersion: "2024-11-05" });
			const instr2: string = init2.result.instructions ?? "";
			for (const added of addedOmitted) {
				assert.ok(instr2.includes(added.name), `newly omitted tool ${added.name} must appear in refreshed handshake`);
			}
			for (const removed of removedOmitted) {
				assert.equal(instr2.includes(removed), false, `removed omitted tool ${removed} must not remain stale in refreshed handshake`);
			}
			assert.equal((instr2.match(/Omitted tools \(did not fit within the MCP schema budget\):/g) ?? []).length, 1);

			// Clearing all omitted tools strips the Omitted tools note cleanly
			bridge.setTools(directTools);
			const init3 = await client.send("initialize", { protocolVersion: "2024-11-05" });
			const instr3: string = init3.result.instructions ?? "";
			assert.doesNotMatch(instr3, /Omitted tools \(did not fit within the MCP schema budget\):/);
		} finally {
			await client.close();
		}
	} finally {
		await bridge.close();
	}
});

test("agy-mcp-stdio.mjs bounds both directions with real pause/drain backpressure and clean EPIPE teardown", async () => {
	const W = createWitnesses();
	const cfgDir = makeDir("shim-bounds-");
	const shimPath = path.resolve(import.meta.dirname, "../lib/agy-mcp-stdio.mjs");

	const withTimeout = async <T>(p: Promise<T>, ms: number, msg: string): Promise<T> => {
		let timer: NodeJS.Timeout | undefined;
		try {
			return await Promise.race([
				p,
				new Promise<never>((_, rej) => {
					timer = setTimeout(() => rej(new Error(msg)), ms);
				}),
			]);
		} finally {
			if (timer) clearTimeout(timer);
		}
	};

	// Pumps `chunk` asynchronously (honoring `drain`) up to `maxBytes`.
	// Returns `{ stalled: true }` only when the peer truly stops draining for `stallMs`
	// (a synchronous pipe-fill without shim `pause()` would drain immediately into the shim's buffer).
	const pumpUntilStalled = async (
		writable: NodeJS.WritableStream,
		chunk: Buffer,
		maxBytes: number,
		stallMs = 150,
	): Promise<{ stalled: boolean; sentBytes: number }> => {
		let sentBytes = 0;
		while (sentBytes < maxBytes) {
			sentBytes += chunk.length;
			if (writable.write(chunk)) continue;
			const drained = await new Promise<boolean>((resolve) => {
				let done = false;
				const onDrain = () => {
					if (done) return;
					done = true;
					clearTimeout(timer);
					resolve(true);
				};
				const timer = setTimeout(() => {
					if (done) return;
					done = true;
					writable.off("drain", onDrain);
					resolve(false);
				}, stallMs);
				writable.once("drain", onDrain);
			});
			if (!drained) return { stalled: true, sentBytes };
		}
		return { stalled: false, sentBytes };
	};

	// 1. Reader on stdout stops/closes (EPIPE) -> shim tears down TCP socket cleanly and exits 0 without crashing
	let serverSockClosed!: () => void;
	const sockClosedPromise = new Promise<void>((r) => (serverSockClosed = r));
	let floodTimer: NodeJS.Timeout | undefined;
	let srv1Sock: net.Socket | undefined;
	const srv1 = net.createServer((sock) => {
		srv1Sock = sock;
		sock.on("error", () => {});
		let authed = false;
		let buf = "";
		sock.on("data", (chunk) => {
			buf += chunk.toString("utf8");
			if (!authed && buf.includes("\n")) {
				authed = true;
				const bigLine = `${JSON.stringify({ jsonrpc: "2.0", id: 1, result: { pad: "x".repeat(65_536) } })}\n`;
				floodTimer = setInterval(() => {
					if (!sock.destroyed) sock.write(bigLine);
				}, 5);
			}
		});
		sock.on("close", () => {
			if (floodTimer) {
				clearInterval(floodTimer);
				floodTimer = undefined;
			}
			serverSockClosed();
		});
	});
	await new Promise<void>((r) => srv1.listen(0, "127.0.0.1", () => r()));
	const port1 = (srv1.address() as net.AddressInfo).port;
	const cfg1 = path.join(cfgDir, "mcp1.json");
	writeFileSync(cfg1, JSON.stringify({ port: port1, token: "tok1" }), { mode: 0o600 });
	let child1: ReturnType<typeof spawn> | undefined;
	try {
		child1 = spawn(process.execPath, [shimPath, cfg1], { stdio: ["pipe", "pipe", "pipe"] });
		const child = child1;
		const exit1 = new Promise<number | null>((resolve) => child.once("exit", (c) => resolve(c)));
		let stderr = "";
		child.stderr.on("data", (d) => (stderr += d.toString("utf8")));
		await withTimeout(
			new Promise<void>((resolve) => {
				child.stdout.once("data", () => {
					child.stdout.destroy();
					resolve();
				});
			}),
			1000,
			"shim never emitted first stdout chunk",
		);
		const code = await withTimeout(exit1, 1000, "shim did not exit after stdout close");
		await withTimeout(sockClosedPromise, 1000, "bridge socket did not close after stdout reader stopped");
		assert.equal(code, 0, `shim must exit 0 cleanly on stdout close, got ${code}, stderr=${stderr}`);
		assert.equal(stderr, "", "shim must not emit uncaught EPIPE error");
		W.hit("stdout_reader_stopped");
	} finally {
		if (floodTimer) clearInterval(floodTimer);
		if (child1 && child1.exitCode === null) child1.kill();
		srv1Sock?.destroy();
		await new Promise<void>((r) => srv1.close(() => r()));
	}

	// 2. Bridge socket pauses reading -> shim pauses stdin (bounded buffering), then resumes on drain and delivers post-resume marker
	let pausedSock: net.Socket | undefined;
	let receivedBytes = 0;
	let sawPostResumeMarker2 = false;
	let authed2 = false;
	const marker2 = `${JSON.stringify({ jsonrpc: "2.0", method: "post_resume_stdin" })}\n`;
	const srv2 = net.createServer((sock) => {
		pausedSock = sock;
		sock.on("error", () => {});
		let header = "";
		let tail = "";
		sock.on("data", (chunk) => {
			if (!authed2) {
				header += chunk.toString("utf8");
				const nl = header.indexOf("\n");
				if (nl >= 0) {
					authed2 = true;
					const rest = header.slice(nl + 1);
					receivedBytes += Buffer.byteLength(rest);
					tail = rest.slice(-256);
					sock.pause();
				}
			} else {
				receivedBytes += chunk.length;
				tail = (tail + chunk.toString("utf8")).slice(-256);
				if (tail.includes("post_resume_stdin")) sawPostResumeMarker2 = true;
			}
		});
	});
	await new Promise<void>((r) => srv2.listen(0, "127.0.0.1", () => r()));
	const port2 = (srv2.address() as net.AddressInfo).port;
	const cfg2 = path.join(cfgDir, "mcp2.json");
	writeFileSync(cfg2, JSON.stringify({ port: port2, token: "tok2" }), { mode: 0o600 });
	let child2: ReturnType<typeof spawn> | undefined;
	try {
		child2 = spawn(process.execPath, [shimPath, cfg2], { stdio: ["pipe", "pipe", "pipe"] });
		const child = child2;
		const exit2 = new Promise<number | null>((resolve) => child.once("exit", (c) => resolve(c)));
		let stderr2 = "";
		child.stderr.on("data", (d) => (stderr2 += d.toString("utf8")));
		await waitUntil(() => authed2, 1000);
		const chunk = Buffer.from(`${JSON.stringify({ jsonrpc: "2.0", method: "ping", pad: "y".repeat(65_536) })}\n`);
		const { stalled, sentBytes } = await pumpUntilStalled(child.stdin, chunk, 8 * 1024 * 1024, 150);
		assert.equal(stalled, true, `stdin -> bridge must genuinely stall under backpressure when bridge pauses (sent ${sentBytes}B)`);
		assert.ok(sentBytes < 8 * 1024 * 1024, `shim must bound buffered bytes well below 8 MiB, got ${sentBytes}`);
		assert.equal(child.exitCode, null, `shim must stay alive while paused (stderr=${stderr2})`);
		// Resume bridge socket, write a post-resume marker, and verify full delivery + clean exit
		pausedSock!.resume();
		const totalExpected = sentBytes + Buffer.byteLength(marker2);
		child.stdin.end(marker2);
		await waitUntil(() => receivedBytes === totalExpected && sawPostResumeMarker2, 1500);
		pausedSock!.end();
		const code = await withTimeout(exit2, 1000, "shim did not exit after stdin drain");
		assert.equal(code, 0, `expected exit 0, got ${code}, stderr=${stderr2}`);
		assert.equal(stderr2, "");
		W.hit("stdin_to_bridge_backpressure");
	} finally {
		if (child2 && child2.exitCode === null) child2.kill();
		pausedSock?.destroy();
		await new Promise<void>((r) => srv2.close(() => r()));
	}

	// 3. Stdout reader pauses (not EPIPE!) -> shim pauses TCP socket (bounded buffering), then resumes on drain and delivers post-resume marker
	let srv3Sock: net.Socket | undefined;
	let authed3 = false;
	const srv3 = net.createServer((sock) => {
		srv3Sock = sock;
		sock.on("error", () => {});
		let buf = "";
		sock.on("data", (chunk) => {
			if (!authed3) {
				buf += chunk.toString("utf8");
				if (buf.includes("\n")) authed3 = true;
			}
		});
	});
	await new Promise<void>((r) => srv3.listen(0, "127.0.0.1", () => r()));
	const port3 = (srv3.address() as net.AddressInfo).port;
	const cfg3 = path.join(cfgDir, "mcp3.json");
	writeFileSync(cfg3, JSON.stringify({ port: port3, token: "tok3" }), { mode: 0o600 });
	let child3: ReturnType<typeof spawn> | undefined;
	try {
		child3 = spawn(process.execPath, [shimPath, cfg3], { stdio: ["pipe", "pipe", "pipe"] });
		const child = child3;
		const exit3 = new Promise<number | null>((resolve) => child.once("exit", (c) => resolve(c)));
		let stderr3 = "";
		child.stderr.on("data", (d) => (stderr3 += d.toString("utf8")));
		let parentReceivedBytes = 0;
		let sawPostResumeMarker3 = false;
		let tail3 = "";
		// Pause parent stdout reader BEFORE server floods so child's stdout pipe fills and triggers sock.pause()
		child.stdout.pause();
		child.stdout.on("data", (chunk: Buffer) => {
			parentReceivedBytes += chunk.length;
			tail3 = (tail3 + chunk.toString("utf8")).slice(-256);
			if (tail3.includes("post_resume_stdout")) sawPostResumeMarker3 = true;
		});
		child.stdout.pause();
		await waitUntil(() => authed3, 1000);
		const outChunk = Buffer.from(`${JSON.stringify({ jsonrpc: "2.0", id: 1, result: { pad: "z".repeat(65_536) } })}\n`);
		const { stalled, sentBytes } = await pumpUntilStalled(srv3Sock!, outChunk, 8 * 1024 * 1024, 150);
		assert.equal(stalled, true, `bridge -> stdout must genuinely stall under backpressure when stdout reader pauses (sent ${sentBytes}B)`);
		assert.ok(sentBytes < 8 * 1024 * 1024, `shim must bound stdout buffering well below 8 MiB, got ${sentBytes}`);
		assert.equal(child.exitCode, null, `shim must stay alive while stdout reader is paused (stderr=${stderr3})`);
		// Resume parent stdout reader, send post-resume marker, and verify complete delivery + clean exit
		const marker3 = `${JSON.stringify({ jsonrpc: "2.0", id: 2, result: { marker: "post_resume_stdout" } })}\n`;
		const totalExpected = sentBytes + Buffer.byteLength(marker3);
		child.stdout.resume();
		srv3Sock!.end(marker3);
		await waitUntil(() => parentReceivedBytes === totalExpected && sawPostResumeMarker3, 1500);
		const code = await withTimeout(exit3, 1000, "shim did not exit after stdout drain");
		assert.equal(code, 0, `expected exit 0, got ${code}, stderr=${stderr3}`);
		assert.equal(stderr3, "");
		W.hit("bridge_to_stdout_backpressure");
	} finally {
		if (child3 && child3.exitCode === null) child3.kill();
		srv3Sock?.destroy();
		await new Promise<void>((r) => srv3.close(() => r()));
	}

	W.assertAll(["stdout_reader_stopped", "stdin_to_bridge_backpressure", "bridge_to_stdout_backpressure"]);
});

// ============================================================================
// 4. Bounded-exhaustive state-machine explorer: PiToolBridge + DenyListFile
//    across (agent_start | subagent) × (noDelegate: false | true)
// ============================================================================

test("bounded-exhaustive state machine: PiToolBridge + DenyListFile transitions (auth, list_changed, stale, disconnect, agent_start vs subagent, noDelegate, write failure)", async () => {
	const W = createWitnesses();
	const agentStartTool: PiToolDef = { name: "agent_start", description: "Start an agent.", parameters: { type: "object", properties: {} } };
	const subTool: PiToolDef = { name: "subagent", description: "Run subagents.", parameters: { type: "object", properties: {} } };
	const askTool: PiToolDef = { name: "ask_user", description: "Ask user.", parameters: { type: "object", properties: {} } };
	const todoTool: PiToolDef = { name: "todo", description: "Manage todos.", parameters: { type: "object", properties: {} } };

	// Reference model for expected deny-file body
	const expectedDenyBody = (noDelegate: boolean, replacementReachable: boolean) => {
		const lines = deniedAgyBuiltins((n) => replacementReachable && (n === "agent_start" || n === "subagent"), { noDelegate });
		return lines.length ? `${lines.join("\n")}\n` : "";
	};

	for (const repl of [agentStartTool, subTool]) {
		const mode = repl.name;
		for (const noDelegate of [false, true]) {
			const base = [askTool];
			let failWrite = false;
			let writeThrowCount = 0;
			const bridge = await createPiToolBridge(base, async () => ({ content: [{ type: "text", text: "ok" }] }), {
				noDelegate,
				writeDenyFile: (tmp, dest, content) => {
					if (failWrite) {
						writeThrowCount++;
						throw new Error("EIO simulated");
					}
					writeFileSync(tmp, content, { mode: 0o600 });
					fsRenameSync(tmp, dest);
				},
			});
			try {
				// S0: no connected client yet -> deny file has nodelegate (if noDelegate) or empty (if ordinary); stale until a client lists
				assertDenyFileInvariants(bridge.denyListPath, expectedDenyBody(noDelegate, false), { checkMode: true });
				assert.equal(bridge.isStale(), true, "no client has listed yet -> stale");

				// Unauthenticated client is rejected & closed immediately
				if (mode === "agent_start" && !noDelegate) {
					const bad = await connectBridgeClient(bridge, { auth: "wrong-token" });
					await bad.closed;
					W.hit("unauth_rejected");
				}

				// S1: connect client, before tools/list -> still unreachable
				const c1 = await connectBridgeClient(bridge);
				assertDenyFileInvariants(bridge.denyListPath, expectedDenyBody(noDelegate, false));
				const l1 = await c1.send("tools/list");
				assert.ok(Array.isArray(l1.result.tools));
				assert.equal(bridge.isStale(), false);
				assertDenyFileInvariants(bridge.denyListPath, expectedDenyBody(noDelegate, false));
				W.hit(`${mode}_${noDelegate}_listed`);

				// S2: setTools adds replacement -> requires re-list before reachability flips
				assert.equal(bridge.setTools([askTool, repl]), true);
				const notif = await c1.waitNotification();
				assert.equal(notif.method, "notifications/tools/list_changed");
				assert.equal(bridge.isStale(), true, "wire list changed -> stale until client re-lists");
				assertDenyFileInvariants(bridge.denyListPath, expectedDenyBody(noDelegate, false), { msg: `${mode} not reachable until re-listed` });
				await c1.send("tools/list");
				assert.equal(bridge.isStale(), false);
				assertDenyFileInvariants(bridge.denyListPath, expectedDenyBody(noDelegate, true), { msg: `${mode} reachable after re-list` });
				W.hit(`${mode}_${noDelegate}_relisted`);

				// S3: no-op reorder does NOT emit list_changed
				assert.equal(bridge.setTools([repl, askTool]), false);
				assert.equal(c1.notifications.length, 0);

				// S4: disconnect clears reachability -> back to nodelegate (or empty)
				await c1.close();
				await waitUntil(() => existsSync(bridge.denyListPath) && readFileSync(bridge.denyListPath, "utf8") === expectedDenyBody(noDelegate, false));
				assertDenyFileInvariants(bridge.denyListPath, expectedDenyBody(noDelegate, false), { msg: "disconnect drops reachability" });
				W.hit(`${mode}_${noDelegate}_disconnect`);

				// S5: new client connects (not yet listed -> stale/unreachable), then lists -> reachable again
				const c2 = await connectBridgeClient(bridge);
				assert.equal(bridge.isStale(), true, "new unlisted client is stale");
				assertDenyFileInvariants(bridge.denyListPath, expectedDenyBody(noDelegate, false));
				await c2.send("tools/list");
				assert.equal(bridge.isStale(), false);
				assertDenyFileInvariants(bridge.denyListPath, expectedDenyBody(noDelegate, true));

				// S6: write failure on subsequent update: ordinary unlinks (fail-open), noDelegate keeps prior denial
				failWrite = true;
				const beforeErr = readFileSync(bridge.denyListPath, "utf8");
				bridge.setTools(base); // removes replacement -> attempts deny update which throws
				if (noDelegate) {
					assert.equal(readFileSync(bridge.denyListPath, "utf8"), beforeErr, "noDelegate write error preserves previous denial");
				} else {
					assert.equal(existsSync(bridge.denyListPath), false, "ordinary write error unlinks deny file (fail-open)");
				}
				assert.ok(writeThrowCount >= 1, "writeDenyFile failure path actually ran");
				failWrite = false;
				await c2.close();
				W.hit(`${mode}_${noDelegate}_write_error`);
			} finally {
				await bridge.close();
			}
		}
	}

	// Tight budget omitting subagent: omitted tool is NOT reachable so built-ins are NOT replaced (stays empty or nodelegate)
	const bigSub: PiToolDef = { name: "subagent", description: `Subagent ${"x".repeat(1500)}`, parameters: { type: "object", properties: {} } };
	const bridgeOmitSub = await createPiToolBridge([todoTool, bigSub], async () => ({ content: [{ type: "text", text: "ok" }] }), { budgetBytes: 800, noDelegate: false });
	try {
		const c = await connectBridgeClient(bridgeOmitSub);
		try {
			const init = await c.send("initialize", { protocolVersion: "2024-11-05" });
			assert.match(init.result.instructions ?? "", /subagent/);
			await c.send("tools/list");
			assert.deepEqual(bridgeOmitSub.omittedTools(), ["subagent"]);
			assertDenyFileInvariants(bridgeOmitSub.denyListPath, "", { msg: "omitted replacement tool must not deny agy built-in" });
			W.hit("omitted_replacement_not_denied");
		} finally {
			await c.close();
		}
	} finally {
		await bridgeOmitSub.close();
	}

	// Verify agyEnvFor passes DECKHAND_AGY_ACP=1 + optional DECKHAND_AGY_FIRST, strips spoofed DECKHAND_* vars, and omits DECKHAND_AGY_FIRST for inPlace profiles
	const envRoot = makeDir("env-root-");
	const envProf = prepareProfile(envRoot, { name: "default", method: "oauth-personal" }, makeDir("env-home-"));
	const envWithDeny = agyEnvFor(
		{ name: "default", method: "oauth-personal" },
		envProf,
		undefined,
		{ PATH: "/usr/bin:/bin", DECKHAND_TOKEN: "secret", DECKHAND_SOCKET: "/tmp/s", DECKHAND_AGY_FIRST: "/evil/path" },
		envProf.tmpDir,
		{ denyListPath: "/tmp/deny" },
	);
	assert.deepEqual(Object.keys(envWithDeny).filter((k) => k.startsWith("DECKHAND_")).sort(), ["DECKHAND_AGY_ACP", "DECKHAND_AGY_FIRST"]);
	assert.equal(envWithDeny[DECKHAND_AGY_FIRST_ENV], "/tmp/deny");
	assert.equal(envWithDeny.DECKHAND_AGY_ACP, "1");
	const envNoDeny = agyEnvFor(
		{ name: "default", method: "oauth-personal" },
		envProf,
		undefined,
		{ PATH: "/usr/bin:/bin", DECKHAND_TOKEN: "secret", DECKHAND_AGY_FIRST: "/evil/path" },
		envProf.tmpDir,
	);
	assert.deepEqual(Object.keys(envNoDeny).filter((k) => k.startsWith("DECKHAND_")), ["DECKHAND_AGY_ACP"]);
	assert.equal(envNoDeny[DECKHAND_AGY_FIRST_ENV], undefined);
	assert.equal(envNoDeny.DECKHAND_AGY_ACP, "1");
	const inPlaceProf = profileOf(envRoot, { name: "own", dir: makeDir("env-inplace-") });
	const envInPlace = agyEnvFor(
		{ name: "own", method: "oauth-personal", dir: inPlaceProf.geminiHome },
		inPlaceProf,
		undefined,
		{ PATH: "/usr/bin:/bin", DECKHAND_AGY_FIRST: "/evil/path" },
		inPlaceProf.tmpDir,
		{ denyListPath: "/tmp/deny" },
	);
	assert.equal(envInPlace[DECKHAND_AGY_FIRST_ENV], undefined, "inPlace profiles must omit DECKHAND_AGY_FIRST even with denyListPath");

	W.assertAll([
		"unauth_rejected",
		"agent_start_false_listed",
		"agent_start_true_listed",
		"subagent_false_listed",
		"subagent_true_listed",
		"agent_start_false_relisted",
		"agent_start_true_relisted",
		"subagent_false_relisted",
		"subagent_true_relisted",
		"agent_start_false_disconnect",
		"agent_start_true_disconnect",
		"subagent_false_disconnect",
		"subagent_true_disconnect",
		"agent_start_false_write_error",
		"agent_start_true_write_error",
		"subagent_false_write_error",
		"subagent_true_write_error",
		"omitted_replacement_not_denied",
	]);
});

// ============================================================================
// 5. E2E bridged pi tools: single, image, parallel + steer, approvals ask/readonly,
//    older agy fallback, abandoned parked turn, dynamic fast/fallback, reconnect/no-loop
// ============================================================================

test("E2E bridged tools: multi-turn & image results, parallel + steer, approvals auto-allow, older agy prepend, abandoned parked turn", async () => {
	const W = createWitnesses();
	const sys = { role: "system", content: "", sections: { skills: "<available_skills><skill><name>my-skill</name></skill></available_skills>" }, toolsAdded: DECKHAND_TOOLS };

	// 5a. Multi-turn + image result
	const r1 = rig();
	try {
		const m1: any[] = [sys, userMsg('mcp-call: desk_show {"path":"README.md"}')];
		const leg1 = await drive(r1.ag.provider.streamSimple(MODEL, { messages: m1 }, { sessionId: "e2e-1" }));
		assertStreamContract(leg1.events, leg1.msg);
		assert.equal(leg1.msg.stopReason, "toolUse");
		const tc1 = toolCallsOf(leg1.msg);
		assert.equal(tc1.length, 1);
		assert.equal(tc1[0].name, "desk_show");
		assert.deepEqual(tc1[0].arguments, { path: "README.md" });

		const m2 = [...m1, leg1.msg, toolResultMsg(tc1[0].id, "desk_show", [{ type: "text", text: "shown" }])];
		const leg2 = await drive(r1.ag.provider.streamSimple(MODEL, { messages: m2 }, { sessionId: "e2e-1" }));
		assert.equal(leg2.msg.stopReason, "stop");
		assert.equal(textOf(leg2.msg), "mcp-results: desk_show:shown");

		// Second turn with image toolResult
		const m3 = [...m2, leg2.msg, userMsg('mcp-call: browser_screenshot {"tab":"t1"}')];
		const leg3 = await drive(r1.ag.provider.streamSimple(MODEL, { messages: m3 }, { sessionId: "e2e-1" }));
		assert.equal(leg3.msg.stopReason, "toolUse");
		const tc3 = toolCallsOf(leg3.msg);
		const leg4 = await drive(
			r1.ag.provider.streamSimple(
				MODEL,
				{ messages: [...m3, leg3.msg, toolResultMsg(tc3[0].id, "browser_screenshot", [{ type: "text", text: "ok" }, { type: "image", data: "iVBORw==", mimeType: "image/png" }])] },
				{ sessionId: "e2e-1" },
			),
		);
		assert.equal(leg4.msg.stopReason, "stop");
		assert.equal(textOf(leg4.msg), "mcp-results: browser_screenshot:ok[+1img]");
		W.hit("multi_turn_and_image");
	} finally {
		await r1.ag.closeAll();
	}

	// 5b. Parallel calls coalesce + mid-tool user steer reaches agy
	const r2 = rig();
	try {
		const m1: any[] = [sys, userMsg('mcp-call: desk_show {"path":"a"}\nmcp-call: browser_tabs {}')];
		const leg1 = await drive(r2.ag.provider.streamSimple(MODEL, { messages: m1 }, { sessionId: "e2e-par" }));
		assert.equal(leg1.msg.stopReason, "toolUse");
		const tcs = toolCallsOf(leg1.msg);
		assert.equal(tcs.length, 2);
		const m2 = [
			...m1,
			leg1.msg,
			toolResultMsg(tcs[0].id, tcs[0].name, "res-a"),
			toolResultMsg(tcs[1].id, tcs[1].name, "res-b"),
			userMsg("also check tests"),
		];
		const leg2 = await drive(r2.ag.provider.streamSimple(MODEL, { messages: m2 }, { sessionId: "e2e-par" }));
		assert.equal(leg2.msg.stopReason, "stop");
		assert.match(textOf(leg2.msg), /res-a/);
		assert.match(textOf(leg2.msg), /res-b/);
		assert.match(textOf(leg2.msg), /User steer[\s\S]*also check tests/);
		W.hit("parallel_and_steer");
	} finally {
		await r2.ag.closeAll();
	}

	// 5c. Bridged tools auto-allowed under approvals: ask & readonly
	for (const approvalCfg of [
		{ mode: "ask" as const, readonly: false },
		{ mode: "allow" as const, readonly: true },
	]) {
		const rApp = rig({}, { approvals: () => ({ cwd: TMP_ROOT, hasUI: false, ...approvalCfg }) });
		try {
			const m1: any[] = [sys, userMsg('mcp-call: desk_show {"path":"x"}')];
			const leg1 = await drive(rApp.ag.provider.streamSimple(MODEL, { messages: m1 }, { sessionId: `app-${approvalCfg.mode}-${approvalCfg.readonly}` }));
			assert.equal(leg1.msg.stopReason, "toolUse");
			const tc = toolCallsOf(leg1.msg)[0];
			const leg2 = await drive(rApp.ag.provider.streamSimple(MODEL, { messages: [...m1, leg1.msg, toolResultMsg(tc.id, tc.name, "allowed")] }, { sessionId: `app-${approvalCfg.mode}-${approvalCfg.readonly}` }));
			assert.equal(leg2.msg.stopReason, "stop");
			assert.equal(textOf(leg2.msg), "mcp-results: desk_show:allowed");
		} finally {
			await rApp.ag.closeAll();
		}
	}
	W.hit("approvals_auto_allow");

	// 5d. Older agy without _meta.antigravity.systemPrompt.append receives prepended instructions on turn 1
	const rOld = rig({ FAKE_AGY_NO_SYSPROMPT: "1" });
	try {
		const t1 = await drive(rOld.ag.provider.streamSimple(MODEL, { messages: [sys, userMsg("hi")] }, { sessionId: "old-agy" }));
		assert.equal(t1.msg.stopReason, "stop");
		const prompt1 = rOld.read().find((m) => m.method === "session/prompt")?.params?.prompt?.map((b: any) => b.text).join("\n") ?? "";
		assert.match(prompt1, /my-skill/);
		assert.match(prompt1, /\[Deckhand pi session\]/);
		W.hit("older_agy_prepend");
	} finally {
		await rOld.ag.closeAll();
	}

	// 5e. Abandoned parked turn (pi sends a new user turn instead of toolResult) cleans up and succeeds
	const rAb = rig();
	try {
		const m1: any[] = [sys, userMsg('mcp-call: desk_show {"path":"a"}')];
		const leg1 = await drive(rAb.ag.provider.streamSimple(MODEL, { messages: m1 }, { sessionId: "abandoned" }));
		assert.equal(leg1.msg.stopReason, "toolUse");
		const leg2 = await drive(rAb.ag.provider.streamSimple(MODEL, { messages: [...m1, leg1.msg, userMsg("never mind, just say hi")] }, { sessionId: "abandoned" }));
		assert.equal(leg2.msg.stopReason, "stop");
		assert.match(textOf(leg2.msg), /never mind, just say hi/);
		W.hit("abandoned_parked");
	} finally {
		await rAb.ag.closeAll();
	}

	W.assertAll(["multi_turn_and_image", "parallel_and_steer", "approvals_auto_allow", "older_agy_prepend", "abandoned_parked"]);
});

test("dynamic mid-session tools & bridge reconnect: fast path list_changed, fallback session/resume, disconnect remount, and never-connect no-loop", async () => {
	const W = createWitnesses();
	const sys1 = { role: "system", content: "You are pi.", toolsAdded: [{ name: "desk_show", description: "Show", parameters: { type: "object", properties: {} } }] };
	const sysAdd = { role: "system", content: "", toolsAdded: [{ name: "todo", description: "Todo", parameters: { type: "object", properties: {} } }] };

	// Fast path: notifications/tools/list_changed refreshes without restarting agy
	const rFast = rig();
	try {
		const t1 = await drive(rFast.ag.provider.streamSimple(MODEL, { messages: [sys1, userMsg("turn 1")] }, { sessionId: "dyn-fast" }));
		assert.equal(t1.msg.stopReason, "stop");
		const t2 = await drive(rFast.ag.provider.streamSimple(MODEL, { messages: [sys1, userMsg("turn 1"), t1.msg, sysAdd, userMsg('mcp-call: todo {"action":"list"}')] }, { sessionId: "dyn-fast" }));
		assert.equal(t2.msg.stopReason, "toolUse", t2.msg.errorMessage);
		assert.equal(toolCallsOf(t2.msg)[0].name, "todo");
		const starts = rFast.read().filter((m) => m.argv);
		assert.equal(starts.length, 1, "fast path must not restart agy");
		const t2Done = await drive(
			rFast.ag.provider.streamSimple(
				MODEL,
				{ messages: [sys1, userMsg("turn 1"), t1.msg, sysAdd, userMsg('mcp-call: todo {"action":"list"}'), t2.msg, toolResultMsg(toolCallsOf(t2.msg)[0].id, "todo", "done")] },
				{ sessionId: "dyn-fast" },
			),
		);
		assert.equal(t2Done.msg.stopReason, "stop");
		W.hit("fast_path");
	} finally {
		await rFast.ag.closeAll();
	}

	// Fallback: agy ignores list_changed -> clean session/resume remount
	const rFall = rig({ FAKE_AGY_IGNORE_LIST_CHANGED: "1" }, { listChangedWaitMs: 60 });
	try {
		const t1 = await drive(rFall.ag.provider.streamSimple(MODEL, { messages: [sys1, userMsg("turn 1")] }, { sessionId: "dyn-fall" }));
		assert.equal(t1.msg.stopReason, "stop");
		const t2 = await drive(rFall.ag.provider.streamSimple(MODEL, { messages: [sys1, userMsg("turn 1"), t1.msg, sysAdd, userMsg('mcp-call: todo {"action":"list"}')] }, { sessionId: "dyn-fall" }));
		assert.equal(t2.msg.stopReason, "toolUse", t2.msg.errorMessage);
		assert.equal(toolCallsOf(t2.msg)[0].name, "todo");
		const entries = rFall.read();
		assert.equal(entries.filter((m) => m.method === "session/resume").length, 1, "fallback remounts via session/resume");
		const t2Done = await drive(
			rFall.ag.provider.streamSimple(
				MODEL,
				{ messages: [sys1, userMsg("turn 1"), t1.msg, sysAdd, userMsg('mcp-call: todo {"action":"list"}'), t2.msg, toolResultMsg(toolCallsOf(t2.msg)[0].id, "todo", "ok")] },
				{ sessionId: "dyn-fall" },
			),
		);
		assert.equal(t2Done.msg.stopReason, "stop");
		W.hit("fallback_remount");
	} finally {
		await rFall.ag.closeAll();
	}

	// Disconnected bridge client triggers clean session/resume remount on next turn
	const rReconn = rig({}, { listChangedWaitMs: 60 });
	try {
		const t1 = await drive(rReconn.ag.provider.streamSimple(MODEL, { messages: [sys1, userMsg("mcp-drop")] }, { sessionId: "reconn-1" }));
		assert.equal(t1.msg.stopReason, "stop");
		assert.equal(textOf(t1.msg), "dropped mcp");
		await new Promise((r) => setTimeout(r, 30));
		const t2 = await drive(rReconn.ag.provider.streamSimple(MODEL, { messages: [sys1, userMsg("mcp-drop"), t1.msg, userMsg('mcp-call: desk_show {"path":"p"}')] }, { sessionId: "reconn-1" }));
		assert.equal(t2.msg.stopReason, "toolUse", t2.msg.errorMessage);
		assert.equal(rReconn.read().filter((m) => m.method === "session/resume").length, 1);
		const tc = toolCallsOf(t2.msg)[0];
		const t2Done = await drive(rReconn.ag.provider.streamSimple(MODEL, { messages: [sys1, userMsg("mcp-drop"), t1.msg, userMsg('mcp-call: desk_show {"path":"p"}'), t2.msg, toolResultMsg(tc.id, tc.name, "ok")] }, { sessionId: "reconn-1" }));
		assert.equal(t2Done.msg.stopReason, "stop");
		W.hit("disconnect_remount");
	} finally {
		await rReconn.ag.closeAll();
	}

	// Never-connecting agy remounts at most once (no reconnect loop)
	const rNoConn = rig({ FAKE_AGY_SKIP_MCP: "1" }, { listChangedWaitMs: 30 });
	try {
		const msgs: any[] = [sys1, userMsg("t1")];
		for (let i = 1; i <= 3; i++) {
			if (i > 1) msgs.push(userMsg(`t${i}`));
			const t = await drive(rNoConn.ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: "no-loop" }));
			assert.equal(t.msg.stopReason, "stop");
			msgs.push(t.msg);
		}
		assert.ok(rNoConn.read().filter((m) => m.method === "session/resume").length <= 1, "must remount at most once");
		W.hit("no_reconnect_loop");
	} finally {
		await rNoConn.ag.closeAll();
	}

	W.assertAll(["fast_path", "fallback_remount", "disconnect_remount", "no_reconnect_loop"]);
});

// ============================================================================
// 6. Deferred tools, extension proxy, hiddenDeclarations, abortable waitForRefresh,
//    >32 deferred cap, aborted section updates, and custom preamble resume sync
// ============================================================================

test("deferred tools (direct execution without 13th tool), hiddenDeclarations, abortable waitForRefresh, >32 deferred, aborted section update & custom preamble delta sync", async () => {
	const W = createWitnesses();

	// 6a. Deferred tool runs directly via executeDeferredTool by real name (no synthetic toolUse/proxy round-trip)
	const deferredCalls: { name: string; args: Record<string, unknown>; aborted: boolean }[] = [];
	const rDef = rig(
		{},
		{
			getExtraPiTools: () => ({ deferred: [{ name: "intercom", description: "Intercom", parameters: { type: "object", properties: { msg: { type: "string" } } } }] }),
			executeDeferredTool: async (name, args, signal) => {
				deferredCalls.push({ name, args, aborted: signal.aborted });
				return {
					content: [
						{ type: "text", text: `sent:${String(args.msg ?? "")}` },
						{ type: "image", data: "iVBORw==", mimeType: "image/png" },
					],
				};
			},
		},
	);
	try {
		const m1 = [userMsg('mcp-call: intercom {"msg":"hello"}')];
		const leg1 = await drive(rDef.ag.provider.streamSimple(MODEL, { messages: m1 }, { sessionId: "def-1" }));
		assert.equal(leg1.msg.stopReason, "stop", leg1.msg.errorMessage);
		assert.equal(toolCallsOf(leg1.msg).length, 0, "direct deferred execution must not surface a synthetic 13th tool call");
		assert.equal(textOf(leg1.msg), "mcp-results: intercom:sent:hello[+1img]");
		assert.deepEqual(deferredCalls, [{ name: "intercom", args: { msg: "hello" }, aborted: false }]);
		W.hit("deferred_e2e");
	} finally {
		await rDef.ag.closeAll();
	}

	// 6b-1. Extension registers NO antigravity_deferred_tool (zero 13th tool); extractPiTools(context) is the sole source
	//       of advertised declarations so retained `antigravity` never leaks inactive deferred, hidden, or codemode tools
	await withAntigravityExt(
		{
			activeTools: () => ["read", "codemode", "antigravity"],
			allTools: () => [
				{ name: "read", exposure: "direct", description: "Read" },
				{ name: "antigravity", exposure: "direct", description: "Delegate" },
				{ name: "codemode", exposure: "direct", description: "Codemode" },
				{ name: "desk_show", exposure: "direct", description: "Hidden by codemode" },
				{ name: "intercom", exposure: "deferred", description: "Deferred intercom" },
				{ name: "mcp__blender__look", exposure: "codemode", description: "Blender" },
				{ name: "init_experiment", exposure: "direct", description: "Inactive direct" },
			],
		},
		async ({ tools, provider, readLog }) => {
			assert.equal(tools.has("antigravity_deferred_tool"), false, "extension must not register a 13th antigravity_deferred_tool");
			const declaredTools: PiToolDef[] = [
				{ name: "read", description: "Read", parameters: { type: "object", properties: {} } },
				{ name: "antigravity", description: "Delegate", parameters: { type: "object", properties: {} } },
				{ name: "codemode", description: "Codemode", parameters: { type: "object", properties: {} } },
			];
			const t1 = await drive(
				provider.streamSimple(
					MODEL,
					{ tools: declaredTools, messages: [userMsg('mcp-call: intercom {"msg":"nope"}')] },
					{ sessionId: "ext-sole-source" },
				),
			);
			assert.equal(t1.msg.stopReason, "stop", t1.msg.errorMessage);
			assert.deepEqual(readLog().find((m) => m.mcpConnected === BRIDGE_MCP_SERVER)?.tools, ["codemode"]);
			assert.match(textOf(t1.msg), /Unknown pi tool: "intercom"/, "inactive deferred tool must never be bridged or callable");
			W.hit("retained_antigravity_no_leak");
		},
	);

	// 6b-2. Active tool narrowing / --exclude-tools via declaration removal removes tools cleanly and never leaks deferred tools
	await withAntigravityExt(
		{
			activeTools: () => ["read", "codemode", "todo"],
			allTools: () => [
				{ name: "read", exposure: "direct", description: "Read" },
				{ name: "codemode", exposure: "direct", description: "Codemode" },
				{ name: "todo", exposure: "direct", description: "Todo" },
				{ name: "intercom", exposure: "deferred", description: "Intercom" },
			],
		},
		async ({ provider, readLog }) => {
			const initTools: PiToolDef[] = [
				{ name: "read", description: "Read", parameters: { type: "object", properties: {} } },
				{ name: "codemode", description: "Codemode", parameters: { type: "object", properties: {} } },
				{ name: "todo", description: "Todo", parameters: { type: "object", properties: {} } },
				{ name: "intercom", description: "Intercom", parameters: { type: "object", properties: {} } },
			];
			const m1: any[] = [userMsg("turn 1")];
			const t1 = await drive(provider.streamSimple(MODEL, { tools: initTools, messages: m1 }, { sessionId: "ext-narrow-1" }));
			assert.equal(t1.msg.stopReason, "stop", t1.msg.errorMessage);
			assert.deepEqual(readLog().find((m) => m.mcpConnected === BRIDGE_MCP_SERVER)?.tools, ["codemode", "intercom", "todo"]);

			// Narrow active declarations (as Pi does for --exclude-tools intercom or setActiveTools)
			const sysRemove = { role: "system", content: "", toolsRemoved: [{ name: "intercom" }] };
			const t2 = await drive(
				provider.streamSimple(
					MODEL,
					{ tools: initTools, messages: [...m1, t1.msg, sysRemove, userMsg('mcp-call: intercom {"msg":"blocked"}')] },
					{ sessionId: "ext-narrow-1" },
				),
			);
			assert.equal(t2.msg.stopReason, "stop", t2.msg.errorMessage);
			assert.match(textOf(t2.msg), /Unknown pi tool: "intercom"/, "removed tool must no longer be callable");

			// Remaining declared tool still executes through normal parked toolUse leg
			const m3 = [...m1, t1.msg, sysRemove, userMsg('mcp-call: intercom {"msg":"blocked"}'), t2.msg, userMsg('mcp-call: todo {"action":"list"}')];
			const t3Leg = await drive(provider.streamSimple(MODEL, { tools: initTools, messages: m3 }, { sessionId: "ext-narrow-1" }));
			assert.equal(t3Leg.msg.stopReason, "toolUse", t3Leg.msg.errorMessage);
			const tc = toolCallsOf(t3Leg.msg)[0];
			assert.equal(tc.name, "todo");
			const t3Done = await drive(
				provider.streamSimple(
					MODEL,
					{ tools: initTools, messages: [...m3, t3Leg.msg, toolResultMsg(tc.id, "todo", "todo-ok")] },
					{ sessionId: "ext-narrow-1" },
				),
			);
			assert.equal(t3Done.msg.stopReason, "stop", t3Done.msg.errorMessage);
			assert.equal(textOf(t3Done.msg), "mcp-results: todo:todo-ok");
		},
	);

	// Built-in-only narrowing / PI_KIT_READONLY=1 with inactive deferred tools mounts no bridge
	await withAntigravityExt(
		{
			env: { PI_KIT_READONLY: "1" },
			activeTools: () => ["read", "grep", "find", "ls"],
			allTools: () => [
				{ name: "read", exposure: "direct", description: "Read" },
				{ name: "intercom", exposure: "deferred", description: "Intercom" },
			],
		},
		async ({ provider, readLog }) => {
			const builtins: PiToolDef[] = [
				{ name: "read", description: "Read" },
				{ name: "grep", description: "Grep" },
			];
			const t = await drive(provider.streamSimple(MODEL, { tools: builtins, messages: [userMsg("hi")] }, { sessionId: "ext-narrow-ro" }));
			assert.equal(t.msg.stopReason, "stop", t.msg.errorMessage);
			assert.equal(readLog().find((m) => m.mcpConnected === BRIDGE_MCP_SERVER), undefined, "built-in-only declarations must not mount MCP bridge");
			W.hit("exclude_tools_and_narrowing");
		},
	);

	// 6b-3. Late activation via declaration delta (Pi's tool_search activates a deferred tool by real name;
	//       subsequent calls flow naturally through the native parked-call / turn path)
	await withAntigravityExt(
		{
			activeTools: () => ["read", "tool_search"],
			allTools: () => [
				{ name: "tool_search", exposure: "direct", description: "Search deferred tools" },
				{ name: "intercom", exposure: "deferred", description: "Intercom" },
			],
		},
		async ({ provider, readLog }) => {
			const toolSearchDef: PiToolDef = { name: "tool_search", description: "Search deferred tools", parameters: { type: "object", properties: { query: { type: "string" } } } };
			const intercomDef: PiToolDef = { name: "intercom", description: "Intercom", parameters: { type: "object", properties: { msg: { type: "string" } } } };
			const m1: any[] = [userMsg('mcp-seq: tool_search {"query":"intercom"}\nmcp-seq: intercom {"msg":"hello"}')];
			const leg1 = await drive(provider.streamSimple(MODEL, { tools: [toolSearchDef], messages: m1 }, { sessionId: "ext-late-act" }));
			assert.equal(leg1.msg.stopReason, "toolUse", leg1.msg.errorMessage);
			assert.deepEqual(readLog().find((m) => m.mcpConnected === BRIDGE_MCP_SERVER)?.tools, ["tool_search"]);
			const searchCall = toolCallsOf(leg1.msg)[0];
			assert.equal(searchCall.name, "tool_search");

			// Pi executes tool_search, adds intercom via toolsAdded delta, and resumes the SAME parked turn;
			// the resumed turn immediately calls intercom before any ordinary turn boundary occurs.
			const deltaAdded = { role: "system", content: "", toolsAdded: [intercomDef] };
			const m1Resumed = [...m1, leg1.msg, toolResultMsg(searchCall.id, "tool_search", "activated intercom"), deltaAdded];
			const leg2 = await drive(provider.streamSimple(MODEL, { tools: [toolSearchDef], messages: m1Resumed }, { sessionId: "ext-late-act" }));
			assert.equal(leg2.msg.stopReason, "toolUse", leg2.msg.errorMessage);
			const intercomCall = toolCallsOf(leg2.msg)[0];
			assert.equal(intercomCall.name, "intercom");
			assert.deepEqual(intercomCall.arguments, { msg: "hello" });
			const t1Done = await drive(
				provider.streamSimple(
					MODEL,
					{ tools: [toolSearchDef], messages: [...m1Resumed, leg2.msg, toolResultMsg(intercomCall.id, "intercom", "sent:hello")] },
					{ sessionId: "ext-late-act" },
				),
			);
			assert.equal(t1Done.msg.stopReason, "stop", t1Done.msg.errorMessage);
			assert.equal(textOf(t1Done.msg), "mcp-results: tool_search:activated intercom ; intercom:sent:hello");
			W.hit("late_activation_delta");
		},
	);

	// 6b-4. Parked-turn resumption with a changed tool budget syncs bridge tools + instructions atomically
	//       without blocking on waitForRefresh: a fresh initialize handshake never names a tool as both
	//       available and omitted, and preserves launch-time deckhandFirstHook guidance
	let capturedParkedBridge: Awaited<ReturnType<typeof createPiToolBridge>> | undefined;
	let parkedWaitForRefreshCalls = 0;
	const rParkedBudget = rig(
		{ FAKE_AGY_IGNORE_LIST_CHANGED: "1" },
		{
			launch: () => ({ deckhandFirstHook: true }),
			createBridge: async (tools, cb, opts) => {
				const bridge = await createPiToolBridge(tools, cb, opts);
				const origWait = bridge.waitForRefresh.bind(bridge);
				bridge.waitForRefresh = (...args) => {
					parkedWaitForRefreshCalls++;
					return origWait(...args);
				};
				capturedParkedBridge = bridge;
				return bridge;
			},
		},
	);
	try {
		const deskShow = syntheticTool("desk_show", 400);
		const subTool = syntheticTool("subagent", 500);
		const victimTool = syntheticTool("zz_victim", 2_000);
		const sys1 = { role: "system", content: "You are pi.", toolsAdded: [deskShow, subTool, victimTool] };
		const m1: any[] = [sys1, userMsg('mcp-call: desk_show {"path":"a"}')];
		const leg1 = await drive(rParkedBudget.ag.provider.streamSimple(MODEL, { messages: m1 }, { sessionId: "parked-budget" }));
		assert.equal(leg1.msg.stopReason, "toolUse", leg1.msg.errorMessage);
		assert.ok(capturedParkedBridge);
		const deskCall = toolCallsOf(leg1.msg)[0];
		assert.equal(deskCall.name, "desk_show");

		// Before budget overflow: zz_victim is available and nothing is omitted
		const beforeClient = await connectBridgeClient(capturedParkedBridge);
		try {
			const initBefore = await beforeClient.send("initialize", { protocolVersion: "2024-11-05" });
			const instrBefore: string = initBefore.result.instructions ?? "";
			assert.match(instrBefore, /\bzz_victim\b/);
			assert.doesNotMatch(instrBefore, /Omitted tools \(did not fit within the MCP schema budget\):/);
			assert.match(instrBefore, /invoke_subagent.*blocked/, "launch-time deckhandFirstHook must appear in handshake");
		} finally {
			await beforeClient.close();
		}

		// Parked resumption adds enough tools to push zz_victim out of the 32 KB schema budget
		const fillerTools = Array.from({ length: 32 }, (_, i) => syntheticTool(`pad_${String(i).padStart(2, "0")}`, 1_100));
		const sysOverflow = { role: "system", content: "", toolsAdded: fillerTools };
		const waitCallsBefore = parkedWaitForRefreshCalls;
		const resumed = await drive(
			rParkedBudget.ag.provider.streamSimple(
				MODEL,
				{ messages: [...m1, leg1.msg, toolResultMsg(deskCall.id, "desk_show", "shown"), sysOverflow] },
				{ sessionId: "parked-budget" },
			),
		);
		assert.equal(resumed.msg.stopReason, "stop", resumed.msg.errorMessage);
		assert.equal(parkedWaitForRefreshCalls, waitCallsBefore, "parked resumption must not invoke waitForRefresh");

		// Fresh MCP initialize handshake after parked resumption must agree with tools/list:
		// never name any tool as both available and omitted, and preserve deckhandFirstHook guidance
		const afterClient = await connectBridgeClient(capturedParkedBridge);
		try {
			const initAfter = await afterClient.send("initialize", { protocolVersion: "2024-11-05" });
			const listAfter = await afterClient.send("tools/list");
			const listedNames = new Set<string>(listAfter.result.tools.map((t: any) => t.name));
			const omittedAfter = capturedParkedBridge.omittedTools();
			assert.ok(omittedAfter.includes("zz_victim"), "zz_victim must be pushed into omittedTools after overflow");
			assert.equal(listedNames.has("zz_victim"), false, "zz_victim must not be in tools/list");

			const instrAfter: string = initAfter.result.instructions ?? "";
			const exposedMatch = /live Deckhand and pi extension tools \(([^)]+)\)/.exec(instrAfter);
			assert.ok(exposedMatch, "handshake must list exposed tools");
			const exposedNames = new Set(exposedMatch[1].split(",").map((s) => s.trim()));
			const omittedMatch = /Omitted tools \(did not fit within the MCP schema budget\): ([^.\n]+)\./.exec(instrAfter);
			assert.ok(omittedMatch, "handshake must list omitted tools");
			const handshakeOmitted = new Set(omittedMatch[1].split(",").map((s) => s.trim()));

			assert.equal(handshakeOmitted.has("zz_victim"), true, "zz_victim must be named as omitted");
			assert.equal(exposedNames.has("zz_victim"), false, "zz_victim must NOT also be named as available");
			for (const name of omittedAfter) {
				assert.equal(handshakeOmitted.has(name), true, `omitted tool ${name} must be named in Omitted tools`);
				assert.equal(exposedNames.has(name), false, `omitted tool ${name} must NEVER also appear in exposed tools`);
			}
			for (const name of listedNames) {
				assert.equal(handshakeOmitted.has(name), false, `listed tool ${name} must NOT appear in Omitted tools`);
			}
			assert.match(instrAfter, /invoke_subagent.*blocked/, "parked resumption must preserve launch-time deckhandFirstHook guidance");
			W.hit("parked_resume_budget_handshake");
		} finally {
			await afterClient.close();
		}
	} finally {
		await rParkedBudget.ag.closeAll();
	}

	// 6c. Abortable waitForRefresh with live authenticated client that never re-lists
	const br = await createPiToolBridge([{ name: "desk_show", description: "Show" }], async () => ({ content: [] }));
	try {
		const c = await connectBridgeClient(br);
		try {
			await c.send("tools/list");
			assert.equal(br.setTools([{ name: "desk_show" }, { name: "new_tool" }]), true);
			assert.equal(br.isStale(), true);
			const ac = new AbortController();
			const t0 = Date.now();
			setTimeout(() => ac.abort(), 30);
			assert.equal(await br.waitForRefresh(5000, ac.signal), false);
			const elapsed = Date.now() - t0;
			assert.ok(elapsed >= 20 && elapsed < 500, `waitForRefresh abort took ${elapsed}ms`);
			W.hit("abortable_refresh");
		} finally {
			await c.close();
		}
	} finally {
		await br.close();
	}

	// 6d. >32 deferred tools all bridged and executed directly without dropping, cap warning, or synthetic proxy
	const manyDeferred = Array.from({ length: 34 }, (_, i) => ({ name: `def_${String(i).padStart(2, "0")}`, description: "d" }));
	const rCap = rig(
		{},
		{
			getExtraPiTools: () => ({ deferred: manyDeferred }),
			executeDeferredTool: async (name) => ({ content: [{ type: "text", text: `ran-${name.slice(-2)}` }] }),
		},
	);
	try {
		const m1 = [userMsg('mcp-call: def_33 {"ok":true}')];
		const leg1 = await drive(rCap.ag.provider.streamSimple(MODEL, { messages: m1 }, { sessionId: "pi-cap" }));
		assert.equal(leg1.msg.stopReason, "stop", leg1.msg.errorMessage);
		assert.doesNotMatch(thinkingOf(leg1.msg), /deferred tool bridge cap/);
		assert.equal(toolCallsOf(leg1.msg).length, 0);
		assert.equal(textOf(leg1.msg), "mcp-results: def_33:ran-33");
		W.hit("over_32_deferred");
	} finally {
		await rCap.ag.closeAll();
	}

	// 6d-2. Esc / abort during an in-flight direct deferred tool aborts the deferred tool's AbortSignal cleanly
	let deferredSignalAborted = false;
	const acDefAbort = new AbortController();
	const rDefAbort = rig(
		{},
		{
			getExtraPiTools: () => ({ deferred: [{ name: "slow_def", description: "Slow deferred" }] }),
			executeDeferredTool: async (_name, _args, signal) =>
				await new Promise((resolve) => {
					const onAbort = () => {
						deferredSignalAborted = true;
						resolve({ content: [{ type: "text", text: "aborted" }], isError: true });
					};
					if (signal.aborted) onAbort();
					else {
						signal.addEventListener("abort", onAbort, { once: true });
						queueMicrotask(() => acDefAbort.abort());
					}
				}),
		},
	);
	try {
		const ab = await drive(rDefAbort.ag.provider.streamSimple(MODEL, { messages: [userMsg('mcp-call: slow_def {}')] }, { sessionId: "def-abort", signal: acDefAbort.signal }));
		assert.equal(ab.msg.stopReason, "aborted");
		assert.equal(deferredSignalAborted, true, "aborting turn must abort in-flight direct deferred tool signal");
	} finally {
		await rDefAbort.ag.closeAll();
	}

	// 6d-3. Multi-turn regression: turn 2 ACP disconnect while a deferred call is pending must abort turn 2's signal
	//       (the session-lived MCP callback must read the current turn's signal, never close over turn 1's aborted signal)
	let spawnedAgy: ReturnType<typeof spawn> | undefined;
	let turn2DeferredSignal: AbortSignal | undefined;
	let turn2DeferredAborted = false;
	let turn2DeferredSettled!: () => void;
	const turn2DeferredDone = new Promise<void>((r) => (turn2DeferredSettled = r));
	const rMultiTurnDef = rig(
		{},
		{
			spawnImpl: ((cmd: string, args: string[], opts: any) => {
				spawnedAgy = spawn(cmd, args, opts);
				return spawnedAgy;
			}) as any,
			getExtraPiTools: () => ({ deferred: [{ name: "slow_def", description: "Slow deferred" }] }),
			executeDeferredTool: async (_name, args, signal) => {
				if (args.turn === 1) return { content: [{ type: "text", text: "turn1-ok" }] };
				turn2DeferredSignal = signal;
				return await new Promise((resolve) => {
					const onAbort = () => {
						turn2DeferredAborted = true;
						turn2DeferredSettled();
						resolve({ content: [{ type: "text", text: "turn2-aborted" }], isError: true });
					};
					if (signal.aborted) onAbort();
					else {
						signal.addEventListener("abort", onAbort, { once: true });
						// Simulate abrupt ACP disconnect on turn 2 while the deferred tool is pending
						queueMicrotask(() => spawnedAgy?.kill("SIGKILL"));
					}
				});
			},
		},
	);
	try {
		const m1 = [userMsg('mcp-call: slow_def {"turn":1}')];
		const t1 = await drive(rMultiTurnDef.ag.provider.streamSimple(MODEL, { messages: m1 }, { sessionId: "multi-turn-def" }));
		assert.equal(t1.msg.stopReason, "stop", t1.msg.errorMessage);
		assert.equal(textOf(t1.msg), "mcp-results: slow_def:turn1-ok");

		const t2 = await drive(
			rMultiTurnDef.ag.provider.streamSimple(MODEL, { messages: [...m1, t1.msg, userMsg('mcp-call: slow_def {"turn":2}')] }, { sessionId: "multi-turn-def" }),
		);
		assert.equal(t2.msg.stopReason, "error");
		let abortWaitTimer: NodeJS.Timeout | undefined;
		try {
			await Promise.race([
				turn2DeferredDone,
				new Promise<void>((_, rej) => {
					abortWaitTimer = setTimeout(() => rej(new Error("turn 2 deferred tool AbortSignal was never aborted on ACP disconnect")), 1000);
				}),
			]);
		} finally {
			if (abortWaitTimer) clearTimeout(abortWaitTimer);
		}
		assert.equal(turn2DeferredSignal?.aborted, true, "turn 2 deferred tool signal must abort when turn 2 disconnects");
		assert.equal(turn2DeferredAborted, true);
	} finally {
		await rMultiTurnDef.ag.closeAll();
	}

	// 6d-4. End-of-turn compaction must NOT run while a direct deferred tool is still in flight
	let capturedBridgeForCompact: Awaited<ReturnType<typeof createPiToolBridge>> | undefined;
	let eotDeferredStarted!: () => void;
	const eotDeferredStartedP = new Promise<void>((r) => (eotDeferredStarted = r));
	let eotDeferredSignal: AbortSignal | undefined;
	const rEotCompact = rig(
		{},
		{
			compactionThreshold: () => 300_000,
			createBridge: async (tools, cb, opts) => {
				capturedBridgeForCompact = await createPiToolBridge(tools, cb, opts);
				return capturedBridgeForCompact;
			},
			getExtraPiTools: () => ({ deferred: [{ name: "slow_def", description: "Slow deferred" }] }),
			executeDeferredTool: async (_name, _args, signal) => {
				eotDeferredSignal = signal;
				eotDeferredStarted();
				return await new Promise((resolve) => {
					const done = () => resolve({ content: [{ type: "text", text: "stopped" }], isError: true });
					if (signal.aborted) done();
					else signal.addEventListener("abort", done, { once: true });
				});
			},
		},
	);
	try {
		// Turn 1 opens the session & bridge cleanly
		const m1 = [userMsg("hello")];
		const t1 = await drive(rEotCompact.ag.provider.streamSimple(MODEL, { messages: m1 }, { sessionId: "eot-def-compact" }));
		assert.equal(t1.msg.stopReason, "stop", t1.msg.errorMessage);
		assert.ok(capturedBridgeForCompact);

		// Connect a side client and launch an in-flight deferred tool during turn 2 (which crosses compaction threshold on end_turn)
		const sideClient = await connectBridgeClient(capturedBridgeForCompact);
		try {
			await sideClient.send("tools/list");
			let inflightCall: Promise<any> | undefined;
			const t2 = await drive(
				rEotCompact.ag.provider.streamSimple(
					MODEL,
					{ messages: [...m1, t1.msg, userMsg("occupancy:410000")] },
					{
						sessionId: "eot-def-compact",
						onPayload: async () => {
							if (!inflightCall) {
								inflightCall = sideClient.send("tools/call", { name: "slow_def", arguments: {} }).catch(() => {});
								await eotDeferredStartedP;
							}
						},
					},
				),
			);
			assert.equal(t2.msg.stopReason, "stop", t2.msg.errorMessage);
			// End-of-turn /compact must NOT have been sent while slow_def was in flight
			const compactPrompts = rEotCompact
				.read()
				.filter((m) => m.method === "session/prompt" && m.params?.prompt?.some((b: any) => b.text === "/compact"));
			assert.equal(compactPrompts.length, 0, "end-of-turn compaction must skip when a deferred tool is in flight");
			assert.equal(eotDeferredSignal?.aborted, true, "turn finally must abort the lingering turn 2 deferred tool");
			await inflightCall;
		} finally {
			await sideClient.close();
		}
	} finally {
		await rEotCompact.ag.closeAll();
	}

	// 6e. Aborted system-section update does not advance lastSectionHashes
	const rSec = rig();
	try {
		const sys1 = { role: "system", content: "", sections: { skills: "base" }, toolsAdded: [{ name: "desk_show", description: "Show", parameters: { type: "object", properties: {} } }] };
		const msgs: any[] = [sys1, userMsg("turn 1")];
		const t1 = await drive(rSec.ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: "sec-abort" }));
		assert.equal(t1.msg.stopReason, "stop");
		msgs.push(t1.msg);

		const sys2 = { role: "system", content: "", sections: { autoresearch: "NEW INSTRUCTIONS" } };
		const ac = new AbortController();
		const ab = await drive(
			rSec.ag.provider.streamSimple(MODEL, { messages: [...msgs, sys2, userMsg("aborted")] }, { sessionId: "sec-abort", signal: ac.signal, onPayload: () => ac.abort() }),
		);
		assert.equal(ab.msg.stopReason, "aborted");

		const t2 = await drive(rSec.ag.provider.streamSimple(MODEL, { messages: [...msgs, sys2, userMsg("real turn 2")] }, { sessionId: "sec-abort" }));
		assert.equal(t2.msg.stopReason, "stop");
		const prompts = rSec.read().filter((m) => m.method === "session/prompt");
		assert.equal(prompts.length, 2);
		const p2Text = prompts[1].params.prompt.map((b: any) => b.text ?? "").join("\n");
		assert.match(p2Text, /Deckhand pi session instructions updated[\s\S]*NEW INSTRUCTIONS/);
		W.hit("aborted_section_preserved");
	} finally {
		await rSec.ag.closeAll();
	}

	// 6f. Custom sections.preamble delta-syncs across resumed sessions
	const ledgerDir = makeDir("preamble-resume-");
	const makeSys = (preamble: string) => ({
		role: "system",
		content: "",
		sections: { preamble, skills: "<available_skills><skill><name>worktree-discipline</name></skill></available_skills>" },
	});
	const promptTexts = (entries: any[]) =>
		entries.filter((m) => m.method === "session/prompt").map((m) => m.params.prompt.filter((b: any) => b.type === "text").map((b: any) => b.text).join("\n"));
	const pV1 = '<active_agent name="deckhand.worker"/>\n\nWorker instructions v1.';
	const pV2 = '<active_agent name="deckhand.worker"/>\n\nWorker instructions v2.';
	let a1: any;
	let a2: any;
	let sid = "";
	const rp1 = rig({}, { ledgerDir });
	try {
		a1 = (await drive(rp1.ag.provider.streamSimple(MODEL, { messages: [makeSys(pV1), userMsg("task 1")] }, { sessionId: "pre-1" }))).msg;
		sid = a1.responseId;
		assert.match(rp1.read().find((m) => m.method === "session/new")?.params?._meta?.antigravity?.systemPrompt?.append ?? "", /Worker instructions v1\./);
	} finally {
		await rp1.ag.closeAll();
	}
	const rp2 = rig({}, { ledgerDir });
	try {
		a2 = (await drive(rp2.ag.provider.streamSimple(MODEL, { messages: [makeSys(pV1), userMsg("task 1"), a1, userMsg("follow up")] }, { sessionId: "pre-2" }))).msg;
		assert.equal(a2.responseId, sid);
		assert.equal(promptTexts(rp2.read()).at(-1), "follow up");
	} finally {
		await rp2.ag.closeAll();
	}
	const rp3 = rig({}, { ledgerDir });
	try {
		const a3 = (await drive(rp3.ag.provider.streamSimple(MODEL, { messages: [makeSys(pV2), userMsg("task 1"), a1, userMsg("follow up"), a2, userMsg("after update")] }, { sessionId: "pre-3" }))).msg;
		assert.equal(a3.responseId, sid);
		const p3 = promptTexts(rp3.read()).at(-1)!;
		assert.match(p3, /\[Deckhand pi session instructions updated\][\s\S]*Worker instructions v2\./);
		assert.doesNotMatch(p3, /worktree-discipline/);
		W.hit("preamble_delta_resume");
	} finally {
		await rp3.ag.closeAll();
	}

	W.assertAll([
		"deferred_e2e",
		"retained_antigravity_no_leak",
		"exclude_tools_and_narrowing",
		"late_activation_delta",
		"parked_resume_budget_handshake",
		"abortable_refresh",
		"over_32_deferred",
		"aborted_section_preserved",
		"preamble_delta_resume",
	]);
});

// ============================================================================
// 7. Profile layout, native plugin skill dedup, hooks.json lifecycle, and
//    managed session agent files + agyArgs
// ============================================================================

test("profile management: native plugin skill dedup, withdrawn deckhand-skills, hooks.json upgrades/opt-out/symlinks/inPlace, session agents & agyArgs", async () => {
	const W = createWitnesses();
	const root = makeDir("prof-root-");
	const fakeHome = makeDir("prof-home-");
	const acct: Account = { name: "default", method: "oauth-personal" };

	// 7a. Native plugin skill dedup via real profileOf() layout (both explicit profileDir & ledgerDir fallback)
	const prof = prepareProfile(root, acct, fakeHome);
	assert.equal(prof.inPlace, false);
	assert.equal(prof.deckhandFirstHook, true);
	const dedupLedger = path.join(prof.acpDir, "deckhand-sessions");
	mkdirSync(dedupLedger, { recursive: true });
	const pluginSkillDir = path.join(prof.geminiHome, "config", "plugins", "deckhand-skills", "skills", "native-one");
	mkdirSync(pluginSkillDir, { recursive: true });
	writeFileSync(path.join(pluginSkillDir, "SKILL.md"), "---\nname: native-one\n---\n");
	for (const passProfileDir of [true, false]) {
		const rDedup = rig({}, { ledgerDir: dedupLedger, ...(passProfileDir ? { profileDir: prof.geminiHome } : {}) });
		try {
			const sys = {
				role: "system",
				content: "",
				sections: { skills: "<available_skills><skill><name>native-one</name></skill><skill><name>pi-only</name></skill></available_skills>" },
			};
			const t = await drive(rDedup.ag.provider.streamSimple(MODEL, { messages: [sys, userMsg("hi")] }, { sessionId: `dedup-${passProfileDir}` }));
			assert.equal(t.msg.stopReason, "stop");
			const append = rDedup.read().find((m) => m.method === "session/new")?.params?._meta?.antigravity?.systemPrompt?.append ?? "";
			assert.match(append, /pi-only/);
			assert.doesNotMatch(append, /native-one/);
		} finally {
			await rDedup.ag.closeAll();
		}
	}
	assert.equal(profileOf(root, acct).geminiHome, prof.geminiHome);
	W.hit("plugin_skill_dedup");

	// 7b. prepareProfile never recreates withdrawn deckhand-skills plugin symlink
	const wpRoot = makeDir("withdrawn-");
	const wpHome = path.join(wpRoot, "home");
	const wpProf = prepareProfile(wpRoot, acct, wpHome);
	const wpLink = path.join(wpProf.geminiHome, "config", "plugins", "deckhand-skills");
	const userPlugin = path.join(wpHome, ".gemini", "config", "plugins", "deckhand-skills");
	mkdirSync(userPlugin, { recursive: true });
	mkdirSync(path.dirname(wpLink), { recursive: true });
	symlinkSync(userPlugin, wpLink);
	rmSync(wpLink);
	prepareProfile(wpRoot, acct, wpHome);
	assert.equal(lstatSync(wpLink, { throwIfNoEntry: false }), undefined);
	W.hit("withdrawn_plugin_not_recreated");

	// 7b2. prepareProfile({ managedOnly: true }) skips linking ~/.gemini user config and unlinks prior symlinks (never real files or inPlace)
	const moRoot = makeDir("managed-only-");
	const moHome = path.join(moRoot, "home");
	mkdirSync(path.join(moHome, ".gemini", "config", "skills"), { recursive: true });
	writeFileSync(path.join(moHome, ".gemini", "AGENTS.md"), "# user agents\n");
	const moProf = prepareProfile(moRoot, acct, moHome);
	assert.equal(lstatSync(path.join(moProf.geminiHome, "AGENTS.md")).isSymbolicLink(), true);
	assert.equal(lstatSync(path.join(moProf.geminiHome, "config", "skills")).isSymbolicLink(), true);
	writeFileSync(path.join(moProf.geminiHome, "GEMINI.md"), "# real file in profile\n");
	prepareProfile(moRoot, acct, moHome, { managedOnly: true });
	assert.equal(lstatSync(path.join(moProf.geminiHome, "AGENTS.md"), { throwIfNoEntry: false }), undefined);
	assert.equal(lstatSync(path.join(moProf.geminiHome, "config", "skills"), { throwIfNoEntry: false }), undefined);
	assert.equal(readFileSync(path.join(moProf.geminiHome, "GEMINI.md"), "utf8"), "# real file in profile\n");
	assert.equal(readFileSync(path.join(moHome, ".gemini", "AGENTS.md"), "utf8"), "# user agents\n");
	const moInPlace = path.join(moHome, ".gemini");
	prepareProfile(moRoot, { name: "own", method: "oauth-personal", dir: moInPlace }, moHome, { managedOnly: true });
	assert.equal(readFileSync(path.join(moInPlace, "AGENTS.md"), "utf8"), "# user agents\n");

	// Symlinked intermediate directory (config/ -> another account's config/) must NEVER unlink symlinks inside the target.
	const otherCfg = path.join(moRoot, "other-account-config");
	mkdirSync(otherCfg, { recursive: true });
	const otherSkillsLink = path.join(otherCfg, "skills");
	symlinkSync(path.join(moHome, ".gemini", "config", "skills"), otherSkillsLink);
	rmSync(path.join(moProf.geminiHome, "config"), { recursive: true, force: true });
	symlinkSync(otherCfg, path.join(moProf.geminiHome, "config"));
	prepareProfile(moRoot, acct, moHome, { managedOnly: true });
	assert.equal(lstatSync(otherSkillsLink).isSymbolicLink(), true, "symlinked config/ must not unlink skills inside another dir");
	assert.equal(readlinkSync(otherSkillsLink), path.join(moHome, ".gemini", "config", "skills"));
	// Symlinked profile root itself must also be a strict no-op in unlinkUserConfig.
	const otherProf = path.join(moRoot, "other-profile");
	mkdirSync(otherProf, { recursive: true });
	symlinkSync(path.join(moHome, ".gemini", "AGENTS.md"), path.join(otherProf, "AGENTS.md"));
	const symProf = path.join(moRoot, "sym-profile");
	symlinkSync(otherProf, symProf);
	unlinkUserConfig(symProf, moInPlace);
	assert.equal(lstatSync(path.join(otherProf, "AGENTS.md")).isSymbolicLink(), true, "symlinked profile root must not unlink target links");

	// 7c. hooks.json lifecycle: 0600, idempotent (mtime/ino), 4->3 & #331->nodelegate upgrades, enabled:false, bad JSON, symlinks, inPlace
	const hRoot = makeDir("df-hooks-");
	const hProf = prepareProfile(hRoot, acct, fakeHome);
	const hooksFile = path.join(hProf.geminiHome, "config", "hooks.json");
	assert.equal(lstatSync(path.join(hProf.geminiHome, "config")).isSymbolicLink(), false);
	assert.equal(statSync(hooksFile).mode & 0o777, 0o600);
	assert.deepEqual(JSON.parse(readFileSync(hooksFile, "utf8"))[DECKHAND_FIRST_HOOK_NAME], buildDeckhandFirstHookEntry());

	// Idempotent check
	const oldTime = new Date("2025-01-01T00:00:00Z");
	utimesSync(hooksFile, oldTime, oldTime);
	const st1 = statSync(hooksFile);
	assert.equal(prepareProfile(hRoot, acct, fakeHome).deckhandFirstHook, true);
	assert.equal(statSync(hooksFile).ino, st1.ino);
	assert.equal(statSync(hooksFile).mtimeMs, st1.mtimeMs);

	// Upgrades 4-matcher AND legacy #331 3-matcher while preserving custom entries & key order
	const customA = { PreToolUse: [{ matcher: "^custom_a$", hooks: [{ type: "command", command: "echo a", timeout: 3 }] }] };
	const customB = { PostToolUse: [{ matcher: "^custom_b$", hooks: [{ type: "command", command: "echo b", timeout: 7 }] }] };
	for (const staleEntry of [
		{ PreToolUse: [...buildDeckhandFirstHookEntry().PreToolUse, { matcher: "^ask_question$", hooks: [{ type: "command", command: "echo old", timeout: 5 }] }] },
		{
			PreToolUse: AGY_DECKHAND_FIRST_RULES.map((r) => ({
				matcher: `^${r.builtin}$`,
				hooks: [{ type: "command", command: `cat >/dev/null; grep -qxF ${r.builtin} "$DECKHAND_AGY_FIRST" && printf '{"decision":"deny"}' || printf '{"decision":"allow"}'`, timeout: 5 }],
			})),
		},
	]) {
		writeFileSync(hooksFile, `${JSON.stringify({ "custom-first": customA, [DECKHAND_FIRST_HOOK_NAME]: staleEntry, "custom-last": customB }, null, 2)}\n`, { mode: 0o644 });
		assert.equal(ensureDeckhandFirstHook(hProf.geminiHome), true);
		assert.equal(statSync(hooksFile).mode & 0o777, 0o600);
		const merged = JSON.parse(readFileSync(hooksFile, "utf8"));
		assert.deepEqual(Object.keys(merged), ["custom-first", DECKHAND_FIRST_HOOK_NAME, "custom-last"]);
		assert.deepEqual(merged["custom-first"], customA);
		assert.deepEqual(merged["custom-last"], customB);
		assert.deepEqual(merged[DECKHAND_FIRST_HOOK_NAME], buildDeckhandFirstHookEntry());
	}

	// enabled:false opt-out preserved, upgraded in place, idempotent, returns false
	writeFileSync(
		hooksFile,
		`${JSON.stringify({ "custom-first": customA, [DECKHAND_FIRST_HOOK_NAME]: { enabled: false, PreToolUse: [] } }, null, 2)}\n`,
		{ mode: 0o600 },
	);
	assert.equal(prepareProfile(hRoot, acct, fakeHome).deckhandFirstHook, false);
	assert.deepEqual(JSON.parse(readFileSync(hooksFile, "utf8"))[DECKHAND_FIRST_HOOK_NAME], { enabled: false, ...buildDeckhandFirstHookEntry() });
	utimesSync(hooksFile, oldTime, oldTime);
	const optBefore = statSync(hooksFile);
	assert.equal(ensureDeckhandFirstHook(hProf.geminiHome), false);
	assert.equal(statSync(hooksFile).mtimeMs, optBefore.mtimeMs);

	// Fail-open on invalid JSON / non-objects & symlinks (hooks.json and config/)
	for (const bad of ["{not-json", "[]", '"hello"', "42", "null"]) {
		const d = makeDir("df-bad-");
		mkdirSync(path.join(d, "config"), { mode: 0o700 });
		const f = path.join(d, "config", "hooks.json");
		writeFileSync(f, bad, { mode: 0o600 });
		assert.equal(ensureDeckhandFirstHook(d), false);
		assert.equal(readFileSync(f, "utf8"), bad);
	}
	const symFileProf = makeDir("df-symf-");
	const symTarget = path.join(TMP_ROOT, "df-symf-target.json");
	writeFileSync(symTarget, '{"keep":true}\n', { mode: 0o600 });
	mkdirSync(path.join(symFileProf, "config"), { mode: 0o700 });
	symlinkSync(symTarget, path.join(symFileProf, "config", "hooks.json"));
	assert.equal(ensureDeckhandFirstHook(symFileProf), false);
	assert.equal(readlinkSync(path.join(symFileProf, "config", "hooks.json")), symTarget);
	assert.equal(readFileSync(symTarget, "utf8"), '{"keep":true}\n');

	const symCfgProf = makeDir("df-symc-");
	const symCfgTarget = makeDir("df-symc-t-");
	symlinkSync(symCfgTarget, path.join(symCfgProf, "config"));
	assert.equal(ensureDeckhandFirstHook(symCfgProf), false);
	assert.equal(existsSync(path.join(symCfgTarget, "hooks.json")), false);

	// inPlace untouched
	const inPlaceDir = makeDir("df-inplace-");
	const inPlaceProf = prepareProfile(hRoot, { name: "own", method: "oauth-personal", dir: inPlaceDir }, fakeHome);
	assert.equal(inPlaceProf.inPlace, true);
	assert.equal(inPlaceProf.deckhandFirstHook, false);
	assert.equal(inPlaceProf.piAgent, false);
	assert.equal(existsSync(path.join(inPlaceDir, "config")), false);
	W.hit("hooks_json_lifecycle");

	// 7d. Each managed session installs only its own agent. Both share the same write safeguards.
	const normalProf = prepareProfile(makeDir("normal-"), acct, fakeHome);
	const ntRoot = makeDir("notools-");
	const ntProf = prepareProfile(ntRoot, acct, fakeHome, { noTools: true });
	assert.deepEqual([normalProf.piAgent, normalProf.noToolsAgent], [true, false]);
	assert.deepEqual([ntProf.piAgent, ntProf.noToolsAgent], [false, true]);
	for (const [profile, name, ensure] of [
		[normalProf, DECKHAND_PI_AGENT_NAME, ensurePiAgent],
		[ntProf, DECKHAND_NOTOOLS_AGENT_NAME, ensureNoToolsAgent],
	] as const) {
		const config = path.join(profile.geminiHome, "config");
		const agents = path.join(config, "agents");
		const agentFile = path.join(agents, `${name}.md`);
		assert.deepEqual(readdirSync(agents), [`${name}.md`]);
		for (const dir of [config, agents]) assert.equal(statSync(dir).mode & 0o777, 0o700);
		assert.equal(statSync(agentFile).mode & 0o777, 0o600);
		const content = readFileSync(agentFile, "utf8");
		if (profile === normalProf) {
			assert.match(content, /^---\nname: deckhand-pi\ndescription: .+\ninheritMcp: true\ntools: \[read_file, edit_file, write_file, run_command, manage_task\]\n---\n/);
		} else {
			assert.match(content, /^---\nname: deckhand-notools\n[\s\S]*\ntools: \[\]\n---/);
		}
		utimesSync(agentFile, oldTime, oldTime);
		const before = statSync(agentFile);
		assert.equal(ensure(profile.geminiHome), true);
		assert.equal(statSync(agentFile).ino, before.ino);
		assert.equal(statSync(agentFile).mtimeMs, before.mtimeMs);
		writeFileSync(agentFile, "outdated");
		assert.equal(ensure(profile.geminiHome), true);
		assert.notEqual(statSync(agentFile).ino, before.ino, "replace atomically");
		assert.equal(readFileSync(agentFile, "utf8"), content);

		for (const component of ["config", "config/agents", `config/agents/${name}.md`]) {
			const home = makeDir("agent-sym-");
			const link = path.join(home, component);
			const file = component.endsWith(".md");
			const target = file ? path.join(home, "sentinel.md") : makeDir("agent-target-");
			if (file) writeFileSync(target, "keep-me\n");
			mkdirSync(path.dirname(link), { recursive: true });
			symlinkSync(target, link);
			assert.equal(ensure(home), false, `symlink ${component} must be refused`);
			assert.equal(readlinkSync(link), target);
			if (file) assert.equal(readFileSync(target, "utf8"), "keep-me\n");
			else assert.deepEqual(readdirSync(target), []);
		}
	}
	const inPlaceNtDir = makeDir("nt-inplace-");
	const inPlaceNt = prepareProfile(ntRoot, { name: "own", method: "oauth-personal", dir: inPlaceNtDir }, fakeHome, { noTools: true });
	assert.equal(inPlaceNt.noToolsAgent, false);
	assert.equal(existsSync(path.join(inPlaceNtDir, "config")), false);

	const normalArgs = ["acp", "--gemini-dir", normalProf.geminiHome, "--app-data-dir", "antigravity-acp"];
	assert.deepEqual(agyArgs(normalProf), normalArgs);
	assert.deepEqual(agyArgs(normalProf, false, { piAgent: true }), [...normalArgs, "--include-default-customizations=false", "--agent", "deckhand-pi"]);
	assert.deepEqual(agyArgs(normalProf, true, { piAgent: true }), [...normalArgs, "--login"]);
	assert.deepEqual(agyArgs(inPlaceProf, false, { piAgent: true }), agyArgs(inPlaceProf));
	const baseArgs = ["acp", "--gemini-dir", ntProf.geminiHome, "--app-data-dir", "antigravity-acp"];
	assert.deepEqual(agyArgs(ntProf), baseArgs);
	assert.deepEqual(agyArgs(ntProf, false, { noTools: true, noToolsAgent: true, piAgent: true }), [...baseArgs, "--include-default-customizations=false", "--agent", DECKHAND_NOTOOLS_AGENT_NAME]);
	assert.deepEqual(agyArgs(inPlaceNt, false, { noTools: true, noToolsAgent: false }), ["acp", "--gemini-dir", inPlaceNt.geminiHome, "--app-data-dir", "antigravity-acp", "--include-default-customizations=false"]);
	assert.deepEqual(agyArgs(ntProf, true, { noTools: true, noToolsAgent: true }), [...baseArgs, "--login"]);
	W.hit("notools_and_args");

	W.assertAll(["plugin_skill_dedup", "withdrawn_plugin_not_recreated", "hooks_json_lifecycle", "notools_and_args"]);
});

// ============================================================================
// 8. Pure-POSIX hook /bin/sh contract matrix (Deckhand-first + no-delegation
//    + empty PATH="", plain > nodelegate, missing newline, large & multi-line stdin)
// ============================================================================

test("hook /bin/sh contract matrix: pure-POSIX PATH='', plain > nodelegate precedence, exact-line match, missing newline, large & multi-line stdin, always exit 0", async () => {
	const W = createWitnesses();
	const dir = makeDir("hook-sh-");
	const denyFile = path.join(dir, "deny-tools");
	const missingFile = path.join(dir, "does-not-exist");
	const emptyFile = path.join(dir, "empty");
	const unreadableFile = path.join(dir, "unreadable");
	writeFileSync(emptyFile, "", { mode: 0o600 });
	writeFileSync(unreadableFile, PLAIN_DENY_BODY, { mode: 0o000 });

	const multiLineStdin = '{\n  "tool": "invoke_subagent",\n  "args": {\n    "prompt": "line 1\\nline 2"\n  }\n}';
	const bigStdin = `{"tool":"invoke_subagent","pad":"${"A".repeat(70_000)}"}\n`;

	const runCase = async (cmd: string, envVal: string | undefined, stdin: string) => {
		const env: NodeJS.ProcessEnv = { PATH: "" };
		if (envVal !== undefined) env[DECKHAND_AGY_FIRST_ENV] = envVal;
		const res = await runHookSh(cmd, env, stdin);
		assert.equal(res.error, undefined, `sh error: ${res.error}`);
		assert.equal(res.status, 0, `hook must exit 0 (got ${res.status}): ${res.stderr}`);
		const trimmed = res.stdout.trim();
		assert.notEqual(trimmed, "{}", "PreToolUse hook must never print {}");
		return { raw: trimmed, parsed: JSON.parse(trimmed) as { decision: string; reason?: string } };
	};

	try {
		for (const rule of AGY_DECKHAND_FIRST_RULES) {
			const cmd = buildDeckhandFirstHookCommand(rule);
			assert.doesNotMatch(cmd, /\b(cat|grep)\b/, "pure POSIX: no external cat/grep");
			assert.match(cmd, /exit 0/);

			// Declarative body -> expected decision/reason matrix under PATH=""
			const bodyMatrix: [string, string, "deny" | "allow", string | undefined, string][] = [
				["plain", `${rule.builtin}\n`, "deny", rule.reason, multiLineStdin],
				["plain_no_nl", `${rule.builtin}`, "deny", rule.reason, multiLineStdin],
				["plain_big_stdin", `${rule.builtin}\n`, "deny", rule.reason, bigStdin],
				["nodelegate", `nodelegate:${rule.builtin}\n`, "deny", rule.noDelegateReason, multiLineStdin],
				["nodelegate_no_nl", `nodelegate:${rule.builtin}`, "deny", rule.noDelegateReason, multiLineStdin],
				["plain_beats_nodelegate", `nodelegate:${rule.builtin}\nother_tool\n${rule.builtin}\n`, "deny", rule.reason, `${multiLineStdin}\n`],
				["plain_beats_nodelegate_no_nl", `nodelegate:${rule.builtin}\n${rule.builtin}`, "deny", rule.reason, multiLineStdin],
				["prefix_suffix_ignored", `${rule.builtin}_extra\npre_${rule.builtin}\nnodelegate:${rule.builtin}_x\n`, "allow", undefined, multiLineStdin],
			];
			for (const [label, body, decision, reason, stdin] of bodyMatrix) {
				writeFileSync(denyFile, body, { mode: 0o600 });
				const out = await runCase(cmd, denyFile, stdin);
				assert.equal(out.parsed.decision, decision, `${rule.builtin} ${label}`);
				if (decision === "deny") assert.equal(out.parsed.reason, reason, `${rule.builtin} ${label} reason`);
				else assert.equal(out.raw, '{"decision":"allow"}', `${rule.builtin} ${label} exact allow`);
			}
			W.hit(`rule_${rule.builtin}`);

			// Fail-open non-deny paths under PATH=""
			for (const [label, envVal] of [
				["missing", missingFile],
				["unreadable", unreadableFile],
				["empty", emptyFile],
				["directory", dir],
				["unset", undefined],
				["empty-env", ""],
			] as const) {
				const out = await runCase(cmd, envVal, multiLineStdin);
				assert.equal(out.raw, '{"decision":"allow"}', `${rule.builtin} ${label}`);
			}
		}
		W.hit("fail_open_paths");
	} finally {
		chmodSync(unreadableFile, 0o600);
	}

	W.assertAll([...AGY_DECKHAND_FIRST_RULES.map((r) => `rule_${r.builtin}`), "fail_open_paths"]);
});

// ============================================================================
// 9. Deckhand-first & no-delegation E2E + r1 items 1-4 + r2
// ============================================================================

test("deckhand-first & no-delegation E2E matrix: managed, skip-MCP, no-bridge, opt-out/inPlace, readonly, PI_SUBAGENT_CHILD, and extension wiring", async () => {
	const W = createWitnesses();
	const subTool: PiToolDef = { name: "subagent", description: "Subagent", parameters: { type: "object", properties: {} } };
	const askTool: PiToolDef = { name: "ask_user", description: "Ask", parameters: { type: "object", properties: {} } };

	const runE2E = async (opts: {
		sessionEnv?: Record<string, string | undefined>;
		fakeEnv?: Record<string, string>;
		tools: PiToolDef[];
		profileKind?: "managed" | "inPlace" | "brokenHook" | "disabledHook";
		liveRemoveSubagent?: boolean;
	}) =>
		withEnv(opts.sessionEnv ?? {}, async () => {
			const root = makeDir("df-e2e-root-");
			const fakeHome = makeDir("df-e2e-home-");
			const cwd = makeDir("df-e2e-cwd-");
			const log = path.join(TMP_ROOT, `df-e2e-${seq++}.jsonl`);
			let acct: Account = { name: "default", method: "gemini-api-key" };
			if (opts.profileKind === "inPlace") acct = { name: "own", method: "gemini-api-key", dir: makeDir("df-inplace-") };
			else if (opts.profileKind === "brokenHook") {
				const p0 = profileOf(root, acct);
				mkdirSync(path.join(p0.geminiHome, "config"), { recursive: true, mode: 0o700 });
				writeFileSync(path.join(p0.geminiHome, "config", "hooks.json"), "not-json", { mode: 0o600 });
			} else if (opts.profileKind === "disabledHook") {
				const p0 = profileOf(root, acct);
				mkdirSync(path.join(p0.geminiHome, "config"), { recursive: true, mode: 0o700 });
				writeFileSync(path.join(p0.geminiHome, "config", "hooks.json"), `${JSON.stringify({ [DECKHAND_FIRST_HOOK_NAME]: { enabled: false } })}\n`, { mode: 0o600 });
			}
			const ag = createAntigravity({
				agyPath: FAKE_AGY,
				cwd: () => cwd,
				keyAuth: true,
				launch: (key, lOpts) => {
					const p = prepareProfile(root, acct, fakeHome);
					return {
						args: agyArgs(p),
						env: agyEnvFor(acct, p, key, { PATH: process.env.PATH, HOME: fakeHome, FAKE_AGY_LOG: log, DECKHAND_TOKEN: "must-not-leak", ...opts.fakeEnv }, p.tmpDir, lOpts),
						authMethod: acct.method,
						deckhandFirstHook: p.deckhandFirstHook === true,
					};
				},
				approvals: () => ({ cwd, hasUI: false, readonly: false, mode: "allow" }),
			});
			try {
				const sid = `df-${seq++}`;
				const msgs: any[] = [{ role: "system", content: "You are pi.", ...(opts.tools.length ? { toolsAdded: opts.tools } : {}) }, userMsg("read-deny-list")];
				const res = await drive(ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: sid, apiKey: "fake-key" }));
				assert.equal(res.msg.stopReason, "stop", res.msg.errorMessage);
				const deny = JSON.parse(textOf(res.msg).replace(/^deny-list:/, ""));
				let deny2: any;
				if (opts.liveRemoveSubagent) {
					msgs.push(res.msg, { role: "system", content: "", toolsRemoved: [{ name: "subagent" }] }, userMsg("read-deny-list"));
					const r2 = await drive(ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: sid, apiKey: "fake-key" }));
					assert.equal(r2.msg.stopReason, "stop", r2.msg.errorMessage);
					deny2 = JSON.parse(textOf(r2.msg).replace(/^deny-list:/, ""));
				}
				const entries = readJsonl(log);
				const starts = entries.filter((m) => m.argv);
				const start = starts[0];
				const append = entries.find((m) => m.method === "session/new")?.params?._meta?.antigravity?.systemPrompt?.append ?? "";
				return { deny, deny2, start, starts, entries, append };
			} finally {
				await ag.closeAll();
			}
		});

	// Matrix covering managed, skip-MCP, no-bridge, inPlace, brokenHook, disabledHook, readonly, PI_SUBAGENT_CHILD
	const cases: {
		id: string;
		sessionEnv?: Record<string, string | undefined>;
		fakeEnv?: Record<string, string>;
		tools: PiToolDef[];
		profileKind?: "managed" | "inPlace" | "brokenHook" | "disabledHook";
		liveRemoveSubagent?: boolean;
		expectPath: boolean;
		expectBody: string | null;
		expectAppendRe?: RegExp;
		forbidAppendRe?: RegExp;
	}[] = [
		{ id: "ord_managed", tools: [subTool, askTool], profileKind: "managed", liveRemoveSubagent: true, expectPath: true, expectBody: PLAIN_DENY_BODY, expectAppendRe: /when the Deckhand subagent tool is available/ },
		{ id: "ord_skipmcp", fakeEnv: { FAKE_AGY_SKIP_MCP: "1" }, tools: [subTool], profileKind: "managed", expectPath: true, expectBody: "" },
		{ id: "ord_nobridge", tools: [], profileKind: "managed", expectPath: false, expectBody: null },
		{ id: "ord_inplace", tools: [subTool], profileKind: "inPlace", expectPath: false, expectBody: null, forbidAppendRe: /invoke_subagent.*blocked/ },
		{ id: "ord_broken", tools: [subTool], profileKind: "brokenHook", expectPath: false, expectBody: null, forbidAppendRe: /invoke_subagent.*blocked/ },
		{ id: "ord_disabled", tools: [subTool], profileKind: "disabledHook", expectPath: false, expectBody: null, forbidAppendRe: /invoke_subagent.*blocked/ },
		{ id: "ro_bridge", sessionEnv: { PI_KIT_READONLY: "1" }, tools: [askTool], profileKind: "managed", expectPath: true, expectBody: NO_DEL_BODY, expectAppendRe: /blocked in this session\./ },
		{ id: "ro_skipmcp", sessionEnv: { PI_KIT_READONLY: "1" }, fakeEnv: { FAKE_AGY_SKIP_MCP: "1" }, tools: [askTool], profileKind: "managed", expectPath: true, expectBody: NO_DEL_BODY },
		{ id: "ro_zero", sessionEnv: { PI_KIT_READONLY: "1" }, tools: [], profileKind: "managed", expectPath: true, expectBody: NO_DEL_BODY, expectAppendRe: /blocked in this session\./ },
		{ id: "child_zero", sessionEnv: { PI_SUBAGENT_CHILD: "1" }, tools: [], profileKind: "managed", expectPath: true, expectBody: NO_DEL_BODY },
		{ id: "child_sub", sessionEnv: { PI_SUBAGENT_CHILD: "1" }, tools: [subTool], profileKind: "managed", expectPath: true, expectBody: PLAIN_DENY_BODY },
		{ id: "ro_disabled", sessionEnv: { PI_KIT_READONLY: "1" }, tools: [askTool], profileKind: "disabledHook", expectPath: false, expectBody: null, forbidAppendRe: /blocked in this session/ },
	];

	for (const c of cases) {
		const out = await runE2E(c);
		if (c.expectPath) {
			assert.ok(out.deny.path && out.start.deckhandFirst === out.deny.path, `${c.id}: DECKHAND_AGY_FIRST passed`);
			assert.equal(out.deny.body, c.expectBody, `${c.id}: deny body`);
			assert.equal(existsSync(out.deny.path), false, `${c.id}: deny file cleaned up on closeAll`);
			if (c.liveRemoveSubagent) {
				assert.equal(out.starts.length, 1, `${c.id}: live removal must reuse the same running agy process`);
				assert.equal(out.deny2.path, out.deny.path, `${c.id}: live removal must read the same deny file`);
				assert.equal(out.deny2.body, "", `${c.id}: live removal clears deny list`);
			}
		} else {
			assert.equal(out.deny.path, null, `${c.id}: no DECKHAND_AGY_FIRST`);
			assert.equal(out.start.deckhandFirst, undefined, `${c.id}: env omitted`);
		}
		if (c.expectAppendRe) assert.match(out.append, c.expectAppendRe, c.id);
		if (c.forbidAppendRe) assert.doesNotMatch(out.append, c.forbidAppendRe, c.id);
		W.hit(c.id);
	}

	// Extension wiring installs hooks.json, passes DECKHAND_AGY_FIRST, and emits Deckhand-first sentence
	await withAntigravityExt({ activeTools: () => ["read", "subagent"] }, async ({ provider, readLog }) => {
		const sys = { role: "system", content: "You are pi.", toolsAdded: [subTool] };
		const t = await drive(provider.streamSimple(MODEL, { messages: [sys, userMsg("read-deny-list")] }, { sessionId: "ext-df" }));
		assert.equal(t.msg.stopReason, "stop", t.msg.errorMessage);
		const d = JSON.parse(textOf(t.msg).replace(/^deny-list:/, ""));
		assert.equal(d.body, PLAIN_DENY_BODY);
		const append = readLog().find((m) => m.method === "session/new")?.params?._meta?.antigravity?.systemPrompt?.append ?? "";
		assert.match(append, /when the Deckhand subagent tool is available/);
		W.hit("ext_wiring");
	});

	W.assertAll([...cases.map((c) => c.id), "ext_wiring"]);
});

test("r1-items 1-4 & r2: delegate tool scoping/abort cleanup, fail-closed deny writes, closeAll races, zero->bridge handoff & killAll, missing file/dir", async () => {
	const W = createWitnesses();

	// r1-item1: antigravity delegate tool in child, readonly (finish + abort), ordinary, and spawned pi
	await withAntigravityExt({ env: { PI_SUBAGENT_CHILD: "1", PI_KIT_READONLY: undefined } }, async ({ tools, provider }) => {
		assert.equal(tools.has("antigravity"), false, "delegate tool omitted in child");
		const t = await drive(provider.streamSimple(MODEL, { messages: [userMsg("read-deny-list")] }, { sessionId: "r1-child" }));
		assert.equal(JSON.parse(textOf(t.msg).replace(/^deny-list:/, "")).body, NO_DEL_BODY);
	});
	await withAntigravityExt({ env: { PI_KIT_READONLY: "1", PI_SUBAGENT_CHILD: undefined } }, async ({ tools, ctx, readLog }) => {
		const tool = tools.get("antigravity");
		assert.ok(tool);
		const res = await tool.execute("c1", { task: "read-deny-list" }, undefined, undefined, ctx);
		const d = JSON.parse(res.content[0].text.replace(/^deny-list:/, ""));
		const start1 = readLog().find((m) => m.argv);
		assert.deepEqual([...start1.deckhandEnv].sort(), ["DECKHAND_AGY_ACP", "DECKHAND_AGY_FIRST"]);
		assert.equal(d.body, NO_DEL_BODY);
		assert.equal(existsSync(d.path), false);
		assert.equal(existsSync(path.dirname(d.path)), false);

		// Abort mid-run -> deny file existed while running and removed on abort
		const ac = new AbortController();
		let abortedPath: string | undefined;
		await assert.rejects(
			() =>
				tool.execute(
					"c2",
					{ task: "slow" },
					ac.signal,
					() => {
						if (!ac.signal.aborted) {
							abortedPath = readLog().filter((m) => m.argv).at(-1)?.deckhandFirst;
							if (abortedPath) {
								assert.equal(readFileSync(abortedPath, "utf8"), NO_DEL_BODY);
								ac.abort();
							}
						}
					},
					ctx,
				),
			/cancelled/i,
		);
		abortedPath ??= readLog().filter((m) => m.argv).at(-1)?.deckhandFirst;
		assert.ok(abortedPath);
		assert.equal(existsSync(abortedPath), false);
		assert.equal(existsSync(path.dirname(abortedPath)), false);
	});
	await withAntigravityExt({ env: { PI_KIT_READONLY: undefined, PI_SUBAGENT_CHILD: undefined } }, async ({ tools, ctx, readLog }) => {
		const res = await tools.get("antigravity").execute("c3", { task: "read-deny-list" }, undefined, undefined, ctx);
		assert.equal(JSON.parse(res.content[0].text.replace(/^deny-list:/, "")).path, null);
		assert.deepEqual(readLog().find((m) => m.argv).deckhandEnv, ["DECKHAND_AGY_ACP"]);
	});
	await withAntigravityExt({ env: { PI_SUBAGENT_CHILD: "1", PI_SUBAGENT_RUNNER_PID: String(process.pid + 1), PI_KIT_READONLY: undefined } }, async ({ tools, provider, ctx }) => {
		assert.ok(tools.get("antigravity"), "spawned pi gets delegate tool");
		const res = await tools.get("antigravity").execute("c4", { task: "read-deny-list" }, undefined, undefined, ctx);
		assert.equal(JSON.parse(res.content[0].text.replace(/^deny-list:/, "")).path, null);
		const t = await drive(provider.streamSimple(MODEL, { messages: [userMsg("read-deny-list")] }, { sessionId: "r1-spawned" }));
		assert.equal(JSON.parse(textOf(t.msg).replace(/^deny-list:/, "")).path, null);
	});
	W.hit("r1_item1");

	// r1-item2: fail-closed when first deny write throws in no-delegation sessions vs fail-open in ordinary
	const alwaysThrow = () => {
		throw new Error("EIO simulated");
	};
	for (const [label, envVars, tools, wantStop, wantSpawned] of [
		["ro-zero", { PI_KIT_READONLY: "1" }, [], "error", false],
		["child-bridge", { PI_SUBAGENT_CHILD: "1" }, [{ name: "ask_user", description: "Ask" }], "error", false],
		["ordinary", { PI_KIT_READONLY: undefined, PI_SUBAGENT_CHILD: undefined }, [{ name: "ask_user", description: "Ask" }], "stop", true],
	] as const) {
		await withEnv(envVars, async () => {
			const r = rig({}, { writeDenyFile: alwaysThrow });
			try {
				const msgs: any[] = [{ role: "system", content: "You are pi.", ...(tools.length ? { toolsAdded: [...tools] } : {}) }, userMsg("hello")];
				const res = await drive(r.ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: `fw-${label}` }));
				assert.equal(res.msg.stopReason, wantStop, label);
				if (wantStop === "error") assert.match(res.msg.errorMessage ?? "", /deny list/i);
				assert.equal(existsSync(r.log) && readFileSync(r.log, "utf8").trim().length > 0, wantSpawned, `${label} spawned`);
			} finally {
				await r.ag.closeAll();
			}
		});
	}
	let delegateOpened = false;
	await withEnv({ PI_KIT_READONLY: "1" }, async () => {
		await assert.rejects(
			() =>
				delegate({
					task: "hello",
					approvals: () => ({ cwd: TMP_ROOT, hasUI: false, readonly: true, mode: "allow" }),
					writeDenyFile: alwaysThrow,
					open: async () => {
						delegateOpened = true;
						throw new Error("should not open");
					},
				}),
			/deny list/i,
		);
	});
	assert.equal(delegateOpened, false);
	W.hit("r1_item2");

	// r1-item3: closeAll racing bridge creation & waitForRefresh
	await withEnv({ PI_KIT_READONLY: "1" }, async () => {
		let releaseBridge!: () => void;
		const bridgeGate = new Promise<void>((r) => (releaseBridge = r));
		let markEntered!: () => void;
		const entered = new Promise<void>((r) => (markEntered = r));
		let createdBridgeDir: string | undefined;
		const r1 = rig({}, {
			createBridge: async (tools, onCall, opts) => {
				const b = await createPiToolBridge(tools, onCall, opts);
				createdBridgeDir = path.dirname(b.denyListPath);
				markEntered();
				await bridgeGate;
				return b;
			},
		});
		const sys = { role: "system", content: "You are pi.", toolsAdded: [{ name: "ask_user", description: "Ask" }] };
		const tp = drive(r1.ag.provider.streamSimple(MODEL, { messages: [sys, userMsg("hello")] }, { sessionId: "race-1" }));
		try {
			await entered;
			assert.ok(createdBridgeDir && existsSync(createdBridgeDir));
			await r1.ag.closeAll();
		} finally {
			releaseBridge();
		}
		const res = await tp;
		assert.equal(res.msg.stopReason, "aborted");
		assert.equal(existsSync(r1.log), false);
		assert.equal(existsSync(createdBridgeDir!), false);

		// Racing waitForRefresh
		const r2 = rig({ FAKE_AGY_IGNORE_LIST_CHANGED: "1" }, { listChangedWaitMs: 300 });
		const t1 = await drive(r2.ag.provider.streamSimple(MODEL, { messages: [sys, userMsg("t1")] }, { sessionId: "race-2" }));
		assert.equal(t1.msg.stopReason, "stop");
		const t2p = drive(
			r2.ag.provider.streamSimple(MODEL, { messages: [sys, userMsg("t1"), t1.msg, { role: "system", content: "", toolsAdded: [{ name: "todo", description: "Todo" }] }, userMsg("t2")] }, { sessionId: "race-2" }),
		);
		await new Promise((r) => setTimeout(r, 30));
		await r2.ag.closeAll();
		const t2 = await t2p;
		assert.equal(t2.msg.stopReason, "aborted");
		assert.equal(r2.read().filter((m) => m.argv).length, 1);
	});
	W.hit("r1_item3");

	// r1-item4: zero-bridge to bridged handoff preserves single file & nodelegate lines, bridge cleanupSync preserves external, killAll removes standalone
	const writtenBodies: string[] = [];
	const extDeny = createDenyListFile({
		noDelegate: true,
		writeDenyFile: (tmp, dest, content) => {
			writtenBodies.push(content);
			writeFileSync(tmp, content, { mode: 0o600 });
			fsRenameSync(tmp, dest);
		},
	});
	extDeny.update(deniedAgyBuiltins(() => false, { noDelegate: true }));
	const extDir = path.dirname(extDeny.path);
	const bHand = await createPiToolBridge([{ name: "ask_user", description: "Ask" }], async () => ({ content: [] }), { noDelegate: true, denyFile: extDeny });
	assert.equal(bHand.denyListPath, extDeny.path);
	assert.equal(writtenBodies.includes(""), false);
	bHand.cleanupSync();
	await bHand.close();
	assert.equal(existsSync(extDeny.path), true, "bridge cleanupSync preserves external deny file");
	extDeny.cleanupSync();
	assert.equal(existsSync(extDir), false);

	// E2E handoff + killAll
	await withEnv({ PI_KIT_READONLY: "1" }, async () => {
		const e2eWrites: string[] = [];
		const rH = rig({}, {
			writeDenyFile: (tmp, dest, content) => {
				e2eWrites.push(content);
				writeFileSync(tmp, content, { mode: 0o600 });
				fsRenameSync(tmp, dest);
			},
		});
		let p1 = "";
		try {
			const msgs: any[] = [{ role: "system", content: "You are pi." }, userMsg("read-deny-list")];
			const t1 = await drive(rH.ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: "handoff-1" }));
			const d1 = JSON.parse(textOf(t1.msg).replace(/^deny-list:/, ""));
			p1 = d1.path;
			assert.equal(d1.body, NO_DEL_BODY);
			msgs.push(t1.msg, { role: "system", content: "", toolsAdded: [{ name: "ask_user", description: "Ask" }] }, userMsg("read-deny-list"));
			const t2 = await drive(rH.ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: "handoff-1" }));
			const d2 = JSON.parse(textOf(t2.msg).replace(/^deny-list:/, ""));
			assert.equal(d2.path, p1);
			assert.equal(d2.body, NO_DEL_BODY);
			assert.equal(e2eWrites.includes(""), false);
		} finally {
			await rH.ag.closeAll();
		}
		assert.equal(existsSync(path.dirname(p1)), false);
	});
	await withEnv({ PI_SUBAGENT_CHILD: "1" }, async () => {
		const rK = rig();
		let denyPath = "";
		try {
			const t1 = await drive(rK.ag.provider.streamSimple(MODEL, { messages: [userMsg("read-deny-list")] }, { sessionId: "kill-1" }));
			denyPath = JSON.parse(textOf(t1.msg).replace(/^deny-list:/, "")).path;
			assert.equal(existsSync(denyPath), true);
		} finally {
			rK.ag.killAll();
		}
		assert.equal(existsSync(path.dirname(denyPath)), false);
	});
	W.hit("r1_item4");

	// r2: unchanged update rewrites missing file, fails when folder is gone
	const lines = deniedAgyBuiltins(() => false, { noDelegate: true });
	const r2Errors: string[] = [];
	const f = createDenyListFile({ noDelegate: true, onWriteError: (e: unknown) => void r2Errors.push(String((e as Error)?.message ?? e)) });
	try {
		assert.equal(f.update(lines), true);
		const want = readFileSync(f.path, "utf8");
		rmSync(f.path);
		assert.equal(f.update(lines), true);
		assert.equal(readFileSync(f.path, "utf8"), want);
		assert.equal(f.ready, true);
		rmSync(path.dirname(f.path), { recursive: true, force: true });
		assert.equal(f.update(lines), false);
		assert.equal(f.ready, false);
		assert.equal(r2Errors.length, 1);
	} finally {
		f.cleanupSync();
	}
	W.hit("r2_missing_file_dir");

	W.assertAll(["r1_item1", "r1_item2", "r1_item3", "r1_item4", "r2_missing_file_dir"]);
});

// ============================================================================
// 10. Context usage (usage_update, multi-round average, window-bounded subagent
//     mode) and compaction events (onCompacted, AGY_COMPACTED_EVENT, close-during)
// ============================================================================

test("context usage & compaction events: usage_update, multi-round average, window-bounded subagent mode, onCompacted, AGY_COMPACTED_EVENT & close-during-compaction", async () => {
	const W = createWitnesses();

	// 10a. Pure usageOf table (window-bounded subagent + standard multi-round)
	const u1 = usageOf({ inputTokens: 149_867, outputTokens: 39_437, cachedReadTokens: 2_064_598 }, 136_843, 20, 1_000_000, true);
	assert.equal(u1.totalTokens, 136_843);
	assert.equal(u1.input + u1.cacheRead, 136_843);
	assert.equal(u1.output, 39_437);

	const u2 = usageOf({ inputTokens: 1_092_436, outputTokens: 304_480, cachedReadTokens: 62_111_832 }, 515_324, 60, 1_000_000, true);
	assert.equal(u2.totalTokens, 515_324);
	assert.equal(u2.input + u2.cacheRead, 515_324);

	const uFb = usageOf({ inputTokens: 600_000, outputTokens: 60_000, cachedReadTokens: 1_140_000 }, undefined, 6, 1_000_000, true);
	assert.equal(uFb.totalTokens, 300_000);
	assert.equal(uFb.input + uFb.cacheRead, 300_000);

	const uZero = usageOf({}, 150_000, 1, 1_000_000, true);
	assert.deepEqual({ i: uZero.input, c: uZero.cacheRead, t: uZero.totalTokens }, { i: 0, c: 150_000, t: 150_000 });

	const uSmall = usageOf({ inputTokens: 1200, outputTokens: 80, cachedReadTokens: 300 }, undefined, 1, 1_000_000, true);
	assert.deepEqual({ i: uSmall.input, c: uSmall.cacheRead, t: uSmall.totalTokens }, { i: 1200, c: 300, t: 1580 });
	W.hit("usageOf_table");

	// 10b. E2E standard usage_update + multi-round average without usage_update
	const rStd = rig();
	let refreshed = 0;
	rStd.ag.bind({ refresh: async () => void refreshed++ });
	try {
		const res1 = await drive(rStd.ag.provider.streamSimple(MODEL, { messages: [userMsg("usage-update")] }, { sessionId: "ctx-std-1" }));
		assert.equal(res1.msg.stopReason, "stop");
		assert.equal(res1.msg.usage.totalTokens, 184_000);
		assert.equal(rStd.ag.models.find((m) => m.id === "default")?.contextWindow, 250_000, "usage_update updates model contextWindow");
		assert.ok(refreshed >= 1, "model registry refreshed when contextWindow size arrived");
		assert.equal(res1.msg.usage.input, 655_853, "non-bounded keeps turn input sum");
		assert.equal(res1.msg.usage.cacheRead, 14_862_409);

		const res2 = await drive(rStd.ag.provider.streamSimple({ ...MODEL, contextWindow: 1_000_000 }, { messages: [userMsg("multi-round-usage")] }, { sessionId: "ctx-std-2" }));
		assert.equal(res2.msg.stopReason, "stop");
		assert.ok(res2.msg.usage.totalTokens > 0 && res2.msg.usage.totalTokens <= 1_000_000, "multi-round averages without overflowing contextWindow");
		W.hit("standard_usage_e2e");
	} finally {
		await rStd.ag.closeAll();
	}

	// 10c. E2E window-bounded subagent mode + bridged toolUse legs (below & over threshold) + PI_SUBAGENT_CHILD=1 default
	const rSub = rig({}, { compactionThreshold: () => 400_000, windowBoundedUsage: () => true });
	try {
		const res = await drive(rSub.ag.provider.streamSimple(MODEL, { messages: [userMsg("usage-update")] }, { sessionId: "sub-ctx-1" }));
		assert.equal(res.msg.usage.totalTokens, 184_000);
		assert.equal(res.msg.usage.input + res.msg.usage.cacheRead, 184_000);
		assert.deepEqual(res.msg.usage.agyActual, { input: 655_853, output: 89_203, cacheRead: 14_862_409, cacheWrite: 0 });

		const sys = { role: "system", content: "You are pi.", toolsAdded: [{ name: "desk_state", description: "State", parameters: { type: "object" } }] };
		const msgsBelow = [sys, userMsg("occupancy:350000\nmcp-call: desk_state {}")];
		const leg1 = await drive(rSub.ag.provider.streamSimple(MODEL, { messages: msgsBelow }, { sessionId: "sub-ctx-2" }));
		assert.equal(leg1.msg.stopReason, "toolUse");
		assert.equal(leg1.msg.usage.totalTokens, 350_000);
		assert.equal(leg1.msg.usage.input, 0);
		assert.equal(leg1.msg.usage.cacheRead, 350_000);
		assert.deepEqual(leg1.msg.usage.agyActual, { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 });
		const tc1 = toolCallsOf(leg1.msg)[0];
		const leg1Done = await drive(rSub.ag.provider.streamSimple(MODEL, { messages: [...msgsBelow, leg1.msg, toolResultMsg(tc1.id, tc1.name, "ok")] }, { sessionId: "sub-ctx-2" }));
		assert.equal(leg1Done.msg.usage.totalTokens, 350_000);

		const msgsOver = [sys, userMsg("occupancy:450000\nmcp-call: desk_state {}")];
		const legOver = await drive(rSub.ag.provider.streamSimple(MODEL, { messages: msgsOver }, { sessionId: "sub-ctx-3" }));
		assert.equal(legOver.msg.stopReason, "toolUse");
		assert.equal(legOver.msg.usage.totalTokens, 0);
		assert.equal(legOver.msg.usage.cacheRead, 0);
		const tc2 = toolCallsOf(legOver.msg)[0];
		await drive(rSub.ag.provider.streamSimple(MODEL, { messages: [...msgsOver, legOver.msg, toolResultMsg(tc2.id, tc2.name, "ok")] }, { sessionId: "sub-ctx-3" }));
	} finally {
		await rSub.ag.closeAll();
	}
	await withEnv({ PI_SUBAGENT_CHILD: "1" }, async () => {
		const rCh = rig();
		try {
			const res = await drive(rCh.ag.provider.streamSimple(MODEL, { messages: [userMsg("usage-update")] }, { sessionId: "sub-env" }));
			assert.equal(res.msg.usage.input + res.msg.usage.cacheRead, 184_000);
			assert.equal(res.msg.usage.agyActual?.cacheRead, 14_862_409);
		} finally {
			await rCh.ag.closeAll();
		}
	});
	W.hit("window_bounded_e2e");

	// 10d. onCompacted + AGY_COMPACTED_EVENT (immediate, manual, deferred) + close-during-compaction suppression
	const cmpEvents: any[] = [];
	const rCmp = rig({}, { compactionThreshold: () => 400_000, onCompacted: (i) => cmpEvents.push(i) });
	try {
		const res = await drive(rCmp.ag.provider.streamSimple(MODEL, { messages: [userMsg("occupancy:410000")] }, { sessionId: "agy-cmp-1" }));
		assert.equal(res.msg.stopReason, "stop");
		assert.deepEqual(cmpEvents, [{ sessionId: "agy-cmp-1", piWillEmitCompact: false }]);
	} finally {
		await rCmp.ag.closeAll();
	}

	let reserveTokens = 600_000;
	const branch: any[] = [];
	await withAntigravityExt(
		{ settings: () => ({ compaction: { enabled: true, reserveTokens } }), branch, sessionId: "ext-cmp-1" },
		async ({ provider, commands, ctx, emitted }) => {
			const t1 = await drive(provider.streamSimple(MODEL, { messages: [userMsg("occupancy:410000")] }, { sessionId: "ext-cmp-1" }));
			assert.deepEqual(emitted.filter(([e]) => e === AGY_COMPACTED_EVENT), [[AGY_COMPACTED_EVENT, { sessionId: "ext-cmp-1", deferred: false }]]);
			const t2 = await drive(provider.streamSimple(MODEL, { messages: [userMsg("occupancy:410000"), t1.msg, userMsg("occupancy:90000")] }, { sessionId: "ext-cmp-1" }));
			branch.push({ type: "message", id: "m1", message: t1.msg }, { type: "message", id: "m2", message: t2.msg });
			await commands.get("antigravity").handler("compact", ctx);
			assert.equal(emitted.filter(([e]) => e === AGY_COMPACTED_EVENT).length, 2);
			reserveTokens = 980_000;
			await drive(provider.streamSimple(MODEL, { messages: [userMsg("occupancy:410000")] }, { sessionId: "ext-cmp-2" }));
			assert.deepEqual(emitted.filter(([e]) => e === AGY_COMPACTED_EVENT).at(-1), [AGY_COMPACTED_EVENT, { sessionId: "ext-cmp-2", deferred: true }]);
		},
	);

	// Close during auto-compaction suppresses onCompacted
	const suppressed: any[] = [];
	let closeP: Promise<void> | undefined;
	const rClose = rig({}, {
		compactionThreshold: () => 400_000,
		status: (t) => {
			if (t === "Antigravity: compacting…" && !closeP) closeP = rClose.ag.closeAll();
		},
		onCompacted: (i) => suppressed.push(i),
	});
	try {
		await drive(rClose.ag.provider.streamSimple(MODEL, { messages: [userMsg("occupancy:410000")] }, { sessionId: "cmp-close" }));
		await closeP;
		assert.deepEqual(suppressed, []);
	} finally {
		await rClose.ag.closeAll();
	}
	W.hit("compaction_events");

	W.assertAll(["usageOf_table", "standard_usage_e2e", "window_bounded_e2e", "compaction_events"]);
});

// ============================================================================
// 11. PI_SUBAGENT_CHILD=1 framing & per-role MCP scoping (unit + E2E)
// ============================================================================

test("PI_SUBAGENT_CHILD=1 framing & per-role MCP scoping (active_agent, projectTrusted, filterToolsForSubagentMcp, prompt notes & E2E)", async () => {
	const W = createWitnesses();

	// 11a. PI_SUBAGENT_CHILD=1 uses [Deckhand pi subagent] framing, preserves custom preamble, omits bash_bg hint
	await withEnv({ PI_SUBAGENT_CHILD: "1" }, async () => {
		const r = rig();
		try {
			const sys = {
				role: "system",
				content: "",
				sections: { preamble: '<active_agent name="deckhand.worker"/>\n\nYou are a delegated worker. Run long builds in plain bash.' },
				toolsAdded: ["bash_bg", "monitor", "contact_supervisor", "shell_stop"].map((name) => ({ name, description: name, parameters: { type: "object", properties: {} } })),
			};
			const res = await drive(r.ag.provider.streamSimple(MODEL, { messages: [sys, userMsg("run checks")] }, { sessionId: "child-framing" }));
			assert.equal(res.msg.stopReason, "stop");
			const append = r.read().find((m) => m.method === "session/new")?.params?._meta?.antigravity?.systemPrompt?.append ?? "";
			assert.match(append, /<active_agent name="deckhand\.worker"\/>[\s\S]*\[Deckhand pi subagent\]/);
			assert.doesNotMatch(append, /\[Deckhand pi session\]|You are running inside a Deckhand pi tab|prefer bash_bg \/ monitor \/ wake_later/);
			W.hit("child_framing");
		} finally {
			await r.ag.closeAll();
		}
	});

	// 11b. Per-role MCP scoping (global + projectTrusted + filter table + prompt guidance + E2E)
	const notesDir = makeDir("agy-mcp-scope-");
	mkdirSync(path.join(notesDir, "instructions", "agents"), { recursive: true });
	writeFileSync(path.join(notesDir, "instructions", "agents", "blender-artist.md"), "---\nmode: writer\nmcpServers: [blender]\n---\nRender scenes.\n");
	writeFileSync(path.join(notesDir, "instructions", "agents", "worker.md"), "---\nmcpServers: []\n---\nMinimal worker.\n");
	const projDir = makeDir("agy-mcp-proj-");
	mkdirSync(path.join(projDir, ".deckhand", "agents"), { recursive: true });
	writeFileSync(path.join(projDir, ".deckhand", "agents", "proj-artist.md"), "---\nmode: writer\nmcpServers: [figma]\n---\nDesign UI.\n");

	const artistCtx = { messages: [{ role: "system", content: '<active_agent name="blender-artist"/>\n\nRender scenes.' }] };
	const workerCtx = { messages: [{ role: "system", content: "", sections: { preamble: '<active_agent name="deckhand.worker"/>\n\nMinimal worker.' } }] };
	const projCtx = { messages: [{ role: "system", content: '<active_agent name="proj-artist"/>\n\nDesign UI.' }] };

	assert.equal(extractActiveAgentName(artistCtx), "blender-artist");
	assert.equal(extractActiveAgentName(workerCtx), "deckhand.worker");
	assert.deepEqual(resolveSubagentMcpServers(artistCtx, { notesDir }), ["blender"]);
	assert.deepEqual(resolveSubagentMcpServers(workerCtx, { notesDir }), []);
	assert.equal(resolveSubagentMcpServers(projCtx, { notesDir, cwd: projDir, projectTrusted: false }), undefined);
	assert.deepEqual(resolveSubagentMcpServers(projCtx, { notesDir, cwd: projDir, projectTrusted: true }), ["figma"]);
	W.hit("resolve_roles");

	const sampleTools: PiToolDef[] = [
		{ name: "contact_supervisor", description: "Ask supervisor" },
		{ name: "mcp", description: "MCP dispatcher" },
		{ name: "mcp__deckhand_pi__subagent", description: "Bridge tool" },
		{ name: "mcp__blender__render", description: "Blender" },
		{ name: "mcp__my_server__ping", description: "Hyphenated server" },
		{ name: "mcp__github__open_pr", description: "GitHub" },
		{ name: "mcp:linear:list_issues", description: "Linear" },
	];
	assert.deepEqual(filterToolsForSubagentMcp(sampleTools, []).map((t) => t.name), ["contact_supervisor", "mcp__deckhand_pi__subagent"]);
	assert.deepEqual(filterToolsForSubagentMcp(sampleTools, ["blender", "my-server"]).map((t) => t.name), [
		"contact_supervisor",
		"mcp__deckhand_pi__subagent",
		"mcp__blender__render",
		"mcp__my_server__ping",
	]);
	assert.deepEqual(filterToolsForSubagentMcp(sampleTools, ["*"]).map((t) => t.name), sampleTools.map((t) => t.name));

	assert.match(extractPiSystemPrompt(artistCtx, filterToolsForSubagentMcp(sampleTools, ["blender"]), undefined, [], true, true, true, ["blender"])!, /Allowed external MCP servers for this subagent: blender\./);
	assert.match(extractPiSystemPrompt(workerCtx, filterToolsForSubagentMcp(sampleTools, []), undefined, [], true, true, true, [])!, /External MCP servers are disabled for this subagent role/);
	const wild = extractPiSystemPrompt(artistCtx, sampleTools, undefined, [], true, true, true, ["*"])!;
	assert.doesNotMatch(wild, /Allowed external MCP servers|External MCP servers are disabled/);
	W.hit("filter_and_guidance");

	await withEnv({ PI_SUBAGENT_CHILD: "1", PI_KIT_NOTES_DIR: notesDir }, async () => {
		const r = rig();
		try {
			const sys = {
				role: "system",
				content: '<active_agent name="blender-artist"/>\n\nRender scenes.',
				toolsAdded: sampleTools.map((t) => ({ ...t, parameters: { type: "object", properties: {} } })),
			};
			const turn = await drive(r.ag.provider.streamSimple(MODEL, { messages: [sys, userMsg("hi")] }, { sessionId: "mcp-scoped" }));
			assert.equal(turn.msg.stopReason, "stop");
			const entries = r.read();
			assert.deepEqual([...entries.find((m) => m.mcpConnected === BRIDGE_MCP_SERVER).tools].sort(), ["contact_supervisor", "mcp__blender__render", "mcp__deckhand_pi__subagent"]);
			assert.match(entries.find((m) => m.method === "session/new").params._meta?.antigravity?.systemPrompt?.append ?? "", /Allowed external MCP servers for this subagent: blender\./);
			W.hit("scoped_e2e");
		} finally {
			await r.ag.closeAll();
		}
	});

	W.assertAll(["child_framing", "resolve_roles", "filter_and_guidance", "scoped_e2e"]);
});
