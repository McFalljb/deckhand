// Deckhand's link in Pi (lib/core) against a tiny core on a real socket: what the core asks, what it tells, what is reported, and
// each way in which two steps can go wrong. The core's own engine is in engine.test.ts.

import "../subagent-env.ts";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { agentOf, type Agent, type Pi } from "../../lib/core/agent.ts";
import { CALLS_MAX, No } from "../../lib/core/calls.ts";
import { FACTS_MAX } from "../../lib/core/reports.ts";
import { writeMessage } from "../../lib/core/shared/net/frames.ts";
import { FRAME_BYTES_MAX, HEADER_BYTES, type Fact } from "../../lib/core/shared/net/protocol.ts";
import { Cutter, WAITING_BYTES_MAX } from "../../lib/core/socket.ts";
import { agentAt, comes, CONVERSATION, prompt, randomly, ready, refused, SEEDS, settle, StandInPi, StandInRegistry, TinyCore, TOKEN, TOOLS, wakes } from "./core.ts";

function begins(t: TestContext): { core: TinyCore; agent: Agent; pi: StandInPi } {
	const core = new TinyCore(), agent = agentAt(core.path);
	t.after(async () => (core.close(), await agent.ends(0)));
	return { core, agent, pi: new StandInPi() };
}
const began = (text: string): Fact => ({ fact: "turn_began", prompt: text }) as Fact;
const ended: Fact = { fact: "turn_ended", result: "finished" } as Fact;

test("the hello waits for the tools, and says which are there; the first report waits until Pi is ready", async (t) => {
	const { core, agent, pi } = begins(t);
	const deckhand = agent.loads(pi), registry = new StandInRegistry(["read", "wait", "page_open", "bg_shell"], ["bg_shell"]);
	await settle();
	assert.equal(core.links.length, 0);
	deckhand.registered("2.0.0", TOOLS, registry);
	await comes(() => core.links.length === 1);
	assert.deepEqual(core.link.hello.client, { kind: "integration", token: TOKEN, integration: { harness: "pi", version: "2.0.0", tools: ["wait", "page_open"], failed: ["bg_shell"], abilities: ["prompt", "notices"] } });
	await comes(() => !registry.on.includes("page_open"));
	assert.deepEqual(registry.on, ["read", "wait", "bg_shell"], "what the core doesn't offer is off, and what isn't ours stays");
	assert.equal(core.reports.length, 0, "nothing is said before Pi is ready");
	deckhand.ready(CONVERSATION);
	await core.linked();
	assert.deepEqual(core.reports, [{ type: "agent.report", conversation: CONVERSATION, facts: pi.now() }]);

	// another offer with the next welcome; what the user has switched off stays off
	registry.activate(["read", "bg_shell"]);
	core.commands = ["state.get", "wait", "browser.read"];
	core.lose();
	await core.linked(1);
	assert.deepEqual(registry.on, ["read", "bg_shell", "page_open"]);
	assert.deepEqual(core.reports[1].conversation, { conversation: "conv_a" }, "`resumed` is said until it was answered");
});

test("prompts that come early wait until Pi is ready, in their order, not more than so many, and only while their link is there", async (t) => {
	const { core, agent, pi } = begins(t);
	const deckhand = agent.loads(pi);
	deckhand.registered("2.0.0", TOOLS, new StandInRegistry([]));
	await comes(() => core.links.length === 1);
	core.asks(100, prompt(100));
	await settle();
	core.lose(); // (whoever asked says that it wasn't done, or asks again)
	await comes(() => core.links.length === 2);
	for (let n = 1; n <= CALLS_MAX + 1; n++) core.asks(n, prompt(n));
	await comes(() => core.answered(CALLS_MAX + 1).length);
	assert.deepEqual([pi.typed, (core.answered(CALLS_MAX + 1)[0] as any).refusal.code], [[], "busy"]);
	deckhand.ready(CONVERSATION);
	await comes(() => core.answered(CALLS_MAX).length);
	assert.deepEqual(pi.typed, Array.from({ length: CALLS_MAX }, (_, n) => `prompt ${n + 1}`));
});

test("a prompt is typed once, whatever is lost; what did nothing can be asked again, and what nobody knows can't", async (t) => {
	const { core, agent, pi } = begins(t);
	const code = async (call: number) => {
		await comes(() => core.answered(call).length, `the answer to ${call}`);
		const [it] = core.answered(call);
		return it.end === "ok" ? "ok" : it.refusal.code;
	};
	let goes = () => {}, throws: Error | null = null;
	pi.prompt = async ({ text }) => {
		if (throws) throw throws;
		pi.typed.push(text);
		await new Promise<void>((done) => (goes = done));
	};
	ready(agent, pi);
	const first = await core.linked();
	core.asks(1, prompt(1));
	await comes(() => pi.typed.length);
	// while it is being done, everything else is read and done
	assert.equal((await agent.run("state.get", {} as never)).end, "ok");
	core.asks(2, { do: "interrupt" });
	assert.equal(await code(2), "unsupported");
	core.restart();
	await core.linked(1);
	core.asks(11, prompt(1));
	await settle();
	goes();
	assert.equal(await code(11), "already_done");
	assert.ok(!first.heard.some((it) => it.type === "answer" && it.call === 1) && core.answered(1).length === 0, "an answer is for the link that asked");
	throws = new No("not_now", "a dialog is open");
	core.asks(12, prompt(2));
	assert.equal(await code(12), "not_now");
	throws = new Error("something broke in the middle");
	core.asks(13, prompt(2));
	assert.equal(await code(13), "interrupted");
	throws = null;
	core.asks(14, prompt(2));
	assert.equal(await code(14), "interrupted");
	assert.deepEqual(pi.typed, ["prompt 1"]);
});

test("a reload in the middle of a report, of calls and of news: the old extension does nothing more, and nothing is lost", async (t) => {
	const { core, agent, pi } = begins(t);
	let reloaded = () => {};
	pi.prompt = ({ text }) => (pi.typed.push(text), new Promise(() => {}));
	pi.reload = () => new Promise<void>((done) => (reloaded = done));
	const old = ready(agent, pi);
	await core.linked();
	core.happens(1, 2);
	await comes(() => pi.queue.length === 1);
	core.asks(1, prompt(1));
	core.asks(2, { do: "reload" });
	await comes(() => pi.typed.length);
	void old.report([began("before the reload")]);

	const next = new StandInPi(), registry = new StandInRegistry(["wait", "page_open", "bg_shell"]);
	const deckhand = agent.loads(next);
	assert.deepEqual(old.shows(pi.queue[0].way), [], "what the old one still shows isn't said");
	assert.deepEqual(await old.report([began("too late")], { takesNews: true }), { reply: null, news: null });
	assert.deepEqual(await old.run("state.get", {} as never), { end: "not_run", why: "changed" });
	old.ready(CONVERSATION);
	await comes(() => core.answered(1).length);
	assert.equal((core.answered(1)[0] as any).refusal.code, "interrupted");
	deckhand.registered("2.0.1", TOOLS, registry);
	await settle();
	assert.equal(core.answered(2).length, 0, "it isn't over yet");
	assert.equal(core.links.length, 1, "and its link stays until it is");
	deckhand.ready({ conversation: "conv_a" });
	reloaded();
	await comes(() => core.answered(2).length);
	assert.equal(core.answered(2)[0].end, "ok");
	await core.linked(1);
	assert.equal((core.link.hello.client as any).integration.version, "2.0.1", "the core knows the new one by a hello of its own");
	next.model(deckhand);
	assert.deepEqual([next.shown, pi.shown, core.knows.turns], [[1, 2], [], ["began before the reload"]]);
	assert.deepEqual(core.knows.began, ["conv_a"], "it is the same conversation");
	assert.equal(agentOf("nobody has this name"), null);
});

test("news that a wait or a report was asked for reaches the model, also if a reload comes before the answer", async (t) => {
	const { core, agent, pi } = begins(t);
	const old = ready(agent, pi);
	await core.linked();
	const waits = old.wait();
	await settle();
	const next = new StandInPi(), deckhand = agent.loads(next);
	deckhand.ready({ conversation: "conv_a" });
	core.happens(1);
	assert.equal((await waits).way, null);
	await comes(() => next.queue.length);
	next.model(deckhand);
	assert.deepEqual(next.shown, [1]);
});

test("news right behind the answer to the first report is for this conversation", async (t) => {
	const { core, agent, pi } = begins(t);
	core.does = () => (core.link.socket.cork(), { end: "ok", reply: {} as never });
	ready(agent, pi);
	await core.linked();
	core.happens(1);
	core.link.socket.uncork(); // (both in one piece)
	await comes(() => pi.queue.length);
});

test("news: a wait and a notice share one place; it counts when it is shown, and what comes again is confirmed and not shown", async (t) => {
	const { core, agent, pi } = begins(t);
	const deckhand = ready(agent, pi);
	await core.linked();
	core.happens(1, 2);
	await comes(() => pi.queue.length);
	await settle();
	assert.equal(core.seen, 0, "that Pi was handed it says nothing");
	core.lose(); // (the core hasn't heard that it was shown, and gives it again)
	await core.linked(1);
	const waits = deckhand.wait();
	await comes(() => core.seen === 0 && core.did.size > 2);
	pi.model(deckhand);
	const { ended: got, way } = await waits;
	assert.ok(got.end === "ok");
	assert.deepEqual([got.reply.news.map(({ seq }) => seq), pi.shown], [[1, 2], [1, 2]]);
	assert.deepEqual(deckhand.shows(way!), [], "the notice was first, so the answer of the wait leaves it out");
	await comes(() => core.seen === 2);

	// the user stops the turn that would have shown it: it begins no other by itself, and goes with the next
	core.happens(3);
	await comes(() => pi.queue.length);
	deckhand.fails(pi.queue.shift()!.way), deckhand.offers();
	await settle();
	assert.deepEqual([pi.queue, core.seen], [[], 2]);
	const { news } = await deckhand.report([began("next")], { takesNews: true });
	assert.deepEqual(news!.news.map(({ seq }) => seq), [3]);
	assert.deepEqual([deckhand.shows(news!.way), deckhand.shows(news!.way), deckhand.shows(9999)], [[3], [3], null]);
	await comes(() => core.seen === 3);
});

test("what was seen while the link was gone arrives, in its order, after how it was before", async (t) => {
	const { core, agent, pi } = begins(t);
	const deckhand = ready(agent, pi);
	pi.running = ["task_1"];
	void deckhand.report([{ fact: "task_began", task: "task_1", kind: "command", title: "build" } as Fact]);
	await comes(() => core.knows.tasks.size);
	core.lose();
	void deckhand.report([began("alone")]);
	void deckhand.report([{ fact: "task_ended", task: "task_1", result: "failed" } as Fact]);
	void deckhand.report([ended]);
	pi.running = [];
	await comes(() => core.knows.turns.length === 2);
	assert.deepEqual([core.knows.turns, core.knows.ended], [["began alone", "ended finished"], ["task_1: failed"]]);
	assert.equal(core.reports.at(-1)!.facts[0].fact, "now");

	// what is left of one conversation goes before the next begins, in a report of its own
	core.lose();
	void deckhand.report([began("in the first")]);
	deckhand.conversation({ conversation: "conv_b", resumed: false });
	void deckhand.report([began("in the second")]);
	await comes(() => core.knows.turns.length === 4);
	assert.deepEqual(core.reports.slice(-2).map((it) => [it.conversation!.conversation, it.facts.filter((fact) => fact.fact === "turn_began").map((fact) => (fact as any).prompt)]), [["conv_a", ["in the first"]], ["conv_b", ["in the second"]]]);
	assert.deepEqual(core.knows.began, ["conv_a", "conv_b"]);
});

test("a core that is away for long: not everything is kept, and a turn's end is kept rather than an output", async (t) => {
	const { core, agent, pi } = begins(t);
	core.isSilent = true;
	const deckhand = ready(agent, pi);
	void deckhand.report([began("long")]);
	for (let n = 0; n < FACTS_MAX + 50; n++) void deckhand.report([{ fact: "context", used: n } as unknown as Fact]);
	core.isSilent = false;
	core.lose();
	wakes(agent);
	await comes(() => core.knows.turns.length === 1);
	assert.equal(core.reports[0].facts.length, 1 + FACTS_MAX);
});

test("a report that is refused isn't said for ever, and Pi hears why", async (t) => {
	const { core, agent, pi } = begins(t);
	const deckhand = ready(agent, pi);
	await core.linked();
	core.does = (command) => (command.type === "agent.report" && command.facts.some((it) => it.fact === "turn_began") ? refused("bad_argument") : { end: "ok", reply: {} as never });
	void deckhand.report([began("wrong")]);
	await comes(() => pi.refusals.length);
	void deckhand.report([ended]);
	await comes(() => core.knows.turns.length);
	assert.deepEqual([core.knows.turns, pi.refusals], [["ended finished, and none ran"], ["bad_argument"]]);
	// somebody else speaks for this agent now: until the next link nothing more is said
	core.does = () => refused("not_now");
	void deckhand.report([ended]);
	await comes(() => pi.refusals.length === 2);
	const { size } = core.did;
	void deckhand.report([ended]);
	await settle();
	assert.equal(core.did.size, size);
});

test("a command ends once: done over a lost link, sent anew only if it never ran, unknown if nobody can tell, and never after its time", async (t) => {
	const { core, agent, pi } = begins(t);
	const deckhand = ready(agent, pi);
	await core.linked();
	const run = (ms?: number) => deckhand.run("state.get", {} as never, { ms });
	let times = 0;
	core.does = (command) => {
		if (command.type === "state.get" && times++ === 0) core.lose();
		return { end: "ok", reply: { n: times } as never };
	};
	assert.deepEqual([await run(), times], [{ end: "ok", reply: { n: 1 } }, 1], "it ran, and its answer was lost");
	core.does = () => ({ end: "refused", refusal: { code: "interrupted", message: "" } }) as never;
	assert.equal((await run()).end, "unknown");
	core.does = () => null;
	const given = new AbortController(), waits = deckhand.run("state.get", {} as never, { signal: given.signal });
	await settle();
	core.does = () => ({ end: "ok", reply: {} as never });
	given.abort();
	assert.equal((await waits).end, "unknown");
	await comes(() => [...core.did.values()].some(({ command }) => command.type === "request.cancel"), "the word that nobody waits any more");
	core.close(), await settle();
	assert.deepEqual(await run(30), { end: "not_run", why: "offline" }, "it was never sent");
});

test("a socket that is gone before its link knows it: a command waits for the next one, and Pi goes on meanwhile", async (t) => {
	const { core, agent, pi } = begins(t), deckhand = ready(agent, pi);
	await core.linked();
	(agent as any).link.socket.isOpen = () => false;
	let isOver = false, wasEarly = false;
	const run = deckhand.run("state.get", {} as never, { ms: 5000 }).finally(() => (isOver = true));
	setTimeout(() => ((wasEarly = !isOver), core.lose()), 20);
	assert.deepEqual([(await run).end, wasEarly], ["ok", true]);
});

test("a core that reads nothing, or says what can't be: the link ends, with a bound in bytes", async (t) => {
	const { core, agent, pi } = begins(t);
	const deckhand = ready(agent, pi);
	const link = await core.linked();
	link.socket.pause();
	const text = "x".repeat(4 << 20);
	const all = Array.from({ length: Math.ceil(WAITING_BYTES_MAX / text.length) + 4 }, () => deckhand.run("state.get", { text } as never, { ms: 1000 }));
	core.does = () => ({ end: "ok", reply: {} as never });
	await comes(() => core.links.length === 2, "another link");
	link.socket.destroy();
	await Promise.all(all); // (so much at once is too much for each link)
	const head = Buffer.alloc(HEADER_BYTES);
	head.writeUInt32LE(FRAME_BYTES_MAX + 1, 5);
	for (const bytes of [head, writeMessage({ type: "result", id: "req_x_y_1", serial: 77, result: {} } as never), Buffer.from("{\"type\":\"welcome\"}\n".repeat(20))]) {
		const { no, socket } = await core.linked();
		socket.write(bytes);
		await core.linked(no);
	}
});

test("a token that isn't good any more: it isn't tried again and again, and commands say that they never ran", async (t) => {
	const { core, agent, pi } = begins(t);
	const states: string[] = [], hears: Pi = Object.assign(pi, { changed: ({ is }: { is: string }) => void states.push(is) });
	core.isSilent = true;
	const deckhand = ready(agent, hears as StandInPi);
	await comes(() => core.links.length === 1);
	core.says({ type: "refused", refusal: { code: "unknown_token", message: "" } });
	await comes(() => states.at(-1) === "unpaired");
	assert.deepEqual(await deckhand.run("state.get", {} as never), { end: "not_run", why: "offline" });
	assert.deepEqual([await agent.ends(), core.links.length], [false, 1]);
});

test("two agents in one program: when one loses its link, the other never notices", async (t) => {
	const { core, agent, pi } = begins(t), other = begins(t);
	const one = ready(agent, pi), two = ready(other.agent, other.pi);
	const both = await Promise.all([core.linked(), other.core.linked()]);
	core.lose();
	void one.report([began("one")]);
	void two.report([began("two")]);
	other.core.happens(1);
	await comes(() => core.knows.turns.length && other.core.knows.turns.length);
	assert.deepEqual([core.knows.turns, other.core.knows.turns, other.core.links.length, pi.queue.length], [["began one"], ["began two"], 1, 0]);
	assert.equal(both[1].socket.destroyed, false);
	// who is who: by the place that its starter gave to this very process
	const place = { socket: core.path, token: TOKEN };
	assert.equal(agentOf("child", { ...place, pid: process.pid + 1 }), null, "a child doesn't speak for its parent");
	assert.equal(agentOf("again", { ...place, pid: process.pid }), agent);
	assert.notEqual(agentOf("again", { ...place, token: `${TOKEN}2`, pid: process.pid }), agent);
	await agentOf("again")!.ends(0);
	assert.equal(agentOf("again"), null);
});

test("events: after a lost link it asks for those since the last, and holds what comes before the pong by its place", async (t) => {
	const { core, agent, pi } = begins(t);
	const deckhand = ready(agent, pi), heard: unknown[] = [];
	await core.linked();
	const happens = (seq: number) => core.says({ type: "event", place: { epoch: 1, seq }, event: {} });
	deckhand.listen({ events: ["command"] } as never, (it) => heard.push(it === "missed" ? it : it.place.seq));
	await comes(() => core.link.heard.some((it) => it.type === "ping"));
	happens(1);
	await comes(() => heard.length === 1);
	core.holdsPongs = true;
	core.lose();
	await comes(() => core.links.length === 2);
	await comes(() => core.link.heard.some((it) => it.type === "ping"));
	const asked = core.link.heard.findIndex((it) => it.type === "events.subscribe");
	assert.deepEqual((core.link.heard[asked] as any).since, { epoch: 1, seq: 1 });
	const ping = core.link.heard.slice(asked).find((it) => it.type === "ping") as { n: number };
	for (const seq of [4, 2, 3, 1]) happens(seq);
	await settle();
	assert.deepEqual(heard, [1]);
	core.says({ type: "pong", n: ping.n });
	happens(5);
	await comes(() => heard.length === 5);
	core.says({ type: "missed", to: { epoch: 1, seq: 9 } });
	happens(10);
	await comes(() => heard.length === 7);
	assert.deepEqual(heard, [1, 2, 3, 4, 5, "missed", 10]);
});

test("a Pi with one prompt and one turn: it has said all when it ends, it ends by itself, and a dead core holds it 2 s at most", { timeout: 60_000 }, async (t) => {
	const { core } = begins(t);
	const lives = (path: string, ...says: string[]) => {
		const child = spawn(process.execPath, [join(import.meta.dirname, "short_life.ts"), path, ...says], { stdio: ["ignore", "pipe", "inherit"], timeout: 30_000 });
		t.after(() => child.kill("SIGKILL"));
		return new Promise<string>((done) => {
			let said = "";
			child.stdout.on("data", (text) => (said += text));
			child.on("close", (code) => done(`${code} ${said}`));
		});
	};
	assert.equal(await lives(core.path), "0 told\n");
	assert.deepEqual([core.knows.turns, core.knows.turn], [["began one prompt", "ended finished"], false]);
	assert.equal(await lives(core.path, "left"), "0 left\n", "also if it says nothing of its end");
	core.isSilent = true;
	const from = performance.now();
	assert.equal(await lives(core.path), "0 not told\n");
	assert.ok(performance.now() - from >= 1900, "it has waited for the answer");
	assert.equal(await lives(`${core.path}.none`), "0 not told\n");
});

test("the bytes of any run, cut at every place, are the same messages", () => {
	const messages = ["", "é😀".repeat(9), "x".repeat(300)].map((text) => writeMessage({ type: "ping", n: 1, text } as never));
	const all = Buffer.concat(messages), whole = messages.map((it) => Buffer.from(it).toString("hex"));
	const cut = (...pieces: Uint8Array[]) => {
		const cutter = new Cutter();
		return pieces.flatMap((piece) => cutter.add(Buffer.from(piece))!).map((it) => Buffer.from(it).toString("hex"));
	};
	for (let at = 0; at <= all.length; at++) assert.deepEqual(cut(all.subarray(0, at), all.subarray(at)), whole);
	assert.deepEqual(cut(...Array.from(all, (_, at) => all.subarray(at, at + 1))), whole);
});

for (const seed of SEEDS)
	test(`whatever happens (seed ${seed}): each prompt is typed once, each piece of news shown once, each command done once, and the core knows how it is`, { timeout: 120_000 }, async (t) => {
		const random = randomly(seed), happened = new Set<string>();
		for (let round = 0; round < 12; round++) {
			const { core, agent, pi: first } = begins(t);
			const typed: string[] = [], shown: number[] = [], turns: string[] = [], commands = new Map<string, { did: number; ended?: string }>();
			const log: string[] = [], loaded = (pi: StandInPi, old?: StandInPi) => {
				if (old) [pi.turn, pi.running] = [old.turn, [...old.running]];
				pi.prompt = async ({ text }) => {
					if (random(4) === 0) throw new No("not_now", "not now");
					typed.push(text);
					if (random(2)) await settle(random(4));
				};
				return pi;
			};
			let pi = loaded(first), deckhand = ready(agent, pi), news = 0, tasks = 0, calls = 0;
			const asks = new Map<number, { call: number; link: number }>(), under: Promise<unknown>[] = [];
			core.does = (command) => {
				const name = (command as unknown as { name?: string }).name;
				if (name) commands.get(name)!.did++;
				if (random(12) === 0) core.lose();
				return { end: "ok", reply: {} as never };
			};
			/** The core asks again whatever wasn't answered on its link, and what was refused. */
			const askAgain = () => {
				for (const [delivery, { call, link }] of asks) {
					const [answer] = core.answered(call);
					if (answer && (answer.end === "ok" || answer.refusal.code !== "not_now")) asks.delete(delivery);
					else if (core.links.length && (answer || link !== core.link.no) && core.link.speaks && !core.link.socket.destroyed) asks.set(delivery, { call: ++calls, link: core.link.no }), core.asks(calls, prompt(delivery));
				}
			};
			const waits = async () => {
				const by = deckhand, of = pi, { way } = await by.wait({}, { ms: 400 });
				if (way !== null && pi === of) shown.push(...by.shows(way)!);
			};
			const steps: [string, () => void][] = [
				["a link is lost", () => core.lose()],
				["the core is killed", () => core.restart()],
				["it dials", () => wakes(agent)],
				["news", () => core.happens(++news)],
				["news in a row", () => core.happens(++news, ++news)],
				["the model is asked", () => (pi.model(deckhand), shown.push(...pi.shown.splice(0)))],
				["the user stops it", () => pi.queue.length && deckhand.fails(pi.queue.shift()!.way)],
				["it is offered again", () => deckhand.offers(true)],
				["a wait", () => under.push(waits())],
				["a prompt", () => asks.set(typed.length + asks.size + 1000 * ++calls, { call: 0, link: 0 })],
				["a turn", () => {
					const by = deckhand, of = pi, facts = pi.turn ? [ended] : [began(`${turns.length}`)];
					turns.push((pi.turn = !pi.turn) ? `began ${turns.length}` : "ended finished");
					const said = by.report(facts, { takesNews: pi.turn && random(2) === 0 });
					under.push(said.then(({ news }) => news && pi === of && shown.push(...by.shows(news.way)!)));
				}],
				["a task", () => {
					const task = pi.running.pop();
					if (!task) pi.running.push(`task_${++tasks}`);
					void deckhand.report([(task ? { fact: "task_ended", task, result: "finished" } : { fact: "task_began", task: pi.running[0], kind: "command", title: "t" }) as Fact]);
				}],
				["a command", () => {
					const name = `command ${commands.size}`, it: { did: number; ended?: string } = { did: 0 };
					commands.set(name, it);
					under.push(deckhand.run("state.get", { name } as never, { ms: random(5) ? 15_000 : random(20) }).then(({ end }) => (it.ended = end)));
				}],
				["a reload", () => {
					deckhand = agent.loads((pi = loaded(new StandInPi(), pi)));
					deckhand.registered("2.0.0", TOOLS, new StandInRegistry([]));
					deckhand.ready({ conversation: "conv_a" });
				}],
			];
			for (let n = 0; n < 60; n++) {
				const [what, does] = steps[random(steps.length)];
				log.push(what), happened.add(what), does();
				askAgain();
				if (random(3)) await settle(random(5));
			}
			const why = () => `seed ${seed}, round ${round}: ${log.join(", ")}`;
			await comes(() => (wakes(agent), askAgain(), asks.size === 0), `an answer to each prompt; ${why()}`);
			let isOver = false;
			void Promise.all(under).then(() => (isOver = true));
			await comes(() => (wakes(agent), isOver), `an end of all; ${why()}`);
			if (pi.turn) (pi.turn = false), turns.push("ended finished"), void deckhand.report([ended]);
			await comes(() => {
				wakes(agent), deckhand.offers(true), pi.model(deckhand), shown.push(...pi.shown.splice(0));
				return core.seen === news && core.knows.turns.length >= turns.length;
			}, `the last news and turns (${core.seen} of ${news}, ${core.knows.turns.length} of ${turns.length}); ${why()}`);
			await settle();
			assert.deepEqual([...shown].sort((a, b) => a - b), Array.from({ length: news - core.notItsOwn }, (_, n) => core.notItsOwn + n + 1), `news; ${why()}`);
			assert.deepEqual(core.knows.began, ["conv_a"], `the conversation begins once; ${why()}`);
			assert.equal(new Set(typed).size, typed.length, `a prompt twice; ${why()}`);
			assert.deepEqual(core.knows.turns, turns, `turns; ${why()}`);
			assert.deepEqual([...core.knows.tasks], pi.running, `tasks; ${why()}`);
			assert.deepEqual(core.knows.ended, Array.from({ length: tasks - pi.running.length }, (_, n) => `task_${n + 1}: finished`), `ends; ${why()}`);
			for (const [name, { did, ended }] of commands) assert.ok(ended === "ok" ? did === 1 : ended === "not_run" ? did === 0 : did <= 1, `${name}: ${ended}, done ${did} times; ${why()}`);
			core.close();
			await agent.ends(0);
		}
		assert.equal(happened.size, 14, "each of these happened");
	});
