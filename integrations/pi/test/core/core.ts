// A tiny core on a Unix socket, for what the real one's stand-in never does by itself: it asks things of Pi, has news of its own,
// refuses, falls silent. It keeps to the promises at the head of `message.rs` where a test doesn't say otherwise, and what it is
// told goes through a small model of what an agent does. Not a test file itself.

import "../subagent-env.ts";
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer, type Server, type Socket } from "node:net";
import { join } from "node:path";
import { agentOf, type Agent, type Loaded, type Pi, type Registry, type Tool } from "../../lib/core/agent.ts";
import { textOf, readFrame, writeMessage } from "../../lib/core/shared/net/frames.ts";
import type { AgentReport, ClientMessage, Command, ConversationFact, CoreMessage, Fact, Final, Hello, News, RequestId, TaskBeganFact } from "../../lib/core/shared/net/protocol.ts";
import { Cutter } from "../../lib/core/socket.ts";

export const TOKEN = ["hunt", "er2"].join("");
const tick = () => new Promise<void>((done) => setTimeout(done, 1));
/** Until it is so. Nothing here waits for less, or measures who is faster. */
export async function comes(is: () => unknown, what = "it"): Promise<void> {
	for (const end = Date.now() + 15_000; !is(); await tick()) assert.ok(Date.now() < end, `${what} never came`);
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

export interface OnLink {
	readonly no: number;
	readonly socket: Socket;
	readonly hello: Hello;
	readonly heard: ClientMessage[];
	/** It has said how everything is. */
	speaks: boolean;
}
type Answers = { serial: number; kept: { serial: number; message: object }[] };
const done = (reply: object = {}): Final => ({ end: "ok", reply });
export const refused = (code: string): Final => ({ end: "refused", refusal: { code, message: code } }) as Final;

export class TinyCore {
	readonly path = join(mkdtempSync("/tmp/dhc"), "s");
	readonly links: OnLink[] = [];
	/** All that ran, in its order, and what each gave. */
	readonly did = new Map<RequestId, { command: Command; answer: Final }>();
	/** What a command does. `null`: it takes on the request and never answers. */
	does: (command: Command) => Final | null = () => done();
	commands: string[] = ["state.get", "wait"];
	/** It reads and says nothing. */
	isSilent = false;
	/** It doesn't answer a ping. */
	holdsPongs = false;
	/** What an agent does, by what was reported of it. */
	readonly knows = { turn: false, tasks: new Set<string>(), ended: [] as string[], turns: [] as string[], conversation: "", began: [] as string[] };
	/** News, by its number, and up to which the agent said that it was shown. */
	news: News[] = [];
	seen = 0;
	/** Those up to here were for a conversation before this one. */
	notItsOwn = 0;
	private given: OnLink | null = null;
	private waits: { on: OnLink; id: RequestId } | null = null;
	private runs = new Map<string, Answers>();
	private readonly server: Server;
	constructor() { this.server = createServer((socket) => this.comes(socket)).listen(this.path); }
	get link(): OnLink { return this.links.at(-1)!; }
	get reports(): AgentReport[] { return [...this.did.values()].flatMap(({ command }) => (command.type === "agent.report" ? [command] : [])); }
	close(): void {
		this.lose();
		this.server.close();
		rmSync(join(this.path, ".."), { recursive: true, force: true });
	}
	/** Every link is lost, with all that is under way. */
	lose(): void { for (const { socket } of this.links) socket.destroy(); }
	restart(): void {
		this.lose();
		this.runs = new Map();
		[this.given, this.waits] = [null, null];
	}
	/** Its newest link, once that was let in. */
	async linked(after = 0): Promise<OnLink> {
		await comes(() => this.links.length > after && !this.link.socket.destroyed && this.link.speaks, "a link");
		return this.link;
	}

	private comes(socket: Socket): void {
		const cutter = new Cutter();
		let link: OnLink | null = null;
		socket.on("error", () => {});
		socket.on("close", () => {
			if (this.given === link) this.given = null;
			if (this.waits?.on === link) this.waits = null;
		});
		socket.on("data", (piece) => {
			for (const bytes of cutter.add(piece) ?? assert.fail("frames")) {
				const frame = readFrame(bytes);
				assert.ok(frame?.kind === "message");
				const message = JSON.parse(textOf(frame.bytes));
				if (link) this.hears(link, message);
				else this.links.push((link = { no: this.links.length + 1, socket, hello: message, heard: [], speaks: false })), this.lets(link);
			}
		});
	}
	says(message: object, link = this.link): void { if (!link.socket.destroyed) link.socket.write(writeMessage(message)); }
	private lets(link: OnLink): void {
		if (this.isSilent) return;
		const { id, received } = link.hello.run!, run = this.runs.get(id);
		const core = { machine: "local", name: "tiny", epoch: 1, os: "", arch: "", managed: false };
		const again = run && { after: received, up_to: run.serial };
		this.says({ type: "welcome", protocol: 2, core, store_epoch: "00000000000000e1", caller: { kind: "agent", agent: "agt_1", role: "tab" }, commands: this.commands, ...(again && { again }) } as object, link);
		if (!run) this.runs.set(id, { serial: 0, kept: [] });
		for (const it of run?.kept ?? []) if (it.serial > received) this.says(it.message, link);
	}
	private answers(link: OnLink, id: RequestId, answer: Final): void {
		const run = this.runs.get(link.hello.run!.id)!, serial = ++run.serial;
		const message = { type: "result", id, serial, needs: { epoch: 1, rev: 1 }, result: { state: "final", answer } };
		run.kept.push({ serial, message });
		this.says(message, link);
	}
	private hears(link: OnLink, message: ClientMessage): void {
		link.heard.push(message);
		if (this.isSilent) return;
		if (message.type === "ping" && !this.holdsPongs) this.says({ type: "pong", n: message.n }, link);
		if (message.type === "news.seen") {
			assert.ok(message.seq <= (this.news.at(-1)?.seq ?? 0), "it was shown what there never was");
			this.seen = Math.max(this.seen, message.seq);
			this.given = null;
			this.tells();
		}
		if (message.type === "command") this.command(link, message.id, message.command);
	}
	private command(link: OnLink, id: RequestId, command: Command): void {
		assert.ok(!this.did.has(id), `${id} came twice`);
		if (command.type === "request.outcome") {
			const it = this.did.get(command.request);
			return this.answers(link, id, done(!it ? { state: "not_run" } : it.answer.end === "ok" ? { state: "done", answer: it.answer } : { state: "refused", refusal: it.answer.refusal }));
		}
		if (command.type === "wait") {
			this.seen = Math.max(this.seen, command.seen ?? 0);
			this.waits = { on: link, id };
			return this.tells();
		}
		const answer = command.type === "agent.report" && !link.speaks && command.facts[0]?.fact !== "now" ? refused("not_now") : this.does(command);
		if (!answer) return;
		this.did.set(id, { command, answer });
		if (command.type === "agent.report" && answer.end === "ok") this.learns(link, command);
		this.answers(link, id, answer);
		this.tells();
	}
	private learns(link: OnLink, { facts, conversation }: AgentReport): void {
		const { knows } = this;
		if (conversation!.conversation !== knows.conversation || conversation!.resumed !== undefined) {
			knows.began.push(conversation!.conversation);
			[knows.conversation, knows.turn] = [conversation!.conversation, false];
			knows.tasks.clear();
			this.seen = this.notItsOwn = this.news.at(-1)?.seq ?? 0;
		}
		link.speaks = true;
		const lists = (running: readonly TaskBeganFact[]) => {
			for (const task of knows.tasks) if (!running.some((it) => it.task === task)) knows.tasks.delete(task), knows.ended.push(`${task}: nobody knows`);
			for (const it of running) knows.tasks.add(it.task);
		};
		for (const it of facts) {
			if (it.fact === "now") [knows.turn] = [it.turn, lists(it.running)];
			if (it.fact === "turn_began") [knows.turn] = [true, knows.turns.push(`began ${it.prompt}`)];
			if (it.fact === "turn_ended") [knows.turn] = [false, knows.turns.push(`ended ${it.result}${knows.turn ? "" : ", and none ran"}`)];
			if (it.fact === "task_began") knows.tasks.add(it.task);
			if (it.fact === "task_ended") knows.ended.push(`${it.task}: ${knows.tasks.delete(it.task) ? it.result : "it didn't run"}`);
		}
	}
	/** Something happened that the agent is to be told: by its `wait`, or as a notice while no turn runs. */
	happens(...items: number[]): void {
		for (const seq of items) this.news.push({ seq, at: 0, news: { kind: "time" } } as News);
		this.tells();
	}
	private tells(): void {
		const news = this.news.filter(({ seq }) => seq > this.seen), { waits } = this;
		if (!news.length) return;
		if (waits) {
			[this.waits, this.given] = [null, waits.on];
			const answer = done({ news, running: [] });
			this.did.set(waits.id, { command: { type: "wait" }, answer });
			return this.answers(waits.on, waits.id, answer);
		}
		if (this.given || !this.links.length || !this.link.speaks || this.link.socket.destroyed || this.knows.turn) return;
		this.given = this.link;
		this.says({ type: "news", news });
	}
	asks(call: number, what: object, link = this.link): void { this.says({ type: "call", call, what } as CoreMessage, link); }
	/** What was answered to this call, on whichever link. */
	answered(call: number): Final[] {
		return this.links.flatMap(({ heard }) => heard.flatMap((it) => (it.type === "answer" && it.call === call ? [it.answer] : [])));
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
	set_title?: Pi["set_title"];
	reload?: Pi["reload"];
	interrupt?: Pi["interrupt"];
	panel?: Pi["panel"];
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
export function ready(agent: Agent, pi: StandInPi, of: ConversationFact = CONVERSATION, registry = new StandInRegistry(TOOLS.map(({ name }) => name))): Loaded {
	const deckhand = agent.loads(pi);
	deckhand.registered("2.0.0", TOOLS, registry);
	deckhand.ready(of);
	return deckhand;
}
/** A link that waits to dial does it now. */
export function wakes(agent: Agent): void {
	const { isLive, wake } = agent as unknown as { isLive: boolean; wake(): void };
	if (!isLive) wake();
}
