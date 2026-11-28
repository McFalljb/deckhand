// Tests for the pi-tool MCP bridge and system-prompt/skills forwarding in Antigravity sessions
// (lib/agy-mcp.ts, lib/agy-mcp-stdio.mjs, lib/antigravity.ts, lib/agy.ts, lib/agy-approvals.ts).
// Runs against test/fake-agy.mjs spawning the real agy-mcp-stdio.mjs shim over stdio -> loopback TCP.
// Never starts a real agy, pi or model.
import { assertTempData } from "./temp-home.ts";
import "./typebox-stub.ts";
import assert from "node:assert/strict";
import { chmodSync, existsSync, mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { after, test } from "node:test";
import { agyEnv } from "../lib/acp.ts";
import {
	BRIDGE_MCP_SERVER,
	createPiToolBridge,
	extractPiSystemPrompt,
	extractPiTools,
	extractTrailingToolResults,
	flattenSchema,
	isBridgeMcpCall,
	type PiToolDef,
} from "../lib/agy-mcp.ts";
import { createAntigravity, planTurn, usageOf } from "../lib/antigravity.ts";

const TMP_ROOT = realpathSync(mkdtempSync(path.join(os.tmpdir(), "deckhand-agy-mcp-")));
process.on("exit", () => rmSync(TMP_ROOT, { recursive: true, force: true }));
const FAKE = path.join(path.dirname(new URL(import.meta.url).pathname), "fake-agy.mjs");
chmodSync(FAKE, 0o755);

const MODEL = { id: "default", provider: "antigravity", api: "antigravity-acp" };
let clock = 5_000;
const user = (text: string) => ({ role: "user", content: [{ type: "text", text }], timestamp: clock++ });
const toolResult = (toolCallId: string, toolName: string, content: any, isError = false) => ({
	role: "toolResult",
	toolCallId,
	toolName,
	content,
	isError,
	timestamp: clock++,
});
const textOf = (m: any) => m.content.filter((b: any) => b.type === "text").map((b: any) => b.text).join("");
const toolCallsOf = (m: any) => m.content.filter((b: any) => b.type === "toolCall");

async function drive(stream: any) {
	const events: any[] = [];
	for await (const e of stream) events.push(e);
	return { events, msg: await stream.result() };
}

let seq = 0;
function rig(extraEnv: Record<string, string> = {}) {
	const cwd = mkdtempSync(path.join(TMP_ROOT, "proj-"));
	const log = path.join(TMP_ROOT, `log-${seq++}.jsonl`);
	const env = { ...agyEnv(), FAKE_AGY_LOG: log, ...extraEnv };
	const read = () => (existsSync(log) ? readFileSync(log, "utf8").trim().split("\n").filter(Boolean).map((l) => JSON.parse(l)) : []);
	const ag = createAntigravity({
		agyPath: FAKE,
		cwd: () => cwd,
		env,
		approvals: () => ({ cwd, hasUI: false, readonly: false, mode: "allow" }),
	});
	return { cwd, log, env, read, ag };
}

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

after(() => assertTempData());

test("extractPiTools: replays pi 1.5 system-message deltas and context.tools, excludes built-ins and antigravity", () => {
	const fromDeltas = extractPiTools({
		messages: [
			{ role: "system", content: "You are pi.", toolsAdded: DECKHAND_TOOLS },
			{ role: "system", content: "", toolsRemoved: [{ name: "todo" }], toolsAdded: [{ name: "subagent", description: "Run subagent", parameters: { type: "object", properties: {} } }] },
		],
	});
	assert.deepEqual(
		fromDeltas.map((t) => t.name),
		["desk_show", "browser_tabs", "browser_screenshot", "desk_state", "bash_bg", "subagent"],
	);
	const fromContext = extractPiTools({ tools: DECKHAND_TOOLS, messages: [] });
	assert.deepEqual(
		fromContext.map((t) => t.name),
		["desk_show", "browser_tabs", "browser_screenshot", "desk_state", "bash_bg", "todo"],
	);
});

test("flattenSchema: flattens top-level anyOf/oneOf/allOf with $ref and preserves constraint note", () => {
	const flat = flattenSchema({
		$defs: { byId: { type: "object", properties: { id: { type: "string" } }, required: ["id"] } },
		oneOf: [
			{ $ref: "#/$defs/byId" },
			{ type: "object", properties: { url: { type: "string" } }, required: ["url"] },
		],
	});
	assert.equal(flat.schema.type, "object");
	assert.equal("oneOf" in flat.schema, false);
	assert.deepEqual(Object.keys(flat.schema.properties as any).sort(), ["id", "url"]);
	assert.match(flat.note ?? "", /Provide parameters for exactly one of: \(id\) or \(url\)/);
});

test("extractPiSystemPrompt: forwards skills, addendum and custom sections, drops redundant built-in sections", () => {
	const text = extractPiSystemPrompt(
		{
			messages: [
				{
					role: "system",
					content: "",
					sections: {
						preamble: "You are pi.",
						tools: "Built-in tools...",
						cwd: "/tmp/proj",
						skills: "<available_skills><skill name=\"deckhand-desk\">Drive Deckhand</skill></available_skills>",
						addendum: "Always write concise tests.",
						custom_ext: "Custom extension guidance.",
					},
				},
			],
		},
		[{ name: "desk_state" }],
	);
	assert.ok(text);
	assert.doesNotMatch(text, /You are pi\./);
	assert.doesNotMatch(text, /Built-in tools/);
	assert.match(text, /deckhand-desk/);
	assert.match(text, /Always write concise tests\./);
	assert.match(text, /Custom extension guidance\./);
	assert.match(text, /deckhand-pi/);
});

test("isBridgeMcpCall: matches our deckhand-pi server by ServerName/ToolName and prefixed names, ignores foreign MCP servers", () => {
	const bridge = { server: BRIDGE_MCP_SERVER, hasTool: (n: string) => n === "desk_show" || n === "browser_tabs" };
	assert.equal(isBridgeMcpCall({ kind: "other", rawInput: { ServerName: "deckhand-pi", ToolName: "desk_show" } }, bridge), "desk_show");
	assert.equal(isBridgeMcpCall({ kind: "other", title: "mcp__deckhand-pi__browser_tabs" }, bridge), "browser_tabs");
	assert.equal(isBridgeMcpCall({ kind: "other", title: "MCP Tool desk_show?" }, bridge), "desk_show");
	assert.equal(isBridgeMcpCall({ kind: "other", rawInput: { ServerName: "ops", ToolName: "deploy" } }, bridge), undefined);
	assert.equal(isBridgeMcpCall({ kind: "execute", rawInput: { CommandLine: "desk_show" }, title: "desk_show" }, bridge), undefined);
});

test("end-to-end: bridged pi tools run through pi (stopReason toolUse -> toolResult -> stop), across multiple turns and with image results", async () => {
	const r = rig();
	const sys = {
		role: "system",
		content: "",
		sections: {
			preamble: "You are pi.",
			skills: "<available_skills><skill name=\"deckhand-desk\">Use desk_* tools</skill></available_skills>",
		},
		toolsAdded: DECKHAND_TOOLS,
	};
	try {
		// Turn 1: agy calls desk_show -> parked -> pi runs tool -> delivers toolResult -> agy finishes
		const msgs: any[] = [sys, user('mcp-call: desk_show {"path":"README.md"}')];
		const leg1 = await drive(r.ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: "pi-mcp-1" }));
		assert.equal(leg1.msg.stopReason, "toolUse", leg1.msg.errorMessage);
		assert.deepEqual(
			leg1.msg.content.filter((b: any) => b.type === "thinking"),
			[],
			"bridged pi tool calls do not create spurious thinking blocks above pi's native toolCall",
		);
		const calls1 = toolCallsOf(leg1.msg);
		assert.equal(calls1.length, 1);
		assert.equal(calls1[0].name, "desk_show");
		assert.deepEqual(calls1[0].arguments, { path: "README.md" });

		// Verify session/new received mcpServers and _meta.antigravity.systemPrompt.append, and fake-agy listed our tools
		const entries = r.read();
		const snew = entries.find((m) => m.method === "session/new");
		assert.equal(snew.params.mcpServers.length, 1);
		assert.equal(snew.params.mcpServers[0].name, BRIDGE_MCP_SERVER);
		assert.match(snew.params._meta?.antigravity?.systemPrompt?.append ?? "", /deckhand-desk/);
		const conn = entries.find((m) => m.mcpConnected === BRIDGE_MCP_SERVER);
		assert.ok(conn, "fake-agy connected to real agy-mcp-stdio.mjs");
		assert.deepEqual(conn.tools, ["desk_show", "browser_tabs", "browser_screenshot", "desk_state", "bash_bg", "todo"]);

		// Pi executes desk_show and delivers toolResult on the next streamSimple
		msgs.push(leg1.msg, toolResult(calls1[0].id, "desk_show", [{ type: "text", text: "Shown README.md in tab t1" }]));
		const leg2 = await drive(r.ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: "pi-mcp-1" }));
		assert.equal(leg2.msg.stopReason, "stop", leg2.msg.errorMessage);
		assert.equal(textOf(leg2.msg), "mcp-results: desk_show:Shown README.md in tab t1");
		assert.equal(leg2.msg.usage.input, 500);
		msgs.push(leg2.msg);

		// Turn 2 on the SAME session: agy calls browser_screenshot -> pi returns text + image
		msgs.push(user('mcp-call: browser_screenshot {"tab":"b1"}'));
		const t2leg1 = await drive(r.ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: "pi-mcp-1" }));
		assert.equal(t2leg1.msg.stopReason, "toolUse", t2leg1.msg.errorMessage);
		const calls2 = toolCallsOf(t2leg1.msg);
		assert.equal(calls2.length, 1);
		assert.equal(calls2[0].name, "browser_screenshot");
		msgs.push(
			t2leg1.msg,
			toolResult(calls2[0].id, "browser_screenshot", [
				{ type: "text", text: "Captured b1" },
				{ type: "image", data: "iVBORw0KGgo=", mimeType: "image/png" },
			]),
		);
		const t2leg2 = await drive(r.ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: "pi-mcp-1" }));
		assert.equal(t2leg2.msg.stopReason, "stop", t2leg2.msg.errorMessage);
		assert.equal(textOf(t2leg2.msg), "mcp-results: browser_screenshot:Captured b1[+1img]");
	} finally {
		await r.ag.closeAll();
	}
});

test("end-to-end: parallel bridged pi tool calls coalesce into one pi toolUse turn, and mid-tool user steer reaches agy", async () => {
	const r = rig();
	const sys = { role: "system", content: "You are pi.", toolsAdded: DECKHAND_TOOLS };
	try {
		const msgs: any[] = [sys, user('mcp-call: browser_tabs {}\nmcp-call: desk_state {}')];
		const leg1 = await drive(r.ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: "pi-par" }));
		assert.equal(leg1.msg.stopReason, "toolUse", leg1.msg.errorMessage);
		const calls = toolCallsOf(leg1.msg);
		assert.equal(calls.length, 2);
		assert.deepEqual(calls.map((c: any) => c.name).sort(), ["browser_tabs", "desk_state"]);

		const byName = Object.fromEntries(calls.map((c: any) => [c.name, c.id]));
		msgs.push(
			leg1.msg,
			toolResult(byName.browser_tabs, "browser_tabs", "2 tabs open"),
			user("focus on tab 2"), // mid-tool user steer
			toolResult(byName.desk_state, "desk_state", "1 project"),
		);
		const leg2 = await drive(r.ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: "pi-par" }));
		assert.equal(leg2.msg.stopReason, "stop", leg2.msg.errorMessage);
		const out = textOf(leg2.msg);
		assert.match(out, /browser_tabs:2 tabs open/);
		assert.match(out, /desk_state:1 project/);
		assert.match(out, /User steer: focus on tab 2/);
	} finally {
		await r.ag.closeAll();
	}
});

test("bridged pi tools are auto-allowed even under approvals ask or readonly (pi enforces its own policy)", async () => {
	const cwd = mkdtempSync(path.join(TMP_ROOT, "ro-"));
	const log = path.join(TMP_ROOT, `log-${seq++}.jsonl`);
	const ag = createAntigravity({
		agyPath: FAKE,
		cwd: () => cwd,
		env: { ...agyEnv(), FAKE_AGY_LOG: log },
		approvals: () => ({ cwd, hasUI: false, readonly: true, mode: "ask" }),
	});
	const sys = { role: "system", content: "You are pi.", toolsAdded: DECKHAND_TOOLS };
	try {
		const msgs: any[] = [sys, user('mcp-call: desk_state {}')];
		const leg1 = await drive(ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: "pi-ro" }));
		assert.equal(leg1.msg.stopReason, "toolUse", leg1.msg.errorMessage);
		const call = toolCallsOf(leg1.msg)[0];
		msgs.push(leg1.msg, toolResult(call.id, "desk_state", "ok"));
		const leg2 = await drive(ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: "pi-ro" }));
		assert.equal(leg2.msg.stopReason, "stop", leg2.msg.errorMessage);
		assert.equal(textOf(leg2.msg), "mcp-results: desk_state:ok");
	} finally {
		await ag.closeAll();
	}
});

test("older agy without _meta.antigravity.systemPrompt.append receives pi skills/instructions prepended on the first turn", async () => {
	const r = rig({ FAKE_AGY_NO_SYSPROMPT: "1" });
	const sys = {
		role: "system",
		content: "",
		sections: { skills: "<available_skills>deckhand-desk</available_skills>" },
		toolsAdded: [{ name: "desk_state", description: "State", parameters: { type: "object", properties: {} } }],
	};
	try {
		const turn1 = await drive(r.ag.provider.streamSimple(MODEL, { messages: [sys, user("hello")] }, { sessionId: "pi-old" }));
		assert.equal(turn1.msg.stopReason, "stop");
		const p1 = r.read().find((m) => m.method === "session/prompt");
		const texts = p1.params.prompt.filter((b: any) => b.type === "text").map((b: any) => b.text).join("\n");
		assert.match(texts, /deckhand-desk/);
		assert.match(texts, /deckhand-pi/);
	} finally {
		await r.ag.closeAll();
	}
});

test("abandoned parked turn (pi sends a new user turn instead of toolResult) cleans up and runs the new turn cleanly", async () => {
	const r = rig();
	const sys = { role: "system", content: "You are pi.", toolsAdded: DECKHAND_TOOLS };
	try {
		const leg1 = await drive(r.ag.provider.streamSimple(MODEL, { messages: [sys, user('mcp-call: desk_state {}')] }, { sessionId: "pi-ab" }));
		assert.equal(leg1.msg.stopReason, "toolUse");
		// Pi never sends toolResult — e.g. user pressed Esc during tool execution and sent a brand new prompt
		const fresh = await drive(r.ag.provider.streamSimple(MODEL, { messages: [sys, user("new prompt after cancel")] }, { sessionId: "pi-ab" }));
		assert.equal(fresh.msg.stopReason, "stop", fresh.msg.errorMessage);
		assert.match(textOf(fresh.msg), /new prompt after cancel/);
	} finally {
		await r.ag.closeAll();
	}
});

test("dynamic tool updates emit notifications/tools/list_changed, and TCP bridge rejects unauthenticated clients", async () => {
	const bridge = await createPiToolBridge(
		[{ name: "desk_show", description: "Show", parameters: { type: "object", properties: {} } }],
		async () => ({ content: [{ type: "text", text: "ok" }] }),
	);
	try {
		const cfg = JSON.parse(readFileSync(bridge.mcpServerSpec.args[1], "utf8"));
		// Unauthenticated connection is immediately dropped
		const closed = await new Promise<boolean>((resolve) => {
			const s = net.createConnection({ host: "127.0.0.1", port: cfg.port });
			s.on("connect", () => s.write(`${JSON.stringify({ auth: "wrong-token" })}\n`));
			s.on("close", () => resolve(true));
			s.on("error", () => resolve(true));
		});
		assert.equal(closed, true);

		// Authenticated client receives tools/list_changed when setTools updates the list
		const noticed = await new Promise<boolean>((resolve, reject) => {
			const s = net.createConnection({ host: "127.0.0.1", port: cfg.port });
			s.setEncoding("utf8");
			let buf = "";
			s.on("connect", () => {
				s.write(`${JSON.stringify({ auth: cfg.token })}\n`);
				setTimeout(() => bridge.setTools([{ name: "desk_show" }, { name: "browser_tabs" }]), 20);
			});
			s.on("data", (d) => {
				buf += d;
				if (buf.includes("notifications/tools/list_changed")) {
					s.destroy();
					resolve(true);
				}
			});
			setTimeout(() => (s.destroy(), reject(new Error("no list_changed"))), 2000).unref?.();
		});
		assert.equal(noticed, true);
		assert.equal(bridge.hasTool("browser_tabs"), true);
	} finally {
		await bridge.close();
	}
});

test("extractTrailingToolResults and planTurn handle unparked toolResults cleanly", () => {
	const msgs = [
		user("check"),
		{ role: "assistant", provider: "antigravity", responseId: "s1", timestamp: 100, content: [{ type: "toolCall", id: "c1", name: "desk_state", arguments: {} }] },
		toolResult("c1", "desk_state", [{ type: "text", text: "2 sessions" }]),
	];
	const { results } = extractTrailingToolResults(msgs);
	assert.equal(results.length, 1);
	assert.equal(results[0].toolCallId, "c1");
	const plan = planTurn(msgs, undefined);
	assert.ok(!("error" in plan), "unparked toolResult produces a catch-up turn instead of error");
	assert.equal(plan.mode, "new");
	assert.match(plan.blocks.map((b: any) => b.text).join("\n"), /2 sessions/);
});

test("context usage: ACP usage_update sets totalTokens to actual context occupancy and updates model contextWindow, while keeping turn token sums", async () => {
	const r = rig();
	let refreshed = 0;
	r.ag.bind({ refresh: async () => void refreshed++ });
	try {
		const res = await drive(r.ag.provider.streamSimple(MODEL, { messages: [user("usage-update")] }, { sessionId: "pi-ctx-1" }));
		assert.equal(res.msg.stopReason, "stop");
		// Session totals keep PromptResponse.usage verbatim
		assert.equal(res.msg.usage.input, 655_853);
		assert.equal(res.msg.usage.output, 89_203);
		assert.equal(res.msg.usage.cacheRead, 14_862_409);
		// Context meter (pi's calculateContextTokens reads totalTokens first) gets usage_update.used, NOT 15.6M!
		assert.equal(res.msg.usage.totalTokens, 184_000);
		assert.equal(r.ag.models.find((m) => m.id === "default")?.contextWindow, 250_000);
		assert.ok(refreshed >= 1, "model registry refreshed when contextWindow size arrived");
	} finally {
		await r.ag.closeAll();
	}
});

test("context usage: without usage_update, a multi-round summed PromptResponse.usage averages per round and never overflows contextWindow", async () => {
	// Unit check of usageOf directly
	assert.equal(usageOf({ inputTokens: 655_853, outputTokens: 89_203, cachedReadTokens: 14_862_409 }, 184_000, 38, 1_000_000).totalTokens, 184_000);
	assert.equal(usageOf({ inputTokens: 600_000, outputTokens: 60_000, cachedReadTokens: 1_140_000 }, undefined, 6, 1_000_000).totalTokens, 300_000);
	assert.equal(usageOf({ inputTokens: 1200, outputTokens: 80, cachedReadTokens: 300 }, undefined, 2, 1_000_000).totalTokens, 1580);

	const r = rig();
	try {
		const res = await drive(r.ag.provider.streamSimple(MODEL, { messages: [user("multi-round-no-update")] }, { sessionId: "pi-ctx-2" }));
		assert.equal(res.msg.stopReason, "stop");
		assert.equal(res.msg.usage.input, 600_000);
		assert.equal(res.msg.usage.cacheRead, 1_140_000);
		// 6 inference rounds (initial + 5 after each tool completion): 1,800,000 / 6 = 300,000 (30%, not 180%!)
		assert.equal(res.msg.usage.totalTokens, 300_000);
	} finally {
		await r.ag.closeAll();
	}
});
