// Pi's link (lib/core) against the core's real engine, with the agent's own reports, news and waits. Its programs have to be built, so
// this runs with the page's tests (`npm test` in web/). What needs no core, or a broken one, is in link.test.ts.

import "../subagent-env.ts";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import type { Agent } from "../../lib/core/agent.ts";
import { CALLS_MAX, No } from "../../lib/core/calls.ts";
import type { ConversationFact, Fact } from "../../lib/core/shared/net/protocol.ts";
import { agentAt, comes, CONVERSATION, Engine, prompt, randomly, ready, SEEDS, settle, StandInPi, StandInRegistry, TOKEN, TOOLS, wakes } from "./core.ts";

async function begins(t: TestContext, peer?: object) {
	const engine = new Engine(t), agent = agentAt(engine.path), pi = new StandInPi();
	t.after(() => agent.ends(0));
	await engine.begins();
	if (peer) await engine.lets(peer);
	return { engine, agent, pi };
}
/** It may read every file and hear of everything, as no agent here may. The link is the same, whoever it lets in. */
const SCRIPT = { kind: "script" };
function asScript(agent: Agent): Agent {
	(agent as any).link.world.client = (token: string) => ({ kind: "program", token });
	return agent;
}
const began = (text: string): Fact => ({ fact: "turn_began", prompt: text }) as Fact;
const ended: Fact = { fact: "turn_ended", result: "finished" } as Fact;
const task = (name: string, how?: string): Fact => ({ task: name, ...(how ? { fact: "task_ended", result: how } : { fact: "task_began", kind: "command", title: name }) }) as Fact;
const close = (n: number) => ({ tab: `tab_${n}` }) as never;
const again = { conversation: "conv_a" } as ConversationFact;

test("the hello waits for the tools, and says which are there; the first report waits until Pi is ready; the last arrives", async (t) => {
	const { engine, agent, pi } = await begins(t), deckhand = agent.loads(pi);
	await engine.settles();
	assert.equal(engine.links, 0);
	deckhand.registered("2.0.0", TOOLS, new StandInRegistry([], ["bg_shell"]));
	await comes(() => engine.heard("hello").length);
	assert.deepEqual(engine.heard("hello")[0].client, { kind: "integration", token: TOKEN, integration: { harness: "pi", version: "2.0.0", tools: ["wait", "page_open"], failed: ["bg_shell"], abilities: ["prompt", "notices"] } });
	await engine.settles();
	assert.equal(engine.heard("command").length, 0, "nothing is said before Pi is ready");
	deckhand.ready(CONVERSATION);
	await engine.linked();
	assert.deepEqual(engine.ran("agent.report"), [{ type: "agent.report", facts: pi.now(), conversation: CONVERSATION }]);
	assert.equal((await deckhand.run("tab.close", close(1))).end, "ok");
	void deckhand.report([began("last")]);
	assert.equal(await agent.ends(), true);
	await comes(() => engine.facts.length);
	assert.deepEqual(engine.facts, [began("last")]);
});

test("Rust accepts the extension's panel percentages and report lines on the wire", async (t) => {
	const engine = new Engine(t);
	await engine.begins();
	for (const command of ["panel.set", "panel.remove"]) await engine.does({ do: "plans", command, does: { views: {}, then: { how: "done", reply: {} } } });
	const { createFakePi, installPiStubs } = await import(join(import.meta.dirname, "../pi-suite-helpers.ts"));
	installPiStubs();
	const entry = join(import.meta.dirname, "../../extensions/core/index.ts"), { default: load } = await import(entry);
	const { PANELS_EVENT } = await import(join(import.meta.dirname, "../../lib/protocol.ts"));
	const f = createFakePi({ sessionId: "wire" }), api = f.api("core", entry), all = api.getAllTools;
	api.getAllTools = () => [...all(), { name: "bash", sourceInfo: { source: "builtin" } }];
	api.getActiveTools = () => ["bash", ...f.tools.keys()];
	api.setBashSpawnHook = () => {};
	load(api, { name: t.name, place: { pid: process.pid, socket: engine.path, token: TOKEN } });
	t.after(() => f.fire("session_shutdown", { reason: "quit" }));
	await f.fire("session_start");
	await f.fire("resources_discover");
	await engine.linked(2);
	f.events.emit(PANELS_EVENT, [{ panel: "usage", rows: [{ text: "context", progress: 0.425 }] }]);
	await f.fire("before_agent_start", { prompt: "left\ufeff\u200b\x07right" });
	await comes(() => engine.ran("panel.set").some((p) => p.panel === "usage") && engine.facts.some((fact) => fact.fact === "turn_began"));
	const panel = engine.ran("panel.set").find((p) => p.panel === "usage");
	const turn = engine.facts.find((fact) => fact.fact === "turn_began");
	assert.deepEqual([panel?.rows[0].progress, turn?.prompt?.replaceAll(" ", "")], [43, "leftright"]);
});

test("a token that isn't this agent's: the engine refuses it, and it isn't tried again", async (t) => {
	const { engine, agent, pi } = await begins(t);
	await engine.lets({ kind: "agent", agent: "agt_1", level: "free" }, `${TOKEN}2`);
	assert.deepEqual(await ready(agent, pi).run("tab.close", close(1)), { end: "not_run", why: "offline" });
	await engine.settles();
	assert.deepEqual([await agent.ends(), engine.links], [false, 1]);
});

test("a text of any size comes whole, in pieces behind its answer", async (t) => {
	const { engine, agent, pi } = await begins(t, SCRIPT), text = "é😀\n".repeat(300_000);
	await engine.does({ do: "files", files: [{ path: "/home/ada/a.txt", text, tab: "tab_1" }] });
	const deckhand = ready(asScript(agent), pi), opened = await deckhand.run("doc.open", { target: { kind: "tab", tab: "tab_1" } } as never);
	assert.ok(opened.end === "ok", JSON.stringify(opened));
	const got = await deckhand.payload(opened.reply.text);
	assert.ok(got.end === "whole", JSON.stringify(got));
	assert.ok(new TextDecoder().decode(got.bytes) === text, "each byte of it");
});

test("events that a lost link took come again, each once, and what another core did is said to be missed", async (t) => {
	const { engine, agent, pi } = await begins(t, SCRIPT), deckhand = ready(asScript(agent), pi), heard: string[] = [];
	deckhand.listen({} as never, (it) => heard.push(it === "missed" ? it : it.what.event));
	assert.equal((await deckhand.run("tab.close", close(1))).end, "ok"); // (so it listens by now, and what was before that it missed)
	const tick = () => engine.does({ do: "happens", what: { event: "core.tick" } });
	await tick();
	await comes(() => heard.length === 2);
	await engine.does({ do: "cuts" });
	await tick();
	await tick();
	wakes(agent);
	await comes(() => heard.length === 4);
	await engine.does({ do: "restart", keeps_store: true });
	await comes(() => heard.at(-1) === "missed");
	await tick();
	await comes(() => heard.length === 6);
	assert.deepEqual(heard, ["missed", "core.tick", "core.tick", "core.tick", "missed", "core.tick"]);
});

test("prompts that come early wait until Pi is ready, in their order, not more than so many, and only while their link is there", async (t) => {
	const { engine, agent, pi } = await begins(t), deckhand = agent.loads(pi), lets = (n: number) => comes(() => engine.said.filter(({ is, text }) => is === "message" && text!.includes('"welcome"')).length === n);
	deckhand.registered("2.0.0", TOOLS, new StandInRegistry([]));
	await lets(1);
	await engine.asks(100, prompt(100));
	await engine.does({ do: "cuts" });
	assert.equal(await engine.answered(100), "interrupted");
	wakes(agent);
	await lets(2);
	for (let n = 1; n <= CALLS_MAX + 1; n++) await engine.asks(n, prompt(n));
	assert.deepEqual([await engine.answered(CALLS_MAX + 1), pi.typed], ["busy", []]);
	deckhand.ready(CONVERSATION);
	assert.equal(await engine.answered(CALLS_MAX), "ok");
	assert.deepEqual(pi.typed, Array.from({ length: CALLS_MAX }, (_, n) => `prompt ${n + 1}`));
});

test("a prompt is typed once, whatever is lost; what did nothing can be asked again, and what nobody knows can't", async (t) => {
	const { engine, agent, pi } = await begins(t);
	let goes = () => {}, throws: Error | null = null;
	pi.prompt = async ({ text }) => {
		if (throws) throw throws;
		pi.typed.push(text);
		await new Promise<void>((done) => (goes = done));
	};
	const deckhand = ready(agent, pi);
	await engine.linked();
	await engine.asks(1, prompt(1));
	await comes(() => pi.typed.length);
	// while it is being done, everything else is read and done
	assert.equal((await deckhand.run("tab.close", close(1))).end, "ok");
	await engine.asks(2, { do: "interrupt" });
	assert.equal(await engine.answered(2), "unsupported");
	await engine.does({ do: "restart", keeps_store: true });
	wakes(agent);
	await engine.linked(2);
	await engine.asks(11, prompt(1));
	await engine.settles();
	goes();
	assert.equal(await engine.answered(11), "already_done");
	assert.equal(engine.heard("answer").length, 2, "an answer is for the link that asked");
	throws = new No("not_now", "a dialog is open");
	await engine.asks(12, prompt(2));
	assert.equal(await engine.answered(12), "not_now");
	throws = new Error("something broke in the middle");
	await engine.asks(13, prompt(2));
	assert.equal(await engine.answered(13), "interrupted");
	throws = null;
	await engine.asks(14, prompt(2));
	assert.equal(await engine.answered(14), "interrupted");
	assert.deepEqual(pi.typed, ["prompt 1"]);
});

test("a reload in the middle of a report, of calls, of commands and of news: the old extension does nothing more, and nothing is lost", async (t) => {
	const { engine, agent, pi } = await begins(t);
	let reloaded = () => {};
	pi.prompt = ({ text }) => (pi.typed.push(text), new Promise(() => {}));
	pi.reload = () => new Promise<void>((done) => (reloaded = done));
	const old = ready(agent, pi);
	await engine.linked();
	await engine.tells(1, 2);
	await comes(() => pi.queue.length === 2, "both: what isn't confirmed yet holds back nothing newer");
	await engine.asks(1, prompt(1));
	await engine.asks(2, { do: "reload" });
	await comes(() => pi.typed.length);
	void old.report([began("before the reload")]);
	const next = new StandInPi(), deckhand = agent.loads(next);
	assert.deepEqual(old.shows(pi.queue[0].way), [], "what the old one still shows isn't said");
	assert.deepEqual(await old.report([began("too late")], { takesNews: true }), { reply: null, news: null });
	assert.deepEqual(await old.run("tab.close", close(1)), { end: "not_run", why: "changed" });
	old.ready(CONVERSATION);
	assert.equal(await engine.answered(1), "interrupted");
	deckhand.registered("2.0.1", TOOLS, new StandInRegistry([]));
	deckhand.ready(again);
	await engine.settles();
	assert.equal(engine.links, 1, "its link stays while the core waits for an answer on it");
	// (whoever reads the old link is slow: what is said on a new one would come first, and the core would never hear the answer)
	await engine.does({ do: "stops_before", message: "answer" });
	reloaded();
	await comes(() => engine.said.some(({ is }) => is === "stops"));
	await engine.settles();
	assert.equal(engine.links, 1, "the core hasn't got the answer");
	await engine.does({ do: "goes_on" });
	assert.equal(await engine.answered(2), "ok");
	await comes(() => engine.heard("hello").length === 2);
	assert.equal(engine.heard("hello")[1].client.integration.version, "2.0.1", "the core knows the new one by a hello of its own");
	await comes(() => (next.model(deckhand), next.shown.length > 1));
	assert.deepEqual([await engine.shown(next.shown), pi.shown, engine.facts], [[1, 2], [], [began("before the reload")]]);
	assert.equal(engine.ran("agent.report").filter((it) => it.conversation.resumed !== undefined).length, 1, "it is the same conversation");
});

test("a command that an old extension still wanted to send isn't sent after a reload", async (t) => {
	const { engine, agent, pi } = await begins(t), old = ready(agent, pi);
	await engine.linked();
	await engine.does({ do: "cuts" });
	await comes(() => !(agent as any).isLive);
	const stale = old.run("tab.close", close(1));
	ready(agent, new StandInPi(), again);
	assert.deepEqual(await stale, { end: "not_run", why: "changed" });
	wakes(agent);
	await engine.linked(2);
	assert.equal(engine.ran("tab.close").length, 0);
});

test("news that a wait was opened for reaches the model, also if a reload comes before the answer", async (t) => {
	const { engine, agent, pi } = await begins(t), old = ready(agent, pi);
	pi.running = ["build"];
	void old.report([task("build")]);
	await comes(() => engine.facts.length);
	const waits = old.wait();
	await comes(() => engine.ran("wait").length);
	const next = new StandInPi(), deckhand = agent.loads(next);
	next.running = ["build"];
	deckhand.ready(again);
	await engine.tells(1);
	assert.equal((await waits).way, null);
	await comes(() => next.queue.length);
	next.model(deckhand);
	assert.deepEqual(await engine.shown(next.shown), [1]);
});

test("a conversation begins once: after its first report was taken nothing begins again, also if its answer was lost and the core killed", async (t) => {
	const { engine, agent, pi } = await begins(t);
	// (what waits for this agent already comes right behind the answer to its first report)
	await engine.tells(1);
	const deckhand = ready(agent, pi);
	await comes(() => pi.queue.length);
	pi.model(deckhand);
	await comes(() => engine.heard("news.seen").length);
	// (an answer as long as this isn't stored: the next core only says that it was done)
	pi.running = Array.from({ length: 600 }, (_, n) => `task_${n}_${"x".repeat(100)}`);
	await engine.does({ do: "cuts", to_client: 0 });
	deckhand.conversation({ conversation: "conv_b", resumed: false });
	await comes(() => engine.ran("agent.report").length === 2 && engine.said.some(({ is }) => is === "lost"));
	await engine.tells(2);
	await engine.does({ do: "restart", keeps_store: true });
	wakes(agent);
	await comes(() => engine.ran("agent.report").length === 3, "how everything is, on the new link");
	assert.deepEqual(engine.ran("agent.report").map(({ conversation }) => conversation.resumed), [false, false, undefined]);
	await engine.later();
	await comes(() => pi.queue.length, "what it was told since");
	pi.model(deckhand);
	assert.deepEqual(await engine.shown(pi.shown), [1, 2]);
	// (nobody has said whether this one is new to Pi. It is new to the core until a report has named it)
	await engine.does({ do: "stops_before", message: "command" });
	deckhand.conversation({ conversation: "conv_c" });
	await engine.tells(3);
	await engine.settles();
	assert.equal(pi.queue.length, 0, "that is for the conversation before");
	await engine.does({ do: "goes_on" });
	await engine.tells(4);
	await comes(() => pi.queue.length);
	pi.model(deckhand);
	assert.deepEqual(await engine.shown(pi.shown), [1, 2, 4]);
});

test("news: a wait and a notice share one place; it counts when it is shown, and what comes again is confirmed and not shown", async (t) => {
	const { engine, agent, pi } = await begins(t), deckhand = ready(agent, pi);
	await engine.linked();
	await engine.tells(1, 2);
	await comes(() => pi.queue.length);
	await engine.settles();
	assert.equal(engine.heard("news.seen").length, 0, "that Pi was handed it says nothing");
	await engine.does({ do: "cuts" }); // (the core hasn't heard that it was shown, and gives it again)
	wakes(agent);
	await engine.linked(2);
	const { ended: got, way } = await deckhand.wait();
	pi.model(deckhand);
	assert.ok(got.end === "ok");
	assert.deepEqual([got.reply.news.map(({ seq }) => seq), pi.shown], [[1, 2], [1, 2]]);
	assert.deepEqual(deckhand.shows(way!), [], "the notice was first, so the answer of the wait leaves it out");
	await comes(() => engine.heard("news.seen").at(-1)?.seq === 2);

	// the user stops the turn that would have shown it: it begins no other by itself, and goes with the next
	await engine.tells(3);
	await comes(() => pi.queue.length);
	deckhand.fails(pi.queue.shift()!.way), deckhand.offers();
	await engine.settles();
	assert.equal(pi.queue.length, 0);
	const { news } = await deckhand.report([began("next")], { takesNews: true });
	assert.deepEqual([news!.news.map(({ seq }) => seq), deckhand.shows(news!.way), deckhand.shows(news!.way), deckhand.shows(9999)], [[3], [3], [3], null]);
	await comes(() => engine.heard("news.seen").at(-1)?.seq === 3);
});

test("after the user stopped a turn, what happens next still reaches an idle Pi, with what that turn would have shown", async (t) => {
	const { engine, agent, pi } = await begins(t), deckhand = ready(agent, pi);
	await engine.linked();
	await engine.tells(1);
	await comes(() => pi.queue.length);
	deckhand.fails(pi.queue.shift()!.way);
	await engine.later();
	await engine.tells(2);
	await engine.settles(50);
	pi.model(deckhand);
	assert.deepEqual(await engine.shown(pi.shown), [1, 2]);
});

test("what was seen while the link was gone arrives, in its order, after how it was before, each conversation by itself", async (t) => {
	const { engine, agent, pi } = await begins(t), deckhand = ready(agent, pi);
	pi.running = ["build"];
	void deckhand.report([task("build")]);
	await comes(() => engine.facts.length);
	await engine.does({ do: "cuts" });
	await comes(() => !(agent as any).isLive);
	const seen = [began("alone"), task("build", "failed"), ended];
	for (const fact of seen) void deckhand.report([fact]);
	pi.running = [];
	void deckhand.report([began("in the first")]);
	deckhand.conversation({ conversation: "conv_b", resumed: false });
	void deckhand.report([began("in the second")]);
	wakes(agent);
	await comes(() => engine.facts.length === 6);
	assert.deepEqual(engine.facts, [task("build"), ...seen, began("in the first"), began("in the second")]);
	const reports = engine.ran("agent.report").slice(-2);
	assert.deepEqual(reports.map((it) => [it.conversation, it.facts.at(-1).prompt]), [[again, "in the first"], [{ conversation: "conv_b", resumed: false }, "in the second"]]);
	assert.deepEqual([reports[0].facts[0].turn, reports[0].facts[0].running.map((it: { task: string }) => it.task)], [false, ["build"]], "as it was before these");
});

test("a report that can't be read isn't said for ever; once another one speaks for this agent, it says nothing more until its next link", async (t) => {
	const { engine, agent, pi } = await begins(t), deckhand = ready(agent, pi);
	await engine.linked();
	void deckhand.report([{ fact: "turn_began", prompt: 5 } as never]);
	await comes(() => pi.refusals.length);
	void deckhand.report([began("next")]);
	await comes(() => engine.facts.length);
	assert.deepEqual([engine.facts, pi.refusals, engine.links], [[began("next")], ["bad_arguments"], 1]);
	const other = agentAt(engine.path), reports = () => engine.heard("command").length;
	t.after(() => other.ends(0));
	ready(other, new StandInPi(), again);
	await engine.linked(2);
	void deckhand.report([ended]);
	await comes(() => pi.refusals.length === 2);
	await engine.settles();
	const before = reports();
	void deckhand.report([ended]);
	await engine.settles();
	assert.deepEqual([pi.refusals[1], reports()], ["not_now", before]);
});

test("a command that takes too long: nobody can tell, and the core hears that nobody waits", async (t) => {
	const { engine, agent, pi } = await begins(t), deckhand = ready(agent, pi), given = new AbortController();
	await engine.does({ do: "plans", command: "tab.close", does: { then: { how: "later" } } });
	const waits = deckhand.run("tab.close", close(1), { signal: given.signal });
	await comes(() => engine.ran("tab.close").length);
	given.abort();
	assert.equal((await waits).end, "unknown");
	await comes(() => engine.heard("command").some(({ command }) => command.type === "request.cancel"));
});

test("a socket that is gone before its link knows it: a command waits for the next one, and Pi goes on meanwhile", async (t) => {
	const { engine, agent, pi } = await begins(t), deckhand = ready(agent, pi);
	await engine.linked();
	(agent as any).link.socket.isOpen = () => false;
	let isOver = false;
	const run = deckhand.run("tab.close", close(1)).finally(() => (isOver = true));
	await engine.settles(20);
	assert.equal(isOver, false);
	await engine.does({ do: "cuts" });
	assert.equal((await run).end, "ok");
});

test("two agents in one program: neither speaks or hears for the other, and when one loses its link, the other never notices", async (t) => {
	const { engine, agent, pi } = await begins(t), deckhand = ready(agent, pi);
	await engine.linked();
	await engine.lets({ kind: "agent", agent: "agt_2", level: "free" }, `${TOKEN}2`);
	const other = agentAt(engine.path, `${TOKEN}2`), its = new StandInPi(), two = ready(other, its, { conversation: "conv_z", resumed: false });
	t.after(() => other.ends(0));
	await engine.linked(2);
	await engine.does({ do: "tell", agent: "agt_2", news: { kind: "left_out", count: 2 } });
	await engine.asks(1, prompt(1));
	await comes(() => its.queue.length && its.typed.length);
	void two.report([began("two")]);
	void deckhand.report([began("one")]);
	await comes(() => engine.facts.length === 2);
	const said = (link: number) => engine.heard("command").filter((it) => it.link === link).flatMap(({ command }) => command.facts.map((it: { prompt?: string }) => it.prompt ?? ""));
	assert.deepEqual([said(1), said(2), pi.queue, pi.typed], [["", "one"], ["", "two"], [], []]);
	await other.ends(0);
	assert.equal((await deckhand.run("tab.close", close(1))).end, "ok");
	assert.equal(engine.links, 2);
});

test("a Pi with one prompt and one turn has said all when it ends, and it ends by itself", { timeout: 60_000 }, async (t) => {
	const { engine } = await begins(t), child = spawn(process.execPath, [join(import.meta.dirname, "short_life.ts"), engine.path], { stdio: ["ignore", "pipe", "inherit"], timeout: 30_000 });
	t.after(() => child.kill("SIGKILL"));
	const code = await new Promise((done) => child.on("close", done));
	await engine.settles();
	assert.deepEqual([code, engine.facts], [0, [began("one prompt"), ended]]);
});

for (const seed of SEEDS)
	test(`whatever happens (seed ${seed}): each prompt is typed once, each piece of news shown once, each command done once, each fact told once`, { timeout: 300_000 }, async (t) => {
		const random = randomly(seed), happened = new Set<string>();
		for (let round = 0; round < 4; round++) {
			const { engine, agent, pi: first } = await begins(t), typed: string[] = [], shown: number[] = [], said: Fact[] = [], log: string[] = [];
			const commands = new Map<number, string>(), under: Promise<unknown>[] = [], asks = new Map<number, { n: number; link: number }>();
			let news = 0, tasks = 0, calls = 0, prompts = 0, loads = 0;
			const loaded = (pi: StandInPi, old?: StandInPi) => {
				if (old) [pi.turn, pi.running] = [old.turn, [...old.running]];
				pi.prompt = async ({ text }) => {
					if (random(4) === 0) throw new No("not_now", "not now");
					typed.push(text);
					if (random(2)) await settle(random(4));
				};
				return pi;
			};
			let pi = loaded(first), deckhand = ready(agent, pi);
			/** The core asks again whatever wasn't answered on its link, and what was refused. */
			const askAgain = async () => {
				for (const [delivery, { n, link }] of asks) {
					const answer = engine.said.find((it) => it.is === "answered" && it.n === n), { code = "ok", message = "" } = answer?.refusal ?? {};
					if (answer && (code === "ok" || code === "already_done" || message.startsWith("Pi's"))) asks.delete(delivery);
					else if ((answer || link !== engine.links) && !(await engine.tries({ do: "asks", link: engine.links, n: ++calls, what: prompt(delivery) }))) asks.set(delivery, { n: calls, link: engine.links });
				}
			};
			const shows = (by = deckhand, of = pi) => (way: number | null | undefined) => way && pi === of && shown.push(...by.shows(way)!);
			const reports = (fact: Fact, takesNews = false) => (said.push(fact), deckhand.report([fact], { takesNews }));
			const model = () => (pi.model(deckhand), shown.push(...pi.shown.splice(0)));
			const steps: [string, () => unknown][] = [
				["a cut", () => engine.does({ do: "cuts", [random(2) ? "to_client" : "from_client"]: random(1500) })],
				["the core is killed", () => engine.does({ do: "restart", keeps_store: true })],
				["it dials", () => wakes(agent)],
				["time", () => engine.later()],
				["news", () => engine.tells(++news)],
				["news in a row", () => engine.tells(++news, ++news)],
				["the model is asked", model],
				["the user stops it", () => pi.queue.length && deckhand.fails(pi.queue.shift()!.way)],
				["it is offered again", () => deckhand.offers(true)],
				["a wait", () => void under.push(deckhand.wait({}, { ms: 400 }).then(({ way }) => way).then(shows()))],
				["a prompt", () => void asks.set(++prompts, { n: 0, link: 0 })],
				["a turn", () => {
					pi.turn = !pi.turn;
					under.push(reports(pi.turn ? began(`${said.length}`) : ended, pi.turn && random(2) === 0).then(({ news }) => news?.way).then(shows()));
				}],
				["a task", () => {
					const name = pi.running.pop() ?? `task_${++tasks}`, begins = name === `task_${tasks}` && !said.some((it) => (it as { task?: string }).task === name);
					if (begins) pi.running.push(name);
					void reports(task(name, begins ? undefined : "finished"));
				}],
				["a command", () => {
					const n = commands.size + 1;
					commands.set(n, "");
					under.push(deckhand.run("tab.close", close(n), { ms: random(5) ? 30_000 : random(20) }).then(({ end }) => commands.set(n, end)));
				}],
				["a reload", () => (deckhand = ready(agent, (pi = loaded(new StandInPi(), pi)), again, `2.0.${++loads % 2}`))],
			];
			const why = () => `seed ${seed}, round ${round}: ${log.join(", ")}`;
			for (let n = 0; n < 70; n++) {
				const [what, does] = steps[random(steps.length)];
				log.push(what), happened.add(what), await does();
				await askAgain();
				if (random(3)) await settle(random(5));
			}
			await engine.does({ do: "cuts", to_client: 1e9 });
			for (const end = Date.now() + 30_000; asks.size; await askAgain(), await settle(2)) wakes(agent), assert.ok(Date.now() < end, `an answer to each prompt; ${why()}`);
			let isOver = false;
			void Promise.all(under).then(() => (isOver = true));
			await comes(() => (wakes(agent), isOver), `an end of all; ${why()}`);
			if (pi.turn) (pi.turn = false), void reports(ended);
			const told = async () => (await engine.shown(shown)).filter((count) => count).sort((one, other) => one - other);
			for (const end = Date.now() + 30_000; (await told()).length < news || engine.facts.length < said.length || shown.length < engine.news.size; await engine.later()) {
				wakes(agent), deckhand.offers(true), model(), await settle(2);
				assert.ok(Date.now() < end, `the last news and facts (${await told()} of ${news}, ${engine.facts.length} of ${said.length}, ${shown.length} of ${engine.news.size}); ${why()}`);
			}
			assert.equal(await agent.ends(10_000), true);
			await engine.settles();
			assert.deepEqual(await told(), Array.from({ length: news }, (_, n) => n + 1), `news; ${why()}`);
			assert.equal(new Set(shown).size, shown.length, `a piece twice; ${why()}`);
			assert.equal(engine.ran("agent.report").filter((it) => it.conversation.resumed !== undefined).length, 1, `the conversation begins once; ${why()}`);
			assert.equal(new Set(typed).size, typed.length, `a prompt twice; ${why()}`);
			assert.deepEqual(engine.facts, said, `facts; ${why()}`);
			for (const [n, end] of commands) {
				const times = engine.ran("tab.close").filter(({ tab }) => tab === `tab_${n}`).length;
				assert.ok(end === "ok" || end === "done" ? times === 1 : end === "not_run" ? times === 0 : times <= 1, `${n}: ${end}, done ${times} times; ${why()}`);
			}
		}
		assert.equal(happened.size, 15, "each of these happened");
	});
