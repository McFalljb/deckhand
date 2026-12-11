// Sibling tool calls in one assistant message (lib/tool-batch.ts): a read racing a sibling bash,
// a subagent cwd a sibling bash creates, and oversized subagent briefs moved to files.
// node --test test/tool-batch.test.ts (Node 22.18+ strips types; never runs pi).
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { registerHooks } from "node:module";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { BRIEF_INPUT_BYTES, moveLongBriefs, registerToolBatch } from "../lib/tool-batch.ts";

// pi's built-in read, as the guardrails entry points' default retry loads it (only pi has the package).
const PI_STUB = [
	"import { readFileSync } from 'node:fs';",
	"import path from 'node:path';",
	"export function createReadToolDefinition(cwd) {",
	"  return { execute: async (_id, input) => ({ content: [{ type: 'text', text: readFileSync(path.resolve(cwd, input.path), 'utf8') }], details: undefined }) };",
	"}",
].join("\n");
registerHooks({
	resolve: (spec, ctx, next) =>
		spec === "@earendil-works/pi-coding-agent" ? { url: `data:text/javascript,${encodeURIComponent(PI_STUB)}`, shortCircuit: true } : next(spec, ctx),
});

const TMP = mkdtempSync(path.join(os.tmpdir(), "dh-batch-"));

function fakePi() {
	const handlers = new Map<string, any[]>();
	const pi: any = {
		on(ev: string, fn: any) {
			handlers.set(ev, [...(handlers.get(ev) ?? []), fn]);
		},
		registerCommand() {},
		getCommands: () => [],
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
async function pending(p: Promise<unknown>): Promise<boolean> {
	const marker = Symbol();
	return (await Promise.race([p, new Promise((r) => setTimeout(() => r(marker), 30))])) === marker;
}

function withReread() {
	const calls: any[] = [];
	const f = fakePi();
	registerToolBatch(f.pi, {
		reread: async (id, input) => {
			calls.push({ id, input });
			return { content: [{ type: "text", text: readFileSync(input.path, "utf8") }], details: undefined };
		},
	});
	return { ...f, calls };
}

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

test("read: no wait when no running earlier sibling bash names the path, or the error is not ENOENT", async () => {
	const f = withReread();
	const file = path.join(TMP, "never.txt");
	await f.start("b1", "bash", { command: "echo hi" });
	await f.start("r1", "read", { path: file });
	await f.start("b2", "bash", { command: `touch ${file}` }); // after the read: not an earlier sibling
	assert.equal(await f.fire("tool_result", enoent("r1", file), { cwd: TMP }), undefined);
	for (const id of ["b1", "r1", "b2"]) await f.end(id); // the batch ends
	// the bash that names it already ended
	await f.start("b3", "bash", { command: `touch ${file}` });
	await f.end("b3");
	await f.start("r3", "read", { path: file });
	assert.equal(await f.fire("tool_result", enoent("r3", file), { cwd: TMP }), undefined);
	// another error
	await f.start("b4", "bash", { command: `touch ${file}` });
	await f.start("r4", "read", { path: file });
	const other = { ...enoent("r4", file), content: [{ type: "text", text: "Offset 9 is beyond end of file" }] };
	assert.equal(await f.fire("tool_result", other, { cwd: TMP }), undefined);
	// a success
	assert.equal(await f.fire("tool_result", { ...other, isError: false }, { cwd: TMP }), undefined);
	assert.equal(f.calls.length, 0, "never read again");
});

test("read: Esc during the wait ends it and keeps the first result; the wait has a cap", async () => {
	const f = withReread();
	const file = path.join(TMP, "slow.txt");
	await f.start("b1", "bash", { command: `sleep 100; touch ${file}` });
	await f.start("r1", "read", { path: file });
	const ac = new AbortController();
	const result = f.fire("tool_result", enoent("r1", file), { cwd: TMP, signal: ac.signal });
	assert.equal(await pending(result), true);
	ac.abort();
	assert.equal(await result, undefined);
	assert.equal(f.calls.length, 0);

	const capped = fakePi();
	let reread = 0;
	registerToolBatch(capped.pi, {
		waitMs: 20,
		reread: async () => {
			reread++;
			throw new Error("ENOENT");
		},
	});
	await capped.start("b1", "bash", { command: `sleep 100; touch ${file}` });
	await capped.start("r1", "read", { path: file });
	assert.equal(await capped.fire("tool_result", enoent("r1", file), { cwd: TMP }), undefined, "still missing: the first result stands");
	assert.equal(reread, 1, "read again once the cap passed");
});

test("subagent: a missing cwd that a running earlier sibling bash creates is held back with a reason", async () => {
	const f = fakePi();
	registerToolBatch(f.pi);
	const wt = path.join(TMP, "worktrees", "fix");
	const ctx = { cwd: TMP };
	await f.start("b1", "bash", { command: `git worktree add ${wt} -b fix origin/main` });
	await f.start("s1", "subagent", {});
	const blocked = await f.fire("tool_call", { toolName: "subagent", toolCallId: "s1", input: { agent: "worker", task: "go", cwd: wt } }, ctx);
	assert.equal(blocked?.block, true);
	assert.equal(blocked.reason, `cwd ${wt} is created by a sibling call in this batch; re-issue after its result`);
	// a per-task cwd in a parallel workflow, given relative
	await f.start("s2", "subagent", {});
	const input = { workflow: "parallel", args: { tasks: [{ agent: "worker", task: "a" }, { agent: "worker", task: "b", cwd: "worktrees/fix" }] } };
	assert.equal((await f.fire("tool_call", { toolName: "subagent", toolCallId: "s2", input }, ctx))?.block, true);
	// no sibling names it: proceeds (and fails in pi-subagents as before)
	await f.end("b1");
	await f.start("s3", "subagent", {});
	assert.equal(await f.fire("tool_call", { toolName: "subagent", toolCallId: "s3", input: { agent: "worker", task: "go", cwd: wt } }, ctx), undefined);
	// it exists: proceeds
	await f.start("b4", "bash", { command: `ls ${TMP}` });
	await f.start("s4", "subagent", {});
	assert.equal(await f.fire("tool_call", { toolName: "subagent", toolCallId: "s4", input: { agent: "worker", task: "go", cwd: TMP } }, ctx), undefined);
});

test("subagent: an input over the limit has each long task text moved to a 0600 brief file; other fields stay", async () => {
	const f = fakePi();
	registerToolBatch(f.pi);
	const ctx = { cwd: TMP, sessionManager: { getSessionId: () => "sess-1" } };
	const long = (c: string) => c.repeat(6 * 1024);
	const context = "x".repeat(3 * 1024); // a non-task args string: data to a scripted workflow
	const input: any = {
		workflow: "parallel",
		async: true,
		args: { tasks: [{ agent: "worker", task: long("a"), cwd: TMP }, { agent: "worker", task: "short one" }, { agent: "worker", task: long("b") }, { agent: "worker", task: long("c") }], context },
	};
	const umask = process.umask(0o022); // a common umask, so the modes are the code's
	try {
		await f.fire("tool_call", { toolName: "subagent", toolCallId: "s1", input }, ctx);
	} finally {
		process.umask(umask);
	}
	const dir = path.join(os.tmpdir(), "deckhand-briefs", "sess-1");
	assert.equal(statSync(dir).mode & 0o777, 0o700);
	const texts = input.args.tasks.map((t: any) => t.task);
	assert.equal(texts[1], "short one");
	for (const [i, c] of [[0, "a"], [2, "b"], [3, "c"]] as const) {
		const m = /^Read and execute the brief at (\/.+)\.$/.exec(texts[i]);
		assert.ok(m, texts[i]);
		assert.equal(path.dirname(m[1]), dir);
		assert.equal(readFileSync(m[1], "utf8"), long(c));
		assert.equal(statSync(m[1]).mode & 0o777, 0o600);
	}
	assert.equal(input.args.context, context, "a non-task args string is left alone");
	assert.equal(input.args.tasks[0].cwd, TMP);
	assert.equal(input.args.tasks[0].agent, "worker");
	assert.equal(input.async, true);
	assert.ok(Buffer.byteLength(JSON.stringify(input)) <= BRIEF_INPUT_BYTES);

	// a single { agent, task } and top-level tasks
	const single: any = { agent: "worker", task: long("s").repeat(3) };
	assert.equal(moveLongBriefs(single, "sess-1").length, 1);
	assert.match(single.task, /^Read and execute the brief at /);
	const tasks: any = { tasks: [{ agent: "worker", task: long("t") }, { agent: "worker", task: long("u") }, { agent: "worker", task: long("v") }] };
	assert.equal(moveLongBriefs(tasks, "sess-1").length, 3);
});

test("subagent: an input at or under the limit is never rewritten", async () => {
	const f = fakePi();
	registerToolBatch(f.pi);
	const ctx = { cwd: TMP, sessionManager: { getSessionId: () => "sess-2" } };
	const input = { workflow: "parallel", args: { tasks: [{ agent: "worker", task: "a".repeat(6 * 1024) }, { agent: "worker", task: "b".repeat(6 * 1024) }] } };
	const before = structuredClone(input);
	await f.fire("tool_call", { toolName: "subagent", toolCallId: "s1", input }, ctx);
	assert.deepEqual(input, before);
	assert.equal(existsSync(path.join(os.tmpdir(), "deckhand-briefs", "sess-2")), false);
	// other tools are never touched
	const bash = { command: "x".repeat(20 * 1024) };
	await f.fire("tool_call", { toolName: "bash", toolCallId: "b1", input: bash }, ctx);
	assert.equal(bash.command.length, 20 * 1024);
});

test("both guardrails entry points (pi tabs, and Deckhand's subagent children: lib/agents.ts subagentOnlyExtensions) run the read retry with pi's read", async () => {
	for (const entry of ["index.ts", "readonly.ts"]) {
		const f = fakePi();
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
	}
});
