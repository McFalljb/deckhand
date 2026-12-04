import assert from "node:assert/strict";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { COMMAND_EVENT, forgetDeckhandEnv, MODE_EVENT, PANEL_ACTION_EVENT, SHELL_ROWS_EVENT } from "../lib/protocol.ts";
import { deskPanels } from "../lib/rows.ts";

function fakePi() {
	const handlers = new Map<string, ((...a: any[]) => any)[]>();
	const events = new Map<string, ((...a: any[]) => any)[]>();
	const tools = new Map<string, any>();
	const pi: any = {
		on: (name: string, fn: (...a: any[]) => any) => {
			(handlers.get(name) ?? handlers.set(name, []).get(name)!).push(fn);
		},
		events: {
			on: (name: string, fn: (...a: any[]) => any) => {
				const list = events.get(name) ?? events.set(name, []).get(name)!;
				list.push(fn);
				return () => {
					const i = list.indexOf(fn);
					if (i >= 0) list.splice(i, 1);
				};
			},
			emit: (name: string, data: unknown) => {
				for (const fn of [...(events.get(name) ?? [])]) fn(data);
			},
		},
		registerTool: (def: any) => tools.set(def.name, def),
		registerCommand: () => {},
		registerMessageRenderer: () => {},
		sendMessage: () => {},
		sendUserMessage: () => {},
		getAllTools: () => [...tools.keys()].map((name) => ({ name })),
		getCommands: () => [],
	};
	const fire = async (name: string, ev: any = {}, ctx: any = {}) => {
		for (const fn of handlers.get(name) ?? []) await fn(ev, ctx);
	};
	const ctx = (extra: Record<string, unknown> = {}) => ({
		mode: "tui",
		cwd: process.cwd(),
		isIdle: () => true,
		hasPendingMessages: () => false,
		ui: { setStatus: () => {}, setWidget: () => {}, notify: () => {} },
		sessionManager: { getSessionId: () => "sess-1", getSessionFile: () => "", getBranch: () => [] },
		...extra,
	});
	return { pi, tools, fire, ctx };
}

test("deskPanels Shells: shell tasks are clickable with id; timers carry id only; plain text preserved", () => {
	const panels = deskPanels(
		{
			runs: [],
			todos: [],
			shells: [
				{ id: "sh1", status: "5s", label: "npm test" },
				{ id: "wk2", status: "wakes in 1m", label: "check deploy" },
				{ id: "", status: "+1 more · /shells", label: "" },
			],
		},
		0,
	);
	const shells = panels.find((p) => p.panel === "shells")!;
	assert.deepEqual(shells.rows, [
		{ text: "Shells", head: true },
		{ text: "sh1 5s", tone: "accent", id: "sh1", clickable: true },
		{ text: "  npm test", tone: "muted" },
		{ text: "wk2 wakes in 1m", tone: "accent", id: "wk2" },
		{ text: "  check deploy", tone: "muted" },
		{ text: "+1 more · /shells", tone: "muted" },
	]);
});

test("bridge: forwards panel.action to PANEL_ACTION_EVENT and returns data.focus_tab_id or unhandled error", async () => {
	const dir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-pa-bridge-"));
	const sockPath = path.join(dir, "core.sock");
	const received: any[] = [];
	let clientSock: net.Socket | undefined;
	const srv = net.createServer((s) => {
		clientSock = s;
		s.setEncoding("utf8");
		let buf = "";
		s.on("data", (chunk: string) => {
			buf += chunk;
			let nl: number;
			while ((nl = buf.indexOf("\n")) >= 0) {
				const m = JSON.parse(buf.slice(0, nl));
				buf = buf.slice(nl + 1);
				received.push(m);
				if (m.type === "hello") {
					s.write(JSON.stringify({ v: 1, id: m.id, type: "result", result: { ok: true, data: { tab_id: 7, capabilities: ["pi_tab", "panels"] } } }) + "\n");
				}
			}
		});
	});
	await new Promise<void>((r) => srv.listen(sockPath, r));

	const prevSock = process.env.DECKHAND_SOCKET;
	const prevTok = process.env.DECKHAND_TOKEN;
	forgetDeckhandEnv();
	process.env.DECKHAND_SOCKET = sockPath;
	process.env.DECKHAND_TOKEN = "tok-panel-action";
	const f = fakePi();
	try {
		const { default: bridge } = await import("../extensions/bridge/index.ts");
		bridge(f.pi);
		await f.fire("session_start", {}, f.ctx());
		assert.ok(clientSock, "bridge connected");

		// Unhandled panel.action replies with clean error.
		clientSock!.write(JSON.stringify({ v: 1, id: "d1", type: "panel.action", panel: "shells", row: "sh1", action: "default" }) + "\n");
		await new Promise((r) => setTimeout(r, 40));
		const r1 = received.find((m) => m.id === "d1");
		assert.equal(r1?.result?.ok, false);
		assert.match(r1?.result?.error ?? "", /no panel action handler/);

		// Handled panel.action replies with data.focus_tab_id.
		f.pi.events.on(PANEL_ACTION_EVENT, (req: any) => {
			if (req.panel !== "shells") return;
			req.handled = true;
			req.reply({ ok: true, data: { focus_tab_id: 42 } });
		});
		clientSock!.write(JSON.stringify({ v: 1, id: "d2", type: "panel.action", panel: "shells", row: "sh1", action: "default" }) + "\n");
		await new Promise((r) => setTimeout(r, 40));
		const r2 = received.find((m) => m.id === "d2");
		assert.deepEqual(r2?.result, { ok: true, data: { focus_tab_id: 42 } });

		await f.fire("session_shutdown");
	} finally {
		if (prevSock === undefined) delete process.env.DECKHAND_SOCKET;
		else process.env.DECKHAND_SOCKET = prevSock;
		if (prevTok === undefined) delete process.env.DECKHAND_TOKEN;
		else process.env.DECKHAND_TOKEN = prevTok;
		forgetDeckhandEnv();
		srv.close();
		fs.rmSync(dir, { recursive: true, force: true });
	}
});

test("shell extension: panel.action opens running and finished task logs via show_file, errors cleanly if gone", async () => {
	const f = fakePi();
	const { default: shellExt } = await import("../extensions/shell/index.ts");
	shellExt(f.pi, { fastExitMs: 0 });
	await f.fire("session_start", {}, f.ctx());
	f.pi.events.emit(MODE_EVENT, true);

	const showCalls: any[] = [];
	f.pi.events.on(COMMAND_EVENT, (req: any) => {
		showCalls.push(req.command);
		f.pi.events.emit(`${COMMAND_EVENT}:reply:${req.requestId}`, { result: { ok: true, created_id: 88 } });
	});

	const bashBg = f.tools.get("bash_bg");
	assert.ok(bashBg, "bash_bg registered");
	// Start a quick task that stays alive briefly, then finishes.
	const res = await bashBg.execute("tc1", { command: "echo hi && sleep 0.25" }, undefined, undefined, f.ctx());
	const id: string = res.details.id;
	const outPath: string = res.details.output;
	assert.ok(id && outPath && fs.existsSync(outPath), "task started with log file");

	const dispatch = (row: string, action = "default") =>
		new Promise<any>((resolve) => {
			const req = { panel: "shells", row, action, handled: false, reply: resolve };
			f.pi.events.emit(PANEL_ACTION_EVENT, req);
			assert.equal(req.handled, true, "shells panel action handled");
		});

	// Running task: opens output log via show_file and returns focus_tab_id.
	const rRunning = await dispatch(id);
	assert.deepEqual(rRunning, { ok: true, data: { focus_tab_id: 88 } });
	assert.deepEqual(showCalls.at(-1), { type: "show_file", path: outPath });

	// Wait for task to finish, then click again: finished task's log still opens.
	await new Promise((r) => setTimeout(r, 400));
	const rFinished = await dispatch(id);
	assert.deepEqual(rFinished, { ok: true, data: { focus_tab_id: 88 } });

	// Delete the log file on disk: returns a clear error (toast in Deckhand).
	fs.unlinkSync(outPath);
	const rGone = await dispatch(id);
	assert.equal(rGone.ok, false);
	assert.match(rGone.error, /gone/i);

	// Unknown row id: returns a clear error.
	const rUnknown = await dispatch("sh999");
	assert.equal(rUnknown.ok, false);
	assert.match(rUnknown.error, /no longer available/i);

	// Unsupported action id: refused.
	const rBadAct = await dispatch(id, "kill");
	assert.equal(rBadAct.ok, false);
	assert.match(rBadAct.error, /unsupported/i);

	await f.fire("session_shutdown");
});
