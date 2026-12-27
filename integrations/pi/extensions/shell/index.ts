/**
 * Deckhand's optional shell extension (Settings → pi extensions; on by default). Background shells and monitors, modelled on Claude Code's background Bash,
 * Monitor and TaskStop.
 *
 * - bash_bg: start a command in its own process group; output goes to a file; a notice wakes the
 *   session when it exits (exit code, last lines, output path).
 * - monitor: run a command (or watch a bash_bg task) and send a notice for new output lines that
 *   match a pattern, batched, until it exits, is stopped, or times out.
 * - wake_later: a one-shot timer that wakes the session with a prompt (for checks no shell sees).
 * - shell_stop: kill a task's whole process group (or end only its watch, or cancel a timer).
 *   shell_list and /shells: running and recent tasks (/shells can stop one). A widget above the editor
 *   shows each active task and timer and the footer counts them, except where Deckhand draws panels
 *   (MODE_EVENT: the bundled `panels` publishes them as the Shells panel).
 * - Publishes its rows on SHELL_ROWS_EVENT (`kit:shell:rows`): the bundled
 *   `panels` makes them the Shells panel and the bridge reports them as blockers (Deckhand's reload
 *   and restart wait for them: a reload kills every task).
 * - A background-work provider for pi-subagents' `subagent_wait` (and legacy `bg_wait`; docs/extension-api.md,
 *   "Background-work provider API"): a session's running bash_bg tasks (not those under a monitor) are waitable
 *   work while a wait call is open in it, so `subagent_wait` blocks until one ends. Notices held meanwhile go
 *   into the run as one steer when the last open wait call returns, instead of waiting for agent_end.
 *   Without pi-subagents (or with another registry version) nothing changes.
 *
 * Every command goes through lib/guardrails.ts's checkCommand (the user's opt-in command rules),
 * whether or not the guardrails extension is on. Every
 * delivered line is redacted like bash output before it is cut, and private key blocks are dropped. Not registered
 * in read-only sessions (PI_KIT_READONLY=1). Tasks belong to this pi process: they are killed
 * when the session ends or reloads and do not survive a restart. Processes left in a task's
 * group after bash exits are reported and stay killable; a process that leaves its group
 * (setsid, a daemonizing server) escapes shell_stop and cleanup.
 *
 * Next to any extension with one of these tool names: pi refuses to start when
 * two extensions register one tool name while loading, so this one registers its tools at
 * session_start, and only when none of them is loaded yet. Otherwise it steps back whole (a notice
 * says so) and publishes nothing, so the Shells panel and the bridge's blockers are the other
 * shell's (`kit:shell:rows`). /shells likewise only when no other is loaded (pi
 * would name two `/shells:1` and `/shells:2`). Its widget, footer and notices use their own keys
 * (`deckhand-shell`).
 */

import { type ChildProcess, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { StringDecoder } from "node:string_decoder";
import { Type } from "typebox";
import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";
import { truncateToWidth, visibleWidth } from "@earendil-works/pi-tui";
import { cleanLine } from "../../lib/core/line.ts";
import type { Fact, TaskBeganFact } from "../../lib/core/shared/net/protocol.ts";
import { loadedCommands, loadedTools } from "../../lib/claims.ts";
import { checkCommand, redact, scratchEnv } from "../../lib/guardrails.ts";
import { COMMAND_EVENT, type CommandOutcome, MODE_EVENT, OUR_SHELL_ROWS, PANEL_ACTION_EVENT, SHELL_NOTICE_WAITS, SHELL_ROWS_EVENT } from "../../lib/protocol.ts";
import { registerOneLineMessageRenderer } from "../../lib/text.ts";
import {
	afterOpenKey,
	checkinText,
	clip,
	combineNotices,
	compilePattern,
	duration,
	evictable,
	footerText,
	groupGone,
	groupSize,
	keyFilter,
	lastLines,
	lineMatcher,
	type LogTailCache,
	logTail,
	MATCH_BUDGET_MS,
	MATCH_CAP,
	MAX_BATCH,
	noticeSummary,
	panelRows,
	splitLines,
} from "../../lib/shell.ts";

export const POLL_MS = 250; // how often a watch reads new output
export const BATCH_MS = 1000; // a watch sends at most one notice per this window
const MAX_NOTICES = 50; // per watch; then the watch ends and the task keeps running
const KEEP_FINISHED = 20;
// A headless session waiting on tasks or timers sends a check-in notice after this long with no
// notice; it never kills them on a deadline. PI_KIT_SHELL_CHECKIN_MS is for tests.
const HEADLESS_CHECKIN_MS = Math.max(500, Number(process.env.PI_KIT_SHELL_CHECKIN_MS) || 30 * 60 * 1000);
const READ_CAP = 1 << 20; // bytes a watch reads per poll; a flood is read over several polls
const BACKLOG_CAP = 8 << 20; // unread bytes beyond which a watch skips ahead to the newest output
const TAIL_BYTES = 64 << 10; // bytes of the end of the output read for the exit notice's last lines
// A task whose output file grows past this is killed. PI_KIT_SHELL_LOG_CAP (bytes) is for tests.
const LOG_CAP = Number(process.env.PI_KIT_SHELL_LOG_CAP) || 1 << 30;
const WAKE_MIN = 60;
const WAKE_MAX = 3600;
export const FAST_EXIT_MS = 1000; // bash_bg waits this long to return fast commands inline without a notice
export const MERGE_WINDOW_MS = 250; // idle notices landing within this window combine into one message
const BUSY_POLL_MS = 100; // fallback poll when held outside a run (e.g. /compact, /tree, settle)
const KEY = "deckhand-shell"; // the widget, footer status and notice type

/** pi-subagents' process-wide background-work registry (`Symbol.for`), protocol version 1. */
const BG_WORK_REGISTRY = Symbol.for("pi-subagents.background-work.v1");
const BG_WORK_VERSION = 1;
const BG_WORK_MAX_PROVIDERS = 100; // pi-subagents' cap; a full registry is left alone
/** Every shell instance in this process (one per pi session) behind one provider; see joinBackgroundWork. */
const BG_WORK_SHARED = Symbol.for("deckhand.shell.background-work.v1");
export const BG_PROVIDER = KEY;
/** Emitted when a task exits: pi-subagents' subagent_wait listens on it to re-check at once instead of on its next poll. */
export const BG_WAKE = `${KEY}:task-ended`;

const isSubagentWaitTool = (name?: string): boolean => name === "subagent_wait" || name === "bg_wait";

export interface BgWorkItem {
	id: string;
	sessionId: string;
}
type BgWorkSource = (sessionIds?: readonly string[]) => BgWorkItem[];

/**
 * Adds one session's task list to the provider "deckhand-shell" in pi-subagents' registry, and returns
 * the call that takes it out again. The registry replaces a provider by name, and one pi process (an
 * async subagent runner) hosts many sessions, each with its own copy of this extension. So every copy
 * adds its list to one shared provider here, also kept on globalThis so a reloaded module finds it.
 * The registry is made as pi-subagents makes it when it is not there yet (pi-subagents adopts it when
 * it loads later). An unknown registry version, a full one, or any error leaves it alone: nothing
 * waits on these tasks then, and the shell works as before.
 */
export function joinBackgroundWork(source: BgWorkSource): () => void {
	try {
		const g = globalThis as Record<symbol, any>;
		const shared: { sources: Set<BgWorkSource>; provider: object } = (g[BG_WORK_SHARED] ??= (() => {
			const sources = new Set<BgWorkSource>();
			const listActiveWork = (c?: { sessionIds?: readonly string[] }) =>
				[...sources].flatMap((s) => {
					try {
						return s(Array.isArray(c?.sessionIds) ? c.sessionIds : undefined);
					} catch {
						return [];
					}
				});
			return { sources, provider: { name: BG_PROVIDER, wakeChannels: [BG_WAKE], listActiveWork } };
		})());
		const reg = (g[BG_WORK_REGISTRY] ??= { version: BG_WORK_VERSION, providers: new Map() });
		if (reg?.version !== BG_WORK_VERSION || !(reg.providers instanceof Map)) return () => {};
		if (!reg.providers.has(BG_PROVIDER) && reg.providers.size >= BG_WORK_MAX_PROVIDERS) return () => {};
		shared.sources.add(source);
		reg.providers.set(BG_PROVIDER, shared.provider);
		return () => {
			shared.sources.delete(source);
			if (!shared.sources.size && reg.providers.get(BG_PROVIDER) === shared.provider) reg.providers.delete(BG_PROVIDER);
		};
	} catch {
		return () => {};
	}
}

export interface ShellOptions {
	core?: {
		current(): boolean;
		env(): NodeJS.ProcessEnv;
		running: Map<string, TaskBeganFact>;
		report(...facts: Fact[]): void;
		begin(fact: Fact): Promise<{ reply: { tasks?: { name: string; task: string }[] } | null }>;
		open(path: string, press?: number): Promise<any>;
	};
	fastExitMs?: number;
	mergeWindowMs?: number;
	pollMs?: number;
	batchMs?: number;
	setTimer?: typeof setTimeout;
	clearTimer?: typeof clearTimeout;
}

interface Watch {
	re?: RegExp;
	match?: ReturnType<typeof lineMatcher>; // tests lines against re in a worker, with a time budget
	owns: boolean; // the monitor started the command (it is killed when the watch must end)
	failed?: string; // why the watch had to end early
	pending: string[]; // at most MAX_BATCH lines; the rest are only counted
	skipped: number;
	skippedBytes: number; // output skipped because the reader fell behind
	resync: boolean; // the next lines may start inside a key block (after a skip, or attached mid-file)
	partial: boolean; // and the first of them is a partial line
	inKey: boolean; // inside a private key block: lines are dropped until its END line
	matches: number;
	notices: number;
	offset: number;
	carry: string;
	decoder: StringDecoder;
	poll: NodeJS.Timeout;
	flush?: NodeJS.Timeout;
	until?: NodeJS.Timeout;
}

interface Task {
	id: string;
	named?: string;
	command: string;
	cwd: string;
	out: string;
	child: ChildProcess;
	pid: number;
	started: number;
	ended?: number;
	code?: number | null;
	signal?: NodeJS.Signals | null;
	reason?: string; // why we killed it: "timed out after 30s", "stopped"
	quiet?: boolean; // stopped on request: no exit notice
	timer?: NodeJS.Timeout;
	cap?: NodeJS.Timeout; // checks the output file size
	reap?: NodeJS.Timeout; // after exit, until the processes left in the group are gone
	gone?: boolean; // the process group is known to be empty: never signal it again (its id may be reused)
	watch?: Watch;
	inlineResolve?: (outcome: string | undefined) => void; // set during bash_bg's short fast-exit wait
	session?: string; // the pi session that started it (getSessionId): bg_wait waits only on its own
}

/** Its tools, in the order it registers them. */
export const TOOL_NAMES = ["bash_bg", "monitor", "wake_later", "shell_stop", "shell_list"] as const;

interface Wake {
	id: string;
	named?: string;
	prompt: string;
	due: number;
	timer: NodeJS.Timeout;
}

export default function (pi: ExtensionAPI, opts: ShellOptions = {}) {
	if (process.env.PI_KIT_READONLY === "1") return;

	const core = opts.core;
	const fastExitMs = opts.fastExitMs ?? FAST_EXIT_MS;
	const mergeWindowMs = opts.mergeWindowMs ?? MERGE_WINDOW_MS;
	const pollMs = opts.pollMs ?? POLL_MS;
	const batchMs = opts.batchMs ?? BATCH_MS;
	const setTimer = opts.setTimer ?? setTimeout;
	const clearTimer = opts.clearTimer ?? clearTimeout;

	const tasks = new Map<string, Task>();
	const wakes = new Map<string, Wake>();
	let seq = 0;
	let dir: string | undefined;
	let ui: ExtensionContext["ui"] | undefined;
	let mode: ExtensionContext["mode"] | undefined;
	let lastCtx: ExtensionContext | undefined;
	let tui: { requestRender(): void } | undefined; // set while the widget is shown
	let tick: NodeJS.Timeout | undefined;
	let rows: ReturnType<typeof panelRows> = [];
	let closed = false;
	let registered = false; // its tools are registered (session_start)
	let off = ""; // why it stepped back ("" = it did not): it then publishes nothing
	let panels = false; // Deckhand draws them as its Shells panel (MODE_EVENT)
	// Notices sent with triggerTurn that have not reached the conversation yet (their message_end), by
	// content: while any is queued it will start a turn (or join the run). Appends (triggerTurn: false)
	// are not counted, so their message_end cannot hide a queued one.
	const queued: string[] = [];
	// The steer sent when the last bg_wait returned, until pi injects it (message_end). Esc clears pi's
	// queues first, so on an aborted run end it is held again and appended as any held notice.
	let steered: { batch: string[]; content: string } | undefined;
	let wake: (() => void) | undefined; // resolves the headless wait
	let inRun = false; // true between agent_start and agent_end
	let runAborted = false; // set on aborted agent_end, cleared on agent_start / settle / poll flush
	let headlessWaiting = false; // true while headless agent_end is awaiting tasks/timers
	// Open bg_wait tool calls in this session (tool_execution_start to _end); cleared at agent_start,
	// turn_end and agent_end, so a missed tool_execution_end cannot outlive its turn.
	const bgWaits = new Set<string>();
	let leaveBgWork: (() => void) | undefined;
	const held: string[] = []; // notices waiting to be sent as one combined message
	let noticeWaits = false; // as last published: a notice is held or queued (publishRows)
	let mergeTimer: NodeJS.Timeout | undefined;
	let pollTimer: NodeJS.Timeout | undefined;

	const running = () => [...tasks.values()].filter((t) => t.ended === undefined);
	const busy = () => running().length + wakes.size;

	const leftover = (t: Task) => t.ended !== undefined && !groupGone(t);
	const tails: LogTailCache = new Map(); // the listed tasks' output, for Deckhand's dialog
	const allRows = (cap?: number) => {
		const listed = [...tasks.values()].map((t) => ({ ...t, leftover: leftover(t) }));
		// its last output lines only where Deckhand shows them, read again only when its log changed
		const live = new Set<string>();
		for (const t of listed) {
			if (!panels || (t.ended !== undefined && !t.leftover)) continue;
			live.add(t.out);
			const output = logTail(tails, t.out);
			if (output) Object.assign(t, { output });
		}
		for (const f of tails.keys()) if (!live.has(f)) tails.delete(f);
		return panelRows(listed, [...wakes.values()], Date.now(), cap);
	};

	/** The rows for the panel and the bridge, and whether a notice of ours has yet to reach the agent. */
	function publishRows() {
		if (closed || off || !registered || core?.current() === false) return;
		noticeWaits = held.length > 0 || queued.length > 0;
		try {
			pi.events.emit(SHELL_ROWS_EVENT, Object.assign([...rows], { [OUR_SHELL_ROWS]: true, [SHELL_NOTICE_WAITS]: noticeWaits })); // tagged: lib/protocol.ts shellRows
		} catch {}
	}
	/** After `held` or `queued` changed: publishes only when a notice starts or stops waiting. */
	function noticesChanged() {
		if (noticeWaits !== (held.length > 0 || queued.length > 0)) publishRows();
	}

	/**
	 * Update the footer and the widget; a 1 s tick keeps them current while anything is active.
	 * Nothing before session_start has decided whether we stand: the bridge (loaded first) says
	 * MODE_EVENT during its own session_start, and our tagged rows would hide another shell's (shellRows).
	 */
	function refresh() {
		if (closed || off || !registered || core?.current() === false) return;
		rows = allRows();
		publishRows();
		const run = running();
		const elsewhere = panels;
		try {
			ui?.setStatus(KEY, elsewhere ? undefined : footerText({ shells: run.length, monitors: run.filter((t) => t.watch).length, timers: wakes.size, leftovers: [...tasks.values()].filter(leftover).length }));
			if (mode === "tui" && (!rows.length || elsewhere)) ui?.setWidget(KEY, undefined);
			else if (mode === "tui" && !tui)
				ui?.setWidget(KEY, (t, theme) => {
					tui = t;
					const line = (r: (typeof rows)[number]) =>
						r.id ? `${theme.fg("accent", r.id)}  ${theme.fg(r.warn ? "warning" : "muted", r.status)}  ${r.label}` : theme.fg("muted", r.status);
					return { render: (width: number) => rows.map((r) => truncateToWidth(` ${line(r)}`, width)), invalidate() {}, dispose: () => void (tui = undefined) };
				});
			else tui?.requestRender();
		} catch {}
		if (rows.length && !tick) tick = setInterval(refresh, 1000).unref();
		else if (!rows.length && tick) {
			clearInterval(tick);
			tick = undefined;
		}
	}

	// A notice is one line in the transcript (its first line and how many more there are); expanded,
	// pi draws it in full as before. The agent always gets the whole notice (sendMessage's content).
	registerOneLineMessageRenderer(pi as any, KEY, (content) => noticeSummary(content), { truncate: truncateToWidth, width: visibleWidth });

	pi.events.on(PANEL_ACTION_EVENT, (raw: unknown) => {
		if (closed || off || !registered || core?.current() === false) return;
		const req = raw as { press?: number; panel?: unknown; row?: unknown; action?: unknown; handled?: boolean; reply?: (res: { ok: boolean; error?: string; data?: Record<string, unknown> }) => void } | undefined;
		if (!req || req.panel !== "shells" || typeof req.reply !== "function") return;
		req.handled = true;
		const action = typeof req.action === "string" && req.action ? req.action : "default";
		if (action !== "default") return req.reply({ ok: false, error: `unsupported shells panel action: ${action}` });
		const rowId = typeof req.row === "string" ? req.row : "";
		const t = tasks.get(rowId);
		if (!t || !t.out) return req.reply({ ok: false, error: `Shell task ${rowId || "(unknown)"} is no longer available` });
		if (!fs.existsSync(t.out)) return req.reply({ ok: false, error: `Output log for ${t.id} is gone` });
		if (core) return void core.open(t.out, req.press).then(req.reply);
		const requestId = randomUUID();
		let settled = false;
		const finish = (o: CommandOutcome) => {
			if (settled) return;
			settled = true;
			clearTimer(timer);
			try {
				offReply?.();
			} catch {}
			if ("error" in o) return req.reply!({ ok: false, error: o.error });
			const res = o.result;
			if (!res?.ok) return req.reply!({ ok: false, error: String(res?.error ?? "could not open shell output log") });
			const tabId = typeof res.created_id === "number" && res.created_id > 0 ? res.created_id : 0;
			req.reply!({ ok: true, ...(tabId ? { data: { focus_tab_id: tabId } } : {}) });
		};
		const offReply = pi.events.on(`${COMMAND_EVENT}:reply:${requestId}`, (o) => finish(o as CommandOutcome));
		const timer = setTimer(() => {
			if (!closed) {
				try {
					pi.events.emit(`${COMMAND_EVENT}:cancel`, { requestId });
				} catch {}
			}
			finish({ error: "timed out opening shell output log" });
		}, 10_000);
		timer.unref?.();
		pi.events.emit(COMMAND_EVENT, { requestId, command: { type: "show_file", path: t.out }, timeoutMs: 10_000 });
	});

	function clearMergeTimer() {
		if (!mergeTimer) return;
		clearTimer(mergeTimer);
		mergeTimer = undefined;
	}

	function clearPollTimer() {
		if (!pollTimer) return;
		clearTimer(pollTimer);
		pollTimer = undefined;
	}

	function isIdleNow(): boolean {
		if (headlessWaiting) return true;
		if (inRun) return false;
		try {
			return lastCtx?.isIdle ? lastCtx.isIdle() : true;
		} catch {
			return true;
		}
	}

	function wasAborted(e: unknown): boolean {
		const msgs = Array.isArray((e as { messages?: unknown })?.messages) ? ((e as { messages: any[] }).messages) : [];
		for (let i = msgs.length - 1; i >= 0; i--) {
			if (msgs[i]?.role === "assistant") return msgs[i].stopReason === "aborted";
		}
		return false;
	}

	function schedulePoll(delayMs = BUSY_POLL_MS) {
		if (closed || pollTimer || !held.length) return;
		pollTimer = setTimer(() => {
			pollTimer = undefined;
			if (closed || !held.length) return;
			if (!isIdleNow()) {
				if (!inRun) schedulePoll();
				return;
			}
			const aborted = runAborted;
			runAborted = false;
			flushHeld({ triggerTurn: !aborted });
		}, delayMs);
		pollTimer.unref?.();
	}

	/** steer: deliver into the current run, after the tool calls in progress (when the last bg_wait returns). */
	function flushHeld(sendOpts: { triggerTurn?: boolean; steer?: boolean } = {}): void {
		clearMergeTimer();
		clearPollTimer();
		if (!held.length) return;
		const batch = held.splice(0);
		const content = redact(combineNotices(batch), true);
		const triggerTurn = sendOpts.triggerTurn ?? true;
		if (triggerTurn) queued.push(content);
		if (sendOpts.steer) steered = { batch, content };
		const rollback = () => {
			if (!closed) held.unshift(...batch); // before unqueue: a notice still waits throughout
			if (triggerTurn) unqueue(content);
			if (steered?.content === content) steered = undefined;
		};
		try {
			const res = pi.sendMessage(
				{ customType: KEY, content, display: true, details: undefined },
				triggerTurn ? { triggerTurn: true, deliverAs: sendOpts.steer ? "steer" : "followUp" } : { triggerTurn: false },
			) as unknown;
			if (res && typeof (res as PromiseLike<unknown>).then === "function") {
				Promise.resolve(res).catch(rollback);
			}
			wake?.();
		} catch {
			rollback();
		}
		noticesChanged();
	}

	function unqueue(content: string) {
		const i = queued.indexOf(content);
		if (i >= 0) queued.splice(i, 1);
		noticesChanged();
	}

	function notify(text: string) {
		// Activity owns v2 notices and wait results. Never also steer an independent copy.
		if (closed || core) return;
		held.push(text); // during a run (also while bg_wait is open) it waits for agent_end or bg_wait's return
		noticesChanged();
		if (!isIdleNow()) {
			if (!inRun) schedulePoll();
			return;
		}
		if (mergeWindowMs <= 0 || busy() === 0) {
			flushHeld();
			return;
		}
		if (!mergeTimer) {
			mergeTimer = setTimer(() => {
				mergeTimer = undefined;
				if (closed || !held.length) return;
				if (!isIdleNow()) {
					if (!inRun) schedulePoll();
					return;
				}
				flushHeld();
			}, mergeWindowMs);
		}
	}

	function killGroup(t: Task, sig: NodeJS.Signals) {
		if (groupGone(t)) return;
		try {
			process.kill(-t.pid, sig);
		} catch {}
	}

	/** Kill the task's group: SIGTERM, then SIGKILL after 2 s to whatever is left. */
	function stop(t: Task, reason: string) {
		if (groupGone(t)) return;
		if (t.ended === undefined) t.reason ??= reason;
		killGroup(t, "SIGTERM");
		setTimeout(() => killGroup(t, "SIGKILL"), 2000).unref();
	}

	function scan(w: Watch, chunk: string, final: boolean) {
		if (w.failed) return;
		const { lines, rest } = splitLines(w.carry, chunk);
		w.carry = rest.length > 65536 ? rest.slice(0, 65536) : rest; // a huge unterminated line: keep its start
		if (final && w.carry) lines.push(w.carry);
		if (w.resync && lines.length) {
			w.resync = false;
			lines.splice(0, Math.max(w.partial ? 1 : 0, afterOpenKey(lines)));
		}
		const kept: string[] = [];
		for (const line of lines) {
			const k = keyFilter(w, line);
			if (k !== undefined) kept.push(k);
		}
		let hits = kept;
		if (w.match) {
			const ok = w.match.test(kept.map((l) => l.slice(0, MATCH_CAP)));
			if (!ok) {
				w.failed = `pattern /${w.re!.source}/ took over ${MATCH_BUDGET_MS / 1000}s on one batch of lines`;
				return;
			}
			hits = kept.filter((_, i) => ok[i]);
		}
		for (const line of hits) {
			w.matches++;
			if (w.pending.length < MAX_BATCH) w.pending.push(clip(line));
			else w.skipped++;
		}
	}

	/** Read new output in READ_CAP chunks: one per poll, or all of it when final. */
	function readNew(t: Task, w: Watch, final: boolean) {
		if (t.watch !== w) return;
		try {
			const fd = fs.openSync(t.out, "r");
			try {
				const size = fs.fstatSync(fd).size;
				if (size - w.offset > BACKLOG_CAP) {
					// Fell behind: skip to the newest READ_CAP bytes (this also bounds the final drain).
					w.skippedBytes += size - READ_CAP - w.offset;
					w.offset = size - READ_CAP;
					w.carry = "";
					w.decoder = new StringDecoder("utf8");
					w.inKey = false;
					w.resync = w.partial = true;
				}
				do {
					const n = Math.min(size - w.offset, READ_CAP);
					if (n <= 0) break;
					const buf = Buffer.alloc(n);
					fs.readSync(fd, buf, 0, n, w.offset);
					w.offset += n;
					scan(w, w.decoder.write(buf), false);
				} while (final && !w.failed);
			} finally {
				fs.closeSync(fd);
			}
		} catch {}
		if (final) scan(w, w.decoder.end(), true);
		else if (w.failed) failWatch(t, w);
		else if ((w.pending.length || w.skippedBytes) && !w.flush) w.flush = setTimeout(() => flush(t), batchMs);
	}

	/** End a watch whose pattern ran out of time; a command the monitor started is stopped too. */
	function failWatch(t: Task, w: Watch) {
		const left = endWatch(t);
		core?.report({ fact: "task_output", task: t.id, matched: [cleanLine(`Monitor ended: ${w.failed}`)] });
		if (w.owns) {
			t.quiet = true;
			stop(t, "stopped: monitor pattern too slow");
		}
		notify(`Monitor ${t.id} ended: ${w.failed}. ${w.owns ? "Its command was stopped." : "The task keeps running."} Output: ${t.out}${left.length ? `\n${left.join("\n")}` : ""}`);
	}

	function flush(t: Task) {
		const w = t.watch;
		if (!w) return;
		w.flush = undefined;
		if (!w.pending.length && !w.skippedBytes) return;
		const n = w.pending.length + w.skipped;
		const lines = takePending(w, t);
		w.notices++;
		const capped = w.notices >= MAX_NOTICES;
		notify(
			`Monitor ${t.id}: ${n} new ${w.re ? "matching " : ""}line${n === 1 ? "" : "s"} from \`${clip(t.command)}\`\n${lines.join("\n")}` +
				(capped ? `\n\nNotice cap (${MAX_NOTICES}) reached: watch ended, the task keeps running.` : "") +
				`\nOutput: ${t.out}`,
		);
		if (capped) endWatch(t);
	}

	function takePending(w: Watch, t: Task): string[] {
		const lines = w.pending.splice(0);
		if (core && (lines.length || w.skippedBytes)) {
			const extra: string[] = [];
			if (w.skippedBytes) extra.push(`Skipped ${w.skippedBytes} bytes of output`);
			if (w.notices + 1 === MAX_NOTICES) extra.push("Watch ended after 50 batches; the command keeps running.");
			const keep = Math.max(0, MAX_BATCH - extra.length);
			const dropped = Math.max(0, lines.length - keep);
			const matched = [...lines.slice(0, keep).map((l) => cleanLine(l)), ...extra];
			const more = w.skipped + dropped;
			core.report({ fact: "task_output", task: t.id, matched, more_matched: more || undefined });
		}
		if (w.skipped) lines.push(`… ${w.skipped} more matching line${w.skipped === 1 ? "" : "s"} (see the output file)`);
		if (w.skippedBytes) lines.push(`… ${w.skippedBytes} bytes skipped: output came faster than the monitor reads (see the output file)`);
		w.skipped = 0;
		w.skippedBytes = 0;
		return lines;
	}

	/** Stop watching; returns lines not yet delivered. */
	function endWatch(t: Task): string[] {
		const w = t.watch;
		if (!w) return [];
		clearInterval(w.poll);
		clearTimeout(w.flush);
		clearTimeout(w.until);
		w.match?.close();
		t.watch = undefined;
		return takePending(w, t);
	}

	function atLineStart(file: string, offset: number): boolean {
		const b = Buffer.alloc(1);
		let fd: number | undefined;
		try {
			fd = fs.openSync(file, "r");
			return fs.readSync(fd, b, 0, 1, offset - 1) === 1 && b[0] === 10;
		} catch {
			return false;
		} finally {
			if (fd !== undefined) fs.closeSync(fd);
		}
	}

	function watch(t: Task, re: RegExp | undefined, timeoutSec: number | undefined, ownsTask: boolean) {
		// A command the monitor started is read from the start; an attached task from now on.
		const offset = ownsTask ? 0 : (fs.statSync(t.out, { throwIfNoEntry: false })?.size ?? 0);
		const w: Watch = {
			re,
			match: re && lineMatcher(re),
			owns: ownsTask,
			pending: [],
			skipped: 0,
			skippedBytes: 0,
			resync: offset > 0, // an attached watch may start inside a key block
			partial: offset > 0 && !atLineStart(t.out, offset),
			inKey: false,
			matches: 0,
			notices: 0,
			offset,
			carry: "",
			decoder: new StringDecoder("utf8"),
			poll: setInterval(() => readNew(t, w, false), pollMs),
		};
		t.watch = w;
		if (timeoutSec) {
			w.until = setTimeout(() => {
				if (ownsTask) return stop(t, `monitor timed out after ${timeoutSec}s`);
				readNew(t, w, true);
				const left = endWatch(t);
				core?.report({ fact: "task_output", task: t.id, matched: ["Watch timed out; the command keeps running."] });
				notify(`Monitor ${t.id} timed out after ${timeoutSec}s (${w.matches} lines matched); the task keeps running.${left.length ? `\n${left.join("\n")}` : ""}\nOutput: ${t.out}`);
			}, timeoutSec * 1000);
		}
	}

	function formatExitOutcome(t: Task, leftover: boolean, failed?: string, left: string[] = [], matched?: number): string {
		const status = t.reason ? `${t.reason} (${t.signal ?? `code ${t.code}`})` : t.signal ? `killed by ${t.signal}` : `exited with code ${t.code}`;
		let text = `Background shell ${t.id} ${status} after ${duration(t.ended! - t.started)}: \`${clip(t.command)}\`\nOutput: ${t.out}`;
		if (leftover && !t.reason) {
			const n = groupSize(t.pid);
			// On macOS pgrep can miss a process during exec. A zero count alone doesn't mean the group emptied.
			if (n !== 0 || !groupGone(t)) text += `\n${n ? `${n} process${n === 1 ? " is" : "es are"}` : "Processes are"} still running in its group; shell_stop ${t.id} kills them.`;
		}
		if (failed) text += `\nMonitor ended early: ${failed}.`;
		if (left.length) text += `\nUndelivered monitor lines:\n${left.join("\n")}`;
		if (matched !== undefined) text += `\nMonitor total: ${matched} matching line${matched === 1 ? "" : "s"}.`;
		else {
			let tail = "";
			try {
				const size = fs.statSync(t.out).size;
				const fd = fs.openSync(t.out, "r");
				const buf = Buffer.alloc(Math.min(size, TAIL_BYTES));
				fs.readSync(fd, buf, 0, buf.length, size - buf.length);
				fs.closeSync(fd);
				tail = lastLines(buf.toString("utf8"), 10, buf.length === size).join("\n");
			} catch {}
			text += tail ? `\nLast lines:\n${tail}` : "\n(no output)";
		}
		return text;
	}

	function onExit(t: Task, code: number | null, signal: NodeJS.Signals | null) {
		t.ended = Date.now();
		t.code = code;
		t.signal = signal;
		clearTimeout(t.timer);
		if (!closed) {
			try {
				pi.events.emit(BG_WAKE, { id: t.id, session: t.session });
			} catch {}
		}
		let left: string[] = [];
		let matched: number | undefined;
		let failed: string | undefined;
		if (t.watch) {
			readNew(t, t.watch, true);
			matched = t.watch.matches;
			failed = t.watch.failed;
			left = endWatch(t);
		}
		// bash has exited, but what it started in the background may still run in its group.
		const leftover = !groupGone(t);
		// Leftovers keep writing to the output file, so the log cap runs until the group is gone.
		if (leftover) {
			t.reap = setInterval(() => {
				if (groupGone(t)) {
					clearInterval(t.reap);
					clearInterval(t.cap);
					for (const old of evictable([...tasks.values()], KEEP_FINISHED)) tasks.delete(old.id);
					refresh();
				}
			}, 1000).unref();
		} else clearInterval(t.cap);
		// With a notice to send, the rows are published after it is held: the bridge must never see the
		// shell gone and no notice waiting, which reads as idle.
		if (t.quiet || t.inlineResolve) refresh();
		for (const old of evictable([...tasks.values()], KEEP_FINISHED)) tasks.delete(old.id);
		if (core) {
			core.running.delete(t.id);
			core.report({ fact: "task_ended", task: t.id, file: t.out,
				exit: signal ? { signal: os.constants.signals[signal] } : { code: code! },
				stopped: t.quiet, failed: !t.quiet && (!!t.reason || !!signal || code !== 0),
				message: t.reason && cleanLine(t.reason), warnings: [failed && cleanLine(failed), leftover ? "Processes remain in the group; stop them with bg_control." : undefined].filter(Boolean) as string[],
				output: logTail(tails, t.out) });
			refresh();
			return;
		}
		if (t.quiet) {
			if (t.inlineResolve) {
				const resolve = t.inlineResolve;
				t.inlineResolve = undefined;
				resolve(undefined);
			}
			return wake?.();
		}
		const outcome = formatExitOutcome(t, leftover, failed, left, matched);
		if (t.inlineResolve) {
			const resolve = t.inlineResolve;
			t.inlineResolve = undefined;
			resolve(outcome);
			wake?.();
			return;
		}
		notify(outcome);
		refresh();
	}

	async function start(command: string, cwdParam: string | undefined, timeoutSec: number | undefined, ctx: ExtensionContext, signal?: AbortSignal): Promise<Task> {
		lastCtx = ctx;
		ui = ctx.ui;
		mode = ctx.mode;
		const originalSession = ctx.sessionManager?.getSessionId?.();
		const blocked = await checkCommand(command, false, ctx);
		signal?.throwIfAborted();
		if (closed || core?.current() === false || originalSession !== ctx.sessionManager?.getSessionId?.()) throw new Error("The session changed while the command was checked");
		if (blocked) throw new Error(blocked);
		const cwd = path.resolve(ctx.cwd, cwdParam ?? ".");
		if (!fs.statSync(cwd, { throwIfNoEntry: false })?.isDirectory()) throw new Error(`cwd ${cwd} is not a directory`);
		dir ??= fs.mkdtempSync(path.join(os.tmpdir(), "pi-shell-"));
		let session: string | undefined;
		try {
			session = ctx.sessionManager?.getSessionId?.() || undefined;
		} catch {}
		const id = `sh${++seq}`;
		const out = path.join(dir, `${id}.log`);
		const fd = fs.openSync(out, "a", 0o600);
		let child: ChildProcess;
		try {
			child = spawn("bash", ["-c", command], { cwd, detached: true, stdio: ["ignore", fd, fd], env: { ...(core ? core.env() : process.env), ...scratchEnv(session) } }); // env-read-ok: a shell inherits pi's environment
		} finally {
			fs.closeSync(fd);
		}
		child.on("error", (e) => fs.appendFileSync(out, `\n[deckhand] ${e.message}\n`)); // before any throw: an unhandled error would crash pi
		if (child.pid === undefined) throw new Error(`could not start bash for ${id}`);
		const t: Task = { id, command, cwd, out, child, pid: child.pid, started: Date.now(), session };
		tasks.set(id, t);
		child.on("exit", (code, signal) => onExit(t, code, signal));
		if (timeoutSec) t.timer = setTimeout(() => stop(t, `timed out after ${timeoutSec}s`), timeoutSec * 1000);
		t.cap = setInterval(() => {
			if ((fs.statSync(out, { throwIfNoEntry: false })?.size ?? 0) > LOG_CAP) stop(t, `killed: output file passed ${Math.round(LOG_CAP / 2 ** 20)} MiB`);
		}, 1000).unref();
		refresh();
		return t;
	}

	function describe(t: Task): string {
		const state =
			t.ended === undefined
				? `running ${duration(Date.now() - t.started)}`
				: (t.reason ?? (t.signal ? `killed by ${t.signal}` : `exit ${t.code}`)) + (groupGone(t) ? "" : ", processes left in its group");
		const w = t.watch ? `, watching ${t.watch.re ? `/${t.watch.re.source}/` : "all lines"} (${t.watch.matches} matched)` : "";
		return `${t.id}  ${state}${w}  \`${clip(t.command)}\`  ${t.out}`;
	}

	function listText(): string {
		const all = [...tasks.values()].map(describe);
		for (const w of wakes.values()) all.push(`${w.id}  wakes in ${duration(w.due - Date.now())}: ${clip(w.prompt)}`);
		return all.length ? all.join("\n") : "No background shells or timers in this session.";
	}

	/** The stop path shared by shell_stop and the /shells picker; returns what was done. */
	async function stopTask(id: string, watchOnly?: boolean): Promise<string> {
		const wk = wakes.get(id);
		if (wk) {
			clearTimer(wk.timer);
			wakes.delete(id);
			core?.running.delete(id);
			core?.report({ fact: "task_ended", task: id, stopped: true });
			refresh();
			return `Cancelled timer ${id}.`;
		}
		const t = tasks.get(id);
		if (!t) throw new Error(`No task ${id}. Known: ${[...tasks.keys()].join(", ") || "none"}`);
		if (watchOnly) {
			if (t.watch) readNew(t, t.watch, true);
			const left = endWatch(t);
			return `Stopped watching ${t.id}; it keeps running.${left.length ? `\nUndelivered lines:\n${left.join("\n")}` : ""}`;
		}
		// End the watch first, so no monitor notice arrives after the stop.
		if (t.watch) readNew(t, t.watch, true);
		const left = endWatch(t);
		const undelivered = left.length ? `\nUndelivered monitor lines:\n${left.join("\n")}` : "";
		if (t.ended !== undefined) {
			if (groupGone(t)) return `${t.id} already finished: ${describe(t)}`;
			stop(t, "stopped");
			for (let i = 0; i < 30 && !groupGone(t); i++) await new Promise((r) => setTimeout(r, 100));
			return groupGone(t) ? `Killed the processes left in ${t.id}'s group.` : `Sent SIGTERM to the processes left in ${t.id}'s group; SIGKILL follows.`;
		}
		t.quiet = true;
		stop(t, "stopped");
		await new Promise<void>((resolve) => {
			const deadline = setTimeout(resolve, 3000);
			t.child.once("exit", () => {
				clearTimeout(deadline);
				resolve();
			});
		});
		return (t.ended !== undefined ? `Stopped ${t.id} (${t.signal ?? `code ${t.code}`}). Output: ${t.out}` : `Sent SIGTERM to ${t.id}; SIGKILL follows.`) + undelivered;
	}

	const text = (s: string) => ({ content: [{ type: "text" as const, text: s }], details: undefined });
	const timeout = Type.Optional(Type.Number({ description: "Seconds before it is killed (bash_bg) or the watch ends (monitor). Default: none.", minimum: 1 }));
	const cwd = Type.Optional(Type.String({ description: "Working directory, relative to the session's. Default: the session's." }));

	// Registered at session_start, never while loading: pi refuses to start when two extensions register
	// one tool name while loading (lib/claims.ts). Next to another extension with any of these names
	// this copy steps back whole: its tools share their tasks.
	function registerTools() {
		pi.registerTool({
			name: "bash_bg",
			label: "Background shell",
			description:
				"Run a command expected to take more than a few seconds in the background (dev servers, watchers, long builds, test suites). Use the normal shell tool for quick commands (searches, listings). Returns inline if it finishes right away; else a notice with its exit code, last lines and output path arrives on exit (do not sleep or poll; no reply needed if nothing to act on). Stop with shell_stop. If you have subagent_wait: subagent_wait({stopOnAttention: false}) blocks until the first running task ends (call it again for the next); its notice follows the result, and shell_list shows each task's exit status and output path. Use all: true only when every running task is work that will end; shell_stop servers and watchers you no longer need (a task under a monitor is never waited on). In a subagent: start long builds and test runs here, keep working, then collect them with subagent_wait before you report. Your tasks still die when your turn ends, so never end or report with tasks running: wait for them or shell_stop them.",
			promptSnippet: "Run a long command (>a few seconds) in the background; use bash for quick commands",
			promptGuidelines: [
				"Use bash_bg only for commands expected to run longer than a few seconds (servers, watchers, long builds, test suites); run quick commands (searches, file listings) with bash.",
				"A background-shell notice needs no reply when there is nothing to act on.",
			],
			parameters: Type.Object({ command: Type.String({ description: "Bash command" }), cwd, timeout }),
			async execute(_id, p, signal, _onUpdate, ctx) {
				const t = await start(p.command, p.cwd, p.timeout, ctx);
				if (fastExitMs > 0 && !signal?.aborted && t.ended === undefined) {
					const outcome = await new Promise<string | undefined>((resolve) => {
						let done = false;
						let timer: NodeJS.Timeout | undefined;
						const finish = (res: string | undefined) => {
							if (done) return;
							done = true;
							t.inlineResolve = undefined;
							clearTimer(timer);
							signal?.removeEventListener("abort", onAbort);
							resolve(res);
						};
						const onAbort = () => finish(undefined);
						t.inlineResolve = (out) => finish(out);
						signal?.addEventListener("abort", onAbort, { once: true });
						timer = setTimer(() => finish(undefined), fastExitMs);
					});
					if (outcome !== undefined) {
						return text(redact(`${outcome}\nThis command already finished; no follow-up notice will arrive.`, true));
					}
					if (t.ended !== undefined) {
						const st = t.reason ?? (t.signal ? `killed by ${t.signal}` : `code ${t.code}`);
						return text(redact(`${t.id} already finished (${st}).\nOutput: ${t.out}\nNo follow-up notice will arrive.`, true));
					}
				}
				return text(`Started ${t.id} (pid ${t.pid}) in ${t.cwd}.\nOutput: ${t.out}\nA notice arrives when it exits.`);
			},
		});

		pi.registerTool({
			name: "monitor",
			label: "Monitor",
			description:
				"Watch output and get a notice for each new line matching `pattern` (a JavaScript regex; every line if omitted), batched about once a second. Either give `command` to run and watch it (it is killed at `timeout`), or `id` of a running bash_bg task to watch its output. Ends when the command exits, on shell_stop, or at `timeout`. For \"tell me when X\" use a command that prints when X happens and exits, e.g. `until curl -sf localhost:3000; do sleep 2; done; echo ready`.",
			promptSnippet: "Get notified on each output line matching a pattern, or when a condition becomes true",
			promptGuidelines: ['For "tell me when X" or "on each error", use monitor instead of checking again yourself.'],
			parameters: Type.Object({
				command: Type.Optional(Type.String({ description: "Bash command to run and watch" })),
				id: Type.Optional(Type.String({ description: "Watch this running bash_bg task instead of starting a command" })),
				pattern: Type.Optional(Type.String({ description: "JavaScript regex; lines that match are delivered. Omit for every line." })),
				cwd,
				timeout,
			}),
			async execute(_id, p, _signal, _onUpdate, ctx) {
				if (!!p.command === !!p.id) throw new Error("Give exactly one of `command` or `id`.");
				const re = compilePattern(p.pattern);
				let t: Task | undefined;
				if (p.command) {
					t = await start(p.command, p.cwd, undefined, ctx);
				} else {
					t = tasks.get(p.id!);
					if (!t || t.ended !== undefined) throw new Error(`No running task ${p.id}. Running: ${running().map((x) => x.id).join(", ") || "none"}`);
					if (t.watch) throw new Error(`${t.id} already has a monitor. End it first with shell_stop ${t.id} watch_only, then start the new one.`);
				}
				watch(t, re, p.timeout, !!p.command);
				refresh();
				return text(`Monitoring ${t.id} for ${re ? `/${re.source}/` : "every line"}.\nOutput: ${t.out}\nMatching lines arrive as notices; stop with shell_stop.`);
			},
		});

		pi.registerTool({
			name: "wake_later",
			label: "Wake later",
			description: `Wake this session once after \`seconds\` (clamped to ${WAKE_MIN}-${WAKE_MAX}) with \`prompt\` as a notice. Only for checks no shell command can observe; when the check is a command, use monitor or bash_bg instead. Cancel with shell_stop.`,
			promptSnippet: "Wake this session once later, for checks no shell command can observe",
			parameters: Type.Object({
				seconds: Type.Number({ description: `Delay in seconds (${WAKE_MIN}-${WAKE_MAX})` }),
				prompt: Type.String({ description: "What to do when it fires; written for your future self" }),
			}),
			async execute(_id, p, _signal, _onUpdate, ctx) {
				lastCtx = ctx;
				ui = ctx.ui;
				mode = ctx.mode;
				const sec = Math.min(WAKE_MAX, Math.max(WAKE_MIN, Math.round(p.seconds)));
				const id = `wk${++seq}`;
				const timer = setTimer(() => {
					wakes.delete(id);
					refresh();
					notify(`Wake-up ${id} after ${duration(sec * 1000)}: ${p.prompt}`);
				}, sec * 1000);
				wakes.set(id, { id, prompt: p.prompt, due: Date.now() + sec * 1000, timer });
				refresh();
				return text(`Timer ${id} wakes this session in ${sec}s${sec !== p.seconds ? ` (clamped from ${p.seconds})` : ""}. Cancel with shell_stop.`);
			},
		});

		pi.registerTool({
			name: "shell_stop",
			label: "Stop shell",
			description:
				"Stop a background task: kill its whole process group (SIGTERM, then SIGKILL after 2s), including processes left in the group of a task that has exited. With watch_only, end only the monitor on it and leave the task running. A wake_later id cancels that timer.",
			promptSnippet: "Stop a background task or its monitor, or cancel a wake_later timer",
			parameters: Type.Object({
				id: Type.String({ description: "Task id (sh1) or timer id (wk2)" }),
				watch_only: Type.Optional(Type.Boolean({ description: "End only the monitor; keep the task running" })),
			}),
			async execute(_id, p) {
				return text(await stopTask(p.id, p.watch_only));
			},
		});

		pi.registerTool({
			name: "shell_list",
			label: "List shells",
			description:
				"List this session's background tasks (running and recently finished) with state (exit code once finished), watch and output path, and pending wake_later timers. After subagent_wait returns, this shows which task ended and how; read its output path for the full log.",
			promptSnippet: "List background tasks and pending wake_later timers",
			parameters: Type.Object({}),
			async execute() {
				return text(listText());
			},
		});
	}

	function registerCommand() {
		pi.registerCommand("shells", {
			description: "List background shells and monitors",
			handler: async (_args, ctx) => {
				ctx.ui.notify(listText(), "info");
				const picks = ctx.hasUI ? allRows(Infinity).map((r) => `${r.id}  ${r.status}  ${r.label}`) : [];
				if (!picks.length) return;
				const pick = await ctx.ui.select("Stop a background task? (Esc keeps them all)", picks);
				if (!pick) return;
				try {
					ctx.ui.notify(await stopTask(pick.split(" ")[0]), "info");
				} catch (e) {
					ctx.ui.notify((e as Error).message, "error");
				}
			},
		});
	}

	pi.on("session_start", (_e, ctx) => {
		lastCtx = ctx;
		inRun = false;
		runAborted = false;
		ui = ctx.ui;
		mode = ctx.mode;
		if (registered || off) return;
		if (core) {
			registered = true;
			if (!loadedCommands(pi, ["shells"]).size) registerCommand();
			return;
		}
		const taken = loadedTools(pi, TOOL_NAMES);
		if (taken.size) {
			const from = [...new Set(taken.values())].map((p) => p || "another extension").join(", ");
			off = `${[...taken.keys()].join(", ")} ${taken.size > 1 ? "are" : "is"} already loaded from ${from}`;
			try {
				if (ctx.hasUI) ctx.ui.notify(`Deckhand's shell stepped back: ${off}.`, "info");
			} catch {}
			return;
		}
		registered = true;
		registerTools();
		if (!loadedCommands(pi, ["shells"]).size) registerCommand();
		// Listed only while a bg_wait call is open in this session. Provider work is read in two places:
		// inside a bg_wait call (pi awaits tool_execution_start before the tool takes its snapshot) and by
		// pi-subagents' agent_end drain (every subagent child, and a headless parent), which is no tool
		// call. That drain waits up to 30 min for listed work and then fails the run, and would keep a
		// child that ends with a task running (a forgotten server) alive. So the end of a turn stays as
		// before: a child's tasks die with it, and a headless parent's own hold (agent_end below) waits.
		// A task under a monitor (a server, a watcher) is not work that ends: bg_wait({all:true}) skips it.
		leaveBgWork ??= joinBackgroundWork((sessionIds) =>
			closed || !bgWaits.size
				? []
				: running()
						.filter((t) => t.session && !t.watch && (!sessionIds || sessionIds.includes(t.session)))
						.map((t) => ({ id: t.id, sessionId: t.session! })),
		);
	});
	pi.events.on(MODE_EVENT, (on) => {
		panels = on === true;
		refresh();
	});
	pi.on("message_end", (e) => {
		const m = e.message as { role?: string; customType?: string; content?: unknown };
		if (m.role !== "custom" || m.customType !== KEY) return;
		const content = typeof m.content === "string" ? m.content : Array.isArray(m.content) ? m.content.map((c: any) => c?.text ?? "").join("") : "";
		unqueue(content);
		if (steered?.content === content) steered = undefined;
	});

	// Headless (print/json): pi would exit with tasks or timers pending, so wait for the next notice
	// (it starts a follow-up run) or for all of them to end. This does not keep a pi-subagents child
	// alive: pi-subagents ends a child's session shortly after its turn ends (async children run in a
	// runner process that hosts many), and its tasks die then (session_shutdown). A child collects its
	// tasks with bg_wait instead. There is no
	// deadline: after HEADLESS_CHECKIN_MS with no notice and a task still running, a check-in notice
	// lists what still runs and starts a turn, so the model can stop a stuck task. That turn's own
	// agent_end waits again. Timers alone get no check-in: they fire on their own.
	// pi's hasPendingMessages() does not count extension follow-ups, so queued notices are counted here.
	const pending = (ctx: ExtensionContext) => queued.length > 0 || ctx.hasPendingMessages();
	const lastOutput = (t: Task) => {
		try {
			const st = fs.statSync(t.out, { throwIfNoEntry: false });
			return st?.size ? st.mtimeMs : undefined;
		} catch {
			return undefined;
		}
	};
	pi.on("agent_start", (_e, ctx) => {
		lastCtx = ctx;
		inRun = true;
		runAborted = false;
		bgWaits.clear();
		clearMergeTimer();
		clearPollTimer();
	});
	pi.on("turn_end", () => {
		bgWaits.clear();
	});
	// pi awaits these before the tool runs and before its result is used.
	pi.on("tool_execution_start", (e) => {
		const ev = e as { toolName?: string; toolCallId?: string };
		if (isSubagentWaitTool(ev.toolName)) bgWaits.add(ev.toolCallId || ev.toolName!);
	});
	// The last open subagent_wait/bg_wait returned: everything held this run (tasks that ended before or during the
	// wait) goes in as ONE steer, which pi injects at the next turn start, right after the wait result.
	// pi steers one queued message per turn, so a second steer would only arrive after the model's next
	// reply (maybe its report): while one is not injected yet, notices stay held for agent_end as before.
	// Not when the run is aborting (Esc clears pi's queues, then aborts, which ends the wait): a steer then
	// would sit in pi's queue until the next prompt, besides the aborted agent_end's append of `held`.
	pi.on("tool_execution_end", (e, ctx) => {
		const ev = e as { toolName?: string; toolCallId?: string };
		if (!isSubagentWaitTool(ev.toolName) || !bgWaits.delete(ev.toolCallId || ev.toolName!)) return;
		let aborting = false;
		try {
			aborting = ctx?.signal?.aborted === true;
		} catch {}
		if (!bgWaits.size && held.length && inRun && !steered && !aborting) flushHeld({ steer: true });
	});
	pi.on("agent_settled", (e, ctx) => {
		lastCtx = ctx;
		inRun = false;
		const aborted = runAborted || (e as { aborted?: boolean })?.aborted === true;
		runAborted = false;
		clearMergeTimer();
		clearPollTimer();
		// pi settles with its queues empty: a notice still counted as queued was cleared (Esc), not delivered.
		queued.length = 0;
		noticesChanged();
		if (held.length) flushHeld({ triggerTurn: !aborted });
	});
	pi.on("session_before_tree", (_e, ctx) => {
		lastCtx = ctx;
		clearMergeTimer();
		if (held.length) schedulePoll();
	});
	pi.on("session_tree", (_e, ctx) => {
		lastCtx = ctx;
		inRun = false;
		runAborted = false;
		clearMergeTimer();
		clearPollTimer();
		if (held.length) flushHeld();
	});
	pi.on("agent_end", async (e, ctx) => {
		lastCtx = ctx;
		inRun = false;
		bgWaits.clear();
		clearMergeTimer();
		clearPollTimer();
		const lost = steered;
		steered = undefined; // a steer not injected by a normal run end stays in pi's queue
		if (wasAborted(e)) {
			// A steer not injected yet was cleared from pi's queues by Esc: hold it again, so it is
			// appended below like any notice held at an abort.
			if (lost) {
				unqueue(lost.content);
				held.unshift(...lost.batch);
			}
			// In pi 1.8.0 _agentRunAbortRequested skips agent.continue() after an aborted agent_end,
			// and flushing with triggerTurn:true on agent_settled would start a new run inside abort();
			// remember the abort so agent_settled (or the poll fallback) appends with triggerTurn:false.
			runAborted = true;
			if (held.length) schedulePoll();
			return;
		}
		runAborted = false;
		if (held.length) flushHeld();
		if (core || ctx.hasUI || pending(ctx) || (busy() === 0 && held.length === 0)) return;
		let since = Date.now();
		headlessWaiting = true;
		try {
			while (!closed && (busy() > 0 || held.length > 0) && !pending(ctx)) {
				if (busy() === 0 && held.length > 0) {
					flushHeld();
					break;
				}
				const left = since + HEADLESS_CHECKIN_MS - Date.now();
				if (left <= 0) {
					const now = Date.now();
					if (!running().length) {
						since = now;
						continue;
					}
					notify(checkinText(running().map((t) => ({ ...t, lastOutput: lastOutput(t) })), [...wakes.values()], now - since, now, HEADLESS_CHECKIN_MS));
					flushHeld();
					break;
				}
				await new Promise<void>((resolve) => {
					wake = resolve;
					setTimeout(resolve, Math.min(1000, left)).unref();
				});
				wake = undefined;
			}
		} finally {
			headlessWaiting = false;
		}
	});

	const killAll = () => {
		for (const t of tasks.values()) killGroup(t, "SIGKILL");
	};
	process.on("exit", killAll);

	pi.on("session_shutdown", async () => {
		if (closed) return;
		clearMergeTimer();
		clearPollTimer();
		if (held.length) flushHeld({ triggerTurn: false });
		closed = true;
		leaveBgWork?.();
		leaveBgWork = undefined;
		bgWaits.clear();
		steered = undefined;
		wake?.();
		for (const w of wakes.values()) {
			clearTimer(w.timer);
			core?.running.delete(w.id);
			core?.report({ fact: "task_ended", task: w.id, stopped: true });
		}
		wakes.clear();
		for (const t of tasks.values()) {
			if (t.inlineResolve) {
				const resolve = t.inlineResolve;
				t.inlineResolve = undefined;
				resolve(undefined);
			}
			if (t.watch) readNew(t, t.watch, true);
			endWatch(t);
			t.quiet = true;
			clearTimeout(t.timer);
			clearInterval(t.cap);
			clearInterval(t.reap);
			killGroup(t, "SIGTERM"); // also leftovers of finished tasks still in their group
		}
		if ([...tasks.values()].some((t) => !groupGone(t))) await new Promise((r) => setTimeout(r, 500));
		killAll();
		process.off("exit", killAll);
		if (dir) fs.rmSync(dir, { recursive: true, force: true });
		clearInterval(tick);
		try {
			ui?.setStatus(KEY, undefined);
			if (mode === "tui") ui?.setWidget(KEY, undefined);
		} catch {}
	});

	if (!core) return;
	// The process names a task once. Activity returns the public id that wait and
	// bg_control take. Local names never become a second source of completion news.
	async function execute(name: string, p: Record<string, any>, ctx: ExtensionContext, signal: AbortSignal) {
		if (closed || !core.current()) throw new Error("This session has ended");
		const find = () => [...tasks.values(), ...wakes.values()].find((t) => t.named === p.id && p.id);
		if (name === "bg_control") {
			if (p.action === "list") {
				const rows = [...tasks.values()].map((t) => `${t.named ?? "starting"}${describe(t).slice(t.id.length)}`);
				for (const w of wakes.values()) rows.push(`${w.named ?? "starting"} timer: ${clip(w.prompt)}`);
				return text(rows.join("\n") || "No background tasks.");
			}
			const task = find();
			if (p.action !== "stop" || !task) throw new Error("Give a known task id to stop.");
			return text((await stopTask(task.id, p.watch_only)).replace(task.id, p.id));
		}
		if ([p.id, p.command, p.after_ms].filter((x) => x !== undefined).length !== 1) throw new Error("Give exactly one of command, id, after_ms.");
		if (p.timeout_ms !== undefined && (!Number.isInteger(p.timeout_ms) || p.timeout_ms < 1 || p.timeout_ms > 2 ** 31 - 1)) throw new Error("timeout_ms must be 1–2147483647");
		const timeout = p.timeout_ms === undefined ? undefined : p.timeout_ms / 1000;
		const re = compilePattern(p.watch);
		if (p.id !== undefined) {
			const task = find();
			if (!task || !("child" in task) || task.ended !== undefined || task.watch) throw new Error("Choose a running, unwatched command.");
			watch(task, re, timeout, false);
			return text(`Watching ${task.named} from now on.`);
		}
		let item: Task | Wake, began: TaskBeganFact;
		if (p.after_ms !== undefined) {
			const ms = p.after_ms, prompt = p.prompt ?? "Wake up";
			if (!Number.isInteger(ms) || ms < WAKE_MIN * 1000 || ms > WAKE_MAX * 1000) throw new Error("after_ms must be 60000–3600000");
			const id = `wk${++seq}`;
			const timer = setTimer(() => {
				if (!wakes.delete(id)) return;
				core.running.delete(id);
				core.report({ fact: "task_ended", task: id, result: prompt });
				refresh();
			}, ms);
			item = { id, prompt, due: Date.now() + ms, timer };
			wakes.set(id, item);
			began = { task: id, kind: "timer", title: cleanLine(clip(prompt)), timeout_ms: ms };
		} else {
			if (typeof p.command !== "string" || !p.command.trim()) throw new Error("A command is required.");
			const t = await start(p.command, p.folder, p.watch === undefined ? timeout : undefined, ctx, signal);
			item = t;
			if (p.watch !== undefined) watch(t, re, timeout, true);
			began = { task: t.id, kind: p.detached ? "detached" : p.watch !== undefined ? "watch" : "command", title: cleanLine(clip(t.command)), command: redact(t.command, true), pid: t.pid, elsewhere: p.elsewhere, timeout_ms: p.timeout_ms };
		}
		core.running.set(item.id, began);
		refresh();
		const { reply } = await core.begin({ fact: "task_began", ...began });
		item.named = reply?.tasks?.find((it) => it.name === item.id)?.task;
		if (!item.named || signal.aborted || !core.current()) {
			await stopTask(item.id);
			throw new Error("Could not confirm the task with Deckhand; stopped it.");
		}
		return text(`Started ${item.named}.` + ("out" in item ? ` Output: ${item.out}` : ""));
	}
	return { execute };
}
