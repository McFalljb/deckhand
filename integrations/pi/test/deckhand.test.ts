// What the bundled copy adds to pi-kit's desk extensions: the DECKHAND_* namespace (so an installed
// pi-kit's desk extensions stay inert in Deckhand), event names of its own for its internal routes,
// panels merged by name from several producers, the capability claims, and its variables kept out of
// every child process's environment.
// node --test test/*.test.ts (Node 22.18+ strips the types).
import assert from "node:assert/strict";
import { test } from "node:test";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import * as claims from "../lib/claims.ts";
import { CAPS_CLAIM, CAPS_QUERY, PANEL_CAPS, parseClaim } from "../lib/claims.ts";
import { COMMAND_EVENT, CONTROL_EVENT, CONTROL_READY, deckhandEnv, deskSocket, deskToken, envToken, inDesk, mergePanels, MODE_EVENT, PANELS_EVENT, RELOAD_COMMAND, TAB_EVENT } from "../lib/protocol.ts";
import { SUBAGENT_CHILD } from "./subagent-env.ts";

const ENV = ["DECKHAND_SOCKET", "DECKHAND_TOKEN", "DECKHAND_CONTROL_TOKEN", "DECKHAND_SHOTS_DIR", "DECKHAND_JOB", "PI_DESK_SOCKET", "PI_DESK_TOKEN", "PI_DESK_CONTROL_TOKEN", "PI_KIT_READONLY", "PI_SUBAGENT_CHILD", "PI_SUBAGENT_RUNNER_PID"] as const;

/** Runs `f` with exactly `env` set among ENV (the rest unset), then puts everything back. */
async function withEnv<T>(env: Partial<Record<(typeof ENV)[number], string>>, f: () => T | Promise<T>): Promise<T> {
	const saved = Object.fromEntries(ENV.map((k) => [k, process.env[k]]));
	const g = globalThis as any;
	const syms = [Symbol.for("deckhand.bridge.token"), Symbol.for("deckhand.token.DECKHAND_CONTROL_TOKEN"), Symbol.for("deckhand.env.DECKHAND_SOCKET"), Symbol.for("deckhand.env.DECKHAND_SHOTS_DIR"), Symbol.for("deckhand.env.DECKHAND_JOB")];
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

/** A fake pi: what an extension registers, its hooks and the event bus (synchronous, as pi's). */
function fakePi(others: { name: string; path: string }[] = []) {
	const mod = import("node:module").then((m: any) => {
		if (!(globalThis as any).__kitTypeboxStub) {
			(globalThis as any).__kitTypeboxStub = true;
			const stub = "data:text/javascript," + encodeURIComponent("export const Type = new Proxy({}, { get: () => (...a) => ({}) });");
			m.registerHooks({ resolve: (spec: string, ctx: any, next: any) => (spec === "typebox" ? { url: stub, shortCircuit: true } : next(spec, ctx)) });
		}
	});
	const tools = new Map<string, any>();
	const commands = new Map<string, any>();
	const handlers = new Map<string, any[]>();
	const listeners = new Map<string, ((x: any) => void)[]>();
	const emitted: [string, any][] = [];
	const sent: { message: any; options: any }[] = [];
	const renderers = new Map<string, any>();
	const pi: any = {
		registerTool: (t: any) => tools.set(t.name, t),
		registerCommand: (n: string, c: any) => commands.set(n, c),
		registerMessageRenderer: (type: string, fn: any) => renderers.set(type, fn),
		getAllTools: () => [...others.map((o) => ({ name: o.name, sourceInfo: { path: o.path } })), ...[...tools.keys()].map((name) => ({ name, sourceInfo: { path: "/deckhand/pi" } }))],
		on: (e: string, f: any) => handlers.set(e, [...(handlers.get(e) ?? []), f]),
		sendMessage: (message: any, options?: any) => void sent.push({ message, options }),
		sendUserMessage: () => {},
		events: {
			on: (e: string, f: any) => (listeners.set(e, [...(listeners.get(e) ?? []), f]), () => listeners.set(e, (listeners.get(e) ?? []).filter((g) => g !== f))),
			emit: (e: string, x: any) => {
				emitted.push([e, x]);
				for (const f of listeners.get(e) ?? []) f(x);
			},
		},
	};
	const ctx = (over: Record<string, any> = {}) => ({ mode: "tui", cwd: "/w", isIdle: () => true, hasPendingMessages: () => false, sessionManager: { getBranch: () => [], getSessionId: () => "s", getSessionFile: () => "" }, ...over });
	const fire = async (e: string, ev: any = {}, c: any = ctx()) => {
		const out: any[] = [];
		for (const f of handlers.get(e) ?? []) out.push(await f(ev, c));
		return out;
	};
	return { pi, tools, commands, handlers, listeners, emitted, sent, renderers, fire, ctx, ready: mod };
}

test("namespace: the bundled copy reads DECKHAND_* only; pi-kit's PI_DESK_* bridge variables and token symbol mean nothing to it", async () => {
	await withEnv({ PI_DESK_SOCKET: "/tmp/x.sock", PI_DESK_TOKEN: "old" }, () => {
		assert.equal(inDesk(), false, "PI_DESK_* alone: not in Deckhand");
		assert.equal(deskToken(), undefined);
		(globalThis as any)[Symbol.for("pi-kit.desk-bridge.token")] = "pi-kit's reconnect token";
		assert.equal(deskToken(), undefined, "pi-kit's in-memory token is not ours");
		(globalThis as any)[Symbol.for("pi-kit.desk-bridge.token")] = undefined;
	});
	await withEnv({ DECKHAND_SOCKET: "/tmp/x.sock", DECKHAND_TOKEN: "new" }, () => {
		assert.equal(inDesk(), true);
		assert.equal(deskToken(true), "new");
		assert.equal(process.env.DECKHAND_TOKEN, undefined, "taken out of the environment");
		assert.equal((globalThis as any)[Symbol.for("deckhand.bridge.token")], "new", "kept under Deckhand's own symbol");
	});
});

test("namespace: internal routes have Deckhand's own event names (an inert pi-kit bridge would answer kit:desk:command); the panel contract keeps pi-kit's", () => {
	assert.equal(COMMAND_EVENT, "deckhand:command");
	assert.equal(CONTROL_EVENT, "deckhand:control:command");
	assert.equal(CONTROL_READY, "deckhand:control");
	assert.equal(TAB_EVENT, "deckhand:tab");
	assert.equal(RELOAD_COMMAND, "deckhand-reload", "pi-kit's desk-bridge registers /desk-reload whether or not it is active");
	assert.equal(PANELS_EVENT, "kit:desk:panels", "pi-kit's sidebar (and any producer) hands panels over with this");
	assert.equal(MODE_EVENT, "kit:desk:mode", "pi-kit's sidebar stops drawing its column on this");
});

test("namespace: with only PI_DESK_* set, the bundled extensions register no tools and never connect", async () => {
	for (const ext of ["browser", "desk", "bridge", "panels"]) {
		const f = fakePi();
		await f.ready;
		await withEnv({ PI_DESK_SOCKET: "/nonexistent/x.sock", PI_DESK_TOKEN: "t", PI_DESK_CONTROL_TOKEN: "c" }, async () => {
			const { default: load } = await import(`../extensions/${ext}/index.ts`);
			load(f.pi);
			await f.fire("session_start");
			assert.equal(f.tools.size, 0, `${ext}: no tools`);
			assert.deepEqual(f.emitted.filter(([e]) => e !== COMMAND_EVENT), [], `${ext}: no events`);
			await f.fire("session_shutdown");
		});
	}
});

test("namespace: with DECKHAND_* set, a pi tab gets browser tools (and app tools when .deckhand/apps.json exists), Home the desk tools", async () => {
	const noAppsTab = fakePi();
	await noAppsTab.ready;
	await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t" }, async () => {
		const { default: browser } = await import("../extensions/browser/index.ts");
		browser(noAppsTab.pi);
		await noAppsTab.fire("session_start");
	});
	for (const name of ["browser_tabs", "browser_click", "desk_show"]) assert.ok(noAppsTab.tools.has(name), name);
	for (const name of ["app_tabs", "app_open", "app_call"]) assert.equal(noAppsTab.tools.has(name), false, `omits ${name} without apps.json`);

	const tmp = mkdtempSync(path.join(os.tmpdir(), "dh-apps-"));
	try {
		mkdirSync(path.join(tmp, ".deckhand"), { recursive: true });
		writeFileSync(path.join(tmp, ".deckhand", "apps.json"), '{"apps":[{"name":"fake","argv":["true"]}]}');
		const tab = fakePi();
		await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t" }, async () => {
			const { default: browser } = await import("../extensions/browser/index.ts");
			browser(tab.pi);
			await tab.fire("session_start", {}, tab.ctx({ cwd: tmp }));
		});
		for (const name of ["browser_tabs", "browser_click", "app_tabs", "app_open", "app_call"]) assert.ok(tab.tools.has(name), name);
	} finally {
		rmSync(tmp, { recursive: true, force: true });
	}

	const home = fakePi();
	await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t", DECKHAND_CONTROL_TOKEN: "c" }, async () => {
		const { default: desk } = await import("../extensions/desk/index.ts");
		desk(home.pi);
		await home.fire("session_start");
		assert.equal(process.env.DECKHAND_CONTROL_TOKEN, undefined, "the control token leaves the environment");
		await home.fire("session_shutdown");
	});
	for (const name of ["desk_state", "desk_run", "desk_prompt", "desk_wait", "desk_watch", "desk_events", "app_call"]) assert.ok(home.tools.has(name), name);
});

test("job run: an access: full run (DECKHAND_JOB set, pi --mode json) gets the desk tools on its control token; JSON mode without DECKHAND_JOB, or a job without a token, gets none", async () => {
	const DESK = ["desk_state", "desk_run", "desk_prompt", "desk_wait", "desk_watch", "desk_events"];
	const job = fakePi();
	await job.ready; // the typebox stub, before the extension loads
	const { default: desk } = await import("../extensions/desk/index.ts");
	await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_CONTROL_TOKEN: "c", DECKHAND_JOB: "nightly" }, async () => {
		desk(job.pi);
		await job.fire("session_start", {}, job.ctx({ mode: "json" }));
		assert.equal(process.env.DECKHAND_CONTROL_TOKEN, undefined, "the job's control token leaves the environment");
		await job.fire("session_shutdown");
	});
	for (const name of DESK) assert.ok(job.tools.has(name), name);

	const headless = fakePi(); // JSON mode that is not a job run: inert, as before
	await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_CONTROL_TOKEN: "c" }, async () => {
		desk(headless.pi);
		await headless.fire("session_start", {}, headless.ctx({ mode: "json" }));
		await headless.fire("session_shutdown");
	});
	assert.equal(headless.tools.size, 0, "JSON mode without DECKHAND_JOB: no desk tools");

	const readJob = fakePi(); // a read or workspace run: Deckhand gives it no socket or token
	await withEnv({ DECKHAND_JOB: "nightly" }, async () => {
		desk(readJob.pi);
		await readJob.fire("session_start", {}, readJob.ctx({ mode: "json" }));
		await readJob.fire("session_shutdown");
	});
	assert.equal(readJob.tools.size, 0, "a job run without a control token: no desk tools");
});

test("bridge: panels from several producers merge by name; an empty one is kept (it removes the panel)", () => {
	const m = new Map();
	mergePanels(m, [{ panel: "subagents", title: "Subagents", rows: [{ text: "a" }] }, { panel: "todos", title: "Todos", rows: [] }]);
	mergePanels(m, [{ panel: "shells", title: "Shells", rows: [{ text: "s" }] }]);
	assert.deepEqual([...m.keys()], ["subagents", "todos", "shells"]);
	mergePanels(m, [{ panel: "todos", title: "Todos", rows: [{ text: "t" }] }, null, { panel: "", rows: [] }, { panel: "x", rows: "no" }]);
	assert.deepEqual(m.get("todos").rows, [{ text: "t" }]);
	assert.equal(m.size, 3, "bad entries are skipped");
});

test("claims: a claim names a capability and an owner other than Deckhand", () => {
	assert.equal(CAPS_QUERY, "deckhand:capabilities?");
	assert.equal(CAPS_CLAIM, "deckhand:capabilities");
	assert.deepEqual(PANEL_CAPS, { "panels:todos": "todos", "panels:subagents": "subagents", "panels:shells": "shells" });
	assert.deepEqual(parseClaim({ capability: "panels:todos", owner: "my-todo", version: "1.2.0" }), { capability: "panels:todos", owner: "my-todo", version: "1.2.0" });
	assert.deepEqual(parseClaim({ capability: "panels:subagents", owner: "x" }), { capability: "panels:subagents", owner: "x", version: "" });
	for (const bad of [undefined, null, "panels:todos", {}, { capability: "panels:todos" }, { capability: "", owner: "x" }, { capability: "panels:todos", owner: "deckhand" }, { capability: 3, owner: "x" }])
		assert.equal(parseClaim(bad), undefined, JSON.stringify(bad));
});

test("tool names (required extensions): browser registers every tool of its own at session_start (pi never checks those; at run time the first extension in load order, -e: ours, has the name)", async () => {
	assert.equal((claims as Record<string, unknown>).toolRegistrar, undefined, "no per-name fallback");
	const f = fakePi([{ name: "browser_read", path: "/other/ext.ts" }]);
	await f.ready;
	const tmp = mkdtempSync(path.join(os.tmpdir(), "dh-apps-"));
	try {
		mkdirSync(path.join(tmp, ".deckhand"), { recursive: true });
		writeFileSync(path.join(tmp, ".deckhand", "apps.json"), '{"apps":[{"name":"fake","argv":["true"]}]}');
		await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t" }, async () => {
			const { default: browser } = await import("../extensions/browser/index.ts");
			browser(f.pi);
			await f.fire("session_start", {}, f.ctx({ cwd: tmp }));
		});
		assert.ok(f.tools.has("browser_read"), "registered: ours wins by load order (test/conflicts.test.ts)");
		assert.ok(f.tools.has("browser_tabs") && f.tools.has("app_call"));
	} finally {
		rmSync(tmp, { recursive: true, force: true });
	}
});

test("environment: loading the integration takes every DECKHAND_* variable out of process.env, so a child process (pi's bash tool, ! commands) inherits none; a reload still finds them", async () => {
	const f = fakePi();
	await f.ready;
	await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t", DECKHAND_CONTROL_TOKEN: "c", DECKHAND_SHOTS_DIR: "/shots" }, async () => {
		const loadAll = async () => {
			for (const ext of ["bridge", "desk", "browser", "panels"]) (await import(`../extensions/${ext}/index.ts`)).default(f.pi);
		};
		await loadAll(); // the factories only: before any session_start
		const child = spawnSync(process.execPath, ["-e", "process.stdout.write(JSON.stringify(Object.keys(process.env).filter((k) => k.startsWith('DECKHAND_'))))"], { encoding: "utf8" });
		assert.equal(child.stdout, "[]", "a spawned child sees no DECKHAND_* variable");
		assert.deepEqual(Object.keys(process.env).filter((k) => k.startsWith("DECKHAND_")), []);
		// kept in memory for the extensions, which run again on /reload, /deckhand-reload and a session switch
		await loadAll();
		assert.equal(deskSocket(), "/nonexistent/x.sock");
		assert.equal(deskToken(), "t");
		assert.equal(envToken("DECKHAND_CONTROL_TOKEN"), "c");
		assert.equal(deckhandEnv("DECKHAND_SHOTS_DIR"), "/shots");
		assert.equal(inDesk(), true);
		// the initial environment again (a reloaded runtime): the token in memory (a reconnect token) wins
		process.env.DECKHAND_TOKEN = "stale";
		assert.equal(deskToken(), "t");
		assert.equal(process.env.DECKHAND_TOKEN, undefined);
	});
});

/** The panels producer in a Deckhand pi tab; `mode` is what the bridge says after its handshake. */
async function panelsIn(setup: (f: ReturnType<typeof fakePi>) => void = () => {}) {
	const f = fakePi();
	setup(f);
	await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t" }, async () => {
		const { default: panels } = await import("../extensions/panels/index.ts");
		panels(f.pi);
		await f.fire("session_start");
	});
	const todo = { toolName: "todo", isError: false, details: { tasks: [{ id: 1, subject: "Write tests", status: "pending" }], nextId: 2 } };
	const published = () => f.emitted.filter(([e]) => e === PANELS_EVENT).map(([, p]) => p);
	return { f, todo, published };
}

test("panels: the producer asks for claims at session start, then publishes todos, subagents and shells once Deckhand draws panels", async () => {
	const { f, todo, published } = await panelsIn();
	assert.deepEqual(f.emitted.find(([e]) => e === CAPS_QUERY)?.[1], { from: "deckhand", capabilities: ["panels:todos", "panels:subagents", "panels:shells"] });
	await f.fire("tool_result", todo);
	assert.equal(published().length, 0, "nothing before the bridge's handshake");
	f.pi.events.emit(MODE_EVENT, true);
	const last = published().at(-1);
	assert.deepEqual(last.map((p: any) => p.panel), ["subagents", "shells", "todos"]);
	assert.deepEqual(last[2].rows.map((r: any) => r.text), ["Todos 0/1", "○ Write tests"]);
	f.pi.events.emit(MODE_EVENT, false);
	await f.fire("tool_result", todo);
	assert.equal(published().length, 1, "no panels while Deckhand draws none");
	await f.fire("session_shutdown");
});

test("panels: todos completed before a relaunch collapse into one row; one completed in this run stays listed until the next run", async () => {
	const tasks = (done: number[]) => [1, 2, 3, 4].map((id) => ({ id, subject: `t${id}`, status: done.includes(id) ? "completed" : "pending" }));
	const branch = (done: number[]) => [{ type: "custom", customType: "rpiv-todo-state", data: { tasks: tasks(done), nextId: 5 } }];
	const f = fakePi();
	await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t" }, async () => {
		const { default: panels } = await import("../extensions/panels/index.ts");
		panels(f.pi);
		await f.fire("session_start", {}, f.ctx({ sessionManager: { getBranch: () => branch([1, 2]) } }));
	});
	const rows = () => f.emitted.filter(([e]) => e === PANELS_EVENT).at(-1)?.[1][2].rows.map((r: any) => r.text);
	f.pi.events.emit(MODE_EVENT, true);
	assert.deepEqual(rows(), ["Todos 2/4", "○ t3", "○ t4", "✓ 2 done"]);
	await f.fire("agent_start");
	await f.fire("tool_result", { toolName: "todo", isError: false, details: { tasks: tasks([1, 2, 3]), nextId: 5 } });
	assert.deepEqual(rows(), ["Todos 3/4", "✓ t3", "○ t4", "✓ 2 done"]);
	await f.fire("session_compact", {}, f.ctx({ sessionManager: { getBranch: () => branch([1, 2, 3]) } }));
	assert.deepEqual(rows(), ["Todos 3/4", "✓ t3", "○ t4", "✓ 2 done"], "compaction mid-run keeps this run's ticks");
	await f.fire("session_tree", {}, f.ctx({ sessionManager: { getBranch: () => branch([1, 2, 3]) } }));
	assert.deepEqual(rows(), ["Todos 3/4", "○ t4", "✓ 3 done"]);
	await f.fire("session_shutdown");
});

test("panels: an extension that claims todos takes them over (asked at session start, or later)", async () => {
	const { f, todo, published } = await panelsIn((x) => x.pi.events.on(CAPS_QUERY, () => x.pi.events.emit(CAPS_CLAIM, { capability: "panels:todos", owner: "my-todos", version: "1" })));
	f.pi.events.emit(MODE_EVENT, true);
	await f.fire("tool_result", todo);
	assert.deepEqual(published().at(-1).map((p: any) => p.panel), ["subagents", "shells"]);
	f.pi.events.emit(CAPS_CLAIM, { capability: "panels:subagents", owner: "my-agents" });
	await f.fire("tool_result", todo);
	assert.deepEqual(published().at(-1).map((p: any) => p.panel), ["shells"], "both claimed: only the shells of ours are published");
	f.pi.events.emit(CAPS_CLAIM, { capability: "panels:todos", owner: "deckhand" });
	await f.fire("session_shutdown");
});

test("panels: another producer's kit:desk:panels with rows (pi-kit's sidebar) takes over the panels it publishes", async () => {
	const { f, todo, published } = await panelsIn();
	f.pi.events.emit(MODE_EVENT, true);
	await f.fire("tool_result", todo);
	const ours = published().length;
	f.pi.events.emit(PANELS_EVENT, [{ panel: "subagents", title: "Subagents", rows: [{ text: "a run" }] }, { panel: "shells", title: "Shells", rows: [{ text: "Shells" }] }, { panel: "todos", title: "Todos", rows: [{ text: "Todos 0/1" }] }]);
	await f.fire("tool_result", todo);
	assert.equal(published().length, ours + 1, "its emission only: nothing of ours is left to publish");
	await f.fire("session_shutdown");
});

test("panels: an empty kit:desk:panels does not take a panel over (one rows: [] message must not hide it for good)", async () => {
	const { f, todo, published } = await panelsIn();
	f.pi.events.emit(MODE_EVENT, true);
	f.pi.events.emit(PANELS_EVENT, [{ panel: "subagents", title: "Subagents", rows: [] }, { panel: "shells", title: "Shells", rows: [] }, { panel: "todos", title: "Todos", rows: [] }]);
	await f.fire("tool_result", todo);
	assert.deepEqual(published().at(-1).map((p: any) => p.panel), ["subagents", "shells", "todos"], "still ours");
	assert.deepEqual(published().at(-1)[2].rows.map((r: any) => r.text), ["Todos 0/1", "○ Write tests"]);
	await f.fire("session_shutdown");
});

test("panels: a late claim clears what we published for that panel (one empty panel, marked ours), then we publish it no more", async () => {
	const { f, todo, published } = await panelsIn();
	f.pi.events.emit(MODE_EVENT, true);
	await f.fire("tool_result", todo);
	const before = published().length;
	f.pi.events.emit(CAPS_CLAIM, { capability: "panels:todos", owner: "my-todos", version: "1" });
	assert.deepEqual(published().slice(before), [[{ panel: "todos", title: "Todos", rows: [] }]], "one empty todos panel: the bridge's stale entry goes");
	const bridge = new Map();
	for (const p of published()) mergePanels(bridge, p);
	assert.deepEqual(bridge.get("todos").rows, [], "the bridge's copy is empty now");
	await f.fire("tool_result", todo);
	assert.deepEqual(published().at(-1).map((p: any) => p.panel), ["subagents", "shells"], "no longer ours; our own empty panel did not count as another producer's");
	const n = published().length;
	f.pi.events.emit(CAPS_CLAIM, { capability: "panels:todos", owner: "my-todos" });
	assert.equal(published().length, n, "claimed again: nothing more");
	await f.fire("session_shutdown");
});

// ---- open todos restatement (panels extension) ----

test("panels todo restatement: session_compact sends once per compaction, uses steer only when run continues mid-run, and omits when no open todos", async () => {
	const openTasks = [
		{ id: 1, subject: "Done", status: "completed" },
		{ id: 2, subject: "Finish tests", status: "in_progress", activeForm: "writing tests" },
		{ id: 3, subject: "Update docs", status: "pending", blockedBy: [1, 2] },
	];
	const stateEntry = (tasks = openTasks) => ({ type: "custom", customType: "rpiv-todo-state", data: { tasks, nextId: 4 } });
	const branch: any[] = [stateEntry()];
	const f = fakePi([{ name: "todo", path: "/ext/rpiv-todo/index.ts" }]);
	let pendingMessages = false;
	const makeCtx = () =>
		f.ctx({
			hasPendingMessages: () => pendingMessages,
			sessionManager: { getBranch: () => branch, getSessionId: () => "s1", getSessionFile: () => "" },
		});

	await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t" }, async () => {
		const { default: panels } = await import("../extensions/panels/index.ts");
		panels(f.pi);
		await f.fire("session_start", { reason: "startup" }, makeCtx());

		// 1. Manual /compact while idle -> sendMessage with triggerTurn: false
		branch.push({ type: "compaction", id: "cmp-1", summary: "sum", firstKeptEntryId: "e0", tokensBefore: 100 });
		await f.fire("session_compact", { reason: "manual", willRetry: false, compactionEntry: { id: "cmp-1" } }, makeCtx());
		assert.equal(f.sent.length, 1, "manual compaction restates open todos");
		assert.equal(f.sent[0].message.customType, "deckhand-todos");
		assert.equal(f.sent[0].message.display, true);
		assert.match(
			f.sent[0].message.content,
			/^\[Deckhand reminder: this session's open todos, restated after compaction for reference; the user's latest message takes priority\. Keep them current with the todo tool\.\]/,
		);
		assert.match(f.sent[0].message.content, /- \[in_progress\] #2 Finish tests \(writing tests\)/);
		assert.match(f.sent[0].message.content, /- \[pending\] #3 Update docs \[blocked by #2\]/);
		assert.doesNotMatch(f.sent[0].message.content, /Done/);
		assert.deepEqual(f.sent[0].options, { triggerTurn: false });

		// Duplicate session_compact for same compaction id does not resend
		await f.fire("session_compact", { reason: "manual", willRetry: false, compactionEntry: { id: "cmp-1" } }, makeCtx());
		assert.equal(f.sent.length, 1, "at most once per compaction");

		// 2. Mid-run compaction between turns (turn_end with toolResults, before turn_start/agent_end), nothing pending -> steer
		branch.push({ type: "custom_message", customType: "deckhand-todos", content: f.sent[0].message.content, display: true, details: f.sent[0].message.details });
		await f.fire("agent_start", {}, makeCtx());
		await f.fire("turn_start", {}, makeCtx());
		const tr = { role: "toolResult", toolCallId: "t1", toolName: "read", content: [{ type: "text", text: "ok" }] };
		branch.push({ type: "message", message: { role: "assistant", content: [{ type: "toolCall", id: "t1", name: "read", arguments: {} }] } });
		branch.push({ type: "message", message: tr });
		await f.fire("turn_end", { toolResults: [tr] }, makeCtx());
		branch.push({ type: "compaction", id: "cmp-2", summary: "sum2", firstKeptEntryId: "e1", tokensBefore: 200 });
		pendingMessages = false;
		await f.fire("session_compact", { reason: "threshold", willRetry: false, compactionEntry: { id: "cmp-2" } }, makeCtx());
		assert.equal(f.sent.length, 2, "mid-run threshold compaction restates");
		assert.deepEqual(f.sent[1].options, { triggerTurn: true, deliverAs: "steer" }, "mid-run between turns with nothing pending steers into the next LLM call");

		// 3. Fix 2: Mid-run compaction between turns when a custom_message (e.g. notes reminder) was flushed at turn_end -> STILL steers!
		await f.fire("turn_start", {}, makeCtx());
		branch.push({ type: "message", message: { role: "assistant", content: [{ type: "toolCall", id: "t2", name: "read", arguments: {} }] } });
		branch.push({ type: "message", message: tr });
		await f.fire("turn_end", { toolResults: [tr] }, makeCtx());
		branch.push({ type: "custom_message", customType: "deckhand-notes", content: "session note reminder", display: true });
		branch.push({ type: "compaction", id: "cmp-2b", summary: "sum2b", firstKeptEntryId: "e1b", tokensBefore: 210 });
		pendingMessages = false;
		await f.fire("session_compact", { reason: "threshold", willRetry: false, compactionEntry: { id: "cmp-2b" } }, makeCtx());
		assert.equal(f.sent.length, 3, "mid-run compaction with custom_message last still restates");
		assert.deepEqual(f.sent[2].options, { triggerTurn: true, deliverAs: "steer" }, "mid-run compaction with custom_message flushed at turn_end still steers");

		// 4. Fix 1(c): Mid-run compaction between turns with pendingMessages=true (user steer/follow-up waiting) -> triggerTurn: false!
		await f.fire("turn_start", {}, makeCtx());
		branch.push({ type: "message", message: { role: "assistant", content: [{ type: "toolCall", id: "t3", name: "read", arguments: {} }] } });
		branch.push({ type: "message", message: tr });
		await f.fire("turn_end", { toolResults: [tr] }, makeCtx());
		branch.push({ type: "compaction", id: "cmp-2c", summary: "sum2c", firstKeptEntryId: "e1c", tokensBefore: 220 });
		pendingMessages = true;
		await f.fire("session_compact", { reason: "threshold", willRetry: false, compactionEntry: { id: "cmp-2c" } }, makeCtx());
		assert.equal(f.sent.length, 4);
		assert.deepEqual(f.sent[3].options, { triggerTurn: false }, "mid-run compaction with pending message must not steer");

		// 5. Virtual-model prepareRequest compaction (after turn_start cleared betweenTurns) -> triggerTurn: false
		pendingMessages = false;
		await f.fire("turn_start", {}, makeCtx());
		branch.push({ type: "compaction", id: "cmp-2d", summary: "sum2d", firstKeptEntryId: "e1d", tokensBefore: 230 });
		await f.fire("session_compact", { reason: "threshold", willRetry: false, compactionEntry: { id: "cmp-2d" } }, makeCtx());
		assert.equal(f.sent.length, 5);
		assert.deepEqual(f.sent[4].options, { triggerTurn: false }, "compaction after turn_start uses triggerTurn: false");

		// 6. Fix 1(b): Post-run compaction after agent_end whose last entry is a toolResult (terminating tool batch) -> triggerTurn: false!
		branch.push({ type: "message", message: { role: "assistant", content: [{ type: "toolCall", id: "t4", name: "terminate_tool", arguments: {} }] } });
		branch.push({ type: "message", message: tr });
		await f.fire("turn_end", { toolResults: [tr] }, makeCtx());
		await f.fire("agent_end", {}, makeCtx());
		branch.push({ type: "compaction", id: "cmp-2e", summary: "sum2e", firstKeptEntryId: "e1e", tokensBefore: 240 });
		pendingMessages = false;
		await f.fire("session_compact", { reason: "threshold", willRetry: false, compactionEntry: { id: "cmp-2e" } }, makeCtx());
		assert.equal(f.sent.length, 6);
		assert.deepEqual(f.sent[5].options, { triggerTurn: false }, "post-run compaction after terminating tool batch must not steer");

		// 7. Fix 1(a): Post-run compaction after agent_end with pendingMessages=true (follow-up queued during compaction) -> triggerTurn: false!
		branch.push({ type: "message", message: { role: "assistant", content: [{ type: "text", text: "all done for now" }] } });
		await f.fire("turn_end", { toolResults: [] }, makeCtx());
		await f.fire("agent_end", {}, makeCtx());
		branch.push({ type: "compaction", id: "cmp-4a", summary: "sum4a", firstKeptEntryId: "e3a", tokensBefore: 350 });
		pendingMessages = true;
		await f.fire("session_compact", { reason: "threshold", willRetry: false, compactionEntry: { id: "cmp-4a" } }, makeCtx());
		assert.equal(f.sent.length, 7);
		assert.deepEqual(f.sent[6].options, { triggerTurn: false }, "post-run compaction with queued follow-up must not steer ahead of user message");

		// 8. Overflow recovery after agent_end (willRetry: true) -> delivers as steer into the retried call
		pendingMessages = false;
		branch.push({ type: "message", message: { role: "assistant", content: [{ type: "text", text: "err" }] } });
		await f.fire("turn_end", { toolResults: [] }, makeCtx());
		await f.fire("agent_end", {}, makeCtx());
		branch.push({ type: "compaction", id: "cmp-3", summary: "sum3", firstKeptEntryId: "e2", tokensBefore: 300 });
		await f.fire("session_compact", { reason: "overflow", willRetry: true, compactionEntry: { id: "cmp-3" } }, makeCtx());
		assert.equal(f.sent.length, 8);
		assert.deepEqual(f.sent[7].options, { triggerTurn: true, deliverAs: "steer" });

		// 9. Post-run threshold compaction after a final assistant message with no pending messages -> triggerTurn: false (no extra LLM call!)
		branch.push({ type: "message", message: { role: "assistant", content: [{ type: "text", text: "all done for now" }] } });
		await f.fire("turn_end", { toolResults: [] }, makeCtx());
		await f.fire("agent_end", {}, makeCtx());
		branch.push({ type: "compaction", id: "cmp-4", summary: "sum4", firstKeptEntryId: "e3", tokensBefore: 400 });
		pendingMessages = false;
		await f.fire("session_compact", { reason: "threshold", willRetry: false, compactionEntry: { id: "cmp-4" } }, makeCtx());
		assert.equal(f.sent.length, 9);
		assert.deepEqual(f.sent[8].options, { triggerTurn: false }, "post-run threshold compaction must not start an extra model call");

		// Pre-prompt compaction followed immediately by before_agent_start (before _pendingCustomMessages flushes) -> no duplicate!
		const basRes = await f.fire("before_agent_start", { messageType: "user", prompt: "go" }, makeCtx());
		assert.equal(basRes.find((r) => r?.message), undefined, "before_agent_start does not duplicate a compaction restatement still waiting to flush");

		// No open todos -> sends nothing on compaction
		branch.push(stateEntry([{ id: 1, subject: "Done", status: "completed" }]));
		branch.push({ type: "compaction", id: "cmp-5", summary: "sum5", firstKeptEntryId: "e4", tokensBefore: 500 });
		await f.fire("session_compact", { reason: "manual", willRetry: false, compactionEntry: { id: "cmp-5" } }, makeCtx());
		assert.equal(f.sent.length, 9, "no restatement when all todos are completed");

		await f.fire("session_shutdown");
	});
});

test("panels todo restatement: before_agent_start handles 40-turn staleness, /tree, resume/reload, no per-turn spam, and no consecutive duplicates", async () => {
	const tasks = [{ id: 1, subject: "Build feature", status: "in_progress" }];
	const branch: any[] = [];
	const f = fakePi([{ name: "todo", path: "/ext/rpiv-todo/index.ts" }]);
	const makeCtx = () => f.ctx({ sessionManager: { getBranch: () => branch, getSessionId: () => "s2", getSessionFile: () => "" } });

	await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t" }, async () => {
		const { default: panels } = await import("../extensions/panels/index.ts");
		panels(f.pi);
		await f.fire("session_start", { reason: "startup" }, makeCtx());

		// Turn 1: agent creates todo -> tool_result updates state
		branch.push({ type: "message", message: { role: "user", content: "start" } });
		branch.push({ type: "message", message: { role: "assistant", content: [{ type: "toolCall", id: "t1", name: "todo", arguments: {} }] } });
		branch.push({ type: "message", message: { role: "toolResult", toolName: "todo", isError: false, details: { action: "create", params: {}, tasks, nextId: 2 } } });
		await f.fire("tool_result", { toolName: "todo", isError: false, details: { action: "create", params: {}, tasks, nextId: 2 } }, makeCtx());

		// Turns 2..39: no per-turn restatement!
		for (let i = 0; i < 39; i++) {
			branch.push({ type: "message", message: { role: "assistant", content: [{ type: "text", text: `step ${i}` }] } });
		}
		let out = await f.fire("before_agent_start", { messageType: "user", prompt: "keep going" }, makeCtx());
		assert.equal(out.find((r) => r?.message), undefined, "under 40 assistant messages: no restatement");

		// Turn 40: staleness window reached -> restates once with "a long stretch"
		branch.push({ type: "message", message: { role: "assistant", content: [{ type: "text", text: "step 39" }] } });
		out = await f.fire("before_agent_start", { messageType: "user", prompt: "keep going" }, makeCtx());
		const msg = out.find((r) => r?.message)?.message;
		assert.ok(msg, "40 assistant messages reached: restates");
		assert.equal(msg.customType, "deckhand-todos");
		assert.equal(msg.display, true);
		assert.match(msg.content, /restated after a long stretch/);

		// Persist it on branch -> next before_agent_start does not repeat
		branch.push({ type: "custom_message", customType: "deckhand-todos", content: msg.content, display: true, details: msg.details });
		out = await f.fire("before_agent_start", { messageType: "user", prompt: "next" }, makeCtx());
		assert.equal(out.find((r) => r?.message), undefined, "not repeated immediately");

		// /tree jump (even without branch_summary) -> next before_agent_start restates with "resume"
		branch.splice(0, branch.length, { type: "custom", customType: "rpiv-todo-state", data: { tasks, nextId: 2 } }, { type: "message", message: { role: "assistant", content: [{ type: "text", text: "old branch" }] } });
		await f.fire("session_tree", {}, makeCtx());
		out = await f.fire("before_agent_start", { messageType: "user", prompt: "from tree" }, makeCtx());
		const treeMsg = out.find((r) => r?.message)?.message;
		assert.ok(treeMsg, "restates after /tree");
		assert.match(treeMsg.content, /restated after resume/);

		// Persisted on branch -> another /tree to a node ending in the exact same deckhand-todos does not emit a consecutive duplicate
		branch.push({ type: "custom_message", customType: "deckhand-todos", content: treeMsg.content, display: true, details: treeMsg.details });
		await f.fire("session_tree", {}, makeCtx());
		out = await f.fire("before_agent_start", { messageType: "user", prompt: "same tail" }, makeCtx());
		assert.equal(out.find((r) => r?.message), undefined, "never twice in a row with identical content and nothing in between");

		await f.fire("session_shutdown");
	});

	// Resume/restart into a session with pre-existing open todos (no deckhand-todos on branch) -> restates on first run
	const resumeBranch: any[] = [
		{ type: "custom", customType: "rpiv-todo-state", data: { tasks, nextId: 2 } },
		{ type: "message", message: { role: "user", content: "earlier" } },
		{ type: "message", message: { role: "assistant", content: [{ type: "text", text: "reply" }] } },
	];
	const f2 = fakePi([{ name: "todo", path: "/ext/rpiv-todo/index.ts" }]);
	const ctx2 = () => f2.ctx({ sessionManager: { getBranch: () => resumeBranch, getSessionId: () => "s3", getSessionFile: () => "" } });
	await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t" }, async () => {
		const { default: panels } = await import("../extensions/panels/index.ts");
		panels(f2.pi);
		await f2.fire("session_start", { reason: "resume" }, ctx2());
		const out = await f2.fire("before_agent_start", { messageType: "user", prompt: "continue" }, ctx2());
		const msg = out.find((r) => r?.message)?.message;
		assert.ok(msg, "resumed session with pre-existing open todos restates on first run");
		assert.match(msg.content, /restated after resume/);
		await f2.fire("session_shutdown");
	});
});

test("panels todo restatement: inert without todo tool, outside Deckhand, non-TUI, PI_SUBAGENT_CHILD=1, PI_KIT_READONLY=1; still active when panels:todos is claimed", async () => {
	const tasks = [{ id: 1, subject: "Work", status: "in_progress" }];
	const branch: any[] = [
		{ type: "custom", customType: "rpiv-todo-state", data: { tasks, nextId: 2 } },
		{ type: "compaction", id: "c1", summary: "s", firstKeptEntryId: "e0", tokensBefore: 100 },
	];

	// 1. todo tool not loaded
	const noTool = fakePi([]);
	await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t" }, async () => {
		const { default: panels } = await import("../extensions/panels/index.ts");
		panels(noTool.pi);
		const c = noTool.ctx({ sessionManager: { getBranch: () => branch, getSessionId: () => "s", getSessionFile: () => "" } });
		await noTool.fire("session_start", { reason: "startup" }, c);
		await noTool.fire("session_compact", { reason: "manual", compactionEntry: { id: "c1" } }, c);
		const out = await noTool.fire("before_agent_start", { messageType: "user", prompt: "hi" }, c);
		assert.equal(noTool.sent.length, 0);
		assert.equal(out.find((r) => r?.message), undefined);
		await noTool.fire("session_shutdown");
	});

	// 2. outside Deckhand
	const outside = fakePi([{ name: "todo", path: "/ext/todo.ts" }]);
	await withEnv({}, async () => {
		const { default: panels } = await import("../extensions/panels/index.ts");
		panels(outside.pi);
		const c = outside.ctx({ sessionManager: { getBranch: () => branch, getSessionId: () => "s", getSessionFile: () => "" } });
		await outside.fire("session_start", { reason: "startup" }, c);
		await outside.fire("session_compact", { reason: "manual", compactionEntry: { id: "c1" } }, c);
		assert.equal(outside.sent.length, 0);
	});

	// 3. non-TUI mode (print / json / rpc)
	for (const mode of ["print", "json", "rpc"]) {
		const headless = fakePi([{ name: "todo", path: "/ext/todo.ts" }]);
		await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t" }, async () => {
			const { default: panels } = await import("../extensions/panels/index.ts");
			panels(headless.pi);
			const c = headless.ctx({ mode, sessionManager: { getBranch: () => branch, getSessionId: () => "s", getSessionFile: () => "" } });
			await headless.fire("session_start", { reason: "startup" }, c);
			await headless.fire("session_compact", { reason: "manual", compactionEntry: { id: "c1" } }, c);
			assert.equal(headless.sent.length, 0, `inert in ${mode} mode`);
		});
	}

	// 4. PI_SUBAGENT_CHILD=1 and PI_KIT_READONLY=1
	for (const extra of [SUBAGENT_CHILD, { PI_KIT_READONLY: "1" }] as const) {
		const guarded = fakePi([{ name: "todo", path: "/ext/todo.ts" }]);
		await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t", ...extra }, async () => {
			const { default: panels } = await import("../extensions/panels/index.ts");
			panels(guarded.pi);
			const c = guarded.ctx({ sessionManager: { getBranch: () => branch, getSessionId: () => "s", getSessionFile: () => "" } });
			await guarded.fire("session_start", { reason: "startup" }, c);
			await guarded.fire("session_compact", { reason: "manual", compactionEntry: { id: "c1" } }, c);
			const out = await guarded.fire("before_agent_start", { messageType: "user", prompt: "hi" }, c);
			assert.equal(guarded.sent.length, 0, JSON.stringify(extra));
			assert.equal(out.find((r) => r?.message), undefined, JSON.stringify(extra));
			await guarded.fire("session_shutdown");
		});
	}

	// 5. Claiming panels:todos does NOT disable todo context restatement
	const claimed = fakePi([{ name: "todo", path: "/ext/todo.ts" }]);
	claimed.pi.events.on(CAPS_QUERY, () => claimed.pi.events.emit(CAPS_CLAIM, { capability: "panels:todos", owner: "other-ui", version: "1" }));
	await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t" }, async () => {
		const { default: panels } = await import("../extensions/panels/index.ts");
		panels(claimed.pi);
		const c = claimed.ctx({ sessionManager: { getBranch: () => branch, getSessionId: () => "s", getSessionFile: () => "" } });
		await claimed.fire("session_start", { reason: "startup" }, c);
		await claimed.fire("session_compact", { reason: "manual", compactionEntry: { id: "c1" } }, c);
		assert.equal(claimed.sent.length, 1, "panel claim does not suppress model context restatement");
		await claimed.fire("session_shutdown");
	});
});

test("panels todo restatement: one-line message renderer collapses to summary and expands via pi default, and AGY_COMPACTED_EVENT triggers restatement", async () => {
	const tasks = [
		{ id: 1, subject: "First", status: "in_progress" },
		{ id: 2, subject: "Second", status: "pending" },
	];
	const branch: any[] = [{ type: "custom", customType: "rpiv-todo-state", data: { tasks, nextId: 3 } }];
	const f = fakePi([{ name: "todo", path: "/ext/todo.ts" }]);
	const c = f.ctx({ sessionManager: { getBranch: () => branch, getSessionId: () => "s", getSessionFile: () => "" } });

	await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t" }, async () => {
		const { default: panels } = await import("../extensions/panels/index.ts");
		panels(f.pi);
		await f.fire("session_start", { reason: "startup" }, c);

		const renderer = f.renderers.get("deckhand-todos");
		assert.equal(typeof renderer, "function", "registers deckhand-todos message renderer");

		// Emit Antigravity compaction event -> restates with triggerTurn: false
		f.pi.events.emit("deckhand:antigravity:compacted", { sessionId: "s" });
		assert.equal(f.sent.length, 1, "Antigravity compaction event triggers restatement");
		assert.equal(f.sent[0].message.customType, "deckhand-todos");
		assert.deepEqual(f.sent[0].options, { triggerTurn: false });

		const msg = f.sent[0].message;
		// Collapsed: one line; never wider than width across 0, 1, 10, 20, 30, 80 (with or without hint)
		for (const withHint of [true, false]) {
			const collapsed = renderer(
				msg,
				{ expanded: false, outputPad: 2, ...(withHint ? { keyHint: () => "ctrl+o to expand" } : {}) },
				{ fg: (_role: string, t: string) => t },
			);
			assert.ok(collapsed);
			for (const w of [0, 1, 10, 20, 30, 80]) {
				const lines = collapsed.render(w);
				assert.equal(lines.length, 1);
				assert.ok(lines[0].length <= w, `panels renderer (hint=${withHint}) at width ${w}: got length ${lines[0].length} (${JSON.stringify(lines[0])})`);
			}
			if (withHint) {
				assert.match(collapsed.render(80)[0], /^  Deckhand restated 2 open todos to the agent \(ctrl\+o to expand\)$/);
			}
		}
		// Expanded: returns undefined so pi draws the full message
		assert.equal(renderer(msg, { expanded: true, outputPad: 0 }, { fg: (_r: string, t: string) => t }), undefined);

		// Fix 5: deferred AGY_COMPACTED_EVENT (pi may emit session_compact) does not send immediately,
		// catches up at before_agent_start if pi never emitted session_compact, and does not double up if pi did
		branch.push({ type: "custom_message", customType: "deckhand-todos", content: msg.content, display: true, details: msg.details });
		branch.push({ type: "message", message: { role: "assistant", content: [{ type: "text", text: "after compact" }] } });
		await f.fire("turn_end", { toolResults: [] }, c);
		await f.fire("agent_end", {}, c);
		f.pi.events.emit("deckhand:antigravity:compacted", { sessionId: "s", deferred: true });
		assert.equal(f.sent.length, 1, "deferred AGY_COMPACTED_EVENT waits for pi's session_compact instead of sending immediately");
		const caughtUp = await f.fire("before_agent_start", { messageType: "user", prompt: "next" }, c);
		const caughtMsg = caughtUp.find((r) => r?.message)?.message;
		assert.ok(caughtMsg, "before_agent_start restates when pi did not emit session_compact after deferred agy compaction");
		assert.match(caughtMsg.content, /restated after compaction/);

		// When pi DOES emit session_compact after a deferred AGY_COMPACTED_EVENT, restate once (no double at before_agent_start)
		branch.push({ type: "custom_message", customType: "deckhand-todos", content: caughtMsg.content, display: true, details: caughtMsg.details });
		branch.push({ type: "message", message: { role: "assistant", content: [{ type: "text", text: "more work" }] } });
		await f.fire("turn_end", { toolResults: [] }, c);
		await f.fire("agent_end", {}, c);
		f.pi.events.emit("deckhand:antigravity:compacted", { sessionId: "s", deferred: true });
		assert.equal(f.sent.length, 1, "still deferred until session_compact");
		branch.push({ type: "compaction", id: "c-agy-pi", summary: "agy compacted", firstKeptEntryId: "e0", tokensBefore: 400 });
		await f.fire("session_compact", { reason: "threshold", willRetry: false, compactionEntry: { id: "c-agy-pi" } }, c);
		assert.equal(f.sent.length, 2, "session_compact restates once");
		branch.push({ type: "custom_message", customType: "deckhand-todos", content: f.sent[1].message.content, display: true, details: f.sent[1].message.details });
		const noDouble = await f.fire("before_agent_start", { messageType: "user", prompt: "next 2" }, c);
		assert.equal(noDouble.find((r) => r?.message), undefined, "before_agent_start does not double up after session_compact");

		await f.fire("session_shutdown");
		// After session_shutdown, neither AGY_COMPACTED_EVENT nor session_compact sends to a closed session
		f.pi.events.emit("deckhand:antigravity:compacted", { sessionId: "s" });
		await f.fire("session_compact", { reason: "manual", compactionEntry: { id: "c-after-shutdown" } }, c);
		assert.equal(f.sent.length, 2, "no restatement is sent after session_shutdown");
	});
});

test("panels todo restatement (N1): extension steer event suppresses between-turns steer, clears on turn_start without leaking, and leaves willRetry unchanged", async () => {
	const tasks = [{ id: 1, subject: "Finish feature", status: "in_progress" }];
	const branch: any[] = [{ type: "custom", customType: "rpiv-todo-state", data: { tasks, nextId: 2 } }];
	const f = fakePi([{ name: "todo", path: "/ext/todo.ts" }]);
	const tr = { role: "toolResult", toolCallId: "t1", toolName: "bash", content: [{ type: "text", text: "ok" }] };
	const makeCtx = () =>
		f.ctx({
			hasPendingMessages: () => false,
			sessionManager: { getBranch: () => branch, getSessionId: () => "s-n1", getSessionFile: () => "" },
		});

	await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t" }, async () => {
		const { default: panels } = await import("../extensions/panels/index.ts");
		panels(f.pi);
		await f.fire("session_start", { reason: "startup" }, makeCtx());

		// Turn 1: tool_result -> extension announces a steer (e.g. memory nudge) -> turn_end -> session_compact => triggerTurn: false
		await f.fire("agent_start", {}, makeCtx());
		await f.fire("turn_start", {}, makeCtx());
		await f.fire("tool_result", { toolName: "bash", isError: true, input: { command: "test" }, content: [{ type: "text", text: "err" }] }, makeCtx());
		f.pi.events.emit("deckhand:extension:steer", { source: "memory" });
		branch.push({ type: "message", message: tr });
		await f.fire("turn_end", { toolResults: [tr] }, makeCtx());
		branch.push({ type: "compaction", id: "n1-cmp-1", summary: "s1", firstKeptEntryId: "e0", tokensBefore: 100 });
		await f.fire("session_compact", { reason: "threshold", willRetry: false, compactionEntry: { id: "n1-cmp-1" } }, makeCtx());
		assert.equal(f.sent.length, 1);
		assert.deepEqual(f.sent[0].options, { triggerTurn: false }, "extension steer event suppresses between-turns steer");

		// Turn 2: turn_start clears the flag -> no steer event -> turn_end -> session_compact => steers (flag did not leak)
		await f.fire("turn_start", {}, makeCtx());
		branch.push({ type: "message", message: tr });
		await f.fire("turn_end", { toolResults: [tr] }, makeCtx());
		branch.push({ type: "compaction", id: "n1-cmp-2", summary: "s2", firstKeptEntryId: "e1", tokensBefore: 200 });
		await f.fire("session_compact", { reason: "threshold", willRetry: false, compactionEntry: { id: "n1-cmp-2" } }, makeCtx());
		assert.equal(f.sent.length, 2);
		assert.deepEqual(f.sent[1].options, { triggerTurn: true, deliverAs: "steer" }, "without steer event on next turn, between-turns compaction still steers");

		// Overflow recovery (willRetry: true) stays a steer even if an extension steer was announced earlier
		await f.fire("turn_start", {}, makeCtx());
		f.pi.events.emit("deckhand:extension:steer", { source: "memory" });
		await f.fire("turn_end", { toolResults: [] }, makeCtx());
		await f.fire("agent_end", {}, makeCtx());
		branch.push({ type: "compaction", id: "n1-cmp-3", summary: "s3", firstKeptEntryId: "e2", tokensBefore: 300 });
		await f.fire("session_compact", { reason: "overflow", willRetry: true, compactionEntry: { id: "n1-cmp-3" } }, makeCtx());
		assert.equal(f.sent.length, 3);
		assert.deepEqual(f.sent[2].options, { triggerTurn: true, deliverAs: "steer" }, "willRetry remains a steer");

		await f.fire("session_shutdown");
	});
});

test("panels todo restatement (N3): deferred Antigravity flag is cleared by unfiltered todo list and reset by /tree, session_start, and session_shutdown", async () => {
	const tasks = [{ id: 1, subject: "Keep tracking", status: "in_progress" }];
	const makeBranch = () => [
		{ type: "custom", customType: "rpiv-todo-state", data: { tasks, nextId: 2 } },
		{ type: "message", message: { role: "toolResult", toolName: "todo", isError: false, details: { action: "list", params: {}, tasks, nextId: 2 } } },
		{ type: "message", message: { role: "assistant", content: [{ type: "text", text: "working" }] } },
	];
	const f = fakePi([{ name: "todo", path: "/ext/todo.ts" }]);
	let branch: any[] = makeBranch();
	const makeCtx = () => f.ctx({ sessionManager: { getBranch: () => branch, getSessionId: () => "s-n3", getSessionFile: () => "" } });

	await withEnv({ DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t" }, async () => {
		const { default: panels } = await import("../extensions/panels/index.ts");
		panels(f.pi);
		await f.fire("session_start", { reason: "startup" }, makeCtx());

		// 1. Filtered todo list does NOT clear deferred agy flag; unfiltered todo list DOES clear it
		f.pi.events.emit("deckhand:antigravity:compacted", { sessionId: "s-n3", deferred: true });
		await f.fire("tool_result", { toolName: "todo", isError: false, details: { action: "list", params: { status: "pending" }, tasks, nextId: 2 } }, makeCtx());
		const afterFiltered = await f.fire("before_agent_start", { messageType: "user", prompt: "go" }, makeCtx());
		assert.match(afterFiltered.find((r) => r?.message)?.message?.content ?? "", /restated after compaction/, "filtered todo list does not clear deferred agy flag");

		f.pi.events.emit("deckhand:antigravity:compacted", { sessionId: "s-n3", deferred: true });
		await f.fire("tool_result", { toolName: "todo", isError: false, details: { action: "list", params: {}, tasks, nextId: 2 } }, makeCtx());
		const afterUnfiltered = await f.fire("before_agent_start", { messageType: "user", prompt: "go" }, makeCtx());
		assert.equal(afterUnfiltered.find((r) => r?.message), undefined, "unfiltered todo list clears deferred agy flag");

		// 2. /tree resets deferred agy flag (new branch gets resume reason, not compaction, and no compaction carry-over when cleared)
		f.pi.events.emit("deckhand:antigravity:compacted", { sessionId: "s-n3", deferred: true });
		branch = [{ type: "custom", customType: "rpiv-todo-state", data: { tasks, nextId: 2 } }];
		await f.fire("session_tree", {}, makeCtx());
		const afterTree = await f.fire("before_agent_start", { messageType: "user", prompt: "on branch" }, makeCtx());
		assert.match(afterTree.find((r) => r?.message)?.message?.content ?? "", /restated after resume/, "/tree resets deferred agy compaction flag");

		// 3. session_start resets deferred agy flag (fresh session with already-listed todos does not restate)
		branch = makeBranch();
		f.pi.events.emit("deckhand:antigravity:compacted", { sessionId: "s-n3", deferred: true });
		await f.fire("session_start", { reason: "resume" }, makeCtx());
		const afterRestart = await f.fire("before_agent_start", { messageType: "user", prompt: "restarted" }, makeCtx());
		assert.equal(afterRestart.find((r) => r?.message), undefined, "session_start resets deferred agy flag");

		// 4. session_shutdown resets deferred agy flag and blocks restatement afterwards
		f.pi.events.emit("deckhand:antigravity:compacted", { sessionId: "s-n3", deferred: true });
		await f.fire("session_shutdown");
		const afterShutdown = await f.fire("before_agent_start", { messageType: "user", prompt: "after shutdown" }, makeCtx());
		assert.equal(afterShutdown.find((r) => r?.message), undefined, "session_shutdown resets deferred agy flag");
	});
});

test("notes: a pi a subagent child starts (the child marks inherited, the runner's pid not its own) reminds as any pi; the runner's own children get no reminder", async () => {
	const saved = process.env.PI_KIT_NOTES_REMIND_PERCENT;
	delete process.env.PI_KIT_NOTES_REMIND_PERCENT;
	try {
		for (const [env, reminds] of [
			[{ PI_SUBAGENT_CHILD: "1", PI_SUBAGENT_RUNNER_PID: String(process.pid + 1) }, true],
			[SUBAGENT_CHILD, false],
		] as const) {
			const f = fakePi();
			await withEnv(env, async () => {
				const { default: notes } = await import("../extensions/notes/index.ts");
				notes(f.pi);
				const c = f.ctx({ getContextUsage: () => ({ percent: 80 }) });
				await f.fire("session_start", {}, c);
				await f.fire("turn_end", { toolResults: [{}] }, c);
				await f.fire("turn_start", {}, c);
			});
			assert.deepEqual(f.sent.map((m) => m.message.customType), reminds ? ["deckhand-notes"] : [], JSON.stringify(env));
			assert.equal(f.handlers.size > 0, reminds, `${JSON.stringify(env)}: hooks registered`);
		}
	} finally {
		if (saved !== undefined) process.env.PI_KIT_NOTES_REMIND_PERCENT = saved;
	}
});
