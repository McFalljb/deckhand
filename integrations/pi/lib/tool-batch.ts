/**
 * Sibling tool calls in one assistant message (a "batch"). pi (1.8.0: pi-agent-core's
 * executeToolCallsParallel) emits tool_execution_start and runs the tool_call hooks for each call in
 * source order, then starts every call at once, so a `read` or `subagent` call can race a sibling
 * `bash` that creates its path. Registered by lib/guardrails.ts, which loads in pi tabs and in
 * Deckhand's subagent children (lib/agents.ts subagentOnlyExtensions), whether or not its rules
 * step back for another guardrails extension.
 *
 * - read: a read that fails with ENOENT while an earlier sibling bash that names the path is still
 *   running waits for that bash to end (Esc, or BATCH_WAIT_MS at most), then reads once more. Done
 *   in tool_result, which runs inside the read's own execution: a tool_call hook runs before any
 *   sibling has started, so waiting there would never end.
 * - subagent: for the same reason it cannot wait. A cwd that does not exist yet and that an earlier
 *   sibling bash names is blocked with a reason that says to re-issue the call after that result.
 * - subagent: an input over BRIEF_INPUT_BYTES (pi-subagents 0.84.0 refuses workflow args, and
 *   tasks/chain input, over 16384 bytes of JSON) has each task text over BRIEF_TEXT_BYTES moved to
 *   its own file (0600, in $TMPDIR/deckhand-briefs/<session id>/, 0700), the text replaced by
 *   "Read and execute the brief at <path>.". Only task fields; other args stay as they are.
 */
import { randomUUID } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

export const BATCH_WAIT_MS = 120_000;
export const BRIEF_INPUT_BYTES = 15 * 1024;
export const BRIEF_TEXT_BYTES = 2 * 1024;

/** Tools whose run can create a path a sibling then needs. bash_bg returns as soon as it starts. */
const SHELL_TOOLS = new Set(["bash"]);

interface Running {
	name: string;
	args: any;
	ended: Promise<void>;
	end: () => void;
}

/** Whether shell `command` names `p`: as given, absolute, or by its base name. */
export function namesPath(command: string, p: string, cwd: string): boolean {
	const given = p.replace(/^@/, "").trim();
	if (!given) return false;
	const abs = path.resolve(cwd, given.startsWith("~/") ? path.join(os.homedir(), given.slice(2)) : given);
	const base = path.basename(abs);
	return command.includes(given) || command.includes(abs) || (base.length > 0 && command.includes(base));
}

/** Resolves when `done` settles, `signal` aborts, or `ms` passes, whichever is first. */
export function waitBounded(done: Promise<unknown>, signal: AbortSignal | undefined, ms: number): Promise<void> {
	if (signal?.aborted) return Promise.resolve();
	return new Promise((resolve) => {
		const finish = () => {
			clearTimeout(timer);
			signal?.removeEventListener("abort", finish);
			resolve();
		};
		const timer = setTimeout(finish, ms);
		signal?.addEventListener("abort", finish, { once: true });
		done.then(finish, finish);
	});
}

/** The texts to move to files, as [holder, key] pairs: task fields only. */
function taskSlots(input: any): [any, string][] {
	const out: [any, string][] = [];
	const add = (o: any) => {
		if (o && typeof o === "object" && typeof o.task === "string") out.push([o, "task"]);
	};
	const each = (a: any) => {
		if (Array.isArray(a)) a.forEach(add);
	};
	add(input);
	each(input?.tasks);
	each(input?.chain);
	each(input?.args?.tasks);
	each(input?.args?.chain);
	return out;
}

/** $TMPDIR/deckhand-briefs/<session id>/ (0700), refusing one that is not a folder of ours. */
function briefDir(sessionId: string): string {
	const dir = path.join(os.tmpdir(), "deckhand-briefs", sessionId.replace(/[^\w.-]/g, "_") || "session");
	fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
	const st = fs.lstatSync(dir);
	if (!st.isDirectory() || (typeof process.getuid === "function" && st.uid !== process.getuid())) throw new Error(`${dir} is not a folder of ours`);
	fs.chmodSync(dir, 0o700);
	return dir;
}

/**
 * Moves each long task text of an oversized subagent input to a brief file, in place. Returns the
 * files written. Input at or under BRIEF_INPUT_BYTES is never touched; on a write error the texts
 * not moved yet stay.
 */
export function moveLongBriefs(input: any, sessionId: string): string[] {
	let size: number;
	try {
		size = Buffer.byteLength(JSON.stringify(input) ?? "", "utf8");
	} catch {
		return [];
	}
	if (size <= BRIEF_INPUT_BYTES) return [];
	const files: string[] = [];
	try {
		let dir = "";
		for (const [holder, key] of taskSlots(input)) {
			const text = holder[key] as string;
			if (Buffer.byteLength(text, "utf8") <= BRIEF_TEXT_BYTES) continue;
			dir ||= briefDir(sessionId);
			const file = path.join(dir, `brief-${randomUUID()}.md`);
			fs.writeFileSync(file, text, { mode: 0o600, flag: "wx" });
			holder[key] = `Read and execute the brief at ${file}.`;
			files.push(file);
		}
	} catch {
		// the rest stay inline, and pi-subagents says if it is still too long
	}
	return files;
}

/** The cwds a subagent call asks for: top-level, and per task or step. */
function requestedCwds(input: any): string[] {
	const out: string[] = [];
	const add = (o: any) => {
		if (o && typeof o === "object" && typeof o.cwd === "string" && o.cwd.trim()) out.push(o.cwd.trim());
	};
	add(input);
	for (const list of [input?.tasks, input?.chain, input?.args?.tasks, input?.args?.chain]) if (Array.isArray(list)) list.forEach(add);
	return out;
}

function isEnoent(event: { isError?: boolean; content?: { type: string; text?: string }[] }): boolean {
	return event.isError === true && (event.content ?? []).some((c) => c.type === "text" && /\bENOENT\b/.test(c.text ?? ""));
}

type Reread = (toolCallId: string, input: any, signal: AbortSignal | undefined, ctx: any) => Promise<any>;

/** The built-in read, run again. Loaded when first needed: tests load this file without pi. */
const builtinRead: Reread = async (toolCallId, input, signal, ctx) => {
	const { createReadToolDefinition } = await import("@earendil-works/pi-coding-agent");
	return createReadToolDefinition(ctx.cwd).execute(toolCallId, input, signal, undefined, ctx);
};

export function registerToolBatch(pi: ExtensionAPI, opts: { waitMs?: number; reread?: Reread } = {}): void {
	const waitMs = opts.waitMs ?? BATCH_WAIT_MS;
	const reread = opts.reread ?? builtinRead;
	// Calls started and not ended, in start order. A batch ends before the next starts, so the calls
	// before one are its earlier siblings.
	const running = new Map<string, Running>();
	const clear = () => {
		for (const r of running.values()) r.end();
		running.clear();
	};

	/** Earlier siblings of `id` still running whose shell command names `p`. */
	const creators = (id: string, p: string, cwd: string): Running[] => {
		const out: Running[] = [];
		for (const [k, r] of running) {
			if (k === id) break;
			if (SHELL_TOOLS.has(r.name) && namesPath(String(r.args?.command ?? ""), p, cwd)) out.push(r);
		}
		return out;
	};

	pi.on("tool_execution_start", (e) => {
		let end = () => {};
		const ended = new Promise<void>((r) => (end = r));
		running.set(e.toolCallId, { name: e.toolName, args: e.args, ended, end });
	});
	pi.on("tool_execution_end", (e) => {
		running.get(e.toolCallId)?.end();
		running.delete(e.toolCallId);
	});
	pi.on("turn_start", clear);
	pi.on("session_shutdown", clear);

	pi.on("tool_call", (event, ctx) => {
		if (event.toolName !== "subagent") return undefined;
		const input = event.input as any;
		for (const cwd of requestedCwds(input)) {
			const abs = path.resolve(ctx.cwd, cwd);
			if (fs.existsSync(abs) || !creators(event.toolCallId, cwd, ctx.cwd).length) continue;
			return { block: true, reason: `cwd ${abs} is created by a sibling call in this batch; re-issue after its result` };
		}
		let sessionId = "";
		try {
			sessionId = String(ctx.sessionManager?.getSessionId?.() ?? "");
		} catch {}
		moveLongBriefs(input, sessionId);
		return undefined;
	});

	pi.on("tool_result", async (event, ctx) => {
		if (event.toolName !== "read" || !isEnoent(event)) return undefined;
		const p = (event.input as { path?: unknown }).path;
		if (typeof p !== "string") return undefined;
		const busy = creators(event.toolCallId, p, ctx.cwd);
		if (!busy.length) return undefined;
		const signal = ctx.signal;
		await waitBounded(Promise.all(busy.map((r) => r.ended)), signal, waitMs);
		if (signal?.aborted) return undefined;
		try {
			const r = await reread(event.toolCallId, event.input, signal, ctx);
			return { content: r.content, details: r.details, structuredContent: r.structuredContent, isError: false };
		} catch {
			return undefined; // still missing (or another error): the first result stands
		}
	});
}
