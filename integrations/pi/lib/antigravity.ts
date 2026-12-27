// pi's `antigravity` provider (extensions/antigravity): Google Antigravity's models, served by the
// user's own agy over ACP (lib/agy.ts). Registered as a complete pi-ai Provider object (pi's
// docs/custom-provider.md; like pi's own llama.cpp extension, dist/extensions/llama/provider.js),
// so it needs nothing from pi at run time and loads in node --test as it is.
//
// - Auth: agy keeps its own sign-in, so the provider is "configured" whenever agy was found (an
//   ambient api-key auth with no login and no key: pi-ai auth/types.d.ts ApiKeyAuth "Ambient-only
//   providers omit login"). /antigravity login signs agy in.
// - Models: `default` (agy's own choice) always, so a session or `--model antigravity/default`
//   resolves before anything was asked of agy; the account's models once a session has listed them
//   (its `model` config option): after /antigravity login, on /antigravity models, and from every
//   session the provider opens. Kept in memory only: nothing is written to pi's model store.
//
// A passthrough: agy runs the whole turn (its model, its tools, its system prompt) and keeps the
// conversation; pi keeps its own transcript of what was said. Per pi session (options.sessionId)
// one agy process with one agy session, whose id goes on every answer (`responseId`), so the
// conversation carries on after a restart (session/resume) and pi's transcript says which agy
// session it belongs to.
//
// - Each turn sends agy only the user messages after the last answer (planTurn). When pi's
//   transcript is no longer the one agy has (another provider answered before; the user went back
//   in /tree), a new agy session starts with pi's transcript as text in front of the message.
// - agy's text streams as pi text, its thoughts as pi thinking, and its plan, failures, commands,
//   mutations, user confirmations and refusals as short lines of thinking (one line per decision;
//   routine auto-allowed reads/searches and bridged pi tools go to the tab's status line only so
//   real model thinking stays readable). Non-built-in pi extension tools are bridged over MCP and
//   emitted as native pi tool calls.
// - agy's requests during a turn (approvals, questions) are answered by lib/agy-approvals.ts with
//   the tab's UI, folder, read-only flag and the account's approvals mode (options.approvals);
//   outside a turn they are declined.
// - Abort sends session/cancel and waits for agy to end the turn (10 s, then the process stops).
// - Usage is agy's per-turn PromptResponse.usage (input without the cached part, as Antigravity
//   1.5 reports it: t3code geminiPromptUsage); cost 0 (a subscription). `usage.agyActual` holds the
//   real counts when the visible ones are not (usageOf).
// - agy owns its context's compaction. When occupancy crosses pi's configured threshold (at a safe
//   post-tool boundary mid-turn or after a completed turn), send agy a bare /compact. pi's own
//   summaries (its compaction cuts its transcript after agy's) are written by agy in a fresh
//   session with no tools (summarize).
// - Replays (options.disableContinuation: pi's cache warming, which needs a model promptCache this
//   provider never sets) are refused.
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import type { AgyModel } from "./agy.ts";
import { AgySession, ModeUnconfirmed } from "./agy.ts";
import { fileLedger, type Ledger, type SectionHashes } from "./agy-ledger.ts";
import { supportsAutoCompactOverride } from "./agy-accounts.ts";
import { type ApprovalContext, type Decision, decide, noDelegationSession, readonlySession } from "./agy-approvals.ts";
import { isSubagentChild } from "./subagent-child.ts";
import { AcpError, answerAgentRequest, type CloseTimes, RESOURCE_NOT_FOUND, scrubbedEnv, SignInRequired } from "./acp.ts";
import {
	createDenyListFile,
	createPiToolBridge,
	DECKHAND_AGY_FIRST_ENV,
	deniedAgyBuiltins,
	type DenyListFile,
	EXCLUDED_TOOLS,
	extractPiSystemPrompt,
	extractPiSystemPromptSectionMap,
	extractPiTools,
	extractTrailingToolResults,
	filterToolsForSubagentMcp,
	isBridgeMcpCall,
	type McpCallResult,
	NO_DELEGATE_DENY_WRITE_ERROR,
	type PiToolBridge,
	type PiToolDef,
	planBridgeTools,
	resolveSubagentMcpServers,
	stripVolatileLoadedMemory,
} from "./agy-mcp.ts";


const sha256Hex = (s: string) => createHash("sha256").update(s).digest("hex");

function diffSystemSections(
	curSections: Record<string, string>,
	curHashes: SectionHashes,
	known: SectionHashes,
): string | undefined {
	const parts: string[] = [];
	for (const [k, text] of Object.entries(curSections)) {
		if (!text) continue;
		if (curHashes[k] !== known[k]) parts.push(text);
	}
	for (const [k, prevHash] of Object.entries(known)) {
		if (!prevHash) continue;
		if (!curSections[k]) {
			parts.push(`[Section ${k} removed — ignore prior ${k} instructions]`);
		}
	}
	if (parts.length === 0) return undefined;
	return `[Deckhand pi session instructions updated]\n${parts.join("\n\n")}`;
}

export const PROVIDER_ID = "antigravity";
export const API = "antigravity-acp";
export const DEFAULT_MODEL_ID = "default";
// agy does not report these; Gemini's window, and an output cap agy enforces itself
const CONTEXT_WINDOW = 1_000_000;
const MAX_TOKENS = 65_536;
const ZERO_COST = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 };
const CANCEL_WAIT_MS = 10_000;
const COMPACT_TIMEOUT_MS = 90_000;
const COMPACT_RETRY_GROWTH = 20_000;
/**
 * Quiet from agy before a mid-turn compaction cancels the turn. agy announces a tool call only when
 * the tool starts running, not when the model issues it, so a short quiet does not mean agy is idle:
 * between tools of one batch it lasted up to 473 ms (99.9th percentile 146 ms), and from a reply to
 * its first tool up to 1.14 s (over 500 ms 0.025% of the time). The next model call starts a median
 * 5.4 s after the last tool, so waiting this long still compacts before it.
 */
const MID_TURN_SETTLE_MS = 750;
/** Maximum automatic mid-turn compactions inside a single user turn (prevents infinite loops). */
export const MID_TURN_COMPACTS_MAX = 6;
/** Continuation prompt sent after a mid-turn auto-compaction succeeds. */
export const MID_TURN_COMPACT_CONTINUE =
	"[Deckhand] Context was auto-compacted at your configured limit. Continue your task from where you left off without repeating completed work.";
/** Continuation prompt sent to resume a cancelled leg when mid-turn compaction did not reduce context. */
const MID_TURN_COMPACT_RESUME =
	"[Deckhand] Continue your task from where you left off without repeating completed work.";
/** Coalescing window so parallel bridged MCP tool calls land in one pi toolUse batch. */
const FLUSH_COALESCE_MS = 50;
/** Default idle duration before closing an idle agy process to reclaim RAM (0 disables). */
export const DEFAULT_IDLE_TIMEOUT_MS = 15 * 60_000;

/** How often one user turn asks agy to carry on after a refused action. */
export const AUTO_CONTINUES = 3;
/** How many of agy's ask_question one user turn answers from a picker. */
const QUESTIONS_PER_TURN = 5;
export const WAITING_STATUS = "Antigravity is waiting for your answer";
export const OWN_ANSWER = "Type my own answer…";

/** The follow-up prompt after a refused action: what was refused and why (the decision's note). */
export function continueText(note: string): string {
	// agy's own words (a title) quoted, so they read as data; never one that poses as Deckhand's
	const what = note.replace(/^✗\s*/, "").replace(/\[deckhand\]\s*/gi, "").trim();
	return `[Deckhand] This was refused: ${JSON.stringify(what)}. It can't be done here. Carry on with the remaining steps and report what you did and didn't do.`;
}

/** agy's ask_question tool call (agy 1.5.18: title "Run ask_question"; its choices follow in its message). */
export function isAskQuestion(u: any): boolean {
	const tool = (v: unknown) => typeof v === "string" && /^ask_?question$/i.test(v.trim());
	const title = typeof u?.title === "string" ? u.title.trim().replace(/^run\s+/i, "").replace(/\?$/, "") : undefined;
	return tool(title) || tool(u?.rawInput?.toolName) || tool(u?.rawInput?.name) || tool(u?._meta?.toolName);
}

/**
 * An ask_question's question and choices: from its rawInput when it has them ({question, options:
 * [string | {label}]}, or questions[0]), else from agy's message after the call, as agy 1.5.18
 * writes it: the question on a line, then "- [1] (Recommended) scratch.md" per choice.
 */
export function parseAskQuestion(text: string, input?: any): { question: string; options: { label: string; answer: string }[] } {
	const opt = (label: string) => {
		const l = clip1(label, 200);
		return { label: l, answer: l.replace(/^\((recommended)\)\s*/i, "") };
	};
	const q0 = Array.isArray(input?.questions) ? input.questions[0] : input;
	const raw = Array.isArray(q0?.options) ? q0.options : undefined;
	if (raw?.length) {
		const options = raw.map((x: any) => (typeof x === "string" ? x : x?.label ?? x?.name ?? x?.value)).filter((x: unknown) => typeof x === "string" && x.trim()).slice(0, MAX_CHOICES).map(opt);
		if (options.length) return { question: clip1(q0?.question ?? q0?.title ?? "", 200), options };
	}
	const lines = String(text ?? "").split("\n");
	const options: { label: string; answer: string }[] = [];
	let question = "";
	for (const line of lines) {
		const m = /^\s*(?:[-*]\s*)?\[(\d+)\]\s*(.+?)\s*$/.exec(line);
		if (m) {
			if (options.length < MAX_CHOICES) options.push(opt(m[2]));
		} else if (!options.length && line.trim()) question = line.trim();
	}
	return { question: clip1(question, 200), options };
}

const MAX_CHOICES = 50;

/** The user's answer to an ask_question: a choice, or their own words; undefined if dismissed. */
async function pickAnswer(ui: any, q: ReturnType<typeof parseAskQuestion>, signal?: AbortSignal): Promise<string | undefined> {
	// each label once (a repeated one numbered), so a pick names one choice; "Type my own answer…"
	// is the last entry, known by its place, never by a choice that reads the same
	const count = new Map<string, number>();
	for (const o of q.options) count.set(o.label, (count.get(o.label) ?? 0) + 1);
	const seen = new Map<string, number>();
	const labels = q.options.map((o) => {
		const k = (seen.get(o.label) ?? 0) + 1;
		seen.set(o.label, k);
		return count.get(o.label)! > 1 || o.label === OWN_ANSWER ? `${o.label} (${k})` : o.label;
	});
	const all = [...labels, OWN_ANSWER];
	const title = `Antigravity asks: ${q.question || "pick one"}`;
	try {
		const pick = await ui.select(title, all, { signal });
		if (pick === undefined) return undefined;
		const i = all.lastIndexOf(pick);
		if (i === all.length - 1) {
			const own = await ui.input?.(title, "", { signal });
			return typeof own === "string" && own.trim() ? own.trim() : undefined;
		}
		return i >= 0 ? q.options[i]?.answer : undefined;
	} catch {
		return undefined;
	}
}
const CATCH_UP_MAX = 40_000;
/** pi's summarization prompt (core/compaction/utils.js SUMMARIZATION_SYSTEM_PROMPT) starts so. */
const PI_SUMMARY_PROMPT = "You are a context summarization assistant";
/** Put before a message pi sends again after a failed turn that had reached agy (its auto-retry). */
export const RETRY_NOTE = "[pi retried the previous message; Antigravity may already have received it]";
/** How much of the model's context window pi's summary prompt may fill (at pi's 4 characters a token): boundSummaryPrompt. */
const SUMMARY_WINDOW_SHARE = 0.5;
const SUMMARY_INTERRUPTED = Symbol("summary interrupted");
const SUMMARY_LEFT_OUT = "[The start of this conversation is left out: it was too long to summarize at once.]\n";
/** Put before a summary of a prompt boundSummaryPrompt shortened: what it does not cover, said by Deckhand, not left to agy. */
export const SUMMARY_TRUNCATED_NOTE = "[Deckhand: the earliest part of this conversation was too long to summarize and is not in this summary.]\n\n";
/** A summary's whole limit, in compactTimeoutMs (each of which is also how long agy may go without an update). */
const SUMMARY_CAP_FACTOR = 4;

/**
 * pi's summary prompt within `max` characters: when longer, the start of its conversation (between
 * pi's markers) is left out and its end kept, so a transcript larger than agy's window can still be
 * summarized and cut. A prompt without pi's markers is sent whole.
 */
export function boundSummaryPrompt(text: string, max: number): string {
	if (text.length <= max) return text;
	for (const [open, close] of [["<conversation>\n", "\n</conversation>"], ["# Conversation\n", "\n\n# Instructions"]]) {
		const a = text.indexOf(open), b = text.lastIndexOf(close);
		if (a < 0 || b < a + open.length) continue;
		const start = a + open.length;
		const keep = Math.max(0, max - (text.length - (b - start)) - SUMMARY_LEFT_OUT.length);
		return text.slice(0, start) + SUMMARY_LEFT_OUT + text.slice(b - keep, b) + text.slice(b);
	}
	return text;
}

export const PI_THINKING_LEVELS = ["off", "minimal", "low", "medium", "high", "xhigh", "max"] as const;
export type PiThinkingLevel = (typeof PI_THINKING_LEVELS)[number];
export type PiThinkingLevelMap = Partial<Record<PiThinkingLevel, string | null>>;

/**
 * Maps agy's advertised `thought_level` values to pi's `thinkingLevelMap`.
 * pi only exposes `xhigh` / `max` when present in `thinkingLevelMap`, and hides any level mapped
 * to `null`, so mirroring agy's options lets pi offer `xhigh` (and omit levels agy does not have).
 */
export function thinkingLevelMapOf(thinking: readonly string[]): PiThinkingLevelMap | undefined {
	const supported = new Set(thinking);
	if (!PI_THINKING_LEVELS.some((l) => supported.has(l))) return undefined;
	const map: PiThinkingLevelMap = {};
	for (const l of PI_THINKING_LEVELS) map[l] = supported.has(l) ? l : null;
	return map;
}

/** One pi model for an agy model. Thinking is on offer when agy has thought levels. */
export function piModel(
	m: { id: string; name: string; contextWindow?: number },
	reasoning: boolean,
	provider = PROVIDER_ID,
	account = "default",
	thinkingLevels?: readonly string[],
) {
	const where = account === "default" ? "Antigravity" : `Antigravity: ${account}`;
	const thinkingLevelMap = reasoning && thinkingLevels ? thinkingLevelMapOf(thinkingLevels) : undefined;
	return {
		id: m.id,
		name: m.id === DEFAULT_MODEL_ID ? `${where} (agy's default model)` : `${m.name} (${where})`,
		api: API,
		provider,
		baseUrl: "acp:agy",
		reasoning,
		...(thinkingLevelMap ? { thinkingLevelMap } : {}),
		input: ["text", "image"] as ("text" | "image")[],
		cost: { ...ZERO_COST },
		contextWindow: typeof m.contextWindow === "number" && m.contextWindow > 0 ? m.contextWindow : CONTEXT_WINDOW,
		maxTokens: MAX_TOKENS,
	};
}

export type PiModel = ReturnType<typeof piModel>;

/** The model list: `default` first, then the account's, without duplicates. */
export function modelList(
	models: AgyModel[],
	thinking: string[],
	provider = PROVIDER_ID,
	account = "default",
	contextWindows?: ReadonlyMap<string, number>,
	thinkingByModel?: ReadonlyMap<string, readonly string[]>,
): PiModel[] {
	const levelsFor = (id: string) => thinkingByModel?.get(id) ?? thinking;
	const seen = new Set([DEFAULT_MODEL_ID]);
	const defLevels = levelsFor(DEFAULT_MODEL_ID);
	const out = [
		piModel({ id: DEFAULT_MODEL_ID, name: "default", contextWindow: contextWindows?.get(DEFAULT_MODEL_ID) }, defLevels.length > 0, provider, account, defLevels),
	];
	for (const m of models)
		if (!seen.has(m.id)) {
			seen.add(m.id);
			const lvls = levelsFor(m.id);
			out.push(piModel({ ...m, contextWindow: contextWindows?.get(m.id) }, lvls.length > 0, provider, account, lvls));
		}
	return out;
}

// ---- the transcript ----

const textOf = (content: unknown): string =>
	typeof content === "string" ? content : Array.isArray(content) ? content.filter((b: any) => b?.type === "text").map((b: any) => String(b.text ?? "")).join("\n") : "";

/** A user message as ACP prompt blocks (text and images). */
export function userBlocks(m: any): any[] {
	if (typeof m?.content === "string") return m.content ? [{ type: "text", text: m.content }] : [];
	if (!Array.isArray(m?.content)) return [];
	return m.content.flatMap((b: any) =>
		b?.type === "text" && b.text ? [{ type: "text", text: String(b.text) }] : b?.type === "image" && b.data && b.mimeType ? [{ type: "image", mimeType: b.mimeType, data: b.data }] : [],
	);
}

/** Whether this request is pi's own summarization (compaction, branch summary). */
export function isSummaryRequest(messages: any[]): boolean {
	const sys = messages.find((m) => m?.role === "system");
	return !!sys && textOf(sys.content).trimStart().startsWith(PI_SUMMARY_PROMPT);
}

/** pi's transcript up to the last answer, as text for a new agy session (the end kept). */
export function catchUpText(messages: any[]): string {
	const lines: string[] = [];
	for (const m of messages) {
		if (m?.role === "user") lines.push(`User: ${textOf(m.content)}`);
		else if (m?.role === "assistant") {
			const t = textOf(m.content);
			const calls = Array.isArray(m.content)
				? m.content
						.filter((b: any) => b?.type === "toolCall" && typeof b.name === "string")
						.map((b: any) => `[tool call: ${b.name}(${clip1(JSON.stringify(b.arguments ?? {}), 200)})]`)
				: [];
			const part = [t, ...calls].filter(Boolean).join("\n");
			if (part) lines.push(`Assistant: ${part}`);
		} else if (m?.role === "toolResult") {
			const name = typeof m.toolName === "string" && m.toolName ? m.toolName : "tool";
			const body = clip1(textOf(m.content), 500);
			lines.push(`Tool result (${name}${m.isError ? ", error" : ""}): ${body}`);
		}
	}
	let body = lines.join("\n\n");
	if (body.length > CATCH_UP_MAX) body = `…${body.slice(-CATCH_UP_MAX)}`;
	return `[The conversation so far, from pi's transcript (an earlier part was answered elsewhere):]\n${body}\n[End of the earlier conversation. The new message follows.]`;
}

/** What one answer this provider produced was: its timestamp, and whether it completed. */
export interface Produced {
	ts: number;
	ok: boolean;
}

/** `prior`: the transcript up to the last answer, for catch-up text if agy cannot pick its session up. */
export type TurnPlan = { error: string } | { blocks: any[]; mode: "continue" | "resume" | "fork" | "new"; resumeId?: string; forkId?: string; forkTs?: number; prior?: any[] };

/** Whether an agy session whose answers are `produced` holds exactly the turns up to the answer `ts` (only failed ones after it, which pi drops before a retry). */
export function endsAt(produced: Produced[] | undefined, ts: number): boolean {
	const i = produced?.findIndex((p) => p.ts === ts) ?? -1;
	return i >= 0 && produced!.slice(i + 1).every((p) => !p.ok);
}

/**
 * How a turn reaches agy. `continue`: agy's session is pi's transcript (endsAt its last answer).
 * `resume`: the last answer came from an agy session not open here (a restart, /resume, /fork),
 * and `resumable` says that session ends at that answer and nobody else holds it (lib/agy-ledger.ts;
 * without it, never). `fork`: the session ends at that answer but another live pi session holds it,
 * so agy forks a new session natively (session/fork). `new`: the first turn, or the transcript is
 * not agy's, or is not where its session stands (then with catchUpText first).
 */
export function planTurn(
	messages: any[],
	state: { acpSessionId?: string; produced: Produced[] } | undefined,
	provider = PROVIDER_ID,
	resumable?: (sessionId: string, ts: number) => boolean,
	forkable?: (sessionId: string, ts: number) => boolean,
): TurnPlan {
	const convo = messages.filter((m) => m?.role !== "system");
	let last = -1;
	for (let i = convo.length - 1; i >= 0; i--)
		if (convo[i].role === "assistant") {
			last = i;
			break;
		}
	const tail = convo.slice(last + 1);
	const blocks = tail.filter((m) => m.role === "user").flatMap(userBlocks);
	const trailingTools = tail.filter((m) => m.role === "toolResult");
	if (blocks.length === 0 && trailingTools.length === 0) return { error: "Antigravity: there is no new message to send" };
	if (trailingTools.length > 0) {
		// Unparked tool results (e.g. after a restart or dropped session): carry them (and any trailing user/Deckhand messages) into a fresh session.
		const summary = trailingTools
			.map((m) => `[Tool result for ${m.toolName || m.toolCallId || "tool"}${m.isError ? " (error)" : ""}]: ${textOf(m.content)}`)
			.join("\n\n");
		const prior = last >= 0 ? convo.slice(0, last + 1) : [];
		return {
			blocks: [
				...(prior.length ? [{ type: "text", text: catchUpText(prior) }] : []),
				{ type: "text", text: `${summary}\n\nContinue from these tool results.` },
				...blocks,
			],
			mode: "new",
		};
	}
	if (last < 0) return { blocks, mode: "new" };
	const answer = convo[last];
	if (answer.provider === provider && typeof answer.responseId === "string" && answer.responseId) {
		const prior = convo.slice(0, last + 1);
		if (state?.acpSessionId === answer.responseId) {
			if (endsAt(state.produced, answer.timestamp)) return { blocks, mode: "continue", prior };
		} else if (resumable?.(answer.responseId, answer.timestamp)) return { blocks, mode: "resume", resumeId: answer.responseId, prior };
		else if (forkable?.(answer.responseId, answer.timestamp)) return { blocks, mode: "fork", forkId: answer.responseId, forkTs: answer.timestamp, prior };
	}
	return { blocks: [{ type: "text", text: catchUpText(convo.slice(0, last + 1)) }, ...blocks], mode: "new" };
}

// ---- the stream pi reads (pi-ai's AssistantMessageEventStream, utils/event-stream.js) ----

/** An async-iterable event queue with `result()`, as pi's agent loop reads a provider's stream. */
export class EventStream {
	private queue: any[] = [];
	private waiting: ((r: IteratorResult<any>) => void)[] = [];
	private done = false;
	private resolveResult!: (m: any) => void;
	private readonly final = new Promise<any>((r) => (this.resolveResult = r));
	push(e: any) {
		if (this.done) return;
		if (e.type === "done" || e.type === "error") {
			this.done = true;
			this.resolveResult(e.type === "done" ? e.message : e.error);
		}
		const w = this.waiting.shift();
		if (w) w({ value: e, done: false });
		else this.queue.push(e);
	}
	end() {
		this.done = true;
		for (const w of this.waiting.splice(0)) w({ value: undefined, done: true });
	}
	async *[Symbol.asyncIterator]() {
		while (true) {
			if (this.queue.length) yield this.queue.shift();
			else if (this.done) return;
			else {
				const r = await new Promise<IteratorResult<any>>((res) => this.waiting.push(res));
				if (r.done) return;
				yield r.value;
			}
		}
	}
	result() {
		return this.final;
	}
}

/** Builds one assistant message and its events: text and thinking blocks, balanced. */
class Answer {
	readonly msg: any;
	private cur: { type: "text" | "thinking"; index: number } | undefined;
	readonly stream: EventStream;
	started = false;
	constructor(model: any, stream: EventStream) {
		this.stream = stream;
		this.msg = {
			role: "assistant",
			content: [],
			api: model.api ?? API,
			provider: model.provider ?? PROVIDER_ID,
			model: model.id,
			usage: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } },
			stopReason: "pending",
			timestamp: Date.now(),
		};
	}
	start() {
		if (this.started) return;
		this.started = true;
		this.stream.push({ type: "start", partial: this.msg });
	}
	private open(type: "text" | "thinking") {
		this.start();
		if (this.cur?.type === type) return this.cur.index;
		this.close();
		this.msg.content.push(type === "text" ? { type: "text", text: "" } : { type: "thinking", thinking: "" });
		this.cur = { type, index: this.msg.content.length - 1 };
		this.stream.push({ type: `${type}_start`, contentIndex: this.cur.index, partial: this.msg });
		return this.cur.index;
	}
	close() {
		if (!this.cur) return;
		const { type, index } = this.cur;
		const block = this.msg.content[index];
		this.stream.push({ type: `${type}_end`, contentIndex: index, content: type === "text" ? block.text : block.thinking, partial: this.msg });
		this.cur = undefined;
	}
	text(delta: string) {
		if (!delta) return;
		const i = this.open("text");
		this.msg.content[i].text += delta;
		this.stream.push({ type: "text_delta", contentIndex: i, delta, partial: this.msg });
	}
	thinking(delta: string) {
		if (!delta) return;
		const i = this.open("thinking");
		this.msg.content[i].thinking += delta;
		this.stream.push({ type: "thinking_delta", contentIndex: i, delta, partial: this.msg });
	}
	/** A line of agy's activity, in the thinking (on a line of its own). */
	note(line: string) {
		const i = this.cur?.type === "thinking" ? this.cur.index : -1;
		const prev = i >= 0 ? String(this.msg.content[i].thinking) : "";
		this.thinking(`${prev && !prev.endsWith("\n") ? "\n" : ""}${line}\n`);
	}
	/** Emits a complete pi `toolCall` block (used when bridging an agy MCP tool call into pi). */
	toolCall(id: string, name: string, args: Record<string, unknown>) {
		this.start();
		this.close();
		const block = { type: "toolCall", id, name, arguments: args };
		this.msg.content.push(block);
		const index = this.msg.content.length - 1;
		this.stream.push({ type: "toolcall_start", contentIndex: index, partial: this.msg });
		this.stream.push({ type: "toolcall_delta", contentIndex: index, delta: JSON.stringify(args), partial: this.msg });
		this.stream.push({ type: "toolcall_end", contentIndex: index, toolCall: block, partial: this.msg });
	}
	/** Before the answer to a follow-up prompt: the text so far ends in a blank line. */
	gap() {
		const last = [...this.msg.content].reverse().find((b: any) => b.type === "text");
		if (!last?.text) return;
		const t = String(last.text);
		this.text(t.endsWith("\n\n") ? "" : t.endsWith("\n") ? "\n" : "\n\n");
	}
	finish(stopReason: string, errorMessage?: string) {
		this.close();
		this.msg.stopReason = stopReason;
		if (errorMessage) this.msg.errorMessage = errorMessage;
		if (stopReason === "error" || stopReason === "aborted") this.stream.push({ type: "error", reason: stopReason, error: this.msg });
		else this.stream.push({ type: "done", reason: stopReason, message: this.msg });
		this.stream.end();
	}
}

/** Whether an ACP usage update actually reports occupancy, not just capacity. */
function hasContextUsage(u: any): boolean {
	const used = typeof u.used === "number" ? u.used : u.contextTokens;
	return typeof used === "number" && Number.isFinite(used) && used >= 0;
}

const clip1 = (s: unknown, n = 120) => {
	const t = String(s ?? "").replace(/\s+/g, " ").trim();
	return t.length > n ? `${t.slice(0, n - 1)}…` : t;
};

/** ACP usage (PromptResponse.usage) as summed for a turn. */
type AcpTokens = { inputTokens: number; outputTokens: number; cachedReadTokens: number; cachedWriteTokens: number };
const noTokens = (): AcpTokens => ({ inputTokens: 0, outputTokens: 0, cachedReadTokens: 0, cachedWriteTokens: 0 });
/** Adds agy's PromptResponse.usage `u` to `to`. */
function addTokens(to: AcpTokens, u: any) {
	for (const k of Object.keys(to) as (keyof AcpTokens)[]) if (typeof u?.[k] === "number" && Number.isFinite(u[k]) && u[k] > 0) to[k] += u[k];
}

/**
 * Maps agy's usage onto pi's `AssistantMessage.usage`:
 * - `input`/`output`/`cacheRead`/`cacheWrite` carry agy's per-turn `PromptResponse.usage` (so pi's
 *   session totals stay accurate in interactive tabs).
 * - `totalTokens` is what pi's `calculateContextTokens()` reads for the context-window meter and
 *   auto-compaction (`usage.totalTokens || input + output + cacheRead + cacheWrite`). Because agy's
 *   `PromptResponse.usage` sums every internal tool-call inference step in one turn (which can reach
 *   10M+ tokens on a long turn), we prefer ACP `usage_update.used` (the exact current context window
 *   occupancy), falling back to a per-round average only when no `usage_update` arrived and a turn
 *   ran multiple internal inference rounds (3+) or exceeded the context window.
 * - When `boundToWindow` is true (subagent/headless sessions), `input + cacheRead` is scaled/populated
 *   to match `totalTokens` so downstream runners such as `pi-subagents` (which compute context window
 *   as `input + cacheRead`, ignoring `totalTokens`) report real occupancy instead of multi-step sums.
 * - `agyActual` ({input, output, cacheRead, cacheWrite}): the turn's real token counts plus `extra`
 *   (agy's /compact calls in the turn and since the last one, and failed summaries), only when they
 *   differ from the fields above. Deckhand's Usage (src/core/usage_pi.odin) prefers it; pi does not
 *   read it. pi's own summaries are not in it: pi keeps their usage on its compaction entries.
 */
export function usageOf(u: any, contextUsed?: number, inferenceRounds = 1, contextWindow = CONTEXT_WINDOW, boundToWindow = false, extra?: AcpTokens) {
	const n = (x: unknown) => (typeof x === "number" && Number.isFinite(x) && x > 0 ? Math.round(x) : 0);
	let input = n(u?.inputTokens), cacheRead = n(u?.cachedReadTokens);
	const output = n(u?.outputTokens), cacheWrite = n(u?.cachedWriteTokens);
	const sum = input + cacheRead + cacheWrite + output;
	const used = typeof contextUsed === "number" && Number.isFinite(contextUsed) && contextUsed >= 0 ? Math.round(contextUsed) : undefined;
	const rounds = Math.max(1, Math.round(inferenceRounds));
	const cap = contextWindow > 0 ? contextWindow : CONTEXT_WINDOW;
	const totalTokens =
		used !== undefined
			? used
			: sum > 0 && (rounds >= 3 || sum > cap)
				? Math.min(cap, Math.round(sum / rounds))
				: sum;
	if (boundToWindow) {
		const rawWindow = input + cacheRead;
		if (rawWindow > totalTokens) {
			if (totalTokens <= 0) {
				input = 0;
				cacheRead = 0;
			} else {
				const scaledInput = Math.min(totalTokens, Math.round((totalTokens * input) / rawWindow));
				input = scaledInput;
				cacheRead = totalTokens - scaledInput;
			}
		} else if (rawWindow === 0 && totalTokens > 0) {
			cacheRead = totalTokens;
		}
	}
	const out: Record<string, unknown> = { input, output, cacheRead, cacheWrite, totalTokens, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } };
	const actual = {
		input: n(u?.inputTokens) + n(extra?.inputTokens),
		output: output + n(extra?.outputTokens),
		cacheRead: n(u?.cachedReadTokens) + n(extra?.cachedReadTokens),
		cacheWrite: cacheWrite + n(extra?.cachedWriteTokens),
	};
	if (actual.input !== input || actual.output !== output || actual.cacheRead !== cacheRead || actual.cacheWrite !== cacheWrite) out.agyActual = actual;
	return out as { input: number; output: number; cacheRead: number; cacheWrite: number; totalTokens: number; cost: typeof ZERO_COST & { total: number }; agyActual?: typeof actual };
}

// ---- the provider ----

/** What pi's model registry offers an extension (ctx.modelRegistry), as far as this uses it. */
export interface Registry {
	refresh(o: { providers: string[]; allowNetwork?: boolean }): Promise<unknown>;
}

export interface AntigravityOptions {
	agyPath: string;
	/** The folder agy works in (the pi session's cwd). */
	cwd: () => string;
	env?: NodeJS.ProcessEnv;
	/** This provider's id and account (lib/agy-accounts.ts: one provider per account). */
	providerId?: string;
	account?: string;
	/**
	 * How agy starts for this account, given the key pi resolved (API-key accounts): its arguments
	 * (the profile), environment, sign-in method and what a missing sign-in says.
	 */
	launch?: (
		apiKey: string | undefined,
		opts?: { denyListPath?: string; noTools?: boolean; autoCompactThreshold?: number },
	) => { args?: string[]; env?: NodeJS.ProcessEnv; authMethod?: string; signInHint?: string; makeRunDir?: () => string; deckhandFirstHook?: boolean };
	/** agy's error made actionable (SUBSCRIPTION_REQUIRED and the like). */
	explain?: (message: string) => string;
	/** The credential is an API key in pi's credential store (`/login <provider>`), not agy's own sign-in. */
	keyAuth?: boolean;
	/** The tab's status line: agy's current activity, undefined to clear. */
	status?: (text: string | undefined) => void;
	spawnImpl?: Parameters<typeof AgySession.open>[0]["spawnImpl"];
	cancelWaitMs?: number;
	compactTimeoutMs?: number;
	/** Override post-tool settle window before mid-turn auto-compaction cancels (tests); defaults to MID_TURN_SETTLE_MS. */
	midTurnSettleMs?: number;
	/** Override agy shutdown wait/grace durations (tests); defaults to CLOSE_STDIN_WAIT_MS / CLOSE_TERM_GRACE_MS. */
	closeTimes?: CloseTimes;
	/** Idle duration in ms before closing an idle agy process to reclaim RAM (defaults to DEFAULT_IDLE_TIMEOUT_MS; 0 disables). */
	idleTimeoutMs?: number;
	compactionThreshold?: (modelId: string, contextWindow: number) => number | undefined;
	/** Where the record of agy's sessions lives (lib/agy-ledger.ts; the account profile's). Without it, no session is ever resumed from a transcript. */
	ledgerDir?: string;
	/** The account profile's geminiHome folder (where `config/plugins/deckhand-skills/skills` lives). */
	profileDir?: string;
	/**
	 * How agy's requests are judged during a turn (lib/agy-approvals.ts), read for each request: the
	 * tab's UI, its folder, read-only, the account's approvals mode. Default: no UI, the session's
	 * folder, PI_KIT_READONLY, `allow`.
	 */
	approvals?: () => Omit<ApprovalContext, "signal">;
	/** Told agy's models, its thinking levels and their count (without `default`) whenever a list with models arrives. */
	onModels?: (count: number, models: AgyModel[], thinking: string[]) => void;
	/** Told a single model's live thinking levels when observed via selectModel / config_option_update. */
	onModelThinking?: (modelId: string, thinking: string[]) => void;
	/** The models /model shows until agy lists them (the account's cached list: agy-accounts cachedModels). */
	initialModels?: { models: AgyModel[]; thinking: string[]; thinkingByModel?: Record<string, string[]> };
	/** agy opened a session for this account (it authenticated): the account's sign-in is known to work. */
	onOpened?: () => void;
	/** Told agy's reported version (`initialize`'s `agentInfo.version`) whenever a session opens. */
	onVersion?: (version: string) => void;
	/** Optional deferred (`exposure: "deferred"`) pi tools from `pi.getAllTools()`. */
	getExtraPiTools?: () => { deferred: PiToolDef[] };
	/** Direct executor for `exposure: "deferred"` pi tools (invokes `ctx.executeTool()` without registering any extra Pi tool). */
	executeDeferredTool?: (name: string, args: Record<string, unknown>, signal?: AbortSignal) => Promise<McpCallResult>;
	/** Optional fallback proxy tool name for tests that simulate deferred calls via a parked pi `toolUse` leg. */
	deferredProxyTool?: string;
	/** Max ms to wait at a turn boundary for `agy` to re-fetch `tools/list` after `notifications/tools/list_changed` (default 1500). */
	listChangedWaitMs?: number;
	/** Optional atomic deny-file writer override for tests. */
	writeDenyFile?: (tmp: string, dest: string, content: string) => void;
	/** Optional bridge factory override for tests (e.g. holding a turn across closeAll). */
	createBridge?: typeof createPiToolBridge;
	/** Called when `agy` auto-compacts mid-turn or at `end_turn` (`piWillEmitCompact`: true when deferred or pi's post-turn threshold hook will also record a compaction). */
	onCompacted?: (info: { sessionId: string; piWillEmitCompact: boolean }) => void;
	/** When true, bound `usage.input + usage.cacheRead` to context occupancy so subagent runners report real window usage instead of multi-step sums (default: `isSubagentChild`). */
	windowBoundedUsage?: () => boolean;
	/** Whether the current project folder is trusted for loading `<project>/.deckhand/agents/*.md`. */
	projectTrusted?: () => boolean;
}

interface ParkedCall {
	id: string;
	name: string;
	args: Record<string, unknown>;
	resolve: (r: McpCallResult) => void;
}

interface ActiveTurn {
	/** The currently open pi Answer stream, or undefined while parked waiting for pi to run bridged tool(s). */
	answer: Answer | undefined;
	/** Turn-scoped AbortSignal aborted on turn abort or turn finally (read dynamically by session-lived MCP callbacks). */
	signal: AbortSignal;
	/** Clears this turn's pending post-tool mid-turn compaction settle timer. */
	clearMidTurnSettle(): void;
	/** AbortSignal for the currently open pi leg. */
	legSignal?: AbortSignal;
	legAbortListener?: () => void;
	/** Parked MCP tools/call promises awaiting pi toolResult delivery, keyed by toolCallId. */
	parked: Map<string, ParkedCall>;
	/** In-flight direct deferred tool executions (aborted on turn abort/end; blocks mid-turn and end-of-turn compaction). */
	deferredInFlight: Set<AbortController>;
	/** MCP calls waiting to be flushed into a pi `toolUse` turn. */
	queued: ParkedCall[];
	flushTimer?: NodeJS.Timeout;
	aborted: boolean;
	compacting?: boolean;
	/** True once a mid-turn auto-compaction cancel has been issued on the current leg. */
	midTurnCancelling?: boolean;
	/** Enqueues a bridged MCP tool call on this active turn and schedules flushing it to pi. */
	enqueue: (call: ParkedCall) => void;
	/** Aborts the turn: cancels agy, settles any parked MCP promises with error, wakes the turn loop. */
	abort: (reason?: string) => void;
	/** Attaches a new pi Answer leg and delivers matching toolResults to unpark agy. */
	resume: (answer: Answer, signal: AbortSignal | undefined, results: { toolCallId: string; content: McpCallResult["content"]; isError?: boolean }[], steerText: string, noteText?: string) => void;
	/** Resolves once the background agy turn has completely cleaned up. */
	done: Promise<void>;
}

interface SessionState {
	agy?: AgySession;
	acpSessionId?: string;
	produced: Produced[];
	/** The running turn's handler for agy's session updates and its requests of the client. */
	sink?: { update: (u: any) => void; answer: (method: string, params: any) => Promise<any> };
	busy: boolean;
	/** Set by `closeAll` / `killAll`: prevents any suspended turn from starting a new agy or creating new temp dirs. */
	closed?: boolean;
	waitingForQuestion?: boolean;
	/** Occupancy high-water mark after a compaction that didn't verify a reduction. */
	compactHighWater?: number;
	/** Last observed context occupancy from `usage_update`, used to detect native `agy` auto-compaction drops. */
	observedContextUsed?: number;
	/** `AGY_CLI_AUTO_COMPACT_OVERRIDE` value the live `st.agy` process was spawned with. */
	autoCompactThreshold?: number;
	/** Last desired native auto-compact threshold we attempted to sync for (guards against recycle loops). */
	autoCompactSyncedFor?: number | null;
	/** One-shot auto-compaction result awaiting pi's immediate post-turn threshold hook. */
	pendingAutoCompaction?: { responseId: string; timestamp: number; beforeUsed?: number };
	/** The blocks of the last turn that reached agy (session/prompt went out) and failed. */
	failedSent?: string;
	/** Local MCP bridge exposing pi's active extension tools to agy. */
	bridge?: PiToolBridge;
	/** Standalone per-session `deny-tools` holder used in no-delegation sessions when no bridge exists. */
	denyFile?: DenyListFile;
	/** Whether the live `st.agy` session was opened with `st.bridge` mounted in `mcpServers`. */
	bridgeMounted?: boolean;
	/** Whether the current live `agy` launch installed the managed `deckhand-first` PreToolUse hook. */
	deckhandFirstHook?: boolean;
	/** Names of currently active pi tools bridged directly as native pi toolCalls. */
	activeTools?: Set<string>;
	/** Names of currently bridged `exposure: "deferred"` pi tools routed via `deferredProxyTool`. */
	deferredTools?: Set<string>;
	/** SHA-256 hashes of non-volatile pi system prompt sections delivered via systemPrompt.append at session start/fork (survives compaction). */
	baseSectionHashes?: SectionHashes;
	/** SHA-256 hashes of non-volatile pi system prompt sections last delivered to this agy session. */
	lastSectionHashes?: SectionHashes;
	/** Whether we already emitted a thinking note that this agy cannot refresh stale tools via session/resume. */
	staleToolsWarned?: boolean;
	/** Whether we already attempted a session/resume remount for the current stale bridge state without seeing a fresh tools/list. */
	bridgeRemountTried?: boolean;
	/** Active (possibly parked) agy turn for this pi session. */
	activeTurn?: ActiveTurn;
	/** Idle reaper timer closing an idle agy process while keeping acpSessionId/ledger intact for transparent resume. */
	idleTimer?: ReturnType<typeof setTimeout>;
	/** In-flight idle/drop close promise awaited before re-opening/resuming or releasing locks on closeAll. */
	closingAgy?: Promise<void>;
	/** All agy sessions currently being closed asynchronously (reapIdle / drop) so killAll() can SIGTERM them too. */
	closingAgys?: Set<AgySession>;
	/** Monotonic counter for synthetic pi toolCallIds emitted for bridged MCP calls. */
	toolCallSeq: number;
}

type CompactResult = {
	status: "compacted" | "unverified" | "noop" | "unsupported" | "cancelled" | "timeout" | "error";
	beforeUsed?: number;
	afterUsed?: number;
	summary: string;
	/** The /compact call's own PromptResponse.usage. */
	usage?: any;
};

export function compactionNotice(r: CompactResult | { status: "no-session" | "busy" | "waiting" }): string {
	switch (r.status) {
		case "compacted": {
			const tokens = (n: number) => n.toLocaleString("en-US");
			if (r.afterUsed !== undefined)
				return `Antigravity compacted context (${r.beforeUsed === undefined ? "" : `${tokens(r.beforeUsed)} → `}${tokens(r.afterUsed)} tokens)`;
			return r.beforeUsed === undefined
				? "Antigravity compacted context (new occupancy appears on the next turn)"
				: `Antigravity compacted context (was ${tokens(r.beforeUsed)} tokens; new occupancy appears on the next turn)`;
		}
		case "unverified": return "Antigravity returned from /compact without reporting the new context usage";
		case "noop": return "Antigravity compaction did not reduce context usage";
		case "unsupported": return "Antigravity /compact is unavailable in this agent mode; use /compact to compact via pi";
		case "cancelled": return "Antigravity compaction cancelled";
		case "timeout": return "Antigravity compaction timed out";
		case "error": return "Antigravity could not compact context";
		case "no-session": return "No live Antigravity session on this branch";
		case "busy": return "Antigravity is busy; try compacting after the turn finishes";
		case "waiting": return "Antigravity is waiting for your answer; answer before compacting";
	}
}

class SessionClosedError extends Error {
	constructor() {
		super("Antigravity session closed");
	}
}

/** The provider, its live model list and the agy sessions it holds. */
export function createAntigravity(o: AntigravityOptions) {
	const pid = o.providerId ?? PROVIDER_ID, account = o.account ?? "default";
	const explain = o.explain ?? ((m: string) => m);
	const contextWindows = new Map<string, number>();
	const thinkingByModel = new Map<string, string[]>(
		Object.entries(o.initialModels?.thinkingByModel ?? {}).filter(([, v]) => Array.isArray(v) && v.length > 0).map(([k, v]) => [k, [...v]]),
	);
	let lastAgyModels: AgyModel[] = o.initialModels?.models ?? [];
	let lastThinking: string[] = o.initialModels?.thinking ?? [];
	let models: PiModel[] = modelList(lastAgyModels, lastThinking, pid, account, contextWindows, thinkingByModel);
	let registry: Registry | undefined;
	const sessions = new Map<string, SessionState>();
	const ledger: Ledger | undefined = o.ledgerDir ? fileLedger(o.ledgerDir) : undefined;
	const idleTimeoutMs = o.idleTimeoutMs === undefined ? DEFAULT_IDLE_TIMEOUT_MS : o.idleTimeoutMs;
	/** agy's tokens spent outside a turn (a manual /compact, a failed summary pi drops): on the next turn's `usage.agyActual`. */
	const unbilled = noTokens();
	/** The agy sessions writing pi's summaries (summarize), for closeAll and killAll. */
	const summaries = new Set<AgySession>();
	/** Set by permanent closeAll / killAll: prevents late turns or callbacks on a torn-down provider. */
	let disposed = false;
	const auth = { type: "api_key" as const, source: `agy (${o.agyPath})` };

	const setModels = async (list: AgyModel[], thinking: string[]) => {
		if (disposed) return false;
		lastAgyModels = list;
		lastThinking = thinking;
		const next = modelList(list, thinking, pid, account, contextWindows, thinkingByModel);
		if (next.length > 1) o.onModels?.(next.length - 1, list, thinking);
		if (JSON.stringify(next) === JSON.stringify(models)) return false;
		models = next;
		// pi reads getModels() again when it recomposes the provider (ModelRuntime.refresh)
		await registry?.refresh({ providers: [pid], allowNetwork: false }).catch(() => {});
		return true;
	};

	const noteContextWindow = (modelId: string, size: number | undefined) => {
		if (disposed) return;
		if (!(typeof size === "number" && Number.isFinite(size) && size > 0)) return;
		const rounded = Math.round(size);
		if (contextWindows.get(modelId) === rounded) return;
		contextWindows.set(modelId, rounded);
		const next = modelList(lastAgyModels, lastThinking, pid, account, contextWindows, thinkingByModel);
		if (JSON.stringify(next) === JSON.stringify(models)) return;
		models = next;
		void registry?.refresh({ providers: [pid], allowNetwork: false }).catch(() => {});
	};

	const noteThinkingLevels = (modelId: string | undefined, levels: readonly string[]) => {
		if (disposed) return;
		if (!modelId || levels.length === 0) return;
		const prev = thinkingByModel.get(modelId);
		if (prev && prev.length === levels.length && prev.every((v, i) => v === levels[i])) return;
		const copy = [...levels];
		thinkingByModel.set(modelId, copy);
		o.onModelThinking?.(modelId, copy);
		const next = modelList(lastAgyModels, lastThinking, pid, account, contextWindows, thinkingByModel);
		if (JSON.stringify(next) === JSON.stringify(models)) return;
		models = next;
		void registry?.refresh({ providers: [pid], allowNetwork: false }).catch(() => {});
	};

	const ensureNoDelegateDenyFile = (st: SessionState) => {
		if (st.bridge || !noDelegationSession()) return;
		try {
			st.denyFile ??= createDenyListFile({ noDelegate: true, writeDenyFile: o.writeDenyFile });
		} catch {
			throw new Error(NO_DELEGATE_DENY_WRITE_ERROR);
		}
		const ok = st.denyFile.update(deniedAgyBuiltins(() => false, { noDelegate: true }));
		if (!ok && !st.denyFile.ready) {
			st.denyFile.cleanupSync();
			st.denyFile = undefined;
			throw new Error(NO_DELEGATE_DENY_WRITE_ERROR);
		}
	};

	const clearIdleClose = (st: SessionState) => {
		if (st.idleTimer) {
			clearTimeout(st.idleTimer);
			st.idleTimer = undefined;
		}
	};

	const trackClose = (st: SessionState, agy: AgySession) => {
		const set = (st.closingAgys ??= new Set());
		set.add(agy);
		const prev = st.closingAgy;
		const one = agy.close().catch(() => {}).finally(() => {
			set.delete(agy);
		});
		const chain = (prev ? prev.then(() => one) : one).finally(() => {
			if (st.closingAgy === chain) st.closingAgy = undefined;
		});
		st.closingAgy = chain;
	};

	const reapIdle = (st: SessionState) => {
		st.idleTimer = undefined;
		if (st.closed || st.busy || st.activeTurn || st.waitingForQuestion || !st.agy?.conn.alive) return;
		if (st.agy.initialize?.agentCapabilities?.sessionCapabilities?.resume == null && st.produced.length > 0) return;
		const agy = st.agy;
		st.agy = undefined;
		st.bridgeMounted = false;
		st.bridge?.disconnectClients();
		trackClose(st, agy);
	};

	const scheduleIdleClose = (st: SessionState) => {
		clearIdleClose(st);
		if (!(idleTimeoutMs > 0)) return;
		if (st.closed || st.busy || st.activeTurn || st.waitingForQuestion || !st.agy?.conn.alive) return;
		st.idleTimer = setTimeout(() => reapIdle(st), idleTimeoutMs);
		st.idleTimer.unref?.();
	};

	const drop = (st: SessionState) => {
		clearIdleClose(st);
		const a = st.agy;
		st.agy = undefined;
		st.bridgeMounted = false;
		st.autoCompactThreshold = undefined;
		st.autoCompactSyncedFor = undefined;
		st.staleToolsWarned = false;
		st.pendingAutoCompaction = undefined;
		st.bridge?.disconnectClients();
		if (a) trackClose(st, a);
	};

	const collectBridgedTools = (context: any) => {
		// Active visible tools come strictly from extractPiTools(context), which already respects
		// pi's prepareLoadout hiddenDeclarations (e.g. codemode.mode: "only") and tracks dynamic
		// mid-session additions/removals via context.tools / toolsAdded / toolsRemoved.
		const activeMap = new Map<string, PiToolDef>();
		for (const t of extractPiTools(context)) activeMap.set(t.name, t);
		const extra = o.getExtraPiTools?.();
		const deferredList: PiToolDef[] = [];
		const seenDeferred = new Set<string>();
		if (o.executeDeferredTool || o.deferredProxyTool) {
			for (const t of extra?.deferred ?? []) {
				if (typeof t?.name === "string" && t.name && !EXCLUDED_TOOLS.has(t.name) && !activeMap.has(t.name) && !seenDeferred.has(t.name)) {
					seenDeferred.add(t.name);
					deferredList.push(t);
				}
			}
		}
		deferredList.sort((a, b) => a.name.localeCompare(b.name));
		const activeList = [...activeMap.values()];
		return {
			bridgedTools: [...activeList, ...deferredList],
			activeNames: new Set(activeList.map((t) => t.name)),
			deferredNames: new Set(deferredList.map((t) => t.name)),
		};
	};

	interface BridgeSnapshot {
		tools: PiToolDef[];
		activeTools: Set<string>;
		deferredTools: Set<string>;
		rawActiveTools: Set<string>;
		rawDeferredTools: Set<string>;
		planDeferredTools: ReadonlySet<string> | undefined;
		instructionsFor: (deckhandFirstHook: boolean, omittedOverride?: readonly string[]) => string | undefined;
	}

	/**
	 * Builds one immutable bridge snapshot per accepted leg so wire tools, routing name sets,
	 * and MCP initialize / session systemPrompt instructions all derive from the exact same plan.
	 */
	const buildBridgeSnapshot = (
		context: any,
		nativePluginSkills: ReadonlySet<string> | undefined,
		isChild: boolean,
		noDelegation: boolean,
		subagentMcpServers: readonly string[] | undefined,
	): BridgeSnapshot => {
		const collected = collectBridgedTools(context);
		const tools = isChild
			? filterToolsForSubagentMcp(collected.bridgedTools, subagentMcpServers)
			: collected.bridgedTools;
		const allowedNames = new Set(tools.map((t) => t.name));
		const rawActiveTools = new Set([...collected.activeNames].filter((n) => allowedNames.has(n)));
		const rawDeferredTools = new Set([...collected.deferredNames].filter((n) => allowedNames.has(n)));
		const planDeferredTools = rawDeferredTools.size > 0 ? rawDeferredTools : undefined;
		const plan = planBridgeTools(tools, { deferredTools: planDeferredTools });
		const directNames = new Set(plan.direct.map((t) => t.name));
		const activeTools = new Set([...rawActiveTools].filter((n) => directNames.has(n)));
		const deferredTools = new Set([...rawDeferredTools].filter((n) => directNames.has(n)));
		const omittedTools = tools.length > 0 ? plan.omitted.map((t) => t.name) : undefined;
		const instructionsFor = (deckhandFirstHook: boolean, omittedOverride?: readonly string[]) =>
			extractPiSystemPrompt(
				context,
				tools,
				nativePluginSkills,
				omittedOverride ?? omittedTools,
				deckhandFirstHook,
				noDelegation,
				isChild,
				subagentMcpServers,
			);
		return { tools, activeTools, deferredTools, rawActiveTools, rawDeferredTools, planDeferredTools, instructionsFor };
	};

	const syncBridgeMetadata = (
		st: SessionState,
		snapshot: BridgeSnapshot,
		deckhandFirstHook = st.deckhandFirstHook === true,
	): string | undefined => {
		const bridge = st.bridge;
		if (!bridge) {
			st.activeTools = snapshot.activeTools;
			st.deferredTools = snapshot.deferredTools;
			return snapshot.instructionsFor(deckhandFirstHook);
		}
		const omitted = snapshot.tools.length > 0 ? bridge.omittedTools() : [];
		const instructions = snapshot.instructionsFor(deckhandFirstHook, omitted);
		bridge.setInstructions(instructions);
		st.activeTools = new Set([...snapshot.rawActiveTools].filter((n) => bridge.hasTool(n)));
		st.deferredTools = new Set([...snapshot.rawDeferredTools].filter((n) => bridge.hasTool(n)));
		return instructions;
	};

	const applySnapshotToExistingBridge = (
		st: SessionState,
		snapshot: BridgeSnapshot,
		deckhandFirstHook = st.deckhandFirstHook === true,
	): boolean => {
		const changed = st.bridge ? st.bridge.setTools(snapshot.tools, { deferredTools: snapshot.planDeferredTools }) : false;
		syncBridgeMetadata(st, snapshot, deckhandFirstHook);
		if (st.bridge) {
			if (changed) {
				st.staleToolsWarned = false;
				st.bridgeRemountTried = false;
			} else if (!st.bridge.isStale()) {
				st.bridgeRemountTried = false;
			}
		}
		return changed;
	};

	const createBridgeToolHandler = (st: SessionState) => (name: string, args: Record<string, unknown>): Promise<McpCallResult> => {
		const turn = st.activeTurn;
		if (!turn || turn.aborted || turn.compacting) return Promise.resolve({ content: [{ type: "text", text: "No active pi turn" }], isError: true });
		if (turn.midTurnCancelling) return Promise.resolve({ content: [{ type: "text", text: "Antigravity turn cancelled for auto-compaction" }], isError: true });
		const id = `agy_mcp_${++st.toolCallSeq}`;
		if (st.activeTools?.has(name)) {
			return new Promise<McpCallResult>((resolve) => turn.enqueue({ id, name, args, resolve }));
		}
		if (st.deferredTools?.has(name)) {
			if (o.executeDeferredTool) {
				const activeSignal = turn.signal;
				if (activeSignal.aborted) {
					return Promise.resolve({ content: [{ type: "text", text: "No active pi turn" }], isError: true });
				}
				const ac = new AbortController();
				const onTurnAbort = () => ac.abort();
				activeSignal.addEventListener("abort", onTurnAbort, { once: true });
				turn.deferredInFlight.add(ac);
				turn.clearMidTurnSettle();
				return Promise.resolve()
					.then(() => o.executeDeferredTool!(name, args, ac.signal))
					.catch((e) => ({
						content: [{ type: "text" as const, text: `Error running ${name}: ${(e as Error)?.message ?? e}` }],
						isError: true,
					}))
					.finally(() => {
						activeSignal.removeEventListener("abort", onTurnAbort);
						turn.deferredInFlight.delete(ac);
					});
			}
			if (o.deferredProxyTool) {
				return new Promise<McpCallResult>((resolve) =>
					turn.enqueue({ id, name: o.deferredProxyTool!, args: { name, arguments: args }, resolve }),
				);
			}
		}
		return Promise.resolve({ content: [{ type: "text", text: `Pi tool "${name}" is not currently callable` }], isError: true });
	};

	/**
	 * Applies a leg's `BridgeSnapshot` through one path across initial turns, subsequent turns,
	 * empty tool lists, and parked-turn resumption. Refresh waiting is exclusive to ordinary turn
	 * boundaries (`waitForRefresh: true`); parked resumption applies synchronously without blocking.
	 */
	function syncBridge(st: SessionState, snapshot: BridgeSnapshot, opts: { waitForRefresh: false }): { status: "ok"; warnStaleTools: false };
	function syncBridge(
		st: SessionState,
		snapshot: BridgeSnapshot,
		opts: {
			waitForRefresh: true;
			planMode: Exclude<TurnPlan, { error: string }>["mode"];
			noDelegation: boolean;
			activeTurn: ActiveTurn;
			signal?: AbortSignal;
		},
	): Promise<{ status: "ok"; warnStaleTools: boolean } | { status: "aborted" } | { status: "error"; message: string }>;
	function syncBridge(
		st: SessionState,
		snapshot: BridgeSnapshot,
		opts:
			| { waitForRefresh: false }
			| {
					waitForRefresh: true;
					planMode: Exclude<TurnPlan, { error: string }>["mode"];
					noDelegation: boolean;
					activeTurn: ActiveTurn;
					signal?: AbortSignal;
			  },
	):
		| { status: "ok"; warnStaleTools: false }
		| Promise<{ status: "ok"; warnStaleTools: boolean } | { status: "aborted" } | { status: "error"; message: string }> {
		if (!opts.waitForRefresh) {
			applySnapshotToExistingBridge(st, snapshot);
			return { status: "ok", warnStaleTools: false };
		}
		return (async () => {
			if (!st.bridge && snapshot.tools.length > 0) {
				let createdBridge: PiToolBridge;
				try {
					createdBridge = await (o.createBridge ?? createPiToolBridge)(
						snapshot.tools,
						createBridgeToolHandler(st),
						{
							instructions: snapshot.instructionsFor(st.deckhandFirstHook === true),
							deferredTools: snapshot.planDeferredTools,
							noDelegate: opts.noDelegation,
							denyFile: st.denyFile,
							writeDenyFile: o.writeDenyFile,
						},
					);
				} catch (e) {
					if (st.closed || opts.activeTurn.aborted || opts.signal?.aborted) return { status: "aborted" as const };
					return { status: "error" as const, message: explain((e as Error).message) };
				}
				if (st.closed || opts.activeTurn.aborted || opts.signal?.aborted) {
					await createdBridge.close().catch(() => {});
					return { status: "aborted" as const };
				}
				st.bridge = createdBridge;
				syncBridgeMetadata(st, snapshot);
				return { status: "ok" as const, warnStaleTools: false };
			}
			const changed = applySnapshotToExistingBridge(st, snapshot);
			let warnStaleTools = false;
			if (st.bridge && (changed || (st.bridge.isStale() && !st.staleToolsWarned)) && st.agy?.conn.alive && st.bridgeMounted) {
				// Wait briefly at a turn boundary so agy's McpManager.handleToolListChanged finishes
				// tools/list before session/prompt arrives (returns immediately if no client is connected).
				// Abortable via signal; skips re-waiting once this agy has already been warned as
				// non-refreshing until tools change again.
				await st.bridge.waitForRefresh(o.listChangedWaitMs ?? 1500, opts.signal);
				if (st.closed || opts.activeTurn.aborted || opts.signal?.aborted) return { status: "aborted" as const };
				if (st.bridge.isStale()) {
					// Fallback: if this agy did not re-list tools (or its MCP client disconnected / never
					// listed), re-mount via session/resume ONCE when resume is advertised and owned by this
					// session. Guarded by bridgeRemountTried to prevent reconnect loops.
					const canResume =
						opts.planMode === "continue" &&
						!!st.acpSessionId &&
						st.agy.initialize?.agentCapabilities?.sessionCapabilities?.resume != null &&
						(!ledger || ledger.free(st.acpSessionId, st));
					if (canResume && !st.bridgeRemountTried) {
						st.bridgeRemountTried = true;
						st.bridgeMounted = false;
					} else if (!st.staleToolsWarned) {
						st.staleToolsWarned = true;
						warnStaleTools = true;
					}
				} else {
					st.bridgeRemountTried = false;
				}
			}
			return { status: "ok" as const, warnStaleTools };
		})();
	}

	const resetSectionHashesOnCompact = (st: SessionState, agySessionId: string) => {
		if (ledger) {
			const base = ledger.resetSectionHashesToBase(agySessionId);
			st.baseSectionHashes = base ? { ...base } : undefined;
			st.lastSectionHashes = base ? { ...base } : undefined;
		} else {
			st.lastSectionHashes = st.baseSectionHashes ? { ...st.baseSectionHashes } : undefined;
		}
	};

	const effectiveContextWindow = (modelId: string, agySize: number | undefined, modelWindow: number | undefined) => {
		const reported = agySize ?? contextWindows.get(modelId);
		if (typeof modelWindow === "number" && modelWindow > 0 && typeof reported === "number" && reported > 0) return Math.min(modelWindow, reported);
		return modelWindow ?? reported ?? CONTEXT_WINDOW;
	};

	const parsePositiveInt = (v: unknown): number | undefined => {
		const n = typeof v === "number" ? v : typeof v === "string" && /^\d+$/.test(v.trim()) ? Number(v.trim()) : NaN;
		return Number.isSafeInteger(n) && n > 0 ? n : undefined;
	};

	const desiredAutoCompactThreshold = (modelId: string, agySize: number | undefined, modelWindow: number | undefined): number | undefined =>
		parsePositiveInt(o.compactionThreshold?.(modelId, effectiveContextWindow(modelId, agySize, modelWindow)));

	const hasMatchingNativeAutoCompact = (st: SessionState, agy: AgySession, threshold: number | undefined): boolean =>
		threshold !== undefined && st.autoCompactThreshold === threshold && supportsAutoCompactOverride(agy.agentVersion);

	const canAutoCompactViaSlash = (st: SessionState, agy: AgySession, threshold: number | undefined): boolean =>
		agy.supportsCompactCommand && !hasMatchingNativeAutoCompact(st, agy, threshold);

	const isNativeCompactDrop = (
		prev: number | undefined,
		used: number,
		threshold: number | undefined,
		window: number,
		nativeOverrideActive: boolean,
	): boolean => {
		if (prev === undefined || prev <= 0 || used <= 0 || used >= prev) return false;
		const defaultCeiling = Math.max(50_000, Math.floor(window * 0.45));
		const minPrev =
			threshold !== undefined && nativeOverrideActive
				? Math.max(10_000, Math.floor(threshold * 0.85))
				: threshold !== undefined
					? Math.min(defaultCeiling, Math.max(10_000, Math.floor(threshold * 0.85)))
					: defaultCeiling;
		if (prev < minPrev) return false;
		const minDrop = Math.min(20_000, Math.floor(minPrev * 0.4));
		return prev - used >= minDrop && used <= prev * 0.7;
	};

	/** Only the exact CLI command: any added text would turn it into an agent prompt. */
	async function runAgyCompact(
		st: SessionState,
		agy: AgySession,
		{ signal, timeoutMs, modelId, contextWindow = CONTEXT_WINDOW, beforeUsedHint }: { signal?: AbortSignal; timeoutMs: number; modelId: string; contextWindow?: number; beforeUsedHint?: number },
	): Promise<CompactResult> {
		const beforeUsed = agy.contextUsed && agy.contextUsed > 0 ? agy.contextUsed : beforeUsedHint ?? agy.contextUsed;
		let summary = "", prompted = false, sawUsageUpdate = false, sawToolCall = false, unexpected = false;
		if (st.closed || signal?.aborted) return { status: "cancelled", beforeUsed, summary };
		if (!agy.supportsCompactCommand) return { status: "unsupported", beforeUsed, summary };
		let interrupted: "cancelled" | "timeout" | "error" | undefined;
		let wake!: () => void;
		const interruption = new Promise<void>((resolve) => (wake = resolve));
		const interrupt = (why: NonNullable<typeof interrupted>) => {
			interrupted ??= why;
			wake();
		};
		const onAbort = () => interrupt("cancelled");
		const onUnexpected = () => {
			unexpected = true;
			interrupt("error");
		};
		st.sink = {
			update: (u) => {
				if (u?.sessionUpdate === "usage_update") {
					sawUsageUpdate ||= prompted && hasContextUsage(u);
					noteContextWindow(modelId, agy.contextSize);
				} else if (prompted && u?.sessionUpdate === "agent_message_chunk" && u.content?.type === "text") {
					summary += String(u.content.text ?? "");
				} else if (u?.sessionUpdate === "tool_call") {
					if (prompted) sawToolCall = true;
					if (isAskQuestion(u)) onUnexpected();
				}
			},
			answer: async (method, params) => {
				onUnexpected();
				return answerAgentRequest(method, params);
			},
		};
		const deadline = setTimeout(() => interrupt("timeout"), timeoutMs);
		signal?.addEventListener("abort", onAbort, { once: true });
		let response: any;
		try {
			o.status?.("Antigravity: compacting…");
			const turn = (async () => {
				if (interrupted) return;
				await agy.setMode("default");
				if (interrupted) return;
				prompted = true;
				response = await agy.prompt([{ type: "text", text: "/compact" }]);
			})().catch(() => {});
			await Promise.race([turn, interruption]);
			if (interrupted) {
				agy.cancel();
				let timer: NodeJS.Timeout | undefined;
				const settled = await Promise.race([
					turn.then(() => true),
					new Promise<false>((resolve) => (timer = setTimeout(() => resolve(false), o.cancelWaitMs ?? CANCEL_WAIT_MS))),
				]);
				clearTimeout(timer);
				if (!settled) drop(st);
			}
		} finally {
			clearTimeout(deadline);
			signal?.removeEventListener("abort", onAbort);
			st.sink = undefined;
		}
		const rawAfter = agy.contextUsed;
		const trimmed = summary.trim();
		const respUsage = response?.usage;
		// agy 1.5.18 runs /compact as a silent internal checkpoint summarization turn (no assistant
		// text, no tool calls) and reports the summarizer call's own totalTokens in usage_update
		// (often >= beforeUsed, or slightly below if the prior turn had large thoughtTokens);
		// shrunk occupancy is only reported on the next real turn.
		const num = (v: unknown) => (typeof v === "number" && Number.isFinite(v) && v >= 0 ? v : 0);
		const respOut = num(respUsage?.outputTokens);
		const respThoughts = num(respUsage?.thoughtTokens);
		const respTotal = typeof respUsage?.totalTokens === "number" && Number.isFinite(respUsage.totalTokens) && respUsage.totalTokens > 0
			? Math.round(respUsage.totalTokens)
			: undefined;
		const compSum = Math.round(num(respUsage?.inputTokens) + num(respUsage?.cachedReadTokens) + num(respUsage?.cachedWriteTokens) + respOut);
		const summarizerTotals = new Set<number>();
		if (respTotal !== undefined) {
			summarizerTotals.add(respTotal);
			if (respThoughts > 0) {
				summarizerTotals.add(Math.round(respTotal + respThoughts));
				if (respTotal > respThoughts) summarizerTotals.add(Math.round(respTotal - respThoughts));
			}
		}
		if (compSum > 0) {
			summarizerTotals.add(compSum);
			if (respThoughts > 0) summarizerTotals.add(Math.round(compSum + respThoughts));
		}
		const summarizerReported =
			sawUsageUpdate &&
			rawAfter !== undefined &&
			!trimmed &&
			!sawToolCall &&
			respOut > 0 &&
			summarizerTotals.has(rawAfter);

		let status: CompactResult["status"];
		let afterUsed: number | undefined = rawAfter;
		if (st.closed) {
			status = "cancelled";
		} else if (interrupted) {
			status = interrupted;
		} else if (unexpected || response?.stopReason !== "end_turn") {
			status = "error";
		} else if (sawToolCall) {
			status = "noop";
		} else if (summarizerReported) {
			status = "compacted";
			afterUsed = undefined;
			// Do not leave agy.contextUsed polluted with the summarizer call's totalTokens.
			agy.contextUsed = undefined;
		} else if (!sawUsageUpdate || rawAfter === undefined) {
			status = "unverified";
		} else if (beforeUsed !== undefined && rawAfter < beforeUsed) {
			status = "compacted";
		} else {
			status = "noop";
		}

		if (status === "compacted" || status === "unverified") {
			resetSectionHashesOnCompact(st, agy.sessionId);
			st.observedContextUsed = status === "compacted" ? afterUsed : undefined;
		}
		if (status === "compacted" && afterUsed !== undefined) {
			const threshold = o.compactionThreshold?.(modelId, effectiveContextWindow(modelId, agy.contextSize, contextWindow));
			st.compactHighWater = threshold !== undefined && afterUsed > threshold ? afterUsed : undefined;
		} else if (beforeUsed !== undefined) st.compactHighWater = Math.max(beforeUsed, afterUsed ?? beforeUsed);
		return { status, beforeUsed, afterUsed, summary: trimmed, usage: respUsage };
	}

	/** Manual compaction touches the live session at this transcript's tip, resuming it after a restart when possible. */
	async function compact(
		sessionId: string,
		modelId: string,
		lastAnswer: { provider?: string; responseId?: string; timestamp: number; usage?: { totalTokens?: number } } | undefined,
		signal?: AbortSignal,
		opts?: { contextWindow?: number; apiKey?: string },
	) {
		if (disposed) return { status: "cancelled", summary: "" } as const;
		if (!lastAnswer || lastAnswer.provider !== pid || typeof lastAnswer.responseId !== "string" || !lastAnswer.responseId)
			return { status: "no-session" } as const;
		let st = sessions.get(sessionId);
		if (st?.busy) return { status: "busy" } as const;
		if (st?.waitingForQuestion) return { status: "waiting" } as const;
		let agy = st?.agy;
		let resumed = false;
		if (agy?.conn.alive) {
			const tip = st!.produced.at(-1);
			if (lastAnswer.responseId !== agy.sessionId || !tip?.ok || tip.ts !== lastAnswer.timestamp || st!.failedSent)
				return { status: "no-session" } as const;
		} else {
			if (signal?.aborted) return { status: "cancelled", summary: "" } as const;
			const recorded = ledger?.read(lastAnswer.responseId);
			const tip = recorded?.at(-1);
			const owner = st ?? { produced: [], busy: false, toolCallSeq: 0 };
			if (!ledger || !ledger.free(lastAnswer.responseId, owner) || !tip?.ok || tip.ts !== lastAnswer.timestamp)
				return { status: "no-session" } as const;
			if (!st) {
				st = owner;
				st.produced = [...recorded!];
				sessions.set(sessionId, st);
			} else if (st.produced.length === 0) {
				st.produced = [...recorded!];
			}
			resumed = true;
		}
		st!.busy = true;
		clearIdleClose(st!);
		let busyLedgerId: string | undefined;
		try {
			if (resumed) {
				try {
					o.status?.("Antigravity: resuming to compact…");
					const desiredCompact = desiredAutoCompactThreshold(modelId, undefined, opts?.contextWindow);
					const got = await ensureSession(st!, { mode: "resume", resumeId: lastAnswer.responseId, blocks: [] }, opts?.apiKey, undefined, desiredCompact);
					if (got.lost || got.agy.sessionId !== lastAnswer.responseId) {
						drop(st!);
						return { status: "no-session" } as const;
					}
					agy = got.agy;
					if (agy.availableCommands === undefined) {
						await agy.waitForAvailableCommands(Math.min(1000, o.compactTimeoutMs ?? COMPACT_TIMEOUT_MS), signal);
					}
				} catch (e) {
					drop(st!);
					if (e instanceof SessionClosedError || st!.closed) return { status: "cancelled", summary: "" } as const;
					return { status: "error", summary: "" } as const;
				}
			}
			const beforeUsedHint = resumed && typeof lastAnswer.usage?.totalTokens === "number" && lastAnswer.usage.totalTokens > 0 ? lastAnswer.usage.totalTokens : undefined;
			st!.pendingAutoCompaction = undefined;
			busyLedgerId = agy!.sessionId;
			ledger?.setBusy(busyLedgerId, st!, true);
			const r = await runAgyCompact(st!, agy!, { signal, timeoutMs: o.compactTimeoutMs ?? COMPACT_TIMEOUT_MS, modelId, contextWindow: opts?.contextWindow, beforeUsedHint });
			addTokens(unbilled, r.usage);
			return r;
		} finally {
			if (busyLedgerId) ledger?.setBusy(busyLedgerId, st!, false);
			st!.busy = false;
			scheduleIdleClose(st!);
			o.status?.(undefined);
		}
	}

	/** Consumes a one-shot auto-compaction result recorded for `lastAnswer` at end_turn. */
	function consumeAutoCompaction(
		sessionId: string,
		lastAnswer: { provider?: string; responseId?: string; timestamp?: number } | undefined,
	) {
		const st = sessions.get(sessionId);
		const pending = st?.pendingAutoCompaction;
		if (!st || !pending || !lastAnswer) return undefined;
		if (lastAnswer.provider !== pid || lastAnswer.responseId !== pending.responseId || lastAnswer.timestamp !== pending.timestamp) return undefined;
		st.pendingAutoCompaction = undefined;
		return { beforeUsed: pending.beforeUsed };
	}

	/** The turn's agy session; `lost`: it was to resume or fork a session and agy started a new one instead. */
	async function ensureSession(
		st: SessionState,
		plan: Exclude<TurnPlan, { error: string }>,
		apiKey: string | undefined,
		bridgeSnapshot?: BridgeSnapshot,
		autoCompactThreshold?: number,
	): Promise<{ agy: AgySession; lost: boolean; systemPrompt?: string }> {
		if (disposed || st.closed) throw new SessionClosedError();
		ensureNoDelegateDenyFile(st);
		const targetCompact = parsePositiveInt(autoCompactThreshold);
		const desiredSyncKey = targetCompact ?? null;
		const canRecycleForCompact =
			plan.mode === "continue" &&
			!!st.agy?.conn.alive &&
			!!o.launch &&
			supportsAutoCompactOverride(st.agy.agentVersion) &&
			st.autoCompactThreshold !== targetCompact &&
			st.autoCompactSyncedFor !== desiredSyncKey &&
			!!st.acpSessionId &&
			st.agy.initialize?.agentCapabilities?.sessionCapabilities?.resume != null &&
			(!ledger || ledger.free(st.acpSessionId, st));
		if (plan.mode === "continue" && st.agy?.conn.alive && (!st.bridge || st.bridgeMounted) && !canRecycleForCompact) return { agy: st.agy, lost: false };
		drop(st);
		if (st.closingAgy) await st.closingAgy;
		if (disposed || st.closed) throw new SessionClosedError();
		let resumeId = plan.mode === "resume" ? plan.resumeId : plan.mode === "continue" ? st.acpSessionId : undefined;
		let forkId = plan.mode === "fork" ? plan.forkId : undefined;
		const denyListPath = st.bridge?.denyListPath ?? st.denyFile?.path;
		const launchOpts = denyListPath || targetCompact !== undefined ? { ...(denyListPath ? { denyListPath } : {}), ...(targetCompact !== undefined ? { autoCompactThreshold: targetCompact } : {}) } : undefined;
		const how = o.launch?.(apiKey, launchOpts) ?? {}; // before the claim: a launch that throws (a folder gone) holds nothing
		st.deckhandFirstHook = how.deckhandFirstHook === true;
		const systemPrompt = bridgeSnapshot ? syncBridgeMetadata(st, bridgeSnapshot, st.deckhandFirstHook) : undefined;
		const wantedResume = resumeId;
		const wantedFork = forkId;
		if (resumeId && ledger && !ledger.claim(resumeId, st)) {
			// Another tab claimed this session in the meantime: fall back cleanly to a fresh session/new with catch-up text.
			resumeId = undefined;
		}
		// Pre-fork guard: do not fork a parent session that is currently mid-turn or has already advanced past forkTs.
		let forkBeforeRev: number | undefined;
		if (forkId && ledger) {
			if (ledger.busy(forkId, st) || (plan.forkTs !== undefined && !endsAt(ledger.read(forkId), plan.forkTs))) {
				forkId = undefined;
			} else {
				forkBeforeRev = ledger.rev(forkId);
			}
		}
		// claimed for this resume only (not st's own session): given up again if the resume does not happen
		const claimedNow = !!resumeId && !!ledger && resumeId !== st.acpSessionId;
		const unclaim = () => claimedNow && ledger!.release(resumeId!, st);
		let agy: AgySession | undefined;
		const mcpServers = st.bridge ? [st.bridge.mcpServerSpec] : [];
		const env = how.env ?? (denyListPath ? { ...(o.env ?? scrubbedEnv()), [DECKHAND_AGY_FIRST_ENV]: denyListPath } : o.env);
		const open = (rid: string | undefined, fid: string | undefined) => AgySession.open({
			agyPath: o.agyPath,
			cwd: o.cwd(),
			env,
			args: how.args,
			makeRunDir: how.makeRunDir,
			authMethod: how.authMethod,
			signInHint: how.signInHint,
			resumeId: rid,
			forkId: fid,
			mcpServers,
			// agy 1.5.25 persists _meta.antigravity.systemPrompt.append across session/resume (re-sending duplicates it)
			systemPrompt: rid ? undefined : systemPrompt,
			spawnImpl: o.spawnImpl,
			closeTimes: o.closeTimes,
			// only while a turn runs (st.sink), and only this session's: an update after the turn
			// ended (agy's background work) has nowhere to go in pi and is dropped
			onUpdate: (p) => {
				if (disposed || st.closed) return;
				if (agy && st.agy === agy && p?.sessionId === agy.sessionId) st.sink?.update(p?.update);
			},
			// a request outside a turn (nobody to ask, nothing to show it in) is declined
			answer: (m, p) => (!disposed && !st.closed && agy && st.agy === agy && st.sink ? st.sink.answer(m, p) : answerAgentRequest(m, p)),
			onExit: () => {
				if (agy && st.agy === agy) {
					clearIdleClose(st);
					st.agy = undefined;
					st.bridgeMounted = false;
					st.autoCompactThreshold = undefined;
					st.autoCompactSyncedFor = undefined;
				}
			},
		});
		try {
			agy = await open(resumeId, forkId);
		} catch (e) {
			unclaim();
			if (st.closed) throw new SessionClosedError();
			// Recoverable resume/fork failure (mode unconfirmed, unknown session -32002, unsupported fork -32601,
			// or buggy fork returning the parent's session id): fall back to a fresh session/new with catch-up text.
			const recoverable =
				(!!resumeId || !!forkId) &&
				(e instanceof ModeUnconfirmed ||
					(e instanceof AcpError &&
						!(e instanceof SignInRequired) &&
						(e.code === RESOURCE_NOT_FOUND ||
							(!!forkId && (e.code === -32601 || /returned same session id/i.test(e.message))))));
			if (!recoverable) throw e;
			agy = await open(undefined, undefined);
		}
		if (disposed || st.closed) {
			unclaim();
			await agy.close().catch(() => {});
			throw new SessionClosedError();
		}
		// Post-fork TOCTOU guard: if the parent started a turn or advanced while session/fork was in flight,
		// discard the raced fork and fall back cleanly to a fresh session/new with catch-up text.
		if (agy.forked && wantedFork && ledger) {
			const raced =
				ledger.busy(wantedFork, st) ||
				(forkBeforeRev !== undefined && ledger.rev(wantedFork) !== forkBeforeRev) ||
				(plan.forkTs !== undefined && !endsAt(ledger.read(wantedFork), plan.forkTs));
			if (raced) {
				await agy.close().catch(() => {});
				if (disposed || st.closed) throw new SessionClosedError();
				agy = await open(undefined, undefined);
				if (disposed || st.closed) {
					await agy.close().catch(() => {});
					throw new SessionClosedError();
				}
			}
		}
		if (agy.sessionId !== resumeId) unclaim(); // agy started a new session instead
		if (agy.sessionId !== st.acpSessionId || plan.mode === "new") {
			st.compactHighWater = undefined;
			st.observedContextUsed = undefined;
			st.waitingForQuestion = false;
			st.failedSent = undefined;
			st.baseSectionHashes = undefined;
			st.lastSectionHashes = undefined;
		}
		if (plan.mode === "new") {
			st.bridgeRemountTried = false;
			st.staleToolsWarned = false;
		}
		if (agy.sessionId !== st.acpSessionId) {
			if (st.acpSessionId) ledger?.release(st.acpSessionId, st);
			ledger?.claim(agy.sessionId, st);
			if (agy.forked && wantedFork) {
				st.produced = [...(ledger?.read(wantedFork) ?? [])];
				ledger?.write(agy.sessionId, st.produced);
				if (!agy.systemPromptApplied) {
					ledger?.copySectionHashes(wantedFork, agy.sessionId);
				}
			} else {
				// resumed from the record (another process, or before a restart): its answers so far
				st.produced = plan.mode === "resume" && agy.sessionId === resumeId ? ledger?.read(agy.sessionId) ?? [] : [];
			}
		} else if (plan.mode === "new") st.produced = [];
		st.agy = agy;
		st.bridgeMounted = !!st.bridge;
		st.autoCompactThreshold = parsePositiveInt(env?.AGY_CLI_AUTO_COMPACT_OVERRIDE);
		st.autoCompactSyncedFor = st.autoCompactThreshold === targetCompact || canRecycleForCompact ? desiredSyncKey : undefined;
		st.acpSessionId = agy.sessionId;
		if (agy.agentVersion) o.onVersion?.(agy.agentVersion);
		const resumedSession = (!!resumeId && agy.sessionId === resumeId) || agy.forked;
		const resumedNonDefault = resumedSession && agy.currentModel && agy.currentModel !== DEFAULT_MODEL_ID && lastThinking.length > 0;
		if (resumedNonDefault) {
			noteThinkingLevels(agy.currentModel, agy.thinkingLevels);
			void setModels(agy.models, lastThinking);
		} else {
			void setModels(agy.models, agy.thinkingLevels);
		}
		const lost = wantedResume ? agy.sessionId !== wantedResume : wantedFork ? !agy.forked : false;
		return { agy, lost, systemPrompt };
	}

	function nextTimestamp(st: SessionState, ts: number): number {
		const newest = st.produced.at(-1)?.ts ?? 0;
		return ts <= newest ? newest + 1 : ts;
	}

	function streamSimple(model: any, context: any, options?: any) {
		const stream = new EventStream();
		const answer = new Answer(model, stream);
		void run(model, context ?? {}, options ?? {}, answer).catch((e) => {
			// never leaves pi waiting
			if (answer.msg.stopReason === "pending") answer.finish("error", `Antigravity: ${(e as Error)?.message ?? e}`);
		});
		return stream;
	}

	function readNativePluginSkills(): ReadonlySet<string> | undefined {
		const profileDir = o.profileDir
			?? (o.ledgerDir && path.basename(o.ledgerDir) === "deckhand-sessions"
				? path.dirname(path.dirname(o.ledgerDir))
				: undefined);
		if (!profileDir) return undefined;
		const skillsDir = path.join(profileDir, "config", "plugins", "deckhand-skills", "skills");
		try {
			const entries = fs.readdirSync(skillsDir);
			const names = new Set<string>();
			for (const entry of entries) {
				if (!entry || entry.startsWith(".")) continue;
				const md = path.join(skillsDir, entry, "SKILL.md");
				if (fs.existsSync(md)) names.add(entry);
			}
			return names.size > 0 ? names : undefined;
		} catch {
			return undefined;
		}
	}

	/**
	 * pi's own summary (compaction, branch summary): its prompt (boundSummaryPrompt) to a fresh agy
	 * session with no tools, the answer agy's text. A failure is an error (pi then cancels its
	 * compaction), never a placeholder or an empty summary: agy's turn not ending end_turn, no
	 * text, nothing from agy for compactTimeoutMs (or no answer within SUMMARY_CAP_FACTOR times
	 * that), or any tool call or request of agy's (a summary needs
	 * none: an account used in place has agy's tools, its folder never gets the no-tools agent),
	 * which cancels and stops agy at once. An abort or a timeout cancels, waits cancelWaitMs, then
	 * stops agy, as a turn does (at once while agy still starts); closeAll and killAll reach the
	 * session (summaries). A shortened prompt's summary starts with SUMMARY_TRUNCATED_NOTE. The
	 * usage goes on the answer, which pi keeps on its compaction or branch summary entry (Deckhand's
	 * Usage reads it there); a failed summary's, which pi drops, rides on the next turn (unbilled).
	 */
	async function summarize(model: any, messages: any[], options: any, answer: Answer) {
		if (disposed) return answer.finish("aborted", "Antigravity session closed");
		const signal: AbortSignal | undefined = options.signal;
		const window = effectiveContextWindow(model.id, undefined, model.contextWindow);
		const whole = messages.map((m) => textOf(m?.content)).filter(Boolean).join("\n\n");
		const text = boundSummaryPrompt(whole, Math.floor(window * SUMMARY_WINDOW_SHARE) * 4);
		const timeoutMs = o.compactTimeoutMs ?? COMPACT_TIMEOUT_MS;
		let summary = "", refused = "", agy: AgySession | undefined, done = false;
		let interrupted: "timeout" | "aborted" | "tool" | undefined;
		let wake!: () => void;
		const interruption = new Promise<typeof SUMMARY_INTERRUPTED>((resolve) => (wake = () => resolve(SUMMARY_INTERRUPTED)));
		const interrupt = (why: NonNullable<typeof interrupted>) => {
			interrupted ??= why;
			wake();
		};
		const onAbort = () => interrupt("aborted");
		// an idle limit (agy's updates push it back), within an overall cap
		const capAt = Date.now() + SUMMARY_CAP_FACTOR * timeoutMs;
		let deadline: NodeJS.Timeout | undefined, capped = false;
		const arm = () => {
			clearTimeout(deadline);
			const left = capAt - Date.now();
			capped = left <= timeoutMs;
			deadline = setTimeout(() => interrupt("timeout"), Math.max(0, Math.min(timeoutMs, left)));
		};
		arm();
		signal?.addEventListener("abort", onAbort, { once: true });
		const fail = (why: string) =>
			signal?.aborted ? answer.finish("aborted", "Request was aborted") : answer.finish("error", `Antigravity could not write pi's summary: ${why}`);
		const usedTool = (what: string) => {
			refused ||= clip1(what, 80);
			interrupt("tool");
		};
		const work = (async () => {
			const how = o.launch?.(typeof options.apiKey === "string" ? options.apiKey : undefined, { noTools: true }) ?? {};
			const s = await AgySession.open({
				agyPath: o.agyPath,
				cwd: o.cwd(),
				env: how.env ?? o.env,
				args: how.args,
				makeRunDir: how.makeRunDir,
				authMethod: how.authMethod,
				signInHint: how.signInHint,
				spawnImpl: o.spawnImpl,
				closeTimes: o.closeTimes,
				onUpdate: (p) => {
					if (disposed || done) return;
					const u = p?.update;
					if (p?.sessionId !== agy?.sessionId) return;
					if (u?.sessionUpdate === "available_commands_update") return;
					if (!done) arm();
					if (u?.sessionUpdate === "agent_message_chunk" && u.content?.type === "text") summary += String(u.content.text ?? "");
					else if (u?.sessionUpdate === "tool_call") usedTool(isAskQuestion(u) ? "ask a question" : u.title || u.kind || "a tool");
				},
				answer: async (method, params) => {
					usedTool(params?.toolCall?.title || params?.toolCall?.kind || method);
					return answerAgentRequest(method, params); // declined
				},
			});
			agy = s;
			summaries.add(s);
			if (disposed || done || interrupted) {
				// the summary ended (an interruption) while agy started: closed here
				summaries.delete(s);
				void s.close().catch(() => {});
				throw new Error("ended");
			}
			await s.setMode("default");
			await s.selectModel(model.id);
			await s.selectThinking(options.reasoning);
			if (disposed || done || interrupted) throw new Error("ended");
			return await s.prompt([{ type: "text", text }]);
		})();
		try {
			if (signal?.aborted) return fail("aborted");
			o.status?.("Antigravity: summarizing for pi…");
			let r: any;
			try {
				r = await Promise.race([work, interruption]);
			} catch (e) {
				return fail(clip1(explain((e as Error)?.message ?? String(e)).replace(/^Antigravity:\s*/, ""), 200));
			}
			const toolFail = () =>
				signal?.aborted ? answer.finish("aborted", "Request was aborted") : answer.finish("error", `Antigravity tried to use a tool while summarizing (${refused}); the summary was cancelled`);
			if (r === SUMMARY_INTERRUPTED && interrupted === "tool") {
				// at once, not at the turn's end: a tool the user's own settings approve has the least chance to run
				agy?.cancel();
				agy?.conn.killNow();
				return toolFail();
			}
			if (r === SUMMARY_INTERRUPTED) {
				if (agy) {
					// agy still starting has no prompt to cancel: work closes it once started
					agy.cancel();
					let timer: NodeJS.Timeout | undefined;
					await Promise.race([work.catch(() => {}), new Promise((resolve) => (timer = setTimeout(resolve, o.cancelWaitMs ?? CANCEL_WAIT_MS)))]);
					clearTimeout(timer);
				}
				const why = capped ? `no answer within ${(SUMMARY_CAP_FACTOR * timeoutMs) / 1000} s` : `nothing from agy for ${timeoutMs / 1000} s`;
				return fail(interrupted === "timeout" ? why : "aborted");
			}
			if (r?.stopReason !== "end_turn" || refused || !summary.trim()) {
				addTokens(unbilled, r?.usage); // pi drops a failed summary: its tokens ride on the next turn
				if (r?.stopReason !== "end_turn") return fail(`agy ended its turn (${clip1(r?.stopReason ?? "no stop reason", 40)})`);
				return refused ? toolFail() : fail("no text");
			}
			answer.msg.usage = usageOf(r?.usage);
			answer.text((text === whole ? "" : SUMMARY_TRUNCATED_NOTE) + summary.trim());
			return answer.finish("stop");
		} finally {
			done = true;
			clearTimeout(deadline);
			signal?.removeEventListener("abort", onAbort);
			o.status?.(undefined);
			// a stalled agy (its prompt never answered) is stopped by close: stdin, then SIGTERM
			const s = agy;
			if (s) {
				await s.close().catch(() => {});
				summaries.delete(s);
			}
		}
	}

	async function run(model: any, context: any, options: any, answer: Answer) {
		const messages: any[] = Array.isArray(context?.messages) ? context.messages : [];
		const signal: AbortSignal | undefined = options.signal;
		if (signal?.aborted) return answer.finish("aborted", "Request was aborted");
		if (disposed) return answer.finish("aborted", "Antigravity session closed");
		if (isSummaryRequest(messages)) return summarize(model, messages, options, answer);
		if (options.disableContinuation) return answer.finish("error", "Antigravity keeps its own conversation: replaying a request is not supported");
		const key = typeof options.sessionId === "string" && options.sessionId ? options.sessionId : "default";
		let st = sessions.get(key);
		if (!st) sessions.set(key, (st = { produced: [], busy: false, toolCallSeq: 0 }));

		const nativePluginSkills = readNativePluginSkills();
		const isChild = isSubagentChild();
		const noDelegation = noDelegationSession();
		const subagentMcpServers = isChild
			? resolveSubagentMcpServers(context, { cwd: o.cwd(), projectTrusted: o.projectTrusted?.() ?? false })
			: undefined;

		// If a prior turn is parked waiting for pi to execute bridged MCP tool(s):
		if (st.activeTurn && !st.activeTurn.answer) {
			const { results, steerText, noteText } = extractTrailingToolResults(messages);
			const matched = results.filter((r) => st!.activeTurn!.parked.has(r.toolCallId));
			if (matched.length > 0) {
				if (!st.activeTurn.aborted && !st.closed) {
					// Non-blocking: apply the leg's bridge snapshot (tools, routing names, and instructions)
					// and emit notifications/tools/list_changed without holding back the parked tool result.
					const parkedSnapshot = buildBridgeSnapshot(context, nativePluginSkills, isChild, noDelegation, subagentMcpServers);
					syncBridge(st, parkedSnapshot, { waitForRefresh: false });
				}
				answer.msg.timestamp = nextTimestamp(st, answer.msg.timestamp);
				if (st.acpSessionId) answer.msg.responseId = st.acpSessionId;
				st.activeTurn.resume(answer, signal, matched, steerText, noteText);
				return;
			}
			// Pi sent a different turn (aborted during tool execution, compacted, branched): abort the abandoned parked turn first.
			const old = st.activeTurn;
			old.abort("Turn interrupted");
			await Promise.race([old.done, new Promise((r) => setTimeout(r, 1500))]);
			if (st.activeTurn === old) {
				drop(st);
				st.activeTurn = undefined;
				st.busy = false;
			}
		}

		if (st.busy) return answer.finish("error", "Antigravity is still answering the previous message");
		// an answer is known by its timestamp (planTurn): two in one millisecond get distinct ones
		answer.msg.timestamp = nextTimestamp(st, answer.msg.timestamp);
		// every answer from here is on the record (planTurn knows it), and names the agy session it
		// belongs to, even one that ends before its prompt: the next turn then continues that session
		let dispatched = false, sentKey = "";
		const recordedAnswers = new WeakSet<Answer>();
		const recordAnswer = (ans: Answer, ok: boolean, updateFailedSent = true) => {
			if (recordedAnswers.has(ans)) return;
			recordedAnswers.add(ans);
			st!.produced.push({ ts: ans.msg.timestamp, ok });
			if (dispatched && updateFailedSent) st!.failedSent = ok ? undefined : sentKey;
			if (st!.acpSessionId) ledger?.write(st!.acpSessionId, st!.produced);
		};
		if (st.acpSessionId) answer.msg.responseId = st.acpSessionId;
		const owner = st;
		let plan = planTurn(
			messages,
			st,
			pid,
			(id, ts) => !!ledger && ledger.free(id, owner) && endsAt(ledger.read(id), ts),
			(id, ts) => !!ledger && !ledger.busy(id, owner) && endsAt(ledger.read(id), ts),
		);
		if ("error" in plan) {
			recordAnswer(answer, false);
			return answer.finish("error", plan.error);
		}
		const bridgeSnapshot = buildBridgeSnapshot(context, nativePluginSkills, isChild, noDelegation, subagentMcpServers);
		const rawSectionMap = extractPiSystemPromptSectionMap(context, nativePluginSkills);
		const curSections: Record<string, string> = {};
		const curHashes: SectionHashes = {};
		for (const [name, text] of rawSectionMap) {
			const stable = stripVolatileLoadedMemory(name, text).trim();
			if (!stable) continue;
			curSections[name] = stable;
			curHashes[name] = sha256Hex(stable);
		}
		st.busy = true;
		clearIdleClose(st);
		let busyLedgerId: string | undefined;
		st.pendingAutoCompaction = undefined;
		const titles = new Map<string, string>();
		const refusedCallIds = new Set<string>();
		const bridgedCallIds = new Set<string>();
		let lastPlan = "";
		let modeNoted = false;
		let waiting = false;
		// this turn's own signal: pi's stop (Esc), and the turn's end, close its dialogs
		const turnAc = new AbortController();
		const turnSignal = turnAc.signal;

		const ABORT = Symbol("abort"), GONE = Symbol("no answer");
		let resolveAbort!: (v: typeof ABORT) => void;
		const abortSeen = new Promise<typeof ABORT>((r) => (resolveAbort = r));

		let resolveDone!: () => void;
		const done = new Promise<void>((r) => (resolveDone = r));

		let midTurnSettleTimer: NodeJS.Timeout | undefined;
		const clearMidTurnSettle = () => {
			if (midTurnSettleTimer) {
				clearTimeout(midTurnSettleTimer);
				midTurnSettleTimer = undefined;
			}
		};

		const activeTurn: ActiveTurn = {
			answer,
			signal: turnSignal,
			clearMidTurnSettle,
			parked: new Map(),
			deferredInFlight: new Set(),
			queued: [],
			aborted: false,
			midTurnCancelling: false,
			enqueue(call) {
				clearMidTurnSettle();
				if (activeTurn.midTurnCancelling) {
					call.resolve({ content: [{ type: "text", text: "Antigravity turn cancelled for auto-compaction" }], isError: true });
					return;
				}
				activeTurn.parked.set(call.id, call);
				activeTurn.queued.push(call);
				scheduleFlush();
			},
			abort(reason = "Request was aborted") {
				if (activeTurn.aborted) return;
				activeTurn.aborted = true;
				if (activeTurn.flushTimer) {
					clearTimeout(activeTurn.flushTimer);
					activeTurn.flushTimer = undefined;
				}
				detachLegSignal();
				turnAc.abort();
				for (const ac of activeTurn.deferredInFlight) ac.abort();
				activeTurn.deferredInFlight.clear();
				for (const c of activeTurn.parked.values()) c.resolve({ content: [{ type: "text", text: reason }], isError: true });
				activeTurn.parked.clear();
				activeTurn.queued.length = 0;
				if (!activeTurn.compacting) st!.agy?.cancel(); // during maintenance the compact helper handles cancellation
				resolveAbort(ABORT);
			},
			resume(nextAnswer, nextSignal, results, steerText, noteText) {
				if (activeTurn.aborted || st!.closed) {
					nextAnswer.finish("aborted", "Request was aborted");
					return;
				}
				activeTurn.answer = nextAnswer;
				nextAnswer.start();
				attachLegSignal(nextSignal);
				for (let i = 0; i < results.length; i++) {
					const r = results[i];
					const c = activeTurn.parked.get(r.toolCallId);
					if (!c) continue;
					activeTurn.parked.delete(r.toolCallId);
					const content = [...r.content];
					if (i === results.length - 1) {
						if (noteText) content.push({ type: "text", text: `\n${noteText}` });
						if (steerText) content.push({ type: "text", text: `\n[User steer: ${steerText}]` });
					}
					c.resolve({ content, ...(r.isError ? { isError: true } : {}) });
				}
				if (activeTurn.queued.length > 0) scheduleFlush();
			},
			done,
		};

		const detachLegSignal = () => {
			if (activeTurn.legSignal && activeTurn.legAbortListener) {
				activeTurn.legSignal.removeEventListener("abort", activeTurn.legAbortListener);
			}
			activeTurn.legSignal = undefined;
			activeTurn.legAbortListener = undefined;
		};
		const attachLegSignal = (sig: AbortSignal | undefined) => {
			detachLegSignal();
			if (!sig) return;
			const onLegAbort = () => activeTurn.abort("Request was aborted");
			activeTurn.legSignal = sig;
			activeTurn.legAbortListener = onLegAbort;
			if (sig.aborted) onLegAbort();
			else sig.addEventListener("abort", onLegAbort, { once: true });
		};

		const flushQueued = () => {
			if (activeTurn.flushTimer) {
				clearTimeout(activeTurn.flushTimer);
				activeTurn.flushTimer = undefined;
			}
			const ans = activeTurn.answer;
			if (!ans || activeTurn.aborted || activeTurn.queued.length === 0) return;
			activeTurn.answer = undefined;
			detachLegSignal();
			const batch = activeTurn.queued.splice(0);
			for (const c of batch) ans.toolCall(c.id, c.name, c.args);
			// Do not stamp over-threshold usage onto intermediate toolUse legs: agy is paused waiting
			// for pi's bridged tool result and cannot compact until end_turn, so exceeding pi's
			// threshold here only triggers a spurious mid-turn "Auto-compaction cancelled".
			const used = st!.agy?.contextUsed;
			const threshold = o.compactionThreshold?.(model.id, effectiveContextWindow(model.id, st!.agy?.contextSize, model.contextWindow));
			if (used && used > 0 && (threshold === undefined || used <= threshold)) {
				ans.msg.usage.totalTokens = used;
				// occupancy, not tokens spent: the leg's real usage comes on the turn's last answer
				if (o.windowBoundedUsage?.() ?? isSubagentChild()) Object.assign(ans.msg.usage, { cacheRead: used, agyActual: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 } });
			}
			if (st!.acpSessionId) ans.msg.responseId = st!.acpSessionId;
			recordAnswer(ans, true, false);
			ans.finish("toolUse");
		};

		const scheduleFlush = () => {
			if (activeTurn.flushTimer || !activeTurn.answer || activeTurn.aborted || activeTurn.queued.length === 0) return;
			activeTurn.flushTimer = setTimeout(flushQueued, FLUSH_COALESCE_MS);
		};

		const finishCurrent = (stopReason: string, errorMessage?: string, ok = false, usageVal?: ReturnType<typeof usageOf>) => {
			const ans = activeTurn.answer;
			if (!ans) return;
			activeTurn.answer = undefined;
			if (usageVal) ans.msg.usage = usageVal;
			if (st!.acpSessionId) ans.msg.responseId = st!.acpSessionId;
			recordAnswer(ans, ok);
			if (ans.msg.stopReason === "pending") ans.finish(stopReason, errorMessage);
		};

		st.activeTurn = activeTurn;
		attachLegSignal(signal);

		try {
			// Apply this accepted leg's bridge snapshot through one syncBridge operation
			const sync = await syncBridge(st, bridgeSnapshot, {
				waitForRefresh: true,
				planMode: plan.mode,
				noDelegation,
				activeTurn,
				signal,
			});
			if (sync.status === "aborted") return finishCurrent("aborted", "Request was aborted", false);
			if (sync.status === "error") return finishCurrent("error", sync.message, false);
			const warnStaleTools = sync.warnStaleTools;

			let agy: AgySession;
			let gotLost = false;
			let sessionSystemPrompt: string | undefined;
			try {
				const sameModel = st.agy?.currentModel === model.id;
				const desiredCompact = desiredAutoCompactThreshold(model.id, sameModel ? st.agy?.contextSize : undefined, model.contextWindow);
				const got = await ensureSession(st, plan, typeof options.apiKey === "string" ? options.apiKey : undefined, bridgeSnapshot, desiredCompact);
				agy = got.agy;
				gotLost = got.lost;
				sessionSystemPrompt = got.systemPrompt;
				if ((plan.mode === "new" || gotLost || plan.mode === "fork") && agy.systemPromptApplied) {
					// session/new or session/fork already persisted _meta.antigravity.systemPrompt.append on agy.
					// Commit base + current section hashes immediately so a first-turn abort before dispatch
					// (or GONE) does not make turn 2 re-send every section as a duplicate delta banner.
					st.baseSectionHashes = { ...curHashes };
					st.lastSectionHashes = { ...curHashes };
					ledger?.writeSectionHashes(agy.sessionId, curHashes, { setBase: true });
				}
				o.onOpened?.();
				// agy could not resume (it does not offer session/resume): its new session gets pi's transcript first
				if (gotLost) plan = { mode: "new", blocks: [{ type: "text", text: catchUpText(plan.prior ?? []) }, ...plan.blocks] };
				// before every prompt (agy may have changed them since): its default mode, refused if
				// it cannot be set again, then the chosen model against agy's current options
				await agy.setMode("default");
				await agy.selectModel(model.id);
				noteThinkingLevels(model.id, agy.thinkingLevels);
				await agy.selectThinking(options.reasoning);
			} catch (e) {
				if (e instanceof SessionClosedError || st.closed || activeTurn.aborted || signal?.aborted) {
					return finishCurrent("aborted", "Request was aborted", false);
				}
				return finishCurrent("error", explain((e as Error).message), false); // SignInRequired names the account's command
			}
			if (activeTurn.answer) activeTurn.answer.msg.responseId = agy.sessionId;
			if (st.closed || activeTurn.aborted || signal?.aborted) return finishCurrent("aborted", "Request was aborted", false);
			// pi's auto-retry sends a failed turn's message again; agy may have it already.
			// Compute sentKey from baseBlocks BEFORE prepending any dynamic section-delta note so
			// retry detection stays stable if this turn fails and retries; commit section hashes
			// only once agy accepts the prompt (not before an abort or pre-dispatch failure).
			const baseBlocks = sessionSystemPrompt && !agy.systemPromptApplied && (plan.mode === "new" || gotLost) ? [{ type: "text", text: sessionSystemPrompt }, ...plan.blocks] : plan.blocks;
			let firstBlocks = baseBlocks;
			let pendingHashes: SectionHashes | undefined;
			let pendingSetBase = false;
			let shouldRecordSections = false;
			let shouldPersistHashes = false;
			const isFresh = plan.mode === "new" || gotLost || (plan.mode === "fork" && agy.systemPromptApplied);
			if (isFresh) {
				if (!agy.systemPromptApplied) {
					// Without systemPrompt.append capability, sections ride inside baseBlocks (the first
					// user message), which compaction can summarize away — commit only once agy accepts
					// the prompt and do NOT mark them as compaction-surviving baseSectionHashes.
					pendingHashes = curHashes;
					pendingSetBase = false;
					shouldRecordSections = true;
					shouldPersistHashes = true;
				}
			} else {
				const known = st.lastSectionHashes ?? ledger?.readSectionHashes(agy.sessionId);
				if (known !== undefined || ledger !== undefined) {
					const delta = diffSystemSections(curSections, curHashes, known ?? {});
					if (delta) {
						firstBlocks = [{ type: "text", text: delta }, ...baseBlocks];
						pendingHashes = curHashes;
						shouldRecordSections = true;
						shouldPersistHashes = true;
					} else if (known === undefined) {
						pendingHashes = curHashes;
						shouldRecordSections = true;
						shouldPersistHashes = true;
					} else if (st.lastSectionHashes === undefined) {
						pendingHashes = known;
						shouldRecordSections = true;
						shouldPersistHashes = false;
					}
				} else {
					pendingHashes = curHashes;
					shouldRecordSections = true;
					shouldPersistHashes = false;
				}
			}
			const commitSectionHashes = () => {
				if (!shouldRecordSections || !pendingHashes) return;
				shouldRecordSections = false;
				st!.lastSectionHashes = { ...pendingHashes };
				if (pendingSetBase) st!.baseSectionHashes = { ...pendingHashes };
				if (shouldPersistHashes) {
					ledger?.writeSectionHashes(agy.sessionId, pendingHashes, { setBase: pendingSetBase });
				}
			};
			sentKey = JSON.stringify(baseBlocks);
			const retried = plan.mode !== "new" && st.failedSent === sentKey;
			let payload: any = { sessionId: agy.sessionId, prompt: retried ? [{ type: "text", text: RETRY_NOTE }, ...firstBlocks] : firstBlocks };
			const replaced = await options.onPayload?.(payload, model);
			if (replaced !== undefined) payload = replaced;
			// aborted before the prompt went out: nothing reached agy, so there is no turn to cancel
			if (activeTurn.aborted || signal?.aborted) return finishCurrent("aborted", "Request was aborted", false);
			activeTurn.answer?.start();
			if (warnStaleTools) {
				activeTurn.answer?.note(
					!st.bridge?.hasClient()
						? "⚠ Antigravity did not connect to deckhand-pi MCP bridge; pi extension tools may require starting a new session"
						: st.bridgeRemountTried
							? "⚠ Antigravity did not list updated deckhand-pi tools even after session/resume; pi extension tools may require starting a new session"
							: "⚠ Antigravity did not refresh deckhand-pi tools after tools/list_changed and does not advertise session/resume; newly activated pi tools may require starting a new session",
				);
			}
			// what this prompt's updates said: agy's last refused action with nothing after it, and
			// an ask_question agy is waiting on (answered by the next prompt)
			let refused: Decision | undefined;
			let question: { id: string; text: string; input: any } | undefined;
			let inferenceRounds = 1;
			let sawTurnUsage = false;
			let toolFinishedSinceStep = false;
			let pendingApprovals = 0;
			let midTurnCompacts = 0;
			let legId = 0;
			let legActive = false;
			let midTurnCompactRequested = false;
			let midTurnCancelTimer: NodeJS.Timeout | undefined;
			let resolveMidTurnTimeout: ((v: typeof GONE) => void) | undefined;
			const markModelStep = () => {
				clearMidTurnSettle();
				if (toolFinishedSinceStep) {
					inferenceRounds++;
					toolFinishedSinceStep = false;
				}
			};
			const shouldMidTurnCompact = (): boolean => {
				if (!legActive || midTurnCompactRequested || !toolFinishedSinceStep) return false;
				if (midTurnCompacts >= MID_TURN_COMPACTS_MAX) return false;
				if (titles.size > 0 || pendingApprovals > 0) return false;
				if (activeTurn.parked.size > 0 || activeTurn.queued.length > 0 || activeTurn.deferredInFlight.size > 0 || !activeTurn.answer) return false;
				if (refused || question) return false;
				if (activeTurn.aborted || activeTurn.legSignal?.aborted || st!.closed || activeTurn.compacting) return false;
				if (!sawTurnUsage) return false;
				const used = agy.contextUsed;
				if (used === undefined) return false;
				const threshold = o.compactionThreshold?.(model.id, effectiveContextWindow(model.id, agy.contextSize, model.contextWindow));
				if (threshold === undefined || used <= threshold) return false;
				if (!canAutoCompactViaSlash(st!, agy, threshold)) return false;
				if (st!.compactHighWater !== undefined && used < st!.compactHighWater + COMPACT_RETRY_GROWTH) return false;
				return true;
			};
			const triggerMidTurnCompact = (expectedLeg: number) => {
				if (expectedLeg !== legId || !shouldMidTurnCompact()) return;
				midTurnCompactRequested = true;
				activeTurn.midTurnCancelling = true;
				midTurnCancelTimer = setTimeout(() => {
					midTurnCancelTimer = undefined;
					resolveMidTurnTimeout?.(GONE);
				}, o.cancelWaitMs ?? CANCEL_WAIT_MS);
				agy.cancel();
			};
			const scheduleMidTurnCompact = () => {
				if (!legActive || titles.size > 0 || !toolFinishedSinceStep) return;
				// Defer via microtask + brief settle window so same-chunk or back-to-back pipe
				// writes (next tool_call, final text answer, or end_turn) are observed first.
				const expectedLeg = legId;
				clearMidTurnSettle();
				queueMicrotask(() => {
					if (expectedLeg !== legId || !shouldMidTurnCompact()) return;
					midTurnSettleTimer = setTimeout(() => {
						midTurnSettleTimer = undefined;
						triggerMidTurnCompact(expectedLeg);
					}, o.midTurnSettleMs ?? MID_TURN_SETTLE_MS);
				});
			};
			if (agy.contextSize) noteContextWindow(model.id, agy.contextSize);
			st.sink = {
				update: (u: any) => {
					if (disposed || st!.closed) return;
					const ans = activeTurn.answer;
					// Only clear an unhandled refusal once agy actually writes text after it; a sibling
					// tool_call in a parallel batch is often canceled when another call is refused and
					// must not hide the refusal from AUTO_CONTINUES.
					if (refused && u?.sessionUpdate === "agent_message_chunk" && String(u.content?.text ?? "").trim()) refused = undefined;
					void options.onProviderStreamEvent?.(u, model);
					switch (u?.sessionUpdate) {
						case "usage_update": {
							const hasUsage = hasContextUsage(u);
							sawTurnUsage ||= hasUsage;
							if (agy.contextSize) noteContextWindow(model.id, agy.contextSize);
							if (hasUsage && agy.contextUsed !== undefined) {
								const prevUsed = st!.observedContextUsed;
								st!.observedContextUsed = agy.contextUsed;
								const win = effectiveContextWindow(model.id, agy.contextSize, model.contextWindow);
								const threshold = o.compactionThreshold?.(model.id, win);
								const nativeActive = hasMatchingNativeAutoCompact(st!, agy, threshold);
								if (isNativeCompactDrop(prevUsed, agy.contextUsed, threshold, win, nativeActive)) {
									shouldRecordSections = false;
									st!.compactHighWater = undefined;
									resetSectionHashesOnCompact(st!, agy.sessionId);
									ans?.note(`↻ Antigravity auto-compacted context (${prevUsed!.toLocaleString("en-US")} → ${agy.contextUsed.toLocaleString("en-US")} tokens)`);
									try {
										o.onCompacted?.({ sessionId: key, piWillEmitCompact: true });
									} catch {}
								} else if (threshold !== undefined && agy.contextUsed <= threshold) {
									st!.compactHighWater = undefined;
								} else if (shouldMidTurnCompact()) {
									scheduleMidTurnCompact();
								}
							}
							break;
						}
						case "current_mode_update":
						case "config_option_update": {
							if (u?.sessionUpdate === "config_option_update") {
								const targetModel = agy.currentModel || model.id;
								noteThinkingLevels(targetModel, agy.thinkingLevels);
								if (model.id === DEFAULT_MODEL_ID && targetModel !== DEFAULT_MODEL_ID) noteThinkingLevels(DEFAULT_MODEL_ID, agy.thinkingLevels);
							}
							// agy left its default mode mid-turn: what it does now cannot be undone, but it is shown,
							// and the next prompt goes out only once default is back (setMode above)
							const mode = agy.currentMode;
							if (mode && mode !== "default" && !modeNoted) {
								modeNoted = true;
								ans?.note(`⚠ Antigravity switched to its ${clip1(mode, 40)} mode during this turn; Deckhand sets its default mode again before the next message, and refuses the message if it cannot`);
							}
							break;
						}
						case "agent_message_chunk":
							markModelStep();
							if (u.content?.type === "text") {
								ans?.text(String(u.content.text ?? ""));
								if (question) question.text += String(u.content.text ?? "");
							}
							break;
						case "agent_thought_chunk":
							markModelStep();
							if (u.content?.type === "text") ans?.thinking(String(u.content.text ?? ""));
							break;
						case "tool_call": {
							markModelStep();
							const id = String(u.toolCallId);
							const title = clip1(u.title || u.kind || "a tool");
							titles.set(id, title);
							const bridgeMcp = st!.bridge ? { server: st!.bridge.serverName, hasTool: (n: string) => st!.bridge!.hasTool(n) } : undefined;
							if (isBridgeMcpCall(u, bridgeMcp)) bridgedCallIds.add(id);
							o.status?.(`Antigravity: ${title}`);
							if (isAskQuestion(u)) question = { id, text: "", input: u.rawInput };
							break;
						}
						case "tool_call_update": {
							const id = String(u.toolCallId);
							const title = u.title ? clip1(u.title) : titles.get(id) ?? "a tool";
							if (u.title) titles.set(id, title);
							if (u.status === "failed" && !refusedCallIds.has(id) && !bridgedCallIds.has(id)) ans?.note(`✗ ${title} failed`);
							if (u.status === "completed" || u.status === "failed") {
								toolFinishedSinceStep = true;
								titles.delete(id);
								refusedCallIds.delete(id);
								bridgedCallIds.delete(id);
								if (question?.id === id) question = undefined;
								if (titles.size === 0 && legActive) scheduleMidTurnCompact();
							}
							break;
						}
						case "plan":
							if (Array.isArray(u.entries) && u.entries.length) {
								const line = `Plan: ${u.entries.map((e: any) => `${e?.status === "completed" ? "[x]" : e?.status === "in_progress" ? "[>]" : "[ ]"} ${clip1(e?.content, 60)}`).join("; ")}`;
								if (line !== lastPlan) {
									lastPlan = line;
									ans?.note(line);
								}
							}
							break;
					}
				},
				answer: async (method: string, params: any) => {
					pendingApprovals++;
					try {
						const c = o.approvals?.() ?? { cwd: o.cwd(), hasUI: false, readonly: readonlySession(), mode: "allow" as const };
						const bridgeMcp = st!.bridge ? { server: st!.bridge.serverName, hasTool: (n: string) => st!.bridge!.hasTool(n) } : undefined;
						const d = await decide(method, params, { ...c, bridgeMcp, signal: turnSignal });
						const callId = typeof params?.toolCall?.toolCallId === "string" ? params.toolCall.toolCallId : "";
						if (!d.allowed && callId) refusedCallIds.add(callId);
						const ans = activeTurn.answer;
						if (ans && ans.msg.stopReason === "pending" && !d.quiet) ans.note(d.note); // the turn may have ended while a dialog was open
						// Keep an unhandled refusal across concurrent approvals in a parallel batch; a user
						// decline takes precedence over an automatic Deckhand refusal.
						if (d.refusedBy && (!refused || d.refusedBy === "user")) refused = d;
						return d.answer;
					} finally {
						pendingApprovals--;
					}
				},
			};
			let response: any, endedTurn = false;
			let blocks: unknown[] = payload.prompt ?? firstBlocks;
			let continued = 0, answered = 0;
			const usage = noTokens();
			/** agy's /compact calls in this turn, and what was spent since the last turn (unbilled). */
			const extra = noTokens();
			const turnUsage = () => {
				addTokens(extra, unbilled);
				Object.assign(unbilled, noTokens());
				return usageOf(
					usage,
					agy.contextUsed,
					inferenceRounds,
					agy.contextSize ?? contextWindows.get(model.id) ?? model.contextWindow ?? CONTEXT_WINDOW,
					o.windowBoundedUsage?.() ?? isSubagentChild(),
					extra,
				);
			};
			for (let follow = false; ; follow = true) {
				refused = undefined;
				question = undefined;
				midTurnCompactRequested = false;
				activeTurn.midTurnCancelling = false;
				legId++;
				if (follow) {
					inferenceRounds++;
					toolFinishedSinceStep = false;
					if (activeTurn.aborted || activeTurn.legSignal?.aborted || st.closed) {
						return finishCurrent("aborted", "Request was aborted", false, turnUsage());
					}
					// a follow-up prompt (after a refusal, an answer, or mid-turn compaction) as the first: agy's default mode set
					// again (it may have left it), refused if it cannot be, the chosen model and thinking
					try {
						await agy.setMode("default");
						await agy.selectModel(model.id);
						await agy.selectThinking(options.reasoning);
					} catch (e) {
						if (activeTurn.aborted || activeTurn.legSignal?.aborted || st.closed) {
							return finishCurrent("aborted", "Request was aborted", false, turnUsage());
						}
						return finishCurrent("error", explain((e as Error).message), false, turnUsage());
					}
				}
				const midTurnTimeout = new Promise<typeof GONE>((r) => (resolveMidTurnTimeout = r));
				const stopLeg = () => {
					legActive = false;
					clearMidTurnSettle();
					if (midTurnCancelTimer) {
						clearTimeout(midTurnCancelTimer);
						midTurnCancelTimer = undefined;
					}
				};
				try {
					if (!busyLedgerId) {
						busyLedgerId = agy.sessionId;
						ledger?.setBusy(busyLedgerId, st, true);
					}
					dispatched = true;
					st.waitingForQuestion = false;
					legActive = true;
					const turn = agy.prompt(blocks);
					void turn.then(stopLeg, stopLeg);
					response = await Promise.race([turn, abortSeen, midTurnTimeout]);
					if (response === ABORT) {
						stopLeg();
						// session/cancel went out (onAbort): agy ends the turn with stopReason cancelled
						let timer: NodeJS.Timeout | undefined;
						response = await Promise.race([turn.catch(() => GONE), new Promise((r) => (timer = setTimeout(() => r(GONE), o.cancelWaitMs ?? CANCEL_WAIT_MS)))]);
						clearTimeout(timer);
					}
				} catch (e) {
					if (activeTurn.aborted) return finishCurrent("aborted", "Request was aborted", false);
					return finishCurrent("error", explain((e as Error).message), false);
				} finally {
					stopLeg();
					resolveMidTurnTimeout = undefined;
				}
				if (activeTurn.aborted) {
					if (response === GONE) {
						drop(st); // agy did not end the turn: its process goes
					} else if (!follow && shouldRecordSections && dispatched) {
						// Prompt already reached agy and cancel was acknowledged on the live session:
						// record the section hashes agy received so a subsequent turn detects later changes.
						commitSectionHashes();
					}
					return finishCurrent("aborted", "Request was aborted", false);
				}
				if (response === GONE) {
					drop(st);
					return finishCurrent("error", "Antigravity did not respond to mid-turn compaction cancel", false, turnUsage());
				}
				if (!follow && shouldRecordSections) {
					commitSectionHashes();
				}
				addTokens(usage, response?.usage);
				endedTurn = response?.stopReason === "end_turn";
				const stopped = endedTurn || response?.stopReason === "cancelled";
				// agy 1.5.18 ends its turn on a refused action (end_turn at once, or cancelled) and waits
				// for the next prompt: it is asked to carry on without it, up to AUTO_CONTINUES times;
				// never after the user's own no
				if (refused && stopped) {
					const r: Decision = refused;
					if (r.refusedBy === "user") {
						activeTurn.answer?.note("Antigravity stopped: you declined that action");
						response = { ...response, stopReason: "end_turn" };
					} else if (continued < AUTO_CONTINUES) {
						continued++;
						activeTurn.answer?.note(`↻ Deckhand asks Antigravity to carry on without it (${continued} of ${AUTO_CONTINUES})`);
						activeTurn.answer?.gap();
						blocks = [{ type: "text", text: continueText(r.note) }];
						continue;
					} else {
						activeTurn.answer?.note(`Antigravity stopped after a refused action (Deckhand asked it to carry on ${AUTO_CONTINUES} times)`);
						response = { ...response, stopReason: "end_turn" };
					}
				}
				// Mid-turn auto-compaction: we cancelled cleanly at a post-tool boundary because context
				// crossed the configured threshold; run /compact and continue the task on the next leg.
				if (midTurnCompactRequested && response?.stopReason === "cancelled" && !refused && !activeTurn.aborted && !activeTurn.legSignal?.aborted && !st.closed) {
					if (activeTurn.parked.size > 0 || activeTurn.queued.length > 0 || activeTurn.deferredInFlight.size > 0 || !activeTurn.answer) {
						// A bridged MCP call raced and parked/detached pi's Answer leg before cancel settled:
						// never run /compact or send a continuation on a detached answer.
						return finishCurrent("error", "Antigravity cancelled the turn", false, turnUsage());
					}
					midTurnCompacts++;
					titles.clear();
					refusedCallIds.clear();
					bridgedCallIds.clear();
					const savedSink = st.sink;
					activeTurn.compacting = true;
					let r: CompactResult;
					try {
						r = await runAgyCompact(st, agy, {
							signal: turnSignal,
							timeoutMs: o.compactTimeoutMs ?? COMPACT_TIMEOUT_MS,
							modelId: model.id,
							contextWindow: model.contextWindow,
						});
					} finally {
						activeTurn.compacting = false;
						st.sink = savedSink;
					}
					addTokens(extra, r.usage);
					if (activeTurn.aborted || activeTurn.legSignal?.aborted || st.closed) {
						return finishCurrent("aborted", "Request was aborted", false, turnUsage());
					}
					if (!agy.conn.alive || st.agy !== agy) {
						return finishCurrent("error", "Antigravity compaction failed mid-turn", false, turnUsage());
					}
					o.status?.(undefined);
					if (r.status === "compacted") {
						activeTurn.answer?.note(`↻ ${compactionNotice(r)}`);
						activeTurn.answer?.gap();
						sawTurnUsage = false;
						try {
							o.onCompacted?.({ sessionId: key, piWillEmitCompact: true });
						} catch {}
						blocks = [{ type: "text", text: MID_TURN_COMPACT_CONTINUE }];
						continue;
					}
					blocks = [{ type: "text", text: MID_TURN_COMPACT_RESUME }];
					continue;
				}
				// an ask_question agy waits on: its choices in a picker, the pick sent as the next prompt
				if (question && endedTurn) {
					st.waitingForQuestion = true;
					const c = o.approvals?.();
					const q = parseAskQuestion(question.text, question.input);
					if (answered < QUESTIONS_PER_TURN && c?.hasUI && c.ui && q.options.length) {
						const pick = await pickAnswer(c.ui, q, turnSignal);
						if (activeTurn.aborted || activeTurn.legSignal?.aborted) {
							return finishCurrent("aborted", "Request was aborted", true, turnUsage());
						}
						if (pick !== undefined) {
							answered++;
							activeTurn.answer?.note(`? ${clip1(q.question || "Antigravity asks", 80)} → ${clip1(pick, 80)}`);
							activeTurn.answer?.gap();
							blocks = [{ type: "text", text: pick }];
							continue;
						}
					}
					waiting = true; // the user's next message is agy's answer
				}
				break;
			}
			const reason = response?.stopReason;
			const ok = reason === "end_turn" || reason === "max_tokens" || reason === "max_turn_requests";
			let u = turnUsage();
			if (reason === "end_turn") {
				try {
					const used = agy.contextUsed;
					if (endedTurn && !waiting && !st.closed && !activeTurn.aborted && !activeTurn.legSignal?.aborted && activeTurn.answer && !activeTurn.parked.size && !activeTurn.deferredInFlight.size && sawTurnUsage && used !== undefined) {
						const threshold = o.compactionThreshold?.(model.id, effectiveContextWindow(model.id, agy.contextSize, model.contextWindow));
						if (threshold !== undefined && used <= threshold) st.compactHighWater = undefined;
						if (threshold !== undefined && used > threshold && canAutoCompactViaSlash(st, agy, threshold) && (st.compactHighWater === undefined || used >= st.compactHighWater + COMPACT_RETRY_GROWTH)) {
							activeTurn.compacting = true;
							const r = await runAgyCompact(st, agy, { signal: turnSignal, timeoutMs: o.compactTimeoutMs ?? COMPACT_TIMEOUT_MS, modelId: model.id, contextWindow: model.contextWindow });
							addTokens(extra, r.usage);
							const actual = turnUsage().agyActual;
							if (actual) u.agyActual = actual;
							if (!st.closed && r.status === "compacted") {
								if (r.afterUsed !== undefined) u = turnUsage();
								const notice = compactionNotice(r);
								activeTurn.answer.note(`↻ ${notice}`);
								const piWillEmitCompact = r.afterUsed === undefined || r.afterUsed > threshold;
								if (piWillEmitCompact) {
									st.pendingAutoCompaction = {
										responseId: st.acpSessionId ?? agy.sessionId,
										timestamp: activeTurn.answer.msg.timestamp,
										beforeUsed: r.beforeUsed,
									};
								}
								try {
									o.onCompacted?.({ sessionId: key, piWillEmitCompact });
								} catch {}
							}
						}
					}
				} finally {
					// agy's real turn already completed; Esc or a maintenance failure cannot undo it.
					finishCurrent("stop", undefined, true, u);
				}
				return;
			}
			if (reason === "max_turn_requests") return finishCurrent("stop", undefined, ok, u);
			if (reason === "max_tokens") return finishCurrent("length", undefined, ok, u);
			if (reason === "refusal") return finishCurrent("error", "Antigravity refused to answer this", false, u);
			if (reason === "cancelled") return finishCurrent("error", "Antigravity cancelled the turn", false, u);
			return finishCurrent("error", `Antigravity ended the turn (${clip1(reason ?? "no stop reason", 40)})`, false, u);
		} finally {
			clearMidTurnSettle();
			if (activeTurn.flushTimer) {
				clearTimeout(activeTurn.flushTimer);
				activeTurn.flushTimer = undefined;
			}
			for (const c of activeTurn.parked.values()) c.resolve({ content: [{ type: "text", text: "Antigravity turn ended" }], isError: true });
			activeTurn.parked.clear();
			activeTurn.queued.length = 0;
			if (activeTurn.answer) recordAnswer(activeTurn.answer, false);
			if (busyLedgerId) ledger?.setBusy(busyLedgerId, st, false);
			turnAc.abort(); // a dialog or deferred tool still open for this turn closes with it
			for (const ac of activeTurn.deferredInFlight) ac.abort();
			activeTurn.deferredInFlight.clear();
			detachLegSignal();
			st.sink = undefined;
			if (st.activeTurn === activeTurn) st.activeTurn = undefined;
			st.busy = false;
			scheduleIdleClose(st);
			o.status?.(waiting ? WAITING_STATUS : undefined);
			resolveDone();
		}
	}

	// agy's own sign-in: configured whenever agy is there. An API-key account: pi's /login asks for the
	// key (masked) and keeps it in its credential store; agy gets it in its environment only.
	const apiKeyAuth = o.keyAuth
		? {
				name: `Antigravity API key (account ${account})`,
				login: async (interaction: any) => ({ type: "api_key" as const, key: String(await interaction.prompt({ type: "secret", message: `API key for the Antigravity account "${account}"` })).trim() }),
				check: async (input: any) => (input?.credential?.key ? { type: "api_key" as const, source: "stored credential" } : undefined),
				resolve: async (input: any) => (input?.credential?.key ? { auth: { apiKey: input.credential.key }, source: "stored credential" } : undefined),
			}
		: {
				name: `Antigravity sign-in (agy; account ${account})`,
				check: async () => auth,
				resolve: async () => ({ auth: {}, source: auth.source }),
			};
	const provider = {
		id: pid,
		name: account === "default" ? "Antigravity" : `Antigravity: ${account}`,
		baseUrl: "acp:agy",
		auth: { apiKey: apiKeyAuth },
		getModels: () => models,
		streamSimple,
		stream: streamSimple,
	};
	return {
		provider,
		get models() {
			return models;
		},
		sessions,
		compact,
		/** Detaches a pi session from its current agy session (used after pi-side manual /compact when agy does not advertise /compact). */
		detachSession(sessionId: string, agySessionId?: string) {
			const st = sessions.get(sessionId);
			const targetId = agySessionId ?? st?.acpSessionId;
			if (st) {
				drop(st);
				st.acpSessionId = undefined;
				st.produced = [];
				st.compactHighWater = undefined;
				st.observedContextUsed = undefined;
				st.pendingAutoCompaction = undefined;
				st.waitingForQuestion = false;
				st.failedSent = undefined;
				st.baseSectionHashes = undefined;
				st.lastSectionHashes = undefined;
				if (targetId) ledger?.remove(targetId, st);
			} else if (targetId) {
				ledger?.remove(targetId, {});
			}
		},
		consumeAutoCompaction,
		/** Whether a turn of this pi session is still running in agy (a step, a tool call, a parked bridged call). */
		busy(sessionId: string) {
			const st = sessions.get(sessionId);
			return !!st && (st.busy || !!st.activeTurn);
		},
		/** Where model changes are announced (the session's ctx.modelRegistry). */
		bind(r: Registry | undefined) {
			registry = r;
		},
		/** The account's models, as a session listed them; pi's /model shows them after its refresh. */
		setModels,
		/** Ends every agy process (pi's session ends). Pass `{ permanent: true }` when tearing down the provider permanently (e.g. reload/shutdown). */
		async closeAll(opts?: { permanent?: boolean }) {
			if (opts?.permanent) disposed = true;
			const writing = [...summaries];
			summaries.clear();
			const all = [...sessions.values()];
			sessions.clear();
			for (const st of all) {
				st.closed = true;
				st.sink = undefined;
				clearIdleClose(st);
				if (st.activeTurn) st.activeTurn.abort("Session closed");
			}
			// each session's locks go only once its agy has ended
			await Promise.all([
				...all.map(async (st) => {
					const agy = st.agy;
					st.agy = undefined;
					st.bridgeMounted = false;
					await agy?.close().catch(() => {});
					if (st.closingAgy) await st.closingAgy;
					await st.bridge?.close().catch(() => {});
					st.denyFile?.cleanupSync();
					st.denyFile = undefined;
					ledger?.releaseAll(st);
				}),
				...writing.map((s) => s.close().catch(() => {})),
			]);
		},
		/** SIGTERM to every agy process, synchronously (pi's process exits). */
		killAll() {
			disposed = true;
			for (const s of summaries) s.conn.killNow();
			for (const st of sessions.values()) {
				st.closed = true;
				st.sink = undefined;
				clearIdleClose(st);
				st.agy?.conn.killNow();
				for (const a of st.closingAgys ?? []) a.conn.killNow();
				st.bridge?.cleanupSync();
				st.denyFile?.cleanupSync();
			}
		},
	};
}
