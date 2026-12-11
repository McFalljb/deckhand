// pi-kit's tests of the code the optional guardrails and shell extensions bundle (lib/guardrails.ts,
// lib/shell.ts), ported from pi-kit's test/unit.test.ts at 6af842f with the imports pointed here.
// node --test test/kit.test.ts (Node 22.18+ strips the types; never runs pi).
import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import fs from "node:fs";
import { checkCommand, commandVerdict, configPaths, describeRules, guardrails, isMutatingCommand, isShellLog, loadRules, makeScratch, mergeLayers, mutatingReason, parseConfig, PRESETS, redact, warnOnce } from "../lib/guardrails.ts";
import { checkinText, clip, collapseNotice, combineNotices, compilePattern, evictable, footerText, groupAlive, groupGone, groupSize, KEY_REDACTED, keyFilter, lastLines, lineMatcher, MATCH_CAP, MAX_COMBINED_CHARS, MAX_FULL_NOTICES, MAX_LINE, noticeSummary, panelRows, short, splitLines } from "../lib/shell.ts";

// every temp folder this file makes goes in one of its own, removed when its tests end (they were
// left in $TMPDIR)
const TMP_ROOT = mkdtempSync(path.join(os.tmpdir(), "deckhand-test-"));
process.on("exit", () => rmSync(TMP_ROOT, { recursive: true, force: true }));

test("splitLines carries the unterminated tail", () => {
	assert.deepEqual(splitLines("", "a\nb\r\nc"), { lines: ["a", "b"], rest: "c" });
	assert.deepEqual(splitLines("c", "d\n"), { lines: ["cd"], rest: "" });
	assert.deepEqual(splitLines("", ""), { lines: [], rest: "" });
});

test("clip strips escapes and redraws and caps length", () => {
	assert.equal(clip("\x1b[31mred\x1b[0m"), "red");
	assert.equal(clip("10%\r50%\r100%"), "100%");
	const long = clip("x".repeat(MAX_LINE + 5));
	assert.ok(long.startsWith("x".repeat(MAX_LINE)) && long.endsWith("[5 more chars]"));
});

test("lastLines skips blank lines", () => {
	assert.deepEqual(lastLines("a\n\nb\nc\n\n", 2), ["b", "c"]);
});

test("compilePattern", () => {
	assert.equal(compilePattern(undefined), undefined);
	assert.equal(compilePattern(""), undefined);
	assert.ok(compilePattern("^ERR")!.test("ERR x"));
	assert.throws(() => compilePattern("("), /Invalid pattern/);
});

test("guardrails are opt-in: with no config, no command asks or is blocked", () => {
	for (const c of ["git worktree remove --force ../wt", "kubectl delete pod x", "rm -rf build", "gh pr merge 5", "git push --force origin x", "helm upgrade r c", "terraform apply", "systemctl restart nginx", "docker rm x", "git stash drop"]) {
		assert.deepEqual(commandVerdict(c, false), { confirm: [] }, c);
	}
});

/** Active rules from config texts, in merge order (global, then project files, which are tighten-only). */
const rulesOf = (...texts: string[]) => mergeLayers(texts.map((t, i) => ({ ...parseConfig(t, `f${i}`).layer!, tightenOnly: i > 0 })));

test("commandVerdict: presets ask once enabled, read-only blocks mutation", () => {
	const git = rulesOf('{"enable": {"git-destructive": "ask"}}');
	assert.deepEqual(commandVerdict("git stash drop", false, git).confirm, ["drops or pops a stash"]);
	assert.deepEqual(commandVerdict("git worktree remove --force ../wt", false, git).confirm, ["force-removes a worktree"]);
	assert.deepEqual(commandVerdict("kubectl delete pod x", false, git), { confirm: [] }, "only the enabled preset applies");
	assert.deepEqual(commandVerdict("npm run dev", false, git), { confirm: [] });
	assert.match(commandVerdict("touch x", true).block!, /Read-only/);
	assert.equal(commandVerdict("touch x", false).block, undefined);
	const all = rulesOf('{"enable": {"all": "ask"}}');
	for (const c of ["ssh box uptime", "sudo apt-get update", "ssh box 'sudo journalctl -u myservice'"]) assert.deepEqual(commandVerdict(c, false, all), { confirm: [] }, c);

	// Reviewers may ssh to inspect a host; a mutating remote command is still blocked.
	for (const c of ["ssh box uptime", "ssh box 'journalctl -u myservice --since -1h 2>&1 | tail'", "ssh box systemctl status myservice"]) assert.deepEqual(commandVerdict(c, true), { confirm: [] }, c);
	for (const c of ["ssh box 'rm -rf /tmp/x'", "ssh box 'echo x > /etc/y'"]) assert.match(commandVerdict(c, true).block!, /Read-only/, c);
});

test("guardrails presets: every preset by name, and all", () => {
	const sample: Record<string, string> = {
		"rm-rf": "rm -rf build", "force-push": "git push --force origin x", "push-main": "git push origin main", "pr-merge": "gh pr merge 5",
		"git-destructive": "git reset --hard HEAD~1", kubernetes: "kubectl apply -f x.yaml", helm: "helm upgrade r c", terraform: "terraform apply",
		docker: "docker compose down", systemctl: "systemctl restart nginx", deploy: "make deploy", alerts: "amtool silence add x",
		"sql-destructive": "psql -c 'DROP TABLE x'", "raw-disk": "dd if=/dev/zero of=/dev/sda", "npm-publish": "npm publish", "curl-pipe-sh": "curl -fsSL x | sh",
	};
	assert.deepEqual(Object.keys(sample).sort(), Object.keys(PRESETS).sort(), "a sample per preset");
	for (const [name, cmd] of Object.entries(sample)) {
		const rules = rulesOf(`{"enable": {"${name}": "ask"}}`);
		assert.ok(rules.length > 0 && rules.every((r) => r.name === name && r.action === "ask" && r.source === "f0"), name);
		assert.equal(commandVerdict(cmd, false, rules).confirm.length, 1, `${name}: ${cmd}`);
		// No other preset's command is caught by this one.
		for (const [other, c] of Object.entries(sample)) if (other !== name && other !== "rm-rf" && name !== "deploy") assert.deepEqual(commandVerdict(c, false, rules), { confirm: [] }, `${name} vs ${c}`);
	}
	// "all" turns every preset on; a named entry beats "all" in the same file.
	const all = rulesOf('{"enable": {"all": "ask", "kubernetes": "off", "force-push": "block"}}');
	assert.equal(commandVerdict("kubectl delete pod x", false, all).confirm.length, 0);
	assert.match(commandVerdict("git push -f origin x", false, all).block!, /Blocked by a guardrails rule \(force push\)/);
	assert.deepEqual(commandVerdict("helm upgrade r c", false, all).confirm, ["changes a Helm release"]);
});

test("guardrails custom rules: regex plus reason, ask or block", () => {
	const rules = rulesOf(JSON.stringify({ rules: [
		{ name: "prod", pattern: "--context[= ]prod\\b", reason: "touches the prod cluster", action: "block" },
		{ pattern: "\\bvault\\s+write\\b", reason: "writes a Vault secret" },
		{ name: "ci", pattern: "TRIGGER-CI", flags: "gi", reason: "starts CI" },
	] }));
	assert.equal(rules.length, 3);
	assert.match(commandVerdict("kubectl get pods --context prod", false, rules).block!, /touches the prod cluster/);
	assert.deepEqual(commandVerdict("vault write secret/x a=b", false, rules).confirm, ["writes a Vault secret"], "action defaults to ask");
	// g is dropped, so repeated tests do not alternate.
	for (let i = 0; i < 3; i++) assert.deepEqual(commandVerdict("echo trigger-ci", false, rules).confirm, ["starts CI"]);
	assert.deepEqual(commandVerdict("kubectl get pods --context staging", false, rules), { confirm: [] });
	// Block wins over ask when both match.
	const both = rulesOf('{"enable": {"kubernetes": "ask"}, "rules": [{"pattern": "--context prod", "reason": "prod", "action": "block"}]}');
	assert.match(commandVerdict("kubectl delete pod x --context prod", false, both).block!, /\(prod\)/);
	assert.match(describeRules(["g", "p"], rules, [], false), /- block prod: touches the prod cluster \[f0\]/);
	assert.match(describeRules(["g", "p"], [], [], false), /No command rules are on/);
});

test("guardrails project file is tighten-only: adds rules and raises ask to block", () => {
	const global = JSON.stringify({ enable: { "force-push": "ask", kubernetes: "ask", helm: "ask" }, rules: [{ name: "prod", pattern: "prod", reason: "global prod", action: "ask" }] });
	const project = JSON.stringify({ enable: { kubernetes: "block", terraform: "ask" }, rules: [{ name: "prod", pattern: "prod", reason: "project prod", action: "block" }, { name: "extra", pattern: "extra-danger", reason: "extra" }] });
	const warnings: string[] = [];
	const rules = mergeLayers([{ ...parseConfig(global, "g").layer!, tightenOnly: false }, { ...parseConfig(project, "p").layer!, tightenOnly: true }], warnings);
	const by = (n: string) => rules.filter((r) => r.name === n).map((r) => `${r.action}@${r.source}`);
	assert.deepEqual(by("force-push"), ["ask@g"], "global rule kept");
	assert.deepEqual(by("kubernetes"), ["block@p"], "raised to block");
	assert.deepEqual(by("terraform"), ["ask@p"], "project adds a preset");
	assert.deepEqual(by("prod"), ["block@p"], "same pattern, raised to block");
	assert.deepEqual(by("extra"), ["ask@p"], "project adds a rule");
	assert.deepEqual(warnings, []);
});

test("guardrails project file cannot turn off or weaken the global config (one warning naming the file)", () => {
	const global = JSON.stringify({ enable: { "force-push": "block", kubernetes: "ask", helm: "block" }, rules: [{ name: "prod", pattern: "prod", reason: "global prod", action: "block" }, { name: "vault", pattern: "vault write", reason: "vault" }, { name: "ci", pattern: "ci-run", reason: "ci" }] });
	const project = JSON.stringify({
		enable: { "force-push": "off", kubernetes: "off", helm: "ask", terraform: "ask" },
		rules: [{ name: "prod", pattern: "prod", reason: "weaker", action: "ask" }, { name: "vault", pattern: "x", action: "off" }, { name: "ci", pattern: "never-matches", reason: "swapped pattern", action: "block" }],
	});
	const warnings: string[] = [];
	const rules = mergeLayers([{ ...parseConfig(global, "g").layer!, tightenOnly: false }, { ...parseConfig(project, "/repo/.pi/guardrails.json").layer!, tightenOnly: true }], warnings);
	const by = (n: string) => rules.filter((r) => r.name === n).map((r) => `${r.action}@${r.source}:${r.pattern.source}`);
	assert.deepEqual(by("force-push").map((x) => x.split(":")[0]), ["block@g"]);
	assert.deepEqual(by("kubernetes").map((x) => x.split(":")[0]), ["ask@g"]);
	assert.deepEqual(by("helm").map((x) => x.split(":")[0]), ["block@g"], "block is not lowered to ask");
	assert.deepEqual(by("terraform").map((x) => x.split(":")[0]), ["ask@/repo/.pi/guardrails.json"], "the valid entries still apply");
	assert.deepEqual(by("prod"), ["block@g:prod"]);
	assert.deepEqual(by("vault"), ["ask@g:vault write"]);
	assert.deepEqual(by("ci"), ["ask@g:ci-run"], "a different pattern cannot replace a global rule");
	assert.equal(warnings.length, 1, "one warning for the file");
	assert.match(warnings[0], /^\/repo\/\.pi\/guardrails\.json: ignored /);
	for (const w of ['"force-push": "off"', '"kubernetes": "off"', '"helm": "ask"', 'rule "prod"', 'rule "vault"', 'rule "ci"']) assert.ok(warnings[0].includes(w), w);

	// "all": "off" in a project file is ignored for everything the global file enabled.
	const w2: string[] = [];
	const r2 = mergeLayers([{ ...parseConfig(global, "g").layer!, tightenOnly: false }, { ...parseConfig('{"enable": {"all": "off"}}', "p").layer!, tightenOnly: true }], w2);
	assert.deepEqual(r2.filter((r) => PRESETS[r.name]).map((r) => r.name), ["force-push", "kubernetes", "helm"]);
	assert.equal(w2.length, 1);
	// A project "all": "ask" turns the rest on and leaves "block" presets at block, without a warning.
	const w3: string[] = [];
	const r3 = mergeLayers([{ ...parseConfig(global, "g").layer!, tightenOnly: false }, { ...parseConfig('{"enable": {"all": "ask"}}', "p").layer!, tightenOnly: true }], w3);
	assert.equal(r3.find((r) => r.name === "helm")!.action, "block");
	assert.equal(r3.find((r) => r.name === "terraform")!.action, "ask");
	assert.deepEqual(w3, []);
	// Without a global file the project file is still tighten-only against nothing: it just adds.
	assert.deepEqual(mergeLayers([{ ...parseConfig('{"enable": {"helm": "ask"}}', "p").layer!, tightenOnly: true }]).map((r) => r.name), ["helm"]);
});

test("guardrails bad config warns and keeps the valid rules", () => {
	const { layer, warnings } = parseConfig(JSON.stringify({
		enable: { "force-push": "ask", "no-such": "ask", helm: "maybe" },
		rules: [{ name: "bad", pattern: "(", reason: "x" }, { name: "good", pattern: "ok-danger", reason: "good" }, "nope", { pattern: "" }, { pattern: "x", action: "deny" }],
		enabled: {},
	}), "cfg");
	const rules = mergeLayers([layer!]);
	assert.deepEqual(rules.map((r) => r.name), ["force-push", "good"]);
	for (const w of [/unknown preset "no-such"/, /preset "helm": action/, /rule "bad": bad regex/, /rule 3: must be an object/, /rule 4: "pattern"/, /rule 5: action/, /unknown key "enabled"/]) {
		assert.ok(warnings.some((x) => w.test(x) && x.startsWith("cfg: ")), String(w));
	}
	// Invalid JSON: no layer from that file, a warning, and the other file's rules still apply.
	const broken = parseConfig("{ enable: ", "p");
	assert.equal(broken.layer, undefined);
	assert.match(broken.error!, /^invalid JSON/);
	assert.match(parseConfig("[]", "p").error!, /expected a JSON object/);
	// Only own preset names count: "toString" is not a preset.
	assert.match(parseConfig('{"enable": {"toString": "ask"}}', "p").warnings[0], /unknown preset "toString"/);

	const dir = mkdtempSync(path.join(TMP_ROOT, "deckhand-guard-"));
	const g = path.join(dir, "global.json"), p = path.join(dir, "project.json");
	writeFileSync(g, '{"enable": {"kubernetes": "ask"}}');
	writeFileSync(p, "{ not json");
	const loaded = loadRules([g, p, path.join(dir, "missing.json")]);
	assert.deepEqual(loaded.rules.map((r) => r.name), ["kubernetes"]);
	assert.equal(loaded.warnings.length, 1, "a missing file is not a warning");
	assert.match(loaded.warnings[0], /project\.json: invalid JSON .*none of its rules apply until it is fixed/);
	// An edit applies to the next load.
	writeFileSync(p, '{"enable": {"helm": "block"}}');
	assert.deepEqual(loadRules([g, p]).rules.map((r) => r.name), ["kubernetes", "helm"]);
	assert.deepEqual(loadRules([g, p]).warnings, []);
	// A directory where the file should be is a warning, not a crash.
	assert.match(loadRules([dir]).warnings[0], /not a regular file/);

	// Each warning is shown once while it persists: a UI notice, or stderr without a UI.
	const notes: string[] = [];
	const ui = { notify: (m: string) => notes.push(m) } as never;
	warnOnce(["w-unique-1", "w-unique-1"], { hasUI: true, ui });
	warnOnce(["w-unique-1"], { hasUI: true, ui });
	assert.deepEqual(notes, ["Deckhand guardrails: w-unique-1"]);
	// Fixed, then broken again: warned again.
	warnOnce([], { hasUI: true, ui });
	warnOnce(["w-unique-1"], { hasUI: true, ui });
	assert.deepEqual(notes, ["Deckhand guardrails: w-unique-1", "Deckhand guardrails: w-unique-1"]);
});

test("guardrails config: a half-written file keeps that path's last good rules", () => {
	const dir = mkdtempSync(path.join(TMP_ROOT, "deckhand-guard-"));
	const f = path.join(dir, "config.json");
	writeFileSync(f, '{"enable": {"force-push": "block"}}');
	assert.deepEqual(loadRules([f]).rules.map((r) => r.name), ["force-push"]);
	writeFileSync(f, '{"enable": {"force-push": "blo');
	const half = loadRules([f]);
	assert.deepEqual(half.rules.map((r) => `${r.name}:${r.action}`), ["force-push:block"]);
	assert.match(half.warnings[0], /invalid JSON .*keeping its last good rules until it is fixed/);
	writeFileSync(f, '{"enable": {"helm": "ask"}}');
	assert.deepEqual(loadRules([f]), { rules: loadRules([f]).rules, warnings: [] });
	assert.deepEqual(loadRules([f]).rules.map((r) => r.name), ["helm"]);
	// Deleting the file is a deliberate change: its rules go.
	rmSync(f);
	assert.deepEqual(loadRules([f]), { rules: [], warnings: [] });
});

test("guardrails config: only regular files up to 64 KB are read", () => {
	const dir = mkdtempSync(path.join(TMP_ROOT, "deckhand-guard-"));
	const big = path.join(dir, "big.json");
	writeFileSync(big, `{"enable": {"helm": "ask"}}${" ".repeat(70 * 1024)}`);
	const r = loadRules([big]);
	assert.deepEqual(r.rules, []);
	assert.match(r.warnings[0], /larger than 64 KB/);
	// A symlink to a device is not a regular file.
	const dev = path.join(dir, "dev.json");
	symlinkSync("/dev/zero", dev);
	assert.match(loadRules([dev]).warnings[0], /not a regular file/);
});

test("guardrails config: a FIFO is skipped, not read (it would hang pi)", () => {
	const dir = mkdtempSync(path.join(TMP_ROOT, "deckhand-guard-"));
	const fifo = path.join(dir, "guardrails.json");
	execFileSync("mkfifo", [fifo]);
	const core = new URL("../lib/guardrails.ts", import.meta.url).href;
	const r = spawnSync(process.execPath, ["--input-type=module", "-e", `import { loadRules } from ${JSON.stringify(core)}; console.log(JSON.stringify(loadRules([${JSON.stringify(fifo)}])))`], { timeout: 10_000, encoding: "utf8" });
	assert.equal(r.signal, null, "loadRules hung on a FIFO");
	assert.match(JSON.parse(r.stdout).warnings[0], /not a regular file/);
});

test("guardrails custom rules see at most the first 64 KB of a command; presets see all of it", () => {
	const rules = rulesOf('{"enable": {"rm-rf": "ask"}, "rules": [{"name": "tail", "pattern": "tail-marker", "reason": "tail"}]}');
	const pad = "a".repeat(70 * 1024);
	assert.deepEqual(commandVerdict(`echo ${pad} tail-marker`, false, rules), { confirm: [] });
	assert.deepEqual(commandVerdict(`echo tail-marker ${pad}`, false, rules).confirm, ["tail"]);
	assert.deepEqual(commandVerdict(`echo ${pad}; rm -rf build`, false, rules).confirm, ["recursive force delete"]);
	// A custom rule named like a preset is still a custom rule.
	const named = rulesOf('{"rules": [{"name": "kubernetes", "pattern": "tail-marker", "reason": "tail"}]}');
	assert.deepEqual(commandVerdict(`echo ${pad} tail-marker`, false, named), { confirm: [] });
});

test("checkCommand: config files, ask vs block, with a UI and headless", async () => {
	const dir = mkdtempSync(path.join(TMP_ROOT, "deckhand-guard-"));
	const agent = path.join(dir, "agent"), cwd = path.join(dir, "repo");
	const saved = process.env.PI_CODING_AGENT_DIR;
	process.env.PI_CODING_AGENT_DIR = agent;
	try {
		assert.deepEqual(configPaths(cwd), [path.join(agent, "extensions/guardrails/config.json"), path.join(cwd, ".pi/guardrails.json")]);
		const asked: string[] = [];
		const ctx = (hasUI: boolean, answer = false) => ({ cwd, hasUI, ui: { confirm: async (_t: string, m: string) => (asked.push(m), answer), notify: () => {} } as never });
		// No config: everything runs, with or without a UI, and nothing is asked.
		for (const c of ["git worktree remove --force ../wt", "kubectl delete pod x", "gh pr merge 5"]) {
			assert.equal(await checkCommand(c, false, ctx(true)), undefined, c);
			assert.equal(await checkCommand(c, false, ctx(false)), undefined, c);
		}
		assert.deepEqual(asked, []);

		mkdirSync(path.join(agent, "extensions/guardrails"), { recursive: true });
		mkdirSync(path.join(cwd, ".pi"), { recursive: true });
		writeFileSync(path.join(agent, "extensions/guardrails/config.json"), '{"enable": {"pr-merge": "ask", "kubernetes": "ask"}}');
		writeFileSync(path.join(cwd, ".pi/guardrails.json"), '{"enable": {"kubernetes": "block", "pr-merge": "off"}, "rules": [{"pattern": "drop-prod-db", "reason": "drops the prod db", "action": "ask"}]}');
		const loaded = loadRules(configPaths(cwd));
		assert.equal(loaded.warnings.length, 1);
		assert.match(loaded.warnings[0], /\.pi\/guardrails\.json: ignored "pr-merge": "off"/);

		// ask: the UI decides; headless blocks with the report-it message.
		assert.equal(await checkCommand("gh pr merge 5", false, ctx(true, true)), undefined);
		assert.equal(await checkCommand("gh pr merge 5", false, ctx(true, false)), "User declined: merge a pull request (may deploy)");
		assert.equal(await checkCommand("gh pr merge 5", false, ctx(false)), "Needs user approval (merge a pull request (may deploy)), and no UI is available. Report it to the orchestrator instead.");
		assert.match((await checkCommand("echo drop-prod-db", false, ctx(false)))!, /Needs user approval \(drops the prod db\)/);
		// block: blocked with or without a UI, never asked.
		const n = asked.length;
		for (const ui of [true, false]) assert.match((await checkCommand("kubectl delete pod x", false, ctx(ui, true)))!, /^Blocked by a guardrails rule \(changes a cluster\)/);
		assert.equal(asked.length, n);
		// Everything else runs.
		assert.equal(await checkCommand("git worktree remove --force ../wt", false, ctx(false)), undefined);
		// Read-only still blocks mutation, whatever the config says.
		assert.match((await checkCommand("rm -f x", true, ctx(true, true)))!, /Read-only/);
	} finally {
		if (saved === undefined) delete process.env.PI_CODING_AGENT_DIR;
		else process.env.PI_CODING_AGENT_DIR = saved;
	}
});

test("read-only blocks mutation with no config at all", () => {
	for (const c of ["git commit -m x", "rm x", "echo x > f", "sed -i s/a/b/ f", "git worktree remove ../wt"]) assert.match(commandVerdict(c, true).block!, /Read-only/, c);
});

const READONLY_PREFIX = "Read-only session: mutating commands are not allowed.";

interface ScannerCase {
	group: string;
	cmd: string;
	expect: "allow" | "refuse";
	/** Substring expected in mutatingReason(cmd) and in commandVerdict(cmd, true).block when refused. */
	reason?: string;
}

const SCANNER_CASES: ScannerCase[] = [
	// ---- git: allowed ----
	{ group: "git", cmd: "git merge-base origin/main HEAD", expect: "allow" },
	{ group: "git", cmd: "git diff origin/main..HEAD -- engine/app/reset.odin", expect: "allow" },
	{ group: "git", cmd: "git diff origin/main..HEAD -- src/checkout.odin src/stash.odin src/tag.odin src/apply.odin src/am.odin src/switch.odin src/revert.odin", expect: "allow" },
	{ group: "git", cmd: 'git log --grep="mv "', expect: "allow" },
	{ group: "git", cmd: "git stash list", expect: "allow" },
	{ group: "git", cmd: "git stash show -p", expect: "allow" },
	{ group: "git", cmd: "git tag -l", expect: "allow" },
	{ group: "git", cmd: "git tag", expect: "allow" },
	{ group: "git", cmd: "git tag -l 'v*'", expect: "allow" },
	{ group: "git", cmd: "git tag -n 5", expect: "allow" },
	{ group: "git", cmd: "git tag --sort=-v:refname --format='%(refname:short)'", expect: "allow" },
	{ group: "git", cmd: "git tag -v v1.0", expect: "allow" },
	{ group: "git", cmd: "git tag --color=never", expect: "allow" },
	{ group: "git", cmd: "git worktree list", expect: "allow" },
	{ group: "git", cmd: "git apply --check x.patch", expect: "allow" },
	{ group: "git", cmd: "git apply --stat p.patch", expect: "allow" },
	{ group: "git", cmd: "git apply --numstat p.patch", expect: "allow" },
	{ group: "git", cmd: "git apply --summary p.patch", expect: "allow" },
	{ group: "git", cmd: "git -C ../x merge-base a b", expect: "allow" },
	{ group: "git", cmd: "git --no-pager log --grep=reset", expect: "allow" },
	{ group: "git", cmd: "git diff -- 'src/checkout.ts'", expect: "allow" },
	{ group: "git", cmd: "git show HEAD:path/with/stash/in/it", expect: "allow" },
	{ group: "git", cmd: "git log --oneline | head -5", expect: "allow" },
	{ group: "git", cmd: "git branch", expect: "allow" },
	{ group: "git", cmd: "git branch -a --contains HEAD", expect: "allow" },
	{ group: "git", cmd: "git branch --show-current", expect: "allow" },
	{ group: "git", cmd: "git branch -vv", expect: "allow" },
	{ group: "git", cmd: "git branch -v", expect: "allow" },
	{ group: "git", cmd: "git branch --no-color", expect: "allow" },
	{ group: "git", cmd: "git branch --abbrev=10", expect: "allow" },
	{ group: "git", cmd: "git config --get user.name", expect: "allow" },
	{ group: "git", cmd: "git config --list", expect: "allow" },
	{ group: "git", cmd: "git config -l", expect: "allow" },
	{ group: "git", cmd: "git config user.name", expect: "allow" },
	{ group: "git", cmd: "git config remote.origin.url", expect: "allow" },
	{ group: "git", cmd: "git config --bool core.bare", expect: "allow" },
	{ group: "git", cmd: "git config get user.name", expect: "allow" },
	{ group: "git", cmd: "git config list", expect: "allow" },
	{ group: "git", cmd: "git fetch origin", expect: "allow" },
	{ group: "git", cmd: "git fetch origin main", expect: "allow" },
	{ group: "git", cmd: "git fetch git@github.com:org/repo.git main", expect: "allow" },
	{ group: "git", cmd: "git remote -v", expect: "allow" },
	{ group: "git", cmd: "git remote show origin", expect: "allow" },
	{ group: "git", cmd: "git reflog", expect: "allow" },
	{ group: "git", cmd: "git submodule", expect: "allow" },
	{ group: "git", cmd: "git submodule status", expect: "allow" },
	{ group: "git", cmd: "git submodule summary", expect: "allow" },
	{ group: "git", cmd: "git bisect log", expect: "allow" },
	{ group: "git", cmd: "git bisect view", expect: "allow" },
	{ group: "git", cmd: "git bisect visualize", expect: "allow" },
	{ group: "git", cmd: "git notes", expect: "allow" },
	{ group: "git", cmd: "git notes list", expect: "allow" },
	{ group: "git", cmd: "git notes show HEAD", expect: "allow" },
	{ group: "git", cmd: "git notes get-ref", expect: "allow" },
	{ group: "git", cmd: "git clean -nd", expect: "allow" },
	{ group: "git", cmd: "git clean --dry-run -d", expect: "allow" },
	{ group: "git", cmd: "git replace", expect: "allow" },
	{ group: "git", cmd: "git replace -l", expect: "allow" },
	{ group: "git", cmd: "git commit --help", expect: "allow" },
	{ group: "git", cmd: "git branch --help", expect: "allow" },
	{ group: "git", cmd: "git rm -h", expect: "allow" },
	{ group: "git", cmd: "git merge-file -p a b c", expect: "allow" },
	{ group: "git", cmd: "git sparse-checkout list", expect: "allow" },
	{ group: "git", cmd: "git symbolic-ref HEAD", expect: "allow" },
	{ group: "git", cmd: "git hash-object README.md", expect: "allow" },
	{ group: "git", cmd: "git rerere status", expect: "allow" },
	{ group: "git", cmd: "git rerere diff", expect: "allow" },
	{ group: "git", cmd: "git lfs ls-files", expect: "allow" },
	{ group: "git", cmd: "git lfs status", expect: "allow" },
	{ group: "git", cmd: "git lfs env", expect: "allow" },
	{ group: "git", cmd: "git format-patch --stdout -1", expect: "allow" },
	{ group: "git", cmd: "git archive HEAD", expect: "allow" },
	{ group: "git", cmd: "git bundle verify x.bundle", expect: "allow" },
	{ group: "git", cmd: "git -c color.ui=never diff", expect: "allow" },
	{ group: "git", cmd: "git -c core.pager=cat log -5", expect: "allow" },
	{ group: "git", cmd: "git -c core.pager= log", expect: "allow" },
	{ group: "git", cmd: "git fetch origin '+refs/pull/*/head:refs/remotes/origin/pr/*'", expect: "allow" },
	{ group: "git", cmd: "git branch --color --list 'feat*'", expect: "allow" },
	{ group: "git", cmd: "git merge-tree --write-tree a b", expect: "allow" },

	// ---- git: refused ----
	{ group: "git", cmd: "git commit -m x", expect: "refuse", reason: "git commit" },
	{ group: "git", cmd: "git commit -m -h", expect: "refuse", reason: "git commit" },
	{ group: "git", cmd: 'git commit -m"chore: tidy"', expect: "refuse", reason: "git commit" },
	{ group: "git", cmd: 'git commit -am"wip: hotfix"', expect: "refuse", reason: "git commit" },
	{ group: "git", cmd: "git -C ../x push", expect: "refuse", reason: "git push" },
	{ group: "git", cmd: "git -c a=b checkout main", expect: "refuse", reason: "git checkout" },
	{ group: "git", cmd: "git checkout -bhotfix", expect: "refuse", reason: "git checkout" },
	{ group: "git", cmd: "git rebase -Xtheirs main", expect: "refuse", reason: "git rebase" },
	{ group: "git", cmd: "git stash", expect: "refuse", reason: "git stash (push)" },
	{ group: "git", cmd: "git stash -- list", expect: "refuse", reason: "git stash (push)" },
	{ group: "git", cmd: "git stash -q -- src/file.ts", expect: "refuse", reason: "git stash (push)" },
	{ group: "git", cmd: "git stash pop", expect: "refuse", reason: "git stash" },
	{ group: "git", cmd: 'git stash push -m"wip on the thing"', expect: "refuse", reason: "git stash" },
	{ group: "git", cmd: "git tag v1", expect: "refuse", reason: "git tag" },
	{ group: "git", cmd: 'git tag -a v1 -m"ship it"', expect: "refuse", reason: "git tag" },
	{ group: "git", cmd: "git tag -d v1", expect: "refuse", reason: "git tag" },
	{ group: "git", cmd: "git tag -l -d v1", expect: "refuse", reason: "git tag" },
	{ group: "git", cmd: "git tag --sort=x newtag", expect: "refuse", reason: "git tag" },
	{ group: "git", cmd: "git tag --format=x newtag", expect: "refuse", reason: "git tag" },
	{ group: "git", cmd: "git branch -D x", expect: "refuse", reason: "git branch" },
	{ group: "git", cmd: "git branch new-branch", expect: "refuse", reason: "git branch" },
	{ group: "git", cmd: "git branch --color newname", expect: "refuse", reason: "git branch" },
	{ group: "git", cmd: "git branch -v newname", expect: "refuse", reason: "git branch" },
	{ group: "git", cmd: "git branch --verbose newname", expect: "refuse", reason: "git branch" },
	{ group: "git", cmd: "git branch -a -D x", expect: "refuse", reason: "git branch" },
	{ group: "git", cmd: "git branch --sort=x newbranch", expect: "refuse", reason: "git branch" },
	{ group: "git", cmd: "git branch --format=x newbranch", expect: "refuse", reason: "git branch" },
	{ group: "git", cmd: "git worktree add ../y", expect: "refuse", reason: "git worktree" },
	{ group: "git", cmd: "git apply p.patch", expect: "refuse", reason: "git apply" },
	{ group: "git", cmd: "git apply -- --check", expect: "refuse", reason: "git apply" },
	{ group: "git", cmd: "git pull", expect: "refuse", reason: "git pull" },
	{ group: "git", cmd: "git add -A", expect: "refuse", reason: "git add" },
	{ group: "git", cmd: "git clean -fd", expect: "refuse", reason: "git clean" },
	{ group: "git", cmd: 'git clean -fdx -e"node_modules"', expect: "refuse", reason: "git clean" },
	{ group: "git", cmd: "git restore file", expect: "refuse", reason: "git restore" },
	{ group: "git", cmd: "git gc", expect: "refuse", reason: "git gc" },
	{ group: "git", cmd: "git prune", expect: "refuse", reason: "git prune" },
	{ group: "git", cmd: "git init", expect: "refuse", reason: "git init" },
	{ group: "git", cmd: "git clone https://example.com/repo.git", expect: "refuse", reason: "git clone" },
	{ group: "git", cmd: "git submodule update", expect: "refuse", reason: "git submodule" },
	{ group: "git", cmd: "git submodule foreach 'git status'", expect: "refuse", reason: "git submodule" },
	{ group: "git", cmd: "git bisect start", expect: "refuse", reason: "git bisect" },
	{ group: "git", cmd: "git reflog expire --all", expect: "refuse", reason: "git reflog" },
	{ group: "git", cmd: "git reflog delete HEAD@{0}", expect: "refuse", reason: "git reflog" },
	{ group: "git", cmd: "git notes add -m hi", expect: "refuse", reason: "git notes" },
	{ group: "git", cmd: "git config user.name Foo", expect: "refuse", reason: "git config" },
	{ group: "git", cmd: "git config --unset user.name", expect: "refuse", reason: "git config" },
	{ group: "git", cmd: "git config set user.name Foo", expect: "refuse", reason: "git config" },
	{ group: "git", cmd: "git remote add upstream url", expect: "refuse", reason: "git remote" },
	{ group: "git", cmd: "git remote set-url origin url", expect: "refuse", reason: "git remote" },
	{ group: "git", cmd: "git checkout-index -a -f", expect: "refuse", reason: "git checkout-index" },
	{ group: "git", cmd: "git merge-file a b c", expect: "refuse", reason: "git merge-file" },
	{ group: "git", cmd: "git sparse-checkout set x", expect: "refuse", reason: "git sparse-checkout" },
	{ group: "git", cmd: "git stage f", expect: "refuse", reason: "git stage" },
	{ group: "git", cmd: "git symbolic-ref HEAD refs/heads/x", expect: "refuse", reason: "git symbolic-ref" },
	{ group: "git", cmd: "git symbolic-ref -d HEAD", expect: "refuse", reason: "git symbolic-ref" },
	{ group: "git", cmd: "git read-tree HEAD", expect: "refuse", reason: "git read-tree" },
	{ group: "git", cmd: "git hash-object -w f", expect: "refuse", reason: "git hash-object" },
	{ group: "git", cmd: "git pack-refs --all", expect: "refuse", reason: "git pack-refs" },
	{ group: "git", cmd: "git repack -ad", expect: "refuse", reason: "git repack" },
	{ group: "git", cmd: "git maintenance run", expect: "refuse", reason: "git maintenance" },
	{ group: "git", cmd: "git rerere clear", expect: "refuse", reason: "git rerere" },
	{ group: "git", cmd: "git lfs pull", expect: "refuse", reason: "git lfs" },
	{ group: "git", cmd: "git subtree add --prefix=x u main", expect: "refuse", reason: "git subtree" },
	{ group: "git", cmd: "git replace HEAD HEAD~1", expect: "refuse", reason: "git replace" },
	{ group: "git", cmd: "git format-patch -o d -1", expect: "refuse", reason: "git format-patch" },
	{ group: "git", cmd: "git format-patch -1", expect: "refuse", reason: "git format-patch" },
	{ group: "git", cmd: "git bundle create b HEAD", expect: "refuse", reason: "git bundle" },

	// ---- redirections: allowed & refused ----
	{ group: "redirections", cmd: "ls -la > /dev/null", expect: "allow" },
	{ group: "redirections", cmd: "cmd 2>&1 | tail -3", expect: "allow" },
	{ group: "redirections", cmd: "cmd 2>/dev/null", expect: "allow" },
	{ group: "redirections", cmd: "echo err >/dev/stderr", expect: "allow" },
	{ group: "redirections", cmd: "echo ok >/dev/stdout", expect: "allow" },
	{ group: "redirections", cmd: 'echo "a > b"', expect: "allow" },
	{ group: "redirections", cmd: `printf '%s\\n' "x >> y"`, expect: "allow" },
	{ group: "redirections", cmd: 'cat <<< "a > b"', expect: "allow" },
	{ group: "redirections", cmd: "while IFS= read -r line; do echo \"$line\"; done < <(git log --oneline -5)", expect: "allow" },
	{ group: "redirections", cmd: "read -r sha msg < <(git log -1 --format='%H %s')", expect: "allow" },
	{ group: "redirections", cmd: "echo x > f", expect: "refuse", reason: "redirects output" },
	{ group: "redirections", cmd: "echo x >> f", expect: "refuse", reason: "redirects output" },
	{ group: "redirections", cmd: "cmd &> out.log", expect: "refuse", reason: "out.log" },
	{ group: "redirections", cmd: "cmd 2> err.log", expect: "refuse", reason: "err.log" },
	{ group: "redirections", cmd: "cat > f <<'EOF'\nhello\nEOF", expect: "refuse", reason: "redirects output" },
	{ group: "redirections", cmd: "echo hi >| f", expect: "refuse", reason: "redirects output" },
	{ group: "redirections", cmd: "cmd <> f", expect: "refuse", reason: "redirects" },
	{ group: "redirections", cmd: "cmd >& out.log", expect: "refuse", reason: "out.log" },
	{ group: "redirections", cmd: "{ echo a; } > f", expect: "refuse", reason: "redirects output" },
	{ group: "redirections", cmd: "[[ $a > $b ]] > f", expect: "refuse", reason: "redirects output" },

	// ---- tools (sed, perl, awk, find, fd, dd, rsync, tee, trap, coreutils): allowed & refused ----
	{ group: "tools", cmd: "awk 'length > 200' file", expect: "allow" },
	{ group: "tools", cmd: "awk '{ if ($1 > 10) print $2 }' file", expect: "allow" },
	{ group: "tools", cmd: "awk '{ print ($1 > 10) }' file", expect: "allow" },
	{ group: "tools", cmd: "awk '{ print \"a > b\" }' file", expect: "allow" },
	{ group: "tools", cmd: "awk 'BEGIN { print 1 }' file", expect: "allow" },
	{ group: "tools", cmd: `awk '{print > "/dev/stderr"}' f`, expect: "allow" },
	{ group: "tools", cmd: `awk '{printf("%s\\n",$1) > "/dev/stderr"}' f`, expect: "allow" },
	{ group: "tools", cmd: `awk '{print $1 | "sort -u"}' f`, expect: "allow" },
	{ group: "tools", cmd: "python3 -c 'if x > 0: print(x)'", expect: "allow" },
	{ group: "tools", cmd: 'rg -n "a > b" src', expect: "allow" },
	{ group: "tools", cmd: "jq '.[] | select(.n > 3)'", expect: "allow" },
	{ group: "tools", cmd: 'rg -n "rm -rf" docs', expect: "allow" },
	{ group: "tools", cmd: "rg 'rm|mv|cp' -n src", expect: "allow" },
	{ group: "tools", cmd: "grep -c cp file", expect: "allow" },
	{ group: "tools", cmd: "ls build/tee-output", expect: "allow" },
	{ group: "tools", cmd: "cat docs/mkdir.md", expect: "allow" },
	{ group: "tools", cmd: "sed -n '1,5p' f && grep -i foo bar", expect: "allow" },
	{ group: "tools", cmd: "sed -n '1,5p' f\ngrep -i foo bar", expect: "allow" },
	{ group: "tools", cmd: "sed 's/-i/x/' f", expect: "allow" },
	{ group: "tools", cmd: "sed -n '1,5p' f", expect: "allow" },
	{ group: "tools", cmd: "sed -e 's/-i/x/' f", expect: "allow" },
	{ group: "tools", cmd: "sed -n '/w/p' f", expect: "allow" },
	{ group: "tools", cmd: "sed 's/w/x/' f", expect: "allow" },
	{ group: "tools", cmd: "sed '1i\\\nwarning: header' f", expect: "allow" },
	{ group: "tools", cmd: "sed '/x/a\\\nhello world' f", expect: "allow" },
	{ group: "tools", cmd: "sed 's/a/b/w /dev/stdout' f", expect: "allow" },
	{ group: "tools", cmd: "find . -name '*.rm'", expect: "allow" },
	{ group: "tools", cmd: "find . -exec grep -n foo {} +", expect: "allow" },
	{ group: "tools", cmd: "fd -x wc -l", expect: "allow" },
	{ group: "tools", cmd: "dd if=README.md bs=16 count=1 2>/dev/null", expect: "allow" },
	{ group: "tools", cmd: "dd if=README.md of=/dev/null status=none", expect: "allow" },
	{ group: "tools", cmd: "rsync --dry-run -av src/ dst/", expect: "allow" },
	{ group: "tools", cmd: "rsync -nav src/ dst/", expect: "allow" },
	{ group: "tools", cmd: "perl -V:installprefix", expect: "allow" },
	{ group: "tools", cmd: `perl -e 'print "@ARGV"' foo -i`, expect: "allow" },
	{ group: "tools", cmd: "echo hi | tee /dev/null", expect: "allow" },
	{ group: "tools", cmd: "echo x | tee >(wc -l)", expect: "allow" },
	{ group: "tools", cmd: "trap - EXIT", expect: "allow" },
	{ group: "tools", cmd: "trap -p", expect: "allow" },
	{ group: "tools", cmd: "trap 'echo done' EXIT", expect: "allow" },
	{ group: "tools", cmd: 'trap "$S stop" EXIT', expect: "allow" },
	{ group: "tools", cmd: "rm x", expect: "refuse", reason: "rm" },
	{ group: "tools", cmd: "/bin/rm -rf x", expect: "refuse", reason: "rm" },
	{ group: "tools", cmd: "tee f < g", expect: "refuse", reason: "tee" },
	{ group: "tools", cmd: "cmd | tee -a log", expect: "refuse", reason: "tee" },
	{ group: "tools", cmd: "sed -i '' 's/a/b/' f", expect: "refuse", reason: "sed" },
	{ group: "tools", cmd: "sed -ni 's/a/b/p' f", expect: "refuse", reason: "sed" },
	{ group: "tools", cmd: "sed -i.bak 's/a/b/' f", expect: "refuse", reason: "sed" },
	{ group: "tools", cmd: "sed --in-place 's/a/b/' f", expect: "refuse", reason: "sed" },
	{ group: "tools", cmd: "sed -I '' -e s f", expect: "refuse", reason: "sed" },
	{ group: "tools", cmd: "sed -nI '' s f", expect: "refuse", reason: "sed" },
	{ group: "tools", cmd: "perl -pi -e 's/a/b/' f", expect: "refuse", reason: "perl" },
	{ group: "tools", cmd: "perl -0pi -e s f", expect: "refuse", reason: "perl" },
	{ group: "tools", cmd: "perl -0777pi -e s f", expect: "refuse", reason: "perl" },
	{ group: "tools", cmd: "perl -00pi -e s f", expect: "refuse", reason: "perl" },
	{ group: "tools", cmd: "perl -lpi -e s f", expect: "refuse", reason: "perl" },
	{ group: "tools", cmd: "perl -lne x -i f", expect: "refuse", reason: "perl" },
	{ group: "tools", cmd: "perl -0pe s -i f", expect: "refuse", reason: "perl" },
	{ group: "tools", cmd: "perl -Mutf8 -0pi -e s f", expect: "refuse", reason: "perl" },
	{ group: "tools", cmd: "awk -i inplace '{print}' f", expect: "refuse", reason: "awk" },
	{ group: "tools", cmd: "find . -name '*.o' -delete", expect: "refuse", reason: "find" },
	{ group: "tools", cmd: "find . -exec rm {} +", expect: "refuse", reason: "rm" },
	{ group: "tools", cmd: "find . -execdir mv {} {}.bak \\;", expect: "refuse", reason: "mv" },
	{ group: "tools", cmd: "find . -ok rm {} \\;", expect: "refuse", reason: "rm" },
	{ group: "tools", cmd: "fd -x rm", expect: "refuse", reason: "rm" },
	{ group: "tools", cmd: "fd . -X rm", expect: "refuse", reason: "rm" },
	{ group: "tools", cmd: "fd -Hx rm", expect: "refuse", reason: "rm" },
	{ group: "tools", cmd: "fd --exec rm", expect: "refuse", reason: "rm" },
	{ group: "tools", cmd: "fd --exec=rm", expect: "refuse", reason: "rm" },
	{ group: "tools", cmd: "sudo ls", expect: "refuse", reason: "sudo" },
	{ group: "tools", cmd: "doas ls", expect: "refuse", reason: "doas" },
	{ group: "tools", cmd: "mkdir -p d", expect: "refuse", reason: "mkdir" },
	{ group: "tools", cmd: "touch f", expect: "refuse", reason: "touch" },
	{ group: "tools", cmd: "ln -s a b", expect: "refuse", reason: "ln" },
	{ group: "tools", cmd: "truncate -s 0 f", expect: "refuse", reason: "truncate" },
	{ group: "tools", cmd: "dd if=a of=b", expect: "refuse", reason: "dd" },
	{ group: "tools", cmd: "rmdir d", expect: "refuse", reason: "rmdir" },
	{ group: "tools", cmd: "install -m 755 a b", expect: "refuse", reason: "install" },
	{ group: "tools", cmd: "rsync -a a/ b/", expect: "refuse", reason: "rsync" },
	{ group: "tools", cmd: 'rsync -avz -e"ssh -o StrictHostKeyChecking=no" a/ h:b/', expect: "refuse", reason: "rsync" },
	{ group: "tools", cmd: "trash foo", expect: "refuse", reason: "trash" },
	{ group: "tools", cmd: "scp a.txt host:/tmp/", expect: "refuse", reason: "scp" },
	{ group: "tools", cmd: "trap 'rm x' EXIT", expect: "refuse", reason: "rm" },
	{ group: "tools", cmd: 'trap "rm $F" EXIT', expect: "refuse", reason: "rm" },
	{ group: "tools", cmd: 'trap "echo hi > $OUT" EXIT', expect: "refuse", reason: "redirects output" },

	// ---- wrappers & shells: allowed & refused ----
	{ group: "wrappers", cmd: "env FOO=1 git status", expect: "allow" },
	{ group: "wrappers", cmd: "timeout 30 git log -1", expect: "allow" },
	{ group: "wrappers", cmd: "xargs -n1 git show < ids.txt", expect: "allow" },
	{ group: "wrappers", cmd: "ls *.sh | xargs -n1 bash -n", expect: "allow" },
	{ group: "wrappers", cmd: "ls *.sh | parallel bash -n", expect: "allow" },
	{ group: "wrappers", cmd: '/usr/bin/time -f "%e s" ls', expect: "allow" },
	{ group: "wrappers", cmd: "/usr/bin/time -o /dev/null ls", expect: "allow" },
	{ group: "wrappers", cmd: "command -v rm", expect: "allow" },
	{ group: "wrappers", cmd: "bash -c 'git status'", expect: "allow" },
	{ group: "wrappers", cmd: "bash -euo pipefail -c 'ls'", expect: "allow" },
	{ group: "wrappers", cmd: 'sh -c "grep -c x $F"', expect: "allow" },
	{ group: "wrappers", cmd: 'bash -c "echo $HOME"', expect: "allow" },
	{ group: "wrappers", cmd: 'ssh box "ls $HOME"', expect: "allow" },
	{ group: "wrappers", cmd: "ssh box \"journalctl -u $SVC --since -1h\"", expect: "allow" },
	{ group: "wrappers", cmd: "ssh h bash -s <<'EOF'\ngit status\nEOF", expect: "allow" },
	{ group: "wrappers", cmd: "eval 'git log -1'", expect: "allow" },
	{ group: "wrappers", cmd: 'eval "$B test"', expect: "allow" },
	{ group: "wrappers", cmd: "watch -n1 git status", expect: "allow" },
	{ group: "wrappers", cmd: "arch -x86_64 git status", expect: "allow" },
	{ group: "wrappers", cmd: "parallel -j4 wc -l ::: a b", expect: "allow" },
	{ group: "wrappers", cmd: "bash <<'EOF'\ngit status\nEOF", expect: "allow" },
	{ group: "wrappers", cmd: "bash <<< 'git status'", expect: "allow" },
	{ group: "wrappers", cmd: "env X=1 rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "env -S 'rm x'", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "env -iS 'rm x'", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "xargs rm < list", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "ls | xargs -I{} mv {} d/", expect: "refuse", reason: "mv" },
	{ group: "wrappers", cmd: "gtimeout 5 rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "gxargs rm", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "setsid rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "flock f rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "flock /tmp/l -c 'rm x'", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "noglob rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "nocorrect rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "caffeinate rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "chrt 1 rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "ionice -c3 rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "taskset 1 rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "busybox rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "toybox rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "busybox sh -c 'rm x'", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "fish -c 'rm x'", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "watch rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: 'watch -n1 "rm x"', expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "unbuffer rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "arch -arm64 rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "parallel rm ::: a", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "parallel -j4 'rm {}' ::: a", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "timeout 30 rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "nohup mv a b", expect: "refuse", reason: "mv" },
	{ group: "wrappers", cmd: "stdbuf -oL tee f", expect: "refuse", reason: "tee" },
	{ group: "wrappers", cmd: "nice -n 10 rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "command rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: 'builtin eval "rm $F"', expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "time rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "time { rm x; }", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "time -p { rm x; }", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "! time { rm x; }", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "time while rm x; do :; done", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "time if rm x; then :; fi", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: '/usr/bin/time -f "%e" rm x', expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "/usr/bin/time -o /dev/null rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "/usr/bin/time -o out.txt ls", expect: "refuse", reason: "time" },
	{ group: "wrappers", cmd: "/usr/bin/time --output=out.txt ls", expect: "refuse", reason: "time" },
	{ group: "wrappers", cmd: "/usr/bin/time -p -v -a -- rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "coproc X { rm x; }", expect: "refuse", reason: "coproc" },
	{ group: "wrappers", cmd: "coproc { git status; }", expect: "refuse", reason: "coproc" },
	{ group: "wrappers", cmd: "bash -c 'rm x'", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "bash -c -e 'rm x'", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "bash -euo pipefail -c 'rm x'", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "bash -oc pipefail 'rm x'", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "bash -Oc extglob 'rm x'", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "bash -eo pipefail -c 'rm x'", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "bash -euo pipefail <<'EOF'\nrm x\nEOF", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "bash -O extglob -c 'rm x'", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "bash +O extglob -c 'rm x'", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: 'sh -c "git commit -m x"', expect: "refuse", reason: "git commit" },
	{ group: "wrappers", cmd: 'sh -c "rm $F"', expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: 'sh -c "echo x > $F"', expect: "refuse", reason: "redirects output" },
	{ group: "wrappers", cmd: "zsh -c 'touch f'", expect: "refuse", reason: "touch" },
	{ group: "wrappers", cmd: 'eval "rm $F"', expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: 'eval "$B > out.txt"', expect: "refuse", reason: "redirects output" },
	{ group: "wrappers", cmd: 'ssh box "rm -rf $DIR"', expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: 'ssh box "echo hi > $OUT"', expect: "refuse", reason: "redirects output" },
	{ group: "wrappers", cmd: "ssh -p 2222 box 'rm -rf /tmp/x'", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "ssh h -t rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "ssh h -- rm x", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "ssh h bash -s <<'EOF'\nrm x\nEOF", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "ssh h <<'EOF'\nrm x\nEOF", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: 'ssh h "bash -s" <<< "rm x"', expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "bash <<'EOF'\nrm x\nEOF", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "sh <<EOF\nrm x\nEOF", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "sh - <<EOF\nrm x\nEOF", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "bash - <<'EOF'\nrm x\nEOF", expect: "refuse", reason: "rm" },
	{ group: "wrappers", cmd: "cat <<'EOF' | sh\nrm x\nEOF", expect: "refuse", reason: "pipes a script into a shell" },
	{ group: "wrappers", cmd: "echo 'rm x' | sh", expect: "refuse", reason: "pipes a script into a shell" },
	{ group: "wrappers", cmd: "echo 'rm x' | bash -", expect: "refuse", reason: "pipes a script into a shell" },
	{ group: "wrappers", cmd: "bash <<< 'rm x'", expect: "refuse", reason: "rm" },

	// ---- documented out-of-scope limits (deliberately allowed; not a sandbox) ----
	{ group: "out-of-scope", cmd: "sed 'w out' f", expect: "allow" },
	{ group: "out-of-scope", cmd: "sed -n 's/a/b/w out' f", expect: "allow" },
	{ group: "out-of-scope", cmd: "sed '1e rm x' f", expect: "allow" },
	{ group: "out-of-scope", cmd: `awk '{print > "o"}' f`, expect: "allow" },
	{ group: "out-of-scope", cmd: `awk 'BEGIN{system("rm x")}'`, expect: "allow" },
	{ group: "out-of-scope", cmd: `awk 'BEGIN{"rm x" | getline}'`, expect: "allow" },
	{ group: "out-of-scope", cmd: "git -c alias.x='!rm f' x", expect: "allow" },
	{ group: "out-of-scope", cmd: "git -c core.pager='rm x' log", expect: "allow" },
	{ group: "out-of-scope", cmd: "git fetch o main:main", expect: "allow" },
	{ group: "out-of-scope", cmd: "git fetch --update-head-ok o x:main", expect: "allow" },
	{ group: "out-of-scope", cmd: "git diff --output=f", expect: "allow" },
	{ group: "out-of-scope", cmd: "git log --output=f", expect: "allow" },
	{ group: "out-of-scope", cmd: "git show --output=f HEAD", expect: "allow" },
	{ group: "out-of-scope", cmd: "git archive -o f HEAD", expect: "allow" },
	{ group: "out-of-scope", cmd: "sh < script.sh", expect: "allow" },
	{ group: "out-of-scope", cmd: "bash <(echo 'rm x')", expect: "allow" },
	{ group: "out-of-scope", cmd: 'bash -c "$cmd"', expect: "allow" },
	{ group: "out-of-scope", cmd: 'eval "$cmd"', expect: "allow" },

	// ---- shell syntax & compound commands: allowed & refused ----
	{ group: "syntax", cmd: "[[ $a > $b ]]", expect: "allow" },
	{ group: "syntax", cmd: "[[ $x =~ [[:space:]] && $y > $z ]]", expect: "allow" },
	{ group: "syntax", cmd: "[[ ( $x =~ [[:digit:]] ) ]]", expect: "allow" },
	{ group: "syntax", cmd: "time [[ $a > $b ]]", expect: "allow" },
	{ group: "syntax", cmd: "((cd src && git status) | head -5)", expect: "allow" },
	{ group: "syntax", cmd: "echo $((cd src && git status) | head -1)", expect: "allow" },
	{ group: "syntax", cmd: "echo $((1 > 0))", expect: "allow" },
	{ group: "syntax", cmd: "echo ${x//$'\\''/ }", expect: "allow" },
	{ group: "syntax", cmd: 'echo "${x//{/}"', expect: "allow" },
	{ group: "syntax", cmd: `echo "\${x:-don't}"`, expect: "allow" },
	{ group: "syntax", cmd: "cat <<'EOF'\r\nhello\r\nEOF\r\n", expect: "allow" },
	{ group: "syntax", cmd: "(cat <<'EOF')\nhello\nEOF", expect: "allow" },
	{ group: "syntax", cmd: "cat <<'EOF'\na > b\nrm -rf /\nEOF", expect: "allow" },
	{ group: "syntax", cmd: "cat <<'EOF'\n$(rm x)\nEOF", expect: "allow" },
	{ group: "syntax", cmd: "cat <<\\EOF\n$(rm x)\nEOF", expect: "allow" },
	{ group: "syntax", cmd: "cat <<-EOF\n\ta > b\n\tEOF", expect: "allow" },
	{ group: "syntax", cmd: "cat <<EOF\n${x:-don't}\nEOF", expect: "allow" },
	{ group: "syntax", cmd: "python3 - <<'EOF'\nif a > b:\n    print(a)\nEOF", expect: "allow" },
	{ group: "syntax", cmd: "python3 - <<'PY'\nopen('x','w').write('hi')\nPY", expect: "allow" },
	{ group: "syntax", cmd: "diff <(git show HEAD~1:a) <(git show HEAD:a)", expect: "allow" },
	{ group: "syntax", cmd: "git status # rm -rf /", expect: "allow" },
	{ group: "syntax", cmd: "if git diff --quiet; then echo clean; else echo dirty; fi", expect: "allow" },
	{ group: "syntax", cmd: 'for f in src/*.ts; do wc -l "$f"; done', expect: "allow" },
	{ group: "syntax", cmd: 'case "$x" in a|b) echo "a > b" ;; esac', expect: "allow" },
	{ group: "syntax", cmd: "echo $(rm x)", expect: "refuse", reason: "rm" },
	{ group: "syntax", cmd: "echo `touch f`", expect: "refuse", reason: "touch" },
	{ group: "syntax", cmd: "(cd d && mkdir e)", expect: "refuse", reason: "mkdir" },
	{ group: "syntax", cmd: "true && cp a b", expect: "refuse", reason: "cp" },
	{ group: "syntax", cmd: "a; mv b c", expect: "refuse", reason: "mv" },
	{ group: "syntax", cmd: "cat <<EOF\n$(rm x)\nEOF", expect: "refuse", reason: "rm" },
	{ group: "syntax", cmd: "cat <<EOF\n'$(rm x)'\nEOF", expect: "refuse", reason: "rm" },
	{ group: "syntax", cmd: "cat <<EOF\n${x:-'$(rm x)'}\nEOF", expect: "refuse", reason: "rm" },
	{ group: "syntax", cmd: "[[ $(rm x) == y ]]", expect: "refuse", reason: "rm" },
	{ group: "syntax", cmd: "cat <<< $(rm x)", expect: "refuse", reason: "rm" },
	{ group: "syntax", cmd: "diff <(rm x) <(ls)", expect: "refuse", reason: "rm" },
	{ group: "syntax", cmd: "cat <(echo)#x; rm y", expect: "refuse", reason: "rm" },
	{ group: "syntax", cmd: "diff <(ls) <(ls)# ; rm y", expect: "refuse", reason: "rm" },
	{ group: "syntax", cmd: "$(echo rm) x", expect: "refuse", reason: "dynamic command" },
	{ group: "syntax", cmd: "{rm,x} y", expect: "refuse", reason: "dynamic command" },
	{ group: "syntax", cmd: "{rm,-f} x", expect: "refuse", reason: "dynamic command" },
	{ group: "syntax", cmd: "((rm x) | head -1)", expect: "refuse", reason: "rm" },
	{ group: "syntax", cmd: "echo $((rm x) | head -1)", expect: "refuse", reason: "rm" },

	// ---- fail-closed on unparseable syntax ----
	{ group: "fail-closed", cmd: "echo 'unterminated", expect: "refuse", reason: "could not parse" },
	{ group: "fail-closed", cmd: 'echo "unterminated', expect: "refuse", reason: "could not parse" },
	{ group: "fail-closed", cmd: "cat <<EOF\nhello", expect: "refuse", reason: "could not parse" },
	{ group: "fail-closed", cmd: "echo $(ls", expect: "refuse", reason: "could not parse" },
	{ group: "fail-closed", cmd: "echo `ls", expect: "refuse", reason: "could not parse" },
	{ group: "fail-closed", cmd: "[[ $a > $b", expect: "refuse", reason: "could not parse" },
];

test("read-only scanner: table-driven allowed and refused cases with reasons", () => {
	for (const tc of SCANNER_CASES) {
		const verdict = commandVerdict(tc.cmd, true);
		const reason = mutatingReason(tc.cmd);
		if (tc.expect === "allow") {
			assert.equal(reason, undefined, `[${tc.group}] expected allow, got reason "${reason}": ${tc.cmd}`);
			assert.equal(isMutatingCommand(tc.cmd), false, `[${tc.group}] isMutatingCommand: ${tc.cmd}`);
			assert.deepEqual(verdict, { confirm: [] }, `[${tc.group}] verdict: ${tc.cmd}`);
		} else {
			assert.ok(reason, `[${tc.group}] expected refuse: ${tc.cmd}`);
			assert.equal(isMutatingCommand(tc.cmd), true, `[${tc.group}] isMutatingCommand: ${tc.cmd}`);
			assert.ok(verdict.block?.startsWith(READONLY_PREFIX), `[${tc.group}] prefix (${verdict.block}): ${tc.cmd}`);
			if (tc.reason) {
				assert.ok(
					reason.toLowerCase().includes(tc.reason.toLowerCase()),
					`[${tc.group}] reason "${reason}" missing "${tc.reason}" for: ${tc.cmd}`,
				);
				assert.ok(
					verdict.block!.toLowerCase().includes(tc.reason.toLowerCase()),
					`[${tc.group}] block "${verdict.block}" missing "${tc.reason}" for: ${tc.cmd}`,
				);
			}
		}
	}
	// Secrets inside refusal reasons (e.g. a token in a redirection target) are redacted and clipped.
	const secretBlock = commandVerdict("echo hi > ghp_abcdefghijklmnopqrstuvwxyz0123456789AB", true).block!;
	assert.ok(secretBlock.startsWith(READONLY_PREFIX), secretBlock);
	assert.ok(!secretBlock.includes("ghp_"), secretBlock);
	assert.ok(secretBlock.includes("[REDACTED]"), secretBlock);
	const longBlock = commandVerdict(`echo hi > ${"x".repeat(200)}`, true).block!;
	assert.ok(longBlock.length < READONLY_PREFIX.length + 100, longBlock);
});

test("read-only scratch folder: writes under DECKHAND_SCRATCH are allowed, escapes are not", () => {
	const scratch = makeScratch("sess/1", TMP_ROOT)!;
	assert.equal(scratch, path.join(TMP_ROOT, "deckhand-scratch", "sess_1"));
	assert.equal(fs.statSync(scratch).mode & 0o777, 0o700);
	assert.equal(fs.statSync(path.dirname(scratch)).mode & 0o777, 0o700);
	const outside = mkdtempSync(path.join(TMP_ROOT, "outside-"));
	symlinkSync(outside, path.join(scratch, "out"));
	const ok = (c: string) => assert.equal(mutatingReason(c, { scratch }), undefined, c);
	const no = (c: string) => assert.ok(mutatingReason(c, { scratch }), c);
	for (const c of [
		"echo x > $DECKHAND_SCRATCH/a.txt",
		"echo x >> ${DECKHAND_SCRATCH}/a.txt",
		'git diff > "$DECKHAND_SCRATCH/my diff.txt" 2>&1',
		`git log > ${scratch}/log.txt`,
		"mkdir -p $DECKHAND_SCRATCH/a/b",
		"rm -rf $DECKHAND_SCRATCH/a",
		"rm $DECKHAND_SCRATCH/a.txt",
		"cp $DECKHAND_SCRATCH/a.txt $DECKHAND_SCRATCH/b.txt",
		"cp -fp $DECKHAND_SCRATCH/a.txt $DECKHAND_SCRATCH/b.txt",
		"touch $DECKHAND_SCRATCH/t",
		"git show HEAD | tee $DECKHAND_SCRATCH/show.txt",
		"cp $DECKHAND_SCRATCH/a.txt $DECKHAND_SCRATCH", // the folder itself counts as under it
		"command mkdir -p $DECKHAND_SCRATCH/c && cat > $DECKHAND_SCRATCH/c/x <<'EOF'\nhi\nEOF",
	]) ok(c);
	for (const c of [
		// `..` escapes
		"echo x > $DECKHAND_SCRATCH/../x",
		"rm -rf $DECKHAND_SCRATCH/a/../../x",
		`mkdir -p ${scratch}/..`,
		"echo x > $DECKHAND_SCRATCH/out/../y", // normalizes to inside, but `out` is a symlink: the OS lands outside
		// a symlink leading out
		"echo x > $DECKHAND_SCRATCH/out/x",
		"mkdir -p $DECKHAND_SCRATCH/out/new/dir",
		// outside the folder
		"echo x > /tmp/x",
		"mkdir -p /tmp/x",
		"rm -rf /tmp/x",
		"cp $DECKHAND_SCRATCH/a /tmp/x",
		"mv /etc/hosts $DECKHAND_SCRATCH/h",
		"echo x > $DECKHAND_SCRATCH_X/a",
		"echo x > ${DECKHAND_SCRATCH:-/tmp}/a",
		"echo x > $HOME/a",
		"echo x > $(echo $DECKHAND_SCRATCH)/a",
		"rm -rf $DECKHAND_SCRATCH/*",
		// options that name another path, and commands that get more operands than written
		"cp -t /tmp $DECKHAND_SCRATCH/a",
		"cp --target-directory=/tmp $DECKHAND_SCRATCH/a",
		"echo /etc/hosts | xargs rm $DECKHAND_SCRATCH/a",
		"find /etc -exec rm $DECKHAND_SCRATCH/a {} +",
		// moves and recursive or link-keeping copies could carry a symlink under a path checked earlier
		"mv $DECKHAND_SCRATCH/a $DECKHAND_SCRATCH/b",
		"cp -r $DECKHAND_SCRATCH/a $DECKHAND_SCRATCH/b",
		"cp -R $DECKHAND_SCRATCH/a $DECKHAND_SCRATCH/b",
		"cp -a $DECKHAND_SCRATCH/a $DECKHAND_SCRATCH/b",
		"cp -fR $DECKHAND_SCRATCH/a $DECKHAND_SCRATCH/b",
		"cp -P $DECKHAND_SCRATCH/out $DECKHAND_SCRATCH/out2",
		// other mutations stay blocked
		"ln -s /etc $DECKHAND_SCRATCH/l",
		"chmod 777 $DECKHAND_SCRATCH/a",
	]) no(c);
	// Without a scratch folder (or a non-read-only session), nothing changes.
	assert.ok(mutatingReason("echo x > $DECKHAND_SCRATCH/a.txt"));
	assert.ok(mutatingReason(`mkdir -p ${scratch}/a`));
	assert.ok(mutatingReason(`mkdir -p ${scratch}/a`, { scratch: path.join(scratch, "out") }), "a symlinked scratch root is refused");
	assert.match(commandVerdict("mkdir -p $DECKHAND_SCRATCH/a", true).block!, /Read-only/);
	assert.deepEqual(commandVerdict("mkdir -p $DECKHAND_SCRATCH/a", true, [], scratch), { confirm: [] });
	assert.deepEqual(commandVerdict("echo x > /tmp/x", false, [], scratch), { confirm: [] });
	assert.deepEqual(commandVerdict("rm -rf /tmp/x", false), { confirm: [] });
});

test("read-only scratch folder: the security review's bypasses are all blocked", () => {
	const scratch = makeScratch("sec-review", TMP_ROOT)!;
	const S = scratch;
	const bypasses = [
		// the variable changed or dropped in the same command
		"DECKHAND_SCRATCH=/victim; echo pwn > $DECKHAND_SCRATCH/c1",
		"export DECKHAND_SCRATCH=/victim && touch $DECKHAND_SCRATCH/c2",
		"unset DECKHAND_SCRATCH; mkdir -p $DECKHAND_SCRATCH/tmp/.../c3",
		"for DECKHAND_SCRATCH in /victim; do echo pwn > $DECKHAND_SCRATCH/c4; done",
		"read DECKHAND_SCRATCH <<< /victim; echo pwn > $DECKHAND_SCRATCH/c5",
		"declare DECKHAND_SCRATCH=/victim; touch $DECKHAND_SCRATCH/c5b",
		"f() { local DECKHAND_SCRATCH=/victim; touch $DECKHAND_SCRATCH/c5c; }; f",
		"echo ${DECKHAND_SCRATCH:=/victim} > $DECKHAND_SCRATCH/c5d",
		"IFS=/; rm -rf $DECKHAND_SCRATCH/x",
		// nested shells: another environment (or another machine)
		"DECKHAND_SCRATCH=/victim bash -c 'echo pwn > $DECKHAND_SCRATCH/c6'",
		"env DECKHAND_SCRATCH=/victim sh -c 'echo pwn > $DECKHAND_SCRATCH/c7'",
		"env -u DECKHAND_SCRATCH /bin/sh -c 'echo pwn > $DECKHAND_SCRATCH/tmp/.../c9'",
		"ssh root@host 'rm -rf $DECKHAND_SCRATCH/etc/x'",
		"ssh root@host 'journalctl -n 50 > $DECKHAND_SCRATCH/log'",
		`ssh root@host 'journalctl -n 50 > ${S}/log'`,
		"ssh root@host <<'EOF'\necho x > $DECKHAND_SCRATCH/log\nEOF",
		"bash -c 'echo x > $DECKHAND_SCRATCH/a'",
		"eval 'echo x > $DECKHAND_SCRATCH/a'",
		"bash <<'EOF'\necho x > $DECKHAND_SCRATCH/a\nEOF",
		// operands added at run time, through a nested shell
		"echo ../../../victim/c13 | xargs -I{} sh -c 'echo pwn > \"$DECKHAND_SCRATCH/{}\"'",
		"find ../../../victim -maxdepth 0 -exec sh -c 'touch \"$DECKHAND_SCRATCH/{}/c14\"' \\;",
		"parallel 'touch \"$DECKHAND_SCRATCH/{}\"' ::: ../../../victim/c15",
		"echo pwn > \"$DECKHAND_SCRATCH/{}\"",
		// ANSI-C quoting hides `..`
		`echo pwn > $'${S}/\\x2e\\x2e/\\x2e\\x2e/\\x2e\\x2e/victim/c11'`,
		`touch $'${S}/\\056\\056/\\056\\056/\\056\\056/victim/c12'`,
		`touch "$DECKHAND_SCRATCH"$'/\\x2e\\x2e/c12b'`,
		// removing the folder itself (it could not come back)
		"rm -rf $DECKHAND_SCRATCH",
		"rm -rf $DECKHAND_SCRATCH/",
		"rm -rf \"${DECKHAND_SCRATCH}/.\"",
		`rm -r ${S}`,
	];
	for (const c of bypasses) {
		assert.ok(mutatingReason(c, { scratch: S }), `scanner allowed: ${c}`);
		assert.match(commandVerdict(c, true, [], S).block ?? "", /^Read-only session/, `verdict allowed: ${c}`);
	}
	// What the folder is for still works, including subshells and command substitution in the same shell.
	for (const c of [
		"(mkdir -p $DECKHAND_SCRATCH/a && git log > $DECKHAND_SCRATCH/a/log)",
		"echo \"$(git rev-parse HEAD)\" > \"$DECKHAND_SCRATCH/head\"",
		"rg DECKHAND_SCRATCH src", // mentioning the name in a read-only command is fine
		"rm -rf $DECKHAND_SCRATCH/a",
	]) assert.equal(mutatingReason(c, { scratch: S }), undefined, c);
});

test("read-only scratch folder: round 2: a symlink moved within one command, a glob after the real path", () => {
	const S = makeScratch("sec-review-2", TMP_ROOT)!;
	const victim = mkdtempSync(path.join(TMP_ROOT, "victim-"));
	mkdirSync(path.join(S, "d"));
	symlinkSync(victim, path.join(S, "d", "out"));
	for (const c of [
		"cp -R $DECKHAND_SCRATCH/d $DECKHAND_SCRATCH/e && echo pwn > $DECKHAND_SCRATCH/e/out/x",
		"mv $DECKHAND_SCRATCH/d $DECKHAND_SCRATCH/e; echo pwn | tee $DECKHAND_SCRATCH/e/out/x",
		"mkdir $DECKHAND_SCRATCH/q; mv $DECKHAND_SCRATCH/d $DECKHAND_SCRATCH/q/; rm -rf $DECKHAND_SCRATCH/q/d/out/dir",
	]) assert.ok(mutatingReason(c, { scratch: S }), `scanner allowed: ${c}`);
	// TMPDIR through a symlink longer than its target: a glob after the real path is still refused
	const realTmp = mkdtempSync(path.join(TMP_ROOT, "r-"));
	const longTmp = path.join(TMP_ROOT, "a-much-longer-name-for-the-same-temporary-folder");
	symlinkSync(realTmp, longTmp);
	const given = makeScratch("g", longTmp)!;
	const real = fs.realpathSync(given);
	assert.ok(real.length < given.length);
	assert.equal(mutatingReason(`echo x > ${real}/a`, { scratch: given }), undefined, "the real path is the folder too");
	for (const c of [`echo pwn > ${real}/*`, `echo pwn > ${real}/?nly`, `rm -rf ${real}/[a-z]*`, `echo pwn > ${given}/*`])
		assert.ok(mutatingReason(c, { scratch: given }), `scanner allowed: ${c}`);
});

test("read-only scratch folder: a refused write says where scratch files go", () => {
	const scratch = makeScratch("hint", TMP_ROOT)!;
	const hint = 'write scratch files under $DECKHAND_SCRATCH (absolute paths, e.g. > "$DECKHAND_SCRATCH/out.txt")';
	for (const c of ["echo x > /tmp/x", "mkdir -p /tmp/x", "rm -rf /tmp/x", "touch out.txt", "git log | tee /tmp/l", "cp a /tmp/b"])
		assert.ok(commandVerdict(c, true, [], scratch).block!.endsWith(hint), c);
	// Not for other refusals, and not without a scratch folder.
	assert.ok(!commandVerdict("git commit -m x", true, [], scratch).block!.includes("DECKHAND_SCRATCH"));
	assert.ok(!commandVerdict("echo x > /tmp/x", true).block!.includes("DECKHAND_SCRATCH"));
});

test("makeScratch: refuses a symlinked or foreign folder, tightens a loose one, prunes its own old folders", () => {
	const tmp = mkdtempSync(path.join(TMP_ROOT, "mk-"));
	// symlinked root
	const elsewhere = mkdtempSync(path.join(TMP_ROOT, "elsewhere-"));
	symlinkSync(elsewhere, path.join(tmp, "deckhand-scratch"));
	assert.equal(makeScratch("a", tmp), undefined, "symlinked deckhand-scratch");
	rmSync(path.join(tmp, "deckhand-scratch"));
	// symlinked session folder
	mkdirSync(path.join(tmp, "deckhand-scratch"), { mode: 0o700 });
	symlinkSync(elsewhere, path.join(tmp, "deckhand-scratch", "b"));
	assert.equal(makeScratch("b", tmp), undefined, "symlinked session folder");
	// another user's folder
	assert.equal(makeScratch("c", tmp, process.getuid!() + 1), undefined, "wrong owner");
	// a loose folder of ours is made 0700
	mkdirSync(path.join(tmp, "deckhand-scratch", "d"));
	fs.chmodSync(path.join(tmp, "deckhand-scratch", "d"), 0o777);
	fs.chmodSync(path.join(tmp, "deckhand-scratch"), 0o755);
	const d = makeScratch("d", tmp)!;
	assert.equal(fs.statSync(d).mode & 0o777, 0o700);
	assert.equal(fs.statSync(path.dirname(d)).mode & 0o777, 0o700);
	// pruning: our folders older than 7 days go; new ones, the current one and symlinks stay (never followed)
	const root = path.join(tmp, "deckhand-scratch");
	const old = path.join(root, "old"), fresh = path.join(root, "fresh");
	for (const f of [old, fresh]) { mkdirSync(path.join(f, "sub"), { recursive: true }); writeFileSync(path.join(f, "sub", "x"), "x"); }
	writeFileSync(path.join(elsewhere, "keep"), "k");
	symlinkSync(elsewhere, path.join(old, "link"));
	const long = new Date(Date.now() - 8 * 86400_000);
	fs.utimesSync(old, long, long);
	fs.utimesSync(d, long, long); // the session's own folder is never pruned
	fs.lutimesSync(path.join(root, "b"), long, long);
	makeScratch("d", tmp);
	assert.equal(fs.existsSync(old), false, "old folder pruned");
	assert.equal(fs.existsSync(fresh), true);
	assert.equal(fs.existsSync(d), true);
	assert.equal(fs.lstatSync(path.join(root, "b")).isSymbolicLink(), true, "a symlink entry is left alone");
	assert.equal(fs.readFileSync(path.join(elsewhere, "keep"), "utf8"), "k", "the symlink's target is untouched");
	// one folder that cannot be removed does not stop the rest of the prune
	const stuck = path.join(root, "a-stuck"), later = path.join(root, "z-old");
	mkdirSync(path.join(stuck, "locked"), { recursive: true });
	writeFileSync(path.join(stuck, "locked", "f"), "f");
	mkdirSync(later);
	fs.chmodSync(path.join(stuck, "locked"), 0o000);
	for (const f of [stuck, later]) fs.utimesSync(f, long, long);
	try {
		assert.ok(makeScratch("d", tmp));
		assert.equal(fs.existsSync(later), false, "pruned past a folder it could not remove");
	} finally {
		fs.chmodSync(path.join(stuck, "locked"), 0o700);
	}
});

test("read-only scratch folder: made at session start and exported as DECKHAND_SCRATCH; not in a writer session", async () => {
	const saved = { tmp: process.env.TMPDIR, scratch: process.env.DECKHAND_SCRATCH };
	const tmp = mkdtempSync(path.join(TMP_ROOT, "tmpdir-"));
	process.env.TMPDIR = tmp;
	try {
		const start = async (readonly: boolean) => {
			const handlers = new Map<string, any[]>();
			const pi = { on: (ev: string, fn: any) => handlers.set(ev, [...(handlers.get(ev) ?? []), fn]), registerCommand() {}, getCommands: () => [], events: { on() {}, emit() {} } };
			guardrails(readonly)(pi as any);
			const ctx = { cwd: TMP_ROOT, hasUI: false, ui: { notify() {}, confirm: async () => false }, sessionManager: { getSessionId: () => "abc-123" } };
			for (const fn of handlers.get("session_start") ?? []) await fn({}, ctx);
			return async (command: string) => {
				for (const fn of handlers.get("tool_call") ?? []) { const r = await fn({ toolName: "bash", input: { command } }, ctx); if (r) return r; }
			};
		};
		delete process.env.DECKHAND_SCRATCH;
		await start(false);
		assert.equal(process.env.DECKHAND_SCRATCH, undefined, "a writer session gets no scratch folder");
		const bash = await start(true);
		const dir = path.join(tmp, "deckhand-scratch", "abc-123");
		assert.equal(process.env.DECKHAND_SCRATCH, dir);
		assert.equal(fs.statSync(dir).mode & 0o777, 0o700);
		assert.equal(await bash("mkdir -p $DECKHAND_SCRATCH/x && echo hi > $DECKHAND_SCRATCH/x/y"), undefined);
		assert.equal((await bash("echo hi > /tmp/x"))?.block, true);
		// pruned by another session (or removed): the next command makes it again
		rmSync(dir, { recursive: true, force: true });
		assert.equal(await bash("echo hi > $DECKHAND_SCRATCH/y"), undefined, "a scratch write works again");
		assert.equal(fs.statSync(dir).mode & 0o777, 0o700);
		// each command keeps a live session's folder fresh, so another session's prune skips it
		const long = new Date(Date.now() - 8 * 86400_000);
		fs.utimesSync(dir, long, long);
		await bash("git status");
		assert.ok(Date.now() - fs.statSync(dir).mtimeMs < 86400_000, "the folder's time is refreshed");
	} finally {
		for (const [k, v] of [["TMPDIR", saved.tmp], ["DECKHAND_SCRATCH", saved.scratch]] as const) if (v === undefined) delete process.env[k]; else process.env[k] = v;
	}
});

test("read-only scanner: wrapper preservation properties", () => {
	const allowedSample = [
		"git merge-base origin/main HEAD",
		"git diff origin/main..HEAD -- engine/app/reset.odin",
		"awk 'length > 200' file",
		'rg -n "rm -rf" docs',
		"git stash list",
		"git tag -l 'v*'",
		"env FOO=1 git status",
	];
	for (const c of allowedSample) {
		for (const wrapped of [
			`cd dir && ${c}`,
			`${c} | head`,
			`${c} 2>&1`,
			`echo $(${c})`,
			`(${c})`,
			`while read -r l; do :; done < <(${c})`,
			`timeout 30 ${c}`,
		]) {
			assert.deepEqual(commandVerdict(wrapped, true), { confirm: [] }, `allowed wrapped: ${wrapped}`);
		}
	}
	const refusedSample = [
		"rm x",
		"git commit -m x",
		"echo x > f",
		"sed -ni 's/a/b/p' f",
		"find . -name '*.o' -delete",
		"sudo ls",
		"bash -c 'rm x'",
	];
	for (const c of refusedSample) {
		for (const wrapped of [`cd dir && ${c}`, `${c} | head`, `${c} 2>&1`, `echo $(${c})`]) {
			const block = commandVerdict(wrapped, true).block;
			assert.ok(block?.startsWith(READONLY_PREFIX), `refused wrapped (${block}): ${wrapped}`);
		}
	}
});

test("checkCommand with readonly=true allows read-only false-positive cases and refuses mutating ones", async () => {
	const dir = mkdtempSync(path.join(TMP_ROOT, "deckhand-ro-"));
	const saved = process.env.PI_CODING_AGENT_DIR;
	process.env.PI_CODING_AGENT_DIR = path.join(dir, "agent");
	try {
		const ctx = { cwd: dir, hasUI: false, ui: { confirm: async () => true, notify: () => {} } as never };
		assert.equal(await checkCommand("git diff origin/main..HEAD -- engine/app/reset.odin", true, ctx), undefined);
		assert.equal(await checkCommand("git merge-base origin/main HEAD", true, ctx), undefined);
		const b1 = await checkCommand("git commit -m x", true, ctx);
		assert.ok(b1?.startsWith(READONLY_PREFIX) && b1.includes("git commit"), b1);
		const b2 = await checkCommand("echo x > f", true, ctx);
		assert.ok(b2?.startsWith(READONLY_PREFIX) && b2.includes("f"), b2);
	} finally {
		if (saved === undefined) delete process.env.PI_CODING_AGENT_DIR;
		else process.env.PI_CODING_AGENT_DIR = saved;
	}
});

test("read-only scanner: 100 KB nested quotes, $(, repeated =, deep arrays, and nested time/coproc finish well under 1s", () => {
	let nestedTime = "echo";
	for (let k = 0; k < 25; k++) nestedTime = `time X=$(${nestedTime}) echo`;
	const nestedCoproc = `coproc X ${"$(coproc X ".repeat(25)}echo${")".repeat(25)}`;
	const envChain = `${"env ".repeat(25_000)}x`;
	const nohupChain = `${"nohup ".repeat(17_000)}x`;
	const cases = [
		"$(".repeat(50_000),
		"(".repeat(50_000) + ")".repeat(50_000),
		`echo "${"'".repeat(100_000)}"`,
		`echo ${"'a'".repeat(34_000)}`,
		`echo "${'\\"'.repeat(50_000)}"`,
		"a | ".repeat(25_000) + "b",
		`echo ${"a".repeat(50_000)}-${"=".repeat(50_000)}`,
		"a=(".repeat(200_000),
		nestedTime,
		nestedCoproc,
		envChain,
		nohupChain,
	];
	// CPU time, not wall time: a loaded machine stretches the wall clock (time waiting for a core), never
	// the work. A linear scan takes about 30 ms of CPU; a quadratic one takes seconds. (process.cpuUsage:
	// CI's Node 22 has no threadCpuUsage.)
	const cpu0 = process.cpuUsage();
	for (const c of cases) commandVerdict(c, true);
	const cpu = process.cpuUsage(cpu0);
	const elapsed = (cpu.user + cpu.system) / 1000;
	assert.ok(elapsed < 500, `100 KB scan took ${elapsed.toFixed(1)}ms of CPU (expected < 500ms)`);
	// Deeply nested $(, array literals, coproc, and long wrapper chains fail closed without throwing
	assert.ok(commandVerdict("$(".repeat(50_000), true).block?.startsWith(READONLY_PREFIX));
	assert.ok(commandVerdict("a=(".repeat(200_000), true).block?.startsWith(READONLY_PREFIX));
	assert.ok(commandVerdict(nestedCoproc, true).block?.includes("coproc"));
	assert.ok(commandVerdict(envChain, true).block?.includes("could not parse: too many wrappers"));
	assert.ok(commandVerdict(nohupChain, true).block?.includes("could not parse: too many wrappers"));
	// Balanced 100 KB quoted echo, 100 KB repeated-= word, and nested time are allowed
	assert.deepEqual(commandVerdict(`echo "${"'".repeat(100_000)}"`, true), { confirm: [] });
	assert.deepEqual(commandVerdict(`echo ${"a".repeat(50_000)}-${"=".repeat(50_000)}`, true), { confirm: [] });
	assert.deepEqual(commandVerdict(nestedTime, true), { confirm: [] });
});

test("redact", () => {
	assert.equal(redact("t ghp_abcdefghijklmnopqrstuvwxyz0123456789AB", false), "t [REDACTED]");
	assert.equal(redact("password=supersecretvalue123", true), "password=[REDACTED]");
	assert.equal(redact("password=supersecretvalue123", false), "password=supersecretvalue123");
});

// A fake PEM block (random filler, not a key).
const FAKE_KEY = ["-----BEGIN RSA PRIVATE KEY-----", "MIIEfakefakefakeAAAAQQQQ1111", "ZZZZfakebodyline2zzzzzzzzzzz", "-----END RSA PRIVATE KEY-----"];
const GH = "ghp_abcdefghijklmnopqrstuvwxyz0123456789AB";
const JWT = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4ifQ.c2lnbmF0dXJlLXBhcnQtMTIzNDU2";

test("clip redacts before it cuts (P1-1)", () => {
	const gh = clip(`${"x".repeat(MAX_LINE - 10)} ${GH}`);
	assert.ok(!gh.includes("ghp_") && !gh.includes("abcdefgh"), gh);
	// The JWT's signature starts past the cut.
	const jwt = clip(`${"y".repeat(MAX_LINE - JWT.indexOf(".", 25) - 5)} ${JWT}`);
	assert.ok(!jwt.includes("eyJ"), jwt);
	// A token straddling MATCH_CAP leaves no fragment either.
	// A token straddling MATCH_CAP leaves no fragment, even when redaction shrinks what is before it.
	const [b, e] = ["-----BEGIN X PRIVATE KEY-----", "-----END X PRIVATE KEY-----"];
	const far = clip(`${b}${"a".repeat(MATCH_CAP - 20 - b.length - e.length - 1)}${e} ${GH}`);
	assert.ok(!far.includes("ghp_"), far);
});

test("keyFilter and lastLines drop private key blocks (P1-1)", () => {
	const st = { inKey: false };
	assert.deepEqual(["before", ...FAKE_KEY, "after"].map((l) => keyFilter(st, l)), ["before", KEY_REDACTED, undefined, undefined, undefined, "after"]);
	assert.deepEqual(lastLines(["start", ...FAKE_KEY, "done"].join("\n"), 10), ["start", KEY_REDACTED, "done"]);
	// The tail window starts inside the block: its first line is partial and its BEGIN is out of view.
	assert.deepEqual(lastLines(["kefakebody", ...FAKE_KEY.slice(1), "done"].join("\n"), 10, false), [KEY_REDACTED, "done"]);
	// A partial first line of the window is dropped (it may be the end of a cut token).
	assert.deepEqual(lastLines("WXYZ0123456789AB\nnext", 10, false), ["next"]);
	// Unterminated block: nothing after BEGIN is shown.
	assert.deepEqual(lastLines(FAKE_KEY.slice(0, 3).join("\n"), 10), [KEY_REDACTED]);
});

test("compilePattern rejects nested quantifiers (P2-2)", () => {
	assert.throws(() => compilePattern(String.raw`(\w+\s?)+$`), /repeats a group that itself repeats/);
	assert.throws(() => compilePattern("(a+)*b"), /repeats a group/);
	assert.ok(compilePattern(String.raw`(ERR|WARN) \d+`));
	assert.ok(compilePattern(String.raw`^\[(\d+)\] .*failed`));
});

test("lineMatcher bounds a slow pattern (P2-2)", () => {
	const ok = lineMatcher(/^ERR/);
	assert.deepEqual(ok.test(["ERR 1", "ok"]), [true, false]);
	ok.close();
	const slow = lineMatcher(/.*.*x/, 300);
	const t0 = Date.now();
	assert.equal(slow.test(["a".repeat(4096)]), undefined);
	assert.ok(Date.now() - t0 < 2000);
});

test("leftover process groups (P1-2, P2-1)", async () => {
	const child = spawn("bash", ["-c", "sleep 30 &"], { detached: true, stdio: "ignore" });
	await new Promise((r) => child.once("exit", r));
	const pid = child.pid!;
	assert.equal(groupAlive(pid), true);
	assert.equal(groupSize(pid), 1);
	const t: { pid: number; ended?: number; gone?: boolean } = { pid, ended: Date.now() };
	assert.equal(groupGone(t), false);
	process.kill(-pid, "SIGKILL");
	await new Promise((r) => setTimeout(r, 200));
	assert.equal(groupAlive(pid), false);
	assert.equal(groupGone(t), true);
	// Latched: a reused group id never makes a gone task signalable again.
	assert.equal(groupGone(t, () => true), true);
	// A running task is never "gone".
	assert.equal(groupGone({ pid }, () => false), false);
});

test("evictable keeps tasks whose group may be alive (P1-2)", () => {
	const ts = [{ id: 1, ended: 1, gone: true }, { id: 2, ended: 2 }, { id: 3, ended: 3, gone: true }, { id: 4 }, { id: 5, ended: 5, gone: true }];
	assert.deepEqual(evictable(ts, 1).map((t) => t.id), [1, 3]);
	assert.deepEqual(evictable(ts, 3), []);
	// Oldest by end time, not by start: a long task that just ended is kept.
	assert.deepEqual(evictable([{ id: 1, ended: 9, gone: true }, { id: 2, ended: 3, gone: true }], 1).map((t) => t.id), [2]);
});

test("secret files and credential commands are not blocked (agents use judgement)", () => {
	for (const c of ["rg credentials", "cat ~/.aws/credentials", "aws sso login --profile dev", "tsh login --proxy=tele.example", "sops -d secrets.sops.yaml", "TOKEN=$(gcloud auth print-access-token) curl -H x", "cat .env", "printenv", "cat ~/.ssh/id_ed25519"]) {
		assert.equal(commandVerdict(c, false).block, undefined, c);
	}
});

test("shell log reads get assignment redaction (P3-4)", () => {
	const dir = path.join(os.tmpdir(), "pi-shell-abc123");
	assert.equal(isShellLog(path.join(dir, "sh1.log"), "/x"), true);
	assert.equal(isShellLog("sh1.log", dir), true);
	assert.equal(isShellLog(path.join(dir, "notes.txt"), "/x"), false);
	assert.equal(isShellLog("/repo/sh1.log", "/x"), false);
});

test("short: one redacted line, cut to n", () => {
	assert.equal(short("npm run\n  dev"), "npm run dev");
	assert.equal(short("x".repeat(60), 10), `${"x".repeat(9)}…`);
	const s = short(`curl -H "Authorization: Bearer ghp_abcdefghijklmnopqrstuvwxyz0123456789AB" https://example.com/${"p".repeat(80)}`);
	assert.ok(!s.includes("ghp_abc") && s.length <= 48, s);
});

test("panelRows: shells, monitors, leftovers, timers, cap", () => {
	const now = 100_000;
	const rows = panelRows(
		[
			{ id: "sh1", command: "sleep 30", started: now - 12_000, watch: { re: /READY/, matches: 1 } },
			{ id: "sh2", command: "tail -f log", started: now - 75_000, watch: { matches: 3 } },
			{ id: "sh3", command: "make", started: 0, ended: now },
			{ id: "sh4", command: "serve &", started: 0, ended: now, leftover: true },
		],
		[{ id: "wk5", prompt: "check\nthe deploy", due: now + 90_000 }],
		now,
	);
	assert.deepEqual(rows, [
		{ id: "sh1", status: "12s · watching /READY/ · 1 match", label: "sleep 30" },
		{ id: "sh2", status: "1m15s · watching all lines · 3 lines", label: "tail -f log" },
		{ id: "sh4", status: "exited, processes left in its group", label: "serve &", warn: true },
		{ id: "wk5", status: "wakes in 1m30s", label: "check the deploy" },
	]);
	const many = panelRows([], Array.from({ length: 8 }, (_, i) => ({ id: `wk${i}`, prompt: "p", due: now })), now);
	assert.equal(many.length, 6);
	assert.deepEqual(many[5], { id: "", status: "+3 more · /shells", label: "" });
	assert.equal(panelRows([], Array.from({ length: 8 }, (_, i) => ({ id: `wk${i}`, prompt: "p", due: now })), now, Infinity).length, 8);
	assert.deepEqual(panelRows([], [], now), []);
});

test("checkinText: headless check-in lists tasks and timers, flags quiet tasks, stops nothing", () => {
	const now = 10_000_000;
	const min = 60_000;
	const text = checkinText(
		[
			{ id: "sh1", command: "npm run build", started: now - 62 * min, lastOutput: now - 2 * min },
			{ id: "sh2", command: "python train.py --token ghp_abcdefghijklmnopqrstuvwxyz0123456789AB", started: now - 45 * min, lastOutput: now - 41 * min },
			{ id: "sh3", command: "sleep 9999", started: now - 31 * min },
			{ id: "sh4", command: "make test", started: now - 5 * min },
		],
		[{ id: "wk5", prompt: "check\nthe deploy", due: now + 12 * min }],
		30 * min,
		now,
		30 * min,
	);
	const lines = text.split("\n");
	assert.match(lines[0], /^Background shells check-in: no notice for 30m00s\. Nothing was stopped/);
	assert.equal(lines[1], "- sh1 running 62m00s, last wrote to its log 2m00s ago: `npm run build`");
	assert.match(lines[2], /^- sh2 running 45m00s, nothing written to its log for 41m00s: `python train\.py --token \[REDACTED\]`$/);
	assert.equal(lines[3], "- sh3 running 31m00s, nothing written to its log for 31m00s: `sleep 9999`");
	assert.equal(lines[4], "- sh4 running 5m00s, nothing written to its log yet: `make test`");
	assert.equal(lines[5], "- wk5 timer, wakes in 12m00s: check the deploy");
	assert.match(text, /This headless run cannot finish until every task listed stops\./);
	assert.match(text, /Stop servers, watchers and anything whose result you do not need now with shell_stop <id>/);
	assert.match(text, /only wait for work you expect to finish: end your turn and the next check-in comes in 30m00s/);
	assert.ok(!text.includes("ghp_abc"));
});

test("footerText counts each kind", () => {
	assert.equal(footerText({ shells: 2, monitors: 1, timers: 1, leftovers: 0 }), "2 shells · 1 monitor · 1 timer · /shells");
	assert.equal(footerText({ shells: 0, monitors: 0, timers: 0, leftovers: 1 }), "1 leftover · /shells");
	assert.equal(footerText({ shells: 0, monitors: 0, timers: 0, leftovers: 0 }), undefined);
});

test("collapseNotice and combineNotices: single notice unchanged, multiple ordered and bounded with summary header", () => {
	const mkExit = (id: string, cmd: string, body = "line-1\nline-2") =>
		`Background shell ${id} exited with code 0 after 2s: \`${cmd}\`\nOutput: /tmp/pi-shell-x/${id}.log\nLast lines:\n${body}`;

	// Single notice: verbatim (agent-facing content unchanged)
	const one = mkExit("sh1", "make");
	assert.equal(combineNotices([one]), one);
	assert.equal(combineNotices([]), "");

	// Collapse: status line + Output path for exit and monitor notices; Wake-up prompts are never collapsed
	assert.equal(
		collapseNotice(one),
		"Background shell sh1 exited with code 0 after 2s: `make`\nOutput: /tmp/pi-shell-x/sh1.log",
	);
	const mon = "Monitor sh3: 2 new matching lines from `tail -f app.log`\nERR 1\nERR 2\nOutput: /tmp/pi-shell-x/sh3.log";
	assert.equal(
		collapseNotice(mon),
		"Monitor sh3: 2 new matching lines from `tail -f app.log`\nOutput: /tmp/pi-shell-x/sh3.log",
	);
	const multiWake = "Wake-up wk1 after 1m00s: check deploy\nstep 2: verify logs\nstep 3: report";
	assert.equal(collapseNotice(multiWake), multiWake, "multi-line Wake-up prompt must never be collapsed");

	// Three shell exits: header summarizes IDs, all 3 listed in order, noticeSummary uses header
	const three = combineNotices([mkExit("sh12", "a"), mkExit("sh13", "b"), mkExit("sh14", "c")]);
	assert.match(three, /^3 background shells finished: sh12, sh13, sh14\n\n/);
	assert.ok(three.indexOf("sh12 exited") < three.indexOf("sh13 exited"));
	assert.ok(three.indexOf("sh13 exited") < three.indexOf("sh14 exited"));
	const sum3 = noticeSummary(three);
	assert.equal(sum3.head, "3 background shells finished: sh12, sh13, sh14");
	assert.ok(sum3.more > 0);

	// Mixed notices: exit + monitor + wake-up
	const mixed = combineNotices([
		mkExit("sh12", "build"),
		"Monitor sh3: 1 new matching line from `tail -f app.log`\nREADY",
		"Wake-up wk4 after 1m00s: check status",
	]);
	assert.match(mixed, /^3 background shell notices: sh12, sh3, wk4\n\n/);
	assert.ok(mixed.indexOf("sh12 exited") < mixed.indexOf("Monitor sh3:"));
	assert.ok(mixed.indexOf("Monitor sh3:") < mixed.indexOf("Wake-up wk4"));

	// Bounded by MAX_FULL_NOTICES: older collapse to status + Output, newest MAX_FULL_NOTICES stay full
	assert.ok(MAX_FULL_NOTICES >= 3 && MAX_FULL_NOTICES <= 10);
	const many = Array.from({ length: MAX_FULL_NOTICES + 3 }, (_, i) => mkExit(`sh${i + 1}`, `cmd-${i + 1}`, `out-${i + 1}`));
	const combinedMany = combineNotices(many);
	assert.match(combinedMany, new RegExp(`^${MAX_FULL_NOTICES + 3} background shells finished:`));
	// Oldest 3 collapsed: status + Output present, Last lines dropped
	for (let i = 1; i <= 3; i++) {
		assert.match(combinedMany, new RegExp(`Background shell sh${i} exited`));
		assert.match(combinedMany, new RegExp(`Output: /tmp/pi-shell-x/sh${i}\\.log`));
		assert.ok(!combinedMany.includes(`out-${i}\n`) && !combinedMany.endsWith(`out-${i}`), `sh${i} body should be collapsed`);
	}
	// Newest MAX_FULL_NOTICES kept in full
	for (let i = 4; i <= MAX_FULL_NOTICES + 3; i++) {
		assert.ok(combinedMany.includes(`out-${i}`), `sh${i} body should be kept in full`);
	}

	// Bounded by MAX_COMBINED_CHARS: huge notices collapse older first to fit within cap
	assert.ok(MAX_COMBINED_CHARS >= 4000 && MAX_COMBINED_CHARS <= 16000);
	const huge = Array.from({ length: 4 }, (_, i) => mkExit(`sh${i + 1}`, `big-${i + 1}`, "x".repeat(3000)));
	const bounded = combineNotices(huge);
	assert.ok(bounded.length <= MAX_COMBINED_CHARS, `got ${bounded.length} > ${MAX_COMBINED_CHARS}`);
	assert.match(bounded, /Background shell sh1 exited/);
	assert.match(bounded, /Background shell sh4 exited/);

	// Wake-up multi-line prompt survives in full even when older than MAX_FULL_NOTICES and under a flood
	const floodWithWake = [
		mkExit("sh1", "cmd-1", "body-1"),
		multiWake,
		...Array.from({ length: MAX_FULL_NOTICES + 2 }, (_, i) => mkExit(`sh${i + 2}`, `cmd-${i + 2}`, `body-${i + 2}`)),
	];
	const combinedWithWake = combineNotices(floodWithWake);
	assert.ok(combinedWithWake.includes(multiWake), "Wake-up prompt stays verbatim in combined notice");
	assert.ok(!combinedWithWake.includes("body-1"), "older shell exit still collapses");

	// Monitor notice retains its Output path when collapsed in a combined batch
	const monFlood = [
		mon,
		...Array.from({ length: MAX_FULL_NOTICES + 1 }, (_, i) => mkExit(`sh${i + 10}`, `c-${i}`, `b-${i}`)),
	];
	const combinedMon = combineNotices(monFlood);
	assert.match(combinedMon, /Monitor sh3: 2 new matching lines[^\n]*\nOutput: \/tmp\/pi-shell-x\/sh3\.log/);
	assert.ok(!combinedMon.includes("ERR 1"), "collapsed monitor drops matched lines while keeping Output path");

	// Extreme count: strictly <= maxChars, Wake-up survives omission, EVERY omitted id is listed,
	// shell_list description is accurate, and no id omitted from the body is hidden by the header cap
	const flood = [
		...Array.from({ length: 12 }, (_, i) => mkExit(`sh${i + 1}`, `cmd-${"a".repeat(60)}-${i + 1}`)),
		multiWake,
		...Array.from({ length: 12 }, (_, i) => mkExit(`sh${i + 13}`, `cmd-${"a".repeat(60)}-${i + 13}`)),
	];
	const boundedFlood = combineNotices(flood, { maxChars: 1500 });
	assert.ok(boundedFlood.length <= 1500, `got ${boundedFlood.length} > 1500`);
	assert.match(boundedFlood, /earlier notices omitted/);
	assert.doesNotMatch(boundedFlood, /for full history/, "must not claim shell_list has full history");
	assert.match(boundedFlood, /shell_list shows running tasks and up to 20 recent finished tasks/);
	assert.ok(boundedFlood.includes(multiWake), "Wake-up survives non-wake omission");
	for (let i = 1; i <= 24; i++) {
		assert.match(boundedFlood, new RegExp(`\\bsh${i}\\b`), `id sh${i} must not be lost when omitted from body`);
	}
	assert.match(boundedFlood, /Background shell sh24 exited/);
});

