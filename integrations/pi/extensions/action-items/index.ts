/**
 * Deckhand's action-items extension for pi tabs: gives the agent a non-blocking `action_item`
 * tool for questions, choices, or clarifications the user can answer from Deckhand's right
 * sidebar without pausing the agent's current turn.
 *
 * - Inert outside an interactive Deckhand pi tab (`ctx.mode === "tui"` and `inDesk()`),
 *   in read-only sessions (`PI_KIT_READONLY=1`), and in subagent children (`PI_SUBAGENT_CHILD=1`).
 * - Registers the tool at `session_start` (never while loading, respecting pi's load-time
 *   conflict rules) and steps back if another extension already owns `action_item`.
 * - Persists state on the pi session branch (`pi.appendEntry("deckhand-action-items", ...)`),
 *   replayed from `ctx.sessionManager.getBranch()` across reload, restart, compaction, and `/tree`.
 * - Answers submitted while working accumulate as `answered_pending` (editable in the UI) and
 *   flush as one batched follow-up message once the turn ends (or immediately when idle).
 *   `answerRev` reconciliation against delivered custom messages prevents both loss and duplicates.
 *
 * Never throws into pi.
 */

import { randomUUID } from "node:crypto";
import { Type } from "typebox";
import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";
import { loadedTools } from "../../lib/claims.ts";
import { adoptEnv, inDesk } from "../../lib/protocol.ts";
import {
	ACTION_ITEM_PROMPT_GUIDELINES,
	ACTION_ITEM_PROMPT_SNIPPET,
	ACTION_ITEM_TOOL_DESCRIPTION,
	ACTION_ITEMS_ANSWER_EVENT,
	ACTION_ITEMS_ANSWER_MSG_TYPE,
	ACTION_ITEMS_ENTRY_TYPE,
	ACTION_ITEMS_EVENT,
	ACTION_ITEMS_SYNC_EVENT,
	type ActionItemsState,
	type AnswerBatchDetails,
	answerNoticeSummary,
	BRIDGE_READY_EVENT,
	BRIDGE_READY_QUERY,
	cloneState,
	createItem,
	emptyState,
	formatAnswersMessage,
	formatListResult,
	markDelivered,
	pendingAnswers,
	recordUserAnswer,
	renderCollapsedNoticeLine,
	stateFromBranch,
	updateItem,
	wireItems,
	withdrawItem,
} from "../../lib/action-items.ts";

export const ACTION_ITEM_PARAMETERS = Type.Object({
	action: Type.String({ description: "create|list|update|withdraw" }),
	id: Type.Optional(Type.String({ description: "Item id (update/withdraw)" })),
	title: Type.Optional(Type.String({ description: "Short title (create, <=120B)" })),
	context: Type.Optional(Type.String({ description: "Markdown context (<=8KB)" })),
	mode: Type.Optional(Type.String({ description: "open|single|multi" })),
	options: Type.Optional(Type.Array(Type.Object({
		label: Type.String(),
		description: Type.Optional(Type.String()),
	}), { description: "Choices (1-12)" })),
	allow_free_text: Type.Optional(Type.Boolean({ description: "Allow note (default true)" })),
	default_plan: Type.Optional(Type.String({ description: "Fallback plan (<=400B)" })),
	status_filter: Type.Optional(Type.String({ description: "open|all (list)" })),
});

export default function (pi: ExtensionAPI) {
	adoptEnv(); // DECKHAND_* out of process.env: no child process inherits them

	// Delivered answers collapse to one line in the transcript; expanded, pi renders the full
	// message as before. The agent always receives the complete text in `sendMessage`'s content.
	try {
		(pi as any).registerMessageRenderer?.(ACTION_ITEMS_ANSWER_MSG_TYPE, (message: any, options: any, theme: any) => {
			if (options?.expanded) return undefined;
			const { head, more } = answerNoticeSummary(message);
			if (!head) return undefined;
			let key = "";
			try {
				key = typeof options?.keyHint === "function" ? String(options.keyHint("app.tools.expand", "to expand") ?? "") : "";
			} catch {}
			const lineCount = more > 0 ? `+${more} line${more === 1 ? "" : "s"}` : "";
			const hint = lineCount
				? ` (${lineCount}${key ? `, ${key}` : ""})`
				: key
					? ` (${key})`
					: "";
			const shortHint = lineCount && key ? ` (${lineCount})` : "";
			const outputPad = Math.max(0, Number(options?.outputPad) || 0);
			const dim = (t: string) => {
				try {
					return typeof theme?.fg === "function" ? theme.fg("dim", t) : t;
				} catch {
					return t;
				}
			};
			return {
				render: (width: number) => [renderCollapsedNoticeLine({ head, hint, shortHint, width, outputPad, dim })],
				invalidate() {},
			};
		});
	} catch {}

	let ctx: ExtensionContext | undefined;
	let active = false;
	let toolRegistered = false;
	let bridgeReady = false;
	let dialogs = 0;
	let compacting = false;
	let state: ActionItemsState = emptyState();
	let sessionId = "";
	let inFlight: { batchId: string; sessionId: string; delivered: { id: string; answerRev: number }[] } | undefined;
	let flushTimer: NodeJS.Timeout | undefined;

	function publish() {
		if (!active) return;
		try {
			pi.events.emit(ACTION_ITEMS_EVENT, wireItems(state));
		} catch {}
	}

	function persist() {
		if (!active) return;
		try {
			pi.appendEntry(ACTION_ITEMS_ENTRY_TYPE, cloneState(state));
		} catch {}
	}

	function replayFromCtx(c: ExtensionContext) {
		try {
			sessionId = c.sessionManager.getSessionId();
			state = stateFromBranch(c.sessionManager.getBranch());
		} catch {
			state = emptyState();
		}
		inFlight = undefined;
		publish();
	}

	function scheduleFlush() {
		if (!active || flushTimer) return;
		flushTimer = setTimeout(() => {
			flushTimer = undefined;
			maybeFlush();
		}, 0);
	}

	function maybeFlush() {
		if (!active || !ctx || !bridgeReady || compacting || dialogs > 0 || inFlight) return;
		try {
			if (!ctx.isIdle()) return;
			const curSessionId = ctx.sessionManager.getSessionId();
			if (sessionId && curSessionId !== sessionId) return;

			// Reconcile against the live session branch before sending so workspace restore
			// or another runtime on the same session can never deliver the same answer twice.
			const branchState = stateFromBranch(ctx.sessionManager.getBranch());
			const branchDone = new Map<string, number>();
			for (const it of branchState.items) {
				if (it.status === "answered" && it.answer) branchDone.set(it.id, it.answer.answerRev);
			}
			let reconciled = 0;
			for (const it of state.items) {
				if (it.status === "answered_pending" && it.answer) {
					const doneRev = branchDone.get(it.id) ?? 0;
					if (doneRev >= it.answer.answerRev) {
						it.status = "answered";
						reconciled++;
					}
				}
			}
			if (reconciled > 0) publish();

			const pending = pendingAnswers(state);
			if (pending.length === 0) return;

			const batchId = randomUUID();
			const delivered = pending.map((it) => ({ id: it.id, answerRev: it.answer!.answerRev }));
			const content = formatAnswersMessage(pending);
			const details: AnswerBatchDetails = { batchId, delivered };
			inFlight = { batchId, sessionId: curSessionId, delivered };
			try {
				pi.sendMessage(
					{ customType: ACTION_ITEMS_ANSWER_MSG_TYPE, content, display: true, details },
					{ triggerTurn: true, deliverAs: "followUp" },
				);
			} catch {
				// e.g. compaction started in the same tick; keep items pending for the next idle
				inFlight = undefined;
			}
		} catch {
			inFlight = undefined;
		}
	}

	function registerTool() {
		if (toolRegistered) return;
		toolRegistered = true;

		pi.registerTool({
			name: "action_item",
			label: "Action items",
			description: ACTION_ITEM_TOOL_DESCRIPTION,
			promptSnippet: ACTION_ITEM_PROMPT_SNIPPET,
			promptGuidelines: ACTION_ITEM_PROMPT_GUIDELINES,
			parameters: ACTION_ITEM_PARAMETERS,
			async execute(_toolCallId, params: Record<string, unknown>) {
				if (!active || !ctx) {
					throw new Error("action_item is only available inside an interactive Deckhand pi tab");
				}
				const op = params?.action;
				if (op === "create") {
					const { item, error } = createItem(state, params);
					if (error || !item) throw new Error(error ?? "could not create action item");
					persist();
					publish();
					const openCount = state.items.filter((it) => it.status === "open").length;
					const text =
						`Filed action item ${item.id} (${JSON.stringify(item.title)}). ` +
						`Do not wait or poll — continue with independent work; the user's answer will arrive automatically as a follow-up when your current turn ends (or start a new turn when idle).`;
					return {
						content: [{ type: "text" as const, text }],
						details: { id: item.id, status: item.status, open_count: openCount },
					};
				}
				if (op === "list") {
					const filter = params?.status_filter === "all" ? "all" : "open";
					const shown = filter === "all"
						? state.items
						: state.items.filter((it) => it.status === "open" || it.status === "answered_pending");
					return {
						content: [{ type: "text" as const, text: formatListResult(state.items, filter) }],
						details: {
							items: shown.map((it) => ({
								id: it.id,
								title: it.title,
								status: it.status,
								mode: it.mode,
								options: it.options,
								default_plan: it.default_plan,
								created_at: it.createdAt,
								...(it.deliveredAt ? { delivered_at: it.deliveredAt } : {}),
								...(it.answer ? { answer: { selected: it.answer.selected, text: it.answer.text } } : {}),
							})),
						},
					};
				}
				if (op === "update") {
					const { item, error } = updateItem(state, params);
					if (error || !item) throw new Error(error ?? "could not update action item");
					persist();
					publish();
					return {
						content: [{ type: "text" as const, text: `Updated action item ${item.id} (${JSON.stringify(item.title)}).` }],
						details: { id: item.id, status: item.status },
					};
				}
				if (op === "withdraw") {
					const { item, error } = withdrawItem(state, params?.id);
					if (error || !item) throw new Error(error ?? "could not withdraw action item");
					persist();
					publish();
					return {
						content: [{ type: "text" as const, text: `Withdrew action item ${item.id}.` }],
						details: { id: item.id, status: item.status },
					};
				}
				throw new Error(`unknown action ${JSON.stringify(op)}: expected create, list, update, or withdraw`);
			},
		});
	}

	pi.events.on(BRIDGE_READY_EVENT, (ready) => {
		bridgeReady = ready === true;
		if (bridgeReady && active) {
			publish();
			scheduleFlush();
		}
	});

	pi.events.on(ACTION_ITEMS_SYNC_EVENT, () => {
		if (active) publish();
	});

	pi.events.on(ACTION_ITEMS_ANSWER_EVENT, (raw) => {
		const req = raw as {
			item_id?: unknown;
			selected?: unknown;
			text?: unknown;
			handled?: boolean;
			reply?: (res: { ok: boolean; error?: string }) => void;
		} | undefined;
		if (!req || typeof req.reply !== "function") return;
		if (!active || !ctx) {
			req.handled = true;
			req.reply({ ok: false, error: "action items extension is not active in this pi tab" });
			return;
		}
		req.handled = true;
		const { item, error } = recordUserAnswer(state, req);
		if (error || !item) {
			req.reply({ ok: false, error: error ?? "could not record answer" });
			return;
		}
		// Persist answered_pending on the session branch BEFORE acknowledging the core.
		persist();
		publish();
		req.reply({ ok: true });
		scheduleFlush();
	});

	pi.on("session_start", (_e, c) => {
		if (c.mode !== "tui" || !inDesk()) return;
		if (process.env.PI_SUBAGENT_CHILD === "1" || process.env.PI_KIT_READONLY === "1") return;
		if (loadedTools(pi, ["action_item"]).size > 0) return;
		ctx = c;
		active = true;
		dialogs = 0;
		compacting = false;
		registerTool();
		replayFromCtx(c);
		pi.events.emit(BRIDGE_READY_QUERY, undefined);
		scheduleFlush();
	});

	pi.on("resources_discover", () => {
		if (!active) return;
		pi.events.emit(BRIDGE_READY_QUERY, undefined);
		publish();
		scheduleFlush();
	});

	pi.on("session_tree", (_e, c) => {
		if (!active) return;
		replayFromCtx(c);
		scheduleFlush();
	});

	pi.on("session_before_compact", (e) => {
		if (!active) return;
		if ((e as { reason?: string })?.reason === "manual") compacting = true;
	});

	pi.on("session_compact", (_e, c) => {
		if (!active) return;
		compacting = false;
		replayFromCtx(c);
		scheduleFlush();
	});

	pi.on("session_compact_failed", () => {
		if (!active) return;
		compacting = false;
		scheduleFlush();
	});

	pi.on("ui_prompt_start", () => {
		if (!active) return;
		dialogs++;
	});

	pi.on("ui_prompt_end", () => {
		if (!active) return;
		dialogs = Math.max(0, dialogs - 1);
		scheduleFlush();
	});

	pi.on("message_start", (e) => {
		if (!active) return;
		const msg = (e as { message?: { customType?: unknown; details?: unknown } })?.message;
		if (msg?.customType !== ACTION_ITEMS_ANSWER_MSG_TYPE) return;
		const details = msg.details as Partial<AnswerBatchDetails> | undefined;
		if (inFlight && details?.batchId === inFlight.batchId) {
			inFlight = undefined;
		}
		if (Array.isArray(details?.delivered) && details.delivered.length > 0) {
			const changed = markDelivered(state, details.delivered);
			if (changed > 0) {
				persist();
				publish();
			}
		}
	});

	pi.on("agent_end", () => {
		if (!active) return;
		scheduleFlush();
	});

	pi.on("agent_settled", () => {
		if (!active) return;
		scheduleFlush();
	});

	pi.on("session_shutdown", () => {
		if (!active) return;
		active = false;
		clearTimeout(flushTimer);
		flushTimer = undefined;
		inFlight = undefined;
		ctx = undefined;
	});
}
