// Structured subagent cards for Deckhand's right sidebar (docs/GUIDE.md, docs/PROTOCOL.md §5).
// Reads pi-subagents' asyncSnapshot runs plus an optional, bounded, mtime+size-cached view of
// each listed run's status.json under pi-subagents' temp root. Every third-party field is optional:
// a missing, renamed, or corrupt field omits its chip/field and never breaks the panel.

import { createHash, randomUUID } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { ANSI, block, duration, redact } from "./text.ts";
import {
	type Data,
	type Line,
	type PanelChip,
	type PanelRowAction,
	PANEL_ACTIONS_MAX,
	PANEL_OUTPUT_LINES,
	PANEL_OUTPUT_MAX,
	PANEL_ROW_ID_MAX,
	PANEL_TASK_LINES,
	PANEL_TASK_MAX,
	PANEL_SUBTITLE_MAX,
	PANEL_TEXT_MAX,
	type Run,
	type Tone,
	cutUtf8Bytes,
	listedRuns,
	one,
	runningCount,
} from "./rows.ts";

export const SUBAGENT_CARDS_MAX = 24;
export const SUBAGENT_CONTROL_EVENT = "subagent:control-event";
export const ATTENTION_GRACE_MS = 5_000; // grace window when a control event arrives before the snapshot shows needs_attention

const STATUS_MAX_BYTES = 256 * 1024;
const SESSION_TAIL_BYTES = 512 * 1024;
const OUTPUT_TAIL_READ = 4 * 1024; // bytes read from the end of a run's output file (twice PANEL_OUTPUT_MAX; rows.ts imports this module)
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
export interface StatusTokens { window?: number; windowPeak?: number; total?: number; input?: number; output?: number; cache?: number }
export interface SubagentLaunchMeta {
	agent: string;
	task: string;
	cwd?: string;
	model?: string;
	thinking?: string;
	output?: string | boolean;
	skills?: string[] | string | boolean;
}
export interface StatusStepInfo {
	workflowKey?: string; runId?: string; agent?: string; label?: string; sessionName?: string;
	model?: string; thinking?: string; output?: string | boolean; skills?: string[] | string | boolean;
	contextLimit?: number; tokens?: StatusTokens;
	costUsd?: number; worktreePath?: string; cwd?: string; branch?: string;
	outputFile?: string; transcriptPath?: string; sessionFile?: string;
	runnerType?: string; runnerStop?: boolean; runnerSteer?: boolean; runnerResume?: boolean;
	currentTool?: string;
	outputTail?: string; // its output file's last lines (SubagentStatusCache.sync)
}
export interface StatusInfo {
	mode?: string; outputFile?: string; sessionFile?: string; cwd?: string;
	thinking?: string; output?: string | boolean; skills?: string[] | string | boolean;
	contextLimit?: number; totalTokens?: StatusTokens; costUsd?: number; steps?: StatusStepInfo[];
	outputTail?: string; // its output file's last lines (SubagentStatusCache.sync)
}
export interface SubagentCardTarget {
	rowId: string; runId: string; childRunId?: string; isMultiStep: boolean; live: boolean;
	isGroupHeader?: boolean; groupId?: string; stepIndex?: number;
	title?: string; badge?: string; subtitle?: string; agent?: string;
	waitingOnSupervisor?: boolean; canSteer?: boolean; canResume?: boolean;
	worktreeCwd?: string; rerun?: SubagentLaunchMeta;
	controlAction?: ControlActionId; outputFile?: string; transcriptPath?: string; sessionFile?: string;
}

const posInt = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) && v >= 0 ? Math.floor(v) : undefined);
const posNum = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) && v >= 0 ? v : undefined);
const optStr = (v: unknown): string | undefined => (typeof v === "string" && v.trim() ? v.trim() : undefined);
const isObj = (v: unknown): v is Record<string, unknown> => Boolean(v) && typeof v === "object" && !Array.isArray(v);

function parseOutputParam(v: unknown): string | boolean | undefined {
	if (typeof v === "boolean") return v;
	return optStr(v);
}

function parseSkillsParam(v: unknown): string[] | string | boolean | undefined {
	if (typeof v === "boolean") return v;
	if (typeof v === "string") return optStr(v);
	if (Array.isArray(v)) {
		const list = v.map((x) => optStr(x)).filter((x): x is string => Boolean(x));
		return list.length ? list : undefined;
	}
	return undefined;
}

function parseCostUsd(raw: unknown): number | undefined {
	if (typeof raw === "number") return posNum(raw);
	if (!isObj(raw)) return undefined;
	return posNum(raw.costUsd) ?? posNum(raw.total) ?? posNum(raw.cost);
}

/** Formats a positive USD amount compactly for card headers (e.g. "$0.14", "$0.004", "<$0.01"). */
export function formatCostUsd(usd: number | undefined): string | undefined {
	if (usd === undefined || !Number.isFinite(usd) || usd <= 0) return undefined;
	if (usd < 0.001) return "<$0.01";
	if (usd < 0.01) return `$${usd.toFixed(3)}`;
	if (usd < 100) return `$${usd.toFixed(2)}`;
	return `$${usd.toFixed(1)}`;
}

function parseTokens(raw: unknown): StatusTokens | undefined {
	if (!isObj(raw)) return undefined;
	const w = posInt(raw.window), wp = posInt(raw.windowPeak), tot = posInt(raw.total);
	const inp = posInt(raw.input), outp = posInt(raw.output);
	const cr = posInt(raw.cacheRead), cw = posInt(raw.cacheWrite);
	const cache = cr === undefined && cw === undefined ? undefined : (cr ?? 0) + (cw ?? 0);
	if (w === undefined && wp === undefined && tot === undefined && inp === undefined && outp === undefined && cache === undefined) return undefined;
	return {
		...(w !== undefined ? { window: w } : {}),
		...(wp !== undefined ? { windowPeak: wp } : {}),
		...(tot !== undefined ? { total: tot } : {}),
		...(inp !== undefined ? { input: inp } : {}),
		...(outp !== undefined ? { output: outp } : {}),
		...(cache !== undefined ? { cache } : {}),
	};
}

function parseStatusJson(raw: unknown): StatusInfo | undefined {
	if (!isObj(raw)) return undefined;
	const info: StatusInfo = {
		mode: optStr(raw.mode),
		outputFile: optStr(raw.outputFile),
		sessionFile: optStr(raw.sessionFile),
		cwd: optStr(raw.cwd),
		thinking: optStr(raw.thinking),
		output: parseOutputParam(raw.output),
		skills: parseSkillsParam(raw.skills),
		contextLimit: posInt(raw.contextLimit),
		totalTokens: parseTokens(raw.totalTokens),
		costUsd: parseCostUsd(raw.totalCost) ?? parseCostUsd(raw.cost),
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
				label: optStr(sr.label),
				sessionName: optStr(sr.sessionName),
				model: (isObj(sr.resolvedModel) ? optStr(sr.resolvedModel.model) : undefined) ?? optStr(sr.model),
				thinking: optStr(sr.thinking),
				output: parseOutputParam(sr.output),
				skills: parseSkillsParam(sr.skills),
				contextLimit: posInt(sr.contextLimit),
				tokens: parseTokens(sr.tokens),
				costUsd: parseCostUsd(sr.totalCost) ?? parseCostUsd(sr.cost),
				worktreePath: optStr(sr.worktreePath),
				cwd: optStr(sr.cwd),
				branch: optStr(sr.branch),
				outputFile: optStr(sr.outputFile) ?? optStr(sr.structuredOutputPath),
				transcriptPath: optStr(sr.transcriptPath),
				sessionFile: optStr(sr.sessionFile),
				runnerType: runner ? optStr(runner.type) : undefined,
				runnerStop: caps && typeof caps.stop === "boolean" ? caps.stop : undefined,
				runnerSteer: caps && typeof caps.steer === "boolean" ? caps.steer : undefined,
				runnerResume: caps && typeof caps.resume === "boolean" ? caps.resume : undefined,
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
	costUsd?: number;
}

function parseLatestSessionUsage(text: string): SessionUsage | undefined {
	let latest: { totalTokens: number; isAgy: boolean } | undefined;
	let totalCost = 0;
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
		const c = parseCostUsd(msg.usage.cost);
		if (c !== undefined && c > 0) totalCost += c;
		if (!latest) {
			const rawTotal = msg.usage.totalTokens;
			if (typeof rawTotal === "number" && Number.isFinite(rawTotal) && Number.isInteger(rawTotal) && rawTotal > 0) {
				const isAgy = msg.api === "antigravity-acp" || AGY_PROVIDER_RE.test(String(msg.provider ?? ""));
				latest = { totalTokens: rawTotal, isAgy };
			}
		}
	}
	if (!latest) return undefined;
	return totalCost > 0 ? { ...latest, costUsd: totalCost } : latest;
}

/** Bounded, mtime+size-cached reader for `<asyncRoot>/<runId>/status.json` (listed runs and the runs of their steps, <=256 KiB, no symlinks). */
export class SubagentStatusCache {
	readonly root: string;
	readonly sessionsDir: string;
	readonly sessionsDirs: readonly string[];
	private readonly onRead?: () => void;
	private readonly entries = new Map<string, { mtimeMs: number; size: number; data?: StatusInfo }>();
	private readonly sessionEntries = new Map<string, { realPath: string; mtimeMs: number; size: number; usage?: SessionUsage }>();
	private readonly outputEntries = new Map<string, { mtimeMs: number; size: number; text?: string }>();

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
			return {
				...info,
				totalTokens: overrideWindowTokens(info.totalTokens, usage.totalTokens, info.contextLimit),
				...(info.costUsd === undefined && usage.costUsd !== undefined ? { costUsd: usage.costUsd } : {}),
			};
		}
		const isSingle = steps.length === 1;
		let changed = false;
		let singleOverride: number | undefined;
		let singleCostOverride: number | undefined;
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
			if (isSingle) {
				singleOverride = usage.totalTokens;
				if (step.costUsd === undefined && info.costUsd === undefined && usage.costUsd !== undefined) singleCostOverride = usage.costUsd;
			}
			return {
				...step,
				tokens: overrideWindowTokens(step.tokens, usage.totalTokens, step.contextLimit),
				...(step.costUsd === undefined && usage.costUsd !== undefined ? { costUsd: usage.costUsd } : {}),
			};
		});
		if (!changed) return info;
		return {
			...info,
			steps: nextSteps,
			...(singleOverride !== undefined && info.totalTokens
				? { totalTokens: overrideWindowTokens(info.totalTokens, singleOverride, steps[0]?.contextLimit ?? info.contextLimit) }
				: {}),
			...(singleCostOverride !== undefined && info.costUsd === undefined ? { costUsd: singleCostOverride } : {}),
		};
	}

	/**
	 * The last lines of a run's output file (inside its own run folder, no symlinks), for its card's
	 * dialog: at most OUTPUT_TAIL_READ bytes read from its end, only when its size or date changed.
	 */
	private readOutputTail(runId: string, file: string | undefined, liveOutputs: Set<string>): string | undefined {
		if (!file) return undefined;
		const checked = checkContainedFile(file, path.join(this.root, runId), true);
		if (checked.status !== "ok") return undefined;
		liveOutputs.add(checked.path);
		let st: fs.Stats;
		try { st = fs.lstatSync(checked.path); } catch { this.outputEntries.delete(checked.path); return undefined; }
		if (!st.isFile() || st.size <= 0) { this.outputEntries.delete(checked.path); return undefined; }
		const prev = this.outputEntries.get(checked.path);
		if (prev && prev.mtimeMs === st.mtimeMs && prev.size === st.size) return prev.text;
		let text: string | undefined;
		let fd: number | undefined;
		try {
			fd = fs.openSync(checked.path, fs.constants.O_RDONLY | (fs.constants.O_NOFOLLOW ?? 0));
			const fst = fs.fstatSync(fd);
			if (fst.isFile() && fst.size > 0) {
				const len = Math.min(fst.size, OUTPUT_TAIL_READ);
				const buf = Buffer.allocUnsafe(len);
				const n = fs.readSync(fd, buf, 0, len, fst.size - len);
				let raw = buf.subarray(0, n).toString("utf8");
				if (len < fst.size) raw = raw.slice(raw.indexOf("\n") + 1); // its first line may be cut
				text = block(raw, PANEL_OUTPUT_LINES, PANEL_OUTPUT_MAX, true);
			}
		} catch {
			text = undefined;
		} finally {
			if (fd !== undefined) try { fs.closeSync(fd); } catch {}
		}
		this.outputEntries.set(checked.path, { mtimeMs: st.mtimeMs, size: st.size, text });
		return text;
	}

	private withOutputTails(runId: string, info: StatusInfo, liveOutputs: Set<string>): StatusInfo {
		const tail = this.readOutputTail(runId, info.outputFile, liveOutputs);
		const steps = info.steps?.map((st) => {
			const t = st.outputFile && st.outputFile !== info.outputFile ? this.readOutputTail(runId, st.outputFile, liveOutputs) : st.outputFile ? tail : undefined;
			return t ? { ...st, outputTail: t } : st;
		});
		return { ...info, ...(steps ? { steps } : {}), ...(tail ? { outputTail: tail } : {}) };
	}

	/** What a run's status.json says; undefined without one that can be read. */
	private readStatus(runId: string, live: Set<string>): StatusInfo | undefined {
		if (!safeSegment(runId)) return undefined;
		live.add(runId);
		const dir = path.join(this.root, runId);
		if (path.dirname(dir) !== this.root || path.basename(dir) !== runId) return undefined;
		const fp = path.join(dir, "status.json");
		let st: fs.Stats;
		try {
			// a link in the place of the run's folder could lead anywhere
			if (!fs.lstatSync(dir).isDirectory()) { this.entries.delete(runId); return undefined; }
			st = fs.lstatSync(fp);
		} catch { this.entries.delete(runId); return undefined; }
		if (!st.isFile() || st.size <= 0 || st.size > STATUS_MAX_BYTES) { this.entries.delete(runId); return undefined; }
		const prev = this.entries.get(runId);
		if (prev && prev.mtimeMs === st.mtimeMs && prev.size === st.size) return prev.data;
		let parsed: StatusInfo | undefined;
		let fd: number | undefined;
		try {
			this.onRead?.();
			fd = fs.openSync(fp, fs.constants.O_RDONLY | (fs.constants.O_NOFOLLOW ?? 0));
			const fst = fs.fstatSync(fd);
			if (fst.isFile() && fst.size > 0 && fst.size <= STATUS_MAX_BYTES) {
				const buf = Buffer.allocUnsafe(fst.size);
				const n = fs.readSync(fd, buf, 0, fst.size, 0);
				parsed = parseStatusJson(JSON.parse(buf.subarray(0, n).toString("utf8")));
			}
		} catch { parsed = undefined; } finally {
			if (fd !== undefined) try { fs.closeSync(fd); } catch {}
		}
		this.entries.set(runId, { mtimeMs: st.mtimeMs, size: st.size, data: parsed });
		return parsed;
	}

	/**
	 * A workflow's steps are runs of their own: its status.json names them, and theirs alone say the model
	 * and the context. A step whose run has several agents has no one context, and stays as it is.
	 */
	private withChildRuns(runId: string, info: StatusInfo, live: Set<string>, liveSessions: Set<string>): StatusInfo {
		const steps = info.steps?.map((step) => {
			const run = step.runId && step.runId !== runId ? this.readStatus(step.runId, live) : undefined;
			if (!run || (run.steps?.length ?? 0) > 1) return step;
			const child = this.withSessionOccupancy(run, liveSessions); // only its own file may name its session
			const own = child.steps?.[0];
			return {
				...step,
				model: step.model ?? own?.model,
				thinking: step.thinking ?? own?.thinking ?? child.thinking,
				skills: step.skills ?? own?.skills ?? child.skills,
				contextLimit: own?.contextLimit ?? child.contextLimit ?? step.contextLimit,
				tokens: own?.tokens ?? child.totalTokens ?? step.tokens,
				costUsd: step.costUsd ?? own?.costUsd ?? child.costUsd,
			};
		});
		return steps ? { ...info, steps } : info;
	}

	sync(runIds: Iterable<string>): Map<string, StatusInfo> {
		const live = new Set<string>();
		const liveSessions = new Set<string>();
		const liveOutputs = new Set<string>();
		const out = new Map<string, StatusInfo>();
		for (const rawId of runIds) {
			const info = typeof rawId === "string" ? this.readStatus(rawId, live) : undefined;
			if (info) out.set(rawId, this.withOutputTails(rawId, this.withSessionOccupancy(this.withChildRuns(rawId, info, live, liveSessions), liveSessions), liveOutputs));
		}
		for (const id of this.entries.keys()) if (!live.has(id)) this.entries.delete(id);
		for (const sf of this.sessionEntries.keys()) if (!liveSessions.has(sf)) this.sessionEntries.delete(sf);
		for (const f of this.outputEntries.keys()) if (!liveOutputs.has(f)) this.outputEntries.delete(f);
		return out;
	}

	clear(): void {
		this.entries.clear();
		this.sessionEntries.clear();
		this.outputEntries.clear();
	}
}

/** Deterministic, valid panel row id derived from runId + optional step key (never array position). */
export function subagentRowId(runId: string, stepId?: string): string {
	const direct = stepId !== undefined ? `${runId}:${stepId}` : runId;
	if (direct.length > 0 && Buffer.byteLength(direct, "utf8") <= PANEL_ROW_ID_MAX && ROW_ID_RE.test(direct)) return direct;
	const seed = stepId !== undefined ? `${runId}\0${stepId}` : runId;
	return `sub-${createHash("sha256").update(seed).digest("hex").slice(0, 16)}`;
}

/** Deterministic, collision-proof row id for a multi-step run group header (`group:<runId>`). */
export function subagentGroupRowId(runId: string): string {
	const direct = `group:${runId}`;
	if (direct.length > 0 && Buffer.byteLength(direct, "utf8") <= PANEL_ROW_ID_MAX && ROW_ID_RE.test(direct)) return direct;
	return `grp-${createHash("sha256").update(`group\0${runId}`).digest("hex").slice(0, 16)}`;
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
/** A task as given, kept for its card's dialog (its first two lines are its subtitle): at most twice what a row carries. */
const keepTask = (t: unknown): string => (typeof t === "string" ? t.slice(0, PANEL_TASK_MAX * 2).trim() : "");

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
			const txt = keepTask(item?.task);
			if (txt) map.set(`task-${idx + 1}`, txt);
		});
	} else if (Array.isArray(i.chain)) {
		i.chain.forEach((step, idx) => {
			if (step && typeof step === "object" && "parallel" in step && Array.isArray(step.parallel)) {
				step.parallel.forEach((p, pIdx) => {
					const txt = keepTask(p?.task);
					if (txt) map.set(`step-${idx + 1}-${pIdx + 1}`, txt);
				});
			} else if (step && typeof step === "object" && !("parallel" in step)) {
				const txt = keepTask(step.task);
				if (txt) map.set(`step-${idx + 1}`, txt);
			}
		});
	} else {
		const txt = keepTask(i.task);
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

/** Extracts `[runId, SubagentLaunchMeta]` for a single-agent `subagent` tool call so finished cards can Re-run. */
export function subagentLaunchMeta(input: unknown, details: unknown): [string, SubagentLaunchMeta] | undefined {
	const i = input as { action?: unknown; agent?: unknown; task?: unknown; tasks?: unknown; chain?: unknown; cwd?: unknown; model?: unknown; thinking?: unknown; output?: unknown; skills?: unknown } | undefined;
	const d = details as { asyncId?: unknown; runId?: unknown } | undefined;
	const id = d?.asyncId ?? d?.runId;
	if (!i || i.action !== undefined || Array.isArray(i.tasks) || Array.isArray(i.chain) || typeof id !== "string" || !id) return undefined;
	const agent = optStr(i.agent);
	const task = optStr(i.task);
	if (!agent || !task) return undefined;
	const cwd = optStr(i.cwd);
	const model = optStr(i.model);
	const thinking = optStr(i.thinking);
	const output = parseOutputParam(i.output);
	const skills = parseSkillsParam(i.skills);
	return [
		id,
		{
			agent,
			task,
			...(cwd ? { cwd } : {}),
			...(model ? { model } : {}),
			...(thinking ? { thinking } : {}),
			...(output !== undefined ? { output } : {}),
			...(skills !== undefined ? { skills } : {}),
		},
	];
}

/** Recovers single-run launch metadata (`runId -> SubagentLaunchMeta`) from a session branch across reload/resume. */
export function subagentLaunchMetaFromBranch(entries: Iterable<unknown>): Map<string, SubagentLaunchMeta> {
	const calls = new Map<string, unknown>();
	const out = new Map<string, SubagentLaunchMeta>();
	for (const raw of entries) {
		const e = raw as { type?: string; message?: { role?: string; content?: unknown; toolCallId?: unknown; toolName?: unknown; isError?: unknown; details?: unknown } } | undefined;
		if (e?.type !== "message" || !e.message) continue;
		const m = e.message;
		if (m.role === "assistant" && Array.isArray(m.content)) {
			for (const b of m.content) if (isObj(b) && b.type === "toolCall" && b.name === "subagent" && typeof b.id === "string") calls.set(b.id, b.arguments);
		} else if (m.role === "toolResult" && m.toolName === "subagent" && !m.isError && typeof m.toolCallId === "string") {
			const args = calls.get(m.toolCallId);
			const parsed = args ? subagentLaunchMeta(args, m.details) : undefined;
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

interface CardItem { group: 0 | 1 | 2; sortTs: number; row: Line; target: SubagentCardTarget; nestedCards?: CardItem[] }
interface RunGroup {
	group: 0 | 1 | 2;
	sortTs: number;
	tieId: string;
	header?: { row: Line; target: SubagentCardTarget };
	collapsed?: boolean;
	cards: CardItem[];
}

function disambiguatedTitle(agentName: string, child: Run, duplicate: boolean): string {
	if (!duplicate) return agentName;
	const lbl = one(child.label);
	if (lbl && lbl !== agentName) return `${agentName} · ${lbl}`;
	const cid = optStr(child.id);
	if (cid && cid !== agentName) return `${agentName} · ${one(cid)}`;
	return agentName;
}

function detectWorktreeCwd(stepInfo: StatusStepInfo | undefined, status: StatusInfo | undefined, isMultiStep: boolean, parentCwd?: string): string | undefined {
	const wt = stepInfo?.worktreePath;
	if (wt && path.isAbsolute(wt)) return wt;
	const cand = stepInfo?.cwd ?? (!isMultiStep ? status?.cwd : undefined);
	if (!cand || !path.isAbsolute(cand)) return undefined;
	if (!parentCwd || !path.isAbsolute(parentCwd)) return undefined;
	return path.resolve(cand) !== path.resolve(parentCwd) ? cand : undefined;
}

function collectNestedNodes(node: Run | undefined, skipStepKind = false): Run[] {
	if (!node || !Array.isArray(node.children) || !node.children.length) return [];
	const out: Run[] = [];
	for (const ch of node.children) {
		if (!ch || ch.kind === "host-step") continue;
		if (skipStepKind && ch.kind === "step") continue;
		out.push(ch);
		out.push(...collectNestedNodes(ch, false));
	}
	return out;
}

function buildNestedCard(parentRunId: string, parentGroupId: string, child: Run, idx: number, indentLevel: number, now: number): CardItem {
	const childRunId = optStr(child.id) ?? `nested-${idx}`;
	const rowId = subagentRowId(parentRunId, `nested:${childRunId}:${idx}`);
	const rawState = String(child.state ?? "");
	const act = child.activity;
	const currentTool = optStr(act?.currentTool);
	const cls = classifyCard(rawState, optStr(act?.state), undefined);
	const title = one(child.agent ?? child.label) || "subagent";
	const startedAt = posInt(child.startedAt);
	const rawEnded = !cls.live ? posInt(child.endedAt) : undefined;
	const endedAt = rawEnded !== undefined && (startedAt === undefined || rawEnded >= startedAt) ? rawEnded : undefined;
	const took = startedAt !== undefined ? ` ${duration(Math.max(0, (endedAt ?? now) - startedAt))}` : "";
	const extra = cls.live ? (currentTool ? ` · ${one(currentTool)}` : "") : cls.badge === "Done" ? "" : ` ${cls.badge.toLowerCase()}`;
	const pad = "  ".repeat(Math.min(indentLevel, 2));
	const text = cutUtf8Bytes(`${pad}${cls.icon} ${title}${took}${extra}`, PANEL_TEXT_MAX);
	const chips: PanelChip[] = [];
	const modelRaw = optStr(child.model);
	if (modelRaw) chips.push({ label: shortModel(one(modelRaw)), tone: "muted" });
	const thinkingRaw = optStr(child.thinking);
	if (thinkingRaw) chips.push({ label: one(thinkingRaw), tone: "dim" });
	if (cls.live && currentTool) chips.push({ label: one(currentTool), tone: "accent" });
	const row: Line = {
		text,
		tone: cls.tone,
		id: rowId,
		copy_id: childRunId,
		title,
		badge: cls.badge,
		...(chips.length ? { chips } : {}),
		...(startedAt !== undefined ? { started_ms: startedAt } : {}),
		...(endedAt !== undefined ? { ended_ms: endedAt } : {}),
		clickable: true,
		indent: Math.min(indentLevel, 2),
		group_id: parentGroupId,
	};
	const target: SubagentCardTarget = {
		rowId,
		runId: childRunId,
		isMultiStep: false,
		live: cls.live,
		groupId: parentGroupId,
		title,
		badge: cls.badge,
		agent: optStr(child.agent),
	};
	return { group: cls.group, sortTs: startedAt ?? posInt(child.updatedAt) ?? endedAt ?? 0, row, target };
}

function buildCard(
	run: Run,
	stepNode: Run | undefined,
	stepInfo: StatusStepInfo | undefined,
	uniqueStepId: string | undefined,
	stepIndex: number | undefined,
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
	const subtitle = cleanSubtitle(takeTwoLines(rawTask)) ?? cleanSubtitle(stepInfo?.sessionName);
	// the whole task for its dialog: the parent's call, else the launch's (single runs)
	const task = block(rawTask ?? (!isMultiStep ? d.launchMeta?.get(runId)?.task : undefined), PANEL_TASK_LINES, PANEL_TASK_MAX);

	const took = startedAt !== undefined ? ` ${duration(Math.max(0, (endedAt ?? now) - startedAt))}` : "";
	const extra = cls.live ? (currentTool ? ` · ${one(currentTool)}` : "") : cls.badge === "Done" ? "" : ` ${cls.badge.toLowerCase()}`;
	const indentStr = isMultiStep ? "  " : "";
	const plainBase = `${indentStr}${cls.icon} ${title}${took}${extra}`;
	const text = cutUtf8Bytes(subtitle ? `${plainBase} — ${subtitle}` : plainBase, PANEL_TEXT_MAX);

	const chips: PanelChip[] = [];
	const modelRaw = optStr(stepNode?.model) ?? optStr(run.model) ?? stepInfo?.model;
	if (modelRaw) chips.push({ label: shortModel(one(modelRaw)), tone: "muted" });
	const thinkingRaw = optStr(stepNode?.thinking) ?? optStr(run.thinking) ?? stepInfo?.thinking;
	if (thinkingRaw) chips.push({ label: one(thinkingRaw), tone: "dim" });
	const tok = stepInfo?.tokens ?? (!isMultiStep ? status?.totalTokens : undefined);
	const used = tok?.window ?? tok?.windowPeak ?? tok?.total;
	const limit = stepInfo?.contextLimit ?? (!isMultiStep ? status?.contextLimit : undefined);
	let progress: number | undefined;
	let progressTone: Tone | undefined;
	if (used !== undefined && used > 0) {
		if (limit && limit > 0) {
			const ratio = Math.min(1, Math.max(0.01, used / limit));
			progress = Math.round(ratio * 1000) / 1000;
			progressTone = ratio >= 0.85 ? "error" : ratio >= 0.75 ? "warning" : "dim";
			chips.push({ label: `${formatTokens(used)}/${formatTokens(limit)}`, tone: ratio >= 0.85 ? "error" : ratio >= 0.75 ? "warning" : "dim" });
		} else {
			chips.push({ label: `${formatTokens(used)} tok`, tone: "dim" });
		}
	}
	if (cls.live && currentTool && !(cls.badge === "Waiting on supervisor" && currentTool === "contact_supervisor")) {
		chips.push({ label: one(currentTool), tone: "accent" });
	}
	const nestedNodes = isMultiStep
		? collectNestedNodes(stepNode, false)
		: [...collectNestedNodes(stepNode, false), ...collectNestedNodes(run, true)];
	const nestedCount = nestedNodes.length;
	const singleGroupId = !isMultiStep && nestedCount > 0 ? runId : undefined;
	const singleCollapsed = singleGroupId ? d.collapsedGroups?.has(singleGroupId) === true : false;
	if (nestedCount > 0) chips.push({ label: `+${nestedCount} nested`, tone: "muted" });

	// the dialog's details: skills, token split, the output's last lines
	const skillsRaw = stepInfo?.skills ?? (!isMultiStep ? (d.launchMeta?.get(runId)?.skills ?? status?.skills) : undefined);
	const skills = (Array.isArray(skillsRaw) ? skillsRaw : typeof skillsRaw === "string" ? skillsRaw.split(/[,\s]+/) : []).map((k) => one(k)).filter(Boolean);
	const outputTail = stepInfo?.outputTail ?? (!isMultiStep ? status?.outputTail : undefined);
	const costUsd = stepInfo?.costUsd ?? (!isMultiStep ? status?.costUsd : undefined);
	const costText = formatCostUsd(costUsd);
	const worktreeCwd = detectWorktreeCwd(stepInfo, status, isMultiStep, d.parentCwd);
	const isExternal = stepInfo?.runnerType === "external-cli" || stepInfo?.runnerType === "external-job";
	const waitingOnSupervisor = cls.badge === "Waiting on supervisor";
	const hasTargetRunId = !isMultiStep || Boolean(stepInfo?.runId);
	const canSteer = !isExternal && hasTargetRunId && stepInfo?.runnerSteer !== false && rawState === "running";
	const canResume = !isExternal && hasTargetRunId && stepInfo?.runnerResume !== false && (!cls.live || rawState === "paused");
	const launchMeta = !isMultiStep ? d.launchMeta?.get(runId) : undefined;
	const rerunThinking = launchMeta?.thinking ?? optStr(stepNode?.thinking) ?? optStr(run.thinking) ?? stepInfo?.thinking ?? status?.thinking;
	const rerunOutput = launchMeta?.output !== undefined ? launchMeta.output : (stepInfo?.output !== undefined ? stepInfo.output : status?.output);
	const rerunSkills = launchMeta?.skills !== undefined ? launchMeta.skills : (stepInfo?.skills !== undefined ? stepInfo.skills : status?.skills);
	const rerunMeta: SubagentLaunchMeta | undefined = !cls.live && !isMultiStep && launchMeta?.agent && launchMeta?.task
		? {
			...launchMeta,
			...(rerunThinking !== undefined ? { thinking: rerunThinking } : {}),
			...(rerunOutput !== undefined ? { output: rerunOutput } : {}),
			...(rerunSkills !== undefined ? { skills: rerunSkills } : {}),
		}
		: undefined;

	const ctrl = controlActionFor({
		runKind: run.kind, runState, stepState: rawState, isMultiStep,
		runnerType: stepInfo?.runnerType, runnerStop: stepInfo?.runnerStop, statusMode: status?.mode,
	});

	const actionList: PanelRowAction[] = [];
	if (waitingOnSupervisor) {
		actionList.push({ id: "reply", label: "Reply to supervisor…", tone: "warning", prompt: "Reply to supervisor…" });
	} else if (canSteer) {
		actionList.push({ id: "steer", label: "Steer…", tone: "accent", prompt: "Steer subagent…" });
	}
	if (canResume) {
		actionList.push({ id: "resume", label: "Resume…", tone: "accent", prompt: "Follow-up prompt…" });
	}
	if (rerunMeta) {
		actionList.push({ id: "rerun", label: "Re-run", tone: "muted", confirm: true });
	}
	if (worktreeCwd) {
		actionList.push({ id: "open-diff", label: "Open Diff", tone: "accent" });
	}
	if (singleGroupId) {
		actionList.push({ id: "toggle-group", label: singleCollapsed ? "Expand nested" : "Collapse nested", tone: "muted" });
	}
	if (ctrl) {
		actionList.push({ id: ctrl.id, label: ctrl.label, tone: ctrl.tone, confirm: true });
	}
	const actions = actionList.length ? actionList.slice(0, PANEL_ACTIONS_MAX) : undefined;

	const groupId = isMultiStep ? runId : singleGroupId;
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
		...(progress !== undefined ? { progress, ...(progressTone ? { progress_tone: progressTone } : {}) } : {}),
		...(costText ? { cost_text: costText } : {}),
		...(isMultiStep ? { indent: 1 } : {}),
		...(singleCollapsed ? { collapsed: true } : {}),
		...(groupId ? { group_id: groupId } : {}),
		...(worktreeCwd ? { worktree_cwd: worktreeCwd } : {}),
		...(task ? { task } : {}),
		...(outputTail ? { output: outputTail } : {}),
		...(skills.length ? { skills } : {}),
		...(tok?.input ? { tokens_in: tok.input } : {}),
		...(tok?.output ? { tokens_out: tok.output } : {}),
		...(tok?.cache ? { tokens_cache: tok.cache } : {}),
		...(used !== undefined && used > 0 ? { context_tokens: used } : {}),
		...(limit && limit > 0 ? { context_limit: limit } : {}),
		...(thinkingRaw ? { thinking: one(thinkingRaw) } : {}),
	};
	const target: SubagentCardTarget = {
		rowId,
		runId,
		...(stepInfo?.runId ? { childRunId: stepInfo.runId } : {}),
		isMultiStep,
		live: LIVE_STATES.has(runState),
		...(groupId ? { groupId } : {}),
		...(stepIndex !== undefined ? { stepIndex } : {}),
		title,
		badge: cls.badge,
		subtitle,
		agent: optStr(stepNode?.agent) ?? stepInfo?.agent ?? optStr(run.agent),
		waitingOnSupervisor,
		canSteer,
		canResume,
		...(worktreeCwd ? { worktreeCwd } : {}),
		...(rerunMeta ? { rerun: rerunMeta } : {}),
		controlAction: ctrl?.id,
		outputFile: stepInfo?.outputFile ?? (!isMultiStep ? status?.outputFile : undefined),
		transcriptPath: stepInfo?.transcriptPath,
		sessionFile: stepInfo?.sessionFile ?? (!isMultiStep ? status?.sessionFile : undefined),
	};
	const nestedCards = nestedCount > 0 && !singleCollapsed
		? nestedNodes.map((nc, ni) => buildNestedCard(runId, groupId ?? runId, nc, ni, isMultiStep ? 2 : 1, now))
		: undefined;
	return { group: cls.group, sortTs: startedAt ?? posInt(stepNode?.updatedAt) ?? posInt(run.updatedAt) ?? endedAt ?? 0, row, target, ...(nestedCards ? { nestedCards } : {}) };
}

function multiStepHeader(r: Run, status: StatusInfo | undefined, count: number, liveCount: number, collapsed: boolean, now: number): { row: Line; target: SubagentCardTarget } {
	const runId = typeof r.id === "string" && r.id ? r.id : "subagent";
	const runState = String(r.state ?? "");
	const cls = classifyCard(runState, optStr(r.activity?.state), undefined);
	const startedAt = posInt(r.startedAt);
	const endedAt = !cls.live ? posInt(r.endedAt) : undefined;
	const took = startedAt !== undefined ? ` ${duration(Math.max(0, (endedAt ?? now) - startedAt))}` : "";
	const extra = cls.live || cls.badge === "Done" ? "" : ` ${cls.badge.toLowerCase()}`;
	const title = `${one(r.kind) || "run"} · ${count} agents`;
	const text = cutUtf8Bytes(`${cls.icon} ${title}${took}${extra}`, PANEL_TEXT_MAX);
	const rowId = subagentGroupRowId(runId);
	const costText = formatCostUsd(status?.costUsd);
	const chips: PanelChip[] = [];
	if (liveCount > 0) chips.push({ label: `${liveCount} active`, tone: "accent" });
	else chips.push({ label: `${count} steps`, tone: "muted" });
	const ctrl = controlActionFor({
		runKind: r.kind, runState, stepState: runState, isMultiStep: true, statusMode: status?.mode,
	});
	const actions: PanelRowAction[] = [{ id: "toggle-group", label: collapsed ? "Expand" : "Collapse", tone: "muted" }];
	if (ctrl) actions.push({ id: ctrl.id, label: ctrl.label, tone: ctrl.tone, confirm: true });
	const row: Line = {
		text,
		tone: cls.tone,
		id: rowId,
		copy_id: runId,
		title,
		badge: cls.badge,
		...(chips.length ? { chips } : {}),
		...(startedAt !== undefined ? { started_ms: startedAt } : {}),
		...(endedAt !== undefined ? { ended_ms: endedAt } : {}),
		clickable: true,
		actions,
		...(costText ? { cost_text: costText } : {}),
		...(collapsed ? { collapsed: true } : {}),
		group_id: runId,
	};
	const target: SubagentCardTarget = {
		rowId,
		runId,
		isMultiStep: true,
		live: LIVE_STATES.has(runState),
		isGroupHeader: true,
		groupId: runId,
		title,
		badge: cls.badge,
		controlAction: ctrl?.id,
	};
	return { row, target };
}

/** Builds structured subagent card rows (ordered, collapsible multi-step/nested trees, capped at SUBAGENT_CARDS_MAX + "+N more") and their action lookup map. */
export function subagentCardRows(d: Data, now: number): { rows: Line[]; targets: Map<string, SubagentCardTarget> } {
	const runs = listedRuns(d, now);
	const targets = new Map<string, SubagentCardTarget>();
	if (!runs.length) return { rows: [], targets };

	const active = runningCount(d);
	const groups: RunGroup[] = [];
	let totalCards = 0;

	const reservedHeaderIds = new Set<string>();
	for (const r of runs) {
		if (!r) continue;
		const rid = typeof r.id === "string" && r.id ? r.id : "subagent";
		const sk = Array.isArray(r.children) ? r.children.filter((c) => c && c.kind === "step") : [];
		if (sk.length > 1) reservedHeaderIds.add(subagentGroupRowId(rid));
	}

	for (const r of runs) {
		if (!r) continue;
		const runId = typeof r.id === "string" && r.id ? r.id : "subagent";
		const status = d.statuses?.get(runId);
		const stepKids = Array.isArray(r.children) ? r.children.filter((c) => c && c.kind === "step") : [];
		if (stepKids.length > 1) {
			const collapsed = d.collapsedGroups?.has(runId) === true;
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
				let uniqueStepId = (keyCounts.get(baseKey) ?? 0) > 1 ? `${baseKey}:${info?.runId ?? occ}` : baseKey;
				if (reservedHeaderIds.has(subagentRowId(runId, uniqueStepId))) {
					uniqueStepId = `step:${uniqueStepId}`;
				}
				const title = disambiguatedTitle(baseNames[i], ch, (agentCounts.get(baseNames[i]) ?? 0) > 1);
				return buildCard(r, ch, info, uniqueStepId, i, title, true, d, now);
			});
			cards.sort((a, b) => a.group - b.group || b.sortTs - a.sortTs || a.target.rowId.localeCompare(b.target.rowId));
			const liveCount = cards.filter((c) => c.target.live && c.row.badge !== "Done" && c.row.badge !== "Failed" && c.row.badge !== "Stopped" && c.row.badge !== "Partial" && c.row.badge !== "Rejected").length;
			const flatCards: CardItem[] = [];
			if (!collapsed) {
				for (const c of cards) {
					flatCards.push(c);
					if (c.nestedCards?.length) flatCards.push(...c.nestedCards);
				}
			}
			totalCards += collapsed ? 1 : flatCards.length;
			groups.push({
				group: cards[0].group,
				sortTs: Math.max(...cards.map((c) => c.sortTs)),
				tieId: runId,
				header: multiStepHeader(r, status, stepKids.length, liveCount, collapsed, now),
				collapsed,
				cards: flatCards,
			});
		} else {
			const ch = stepKids[0];
			const info = matchStepInfo(status, ch, true);
			const agent = one(ch?.agent ?? info?.agent ?? ch?.label ?? r.label) || "subagent";
			const label = one(info?.label);
			const title = label && label !== agent ? `${agent} · ${label}` : agent;
			const card = buildCard(r, ch, info, undefined, 0, title, false, d, now);
			const flatCards = [card, ...(card.nestedCards ?? [])];
			totalCards += flatCards.length;
			groups.push({ group: card.group, sortTs: card.sortTs, tieId: card.target.rowId, cards: flatCards });
		}
	}

	groups.sort((a, b) => a.group - b.group || b.sortTs - a.sortTs || a.tieId.localeCompare(b.tieId));
	const rows: Line[] = [{ text: active ? `Subagents · ${active} running` : "Subagents", head: true }];
	let emitted = 0;
	for (const g of groups) {
		const room = SUBAGENT_CARDS_MAX - emitted;
		if (room <= 0) break;
		if (g.collapsed && g.header) {
			rows.push(g.header.row);
			targets.set(g.header.target.rowId, g.header.target);
			emitted += 1;
			continue;
		}
		const take = g.cards.slice(0, room);
		if (!take.length) continue;
		if (g.header) {
			rows.push(g.header.row);
			targets.set(g.header.target.rowId, g.header.target);
		}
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
): { path?: string; error?: string; outside?: boolean } {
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
	if (sawOutside) return { error: "Subagent file path is outside the allowed directory", outside: true };
	if (sawMissing) return { error: "Subagent output file is no longer on disk" };
	return { error: "No output or transcript file available yet for this subagent" };
}

/** Private per-user directory for ephemeral live-peek markdown snapshots of running subagents. */
export function defaultLivePeekDir(): string {
	const scope = typeof process.getuid === "function" ? `uid-${process.getuid()}` : "shared";
	return path.join(os.tmpdir(), `deckhand-subagent-peek-${scope}`);
}

/** Deletes stale (>24h old by default) peek files in `peekDir` without following symlinks. */
export function sweepStaleLivePeeks(peekDir = defaultLivePeekDir(), now = Date.now(), maxAgeMs = 24 * 60 * 60 * 1000): void {
	const dir = path.resolve(peekDir);
	let entries: fs.Dirent[];
	try {
		const dst = fs.lstatSync(dir);
		if (!dst.isDirectory() || dst.isSymbolicLink()) return;
		entries = fs.readdirSync(dir, { withFileTypes: true });
	} catch {
		return;
	}
	for (const e of entries) {
		if (!e.isFile() || e.isSymbolicLink()) continue;
		const isPeek = (e.name.startsWith("peek-") && e.name.endsWith(".md")) || (e.name.startsWith(".peek-") && e.name.endsWith(".tmp"));
		if (!isPeek) continue;
		const full = path.join(dir, e.name);
		try {
			const st = fs.lstatSync(full);
			if (!st.isFile() || st.isSymbolicLink()) continue;
			if (now - st.mtimeMs > maxAgeMs) fs.rmSync(full, { force: true });
		} catch {}
	}
}

/** Writes an ephemeral live-peek markdown snapshot atomically (0o600 in a 0o700 dir). */
export function writeLivePeekSnapshot(opts: {
	peekDir?: string;
	rowId: string;
	runId: string;
	title?: string;
	badge?: string;
	subtitle?: string;
	transcriptText?: string;
	now?: number;
}): string {
	const dir = path.resolve(opts.peekDir ?? defaultLivePeekDir());
	fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
	const st = fs.lstatSync(dir);
	if (!st.isDirectory() || st.isSymbolicLink()) throw new Error("Live peek directory is not a real directory");
	const safeName = `peek-${createHash("sha256").update(opts.rowId).digest("hex").slice(0, 16)}.md`;
	const dest = path.join(dir, safeName);
	const tmp = path.join(dir, `.${safeName}.${randomUUID().slice(0, 8)}.tmp`);
	const header = `# ${one(opts.title) || "Subagent"}${opts.badge ? ` (${one(opts.badge)})` : ""}`;
	const meta = [
		`- **Run:** \`${one(opts.runId)}\``,
		`- **Updated:** ${new Date(opts.now ?? Date.now()).toISOString()}`,
		...(opts.subtitle ? [`- **Task:** ${opts.subtitle}`] : []),
	].join("\n");
	const body = opts.transcriptText?.trim()
		? opts.transcriptText.trim()
		: "_Waiting for subagent transcript output…_";
	const md = `${header}\n\n${meta}\n\n---\n\n${body}\n`;
	fs.writeFileSync(tmp, md, { encoding: "utf8", mode: 0o600 });
	fs.renameSync(tmp, dest);
	return dest;
}

/**
 * Answers a pending native pi-subagents supervisor request on disk (`<tempRoot>/supervisor-channels/<channel>/replies/<requestId>.json`).
 * Returns `{ found: false }` when no pending request file exists for this run so callers can fall back cleanly.
 */
export function replyToSupervisorChannel(opts: {
	asyncRoot?: string;
	runId: string;
	childRunId?: string;
	agent?: string;
	childIndex?: number;
	message: string;
}): { ok: boolean; found: boolean; requestId?: string; error?: string } {
	const msg = opts.message.trim();
	if (!msg) return { ok: false, found: false, error: "Reply message cannot be empty" };
	const tempRoot = path.dirname(path.resolve(opts.asyncRoot ?? defaultAsyncRunsRoot()));
	const channelRoot = path.join(tempRoot, "supervisor-channels");
	let dirs: fs.Dirent[];
	try {
		const rst = fs.lstatSync(channelRoot);
		if (!rst.isDirectory() || rst.isSymbolicLink()) return { ok: false, found: false };
		dirs = fs.readdirSync(channelRoot, { withFileTypes: true });
	} catch {
		return { ok: false, found: false };
	}
	const matches: { channelDir: string; reqFile: string; id: string; createdAt: number; childIndex: number }[] = [];
	for (const d of dirs) {
		if (!d.isDirectory() || d.isSymbolicLink()) continue;
		const channelDir = path.join(channelRoot, d.name);
		const reqDir = path.join(channelDir, "requests");
		let files: fs.Dirent[];
		try {
			const st = fs.lstatSync(reqDir);
			if (!st.isDirectory() || st.isSymbolicLink()) continue;
			files = fs.readdirSync(reqDir, { withFileTypes: true });
		} catch {
			continue;
		}
		for (const f of files) {
			if (!f.isFile() || f.isSymbolicLink() || !f.name.endsWith(".json")) continue;
			const reqFile = path.join(reqDir, f.name);
			try {
				const fst = fs.lstatSync(reqFile);
				if (!fst.isFile() || fst.isSymbolicLink() || fst.size <= 0 || fst.size > 64 * 1024) continue;
				const parsed = JSON.parse(fs.readFileSync(reqFile, "utf8")) as Record<string, unknown>;
				if (parsed.type !== "subagent.supervisor.request" || parsed.expectsReply !== true) continue;
				const runMatch = parsed.runId === opts.runId || (opts.childRunId !== undefined && parsed.runId === opts.childRunId);
				if (!runMatch || typeof parsed.id !== "string" || !safeSegment(parsed.id)) continue;
				const ci = typeof parsed.childIndex === "number" ? parsed.childIndex : 0;
				if (opts.childIndex !== undefined && ci !== opts.childIndex) continue;
				if (opts.agent && typeof parsed.agent === "string" && parsed.agent !== opts.agent) continue;
				const createdAt = typeof parsed.createdAt === "number" && Number.isFinite(parsed.createdAt) ? parsed.createdAt : 0;
				matches.push({ channelDir, reqFile, id: parsed.id, createdAt, childIndex: ci });
			} catch {}
		}
	}
	if (!matches.length) return { ok: false, found: false };
	matches.sort((a, b) => b.createdAt - a.createdAt);
	const pick = matches[0]!;
	try {
		const repliesDir = path.join(pick.channelDir, "replies");
		fs.mkdirSync(repliesDir, { recursive: true, mode: 0o700 });
		const replyFile = path.join(repliesDir, `${pick.id}.json`);
		const tmp = path.join(repliesDir, `.${pick.id}.${randomUUID().slice(0, 8)}.tmp`);
		const payload = JSON.stringify({
			type: "subagent.supervisor.reply",
			requestId: pick.id,
			createdAt: Date.now(),
			message: msg,
		}, null, "\t");
		fs.writeFileSync(tmp, payload, { encoding: "utf8", mode: 0o600 });
		fs.renameSync(tmp, replyFile);
		try { fs.rmSync(pick.reqFile, { force: true }); } catch {}
		return { ok: true, found: true, requestId: pick.id };
	} catch (e) {
		return { ok: false, found: true, error: e instanceof Error ? e.message : "Failed to write supervisor reply" };
	}
}
