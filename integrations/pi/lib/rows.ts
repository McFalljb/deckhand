// Pure helpers for the sidebar (unit-tested in test/unit.test.ts): plain-text rows, no styling.

import { ANSI, block, clip, duration } from "./text.ts";
import { type AttentionEntry, type StatusInfo, type SubagentCardTarget, type SubagentLaunchMeta, subagentCardRows } from "./subagent-cards.ts";

export type Tone = "accent" | "muted" | "dim" | "warning" | "success" | "error";
export interface PanelChip {
	label: string;
	tone?: Tone;
}
export interface PanelRowAction {
	id: string;
	label: string;
	tone?: Tone;
	confirm?: boolean;
	prompt?: string;
}
export interface Line {
	text: string;
	tone?: Tone;
	head?: boolean; // a section title
	id?: string;
	copy_id?: string; // optional id copied by "Copy id" (defaults to id when empty)
	title?: string; // optional card header (falls back to text in older windows/web)
	subtitle?: string;
	badge?: string;
	chips?: PanelChip[];
	started_ms?: number;
	ended_ms?: number;
	clickable?: boolean;
	actions?: PanelRowAction[];
	progress?: number; // 0..1 context occupancy ratio
	progress_tone?: Tone;
	cost_text?: string;
	indent?: number; // 0..2 hierarchy indentation
	collapsed?: boolean;
	group_id?: string;
	worktree_cwd?: string;
	// Details for the row's dialog (docs/PROTOCOL.md §5); older windows ignore them.
	task?: string; // the whole task or command, several lines (≤ PANEL_TASK_MAX)
	output?: string; // the last lines of its output or result (≤ PANEL_OUTPUT_LINES, PANEL_OUTPUT_MAX)
	cwd?: string;
	exit_code?: number;
	skills?: string[];
	tokens_in?: number;
	tokens_out?: number;
	tokens_cache?: number;
	context_tokens?: number;
	context_limit?: number;
	thinking?: string;
}

/** A run from pi-subagents' status reply (`data.asyncSnapshot.runs`); a parallel or chain run has its steps as children. */
export interface Run {
	id?: string; // a run: its async id; a step: "step:<index>", or its workflow key (then also its label)
	kind?: string; // "subagent", "workflow", "step", "host-step", ...
	label?: string;
	agent?: string; // steps
	model?: string;
	thinking?: string;
	children?: Run[];
	state?: string;
	startedAt?: number;
	updatedAt?: number;
	endedAt?: number;
	activity?: { state?: string; currentTool?: string; lastActivityAt?: number; turnCount?: number; toolCount?: number };
}
/** An rpiv-todo task. */
export interface Todo {
	id?: number;
	subject: string;
	status: string;
	activeForm?: string;
	blockedBy?: number[];
}
/** A row from the kit shell extension's panelRows(); id "" is its "+N more" row. */
export interface ShellRow {
	id: string;
	status: string;
	label: string;
	warn?: boolean;
	command?: string; // its whole command, cwd, start, exit code and output's last lines (the dialog's)
	cwd?: string;
	started?: number;
	code?: number;
	output?: string;
}
export interface Data {
	runs: Run[];
	todos: Todo[];
	shells: ShellRow[];
	ourShells?: boolean; // true only when shells came from Deckhand's bundled shell extension (OUR_SHELL_ROWS)
	hiddenTodos?: ReadonlySet<number>; // completed todo ids no longer listed (TodoView.hidden)
	tasks?: ReadonlyMap<string, string[]>; // run id -> task line per step, from the parent's own subagent calls (plain fallback)
	stepTasks?: ReadonlyMap<string, ReadonlyMap<string, string>>; // run id -> stepKey -> task text for subagent cards (its first 2 lines: the subtitle)
	finishedAt?: ReadonlyMap<string, number>; // run id -> when the sidebar first saw it finished (trackFinished)
	statuses?: ReadonlyMap<string, StatusInfo>; // run id -> cached status.json view (SubagentStatusCache)
	attention?: ReadonlyMap<string, AttentionEntry>; // runId (or childRunId:key) -> live control-event attention
	subagentCards?: boolean; // false disables structured subagent cards (e.g. read-only sessions)
	parentCwd?: string; // parent session cwd (used to detect distinct subagent worktrees)
	collapsedGroups?: ReadonlySet<string>; // group_ids currently collapsed in the right sidebar
	launchMeta?: ReadonlyMap<string, SubagentLaunchMeta>; // run id -> original spawn args for Re-run
}

// Per-row and per-panel wire caps matching src/core/state.odin, plus a total JSON budget well
// under core's 1 MiB socket_line_max so a large panel can never close the bridge connection.
export const PANEL_ROWS_MAX = 200;
export const PANEL_TEXT_MAX = 240;
export const PANEL_ROW_ID_MAX = 64;
export const PANEL_COPY_ID_MAX = 160;
export const PANEL_TITLE_MAX = 128;
export const PANEL_SUBTITLE_MAX = 240;
export const PANEL_BADGE_MAX = 32;
export const PANEL_CHIPS_MAX = 6;
export const PANEL_CHIP_MAX = 48;
export const PANEL_ACTIONS_MAX = 6;
export const PANEL_ACTION_ID_MAX = 32;
export const PANEL_ACTION_LABEL_MAX = 48;
export const PANEL_ACTION_PROMPT_MAX = 80;
export const PANEL_COST_MAX = 24;
export const PANEL_GROUP_ID_MAX = 64;
export const PANEL_WORKTREE_CWD_MAX = 512;
export const PANEL_INDENT_MAX = 2;
export const PANEL_TASK_MAX = 4096;
export const PANEL_TASK_LINES = 120;
export const PANEL_OUTPUT_MAX = 2048; // the dialog's Open output has the rest
export const PANEL_OUTPUT_LINES = 15;
export const PANEL_SKILLS_MAX = 8;
export const PANEL_WIRE_MAX_BYTES = 256 * 1024;
export const PANEL_ROWS_CAPPED = Symbol.for("deckhand:panel-rows-capped");

export function cutUtf8Bytes(s: string, maxBytes: number): string {
	if (Buffer.byteLength(s, "utf8") <= maxBytes) return s;
	let out = "";
	let used = 0;
	for (const ch of s) {
		const b = Buffer.byteLength(ch, "utf8");
		if (used + b > maxBytes) break;
		out += ch;
		used += b;
	}
	return out;
}

function capLine(r: Line): Line {
	const out: Line = { text: cutUtf8Bytes(String(r.text ?? ""), PANEL_TEXT_MAX) };
	if (r.tone) out.tone = r.tone;
	if (r.head) out.head = true;
	// Never truncate ids: an over-long row id degrades the row to plain text so two ids sharing a prefix never merge.
	if (typeof r.id === "string" && r.id) {
		if (Buffer.byteLength(r.id, "utf8") > PANEL_ROW_ID_MAX) return out;
		out.id = r.id;
	}
	if (typeof r.copy_id === "string" && r.copy_id) out.copy_id = cutUtf8Bytes(r.copy_id, PANEL_COPY_ID_MAX);
	if (typeof r.title === "string" && r.title) out.title = cutUtf8Bytes(r.title, PANEL_TITLE_MAX);
	if (typeof r.subtitle === "string" && r.subtitle) out.subtitle = cutUtf8Bytes(r.subtitle, PANEL_SUBTITLE_MAX);
	if (typeof r.badge === "string" && r.badge) out.badge = cutUtf8Bytes(r.badge, PANEL_BADGE_MAX);
	if (Array.isArray(r.chips) && r.chips.length) {
		out.chips = r.chips.slice(0, PANEL_CHIPS_MAX).map((c) => ({
			label: cutUtf8Bytes(String(c?.label ?? ""), PANEL_CHIP_MAX),
			...(c?.tone ? { tone: c.tone } : {}),
		}));
	}
	if (typeof r.started_ms === "number" && Number.isFinite(r.started_ms)) out.started_ms = Math.trunc(r.started_ms);
	if (typeof r.ended_ms === "number" && Number.isFinite(r.ended_ms)) out.ended_ms = Math.trunc(r.ended_ms);
	if (r.clickable) out.clickable = true;
	if (Array.isArray(r.actions) && r.actions.length) {
		// Never truncate action ids: omit any action whose id is empty or over the limit.
		const valid = r.actions
			.filter((a) => typeof a?.id === "string" && a.id.length > 0 && Buffer.byteLength(a.id, "utf8") <= PANEL_ACTION_ID_MAX)
			.slice(0, PANEL_ACTIONS_MAX)
			.map((a) => ({
				id: a.id,
				label: cutUtf8Bytes(String(a.label ?? ""), PANEL_ACTION_LABEL_MAX),
				...(a.tone ? { tone: a.tone } : {}),
				...(a.confirm ? { confirm: true } : {}),
				...(typeof a.prompt === "string" && a.prompt ? { prompt: cutUtf8Bytes(a.prompt, PANEL_ACTION_PROMPT_MAX) } : {}),
			}));
		if (valid.length) out.actions = valid;
	}
	if (typeof r.progress === "number" && Number.isFinite(r.progress) && r.progress >= 0 && r.progress <= 1) {
		out.progress = Math.round(r.progress * 1000) / 1000;
		if (r.progress_tone) out.progress_tone = r.progress_tone;
	}
	if (typeof r.cost_text === "string" && r.cost_text) out.cost_text = cutUtf8Bytes(r.cost_text, PANEL_COST_MAX);
	if (typeof r.indent === "number" && Number.isInteger(r.indent) && r.indent > 0 && r.indent <= PANEL_INDENT_MAX) out.indent = r.indent;
	if (r.collapsed) out.collapsed = true;
	if (typeof r.group_id === "string" && r.group_id && Buffer.byteLength(r.group_id, "utf8") <= PANEL_GROUP_ID_MAX) out.group_id = r.group_id;
	if (typeof r.worktree_cwd === "string" && r.worktree_cwd.startsWith("/") && Buffer.byteLength(r.worktree_cwd, "utf8") <= PANEL_WORKTREE_CWD_MAX) {
		out.worktree_cwd = r.worktree_cwd;
	}
	const task = block(r.task, PANEL_TASK_LINES, PANEL_TASK_MAX);
	if (task) out.task = task;
	const output = block(r.output, PANEL_OUTPUT_LINES, PANEL_OUTPUT_MAX, true);
	if (output) out.output = output;
	if (typeof r.cwd === "string" && r.cwd.startsWith("/") && Buffer.byteLength(r.cwd, "utf8") <= PANEL_WORKTREE_CWD_MAX) out.cwd = r.cwd;
	if (typeof r.exit_code === "number" && Number.isInteger(r.exit_code) && Math.abs(r.exit_code) <= 0x7fffffff) out.exit_code = r.exit_code;
	if (Array.isArray(r.skills)) {
		const skills = r.skills.map((k) => cutUtf8Bytes(one(k), PANEL_CHIP_MAX)).filter(Boolean).slice(0, PANEL_SKILLS_MAX);
		if (skills.length) out.skills = skills;
	}
	for (const k of ["tokens_in", "tokens_out", "tokens_cache", "context_tokens", "context_limit"] as const) {
		const n = r[k];
		if (typeof n === "number" && Number.isSafeInteger(n) && n > 0) out[k] = n;
	}
	if (typeof r.thinking === "string" && one(r.thinking)) out.thinking = cutUtf8Bytes(one(r.thinking), PANEL_CHIP_MAX);
	return out;
}

function trailingMoreCount(r: Line | undefined): number {
	if (!r || r.tone !== "muted" || r.head || r.id || r.copy_id || r.title || r.subtitle || r.badge || r.chips?.length || r.actions?.length || r.clickable || r.started_ms || r.ended_ms || r.progress || r.progress_tone || r.cost_text || r.indent || r.collapsed || r.group_id || r.worktree_cwd || r.task || r.output || r.cwd || r.exit_code !== undefined || r.skills?.length || r.tokens_in || r.tokens_out || r.tokens_cache || r.context_tokens || r.context_limit || r.thinking) return 0;
	const m = /^\+(\d+) more$/.exec(String(r.text ?? ""));
	if (!m) return 0;
	const n = Number(m[1]);
	return Number.isSafeInteger(n) && n > 0 ? n : 0;
}

/** Bounds a panel's rows to core's field/count limits and a total JSON byte budget well under 1 MiB. */
export function capPanelRows(rows: readonly Line[], maxBytes = PANEL_WIRE_MAX_BYTES): Line[] {
	if (!rows.length) return [];
	const priorMore = trailingMoreCount(rows[rows.length - 1]);
	const base = priorMore > 0 ? rows.slice(0, -1) : rows;
	const out: Line[] = [];
	// Reserve overhead for envelope + optional "+N more" tail row.
	const budget = Math.max(1024, maxBytes - 512);
	let used = 2; // "[]"
	const limit = Math.min(base.length, PANEL_ROWS_MAX);
	const lines = base.slice(0, limit).map(capLine);
	// Over the budget, cards give up their details (every output, then every task, the last card's
	// first) before any card goes: each keeps its status and its controls (Stop, Interrupt).
	const size = (r: Line) => Buffer.byteLength(JSON.stringify(r), "utf8") + 1;
	let total = lines.reduce((n, r) => n + size(r), used);
	for (const k of ["output", "task"] as const) {
		for (let i = lines.length - 1; i >= 0 && total > budget; i--) {
			const r = lines[i]!;
			if (r[k] === undefined) continue;
			const before = size(r);
			delete r[k];
			total -= before - size(r);
		}
	}
	for (const c of lines) {
		const sz = Buffer.byteLength(JSON.stringify(c), "utf8") + (out.length ? 1 : 0);
		if (out.length > 0 && used + sz > budget) break;
		out.push(c);
		used += sz;
	}
	const omitted = priorMore + (base.length - out.length);
	if (omitted > 0) out.push({ text: `+${omitted} more`, tone: "muted" });
	Object.defineProperty(out, PANEL_ROWS_CAPPED, { value: true });
	return out;
}

/** pi-subagents' events that mean its status may have changed (re-read it with the status RPC). */
export const SUBAGENT_EVENTS = ["subagent:jobs-changed", "subagent:async-started", "subagent:child-status", "subagent:async-complete", "subagent:process-terminal", "subagents:rpc:v1:ready"];

/** Untrusted text as one line: escapes stripped, secrets redacted, whitespace collapsed. */
export const one = (s: unknown) => clip(String(s ?? "")).replace(/\s+/g, " ").trim();
const RUNNING = new Set(["queued", "running"]); // a paused run is listed, but not counted as running
const RUN_ICON: Record<string, [string, Tone]> = { queued: ["…", "muted"], running: ["●", "accent"], paused: ["‖", "warning"], complete: ["✓", "success"] };
const MAX_STEPS = 6; // steps listed per run, then "+N more"
// Not finished: a paused run waits to be resumed or stopped (pi-subagents counts it as non-terminal), so it stays listed.
const LIVE = new Set([...RUNNING, "pending", "paused"]);
export const KEEP_COMPLETE_MS = 5 * 60_000; // a complete run stays listed this long after it ended
export const KEEP_ENDED_MS = 10 * 60_000; // a failed, stopped or otherwise ended run

/** Steps listed under a run: only when there are several (a single step is the run itself). */
const steps = (r: Run) => (Array.isArray(r.children) && r.children.length > 1 ? r.children : []);
/** Running agents, counted like pi-subagents' own "N active agents": each running step, else the run. */
export const runningLeaves = (r: Run): number => (steps(r).length ? steps(r).reduce((n, c) => n + runningLeaves(c), 0) : RUNNING.has(r?.state ?? "") ? 1 : 0);
export const runningCount = (d: Data) => d.runs.reduce((n, r) => n + runningLeaves(r), 0);

/** A step is still going (a failed chain leaves its later steps pending, so pending does not count). */
const going = (r: Run): boolean => RUNNING.has(r?.state ?? "") || (Array.isArray(r?.children) && r.children.some(going));
/** A run is finished when it is not live and none of its steps is still going. */
const finished = (r: Run): boolean => !LIVE.has(r?.state ?? "") && !going(r);

/** Remember when each finished run was first seen (the fallback for a missing endedAt); forget runs gone or live again. */
export function trackFinished(seen: Map<string, number>, runs: Run[], now: number): void {
	const done = new Set(runs.filter((r) => r?.id && finished(r)).map((r) => r.id!));
	for (const id of seen.keys()) if (!done.has(id)) seen.delete(id);
	for (const id of done) if (!seen.has(id)) seen.set(id, now);
}

/** When a finished run leaves the sidebar; undefined while it is live, or when its end time is unknown. */
function hideAt(r: Run, seen?: ReadonlyMap<string, number>): number | undefined {
	if (!r || !finished(r)) return undefined;
	const end = typeof r.endedAt === "number" ? r.endedAt : r.id ? seen?.get(r.id) : undefined;
	return end === undefined ? undefined : end + (r.state === "complete" ? KEEP_COMPLETE_MS : KEEP_ENDED_MS);
}
export const listedRuns = (d: Data, now: number) => d.runs.filter((r) => (hideAt(r, d.finishedAt) ?? Infinity) > now);
const listed = listedRuns;

/** When the next listed run is due to leave the sidebar (to redraw then), or undefined. */
export function nextHide(d: Data, now: number): number | undefined {
	const due = d.runs.map((r) => hideAt(r, d.finishedAt)).filter((t): t is number => t !== undefined && t > now);
	return due.length ? Math.min(...due) : undefined;
}

function runRow(r: Run, name: unknown, task: unknown, indent: string, now: number): Line[] {
	const state = r.state ?? "";
	const [icon, tone] = RUN_ICON[state] ?? ["✗", "warning"];
	const took = typeof r.startedAt === "number" ? ` ${duration(Math.max(0, (r.endedAt ?? now) - r.startedAt))}` : "";
	const extra = RUNNING.has(state) ? (r.activity?.currentTool ? ` · ${one(r.activity.currentTool)}` : "") : state === "complete" ? "" : ` ${one(state) || "?"}`;
	const out: Line[] = [{ text: `${indent}${icon} ${one(name) || "subagent"}${took}${extra}`, tone }];
	if (one(task)) out.push({ text: `${indent}  ${one(task)}`, tone: "muted" });
	return out;
}

function runLines(d: Data, now: number): Line[] {
	const runs = listed(d, now);
	if (!runs.length) return [];
	const active = runningCount(d);
	const out: Line[] = [{ text: active ? `Subagents · ${active} running` : "Subagents", head: true }];
	for (const r of runs) {
		const texts = (r.id && d.tasks?.get(r.id)) || [];
		const kids = steps(r);
		if (!kids.length) out.push(...runRow(r, r.label, texts[0], "", now));
		else out.push(...runRow(r, `${one(r.kind) || "run"} · ${kids.length} agents`, "", "", now));
		kids.slice(0, MAX_STEPS).forEach((c, i) => {
			const index = Number(/^step:(\d+)$/.exec(String(c?.id))?.[1] ?? i);
			const key = c.agent && c.label !== c.agent ? c.label : ""; // a workflow step's key
			out.push(...runRow(c, c.agent ?? c.label, texts[index] || key, "  ", now));
		});
		if (kids.length > MAX_STEPS) out.push({ text: `  +${kids.length - MAX_STEPS} more`, tone: "muted" });
	}
	return out;
}

function todoLines(todos: Todo[], hidden: ReadonlySet<number>): Line[] {
	const live = todos.filter((t) => t.status !== "deleted");
	if (!live.length) return [];
	const out: Line[] = [{ text: `Todos ${live.filter((t) => t.status === "completed").length}/${live.length}`, head: true }];
	let folded = 0;
	for (const t of live) {
		if (t.status === "completed" && hidden.has(t.id!)) folded++;
		else if (t.status === "in_progress") out.push({ text: `▸ ${one(t.activeForm) || one(t.subject)}`, tone: "accent" });
		else if (t.status === "completed") out.push({ text: `✓ ${one(t.subject)}`, tone: "dim" });
		else out.push({ text: `○ ${one(t.subject)}` });
	}
	// todos completed in earlier runs: one row, never a list (and never a lone header)
	if (folded) out.push({ text: folded === live.length ? `✓ all ${folded} done` : `✓ ${folded} done`, tone: "dim" });
	return out;
}

function shellLines(rows: ShellRow[], interactive = false): Line[] {
	if (!rows.length) return [];
	const out: Line[] = [{ text: "Shells", head: true }];
	for (const r of rows) {
		const id = one(r.id);
		if (!id) out.push({ text: one(r.status), tone: "muted" });
		else if (interactive) {
			const isTask = !id.startsWith("wk");
			const meta = isTask ? { id, clickable: true } : { id };
			// its details (the dialog's) on the first row only
			const details: Partial<Line> = {
				...(r.command ? { task: r.command } : {}),
				...(r.output ? { output: r.output } : {}),
				...(typeof r.cwd === "string" && r.cwd ? { cwd: r.cwd } : {}),
				...(typeof r.started === "number" && r.started > 0 ? { started_ms: r.started } : {}),
				...(typeof r.code === "number" ? { exit_code: r.code } : {}),
			};
			out.push(
				{ text: `${id} ${one(r.status)}`, tone: r.warn ? "warning" : "accent", ...meta, ...details },
				{ text: `  ${one(r.label)}`, tone: "muted", ...meta },
			);
		} else {
			out.push(
				{ text: `${id} ${one(r.status)}`, tone: r.warn ? "warning" : "accent" },
				{ text: `  ${one(r.label)}`, tone: "muted" },
			);
		}
	}
	return out;
}

/** One section's rows, or one error row: a bad record never breaks the rest of the sidebar. */
function section(name: string, build: () => Line[]): Line[] {
	try {
		return build();
	} catch (e) {
		return [{ text: `${name}: ${one((e as Error)?.message ?? e)}`, tone: "error" }];
	}
}

/** The sidebar's rows: subagents, shells, todos, a blank row between sections. */
export function sidebarLines(d: Data, now: number): Line[] {
	const parts = [section("subagents", () => runLines(d, now)), section("shells", () => shellLines(d.shells)), section("todos", () => todoLines(d.todos, d.hiddenTodos ?? new Set()))].filter((p) => p.length);
	if (!parts.length) return [{ text: "No subagents, todos or shells", tone: "muted" }];
	return parts.flatMap((p, i) => (i ? [{ text: "" }, ...p] : p));
}

export interface Panel {
	panel: string;
	title: string;
	rows: Line[]; // empty: the section has nothing to show
}
/** The same sections as Deckhand panels (its PROTOCOL.md §5), for the desk bridge to publish. */
export function deskPanels(d: Data, now: number, onSubagentTargets?: (targets: Map<string, SubagentCardTarget>) => void): Panel[] {
	return [
		{
			panel: "subagents",
			title: "Subagents",
			rows: capPanelRows(
				section("subagents", () => {
					if (d.subagentCards === false) {
						onSubagentTargets?.(new Map());
						return runLines(d, now);
					}
					const built = subagentCardRows(d, now);
					onSubagentTargets?.(built.targets);
					return built.rows;
				}),
			),
		},
		{ panel: "shells", title: "Shells", rows: capPanelRows(section("shells", () => shellLines(d.shells, d.ourShells === true))) },
		{ panel: "todos", title: "Todos", rows: capPanelRows(section("todos", () => todoLines(d.todos, d.hiddenTodos ?? new Set()))) },
	];
}

/** Footer text for when the sidebar is not on screen, e.g. "2 subagents · todos 1/4 · 1 shell · /sidebar". */
export function summary(d: Data): string | undefined {
	try {
		const runs = runningCount(d);
		const todos = d.todos.filter((t) => t.status !== "deleted");
		const shells = d.shells.filter((r) => r.id).length;
		const parts = [runs ? `${runs} subagent${runs === 1 ? "" : "s"}` : "", todos.length ? `todos ${todos.filter((t) => t.status === "completed").length}/${todos.length}` : "", shells ? `${shells} shell${shells === 1 ? "" : "s"}` : ""].filter(Boolean);
		return parts.length ? `${parts.join(" · ")} · /sidebar` : undefined;
	} catch {
		return undefined;
	}
}

export interface TodoState {
	tasks: Todo[];
	nextId?: number;
}

/** The current rpiv-todo state on a session branch: its state entries win over `todo` tool results. */
export function todosFromBranch(entries: Iterable<unknown>): TodoState {
	let fromEntries: TodoState | undefined;
	let fromResults: TodoState | undefined;
	for (const entry of entries) {
		const e = entry as { type?: string; customType?: string; data?: TodoState; message?: { role?: string; toolName?: string; details?: TodoState } };
		if (e?.type === "custom" && e.customType === "rpiv-todo-state" && Array.isArray(e.data?.tasks)) fromEntries = e.data;
		else if (e?.type === "message" && e.message?.role === "toolResult" && e.message.toolName === "todo" && Array.isArray(e.message.details?.tasks)) fromResults = e.message.details;
	}
	const s = fromEntries ?? fromResults;
	return s ? { tasks: s.tasks, ...(typeof s.nextId === "number" ? { nextId: s.nextId } : {}) } : { tasks: [] };
}

/**
 * Like rpiv-todo's own panel, a completed todo stays listed for the rest of the agent run that
 * completed it (`pending`) and is hidden from the next run on (`hidden`). Display only.
 */
export interface TodoView {
	pending: Set<number>;
	hidden: Set<number>;
	nextId?: number;
}
export const todoView = (): TodoView => ({ pending: new Set(), hidden: new Set() });

/** Record a new todo list. A lower nextId means it was cleared and its ids start over. */
export function trackTodos(v: TodoView, todos: Todo[], nextId?: number): void {
	if (nextId !== undefined && v.nextId !== undefined && nextId < v.nextId) {
		v.pending.clear();
		v.hidden.clear();
	}
	if (nextId !== undefined) v.nextId = nextId;
	const done = new Set(todos.filter((t) => t?.status === "completed" && typeof t.id === "number").map((t) => t.id!));
	for (const set of [v.pending, v.hidden]) for (const id of set) if (!done.has(id)) set.delete(id);
	for (const id of done) if (!v.hidden.has(id)) v.pending.add(id);
}

/**
 * A fresh view after a reset (new session, /tree, compaction): todos already completed count as
 * completed in earlier runs (hidden), except those in `pending` (ticked in the run under way, kept
 * across a compaction mid-run) that are still completed.
 */
export function resumeTodos(todos: Todo[], nextId?: number, pending?: ReadonlySet<number>): TodoView {
	const v = todoView();
	trackTodos(v, todos, nextId);
	for (const id of v.pending) if (!pending?.has(id)) (v.pending.delete(id), v.hidden.add(id));
	return v;
}

/** On agent_start: the todos completed in earlier runs stop being listed. */
export function hideCompleted(v: TodoView): void {
	for (const id of v.pending) v.hidden.add(id);
	v.pending.clear();
}

/**
 * [run id, first task line] from the parent's own `subagent` tool call and its result, for the row
 * pi-subagents' public status leaves without task text. Undefined for management calls and results
 * without a run id.
 */
export function subagentTask(input: unknown, details: unknown): [string, string[]] | undefined {
	type Item = { task?: unknown; parallel?: { task?: unknown }[] };
	const i = input as { action?: unknown; task?: unknown; tasks?: Item[]; chain?: Item[] } | undefined;
	const d = details as { asyncId?: unknown; runId?: unknown } | undefined;
	const id = d?.asyncId ?? d?.runId;
	if (!i || i.action !== undefined || typeof id !== "string" || !id) return undefined;
	const first = (t: unknown) => (typeof t === "string" ? t.split(/\r?\n/).map((s) => s.trim()).find(Boolean) ?? "" : "");
	const items = Array.isArray(i.tasks) ? i.tasks : Array.isArray(i.chain) ? i.chain : undefined;
	const lines = items ? items.map((s) => first(s?.task ?? (Array.isArray(s?.parallel) ? s.parallel[0]?.task : undefined))) : [first(i.task)];
	return lines.some(Boolean) ? [id, lines] : undefined;
}

// ---- open todos restatement for model context (panels extension) ----

/** Custom message type for persisted open-todo restatements. */
export const TODO_CONTEXT_TYPE = "deckhand-todos";
/** Restate open todos at run start once this many assistant responses have passed since the last full picture. */
export const TODO_RESTATE_AFTER_MODEL_CALLS = 40;
export const TODO_CONTEXT_MAX_LINES = 12;
export const TODO_CONTEXT_MAX_CHARS = 1_200;
export const TODO_CONTEXT_ITEM_MAX_CHARS = 120;
export const TODO_RESTATE_PREFIX = "[Deckhand reminder: this session's open todos";

export type TodoRestateReason = "compaction" | "resume" | "a long stretch";

/** Control chars, Unicode bidi controls (U+061C, U+202A..202E, U+2066..2069), invisible format chars (U+200B..200F, U+2060, U+FEFF), and Unicode tag block (U+E0000..E007F). */
const CONTROL_AND_INVISIBLE = /[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f\u061c\u200b-\u200f\u202a-\u202e\u2060\u2066-\u2069\ufeff\u{E0000}-\u{E007F}]/gu;

/** Untrusted todo text as one safe line: escapes, control chars and bidi/invisible/tag chars stripped BEFORE redaction, secrets redacted, whitespace collapsed. */
const cleanTodoText = (s: unknown): string =>
	clip(
		String(s ?? "")
			.replace(/\r\n?|\n/g, " ")
			.replace(ANSI, "")
			.replace(CONTROL_AND_INVISIBLE, ""),
	)
		.replace(/\s+/g, " ")
		.trim();

const clipText = (s: string, max: number): string => (s.length <= max ? s : max <= 1 ? "…" : `${s.slice(0, max - 1)}…`);

/** Open todos (`in_progress` first, then `pending`), preserving order within each status. */
export function openTodos(todos: readonly Todo[]): Todo[] {
	const inProgress: Todo[] = [];
	const pending: Todo[] = [];
	for (const t of Array.isArray(todos) ? todos : []) {
		if (!t || typeof t !== "object") continue;
		if (t.status === "in_progress") inProgress.push(t);
		else if (t.status === "pending") pending.push(t);
	}
	return [...inProgress, ...pending];
}

/** Numeric blocker ids on `t` that correspond to tasks still open (`in_progress` or `pending`). */
function openBlockers(t: Todo, openIds: ReadonlySet<number>): number[] {
	if (!Array.isArray(t.blockedBy) || !t.blockedBy.length) return [];
	const seen = new Set<number>();
	const out: number[] = [];
	for (const id of t.blockedBy) {
		if (typeof id === "number" && openIds.has(id) && !seen.has(id)) {
			seen.add(id);
			out.push(id);
		}
	}
	return out;
}

/** One formatted open-todo line, clipped to `TODO_CONTEXT_ITEM_MAX_CHARS` while preserving `[blocked by ...]` when possible. */
function formatOpenTodoLine(t: Todo, openIds: ReadonlySet<number>): string {
	const status = t.status === "in_progress" ? "in_progress" : "pending";
	const idPart = typeof t.id === "number" ? ` #${t.id}` : "";
	const prefix = `- [${status}]${idPart} `;
	const subject = cleanTodoText(t.subject) || "(untitled)";
	const activeForm = t.status === "in_progress" && t.activeForm ? cleanTodoText(t.activeForm) : "";
	const formPart = activeForm && activeForm !== subject ? ` (${activeForm})` : "";
	const blockers = openBlockers(t, openIds);
	const blockPart = blockers.length ? ` [blocked by ${blockers.map((id) => `#${id}`).join(", ")}]` : "";
	const full = `${prefix}${subject}${formPart}${blockPart}`;
	if (full.length <= TODO_CONTEXT_ITEM_MAX_CHARS) return full;
	// Preserve the `[blocked by ...]` suffix when there is room for at least a short subject.
	const availWithBlock = TODO_CONTEXT_ITEM_MAX_CHARS - prefix.length - blockPart.length;
	if (blockPart && availWithBlock >= 12) {
		return `${prefix}${clipText(`${subject}${formPart}`, availWithBlock)}${blockPart}`;
	}
	return clipText(full, TODO_CONTEXT_ITEM_MAX_CHARS);
}

/**
 * Formats the current open todos for injection into model context, or undefined when none are open.
 * `body` is the item list without the reason-bearing header (used for consecutive-duplicate checks).
 */
export function formatOpenTodosBlock(
	todos: readonly Todo[],
	reason: TodoRestateReason,
): { text: string; body: string; count: number } | undefined {
	const open = openTodos(todos);
	if (!open.length) return undefined;
	const openIds = new Set<number>();
	for (const t of open) if (typeof t.id === "number") openIds.add(t.id);

	const header = `[Deckhand reminder: this session's open todos, restated after ${reason} for reference; the user's latest message takes priority. Keep them current with the todo tool.]`;
	const formatted = open.map((t) => formatOpenTodoLine(t, openIds));
	const shown: string[] = [];
	const limit = Math.min(formatted.length, TODO_CONTEXT_MAX_LINES);
	let used = header.length;

	for (let i = 0; i < limit; i++) {
		const line = formatted[i];
		const remainingAfter = formatted.length - (i + 1);
		const suffixLen = remainingAfter > 0 ? `\n(+${remainingAfter} more)`.length : 0;
		if (used + 1 + line.length + suffixLen > TODO_CONTEXT_MAX_CHARS) break;
		shown.push(line);
		used += 1 + line.length;
	}
	// Guarantee at least one clipped item if header + first line somehow exceeded the cap.
	if (!shown.length && formatted.length) {
		const suffix = formatted.length > 1 ? `\n(+${formatted.length - 1} more)` : "";
		const room = Math.max(8, TODO_CONTEXT_MAX_CHARS - header.length - 1 - suffix.length);
		shown.push(clipText(formatted[0], room));
	}
	const omitted = formatted.length - shown.length;
	const bodyLines = omitted > 0 ? [...shown, `(+${omitted} more)`] : shown;
	const body = bodyLines.join("\n");
	return { text: `${header}\n${body}`, body, count: open.length };
}

/** Whether text is a Deckhand open-todo restatement (not a user prompt or steer). */
export function isTodoRestatementText(text: string): boolean {
	return text.trimStart().startsWith(TODO_RESTATE_PREFIX);
}

/** One-line transcript summary for the `deckhand-todos` message renderer. */
export function todoRestateSummary(content: string, details?: unknown): string {
	const d = details as { count?: unknown } | undefined;
	let count = typeof d?.count === "number" && Number.isSafeInteger(d.count) && d.count > 0 ? d.count : 0;
	if (!count && typeof content === "string") {
		const lines = content.split("\n");
		let items = 0;
		let more = 0;
		for (const line of lines) {
			if (/^- \[(?:in_progress|pending)\]/.test(line)) items++;
			else {
				const m = /^\(\+(\d+) more\)$/.exec(line.trim());
				if (m) more = Number(m[1]) || 0;
			}
		}
		count = items + more;
	}
	return count > 0 ? `Deckhand restated ${count} open todo${count === 1 ? "" : "s"} to the agent` : "Deckhand restated open todos to the agent";
}

function contentText(content: unknown): string {
	if (typeof content === "string") return content;
	if (!Array.isArray(content)) return "";
	return content
		.filter((b: any) => b?.type === "text" && typeof b.text === "string")
		.map((b: any) => b.text)
		.join("\n");
}

function restatementBodyOf(entry: any): string | undefined {
	const isCustomMsg = entry?.type === "custom_message" && entry.customType === TODO_CONTEXT_TYPE;
	const isWrappedMsg = entry?.type === "message" && entry.message?.role === "custom" && entry.message.customType === TODO_CONTEXT_TYPE;
	if (!isCustomMsg && !isWrappedMsg) return undefined;
	const src = isCustomMsg ? entry : entry.message;
	if (typeof src?.details?.body === "string") return src.details.body;
	const txt = contentText(src?.content);
	const nl = txt.indexOf("\n");
	return nl >= 0 ? txt.slice(nl + 1) : txt;
}

function isUnfilteredTodoListResult(entry: any): boolean {
	if (entry?.type !== "message" || entry.message?.role !== "toolResult" || entry.message.toolName !== "todo" || entry.message.isError) return false;
	const d = entry.message.details as { action?: unknown; params?: { status?: unknown }; tasks?: unknown } | undefined;
	return d?.action === "list" && !d?.params?.status && Array.isArray(d?.tasks);
}

export interface TodoBranchAnalysis {
	/** Why open todos should be restated at the next run start, or undefined if fresh / already at tail. */
	reason?: TodoRestateReason;
	/** True when the last significant branch entry is already an identical `deckhand-todos` message with nothing in between. */
	alreadyAtTail: boolean;
}

/**
 * Inspects a session branch to decide whether open todos need restatement at run start:
 * - Never twice in a row with identical content and nothing significant in between (`alreadyAtTail`).
 * - When `compacted` is true (e.g. an external provider compaction that did not append a pi compaction entry).
 * - After a compaction or `/tree` boundary with no subsequent full picture (`deckhand-todos` or unfiltered `todo list`).
 * - When `resumed` is true (reopened/reloaded session with pre-existing open todos and no full picture on the branch).
 * - When `TODO_RESTATE_AFTER_MODEL_CALLS` (40) or more assistant messages have elapsed since the last full picture
 *   (or since initial todo activity on a fresh uncompacted branch).
 */
export function analyzeTodoBranch(
	entries: Iterable<unknown>,
	currentBody: string,
	opts: { treeBoundaryIdx?: number; resumed?: boolean; compacted?: boolean } = {},
): TodoBranchAnalysis {
	const list = Array.from(entries) as any[];
	let lastCompactionIdx = -1;
	let lastTreeSummaryIdx = -1;
	let lastSignificant: any;

	for (let i = 0; i < list.length; i++) {
		const e = list[i];
		if (!e || typeof e !== "object") continue;
		if (e.type === "compaction") {
			lastCompactionIdx = i;
			lastSignificant = e;
		} else if (e.type === "branch_summary") {
			lastTreeSummaryIdx = i;
			lastSignificant = e;
		} else if (e.type === "custom_message") {
			lastSignificant = e;
		} else if (e.type === "message" && e.message && typeof e.message === "object") {
			lastSignificant = e;
		}
	}

	const tailBody = restatementBodyOf(lastSignificant);
	const alreadyAtTail = tailBody !== undefined && tailBody === currentBody;
	if (alreadyAtTail) return { reason: undefined, alreadyAtTail: true };
	if (opts.compacted) return { reason: "compaction", alreadyAtTail: false };

	const treeIdx = typeof opts.treeBoundaryIdx === "number" && opts.treeBoundaryIdx >= 0 ? Math.min(opts.treeBoundaryIdx, list.length - 1) : -1;
	const boundaryIdx = Math.max(lastCompactionIdx, lastTreeSummaryIdx, treeIdx);
	let boundaryKind: TodoRestateReason | undefined;
	if (boundaryIdx >= 0) {
		if (treeIdx >= 0 && treeIdx >= lastCompactionIdx && treeIdx >= lastTreeSummaryIdx) boundaryKind = "resume";
		else if (lastCompactionIdx >= lastTreeSummaryIdx) boundaryKind = "compaction";
		else boundaryKind = "resume";
	}

	let lastFullIdx = -1;
	let firstTodoIdx = -1;
	for (let i = boundaryIdx + 1; i < list.length; i++) {
		const e = list[i];
		if (!e || typeof e !== "object") continue;
		if (restatementBodyOf(e) !== undefined || isUnfilteredTodoListResult(e)) {
			lastFullIdx = i;
		}
		if (firstTodoIdx < 0) {
			if (e.type === "custom" && e.customType === "rpiv-todo-state") firstTodoIdx = i;
			else if (e.type === "message" && e.message?.role === "toolResult" && e.message.toolName === "todo" && !e.message.isError) firstTodoIdx = i;
		}
	}

	const countAssistantAfter = (startIdx: number): number => {
		let n = 0;
		for (let i = startIdx + 1; i < list.length; i++) {
			const e = list[i];
			if (e?.type === "message" && e.message?.role === "assistant") n++;
		}
		return n;
	};

	if (boundaryKind) {
		if (lastFullIdx < 0) return { reason: boundaryKind, alreadyAtTail: false };
		return {
			reason: countAssistantAfter(lastFullIdx) >= TODO_RESTATE_AFTER_MODEL_CALLS ? "a long stretch" : undefined,
			alreadyAtTail: false,
		};
	}

	if (lastFullIdx >= 0) {
		return {
			reason: countAssistantAfter(lastFullIdx) >= TODO_RESTATE_AFTER_MODEL_CALLS ? "a long stretch" : undefined,
			alreadyAtTail: false,
		};
	}

	if (opts.resumed) return { reason: "resume", alreadyAtTail: false };
	const sinceIdx = firstTodoIdx >= 0 ? firstTodoIdx : -1;
	return {
		reason: countAssistantAfter(sinceIdx) >= TODO_RESTATE_AFTER_MODEL_CALLS ? "a long stretch" : undefined,
		alreadyAtTail: false,
	};
}
