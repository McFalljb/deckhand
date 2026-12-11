// What the memory extension does on Deckhand's notes root (`<PI_KIT_NOTES_DIR>`, set by the core)
// itself: memory_note appends to `memory/daily/YYYY-MM-DD.md`, memory_read reads a note, and without
// a core connection Atlas and jobs get a frozen snapshot of USER.md and MEMORY.md (read only).
// Everything else in memory goes through the core. Pure Node/TypeScript (test/memory.test.ts).

import fs from "node:fs";
import path from "node:path";
import { canonical, credentialPath, secretFolder, secretLookingName } from "./credential-paths.ts";
import { redact } from "./guardrails.ts";

/** The Loaded caps of USER.md and MEMORY.md, shown in the snapshot's header (docs/ATLAS.md §6). */
export const CAPS = { user: 1500, memory: 4000 } as const;
export const MAX_READ_LINES = 500;
export const DEFAULT_READ_LINES = 200;

export interface NoteOptions {
	notesRoot: string;
	text: string;
	source: string;
	writer: string;
	now?: Date;
	jobId?: string;
}

const SOURCE_RE = /^(?:user-said|agent-observed|job:[a-zA-Z0-9._-]+)$/;

// Invisible / bidi / tag Unicode characters and non-whitespace control characters.
const INVISIBLE_RE = /[\u200B-\u200F\u202A-\u202E\u2060-\u2069\u061C\uFEFF\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F-\u009F]|[\u{E0000}-\u{E007F}]/u;

export function utcDate(now = new Date()): string {
	return now.toISOString().slice(0, 10);
}

export function utcTime(now = new Date()): string {
	return `${now.toISOString().slice(11, 16)}Z`;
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

/** Scan a note before writing it. Returns a refusal reason, or undefined when clean. */
export function scanNoteText(text: string): string | undefined {
	if (typeof text !== "string" || !text.trim()) return "text must be non-empty";
	if (INVISIBLE_RE.test(text)) return "contains invisible, bidi, or control Unicode characters";
	if (redact(text, true) !== text || /\[REDACTED(?: [A-Z ]+)?\]/.test(text)) {
		return "contains secret-shaped text or a redaction marker (never store secrets in memory)";
	}
	return undefined;
}

/** Validate a source tag (`user-said`, `agent-observed`, or `job:<slug>`); a job's is forced. */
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

/** Append a single-line timestamped entry to `memory/daily/YYYY-MM-DD.md` using O_APPEND. */
export function appendDailyNote(opts: NoteOptions): { path: string; line: string } {
	const { root } = resolveUnderRoot(opts.notesRoot, "memory");
	const source = normalizeSource(opts.source, opts.jobId);
	const why = scanNoteText(opts.text);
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

function readOptionalFile(p: string): string {
	try {
		return fs.readFileSync(p, "utf8");
	} catch (e: any) {
		if (e?.code === "ENOENT") return "";
		throw e;
	}
}

/** The frozen startup snapshot of USER.md and MEMORY.md for Atlas and jobs without a core connection. */
export function buildMemorySnapshot(notesRoot: string): { text: string; userChars: number; memoryChars: number } | undefined {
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
		"Store durable facts/preferences via `memory_write` (needs a live Deckhand connection) and passing events via `memory_note`.",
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
