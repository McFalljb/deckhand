// Tests of bundled guardrails and shell pure/OS libraries (lib/guardrails.ts, lib/shell.ts; never runs pi).
import "./subagent-env.ts"; // first: a home, temp folder and environment of its own
import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import fs, { mkdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import {
	checkCommand,
	commandVerdict,
	configPaths,
	describeRules,
	guardrails,
	isMutatingCommand,
	isShellLog,
	loadRules,
	makeScratch,
	SCRATCH_TMP_MAX,
	scratchRoot,
	scratchTmp,
	mergeLayers,
	mutatingReason,
	parseConfig,
	PRESETS,
	redact,
	warnOnce,
} from "../lib/guardrails.ts";
import {
	checkinText,
	clip,
	collapseNotice,
	combineNotices,
	compilePattern,
	evictable,
	footerText,
	groupAlive,
	groupGone,
	groupSize,
	KEY_REDACTED,
	keyFilter,
	lastLines,
	lineMatcher,
	MATCH_CAP,
	MAX_COMBINED_CHARS,
	MAX_FULL_NOTICES,
	MAX_LINE,
	noticeSummary,
	panelRows,
	logTail,
	type LogTailCache,
	LOG_TAIL_BYTES,
	LOG_TAIL_LINES,
	short,
	splitLines,
} from "../lib/shell.ts";
import { assertSubstringsOrdered, waitUntil, withScope, withScopeSync, witnesses } from "./pi-suite-helpers.ts";

const READONLY_PREFIX = "Read-only session: mutating commands are not allowed.";
const FAKE_KEY = ["-----BEGIN RSA PRIVATE KEY-----", "MIIEfakefakefakeAAAAQQQQ1111", "ZZZZfakebodyline2zzzzzzzzzzz", "-----END RSA PRIVATE KEY-----"];
const GH = "ghp_abcdefghijklmnopqrstuvwxyz0123456789AB";
const JWT = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4ifQ.c2lnbmF0dXJlLXBhcnQtMTIzNDU2";
const rulesOf = (...texts: string[]) => mergeLayers(texts.map((t, i) => ({ ...parseConfig(t, `f${i}`).layer!, tightenOnly: i > 0 })));

// ---- lib/shell.ts pure helpers, redaction, regex safety, process groups, notices ----

test("shell text helpers: splitLines, clip, redact, keyFilter, lastLines, short, isShellLog", () => {
	assert.deepEqual(splitLines("", "a\nb\r\nc"), { lines: ["a", "b"], rest: "c" });
	assert.deepEqual(splitLines("c", "d\n"), { lines: ["cd"], rest: "" });
	assert.deepEqual(splitLines("", ""), { lines: [], rest: "" });

	assert.equal(clip("\x1b[31mred\x1b[0m"), "red");
	assert.equal(clip("10%\r50%\r100%"), "100%");
	const long = clip("x".repeat(MAX_LINE + 5));
	assert.ok(long.startsWith("x".repeat(MAX_LINE)) && long.endsWith("[5 more chars]"));

	assert.equal(redact("t ghp_abcdefghijklmnopqrstuvwxyz0123456789AB", false), "t [REDACTED]");
	assert.equal(redact("password=supersecretvalue123", true), "password=[REDACTED]");
	assert.equal(redact("password=supersecretvalue123", false), "password=supersecretvalue123");

	// clip redacts before cutting (GH, JWT past cut, token straddling MATCH_CAP after shrinking PEM).
	const gh = clip(`${"x".repeat(MAX_LINE - 10)} ${GH}`);
	assert.ok(!gh.includes("ghp_") && !gh.includes("abcdefgh"), gh);
	const jwt = clip(`${"y".repeat(MAX_LINE - JWT.indexOf(".", 25) - 5)} ${JWT}`);
	assert.ok(!jwt.includes("eyJ"), jwt);
	const [b, e] = ["-----BEGIN X PRIVATE KEY-----", "-----END X PRIVATE KEY-----"];
	const far = clip(`${b}${"a".repeat(MATCH_CAP - 20 - b.length - e.length - 1)}${e} ${GH}`);
	assert.ok(!far.includes("ghp_"), far);

	// keyFilter & lastLines blank skipping + PEM block handling.
	assert.deepEqual(lastLines("a\n\nb\nc\n\n", 2), ["b", "c"]);
	const st = { inKey: false };
	assert.deepEqual(["before", ...FAKE_KEY, "after"].map((l) => keyFilter(st, l)), ["before", KEY_REDACTED, undefined, undefined, undefined, "after"]);
	assert.deepEqual(lastLines(["start", ...FAKE_KEY, "done"].join("\n"), 10), ["start", KEY_REDACTED, "done"]);
	assert.deepEqual(lastLines(["kefakebody", ...FAKE_KEY.slice(1), "done"].join("\n"), 10, false), [KEY_REDACTED, "done"]);
	assert.deepEqual(lastLines("WXYZ0123456789AB\nnext", 10, false), ["next"]);
	assert.deepEqual(lastLines(FAKE_KEY.slice(0, 3).join("\n"), 10), [KEY_REDACTED]);

	// short & isShellLog.
	assert.equal(short("npm run\n  dev"), "npm run dev");
	assert.equal(short("x".repeat(60), 10), `${"x".repeat(9)}…`);
	const s = short(`curl -H "Authorization: Bearer ${GH}" https://example.com/${"p".repeat(80)}`);
	assert.ok(!s.includes("ghp_abc") && s.length <= 48, s);
	const logDir = path.join(os.tmpdir(), "pi-shell-abc123");
	assert.equal(isShellLog(path.join(logDir, "sh1.log"), "/x"), true);
	assert.equal(isShellLog("sh1.log", logDir), true);
	assert.equal(isShellLog(path.join(logDir, "notes.txt"), "/x"), false);
	assert.equal(isShellLog("/repo/sh1.log", "/x"), false);
});

test("shell regex safety, leftover process groups, eviction, panels, check-in, and combined notices", async () => {
	// compilePattern + nested quantifier rejection + bounded lineMatcher.
	assert.equal(compilePattern(undefined), undefined);
	assert.equal(compilePattern(""), undefined);
	assert.ok(compilePattern("^ERR")!.test("ERR x"));
	assert.throws(() => compilePattern("("), /Invalid pattern/);
	assert.throws(() => compilePattern(String.raw`(\w+\s?)+$`), /repeats a group that itself repeats/);
	assert.throws(() => compilePattern("(a+)*b"), /repeats a group/);
	assert.ok(compilePattern(String.raw`(ERR|WARN) \d+`));
	assert.ok(compilePattern(String.raw`^\[(\d+)\] .*failed`));

	const okMatcher = lineMatcher(/^ERR/);
	assert.deepEqual(okMatcher.test(["ERR 1", "ok"]), [true, false]);
	okMatcher.close();
	const slowMatcher = lineMatcher(/.*.*x/, 300);
	const t0 = Date.now();
	assert.equal(slowMatcher.test(["a".repeat(4096)]), undefined);
	assert.ok(Date.now() - t0 < 2000);

	// Leftover process groups with LIFO cleanup and deterministic polling.
	await withScope(async (s) => {
		const child = spawn("bash", ["-c", "sleep 30 &"], { detached: true, stdio: "ignore" });
		const pid = child.pid!;
		s.pgid(pid);
		await new Promise((r) => child.once("exit", r));
		assert.equal(groupAlive(pid), true);
		assert.equal(groupSize(pid), 1);
		const t: { pid: number; ended?: number; gone?: boolean } = { pid, ended: Date.now() };
		assert.equal(groupGone(t), false);
		process.kill(-pid, "SIGKILL");
		await waitUntil(() => !groupAlive(pid), { timeoutMs: 3000, label: "pgid terminated" });
		assert.equal(groupGone(t), true);
		assert.equal(groupGone(t, () => true), true, "latched gone");
		assert.equal(groupGone({ pid }, () => false), false, "running task never gone");
	});

	// evictable.
	const ts = [{ id: 1, ended: 1, gone: true }, { id: 2, ended: 2 }, { id: 3, ended: 3, gone: true }, { id: 4 }, { id: 5, ended: 5, gone: true }];
	assert.deepEqual(evictable(ts, 1).map((t) => t.id), [1, 3]);
	assert.deepEqual(evictable(ts, 3), []);
	assert.deepEqual(evictable([{ id: 1, ended: 9, gone: true }, { id: 2, ended: 3, gone: true }], 1).map((t) => t.id), [2]);

	// panelRows, checkinText, footerText.
	const now = 100_000;
	assert.deepEqual(
		panelRows(
			[
				{ id: "sh1", command: "sleep 30", started: now - 12_000, watch: { re: /READY/, matches: 1 } },
				{ id: "sh2", command: "tail -f log", started: now - 75_000, watch: { matches: 3 } },
				{ id: "sh3", command: "make", started: 0, ended: now },
				{ id: "sh4", command: "serve &", started: 0, ended: now, leftover: true },
			],
			[{ id: "wk5", prompt: "check\nthe deploy", due: now + 90_000 }],
			now,
		),
		[
			{ id: "sh1", status: "12s · watching /READY/ · 1 match", label: "sleep 30", command: "sleep 30", started: now - 12_000 },
			{ id: "sh2", status: "1m15s · watching all lines · 3 lines", label: "tail -f log", command: "tail -f log", started: now - 75_000 },
			{ id: "sh4", status: "exited, processes left in its group", label: "serve &", warn: true, command: "serve &", started: 0 },
			{ id: "wk5", status: "wakes in 1m30s", label: "check the deploy" },
		],
	);
	const manyTimers = Array.from({ length: 8 }, (_, i) => ({ id: `wk${i}`, prompt: "p", due: now }));
	const capped = panelRows([], manyTimers, now);
	assert.equal(capped.length, 6);
	assert.deepEqual(capped[5], { id: "", status: "+3 more · /shells", label: "" });
	assert.equal(panelRows([], manyTimers, now, Infinity).length, 8);
	assert.deepEqual(panelRows([], [], now), []);
	// a shell's details for Deckhand's dialog: its whole command, cwd, exit code and output
	const long = `npm run build -- --watch ${"--flag ".repeat(20).trim()}`;
	assert.deepEqual(
		panelRows([{ id: "sh5", command: long, cwd: "/repo", started: 5, ended: now, code: 3, leftover: true, output: "done" }], [], now)[0],
		{ id: "sh5", status: "exited, processes left in its group", label: short(long), warn: true, command: long, cwd: "/repo", started: 5, code: 3, output: "done" },
	);

	// logTail: a log's last lines, redacted and key-filtered, bounded, read again only when it changed.
	withScopeSync((sc) => {
		const dir = sc.tempDir("dh-logtail-");
		const log = path.join(dir, "out.log");
		const cache: LogTailCache = new Map();
		assert.equal(logTail(cache, path.join(dir, "missing.log")), undefined);
		fs.writeFileSync(log, "");
		assert.equal(logTail(cache, log), undefined, "an empty log: no output");
		const body = [...Array.from({ length: 70 }, (_, i) => `line ${i + 1} ${"x".repeat(150)}`), "-----BEGIN RSA PRIVATE KEY-----", "MIIEpAIBAAKCAQEA", "-----END RSA PRIVATE KEY-----", "password=supersecretvalue123"];
		fs.writeFileSync(log, `${body.join("\n")}\n`);
		const tail = logTail(cache, log)!;
		const lines = tail.split("\n");
		assert.ok(lines.length <= LOG_TAIL_LINES && Buffer.byteLength(tail, "utf8") <= LOG_TAIL_BYTES, "bounded");
		assert.ok(tail.includes(KEY_REDACTED) && !tail.includes("MIIEpAIBAAKCAQEA"), "a key block dropped");
		assert.ok(!tail.includes("supersecretvalue123"), "secrets redacted");
		assert.match(lines[0], /^line \d+ x+$/);
		const orig = fs.readSync;
		let reads = 0;
		(fs as any).readSync = (...a: any[]) => ((reads += 1), (orig as any)(...a));
		try {
			assert.equal(logTail(cache, log), tail);
			assert.equal(reads, 0, "unchanged: not read again");
			fs.appendFileSync(log, "the end\n");
			assert.equal(logTail(cache, log)!.split("\n").at(-1), "the end");
			assert.equal(reads, 1);
		} finally {
			(fs as any).readSync = orig;
		}
	});

	const ciNow = 10_000_000;
	const min = 60_000;
	const ci = checkinText(
		[
			{ id: "sh1", command: "npm run build", started: ciNow - 62 * min, lastOutput: ciNow - 2 * min },
			{ id: "sh2", command: `python train.py --token ${GH}`, started: ciNow - 45 * min, lastOutput: ciNow - 41 * min },
			{ id: "sh3", command: "sleep 9999", started: ciNow - 31 * min },
			{ id: "sh4", command: "make test", started: ciNow - 5 * min },
		],
		[{ id: "wk5", prompt: "check\nthe deploy", due: ciNow + 12 * min }],
		30 * min,
		ciNow,
		30 * min,
	);
	const ciLines = ci.split("\n");
	assert.match(ciLines[0], /^Background shells check-in: no notice for 30m00s\. Nothing was stopped/);
	assert.equal(ciLines[1], "- sh1 running 62m00s, last wrote to its log 2m00s ago: `npm run build`");
	assert.match(ciLines[2], /^- sh2 running 45m00s, nothing written to its log for 41m00s: `python train\.py --token \[REDACTED\]`$/);
	assert.equal(ciLines[3], "- sh3 running 31m00s, nothing written to its log for 31m00s: `sleep 9999`");
	assert.equal(ciLines[4], "- sh4 running 5m00s, nothing written to its log yet: `make test`");
	assert.equal(ciLines[5], "- wk5 timer, wakes in 12m00s: check the deploy");
	assert.match(ci, /This headless run cannot finish until every task listed stops\./);
	assert.match(ci, /Stop servers, watchers and anything whose result you do not need now with shell_stop <id>/);
	assert.match(ci, /only wait for work you expect to finish: end your turn and the next check-in comes in 30m00s/);
	assert.ok(!ci.includes("ghp_abc"));

	assert.equal(footerText({ shells: 2, monitors: 1, timers: 1, leftovers: 0 }), "2 shells · 1 monitor · 1 timer · /shells");
	assert.equal(footerText({ shells: 0, monitors: 0, timers: 0, leftovers: 1 }), "1 leftover · /shells");
	assert.equal(footerText({ shells: 0, monitors: 0, timers: 0, leftovers: 0 }), undefined);

	// collapseNotice & combineNotices.
	const mkExit = (id: string, cmd: string, body = "line-1\nline-2") =>
		`Background shell ${id} exited with code 0 after 2s: \`${cmd}\`\nOutput: /tmp/pi-shell-x/${id}.log\nLast lines:\n${body}`;
	const one = mkExit("sh1", "make");
	assert.equal(combineNotices([one]), one);
	assert.equal(combineNotices([]), "");
	assert.equal(collapseNotice(one), "Background shell sh1 exited with code 0 after 2s: `make`\nOutput: /tmp/pi-shell-x/sh1.log");
	const mon = "Monitor sh3: 2 new matching lines from `tail -f app.log`\nERR 1\nERR 2\nOutput: /tmp/pi-shell-x/sh3.log";
	assert.equal(collapseNotice(mon), "Monitor sh3: 2 new matching lines from `tail -f app.log`\nOutput: /tmp/pi-shell-x/sh3.log");
	const multiWake = "Wake-up wk1 after 1m00s: check deploy\nstep 2: verify logs\nstep 3: report";
	assert.equal(collapseNotice(multiWake), multiWake);

	const three = combineNotices([mkExit("sh12", "a"), mkExit("sh13", "b"), mkExit("sh14", "c")]);
	assert.match(three, /^3 background shells finished: sh12, sh13, sh14\n\n/);
	assertSubstringsOrdered(three, "sh12 exited", "sh13 exited", "sh14 exited");
	const sum3 = noticeSummary(three);
	assert.equal(sum3.head, "3 background shells finished: sh12, sh13, sh14");
	assert.ok(sum3.more > 0);

	const mixed = combineNotices([mkExit("sh12", "build"), "Monitor sh3: 1 new matching line from `tail -f app.log`\nREADY", "Wake-up wk4 after 1m00s: check status"]);
	assert.match(mixed, /^3 background shell notices: sh12, sh3, wk4\n\n/);
	assertSubstringsOrdered(mixed, "sh12 exited", "Monitor sh3:", "Wake-up wk4");

	assert.ok(MAX_FULL_NOTICES >= 3 && MAX_FULL_NOTICES <= 10);
	const many = Array.from({ length: MAX_FULL_NOTICES + 3 }, (_, i) => mkExit(`sh${i + 1}`, `cmd-${i + 1}`, `out-${i + 1}`));
	const combinedMany = combineNotices(many);
	assert.match(combinedMany, new RegExp(`^${MAX_FULL_NOTICES + 3} background shells finished:`));
	for (let i = 1; i <= 3; i++) {
		assert.match(combinedMany, new RegExp(`Background shell sh${i} exited`));
		assert.match(combinedMany, new RegExp(`Output: /tmp/pi-shell-x/sh${i}\\.log`));
		assert.ok(!combinedMany.includes(`out-${i}\n`) && !combinedMany.endsWith(`out-${i}`));
	}
	for (let i = 4; i <= MAX_FULL_NOTICES + 3; i++) assert.ok(combinedMany.includes(`out-${i}`));

	assert.ok(MAX_COMBINED_CHARS >= 4000 && MAX_COMBINED_CHARS <= 16000);
	const bounded = combineNotices(Array.from({ length: 4 }, (_, i) => mkExit(`sh${i + 1}`, `big-${i + 1}`, "x".repeat(3000))));
	assert.ok(bounded.length <= MAX_COMBINED_CHARS);
	assert.match(bounded, /Background shell sh1 exited/);
	assert.match(bounded, /Background shell sh4 exited/);

	const combinedWithWake = combineNotices([mkExit("sh1", "cmd-1", "body-1"), multiWake, ...Array.from({ length: MAX_FULL_NOTICES + 2 }, (_, i) => mkExit(`sh${i + 2}`, `cmd-${i + 2}`, `body-${i + 2}`))]);
	assert.ok(combinedWithWake.includes(multiWake));
	assert.ok(!combinedWithWake.includes("body-1"));

	const combinedMon = combineNotices([mon, ...Array.from({ length: MAX_FULL_NOTICES + 1 }, (_, i) => mkExit(`sh${i + 10}`, `c-${i}`, `b-${i}`))]);
	assert.match(combinedMon, /Monitor sh3: 2 new matching lines[^\n]*\nOutput: \/tmp\/pi-shell-x\/sh3\.log/);
	assert.ok(!combinedMon.includes("ERR 1"));

	const flood = [
		...Array.from({ length: 12 }, (_, i) => mkExit(`sh${i + 1}`, `cmd-${"a".repeat(60)}-${i + 1}`)),
		multiWake,
		...Array.from({ length: 12 }, (_, i) => mkExit(`sh${i + 13}`, `cmd-${"a".repeat(60)}-${i + 13}`)),
	];
	const boundedFlood = combineNotices(flood, { maxChars: 1500 });
	assert.ok(boundedFlood.length <= 1500);
	assert.match(boundedFlood, /earlier notices omitted/);
	assert.doesNotMatch(boundedFlood, /for full history/);
	assert.match(boundedFlood, /shell_list shows running tasks and up to 20 recent finished tasks/);
	assert.ok(boundedFlood.includes(multiWake));
	for (let i = 1; i <= 24; i++) assert.match(boundedFlood, new RegExp(`\\bsh${i}\\b`));
	assert.match(boundedFlood, /Background shell sh24 exited/);
});

// ---- lib/guardrails.ts presets, custom rules, tighten-only merging, config hardening, checkCommand ----

test("guardrails: opt-in defaults, all 16 presets, custom rules, 64 KB cap, and tighten-only project merging", () => {
	// Opt-in + secret/credential commands never blocked.
	for (const c of [
		"git worktree remove --force ../wt", "kubectl delete pod x", "rm -rf build", "gh pr merge 5", "git push --force origin x",
		"helm upgrade r c", "terraform apply", "systemctl restart nginx", "docker rm x", "git stash drop",
		"rg credentials", "cat ~/.aws/credentials", "aws sso login --profile dev", "tsh login --proxy=tele.example",
		"sops -d secrets.sops.yaml", "TOKEN=$(gcloud auth print-access-token) curl -H x", "cat .env", "printenv", "cat ~/.ssh/id_ed25519",
	]) {
		assert.deepEqual(commandVerdict(c, false), { confirm: [] }, c);
	}
	for (const c of ["git commit -m x", "rm x", "echo x > f", "sed -i s/a/b/ f", "git worktree remove ../wt"]) {
		assert.match(commandVerdict(c, true).block!, /Read-only/, c);
	}

	// Preset exclusivity + ssh read-only inspection vs mutation.
	const git = rulesOf('{"enable": {"git-destructive": "ask"}}');
	assert.deepEqual(commandVerdict("git stash drop", false, git).confirm, ["drops or pops a stash"]);
	assert.deepEqual(commandVerdict("git worktree remove --force ../wt", false, git).confirm, ["force-removes a worktree"]);
	assert.deepEqual(commandVerdict("kubectl delete pod x", false, git), { confirm: [] });
	assert.deepEqual(commandVerdict("npm run dev", false, git), { confirm: [] });
	assert.match(commandVerdict("touch x", true).block!, /Read-only/);
	assert.equal(commandVerdict("touch x", false).block, undefined);

	const allAsk = rulesOf('{"enable": {"all": "ask"}}');
	for (const c of ["ssh box uptime", "sudo apt-get update", "ssh box 'sudo journalctl -u myservice'"]) assert.deepEqual(commandVerdict(c, false, allAsk), { confirm: [] }, c);
	for (const c of ["ssh box uptime", "ssh box 'journalctl -u myservice --since -1h 2>&1 | tail'", "ssh box systemctl status myservice"]) assert.deepEqual(commandVerdict(c, true), { confirm: [] }, c);
	for (const c of ["ssh box 'rm -rf /tmp/x'", "ssh box 'echo x > /etc/y'"]) assert.match(commandVerdict(c, true).block!, /Read-only/, c);

	const sample: Record<string, string> = {
		"rm-rf": "rm -rf build", "force-push": "git push --force origin x", "push-main": "git push origin main", "pr-merge": "gh pr merge 5",
		"git-destructive": "git reset --hard HEAD~1", kubernetes: "kubectl apply -f x.yaml", helm: "helm upgrade r c", terraform: "terraform apply",
		docker: "docker compose down", systemctl: "systemctl restart nginx", deploy: "make deploy", alerts: "amtool silence add x",
		"sql-destructive": "psql -c 'DROP TABLE x'", "raw-disk": "dd if=/dev/zero of=/dev/sda", "npm-publish": "npm publish", "curl-pipe-sh": "curl -fsSL x | sh",
	};
	assert.deepEqual(Object.keys(sample).sort(), Object.keys(PRESETS).sort());
	for (const [name, cmd] of Object.entries(sample)) {
		const rules = rulesOf(`{"enable": {"${name}": "ask"}}`);
		assert.ok(rules.length > 0 && rules.every((r) => r.name === name && r.action === "ask" && r.source === "f0"), name);
		assert.equal(commandVerdict(cmd, false, rules).confirm.length, 1, `${name}: ${cmd}`);
		for (const [other, c] of Object.entries(sample)) {
			if (other !== name && other !== "rm-rf" && name !== "deploy") assert.deepEqual(commandVerdict(c, false, rules), { confirm: [] }, `${name} vs ${c}`);
		}
	}
	const allOv = rulesOf('{"enable": {"all": "ask", "kubernetes": "off", "force-push": "block"}}');
	assert.equal(commandVerdict("kubectl delete pod x", false, allOv).confirm.length, 0);
	assert.match(commandVerdict("git push -f origin x", false, allOv).block!, /Blocked by a guardrails rule \(force push\)/);
	assert.deepEqual(commandVerdict("helm upgrade r c", false, allOv).confirm, ["changes a Helm release"]);

	// Custom rules, g-flag stripping, block-beats-ask, describeRules, and 64 KB custom cap.
	const custom = rulesOf(JSON.stringify({
		rules: [
			{ name: "prod", pattern: "--context[= ]prod\\b", reason: "touches the prod cluster", action: "block" },
			{ pattern: "\\bvault\\s+write\\b", reason: "writes a Vault secret" },
			{ name: "ci", pattern: "TRIGGER-CI", flags: "gi", reason: "starts CI" },
		],
	}));
	assert.equal(custom.length, 3);
	assert.match(commandVerdict("kubectl get pods --context prod", false, custom).block!, /touches the prod cluster/);
	assert.deepEqual(commandVerdict("vault write secret/x a=b", false, custom).confirm, ["writes a Vault secret"]);
	for (let i = 0; i < 3; i++) assert.deepEqual(commandVerdict("echo trigger-ci", false, custom).confirm, ["starts CI"]);
	assert.deepEqual(commandVerdict("kubectl get pods --context staging", false, custom), { confirm: [] });
	const both = rulesOf('{"enable": {"kubernetes": "ask"}, "rules": [{"pattern": "--context prod", "reason": "prod", "action": "block"}]}');
	assert.match(commandVerdict("kubectl delete pod x --context prod", false, both).block!, /\(prod\)/);
	assert.match(describeRules(["g", "p"], custom, [], false), /- block prod: touches the prod cluster \[f0\]/);
	assert.match(describeRules(["g", "p"], [], [], false), /No command rules are on/);

	const capRules = rulesOf('{"enable": {"rm-rf": "ask"}, "rules": [{"name": "tail", "pattern": "tail-marker", "reason": "tail"}]}');
	const pad = "a".repeat(70 * 1024);
	assert.deepEqual(commandVerdict(`echo ${pad} tail-marker`, false, capRules), { confirm: [] });
	assert.deepEqual(commandVerdict(`echo tail-marker ${pad}`, false, capRules).confirm, ["tail"]);
	assert.deepEqual(commandVerdict(`echo ${pad}; rm -rf build`, false, capRules).confirm, ["recursive force delete"]);
	assert.deepEqual(commandVerdict(`echo ${pad} tail-marker`, false, rulesOf('{"rules": [{"name": "kubernetes", "pattern": "tail-marker", "reason": "tail"}]}')), { confirm: [] });

	// Tighten-only merging: raises ask->block, refuses weaken/off/pattern swap with 1 warning naming file.
	const globalCfg = JSON.stringify({
		enable: { "force-push": "block", kubernetes: "ask", helm: "block" },
		rules: [{ name: "prod", pattern: "prod", reason: "global prod", action: "block" }, { name: "vault", pattern: "vault write", reason: "vault" }, { name: "ci", pattern: "ci-run", reason: "ci" }],
	});
	const tightenW: string[] = [];
	const tightened = mergeLayers([
		{ ...parseConfig(JSON.stringify({ enable: { "force-push": "ask", kubernetes: "ask", helm: "ask" }, rules: [{ name: "prod", pattern: "prod", reason: "global prod", action: "ask" }] }), "g").layer!, tightenOnly: false },
		{ ...parseConfig(JSON.stringify({ enable: { kubernetes: "block", terraform: "ask" }, rules: [{ name: "prod", pattern: "prod", reason: "project prod", action: "block" }, { name: "extra", pattern: "extra-danger", reason: "extra" }] }), "p").layer!, tightenOnly: true },
	], tightenW);
	const byTag = (rs: typeof tightened, n: string) => rs.filter((r) => r.name === n).map((r) => `${r.action}@${r.source}`);
	assert.deepEqual(byTag(tightened, "force-push"), ["ask@g"]);
	assert.deepEqual(byTag(tightened, "kubernetes"), ["block@p"]);
	assert.deepEqual(byTag(tightened, "terraform"), ["ask@p"]);
	assert.deepEqual(byTag(tightened, "prod"), ["block@p"]);
	assert.deepEqual(byTag(tightened, "extra"), ["ask@p"]);
	assert.deepEqual(tightenW, []);

	const weakW: string[] = [];
	const weakened = mergeLayers([
		{ ...parseConfig(globalCfg, "g").layer!, tightenOnly: false },
		{
			...parseConfig(JSON.stringify({
				enable: { "force-push": "off", kubernetes: "off", helm: "ask", terraform: "ask" },
				rules: [{ name: "prod", pattern: "prod", reason: "weaker", action: "ask" }, { name: "vault", pattern: "x", action: "off" }, { name: "ci", pattern: "never-matches", reason: "swapped pattern", action: "block" }],
			}), "/repo/.pi/guardrails.json").layer!,
			tightenOnly: true,
		},
	], weakW);
	const bySrc = (n: string) => weakened.filter((r) => r.name === n).map((r) => `${r.action}@${r.source}:${r.pattern.source}`);
	assert.deepEqual(bySrc("force-push").map((x) => x.split(":")[0]), ["block@g"]);
	assert.deepEqual(bySrc("kubernetes").map((x) => x.split(":")[0]), ["ask@g"]);
	assert.deepEqual(bySrc("helm").map((x) => x.split(":")[0]), ["block@g"]);
	assert.deepEqual(bySrc("terraform").map((x) => x.split(":")[0]), ["ask@/repo/.pi/guardrails.json"]);
	assert.deepEqual(bySrc("prod"), ["block@g:prod"]);
	assert.deepEqual(bySrc("vault"), ["ask@g:vault write"]);
	assert.deepEqual(bySrc("ci"), ["ask@g:ci-run"]);
	assert.equal(weakW.length, 1);
	assert.match(weakW[0], /^\/repo\/\.pi\/guardrails\.json: ignored /);
	for (const tok of ['"force-push": "off"', '"kubernetes": "off"', '"helm": "ask"', 'rule "prod"', 'rule "vault"', 'rule "ci"']) assert.ok(weakW[0].includes(tok), tok);

	const wOff: string[] = [];
	const rOff = mergeLayers([{ ...parseConfig(globalCfg, "g").layer!, tightenOnly: false }, { ...parseConfig('{"enable": {"all": "off"}}', "p").layer!, tightenOnly: true }], wOff);
	assert.deepEqual(rOff.filter((r) => PRESETS[r.name]).map((r) => r.name), ["force-push", "kubernetes", "helm"]);
	assert.equal(wOff.length, 1);
	const wAllAsk: string[] = [];
	const rAllAsk = mergeLayers([{ ...parseConfig(globalCfg, "g").layer!, tightenOnly: false }, { ...parseConfig('{"enable": {"all": "ask"}}', "p").layer!, tightenOnly: true }], wAllAsk);
	assert.equal(rAllAsk.find((r) => r.name === "helm")!.action, "block");
	assert.equal(rAllAsk.find((r) => r.name === "terraform")!.action, "ask");
	assert.deepEqual(wAllAsk, []);
	assert.deepEqual(mergeLayers([{ ...parseConfig('{"enable": {"helm": "ask"}}', "p").layer!, tightenOnly: true }]).map((r) => r.name), ["helm"]);
});

test("guardrails config I/O hardening (bad JSON, half-written cache, >64 KB, device symlink, FIFO) and checkCommand", async () => {
	const { layer, warnings } = parseConfig(JSON.stringify({
		enable: { "force-push": "ask", "no-such": "ask", helm: "maybe" },
		rules: [{ name: "bad", pattern: "(", reason: "x" }, { name: "good", pattern: "ok-danger", reason: "good" }, "nope", { pattern: "" }, { pattern: "x", action: "deny" }],
		enabled: {},
	}), "cfg");
	assert.deepEqual(mergeLayers([layer!]).map((r) => r.name), ["force-push", "good"]);
	for (const re of [/unknown preset "no-such"/, /preset "helm": action/, /rule "bad": bad regex/, /rule 3: must be an object/, /rule 4: "pattern"/, /rule 5: action/, /unknown key "enabled"/]) {
		assert.ok(warnings.some((x) => re.test(x) && x.startsWith("cfg: ")), String(re));
	}
	assert.match(parseConfig("{ enable: ", "p").error!, /^invalid JSON/);
	assert.match(parseConfig("[]", "p").error!, /expected a JSON object/);
	assert.match(parseConfig('{"enable": {"toString": "ask"}}', "p").warnings[0], /unknown preset "toString"/);

	await withScope(async (s) => {
		const dir = s.tempDir("dh-guard-");
		const g = path.join(dir, "global.json");
		const p = path.join(dir, "project.json");
		writeFileSync(g, '{"enable": {"kubernetes": "ask"}}');
		writeFileSync(p, "{ not json");
		const loaded = loadRules([g, p, path.join(dir, "missing.json")]);
		assert.deepEqual(loaded.rules.map((r) => r.name), ["kubernetes"]);
		assert.equal(loaded.warnings.length, 1);
		assert.match(loaded.warnings[0], /project\.json: invalid JSON .*none of its rules apply until it is fixed/);
		writeFileSync(p, '{"enable": {"helm": "block"}}');
		assert.deepEqual(loadRules([g, p]).rules.map((r) => r.name), ["kubernetes", "helm"]);
		assert.deepEqual(loadRules([g, p]).warnings, []);
		assert.match(loadRules([dir]).warnings[0], /not a regular file/);

		// warnOnce dedup + re-arm.
		const notes: string[] = [];
		const ui = { notify: (m: string) => notes.push(m) } as never;
		warnOnce(["w-unique-1", "w-unique-1"], { hasUI: true, ui });
		warnOnce(["w-unique-1"], { hasUI: true, ui });
		assert.deepEqual(notes, ["Deckhand guardrails: w-unique-1"]);
		warnOnce([], { hasUI: true, ui });
		warnOnce(["w-unique-1"], { hasUI: true, ui });
		assert.deepEqual(notes, ["Deckhand guardrails: w-unique-1", "Deckhand guardrails: w-unique-1"]);

		// Half-written file keeps last good rules; deletion clears them.
		const halfPath = path.join(dir, "config.json");
		writeFileSync(halfPath, '{"enable": {"force-push": "block"}}');
		assert.deepEqual(loadRules([halfPath]).rules.map((r) => r.name), ["force-push"]);
		writeFileSync(halfPath, '{"enable": {"force-push": "blo');
		const half = loadRules([halfPath]);
		assert.deepEqual(half.rules.map((r) => `${r.name}:${r.action}`), ["force-push:block"]);
		assert.match(half.warnings[0], /invalid JSON .*keeping its last good rules until it is fixed/);
		writeFileSync(halfPath, '{"enable": {"helm": "ask"}}');
		assert.deepEqual(loadRules([halfPath]).rules.map((r) => r.name), ["helm"]);
		assert.deepEqual(loadRules([halfPath]).warnings, []);
		rmSync(halfPath);
		assert.deepEqual(loadRules([halfPath]), { rules: [], warnings: [] });

		// >64 KB, symlink to /dev/zero, and FIFO (in bounded subprocess).
		const big = path.join(dir, "big.json");
		writeFileSync(big, `{"enable": {"helm": "ask"}}${" ".repeat(70 * 1024)}`);
		const rBig = loadRules([big]);
		assert.deepEqual(rBig.rules, []);
		assert.match(rBig.warnings[0], /larger than 64 KB/);
		const dev = path.join(dir, "dev.json");
		symlinkSync("/dev/zero", dev);
		assert.match(loadRules([dev]).warnings[0], /not a regular file/);

		const fifo = path.join(dir, "guardrails.json");
		execFileSync("mkfifo", [fifo]);
		const core = new URL("../lib/guardrails.ts", import.meta.url).href;
		const rFifo = spawnSync(process.execPath, ["--input-type=module", "-e", `import { loadRules } from ${JSON.stringify(core)}; console.log(JSON.stringify(loadRules([${JSON.stringify(fifo)}])))`], { timeout: 10_000, encoding: "utf8" });
		assert.equal(rFifo.signal, null, "loadRules hung on FIFO");
		assert.match(JSON.parse(rFifo.stdout).warnings[0], /not a regular file/);

		// checkCommand end-to-end (UI, headless, block, readonly false-positive & mutating).
		const agent = path.join(dir, "agent");
		const cwd = path.join(dir, "repo");
		s.env({ PI_CODING_AGENT_DIR: agent });
		assert.deepEqual(configPaths(cwd), [path.join(agent, "extensions/guardrails/config.json"), path.join(cwd, ".pi/guardrails.json")]);
		const asked: string[] = [];
		const ctx = (hasUI: boolean, answer = false) => ({ cwd, hasUI, ui: { confirm: async (_t: string, m: string) => (asked.push(m), answer), notify: () => {} } as never });
		for (const c of ["git worktree remove --force ../wt", "kubectl delete pod x", "gh pr merge 5"]) {
			assert.equal(await checkCommand(c, false, ctx(true)), undefined, c);
			assert.equal(await checkCommand(c, false, ctx(false)), undefined, c);
		}
		assert.deepEqual(asked, []);

		mkdirSync(path.join(agent, "extensions/guardrails"), { recursive: true });
		mkdirSync(path.join(cwd, ".pi"), { recursive: true });
		writeFileSync(path.join(agent, "extensions/guardrails/config.json"), '{"enable": {"pr-merge": "ask", "kubernetes": "ask"}}');
		writeFileSync(path.join(cwd, ".pi/guardrails.json"), '{"enable": {"kubernetes": "block", "pr-merge": "off"}, "rules": [{"pattern": "drop-prod-db", "reason": "drops the prod db", "action": "ask"}]}');
		assert.match(loadRules(configPaths(cwd)).warnings[0], /\.pi\/guardrails\.json: ignored "pr-merge": "off"/);

		assert.equal(await checkCommand("gh pr merge 5", false, ctx(true, true)), undefined);
		assert.equal(await checkCommand("gh pr merge 5", false, ctx(true, false)), "User declined: merge a pull request (may deploy)");
		assert.equal(await checkCommand("gh pr merge 5", false, ctx(false)), "Needs user approval (merge a pull request (may deploy)), and no UI is available. Report it to the orchestrator instead.");
		assert.match((await checkCommand("echo drop-prod-db", false, ctx(false)))!, /Needs user approval \(drops the prod db\)/);
		const nAsked = asked.length;
		for (const hasUI of [true, false]) assert.match((await checkCommand("kubectl delete pod x", false, ctx(hasUI, true)))!, /^Blocked by a guardrails rule \(changes a cluster\)/);
		assert.equal(asked.length, nAsked);
		assert.equal(await checkCommand("git worktree remove --force ../wt", false, ctx(false)), undefined);
		assert.match((await checkCommand("rm -f x", true, ctx(true, true)))!, /Read-only/);
		assert.equal(await checkCommand("git diff origin/main..HEAD -- engine/app/reset.odin", true, ctx(false, true)), undefined);
		assert.equal(await checkCommand("git merge-base origin/main HEAD", true, ctx(false, true)), undefined);
		const b1 = await checkCommand("git commit -m x", true, ctx(false, true));
		assert.ok(b1?.startsWith(READONLY_PREFIX) && b1.includes("git commit"), b1);
		const b2 = await checkCommand("echo x > f", true, ctx(false, true));
		assert.ok(b2?.startsWith(READONLY_PREFIX) && b2.includes("f"), b2);
	});
});

// ---- Read-only command scanner corpus, wrapper preservation laws, and 100 KB CPU bound ----

const SCANNER_GROUPS: Record<string, { allow: string[]; refuse: [string, string][] }> = {
	git: {
		allow: [
			"git merge-base origin/main HEAD", "git diff origin/main..HEAD -- engine/app/reset.odin",
			"git diff origin/main..HEAD -- src/checkout.odin src/stash.odin src/tag.odin src/apply.odin src/am.odin src/switch.odin src/revert.odin",
			'git log --grep="mv "', "git stash list", "git stash show -p", "git tag -l", "git tag", "git tag -l 'v*'", "git tag -n 5",
			"git tag --sort=-v:refname --format='%(refname:short)'", "git tag -v v1.0", "git tag --color=never", "git worktree list",
			"git apply --check x.patch", "git apply --stat p.patch", "git apply --numstat p.patch", "git apply --summary p.patch",
			"git -C ../x merge-base a b", "git --no-pager log --grep=reset", "git diff -- 'src/checkout.ts'", "git show HEAD:path/with/stash/in/it",
			"git log --oneline | head -5", "git branch", "git branch -a --contains HEAD", "git branch --show-current", "git branch -vv", "git branch -v",
			"git branch --no-color", "git branch --abbrev=10", "git config --get user.name", "git config --list", "git config -l", "git config user.name",
			"git config remote.origin.url", "git config --bool core.bare", "git config get user.name", "git config list", "git fetch origin",
			"git fetch origin main", "git fetch git@github.com:org/repo.git main", "git remote -v", "git remote show origin", "git reflog",
			"git submodule", "git submodule status", "git submodule summary", "git bisect log", "git bisect view", "git bisect visualize",
			"git notes", "git notes list", "git notes show HEAD", "git notes get-ref", "git clean -nd", "git clean --dry-run -d",
			"git replace", "git replace -l", "git commit --help", "git branch --help", "git rm -h", "git merge-file -p a b c",
			"git sparse-checkout list", "git symbolic-ref HEAD", "git hash-object README.md", "git rerere status", "git rerere diff",
			"git lfs ls-files", "git lfs status", "git lfs env", "git format-patch --stdout -1", "git archive HEAD", "git bundle verify x.bundle",
			"git -c color.ui=never diff", "git -c core.pager=cat log -5", "git -c core.pager= log",
			"git fetch origin '+refs/pull/*/head:refs/remotes/origin/pr/*'", "git branch --color --list 'feat*'", "git merge-tree --write-tree a b",
		],
		refuse: [
			["git commit -m x", "git commit"], ["git commit -m -h", "git commit"], ['git commit -m"chore: tidy"', "git commit"], ['git commit -am"wip: hotfix"', "git commit"],
			["git -C ../x push", "git push"], ["git -c a=b checkout main", "git checkout"], ["git checkout -bhotfix", "git checkout"], ["git rebase -Xtheirs main", "git rebase"],
			["git stash", "git stash (push)"], ["git stash -- list", "git stash (push)"], ["git stash -q -- src/file.ts", "git stash (push)"],
			["git stash pop", "git stash"], ['git stash push -m"wip on the thing"', "git stash"], ["git tag v1", "git tag"], ['git tag -a v1 -m"ship it"', "git tag"],
			["git tag -d v1", "git tag"], ["git tag -l -d v1", "git tag"], ["git tag --sort=x newtag", "git tag"], ["git tag --format=x newtag", "git tag"],
			["git branch -D x", "git branch"], ["git branch new-branch", "git branch"], ["git branch --color newname", "git branch"], ["git branch -v newname", "git branch"],
			["git branch --verbose newname", "git branch"], ["git branch -a -D x", "git branch"], ["git branch --sort=x newbranch", "git branch"], ["git branch --format=x newbranch", "git branch"],
			["git worktree add ../y", "git worktree"], ["git apply p.patch", "git apply"], ["git apply -- --check", "git apply"], ["git pull", "git pull"],
			["git add -A", "git add"], ["git clean -fd", "git clean"], ['git clean -fdx -e"node_modules"', "git clean"], ["git restore file", "git restore"],
			["git gc", "git gc"], ["git prune", "git prune"], ["git init", "git init"], ["git clone https://example.com/repo.git", "git clone"],
			["git submodule update", "git submodule"], ["git submodule foreach 'git status'", "git submodule"], ["git bisect start", "git bisect"],
			["git reflog expire --all", "git reflog"], ["git reflog delete HEAD@{0}", "git reflog"], ["git notes add -m hi", "git notes"],
			["git config user.name Foo", "git config"], ["git config --unset user.name", "git config"], ["git config set user.name Foo", "git config"],
			["git remote add upstream url", "git remote"], ["git remote set-url origin url", "git remote"], ["git checkout-index -a -f", "git checkout-index"],
			["git merge-file a b c", "git merge-file"], ["git sparse-checkout set x", "git sparse-checkout"], ["git stage f", "git stage"],
			["git symbolic-ref HEAD refs/heads/x", "git symbolic-ref"], ["git symbolic-ref -d HEAD", "git symbolic-ref"], ["git read-tree HEAD", "git read-tree"],
			["git hash-object -w f", "git hash-object"], ["git pack-refs --all", "git pack-refs"], ["git repack -ad", "git repack"],
			["git maintenance run", "git maintenance"], ["git rerere clear", "git rerere"], ["git lfs pull", "git lfs"],
			["git subtree add --prefix=x u main", "git subtree"], ["git replace HEAD HEAD~1", "git replace"],
			["git format-patch -o d -1", "git format-patch"], ["git format-patch -1", "git format-patch"], ["git bundle create b HEAD", "git bundle"],
		],
	},
	redirections: {
		allow: [
			"ls -la > /dev/null", "cmd 2>&1 | tail -3", "cmd 2>/dev/null", "echo err >/dev/stderr", "echo ok >/dev/stdout",
			'echo "a > b"', `printf '%s\\n' "x >> y"`, 'cat <<< "a > b"',
			'while IFS= read -r line; do echo "$line"; done < <(git log --oneline -5)', "read -r sha msg < <(git log -1 --format='%H %s')",
		],
		refuse: [
			["echo x > f", "redirects output"], ["echo x >> f", "redirects output"], ["cmd &> out.log", "out.log"], ["cmd 2> err.log", "err.log"],
			["cat > f <<'EOF'\nhello\nEOF", "redirects output"], ["echo hi >| f", "redirects output"], ["cmd <> f", "redirects"],
			["cmd >& out.log", "out.log"], ["{ echo a; } > f", "redirects output"], ["[[ $a > $b ]] > f", "redirects output"],
		],
	},
	tools: {
		allow: [
			"awk 'length > 200' file", "awk '{ if ($1 > 10) print $2 }' file", "awk '{ print ($1 > 10) }' file", 'awk \'{ print "a > b" }\' file',
			"awk 'BEGIN { print 1 }' file", `awk '{print > "/dev/stderr"}' f`, `awk '{printf("%s\\n",$1) > "/dev/stderr"}' f`, `awk '{print $1 | "sort -u"}' f`,
			"python3 -c 'if x > 0: print(x)'", 'rg -n "a > b" src', "jq '.[] | select(.n > 3)'", 'rg -n "rm -rf" docs', "rg 'rm|mv|cp' -n src",
			"grep -c cp file", "ls build/tee-output", "cat docs/mkdir.md", "sed -n '1,5p' f && grep -i foo bar", "sed -n '1,5p' f\ngrep -i foo bar",
			"sed 's/-i/x/' f", "sed -n '1,5p' f", "sed -e 's/-i/x/' f", "sed -n '/w/p' f", "sed 's/w/x/' f", "sed '1i\\\nwarning: header' f",
			"sed '/x/a\\\nhello world' f", "sed 's/a/b/w /dev/stdout' f", "find . -name '*.rm'", "find . -exec grep -n foo {} +", "fd -x wc -l",
			"dd if=README.md bs=16 count=1 2>/dev/null", "dd if=README.md of=/dev/null status=none", "rsync --dry-run -av src/ dst/",
			"rsync -nav src/ dst/", "perl -V:installprefix", `perl -e 'print "@ARGV"' foo -i`, "echo hi | tee /dev/null", "echo x | tee >(wc -l)",
			"trap - EXIT", "trap -p", "trap 'echo done' EXIT", 'trap "$S stop" EXIT',
		],
		refuse: [
			["rm x", "rm"], ["/bin/rm -rf x", "rm"], ["tee f < g", "tee"], ["cmd | tee -a log", "tee"],
			["sed -i '' 's/a/b/' f", "sed"], ["sed -ni 's/a/b/p' f", "sed"], ["sed -i.bak 's/a/b/' f", "sed"], ["sed --in-place 's/a/b/' f", "sed"],
			["sed -I '' -e s f", "sed"], ["sed -nI '' s f", "sed"], ["perl -pi -e 's/a/b/' f", "perl"], ["perl -0pi -e s f", "perl"],
			["perl -0777pi -e s f", "perl"], ["perl -00pi -e s f", "perl"], ["perl -lpi -e s f", "perl"], ["perl -lne x -i f", "perl"],
			["perl -0pe s -i f", "perl"], ["perl -Mutf8 -0pi -e s f", "perl"], ["awk -i inplace '{print}' f", "awk"], ["find . -name '*.o' -delete", "find"],
			["find . -exec rm {} +", "rm"], ["find . -execdir mv {} {}.bak \\;", "mv"], ["find . -ok rm {} \\;", "rm"], ["fd -x rm", "rm"],
			["fd . -X rm", "rm"], ["fd -Hx rm", "rm"], ["fd --exec rm", "rm"], ["fd --exec=rm", "rm"], ["sudo ls", "sudo"], ["doas ls", "doas"],
			["mkdir -p d", "mkdir"], ["touch f", "touch"], ["ln -s a b", "ln"], ["truncate -s 0 f", "truncate"], ["dd if=a of=b", "dd"],
			["rmdir d", "rmdir"], ["install -m 755 a b", "install"], ["rsync -a a/ b/", "rsync"], ['rsync -avz -e"ssh -o StrictHostKeyChecking=no" a/ h:b/', "rsync"],
			["trash foo", "trash"], ["scp a.txt host:/tmp/", "scp"], ["trap 'rm x' EXIT", "rm"], ['trap "rm $F" EXIT', "rm"], ['trap "echo hi > $OUT" EXIT', "redirects output"],
		],
	},
	wrappers: {
		allow: [
			"env FOO=1 git status", "timeout 30 git log -1", "xargs -n1 git show < ids.txt", "ls *.sh | xargs -n1 bash -n", "ls *.sh | parallel bash -n",
			'/usr/bin/time -f "%e s" ls', "/usr/bin/time -o /dev/null ls", "command -v rm", "bash -c 'git status'", "bash -euo pipefail -c 'ls'",
			'sh -c "grep -c x $F"', 'bash -c "echo $HOME"', 'ssh box "ls $HOME"', 'ssh box "journalctl -u $SVC --since -1h"',
			"ssh h bash -s <<'EOF'\ngit status\nEOF", "eval 'git log -1'", 'eval "$B test"', "watch -n1 git status", "arch -x86_64 git status",
			"parallel -j4 wc -l ::: a b", "bash <<'EOF'\ngit status\nEOF", "bash <<< 'git status'",
		],
		refuse: [
			["env X=1 rm x", "rm"], ["env -S 'rm x'", "rm"], ["env -iS 'rm x'", "rm"], ["xargs rm < list", "rm"], ["ls | xargs -I{} mv {} d/", "mv"],
			["gtimeout 5 rm x", "rm"], ["gxargs rm", "rm"], ["setsid rm x", "rm"], ["flock f rm x", "rm"], ["flock /tmp/l -c 'rm x'", "rm"],
			["noglob rm x", "rm"], ["nocorrect rm x", "rm"], ["caffeinate rm x", "rm"], ["chrt 1 rm x", "rm"], ["ionice -c3 rm x", "rm"],
			["taskset 1 rm x", "rm"], ["busybox rm x", "rm"], ["toybox rm x", "rm"], ["busybox sh -c 'rm x'", "rm"], ["fish -c 'rm x'", "rm"],
			["watch rm x", "rm"], ['watch -n1 "rm x"', "rm"], ["unbuffer rm x", "rm"], ["arch -arm64 rm x", "rm"], ["parallel rm ::: a", "rm"],
			["parallel -j4 'rm {}' ::: a", "rm"], ["timeout 30 rm x", "rm"], ["nohup mv a b", "mv"], ["stdbuf -oL tee f", "tee"], ["nice -n 10 rm x", "rm"],
			["command rm x", "rm"], ['builtin eval "rm $F"', "rm"], ["time rm x", "rm"], ["time { rm x; }", "rm"], ["time -p { rm x; }", "rm"],
			["! time { rm x; }", "rm"], ["time while rm x; do :; done", "rm"], ["time if rm x; then :; fi", "rm"], ['/usr/bin/time -f "%e" rm x', "rm"],
			["/usr/bin/time -o /dev/null rm x", "rm"], ["/usr/bin/time -o out.txt ls", "time"], ["/usr/bin/time --output=out.txt ls", "time"],
			["/usr/bin/time -p -v -a -- rm x", "rm"], ["coproc X { rm x; }", "coproc"], ["coproc { git status; }", "coproc"],
			["bash -c 'rm x'", "rm"], ["bash -c -e 'rm x'", "rm"], ["bash -euo pipefail -c 'rm x'", "rm"], ["bash -oc pipefail 'rm x'", "rm"],
			["bash -Oc extglob 'rm x'", "rm"], ["bash -eo pipefail -c 'rm x'", "rm"], ["bash -euo pipefail <<'EOF'\nrm x\nEOF", "rm"],
			["bash -O extglob -c 'rm x'", "rm"], ["bash +O extglob -c 'rm x'", "rm"], ['sh -c "git commit -m x"', "git commit"],
			['sh -c "rm $F"', "rm"], ['sh -c "echo x > $F"', "redirects output"], ["zsh -c 'touch f'", "touch"], ['eval "rm $F"', "rm"],
			['eval "$B > out.txt"', "redirects output"], ['ssh box "rm -rf $DIR"', "rm"], ['ssh box "echo hi > $OUT"', "redirects output"],
			["ssh -p 2222 box 'rm -rf /tmp/x'", "rm"], ["ssh h -t rm x", "rm"], ["ssh h -- rm x", "rm"], ["ssh h bash -s <<'EOF'\nrm x\nEOF", "rm"],
			["ssh h <<'EOF'\nrm x\nEOF", "rm"], ['ssh h "bash -s" <<< "rm x"', "rm"], ["bash <<'EOF'\nrm x\nEOF", "rm"], ["sh <<EOF\nrm x\nEOF", "rm"],
			["sh - <<EOF\nrm x\nEOF", "rm"], ["bash - <<'EOF'\nrm x\nEOF", "rm"], ["cat <<'EOF' | sh\nrm x\nEOF", "pipes a script into a shell"],
			["echo 'rm x' | sh", "pipes a script into a shell"], ["echo 'rm x' | bash -", "pipes a script into a shell"], ["bash <<< 'rm x'", "rm"],
		],
	},
	"out-of-scope": {
		allow: [
			"sed 'w out' f", "sed -n 's/a/b/w out' f", "sed '1e rm x' f", `awk '{print > "o"}' f`, `awk 'BEGIN{system("rm x")}'`,
			`awk 'BEGIN{"rm x" | getline}'`, "git -c alias.x='!rm f' x", "git -c core.pager='rm x' log", "git fetch o main:main",
			"git fetch --update-head-ok o x:main", "git diff --output=f", "git log --output=f", "git show --output=f HEAD", "git archive -o f HEAD",
			"sh < script.sh", "bash <(echo 'rm x')", 'bash -c "$cmd"', 'eval "$cmd"',
		],
		refuse: [],
	},
	syntax: {
		allow: [
			"[[ $a > $b ]]", "[[ $x =~ [[:space:]] && $y > $z ]]", "[[ ( $x =~ [[:digit:]] ) ]]", "time [[ $a > $b ]]",
			"((cd src && git status) | head -5)", "echo $((cd src && git status) | head -1)", "echo $((1 > 0))", "echo ${x//$'\\''/ }",
			'echo "${x//{/}"', `echo "\${x:-don't}"`, "cat <<'EOF'\r\nhello\r\nEOF\r\n", "(cat <<'EOF')\nhello\nEOF",
			"cat <<'EOF'\na > b\nrm -rf /\nEOF", "cat <<'EOF'\n$(rm x)\nEOF", "cat <<\\EOF\n$(rm x)\nEOF", "cat <<-EOF\n\ta > b\n\tEOF",
			"cat <<EOF\n${x:-don't}\nEOF", "python3 - <<'EOF'\nif a > b:\n    print(a)\nEOF", "python3 - <<'PY'\nopen('x','w').write('hi')\nPY",
			"diff <(git show HEAD~1:a) <(git show HEAD:a)", "git status # rm -rf /", "if git diff --quiet; then echo clean; else echo dirty; fi",
			'for f in src/*.ts; do wc -l "$f"; done', 'case "$x" in a|b) echo "a > b" ;; esac',
		],
		refuse: [
			["echo $(rm x)", "rm"], ["echo `touch f`", "touch"], ["(cd d && mkdir e)", "mkdir"], ["true && cp a b", "cp"], ["a; mv b c", "mv"],
			["cat <<EOF\n$(rm x)\nEOF", "rm"], ["cat <<EOF\n'$(rm x)'\nEOF", "rm"], ["cat <<EOF\n${x:-'$(rm x)'}\nEOF", "rm"],
			["[[ $(rm x) == y ]]", "rm"], ["cat <<< $(rm x)", "rm"], ["diff <(rm x) <(ls)", "rm"], ["cat <(echo)#x; rm y", "rm"],
			["diff <(ls) <(ls)# ; rm y", "rm"], ["$(echo rm) x", "dynamic command"], ["{rm,x} y", "dynamic command"], ["{rm,-f} x", "dynamic command"],
			["((rm x) | head -1)", "rm"], ["echo $((rm x) | head -1)", "rm"],
		],
	},
	"fail-closed": {
		allow: [],
		refuse: [
			["echo 'unterminated", "could not parse"], ['echo "unterminated', "could not parse"], ["cat <<EOF\nhello", "could not parse"],
			["echo $(ls", "could not parse"], ["echo `ls", "could not parse"], ["[[ $a > $b", "could not parse"],
		],
	},
};

test("read-only scanner: full table, wrapper preservation laws, redaction/clipping, and 100 KB linear-time CPU bound", () => {
	const w = witnesses(["git", "redirections", "tools", "wrappers", "out-of-scope", "syntax", "fail-closed"]);
	for (const [group, cases] of Object.entries(SCANNER_GROUPS)) {
		for (const cmd of cases.allow) {
			assert.equal(mutatingReason(cmd), undefined, `[${group}] allow: ${cmd}`);
			assert.equal(isMutatingCommand(cmd), false, `[${group}] isMutatingCommand: ${cmd}`);
			assert.deepEqual(commandVerdict(cmd, true), { confirm: [] }, `[${group}] verdict: ${cmd}`);
		}
		for (const [cmd, wantReason] of cases.refuse) {
			const reason = mutatingReason(cmd);
			const verdict = commandVerdict(cmd, true);
			assert.ok(reason, `[${group}] refuse: ${cmd}`);
			assert.equal(isMutatingCommand(cmd), true, `[${group}] isMutatingCommand: ${cmd}`);
			assert.ok(verdict.block?.startsWith(READONLY_PREFIX), `[${group}] prefix: ${cmd}`);
			assert.ok(reason.toLowerCase().includes(wantReason.toLowerCase()), `[${group}] reason "${reason}" missing "${wantReason}": ${cmd}`);
			assert.ok(verdict.block!.toLowerCase().includes(wantReason.toLowerCase()), `[${group}] block "${verdict.block}" missing "${wantReason}": ${cmd}`);
		}
		w.hit(group as any);
	}
	w.assertAllHit("scanner groups");

	// Redaction + clipping inside refusal reasons.
	const secretBlock = commandVerdict(`echo hi > ${GH}`, true).block!;
	assert.ok(secretBlock.startsWith(READONLY_PREFIX) && !secretBlock.includes("ghp_") && secretBlock.includes("[REDACTED]"), secretBlock);
	const longBlock = commandVerdict(`echo hi > ${"x".repeat(200)}`, true).block!;
	assert.ok(longBlock.length < READONLY_PREFIX.length + 100, longBlock);

	// Wrapper preservation laws.
	for (const c of ["git merge-base origin/main HEAD", "git diff origin/main..HEAD -- engine/app/reset.odin", "awk 'length > 200' file", 'rg -n "rm -rf" docs', "git stash list", "git tag -l 'v*'", "env FOO=1 git status"]) {
		for (const wrapped of [`cd dir && ${c}`, `${c} | head`, `${c} 2>&1`, `echo $(${c})`, `(${c})`, `while read -r l; do :; done < <(${c})`, `timeout 30 ${c}`]) {
			assert.deepEqual(commandVerdict(wrapped, true), { confirm: [] }, wrapped);
		}
	}
	for (const c of ["rm x", "git commit -m x", "echo x > f", "sed -ni 's/a/b/p' f", "find . -name '*.o' -delete", "sudo ls", "bash -c 'rm x'"]) {
		for (const wrapped of [`cd dir && ${c}`, `${c} | head`, `${c} 2>&1`, `echo $(${c})`]) {
			assert.ok(commandVerdict(wrapped, true).block?.startsWith(READONLY_PREFIX), wrapped);
		}
	}

	// 100 KB linear-time CPU bound + fail-closed limits.
	let nestedTime = "echo";
	for (let k = 0; k < 25; k++) nestedTime = `time X=$(${nestedTime}) echo`;
	const nestedCoproc = `coproc X ${"$(coproc X ".repeat(25)}echo${")".repeat(25)}`;
	const envChain = `${"env ".repeat(25_000)}x`;
	const nohupChain = `${"nohup ".repeat(17_000)}x`;
	const stress = [
		"$(".repeat(50_000), "(".repeat(50_000) + ")".repeat(50_000), `echo "${"'".repeat(100_000)}"`, `echo ${"'a'".repeat(34_000)}`,
		`echo "${'\\"'.repeat(50_000)}"`, "a | ".repeat(25_000) + "b", `echo ${"a".repeat(50_000)}-${"=".repeat(50_000)}`, "a=(".repeat(200_000),
		nestedTime, nestedCoproc, envChain, nohupChain,
	];
	const cpu0 = process.cpuUsage();
	for (const c of stress) commandVerdict(c, true);
	const cpu = process.cpuUsage(cpu0);
	const elapsed = (cpu.user + cpu.system) / 1000;
	assert.ok(elapsed < 500, `100 KB scan took ${elapsed.toFixed(1)}ms CPU`);
	assert.ok(commandVerdict("$(".repeat(50_000), true).block?.startsWith(READONLY_PREFIX));
	assert.ok(commandVerdict("a=(".repeat(200_000), true).block?.startsWith(READONLY_PREFIX));
	assert.ok(commandVerdict(nestedCoproc, true).block?.includes("coproc"));
	assert.ok(commandVerdict(envChain, true).block?.includes("could not parse: too many wrappers"));
	assert.ok(commandVerdict(nohupChain, true).block?.includes("could not parse: too many wrappers"));
	assert.deepEqual(commandVerdict(`echo "${"'".repeat(100_000)}"`, true), { confirm: [] });
	assert.deepEqual(commandVerdict(`echo ${"a".repeat(50_000)}-${"=".repeat(50_000)}`, true), { confirm: [] });
	assert.deepEqual(commandVerdict(nestedTime, true), { confirm: [] });
});

// ---- Read-only scratch folder security boundaries, makeScratch, and session lifecycle ----

test("a test file run on its own reaches nothing of the user's: not their scratch folders, home, desk or git repository", () => {
	withScopeSync((s) => {
		const files = fs.readdirSync(import.meta.dirname).filter((f) => f.endsWith(".test.ts"));
		assert.ok(files.length > 10);
		const first = (f: string) => /^import (?:.* from )?"(.*)";/m.exec(fs.readFileSync(path.join(import.meta.dirname, f), "utf8"))?.[1];
		assert.equal(first("temp-home.ts"), "./subagent-env.ts");
		for (const f of files) assert.match(first(f) ?? "", /^\.\/(?:subagent-env|temp-home)\.ts$/, `${f}: its first import gives it an environment of its own`);

		// As a process a git hook in a desk's tab starts, with macOS's long TMPDIR; and in a session with a scratch folder.
		const real = s.tempDir("u-");
		const outer = { PATH: process.env.PATH, HOME: real, TMPDIR: `/var/folders/${"x".repeat(40)}/T`, GIT_DIR: real, GIT_WORK_TREE: real, GIT_INDEX_FILE: `${real}/index`, DECKHAND_SOCKET: `${real}/sock`, DECKHAND_TOKEN: "t", PI_KIT_NOTES_DIR: real, PI_CODING_AGENT_DIR: real, SSH_AUTH_SOCK: `${real}/agent`, PI_SUBAGENTS_DIR: "/subagents", PI_PACKAGE_DIR: "/pi" };
		const show = `await import(${JSON.stringify(path.join(import.meta.dirname, "subagent-env.ts"))});
			const { makeScratch } = await import(${JSON.stringify(path.join(import.meta.dirname, "../lib/guardrails.ts"))});
			const env = Object.entries(process.env).filter(([k, v]) => /^(?:DECKHAND|PI|GIT)_/.test(k) || v.includes(${JSON.stringify(real)}));
			console.log(JSON.stringify({ tmp: process.env.TMPDIR, made: makeScratch("id"), env: env.map(([k]) => k).sort(), home: process.env.HOME, agent: process.env.PI_CODING_AGENT_DIR }));`;
		const inScratch = path.dirname(path.dirname(real)) !== "/tmp"; // this test itself: perhaps it can't write in /tmp
		for (const DECKHAND_SCRATCH of [s.tempDir("a-session-id-of-the-usual-length-"), ...(inScratch ? [] : [undefined, `${real}/gone`])]) {
			const r = spawnSync(process.execPath, ["--input-type=module", "-e", show], { env: { ...outer, DECKHAND_SCRATCH }, encoding: "utf8" });
			assert.equal(r.status, 0, r.stderr);
			const got = JSON.parse(r.stdout);
			const own = DECKHAND_SCRATCH && fs.existsSync(DECKHAND_SCRATCH) ? DECKHAND_SCRATCH : "/tmp";
			assert.equal(path.dirname(got.tmp), own);
			assert.deepEqual([got.made, got.home, got.agent], [`${got.tmp}/deckhand-scratch/id`, `${got.tmp}/home`, `${got.tmp}/home/.pi/agent`]);
			assert.deepEqual(got.env.filter((k: string) => own === "/tmp" || !["HOME", "TMPDIR"].includes(k)), ["PI_CODING_AGENT_DIR", "PI_PACKAGE_DIR", "PI_SUBAGENTS_DIR", "PI_SUBAGENT_CHILD", "PI_SUBAGENT_RUNNER_PID"]);
			assert.equal(fs.existsSync(got.tmp), false, "removed at exit");
		}
		assert.deepEqual(fs.readdirSync(real), []);
		assert.throws(() => s.env({ TMPDIR: "/tmp" }), /refusing to run/);
	});
});

test("read-only scratch folder: allowed ops, security review round 1+2 bypasses, refusal hint, makeScratch hardening, and session export", async () => {
	// 1. Allowed scratch writes, escapes, round-1 & round-2 bypasses, and refusal hint.
	withScopeSync((s) => {
		const rootTmp = s.tempDir("dh-scr-");
		const scratch = makeScratch("sess/1", rootTmp)!;
		assert.equal(scratch, path.join(rootTmp, "deckhand-scratch", "sess_1"));
		assert.equal(fs.statSync(scratch).mode & 0o777, 0o700);
		assert.equal(fs.statSync(path.dirname(scratch)).mode & 0o777, 0o700);
		const outside = s.tempDir("outside-", rootTmp);
		symlinkSync(outside, path.join(scratch, "out"));

		for (const c of [
			"echo x > $DECKHAND_SCRATCH/a.txt", "echo x >> ${DECKHAND_SCRATCH}/a.txt", 'git diff > "$DECKHAND_SCRATCH/my diff.txt" 2>&1',
			`git log > ${scratch}/log.txt`, "mkdir -p $DECKHAND_SCRATCH/a/b", "rm -rf $DECKHAND_SCRATCH/a", "rm $DECKHAND_SCRATCH/a.txt",
			"cp $DECKHAND_SCRATCH/a.txt $DECKHAND_SCRATCH/b.txt", "cp -fp $DECKHAND_SCRATCH/a.txt $DECKHAND_SCRATCH/b.txt", "touch $DECKHAND_SCRATCH/t",
			"git show HEAD | tee $DECKHAND_SCRATCH/show.txt", "cp $DECKHAND_SCRATCH/a.txt $DECKHAND_SCRATCH",
			"command mkdir -p $DECKHAND_SCRATCH/c && cat > $DECKHAND_SCRATCH/c/x <<'EOF'\nhi\nEOF",
			"(mkdir -p $DECKHAND_SCRATCH/a && git log > $DECKHAND_SCRATCH/a/log)", 'echo "$(git rev-parse HEAD)" > "$DECKHAND_SCRATCH/head"',
			"rg DECKHAND_SCRATCH src",
		]) assert.equal(mutatingReason(c, { scratch }), undefined, c);

		const S = scratch;
		const blocked = [
			"echo x > $DECKHAND_SCRATCH/../x", "rm -rf $DECKHAND_SCRATCH/a/../../x", `mkdir -p ${S}/..`, "echo x > $DECKHAND_SCRATCH/out/../y",
			"echo x > $DECKHAND_SCRATCH/out/x", "mkdir -p $DECKHAND_SCRATCH/out/new/dir", "echo x > /tmp/x", "mkdir -p /tmp/x", "rm -rf /tmp/x",
			"cp $DECKHAND_SCRATCH/a /tmp/x", "mv /etc/hosts $DECKHAND_SCRATCH/h", "echo x > $DECKHAND_SCRATCH_X/a", "echo x > ${DECKHAND_SCRATCH:-/tmp}/a",
			"echo x > $HOME/a", "echo x > $(echo $DECKHAND_SCRATCH)/a", "rm -rf $DECKHAND_SCRATCH/*", "cp -t /tmp $DECKHAND_SCRATCH/a",
			"cp --target-directory=/tmp $DECKHAND_SCRATCH/a", "echo /etc/hosts | xargs rm $DECKHAND_SCRATCH/a", "find /etc -exec rm $DECKHAND_SCRATCH/a {} +",
			"mv $DECKHAND_SCRATCH/a $DECKHAND_SCRATCH/b", "cp -r $DECKHAND_SCRATCH/a $DECKHAND_SCRATCH/b", "cp -R $DECKHAND_SCRATCH/a $DECKHAND_SCRATCH/b",
			"cp -a $DECKHAND_SCRATCH/a $DECKHAND_SCRATCH/b", "cp -fR $DECKHAND_SCRATCH/a $DECKHAND_SCRATCH/b", "cp -P $DECKHAND_SCRATCH/out $DECKHAND_SCRATCH/out2",
			"ln -s /etc $DECKHAND_SCRATCH/l", "chmod 777 $DECKHAND_SCRATCH/a",
			// Security review round 1: env overwrite, nested shells, runtime operands, ANSI-C .., removing root itself.
			"DECKHAND_SCRATCH=/victim; echo pwn > $DECKHAND_SCRATCH/c1", "export DECKHAND_SCRATCH=/victim && touch $DECKHAND_SCRATCH/c2",
			"unset DECKHAND_SCRATCH; mkdir -p $DECKHAND_SCRATCH/tmp/.../c3", "for DECKHAND_SCRATCH in /victim; do echo pwn > $DECKHAND_SCRATCH/c4; done",
			"read DECKHAND_SCRATCH <<< /victim; echo pwn > $DECKHAND_SCRATCH/c5", "declare DECKHAND_SCRATCH=/victim; touch $DECKHAND_SCRATCH/c5b",
			"f() { local DECKHAND_SCRATCH=/victim; touch $DECKHAND_SCRATCH/c5c; }; f", "echo ${DECKHAND_SCRATCH:=/victim} > $DECKHAND_SCRATCH/c5d",
			"IFS=/; rm -rf $DECKHAND_SCRATCH/x", "DECKHAND_SCRATCH=/victim bash -c 'echo pwn > $DECKHAND_SCRATCH/c6'",
			"env DECKHAND_SCRATCH=/victim sh -c 'echo pwn > $DECKHAND_SCRATCH/c7'", "env -u DECKHAND_SCRATCH /bin/sh -c 'echo pwn > $DECKHAND_SCRATCH/tmp/.../c9'",
			"ssh root@host 'rm -rf $DECKHAND_SCRATCH/etc/x'", "ssh root@host 'journalctl -n 50 > $DECKHAND_SCRATCH/log'", `ssh root@host 'journalctl -n 50 > ${S}/log'`,
			"ssh root@host <<'EOF'\necho x > $DECKHAND_SCRATCH/log\nEOF", "bash -c 'echo x > $DECKHAND_SCRATCH/a'", "eval 'echo x > $DECKHAND_SCRATCH/a'",
			"bash <<'EOF'\necho x > $DECKHAND_SCRATCH/a\nEOF", "echo ../../../victim/c13 | xargs -I{} sh -c 'echo pwn > \"$DECKHAND_SCRATCH/{}\"'",
			"find ../../../victim -maxdepth 0 -exec sh -c 'touch \"$DECKHAND_SCRATCH/{}/c14\"' \\;", "parallel 'touch \"$DECKHAND_SCRATCH/{}\"' ::: ../../../victim/c15",
			'echo pwn > "$DECKHAND_SCRATCH/{}"', `echo pwn > $'${S}/\\x2e\\x2e/\\x2e\\x2e/\\x2e\\x2e/victim/c11'`,
			`touch $'${S}/\\056\\056/\\056\\056/\\056\\056/victim/c12'`, `touch "$DECKHAND_SCRATCH"$'/\\x2e\\x2e/c12b'`,
			"rm -rf $DECKHAND_SCRATCH", "rm -rf $DECKHAND_SCRATCH/", 'rm -rf "${DECKHAND_SCRATCH}/."', `rm -r ${S}`,
		];
		for (const c of blocked) {
			assert.ok(mutatingReason(c, { scratch: S }), `scanner allowed: ${c}`);
			assert.match(commandVerdict(c, true, [], S).block ?? "", /^Read-only session/, `verdict allowed: ${c}`);
		}
		assert.ok(mutatingReason("echo x > $DECKHAND_SCRATCH/a.txt"));
		assert.ok(mutatingReason(`mkdir -p ${S}/a`));
		assert.ok(mutatingReason(`mkdir -p ${S}/a`, { scratch: path.join(S, "out") }));
		assert.match(commandVerdict("mkdir -p $DECKHAND_SCRATCH/a", true).block!, /Read-only/);
		assert.deepEqual(commandVerdict("mkdir -p $DECKHAND_SCRATCH/a", true, [], S), { confirm: [] });
		assert.deepEqual(commandVerdict("echo x > /tmp/x", false, [], S), { confirm: [] });
		assert.deepEqual(commandVerdict("rm -rf /tmp/x", false), { confirm: [] });

		// Security review round 2: symlink moved within command + TMPDIR through longer symlink glob.
		const victim = s.tempDir("victim-", rootTmp);
		mkdirSync(path.join(S, "d"));
		symlinkSync(victim, path.join(S, "d", "out"));
		for (const c of [
			"cp -R $DECKHAND_SCRATCH/d $DECKHAND_SCRATCH/e && echo pwn > $DECKHAND_SCRATCH/e/out/x",
			"mv $DECKHAND_SCRATCH/d $DECKHAND_SCRATCH/e; echo pwn | tee $DECKHAND_SCRATCH/e/out/x",
			"mkdir $DECKHAND_SCRATCH/q; mv $DECKHAND_SCRATCH/d $DECKHAND_SCRATCH/q/; rm -rf $DECKHAND_SCRATCH/q/d/out/dir",
		]) assert.ok(mutatingReason(c, { scratch: S }), `round-2 allowed: ${c}`);

		// Through a variable or a cd: the text guard follows neither, so it refuses them all. Confined
		// commands need no such answer (test/confine.test.ts runs them).
		const corpus = JSON.parse(fs.readFileSync(path.join(import.meta.dirname, "fixtures", "scratch-commands.json"), "utf8"));
		for (const c of [...corpus.allowed, ...corpus.refused]) assert.ok(mutatingReason(c.replaceAll("<scratch>", S), { scratch: S }), `allowed: ${c}`);

		const realTmp = s.tempDir("r-", rootTmp);
		const longTmp = path.join(rootTmp, "a-much-longer-name-for-the-same-temporary-folder");
		symlinkSync(realTmp, longTmp);
		const given = makeScratch("g", longTmp)!;
		const real = fs.realpathSync(given);
		assert.ok(real.length < given.length);
		assert.equal(mutatingReason(`echo x > ${real}/a`, { scratch: given }), undefined);
		for (const c of [`echo pwn > ${real}/*`, `echo pwn > ${real}/?nly`, `rm -rf ${real}/[a-z]*`, `echo pwn > ${given}/*`]) {
			assert.ok(mutatingReason(c, { scratch: given }), `glob allowed: ${c}`);
		}

		// Refusal hint on write commands only.
		const hint = 'write scratch files under $DECKHAND_SCRATCH (absolute paths, e.g. > "$DECKHAND_SCRATCH/out.txt")';
		for (const c of ["echo x > /tmp/x", "mkdir -p /tmp/x", "rm -rf /tmp/x", "touch out.txt", "git log | tee /tmp/l", "cp a /tmp/b"]) {
			assert.ok(commandVerdict(c, true, [], S).block!.endsWith(hint), c);
		}
		assert.ok(!commandVerdict("git commit -m x", true, [], S).block!.includes("DECKHAND_SCRATCH"));
		assert.ok(!commandVerdict("echo x > /tmp/x", true).block!.includes("DECKHAND_SCRATCH"));
	});

	// 2. makeScratch hardening: symlinked root/session, foreign uid, chmod 0700, 7-day prune & locked folder survival.
	withScopeSync((s) => {
		const tmp = s.tempDir("dh-mk-");
		const elsewhere = s.tempDir("elsewhere-", tmp);
		symlinkSync(elsewhere, path.join(tmp, "deckhand-scratch"));
		assert.equal(makeScratch("a", tmp), undefined);
		rmSync(path.join(tmp, "deckhand-scratch"));
		mkdirSync(path.join(tmp, "deckhand-scratch"), { mode: 0o700 });
		symlinkSync(elsewhere, path.join(tmp, "deckhand-scratch", "b"));
		assert.equal(makeScratch("b", tmp), undefined);
		assert.equal(makeScratch("c", tmp, process.getuid!() + 1), undefined);
		mkdirSync(path.join(tmp, "deckhand-scratch", "d"));
		fs.chmodSync(path.join(tmp, "deckhand-scratch", "d"), 0o777);
		fs.chmodSync(path.join(tmp, "deckhand-scratch"), 0o755);
		const d = makeScratch("d", tmp)!;
		assert.equal(fs.statSync(d).mode & 0o777, 0o700);
		assert.equal(fs.statSync(path.dirname(d)).mode & 0o777, 0o700);

		const root = path.join(tmp, "deckhand-scratch");
		const old = path.join(root, "old");
		const fresh = path.join(root, "fresh");
		for (const f of [old, fresh]) {
			mkdirSync(path.join(f, "sub"), { recursive: true });
			writeFileSync(path.join(f, "sub", "x"), "x");
		}
		writeFileSync(path.join(elsewhere, "keep"), "k");
		symlinkSync(elsewhere, path.join(old, "link"));
		const longAgo = new Date(Date.now() - 8 * 86400_000);
		fs.utimesSync(old, longAgo, longAgo);
		fs.utimesSync(d, longAgo, longAgo);
		fs.lutimesSync(path.join(root, "b"), longAgo, longAgo);
		makeScratch("d", tmp);
		assert.equal(fs.existsSync(old), false);
		assert.equal(fs.existsSync(fresh), true);
		assert.equal(fs.existsSync(d), true);
		assert.equal(fs.lstatSync(path.join(root, "b")).isSymbolicLink(), true);
		assert.equal(fs.readFileSync(path.join(elsewhere, "keep"), "utf8"), "k");

		const stuck = path.join(root, "a-stuck");
		const later = path.join(root, "z-old");
		mkdirSync(path.join(stuck, "locked"), { recursive: true });
		writeFileSync(path.join(stuck, "locked", "f"), "f");
		mkdirSync(later);
		fs.chmodSync(path.join(stuck, "locked"), 0o000);
		s.defer(() => {
			try {
				fs.chmodSync(path.join(stuck, "locked"), 0o700);
			} catch {}
		});
		for (const f of [stuck, later]) fs.utimesSync(f, longAgo, longAgo);
		assert.ok(makeScratch("d", tmp));
		assert.equal(fs.existsSync(later), false);
	});

	// 3. Session lifecycle: every session, writers too, gets its folder; its bash commands run with it as
	// DECKHAND_SCRATCH and TMPDIR (pi's own environment keeps neither); recreated & mtime refreshed.
	await withScope(async (s) => {
		const tmp = s.tempDir("dh-tmpdir-");
		s.env({ TMPDIR: tmp, DECKHAND_SCRATCH: undefined });
		const start = async (readonly: boolean, id = "abc-123") => {
			const handlers = new Map<string, any[]>();
			const pi = { on: (ev: string, fn: any) => handlers.set(ev, [...(handlers.get(ev) ?? []), fn]), registerCommand() {}, getCommands: () => [], events: { on() {}, emit() {} } };
			guardrails(readonly)(pi as any);
			const ctx = { cwd: tmp, hasUI: false, ui: { notify() {}, confirm: async () => false }, sessionManager: { getSessionId: () => id } };
			for (const fn of handlers.get("session_start") ?? []) await fn({}, ctx);
			const call = async (input: { command: string }) => {
				for (const fn of handlers.get("tool_call") ?? []) {
					const r = await fn({ toolName: "bash", input }, ctx);
					if (r) return r;
				}
			};
			/** What the command prints when it runs as pi would run it. */
			const output = async (command: string) => {
				const input = { command };
				assert.equal(await call(input), undefined);
				return execFileSync("bash", ["-c", input.command], { cwd: tmp, encoding: "utf8" });
			};
			return { bash: (command: string) => call({ command }), output };
		};
		const root = path.join(tmp, "deckhand-scratch");
		const show = 'echo "$DECKHAND_SCRATCH $TMPDIR"; [ -d "$TMPDIR" ] && echo made';
		const writer = await start(false, "writer's");
		const other = await start(false, "other");
		assert.equal(await writer.output(show), `${root}/writer_s ${root}/writer_s\nmade\n`);
		assert.equal(await other.output(show), `${root}/other ${root}/other\nmade\n`, "sessions in one process keep their own");
		assert.equal(await writer.output(show), `${root}/writer_s ${root}/writer_s\nmade\n`);
		assert.equal(process.env.DECKHAND_SCRATCH, undefined);
		assert.equal(process.env.TMPDIR, tmp, "pi-subagents finds its runs through pi's own TMPDIR");

		const { bash, output } = await start(true);
		const dir = path.join(root, "abc-123");
		assert.equal(await output(show), `${dir} ${dir}\nmade\n`);
		assert.equal(await output('mkdir -p "$DECKHAND_SCRATCH/v"; echo hi > "$DECKHAND_SCRATCH/v/f"; cat "$DECKHAND_SCRATCH/v/f"'), "hi\n");
		assert.equal(fs.statSync(dir).mode & 0o777, 0o700);
		assert.equal(await bash("mkdir -p $DECKHAND_SCRATCH/x && echo hi > $DECKHAND_SCRATCH/x/y"), undefined);
		assert.equal((await bash("echo hi > /tmp/x"))?.block, true);

		// A long $TMPDIR (macOS's own) leaves no room for a socket's path under a session's folder: /tmp then.
		// (Only the choice: making one there would prune the user's real sessions' folders.)
		assert.equal(scratchTmp(`/var/folders/${"x".repeat(40)}/T`, SCRATCH_TMP_MAX), "/tmp");
		assert.equal(scratchTmp("/tmp/short", SCRATCH_TMP_MAX), "/tmp/short");
		assert.deepEqual([scratchRoot("/tmp", 501), scratchRoot("/tmp/short", 501)], ["/tmp/deckhand-scratch-501", "/tmp/short/deckhand-scratch"]);
		rmSync(dir, { recursive: true, force: true });
		assert.equal(await bash("echo hi > $DECKHAND_SCRATCH/y"), undefined);
		assert.equal(fs.statSync(dir).mode & 0o777, 0o700);
		const longAgo = new Date(Date.now() - 8 * 86400_000);
		fs.utimesSync(dir, longAgo, longAgo);
		await bash("git status");
		assert.ok(Date.now() - fs.statSync(dir).mtimeMs < 86400_000);
	});
});
