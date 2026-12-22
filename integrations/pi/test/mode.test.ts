// `kit:desk:mode`, bridge startup/prompt-queueing, status/naming, and pi 1.8 reload invalidation.
// Loads the real extensions into test/pi-rules.ts against a fake Deckhand Unix socket (never runs pi).
import "./subagent-env.ts"; // first: a home, temp folder and environment of its own
import assert from "node:assert/strict";
import net from "node:net";
import path from "node:path";
import { test } from "node:test";
import * as protocol from "../lib/protocol.ts";
import { COMMAND_EVENT, CONTROL_EVENT, MODE_EVENT, PANEL_ACTION_EVENT, RELOAD_COMMAND, SHELL_ROWS_EVENT } from "../lib/protocol.ts";
import { piRules } from "./pi-rules.ts";
import { assertOrdered, fakeTimers, installPiStubs, type Scope, waitUntil, withScope, witnesses } from "./pi-suite-helpers.ts";

installPiStubs();

const MODE_QUERY = "kit:desk:mode?";
const OUR_SHELL = path.join(import.meta.dirname, "../extensions/shell/index.ts");
const BRIDGE_ENV_KEYS = ["DECKHAND_SOCKET", "DECKHAND_TOKEN", "DECKHAND_CONTROL_TOKEN", "DECKHAND_SHOTS_DIR", "PI_DESK_SOCKET", "PI_DESK_TOKEN"] as const;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const flushMacrotasks = async (n = 2) => {
	for (let i = 0; i < n; i++) await new Promise((r) => setImmediate(r));
};

function clearBridgeEnv(s: Scope, env: Record<string, string> = {}) {
	const blank = Object.fromEntries(BRIDGE_ENV_KEYS.map((k) => [k, undefined as string | undefined]));
	s.deckhandEnv({ ...blank, ...env }, true);
}

/** Fake Deckhand Unix-socket server with deterministic waitFor + connection-close tracking. */
async function fakeDeckhand(
	s: Scope,
	opts: { delay?: number; silent?: boolean; holdCommands?: boolean; onMessage?: (m: any) => void } = {},
) {
	const dir = s.tempDir("dh-m-");
	const sock = path.join(dir, "s");
	const hellos: string[] = [];
	const got: any[] = [];
	const waiters = new Set<() => void>();
	const conns = new Set<net.Socket>();
	let closedCount = 0;
	const notify = () => {
		for (const w of [...waiters]) w();
	};
	const server = net.createServer((c) => {
		conns.add(c);
		c.on("close", () => {
			conns.delete(c);
			closedCount++;
			notify();
		});
		c.on("error", () => {});
		let buf = "";
		c.setEncoding("utf8");
		c.on("data", (d: string) => {
			buf += d;
			let nl: number;
			while ((nl = buf.indexOf("\n")) >= 0) {
				const m = JSON.parse(buf.slice(0, nl));
				buf = buf.slice(nl + 1);
				const reply = (o: any) => !c.destroyed && c.write(JSON.stringify({ v: 1, type: "result", id: m.id, ...o }) + "\n");
				if (m.type === "hello") {
					hellos.push(m.token);
					if (!opts.silent) {
						setTimeout(
							() => reply({ result: { ok: true, data: { tab_id: 4, reconnect_token: `r${hellos.length}`, capabilities: ["pi_tab", "panels", "state", "events"] } } }),
							opts.delay ?? 0,
						);
					}
				} else {
					got.push(m);
					opts.onMessage?.(m);
					notify();
					if (m.type !== "result" && !(opts.holdCommands && m.type === "command")) reply({ result: { ok: true } });
				}
			}
		});
	});
	await new Promise<void>((r) => server.listen(sock, r));
	s.server(server, conns);

	const waitFor = (what: string, match: (m: any) => boolean, ms = 4000) =>
		new Promise<any>((resolve, reject) => {
			const check = () => {
				const m = got.find(match);
				if (!m) return;
				done();
				resolve(m);
			};
			const timer = setTimeout(
				() => (done(), reject(new Error(`no ${what} within ${ms} ms (got ${JSON.stringify(got.map((m) => [m.type, m.panel, m.rows?.map((r: any) => r.text) ?? m.blockers]))})`))),
				ms,
			);
			const done = () => (clearTimeout(timer), waiters.delete(check));
			waiters.add(check);
			check();
		});
	const send = (o: any) => {
		for (const c of conns) if (!c.destroyed) c.write(JSON.stringify({ v: 1, ...o }) + "\n");
	};
	const sendLast = (o: any) => {
		const last = [...conns].at(-1);
		if (last && !last.destroyed) last.write(JSON.stringify({ v: 1, ...o }) + "\n");
	};
	const dropConns = () => {
		for (const c of conns) c.destroy();
	};
	const fence = async (id: string, lastOnly = false) => {
		const msg = { id, type: "pi.name", name: "" };
		if (lastOnly) sendLast(msg);
		else send(msg);
		await waitFor(id, (m) => m.type === "result" && m.id === id);
	};
	const waitClosed = (target = closedCount + 1) =>
		waitUntil(() => closedCount >= target, { label: `socket close >= ${target}` });

	return { sock, hellos, got, conns, waitFor, waitClosed, dropConns, send, sendLast, fence, closedCount: () => closedCount };
}

/** Pure read-only protocol invariant check on every wire message observed by fakeDeckhand. */
function checkBridgeWireInvariants(dh: { got: any[] }) {
	const resultIds = new Set<string>();
	for (const m of dh.got) {
		assert.equal(m.v, 1, `wire message missing v=1: ${JSON.stringify(m)}`);
		assert.equal(typeof m.type, "string", `wire message missing type: ${JSON.stringify(m)}`);
		if (m.type === "result" && typeof m.id === "string") {
			assert.equal(resultIds.has(m.id), false, `duplicate result reply for id ${m.id}`);
			resultIds.add(m.id);
		}
	}
	assert.ok(!JSON.stringify(dh.got).includes("never-sent"), "secret apiKey must never cross wire");
}

function standInSidebar() {
	const s = { column: false, order: [] as string[] };
	let ui: unknown;
	let desk = false;
	const factory = (pi: any) => {
		pi.events.on(MODE_EVENT, (on: unknown) => {
			s.order.push(`mode:${on}`);
			if (!ui) return;
			desk = on === true;
			s.column = !desk;
		});
		pi.on("session_start", (_e: unknown, ctx: any) => {
			if (ctx.mode !== "tui") return;
			s.order.push("ready");
			ui = ctx.ui;
			s.column = !desk;
		});
		pi.on("session_shutdown", () => void (ui = undefined));
	};
	return { s, factory };
}

const slowStart = (ms: number) => (pi: any) => pi.on("session_start", () => sleep(ms));
const fromFile = async (file: string, opts?: Record<string, unknown>): Promise<[string, (pi: any) => unknown]> => {
	const mod = (await import(`${file}?${Math.random()}`)).default;
	return [file, opts ? (pi: any) => mod(pi, opts) : mod];
};

function makePi(s: Scope, sessionId = "s1") {
	const pi = piRules();
	let shutDown = false;
	const origFire = pi.fire;
	pi.fire = (e: string, ev?: any) => {
		if (e === "session_shutdown") shutDown = true;
		return origFire(e, ev);
	};
	s.defer(async () => {
		if (!shutDown) await origFire("session_shutdown");
	});
	Object.assign(pi.ctx.sessionManager, { getSessionId: () => sessionId, getSessionFile: () => "" });
	return pi;
}

async function loadBridge(pi: ReturnType<typeof piRules>, opts?: { bridgeOpts?: Record<string, unknown>; wrapApi?: (api: any) => any }) {
	const bridge = (await import(`../extensions/bridge/index.ts?${Math.random()}`)).default;
	await pi.load("/deckhand/pi/extensions/bridge", (api: any) => {
		const wrapped = opts?.wrapApi ? opts.wrapApi(api) : api;
		return opts?.bridgeOpts ? bridge(wrapped, opts.bridgeOpts) : bridge(wrapped);
	});
}

async function startRuntime(
	s: Scope,
	others: [string, (pi: any) => unknown][],
	opts: { reason?: string; bridgeOpts?: { modeWaitMs?: number; panelEveryMs?: number }; sessionId?: string; model?: unknown; thinking?: string; wrapApi?: (api: any) => any } = {},
) {
	const pi = makePi(s, opts.sessionId ?? "s1");
	if (opts.model !== undefined) pi.ctx.model = opts.model;
	if (opts.thinking !== undefined) pi.ctx.thinkingLevel = opts.thinking;
	await loadBridge(pi, { bridgeOpts: opts.bridgeOpts, wrapApi: opts.wrapApi });
	for (const [p, f] of others) await pi.load(p, f);
	const t0 = Date.now();
	const r = await pi.start(opts.reason ?? "startup");
	assert.deepEqual(r, { exitCode: 0, errors: [] });
	return { pi, startMs: Date.now() - t0 };
}

test("mode: protocol constant, sidebar delivery matrix (slow start, delayed hello, reload/new, late/re-entrant query, silent cap, failed connect, outside Deckhand)", async () => {
	assert.equal((protocol as Record<string, unknown>).MODE_QUERY, MODE_QUERY);
	const { MODE_WAIT_MS } = await import("../extensions/bridge/index.ts");
	assert.equal(MODE_WAIT_MS, 1000);

	const w = witnesses(["slow_start", "delayed_hello", "reload_new", "late_query", "reentrant_query", "silent_cap", "connect_fail", "outside_desk"]);

	// 1. Slow extension in between & delayed hello both hide sidebar column by end of start.
	for (const tc of [
		{ id: "slow_start" as const, delay: 0, others: (sf: any) => [["/user/computer-use", slowStart(80)], ["/user/sidebar", sf]] as [string, any][] },
		{ id: "delayed_hello" as const, delay: 35, others: (sf: any) => [["/user/sidebar", sf]] as [string, any][] },
	]) {
		await withScope(async (s) => {
			const dh = await fakeDeckhand(s, { delay: tc.delay });
			clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
			const side = standInSidebar();
			await startRuntime(s, tc.others(side.factory));
			assert.equal(side.s.column, false, `${tc.id}: column hidden`);
			checkBridgeWireInvariants(dh);
			w.hit(tc.id);
		});
	}

	// 2. Reload and session switch ("new") reconnect with reconnect tokens and hide new sidebar.
	await withScope(async (s) => {
		const dh = await fakeDeckhand(s);
		clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
		const first = await startRuntime(s, [["/user/computer-use", slowStart(40)], ["/user/sidebar", standInSidebar().factory]]);
		await first.pi.fire("session_shutdown");
		for (const reason of ["reload", "new"]) {
			const side = standInSidebar();
			const next = await startRuntime(s, [["/user/computer-use", slowStart(40)], ["/user/sidebar", side.factory]], { reason });
			assert.equal(side.s.column, false, reason);
			await next.pi.fire("session_shutdown");
		}
		assert.deepEqual(dh.hellos, ["t", "r1", "r2"], "each later runtime said hello with reconnect token");
		checkBridgeWireInvariants(dh);
		w.hit("reload_new");
	});

	// 3. Late MODE_QUERY & re-entrant MODE_QUERY guard; closed bridge answers nothing.
	await withScope(async (s) => {
		const dh = await fakeDeckhand(s);
		clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
		const { pi } = await startRuntime(s, []);
		const heard: unknown[] = [];
		pi.events.on(MODE_EVENT, (on: unknown) => heard.push(on));
		pi.events.emit(MODE_QUERY, undefined);
		assert.deepEqual(heard, [true]);
		w.hit("late_query");

		let reentrantCount = 0;
		pi.events.on(MODE_EVENT, () => {
			reentrantCount++;
			if (reentrantCount < 10_000) pi.events.emit(MODE_QUERY, undefined);
		});
		pi.events.emit(MODE_QUERY, undefined);
		assert.equal(reentrantCount, 1, "nested query is not answered");
		pi.events.emit(MODE_QUERY, undefined);
		assert.equal(reentrantCount, 2, "subsequent outer query answered again");
		w.hit("reentrant_query");

		const beforeShutdown = heard.length;
		await pi.fire("session_shutdown");
		pi.events.emit(MODE_QUERY, undefined);
		assert.equal(heard.length, beforeShutdown, "closed bridge answers nothing");
		checkBridgeWireInvariants(dh);
	});

	// 4. Silent Deckhand caps startup wait at modeWaitMs; missing socket fails fast before sidebar starts; outside Deckhand emits nothing.
	await withScope(async (s) => {
		const dh = await fakeDeckhand(s, { silent: true });
		clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
		const side = standInSidebar();
		const { startMs } = await startRuntime(s, [["/user/sidebar", side.factory]], { bridgeOpts: { modeWaitMs: 100 } });
		assert.ok(startMs >= 70 && startMs < 1500, `start took ${startMs}ms (cap 100ms)`);
		assert.equal(side.s.column, true);
		w.hit("silent_cap");
	});
	await withScope(async (s) => {
		const dir = s.tempDir("dh-none-");
		clearBridgeEnv(s, { DECKHAND_SOCKET: path.join(dir, "none.sock"), DECKHAND_TOKEN: "t" });
		const side = standInSidebar();
		await startRuntime(s, [["/user/sidebar", side.factory]]);
		assert.deepEqual(side.s.order.slice(0, 2), ["mode:false", "ready"], "failed connect emits false before sidebar starts");
		assert.equal(side.s.column, true);
		w.hit("connect_fail");
	});
	await withScope(async (s) => {
		clearBridgeEnv(s, {});
		const side = standInSidebar();
		const { pi } = await startRuntime(s, [["/user/sidebar", side.factory]]);
		assert.deepEqual(pi.emitted.filter(([e]) => e === MODE_EVENT), []);
		pi.events.emit(MODE_QUERY, undefined);
		assert.deepEqual(pi.emitted.filter(([e]) => e === MODE_EVENT), []);
		assert.deepEqual(side.s.order, ["ready"]);
		assert.equal(side.s.column, true);
		w.hit("outside_desk");
	});

	w.assertAllHit("mode matrix");
});

test("mode: shell panel & blocker delivery works both with our shell alone and when stepping back for another shell", async () => {
	const otherShell = (pi: any) => {
		const tool = (name: string, execute = async () => ({ content: [{ type: "text", text: "ok" }] })) =>
			pi.registerTool({ name, label: name, description: name, parameters: {}, execute });
		tool("bash_bg", async () => {
			pi.events.emit(SHELL_ROWS_EVENT, [{ id: "sh1", status: "0s", label: "a long build" }]);
			return { content: [{ type: "text", text: "Started sh1" }] };
		});
		for (const name of ["monitor", "wake_later", "shell_stop", "shell_list"]) tool(name);
	};

	const w = witnesses(["our_shell", "other_shell"]);
	for (const tc of [
		{ id: "our_shell" as const, shells: async () => [await fromFile(OUR_SHELL, { fastExitMs: 0 })], owner: OUR_SHELL },
		{ id: "other_shell" as const, shells: async () => [await fromFile(OUR_SHELL), ["/user/other-shell", otherShell] as [string, any]], owner: "/user/other-shell" },
	]) {
		await withScope(async (s) => {
			const dh = await fakeDeckhand(s);
			clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
			const { pi } = await startRuntime(
				s,
				[await fromFile(path.join(import.meta.dirname, "../extensions/panels/index.ts")), ...(await tc.shells())],
				{ bridgeOpts: { panelEveryMs: 40 } },
			);
			const bg = pi.tools().find((t: any) => t.name === "bash_bg");
			assert.equal(bg?.owner, tc.owner);
			await bg.tool.execute("1", { command: "sleep 5", description: "a long build" }, undefined, undefined, pi.ctx);
			await dh.waitFor("Shells panel.set sh1", (m) => m.type === "panel.set" && m.panel === "shells" && m.rows?.some((r: any) => /^sh1 /.test(r.text)));
			await dh.waitFor("pi.status blocker sh1", (m) => m.type === "pi.status" && m.blockers?.some((b: string) => /^shell sh1: /.test(b)));
			checkBridgeWireInvariants(dh);
			w.hit(tc.id);
		});
	}
	w.assertAllHit("shell mode");
});

test("bridge: pi.status model/provider/thinking, absent model omission, compaction idle deferral, pi.name validation, and desk_show session stripping", async () => {
	const w = witnesses(["model_switch", "no_model", "compact_defer", "pi_name_missing", "pi_name_ok", "pi_name_refused", "desk_show"]);

	// 1. Model/provider/thinking updates + no apiKey leak + absent model omission.
	await withScope(async (s) => {
		const dh = await fakeDeckhand(s);
		clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
		const { pi } = await startRuntime(s, [], { model: { id: "claude-sonnet-9", provider: "anthropic", apiKey: "never-sent" }, thinking: "high" });
		const first = await dh.waitFor("initial model status", (m) => m.type === "pi.status" && m.model === "claude-sonnet-9");
		assert.equal(first.provider, "anthropic");
		assert.equal(first.thinking, "high");
		pi.ctx.model = { id: "gpt-9", provider: "openai" };
		await pi.fire("model_select", { type: "model_select", model: pi.ctx.model, previousModel: undefined, source: "set" });
		await dh.waitFor("switched model status", (m) => m.type === "pi.status" && m.model === "gpt-9" && m.provider === "openai");
		pi.ctx.thinkingLevel = "low";
		await pi.fire("thinking_level_select", { type: "thinking_level_select", level: "low", previousLevel: "high" });
		await dh.waitFor("switched thinking status", (m) => m.type === "pi.status" && m.model === "gpt-9" && m.thinking === "low");
		checkBridgeWireInvariants(dh);
		w.hit("model_switch");
	});
	await withScope(async (s) => {
		const dh = await fakeDeckhand(s);
		clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
		await startRuntime(s, []);
		const st = await dh.waitFor("model-less pi.status", (m) => m.type === "pi.status");
		assert.ok(!("model" in st) && !("provider" in st) && !("thinking" in st), JSON.stringify(st));
		w.hit("no_model");
	});

	// 2. agent_settled defers idle when another extension starts compaction in a microtask.
	await withScope(async (s) => {
		const dh = await fakeDeckhand(s);
		clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
		const { pi } = await startRuntime(s, [], { model: { id: "default", provider: "antigravity" } });
		await dh.waitFor("pi.status", (m) => m.type === "pi.status");
		let running = true;
		let compacting = false;
		pi.ctx.isIdle = () => !running && !compacting;
		await pi.load("/deckhand/pi/extensions/antigravity", (api: any) => api.on("agent_settled", () => void queueMicrotask(() => (compacting = true))));
		await pi.fire("agent_start", { type: "agent_start" });
		await dh.waitFor("working", (m) => m.type === "pi.status" && m.agent === "working");
		const from = dh.got.length;
		running = false;
		await pi.fire("agent_settled", { type: "agent_settled", aborted: false });
		await sleep(60);
		assert.ok(!dh.got.slice(from).some((m) => m.type === "pi.status" && m.agent === "idle"), "never idle before compaction finishes");
		compacting = false;
		await pi.fire("session_compact", { type: "session_compact", reason: "manual" });
		await dh.waitFor("idle after compact", (m) => m.type === "pi.status" && m.agent === "idle");
		checkBridgeWireInvariants(dh);
		w.hit("compact_defer");
	});

	// 3. pi.name: missing setSessionName, trimmed valid name, invalid inputs, busy refusal.
	await withScope(async (s) => {
		const dh = await fakeDeckhand(s);
		clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
		const { pi: pi1 } = await startRuntime(s, [], { sessionId: "s1" });
		await dh.waitFor("pi.status s1", (m) => m.type === "pi.status");
		dh.send({ id: "d1", type: "pi.name", name: "x" });
		const old = await dh.waitFor("d1", (m) => m.type === "result" && m.id === "d1");
		assert.equal(old.result.ok, false);
		assert.match(old.result.error, /\/name/);
		w.hit("pi_name_missing");
		await pi1.fire("session_shutdown");

		const names: string[] = [];
		const { pi: pi2 } = await startRuntime(s, [], { sessionId: "s2", wrapApi: (api) => ({ ...api, setSessionName: (n: string) => void names.push(n) }) });
		await dh.waitFor("pi.session s2", (m) => m.type === "pi.session" && m.pi_session_id === "s2");
		dh.send({ id: "d2", type: "pi.name", name: "  Fix the build  " });
		assert.deepEqual((await dh.waitFor("d2", (m) => m.type === "result" && m.id === "d2")).result, { ok: true });
		assert.deepEqual(names, ["Fix the build"]);
		w.hit("pi_name_ok");

		for (const [id, name] of [["d3", ""], ["d4", "a\nb"], ["d5", 7], ["d6", "n".repeat(201)]] as const) {
			dh.send({ id, type: "pi.name", name });
			assert.equal((await dh.waitFor(id, (m) => m.type === "result" && m.id === id)).result.ok, false, id);
		}
		pi2.ctx.isIdle = () => false;
		dh.send({ id: "d7", type: "pi.name", name: "later" });
		const busy = await dh.waitFor("d7", (m) => m.type === "result" && m.id === "d7");
		assert.equal(busy.result.ok, false);
		assert.match(busy.result.error, /busy|idle/);
		assert.deepEqual(names, ["Fix the build"], "no refused name applied");
		checkBridgeWireInvariants(dh);
		w.hit("pi_name_refused");
	});

	// 4. desk_show over tab connection strips explicit session (#210).
	await withScope(async (s) => {
		const dh = await fakeDeckhand(s);
		clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
		const { pi } = await startRuntime(s, [await fromFile(path.join(import.meta.dirname, "../extensions/browser/index.ts"))]);
		await dh.waitFor("pi.status", (m) => m.type === "pi.status");
		const show = pi.tools().find((t: any) => t.name === "desk_show");
		assert.ok(show);
		const shows = () => dh.got.filter((m) => m.type === "command" && m.command?.type === "show_file").map((m) => m.command);
		await show.tool.execute("s1", { path: "docs/plan.md", anchor: "setup" }, undefined, undefined, pi.ctx);
		assert.deepEqual(shows(), [{ type: "show_file", path: "docs/plan.md", anchor: "setup" }]);
		await show.tool.execute("s2", { path: "notes.txt", line: 3, session: 9 }, undefined, undefined, pi.ctx);
		assert.deepEqual(shows().at(-1), { type: "show_file", path: "notes.txt", line: 3 });
		checkBridgeWireInvariants(dh);
		w.hit("desk_show");
	});

	w.assertAllHit("bridge status/name/show");
});

test("bridge: startup deferral, early pi.prompt queueing, reconnect, and lifecycle edge matrix", async () => {
	const w = witnesses([
		"startup_order",
		"post_startup_prompt",
		"live_reconnect",
		"drop_before_discover",
		"shutdown_before_discover",
		"reload_overlap",
		"multi_drain",
		"agent_start_fallback",
		"shutdown_cancels_timer",
		"slow_hello_after_discover",
	]);

	// 1. Full startup deferral order + early prompt/wait_idle queueing + post-startup prompt + live reconnect.
	await withScope(async (s) => {
		const events: string[] = [];
		const dh = await fakeDeckhand(s, {
			onMessage: (m) => {
				if (m.type === "pi.session" || m.type === "pi.status") events.push(`deckhand:${m.type}`);
				if (m.type === "result" && m.id === "p1" && m.result?.ok) events.push("deckhand:p1_ok");
			},
		});
		clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
		const pi = makePi(s, "s1");
		pi.events.on("subagents:rpc:v1:request", (req: any) => pi.events.emit(`subagents:rpc:v1:reply:${req.requestId}`, { success: false }));
		let statusReads = 0;
		pi.ctx.isIdle = () => {
			if (++statusReads === 1) events.push("bridge:status_read");
			return true;
		};
		const sentPrompts: { content: unknown; options: unknown }[] = [];
		let discoveredCommands: { name: string }[] = [];
		await loadBridge(pi, {
			wrapApi: (api) => ({
				...api,
				getCommands: () => discoveredCommands,
				sendUserMessage: (content: unknown, options: unknown) => {
					sentPrompts.push({ content, options });
					events.push("pi:sendUserMessage");
				},
			}),
		});
		await pi.load("/user/slow-start", (api: any) => {
			api.on("session_start", async () => {
				await dh.waitFor("pi.session", (m) => m.type === "pi.session");
				assert.equal(dh.got.some((m) => m.type === "pi.status"), false, "no pi.status before resources_discover");
				dh.send({ id: "w1", type: "pi.wait_idle", timeout_ms: 4000 });
				dh.send({ id: "p1", type: "pi.prompt", expand: true, text: "/delegate hi" });
				await dh.fence("f-start");
				assert.equal(dh.got.some((m) => m.type === "result" && (m.id === "p1" || m.id === "w1")), false, "early prompt & wait_idle held");
				assert.equal(sentPrompts.length, 0);
				events.push("slow_start:done");
			});
		});
		await pi.load("/deckhand/pi/extensions/agents", (api: any) => {
			api.on("resources_discover", () => {
				events.push("agents:resources_discover");
				assert.equal(events.includes("bridge:status_read"), false, "no status read before later resources_discover");
				return { skillPaths: ["/deckhand/skills"], promptPaths: ["/deckhand/prompts"] };
			});
		});

		assert.deepEqual(await pi.start("startup"), { exitCode: 0, errors: [] });
		discoveredCommands = [{ name: "delegate" }];
		events.push("pi:extend_resources_done");
		assert.equal(events.includes("bridge:status_read"), false, "waits a macrotask after resources_discover");
		assert.equal(sentPrompts.length, 0);
		assert.equal(dh.got.some((m) => m.type === "pi.status"), false);

		await dh.waitFor("initial idle", (m) => m.type === "pi.status" && m.agent === "idle");
		assert.deepEqual((await dh.waitFor("p1", (m) => m.type === "result" && m.id === "p1")).result, { ok: true });
		assert.deepEqual(sentPrompts, [{ content: "/delegate hi", options: { expandPromptTemplates: true, deliverAs: "followUp" } }]);
		assert.deepEqual((await dh.waitFor("w1", (m) => m.type === "result" && m.id === "w1")).result, { ok: true });
		assertOrdered(events, "deckhand:pi.session", "slow_start:done", "agents:resources_discover", "pi:extend_resources_done", "bridge:status_read", "pi:sendUserMessage", "deckhand:p1_ok");
		w.hit("startup_order");

		dh.send({ id: "p2", type: "pi.prompt", text: "hi" });
		assert.deepEqual((await dh.waitFor("p2", (m) => m.type === "result" && m.id === "p2")).result, { ok: true });
		assert.equal(sentPrompts.length, 2);
		w.hit("post_startup_prompt");

		const statusBefore = dh.got.filter((m) => m.type === "pi.status").length;
		dh.dropConns();
		await dh.waitFor("reconnect pi.status", () => dh.got.filter((m) => m.type === "pi.status").length > statusBefore);
		assert.deepEqual(dh.hellos, ["t", "r1"]);
		checkBridgeWireInvariants(dh);
		w.hit("live_reconnect");
	});

	// 2. Socket close before resources_discover drops queued prompt; session_shutdown fails it with error.
	await withScope(async (s) => {
		const dh = await fakeDeckhand(s);
		clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
		const pi = makePi(s, "s-drop");
		const sentPrompts: unknown[] = [];
		await loadBridge(pi, { wrapApi: (api) => ({ ...api, sendUserMessage: (c: unknown) => sentPrompts.push(c) }) });
		await pi.fire("session_start", { type: "session_start", reason: "startup" });
		await dh.waitFor("pi.session s-drop", (m) => m.type === "pi.session" && m.pi_session_id === "s-drop");
		dh.send({ id: "p-drop", type: "pi.prompt", text: "orphaned prompt" });
		await dh.fence("f-drop");
		assert.equal(sentPrompts.length, 0);
		const closedBefore = dh.closedCount();
		dh.dropConns();
		await dh.waitClosed(closedBefore + 1);
		await pi.fire("resources_discover", { type: "resources_discover", cwd: pi.ctx.cwd, reason: "startup" });
		await sleep(15);
		assert.equal(sentPrompts.length, 0, "prompt from closed socket never delivered");
		w.hit("drop_before_discover");
	});
	await withScope(async (s) => {
		const dh = await fakeDeckhand(s);
		clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
		const pi = makePi(s, "s-shut");
		const sentPrompts: unknown[] = [];
		await loadBridge(pi, { wrapApi: (api) => ({ ...api, sendUserMessage: (c: unknown) => sentPrompts.push(c) }) });
		await pi.fire("session_start", { type: "session_start", reason: "startup" });
		await dh.waitFor("pi.session s-shut", (m) => m.type === "pi.session" && m.pi_session_id === "s-shut");
		dh.send({ id: "p-shut", type: "pi.prompt", text: "interrupted prompt" });
		await dh.fence("p-fence");
		await pi.fire("session_shutdown");
		const res = await dh.waitFor("p-shut result", (m) => m.type === "result" && m.id === "p-shut");
		assert.deepEqual(res.result, { ok: false, error: "session shut down" });
		assert.equal(sentPrompts.length, 0);
		checkBridgeWireInvariants(dh);
		w.hit("shutdown_before_discover");
	});

	// 3. Reload overlap delivers early prompt to new runtime after its resources_discover.
	await withScope(async (s) => {
		const dh = await fakeDeckhand(s);
		clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
		const oldSent: unknown[] = [];
		const { pi: oldPi } = await startRuntime(s, [], { sessionId: "s-old", wrapApi: (api) => ({ ...api, sendUserMessage: (c: unknown) => oldSent.push(c) }) });
		await dh.waitFor("old pi.status", (m) => m.type === "pi.status");

		const newSent: { content: unknown; options: unknown }[] = [];
		let newCommands: { name: string }[] = [];
		const newPi = makePi(s, "s-new");
		await loadBridge(newPi, {
			wrapApi: (api) => ({ ...api, getCommands: () => newCommands, sendUserMessage: (content: unknown, options: unknown) => newSent.push({ content, options }) }),
		});
		await newPi.load("/user/slow-reload", (api: any) => {
			api.on("session_start", async () => {
				await dh.waitFor("new pi.session", (m) => m.type === "pi.session" && m.pi_session_id === "s-new");
				dh.sendLast({ id: "p-reload", type: "pi.prompt", expand: true, text: "/delegate after-reload" });
				await dh.fence("f-reload", true);
				assert.equal(oldSent.length, 0);
				assert.equal(newSent.length, 0);
				assert.equal(dh.got.some((m) => m.type === "result" && m.id === "p-reload"), false);
			});
		});
		await newPi.load("/deckhand/pi/extensions/agents", (api: any) => {
			api.on("resources_discover", () => ({ skillPaths: ["/deckhand/skills"], promptPaths: ["/deckhand/prompts"] }));
		});
		assert.deepEqual(await newPi.start("reload"), { exitCode: 0, errors: [] });
		newCommands = [{ name: "delegate" }];
		await oldPi.fire("session_shutdown");
		assert.deepEqual((await dh.waitFor("p-reload", (m) => m.type === "result" && m.id === "p-reload")).result, { ok: true });
		assert.deepEqual(newSent, [{ content: "/delegate after-reload", options: { expandPromptTemplates: true, deliverAs: "followUp" } }]);
		assert.equal(oldSent.length, 0);
		assert.deepEqual(dh.hellos, ["t", "r1"]);
		checkBridgeWireInvariants(dh);
		w.hit("reload_overlap");
	});

	// 4. Multi-prompt drain: leading invalid prompt does not mark run started; #1 undefined options, #2 followUp.
	await withScope(async (s) => {
		const dh = await fakeDeckhand(s);
		clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
		const pi = makePi(s, "s-multi");
		const sentPrompts: { content: unknown; options: unknown }[] = [];
		await loadBridge(pi, { wrapApi: (api) => ({ ...api, sendUserMessage: (content: unknown, options: unknown) => sentPrompts.push({ content, options }) }) });
		await pi.fire("session_start", { type: "session_start", reason: "startup" });
		await dh.waitFor("s-multi", (m) => m.type === "pi.session" && m.pi_session_id === "s-multi");
		dh.send({ id: "p-bad", type: "pi.prompt", text: "   " });
		dh.send({ id: "p-one", type: "pi.prompt", text: "first plain prompt" });
		dh.send({ id: "p-two", type: "pi.prompt", text: "second plain prompt" });
		await dh.fence("f-multi");
		assert.equal(sentPrompts.length, 0);
		await pi.fire("resources_discover", { type: "resources_discover", cwd: pi.ctx.cwd, reason: "startup" });
		assert.equal((await dh.waitFor("p-bad", (m) => m.type === "result" && m.id === "p-bad")).result.ok, false);
		assert.deepEqual((await dh.waitFor("p-one", (m) => m.type === "result" && m.id === "p-one")).result, { ok: true });
		assert.deepEqual((await dh.waitFor("p-two", (m) => m.type === "result" && m.id === "p-two")).result, { ok: true });
		assert.deepEqual(sentPrompts, [
			{ content: "first plain prompt", options: undefined },
			{ content: "second plain prompt", options: { deliverAs: "followUp" } },
		]);
		checkBridgeWireInvariants(dh);
		w.hit("multi_drain");
	});

	// 5. agent_start fallback without resources_discover; shutdown cancels pending startup timer; slow hello after discover.
	await withScope(async (s) => {
		const dh = await fakeDeckhand(s);
		clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
		const pi1 = makePi(s, "s-fallback");
		await loadBridge(pi1);
		await pi1.fire("session_start", { type: "session_start", reason: "startup" });
		await dh.waitFor("s-fallback", (m) => m.type === "pi.session" && m.pi_session_id === "s-fallback");
		await flushMacrotasks(3);
		assert.equal(dh.got.some((m) => m.type === "pi.status"), false);
		pi1.ctx.isIdle = () => false;
		await pi1.fire("agent_start", {});
		assert.equal((await dh.waitFor("working", (m) => m.type === "pi.status" && m.agent === "working")).agent, "working");
		await pi1.fire("session_shutdown");
		w.hit("agent_start_fallback");

		const statusBeforeShutdown = dh.got.filter((m) => m.type === "pi.status").length;
		const pi2 = makePi(s, "s-shutdown");
		await loadBridge(pi2);
		await pi2.fire("session_start", { type: "session_start", reason: "startup" });
		await dh.waitFor("s-shutdown", (m) => m.type === "pi.session" && m.pi_session_id === "s-shutdown");
		await pi2.fire("resources_discover", { type: "resources_discover", cwd: pi2.ctx.cwd, reason: "startup" });
		await pi2.fire("session_shutdown");
		await sleep(15);
		assert.equal(dh.got.filter((m) => m.type === "pi.status").length, statusBeforeShutdown, "shutdown cancels startup timer");
		w.hit("shutdown_cancels_timer");
	});
	await withScope(async (s) => {
		const slowDh = await fakeDeckhand(s, { delay: 50 });
		clearBridgeEnv(s, { DECKHAND_SOCKET: slowDh.sock, DECKHAND_TOKEN: "t" });
		await startRuntime(s, [], { bridgeOpts: { modeWaitMs: 15 } });
		assert.equal(slowDh.got.some((m) => m.type === "pi.status"), false);
		assert.equal((await slowDh.waitFor("idle after slow hello", (m) => m.type === "pi.status" && m.agent === "idle")).agent, "idle");
		checkBridgeWireInvariants(slowDh);
		w.hit("slow_hello_after_discover");
	});

	w.assertAllHit("bridge startup/queueing");
});

test("reload: pi 1.8 invalidation never throws across bridge reload, in-flight COMMAND_EVENT, desk CONTROL_EVENT, browser/memory abort, and shell panel.action timeout", async () => {
	const w = witnesses(["bridge_reload", "bridge_inflight_no_listener", "bridge_inflight_immediate_fail", "desk_inflight", "browser_memory_abort", "shell_timeout"]);

	// 1. Bridge pi.reload + manual /reload after invalidate().
	await withScope(async (s) => {
		const dh = await fakeDeckhand(s);
		clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
		const pi1 = makePi(s, "s1");
		let pi2: ReturnType<typeof piRules> | undefined;
		let reloadPromise: Promise<unknown> | undefined;
		pi1.setSendUserMessage((content: any) => {
			if (content !== `/${RELOAD_COMMAND}`) return;
			const cmd = pi1.commands().find((c: any) => c.name === RELOAD_COMMAND);
			assert.ok(cmd);
			reloadPromise = cmd.handler("", {
				...pi1.ctx,
				reload: async () => {
					await pi1.fire("session_shutdown", { type: "session_shutdown", reason: "reload" });
					pi1.invalidate();
					pi2 = makePi(s, "s2");
					await loadBridge(pi2);
					assert.deepEqual(await pi2.start("reload"), { exitCode: 0, errors: [] });
					await dh.waitFor("s2 session", (m) => m.type === "pi.session" && m.pi_session_id === "s2");
					return pi2;
				},
			});
		});
		await loadBridge(pi1);
		assert.deepEqual(await pi1.start(), { exitCode: 0, errors: [] });
		await dh.waitFor("pi.status s1", (m) => m.type === "pi.status");

		const closed1 = dh.closedCount();
		dh.send({ id: "rel-1", type: "pi.reload" });
		assert.deepEqual((await dh.waitFor("rel-1", (m) => m.type === "result" && m.id === "rel-1")).result, { ok: true });
		await reloadPromise;
		await dh.waitClosed(closed1 + 1);
		await sleep(15);

		const closed2 = dh.closedCount();
		await pi2!.fire("session_shutdown", { type: "session_shutdown", reason: "reload" });
		pi2!.invalidate();
		await dh.waitClosed(closed2 + 1);
		await sleep(15);
		checkBridgeWireInvariants(dh);
		w.hit("bridge_reload");
	});

	// 2. Bridge in-flight COMMAND_EVENT: without listener and with listener verifying immediate failure + no duplicate reply on socket close.
	for (const withListener of [false, true]) {
		await withScope(async (s) => {
			const dh = await fakeDeckhand(s, { holdCommands: true });
			clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" });
			const { pi } = await startRuntime(s, []);
			await dh.waitFor("pi.status", (m) => m.type === "pi.status");
			const replies: any[] = [];
			const reqId = withListener ? "req-shutdown" : "req-inflight";
			if (withListener) pi.events.on(`${COMMAND_EVENT}:reply:${reqId}`, (r: any) => replies.push(r));
			pi.events.emit(COMMAND_EVENT, { requestId: reqId, command: { type: "show_file", path: "README.md" }, timeoutMs: 5000 });
			await dh.waitFor("show_file", (m) => m.type === "command" && m.command?.type === "show_file");

			const closedBefore = dh.closedCount();
			const t0 = Date.now();
			await pi.fire("session_shutdown", { type: "session_shutdown", reason: "reload" });
			const elapsed = Date.now() - t0;
			if (withListener) {
				assert.equal(replies.length, 1);
				assert.match(String(replies[0]?.error ?? ""), /session shut down/);
				assert.ok(elapsed < 1000, `immediate settlement took ${elapsed}ms`);
			}
			pi.invalidate();
			await dh.waitClosed(closedBefore + 1);
			await sleep(15);
			if (withListener) assert.equal(replies.length, 1, "socket close emits no second reply");
			w.hit(withListener ? "bridge_inflight_immediate_fail" : "bridge_inflight_no_listener");
		});
	}

	// 3. Desk (Home/Atlas) in-flight CONTROL_EVENT across shutdown + invalidate().
	await withScope(async (s) => {
		const dh = await fakeDeckhand(s, { holdCommands: true });
		clearBridgeEnv(s, { DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t", DECKHAND_CONTROL_TOKEN: "c" });
		const { pi } = await startRuntime(s, [await fromFile(path.join(import.meta.dirname, "../extensions/desk/index.ts"))], { sessionId: "atlas-1" });
		await dh.waitFor("subscribe", (m) => m.type === "subscribe");
		pi.events.emit(CONTROL_EVENT, { requestId: "ctl-inflight", command: { type: "show_file", path: "README.md" }, timeoutMs: 5000 });
		await dh.waitFor("control show_file", (m) => m.type === "command" && m.command?.type === "show_file");
		const closedBefore = dh.closedCount();
		await pi.fire("session_shutdown", { type: "session_shutdown", reason: "reload" });
		pi.invalidate();
		await dh.waitClosed(closedBefore + 2);
		await waitUntil(() => dh.conns.size === 0, { label: "all sockets closed" });
		await sleep(15);
		w.hit("desk_inflight");
	});

	// 4. Browser & memory tool abort after shutdown + invalidate().
	await withScope(async (s) => {
		const dir = s.tempDir("dh-silent-");
		clearBridgeEnv(s, { DECKHAND_SOCKET: path.join(dir, "silent.sock"), DECKHAND_TOKEN: "t" });
		const pi = makePi(s, "s-abort");
		const sent: string[] = [];
		pi.events.on(COMMAND_EVENT, (req: any) => sent.push(String(req?.command?.type ?? "")));
		for (const [p, f] of [
			await fromFile(path.join(import.meta.dirname, "../extensions/browser/index.ts")),
			await fromFile(path.join(import.meta.dirname, "../extensions/memory/index.ts")),
		]) {
			await pi.load(p, f);
		}
		assert.deepEqual(await pi.start(), { exitCode: 0, errors: [] });
		sent.length = 0;

		const show = pi.tools().find((t: any) => t.name === "desk_show");
		const memSearch = pi.tools().find((t: any) => t.name === "memory_search");
		assert.ok(show && memSearch);
		const ac1 = new AbortController();
		const ac2 = new AbortController();
		const p1 = show.tool.execute("b1", { path: "README.md" }, ac1.signal, undefined, pi.ctx).catch((e: Error) => e);
		const p2 = memSearch.tool.execute("m1", { query: "test" }, ac2.signal, undefined, pi.ctx).catch((e: Error) => e);
		assert.deepEqual(sent, ["show_file", "memory_search"]);

		await pi.fire("session_shutdown", { type: "session_shutdown", reason: "reload" });
		pi.invalidate();
		assert.doesNotThrow(() => ac1.abort());
		assert.doesNotThrow(() => ac2.abort());
		const [e1, e2] = await Promise.all([p1, p2]);
		assert.match(String((e1 as Error)?.message ?? e1), /cancelled/);
		assert.match(String((e2 as Error)?.message ?? e2), /cancelled/);
		w.hit("browser_memory_abort");
	});

	// 5. Shell panel.action timeout firing after shutdown + invalidate().
	await withScope(async (s) => {
		const ft = fakeTimers();
		const pi = makePi(s, "s-shell-to");
		await pi.load("/deckhand/pi/extensions/shell", async (api: any) => {
			(await import(`../extensions/shell/index.ts?${Math.random()}`)).default(api, { fastExitMs: 0, setTimer: ft.setTimer, clearTimer: ft.clearTimer });
		});
		assert.deepEqual(await pi.start(), { exitCode: 0, errors: [] });
		const bashBg = pi.tools().find((t: any) => t.name === "bash_bg");
		assert.ok(bashBg);
		await bashBg.tool.execute("bg1", { command: "echo hi" }, undefined, undefined, pi.ctx);

		const replies: any[] = [];
		pi.events.emit(PANEL_ACTION_EVENT, { panel: "shells", row: "sh1", action: "default", handled: false, reply: (res: any) => replies.push(res) });
		const timerEntry = ft.entries.at(-1);
		assert.ok(timerEntry, "panel.action scheduled a timeout timer");

		await pi.fire("session_shutdown", { type: "session_shutdown", reason: "reload" });
		pi.invalidate();
		assert.doesNotThrow(() => timerEntry.fn());
		assert.equal(replies.length, 1);
		assert.equal(replies[0].ok, false);
		w.hit("shell_timeout");
	});

	w.assertAllHit("reload invalidation");
});
