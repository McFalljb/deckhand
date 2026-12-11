/**
 * Pure, zero-I/O state machine for Deckhand's pi-only typed runtime policies
 * (Self-Improving Harness v2, Slice 3).
 *
 * Tracks per-session:
 *   1. `error_streak_redirect`: N consecutive failing tool calls (`isError === true`).
 *   2. `exact_retry_blocker`:   N consecutive identical `(toolName, normalizedArgs)` calls.
 *   3. `command_guard`:         a foreground `bash` command matching a vetted rule
 *      (`matchCommandGuard`, a port of core's policy_match_command_guard). In shadow mode it
 *      only records the hit (policy_trigger_record, shadow); enforced, it nudges like the others.
 *
 * Resets streaks on a successful non-identical call or new user prompt, enforces
 * `max_triggers_per_session` auto-pause per policy per tab, and uses only the fixed
 * Deckhand-vetted `nudge_text` returned by core's `policy_active` command.
 */

import { createHash, type Hash } from "node:crypto";

export type RuntimePolicyKind = "error_streak_redirect" | "exact_retry_blocker" | "command_guard";

export interface ActiveRuntimePolicy {
	id: string;
	kind: RuntimePolicyKind;
	/** command_guard only: one of COMMAND_GUARD_RULES. */
	rule?: string;
	/** command_guard only: core's effective shadow state (record, never nudge). */
	shadow?: boolean;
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
	/** A shadow hit: record it, do not nudge. */
	shadow?: boolean;
}

// ---- command_guard: port of core's policy_match_command_guard (src/core/runtime_policies.odin;
// the Claude hook's copy is in tools/deckhand-cli/hooks.odin). Keep the three in step. ----

export const COMMAND_GUARD_RULES = ["prefer_rg_over_grep", "prefer_fd_over_find", "require_tests_before_push", "no_foreground_sleep"] as const;
const SLEEP_MIN_SECS = 15;
const COMMAND_GUARD_MAX = 16384; // bytes of a command scanned, as the Claude hook's POLICY_GUARD_CMD_MAX
const KEYWORDS = new Set(["!", "if", "then", "else", "elif", "do", "while", "until"]);
const WRAPPERS = new Set(["command", "builtin", "exec", "nohup", "time"]);
const isEnvAssignment = (t: string) => /^[A-Za-z_][A-Za-z0-9_]*=/.test(t);
const cmdBase = (t: string) => t.slice(t.lastIndexOf("/") + 1);

/** Skips wrappers that take a value after these flags (env, sudo): the index of the command word. */
function skipValued(tokens: string[], quoted: boolean[], i: number, valued: string[]): number {
	while (i < tokens.length) {
		const t = tokens[i];
		if (t === "--") return i + 1;
		if (t.startsWith("-")) {
			i++;
			if (valued.includes(t) && i < tokens.length) i++;
			continue;
		}
		if (!quoted[i] && isEnvAssignment(t)) { i++; continue; }
		break;
	}
	return i;
}

/** The seconds `sleep` waits for its operands (N, N.N, s/m/h/d suffix, summed; `infinity`), or undefined. */
function sleepSeconds(args: string[]): number | undefined {
	let secs: number | undefined;
	for (const a of args) {
		if (/[<>]/.test(a)) break;
		if (a === "infinity" || a === "inf") return Infinity;
		const m = /^(\d*\.?\d*)([smhd]?)$/.exec(a);
		if (!m || !/\d/.test(m[1])) return undefined;
		secs = (secs ?? 0) + Number(m[1]) * { "": 1, s: 1, m: 60, h: 3600, d: 86400 }[m[2]]!;
	}
	return secs;
}

function segmentMatches(rule: string, tokens: string[], quoted: boolean[]): boolean {
	let i = 0;
	while (i < tokens.length) {
		const tok = tokens[i];
		if (tok === "" || (!quoted[i] && isEnvAssignment(tok))) { i++; continue; }
		const base = cmdBase(tok);
		if (KEYWORDS.has(base)) { i++; continue; }
		if (WRAPPERS.has(base)) {
			i++;
			while (i < tokens.length && tokens[i].startsWith("-")) { if (tokens[i++] === "--") break; }
			continue;
		}
		if (base === "env") { i = skipValued(tokens, quoted, i + 1, ["-u", "-C", "-S", "--unset", "--chdir"]); continue; }
		if (base === "sudo") { i = skipValued(tokens, quoted, i + 1, ["-u", "-g", "-C", "-h", "-p", "-r", "-t", "-U"]); continue; }
		if (base === "xargs") {
			i++;
			while (i < tokens.length && tokens[i].startsWith("-")) {
				const t = tokens[i++];
				if (t === "--") break;
				if (["-I", "-n", "-P", "-L", "-d", "-E", "-s"].includes(t) && i < tokens.length) i++;
			}
			continue;
		}
		break;
	}
	if (i >= tokens.length) return false;
	const cmd = cmdBase(tokens[i]);
	switch (rule) {
		case "prefer_rg_over_grep": return cmd === "grep" || cmd === "egrep" || cmd === "fgrep";
		case "prefer_fd_over_find": return cmd === "find";
		case "require_tests_before_push": {
			if (cmd !== "git") return false;
			let j = i + 1;
			while (j < tokens.length && tokens[j].startsWith("-")) {
				const fl = tokens[j++];
				if (fl === "--") break;
				if (["-C", "-c", "--git-dir", "--work-tree", "--namespace", "--config-env", "--super-prefix"].includes(fl) && j < tokens.length) j++;
			}
			if (j >= tokens.length || tokens[j] !== "push") return false;
			for (let k = j + 1; k < tokens.length && tokens[k] !== "--"; k++) if (tokens[k] === "--dry-run" || tokens[k] === "-n") return false;
			return true;
		}
		case "no_foreground_sleep": {
			if (cmd !== "sleep") return false;
			const secs = sleepSeconds(tokens.slice(i + 1));
			return secs !== undefined && secs >= SLEEP_MIN_SECS;
		}
	}
	return false;
}

/** A heredoc's delimiter at `<<` (or `<<-`) at `start`; undefined for none (or `<<<`). */
function heredocDelim(s: string, start: number): { delim: string; stripTabs: boolean; next: number } | undefined {
	let i = start + 2;
	if (s[i] === "<") return undefined;
	const stripTabs = s[i] === "-";
	if (stripTabs) i++;
	while (s[i] === " " || s[i] === "\t") i++;
	if (i >= s.length) return undefined;
	let delim = "", sq = false, dq = false;
	for (; i < s.length; i++) {
		const c = s[i];
		if (sq) { if (c === "'") sq = false; else delim += c; continue; }
		if (dq) {
			if (c === "\\" && i + 1 < s.length) { delim += s[++i]; continue; }
			if (c === '"') dq = false; else delim += c;
			continue;
		}
		if (c === "'") { sq = true; continue; }
		if (c === '"') { dq = true; continue; }
		if (c === "\\" && i + 1 < s.length) { delim += s[++i]; continue; }
		if (" \t\r\n;&|()<>#".includes(c)) break;
		delim += c;
	}
	return delim ? { delim, stripTabs, next: i } : undefined;
}

function skipHeredocs(s: string, idx: number, specs: { delim: string; stripTabs: boolean }[]): number {
	for (const hd of specs) {
		while (idx < s.length) {
			const nl = s.indexOf("\n", idx), end = nl < 0 ? s.length : nl;
			let line = s.slice(idx, end).replace(/\r+$/, "");
			idx = nl < 0 ? s.length : nl + 1;
			if (hd.stripTabs) line = line.replace(/^\t+/, "");
			if (line === hd.delim) break;
		}
	}
	return idx;
}

/**
 * Whether `command` breaks the vetted command_guard `rule`: word-bounded, per command segment
 * (split on unquoted ;, &&, ||, |, &, newlines, ( ), { }, $( ) and backticks), skipping quoted
 * text, comments and heredoc bodies. no_foreground_sleep: a top-level `sleep` of 15 s or more,
 * not one a lone `&` backgrounds (alone or in a backgrounded group or loop).
 */
export function matchCommandGuard(rule: string, command: string): boolean {
	if (!(COMMAND_GUARD_RULES as readonly string[]).includes(rule) || !command.trim()) return false;
	const s = command;
	const n = s.length;
	const sleepRule = rule === "no_foreground_sleep";
	let tokens: string[] = [], quoted: boolean[] = [], heredocs: { delim: string; stripTabs: boolean }[] = [];
	let cur = "", inTok = false, tokQuoted = false, inSingle = false, inDouble = false;
	let paramDepth = 0, arithDepth = 0, arithParens = 0;
	const groups: boolean[] = []; // no_foreground_sleep: open groups, each with a held hit
	let closedPending = false;
	const flush = () => {
		if (!inTok) return;
		tokens.push(cur); quoted.push(tokQuoted);
		cur = ""; inTok = false; tokQuoted = false;
	};
	const mark = () => { if (!groups.length) return true; groups[groups.length - 1] = true; return false; };
	// One segment, for no_foreground_sleep: true when it settles a foreground match.
	const sleepSegment = (backgrounded: boolean) => {
		const k = tokens.findIndex((t) => t !== "");
		const first = k >= 0 && !quoted[k] ? tokens[k] : "";
		if (first === "done" && groups.length && groups.pop()) closedPending = true;
		if (first === "do") groups.push(false);
		let hit = false;
		if (!backgrounded && segmentMatches(rule, tokens, quoted) && mark()) hit = true;
		if (closedPending) {
			closedPending = false;
			if (!backgrounded && mark()) hit = true;
		}
		return hit;
	};
	let idx = 0;
	while (idx < n) {
		const c = s[idx];
		if (inSingle) { if (c === "'") inSingle = false; else cur += c; idx++; continue; }
		if (inDouble) {
			if (c === "\\" && idx + 1 < n) { cur += s[idx + 1]; idx += 2; continue; }
			if (c === '"') inDouble = false; else cur += c;
			idx++; continue;
		}
		if (c === "#" && !inTok) { while (idx < n && s[idx] !== "\n") idx++; continue; }
		if (c === "\\" && idx + 1 < n) {
			if (s[idx + 1] !== "\n") { inTok = true; cur += s[idx + 1]; }
			idx += 2; continue;
		}
		if (arithDepth === 0 && c === "<" && s[idx + 1] === "<" && s[idx + 2] === "<" && idx + 2 < n) { flush(); idx += 3; continue; }
		if (arithDepth === 0 && c === "<" && s[idx + 1] === "<") {
			const hd = heredocDelim(s, idx);
			if (hd) { flush(); heredocs.push(hd); idx = hd.next; continue; }
		}
		if (c === "'") { inSingle = true; if (!inTok) tokQuoted = true; inTok = true; idx++; continue; }
		if (c === '"') { inDouble = true; if (!inTok) tokQuoted = true; inTok = true; idx++; continue; }
		if (c === " " || c === "\t" || c === "\r") { flush(); idx++; continue; }
		if (c === "$" && s[idx + 1] === "(" && s[idx + 2] === "(" && idx + 2 < n) { arithDepth++; inTok = true; cur += "$(("; idx += 3; continue; }
		if (arithDepth > 0) {
			if (c === "(") { arithParens++; inTok = true; cur += c; idx++; continue; }
			if (c === ")") {
				if (arithParens > 0) { arithParens--; inTok = true; cur += c; idx++; continue; }
				if (s[idx + 1] === ")") { arithDepth--; inTok = true; cur += "))"; idx += 2; continue; }
			}
			if (c === "|" || c === "&") { inTok = true; cur += c; idx++; continue; }
		}
		if (c === "$" && s[idx + 1] === "{") { paramDepth++; inTok = true; cur += "${"; idx += 2; continue; }
		if (paramDepth > 0 && (c === "{" || c === "}")) { paramDepth += c === "{" ? 1 : -1; inTok = true; cur += c; idx++; continue; }

		let isSep = false, sepLen = 1;
		if (c === "\n") { isSep = true; arithDepth = 0; arithParens = 0; }
		else if (";|(){}`".includes(c)) {
			isSep = true;
			if (c === ";") { arithDepth = 0; arithParens = 0; }
			if (c === "|" && s[idx + 1] === "|") sepLen = 2;
		} else if (c === "&") {
			if (!(idx > 0 && (s[idx - 1] === ">" || s[idx - 1] === "<"))) { isSep = true; if (s[idx + 1] === "&") sepLen = 2; }
		} else if (c === "$" && s[idx + 1] === "(" && s[idx + 2] !== "(") { isSep = true; sepLen = 2; }

		if (isSep) {
			flush();
			if (sleepRule) {
				// A lone `&` (not `&&`, not `&>`) backgrounds what came before it.
				const bg = c === "&" && sepLen === 1 && s[idx + 1] !== ">";
				if (sleepSegment(bg)) return true;
				if (c === "(" || c === "{" || c === "$") groups.push(false);
				else if ((c === ")" || c === "}") && groups.length) closedPending = groups.pop()!;
			} else if (segmentMatches(rule, tokens, quoted)) return true;
			tokens = []; quoted = [];
			idx += sepLen;
			if (c === "\n" && heredocs.length) { idx = skipHeredocs(s, idx, heredocs); heredocs = []; }
			continue;
		}
		inTok = true; cur += c; idx++;
	}
	flush();
	if (sleepRule) return sleepSegment(false) || groups.some(Boolean);
	return segmentMatches(rule, tokens, quoted);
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
		const kind = p.kind === "error_streak_redirect" || p.kind === "exact_retry_blocker" || p.kind === "command_guard" ? p.kind : "";
		const rule = typeof p.rule === "string" ? p.rule : "";
		const threshold = typeof p.threshold === "number" && Number.isFinite(p.threshold) ? Math.floor(p.threshold) : 0;
		const maxTriggers = typeof p.max_triggers_per_session === "number" && Number.isFinite(p.max_triggers_per_session)
			? Math.floor(p.max_triggers_per_session)
			: 3;
		const nudgeText = typeof p.nudge_text === "string" ? p.nudge_text.trim() : "";
		if (!id || !kind || threshold < (kind === "command_guard" ? 1 : 2) || maxTriggers < 1 || !nudgeText) continue;
		if (kind === "command_guard") {
			if (!(COMMAND_GUARD_RULES as readonly string[]).includes(rule)) continue;
			out.push({ id, kind, rule, shadow: p.shadow_mode === true, threshold, max_triggers_per_session: maxTriggers, nudge_text: nudgeText });
			continue;
		}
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
	/** command_guard: a foreground `bash` call about to run (never bash_bg). */
	onToolCall(toolName: string, args: unknown): PolicyTriggerEvent[];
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

		onToolCall(toolName: string, args: unknown): PolicyTriggerEvent[] {
			if (toolName !== "bash" || !args || typeof args !== "object") return [];
			const raw = (args as { command?: unknown }).command;
			if (typeof raw !== "string") return [];
			const command = raw.length > COMMAND_GUARD_MAX ? raw.slice(0, COMMAND_GUARD_MAX) : raw;
			const events: PolicyTriggerEvent[] = [];
			for (const p of policies) {
				if (p.kind !== "command_guard" || !matchCommandGuard(p.rule ?? "", command)) continue;
				if (p.shadow) {
					// core counts and caps shadow hits per session
					events.push({ policyId: p.id, kind: p.kind, nudgeText: p.nudge_text, triggersInSession: 1, autoPaused: false, shadow: true });
					continue;
				}
				const prev = triggerCounts.get(p.id) ?? 0;
				if (prev >= p.max_triggers_per_session) continue;
				triggerCounts.set(p.id, prev + 1);
				events.push({ policyId: p.id, kind: p.kind, nudgeText: p.nudge_text, triggersInSession: prev + 1, autoPaused: prev + 1 >= p.max_triggers_per_session });
			}
			return events;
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
