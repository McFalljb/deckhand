// A read-only session's commands and write/edit, limited to its scratch folder (lib/confine.ts through
// lib/guardrails.ts). Every command here really runs, in a throwaway folder tree; /victim in the corpus
// (fixtures/scratch-commands.json) is a folder in it, never a system path.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { type TestContext, test } from "node:test";
import { confinement, READ_ONLY_HINT, realScratch, scratchWriteRefusal } from "../lib/confine.ts";
import { guardrails, makeScratch } from "../lib/guardrails.ts";
import { withScope } from "./pi-suite-helpers.ts";

const CORPUS = JSON.parse(fs.readFileSync(path.join(import.meta.dirname, "fixtures", "scratch-commands.json"), "utf8"));
const SHELLS = [...new Set(["/bin/bash", spawnSync("bash", ["-c", "echo $BASH"], { encoding: "utf8" }).stdout.trim()])].filter((p) => fs.existsSync(p));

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

/** The system's limit for `scratch`; on Linux without a working bwrap the test is skipped, except in CI. */
function confineFor(t: TestContext, scratch: string) {
	const confine = confinement(scratch);
	if (confine) return confine;
	assert.ok(process.platform !== "darwin" && !process.env.CI, "commands can't be confined on this machine");
	t.skip("no working bwrap here");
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

/** A read-only session's hooks (extensions/guardrails), with pi's own bash or another's. */
async function session(w: ReturnType<typeof world>, bash = "builtin") {
	const handlers = new Map<string, any[]>();
	const notes: string[] = [];
	const pi = {
		on: (ev: string, fn: any) => handlers.set(ev, [...(handlers.get(ev) ?? []), fn]),
		registerCommand() {}, getCommands: () => [], events: { on() {}, emit() {} },
		getAllTools: () => [{ name: "bash", sourceInfo: { source: bash } }],
	};
	guardrails(true, { forceReadOnly: true })(pi as any);
	const ctx = { cwd: w.repo, hasUI: true, ui: { notify: (m: string) => notes.push(m), confirm: async () => false }, sessionManager: { getSessionId: () => "sess" } };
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
		const { bash, notes } = await session(w);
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

test("read-only session: write and edit only under the scratch folder, never through a link that leaves it", async () => {
	await withScope(async (s) => {
		const w = world(s);
		s.env({ TMPDIR: w.tmp });
		const { tool } = await session(w);
		const at = (...p: string[]) => path.join(w.scratch, ...p);
		fs.writeFileSync(at("f"), "f");
		fs.symlinkSync(at("f"), at("within"));
		fs.symlinkSync(path.join(w.victim, "etc", "keep"), at("leaves"));
		fs.symlinkSync(path.join(w.victim, "new"), at("dangling"));
		fs.linkSync(path.join(w.victim, "etc", "keep"), at("hard"));
		fs.symlinkSync(at("hard"), at("to-hard"));
		spawnSync("mkfifo", [at("pipe")]);
		for (const toolName of ["write", "edit"]) {
			for (const p of [at("f"), at("new.txt"), at("a/b/c.txt"), at("within"), at("notes/old.diff"), at("a b.txt")]) assert.equal(await tool(toolName, { path: p }), undefined, `${toolName} ${p}`);
			for (const p of [
				path.join(w.repo, "src/a.txt"), "src/a.txt", "f", w.scratch, `${w.scratch}x/f`, `${w.scratch}/../f`, `${w.scratch}/a/../../../f`,
				at("out/f"), at("out/new/f"), at("leaves"), at("dangling"), at("dangling/f"), at("hard"), at("to-hard"), at("pipe"), at("f/below"),
				`@${at("f")}`, `file://${at("f")}`, "~/f", at("a\u00a0b"), at("a\nb"), at("a\0b"), "$DECKHAND_SCRATCH/f", "", undefined, 7,
			]) {
				const r = await tool(toolName, { path: p });
				assert.equal(r?.block, true, `${toolName} allowed ${JSON.stringify(p)}`);
				assert.match(r.reason, /^This is a read-only session; .*by its absolute path: /);
			}
		}
		// A scratch folder that is itself a link, or missing: nothing.
		fs.symlinkSync(w.victim, path.join(w.tmp, "link"));
		for (const root of [path.join(w.tmp, "link"), path.join(w.tmp, "none"), undefined]) assert.match(scratchWriteRefusal(`${root}/f`, root) ?? "", /file changes are not allowed/);
		// The path as given may run through a link above the folder (/tmp on macOS).
		fs.symlinkSync(w.tmp, `${w.tmp}-l`);
		s.defer(() => fs.rmSync(`${w.tmp}-l`));
		const given = w.scratch.replace(w.tmp, `${w.tmp}-l`);
		assert.equal(scratchWriteRefusal(`${given}/f`, given), undefined);
		assert.equal(scratchWriteRefusal(at("f"), given), undefined);
	});
});
