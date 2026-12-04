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
	subagentTask,
} from "./rows.ts";

export const SUBAGENT_CARDS_MAX = 12;
export const SUBAGENT_CONTROL_EVENT = "subagent:control-event";

const STATUS_MAX_BYTES = 256 * 1024;
const ROW_ID_RE = /^[A-Za-z0-9_.:-]+$/;
const SAFE_SEGMENT_RE = /^[A-Za-z0-9._-]+$/;
const INVISIBLE_RE = /[\u0000-\u001f\u007f-\u009f\u200b-\u200f\u202a-\u202e\u2060-\u206f\ufeff]/g;
const LIVE_STATES = new Set(["running", "queued", "pending", "paused"]);

export type AttentionKind = "supervisor" | "attention";
export type ControlActionId = "interrupt" | "stop";
export interface ControlSpec { id: ControlActionId; label: string; tone: Tone; wholeRun: boolean }
export interface StatusTokens { window?: number; windowPeak?: number; total?: number }
export interface StatusStepInfo {
	index?: number; childId?: string; workflowKey?: string; runId?: string; agent?: string;
	sessionName?: string; model?: string; thinking?: string; contextLimit?: number;
	tokens?: StatusTokens; outputFile?: string; transcriptPath?: string; sessionFile?: string;
	runnerType?: string; runnerStop?: boolean; currentTool?: string;
}
export interface StatusInfo {
	mode?: string; outputFile?: string; sessionFile?: string;
	totalTokens?: StatusTokens; steps?: StatusStepInfo[];
}
export interface SubagentCardTarget {
	rowId: string; runId: string; stepId?: string; childId?: string; isMultiStep: boolean;
	live: boolean; controlAction?: ControlActionId; outputFile?: string; transcriptPath?: string; sessionFile?: string;
}

const posInt = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) && v >= 0 ? Math.floor(v) : undefined);
const optStr = (v: unknown): string | undefined => (typeof v === "string" && v.trim() ? v.trim() : undefined);
const isObj = (v: unknown): v is Record<string, unknown> => Boolean(v) && typeof v === "object" && !Array.isArray(v);
const stepIndexFromId = (id: unknown): number | undefined => {
	const m = typeof id === "string" ? /^step:(\d+)$/.exec(id) : null;
	return m ? Number(m[1]) : undefined;
};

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

/** Bounded, mtime+size-cached reader for `<asyncRoot>/<runId>/status.json` (listed runs only, <=256 KiB, no symlinks). */
export class SubagentStatusCache {
	readonly root: string;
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

/** Deterministic, valid panel row id derived from runId + optional step's own id (never array position). */
export function subagentRowId(runId: string, stepId?: string): string {
	const m = stepId !== undefined ? /^step:(\d+)$/.exec(stepId) : null;
	const direct = stepId !== undefined ? `${runId}:${m ? m[1] : stepId}` : runId;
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

function countNested(node: Run | undefined): number {
	if (!node || !Array.isArray(node.children) || !node.children.length) return 0;
	return node.children.reduce((n, ch) => (!ch || ch.kind === "host-step" ? n : n + 1 + countNested(ch)), 0);
}

function runAttachedNested(run: Run): number {
	if (!Array.isArray(run.children) || !run.children.length) return 0;
	return run.children.reduce((n, ch) => (!ch || ch.kind === "step" || ch.kind === "host-step" ? n : n + 1 + countNested(ch)), 0);
}

function matchStepInfo(status: StatusInfo | undefined, stepNode: Run | undefined, stepIdx: number | undefined): StatusStepInfo | undefined {
	const steps = status?.steps;
	if (!steps?.length) return undefined;
	if (stepNode?.id) {
		const byKey = steps.find((s) => s.workflowKey === stepNode.id || s.runId === stepNode.id || s.childId === stepNode.id);
		if (byKey) return byKey;
		if (stepIdx === undefined) return undefined;
	}
	if (stepIdx !== undefined) return steps.find((s) => s.index === stepIdx) ?? steps[stepIdx];
	return undefined;
}

/** Drops any attention map entry whose node is no longer running with snapshot `activity.state === "needs_attention"`. */
export function pruneAttention(attention: Map<string, AttentionKind>, runs: readonly Run[]): void {
	if (!attention.size) return;
	const keep = new Set<string>();
	for (const r of runs) {
		if (!r?.id || r.state === "paused") continue;
		const stepKids = Array.isArray(r.children) ? r.children.filter((c) => c && c.kind === "step") : [];
		if (stepKids.length > 1) {
			for (const ch of stepKids) {
				const idx = stepIndexFromId(ch.id);
				const st = String(ch.state ?? r.state ?? "");
				if (st === "running" && optStr(ch.activity?.state) === "needs_attention") {
					if (typeof ch.id === "string" && ch.id) keep.add(`${r.id}:${ch.id}`);
					if (idx !== undefined) keep.add(`${r.id}:step:${idx}`);
					keep.add(r.id);
				}
			}
		} else {
			const ch = stepKids[0];
			const st = String(ch?.state ?? r.state ?? "");
			const act = optStr(ch?.activity?.state) ?? optStr(r.activity?.state);
			if (st === "running" && act === "needs_attention") {
				keep.add(r.id);
				keep.add(`${r.id}:step:0`);
				if (typeof ch?.id === "string" && ch.id) keep.add(`${r.id}:${ch.id}`);
			}
		}
	}
	for (const key of attention.keys()) if (!keep.has(key)) attention.delete(key);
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

export function controlActionFor(opts: {
	runKind?: string; runState: string; stepState: string; isMultiStep: boolean;
	runnerType?: string; runnerStop?: boolean; statusMode?: string;
}): ControlSpec | undefined {
	if (opts.runnerStop === false || opts.runnerType === "external-job") return undefined;
	if (opts.runState === "paused" || opts.stepState === "paused") return { id: "stop", label: "Stop run", tone: "error", wholeRun: true };
	if (!LIVE_STATES.has(opts.stepState)) return undefined;
	if (opts.isMultiStep) return { id: "stop", label: "Stop this step", tone: "error", wholeRun: false };
	if (opts.runKind === "workflow" || opts.statusMode === "workflow" || opts.runnerType === "external-cli" || opts.stepState !== "running") {
		return { id: "stop", label: "Stop run", tone: "error", wholeRun: true };
	}
	return { id: "interrupt", label: "Interrupt", tone: "warning", wholeRun: true };
}

interface CardItem { group: 0 | 1 | 2; sortTs: number; row: Line; target: SubagentCardTarget }
interface RunGroup { group: 0 | 1 | 2; sortTs: number; tieId: string; header?: Line; cards: CardItem[] }

function disambiguatedTitle(agentName: string, child: Run, stepIdx: number | undefined, pos: number, duplicate: boolean): string {
	if (!duplicate) return agentName;
	const lbl = one(child.label);
	if (lbl && lbl !== agentName) return `${agentName} · ${lbl}`;
	const cid = optStr(child.id);
	if (cid && !/^step:\d+$/.test(cid) && cid !== agentName) return `${agentName} · ${one(cid)}`;
	return `${agentName} #${(stepIdx ?? pos) + 1}`;
}

function buildCard(run: Run, stepNode: Run | undefined, stepId: string | undefined, stepIdx: number | undefined, title: string, isMultiStep: boolean, d: Data, now: number): CardItem {
	const runId = typeof run.id === "string" && run.id ? run.id : "subagent";
	const status = d.statuses?.get(runId);
	const stepInfo = matchStepInfo(status, stepNode, isMultiStep ? stepIdx : 0);
	const runState = String(run.state ?? "");
	const rawState = !isMultiStep && runState === "paused" ? "paused" : String(stepNode?.state ?? runState);
	const act = stepNode?.activity ?? (!isMultiStep ? run.activity : undefined);
	const currentTool = optStr(act?.currentTool) ?? stepInfo?.currentTool;
	// Snapshot's activity.state is the truth; never let a stale status.json keep attention stuck.
	const activityState = optStr(stepNode?.activity?.state) ?? (!isMultiStep ? optStr(run.activity?.state) : undefined);
	const attn =
		(stepNode?.id ? d.attention?.get(`${runId}:${stepNode.id}`) : undefined) ??
		(stepIdx !== undefined ? d.attention?.get(`${runId}:step:${stepIdx}`) : undefined) ??
		(!isMultiStep ? d.attention?.get(`${runId}:step:0`) ?? d.attention?.get(runId) : d.attention?.get(runId));

	const cls = classifyCard(rawState, activityState, attn);
	const rowId = subagentRowId(runId, isMultiStep ? stepId : undefined);
	const startedAt = posInt(stepNode?.startedAt) ?? posInt(run.startedAt);
	const rawEnded = !cls.live ? (posInt(stepNode?.endedAt) ?? posInt(run.endedAt)) : undefined;
	const endedAt = rawEnded !== undefined && (startedAt === undefined || rawEnded >= startedAt) ? rawEnded : undefined;

	const taskList = d.tasks?.get(runId);
	const rawTask = isMultiStep ? (stepIdx !== undefined ? taskList?.[stepIdx] : undefined) : taskList?.[0];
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
		...(isMultiStep && stepId ? { stepId } : {}),
		childId: isMultiStep && ctrl && !ctrl.wholeRun ? (stepInfo?.childId ?? stepNode?.id) : undefined,
		isMultiStep,
		live: cls.live || runState === "paused",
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

/** Builds structured subagent card rows (ordered, capped at 12 + "+N more" incl. snapshot omitted) and their action lookup map. */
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
			const agentCounts = new Map<string, number>();
			const baseNames = stepKids.map((ch) => {
				const idx = stepIndexFromId(ch.id);
				const info = matchStepInfo(status, ch, idx);
				const name = one(ch.agent ?? info?.agent ?? ch.label ?? r.label) || "subagent";
				agentCounts.set(name, (agentCounts.get(name) ?? 0) + 1);
				return name;
			});
			const cards = stepKids.map((ch, i) => {
				const idx = stepIndexFromId(ch.id);
				const sid = optStr(ch.id) ?? `step:${i}`;
				const title = disambiguatedTitle(baseNames[i], ch, idx, i, (agentCounts.get(baseNames[i]) ?? 0) > 1);
				return buildCard(r, ch, sid, idx, title, true, d, now);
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
			const info = matchStepInfo(status, ch, 0);
			const title = one(ch?.agent ?? info?.agent ?? ch?.label ?? r.label) || "subagent";
			const card = buildCard(r, ch, undefined, ch ? 0 : undefined, title, false, d, now);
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
	const snapOmitted = (posInt(d.omitted?.runs) ?? 0) + (posInt(d.omitted?.children) ?? 0);
	const hidden = Math.max(0, totalCards - emitted) + snapOmitted;
	if (hidden > 0) rows.push({ text: `+${hidden} more`, tone: "muted" });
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

function checkContainedFile(candidate: string, allowedRoot: string): { status: "ok"; path: string } | { status: "missing" } | { status: "outside" } {
	if (!path.isAbsolute(candidate)) return { status: "outside" };
	const resolvedRoot = path.resolve(allowedRoot);
	const realRoot = realDirOrParent(resolvedRoot);
	const resolved = path.resolve(candidate);
	// Lexical gate before any fs syscall on candidate: paths outside allowed roots never touch disk.
	if (!isWithin(resolved, resolvedRoot) && !(realRoot && isWithin(resolved, realRoot))) return { status: "outside" };
	let real: string;
	try { real = fs.realpathSync(resolved); } catch (e: any) {
		return e?.code === "ENOENT" || e?.code === "ENOTDIR" ? { status: "missing" } : { status: "outside" };
	}
	const rootForReal = realRoot ?? resolvedRoot;
	if (!isWithin(real, rootForReal) && !isWithin(real, resolvedRoot)) return { status: "outside" };
	return { status: "ok", path: real };
}

/**
 * Resolves the best allowed file to open for a subagent card: outputFile (inside that run's folder)
 * -> transcriptPath (inside pi's sessions dir) -> sessionFile (inside pi's sessions dir).
 * Refuses paths outside those roots without touching the filesystem on them.
 */
export function resolveSubagentFile(
	target: SubagentCardTarget,
	asyncRoot = defaultAsyncRunsRoot(),
	sessionsDir = defaultPiSessionsDir(),
): { path?: string; error?: string } {
	const runDir = safeSegment(target.runId) ? path.join(path.resolve(asyncRoot), target.runId) : undefined;
	const checks: [string | undefined, string | undefined][] = [
		[target.outputFile, runDir],
		[target.transcriptPath, sessionsDir],
		[target.sessionFile, sessionsDir],
	];
	let sawOutside = false;
	let sawMissing = false;
	for (const [candidate, root] of checks) {
		if (typeof candidate !== "string" || !candidate) continue;
		if (!root) { sawOutside = true; continue; }
		const r = checkContainedFile(candidate, root);
		if (r.status === "ok") return { path: r.path };
		if (r.status === "outside") sawOutside = true;
		else sawMissing = true;
	}
	if (sawOutside) return { error: "Subagent file path is outside the allowed directory" };
	if (sawMissing) return { error: "Subagent output file is no longer on disk" };
	return { error: "No output or transcript file available yet for this subagent" };
}
