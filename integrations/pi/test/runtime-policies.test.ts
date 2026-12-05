// Unit tests for pi runtime policies state machine:
// node --test test/runtime-policies.test.ts (Node 22.18+ strips the types; never runs pi).
import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { registerHooks } from "node:module";
import { describe, it } from "node:test";
import { browserRefusal, CONTROL_EVENT, CONTROL_READY } from "../lib/protocol.ts";
import { createRuntimePolicyTracker, normalizeToolArgs, sanitizeActivePolicies } from "../lib/runtime-policies.ts";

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
