// Pi's link (lib/core): its parts by themselves, and against a core that is broken or isn't there. All that a real core does is in
// engine.test.ts.

import "../subagent-env.ts";
import assert from "node:assert/strict";
import { test, type TestContext } from "node:test";
import { agentOf } from "../../lib/core/agent.ts";
import { Calls } from "../../lib/core/calls.ts";
import { News } from "../../lib/core/news.ts";
import { FACTS_MAX } from "../../lib/core/reports.ts";
import { writeMessage } from "../../lib/core/shared/net/frames.ts";
import { FRAME_BYTES_MAX, HEADER_BYTES, type Fact, type Final, type News as Piece } from "../../lib/core/shared/net/protocol.ts";
import { Cutter, WAITING_BYTES_MAX } from "../../lib/core/socket.ts";
import { agentAt, Broken, comes, prompt, ready, settle, StandInPi, StandInRegistry, TOKEN, TOOLS, wakes } from "./core.ts";

function begins(t: TestContext, offers: string[] | null = ["wait", "tab.close"]) {
	const core = Object.assign(new Broken(t), { offers }), agent = agentAt(core.path);
	t.after(() => agent.ends(0));
	return { core, agent, pi: new StandInPi() };
}

test("tools are on while the core offers what they need; what the user has switched off stays off", async (t) => {
	const { core, agent, pi } = begins(t), registry = new StandInRegistry(["read", "wait", "page_open", "bg_shell"], ["bg_shell"]);
	const deckhand = agent.loads(pi);
	deckhand.registered("2.0.0", TOOLS, registry);
	await comes(() => !registry.on.includes("page_open"));
	assert.deepEqual(registry.on, ["read", "wait", "bg_shell"], "what the core doesn't offer is off, and what isn't ours stays");
	registry.activate(["read", "bg_shell"]);
	core.offers = ["wait", "browser.read"];
	core.lose();
	await comes(() => (wakes(agent), registry.on.includes("page_open")));
	assert.deepEqual(registry.on, ["read", "bg_shell", "page_open"]);
});

test("a core that says nothing for long: not everything is kept, and a turn's end is kept rather than an output", async (t) => {
	const { core, agent, pi } = begins(t, null), deckhand = ready(agent, pi);
	void deckhand.report([{ fact: "turn_began", prompt: "long" } as Fact]);
	for (let n = 0; n < FACTS_MAX + 50; n++) void deckhand.report([{ fact: "context", used: n } as unknown as Fact]);
	await comes(() => core.links.length);
	core.offers = [];
	core.lose();
	await comes(() => (wakes(agent), core.link.heard.length > 1));
	const { facts } = core.link.heard[1].command;
	assert.deepEqual([facts.length, facts[1].fact], [1 + FACTS_MAX, "turn_began"]);
});

test("a core that reads nothing, or says what can't be: the link ends, with a bound in bytes", async (t) => {
	const { core, agent, pi } = begins(t), deckhand = ready(agent, pi), linked = (n: number) => comes(() => core.links.length === n && core.link.heard.length > 1, `link ${n}`);
	await linked(1);
	core.link.socket.pause();
	const text = "x".repeat(4 << 20);
	const all = Array.from({ length: Math.ceil(WAITING_BYTES_MAX / text.length) + 4 }, () => deckhand.run("tab.close", { text } as never, { ms: 1000 }));
	await comes(() => core.links.length === 2, "another link");
	core.links[0].socket.destroy();
	await Promise.all(all); // (so much at once is too much for each link)
	core.lose();
	const head = Buffer.alloc(HEADER_BYTES);
	head.writeUInt32LE(FRAME_BYTES_MAX + 1, 5);
	for (const bytes of [head, writeMessage({ type: "result", id: "req_x_y_1", serial: 77, result: {} } as never), Buffer.from("{\"type\":\"welcome\"}\n".repeat(20))]) {
		const no = core.links.length;
		await comes(() => (wakes(agent), core.links.length > no && core.link.heard.length > 1));
		const { socket } = core.link;
		socket.write(bytes);
		await comes(() => socket.destroyed);
	}
});

test("events that come before the pong are held by their place", async (t) => {
	const { core, agent, pi } = begins(t), deckhand = ready(agent, pi), heard: (string | number)[] = [];
	core.pongs = false;
	deckhand.listen({ events: ["command"] } as never, (it) => heard.push(it === "missed" ? it : it.place.seq));
	const pings = () => core.link?.heard.filter((it) => it.type === "ping") ?? [], happens = (...seqs: number[]) => seqs.forEach((seq) => core.says({ type: "event", place: { epoch: 1, seq }, event: {} }));
	await comes(() => pings().length);
	happens(4, 2, 3, 1);
	await settle();
	assert.deepEqual(heard, ["missed"]);
	core.says({ type: "pong", n: pings()[0].n });
	happens(5, 5, 4);
	core.says({ type: "missed", to: { epoch: 1, seq: 9 } });
	happens(9, 10);
	await comes(() => heard.length === 8);
	assert.deepEqual(heard, ["missed", 1, 2, 3, 4, 5, "missed", 10]);
	deckhand.listen(null);
	await comes(() => core.link.heard.at(-1).type !== "command" && core.link.heard.some((it) => it.type === "events.unsubscribe"));
	assert.equal(core.link.heard.at(-1).type, "events.unsubscribe", "nobody needs to know when that was read");
});

test("a program that ends waits 2 s at most for a core that says nothing, also if it is just connecting", async (t) => {
	const { core, agent, pi } = begins(t, null);
	ready(agent, pi);
	const from = performance.now();
	assert.equal(await agent.ends(), false);
	const ms = performance.now() - from;
	assert.ok(ms >= 1900 && ms < 5000, `${ms} ms`);
	assert.equal(core.links.length, 1);
});

test("a wait and a command end when their time is up, also without a link", { timeout: 20_000 }, async (t) => {
	const { core, agent, pi } = begins(t, null), from = performance.now();
	const deckhand = ready(agent, pi), { ended, way } = await deckhand.wait({ timeout_ms: 40 });
	assert.deepEqual([ended, way], [{ end: "not_run", why: "offline" }, null]);
	assert.deepEqual(await deckhand.run("tab.close", {} as never, { ms: 40 }), ended);
	assert.ok(performance.now() - from < 5000 && core.links.length < 2);
});

test("an agent is found by its name only: another name never ends it, and whoever is replaced does nothing more at once", async (t) => {
	const { core, agent, pi } = begins(t), place = { socket: core.path, token: TOKEN, pid: process.pid }, deckhand = ready(agent, pi);
	assert.equal(agentOf("child", { ...place, pid: process.pid + 1 }), null, "a child doesn't speak for its parent");
	const first = agentOf("again", place)!, its = new StandInPi(), old = ready(first, its);
	assert.deepEqual([agentOf("again", place) === first, first === agent], [true, false]);
	const second = agentOf("again", { ...place, token: `${TOKEN}2` })!;
	assert.deepEqual([agentOf("again") === second, second === first], [true, false]);
	assert.deepEqual(await old.run("tab.close", { tab: "tab_1" } as never), { end: "not_run", why: "changed" });
	await second.ends(0);
	assert.equal(agentOf("again"), null);
	assert.equal((await deckhand.run("tab.close", { tab: "tab_1" } as never)).end, "ok", "the one of another name is still there");
});

test("a refusal by a later copy of this file is one: nothing was done, and the prompt can be asked again", async () => {
	const copy: typeof import("../../lib/core/calls.ts") = await import(`../../lib/core/calls.ts?${"copy"}`);
	const answers: Final[] = [], typed: string[] = [], calls = new Calls((_, __, answer) => answers.push(answer));
	let refuses = true;
	calls.begins({ prompt: ({ text }) => { if (refuses) throw new copy.No("not_now", "a dialog is open"); typed.push(text); } });
	for (const call of [1, 2]) {
		calls.came({ link: 1, call, what: prompt(1) as never });
		await comes(() => answers.length === call);
		refuses = false;
	}
	assert.deepEqual([(answers[0] as any).refusal.code, answers[1].end, typed], ["not_now", "ok", ["prompt 1"]]);
});

test("news: old ways go when there are too many, also those that nobody asked for; another conversation remembers nothing of the one before", () => {
	const seen: number[] = [], news = new News((upto) => seen.push(upto)), piece = (seq: number) => ({ seq }) as Piece;
	const held = news.came([piece(1), piece(2)]), first = news.goes(held).way;
	for (let n = 0; n < 1000; n++) news.goes(held);
	assert.equal(news.shows(first), null);
	news.shows(news.goes([piece(2)]).way); // (one before it wasn't shown, so nothing can be said)
	news.anew();
	assert.equal((news as any).above.size, 0);
	news.shows(news.goes(news.came([piece(3)])).way);
	assert.deepEqual(seen, [3]);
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
