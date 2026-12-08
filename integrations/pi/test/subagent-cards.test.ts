import assert from "node:assert/strict";
import fs from "node:fs";
import { registerHooks } from "node:module";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { COMMAND_EVENT, forgetDeckhandEnv, MODE_EVENT, PANEL_ACTION_EVENT, PANELS_EVENT } from "../lib/protocol.ts";
import { capPanelRows, deskPanels, PANEL_TEXT_MAX, type Run } from "../lib/rows.ts";
import {
	ATTENTION_GRACE_MS,
	controlActionFor,
	pruneAttention,
	resolveSubagentFile,
	SUBAGENT_CARDS_MAX,
	SubagentStatusCache,
	subagentCardRows,
	subagentCardTasks,
	subagentCardTasksFromBranch,
	subagentRowId,
	subagentSessionDirs,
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

/** Real pi-subagents 0.84.0 single-run snapshot shape: step:0 carries model, thinking, and activity. */
function singleRun(opts: {
	id: string;
	agent: string;
	state: string;
	stepState?: string;
	startedAt?: number;
	updatedAt?: number;
	endedAt?: number;
	model?: string;
	thinking?: string;
	activity?: Run["activity"];
	stepChildren?: Run[];
	runChildren?: Run[];
}): Run {
	const step: Run = {
		id: "step:0",
		kind: "step",
		label: opts.agent,
		agent: opts.agent,
		state: opts.stepState ?? opts.state,
		...(opts.model ? { model: opts.model } : {}),
		...(opts.thinking ? { thinking: opts.thinking } : {}),
		...(opts.startedAt !== undefined ? { startedAt: opts.startedAt } : {}),
		...(opts.updatedAt !== undefined ? { updatedAt: opts.updatedAt } : {}),
		...(opts.endedAt !== undefined ? { endedAt: opts.endedAt } : {}),
		...(opts.activity ? { activity: opts.activity } : {}),
		...(opts.stepChildren ? { children: opts.stepChildren } : {}),
	};
	return {
		id: opts.id,
		kind: "subagent",
		label: opts.agent,
		state: opts.state,
		...(opts.startedAt !== undefined ? { startedAt: opts.startedAt } : {}),
		...(opts.updatedAt !== undefined ? { updatedAt: opts.updatedAt } : {}),
		...(opts.endedAt !== undefined ? { endedAt: opts.endedAt } : {}),
		children: [step, ...(opts.runChildren ?? [])],
	};
}

function writeRunStatus(root: string, runId: string, body: unknown): string {
	const dir = path.join(root, runId);
	fs.mkdirSync(dir, { recursive: true });
	const fp = path.join(dir, "status.json");
	fs.writeFileSync(fp, typeof body === "string" ? body : JSON.stringify(body), "utf8");
	return fp;
}

test("controlActionFor: table-driven decision table (whole-run actions only, no child-id paths)", () => {
	const table: {
		name: string;
		input: Parameters<typeof controlActionFor>[0];
		want?: { id: "interrupt" | "stop-run"; label: string; tone: "warning" | "error" };
	}[] = [
		{
			name: "single native running -> Interrupt",
			input: { runKind: "subagent", runState: "running", stepState: "running", isMultiStep: false },
			want: { id: "interrupt", label: "Interrupt", tone: "warning" },
		},
		{
			name: "single native running with queued step -> Stop run",
			input: { runKind: "subagent", runState: "running", stepState: "queued", isMultiStep: false },
			want: { id: "stop-run", label: "Stop run", tone: "error" },
		},
		{
			name: "single native queued -> Stop run",
			input: { runKind: "subagent", runState: "queued", stepState: "queued", isMultiStep: false },
			want: { id: "stop-run", label: "Stop run", tone: "error" },
		},
		{
			name: "single native paused -> Stop run",
			input: { runKind: "subagent", runState: "paused", stepState: "paused", isMultiStep: false },
			want: { id: "stop-run", label: "Stop run", tone: "error" },
		},
		{
			name: "single external-cli (stop:true) -> Stop run",
			input: { runKind: "subagent", runState: "running", stepState: "running", isMultiStep: false, runnerType: "external-cli", runnerStop: true },
			want: { id: "stop-run", label: "Stop run", tone: "error" },
		},
		{
			name: "external-job -> no action",
			input: { runKind: "subagent", runState: "running", stepState: "running", isMultiStep: false, runnerType: "external-job", runnerStop: false },
			want: undefined,
		},
		{
			name: "external-cli with capabilities.stop=false -> no action",
			input: { runKind: "subagent", runState: "running", stepState: "running", isMultiStep: false, runnerType: "external-cli", runnerStop: false },
			want: undefined,
		},
		{
			name: "single-card workflow running -> Stop run",
			input: { runKind: "workflow", runState: "running", stepState: "running", isMultiStep: false, statusMode: "workflow" },
			want: { id: "stop-run", label: "Stop run", tone: "error" },
		},
		{
			name: "multi-step workflow running step -> Stop whole run",
			input: { runKind: "workflow", runState: "running", stepState: "running", isMultiStep: true, statusMode: "workflow" },
			want: { id: "stop-run", label: "Stop whole run", tone: "error" },
		},
		{
			name: "multi-step workflow queued/lane-plan step -> Stop whole run",
			input: { runKind: "workflow", runState: "running", stepState: "queued", isMultiStep: true, statusMode: "workflow" },
			want: { id: "stop-run", label: "Stop whole run", tone: "error" },
		},
		{
			name: "multi-step workflow detached/paused step -> Stop whole run",
			input: { runKind: "workflow", runState: "running", stepState: "paused", isMultiStep: true, statusMode: "workflow" },
			want: { id: "stop-run", label: "Stop whole run", tone: "error" },
		},
		{
			name: "multi-step workflow paused run -> Stop whole run",
			input: { runKind: "workflow", runState: "paused", stepState: "paused", isMultiStep: true, statusMode: "workflow" },
			want: { id: "stop-run", label: "Stop whole run", tone: "error" },
		},
		{
			name: "multi-step workflow done step while workflow still running -> Stop whole run",
			input: { runKind: "workflow", runState: "running", stepState: "complete", isMultiStep: true, statusMode: "workflow" },
			want: { id: "stop-run", label: "Stop whole run", tone: "error" },
		},
		{
			name: "finished single run -> no action",
			input: { runKind: "subagent", runState: "complete", stepState: "complete", isMultiStep: false },
			want: undefined,
		},
		{
			name: "finished multi-step workflow -> no action",
			input: { runKind: "workflow", runState: "failed", stepState: "failed", isMultiStep: true, statusMode: "workflow" },
			want: undefined,
		},
	];
	for (const tc of table) {
		assert.deepEqual(controlActionFor(tc.input), tc.want, tc.name);
	}
});

test("subagentCardRows: real-shape single runs, all states, nested counts, copy_id, and plain fallback with task", () => {
	const now = 1_700_000_100_000;
	const runs: Run[] = [
		singleRun({
			id: "run-wait",
			agent: "deckhand.worker",
			state: "running",
			startedAt: now - 30_000,
			model: "anthropic/claude-sonnet-4-5",
			thinking: "high",
			activity: { state: "needs_attention", currentTool: "contact_supervisor" },
			stepChildren: [{ id: "nest-1", kind: "subagent", label: "researcher", state: "running" }],
			runChildren: [
				{ id: "nest-2", kind: "subagent", label: "verifier", state: "complete" },
				{ id: "host-1", kind: "host-step", label: "check", state: "complete" },
			],
		}),
		singleRun({
			id: "run-attn",
			agent: "deckhand.reviewer",
			state: "running",
			startedAt: now - 20_000,
			activity: { state: "needs_attention", currentTool: "bash" },
		}),
		singleRun({
			id: "run-live",
			agent: "deckhand.worker",
			state: "running",
			startedAt: now - 15_000,
			model: "openai/gpt-5",
			thinking: "medium",
			activity: { currentTool: "edit" },
		}),
		singleRun({
			id: "run-progress",
			agent: "deckhand.worker",
			state: "running",
			startedAt: now - 12_000,
			activity: { currentTool: "contact_supervisor" },
		}),
		singleRun({ id: "run-queued", agent: "deckhand.researcher", state: "pending", startedAt: now - 10_000 }),
		singleRun({ id: "run-paused", agent: "deckhand.simplifier", state: "paused", startedAt: now - 50_000, activity: { state: "needs_attention" } }),
		singleRun({ id: "run-done", agent: "deckhand.worker", state: "complete", startedAt: now - 90_000, endedAt: now - 60_000 }),
		singleRun({ id: "run-partial", agent: "deckhand.worker", state: "partial", startedAt: now - 85_000, endedAt: now - 50_000 }),
		singleRun({ id: "run-fail", agent: "deckhand.reviewer", state: "failed", startedAt: now - 80_000, endedAt: now - 40_000 }),
		singleRun({ id: "run-rej", agent: "deckhand.reviewer", state: "rejected", startedAt: now - 75_000, endedAt: now - 35_000 }),
		singleRun({ id: "run-stop", agent: "deckhand.worker", state: "stopped", startedAt: now - 70_000, endedAt: now - 30_000 }),
	];

	const stepTasks = new Map<string, Map<string, string>>([
		["run-wait", new Map([["", "Fix the right sidebar layout\nand verify narrow width"]])],
		["run-live", new Map([["", "Refactor status cache"]])],
	]);
	const statuses = new Map<string, any>([
		[
			"run-wait",
			{
				mode: "single",
				outputFile: "/tmp/out-wait.md",
				totalTokens: { window: 42_000, total: 80_000 },
				steps: [{ agent: "deckhand.worker", tokens: { window: 42_000 }, contextLimit: 200_000 }],
			},
		],
		[
			"run-live",
			{
				mode: "single",
				outputFile: "/tmp/out-live.md",
				steps: [{ agent: "deckhand.worker", tokens: { window: 12_500 } }],
			},
		],
	]);
	const attention = new Map<string, { kind: "supervisor" | "attention"; at: number; seen: boolean }>([
		["run-wait:step:0", { kind: "supervisor", at: now - 1000, seen: true }],
		["run-paused:step:0", { kind: "supervisor", at: now - 1000, seen: true }],
	]);

	const { rows } = subagentCardRows({ runs, todos: [], shells: [], stepTasks, statuses, attention }, now);
	assert.deepEqual(rows[0], { text: "Subagents · 4 running", head: true });
	const cards = rows.slice(1);
	assert.equal(cards.length, 13); // 11 top-level runs + 2 expanded nested children of run-wait

	assert.deepEqual(
		cards.filter((c) => !c.indent).map((c) => [c.id, c.copy_id, c.badge, c.tone]),
		[
			["run-attn", "run-attn", "Needs attention", "warning"],
			["run-wait", "run-wait", "Waiting on supervisor", "warning"],
			["run-queued", "run-queued", "Queued", "muted"],
			["run-progress", "run-progress", "Running", "accent"],
			["run-live", "run-live", "Running", "accent"],
			["run-paused", "run-paused", "Paused", "warning"],
			["run-stop", "run-stop", "Stopped", "muted"],
			["run-rej", "run-rej", "Rejected", "error"],
			["run-fail", "run-fail", "Failed", "error"],
			["run-partial", "run-partial", "Partial", "warning"],
			["run-done", "run-done", "Done", "success"],
		],
	);

	const waitCard = cards.find((c) => c.id === "run-wait")!;
	assert.equal(waitCard.title, "deckhand.worker");
	assert.equal(waitCard.subtitle, "Fix the right sidebar layout and verify narrow width");
	assert.match(waitCard.text, /Fix the right sidebar layout and verify narrow width/);
	assert.ok(Buffer.byteLength(waitCard.text, "utf8") <= PANEL_TEXT_MAX);
	assert.deepEqual(
		waitCard.chips?.map((ch) => ch.label),
		["claude-sonnet-4-5", "high", "42k/200k", "+2 nested"],
	);
	assert.equal(waitCard.progress, 0.21);
	assert.equal(waitCard.progress_tone, "dim");
	assert.equal(waitCard.group_id, "run-wait");
	assert.deepEqual(waitCard.actions, [
		{ id: "reply", label: "Reply to supervisor…", tone: "warning", prompt: "Reply to supervisor…" },
		{ id: "toggle-group", label: "Collapse nested", tone: "muted" },
		{ id: "interrupt", label: "Interrupt", tone: "warning", confirm: true },
	]);
	const nestedCards = cards.filter((c) => c.indent === 1 && c.group_id === "run-wait");
	assert.equal(nestedCards.length, 2, "nested children expand inline under run-wait");

	const liveCard = cards.find((c) => c.id === "run-live")!;
	assert.equal(liveCard.text, "● deckhand.worker 15s · edit — Refactor status cache");
	assert.deepEqual(
		liveCard.chips?.map((ch) => ch.label),
		["gpt-5", "medium", "13k tok", "edit"],
	);
	assert.deepEqual(liveCard.actions, [
		{ id: "steer", label: "Steer…", tone: "accent", prompt: "Steer subagent…" },
		{ id: "interrupt", label: "Interrupt", tone: "warning", confirm: true },
	]);

	assert.deepEqual(cards.find((c) => c.id === "run-queued")!.actions, [{ id: "stop-run", label: "Stop run", tone: "error", confirm: true }]);
	assert.deepEqual(cards.find((c) => c.id === "run-paused")!.actions, [
		{ id: "resume", label: "Resume…", tone: "accent", prompt: "Follow-up prompt…" },
		{ id: "stop-run", label: "Stop run", tone: "error", confirm: true },
	]);
	for (const id of ["run-done", "run-partial", "run-fail", "run-rej", "run-stop"]) {
		assert.deepEqual(
			cards.find((c) => c.id === id)!.actions,
			[{ id: "resume", label: "Resume…", tone: "accent", prompt: "Follow-up prompt…" }],
			`${id} offers Resume… and no destructive control action`,
		);
	}
});

test("subagentCardTasks + subagentCardRows: real workflow shapes for tasks (task-1..N) and chain (step-N, step-N-M), duplicate keys, copy_id=runId, and '+N more' card-only count", () => {
	const now = 1_700_000_500_000;

	// 1. tasks: [A, B] -> workflow keys task-1, task-2; every card copies workflow runId and offers "Stop whole run".
	const tasksParsed = subagentCardTasks(
		{ tasks: [{ agent: "deckhand.worker", task: "Implement slice A\nwith tests" }, { agent: "deckhand.worker", task: "Implement slice B" }] },
		{ asyncId: "wf-tasks" },
	);
	assert.ok(tasksParsed);
	assert.equal(tasksParsed![0], "wf-tasks");
	assert.equal(tasksParsed![1].get("task-1"), "Implement slice A with tests");
	assert.equal(tasksParsed![1].get("task-2"), "Implement slice B");

	const wfTasksRun: Run = {
		id: "wf-tasks",
		kind: "workflow",
		label: "deckhand.worker, deckhand.worker",
		state: "running",
		startedAt: now - 40_000,
		children: [
			{ id: "task-1", kind: "step", label: "task-1", agent: "deckhand.worker", model: "claude-sonnet-4", thinking: "high", state: "complete", startedAt: now - 40_000, endedAt: now - 20_000 },
			{ id: "task-2", kind: "step", label: "task-2", agent: "deckhand.worker", model: "gpt-5", state: "running", startedAt: now - 20_000, activity: { currentTool: "read" } },
		],
	};
	const wfTasksStatus = new Map<string, any>([
		[
			"wf-tasks",
			{
				mode: "workflow",
				steps: [
					{ workflowKey: "task-1", runId: "child-t1", agent: "deckhand.worker", sessionName: "Fallback A" },
					{ workflowKey: "task-2", runId: "child-t2", agent: "deckhand.worker", sessionName: "Fallback B" },
				],
			},
		],
	]);
	const { rows: tRows } = subagentCardRows({ runs: [wfTasksRun], todos: [], shells: [], stepTasks: new Map([tasksParsed!]), statuses: wfTasksStatus }, now);
	assert.equal(tRows.length, 4); // section head + grouping header + 2 leaf cards
	assert.match(tRows[1].text, /^● workflow · 2 agents 40s/);
	assert.equal(tRows[2].id, "wf-tasks:task-2");
	assert.equal(tRows[2].copy_id, "wf-tasks", "Copy id always copies the workflow runId");
	assert.equal(tRows[2].title, "deckhand.worker · task-2");
	assert.equal(tRows[2].subtitle, "Implement slice B");
	assert.match(tRows[2].text, /^  ● deckhand\.worker · task-2 20s · read — Implement slice B$/);
	assert.deepEqual(tRows[2].actions, [
		{ id: "steer", label: "Steer…", tone: "accent", prompt: "Steer subagent…" },
		{ id: "stop-run", label: "Stop whole run", tone: "error", confirm: true },
	]);
	assert.equal(tRows[3].id, "wf-tasks:task-1");
	assert.equal(tRows[3].copy_id, "wf-tasks");
	assert.equal(tRows[3].subtitle, "Implement slice A with tests");
	assert.deepEqual(tRows[3].actions, [
		{ id: "resume", label: "Resume…", tone: "accent", prompt: "Follow-up prompt…" },
		{ id: "stop-run", label: "Stop whole run", tone: "error", confirm: true },
	]);

	// 2. chain: [A, {parallel:[B, C]}, D] -> real 0.84.0 workflow keys step-1, step-2-1, step-2-2, step-3.
	const chainParsed = subagentCardTasks(
		{
			chain: [
				{ agent: "a", task: "Task A" },
				{ parallel: [{ agent: "b", task: "Task B" }, { agent: "c", task: "Task C" }] },
				{ agent: "d", task: "Task D" },
			],
		},
		{ asyncId: "wf-chain" },
	);
	assert.ok(chainParsed);
	const wfChainRun: Run = {
		id: "wf-chain",
		kind: "workflow",
		label: "a, b, c, +1 more",
		state: "running",
		startedAt: now - 10_000,
		children: [
			{ id: "step-1", kind: "step", label: "step-1", agent: "a", state: "complete", startedAt: now - 10_000, endedAt: now - 8_000 },
			{ id: "step-2-1", kind: "step", label: "step-2-1", agent: "b", state: "complete", startedAt: now - 8_000, endedAt: now - 5_000 },
			{ id: "step-2-2", kind: "step", label: "step-2-2", agent: "c", state: "running", startedAt: now - 8_000 },
			{ id: "step-3", kind: "step", label: "step-3", agent: "d", state: "queued" },
		],
	};
	const { rows: chRows } = subagentCardRows({ runs: [wfChainRun], todos: [], shells: [], stepTasks: new Map([chainParsed!]) }, now);
	const byId = new Map(chRows.filter((r) => r.id).map((r) => [r.id!, r.subtitle]));
	assert.equal(byId.get("wf-chain:step-1"), "Task A");
	assert.equal(byId.get("wf-chain:step-2-1"), "Task B");
	assert.equal(byId.get("wf-chain:step-2-2"), "Task C");
	assert.equal(byId.get("wf-chain:step-3"), "Task D");

	// 3. N5: Two steps with the SAME workflowKey ("review") get distinct row ids (disambiguated by step runId) and open their own files.
	const dupWf: Run = {
		id: "wf-dup",
		kind: "workflow",
		label: "deckhand.reviewer, deckhand.reviewer",
		state: "running",
		startedAt: now - 10_000,
		children: [
			{ id: "review", kind: "step", label: "review", agent: "deckhand.reviewer", state: "complete", startedAt: now - 10_000, endedAt: now - 6_000 },
			{ id: "review", kind: "step", label: "review", agent: "deckhand.reviewer", state: "running", startedAt: now - 5_000 },
		],
	};
	const dupStatus = new Map<string, any>([
		[
			"wf-dup",
			{
				mode: "workflow",
				steps: [
					{ workflowKey: "review", runId: "child-aaa11111", agent: "deckhand.reviewer", sessionFile: "/tmp/s1.jsonl" },
					{ workflowKey: "review", runId: "child-bbb22222", agent: "deckhand.reviewer", sessionFile: "/tmp/s2.jsonl" },
				],
			},
		],
	]);
	const { rows: dupRows, targets: dupTargets } = subagentCardRows({ runs: [dupWf], todos: [], shells: [], statuses: dupStatus }, now);
	const dupCards = dupRows.filter((r) => r.id && r.indent === 1);
	assert.equal(dupCards.length, 2);
	assert.notEqual(dupCards[0].id, dupCards[1].id, "duplicate workflowKey steps must have distinct row ids");
	assert.equal(dupCards[0].copy_id, "wf-dup");
	assert.equal(dupCards[1].copy_id, "wf-dup");
	const files = new Set(dupCards.map((c) => dupTargets.get(c.id!)?.sessionFile));
	assert.deepEqual(files, new Set(["/tmp/s1.jsonl", "/tmp/s2.jsonl"]));

	// 4. N1: "+N more" counts ONLY cards truncated past SUBAGENT_CARDS_MAX (24).
	const runs30: Run[] = Array.from({ length: 30 }, (_, i) =>
		singleRun({ id: `run-${String(i).padStart(2, "0")}`, agent: `worker-${i}`, state: "running", startedAt: now - (30 - i) * 1000 }),
	);
	assert.equal(SUBAGENT_CARDS_MAX, 24);
	const panel = deskPanels({ runs: runs30, todos: [], shells: [] }, now)[0];
	assert.equal(panel.rows.length, 1 + 24 + 1);
	assert.deepEqual(panel.rows.at(-1), { text: "+6 more", tone: "muted" });
	assert.deepEqual(capPanelRows(panel.rows).at(-1), { text: "+6 more", tone: "muted" });
});

test("S2 pruneAttention: grace window keeps unseen control event across early snapshot, marks seen once observed, drops immediately when cleared", () => {
	const t0 = 1_700_000_000_000;
	const attn = new Map<string, { kind: "supervisor" | "attention"; at: number; seen: boolean }>([
		["run-1:step:0", { kind: "supervisor", at: t0, seen: false }],
		["run-stale:step:0", { kind: "supervisor", at: t0 - ATTENTION_GRACE_MS - 10, seen: false }],
	]);
	// Early snapshot (50ms later) does not show needs_attention yet -> run-1 kept (unseen within grace), run-stale expired.
	const earlyRun = singleRun({ id: "run-1", agent: "worker", state: "running", startedAt: t0 - 1000, activity: {} });
	pruneAttention(attn, [earlyRun], undefined, t0 + 50);
	assert.equal(attn.get("run-1:step:0")?.seen, false, "unseen entry kept within grace");
	assert.equal(attn.has("run-stale:step:0"), false, "unseen entry past grace dropped");

	// Next snapshot shows needs_attention -> entry marked seen and badge is "Waiting on supervisor".
	const waitRun = singleRun({ id: "run-1", agent: "worker", state: "running", startedAt: t0 - 1000, activity: { state: "needs_attention", currentTool: "contact_supervisor" } });
	pruneAttention(attn, [waitRun], undefined, t0 + 120);
	assert.equal(attn.get("run-1:step:0")?.seen, true);
	const waitCards = subagentCardRows({ runs: [waitRun], todos: [], shells: [], attention: attn }, t0 + 120).rows;
	assert.equal(waitCards[1].badge, "Waiting on supervisor");

	// Supervisor replies -> snapshot clears needs_attention -> entry was seen, so dropped IMMEDIATELY even though still inside grace!
	pruneAttention(attn, [earlyRun], undefined, t0 + 200);
	assert.equal(attn.has("run-1:step:0"), false, "seen entry dropped immediately once needs_attention clears");
	const afterCards = subagentCardRows({ runs: [earlyRun], todos: [], shells: [], attention: attn }, t0 + 200).rows;
	assert.equal(afterCards[1].badge, "Running");
});

test("subagentCardRows: every optional field missing removes only its chip/field, never breaks the panel (real shapes)", () => {
	const now = 1_700_000_000_000;
	const cases: { name: string; run: Run; status?: any; check: (card: any) => void }[] = [
		{
			name: "missing model",
			run: singleRun({ id: "m1", agent: "worker", state: "running", startedAt: now - 5_000, thinking: "high" }),
			check: (c) => assert.deepEqual(c.chips?.map((x: any) => x.label), ["high"]),
		},
		{
			name: "missing thinking",
			run: singleRun({ id: "m2", agent: "worker", state: "running", startedAt: now - 5_000, model: "claude-sonnet-4" }),
			check: (c) => assert.deepEqual(c.chips?.map((x: any) => x.label), ["claude-sonnet-4"]),
		},
		{
			name: "missing tokens & contextLimit",
			run: singleRun({ id: "m3", agent: "worker", state: "running", startedAt: now - 5_000 }),
			status: { mode: "single", steps: [{ agent: "worker" }] },
			check: (c) => assert.equal(c.chips, undefined),
		},
		{
			name: "missing contextLimit with window tokens",
			run: singleRun({ id: "m4", agent: "worker", state: "running", startedAt: now - 5_000 }),
			status: { mode: "single", steps: [{ agent: "worker", tokens: { window: 9_400 } }] },
			check: (c) => assert.deepEqual(c.chips?.map((x: any) => x.label), ["9k tok"]),
		},
		{
			name: "missing currentTool",
			run: singleRun({ id: "m5", agent: "worker", state: "running", startedAt: now - 5_000, activity: { state: "active_long_running" } }),
			check: (c) => assert.equal(c.chips, undefined),
		},
		{
			name: "missing startedAt and endedAt",
			run: singleRun({ id: "m6", agent: "worker", state: "complete" }),
			check: (c) => {
				assert.equal(c.started_ms, undefined);
				assert.equal(c.ended_ms, undefined);
				assert.equal(c.badge, "Done");
			},
		},
		{
			name: "missing task and sessionName omits subtitle; [prompt redacted] never shown",
			run: singleRun({ id: "m7", agent: "worker", state: "running" }),
			status: { mode: "single", steps: [{ agent: "worker", description: "[prompt redacted]", sessionName: "[prompt redacted]" }] },
			check: (c) => assert.equal(c.subtitle, undefined),
		},
		{
			name: "missing task falls back to step.sessionName",
			run: singleRun({ id: "m8", agent: "worker", state: "running" }),
			status: { mode: "single", steps: [{ agent: "worker", sessionName: "Audit auth token rotation" }] },
			check: (c) => assert.equal(c.subtitle, "Audit auth token rotation"),
		},
		{
			name: "missing status.json altogether",
			run: singleRun({ id: "m9", agent: "worker", state: "running", startedAt: now - 1000 }),
			check: (c) => {
				assert.equal(c.title, "worker");
				assert.equal(c.badge, "Running");
			},
		},
		{
			name: "missing label/agent and children falls back cleanly",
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

test("subagentCardRows: hostile task text sanitized + redacted; over-long run id hashed for row.id while copy_id keeps real runId", () => {
	const now = 1_700_000_000_000;
	const secret = "sk-ant-api03-1234567890abcdefghijklmnopQRSTUVWXYZ1234567890";
	const hostileTask = `\x1b[31mFix\u202e\u200b\u2066 auth\x07\nusing token ${secret}\r\nsecond line`;
	const longId = "run-" + "x".repeat(90);
	const { rows, targets } = subagentCardRows(
		{
			runs: [singleRun({ id: longId, agent: "deckhand.worker", state: "running", startedAt: now - 5_000 })],
			todos: [],
			shells: [],
			stepTasks: new Map([[longId, new Map([["", hostileTask]])]]),
		},
		now,
	);
	const card = rows[1];
	assert.ok(card.subtitle, "subtitle present");
	assert.ok(!card.subtitle!.includes(secret), "secret must be redacted");
	assert.ok(!/[\x00-\x1f\x7f\u200b\u202e\u2066]/.test(card.subtitle!), "control, ANSI, zero-width, and bidi chars stripped");
	assert.ok(card.id && card.id.length <= 64 && /^[A-Za-z0-9_.:-]+$/.test(card.id), `hashed id valid: ${card.id}`);
	assert.equal(card.id, subagentRowId(longId));
	assert.equal(card.copy_id, longId, "N4: copy_id keeps full runId even when row.id is hashed");
	assert.equal(targets.get(card.id!)?.runId, longId);

	const wfId = "11111111-2222-3333-4444-555555555555";
	const stepA = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
	const stepB = "ffffffff-bbbb-cccc-dddd-eeeeeeeeeeee";
	const idA = subagentRowId(wfId, stepA);
	const idB = subagentRowId(wfId, stepB);
	assert.match(idA, /^sub-[0-9a-f]{16}$/);
	assert.match(idB, /^sub-[0-9a-f]{16}$/);
	assert.notEqual(idA, idB);
});

test("N7 deskPanels: a throwing subagent card builder leaves shells and todos intact", () => {
	const badRun: any = { id: "bad-run", state: "running" };
	Object.defineProperty(badRun, "children", {
		get() {
			throw new Error("corrupt snapshot");
		},
	});
	const panels = deskPanels(
		{
			runs: [badRun],
			shells: [{ id: "sh1", status: "running 1m", label: "npm test" }],
			todos: [{ id: 1, subject: "Keep other panels working", status: "in_progress" }],
		},
		1_700_000_000_000,
	);
	assert.match(panels[0].rows[0].text, /^subagents: corrupt snapshot/);
	assert.equal(panels[0].rows[0].tone, "error");
	assert.equal(panels[1].rows[0].text, "Shells");
	assert.equal(panels[1].rows[1].text, "sh1 running 1m");
	assert.equal(panels[2].rows[0].text, "Todos 0/1");
	assert.equal(panels[2].rows[1].text, "▸ Keep other panels working");
});

test("SubagentStatusCache: validates path segments, enforces size cap, ignores symlinks/corrupt JSON, caches by mtime+size", () => {
	const dir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-sub-cache-"));
	try {
		const fp = writeRunStatus(dir, "run-1", {
			mode: "single",
			outputFile: path.join(dir, "run-1", "output.md"),
			steps: [{ agent: "worker", contextLimit: 200_000, tokens: { window: 50_000 } }],
		});
		writeRunStatus(dir, "run-bad", "{not valid json");
		writeRunStatus(dir, "run-huge", " ".repeat(300 * 1024));
		const targetFile = path.join(dir, "outside.json");
		fs.writeFileSync(targetFile, JSON.stringify({ outputFile: "/etc/passwd" }));
		fs.mkdirSync(path.join(dir, "run-link"));
		fs.symlinkSync(targetFile, path.join(dir, "run-link", "status.json"));

		let reads = 0;
		const cache = new SubagentStatusCache(dir, () => {
			reads += 1;
		});

		const m1 = cache.sync(["run-1", "run-bad", "run-huge", "run-link", "../escape", "a/b"]);
		assert.equal(m1.get("run-1")?.outputFile, path.join(dir, "run-1", "output.md"));
		assert.equal(m1.get("run-1")?.steps?.[0]?.tokens?.window, 50_000);
		assert.equal(m1.get("run-bad"), undefined);
		assert.equal(m1.get("run-huge"), undefined);
		assert.equal(m1.get("run-link"), undefined);
		assert.equal(m1.get("../escape"), undefined);
		assert.equal(m1.get("a/b"), undefined);
		const readsAfterFirst = reads;
		assert.ok(readsAfterFirst >= 1);

		cache.sync(["run-1", "run-bad"]);
		assert.equal(reads, readsAfterFirst, "mtime+size cache hit skips file reads");

		fs.writeFileSync(fp, JSON.stringify({ mode: "single", outputFile: path.join(dir, "run-1", "b.log"), steps: [{ agent: "worker", tokens: { window: 60_000 } }] }));
		const m3 = cache.sync(["run-1"]);
		assert.equal(m3.get("run-1")?.outputFile, path.join(dir, "run-1", "b.log"));
		assert.equal(reads, readsAfterFirst + 1);
	} finally {
		fs.rmSync(dir, { recursive: true, force: true });
	}
});

test("SubagentStatusCache: overrides Antigravity cumulative window with sessionFile totalTokens (over limit, under limit, and omitted tokens)", () => {
	const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-sub-agy-meter-"));
	const asyncRoot = path.join(tmpDir, "async-subagent-runs");
	const sessionsDir = path.join(tmpDir, "sessions");
	const projDir = path.join(sessionsDir, "proj");
	fs.mkdirSync(projDir, { recursive: true });
	try {
		const sessOver = path.join(projDir, "agy-over.jsonl");
		const sessUnder = path.join(projDir, "agy-under.jsonl");
		const sessOmitted = path.join(projDir, "agy-omitted.jsonl");
		const agyMsg = (totalTokens: number, provider = "antigravity", api = "antigravity-acp") =>
			JSON.stringify({ type: "message", message: { role: "assistant", provider, api, usage: { input: 200_000, cacheRead: 2_456_745, totalTokens } } });

		fs.writeFileSync(sessOver, `${JSON.stringify({ type: "session" })}\n${agyMsg(95_000)}\n${agyMsg(114_797)}\n`);
		fs.writeFileSync(sessUnder, `${agyMsg(140_000)}\n`);
		// Latest assistant entry has totalTokens: 0 (bridged toolUse leg), earlier one has 140_000 -> picks 140_000.
		fs.writeFileSync(sessOmitted, `${agyMsg(140_000)}\n${agyMsg(0)}\n`);

		writeRunStatus(asyncRoot, "run-over", {
			mode: "single",
			sessionFile: sessOver,
			totalTokens: { window: 2_656_745, total: 2_700_000 },
			steps: [{ agent: "deckhand.worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 2_656_745 } }],
		});
		writeRunStatus(asyncRoot, "run-under", {
			mode: "single",
			steps: [{ agent: "deckhand.worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 750_000 }, sessionFile: sessUnder }],
		});
		writeRunStatus(asyncRoot, "run-omitted", {
			mode: "single",
			steps: [{ agent: "deckhand.worker", model: "antigravity-work/gemini-4-neon", contextLimit: 1_000_000, sessionFile: sessOmitted }],
		});

		let statusReads = 0;
		const cache = new SubagentStatusCache(asyncRoot, () => { statusReads += 1; }, sessionsDir);
		const statuses = cache.sync(["run-over", "run-under", "run-omitted"]);
		assert.equal(statusReads, 3, "onRead counts only status.json reads, never sessionFile reads");
		assert.equal(statuses.get("run-over")?.steps?.[0]?.tokens?.window, 114_797);
		assert.equal(statuses.get("run-over")?.totalTokens?.window, 114_797);
		assert.equal(statuses.get("run-under")?.steps?.[0]?.tokens?.window, 140_000);
		assert.equal(statuses.get("run-omitted")?.steps?.[0]?.tokens?.window, 140_000);

		const now = 1_700_000_100_000;
		const { rows } = subagentCardRows(
			{
				runs: [
					singleRun({ id: "run-over", agent: "deckhand.worker", state: "running", startedAt: now - 30_000, model: "antigravity/gemini-4-neon" }),
					singleRun({ id: "run-under", agent: "deckhand.worker", state: "running", startedAt: now - 20_000, model: "antigravity/gemini-4-neon" }),
					singleRun({ id: "run-omitted", agent: "deckhand.worker", state: "running", startedAt: now - 10_000, model: "antigravity-work/gemini-4-neon" }),
				],
				todos: [],
				shells: [],
				statuses,
			},
			now,
		);
		const overCard = rows.find((r) => r.id === "run-over")!;
		assert.deepEqual(overCard.chips?.find((c) => c.label.includes("/")), { label: "115k/1M", tone: "dim" });
		const underCard = rows.find((r) => r.id === "run-under")!;
		assert.deepEqual(underCard.chips?.find((c) => c.label.includes("/")), { label: "140k/1M", tone: "dim" });
		const omittedCard = rows.find((r) => r.id === "run-omitted")!;
		assert.deepEqual(omittedCard.chips?.find((c) => c.label.includes("/")), { label: "140k/1M", tone: "dim" });

		// Multi-step workflow: per-step sessionFile overrides only the Antigravity step (and an over-limit step), leaving normal steps untouched.
		writeRunStatus(asyncRoot, "run-wf-agy", {
			mode: "workflow",
			steps: [
				{ workflowKey: "task-1", agent: "worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 2_656_745 }, sessionFile: sessOver },
				{ workflowKey: "task-2", agent: "worker", model: "anthropic/claude-sonnet-4-5", contextLimit: 200_000, tokens: { window: 80_000 }, sessionFile: sessUnder },
			],
		});
		const wfStatuses = cache.sync(["run-wf-agy"]);
		assert.equal(wfStatuses.get("run-wf-agy")?.steps?.[0]?.tokens?.window, 114_797);
		assert.equal(wfStatuses.get("run-wf-agy")?.steps?.[1]?.tokens?.window, 80_000);

		// Step-less top-level status.json with sessionFile + totalTokens still overrides totalTokens.window for Antigravity.
		writeRunStatus(asyncRoot, "run-stepless", {
			mode: "single",
			sessionFile: sessOver,
			totalTokens: { window: 2_656_745, total: 2_700_000 },
		});
		const steplessStatuses = cache.sync(["run-stepless"]);
		assert.equal(steplessStatuses.get("run-stepless")?.totalTokens?.window, 114_797);
	} finally {
		fs.rmSync(tmpDir, { recursive: true, force: true });
	}
});

test("SubagentStatusCache: skips sessionFile I/O for normal non-Antigravity runs and refuses outside/escaping sessionFiles", (t) => {
	const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-sub-agy-sec-"));
	const asyncRoot = path.join(tmpDir, "async-subagent-runs");
	const sessionsDir = path.join(tmpDir, "sessions");
	const outsideDir = path.join(tmpDir, "outside");
	fs.mkdirSync(path.join(sessionsDir, "proj"), { recursive: true });
	fs.mkdirSync(outsideDir, { recursive: true });
	try {
		const normalSess = path.join(sessionsDir, "proj", "claude.jsonl");
		const outsideSess = path.join(outsideDir, "secret.jsonl");
		const escapeLink = path.join(sessionsDir, "proj", "escape.jsonl");
		const line = JSON.stringify({ type: "message", message: { role: "assistant", provider: "antigravity", api: "antigravity-acp", usage: { totalTokens: 50_000 } } });
		fs.writeFileSync(normalSess, `${line}\n`);
		fs.writeFileSync(outsideSess, `${line}\n`);
		fs.symlinkSync(outsideSess, escapeLink);

		writeRunStatus(asyncRoot, "run-claude", {
			mode: "single",
			steps: [{ agent: "worker", model: "anthropic/claude-sonnet-4-5", contextLimit: 200_000, tokens: { window: 90_000 }, sessionFile: normalSess }],
		});
		writeRunStatus(asyncRoot, "run-outside", {
			mode: "single",
			steps: [{ agent: "worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 2_500_000 }, sessionFile: outsideSess }],
		});
		writeRunStatus(asyncRoot, "run-symlink", {
			mode: "single",
			steps: [{ agent: "worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 2_500_000 }, sessionFile: escapeLink }],
		});

		const origOpen = fs.openSync;
		const opened: string[] = [];
		const openMock = t.mock.method(fs, "openSync", ((p: any, ...rest: any[]) => {
			opened.push(String(p));
			return origOpen(p, ...rest);
		}) as any);

		const cache = new SubagentStatusCache(asyncRoot, undefined, sessionsDir);
		const statuses = cache.sync(["run-claude", "run-outside", "run-symlink"]);
		openMock.mock.restore();

		assert.equal(statuses.get("run-claude")?.steps?.[0]?.tokens?.window, 90_000, "non-Antigravity run keeps status.json window");
		assert.equal(statuses.get("run-outside")?.steps?.[0]?.tokens?.window, 2_500_000, "outside sessionFile refused safely");
		assert.equal(statuses.get("run-symlink")?.steps?.[0]?.tokens?.window, 2_500_000, "escaping symlink refused safely");
		assert.ok(!opened.some((p) => p.includes("claude.jsonl")), "normal non-Antigravity run must not open sessionFile");
		assert.ok(!opened.some((p) => p.includes("secret.jsonl") || p.includes("escape.jsonl")), "outside/escaping sessionFile must never be opened");
	} finally {
		fs.rmSync(tmpDir, { recursive: true, force: true });
	}
});

test("SubagentStatusCache: handles >512 KiB sessionFile tail read and mtime+size cache hit/invalidation on growth", (t) => {
	const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-sub-agy-tail-"));
	const asyncRoot = path.join(tmpDir, "async-subagent-runs");
	const sessionsDir = path.join(tmpDir, "sessions");
	fs.mkdirSync(path.join(sessionsDir, "proj"), { recursive: true });
	try {
		const bigSess = path.join(sessionsDir, "proj", "big.jsonl");
		const fillerLine = `${JSON.stringify({ type: "message", message: { role: "user", content: "x".repeat(4000) } })}\n`;
		const agyMsg = (totalTokens: number) =>
			`${JSON.stringify({ type: "message", message: { role: "assistant", provider: "antigravity", api: "antigravity-acp", usage: { totalTokens } } })}\n`;
		// > 600 KiB file so tail read exercises offset > 0 and dropping partial leading line.
		fs.writeFileSync(bigSess, fillerLine.repeat(160) + agyMsg(123_456));
		assert.ok(fs.statSync(bigSess).size > 512 * 1024);

		writeRunStatus(asyncRoot, "run-big", {
			mode: "single",
			steps: [{ agent: "worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 3_000_000 }, sessionFile: bigSess }],
		});

		const origOpen = fs.openSync;
		let sessionOpens = 0;
		const openMock = t.mock.method(fs, "openSync", ((p: any, ...rest: any[]) => {
			if (String(p).endsWith("big.jsonl")) sessionOpens += 1;
			return origOpen(p, ...rest);
		}) as any);

		let statusReads = 0;
		const cache = new SubagentStatusCache(asyncRoot, () => { statusReads += 1; }, sessionsDir);
		const m1 = cache.sync(["run-big"]);
		assert.equal(m1.get("run-big")?.steps?.[0]?.tokens?.window, 123_456);
		assert.equal(statusReads, 1);
		assert.equal(sessionOpens, 1);

		// Second sync with unchanged status.json AND unchanged sessionFile -> zero reads on both.
		const m2 = cache.sync(["run-big"]);
		assert.equal(m2.get("run-big")?.steps?.[0]?.tokens?.window, 123_456);
		assert.equal(statusReads, 1);
		assert.equal(sessionOpens, 1, "mtime+size cache hit skips sessionFile open");

		// Grow sessionFile while status.json stays unchanged -> re-reads sessionFile only and updates window!
		fs.appendFileSync(bigSess, agyMsg(245_000));
		const m3 = cache.sync(["run-big"]);
		openMock.mock.restore();
		assert.equal(m3.get("run-big")?.steps?.[0]?.tokens?.window, 245_000);
		assert.equal(statusReads, 1, "status.json remained cached");
		assert.equal(sessionOpens, 2, "sessionFile re-read on size/mtime growth");
	} finally {
		fs.rmSync(tmpDir, { recursive: true, force: true });
	}
});

test("resolveSubagentFile: enforces real run folder (N2), PI_CODING_AGENT_DIR sessions root, accurate ELOOP/EACCES errors (N6), zero existsSync, 3 fallbacks in order", (t) => {
	const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-sub-resolve-"));
	const asyncRoot = path.join(tmpDir, "async-subagent-runs");
	const agentDir = path.join(tmpDir, "pi-agent");
	const sessionsDir = path.join(agentDir, "sessions");
	const runDir = path.join(asyncRoot, "run-1");
	const otherRunDir = path.join(asyncRoot, "run-2");
	const externalDir = path.join(tmpDir, "external-dir");
	fs.mkdirSync(runDir, { recursive: true });
	fs.mkdirSync(otherRunDir, { recursive: true });
	fs.mkdirSync(externalDir, { recursive: true });
	fs.mkdirSync(path.join(sessionsDir, "proj"), { recursive: true });

	const validOut = path.join(runDir, "output.md");
	const validTrans = path.join(sessionsDir, "proj", "child.transcript.md");
	const validSess = path.join(sessionsDir, "proj", "child.session.jsonl");
	const outsideFile = path.join(externalDir, "outside.txt");
	const siblingOut = path.join(otherRunDir, "output.md");
	const escapeLink = path.join(runDir, "escape.md");
	const symlinkRunDir = path.join(asyncRoot, "run-symlink");
	const loopA = path.join(runDir, "loop-a");
	const loopB = path.join(runDir, "loop-b");
	fs.writeFileSync(validOut, "out");
	fs.writeFileSync(validTrans, "trans");
	fs.writeFileSync(validSess, "{}");
	fs.writeFileSync(outsideFile, "secret");
	fs.writeFileSync(siblingOut, "sibling");
	fs.symlinkSync(outsideFile, escapeLink);
	fs.symlinkSync(externalDir, symlinkRunDir);
	fs.symlinkSync(loopB, loopA);
	fs.symlinkSync(loopA, loopB);

	const prevAgentDir = process.env.PI_CODING_AGENT_DIR;
	process.env.PI_CODING_AGENT_DIR = agentDir;
	const existsSpy = t.mock.method(fs, "existsSync");

	try {
		// 1. Paths outside runDir, escaping symlink, and N2 symlinked run folder are refused.
		for (const badPath of ["/Volumes/slow-net/out.md", "/etc/passwd", outsideFile, siblingOut, escapeLink]) {
			const res = resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, outputFile: badPath }, asyncRoot);
			assert.equal(res.path, undefined, `must refuse outputFile=${badPath}`);
			assert.match(res.error ?? "", /outside|allowed/i);
		}
		const symRunRes = resolveSubagentFile(
			{ rowId: "run-symlink", runId: "run-symlink", isMultiStep: false, live: true, outputFile: path.join(symlinkRunDir, "outside.txt") },
			asyncRoot,
		);
		assert.equal(symRunRes.path, undefined, "N2: symlinked run folder must be refused");
		assert.match(symRunRes.error ?? "", /outside|allowed/i);

		// 2. N6: ELOOP and EACCES report what they are (not "outside the allowed directory").
		const loopRes = resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, outputFile: loopA }, asyncRoot);
		assert.equal(loopRes.path, undefined);
		assert.match(loopRes.error ?? "", /symbolic link|loop/i);
		assert.doesNotMatch(loopRes.error ?? "", /outside/i);

		const origRealpath = fs.realpathSync;
		const eaccesMock = t.mock.method(fs, "realpathSync", ((p: any, ...rest: any[]) => {
			if (String(p).endsWith("denied.md")) {
				const err: any = new Error("EACCES");
				err.code = "EACCES";
				throw err;
			}
			return origRealpath(p, ...rest);
		}) as any);
		const permRes = resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, outputFile: path.join(runDir, "denied.md") }, asyncRoot);
		eaccesMock.mock.restore();
		assert.equal(permRes.path, undefined);
		assert.match(permRes.error ?? "", /permission/i);
		assert.doesNotMatch(permRes.error ?? "", /outside/i);

		// 3. transcriptPath / sessionFile outside PI_CODING_AGENT_DIR/sessions are refused.
		assert.match(resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, transcriptPath: outsideFile }, asyncRoot).error ?? "", /outside|allowed/i);
		assert.match(resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, sessionFile: outsideFile }, asyncRoot).error ?? "", /outside|allowed/i);

		// 4. Three fallbacks in exact order: outputFile -> transcriptPath -> sessionFile.
		assert.equal(
			resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, outputFile: validOut, transcriptPath: validTrans, sessionFile: validSess }, asyncRoot).path,
			fs.realpathSync(validOut),
		);
		assert.equal(
			resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, outputFile: path.join(runDir, "missing.md"), transcriptPath: validTrans, sessionFile: validSess }, asyncRoot).path,
			fs.realpathSync(validTrans),
		);
		assert.equal(
			resolveSubagentFile(
				{ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, outputFile: path.join(runDir, "missing.md"), transcriptPath: path.join(sessionsDir, "proj", "missing.md"), sessionFile: validSess },
				asyncRoot,
			).path,
			fs.realpathSync(validSess),
		);
		assert.equal(existsSpy.mock.callCount(), 0, "resolveSubagentFile must never call fs.existsSync");
	} finally {
		if (prevAgentDir === undefined) delete process.env.PI_CODING_AGENT_DIR;
		else process.env.PI_CODING_AGENT_DIR = prevAgentDir;
		fs.rmSync(tmpDir, { recursive: true, force: true });
	}
});

test("subagentCardTasksFromBranch: recovers single, tasks (task-N), and chain (step-N / step-N-M) across reload/resume", () => {
	const branch = [
		{
			type: "message",
			message: {
				role: "assistant",
				content: [
					{ type: "toolCall", id: "tc-1", name: "subagent", arguments: { agent: "deckhand.worker", task: "Implement cards\nwith tests\nline 3", async: true } },
					{ type: "toolCall", id: "tc-2", name: "subagent", arguments: { tasks: [{ agent: "a", task: "Task A" }, { agent: "b", task: "Task B\npart 2" }] } },
					{ type: "toolCall", id: "tc-3", name: "subagent", arguments: { chain: [{ agent: "a", task: "Step 1" }, { parallel: [{ agent: "b", task: "Branch 1" }, { agent: "c", task: "Branch 2" }] }] } },
					{ type: "toolCall", id: "tc-4", name: "subagent", arguments: { action: "status", id: "run-1" } },
				],
			},
		},
		{ type: "message", message: { role: "toolResult", toolCallId: "tc-1", toolName: "subagent", isError: false, details: { asyncId: "run-1", runId: "run-1" } } },
		{ type: "message", message: { role: "toolResult", toolCallId: "tc-2", toolName: "subagent", isError: false, details: { asyncId: "run-2", runId: "run-2" } } },
		{ type: "message", message: { role: "toolResult", toolCallId: "tc-3", toolName: "subagent", isError: false, details: { asyncId: "run-3", runId: "run-3" } } },
		{ type: "message", message: { role: "toolResult", toolCallId: "tc-4", toolName: "subagent", isError: false, details: { mode: "management", results: [] } } },
	];
	const recovered = subagentCardTasksFromBranch(branch);
	assert.equal(recovered.get("run-1")?.get(""), "Implement cards with tests");
	assert.equal(recovered.get("run-2")?.get("task-1"), "Task A");
	assert.equal(recovered.get("run-2")?.get("task-2"), "Task B part 2");
	assert.equal(recovered.get("run-3")?.get("step-1"), "Step 1");
	assert.equal(recovered.get("run-3")?.get("step-2-1"), "Branch 1");
	assert.equal(recovered.get("run-3")?.get("step-2-2"), "Branch 2");
});

test("panels extension: S1 workflow child control-event, S2 early-snapshot race, whole-run stop-run on workflow (no childId), refused RPC toast, hardened open, readonly guard", async (t) => {
	const realSetTimeout = globalThis.setTimeout;
	t.mock.method(
		globalThis,
		"setTimeout",
		((fn: (...a: any[]) => void, ms?: number, ...a: any[]) => realSetTimeout(fn, ms === 250 ? 5 : ms, ...a)) as any,
	);

	const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-sub-ext-"));
	const asyncRoot = path.join(tmpDir, "async-subagent-runs");
	const agentDir = path.join(tmpDir, "pi-agent");
	const sessionsDir = path.join(agentDir, "sessions", "proj");
	fs.mkdirSync(sessionsDir, { recursive: true });

	const outNative = path.join(asyncRoot, "run-native", "output.md");
	const transExtCli = path.join(sessionsDir, "run-extcli.transcript.md");
	const sessTask1 = path.join(sessionsDir, "child-t1.session.jsonl");
	const sessTask2 = path.join(sessionsDir, "child-t2.session.jsonl");
	fs.mkdirSync(path.dirname(outNative), { recursive: true });
	fs.writeFileSync(outNative, "output 1\n");
	fs.writeFileSync(transExtCli, "transcript 2\n");
	fs.writeFileSync(sessTask1, '{"type":"session"}\n');
	fs.writeFileSync(sessTask2, '{"type":"session"}\n');

	writeRunStatus(asyncRoot, "run-native", {
		mode: "single",
		outputFile: outNative,
		steps: [{ agent: "deckhand.worker", tokens: { window: 42_000 }, contextLimit: 200_000 }],
	});
	writeRunStatus(asyncRoot, "run-extcli", {
		mode: "single",
		outputFile: path.join(asyncRoot, "run-extcli", "missing.out"),
		steps: [{ agent: "codex", runner: { type: "external-cli", capabilities: { stop: true } }, transcriptPath: transExtCli }],
	});
	writeRunStatus(asyncRoot, "run-extjob", {
		mode: "single",
		steps: [{ agent: "remote", runner: { type: "external-job", provider: "cloud", capabilities: { stop: false } } }],
	});
	writeRunStatus(asyncRoot, "run-outside", {
		mode: "single",
		outputFile: "/etc/passwd",
		steps: [{ agent: "bad" }],
	});
	// Real workflow status.json: each step carries runId = child's own async id.
	writeRunStatus(asyncRoot, "run-wf", {
		mode: "workflow",
		steps: [
			{ workflowKey: "task-1", runId: "child-run-t1", agent: "deckhand.worker", sessionFile: sessTask1 },
			{ workflowKey: "task-2", runId: "child-run-t2", agent: "deckhand.worker", sessionFile: sessTask2 },
		],
	});
	writeRunStatus(asyncRoot, "run-done", { mode: "single", outputFile: path.join(asyncRoot, "run-done", "out.md"), steps: [{ agent: "deckhand.worker" }] });

	const prevSock = process.env.DECKHAND_SOCKET;
	const prevTok = process.env.DECKHAND_TOKEN;
	const prevRoot = process.env.PI_SUBAGENTS_TEMP_ROOT;
	const prevAgentDir = process.env.PI_CODING_AGENT_DIR;
	const prevRo = process.env.PI_KIT_READONLY;
	forgetDeckhandEnv();
	process.env.DECKHAND_SOCKET = "/tmp/fake-sub-cards.sock";
	process.env.DECKHAND_TOKEN = "tok-sub-cards";
	process.env.PI_SUBAGENTS_TEMP_ROOT = tmpDir;
	process.env.PI_CODING_AGENT_DIR = agentDir;
	delete process.env.PI_KIT_READONLY;

	const f = fakePi();
	const published: any[][] = [];
	const rpcCalls: any[] = [];
	const showCalls: any[] = [];
	let refuseStop = false;
	const now = Date.now();
	let currentRuns: Run[] = [
		singleRun({ id: "run-native", agent: "deckhand.worker", state: "running", startedAt: now - 20_000, model: "anthropic/claude-sonnet-4-5", thinking: "high" }),
		singleRun({ id: "run-extcli", agent: "codex", state: "running", startedAt: now - 15_000 }),
		singleRun({ id: "run-extjob", agent: "remote", state: "running", startedAt: now - 14_000 }),
		singleRun({ id: "run-outside", agent: "bad", state: "running", startedAt: now - 12_000 }),
		{
			id: "run-wf",
			kind: "workflow",
			label: "deckhand.worker, deckhand.worker",
			state: "running",
			startedAt: now - 10_000,
			children: [
				{ id: "task-1", kind: "step", label: "task-1", agent: "deckhand.worker", state: "running", startedAt: now - 10_000 },
				{ id: "task-2", kind: "step", label: "task-2", agent: "deckhand.worker", state: "running", startedAt: now - 8_000 },
			],
		},
		singleRun({ id: "run-done", agent: "deckhand.worker", state: "complete", startedAt: now - 40_000, endedAt: now - 5_000 }),
	];

	f.pi.events.on(PANELS_EVENT, (list: any[]) => published.push(list));
	f.pi.events.on("subagents:rpc:v1:request", (req: any) => {
		rpcCalls.push(req);
		if (req.method === "status") {
			f.pi.events.emit(`subagents:rpc:v1:reply:${req.requestId}`, { success: true, data: { asyncSnapshot: { runs: currentRuns } } });
		} else if (refuseStop && req.method === "stop") {
			f.pi.events.emit(`subagents:rpc:v1:reply:${req.requestId}`, { success: false, error: { message: "Workflow has no live controller." } });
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

	const subRows = () => published.at(-1)?.find((p) => p.panel === "subagents")?.rows ?? [];

	try {
		const { default: panelsExt } = await import("../extensions/panels/index.ts");
		panelsExt(f.pi);

		const branch = [
			{
				type: "message",
				message: {
					role: "assistant",
					content: [
						{ type: "toolCall", id: "tc1", name: "subagent", arguments: { agent: "deckhand.worker", task: "Recovered after reload" } },
						{ type: "toolCall", id: "tc2", name: "subagent", arguments: { tasks: [{ agent: "deckhand.worker", task: "Workflow task 1" }, { agent: "deckhand.worker", task: "Workflow task 2" }] } },
					],
				},
			},
			{ type: "message", message: { role: "toolResult", toolCallId: "tc1", toolName: "subagent", isError: false, details: { asyncId: "run-native", runId: "run-native" } } },
			{ type: "message", message: { role: "toolResult", toolCallId: "tc2", toolName: "subagent", isError: false, details: { asyncId: "run-wf", runId: "run-wf" } } },
		];
		await f.fire("session_start", {}, f.ctx({ sessionManager: { getSessionId: () => "s1", getSessionFile: () => "", getBranch: () => branch } }));
		f.pi.events.emit(MODE_EVENT, true);
		await new Promise((r) => realSetTimeout(r, 40));

		// Check recovered subtitles + action labels + copy_id.
		assert.equal(subRows().find((r: any) => r.id === "run-native")?.subtitle, "Recovered after reload");
		assert.equal(subRows().find((r: any) => r.id === "run-wf:task-2")?.subtitle, "Workflow task 2");
		assert.equal(subRows().find((r: any) => r.id === "run-wf:task-2")?.copy_id, "run-wf");
		assert.deepEqual(subRows().find((r: any) => r.id === "run-native")?.actions, [
			{ id: "steer", label: "Steer…", tone: "accent", prompt: "Steer subagent…" },
			{ id: "interrupt", label: "Interrupt", tone: "warning", confirm: true },
		]);
		assert.deepEqual(subRows().find((r: any) => r.id === "run-extcli")?.actions, [{ id: "stop-run", label: "Stop run", tone: "error", confirm: true }]);
		assert.equal(subRows().find((r: any) => r.id === "run-extjob")?.actions, undefined);
		assert.deepEqual(subRows().find((r: any) => r.id === "run-wf:task-2")?.actions, [
			{ id: "steer", label: "Steer…", tone: "accent", prompt: "Steer subagent…" },
			{ id: "stop-run", label: "Stop whole run", tone: "error", confirm: true },
		]);

		// S2 race sequence: control event arrives BEFORE snapshot shows needs_attention -> early snapshot without attention -> next snapshot with attention -> "Waiting on supervisor", then reply clears it!
		f.pi.events.emit("subagent:control-event", { event: { type: "needs_attention", reason: "supervisor_request", runId: "run-native", index: 0 } });
		await new Promise((r) => realSetTimeout(r, 40)); // early snapshot has NO needs_attention yet!
		assert.equal(subRows().find((r: any) => r.id === "run-native")?.badge, "Running");

		currentRuns[0] = singleRun({
			id: "run-native",
			agent: "deckhand.worker",
			state: "running",
			startedAt: now - 20_000,
			model: "anthropic/claude-sonnet-4-5",
			thinking: "high",
			activity: { state: "needs_attention", currentTool: "contact_supervisor" },
		});
		f.pi.events.emit("subagent:child-status", {});
		await new Promise((r) => realSetTimeout(r, 40));
		assert.equal(subRows()[1]?.id, "run-native");
		assert.equal(subRows()[1]?.badge, "Waiting on supervisor", "S2: entry survived early snapshot and displays Waiting on supervisor");

		// Supervisor replies -> clears immediately.
		currentRuns[0] = singleRun({ id: "run-native", agent: "deckhand.worker", state: "running", startedAt: now - 20_000, activity: {} });
		f.pi.events.emit("subagent:child-status", {});
		await new Promise((r) => realSetTimeout(r, 40));
		assert.equal(subRows().find((r: any) => r.id === "run-native")?.badge, "Running");

		// S1: workflow child control event carries CHILD's own runId ("child-run-t2") + workflowKey ("task-2") -> workflow card shows "Waiting on supervisor"!
		currentRuns[4] = {
			...currentRuns[4],
			children: [
				{ id: "task-1", kind: "step", label: "task-1", agent: "deckhand.worker", state: "running", startedAt: now - 10_000 },
				{ id: "task-2", kind: "step", label: "task-2", agent: "deckhand.worker", state: "running", startedAt: now - 8_000, activity: { state: "needs_attention", currentTool: "contact_supervisor" } },
			],
		};
		f.pi.events.emit("subagent:control-event", { event: { type: "needs_attention", reason: "supervisor_request", runId: "child-run-t2", index: 0, workflowKey: "task-2" } });
		await new Promise((r) => realSetTimeout(r, 40));
		const wfTask2 = subRows().find((r: any) => r.id === "run-wf:task-2");
		assert.equal(wfTask2?.badge, "Waiting on supervisor", "S1: workflow child-keyed control event shows Waiting on supervisor");
		assert.equal(wfTask2?.tone, "warning");
		assert.equal(subRows().find((r: any) => r.id === "run-wf:task-1")?.badge, "Running", "sibling task-1 unaffected");

		// A second status read while task-2 is still waiting must NOT prune the child-keyed attention entry.
		f.pi.events.emit("subagent:child-status", {});
		await new Promise((r) => realSetTimeout(r, 40));
		assert.equal(subRows().find((r: any) => r.id === "run-wf:task-2")?.badge, "Waiting on supervisor");

		// Workflow child clears attention on reply.
		currentRuns[4] = {
			...currentRuns[4],
			children: [
				{ id: "task-1", kind: "step", label: "task-1", agent: "deckhand.worker", state: "running", startedAt: now - 10_000 },
				{ id: "task-2", kind: "step", label: "task-2", agent: "deckhand.worker", state: "running", startedAt: now - 8_000, activity: {} },
			],
		};
		f.pi.events.emit("subagent:child-status", {});
		await new Promise((r) => realSetTimeout(r, 40));
		assert.equal(subRows().find((r: any) => r.id === "run-wf:task-2")?.badge, "Running");

		// Whole-run stop on workflow card sends { id: "run-wf" } with NO childId.
		assert.deepEqual(await dispatch("run-wf:task-2", "stop-run"), { ok: true });
		assert.equal(rpcCalls.at(-1)?.method, "stop");
		assert.deepEqual(rpcCalls.at(-1)?.params, { id: "run-wf" });
		// Legacy "stop" action id is refused.
		assert.equal((await dispatch("run-wf:task-2", "stop")).ok, false);

		// Refused RPC action surfaces error message for toast.
		refuseStop = true;
		assert.deepEqual(await dispatch("run-wf:task-2", "stop-run"), { ok: false, error: "Workflow has no live controller." });
		refuseStop = false;

		// Hardened open: outputFile -> transcriptPath -> workflow child sessionFile; outside path refused.
		assert.deepEqual(await dispatch("run-native", "default"), { ok: true, data: { focus_tab_id: 77 } });
		assert.equal(showCalls.at(-1)?.path, fs.realpathSync(outNative));
		assert.deepEqual(await dispatch("run-extcli", "default"), { ok: true, data: { focus_tab_id: 77 } });
		assert.equal(showCalls.at(-1)?.path, fs.realpathSync(transExtCli));
		assert.deepEqual(await dispatch("run-wf:task-2", "default"), { ok: true, data: { focus_tab_id: 77 } });
		assert.equal(showCalls.at(-1)?.path, fs.realpathSync(sessTask2));

		const callsBeforeOutside = showCalls.length;
		const rOutside = await dispatch("run-outside", "default");
		assert.equal(rOutside.ok, false);
		assert.match(rOutside.error, /outside|allowed/i);
		assert.equal(showCalls.length, callsBeforeOutside);

		// Interrupt on single native; mismatched actions & finished/unknown refused.
		assert.deepEqual(await dispatch("run-native", "interrupt"), { ok: true });
		assert.equal(rpcCalls.at(-1)?.method, "interrupt");
		assert.deepEqual(rpcCalls.at(-1)?.params, { id: "run-native" });

		assert.equal((await dispatch("run-native", "stop-run")).ok, false);
		assert.equal((await dispatch("run-extcli", "interrupt")).ok, false);
		assert.equal((await dispatch("run-extjob", "stop-run")).ok, false);
		assert.match((await dispatch("run-done", "interrupt")).error, /already finished/i);
		assert.equal((await dispatch("does-not-exist", "default")).ok, false);

		await f.fire("session_shutdown");

		// Read-only session guard.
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
		assert.ok(roRows.length > 0 && roRows.every((r: any) => !r.actions && !r.clickable));
		const roReq = { panel: "subagents", row: "run-native", action: "default", handled: false, reply: () => {} };
		fRo.pi.events.emit(PANEL_ACTION_EVENT, roReq);
		assert.equal(roReq.handled, false);
		await fRo.fire("session_shutdown");
	} finally {
		await f.fire("session_shutdown");
		if (prevSock === undefined) delete process.env.DECKHAND_SOCKET;
		else process.env.DECKHAND_SOCKET = prevSock;
		if (prevTok === undefined) delete process.env.DECKHAND_TOKEN;
		else process.env.DECKHAND_TOKEN = prevTok;
		if (prevRoot === undefined) delete process.env.PI_SUBAGENTS_TEMP_ROOT;
		else process.env.PI_SUBAGENTS_TEMP_ROOT = prevRoot;
		if (prevAgentDir === undefined) delete process.env.PI_CODING_AGENT_DIR;
		else process.env.PI_CODING_AGENT_DIR = prevAgentDir;
		if (prevRo === undefined) delete process.env.PI_KIT_READONLY;
		else process.env.PI_KIT_READONLY = prevRo;
		forgetDeckhandEnv();
		fs.rmSync(tmpDir, { recursive: true, force: true });
	}
});

test("subagentSessionDirs, SubagentStatusCache & resolveSubagentFile support Atlas custom session dirs and clean stale windowPeak", () => {
	const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-sub-atlas-dir-"));
	const asyncRoot = path.join(tmpDir, "async-subagent-runs");
	const defaultSessionsDir = path.join(tmpDir, "pi-sessions");
	const atlasHomeDir = path.join(tmpDir, "deckhand-home");
	const outsideDir = path.join(tmpDir, "outside");
	const atlasRunDir = path.join(atlasHomeDir, "parent-sess", "run-atlas", "run-0");
	fs.mkdirSync(defaultSessionsDir, { recursive: true });
	fs.mkdirSync(atlasRunDir, { recursive: true });
	fs.mkdirSync(outsideDir, { recursive: true });
	try {
		assert.deepEqual(
			subagentSessionDirs(undefined, path.join(atlasHomeDir, "parent-sess.jsonl"), defaultSessionsDir),
			[path.resolve(defaultSessionsDir), path.resolve(atlasHomeDir, "parent-sess")],
		);
		assert.deepEqual(
			subagentSessionDirs(atlasHomeDir, undefined, defaultSessionsDir),
			[path.resolve(defaultSessionsDir), path.resolve(atlasHomeDir)],
		);
		// Refuses relative paths, filesystem root "/", and bare $HOME
		assert.deepEqual(subagentSessionDirs("/", "/root-level.jsonl", defaultSessionsDir), [path.resolve(defaultSessionsDir)]);
		assert.deepEqual(subagentSessionDirs(os.homedir(), undefined, defaultSessionsDir), [path.resolve(defaultSessionsDir)]);
		assert.deepEqual(subagentSessionDirs("relative/dir", "relative.jsonl", defaultSessionsDir), [path.resolve(defaultSessionsDir)]);

		const atlasSess = path.join(atlasRunDir, "session.jsonl");
		const atlasCompactedSess = path.join(atlasRunDir, "compacted.jsonl");
		const atlasImpossiblePeakSess = path.join(atlasRunDir, "impossible-peak.jsonl");
		const outsideSess = path.join(outsideDir, "secret.jsonl");
		const escapeLink = path.join(atlasRunDir, "escape.jsonl");
		const agyMsg = (totalTokens: number) =>
			JSON.stringify({ type: "message", message: { role: "assistant", provider: "antigravity", api: "antigravity-acp", usage: { input: 149_867, cacheRead: 2_064_598, totalTokens } } });

		fs.writeFileSync(atlasSess, `${agyMsg(136_843)}\n`);
		fs.writeFileSync(atlasCompactedSess, `${agyMsg(60_000)}\n`);
		fs.writeFileSync(atlasImpossiblePeakSess, `${agyMsg(256_840)}\n`);
		fs.writeFileSync(outsideSess, `${agyMsg(50_000)}\n`);
		fs.symlinkSync(outsideSess, escapeLink);

		writeRunStatus(asyncRoot, "run-atlas", {
			mode: "single",
			sessionFile: atlasSess,
			totalTokens: { window: 2_214_465, windowPeak: 2_214_465, total: 189_304 },
			steps: [{ agent: "deckhand.worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 2_214_465, windowPeak: 2_214_465, total: 189_304 }, sessionFile: atlasSess }],
		});
		writeRunStatus(asyncRoot, "run-compacted", {
			mode: "single",
			sessionFile: atlasCompactedSess,
			totalTokens: { window: 60_000, windowPeak: 380_000, total: 90_000 },
			steps: [{ agent: "deckhand.worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 60_000, windowPeak: 380_000, total: 90_000 }, sessionFile: atlasCompactedSess }],
		});
		writeRunStatus(asyncRoot, "run-imp-peak", {
			mode: "single",
			sessionFile: atlasImpossiblePeakSess,
			totalTokens: { window: 256_840, windowPeak: 20_521_205, total: 395_425 },
			steps: [{ agent: "deckhand.worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 256_840, windowPeak: 20_521_205, total: 395_425 }, sessionFile: atlasImpossiblePeakSess }],
		});
		writeRunStatus(asyncRoot, "run-outside", {
			mode: "single",
			steps: [{ agent: "deckhand.worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 2_214_465 }, sessionFile: outsideSess }],
		});
		writeRunStatus(asyncRoot, "run-escape", {
			mode: "single",
			steps: [{ agent: "deckhand.worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 2_214_465 }, sessionFile: escapeLink }],
		});

		const dirs = subagentSessionDirs(undefined, path.join(atlasHomeDir, "parent-sess.jsonl"), defaultSessionsDir);
		const cache = new SubagentStatusCache(asyncRoot, undefined, dirs);
		const statuses = cache.sync(["run-atlas", "run-compacted", "run-imp-peak", "run-outside", "run-escape"]);

		assert.equal(statuses.get("run-atlas")?.steps?.[0]?.tokens?.window, 136_843);
		assert.equal(statuses.get("run-atlas")?.steps?.[0]?.tokens?.windowPeak, 136_843, "stale equal windowPeak cleaned");
		assert.equal(statuses.get("run-atlas")?.totalTokens?.window, 136_843);
		assert.equal(statuses.get("run-atlas")?.totalTokens?.windowPeak, 136_843);

		assert.equal(statuses.get("run-compacted")?.steps?.[0]?.tokens?.window, 60_000);
		assert.equal(statuses.get("run-compacted")?.steps?.[0]?.tokens?.windowPeak, 380_000, "legitimate post-compaction peak preserved");

		assert.equal(statuses.get("run-imp-peak")?.steps?.[0]?.tokens?.window, 256_840);
		assert.equal(statuses.get("run-imp-peak")?.steps?.[0]?.tokens?.windowPeak, 256_840, "impossible >contextLimit peak cleaned");

		// Security: outside file and escaping symlink inside atlasHomeDir are still refused
		assert.equal(statuses.get("run-outside")?.steps?.[0]?.tokens?.window, 2_214_465);
		assert.equal(statuses.get("run-escape")?.steps?.[0]?.tokens?.window, 2_214_465);

		// resolveSubagentFile resolves Atlas sessionFile, reports missing accurately, and refuses outside/escape
		assert.equal(
			resolveSubagentFile({ rowId: "run-atlas", runId: "run-atlas", isMultiStep: false, live: false, sessionFile: atlasSess }, asyncRoot, dirs).path,
			fs.realpathSync(atlasSess),
		);
		assert.match(
			resolveSubagentFile({ rowId: "run-miss", runId: "run-miss", isMultiStep: false, live: false, sessionFile: path.join(atlasRunDir, "missing.jsonl") }, asyncRoot, dirs).error ?? "",
			/no longer on disk/i,
		);
		assert.match(
			resolveSubagentFile({ rowId: "run-outside", runId: "run-outside", isMultiStep: false, live: false, sessionFile: outsideSess }, asyncRoot, dirs).error ?? "",
			/outside|allowed/i,
		);
		assert.match(
			resolveSubagentFile({ rowId: "run-escape", runId: "run-escape", isMultiStep: false, live: false, sessionFile: escapeLink }, asyncRoot, dirs).error ?? "",
			/outside|allowed/i,
		);
	} finally {
		fs.rmSync(tmpDir, { recursive: true, force: true });
	}
});

test("panels extension: Atlas session uses its session dir for Neon subagent context override and card open", async (t) => {
	const realSetTimeout = globalThis.setTimeout;
	t.mock.method(
		globalThis,
		"setTimeout",
		((fn: (...a: any[]) => void, ms?: number, ...a: any[]) => realSetTimeout(fn, ms === 250 ? 5 : ms, ...a)) as any,
	);
	const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-sub-panels-atlas-"));
	const tempRoot = path.join(tmpDir, "temp-root");
	const asyncRoot = path.join(tempRoot, "async-subagent-runs");
	const agentDir = path.join(tmpDir, "agent");
	const atlasHomeDir = path.join(tmpDir, "deckhand-home");
	const atlasRunDir = path.join(atlasHomeDir, "atlas-parent", "run-atlas-neon", "run-0");
	fs.mkdirSync(path.join(agentDir, "sessions"), { recursive: true });
	fs.mkdirSync(atlasRunDir, { recursive: true });

	const atlasSess = path.join(atlasRunDir, "session.jsonl");
	fs.writeFileSync(
		atlasSess,
		`${JSON.stringify({ type: "message", message: { role: "assistant", provider: "antigravity", api: "antigravity-acp", usage: { input: 149_867, cacheRead: 2_064_598, totalTokens: 136_843 } } })}\n`,
	);
	writeRunStatus(asyncRoot, "run-atlas-neon", {
		mode: "single",
		sessionFile: atlasSess,
		totalTokens: { window: 2_214_465, windowPeak: 2_214_465, total: 189_304 },
		steps: [{ agent: "deckhand.worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 2_214_465, windowPeak: 2_214_465, total: 189_304 }, sessionFile: atlasSess }],
	});

	const prevSock = process.env.DECKHAND_SOCKET;
	const prevTok = process.env.DECKHAND_TOKEN;
	const prevRoot = process.env.PI_SUBAGENTS_TEMP_ROOT;
	const prevAgentDir = process.env.PI_CODING_AGENT_DIR;
	forgetDeckhandEnv();
	process.env.DECKHAND_SOCKET = "/tmp/fake-dh.sock";
	process.env.DECKHAND_TOKEN = "fake-tok";
	process.env.PI_SUBAGENTS_TEMP_ROOT = tempRoot;
	process.env.PI_CODING_AGENT_DIR = agentDir;

	const { default: panelsExt } = await import("../extensions/panels/index.ts");
	const f = fakePi();
	const published: any[][] = [];
	const showCalls: any[] = [];
	const now = Date.now();
	const runs: Run[] = [singleRun({ id: "run-atlas-neon", agent: "deckhand.worker", state: "complete", startedAt: now - 30_000, endedAt: now - 5_000, model: "antigravity/gemini-4-neon" })];
	f.pi.events.on(PANELS_EVENT, (list: any[]) => published.push(list));
	f.pi.events.on("subagents:rpc:v1:request", (req: any) => {
		if (req.method === "status") f.pi.events.emit(`subagents:rpc:v1:reply:${req.requestId}`, { success: true, data: { asyncSnapshot: { runs } } });
	});
	f.pi.events.on(COMMAND_EVENT, (req: any) => {
		showCalls.push(req.command);
		f.pi.events.emit(`${COMMAND_EVENT}:reply:${req.requestId}`, { result: { ok: true, created_id: 91 } });
	});

	try {
		panelsExt(f.pi);
		await f.fire("session_start", {}, f.ctx({
			sessionManager: {
				getSessionId: () => "atlas-parent",
				getSessionFile: () => path.join(atlasHomeDir, "atlas-parent.jsonl"),
				getBranch: () => [],
			},
		}));
		f.pi.events.emit(MODE_EVENT, true);
		await new Promise((r) => realSetTimeout(r, 40));

		const card = (published.at(-1)?.find((p) => p.panel === "subagents")?.rows ?? []).find((r: any) => r.id === "run-atlas-neon");
		assert.deepEqual(card?.chips?.find((c: any) => c.label.includes("/")), { label: "137k/1M", tone: "dim" }, "Atlas sidebar card overrides 2.2M with 137k/1M");

		const res = await new Promise<any>((resolve) => {
			f.pi.events.emit(PANEL_ACTION_EVENT, { panel: "subagents", row: "run-atlas-neon", action: "default", handled: false, reply: resolve });
		});
		assert.deepEqual(res, { ok: true, data: { focus_tab_id: 91 } });
		assert.equal(showCalls.at(-1)?.path, fs.realpathSync(atlasSess));
	} finally {
		await f.fire("session_shutdown");
		if (prevSock === undefined) delete process.env.DECKHAND_SOCKET;
		else process.env.DECKHAND_SOCKET = prevSock;
		if (prevTok === undefined) delete process.env.DECKHAND_TOKEN;
		else process.env.DECKHAND_TOKEN = prevTok;
		if (prevRoot === undefined) delete process.env.PI_SUBAGENTS_TEMP_ROOT;
		else process.env.PI_SUBAGENTS_TEMP_ROOT = prevRoot;
		if (prevAgentDir === undefined) delete process.env.PI_CODING_AGENT_DIR;
		else process.env.PI_CODING_AGENT_DIR = prevAgentDir;
		forgetDeckhandEnv();
		fs.rmSync(tmpDir, { recursive: true, force: true });
	}
});

test("panels extension v2: live peek fallback, Steer, Reply to supervisor (channel + fallback), Resume, Re-run, Open Diff, and collapsible groups", async (t) => {
	const realSetTimeout = globalThis.setTimeout;
	t.mock.method(
		globalThis,
		"setTimeout",
		((fn: (...a: any[]) => void, ms?: number, ...a: any[]) => realSetTimeout(fn, ms === 250 ? 5 : ms, ...a)) as any,
	);
	const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-sub-panels-v2-"));
	const tempRoot = path.join(tmpDir, "temp-root");
	const asyncRoot = path.join(tempRoot, "async-subagent-runs");
	const agentDir = path.join(tmpDir, "agent");
	const parentCwd = path.join(tmpDir, "repo-main");
	const wtCwd = path.join(tmpDir, "repo-wt-1");
	fs.mkdirSync(path.join(agentDir, "sessions"), { recursive: true });
	fs.mkdirSync(parentCwd, { recursive: true });
	fs.mkdirSync(wtCwd, { recursive: true });

	// Supervisor channel request file for run-wait.
	const reqDir = path.join(tempRoot, "supervisor-channels", "chan-1", "requests");
	const repDir = path.join(tempRoot, "supervisor-channels", "chan-1", "replies");
	fs.mkdirSync(reqDir, { recursive: true });
	fs.mkdirSync(repDir, { recursive: true });
	fs.writeFileSync(
		path.join(reqDir, "req-42.json"),
		JSON.stringify({
			type: "subagent.supervisor.request",
			expectsReply: true,
			id: "req-42",
			runId: "run-wait",
			createdAt: Date.now(),
			message: "Should I proceed?",
		}),
	);

	writeRunStatus(asyncRoot, "run-live", {
		mode: "single",
		cwd: wtCwd,
		totalCost: { costUsd: 0.142 },
		totalTokens: { window: 160_000, total: 160_000 },
		steps: [{ agent: "deckhand.worker", cwd: wtCwd, contextLimit: 200_000, tokens: { window: 160_000 }, costUsd: 0.142 }],
	});
	writeRunStatus(asyncRoot, "run-wait", {
		mode: "single",
		steps: [{ agent: "deckhand.worker", contextLimit: 200_000, tokens: { window: 180_000 } }],
	});
	writeRunStatus(asyncRoot, "run-done", {
		mode: "single",
		steps: [{ agent: "deckhand.worker" }],
	});

	const prevSock = process.env.DECKHAND_SOCKET;
	const prevTok = process.env.DECKHAND_TOKEN;
	const prevRoot = process.env.PI_SUBAGENTS_TEMP_ROOT;
	const prevAgentDir = process.env.PI_CODING_AGENT_DIR;
	forgetDeckhandEnv();
	process.env.DECKHAND_SOCKET = "/tmp/fake-dh.sock";
	process.env.DECKHAND_TOKEN = "fake-tok";
	process.env.PI_SUBAGENTS_TEMP_ROOT = tempRoot;
	process.env.PI_CODING_AGENT_DIR = agentDir;

	const { default: panelsExt } = await import("../extensions/panels/index.ts");
	const f = fakePi();
	const published: any[][] = [];
	const commands: any[] = [];
	const rpcCalls: any[] = [];
	const now = Date.now();
	const currentRuns: Run[] = [
		singleRun({ id: "run-live", agent: "deckhand.worker", state: "running", startedAt: now - 12_000, activity: { currentTool: "bash" } }),
		singleRun({ id: "run-wait", agent: "deckhand.worker", state: "running", startedAt: now - 25_000, activity: { state: "needs_attention", currentTool: "contact_supervisor" } }),
		singleRun({ id: "run-done", agent: "deckhand.worker", state: "complete", startedAt: now - 60_000, endedAt: now - 10_000 }),
		{
			id: "wf-grp",
			kind: "workflow",
			label: "a, b",
			state: "running",
			startedAt: now - 30_000,
			children: [
				{ id: "task-1", kind: "step", label: "task-1", agent: "a", state: "running", startedAt: now - 30_000 },
				{ id: "task-2", kind: "step", label: "task-2", agent: "b", state: "queued" },
			],
		},
	];
	f.pi.events.on(PANELS_EVENT, (list: any[]) => published.push(list));
	f.pi.events.on("subagents:rpc:v1:request", (req: any) => {
		rpcCalls.push({ method: req.method, params: req.params });
		if (req.method === "status" && req.params?.view === "transcript") {
			f.pi.events.emit(`subagents:rpc:v1:reply:${req.requestId}`, {
				success: true,
				data: { text: "Assistant: working on live peek output" },
			});
			return;
		}
		if (req.method === "status") {
			f.pi.events.emit(`subagents:rpc:v1:reply:${req.requestId}`, { success: true, data: { asyncSnapshot: { runs: currentRuns } } });
			return;
		}
		f.pi.events.emit(`subagents:rpc:v1:reply:${req.requestId}`, { success: true, data: { ok: true } });
	});
	f.pi.events.on(COMMAND_EVENT, (req: any) => {
		commands.push(req.command);
		f.pi.events.emit(`${COMMAND_EVENT}:reply:${req.requestId}`, { result: { ok: true, created_id: 77 } });
	});

	const subRows = () => published.at(-1)?.find((p) => p.panel === "subagents")?.rows ?? [];
	const act = (payload: Record<string, unknown>) =>
		new Promise<any>((resolve) => f.pi.events.emit(PANEL_ACTION_EVENT, { panel: "subagents", handled: false, reply: resolve, ...payload }));

	try {
		panelsExt(f.pi);
		const branch = [
			{
				type: "message",
				message: {
					role: "assistant",
					content: [
						{ type: "toolCall", id: "tc-done", name: "subagent", arguments: { agent: "deckhand.worker", task: "Original task", cwd: wtCwd, model: "gpt-5", thinking: "high", output: "out.md", skills: ["tdd", "review"] } },
					],
				},
			},
			{ type: "message", message: { role: "toolResult", toolCallId: "tc-done", toolName: "subagent", isError: false, details: { asyncId: "run-done" } } },
		];
		await f.fire("session_start", {}, f.ctx({
			cwd: parentCwd,
			sessionManager: { getSessionId: () => "s-v2", getSessionFile: () => "", getBranch: () => branch },
		}));
		f.pi.events.emit(MODE_EVENT, true);
		await new Promise((r) => realSetTimeout(r, 40));

		// Trigger supervisor attention on run-wait.
		f.pi.events.emit("subagent:control-event", { event: { type: "needs_attention", reason: "supervisor_request", runId: "run-wait", index: 0 } });
		f.pi.events.emit("subagent:child-status", {});
		await new Promise((r) => realSetTimeout(r, 40));

		const liveCard = subRows().find((r: any) => r.id === "run-live");
		assert.equal(liveCard?.cost_text, "$0.14");
		assert.equal(liveCard?.progress, 0.8);
		assert.equal(liveCard?.progress_tone, "warning");
		assert.equal(liveCard?.worktree_cwd, wtCwd);
		assert.ok(liveCard?.actions?.some((a: any) => a.id === "open-diff"), "worktree card offers Open Diff");

		const waitCard = subRows().find((r: any) => r.id === "run-wait");
		assert.equal(waitCard?.progress, 0.9);
		assert.equal(waitCard?.progress_tone, "error");
		assert.ok(waitCard?.actions?.some((a: any) => a.id === "reply" && a.prompt), "waiting card offers Reply to supervisor…");

		const doneCard = subRows().find((r: any) => r.id === "run-done");
		assert.ok(doneCard?.actions?.some((a: any) => a.id === "resume" && a.prompt), "finished card offers Resume…");
		assert.ok(doneCard?.actions?.some((a: any) => a.id === "rerun" && a.confirm === true), "finished single card with launch meta offers confirmed Re-run");

		// 1. Live peek fallback on running card AND finished card with no outputFile/sessionFile yet.
		const peekRes = await act({ row: "run-live", action: "default" });
		assert.deepEqual(peekRes, { ok: true, data: { focus_tab_id: 77 } });
		const livePeekPath = commands.at(-1)?.path;
		assert.equal(commands.at(-1)?.type, "show_file");
		assert.ok(fs.existsSync(livePeekPath), "live peek markdown file written");
		assert.match(fs.readFileSync(livePeekPath, "utf8"), /working on live peek output/);

		// Seed a stale (>24h) peek file in the same peek dir before opening the next peek.
		const stalePeekPath = path.join(path.dirname(livePeekPath), "peek-stale0000000000.md");
		fs.writeFileSync(stalePeekPath, "# stale\n", { mode: 0o600 });
		const oldTime = new Date(Date.now() - 48 * 3600 * 1000);
		fs.utimesSync(stalePeekPath, oldTime, oldTime);

		const donePeekRes = await act({ row: "run-done", action: "default" });
		assert.deepEqual(donePeekRes, { ok: true, data: { focus_tab_id: 77 } });
		const donePeekPath = commands.at(-1)?.path;
		assert.ok(fs.existsSync(donePeekPath), "finished run peek markdown file written");
		assert.equal(fs.existsSync(stalePeekPath), false, "stale >24h peek file swept on open");

		// 2. Steer running card.
		const steerRes = await act({ row: "run-live", action: "steer", text: "Check edge cases" });
		assert.equal(steerRes.ok, true);
		assert.deepEqual(rpcCalls.at(-1), { method: "steer", params: { id: "run-live", message: "Check edge cases" } });

		// 3. Reply to supervisor writes channel reply JSON directly.
		const repRes = await act({ row: "run-wait", action: "reply", text: "Yes, go ahead" });
		assert.equal(repRes.ok, true);
		const replyFile = path.join(repDir, "req-42.json");
		assert.ok(fs.existsSync(replyFile), "supervisor reply written to channel replies/");
		assert.equal(JSON.parse(fs.readFileSync(replyFile, "utf8")).message, "Yes, go ahead");

		// 4. Resume finished card.
		const resumeRes = await act({ row: "run-done", action: "resume", text: "Add one more test" });
		assert.equal(resumeRes.ok, true);
		assert.deepEqual(rpcCalls.at(-1), { method: "resume", params: { id: "run-done", message: "Add one more test" } });

		// 5. Re-run finished card via RPC spawn forwards thinking, output, and skills.
		const rerunRes = await act({ row: "run-done", action: "rerun" });
		assert.equal(rerunRes.ok, true);
		assert.deepEqual(rpcCalls.at(-1), {
			method: "spawn",
			params: { agent: "deckhand.worker", task: "Original task", async: true, cwd: wtCwd, model: "gpt-5", thinking: "high", output: "out.md", skills: ["tdd", "review"] },
		});

		// 6. Open Diff sends changes_open for worktree cwd.
		const diffRes = await act({ row: "run-live", action: "open-diff" });
		assert.equal(diffRes.ok, true);
		assert.deepEqual(commands.at(-1), { type: "changes_open", path: wtCwd });

		// 7. Toggle workflow group collapses and re-expands its child cards using collision-proof group: header id.
		assert.ok(subRows().some((r: any) => r.id === "wf-grp:task-1"), "workflow children visible before collapse");
		const colRes = await act({ row: "group:wf-grp", action: "toggle-group" });
		assert.equal(colRes.ok, true);
		await new Promise((r) => realSetTimeout(r, 40));
		assert.ok(!subRows().some((r: any) => r.id === "wf-grp:task-1"), "workflow children hidden after collapse");
		assert.equal(subRows().find((r: any) => r.id === "group:wf-grp")?.collapsed, true);
		await act({ row: "group:wf-grp", action: "default" });
		await new Promise((r) => realSetTimeout(r, 40));
		assert.ok(subRows().some((r: any) => r.id === "wf-grp:task-1"), "workflow children restored after expand");

		// 8. Pruning a run unlinks its peek file; session_shutdown unlinks finished-run peek files too.
		currentRuns.splice(0, 1); // drop run-live from snapshot
		f.pi.events.emit("subagent:child-status", {});
		await new Promise((r) => realSetTimeout(r, 40));
		assert.equal(fs.existsSync(livePeekPath), false, "pruned run peek file unlinked");
		assert.equal(fs.existsSync(donePeekPath), true, "still-listed finished run peek file still exists before shutdown");
		await f.fire("session_shutdown");
		assert.equal(fs.existsSync(donePeekPath), false, "session_shutdown cleans up finished run peek file");
	} finally {
		await f.fire("session_shutdown");
		if (prevSock === undefined) delete process.env.DECKHAND_SOCKET;
		else process.env.DECKHAND_SOCKET = prevSock;
		if (prevTok === undefined) delete process.env.DECKHAND_TOKEN;
		else process.env.DECKHAND_TOKEN = prevTok;
		if (prevRoot === undefined) delete process.env.PI_SUBAGENTS_TEMP_ROOT;
		else process.env.PI_SUBAGENTS_TEMP_ROOT = prevRoot;
		if (prevAgentDir === undefined) delete process.env.PI_CODING_AGENT_DIR;
		else process.env.PI_CODING_AGENT_DIR = prevAgentDir;
		forgetDeckhandEnv();
		fs.rmSync(tmpDir, { recursive: true, force: true });
	}
});

test("subagentCardRows: workflow step literally named 'group' never collides with group header, and rerun carries confirm + thinking/output/skills from status", () => {
	const now = 1_700_000_000_000;
	const runs: Run[] = [
		{
			id: "wf-col",
			kind: "workflow",
			state: "running",
			startedAt: now - 10_000,
			children: [
				{ id: "group", kind: "step", label: "group", agent: "worker-a", state: "running", startedAt: now - 10_000 },
				{ id: "other", kind: "step", label: "other", agent: "worker-b", state: "queued" },
			],
		},
		{
			id: "group",
			kind: "workflow",
			state: "running",
			startedAt: now - 5_000,
			children: [
				{ id: "group", kind: "step", label: "group", agent: "worker-c", state: "running", startedAt: now - 5_000 },
				{ id: "step-2", kind: "step", label: "step-2", agent: "worker-d", state: "queued" },
			],
		},
		singleRun({ id: "done-meta", agent: "worker", state: "complete", startedAt: now - 20_000, endedAt: now - 2_000 }),
	];
	const statuses = new Map<string, any>([
		["done-meta", { mode: "single", steps: [{ agent: "worker", thinking: "medium", output: "report.md", skills: ["verify"] }] }],
	]);
	const launchMeta = new Map([["done-meta", { agent: "worker", task: "Check build" }]]);
	const { rows, targets } = subagentCardRows({ runs, todos: [], shells: [], statuses, launchMeta }, now);

	// wf-col header and its step literally named "group" must have distinct row IDs and targets.
	const wfColHeader = rows.find((r) => r.group_id === "wf-col" && !r.indent);
	const wfColGroupStep = rows.find((r) => r.group_id === "wf-col" && r.title === "worker-a");
	assert.ok(wfColHeader?.id && wfColGroupStep?.id, "both header and step named 'group' present");
	assert.notEqual(wfColHeader!.id, wfColGroupStep!.id, "header and step named 'group' have distinct row IDs");
	assert.equal(targets.get(wfColHeader!.id!)?.isGroupHeader, true);
	assert.equal(targets.get(wfColGroupStep!.id!)?.isGroupHeader, undefined);

	// Adversarial run with id="group" and step id="group" also has distinct row IDs and targets.
	const advHeader = rows.find((r) => r.group_id === "group" && !r.indent);
	const advStep = rows.find((r) => r.group_id === "group" && r.title === "worker-c");
	assert.ok(advHeader?.id && advStep?.id, "adversarial run id='group' header and step both present");
	assert.notEqual(advHeader!.id, advStep!.id, "adversarial run id='group' header and step have distinct row IDs");
	assert.equal(targets.get(advHeader!.id!)?.isGroupHeader, true);
	assert.equal(targets.get(advStep!.id!)?.isGroupHeader, undefined);

	// Every row id across the entire panel is unique.
	const ids = rows.map((r) => r.id).filter(Boolean);
	assert.equal(new Set(ids).size, ids.length, "all panel row IDs unique");

	// Rerun action requires confirm and merges thinking/output/skills from status metadata.
	const doneRow = rows.find((r) => r.id === "done-meta");
	const rerunAct = doneRow?.actions?.find((a) => a.id === "rerun");
	assert.equal(rerunAct?.confirm, true, "rerun action requires confirmation");
	assert.deepEqual(targets.get("done-meta")?.rerun, {
		agent: "worker",
		task: "Check build",
		thinking: "medium",
		output: "report.md",
		skills: ["verify"],
	});
});
