/**
 * Sibling tool calls in one assistant message (a "batch"). pi (1.8.0: pi-agent-core's
 * executeToolCallsParallel) emits tool_execution_start and runs the tool_call hooks for each call in
 * source order, then starts every call at once, so a `read` or `subagent` call can race a sibling
 * `bash` that creates its path. Registered by lib/guardrails.ts, which loads in pi tabs and in
 * Deckhand's subagent children (lib/agents.ts subagentOnlyExtensions), whether or not its rules
 * step back for another guardrails extension.
 *
 * - read: a read by pi's built-in read tool that fails with ENOENT while an earlier sibling bash
 *   that names the path is still running waits for that bash to end (or Esc), then reads once more.
 *   No time cap: the batch cannot finish before that bash anyway. Done in tool_result, which runs
 *   inside the read's own execution: a tool_call hook runs before any sibling has started, so
 *   waiting there would never end.
 * - subagent: for the same reason it cannot wait. A cwd that does not exist yet and that an earlier
 *   running sibling bash names is blocked with a reason that says to re-issue the call after that
 *   result. Not for a call or item on another machine (its cwd is there).
 * - subagent: pi-subagents (0.84.0) refuses workflow `args`, and `{tasks|chain, task}`, over 16384
 *   bytes of JSON. Over BRIEF_INPUT_BYTES, task texts move to their own files (0600, in
 *   $TMPDIR/deckhand-briefs/<session id>/, 0700), largest first until it fits, each replaced by
 *   "Read and execute the brief at <path>.". Only task fields over BRIEF_MIN_BYTES without a
 *   pi-subagents placeholder, never on another machine; other args stay as they are. Brief folders
 *   older than BRIEF_KEEP_MS are removed at session start.
 */
import { randomUUID } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

export const BRIEF_INPUT_BYTES = 15 * 1024;
export const BRIEF_MIN_BYTES = 512;
export const BRIEF_KEEP_MS = 7 * 24 * 60 * 60 * 1000;

/** Tools whose run can create a path a sibling then needs. bash_bg returns as soon as it starts. */
const SHELL_TOOLS = new Set(["bash"]);

/** pi-subagents 0.84.0's task placeholders (workflows/structured-workflow-scripts.js PLACEHOLDER_PATTERN). */
const PLACEHOLDER = /\{(?:task|previous|outputs\.[A-Za-z_][A-Za-z0-9_]*)\}/;

interface Running {
	name: string;
	args: any;
	ended: Promise<void>;
	end: () => void;
}

const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/**
 * Whether shell `command` names one of `paths` as a whole path: starting at a word or a path
 * component, ending where the word does (a trailing slash allowed). `a/api/v1` does not name `api`.
 */
export function namesPath(command: string, paths: string[]): boolean {
	return paths.some((p) => p && new RegExp(`(?:^|[\\s'"\`=(<>:/])${escape(p.replace(/\/+$/, ""))}/?(?=$|[\\s'"\`;|&)<>])`).test(command));
}

/** The ways a command could name `p` (given relative to `cwd`): as given, absolute, by base name. */
function mentions(p: string, abs: string): string[] {
	return [p, abs, path.basename(abs)];
}

/** Resolves when `done` settles or `signal` aborts. */
function waitFor(done: Promise<unknown>, signal: AbortSignal | undefined): Promise<void> {
	if (signal?.aborted) return Promise.resolve();
	return new Promise((resolve) => {
		const finish = () => {
			signal?.removeEventListener("abort", finish);
			resolve();
		};
		signal?.addEventListener("abort", finish, { once: true });
		done.then(finish, finish);
	});
}

/** Whether a call or item runs on another machine (pi-subagents' `machine`; "local" is this one). */
const remote = (o: any) => o?.machine !== undefined && String(o.machine).trim() !== "local";

const isRecord = (o: unknown): o is Record<string, any> => !!o && typeof o === "object" && !Array.isArray(o);

/** A tasks or chain list's items, a chain's parallel steps opened up. */
function items(list: unknown): Record<string, any>[] {
	if (!Array.isArray(list)) return [];
	return list.flatMap((s) => (isRecord(s) && Array.isArray(s.parallel) ? s.parallel : [s])).filter(isRecord);
}

/** pi-subagents' resolveChildCwd (shared/utils.js). */
const childCwd = (base: string, cwd: string) => (path.isAbsolute(cwd) ? cwd : path.resolve(base, cwd));

/**
 * The measured groups of a subagent input, as pi-subagents measures them: `{tasks|chain, task}`
 * (resolveStructuredWorkflowResource) and `args` (normalizeWorkflowArgs). A single { agent, task }
 * has no limit there. Each with the task fields that may move.
 */
function groups(input: any): { size: () => number; slots: [Record<string, any>, string][] }[] {
	const out: { size: () => number; slots: [Record<string, any>, string][] }[] = [];
	const slots = (list: Record<string, any>[]) => list.filter((o) => !remote(o) && typeof o.task === "string").map((o): [Record<string, any>, string] => [o, "task"]);
	const json = (v: unknown) => Buffer.byteLength(JSON.stringify(v) ?? "", "utf8");
	if (input.tasks !== undefined || input.chain !== undefined) {
		const kind = input.tasks !== undefined ? "tasks" : "chain";
		const top: [Record<string, any>, string][] = typeof input.task === "string" ? [[input, "task"]] : [];
		out.push({ size: () => json({ [kind]: input[kind], task: input.task }), slots: [...top, ...slots(items(input[kind]))] });
	}
	if (isRecord(input.args)) {
		const args = input.args;
		out.push({ size: () => json(args), slots: slots([...items(args.tasks), ...items(args.chain)]) });
	}
	return out;
}

/** Throws unless `dir` is a real folder of this user's that no one else can write to. */
function ours(dir: string): void {
	const st = fs.lstatSync(dir);
	if (!st.isDirectory() || (typeof process.getuid === "function" && st.uid !== process.getuid()) || st.mode & 0o022) throw new Error(`${dir} is not a folder of ours`);
}

function mkdirOwn(dir: string): void {
	try {
		fs.mkdirSync(dir, { mode: 0o700 });
	} catch (e) {
		if ((e as NodeJS.ErrnoException).code !== "EEXIST") throw e;
	}
	ours(dir);
}

const briefsRoot = () => path.join(os.tmpdir(), "deckhand-briefs");

/** $TMPDIR/deckhand-briefs/<session id>/ (0700); both folders must be ours alone. */
function briefDir(sessionId: string): string {
	const id = sessionId.replace(/[^\w.-]/g, "_");
	if (!id || id === "." || id === "..") throw new Error("no session id");
	const root = briefsRoot();
	mkdirOwn(root);
	const dir = path.join(root, id);
	mkdirOwn(dir);
	fs.chmodSync(dir, 0o700);
	return dir;
}

/**
 * Moves long task texts of an oversized subagent input to brief files, in place, largest first
 * until each measured group fits. Returns the files written. A group at or under BRIEF_INPUT_BYTES
 * is never touched; on a write error the texts not moved yet stay.
 */
export function moveLongBriefs(input: any, sessionId: string): string[] {
	const files: string[] = [];
	if (!isRecord(input) || remote(input)) return files;
	try {
		for (const g of groups(input)) {
			if (g.size() <= BRIEF_INPUT_BYTES) continue;
			const eligible = g.slots
				.map(([o, k]) => ({ o, k, n: Buffer.byteLength(o[k], "utf8") }))
				.filter(({ o, k, n }) => n > BRIEF_MIN_BYTES && !PLACEHOLDER.test(o[k]))
				.sort((a, b) => b.n - a.n);
			for (const { o, k } of eligible) {
				if (g.size() <= BRIEF_INPUT_BYTES) break;
				const file = path.join(briefDir(sessionId), `brief-${randomUUID()}.md`);
				fs.writeFileSync(file, o[k], { mode: 0o600, flag: "wx" });
				o[k] = `Read and execute the brief at ${file}.`;
				files.push(file);
			}
		}
	} catch {
		// the rest stay inline, and pi-subagents says if it is still too long
	}
	return files;
}

/** Removes brief folders of ours older than BRIEF_KEEP_MS. Never follows a symlink. */
export function pruneBriefs(now = Date.now()): void {
	const root = briefsRoot();
	try {
		ours(root);
		for (const name of fs.readdirSync(root)) {
			const dir = path.join(root, name);
			try {
				const st = fs.lstatSync(dir);
				if (!st.isDirectory() || (typeof process.getuid === "function" && st.uid !== process.getuid())) continue;
				if (now - st.mtimeMs > BRIEF_KEEP_MS) fs.rmSync(dir, { recursive: true, force: true });
			} catch {}
		}
	} catch {}
}

/** The cwds a subagent call needs on this machine, absolute, with how each was given. */
function localCwds(input: any, sessionCwd: string): { given: string; abs: string }[] {
	if (!isRecord(input) || remote(input)) return [];
	const out: { given: string; abs: string }[] = [];
	const top = typeof input.cwd === "string" && input.cwd.trim() ? input.cwd.trim() : "";
	const base = top ? childCwd(sessionCwd, top) : sessionCwd;
	if (top) out.push({ given: top, abs: base });
	const args = isRecord(input.args) ? input.args : {};
	for (const o of [...items(input.tasks), ...items(input.chain), ...items(args.tasks), ...items(args.chain)]) {
		if (remote(o) || typeof o.cwd !== "string" || !o.cwd.trim()) continue;
		out.push({ given: o.cwd.trim(), abs: childCwd(base, o.cwd.trim()) });
	}
	return out;
}

function isEnoent(event: { isError?: boolean; content?: { type: string; text?: string }[] }): boolean {
	return event.isError === true && (event.content ?? []).some((c) => c.type === "text" && /\bENOENT\b/.test(c.text ?? ""));
}

type Reread = (toolCallId: string, input: any, signal: AbortSignal | undefined, ctx: any, autoResizeImages: boolean) => Promise<any>;

/** The built-in read, run again. Loaded when first needed: tests load this file without pi. */
const builtinRead: Reread = async (toolCallId, input, signal, ctx, autoResizeImages) => {
	const { createReadToolDefinition } = await import("@earendil-works/pi-coding-agent");
	return createReadToolDefinition(ctx.cwd, { autoResizeImages }).execute(toolCallId, input, signal, undefined, ctx);
};

export function registerToolBatch(pi: ExtensionAPI, opts: { reread?: Reread } = {}): void {
	const reread = opts.reread ?? builtinRead;
	// Calls started and not ended, in start order. A batch ends before the next starts, so the calls
	// before one are its earlier siblings.
	const running = new Map<string, Running>();
	const clear = () => {
		for (const r of running.values()) r.end();
		running.clear();
	};

	/** Earlier siblings of `id` still running whose shell command names one of `paths`. */
	const creators = (id: string, paths: string[]): Running[] => {
		const out: Running[] = [];
		for (const [k, r] of running) {
			if (k === id) break;
			if (SHELL_TOOLS.has(r.name) && namesPath(String(r.args?.command ?? ""), paths)) out.push(r);
		}
		return out;
	};

	/** Whether the session's read is pi's own (another extension's may read elsewhere: ssh, a sandbox). */
	const builtinReadActive = () => {
		try {
			return pi.getAllTools().find((t) => t.name === "read")?.sourceInfo?.source === "builtin";
		} catch {
			return false;
		}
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
	pi.on("session_start", () => pruneBriefs());

	pi.on("tool_call", (event, ctx) => {
		if (event.toolName === "agent_start") {
			const { folder, place } = event.input as { folder?: string; place?: string };
			if (folder && (!place || place === "child")) {
				const abs = path.resolve(ctx.cwd, folder);
				if (!fs.existsSync(abs) && creators(event.toolCallId, mentions(folder, abs)).length) return { block: true, reason: `Folder ${abs} doesn't exist yet. Retry after the sibling command finishes.` };
			}
			return undefined;
		}
		if (event.toolName !== "subagent") return undefined;
		const input = event.input as any;
		for (const { given, abs } of localCwds(input, ctx.cwd)) {
			if (fs.existsSync(abs) || !creators(event.toolCallId, mentions(given, abs)).length) continue;
			return { block: true, reason: `cwd ${abs} doesn't exist yet and a sibling call in this batch that names it is still running; re-issue after its result` };
		}
		let sessionId = "";
		try {
			sessionId = String(ctx.sessionManager?.getSessionId?.() ?? "");
		} catch {}
		moveLongBriefs(input, sessionId);
		return undefined;
	});

	pi.on("tool_result", async (event, ctx) => {
		if (event.toolName !== "read" || !isEnoent(event) || !builtinReadActive()) return undefined;
		const p = (event.input as { path?: unknown }).path;
		if (typeof p !== "string") return undefined;
		const given = p.replace(/^@/, "").trim();
		if (!given) return undefined;
		const abs = path.resolve(ctx.cwd, given.startsWith("~/") ? path.join(os.homedir(), given.slice(2)) : given);
		const busy = creators(event.toolCallId, mentions(given, abs));
		if (!busy.length) return undefined;
		const signal = ctx.signal;
		await waitFor(Promise.all(busy.map((r) => r.ended)), signal);
		if (signal?.aborted) return undefined;
		let autoResize = true;
		try {
			autoResize = pi.getSettings().images?.autoResize !== false;
		} catch {}
		try {
			const r = await reread(event.toolCallId, event.input, signal, ctx, autoResize);
			return { content: r.content, details: r.details, structuredContent: r.structuredContent, isError: false };
		} catch {
			return undefined; // still missing (or another error): the first result stands
		}
	});
}
