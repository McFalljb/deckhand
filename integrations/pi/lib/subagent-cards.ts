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
	type Run,
	type Tone,
	cutUtf8Bytes,
	listedRuns,
	one,
	runningCount,
	subagentTask,
} from "./rows.ts";

export const SUBAGENT_CARDS_MAX = 12;
export const SUBAGENT_CONTROL_EVENT = "subagent:control-event";

const STATUS_MAX_BYTES = 256 * 1024;
const ROW_ID_RE = /^[A-Za-z0-9_.:-]+$/;
const SAFE_SEGMENT_RE = /^[A-Za-z0-9._-]+$/;
const INVISIBLE_RE = /[\u0000-\u001f\u007f-\u009f\u200b-\u200f\u202a-\u202e\u2060-\u206f\ufeff]/g;
const LIVE_STATES = new Set(["running", "queued", "pending", "paused"]);
const EXTERNAL_RUNNERS = new Set(["external-cli", "external-job"]);

export type AttentionKind = "supervisor" | "attention";
export type ControlActionId = "interrupt" | "stop";
export interface StatusTokens { window?: number; windowPeak?: number; total?: number }
export interface StatusStepInfo {
	index?: number; childId?: string; workflowKey?: string; runId?: string; agent?: string;
	sessionName?: string; model?: string; thinking?: string; contextLimit?: number;
	tokens?: StatusTokens; outputFile?: string; transcriptPath?: string; sessionFile?: string;
	runnerType?: string; activityState?: string; currentTool?: string;
}
export interface StatusInfo {
	mode?: string; outputFile?: string; transcriptPath?: string; sessionFile?: string;
	totalTokens?: StatusTokens; steps?: StatusStepInfo[];
}
export interface SubagentCardTarget {
	rowId: string; runId: string; stepIndex?: number; childId?: string; isMultiStep: boolean;
	live: boolean; controlAction?: ControlActionId; outputFile?: string; transcriptPath?: string; sessionFile?: string;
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
		transcriptPath: optStr(raw.transcriptPath),
		sessionFile: optStr(raw.sessionFile),
		totalTokens: parseTokens(raw.totalTokens),
	};
	if (Array.isArray(raw.steps)) {
		const steps: StatusStepInfo[] = [];
		for (let i = 0; i < raw.steps.length && i < 64; i++) {
			const sr = raw.steps[i];
			if (!isObj(sr)) continue;
			steps.push({
				index: posInt(sr.index) ?? i,
				childId: optStr(sr.childId),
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
				runnerType: isObj(sr.runner) ? optStr(sr.runner.type) : undefined,
				activityState: optStr(sr.activityState),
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

const safeSegment = (id: string) => id.length > 0 && id.length <= 128 && id !== "." && id !== ".." && SAFE_SEGMENT_RE.test(id);

/** Bounded, mtime+size-cached reader for `<asyncRoot>/<runId>/status.json` (listed runs only, <=256 KiB, no symlinks). */
export class SubagentStatusCache {
	private readonly root: string;
	private readonly onRead?: () => void;
	private readonly entries = new Map<string, { mtimeMs: number; size: number; data?: StatusInfo }>();

	constructor(asyncRoot?: string, onRead?: () => void) {
		this.root = path.resolve(asyncRoot ?? defaultAsyncRunsRoot());
		this.onRead = onRead;
	}

	sync(runIds: Iterable<string>): Map<string, StatusInfo> {
		const live = new Set<string>();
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
				if (prev.data) out.set(rawId, prev.data);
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
			if (parsed) out.set(rawId, parsed);
		}
		for (const id of this.entries.keys()) if (!live.has(id)) this.entries.delete(id);
		return out;
	}

	clear(): void { this.entries.clear(); }
}

/** Deterministic, valid panel row id derived only from runId (and optional step index). */
export function subagentRowId(runId: string, stepIndex?: number): string {
	const suffix = stepIndex !== undefined ? `:${stepIndex}` : "";
	const direct = `${runId}${suffix}`;
	if (direct.length > 0 && Buffer.byteLength(direct, "utf8") <= PANEL_ROW_ID_MAX && ROW_ID_RE.test(direct)) return direct;
	return `sub-${createHash("sha256").update(runId).digest("hex").slice(0, 16)}${suffix}`;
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

/** Recovers runId -> task summaries (up to 2 lines) from a pi session branch across reload/resume. */
export function subagentTasksFromBranch(entries: Iterable<unknown>): Map<string, string[]> {
	const calls = new Map<string, unknown>();
	const out = new Map<string, string[]>();
	for (const raw of entries) {
		const e = raw as { type?: string; message?: { role?: string; content?: unknown; toolCallId?: unknown; toolName?: unknown; isError?: unknown; details?: unknown } } | undefined;
		if (e?.type !== "message" || !e.message) continue;
		const m = e.message;
		if (m.role === "assistant" && Array.isArray(m.content)) {
			for (const b of m.content) if (isObj(b) && b.type === "toolCall" && b.name === "subagent" && typeof b.id === "string") calls.set(b.id, b.arguments);
		} else if (m.role === "toolResult" && m.toolName === "subagent" && !m.isError && typeof m.toolCallId === "string") {
			const args = calls.get(m.toolCallId);
			const parsed = args ? subagentTask(args, m.details, 2) : undefined;
			if (parsed) out.set(parsed[0], parsed[1]);
		}
	}
	return out;
}

const formatTokens = (n: number) => (n >= 1_000_000 ? `${(n / 1_000_000).toFixed(1).replace(/\.0$/, "")}M` : n >= 1000 ? `${Math.round(n / 1000)}k` : String(n));
const shortModel = (model: string) => { const s = model.lastIndexOf("/"); return s >= 0 && s < model.length - 1 ? model.slice(s + 1) : model; };

function countNested(node: Run): number {
	if (!Array.isArray(node.children) || !node.children.length) return 0;
	return node.children.reduce((n, ch) => (!ch || ch.kind === "host-step" ? n : n + 1 + countNested(ch)), 0);
}

function matchStepInfo(status: StatusInfo | undefined, stepNode: Run | undefined, stepIndex: number): StatusStepInfo | undefined {
	const steps = status?.steps;
	if (!steps?.length) return undefined;
	if (stepNode?.id) {
		const byKey = steps.find((s) => s.workflowKey === stepNode.id || s.runId === stepNode.id || s.childId === stepNode.id);
		if (byKey) return byKey;
	}
	return steps.find((s) => s.index === stepIndex) ?? steps[stepIndex];
}

function classifyCard(rawState: string, activityState: string | undefined, currentTool: string | undefined, attn: AttentionKind | undefined): { group: 0 | 1 | 2; badge: string; tone: Tone; icon: string; live: boolean } {
	const live = LIVE_STATES.has(rawState);
	if (live && (attn === "supervisor" || currentTool === "contact_supervisor")) return { group: 0, badge: "Waiting on supervisor", tone: "warning", icon: "!", live: true };
	if (live && (attn === "attention" || activityState === "needs_attention")) return { group: 0, badge: "Needs attention", tone: "warning", icon: "!", live: true };
	if (rawState === "running") return { group: 1, badge: "Running", tone: "accent", icon: "●", live: true };
	if (rawState === "queued" || rawState === "pending") return { group: 1, badge: "Queued", tone: "muted", icon: "…", live: true };
	if (rawState === "paused") return { group: 1, badge: "Paused", tone: "warning", icon: "‖", live: true };
	if (rawState === "complete" || rawState === "completed") return { group: 2, badge: "Done", tone: "success", icon: "✓", live: false };
	if (rawState === "stopped") return { group: 2, badge: "Stopped", tone: "muted", icon: "■", live: false };
	return { group: 2, badge: "Failed", tone: "error", icon: "✗", live: false };
}

export function controlActionFor(kind: string | undefined, rawState: string, runnerType: string | undefined, statusMode: string | undefined): ControlActionId | undefined {
	if (!LIVE_STATES.has(rawState) || kind === "host-step") return undefined;
	if (kind === "workflow" || statusMode === "workflow" || (runnerType && EXTERNAL_RUNNERS.has(runnerType)) || rawState !== "running") return "stop";
	return "interrupt";
}

interface CardItem { group: 0 | 1 | 2; sortTs: number; row: Line; target: SubagentCardTarget }

function buildCard(run: Run, stepNode: Run | undefined, stepIndex: number | undefined, isMultiStep: boolean, d: Data, now: number): CardItem {
	const runId = typeof run.id === "string" && run.id ? run.id : "subagent";
	const status = d.statuses?.get(runId);
	const effectiveIdx = stepIndex ?? 0;
	const stepInfo = matchStepInfo(status, stepNode, effectiveIdx);
	const rawState = String(stepNode?.state ?? run.state ?? "");
	const act = stepNode?.activity ?? run.activity;
	const currentTool = optStr(act?.currentTool) ?? stepInfo?.currentTool;
	const activityState = optStr(act?.state) ?? stepInfo?.activityState;
	const attn = (stepIndex !== undefined ? d.attention?.get(`${runId}:${stepIndex}`) : undefined) ?? d.attention?.get(runId);

	const cls = classifyCard(rawState, activityState, currentTool, attn);
	const agentName = one(stepNode?.agent ?? stepInfo?.agent ?? stepNode?.label ?? run.label) || "subagent";
	const rowId = subagentRowId(runId, isMultiStep ? effectiveIdx : undefined);
	const startedAt = posInt(stepNode?.startedAt) ?? posInt(run.startedAt);
	const rawEnded = !cls.live ? (posInt(stepNode?.endedAt) ?? posInt(run.endedAt)) : undefined;
	const endedAt = rawEnded !== undefined && (startedAt === undefined || rawEnded >= startedAt) ? rawEnded : undefined;

	const took = startedAt !== undefined ? ` ${duration(Math.max(0, (endedAt ?? now) - startedAt))}` : "";
	const extra = cls.live ? (currentTool ? ` · ${one(currentTool)}` : "") : cls.badge === "Done" ? "" : ` ${cls.badge.toLowerCase()}`;
	const taskList = d.tasks?.get(runId);
	const subtitle = cleanSubtitle(taskList?.[effectiveIdx] ?? (!isMultiStep ? taskList?.[0] : undefined)) ?? cleanSubtitle(stepInfo?.sessionName);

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
	if (cls.live && currentTool && currentTool !== "contact_supervisor") chips.push({ label: one(currentTool), tone: "accent" });
	const nested = countNested(stepNode ?? run);
	if (nested > 0) chips.push({ label: `+${nested} nested`, tone: "muted" });

	const controlAction = controlActionFor(stepNode?.kind === "host-step" ? "host-step" : run.kind, rawState, stepInfo?.runnerType, status?.mode);
	const actions: PanelRowAction[] | undefined = controlAction
		? [controlAction === "interrupt" ? { id: "interrupt", label: "Interrupt", tone: "warning", confirm: true } : { id: "stop", label: "Stop", tone: "error", confirm: true }]
		: undefined;

	const row: Line = {
		text: `${cls.icon} ${agentName}${took}${extra}`,
		tone: cls.tone,
		id: rowId,
		title: agentName,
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
		...(isMultiStep ? { stepIndex: effectiveIdx } : {}),
		childId: isMultiStep ? (stepInfo?.childId ?? stepNode?.id) : undefined,
		isMultiStep,
		live: cls.live,
		controlAction,
		outputFile: stepInfo?.outputFile ?? (!isMultiStep ? status?.outputFile : undefined),
		transcriptPath: stepInfo?.transcriptPath ?? (!isMultiStep ? status?.transcriptPath : undefined),
		sessionFile: stepInfo?.sessionFile ?? (!isMultiStep ? status?.sessionFile : undefined),
	};
	return { group: cls.group, sortTs: startedAt ?? posInt(stepNode?.updatedAt) ?? posInt(run.updatedAt) ?? endedAt ?? 0, row, target };
}

/** Builds structured subagent card rows (ordered, capped at 12 + "+N more") and their action lookup map. */
export function subagentCardRows(d: Data, now: number): { rows: Line[]; targets: Map<string, SubagentCardTarget> } {
	const runs = listedRuns(d, now);
	const targets = new Map<string, SubagentCardTarget>();
	if (!runs.length) return { rows: [], targets };

	const active = runningCount(d);
	const items: CardItem[] = [];
	for (const r of runs) {
		if (!r) continue;
		const stepKids = Array.isArray(r.children) ? r.children.filter((c) => c && c.kind === "step") : [];
		if (stepKids.length > 1) {
			stepKids.forEach((child, i) => {
				const idx = Number(/^step:(\d+)$/.exec(String(child.id))?.[1] ?? i);
				items.push(buildCard(r, child, Number.isFinite(idx) ? idx : i, true, d, now));
			});
		} else {
			items.push(buildCard(r, stepKids[0], stepKids.length === 1 ? 0 : undefined, false, d, now));
		}
	}

	items.sort((a, b) => a.group - b.group || b.sortTs - a.sortTs || a.target.rowId.localeCompare(b.target.rowId));
	const rows: Line[] = [{ text: active ? `Subagents · ${active} running` : "Subagents", head: true }];
	for (const it of items.slice(0, SUBAGENT_CARDS_MAX)) {
		rows.push(it.row);
		targets.set(it.target.rowId, it.target);
	}
	if (items.length > SUBAGENT_CARDS_MAX) rows.push({ text: `+${items.length - SUBAGENT_CARDS_MAX} more`, tone: "muted" });
	return { rows, targets };
}

/** Resolves the best existing file to open for a subagent card: outputFile -> transcriptPath -> sessionFile. */
export function resolveSubagentFile(target: SubagentCardTarget): { path?: string; error?: string } {
	const candidates = [target.outputFile, target.transcriptPath, target.sessionFile].filter((p): p is string => typeof p === "string" && p.length > 0);
	for (const p of candidates) try { if (fs.existsSync(p)) return { path: p }; } catch {}
	return { error: candidates.length ? "Subagent output file is no longer on disk" : "No output or transcript file available yet for this subagent" };
}
