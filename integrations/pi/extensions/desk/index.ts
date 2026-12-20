/**
 * Deckhand control for the Home agent: tools to read Deckhand's state and recent notifications, run
 * any Deckhand command, prompt and wait for other pi or Claude Code tabs (pi_prompt/pi_wait_idle,
 * claude_prompt/claude_wait_idle), and watch one on the user's request. Per
 * Deckhand's docs/PROTOCOL.md (§2 handshake, §3 commands, confirmation, events). Inert unless DECKHAND_SOCKET
 * and DECKHAND_CONTROL_TOKEN are set and pi runs in the interactive TUI, or in an `access: full` job run
 * (DECKHAND_JOB set, `pi --mode json`: its token's caller is that run's, docs/ATLAS.md §3.7).
 *
 * - Connects as caller `control` with DECKHAND_CONTROL_TOKEN, reconnects with backoff. A single-use
 *   env token is swapped for the hello result's `reconnect_token` (kept in memory, see envToken);
 *   the variable is removed from process.env so shell commands and children do not inherit it.
 * - After each handshake: subscribes to events, reads the pi tabs' statuses, and asks for
 *   `list_commands` (proposed; COMMANDS in commands.ts when Deckhand does not answer it) to
 *   generate desk_run's description and to see whether desk_events' `notifications_list` exists.
 * - desk_run waits for long-running commands (`finished`) and, when a command needs the user's
 *   confirmation, for the user's confirmed resend or the confirmation's disappearance.
 * - No automatic notices: other sessions' status changes never reach the agent on their own (the
 *   user sees them in Deckhand's notification bell). desk_watch arms a one-shot watch on a tab the
 *   user asked about (at most MAX_WATCHES): its first matching change (from pi.status events; a
 *   Claude tab's claude.turn and program_status (OSC 7501) events; or a
 *   fresh state after a reconnect, a dropped stream or another command event, for exits) sends one
 *   message that starts a turn, and ends the watch. desk_events reads Deckhand's notifications on
 *   demand.
 * - App tabs (a program such as a game engine drawing into a tab): app_call passes any method of
 *   the app's own through Deckhand (agents call `tab.describe` first), app_screenshot returns the
 *   frame the tab shows, app_input and app_events. No per-feature tools (see app.ts).
 * - Home's own tabs (the control hello's `tab_id`, and the bridge's tab via `deckhand:tab`) are
 *   never targeted: desk_run, desk_prompt, desk_wait and desk_watch refuse them; desk_run also refuses
 *   send_text into a pi tab or a tab waiting for the user (see refusal in state.ts).
 *
 * - Browser tabs: extensions/browser's tools go through this connection here (Home may name
 *   any session): `deckhand:control:command` {requestId, command, timeoutMs?} (the allowlisted commands only: BROWSER_COMMANDS in lib/protocol.ts, with
 *   desk_run's refusals) answered on
 *   `deckhand:control:command:reply:<requestId>` with {result} or {error}; `:cancel` {requestId},
 *   or the call's timeout, also sends Deckhand a `cancel` line for a long command's request id; `deckhand:control`
 *   says whether the connection is up.
 *
 * Never throws into pi: socket and protocol errors end the connection, which is retried.
 */

import net from "node:net";
import { Type } from "typebox";
import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";
import { adoptEnv, backoff, browserRefusal, deckhandEnv, deskSocket, CONTROL_EVENT, CONTROL_READY, envToken, heartbeat, HelloFlow, line, parse, TAB_EVENT } from "../../lib/protocol.ts";
import { appCallCommand, appEventsText, appInputEvents, appReplyText, shotFile, shotText } from "../../lib/app.ts";
import { type Cmd, COMMANDS, confirmedBy, parkedFor, parseCommands, runDescription } from "../../lib/commands.ts";
import { agentTabOf, agentTarget, type AgentKind, alreadyTrue, errorText, eventsText, exited, filterState, findTab, fires, idleCommand, idleText, type Notice, noticeFor, type On, promptCommand, promptSent, refusal, resultText, type Seen, seenFrom, seenOf, stateText, tabLabel, tabLine, WATCH_ON, watchHits, watchText } from "../../lib/state.ts";

const ENV = "DECKHAND_CONTROL_TOKEN";
const HELLO_TIMEOUT_MS = 5000;
const REQUEST_TIMEOUT_MS = 15_000; // socket round-trip timeout for synchronous replies (get_state, command ack, etc.)
const WAIT_S = 600; // default wait for long-running commands, confirmations and idle tabs
const MAX_WAIT_S = 3600;
const MAX_WATCHES = 20;
type R = Record<string, any>;
const text = (s: string) => ({ content: [{ type: "text" as const, text: s }], details: undefined });
const seconds = (s: unknown) => Math.min(MAX_WAIT_S, Math.max(1, Number(s) || WAIT_S));

export default function (pi: ExtensionAPI) {
	adoptEnv(); // DECKHAND_* out of process.env: no child process inherits them (lib/protocol.ts)
	let ctx: ExtensionContext | undefined; // set while active
	let sock: net.Socket | undefined;
	let ready = false; // handshake done on the current connection
	let closed = false;
	let attempt = 0;
	let retry: NodeJS.Timeout | undefined;
	let seq = 0;
	const replies = new Map<string, { resolve: (m: R) => void; reject: (e: Error) => void }>();
	const cancelLate = new Set<string>(); // request ids whose caller aborted before the ack (cancel on late pending reply)
	const ours = new Set<number>(); // request_ids of our pending commands
	const finished = new Map<number, (r: R) => void>(); // request_id -> waiter
	const early = new Map<number, R>(); // finished before anyone waited for it
	const listeners = new Set<(ev: R) => void>(); // command events, for confirmation waits
	const waits = new Set<(r: R) => void>(); // every wait in progress, ended when the connection closes
	let seen = new Map<number, Seen>();
	const watches = new Map<number, { on: On[]; label: string; gen: number }>(); // desk_watch: tab -> what it waits for, its label, when set
	let gen = 0; // counts watches set; a state fetched before a watch's gen is not compared with it
	const waitedOn = new Map<number, number>(); // tab -> desk_wait/desk_prompt waits in progress on it
	const endedInWait = new Set<number>(); // tabs whose watch fire() ended during such a wait, for its result
	let checking: Promise<void> | undefined; // a watch check against a fresh state in flight
	let checkAgain = false;
	let hasNotifications = false; // Deckhand listed notifications_list
	let controlTab = 0; // Home's tab, from the control hello (0: none)
	let bridgeTab = 0; // Home's tab, from its desk bridge
	const own = () => new Set([controlTab, bridgeTab].filter((t) => t > 0));
	const rechecks = new Set<() => void>(); // confirmation waits: look at the state again
	let described = ""; // desk_run's current description
	const safeEmit = (channel: string, data: unknown) => {
		if (closed) return;
		try {
			pi.events.emit(channel, data);
		} catch {}
	};

	function request(msg: R, signal?: AbortSignal, ms = REQUEST_TIMEOUT_MS, cancelOnAbort = false): Promise<R> {
		if (signal?.aborted) return Promise.reject(new Error("cancelled"));
		if (!sock || !ready || sock.destroyed) return Promise.reject(new Error("Not connected to Deckhand (it reconnects on its own; try again shortly)."));
		const id = `h${++seq}`;
		const s = sock;
		return new Promise((resolve, reject) => {
			let done = false;
			const finish = (fn: () => void) => {
				if (done) return;
				done = true;
				replies.delete(id);
				clearTimeout(timer);
				signal?.removeEventListener("abort", onAbort);
				fn();
			};
			const onAbort = () =>
				finish(() => {
					if (cancelOnAbort) cancelLate.add(id);
					reject(new Error("cancelled"));
				});
			const timer = setTimeout(() => {
				finish(() => {
					if (sock === s) s.destroy(); // stalled socket: reset so the next call gets a fresh connection
					reject(new Error(`Deckhand did not reply in ${Math.round(ms / 1000)}s (the connection was reset and will reconnect; the command may still have run — check desk_state before resending).`));
				});
			}, ms);
			replies.set(id, {
				resolve: (m) => finish(() => resolve(m)),
				reject: (e) => finish(() => reject(e)),
			});
			signal?.addEventListener("abort", onAbort, { once: true });
			s.write(line({ id, ...msg }));
		});
	}
	const command = (cmd: R, signal?: AbortSignal, ms = REQUEST_TIMEOUT_MS, cancelOnAbort = false) => request({ type: "command", command: cmd }, signal, ms, cancelOnAbort);
	async function getState(signal?: AbortSignal): Promise<any> {
		const r = (await command({ type: "get_state" }, signal)).result;
		if (!r?.ok) throw new Error(`Deckhand: ${r?.error ?? "no state"}`);
		return r.data;
	}

	/** Resolves with a result object: `setup`'s, or an error one on timeout, abort or a closed connection. */
	function wait(ms: number, signal: AbortSignal | undefined, onTimeout: string, setup: (done: (r: R) => void) => (() => void) | void): Promise<R> {
		if (signal?.aborted) return Promise.resolve({ ok: false, error: "cancelled" });
		return new Promise((resolve) => {
			let cleanup: (() => void) | void;
			const done = (r: R) => {
				if (!waits.delete(done)) return;
				clearTimeout(timer);
				signal?.removeEventListener("abort", abort);
				cleanup?.();
				resolve(r);
			};
			const abort = () => done({ ok: false, error: "cancelled" });
			const timer = setTimeout(() => done({ ok: false, error: onTimeout }), ms);
			waits.add(done);
			signal?.addEventListener("abort", abort, { once: true });
			cleanup = setup(done);
			if (!waits.has(done)) cleanup?.();
		});
	}

	/** A command's result; for a long-running one, the result of its `finished` event. */
	async function run(cmd: R, ms: number, signal?: AbortSignal, cancel = false): Promise<{ result: R; waited: boolean }> {
		const r = await command(cmd, signal, REQUEST_TIMEOUT_MS, cancel);
		const res: R = r.result ?? { ok: false, error: "no result" };
		const rid = r.request_id;
		if (!res.pending || typeof rid !== "number") return { result: res, waited: false };
		let ended = false; // Deckhand finished it (else we gave up: abort, timeout, closed connection)
		const result = await wait(ms, signal, `still running in Deckhand after ${ms / 1000}s`, (done) => {
			const end = (r: R) => ((ended = true), done(r));
			if (early.has(rid)) return end(early.get(rid)!);
			finished.set(rid, end);
		});
		finished.delete(rid);
		early.delete(rid);
		ours.delete(rid); // a late finished is dropped
		// `cancel` (desk-browser's calls): we gave up on it, so stop it in Deckhand too, fire and forget
		if (cancel && !ended) void request({ type: "cancel", request_id: rid }).catch(() => {});
		return { result, waited: true };
	}

	/**
	 * After `needs_confirmation` by the user: the user's confirmed run of the parked command, or the
	 * confirmation gone from the state (checked at the start, on the user's and Deckhand's own
	 * events, and after a `dropped` event stream).
	 */
	function confirmation(cmd: R, ms: number, signal?: AbortSignal, id?: number): Promise<R> {
		const timeout = `the user has not answered in Deckhand after ${ms / 1000}s; the confirmation stays pending there. Do not resend; check desk_state later`;
		return wait(ms, signal, timeout, (done) => {
			let parked: R = cmd; // Deckhand's own copy once seen: the fields to match
			const check = () =>
				void getState()
					.then((st) => {
						const p = parkedFor(st, cmd, id);
						if (p) parked = p;
						else done({ ok: false, outcome: "the confirmation is no longer pending in Deckhand and no confirmed run was seen (most likely cancelled); check desk_state, do not resend" });
					})
					.catch(() => {});
			const listen = (ev: R) => {
				if (confirmedBy(ev, parked, id)) return done({ ok: ev.result?.ok === true, outcome: "the user confirmed it in Deckhand", result: ev.result });
				if (ev.caller === "ui" || ev.caller === "internal") check();
			};
			listeners.add(listen);
			rechecks.add(check);
			check();
			return () => {
				listeners.delete(listen);
				rechecks.delete(check);
			};
		});
	}

	function onEvent(m: R) {
		if (m.event === "finished") {
			if (!ours.has(m.request_id)) return;
			const f = finished.get(m.request_id);
			if (f) f(m.result ?? {});
			else early.set(m.request_id, m.result ?? {});
			return;
		}
		if (m.event === "dropped") {
			// Fell behind: subscribe again, re-read statuses, and re-check confirmations whose outcome event may be lost.
			// `finished` events go to the requester whether subscribed or not, so long-running waits keep waiting.
			return void setup().then(() => rechecks.forEach((check) => check()));
		}
		if (m.event !== "command") return;
		for (const l of [...listeners]) l(m);
		const n = noticeFor(m, seen);
		const w = n && watches.get(n.tab);
		if (n && w && fires(w.on, n.kind)) return fire([n]);
		// A tab may have exited or closed: Deckhand's own events, a bridge gone, any other command.
		const type = String(m.command?.type ?? "");
		if (watches.size && ((m.caller === "internal" && type !== "program_status") || (type !== "pi.status" && type !== "claude.turn" && type !== "program_status" && !type.startsWith("panel.")))) void checkWatches();
	}

	/**
	 * End the fired watches and tell the agent in one message, which starts a turn (after the current
	 * run, if any). A run ending on a tab a desk_wait/desk_prompt call is waiting on only ends its
	 * watch: that call's result already says so.
	 */
	function fire(hits: Notice[]) {
		if (!ctx || closed) return;
		const out: { kind: Notice["kind"]; label: string }[] = [];
		for (const h of hits) {
			const w = watches.get(h.tab);
			if (!w) continue;
			watches.delete(h.tab);
			if (waitedOn.has(h.tab) && (h.kind === "finished" || h.kind === "question" || h.kind === "error")) endedInWait.add(h.tab);
			else out.push({ kind: h.kind, label: w.label });
		}
		if (!out.length) return;
		try {
			pi.sendMessage({ customType: "deckhand", content: watchText(out), display: true, details: undefined }, { triggerTurn: true, deliverAs: "followUp" });
		} catch {}
	}

	/** Compare the watched tabs with a fresh state (one check at a time; a request meanwhile runs one more). */
	function checkWatches(): Promise<void> {
		if (checking) {
			checkAgain = true;
			return checking;
		}
		checking = (async () => {
			do {
				checkAgain = false;
				const upTo = gen;
				try {
					fire(watchHits(await getState(), seen, watches, upTo));
				} catch {}
			} while (checkAgain && watches.size);
		})().finally(() => (checking = undefined));
		return checking;
	}

	async function setup() {
		try {
			await request({ type: "subscribe" });
			const upTo = gen;
			const st = await getState();
			const hits = watchHits(st, seen, watches, upTo); // changes missed while disconnected
			seen = seenFrom(st);
			fire(hits);
			const listed = (await command({ type: "list_commands" })).result;
			const list: Cmd[] = (listed?.ok && parseCommands(listed.data)) || COMMANDS;
			hasNotifications = list.some((c) => c.type === "notifications_list");
			setCommands(list);
			attempt = 0; // backoff resets only once the connection completes setup cleanly
		} catch {}
	}

	function connect() {
		retry = undefined;
		if (closed) return;
		const s = net.createConnection(deskSocket()!);
		sock = s;
		const hello = new HelloFlow(ENV, `h${++seq}`, envToken(ENV)!); // env-read-ok: ENV is DECKHAND_CONTROL_TOKEN
		let buf = "";
		let closeReason: string | undefined;
		const helloTimer = setTimeout(() => s.destroy(), HELLO_TIMEOUT_MS);
		helloTimer.unref?.();
		s.setEncoding("utf8");
		s.on("connect", () => s.write(hello.first));
		s.on("data", (chunk: string) => {
			buf += chunk;
			let nl: number;
			while ((nl = buf.indexOf("\n")) >= 0) {
				const raw = buf.slice(0, nl);
				buf = buf.slice(nl + 1);
				if (!raw.trim()) continue;
				const m = parse(raw);
				if (!m) {
					// Malformed or unexpected protocol frame: drop the socket so pending replies fail fast and reconnect.
					closeReason = "Deckhand sent a malformed protocol frame; the Deckhand core may be newer or broken (see its log).";
					if (sock === s) s.destroy();
					return;
				}
				// Deckhand revoked the env token on this hello: the flow keeps the reconnect token even if this runtime closed meanwhile.
				const step = ready ? undefined : hello.onLine(m);
				if (sock !== s || closed) continue;
				try {
					if (!ready) {
						if (!step) continue;
						if ("send" in step) {
							s.write(step.send); // the challenge hello's proof: Deckhand proved the token first
							continue;
						}
						clearTimeout(helloTimer);
						if ("fail" in step) return void s.destroy(); // wrong token or version, or not our Deckhand: retried with backoff
						controlTab = Number(step.ok.data?.tab_id) || 0;
						ready = true;
						safeEmit(CONTROL_READY, true);
						void setup();
					} else if (m.type === "result") {
						if (typeof m.id === "string" && cancelLate.delete(m.id)) {
							if (m.result?.pending && typeof m.request_id === "number") void request({ type: "cancel", request_id: m.request_id }).catch(() => {});
							continue;
						}
						if (m.result?.pending && typeof m.request_id === "number") ours.add(m.request_id);
						replies.get(m.id)?.resolve(m);
						replies.delete(m.id);
					} else if (m.type === "event") onEvent(m);
				} catch {}
			}
		});
		s.on("error", () => {}); // "close" follows
		s.on("close", () => {
			clearTimeout(helloTimer);
			if (sock !== s) return;
			sock = undefined;
			ready = false;
			safeEmit(CONTROL_READY, false);
			for (const r of [...replies.values()]) r.reject(new Error(closeReason ?? "The Deckhand connection closed before the reply; check desk_state."));
			replies.clear();
			cancelLate.clear();
			for (const done of [...waits]) done({ ok: false, error: closeReason ?? "the Deckhand connection closed before the result; check desk_state" });
			finished.clear();
			early.clear();
			ours.clear();
			if (!closed) retry = setTimeout(connect, backoff(attempt++));
		});
	}

	/** The pi or Claude tab to prompt or wait for (agentTarget), refusing Home's own tab. */
	async function agentTab(p: { tab_id?: number; session?: number }, signal?: AbortSignal): Promise<{ tab: number; kind: AgentKind }> {
		// Home's own tab first: it may not be in the state at all, and must never read as "not open"
		const mine = typeof p.tab_id === "number" ? refusal({ tab_id: p.tab_id }, undefined, own()) : undefined;
		if (mine) throw new Error(mine);
		const t = agentTarget(await getState(signal), p);
		if ("error" in t) throw new Error(t.error);
		const why = refusal({ tab_id: t.tab }, undefined, own());
		if (why) throw new Error(why);
		return t;
	}
	async function tabStatus(tab: number, signal?: AbortSignal): Promise<string> {
		try {
			const w = findTab(await getState(signal), tab);
			return w ? `${tabLine(w.tab)} (session ${w.session.id})` : `tab ${tab} is no longer open`;
		} catch (e) {
			return (e as Error).message;
		}
	}
	/** Wait until `tab` is idle; a watch on it for a finished run ends then (the result says so already). */
	async function waitIdle(tab: number, kind: AgentKind, sec: number, signal?: AbortSignal, promptId?: number): Promise<string> {
		waitedOn.set(tab, (waitedOn.get(tab) ?? 0) + 1);
		try {
			// cancel: an aborted or timed-out wait stops in Deckhand too (its waits are capped per connection)
			const { result } = await run(idleCommand(kind, tab, sec * 1000, promptId), sec * 1000 + 5000, signal, true);
			const ended = endedInWait.delete(tab) || (result.ok && watches.get(tab)?.on.includes("finished") && watches.delete(tab));
			return `${idleText(tab, result)}${ended ? " Its watch ended." : ""}\n${await tabStatus(tab, signal)}`;
		} finally {
			const n = (waitedOn.get(tab) ?? 1) - 1;
			if (n > 0) waitedOn.set(tab, n);
			else waitedOn.delete(tab);
		}
	}

	const target = {
		tab_id: Type.Optional(Type.Number({ description: "The pi or Claude tab's id (desk_state)" })),
		session: Type.Optional(Type.Number({ description: "Or an open session id: its pi (or Claude) tab" })),
	};
	const timeout_s = Type.Optional(Type.Number({ description: `Seconds to wait (default ${WAIT_S}, max ${MAX_WAIT_S})` }));

	function registerRun(desc: string) {
		described = desc;
		pi.registerTool({
			name: "desk_run",
			label: "Deckhand command",
			description: desc,
			promptSnippet: "Run any Deckhand command (projects, sessions, tabs, layout); waits for confirmations and long commands",
			promptGuidelines: [
				"Use desk_run for anything the user could do in Deckhand's window; read ids from desk_state first.",
				"When desk_run says a command needs the user's confirmation, tell the user and let them confirm in Deckhand; never resend it to get around that.",
			],
			parameters: Type.Object({
				command: Type.Object({ type: Type.String({ description: "The command type, e.g. new_chat" }) }, { additionalProperties: true, description: "{type, ...fields}" }),
				timeout_s,
			}),
			async execute(_id, p, signal, onUpdate) {
				const cmd = p.command as R;
				if (typeof cmd?.type !== "string" || !cmd.type) throw new Error("command.type is required.");
				const why = refusal(cmd, cmd.type === "send_text" ? await getState(signal) : undefined, own());
				if (why) throw new Error(why);
				const ms = seconds(p.timeout_s) * 1000;
				const { result, waited } = await heartbeat(onUpdate, `Waiting for Deckhand's ${cmd.type}`, run(cmd, ms, signal)); // a job run's: not silent (stall watchdog)
				const nc = result.needs_confirmation;
				if (result.error !== "needs_confirmation" || !nc) return text(`${waited ? "Finished: " : ""}${resultText(result)}`);
				if (nc.by === "caller")
					return text(`${JSON.stringify(result)}\nThe user lets this caller confirm this kind of command itself. Resend the same command with "confirm": "<token>" only if the user asked for exactly this; otherwise send cancel_confirmation with the token.`);
				onUpdate?.({ content: [{ type: "text", text: `Waiting for the user to confirm in Deckhand: ${nc.summary ?? cmd.type}` }], details: undefined });
				const out = await confirmation(cmd, ms, signal, typeof nc.id === "number" ? nc.id : undefined); // its id: the snapshot's and events' command is redacted
				return text(`Needed the user's confirmation in Deckhand (${nc.summary ?? cmd.type}): ${out.outcome ?? out.error}.${out.result ? ` Result: ${resultText(out.result)}` : ""}`);
			},
		});
	}
	function setCommands(list: Cmd[]) {
		const desc = runDescription(list);
		if (desc !== described && ctx && !closed) {
			try {
				registerRun(desc);
			} catch {}
		}
	}

	function registerTools() {
		pi.registerTool({
			name: "desk_state",
			label: "Deckhand state",
			description:
				"Read Deckhand's state: projects, open sessions with their tabs (pi tabs with agent status, waiting/question, blockers and panels; Claude Code tabs with turn and held texts; shell tabs), the selected project's saved pi sessions, and confirmations waiting for the user. A compact summary by default; `full: true` returns the raw JSON snapshot. Filter by `project` (id, or a piece of its name or path) and `session` (open session id).",
			promptSnippet: "Read Deckhand's projects, sessions, tabs and their status",
			promptGuidelines: ["Before acting on a Deckhand project, session or tab, read its id from desk_state; ids never change while Deckhand runs."],
			parameters: Type.Object({
				full: Type.Optional(Type.Boolean({ description: "Raw JSON snapshot instead of the summary" })),
				project: Type.Optional(Type.Union([Type.Number(), Type.String()], { description: "Project id, or a piece of its name or path" })),
				session: Type.Optional(Type.Number({ description: "Open session id" })),
			}),
			async execute(_id, p, signal) {
				const st = filterState(await getState(signal), { project: p.project, session: p.session });
				return text(stateText(st, !!p.full));
			},
		});

		registerRun(runDescription(COMMANDS));

		pi.registerTool({
			name: "desk_prompt",
			label: "Prompt a pi or Claude tab",
			description: `Send a prompt to another session in Deckhand (its pi or Claude Code tab, by tab_id or open session id), as a user message there. A Claude tab's text is held until Claude is idle and the user types nothing (the result says "held: why"). With wait: true, also wait until it is idle and return its status; otherwise return at once. Refused while pi has a dialog open. You cannot prompt your own tab.`,
			promptSnippet: "Send a prompt to another pi or Claude session in Deckhand, optionally waiting until it is idle",
			parameters: Type.Object({ ...target, text: Type.String({ description: "The prompt" }), wait: Type.Optional(Type.Boolean({ description: "Wait until it is idle" })), timeout_s }),
			async execute(_id, p, signal, onUpdate) {
				const { tab, kind } = await agentTab(p, signal);
				const go = async () => {
					const { result } = await run(promptCommand(kind, tab, p.text), 60_000, signal);
					if (!result.ok) throw new Error(`Deckhand did not deliver the prompt to tab ${tab}: ${errorText(result)}`);
					const sent = promptSent(kind, tab, result);
					const promptId = kind === "claude" ? Number(result.data?.id) || undefined : undefined;
					// a pi prompt has run once delivered: "Prompt delivered." then the wait (as before Claude tabs)
					const head = kind === "pi" ? "Prompt delivered." : sent;
					return p.wait ? `${head} ${await waitIdle(tab, kind, seconds(p.timeout_s), signal, promptId)}` : `${sent} ${await tabStatus(tab, signal)}`;
				};
				return text(await heartbeat(onUpdate, "Waiting for the session", go())); // a job run's: not silent (stall watchdog)
			},
		});

		pi.registerTool({
			name: "desk_wait",
			label: "Wait for a pi or Claude tab",
			description: "Wait until another session in Deckhand is idle (pi: no run, nothing queued, no background shells or workers; Claude: its turn ended, nothing held, the user not typing), then return its status, or say it is still busy at the timeout.",
			promptSnippet: "Wait until another pi or Claude session in Deckhand is idle",
			parameters: Type.Object({ ...target, timeout_s }),
			async execute(_id, p, signal, onUpdate) {
				const { tab, kind } = await agentTab(p, signal);
				return text(await heartbeat(onUpdate, `Waiting for tab ${tab}`, waitIdle(tab, kind, seconds(p.timeout_s), signal))); // a job run's: not silent (stall watchdog)
			},
		});

		pi.registerTool({
			name: "desk_watch",
			label: "Watch a Deckhand tab",
			description: `Only when the user asks to be told about another session: watch its tab (tab_id, or open session id) and get one message, which starts a turn, at the first matching change: "finished" (its run ended: idle, a question or an error), "needs_user" (a dialog is waiting or it asked a question), "exited" (the tab closed or its process ended). Default: all three; an error or an exit always fires. pi and Claude tabs; a shell tab can only fire on its exit. What is already true when you set it (e.g. it is idle, or already waiting for the user) is not watched: the result says so; tell the user then. The watch ends when it fires, or when a desk_wait or desk_prompt wait on that tab sees it idle. A new watch on the same tab replaces it; at most ${MAX_WATCHES} at once. cancel: true ends the watch on that tab (or all, without a target). With no target and no cancel, lists the watches. Watches end when this pi reloads or exits.`,
			promptSnippet: "Get told once when another Deckhand session finishes, needs the user or exits (only when the user asks)",
			promptGuidelines: [
				"Other sessions' status changes are not sent to you; the user sees them in Deckhand's notification bell. Use desk_watch only when the user asks to be told about a session, and desk_state or desk_events when they ask what happened.",
			],
			parameters: Type.Object({
				...target,
				on: Type.Optional(Type.Array(Type.Union(WATCH_ON.map((o) => Type.Literal(o))), { description: "What to wait for (default: all)" })),
				cancel: Type.Optional(Type.Boolean({ description: "End the watch on this tab (all watches without a target)" })),
			}),
			async execute(_id, p, signal) {
				const targeted = typeof p.tab_id === "number" || typeof p.session === "number";
				if (!targeted) {
					if (p.cancel) {
						const n = watches.size;
						watches.clear();
						return text(n ? `Ended ${n} watch${n === 1 ? "" : "es"}.` : "No watches were set.");
					}
					if (!watches.size) return text("No watches are set.");
					return text(["Watches:", ...[...watches].map(([tab, w]) => `- tab ${tab}: ${w.on.join(", ")}`)].join("\n"));
				}
				if (!own().size) throw new Error("Deckhand has not said which tab is yours yet; try again shortly.");
				let tab = p.tab_id;
				if (typeof tab !== "number") {
					tab = agentTabOf(await getState(signal), p.session!);
					if (tab === undefined) throw new Error(`Open session ${p.session} has no pi or Claude tab (desk_state lists them).`);
				}
				const mine = refusal({ tab_id: tab }, undefined, own());
				if (mine) throw new Error(mine);
				if (p.cancel) return text(watches.delete(tab) ? `Stopped watching tab ${tab}.` : `Tab ${tab} was not watched.`);
				if (!watches.has(tab) && watches.size >= MAX_WATCHES) throw new Error(`At most ${MAX_WATCHES} watches at once; cancel one first (desk_watch with no target lists them).`);
				const st = await getState(signal);
				if (exited(st, tab)) throw new Error(`Tab ${tab} is not open or not running (desk_state lists the tabs).`);
				const where = findTab(st, tab)!;
				const t = where.tab;
				const now = `Now: ${tabLine(t)} (session ${where.session.id}).`;
				const agent = t.kind === "pi" || t.kind === "claude";
				const asked: On[] = !agent ? ["exited"] : p.on?.length ? [...new Set(p.on as On[])] : [...WATCH_ON];
				const already = alreadyTrue(t, asked);
				const on = asked.filter((o) => !already.includes(o));
				const said = already.length ? `Tab ${tab} is already ${already.map((o) => (o === "finished" ? "finished (not running)" : "waiting for the user")).join(" and ")}` : "";
				if (!on.length) return text(`${said}; nothing to watch. Tell the user now. ${now}`);
				if (agent) seen.set(tab, seenOf(t)); // compare with its status from now on
				watches.set(tab, { on, label: tabLabel(st, tab), gen: ++gen });
				const shell = !agent ? " It is not a pi or Claude tab: only its exit can fire." : "";
				return text(`${said ? `${said}, so that is not watched. ` : ""}Watching tab ${tab} (${on.join(", ")}): you get one message when it happens.${shell} ${now}`);
			},
		});

		const appTab = Type.Number({ description: "The app tab's id (desk_state: tabs of kind app)" });
		/** An app command's result (waited for if long-running); refuses Home's own tabs. */
		async function appRun(cmd: R, ms: number, signal?: AbortSignal): Promise<R> {
			const why = refusal(cmd, undefined, own());
			if (why) throw new Error(why);
			const { result } = await run(cmd, ms, signal);
			return result;
		}

		pi.registerTool({
			name: "app_call",
			label: "Call an app tab",
			description:
				'Call a method of the program in a Deckhand app tab (a game engine or another app drawing into the tab). The methods are the app\'s own, not Deckhand\'s: first call method "tab.describe" to learn what it offers (its methods with their params, its events), then call those; never guess method names. `params` is a JSON object passed to the app as given. Returns the app\'s reply, or its error with a code (not_supported: no such method; timeout; tab_gone: it exited). Deckhand keeps tab.quit and tab.visible for itself. App tab ids are in desk_state; desk_run new_app_tab opens one and app_restart restarts one.',
			promptSnippet: "Call a method of the app in a Deckhand app tab (ask it with tab.describe first)",
			promptGuidelines: ['For a Deckhand app tab, call app_call with method "tab.describe" before anything else, and use only the methods it lists.'],
			parameters: Type.Object({
				tab: appTab,
				method: Type.String({ description: 'The app\'s method, e.g. "tab.describe"' }),
				params: Type.Optional(Type.Object({}, { additionalProperties: true, description: "The method's parameters (a JSON object)" })),
				timeout_s: Type.Optional(Type.Number({ description: "Seconds the app has to answer (default 10, max 600)" })),
			}),
			async execute(_id, p, signal) {
				const cmd = appCallCommand(p.tab, p.method, p.params as R | undefined, p.timeout_s);
				const ms = (cmd.timeout_ms ?? 10_000) + 5000;
				return text(appReplyText(p.tab, p.method, await appRun(cmd, ms, signal)));
			},
		});

		pi.registerTool({
			name: "app_screenshot",
			label: "Screenshot an app tab",
			description:
				"See what a Deckhand app tab shows now: a PNG of its current frame, taken by Deckhand (it works while the app is busy or stalled, and shows the last frame after it exited). `rect` {x, y, w, h} crops it, in the tab's logical px (the same coordinates as app_input and the app's boxes).",
			promptSnippet: "See the frame a Deckhand app tab shows now (optionally a crop)",
			parameters: Type.Object({
				tab: appTab,
				rect: Type.Optional(Type.Object({ x: Type.Number(), y: Type.Number(), w: Type.Number(), h: Type.Number() }, { description: "Crop, in the tab's logical px" })),
			}),
			async execute(_id, p, signal) {
				const result = await appRun({ type: "app_screenshot", tab_id: p.tab, ...(p.rect && { rect: p.rect }) }, 40_000, signal);
				if (!result.ok) return text(appReplyText(p.tab, "app_screenshot", result));
				const d = result.data ?? {};
				const about = shotText(p.tab, d);
				const shot = shotFile(p.tab, d.path);
				if ("why" in shot) return text(`${about}\n(Not attached: ${shot.why}.)`);
				const png = shot.png;
				return { content: [{ type: "text" as const, text: about }, { type: "image" as const, data: png.toString("base64"), mimeType: "image/png" }], details: undefined };
			},
		});

		pi.registerTool({
			name: "app_input",
			label: "Input to an app tab",
			description:
				'Send input to the program in a Deckhand app tab as the user\'s would go. `events` are input objects, in order: {"event":"key","action":"down"|"up","key":"w","mods":[]}, {"event":"char","text":"a"}, {"event":"mouse","action":"down"|"up","button":"left","x":120,"y":44,"clicks":1}, {"event":"move","x":121,"y":45}, {"event":"scroll","dx":0,"dy":-3,"x":120,"y":44}. Keys are sokol key names in lower case (a, 1, space, enter, left, left_shift, f6); x and y are the tab\'s logical px. A key stays down until its "up". Many apps offer their own input, time or step methods: check tab.describe (app_call).',
			promptSnippet: "Send keys, text and mouse input to a Deckhand app tab",
			parameters: Type.Object({ tab: appTab, events: Type.Array(Type.Object({ event: Type.String() }, { additionalProperties: true }), { description: "Input objects, in order" }) }),
			async execute(_id, p, signal) {
				const result = await appRun({ type: "app_input", tab_id: p.tab, events: appInputEvents(p.events) }, 10_000, signal);
				if (!result.ok) throw new Error(`Deckhand: ${result.error ?? "input not sent"}`);
				return text(`Sent ${result.data?.sent ?? p.events.length} input event(s) to tab ${p.tab}.`);
			},
		});

		pi.registerTool({
			name: "app_events",
			label: "App tab events",
			description:
				"Read the recent events a Deckhand app tab's program sent, one topic at a time (`log` for its tab.log lines; the app's tab.describe lists its other topics), oldest first. Deckhand keeps the last 500 per topic; nothing is pushed to you. Pass the returned `next` as `since` to read only newer ones.",
			promptSnippet: "Read a Deckhand app tab's recent events (its log and other topics)",
			parameters: Type.Object({
				tab: appTab,
				topic: Type.String({ description: 'The topic, e.g. "log" (tab.log)' }),
				since: Type.Optional(Type.Number({ description: "Only events after this seq (the last call's next)" })),
				limit: Type.Optional(Type.Number({ description: "At most this many (default 100)" })),
			}),
			async execute(_id, p, signal) {
				const cmd = { type: "app_events", tab_id: p.tab, topic: p.topic, ...(p.since !== undefined && { since: p.since }), ...(p.limit !== undefined && { limit: p.limit }) };
				const result = await appRun(cmd, 10_000, signal);
				if (!result.ok) throw new Error(`Deckhand: ${result.error ?? "no events"}`);
				return text(appEventsText(p.tab, p.topic, result.data));
			},
		});

		pi.registerTool({
			name: "desk_events",
			label: "Deckhand notifications",
			description: "Read Deckhand's recent notifications (the ones its bell shows: sessions finishing, waiting for the user, errors, exits), oldest first, as data. Use when the user asks what happened while they were away; desk_state shows the current status.",
			promptSnippet: "Read Deckhand's recent notifications (what happened in other sessions)",
			parameters: Type.Object({ limit: Type.Optional(Type.Number({ description: "How many of the latest to show (default 20)" })) }),
			async execute(_id, p, signal) {
				if (!hasNotifications) return text("This Deckhand does not offer notifications_list, so recent events are unavailable; desk_state shows the current status of every session.");
				const r = (await command({ type: "notifications_list" }, signal)).result;
				if (!r?.ok) throw new Error(`Deckhand: ${r?.error ?? "no notifications"}`);
				return text(eventsText(r.data, p.limit));
			},
		});
	}

	pi.on("session_start", (_e, c) => {
		// the interactive TUI (Atlas), or a job run's own connection (JSON mode; Deckhand gives one to access: full runs only)
		if ((c.mode !== "tui" && !deckhandEnv("DECKHAND_JOB")) || !deskSocket() || !envToken(ENV, true)) return; // env-read-ok: ENV is DECKHAND_CONTROL_TOKEN
		ctx = c;
		registerTools();
		connect();
	});
	pi.events.on(TAB_EVENT, (id) => void (bridgeTab = Number(id) || 0));
	// desk-browser's commands (Home names any session); a long one's finished result
	const cancels = new Map<string, AbortController>();
	pi.events.on(CONTROL_EVENT, (req: any) => {
		const requestId = String(req?.requestId ?? "");
		const answer = (o: { result: R } | { error: string }) => safeEmit(`${CONTROL_EVENT}:reply:${requestId}`, o);
		if (!requestId) return answer({ error: "a requestId is required" });
		// the allowlisted pi-extension commands only (BROWSER_COMMANDS), and never on Home's own tab (as desk_run)
		const why = browserRefusal(req?.command) ?? refusal(req.command, undefined, own());
		if (why) return answer({ error: why });
		const ac = new AbortController();
		cancels.set(requestId, ac);
		const ms = Number(req.timeoutMs) > 0 ? Number(req.timeoutMs) : 60_000;
		run(req.command, ms, ac.signal, true)
			.then(({ result }) => answer(result.error === "cancelled" && ac.signal.aborted ? { error: "cancelled" } : { result }))
			.catch((e) => answer({ error: (e as Error)?.message ?? String(e) }))
			.finally(() => cancels.delete(requestId));
	});
	pi.events.on(`${CONTROL_EVENT}:cancel`, (req: any) => cancels.get(String(req?.requestId ?? ""))?.abort());
	pi.on("session_shutdown", () => {
		if (closed || !ctx) return;
		closed = true;
		clearTimeout(retry);
		for (const ac of cancels.values()) ac.abort();
		cancels.clear();
		sock?.end();
		ctx = undefined;
	});
}
