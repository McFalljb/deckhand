// Shared test infrastructure for integrations/pi/test/* (LIFO cleanup scopes, bounded polling,
// reachability witnesses, ordered-index guards, fake timers, fake pi, and pi module stubs).
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { registerHooks } from "node:module";
import type net from "node:net";
import os from "node:os";
import path from "node:path";
import { scratchTmp } from "../lib/guardrails.ts";
import { forgetDeckhandEnv } from "../lib/protocol.ts";

const ESC_RE = /\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g;
const GRAPHEME_SEG = new Intl.Segmenter(undefined, { granularity: "grapheme" });

function graphemeWidth(g: string): number {
	if (g === "\t") return 3;
	if (/^[\p{Mn}\p{Me}\p{Cf}]+$/u.test(g)) return 0;
	if (g.includes("\u200d") || /\p{Extended_Pictographic}/u.test(g)) return 2;
	const cp = g.codePointAt(0)!;
	if (
		(cp >= 0x1100 && cp <= 0x115f) ||
		(cp >= 0x2e80 && cp <= 0x303e) ||
		(cp >= 0x3041 && cp <= 0xa4cf) ||
		(cp >= 0xac00 && cp <= 0xd7a3) ||
		(cp >= 0xf900 && cp <= 0xfaff) ||
		(cp >= 0xfe10 && cp <= 0xfe6f) ||
		(cp >= 0xff01 && cp <= 0xff60) ||
		(cp >= 0xffe0 && cp <= 0xffe6) ||
		(cp >= 0x20000 && cp <= 0x3fffd)
	) {
		return 2;
	}
	return 1;
}

export function realisticWidth(s: string): number {
	let w = 0;
	for (const { segment } of GRAPHEME_SEG.segment(String(s).replace(ESC_RE, ""))) w += graphemeWidth(segment);
	return w;
}

export function realisticTruncate(s: string, max: number): string {
	if (max <= 0) return "";
	if (realisticWidth(s) <= max) return s;
	if (max <= 3) return ".".repeat(max);
	let out = "";
	let w = 0;
	for (const { segment } of GRAPHEME_SEG.segment(String(s).replace(ESC_RE, ""))) {
		const cw = graphemeWidth(segment);
		if (w + cw > max - 3) break;
		out += segment;
		w += cw;
	}
	return `${out}...`;
}

const PI_TUI_STUB = [
	"const ESC = /\\x1b\\[[0-9;?]*[ -/]*[@-~]|\\x1b\\][^\\x07\\x1b]*(?:\\x07|\\x1b\\\\)/g;",
	"const seg = new Intl.Segmenter(undefined, { granularity: 'grapheme' });",
	"const gw = (g) => {",
	"  if (g === '\\t') return 3;",
	"  if (/^[\\p{Mn}\\p{Me}\\p{Cf}]+$/u.test(g)) return 0;",
	"  if (g.includes('\\u200d') || /\\p{Extended_Pictographic}/u.test(g)) return 2;",
	"  const cp = g.codePointAt(0);",
	"  if ((cp >= 0x1100 && cp <= 0x115f) || (cp >= 0x2e80 && cp <= 0x303e) || (cp >= 0x3041 && cp <= 0xa4cf) || (cp >= 0xac00 && cp <= 0xd7a3) || (cp >= 0xf900 && cp <= 0xfaff) || (cp >= 0xfe10 && cp <= 0xfe6f) || (cp >= 0xff01 && cp <= 0xff60) || (cp >= 0xffe0 && cp <= 0xffe6) || (cp >= 0x20000 && cp <= 0x3fffd)) return 2;",
	"  return 1;",
	"};",
	"export const visibleWidth = (s) => { let w = 0; for (const { segment } of seg.segment(String(s).replace(ESC, ''))) w += gw(segment); return w; };",
	"export const truncateToWidth = (s, max) => {",
	"  if (max <= 0) return '';",
	"  if (visibleWidth(s) <= max) return s;",
	"  if (max <= 3) return '.'.repeat(max);",
	"  let out = '', w = 0;",
	"  for (const { segment } of seg.segment(String(s).replace(ESC, ''))) {",
	"    const cw = gw(segment);",
	"    if (w + cw > max - 3) break;",
	"    out += segment; w += cw;",
	"  }",
	"  return out + '...';",
	"};",
	"export const isViewportTUI = () => false;",
	"export class HStack { constructor(c) { this.c = c; } }",
	"export class ScrollView { constructor(c) { this.c = c; } render() { return []; } invalidate() {} }",
].join("\n");

const PI_STUBS: Record<string, string> = {
	typebox: "export const Type = new Proxy({}, { get: () => (...a) => ({}) });",
	"@earendil-works/pi-tui": PI_TUI_STUB,
	"@earendil-works/pi-coding-agent": 'export const getAgentDir = () => "/tmp";',
};

const STUB_KEY = Symbol.for("deckhand.test.piStubsInstalled");

/** Installs typebox, @earendil-works/pi-tui, and @earendil-works/pi-coding-agent stubs once per process. */
export function installPiStubs(): void {
	const g = globalThis as Record<symbol, unknown>;
	if (g[STUB_KEY]) return;
	g[STUB_KEY] = true;
	registerHooks({
		resolve: (spec, ctx, next) =>
			spec in PI_STUBS
				? { url: `data:text/javascript,${encodeURIComponent(PI_STUBS[spec])}`, shortCircuit: true }
				: next(spec, ctx),
	});
}

/** Composable LIFO cleanup scope: every registered cleanup runs in strict reverse order even on failure. */
export class Scope {
	private cleanups: (() => void | Promise<void>)[] = [];

	defer(fn: () => void | Promise<void>): void {
		this.cleanups.push(fn);
	}

	tempDir(prefix: string, baseDir = os.tmpdir()): string {
		const dir = mkdtempSync(path.join(baseDir, prefix));
		this.defer(() => rmSync(dir, { recursive: true, force: true }));
		return dir;
	}

	/** Sets/unsets env vars and restores exact prior state (distinguishing undefined vs ""). */
	env(vars: Record<string, string | undefined>): void {
		if (vars.TMPDIR !== undefined && scratchTmp(vars.TMPDIR) === "/tmp") throw new Error(`TMPDIR ${vars.TMPDIR} would put this test in the user's real scratch folders (/tmp/deckhand-scratch-<uid>)`);
		const saved: [string, string | undefined][] = Object.keys(vars).map((k) => [
			k,
			Object.prototype.hasOwnProperty.call(process.env, k) ? process.env[k] : undefined,
		]);
		for (const [k, v] of Object.entries(vars)) {
			if (v === undefined) delete process.env[k];
			else process.env[k] = v;
		}
		this.defer(() => {
			for (const [k, v] of saved.reverse()) {
				if (v === undefined) delete process.env[k];
				else process.env[k] = v;
			}
		});
	}

	/** Sets/deletes a Symbol slot on globalThis and restores exact prior state in LIFO order. */
	globalSym(sym: symbol, value: unknown): void {
		const g = globalThis as Record<symbol, unknown>;
		const had = Object.prototype.hasOwnProperty.call(g, sym);
		const prev = g[sym];
		if (value === undefined) delete g[sym];
		else g[sym] = value;
		this.defer(() => {
			if (!had) delete g[sym];
			else g[sym] = prev;
		});
	}

	/** Clears Deckhand's in-memory env cache now and again when the scope closes. */
	deckhandEnv(vars: Record<string, string | undefined>, clearAll = false): void {
		const keys = Object.keys(vars);
		const forget = () => {
			if (clearAll) forgetDeckhandEnv();
			forgetDeckhandEnv(keys);
		};
		forget();
		this.defer(forget);
		this.env(vars);
	}

	/** Registers a net.Server (and optional socket set) for teardown. */
	server(srv: net.Server, conns?: Set<net.Socket>): void {
		this.defer(() => {
			if (conns) for (const c of conns) c.destroy();
			srv.close();
		});
	}

	/** Ensures a detached child process group is killed on teardown if still alive. */
	pgid(pid: number): void {
		this.defer(() => {
			try {
				process.kill(-pid, "SIGKILL");
			} catch {
				// already exited
			}
		});
	}

	closeSync(): void {
		const errors: unknown[] = [];
		while (this.cleanups.length > 0) {
			const fn = this.cleanups.pop()!;
			try {
				const r = fn();
				if (r && typeof (r as PromiseLike<void>).then === "function") {
					throw new Error("async cleanup registered in synchronous scope");
				}
			} catch (err) {
				errors.push(err);
			}
		}
		if (errors.length === 1) throw errors[0];
		if (errors.length > 1) throw new AggregateError(errors, `${errors.length} scope cleanups failed`);
	}

	async close(): Promise<void> {
		const errors: unknown[] = [];
		while (this.cleanups.length > 0) {
			const fn = this.cleanups.pop()!;
			try {
				await fn();
			} catch (err) {
				errors.push(err);
			}
		}
		if (errors.length === 1) throw errors[0];
		if (errors.length > 1) throw new AggregateError(errors, `${errors.length} scope cleanups failed`);
	}
}

export async function withScope<T>(fn: (s: Scope) => T | Promise<T>): Promise<T> {
	const s = new Scope();
	let hasPrimary = false;
	try {
		return await fn(s);
	} catch (err) {
		hasPrimary = true;
		throw err;
	} finally {
		if (hasPrimary) {
			try {
				await s.close();
			} catch {
				// preserve primary test failure while still having executed all LIFO cleanups
			}
		} else {
			await s.close();
		}
	}
}

export function withScopeSync<T>(fn: (s: Scope) => T): T {
	const s = new Scope();
	let hasPrimary = false;
	try {
		return fn(s);
	} catch (err) {
		hasPrimary = true;
		throw err;
	} finally {
		if (hasPrimary) {
			try {
				s.closeSync();
			} catch {
				// preserve primary test failure while still having executed all LIFO cleanups
			}
		} else {
			s.closeSync();
		}
	}
}

/** Bounded polling helper — replaces hardcoded short sleeps for async socket/file/process effects. */
export async function waitUntil<T>(
	pred: () => T | Promise<T>,
	opts: { timeoutMs?: number; intervalMs?: number; label?: string } = {},
): Promise<NonNullable<T>> {
	const timeoutMs = opts.timeoutMs ?? 4000;
	const intervalMs = opts.intervalMs ?? 10;
	const deadline = Date.now() + timeoutMs;
	let last: T | undefined;
	while (true) {
		last = await pred();
		if (last) return last as NonNullable<T>;
		if (Date.now() >= deadline) {
			assert.fail(`timed out after ${timeoutMs}ms waiting for ${opts.label ?? "condition"}`);
		}
		await new Promise((r) => setTimeout(r, intervalMs));
	}
}

/** Paired `sometimes` reachability witness tracker: fails if any required branch was never hit. */
export function witnesses<T extends string>(required: readonly T[]) {
	const counts = new Map<T, number>(required.map((k) => [k, 0]));
	return {
		hit(id: T): void {
			if (!counts.has(id)) throw new Error(`unknown witness id: ${id}`);
			counts.set(id, counts.get(id)! + 1);
		},
		count(id: T): number {
			return counts.get(id) ?? 0;
		},
		assertAllHit(context = "suite"): void {
			const missed = required.filter((k) => (counts.get(k) ?? 0) === 0);
			assert.deepEqual(missed, [], `${context}: unreached witness branches: ${missed.join(", ")}`);
		},
	};
}

/** Asserts every item appears in `list` (`indexOf >= 0`) and in strict ascending order. */
export function assertOrdered(list: readonly string[], ...items: string[]): void {
	let prev = -1;
	for (const item of items) {
		const idx = list.indexOf(item);
		assert.ok(idx >= 0, `expected "${item}" in [${list.join(" -> ")}]`);
		assert.ok(idx > prev, `expected "${item}" (at ${idx}) after index ${prev} in [${list.join(" -> ")}]`);
		prev = idx;
	}
}

/** Asserts every substring appears in `text` (`indexOf >= 0`) and in strict ascending order. */
export function assertSubstringsOrdered(text: string, ...parts: string[]): void {
	let prev = -1;
	for (const part of parts) {
		const idx = text.indexOf(part);
		assert.ok(idx >= 0, `expected substring ${JSON.stringify(part)} in text`);
		assert.ok(idx > prev, `expected ${JSON.stringify(part)} (at ${idx}) after index ${prev}`);
		prev = idx;
	}
}

export function putFile(file: string, text: string): string {
	mkdirSync(path.dirname(file), { recursive: true });
	writeFileSync(file, text);
	return file;
}

export function fakeTimers() {
	let nextId = 1;
	const entries: { id: number; fn: () => void; ms: number; cleared: boolean; fired: boolean }[] = [];
	const setTimer = ((fn: () => void, ms: number) => {
		const e = { id: nextId++, fn, ms, cleared: false, fired: false };
		entries.push(e);
		return { id: e.id, unref() { return this; } } as unknown as NodeJS.Timeout;
	}) as unknown as typeof setTimeout;
	const clearTimer = ((t: any) => {
		const e = entries.find((x) => x.id === t?.id);
		if (e) e.cleared = true;
	}) as unknown as typeof clearTimeout;
	const pending = () => entries.filter((e) => !e.cleared && !e.fired);
	const fireAll = () => {
		for (const e of pending()) {
			if (e.cleared || e.fired) continue;
			e.fired = true;
			e.fn();
		}
	};
	const fireMatching = (ms: number) => {
		for (const e of pending().filter((x) => x.ms === ms)) {
			if (e.cleared || e.fired) continue;
			e.fired = true;
			e.fn();
		}
	};
	return { entries, setTimer, clearTimer, pending, fireAll, fireMatching };
}

/** Lightweight multi-extension fake pi with pi 1.8 agent_settled deferred-send semantics. */
export function createFakePi(opts: { sessionId?: string; hasUI?: boolean } = {}) {
	const tools = new Map<string, { owner: string; tool: any; file: string }>();
	const commands: { name: string; owner: string; cmd: any; file: string }[] = [];
	const handlers = new Map<string, any[]>();
	const listeners = new Map<string, ((x: any) => void)[]>();
	const emitted: [string, any][] = [];
	const sent: any[] = [];
	const asked: string[] = [];
	const widgets = new Map<string, unknown>();
	const statuses = new Map<string, unknown>();
	const branch: any[] = [];
	const renderers = new Map<string, any>();
	const notices: string[] = [];
	let streaming = false;
	let settling = false;
	let idleOverride: boolean | undefined;
	let percent = 0;
	const deferredSettled: (() => void)[] = [];

	const events = {
		on: (e: string, f: any) => {
			listeners.set(e, [...(listeners.get(e) ?? []), f]);
			return () => listeners.set(e, (listeners.get(e) ?? []).filter((g) => g !== f));
		},
		emit: (e: string, x: any) => {
			emitted.push([e, x]);
			for (const f of [...(listeners.get(e) ?? [])]) f(x);
		},
	};
	const recordSend = (m: any, o: any, deferredFromSettle = false) => {
		sent.push({ ...m, options: o, ...(deferredFromSettle ? { deferredFromSettle: true } : {}) });
		branch.push({ type: "custom_message", customType: m.customType });
	};
	const api = (owner = "deckhand", file = `/${owner}/extension.ts`): any => ({
		registerTool: (t: any) => void (tools.has(t.name) || tools.set(t.name, { owner, tool: t, file })),
		getAllTools: () => [...tools].map(([name, t]) => ({ name, sourceInfo: { path: t.file } })),
		registerCommand: (name: string, cmd: any) => commands.push({ name, owner, cmd, file }),
		getCommands: () => {
			const n = (name: string) => commands.filter((c) => c.name === name).length;
			const seen = new Map<string, number>();
			return commands.map((c) => {
				const k = (seen.get(c.name) ?? 0) + 1;
				seen.set(c.name, k);
				return { name: n(c.name) > 1 ? `${c.name}:${k}` : c.name, source: "extension", owner: c.owner, sourceInfo: { path: c.file } };
			});
		},
		on: (e: string, f: any) => handlers.set(e, [...(handlers.get(e) ?? []), f]),
		events,
		sendMessage: (m: any, o: any) => {
			if (settling && o?.triggerTurn) {
				deferredSettled.push(() => recordSend(m, o, true));
				return;
			}
			recordSend(m, o);
		},
		sendUserMessage: () => {},
		registerMessageRenderer: (type: string, r: any) => void renderers.set(type, r),
	});
	const ui = {
		confirm: async (_t: string, m: string) => (asked.push(m), true),
		notify: (m: string) => void notices.push(m),
		setWidget: (k: string, w: unknown) => void widgets.set(k, w),
		setStatus: (k: string, v: unknown) => void statuses.set(k, v),
		select: async () => undefined,
	};
	const hasUI = opts.hasUI ?? true;
	const ctx: any = {
		mode: hasUI ? "tui" : "print",
		cwd: os.tmpdir(),
		hasUI,
		ui,
		isIdle: () => (idleOverride !== undefined ? idleOverride : !streaming),
		hasPendingMessages: () => false,
		getContextUsage: () => ({ percent }),
		sessionManager: {
			getBranch: () => branch,
			getSessionFile: () => "",
			...(opts.sessionId ? { getSessionId: () => opts.sessionId } : {}),
		},
	};
	const fire = async (e: string, ev: any = {}, ctxOverride?: any) => {
		if (e === "agent_start") streaming = true;
		if (e === "agent_settled") {
			streaming = false;
			settling = true;
		}
		if (e === "session_shutdown") {
			streaming = false;
			settling = false;
			deferredSettled.length = 0;
		}
		const out: any[] = [];
		try {
			for (const f of handlers.get(e) ?? []) out.push(await f(ev, ctxOverride ?? ctx));
		} finally {
			if (e === "agent_settled") {
				settling = false;
				for (const action of deferredSettled.splice(0)) action();
			}
		}
		return out;
	};
	return {
		api,
		notices,
		tools,
		commands,
		emitted,
		sent,
		asked,
		widgets,
		statuses,
		branch,
		renderers,
		events,
		fire,
		ctx,
		setPercent: (p: number) => void (percent = p),
		setIdle: (v: boolean | undefined) => void (idleOverride = v),
	};
}
