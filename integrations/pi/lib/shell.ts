// Helpers for the optional shell extension (unit-tested in test/kit.test.ts); clip, duration,
// MAX_LINE, MATCH_CAP and the private key filter are lib/text.ts's.

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import { MessageChannel, receiveMessageOnPort, Worker } from "node:worker_threads";
import { afterOpenKey, clip, duration, KEY_REDACTED, keyFilter, MATCH_CAP, MAX_LINE } from "./text.ts";

export { afterOpenKey, clip, duration, KEY_REDACTED, keyFilter, MATCH_CAP, MAX_LINE };
export const MAX_BATCH = 20; // lines kept per monitor notice; the rest are counted
export const MATCH_BUDGET_MS = 1000; // a pattern gets this long per batch of lines, then the watch ends

/** Split a new chunk of output into complete lines; `rest` is the unterminated tail to carry over. */
export function splitLines(carry: string, chunk: string): { lines: string[]; rest: string } {
	const parts = (carry + chunk).split(/\r?\n/);
	const rest = parts.pop() ?? "";
	return { lines: parts, rest };
}

/**
 * What a notice shows in the transcript while collapsed: its first line and how many more lines
 * the agent got (the command's output path, its last lines). The agent's copy is never shortened.
 */
export function noticeSummary(content: string): { head: string; more: number } {
	const lines = content.replace(/\s+$/, "").split(/\r?\n/);
	return { head: lines[0] ?? "", more: Math.max(0, lines.length - 1) };
}

export const MAX_FULL_NOTICES = 5;
export const MAX_COMBINED_CHARS = 8000;

function isWakeNotice(content: string): boolean {
	return /^Wake-up wk\d+\b/.test(content);
}

function noticeId(content: string): string | undefined {
	const first = content.split(/\r?\n/, 1)[0] ?? "";
	return /^(?:Background shell|Monitor) (sh\d+)\b|^Wake-up (wk\d+)\b/.exec(first)?.slice(1).find(Boolean);
}

/** Collapse one notice to its status line plus its `Output:` line; `Wake-up` prompts are never collapsed. */
export function collapseNotice(content: string): string {
	const trimmed = content.replace(/\s+$/, "");
	if (isWakeNotice(trimmed)) return trimmed;
	const lines = trimmed.split(/\r?\n/);
	const head = lines[0] ?? "";
	const out = lines.find((l) => l.startsWith("Output: "));
	return out ? `${head}\n${out}` : head;
}

function combinedNoticeHeader(notices: readonly string[]): string {
	let allExit = true;
	let allMonitor = true;
	let allWake = true;
	const ids: string[] = [];
	const seen = new Set<string>();
	for (const n of notices) {
		const first = n.split(/\r?\n/, 1)[0] ?? "";
		const ex = /^Background shell (sh\d+)\b/.exec(first);
		const mon = /^Monitor (sh\d+)\b/.exec(first);
		const wk = /^Wake-up (wk\d+)\b/.exec(first);
		if (!ex) allExit = false;
		if (!mon) allMonitor = false;
		if (!wk) allWake = false;
		const id = ex?.[1] ?? mon?.[1] ?? wk?.[1];
		if (id && !seen.has(id)) {
			seen.add(id);
			ids.push(id);
		}
	}
	const idPart = ids.length
		? `: ${ids.length > 6 ? `${ids.slice(0, 6).join(", ")} (+${ids.length - 6} more)` : ids.join(", ")}`
		: "";
	if (allExit) return `${notices.length} background shells finished${idPart}`;
	if (allMonitor) return `${notices.length} monitor notices${idPart}`;
	if (allWake) return `${notices.length} wake-up timers fired${idPart}`;
	return `${notices.length} background shell notices${idPart}`;
}

/**
 * Combine multiple notices in chronological order into one bounded message whose first line
 * summarizes the batch (used directly by `noticeSummary`). A single notice is returned unchanged.
 * Older non-wake notices beyond `maxFull` (or whenever total length exceeds `maxChars`) collapse to
 * their status line plus output path; `Wake-up` prompts are never collapsed. When entries must be
 * omitted to stay within `maxChars`, every omitted id is listed in the omission note.
 */
export function combineNotices(
	notices: readonly string[],
	opts: { maxFull?: number; maxChars?: number } = {},
): string {
	if (notices.length === 0) return "";
	if (notices.length === 1) return notices[0];
	const maxFull = Math.max(0, opts.maxFull ?? MAX_FULL_NOTICES);
	const maxChars = Math.max(1, opts.maxChars ?? MAX_COMBINED_CHARS);
	const header = combinedNoticeHeader(notices);
	const firstFull = Math.max(0, notices.length - maxFull);
	const collapsed = notices.map((n, i) => i < firstFull && !isWakeNotice(n));
	const items = notices.map((n, i) => (collapsed[i] ? collapseNotice(n) : n));
	const render = (list: string[]) => `${header}\n\n${list.join("\n\n")}`;

	let out = render(items);
	for (let i = 0; i < items.length && out.length > maxChars; i++) {
		if (!collapsed[i] && !isWakeNotice(notices[i])) {
			collapsed[i] = true;
			items[i] = collapseNotice(notices[i]);
			out = render(items);
		}
	}
	if (out.length <= maxChars) return out;

	const keptIndices = items.map((_, i) => i);
	const omittedIds: string[] = [];
	const omittedSeen = new Set<string>();
	let omitted = 0;
	const renderOmitted = () => {
		const idList = omittedIds.length ? `: ${omittedIds.join(", ")}` : "";
		const note = `(${omitted} earlier notice${omitted === 1 ? "" : "s"} omitted${idList}; shell_list shows running tasks and up to 20 recent finished tasks with their output paths)`;
		const tail = keptIndices.map((i) => items[i]);
		return tail.length ? `${header}\n\n${note}\n\n${tail.join("\n\n")}` : `${header}\n\n${note}`;
	};
	while (keptIndices.length > 0 && out.length > maxChars) {
		const pos = keptIndices.findIndex((i) => !isWakeNotice(notices[i]));
		const dropAt = pos >= 0 ? pos : 0;
		const [droppedIdx] = keptIndices.splice(dropAt, 1);
		omitted++;
		const id = noticeId(notices[droppedIdx]);
		if (id && !omittedSeen.has(id)) {
			omittedSeen.add(id);
			omittedIds.push(id);
		}
		out = renderOmitted();
	}
	return out.length <= maxChars ? out : out.slice(0, maxChars);
}

/**
 * The last `n` non-empty lines of the end of an output file, clipped and redacted. `fromStart` says
 * whether `text` starts at the start of the file; if not, its first (partial) line is dropped, and
 * so is everything before an END marker whose BEGIN lies before the window.
 */
export function lastLines(text: string, n: number, fromStart = true): string[] {
	let lines = text.split(/\r?\n/);
	if (!fromStart) lines = lines.slice(1);
	const out: string[] = [];
	const start = afterOpenKey(lines);
	if (start > 0) {
		lines = lines.slice(start);
		out.push(KEY_REDACTED);
	}
	const state = { inKey: false };
	for (const l of lines) {
		const kept = keyFilter(state, l);
		if (kept !== undefined && kept.trim() !== "") out.push(clip(kept));
	}
	return out.slice(-n);
}

// A repeated group that itself contains a repeat, like (a+)+ or (\w+\s?)*: exponential backtracking.
const NESTED_QUANTIFIER = /\((?:[^()\\]|\\.)*(?:[*+]|\{\d+,\d*\})(?:[^()\\]|\\.)*\)(?:[*+]|\{\d+,)/;

/** Compile a monitor pattern; undefined means every line. Throws a readable error when invalid. */
export function compilePattern(pattern: string | undefined): RegExp | undefined {
	if (pattern === undefined || pattern === "") return undefined;
	let re: RegExp;
	try {
		re = new RegExp(pattern);
	} catch (e) {
		throw new Error(`Invalid pattern ${JSON.stringify(pattern)}: ${(e as Error).message}`);
	}
	if (NESTED_QUANTIFIER.test(pattern)) {
		throw new Error(`Pattern ${JSON.stringify(pattern)} repeats a group that itself repeats (like (a+)+), which can take exponential time. Rewrite it without the nested repeat.`);
	}
	return re;
}

const MATCHER_JS = `
const { workerData: { source, flags, flag, port } } = require("node:worker_threads");
const re = new RegExp(source, flags);
const done = new Int32Array(flag);
port.on("message", (lines) => {
	port.postMessage(lines.map((l) => re.test(l)));
	Atomics.store(done, 0, 1);
	Atomics.notify(done, 0);
});`;

/**
 * Test lines against `re` in a worker thread, waiting at most `budgetMs` per batch. Returns one
 * boolean per line, or undefined when the budget ran out (the worker is then terminated and the
 * matcher must not be used again). Any regex can backtrack for minutes on one line; this bounds it.
 */
export function lineMatcher(re: RegExp, budgetMs = MATCH_BUDGET_MS): { test(lines: string[]): boolean[] | undefined; close(): void } {
	const flag = new SharedArrayBuffer(4);
	const done = new Int32Array(flag);
	const { port1, port2 } = new MessageChannel();
	const worker = new Worker(MATCHER_JS, { eval: true, workerData: { source: re.source, flags: re.flags, flag, port: port2 }, transferList: [port2] });
	worker.on("error", () => {}); // an uncaught error in the worker must not take pi down; test() then times out
	worker.unref();
	port1.unref();
	const close = () => {
		port1.close();
		void worker.terminate();
	};
	return {
		test(lines) {
			if (!lines.length) return [];
			Atomics.store(done, 0, 0);
			port1.postMessage(lines);
			if (Atomics.wait(done, 0, 0, budgetMs) === "timed-out") {
				close();
				return undefined;
			}
			return receiveMessageOnPort(port1)?.message as boolean[] | undefined;
		},
		close,
	};
}

/** Whether any process is left in process group `pgid` (signal 0 sends nothing). */
export function groupAlive(pgid: number): boolean {
	try {
		process.kill(-pgid, 0);
		return true;
	} catch (e) {
		return (e as NodeJS.ErrnoException).code === "EPERM"; // exists, but owned by another user
	}
}

/** How many processes are in process group `pgid`, or undefined when pgrep cannot say. */
export function groupSize(pgid: number): number | undefined {
	const r = spawnSync("pgrep", ["-g", String(pgid)], { encoding: "utf8", timeout: 2000 });
	if (r.status !== 0 && r.status !== 1) return undefined;
	return r.stdout.split("\n").filter(Boolean).length;
}

/**
 * Whether a task's process group is known to be gone. Latched: once the group is empty its id may
 * be reused by an unrelated group, so a later check could wrongly say it is back.
 */
export function groupGone(t: { pid: number; ended?: number; gone?: boolean }, alive = groupAlive): boolean {
	if (!t.gone && t.ended !== undefined && !alive(t.pid)) t.gone = true;
	return !!t.gone;
}

/** Finished tasks to forget beyond the newest `keep`: never one whose group may still be alive. */
export function evictable<T extends { ended?: number; gone?: boolean }>(tasks: T[], keep: number): T[] {
	const finished = tasks.filter((t) => t.ended !== undefined && t.gone).sort((a, b) => a.ended! - b.ended!);
	return finished.slice(0, Math.max(0, finished.length - keep));
}

/** A command or prompt as one short, redacted line for the widget and the /shells picker. */
export function short(s: string, n = 48): string {
	const one = clip(s).replace(/\s+/g, " ").trim();
	return one.length > n ? `${one.slice(0, n - 1)}…` : one;
}

export interface CheckinTask {
	id: string;
	command: string;
	started: number;
	lastOutput?: number; // when its log file last changed; undefined while it is empty
}

/**
 * The notice a headless session sends after `waited` ms with no notice: what still runs, how long
 * each task has been quiet (flagged at `interval` or more), pending timers. Nothing is stopped.
 */
export function checkinText(tasks: CheckinTask[], wakes: { id: string; prompt: string; due: number }[], waited: number, now: number, interval: number): string {
	const lines = [`Background shells check-in: no notice for ${duration(waited)}. Nothing was stopped; still pending:`];
	for (const t of tasks) {
		const quiet = now - (t.lastOutput ?? t.started);
		const out = quiet >= interval ? `nothing written to its log for ${duration(quiet)}` : t.lastOutput === undefined ? "nothing written to its log yet" : `last wrote to its log ${duration(quiet)} ago`;
		lines.push(`- ${t.id} running ${duration(now - t.started)}, ${out}: \`${clip(t.command)}\``);
	}
	for (const w of wakes) lines.push(`- ${w.id} timer, wakes in ${duration(Math.max(0, w.due - now))}: ${short(w.prompt, 200)}`);
	lines.push(
		`This headless run cannot finish until every task listed stops. Stop servers, watchers and anything whose result you do not need now with shell_stop <id>, and any task that looks stuck; only wait for work you expect to finish: end your turn and the next check-in comes in ${duration(interval)} unless a notice arrives first.`,
	);
	return lines.join("\n");
}

export interface PanelRow {
	id: string; // "" for the "+N more" row
	status: string;
	label: string;
	warn?: boolean;
	// a shell's details for Deckhand's dialog (lib/rows.ts shellLines)
	command?: string;
	cwd?: string;
	started?: number;
	code?: number;
	output?: string; // its log's last lines (logTail)
}

type PanelTask = { id: string; command: string; cwd?: string; started: number; ended?: number; code?: number | null; leftover?: boolean; output?: string; watch?: { re?: RegExp; matches: number } };
const shellDetails = (t: PanelTask) => ({
	command: t.command,
	...(t.cwd ? { cwd: t.cwd } : {}),
	started: t.started,
	...(typeof t.code === "number" ? { code: t.code } : {}),
	...(t.output ? { output: t.output } : {}),
});

export const LOG_TAIL_LINES = 15; // a shell's output lines in Deckhand's dialog (lib/rows.ts PANEL_OUTPUT_LINES)
export const LOG_TAIL_BYTES = 2048; // (PANEL_OUTPUT_MAX)
export type LogTailCache = Map<string, { size: number; mtimeMs: number; text?: string }>;

/**
 * A task log's last lines for its row's dialog, redacted and key-filtered like a notice's
 * (lastLines), at most LOG_TAIL_LINES lines and LOG_TAIL_BYTES bytes. Reads at most twice that from
 * the end of the log, and only when its size or date changed since the last call (cache).
 */
export function logTail(cache: LogTailCache, file: string): string | undefined {
	let st: fs.Stats;
	try {
		st = fs.statSync(file);
	} catch {
		cache.delete(file);
		return undefined;
	}
	const prev = cache.get(file);
	if (prev && prev.size === st.size && prev.mtimeMs === st.mtimeMs) return prev.text;
	let text: string | undefined;
	if (st.isFile() && st.size > 0) {
		let fd: number | undefined;
		try {
			fd = fs.openSync(file, "r");
			const buf = Buffer.alloc(Math.min(st.size, LOG_TAIL_BYTES * 2));
			const n = fs.readSync(fd, buf, 0, buf.length, st.size - buf.length);
			const lines = lastLines(buf.subarray(0, n).toString("utf8"), LOG_TAIL_LINES, buf.length === st.size);
			while (lines.length > 1 && Buffer.byteLength(lines.join("\n"), "utf8") > LOG_TAIL_BYTES) lines.shift(); // clip keeps each line short
			text = lines.join("\n") || undefined;
		} catch {
			text = undefined;
		} finally {
			if (fd !== undefined) try { fs.closeSync(fd); } catch {}
		}
	}
	cache.set(file, { size: st.size, mtimeMs: st.mtimeMs, text });
	return text;
}
const plural = (n: number, word: string, many = `${word}s`) => `${n} ${n === 1 ? word : many}`;

/** Widget rows: running shells, finished shells with processes left in their group, pending timers. */
export function panelRows(tasks: PanelTask[], wakes: { id: string; prompt: string; due: number }[], now: number, cap = 5): PanelRow[] {
	const rows: PanelRow[] = [];
	for (const t of tasks) {
		if (t.ended !== undefined) continue;
		const w = t.watch && (t.watch.re ? ` · watching /${short(t.watch.re.source, 24)}/ · ${plural(t.watch.matches, "match", "matches")}` : ` · watching all lines · ${plural(t.watch.matches, "line")}`);
		rows.push({ id: t.id, status: duration(now - t.started) + (w || ""), label: short(t.command), ...shellDetails(t) });
	}
	for (const t of tasks) if (t.ended !== undefined && t.leftover) rows.push({ id: t.id, status: "exited, processes left in its group", label: short(t.command), warn: true, ...shellDetails(t) });
	for (const w of wakes) rows.push({ id: w.id, status: `wakes in ${duration(Math.max(0, w.due - now))}`, label: short(w.prompt) });
	return rows.length > cap ? [...rows.slice(0, cap), { id: "", status: `+${rows.length - cap} more · /shells`, label: "" }] : rows;
}

/** Footer text, e.g. "2 shells · 1 monitor · 1 timer · /shells"; undefined when nothing is active. */
export function footerText(n: { shells: number; monitors: number; timers: number; leftovers: number }): string | undefined {
	const parts = [plural(n.shells, "shell"), plural(n.monitors, "monitor"), plural(n.timers, "timer"), plural(n.leftovers, "leftover")].filter((p) => !p.startsWith("0 "));
	return parts.length ? `${parts.join(" · ")} · /shells` : undefined;
}
