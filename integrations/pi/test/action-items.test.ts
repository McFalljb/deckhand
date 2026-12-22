import { SUBAGENT_CHILD } from "./subagent-env.ts"; // first: a home, temp folder and environment of its own
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { registerHooks } from "node:module";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import {
	ACTION_ITEMS_ANSWER_EVENT,
	ACTION_ITEMS_ANSWER_MSG_TYPE,
	ACTION_ITEMS_ENTRY_TYPE,
	ACTION_ITEMS_EVENT,
	ACTION_ITEMS_OPEN_MAX,
	ACTION_ITEM_OPTIONS_MAX,
	answerNoticeSummary,
	BRIDGE_READY_EVENT,
	BRIDGE_READY_QUERY,
	cleanMultiLine,
	cleanOneLine,
	createItem,
	emptyState,
	formatAnswersMessage,
	markDelivered,
	pendingAnswers,
	recordUserAnswer,
	snapshotState,
	stateFromBranch,
	updateItem,
	wireItems,
	withdrawItem,
} from "../lib/action-items.ts";
import { forgetDeckhandEnv } from "../lib/protocol.ts";

const ANSI_STRIP = /\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g;
function testVisibleWidth(s: string): number {
	const clean = String(s).replace(ANSI_STRIP, "");
	let w = 0;
	for (const ch of clean) {
		const cp = ch.codePointAt(0)!;
		w += cp <= 0x7f || cp === 0x2026 ? 1 : 2;
	}
	return w;
}

const piTuiStub = `
const ANSI = /\\x1b\\[[0-9;?]*[ -/]*[@-~]|\\x1b\\][^\\x07\\x1b]*(?:\\x07|\\x1b\\\\)/g;
export function visibleWidth(s) {
	let w = 0;
	for (const ch of String(s).replace(ANSI, "")) {
		const cp = ch.codePointAt(0);
		w += cp <= 0x7f || cp === 0x2026 ? 1 : 2;
	}
	return w;
}
export function truncateToWidth(s, max) {
	if (max <= 0) return "";
	const clean = String(s).replace(ANSI, "");
	if (visibleWidth(clean) <= max) return clean;
	if (max === 1) return "…";
	let out = "", w = 0;
	for (const ch of clean) {
		const cw = ch.codePointAt(0) <= 0x7f || ch === "…" ? 1 : 2;
		if (w + cw > max - 1) break;
		out += ch;
		w += cw;
	}
	return out + "…";
}
`;

const stubs: Record<string, string> = {
	typebox: "export const Type = new Proxy({}, { get: () => (...a) => ({}) });",
	"@earendil-works/pi-coding-agent": 'export const getAgentDir = () => "/tmp";',
	"@earendil-works/pi-tui": piTuiStub,
};
registerHooks({
	resolve: (spec, ctx, next) =>
		spec in stubs ? { url: `data:text/javascript,${encodeURIComponent(stubs[spec])}`, shortCircuit: true } : next(spec, ctx),
});

const ENV_KEYS = ["DECKHAND_SOCKET", "DECKHAND_TOKEN", "PI_SUBAGENT_CHILD", "PI_SUBAGENT_RUNNER_PID", "PI_KIT_READONLY"] as const;
/** Runs after any already-scheduled `setTimeout(..., 0)` from `scheduleFlush()` in action-items. */
const flushTick = () => new Promise<void>((r) => setTimeout(r, 0));

async function withEnv<T>(env: Partial<Record<(typeof ENV_KEYS)[number], string>>, fn: () => T | Promise<T>): Promise<T> {
	const saved = Object.fromEntries(ENV_KEYS.map((k) => [k, process.env[k]]));
	for (const k of ENV_KEYS) delete process.env[k];
	forgetDeckhandEnv();
	for (const [k, v] of Object.entries(env)) {
		if (v !== undefined) process.env[k] = v;
	}
	try {
		return await fn();
	} finally {
		for (const k of ENV_KEYS) {
			if (saved[k] === undefined) delete process.env[k];
			else process.env[k] = saved[k];
		}
		forgetDeckhandEnv();
	}
}

function makeFakePi(opts: {
	mode?: string;
	idle?: boolean;
	sessionId?: string;
	branch?: any[];
	existingTools?: string[];
} = {}) {
	const handlers = new Map<string, ((...args: any[]) => any)[]>();
	const bus = new Map<string, ((...args: any[]) => any)[]>();
	const tools = new Map<string, any>();
	const renderers = new Map<string, any>();
	const branch: any[] = [...(opts.branch ?? [])];
	const sentMessages: { msg: any; opts: any }[] = [];
	const published: any[][] = [];
	let idle = opts.idle ?? true;
	let sessionId = opts.sessionId ?? "sess-1";

	const pi: any = {
		events: {
			on(name: string, fn: (...args: any[]) => any) {
				const list = bus.get(name) ?? [];
				list.push(fn);
				bus.set(name, list);
				return () => {
					const i = list.indexOf(fn);
					if (i >= 0) list.splice(i, 1);
				};
			},
			emit(name: string, payload: unknown) {
				for (const fn of [...(bus.get(name) ?? [])]) fn(payload);
			},
		},
		on(name: string, fn: (...args: any[]) => any) {
			const list = handlers.get(name) ?? [];
			list.push(fn);
			handlers.set(name, list);
		},
		registerTool(def: any) {
			tools.set(def.name, def);
		},
		getAllTools() {
			return (opts.existingTools ?? []).map((name) => ({ name, sourceInfo: { path: "/user/ext.ts" } }));
		},
		appendEntry(customType: string, data: unknown) {
			branch.push({ type: "custom", customType, data });
		},
		sendMessage(msg: any, sendOpts: any) {
			sentMessages.push({ msg, opts: sendOpts });
		},
		registerMessageRenderer(customType: string, renderer: any) {
			renderers.set(customType, renderer);
		},
	};

	const ctx: any = {
		mode: opts.mode ?? "tui",
		cwd: "/tmp/proj",
		isIdle: () => idle,
		sessionManager: {
			getSessionId: () => sessionId,
			getBranch: () => branch,
		},
	};

	pi.events.on(ACTION_ITEMS_EVENT, (items: any[]) => {
		published.push(items);
	});

	async function emitHook(name: string, event: any = {}) {
		const results: any[] = [];
		for (const fn of handlers.get(name) ?? []) results.push(await fn(event, ctx));
		return results;
	}

	return {
		pi,
		ctx,
		tools,
		renderers,
		branch,
		sentMessages,
		published,
		emitHook,
		setIdle: (v: boolean) => {
			idle = v;
		},
		setSessionId: (id: string) => {
			sessionId = id;
		},
		deliverStarted(msg: any) {
			branch.push({ type: "custom_message", customType: msg.customType, details: msg.details, content: msg.content });
			return emitHook("message_start", { message: msg });
		},
	};
}

test("lib: CRUD, validation, bounds, and sanitization", () => {
	const st = emptyState();

	// Create open item with bidi/control chars
	const c1 = createItem(st, {
		title: "Pick\nname\u202e\x07",
		context: "Line 1\r\nLine\u202e 2\tindented",
		default_plan: "Using\ndefault",
	});
	assert.equal(c1.error, undefined);
	assert.equal(c1.item!.id, "ai-1");
	assert.equal(c1.item!.mode, "open");
	assert.equal(c1.item!.title, "Pick name");
	assert.equal(c1.item!.context, "Line 1\nLine 2\tindented");
	assert.equal(c1.item!.default_plan, "Using default");
	assert.equal(c1.item!.allow_free_text, true);

	// Create single choice (mode inferred from options)
	const c2 = createItem(st, {
		title: "Cache store",
		options: [
			{ label: "Redis", description: "Shared" },
			{ label: "Memory" },
		],
		allow_free_text: false,
	});
	assert.equal(c2.error, undefined);
	assert.equal(c2.item!.id, "ai-2");
	assert.equal(c2.item!.mode, "single");
	assert.equal(c2.item!.allow_free_text, false);

	// Validation errors
	assert.ok(createItem(st, { title: "   " }).error);
	assert.ok(createItem(st, { title: "Bad", mode: "open", options: [{ label: "A" }] }).error);
	assert.ok(createItem(st, { title: "Bad", mode: "single" }).error);
	assert.ok(
		createItem(st, {
			title: "Too many opts",
			mode: "multi",
			options: Array.from({ length: ACTION_ITEM_OPTIONS_MAX + 1 }, (_, i) => ({ label: `O${i}` })),
		}).error,
	);

	// Update open item
	const u1 = updateItem(st, { id: "ai-1", title: "Pick CLI name" });
	assert.equal(u1.error, undefined);
	assert.equal(u1.item!.title, "Pick CLI name");

	// Record answer on ai-2 (allow_free_text=false refuses note, accepts option)
	assert.ok(recordUserAnswer(st, { item_id: "ai-2", selected: [0], text: "note" }).error);
	assert.ok(recordUserAnswer(st, { item_id: "ai-2", selected: [0, 1] }).error);
	const a2 = recordUserAnswer(st, { item_id: "ai-2", selected: [0] });
	assert.equal(a2.error, undefined);
	assert.equal(a2.item!.status, "answered_pending");

	// Agent cannot update or withdraw an answered_pending item
	assert.match(updateItem(st, { id: "ai-2", title: "Overwrite" }).error ?? "", /already answered/);
	assert.match(withdrawItem(st, "ai-2").error ?? "", /already answered/);

	// Withdraw open item
	const w1 = withdrawItem(st, "ai-1");
	assert.equal(w1.error, undefined);
	assert.equal(w1.item!.status, "withdrawn");
	assert.equal(wireItems(st).length, 1);
	assert.equal(wireItems(st)[0].id, "ai-2");

	// Enforce max 20 active (open + answered_pending) items: ai-2 is already answered_pending (1),
	// so 19 more open items succeed and the 20th create (21st active item) is refused.
	for (let i = 0; i < ACTION_ITEMS_OPEN_MAX - 1; i++) {
		assert.equal(createItem(st, { title: `Item ${i}` }).error, undefined);
	}
	assert.equal(wireItems(st).length, ACTION_ITEMS_OPEN_MAX);
	assert.match(createItem(st, { title: "Overflow" }).error ?? "", /at most 20/);
	assert.equal(wireItems(st).length, ACTION_ITEMS_OPEN_MAX);
});

test("lib: formatting quotes agent-written fields as data, labels revised answers, keeps user text plain", () => {
	const st = emptyState();
	createItem(st, {
		title: "Choose strategy",
		mode: "multi",
		options: [{ label: "Alpha" }, { label: "Beta" }, { label: "Gamma" }],
	});
	createItem(st, {
		title: "Deployment note",
		mode: "open",
	});
	recordUserAnswer(st, { item_id: "ai-1", selected: [0], text: "first draft" });
	recordUserAnswer(st, { item_id: "ai-1", selected: [2, 0], text: "Prefer incremental rollout." });
	recordUserAnswer(st, { item_id: "ai-2", text: "Line A\nLine B" });

	const text = formatAnswersMessage(pendingAnswers(st));
	assert.match(text, /^\[Action items answered \(2\)\]/);
	assert.ok(text.includes('- ai-1: "Choose strategy" (revised answer)'));
	assert.ok(text.includes('Selected: "Gamma", "Alpha"'));
	assert.ok(text.includes("Note: Prefer incremental rollout."));
	assert.ok(text.includes('- ai-2: "Deployment note"'));
	assert.ok(!text.includes('- ai-2: "Deployment note" (revised answer)'));
	assert.ok(text.includes("Answer:\n    Line A\n    Line B"));
	assert.ok(text.endsWith("Continue with these answers; update or drop any plan that depended on them."));
});

test("lib: branch replay reconciles delivered answers and prevents duplicates", () => {
	const st = emptyState();
	createItem(st, { title: "Q1" });
	createItem(st, { title: "Q2" });
	recordUserAnswer(st, { item_id: "ai-1", text: "first answer" });
	recordUserAnswer(st, { item_id: "ai-2", text: "second answer" });

	// Simulate crash after ai-1's answer message was written to branch, before snapshot updated
	const branch = [
		{ type: "custom", customType: ACTION_ITEMS_ENTRY_TYPE, data: JSON.parse(JSON.stringify(st)) },
		{
			type: "custom_message",
			customType: ACTION_ITEMS_ANSWER_MSG_TYPE,
			details: { batchId: "b1", delivered: [{ id: "ai-1", answerRev: 1 }] },
		},
	];

	const replayed = stateFromBranch(branch);
	const r1 = replayed.items.find((it) => it.id === "ai-1")!;
	const r2 = replayed.items.find((it) => it.id === "ai-2")!;
	assert.equal(r1.status, "answered", "already-delivered answer reconciled to answered");
	assert.equal(r2.status, "answered_pending", "undelivered answer preserved as answered_pending");
	assert.equal(markDelivered(replayed, [{ id: "ai-2", answerRev: 1 }]), 1);
	assert.equal(pendingAnswers(replayed).length, 0);
});

test("extension: does not register at load time, nor in child/readonly/headless/outside-deckhand", async () => {
	const mod = (await import("../extensions/action-items/index.ts")).default;

	// Never registers at load time
	await withEnv({ DECKHAND_SOCKET: "/tmp/s.sock", DECKHAND_TOKEN: "tok" }, async () => {
		const f = makeFakePi();
		mod(f.pi);
		assert.equal(f.tools.size, 0, "must not register tool at load time");
	});

	// Inert in PI_SUBAGENT_CHILD=1
	await withEnv({ DECKHAND_SOCKET: "/tmp/s.sock", DECKHAND_TOKEN: "tok", ...SUBAGENT_CHILD }, async () => {
		const f = makeFakePi();
		mod(f.pi);
		await f.emitHook("session_start");
		assert.equal(f.tools.size, 0, "must not register in subagent child");
	});

	// Inert in PI_KIT_READONLY=1
	await withEnv({ DECKHAND_SOCKET: "/tmp/s.sock", DECKHAND_TOKEN: "tok", PI_KIT_READONLY: "1" }, async () => {
		const f = makeFakePi();
		mod(f.pi);
		await f.emitHook("session_start");
		assert.equal(f.tools.size, 0, "must not register in readonly session");
	});

	// Inert in headless mode
	await withEnv({ DECKHAND_SOCKET: "/tmp/s.sock", DECKHAND_TOKEN: "tok" }, async () => {
		const f = makeFakePi({ mode: "rpc" });
		mod(f.pi);
		await f.emitHook("session_start");
		assert.equal(f.tools.size, 0, "must not register outside tui mode");
	});

	// Inert outside Deckhand (no socket/token)
	await withEnv({}, async () => {
		const f = makeFakePi();
		mod(f.pi);
		await f.emitHook("session_start");
		assert.equal(f.tools.size, 0, "must not register without Deckhand env");
	});

	// Steps back if another extension already loaded action_item
	await withEnv({ DECKHAND_SOCKET: "/tmp/s.sock", DECKHAND_TOKEN: "tok" }, async () => {
		const f = makeFakePi({ existingTools: ["action_item"] });
		mod(f.pi);
		await f.emitHook("session_start");
		assert.equal(f.tools.size, 0, "steps back for user's action_item tool");
	});
});

test("extension: queues while working, allows editing pending answer, batches into one followUp at turn end", async () => {
	const mod = (await import("../extensions/action-items/index.ts")).default;

	await withEnv({ DECKHAND_SOCKET: "/tmp/s.sock", DECKHAND_TOKEN: "tok" }, async () => {
		const f = makeFakePi({ idle: false });
		// Bridge answers BRIDGE_READY_QUERY with true
		f.pi.events.on(BRIDGE_READY_QUERY, () => f.pi.events.emit(BRIDGE_READY_EVENT, true));
		mod(f.pi);
		await f.emitHook("session_start");
		assert.ok(f.tools.has("action_item"), "tool registered at session_start");

		const tool = f.tools.get("action_item");
		await tool.execute("tc1", {
			action: "create",
			title: "Choose storage",
			options: [{ label: "SQLite" }, { label: "Postgres" }],
		});
		await tool.execute("tc2", {
			action: "create",
			title: "Flag name",
			mode: "open",
		});

		// User answers both while agent is working; edits ai-1 before turn ends
		const replies: any[] = [];
		f.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, {
			item_id: "ai-1",
			selected: [0],
			text: "initial",
			reply: (r: any) => replies.push(r),
		});
		f.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, {
			item_id: "ai-1",
			selected: [1],
			text: "changed my mind",
			reply: (r: any) => replies.push(r),
		});
		f.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, {
			item_id: "ai-2",
			text: "--dry-run",
			reply: (r: any) => replies.push(r),
		});
		assert.deepEqual(replies, [{ ok: true }, { ok: true }, { ok: true }]);

		await flushTick();
		assert.equal(f.sentMessages.length, 0, "must not interrupt agent while working");

		// Turn ends normally -> agent settles idle -> ONE batched followUp delivered with edited ai-1 + ai-2
		f.setIdle(true);
		await f.emitHook("agent_settled", { aborted: false });
		await flushTick();

		assert.equal(f.sentMessages.length, 1, "multiple answers batched into one message");
		const sent = f.sentMessages[0];
		assert.equal(sent.msg.customType, ACTION_ITEMS_ANSWER_MSG_TYPE);
		assert.equal(sent.opts.triggerTurn, true);
		assert.equal(sent.opts.deliverAs, "followUp");
		assert.ok(sent.msg.content.includes('Selected: "Postgres"'));
		assert.ok(sent.msg.content.includes("(revised answer)"));
		assert.ok(sent.msg.content.includes("Note: changed my mind"));
		assert.ok(!sent.msg.content.includes("initial"), "edited answer replaced initial");
		assert.ok(sent.msg.content.includes("Answer: --dry-run"));

		// A duplicate idle event (resources_discover) before message_start must not double-send
		await f.emitHook("resources_discover");
		await flushTick();
		assert.equal(f.sentMessages.length, 1, "inFlight guard prevents duplicate send");

		// message_start marks items delivered and clears live wire list
		await f.deliverStarted(sent.msg);
		assert.deepEqual(f.published.at(-1), [], "delivered items cleared from live sidebar list");
	});
});

test("extension: idle submit starts turn immediately, and restart delivers undelivered pending answer once bridge is ready", async () => {
	const mod = (await import("../extensions/action-items/index.ts")).default;

	await withEnv({ DECKHAND_SOCKET: "/tmp/s.sock", DECKHAND_TOKEN: "tok" }, async () => {
		// Part 1: idle submit flushes immediately when bridge is ready
		const f1 = makeFakePi({ idle: true });
		f1.pi.events.on(BRIDGE_READY_QUERY, () => f1.pi.events.emit(BRIDGE_READY_EVENT, true));
		mod(f1.pi);
		await f1.emitHook("session_start");
		await f1.tools.get("action_item").execute("tc1", { action: "create", title: "Ready?" });

		let ack: any;
		f1.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, { item_id: "ai-1", text: "Yes!", reply: (r: any) => (ack = r) });
		assert.deepEqual(ack, { ok: true });
		await flushTick();
		assert.equal(f1.sentMessages.length, 1, "idle submit triggers turn immediately");

		// Part 2: simulate restart where branch has an undelivered answered_pending entry
		const savedBranch = JSON.parse(JSON.stringify(f1.branch)); // before deliverStarted -> still answered_pending!
		const f2 = makeFakePi({ idle: true, branch: savedBranch });
		mod(f2.pi);
		await f2.emitHook("session_start");
		await flushTick();
		assert.equal(f2.sentMessages.length, 0, "waits for bridge connection before flushing on resume");

		// Bridge connects -> flushes once
		f2.pi.events.emit(BRIDGE_READY_EVENT, true);
		await flushTick();
		assert.equal(f2.sentMessages.length, 1, "undelivered answer flushed once bridge connects and session is idle");
		await f2.deliverStarted(f2.sentMessages[0].msg);

		// Part 3: another restart on the same branch after delivery -> zero duplicate sends
		const f3 = makeFakePi({ idle: true, branch: JSON.parse(JSON.stringify(f2.branch)) });
		f3.pi.events.on(BRIDGE_READY_QUERY, () => f3.pi.events.emit(BRIDGE_READY_EVENT, true));
		mod(f3.pi);
		await f3.emitHook("session_start");
		await flushTick();
		assert.equal(f3.sentMessages.length, 0, "already-delivered answer is never sent twice after restart");
	});
});

test("action-items: delivered answer renders as one clamped line in the transcript and never overflows narrow panes", async () => {
	// Helper unit checks
	assert.deepEqual(
		answerNoticeSummary({
			content: "[Action item answered]\n- ai-1: Pick target\n  Selected: Staging\n\nContinue with these answers.",
			details: { batchId: "b1", delivered: [{ id: "ai-1", answerRev: 1 }] },
		}),
		{ head: "Deckhand delivered 1 action item answer", more: 4 },
	);
	assert.deepEqual(
		answerNoticeSummary({
			content: "[Action items answered (3)]\n- ai-1: One\n- ai-2: Two\n- ai-3: Three\n",
		}),
		{ head: "Deckhand delivered 3 action item answers", more: 3 },
	);
	assert.deepEqual(
		answerNoticeSummary({
			content: [{ type: "text", text: "[Action item answered]\n- ai-1: T\n  Answer: yes" }],
		}),
		{ head: "Deckhand delivered 1 action item answer", more: 2 },
	);
	assert.deepEqual(answerNoticeSummary({ content: "" }), { head: "", more: 0 });

	// Extension message renderer integration + width clamping (0, 1, 10, 30, 80)
	await withEnv({ DECKHAND_SOCKET: "/tmp/dh.sock", DECKHAND_TOKEN: "tok" }, async () => {
		const mod = (await import("../extensions/action-items/index.ts")).default;
		const f = makeFakePi({ idle: false });
		f.pi.events.on(BRIDGE_READY_QUERY, () => f.pi.events.emit(BRIDGE_READY_EVENT, true));
		mod(f.pi);
		await f.emitHook("session_start");

		const renderer = f.renderers.get(ACTION_ITEMS_ANSWER_MSG_TYPE);
		assert.equal(typeof renderer, "function", "registers a transcript renderer for delivered answers");

		const exec = f.tools.get("action_item").execute;
		await exec("t1", { action: "create", title: "Target", mode: "single", options: [{ label: "Staging" }, { label: "Prod" }] });
		await exec("t2", { action: "create", title: "Migration", mode: "open" });

		await new Promise<void>((resolve) => {
			f.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, { item_id: "ai-1", selected: [0], text: "After green tests", reply: () => resolve() });
		});
		await new Promise<void>((resolve) => {
			f.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, { item_id: "ai-2", text: "Keep nullable column", reply: () => resolve() });
		});
		f.setIdle(true);
		await f.emitHook("agent_settled", { aborted: false });
		await flushTick();
		assert.equal(f.sentMessages.length, 1);
		const deliveredMsg = f.sentMessages[0].msg;

		// Agent still gets the full formatted batch content
		assert.match(deliveredMsg.content, /\[Action items answered \(2\)\]/);
		assert.match(deliveredMsg.content, /Selected: "Staging"/);
		assert.match(deliveredMsg.content, /Answer: Keep nullable column/);

		const ansiTheme = { fg: (_c: string, t: string) => `\x1b[2m${t}\x1b[0m` };
		const opts = { expanded: false, outputPad: 1, keyHint: (_a: string, d: string) => `ctrl+o ${d}` };

		// Expanded falls back to pi's full rendering
		assert.equal(renderer(deliveredMsg, { ...opts, expanded: true }, ansiTheme), undefined);

		const comp = renderer(deliveredMsg, opts, ansiTheme);
		assert.ok(comp && typeof comp.render === "function");

		for (const width of [0, 1, 10, 30, 80]) {
			const lines = comp.render(width);
			assert.equal(lines.length, 1, `width ${width}: always one line`);
			assert.ok(
				testVisibleWidth(lines[0]) <= width,
				`width ${width}: visible width ${testVisibleWidth(lines[0])} must not exceed pane width (${JSON.stringify(lines[0])})`,
			);
			assert.doesNotMatch(lines[0], /Staging|Keep nullable column/, `width ${width}: collapsed line omits raw answer body`);
		}

		// Width 0 is empty; widths 1, 10, 30 drop the hint and clamp; width 80 shows full head + hint
		assert.equal(comp.render(0)[0], "");
		assert.equal(testVisibleWidth(comp.render(1)[0]), 1);
		assert.doesNotMatch(comp.render(10)[0], /to expand|\+\d+ line/);
		assert.doesNotMatch(comp.render(30)[0], /to expand|\+\d+ line/);
		assert.match(comp.render(30)[0], /^ Deckhand delivered 2 .*…$/);
		const line80 = comp.render(80)[0];
		assert.match(line80, /^ Deckhand delivered 2 action item answers/);
		assert.match(line80, /\(\+\d+ lines, ctrl\+o to expand\)/);
	});
});

test("R1 + A7 + A8: rev refuses stale answers, /tree reuses id with fresh rev, snapshot strips resolved payloads, hidden chars match core", () => {
	const st = emptyState();
	const created = createItem(st, {
		title: "API compatibility",
		context: "Keep or drop?\u{E0041}\uFE0F\u202E",
		mode: "single",
		options: [{ label: "Keep v1 API" }, { label: "Drop v1 API" }],
	});
	assert.equal(created.item!.rev, 1);
	assert.equal(created.item!.context, "Keep or drop?", "strips tag characters, variation selectors, and bidi overrides");
	assert.equal(cleanOneLine("hi\u{E0061}\uFE0E\u061C\u3164there", 64), "hithere");
	assert.equal(cleanMultiLine("a\u{E0100}b\u115Fc", 64), "abc");

	// Reordering options bumps rev from 1 to 2
	const upd = updateItem(st, {
		id: "ai-1",
		options: [{ label: "Drop v1 API" }, { label: "Keep v1 API" }],
	});
	assert.equal(upd.item!.rev, 2);

	// Stale answer echoing rev 1 is refused
	const stale = recordUserAnswer(st, { item_id: "ai-1", selected: [0], rev: 1 });
	assert.match(stale.error ?? "", /The agent changed this question/);

	// Matching rev 2 succeeds
	const ok = recordUserAnswer(st, { item_id: "ai-1", selected: [1], rev: 2, text: "keep v1" });
	assert.equal(ok.error, undefined);
	markDelivered(st, [{ id: "ai-1", answerRev: 1 }]);

	// Snapshot strips context & answer text from resolved items while preserving answerRev
	const snap = snapshotState(st);
	const resolvedSnap = snap.items.find((it) => it.id === "ai-1")!;
	assert.equal(resolvedSnap.context, "");
	assert.equal(resolvedSnap.answer?.text, "");
	assert.equal(resolvedSnap.answer?.answerRev, 1);

	// parseSnapshot without nextId uses largest ai-N suffix + 1 (not items.length + 1)
	const replayed = stateFromBranch([
		{
			type: "custom",
			customType: ACTION_ITEMS_ENTRY_TYPE,
			data: { version: 1, items: [{ id: "ai-7", rev: 3, title: "Kept", mode: "open", status: "open" }] },
		},
	]);
	assert.equal(replayed.nextId, 8);
	assert.equal(replayed.items[0].rev, 3);
});

test("A2: agent_settled{aborted:true} and session_tree hold pending answers until next before_agent_start", async () => {
	const mod = (await import("../extensions/action-items/index.ts")).default;

	await withEnv({ DECKHAND_SOCKET: "/tmp/s.sock", DECKHAND_TOKEN: "tok" }, async () => {
		const f = makeFakePi({ idle: false });
		f.pi.events.on(BRIDGE_READY_QUERY, () => f.pi.events.emit(BRIDGE_READY_EVENT, true));
		mod(f.pi);
		await f.emitHook("session_start");

		await f.tools.get("action_item").execute("tc1", { action: "create", title: "Confirm deploy" });
		f.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, { item_id: "ai-1", rev: 1, text: "Go ahead", reply: () => {} });

		// User presses Esc mid-turn -> agent_settled{aborted: true} MUST NOT start a turn
		f.setIdle(true);
		await f.emitHook("agent_settled", { aborted: true });
		await flushTick();
		assert.equal(f.sentMessages.length, 0, "aborted run must not trigger a new turn");

		// Next run the user starts carries the held batch via before_agent_start exactly once
		const results = await f.emitHook("before_agent_start", { messageType: "user", prompt: "Continue" });
		const injected = results.find((r: any) => r?.message)?.message;
		assert.ok(injected, "before_agent_start returns the held answer batch");
		assert.equal(injected.customType, ACTION_ITEMS_ANSWER_MSG_TYPE);
		assert.match(injected.content, /Go ahead/);

		// Delivering that message marks it answered; a subsequent before_agent_start sends nothing
		await f.deliverStarted(injected);
		const results2 = await f.emitHook("before_agent_start", { messageType: "user", prompt: "Next" });
		assert.equal(results2.find((r: any) => r?.message), undefined, "already delivered batch is not sent twice");

		// /tree back to a point with an undelivered answer must NOT auto-start a turn
		await f.tools.get("action_item").execute("tc2", { action: "create", title: "Second Q" });
		f.setIdle(false);
		f.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, { item_id: "ai-2", rev: 1, text: "Branch answer", reply: () => {} });
		f.setIdle(true);
		await f.emitHook("session_tree");
		await flushTick();
		assert.equal(f.sentMessages.length, 0, "session_tree must not start a turn");

		// Next user prompt after /tree carries the pending answer via before_agent_start
		const treeResults = await f.emitHook("before_agent_start", { messageType: "user", prompt: "Edited prompt" });
		const treeInjected = treeResults.find((r: any) => r?.message)?.message;
		assert.ok(treeInjected, "next user prompt after /tree carries pending answer");
		assert.match(treeInjected.content, /Branch answer/);

		// /tree rolling back nextId gives a reused id a fresh rev strictly higher than before
		const oldBranch = f.branch.slice(0, 1); // before ai-2 existed
		f.branch.length = 0;
		f.branch.push(...oldBranch);
		await f.emitHook("session_tree");
		const createdAfterTree = await f.tools.get("action_item").execute("tc3", { action: "create", title: "Reused id Q" });
		assert.equal(createdAfterTree.details.id, "ai-2");
		const wireAfterTree = f.published.at(-1)!.find((x: any) => x.id === "ai-2");
		assert.ok(wireAfterTree.rev > 1, `reused id after /tree must get fresh rev > 1 (got ${wireAfterTree.rev})`);
	});
});

test("A5 + compaction: stalled sendMessage recovers on agent_settled or before_agent_start, and compaction preserves pending answers", async () => {
	const mod = (await import("../extensions/action-items/index.ts")).default;

	await withEnv({ DECKHAND_SOCKET: "/tmp/s.sock", DECKHAND_TOKEN: "tok" }, async () => {
		const f = makeFakePi({ idle: false });
		f.pi.events.on(BRIDGE_READY_QUERY, () => f.pi.events.emit(BRIDGE_READY_EVENT, true));
		mod(f.pi);
		await f.emitHook("session_start");

		await f.tools.get("action_item").execute("tc1", { action: "create", title: "Retry test" });
		f.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, { item_id: "ai-1", rev: 1, text: "Don't stall", reply: () => {} });

		// Real pi's sendMessage returns undefined (void). Simulate a stalled batch where message_start never arrives:
		f.setIdle(true);
		await f.emitHook("agent_settled", { aborted: false });
		await flushTick();
		assert.equal(f.sentMessages.length, 1, "initial flush sent");

		// Recovery path 1: next agent_settled clears stalled inFlight and re-flushes cleanly
		await f.emitHook("agent_settled", { aborted: false });
		await flushTick();
		assert.equal(f.sentMessages.length, 2, "agent_settled recovers a stalled batch");

		// Recovery path 2: stalled batch also recovers when the user starts a new run via before_agent_start
		const res = await f.emitHook("before_agent_start", { messageType: "user", prompt: "Continue anyway" });
		const injected = res.find((r: any) => r?.message)?.message;
		assert.ok(injected, "before_agent_start clears stalled inFlight and carries pending answer");
		assert.match(injected.content, /Don't stall/);
		await f.deliverStarted(injected);

		// Compaction pause & replay with an item still pending
		await f.tools.get("action_item").execute("tc2", { action: "create", title: "Survives compaction" });
		f.setIdle(false);
		f.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, { item_id: "ai-2", rev: 1, text: "After compact", reply: () => {} });
		await f.emitHook("session_before_compact", { reason: "manual" });
		f.setIdle(true);
		// While manual compaction is active, flush waits
		await f.emitHook("agent_settled", { aborted: false });
		await flushTick();
		assert.equal(f.sentMessages.length, 2, "does not flush during manual compaction");
		// Compaction finishes -> replays pending item from branch and delivers once
		await f.emitHook("session_compact");
		await flushTick();
		assert.equal(f.sentMessages.length, 3, "pending answer delivered after compaction finishes");
		assert.match(f.sentMessages[2].msg.content, /After compact/);
	});
});

test("N1: no double delivery across compaction during start, idle answer after abort, or queued batch while idle", async () => {
	const mod = (await import("../extensions/action-items/index.ts")).default;

	await withEnv({ DECKHAND_SOCKET: "/tmp/s.sock", DECKHAND_TOKEN: "tok" }, async () => {
		// Case 1: maybeFlush sends B1 -> pi runs session_compact (clears inFlight) -> before_agent_start fires with B1 as trigger
		const f1 = makeFakePi({ idle: false });
		f1.pi.events.on(BRIDGE_READY_QUERY, () => f1.pi.events.emit(BRIDGE_READY_EVENT, true));
		mod(f1.pi);
		await f1.emitHook("session_start");
		await f1.tools.get("action_item").execute("tc1", { action: "create", title: "Deploy?" });
		f1.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, { item_id: "ai-1", rev: 1, text: "Ship it", reply: () => {} });

		f1.setIdle(true);
		await f1.emitHook("agent_settled", { aborted: false });
		await flushTick();
		assert.equal(f1.sentMessages.length, 1, "B1 sent");
		const b1 = f1.sentMessages[0].msg;

		// Compaction runs while starting B1's run, then before_agent_start fires with B1 as trigger
		f1.setIdle(false);
		await f1.emitHook("session_compact");
		const startRes = await f1.emitHook("before_agent_start", { messageType: "custom", message: b1 });
		assert.equal(
			startRes.find((r: any) => r?.message),
			undefined,
			"before_agent_start must return no message when triggered by our own answer message even after session_compact",
		);
		await f1.deliverStarted(b1);
		assert.equal(f1.sentMessages.length, 1, "delivered exactly once");

		// Robustness: even on a non-answer-type trigger carrying details.delivered, already-listed (id, answerRev) is excluded
		await f1.tools.get("action_item").execute("tc2", { action: "create", title: "Item A" });
		await f1.tools.get("action_item").execute("tc3", { action: "create", title: "Item B" });
		f1.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, { item_id: "ai-2", rev: 1, text: "Ans A", reply: () => {} });
		f1.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, { item_id: "ai-3", rev: 1, text: "Ans B", reply: () => {} });
		const exclRes = await f1.emitHook("before_agent_start", {
			messageType: "user",
			message: { customType: "other", details: { delivered: [{ id: "ai-2", answerRev: 1 }] } },
		});
		const exclMsg = exclRes.find((r: any) => r?.message)?.message;
		assert.ok(exclMsg, "unlisted item B still included");
		assert.ok(!exclMsg.content.includes("Ans A"), "item already in trigger details.delivered excluded");
		assert.ok(exclMsg.content.includes("Ans B"), "other pending item included");

		// Case 2: answer while idle after an abort delivers everything held + new answer exactly once
		const f2 = makeFakePi({ idle: false });
		f2.pi.events.on(BRIDGE_READY_QUERY, () => f2.pi.events.emit(BRIDGE_READY_EVENT, true));
		mod(f2.pi);
		await f2.emitHook("session_start");
		await f2.tools.get("action_item").execute("tc1", { action: "create", title: "Held Q" });
		await f2.tools.get("action_item").execute("tc2", { action: "create", title: "Idle Q" });
		await f2.tools.get("action_item").execute("tc3", { action: "create", title: "Later Q" });
		f2.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, { item_id: "ai-1", rev: 1, text: "Held ans", reply: () => {} });
		f2.setIdle(true);
		await f2.emitHook("agent_settled", { aborted: true });
		await flushTick();
		assert.equal(f2.sentMessages.length, 0, "held after abort");

		// Answer ai-2 while idle -> sends ONE batch with both ai-1 and ai-2
		f2.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, { item_id: "ai-2", rev: 1, text: "Idle ans", reply: () => {} });
		await flushTick();
		assert.equal(f2.sentMessages.length, 1, "idle answer sends held + new in one batch");
		const batch = f2.sentMessages[0].msg;
		assert.ok(batch.content.includes("Held ans") && batch.content.includes("Idle ans"));

		// Answering ai-3 while batch is still queued in pi (ctx.isIdle() still true, message_start not yet fired)
		// must NOT clear inFlight or fire a second sendMessage overlapping batch!
		f2.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, { item_id: "ai-3", rev: 1, text: "Third ans", reply: () => {} });
		await flushTick();
		assert.equal(f2.sentMessages.length, 1, "must not clear inFlight while earlier batch is still queued");

		// Trigger fires for batch -> no duplicate injection; delivering batch + settling delivers ai-3 once
		const batchStart = await f2.emitHook("before_agent_start", { messageType: "custom", message: batch });
		assert.equal(batchStart.find((r: any) => r?.message), undefined);
		await f2.deliverStarted(batch);
		await f2.emitHook("agent_settled", { aborted: false });
		await flushTick();
		assert.equal(f2.sentMessages.length, 2, "ai-3 delivered after first batch settles");
		assert.ok(f2.sentMessages[1].msg.content.includes("Third ans"));
		assert.ok(!f2.sentMessages[1].msg.content.includes("Held ans"));
	});
});

test("N2: hold survives /reload and restart after Esc, and still delivers on next run", async () => {
	const mod = (await import("../extensions/action-items/index.ts")).default;

	await withEnv({ DECKHAND_SOCKET: "/tmp/s.sock", DECKHAND_TOKEN: "tok" }, async () => {
		const f1 = makeFakePi({ idle: false });
		f1.pi.events.on(BRIDGE_READY_QUERY, () => f1.pi.events.emit(BRIDGE_READY_EVENT, true));
		mod(f1.pi);
		await f1.emitHook("session_start");
		await f1.tools.get("action_item").execute("tc1", { action: "create", title: "Held across reload" });
		f1.pi.events.emit(ACTION_ITEMS_ANSWER_EVENT, { item_id: "ai-1", rev: 1, text: "Wait for me", reply: () => {} });

		// User presses Esc -> aborted
		f1.setIdle(true);
		await f1.emitHook("agent_settled", { aborted: true });
		await flushTick();
		assert.equal(f1.sentMessages.length, 0);

		// Simulate /reload or restart on the same branch while idle + bridge ready
		const savedBranch = JSON.parse(JSON.stringify(f1.branch));
		const f2 = makeFakePi({ idle: true, branch: savedBranch });
		f2.pi.events.on(BRIDGE_READY_QUERY, () => f2.pi.events.emit(BRIDGE_READY_EVENT, true));
		mod(f2.pi);
		await f2.emitHook("session_start");
		await flushTick();
		assert.equal(f2.sentMessages.length, 0, "persisted hold prevents auto-trigger after /reload or restart");

		// Next run carries the held answer via before_agent_start
		const res = await f2.emitHook("before_agent_start", { messageType: "user", prompt: "Resume" });
		const injected = res.find((r: any) => r?.message)?.message;
		assert.ok(injected, "held answer still delivered with next run after reload");
		assert.match(injected.content, /Wait for me/);
	});
});

test("N3: /tree back and update differently never reuses a revision number", async () => {
	const mod = (await import("../extensions/action-items/index.ts")).default;

	await withEnv({ DECKHAND_SOCKET: "/tmp/s.sock", DECKHAND_TOKEN: "tok" }, async () => {
		const f = makeFakePi({ idle: false });
		f.pi.events.on(BRIDGE_READY_QUERY, () => f.pi.events.emit(BRIDGE_READY_EVENT, true));
		mod(f.pi);
		await f.emitHook("session_start");

		// Create ai-1 (rev 1), then update to Variant A (rev 2)
		await f.tools.get("action_item").execute("tc1", { action: "create", title: "Original" });
		const afterCreate = f.branch.slice();
		await f.tools.get("action_item").execute("tc2", { action: "update", id: "ai-1", title: "Variant A" });
		const revA = f.published.at(-1)!.find((x: any) => x.id === "ai-1").rev;
		assert.equal(revA, 2);

		// /tree back to afterCreate (rev 1), then update differently to Variant B
		f.branch.length = 0;
		f.branch.push(...afterCreate);
		await f.emitHook("session_tree");
		await f.tools.get("action_item").execute("tc3", { action: "update", id: "ai-1", title: "Variant B" });
		const revB = f.published.at(-1)!.find((x: any) => x.id === "ai-1").rev;
		assert.ok(revB > revA, `Variant B must get a fresh rev > ${revA}, got ${revB}`);
	});
});

test("A3: end-to-end bridge test (pi.action_item_answer -> action_items.set before reply, reconnect sync, refusal recovery)", async () => {
	const bridgeMod = (await import("../extensions/bridge/index.ts")).default;
	const itemsMod = (await import("../extensions/action-items/index.ts")).default;

	const dir = mkdtempSync(path.join(os.tmpdir(), "dh-act-"));
	const sockPath = path.join(dir, "core.sock");
	const received: any[] = [];
	const sockets: net.Socket[] = [];
	let refuseNextSet = false;

	const server = net.createServer((s) => {
		sockets.push(s);
		let buf = "";
		s.on("data", (chunk) => {
			buf += chunk.toString("utf8");
			for (;;) {
				const nl = buf.indexOf("\n");
				if (nl < 0) break;
				const lineStr = buf.slice(0, nl).trim();
				buf = buf.slice(nl + 1);
				if (!lineStr) continue;
				const msg = JSON.parse(lineStr);
				received.push(msg);
				if (msg.type === "hello") {
					s.write(`${JSON.stringify({ id: msg.id, type: "result", result: { ok: true, data: { tab_id: 77, capabilities: ["panels"] } } })}\n`);
				} else if (msg.type === "action_items.set") {
					if (refuseNextSet) {
						refuseNextSet = false;
						s.write(`${JSON.stringify({ id: msg.id, type: "result", result: { ok: false, error: "too many action items" } })}\n`);
					} else {
						s.write(`${JSON.stringify({ id: msg.id, type: "result", result: { ok: true } })}\n`);
					}
				} else if (msg.id) {
					s.write(`${JSON.stringify({ id: msg.id, type: "result", result: { ok: true } })}\n`);
				}
			}
		});
	});
	await new Promise<void>((resolve) => server.listen(sockPath, resolve));

	const loggedErrors: string[] = [];
	const origConsoleError = console.error;
	console.error = (...args: unknown[]) => {
		loggedErrors.push(args.map(String).join(" "));
	};
	try {
		await withEnv({ DECKHAND_SOCKET: sockPath, DECKHAND_TOKEN: "tok-e2e" }, async () => {
			const f = makeFakePi({ idle: false });
			f.pi.registerCommand = () => {};
			f.pi.sendUserMessage = () => {};
			f.ctx.hasPendingMessages = () => false;
			f.ctx.sessionManager.getSessionFile = () => "/tmp/s.jsonl";

			bridgeMod(f.pi);
			itemsMod(f.pi);
			try {
				await f.emitHook("session_start");

				// Wait for bridge hello + ready
				const waitFor = async (pred: () => boolean, label: string) => {
					const deadline = Date.now() + 3000;
					while (!pred() && Date.now() < deadline) await new Promise((r) => setTimeout(r, 15));
					assert.ok(pred(), `timed out waiting for ${label}`);
				};
				await waitFor(() => received.some((m) => m.type === "hello"), "hello");
				await waitFor(() => received.some((m) => m.type === "pi.session"), "bridge ready");

				// Create item -> bridge sends action_items.set with rev 1
				await f.tools.get("action_item").execute("tc1", { action: "create", title: "Pick option", options: [{ label: "A" }, { label: "B" }] });
				await waitFor(() => received.some((m) => m.type === "action_items.set" && m.items.length === 1), "initial action_items.set");

				// Send pi.action_item_answer from core -> bridge emits updated action_items.set BEFORE replying ok:true
				const beforeLen = received.length;
				sockets[0].write(`${JSON.stringify({ id: "ans-1", type: "pi.action_item_answer", item_id: "ai-1", selected: [1], text: "choose B", rev: 1 })}\n`);
				await waitFor(() => received.slice(beforeLen).some((m) => m.id === "ans-1"), "ans-1 reply");
				const after = received.slice(beforeLen);
				const setIdx = after.findIndex((m) => m.type === "action_items.set" && m.items[0]?.status === "answered_pending");
				const replyIdx = after.findIndex((m) => m.id === "ans-1" && m.result?.ok === true);
				assert.ok(setIdx >= 0 && replyIdx >= 0 && setIdx < replyIdx, "action_items.set sent before pi.action_item_answer reply");

				// Refused action_items.set logs once and does NOT auto-resync the refused payload
				const setsBeforeRefusal = received.filter((m) => m.type === "action_items.set").length;
				refuseNextSet = true;
				await f.tools.get("action_item").execute("tc2", { action: "create", title: "Second item" });
				await waitFor(() => loggedErrors.length >= 1, "refusal logged once");
				assert.match(loggedErrors[0], /action_items\.set refused: too many action items/);
				await new Promise((r) => setTimeout(r, 30));
				assert.equal(
					received.filter((m) => m.type === "action_items.set").length,
					setsBeforeRefusal + 1,
					"does not re-send a refused payload",
				);

				// Drop socket -> bridge reconnects and resyncs canonical items
				const beforeReconnect = received.length;
				sockets[0].destroy();
				await waitFor(
					() => received.slice(beforeReconnect).some((m) => m.type === "action_items.set" && m.items.length === 2),
					"reconnect action_items.set sync",
				);
			} finally {
				await f.emitHook("session_shutdown");
			}
		});
	} finally {
		console.error = origConsoleError;
		for (const s of sockets) s.destroy();
		await new Promise<void>((resolve) => server.close(() => resolve()));
		rmSync(dir, { recursive: true, force: true });
	}
});

test("lib DFS: two questions retain revisions, pending answers and terminal states across reload", () => {
	type Question = { id: string; title: string; rev: number; status: string; answerRev: number };
	const sometimes = { pair: 0, update: 0, answer: 0, edit: 0, deliver: 0, withdraw: 0, reloadPending: 0, refused: 0, stale: 0 };
	const ops = ["update1", "update2", "answer1", "answer2", "withdraw1", "withdraw2", "stale1", "stale2", "create", "reload", "deliver"];
	function visit(state: ReturnType<typeof emptyState>, model: Question[], path: string[]) {
		if (path.length === 4) return;
		for (const op of ops) {
			if (op === "create" && model.length === 2) continue;
			const steps = [...path, op], trace = steps.join(" → ");
			const next = model.map((q) => ({ ...q }));
			let s = structuredClone(state);
			if (op === "create") {
				const id = `ai-${next.length + 1}`;
				assert.ok(createItem(s, { title: id }).item, trace);
				next.push({ id, title: id, rev: 1, status: "open", answerRev: 0 });
				if (next.length === 2) sometimes.pair++;
			} else if (op === "reload") {
				const data = JSON.parse(JSON.stringify(snapshotState(s)));
				s = stateFromBranch([{ type: "custom", customType: ACTION_ITEMS_ENTRY_TYPE, data }]);
				assert.deepEqual(wireItems(s), wireItems(state), trace);
				if (pendingAnswers(s).length) sometimes.reloadPending++;
			} else if (op === "deliver") {
				// A delayed receipt for the first answer cannot consume a later edit.
				const batch = next.filter((q) => q.status === "answered_pending" && q.answerRev === 1);
				const refs = next.map(({ id }) => ({ id, answerRev: 1 }));
				assert.equal(markDelivered(s, refs), batch.length, trace);
				for (const q of batch) q.status = "answered";
				sometimes.deliver += batch.length;
			} else {
				const index = Number(op.at(-1)), id = `ai-${index}`, q = next[index - 1];
				const action = op.slice(0, -1), title = `revision ${steps.length}`;
				const rev = action === "stale" ? 1 : q?.rev;
				if (action === "stale" && (!q || q.rev === 1)) continue;
				const result = action === "update" ? updateItem(s, { id, title })
					: action === "withdraw" ? withdrawItem(s, id)
					: recordUserAnswer(s, { item_id: id, rev, text: `answer ${steps.length}` });
				if (action === "stale" || !(q?.status === "open" || (action === "answer" && q?.status === "answered_pending"))) {
					assert.ok(result.error, trace);
					assert.deepEqual(s, state, trace);
					sometimes.refused++;
					if (action === "stale" && q.status === "open") sometimes.stale++;
				} else {
					assert.ok(result.item, trace);
					if (action === "update") {
						q.title = title;
						q.rev++;
						sometimes.update++;
					} else if (action === "withdraw") {
						q.status = "withdrawn";
						sometimes.withdraw++;
					} else {
						q.status = "answered_pending";
						if (++q.answerRev > 1) sometimes.edit++;
						sometimes.answer++;
					}
				}
			}
			const actual = s.items.map(({ id, title, rev, status, answer }) => ({ id, title, rev, status, answerRev: answer?.answerRev ?? 0 }));
			assert.deepEqual(actual, next, trace);
			assert.equal(new Set(s.items.map((it) => it.id)).size, next.length, trace);
			assert.deepEqual(wireItems(s).map((it) => it.id), next.filter((q) => ["open", "answered_pending"].includes(q.status)).map((q) => q.id), trace);
			visit(s, next, steps);
		}
	}
	visit(emptyState(), [], []);
	for (const [branch, n] of Object.entries(sometimes)) assert.ok(n, branch);
});
