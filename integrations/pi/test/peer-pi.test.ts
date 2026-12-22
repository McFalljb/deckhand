// Tests for Deckhand peer Pi tab controls (lib/peer-pi.ts + extensions/bridge/index.ts).
// Uses a local mock Unix socket; never starts a real Deckhand or pi.
import "./subagent-env.ts"; // first: a home, temp folder and environment of its own
import assert from "node:assert/strict";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import "./typebox-stub.ts";
import {
	peerCloseCommand,
	peerEventText,
	peerOpenCommand,
	peerOpenResult,
	peerSendCommand,
	peerStatusCommand,
	peerStatusResult,
	slashCommandName,
	unknownSlashError,
} from "../lib/peer-pi.ts";
import { BROWSER_COMMANDS, forgetDeckhandEnv } from "../lib/protocol.ts";

test("peer-pi helpers: command builders, result formatting, slash validation, and wakeup text", () => {
	assert.deepEqual(
		peerOpenCommand({ cwd: "/repo/wt", title: "arm-a", model: "anthropic/claude-opus-4-6", prompt: "/autoresearch go" }),
		{ type: "pi_tab_open", cwd: "/repo/wt", title: "arm-a", model: "anthropic/claude-opus-4-6", prompt: "/autoresearch go" },
	);
	assert.throws(() => peerOpenCommand({ cwd: "   " }), /cwd/);
	assert.deepEqual(peerStatusCommand({ tabId: 42 }), { type: "pi_tab_status", tab_id: 42 });
	assert.throws(() => peerStatusCommand({ tabId: 0 }), /tabId/);
	assert.deepEqual(peerSendCommand({ tabId: 42, message: "/autoresearch go" }), { type: "pi_tab_send", tab_id: 42, message: "/autoresearch go" });
	assert.throws(() => peerSendCommand({ tabId: 42, message: "  " }), /message/);
	assert.deepEqual(peerCloseCommand({ tabId: 42 }), { type: "pi_tab_close", tab_id: 42 });

	// pi_tab_* are private to the bridge and must NOT be exposed in BROWSER_COMMANDS
	for (const cmd of ["pi_tab_open", "pi_tab_status", "pi_tab_send", "pi_tab_close"]) {
		assert.equal(BROWSER_COMMANDS.has(cmd), false, `${cmd} must stay out of BROWSER_COMMANDS`);
	}

	assert.equal(slashCommandName("/autoresearch go"), "autoresearch");
	assert.equal(slashCommandName("/skill:perf-swarm"), "skill:perf-swarm");
	assert.equal(slashCommandName("plain prompt"), undefined);
	assert.equal(slashCommandName(" /autoresearch go"), undefined); // leading space is NOT a pi slash command
	assert.equal(slashCommandName("/autoresearch\ngo"), "autoresearch\ngo"); // newline does not split like space

	const cmds = [{ name: "autoresearch" }, { name: "skill:perf-swarm" }];
	assert.equal(unknownSlashError("/autoresearch go", cmds), undefined);
	assert.equal(unknownSlashError("/skill:perf-swarm", cmds), undefined);
	assert.equal(unknownSlashError("hello", cmds), undefined);
	assert.match(unknownSlashError("/autoresearch\ngo", cmds) ?? "", /unknown slash command/);
	assert.match(unknownSlashError("/model opus", cmds) ?? "", /unknown slash command \/model/);
	assert.match(unknownSlashError("/compact", cmds) ?? "", /unknown slash command \/compact/);

	const opened = peerOpenResult({ created_id: 12, data: { tab_id: 12, session_id: 5, pi_session_id: "u1", cwd: "/proj", title: "arm-a" } });
	assert.equal(opened.details.tabId, 12);
	assert.equal(opened.details.sessionId, 5);
	assert.match(opened.text, /peer Pi tab 12/);
	assert.match(opened.text, /idle, waits on the user, errors, or stops/);
	assert.doesNotMatch(opened.text, /adopted/);

	const status = peerStatusResult({ data: { tab_id: 12, session_id: 5, state: "working", agent: "working", ready: true, waiting: false, question: false, blockers: [] } });
	assert.equal(status.details.state, "working");
	assert.equal(status.details.ready, true);

	assert.match(peerEventText({ tab_id: 12, session_id: 5, title: "arm-a", state: "idle", agent: "idle" }), /peer Pi tab 12 \("arm-a", session 5\) is now idle/);
	assert.match(peerEventText({ tab_id: 12, session_id: 5, state: "idle", ran: false }), /did not start an LLM turn/);
	assert.match(peerEventText({ tab_id: 12, session_id: 5, state: "adopted" }), /adopted by the user/);
	assert.match(peerEventText({ tab_id: 12, session_id: 5, state: "working", waiting: true }), /waiting on a user dialog/);
	assert.match(peerEventText({ tab_id: 12, session_id: 5, state: "idle", blockers: ["shell sh1: dev server"] }), /shell sh1: dev server/);
});

async function withMockDeckhand(opts: { peerTab?: boolean; controlToken?: boolean }, run: (rig: {
	tools: Map<string, any>;
	sentUser: any[];
	sentMessages: any[];
	wire: any[];
	pushFromCore: (msg: Record<string, unknown>) => void;
	waitWire: (pred: (m: any) => boolean) => Promise<any>;
}) => Promise<void>) {
	const dir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-peer-pi-"));
	const sockPath = path.join(dir, "core.sock");
	const wire: any[] = [];
	const wireWaiters: ((m: any) => void)[] = [];
	let clientSock: net.Socket | undefined;

	const server = net.createServer((s) => {
		clientSock = s;
		s.setEncoding("utf8");
		let buf = "";
		s.on("data", (chunk: string) => {
			buf += chunk;
			let nl: number;
			while ((nl = buf.indexOf("\n")) >= 0) {
				const raw = buf.slice(0, nl).trim();
				buf = buf.slice(nl + 1);
				if (!raw) continue;
				const m = JSON.parse(raw);
				wire.push(m);
				for (const w of [...wireWaiters]) w(m);
				if (m.type === "hello") {
					s.write(`${JSON.stringify({
						v: 1,
						id: m.id,
						type: "result",
						result: {
							ok: true,
							data: {
								tab_id: 7,
								capabilities: ["pi_tab", "panels", "state", "events"],
								...(opts.peerTab ? { peer_tab: true } : {}),
							},
						},
					})}\n`);
				} else if (m.type === "command") {
					const c = m.command;
					if (c.type === "pi_tab_open") {
						s.write(`${JSON.stringify({ v: 1, id: m.id, type: "result", result: { ok: true, created_id: 99, data: { tab_id: 99, session_id: 14, pi_session_id: "peer-uuid", cwd: c.cwd, title: c.title ?? "pi" } } })}\n`);
					} else if (c.type === "pi_tab_status") {
						s.write(`${JSON.stringify({ v: 1, id: m.id, type: "result", result: { ok: true, data: { tab_id: c.tab_id, session_id: 14, state: "idle", agent: "idle", ready: true, waiting: false, question: false, blockers: [] } } })}\n`);
					} else if (c.type === "pi_tab_send") {
						s.write(`${JSON.stringify({ v: 1, id: m.id, type: "result", request_id: 501, result: { ok: true, pending: true } })}\n`);
						setTimeout(() => {
							s.write(`${JSON.stringify({ v: 1, type: "event", event: "finished", request_id: 501, result: { ok: true } })}\n`);
						}, 10);
					} else if (c.type === "pi_tab_close") {
						s.write(`${JSON.stringify({ v: 1, id: m.id, type: "result", result: { ok: true } })}\n`);
					}
				}
			}
		});
	});
	await new Promise<void>((resolve) => server.listen(sockPath, resolve));

	forgetDeckhandEnv();
	process.env.DECKHAND_SOCKET = sockPath;
	process.env.DECKHAND_TOKEN = "tok-peer-test";
	if (opts.controlToken) process.env.DECKHAND_CONTROL_TOKEN = "ctrl-tok";
	else delete process.env.DECKHAND_CONTROL_TOKEN;

	const handlers = new Map<string, ((...a: any[]) => any)[]>();
	const events = new Map<string, ((...a: any[]) => any)[]>();
	const tools = new Map<string, any>();
	const sentUser: any[] = [];
	const sentMessages: any[] = [];
	const pi: any = {
		on: (n: string, fn: any) => (handlers.get(n) ?? handlers.set(n, []).get(n)!).push(fn),
		registerTool: (t: any) => tools.set(t.name, t),
		registerCommand: () => {},
		getCommands: () => [{ name: "autoresearch" }, { name: "skill:perf-swarm" }],
		sendUserMessage: (content: any, options: any) => sentUser.push({ content, options }),
		sendMessage: (msg: any, options: any) => sentMessages.push({ msg, options }),
		events: {
			on: (n: string, fn: any) => {
				(events.get(n) ?? events.set(n, []).get(n)!).push(fn);
				return () => {};
			},
			emit: (n: string, p: any) => {
				for (const fn of events.get(n) ?? []) fn(p);
			},
		},
	};

	const bridgeMod = await import("../extensions/bridge/index.ts");
	bridgeMod.default(pi);
	const ctx: any = {
		mode: "tui",
		cwd: dir,
		isIdle: () => true,
		hasPendingMessages: () => false,
		sessionManager: { getSessionId: () => "owner-uuid", getSessionFile: () => "" },
	};
	for (const fn of handlers.get("session_start") ?? []) await fn({}, ctx);
	for (const fn of handlers.get("resources_discover") ?? []) await fn({ type: "resources_discover", cwd: dir, reason: "startup" }, ctx);
	await new Promise<void>((resolve) => setTimeout(resolve, 0));

	const waitWire = (pred: (m: any) => boolean) => {
		const hit = wire.find(pred);
		if (hit) return Promise.resolve(hit);
		return new Promise<any>((resolve, reject) => {
			const t = setTimeout(() => reject(new Error("wire timeout")), 2000);
			const cb = (m: any) => {
				if (pred(m)) {
					clearTimeout(t);
					const i = wireWaiters.indexOf(cb);
					if (i >= 0) wireWaiters.splice(i, 1);
					resolve(m);
				}
			};
			wireWaiters.push(cb);
		});
	};

	try {
		await run({
			tools,
			sentUser,
			sentMessages,
			wire,
			pushFromCore: (msg) => clientSock?.write(`${JSON.stringify({ v: 1, ...msg })}\n`),
			waitWire,
		});
	} finally {
		for (const fn of handlers.get("session_shutdown") ?? []) await fn({}, ctx);
		clientSock?.destroy();
		await new Promise<void>((resolve) => server.close(() => resolve()));
		forgetDeckhandEnv();
		fs.rmSync(dir, { recursive: true, force: true });
	}
}

test("bridge: regular project pi tab registers pi_tab_* tools, drives them, handles expand slash prompts and pi.peer_event wakeups", async () => {
	await withMockDeckhand({}, async ({ tools, sentUser, sentMessages, pushFromCore, waitWire }) => {
		assert.deepEqual([...tools.keys()].sort(), ["peer", "pi_tab_close", "pi_tab_open", "pi_tab_send", "pi_tab_status"]);
		assert.doesNotMatch(tools.get("pi_tab_open").description, /adopted/);
		assert.match(tools.get("pi_tab_close").description, /typed or prompted/);
		assert.doesNotMatch(tools.get("pi_tab_close").description, /adopted/);

		const opened = await tools.get("pi_tab_open").execute("c1", { cwd: "/proj/arm-a", title: "arm-a", prompt: "/autoresearch go" });
		assert.equal(opened.details.tabId, 99);
		assert.equal(opened.details.sessionId, 14);

		const st = await tools.get("pi_tab_status").execute("c2", { tabId: 99 });
		assert.equal(st.details.state, "idle");

		const sent = await tools.get("pi_tab_send").execute("c3", { tabId: 99, message: "/skill:perf-swarm" });
		assert.match(sent.content[0].text, /Delivered message/);

		const closed = await tools.get("pi_tab_close").execute("c4", { tabId: 99 });
		assert.match(closed.content[0].text, /Closed peer Pi tab 99/);

		// Inbound pi.prompt with expand: true dispatches known extension/skill command with expandPromptTemplates + followUp
		pushFromCore({ id: "d1", type: "pi.prompt", expand: true, text: "/autoresearch go" });
		const r1 = await waitWire((m) => m.id === "d1" && m.type === "result");
		assert.equal(r1.result.ok, true);
		assert.equal(sentUser.length, 1);
		assert.equal(sentUser[0].content, "/autoresearch go");
		assert.deepEqual(sentUser[0].options, { expandPromptTemplates: true, deliverAs: "followUp" });

		// Built-in TUI slash command (/model) rejected explicitly by bridge when expand: true
		pushFromCore({ id: "d2", type: "pi.prompt", expand: true, text: "/model opus" });
		const r2 = await waitWire((m) => m.id === "d2" && m.type === "result");
		assert.equal(r2.result.ok, false);
		assert.match(r2.result.error, /unknown slash command \/model/);

		// Inbound pi.peer_event wakes coordinator via pi.sendMessage and acknowledges ok so core clears outbox
		pushFromCore({ id: "d3", type: "pi.peer_event", tab_id: 99, session_id: 14, title: "arm-a", state: "idle", agent: "idle" });
		const r3 = await waitWire((m) => m.id === "d3" && m.type === "result");
		assert.equal(r3.result.ok, true);
		assert.equal(sentMessages.length, 1);
		assert.equal(sentMessages[0].msg.customType, "deckhand-peer");
		assert.match(sentMessages[0].msg.content, /arm-a/);
		assert.deepEqual(sentMessages[0].options, { triggerTurn: true, deliverAs: "followUp" });
	});
});

test("bridge: peer tabs (peer_tab: true) do NOT register pi_tab_* tools; Home (DECKHAND_CONTROL_TOKEN) does", async () => {
	await withMockDeckhand({ peerTab: true }, async ({ tools }) => {
		assert.deepEqual([...tools.keys()].sort(), ["peer"], "peer tab must not register pi_tab_* (max depth 1), but keeps peer messaging");
	});
	await withMockDeckhand({ controlToken: true }, async ({ tools }) => {
		assert.deepEqual([...tools.keys()].sort(), ["peer", "pi_tab_close", "pi_tab_open", "pi_tab_send", "pi_tab_status"], "Home (Atlas) registers peer + pi_tab_*");
	});
});
