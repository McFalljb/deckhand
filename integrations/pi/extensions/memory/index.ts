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
import fs from "node:fs";
import path from "node:path";
import { Type } from "typebox";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { CAPS_CLAIM, CAPS_QUERY, loadedTools, MEMORY_CAP, parseClaim } from "../../lib/claims.ts";
import { appendDailyNote, buildMemorySnapshot, CAPS, fileNameOf, MAX_SEARCH_HITS, MEMORY_TOOLS, readMemoryFile, searchMemory, updateMemory } from "../../lib/memory.ts";
import { deckhandEnv, envToken } from "../../lib/protocol.ts";

const text = (s: string) => ({ content: [{ type: "text" as const, text: s }], details: undefined });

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

	let yielded = "";
	let registered = false;
	let frozenSnapshot: string | undefined;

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
			description: `Search notes under the notes root containing all terms (case-insensitive, newest first, max ${MAX_SEARCH_HITS} hits). Never reads credential files.`,
			promptSnippet: "Search shared memory and notes (case-insensitive, multi-term, date filters)",
			parameters: Type.Object({
				terms: Type.Array(Type.String(), { description: "All terms must appear in the note" }),
				since: Type.Optional(Type.String({ description: "Start date YYYY-MM-DD" })),
				until: Type.Optional(Type.String({ description: "End date YYYY-MM-DD" })),
				folder: Type.Optional(Type.String({ description: "Subfolder under notes root (e.g. memory, sessions)" })),
				limit: Type.Optional(Type.Number({ description: `Max hits (1-${MAX_SEARCH_HITS})` })),
			}),
			async execute(_id, p) {
				const root = notesRootFromEnv();
				if (!root) throw new Error("Shared memory is not configured (PI_KIT_NOTES_DIR not set).");
				const hits = searchMemory(root, p);
				if (!hits.length) return text("No matching notes found.");
				return text(hits.map((h) => `${h.path}:${h.line} (${h.date}) ${h.snippet}`).join("\n"));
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
		if (!root) return;
		registerTools();

		// Freeze startup snapshot ONLY for Atlas (Home) and scheduled jobs (docs/ATLAS.md §6).
		const isAtlas = Boolean(envToken("DECKHAND_CONTROL_TOKEN"));
		const isJob = Boolean(deckhandEnv("DECKHAND_JOB")?.trim());
		if (isAtlas || isJob) {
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
