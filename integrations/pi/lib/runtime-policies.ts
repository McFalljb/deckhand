/**
 * Pure, zero-I/O state machine for Deckhand's pi-only typed runtime policies
 * (Self-Improving Harness v2, Slice 3).
 *
 * Tracks per-session:
 *   1. `error_streak_redirect`: N consecutive failing tool calls (`isError === true`).
 *   2. `exact_retry_blocker`:   N consecutive identical `(toolName, normalizedArgs)` calls.
 *
 * Resets streaks on a successful non-identical call or new user prompt, enforces
 * `max_triggers_per_session` auto-pause per policy per tab, and uses only the fixed
 * Deckhand-vetted `nudge_text` returned by core's `policy_active` command.
 */

import { createHash, type Hash } from "node:crypto";

export type RuntimePolicyKind = "error_streak_redirect" | "exact_retry_blocker";

export interface ActiveRuntimePolicy {
	id: string;
	kind: RuntimePolicyKind;
	threshold: number;
	max_triggers_per_session: number;
	nudge_text: string;
}

export interface PolicyTriggerEvent {
	policyId: string;
	kind: RuntimePolicyKind;
	nudgeText: string;
	triggersInSession: number;
	autoPaused: boolean;
}

export function normalizeToolArgs(value: unknown, seen = new WeakSet<object>()): string {
	const hash = createHash("sha256");
	feedCanonical(hash, value, seen);
	return hash.digest("hex");
}

function feedCanonical(hash: Hash, value: unknown, seen: WeakSet<object>): void {
	if (value === null) {
		hash.update("null");
		return;
	}
	if (value === undefined) {
		hash.update("undefined");
		return;
	}
	const t = typeof value;
	if (t === "string" || t === "number" || t === "boolean") {
		hash.update(JSON.stringify(value));
		return;
	}
	if (t !== "object") {
		hash.update(JSON.stringify(String(value)));
		return;
	}
	const obj = value as Record<string, unknown>;
	if (seen.has(obj)) {
		hash.update('"[circular]"');
		return;
	}
	seen.add(obj);
	try {
		if (Array.isArray(obj)) {
			hash.update("[");
			for (let i = 0; i < obj.length; i++) {
				if (i > 0) hash.update(",");
				feedCanonical(hash, obj[i], seen);
			}
			hash.update("]");
			return;
		}
		hash.update("{");
		const keys = Object.keys(obj).sort();
		let first = true;
		for (const k of keys) {
			const v = obj[k];
			if (v === undefined) continue;
			if (!first) hash.update(",");
			first = false;
			hash.update(JSON.stringify(k));
			hash.update(":");
			feedCanonical(hash, v, seen);
		}
		hash.update("}");
	} finally {
		seen.delete(obj);
	}
}

export function sanitizeActivePolicies(raw: unknown): ActiveRuntimePolicy[] {
	if (!Array.isArray(raw)) return [];
	const out: ActiveRuntimePolicy[] = [];
	for (const item of raw) {
		if (!item || typeof item !== "object") continue;
		const p = item as Record<string, unknown>;
		const id = typeof p.id === "string" ? p.id.trim() : "";
		const kind = p.kind === "error_streak_redirect" || p.kind === "exact_retry_blocker" ? p.kind : "";
		const threshold = typeof p.threshold === "number" && Number.isFinite(p.threshold) ? Math.floor(p.threshold) : 0;
		const maxTriggers = typeof p.max_triggers_per_session === "number" && Number.isFinite(p.max_triggers_per_session)
			? Math.floor(p.max_triggers_per_session)
			: 3;
		const nudgeText = typeof p.nudge_text === "string" ? p.nudge_text.trim() : "";
		if (!id || !kind || threshold < 2 || maxTriggers < 1 || !nudgeText) continue;
		out.push({
			id,
			kind,
			threshold,
			max_triggers_per_session: maxTriggers,
			nudge_text: nudgeText,
		});
	}
	return out;
}

export interface RuntimePolicyTracker {
	setPolicies(policies: unknown): void;
	getPolicies(): readonly ActiveRuntimePolicy[];
	onUserPrompt(): void;
	onToolResult(toolName: string, args: unknown, isError: boolean): PolicyTriggerEvent[];
	resetSession(): void;
	getTriggerCount(policyId: string): number;
}

export function createRuntimePolicyTracker(): RuntimePolicyTracker {
	let policies: ActiveRuntimePolicy[] = [];
	const triggerCounts = new Map<string, number>();
	let consecutiveErrors = 0;
	let lastCallKey = "";
	let identicalStreak = 0;

	return {
		setPolicies(raw: unknown) {
			policies = sanitizeActivePolicies(raw);
		},

		getPolicies() {
			return policies;
		},

		onUserPrompt() {
			consecutiveErrors = 0;
			lastCallKey = "";
			identicalStreak = 0;
		},

		resetSession() {
			policies = [];
			triggerCounts.clear();
			consecutiveErrors = 0;
			lastCallKey = "";
			identicalStreak = 0;
		},

		getTriggerCount(policyId: string) {
			return triggerCounts.get(policyId) ?? 0;
		},

		onToolResult(toolName: string, args: unknown, isError: boolean): PolicyTriggerEvent[] {
			const name = typeof toolName === "string" ? toolName.trim() : "";
			if (!name) return [];

			const callKey = `${name}:${normalizeToolArgs(args)}`;
			if (callKey === lastCallKey) {
				identicalStreak += 1;
			} else {
				lastCallKey = callKey;
				identicalStreak = 1;
			}

			if (isError) {
				consecutiveErrors += 1;
			} else {
				consecutiveErrors = 0;
			}

			if (policies.length === 0) return [];

			const events: PolicyTriggerEvent[] = [];
			let firedErrStreak = false;
			let firedExactRetry = false;

			for (const p of policies) {
				const prev = triggerCounts.get(p.id) ?? 0;
				if (prev >= p.max_triggers_per_session) continue;

				if (p.kind === "error_streak_redirect") {
					if (isError && consecutiveErrors >= p.threshold) {
						const next = prev + 1;
						triggerCounts.set(p.id, next);
						firedErrStreak = true;
						events.push({
							policyId: p.id,
							kind: p.kind,
							nudgeText: p.nudge_text,
							triggersInSession: next,
							autoPaused: next >= p.max_triggers_per_session,
						});
					}
				} else if (p.kind === "exact_retry_blocker") {
					if (identicalStreak >= p.threshold) {
						const next = prev + 1;
						triggerCounts.set(p.id, next);
						firedExactRetry = true;
						events.push({
							policyId: p.id,
							kind: p.kind,
							nudgeText: p.nudge_text,
							triggersInSession: next,
							autoPaused: next >= p.max_triggers_per_session,
						});
					}
				}
			}

			if (firedErrStreak) {
				consecutiveErrors = 0;
			}
			if (firedExactRetry) {
				identicalStreak = 0;
				lastCallKey = "";
			}

			return events;
		},
	};
}
