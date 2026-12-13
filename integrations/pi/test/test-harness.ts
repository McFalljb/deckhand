// Shared LIFO fixture, env, temp-dir, witness, and ACP stream test harness for integrations/pi/test/.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import os from "node:os";
import path from "node:path";

const REGISTERED_TEMP_DIRS = new Set<string>();
let exitHookInstalled = false;

function ensureExitCleanup() {
	if (exitHookInstalled) return;
	exitHookInstalled = true;
	process.on("exit", () => {
		for (const dir of [...REGISTERED_TEMP_DIRS].reverse()) {
			try {
				rmSync(dir, { recursive: true, force: true });
			} catch {}
		}
		REGISTERED_TEMP_DIRS.clear();
	});
}

/** Creates a temp root directory cleaned up via a single shared process exit listener. */
export function createTempRoot(prefix: string): {
	root: string;
	dir: (sub?: string) => string;
	file: (name: string) => string;
} {
	ensureExitCleanup();
	const root = realpathSync(mkdtempSync(path.join(os.tmpdir(), prefix)));
	REGISTERED_TEMP_DIRS.add(root);
	let seq = 0;
	return {
		root,
		dir: (sub = "d-") => mkdtempSync(path.join(root, sub)),
		file: (name: string) => path.join(root, `${seq++}-${name}`),
	};
}

/** LIFO cleanup stack that runs every registered teardown in reverse order even on failure. */
export interface CleanupScope {
	defer: (fn: () => void | Promise<void>) => void;
	mkdtemp: (prefix?: string) => string;
	close: () => Promise<void>;
}

export function createScope(parentDir?: string): CleanupScope {
	const stack: (() => void | Promise<void>)[] = [];
	const base = parentDir ?? realpathSync(os.tmpdir());
	return {
		defer(fn) {
			stack.push(fn);
		},
		mkdtemp(prefix = "dh-scope-") {
			const d = mkdtempSync(path.join(base, prefix));
			stack.push(() => rmSync(d, { recursive: true, force: true }));
			return d;
		},
		async close() {
			let firstErr: unknown;
			while (stack.length > 0) {
				const fn = stack.pop()!;
				try {
					await fn();
				} catch (err) {
					if (firstErr === undefined) firstErr = err;
				}
			}
			if (firstErr !== undefined) throw firstErr;
		},
	};
}

export async function withScope<T>(fn: (scope: CleanupScope) => Promise<T> | T, parentDir?: string): Promise<T> {
	const scope = createScope(parentDir);
	try {
		return await fn(scope);
	} finally {
		await scope.close();
	}
}

/** Temporarily patches process.env (and optional globalThis symbols), restoring LIFO in finally. */
export async function withEnv<T>(
	patch: Record<string, string | undefined>,
	fn: () => T | Promise<T>,
	opts?: { clearKeys?: readonly string[]; clearSymbols?: readonly symbol[] },
): Promise<T> {
	const keys = new Set<string>([...(opts?.clearKeys ?? []), ...Object.keys(patch)]);
	const savedEnv = new Map<string, string | undefined>();
	for (const k of keys) savedEnv.set(k, process.env[k]);
	const syms = opts?.clearSymbols ?? [];
	const savedSyms = syms.map((s) => (globalThis as any)[s]);
	for (const k of opts?.clearKeys ?? []) delete process.env[k];
	for (const s of syms) (globalThis as any)[s] = undefined;
	for (const [k, v] of Object.entries(patch)) {
		if (v === undefined) delete process.env[k];
		else process.env[k] = v;
	}
	try {
		return await fn();
	} finally {
		for (const [k, v] of [...savedEnv.entries()].reverse()) {
			if (v === undefined) delete process.env[k];
			else process.env[k] = v;
		}
		for (let i = syms.length - 1; i >= 0; i--) (globalThis as any)[syms[i]] = savedSyms[i];
	}
}

/** Rule 5 witness tracker: pairs `always` invariants with `sometimes` reachability assertions. */
export function createWitnesses<const K extends string = string>(names: readonly K[] = []) {
	const counts = new Map<string, number>(names.map((n) => [n, 0]));
	return {
		hit(name: K) {
			counts.set(name, (counts.get(name) ?? 0) + 1);
		},
		count(name: K) {
			return counts.get(name) ?? 0;
		},
		assertAllHit(label: string) {
			const missed = names.filter((n) => (counts.get(n) ?? 0) === 0);
			assert.deepEqual(missed, [], `${label}: unreached witness branch(es)`);
		},
		assertAll(expected: readonly string[], label = "witnesses") {
			const missed = expected.filter((n) => (counts.get(n) ?? 0) === 0);
			assert.deepEqual(missed, [], `${label}: unreached witness branch(es)`);
		},
	};
}

export const FAKE_AGY = path.join(path.dirname(new URL(import.meta.url).pathname), "fake-agy.mjs");
chmodSync(FAKE_AGY, 0o755);

let msgClock = 1_000;
export const nextClock = () => msgClock++;
export const userMsg = (text: string, extra: any[] = []) => ({
	role: "user",
	content: [{ type: "text", text }, ...extra],
	timestamp: msgClock++,
});
export const toolResultMsg = (toolCallId: string, toolName: string, content: any, isError = false) => ({
	role: "toolResult",
	toolCallId,
	toolName,
	content,
	isError,
	timestamp: msgClock++,
});
export const textOf = (m: any) => m.content.filter((b: any) => b.type === "text").map((b: any) => b.text).join("");
export const thinkingOf = (m: any) => m.content.filter((b: any) => b.type === "thinking").map((b: any) => b.thinking).join("");
export const toolCallsOf = (m: any) => m.content.filter((b: any) => b.type === "toolCall");

export function readJsonl(filePath: string): any[] {
	return existsSync(filePath)
		? readFileSync(filePath, "utf8").trim().split("\n").filter(Boolean).map((l) => JSON.parse(l))
		: [];
}

/** Reads a provider stream as pi's agent loop does. */
export async function drive(stream: any) {
	const events: any[] = [];
	for await (const e of stream) events.push(e);
	return { events, msg: await stream.result() };
}

/** Pure read-only pi stream contract invariant (one start, balanced blocks, one terminal event). */
export function assertStreamContract(events: any[], msg: any, opts?: { allowToolCalls?: boolean }) {
	const types = events.map((e) => e.type);
	assert.equal(types.filter((t) => t === "done" || t === "error").length, 1, types.join(","));
	assert.ok(["done", "error"].includes(types.at(-1)), "terminal event must be last");
	assert.ok(types.filter((t) => t === "start").length <= 1);
	if (types.includes("start")) assert.equal(types[0], "start");
	const open = new Map<number, string>();
	for (const e of events) {
		const m = /^(text|thinking|toolcall)_(start|delta|end)$/.exec(e.type);
		if (!m) continue;
		if (m[2] === "start") {
			assert.equal(open.has(e.contentIndex), false, `duplicate ${e.type} for already-open block ${e.contentIndex}`);
			open.set(e.contentIndex, m[1]);
		} else assert.equal(open.get(e.contentIndex), m[1], `${e.type} for open block`);
		if (m[2] === "end") open.delete(e.contentIndex);
	}
	assert.equal(open.size, 0, "every stream block must be closed");
	const allowTools = opts?.allowToolCalls ?? msg.stopReason === "toolUse";
	if (!allowTools) {
		assert.ok(!types.some((t) => t.startsWith("toolcall")), "no unexpected pi toolcall events");
		assert.ok(!msg.content.some((b: any) => b.type === "toolCall"), "no unexpected pi toolCall blocks");
	}
	assert.notEqual(msg.stopReason, "pending");
	if (msg.stopReason === "error" || msg.stopReason === "aborted") assert.ok(msg.errorMessage);
}

export const pidAlive = (pid: number): boolean => {
	try {
		process.kill(pid, 0);
		return true;
	} catch (e: any) {
		return e?.code === "EPERM";
	}
};

export const until = async (pred: () => boolean, ms = 30_000): Promise<boolean> => {
	const end = Date.now() + ms;
	while (!pred() && Date.now() < end) await new Promise((r) => setTimeout(r, 25));
	return pred();
};

export const waitUntil = async (pred: () => boolean, ms = 30_000) => {
	assert.ok(await until(pred, ms), "condition met before timeout");
};

const HOOK_SH_TIMEOUT_MS = 5_000;

/** Runs a /bin/sh -c hook command with async stdin.end() to avoid macOS SyncProcessStdioPipe EOF hangs. */
export function runHookSh(
	command: string,
	env: NodeJS.ProcessEnv,
	stdinPayload = '{"tool":"x"}\n',
): Promise<{ stdout: string; stderr: string; status: number | null; signal: NodeJS.Signals | null; error?: Error }> {
	return new Promise((resolve) => {
		const child = spawn("/bin/sh", ["-c", command], { env, stdio: ["pipe", "pipe", "pipe"] });
		let stdout = "";
		let stderr = "";
		let firstErr: Error | undefined;
		let settled = false;
		const finish = (status: number | null, signal: NodeJS.Signals | null, error?: Error) => {
			if (settled) return;
			settled = true;
			clearTimeout(timer);
			resolve({ stdout, stderr, status, signal, error: error ?? firstErr });
		};
		const timer = setTimeout(() => {
			const err = Object.assign(new Error(`spawn /bin/sh ETIMEDOUT after ${HOOK_SH_TIMEOUT_MS}ms`), { code: "ETIMEDOUT" });
			if (!firstErr) firstErr = err;
			child.kill("SIGTERM");
			const killTimer = setTimeout(() => child.kill("SIGKILL"), 1_000);
			killTimer.unref();
		}, HOOK_SH_TIMEOUT_MS);
		child.stdout.setEncoding("utf8");
		child.stderr.setEncoding("utf8");
		child.stdout.on("data", (chunk: string) => {
			stdout += chunk;
		});
		child.stderr.on("data", (chunk: string) => {
			stderr += chunk;
		});
		child.stdin.on("error", (err: Error) => {
			if (!firstErr) firstErr = err;
		});
		child.on("error", (err: Error) => finish(null, null, err));
		child.on("close", (code, signal) => finish(code, signal));
		child.stdin.end(stdinPayload);
	});
}
