#!/usr/bin/env node
// Dev tool, read-only: how often would a vetted command_guard rule have fired in past transcripts?
// Applies the pi port of the matcher (integrations/pi/lib/runtime-policies.ts) to foreground shell
// calls only: pi `bash` (not bash_bg) and Claude Code `Bash` without run_in_background.
//
//   node scripts/policy-backtest.mjs --rule no_foreground_sleep --days 14 [--json]
//     [--pi-root DIR] [--deckhand-root DIR] [--claude-root DIR]...   (default: this user's)
//
// Reads pi sessions (~/.pi/agent/sessions/**/*.jsonl), Deckhand subagent runs
// (~/Library/Application Support/Deckhand/home/**/session.jsonl) and Claude Code projects
// (~/.claude*/projects/**/*.jsonl). Writes nothing. Prints counts and at most 15 matching commands,
// cut to 160 characters around the `sleep` that matched, to check precision; no other transcript
// text. The redaction is best effort: known token shapes, key=value secrets, `Bearer x`,
// --password/--token/--api-key/--secret values, mysql's -p, `-u user:pass` and URL credentials.
// Read the samples before you paste them anywhere.
// Needs Node 22.18+ (imports the TypeScript sources directly).
import { createReadStream, readdirSync, realpathSync, statSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import readline from "node:readline";
import { fileURLToPath } from "node:url";
import { redact } from "../integrations/pi/lib/guardrails.ts";
import { COMMAND_GUARD_RULES, matchCommandGuard, sleepSeconds } from "../integrations/pi/lib/runtime-policies.ts";

const SAMPLES = 15;
const SAMPLE_CHARS = 160;

function parseArgs(argv) {
	const o = { rule: "", days: 14, json: false, piRoots: [], deckhandRoots: [], claudeRoots: [] };
	for (let i = 0; i < argv.length; i++) {
		const a = argv[i], v = () => argv[++i] ?? "";
		if (a === "--rule") o.rule = v();
		else if (a === "--days") o.days = Number(v());
		else if (a === "--json") o.json = true;
		else if (a === "--pi-root") o.piRoots.push(v());
		else if (a === "--deckhand-root") o.deckhandRoots.push(v());
		else if (a === "--claude-root") o.claudeRoots.push(v());
		else throw new Error(`unknown argument: ${a}`);
	}
	if (!COMMAND_GUARD_RULES.includes(o.rule) || !(o.days > 0)) throw new Error(`usage: policy-backtest.mjs --rule <${COMMAND_GUARD_RULES.join("|")}> --days <n> [--json]`);
	if (!o.piRoots.length && !o.deckhandRoots.length && !o.claudeRoots.length) {
		const home = os.homedir();
		o.piRoots.push(path.join(home, ".pi/agent/sessions"));
		o.deckhandRoots.push(path.join(home, "Library/Application Support/Deckhand/home"));
		for (const d of safeReaddir(home)) if (d.name.startsWith(".claude") && d.isDirectory()) o.claudeRoots.push(path.join(home, d.name, "projects"));
	}
	return o;
}

function safeReaddir(dir) {
	try { return readdirSync(dir, { withFileTypes: true }); } catch { return []; }
}

// *.jsonl files under root changed since `since` (ms), not following symlinks. Not in
// subagent-artifacts/: its *_transcript.jsonl copy a child's run-N/session.jsonl.
function* jsonlFiles(root, since, only) {
	for (const d of safeReaddir(root)) {
		const p = path.join(root, d.name);
		if (d.isDirectory()) { if (d.name !== "subagent-artifacts") yield* jsonlFiles(p, since, only); }
		else if (d.isFile() && (only ? d.name === only : d.name.endsWith(".jsonl"))) {
			try { if (statSync(p).mtimeMs >= since) yield p; } catch {}
		}
	}
}

// The literal seconds the command's `sleep`s ask for (a loop's counted once).
function literalSleep(cmd) {
	let total = 0;
	for (const m of cmd.matchAll(/(?:^|[\s;&|(){}`])sleep((?:[ \t]+[0-9.]+[smhd]?)+)/g)) total += sleepSeconds(m[1].trim().split(/\s+/)) ?? 0;
	return Number.isFinite(total) ? total : 0;
}

// Sample redaction: the shared redact (token shapes, key=value) plus command-line credential
// shapes. Kept here, not in guardrails.ts: that one runs on every tool result and file text, where
// these flag shapes would change real output. Best effort.
const QUOTED_OR_WORD = `("[^"]*"|'[^']*'|[^\\s"';&|]+)`;
const SAMPLE_PATTERNS = [
	[/\b(Bearer\s+)[^\s"';&|]+/gi, "$1[REDACTED]"],
	[new RegExp(`(--(?:pass(?:word|wd)|token|api[-_]?key|secret)(?:=|\\s+))${QUOTED_OR_WORD}`, "gi"), "$1[REDACTED]"],
	// mysql and mysqladmin only: there -p is the password (elsewhere mkdir -p, ps -p)
	[/(\bmysql(?:admin)?(?:\s+[^\s;&|]+)*?\s+-p)(\s*)(?!-)("[^"]*"|'[^']*'|[^\s;&|"']+)/g, "$1$2[REDACTED]"],
	[/((?:^|\s)(?:-u\s*|--user(?:=|\s+))["']?[^\s:"']+:)[^\s"';&|]+/g, "$1[REDACTED]"],
];

export function redactCommand(cmd) {
	let out = redact(cmd, true);
	for (const [r, rep] of SAMPLE_PATTERNS) out = out.replace(r, rep);
	return out;
}

// Where in `s` the `sleep` that makes it match starts: the first one that matches with every other
// `sleep` disabled; 0 if none does, or if the command matches with all of them disabled.
function matchIndex(rule, s) {
	const at = [...s.matchAll(/(?<=^|[\s;&|(){}`])sleep\b/g)].map((m) => m.index);
	const only = (keep) => at.reduce((t, i) => (i === keep ? t : `${t.slice(0, i)}sleeq${t.slice(i + 5)}`), s);
	if (!at.length || matchCommandGuard(rule, only(-1))) return 0;
	return at.find((i) => matchCommandGuard(rule, only(i))) ?? 0;
}

// One redacted line of at most SAMPLE_CHARS, centred on the match, with … where it was cut.
export function sample(rule, cmd) {
	const red = redactCommand(cmd);
	const at = matchIndex(rule, red);
	const line = (t) => t.replace(/[\u0000-\u001f\u007f]+/g, " ⏎ ").replace(/\s+/g, " ");
	const pre = line(red.slice(0, at)).trimStart(), s = pre + line(red.slice(at)).trimEnd();
	if (s.length <= SAMPLE_CHARS) return s;
	let start = Math.max(0, Math.min(pre.length - (SAMPLE_CHARS >> 1), s.length - SAMPLE_CHARS)), end = start + SAMPLE_CHARS;
	const head = start > 0, tail = end < s.length;
	if (head) start++;
	if (tail) end--;
	return `${head ? "…" : ""}${s.slice(start, end)}${tail ? "…" : ""}`;
}

function project(cwd) {
	if (!cwd) return "(unknown)";
	// worktrees: <repo>-worktrees/<branch> counts as <repo>
	const m = cwd.match(/([^/]+)-worktrees\/[^/]+/);
	return m ? m[1] : path.basename(cwd) || cwd;
}

export async function backtest(opts) {
	const since = Date.now() - opts.days * 86400_000;
	const out = { rule: opts.rule, days: opts.days, scanned_calls: 0, matches: 0, sleep_seconds: 0, wall_seconds: 0, files: 0, by_harness: {}, by_role: {}, by_project: {}, samples: [] };
	let seen = 0;
	const seenIds = new Set();
	const hit = (harness, child, cwd, cmd) => {
		out.matches++;
		out.sleep_seconds += literalSleep(cmd);
		const bump = (k, key) => { out[k][key] = (out[k][key] ?? 0) + 1; };
		bump("by_harness", harness);
		bump("by_role", child ? "subagent child" : "parent");
		bump("by_project", project(cwd));
		// reservoir sample
		seen++;
		if (out.samples.length < SAMPLES) out.samples.push(sample(opts.rule, cmd));
		else { const j = Math.floor(Math.random() * seen); if (j < SAMPLES) out.samples[j] = sample(opts.rule, cmd); }
	};

	const scan = async (file, harness, childPath) => {
		out.files++;
		const pending = new Map(); // tool call id -> call time (ms), for matches only
		let cwd = "", child = childPath;
		const rl = readline.createInterface({ input: createReadStream(file, { encoding: "utf8" }), crlfDelay: Infinity });
		for await (const line of rl) {
			const result = pending.size > 0 && (line.includes('"toolResult"') || line.includes('"tool_result"'));
			if (!result && !line.includes('"session"') && !line.includes('"Bash"') && !line.includes('"bash"')) continue;
			let e;
			try { e = JSON.parse(line); } catch { continue; }
			if (harness === "pi" && e.type === "session") { cwd = e.cwd ?? ""; if (e.parentSession) child = true; continue; }
			const m = e.message;
			if (!m || !Array.isArray(m.content)) continue;
			const ts = Date.parse(e.timestamp ?? "");
			if (harness === "claude") {
				if (e.type === "assistant") {
					if (e.isSidechain) child = true;
					for (const c of m.content) {
						if (c?.type !== "tool_use" || c.name !== "Bash" || c.input?.run_in_background === true || !(ts >= since)) continue;
						if (seenIds.has(c.id)) continue;
						seenIds.add(c.id);
						out.scanned_calls++;
						const cmd = String(c.input?.command ?? "");
						if (matchCommandGuard(opts.rule, cmd)) { hit("claude", child, e.cwd ?? "", cmd); pending.set(c.id, ts); }
					}
				} else if (e.type === "user") {
					for (const c of m.content) if (c?.type === "tool_result" && pending.has(c.tool_use_id)) {
						if (ts >= pending.get(c.tool_use_id)) out.wall_seconds += (ts - pending.get(c.tool_use_id)) / 1000;
						pending.delete(c.tool_use_id);
					}
				}
				continue;
			}
			if (m.role === "assistant") {
				for (const c of m.content) {
					if (c?.type !== "toolCall" || c.name !== "bash" || !(ts >= since)) continue;
					out.scanned_calls++;
					const cmd = String(c.arguments?.command ?? "");
					if (matchCommandGuard(opts.rule, cmd)) { hit("pi", child, cwd, cmd); pending.set(c.id, 0); }
				}
			} else if (m.role === "toolResult" && pending.has(m.toolCallId)) {
				if (typeof m.durationMs === "number") out.wall_seconds += m.durationMs / 1000;
				pending.delete(m.toolCallId);
			}
		}
	};

	for (const r of opts.piRoots) for (const f of jsonlFiles(r, since)) await scan(f, "pi", /\/run-\d+\//.test(f));
	for (const r of opts.deckhandRoots) for (const f of jsonlFiles(r, since, "session.jsonl")) await scan(f, "pi", true);
	for (const r of opts.claudeRoots) for (const f of jsonlFiles(r, since)) await scan(f, "claude", f.includes("/subagents/"));
	out.sleep_seconds = Math.round(out.sleep_seconds);
	out.wall_seconds = Math.round(out.wall_seconds);
	return out;
}

function print(o) {
	const rows = (obj) => Object.entries(obj).sort((a, b) => b[1] - a[1]).map(([k, v]) => `  ${String(v).padStart(6)}  ${k}`).join("\n") || "  (none)";
	const rate = o.scanned_calls ? ` (${((100 * o.matches) / o.scanned_calls).toFixed(2)}% of ${o.scanned_calls} foreground shell calls)` : "";
	console.log(`${o.rule}, last ${o.days} days: ${o.matches} matches${rate} in ${o.files} transcripts`);
	console.log(`seconds slept: ${o.sleep_seconds} literal (a loop's sleep counted once), ${o.wall_seconds} wall (the matching calls' run time)`);
	console.log(`by harness:\n${rows(o.by_harness)}`);
	console.log(`by role:\n${rows(o.by_role)}`);
	console.log(`by project:\n${rows(o.by_project)}`);
	console.log(`samples (${o.samples.length}, redacted):`);
	for (const s of o.samples) console.log(`  ${s}`);
}

// Run as a script, also through a symlink or a path with a space (import.meta.url is the real,
// percent-encoded path; argv[1] is as typed).
const isMain = (() => {
	try { return fileURLToPath(import.meta.url) === realpathSync(process.argv[1] ?? ""); } catch { return false; }
})();
if (isMain) {
	try {
		const opts = parseArgs(process.argv.slice(2));
		const o = await backtest(opts);
		if (opts.json) console.log(JSON.stringify(o));
		else print(o);
	} catch (err) {
		console.error(String(err?.message ?? err));
		process.exit(2);
	}
}
