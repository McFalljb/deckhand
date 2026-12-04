import assert from "node:assert/strict";
import fs from "node:fs";
import { registerHooks } from "node:module";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { COMMAND_EVENT, forgetDeckhandEnv, MODE_EVENT, PANEL_ACTION_EVENT, PANELS_EVENT } from "../lib/protocol.ts";
import { capPanelRows, deskPanels, PANEL_TEXT_MAX, type Run, subagentTask } from "../lib/rows.ts";
import {
	resolveSubagentFile,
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

/** Real pi-subagents 0.84.0 single-run snapshot shape: top-level run has no model/thinking; step:0 carries them + activity. */
function singleRun(opts: {
	id: string;
	agent: string;
	state: string;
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
		state: opts.state,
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

test("subagentCardRows: real-shape single runs, all states (incl. partial, rejected, pending), nested counts, and plain fallback with task", () => {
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
				{ id: "host-1", kind: "host-step", label: "check", state: "complete" }, // excluded from nested count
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
		// Non-blocking contact_supervisor (progress_update): no activity.state === "needs_attention" -> Running!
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

	const tasks = new Map<string, string[]>([
		["run-wait", ["Fix the right sidebar layout\nand verify narrow width"]],
		["run-live", ["Refactor status cache"]],
	]);
	// Real status.json shape: top-level outputFile/sessionFile/totalTokens; steps have NO index and NO outputFile.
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
				steps: [{ agent: "deckhand.worker", tokens: { window: 12_500 } }], // no contextLimit -> raw tokens
			},
		],
	]);
	const attention = new Map<string, "supervisor" | "attention">([
		["run-wait:step:0", "supervisor"],
		["run-paused:step:0", "supervisor"], // paused run MUST show Paused, not Waiting on supervisor
	]);

	const { rows } = subagentCardRows({ runs, todos: [], shells: [], tasks, statuses, attention }, now);
	assert.deepEqual(rows[0], { text: "Subagents · 4 running", head: true });
	const cards = rows.slice(1);
	assert.equal(cards.length, 11);

	// Ordering: Group 0 (waiting/attention) -> Group 1 (running/queued/paused) -> Group 2 (finished).
	assert.deepEqual(
		cards.map((c) => [c.id, c.badge, c.tone]),
		[
			["run-attn", "Needs attention", "warning"],
			["run-wait", "Waiting on supervisor", "warning"],
			["run-queued", "Queued", "muted"],
			["run-progress", "Running", "accent"],
			["run-live", "Running", "accent"],
			["run-paused", "Paused", "warning"],
			["run-stop", "Stopped", "muted"],
			["run-rej", "Rejected", "error"],
			["run-fail", "Failed", "error"],
			["run-partial", "Partial", "warning"],
			["run-done", "Done", "success"],
		],
	);

	// Inspect rich waiting card: nested counts BOTH step-attached and run-attached nested runs (excluding host-step), plain fallback carries task.
	const waitCard = cards.find((c) => c.id === "run-wait")!;
	assert.equal(waitCard.title, "deckhand.worker");
	assert.equal(waitCard.subtitle, "Fix the right sidebar layout and verify narrow width");
	assert.match(waitCard.text, /deckhand\.worker/);
	assert.match(waitCard.text, /30s/);
	assert.match(waitCard.text, /Fix the right sidebar layout and verify narrow width/);
	assert.ok(Buffer.byteLength(waitCard.text, "utf8") <= PANEL_TEXT_MAX);
	assert.deepEqual(
		waitCard.chips?.map((ch) => ch.label),
		["claude-sonnet-4-5", "high", "42k/200k", "+2 nested"],
	);
	assert.deepEqual(waitCard.actions, [{ id: "interrupt", label: "Interrupt", tone: "warning", confirm: true }]);

	// Plain fallback for running card includes icon, agent, elapsed, tool, and task summary.
	const liveCard = cards.find((c) => c.id === "run-live")!;
	assert.equal(liveCard.text, "● deckhand.worker 15s · edit — Refactor status cache");
	assert.deepEqual(
		liveCard.chips?.map((ch) => ch.label),
		["gpt-5", "medium", "13k tok", "edit"],
	);

	// Queued and paused single runs offer "Stop run"; finished/partial/rejected/stopped offer no control action.
	assert.deepEqual(cards.find((c) => c.id === "run-queued")!.actions, [{ id: "stop", label: "Stop run", tone: "error", confirm: true }]);
	assert.deepEqual(cards.find((c) => c.id === "run-paused")!.actions, [{ id: "stop", label: "Stop run", tone: "error", confirm: true }]);
	for (const id of ["run-done", "run-partial", "run-fail", "run-rej", "run-stop"]) {
		assert.equal(cards.find((c) => c.id === id)!.actions, undefined, `${id} has no control action`);
	}
});

test("subagentCardRows: multi-step grouping line, sibling disambiguation, control actions, paused whole-run stop, external-job no-op, and omitted counts", () => {
	const now = 1_700_000_500_000;
	const wf: Run = {
		id: "wf-1",
		kind: "workflow",
		label: "deckhand.worker, deckhand.worker",
		state: "running",
		startedAt: now - 40_000,
		children: [
			{ id: "implA", kind: "step", label: "implA", agent: "deckhand.worker", model: "claude-sonnet-4", thinking: "high", state: "complete", startedAt: now - 40_000, endedAt: now - 20_000 },
			{ id: "implB", kind: "step", label: "implB", agent: "deckhand.worker", model: "gpt-5", state: "running", startedAt: now - 20_000, activity: { currentTool: "read" } },
		],
	};
	// Real workflow status.json: no tokens/contextLimit on steps.
	const wfStatuses = new Map<string, any>([
		["wf-1", { mode: "workflow", steps: [{ workflowKey: "implA", agent: "deckhand.worker", sessionName: "Build slice A" }, { workflowKey: "implB", agent: "deckhand.worker", sessionName: "Build slice B" }] }],
	]);
	const { rows: wfRows, targets: wfTargets } = subagentCardRows({ runs: [wf], todos: [], shells: [], statuses: wfStatuses }, now);
	assert.equal(wfRows.length, 4); // section head + "workflow · 2 agents" grouping line + 2 leaf cards
	assert.match(wfRows[1].text, /^● workflow · 2 agents 40s/);
	assert.equal(wfRows[1].id, undefined); // plain grouping row
	// Leaf cards disambiguate shared agent name with workflow key, use stable workflowKey row ids, and offer "Stop this step".
	assert.equal(wfRows[2].id, "wf-1:implB");
	assert.equal(wfRows[2].title, "deckhand.worker · implB");
	assert.equal(wfRows[2].subtitle, "Build slice B");
	assert.match(wfRows[2].text, /^  ● deckhand\.worker · implB 20s · read — Build slice B$/);
	assert.deepEqual(wfRows[2].actions, [{ id: "stop", label: "Stop this step", tone: "error", confirm: true }]);
	assert.equal(wfTargets.get("wf-1:implB")?.childId, "implB");
	assert.equal(wfRows[3].id, "wf-1:implA");
	assert.equal(wfRows[3].title, "deckhand.worker · implA");
	assert.equal(wfRows[3].actions, undefined);

	// Parallel run with two same-agent steps: disambiguated with #1/#2; when paused, every card offers "Stop run" with NO childId.
	const parPaused: Run = {
		id: "par-1",
		kind: "subagent",
		label: "deckhand.worker, deckhand.worker",
		state: "paused",
		startedAt: now - 30_000,
		children: [
			{ id: "step:0", kind: "step", label: "deckhand.worker", agent: "deckhand.worker", state: "paused", startedAt: now - 30_000 },
			{ id: "step:1", kind: "step", label: "deckhand.worker", agent: "deckhand.worker", state: "paused", startedAt: now - 25_000 },
		],
	};
	const { rows: pRows, targets: pTargets } = subagentCardRows({ runs: [parPaused], todos: [], shells: [] }, now);
	const pCards = pRows.filter((r) => r.id);
	assert.deepEqual(pCards.map((c) => c.title).sort(), ["deckhand.worker #1", "deckhand.worker #2"]);
	for (const c of pCards) {
		assert.deepEqual(c.actions, [{ id: "stop", label: "Stop run", tone: "error", confirm: true }]);
		assert.equal(pTargets.get(c.id!)?.childId, undefined, "paused multi-step Stop run sends no childId");
	}

	// external-job runner and capabilities.stop=false offer NO control action.
	const extJob = singleRun({ id: "ext-job-1", agent: "remote", state: "running", startedAt: now - 10_000 });
	const extCliNoStop = singleRun({ id: "ext-cli-nostop", agent: "cli", state: "running", startedAt: now - 9_000 });
	const extStatuses = new Map<string, any>([
		["ext-job-1", { mode: "single", steps: [{ agent: "remote", runnerType: "external-job", runnerStop: false }] }],
		["ext-cli-nostop", { mode: "single", steps: [{ agent: "cli", runnerType: "external-cli", runnerStop: false }] }],
	]);
	const { rows: extRows } = subagentCardRows({ runs: [extJob, extCliNoStop], todos: [], shells: [], statuses: extStatuses }, now);
	for (const c of extRows.filter((r) => r.id)) assert.equal(c.actions, undefined, `${c.id} must not offer Stop`);

	// Snapshot omitted children (10 parallel tasks, snapshot keeps 8 and reports omitted.children = 2) -> "+2 more".
	const par8: Run = {
		id: "par-10",
		kind: "subagent",
		label: "w",
		state: "running",
		startedAt: now - 10_000,
		children: Array.from({ length: 8 }, (_, i) => ({ id: `step:${i}`, kind: "step", label: `w${i}`, agent: `w${i}`, state: "running", startedAt: now - 10_000 })),
	};
	const { rows: omRows } = subagentCardRows({ runs: [par8], todos: [], shells: [], omitted: { runs: 0, children: 2 } }, now);
	assert.deepEqual(omRows.at(-1), { text: "+2 more", tone: "muted" });

	// 20 runs -> 12 cards + omitted.runs (3) -> "+11 more", preserved through deskPanels and capPanelRows.
	const runs20: Run[] = Array.from({ length: 20 }, (_, i) =>
		singleRun({ id: `run-${String(i).padStart(2, "0")}`, agent: `worker-${i}`, state: "running", startedAt: now - (20 - i) * 1000 }),
	);
	assert.equal(SUBAGENT_CARDS_MAX, 12);
	const panel = deskPanels({ runs: runs20, todos: [], shells: [], omitted: { runs: 3, children: 0 } }, now)[0];
	assert.equal(panel.rows.length, 1 + 12 + 1);
	assert.deepEqual(panel.rows.at(-1), { text: "+11 more", tone: "muted" });
	assert.deepEqual(capPanelRows(panel.rows).at(-1), { text: "+11 more", tone: "muted" });
});

test("subagentTask + subagentCardRows: chain with parallel group [A, {parallel:[B, C]}, D] maps every step accurately and omits after dynamic parallel", () => {
	const res = subagentTask(
		{
			chain: [
				{ agent: "a", task: "Task A" },
				{ parallel: [{ agent: "b", task: "Task B" }, { agent: "c", task: "Task C" }] },
				{ agent: "d", task: "Task D" },
			],
		},
		{ asyncId: "ch-1" },
	);
	assert.deepEqual(res, ["ch-1", ["Task A", "Task B", "Task C", "Task D"]]);

	// Dynamic parallel group expands at runtime -> tasks before it are kept, nothing after it can be misattributed.
	const dyn = subagentTask(
		{
			chain: [
				{ agent: "a", task: "Task A" },
				{ parallel: { agent: "w", task: "Dynamic work" }, collect: { as: "items" } },
				{ agent: "d", task: "Task D" },
			],
		},
		{ asyncId: "ch-dyn" },
	);
	assert.deepEqual(dyn, ["ch-dyn", ["Task A"]]);

	// Verify card subtitles for [A, {parallel:[B, C]}, D] match step:0..3 exactly.
	const now = 1_700_000_000_000;
	const chainRun: Run = {
		id: "ch-1",
		kind: "subagent",
		label: "a, b, c, d",
		state: "running",
		startedAt: now - 10_000,
		children: [
			{ id: "step:0", kind: "step", agent: "a", state: "complete", startedAt: now - 10_000, endedAt: now - 8_000 },
			{ id: "step:1", kind: "step", agent: "b", state: "complete", startedAt: now - 8_000, endedAt: now - 5_000 },
			{ id: "step:2", kind: "step", agent: "c", state: "running", startedAt: now - 8_000 },
			{ id: "step:3", kind: "step", agent: "d", state: "queued" },
		],
	};
	const { rows } = subagentCardRows({ runs: [chainRun], todos: [], shells: [], tasks: new Map([res!]) }, now);
	const byId = new Map(rows.filter((r) => r.id).map((r) => [r.id!, r.subtitle]));
	assert.equal(byId.get("ch-1:0"), "Task A");
	assert.equal(byId.get("ch-1:1"), "Task B");
	assert.equal(byId.get("ch-1:2"), "Task C");
	assert.equal(byId.get("ch-1:3"), "Task D");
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

test("subagentCardRows: hostile task text sanitized + redacted; over-long run id and step id mapped to stable hash", () => {
	const now = 1_700_000_000_000;
	const secret = "sk-ant-api03-1234567890abcdefghijklmnopQRSTUVWXYZ1234567890";
	const hostileTask = `\x1b[31mFix\u202e\u200b\u2066 auth\x07\nusing token ${secret}\r\nsecond line`;
	const longId = "run-" + "x".repeat(90);
	const { rows, targets } = subagentCardRows(
		{
			runs: [singleRun({ id: longId, agent: "deckhand.worker", state: "running", startedAt: now - 5_000 })],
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

	// Long UUID runId + UUID child step id -> hashed sub-<16hex>, distinct per step id.
	const wfId = "11111111-2222-3333-4444-555555555555";
	const stepA = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
	const stepB = "ffffffff-bbbb-cccc-dddd-eeeeeeeeeeee";
	const idA = subagentRowId(wfId, stepA);
	const idB = subagentRowId(wfId, stepB);
	assert.match(idA, /^sub-[0-9a-f]{16}$/);
	assert.match(idB, /^sub-[0-9a-f]{16}$/);
	assert.notEqual(idA, idB);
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

test("resolveSubagentFile: enforces per-run outputFile root and PI_CODING_AGENT_DIR sessions root, never calls existsSync on outside paths, and tests 3 fallbacks in order", (t) => {
	const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-sub-resolve-"));
	const asyncRoot = path.join(tmpDir, "async-subagent-runs");
	const agentDir = path.join(tmpDir, "pi-agent");
	const sessionsDir = path.join(agentDir, "sessions");
	const runDir = path.join(asyncRoot, "run-1");
	const otherRunDir = path.join(asyncRoot, "run-2");
	fs.mkdirSync(runDir, { recursive: true });
	fs.mkdirSync(otherRunDir, { recursive: true });
	fs.mkdirSync(path.join(sessionsDir, "proj"), { recursive: true });

	const validOut = path.join(runDir, "output.md");
	const validTrans = path.join(sessionsDir, "proj", "child.transcript.md");
	const validSess = path.join(sessionsDir, "proj", "child.session.jsonl");
	const outsideFile = path.join(tmpDir, "outside.txt");
	const siblingOut = path.join(otherRunDir, "output.md");
	const escapeLink = path.join(runDir, "escape.md");
	fs.writeFileSync(validOut, "out");
	fs.writeFileSync(validTrans, "trans");
	fs.writeFileSync(validSess, "{}");
	fs.writeFileSync(outsideFile, "secret");
	fs.writeFileSync(siblingOut, "sibling");
	fs.symlinkSync(outsideFile, escapeLink);

	const prevAgentDir = process.env.PI_CODING_AGENT_DIR;
	process.env.PI_CODING_AGENT_DIR = agentDir;
	const existsSpy = t.mock.method(fs, "existsSync");

	try {
		// 1. Output file pointing outside run folder (network volume, /etc/passwd, sibling run, or escaping symlink) is refused with zero existsSync calls.
		for (const badPath of ["/Volumes/slow-net/out.md", "/etc/passwd", outsideFile, siblingOut, escapeLink]) {
			const res = resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, outputFile: badPath }, asyncRoot);
			assert.equal(res.path, undefined, `must refuse outputFile=${badPath}`);
			assert.match(res.error ?? "", /outside|allowed/i);
		}
		// 2. transcriptPath and sessionFile pointing outside PI_CODING_AGENT_DIR/sessions are refused.
		const badTrans = resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, transcriptPath: outsideFile }, asyncRoot);
		assert.equal(badTrans.path, undefined);
		assert.match(badTrans.error ?? "", /outside|allowed/i);

		const badSess = resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, sessionFile: outsideFile }, asyncRoot);
		assert.equal(badSess.path, undefined);
		assert.match(badSess.error ?? "", /outside|allowed/i);

		assert.equal(existsSpy.mock.callCount(), 0, "resolveSubagentFile must never call fs.existsSync");

		// 3. Three fallbacks in exact order: outputFile -> transcriptPath -> sessionFile.
		const r1 = resolveSubagentFile(
			{ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, outputFile: validOut, transcriptPath: validTrans, sessionFile: validSess },
			asyncRoot,
		);
		assert.equal(r1.path, fs.realpathSync(validOut));

		const r2 = resolveSubagentFile(
			{ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, outputFile: path.join(runDir, "missing.md"), transcriptPath: validTrans, sessionFile: validSess },
			asyncRoot,
		);
		assert.equal(r2.path, fs.realpathSync(validTrans));

		const r3 = resolveSubagentFile(
			{
				rowId: "run-1",
				runId: "run-1",
				isMultiStep: false,
				live: true,
				outputFile: path.join(runDir, "missing.md"),
				transcriptPath: path.join(sessionsDir, "proj", "missing.md"),
				sessionFile: validSess,
			},
			asyncRoot,
		);
		assert.equal(r3.path, fs.realpathSync(validSess));
		assert.equal(existsSpy.mock.callCount(), 0, "still zero existsSync calls");
	} finally {
		if (prevAgentDir === undefined) delete process.env.PI_CODING_AGENT_DIR;
		else process.env.PI_CODING_AGENT_DIR = prevAgentDir;
		fs.rmSync(tmpDir, { recursive: true, force: true });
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
		{ type: "message", message: { role: "toolResult", toolCallId: "tc-1", toolName: "subagent", isError: false, details: { asyncId: "run-1", runId: "run-1" } } },
		{ type: "message", message: { role: "toolResult", toolCallId: "tc-2", toolName: "subagent", isError: false, details: { asyncId: "run-2", runId: "run-2" } } },
		{ type: "message", message: { role: "toolResult", toolCallId: "tc-3", toolName: "subagent", isError: false, details: { mode: "management", results: [] } } },
	];
	const recovered = subagentTasksFromBranch(branch);
	assert.deepEqual(recovered.get("run-1"), ["Implement cards with tests"]);
	assert.deepEqual(recovered.get("run-2"), ["Task A", "Task B part 2"]);
});

test("panels extension: attention clears on reply/pause, workflow step reorder preserves stop target, paused multi-step stop, refused RPC toast, hardened open, readonly guard", async (t) => {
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
	const sessWf = path.join(sessionsDir, "run-wf.session.jsonl");
	fs.mkdirSync(path.dirname(outNative), { recursive: true });
	fs.writeFileSync(outNative, "output 1\n");
	fs.writeFileSync(transExtCli, "transcript 2\n");
	fs.writeFileSync(sessWf, '{"type":"session"}\n');

	// Real status.json shapes: top-level outputFile/sessionFile, no steps[].index, no steps[].outputFile.
	writeRunStatus(asyncRoot, "run-native", {
		mode: "single",
		outputFile: outNative,
		steps: [{ agent: "deckhand.worker", activityState: "needs_attention", tokens: { window: 42_000 }, contextLimit: 200_000 }],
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
	writeRunStatus(asyncRoot, "run-wf", {
		mode: "workflow",
		steps: [
			{ workflowKey: "plan", agent: "deckhand.worker", sessionFile: sessWf },
			{ workflowKey: "implA", agent: "deckhand.worker", sessionFile: sessWf },
			{ workflowKey: "implB", agent: "deckhand.worker", sessionFile: sessWf },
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
				{ id: "plan", kind: "step", label: "plan", agent: "deckhand.worker", state: "complete", startedAt: now - 10_000, endedAt: now - 8_000 },
				{ id: "implA", kind: "step", label: "implA", agent: "deckhand.worker", state: "queued", startedAt: now - 8_000 },
				{ id: "implB", kind: "step", label: "implB", agent: "deckhand.worker", state: "queued", startedAt: now - 7_000 },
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
			f.pi.events.emit(`subagents:rpc:v1:reply:${req.requestId}`, { success: false, error: { message: "Child is not available to stop." } });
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
			{ type: "message", message: { role: "assistant", content: [{ type: "toolCall", id: "tc1", name: "subagent", arguments: { agent: "deckhand.worker", task: "Recovered after reload" } }] } },
			{ type: "message", message: { role: "toolResult", toolCallId: "tc1", toolName: "subagent", isError: false, details: { asyncId: "run-native", runId: "run-native" } } },
		];
		await f.fire("session_start", {}, f.ctx({ sessionManager: { getSessionId: () => "s1", getSessionFile: () => "", getBranch: () => branch } }));
		f.pi.events.emit(MODE_EVENT, true);
		await new Promise((r) => realSetTimeout(r, 40));

		// Check recovered subtitle + action labels.
		assert.equal(subRows().find((r: any) => r.id === "run-native")?.subtitle, "Recovered after reload");
		assert.deepEqual(subRows().find((r: any) => r.id === "run-native")?.actions, [{ id: "interrupt", label: "Interrupt", tone: "warning", confirm: true }]);
		assert.deepEqual(subRows().find((r: any) => r.id === "run-extcli")?.actions, [{ id: "stop", label: "Stop run", tone: "error", confirm: true }]);
		assert.equal(subRows().find((r: any) => r.id === "run-extjob")?.actions, undefined, "external-job with stop=false offers no control action");

		// Finding 1: supervisor_request + snapshot needs_attention -> "Waiting on supervisor" sorted first.
		currentRuns[0] = singleRun({
			id: "run-native",
			agent: "deckhand.worker",
			state: "running",
			startedAt: now - 20_000,
			model: "anthropic/claude-sonnet-4-5",
			thinking: "high",
			activity: { state: "needs_attention", currentTool: "contact_supervisor" },
		});
		f.pi.events.emit("subagent:control-event", { event: { type: "needs_attention", reason: "supervisor_request", runId: "run-native", index: 0 } });
		await new Promise((r) => realSetTimeout(r, 40));
		assert.equal(subRows()[1]?.id, "run-native");
		assert.equal(subRows()[1]?.badge, "Waiting on supervisor");
		assert.equal(subRows()[1]?.tone, "warning");

		// Supervisor replies -> next snapshot has no attention state (activity: {}) -> card returns to "Running" and is NO LONGER sorted first!
		currentRuns[0] = singleRun({
			id: "run-native",
			agent: "deckhand.worker",
			state: "running",
			startedAt: now - 20_000,
			model: "anthropic/claude-sonnet-4-5",
			thinking: "high",
			activity: {},
		});
		f.pi.events.emit("subagent:child-status", {});
		await new Promise((r) => realSetTimeout(r, 40));
		const nativeAfterReply = subRows().find((r: any) => r.id === "run-native");
		assert.equal(nativeAfterReply?.badge, "Running");
		assert.equal(nativeAfterReply?.tone, "accent");
		assert.notEqual(subRows()[1]?.id, "run-native", "no longer sorted first once attention clears");

		// Interrupt -> snapshot reports paused -> card shows "Paused" even if attention event lingered.
		currentRuns[0] = singleRun({
			id: "run-native",
			agent: "deckhand.worker",
			state: "paused",
			startedAt: now - 20_000,
			activity: { state: "needs_attention" },
		});
		f.pi.events.emit("subagent:child-status", {});
		await new Promise((r) => realSetTimeout(r, 40));
		assert.equal(subRows().find((r: any) => r.id === "run-native")?.badge, "Paused");
		assert.deepEqual(subRows().find((r: any) => r.id === "run-native")?.actions, [{ id: "stop", label: "Stop run", tone: "error", confirm: true }]);

		// Restore run-native to running for open/interrupt checks.
		currentRuns[0] = singleRun({ id: "run-native", agent: "deckhand.worker", state: "running", startedAt: now - 20_000 });
		f.pi.events.emit("subagent:child-status", {});
		await new Promise((r) => realSetTimeout(r, 40));

		// Finding 2: workflow steps swap order between publishes -> stopping implA's original row id still reaches implA!
		const implARowId = subRows().find((r: any) => r.title === "deckhand.worker · implA")?.id;
		assert.equal(implARowId, "run-wf:implA");
		// Swap implA and implB order in snapshot (implB starts running first!).
		currentRuns[4] = {
			...currentRuns[4],
			children: [
				{ id: "plan", kind: "step", label: "plan", agent: "deckhand.worker", state: "complete", startedAt: now - 10_000, endedAt: now - 8_000 },
				{ id: "implB", kind: "step", label: "implB", agent: "deckhand.worker", state: "running", startedAt: now - 6_000 },
				{ id: "implA", kind: "step", label: "implA", agent: "deckhand.worker", state: "queued", startedAt: now - 8_000 },
			],
		};
		f.pi.events.emit("subagent:child-status", {});
		await new Promise((r) => realSetTimeout(r, 40));
		assert.deepEqual(await dispatch(implARowId, "stop"), { ok: true });
		assert.equal(rpcCalls.at(-1)?.method, "stop");
		assert.deepEqual(rpcCalls.at(-1)?.params, { id: "run-wf", childId: "implA" });

		// Finding 4: paused multi-step run -> Stop sends { id } with NO childId.
		currentRuns[4] = {
			...currentRuns[4],
			state: "paused",
			children: [
				{ id: "plan", kind: "step", label: "plan", agent: "deckhand.worker", state: "complete", startedAt: now - 10_000, endedAt: now - 8_000 },
				{ id: "implB", kind: "step", label: "implB", agent: "deckhand.worker", state: "paused", startedAt: now - 6_000 },
				{ id: "implA", kind: "step", label: "implA", agent: "deckhand.worker", state: "paused", startedAt: now - 8_000 },
			],
		};
		f.pi.events.emit("subagent:child-status", {});
		await new Promise((r) => realSetTimeout(r, 40));
		assert.deepEqual(await dispatch("run-wf:implB", "stop"), { ok: true });
		assert.deepEqual(rpcCalls.at(-1)?.params, { id: "run-wf" });

		// Refused RPC action surfaces error message for toast.
		refuseStop = true;
		const rRefused = await dispatch("run-wf:implB", "stop");
		assert.deepEqual(rRefused, { ok: false, error: "Child is not available to stop." });
		refuseStop = false;

		// Hardened open: in-root outputFile -> transcriptPath -> sessionFile; outside path refused with error and no show_file call.
		assert.deepEqual(await dispatch("run-native", "default"), { ok: true, data: { focus_tab_id: 77 } });
		assert.equal(showCalls.at(-1)?.path, fs.realpathSync(outNative));

		assert.deepEqual(await dispatch("run-extcli", "default"), { ok: true, data: { focus_tab_id: 77 } });
		assert.equal(showCalls.at(-1)?.path, fs.realpathSync(transExtCli));

		assert.deepEqual(await dispatch("run-wf:implA", "default"), { ok: true, data: { focus_tab_id: 77 } });
		assert.equal(showCalls.at(-1)?.path, fs.realpathSync(sessWf));

		const callsBeforeOutside = showCalls.length;
		const rOutside = await dispatch("run-outside", "default");
		assert.equal(rOutside.ok, false);
		assert.match(rOutside.error, /outside|allowed/i);
		assert.equal(showCalls.length, callsBeforeOutside, "outside path must never reach show_file");

		// Interrupt on single native; mismatched interrupt on external-cli refused; finished run refused; unknown row refused.
		assert.deepEqual(await dispatch("run-native", "interrupt"), { ok: true });
		assert.equal(rpcCalls.at(-1)?.method, "interrupt");
		assert.deepEqual(rpcCalls.at(-1)?.params, { id: "run-native" });

		assert.equal((await dispatch("run-extcli", "interrupt")).ok, false);
		assert.equal((await dispatch("run-extjob", "stop")).ok, false);
		assert.match((await dispatch("run-done", "interrupt")).error, /already finished/i);
		assert.equal((await dispatch("does-not-exist", "default")).ok, false);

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
		if (prevAgentDir === undefined) delete process.env.PI_CODING_AGENT_DIR;
		else process.env.PI_CODING_AGENT_DIR = prevAgentDir;
		if (prevRo === undefined) delete process.env.PI_KIT_READONLY;
		else process.env.PI_KIT_READONLY = prevRo;
		forgetDeckhandEnv();
		fs.rmSync(tmpDir, { recursive: true, force: true });
	}
});
