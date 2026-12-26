// Deckhand's link in Pi (lib/core) against the core's real engine, behind a real socket: `deckhand-bridge`, whose lines stand at the
// head of crates/deckhand-client/examples/deckhand-bridge.rs. Both programs have to be built, so this runs with the page's tests
// (`npm test` in web/), and not with Pi's.

import "../subagent-env.ts";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { test, type TestContext } from "node:test";
import type { Agent } from "../../lib/core/agent.ts";
import type { Fact } from "../../lib/core/shared/net/protocol.ts";
import { agentAt, comes, CONVERSATION, randomly, ready, SEEDS, settle, StandInPi, TOKEN, wakes } from "./core.ts";

type Line = { is: string; link?: number; request?: string; command?: any; why?: string };
/** (It shows somebody something. Of a command that nobody could notice the next core says that it never ran.) */
const DONE = { views: { tabs: {} }, then: { how: "done", reply: {} } };

class Engine {
	readonly said: Line[] = [];
	readonly path = join(mkdtempSync("/tmp/dhe"), "s");
	private readonly child;
	private told = 0;
	private wasDone = 0;
	constructor(t: TestContext) {
		const built = join(import.meta.dirname, "../../../../target/debug");
		this.child = spawn(join(built, "examples/deckhand-bridge"), [join(built, "deckhand-sim"), this.path], { stdio: ["pipe", "pipe", "inherit"] });
		this.child.on("error", (why) => this.said.push({ is: "wrong", why: why.message }));
		createInterface({ input: this.child.stdout }).on("line", (text) => {
			const line: Line = JSON.parse(text);
			this.wasDone += Number(line.is === "done");
			this.said.push(line);
		});
		// (it ends with its input, also when this program is killed)
		t.after(() => (this.child.kill(), rmSync(join(this.path, ".."), { recursive: true, force: true })));
	}
	async does(line: object): Promise<void> {
		const nth = ++this.told;
		this.child.stdin.write(`${JSON.stringify(line)}\n`);
		await comes(() => this.wasDone >= nth || this.child.exitCode !== null, JSON.stringify(line));
		assert.deepEqual(this.said.filter(({ is }) => is === "wrong"), []);
	}
	async begins(peer: object = { kind: "agent", agent: "agt_1", level: "free" }, token = TOKEN): Promise<void> {
		await this.does({ do: "begin" });
		await this.does({ do: "comes", peer: { ...peer, token } });
		await this.does({ do: "plans", command: "agent.report", does: DONE });
		await this.does({ do: "plans", command: "tab.close", does: DONE });
	}
	/** What was done of this command. */
	ran(type: string): any[] { return this.said.flatMap((it) => (it.is === "runs" && it.command.type === type ? [it.command] : [])); }
	/** All facts that the core took, but for how it was on each link. */
	facts(): Fact[] { return this.ran("agent.report").flatMap(({ facts }) => facts.filter((it: Fact) => it.fact !== "now")); }
	links(): number { return this.said.filter(({ is }) => is === "opened").length; }
}
async function begins(t: TestContext, peer?: object) {
	const engine = new Engine(t), agent = agentAt(engine.path), pi = new StandInPi();
	t.after(() => agent.ends(0));
	await engine.begins(peer);
	return { engine, agent, pi };
}
/** It may read every file and hear of everything, as no agent here may. The link is the same, whoever it lets in. */
const SCRIPT = { kind: "script" };
function asScript(agent: Agent): Agent {
	(agent as any).link.world.client = (token: string) => ({ kind: "program", token });
	return agent;
}
const close = (n: number) => ({ tab: `tab_${n}` }) as never;

test("the engine takes the hello and the reports, and does what is asked", async (t) => {
	const { engine, agent, pi } = await begins(t);
	const deckhand = ready(agent, pi);
	await comes(() => engine.ran("agent.report").length);
	assert.deepEqual(engine.ran("agent.report"), [{ type: "agent.report", facts: pi.now(), conversation: CONVERSATION }]);
	assert.equal((await deckhand.run("tab.close", close(1))).end, "ok");
	void deckhand.report([{ fact: "turn_began", prompt: "last" } as Fact]);
	assert.equal(await agent.ends(), true);
	assert.deepEqual(engine.facts(), [{ fact: "turn_began", prompt: "last" }]);
});

test("a token that isn't this agent's: the engine refuses it, and it isn't tried again", async (t) => {
	const { engine, agent, pi } = await begins(t);
	await engine.begins(undefined, `${TOKEN}2`);
	assert.deepEqual(await ready(agent, pi).run("tab.close", close(1)), { end: "not_run", why: "offline" });
	await settle();
	assert.equal(engine.links(), 1);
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

for (const seed of SEEDS)
	test(`links cut after any byte, and cores killed (seed ${seed}): what is said to be done was done once, and each fact arrives once`, { timeout: 120_000 }, async (t) => {
		const { engine, agent, pi } = await begins(t), random = randomly(seed), ends = new Map<number, string>(), said: Fact[] = [];
		const deckhand = ready(agent, pi), under: Promise<unknown>[] = [];
		let kills = 0;
		for (let n = 1; n <= 120; n++) {
			const what = random(8);
			if (what === 0) await engine.does({ do: "cuts", [random(2) ? "to_client" : "from_client"]: random(1500) });
			if (what === 1 && ++kills) await engine.does({ do: "restart", keeps_store: true });
			if (what > 4) {
				said.push({ fact: "turn_began", prompt: `${n}` } as Fact);
				void deckhand.report(said.slice(-1));
			} else under.push(deckhand.run("tab.close", close(n)).then(({ end }) => ends.set(n, end)));
			if (random(2)) await settle(random(6));
			if (random(3) === 0) wakes(agent);
		}
		await comes(() => (wakes(agent), ends.size === under.length), "an end for each");
		assert.equal(await agent.ends(10_000), true);
		await settle();
		const done = engine.ran("tab.close").map(({ tab }) => tab as string);
		for (const [n, end] of ends) {
			const times = done.filter((tab) => tab === `tab_${n}`).length;
			assert.ok(end === "ok" || end === "done" ? times === 1 : end === "not_run" ? times === 0 : times <= 1, `seed ${seed}: ${n} ended as ${end}, done ${times} times`);
		}
		assert.ok([...ends.values()].filter((end) => end === "ok").length > ends.size / 2, "most are done");
		assert.ok(kills > 3 && engine.links() > 8, "links were lost and cores killed");
		assert.deepEqual(engine.facts(), said);
	});
