// `kit:desk:mode` reaches a sidebar however late it gets ready. pi runs session_start handlers in
// load order, each awaited (test/pi-rules.ts); the bridge loads first (`-e`) and a terminal sidebar
// (pi-kit's) loads with the user's packages, and only listens once its own session_start has run.
// An extension in between that awaits I/O in its session_start (pi-computer-use does) let the
// bridge's handshake land first, and the sidebar missed the mode and drew its column next to
// Deckhand's panels. These load the bridge and a stand-in sidebar into the model of pi, against a
// fake Deckhand on a unix socket.
// node --test test/mode.test.ts (Node 22.18+ strips the types; never runs pi).
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { registerHooks } from "node:module";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { afterEach, test } from "node:test";
import * as protocol from "../lib/protocol.ts";
import { COMMAND_EVENT, CONTROL_EVENT, MODE_EVENT, PANEL_ACTION_EVENT, PANELS_EVENT, RELOAD_COMMAND, SHELL_ROWS_EVENT } from "../lib/protocol.ts";
import { piRules } from "./pi-rules.ts";

const TMP_ROOT = mkdtempSync(path.join(os.tmpdir(), "deckhand-test-"));
process.on("exit", () => rmSync(TMP_ROOT, { recursive: true, force: true }));

// pi-kit's sidebar (PI_KIT_DIR) imports pi-tui; nothing here draws, so names are enough
const stubs: Record<string, string> = {
	typebox: "export const Type = new Proxy({}, { get: () => (...a) => ({}) });", // the shells' tool schemas
	"@earendil-works/pi-tui":
		"export const truncateToWidth = (s) => s; export const visibleWidth = (s) => String(s).length; export const isViewportTUI = () => false;" +
		"export class HStack { constructor(c) { this.c = c; } } export class ScrollView { constructor(c) { this.c = c; } render() { return []; } invalidate() {} }",
};
registerHooks({ resolve: (spec, ctx, next) => (spec in stubs ? { url: `data:text/javascript,${encodeURIComponent(stubs[spec])}`, shortCircuit: true } : next(spec, ctx)) });

const KIT = process.env.PI_KIT_DIR ? path.join(process.env.PI_KIT_DIR, "extensions") : "";
const noKit = !KIT || !existsSync(path.join(KIT, "sidebar/index.ts")) ? "PI_KIT_DIR (a pi-kit checkout) not set" : false;
const MODE_QUERY = "kit:desk:mode?";
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Runs `f` with only these DECKHAND_* variables set and Deckhand's in-memory copies cleared, then puts everything back. */
async function withEnv<T>(env: Record<string, string>, f: () => T | Promise<T>): Promise<T> {
	const ENV = ["DECKHAND_SOCKET", "DECKHAND_TOKEN", "DECKHAND_CONTROL_TOKEN", "DECKHAND_SHOTS_DIR", "PI_DESK_SOCKET", "PI_DESK_TOKEN"];
	const saved = Object.fromEntries(ENV.map((k) => [k, process.env[k]]));
	const g = globalThis as any;
	const syms = [Symbol.for("deckhand.bridge.token"), Symbol.for("deckhand.env.DECKHAND_SOCKET"), Symbol.for("deckhand.env.DECKHAND_SHOTS_DIR"), Symbol.for("deckhand.token.DECKHAND_CONTROL_TOKEN")];
	const savedSyms = syms.map((s) => g[s]);
	for (const k of ENV) delete process.env[k];
	for (const s of syms) g[s] = undefined;
	Object.assign(process.env, env);
	try {
		return await f();
	} finally {
		for (const k of ENV) saved[k] === undefined ? delete process.env[k] : (process.env[k] = saved[k]);
		syms.forEach((s, i) => (g[s] = savedSyms[i]));
	}
}

/** A fake Deckhand: answers a pi tab's hello after `delay` ms (never, if `silent`) with the panels capability, and every other request ok. */
async function fakeDeckhand(opts: { delay?: number; silent?: boolean; holdCommands?: boolean } = {}) {
	const dir = mkdtempSync(path.join(TMP_ROOT, "m-"));
	const sock = path.join(dir, "s");
	const hellos: string[] = [];
	const got: any[] = []; // every other message, in order
	const waiters = new Set<() => void>(); // waitFor's, checked on each message
	const conns = new Set<net.Socket>();
	const server = net.createServer((c) => {
		conns.add(c);
		c.on("close", () => conns.delete(c));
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
					if (!opts.silent) setTimeout(() => reply({ result: { ok: true, data: { tab_id: 4, reconnect_token: `r${hellos.length}`, capabilities: ["pi_tab", "panels", "state", "events"] } } }), opts.delay ?? 0);
				} else {
					got.push(m);
					for (const w of [...waiters]) w();
					if (m.type !== "result" && !(opts.holdCommands && m.type === "command")) reply({ result: { ok: true } }); // the bridge's answers to our requests (send) are not answered
				}
			}
		});
	});
	await new Promise<void>((r) => server.listen(sock, r));
	const close = () => {
		for (const c of conns) c.destroy();
		server.close();
	};
	/** The first message so far or to come that `match` accepts; fails after `ms` saying `what`. */
	const waitFor = (what: string, match: (m: any) => boolean, ms = 4000) =>
		new Promise<any>((resolve, reject) => {
			const check = () => {
				const m = got.find(match);
				if (!m) return;
				done();
				resolve(m);
			};
			const timer = setTimeout(() => (done(), reject(new Error(`no ${what} within ${ms} ms (got ${JSON.stringify(got.map((m) => [m.type, m.panel, m.rows?.map((r: any) => r.text) ?? m.blockers]))})`))), ms);
			const done = () => (clearTimeout(timer), waiters.delete(check));
			waiters.add(check);
			check();
		});
	/** A request from Deckhand to the bridge (as socket_bridge_send's), on every open connection. */
	const send = (o: any) => {
		for (const c of conns) if (!c.destroyed) c.write(JSON.stringify({ v: 1, ...o }) + "\n");
	};
	return { sock, hellos, got, waitFor, close, send };
}

/**
 * A terminal sidebar that gets ready the way pi-kit's does (extensions/sidebar/index.ts): it listens
 * for MODE_EVENT from load, ignores it until its own session_start has set its ui, and at
 * session_start draws its column unless the mode said panels. `order` records whether it heard a
 * mode before it was ready. (Whether pi-tui draws a frame between its session_start and the
 * bridge's repeat depends on later extensions, so nothing here asserts on frames.)
 */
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

/** An extension whose session_start awaits I/O (pi-computer-use's setup does): the event loop runs meanwhile. */
const slowStart = (ms: number) => (pi: any) => pi.on("session_start", () => sleep(ms));

const live: ReturnType<typeof piRules>[] = []; // shut down after each test, also when it failed
afterEach(async () => {
	for (const pi of live.splice(0)) await pi.fire("session_shutdown");
});

/** One pi runtime: the bridge (-e, first), then `others` (the user's packages), then session_start and resources_discover. */
async function runtime(others: [string, (pi: any) => unknown][], reason = "startup", bridgeOpts?: { modeWaitMs?: number; panelEveryMs?: number }) {
	const pi = piRules();
	live.push(pi);
	Object.assign(pi.ctx.sessionManager, { getSessionId: () => "s1", getSessionFile: () => "" });
	const bridge = (await import(`../extensions/bridge/index.ts?${Math.random()}`)).default;
	await pi.load("/deckhand/pi/extensions/bridge", bridgeOpts ? (api: any) => bridge(api, bridgeOpts) : bridge);
	for (const [p, f] of others) await pi.load(p, f);
	const t0 = Date.now();
	const r = await pi.start(reason);
	assert.deepEqual(r, { exitCode: 0, errors: [] });
	return { pi, startMs: Date.now() - t0 };
}

test("mode: MODE_QUERY is the query event a late producer asks with", () => {
	assert.equal((protocol as Record<string, unknown>).MODE_QUERY, MODE_QUERY);
});

test("mode: a sidebar loaded after an extension that awaits I/O in session_start still hears that Deckhand draws panels (hidden once every session_start has run)", async () => {
	const dh = await fakeDeckhand();
	try {
		await withEnv({ DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" }, async () => {
			const side = standInSidebar();
			await runtime([["/user/computer-use", slowStart(150)], ["/user/pi-kit/sidebar", side.factory]]);
			assert.equal(side.s.column, false, "the column is hidden: Deckhand draws the panels");
		});
	} finally {
		dh.close();
	}
});

test("mode: with nothing slow in between and a Deckhand that answers a little later, the sidebar is hidden once every session_start has run", async () => {
	const dh = await fakeDeckhand({ delay: 40 }); // Deckhand answers on its next frame or so
	try {
		await withEnv({ DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" }, async () => {
			const side = standInSidebar();
			await runtime([["/user/pi-kit/sidebar", side.factory]]);
			assert.equal(side.s.column, false);
		});
	} finally {
		dh.close();
	}
});

test("mode: after a reload or session switch (a new runtime, the reconnect token), the new sidebar hears the mode too", async () => {
	const dh = await fakeDeckhand();
	try {
		await withEnv({ DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" }, async () => {
			const first = await runtime([["/user/computer-use", slowStart(80)], ["/user/pi-kit/sidebar", standInSidebar().factory]]);
			await first.pi.fire("session_shutdown");
			for (const reason of ["reload", "new"]) {
				const side = standInSidebar();
				const next = await runtime([["/user/computer-use", slowStart(80)], ["/user/pi-kit/sidebar", side.factory]], reason);
				assert.equal(side.s.column, false, reason);
				await next.pi.fire("session_shutdown");
			}
			assert.equal(dh.hellos[0], "t");
			assert.deepEqual(dh.hellos.slice(1), ["r1", "r2"], "each later runtime said hello with the reconnect token");
		});
	} finally {
		dh.close();
	}
});

test("mode: a producer that gets ready later asks with MODE_QUERY and hears the current mode", async () => {
	const dh = await fakeDeckhand();
	try {
		await withEnv({ DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" }, async () => {
			const { pi } = await runtime([]);
			const heard: unknown[] = [];
			pi.events.on(MODE_EVENT, (on: unknown) => heard.push(on));
			pi.events.emit(MODE_QUERY, undefined);
			assert.deepEqual(heard, [true]);
			await pi.fire("session_shutdown");
			pi.events.emit(MODE_QUERY, undefined);
			assert.deepEqual(heard, [true], "a closed bridge answers nothing");
		});
	} finally {
		dh.close();
	}
});

test("mode: a listener that asks again from inside its MODE_EVENT handler gets one answer per outer query, not a recursion", async () => {
	const dh = await fakeDeckhand();
	try {
		await withEnv({ DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" }, async () => {
			const { pi } = await runtime([]);
			let heard = 0;
			pi.events.on(MODE_EVENT, () => {
				heard++;
				if (heard < 10_000) pi.events.emit(MODE_QUERY, undefined); // a naive producer: asks whenever it hears
			});
			pi.events.emit(MODE_QUERY, undefined);
			assert.equal(heard, 1, "the nested query is not answered");
			pi.events.emit(MODE_QUERY, undefined);
			assert.equal(heard, 2, "a later query is answered again");
		});
	} finally {
		dh.close();
	}
});

test("mode: a Deckhand that never answers the hello holds pi's start back only up to the bridge's cap; with no Deckhand at all, the mode is false before later extensions start", async () => {
	const { MODE_WAIT_MS } = await import("../extensions/bridge/index.ts");
	assert.equal(MODE_WAIT_MS, 1000);
	const dh = await fakeDeckhand({ silent: true });
	try {
		await withEnv({ DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" }, async () => {
			const side = standInSidebar();
			const { startMs } = await runtime([["/user/pi-kit/sidebar", side.factory]], "startup", { modeWaitMs: 120 });
			assert.ok(startMs >= 80 && startMs < 1500, `start took ${startMs} ms (the cap is 120 ms here / 1 s default, well under the 5 s hello timeout)`);
			assert.equal(side.s.column, true, "no answer yet: the sidebar draws (the bridge's later handshake or close says otherwise)");
		});
	} finally {
		dh.close();
	}
	await withEnv({ DECKHAND_SOCKET: path.join(TMP_ROOT, "none.sock"), DECKHAND_TOKEN: "t" }, async () => {
		const side = standInSidebar();
		await runtime([["/user/pi-kit/sidebar", side.factory]]);
		assert.deepEqual(side.s.order.slice(0, 2), ["mode:false", "ready"], "the failed connection said false before the sidebar started (no wait for the cap)");
		assert.equal(side.s.column, true, "no Deckhand: the sidebar draws as usual");
	});
});

test("mode: outside Deckhand the bridge says nothing", async () => {
	await withEnv({}, async () => {
		const side = standInSidebar();
		const { pi } = await runtime([["/user/pi-kit/sidebar", side.factory]]);
		assert.deepEqual(pi.emitted.filter(([e]) => e === MODE_EVENT), []);
		pi.events.emit(MODE_QUERY, undefined);
		assert.deepEqual(pi.emitted.filter(([e]) => e === MODE_EVENT), [], "nothing to answer");
		assert.deepEqual(side.s.order, ["ready"]);
		assert.equal(side.s.column, true);
	});
});

test("mode (PI_KIT_DIR): pi-kit's own sidebar, after a slow session_start, hands its sections to Deckhand as panels instead of drawing", { skip: noKit }, async () => {
	const dh = await fakeDeckhand();
	try {
		await withEnv({ DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" }, async () => {
			const file = path.join(KIT, "sidebar/index.ts");
			const sidebar = (await import(file)).default;
			const { pi } = await runtime([["/user/computer-use", slowStart(150)], [file, sidebar]]);
			const panels = pi.emitted.filter(([e]) => e === PANELS_EVENT);
			assert.ok(panels.length > 0, "pi-kit's sidebar is in desk mode: it publishes kit:desk:panels");
			assert.deepEqual(panels.at(-1)![1].map((p: any) => p.panel), ["subagents", "shells", "todos"]);
		});
	} finally {
		dh.close();
	}
});

/**
 * A shell started in a Deckhand pi tab reaches Deckhand as a Shells panel row and a pi.status
 * blocker. The bridge loads first and says the mode during its own session_start, before a shell
 * extension after it has run its session_start (and before ours has decided to step back).
 */
const OUR_SHELL = path.join(import.meta.dirname, "../extensions/shell/index.ts");
const fromFile = async (file: string, opts?: Record<string, unknown>): Promise<[string, (pi: any) => unknown]> => {
	const mod = (await import(`${file}?${Math.random()}`)).default;
	return [file, opts ? (pi: any) => mod(pi, opts) : mod];
};

async function shellReachesDeckhand(shells: [string, (pi: any) => unknown][], owner: string) {
	const dh = await fakeDeckhand();
	try {
		await withEnv({ DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" }, async () => {
			const { pi } = await runtime([await fromFile(path.join(import.meta.dirname, "../extensions/panels/index.ts")), ...shells], "startup", { panelEveryMs: 40 });
			const bg = pi.tools().find((t: any) => t.name === "bash_bg");
			assert.equal(bg?.owner, owner);
			await bg.tool.execute("1", { command: "sleep 5", description: "a long build" }, undefined, undefined, pi.ctx);
			// the bridge sends panels at most once per panelEveryMs (1 s default, 40 ms here)
			await dh.waitFor("Shells panel.set listing sh1", (m) => m.type === "panel.set" && m.panel === "shells" && m.rows?.some((r: any) => /^sh1 /.test(r.text)));
			await dh.waitFor("pi.status listing sh1 as a blocker", (m) => m.type === "pi.status" && m.blockers?.some((b: string) => /^shell sh1: /.test(b)));
		});
	} finally {
		dh.close();
	}
}

/** Another shell with our tool names, as pi-kit's (extensions/shell/index.ts): it registers them at load and publishes untagged rows. */
const otherShell = (pi: any) => {
	const tool = (name: string, execute = async () => ({ content: [{ type: "text", text: "ok" }] })) => pi.registerTool({ name, label: name, description: name, parameters: {}, execute });
	tool("bash_bg", async () => {
		pi.events.emit(SHELL_ROWS_EVENT, [{ id: "sh1", status: "0s", label: "a long build" }]);
		return { content: [{ type: "text", text: "Started sh1" }] };
	});
	for (const name of ["monitor", "wake_later", "shell_stop", "shell_list"]) tool(name);
};

test("mode: our shell alone (it stands): a running shell is a Shells panel row and a blocker", async () => {
	await shellReachesDeckhand([await fromFile(OUR_SHELL, { fastExitMs: 0 })], OUR_SHELL);
});

test("mode: next to another shell with our tool names (ours steps back) and no sidebar, its running shell is a Shells panel row and a blocker", async () => {
	await shellReachesDeckhand([await fromFile(OUR_SHELL), ["/user/other-shell", otherShell]], "/user/other-shell");
});

test("mode (PI_KIT_DIR): next to pi-kit's shell (ours steps back) and no sidebar, pi-kit's running shell is a Shells panel row and a blocker", { skip: noKit }, async () => {
	const kitShell = path.join(KIT, "shell/index.ts");
	await shellReachesDeckhand([await fromFile(OUR_SHELL), await fromFile(kitShell)], kitShell);
});

/** The bridge, loaded and started with `model` (pi's ctx.model) and `thinking` (ctx.thinkingLevel) set first. */
async function bridgeWithModel(model: unknown, thinking?: string) {
	const pi = piRules();
	live.push(pi);
	Object.assign(pi.ctx.sessionManager, { getSessionId: () => "s1", getSessionFile: () => "" });
	pi.ctx.model = model;
	if (thinking) pi.ctx.thinkingLevel = thinking;
	await pi.load("/deckhand/pi/extensions/bridge", (await import(`../extensions/bridge/index.ts?${Math.random()}`)).default);
	assert.deepEqual(await pi.start(), { exitCode: 0, errors: [] });
	return pi;
}

test("bridge: pi.status says pi's model, its provider and thinking level; a model or thinking switch says it again", async () => {
	const dh = await fakeDeckhand();
	try {
		await withEnv({ DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" }, async () => {
			const pi = await bridgeWithModel({ id: "claude-sonnet-9", provider: "anthropic", apiKey: "never-sent" }, "high");
			const first = await dh.waitFor("pi.status with the model", (m) => m.type === "pi.status" && m.model === "claude-sonnet-9");
			assert.equal(first.provider, "anthropic");
			assert.equal(first.thinking, "high");
			assert.ok(!JSON.stringify(dh.got).includes("never-sent"), "only the id and provider of the model");
			pi.ctx.model = { id: "gpt-9", provider: "openai" };
			await pi.fire("model_select", { type: "model_select", model: pi.ctx.model, previousModel: undefined, source: "set" });
			await dh.waitFor("pi.status with the new model", (m) => m.type === "pi.status" && m.model === "gpt-9" && m.provider === "openai");
			pi.ctx.thinkingLevel = "low";
			await pi.fire("thinking_level_select", { type: "thinking_level_select", level: "low", previousLevel: "high" });
			await dh.waitFor("pi.status with the new thinking level", (m) => m.type === "pi.status" && m.model === "gpt-9" && m.thinking === "low");
		});
	} finally {
		dh.close();
	}
});

test("bridge: with no model known (or a pi without ctx.model), pi.status has no model fields", async () => {
	const dh = await fakeDeckhand();
	try {
		await withEnv({ DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" }, async () => {
			await bridgeWithModel(undefined);
			const st = await dh.waitFor("pi.status", (m) => m.type === "pi.status");
			assert.ok(!("model" in st) && !("provider" in st) && !("thinking" in st), JSON.stringify(st));
		});
	} finally {
		dh.close();
	}
});

test("bridge: pi.name names the session with pi's setSessionName (as /name), trimmed; refused while pi is busy, for a bad name, or by a pi without it", async () => {
	const dh = await fakeDeckhand();
	try {
		await withEnv({ DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" }, async () => {
			const pi = piRules();
			live.push(pi);
			Object.assign(pi.ctx.sessionManager, { getSessionId: () => "s1", getSessionFile: () => "" });
			const names: string[] = [];
			await pi.load("/deckhand/pi/extensions/bridge", (await import(`../extensions/bridge/index.ts?${Math.random()}`)).default);
			assert.deepEqual(await pi.start(), { exitCode: 0, errors: [] });
			await dh.waitFor("pi.status", (m) => m.type === "pi.status");
			// a pi without setSessionName (piRules' api has none): says to type /name
			dh.send({ id: "d1", type: "pi.name", name: "x" });
			const old = await dh.waitFor("an answer to d1", (m) => m.type === "result" && m.id === "d1");
			assert.equal(old.result.ok, false);
			assert.match(old.result.error, /\/name/);
			// with it
			const pi2 = piRules();
			live.push(pi2);
			Object.assign(pi2.ctx.sessionManager, { getSessionId: () => "s2", getSessionFile: () => "" });
			const bridge = (await import(`../extensions/bridge/index.ts?${Math.random()}`)).default;
			await pi2.load("/deckhand/pi/extensions/bridge", (api: any) => bridge({ ...api, setSessionName: (n: string) => void names.push(n) }));
			await pi.fire("session_shutdown");
			assert.deepEqual(await pi2.start(), { exitCode: 0, errors: [] });
			await dh.waitFor("pi.session s2", (m) => m.type === "pi.session" && m.pi_session_id === "s2");
			dh.send({ id: "d2", type: "pi.name", name: "  Fix the build  " });
			const ok = await dh.waitFor("an answer to d2", (m) => m.type === "result" && m.id === "d2");
			assert.deepEqual(ok.result, { ok: true });
			assert.deepEqual(names, ["Fix the build"]);
			for (const [id, name] of [["d3", ""], ["d4", "a\nb"], ["d5", 7], ["d6", "n".repeat(201)]] as const) {
				dh.send({ id, type: "pi.name", name });
				const r = await dh.waitFor(`an answer to ${id}`, (m) => m.type === "result" && m.id === id);
				assert.equal(r.result.ok, false, id);
			}
			pi2.ctx.isIdle = () => false;
			dh.send({ id: "d7", type: "pi.name", name: "later" });
			const busy = await dh.waitFor("an answer to d7", (m) => m.type === "result" && m.id === "d7");
			assert.equal(busy.result.ok, false);
			assert.match(busy.result.error, /busy|idle/);
			assert.deepEqual(names, ["Fix the build"], "nothing else named");
		});
	} finally {
		dh.close();
	}
});

test("bridge: desk_show in a pi tab reaches Deckhand as show_file over the tab's own connection; a session given is dropped (#210)", async () => {
	const dh = await fakeDeckhand();
	try {
		await withEnv({ DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" }, async () => {
			const { pi } = await runtime([await fromFile(path.join(import.meta.dirname, "../extensions/browser/index.ts"))]);
			await dh.waitFor("pi.status", (m) => m.type === "pi.status"); // the bridge is connected
			const show = pi.tools().find((t: any) => t.name === "desk_show");
			assert.ok(show, "a pi tab has desk_show");
			const shows = () => dh.got.filter((m) => m.type === "command" && m.command?.type === "show_file").map((m) => m.command);
			// its own session: forwarded as desk_show built it
			await show.tool.execute("s1", { path: "docs/plan.md", anchor: "setup" }, undefined, undefined, pi.ctx);
			assert.deepEqual(shows(), [{ type: "show_file", path: "docs/plan.md", anchor: "setup" }]);
			// a session from a pi tab never goes out (Deckhand keeps a pi tab to its own)
			await show.tool.execute("s2", { path: "notes.txt", line: 3, session: 9 }, undefined, undefined, pi.ctx);
			assert.deepEqual(shows().at(-1), { type: "show_file", path: "notes.txt", line: 3 });
		});
	} finally {
		dh.close();
	}
});

test("reload: bridge pi.reload and manual /reload never throw on invalidated pi 1.8 runtime when old socket closes", async () => {
	const dh = await fakeDeckhand();
	try {
		await withEnv({ DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" }, async () => {
			const pi1 = piRules();
			live.push(pi1);
			Object.assign(pi1.ctx.sessionManager, { getSessionId: () => "s1", getSessionFile: () => "" });
			let reloadPromise: Promise<unknown> | undefined;
			pi1.setSendUserMessage((content: any) => {
				if (content === `/${RELOAD_COMMAND}`) {
					const cmd = pi1.commands().find((c: any) => c.name === RELOAD_COMMAND);
					assert.ok(cmd, "bridge registers RELOAD_COMMAND");
					reloadPromise = cmd.handler("", {
						...pi1.ctx,
						reload: async () => {
							await pi1.fire("session_shutdown", { type: "session_shutdown", reason: "reload" });
							pi1.invalidate();
							// Start the replacement runtime (as pi's session.reload() does before returning).
							const pi2 = piRules();
							live.push(pi2);
							Object.assign(pi2.ctx.sessionManager, { getSessionId: () => "s2", getSessionFile: () => "" });
							await pi2.load("/deckhand/pi/extensions/bridge", (await import(`../extensions/bridge/index.ts?${Math.random()}`)).default);
							assert.deepEqual(await pi2.start("reload"), { exitCode: 0, errors: [] });
							await dh.waitFor("s2 session", (m) => m.type === "pi.session" && m.pi_session_id === "s2");
							// Also exercise manual /reload (reloadId === undefined) on pi2 after reload completes.
							return pi2;
						},
					});
				}
			});
			await pi1.load("/deckhand/pi/extensions/bridge", (await import(`../extensions/bridge/index.ts?${Math.random()}`)).default);
			assert.deepEqual(await pi1.start(), { exitCode: 0, errors: [] });
			await dh.waitFor("pi.status s1", (m) => m.type === "pi.status");

			dh.send({ id: "rel-1", type: "pi.reload" });
			const res = await dh.waitFor("pi.reload result", (m) => m.type === "result" && m.id === "rel-1");
			assert.deepEqual(res.result, { ok: true });
			await reloadPromise;
			// Let the old bridge socket's asynchronous "close" event fire on the invalidated pi1 runtime.
			await sleep(80);

			// Manual /reload on the active runtime (reloadId === undefined): session_shutdown calls sock.end(),
			// then pi invalidates oldRunner immediately before the socket's async "close" fires.
			const pi2 = live.at(-1)!;
			await pi2.fire("session_shutdown", { type: "session_shutdown", reason: "reload" });
			pi2.invalidate();
			await sleep(80);
		});
	} finally {
		dh.close();
	}
});

test("reload: bridge with an in-flight deckhand:command never throws on invalidated pi 1.8 runtime when socket closes", async () => {
	const dh = await fakeDeckhand({ holdCommands: true });
	try {
		await withEnv({ DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" }, async () => {
			const { pi } = await runtime([]);
			await dh.waitFor("pi.status", (m) => m.type === "pi.status");
			pi.events.emit(COMMAND_EVENT, { requestId: "req-inflight", command: { type: "show_file", path: "README.md" }, timeoutMs: 5000 });
			await dh.waitFor("show_file command", (m) => m.type === "command" && m.command?.type === "show_file");
			await pi.fire("session_shutdown", { type: "session_shutdown", reason: "reload" });
			pi.invalidate();
			await sleep(80);
		});
	} finally {
		dh.close();
	}
});

test("reload: bridge fails in-flight deckhand:command immediately on session_shutdown before timeout and still does not throw after pi.invalidate()", async () => {
	const dh = await fakeDeckhand({ holdCommands: true });
	try {
		await withEnv({ DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t" }, async () => {
			const { pi } = await runtime([]);
			await dh.waitFor("pi.status", (m) => m.type === "pi.status");

			const replies: any[] = [];
			pi.events.on(`${COMMAND_EVENT}:reply:req-shutdown`, (reply: any) => replies.push(reply));
			pi.events.emit(COMMAND_EVENT, { requestId: "req-shutdown", command: { type: "show_file", path: "README.md" }, timeoutMs: 5000 });
			await dh.waitFor("show_file command", (m) => m.type === "command" && m.command?.type === "show_file");

			const t0 = Date.now();
			await pi.fire("session_shutdown", { type: "session_shutdown", reason: "reload" });
			const elapsed = Date.now() - t0;

			assert.equal(replies.length, 1, "in-flight COMMAND_EVENT receives an error reply during session_shutdown");
			assert.match(String(replies[0]?.error ?? ""), /session shut down/);
			assert.ok(elapsed < 1000, `expected immediate settlement on session_shutdown, took ${elapsed}ms`);

			pi.invalidate();
			await sleep(80);
			assert.equal(replies.length, 1, "socket close after invalidate does not emit a second reply");
		});
	} finally {
		dh.close();
	}
});

test("reload: desk (Home/Atlas) never throws mid-reload on invalidated pi 1.8 runtime, with or without an in-flight CONTROL_EVENT", async () => {
	const dh = await fakeDeckhand({ holdCommands: true });
	try {
		await withEnv({ DECKHAND_SOCKET: dh.sock, DECKHAND_TOKEN: "t", DECKHAND_CONTROL_TOKEN: "c" }, async () => {
			const pi = piRules();
			live.push(pi);
			Object.assign(pi.ctx.sessionManager, { getSessionId: () => "atlas-1", getSessionFile: () => "" });
			await pi.load("/deckhand/pi/extensions/bridge", (await import(`../extensions/bridge/index.ts?${Math.random()}`)).default);
			await pi.load("/deckhand/pi/extensions/desk", (await import(`../extensions/desk/index.ts?${Math.random()}`)).default);
			assert.deepEqual(await pi.start(), { exitCode: 0, errors: [] });
			await dh.waitFor("desk subscribe", (m) => m.type === "subscribe");

			// Start an in-flight CONTROL_EVENT call so s.on("close") settles its promise after invalidate().
			pi.events.emit(CONTROL_EVENT, { requestId: "ctl-inflight", command: { type: "show_file", path: "README.md" }, timeoutMs: 5000 });
			await dh.waitFor("control show_file", (m) => m.type === "command" && m.command?.type === "show_file");

			// Simulate pi 1.8 /reload: session_shutdown closes desk socket, then oldRunner.invalidate() runs
			// immediately while c.reload() awaits resource reloading.
			await pi.fire("session_shutdown", { type: "session_shutdown", reason: "reload" });
			pi.invalidate();
			await sleep(80);
		});
	} finally {
		dh.close();
	}
});

test("reload: browser and memory tool abort after session_shutdown + pi.invalidate() never throws on :cancel emit", async () => {
	await withEnv({ DECKHAND_SOCKET: path.join(TMP_ROOT, "silent.sock"), DECKHAND_TOKEN: "t" }, async () => {
		// Load browser and memory without bridge so their COMMAND_EVENT calls stay in flight across
		// session_shutdown + pi.invalidate() and actually exercise the post-invalidation abort path.
		const pi = piRules();
		live.push(pi);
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
		assert.ok(show && memSearch, "both desk_show and memory_search registered");

		const ac1 = new AbortController();
		const ac2 = new AbortController();
		const p1 = show.tool.execute("b1", { path: "README.md" }, ac1.signal, undefined, pi.ctx).catch((e: Error) => e);
		const p2 = memSearch.tool.execute("m1", { query: "test" }, ac2.signal, undefined, pi.ctx).catch((e: Error) => e);
		assert.deepEqual(sent, ["show_file", "memory_search"]);

		await pi.fire("session_shutdown", { type: "session_shutdown", reason: "reload" });
		pi.invalidate();

		// Aborting after invalidation must not synchronously throw on pi.events.emit(":cancel").
		assert.doesNotThrow(() => ac1.abort());
		assert.doesNotThrow(() => ac2.abort());
		const [e1, e2] = await Promise.all([p1, p2]);
		assert.match(String((e1 as Error)?.message ?? e1), /cancelled/);
		assert.match(String((e2 as Error)?.message ?? e2), /cancelled/);
	});
});

test("reload: shell panel.action timeout after session_shutdown + pi.invalidate() never throws on :cancel emit", async () => {
	const scheduled: (() => void)[] = [];
	const setTimer = ((fn: () => void) => {
		scheduled.push(fn);
		return { unref() {} } as unknown as NodeJS.Timeout;
	}) as typeof setTimeout;
	const clearTimer = (() => {}) as typeof clearTimeout;

	const pi = piRules();
	live.push(pi);
	await pi.load("/deckhand/pi/extensions/shell", (api: any) =>
		import(`../extensions/shell/index.ts?${Math.random()}`).then((m) => m.default(api, { fastExitMs: 0, setTimer, clearTimer })),
	);
	assert.deepEqual(await pi.start(), { exitCode: 0, errors: [] });

	const bashBg = pi.tools().find((t: any) => t.name === "bash_bg");
	assert.ok(bashBg, "bash_bg registered");
	await bashBg.tool.execute("bg1", { command: "echo hi" }, undefined, undefined, pi.ctx);

	const replies: any[] = [];
	pi.events.emit(PANEL_ACTION_EVENT, {
		panel: "shells",
		row: "sh1",
		action: "default",
		handled: false,
		reply: (res: any) => replies.push(res),
	});
	assert.ok(scheduled.length > 0, "panel.action scheduled a timeout timer");
	const timeoutCb = scheduled.at(-1)!;

	await pi.fire("session_shutdown", { type: "session_shutdown", reason: "reload" });
	pi.invalidate();

	// Firing the stale 10s panel.action timer after reload invalidation must not throw on pi.events.emit(":cancel").
	assert.doesNotThrow(() => timeoutCb());
	assert.equal(replies.length, 1);
	assert.equal(replies[0].ok, false);
});
