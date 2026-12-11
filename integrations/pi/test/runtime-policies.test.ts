// Unit tests for pi runtime policies state machine:
// node --test test/runtime-policies.test.ts (Node 22.18+ strips the types; never runs pi).
import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { registerHooks } from "node:module";
import { describe, it } from "node:test";
import { browserRefusal, CONTROL_EVENT, CONTROL_READY } from "../lib/protocol.ts";
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { createRuntimePolicyTracker, matchCommandGuard, normalizeToolArgs, sanitizeActivePolicies } from "../lib/runtime-policies.ts";

const stubs: Record<string, string> = {
	typebox: "export const Type = new Proxy({}, { get: () => (...a) => ({}) });",
	"@earendil-works/pi-coding-agent": 'export const getAgentDir = () => "/tmp";',
};
registerHooks({ resolve: (spec, ctx, next) => (spec in stubs ? { url: `data:text/javascript,${encodeURIComponent(stubs[spec])}`, shortCircuit: true } : next(spec, ctx)) });

const ENV_KEYS = ["PI_KIT_NOTES_DIR", "DECKHAND_CONTROL_TOKEN", "DECKHAND_JOB", "DECKHAND_RUN_DIR", "PI_SUBAGENT_CHILD", "PI_KIT_READONLY"] as const;

async function withEnv<T>(env: Partial<Record<(typeof ENV_KEYS)[number], string>>, fn: () => T | Promise<T>): Promise<T> {
	const saved = Object.fromEntries(ENV_KEYS.map((k) => [k, process.env[k]]));
	const syms = [
		Symbol.for("deckhand.token.DECKHAND_CONTROL_TOKEN"),
		Symbol.for("deckhand.env.DECKHAND_JOB"),
		Symbol.for("deckhand.env.DECKHAND_RUN_DIR"),
	];
	const savedSyms = syms.map((s) => (globalThis as any)[s]);
	for (const k of ENV_KEYS) delete process.env[k];
	for (const s of syms) (globalThis as any)[s] = undefined;
	for (const [k, v] of Object.entries(env)) if (v !== undefined) process.env[k] = v;
	try {
		return await fn();
	} finally {
		for (const k of ENV_KEYS) saved[k] === undefined ? delete process.env[k] : (process.env[k] = saved[k]);
		syms.forEach((s, i) => ((globalThis as any)[s] = savedSyms[i]));
	}
}

describe("runtime-policies state machine", () => {
	it("normalizes tool args canonically regardless of key order", () => {
		const a = normalizeToolArgs({ b: 2, a: 1, nested: { y: true, x: "hi" } });
		const b = normalizeToolArgs({ nested: { x: "hi", y: true }, a: 1, b: 2 });
		assert.equal(a, b);
	});

	it("fires error_streak_redirect at threshold, resets on success, and enforces max_triggers_per_session", () => {
		const tracker = createRuntimePolicyTracker();
		tracker.setPolicies([
			{
				id: "pol_err",
				kind: "error_streak_redirect",
				threshold: 3,
				max_triggers_per_session: 2,
				nudge_text: "Vetted error streak nudge",
			},
		]);

		// 2 errors followed by success resets the streak.
		assert.deepEqual(tracker.onToolResult("bash", { command: "test 1" }, true), []);
		assert.deepEqual(tracker.onToolResult("bash", { command: "test 2" }, true), []);
		assert.deepEqual(tracker.onToolResult("bash", { command: "test 3" }, false), []);
		assert.deepEqual(tracker.onToolResult("bash", { command: "test 4" }, true), []);
		assert.deepEqual(tracker.onToolResult("bash", { command: "test 5" }, true), []);

		// 3rd consecutive error triggers #1 (not yet autoPaused).
		const t1 = tracker.onToolResult("bash", { command: "test 6" }, true);
		assert.equal(t1.length, 1);
		assert.deepEqual(t1[0], {
			policyId: "pol_err",
			kind: "error_streak_redirect",
			nudgeText: "Vetted error streak nudge",
			triggersInSession: 1,
			autoPaused: false,
		});

		// Streak reset after trigger; next 2 errors do not fire, 3rd fires #2 with autoPaused=true.
		assert.deepEqual(tracker.onToolResult("bash", { command: "a" }, true), []);
		assert.deepEqual(tracker.onToolResult("bash", { command: "b" }, true), []);
		const t2 = tracker.onToolResult("bash", { command: "c" }, true);
		assert.equal(t2.length, 1);
		assert.equal(t2[0].triggersInSession, 2);
		assert.equal(t2[0].autoPaused, true);

		// Auto-paused for rest of session even after a new user prompt and another 3 errors.
		tracker.onUserPrompt();
		assert.deepEqual(tracker.onToolResult("bash", { command: "d" }, true), []);
		assert.deepEqual(tracker.onToolResult("bash", { command: "e" }, true), []);
		assert.deepEqual(tracker.onToolResult("bash", { command: "f" }, true), []);
		assert.equal(tracker.getTriggerCount("pol_err"), 2);
	});

	it("fires exact_retry_blocker on identical (toolName, normalizedArgs) and resets on different call or user prompt", () => {
		const tracker = createRuntimePolicyTracker();
		tracker.setPolicies([
			{
				id: "pol_retry",
				kind: "exact_retry_blocker",
				threshold: 3,
				max_triggers_per_session: 3,
				nudge_text: "Vetted exact retry nudge",
			},
		]);

		// 2 identical calls (different key order), then a different call -> resets.
		assert.deepEqual(tracker.onToolResult("read", { path: "a.ts", line: 1 }, false), []);
		assert.deepEqual(tracker.onToolResult("read", { line: 1, path: "a.ts" }, false), []);
		assert.deepEqual(tracker.onToolResult("read", { path: "b.ts", line: 1 }, false), []);

		// 2 identical calls, then user prompt -> resets.
		assert.deepEqual(tracker.onToolResult("read", { path: "b.ts", line: 1 }, false), []);
		tracker.onUserPrompt();
		assert.deepEqual(tracker.onToolResult("read", { path: "b.ts", line: 1 }, false), []);
		assert.deepEqual(tracker.onToolResult("read", { line: 1, path: "b.ts" }, false), []);

		// 3rd identical call triggers.
		const trig = tracker.onToolResult("read", { path: "b.ts", line: 1 }, false);
		assert.equal(trig.length, 1);
		assert.deepEqual(trig[0], {
			policyId: "pol_retry",
			kind: "exact_retry_blocker",
			nudgeText: "Vetted exact retry nudge",
			triggersInSession: 1,
			autoPaused: false,
		});
	});

	it("preserves per-session trigger counts across setPolicies refresh and ignores invalid policy kinds", () => {
		const sanitized = sanitizeActivePolicies([
			{ id: "bad", kind: "pre_stop_verify", threshold: 2, max_triggers_per_session: 2, nudge_text: "nope" },
			{ id: "ok", kind: "exact_retry_blocker", threshold: 2, max_triggers_per_session: 2, nudge_text: "ok nudge" },
		]);
		assert.equal(sanitized.length, 1);
		assert.equal(sanitized[0].id, "ok");

		const tracker = createRuntimePolicyTracker();
		tracker.setPolicies(sanitized);
		assert.deepEqual(tracker.onToolResult("bash", { cmd: "ls" }, false), []);
		assert.equal(tracker.onToolResult("bash", { cmd: "ls" }, false).length, 1);

		// Refresh policies (e.g. model change) — count stays at 1.
		tracker.setPolicies(sanitized);
		assert.equal(tracker.getTriggerCount("ok"), 1);
		assert.deepEqual(tracker.onToolResult("bash", { cmd: "ls" }, false), []);
		const second = tracker.onToolResult("bash", { cmd: "ls" }, false);
		assert.equal(second.length, 1);
		assert.equal(second[0].autoPaused, true);
	});

	it("hashes full canonical inputs with SHA-256 so 5 KB+ writes to different paths never collide", () => {
		const tracker = createRuntimePolicyTracker();
		tracker.setPolicies([
			{
				id: "pol_retry",
				kind: "exact_retry_blocker",
				threshold: 2,
				max_triggers_per_session: 3,
				nudge_text: "Vetted exact retry nudge",
			},
		]);

		const boilerplate = "x".repeat(5120);
		assert.deepEqual(tracker.onToolResult("write", { content: boilerplate, path: "file-a.ts" }, false), []);
		assert.deepEqual(tracker.onToolResult("write", { content: boilerplate, path: "file-b.ts" }, false), []);
		assert.equal(tracker.getTriggerCount("pol_retry"), 0);

		// Two identical 5 KB calls to the exact same path DO trigger.
		const trig = tracker.onToolResult("write", { path: "file-b.ts", content: boilerplate }, false);
		assert.equal(trig.length, 1);
		assert.equal(trig[0].policyId, "pol_retry");
	});

	it("allows only policy_active and policy_trigger_record over the pi bridge", () => {
		assert.equal(browserRefusal({ type: "policy_active", model: "qwen3.5" }), undefined);
		assert.equal(browserRefusal({ type: "policy_trigger_record", policy_id: "pol_1" }), undefined);
		assert.ok(browserRefusal({ type: "policy_set", id: "pol_1", kind: "error_streak_redirect" }));
		assert.ok(browserRefusal({ type: "policy_list" }));
		assert.ok(browserRefusal({ type: "policy_check", kind: "error_streak_redirect" }));
		assert.ok(browserRefusal({ type: "policy_suggest" }));
	});

	it("memory extension delivers steer nudges, ignores nested parentToolCallId, and refreshes policies on before_agent_start", async () => {
		await withEnv({}, async () => {
			const loadMemory = (await import(`../extensions/memory/index.ts?${Math.random()}`)).default;

			const ee = new EventEmitter();
			const hooks: Record<string, Function[]> = {};
			const sentMessages: Array<{ msg: any; opts: any }> = [];
			const recorded: any[] = [];
			let activePolicies: any[] = [
				{
					id: "pol_err",
					kind: "error_streak_redirect",
					threshold: 2,
					max_triggers_per_session: 3,
					nudge_text: "Steer nudge text",
				},
			];

			const fakePi: any = {
				events: {
					on: (ev: string, fn: (...a: any[]) => void) => {
						ee.on(ev, fn);
						return () => ee.off(ev, fn);
					},
					emit: (ev: string, ...a: any[]) => ee.emit(ev, ...a),
				},
				on: (ev: string, fn: Function) => {
					(hooks[ev] ??= []).push(fn);
				},
				registerTool: () => {},
				getAllTools: () => [],
				sendMessage: async (msg: any, opts: any) => {
					sentMessages.push({ msg, opts });
				},
			};

			loadMemory(fakePi);

			fakePi.events.on(CONTROL_EVENT, (req: any) => {
				if (req.command.type === "policy_active") {
					fakePi.events.emit(`${CONTROL_EVENT}:reply:${req.requestId}`, {
						result: { ok: true, data: { policies: activePolicies } },
					});
				} else if (req.command.type === "policy_trigger_record") {
					recorded.push(req.command);
					fakePi.events.emit(`${CONTROL_EVENT}:reply:${req.requestId}`, {
						result: { ok: true, data: { recorded: true } },
					});
				} else if (req.command.type === "memory_loaded") {
					fakePi.events.emit(`${CONTROL_EVENT}:reply:${req.requestId}`, {
						result: { ok: true, data: { enabled: false, context: "" } },
					});
				} else if (req.command.type === "memory_recall") {
					fakePi.events.emit(`${CONTROL_EVENT}:reply:${req.requestId}`, {
						result: { ok: true, data: { context: "" } },
					});
				}
			});
			fakePi.events.emit(CONTROL_READY, true);

			const onStart = hooks["session_start"]?.[0];
			const onToolResult = hooks["tool_result"]?.[0];
			const onBeforeStart = hooks["before_agent_start"]?.[0];
			assert.ok(onStart && onToolResult && onBeforeStart, "extension must register session_start, tool_result, and before_agent_start");

			onStart({}, { model: { id: "qwen3.5" } });
			await new Promise((r) => setTimeout(r, 10));

			// Nested tool calls with parentToolCallId must be ignored.
			onToolResult({ toolName: "bash", input: { cmd: "x" }, isError: true, parentToolCallId: "parent_1" });
			onToolResult({ toolName: "bash", input: { cmd: "x" }, isError: true, parentToolCallId: "parent_1" });
			assert.equal(sentMessages.length, 0);

			// Two top-level errors trigger steer delivery via sendMessage.
			onToolResult({ toolName: "bash", input: { cmd: "x" }, isError: true });
			onToolResult({ toolName: "bash", input: { cmd: "y" }, isError: true });
			await new Promise((r) => setTimeout(r, 10));
			assert.equal(sentMessages.length, 1);
			assert.equal(sentMessages[0].msg.customType, "deckhand-policy-nudge");
			assert.equal(sentMessages[0].msg.content, "Steer nudge text");
			assert.deepEqual(sentMessages[0].opts, { deliverAs: "steer" });
			assert.equal(recorded.length, 1);
			assert.equal(recorded[0].policy_id, "pol_err");

			// Disabling policy on core takes effect on the next before_agent_start refresh!
			activePolicies = [];
			await onBeforeStart({ prompt: "try again", systemPrompt: "" }, { model: { id: "qwen3.5" } });
			await new Promise((r) => setTimeout(r, 10));
			onToolResult({ toolName: "bash", input: { cmd: "a" }, isError: true });
			onToolResult({ toolName: "bash", input: { cmd: "b" }, isError: true });
			await new Promise((r) => setTimeout(r, 10));
			assert.equal(sentMessages.length, 1, "disabled policy must not fire after before_agent_start refresh");
		});
	});
});

describe("command_guard policies in pi", () => {
	const SLEEP_NUDGE = "Deckhand guardrail (no_foreground_sleep): Long waits cost a model step per check.";
	const sleepPolicy = (shadow: boolean, id = "pol-sleep-sh") => ({
		id, kind: "command_guard", rule: "no_foreground_sleep", threshold: 1, max_triggers_per_session: 2, shadow_mode: shadow, shadow_until_ts: 0, nudge_text: SLEEP_NUDGE,
	});

	it("matches no_foreground_sleep as core and the Claude hook do (shared fixture)", () => {
		const cases = JSON.parse(readFileSync(new URL("./fixtures/no-foreground-sleep.json", import.meta.url), "utf8"));
		for (const c of cases.match) assert.equal(matchCommandGuard("no_foreground_sleep", c), true, c);
		for (const c of cases.no_match) assert.equal(matchCommandGuard("no_foreground_sleep", c), false, c);
	});

	it("ports core's other vetted rules (its test cases)", () => {
		for (const c of ["grep -rn foo src/", "FOO=1 BAR=\"a b\" grep -i baz .", "env -u LANG LC_ALL=C grep foo file", "sudo -E grep foo /etc/hosts", "cat foo.txt | grep bar", "ls || egrep 'a|b' file", "echo $(grep foo bar)", "x=`grep foo bar`", "echo ${FOO:-bar} | grep baz", "cat <<EOF\nIt's a test\nEOF\ngrep foo bar", "echo $((1<<2))\ngrep foo bar"])
			assert.equal(matchCommandGuard("prefer_rg_over_grep", c), true, c);
		for (const c of ["rg -n foo src/", "git log --grep=foo", "echo grep", 'echo "grep -rn foo src/"', "pgrep -f deckhand", "# grep -rn foo", "rg foo # instead of grep", "cat <<EOF\ngrep -rn foo src/\nEOF", 'cat <<< "grep foo"'])
			assert.equal(matchCommandGuard("prefer_rg_over_grep", c), false, c);
		assert.equal(matchCommandGuard("prefer_fd_over_find", "cd repo && /usr/bin/find src -type f"), true);
		assert.equal(matchCommandGuard("prefer_fd_over_find", "rg --files src/"), false);
		for (const c of ["git push", "git -C /repo --no-pager push -u origin feat", "/usr/bin/git -c user.name=test push", "echo ${#a} && git push"]) assert.equal(matchCommandGuard("require_tests_before_push", c), true, c);
		for (const c of ["git push --dry-run origin main", "git push -n origin main", 'git commit -m "run tests before git push"', "cat <<-EOF\n\tgit push origin main\n\tEOF"]) assert.equal(matchCommandGuard("require_tests_before_push", c), false, c);
		assert.equal(matchCommandGuard("unknown_rule", "grep foo bar"), false);
	});

	it("tracker: reports hits without counting them; confirmTrigger counts toward the cap; bash_bg and other tools never count", () => {
		const tr = createRuntimePolicyTracker();
		tr.setPolicies([sleepPolicy(true), { ...sleepPolicy(false), rule: "bogus" }]);
		assert.equal(tr.getPolicies().length, 1, "unknown rule dropped");
		assert.deepEqual(tr.onToolCall("bash", { command: "sleep 60" }), [{ policyId: "pol-sleep-sh", kind: "command_guard", nudgeText: SLEEP_NUDGE, triggersInSession: 1, autoPaused: false, shadow: true }]);
		assert.deepEqual(tr.onToolCall("bash_bg", { command: "sleep 60" }), []);
		assert.deepEqual(tr.onToolCall("bash", { command: "sleep 5" }), []);
		assert.deepEqual(tr.onToolCall("read", { path: "sleep 60" }), []);
		tr.setPolicies([sleepPolicy(false, "pol-sleep")]);
		const shape = (h: any[]) => h.map((e) => [e.triggersInSession, e.autoPaused, e.shadow ?? false, e.maxTriggers]);
		assert.deepEqual(shape(tr.onToolCall("bash", { command: "sleep 20; tail x" })), [[1, false, false, 2]]);
		assert.deepEqual(shape(tr.onToolCall("bash", { command: "sleep 20; tail x" })), [[1, false, false, 2]], "an unconfirmed hit is not counted");
		tr.confirmTrigger("pol-sleep");
		assert.deepEqual(shape(tr.onToolCall("bash", { command: "sleep 20; tail x" })), [[2, true, false, 2]]);
		tr.confirmTrigger("pol-sleep");
		assert.deepEqual(tr.onToolCall("bash", { command: "sleep 20; tail x" }), [], "capped");
		// The loop-breakers ignore command_guard policies.
		assert.deepEqual(tr.onToolResult("bash", { command: "sleep 60" }, true), []);
	});

	it("memory extension: records first and nudges only when core's reply allows it (as the Claude hook)", async () => {
		await withEnv({}, async () => {
			const loadMemory = (await import(`../extensions/memory/index.ts?${Math.random()}`)).default;
			const ee = new EventEmitter();
			const hooks: Record<string, Function[]> = {};
			const sent: any[] = [];
			const recorded: any[] = [];
			let active: any[] = [sleepPolicy(true)];
			let reply: any = { ok: true, data: { recorded: true, capped: false, shadow: false } };
			const fakePi: any = {
				events: { on: (ev: string, fn: (...a: any[]) => void) => (ee.on(ev, fn), () => ee.off(ev, fn)), emit: (ev: string, ...a: any[]) => ee.emit(ev, ...a) },
				on: (ev: string, fn: Function) => { (hooks[ev] ??= []).push(fn); },
				registerTool: () => {},
				getAllTools: () => [],
				sendMessage: async (msg: any) => { sent.push(msg); },
			};
			loadMemory(fakePi);
			fakePi.events.on(CONTROL_EVENT, (req: any) => {
				const t = req.command.type;
				if (t === "policy_trigger_record") {
					recorded.push(req.command);
					fakePi.events.emit(`${CONTROL_EVENT}:reply:${req.requestId}`, { result: reply });
					return;
				}
				const data = t === "policy_active" ? { policies: active } : t === "memory_loaded" ? { enabled: false, context: "" } : { context: "", recorded: true };
				fakePi.events.emit(`${CONTROL_EVENT}:reply:${req.requestId}`, { result: { ok: true, data } });
			});
			fakePi.events.emit(CONTROL_READY, true);
			const settle = () => new Promise((r) => setTimeout(r, 10));
			const onToolCall = hooks["tool_call"]?.[0];
			assert.ok(onToolCall, "memory registers tool_call");
			hooks["session_start"][0]({}, { model: { id: "m" } });
			await settle();

			// A shadow policy: recorded, never nudged.
			assert.equal(onToolCall({ toolName: "bash", input: { command: "sleep 60; tail x" } }), undefined, "never blocks");
			onToolCall({ toolName: "bash_bg", input: { command: "sleep 60" } });
			onToolCall({ toolName: "bash", input: { command: "sleep 60" }, parentToolCallId: "p1" });
			await settle();
			assert.deepEqual(recorded, [{ type: "policy_trigger_record", policy_id: "pol-sleep-sh", triggers_in_session: 1, auto_paused: false, shadow: true }]);
			assert.equal(sent.length, 0, "shadow: no nudge");

			active = [sleepPolicy(false, "pol-sleep")];
			await hooks["before_agent_start"][0]({ prompt: "go", systemPrompt: "" }, { model: { id: "m" } });
			await settle();
			const hit = async () => { recorded.length = 0; onToolCall({ toolName: "bash", input: { command: "for i in 1 2; do sleep 30; done" } }); await settle(); };

			// core says no (capped, not recorded, shadow, an error, or auto-paused past the cap): no nudge, nothing counted
			for (const r of [{ ok: true, data: { recorded: true, capped: true } }, { ok: true, data: { recorded: false } }, { ok: true, data: { recorded: true, shadow: true } }, { ok: false, error: "x" }, { ok: true, data: { recorded: true, auto_paused: true, triggers_in_session: 3 } }]) {
				reply = r;
				await hit();
				assert.equal(recorded.length, 1, "recorded first");
				assert.equal(sent.length, 0, `no nudge for ${JSON.stringify(r)}`);
			}
			assert.deepEqual(recorded[0], { type: "policy_trigger_record", policy_id: "pol-sleep", triggers_in_session: 1, auto_paused: false, shadow: false }, "a refused hit was not counted");

			// core says yes: a nudge, counted toward the cap of 2
			reply = { ok: true, data: { recorded: true, capped: false, shadow: false } };
			await hit();
			assert.equal(sent.length, 1);
			assert.equal(sent[0].customType, "deckhand-policy-nudge");
			assert.equal(sent[0].content, SLEEP_NUDGE);
			reply = { ok: true, data: { recorded: true, auto_paused: true, triggers_in_session: 2 } };
			await hit();
			assert.deepEqual([recorded[0].triggers_in_session, recorded[0].auto_paused, sent.length], [2, true, 2], "the last allowed trigger");
			await hit();
			assert.deepEqual([recorded.length, sent.length], [0, 2], "past the cap: neither recorded nor nudged");
		});
	});

	it("memory extension: a core reply that arrives after a session reset is dropped (no nudge, not counted)", async () => {
		await withEnv({}, async () => {
			const loadMemory = (await import(`../extensions/memory/index.ts?${Math.random()}`)).default;
			const ee = new EventEmitter();
			const hooks: Record<string, Function[]> = {};
			const sent: any[] = [];
			const recorded: any[] = [];
			const held: (() => void)[] = [];
			const fakePi: any = {
				events: { on: (ev: string, fn: (...a: any[]) => void) => (ee.on(ev, fn), () => ee.off(ev, fn)), emit: (ev: string, ...a: any[]) => ee.emit(ev, ...a) },
				on: (ev: string, fn: Function) => { (hooks[ev] ??= []).push(fn); },
				registerTool: () => {},
				getAllTools: () => [],
				sendMessage: async (msg: any) => { sent.push(msg); },
			};
			loadMemory(fakePi);
			fakePi.events.on(CONTROL_EVENT, (req: any) => {
				const t = req.command.type;
				const answer = (data: object) => fakePi.events.emit(`${CONTROL_EVENT}:reply:${req.requestId}`, { result: { ok: true, data } });
				if (t === "policy_trigger_record") {
					recorded.push(req.command);
					held.push(() => answer({ recorded: true, capped: false, shadow: false }));
					return;
				}
				answer(t === "policy_active" ? { policies: [sleepPolicy(false, "pol-sleep")] } : t === "memory_loaded" ? { enabled: false, context: "" } : { context: "", recorded: true });
			});
			fakePi.events.emit(CONTROL_READY, true);
			const settle = () => new Promise((r) => setTimeout(r, 10));
			hooks["session_start"][0]({}, { model: { id: "m" } });
			await settle();

			hooks["tool_call"][0]({ toolName: "bash", input: { command: "sleep 60" } });
			await settle();
			assert.equal(recorded.length, 1, "recorded, reply pending");
			hooks["session_start"][0]({}, { model: { id: "m" } });
			await settle();
			held.shift()!();
			await settle();
			assert.equal(sent.length, 0, "the old session's reply sends no nudge into the new session");

			hooks["tool_call"][0]({ toolName: "bash", input: { command: "sleep 60" } });
			await settle();
			assert.equal(recorded[1].triggers_in_session, 1, "the dropped reply was not counted against the new session's cap");
			held.shift()!();
			await settle();
			assert.equal(sent.length, 1, "a reply in the same session still nudges");
		});
	});
});

describe("scripts/policy-backtest.mjs", () => {
	it("counts foreground matches by harness, role and project in fixture transcripts; samples are redacted", () => {
		const root = mkdtempSync(path.join(os.tmpdir(), "bt-"));
		try {
			const now = Date.now(), iso = (agoS: number) => new Date(now - agoS * 1000).toISOString();
			const write = (rel: string, lines: unknown[]) => {
				const p = path.join(root, rel);
				mkdirSync(path.dirname(p), { recursive: true });
				writeFileSync(p, lines.map((l) => JSON.stringify(l)).join("\n") + "\n");
			};
			const piCall = (id: string, name: string, command: string, agoS = 100) => ({ type: "message", timestamp: iso(agoS), message: { role: "assistant", content: [{ type: "toolCall", id, name, arguments: { command } }] } });
			const piResult = (id: string, durationMs: number) => ({ type: "message", timestamp: iso(1), message: { role: "toolResult", toolCallId: id, toolName: "bash", durationMs, content: [{ type: "text", text: "secret output" }] } });
			write("pi/--x--/s.jsonl", [
				{ type: "session", cwd: "/w/deckhand-worktrees/feat", id: "s1" },
				piCall("old", "bash", "sleep 60", 30 * 86400),
				piCall("a", "bash", "sleep 60"), piResult("a", 60_000),
				piCall("b", "bash_bg", "sleep 60"),
				piCall("c", "bash", "sleep 5"),
				piCall("d", "bash", "export K=AKIAABCDEFGHIJKLMNOP; sleep 30"), piResult("d", 30_000),
			]);
			write("pi/--x--/subagent-artifacts/c1_worker_transcript.jsonl", [{ recordType: "message", cwd: "/w/deckhand", ...piCall("e", "bash", "sleep 20") }]);
			write("dh/123_x/worker/run-0/session.jsonl", [{ type: "session", cwd: "/w/deckhand", id: "c1", parentSession: "/p" }, piCall("e", "bash", "sleep 20")]);
			const cl = (id: string, input: object, type = "assistant", agoS = 100) => ({ type, cwd: "/w/other", timestamp: iso(agoS), message: { role: "assistant", content: [{ type: "tool_use", id, name: "Bash", input }] } });
			write("claude/-w-other/u1.jsonl", [
				cl("f", { command: "sleep 90" }, "assistant", 100),
				cl("f", { command: "sleep 90" }, "api-request-blob"),
				cl("g", { command: "sleep 90", run_in_background: true }),
				{ type: "user", timestamp: iso(10), message: { role: "user", content: [{ type: "tool_result", tool_use_id: "f", content: "x" }] } },
			]);
			write("claude/-w-other/u1/subagents/agent-1.jsonl", [cl("h", { command: "until curl -s x; do sleep 45; done" })]);
			const before = readdirSync(root, { recursive: true }).sort();
			const run = (...extra: string[]) => execFileSync(process.execPath, [path.resolve("../../scripts/policy-backtest.mjs"), "--rule", "no_foreground_sleep", "--days", "14",
				"--pi-root", path.join(root, "pi"), "--deckhand-root", path.join(root, "dh"), "--claude-root", path.join(root, "claude"), ...extra], { encoding: "utf8", env: { ...process.env, HOME: root } });
			const o = JSON.parse(run("--json"));
			assert.equal(o.matches, 5);
			assert.equal(o.scanned_calls, 6, "foreground calls in the window, each Claude call once");
			assert.deepEqual(o.by_harness, { pi: 3, claude: 2 });
			assert.deepEqual(o.by_role, { parent: 3, "subagent child": 2 });
			assert.deepEqual(o.by_project, { deckhand: 3, other: 2 });
			assert.equal(o.sleep_seconds, 60 + 30 + 20 + 90 + 45);
			assert.equal(o.wall_seconds, 60 + 30 + 90);
			assert.equal(o.samples.length, 5);
			assert.ok(o.samples.some((s: string) => s.includes("[REDACTED]")) && !o.samples.some((s: string) => s.includes("AKIA")), "redacted");
			assert.ok(!JSON.stringify(o).includes("secret output"), "no other transcript text");
			assert.match(run(), /no_foreground_sleep, last 14 days: 5 matches \(83\.33% of 6 foreground shell calls\)/);
			assert.deepEqual(readdirSync(root, { recursive: true }).sort(), before, "writes nothing");
		} finally {
			rmSync(root, { recursive: true, force: true });
		}
	});

	it("runs when invoked through a symlinked path or a path with a space", () => {
		const root = realpathSync(mkdtempSync(path.join(os.tmpdir(), "bt-")));
		try {
			const repo = path.resolve("../..");
			const args = ["--rule", "no_foreground_sleep", "--days", "1", "--pi-root", path.join(root, "none")];
			symlinkSync(repo, path.join(root, "lnk"));
			const spaced = path.join(root, "a b");
			mkdirSync(path.join(spaced, "scripts"), { recursive: true });
			copyFileSync(path.join(repo, "scripts/policy-backtest.mjs"), path.join(spaced, "scripts/policy-backtest.mjs"));
			symlinkSync(path.join(repo, "integrations"), path.join(spaced, "integrations"));
			for (const script of [path.join(root, "lnk/scripts/policy-backtest.mjs"), path.join(spaced, "scripts/policy-backtest.mjs")]) {
				const out = execFileSync(process.execPath, [script, ...args], { encoding: "utf8" });
				assert.match(out, /^no_foreground_sleep, last 1 days: 0 matches in 0 transcripts/, script);
			}
		} finally {
			rmSync(root, { recursive: true, force: true });
		}
	});

	it("redacts sample commands, best effort, beyond the shared token shapes", async () => {
		const { redactCommand } = await import("../../../scripts/policy-backtest.mjs");
		const cases: [string, string][] = [
			['curl -H "Authorization: Bearer abcdef1234567890xyz" x; sleep 30', 'curl -H "Authorization: Bearer [REDACTED]" x; sleep 30'],
			["curl -H 'authorization: bearer abc.def' x", "curl -H 'authorization: bearer [REDACTED]' x"],
			["mysql --password hunter2 -h db; sleep 30", "mysql --password [REDACTED] -h db; sleep 30"],
			["tool --password=hunter2 x", "tool --password=[REDACTED] x"],
			["gh x --token abc123 && y", "gh x --token [REDACTED] && y"],
			["gh x --token=abc123", "gh x --token=[REDACTED]"],
			["svc --api-key k123 --secret 's e c'", "svc --api-key [REDACTED] --secret [REDACTED]"],
			["mysql -uroot -phunter2 db; sleep 30", "mysql -uroot -p[REDACTED] db; sleep 30"],
			["mysql -h db -p hunter2 db", "mysql -h db -p [REDACTED] db"],
			["mysqladmin -u root -phunter2 status", "mysqladmin -u root -p[REDACTED] status"],
			["mysql -p -h db", "mysql -p -h db"],
			["curl -u admin:hunter2 x; sleep 30", "curl -u admin:[REDACTED] x; sleep 30"],
			['curl --user "admin:hunter2" x', 'curl --user "admin:[REDACTED]" x'],
			["curl --user=admin:hunter2 x", "curl --user=admin:[REDACTED] x"],
			["git clone https://me:hunter2@github.com/o/r", "git clone https://me:[REDACTED]@github.com/o/r"],
			["mkdir -p x && sleep 30", "mkdir -p x && sleep 30"],
			["ps -p 123; sleep 30", "ps -p 123; sleep 30"],
			["git push -u origin main", "git push -u origin main"],
		];
		for (const [input, want] of cases) assert.equal(redactCommand(input), want, input);
		assert.equal(redactCommand("export K=AKIAABCDEFGHIJKLMNOP"), "export K=[REDACTED]", "the shared token shapes still apply");
	});

	it("centres a long sample on the sleep that matched, with … markers", async () => {
		const { sample } = await import("../../../scripts/policy-backtest.mjs");
		const pad = (c: string, n: number) => c.repeat(n);
		const short = "cd x && sleep 30";
		assert.equal(sample("no_foreground_sleep", short), short);
		// a decoy `sleep 60` inside a heredoc first, the real one far down
		const cmd = `cat <<'EOF'\nsleep 60\nEOF\necho ${pad("a", 200)}; sleep 45; echo ${pad("b", 200)}`;
		const s = sample("no_foreground_sleep", cmd);
		assert.equal(s.length, 160);
		assert.ok(s.startsWith("…") && s.endsWith("…"), s);
		const at = s.indexOf("sleep 45");
		assert.ok(at > 40 && at < 120, `sleep 45 near the middle: ${s}`);
		// the sleep near the start: no leading marker
		const early = sample("no_foreground_sleep", `sleep 30; echo ${pad("c", 300)}`);
		assert.ok(early.startsWith("sleep 30") && early.endsWith("…") && early.length === 160, early);
		// the sleep near the end: no trailing marker
		const late = sample("no_foreground_sleep", `echo ${pad("d", 300)}; sleep 30`);
		assert.ok(late.startsWith("…") && late.endsWith("; sleep 30") && late.length === 160, late);
		// redacted and on one line
		assert.equal(sample("no_foreground_sleep", "curl -u a:hunter2 x\nsleep 30"), "curl -u a:[REDACTED] x ⏎ sleep 30");
	});
});
