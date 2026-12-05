// Deckhand's optional pi extensions (guardrails, shell, notes; extensions.json `required: false`) and
// Atlas's desk skill: what each does in a fake pi, and how each steps back next to pi-kit's copy.
// With PI_KIT_DIR set to a pi-kit checkout, the overlap tests load pi-kit's own (unmodified)
// extensions next to ours; without it they are skipped.
// node --test test/optional.test.ts (Node 22.18+ strips the types; never runs pi).
import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { registerHooks } from "node:module";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { CAPS_CLAIM, CAPS_QUERY, commandPaths, GUARDRAILS_CAP, NOTES_CAP } from "../lib/claims.ts";
import { isKitGuardrails } from "../lib/guardrails.ts";
import { blockers, MODE_EVENT, PANELS_EVENT, SHELL_ROWS_EVENT, shellRows } from "../lib/protocol.ts";

// every temp folder this file makes goes in one of its own, removed when its tests end (they were
// left in $TMPDIR)
const TMP_ROOT = mkdtempSync(path.join(os.tmpdir(), "deckhand-test-"));
process.on("exit", () => rmSync(TMP_ROOT, { recursive: true, force: true }));

// pi supplies these packages to extensions; here, stubs (only what the shell's code touches)
const piTuiStub = [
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
].join("\n");
const stubs: Record<string, string> = {
	typebox: "export const Type = new Proxy({}, { get: () => (...a) => ({}) });",
	"@earendil-works/pi-tui": piTuiStub,
};
registerHooks({ resolve: (spec, ctx, next) => (spec in stubs ? { url: `data:text/javascript,${encodeURIComponent(stubs[spec])}`, shortCircuit: true } : next(spec, ctx)) });

const HERE = path.dirname(new URL(import.meta.url).pathname);
const ROOT = path.join(HERE, "..");
const KIT = process.env.PI_KIT_DIR ? path.join(process.env.PI_KIT_DIR, "extensions") : "";
const noKit = !KIT || !existsSync(path.join(KIT, "guardrails/index.ts")) ? "PI_KIT_DIR (a pi-kit checkout) not set" : false;

/**
 * A fake pi that keeps pi's run-time rules for several extensions in one process: the first
 * extension that registers a tool name has it (getAllTools); every copy of a command is kept and
 * named `name:1`, `name:2` when there are several (getCommands, as pi's resolveRegisteredCommands);
 * every handler of every extension runs. pi's start-up check (two extensions that register one tool
 * name while loading stop pi) is test/pi-rules.ts's, in test/conflicts.test.ts.
 */
function fakePi() {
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
	const events = {
		on: (e: string, f: any) => (listeners.set(e, [...(listeners.get(e) ?? []), f]), () => listeners.set(e, (listeners.get(e) ?? []).filter((g) => g !== f))),
		emit: (e: string, x: any) => {
			emitted.push([e, x]);
			for (const f of listeners.get(e) ?? []) f(x);
		},
	};
	const notices: string[] = [];
	let streaming = false;
	let settling = false;
	let idleOverride: boolean | undefined;
	const deferredSettled: (() => void)[] = [];
	const recordSend = (m: any, o: any, deferredFromSettle = false) => {
		sent.push({ ...m, options: o, ...(deferredFromSettle ? { deferredFromSettle: true } : {}) });
		branch.push({ type: "custom_message", customType: m.customType });
	};
	const api = (owner: string, file = `/${owner}/extension.ts`): any => ({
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
			// Model pi 1.8.0's _emitAgentSettled: triggering sends inside agent_settled defer into a new run,
			// while triggerTurn:false appends synchronously (agent-session.js:757-776, 2006-2029).
			if (settling && o?.triggerTurn) {
				deferredSettled.push(() => recordSend(m, o, true));
				return;
			}
			recordSend(m, o);
		},
		sendUserMessage: () => {},
		registerMessageRenderer: (type: string, r: any) => void renderers.set(type, r),
	});
	let percent = 0;
	const ui = {
		confirm: async (_t: string, m: string) => (asked.push(m), true),
		notify: (m: string) => void notices.push(m),
		setWidget: (k: string, w: unknown) => void widgets.set(k, w),
		setStatus: (k: string, v: unknown) => void statuses.set(k, v),
		select: async () => undefined,
	};
	const ctx: any = {
		mode: "tui",
		cwd: os.tmpdir(),
		hasUI: true,
		ui,
		isIdle: () => (idleOverride !== undefined ? idleOverride : !streaming),
		hasPendingMessages: () => false,
		getContextUsage: () => ({ percent }),
		sessionManager: { getBranch: () => branch },
	};
	const fire = async (e: string, ev: any = {}) => {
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
			for (const f of handlers.get(e) ?? []) out.push(await f(ev, ctx));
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

/** Runs `f` with these environment variables set (undefined: unset), then puts them back. */
async function withEnv<T>(env: Record<string, string | undefined>, f: () => T | Promise<T>): Promise<T> {
	const saved = Object.fromEntries(Object.keys(env).map((k) => [k, process.env[k]]));
	for (const [k, v] of Object.entries(env)) v === undefined ? delete process.env[k] : (process.env[k] = v);
	try {
		return await f();
	} finally {
		for (const [k, v] of Object.entries(saved)) v === undefined ? delete process.env[k] : (process.env[k] = v);
	}
}

/** A pi agent dir whose guardrails config asks before a force push (both copies read this file). */
function askConfig(): string {
	const dir = mkdtempSync(path.join(TMP_ROOT, "deckhand-optional-"));
	mkdirSync(path.join(dir, "extensions/guardrails"), { recursive: true });
	writeFileSync(path.join(dir, "extensions/guardrails/config.json"), '{"enable": {"force-push": "ask"}}');
	return dir;
}
const forcePush = { toolName: "bash", input: { command: "git push --force origin x" } };

// ---- the manifest and the skill ----

test("manifest: guardrails, shell, notes, agents, model-rules, memory and action-items are optional, with their defaults and a one-line description; each folder exists", () => {
	const m = JSON.parse(readFileSync(path.join(ROOT, "extensions.json"), "utf8"));
	const opt = m.extensions.filter((e: any) => !e.required);
	assert.deepEqual(opt.map((e: any) => [e.name, e.default]), [["guardrails", true], ["shell", true], ["notes", false], ["agents", true], ["model-rules", true], ["memory", true], ["action-items", true]]);
	for (const e of m.extensions) assert.ok(existsSync(path.join(ROOT, "extensions", e.name, "index.ts")), e.name);
	for (const e of opt) assert.ok(typeof e.does === "string" && e.does && !e.does.includes("\n") && e.does.length <= 120, `${e.name}: one line for Settings`);
});

test("Atlas's skill: deckhand-desk (pi keeps the first skill of a name and --skill paths come last, so it cannot share pi-kit's `desk`); Deckhand's names, no env variable names", () => {
	assert.ok(!existsSync(path.join(ROOT, "skills/desk")), "no skill named like pi-kit's");
	const text = readFileSync(path.join(ROOT, "skills/deckhand-desk/SKILL.md"), "utf8");
	assert.match(text, /^---\nname: deckhand-desk\ndescription: How Deckhand works/);
	assert.doesNotMatch(text, /pi-desk|PI_DESK|DECKHAND_[A-Z]/);
	assert.doesNotMatch(text, /\bHome agent\b/);
});

// ---- guardrails ----

async function guardrailsIn(f: ReturnType<typeof fakePi>, owner = "deckhand") {
	const { default: load } = await import(`../extensions/guardrails/index.ts?${Math.random()}`);
	load(f.api(owner, path.join(ROOT, "extensions/guardrails/index.ts")));
}

/** A folder laid out like pi-kit's guardrails (index.ts next to core.ts); its index.ts path. */
function kitLike(): string {
	const dir = path.join(mkdtempSync(path.join(TMP_ROOT, "deckhand-kitlike-")), "extensions/guardrails");
	mkdirSync(dir, { recursive: true });
	for (const f of ["index.ts", "core.ts", "readonly.ts"]) writeFileSync(path.join(dir, f), "export default () => {};\n");
	return path.join(dir, "index.ts");
}

test("guardrails: PI_KIT_READONLY=1 (Deckhand's read-only jobs) blocks edits, writes and mutating bash; without it they run", async () => {
	for (const [ro, blocked] of [["1", true], [undefined, false]] as const) {
		const f = fakePi();
		await withEnv({ PI_KIT_READONLY: ro, PI_CODING_AGENT_DIR: askConfig() }, async () => {
			await guardrailsIn(f);
			await f.fire("session_start");
			for (const ev of [{ toolName: "edit", input: {} }, { toolName: "write", input: {} }, { toolName: "bash", input: { command: "rm -rf x" } }]) {
				const [r] = await f.fire("tool_call", ev);
				assert.equal(!!r?.block, blocked, `${ro} ${ev.toolName}`);
			}
		});
	}
});

test("guardrails: alone it asks once for a rule's command and redacts secrets in tool output", async () => {
	const f = fakePi();
	await withEnv({ PI_KIT_READONLY: undefined, PI_CODING_AGENT_DIR: askConfig() }, async () => {
		await guardrailsIn(f);
		await f.fire("session_start");
		assert.deepEqual(f.emitted.find(([e]) => e === CAPS_QUERY)?.[1], { from: "deckhand", capabilities: [GUARDRAILS_CAP] });
		await f.fire("tool_call", forcePush);
		assert.equal(f.asked.length, 1);
		const [r] = await f.fire("tool_result", { toolName: "bash", input: {}, content: [{ type: "text", text: "token=abcdefghijklmnop1234" }] });
		assert.equal(r.content[0].text, "token=[REDACTED]");
	});
});

test("guardrails: steps back for an extension that claims guardrails, and for another /guardrails (pi-kit's makes no claim)", async () => {
	await withEnv({ PI_KIT_READONLY: "1", PI_CODING_AGENT_DIR: askConfig() }, async () => {
		// a claim, answering the query
		const a = fakePi();
		a.events.on(CAPS_QUERY, (q: any) => q.capabilities.includes(GUARDRAILS_CAP) && a.events.emit(CAPS_CLAIM, { capability: GUARDRAILS_CAP, owner: "other", version: "1" }));
		await guardrailsIn(a);
		await a.fire("session_start");
		assert.deepEqual(await a.fire("tool_call", forcePush), [undefined]);
		assert.deepEqual(await a.fire("tool_call", { toolName: "edit", input: {} }), [undefined], "its read-only blocking is the other's too");
		assert.deepEqual(await a.fire("tool_result", { toolName: "bash", input: {}, content: [{ type: "text", text: "token=abcdefghijklmnop1234" }] }), [undefined]);
		assert.equal(a.asked.length, 0);
		// pi-kit's /guardrails (its entry file, next to its core.ts): ours steps back, and says so once
		const b = fakePi();
		await guardrailsIn(b);
		b.api("pi-kit", kitLike()).registerCommand("guardrails", { handler: async () => {} });
		await b.fire("session_start");
		assert.deepEqual(await b.fire("tool_call", forcePush), [undefined]);
		assert.equal(b.asked.length, 0);
		assert.equal(b.notices.filter((n) => /Deckhand's guardrails stepped back/.test(n)).length, 1, b.notices.join("\n"));
		await b.fire("session_start");
		assert.equal(b.notices.filter((n) => /stepped back/.test(n)).length, 1, "once");
	});
});

test("guardrails: another extension's /guardrails (not pi-kit's entry files) does not turn ours off", async () => {
	await withEnv({ PI_KIT_READONLY: undefined, PI_CODING_AGENT_DIR: askConfig() }, async () => {
		for (const file of ["/somewhere/else/guardrails/index.ts", "/x/my-rails.ts", path.join(ROOT, "extensions/guardrails/index.ts")]) {
			const f = fakePi();
			await guardrailsIn(f);
			f.api("other", file).registerCommand("guardrails", { handler: async () => {} });
			await f.fire("session_start");
			await f.fire("tool_call", forcePush);
			assert.equal(f.asked.length, 1, `still on next to ${file}`);
			assert.equal(f.notices.filter((n) => /stepped back/.test(n)).length, 0);
		}
	});
});

test("guardrails: a write or edit that would put this session's [REDACTED] marker into a file is blocked (the real value would be lost)", async () => {
	await withEnv({ PI_KIT_READONLY: undefined, PI_CODING_AGENT_DIR: askConfig() }, async () => {
		const f = fakePi();
		await guardrailsIn(f);
		await f.fire("session_start");
		const write = { toolName: "write", input: { path: "/w/.env.local", content: "A=1\nKEY=sk-[REDACTED]\n" } };
		const edit = { toolName: "edit", input: { path: "/w/cfg.ts", edits: [{ oldText: "x", newText: "const k = '[REDACTED]'" }] } };
		assert.deepEqual(await f.fire("tool_call", write), [undefined], "nothing redacted yet: a literal [REDACTED] is the model's own");
		const [r] = await f.fire("tool_result", { toolName: "read", input: { path: "/w/cfg.ts" }, content: [{ type: "text", text: "const k = 'sk-ant-abcdefghijklmnopqrstuvwxyz'" }] });
		assert.match(r.content[0].text, /\[REDACTED\]/);
		for (const ev of [write, edit]) {
			const [b] = await f.fire("tool_call", ev);
			assert.equal(b?.block, true, ev.toolName);
			assert.match(b.reason, /\[REDACTED\].*real value/s);
		}
		assert.deepEqual(await f.fire("tool_call", { toolName: "write", input: { path: "/w/a.txt", content: "plain" } }), [undefined]);
	});
});

test("isKitGuardrails: pi-kit's guardrails entry files only (index.ts or readonly.ts next to its core.ts)", () => {
	const kit = kitLike();
	assert.equal(isKitGuardrails(kit), true);
	assert.equal(isKitGuardrails(path.join(path.dirname(kit), "readonly.ts")), true);
	assert.equal(isKitGuardrails(path.join(ROOT, "extensions/guardrails/index.ts")), false, "ours");
	assert.equal(isKitGuardrails("/nope/extensions/guardrails/index.ts"), false, "no core.ts beside it");
	assert.equal(isKitGuardrails(undefined), false);
});

test("commandPaths: the source file of each copy of a command (pi's name, name:1, name:2), not a prefix", () => {
	const pi = (names: string[]) => ({ getCommands: () => names.map((name, i) => ({ name, source: "extension", sourceInfo: { path: `/e${i}.ts` } })) });
	assert.deepEqual(commandPaths(pi(["guardrails"]), "guardrails"), ["/e0.ts"]);
	assert.deepEqual(commandPaths(pi(["guardrails:1", "guardrails:2"]), "guardrails"), ["/e0.ts", "/e1.ts"]);
	assert.deepEqual(commandPaths(pi(["guardrails-plus", "guardrails:x"]), "guardrails"), []);
	assert.deepEqual(commandPaths({ getCommands: () => { throw new Error("not initialized"); } }, "guardrails"), []);
	assert.deepEqual(commandPaths({}, "guardrails"), []);
});

// ---- shell ----

async function shellIn(f: ReturnType<typeof fakePi>, owner = "deckhand", opts?: any) {
	const { default: load } = await import(`../extensions/shell/index.ts?${Math.random()}`);
	load(f.api(owner), opts);
}

function fakeTimers() {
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
			e.fired = true;
			e.fn();
		}
	};
	const fireMatching = (ms: number) => {
		for (const e of pending().filter((x) => x.ms === ms)) {
			e.fired = true;
			e.fn();
		}
	};
	return { entries, setTimer, clearTimer, pending, fireAll, fireMatching };
}

async function waitFor(pred: () => boolean, timeoutMs = 5000, msg = "condition") {
	const until = Date.now() + timeoutMs;
	while (!pred() && Date.now() < until) await new Promise((r) => setTimeout(r, 15));
	assert.ok(pred(), `timed out waiting for ${msg}`);
}

test("shell: rows on kit:shell:rows become the Shells panel and the bridge's blockers; its widget steps aside while Deckhand draws panels", async () => {
	const f = fakePi();
	await withEnv({ PI_KIT_READONLY: undefined, DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t", PI_CODING_AGENT_DIR: askConfig() }, async () => {
		(await import("../extensions/panels/index.ts")).default(f.api("deckhand"));
		await shellIn(f, "deckhand", { fastExitMs: 0 });
		await f.fire("session_start");
		const exec = f.tools.get("bash_bg")!.tool.execute;
		await exec("1", { command: "sleep 5" }, undefined, undefined, f.ctx);
		const rows = f.emitted.filter(([e]) => e === SHELL_ROWS_EVENT).at(-1)![1];
		assert.equal(rows[0].id, "sh1");
		assert.deepEqual(blockers(rows, []), ["shell sh1: sleep 5"], "what the bridge reports, and Deckhand's reload waits for");
		assert.ok(f.widgets.get("deckhand-shell"), "its widget, before Deckhand draws panels");
		f.events.emit(MODE_EVENT, true);
		assert.equal(f.widgets.get("deckhand-shell"), undefined, "Deckhand's Shells panel instead");
		assert.equal(f.statuses.get("deckhand-shell"), undefined);
		const shells = f.emitted.filter(([e]) => e === PANELS_EVENT).at(-1)![1].find((p: any) => p.panel === "shells");
		assert.equal(shells.rows[0].text, "Shells");
		assert.match(shells.rows[1].text, /^sh1 /);
		await f.fire("session_shutdown");
	});
});

test("shell: a notice is one line in the transcript, and the agent still gets all of it", async () => {
	const { noticeSummary } = await import("../lib/shell.ts");
	assert.deepEqual(noticeSummary("Background shell sh1 exited with code 0 after 2s: `make`\nOutput: /tmp/x/sh1.log\nLast lines:\na\nb\n"), { head: "Background shell sh1 exited with code 0 after 2s: `make`", more: 4 });
	assert.deepEqual(noticeSummary("Wake-up wk1 after 1m: check the build"), { head: "Wake-up wk1 after 1m: check the build", more: 0 });
	assert.deepEqual(noticeSummary(""), { head: "", more: 0 });

	const f = fakePi();
	await withEnv({ PI_KIT_READONLY: undefined, DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t", PI_CODING_AGENT_DIR: askConfig() }, async () => {
		await shellIn(f, "deckhand", { fastExitMs: 0 });
		await f.fire("session_start");
		const render = f.renderers.get("deckhand-shell");
		assert.equal(typeof render, "function", "the shell registers a renderer for its notices");
		const exec = f.tools.get("bash_bg")!.tool.execute;
		await exec("c1", { command: "for i in 1 2 3 4 5 6 7 8 9 10 11 12; do echo line-$i; done" }, undefined, undefined, f.ctx);
		const until = Date.now() + 10_000;
		while (!f.sent.some((m) => m.customType === "deckhand-shell") && Date.now() < until) await new Promise((r) => setTimeout(r, 25));
		const notice = f.sent.find((m) => m.customType === "deckhand-shell");
		assert.ok(notice, "the exit notice was sent");
		// the agent's copy: the whole notice, with the output path and the last lines
		assert.match(notice.content, /^Background shell sh1 exited with code 0/);
		assert.match(notice.content, /\nOutput: /);
		assert.match(notice.content, /\nLast lines:\n(.*\n)*line-12/);
		// the transcript: one line, the first, and how many more there are
		const theme = { fg: (_c: string, t: string) => t };
		const opts = { expanded: false, outputPad: 1, keyHint: (_a: string, d: string) => `ctrl+o ${d}` };
		const shown = render(notice, opts, theme).render(100);
		assert.equal(shown.length, 1);
		assert.match(shown[0], /^ Background shell sh1 exited with code 0 after /);
		assert.match(shown[0], /\(\+12 lines, ctrl\+o to expand\)$/);
		assert.doesNotMatch(shown[0], /line-12|Output: /);
		// expanded: pi's own rendering of the full text
		assert.equal(render(notice, { ...opts, expanded: true }, theme), undefined);
		// a one-line notice has no hint; a narrow terminal keeps the hint whole when it fits and never exceeds width
		assert.deepEqual(render({ content: "Wake-up wk1 after 1m: check" }, opts, theme).render(100), [" Wake-up wk1 after 1m: check"]);
		assert.match(render(notice, opts, theme).render(60)[0], /\(\+12 lines, ctrl\+o to expand\)$/);
		const { visibleWidth } = await import("@earendil-works/pi-tui");
		const styledTheme = { fg: (_c: string, t: string) => `\x1b[2m${t}\x1b[0m` };
		const headCases = [
			notice,
			{ content: "Wake-up wk1 after 1m: check" },
			{ content: "Wide 日本語 テスト exited\nmore" },
			{ content: "Family 👩‍❤️‍👩 and 👨‍👩‍👧‍👦 exited\nmore" },
			{ content: "col1\tcol2\texited\nmore" },
			{ content: "\x1b]8;;https://example.com\x1b\\link text\x1b]8;;\x1b\\ exited\nmore" },
			{ content: "Devanagari नमस्ते and e\u0301 combining\nmore" },
			{ content: "\x1b[2Acursor up non-SGR notice\nmore" },
		];
		for (const msg of headCases) {
			for (const withKey of [true, false]) {
				const o = { expanded: false, outputPad: 1, ...(withKey ? { keyHint: opts.keyHint } : {}) };
				for (const w of [0, 1, 10, 20, 30, 80]) {
					const lines = render(msg, o, styledTheme).render(w);
					assert.equal(lines.length, 1);
					const vis = visibleWidth(lines[0]);
					assert.ok(vis <= w, `shell renderer at width ${w} (key=${withKey}): got visible width ${vis} for ${JSON.stringify(lines[0])}`);
				}
			}
		}
		await f.fire("session_shutdown");
	});
});

test("shell: not registered in read-only sessions", async () => {
	const f = fakePi();
	await withEnv({ PI_KIT_READONLY: "1" }, async () => {
		await shellIn(f);
		assert.equal(f.tools.size, 0);
	});
});

test("shell: fast-finishing bash_bg returns inline with no notice (exit 0, non-zero, signal, leftover, shell_list, monitor, eviction, slow, abort)", async () => {
	const env = { PI_KIT_READONLY: undefined, DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t", PI_CODING_AGENT_DIR: askConfig() };
	await withEnv(env, async () => {
		const f = fakePi();
		const ft = fakeTimers();
		await shellIn(f, "deckhand", { setTimer: ft.setTimer, clearTimer: ft.clearTimer });
		await f.fire("session_start");
		const bg = f.tools.get("bash_bg")!.tool.execute;
		const list = f.tools.get("shell_list")!.tool.execute;
		const mon = f.tools.get("monitor")!.tool.execute;
		const stop = f.tools.get("shell_stop")!.tool.execute;

		// 1. Fast exit 0: answered inline with status, duration, output path, last lines, redaction, and no-notice sentence
		const r1 = await bg("c1", { command: "echo alpha && echo password=supersecretvalue123" }, undefined, undefined, f.ctx);
		const t1 = r1.content[0].text;
		assert.match(t1, /^Background shell sh1 exited with code 0 after /);
		assert.match(t1, /\nOutput: .*sh1\.log/);
		assert.match(t1, /\nLast lines:\nalpha\npassword=\[REDACTED\]/);
		assert.ok(!t1.includes("supersecretvalue123"), "inline result redacts secrets");
		assert.match(t1, /already finished.*no .*notice/i);
		assert.equal(f.sent.length, 0, "no follow-up notice for fast-finishing command");
		// shell_list still sees it, monitor rejects it, SHELL_ROWS_EVENT removed it
		assert.match((await list("l1", {}, undefined, undefined, f.ctx)).content[0].text, /sh1\s+exit 0/);
		await assert.rejects(() => mon("m1", { id: "sh1" }, undefined, undefined, f.ctx), /No running task sh1/);
		assert.deepEqual([...f.emitted.filter(([e]) => e === SHELL_ROWS_EVENT).at(-1)![1]], []);

		// 2. Non-zero exit code during fast wait
		const r2 = await bg("c2", { command: "echo oops; exit 7" }, undefined, undefined, f.ctx);
		assert.match(r2.content[0].text, /^Background shell sh2 exited with code 7 after /);
		assert.match(r2.content[0].text, /oops/);
		assert.equal(f.sent.length, 0);

		// 3. Killed by signal during fast wait
		const r3 = await bg("c3", { command: "kill -TERM $$" }, undefined, undefined, f.ctx);
		assert.match(r3.content[0].text, /^Background shell sh3 killed by SIGTERM after /);
		assert.equal(f.sent.length, 0);

		// 4. Leftover process group warning during fast wait + sidebar row + shell_stop cleanup
		const r4 = await bg("c4", { command: "sleep 30 &" }, undefined, undefined, f.ctx);
		assert.match(r4.content[0].text, /^Background shell sh4 exited with code 0 after /);
		assert.match(r4.content[0].text, /still running in its group; shell_stop sh4 kills them\./);
		assert.equal(f.sent.length, 0);
		const rows4 = f.emitted.filter(([e]) => e === SHELL_ROWS_EVENT).at(-1)![1];
		assert.ok(rows4.some((r: any) => r.id === "sh4" && r.warn === true), "leftover warning row stays in sidebar");
		await stop("s4", { id: "sh4" }, undefined, undefined, f.ctx);

		// 5. Slow command: waits FAST_EXIT_MS (1000 ms via fake timer), then returns "Started ..." and sends notice on exit
		const p5 = bg("c5", { command: "sleep 0.15 && echo slow-done" }, undefined, undefined, f.ctx);
		await waitFor(() => ft.pending().some((t) => t.ms === 1000), 1000, "1000ms fast-exit timer");
		ft.fireMatching(1000);
		const r5 = await p5;
		assert.match(r5.content[0].text, /^Started sh5 \(pid \d+\)/);
		assert.match(r5.content[0].text, /A notice arrives when it exits\./);
		await waitFor(() => f.sent.some((m) => m.customType === "deckhand-shell" && /sh5/.test(m.content)), 5000, "slow exit notice");
		assert.match(f.sent.at(-1).content, /slow-done/);

		// 6. Abort signal during fast-exit wait returns promptly without killing the task; notice arrives on exit
		const ac = new AbortController();
		const p6 = bg("c6", { command: "sleep 0.15 && echo after-abort" }, ac.signal, undefined, f.ctx);
		await waitFor(() => ft.pending().some((t) => t.ms === 1000), 1000, "fast-exit timer before abort");
		ac.abort();
		const r6 = await p6;
		assert.match(r6.content[0].text, /^Started sh6 \(pid \d+\)/);
		await waitFor(() => f.sent.some((m) => m.customType === "deckhand-shell" && /sh6/.test(m.content)), 5000, "notice after abort");
		assert.match(f.sent.at(-1).content, /after-abort/);

		// 7. Eviction of finished tasks beyond KEEP_FINISHED (20) still works for inline-finished tasks
		for (let i = 0; i < 22; i++) {
			await bg(`ev-${i}`, { command: "true" }, undefined, undefined, f.ctx);
		}
		const listed = (await list("l2", {}, undefined, undefined, f.ctx)).content[0].text;
		assert.doesNotMatch(listed, /\bsh1\b/, "oldest finished task evicted past KEEP_FINISHED");
		assert.match(listed, /\bsh28\b/, "newest finished task kept");

		await f.fire("session_shutdown");
	});
});

test("shell: notices during a run coalesce into one combined message on agent_end, in order, with one-line summary", async () => {
	const env = { PI_KIT_READONLY: undefined, DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t", PI_CODING_AGENT_DIR: askConfig() };
	await withEnv(env, async () => {
		const f = fakePi();
		await shellIn(f, "deckhand", { fastExitMs: 0 });
		await f.fire("session_start");
		const bg = f.tools.get("bash_bg")!.tool.execute;
		const list = f.tools.get("shell_list")!.tool.execute;

		await f.fire("agent_start");
		await bg("1", { command: "echo first" }, undefined, undefined, f.ctx);
		await waitFor(() => f.emitted.filter(([e]) => e === SHELL_ROWS_EVENT).at(-1)![1].length === 0, 5000, "sh1 exit");
		await bg("2", { command: "echo second" }, undefined, undefined, f.ctx);
		await waitFor(() => f.emitted.filter(([e]) => e === SHELL_ROWS_EVENT).at(-1)![1].length === 0, 5000, "sh2 exit");
		await bg("3", { command: "echo third" }, undefined, undefined, f.ctx);
		await waitFor(() => f.emitted.filter(([e]) => e === SHELL_ROWS_EVENT).at(-1)![1].length === 0, 5000, "sh3 exit");
		// Sanity: all 3 finished while run is active
		const listed = (await list("l", {}, undefined, undefined, f.ctx)).content[0].text;
		assert.match(listed, /sh1\s+exit 0/);
		assert.match(listed, /sh2\s+exit 0/);
		assert.match(listed, /sh3\s+exit 0/);
		assert.equal(f.sent.length, 0, "notices are held during an active run");

		await f.fire("agent_end", { messages: [{ role: "assistant", stopReason: "stop" }] });
		assert.equal(f.sent.length, 1, "all 3 notices delivered as ONE combined message");
		const msg = f.sent[0];
		assert.equal(msg.customType, "deckhand-shell");
		assert.deepEqual(msg.options, { triggerTurn: true, deliverAs: "followUp" });
		assert.match(msg.content, /^3 background shells finished: sh1, sh2, sh3\n\n/);
		assert.ok(msg.content.indexOf("first") < msg.content.indexOf("second"));
		assert.ok(msg.content.indexOf("second") < msg.content.indexOf("third"));

		// One-line renderer shows the combined summary and never exceeds width
		const render = f.renderers.get("deckhand-shell");
		const theme = { fg: (_c: string, t: string) => t };
		const opts = { expanded: false, outputPad: 1, keyHint: (_a: string, d: string) => `ctrl+o ${d}` };
		const shown = render(msg, opts, theme).render(100);
		assert.equal(shown.length, 1);
		assert.match(shown[0], /^ 3 background shells finished: sh1, sh2, sh3 \(\+\d+ lines, ctrl\+o to expand\)$/);
		const { visibleWidth } = await import("@earendil-works/pi-tui");
		for (const w of [0, 1, 10, 20, 40, 80]) {
			const lines = render(msg, opts, theme).render(w);
			assert.equal(lines.length, 1);
			assert.ok(visibleWidth(lines[0]) <= w, `combined summary overflowed width ${w}`);
		}
		await f.fire("session_shutdown");
	});
});

test("shell: idle merge window merges rapid notices into one and never delays beyond mergeWindowMs", async () => {
	const env = { PI_KIT_READONLY: undefined, DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t", PI_CODING_AGENT_DIR: askConfig() };
	await withEnv(env, async () => {
		const f = fakePi();
		const ft = fakeTimers();
		await shellIn(f, "deckhand", { fastExitMs: 0, setTimer: ft.setTimer, clearTimer: ft.clearTimer });
		await f.fire("session_start");
		const bg = f.tools.get("bash_bg")!.tool.execute;

		// Keep a 3rd task running so busy() > 0 when sh1 and sh2 exit
		await bg("0", { command: "sleep 30" }, undefined, undefined, f.ctx);
		await bg("1", { command: "echo one" }, undefined, undefined, f.ctx);
		await waitFor(() => ft.pending().some((t) => t.ms === 250), 5000, "250ms merge timer after sh2 exit");
		assert.equal(f.sent.length, 0, "waiting inside short merge window");

		// Second exit arrives before the 250ms merge timer fires
		await bg("2", { command: "echo two" }, undefined, undefined, f.ctx);
		await waitFor(() => f.emitted.filter(([e]) => e === SHELL_ROWS_EVENT).at(-1)![1].length === 1, 5000, "sh3 exit");
		assert.equal(f.sent.length, 0);

		// Merge timer fires at 250ms -> ONE combined message with both sh2 and sh3
		ft.fireMatching(250);
		assert.equal(f.sent.length, 1);
		assert.match(f.sent[0].content, /^2 background shells finished: sh2, sh3/);
		assert.ok(f.sent[0].content.indexOf("one") < f.sent[0].content.indexOf("two"));

		await f.fire("session_shutdown");
	});
});

test("shell: invariants — shutdown/reload, /tree, /compact, abort (never starts a run), between agent_end and settle, and async send rejection", async () => {
	const env = { PI_KIT_READONLY: undefined, DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t", PI_CODING_AGENT_DIR: askConfig() };
	await withEnv(env, async () => {
		// 1. session_shutdown / reload flushes held notices with triggerTurn: false
		{
			const f = fakePi();
			const ft = fakeTimers();
			await shellIn(f, "deckhand", { fastExitMs: 0, setTimer: ft.setTimer, clearTimer: ft.clearTimer });
			await f.fire("session_start");
			const bg = f.tools.get("bash_bg")!.tool.execute;
			await bg("0", { command: "sleep 30" }, undefined, undefined, f.ctx);
			await bg("1", { command: "echo before-shutdown" }, undefined, undefined, f.ctx);
			await waitFor(() => ft.pending().some((t) => t.ms === 250), 5000, "held notice before shutdown");
			assert.equal(f.sent.length, 0);
			await f.fire("session_shutdown", { reason: "reload" });
			assert.equal(f.sent.length, 1, "held notice flushed on reload/shutdown");
			assert.equal(f.sent[0].options.triggerTurn, false, "shutdown flush must not trigger a new LLM turn");
			assert.match(f.sent[0].content, /before-shutdown/);
		}

		// 2. /tree and /compact: held while isIdle() is false; delivered on session_tree or poll once idle again
		{
			const f = fakePi();
			const ft = fakeTimers();
			await shellIn(f, "deckhand", { fastExitMs: 0, setTimer: ft.setTimer, clearTimer: ft.clearTimer });
			await f.fire("session_start");
			const bg = f.tools.get("bash_bg")!.tool.execute;
			f.setIdle(false);
			await f.fire("session_before_tree");
			await bg("1", { command: "echo during-tree" }, undefined, undefined, f.ctx);
			await waitFor(() => f.emitted.filter(([e]) => e === SHELL_ROWS_EVENT).at(-1)![1].length === 0, 5000, "exit during tree");
			assert.equal(f.sent.length, 0, "held while /tree is in progress");
			f.setIdle(true);
			await f.fire("session_tree");
			assert.equal(f.sent.length, 1, "delivered on session_tree");
			assert.equal(f.sent[0].options.triggerTurn, true);
			assert.match(f.sent[0].content, /during-tree/);

			// Manual /compact: isIdle() is still false during session_compact; poll delivers once idle returns
			f.setIdle(false);
			await bg("2", { command: "echo during-compact" }, undefined, undefined, f.ctx);
			await waitFor(() => f.emitted.filter(([e]) => e === SHELL_ROWS_EVENT).at(-1)![1].length === 0, 5000, "exit during compact");
			await f.fire("session_compact");
			assert.equal(f.sent.length, 1, "still held while compaction holds isIdle false");
			f.setIdle(true);
			ft.fireAll();
			assert.equal(f.sent.length, 2, "poll delivers once manual compaction finishes and session is idle");
			assert.equal(f.sent[1].options.triggerTurn, true);
			assert.match(f.sent[1].content, /during-compact/);
			await f.fire("session_shutdown");
		}

		// 3a. Aborted run: flushed on agent_settled with triggerTurn: false (no new run inside abort/Esc/quit)
		{
			const f = fakePi();
			const ft = fakeTimers();
			await shellIn(f, "deckhand", { fastExitMs: 0, setTimer: ft.setTimer, clearTimer: ft.clearTimer });
			await f.fire("session_start");
			const bg = f.tools.get("bash_bg")!.tool.execute;
			await f.fire("agent_start");
			assert.equal(f.ctx.isIdle(), false, "fakePi models isIdle() false during run");
			await bg("1", { command: "echo during-abort" }, undefined, undefined, f.ctx);
			await waitFor(() => f.emitted.filter(([e]) => e === SHELL_ROWS_EVENT).at(-1)![1].length === 0, 5000, "exit during aborted run");
			await f.fire("agent_end", { messages: [{ role: "assistant", stopReason: "aborted" }] });
			assert.equal(f.sent.length, 0, "not sent inside aborted agent_end");
			assert.equal(f.ctx.isIdle(), false, "still busy between agent_end and agent_settled");
			await f.fire("agent_settled", { aborted: true });
			assert.equal(f.sent.length, 1, "flushed once run settles");
			assert.equal(f.sent[0].options.triggerTurn, false, "aborted run must flush without starting a new run");
			assert.equal(f.sent[0].deferredFromSettle, undefined, "appended immediately during settle, not deferred");
			assert.match(f.sent[0].content, /during-abort/);
			await f.fire("session_shutdown");
		}

		// 3b. Notice arriving between aborted agent_end and agent_settled (both settle and poll-before-settle paths)
		{
			const f = fakePi();
			const ft = fakeTimers();
			await shellIn(f, "deckhand", { fastExitMs: 0, setTimer: ft.setTimer, clearTimer: ft.clearTimer });
			await f.fire("session_start");
			const bg = f.tools.get("bash_bg")!.tool.execute;
			await f.fire("agent_start");
			await f.fire("agent_end", { messages: [{ role: "assistant", stopReason: "aborted" }] });
			// Notice arrives between agent_end and agent_settled (isIdle still false)
			await bg("1", { command: "echo between-aborted" }, undefined, undefined, f.ctx);
			await waitFor(() => f.emitted.filter(([e]) => e === SHELL_ROWS_EVENT).at(-1)![1].length === 0, 5000, "exit between aborted end and settle");
			assert.equal(f.sent.length, 0, "held while still settling");
			await f.fire("agent_settled", { aborted: true });
			assert.equal(f.sent.length, 1);
			assert.equal(f.sent[0].options.triggerTurn, false, "between-aborted-end notice also uses triggerTurn: false");
			assert.match(f.sent[0].content, /between-aborted/);

			// Poll firing after _isAgentRunActive flips false while another extension's agent_settled awaits
			await f.fire("agent_start");
			await bg("2", { command: "echo poll-aborted" }, undefined, undefined, f.ctx);
			await waitFor(() => f.emitted.filter(([e]) => e === SHELL_ROWS_EVENT).at(-1)![1].length === 0, 5000, "exit during 2nd aborted run");
			await f.fire("agent_end", { messages: [{ role: "assistant", stopReason: "aborted" }] });
			f.setIdle(true); // _isAgentRunActive just turned false before our agent_settled handler runs
			ft.fireAll();
			assert.equal(f.sent.length, 2, "poll flushed after run went inactive");
			assert.equal(f.sent[1].options.triggerTurn, false, "poll path after abort must also use triggerTurn: false");
			assert.match(f.sent[1].content, /poll-aborted/);
			f.setIdle(undefined);
			await f.fire("agent_settled", { aborted: true });
			await f.fire("session_shutdown");
		}

		// 3c. Notice arriving between NORMAL agent_end and agent_settled still wakes the agent (deferred settle run)
		{
			const f = fakePi();
			const ft = fakeTimers();
			await shellIn(f, "deckhand", { fastExitMs: 0, setTimer: ft.setTimer, clearTimer: ft.clearTimer });
			await f.fire("session_start");
			const bg = f.tools.get("bash_bg")!.tool.execute;
			await f.fire("agent_start");
			await f.fire("agent_end", { messages: [{ role: "assistant", stopReason: "stop" }] });
			assert.equal(f.ctx.isIdle(), false, "busy between normal agent_end and agent_settled");
			await bg("1", { command: "echo between-normal" }, undefined, undefined, f.ctx);
			await waitFor(() => f.emitted.filter(([e]) => e === SHELL_ROWS_EVENT).at(-1)![1].length === 0, 5000, "exit between normal end and settle");
			assert.equal(f.sent.length, 0);
			await f.fire("agent_settled", { aborted: false });
			assert.equal(f.sent.length, 1);
			assert.deepEqual(f.sent[0].options, { triggerTurn: true, deliverAs: "followUp" });
			assert.equal(f.sent[0].deferredFromSettle, true, "wakes via deferred agent_settled run");
			assert.match(f.sent[0].content, /between-normal/);
			await f.fire("session_shutdown");
		}

		// 4. Async rejection from sendMessage puts the batch back once and keeps sent consistent for the next flush
		{
			const f = fakePi();
			let shouldReject = true;
			const origApi = f.api("deckhand");
			const wrappedApi = {
				...origApi,
				sendMessage: (m: any, o: any) => {
					if (shouldReject) return Promise.reject(new Error("async send failure"));
					return origApi.sendMessage(m, o);
				},
			};
			const { default: load } = await import(`../extensions/shell/index.ts?${Math.random()}`);
			load(wrappedApi, { fastExitMs: 0 });
			await f.fire("session_start");
			const bg = f.tools.get("bash_bg")!.tool.execute;

			await bg("1", { command: "echo first-reject" }, undefined, undefined, f.ctx);
			await waitFor(() => f.emitted.filter(([e]) => e === SHELL_ROWS_EVENT).at(-1)![1].length === 0, 5000, "sh1 exit");
			await new Promise((r) => setTimeout(r, 10)); // let rejected promise settle
			assert.equal(f.sent.length, 0);

			shouldReject = false;
			await bg("2", { command: "echo second-ok" }, undefined, undefined, f.ctx);
			await waitFor(() => f.sent.length === 1, 5000, "combined delivery after async rejection");
			assert.match(f.sent[0].content, /^2 background shells finished: sh1, sh2/);
			assert.ok(f.sent[0].content.indexOf("first-reject") < f.sent[0].content.indexOf("second-ok"));
			await f.fire("session_shutdown");
		}
	});
});

test("shell: headless wake (subagent child), monitor cadence, and wake_later timer stay intact", async () => {
	const { BATCH_MS, POLL_MS } = await import("../extensions/shell/index.ts");
	assert.equal(POLL_MS, 250);
	assert.equal(BATCH_MS, 1000);
	const env = { PI_KIT_READONLY: undefined, PI_SUBAGENT_CHILD: "1", DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t", PI_CODING_AGENT_DIR: askConfig() };
	await withEnv(env, async () => {
		// 1. Headless / subagent child: agent_end waits via wake and unblocks immediately when last task exits
		const f = fakePi();
		f.ctx.hasUI = false;
		f.ctx.mode = "print";
		await shellIn(f, "deckhand", { fastExitMs: 0, pollMs: 30, batchMs: 120 });
		await f.fire("session_start");
		assert.ok(f.tools.has("bash_bg"), "registered in subagent child");
		const bg = f.tools.get("bash_bg")!.tool.execute;
		await f.fire("agent_start");
		await bg("1", { command: "sleep 0.05 && echo headless-done" }, undefined, undefined, f.ctx);
		const t0 = Date.now();
		await f.fire("agent_end", { messages: [{ role: "assistant", stopReason: "stop" }] });
		assert.ok(Date.now() - t0 < 2000, "headless agent_end unblocked promptly via wake");
		assert.equal(f.sent.length, 1);
		assert.match(f.sent[0].content, /headless-done/);

		// 2. monitor keeps its batch cadence (default 1 s, scaled to 120 ms here) and includes Output: <path> as its last line
		const mon = f.tools.get("monitor")!.tool.execute;
		const stop = f.tools.get("shell_stop")!.tool.execute;
		await f.fire("agent_settled", { aborted: false });
		f.ctx.hasUI = true;
		await mon("m1", { command: "echo HIT-1; echo HIT-2; sleep 5", pattern: "HIT-" }, undefined, undefined, f.ctx);
		const mt0 = Date.now();
		await waitFor(() => f.sent.length >= 2, 4000, "monitor batch notice");
		const elapsed = Date.now() - mt0;
		assert.ok(elapsed >= 80 && elapsed < 1500, `monitor batch cadence ~120ms (got ${elapsed}ms)`);
		assert.match(f.sent[1].content, /Monitor sh2: 2 new matching lines/);
		assert.match(f.sent[1].content, /\nOutput: .*sh2\.log$/);
		await stop("st", { id: "sh2" }, undefined, undefined, f.ctx);

		// 3. wake_later fires on time and delivers immediately when idle with no other tasks
		const ft = fakeTimers();
		const g = fakePi();
		await shellIn(g, "deckhand", { setTimer: ft.setTimer, clearTimer: ft.clearTimer });
		await g.fire("session_start");
		const wl = g.tools.get("wake_later")!.tool.execute;
		await wl("w1", { seconds: 60, prompt: "check build" }, undefined, undefined, g.ctx);
		const wakeTimer = ft.pending().find((t) => t.ms === 60_000);
		assert.ok(wakeTimer, "wake_later schedules exact 60s timer");
		ft.fireMatching(60_000);
		assert.equal(g.sent.length, 1, "wake_later delivers immediately when it fires");
		assert.match(g.sent[0].content, /^Wake-up wk1 after 1m00s: check build$/);

		await f.fire("session_shutdown");
		await g.fire("session_shutdown");
	});
});

test("shell: bash_bg tool copy steers quick commands to bash and notes notices need no reply", async () => {
	const env = { PI_KIT_READONLY: undefined, DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t", PI_CODING_AGENT_DIR: askConfig() };
	await withEnv(env, async () => {
		const f = fakePi();
		await shellIn(f);
		await f.fire("session_start");
		const tool = f.tools.get("bash_bg")!.tool;
		assert.match(tool.description, /longer than a few seconds|more than a few seconds/i);
		assert.match(tool.description, /quick/i);
		assert.match(tool.description, /normal shell tool/i);
		assert.doesNotMatch(tool.description, /\bbash\b/i, "description must not name bash (Antigravity does not have it)");
		assert.match(tool.description, /no reply/i);
		assert.match(tool.promptSnippet, /quick/i);
		assert.ok(Array.isArray(tool.promptGuidelines) && tool.promptGuidelines.some((g: string) => /quick/i.test(g)));
		assert.ok(tool.promptGuidelines.some((g: string) => /no reply/i.test(g)));
		await f.fire("session_shutdown");
	});
});

// ---- notes ----

async function notesIn(f: ReturnType<typeof fakePi>, env: Record<string, string | undefined> = {}) {
	await withEnv({ PI_SUBAGENT_CHILD: undefined, PI_KIT_NOTES_REMIND_PERCENT: undefined, ...env }, async () => {
		const { default: load } = await import(`../extensions/notes/index.ts?${Math.random()}`);
		load(f.api("deckhand"));
	});
	await f.fire("session_start");
}
const toolTurn = { toolResults: [{}] };

test("notes: past 75% on a turn that ran tools, one reminder at the next turn start, never a turn of its own; again after a compaction", async () => {
	const f = fakePi();
	await notesIn(f);
	assert.deepEqual(f.emitted.find(([e]) => e === CAPS_QUERY)?.[1], { from: "deckhand", capabilities: [NOTES_CAP] });
	f.setPercent(80);
	await f.fire("turn_end", { toolResults: [] });
	await f.fire("turn_start");
	assert.equal(f.sent.length, 0, "a turn without tools (a final answer): nothing");
	await f.fire("turn_end", toolTurn);
	assert.equal(f.sent.length, 0, "not from turn_end");
	await f.fire("turn_start");
	assert.equal(f.sent.length, 1);
	assert.deepEqual(f.sent[0].options, { triggerTurn: false });
	assert.equal(f.sent[0].customType, "deckhand-notes");
	await f.fire("turn_end", toolTurn);
	await f.fire("agent_end");
	assert.equal(f.sent.length, 1, "once until compaction");
	await f.fire("session_compact");
	await f.fire("turn_end", toolTurn);
	await f.fire("agent_end");
	assert.equal(f.sent.length, 2, "re-armed; sent at the run's end if no turn follows");
});

test("notes: names the notes folder only from PI_KIT_NOTES_DIR (no path of its own); PI_KIT_NOTES_REMIND_PERCENT moves or turns off the threshold", async () => {
	const src = readFileSync(path.join(ROOT, "extensions/notes/index.ts"), "utf8");
	assert.doesNotMatch(src, /\/Users\/|~\/|workspace|Notes\//, "no user-specific path");
	for (const [dir, want] of [["/n/notes", /session note \(in \/n\/notes\), rewrite/], [undefined, /session note, rewrite/]] as const) {
		const f = fakePi();
		await notesIn(f);
		f.setPercent(76);
		await f.fire("turn_end", toolTurn);
		await withEnv({ PI_KIT_NOTES_DIR: dir }, () => f.fire("turn_start"));
		assert.match(f.sent[0].content, want);
	}
	const g = fakePi();
	await notesIn(g, { PI_KIT_NOTES_REMIND_PERCENT: "90" });
	g.setPercent(80);
	await g.fire("turn_end", toolTurn);
	await g.fire("turn_start");
	assert.equal(g.sent.length, 0);
	const off = fakePi();
	await notesIn(off, { PI_KIT_NOTES_REMIND_PERCENT: "0" });
	off.setPercent(99);
	await off.fire("turn_end", toolTurn);
	await off.fire("turn_start");
	assert.equal(off.sent.length, 0);
});

test("notes: steps back for pi-kit's reminder (on the branch since it became due) for good, and for a claim", async () => {
	const f = fakePi();
	await notesIn(f);
	f.setPercent(80);
	await f.fire("turn_end", toolTurn);
	f.branch.push({ type: "custom_message", customType: "pi-kit-notes" }); // pi appends what turn_end handlers queued
	await f.fire("turn_start");
	assert.equal(f.sent.length, 0);
	await f.fire("session_compact");
	await f.fire("turn_end", toolTurn);
	await f.fire("turn_start");
	assert.equal(f.sent.length, 0, "quiet for good");
	const g = fakePi();
	await notesIn(g);
	g.events.emit(CAPS_CLAIM, { capability: NOTES_CAP, owner: "other" });
	g.setPercent(80);
	await g.fire("turn_end", toolTurn);
	await g.fire("turn_start");
	assert.equal(g.sent.length, 0);
});

// ---- next to pi-kit's own copies (PI_KIT_DIR) ----

test("overlap: ours and pi-kit's guardrails in one pi ask once for one command (ours steps back)", { skip: noKit }, async () => {
	await withEnv({ PI_KIT_READONLY: undefined, PI_CODING_AGENT_DIR: askConfig() }, async () => {
		const f = fakePi();
		await guardrailsIn(f); // -e: first
		(await import(path.join(KIT, "guardrails/index.ts"))).default(f.api("pi-kit", path.join(KIT, "guardrails/index.ts")));
		await f.fire("session_start");
		await f.fire("tool_call", forcePush);
		assert.equal(f.asked.length, 1, "asked once: by pi-kit's copy");
		// the control: ours alone asks once too, and so would two that did not step back (twice)
		const g = fakePi();
		await guardrailsIn(g);
		await g.fire("session_start");
		await g.fire("tool_call", forcePush);
		assert.equal(g.asked.length, 1);
	});
	await withEnv({ PI_KIT_READONLY: "1", PI_CODING_AGENT_DIR: askConfig() }, async () => {
		const f = fakePi();
		await guardrailsIn(f);
		(await import(`${path.join(KIT, "guardrails/index.ts")}?ro`)).default(f.api("pi-kit", path.join(KIT, "guardrails/index.ts")));
		await f.fire("session_start");
		const out = await f.fire("tool_call", { toolName: "edit", input: {} });
		assert.equal(out.filter((r) => r?.block).length, 1, "read-only still enforced, by pi-kit's copy");
	});
});

test("overlap: ours and pi-kit's notes send one reminder (pi-kit's)", { skip: noKit }, async () => {
	const f = fakePi();
	await notesIn(f);
	await withEnv({ PI_SUBAGENT_CHILD: undefined, PI_KIT_NOTES_REMIND_PERCENT: undefined }, async () => (await import(path.join(KIT, "notes/index.ts"))).default(f.api("pi-kit")));
	f.setPercent(80);
	await f.fire("turn_end", toolTurn); // ours first (-e), then pi-kit's, which sends
	await f.fire("turn_start");
	await f.fire("agent_end");
	assert.deepEqual(f.sent.map((m) => m.customType), ["pi-kit-notes"]);
});

test("overlap: ours and pi-kit's shell in one pi: ours steps back; pi-kit's tools, one /shells, and pi-kit's rows are the Shells panel", { skip: noKit }, async () => {
	await withEnv({ PI_KIT_READONLY: undefined, DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t", PI_CODING_AGENT_DIR: askConfig() }, async () => {
		const f = fakePi();
		(await import(`../extensions/panels/index.ts?${Math.random()}`)).default(f.api("deckhand"));
		await shellIn(f); // -e: first
		const kitShell = path.join(KIT, "shell/index.ts");
		(await import(kitShell)).default(f.api("pi-kit", kitShell));
		await f.fire("session_start");
		for (const name of ["bash_bg", "monitor", "wake_later", "shell_stop", "shell_list"]) assert.equal(f.tools.get(name)?.owner, "pi-kit", name);
		assert.deepEqual(f.commands.filter((c) => c.name === "shells").map((c) => c.owner), ["pi-kit"], "one /shells");
		assert.equal(f.notices.filter((n) => /Deckhand's shell stepped back/.test(n)).length, 1);
		f.events.emit(MODE_EVENT, true);
		await f.tools.get("bash_bg")!.tool.execute("1", { command: "sleep 5" }, undefined, undefined, f.ctx);
		f.events.emit("kit:sidebar", false); // pi-kit's shell refreshes on this
		const shells = f.emitted.filter(([e]) => e === PANELS_EVENT).at(-1)![1].find((p: any) => p.panel === "shells");
		assert.match(shells.rows[1]?.text ?? "", /^sh1 /, "pi-kit's task in the Shells panel");
		assert.equal(f.widgets.get("deckhand-shell"), undefined, "ours draws nothing");
		await f.fire("session_shutdown");
	});
});

// pi's own skill loader (PI_PACKAGE_DIR: an installed @earendil-works/pi-coding-agent; its library
// function only, never the pi program), in pi 1.5.0's order: package skills, then --skill paths.
const PI_PKG = process.env.PI_PACKAGE_DIR;
test("precedence: next to a package skill named desk (pi-kit's), pi loads deckhand-desk from --skill, with no collision", { skip: !PI_PKG || !existsSync(path.join(PI_PKG, "dist/core/skills.js")) ? "PI_PACKAGE_DIR not set" : false }, async () => {
	const { loadSkills } = await import(path.join(PI_PKG!, "dist/core/skills.js"));
	const tmp = mkdtempSync(path.join(TMP_ROOT, "deckhand-skills-"));
	const pkg = path.join(tmp, "pkg/skills/desk");
	mkdirSync(pkg, { recursive: true });
	writeFileSync(path.join(pkg, "SKILL.md"), "---\nname: desk\ndescription: pi-kit's desk skill (pi-desk)\n---\n# pi-desk\n");
	const ours = path.join(ROOT, "skills/deckhand-desk");
	const r = loadSkills({ cwd: tmp, agentDir: path.join(tmp, "agent"), includeDefaults: false, skillPaths: [path.join(tmp, "pkg/skills"), ours] });
	const byName = new Map(r.skills.map((x: any) => [x.name, x.filePath]));
	assert.equal(byName.get("deckhand-desk"), path.join(ours, "SKILL.md"), "ours loads");
	assert.equal(byName.get("desk"), path.join(pkg, "SKILL.md"), "the package's desk stays (a same-named --skill would lose to it)");
	assert.deepEqual(r.diagnostics.filter((d: any) => d.type === "collision"), []);
	// the rule this relies on: a same-named --skill (last) loses
	const same = path.join(tmp, "same/desk");
	mkdirSync(same, { recursive: true });
	writeFileSync(path.join(same, "SKILL.md"), "---\nname: desk\ndescription: x\n---\n");
	const r2 = loadSkills({ cwd: tmp, agentDir: path.join(tmp, "agent"), includeDefaults: false, skillPaths: [path.join(tmp, "pkg/skills"), path.join(tmp, "same")] });
	assert.equal(r2.skills.find((x: any) => x.name === "desk").filePath, path.join(pkg, "SKILL.md"));
});

// ---- shell rows: only ours, once ours are seen ----

test("shellRows: rows tagged as ours always count; untagged ones (pi-kit's shell) only until ours were seen", () => {
	const seen = { ours: false };
	const ours = (rows: object[]) => Object.assign(rows, { [Symbol.for("deckhand.shell.rows")]: true });
	assert.deepEqual(shellRows(seen, [{ id: "sh9" }]), [{ id: "sh9" }], "pi-kit's shell alone: its rows");
	assert.deepEqual([...shellRows(seen, ours([{ id: "sh1" }]))!], [{ id: "sh1" }]);
	assert.equal(shellRows(seen, []), undefined, "pi-kit's empty rows next to ours: ignored");
	assert.deepEqual([...shellRows(seen, ours([]))!], []);
	assert.deepEqual(shellRows(seen, "junk"), undefined);
});

test("shell: pi-kit's empty kit:shell:rows does not empty our Shells panel", async () => {
	const f = fakePi();
	await withEnv({ PI_KIT_READONLY: undefined, DECKHAND_SOCKET: "/nonexistent/x.sock", DECKHAND_TOKEN: "t", PI_CODING_AGENT_DIR: askConfig() }, async () => {
		(await import(`../extensions/panels/index.ts?${Math.random()}`)).default(f.api("deckhand"));
		await shellIn(f, "deckhand", { fastExitMs: 0 });
		await f.fire("session_start");
		f.events.emit(MODE_EVENT, true);
		await f.tools.get("bash_bg")!.tool.execute("1", { command: "sleep 5" }, undefined, undefined, f.ctx);
		f.events.emit(SHELL_ROWS_EVENT, []); // pi-kit's shell, refreshing on kit:sidebar
		const shells = f.emitted.filter(([e]) => e === PANELS_EVENT).at(-1)![1].find((p: any) => p.panel === "shells");
		assert.match(shells.rows[1]?.text ?? "", /^sh1 /);
		await f.fire("session_shutdown");
	});
});
