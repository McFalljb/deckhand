// Deckhand's optional pi extensions (guardrails, shell, notes; extensions.json `required: false`),
// Atlas's desk skill, and shell's pi-subagents bg_wait background-work provider (never runs pi).
import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { CAPS_CLAIM, CAPS_QUERY, GUARDRAILS_CAP, NOTES_CAP } from "../lib/claims.ts";
import { blockers, MODE_EVENT, PANELS_EVENT, SHELL_ROWS_EVENT, shellRows } from "../lib/protocol.ts";
import {
	assertSubstringsOrdered,
	createFakePi,
	fakeTimers,
	installPiStubs,
	realisticWidth,
	type Scope,
	waitUntil,
	withScope,
	witnesses,
} from "./pi-suite-helpers.ts";

// Run from inside a pi subagent (a Deckhand worker), these are inherited; extensions read them.
for (const k of ["PI_SUBAGENT_CHILD", "DECKHAND_WORKER_BRIEF_FILE"]) delete process.env[k];
installPiStubs();

const ROOT = path.resolve(import.meta.dirname, "..");
const BG_REGISTRY = Symbol.for("pi-subagents.background-work.v1");
const BG_SHARED = Symbol.for("deckhand.shell.background-work.v1");
const forcePush = { toolName: "bash", input: { command: "git push --force origin x" } };
const normalEnd = { messages: [{ role: "assistant", stopReason: "stop" }] };
const abortedEnd = { messages: [{ role: "assistant", stopReason: "aborted" }] };
const toolTurn = { toolResults: [{}] };

function askConfig(s: Scope): string {
	const dir = s.tempDir("dh-opt-");
	mkdirSync(path.join(dir, "extensions/guardrails"), { recursive: true });
	writeFileSync(path.join(dir, "extensions/guardrails/config.json"), '{"enable": {"force-push": "ask"}}');
	return dir;
}

function shellEnv(s: Scope, extra: Record<string, string | undefined> = {}) {
	s.deckhandEnv({
		PI_KIT_READONLY: undefined,
		DECKHAND_SOCKET: "/nonexistent/x.sock",
		DECKHAND_TOKEN: "t",
		PI_CODING_AGENT_DIR: askConfig(s),
		...extra,
	});
}

async function guardrailsIn(f: ReturnType<typeof createFakePi>, owner = "deckhand") {
	const { default: load } = await import(`../extensions/guardrails/index.ts?${Math.random()}`);
	load(f.api(owner, path.join(ROOT, "extensions/guardrails/index.ts")));
}

/** Guardrails' own hook result (excluding lib/tool-batch.ts registered first). */
const rails = async (f: ReturnType<typeof createFakePi>, e: string, ev: any) => (await f.fire(e, ev)).slice(1);

async function shellIn(s: Scope, f: ReturnType<typeof createFakePi>, owner = "deckhand", opts?: any) {
	const { default: load } = await import(`../extensions/shell/index.ts?${Math.random()}`);
	load(f.api(owner), opts);
	let shutDown = false;
	const origFire = f.fire;
	f.fire = (e: string, ev?: any, c?: any) => {
		if (e === "session_shutdown") shutDown = true;
		return origFire(e, ev, c);
	};
	s.defer(async () => {
		if (!shutDown) await origFire("session_shutdown");
	});
}

async function notesIn(s: Scope, f: ReturnType<typeof createFakePi>, env: Record<string, string | undefined> = {}) {
	s.env({ PI_SUBAGENT_CHILD: undefined, PI_KIT_NOTES_REMIND_PERCENT: undefined, ...env });
	const { default: load } = await import(`../extensions/notes/index.ts?${Math.random()}`);
	load(f.api("deckhand"));
	await f.fire("session_start");
}

function setupBgRegistry(s: Scope, registry: unknown) {
	s.globalSym(BG_REGISTRY, registry);
	s.globalSym(BG_SHARED, undefined);
}

const lastShellRows = (f: ReturnType<typeof createFakePi>) => f.emitted.filter(([e]) => e === SHELL_ROWS_EVENT).at(-1)?.[1] ?? [];
const exitedAll = (f: ReturnType<typeof createFakePi>, label: string, remain = 0) =>
	waitUntil(() => lastShellRows(f).length === remain, { timeoutMs: 5000, label });
const waitOpen = (f: ReturnType<typeof createFakePi>, id: string) => f.fire("tool_execution_start", { toolName: "bg_wait", toolCallId: id });
const waitClose = (f: ReturnType<typeof createFakePi>, id: string) => f.fire("tool_execution_end", { toolName: "bg_wait", toolCallId: id });
const injected = (f: ReturnType<typeof createFakePi>, i: number) =>
	f.fire("message_end", { message: { role: "custom", customType: "deckhand-shell", content: f.sent[i].content } });
const listFor = (provider: any, ...sessionIds: string[]) => provider.listActiveWork({ sessionId: sessionIds[0], sessionIds, nowMs: Date.now() });

/** Pure read-only invariant check for pi-subagents background-work provider schema. */
function checkBgProviderShape(reg: any, providerName: string, wakeChannel: string) {
	assert.equal(reg.version, 1);
	assert.ok(reg.providers instanceof Map);
	const provider = reg.providers.get(providerName);
	assert.ok(provider, `provider ${providerName} registered`);
	assert.deepEqual(Object.keys(provider).sort(), ["listActiveWork", "name", "wakeChannels"]);
	assert.equal(provider.name, "deckhand-shell");
	assert.deepEqual(provider.wakeChannels, [wakeChannel]);
	return provider;
}

/** Pure read-only width invariant checker for one-line transcript renderers. */
function assertRendererNeverOverflows(render: any, messages: any[], widths: number[], withKeyModes: boolean[], theme: any) {
	for (const msg of messages) {
		for (const withKey of withKeyModes) {
			const o = { expanded: false, outputPad: 1, ...(withKey ? { keyHint: (_a: string, d: string) => `ctrl+o ${d}` } : {}) };
			for (const w of widths) {
				const lines = render(msg, o, theme).render(w);
				assert.equal(lines.length, 1);
				const vis = realisticWidth(lines[0]);
				assert.ok(vis <= w, `renderer overflowed width ${w} (key=${withKey}): visible=${vis} for ${JSON.stringify(lines[0])}`);
			}
		}
	}
}

// ---- Manifest, Atlas skill, and Guardrails extension ----

test("manifest and Atlas skill: exact optional defaults, single-line descriptions, and Deckhand-only naming", () => {
	const m = JSON.parse(readFileSync(path.join(ROOT, "extensions.json"), "utf8"));
	const opt = m.extensions.filter((e: any) => !e.required);
	assert.deepEqual(
		opt.map((e: any) => [e.name, e.default]),
		[["guardrails", true], ["shell", true], ["notes", false], ["agents", true], ["model-rules", true], ["memory", true], ["action-items", true]],
	);
	for (const e of m.extensions) assert.ok(existsSync(path.join(ROOT, "extensions", e.name, "index.ts")), e.name);
	for (const e of opt) assert.ok(typeof e.does === "string" && e.does && !e.does.includes("\n") && e.does.length <= 120, `${e.name}: one line for Settings`);

	const skill = readFileSync(path.join(ROOT, "skills/deckhand-desk/SKILL.md"), "utf8");
	assert.match(skill, /^---\nname: deckhand-desk\ndescription: How Deckhand works/);
	assert.doesNotMatch(skill, /pi-desk|PI_DESK|DECKHAND_[A-Z]/);
	assert.doesNotMatch(skill, /\bHome agent\b/);
});

test("guardrails: readonly matrix, ask+redaction, CAPS_CLAIM step-back, unclaimed /guardrails immunity, and [REDACTED] write/edit protection", async () => {
	const w = witnesses(["readonly_on", "readonly_off", "ask_redact", "claim_step_back", "unclaimed_cmd", "redacted_guard"]);

	// 1. PI_KIT_READONLY=1 vs unset.
	for (const [ro, blocked] of [["1", true], [undefined, false]] as const) {
		await withScope(async (s) => {
			s.env({ PI_KIT_READONLY: ro, PI_CODING_AGENT_DIR: askConfig(s) });
			const f = createFakePi();
			await guardrailsIn(f);
			await f.fire("session_start");
			for (const ev of [{ toolName: "edit", input: {} }, { toolName: "write", input: {} }, { toolName: "bash", input: { command: "rm -rf x" } }]) {
				const [r] = await rails(f, "tool_call", ev);
				assert.equal(!!r?.block, blocked, `${ro} ${ev.toolName}`);
			}
			w.hit(blocked ? "readonly_on" : "readonly_off");
		});
	}

	// 2. Alone: emits CAPS_QUERY, asks once, redacts secrets; then blocks writing/editing session [REDACTED] marker.
	await withScope(async (s) => {
		s.env({ PI_KIT_READONLY: undefined, PI_CODING_AGENT_DIR: askConfig(s) });
		const f = createFakePi();
		await guardrailsIn(f);
		await f.fire("session_start");
		assert.deepEqual(f.emitted.find(([e]) => e === CAPS_QUERY)?.[1], { from: "deckhand", capabilities: [GUARDRAILS_CAP] });

		const writeRed = { toolName: "write", input: { path: "/w/.env.local", content: "A=1\nKEY=sk-[REDACTED]\n" } };
		const editRed = { toolName: "edit", input: { path: "/w/cfg.ts", edits: [{ oldText: "x", newText: "const k = '[REDACTED]'" }] } };
		assert.deepEqual(await rails(f, "tool_call", writeRed), [undefined], "nothing redacted yet: literal [REDACTED] allowed");

		await rails(f, "tool_call", forcePush);
		assert.equal(f.asked.length, 1);
		const [r1] = await rails(f, "tool_result", { toolName: "bash", input: {}, content: [{ type: "text", text: "token=abcdefghijklmnop1234" }] });
		assert.equal(r1.content[0].text, "token=[REDACTED]");
		w.hit("ask_redact");

		const [r2] = await rails(f, "tool_result", { toolName: "read", input: { path: "/w/cfg.ts" }, content: [{ type: "text", text: "const k = 'sk-ant-abcdefghijklmnopqrstuvwxyz'" }] });
		assert.match(r2.content[0].text, /\[REDACTED\]/);
		for (const ev of [writeRed, editRed]) {
			const [b] = await rails(f, "tool_call", ev);
			assert.equal(b?.block, true, ev.toolName);
			assert.match(b.reason, /\[REDACTED\].*real value/s);
		}
		assert.deepEqual(await rails(f, "tool_call", { toolName: "write", input: { path: "/w/a.txt", content: "plain" } }), [undefined]);
		w.hit("redacted_guard");
	});

	// 3. Steps back for CAPS_CLAIM (notifying once across restarts); ignores unclaimed /guardrails commands.
	await withScope(async (s) => {
		s.env({ PI_KIT_READONLY: "1", PI_CODING_AGENT_DIR: askConfig(s) });
		const a = createFakePi();
		a.events.on(CAPS_QUERY, (q: any) => q.capabilities.includes(GUARDRAILS_CAP) && a.events.emit(CAPS_CLAIM, { capability: GUARDRAILS_CAP, owner: "other", version: "1" }));
		await guardrailsIn(a);
		await a.fire("session_start");
		assert.deepEqual(await rails(a, "tool_call", forcePush), [undefined]);
		assert.deepEqual(await rails(a, "tool_call", { toolName: "edit", input: {} }), [undefined]);
		assert.deepEqual(await rails(a, "tool_result", { toolName: "bash", input: {}, content: [{ type: "text", text: "token=abcdefghijklmnop1234" }] }), [undefined]);
		assert.equal(a.asked.length, 0);
		assert.equal(a.notices.filter((n) => /Deckhand's guardrails stepped back/.test(n)).length, 1);
		await a.fire("session_start");
		assert.equal(a.notices.filter((n) => /stepped back/.test(n)).length, 1, "notifies once");
		w.hit("claim_step_back");
	});
	await withScope(async (s) => {
		s.env({ PI_KIT_READONLY: undefined, PI_CODING_AGENT_DIR: askConfig(s) });
		for (const file of ["/somewhere/else/guardrails/index.ts", "/x/my-rails.ts", path.join(ROOT, "extensions/guardrails/index.ts")]) {
			const f = createFakePi();
			await guardrailsIn(f);
			f.api("other", file).registerCommand("guardrails", { handler: async () => {} });
			await f.fire("session_start");
			await rails(f, "tool_call", forcePush);
			assert.equal(f.asked.length, 1, `still on next to ${file}`);
			assert.equal(f.notices.filter((n) => /stepped back/.test(n)).length, 0);
		}
		w.hit("unclaimed_cmd");
	});

	w.assertAllHit("guardrails");
});

// ---- Shell extension: panels, renderer, read-only, fast-exit, pgrep fallback, copy ----

test("shell: panel rows, widget step-aside, shellRows tagging, read-only skip, notice renderer width law, and tool copy", async () => {
	const { noticeSummary } = await import("../lib/shell.ts");
	assert.deepEqual(noticeSummary("Background shell sh1 exited with code 0 after 2s: `make`\nOutput: /tmp/x/sh1.log\nLast lines:\na\nb\n"), {
		head: "Background shell sh1 exited with code 0 after 2s: `make`",
		more: 4,
	});
	assert.deepEqual(noticeSummary("Wake-up wk1 after 1m: check the build"), { head: "Wake-up wk1 after 1m: check the build", more: 0 });
	assert.deepEqual(noticeSummary(""), { head: "", more: 0 });

	// Pure shellRows tagging contract.
	const seen = { ours: false };
	const ours = (rows: object[]) => Object.assign(rows, { [Symbol.for("deckhand.shell.rows")]: true });
	assert.deepEqual(shellRows(seen, [{ id: "sh9" }]), [{ id: "sh9" }]);
	assert.deepEqual([...shellRows(seen, ours([{ id: "sh1" }]))!], [{ id: "sh1" }]);
	assert.equal(shellRows(seen, []), undefined);
	assert.deepEqual([...shellRows(seen, ours([]))!], []);
	assert.equal(shellRows(seen, "junk"), undefined);

	// Read-only session registers 0 shell tools.
	await withScope(async (s) => {
		s.env({ PI_KIT_READONLY: "1" });
		const f = createFakePi();
		await shellIn(s, f);
		assert.equal(f.tools.size, 0);
	});

	// Panels integration, widget step-aside, foreign empty rows immunity, renderer width invariant, and tool copy.
	await withScope(async (s) => {
		shellEnv(s);
		const f = createFakePi();
		(await import(`../extensions/panels/index.ts?${Math.random()}`)).default(f.api("deckhand"));
		await shellIn(s, f, "deckhand", { fastExitMs: 0 });
		await f.fire("session_start");

		// Tool copy contract.
		const bgTool = f.tools.get("bash_bg")!.tool;
		for (const re of [
			/longer than a few seconds|more than a few seconds/i,
			/quick/i,
			/normal shell tool/i,
			/no reply/i,
			/bg_wait\(\{stopOnAttention: false\}\) blocks until the first running task ends \(call it again for the next\)/,
			/Use all: true only when every running task is work that will end; shell_stop servers and watchers you no longer need/,
			/In a subagent: start long builds and test runs here, keep working, then collect them with bg_wait before you report\./,
			/Your tasks still die when your turn ends, so never end or report with tasks running: wait for them or shell_stop them\./,
		]) assert.match(bgTool.description, re);
		assert.doesNotMatch(bgTool.description, /\bbash\b/i, "must not name bash");
		assert.doesNotMatch(bgTool.description, /run work whose result you need synchronously/);
		assert.match(bgTool.promptSnippet, /quick/i);
		assert.ok(Array.isArray(bgTool.promptGuidelines) && bgTool.promptGuidelines.some((g: string) => /quick/i.test(g)) && bgTool.promptGuidelines.some((g: string) => /no reply/i.test(g)));
		assert.match(f.tools.get("shell_list")!.tool.description, /After bg_wait returns/);

		// Running shell -> panel + blockers + widget step-aside + foreign empty rows ignored.
		await bgTool.execute("1", { command: "sleep 5" }, undefined, undefined, f.ctx);
		const rows = lastShellRows(f);
		assert.equal(rows[0].id, "sh1");
		assert.deepEqual(blockers(rows, []), ["shell sh1: sleep 5"]);
		assert.ok(f.widgets.get("deckhand-shell"));
		f.events.emit(MODE_EVENT, true);
		assert.equal(f.widgets.get("deckhand-shell"), undefined);
		assert.equal(f.statuses.get("deckhand-shell"), undefined);
		const shellsPanel = () => f.emitted.filter(([e]) => e === PANELS_EVENT).at(-1)![1].find((p: any) => p.panel === "shells");
		assert.equal(shellsPanel().rows[0].text, "Shells");
		assert.match(shellsPanel().rows[1].text, /^sh1 /);
		f.events.emit(SHELL_ROWS_EVENT, []); // another shell's untagged empty rows
		assert.match(shellsPanel().rows[1]?.text ?? "", /^sh1 /, "foreign empty rows must not empty Shells panel");

		// Notice renderer: full agent content, 1-line transcript summary, expanded undefined, adversarial width law.
		const render = f.renderers.get("deckhand-shell");
		assert.equal(typeof render, "function");
		await bgTool.execute("c1", { command: "for i in 1 2 3 4 5 6 7 8 9 10 11 12; do echo line-$i; done" }, undefined, undefined, f.ctx);
		const notice = await waitUntil(() => f.sent.find((m) => m.customType === "deckhand-shell"), { timeoutMs: 8000, label: "sh2 exit notice" });
		assert.match(notice.content, /^Background shell sh2 exited with code 0/);
		assert.match(notice.content, /\nOutput: /);
		assert.match(notice.content, /\nLast lines:\n(.*\n)*line-12/);

		const plainTheme = { fg: (_c: string, t: string) => t };
		const opts = { expanded: false, outputPad: 1, keyHint: (_a: string, d: string) => `ctrl+o ${d}` };
		const shown = render(notice, opts, plainTheme).render(100);
		assert.equal(shown.length, 1);
		assert.match(shown[0], /^ Background shell sh2 exited with code 0 after /);
		assert.match(shown[0], /\(\+12 lines, ctrl\+o to expand\)$/);
		assert.doesNotMatch(shown[0], /line-12|Output: /);
		assert.equal(render(notice, { ...opts, expanded: true }, plainTheme), undefined);
		assert.deepEqual(render({ content: "Wake-up wk1 after 1m: check" }, opts, plainTheme).render(100), [" Wake-up wk1 after 1m: check"]);
		assert.match(render(notice, opts, plainTheme).render(60)[0], /\(\+12 lines, ctrl\+o to expand\)$/);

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
		assertRendererNeverOverflows(render, headCases, [0, 1, 10, 20, 30, 80], [true, false], styledTheme);
	});
});

test("shell: fast-exit inline contract (exit 0/7/SIGTERM, leftover, pgrep miss, slow timer, abort, KEEP_FINISHED eviction)", async () => {
	const w = witnesses(["exit0", "exit7", "sigterm", "leftover", "slow_timer", "abort_wait", "eviction", "pgrep_miss"]);

	await withScope(async (s) => {
		shellEnv(s);
		const f = createFakePi();
		const ft = fakeTimers();
		await shellIn(s, f, "deckhand", { setTimer: ft.setTimer, clearTimer: ft.clearTimer });
		await f.fire("session_start");
		const bg = f.tools.get("bash_bg")!.tool.execute;
		const list = f.tools.get("shell_list")!.tool.execute;
		const mon = f.tools.get("monitor")!.tool.execute;
		const stop = f.tools.get("shell_stop")!.tool.execute;

		// 1. Fast exit 0 inline + redaction + shell_list + monitor refusal + empty rows.
		const t1 = (await bg("c1", { command: "echo alpha && echo password=supersecretvalue123" }, undefined, undefined, f.ctx)).content[0].text;
		assert.match(t1, /^Background shell sh1 exited with code 0 after /);
		assert.match(t1, /\nOutput: .*sh1\.log/);
		assert.match(t1, /\nLast lines:\nalpha\npassword=\[REDACTED\]/);
		assert.ok(!t1.includes("supersecretvalue123"));
		assert.match(t1, /already finished.*no .*notice/i);
		assert.equal(f.sent.length, 0);
		assert.match((await list("l1", {}, undefined, undefined, f.ctx)).content[0].text, /sh1\s+exit 0/);
		await assert.rejects(() => mon("m1", { id: "sh1" }, undefined, undefined, f.ctx), /No running task sh1/);
		assert.deepEqual([...lastShellRows(f)], []);
		w.hit("exit0");

		// 2. Non-zero exit 7 & 3. SIGTERM.
		const t2 = (await bg("c2", { command: "echo oops; exit 7" }, undefined, undefined, f.ctx)).content[0].text;
		assert.match(t2, /^Background shell sh2 exited with code 7 after /);
		assert.match(t2, /oops/);
		w.hit("exit7");
		const t3 = (await bg("c3", { command: "kill -TERM $$" }, undefined, undefined, f.ctx)).content[0].text;
		assert.match(t3, /^Background shell sh3 killed by SIGTERM after /);
		assert.equal(f.sent.length, 0);
		w.hit("sigterm");

		// 4. Leftover process group warning + warn sidebar row + shell_stop.
		const t4 = (await bg("c4", { command: "sleep 30 &" }, undefined, undefined, f.ctx)).content[0].text;
		assert.match(t4, /^Background shell sh4 exited with code 0 after /);
		assert.match(t4, /still running in its group; shell_stop sh4 kills them\./);
		assert.equal(f.sent.length, 0);
		assert.ok(lastShellRows(f).some((r: any) => r.id === "sh4" && r.warn === true));
		await stop("s4", { id: "sh4" }, undefined, undefined, f.ctx);
		w.hit("leftover");

		// 5. Slow command hits 1000ms fast-exit timer -> Started + notice on exit.
		const p5 = bg("c5", { command: "sleep 0.12 && echo slow-done" }, undefined, undefined, f.ctx);
		await waitUntil(() => ft.pending().some((t) => t.ms === 1000), { timeoutMs: 2000, label: "1000ms fast-exit timer" });
		ft.fireMatching(1000);
		const t5 = (await p5).content[0].text;
		assert.match(t5, /^Started sh5 \(pid \d+\)/);
		assert.match(t5, /A notice arrives when it exits\./);
		await waitUntil(() => f.sent.some((m) => m.customType === "deckhand-shell" && /sh5/.test(m.content)), { timeoutMs: 5000, label: "sh5 notice" });
		assert.match(f.sent.at(-1).content, /slow-done/);
		w.hit("slow_timer");

		// 6. Abort during fast-exit wait returns Started promptly without killing; notice still arrives.
		const ac = new AbortController();
		const p6 = bg("c6", { command: "sleep 0.12 && echo after-abort" }, ac.signal, undefined, f.ctx);
		await waitUntil(() => ft.pending().some((t) => t.ms === 1000), { timeoutMs: 2000, label: "fast-exit timer before abort" });
		ac.abort();
		assert.match((await p6).content[0].text, /^Started sh6 \(pid \d+\)/);
		await waitUntil(() => f.sent.some((m) => m.customType === "deckhand-shell" && /sh6/.test(m.content)), { timeoutMs: 5000, label: "sh6 notice" });
		assert.match(f.sent.at(-1).content, /after-abort/);
		w.hit("abort_wait");

		// 7. Eviction past KEEP_FINISHED (20).
		for (let i = 0; i < 22; i++) await bg(`ev-${i}`, { command: "true" }, undefined, undefined, f.ctx);
		const listed = (await list("l2", {}, undefined, undefined, f.ctx)).content[0].text;
		assert.doesNotMatch(listed, /\bsh1\b/);
		assert.match(listed, /\bsh28\b/);
		w.hit("eviction");
	});

	// 8. Live group inline warning still fires when pgrep misses the process.
	await withScope(async (s) => {
		const bin = s.tempDir("dh-bin-");
		const pgrep = path.join(bin, "pgrep");
		writeFileSync(pgrep, '#!/bin/sh\n: > "$0.called"\nexit 1\n', { mode: 0o700 });
		shellEnv(s, { PATH: `${bin}${path.delimiter}${process.env.PATH}` });
		const f = createFakePi();
		const ft = fakeTimers();
		await shellIn(s, f, "deckhand", { setTimer: ft.setTimer, clearTimer: ft.clearTimer });
		await f.fire("session_start");
		const r = await f.tools.get("bash_bg")!.tool.execute("c1", { command: "sleep 30 &" }, undefined, undefined, f.ctx);
		assert.ok(existsSync(`${pgrep}.called`));
		assert.match(r.content[0].text, /^Background shell sh1 exited with code 0 after /);
		assert.match(r.content[0].text, /\nProcesses are still running in its group; shell_stop sh1 kills them\./);
		assert.equal(f.sent.length, 0);
		assert.ok(lastShellRows(f).some((row: any) => row.id === "sh1" && row.warn));
		await f.tools.get("shell_stop")!.tool.execute("s1", { id: "sh1" }, undefined, undefined, f.ctx);
		w.hit("pgrep_miss");
	});

	w.assertAllHit("shell fast-exit");
});

test("shell: notice coalescing, idle merge window, and lifecycle state invariants (reload, /tree, /compact, abort, settle, async reject)", async () => {
	const w = witnesses([
		"coalesce_run",
		"idle_merge",
		"reload_flush",
		"tree_compact",
		"abort_settle",
		"between_aborted",
		"poll_aborted",
		"between_normal",
		"async_reject_retry",
	]);

	// 1. Notices during an active run coalesce into one combined followUp on agent_end + 1-line renderer width law.
	await withScope(async (s) => {
		shellEnv(s);
		const f = createFakePi();
		await shellIn(s, f, "deckhand", { fastExitMs: 0 });
		await f.fire("session_start");
		const bg = f.tools.get("bash_bg")!.tool.execute;
		await f.fire("agent_start");
		for (const [id, word] of [["1", "first"], ["2", "second"], ["3", "third"]] as const) {
			await bg(id, { command: `echo ${word}` }, undefined, undefined, f.ctx);
			await exitedAll(f, `sh${id} exit`);
		}
		const listed = (await f.tools.get("shell_list")!.tool.execute("l", {}, undefined, undefined, f.ctx)).content[0].text;
		assert.match(listed, /sh1\s+exit 0/);
		assert.match(listed, /sh2\s+exit 0/);
		assert.match(listed, /sh3\s+exit 0/);
		assert.equal(f.sent.length, 0);

		await f.fire("agent_end", normalEnd);
		assert.equal(f.sent.length, 1);
		const msg = f.sent[0];
		assert.equal(msg.customType, "deckhand-shell");
		assert.deepEqual(msg.options, { triggerTurn: true, deliverAs: "followUp" });
		assert.match(msg.content, /^3 background shells finished: sh1, sh2, sh3\n\n/);
		assertSubstringsOrdered(msg.content, "first", "second", "third");

		const render = f.renderers.get("deckhand-shell");
		const theme = { fg: (_c: string, t: string) => t };
		const opts = { expanded: false, outputPad: 1, keyHint: (_a: string, d: string) => `ctrl+o ${d}` };
		assert.match(render(msg, opts, theme).render(100)[0], /^ 3 background shells finished: sh1, sh2, sh3 \(\+\d+ lines, ctrl\+o to expand\)$/);
		assertRendererNeverOverflows(render, [msg], [0, 1, 10, 20, 40, 80], [true], theme);
		w.hit("coalesce_run");
	});

	// 2. Idle merge window (250ms) merges rapid notices into one; reload flushes held notice with triggerTurn: false.
	await withScope(async (s) => {
		shellEnv(s);
		const f = createFakePi();
		const ft = fakeTimers();
		await shellIn(s, f, "deckhand", { fastExitMs: 0, setTimer: ft.setTimer, clearTimer: ft.clearTimer });
		await f.fire("session_start");
		const bg = f.tools.get("bash_bg")!.tool.execute;
		await bg("0", { command: "sleep 30" }, undefined, undefined, f.ctx);
		await bg("1", { command: "echo one" }, undefined, undefined, f.ctx);
		await waitUntil(() => ft.pending().some((t) => t.ms === 250), { timeoutMs: 5000, label: "250ms merge timer" });
		assert.equal(f.sent.length, 0);
		await bg("2", { command: "echo two" }, undefined, undefined, f.ctx);
		await exitedAll(f, "sh3 exit", 1);
		assert.equal(f.sent.length, 0);
		ft.fireMatching(250);
		assert.equal(f.sent.length, 1);
		assert.match(f.sent[0].content, /^2 background shells finished: sh2, sh3/);
		assertSubstringsOrdered(f.sent[0].content, "one", "two");
		w.hit("idle_merge");

		// Held notice before reload flushes with triggerTurn: false.
		await bg("3", { command: "echo before-shutdown" }, undefined, undefined, f.ctx);
		await waitUntil(() => ft.pending().some((t) => t.ms === 250), { timeoutMs: 5000, label: "held notice before reload" });
		assert.equal(f.sent.length, 1);
		await f.fire("session_shutdown", { reason: "reload" });
		assert.equal(f.sent.length, 2);
		assert.equal(f.sent[1].options.triggerTurn, false);
		assert.match(f.sent[1].content, /before-shutdown/);
		w.hit("reload_flush");
	});

	// 3. /tree and /compact hold while !isIdle(); deliver on session_tree and poll once idle.
	await withScope(async (s) => {
		shellEnv(s);
		const f = createFakePi();
		const ft = fakeTimers();
		await shellIn(s, f, "deckhand", { fastExitMs: 0, setTimer: ft.setTimer, clearTimer: ft.clearTimer });
		await f.fire("session_start");
		const bg = f.tools.get("bash_bg")!.tool.execute;

		f.setIdle(false);
		await f.fire("session_before_tree");
		await bg("1", { command: "echo during-tree" }, undefined, undefined, f.ctx);
		await exitedAll(f, "exit during tree");
		assert.equal(f.sent.length, 0);
		f.setIdle(true);
		await f.fire("session_tree");
		assert.equal(f.sent.length, 1);
		assert.equal(f.sent[0].options.triggerTurn, true);
		assert.match(f.sent[0].content, /during-tree/);

		f.setIdle(false);
		await bg("2", { command: "echo during-compact" }, undefined, undefined, f.ctx);
		await exitedAll(f, "exit during compact");
		await f.fire("session_compact");
		assert.equal(f.sent.length, 1);
		f.setIdle(true);
		ft.fireAll();
		assert.equal(f.sent.length, 2);
		assert.equal(f.sent[1].options.triggerTurn, true);
		assert.match(f.sent[1].content, /during-compact/);
		w.hit("tree_compact");
	});

	// 4. Aborted vs normal agent_end -> agent_settled & poll-before-settle paths.
	await withScope(async (s) => {
		shellEnv(s);
		const f = createFakePi();
		const ft = fakeTimers();
		await shellIn(s, f, "deckhand", { fastExitMs: 0, setTimer: ft.setTimer, clearTimer: ft.clearTimer });
		await f.fire("session_start");
		const bg = f.tools.get("bash_bg")!.tool.execute;

		// 4a. Exit during aborted run -> flushed on settle with triggerTurn: false, not deferred.
		await f.fire("agent_start");
		assert.equal(f.ctx.isIdle(), false);
		await bg("1", { command: "echo during-abort" }, undefined, undefined, f.ctx);
		await exitedAll(f, "during-abort");
		await f.fire("agent_end", abortedEnd);
		assert.equal(f.sent.length, 0);
		assert.equal(f.ctx.isIdle(), false);
		await f.fire("agent_settled", { aborted: true });
		assert.equal(f.sent.length, 1);
		assert.equal(f.sent[0].options.triggerTurn, false);
		assert.equal(f.sent[0].deferredFromSettle, undefined);
		assert.match(f.sent[0].content, /during-abort/);
		w.hit("abort_settle");

		// 4b. Exit between aborted agent_end and agent_settled -> triggerTurn: false.
		await f.fire("agent_start");
		await f.fire("agent_end", abortedEnd);
		await bg("2", { command: "echo between-aborted" }, undefined, undefined, f.ctx);
		await exitedAll(f, "between-aborted");
		assert.equal(f.sent.length, 1);
		await f.fire("agent_settled", { aborted: true });
		assert.equal(f.sent.length, 2);
		assert.equal(f.sent[1].options.triggerTurn, false);
		assert.match(f.sent[1].content, /between-aborted/);
		w.hit("between_aborted");

		// 4c. Poll firing after aborted agent_end once isIdle flips true -> triggerTurn: false.
		await f.fire("agent_start");
		await bg("3", { command: "echo poll-aborted" }, undefined, undefined, f.ctx);
		await exitedAll(f, "poll-aborted");
		await f.fire("agent_end", abortedEnd);
		f.setIdle(true);
		ft.fireAll();
		assert.equal(f.sent.length, 3);
		assert.equal(f.sent[2].options.triggerTurn, false);
		assert.match(f.sent[2].content, /poll-aborted/);
		f.setIdle(undefined);
		await f.fire("agent_settled", { aborted: true });
		w.hit("poll_aborted");

		// 4d. Exit between normal agent_end and agent_settled -> deferred wake (triggerTurn: true, followUp).
		await f.fire("agent_start");
		await f.fire("agent_end", normalEnd);
		assert.equal(f.ctx.isIdle(), false);
		await bg("4", { command: "echo between-normal" }, undefined, undefined, f.ctx);
		await exitedAll(f, "between-normal");
		assert.equal(f.sent.length, 3);
		await f.fire("agent_settled", { aborted: false });
		assert.equal(f.sent.length, 4);
		assert.deepEqual(f.sent[3].options, { triggerTurn: true, deliverAs: "followUp" });
		assert.equal(f.sent[3].deferredFromSettle, true);
		assert.match(f.sent[3].content, /between-normal/);
		w.hit("between_normal");
	});

	// 5. Async rejection from sendMessage puts batch back once for next combined flush.
	await withScope(async (s) => {
		shellEnv(s);
		const f = createFakePi();
		let shouldReject = true;
		let rejected = false;
		const origApi = f.api("deckhand");
		const wrappedApi = {
			...origApi,
			sendMessage: (m: any, o: any) => {
				if (shouldReject) {
					rejected = true;
					return Promise.reject(new Error("async send failure"));
				}
				return origApi.sendMessage(m, o);
			},
		};
		const { default: load } = await import(`../extensions/shell/index.ts?${Math.random()}`);
		load(wrappedApi, { fastExitMs: 0 });
		s.defer(() => f.fire("session_shutdown"));
		await f.fire("session_start");
		const bg = f.tools.get("bash_bg")!.tool.execute;
		await bg("1", { command: "echo first-reject" }, undefined, undefined, f.ctx);
		await waitUntil(() => rejected, { timeoutMs: 5000, label: "first send rejection" });
		await new Promise((r) => setImmediate(r));
		assert.equal(f.sent.length, 0);

		shouldReject = false;
		await bg("2", { command: "echo second-ok" }, undefined, undefined, f.ctx);
		await waitUntil(() => f.sent.length === 1, { timeoutMs: 5000, label: "retry combined delivery" });
		assert.match(f.sent[0].content, /^2 background shells finished: sh1, sh2/);
		assertSubstringsOrdered(f.sent[0].content, "first-reject", "second-ok");
		w.hit("async_reject_retry");
	});

	w.assertAllHit("shell lifecycle invariants");
});

test("shell: headless wake (subagent child), monitor cadence, and wake_later timer", async () => {
	const { BATCH_MS, POLL_MS } = await import("../extensions/shell/index.ts");
	assert.equal(POLL_MS, 250);
	assert.equal(BATCH_MS, 1000);

	await withScope(async (s) => {
		shellEnv(s, { PI_SUBAGENT_CHILD: "1" });
		const f = createFakePi({ hasUI: false });
		await shellIn(s, f, "deckhand", { fastExitMs: 0, pollMs: 30, batchMs: 120 });
		await f.fire("session_start");
		assert.ok(f.tools.has("bash_bg"));
		const bg = f.tools.get("bash_bg")!.tool.execute;
		await f.fire("agent_start");
		await bg("1", { command: "sleep 0.05 && echo headless-done" }, undefined, undefined, f.ctx);
		const t0 = Date.now();
		await f.fire("agent_end", normalEnd);
		assert.ok(Date.now() - t0 < 2000, "headless agent_end unblocked promptly via wake");
		assert.equal(f.sent.length, 1);
		assert.match(f.sent[0].content, /headless-done/);

		// Monitor batch cadence + Output: last line.
		const mon = f.tools.get("monitor")!.tool.execute;
		const stop = f.tools.get("shell_stop")!.tool.execute;
		await f.fire("agent_settled", { aborted: false });
		f.ctx.hasUI = true;
		await mon("m1", { command: "echo HIT-1; echo HIT-2; sleep 5", pattern: "HIT-" }, undefined, undefined, f.ctx);
		const mt0 = Date.now();
		await waitUntil(() => f.sent.length >= 2, { timeoutMs: 4000, label: "monitor batch notice" });
		const elapsed = Date.now() - mt0;
		assert.ok(elapsed >= 80 && elapsed < 1500, `monitor cadence ~120ms (got ${elapsed}ms)`);
		assert.match(f.sent[1].content, /Monitor sh2: 2 new matching lines/);
		assert.match(f.sent[1].content, /\nOutput: .*sh2\.log$/);
		await stop("st", { id: "sh2" }, undefined, undefined, f.ctx);

		// wake_later exact 60s timer.
		const ft = fakeTimers();
		const g = createFakePi();
		await shellIn(s, g, "deckhand", { setTimer: ft.setTimer, clearTimer: ft.clearTimer });
		await g.fire("session_start");
		await g.tools.get("wake_later")!.tool.execute("w1", { seconds: 60, prompt: "check build" }, undefined, undefined, g.ctx);
		assert.ok(ft.pending().some((t) => t.ms === 60_000));
		ft.fireMatching(60_000);
		assert.equal(g.sent.length, 1);
		assert.match(g.sent[0].content, /^Wake-up wk1 after 1m00s: check build$/);
	});
});

// ---- Shell as pi-subagents' background-work provider (bg_wait) ----

test("shell bg_wait provider: multi-session scoping, wake channel, reload-safe sharing, unclosed wait cleanup, monitored exclusion, and broken registries", async () => {
	const { BG_PROVIDER, BG_WAKE } = await import("../extensions/shell/index.ts");
	const w = witnesses(["multi_session", "wake_exit", "reload_safe", "unclosed_wait", "monitored_excluded", "broken_registry"]);

	// 1. Two sessions sharing one provider: scoped to open bg_wait, wake on exit, unregister when last leaves, reload-safe.
	await withScope(async (s) => {
		shellEnv(s);
		setupBgRegistry(s, undefined);
		const a = createFakePi({ sessionId: "sess-A", hasUI: false });
		const b = createFakePi({ sessionId: "sess-B", hasUI: false });
		await shellIn(s, a, "deckhand", { fastExitMs: 0 });
		await shellIn(s, b, "deckhand", { fastExitMs: 0 });
		await a.fire("session_start");
		await b.fire("session_start");

		const reg = (globalThis as any)[BG_REGISTRY];
		assert.deepEqual([...reg.providers.keys()], [BG_PROVIDER]);
		const provider = checkBgProviderShape(reg, BG_PROVIDER, BG_WAKE);

		for (const f of [a, b]) {
			await f.fire("agent_start");
			await f.fire("turn_start");
			await f.tools.get("bash_bg")!.tool.execute("1", { command: "sleep 30" }, undefined, undefined, f.ctx);
		}
		assert.deepEqual(listFor(provider, "sess-A"), []);
		await waitOpen(a, "wa");
		await waitOpen(b, "wb");
		assert.deepEqual(listFor(provider, "/sessions/a.jsonl", "sess-A"), [{ id: "sh1", sessionId: "sess-A" }]);
		assert.deepEqual(listFor(provider, "/sessions/b.jsonl", "sess-B"), [{ id: "sh1", sessionId: "sess-B" }]);
		assert.deepEqual(listFor(provider, "sess-C"), []);
		assert.equal(provider.listActiveWork().length, 2);
		w.hit("multi_session");

		const woke: any[] = [];
		a.events.on(BG_WAKE, (x: any) => woke.push(x));
		await a.tools.get("bash_bg")!.tool.execute("2", { command: "sleep 0.1" }, undefined, undefined, a.ctx);
		assert.deepEqual(listFor(provider, "sess-A").map((i: any) => i.id), ["sh1", "sh2"]);
		await waitUntil(() => woke.length > 0, { timeoutMs: 5000, label: "sh2 exit wake" });
		assert.deepEqual(woke, [{ id: "sh2", session: "sess-A" }]);
		assert.deepEqual(listFor(provider, "sess-A"), [{ id: "sh1", sessionId: "sess-A" }]);
		w.hit("wake_exit");

		await waitClose(a, "wa");
		assert.deepEqual(listFor(provider, "sess-A"), []);
		assert.deepEqual(listFor(provider, "sess-B"), [{ id: "sh1", sessionId: "sess-B" }]);
		await a.fire("session_shutdown");
		assert.equal(reg.providers.get(BG_PROVIDER), provider);
		assert.deepEqual(listFor(provider, "sess-B"), [{ id: "sh1", sessionId: "sess-B" }]);
		await b.fire("session_shutdown");
		assert.equal(reg.providers.size, 0);

		const c = createFakePi({ sessionId: "sess-A" });
		await shellIn(s, c, "deckhand", { fastExitMs: 0 });
		await c.fire("session_start");
		assert.equal(reg.providers.get(BG_PROVIDER), provider);
		await c.fire("session_shutdown");
		assert.equal(reg.providers.size, 0);
		w.hit("reload_safe");
	});

	// 2. Unclosed bg_wait does not outlive its run; monitored tasks excluded until watch_only stop.
	await withScope(async (s) => {
		shellEnv(s);
		setupBgRegistry(s, undefined);
		const f = createFakePi({ sessionId: "sess-A" });
		await shellIn(s, f, "deckhand", { fastExitMs: 0 });
		await f.fire("session_start");
		const provider = checkBgProviderShape((globalThis as any)[BG_REGISTRY], BG_PROVIDER, BG_WAKE);
		const bg = f.tools.get("bash_bg")!.tool.execute;
		const mon = f.tools.get("monitor")!.tool.execute;
		const stop = f.tools.get("shell_stop")!.tool.execute;

		await f.fire("agent_start");
		await f.fire("turn_start");
		await bg("1", { command: "sleep 30" }, undefined, undefined, f.ctx);
		await mon("2", { command: "sleep 30", pattern: "x" }, undefined, undefined, f.ctx);
		await bg("3", { command: "sleep 30" }, undefined, undefined, f.ctx);
		await mon("4", { id: "sh3", pattern: "ready" }, undefined, undefined, f.ctx);
		await waitOpen(f, "lost");
		assert.deepEqual(listFor(provider, "sess-A").map((i: any) => i.id), ["sh1"]);
		await stop("5", { id: "sh3", watch_only: true }, undefined, undefined, f.ctx);
		assert.deepEqual(listFor(provider, "sess-A").map((i: any) => i.id), ["sh1", "sh3"]);
		w.hit("monitored_excluded");

		// End run WITHOUT waitClose("lost").
		await f.fire("agent_end", normalEnd);
		await f.fire("agent_settled", { aborted: false });
		assert.deepEqual(listFor(provider, "sess-A"), []);
		await f.fire("agent_start");
		await f.fire("turn_start");
		assert.deepEqual(listFor(provider, "sess-A"), []);
		await bg("6", { command: "echo next-run" }, undefined, undefined, f.ctx);
		await exitedAll(f, "sh4 exit", 3);
		await waitClose(f, "other");
		assert.equal(f.sent.length, 0);
		await f.fire("turn_end");
		await f.fire("agent_end", normalEnd);
		assert.equal(f.sent.length, 1);
		assert.deepEqual(f.sent[0].options, { triggerTurn: true, deliverAs: "followUp" });
		assert.match(f.sent[0].content, /next-run/);
		w.hit("unclosed_wait");
	});

	// 3. Unknown/broken registries are left untouched and shell works normally.
	for (const registry of [{ version: 2, providers: new Map() }, { version: 1, providers: {} }, "not a registry"]) {
		await withScope(async (s) => {
			shellEnv(s);
			setupBgRegistry(s, registry);
			const f = createFakePi({ sessionId: "sess-A" });
			await shellIn(s, f, "deckhand", { fastExitMs: 0 });
			await f.fire("session_start");
			assert.ok(f.tools.has("bash_bg"));
			assert.equal((globalThis as any)[BG_REGISTRY], registry);
			if (registry instanceof Object && (registry as any).providers instanceof Map) assert.equal((registry as any).providers.size, 0);
			await f.fire("agent_start");
			await f.fire("turn_start");
			await f.tools.get("bash_bg")!.tool.execute("1", { command: "echo still-works" }, undefined, undefined, f.ctx);
			await exitedAll(f, "sh1 exit");
			await f.fire("agent_end", normalEnd);
			assert.equal(f.sent.length, 1);
			assert.match(f.sent[0].content, /still-works/);
		});
	}
	w.hit("broken_registry");
	w.assertAllHit("bg_wait provider core");
});

test("shell bg_wait provider: combined steer batching, Esc queue-clear recovery, Esc mid-wait no-steer, and headless agent_end hold", async () => {
	const { BG_PROVIDER } = await import("../extensions/shell/index.ts");
	const w = witnesses(["combined_steer", "queued_steer_hold", "no_wait_followup", "esc_cleared_steer", "esc_mid_wait", "headless_hold"]);

	// 1. Combined steer on waitClose, queued-steer deferral across two bg_waits, no duplicate at agent_end, normal followUp next run.
	await withScope(async (s) => {
		shellEnv(s);
		setupBgRegistry(s, undefined);
		const f = createFakePi({ sessionId: "sess-A", hasUI: false });
		await shellIn(s, f, "deckhand", { fastExitMs: 0 });
		await f.fire("session_start");
		const bg = f.tools.get("bash_bg")!.tool.execute;
		await f.fire("agent_start");
		await f.fire("turn_start");

		await bg("1", { command: "echo early" }, undefined, undefined, f.ctx);
		await exitedAll(f, "sh1 exit");
		await bg("2", { command: "sleep 0.1; echo built-ok" }, undefined, undefined, f.ctx);
		await bg("3", { command: "sleep 0.2; echo tests-ok; exit 3" }, undefined, undefined, f.ctx);
		await waitOpen(f, "w1");
		assert.equal(f.sent.length, 0);
		await exitedAll(f, "sh2+sh3 exit");
		assert.equal(f.sent.length, 0);
		await waitClose(f, "w1");
		assert.equal(f.sent.length, 1);
		assert.deepEqual(f.sent[0].options, { triggerTurn: true, deliverAs: "steer" });
		assert.match(f.sent[0].content, /^3 background shells finished: sh1, sh2, sh3\n/);
		assert.match(f.sent[0].content, /sh2 exited with code 0 [^\n]*\nOutput: [^\n]*sh2\.log\nLast lines:\nbuilt-ok/);
		assert.match(f.sent[0].content, /sh3 exited with code 3 [^\n]*\nOutput: [^\n]*sh3\.log\nLast lines:\ntests-ok/);
		assert.match(f.sent[0].content, /sh1 exited with code 0/);
		w.hit("combined_steer");

		await waitOpen(f, "w2");
		await bg("4", { command: "echo four" }, undefined, undefined, f.ctx);
		await exitedAll(f, "sh4 exit");
		await waitClose(f, "w2");
		assert.equal(f.sent.length, 1, "first steer still queued -> held");
		await f.fire("turn_end");
		await injected(f, 0);
		await f.fire("turn_start");
		await bg("5", { command: "sleep 0.1; echo five" }, undefined, undefined, f.ctx);
		await waitOpen(f, "w3");
		await exitedAll(f, "sh5 exit");
		await waitClose(f, "w3");
		assert.equal(f.sent.length, 2);
		assert.deepEqual(f.sent[1].options, { triggerTurn: true, deliverAs: "steer" });
		assert.match(f.sent[1].content, /^2 background shells finished: sh4, sh5\n/);
		await f.fire("turn_end");
		await injected(f, 1);
		await f.fire("turn_start");
		await f.fire("turn_end");
		await f.fire("agent_end", normalEnd);
		assert.equal(f.sent.length, 2, "no duplicate followUp");
		w.hit("queued_steer_hold");

		await f.fire("agent_settled", { aborted: false });
		await f.fire("agent_start");
		await f.fire("turn_start");
		await bg("6", { command: "echo held" }, undefined, undefined, f.ctx);
		await exitedAll(f, "sh6 exit");
		await f.fire("tool_execution_end", { toolName: "bash", toolCallId: "b1" });
		assert.equal(f.sent.length, 2);
		await f.fire("turn_end");
		await f.fire("agent_end", normalEnd);
		assert.equal(f.sent.length, 3);
		assert.deepEqual(f.sent[2].options, { triggerTurn: true, deliverAs: "followUp" });
		assert.match(f.sent[2].content, /sh6 exited with code 0/);
		w.hit("no_wait_followup");
	});

	// 2. Steer cleared by Esc is appended at aborted settle (triggerTurn: false); next headless run still waits at agent_end.
	await withScope(async (s) => {
		shellEnv(s);
		setupBgRegistry(s, undefined);
		const f = createFakePi({ sessionId: "sess-A", hasUI: false });
		await shellIn(s, f, "deckhand", { fastExitMs: 0 });
		await f.fire("session_start");
		const provider = (globalThis as any)[BG_REGISTRY].providers.get(BG_PROVIDER);
		const bg = f.tools.get("bash_bg")!.tool.execute;

		await f.fire("agent_start");
		await f.fire("turn_start");
		await bg("1", { command: "sleep 0.1; echo lost-on-esc" }, undefined, undefined, f.ctx);
		await waitOpen(f, "w1");
		await exitedAll(f, "sh1 exit");
		await waitClose(f, "w1");
		assert.equal(f.sent.length, 1);
		assert.deepEqual(f.sent[0].options, { triggerTurn: true, deliverAs: "steer" });
		await f.fire("turn_end");
		await f.fire("agent_end", abortedEnd);
		await f.fire("agent_settled", { aborted: true });
		assert.equal(f.sent.length, 2);
		assert.deepEqual(f.sent[1].options, { triggerTurn: false });
		assert.match(f.sent[1].content, /sh1 exited with code 0[\s\S]*lost-on-esc/);
		await injected(f, 1);
		w.hit("esc_cleared_steer");

		// Next headless run: bg_wait closes while task still running -> provider lists empty for drain, shell's own agent_end waits.
		await f.fire("agent_start");
		await f.fire("turn_start");
		await bg("2", { command: "sleep 0.3; echo next-done" }, undefined, undefined, f.ctx);
		await waitOpen(f, "w2");
		assert.equal(listFor(provider, "sess-A").length, 1);
		await waitClose(f, "w2");
		await f.fire("turn_end");
		assert.deepEqual(listFor(provider, "sess-A"), [], "pi-subagents drain sees nothing");
		const t0 = Date.now();
		await f.fire("agent_end", normalEnd);
		assert.ok(Date.now() - t0 >= 180, "headless hold waited for sh2");
		assert.equal(f.sent.length, 3);
		assert.deepEqual(f.sent[2].options, { triggerTurn: true, deliverAs: "followUp" });
		assert.match(f.sent[2].content, /next-done/);
		w.hit("headless_hold");
	});

	// 3. Esc while bg_wait is open: no steer on waitClose, single append at aborted settle.
	await withScope(async (s) => {
		shellEnv(s);
		setupBgRegistry(s, undefined);
		const f = createFakePi({ sessionId: "sess-A" });
		await shellIn(s, f, "deckhand", { fastExitMs: 0 });
		await f.fire("session_start");
		await f.fire("agent_start");
		await f.fire("turn_start");
		const run = new AbortController();
		f.ctx.signal = run.signal;
		await f.tools.get("bash_bg")!.tool.execute("1", { command: "sleep 0.1; echo held-at-esc" }, undefined, undefined, f.ctx);
		await waitOpen(f, "w1");
		await exitedAll(f, "sh1 exit");
		assert.equal(f.sent.length, 0);
		run.abort();
		await waitClose(f, "w1");
		assert.equal(f.sent.length, 0, "no steer into aborting run");
		await f.fire("turn_end");
		await f.fire("agent_end", abortedEnd);
		await f.fire("agent_settled", { aborted: true });
		assert.equal(f.sent.length, 1);
		assert.deepEqual(f.sent[0].options, { triggerTurn: false });
		assert.match(f.sent[0].content, /sh1 exited with code 0[\s\S]*held-at-esc/);
		w.hit("esc_mid_wait");
	});

	w.assertAllHit("bg_wait steer/esc");
});

// With PI_SUBAGENTS_DIR set to an installed pi-subagents package, exercises real pi-subagents code against our provider.
const SUBAGENTS = process.env.PI_SUBAGENTS_DIR ?? "";
const noSubagents = !SUBAGENTS || !existsSync(path.join(SUBAGENTS, "src/api/background-work.js")) ? "PI_SUBAGENTS_DIR (an installed pi-subagents) not set" : false;
test("shell bg_wait provider: pi-subagents' own registry, bg_wait and agent_end drain take it, scoped to the session", { skip: noSubagents }, async () => {
	const bgWork = await import(path.join(SUBAGENTS, "src/api/background-work.js"));
	const { waitForSubagents } = await import(path.join(SUBAGENTS, "src/runs/background/subagent-wait.js"));
	const { drainOutstandingWork } = await import(path.join(SUBAGENTS, "src/runs/background/auto-drain.js"));
	await withScope(async (s) => {
		const runs = s.tempDir("dh-subagents-");
		shellEnv(s);
		setupBgRegistry(s, undefined);
		const f = createFakePi({ sessionId: "sess-A", hasUI: false });
		await shellIn(s, f, "deckhand", { fastExitMs: 0 });
		await f.fire("session_start");
		await f.fire("agent_start");
		await f.fire("turn_start");
		const bg = f.tools.get("bash_bg")!.tool.execute;
		await bg("1", { command: "sleep 30" }, undefined, undefined, f.ctx);
		assert.deepEqual(bgWork.listBackgroundWorkWakeChannels(), ["deckhand-shell:task-ended"]);
		assert.deepEqual(bgWork.snapshotBackgroundWork(["/sessions/a.jsonl", "sess-A"]).items, []);
		await waitOpen(f, "w0");
		assert.deepEqual(bgWork.snapshotBackgroundWork(["/sessions/a.jsonl", "sess-A"]), {
			providers: ["deckhand-shell"],
			items: [{ provider: "deckhand-shell", id: "sh1", sessionId: "sess-A" }],
		});
		assert.deepEqual(bgWork.snapshotBackgroundWork(["/sessions/b.jsonl", "sess-B"]).items, []);
		await waitClose(f, "w0");

		const deps = { state: { currentSessionId: "/sessions/a.jsonl", supervisorOwnerSessionId: "sess-A" }, events: f.events, asyncDirRoot: path.join(runs, "async"), resultsDir: path.join(runs, "results"), pollIntervalMs: 60_000, stopOnAttention: false };
		await bg("2", { command: "sleep 0.25; echo built-ok" }, undefined, undefined, f.ctx);
		const t0 = Date.now();
		await waitOpen(f, "w1");
		const res = await waitForSubagents({ stopOnAttention: false, timeoutMs: 20_000 }, undefined, deps);
		await waitClose(f, "w1");
		assert.ok(Date.now() - t0 < 5000);
		assert.ok(!res.isError, JSON.stringify(res.content));
		assert.match(res.content[0].text, /1 provider item\(s\) finished/);
		assert.equal(f.sent.length, 1);
		assert.deepEqual(f.sent[0].options, { triggerTurn: true, deliverAs: "steer" });
		assert.match(f.sent[0].content, /sh2 exited with code 0[\s\S]*built-ok/);
		await injected(f, 0);

		await f.fire("turn_end");
		const d0 = Date.now();
		await drainOutstandingWork({ ...deps, timeoutMs: 20_000 });
		assert.ok(Date.now() - d0 < 2000);

		await f.fire("session_shutdown");
		assert.deepEqual(bgWork.snapshotBackgroundWork(["sess-A"]), { providers: [], items: [] });
	});
});

// ---- Notes extension ----

test("notes: threshold cadence, compaction re-arm, PI_KIT_NOTES_DIR/REMIND_PERCENT, no hardcoded paths, and CAPS_CLAIM step-back", async () => {
	const src = readFileSync(path.join(ROOT, "extensions/notes/index.ts"), "utf8");
	assert.doesNotMatch(src, /\/Users\/|~\/|workspace|Notes\//, "no user-specific path");

	const w = witnesses(["cadence", "notes_dir_set", "notes_dir_unset", "threshold_raised", "threshold_off", "claim_step_back"]);

	// 1. Default 75% threshold, tool-turn requirement, once until compaction, agent_end fallback.
	await withScope(async (s) => {
		const f = createFakePi();
		await notesIn(s, f);
		assert.deepEqual(f.emitted.find(([e]) => e === CAPS_QUERY)?.[1], { from: "deckhand", capabilities: [NOTES_CAP] });
		f.setPercent(80);
		await f.fire("turn_end", { toolResults: [] });
		await f.fire("turn_start");
		assert.equal(f.sent.length, 0);
		await f.fire("turn_end", toolTurn);
		assert.equal(f.sent.length, 0);
		await f.fire("turn_start");
		assert.equal(f.sent.length, 1);
		assert.deepEqual(f.sent[0].options, { triggerTurn: false });
		assert.equal(f.sent[0].customType, "deckhand-notes");
		await f.fire("turn_end", toolTurn);
		await f.fire("agent_end");
		assert.equal(f.sent.length, 1);
		await f.fire("session_compact");
		await f.fire("turn_end", toolTurn);
		await f.fire("agent_end");
		assert.equal(f.sent.length, 2);
		w.hit("cadence");
	});

	// 2. PI_KIT_NOTES_DIR wording matrix + PI_KIT_NOTES_REMIND_PERCENT thresholds + CAPS_CLAIM step-back.
	for (const [id, dir, want] of [
		["notes_dir_set", "/n/notes", /session note \(in \/n\/notes\), rewrite/],
		["notes_dir_unset", undefined, /session note, rewrite/],
	] as const) {
		await withScope(async (s) => {
			const f = createFakePi();
			await notesIn(s, f);
			f.setPercent(76);
			await f.fire("turn_end", toolTurn);
			s.env({ PI_KIT_NOTES_DIR: dir });
			await f.fire("turn_start");
			assert.match(f.sent[0].content, want);
			w.hit(id);
		});
	}
	for (const [id, pctEnv, usage] of [["threshold_raised", "90", 80], ["threshold_off", "0", 99]] as const) {
		await withScope(async (s) => {
			const f = createFakePi();
			await notesIn(s, f, { PI_KIT_NOTES_REMIND_PERCENT: pctEnv });
			f.setPercent(usage);
			await f.fire("turn_end", toolTurn);
			await f.fire("turn_start");
			assert.equal(f.sent.length, 0);
			w.hit(id);
		});
	}
	await withScope(async (s) => {
		const f = createFakePi();
		await notesIn(s, f);
		f.events.emit(CAPS_CLAIM, { capability: NOTES_CAP, owner: "other" });
		f.setPercent(80);
		await f.fire("turn_end", toolTurn);
		await f.fire("turn_start");
		assert.equal(f.sent.length, 0);
		w.hit("claim_step_back");
	});

	w.assertAllHit("notes");
});
