// Pure state, validation, branch replay, and formatting for Deckhand's action-items pi extension.
// Unit-tested in test/action-items.test.ts (no pi runtime required).

export const ACTION_ITEMS_ENTRY_TYPE = "deckhand-action-items";
export const ACTION_ITEMS_ANSWER_MSG_TYPE = "deckhand-action-items-answer";
export const ACTION_ITEMS_EVENT = "deckhand:action_items";
export const ACTION_ITEMS_ANSWER_EVENT = "deckhand:action_items:answer";
export const ACTION_ITEMS_SYNC_EVENT = "deckhand:action_items:sync?";
export const BRIDGE_READY_EVENT = "deckhand:bridge:ready";
export const BRIDGE_READY_QUERY = "deckhand:bridge:ready?";

export const ACTION_ITEMS_OPEN_MAX = 20;
export const ACTION_ITEMS_HISTORY_MAX = 50;
export const ACTION_ITEM_OPTIONS_MAX = 12;
export const ACTION_ITEM_TITLE_MAX = 120;
export const ACTION_ITEM_CONTEXT_MAX = 8192;
export const ACTION_ITEM_OPT_LABEL_MAX = 120;
export const ACTION_ITEM_OPT_DESC_MAX = 400;
export const ACTION_ITEM_PLAN_MAX = 400;
export const ACTION_ITEM_ANSWER_TEXT_MAX = 4096;

export type ActionItemMode = "open" | "single" | "multi";
export type ActionItemStatus = "open" | "answered_pending" | "answered" | "withdrawn";

export interface ActionItemOption {
	label: string;
	description?: string;
}

export interface ActionItemAnswerData {
	selected: number[];
	text: string;
	answeredAt: number;
	answerRev: number;
}

export interface ActionItemRecord {
	id: string;
	title: string;
	context: string;
	mode: ActionItemMode;
	options: ActionItemOption[];
	allow_free_text: boolean;
	default_plan: string;
	status: ActionItemStatus;
	createdAt: number;
	updatedAt: number;
	answer?: ActionItemAnswerData;
	deliveredAt?: number;
}

export interface ActionItemsState {
	version: 1;
	nextId: number;
	items: ActionItemRecord[];
}

export interface WireActionItem {
	id: string;
	title: string;
	context: string;
	mode: ActionItemMode;
	options: ActionItemOption[];
	allow_free_text: boolean;
	default_plan: string;
	status: "open" | "answered_pending";
	answer_selected: number[];
	answer_text: string;
}

export interface DeliveredRef {
	id: string;
	answerRev: number;
}

export interface AnswerBatchDetails {
	batchId: string;
	delivered: DeliveredRef[];
}

export const ACTION_ITEM_TOOL_DESCRIPTION =
	"File/manage non-blocking action items in the right sidebar. " +
	"Returns immediately without pausing you; use ask_user when you cannot continue. " +
	"Never poll list or re-file; keep only a few open. " +
	"Answers arrive after your turn ends (or start a turn if idle). " +
	"When independent work finishes, note open items and stop.";

export const ACTION_ITEM_PROMPT_SNIPPET =
	"File non-blocking questions for the user in the right sidebar (answers arrive after your turn ends)";

export const ACTION_ITEM_PROMPT_GUIDELINES = [
	"Use action_item for questions, choices, or clarifications you need eventually while continuing other independent work; keep ask_user for blocking questions where you cannot proceed at all.",
	"Do not poll action_item(action: 'list') waiting for answers or re-file the same question; answers arrive automatically after your turn ends. When you finish all work that does not depend on open items, note what is waiting and stop.",
];

// Strip bidi overrides/isolates and invisible format controls matching core's rune_hidden.
const BIDI_HIDDEN_RE = /[\u200B-\u200F\u202A-\u202E\u2060-\u2069\uFEFF\u00AD]/g;

/** Cut UTF-8 string to at most `maxBytes` bytes without splitting a surrogate pair / code point. */
export function cutUtf8(s: string, maxBytes: number): string {
	if (Buffer.byteLength(s, "utf8") <= maxBytes) return s;
	let bytes = 0;
	let end = 0;
	for (const ch of s) {
		const n = Buffer.byteLength(ch, "utf8");
		if (bytes + n > maxBytes) break;
		bytes += n;
		end += ch.length;
	}
	return s.slice(0, end);
}

/** One-line sanitize: drop bidi/hidden chars, collapse controls & whitespace, trim, cap UTF-8 bytes. */
export function cleanOneLine(v: unknown, maxBytes: number): string {
	const raw = String(v ?? "")
		.replace(BIDI_HIDDEN_RE, "")
		.replace(/[\u0000-\u001F\u007F-\u009F\u2028\u2029]+/g, " ")
		.replace(/\s+/g, " ")
		.trim();
	return cutUtf8(raw, maxBytes);
}

/** Multi-line sanitize: normalize CRLF/CR to LF, keep LF and TAB, drop bidi/hidden and other controls, cap UTF-8 bytes. */
export function cleanMultiLine(v: unknown, maxBytes: number): string {
	const raw = String(v ?? "")
		.replace(/\r\n?/g, "\n")
		.replace(BIDI_HIDDEN_RE, "")
		.replace(/[\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F-\u009F\u2028\u2029]/g, " ");
	return cutUtf8(raw, maxBytes);
}

export function emptyState(): ActionItemsState {
	return { version: 1, nextId: 1, items: [] };
}

export function cloneState(s: ActionItemsState): ActionItemsState {
	return {
		version: 1,
		nextId: s.nextId,
		items: s.items.map((it) => ({
			...it,
			options: it.options.map((o) => ({ ...o })),
			...(it.answer ? { answer: { ...it.answer, selected: [...it.answer.selected] } } : {}),
		})),
	};
}

function normalizeOptions(raw: unknown): { options: ActionItemOption[]; error?: string } {
	if (raw === undefined || raw === null) return { options: [] };
	if (!Array.isArray(raw)) return { options: [], error: "options must be an array" };
	if (raw.length > ACTION_ITEM_OPTIONS_MAX) return { options: [], error: `at most ${ACTION_ITEM_OPTIONS_MAX} options allowed` };
	const out: ActionItemOption[] = [];
	for (let i = 0; i < raw.length; i++) {
		const o = raw[i] as Record<string, unknown> | null | undefined;
		if (!o || typeof o !== "object") return { options: [], error: `option ${i + 1} must be an object` };
		const label = cleanOneLine(o.label, ACTION_ITEM_OPT_LABEL_MAX);
		if (!label) return { options: [], error: `option ${i + 1}: label is required` };
		const desc = o.description !== undefined ? cleanOneLine(o.description, ACTION_ITEM_OPT_DESC_MAX) : "";
		out.push(desc ? { label, description: desc } : { label });
	}
	return { options: out };
}

function pruneResolved(s: ActionItemsState): void {
	if (s.items.length <= ACTION_ITEMS_HISTORY_MAX) return;
	const keep = new Set<string>();
	for (const it of s.items) if (it.status === "open" || it.status === "answered_pending") keep.add(it.id);
	const resolved = s.items.filter((it) => !keep.has(it.id));
	const room = Math.max(0, ACTION_ITEMS_HISTORY_MAX - keep.size);
	const keptResolved = new Set(resolved.slice(-room).map((it) => it.id));
	s.items = s.items.filter((it) => keep.has(it.id) || keptResolved.has(it.id));
}

export interface CreateInput {
	title?: unknown;
	context?: unknown;
	mode?: unknown;
	options?: unknown;
	allow_free_text?: unknown;
	default_plan?: unknown;
}

export function createItem(
	s: ActionItemsState,
	input: CreateInput,
	now = Date.now(),
): { item?: ActionItemRecord; error?: string } {
	const openCount = s.items.filter((it) => it.status === "open").length;
	if (openCount >= ACTION_ITEMS_OPEN_MAX) {
		return { error: `at most ${ACTION_ITEMS_OPEN_MAX} open action items per session; resolve or withdraw existing items first` };
	}
	const title = cleanOneLine(input.title, ACTION_ITEM_TITLE_MAX);
	if (!title) return { error: "title is required" };
	const { options, error: optErr } = normalizeOptions(input.options);
	if (optErr) return { error: optErr };

	let mode: ActionItemMode;
	if (input.mode === undefined || input.mode === null || input.mode === "") {
		mode = options.length > 0 ? "single" : "open";
	} else if (input.mode === "open" || input.mode === "single" || input.mode === "multi") {
		mode = input.mode;
	} else {
		return { error: `mode must be "open", "single", or "multi"` };
	}
	if (mode === "open" && options.length > 0) return { error: `mode "open" cannot include options` };
	if ((mode === "single" || mode === "multi") && options.length === 0) {
		return { error: `mode "${mode}" requires at least one option` };
	}

	const allowFree = mode === "open" ? true : input.allow_free_text === undefined ? true : Boolean(input.allow_free_text);
	const context = input.context !== undefined ? cleanMultiLine(input.context, ACTION_ITEM_CONTEXT_MAX) : "";
	const defaultPlan = input.default_plan !== undefined ? cleanOneLine(input.default_plan, ACTION_ITEM_PLAN_MAX) : "";

	const id = `ai-${s.nextId++}`;
	const item: ActionItemRecord = {
		id,
		title,
		context,
		mode,
		options,
		allow_free_text: allowFree,
		default_plan: defaultPlan,
		status: "open",
		createdAt: now,
		updatedAt: now,
	};
	s.items.push(item);
	pruneResolved(s);
	return { item };
}

export interface UpdateInput extends CreateInput {
	id?: unknown;
}

export function updateItem(
	s: ActionItemsState,
	input: UpdateInput,
	now = Date.now(),
): { item?: ActionItemRecord; error?: string } {
	const id = typeof input.id === "string" ? input.id.trim() : "";
	if (!id) return { error: "id is required for update" };
	const item = s.items.find((it) => it.id === id);
	if (!item) return { error: `no action item with id ${id}` };
	if (item.status === "answered_pending") {
		return { error: `action item ${id} was already answered by the user; their answer is queued for delivery after this turn` };
	}
	if (item.status !== "open") return { error: `action item ${id} is ${item.status} and cannot be updated` };

	const title = input.title !== undefined ? cleanOneLine(input.title, ACTION_ITEM_TITLE_MAX) : item.title;
	if (!title) return { error: "title cannot be empty" };
	let options = item.options;
	if (input.options !== undefined) {
		const res = normalizeOptions(input.options);
		if (res.error) return { error: res.error };
		options = res.options;
	}
	let mode = item.mode;
	if (input.mode !== undefined) {
		if (input.mode !== "open" && input.mode !== "single" && input.mode !== "multi") {
			return { error: `mode must be "open", "single", or "multi"` };
		}
		mode = input.mode;
	}
	if (mode === "open" && options.length > 0) return { error: `mode "open" cannot include options` };
	if ((mode === "single" || mode === "multi") && options.length === 0) {
		return { error: `mode "${mode}" requires at least one option` };
	}

	item.title = title;
	item.mode = mode;
	item.options = options;
	if (input.context !== undefined) item.context = cleanMultiLine(input.context, ACTION_ITEM_CONTEXT_MAX);
	if (input.default_plan !== undefined) item.default_plan = cleanOneLine(input.default_plan, ACTION_ITEM_PLAN_MAX);
	item.allow_free_text = mode === "open" ? true : input.allow_free_text !== undefined ? Boolean(input.allow_free_text) : item.allow_free_text;
	item.updatedAt = now;
	return { item };
}

export function withdrawItem(
	s: ActionItemsState,
	idRaw: unknown,
	now = Date.now(),
): { item?: ActionItemRecord; error?: string } {
	const id = typeof idRaw === "string" ? idRaw.trim() : "";
	if (!id) return { error: "id is required for withdraw" };
	const item = s.items.find((it) => it.id === id);
	if (!item) return { error: `no action item with id ${id}` };
	if (item.status === "answered_pending") {
		return { error: `action item ${id} was already answered by the user; their answer is queued for delivery after this turn` };
	}
	if (item.status !== "open") return { error: `action item ${id} is already ${item.status}` };
	item.status = "withdrawn";
	item.updatedAt = now;
	pruneResolved(s);
	return { item };
}

export function recordUserAnswer(
	s: ActionItemsState,
	input: { item_id?: unknown; selected?: unknown; text?: unknown },
	now = Date.now(),
): { item?: ActionItemRecord; error?: string } {
	const id = typeof input.item_id === "string" ? input.item_id.trim() : "";
	if (!id) return { error: "item_id is required" };
	const item = s.items.find((it) => it.id === id);
	if (!item) return { error: `no action item with id ${id}` };
	if (item.status !== "open" && item.status !== "answered_pending") {
		return { error: `action item ${id} is already ${item.status}` };
	}

	const selected: number[] = [];
	if (input.selected !== undefined && input.selected !== null) {
		if (!Array.isArray(input.selected)) return { error: "selected must be a list" };
		const seen = new Set<number>();
		for (const x of input.selected) {
			if (typeof x !== "number" || !Number.isInteger(x) || x < 0 || x >= item.options.length) {
				return { error: "selected option index out of range" };
			}
			if (!seen.has(x)) {
				seen.add(x);
				selected.push(x);
			}
		}
	}
	if (item.mode === "open" && selected.length > 0) return { error: "open action items do not accept option selections" };
	if (item.mode === "single" && selected.length > 1) return { error: "single-choice action items accept at most one option" };

	const rawText = typeof input.text === "string" ? input.text : "";
	if (Buffer.byteLength(rawText, "utf8") > ACTION_ITEM_ANSWER_TEXT_MAX) {
		return { error: `answer text exceeds ${ACTION_ITEM_ANSWER_TEXT_MAX} bytes` };
	}
	const text = cleanMultiLine(rawText, ACTION_ITEM_ANSWER_TEXT_MAX);
	const trimmed = text.trim();
	if (trimmed && item.mode !== "open" && !item.allow_free_text) {
		return { error: "this action item does not allow free-text notes" };
	}
	if (selected.length === 0 && !trimmed) {
		return { error: "choose an option or enter an answer" };
	}

	const nextRev = (item.answer?.answerRev ?? 0) + 1;
	item.status = "answered_pending";
	item.answer = { selected, text, answeredAt: now, answerRev: nextRev };
	item.updatedAt = now;
	return { item };
}

/** Pending answers ready for delivery, in creation order. */
export function pendingAnswers(s: ActionItemsState): ActionItemRecord[] {
	return s.items.filter((it) => it.status === "answered_pending" && it.answer !== undefined);
}

/** Mark items matching `(id, answerRev)` as delivered (`answered`). Returns count transitioned. */
export function markDelivered(s: ActionItemsState, refs: readonly DeliveredRef[], now = Date.now()): number {
	let count = 0;
	for (const ref of refs) {
		const item = s.items.find((it) => it.id === ref.id);
		if (!item || item.status !== "answered_pending" || !item.answer) continue;
		if (item.answer.answerRev <= ref.answerRev) {
			item.status = "answered";
			item.deliveredAt = now;
			item.updatedAt = now;
			count++;
		}
	}
	if (count > 0) pruneResolved(s);
	return count;
}

/** Live wire payload for Deckhand core (`action_items.set`): only open and answered_pending items. */
export function wireItems(s: ActionItemsState): WireActionItem[] {
	const out: WireActionItem[] = [];
	for (const it of s.items) {
		if (it.status !== "open" && it.status !== "answered_pending") continue;
		out.push({
			id: it.id,
			title: it.title,
			context: it.context,
			mode: it.mode,
			options: it.options.map((o) => (o.description ? { label: o.label, description: o.description } : { label: o.label })),
			allow_free_text: it.allow_free_text,
			default_plan: it.default_plan,
			status: it.status,
			answer_selected: it.status === "answered_pending" && it.answer ? [...it.answer.selected] : [],
			answer_text: it.status === "answered_pending" && it.answer ? it.answer.text : "",
		});
	}
	return out;
}

/**
 * Format one or more answered action items into a single follow-up message for the model.
 * Uses option labels (never indexes) and includes a closing instruction line.
 */
export function formatAnswersMessage(items: readonly ActionItemRecord[]): string {
	const head = items.length === 1 ? "[Action item answered]" : `[Action items answered (${items.length})]`;
	const lines: string[] = [head];
	for (const it of items) {
		const ans = it.answer;
		if (!ans) continue;
		lines.push(`- ${it.id}: ${it.title}`);
		const labels = ans.selected
			.map((idx) => it.options[idx]?.label)
			.filter((l): l is string => typeof l === "string" && l.length > 0);
		if (labels.length > 0) {
			lines.push(`  Selected: ${labels.join(", ")}`);
		}
		const note = ans.text.trim();
		if (note) {
			const prefix = labels.length > 0 ? "Note" : "Answer";
			const noteLines = note.split("\n");
			if (noteLines.length === 1) {
				lines.push(`  ${prefix}: ${noteLines[0]}`);
			} else {
				lines.push(`  ${prefix}:`);
				for (const nl of noteLines) lines.push(`    ${nl}`);
			}
		}
	}
	lines.push("");
	lines.push("Continue with these answers; update or drop any plan that depended on them.");
	return lines.join("\n");
}

/**
 * Reconstruct ActionItemsState from a pi session branch (`ctx.sessionManager.getBranch()`),
 * reconciling any `answered_pending` items already delivered by a `deckhand-action-items-answer`
 * custom message on the same branch so a crash/restart never delivers twice or loses an answer.
 */
export function stateFromBranch(entries: Iterable<unknown>): ActionItemsState {
	let latest: ActionItemsState | undefined;
	const deliveredRevs = new Map<string, number>();

	for (const raw of entries) {
		const e = raw as {
			type?: string;
			customType?: string;
			data?: unknown;
			details?: unknown;
			message?: { customType?: string; details?: unknown };
		};
		if (!e || typeof e !== "object") continue;
		if (e.type === "custom" && e.customType === ACTION_ITEMS_ENTRY_TYPE) {
			const parsed = parseSnapshot(e.data);
			if (parsed) latest = parsed;
		} else if (
			(e.type === "custom_message" && e.customType === ACTION_ITEMS_ANSWER_MSG_TYPE) ||
			(e.type === "message" && e.message?.customType === ACTION_ITEMS_ANSWER_MSG_TYPE)
		) {
			const details = (e.type === "message" ? e.message?.details : e.details) as { delivered?: unknown } | undefined;
			if (Array.isArray(details?.delivered)) {
				for (const d of details.delivered) {
					const rec = d as { id?: unknown; answerRev?: unknown } | null | undefined;
					if (typeof rec?.id === "string" && typeof rec?.answerRev === "number") {
						const prev = deliveredRevs.get(rec.id) ?? 0;
						if (rec.answerRev > prev) deliveredRevs.set(rec.id, rec.answerRev);
					}
				}
			}
		}
	}

	const st = latest ? cloneState(latest) : emptyState();
	if (deliveredRevs.size > 0) {
		const refs: DeliveredRef[] = [];
		for (const [id, answerRev] of deliveredRevs) refs.push({ id, answerRev });
		markDelivered(st, refs);
	}
	return st;
}

function parseSnapshot(data: unknown): ActionItemsState | undefined {
	if (!data || typeof data !== "object") return undefined;
	const d = data as { version?: unknown; nextId?: unknown; items?: unknown };
	if (!Array.isArray(d.items)) return undefined;
	const nextId = typeof d.nextId === "number" && Number.isInteger(d.nextId) && d.nextId >= 1 ? d.nextId : 1;
	const items: ActionItemRecord[] = [];
	for (const raw of d.items) {
		const x = raw as Record<string, unknown> | null | undefined;
		if (!x || typeof x !== "object" || typeof x.id !== "string" || typeof x.title !== "string") continue;
		const mode: ActionItemMode = x.mode === "single" || x.mode === "multi" ? x.mode : "open";
		const status: ActionItemStatus =
			x.status === "answered_pending" || x.status === "answered" || x.status === "withdrawn" ? x.status : "open";
		const opts = normalizeOptions(x.options).options;
		if ((mode === "single" || mode === "multi") && opts.length === 0) continue;
		const rec: ActionItemRecord = {
			id: x.id,
			title: cleanOneLine(x.title, ACTION_ITEM_TITLE_MAX),
			context: cleanMultiLine(x.context ?? "", ACTION_ITEM_CONTEXT_MAX),
			mode,
			options: mode === "open" ? [] : opts,
			allow_free_text: mode === "open" ? true : x.allow_free_text !== false,
			default_plan: cleanOneLine(x.default_plan ?? "", ACTION_ITEM_PLAN_MAX),
			status,
			createdAt: typeof x.createdAt === "number" ? x.createdAt : 0,
			updatedAt: typeof x.updatedAt === "number" ? x.updatedAt : 0,
			...(typeof x.deliveredAt === "number" ? { deliveredAt: x.deliveredAt } : {}),
		};
		if (x.answer && typeof x.answer === "object") {
			const a = x.answer as Record<string, unknown>;
			const sel = Array.isArray(a.selected)
				? a.selected.filter((n): n is number => typeof n === "number" && Number.isInteger(n) && n >= 0 && n < rec.options.length)
				: [];
			rec.answer = {
				selected: sel,
				text: cleanMultiLine(a.text ?? "", ACTION_ITEM_ANSWER_TEXT_MAX),
				answeredAt: typeof a.answeredAt === "number" ? a.answeredAt : 0,
				answerRev: typeof a.answerRev === "number" && a.answerRev >= 1 ? a.answerRev : 1,
			};
		}
		items.push(rec);
	}
	return { version: 1, nextId: Math.max(nextId, items.length + 1), items };
}

export function formatListResult(items: readonly ActionItemRecord[], filter: "open" | "all"): string {
	const shown = filter === "all" ? items : items.filter((it) => it.status === "open" || it.status === "answered_pending");
	if (shown.length === 0) {
		return filter === "all" ? "No action items in this session." : "No open action items.";
	}
	return shown
		.map((it) => {
			const tag = it.status === "answered_pending" ? "queued" : it.status;
			const opts = it.options.length ? ` (${it.mode}: ${it.options.map((o) => o.label).join(" | ")})` : "";
			return `- ${it.id} [${tag}] ${it.title}${opts}`;
		})
		.join("\n");
}

const ANSI_RE = /\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\))/g;

function stripAnsi(s: string): string {
	return s.replace(ANSI_RE, "");
}

function codePointWidth(cp: number): number {
	if (cp <= 0x1f || (cp >= 0x7f && cp <= 0x9f)) return 0;
	// Combining marks and zero-width joiners/variation selectors
	if (
		(cp >= 0x0300 && cp <= 0x036f) ||
		(cp >= 0x1ab0 && cp <= 0x1aff) ||
		(cp >= 0x1dc0 && cp <= 0x1dff) ||
		(cp >= 0x200b && cp <= 0x200f) ||
		(cp >= 0x20d0 && cp <= 0x20ff) ||
		(cp >= 0xfe00 && cp <= 0xfe0f) ||
		(cp >= 0xfe20 && cp <= 0xfe2f)
	) {
		return 0;
	}
	// East Asian Wide / Fullwidth and common emoji blocks
	if (
		cp >= 0x1100 &&
		(cp <= 0x115f ||
			cp === 0x2329 ||
			cp === 0x232a ||
			(cp >= 0x2e80 && cp <= 0x3247 && cp !== 0x303f) ||
			(cp >= 0x3250 && cp <= 0x4dbf) ||
			(cp >= 0x4e00 && cp <= 0xa4c6) ||
			(cp >= 0xa960 && cp <= 0xa97c) ||
			(cp >= 0xac00 && cp <= 0xd7a3) ||
			(cp >= 0xf900 && cp <= 0xfaff) ||
			(cp >= 0xfe10 && cp <= 0xfe19) ||
			(cp >= 0xfe30 && cp <= 0xfe6b) ||
			(cp >= 0xff01 && cp <= 0xff60) ||
			(cp >= 0xffe0 && cp <= 0xffe6) ||
			(cp >= 0x1f300 && cp <= 0x1faff) ||
			(cp >= 0x20000 && cp <= 0x3fffd))
	) {
		return 2;
	}
	return 1;
}

/** Terminal column width of `s`, ignoring ANSI SGR/OSC escape sequences. */
export function visibleTextWidth(s: string): number {
	let cols = 0;
	for (const ch of stripAnsi(s)) {
		const cp = ch.codePointAt(0);
		if (cp !== undefined) cols += codePointWidth(cp);
	}
	return cols;
}

function clampSingleLine(s: string, maxCols: number): string {
	if (maxCols <= 0) return "";
	const clean = stripAnsi(s).replace(/[\r\n]+/g, " ");
	if (visibleTextWidth(clean) <= maxCols) return clean;
	if (maxCols === 1) return "…";
	const limit = maxCols - 1; // reserve 1 column for "…"
	let out = "";
	let used = 0;
	for (const ch of clean) {
		const cp = ch.codePointAt(0);
		if (cp === undefined) continue;
		const w = codePointWidth(cp);
		if (used + w > limit) break;
		out += ch;
		used += w;
	}
	return `${out}…`;
}

/**
 * Collapsed one-line summary for a `deckhand-action-items-answer` custom message in the transcript.
 * The agent always receives the full `content`.
 */
export function answerNoticeSummary(message: { content?: unknown; details?: unknown } | null | undefined): {
	head: string;
	more: number;
} {
	const raw = message?.content;
	const content =
		typeof raw === "string"
			? raw
			: Array.isArray(raw)
				? raw.map((b: any) => (b?.type === "text" && typeof b.text === "string" ? b.text : "")).join("\n")
				: "";
	const trimmedEnd = content.replace(/\s+$/, "");
	const lines = trimmedEnd ? trimmedEnd.split(/\r?\n/) : [];
	const more = Math.max(0, lines.length - 1);

	let count = 0;
	const details = message?.details as { delivered?: unknown } | undefined;
	if (Array.isArray(details?.delivered) && details.delivered.length > 0) {
		count = details.delivered.length;
	} else if (lines.length > 0) {
		const m = lines[0].match(/^\[Action items answered \((\d+)\)\]$/);
		if (m) count = Number(m[1]);
		else if (lines[0] === "[Action item answered]") count = 1;
	}

	if (count > 0) {
		return {
			head: `Deckhand delivered ${count} action item answer${count === 1 ? "" : "s"}`,
			more,
		};
	}
	if (lines.length > 0) {
		return { head: "Deckhand delivered action item answers", more };
	}
	return { head: "", more: 0 };
}

/**
 * Render a single collapsed transcript line that never exceeds `width` visible columns.
 * Keeps `hint` whole when it fits alongside `head` (falling back to `shortHint` if provided),
 * and drops the hint completely and clamps `head` when the pane is narrower.
 */
export function renderCollapsedNoticeLine(opts: {
	head: string;
	hint?: string;
	shortHint?: string;
	width: number;
	outputPad?: number;
	dim?: (text: string) => string;
}): string {
	const width = Math.max(0, Math.floor(Number(opts.width) || 0));
	if (width === 0) return "";
	const rawPad = Math.max(0, Math.floor(Number(opts.outputPad) || 0));
	const padLen = rawPad < width ? rawPad : 0;
	const avail = width - padLen;
	const pad = " ".repeat(padLen);

	const head = stripAnsi(opts.head).replace(/[\r\n]+/g, " ");
	const headW = visibleTextWidth(head);
	const dim = opts.dim ?? ((t: string) => t);

	for (const candidate of [opts.hint ?? "", opts.shortHint ?? ""]) {
		const hint = stripAnsi(candidate).replace(/[\r\n]+/g, " ");
		if (!hint) continue;
		const hintW = visibleTextWidth(hint);
		if (hintW > 0 && headW + hintW <= avail) {
			const styled = dim(hint);
			if (visibleTextWidth(styled) === hintW) {
				return pad + head + styled;
			}
			return pad + head + hint;
		}
	}

	return pad + clampSingleLine(head, avail);
}
