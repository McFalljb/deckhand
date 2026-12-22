import "./subagent-env.ts"; // first: a home, temp folder and environment of its own
import assert from "node:assert/strict";
import fs from "node:fs";
import { registerHooks } from "node:module";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { COMMAND_EVENT, forgetDeckhandEnv, MODE_EVENT, OUR_SHELL_ROWS, PANEL_ACTION_EVENT, PANELS_EVENT, SHELL_ROWS_EVENT } from "../lib/protocol.ts";
import { capPanelRows, deskPanels, type Line } from "../lib/rows.ts";

const stubs: Record<string, string> = {
	typebox: "export const Type = new Proxy({}, { get: () => (...a) => ({}) });",
	"@earendil-works/pi-coding-agent": 'export const getAgentDir = () => "/tmp";',
	"@earendil-works/pi-tui": "export const visibleWidth = (s) => String(s).length; export const truncateToWidth = (s, n) => String(s).slice(0, n);",
};
registerHooks({
	resolve: (spec, ctx, next) =>
		spec in stubs ? { url: `data:text/javascript,${encodeURIComponent(stubs[spec])}`, shortCircuit: true } : next(spec, ctx),
});

/** Waits for `f` (a reply, a task's end); HANG_MS only catches a hang, never paces a test. */
const HANG_MS = 30_000;
async function waitUntil<T>(f: () => T | Promise<T>, what: string): Promise<NonNullable<T>> {
	const end = Date.now() + HANG_MS;
	for (let v = await f(); ; v = await f()) {
		if (v) return v as NonNullable<T>;
		assert.ok(Date.now() < end, `timed out waiting for ${what}`);
		await new Promise((r) => setTimeout(r, 10));
	}
}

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

test("deskPanels Shells: clickable only when Deckhand's own shell serves them; whole shell entry is the click target", () => {
	const shellData = [
		{ id: "sh1", status: "5s", label: "npm test" },
		{ id: "wk2", status: "wakes in 1m", label: "check deploy" },
		{ id: "", status: "+1 more · /shells", label: "" },
	];
	// Rows from another extension (ourShells false/unset): no id or clickable.
	const foreign = deskPanels({ runs: [], todos: [], shells: shellData }, 0).find((p) => p.panel === "shells")!;
	assert.deepEqual(foreign.rows, [
		{ text: "Shells", head: true },
		{ text: "sh1 5s", tone: "accent" },
		{ text: "  npm test", tone: "muted" },
		{ text: "wk2 wakes in 1m", tone: "accent" },
		{ text: "  check deploy", tone: "muted" },
		{ text: "+1 more · /shells", tone: "muted" },
	]);

	// Rows from Deckhand's own shell extension (ourShells: true): both lines of a task share id + clickable;
	// timers carry id only on both lines.
	const ours = deskPanels({ runs: [], todos: [], shells: shellData, ourShells: true } as any, 0).find((p) => p.panel === "shells")!;
	assert.deepEqual(ours.rows, [
		{ text: "Shells", head: true },
		{ text: "sh1 5s", tone: "accent", id: "sh1", clickable: true },
		{ text: "  npm test", tone: "muted", id: "sh1", clickable: true },
		{ text: "wk2 wakes in 1m", tone: "accent", id: "wk2" },
		{ text: "  check deploy", tone: "muted", id: "wk2" },
		{ text: "+1 more · /shells", tone: "muted" },
	]);

	// A shell's details (its whole command, cwd, start, exit code, output) ride on its first row only,
	// and only from Deckhand's own shell extension.
	const detailed = [{ id: "sh3", status: "exited, processes left in its group", label: "npm run dev", warn: true, command: "npm run dev\n  --port 3000", cwd: "/repo", started: 1_000, code: 1, output: "\x1b[31mready\x1b[0m\npassword=supersecretvalue123" }];
	const rich = deskPanels({ runs: [], todos: [], shells: detailed, ourShells: true } as any, 0).find((p) => p.panel === "shells")!;
	assert.deepEqual(rich.rows.slice(1), [
		{ text: "sh3 exited, processes left in its group", tone: "warning", id: "sh3", clickable: true, started_ms: 1_000, task: "npm run dev\n  --port 3000", output: "ready\npassword=[REDACTED]", cwd: "/repo", exit_code: 1 },
		{ text: "  npm run dev", tone: "muted", id: "sh3", clickable: true },
	]);
	const plain = deskPanels({ runs: [], todos: [], shells: detailed } as any, 0).find((p) => p.panel === "shells")!;
	for (const r of plain.rows) for (const k of ["task", "output", "cwd", "exit_code", "started_ms"]) assert.equal((r as any)[k], undefined, k);
});

test("panels extension: shells from another extension are not clickable; OUR_SHELL_ROWS are clickable", async () => {
	const prevSock = process.env.DECKHAND_SOCKET;
	const prevTok = process.env.DECKHAND_TOKEN;
	forgetDeckhandEnv();
	process.env.DECKHAND_SOCKET = "/tmp/fake-panels-b1.sock";
	process.env.DECKHAND_TOKEN = "tok-b1";
	const f = fakePi();
	const published: any[][] = [];
	f.pi.events.on(PANELS_EVENT, (list: any[]) => published.push(list));
	try {
		const { default: panelsExt } = await import("../extensions/panels/index.ts");
		panelsExt(f.pi);
		await f.fire("session_start", {}, f.ctx());
		f.pi.events.emit(MODE_EVENT, true);

		// Untagged rows (another shell): must NOT have id/clickable.
		f.pi.events.emit(SHELL_ROWS_EVENT, [{ id: "sh9", status: "4s", label: "sleep 5" }]);
		const foreignRows = published.at(-1)?.find((p) => p.panel === "shells")?.rows ?? [];
		assert.equal(foreignRows[1]?.id, undefined);
		assert.equal(foreignRows[1]?.clickable, undefined);

		// Tagged OUR_SHELL_ROWS: both lines carry id and clickable.
		const tagged = Object.assign([{ id: "sh1", status: "4s", label: "sleep 5" }], { [OUR_SHELL_ROWS]: true });
		f.pi.events.emit(SHELL_ROWS_EVENT, tagged);
		const ourRows = published.at(-1)?.find((p) => p.panel === "shells")?.rows ?? [];
		assert.equal(ourRows[1]?.id, "sh1");
		assert.equal(ourRows[1]?.clickable, true);
		assert.equal(ourRows[2]?.id, "sh1");
		assert.equal(ourRows[2]?.clickable, true);
		await f.fire("session_shutdown");
	} finally {
		await f.fire("session_shutdown");
		if (prevSock === undefined) delete process.env.DECKHAND_SOCKET;
		else process.env.DECKHAND_SOCKET = prevSock;
		if (prevTok === undefined) delete process.env.DECKHAND_TOKEN;
		else process.env.DECKHAND_TOKEN = prevTok;
		forgetDeckhandEnv();
	}
});

test("capPanelRows N4: over-long row id degrades to plain text (two long-prefix ids never merge); over-long action id is omitted", () => {
	const prefix = "run-" + "a".repeat(66);
	const rows: Line[] = [
		{
			text: "first long",
			tone: "accent",
			id: `${prefix}-1`,
			subtitle: "must drop",
			badge: "Running",
			clickable: true,
			actions: [{ id: "open", label: "Open" }],
		},
		{
			text: "second long",
			tone: "accent",
			id: `${prefix}-2`,
			subtitle: "also drop",
			clickable: true,
		},
		{
			text: "valid row with mixed actions",
			id: "run-ok",
			clickable: true,
			actions: [
				{ id: "act_" + "z".repeat(40), label: "Too Long Id", confirm: true },
				{ id: "open", label: "Open output" },
			],
		},
	];
	const capped = capPanelRows(rows);
	assert.deepEqual(capped[0], { text: "first long", tone: "accent" });
	assert.deepEqual(capped[1], { text: "second long", tone: "accent" });
	assert.equal(capped[2].id, "run-ok");
	assert.equal(capped[2].clickable, true);
	assert.deepEqual(capped[2].actions, [{ id: "open", label: "Open output" }]);
});

test("bridge panel.set size cap and N3 +N more count (250 rows -> +50 more, deterministic wait)", async (t) => {
	const realSetTimeout = globalThis.setTimeout;
	t.mock.method(
		globalThis,
		"setTimeout",
		((fn: (...a: any[]) => void, ms?: number, ...a: any[]) => realSetTimeout(fn, ms === 1000 ? 5 : ms, ...a)) as any,
	);

	const dir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-pa-cap-"));
	const sockPath = path.join(dir, "core.sock");
	const receivedRaw: string[] = [];
	const waiters: { pred: (raw: string) => boolean; resolve: (raw: string) => void }[] = [];
	const waitForLine = (pred: (raw: string) => boolean, what: string) => {
		const already = receivedRaw.find(pred);
		if (already) return Promise.resolve(already);
		return new Promise<string>((resolve, reject) => {
			const timer = realSetTimeout(() => {
				const idx = waiters.indexOf(entry);
				if (idx >= 0) waiters.splice(idx, 1);
				reject(new Error(`timeout waiting for ${what}`));
			}, HANG_MS);
			const entry = {
				pred,
				resolve: (raw: string) => {
					clearTimeout(timer);
					resolve(raw);
				},
			};
			waiters.push(entry);
		});
	};
	const srv = net.createServer((s) => {
		s.setEncoding("utf8");
		let buf = "";
		s.on("data", (chunk: string) => {
			buf += chunk;
			let nl: number;
			while ((nl = buf.indexOf("\n")) >= 0) {
				const raw = buf.slice(0, nl);
				buf = buf.slice(nl + 1);
				receivedRaw.push(raw);
				for (let i = waiters.length - 1; i >= 0; i--) {
					if (waiters[i].pred(raw)) {
						const w = waiters.splice(i, 1)[0];
						w.resolve(raw);
					}
				}
				const m = JSON.parse(raw);
				if (m.type === "hello") {
					s.write(JSON.stringify({ v: 1, id: m.id, type: "result", result: { ok: true, data: { tab_id: 9, capabilities: ["pi_tab", "panels"] } } }) + "\n");
				}
			}
		});
	});
	await new Promise<void>((r) => srv.listen(sockPath, r));

	const prevSock = process.env.DECKHAND_SOCKET;
	const prevTok = process.env.DECKHAND_TOKEN;
	forgetDeckhandEnv();
	process.env.DECKHAND_SOCKET = sockPath;
	process.env.DECKHAND_TOKEN = "tok-cap";
	const f = fakePi();
	try {
		const { default: bridge } = await import("../extensions/bridge/index.ts");
		bridge(f.pi);
		await f.fire("session_start", {}, f.ctx());
		await waitForLine((l) => l.includes(`"type":"hello"`), "hello");

		// 1. Build 200 maximal oversized rows (~1.5 MB raw JSON if uncapped), valid ids.
		const hugeRows: Line[] = Array.from({ length: 200 }, (_, i) => ({
			text: `worker-${i} ` + "x".repeat(4000),
			tone: "accent",
			id: `run-${i}`,
			subtitle: "s".repeat(4000),
			badge: "b".repeat(200),
			chips: Array.from({ length: 10 }, (_, c) => ({ label: `chip-${c}-` + "c".repeat(200), tone: "muted" as const })),
			started_ms: 1700000000000,
			clickable: true,
			actions: Array.from({ length: 8 }, (_, a) => ({ id: `act_${a}`, label: `Act ${a} ` + "l".repeat(200), confirm: true })),
		}));
		const hugeP = waitForLine((l) => l.includes(`"type":"panel.set"`) && l.includes(`"panel":"huge"`), "panel.set huge");
		f.pi.events.emit(PANELS_EVENT, [{ panel: "huge", title: "Huge", rows: hugeRows }]);
		const rawLine = await hugeP;

		assert.ok(Buffer.byteLength(rawLine, "utf8") < 512 * 1024, `panel.set line too large: ${Buffer.byteLength(rawLine, "utf8")} bytes`);
		const parsed = JSON.parse(rawLine);
		assert.ok(parsed.rows.length <= 201, "row count bounded");
		for (const row of parsed.rows) {
			assert.ok(Buffer.byteLength(row.text, "utf8") <= 240, "text <= 240 bytes");
			if (row.id) assert.ok(Buffer.byteLength(row.id, "utf8") <= 64, "id <= 64 bytes");
			if (row.subtitle) assert.ok(Buffer.byteLength(row.subtitle, "utf8") <= 240, "subtitle <= 240 bytes");
			if (row.badge) assert.ok(Buffer.byteLength(row.badge, "utf8") <= 32, "badge <= 32 bytes");
			if (row.chips) {
				assert.ok(row.chips.length <= 6, "chips <= 6");
				for (const ch of row.chips) assert.ok(Buffer.byteLength(ch.label, "utf8") <= 48, "chip <= 48 bytes");
			}
			if (row.actions) {
				assert.ok(row.actions.length <= 6, "actions <= 6");
				for (const a of row.actions) {
					assert.ok(Buffer.byteLength(a.id, "utf8") <= 32, "action id <= 32 bytes");
					assert.ok(Buffer.byteLength(a.label, "utf8") <= 48, "action label <= 48 bytes");
				}
			}
		}

		// 2. N3: 250 rows built via deskPanels and sent through the bridge must report "+50 more" (not "+1 more").
		const todos249 = Array.from({ length: 249 }, (_, i) => ({ id: i + 1, subject: `task ${i + 1}`, status: "pending" }));
		// 1 header + 249 todos = 250 rows.
		const ourPanels = deskPanels({ runs: [], todos: todos249, shells: [] }, 0).filter((p) => p.panel === "todos");
		const todosP = waitForLine((l) => l.includes(`"type":"panel.set"`) && l.includes(`"panel":"todos"`), "panel.set todos");
		f.pi.events.emit(PANELS_EVENT, ourPanels);
		const todosParsed = JSON.parse(await todosP);
		assert.equal(todosParsed.rows.length, 201);
		assert.deepEqual(todosParsed.rows.at(-1), { text: "+50 more", tone: "muted" });

		// 3. N3: third-party panel with 220 rows + existing "+30 more" adds to the trailing count -> "+50 more".
		const extRows: Line[] = [
			...Array.from({ length: 220 }, (_, i) => ({ text: `ext-${i}` })),
			{ text: "+30 more", tone: "muted" },
		];
		const extP = waitForLine((l) => l.includes(`"type":"panel.set"`) && l.includes(`"panel":"ext250"`), "panel.set ext250");
		f.pi.events.emit(PANELS_EVENT, [{ panel: "ext250", title: "Ext", rows: extRows }]);
		const extParsed = JSON.parse(await extP);
		assert.equal(extParsed.rows.length, 201);
		assert.deepEqual(extParsed.rows.at(-1), { text: "+50 more", tone: "muted" });

		await f.fire("session_shutdown");
	} finally {
		await f.fire("session_shutdown");
		if (prevSock === undefined) delete process.env.DECKHAND_SOCKET;
		else process.env.DECKHAND_SOCKET = prevSock;
		if (prevTok === undefined) delete process.env.DECKHAND_TOKEN;
		else process.env.DECKHAND_TOKEN = prevTok;
		forgetDeckhandEnv();
		srv.close();
		fs.rmSync(dir, { recursive: true, force: true });
	}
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
		await waitUntil(() => received.some((m) => m.type === "hello"), "the bridge's hello");
		assert.ok(clientSock, "bridge connected");

		// Unhandled panel.action replies with clean error.
		clientSock!.write(JSON.stringify({ v: 1, id: "d1", type: "panel.action", panel: "shells", row: "sh1", action: "default" }) + "\n");
		const r1 = await waitUntil(() => received.find((m) => m.id === "d1"), "the reply to d1");
		assert.equal(r1?.result?.ok, false);
		assert.match(r1?.result?.error ?? "", /no panel action handler/);

		// Handled panel.action replies with data.focus_tab_id.
		f.pi.events.on(PANEL_ACTION_EVENT, (req: any) => {
			if (req.panel !== "shells") return;
			req.handled = true;
			req.reply({ ok: true, data: { focus_tab_id: 42 } });
		});
		clientSock!.write(JSON.stringify({ v: 1, id: "d2", type: "panel.action", panel: "shells", row: "sh1", action: "default" }) + "\n");
		const r2 = await waitUntil(() => received.find((m) => m.id === "d2"), "the reply to d2");
		assert.deepEqual(r2?.result, { ok: true, data: { focus_tab_id: 42 } });

		await f.fire("session_shutdown");
	} finally {
		await f.fire("session_shutdown");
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
	const outText: string = res?.content?.[0]?.text ?? "";
	const id = /\b(sh\d+)\b/.exec(outText)?.[1] ?? "";
	const outPath = (/output:\s*(.+)/i.exec(outText)?.[1] ?? "").trim();
	assert.ok(id && outPath && fs.existsSync(outPath), `task started with log file (got: ${outText})`);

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
	const shellList = f.tools.get("shell_list");
	await waitUntil(async () => new RegExp(`^${id}  exit 0`, "m").test((await shellList.execute("tc2", {}))?.content?.[0]?.text ?? ""), `${id} to finish`);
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
