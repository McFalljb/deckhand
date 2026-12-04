import assert from "node:assert/strict";
import { registerHooks } from "node:module";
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
	createItem,
	emptyState,
	formatAnswersMessage,
	markDelivered,
	pendingAnswers,
	recordUserAnswer,
	renderCollapsedNoticeLine,
	stateFromBranch,
	updateItem,
	visibleTextWidth,
	wireItems,
	withdrawItem,
} from "../lib/action-items.ts";
import { forgetDeckhandEnv } from "../lib/protocol.ts";

const stubs: Record<string, string> = {
	typebox: "export const Type = new Proxy({}, { get: () => (...a) => ({}) });",
	"@earendil-works/pi-coding-agent": 'export const getAgentDir = () => "/tmp";',
};
registerHooks({
	resolve: (spec, ctx, next) =>
		spec in stubs ? { url: `data:text/javascript,${encodeURIComponent(stubs[spec])}`, shortCircuit: true } : next(spec, ctx),
});

const ENV_KEYS = ["DECKHAND_SOCKET", "DECKHAND_TOKEN", "PI_SUBAGENT_CHILD", "PI_KIT_READONLY"] as const;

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
		for (const fn of handlers.get(name) ?? []) await fn(event, ctx);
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

	// Enforce max 20 open items
	for (let i = 0; i < ACTION_ITEMS_OPEN_MAX; i++) {
		assert.equal(createItem(st, { title: `Item ${i}` }).error, undefined);
	}
	assert.match(createItem(st, { title: "Overflow" }).error ?? "", /at most 20/);
});

test("lib: formatting uses labels (not indexes) and includes closing instruction", () => {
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
	recordUserAnswer(st, { item_id: "ai-1", selected: [2, 0], text: "Prefer incremental rollout." });
	recordUserAnswer(st, { item_id: "ai-2", text: "Line A\nLine B" });

	const text = formatAnswersMessage(pendingAnswers(st));
	assert.match(text, /^\[Action items answered \(2\)\]/);
	assert.ok(text.includes("- ai-1: Choose strategy"));
	assert.ok(text.includes("Selected: Gamma, Alpha"));
	assert.ok(text.includes("Note: Prefer incremental rollout."));
	assert.ok(text.includes("- ai-2: Deployment note"));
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
	await withEnv({ DECKHAND_SOCKET: "/tmp/s.sock", DECKHAND_TOKEN: "tok", PI_SUBAGENT_CHILD: "1" }, async () => {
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

		await new Promise((r) => setTimeout(r, 10));
		assert.equal(f.sentMessages.length, 0, "must not interrupt agent while working");

		// Turn ends -> agent becomes idle -> ONE batched followUp delivered with edited ai-1 + ai-2
		f.setIdle(true);
		await f.emitHook("agent_end");
		await new Promise((r) => setTimeout(r, 10));

		assert.equal(f.sentMessages.length, 1, "multiple answers batched into one message");
		const sent = f.sentMessages[0];
		assert.equal(sent.msg.customType, ACTION_ITEMS_ANSWER_MSG_TYPE);
		assert.equal(sent.opts.triggerTurn, true);
		assert.equal(sent.opts.deliverAs, "followUp");
		assert.ok(sent.msg.content.includes("Selected: Postgres"));
		assert.ok(sent.msg.content.includes("Note: changed my mind"));
		assert.ok(!sent.msg.content.includes("initial"), "edited answer replaced initial");
		assert.ok(sent.msg.content.includes("Answer: --dry-run"));

		// A duplicate agent_settled before message_start must not double-send
		await f.emitHook("agent_settled");
		await new Promise((r) => setTimeout(r, 10));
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
		await new Promise((r) => setTimeout(r, 10));
		assert.equal(f1.sentMessages.length, 1, "idle submit triggers turn immediately");

		// Part 2: simulate restart where branch has an undelivered answered_pending entry
		const savedBranch = JSON.parse(JSON.stringify(f1.branch)); // before deliverStarted -> still answered_pending!
		const f2 = makeFakePi({ idle: true, branch: savedBranch });
		mod(f2.pi);
		await f2.emitHook("session_start");
		await new Promise((r) => setTimeout(r, 10));
		assert.equal(f2.sentMessages.length, 0, "waits for bridge connection before flushing on resume");

		// Bridge connects -> flushes once
		f2.pi.events.emit(BRIDGE_READY_EVENT, true);
		await new Promise((r) => setTimeout(r, 10));
		assert.equal(f2.sentMessages.length, 1, "undelivered answer flushed once bridge connects and session is idle");
		await f2.deliverStarted(f2.sentMessages[0].msg);

		// Part 3: another restart on the same branch after delivery -> zero duplicate sends
		const f3 = makeFakePi({ idle: true, branch: JSON.parse(JSON.stringify(f2.branch)) });
		f3.pi.events.on(BRIDGE_READY_QUERY, () => f3.pi.events.emit(BRIDGE_READY_EVENT, true));
		mod(f3.pi);
		await f3.emitHook("session_start");
		await new Promise((r) => setTimeout(r, 10));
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
		await f.emitHook("agent_end");
		await new Promise((r) => setTimeout(r, 10));
		assert.equal(f.sentMessages.length, 1);
		const deliveredMsg = f.sentMessages[0].msg;

		// Agent still gets the full formatted batch content
		assert.match(deliveredMsg.content, /\[Action items answered \(2\)\]/);
		assert.match(deliveredMsg.content, /Selected: Staging/);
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
				visibleTextWidth(lines[0]) <= width,
				`width ${width}: visible width ${visibleTextWidth(lines[0])} must not exceed pane width (${JSON.stringify(lines[0])})`,
			);
			assert.doesNotMatch(lines[0], /Staging|Keep nullable column/, `width ${width}: collapsed line omits raw answer body`);
		}

		// Width 0 is empty; widths 1, 10, 30 drop the hint and clamp; width 80 shows full head + hint
		assert.equal(comp.render(0)[0], "");
		assert.equal(visibleTextWidth(comp.render(1)[0]), 1);
		assert.doesNotMatch(comp.render(10)[0], /to expand|\+\d+ line/);
		assert.doesNotMatch(comp.render(30)[0], /to expand|\+\d+ line/);
		assert.match(comp.render(30)[0], /^ Deckhand delivered 2 .*…$/);
		const line80 = comp.render(80)[0];
		assert.match(line80, /^ Deckhand delivered 2 action item answers/);
		assert.match(line80, /\(\+\d+ lines, ctrl\+o to expand\)/);

		// Wide unicode / huge hint also never overflows
		const unicodeLine = renderCollapsedNoticeLine({
			head: "Deckhand delivered 1 日本語 answer",
			hint: " (very very very long keybinding hint that cannot fit)",
			width: 24,
			outputPad: 1,
		});
		assert.ok(visibleTextWidth(unicodeLine) <= 24);
		assert.doesNotMatch(unicodeLine, /keybinding hint/);
	});
});
