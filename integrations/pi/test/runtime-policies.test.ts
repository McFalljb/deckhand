// Unit tests for pi runtime policies state machine:
// node --test test/runtime-policies.test.ts (Node 22.18+ strips the types; never runs pi).
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { browserRefusal } from "../lib/protocol.ts";
import { createRuntimePolicyTracker, normalizeToolArgs, sanitizeActivePolicies } from "../lib/runtime-policies.ts";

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

	it("allows only policy_active and policy_trigger_record over the pi bridge", () => {
		assert.equal(browserRefusal({ type: "policy_active", model: "qwen3.5" }), undefined);
		assert.equal(browserRefusal({ type: "policy_trigger_record", policy_id: "pol_1" }), undefined);
		assert.ok(browserRefusal({ type: "policy_set", id: "pol_1", kind: "error_streak_redirect" }));
		assert.ok(browserRefusal({ type: "policy_list" }));
		assert.ok(browserRefusal({ type: "policy_check", kind: "error_streak_redirect" }));
		assert.ok(browserRefusal({ type: "policy_suggest" }));
	});
});
