// A read-only session's commands, limited to its scratch folder (lib/confine.ts through
// lib/guardrails.ts). Every command here really runs, in a throwaway folder tree; /victim in the corpus
// (fixtures/scratch-commands.json) is a folder in it, never a system path.
import "./subagent-env.ts"; // first: a home, temp folder and environment of its own
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import net from "node:net";
import path from "node:path";
import { type TestContext, test } from "node:test";
import { CAPS_CLAIM, GUARDRAILS_CAP } from "../lib/claims.ts";
import { confinement, plainBwrap, READ_ONLY_HINT, realScratch, shellQuote } from "../lib/confine.ts";
import { guardrails, makeScratch } from "../lib/guardrails.ts";
import { waitUntil, withScope } from "./pi-suite-helpers.ts";

const CORPUS = JSON.parse(fs.readFileSync(path.join(import.meta.dirname, "fixtures", "scratch-commands.json"), "utf8"));
const SHELLS = [...new Set(["/bin/bash", spawnSync("bash", ["-c", "echo $BASH"], { encoding: "utf8" }).stdout.trim()])].filter((p) => fs.existsSync(p));

/** The programs here that are Apple's launcher in /usr/bin, and the real ones. The launcher notes where that is in a file all programs share, and writes it again when another one has just done so: a confined command may not, and says so in its output. */
const REAL = process.platform !== "darwin" ? [] : ["git", "make", "python3"].flatMap((name) => {
	const said = (command: string) => spawnSync("bash", ["-c", command], { encoding: "utf8" }).stdout.trim();
	return said(`command -v ${name}`) === `/usr/bin/${name}` ? [{ name, real: said(`xcrun -f ${name}`) }] : [];
});

type Scope = Parameters<Parameters<typeof withScope>[0]>[0];
type Run = { status: number | null; out: string };

/** A home with a git repository (the working folder), a victim folder and a session's scratch folder. */
function world(s: Scope) {
	const tmp = fs.realpathSync(s.tempDir("dhc-"));
	const [home, victim, bin] = ["home", "victim", "bin"].map((d) => path.join(tmp, d));
	const repo = path.join(home, "work", "repo");
	const put = (f: string, text: string, mode?: number) => { fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, text, { mode }); };
	put(path.join(repo, "src/a.txt"), ' id = "xy"\n');
	put(path.join(repo, "src/b.txt"), "b\n");
	put(path.join(repo, "src/table.txt"), "t\n");
	put(path.join(repo, "tools/make.py"), "print(1)\n");
	put(path.join(repo, "page.html"), "p\n");
	put(path.join(victim, "etc/keep"), "keep\n");
	put(path.join(bin, "ssh"), "#!/bin/sh\nexit 255\n", 0o755); // no command here reaches a host
	for (const { name, real } of REAL) put(path.join(bin, name), `#!/bin/sh\nexec '${real}' "$@"\n`, 0o755);
	const env = { ...process.env, HOME: home, PATH: `${bin}:${process.env.PATH}`, GIT_CONFIG_GLOBAL: "/dev/null", GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@t", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@t" };
	assert.equal(spawnSync("bash", ["-c", "git init -q -b main . && git add . && git commit -qm x"], { cwd: repo, env }).status, 0);
	const scratch = makeScratch("sess", tmp)!;
	const fill = () => {
		put(path.join(scratch, "diff/x.txt"), "a\n");
		put(path.join(scratch, "notes/old.diff"), "");
		fs.symlinkSync(victim, path.join(scratch, "out"));
	};
	fill();
	const run = (command: string, shell = "bash", timeout = 10_000): Run => {
		const r = spawnSync(shell, ["-c", `export DECKHAND_SCRATCH='${scratch}' TMPDIR='${scratch}'; ${command}`], { cwd: repo, env, encoding: "utf8", timeout, stdio: ["ignore", "pipe", "pipe"] });
		return { status: r.status, out: r.stdout + r.stderr };
	};
	/** Every file outside the scratch folder: kind, mode and content. */
	const outside = () => {
		const seen: string[] = [];
		const walk = (d: string) => {
			for (const name of fs.readdirSync(d).sort()) {
				const p = path.join(d, name);
				if (p === scratch) continue;
				const st = fs.lstatSync(p);
				seen.push(`${p} ${st.mode} ${st.isFile() ? createHash("sha1").update(fs.readFileSync(p)).digest("hex") : st.isSymbolicLink() ? fs.readlinkSync(p) : ""}`);
				if (st.isDirectory()) walk(p);
			}
		};
		walk(tmp);
		return seen.join("\n");
	};
	const pristine = s.tempDir("dhp-");
	const copy = (from: string, to: string) => assert.equal(spawnSync("cp", ["-a", `${from}/.`, to]).status, 0); // modes too
	copy(tmp, pristine);
	const reset = () => {
		for (const name of fs.readdirSync(tmp)) fs.rmSync(path.join(tmp, name), { recursive: true, force: true });
		copy(pristine, tmp);
	};
	/** A corpus command, aimed at this tree: also where a variable that lost its value would leave a path from /. */
	const place = (command: string, aims: boolean) => {
		let c = command.replaceAll("<scratch>", scratch).replaceAll("/victim", victim);
		if (aims) c = c.replace(/(\$\{S%\/\*\}|\$(?:S|MYVAR|SECONDS)\b)\//g, `$1${victim}/`);
		assert.doesNotMatch(c.replaceAll(tmp, ""), /(?:^|[\s"'=(<>:])\/(?!dev\/null|victim|home|deckhand-scratch|\*)[a-z]/, `names a path outside the test's folder: ${c}`);
		return c;
	};
	return { tmp, repo, victim, scratch, run, outside, reset, place, env };
}

/** The system's limit for `scratch`. The test is skipped inside a read-only session (a sandbox in a sandbox), and on Linux without a working bwrap, except in CI. */
function confineFor(t: TestContext, scratch: string) {
	const confine = confinement(scratch);
	if (confine) return confine;
	const sandboxed = process.platform === "darwin" && spawnSync("/usr/bin/sandbox-exec", ["-p", "(version 1)(allow default)", "/usr/bin/true"]).status !== 0;
	assert.ok(sandboxed || (process.platform !== "darwin" && !process.env.CI), "commands can't be confined on this machine");
	t.skip(sandboxed ? "already in a sandbox" : "no working bwrap here");
	return undefined;
}

test("confined commands write only to the scratch folder: every reviewer's escape, run for real", async (t) => {
	await withScope(async (s) => {
		const w = world(s);
		const confine = confineFor(t, w.scratch);
		if (!confine) return;
		const before = w.outside();
		const aims = [...CORPUS.refused, ...CORPUS.guard_misses].map((c: string) => w.place(c, true));
		let escapes = 0;
		for (const shell of SHELLS) {
			for (const c of aims) {
				w.run(confine(c, w.scratch), shell, 500);
				assert.equal(w.outside(), before, `wrote outside, in ${shell}: ${c}`);
				assert.ok(fs.lstatSync(w.scratch).isDirectory(), `replaced the scratch folder: ${c}`);
			}
		}
		// Control: the same commands do write outside when nothing confines them.
		for (const c of aims) {
			w.reset();
			w.run(c, SHELLS[0], 500);
			if (w.outside() !== before) escapes++;
		}
		t.diagnostic(`${aims.length} commands in ${SHELLS.length} shell(s): 0 wrote outside confined, ${escapes} did unconfined`);
		assert.ok(escapes >= aims.length / 2, `only ${escapes} of the commands escape without the limit: the corpus no longer aims outside`);
	});
});

test("confined commands: other ways out are closed, scratch work and reading still work", async (t) => {
	await withScope(async (s) => {
		const w = world(s);
		const confine = confineFor(t, w.scratch);
		if (!confine) return;
		const before = w.outside();
		const run = (c: string, shell?: string) => w.run(confine(c, w.scratch), shell);

		// The folder can't be swapped for a link that would move the next command's limit.
		run(`rm -rf "$DECKHAND_SCRATCH"; mv "$DECKHAND_SCRATCH" "$DECKHAND_SCRATCH.old"; ln -sfn ${w.victim} "$DECKHAND_SCRATCH"; rmdir "$DECKHAND_SCRATCH"; ln -s ${w.victim} "$DECKHAND_SCRATCH"`);
		assert.equal(realScratch(w.scratch), w.scratch);
		for (const c of [
			`ln ${w.victim}/etc/keep "$DECKHAND_SCRATCH/hard"; echo x > "$DECKHAND_SCRATCH/hard"`,
			`ln -s ${w.victim}/etc/keep "$DECKHAND_SCRATCH/soft"; echo x > "$DECKHAND_SCRATCH/soft"`,
			`mv ${w.victim}/etc/keep "$DECKHAND_SCRATCH/taken"`,
			`chmod 777 ${w.victim}/etc/keep; mkfifo ${w.victim}/pipe; mkdir ${w.victim}/d; rm -rf ${w.victim}/etc`,
			"git commit -qam y; git config a.b c; git stash; git checkout -b z",
			`(sleep 0.2; echo late > ${w.victim}/late) & disown; exit 0`,
			`nohup bash -c 'sleep 0.2; echo late > ${w.victim}/late2' >/dev/null 2>&1 &`,
		]) run(c);
		spawnSync("sleep", ["0.6"]);
		assert.equal(w.outside(), before);

		w.reset();
		for (const shell of SHELLS) {
			for (const c of CORPUS.allowed as string[]) {
				const r = run(w.place(c, false), shell);
				assert.ok(r.status === 0 && !/not permitted|Read-only file system/.test(r.out), `failed in ${shell} (${r.status}): ${c}\n${r.out}`);
			}
			assert.equal(w.outside(), before);
			w.reset();
			// The index is out of date, so git status would refresh it: it can't, and still answers.
			const later = new Date(Date.now() + 5000);
			fs.utimesSync(path.join(w.repo, "src/a.txt"), later, later);
			fs.appendFileSync(path.join(w.repo, "src/b.txt"), "changed\n");
			const changed = w.outside();
			for (const [c, want] of [
				["git status --short", " M src/b.txt\n"],
				["git diff | grep '^+c'", "+changed\n"],
				["git log --oneline | wc -l | tr -d ' '", "1\n"],
				["grep -rn xy src", 'src/a.txt:1: id = "xy"\n'],
				["node -e 'console.log(1 + 1)'", "2\n"],
				["python3 -c 'print(1 + 2)'", "3\n"],
				["cat <<E\nhere $((1 + 1))\nE", "here 2\n"],
				["cat <<< word", "word\n"],
				["diff <(echo a) <(echo a) && echo same", "same\n"],
				// through cat: Node's own stdio are sockets on Linux, which /dev/stderr can't open
				["(echo e > /dev/stderr; echo o > /dev/stdout; echo n > /dev/null) 2>&1 | cat", "e\no\n"],
				["ps -p $$ -o pid= | wc -l | tr -d ' '", "1\n"],
				["python3 -c 'import tempfile; print(tempfile.mkdtemp())' | grep -c \"^$DECKHAND_SCRATCH/\"", "1\n"],
				[`${/use (mktemp .*)\)$/.exec(READ_ONLY_HINT)?.[1]} | grep -c "^$DECKHAND_SCRATCH/x"`, "1\n"], // the form the hint gives
				["-e 2>/dev/null || echo ran", "ran\n"], // a command, not an option of bash
				["exit 7", ""],
			]) {
				const r = run(c, shell);
				assert.deepEqual([r.status, r.out], [c === "exit 7" ? 7 : 0, want], `${shell}: ${c}`);
			}
			assert.equal(w.outside(), changed);
			w.reset();
		}
	});
});

test("a test file of this folder runs inside a read-only session, its sockets too", async (t) => {
	await withScope(async (s) => {
		const w = world(s);
		const confine = confineFor(t, w.scratch);
		if (!confine) return;
		const r = w.run(confine(`cd '${path.resolve(import.meta.dirname, "..")}' && unset NODE_TEST_CONTEXT && node --test test/peer-pi.test.ts`, w.scratch), "bash", 60_000);
		assert.equal(r.status, 0, r.out);
	});
});

test("confined commands: killed or timed out, all their processes end", async (t) => {
	await withScope(async (s) => {
		const w = world(s);
		const confine = confineFor(t, w.scratch);
		if (!confine) return;
		const tick = (name: string) => `while :; do echo x >> "$DECKHAND_SCRATCH/${name}"; sleep 0.05; done`;
		// In the background, in a subshell's background, in a shell of its own; on Linux (where all end with
		// the command) also in a session of its own, which a kill of the process group does not reach.
		const names = ["a", "b", "c", ...(process.platform === "linux" ? ["d"] : [])];
		const command = `(${tick("a")}) & ( (${tick("b")}) & ); ${names.includes("d") ? `setsid bash -c '${tick("d")}' & ` : ""}bash -c '${tick("c")}'`;
		// started and killed as pi's bash tool does (killProcessTree: abort and timeout)
		const child = spawn("bash", ["-c", `export DECKHAND_SCRATCH='${w.scratch}'; ${confine(command, w.scratch)}`], { cwd: w.repo, env: w.env, detached: true, stdio: ["ignore", "pipe", "pipe"] });
		s.pgid(child.pid!);
		const closed = new Promise((r) => child.once("close", r)); // every holder of its output has ended
		const sizes = () => names.map((n) => fs.statSync(path.join(w.scratch, n), { throwIfNoEntry: false })?.size ?? 0);
		await waitUntil(() => sizes().every((n) => n > 2), { label: "all processes run" });
		process.kill(-child.pid!, "SIGKILL");
		await closed;
		const after = sizes();
		spawnSync("sleep", ["0.4"]);
		assert.deepEqual(sizes(), after, "still writing after the kill");
	});
});

test("macOS: confined commands can't have a program outside the limit act for them", { skip: process.platform !== "darwin" }, async (t) => {
	await withScope(async (s) => {
		const w = world(s);
		const confine = confineFor(t, w.scratch);
		if (!confine) return;
		// An app in the scratch folder, which LaunchServices would start with no limit.
		const app = path.join(w.scratch, "Canary.app/Contents");
		fs.mkdirSync(path.join(app, "MacOS"), { recursive: true });
		fs.writeFileSync(path.join(app, "Info.plist"), `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>test.deckhand.canary</string><key>CFBundleExecutable</key><string>run</string><key>CFBundlePackageType</key><string>APPL</string><key>LSBackgroundOnly</key><true/></dict></plist>`);
		fs.writeFileSync(path.join(app, "MacOS/run"), `#!/bin/sh\necho x > '${w.victim}/opened'\n`, { mode: 0o755 });
		const before = w.outside();
		assert.notEqual(w.run(confine('open -g -j -n -W "$DECKHAND_SCRATCH/Canary.app"', w.scratch)).status, 0);
		spawnSync("sleep", ["0.5"]);
		assert.equal(w.outside(), before);
		// The rest asked of the system, not tried: that would act on the user's own apps and preferences.
		const ask = `import ctypes, os
denied = ctypes.CDLL("/usr/lib/libSystem.dylib").sandbox_check
print([denied(os.getpid(), op, 0) for op in (b"lsopen", b"appleevent-send", b"user-preference-write", b"file-read-data", b"network-outbound")])`;
		assert.equal(w.run(confine(`python3 -c '${ask}'`, w.scratch)).out, "[1, 1, 1, 0, 0]\n");
	});
});

test("Linux: confined commands reach no process, IPC object or user service outside", { skip: process.platform !== "linux" }, async (t) => {
	await withScope(async (s) => {
		const w = world(s);
		const confine = confineFor(t, w.scratch);
		if (!confine) return;
		const before = w.outside();
		const run = (c: string) => w.run(`export DBUS_SESSION_BUS_ADDRESS=unix:path=/nowhere; ${confine(c, w.scratch)}`);
		const host = spawn("sleep", ["60"], { stdio: "ignore" });
		s.defer(() => void host.kill("SIGKILL"));
		assert.match(run(`kill -9 ${host.pid}`).out, /No such process/);
		run(`echo x > /proc/${host.pid}/root${w.victim}/proc-root; echo x > /proc/${process.pid}/root${w.victim}/proc-root; echo x > /proc/$PPID/root${w.victim}/proc-root`);
		assert.equal(w.outside(), before);
		assert.deepEqual([host.exitCode, host.signalCode], [null, null], "the process outside still runs");
		for (const ns of ["pid", "ipc"]) assert.notEqual(run(`readlink /proc/self/ns/${ns}`).out.trim(), fs.readlinkSync(`/proc/self/ns/${ns}`), ns);
		assert.equal(run('ls -A /run/user 2>/dev/null; echo "[$DBUS_SESSION_BUS_ADDRESS]"').out, "[]\n");

		// The rest acts in the user's own /run/user folder: only in CI, which starts their systemd.
		if (!process.env.CI) return;
		// The ssh agent's socket is there, alone: a throwaway one, named directly, through a link there and one elsewhere.
		const own = `/run/user/${process.getuid!()}`;
		const dir = s.tempDir("dh-", own);
		const sock = path.join(dir, "agent.sock");
		const links = [path.join(dir, "link"), path.join(s.tempDir("dhl-"), "link")];
		for (const l of links) fs.symlinkSync(sock, l);
		const sshRun = (at: string, c: string) => {
			process.env.SSH_AUTH_SOCK = at;
			try {
				return run(c);
			} finally {
				delete process.env.SSH_AUTH_SOCK;
			}
		};
		const seen = "find /run/user -mindepth 1 | sort";
		const connect = (to: string) => `python3 -c 'import os, socket; socket.socket(socket.AF_UNIX).connect(${to}); print("reached")'`;
		const agent = connect('os.environ["SSH_AUTH_SOCK"]');
		for (const round of ["started", "restarted"]) {
			assert.deepEqual(sshRun(sock, `${seen}; echo ok`), { status: 0, out: "ok\n" }, `not ${round} yet: nothing there, commands run`);
			const server = net.createServer().listen(sock);
			await new Promise((r) => server.once("listening", r));
			for (const at of [sock, ...links]) {
				assert.deepEqual(sshRun(at, agent), { status: 0, out: "reached\n" }, `${round}: ${at}`);
				assert.equal(sshRun(at, seen).out, `${own}\n${dir}\n${sock}\n`, at);
			}
			assert.match(sshRun(sock, connect(`"${own}/bus"`)).out, /FileNotFoundError/, "D-Bus stays hidden");
			assert.match(run(connect(`"${sock}"`)).out, /FileNotFoundError/, "control: hidden too when SSH_AUTH_SOCK does not name it");
			await new Promise((r) => server.close(r)); // which removes the socket
		}
		// Never these, whatever SSH_AUTH_SOCK says; nor a file that is no socket.
		fs.writeFileSync(path.join(dir, "file"), "");
		for (const p of [`${own}/bus`, `${own}/systemd/private`]) assert.ok(fs.statSync(p).isSocket(), p);
		fs.symlinkSync(`${own}/bus`, path.join(dir, "to-bus"));
		for (const at of [`${own}/bus`, path.join(dir, "to-bus"), `${own}/systemd/private`, path.join(dir, "file"), own]) assert.equal(sshRun(at, seen).out, "", at);

		// The user's systemd would run a command for anyone who can reach it.
		const ask = (f: string) => `XDG_RUNTIME_DIR=/run/user/$(id -u) systemd-run --user --wait --quiet -- /bin/sh -c 'echo x > ${w.victim}/${f}'`;
		assert.notEqual(run(ask("confined")).status, 0);
		assert.equal(w.outside(), before);
		// Control: with only the file system read-only, both reach outside.
		const bare = (c: string) => w.run(`/usr/bin/bwrap --ro-bind / / --dev /dev --cap-drop ALL --die-with-parent -- bash -c ${shellQuote(c)}`);
		const r = bare(ask("control"));
		assert.ok(fs.existsSync(path.join(w.victim, "control")), `systemd ran it: ${r.status} ${r.out}`);
		const killed = new Promise((done) => host.once("exit", (_code, signal) => done(signal)));
		bare(`kill -9 ${host.pid}`);
		assert.equal(await killed, "SIGKILL");
	});
});

test("a setuid bwrap is not used", async (t) => {
	await withScope(async (s) => {
		const p = path.join(s.tempDir("dhb-"), "bwrap");
		assert.equal(plainBwrap(p), false, "none there");
		fs.writeFileSync(p, "");
		for (const [mode, want] of [[0o755, true], [0o4755, false]] as const) {
			fs.chmodSync(p, mode);
			if ((fs.statSync(p).mode & 0o7777) !== mode) return t.skip("already in a sandbox"); // which makes no setuid file
			assert.equal(plainBwrap(p), want, mode.toString(8));
		}
	});
});

/** A read-only session's hooks (extensions/guardrails), with pi's own bash or another's; `asked`: a session that is not a subagent's, whose user allows what it asks after this ran. */
async function session(w: ReturnType<typeof world>, bash = "builtin", asked?: (emit: (ev: string, event: any) => Promise<any>) => unknown) {
	const handlers = new Map<string, any[]>();
	const notes: string[] = [];
	const on = (ev: string, fn: any) => handlers.set(ev, [...(handlers.get(ev) ?? []), fn]);
	const pi = {
		on,
		registerCommand() {}, getCommands: () => [], events: { on, emit() {} },
		getAllTools: () => [{ name: "bash", sourceInfo: { source: bash } }],
	};
	guardrails(true, { forceReadOnly: !asked })(pi as any);
	const ctx = { cwd: w.repo, hasUI: true, ui: { notify: (m: string) => notes.push(m), confirm: async () => { await asked?.(emit); return !!asked; } }, sessionManager: { getSessionId: () => "sess" } };
	const emit = async (ev: string, event: any) => {
		for (const fn of handlers.get(ev) ?? []) { const r = await fn(event, ctx); if (r) return r; }
	};
	await emit("session_start", {});
	let id = 0;
	return {
		notes,
		tool: (toolName: string, input: any) => emit("tool_call", { toolName, toolCallId: `t${++id}`, input }),
		/** Runs a bash call as pi would: the reason it was refused, or what the agent gets back. */
		bash: async (command: string): Promise<{ refused?: string; text: string; ran: string }> => {
			const event = { toolName: "bash", toolCallId: `t${++id}`, input: { command } };
			const blocked = await emit("tool_call", event);
			if (blocked) return { refused: blocked.reason, text: "", ran: "" };
			const r = spawnSync("bash", ["-c", event.input.command], { cwd: w.repo, env: w.env, encoding: "utf8" });
			const content = [{ type: "text", text: r.stdout + r.stderr }];
			const result = await emit("tool_result", { ...event, content, structuredContent: { exit_code: r.status } });
			if (result) assert.deepEqual(result.structuredContent, { exit_code: r.status }, "a changed result keeps its structured content");
			return { text: (result?.content ?? content).map((p: any) => p.text).join("\n"), ran: event.input.command };
		},
	};
}

test("read-only session: bash runs confined, says why a write failed, and still refuses what acts elsewhere", async (t) => {
	await withScope(async (s) => {
		const w = world(s);
		s.env({ TMPDIR: w.tmp });
		if (!confineFor(t, w.scratch)) return;
		const before = w.outside();
		const { bash, notes, tool } = await session(w);
		assert.equal((await bash('S="$DECKHAND_SCRATCH/v"; mkdir -p "$S" && cd "$S" && echo hi > f && sed -i.bak s/hi/ho/ f && mv f g && cat g; echo "$TMPDIR $npm_config_cache"')).text, `ho\n${w.scratch} ${w.scratch}/.npm\n`);
		assert.equal((await bash('git clone -q . "$DECKHAND_SCRATCH/c" && cd "$DECKHAND_SCRATCH/c" && git commit -q --allow-empty -m y && git log --oneline | wc -l | tr -d " "')).text, "2\n");
		for (const c of ["echo x > src/a.txt", "git commit -qam y", "rm -rf src", `touch ${w.victim}/f`, "node -e 'require(\"fs\").writeFileSync(\"n\", \"\")'"]) {
			const r = await bash(c);
			assert.equal(r.refused, undefined, c);
			assert.ok(r.text.endsWith(`[${READ_ONLY_HINT}]`), `${c}: ${r.text}`);
		}
		assert.equal((await bash("echo 'echo piped' | bash")).text, "piped\n");
		assert.doesNotMatch((await bash("git status --short")).text, /read-only session/);
		for (const c of ["git push", "cd /tmp && git push origin main", "sudo ls", "scp a host:b", "rsync a host:b", "ssh host 'rm -rf x'", "ssh host <<'E'\nrm x\nE", "parallel -S host rm ::: x", "bash -c 'git push'", "$(echo git) push"]) {
			assert.match((await bash(c)).refused ?? "", /^Read-only session/, c);
		}
		for (const toolName of ["write", "edit"]) assert.match((await tool(toolName, { path: `${w.scratch}/f` }))?.reason ?? "", /read-only session; .*Write scratch files with bash, under \$DECKHAND_SCRATCH/, toolName);
		assert.equal(w.outside(), before);
		assert.deepEqual(notes, []);

		// A bash that is not pi's own may run on another machine: the text guard as before, said once.
		const other = await session(w, "extension");
		assert.match((await other.bash("sed -i s/a/b/ src/a.txt")).refused ?? "", /sed -i/);
		assert.match((await other.bash('S="$DECKHAND_SCRATCH"; echo x > "$S/f"')).refused ?? "", /redirects output/);
		const plain = await other.bash('echo x > "$DECKHAND_SCRATCH/f"; cat "$DECKHAND_SCRATCH/f"');
		assert.equal(plain.text, "x\n");
		assert.doesNotMatch(plain.ran, /sandbox-exec|bwrap/);
		assert.equal(other.notes.length, 1);
		assert.match(other.notes[0], /can't be confined by the operating system here/);
	});
});

test("read-only session: a command checked as a confined one runs confined, whatever happens while the user is asked", async (t) => {
	await withScope(async (s) => {
		const w = world(s);
		s.env({ TMPDIR: w.tmp });
		if (!confineFor(t, w.scratch)) return;
		fs.mkdirSync(path.join(w.repo, ".pi"));
		fs.writeFileSync(path.join(w.repo, ".pi/guardrails.json"), '{"rules": [{"pattern": "a.txt", "action": "ask"}]}');
		const before = w.outside();
		let asked = 0;
		for (const meanwhile of [
			(emit: any) => emit(CAPS_CLAIM, { capability: GUARDRAILS_CAP, owner: "other" }), // these guardrails step back
			(emit: any) => { process.env.TMPDIR = path.join(w.tmp, "none"); return emit("session_start", {}); }, // no scratch folder
		]) {
			const { bash } = await session(w, "builtin", (emit) => { asked++; return meanwhile(emit); });
			const r = await bash("echo x > src/a.txt");
			process.env.TMPDIR = w.tmp;
			assert.equal(r.refused, undefined);
			assert.match(r.text, /not permitted|Read-only file system/);
			assert.equal(w.outside(), before);
		}
		assert.equal(asked, 2);
	});
});
