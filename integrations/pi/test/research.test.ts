// Research jobs (a job's `access: research`, PI_KIT_RESEARCH=1; lib/research.ts): the scanner's
// research list (an accident guard), the read tools' credential refusals, and the shell's sandbox
// (the boundary, macOS only: sandbox-exec). Never touches real credential files: HOME is a temp folder.
// node --test test/research.test.ts (Node 22.18+ strips the types; never runs pi).
import { TEMP_HOME } from "./temp-home.ts"; // first: HOME in a temp folder
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import type { AddressInfo } from "node:net";
import os from "node:os";
import path from "node:path";
import { after, test } from "node:test";
import { commandVerdict, guardrails, mutatingReason } from "../lib/guardrails.ts";
import { researchToolBlock, sandboxedCommand, SANDBOX_PROFILE } from "../lib/research.ts";

const TMP = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "deckhand-research-")));
after(() => fs.rmSync(TMP, { recursive: true, force: true }));
const HOME = fs.realpathSync(TEMP_HOME);
const env = { ...process.env, HOME };
const mac = process.platform === "darwin" && fs.existsSync("/usr/bin/sandbox-exec");
// spawned asynchronously: the test's server answers on this process's event loop
const spawnQuiet = (cmd: string, args: string[]) => spawn(cmd, args, { env, stdio: "ignore" });
const has = (cmd: string) => spawnSync("/bin/sh", ["-c", `command -v ${cmd}`]).status === 0;

// ---- the scanner's research list (not the boundary) ----

test("research scanner: refuses gh, curl, network tools, git's network subcommands, deckhand and package managers", () => {
	for (const c of [
		"gh pr merge 1", "gh api repos/x/y", "curl -X POST https://example.invalid -d @f", "wget https://example.invalid", "ssh host ls", "scp a host:b",
		"rsync -a a host:b", "nc example.invalid 80", "osascript -e 'return 1'", "open https://example.invalid", "security find-generic-password -s x",
		"git push", "git -C repo fetch origin", "git pull", "git clone https://example.invalid/r", "git remote -v", "npm install x", "pnpm add x", "pip install x",
		"pip3 install x", "brew install x", "nix run x", "deckhand loop seed", "/usr/bin/curl https://example.invalid", "xargs curl < urls", "env X=1 curl x",
		"bash -c 'gh pr list'", "find . -exec curl x {} ;", "rg x | curl -d @- x", "timeout 5 wget x",
	]) assert.ok(mutatingReason(c, { research: true })?.startsWith("research:"), `research allowed: ${c}`);
});

test("research scanner: sqlite3 only with -readonly first and -safe", () => {
	for (const c of ["sqlite3 db 'delete from t'", "sqlite3 db 'select 1'", "sqlite3 -readonly db 'select 1'", "sqlite3 -safe -readonly db 'select 1'",
		"sqlite3 -readonly -safe -nonce x db 'select 1'", "sqlite3 -readonly -safe -unsafe-testing db 'select 1'", "sqlite3 -readonly \"$F\" db 'select 1'"])
		assert.ok(mutatingReason(c, { research: true })?.startsWith("research:"), `research allowed: ${c}`);
	for (const c of ["sqlite3 -readonly -safe db 'select 1'", "sqlite3 --readonly --safe db 'select count(*) from t'", "sqlite3 -readonly db -safe 'select 1'"])
		assert.equal(mutatingReason(c, { research: true }), undefined, c);
});

test("research scanner: reading, searching and scratch writes still pass; read-only sessions are unchanged", () => {
	const scratch = fs.mkdtempSync(path.join(TMP, "s-"));
	for (const c of ["rg -n poll src", "git log --oneline -5", "git show HEAD:README.md", "cat notes.md | head", "jq . investigate.json", "python3 -c 'print(1)'", "awk '{print $1}' f"])
		assert.equal(mutatingReason(c, { research: true, scratch }), undefined, c);
	assert.equal(mutatingReason('cat x > "$DECKHAND_SCRATCH/x"', { research: true, scratch }), undefined);
	// without research: as before (no research refusals)
	for (const c of ["gh pr list", "curl https://example.invalid", "git fetch", "sqlite3 db 'select 1'"]) assert.equal(mutatingReason(c), undefined, c);
	assert.match(commandVerdict("curl x", true, [], undefined, true).block ?? "", /^Research job: /);
	assert.equal(commandVerdict("curl x", true).block, undefined);
});

// ---- the read tools ----

test("research read tools: credential files and folders are refused, the rest is not", () => {
	const agent = path.join(HOME, ".pi", "agent");
	const data = path.join(HOME, "Library", "Application Support", "Deckhand");
	for (const [tool, p] of [
		["read", path.join(HOME, ".ssh", "id_ed25519")], ["ls", path.join(HOME, ".ssh")], ["read", path.join(HOME, ".aws", "credentials")],
		["read", path.join(agent, "auth.json")], ["read", path.join(HOME, "proj", ".env")], ["read", path.join(HOME, ".netrc")],
		["read", path.join(HOME, ".claude", ".credentials.json")], ["read", path.join(HOME, ".codex", "auth.json")],
		["read", path.join(HOME, ".gnupg", "secring.gpg")], ["find", path.join(HOME, ".ssh")], ["read", path.join(HOME, "proj", "deploy.pem")],
		["read", path.join(HOME, "proj", "api-token.json")], ["read", path.join(HOME, "proj", ".git-credentials")], ["read", path.join(HOME, "Library", "Keychains", "login.keychain-db")],
		// pi's grep searches hidden files in pi's own process: off (search in the sandboxed shell)
		["grep", path.join(HOME, "proj")], ["grep", "/"],
		...(process.platform === "darwin" ? [["read", path.join(data, "tokens.json")], ["read", path.join(data, "web-devices.json")], ["ls", path.join(data, "run")]] : []),
	] as const) assert.ok(researchToolBlock(tool, { path: p }, "/", env), `${tool} ${p} allowed`);
	// relative to the session's folder, and through a symlink
	assert.ok(researchToolBlock("read", { path: ".ssh/id_rsa" }, HOME, env));
	fs.mkdirSync(path.join(HOME, ".ssh"), { recursive: true });
	const link = path.join(TMP, "innocent");
	fs.symlinkSync(path.join(HOME, ".ssh"), link);
	assert.ok(researchToolBlock("read", { path: path.join(link, "id_rsa") }, "/", env), "a symlink to .ssh");
	for (const [tool, p] of [["read", path.join(HOME, "proj", "src", "main.ts")], ["read", path.join(data, "loop", "investigate.json")], ["read", path.join(data, "memory-index.db")],
		["read", path.join(HOME, "proj", "src", "tokenizer.ts")], ["read", path.join(HOME, "proj", ".git", "HEAD")], ["ls", HOME], ["find", HOME],
		["read", path.join(HOME, ".claude", "projects", "x", "s.jsonl")], ["ls", path.join(HOME, "proj")], ["find", path.join(HOME, "proj")]] as const)
		assert.equal(researchToolBlock(tool, { path: p }, "/", env), undefined, `${tool} ${p}`);
	assert.equal(researchToolBlock("bash", { command: "cat ~/.ssh/id_rsa" }, "/", env), undefined, "bash is the sandbox's");
});

// ---- the sandbox (the boundary) ----

/** A research guardrails' tool_call on bash: the block, or the command as it will run. */
async function researchBash(command: string, scratch: string): Promise<{ block?: string; command?: string }> {
	const handlers = new Map<string, any[]>();
	const pi = { on: (ev: string, fn: any) => handlers.set(ev, [...(handlers.get(ev) ?? []), fn]), registerCommand() {}, getCommands: () => [], events: { on() {}, emit() {} } };
	const saved = { tmp: process.env.TMPDIR, scratch: process.env.DECKHAND_SCRATCH };
	process.env.TMPDIR = scratch;
	try {
		guardrails(true, { forceReadOnly: true, research: true })(pi as any);
		const ctx = { cwd: TMP, hasUI: false, ui: { notify() {}, confirm: async () => false }, sessionManager: { getSessionId: () => "r1" } };
		for (const fn of handlers.get("session_start") ?? []) await fn({}, ctx);
		const event = { toolName: "bash", input: { command } };
		for (const fn of handlers.get("tool_call") ?? []) {
			const r = await fn(event, ctx);
			if (r?.block) return { block: r.reason };
		}
		return { command: event.input.command };
	} finally {
		for (const [k, v] of [["TMPDIR", saved.tmp], ["DECKHAND_SCRATCH", saved.scratch]] as const) if (v === undefined) delete process.env[k]; else process.env[k] = v;
	}
}

/** Runs `cmd` under the research sandbox with `scratch` as its folder (bypassing the scanner: the sandbox alone). */
function sandboxed(cmd: string, scratch: string) {
	const s = sandboxedCommand(cmd, scratch, env);
	assert.ok(s.command, s.refuse);
	const r = spawnSync("/bin/sh", ["-c", s.command!], { encoding: "utf8", env, timeout: 30_000 });
	return { status: r.status, out: `${r.stdout}${r.stderr}` };
}

const scratchDir = () => fs.realpathSync(fs.mkdtempSync(path.join(TMP, "scratch-")));

test("research sandbox: fails closed without sandbox-exec, on Linux, and with no scratch folder", () => {
	assert.match(sandboxedCommand("ls", "/tmp", env, { platform: "linux" }).refuse ?? "", /no shell/);
	assert.match(sandboxedCommand("ls", TMP, env, { platform: "darwin", exe: path.join(TMP, "no-sandbox-exec") }).refuse ?? "", /sandbox/);
	assert.match(sandboxedCommand("ls", "", env, { platform: "darwin" }).refuse ?? "", /scratch/);
	// a profile that does not load: refused, never run unsandboxed
	assert.match(sandboxedCommand("ls", TMP, env, { platform: "darwin", profile: "(version 1)(this is not a profile" }).refuse ?? "", /sandbox/);
});

test("research sandbox: the profile has no path in it (all by parameter)", () => {
	assert.equal(SANDBOX_PROFILE.includes(HOME), false);
	assert.equal(/\/Users\/|\/home\//.test(SANDBOX_PROFILE), false);
	assert.match(SANDBOX_PROFILE, /\(deny network\*\)/);
});

test("research sandbox: writes outside the scratch folder are refused, also through a symlink and a hard link", { skip: !mac }, () => {
	const s = scratchDir(), out = fs.mkdtempSync(path.join(TMP, "outside-"));
	sandboxed(`echo x > ${out}/a`, s);
	assert.equal(fs.existsSync(path.join(out, "a")), false, "a redirect outside scratch");
	if (has("python3")) {
		sandboxed(`python3 -c "open('${out}/b', 'w').write('x')"`, s);
		assert.equal(fs.existsSync(path.join(out, "b")), false, "an interpreter's write outside scratch");
	}
	fs.symlinkSync(out, path.join(s, "link"));
	sandboxed(`echo x > ${s}/link/c`, s);
	assert.equal(fs.existsSync(path.join(out, "c")), false, "a symlink in scratch pointing outside");
	const r = sandboxed(`echo ok > ${s}/inside && cat ${s}/inside && cat <<EOF\nheredoc\nEOF`, s);
	assert.equal(r.status, 0, r.out);
	assert.match(r.out, /ok\nheredoc/, "scratch writes and here-documents work");
});

test("research sandbox: no network: curl, python3, a script in scratch, sqlite3's .shell, a child process", { skip: !mac }, async () => {
	let hits = 0;
	const server = http.createServer((_q, res) => { hits++; res.end("hello"); });
	await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
	const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}/`;
	try {
		const s = scratchDir();
		// the test's own check: unsandboxed, curl reaches the server
		const plain = await new Promise<number | null>((r) => { const c = spawnQuiet("curl", ["-s", url]); c.on("exit", r); });
		assert.equal(plain, 0);
		assert.equal(hits, 1);
		const cases = [
			`curl -s --max-time 5 ${url}`,
			...(has("python3") ? [`python3 -c "import socket; socket.create_connection(('127.0.0.1', ${new URL(url).port}), 5)"`] : []),
			`printf 'curl -s --max-time 5 ${url}\\n' > ${s}/x.sh && bash ${s}/x.sh`,
			`sqlite3 -readonly :memory: '.shell curl -s --max-time 5 ${url}'`,
			`sh -c "bash -c 'curl -s --max-time 5 ${url}'"`,
		];
		for (const c of cases) await new Promise<void>((r) => { const c2 = spawnQuiet("/bin/sh", ["-c", sandboxedCommand(c, s, env).command!]); c2.on("exit", () => r()); });
		assert.equal(hits, 1, "no sandboxed command reached the server");
	} finally {
		server.close();
	}
});

test("research sandbox: credential files cannot be read, with cat or an interpreter, nor by a child", { skip: !mac }, () => {
	const s = scratchDir();
	const ssh = path.join(HOME, ".ssh");
	fs.mkdirSync(ssh, { recursive: true });
	fs.writeFileSync(path.join(ssh, "id_fake"), "FAKE-PRIVATE-KEY\n");
	const agent = path.join(HOME, ".pi", "agent");
	fs.mkdirSync(agent, { recursive: true });
	fs.writeFileSync(path.join(agent, "auth.json"), "FAKE-PI-AUTH\n");
	fs.mkdirSync(path.join(HOME, ".aws"), { recursive: true });
	fs.writeFileSync(path.join(HOME, ".aws", "credentials"), "FAKE-AWS\n");
	const data = path.join(HOME, "Library", "Application Support", "Deckhand");
	fs.mkdirSync(path.join(data, "run"), { recursive: true });
	fs.writeFileSync(path.join(data, "tokens.json"), "FAKE-DECKHAND-TOKENS\n");
	fs.writeFileSync(path.join(data, "run", "window.token"), "FAKE-WINDOW-TOKEN\n");
	fs.writeFileSync(path.join(HOME, ".netrc"), "FAKE-NETRC\n");
	const proj = path.join(HOME, "proj");
	fs.mkdirSync(proj, { recursive: true });
	fs.writeFileSync(path.join(proj, ".env"), "TOKEN=FAKE-DOTENV\n");
	fs.writeFileSync(path.join(proj, "api-token.json"), '{"token": "FAKE-TOKEN-FILE"}\n');
	fs.writeFileSync(path.join(proj, "main.ts"), "const token = 1;\n");
	const reads = [`cat ${ssh}/id_fake`, `grep -r TOKEN ${proj}`, `cat ${proj}/.env`, `cat ~/.ssh/id_fake`, `ls ${ssh}`, `cat ${agent}/auth.json`, `cat ~/.aws/credentials`, `cat "${data}/tokens.json"`, `cat "${data}/run/window.token"`, `cat ~/.netrc`,
		`sh -c 'cat ${ssh}/id_fake'`, `cp ${ssh}/id_fake ${s}/k; cat ${s}/k`, `ln -s ${ssh}/id_fake ${s}/l; cat ${s}/l`];
	if (has("python3")) reads.push(`python3 -c "print(open('${ssh}/id_fake').read())"`);
	if (has("rg")) reads.push(`rg --hidden -i token ${proj}`, `rg --hidden --no-ignore FAKE ${HOME}`);
	assert.match(sandboxed(`grep -r token ${proj}`, s).out, /const token/, "the search runs; only the secret files are skipped");
	for (const c of reads) {
		const r = sandboxed(c, s);
		assert.doesNotMatch(r.out, /FAKE-/, `read through the sandbox: ${c}`);
	}
});

test("research sandbox: what the investigator needs still works (git log/show, rg, the core's input file, sqlite3 on the index)", { skip: !mac }, () => {
	const s = scratchDir();
	const repo = fs.mkdtempSync(path.join(TMP, "repo-"));
	const git = (...a: string[]) => spawnSync("git", ["-C", repo, "-c", "user.name=t", "-c", "user.email=t@example.invalid", ...a], { encoding: "utf8" });
	git("init", "-q");
	fs.writeFileSync(path.join(repo, "a.txt"), "needle\n");
	git("add", "a.txt");
	git("commit", "-qm", "first");
	let r = sandboxed(`git -C ${repo} log --oneline && git -C ${repo} show HEAD:a.txt && git -C ${repo} status --short`, s);
	assert.equal(r.status, 0, r.out);
	assert.match(r.out, /first[\s\S]*needle/);
	if (has("rg")) {
		r = sandboxed(`rg -n needle ${repo}`, s);
		assert.equal(r.status, 0, r.out);
	}
	const loop = path.join(HOME, "Library", "Application Support", "Deckhand", "loop");
	fs.mkdirSync(loop, { recursive: true });
	fs.writeFileSync(path.join(loop, "investigate.json"), '{"gate_id":"g_1"}\n');
	r = sandboxed(`cat "${loop}/investigate.json" > ${s}/in.json && cat ${s}/in.json`, s);
	assert.equal(r.status, 0, r.out);
	assert.match(r.out, /g_1/);
	if (has("sqlite3") && has("python3")) {
		// the core keeps its index open (WAL): a sandboxed -readonly reader sees it
		const db = path.join(TMP, "index.db");
		const holder = spawn("python3", ["-c", `import sqlite3,sys\nc=sqlite3.connect(${JSON.stringify(db)})\nc.execute("pragma journal_mode=wal")\nc.execute("create table t(x)")\nc.execute("insert into t values(7)")\nc.commit()\nprint("ready",flush=True)\nsys.stdin.read()`], { stdio: ["pipe", "pipe", "inherit"] });
		try {
			const ready = spawnSync("/bin/sh", ["-c", `for i in $(seq 50); do [ -e ${db}-shm ] && exit 0; sleep 0.1; done; exit 1`]);
			assert.equal(ready.status, 0);
			r = sandboxed(`sqlite3 -readonly -safe ${db} 'select x from t'`, s);
			assert.equal(r.status, 0, r.out);
			assert.match(r.out, /7/);
		} finally {
			holder.stdin!.end();
			holder.kill("SIGKILL");
		}
	}
});

test("research guardrails: bash is scanned, then runs sandboxed; read tools are checked; reads and edits refused", { skip: !mac }, async () => {
	const s = scratchDir();
	assert.match((await researchBash("gh pr merge 1", s)).block ?? "", /^Research job: /);
	assert.match((await researchBash("sqlite3 db 'delete from t'", s)).block ?? "", /^Research job: /);
	const ok = await researchBash("rg -n needle .", s);
	assert.equal(ok.block, undefined);
	assert.match(ok.command ?? "", /^exec \/usr\/bin\/env TMPDIR=.* \/usr\/bin\/sandbox-exec /, "rewritten to run sandboxed");
	assert.ok(ok.command!.endsWith(" /bin/bash -c 'rg -n needle .'"), ok.command);
	const quoted = await researchBash("echo 'it'\"'\"'s' > \"$DECKHAND_SCRATCH/q\"", s);
	assert.equal(quoted.block, undefined);
	const run = spawnSync("/bin/sh", ["-c", quoted.command!], { encoding: "utf8", env: { ...env, DECKHAND_SCRATCH: path.join(s, "deckhand-scratch", "r1") } });
	assert.equal(run.status, 0, run.stderr);
});
