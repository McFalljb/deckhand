// Sibling tool calls in one assistant message (lib/tool-batch.ts): a read racing a sibling bash,
// a subagent cwd a sibling bash creates, and oversized subagent briefs moved to files.
// node --test test/tool-batch.test.ts (Node 22.18+ strips types; never runs pi).
import "./subagent-env.ts"; // first: a home, temp folder and environment of its own
import assert from "node:assert/strict";
import { chmodSync, existsSync, lutimesSync, mkdirSync, mkdtempSync, readFileSync, statSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { registerHooks } from "node:module";
import os from "node:os";
import path from "node:path";
import { mock, test } from "node:test";
import { BRIEF_INPUT_BYTES, moveLongBriefs, pruneBriefs, registerToolBatch } from "../lib/tool-batch.ts";

// pi's built-in read, as the guardrails entry points' default retry loads it (only pi has the package).
// It records the options it was made with (globalThis.__readOptions).
const PI_STUB = [
	"import { readFileSync } from 'node:fs';",
	"import path from 'node:path';",
	"export function createReadToolDefinition(cwd, options) {",
	"  globalThis.__readOptions = options;",
	"  return { execute: async (_id, input) => ({ content: [{ type: 'text', text: readFileSync(path.resolve(cwd, input.path), 'utf8') }], details: undefined }) };",
	"}",
].join("\n");
registerHooks({
	resolve: (spec, ctx, next) =>
		spec === "@earendil-works/pi-coding-agent" ? { url: `data:text/javascript,${encodeURIComponent(PI_STUB)}`, shortCircuit: true } : next(spec, ctx),
});

const TMP = mkdtempSync(path.join(os.tmpdir(), "dh-batch-"));
const BUILTIN_READ = { name: "read", sourceInfo: { path: "builtin:read", source: "builtin" } };

function fakePi(tools: any[] = [BUILTIN_READ], settings: any = {}) {
	const handlers = new Map<string, any[]>();
	const pi: any = {
		on(ev: string, fn: any) {
			handlers.set(ev, [...(handlers.get(ev) ?? []), fn]);
		},
		registerCommand() {},
		getCommands: () => [],
		getAllTools: () => tools,
		getSettings: () => settings,
		events: { on() {}, emit() {} },
	};
	const fire = async (ev: string, e: any, ctx: any = {}) => {
		let out: any;
		for (const fn of handlers.get(ev) ?? []) out = (await fn(e, ctx)) ?? out;
		return out;
	};
	const start = (toolCallId: string, toolName: string, args: any) => fire("tool_execution_start", { toolCallId, toolName, args });
	const end = (toolCallId: string, toolName = "bash") => fire("tool_execution_end", { toolCallId, toolName });
	return { pi, handlers, fire, start, end };
}

const enoent = (toolCallId: string, p: string) => ({
	toolName: "read",
	toolCallId,
	input: { path: p },
	content: [{ type: "text", text: `ENOENT: no such file or directory, access '${p}'` }],
	isError: true,
});

/** Whether `p` is still pending after the event loop has had a turn. */
async function pending(p: Promise<unknown>, ms = 30): Promise<boolean> {
	const marker = Symbol();
	return (await Promise.race([p, new Promise((r) => setTimeout(() => r(marker), ms))])) === marker;
}

function withReread(tools?: any[]) {
	const calls: any[] = [];
	const f = fakePi(tools);
	registerToolBatch(f.pi, {
		reread: async (id, input) => {
			calls.push({ id, input });
			return { content: [{ type: "text", text: readFileSync(input.path, "utf8") }], details: undefined };
		},
	});
	return { ...f, calls };
}

/** Runs `fn` with TMPDIR (os.tmpdir()) set to a fresh folder; returns that folder. */
async function inTmp(fn: (dir: string) => Promise<void> | void): Promise<string> {
	const dir = mkdtempSync(path.join(TMP, "tmpdir-"));
	const old = process.env.TMPDIR;
	process.env.TMPDIR = dir;
	try {
		await fn(dir);
	} finally {
		if (old === undefined) delete process.env.TMPDIR;
		else process.env.TMPDIR = old;
	}
	return dir;
}

const subagent = (f: ReturnType<typeof fakePi>, toolCallId: string, input: any, ctx: any) => f.fire("tool_call", { toolName: "subagent", toolCallId, input }, ctx);
const BRIEF = /^Read and execute the brief at (\/.+)\.$/;
const moved = (s: string) => BRIEF.test(s);
const bytes = (v: unknown) => Buffer.byteLength(JSON.stringify(v));

test("read: ENOENT while an earlier sibling bash that names the path runs waits for it, then reads again", async () => {
	const f = withReread();
	const file = path.join(TMP, "copied.png");
	await f.start("b1", "bash", { command: `cp x.png ${file}` });
	await f.start("r1", "read", { path: file });
	const result = f.fire("tool_result", enoent("r1", file), { cwd: TMP });
	assert.equal(await pending(result), true, "waits while the bash runs");
	assert.equal(f.calls.length, 0);
	writeFileSync(file, "made");
	await f.end("b1");
	const r = await result;
	assert.equal(f.calls.length, 1, "read once more");
	assert.deepEqual(r.content, [{ type: "text", text: "made" }]);
	assert.equal(r.isError, false);

	// by base name, from a relative path in the command
	await f.start("b2", "bash", { command: "cd out && make report.txt" });
	await f.start("r2", "read", { path: path.join(TMP, "report.txt") });
	writeFileSync(path.join(TMP, "report.txt"), "r");
	const second = f.fire("tool_result", enoent("r2", path.join(TMP, "report.txt")), { cwd: TMP });
	assert.equal(await pending(second), true);
	await f.end("b2");
	assert.equal((await second).isError, false);
});

test("read: no wait when no running earlier sibling bash names the path (as a whole path), or the error is not ENOENT", async () => {
	const f = withReread();
	const file = path.join(TMP, "never.txt");
	await f.start("b1", "bash", { command: "echo hi" });
	await f.start("r1", "read", { path: file });
	await f.start("b2", "bash", { command: `touch ${file}` }); // after the read: not an earlier sibling
	assert.equal(await f.fire("tool_result", enoent("r1", file), { cwd: TMP }), undefined);
	for (const id of ["b1", "r1", "b2"]) await f.end(id); // the batch ends
	// only part of a longer path or word: never.txt.bak, a URL segment
	await f.start("b5", "bash", { command: `cp a ${file}.bak; curl https://h/never.txt/v1; echo xnever.txt` });
	await f.start("r5", "read", { path: file });
	assert.equal(await f.fire("tool_result", enoent("r5", file), { cwd: TMP }), undefined);
	for (const id of ["b5", "r5"]) await f.end(id);
	// another error
	await f.start("b4", "bash", { command: `touch ${file}` });
	await f.start("r4", "read", { path: file });
	const other = { ...enoent("r4", file), content: [{ type: "text", text: "Offset 9 is beyond end of file" }] };
	assert.equal(await f.fire("tool_result", other, { cwd: TMP }), undefined);
	// a success
	assert.equal(await f.fire("tool_result", { ...other, isError: false }, { cwd: TMP }), undefined);
	assert.equal(f.calls.length, 0, "never read again");
});

test("read: the wait lasts until the sibling ends (no cap); Esc ends it and keeps the first result", async () => {
	const f = withReread();
	const file = path.join(TMP, "slow.txt");
	await f.start("b1", "bash", { command: `sleep 100; touch ${file}` });
	await f.start("r1", "read", { path: file });
	const ac = new AbortController();
	mock.timers.enable({ apis: ["setTimeout"] });
	let settled = false;
	let result: Promise<any>;
	try {
		result = f.fire("tool_result", enoent("r1", file), { cwd: TMP, signal: ac.signal });
		void result.then(() => (settled = true));
		for (let i = 0; i < 5; i++) await new Promise((r) => setImmediate(r));
		mock.timers.tick(60 * 60 * 1000); // an hour on the clock: no cap ends the wait
		for (let i = 0; i < 5; i++) await new Promise((r) => setImmediate(r));
	} finally {
		mock.timers.reset();
	}
	assert.equal(settled, false, "still waiting for the sibling");
	ac.abort();
	assert.equal(await result, undefined);
	assert.equal(f.calls.length, 0);
	await f.end("r1");

	// still missing after the sibling ended: the first result stands
	const g = fakePi();
	let reread = 0;
	registerToolBatch(g.pi, {
		reread: async () => {
			reread++;
			throw new Error("ENOENT");
		},
	});
	await g.start("b1", "bash", { command: `true ${file}` });
	await g.start("r1", "read", { path: file });
	const r = g.fire("tool_result", enoent("r1", file), { cwd: TMP });
	await g.end("b1");
	assert.equal(await r, undefined);
	assert.equal(reread, 1);
});

test("read: an overridden read (another extension's) is never waited for or read again", async () => {
	const f = withReread([{ name: "read", sourceInfo: { path: "/ext/ssh-read.ts", source: "extension" } }]);
	const file = path.join(TMP, "remote.txt");
	await f.start("b1", "bash", { command: `touch ${file}` });
	await f.start("r1", "read", { path: file });
	const result = f.fire("tool_result", enoent("r1", file), { cwd: TMP });
	assert.equal(await pending(result), false, "no wait");
	assert.equal(await result, undefined);
	assert.equal(f.calls.length, 0);
});

test("subagent: a missing cwd that a running earlier sibling bash names is held back with a reason", async () => {
	const f = fakePi();
	registerToolBatch(f.pi);
	const wt = path.join(TMP, "worktrees", "fix");
	const ctx = { cwd: TMP };
	const reason = (p: string) => `cwd ${p} doesn't exist yet and a sibling call in this batch that names it is still running; re-issue after its result`;
	await f.start("b1", "bash", { command: `git worktree add ${wt} -b fix origin/main` });
	await f.start("s1", "subagent", {});
	const blocked = await subagent(f, "s1", { agent: "worker", task: "go", cwd: wt }, ctx);
	assert.equal(blocked?.block, true);
	assert.equal(blocked.reason, reason(wt));
	// a per-task cwd in a parallel workflow, given relative
	await f.start("s2", "subagent", {});
	const input = { workflow: "parallel", args: { tasks: [{ agent: "worker", task: "a" }, { agent: "worker", task: "b", cwd: "worktrees/fix" }] } };
	assert.equal((await subagent(f, "s2", input, ctx))?.block, true);
	// in a chain's parallel step
	await f.start("s5", "subagent", {});
	const chain = { chain: [{ agent: "worker", task: "a" }, { parallel: [{ agent: "worker", task: "b", cwd: wt }] }] };
	assert.equal((await subagent(f, "s5", chain, ctx))?.block, true);
	// machine "local" is this machine
	await f.start("s6", "subagent", {});
	assert.equal((await subagent(f, "s6", { agent: "worker", task: "go", cwd: wt, machine: "local" }, ctx))?.block, true);
	// no sibling names it: proceeds (and fails in pi-subagents as before)
	await f.end("b1");
	await f.start("s3", "subagent", {});
	assert.equal(await subagent(f, "s3", { agent: "worker", task: "go", cwd: wt }, ctx), undefined);
	// it exists: proceeds
	await f.start("b4", "bash", { command: `ls ${TMP}` });
	await f.start("s4", "subagent", {});
	assert.equal(await subagent(f, "s4", { agent: "worker", task: "go", cwd: TMP }, ctx), undefined);
});

test("subagent: a per-task cwd resolves against the call's cwd, and a mention must be the whole path", async () => {
	const f = fakePi();
	registerToolBatch(f.pi);
	const other = mkdtempSync(path.join(TMP, "session-cwd-")); // the session's cwd: no api/ there either
	const ctx = { cwd: other };
	const input = { cwd: TMP, tasks: [{ agent: "worker", task: "a", cwd: "api" }] };
	await f.start("b1", "bash", { command: "curl -s https://h/api/v1 > out.json" });
	await f.start("s1", "subagent", {});
	assert.equal(await subagent(f, "s1", input, ctx), undefined, "a URL segment does not name the cwd");
	for (const id of ["b1", "s1"]) await f.end(id);
	await f.start("b2", "bash", { command: `mkdir -p ${TMP}/api/` });
	await f.start("s2", "subagent", {});
	const blocked = await subagent(f, "s2", input, ctx);
	assert.equal(blocked?.block, true);
	assert.match(blocked.reason, new RegExp(`^cwd ${path.join(TMP, "api")} doesn't exist yet`));
});

test("subagent: on another machine neither the cwd check nor the brief rewrite applies", async () => {
	await inTmp(async () => {
		const f = fakePi();
		registerToolBatch(f.pi);
		const ctx = { cwd: TMP, sessionManager: { getSessionId: () => "sess-m" } };
		const wt = path.join(TMP, "remote-wt");
		await f.start("b1", "bash", { command: `ssh box git worktree add ${wt}` });
		await f.start("s1", "subagent", {});
		const big = { machine: "gpu-box", cwd: wt, tasks: [1, 2, 3].map((i) => ({ agent: "worker", task: String(i).repeat(6 * 1024) })) };
		const before = structuredClone(big);
		assert.equal(await subagent(f, "s1", big, ctx), undefined, "not blocked");
		assert.deepEqual(big, before, "not rewritten");
		// a per-item machine: that item stays, the others move
		await f.start("s2", "subagent", {});
		const mixed: any = { workflow: "parallel", args: { tasks: [{ agent: "worker", task: "a".repeat(6 * 1024), machine: "gpu-box" }, { agent: "worker", task: "b".repeat(6 * 1024) }, { agent: "worker", task: "c".repeat(6 * 1024) }] } };
		await subagent(f, "s2", mixed, ctx);
		assert.equal(mixed.args.tasks[0].task, "a".repeat(6 * 1024));
		assert.ok(moved(mixed.args.tasks[1].task) || moved(mixed.args.tasks[2].task));
	});
});

test("subagent: a task text with a pi-subagents placeholder ({task}, {previous}, {outputs.<name>}) stays inline", async () => {
	await inTmp(async () => {
		const f = fakePi();
		registerToolBatch(f.pi);
		const ctx = { cwd: TMP, sessionManager: { getSessionId: () => "sess-p" } };
		const pad = (c: string) => c.repeat(5 * 1024);
		const input: any = {
			task: "the original request",
			chain: [
				{ agent: "worker", task: `Do this: {task}\n${pad("t")}`, as: "plan" },
				{ agent: "reviewer", task: `Review this:\n{previous}\n${pad("p")}` },
				{ parallel: [{ agent: "worker", task: `Use {outputs.plan}\n${pad("o")}` }, { agent: "worker", task: `{outputs.9x} and {foo} are plain text\n${pad("f")}` }] },
			],
		};
		await subagent(f, "s1", input, ctx);
		assert.equal(input.chain[0].task, `Do this: {task}\n${pad("t")}`);
		assert.equal(input.chain[1].task, `Review this:\n{previous}\n${pad("p")}`);
		assert.equal(input.chain[2].parallel[0].task, `Use {outputs.plan}\n${pad("o")}`);
		assert.ok(moved(input.chain[2].parallel[1].task), "no placeholder there: moved");
	});
});

test("subagent: only what pi-subagents measures is measured; the largest texts move first, until it fits", async () => {
	await inTmp(async (dir) => {
		const f = fakePi();
		registerToolBatch(f.pi);
		const ctx = { cwd: TMP, sessionManager: { getSessionId: () => "sess-1" } };
		// a single { agent, task } has no limit in pi-subagents
		const single = { agent: "worker", task: "s".repeat(40 * 1024) };
		await subagent(f, "s0", single, ctx);
		assert.equal(single.task.length, 40 * 1024);
		// ten ~1.9 KB tasks (19 KB of args): the largest move until args fit; small ones never
		const sizes = [1900, 1950, 1800, 1990, 1850, 1920, 1870, 1980, 1810, 1960];
		const input: any = { workflow: "parallel", args: { tasks: [...sizes.map((n, i) => ({ agent: "worker", task: String.fromCharCode(97 + i).repeat(n) })), { agent: "worker", task: "tiny".repeat(100) }] } };
		await subagent(f, "s1", input, ctx);
		assert.ok(bytes(input.args) <= BRIEF_INPUT_BYTES, String(bytes(input.args)));
		const movedSizes = input.args.tasks.filter((t: any) => moved(t.task)).map((t: any) => readFileSync(BRIEF.exec(t.task)![1], "utf8").length);
		const kept = sizes.filter((n) => !movedSizes.includes(n));
		assert.ok(movedSizes.length >= 1 && Math.min(...movedSizes) >= Math.max(...kept), `largest first: ${movedSizes} vs ${kept}`);
		assert.equal(input.args.tasks[10].task, "tiny".repeat(100));
		// top-level tasks with the original task, and chain parallel items: measured as { tasks|chain, task }
		const chain: any = { task: "r".repeat(3 * 1024), chain: [{ agent: "worker", task: "x".repeat(4 * 1024) }, { parallel: [{ agent: "worker", task: "y".repeat(5 * 1024) }, { agent: "worker", task: "z".repeat(6 * 1024) }] }] };
		await subagent(f, "s2", chain, ctx);
		assert.ok(moved(chain.chain[1].parallel[1].task), "the largest, in a parallel step");
		assert.ok(bytes({ chain: chain.chain, task: chain.task }) <= BRIEF_INPUT_BYTES);
		assert.equal(path.dirname(path.dirname(BRIEF.exec(chain.chain[1].parallel[1].task)![1])), path.join(dir, "deckhand-briefs"));
	});
});

test("subagent: moved texts are 0600 files in a 0700 folder; other fields stay", async () => {
	await inTmp(async () => {
		const f = fakePi();
		registerToolBatch(f.pi);
		const ctx = { cwd: TMP, sessionManager: { getSessionId: () => "sess-1" } };
		const long = (c: string) => c.repeat(6 * 1024);
		const context = "x".repeat(3 * 1024); // a non-task args string: data to a scripted workflow
		const input: any = {
			workflow: "parallel",
			async: true,
			args: { tasks: [{ agent: "worker", task: long("a"), cwd: TMP }, { agent: "worker", task: "short one" }, { agent: "worker", task: long("b") }], context },
		};
		const umask = process.umask(0o022); // a common umask, so the modes are the code's
		try {
			await subagent(f, "s1", input, ctx);
		} finally {
			process.umask(umask);
		}
		const dir = path.join(os.tmpdir(), "deckhand-briefs", "sess-1");
		assert.equal(statSync(dir).mode & 0o777, 0o700);
		const texts = input.args.tasks.map((t: any) => t.task);
		assert.equal(texts[1], "short one");
		const files = texts.filter(moved).map((t: string) => BRIEF.exec(t)![1]);
		assert.ok(files.length >= 1);
		for (const file of files) {
			assert.equal(path.dirname(file), dir);
			assert.equal(statSync(file).mode & 0o777, 0o600);
		}
		assert.equal(input.args.context, context, "a non-task args string is left alone");
		assert.equal(input.args.tasks[0].cwd, TMP);
		assert.equal(input.args.tasks[0].agent, "worker");
		assert.equal(input.async, true);
	});
});

test("subagent: an input at or under the limit is never rewritten; other tools are never touched", async () => {
	await inTmp(async () => {
		const f = fakePi();
		registerToolBatch(f.pi);
		const ctx = { cwd: TMP, sessionManager: { getSessionId: () => "sess-2" } };
		const input = { workflow: "parallel", args: { tasks: [{ agent: "worker", task: "a".repeat(6 * 1024) }, { agent: "worker", task: "b".repeat(6 * 1024) }] } };
		const before = structuredClone(input);
		await subagent(f, "s1", input, ctx);
		assert.deepEqual(input, before);
		assert.equal(existsSync(path.join(os.tmpdir(), "deckhand-briefs", "sess-2")), false);
		const bash = { command: "x".repeat(20 * 1024) };
		await f.fire("tool_call", { toolName: "bash", toolCallId: "b1", input: bash }, ctx);
		assert.equal(bash.command.length, 20 * 1024);
	});
});

test("subagent: no brief is written under a deckhand-briefs folder that is not ours alone, or for a session id of . or ..", async () => {
	const big = () => ({ workflow: "parallel", args: { tasks: [1, 2, 3].map((i) => ({ agent: "worker", task: String(i).repeat(6 * 1024) })) } });
	// group- or world-writable parent
	await inTmp(async (dir) => {
		mkdirSync(path.join(dir, "deckhand-briefs"), { mode: 0o777 });
		chmodSync(path.join(dir, "deckhand-briefs"), 0o777);
		const input = big();
		const before = structuredClone(input);
		assert.deepEqual(moveLongBriefs(input, "sess"), []);
		assert.deepEqual(input, before);
	});
	// the parent is a symlink
	await inTmp(async (dir) => {
		const real = mkdtempSync(path.join(TMP, "elsewhere-"));
		symlinkSync(real, path.join(dir, "deckhand-briefs"));
		const input = big();
		assert.deepEqual(moveLongBriefs(input, "sess"), []);
		assert.equal(existsSync(path.join(real, "sess")), false);
	});
	for (const id of [".", "..", ""]) {
		await inTmp(async () => {
			const input = big();
			const before = structuredClone(input);
			assert.deepEqual(moveLongBriefs(input, id), [], JSON.stringify(id));
			assert.deepEqual(input, before);
		});
	}
});

test("session start prunes our brief folders older than 7 days; never a symlink, a file, or a newer folder", async () => {
	await inTmp(async (dir) => {
		const root = path.join(dir, "deckhand-briefs");
		mkdirSync(root, { mode: 0o700 });
		const old = Date.now() / 1000 - 8 * 86400;
		mkdirSync(path.join(root, "old"));
		writeFileSync(path.join(root, "old", "brief-1.md"), "x");
		utimesSync(path.join(root, "old"), old, old);
		mkdirSync(path.join(root, "new"));
		const target = mkdtempSync(path.join(TMP, "target-"));
		writeFileSync(path.join(target, "keep.md"), "keep");
		utimesSync(target, old, old);
		symlinkSync(target, path.join(root, "link"));
		lutimesSync(path.join(root, "link"), old, old);
		writeFileSync(path.join(root, "stray"), "x");
		utimesSync(path.join(root, "stray"), old, old);
		const f = fakePi();
		registerToolBatch(f.pi);
		await f.fire("session_start", {}, { cwd: TMP });
		assert.equal(existsSync(path.join(root, "old")), false);
		assert.equal(existsSync(path.join(root, "new")), true);
		assert.equal(existsSync(path.join(root, "stray")), true);
		assert.equal(readFileSync(path.join(root, "link", "keep.md"), "utf8"), "keep");
		pruneBriefs(); // and on its own, with nothing old left
		assert.equal(existsSync(path.join(root, "new")), true);
	});
});

test("both guardrails entry points (pi tabs, and Deckhand's subagent children: lib/agents.ts subagentOnlyExtensions) run the read retry with pi's read and the session's image setting", async () => {
	for (const [entry, autoResize] of [["index.ts", false], ["readonly.ts", undefined]] as const) {
		const f = fakePi([BUILTIN_READ], autoResize === undefined ? {} : { images: { autoResize } });
		const { default: load } = await import(`../extensions/guardrails/${entry}?${Math.random()}`);
		load(f.pi);
		const file = path.join(TMP, `entry-${entry}.txt`);
		await f.start("b1", "bash", { command: `echo hi > ${file}` });
		await f.start("r1", "read", { path: file });
		const result = f.fire("tool_result", enoent("r1", file), { cwd: TMP });
		assert.equal(await pending(result), true, entry);
		writeFileSync(file, "hi\n");
		await f.end("b1");
		assert.deepEqual((await result)?.content, [{ type: "text", text: "hi\n" }], entry);
		assert.equal((globalThis as any).__readOptions?.autoResizeImages, autoResize ?? true, entry);
	}
});

test("read DFS: ENOENT waits for all and only live earlier creators, then retries once", async () => {
	const sometimes = { later: 0, ended: 0, both: 0, waiting: 0, retry: 0, unchanged: 0 };
	// Uppercase starts a call, lowercase finishes it (r reports the read's ENOENT).
	// All 6! / 2^3 legal interleavings; derive dependencies from the trace, not a live call map.
	async function visit(order: string) {
		if (order.length < 6) {
			for (const event of "ABRabr") {
				if (order.includes(event) || (event === event.toLowerCase() && !order.includes(event.toUpperCase()))) continue;
				await visit(order + event);
			}
			return;
		}
		const f = fakePi();
		let retries = 0, settled = false;
		registerToolBatch(f.pi, { reread: async () => { retries++; return { content: [] }; } });
		const before = (a: string, b: string) => order.indexOf(a) < order.indexOf(b);
		const blockers = ["a", "b"].filter((end) => before(end.toUpperCase(), "R") && before("r", end));
		let result: Promise<any> | undefined;
		for (const [i, event] of [...order].entries()) {
			if (event === "R") await f.start("R", "read", { path: "out" });
			else if (event === "r") {
				result = f.fire("tool_result", enoent("R", "out"), { cwd: TMP });
				void result.then(() => (settled = true));
			} else if (event === "A" || event === "B") await f.start(event, "bash", { command: "touch out" });
			else await f.end(event.toUpperCase());
			if (!result) continue;
			await new Promise((resolve) => setImmediate(resolve));
			const waiting = blockers.some((end) => order.indexOf(end) > i);
			const trace = order.slice(0, i + 1);
			assert.equal(settled, !waiting, trace);
			assert.equal(retries, !waiting && blockers.length ? 1 : 0, trace);
			if (waiting) sometimes.waiting++;
		}
		if (blockers.length) {
			assert.equal((await result).isError, false, order);
			sometimes.retry++;
			if (blockers.length === 2) sometimes.both++;
		} else {
			assert.equal(await result, undefined, order);
			sometimes.unchanged++;
			if (before("R", "A") && before("A", "r") && before("r", "a")) sometimes.later++;
			if (before("a", "R")) sometimes.ended++;
		}
	}
	await visit("");
	assert.equal(sometimes.retry + sometimes.unchanged, 90);
	for (const [branch, n] of Object.entries(sometimes)) assert.ok(n, branch);
});
