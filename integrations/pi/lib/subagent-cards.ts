// Structured subagent cards for Deckhand's right sidebar (docs/GUIDE.md, docs/PROTOCOL.md §5).
// Reads pi-subagents' asyncSnapshot runs plus an optional, bounded, mtime+size-cached view of
// each listed run's status.json under pi-subagents' temp root. Every third-party field is optional:
// a missing, renamed, or corrupt field omits its chip/field and never breaks the panel.

import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { ANSI, duration, redact } from "./text.ts";
import {
	type Data,
	type Line,
	type PanelChip,
	type PanelRowAction,
	PANEL_ROW_ID_MAX,
	PANEL_SUBTITLE_MAX,
	PANEL_TEXT_MAX,
	type Run,
	type Tone,
	cutUtf8Bytes,
	listedRuns,
	one,
	runningCount,
} from "./rows.ts";

export const SUBAGENT_CARDS_MAX = 12;
export const SUBAGENT_CONTROL_EVENT = "subagent:control-event";
export const ATTENTION_GRACE_MS = 5_000; // grace window when a control event arrives before the snapshot shows needs_attention

const STATUS_MAX_BYTES = 256 * 1024;
const SESSION_TAIL_BYTES = 512 * 1024;
const AGY_MODEL_RE = /^antigravity(?:$|-|\/)/i;
const AGY_PROVIDER_RE = /^antigravity(?:$|-)/i;
const ROW_ID_RE = /^[A-Za-z0-9_.:-]+$/;
const SAFE_SEGMENT_RE = /^[A-Za-z0-9._-]+$/;
const INVISIBLE_RE = /[\u0000-\u001f\u007f-\u009f\u200b-\u200f\u202a-\u202e\u2060-\u206f\ufeff]/g;
const LIVE_STATES = new Set(["running", "queued", "pending", "paused"]);

export type AttentionKind = "supervisor" | "attention";
export interface AttentionEntry { kind: AttentionKind; at: number; seen: boolean }
export type ControlActionId = "interrupt" | "stop-run";
export interface ControlSpec { id: ControlActionId; label: string; tone: Tone }
export interface StatusTokens { window?: number; windowPeak?: number; total?: number }
export interface StatusStepInfo {
	workflowKey?: string; runId?: string; agent?: string; sessionName?: string;
	model?: string; thinking?: string; contextLimit?: number; tokens?: StatusTokens;
	outputFile?: string; transcriptPath?: string; sessionFile?: string;
	runnerType?: string; runnerStop?: boolean; currentTool?: string;
}
export interface StatusInfo {
	mode?: string; outputFile?: string; sessionFile?: string;
	contextLimit?: number; totalTokens?: StatusTokens; steps?: StatusStepInfo[];
}
export interface SubagentCardTarget {
	rowId: string; runId: string; isMultiStep: boolean; live: boolean;
	controlAction?: ControlActionId; outputFile?: string; transcriptPath?: string; sessionFile?: string;
}

const posInt = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) && v >= 0 ? Math.floor(v) : undefined);
const optStr = (v: unknown): string | undefined => (typeof v === "string" && v.trim() ? v.trim() : undefined);
const isObj = (v: unknown): v is Record<string, unknown> => Boolean(v) && typeof v === "object" && !Array.isArray(v);

function parseTokens(raw: unknown): StatusTokens | undefined {
	if (!isObj(raw)) return undefined;
	const w = posInt(raw.window), wp = posInt(raw.windowPeak), tot = posInt(raw.total);
	if (w === undefined && wp === undefined && tot === undefined) return undefined;
	return { ...(w !== undefined ? { window: w } : {}), ...(wp !== undefined ? { windowPeak: wp } : {}), ...(tot !== undefined ? { total: tot } : {}) };
}

function parseStatusJson(raw: unknown): StatusInfo | undefined {
	if (!isObj(raw)) return undefined;
	const info: StatusInfo = {
		mode: optStr(raw.mode),
		outputFile: optStr(raw.outputFile),
		sessionFile: optStr(raw.sessionFile),
		contextLimit: posInt(raw.contextLimit),
		totalTokens: parseTokens(raw.totalTokens),
	};
	if (Array.isArray(raw.steps)) {
		const steps: StatusStepInfo[] = [];
		for (let i = 0; i < raw.steps.length && i < 64; i++) {
			const sr = raw.steps[i];
			if (!isObj(sr)) continue;
			const runner = isObj(sr.runner) ? sr.runner : undefined;
			const caps = runner && isObj(runner.capabilities) ? runner.capabilities : undefined;
			steps.push({
				workflowKey: optStr(sr.workflowKey),
				runId: optStr(sr.runId),
				agent: optStr(sr.agent),
				sessionName: optStr(sr.sessionName),
				model: (isObj(sr.resolvedModel) ? optStr(sr.resolvedModel.model) : undefined) ?? optStr(sr.model),
				thinking: optStr(sr.thinking),
				contextLimit: posInt(sr.contextLimit),
				tokens: parseTokens(sr.tokens),
				outputFile: optStr(sr.outputFile) ?? optStr(sr.structuredOutputPath),
				transcriptPath: optStr(sr.transcriptPath),
				sessionFile: optStr(sr.sessionFile),
				runnerType: runner ? optStr(runner.type) : undefined,
				runnerStop: caps && typeof caps.stop === "boolean" ? caps.stop : undefined,
				currentTool: optStr(sr.currentTool),
			});
		}
		if (steps.length) info.steps = steps;
	}
	return info;
}

/** Resolves pi-subagents' async run directory (`<tempRoot>/async-subagent-runs`). */
export function defaultAsyncRunsRoot(): string {
	const configured = process.env.PI_SUBAGENTS_TEMP_ROOT?.trim();
	if (configured) return path.join(path.resolve(configured), "async-subagent-runs");
	const scope = typeof process.getuid === "function" ? `uid-${process.getuid()}` : "shared";
	return path.join(os.tmpdir(), `pi-subagents-${scope}`, "async-subagent-runs");
}

/** Resolves pi's sessions directory, matching pi's getSessionsDir() (honouring PI_CODING_AGENT_DIR). */
export function defaultPiSessionsDir(): string {
	const envDir = process.env.PI_CODING_AGENT_DIR?.trim();
	const agentDir = envDir
		? envDir === "~"
			? os.homedir()
			: envDir.startsWith("~/")
				? path.join(os.homedir(), envDir.slice(2))
				: path.resolve(envDir)
		: path.join(os.homedir(), ".pi", "agent");
	return path.join(agentDir, "sessions");
}

const safeSegment = (id: string) => id.length > 0 && id.length <= 128 && id !== "." && id !== ".." && SAFE_SEGMENT_RE.test(id);

function normalizeSessionDirs(sessionsDir?: string | readonly string[]): string[] {
	const raw = sessionsDir === undefined ? [defaultPiSessionsDir()] : typeof sessionsDir === "string" ? [sessionsDir] : sessionsDir;
	const home = path.resolve(os.homedir());
	const out: string[] = [];
	const seen = new Set<string>();
	for (const dir of raw) {
		if (typeof dir !== "string" || !dir.trim()) continue;
		const resolved = path.resolve(dir);
		if (resolved === path.parse(resolved).root || resolved === home) continue;
		if (!seen.has(resolved)) {
			seen.add(resolved);
			out.push(resolved);
		}
	}
	if (!out.length) out.push(path.resolve(defaultPiSessionsDir()));
	return out;
}

/**
 * Builds allowed session directories: default pi sessions dir plus an optional active custom
 * session root (e.g. Atlas Home). When `sessionFile` is known, scopes to its per-parent child dir
 * (`<dirname>/<stem>`) matching pi-subagents' layout rather than widening to the whole parent dir.
 */
export function subagentSessionDirs(sessionDir?: string, sessionFile?: string, defaultDir = defaultPiSessionsDir()): string[] {
	const extra: string[] = [];
	if (typeof sessionFile === "string" && path.isAbsolute(sessionFile)) {
		const dir = path.dirname(path.resolve(sessionFile));
		const stem = path.basename(sessionFile, ".jsonl");
		if (dir !== path.parse(dir).root && stem && stem !== "." && stem !== "..") extra.push(path.join(dir, stem));
	} else if (typeof sessionDir === "string" && path.isAbsolute(sessionDir)) {
		extra.push(sessionDir);
	}
	return normalizeSessionDirs([defaultDir, ...extra]);
}

function overrideWindowTokens(base: StatusTokens | undefined, nextWindow: number, limit?: number): StatusTokens {
	const out: StatusTokens = { ...(base ?? {}), window: nextWindow };
	if (out.windowPeak !== undefined && (out.windowPeak === base?.window || (limit !== undefined && out.windowPeak > limit))) {
		out.windowPeak = nextWindow;
	}
	return out;
}

interface SessionUsage {
	totalTokens: number;
	isAgy: boolean;
}

function parseLatestSessionUsage(text: string): SessionUsage | undefined {
	let end = text.length;
	while (end > 0) {
		const nl = text.lastIndexOf("\n", end - 1);
		const line = text.slice(nl + 1, end).trim();
		end = nl;
		if (!line || line[0] !== "{") continue;
		let entry: unknown;
		try {
			entry = JSON.parse(line);
		} catch {
			continue;
		}
		if (!isObj(entry) || entry.type !== "message" || !isObj(entry.message)) continue;
		const msg = entry.message;
		if (msg.role !== "assistant" || !isObj(msg.usage)) continue;
		const rawTotal = msg.usage.totalTokens;
		if (typeof rawTotal !== "number" || !Number.isFinite(rawTotal) || !Number.isInteger(rawTotal) || rawTotal <= 0) continue;
		const isAgy = msg.api === "antigravity-acp" || AGY_PROVIDER_RE.test(String(msg.provider ?? ""));
		return { totalTokens: rawTotal, isAgy };
	}
	return undefined;
}

/** Bounded, mtime+size-cached reader for `<asyncRoot>/<runId>/status.json` (listed runs only, <=256 KiB, no symlinks). */
export class SubagentStatusCache {
	readonly root: string;
	readonly sessionsDir: string;
	readonly sessionsDirs: readonly string[];
	private readonly onRead?: () => void;
	private readonly entries = new Map<string, { mtimeMs: number; size: number; data?: StatusInfo }>();
	private readonly sessionEntries = new Map<string, { realPath: string; mtimeMs: number; size: number; usage?: SessionUsage }>();

	constructor(asyncRoot?: string, onRead?: () => void, sessionsDir?: string | readonly string[]) {
		this.root = path.resolve(asyncRoot ?? defaultAsyncRunsRoot());
		this.onRead = onRead;
		this.sessionsDirs = normalizeSessionDirs(sessionsDir);
		this.sessionsDir = this.sessionsDirs[0]!;
	}

	private readSessionUsage(sessionFile: string): SessionUsage | undefined {
		const checked = checkContainedInAny(sessionFile, this.sessionsDirs, false);
		if (checked.status !== "ok") {
			this.sessionEntries.delete(sessionFile);
			return undefined;
		}
		let st: fs.Stats;
		try {
			st = fs.lstatSync(checked.path);
		} catch {
			this.sessionEntries.delete(sessionFile);
			return undefined;
		}
		if (!st.isFile() || st.size <= 0) {
			this.sessionEntries.delete(sessionFile);
			return undefined;
		}
		const prev = this.sessionEntries.get(sessionFile);
		if (prev && prev.realPath === checked.path && prev.mtimeMs === st.mtimeMs && prev.size === st.size) {
			return prev.usage;
		}
		let usage: SessionUsage | undefined;
		let fd: number | undefined;
		let cacheMtime = st.mtimeMs;
		let cacheSize = st.size;
		try {
			const openFlags = fs.constants.O_RDONLY | (fs.constants.O_NOFOLLOW ?? 0) | (fs.constants.O_NONBLOCK ?? 0);
			try {
				fd = fs.openSync(checked.path, openFlags);
			} catch (e: unknown) {
				const code = (e as { code?: unknown } | undefined)?.code;
				if (code === "EINVAL" || code === "ERR_INVALID_ARG_TYPE") fd = fs.openSync(checked.path, "r");
				else throw e;
			}
			const fst = fs.fstatSync(fd);
			if (fst.isFile() && fst.size > 0) {
				cacheMtime = fst.mtimeMs;
				cacheSize = fst.size;
				const readLen = Math.min(fst.size, SESSION_TAIL_BYTES);
				const offset = fst.size - readLen;
				const buf = Buffer.allocUnsafe(readLen);
				let got = 0;
				while (got < readLen) {
					const n = fs.readSync(fd, buf, got, readLen - got, offset + got);
					if (n <= 0) break;
					got += n;
				}
				if (got > 0) {
					let text = buf.subarray(0, got).toString("utf8");
					if (offset > 0) {
						const nl = text.indexOf("\n");
						text = nl >= 0 ? text.slice(nl + 1) : "";
					}
					usage = parseLatestSessionUsage(text);
				}
			}
		} catch {
			usage = undefined;
		} finally {
			if (fd !== undefined) try { fs.closeSync(fd); } catch {}
		}
		this.sessionEntries.set(sessionFile, { realPath: checked.path, mtimeMs: cacheMtime, size: cacheSize, usage });
		return usage;
	}

	private withSessionOccupancy(info: StatusInfo, liveSessions: Set<string>): StatusInfo {
		const steps = info.steps;
		if (!steps?.length) {
			if (!info.sessionFile || !info.totalTokens) return info;
			liveSessions.add(info.sessionFile);
			const usage = this.readSessionUsage(info.sessionFile);
			if (!usage) return info;
			const overLimit = info.totalTokens.window !== undefined && info.contextLimit !== undefined && info.totalTokens.window > info.contextLimit;
			if (!usage.isAgy && !(overLimit && usage.totalTokens < info.totalTokens.window!)) return info;
			return { ...info, totalTokens: overrideWindowTokens(info.totalTokens, usage.totalTokens, info.contextLimit) };
		}
		const isSingle = steps.length === 1;
		let changed = false;
		let singleOverride: number | undefined;
		const nextSteps = steps.map((step) => {
			const sf = isSingle ? (step.sessionFile ?? info.sessionFile) : step.sessionFile;
			if (!sf) return step;
			const tok = step.tokens ?? (isSingle ? info.totalTokens : undefined);
			const overLimit = tok?.window !== undefined && step.contextLimit !== undefined && tok.window > step.contextLimit;
			const isAgyModel = step.model !== undefined && AGY_MODEL_RE.test(step.model);
			if (!isAgyModel && !overLimit) return step;
			liveSessions.add(sf);
			const usage = this.readSessionUsage(sf);
			if (!usage) return step;
			const shouldApply = usage.isAgy || (overLimit && tok?.window !== undefined && usage.totalTokens < tok.window);
			if (!shouldApply) return step;
			changed = true;
			if (isSingle) singleOverride = usage.totalTokens;
			return { ...step, tokens: overrideWindowTokens(step.tokens, usage.totalTokens, step.contextLimit) };
		});
		if (!changed) return info;
		return {
			...info,
			steps: nextSteps,
			...(singleOverride !== undefined && info.totalTokens
				? { totalTokens: overrideWindowTokens(info.totalTokens, singleOverride, steps[0]?.contextLimit ?? info.contextLimit) }
				: {}),
		};
	}

	sync(runIds: Iterable<string>): Map<string, StatusInfo> {
		const live = new Set<string>();
		const liveSessions = new Set<string>();
		const out = new Map<string, StatusInfo>();
		for (const rawId of runIds) {
			if (typeof rawId !== "string" || !safeSegment(rawId)) continue;
			live.add(rawId);
			const dir = path.join(this.root, rawId);
			if (path.dirname(dir) !== this.root || path.basename(dir) !== rawId) continue;
			const fp = path.join(dir, "status.json");
			let st: fs.Stats;
			try { st = fs.lstatSync(fp); } catch { this.entries.delete(rawId); continue; }
			if (!st.isFile() || st.size <= 0 || st.size > STATUS_MAX_BYTES) { this.entries.delete(rawId); continue; }
			const prev = this.entries.get(rawId);
			if (prev && prev.mtimeMs === st.mtimeMs && prev.size === st.size) {
				if (prev.data) out.set(rawId, this.withSessionOccupancy(prev.data, liveSessions));
				continue;
			}
			let parsed: StatusInfo | undefined;
			let fd: number | undefined;
			try {
				this.onRead?.();
				fd = fs.openSync(fp, "r");
				const fst = fs.fstatSync(fd);
				if (fst.isFile() && fst.size > 0 && fst.size <= STATUS_MAX_BYTES) {
					const buf = Buffer.allocUnsafe(fst.size);
					const n = fs.readSync(fd, buf, 0, fst.size, 0);
					parsed = parseStatusJson(JSON.parse(buf.subarray(0, n).toString("utf8")));
				}
			} catch { parsed = undefined; } finally {
				if (fd !== undefined) try { fs.closeSync(fd); } catch {}
			}
			this.entries.set(rawId, { mtimeMs: st.mtimeMs, size: st.size, data: parsed });
			if (parsed) out.set(rawId, this.withSessionOccupancy(parsed, liveSessions));
		}
		for (const id of this.entries.keys()) if (!live.has(id)) this.entries.delete(id);
		for (const sf of this.sessionEntries.keys()) if (!liveSessions.has(sf)) this.sessionEntries.delete(sf);
		return out;
	}

	clear(): void {
		this.entries.clear();
		this.sessionEntries.clear();
	}
}

/** Deterministic, valid panel row id derived from runId + optional step key (never array position). */
export function subagentRowId(runId: string, stepId?: string): string {
	const direct = stepId !== undefined ? `${runId}:${stepId}` : runId;
	if (direct.length > 0 && Buffer.byteLength(direct, "utf8") <= PANEL_ROW_ID_MAX && ROW_ID_RE.test(direct)) return direct;
	const seed = stepId !== undefined ? `${runId}\0${stepId}` : runId;
	return `sub-${createHash("sha256").update(seed).digest("hex").slice(0, 16)}`;
}

/** Sanitizes untrusted agent-written task text for card subtitles: inert, redacted, no placeholder. */
export function cleanSubtitle(raw: unknown): string | undefined {
	if (typeof raw !== "string") return undefined;
	const plain = raw.replace(ANSI, "").replace(/\r?\n+/g, " ").replace(INVISIBLE_RE, " ").replace(/\s+/g, " ").trim();
	if (!plain || plain.toLowerCase() === "[prompt redacted]") return undefined;
	const head = plain.length > 4096 ? plain.slice(0, 4096).replace(/[\w+/=.-]+$/, "") : plain;
	const safe = redact(head, true).replace(/\s+/g, " ").trim();
	if (!safe || safe.toLowerCase() === "[prompt redacted]") return undefined;
	return cutUtf8Bytes(safe, PANEL_SUBTITLE_MAX);
}

const takeTwoLines = (t: unknown): string =>
	typeof t === "string" ? t.split(/\r?\n/).map((s) => s.trim()).filter(Boolean).slice(0, 2).join(" ") : "";

/**
 * Extracts `[runId, Map<stepKey, taskText>]` from a `subagent` tool call and result using
 * pi-subagents 0.84.0's generated workflow keys: `""` for single runs, `task-<1..N>` for `tasks`,
 * `step-<N>` and `step-<N>-<M>` for `chain` steps and parallel groups.
 */
export function subagentCardTasks(input: unknown, details: unknown): [string, Map<string, string>] | undefined {
	type Item = { task?: unknown; parallel?: { task?: unknown }[] };
	const i = input as { action?: unknown; task?: unknown; tasks?: Item[]; chain?: Item[] } | undefined;
	const d = details as { asyncId?: unknown; runId?: unknown } | undefined;
	const id = d?.asyncId ?? d?.runId;
	if (!i || i.action !== undefined || typeof id !== "string" || !id) return undefined;
	const map = new Map<string, string>();
	if (Array.isArray(i.tasks)) {
		i.tasks.forEach((item, idx) => {
			const txt = takeTwoLines(item?.task);
			if (txt) map.set(`task-${idx + 1}`, txt);
		});
	} else if (Array.isArray(i.chain)) {
		i.chain.forEach((step, idx) => {
			if (step && typeof step === "object" && "parallel" in step && Array.isArray(step.parallel)) {
				step.parallel.forEach((p, pIdx) => {
					const txt = takeTwoLines(p?.task);
					if (txt) map.set(`step-${idx + 1}-${pIdx + 1}`, txt);
				});
			} else if (step && typeof step === "object" && !("parallel" in step)) {
				const txt = takeTwoLines(step.task);
				if (txt) map.set(`step-${idx + 1}`, txt);
			}
		});
	} else {
		const txt = takeTwoLines(i.task);
		if (txt) map.set("", txt);
	}
	return map.size > 0 ? [id, map] : undefined;
}

/** Recovers `runId -> Map<stepKey, taskText>` from a pi session branch across reload/resume. */
export function subagentCardTasksFromBranch(entries: Iterable<unknown>): Map<string, Map<string, string>> {
	const calls = new Map<string, unknown>();
	const out = new Map<string, Map<string, string>>();
	for (const raw of entries) {
		const e = raw as { type?: string; message?: { role?: string; content?: unknown; toolCallId?: unknown; toolName?: unknown; isError?: unknown; details?: unknown } } | undefined;
		if (e?.type !== "message" || !e.message) continue;
		const m = e.message;
		if (m.role === "assistant" && Array.isArray(m.content)) {
			for (const b of m.content) if (isObj(b) && b.type === "toolCall" && b.name === "subagent" && typeof b.id === "string") calls.set(b.id, b.arguments);
		} else if (m.role === "toolResult" && m.toolName === "subagent" && !m.isError && typeof m.toolCallId === "string") {
			const args = calls.get(m.toolCallId);
			const parsed = args ? subagentCardTasks(args, m.details) : undefined;
			if (parsed) out.set(parsed[0], parsed[1]);
		}
	}
	return out;
}

const formatTokens = (n: number) => (n >= 1_000_000 ? `${(n / 1_000_000).toFixed(1).replace(/\.0$/, "")}M` : n >= 1000 ? `${Math.round(n / 1000)}k` : String(n));
const shortModel = (model: string) => { const s = model.lastIndexOf("/"); return s >= 0 && s < model.length - 1 ? model.slice(s + 1) : model; };

function countNested(node: Run | undefined): number {
	if (!node || !Array.isArray(node.children) || !node.children.length) return 0;
	return node.children.reduce((n, ch) => (!ch || ch.kind === "host-step" ? n : n + 1 + countNested(ch)), 0);
}

function runAttachedNested(run: Run): number {
	if (!Array.isArray(run.children) || !run.children.length) return 0;
	return run.children.reduce((n, ch) => (!ch || ch.kind === "step" || ch.kind === "host-step" ? n : n + 1 + countNested(ch)), 0);
}

function matchStepInfo(status: StatusInfo | undefined, stepNode: Run | undefined, isSingle: boolean, claimed?: Set<StatusStepInfo>): StatusStepInfo | undefined {
	const steps = status?.steps;
	if (!steps?.length) return undefined;
	const avail = (s: StatusStepInfo) => !claimed || !claimed.has(s);
	if (stepNode?.id) {
		const byKey = steps.find((s) => avail(s) && (s.workflowKey === stepNode.id || s.runId === stepNode.id));
		if (byKey) { claimed?.add(byKey); return byKey; }
	}
	if (isSingle && avail(steps[0])) { claimed?.add(steps[0]); return steps[0]; }
	return undefined;
}

function attentionKeysFor(runId: string, stepNode: Run | undefined, stepInfo: StatusStepInfo | undefined, isMultiStep: boolean): string[] {
	const keys: string[] = [];
	const childRunId = stepInfo?.runId;
	const stepId = optStr(stepNode?.id);
	const wfKey = stepInfo?.workflowKey ?? (stepId && !stepId.startsWith("step:") ? stepId : undefined);
	if (childRunId) {
		if (wfKey) keys.push(`${childRunId}:${wfKey}`);
		keys.push(`${childRunId}:step:0`, childRunId);
	}
	if (stepId) keys.push(`${runId}:${stepId}`);
	if (!isMultiStep) keys.push(`${runId}:step:0`, runId);
	else keys.push(runId);
	return keys;
}

/**
 * Updates `seen` on attention entries whose node is currently running with snapshot
 * `activity.state === "needs_attention"`, and drops entries once seen-then-cleared or past grace.
 */
export function pruneAttention(
	attention: Map<string, AttentionEntry>,
	runs: readonly Run[],
	statuses?: ReadonlyMap<string, StatusInfo>,
	now = Date.now(),
): void {
	if (!attention.size) return;
	const activeKeys = new Set<string>();
	for (const r of runs) {
		if (!r?.id || r.state === "paused") continue;
		const status = statuses?.get(r.id);
		const stepKids = Array.isArray(r.children) ? r.children.filter((c) => c && c.kind === "step") : [];
		if (stepKids.length > 1) {
			const claimed = new Set<StatusStepInfo>();
			for (const ch of stepKids) {
				const info = matchStepInfo(status, ch, false, claimed);
				const st = String(ch.state ?? r.state ?? "");
				if (st !== "running" || optStr(ch.activity?.state) !== "needs_attention") continue;
				for (const k of attentionKeysFor(r.id, ch, info, true)) activeKeys.add(k);
			}
		} else {
			const ch = stepKids[0];
			const info = matchStepInfo(status, ch, true);
			const st = String(ch?.state ?? r.state ?? "");
			const act = optStr(ch?.activity?.state) ?? optStr(r.activity?.state);
			if (st !== "running" || act !== "needs_attention") continue;
			for (const k of attentionKeysFor(r.id, ch, info, false)) activeKeys.add(k);
		}
	}
	for (const [key, entry] of attention) {
		if (activeKeys.has(key)) entry.seen = true;
		else if (entry.seen || now - entry.at >= ATTENTION_GRACE_MS) attention.delete(key);
	}
}

function classifyCard(rawState: string, activityState: string | undefined, attn: AttentionKind | undefined): { group: 0 | 1 | 2; badge: string; tone: Tone; icon: string; live: boolean } {
	if (rawState === "paused") return { group: 1, badge: "Paused", tone: "warning", icon: "‖", live: true };
	if (rawState === "running" && activityState === "needs_attention") {
		if (attn === "supervisor") return { group: 0, badge: "Waiting on supervisor", tone: "warning", icon: "!", live: true };
		return { group: 0, badge: "Needs attention", tone: "warning", icon: "!", live: true };
	}
	if (rawState === "running") return { group: 1, badge: "Running", tone: "accent", icon: "●", live: true };
	if (rawState === "queued" || rawState === "pending") return { group: 1, badge: "Queued", tone: "muted", icon: "…", live: true };
	if (rawState === "complete" || rawState === "completed") return { group: 2, badge: "Done", tone: "success", icon: "✓", live: false };
	if (rawState === "partial") return { group: 2, badge: "Partial", tone: "warning", icon: "!", live: false };
	if (rawState === "stopped") return { group: 2, badge: "Stopped", tone: "muted", icon: "■", live: false };
	if (rawState === "rejected") return { group: 2, badge: "Rejected", tone: "error", icon: "✗", live: false };
	return { group: 2, badge: "Failed", tone: "error", icon: "✗", live: false };
}

/** Whole-run control actions only: Interrupt for running single native pi; Stop run / Stop whole run for other live runs. */
export function controlActionFor(opts: {
	runKind?: string; runState: string; stepState: string; isMultiStep: boolean;
	runnerType?: string; runnerStop?: boolean; statusMode?: string;
}): ControlSpec | undefined {
	if (opts.runnerStop === false || opts.runnerType === "external-job") return undefined;
	if (!LIVE_STATES.has(opts.runState)) return undefined;
	const isWorkflow = opts.runKind === "workflow" || opts.statusMode === "workflow";
	if (!opts.isMultiStep && !isWorkflow && opts.runnerType !== "external-cli" && opts.runState === "running" && opts.stepState === "running") {
		return { id: "interrupt", label: "Interrupt", tone: "warning" };
	}
	return { id: "stop-run", label: opts.isMultiStep ? "Stop whole run" : "Stop run", tone: "error" };
}

interface CardItem { group: 0 | 1 | 2; sortTs: number; row: Line; target: SubagentCardTarget }
interface RunGroup { group: 0 | 1 | 2; sortTs: number; tieId: string; header?: Line; cards: CardItem[] }

function disambiguatedTitle(agentName: string, child: Run, duplicate: boolean): string {
	if (!duplicate) return agentName;
	const lbl = one(child.label);
	if (lbl && lbl !== agentName) return `${agentName} · ${lbl}`;
	const cid = optStr(child.id);
	if (cid && cid !== agentName) return `${agentName} · ${one(cid)}`;
	return agentName;
}

function buildCard(
	run: Run,
	stepNode: Run | undefined,
	stepInfo: StatusStepInfo | undefined,
	uniqueStepId: string | undefined,
	title: string,
	isMultiStep: boolean,
	d: Data,
	now: number,
): CardItem {
	const runId = typeof run.id === "string" && run.id ? run.id : "subagent";
	const status = d.statuses?.get(runId);
	const runState = String(run.state ?? "");
	const rawState = !isMultiStep && runState === "paused" ? "paused" : String(stepNode?.state ?? runState);
	const act = stepNode?.activity ?? (!isMultiStep ? run.activity : undefined);
	const currentTool = optStr(act?.currentTool) ?? stepInfo?.currentTool;
	// Snapshot's activity.state is the truth; never let a stale status.json keep attention stuck.
	const activityState = optStr(stepNode?.activity?.state) ?? (!isMultiStep ? optStr(run.activity?.state) : undefined);
	let attn: AttentionKind | undefined;
	if (d.attention?.size) {
		for (const k of attentionKeysFor(runId, stepNode, stepInfo, isMultiStep)) {
			const e = d.attention.get(k);
			if (e) { attn = e.kind; break; }
		}
	}

	const cls = classifyCard(rawState, activityState, attn);
	const rowId = subagentRowId(runId, isMultiStep ? uniqueStepId : undefined);
	const startedAt = posInt(stepNode?.startedAt) ?? posInt(run.startedAt);
	const rawEnded = !cls.live ? (posInt(stepNode?.endedAt) ?? posInt(run.endedAt)) : undefined;
	const endedAt = rawEnded !== undefined && (startedAt === undefined || rawEnded >= startedAt) ? rawEnded : undefined;

	const wfKey = stepInfo?.workflowKey ?? optStr(stepNode?.id);
	const rawTask = isMultiStep
		? (wfKey ? d.stepTasks?.get(runId)?.get(wfKey) : undefined)
		: (d.stepTasks?.get(runId)?.get("") ?? d.tasks?.get(runId)?.[0]);
	const subtitle = cleanSubtitle(rawTask) ?? cleanSubtitle(stepInfo?.sessionName);

	const took = startedAt !== undefined ? ` ${duration(Math.max(0, (endedAt ?? now) - startedAt))}` : "";
	const extra = cls.live ? (currentTool ? ` · ${one(currentTool)}` : "") : cls.badge === "Done" ? "" : ` ${cls.badge.toLowerCase()}`;
	const indent = isMultiStep ? "  " : "";
	const plainBase = `${indent}${cls.icon} ${title}${took}${extra}`;
	const text = cutUtf8Bytes(subtitle ? `${plainBase} — ${subtitle}` : plainBase, PANEL_TEXT_MAX);

	const chips: PanelChip[] = [];
	const modelRaw = optStr(stepNode?.model) ?? optStr(run.model) ?? stepInfo?.model;
	if (modelRaw) chips.push({ label: shortModel(one(modelRaw)), tone: "muted" });
	const thinkingRaw = optStr(stepNode?.thinking) ?? optStr(run.thinking) ?? stepInfo?.thinking;
	if (thinkingRaw) chips.push({ label: one(thinkingRaw), tone: "dim" });
	const tok = stepInfo?.tokens ?? (!isMultiStep ? status?.totalTokens : undefined);
	const used = tok?.window ?? tok?.windowPeak ?? tok?.total;
	const limit = stepInfo?.contextLimit;
	if (used !== undefined && used > 0) {
		chips.push(limit && limit > 0 ? { label: `${formatTokens(used)}/${formatTokens(limit)}`, tone: used / limit >= 0.85 ? "warning" : "dim" } : { label: `${formatTokens(used)} tok`, tone: "dim" });
	}
	if (cls.live && currentTool && !(cls.badge === "Waiting on supervisor" && currentTool === "contact_supervisor")) {
		chips.push({ label: one(currentTool), tone: "accent" });
	}
	const nested = isMultiStep ? countNested(stepNode) : countNested(stepNode) + runAttachedNested(run);
	if (nested > 0) chips.push({ label: `+${nested} nested`, tone: "muted" });

	const ctrl = controlActionFor({
		runKind: run.kind, runState, stepState: rawState, isMultiStep,
		runnerType: stepInfo?.runnerType, runnerStop: stepInfo?.runnerStop, statusMode: status?.mode,
	});
	const actions: PanelRowAction[] | undefined = ctrl ? [{ id: ctrl.id, label: ctrl.label, tone: ctrl.tone, confirm: true }] : undefined;

	const row: Line = {
		text,
		tone: cls.tone,
		id: rowId,
		copy_id: runId,
		title,
		...(subtitle ? { subtitle } : {}),
		badge: cls.badge,
		...(chips.length ? { chips } : {}),
		...(startedAt !== undefined ? { started_ms: startedAt } : {}),
		...(endedAt !== undefined ? { ended_ms: endedAt } : {}),
		clickable: true,
		...(actions ? { actions } : {}),
	};
	const target: SubagentCardTarget = {
		rowId,
		runId,
		isMultiStep,
		live: LIVE_STATES.has(runState),
		controlAction: ctrl?.id,
		outputFile: stepInfo?.outputFile ?? (!isMultiStep ? status?.outputFile : undefined),
		transcriptPath: stepInfo?.transcriptPath,
		sessionFile: stepInfo?.sessionFile ?? (!isMultiStep ? status?.sessionFile : undefined),
	};
	return { group: cls.group, sortTs: startedAt ?? posInt(stepNode?.updatedAt) ?? posInt(run.updatedAt) ?? endedAt ?? 0, row, target };
}

function multiStepHeader(r: Run, count: number, now: number): Line {
	const cls = classifyCard(String(r.state ?? ""), optStr(r.activity?.state), undefined);
	const startedAt = posInt(r.startedAt);
	const endedAt = !cls.live ? posInt(r.endedAt) : undefined;
	const took = startedAt !== undefined ? ` ${duration(Math.max(0, (endedAt ?? now) - startedAt))}` : "";
	const extra = cls.live || cls.badge === "Done" ? "" : ` ${cls.badge.toLowerCase()}`;
	return { text: cutUtf8Bytes(`${cls.icon} ${one(r.kind) || "run"} · ${count} agents${took}${extra}`, PANEL_TEXT_MAX), tone: cls.tone };
}

/** Builds structured subagent card rows (ordered, capped at 12 + "+N more" for truncated cards) and their action lookup map. */
export function subagentCardRows(d: Data, now: number): { rows: Line[]; targets: Map<string, SubagentCardTarget> } {
	const runs = listedRuns(d, now);
	const targets = new Map<string, SubagentCardTarget>();
	if (!runs.length) return { rows: [], targets };

	const active = runningCount(d);
	const groups: RunGroup[] = [];
	let totalCards = 0;

	for (const r of runs) {
		if (!r) continue;
		const runId = typeof r.id === "string" && r.id ? r.id : "subagent";
		const status = d.statuses?.get(runId);
		const stepKids = Array.isArray(r.children) ? r.children.filter((c) => c && c.kind === "step") : [];
		if (stepKids.length > 1) {
			const claimed = new Set<StatusStepInfo>();
			const stepInfos = stepKids.map((ch) => matchStepInfo(status, ch, false, claimed));
			const agentCounts = new Map<string, number>();
			const keyCounts = new Map<string, number>();
			const baseNames = stepKids.map((ch, i) => {
				const name = one(ch.agent ?? stepInfos[i]?.agent ?? ch.label ?? r.label) || "subagent";
				agentCounts.set(name, (agentCounts.get(name) ?? 0) + 1);
				const sid = optStr(ch.id) ?? `child-${i}`;
				keyCounts.set(sid, (keyCounts.get(sid) ?? 0) + 1);
				return name;
			});
			const seenKeys = new Map<string, number>();
			const cards = stepKids.map((ch, i) => {
				const info = stepInfos[i];
				const baseKey = optStr(ch.id) ?? `child-${i}`;
				const occ = seenKeys.get(baseKey) ?? 0;
				seenKeys.set(baseKey, occ + 1);
				// N5: duplicate workflow keys must not collide; disambiguate using step's own runId.
				const uniqueStepId = (keyCounts.get(baseKey) ?? 0) > 1 ? `${baseKey}:${info?.runId ?? occ}` : baseKey;
				const title = disambiguatedTitle(baseNames[i], ch, (agentCounts.get(baseNames[i]) ?? 0) > 1);
				return buildCard(r, ch, info, uniqueStepId, title, true, d, now);
			});
			cards.sort((a, b) => a.group - b.group || b.sortTs - a.sortTs || a.target.rowId.localeCompare(b.target.rowId));
			totalCards += cards.length;
			groups.push({
				group: cards[0].group,
				sortTs: Math.max(...cards.map((c) => c.sortTs)),
				tieId: runId,
				header: multiStepHeader(r, stepKids.length, now),
				cards,
			});
		} else {
			const ch = stepKids[0];
			const info = matchStepInfo(status, ch, true);
			const title = one(ch?.agent ?? info?.agent ?? ch?.label ?? r.label) || "subagent";
			const card = buildCard(r, ch, info, undefined, title, false, d, now);
			totalCards += 1;
			groups.push({ group: card.group, sortTs: card.sortTs, tieId: card.target.rowId, cards: [card] });
		}
	}

	groups.sort((a, b) => a.group - b.group || b.sortTs - a.sortTs || a.tieId.localeCompare(b.tieId));
	const rows: Line[] = [{ text: active ? `Subagents · ${active} running` : "Subagents", head: true }];
	let emitted = 0;
	for (const g of groups) {
		const room = SUBAGENT_CARDS_MAX - emitted;
		if (room <= 0) break;
		const take = g.cards.slice(0, room);
		if (!take.length) continue;
		if (g.header) rows.push(g.header);
		for (const it of take) {
			rows.push(it.row);
			targets.set(it.target.rowId, it.target);
			emitted += 1;
		}
	}
	if (totalCards > emitted) rows.push({ text: `+${totalCards - emitted} more`, tone: "muted" });
	return { rows, targets };
}

function isWithin(child: string, root: string): boolean {
	const rel = path.relative(root, child);
	return rel.length > 0 && !rel.startsWith("..") && !path.isAbsolute(rel);
}

function realDirOrParent(dir: string): string | undefined {
	try { return fs.realpathSync(dir); } catch {}
	const parent = path.dirname(dir);
	if (parent && parent !== dir) {
		try { return path.join(fs.realpathSync(parent), path.basename(dir)); } catch {}
	}
	return undefined;
}

type ContainResult = { status: "ok"; path: string } | { status: "missing" } | { status: "outside" } | { status: "error"; message: string };

function fsErrResult(e: unknown): ContainResult {
	const code = (e as { code?: unknown } | undefined)?.code;
	if (code === "ENOENT" || code === "ENOTDIR") return { status: "missing" };
	if (code === "EACCES" || code === "EPERM") return { status: "error", message: "Permission denied opening subagent file" };
	if (code === "ELOOP") return { status: "error", message: "Too many symbolic links opening subagent file" };
	return { status: "error", message: "Could not read subagent file" };
}

function checkContainedFile(candidate: string, allowedRoot: string, requireRealDir = false): ContainResult {
	if (!path.isAbsolute(candidate)) return { status: "outside" };
	const resolvedRoot = path.resolve(allowedRoot);
	if (requireRealDir) {
		let rst: fs.Stats;
		try { rst = fs.lstatSync(resolvedRoot); } catch (e) { return fsErrResult(e); }
		if (!rst.isDirectory()) return { status: "outside" }; // N2: refuse symlinked run folder
	}
	const realRoot = realDirOrParent(resolvedRoot);
	const resolved = path.resolve(candidate);
	// Lexical gate before any fs syscall on candidate: paths outside allowed roots never touch disk.
	if (!isWithin(resolved, resolvedRoot) && !(realRoot && isWithin(resolved, realRoot))) return { status: "outside" };
	let real: string;
	try { real = fs.realpathSync(resolved); } catch (e) { return fsErrResult(e); }
	const rootForReal = realRoot ?? resolvedRoot;
	if (!isWithin(real, rootForReal) && !isWithin(real, resolvedRoot)) return { status: "outside" };
	return { status: "ok", path: real };
}

function checkContainedInAny(candidate: string, allowedRoots: readonly string[], requireRealDir = false): ContainResult {
	let sawMissing = false;
	let lastErr: string | undefined;
	for (const root of allowedRoots) {
		const r = checkContainedFile(candidate, root, requireRealDir);
		if (r.status === "ok") return r;
		if (r.status === "error") lastErr = r.message;
		else if (r.status === "missing") sawMissing = true;
	}
	if (lastErr) return { status: "error", message: lastErr };
	if (sawMissing) return { status: "missing" };
	return { status: "outside" };
}

/**
 * Resolves the best allowed file to open for a subagent card: outputFile (inside that real run folder)
 * -> transcriptPath (inside allowed session dirs) -> sessionFile (inside allowed session dirs).
 * Refuses paths outside those roots without touching the filesystem on them.
 */
export function resolveSubagentFile(
	target: SubagentCardTarget,
	asyncRoot = defaultAsyncRunsRoot(),
	sessionsDir: string | readonly string[] = defaultPiSessionsDir(),
): { path?: string; error?: string } {
	const runDir = safeSegment(target.runId) ? path.join(path.resolve(asyncRoot), target.runId) : undefined;
	const sessionRoots = normalizeSessionDirs(sessionsDir);
	const checks: [string | undefined, readonly string[], boolean][] = [
		[target.outputFile, runDir ? [runDir] : [], true],
		[target.transcriptPath, sessionRoots, false],
		[target.sessionFile, sessionRoots, false],
	];
	let sawOutside = false;
	let sawMissing = false;
	let lastErr: string | undefined;
	for (const [candidate, roots, realDir] of checks) {
		if (typeof candidate !== "string" || !candidate) continue;
		if (!roots.length) { sawOutside = true; continue; }
		const r = checkContainedInAny(candidate, roots, realDir);
		if (r.status === "ok") return { path: r.path };
		if (r.status === "error") lastErr = r.message;
		else if (r.status === "outside") sawOutside = true;
		else sawMissing = true;
	}
	if (lastErr) return { error: lastErr };
	if (sawOutside) return { error: "Subagent file path is outside the allowed directory" };
	if (sawMissing) return { error: "Subagent output file is no longer on disk" };
	return { error: "No output or transcript file available yet for this subagent" };
}
