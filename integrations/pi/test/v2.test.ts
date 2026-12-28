import "./subagent-env.ts";
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, truncateSync, writeFileSync } from "node:fs";
import path from "node:path";
import { test, type TestContext } from "node:test";
import { Broken, prompt, settle, TOKEN } from "./core/core.ts";
import { createFakePi, installPiStubs, waitUntil } from "./pi-suite-helpers.ts";
import { agentOf } from "../lib/core/agent.ts";
import { CAPS_CLAIM } from "../lib/claims.ts";
import { PANELS_EVENT, PANEL_ACTION_EVENT, RELOAD_COMMAND } from "../lib/protocol.ts";

installPiStubs();
const { default: load } = await import("../extensions/core/index.ts");
const entry = path.resolve(import.meta.dirname, "../extensions/core/index.ts");
const commands = ["help", "state.get", "agent.resume", "agent.report", "agent.start", "agent.send", "agent.reply", "agent.status", "agent.stop", "wait", "ask_user", "browser.screenshot", "app.screenshot", "panel.set", "panel.remove", "comment.take"];
function standIn(t: TestContext) {
	const server = new Broken(t), name = t.name;
	server.offers = commands;
	let task = 0;
	server.reply = (c) => {
		if (c.type === "comment.take") return { attachment: "att_1", text: "comments" };
		if (c.type === "agent.report") return {
			...(c.conversation.resumed !== undefined && { context: "Managed instructions" }),
			tasks: c.facts.filter((f) => f.fact === "task_began").map((f) => ({ name: f.task, task: `task_${++task}` })),
		};
		return {};
	};
	const heard = () => server.links.flatMap((link) => link.heard);
	const calls = (type: string) => heard().filter((it) => it.command?.type === type).map((it) => it.command);
	const facts = (kind: string) => calls("agent.report").flatMap((it) => it.facts).filter((it) => it.fact === kind);
	const place = { pid: process.pid, socket: server.path, token: TOKEN };
	const mount = async (options = {}, sessionId = "a", wrapBash = false) => {
		const f = createFakePi({ sessionId }), api = f.api("core", entry), typed: any[] = [];
		let active = ["bash", "read", "write", "edit"], hook;
		const all = api.getAllTools;
		api.getAllTools = () => [...all(), { name: "bash", sourceInfo: { source: "builtin" } }];
		api.getActiveTools = () => [...active];
		api.setActiveTools = (names: string[]) => { active = names; };
		if (!wrapBash) api.setBashSpawnHook = (fn) => { hook = fn; };
		api.sendUserMessage = (...args) => { typed.push(args); };
		const register = api.registerTool;
		api.registerTool = (tool) => { register(tool); if (!active.includes(tool.name)) active.push(tool.name); };
		f.ctx.model = { id: "gpt-5", provider: "openai" };
		load(api, { name, place, ...options });
		assert.equal(f.tools.size, 0);
		let closed = false;
		const shutdown = async () => { if (!closed) await f.fire("session_shutdown", { reason: "reload" }); closed = true; };
		t.after(async () => { await shutdown(); await agentOf(name)?.ends(0); });
		await f.fire("session_start");
		const tool = (name, args, id = "id") => f.tools.get(name)!.tool.execute(id, args, undefined, undefined, f.ctx);
		const begin = async () => {
			const result = await f.fire("resources_discover");
			await waitUntil(() => facts("now").length && server.link.heard[0]?.client.integration.tools.length);
			await settle();
			return result.find(Boolean);
		};
		return { ...f, api, typed, shutdown, tool, begin, hook };
	};
	return { server, mount, calls, facts, heard, place };
}

test("offer before registration, final winners after startup, per-generation shell identity and reload", async (t) => {
	const { server, mount, calls, heard } = standIn(t);
	const f = await mount();
	assert.deepEqual(server.link.heard[0].client.integration.tools, []);
	assert.equal(calls("agent.report").length, 0);
	server.says({ type: "call", call: 1, what: prompt(11) });
	f.tools.get("ask_user")!.file = "/other.ts";
	assert.equal(f.typed.length, 0);
	const pages = await f.begin();
	for (const skill of ["deckhand", "research", "simplify", "delegate", "adversarial-review", "worktree-discipline"]) {
		const dir = pages.skillPaths.find((p) => p.endsWith(`/${skill}`));
		assert.match(readFileSync(path.join(dir, "SKILL.md"), "utf8"), /^---/);
	}
	assert.deepEqual(pages.promptPaths.map((file) => path.basename(file)).sort(), ["delegate.md", "research.md", "review.md", "simplify.md"]);
	for (const file of pages.promptPaths) assert.match(readFileSync(file, "utf8"), /agent_start/);
	const final = server.link.heard[0].client.integration;
	assert.deepEqual(final.failed, ["ask_user"]);
	assert.deepEqual(final.tools, [...f.tools.keys()].filter((name) => name !== "ask_user"));
	assert.deepEqual(f.typed.map(([body]) => body), ["prompt 11"]);
	assert.equal(f.tools.has("bash_bg"), false);
	const env = f.hook({ env: { DECKHAND_TOKEN: "parent", DECKHAND_CONTROL_TOKEN: "control", PATH: "ok" } }).env;
	assert.deepEqual(env, { DECKHAND_TOKEN: TOKEN, DECKHAND_SOCKET: server.path, PATH: "ok" });
	const e = { prompt: "go", systemPrompt: "base", systemPromptOptions: { sections: {} } };
	await f.fire("before_agent_start", e);
	assert.match(e.systemPromptOptions.sections.deckhand_context, /Managed instructions/);
	assert.ok(e.systemPromptOptions.sections.gpt_rules);
	await f.fire("agent_end", { messages: [] });
	server.says({ type: "call", call: 2, what: { do: "reload" } });
	await waitUntil(() => f.typed.some(([body]) => body === `/${RELOAD_COMMAND}`));
	await f.shutdown();
	assert.throws(() => f.hook({ env: {} }), /ended/);
	await assert.rejects(f.tool("agent_stop", { agent: "agt_1" }), /not available/);
	const g = await mount();
	await g.begin();
	await waitUntil(() => heard().some((m) => m.type === "answer" && m.call === 2 && m.answer.end === "ok"));
	assert.equal(calls("agent.report").filter((c) => c.conversation.resumed !== undefined).length, 1);
	assert.match((await g.fire("before_agent_start", { systemPrompt: "base" })).find((r) => r?.systemPrompt).systemPrompt, /Managed instructions/);
});

for (const role of ["tab_agent", "atlas"]) test(`the Atlas skill follows the ${role} caller, not the launch profile`, async (t) => {
	const { server, mount } = standIn(t);
	if (role === "atlas") server.role = role;
	const f = await mount({ role: role === "atlas" ? "reviewer" : "atlas" });
	const pages = await f.begin();
	assert.equal(pages.skillPaths.some((p) => p.endsWith("/deckhand-atlas")), role === "atlas");
});

test("a second session_start starts a fresh conversation on the same wrapped shell", async (t) => {
	const { server, mount, calls, facts } = standIn(t), f = await mount({}, "first", true);
	await f.begin();
	const bash = f.tools.get("bash")!.tool;
	await f.fire("before_agent_start", { prompt: "old" });
	const input = (await f.fire("input", { source: "interactive", text: "old" }))[0];
	await f.fire("ui_prompt_start", { title: "still there?" });
	await f.fire("session_before_compact");
	server.says({ type: "news", news: [{ seq: 1, at: 1, quiet: true, news: { kind: "left_out", count: 9 } }] });
	await settle();
	const reply = server.reply;
	server.reply = (c) => c.conversation?.conversation === "conv_fork" && c.conversation.resumed ? { context: "Fork instructions" } : reply(c);
	f.ctx.sessionManager.getSessionId = () => "fork";
	f.branch.push({ type: "message" });
	await f.fire("session_start", { reason: "fork" });
	await f.fire("message_start", { message: { role: "user", content: input.text } });
	const next = await f.fire("before_agent_start", { prompt: "new", systemPrompt: "base" });
	const reports = calls("agent.report");
	assert.equal(reports.at(-1).conversation.conversation, "conv_fork");
	const start = reports.find((c) => c.conversation.conversation === "conv_fork" && c.conversation.resumed);
	assert.deepEqual(start.facts[0], { fact: "now", turn: false, running: [], dialogs: [] });
	assert.equal(facts("comments_taken").length, 0);
	assert.equal(next.some((r) => r?.message), false);
	assert.match(next.find((r) => r?.systemPrompt).systemPrompt, /Fork instructions/);
	server.says({ type: "call", call: 1, what: prompt(1) });
	await waitUntil(() => f.typed.length);
	assert.ok(f.api.getActiveTools().includes("bg_shell"));
	assert.equal(bash.spawnHook({ env: {} }).env.DECKHAND_TOKEN, TOKEN);
});

test("quit flushes the final turn while an earlier report is in flight", async (t) => {
	const { mount, facts } = standIn(t), f = await mount();
	await f.begin();
	await f.fire("before_agent_start", { prompt: "last" });
	// No socket turn between these events: the dialog report still awaits its answer.
	await f.fire("ui_prompt_start", { title: "question" });
	await f.fire("agent_end", { messages: [] });
	await f.fire("session_shutdown", { reason: "quit" });
	assert.equal(facts("dialog_opened").length, 1);
	assert.equal(facts("turn_ended").length, 1);
	assert.equal(agentOf(t.name), null);
});

test("native tools use catalogue arguments, comments wait for evidence, screenshots return pictures", async (t) => {
	const { server, mount, calls, facts } = standIn(t), f = await mount();
	await f.begin();
	await f.tool("agent_start", { harness: "pi", place: "tab", reason: "review" });
	await f.tool("agent_send", { agent: "agt_8", content: "go" });
	await f.tool("agent_reply", { mail: "mail_1", content: "yes" });
	await f.tool("agent_status", { agent: "agt_8", tail: 2 });
	await f.tool("agent_stop", { agent: "agt_8" });
	assert.deepEqual(calls("agent.start")[0].place, { kind: "tab", reason: "review" });
	assert.deepEqual(calls("agent.send")[0], { type: "agent.send", to: "agt_8", text: "go" });
	assert.deepEqual(calls("agent.reply")[0], { type: "agent.reply", mail: "mail_1", text: "yes" });
	assert.equal(calls("agent.status")[0].tail, 2);
	assert.equal(calls("agent.stop")[0].agent, "agt_8");
	await f.fire("input", { source: "interactive", text: "/review" });
	assert.equal(calls("comment.take").length, 0);
	const out = (await f.fire("input", { source: "interactive", text: "hey" }))[0];
	assert.equal(out.text, "hey\n\ncomments");
	await f.fire("message_start", { message: { role: "user", content: "hey" } });
	assert.equal(facts("comments_taken").length, 0);
	await f.fire("message_start", { message: { role: "user", content: out.text } });
	await waitUntil(() => facts("comments_taken").length === 1);
	const picture = { path: path.join(f.ctx.cwd, "test.png") };
	writeFileSync(picture.path, Buffer.from("89504e470d0a1a0a", "hex"));
	server.reply = (c) => c.type === "app.screenshot" ? { picture } : picture;
	for (const kind of ["app", "browser"]) {
		const result = await f.tool(`${kind}_screenshot`, { tabId: "tab_7", rect: "0,1,2,3" });
		assert.equal(result.content[1].mimeType, "image/png");
		assert.deepEqual(calls(`${kind}.screenshot`)[0], { type: `${kind}.screenshot`, tab: "tab_7", rect: { x: 0, y: 1, w: 2, h: 3 } });
	}
});

test("v2 peer sends pin the conversation, approvals and refusals reach Pi, and agent_start opens a project session", async (t) => {
	const { server, mount, calls } = standIn(t), f = await mount();
	await f.begin();
	const peer = { agent: "agt_8", conversation: "conv_work", text: "ship?", wake: true, expects_reply: true };
	server.reply = (c) => c.type === "agent.send" ? { mail: "mail_4", state: "awaiting_approval" }
		: c.type === "ask_user" ? { ask: "ask_2", chosen: ["Yes"] } : { agent: "agt_9", session: "ses_4" };
	assert.match((await f.tool("agent_send", peer)).content[0].text, /awaiting_approval/);
	assert.deepEqual(calls("agent.send")[0], { type: "agent.send", to: "agt_8", conversation: "conv_work", text: "ship?", wake: true, expects_reply: true });
	const ask = { question: "Release?", options: ["Yes", "No"], only_options: true };
	assert.match((await f.tool("ask_user", ask)).content[0].text, /"chosen":\["Yes"\]/);
	assert.deepEqual(calls("ask_user")[0].options, [{ label: "Yes" }, { label: "No" }]);
	server.refuse = (c) => c.type === "agent.send" ? { code: "stale", message: "Conversation changed." }
		: c.type === "ask_user" ? { code: "declined", message: "Not approved." } : undefined;
	await assert.rejects(f.tool("agent_send", peer), /Conversation changed\. Read it again/);
	await assert.rejects(f.tool("ask_user", ask), /Not approved\..*Go on without it/);
	assert.equal(calls("agent.send").length, 2);
	assert.equal(calls("ask_user").length, 2);
	const start = { harness: "pi", place: "session", project: "prj_3" };
	await assert.rejects(f.tool("agent_start", { ...start, session: "ses_2" }), /require a tab/);
	assert.match((await f.tool("agent_start", start)).content[0].text, /ses_4/);
	assert.deepEqual(calls("agent.start"), [{ type: "agent.start", harness: "pi", place: { kind: "session", project: "prj_3" } }]);
});

test("v2 memory SQL query and description, session open and session state keep jobs separate", async (t) => {
	const { server, mount, calls } = standIn(t);
	server.offers = [...commands, "memory.sql", "session.open", "job.list"];
	const f = await mount();
	await f.begin();
	// CLI-only operations share the v2 command protocol, not v1 memory_* or desk_* native tools.
	const link = agentOf(t.name)!;
	const rows = { columns: ["title"], rows: [["one"]], truncated: false, chats_left_out: true };
	const schema = { columns: [], rows: [], tables: { notes: ["title"] }, truncated: false, chats_left_out: false };
	const state = { session: "ses_4", projects: [], sessions: [], tabs: [], agents: [], asks: [], machines: [] };
	server.reply = (c) => c.type === "memory.sql" ? c.query ? rows : schema
		: c.type === "session.open" ? { session: "ses_4" } : c.type === "state.get" ? state : {};
	const query = { query: "SELECT title FROM notes", limit: 1, conversation: "conv_work" } as const;
	const [result, description] = await Promise.all([link.run("memory.sql", query), link.run("memory.sql", { limit: 50 })]);
	assert.deepEqual(result, { end: "ok", reply: rows });
	assert.deepEqual(description, { end: "ok", reply: schema });
	assert.deepEqual(calls("memory.sql"), [{ type: "memory.sql", ...query }, { type: "memory.sql", limit: 50 }]);
	assert.deepEqual(await link.run("session.open", { conversation: "conv_work", project: "prj_3" }), { end: "ok", reply: { session: "ses_4" } });
	assert.deepEqual(await link.run("state.get", { select: { kind: "session", session: "ses_4" } }), { end: "ok", reply: state });
	assert.deepEqual(calls("state.get"), [{ type: "state.get", select: { kind: "session", session: "ses_4" } }]);
	assert.deepEqual(calls("job.list"), []);
});

test("v2 stalled answers and shell notices coalesce after compaction, settle retries once and Esc holds", async (t) => {
	const { server, mount, heard, facts } = standIn(t), f = await mount();
	await f.begin();
	const answer = { seq: 1, at: 1, news: { kind: "action_item", item: { rev: 1, asked: { item: "ship", question: "Ship?" }, free_text: true, state: { state: "answered", rev: 1, chosen: [], text: "Ship it" } } } };
	const task = (seq) => ({ seq, at: 1, news: { kind: "task", task: { task: `task_${seq}`, title: `command ${seq}`, kind: "command", started: 0, ended: 1, exit: { code: 0 } } } });
	server.says({ type: "news", news: [answer] });
	await waitUntil(() => f.sent.length === 1);
	await f.fire("session_before_compact");
	server.says({ type: "news", news: [task(2)] });
	server.says({ type: "call", call: 8, what: prompt(8) });
	await waitUntil(() => heard().some((it) => it.type === "answer" && it.call === 8 && it.answer.refusal?.code === "not_now"));
	await f.fire("agent_settled", { aborted: false });
	assert.equal(f.sent.length, 1);
	server.reply = (c) => c.facts?.some((it) => it.fact === "compacted") ? { context: "After compaction" } : {};
	await f.fire("session_compact");
	await waitUntil(() => facts("compacted").length === 1);
	assert.equal(f.sent.length, 2);
	assert.match(f.sent[1].content, /Ship it.*command 2/);
	f.ctx.hasPendingMessages = () => true;
	await f.fire("agent_settled", { aborted: false });
	assert.equal(f.sent.length, 2, "a queued notice has not stalled");
	f.ctx.hasPendingMessages = () => false;
	await f.fire("agent_settled", { aborted: false });
	assert.equal(f.sent.length, 3);
	const start = await f.fire("before_agent_start", { message: f.sent[2], systemPrompt: "base" });
	assert.match(start.find((r) => r?.systemPrompt).systemPrompt, /After compaction/);
	assert.ok(!start.some((r) => r?.message));
	const { messages } = (await f.fire("context", { messages: f.sent.map((m) => ({ ...m, role: "custom" })) }))[0];
	assert.equal(messages.length, 1);
	assert.match(messages[0].content, /Ship it.*command 2/);
	await waitUntil(() => heard().some((it) => it.type === "news.seen" && it.seq === 2));
	await f.fire("agent_end", { messages: [] });
	server.says({ type: "news", news: [answer, task(2), task(3)] });
	await waitUntil(() => f.sent.length === 4);
	assert.doesNotMatch(f.sent[3].content, /Ship it|command 2/);
	await f.fire("agent_settled", { aborted: true });
	await f.fire("session_before_compact");
	await f.fire("session_compact");
	await f.fire("agent_settled", { aborted: false });
	assert.equal(f.sent.length, 4);
	assert.match((await f.fire("before_agent_start")).find((r) => r?.message).message.content, /command 3/);
});

async function testDeferredNoticeAfterCompaction(t: any, queued: boolean) {
	const { server, mount, heard } = standIn(t), f = await mount();
	await f.begin();
	if (queued) f.ctx.hasPendingMessages = () => true;
	else await f.fire("before_agent_start");
	const notice = (seq) => server.says({ type: "news", news: [{ seq, at: 1, news: { kind: "left_out", count: seq } }] });
	await f.fire("session_before_compact");
	notice(1);
	server.says({ type: "call", call: 8, what: prompt(8) });
	await waitUntil(() => heard().some((it) => it.type === "answer" && it.call === 8 && it.answer.refusal?.code === "not_now"));
	assert.equal(f.sent.length, 0);
	await f.fire(queued ? "session_compact" : "session_compact_failed");
	if (queued) {
		const start = await f.fire("before_agent_start");
		assert.match(start.find((r) => r?.message)?.message.content ?? "", /"seq":1/);
		assert.equal(f.sent.length, 0);
	} else {
		notice(2);
		await waitUntil(() => f.sent.length);
		assert.match(f.sent[0].content, /"seq":1.*"seq":2/);
	}
}

test("v2 deferred notices join the queued prompt in order after compaction", (t) => testDeferredNoticeAfterCompaction(t, true));
test("v2 deferred notices join the next steer in order after compaction", (t) => testDeferredNoticeAfterCompaction(t, false));

test("v2 idle wait keeps its answer through settle and a compaction starting its notice cannot wake Pi twice", async (t) => {
	const { server, mount, heard } = standIn(t), f = await mount();
	await f.begin();
	const piece = { seq: 1, at: 1, news: { kind: "mail", mail: "mail_1", from: { agent: "agt_2", harness: "pi", title: "Peer" }, text: "hello", expects_reply: false } };
	server.reply = (c) => c.type === "wait" ? { running: [], news: [piece] } : {};
	const result = await f.tool("wait", {}, "idle");
	await f.fire("agent_settled", { aborted: false });
	const messages = [{ ...result, role: "toolResult", toolCallId: "idle" }];
	assert.deepEqual((await f.fire("context", { messages }))[0].messages, messages);
	await waitUntil(() => heard().some((it) => it.type === "news.seen" && it.seq === 1));
	server.says({ type: "news", news: [piece, { ...piece, seq: 2, news: { ...piece.news, mail: "mail_2", text: "next" } }] });
	await waitUntil(() => f.sent.length === 1);
	f.setIdle(false);
	await f.fire("session_before_compact");
	await f.fire("session_compact");
	const m = { ...f.sent[0], role: "custom" };
	assert.ok(!(await f.fire("before_agent_start", { message: m })).some((r) => r?.message));
	assert.deepEqual((await f.fire("context", { messages: [m] }))[0].messages, [m]);
	assert.equal(f.sent.length, 1);
	assert.doesNotMatch(m.content, /mail_1/);
	// A wait result cut out by compaction must be carried into a later turn, not start one itself.
	server.reply = (c) => c.type === "wait" ? { running: [], news: [{ ...piece, seq: 3, news: { ...piece.news, mail: "mail_3" } }] } : {};
	await f.tool("wait", {}, "cut");
	await f.fire("session_before_compact");
	await f.fire("agent_end", { messages: [] });
	f.setIdle(true);
	await f.fire("session_compact");
	await f.fire("agent_settled", { aborted: false });
	assert.equal(f.sent.length, 1);
	assert.match((await f.fire("before_agent_start")).find((r) => r?.message)?.message.content ?? "", /mail_3/);
});

test("news joins wait and prompt by actual message and revision, Esc and reload restart nothing", async (t) => {
	const { server, mount, heard, calls } = standIn(t), f = await mount();
	await f.begin();
	const piece = (seq) => ({ seq, at: 1, news: { kind: "action_item", item: { rev: seq, asked: { item: "a" }, state: { state: "answered", rev: seq, text: `answer ${seq}` } } } });
	const seen = () => heard().filter((it) => it.type === "news.seen").map((it) => it.seq);
	server.says({ type: "news", news: [piece(1)] });
	await waitUntil(() => f.sent.length);
	const m = { ...f.sent[0], role: "custom" };
	const starts = await f.fire("before_agent_start", { message: m });
	assert.ok(!starts.some((r) => r?.message));
	await f.fire("context", { messages: [{ ...m, content: m.content.replace("answer 1", "answer 2") }] });
	assert.deepEqual(seen(), []);
	server.reply = (c) => c.type === "wait" ? { running: [], news: [piece(1)] } : {};
	const result = await f.tool("wait", { task: ["task_1"], mail: ["mail_1"] }, "w");
	assert.deepEqual(calls("wait")[0].any, [{ kind: "task", task: "task_1" }, { kind: "reply", mail: "mail_1" }]);
	const msgs = [m, { ...result, role: "toolResult", toolCallId: "w" }];
	for (let i = 0; i < 2; i++) {
		const { messages } = (await f.fire("context", { messages: msgs }))[0];
		assert.equal(messages[1].content.length, 1);
	}
	await waitUntil(() => seen().includes(1));
	server.says({ type: "news", news: [piece(2)] });
	await waitUntil(() => f.sent.length === 2);
	await f.fire("agent_settled", { aborted: true });
	await f.fire("session_tree");
	await f.fire("session_before_compact");
	await f.fire("session_compact");
	await f.shutdown();
	const g = await mount();
	await g.begin();
	assert.equal(g.sent.length, 0);
	const again = (await g.fire("before_agent_start")).find((r) => r?.message).message;
	assert.match(again.content, /answer 2/);
	const replay = (await g.fire("context", { messages: [{ ...f.sent[1], role: "custom" }, { ...again, role: "custom" }] }))[0];
	assert.equal(replay.messages.length, 1, "an abandoned copy still in the transcript is not reinjected");
	await waitUntil(() => seen().includes(2));
});

test("background command reports redacted matches before its exit, timer bounds and public task ids", async (t) => {
	const { mount, facts } = standIn(t), f = await mount({ guardrails: false });
	await f.begin();
	const result = await f.tool("bg_shell", { cmd: `printf 'line one\\nAPI_KEY=abcdefghijklmnopqrstuvwxyz\\nline two'; exit 7`, watch: ".*" });
	assert.match(result.content[0].text, /task_1/);
	await waitUntil(() => facts("task_ended").length);
	assert.deepEqual(facts("task_ended")[0].exit, { code: 7 });
	const lines = facts("task_output").flatMap((it) => it.matched);
	assert.equal(lines.length, 3);
	assert.equal(lines.at(-1), "line two");
	assert.doesNotMatch(JSON.stringify(lines), /abcdefghijklmnopqrstuvwxyz/);
	assert.equal(f.sent.length, 0);
	for (const after_ms of [59999, 3600001]) await assert.rejects(f.tool("bg_shell", { after_ms }), /60000/);
	await f.tool("bg_shell", { after_ms: 60000 });
	assert.match((await f.tool("bg_control", { action: "list" })).content[0].text, /task_2/);
	await f.tool("bg_control", { action: "stop", id: "task_2" });
	await waitUntil(() => facts("task_ended").length === 2);
	assert.equal(facts("task_ended")[1].stopped, true);
});

test("unseen characters stay out of reports and native Line arguments, not multiline Text", async (t) => {
	const { mount, calls, facts } = standIn(t), f = await mount();
	await f.begin();
	const hidden = "\ufeff\u200b\x07\x85\u00ad\u061c\u180e\u200f\u202e\u206f\ufffb\u{e0041}", dirty = `left${hidden}right`;
	f.branch.push({ type: "custom", customType: "rpiv-todo-state", data: { tasks: [{ subject: dirty, activeForm: dirty, status: "in_progress", id: 1 }] } });
	await f.fire("session_tree");
	await f.fire("ui_prompt_start", { title: dirty });
	await f.fire("before_agent_start", { prompt: dirty });
	await f.tool("agent_start", { harness: "pi", title: dirty, prompt: "a\nb" });
	await f.tool("ask_user", { question: "a\nb", options: [dirty, { label: "😀".repeat(513), about: dirty }] });
	await f.tool("bg_shell", { command: `printf '${dirty}'`, watch: ".*" });
	await waitUntil(() => facts("task_ended").length);
	const todo = facts("todos").at(-1).todos[0], ask = calls("ask_user")[0], start = calls("agent.start")[0];
	for (const line of [todo.text, todo.doing, facts("turn_began")[0].prompt, facts("dialog_opened")[0].question,
		start.title, ask.options[0].label, ask.options[1].about, facts("task_began")[0].title, facts("task_output")[0].matched[0]]) {
		assert.match(line, /left *right/);
	}
	assert.deepEqual([start.prompt, ask.question, ask.options[1].label], ["a\nb", "a\nb", "😀".repeat(512)]);
});

test("a timed-out monitor reports even an overlong pattern as a single bounded warning", async (t) => {
	const { mount, facts } = standIn(t), f = await mount();
	await f.begin();
	t.mock.method(Atomics, "wait", () => "timed-out");
	await f.tool("bg_shell", { command: "printf line", watch: "a".repeat(600) });
	await waitUntil(() => facts("task_ended").length);
	const warning = facts("task_ended")[0].warnings[0];
	assert.match(warning, /^pattern \/a/);
	assert.ok([...warning].length <= 512);
});

test("forced reviewer keeps restrictions after a claim; approval cannot authorize a changed or retired command", async (t) => {
	const { mount } = standIn(t), f = await mount({ readOnly: true });
	await f.begin();
	assert.ok(!f.api.getActiveTools().some((name) => ["write", "edit", "bg_shell"].includes(name)));
	f.events.emit(CAPS_CLAIM, { owner: "other", capability: "guardrails" });
	const blocked = async (f, toolName, input) => assert.ok((await f.fire("tool_call", { toolName, input })).some((r) => r?.block));
	await blocked(f, "write", {});
	await f.fire("tool_execution_start", { toolName: "bash", toolCallId: "creator", args: { command: "mkdir next" } });
	await blocked(f, "agent_start", { folder: "next" });
	await f.fire("tool_execution_end", { toolCallId: "creator" });
	await blocked(f, "bash", { command: "git push" });
	const checked = { command: "echo fine" };
	await f.fire("tool_call", { toolName: "bash", toolCallId: "safe", input: checked });
	assert.throws(() => f.hook({ command: "echo changed" }), /changed/);
	assert.equal(f.hook(checked).command, checked.command);
	assert.throws(() => f.hook(checked), /changed/);
	await f.shutdown();
	const g = await mount();
	await g.begin();
	mkdirSync(path.join(g.ctx.cwd, ".pi"), { recursive: true });
	writeFileSync(path.join(g.ctx.cwd, ".pi/guardrails.json"), JSON.stringify({ rules: [{ pattern: "echo", action: "ask" }] }));
	const input = { command: "echo ok" };
	const check = () => g.fire("tool_call", { toolName: "bash", toolCallId: "kit", input: { ...input } });
	assert.ok(!(await check()).some((r) => r?.block));
	assert.equal(g.asked.length, 1);
	g.ctx.ui.confirm = async () => false;
	assert.ok((await check()).some((r) => r?.block));
	g.ctx.ui.confirm = async () => { input.command = "echo changed"; return true; };
	await blocked(g, "bash", input);
	g.ctx.ui.confirm = async () => { await g.shutdown(); return true; };
	await blocked(g, "bash", { command: "echo ok" });
});

test("panel ratios are sent as integer percentages, including zero", async (t) => {
	const { mount, calls } = standIn(t), f = await mount();
	await f.begin();
	const rows = [0, 0.425, 1, undefined].map((progress) => ({ text: "usage", progress }));
	f.events.emit(PANELS_EVENT, [{ panel: "progress", rows }]);
	const sent = await waitUntil(() => calls("panel.set").find((it) => it.panel === "progress"));
	assert.deepEqual(sent.rows.map((r) => r.progress), [0, 43, 100, undefined]);
});

test("panel claims clear only their panel and actions keep complete identifiers", async (t) => {
	const { server, mount, heard, calls } = standIn(t), f = await mount();
	f.branch.push({ type: "custom", customType: "rpiv-todo-state", data: { tasks: [{ subject: "test", status: "pending", id: 1 }] } });
	await f.begin();
	await f.fire("session_tree");
	await waitUntil(() => calls("panel.set").some((it) => it.panel === "todos"));
	const row = { id: "row", text: "x", actions: [{ id: "a".repeat(33), label: "bad" }, { id: "\u200bok", label: "hidden" }, { id: "ok", label: "go" }] };
	f.events.emit(PANELS_EVENT, [{ panel: "extra", title: "Third party", rows: [row, { ...row, id: "row\u200b" }] }]);
	await waitUntil(() => calls("panel.set").some((it) => it.panel === "extra"));
	const [first, second] = calls("panel.set").find((it) => it.panel === "extra").rows;
	assert.deepEqual(first.actions, [{ id: "ok", label: "go" }]);
	assert.deepEqual([second.id, second.actions], ["line:1", undefined]);
	f.events.on(PANEL_ACTION_EVENT, (req) => { req.handled = true; req.reply({ ok: true, data: { focus_tab_id: "tab_9" } }); });
	server.says({ type: "call", call: 8, what: { do: "panel", panel: "extra", row: "row", press: 3, action: "ok" } });
	await waitUntil(() => heard().some((it) => it.type === "answer" && it.call === 8 && it.answer.reply.tab === "tab_9"));
	const before = calls("panel.remove").length;
	f.events.emit(CAPS_CLAIM, { capability: "panels:todos", owner: "other" });
	await waitUntil(() => calls("panel.remove").length > before);
	assert.deepEqual(calls("panel.remove").slice(before).map((it) => it.panel), ["todos"]);
});

test("a changed welcome switches our tools, not somebody else's; a new conversation keeps no old answers", async (t) => {
	const { server, mount, facts } = standIn(t), f = await mount();
	await f.begin();
	const original = server.link.heard[0].client.integration.tools;
	assert.ok(original.includes("agent_start"));
	server.offers = commands.filter((name) => name !== "agent.start");
	server.lose();
	await waitUntil(() => !f.api.getActiveTools().includes("agent_start"));
	await waitUntil(() => server.link.heard[0] && !server.link.heard[0].client.integration.tools.includes("agent_start"));
	assert.ok(f.api.getActiveTools().includes("bash"));
	await assert.rejects(f.tool("agent_start", { harness: "pi" }), /not available/);
	server.says({ type: "news", news: [{ seq: 1, at: 1, quiet: true, news: { kind: "left_out", count: 9 } }] });
	await settle();
	assert.equal(f.sent.length, 0);
	const n = facts("now").length;
	await f.shutdown();
	const g = await mount({}, "fork");
	await g.begin();
	await waitUntil(() => facts("now").length > n);
	assert.equal((await g.fire("before_agent_start")).some((r) => r?.message), false);
});

test("watching a live task starts at its current offset and timeout leaves the task running", async (t) => {
	const { mount, facts } = standIn(t), f = await mount();
	await f.begin();
	const task = await f.tool("bg_shell", { command: "echo old; exec sleep 30" });
	const file = task.content[0].text.split("Output: ")[1];
	await waitUntil(() => readFileSync(file, "utf8").includes("old"));
	await f.tool("bg_shell", { id: "task_1", watch: ".*", timeout_ms: 200 });
	writeFileSync(file, "new\n", { flag: "a" });
	await waitUntil(() => facts("task_output").some((it) => it.matched.some((line) => line.includes("timed out"))));
	const lines = facts("task_output").flatMap((it) => it.matched);
	assert.ok(lines.includes("new") && !lines.includes("old"));
	assert.equal(facts("task_ended").length, 0);
	await f.tool("bg_control", { action: "stop", id: "task_1" });
	await waitUntil(() => facts("task_ended").length);
	assert.equal(facts("task_ended")[0].exit.signal, 15);
	await f.tool("bg_shell", { command: "exec sleep 30", watch: ".*", timeout_ms: 100 });
	await waitUntil(() => facts("task_ended").length === 2);
	assert.match(facts("task_ended")[1].message, /monitor timed out/);
});

function stubCli(t: TestContext) {
	const bin = mkdtempSync(path.join(process.env.TMPDIR!, "cli"));
	const before = process.env.PATH;
	t.after(() => { process.env.PATH = before; });
	process.env.PATH = `${bin}:${before}`;
	writeFileSync(path.join(bin, "deckhand"), `#!/usr/bin/env node
if (process.argv.slice(2).join(" ") !== "mcp --profile other --no-shell" || process.env.DECKHAND_CONTROL_TOKEN || !process.env.DECKHAND_TOKEN) process.exit(1);
process.stdin.once("data", (chunk) => {
 const {method, params} = JSON.parse(chunk);
 const result = method === "tools/list" ? {tools:[{name:"deckhand_read"},{name:"deckhand_run"}]} : {content:[{type:"text",text:params.arguments.command}]};
 console.log(JSON.stringify({id:1,result}));
});`, { mode: 0o700 });
}

test("read-only no-shell agents keep the read tool and Deckhand skill but not the run tool", async (t) => {
	stubCli(t);
	const { mount } = standIn(t), f = await mount({ shell: false, readOnly: true });
	const pages = await f.begin();
	assert.ok(f.api.getActiveTools().includes("deckhand_read"));
	assert.ok(!f.tools.has("deckhand_run"));
	assert.ok(pages.skillPaths.some((p) => p.endsWith("/deckhand")));
});

test("v2 job callers are left out of no-shell CLI tools even if the launch profile says atlas", async (t) => {
	stubCli(t);
	const { server, mount } = standIn(t);
	server.role = "job";
	const f = await mount({ role: "atlas", shell: false });
	await f.begin();
	for (const name of ["deckhand_read", "deckhand_run"]) {
		assert.equal(f.tools.has(name), false);
		assert.ok(!server.link.heard[0].client.integration.tools.includes(name));
	}
});

test("a changed no-shell offer never drops retained tools or sends a partial hello", async (t) => {
	stubCli(t);
	const { server, mount } = standIn(t), f = await mount({ shell: false });
	await f.begin();
	const before = server.links.length, changes = [], set = f.api.setActiveTools;
	f.api.setActiveTools = (names) => { changes.push(names); set(names); };
	server.offers = commands.filter((name) => name !== "agent.start");
	server.lose();
	await waitUntil(() => server.links.length >= before + 2 && server.link.heard[0]);
	assert.equal(changes.length, 1);
	for (const tools of [changes[0], server.link.heard[0].client.integration.tools]) {
		assert.ok(!tools.includes("agent_start") && tools.includes("deckhand_read") && tools.includes("deckhand_run"));
	}
});

test("no-shell blocks bash even if another extension enables it again", async (t) => {
	stubCli(t);
	const { mount } = standIn(t), f = await mount({ shell: false, guardrails: false });
	await f.begin();
	f.api.setActiveTools([...f.api.getActiveTools(), "bash", "bash_bg"]);
	for (const toolName of ["bash", "bash_bg", "read"]) {
		const results = await f.fire("tool_call", { toolName, input: { command: "echo hello" } });
		assert.equal(results.some((r) => r?.block), toolName !== "read");
	}
});

test("no-shell tools use only the restricted CLI with the executing agent's identity", async (t) => {
	stubCli(t);
	const { mount } = standIn(t);
	const f = await mount({ shell: false });
	await f.begin();
	assert.equal(f.tools.has("bg_shell"), false);
	assert.equal(f.tools.has("bg_control"), false);
	assert.equal(f.api.getActiveTools().includes("bash"), false);
	assert.equal((await f.tool("deckhand_read", { cmd: "deckhand help" })).content[0].text, "deckhand help");
	assert.equal((await f.tool("deckhand_run", { command: "deckhand file show x" })).content[0].text, "deckhand file show x");
});

test("a foreground child cannot adopt its parent; simultaneous runners never share shell credentials", async (t) => {
	const first = standIn(t), f = await first.mount();
	await f.begin();
	const foreign = createFakePi({ sessionId: "foreign" });
	load(foreign.api(), { name: t.name });
	await foreign.fire("session_start");
	assert.equal(foreign.tools.size, 0);
	load(foreign.api(), { name: t.name, place: { ...first.place, pid: process.pid + 1 } });
	await foreign.fire("session_start");
	assert.equal(foreign.tools.size, 0);
	const second = standIn(t), token = "second-launch";
	const g = await second.mount({ name: "second", place: { ...second.place, token } });
	t.after(() => agentOf("second")?.ends(0));
	await g.begin();
	for (const [pi, key, socket] of [[f, TOKEN, first.server.path], [g, token, second.server.path]]) {
		const env = pi.hook({ env: { DECKHAND_TOKEN: "parent", DECKHAND_CONTROL_TOKEN: "control" } }).env;
		assert.deepEqual(env, { DECKHAND_TOKEN: key, DECKHAND_SOCKET: socket });
	}
});

test("duplicate panel row ids are disambiguated on the wire and mapped back on click", async (t) => {
	const { server, mount, calls, heard } = standIn(t), f = await mount();
	await f.begin();
	f.events.emit(PANELS_EVENT, [{ panel: "custom", rows: [{ id: "sh1", text: "sh1 running", clickable: true }, { id: "sh1", text: "  echo hi", clickable: true }] }]);
	await waitUntil(() => calls("panel.set").some((it) => it.panel === "custom"));
	const sent = calls("panel.set").findLast((it) => it.panel === "custom");
	assert.deepEqual(sent.rows.map((r) => r.id), ["sh1", "sh1#2"]);
	const seen = [];
	f.events.on(PANEL_ACTION_EVENT, (req) => {
		if (req.panel !== "custom") return;
		seen.push(req.row);
		req.handled = true;
		req.reply({ ok: true, data: { focus_tab_id: "tab_7" } });
	});
	server.says({ type: "call", call: 19, what: { do: "panel", panel: "custom", row: "sh1#2", press: 4, action: "default" } });
	await waitUntil(() => heard().some((it) => it.type === "answer" && it.call === 19 && it.answer?.reply?.tab === "tab_7"));
	assert.deepEqual(seen, ["sh1"]);
});

test("noisy monitor output never exceeds Rust MATCHED_MAX (20) even with skip/cap notices", async (t) => {
	const { mount, facts } = standIn(t), f = await mount();
	await f.begin();
	const task = await f.tool("bg_shell", { command: "exec sleep 30" });
	const file = task.content[0].text.split("Output: ")[1];
	await f.tool("bg_shell", { id: "task_1", watch: "hit", timeout_ms: 4000 });
	truncateSync(file, (8 << 20) + 64 * 1024);
	writeFileSync(file, "\n" + Array.from({ length: 25 }, (_, i) => `hit ${i}\n`).join(""), { flag: "a" });
	await waitUntil(() => facts("task_output").length > 0);
	const outputs = facts("task_output");
	for (const out of outputs) {
		assert.ok(out.matched.length <= 20, `matched exceeded 20: ${out.matched.length}`);
	}
	assert.ok(outputs.some((out) => out.matched.some((line) => line.startsWith("Skipped ")) && (out.more_matched ?? 0) > 0));
	await f.tool("bg_control", { action: "stop", id: "task_1" });
});
