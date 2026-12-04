import assert from "node:assert/strict";
import fs from "node:fs";
import { registerHooks } from "node:module";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { COMMAND_EVENT, forgetDeckhandEnv, MODE_EVENT, PANEL_ACTION_EVENT, PANELS_EVENT } from "../lib/protocol.ts";
import { capPanelRows, deskPanels, type Run } from "../lib/rows.ts";
import {
	SUBAGENT_CARDS_MAX,
	SubagentStatusCache,
	subagentCardRows,
	subagentRowId,
	subagentTasksFromBranch,
} from "../lib/subagent-cards.ts";

const stubs: Record<string, string> = {
	typebox: "export const Type = new Proxy({}, { get: () => (...a) => ({}) });",
	"@earendil-works/pi-coding-agent": 'export const getAgentDir = () => "/tmp";',
	"@earendil-works/pi-tui": "export const visibleWidth = (s) => String(s).length; export const truncateToWidth = (s, n) => String(s).slice(0, n);",
};
registerHooks({
	resolve: (spec, ctx, next) =>
		spec in stubs ? { url: `data:text/javascript,${encodeURIComponent(stubs[spec])}`, shortCircuit: true } : next(spec, ctx),
});

function fakePi() {
	const handlers = new Map<string, ((...a: any[]) => any)[]>();
	const events = new Map<string, ((...a: any[]) => any)[]>();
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
		registerTool: () => {},
		registerCommand: () => {},
		registerMessageRenderer: () => {},
		sendMessage: () => {},
		sendUserMessage: () => {},
		getAllTools: () => [],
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
		sessionManager: { getSessionId: () => "sess-cards", getSessionFile: () => "", getBranch: () => [] },
		...extra,
	});
	return { pi, fire, ctx };
}

function writeRunStatus(root: string, runId: string, body: unknown): string {
	const dir = path.join(root, runId);
	fs.mkdirSync(dir, { recursive: true });
	const fp = path.join(dir, "status.json");
	fs.writeFileSync(fp, typeof body === "string" ? body : JSON.stringify(body), "utf8");
	return fp;
}

test("subagentCardRows: full card fields, all 8 states, tones, chips, nested count, and plain fallback", () => {
	const now = 1_700_000_100_000;
	const runs: Run[] = [
		{
			id: "run-wait",
			kind: "subagent",
			label: "deckhand.worker",
			state: "running",
			startedAt: now - 30_000,
			children: [
				{
					id: "step:0",
					kind: "step",
					label: "deckhand.worker",
					agent: "deckhand.worker",
					model: "anthropic/claude-sonnet-4-5",
					thinking: "high",
					state: "running",
					startedAt: now - 30_000,
					activity: { state: "needs_attention", currentTool: "contact_supervisor" },
					children: [{ id: "nest-1", kind: "subagent", label: "researcher", state: "running" }],
				},
			],
		},
		{
			id: "run-attn",
			kind: "subagent",
			label: "deckhand.reviewer",
			state: "running",
			startedAt: now - 20_000,
			activity: { state: "needs_attention", currentTool: "bash" },
		},
		{
			id: "run-live",
			kind: "subagent",
			label: "deckhand.worker",
			state: "running",
			startedAt: now - 15_000,
			children: [
				{
					id: "step:0",
					kind: "step",
					label: "deckhand.worker",
					agent: "deckhand.worker",
					model: "openai/gpt-5",
					thinking: "medium",
					state: "running",
					startedAt: now - 15_000,
					activity: { state: "active", currentTool: "edit" },
				},
			],
		},
		{ id: "run-queued", kind: "subagent", label: "deckhand.researcher", state: "queued", startedAt: now - 10_000 },
		{ id: "run-paused", kind: "subagent", label: "deckhand.simplifier", state: "paused", startedAt: now - 50_000 },
		{ id: "run-done", kind: "subagent", label: "deckhand.worker", state: "complete", startedAt: now - 90_000, endedAt: now - 60_000 },
		{ id: "run-fail", kind: "subagent", label: "deckhand.reviewer", state: "failed", startedAt: now - 80_000, endedAt: now - 40_000 },
		{ id: "run-stop", kind: "subagent", label: "deckhand.worker", state: "stopped", startedAt: now - 70_000, endedAt: now - 30_000 },
	];

	const tasks = new Map<string, string[]>([
		["run-wait", ["Fix the right sidebar layout\nand verify narrow width"]],
		["run-live", ["Refactor status cache"]],
	]);
	const statuses = new Map<string, any>([
		[
			"run-wait",
			{
				mode: "single",
				steps: [{ index: 0, tokens: { window: 42_000 }, contextLimit: 200_000, outputFile: "/tmp/out-wait.md" }],
			},
		],
		[
			"run-live",
			{
				mode: "single",
				steps: [{ index: 0, tokens: { window: 12_500 }, outputFile: "/tmp/out-live.md" }], // no contextLimit -> raw tokens
			},
		],
	]);

	const { rows } = subagentCardRows({ runs, todos: [], shells: [], tasks, statuses }, now);
	assert.deepEqual(rows[0], { text: "Subagents · 4 running", head: true });
	const cards = rows.slice(1);
	assert.equal(cards.length, 8);

	// Ordering: Group 0 (waiting/attention, newest first) -> Group 1 (running/queued/paused, newest first) -> Group 2 (done/failed/stopped, newest first).
	assert.deepEqual(
		cards.map((c) => [c.id, c.badge, c.tone]),
		[
			["run-attn", "Needs attention", "warning"], // startedAt now-20s (newer in Group 0)
			["run-wait", "Waiting on supervisor", "warning"], // startedAt now-30s
			["run-queued", "Queued", "muted"], // startedAt now-10s (newest in Group 1)
			["run-live", "Running", "accent"], // startedAt now-15s
			["run-paused", "Paused", "warning"], // startedAt now-50s
			["run-stop", "Stopped", "muted"], // startedAt now-70s (newest in Group 2)
			["run-fail", "Failed", "error"], // startedAt now-80s
			["run-done", "Done", "success"], // startedAt now-90s
		],
	);

	// Inspect rich waiting card: title, plain fallback text, 2-line subtitle, chips (model, thinking, 42k/200k, +1 nested), started_ms, clickable, Interrupt action.
	const waitCard = cards.find((c) => c.id === "run-wait")!;
	assert.equal(waitCard.title, "deckhand.worker");
	assert.match(waitCard.text, /deckhand\.worker/);
	assert.match(waitCard.text, /30s/);
	assert.equal(waitCard.subtitle, "Fix the right sidebar layout and verify narrow width");
	assert.equal(waitCard.started_ms, now - 30_000);
	assert.equal(waitCard.ended_ms, undefined);
	assert.equal(waitCard.clickable, true);
	assert.deepEqual(
		waitCard.chips?.map((ch) => ch.label),
		["claude-sonnet-4-5", "high", "42k/200k", "+1 nested"],
	);
	assert.deepEqual(waitCard.actions, [{ id: "interrupt", label: "Interrupt", tone: "warning", confirm: true }]);

	// Running card without contextLimit shows raw tokens ("13k tok") and currentTool ("edit").
	const liveCard = cards.find((c) => c.id === "run-live")!;
	assert.deepEqual(
		liveCard.chips?.map((ch) => ch.label),
		["gpt-5", "medium", "13k tok", "edit"],
	);
	assert.deepEqual(liveCard.actions, [{ id: "interrupt", label: "Interrupt", tone: "warning", confirm: true }]);

	// Queued and paused runs offer Stop (not Interrupt); finished runs offer no control action.
	assert.deepEqual(cards.find((c) => c.id === "run-queued")!.actions, [{ id: "stop", label: "Stop", tone: "error", confirm: true }]);
	assert.deepEqual(cards.find((c) => c.id === "run-paused")!.actions, [{ id: "stop", label: "Stop", tone: "error", confirm: true }]);
	assert.equal(cards.find((c) => c.id === "run-done")!.actions, undefined);
	assert.equal(cards.find((c) => c.id === "run-fail")!.actions, undefined);
	assert.equal(cards.find((c) => c.id === "run-stop")!.actions, undefined);
	assert.equal(cards.find((c) => c.id === "run-done")!.ended_ms, now - 60_000);
});

test("subagentCardRows: multi-step runs expand to leaf cards, 20 runs cap at 12 + '+8 more' (no double cap)", () => {
	const now = 1_700_000_500_000;
	const multi: Run = {
		id: "wf-1",
		kind: "workflow",
		label: "worker, reviewer",
		state: "running",
		startedAt: now - 40_000,
		children: [
			{ id: "step:0", kind: "step", label: "impl", agent: "deckhand.worker", model: "claude-sonnet-4", thinking: "high", state: "complete", startedAt: now - 40_000, endedAt: now - 20_000 },
			{ id: "step:1", kind: "step", label: "review", agent: "deckhand.reviewer", model: "gpt-5", state: "running", startedAt: now - 20_000, activity: { currentTool: "read" } },
		],
	};
	const tasks = new Map([["wf-1", ["Implement feature", "Review the diff"]]]);
	const { rows: wfRows } = subagentCardRows({ runs: [multi], todos: [], shells: [], tasks }, now);
	assert.equal(wfRows.length, 3); // header + 2 leaf cards
	assert.equal(wfRows[1].id, "wf-1:1"); // running step first
	assert.equal(wfRows[1].title, "deckhand.reviewer");
	assert.equal(wfRows[1].subtitle, "Review the diff");
	assert.deepEqual(wfRows[1].actions, [{ id: "stop", label: "Stop", tone: "error", confirm: true }]); // workflow -> Stop
	assert.equal(wfRows[2].id, "wf-1:0"); // finished step second
	assert.equal(wfRows[2].title, "deckhand.worker");
	assert.equal(wfRows[2].subtitle, "Implement feature");
	assert.equal(wfRows[2].actions, undefined);

	// 20 runs -> 12 cards + "+8 more"; passing through deskPanels and capPanelRows preserves "+8 more".
	const runs20: Run[] = Array.from({ length: 20 }, (_, i) => ({
		id: `run-${String(i).padStart(2, "0")}`,
		kind: "subagent",
		label: `worker-${i}`,
		state: "running",
		startedAt: now - (20 - i) * 1000,
	}));
	assert.equal(SUBAGENT_CARDS_MAX, 12);
	const panel = deskPanels({ runs: runs20, todos: [], shells: [] }, now)[0];
	assert.equal(panel.rows.length, 1 + 12 + 1); // header + 12 cards + "+8 more"
	assert.deepEqual(panel.rows.at(-1), { text: "+8 more", tone: "muted" });
	// Re-capping via capPanelRows keeps "+8 more" intact (never "+1 more").
	const recapped = capPanelRows(panel.rows);
	assert.deepEqual(recapped.at(-1), { text: "+8 more", tone: "muted" });
});

test("subagentCardRows: every optional field missing removes only its chip/field, never breaks the panel", () => {
	const now = 1_700_000_000_000;
	const cases: { name: string; run: Run; status?: any; check: (card: any) => void }[] = [
		{
			name: "missing model",
			run: { id: "m1", label: "worker", state: "running", startedAt: now - 5_000, children: [{ id: "step:0", kind: "step", agent: "worker", thinking: "high", state: "running" }] },
			check: (c) => assert.deepEqual(c.chips?.map((x: any) => x.label), ["high"]),
		},
		{
			name: "missing thinking",
			run: { id: "m2", label: "worker", state: "running", startedAt: now - 5_000, children: [{ id: "step:0", kind: "step", agent: "worker", model: "claude-sonnet-4", state: "running" }] },
			check: (c) => assert.deepEqual(c.chips?.map((x: any) => x.label), ["claude-sonnet-4"]),
		},
		{
			name: "missing tokens & contextLimit",
			run: { id: "m3", label: "worker", state: "running", startedAt: now - 5_000 },
			status: { steps: [{ index: 0 }] },
			check: (c) => assert.equal(c.chips, undefined),
		},
		{
			name: "missing contextLimit with window tokens",
			run: { id: "m4", label: "worker", state: "running", startedAt: now - 5_000 },
			status: { steps: [{ index: 0, tokens: { window: 9_400 } }] },
			check: (c) => assert.deepEqual(c.chips?.map((x: any) => x.label), ["9k tok"]),
		},
		{
			name: "missing currentTool",
			run: { id: "m5", label: "worker", state: "running", startedAt: now - 5_000, activity: { state: "active" } },
			check: (c) => assert.equal(c.chips, undefined),
		},
		{
			name: "missing startedAt and endedAt",
			run: { id: "m6", label: "worker", state: "complete" },
			check: (c) => {
				assert.equal(c.started_ms, undefined);
				assert.equal(c.ended_ms, undefined);
				assert.equal(c.badge, "Done");
			},
		},
		{
			name: "missing task and sessionName omits subtitle; [prompt redacted] never shown",
			run: { id: "m7", label: "worker", state: "running" },
			status: { steps: [{ index: 0, description: "[prompt redacted]", sessionName: "[prompt redacted]" }] },
			check: (c) => assert.equal(c.subtitle, undefined),
		},
		{
			name: "missing task falls back to step.sessionName",
			run: { id: "m8", label: "worker", state: "running" },
			status: { steps: [{ index: 0, sessionName: "Audit auth token rotation" }] },
			check: (c) => assert.equal(c.subtitle, "Audit auth token rotation"),
		},
		{
			name: "missing status.json altogether",
			run: { id: "m9", label: "worker", state: "running", startedAt: now - 1000 },
			check: (c) => {
				assert.equal(c.title, "worker");
				assert.equal(c.badge, "Running");
			},
		},
		{
			name: "missing label/agent falls back cleanly",
			run: { id: "m10", state: "running" },
			check: (c) => assert.equal(c.title, "subagent"),
		},
	];

	for (const tc of cases) {
		const statuses = tc.status ? new Map([[tc.run.id!, tc.status]]) : undefined;
		const { rows } = subagentCardRows({ runs: [tc.run], todos: [], shells: [], statuses }, now);
		assert.equal(rows.length, 2, `case ${tc.name}: expected header + 1 card`);
		tc.check(rows[1]);
	}
});

test("subagentCardRows: hostile task text sanitized + redacted; over-long run id mapped to short stable hash", () => {
	const now = 1_700_000_000_000;
	const secret = "sk-ant-api03-1234567890abcdefghijklmnopQRSTUVWXYZ1234567890";
	const hostileTask = `\x1b[31mFix\u202e\u200b\u2066 auth\x07\nusing token ${secret}\r\nsecond line`;
	const longId = "run-" + "x".repeat(90);
	const { rows, targets } = subagentCardRows(
		{
			runs: [{ id: longId, kind: "subagent", label: "deckhand.worker", state: "running", startedAt: now - 5_000 }],
			todos: [],
			shells: [],
			tasks: new Map([[longId, [hostileTask]]]),
		},
		now,
	);
	const card = rows[1];
	assert.ok(card.subtitle, "subtitle present");
	assert.ok(!card.subtitle!.includes(secret), "secret must be redacted");
	assert.ok(!/[\x00-\x1f\x7f\u200b\u202e\u2066]/.test(card.subtitle!), "control, ANSI, zero-width, and bidi chars stripped");
	assert.ok(card.id && card.id.length <= 64 && /^[A-Za-z0-9_.:-]+$/.test(card.id), `hashed id valid: ${card.id}`);
	assert.equal(card.id, subagentRowId(longId));
	assert.equal(targets.get(card.id!)?.runId, longId, "target lookup maps hashed id back to full runId");
});

test("SubagentStatusCache: validates path segments, enforces size cap, ignores symlinks/corrupt JSON, caches by mtime+size", () => {
	const dir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-sub-cache-"));
	try {
		const fp = writeRunStatus(dir, "run-1", { mode: "single", outputFile: "/tmp/a.log", steps: [{ index: 0, contextLimit: 200_000, tokens: { window: 50_000 } }] });
		writeRunStatus(dir, "run-bad", "{not valid json");
		writeRunStatus(dir, "run-huge", " ".repeat(300 * 1024));
		// Symlink status.json must be ignored.
		const targetFile = path.join(dir, "outside.json");
		fs.writeFileSync(targetFile, JSON.stringify({ outputFile: "/etc/passwd" }));
		fs.mkdirSync(path.join(dir, "run-link"));
		fs.symlinkSync(targetFile, path.join(dir, "run-link", "status.json"));

		let reads = 0;
		const cache = new SubagentStatusCache(dir, () => {
			reads += 1;
		});

		const m1 = cache.sync(["run-1", "run-bad", "run-huge", "run-link", "../escape", "a/b"]);
		assert.equal(m1.get("run-1")?.outputFile, "/tmp/a.log");
		assert.equal(m1.get("run-1")?.steps?.[0]?.tokens?.window, 50_000);
		assert.equal(m1.get("run-bad"), undefined);
		assert.equal(m1.get("run-huge"), undefined);
		assert.equal(m1.get("run-link"), undefined);
		assert.equal(m1.get("../escape"), undefined);
		assert.equal(m1.get("a/b"), undefined);
		const readsAfterFirst = reads;
		assert.ok(readsAfterFirst >= 1);

		// Second sync with unchanged mtime+size must NOT re-read run-1 or run-bad.
		cache.sync(["run-1", "run-bad"]);
		assert.equal(reads, readsAfterFirst, "mtime+size cache hit skips file reads");

		// Mutating file size/mtime causes exactly one fresh read.
		fs.writeFileSync(fp, JSON.stringify({ mode: "single", outputFile: "/tmp/b.log", steps: [{ index: 0, tokens: { window: 60_000 } }] }));
		const m3 = cache.sync(["run-1"]);
		assert.equal(m3.get("run-1")?.outputFile, "/tmp/b.log");
		assert.equal(reads, readsAfterFirst + 1);
	} finally {
		fs.rmSync(dir, { recursive: true, force: true });
	}
});

test("subagentTasksFromBranch: recovers single and multi-step task summaries across reload/resume", () => {
	const branch = [
		{
			type: "message",
			message: {
				role: "assistant",
				content: [
					{ type: "toolCall", id: "tc-1", name: "subagent", arguments: { agent: "deckhand.worker", task: "Implement cards\nwith tests\nline 3", async: true } },
					{ type: "toolCall", id: "tc-2", name: "subagent", arguments: { tasks: [{ agent: "a", task: "Task A" }, { agent: "b", task: "Task B\npart 2" }] } },
					{ type: "toolCall", id: "tc-3", name: "subagent", arguments: { action: "status", id: "run-1" } },
				],
			},
		},
		{ type: "message", message: { role: "toolResult", toolCallId: "tc-1", toolName: "subagent", isError: false, details: { asyncId: "run-1" } } },
		{ type: "message", message: { role: "toolResult", toolCallId: "tc-2", toolName: "subagent", isError: false, details: { runId: "run-2" } } },
		{ type: "message", message: { role: "toolResult", toolCallId: "tc-3", toolName: "subagent", isError: false, details: { runId: "run-1" } } },
	];
	const recovered = subagentTasksFromBranch(branch);
	assert.deepEqual(recovered.get("run-1"), ["Implement cards with tests"]);
	assert.deepEqual(recovered.get("run-2"), ["Task A", "Task B part 2"]);
});

test("panels extension: subagent actions (open fallbacks, interrupt vs stop, finished/unknown refusal, control-event, branch reload, readonly guard)", async (t) => {
	const realSetTimeout = globalThis.setTimeout;
	t.mock.method(
		globalThis,
		"setTimeout",
		((fn: (...a: any[]) => void, ms?: number, ...a: any[]) => realSetTimeout(fn, ms === 250 ? 5 : ms, ...a)) as any,
	);

	const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-sub-ext-"));
	const asyncRoot = path.join(tmpDir, "async-subagent-runs");
	const out1 = path.join(tmpDir, "run1.out.md");
	const trans2 = path.join(tmpDir, "run2.transcript.md");
	const sess3 = path.join(tmpDir, "run3.session.jsonl");
	fs.writeFileSync(out1, "output 1\n");
	fs.writeFileSync(trans2, "transcript 2\n");
	fs.writeFileSync(sess3, '{"type":"session"}\n');

	writeRunStatus(asyncRoot, "run-native", { mode: "single", outputFile: out1, steps: [{ index: 0, outputFile: out1, tokens: { window: 42_000 }, contextLimit: 200_000 }] });
	writeRunStatus(asyncRoot, "run-extcli", {
		mode: "single",
		outputFile: path.join(tmpDir, "missing.out"),
		steps: [{ index: 0, runner: { type: "external-cli" }, transcriptPath: trans2 }],
	});
	writeRunStatus(asyncRoot, "run-wf", { mode: "workflow", sessionFile: sess3, steps: [{ index: 0, sessionFile: sess3 }] });
	writeRunStatus(asyncRoot, "run-missing", { mode: "single", outputFile: path.join(tmpDir, "gone.out") });
	writeRunStatus(asyncRoot, "run-done", { mode: "single", outputFile: out1 });

	const prevSock = process.env.DECKHAND_SOCKET;
	const prevTok = process.env.DECKHAND_TOKEN;
	const prevRoot = process.env.PI_SUBAGENTS_TEMP_ROOT;
	const prevRo = process.env.PI_KIT_READONLY;
	forgetDeckhandEnv();
	process.env.DECKHAND_SOCKET = "/tmp/fake-sub-cards.sock";
	process.env.DECKHAND_TOKEN = "tok-sub-cards";
	process.env.PI_SUBAGENTS_TEMP_ROOT = tmpDir;
	delete process.env.PI_KIT_READONLY;

	const f = fakePi();
	const published: any[][] = [];
	const rpcCalls: any[] = [];
	const showCalls: any[] = [];
	let currentRuns: Run[] = [
		{ id: "run-native", kind: "subagent", label: "deckhand.worker", state: "running", startedAt: Date.now() - 20_000 },
		{ id: "run-extcli", kind: "subagent", label: "codex", state: "running", startedAt: Date.now() - 15_000 },
		{ id: "run-wf", kind: "workflow", label: "pipeline", state: "running", startedAt: Date.now() - 10_000 },
		{ id: "run-missing", kind: "subagent", label: "deckhand.reviewer", state: "running", startedAt: Date.now() - 5_000 },
		{ id: "run-done", kind: "subagent", label: "deckhand.worker", state: "complete", startedAt: Date.now() - 40_000, endedAt: Date.now() - 5_000 },
	];

	f.pi.events.on(PANELS_EVENT, (list: any[]) => published.push(list));
	f.pi.events.on("subagents:rpc:v1:request", (req: any) => {
		rpcCalls.push(req);
		if (req.method === "status") {
			f.pi.events.emit(`subagents:rpc:v1:reply:${req.requestId}`, { success: true, data: { asyncSnapshot: { runs: currentRuns } } });
		} else {
			f.pi.events.emit(`subagents:rpc:v1:reply:${req.requestId}`, { success: true, data: { message: `${req.method} ok` } });
		}
	});
	f.pi.events.on(COMMAND_EVENT, (req: any) => {
		showCalls.push(req.command);
		f.pi.events.emit(`${COMMAND_EVENT}:reply:${req.requestId}`, { result: { ok: true, created_id: 77 } });
	});

	const dispatch = (row: string, action = "default") =>
		new Promise<any>((resolve) => {
			const req = { panel: "subagents", row, action, handled: false, reply: resolve };
			f.pi.events.emit(PANEL_ACTION_EVENT, req);
			assert.equal(req.handled, true, `subagents action ${row}/${action} handled`);
		});

	try {
		const { default: panelsExt } = await import("../extensions/panels/index.ts");
		panelsExt(f.pi);

		// Simulate reload/resume with branch containing subagent tool call.
		const branch = [
			{ type: "message", message: { role: "assistant", content: [{ type: "toolCall", id: "tc1", name: "subagent", arguments: { agent: "deckhand.worker", task: "Recovered after reload" } }] } },
			{ type: "message", message: { role: "toolResult", toolCallId: "tc1", toolName: "subagent", isError: false, details: { asyncId: "run-native" } } },
		];
		await f.fire("session_start", {}, f.ctx({ sessionManager: { getSessionId: () => "s1", getSessionFile: () => "", getBranch: () => branch } }));
		f.pi.events.emit(MODE_EVENT, true);
		await new Promise((r) => realSetTimeout(r, 40));

		// Check recovered subtitle + Interrupt vs Stop declarations on published cards.
		const subRows = published.at(-1)?.find((p) => p.panel === "subagents")?.rows ?? [];
		const nativeCard = subRows.find((r: any) => r.id === "run-native");
		const extCard = subRows.find((r: any) => r.id === "run-extcli");
		const wfCard = subRows.find((r: any) => r.id === "run-wf");
		assert.equal(nativeCard?.subtitle, "Recovered after reload");
		assert.deepEqual(nativeCard?.actions, [{ id: "interrupt", label: "Interrupt", tone: "warning", confirm: true }]);
		assert.deepEqual(extCard?.actions, [{ id: "stop", label: "Stop", tone: "error", confirm: true }]);
		assert.deepEqual(wfCard?.actions, [{ id: "stop", label: "Stop", tone: "error", confirm: true }]);

		// subagent:control-event with supervisor_request marks card "Waiting on supervisor" (warning).
		f.pi.events.emit("subagent:control-event", { event: { type: "needs_attention", reason: "supervisor_request", runId: "run-native" } });
		await new Promise((r) => realSetTimeout(r, 40));
		const afterCtrl = published.at(-1)?.find((p) => p.panel === "subagents")?.rows ?? [];
		assert.equal(afterCtrl[1]?.id, "run-native"); // sorted first!
		assert.equal(afterCtrl[1]?.badge, "Waiting on supervisor");
		assert.equal(afterCtrl[1]?.tone, "warning");

		// Open fallbacks: outputFile -> transcriptPath -> sessionFile -> missing file error.
		assert.deepEqual(await dispatch("run-native", "default"), { ok: true, data: { focus_tab_id: 77 } });
		assert.deepEqual(showCalls.at(-1), { type: "show_file", path: out1 });

		assert.deepEqual(await dispatch("run-extcli", "default"), { ok: true, data: { focus_tab_id: 77 } });
		assert.deepEqual(showCalls.at(-1), { type: "show_file", path: trans2 });

		assert.deepEqual(await dispatch("run-wf", "default"), { ok: true, data: { focus_tab_id: 77 } });
		assert.deepEqual(showCalls.at(-1), { type: "show_file", path: sess3 });

		const rMissing = await dispatch("run-missing", "default");
		assert.equal(rMissing.ok, false);
		assert.match(rMissing.error, /no longer on disk|not found/i);

		// Interrupt on native pi child; Stop on external-cli and workflow; mismatched action refused.
		assert.deepEqual(await dispatch("run-native", "interrupt"), { ok: true });
		assert.equal(rpcCalls.at(-1)?.method, "interrupt");
		assert.deepEqual(rpcCalls.at(-1)?.params, { id: "run-native" });

		assert.deepEqual(await dispatch("run-extcli", "stop"), { ok: true });
		assert.equal(rpcCalls.at(-1)?.method, "stop");
		assert.deepEqual(rpcCalls.at(-1)?.params, { id: "run-extcli" });

		const rMismatch = await dispatch("run-extcli", "interrupt");
		assert.equal(rMismatch.ok, false);

		// Finished run refused; unknown row refused.
		const rDone = await dispatch("run-done", "interrupt");
		assert.equal(rDone.ok, false);
		assert.match(rDone.error, /already finished/i);

		const rUnknown = await dispatch("does-not-exist", "default");
		assert.equal(rUnknown.ok, false);

		await f.fire("session_shutdown");

		// Read-only session guard: PI_KIT_READONLY=1 refuses subagent card actions and emits plain rows only.
		process.env.PI_KIT_READONLY = "1";
		const fRo = fakePi();
		const roPublished: any[][] = [];
		fRo.pi.events.on(PANELS_EVENT, (list: any[]) => roPublished.push(list));
		fRo.pi.events.on("subagents:rpc:v1:request", (req: any) => {
			if (req.method === "status") fRo.pi.events.emit(`subagents:rpc:v1:reply:${req.requestId}`, { success: true, data: { asyncSnapshot: { runs: currentRuns } } });
		});
		panelsExt(fRo.pi);
		await fRo.fire("session_start", {}, fRo.ctx());
		fRo.pi.events.emit(MODE_EVENT, true);
		await new Promise((r) => realSetTimeout(r, 40));
		const roRows = roPublished.at(-1)?.find((p) => p.panel === "subagents")?.rows ?? [];
		assert.ok(roRows.length > 0 && roRows.every((r: any) => !r.actions && !r.clickable), "read-only session omits interactive subagent actions");
		const roReq = { panel: "subagents", row: "run-native", action: "default", handled: false, reply: () => {} };
		fRo.pi.events.emit(PANEL_ACTION_EVENT, roReq);
		assert.equal(roReq.handled, false, "read-only session does not handle subagent panel actions");
		await fRo.fire("session_shutdown");
	} finally {
		await f.fire("session_shutdown");
		if (prevSock === undefined) delete process.env.DECKHAND_SOCKET;
		else process.env.DECKHAND_SOCKET = prevSock;
		if (prevTok === undefined) delete process.env.DECKHAND_TOKEN;
		else process.env.DECKHAND_TOKEN = prevTok;
		if (prevRoot === undefined) delete process.env.PI_SUBAGENTS_TEMP_ROOT;
		else process.env.PI_SUBAGENTS_TEMP_ROOT = prevRoot;
		if (prevRo === undefined) delete process.env.PI_KIT_READONLY;
		else process.env.PI_KIT_READONLY = prevRo;
		forgetDeckhandEnv();
		fs.rmSync(tmpDir, { recursive: true, force: true });
	}
});
