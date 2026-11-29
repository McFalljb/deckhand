/**
 * Deckhand's optional shared Atlas memory extension (Settings → pi extensions; on by default),
 * implementing docs/ATLAS.md §6 on top of `<PI_KIT_NOTES_DIR>/memory/`:
 *
 * - Tools (registered at session_start when PI_KIT_NOTES_DIR is set, never while loading):
 *   memory_search, memory_read, memory_note, memory_update.
 * - Prompt snapshot (before_agent_start): frozen at session start and injected ONLY for Atlas
 *   (DECKHAND_CONTROL_TOKEN) and scheduled jobs (DECKHAND_JOB). Project and chat sessions get
 *   the tools without prompt bloat.
 * - Steps back cleanly for another extension claiming `memory` or registering any memory_* tool.
 * - Skips pi-subagents children (PI_SUBAGENT_CHILD=1).
 */
import { randomUUID } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { Type } from "typebox";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { CAPS_CLAIM, CAPS_QUERY, loadedTools, MEMORY_CAP, parseClaim } from "../../lib/claims.ts";
import { appendDailyNote, buildMemorySnapshot, CAPS, fileNameOf, MAX_SEARCH_HITS, MEMORY_TOOLS, readMemoryFile, searchMemory, updateMemory } from "../../lib/memory.ts";
import { adoptEnv, COMMAND_EVENT, CONTROL_EVENT, CONTROL_READY, type CommandOutcome, deckhandEnv, envToken, inDesk } from "../../lib/protocol.ts";

const text = (s: string) => ({ content: [{ type: "text" as const, text: s }], details: undefined });
type R = Record<string, any>;
const CORE_MEMORY_TIMEOUT_MS = 10_000;

const FENCE_START = "<<<MEMORY_DATA_START>>>";
const FENCE_END = "<<<MEMORY_DATA_END>>>";

function sanitizeTitleForFence(title: unknown): string {
	if (typeof title !== "string") return "";
	return title
		.replace(/[\r\n\u0000-\u001f\u007f]+/g, " ")
		.replaceAll(FENCE_START, "[fence]")
		.replaceAll(FENCE_END, "[fence]")
		.trim();
}

function embedTitleInsideFence(title: unknown, fenced: unknown): string {
	const t = sanitizeTitleForFence(title);
	const body = typeof fenced === "string" ? fenced : "";
	if (!t) return body;
	if (body.startsWith(`${FENCE_START}\n`)) {
		return `${FENCE_START}\nTitle: ${t}\n${body.slice(FENCE_START.length + 1)}`;
	}
	return `${FENCE_START}\nTitle: ${t}\n${body}\n${FENCE_END}`;
}

function formatCoreSearch(data: R): string {
	const hits = Array.isArray(data?.hits) ? data.hits : [];
	const indexing = data?.indexing === true || data?.partial === true;
	if (!hits.length) {
		return indexing
			? "Memory index is still building in the background; try searching again shortly."
			: "No matching memory or transcript hits found.";
	}
	const lines: string[] = [];
	if (typeof data?.note === "string" && data.note) lines.push(data.note);
	for (const h of hits) {
		const range = h.line_or_turn_start === h.line_or_turn_end
			? `${h.line_or_turn_start}`
			: `${h.line_or_turn_start}-${h.line_or_turn_end}`;
		// Keep source-controlled title strictly inside the data fence, never in the top-level header.
		const meta = [h.kind, h.harness, h.date, h.project, h.account, `#${range}`].filter(Boolean).join(" | ");
		lines.push(`[${h.id}] (${meta})\n${embedTitleInsideFence(h.title, h.excerpt)}`);
	}
	if (indexing) lines.push("(index still updating)");
	return lines.join("\n\n");
}

function formatCoreOpen(data: R): string {
	const range = data.line_or_turn_start === data.line_or_turn_end
		? `${data.line_or_turn_start}`
		: `${data.line_or_turn_start}-${data.line_or_turn_end}`;
	const meta = [data.kind, data.harness, data.date, data.project, data.account, `#${range}`].filter(Boolean).join(" | ");
	const head = `[${data.id}] (${meta})`;
	const note = typeof data?.note === "string" && data.note ? `${data.note}\n` : "";
	return `${note}${head}\n${embedTitleInsideFence(data.title, data.content)}`;
}

function notesRootFromEnv(): string | undefined {
	const raw = process.env.PI_KIT_NOTES_DIR?.trim();
	if (!raw) return undefined;
	try {
		return fs.statSync(raw).isDirectory() ? raw : undefined;
	} catch {
		return undefined;
	}
}

export default function memory(pi: ExtensionAPI) {
	if (process.env.PI_SUBAGENT_CHILD === "1") return;
	adoptEnv();

	let yielded = "";
	let registered = false;
	let frozenSnapshot: string | undefined;
	let control = false;
	pi.events.on(CONTROL_READY, (up) => void (control = up === true));

	const hasCoreConnection = () => control || inDesk();

	function callCore(command: R, ms = CORE_MEMORY_TIMEOUT_MS, signal?: AbortSignal): Promise<R> {
		const ev = control ? CONTROL_EVENT : COMMAND_EVENT;
		const requestId = randomUUID();
		return new Promise((resolve, reject) => {
			let finished = false;
			const finish = (o: CommandOutcome) => {
				if (finished) return;
				finished = true;
				off();
				clearTimeout(timer);
				signal?.removeEventListener("abort", abort);
				if ("error" in o) reject(new Error(`Deckhand: ${o.error}`));
				else resolve(o.result ?? {});
			};
			const off = pi.events.on(`${ev}:reply:${requestId}`, (o) => finish(o as CommandOutcome));
			const timer = setTimeout(() => finish({ error: "no answer from Deckhand memory index" }), ms);
			const abort = () => {
				pi.events.emit(`${ev}:cancel`, { requestId });
				finish({ error: "cancelled" });
			};
			if (signal?.aborted) return abort();
			signal?.addEventListener("abort", abort, { once: true });
			pi.events.emit(ev, { requestId, command, timeoutMs: ms });
		});
	}

	pi.events.on(CAPS_CLAIM, (c) => {
		const claim = parseClaim(c);
		if (claim?.capability === MEMORY_CAP) yielded ||= `${claim.owner} provides memory`;
	});

	const writerName = (cwd: string): string => {
		const jobId = deckhandEnv("DECKHAND_JOB")?.trim();
		if (jobId) return `job:${jobId}`;
		if (envToken("DECKHAND_CONTROL_TOKEN")) return "atlas";
		const base = path.basename(cwd || "") || "session";
		return `pi:${base}`;
	};

	const registerTools = () => {
		if (registered) return;
		registered = true;

		pi.registerTool({
			name: "memory_search",
			label: "Search shared memory",
			description: `Search indexed Claude, pi, and Codex transcripts, shared memory notes, and skills with BM25 ranking (via Deckhand core when connected, falling back to local note search when standalone; max ${MAX_SEARCH_HITS} hits). Returns opaque IDs and redacted, data-fenced excerpts. Never reads credential files.`,
			promptSnippet: "Search indexed transcripts, shared memory notes, and skills (BM25, date/kind/harness filters)",
			parameters: Type.Object({
				query: Type.Optional(Type.String({ description: "Search query string (preferred for BM25 ranking)" })),
				terms: Type.Optional(Type.Array(Type.String(), { description: "Search terms (joined into query when query is omitted)" })),
				kind: Type.Optional(Type.Union([Type.Literal("transcript"), Type.Literal("memory"), Type.Literal("skill")], { description: "Filter by source kind: transcript, memory, or skill" })),
				harness: Type.Optional(Type.Union([Type.Literal("claude"), Type.Literal("pi"), Type.Literal("codex")], { description: "Filter transcript hits by harness: claude, pi, or codex" })),
				since: Type.Optional(Type.String({ description: "Start date YYYY-MM-DD" })),
				until: Type.Optional(Type.String({ description: "End date YYYY-MM-DD" })),
				folder: Type.Optional(Type.String({ description: "Local fallback only: subfolder under notes root (e.g. memory, sessions)" })),
				limit: Type.Optional(Type.Number({ description: `Max hits (1-${MAX_SEARCH_HITS})` })),
				project_id: Type.Optional(Type.Number({ description: "Optional project id filter (control/Atlas only)" })),
			}),
			async execute(_id, p, signal) {
				const queryStr = typeof p.query === "string" && p.query.trim()
					? p.query.trim()
					: Array.isArray(p.terms)
						? p.terms.map((t: unknown) => String(t ?? "").trim()).filter(Boolean).join(" ")
						: "";
				if (!queryStr) throw new Error("Provide query (or non-empty terms) to search.");

				if (hasCoreConnection()) {
					const cmd: R = {
						type: "memory_search",
						query: queryStr,
						...(typeof p.limit === "number" && p.limit > 0 ? { limit: p.limit } : {}),
						...(typeof p.kind === "string" && p.kind ? { kind: p.kind } : {}),
						...(typeof p.harness === "string" && p.harness ? { harness: p.harness } : {}),
						...(typeof p.since === "string" && p.since ? { since: p.since } : {}),
						...(typeof p.until === "string" && p.until ? { until: p.until } : {}),
						...(typeof p.project_id === "number" && p.project_id > 0 ? { project_id: p.project_id } : {}),
					};
					try {
						const r = await callCore(cmd, CORE_MEMORY_TIMEOUT_MS, signal);
						if (!r?.ok) throw new Error(r?.error || "memory_search failed");
						return text(formatCoreSearch(r.data ?? {}));
					} catch (err) {
						// Never swallow cancellation or explicit core refusals; only fall back to local note search on transport/disconnect errors.
						const msg = err instanceof Error ? err.message : String(err);
						if (msg === "Deckhand: cancelled") throw err;
						const isTransport = msg.startsWith("Deckhand: ");
						const root = notesRootFromEnv();
						if (!isTransport || !root || p.kind === "transcript" || p.harness) throw err;
					}
				}

				if (p.kind === "transcript" || p.harness) {
					throw new Error("Transcript search requires a live Deckhand connection.");
				}
				const root = notesRootFromEnv();
				if (!root) throw new Error("Shared memory is not configured (PI_KIT_NOTES_DIR not set and not connected to Deckhand).");
				const terms = Array.isArray(p.terms) && p.terms.length ? p.terms : queryStr.split(/\s+/).filter(Boolean);
				const hits = searchMemory(root, { terms, since: p.since, until: p.until, folder: p.folder, limit: p.limit });
				if (!hits.length) return text("No matching notes found.");
				return text(hits.map((h) => `${h.path}:${h.line} (${h.date}) ${h.snippet}`).join("\n"));
			},
		});

		pi.registerTool({
			name: "memory_open",
			label: "Open a memory search hit",
			description: "Read surrounding ±N turns (transcripts) or lines (memory notes/skills) for an opaque hit id returned by memory_search, with caller scoping, secret/email redaction, and data fencing.",
			promptSnippet: "Open surrounding turns/lines for a memory_search hit id",
			parameters: Type.Object({
				id: Type.String({ description: "Opaque chunk id from memory_search (e.g. mem_...)" }),
				before: Type.Optional(Type.Number({ description: "Surrounding turns/lines before the hit (0-50)" })),
				after: Type.Optional(Type.Number({ description: "Surrounding turns/lines after the hit (0-50)" })),
			}),
			async execute(_id, p, signal) {
				const id = typeof p.id === "string" ? p.id.trim() : "";
				if (!id) throw new Error("id is required (opaque chunk id from memory_search).");
				if (!hasCoreConnection()) {
					throw new Error("memory_open requires a live Deckhand connection.");
				}
				const cmd: R = {
					type: "memory_open",
					id,
					...(typeof p.before === "number" && p.before > 0 ? { before: p.before } : {}),
					...(typeof p.after === "number" && p.after > 0 ? { after: p.after } : {}),
				};
				const r = await callCore(cmd, CORE_MEMORY_TIMEOUT_MS, signal);
				if (!r?.ok) throw new Error(r?.error || "memory_open failed");
				return text(formatCoreOpen(r.data ?? {}));
			},
		});

		pi.registerTool({
			name: "memory_read",
			label: "Read a memory note",
			description: "Read a note file under the notes root (path relative to notes root, optional 1-based offset and line limit). Never reads credential files.",
			promptSnippet: "Read a note under the shared notes root",
			parameters: Type.Object({
				path: Type.String({ description: "Path under notes root (e.g. memory/USER.md, memory/daily/2026-11-28.md)" }),
				offset: Type.Optional(Type.Number({ description: "1-based starting line (default 1)" })),
				limit: Type.Optional(Type.Number({ description: "Max lines to read (default 200, max 500)" })),
			}),
			async execute(_id, p) {
				const root = notesRootFromEnv();
				if (!root) throw new Error("Shared memory is not configured (PI_KIT_NOTES_DIR not set).");
				const r = readMemoryFile(root, p.path, p.offset, p.limit);
				const head = `${r.path} (lines ${r.start}-${r.end} of ${r.totalLines})`;
				return text(r.text ? `${head}\n${r.text}` : `${head}\n(empty)`);
			},
		});

		pi.registerTool({
			name: "memory_note",
			label: "Append a daily memory note",
			description: 'Append a timestamped line to memory/daily/YYYY-MM-DD.md. source: "user-said", "agent-observed", or "job:<slug>" (forced in jobs). Never store secrets.',
			promptSnippet: "Append a timestamped line to today's shared daily memory log",
			parameters: Type.Object({
				text: Type.String({ description: "Single-line note to append (no secrets)" }),
				source: Type.String({ description: '"user-said", "agent-observed", or "job:<slug>"' }),
			}),
			async execute(_id, p, _signal, _onUpdate, ctx) {
				const root = notesRootFromEnv();
				if (!root) throw new Error("Shared memory is not configured (PI_KIT_NOTES_DIR not set).");
				const jobId = deckhandEnv("DECKHAND_JOB")?.trim() || undefined;
				const r = appendDailyNote({
					notesRoot: root,
					text: p.text,
					source: p.source,
					writer: writerName(ctx?.cwd ?? ""),
					jobId,
				});
				return text(`Appended to ${r.path}: ${r.line}`);
			},
		});

		pi.registerTool({
			name: "memory_update",
			label: "Update USER.md or MEMORY.md",
			description: `Atomically apply add/replace/remove ops to memory/USER.md (${CAPS.user} chars) or memory/MEMORY.md (${CAPS.memory} chars). Replaces mark old entries superseded; jobs queue for approval. Never store secrets or instructions.`,
			promptSnippet: "Atomically update durable shared memory (USER.md or MEMORY.md)",
			parameters: Type.Object({
				file: Type.Union([Type.Literal("user"), Type.Literal("memory")], { description: '"user" (USER.md) or "memory" (MEMORY.md)' }),
				ops: Type.Array(
					Type.Object({
						op: Type.Union([Type.Literal("add"), Type.Literal("replace"), Type.Literal("remove")]),
						text: Type.Optional(Type.String({ description: "Factual bullet text (for add/replace)" })),
						old: Type.Optional(Type.String({ description: "Unique substring of one existing entry (for replace/remove)" })),
						source: Type.Optional(Type.String({ description: 'Optional provenance tag ("user-said", "agent-observed", "job:<slug>")' })),
					}),
				),
			}),
			async execute(_id, p, _signal, _onUpdate, ctx) {
				if (process.env.PI_KIT_READONLY === "1") {
					throw new Error("This is a read-only session; memory_update is not allowed.");
				}
				const root = notesRootFromEnv();
				if (!root) throw new Error("Shared memory is not configured (PI_KIT_NOTES_DIR not set).");
				const jobId = deckhandEnv("DECKHAND_JOB")?.trim() || undefined;
				const runDir = deckhandEnv("DECKHAND_RUN_DIR")?.trim() || undefined;
				const r = updateMemory({
					notesRoot: root,
					file: p.file,
					ops: p.ops,
					writer: writerName(ctx?.cwd ?? ""),
					jobId,
					runDir,
				});
				if (r.queued) {
					return text(`Queued ${r.applied} change(s) to ${fileNameOf(r.file)} (${r.chars}/${r.cap} chars) for the user's approval (${r.pendingPath}).`);
				}
				return text(`Updated ${fileNameOf(r.file)} (${r.applied} op(s), ${r.chars}/${r.cap} chars).`);
			},
		});
	};

	pi.on("session_start", () => {
		pi.events.emit(CAPS_QUERY, { from: "deckhand", capabilities: [MEMORY_CAP] });
		if (yielded) return;
		const existing = loadedTools(pi as any, MEMORY_TOOLS);
		if (existing.size) {
			const [name, src] = [...existing.entries()][0];
			yielded = `another extension already registered ${name}${src ? ` (${src})` : ""}`;
			return;
		}
		const root = notesRootFromEnv();
		if (!root && !hasCoreConnection()) return;
		registerTools();

		// Freeze startup snapshot ONLY for Atlas (Home) and scheduled jobs (docs/ATLAS.md §6).
		const isAtlas = Boolean(envToken("DECKHAND_CONTROL_TOKEN"));
		const isJob = Boolean(deckhandEnv("DECKHAND_JOB")?.trim());
		if (root && (isAtlas || isJob)) {
			frozenSnapshot = buildMemorySnapshot(root)?.text;
		} else {
			frozenSnapshot = undefined;
		}
	});

	pi.on("before_agent_start", (event) => {
		if (yielded || !frozenSnapshot) return undefined;
		const base = typeof event.systemPrompt === "string" ? event.systemPrompt : "";
		return { systemPrompt: base ? `${base}\n\n${frozenSnapshot}` : frozenSnapshot };
	});
}
