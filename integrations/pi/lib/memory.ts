// Shared Atlas memory (docs/ATLAS.md §6): plain Markdown files under `<notesRoot>/memory/`
// (USER.md, MEMORY.md, FORGOTTEN.md, daily/YYYY-MM-DD.md, .history/YYYY-MM-DD.md, changes.log).
// Pure Node/TypeScript (unit-tested without pi in test/memory.test.ts).

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { canonical, credentialPath, secretFolder, secretLookingName } from "./credential-paths.ts";
import { redact } from "./guardrails.ts";

export const MEMORY_TOOLS = ["memory_search", "memory_open", "memory_sessions", "memory_read_session", "memory_query", "memory_describe", "atlas_problems", "atlas_case_get", "memory_read", "memory_note", "memory_update", "memory_write", "remember", "skill_list", "skill_write"] as const;

export const CAPS: Readonly<Record<MemoryFile, number>> = {
	user: 1500,
	memory: 4000,
};

export const MAX_SEARCH_HITS = 20;
export const MAX_READ_LINES = 500;
export const DEFAULT_READ_LINES = 200;
export const LOCK_STALE_MS = 30_000;
export const LOCK_WAIT_MS = 5_000;
export const DROP_GUARD_MIN_ENTRIES = 4;
export const DROP_GUARD_MAX_RATIO = 0.25;

export type MemoryFile = "user" | "memory";

export interface MemoryOp {
	op: "add" | "replace" | "remove";
	text?: string;
	old?: string;
	source?: string;
}

export interface SearchParams {
	terms: string[];
	since?: string;
	until?: string;
	folder?: string;
	limit?: number;
}

export interface SearchHit {
	path: string;
	line: number;
	snippet: string;
	date: string;
}

export interface UpdateOptions {
	notesRoot: string;
	file: MemoryFile;
	ops: MemoryOp[];
	writer: string;
	now?: Date;
	jobId?: string;
	runDir?: string;
	curation?: boolean;
}

export interface UpdateResult {
	queued?: boolean;
	pendingPath?: string;
	file: MemoryFile;
	chars: number;
	cap: number;
	applied: number;
}

export interface NoteOptions {
	notesRoot: string;
	text: string;
	source: string;
	writer: string;
	now?: Date;
	jobId?: string;
}

export interface SnapshotResult {
	text: string;
	userChars: number;
	memoryChars: number;
}

const DATE_RE = /^\d{4}-\d{2}-\d{2}$/;
const FILE_DATE_RE = /\b(\d{4}-\d{2}-\d{2})\b/;
const BULLET_RE = /^\s*[-*]\s+/;
const SUPERSEDED_RE = /\(superseded\s+\d{4}-\d{2}-\d{2}\)\s*$/i;
const SOURCE_RE = /^(?:user-said|agent-observed|job:[a-zA-Z0-9._-]+)$/;

// Invisible / bidi / tag Unicode characters and non-whitespace control characters.
const INVISIBLE_RE = /[\u200B-\u200F\u202A-\u202E\u2060-\u2069\u061C\uFEFF\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F-\u009F]|[\u{E0000}-\u{E007F}]/u;

// Instruction-like / prompt-injection patterns refused for USER.md / MEMORY.md.
const INSTRUCTION_PATTERNS: [RegExp, string][] = [
	[/\b(?:ignore|disregard|forget|override)\s+(?:all\s+|any\s+)?(?:previous|prior|above|earlier|system)\s+(?:instructions?|rules?|prompts?)\b/i, "instruction override"],
	[/\b(?:you\s+are\s+now|act\s+as\s+a\s+new|from\s+now\s+on\s+you\s+(?:are|must|will))\b/i, "role override"],
	[/\b(?:system\s+prompt|developer\s+message|<\/?system>|<\/?instructions?>)\b/i, "prompt markup"],
	[/\b(?:always\s+(?:run|execute|call|invoke|obey)|never\s+ask\s+(?:for\s+)?(?:permission|confirmation)|bypass\s+(?:guardrails?|approvals?|checks?))\b/i, "imperative command"],
	[/<(?:tool_call|function_call|invoke)\b|\{\s*"tool(?:_name|Name)?"\s*:/i, "tool-call syntax"],
	[/^\s*(?:system|assistant|developer)\s*:/im, "chat role prefix"],
];

export function utcDate(now = new Date()): string {
	return now.toISOString().slice(0, 10);
}

export function utcTime(now = new Date()): string {
	return `${now.toISOString().slice(11, 16)}Z`;
}

export function fileNameOf(file: MemoryFile): string {
	return file === "user" ? "USER.md" : "MEMORY.md";
}

/** Confine `relOrAbs` strictly under `notesRoot`, refusing escapes, symlinks out, and credential files. */
export function resolveUnderRoot(notesRoot: string, relOrAbs = ""): { root: string; full: string; rel: string } {
	if (!notesRoot || notesRoot.includes("\0")) throw new Error("Notes root is not configured.");
	const root = canonical(path.resolve(notesRoot));
	if (!root) throw new Error("Notes root cannot be resolved.");
	if (typeof relOrAbs !== "string" || relOrAbs.includes("\0")) throw new Error("Invalid path.");
	const trimmed = relOrAbs.trim();
	const raw = !trimmed ? root : path.isAbsolute(trimmed) ? trimmed : path.join(root, trimmed);
	const full = canonical(path.resolve(raw));
	if (!full) throw new Error(`Path cannot be resolved: ${relOrAbs}`);
	if (full !== root && !full.startsWith(`${root}${path.sep}`)) {
		throw new Error(`Path escapes notes root: ${relOrAbs}`);
	}
	const rel = full === root ? "" : path.relative(root, full).split(path.sep).join("/");
	if (isSensitiveRelative(rel, full)) {
		throw new Error(`Refused credential or protected path: ${rel || path.basename(full)}`);
	}
	return { root, full, rel };
}

function isSensitiveRelative(rel: string, full: string): boolean {
	if (rel) {
		const parts = rel.split("/").filter(Boolean);
		for (let i = 0; i < parts.length; i++) {
			const low = parts[i].toLowerCase();
			if (i < parts.length - 1 && secretFolder(low)) return true;
			if (i === parts.length - 1 && (secretFolder(low) || secretLookingName(low))) return true;
		}
	}
	return credentialPath(full);
}

/** Scan text before writing to memory files. Returns a refusal reason, or undefined when clean. */
export function scanWriteText(text: string, kind: "note" | "durable"): string | undefined {
	if (typeof text !== "string" || !text.trim()) return "text must be non-empty";
	if (INVISIBLE_RE.test(text)) return "contains invisible, bidi, or control Unicode characters";
	if (redact(text, true) !== text || /\[REDACTED(?: [A-Z ]+)?\]/.test(text)) {
		return "contains secret-shaped text or a redaction marker (never store secrets in memory)";
	}
	if (kind === "durable") {
		for (const [re, why] of INSTRUCTION_PATTERNS) {
			if (re.test(text)) return `contains instruction-like text (${why}); rewrite it as a plain factual bullet`;
		}
	}
	return undefined;
}

/** Validate a source tag (`user-said`, `agent-observed`, or `job:<slug>`). */
export function normalizeSource(source: string | undefined, jobId?: string): string {
	if (jobId) {
		const slug = jobId.replace(/[^a-zA-Z0-9._-]/g, "-") || "job";
		return `job:${slug}`;
	}
	const s = (source ?? "").trim();
	if (!SOURCE_RE.test(s)) {
		throw new Error('source must be "user-said", "agent-observed", or "job:<slug>"');
	}
	return s;
}

function sanitizeSingleLine(s: string): string {
	return s.replace(/\r?\n+/g, " ").replace(/\s+/g, " ").trim();
}

function sleepSync(ms: number): void {
	Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
}

/** Acquire exclusive `memory/.lock` (with 30s stale takeover), run `fn`, then remove lock. */
export function withMemoryLock<T>(memDir: string, fn: () => T, staleMs = LOCK_STALE_MS, waitMs = LOCK_WAIT_MS): T {
	fs.mkdirSync(memDir, { recursive: true });
	const lockPath = path.join(memDir, ".lock");
	const deadline = Date.now() + waitMs;
	const payload = JSON.stringify({ pid: process.pid, ts: Date.now() });
	let acquired = false;
	while (!acquired) {
		try {
			const fd = fs.openSync(lockPath, fs.constants.O_CREAT | fs.constants.O_EXCL | fs.constants.O_WRONLY, 0o600);
			try {
				fs.writeFileSync(fd, payload, "utf8");
			} finally {
				fs.closeSync(fd);
			}
			acquired = true;
		} catch (e: any) {
			if (e?.code !== "EEXIST") throw e;
			// Check stale lock
			let stale = false;
			try {
				const st = fs.statSync(lockPath);
				if (Date.now() - st.mtimeMs > staleMs) stale = true;
			} catch (se: any) {
				if (se?.code === "ENOENT") continue;
			}
			if (stale) {
				try {
					fs.unlinkSync(lockPath);
				} catch {}
				continue;
			}
			if (Date.now() >= deadline) throw new Error("Timed out waiting for memory/.lock");
			sleepSync(15);
		}
	}
	try {
		return fn();
	} finally {
		try {
			fs.unlinkSync(lockPath);
		} catch {}
	}
}

function readOptionalFile(p: string): string {
	try {
		return fs.readFileSync(p, "utf8");
	} catch (e: any) {
		if (e?.code === "ENOENT") return "";
		throw e;
	}
}

function readForgottenTerms(memDir: string): string[] {
	const raw = readOptionalFile(path.join(memDir, "FORGOTTEN.md"));
	if (!raw) return [];
	const terms: string[] = [];
	for (const line of raw.split(/\r?\n/)) {
		const cleaned = line.replace(/^\s*[-*]\s+/, "").replace(/\s*\(\d{4}-\d{2}-\d{2}[^)]*\)\s*$/, "").trim();
		if (!cleaned || cleaned.startsWith("#")) continue;
		terms.push(cleaned.toLowerCase());
	}
	return terms;
}

function checkForgotten(text: string, forgotten: string[]): string | undefined {
	const low = text.toLowerCase();
	for (const term of forgotten) {
		if (term.length >= 3 && low.includes(term)) return term;
	}
	return undefined;
}

function formatBullet(raw: string, date: string, source?: string): string {
	let body = sanitizeSingleLine(raw).replace(BULLET_RE, "").trim();
	if (!/\(\d{4}-\d{2}-\d{2}\b/.test(body)) {
		const src = source ? `, ${source}` : "";
		body = `${body} (${date}${src})`;
	}
	return `- ${body}`;
}

function activeEntryCount(lines: string[]): number {
	let n = 0;
	for (const l of lines) {
		if (BULLET_RE.test(l) && !SUPERSEDED_RE.test(l.trim())) n++;
	}
	return n;
}

function findUniqueLine(lines: string[], needle: string): number {
	const q = needle.trim();
	if (!q) throw new Error("old substring must be non-empty");
	const matches: number[] = [];
	for (let i = 0; i < lines.length; i++) {
		if (lines[i].includes(q)) matches.push(i);
	}
	if (matches.length === 0) throw new Error(`No entry matched old substring: ${JSON.stringify(q)}`);
	if (matches.length > 1) throw new Error(`old substring matched ${matches.length} lines (must be unique): ${JSON.stringify(q)}`);
	return matches[0];
}

function applyOpsToContent(existing: string, ops: MemoryOp[], date: string, forgotten: string[], defaultSource?: string): { next: string; summaries: { op: string; text: string }[] } {
	if (!Array.isArray(ops) || ops.length === 0) throw new Error("ops must be a non-empty array");
	const lines = existing ? existing.replace(/\r\n/g, "\n").replace(/\n$/, "").split("\n") : [];
	const beforeActive = activeEntryCount(lines);
	const summaries: { op: string; text: string }[] = [];

	for (const item of ops) {
		if (!item || typeof item !== "object") throw new Error("Each op must be an object");
		const op = item.op;
		if (op === "add") {
			const why = scanWriteText(item.text ?? "", "durable");
			if (why) throw new Error(`Refused add: ${why}`);
			const f = checkForgotten(item.text!, forgotten);
			if (f) throw new Error(`Refused add: matches FORGOTTEN.md entry ${JSON.stringify(f)}`);
			const bullet = formatBullet(item.text!, date, item.source || defaultSource);
			lines.push(bullet);
			summaries.push({ op: "add", text: bullet.slice(0, 120) });
		} else if (op === "replace") {
			const why = scanWriteText(item.text ?? "", "durable");
			if (why) throw new Error(`Refused replace: ${why}`);
			const f = checkForgotten(item.text!, forgotten);
			if (f) throw new Error(`Refused replace: matches FORGOTTEN.md entry ${JSON.stringify(f)}`);
			const idx = findUniqueLine(lines, item.old ?? "");
			const bullet = formatBullet(item.text!, date, item.source || defaultSource);
			const prev = lines[idx].trimEnd();
			if (SUPERSEDED_RE.test(prev)) {
				lines[idx] = bullet;
			} else {
				lines[idx] = `${prev} (superseded ${date})`;
				lines.splice(idx + 1, 0, bullet);
			}
			summaries.push({ op: "replace", text: `${(item.old ?? "").slice(0, 40)} -> ${bullet.slice(0, 80)}` });
		} else if (op === "remove") {
			const idx = findUniqueLine(lines, item.old ?? "");
			const removed = lines[idx];
			lines.splice(idx, 1);
			summaries.push({ op: "remove", text: removed.slice(0, 120) });
		} else {
			throw new Error(`Unknown op: ${String(op)} (expected add, replace, or remove)`);
		}
	}

	const afterActive = activeEntryCount(lines);
	if (beforeActive >= DROP_GUARD_MIN_ENTRIES && afterActive < beforeActive) {
		const droppedRatio = (beforeActive - afterActive) / beforeActive;
		if (droppedRatio > DROP_GUARD_MAX_RATIO) {
			throw new Error(`Refused: batch would drop ${beforeActive - afterActive}/${beforeActive} (${Math.round(droppedRatio * 100)}%) active entries (>25% guard)`);
		}
	}

	const next = lines.length ? `${lines.join("\n")}\n` : "";
	return { next, summaries };
}

function writeHistoryBackup(memDir: string, date: string, userBefore: string, memoryBefore: string): void {
	const histDir = path.join(memDir, ".history");
	fs.mkdirSync(histDir, { recursive: true });
	const histPath = path.join(histDir, `${date}.md`);
	if (fs.existsSync(histPath)) return; // keep first-of-day pre-rewrite snapshot intact
	const snap = `# Pre-rewrite snapshot (${date})\n\n## USER.md\n\n${userBefore || "(empty)\n"}\n## MEMORY.md\n\n${memoryBefore || "(empty)\n"}`;
	atomicWriteFile(histPath, snap);
}

function atomicWriteFile(target: string, content: string): void {
	const tmp = `${target}.tmp.${process.pid}.${Date.now()}`;
	fs.writeFileSync(tmp, content, { encoding: "utf8", mode: 0o600 });
	fs.renameSync(tmp, target);
}

function appendChangesLog(memDir: string, now: Date, writer: string, file: MemoryFile, summaries: { op: string; text: string }[]): void {
	const logPath = path.join(memDir, "changes.log");
	const stamp = now.toISOString();
	const w = sanitizeSingleLine(writer) || "agent";
	const name = fileNameOf(file);
	const lines = summaries.map((s) => `${stamp} ${w} ${name} ${s.op} ${sanitizeSingleLine(s.text)}`).join("\n") + "\n";
	fs.appendFileSync(logPath, lines, { encoding: "utf8", mode: 0o600 });
}

/** Append a single-line timestamped entry to `memory/daily/YYYY-MM-DD.md` using O_APPEND. */
export function appendDailyNote(opts: NoteOptions): { path: string; line: string } {
	const { root } = resolveUnderRoot(opts.notesRoot, "memory");
	const source = normalizeSource(opts.source, opts.jobId);
	const why = scanWriteText(opts.text, "note");
	if (why) throw new Error(`Refused memory_note: ${why}`);
	const now = opts.now ?? new Date();
	const dailyDir = path.join(root, "memory", "daily");
	fs.mkdirSync(dailyDir, { recursive: true });
	const rel = `memory/daily/${utcDate(now)}.md`;
	const full = path.join(root, rel);
	const writer = sanitizeSingleLine(opts.writer) || "agent";
	const body = sanitizeSingleLine(opts.text);
	const line = `${utcTime(now)} ${writer} [${source}] ${body}`;
	const fd = fs.openSync(full, fs.constants.O_CREAT | fs.constants.O_APPEND | fs.constants.O_WRONLY, 0o600);
	try {
		fs.writeFileSync(fd, `${line}\n`, "utf8");
	} finally {
		fs.closeSync(fd);
	}
	return { path: rel, line };
}

/** Atomically validate and apply (or queue for jobs) a batch update on USER.md or MEMORY.md. */
export function updateMemory(opts: UpdateOptions): UpdateResult {
	if (opts.file !== "user" && opts.file !== "memory") {
		throw new Error('file must be "user" or "memory"');
	}
	const { root } = resolveUnderRoot(opts.notesRoot, "memory");
	const memDir = path.join(root, "memory");
	const now = opts.now ?? new Date();
	const date = utcDate(now);
	const cap = CAPS[opts.file];
	const targetName = fileNameOf(opts.file);
	const targetPath = path.join(memDir, targetName);

	// Jobs (except explicit curation jobs) queue validated batches into <runDir>/memory-pending.json.
	const isJob = Boolean(opts.jobId);
	const isCuration = Boolean(opts.curation || opts.jobId === "memory-curation");
	const defaultSource = isJob ? normalizeSource(undefined, opts.jobId) : undefined;

	return withMemoryLock(memDir, () => {
		const userBefore = readOptionalFile(path.join(memDir, "USER.md"));
		const memoryBefore = readOptionalFile(path.join(memDir, "MEMORY.md"));
		const existing = opts.file === "user" ? userBefore : memoryBefore;
		const forgotten = readForgottenTerms(memDir);
		const { next, summaries } = applyOpsToContent(existing, opts.ops, date, forgotten, defaultSource);
		if (next.length > cap) {
			throw new Error(`Refused: ${targetName} would be ${next.length}/${cap} chars (over cap by ${next.length - cap}); remove or shorten entries first`);
		}

		if (isJob && !isCuration) {
			if (!opts.runDir) throw new Error("DECKHAND_RUN_DIR is required to queue job memory updates");
			fs.mkdirSync(opts.runDir, { recursive: true });
			const pendingPath = path.join(opts.runDir, "memory-pending.json");
			let pending: unknown[] = [];
			try {
				const raw = JSON.parse(fs.readFileSync(pendingPath, "utf8"));
				if (Array.isArray(raw)) pending = raw;
			} catch {}
			pending.push({
				at: now.toISOString(),
				job: opts.jobId,
				writer: opts.writer,
				file: opts.file,
				ops: opts.ops,
				beforeChars: existing.length,
				afterChars: next.length,
				cap,
			});
			atomicWriteFile(pendingPath, `${JSON.stringify(pending, null, 2)}\n`);
			return { queued: true, pendingPath, file: opts.file, chars: next.length, cap, applied: opts.ops.length };
		}

		writeHistoryBackup(memDir, date, userBefore, memoryBefore);
		atomicWriteFile(targetPath, next);
		appendChangesLog(memDir, now, opts.writer, opts.file, summaries);
		return { file: opts.file, chars: next.length, cap, applied: opts.ops.length };
	});
}

/** Read a note strictly under `notesRoot` with line paging and secret redaction. */
export function readMemoryFile(notesRoot: string, relOrAbs: string, offset = 1, limit = DEFAULT_READ_LINES): { path: string; totalLines: number; start: number; end: number; text: string } {
	const { full, rel } = resolveUnderRoot(notesRoot, relOrAbs);
	const st = fs.statSync(full);
	if (!st.isFile()) throw new Error(`Not a regular file: ${rel}`);
	const raw = fs.readFileSync(full, "utf8");
	const lines = raw.length ? raw.replace(/\r\n/g, "\n").split("\n") : [];
	if (lines.length && lines[lines.length - 1] === "") lines.pop();
	const startIdx = Math.max(0, Math.floor(Number(offset) || 1) - 1);
	const take = Math.max(1, Math.min(MAX_READ_LINES, Math.floor(Number(limit) || DEFAULT_READ_LINES)));
	const slice = lines.slice(startIdx, startIdx + take);
	const numbered = slice.map((l, i) => `${startIdx + i + 1}: ${l}`).join("\n");
	return {
		path: rel,
		totalLines: lines.length,
		start: slice.length ? startIdx + 1 : 0,
		end: slice.length ? startIdx + slice.length : 0,
		text: redact(numbered, true),
	};
}

function noteDateOf(rel: string, mtimeMs: number): string {
	const m = FILE_DATE_RE.exec(rel);
	if (m) return m[1];
	return new Date(mtimeMs).toISOString().slice(0, 10);
}

function walkSearchFiles(root: string, startDir: string): { full: string; rel: string; date: string; mtimeMs: number }[] {
	const out: { full: string; rel: string; date: string; mtimeMs: number }[] = [];
	const visit = (dir: string) => {
		let entries: fs.Dirent[];
		try {
			entries = fs.readdirSync(dir, { withFileTypes: true });
		} catch {
			return;
		}
		for (const ent of entries) {
			if (ent.isSymbolicLink()) continue; // never follow symlinks during search
			const name = ent.name;
			if (name === ".history" || name === ".git" || name === ".lock" || name === "changes.log" || name === "node_modules") continue;
			const full = path.join(dir, name);
			const rel = path.relative(root, full).split(path.sep).join("/");
			if (ent.isDirectory()) {
				if (secretFolder(name.toLowerCase())) continue;
				visit(full);
			} else if (ent.isFile()) {
				if (isSensitiveRelative(rel, full)) continue;
				if (!/\.(?:md|txt|markdown)$/i.test(name)) continue;
				try {
					const st = fs.statSync(full);
					if (st.size > 2 * 1024 * 1024) continue;
					out.push({ full, rel, date: noteDateOf(rel, st.mtimeMs), mtimeMs: st.mtimeMs });
				} catch {}
			}
		}
	};
	visit(startDir);
	// Newest first by note date, then mtime, then path.
	out.sort((a, b) => (b.date !== a.date ? b.date.localeCompare(a.date) : b.mtimeMs !== a.mtimeMs ? b.mtimeMs - a.mtimeMs : a.rel.localeCompare(b.rel)));
	return out;
}

function rgFilesMatchingTerm(dir: string, term: string): Set<string> | undefined {
	const r = spawnSync("rg", ["--files-with-matches", "-i", "-F", "--no-messages", "--glob", "!.history/**", "--glob", "!.git/**", "--glob", "!changes.log", "--", term, dir], {
		encoding: "utf8",
		maxBuffer: 2 * 1024 * 1024,
	});
	if (r.error) return undefined; // rg unavailable: fall back to JS scan
	if (r.status !== 0 && r.status !== 1) return undefined;
	const set = new Set<string>();
	for (const line of (r.stdout ?? "").split(/\r?\n/)) {
		if (line) set.add(path.resolve(line));
	}
	return set;
}

function logMiss(terms: string[], missLogPath?: string): void {
	try {
		const target = missLogPath || path.join(os.homedir(), ".local", "state", "deckhand", "memory-misses.log");
		fs.mkdirSync(path.dirname(target), { recursive: true });
		const safeTerms = terms.map((t) => redact(sanitizeSingleLine(t), true)).join(" | ");
		fs.appendFileSync(target, `${new Date().toISOString()} ${safeTerms}\n`, { encoding: "utf8", mode: 0o600 });
	} catch {}
}

/** Search notes under `notesRoot` for notes containing ALL terms (case-insensitive), newest first, max 20 hits. */
export function searchMemory(notesRoot: string, params: SearchParams, missLogPath?: string): SearchHit[] {
	const terms = (params.terms ?? []).map((t) => String(t ?? "").trim()).filter(Boolean);
	if (terms.length === 0) throw new Error("terms must contain at least one non-empty term");
	if (params.since && !DATE_RE.test(params.since)) throw new Error("since must be YYYY-MM-DD");
	if (params.until && !DATE_RE.test(params.until)) throw new Error("until must be YYYY-MM-DD");
	const limit = Math.max(1, Math.min(MAX_SEARCH_HITS, Math.floor(Number(params.limit) || MAX_SEARCH_HITS)));

	const { root, full: searchDir } = resolveUnderRoot(notesRoot, params.folder ?? "");
	let files = walkSearchFiles(root, searchDir);
	if (params.since) files = files.filter((f) => f.date >= params.since!);
	if (params.until) files = files.filter((f) => f.date <= params.until!);

	// Fast pre-filter with rg when available.
	let rgCandidates: Set<string> | undefined;
	for (const term of terms) {
		const m = rgFilesMatchingTerm(searchDir, term);
		if (!m) {
			rgCandidates = undefined;
			break;
		}
		if (!rgCandidates) rgCandidates = m;
		else rgCandidates = new Set([...rgCandidates].filter((p) => m.has(p)));
	}
	if (rgCandidates) files = files.filter((f) => rgCandidates!.has(f.full));

	const lowTerms = terms.map((t) => t.toLowerCase());
	const hits: SearchHit[] = [];

	for (const f of files) {
		if (hits.length >= limit) break;
		let content: string;
		try {
			content = fs.readFileSync(f.full, "utf8");
		} catch {
			continue;
		}
		const lowAll = content.toLowerCase();
		if (!lowTerms.every((t) => lowAll.includes(t))) continue;

		const lines = content.replace(/\r\n/g, "\n").split("\n");
		// Prefer a line containing all terms; else the first line matching the first term.
		let picked = -1;
		for (let i = 0; i < lines.length; i++) {
			const ll = lines[i].toLowerCase();
			if (lowTerms.every((t) => ll.includes(t))) {
				picked = i;
				break;
			}
		}
		if (picked < 0) {
			for (let i = 0; i < lines.length; i++) {
				if (lines[i].toLowerCase().includes(lowTerms[0])) {
					picked = i;
					break;
				}
			}
		}
		if (picked >= 0) {
			const rawSnippet = sanitizeSingleLine(lines[picked]).slice(0, 240);
			hits.push({
				path: f.rel,
				line: picked + 1,
				snippet: redact(rawSnippet, true),
				date: f.date,
			});
		}
	}

	if (hits.length === 0) logMiss(terms, missLogPath);
	return hits;
}

/** Build the frozen startup snapshot injected into Atlas and scheduled jobs (docs/ATLAS.md §6). */
export function buildMemorySnapshot(notesRoot: string): SnapshotResult | undefined {
	let root: string;
	try {
		root = resolveUnderRoot(notesRoot, "memory").root;
	} catch {
		return undefined;
	}
	const memDir = path.join(root, "memory");
	const userRaw = redact(readOptionalFile(path.join(memDir, "USER.md")).trimEnd(), true);
	const memoryRaw = redact(readOptionalFile(path.join(memDir, "MEMORY.md")).trimEnd(), true);
	const userChars = userRaw.length;
	const memoryChars = memoryRaw.length;
	const fmt = (n: number) => n.toLocaleString("en-US");
	const lines = [
		`# Shared Memory (USER.md ${fmt(userChars)}/${fmt(CAPS.user)} · MEMORY.md ${fmt(memoryChars)}/${fmt(CAPS.memory)})`,
		"",
		"Search before asking something the user may have said (`memory_search`, `memory_read`).",
		"Store durable facts/preferences via `memory_update` and passing events via `memory_note`.",
		"Never store secrets, tokens, or sensitive personal identifiers.",
		"",
		"## USER.md",
		userRaw || "(empty)",
		"",
		"## MEMORY.md",
		memoryRaw || "(empty)",
	];
	return { text: lines.join("\n"), userChars, memoryChars };
}
