// What the tests of Pi's link share. `Engine` is the core's real engine behind a real socket: `deckhand-bridge`, whose lines stand at the
// head of crates/deckhand-client/examples/deckhand-bridge.rs. `Broken` does what no core does. Not a test file itself.

import "../subagent-env.ts";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer, type Socket } from "node:net";
import { join } from "node:path";
import { createInterface } from "node:readline";
import type { TestContext } from "node:test";
import { agentOf, type Agent, type Loaded, type Pi, type Registry, type Tool } from "../../lib/core/agent.ts";
import { readFrame, textOf, writeMessage } from "../../lib/core/shared/net/frames.ts";
import type { AgentRole, ConversationFact, Fact, News, Refusal } from "../../lib/core/shared/net/protocol.ts";
import { Cutter } from "../../lib/core/socket.ts";

export const TOKEN = ["hunt", "er2"].join("");
const tick = () => new Promise<void>((done) => setTimeout(done, 1));
/** Until it is so. Nothing here waits for less, or measures who is faster. */
export async function comes(is: () => unknown, what = "it"): Promise<void> {
	for (const end = Date.now() + 30_000; !is(); await tick()) assert.ok(Date.now() < end, `${what} never came`);
}
/** Whatever is under way over a socket is through, both ways. */
export const settle = async (turns = 12) => {
	for (let n = 0; n < turns; n++) await tick();
};
/** Numbers at random, by a seed. A seed proves no more than itself: CORE_SEEDS has more of them ("5,6"). */
export function randomly(seed: number): (below: number) => number {
	let at = Math.imul(seed, 0x9e3779b1) >>> 0;
	return (below) => ((at = (Math.imul(at, 1103515245) + 12345) >>> 0) >>> 8) % below;
}
export const SEEDS = [1, 2, 3, ...(process.env.CORE_SEEDS ?? "").split(",").filter(Boolean).map(Number)];

const folder = (t: TestContext, ends: () => void) => {
	const path = mkdtempSync("/tmp/dhc");
	t.after(() => (ends(), rmSync(path, { recursive: true, force: true })));
	return join(path, "s");
};
type Line = { is: string; link: number; n?: number; request?: string; text?: string; command?: any; why?: string; refusal?: Refusal };
/** (It shows somebody something. Of a command that nobody could notice the next core says that it never ran.) */
const DONE = { views: { tabs: {} }, then: { how: "done", reply: {} } };

export class Engine {
	readonly said: Line[] = [];
	/** What it told of, by its number. */
	readonly news = new Map<number, News["news"]>();
	readonly path;
	private readonly child;
	private told = 0;
	private wasDone = 0;
	private now = 0;
	constructor(t: TestContext) {
		const built = join(import.meta.dirname, "../../../../target/debug");
		// (it ends with its input, also when this program is killed)
		this.path = folder(t, () => this.child.kill());
		this.child = spawn(join(built, "examples/deckhand-bridge"), [join(built, "deckhand-sim"), this.path], { stdio: ["pipe", "pipe", "inherit"] });
		this.child.on("error", (why) => this.said.push({ is: "wrong", link: 0, why: why.message }));
		createInterface({ input: this.child.stdout }).on("line", (text) => {
			const line: Line = JSON.parse(text);
			this.wasDone += Number(line.is === "done");
			this.said.push(line);
			if (line.is !== "message" || !text.includes("news")) return;
			const message = JSON.parse(line.text!), answer = message.answer ?? message.result?.answer;
			for (const it of (message.news ?? answer?.reply?.news ?? answer?.reply?.answer?.reply?.news ?? []) as News[]) this.news.set(it.seq, it.news);
		});
	}
	/** `null`, or why it can't be. */
	async tries(line: object): Promise<string | null> {
		const nth = ++this.told;
		this.child.stdin.write(`${JSON.stringify(line)}\n`);
		await comes(() => this.wasDone >= nth || this.child.exitCode !== null, JSON.stringify(line));
		const wrong = this.said.findIndex(({ is }) => is === "wrong");
		return wrong < 0 ? null : this.said.splice(wrong, 1)[0].why!;
	}
	async does(line: object): Promise<void> { assert.equal(await this.tries(line), null, JSON.stringify(line)); }
	async begins(): Promise<void> {
		await this.does({ do: "begin" });
		await this.does({ do: "plans", command: "tab.close", does: DONE });
		for (const n of [1, 2]) await this.does({ do: "runs", agent: `agt_${n}` });
		await this.lets({ kind: "agent", agent: "agt_1", level: "free" });
	}
	/** Who connects from now on. */
	lets(peer: object, token = TOKEN): Promise<void> { return this.does({ do: "comes", peer: { ...peer, token } }); }
	/** Something happened that the agent is to be told: numbers of the test's own, which `shown` gives back. */
	async tells(...numbers: number[]): Promise<void> {
		for (const count of numbers) await this.does({ do: "tell", agent: "agt_1", news: { kind: "left_out", count } });
	}
	/** The numbers of these news. (Pi can have them before this test has read along that the core sent them.) */
	async shown(seqs: readonly number[]): Promise<number[]> {
		const all = [...seqs];
		await comes(() => all.every((seq) => this.news.has(seq)), `what the core sent as ${all}`);
		return all.map((seq) => (this.news.get(seq) as { count: number }).count);
	}
	asks(n: number, what: object): Promise<void> { return this.does({ do: "asks", link: this.links, n, what }); }
	/** Whether it was done, or the code of the refusal. */
	async answered(n: number): Promise<string> {
		const its = () => this.said.find((it) => it.is === "answered" && it.n === n);
		await comes(its, `an answer to ${n}`);
		return its()!.refusal?.code ?? "ok";
	}
	later(ms = 5000): Promise<void> { return this.does({ do: "time", now: (this.now += ms) }); }
	/** What was under way is through, and this test has read all that the core said and did. (It can read later than a client hears of it.) */
	async settles(turns?: number): Promise<void> { await settle(turns), await this.later(0); }
	/** Each command of this kind that was done. */
	ran(type: string): any[] { return this.said.flatMap((it) => ((it.is === "runs" || it.is === "did") && it.command.type === type ? [it.command] : [])); }
	/** All facts that the core took, but for how it was on each link. */
	get facts(): Fact[] { return this.ran("agent.report").flatMap(({ facts }) => facts.filter((it: Fact) => it.fact !== "now")); }
	/** What clients said, as it went to the core. */
	heard(type: string): any[] { return this.said.flatMap(({ is, text, link }) => (is === "said" ? [{ ...JSON.parse(text!), link }] : [])).filter((it) => it.type === type); }
	get links(): number { return this.said.filter(({ is }) => is === "opened").length; }
	/** This link, or one after it, has said how everything is, and the core took it. */
	async linked(link = 1): Promise<void> {
		const says = () => this.heard("command").flatMap((it) => (it.link >= link && it.command.facts?.[0]?.fact === "now" ? [it.id] : []));
		await comes(() => says().some((id) => this.said.some((it) => it.is === "did" && it.request === id)), `link ${link}`);
	}
}

/** It says and leaves out what no core would. `offers`: it lets everybody in with these commands, and does each. */
export class Broken {
	readonly links: { readonly socket: Socket; readonly heard: any[] }[] = [];
	readonly path;
	offers: string[] | null = null;
	role: AgentRole = "tab_agent";
	pongs = true;
	reply: (command: any) => object = () => ({});
	refuse?: (command: any) => Refusal | undefined;
	constructor(t: TestContext) {
		const server = createServer((socket) => this.comes(socket)).listen((this.path = folder(t, () => (this.lose(), server.close()))));
	}
	get link() { return this.links.at(-1)!; }
	lose(): void { for (const { socket } of this.links) socket.destroy(); }
	says(message: object, socket = this.link.socket): void { socket.write(writeMessage(message)); }
	private comes(socket: Socket): void {
		const cutter = new Cutter(), heard: any[] = [];
		let serial = 0;
		this.links.push({ socket, heard });
		const core = { machine: "local", name: "", epoch: 1, os: "", arch: "", managed: false };
		socket.on("error", () => {}).on("data", (piece) => {
			for (const bytes of cutter.add(piece)!) {
				const it = JSON.parse(textOf((readFrame(bytes) as { bytes: Uint8Array }).bytes));
				heard.push(it);
				if (!this.offers) continue;
				if (heard.length === 1) this.says({ type: "welcome", protocol: 2, core, store_epoch: "00000000000000e1", caller: { kind: "agent", agent: "agt_1", role: this.role }, commands: this.offers }, socket);
				if (it.type === "ping" && this.pongs) this.says({ type: "pong", n: it.n }, socket);
				if (it.type === "command") {
					const refusal = this.refuse?.(it.command);
					const answer = refusal ? { end: "refused", refusal } : { end: "ok", reply: this.reply(it.command) };
					this.says({ type: "result", id: it.id, serial: ++serial, needs: { epoch: 1, rev: 1 }, result: { state: "final", answer } }, socket);
				}
			}
		});
	}
}

export const prompt = (delivery: number, text = `prompt ${delivery}`) => ({ do: "prompt", delivery, text, wake: true, steer: false, expands: false });
/** Pi, as far as the extension has to do with it here: what was typed, and the messages with news that go to the model. */
export class StandInPi implements Pi {
	readonly typed: string[] = [];
	/** Messages with news that haven't gone to the model yet. */
	readonly queue: { way: number; seqs: number[] }[] = [];
	readonly shown: number[] = [];
	turn = false;
	running: string[] = [];
	readonly refusals: string[] = [];
	prompt = (it: { text: string }): unknown => void this.typed.push(it.text);
	reload?: Pi["reload"];
	now = (): [Fact & { fact: "now" }, ...Fact[]] => [{ fact: "now", turn: this.turn, running: this.running.map((task) => ({ task, kind: "command", title: task })), dialogs: [] }];
	notice = ({ way, news }: { way: number; news: readonly News[] }): void => void this.queue.push({ way, seqs: news.map(({ seq }) => seq) });
	refused = ({ code }: { code: string }): void => void this.refusals.push(code);
	/** The model is asked: what waits goes to it. */
	model(deckhand: Loaded): void { for (const { way, seqs } of this.queue.splice(0)) this.shown.push(...(deckhand.shows(way) ?? seqs)); }
}
export class StandInRegistry implements Registry {
	on: string[];
	private readonly taken: readonly string[];
	/** `taken`: names that somebody else's tool has. */
	constructor(on: readonly string[], taken: readonly string[] = []) { [this.on, this.taken] = [[...on], taken]; }
	isOurs = (name: string) => !this.taken.includes(name);
	active = () => this.on;
	activate = (names: string[]) => void (this.on = names);
}
export const TOOLS: Tool[] = [{ name: "wait", commands: ["wait"] }, { name: "page_open", commands: ["browser.open", "browser.read"] }, { name: "bg_shell" }];
export const CONVERSATION: ConversationFact = { conversation: "conv_a", resumed: false };

let agents = 0;
export function agentAt(path: string, token = TOKEN): Agent {
	return agentOf(`test ${++agents}`, { socket: path, token, pid: process.pid })!;
}
/** An agent whose extension is loaded and ready, and what it is told as the hello says it. */
export function ready(agent: Agent, pi: StandInPi, of: ConversationFact = CONVERSATION, version = "2.0.0"): Loaded {
	const deckhand = agent.loads(pi);
	deckhand.registered(version, TOOLS, new StandInRegistry([]));
	deckhand.ready(of);
	return deckhand;
}
/** A link that waits to dial does it now. */
export function wakes(agent: Agent): void {
	const { isLive, wake } = agent as unknown as { isLive: boolean; wake(): void };
	if (!isLive) wake();
}
