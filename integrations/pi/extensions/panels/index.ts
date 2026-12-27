/**
 * Deckhand's panel producer for pi tabs: background subagents (pi-subagents), todos (rpiv-todo) and
 * background shells and timers (the optional `shell`, or another shell extension) as Deckhand panels
 * (docs/PROTOCOL.md §5). Inert
 * outside a Deckhand pi tab (DECKHAND_SOCKET and the tab's token) and outside the interactive TUI.
 *
 * - Publishes on PANELS_EVENT (`kit:desk:panels`) once the bridge says
 *   Deckhand draws panels (MODE_EVENT true), and again whenever the data changes; the bridge
 *   coalesces what it sends Deckhand to once a second and only on change.
 * - Steps back per panel (lib/claims.ts): an extension that answers the session_start
 *   CAPS_QUERY, or later sends CAPS_CLAIM, with `panels:todos`, `panels:subagents` or `panels:shells` takes that
 *   panel over: what we published of it is cleared first (one empty panel: the bridge keeps one
 *   copy per panel name, the last one any producer published, and the claimant may publish
 *   nothing). So does any other
 *   producer that publishes the panel with rows on PANELS_EVENT (once MODE_EVENT says Deckhand
 *   draws panels); its copy has replaced ours already. An empty one
 *   (rows: []) takes nothing over, so a single empty message cannot hide a panel for good.
 * - Data: pi-subagents' event-bus status RPC, re-read when its job events fire; the task line of
 *   this session's own `subagent` calls; rpiv-todo's state on the session branch and `todo` tool
 *   results (completed todos fold into one "✓ N done" row from the next run on, and at once after a
 *   relaunch, /tree or compaction); the rows
 *   on SHELL_ROWS_EVENT (`kit:shell:rows`).
 *
 * Never throws into pi.
 */

import { randomUUID } from "node:crypto";
import fs from "node:fs";
import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";
import { CAPS_CLAIM, CAPS_QUERY, loadedTools, PANEL_CAPS, parseClaim } from "../../lib/claims.ts";
import { isSubagentChild } from "../../lib/subagent-child.ts";
import { adoptEnv, AGY_COMPACTED_EVENT, COMMAND_EVENT, type CommandOutcome, EXT_STEER_EVENT, inDesk, MODE_EVENT, PANEL_ACTION_EVENT, PANELS_EVENT, SHELL_ROWS_EVENT, shellRows } from "../../lib/protocol.ts";
import {
	type AttentionEntry,
	defaultLivePeekDir,
	pruneAttention,
	replyToSupervisorChannel,
	resolveSubagentFile,
	SUBAGENT_CONTROL_EVENT,
	type SubagentCardTarget,
	type SubagentLaunchMeta,
	SubagentStatusCache,
	subagentCardRows,
	subagentCardTasks,
	subagentCardTasksFromBranch,
	subagentLaunchMeta,
	subagentLaunchMetaFromBranch,
	subagentSessionDirs,
	sweepStaleLivePeeks,
	writeLivePeekSnapshot,
} from "../../lib/subagent-cards.ts";
import { registerOneLineMessageRenderer } from "../../lib/text.ts";
import {
	analyzeTodoBranch,
	type Data,
	deskPanels,
	formatOpenTodosBlock,
	hideCompleted,
	nextHide,
	openTodos,
	type Panel,
	resumeTodos,
	type Run,
	SUBAGENT_EVENTS,
	subagentTask,
	TODO_CONTEXT_TYPE,
	type TodoRestateReason,
	todoRestateSummary,
	type TodoState,
	todosFromBranch,
	todoView,
	trackFinished,
	trackTodos,
} from "../../lib/rows.ts";

const OURS = new Set(Object.values(PANEL_CAPS)); // the panels this producer publishes
const arr = (v: unknown) => (Array.isArray(v) ? v : []);

export default function (pi: ExtensionAPI, core?: { current(): boolean; readOnly?: boolean; open(path: string, press?: number): Promise<any> }) {
	adoptEnv(); // DECKHAND_* out of process.env: no child process inherits them (lib/protocol.ts)
	const tasks = new Map<string, string[]>(); // run id -> task line per step (plain fallback)
	const stepTasks = new Map<string, Map<string, string>>(); // run id -> stepKey -> task text (cards)
	const launchMeta = new Map<string, SubagentLaunchMeta>(); // run id -> original spawn args (Re-run)
	const collapsedGroups = new Set<string>(); // group_ids currently collapsed in the right sidebar
	const taskAt = new Map<string, number>();
	const finishedAt = new Map<string, number>(); // run id -> when first seen finished, for runs without endedAt
	const attention = new Map<string, AttentionEntry>(); // runId (or childRunId:key) -> live control-event attention
	const openLivePeeks = new Map<string, { filePath: string; runId: string; stepIndex?: number; lastAt: number }>();
	const createdPeekFiles = new Map<string, { filePath: string; runId: string }>(); // all peek files created this session (live + finished)
	let statusCache = new SubagentStatusCache();
	let subagentTargets = new Map<string, SubagentCardTarget>();
	const data: Data = { runs: [], todos: [], shells: [], tasks, stepTasks, finishedAt, attention, collapsedGroups, launchMeta };
	let view = todoView();
	let active = false; // session_start in a Deckhand pi tab, until session_shutdown
	let desk = false; // the bridge says Deckhand draws panels
	const yielded = new Set<string>(); // our panels another extension took over (a claim, or its own PANELS_EVENT with rows)
	let own: unknown; // the list we last emitted (to tell it from another producer's)
	let subTimer: NodeJS.Timeout | undefined;
	let stopRead: (() => void) | undefined;
	let again = false;
	let expiry: NodeJS.Timeout | undefined;
	let sessionCtx: ExtensionContext | undefined;
	let resumedWithOpenTodos = false;
	let treeBoundaryIdx = -1;
	let lastCompactedId: string | undefined;
	let pendingRestateBody: string | undefined;
	let betweenTurns = false; // set on turn_end carrying toolResults; cleared on turn_start / agent_end / shutdown
	let extSteerQueued = false; // set on EXT_STEER_EVENT; cleared on turn_start / agent_end / session_start / session_tree / shutdown
	let pendingAgyCompaction = false; // deferred agy compaction awaiting either pi's session_compact or next before_agent_start

	// One-line collapsed transcript rendering for `deckhand-todos`; expanded, pi draws the full list.
	registerOneLineMessageRenderer(pi as any, TODO_CONTEXT_TYPE, (content, details) => ({
		head: todoRestateSummary(content, details),
		expandable: true,
	}));

	function subagentCardsAllowed(): boolean {
		return !core?.readOnly && !isSubagentChild() && process.env.PI_KIT_READONLY !== "1";
	}

	function seedTasksFromBranch(branch: unknown[]) {
		try {
			const now = Date.now();
			for (const [id, map] of subagentCardTasksFromBranch(branch)) {
				if (!stepTasks.has(id)) {
					stepTasks.set(id, map);
					taskAt.set(id, now);
				}
			}
			for (const [id, meta] of subagentLaunchMetaFromBranch(branch)) {
				if (!launchMeta.has(id)) {
					launchMeta.set(id, meta);
					taskAt.set(id, now);
				}
			}
		} catch {}
	}

	function callSubagentRpc(method: string, params: Record<string, unknown>, onDone: (reply: { success?: boolean; data?: any; error?: { message?: string } }) => void, timeoutMs = 5000) {
		const requestId = randomUUID();
		let settled = false;
		const finish = (reply?: unknown) => {
			if (settled) return;
			settled = true;
			clearTimeout(timer);
			try {
				offRpc?.();
			} catch {}
			onDone((reply as { success?: boolean; data?: any; error?: { message?: string } } | undefined) ?? { success: false, error: { message: `Timed out waiting for subagent ${method}` } });
		};
		const offRpc = pi.events.on(`subagents:rpc:v1:reply:${requestId}`, finish);
		const timer = setTimeout(() => finish({ success: false, error: { message: `Timed out waiting for subagent ${method}` } }), timeoutMs);
		timer.unref?.();
		try {
			pi.events.emit("subagents:rpc:v1:request", { version: 1, requestId, method, params });
		} catch {
			finish({ success: false, error: { message: `Failed to emit subagent ${method} request` } });
		}
	}

	function callDeskCommand(command: Record<string, unknown>, onDone: (o: CommandOutcome) => void, timeoutMs = 5000) {
		const requestId = randomUUID();
		let settled = false;
		const finish = (o: CommandOutcome) => {
			if (settled) return;
			settled = true;
			clearTimeout(timer);
			try {
				offReply?.();
			} catch {}
			onDone(o);
		};
		const offReply = pi.events.on(`${COMMAND_EVENT}:reply:${requestId}`, (o) => finish(o as CommandOutcome));
		const timer = setTimeout(() => finish({ error: `timed out running ${String(command.type ?? "command")}` }), timeoutMs);
		timer.unref?.();
		pi.events.emit(COMMAND_EVENT, { requestId, command, timeoutMs });
	}

	function unlinkPeekRow(rowId: string) {
		const live = openLivePeeks.get(rowId);
		const created = createdPeekFiles.get(rowId);
		openLivePeeks.delete(rowId);
		createdPeekFiles.delete(rowId);
		const fp = created?.filePath ?? live?.filePath;
		if (fp) {
			try { fs.rmSync(fp, { force: true }); } catch {}
		}
	}

	function refreshOpenLivePeeks(now: number) {
		if (!active || !openLivePeeks.size) return;
		const fresh = subagentCardRows(data, now).targets;
		for (const [rowId, peek] of openLivePeeks) {
			const target = fresh.get(rowId);
			if (!target) {
				unlinkPeekRow(rowId);
				continue;
			}
			if (now - peek.lastAt < 2000) continue;
			peek.lastAt = now;
			const params: Record<string, unknown> = { id: target.runId, view: "transcript", lines: 80 };
			if (target.stepIndex !== undefined) params.index = target.stepIndex;
			callSubagentRpc("status", params, (r) => {
				if (!active || !openLivePeeks.has(rowId)) return;
				try {
					const txt = r?.success && typeof r.data?.text === "string" ? r.data.text : undefined;
					writeLivePeekSnapshot({
						peekDir: defaultLivePeekDir(),
						rowId,
						runId: target.runId,
						title: target.title,
						badge: target.badge,
						subtitle: target.subtitle,
						transcriptText: txt,
					});
				} catch {}
				if (!target.live) openLivePeeks.delete(rowId);
			}, 3000);
		}
	}

	function cleanupLivePeeks() {
		const paths = new Set<string>();
		for (const peek of openLivePeeks.values()) paths.add(peek.filePath);
		for (const peek of createdPeekFiles.values()) paths.add(peek.filePath);
		for (const fp of paths) {
			try { fs.rmSync(fp, { force: true }); } catch {}
		}
		openLivePeeks.clear();
		createdPeekFiles.clear();
	}

	function canRestateTodos(): boolean {
		if (!active) return false;
		if (isSubagentChild() || process.env.PI_KIT_READONLY === "1") return false;
		return loadedTools(pi as any, ["todo"]).size > 0;
	}

	function branchOf(ctx?: ExtensionContext): unknown[] {
		try {
			const b = (ctx ?? sessionCtx)?.sessionManager?.getBranch?.();
			return Array.isArray(b) ? b : b ? Array.from(b) : [];
		} catch {
			return [];
		}
	}

	function makeRestateMessage(reason: TodoRestateReason, block: { text: string; body: string; count: number }) {
		return {
			customType: TODO_CONTEXT_TYPE,
			content: block.text,
			display: true,
			details: { reason, count: block.count, body: block.body },
		};
	}

	function restateViaSend(reason: TodoRestateReason, ctx?: ExtensionContext, steer = false) {
		if (!canRestateTodos()) return;
		try {
			const branch = branchOf(ctx);
			const fresh = todosFromBranch(branch);
			if (fresh.tasks.length) setTodos(fresh);
			const block = formatOpenTodosBlock(data.todos, reason);
			if (!block) return;
			const analysis = analyzeTodoBranch(branch, block.body);
			if (analysis.alreadyAtTail) return;
			pendingRestateBody = block.body;
			resumedWithOpenTodos = false;
			pendingAgyCompaction = false;
			pi.sendMessage(makeRestateMessage(reason, block), steer ? { triggerTurn: true, deliverAs: "steer" } : { triggerTurn: false });
		} catch {}
	}

	function publish() {
		if (!active || !desk || core?.current() === false) return;
		try {
			scheduleExpiry();
			const now = Date.now();
			const cardsOn = subagentCardsAllowed();
			data.subagentCards = cardsOn;
			data.parentCwd = sessionCtx?.cwd;
			let targets = new Map<string, SubagentCardTarget>();
			// N7: build cards inside deskPanels' guarded section so an error never blocks shells or todos.
			const list: Panel[] = deskPanels(data, now, (t) => {
				if (!yielded.has("subagents")) targets = t;
			}).filter((p) => OURS.has(p.panel) && !yielded.has(p.panel));
			subagentTargets = targets;
			if (!list.length) return;
			own = list;
			pi.events.emit(PANELS_EVENT, list);
		} catch {}
	}

	/** Publish again when the next finished run is due to leave its panel. */
	function scheduleExpiry() {
		clearTimeout(expiry);
		const at = nextHide(data, Date.now());
		expiry = at === undefined ? undefined : setTimeout(() => ((expiry = undefined), publish()), Math.min(at - Date.now(), 15 * 60_000) + 100);
		expiry?.unref?.();
	}

	pi.events.on(CAPS_CLAIM, (c) => {
		const claim = parseClaim(c);
		const panel = claim && PANEL_CAPS[claim.capability];
		if (!panel || yielded.has(panel)) return;
		// clear what we published of it (the bridge keeps it until replaced), then leave it
		if (active && desk) {
			try {
				const title = deskPanels(data, Date.now()).find((p) => p.panel === panel)?.title ?? panel;
				own = [{ panel, title, rows: [] }];
				pi.events.emit(PANELS_EVENT, own);
			} catch {}
		}
		yielded.add(panel);
	});
	pi.events.on(PANELS_EVENT, (list) => {
		if (list === own) return;
		for (const p of arr(list)) if (OURS.has(p?.panel) && Array.isArray(p.rows) && p.rows.length) yielded.add(p.panel);
	});
	pi.events.on(MODE_EVENT, (on) => {
		desk = on === true;
		publish();
	});
	const shellSeen = { ours: false };
	pi.events.on(SHELL_ROWS_EVENT, (v) => {
		const rows = shellRows(shellSeen, v);
		if (!rows) return;
		data.shells = rows;
		data.ourShells = shellSeen.ours;
		publish();
	});
	pi.events.on(AGY_COMPACTED_EVENT, (ev: any) => {
		if (!active) return;
		if (ev?.deferred === true) {
			// pi may emit session_compact right after this turn; defer to before_agent_start so we
			// never double up when pi compacts, and still catch up if agy's smaller context window
			// kept usage below pi's own threshold.
			pendingAgyCompaction = true;
			return;
		}
		restateViaSend("compaction", sessionCtx, false);
	});
	pi.events.on(EXT_STEER_EVENT, () => {
		if (!active) return;
		extSteerQueued = true;
	});

	function readSubagents() {
		subTimer = undefined;
		if (!active) return;
		if (stopRead) return void (again = true);
		const requestId = randomUUID();
		let done = false;
		let off: (() => void) | undefined;
		const finish = (reply?: unknown) => {
			if (done) return;
			done = true;
			try {
				off?.();
			} catch {}
			clearTimeout(timeout);
			if (stopRead === finish) stopRead = undefined;
			if (!active) return;
			const r = reply as { success?: boolean; data?: { asyncSnapshot?: { runs?: unknown } } } | undefined;
			if (r?.success) {
				const now = Date.now();
				data.runs = arr(r.data?.asyncSnapshot?.runs);
				trackFinished(finishedAt, data.runs, now);
				const runIds = data.runs.map((run: Run) => run?.id).filter((id): id is string => typeof id === "string" && id.length > 0);
				data.statuses = subagentCardsAllowed() ? statusCache.sync(runIds) : undefined;
				pruneAttention(attention, data.runs, data.statuses, now);
				const liveIds = new Set(runIds);
				// Forget tasks of runs gone from the snapshot (a minute's grace: a read may predate a launch).
				for (const [id, at] of taskAt) if (!liveIds.has(id) && now - at > 60_000) tasks.delete(id), stepTasks.delete(id), launchMeta.delete(id), taskAt.delete(id);
				for (const gid of collapsedGroups) if (!liveIds.has(gid)) collapsedGroups.delete(gid);
				const freshTargets = subagentCardRows(data, now).targets;
				for (const [rowId, entry] of [...createdPeekFiles]) {
					if (!liveIds.has(entry.runId) && !freshTargets.has(rowId)) unlinkPeekRow(rowId);
				}
				refreshOpenLivePeeks(now);
			}
			publish();
			if (again && active) {
				again = false;
				subagentsChanged();
			}
		};
		const timeout = setTimeout(finish, 5000); // no pi-subagents, or it did not answer
		timeout.unref?.();
		stopRead = finish;
		try {
			off = pi.events.on(`subagents:rpc:v1:reply:${requestId}`, finish);
			pi.events.emit("subagents:rpc:v1:request", { version: 1, requestId, method: "status" });
		} catch {
			finish();
		}
	}
	// Events come in bursts: one status read per 250 ms.
	const subagentsChanged = () => {
		if (!active || subTimer) return;
		subTimer = setTimeout(readSubagents, 250);
		subTimer.unref?.();
	};
	for (const name of SUBAGENT_EVENTS) pi.events.on(name, subagentsChanged);
	pi.events.on(SUBAGENT_CONTROL_EVENT, (raw: unknown) => {
		if (!active || !subagentCardsAllowed()) return;
		const ev = (raw as { event?: { type?: unknown; reason?: unknown; runId?: unknown; index?: unknown; workflowKey?: unknown } } | undefined)?.event;
		if (!ev || typeof ev.runId !== "string" || !ev.runId) return;
		const stepKey =
			typeof ev.workflowKey === "string" && ev.workflowKey
				? ev.workflowKey
				: typeof ev.index === "number" && Number.isInteger(ev.index) && ev.index >= 0
					? `step:${ev.index}`
					: undefined;
		const key = stepKey ? `${ev.runId}:${stepKey}` : ev.runId;
		if (ev.type === "needs_attention") {
			attention.set(key, { kind: ev.reason === "supervisor_request" ? "supervisor" : "attention", at: Date.now(), seen: false });
		} else {
			attention.delete(key);
			if (!stepKey) attention.delete(ev.runId);
		}
		subagentsChanged();
	});

	pi.events.on(PANEL_ACTION_EVENT, (raw: unknown) => {
		if (core?.current() === false || !active || yielded.has("subagents") || !subagentCardsAllowed()) return;
		const req = raw as { press?: number; panel?: unknown; row?: unknown; action?: unknown; text?: unknown; handled?: boolean; reply?: (res: { ok: boolean; error?: string; data?: Record<string, unknown> }) => void } | undefined;
		if (!req || req.panel !== "subagents" || typeof req.reply !== "function") return;
		req.handled = true;
		const action = typeof req.action === "string" && req.action ? req.action : "default";
		const rowId = typeof req.row === "string" ? req.row : "";
		const actionText = typeof req.text === "string" ? req.text.trim() : "";
		// Refresh target snapshot from current state so finished runs are never acted on stale data.
		const fresh = subagentCardRows(data, Date.now()).targets;
		const target = fresh.get(rowId) ?? subagentTargets.get(rowId);
		if (!target) return req.reply({ ok: false, error: "Subagent is no longer listed" });

		// Group collapse/expand toggle (header primary click or explicit toggle-group action).
		if (action === "toggle-group" || (action === "default" && target.isGroupHeader)) {
			const gid = target.groupId ?? target.runId;
			if (collapsedGroups.has(gid)) collapsedGroups.delete(gid);
			else collapsedGroups.add(gid);
			publish();
			return req.reply({ ok: true });
		}

		if (action === "default" || action === "open") {
			const openFileTab = (filePath: string) => {
				if (core) return void core.open(filePath, req.press).then(req.reply);
				callDeskCommand({ type: "show_file", path: filePath }, (o) => {
					if ("error" in o) return req.reply!({ ok: false, error: o.error });
					const res = o.result;
					if (!res?.ok) return req.reply!({ ok: false, error: String(res?.error ?? "could not open subagent file") });
					const tabId = typeof res.created_id === "number" && res.created_id > 0 ? res.created_id : undefined;
					req.reply!({ ok: true, ...(tabId ? { data: { focus_tab_id: tabId } } : {}) });
				});
			};
			const file = resolveSubagentFile(target, statusCache.root, statusCache.sessionsDirs);
			if (file.path) return openFileTab(file.path);
			// Security containment: never bypass an "outside" path refusal with a live-peek fallback.
			if (file.outside) return req.reply({ ok: false, error: file.error ?? "Subagent file path is outside the allowed directory" });
			// Live-peek fallback: query pi-subagents status transcript RPC and open an ephemeral markdown snapshot.
			const params: Record<string, unknown> = { id: target.runId, view: "transcript", lines: 80 };
			if (target.stepIndex !== undefined) params.index = target.stepIndex;
			callSubagentRpc("status", params, (r) => {
				const transcriptText = r?.success && typeof r.data?.text === "string" ? r.data.text : undefined;
				if (!r?.success && !target.live) {
					return req.reply!({ ok: false, error: file.error ?? r?.error?.message ?? "No output file available" });
				}
				try {
					const peekDir = defaultLivePeekDir();
					sweepStaleLivePeeks(peekDir);
					const peekPath = writeLivePeekSnapshot({
						peekDir,
						rowId: target.rowId,
						runId: target.runId,
						title: target.title,
						badge: target.badge,
						subtitle: target.subtitle,
						transcriptText,
					});
					createdPeekFiles.set(target.rowId, { filePath: peekPath, runId: target.runId });
					if (target.live) {
						openLivePeeks.set(target.rowId, { filePath: peekPath, runId: target.runId, stepIndex: target.stepIndex, lastAt: Date.now() });
					}
					openFileTab(peekPath);
				} catch {
					req.reply!({ ok: false, error: file.error ?? "Could not write live subagent peek snapshot" });
				}
			});
			return;
		}

		if (action === "steer") {
			const liveTarget = fresh.get(rowId);
			if (!liveTarget || !liveTarget.live) return req.reply({ ok: false, error: "Subagent already finished" });
			if (!liveTarget.canSteer) return req.reply({ ok: false, error: "Steer is not supported for this subagent" });
			if (!actionText) return req.reply({ ok: false, error: "Steer message cannot be empty" });
			const params: Record<string, unknown> = { id: liveTarget.runId, message: actionText };
			if (liveTarget.stepIndex !== undefined && liveTarget.isMultiStep) params.index = liveTarget.stepIndex;
			callSubagentRpc("steer", params, (r) => {
				if (r?.success) {
					subagentsChanged();
					return req.reply!({ ok: true });
				}
				req.reply!({ ok: false, error: r?.error?.message || "Subagent steer failed" });
			});
			return;
		}

		if (action === "reply") {
			const liveTarget = fresh.get(rowId);
			if (!liveTarget || !liveTarget.live) return req.reply({ ok: false, error: "Subagent already finished" });
			if (!actionText) return req.reply({ ok: false, error: "Reply message cannot be empty" });
			const ch = replyToSupervisorChannel({
				asyncRoot: statusCache.root,
				runId: liveTarget.runId,
				childRunId: liveTarget.childRunId,
				agent: liveTarget.agent,
				childIndex: liveTarget.stepIndex,
				message: actionText,
			});
			if (ch.found) {
				if (!ch.ok) return req.reply({ ok: false, error: ch.error || "Failed to send supervisor reply" });
				for (const k of [...attention.keys()]) if (k === liveTarget.runId || k.startsWith(`${liveTarget.runId}:`)) attention.delete(k);
				subagentsChanged();
				return req.reply({ ok: true });
			}
			// Fallback when no pending file request exists: deliver via RPC steer.
			const params: Record<string, unknown> = { id: liveTarget.runId, message: actionText };
			if (liveTarget.stepIndex !== undefined && liveTarget.isMultiStep) params.index = liveTarget.stepIndex;
			callSubagentRpc("steer", params, (r) => {
				if (r?.success) {
					for (const k of [...attention.keys()]) if (k === liveTarget.runId || k.startsWith(`${liveTarget.runId}:`)) attention.delete(k);
					subagentsChanged();
					return req.reply!({ ok: true });
				}
				req.reply!({ ok: false, error: r?.error?.message || "Failed to reply to subagent" });
			});
			return;
		}

		if (action === "resume") {
			const curTarget = fresh.get(rowId) ?? target;
			if (!curTarget.canResume) return req.reply({ ok: false, error: "Resume is not supported for this subagent" });
			if (!actionText) return req.reply({ ok: false, error: "Follow-up message cannot be empty" });
			const params: Record<string, unknown> = { id: curTarget.runId, message: actionText };
			if (curTarget.stepIndex !== undefined && curTarget.isMultiStep) params.index = curTarget.stepIndex;
			callSubagentRpc("resume", params, (r) => {
				if (r?.success) {
					subagentsChanged();
					return req.reply!({ ok: true });
				}
				req.reply!({ ok: false, error: r?.error?.message || "Subagent resume failed" });
			});
			return;
		}

		if (action === "rerun") {
			const curTarget = fresh.get(rowId) ?? target;
			const meta = curTarget.rerun;
			if (!meta || !meta.agent || !meta.task) return req.reply({ ok: false, error: "Original task metadata is unavailable for re-run" });
			const params: Record<string, unknown> = {
				agent: meta.agent,
				task: meta.task,
				async: true,
				...(meta.cwd ? { cwd: meta.cwd } : {}),
				...(meta.model ? { model: meta.model } : {}),
				...(meta.thinking ? { thinking: meta.thinking } : {}),
				...(meta.output !== undefined ? { output: meta.output } : {}),
				...(meta.skills !== undefined ? { skills: meta.skills } : {}),
			};
			callSubagentRpc("spawn", params, (r) => {
				if (r?.success) {
					subagentsChanged();
					return req.reply!({ ok: true });
				}
				req.reply!({ ok: false, error: r?.error?.message || "Subagent re-run failed" });
			});
			return;
		}

		if (action === "open-diff") {
			const curTarget = fresh.get(rowId) ?? target;
			if (!curTarget.worktreeCwd) return req.reply({ ok: false, error: "No worktree directory recorded for this subagent" });
			callDeskCommand({ type: "changes_open", path: curTarget.worktreeCwd }, (o) => {
				if ("error" in o) return req.reply!({ ok: false, error: o.error });
				const res = o.result;
				if (!res?.ok) return req.reply!({ ok: false, error: String(res?.error ?? "could not open changes for worktree") });
				req.reply!({ ok: true });
			});
			return;
		}

		if (action === "interrupt" || action === "stop-run") {
			const liveTarget = fresh.get(rowId);
			if (!liveTarget || !liveTarget.live) return req.reply({ ok: false, error: "Subagent already finished" });
			if (liveTarget.controlAction !== action) return req.reply({ ok: false, error: `Action "${action}" is not supported for this subagent` });
			const method = action === "interrupt" ? "interrupt" : "stop";
			callSubagentRpc(method, { id: liveTarget.runId }, (r) => {
				if (r?.success) {
					subagentsChanged();
					return req.reply!({ ok: true });
				}
				req.reply!({ ok: false, error: r?.error?.message || `Subagent ${method} failed` });
			});
			return;
		}

		req.reply({ ok: false, error: `Unsupported subagents panel action: ${action}` });
	});

	/**
	 * New todos. A `reset` (new session, /tree) starts a fresh view: todos already completed count as
	 * done in earlier runs and fold into one row; a "compact" reset keeps this run's ticks listed.
	 */
	function setTodos(s: TodoState, reset?: "start" | "compact") {
		if (reset) view = resumeTodos(s.tasks, s.nextId, reset === "compact" ? view.pending : undefined);
		else trackTodos(view, s.tasks, s.nextId);
		data.todos = s.tasks;
		data.hiddenTodos = view.hidden;
	}

	pi.on("session_start", (_e, ctx) => {
		if (ctx.mode !== "tui" || !(core?.current() ?? inDesk())) return;
		active = true;
		sessionCtx = ctx;
		const sm = ctx.sessionManager as { getSessionDir?: () => string; getSessionFile?: () => string | undefined } | undefined;
		statusCache = new SubagentStatusCache(undefined, undefined, subagentSessionDirs(sm?.getSessionDir?.(), sm?.getSessionFile?.()));
		attention.clear();
		subagentTargets.clear();
		collapsedGroups.clear();
		launchMeta.clear();
		cleanupLivePeeks();
		sweepStaleLivePeeks(defaultLivePeekDir());
		treeBoundaryIdx = -1;
		lastCompactedId = undefined;
		pendingRestateBody = undefined;
		betweenTurns = false;
		extSteerQueued = false;
		pendingAgyCompaction = false;
		const startBranch = branchOf(ctx);
		try {
			setTodos(todosFromBranch(startBranch), "start");
		} catch {}
		seedTasksFromBranch(startBranch);
		resumedWithOpenTodos = openTodos(data.todos).length > 0;
		pi.events.emit(CAPS_QUERY, { from: "deckhand", capabilities: Object.keys(PANEL_CAPS) });
		subagentsChanged();
	});
	const replayTodos = (reset?: "start" | "compact") => (_e: unknown, ctx: ExtensionContext) => {
		if (!active) return;
		sessionCtx = ctx;
		try {
			setTodos(todosFromBranch(ctx.sessionManager.getBranch()), reset);
		} catch {}
		publish();
	};
	pi.on("session_tree", (e, ctx) => {
		if (!active) return;
		sessionCtx = ctx;
		pendingRestateBody = undefined;
		lastCompactedId = undefined;
		resumedWithOpenTodos = false;
		betweenTurns = false;
		extSteerQueued = false;
		pendingAgyCompaction = false;
		const branch = branchOf(ctx);
		treeBoundaryIdx = branch.length - 1;
		try {
			setTodos(todosFromBranch(branch), "start");
		} catch {}
		seedTasksFromBranch(branch);
		publish();
	});
	pi.on("session_compact", (e, ctx) => {
		if (!active) return;
		sessionCtx = ctx;
		pendingAgyCompaction = false;
		const branch = branchOf(ctx);
		try {
			setTodos(todosFromBranch(branch), "compact");
		} catch {}
		publish();
		if (!canRestateTodos()) return;
		try {
			const compactId = typeof (e as any)?.compactionEntry?.id === "string" ? (e as any).compactionEntry.id : undefined;
			if (compactId && compactId === lastCompactedId) return;
			const block = formatOpenTodosBlock(data.todos, "compaction");
			if (!block) return;
			const analysis = analyzeTodoBranch(branch, block.body);
			if (analysis.alreadyAtTail) return;
			lastCompactedId = compactId;
			pendingRestateBody = block.body;
			resumedWithOpenTodos = false;
			// In pi 1.8.0: `ctx.hasPendingMessages()` is `pendingMessageCount > 0`
			// (`_steeringMessages.length + _followUpMessages.length`, agent-session.js:2095-2097, 2966),
			// counting queued user steering and follow-up messages (not `_pendingCustomMessages` or
			// extension custom-message steers sent via `agent.steer`). User steers stay counted until
			// `message_start` (agent-session.js:803-819), after `prepareNextTurn` (agent-loop.js:98).
			// Use `deliverAs: "steer"` ONLY when `willRetry === true` (overflow recovery) or when
			// compaction runs between turns of a live tool loop (`betweenTurns`, set at `turn_end` with
			// toolResults and cleared at `turn_start`/`agent_end`) AND neither `extSteerQueued` nor
			// `hasPendingMessages()` is true. Everywhere else use `{ triggerTurn: false }` so the
			// restatement never starts an unrequested call.
			const reason = (e as any)?.reason;
			const useSteer =
				reason !== "manual" &&
				((e as any)?.willRetry === true || (betweenTurns && !extSteerQueued && ctx.hasPendingMessages?.() !== true));
			pi.sendMessage(
				makeRestateMessage("compaction", block),
				useSteer ? { triggerTurn: true, deliverAs: "steer" } : { triggerTurn: false },
			);
		} catch {}
	});
	pi.on("before_agent_start", (_e, ctx) => {
		if (!canRestateTodos()) return;
		sessionCtx = ctx;
		try {
			const branch = branchOf(ctx);
			const fresh = todosFromBranch(branch);
			if (fresh.tasks.length) setTodos(fresh);
			const probe = formatOpenTodosBlock(data.todos, "resume");
			if (!probe) {
				resumedWithOpenTodos = false;
				pendingAgyCompaction = false;
				return;
			}
			// Guard against pre-prompt compaction inside _prepareRun whose sendMessage(triggerTurn: false)
			// is queued in _pendingCustomMessages and has not flushed to getBranch() yet.
			if (pendingRestateBody === probe.body) {
				pendingAgyCompaction = false;
				return;
			}
			const analysis = analyzeTodoBranch(branch, probe.body, {
				treeBoundaryIdx,
				resumed: resumedWithOpenTodos,
				compacted: pendingAgyCompaction,
			});
			pendingAgyCompaction = false;
			if (!analysis.reason) return;
			const block = formatOpenTodosBlock(data.todos, analysis.reason);
			if (!block) return;
			resumedWithOpenTodos = false;
			treeBoundaryIdx = -1;
			return { message: makeRestateMessage(analysis.reason, block) };
		} catch {}
	});
	pi.on("turn_start", () => {
		betweenTurns = false;
		extSteerQueued = false;
	});
	pi.on("turn_end", (e, ctx) => {
		pendingRestateBody = undefined;
		betweenTurns = active && Array.isArray((e as any)?.toolResults) && (e as any).toolResults.length > 0;
		replayTodos()(e, ctx);
	}); // todo changes made through another tool (codemode) leave no todo tool_result
	pi.on("agent_start", () => {
		if (!active) return;
		betweenTurns = false;
		hideCompleted(view); // todos completed in earlier runs stop being listed
		publish();
	});
	pi.on("agent_end", () => {
		betweenTurns = false;
		extSteerQueued = false;
	});
	pi.on("tool_result", (e) => {
		if (!active) return;
		if (e.toolName === "subagent" && !e.isError) {
			const now = Date.now();
			const t = subagentTask(e.input, e.details);
			const ct = subagentCardTasks(e.input, e.details);
			const lm = subagentLaunchMeta(e.input, e.details);
			if (t) tasks.set(t[0], t[1]), taskAt.set(t[0], now);
			if (ct) stepTasks.set(ct[0], ct[1]), taskAt.set(ct[0], now);
			if (lm) launchMeta.set(lm[0], lm[1]), taskAt.set(lm[0], now);
			if (t || ct || lm) subagentsChanged();
		}
		const d = e.details as { action?: unknown; params?: { status?: unknown }; tasks?: unknown; nextId?: unknown } | undefined;
		if (e.toolName !== "todo" || e.isError || !Array.isArray(d?.tasks)) return;
		if (d.action === "list" && !d.params?.status) pendingAgyCompaction = false;
		setTodos({ tasks: d.tasks, nextId: typeof d.nextId === "number" ? d.nextId : undefined });
		publish();
	});

	pi.on("session_shutdown", () => {
		if (!active) return;
		active = false;
		sessionCtx = undefined;
		resumedWithOpenTodos = false;
		treeBoundaryIdx = -1;
		lastCompactedId = undefined;
		pendingRestateBody = undefined;
		betweenTurns = false;
		extSteerQueued = false;
		pendingAgyCompaction = false;
		clearTimeout(subTimer);
		clearTimeout(expiry);
		stopRead?.();
		statusCache.clear();
		attention.clear();
		subagentTargets.clear();
		collapsedGroups.clear();
		launchMeta.clear();
		cleanupLivePeeks();
	});
}
