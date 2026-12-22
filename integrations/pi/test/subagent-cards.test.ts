// Subagent sidebar cards, status cache, path resolution hardening, Atlas session dirs, and panels extension actions.
import "./subagent-env.ts"; // first: a home, temp folder and environment of its own
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { COMMAND_EVENT, MODE_EVENT, PANEL_ACTION_EVENT, PANELS_EVENT } from "../lib/protocol.ts";
import { capPanelRows, deskPanels, type Line, PANEL_TEXT_MAX, PANEL_WIRE_MAX_BYTES, type Run } from "../lib/rows.ts";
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
import { createFakePi, installPiStubs, type Scope, waitUntil, withScope, withScopeSync, witnesses } from "./pi-suite-helpers.ts";

installPiStubs();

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

const agyLine = (totalTokens: number, provider = "antigravity", api = "antigravity-acp") =>
	JSON.stringify({ type: "message", message: { role: "assistant", provider, api, usage: { input: 200_000, cacheRead: 2_456_745, totalTokens, cost: { total: 0.42 } } } });

/** Pure read-only structural invariant checker for built subagent card rows. */
function checkSubagentRowsInvariants(rows: any[]) {
	const ids = new Set<string>();
	for (const r of rows) {
		assert.ok(Buffer.byteLength(r.text, "utf8") <= PANEL_TEXT_MAX, `row text exceeds PANEL_TEXT_MAX: ${r.text}`);
		if (r.id) {
			assert.equal(ids.has(r.id), false, `duplicate row id: ${r.id}`);
			ids.add(r.id);
			assert.ok(r.id.length <= 64, `row id too long: ${r.id}`);
		}
		if (r.subtitle) {
			assert.ok(!/[\x00-\x1f\x7f\u200b\u202e\u2066]/.test(r.subtitle), `unsanitized subtitle: ${JSON.stringify(r.subtitle)}`);
		}
	}
}

/** Shared panels extension harness with LIFO env/shutdown cleanup and zero blind sleeps. */
async function mountPanels(
	s: Scope,
	t: test.TestContext,
	opts: {
		tempRoot: string;
		agentDir: string;
		readonly?: string;
		cwd?: string;
		sessionId?: string;
		sessionFile?: string;
		branch?: any[];
		getRuns: () => Run[];
		onRpc?: (req: any) => any;
		createdTabId?: number;
	},
) {
	const realSetTimeout = globalThis.setTimeout;
	t.mock.method(globalThis, "setTimeout", ((fn: (...a: any[]) => void, ms?: number, ...a: any[]) => realSetTimeout(fn, ms === 250 ? 5 : ms, ...a)) as any);
	s.deckhandEnv({
		DECKHAND_SOCKET: "/tmp/fake-sub-cards.sock",
		DECKHAND_TOKEN: "tok-sub-cards",
		PI_SUBAGENTS_TEMP_ROOT: opts.tempRoot,
		PI_CODING_AGENT_DIR: opts.agentDir,
		PI_KIT_READONLY: opts.readonly,
	});
	const f = createFakePi({ sessionId: opts.sessionId ?? "s1" });
	const published: any[][] = [];
	const rpcCalls: any[] = [];
	const commands: any[] = [];
	const api = f.api("deckhand");
	f.events.on(PANELS_EVENT, (list: any[]) => published.push(list));
	f.events.on("subagents:rpc:v1:request", (req: any) => {
		rpcCalls.push(req);
		const custom = opts.onRpc?.(req);
		if (custom !== undefined) {
			f.events.emit(`subagents:rpc:v1:reply:${req.requestId}`, custom);
			return;
		}
		if (req.method === "status") {
			f.events.emit(`subagents:rpc:v1:reply:${req.requestId}`, { success: true, data: { asyncSnapshot: { runs: opts.getRuns() } } });
		} else {
			f.events.emit(`subagents:rpc:v1:reply:${req.requestId}`, { success: true, data: { message: `${req.method} ok` } });
		}
	});
	f.events.on(COMMAND_EVENT, (req: any) => {
		commands.push(req.command);
		f.events.emit(`${COMMAND_EVENT}:reply:${req.requestId}`, { result: { ok: true, created_id: opts.createdTabId ?? 77 } });
	});

	const { default: panelsExt } = await import("../extensions/panels/index.ts");
	panelsExt(api);
	s.defer(() => f.fire("session_shutdown"));

	const startCtx = {
		...f.ctx,
		cwd: opts.cwd ?? process.cwd(),
		sessionManager: {
			getSessionId: () => opts.sessionId ?? "s1",
			getSessionFile: () => opts.sessionFile ?? "",
			getBranch: () => opts.branch ?? [],
		},
	};
	await f.fire("session_start", {}, startCtx);
	f.events.emit(MODE_EVENT, true);

	const subRows = () => published.at(-1)?.find((p) => p.panel === "subagents")?.rows ?? [];
	const waitRows = (pred: (rows: any[]) => boolean, label: string) =>
		waitUntil(() => {
			const rows = subRows();
			return pred(rows) ? rows : undefined;
		}, { timeoutMs: 3000, label });
	const act = (payload: Record<string, unknown>, assertHandled = true) =>
		new Promise<any>((resolve) => {
			const req = { panel: "subagents", handled: false, reply: resolve, ...payload };
			f.events.emit(PANEL_ACTION_EVENT, req);
			if (assertHandled) assert.equal(req.handled, true, `subagents action ${payload.row}/${payload.action} handled`);
		});
	return { f, published, rpcCalls, commands, subRows, waitRows, act };
}

test("controlActionFor: exhaustive decision table with reachability witnesses", () => {
	const w = witnesses(["interrupt", "stop_run", "stop_whole_run", "none"]);
	const table: [string, Parameters<typeof controlActionFor>[0], ReturnType<typeof controlActionFor>][] = [
		["single native running", { runKind: "subagent", runState: "running", stepState: "running", isMultiStep: false }, { id: "interrupt", label: "Interrupt", tone: "warning" }],
		["single native running w/ queued step", { runKind: "subagent", runState: "running", stepState: "queued", isMultiStep: false }, { id: "stop-run", label: "Stop run", tone: "error" }],
		["single native queued", { runKind: "subagent", runState: "queued", stepState: "queued", isMultiStep: false }, { id: "stop-run", label: "Stop run", tone: "error" }],
		["single native paused", { runKind: "subagent", runState: "paused", stepState: "paused", isMultiStep: false }, { id: "stop-run", label: "Stop run", tone: "error" }],
		["single external-cli stop:true", { runKind: "subagent", runState: "running", stepState: "running", isMultiStep: false, runnerType: "external-cli", runnerStop: true }, { id: "stop-run", label: "Stop run", tone: "error" }],
		["external-job", { runKind: "subagent", runState: "running", stepState: "running", isMultiStep: false, runnerType: "external-job", runnerStop: false }, undefined],
		["external-cli stop:false", { runKind: "subagent", runState: "running", stepState: "running", isMultiStep: false, runnerType: "external-cli", runnerStop: false }, undefined],
		["single-card workflow running", { runKind: "workflow", runState: "running", stepState: "running", isMultiStep: false, statusMode: "workflow" }, { id: "stop-run", label: "Stop run", tone: "error" }],
		["multi-step workflow running", { runKind: "workflow", runState: "running", stepState: "running", isMultiStep: true, statusMode: "workflow" }, { id: "stop-run", label: "Stop whole run", tone: "error" }],
		["multi-step workflow queued", { runKind: "workflow", runState: "running", stepState: "queued", isMultiStep: true, statusMode: "workflow" }, { id: "stop-run", label: "Stop whole run", tone: "error" }],
		["multi-step workflow paused step", { runKind: "workflow", runState: "running", stepState: "paused", isMultiStep: true, statusMode: "workflow" }, { id: "stop-run", label: "Stop whole run", tone: "error" }],
		["multi-step workflow paused run", { runKind: "workflow", runState: "paused", stepState: "paused", isMultiStep: true, statusMode: "workflow" }, { id: "stop-run", label: "Stop whole run", tone: "error" }],
		["multi-step workflow done step", { runKind: "workflow", runState: "running", stepState: "complete", isMultiStep: true, statusMode: "workflow" }, { id: "stop-run", label: "Stop whole run", tone: "error" }],
		["finished single run", { runKind: "subagent", runState: "complete", stepState: "complete", isMultiStep: false }, undefined],
		["finished multi-step workflow", { runKind: "workflow", runState: "failed", stepState: "failed", isMultiStep: true, statusMode: "workflow" }, undefined],
	];
	for (const [name, input, want] of table) {
		const got = controlActionFor(input);
		assert.deepEqual(got, want, name);
		if (!got) w.hit("none");
		else if (got.id === "interrupt") w.hit("interrupt");
		else if (got.label === "Stop whole run") w.hit("stop_whole_run");
		else w.hit("stop_run");
	}
	w.assertAllHit("controlActionFor");
});

test("subagentCardRows & subagentCardTasks: all states, workflows, duplicate keys, truncation, attention grace, optional fields, sanitization, and collision-proof group IDs", () => {
	const now = 1_700_000_100_000;

	// 1. All 11 single-run states, ordering, chips, progress, nested expansion, and actions.
	const runs: Run[] = [
		singleRun({
			id: "run-wait", agent: "deckhand.worker", state: "running", startedAt: now - 30_000, model: "anthropic/claude-sonnet-4-5", thinking: "high",
			activity: { state: "needs_attention", currentTool: "contact_supervisor" },
			stepChildren: [{ id: "nest-1", kind: "subagent", label: "researcher", state: "running" }],
			runChildren: [{ id: "nest-2", kind: "subagent", label: "verifier", state: "complete" }, { id: "host-1", kind: "host-step", label: "check", state: "complete" }],
		}),
		singleRun({ id: "run-attn", agent: "deckhand.reviewer", state: "running", startedAt: now - 20_000, activity: { state: "needs_attention", currentTool: "bash" } }),
		singleRun({ id: "run-live", agent: "deckhand.worker", state: "running", startedAt: now - 15_000, model: "openai/gpt-5", thinking: "medium", activity: { currentTool: "edit" } }),
		singleRun({ id: "run-progress", agent: "deckhand.worker", state: "running", startedAt: now - 12_000, activity: { currentTool: "contact_supervisor" } }),
		singleRun({ id: "run-queued", agent: "deckhand.researcher", state: "pending", startedAt: now - 10_000 }),
		singleRun({ id: "run-paused", agent: "deckhand.simplifier", state: "paused", startedAt: now - 50_000, activity: { state: "needs_attention" } }),
		singleRun({ id: "run-done", agent: "deckhand.worker", state: "complete", startedAt: now - 90_000, endedAt: now - 60_000 }),
		singleRun({ id: "run-partial", agent: "deckhand.worker", state: "partial", startedAt: now - 85_000, endedAt: now - 50_000 }),
		singleRun({ id: "run-fail", agent: "deckhand.reviewer", state: "failed", startedAt: now - 80_000, endedAt: now - 40_000 }),
		singleRun({ id: "run-rej", agent: "deckhand.reviewer", state: "rejected", startedAt: now - 75_000, endedAt: now - 35_000 }),
		singleRun({ id: "run-stop", agent: "deckhand.worker", state: "stopped", startedAt: now - 70_000, endedAt: now - 30_000 }),
	];
	const stepTasks = new Map([["run-wait", new Map([["", "Fix the right sidebar layout\nand verify narrow width"]])], ["run-live", new Map([["", "Refactor status cache"]])]]);
	const statuses = new Map<string, any>([
		["run-wait", { mode: "single", outputFile: "/tmp/out-wait.md", totalTokens: { window: 42_000, total: 80_000 }, steps: [{ agent: "deckhand.worker", tokens: { window: 42_000 }, contextLimit: 200_000 }] }],
		["run-live", { mode: "single", outputFile: "/tmp/out-live.md", steps: [{ agent: "deckhand.worker", tokens: { window: 12_500 } }] }],
	]);
	const attention = new Map<string, { kind: "supervisor" | "attention"; at: number; seen: boolean }>([
		["run-wait:step:0", { kind: "supervisor", at: now - 1000, seen: true }],
		["run-paused:step:0", { kind: "supervisor", at: now - 1000, seen: true }],
	]);
	const { rows } = subagentCardRows({ runs, todos: [], shells: [], stepTasks, statuses, attention }, now);
	checkSubagentRowsInvariants(rows);
	assert.deepEqual(rows[0], { text: "Subagents · 4 running", head: true });
	const cards = rows.slice(1);
	assert.equal(cards.length, 13);
	assert.deepEqual(
		cards.filter((c) => !c.indent).map((c) => [c.id, c.copy_id, c.badge, c.tone]),
		[
			["run-attn", "run-attn", "Needs attention", "warning"], ["run-wait", "run-wait", "Waiting on supervisor", "warning"],
			["run-queued", "run-queued", "Queued", "muted"], ["run-progress", "run-progress", "Running", "accent"],
			["run-live", "run-live", "Running", "accent"], ["run-paused", "run-paused", "Paused", "warning"],
			["run-stop", "run-stop", "Stopped", "muted"], ["run-rej", "run-rej", "Rejected", "error"],
			["run-fail", "run-fail", "Failed", "error"], ["run-partial", "run-partial", "Partial", "warning"], ["run-done", "run-done", "Done", "success"],
		],
	);
	const waitCard = cards.find((c) => c.id === "run-wait")!;
	assert.equal(waitCard.title, "deckhand.worker");
	assert.equal(waitCard.subtitle, "Fix the right sidebar layout and verify narrow width");
	assert.deepEqual(waitCard.chips?.map((ch) => ch.label), ["claude-sonnet-4-5", "high", "42k/200k", "+2 nested"]);
	assert.equal(waitCard.progress, 0.21);
	assert.equal(waitCard.progress_tone, "dim");
	assert.equal(waitCard.group_id, "run-wait");
	assert.deepEqual(waitCard.actions, [
		{ id: "reply", label: "Reply to supervisor…", tone: "warning", prompt: "Reply to supervisor…" },
		{ id: "toggle-group", label: "Collapse nested", tone: "muted" },
		{ id: "interrupt", label: "Interrupt", tone: "warning", confirm: true },
	]);
	assert.equal(cards.filter((c) => c.indent === 1 && c.group_id === "run-wait").length, 2);
	const liveCard = cards.find((c) => c.id === "run-live")!;
	assert.equal(liveCard.text, "● deckhand.worker 15s · edit — Refactor status cache");
	assert.deepEqual(liveCard.chips?.map((ch) => ch.label), ["gpt-5", "medium", "13k tok", "edit"]);
	assert.deepEqual(liveCard.actions, [{ id: "steer", label: "Steer…", tone: "accent", prompt: "Steer subagent…" }, { id: "interrupt", label: "Interrupt", tone: "warning", confirm: true }]);
	assert.deepEqual(cards.find((c) => c.id === "run-queued")!.actions, [{ id: "stop-run", label: "Stop run", tone: "error", confirm: true }]);
	assert.deepEqual(cards.find((c) => c.id === "run-paused")!.actions, [{ id: "resume", label: "Resume…", tone: "accent", prompt: "Follow-up prompt…" }, { id: "stop-run", label: "Stop run", tone: "error", confirm: true }]);
	for (const id of ["run-done", "run-partial", "run-fail", "run-rej", "run-stop"]) {
		assert.deepEqual(cards.find((c) => c.id === id)!.actions, [{ id: "resume", label: "Resume…", tone: "accent", prompt: "Follow-up prompt…" }]);
	}

	// 2. Workflows (tasks + chain), N5 duplicate workflowKeys, N1 truncation past SUBAGENT_CARDS_MAX (24), and branch recovery.
	const tasksParsed = subagentCardTasks({ tasks: [{ agent: "deckhand.worker", task: "Implement slice A\nwith tests" }, { agent: "deckhand.worker", task: "Implement slice B" }] }, { asyncId: "wf-tasks" })!;
	assert.equal(tasksParsed[0], "wf-tasks");
	assert.equal(tasksParsed[1].get("task-1"), "Implement slice A\nwith tests"); // the whole task (its first two lines: the subtitle)
	assert.equal(tasksParsed[1].get("task-2"), "Implement slice B");
	const wfTasksRun: Run = {
		id: "wf-tasks", kind: "workflow", label: "deckhand.worker, deckhand.worker", state: "running", startedAt: now - 40_000,
		children: [
			{ id: "task-1", kind: "step", label: "task-1", agent: "deckhand.worker", model: "claude-sonnet-4", thinking: "high", state: "complete", startedAt: now - 40_000, endedAt: now - 20_000 },
			{ id: "task-2", kind: "step", label: "task-2", agent: "deckhand.worker", model: "gpt-5", state: "running", startedAt: now - 20_000, activity: { currentTool: "read" } },
		],
	};
	const wfTasksStatus = new Map<string, any>([["wf-tasks", { mode: "workflow", steps: [{ workflowKey: "task-1", runId: "child-t1", agent: "deckhand.worker", sessionName: "Fallback A" }, { workflowKey: "task-2", runId: "child-t2", agent: "deckhand.worker", sessionName: "Fallback B" }] }]]);
	const { rows: tRows } = subagentCardRows({ runs: [wfTasksRun], todos: [], shells: [], stepTasks: new Map([tasksParsed]), statuses: wfTasksStatus }, now);
	checkSubagentRowsInvariants(tRows);
	assert.equal(tRows.length, 4);
	assert.match(tRows[1].text, /^● workflow · 2 agents 40s/);
	assert.equal(tRows[2].id, "wf-tasks:task-2");
	assert.equal(tRows[2].copy_id, "wf-tasks");
	assert.equal(tRows[2].title, "deckhand.worker · task-2");
	assert.equal(tRows[2].subtitle, "Implement slice B");
	assert.match(tRows[2].text, /^  ● deckhand\.worker · task-2 20s · read — Implement slice B$/);
	assert.deepEqual(tRows[2].actions, [{ id: "steer", label: "Steer…", tone: "accent", prompt: "Steer subagent…" }, { id: "stop-run", label: "Stop whole run", tone: "error", confirm: true }]);
	assert.equal(tRows[3].id, "wf-tasks:task-1");
	assert.equal(tRows[3].copy_id, "wf-tasks");
	assert.deepEqual(tRows[3].actions, [{ id: "resume", label: "Resume…", tone: "accent", prompt: "Follow-up prompt…" }, { id: "stop-run", label: "Stop whole run", tone: "error", confirm: true }]);

	const chainParsed = subagentCardTasks({ chain: [{ agent: "a", task: "Task A" }, { parallel: [{ agent: "b", task: "Task B" }, { agent: "c", task: "Task C" }] }, { agent: "d", task: "Task D" }] }, { asyncId: "wf-chain" })!;
	const wfChainRun: Run = {
		id: "wf-chain", kind: "workflow", label: "a, b, c, +1 more", state: "running", startedAt: now - 10_000,
		children: [
			{ id: "step-1", kind: "step", label: "step-1", agent: "a", state: "complete", startedAt: now - 10_000, endedAt: now - 8_000 },
			{ id: "step-2-1", kind: "step", label: "step-2-1", agent: "b", state: "complete", startedAt: now - 8_000, endedAt: now - 5_000 },
			{ id: "step-2-2", kind: "step", label: "step-2-2", agent: "c", state: "running", startedAt: now - 8_000 },
			{ id: "step-3", kind: "step", label: "step-3", agent: "d", state: "queued" },
		],
	};
	const { rows: chRows } = subagentCardRows({ runs: [wfChainRun], todos: [], shells: [], stepTasks: new Map([chainParsed]) }, now);
	const byId = new Map(chRows.filter((r) => r.id).map((r) => [r.id!, r.subtitle]));
	assert.deepEqual([byId.get("wf-chain:step-1"), byId.get("wf-chain:step-2-1"), byId.get("wf-chain:step-2-2"), byId.get("wf-chain:step-3")], ["Task A", "Task B", "Task C", "Task D"]);

	// N5 duplicate workflowKey disambiguation + N1 truncation + branch recovery.
	const dupWf: Run = {
		id: "wf-dup", kind: "workflow", label: "r, r", state: "running", startedAt: now - 10_000,
		children: [
			{ id: "review", kind: "step", label: "review", agent: "deckhand.reviewer", state: "complete", startedAt: now - 10_000, endedAt: now - 6_000 },
			{ id: "review", kind: "step", label: "review", agent: "deckhand.reviewer", state: "running", startedAt: now - 5_000 },
		],
	};
	const dupStatus = new Map<string, any>([["wf-dup", { mode: "workflow", steps: [{ workflowKey: "review", runId: "child-aaa11111", agent: "deckhand.reviewer", sessionFile: "/tmp/s1.jsonl" }, { workflowKey: "review", runId: "child-bbb22222", agent: "deckhand.reviewer", sessionFile: "/tmp/s2.jsonl" }] }]]);
	const { rows: dupRows, targets: dupTargets } = subagentCardRows({ runs: [dupWf], todos: [], shells: [], statuses: dupStatus }, now);
	checkSubagentRowsInvariants(dupRows);
	const dupCards = dupRows.filter((r) => r.id && r.indent === 1);
	assert.equal(dupCards.length, 2);
	assert.notEqual(dupCards[0].id, dupCards[1].id);
	assert.deepEqual(new Set(dupCards.map((c) => dupTargets.get(c.id!)?.sessionFile)), new Set(["/tmp/s1.jsonl", "/tmp/s2.jsonl"]));

	const runs30 = Array.from({ length: 30 }, (_, i) => singleRun({ id: `run-${String(i).padStart(2, "0")}`, agent: `worker-${i}`, state: "running", startedAt: now - (30 - i) * 1000 }));
	assert.equal(SUBAGENT_CARDS_MAX, 24);
	const panel30 = deskPanels({ runs: runs30, todos: [], shells: [] }, now)[0];
	assert.equal(panel30.rows.length, 1 + 24 + 1);
	assert.deepEqual(panel30.rows.at(-1), { text: "+6 more", tone: "muted" });
	assert.deepEqual(capPanelRows(panel30.rows).at(-1), { text: "+6 more", tone: "muted" });

	const recovered = subagentCardTasksFromBranch([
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
	]);
	assert.equal(recovered.get("run-1")?.get(""), "Implement cards\nwith tests\nline 3"); // whole tasks survive a reload
	assert.equal(recovered.get("run-2")?.get("task-1"), "Task A");
	assert.equal(recovered.get("run-2")?.get("task-2"), "Task B\npart 2");
	assert.equal(recovered.get("run-3")?.get("step-1"), "Step 1");
	assert.equal(recovered.get("run-3")?.get("step-2-1"), "Branch 1");
	assert.equal(recovered.get("run-3")?.get("step-2-2"), "Branch 2");

	// 3. S2 pruneAttention grace window.
	const t0 = 1_700_000_000_000;
	const attn = new Map<string, { kind: "supervisor" | "attention"; at: number; seen: boolean }>([
		["run-1:step:0", { kind: "supervisor", at: t0, seen: false }],
		["run-stale:step:0", { kind: "supervisor", at: t0 - ATTENTION_GRACE_MS - 10, seen: false }],
	]);
	const earlyRun = singleRun({ id: "run-1", agent: "worker", state: "running", startedAt: t0 - 1000, activity: {} });
	pruneAttention(attn, [earlyRun], undefined, t0 + 50);
	assert.equal(attn.get("run-1:step:0")?.seen, false);
	assert.equal(attn.has("run-stale:step:0"), false);
	const waitRun = singleRun({ id: "run-1", agent: "worker", state: "running", startedAt: t0 - 1000, activity: { state: "needs_attention", currentTool: "contact_supervisor" } });
	pruneAttention(attn, [waitRun], undefined, t0 + 120);
	assert.equal(attn.get("run-1:step:0")?.seen, true);
	assert.equal(subagentCardRows({ runs: [waitRun], todos: [], shells: [], attention: attn }, t0 + 120).rows[1].badge, "Waiting on supervisor");
	pruneAttention(attn, [earlyRun], undefined, t0 + 200);
	assert.equal(attn.has("run-1:step:0"), false);
	assert.equal(subagentCardRows({ runs: [earlyRun], todos: [], shells: [], attention: attn }, t0 + 200).rows[1].badge, "Running");

	// 4. Optional fields missing matrix (all 10 cases).
	const optCases: [string, Run, any, (c: any) => void][] = [
		["missing model", singleRun({ id: "m1", agent: "worker", state: "running", startedAt: now - 5_000, thinking: "high" }), undefined, (c) => assert.deepEqual(c.chips?.map((x: any) => x.label), ["high"])],
		["missing thinking", singleRun({ id: "m2", agent: "worker", state: "running", startedAt: now - 5_000, model: "claude-sonnet-4" }), undefined, (c) => assert.deepEqual(c.chips?.map((x: any) => x.label), ["claude-sonnet-4"])],
		["missing tokens", singleRun({ id: "m3", agent: "worker", state: "running", startedAt: now - 5_000 }), { mode: "single", steps: [{ agent: "worker" }] }, (c) => assert.equal(c.chips, undefined)],
		["missing contextLimit", singleRun({ id: "m4", agent: "worker", state: "running", startedAt: now - 5_000 }), { mode: "single", steps: [{ agent: "worker", tokens: { window: 9_400 } }] }, (c) => assert.deepEqual(c.chips?.map((x: any) => x.label), ["9k tok"])],
		["missing currentTool", singleRun({ id: "m5", agent: "worker", state: "running", startedAt: now - 5_000, activity: { state: "active_long_running" } }), undefined, (c) => assert.equal(c.chips, undefined)],
		["missing timestamps", singleRun({ id: "m6", agent: "worker", state: "complete" }), undefined, (c) => { assert.equal(c.started_ms, undefined); assert.equal(c.ended_ms, undefined); assert.equal(c.badge, "Done"); }],
		["[prompt redacted]", singleRun({ id: "m7", agent: "worker", state: "running" }), { mode: "single", steps: [{ agent: "worker", description: "[prompt redacted]", sessionName: "[prompt redacted]" }] }, (c) => assert.equal(c.subtitle, undefined)],
		["sessionName fallback", singleRun({ id: "m8", agent: "worker", state: "running" }), { mode: "single", steps: [{ agent: "worker", sessionName: "Audit auth token rotation" }] }, (c) => assert.equal(c.subtitle, "Audit auth token rotation")],
		["missing status.json", singleRun({ id: "m9", agent: "worker", state: "running", startedAt: now - 1000 }), undefined, (c) => { assert.equal(c.title, "worker"); assert.equal(c.badge, "Running"); }],
		["missing label/children", { id: "m10", state: "running" }, undefined, (c) => assert.equal(c.title, "subagent")],
	];
	for (const [name, run, status, check] of optCases) {
		const built = subagentCardRows({ runs: [run], todos: [], shells: [], statuses: status ? new Map([[run.id!, status]]) : undefined }, now);
		checkSubagentRowsInvariants(built.rows);
		assert.equal(built.rows.length, 2, name);
		check(built.rows[1]);
	}

	// 5. Hostile task sanitization, secret redaction, over-long run id hashing, N7 isolation, and collision-proof 'group' IDs.
	const secret = "sk-ant-api03-1234567890abcdefghijklmnopQRSTUVWXYZ1234567890";
	const longId = "run-" + "x".repeat(90);
	const hostile = subagentCardRows({ runs: [singleRun({ id: longId, agent: "deckhand.worker", state: "running", startedAt: now - 5_000 })], todos: [], shells: [], stepTasks: new Map([[longId, new Map([["", `\x1b[31mFix\u202e\u200b\u2066 auth\x07\nusing token ${secret}\r\nsecond line`]])]]) }, now);
	checkSubagentRowsInvariants(hostile.rows);
	const hCard = hostile.rows[1];
	assert.ok(hCard.subtitle && !hCard.subtitle.includes(secret));
	assert.ok(hCard.id && /^[A-Za-z0-9_.:-]+$/.test(hCard.id) && hCard.id === subagentRowId(longId));
	assert.equal(hCard.copy_id, longId);
	assert.equal(hostile.targets.get(hCard.id!)?.runId, longId);
	const idA = subagentRowId("11111111-2222-3333-4444-555555555555", "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee");
	const idB = subagentRowId("11111111-2222-3333-4444-555555555555", "ffffffff-bbbb-cccc-dddd-eeeeeeeeeeee");
	assert.match(idA, /^sub-[0-9a-f]{16}$/);
	assert.notEqual(idA, idB);

	const badRun: any = { id: "bad-run", state: "running" };
	Object.defineProperty(badRun, "children", { get() { throw new Error("corrupt snapshot"); } });
	const isolated = deskPanels({ runs: [badRun], shells: [{ id: "sh1", status: "running 1m", label: "npm test" }], todos: [{ id: 1, subject: "Keep other panels working", status: "in_progress" }] }, t0);
	assert.match(isolated[0].rows[0].text, /^subagents: corrupt snapshot/);
	assert.equal(isolated[0].rows[0].tone, "error");
	assert.equal(isolated[1].rows[1].text, "sh1 running 1m");
	assert.equal(isolated[2].rows[1].text, "▸ Keep other panels working");

	// Collision-proof 'group' step and adversarial run id='group' + rerun metadata merge.
	const colBuilt = subagentCardRows({
		runs: [
			{ id: "wf-col", kind: "workflow", state: "running", startedAt: now - 10_000, children: [{ id: "group", kind: "step", label: "group", agent: "worker-a", state: "running", startedAt: now - 10_000 }, { id: "other", kind: "step", label: "other", agent: "worker-b", state: "queued" }] },
			{ id: "group", kind: "workflow", state: "running", startedAt: now - 5_000, children: [{ id: "group", kind: "step", label: "group", agent: "worker-c", state: "running", startedAt: now - 5_000 }, { id: "step-2", kind: "step", label: "step-2", agent: "worker-d", state: "queued" }] },
			singleRun({ id: "done-meta", agent: "worker", state: "complete", startedAt: now - 20_000, endedAt: now - 2_000 }),
		],
		todos: [],
		shells: [],
		statuses: new Map([["done-meta", { mode: "single", steps: [{ agent: "worker", thinking: "medium", output: "report.md", skills: ["verify"] }] }]]),
		launchMeta: new Map([["done-meta", { agent: "worker", task: "Check build" }]]),
	}, now);
	checkSubagentRowsInvariants(colBuilt.rows);
	for (const [gid, worker] of [["wf-col", "worker-a"], ["group", "worker-c"]] as const) {
		const hdr = colBuilt.rows.find((r) => r.group_id === gid && !r.indent);
		const step = colBuilt.rows.find((r) => r.group_id === gid && r.title === worker);
		assert.ok(hdr?.id && step?.id && hdr.id !== step.id);
		assert.equal(colBuilt.targets.get(hdr!.id!)?.isGroupHeader, true);
		assert.equal(colBuilt.targets.get(step!.id!)?.isGroupHeader, undefined);
	}
	assert.equal(colBuilt.rows.find((r) => r.id === "done-meta")?.actions?.find((a) => a.id === "rerun")?.confirm, true);
	assert.deepEqual(colBuilt.targets.get("done-meta")?.rerun, { agent: "worker", task: "Check build", thinking: "medium", output: "report.md", skills: ["verify"] });
});

test("SubagentStatusCache & resolveSubagentFile: caching, Antigravity window/peak override, >512 KiB tail, Atlas dirs, and path/symlink/ELOOP/EACCES security", (t) => {
	// 1. Status cache validation + mtime/size hit + Antigravity sessionFile override + non-Agy I/O skip + >512 KiB tail growth.
	withScopeSync((s) => {
		const tmp = s.tempDir("dh-sub-cache-");
		const asyncRoot = path.join(tmp, "async-subagent-runs");
		const sessionsDir = path.join(tmp, "sessions");
		const outsideDir = path.join(tmp, "outside");
		fs.mkdirSync(path.join(sessionsDir, "proj"), { recursive: true });
		fs.mkdirSync(outsideDir, { recursive: true });

		const fp1 = writeRunStatus(asyncRoot, "run-1", { mode: "single", outputFile: path.join(asyncRoot, "run-1", "output.md"), steps: [{ agent: "worker", contextLimit: 200_000, tokens: { window: 50_000 } }] });
		writeRunStatus(asyncRoot, "run-bad", "{not valid json");
		writeRunStatus(asyncRoot, "run-huge", " ".repeat(300 * 1024));
		const outsideJson = path.join(outsideDir, "outside.json");
		fs.writeFileSync(outsideJson, JSON.stringify({ outputFile: "/etc/passwd" }));
		fs.mkdirSync(path.join(asyncRoot, "run-link"));
		fs.symlinkSync(outsideJson, path.join(asyncRoot, "run-link", "status.json"));

		let statusReads = 0;
		const cache = new SubagentStatusCache(asyncRoot, () => { statusReads += 1; }, sessionsDir);
		const m1 = cache.sync(["run-1", "run-bad", "run-huge", "run-link", "../escape", "a/b"]);
		assert.equal(m1.get("run-1")?.steps?.[0]?.tokens?.window, 50_000);
		for (const bad of ["run-bad", "run-huge", "run-link", "../escape", "a/b"]) assert.equal(m1.get(bad), undefined, bad);
		const readsAfter1 = statusReads;
		cache.sync(["run-1", "run-bad"]);
		assert.equal(statusReads, readsAfter1, "mtime+size hit");
		fs.writeFileSync(fp1, JSON.stringify({ mode: "single", outputFile: path.join(asyncRoot, "run-1", "b.log"), steps: [{ agent: "worker", tokens: { window: 60_000 } }] }));
		assert.equal(cache.sync(["run-1"]).get("run-1")?.outputFile, path.join(asyncRoot, "run-1", "b.log"));
		assert.equal(statusReads, readsAfter1 + 1);

		// Antigravity override (over, under, omitted/0-leg, workflow mixed, step-less) + security I/O skip + >512 KiB tail growth.
		const sessOver = path.join(sessionsDir, "proj", "agy-over.jsonl");
		const sessUnder = path.join(sessionsDir, "proj", "agy-under.jsonl");
		const sessOmitted = path.join(sessionsDir, "proj", "agy-omitted.jsonl");
		const normalSess = path.join(sessionsDir, "proj", "claude.jsonl");
		const outsideSess = path.join(outsideDir, "secret.jsonl");
		const escapeLink = path.join(sessionsDir, "proj", "escape.jsonl");
		const bigSess = path.join(sessionsDir, "proj", "big.jsonl");
		fs.writeFileSync(sessOver, `${JSON.stringify({ type: "session" })}\n${agyLine(95_000)}\n${agyLine(114_797)}\n`);
		fs.writeFileSync(sessUnder, `${agyLine(140_000)}\n`);
		fs.writeFileSync(sessOmitted, `${agyLine(140_000)}\n${agyLine(0)}\n`);
		fs.writeFileSync(normalSess, `${agyLine(50_000)}\n`);
		fs.writeFileSync(outsideSess, `${agyLine(50_000)}\n`);
		fs.symlinkSync(outsideSess, escapeLink);
		const filler = `${JSON.stringify({ type: "message", message: { role: "user", content: "x".repeat(4000) } })}\n`;
		fs.writeFileSync(bigSess, filler.repeat(160) + `${agyLine(123_456)}\n`);
		assert.ok(fs.statSync(bigSess).size > 512 * 1024);

		writeRunStatus(asyncRoot, "run-over", { mode: "single", sessionFile: sessOver, totalTokens: { window: 2_656_745, total: 2_700_000 }, steps: [{ agent: "deckhand.worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 2_656_745 } }] });
		writeRunStatus(asyncRoot, "run-under", { mode: "single", steps: [{ agent: "deckhand.worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 750_000 }, sessionFile: sessUnder }] });
		writeRunStatus(asyncRoot, "run-omitted", { mode: "single", steps: [{ agent: "deckhand.worker", model: "antigravity-work/gemini-4-neon", contextLimit: 1_000_000, sessionFile: sessOmitted }] });
		writeRunStatus(asyncRoot, "run-wf-agy", { mode: "workflow", steps: [{ workflowKey: "task-1", agent: "worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 2_656_745 }, sessionFile: sessOver }, { workflowKey: "task-2", agent: "worker", model: "anthropic/claude-sonnet-4-5", contextLimit: 200_000, tokens: { window: 80_000 }, sessionFile: sessUnder }] });
		writeRunStatus(asyncRoot, "run-stepless", { mode: "single", sessionFile: sessOver, totalTokens: { window: 2_656_745, total: 2_700_000 } });
		writeRunStatus(asyncRoot, "run-claude", { mode: "single", steps: [{ agent: "worker", model: "anthropic/claude-sonnet-4-5", contextLimit: 200_000, tokens: { window: 90_000 }, sessionFile: normalSess }] });
		writeRunStatus(asyncRoot, "run-outside", { mode: "single", steps: [{ agent: "worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 2_500_000 }, sessionFile: outsideSess }] });
		writeRunStatus(asyncRoot, "run-symlink", { mode: "single", steps: [{ agent: "worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 2_500_000 }, sessionFile: escapeLink }] });
		// The same worker as a workflow's: the workflow names its run and nothing else of it.
		writeRunStatus(asyncRoot, "run-wf-over", { mode: "workflow", steps: [{ workflowKey: "task-1", agent: "worker", runId: "run-over" }] });
		// A run folder that is a link to another place is not a run.
		const elsewhere = path.join(tmp, "elsewhere");
		writeRunStatus(elsewhere, "real", { mode: "single", steps: [{ agent: "worker", model: "secret/model", tokens: { window: 1 } }] });
		fs.symlinkSync(path.join(elsewhere, "real"), path.join(asyncRoot, "run-linked"));
		writeRunStatus(asyncRoot, "run-wf-linked", { mode: "workflow", steps: [{ workflowKey: "task-1", agent: "worker", runId: "run-linked" }] });
		writeRunStatus(asyncRoot, "run-big", { mode: "single", steps: [{ agent: "worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 3_000_000 }, sessionFile: bigSess }] });

		const origOpen = fs.openSync;
		const opened: string[] = [];
		const openMock = t.mock.method(fs, "openSync", ((p: any, ...rest: any[]) => {
			opened.push(String(p));
			return origOpen(p, ...rest);
		}) as any);
		s.defer(() => openMock.mock.restore());

		let reads2 = 0;
		const agyCache = new SubagentStatusCache(asyncRoot, () => { reads2 += 1; }, sessionsDir);
		const st = agyCache.sync(["run-over", "run-under", "run-omitted", "run-wf-agy", "run-stepless", "run-claude", "run-outside", "run-symlink", "run-big"]);
		assert.equal(reads2, 9, "onRead counts only status.json");
		assert.equal(st.get("run-over")?.steps?.[0]?.tokens?.window, 114_797);
		assert.equal(st.get("run-over")?.totalTokens?.window, 114_797);
		assert.equal(st.get("run-under")?.steps?.[0]?.tokens?.window, 140_000);
		assert.equal(st.get("run-omitted")?.steps?.[0]?.tokens?.window, 140_000);
		assert.equal(st.get("run-wf-agy")?.steps?.[0]?.tokens?.window, 114_797);
		assert.equal(st.get("run-wf-agy")?.steps?.[1]?.tokens?.window, 80_000);
		assert.equal(st.get("run-stepless")?.totalTokens?.window, 114_797);
		assert.equal(st.get("run-claude")?.steps?.[0]?.tokens?.window, 90_000);
		assert.equal(st.get("run-outside")?.steps?.[0]?.tokens?.window, 2_500_000);
		assert.equal(st.get("run-symlink")?.steps?.[0]?.tokens?.window, 2_500_000);
		assert.equal(st.get("run-big")?.steps?.[0]?.tokens?.window, 123_456);
		assert.ok(!opened.some((p) => p.includes("claude.jsonl") || p.includes("secret.jsonl") || p.includes("escape.jsonl")));

		const bigOpens1 = opened.filter((p) => p.endsWith("big.jsonl")).length;
		agyCache.sync(["run-big"]);
		assert.equal(opened.filter((p) => p.endsWith("big.jsonl")).length, bigOpens1, "unchanged big.jsonl cached");
		fs.appendFileSync(bigSess, `${agyLine(245_000)}\n`);
		assert.equal(agyCache.sync(["run-big"]).get("run-big")?.steps?.[0]?.tokens?.window, 245_000);
		assert.equal(opened.filter((p) => p.endsWith("big.jsonl")).length, bigOpens1 + 1, "re-read on growth");
		assert.equal(reads2, 9, "status.json stayed cached");

		const wf = new SubagentStatusCache(asyncRoot, undefined, sessionsDir).sync(["run-over", "run-wf-over", "run-linked", "run-wf-linked"]);
		const [alone, inWorkflow] = ["run-over", "run-wf-over"].map((id) => wf.get(id)?.steps?.[0]);
		assert.equal(alone?.tokens?.window, 114_797);
		assert.equal(alone?.costUsd, 0.84);
		assert.deepEqual([inWorkflow?.tokens?.window, inWorkflow?.costUsd], [114_797, 0.84], "one worker, one context and cost, wherever it is shown");
		assert.equal(wf.get("run-linked"), undefined, "a linked run folder is not read");
		assert.equal(wf.get("run-wf-linked")?.steps?.[0]?.model, undefined, "nor for a workflow's step");

		const now = 1_700_000_100_000;
		const { rows } = subagentCardRows({
			runs: [
				singleRun({ id: "run-over", agent: "deckhand.worker", state: "running", startedAt: now - 30_000, model: "antigravity/gemini-4-neon" }),
				singleRun({ id: "run-under", agent: "deckhand.worker", state: "running", startedAt: now - 20_000, model: "antigravity/gemini-4-neon" }),
				singleRun({ id: "run-omitted", agent: "deckhand.worker", state: "running", startedAt: now - 10_000, model: "antigravity-work/gemini-4-neon" }),
			],
			todos: [],
			shells: [],
			statuses: st,
		}, now);
		assert.deepEqual(rows.find((r) => r.id === "run-over")?.chips?.find((c) => c.label.includes("/")), { label: "115k/1M", tone: "dim" });
		assert.deepEqual(rows.find((r) => r.id === "run-under")?.chips?.find((c) => c.label.includes("/")), { label: "140k/1M", tone: "dim" });
		assert.deepEqual(rows.find((r) => r.id === "run-omitted")?.chips?.find((c) => c.label.includes("/")), { label: "140k/1M", tone: "dim" });
	});

	// 2. resolveSubagentFile hardening (N2, N6 ELOOP/EACCES, zero existsSync, 3-step fallback) + Atlas custom dirs & stale windowPeak.
	withScopeSync((s) => {
		const tmp = s.tempDir("dh-sub-resolve-");
		const asyncRoot = path.join(tmp, "async-subagent-runs");
		const agentDir = path.join(tmp, "pi-agent");
		const sessionsDir = path.join(agentDir, "sessions");
		const atlasHomeDir = path.join(tmp, "deckhand-home");
		const atlasRunDir = path.join(atlasHomeDir, "parent-sess", "run-atlas", "run-0");
		const runDir = path.join(asyncRoot, "run-1");
		const otherRunDir = path.join(asyncRoot, "run-2");
		const externalDir = path.join(tmp, "external-dir");
		for (const d of [runDir, otherRunDir, externalDir, path.join(sessionsDir, "proj"), atlasRunDir]) fs.mkdirSync(d, { recursive: true });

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

		s.env({ PI_CODING_AGENT_DIR: agentDir });
		const existsSpy = t.mock.method(fs, "existsSync");
		s.defer(() => existsSpy.mock.restore());

		for (const badPath of ["/Volumes/slow-net/out.md", "/etc/passwd", outsideFile, siblingOut, escapeLink]) {
			const res = resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, outputFile: badPath }, asyncRoot);
			assert.equal(res.path, undefined, badPath);
			assert.match(res.error ?? "", /outside|allowed/i);
		}
		assert.match(resolveSubagentFile({ rowId: "run-symlink", runId: "run-symlink", isMultiStep: false, live: true, outputFile: path.join(symlinkRunDir, "outside.txt") }, asyncRoot).error ?? "", /outside|allowed/i);
		const loopRes = resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, outputFile: loopA }, asyncRoot);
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
		assert.match(permRes.error ?? "", /permission/i);
		assert.doesNotMatch(permRes.error ?? "", /outside/i);

		assert.match(resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, transcriptPath: outsideFile }, asyncRoot).error ?? "", /outside|allowed/i);
		assert.match(resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, sessionFile: outsideFile }, asyncRoot).error ?? "", /outside|allowed/i);
		assert.equal(resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, outputFile: validOut, transcriptPath: validTrans, sessionFile: validSess }, asyncRoot).path, fs.realpathSync(validOut));
		assert.equal(resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, outputFile: path.join(runDir, "missing.md"), transcriptPath: validTrans, sessionFile: validSess }, asyncRoot).path, fs.realpathSync(validTrans));
		assert.equal(resolveSubagentFile({ rowId: "run-1", runId: "run-1", isMultiStep: false, live: true, outputFile: path.join(runDir, "missing.md"), transcriptPath: path.join(sessionsDir, "proj", "missing.md"), sessionFile: validSess }, asyncRoot).path, fs.realpathSync(validSess));
		assert.equal(existsSpy.mock.callCount(), 0, "resolveSubagentFile never calls fs.existsSync");

		// Atlas custom session dirs + stale/impossible windowPeak cleanup.
		assert.deepEqual(subagentSessionDirs(undefined, path.join(atlasHomeDir, "parent-sess.jsonl"), sessionsDir), [path.resolve(sessionsDir), path.resolve(atlasHomeDir, "parent-sess")]);
		assert.deepEqual(subagentSessionDirs(atlasHomeDir, undefined, sessionsDir), [path.resolve(sessionsDir), path.resolve(atlasHomeDir)]);
		for (const [d, sf] of [["/", "/root-level.jsonl"], [os.homedir(), undefined], ["relative/dir", "relative.jsonl"]] as const) {
			assert.deepEqual(subagentSessionDirs(d, sf, sessionsDir), [path.resolve(sessionsDir)]);
		}

		const atlasSess = path.join(atlasRunDir, "session.jsonl");
		const atlasCompacted = path.join(atlasRunDir, "compacted.jsonl");
		const atlasImpPeak = path.join(atlasRunDir, "impossible-peak.jsonl");
		const atlasEscape = path.join(atlasRunDir, "escape.jsonl");
		fs.writeFileSync(atlasSess, `${agyLine(136_843)}\n`);
		fs.writeFileSync(atlasCompacted, `${agyLine(60_000)}\n`);
		fs.writeFileSync(atlasImpPeak, `${agyLine(256_840)}\n`);
		fs.symlinkSync(outsideFile, atlasEscape);

		writeRunStatus(asyncRoot, "run-atlas", { mode: "single", sessionFile: atlasSess, totalTokens: { window: 2_214_465, windowPeak: 2_214_465, total: 189_304 }, steps: [{ agent: "deckhand.worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 2_214_465, windowPeak: 2_214_465, total: 189_304 }, sessionFile: atlasSess }] });
		writeRunStatus(asyncRoot, "run-compacted", { mode: "single", sessionFile: atlasCompacted, totalTokens: { window: 60_000, windowPeak: 380_000, total: 90_000 }, steps: [{ agent: "deckhand.worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 60_000, windowPeak: 380_000, total: 90_000 }, sessionFile: atlasCompacted }] });
		writeRunStatus(asyncRoot, "run-imp-peak", { mode: "single", sessionFile: atlasImpPeak, totalTokens: { window: 256_840, windowPeak: 20_521_205, total: 395_425 }, steps: [{ agent: "deckhand.worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 256_840, windowPeak: 20_521_205, total: 395_425 }, sessionFile: atlasImpPeak }] });
		writeRunStatus(asyncRoot, "run-atlas-out", { mode: "single", steps: [{ agent: "deckhand.worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 2_214_465 }, sessionFile: outsideFile }] });
		writeRunStatus(asyncRoot, "run-atlas-esc", { mode: "single", steps: [{ agent: "deckhand.worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 2_214_465 }, sessionFile: atlasEscape }] });

		const dirs = subagentSessionDirs(undefined, path.join(atlasHomeDir, "parent-sess.jsonl"), sessionsDir);
		const aSt = new SubagentStatusCache(asyncRoot, undefined, dirs).sync(["run-atlas", "run-compacted", "run-imp-peak", "run-atlas-out", "run-atlas-esc"]);
		assert.equal(aSt.get("run-atlas")?.steps?.[0]?.tokens?.window, 136_843);
		assert.equal(aSt.get("run-atlas")?.steps?.[0]?.tokens?.windowPeak, 136_843);
		assert.equal(aSt.get("run-atlas")?.totalTokens?.windowPeak, 136_843);
		assert.equal(aSt.get("run-compacted")?.steps?.[0]?.tokens?.windowPeak, 380_000);
		assert.equal(aSt.get("run-imp-peak")?.steps?.[0]?.tokens?.windowPeak, 256_840);
		assert.equal(aSt.get("run-atlas-out")?.steps?.[0]?.tokens?.window, 2_214_465);
		assert.equal(aSt.get("run-atlas-esc")?.steps?.[0]?.tokens?.window, 2_214_465);

		assert.equal(resolveSubagentFile({ rowId: "run-atlas", runId: "run-atlas", isMultiStep: false, live: false, sessionFile: atlasSess }, asyncRoot, dirs).path, fs.realpathSync(atlasSess));
		assert.match(resolveSubagentFile({ rowId: "run-miss", runId: "run-miss", isMultiStep: false, live: false, sessionFile: path.join(atlasRunDir, "missing.jsonl") }, asyncRoot, dirs).error ?? "", /no longer on disk/i);
		assert.match(resolveSubagentFile({ rowId: "run-out", runId: "run-out", isMultiStep: false, live: false, sessionFile: outsideFile }, asyncRoot, dirs).error ?? "", /outside|allowed/i);
		assert.match(resolveSubagentFile({ rowId: "run-esc", runId: "run-esc", isMultiStep: false, live: false, sessionFile: atlasEscape }, asyncRoot, dirs).error ?? "", /outside|allowed/i);
	});
});

test("panels extension: S1/S2 attention races, whole-run stop, hardened open, readonly guard, and Atlas Neon override", async (t) => {
	const w = witnesses(["s2_race", "s1_workflow_child", "rpc_stop_refuse", "hardened_open", "readonly_guard", "atlas_neon"]);

	await withScope(async (s) => {
		const tmp = s.tempDir("dh-sub-ext-");
		const asyncRoot = path.join(tmp, "async-subagent-runs");
		const agentDir = path.join(tmp, "pi-agent");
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

		writeRunStatus(asyncRoot, "run-native", { mode: "single", outputFile: outNative, steps: [{ agent: "deckhand.worker", tokens: { window: 42_000 }, contextLimit: 200_000 }] });
		writeRunStatus(asyncRoot, "run-extcli", { mode: "single", outputFile: path.join(asyncRoot, "run-extcli", "missing.out"), steps: [{ agent: "codex", runner: { type: "external-cli", capabilities: { stop: true } }, transcriptPath: transExtCli }] });
		writeRunStatus(asyncRoot, "run-extjob", { mode: "single", steps: [{ agent: "remote", runner: { type: "external-job", provider: "cloud", capabilities: { stop: false } } }] });
		writeRunStatus(asyncRoot, "run-outside", { mode: "single", outputFile: "/etc/passwd", steps: [{ agent: "bad" }] });
		writeRunStatus(asyncRoot, "run-wf", { mode: "workflow", steps: [{ workflowKey: "task-1", runId: "child-run-t1", agent: "deckhand.worker", sessionFile: sessTask1 }, { workflowKey: "task-2", runId: "child-run-t2", agent: "deckhand.worker", sessionFile: sessTask2 }] });
		writeRunStatus(asyncRoot, "run-done", { mode: "single", outputFile: path.join(asyncRoot, "run-done", "out.md"), steps: [{ agent: "deckhand.worker" }] });

		let refuseStop = false;
		const now = Date.now();
		const currentRuns: Run[] = [
			singleRun({ id: "run-native", agent: "deckhand.worker", state: "running", startedAt: now - 20_000, model: "anthropic/claude-sonnet-4-5", thinking: "high" }),
			singleRun({ id: "run-extcli", agent: "codex", state: "running", startedAt: now - 15_000 }),
			singleRun({ id: "run-extjob", agent: "remote", state: "running", startedAt: now - 14_000 }),
			singleRun({ id: "run-outside", agent: "bad", state: "running", startedAt: now - 12_000 }),
			{ id: "run-wf", kind: "workflow", label: "deckhand.worker, deckhand.worker", state: "running", startedAt: now - 10_000, children: [{ id: "task-1", kind: "step", label: "task-1", agent: "deckhand.worker", state: "running", startedAt: now - 10_000 }, { id: "task-2", kind: "step", label: "task-2", agent: "deckhand.worker", state: "running", startedAt: now - 8_000 }] },
			singleRun({ id: "run-done", agent: "deckhand.worker", state: "complete", startedAt: now - 40_000, endedAt: now - 5_000 }),
		];
		const branch = [
			{ type: "message", message: { role: "assistant", content: [{ type: "toolCall", id: "tc1", name: "subagent", arguments: { agent: "deckhand.worker", task: "Recovered after reload" } }, { type: "toolCall", id: "tc2", name: "subagent", arguments: { tasks: [{ agent: "deckhand.worker", task: "Workflow task 1" }, { agent: "deckhand.worker", task: "Workflow task 2" }] } }] } },
			{ type: "message", message: { role: "toolResult", toolCallId: "tc1", toolName: "subagent", isError: false, details: { asyncId: "run-native", runId: "run-native" } } },
			{ type: "message", message: { role: "toolResult", toolCallId: "tc2", toolName: "subagent", isError: false, details: { asyncId: "run-wf", runId: "run-wf" } } },
		];

		const h = await mountPanels(s, t, {
			tempRoot: tmp,
			agentDir,
			branch,
			getRuns: () => currentRuns,
			onRpc: (req) => (refuseStop && req.method === "stop" ? { success: false, error: { message: "Workflow has no live controller." } } : undefined),
		});

		const initial = await h.waitRows((r) => r.some((x) => x.id === "run-native"), "initial subagent rows");
		checkSubagentRowsInvariants(initial);
		assert.equal(initial.find((r: any) => r.id === "run-native")?.subtitle, "Recovered after reload");
		assert.equal(initial.find((r: any) => r.id === "run-wf:task-2")?.subtitle, "Workflow task 2");
		assert.equal(initial.find((r: any) => r.id === "run-wf:task-2")?.copy_id, "run-wf");
		assert.deepEqual(initial.find((r: any) => r.id === "run-extcli")?.actions, [{ id: "stop-run", label: "Stop run", tone: "error", confirm: true }]);
		assert.equal(initial.find((r: any) => r.id === "run-extjob")?.actions, undefined);
		assert.deepEqual(initial.find((r: any) => r.id === "run-wf:task-2")?.actions, [{ id: "steer", label: "Steer…", tone: "accent", prompt: "Steer subagent…" }, { id: "stop-run", label: "Stop whole run", tone: "error", confirm: true }]);

		// S2 race: control event before snapshot shows needs_attention -> early snapshot -> attention -> clear.
		const pubBeforeS2 = h.published.length;
		h.f.events.emit("subagent:control-event", { event: { type: "needs_attention", reason: "supervisor_request", runId: "run-native", index: 0 } });
		await waitUntil(() => h.published.length > pubBeforeS2, { label: "S2 early snapshot" });
		assert.equal(h.subRows().find((r: any) => r.id === "run-native")?.badge, "Running");

		currentRuns[0] = singleRun({ id: "run-native", agent: "deckhand.worker", state: "running", startedAt: now - 20_000, model: "anthropic/claude-sonnet-4-5", thinking: "high", activity: { state: "needs_attention", currentTool: "contact_supervisor" } });
		h.f.events.emit("subagent:child-status", {});
		const waited = await h.waitRows((r) => r[1]?.id === "run-native" && r[1]?.badge === "Waiting on supervisor", "S2 waiting badge");
		assert.equal(waited[1]?.badge, "Waiting on supervisor");
		currentRuns[0] = singleRun({ id: "run-native", agent: "deckhand.worker", state: "running", startedAt: now - 20_000, activity: {} });
		h.f.events.emit("subagent:child-status", {});
		await h.waitRows((r) => r.find((x) => x.id === "run-native")?.badge === "Running", "S2 cleared");
		w.hit("s2_race");

		// S1: workflow child-keyed control event -> survives second status read -> clears on reply.
		currentRuns[4] = { ...currentRuns[4], children: [{ id: "task-1", kind: "step", label: "task-1", agent: "deckhand.worker", state: "running", startedAt: now - 10_000 }, { id: "task-2", kind: "step", label: "task-2", agent: "deckhand.worker", state: "running", startedAt: now - 8_000, activity: { state: "needs_attention", currentTool: "contact_supervisor" } }] };
		h.f.events.emit("subagent:control-event", { event: { type: "needs_attention", reason: "supervisor_request", runId: "child-run-t2", index: 0, workflowKey: "task-2" } });
		const wfWait = await h.waitRows((r) => r.find((x) => x.id === "run-wf:task-2")?.badge === "Waiting on supervisor", "S1 workflow wait");
		assert.equal(wfWait.find((x: any) => x.id === "run-wf:task-2")?.tone, "warning");
		assert.equal(wfWait.find((x: any) => x.id === "run-wf:task-1")?.badge, "Running");
		const pubBeforeRepoll = h.published.length;
		h.f.events.emit("subagent:child-status", {});
		await waitUntil(() => h.published.length > pubBeforeRepoll, { label: "S1 second poll" });
		assert.equal(h.subRows().find((r: any) => r.id === "run-wf:task-2")?.badge, "Waiting on supervisor");
		currentRuns[4] = { ...currentRuns[4], children: [{ id: "task-1", kind: "step", label: "task-1", agent: "deckhand.worker", state: "running", startedAt: now - 10_000 }, { id: "task-2", kind: "step", label: "task-2", agent: "deckhand.worker", state: "running", startedAt: now - 8_000, activity: {} }] };
		h.f.events.emit("subagent:child-status", {});
		await h.waitRows((r) => r.find((x) => x.id === "run-wf:task-2")?.badge === "Running", "S1 cleared");
		w.hit("s1_workflow_child");

		// Whole-run stop, legacy stop refusal, RPC refusal toast.
		assert.deepEqual(await h.act({ row: "run-wf:task-2", action: "stop-run" }), { ok: true });
		assert.equal(h.rpcCalls.at(-1)?.method, "stop");
		assert.deepEqual(h.rpcCalls.at(-1)?.params, { id: "run-wf" });
		assert.equal((await h.act({ row: "run-wf:task-2", action: "stop" })).ok, false);
		refuseStop = true;
		assert.deepEqual(await h.act({ row: "run-wf:task-2", action: "stop-run" }), { ok: false, error: "Workflow has no live controller." });
		refuseStop = false;
		w.hit("rpc_stop_refuse");

		// Hardened open + interrupt + mismatched/finished/unknown refusals.
		assert.deepEqual(await h.act({ row: "run-native", action: "default" }), { ok: true, data: { focus_tab_id: 77 } });
		assert.equal(h.commands.at(-1)?.path, fs.realpathSync(outNative));
		assert.deepEqual(await h.act({ row: "run-extcli", action: "default" }), { ok: true, data: { focus_tab_id: 77 } });
		assert.equal(h.commands.at(-1)?.path, fs.realpathSync(transExtCli));
		assert.deepEqual(await h.act({ row: "run-wf:task-2", action: "default" }), { ok: true, data: { focus_tab_id: 77 } });
		assert.equal(h.commands.at(-1)?.path, fs.realpathSync(sessTask2));
		const callsBeforeOut = h.commands.length;
		const rOut = await h.act({ row: "run-outside", action: "default" });
		assert.equal(rOut.ok, false);
		assert.match(rOut.error, /outside|allowed/i);
		assert.equal(h.commands.length, callsBeforeOut);
		assert.deepEqual(await h.act({ row: "run-native", action: "interrupt" }), { ok: true });
		assert.equal(h.rpcCalls.at(-1)?.method, "interrupt");
		assert.deepEqual(h.rpcCalls.at(-1)?.params, { id: "run-native" });
		assert.equal((await h.act({ row: "run-native", action: "stop-run" })).ok, false);
		assert.equal((await h.act({ row: "run-extcli", action: "interrupt" })).ok, false);
		assert.equal((await h.act({ row: "run-extjob", action: "stop-run" })).ok, false);
		assert.match((await h.act({ row: "run-done", action: "interrupt" })).error, /already finished/i);
		assert.equal((await h.act({ row: "does-not-exist", action: "default" })).ok, false);
		w.hit("hardened_open");

		// Read-only session guard strips actions/clickable and leaves PANEL_ACTION_EVENT unhandled.
		const ro = await mountPanels(s, t, { tempRoot: tmp, agentDir, readonly: "1", getRuns: () => currentRuns });
		const roRows = await ro.waitRows((r) => r.length > 0, "readonly rows");
		assert.ok(roRows.every((r: any) => !r.actions && !r.clickable));
		const roReq = { panel: "subagents", row: "run-native", action: "default", handled: false, reply: () => {} };
		ro.f.events.emit(PANEL_ACTION_EVENT, roReq);
		assert.equal(roReq.handled, false);
		w.hit("readonly_guard");
	});

	// Atlas session dir Neon override & card open.
	await withScope(async (s) => {
		const tmp = s.tempDir("dh-sub-atlas-");
		const tempRoot = path.join(tmp, "temp-root");
		const asyncRoot = path.join(tempRoot, "async-subagent-runs");
		const agentDir = path.join(tmp, "agent");
		const atlasHomeDir = path.join(tmp, "deckhand-home");
		const atlasRunDir = path.join(atlasHomeDir, "atlas-parent", "run-atlas-neon", "run-0");
		fs.mkdirSync(path.join(agentDir, "sessions"), { recursive: true });
		fs.mkdirSync(atlasRunDir, { recursive: true });
		const atlasSess = path.join(atlasRunDir, "session.jsonl");
		fs.writeFileSync(atlasSess, `${agyLine(136_843)}\n`);
		writeRunStatus(asyncRoot, "run-atlas-neon", {
			mode: "single", sessionFile: atlasSess, totalTokens: { window: 2_214_465, windowPeak: 2_214_465, total: 189_304 },
			steps: [{ agent: "deckhand.worker", model: "antigravity/gemini-4-neon", contextLimit: 1_000_000, tokens: { window: 2_214_465, windowPeak: 2_214_465, total: 189_304 }, sessionFile: atlasSess }],
		});
		const now = Date.now();
		const runs: Run[] = [singleRun({ id: "run-atlas-neon", agent: "deckhand.worker", state: "complete", startedAt: now - 30_000, endedAt: now - 5_000, model: "antigravity/gemini-4-neon" })];
		const h = await mountPanels(s, t, {
			tempRoot, agentDir, sessionId: "atlas-parent", sessionFile: path.join(atlasHomeDir, "atlas-parent.jsonl"), getRuns: () => runs, createdTabId: 91,
		});
		const rows = await h.waitRows((r) => r.some((x) => x.id === "run-atlas-neon"), "atlas card");
		assert.deepEqual(rows.find((r: any) => r.id === "run-atlas-neon")?.chips?.find((c: any) => c.label.includes("/")), { label: "137k/1M", tone: "dim" });
		assert.deepEqual(await h.act({ row: "run-atlas-neon", action: "default" }), { ok: true, data: { focus_tab_id: 91 } });
		assert.equal(h.commands.at(-1)?.path, fs.realpathSync(atlasSess));
		w.hit("atlas_neon");
	});

	w.assertAllHit("panels S1/S2/Atlas");
});

test("panels extension v2: live/finished peek + stale sweep, Steer, Reply channel, Resume, Re-run, Open Diff, collapsible groups, and peek cleanup", async (t) => {
	await withScope(async (s) => {
		const tmp = s.tempDir("dh-sub-v2-");
		const tempRoot = path.join(tmp, "temp-root");
		const asyncRoot = path.join(tempRoot, "async-subagent-runs");
		const agentDir = path.join(tmp, "agent");
		const parentCwd = path.join(tmp, "repo-main");
		const wtCwd = path.join(tmp, "repo-wt-1");
		const reqDir = path.join(tempRoot, "supervisor-channels", "chan-1", "requests");
		const repDir = path.join(tempRoot, "supervisor-channels", "chan-1", "replies");
		for (const d of [path.join(agentDir, "sessions"), parentCwd, wtCwd, reqDir, repDir]) fs.mkdirSync(d, { recursive: true });

		fs.writeFileSync(path.join(reqDir, "req-42.json"), JSON.stringify({ type: "subagent.supervisor.request", expectsReply: true, id: "req-42", runId: "run-wait", createdAt: Date.now(), message: "Should I proceed?" }));
		writeRunStatus(asyncRoot, "run-live", { mode: "single", cwd: wtCwd, totalCost: { costUsd: 0.142 }, totalTokens: { window: 160_000, total: 160_000 }, steps: [{ agent: "deckhand.worker", cwd: wtCwd, contextLimit: 200_000, tokens: { window: 160_000 }, costUsd: 0.142 }] });
		writeRunStatus(asyncRoot, "run-wait", { mode: "single", steps: [{ agent: "deckhand.worker", contextLimit: 200_000, tokens: { window: 180_000 } }] });
		writeRunStatus(asyncRoot, "run-done", { mode: "single", steps: [{ agent: "deckhand.worker" }] });

		const now = Date.now();
		const currentRuns: Run[] = [
			singleRun({ id: "run-live", agent: "deckhand.worker", state: "running", startedAt: now - 12_000, activity: { currentTool: "bash" } }),
			singleRun({ id: "run-wait", agent: "deckhand.worker", state: "running", startedAt: now - 25_000, activity: { state: "needs_attention", currentTool: "contact_supervisor" } }),
			singleRun({ id: "run-done", agent: "deckhand.worker", state: "complete", startedAt: now - 60_000, endedAt: now - 10_000 }),
			{ id: "wf-grp", kind: "workflow", label: "a, b", state: "running", startedAt: now - 30_000, children: [{ id: "task-1", kind: "step", label: "task-1", agent: "a", state: "running", startedAt: now - 30_000 }, { id: "task-2", kind: "step", label: "task-2", agent: "b", state: "queued" }] },
		];
		const branch = [
			{ type: "message", message: { role: "assistant", content: [{ type: "toolCall", id: "tc-done", name: "subagent", arguments: { agent: "deckhand.worker", task: "Original task", cwd: wtCwd, model: "gpt-5", thinking: "high", output: "out.md", skills: ["tdd", "review"] } }] } },
			{ type: "message", message: { role: "toolResult", toolCallId: "tc-done", toolName: "subagent", isError: false, details: { asyncId: "run-done" } } },
		];

		const h = await mountPanels(s, t, {
			tempRoot, agentDir, cwd: parentCwd, sessionId: "s-v2", branch, getRuns: () => currentRuns,
			onRpc: (req) => (req.method === "status" && req.params?.view === "transcript" ? { success: true, data: { text: "Assistant: working on live peek output" } } : undefined),
		});

		await h.waitRows((r) => r.some((x) => x.id === "run-live"), "v2 initial rows");
		h.f.events.emit("subagent:control-event", { event: { type: "needs_attention", reason: "supervisor_request", runId: "run-wait", index: 0 } });
		h.f.events.emit("subagent:child-status", {});
		const rows = await h.waitRows((r) => r.find((x) => x.id === "run-wait")?.actions?.some((a: any) => a.id === "reply"), "v2 supervisor reply action");
		checkSubagentRowsInvariants(rows);

		const liveCard = rows.find((r: any) => r.id === "run-live");
		assert.equal(liveCard?.cost_text, "$0.14");
		assert.equal(liveCard?.progress, 0.8);
		assert.equal(liveCard?.progress_tone, "warning");
		assert.equal(liveCard?.worktree_cwd, wtCwd);
		assert.ok(liveCard?.actions?.some((a: any) => a.id === "open-diff"));
		const waitCard = rows.find((r: any) => r.id === "run-wait");
		assert.equal(waitCard?.progress, 0.9);
		assert.equal(waitCard?.progress_tone, "error");
		const doneCard = rows.find((r: any) => r.id === "run-done");
		assert.ok(doneCard?.actions?.some((a: any) => a.id === "resume" && a.prompt));
		assert.ok(doneCard?.actions?.some((a: any) => a.id === "rerun" && a.confirm === true));

		// 1. Live & finished peek + stale (>24h) peek sweep.
		assert.deepEqual(await h.act({ row: "run-live", action: "default" }), { ok: true, data: { focus_tab_id: 77 } });
		const livePeekPath = h.commands.at(-1)?.path;
		assert.equal(h.commands.at(-1)?.type, "show_file");
		assert.match(fs.readFileSync(livePeekPath, "utf8"), /working on live peek output/);
		const stalePeekPath = path.join(path.dirname(livePeekPath), "peek-stale0000000000.md");
		fs.writeFileSync(stalePeekPath, "# stale\n", { mode: 0o600 });
		const oldTime = new Date(Date.now() - 48 * 3600 * 1000);
		fs.utimesSync(stalePeekPath, oldTime, oldTime);
		assert.deepEqual(await h.act({ row: "run-done", action: "default" }), { ok: true, data: { focus_tab_id: 77 } });
		const donePeekPath = h.commands.at(-1)?.path;
		assert.equal(fs.existsSync(donePeekPath), true);
		assert.equal(fs.existsSync(stalePeekPath), false, "stale >24h peek swept");

		// 2-6. Steer, Reply channel file, Resume, Re-run (thinking/output/skills), Open Diff.
		assert.equal((await h.act({ row: "run-live", action: "steer", text: "Check edge cases" })).ok, true);
		assert.deepEqual({ method: h.rpcCalls.at(-1)?.method, params: h.rpcCalls.at(-1)?.params }, { method: "steer", params: { id: "run-live", message: "Check edge cases" } });

		assert.equal((await h.act({ row: "run-wait", action: "reply", text: "Yes, go ahead" })).ok, true);
		assert.equal(JSON.parse(fs.readFileSync(path.join(repDir, "req-42.json"), "utf8")).message, "Yes, go ahead");

		assert.equal((await h.act({ row: "run-done", action: "resume", text: "Add one more test" })).ok, true);
		assert.deepEqual({ method: h.rpcCalls.at(-1)?.method, params: h.rpcCalls.at(-1)?.params }, { method: "resume", params: { id: "run-done", message: "Add one more test" } });

		assert.equal((await h.act({ row: "run-done", action: "rerun" })).ok, true);
		assert.deepEqual({ method: h.rpcCalls.at(-1)?.method, params: h.rpcCalls.at(-1)?.params }, {
			method: "spawn",
			params: { agent: "deckhand.worker", task: "Original task", async: true, cwd: wtCwd, model: "gpt-5", thinking: "high", output: "out.md", skills: ["tdd", "review"] },
		});

		assert.equal((await h.act({ row: "run-live", action: "open-diff" })).ok, true);
		assert.deepEqual(h.commands.at(-1), { type: "changes_open", path: wtCwd });

		// 7. Collapsible workflow group toggle.
		assert.ok(h.subRows().some((r: any) => r.id === "wf-grp:task-1"));
		assert.equal((await h.act({ row: "group:wf-grp", action: "toggle-group" })).ok, true);
		await h.waitRows((r) => !r.some((x) => x.id === "wf-grp:task-1") && r.find((x) => x.id === "group:wf-grp")?.collapsed === true, "group collapsed");
		await h.act({ row: "group:wf-grp", action: "default" });
		await h.waitRows((r) => r.some((x) => x.id === "wf-grp:task-1"), "group re-expanded");

		// 8. Pruned run unlinks peek file; session_shutdown unlinks finished peek file.
		currentRuns.splice(0, 1);
		h.f.events.emit("subagent:child-status", {});
		await waitUntil(() => !fs.existsSync(livePeekPath), { label: "pruned live peek unlinked" });
		assert.equal(fs.existsSync(donePeekPath), true);
		await h.f.fire("session_shutdown");
		assert.equal(fs.existsSync(donePeekPath), false);
	});
});

test("card details: the whole task, output's last lines, skills, token split and context ride on the row; bounded; absent when unknown", () => {
	withScopeSync((s) => {
		const now = 2_000_000_000_000;
		const tmp = s.tempDir("dh-sub-details-");
		const asyncRoot = path.join(tmp, "async-subagent-runs");
		const secret = "sk-ant-api03-1234567890abcdefghijklmnopQRSTUVWXYZ1234567890";
		// a long task of several paragraphs: the card's subtitle is its first two lines, the row carries it whole
		const paragraphs = Array.from({ length: 6 }, (_, i) => `Paragraph ${i + 1}: ${"word ".repeat(30).trim()}.`);
		const longTask = `Review the sidebar\nand the dialog\n\n${paragraphs.join("\n\n")}\nuse ${secret}`;
		const parsed = subagentCardTasks({ agent: "deckhand.reviewer", task: longTask }, { asyncId: "run-d" })!;
		// its output file: 60 lines, a private key block inside, a secret on the last line
		const outLines = Array.from({ length: 60 }, (_, i) => `out ${i + 1}`);
		outLines.splice(50, 0, "-----BEGIN OPENSSH PRIVATE KEY-----", "b3BlbnNzaC1rZXktdjEAAAAA", "-----END OPENSSH PRIVATE KEY-----");
		outLines.push(`token ${secret}`);
		fs.mkdirSync(path.join(asyncRoot, "run-d"), { recursive: true });
		const outFile = path.join(asyncRoot, "run-d", "output-0.log");
		fs.writeFileSync(outFile, `${outLines.join("\n")}\n`);
		writeRunStatus(asyncRoot, "run-d", { mode: "single", outputFile: outFile, steps: [{ agent: "deckhand.reviewer", outputFile: outFile, contextLimit: 200_000, skills: ["deckhand", "tdd"], tokens: { window: 84_000, input: 120_000, output: 9_000, cacheRead: 300_000, cacheWrite: 5_000, total: 434_000 } }] });
		// a run whose output file lies outside its folder: never read
		const outside = path.join(tmp, "outside.log");
		fs.writeFileSync(outside, "outside text\n");
		writeRunStatus(asyncRoot, "run-x", { mode: "single", outputFile: outside, steps: [{ agent: "w", outputFile: outside }] });
		const cache = new SubagentStatusCache(asyncRoot, undefined, path.join(tmp, "sessions"));
		const statuses = cache.sync(["run-d", "run-x", "run-none"]);
		assert.equal(statuses.get("run-x")?.outputTail, undefined, "outside its run folder: not read");
		const runs = [
			singleRun({ id: "run-d", agent: "deckhand.reviewer", state: "running", startedAt: now - 5_000, model: "anthropic/claude-sonnet-4-5", thinking: "high" }),
			singleRun({ id: "run-none", agent: "deckhand.worker", state: "running", startedAt: now - 5_000 }),
		];
		const { rows } = subagentCardRows({ runs, todos: [], shells: [], stepTasks: new Map([parsed]), statuses }, now);
		const card = rows.find((r) => r.id === "run-d")!;
		assert.equal(card.subtitle, "Review the sidebar and the dialog", "the subtitle stays its first two lines");
		assert.ok(card.task!.includes("Paragraph 6") && card.task!.includes("\n\nParagraph 2"), "the whole task, its paragraphs kept");
		assert.ok(!card.task!.includes(secret), "secrets redacted in the task");
		const out = card.output!.split("\n");
		assert.equal(out.length, 15, "at most 15 lines of output");
		assert.equal(out[0], "out 48"); // 62 lines once the key block is one line: the last 15
		assert.ok(card.output!.includes("[private key block redacted]") && !card.output!.includes("b3BlbnNzaC1rZXktdjEAAAAA"), "a key block dropped");
		assert.ok(!card.output!.includes(secret), "secrets redacted in the output");
		assert.deepEqual(card.skills, ["deckhand", "tdd"]);
		assert.deepEqual([card.tokens_in, card.tokens_out, card.tokens_cache, card.context_tokens, card.context_limit, card.thinking], [120_000, 9_000, 305_000, 84_000, 200_000, "high"]);
		// a card with nothing known carries none of them (older producers' rows look the same)
		const bare = rows.find((r) => r.id === "run-none")!;
		for (const k of ["task", "output", "skills", "tokens_in", "tokens_out", "tokens_cache", "context_tokens", "context_limit", "thinking"] as const) assert.equal(bare[k], undefined, k);
		// the wire caps: a task past 4 KiB is cut, an output past 15 lines keeps its last ones
		const capped = capPanelRows([{ text: "x", id: "a", task: "word ".repeat(2000), output: Array.from({ length: 100 }, (_, i) => `l${i}`).join("\n"), skills: Array.from({ length: 12 }, (_, i) => `s${i}`), exit_code: 2 }]);
		assert.equal(Buffer.byteLength(capped[0].task!, "utf8") <= 4096, true);
		assert.equal(capped[0].output!.split("\n").length, 15);
		assert.equal(capped[0].output!.split("\n").at(-1), "l99");
		assert.equal(capped[0].skills!.length, 8);
		assert.equal(capped[0].exit_code, 2);
		// the output file read again only when it changed
		let reads = 0;
		const orig = fs.readSync;
		(fs as any).readSync = (...a: any[]) => ((reads += 1), (orig as any)(...a));
		try {
			cache.sync(["run-d"]);
			assert.equal(reads, 0, "unchanged output: not read again");
			fs.appendFileSync(outFile, "more\n");
			assert.equal(cache.sync(["run-d"]).get("run-d")?.outputTail?.split("\n").at(-1), "more");
			assert.equal(reads, 1);
		} finally {
			(fs as any).readSync = orig;
		}
	});
});

test("a workflow's steps take their model and context from their own runs, and a run of its own has its label in its name", () => {
	withScopeSync((s) => {
		const now = 2_000_000_000_000;
		const tmp = s.tempDir("dh-sub-children-");
		const asyncRoot = path.join(tmp, "async-subagent-runs");
		const step = (workflowKey: string, runId: string, more = {}) => ({ agent: "worker", label: workflowKey, workflowKey, runId, status: "running", ...more });
		// as pi-subagents writes them: the workflow's file names each step's run, and only that run's file has the numbers
		writeRunStatus(asyncRoot, "wf", { mode: "workflow", steps: [step("one", "run-1"), step("two", "run-2", { tokens: { input: 9_000, output: 1_000, total: 10_000 } }), step("gone", "run-3"), step("out", "../wf"), step("chain", "run-4")] });
		const child = (window: number) => ({ mode: "single", totalTokens: { window }, steps: [{ agent: "worker", label: "Fix the list", model: "claude-opus-5-6", thinking: "high", contextLimit: 1_000_000, tokens: { window, input: 14, output: 900, total: 914 } }] });
		const file = writeRunStatus(asyncRoot, "run-1", child(144_000));
		writeRunStatus(asyncRoot, "run-2", child(300_000));
		writeRunStatus(asyncRoot, "run-4", { mode: "chain", totalTokens: { window: 5 }, steps: [{ agent: "a" }, { agent: "b" }] });
		let reads = 0;
		const cache = new SubagentStatusCache(asyncRoot, () => { reads += 1; }, path.join(tmp, "sessions"));
		const kid = (id: string): Run => ({ id, kind: "step", label: id, agent: "worker", state: "running", startedAt: now - 5_000 });
		const runs: Run[] = [{ id: "wf", kind: "workflow", state: "running", startedAt: now - 5_000, children: ["one", "two", "gone", "out", "chain"].map(kid) }, singleRun({ id: "run-1", agent: "worker", state: "running", startedAt: now - 5_000 })];
		const contexts = () => {
			const { rows } = subagentCardRows({ runs, todos: [], shells: [], statuses: cache.sync(["wf", "run-1"]) }, now);
			checkSubagentRowsInvariants(rows);
			return Object.fromEntries(rows.filter((r) => r.id && !r.id.startsWith("group:")).map((r) => [r.title, [r.context_tokens, r.context_limit, r.thinking]]));
		};
		const unknown = [undefined, undefined, undefined];
		assert.deepEqual(contexts(), {
			"worker · one": [144_000, 1_000_000, "high"],
			"worker · two": [300_000, 1_000_000, "high"], // what it holds now, not all it ever used
			"worker · gone": unknown,
			"worker · out": unknown,
			"worker · chain": unknown, // several agents: no one context
			"worker · Fix the list": [144_000, 1_000_000, "high"],
		});
		const before = reads;
		contexts();
		assert.equal(reads, before, "unchanged runs are not read again");
		fs.writeFileSync(file, JSON.stringify(child(194_000)));
		assert.equal(contexts()["worker · one"][0], 194_000, "a step's context follows its run");
		assert.equal(reads, before + 1);
	});
});

test("capPanelRows: a panel over its budget drops cards' details (outputs, then tasks, last first) before any card", () => {
	// 4 workflows x 8 steps, each step a whole 4 KiB task and an output (both with quotes, which
	// double on the wire): past the wire budget once bounded
	const task = '"a" '.repeat(1024).trim(); // half quotes: a code-heavy task
	const output = Array.from({ length: 40 }, (_, i) => `{"level":"info","step":"${String(i).padStart(2, "0")}","msg":"ok","a":"b","c":"d","e":"f","g":"h","i":"j","k":"l"}`).join("\n");
	const rows: Line[] = [];
	for (let g = 0; g < 4; g++) {
		rows.push({ text: `● workflow ${g}`, id: `group:run-${g}`, badge: "Running", group_id: `run-${g}`, actions: [{ id: "stop-run", label: "Stop whole run", tone: "error", confirm: true }] });
		for (let s = 0; s < 8; s++) rows.push({ text: `  ● step ${s}`, id: `run-${g}:step-${s}`, badge: "Running", indent: 1, task, output, actions: [{ id: "interrupt", label: "Interrupt", tone: "warning", confirm: true }] });
	}
	const whole = Buffer.byteLength(JSON.stringify(capPanelRows(rows, Number.MAX_SAFE_INTEGER)), "utf8"); // each row bounded, none dropped
	assert.ok(whole > PANEL_WIRE_MAX_BYTES, `the panel is over its budget (${whole} bytes)`);
	const capped = capPanelRows(rows);
	assert.equal(capped.length, rows.length, "every card kept");
	assert.ok(Buffer.byteLength(JSON.stringify(capped), "utf8") <= PANEL_WIRE_MAX_BYTES, "within the budget");
	for (const [i, r] of capped.entries()) {
		assert.equal(r.badge, rows[i]!.badge, `${r.id}: its status`);
		assert.deepEqual(r.actions?.map((a) => a.id), rows[i]!.actions?.map((a) => a.id), `${r.id}: its controls`);
	}
	const steps = capped.filter((r) => r.indent === 1);
	assert.ok(steps[0]!.output && steps[0]!.task, "the first cards keep their details");
	assert.ok(!steps.at(-1)!.output, "the last cards' outputs go first");
	const lastWithOutput = steps.findLastIndex((r) => r.output);
	assert.ok(steps.slice(lastWithOutput + 1).every((r) => !r.output) && steps.slice(0, lastWithOutput + 1).every((r) => r.output), "outputs go from the last card up");
});
