// A core for tests, and the browser around the page. The page's own link code talks to it, in the frames that a real core
// sends, over a wire that can be lost at any moment. It keeps answers, hands out revisions and refuses as the real one
// does (docs/plans/rust-core-engine.md), and does what the test tells it. Its clock stands still until the test lets it go.
//
//   const { core, browser, page } = await connected({ views: { docs: {} } });
//   core.on("tab.close", ({ tab }) => { core.show({ tabs: … }); return {}; });     what a command does
//   core.asksFirst("file.trash", "Move it to the trash?");                          the user is asked before
//   core.on("agent.start", () => LATER);   core.finish(core.running("agent.start"), reply);
//   browser.cut();   core.restart();   await browser.clock.pass(100);
//   core.check();                                                                   the page kept to the protocol
//
// Not a test file itself.

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { Core } from "../src/net/core.ts";
import { readFrame, textOf, writeFrame, writeMessage, type StreamFrame } from "../src/net/frames.ts";
import { CHUNK_BYTES_MAX, type Again, type AskId, type AskRow, type ClientMessage, type Command, type CommandName, type Commands, type CoreMessage, type ErrorCode, type Final, type Hello, type Refusal, type RequestId, type Said, type Streamed, type ViewName, type ViewRev, type Views, type ViewsDelta } from "../src/net/protocol.ts";
import { SHAPES, VIEW_NAMES, type Shape } from "../src/net/replica.ts";
import type { OnSocket, Socket, World } from "../src/net/world.ts";

/** What the core takes from a browser: the same table that the core decides by. */
const TABLE: { commands: { [name: string]: { users: { browser: "allow" | "ask" | "refuse" } } } } = JSON.parse(readFileSync(join(import.meta.dirname, "../../schema/smt/authority.json"), "utf8"));
export const inBrowser = (command: string): "allow" | "ask" | "refuse" => TABLE.commands[command].users.browser;
export const BROWSERS_COMMANDS = Object.keys(TABLE.commands).filter((name) => inBrowser(name) !== "refuse") as CommandName[];

/** A command's answer comes later: `core.finish`. */
export const LATER = Symbol("later");
/** A command is refused: `return refuse("busy")`. */
export class No {
  readonly refusal: Refusal;
  constructor(refusal: Refusal) {
    this.refusal = refusal;
  }
}
export const refuse = (code: ErrorCode, message = `It is ${code}.`): No => new No({ code, message });
/** For a field of a reply that is too large for it: these bytes go after the answer, in pieces. */
export function large(bytes: Uint8Array | string): Streamed {
  const marker: Streamed = { channel: 0, bytes: 0, hash: "" };
  larges.set(marker, typeof bytes === "string" ? new TextEncoder().encode(bytes) : bytes);
  return marker;
}
const larges = new WeakMap<object, Uint8Array>();
export type Does<C extends CommandName> = (args: Commands[C]["arguments"]) => Commands[C]["reply"] | No | typeof LATER;

const json = (value: unknown) => JSON.stringify(value);
const copy = <T>(value: T): T => structuredClone(value);

// ---- time

/** Time passes only here. What is due happens in its order, and promises get their turn after each. */
export class Clock {
  now = 0;
  private due: { at: number; then: () => void }[] = [];
  after(ms: number, then: () => void): () => void {
    const it = { at: this.now + ms, then };
    const place = this.due.findIndex((other) => other.at > it.at);
    this.due.splice(place < 0 ? this.due.length : place, 0, it);
    return () => void (this.due = this.due.filter((other) => other !== it));
  }
  async pass(ms: number): Promise<void> {
    const end = this.now + ms;
    await turn();
    while (this.due.length && this.due[0].at <= end) {
      const it = this.due.shift()!;
      this.now = it.at;
      it.then();
      await turn();
    }
    this.now = end;
  }
  /** What waits for its time. */
  get waiting(): number {
    return this.due.length;
  }
}
const turn = () => new Promise<void>((done) => setImmediate(done));

// ---- the judge

/** Whether a page keeps to the protocol. It knows only what goes by on the wires and what the core did, and no state of
 *  either end. So it says the same whatever core is at the other end. */
class Judge {
  /** What a page did that it may not. */
  readonly wrong: string[] = [];
  private readonly links = new Map<Wire, { run: string; isIn: boolean; terminals: Set<number> }>();
  /** Of each run of a page: the serials of the answers that arrived. */
  private readonly answers = new Map<string, Set<number>>();
  private readonly commands = new Map<RequestId, { said: string; outcomeOf: RequestId | null; mayRepeat: boolean; times: number }>();

  private expect(ok: boolean, what: string): void {
    if (!ok) this.wrong.push(what);
  }
  /** Something leaves the page. */
  sent(wire: Wire, bytes: Uint8Array): void {
    const frame = readFrame(bytes), link = this.links.get(wire);
    if (!frame || frame.kind === "unknown") return this.expect(false, "something that isn't a frame");
    if (frame.kind !== "message") {
      this.expect(["data", "credit", "resize", "focus"].includes(frame.kind), `a frame ${frame.kind}`);
      return this.expect(link?.terminals.has(frame.channel) ?? false, `a frame for channel ${frame.channel}, where no terminal is`);
    }
    const message: ClientMessage | ({ type: "hello" } & Hello) = JSON.parse(textOf(frame.bytes));
    if (message.type === "hello") {
      this.expect(!link && message.client.kind === "browser", "a second hello, or not a browser's");
      const { id: run, received } = message.run!;
      this.links.set(wire, { run, isIn: false, terminals: new Set() });
      return this.acknowledged(run, received, "a hello");
    }
    if (!link?.isIn) return this.expect(false, `${message.type} before the welcome`);
    if (message.type === "received") this.acknowledged(link.run, message.serial, "received");
    if (message.type === "command") this.command(link.run, message.id, message.command);
    this.expect(!["agent_command", "tab.report", "news.seen"].includes(message.type), `${message.type} isn't for a browser to say`);
  }
  private acknowledged(run: string, serial: number, by: string): void {
    const arrived = this.answers.get(run);
    for (let each = 1; each <= serial; each++) this.expect(arrived?.has(each) ?? false, `${by} says that answer ${serial} is here, and ${each} never came`);
  }
  private command(run: string, id: RequestId, command: Command): void {
    const said = json(command), before = this.commands.get(id);
    this.expect(inBrowser(command.type) !== "refuse", `${command.type} isn't for a browser`);
    this.expect(id.split("_")[2] === run, `${id} on a link of ${run}`);
    this.expect(!before || before.said === said, `${id} was another command before`);
    this.expect(!before || before.mayRepeat, `${id} came again, and nobody had said that it didn't run`);
    this.commands.set(id, { said, outcomeOf: command.type === "request.outcome" ? command.request : null, mayRepeat: false, times: before?.times ?? 0 });
  }
  /** Something reaches the page. */
  arrived(wire: Wire, bytes: Uint8Array): void {
    const frame = readFrame(bytes), link = this.links.get(wire);
    if (!link || !frame) return;
    if (frame.kind === "close") link.terminals.delete(frame.channel);
    if (frame.kind !== "message") return;
    const message: CoreMessage = JSON.parse(textOf(frame.bytes));
    if (message.type === "welcome") {
      link.isIn = true;
      // (what is said to be gone needn't come; without this the core counts from 1 again)
      const gone = message.again?.after ?? 0;
      const before = message.again ? (this.answers.get(link.run) ?? []) : [];
      this.answers.set(link.run, new Set([...before, ...Array.from({ length: gone }, (_, n) => n + 1)]));
    }
    if (message.type === "terminal.attached") link.terminals.add(message.channel);
    if (message.type !== "result" && message.type !== "finished") return;
    this.answers.get(link.run)?.add(message.serial);
    const about = this.commands.get(message.id)?.outcomeOf;
    const it = about ? this.commands.get(about) : undefined;
    const final = message.type === "result" && message.result.state === "final" ? message.result.answer : null;
    if (it && final?.end === "ok" && (final.reply as { state?: string }).state === "not_run") it.mayRepeat = true;
  }
  /** The core does a command. */
  does(id: RequestId): void {
    const it = this.commands.get(id);
    if (!it) return this.expect(false, `${id} was done, and nobody sent it`);
    it.times++;
    this.expect(it.times === 1, `${id} was done ${it.times} times: ${it.said}`);
  }
}

// ---- the wire

const LATENCY = 1; // ms for each message, each way

/** One WebSocket. Messages go before the pieces of streams, as the core sends them. */
class Wire implements Socket {
  private state: "connecting" | "open" | "closed" = "connecting";
  private toCore: Uint8Array[] = [];
  private messages: Sent[] = [];
  private pieces: Sent[] = [];
  private ticks = { core: false, page: false };
  /** ms that what the page sends takes longer. */
  delay = 0;
  private readonly clock: Clock;
  private readonly core: ScriptedCore;
  private readonly page: OnSocket;
  /** The core's end. */
  end: End | null = null;
  constructor(core: ScriptedCore, browser: Browser, page: OnSocket) {
    [this.core, this.clock, this.page] = [core, browser.clock, page];
    this.clock.after(LATENCY, () => {
      if (this.state !== "connecting") return;
      if (core.isDown || !browser.hasCookie) return this.lose();
      this.state = "open";
      this.end = core.opened(this, browser);
      this.page.open();
    });
  }
  isOpen = () => this.state === "open";
  waiting = () => this.toCore.reduce((n, bytes) => n + bytes.length, 0);
  send(bytes: Uint8Array): void {
    assert.ok(this.state === "open" || this.state === "closed", "a socket that isn't open yet takes nothing");
    if (this.state !== "open") return;
    this.core.judge.sent(this, bytes);
    this.toCore.push(bytes.slice());
    this.tickCore();
  }
  private tickCore(): void {
    if (this.ticks.core || !this.toCore.length) return;
    this.ticks.core = true;
    this.clock.after(LATENCY + this.delay, () => {
      this.ticks.core = false;
      const bytes = this.toCore.shift();
      if (bytes && this.end) this.core.heardFrom(this.end, bytes);
      this.tickCore();
    });
  }
  /** The page closed it. What it had sent still arrives. */
  close(): void {
    this.state = "closed";
    this.messages = this.pieces = [];
  }

  reply(sent: Sent, piece: boolean): void {
    if (this.state !== "open") return;
    // (no other view comes between the pieces of one)
    (piece || (sent.isView && this.pieces.some((it) => it.isView)) ? this.pieces : this.messages).push(sent);
    this.tickPage();
  }
  private tickPage(): void {
    if (this.ticks.page || !(this.messages.length || this.pieces.length)) return;
    this.ticks.page = true;
    this.clock.after(LATENCY, () => {
      this.ticks.page = false;
      const sent = this.messages.shift() ?? this.pieces.shift();
      if (sent) {
        this.core.judge.arrived(this, sent.bytes);
        this.page.message(sent.bytes.buffer);
      }
      this.tickPage();
    });
  }
  /** Both ways, with all that is under way. `silently`: the page isn't told, and what it sends goes nowhere. */
  lose({ silently = false } = {}): void {
    this.toCore = [];
    this.messages = this.pieces = [];
    if (this.end) this.core.closed(this.end);
    this.end = null;
    if (this.state === "closed" || silently) return;
    this.state = "closed";
    this.clock.after(LATENCY, () => this.page.close());
  }
  /** The core closes it, after what it sent. */
  finish(): void {
    const wait = () => (this.messages.length ? this.clock.after(LATENCY, wait) : this.lose());
    wait();
  }
}
interface Sent {
  bytes: Uint8Array<ArrayBuffer>;
  isView?: boolean;
}

// ---- the browser

/** One tab of a browser: the world that the page's link lives in. */
export class Browser implements World {
  readonly clock: Clock;
  /** The page's half of the pairing, in the browser's storage. */
  stored: string | null = "1".repeat(64);
  /** The other half. */
  hasCookie = true;
  visible = true;
  reloads = 0;
  readonly wires: Wire[] = [];
  private reloaded = false;
  private readonly sights = new Set<(what: "wake" | "sleep") => void>();
  private randoms = 0;
  private readonly core: ScriptedCore;
  readonly number: number;
  constructor(core: ScriptedCore, number: number) {
    [this.core, this.clock, this.number] = [core, core.clock, number];
  }
  dial = (on: OnSocket): Socket => {
    const wire = new Wire(this.core, this, on);
    this.wires.push(wire);
    return wire;
  };
  after = (ms: number, then: () => void) => this.clock.after(ms, then);
  now = () => this.clock.now;
  random = () => `${this.number}`.padStart(8, "0") + `${++this.randoms}`.padStart(8, "0");
  key = () => this.stored;
  forgetKey = () => void (this.stored = null);
  whoami = async () => (this.core.isDown ? null : { paired: this.hasCookie });
  isVisible = () => this.visible;
  onSight = (listener: (what: "wake" | "sleep") => void) => {
    this.sights.add(listener);
    return () => void this.sights.delete(listener);
  };
  reload = () => void this.reloads++;
  wasReloaded = () => this.reloaded;
  setReloaded = (on: boolean) => ((this.reloaded = on), true);

  /** Out of sight, or in front again. */
  look(visible: boolean): void {
    this.visible = visible;
    for (const listener of this.sights) listener(visible ? "wake" : "sleep");
  }
  get wire(): Wire {
    return this.wires.at(-1)!;
  }
  /** Loses the link here, with all that is under way in both directions. `silently`: the page isn't told. */
  cut({ silently = false } = {}): void {
    this.wire.lose({ silently });
  }
  /** From now on what the page sends over this link takes so much longer. */
  stall(ms: number): void {
    this.wire.delay = ms;
  }
}

// ---- the core

interface Kept { serial: number; id: RequestId; bytes: Uint8Array<ArrayBuffer> }
/** One run of a page, as the core knows it. */
interface Client {
  key: string;
  serial: number;
  kept: Kept[];
  end: End | null;
}
/** The core's end of a link. */
class End {
  client: string | null = null;
  isIn = false;
  /** What it was sent last. */
  shown: { names: ViewName[]; views: Views; rev: number; waits: boolean } | null = null;
  readonly heard: ClientMessage[] = [];
  readonly wire: Wire;
  readonly browser: Browser;
  constructor(wire: Wire, browser: Browser) {
    [this.wire, this.browser] = [wire, browser];
  }
}
interface Request {
  readonly id: RequestId;
  readonly command: Command;
  state: "asks" | "running" | { final: Final; streams: boolean } | "lost";
}

export class ScriptedCore {
  readonly clock = new Clock();
  readonly browsers: Browser[] = [];
  /** What every page is shown, of the views that it asked for. */
  views: Views;
  version: string | undefined = "2.0.0";
  /** A page of this build is refused at its hello. */
  refusesHello: Refusal | null = null;
  /** Nobody answers a dial. */
  isDown = false;
  keys = new Set(["1".repeat(64)]);
  epoch = 7;
  /** The last revision that anybody was given. */
  private rev = 0;
  storeEpoch = 1;
  /** All that it did, in order. A command that was refused isn't here. */
  readonly did: { readonly id: RequestId; readonly command: Command }[] = [];
  /** What the pages said, of all links in order. */
  readonly heard: ClientMessage[] = [];
  readonly hellos: Hello[] = [];
  /** Of terminals. */
  readonly frames: StreamFrame[] = [];
  readonly judge = new Judge();
  private ends = new Set<End>();
  private clients = new Map<string, Client>();
  private requests = new Map<RequestId, Request>();
  /** Up to which number of a page's requests nobody can say any more what became of them. */
  private letGo = new Map<string, number>();
  private readonly does = new Map<string, Does<CommandName>>();
  private readonly asked = new Map<string, string>();
  private lastAsk = 0;
  private lastChannel = 0;

  constructor(views: Views = {}) {
    this.views = views;
  }
  browser(): Browser {
    const browser = new Browser(this, this.browsers.length + 1);
    this.browsers.push(browser);
    return browser;
  }

  // ---- what the test says

  /** What a command does. Without this it is just done. */
  on<C extends CommandName>(command: C, does: Does<C>): void {
    this.does.set(command, does as unknown as Does<CommandName>);
  }
  /** The user is asked before it. */
  asksFirst(command: CommandName, summary: string): void {
    this.asked.set(command, summary);
  }
  /** Shows these views in place of what they were, and tells who sees them what moved. `as`: how that is sent. */
  show(views: Views, as: "delta" | "full" | "large" = "delta"): void {
    this.views = { ...this.views, ...copy(views) };
    for (const end of this.ends) this.moved(end, as);
  }
  /** The link has no room for views: answers overtake them, until `true` sends all of them whole. */
  roomForViews(room: boolean): void {
    for (const end of this.ends) {
      if (!end.shown || end.shown.waits !== room) continue;
      end.shown.waits = !room;
      if (room) this.whole(end, "full");
      else end.shown.rev = ++this.rev;
    }
  }
  /** The id of the command that isn't over, for `finish`. */
  running(command: CommandName): RequestId {
    const it = [...this.requests.values()].find((it) => it.command.type === command && it.state === "running");
    assert.ok(it, `${command} isn't running`);
    return it.id;
  }
  finish(id: RequestId, said: Commands[CommandName]["reply"] | No): void {
    const it = this.requests.get(id);
    assert.equal(it?.state, "running", `${id} isn't running`);
    this.over(it!, said);
  }
  /** Says something by itself, to every page. */
  say(message: CoreMessage): void {
    for (const end of this.ends) if (end.isIn) this.send(end, message);
  }
  frame(frame: StreamFrame): void {
    for (const end of this.ends) if (end.isIn) end.wire.reply({ bytes: writeFrame(frame) }, true);
  }
  /** Bytes in pieces, to every page. */
  stream(bytes: Uint8Array | string): Streamed {
    const { of, frames } = this.cut(bytes);
    this.clock.after(0, () => frames.forEach((frame) => this.frame(frame)));
    return of;
  }
  /** Somebody at the machine's own window, or in another browser, answers a question first. */
  userAnswers(ask: AskId, yes: boolean): void {
    this.decided(ask, yes);
  }

  /** It ends and starts again. `store`: whether what it had written down is still there. */
  restart({ store = true, version = this.version }: { store?: boolean; version?: string } = {}): void {
    for (const browser of this.browsers) if (browser.wires.length) browser.wire.lose();
    this.epoch++;
    this.rev = 0;
    this.version = version;
    this.views = { ...this.views, ...(this.views.confirmations ? { confirmations: {} } : {}) };
    for (const [id, it] of this.requests) {
      if (it.state === "asks") this.requests.delete(id);
      else if (it.state === "running") it.state = "lost";
    }
    if (!store) {
      this.storeEpoch++;
      this.requests.clear();
      this.letGo.clear();
    }
    this.clients.clear();
  }
  /** Nobody came back for too long: it knows of no page any more. */
  forgetPages(): void {
    for (const it of this.requests.values()) this.forgetRequest(it);
    this.clients.clear();
  }

  /** The page kept to the protocol, in all that it said. */
  check(): void {
    assert.deepEqual(this.judge.wrong, []);
  }

  // ---- links

  opened(wire: Wire, browser: Browser): End {
    const end = new End(wire, browser);
    this.ends.add(end);
    return end;
  }
  closed(end: End): void {
    this.ends.delete(end);
    const client = this.clientOf(end);
    if (client?.end !== end) return;
    client.end = null;
  }
  private clientOf(end: End): Client | undefined {
    return end.client === null ? undefined : this.clients.get(end.client);
  }

  heardFrom(end: End, bytes: Uint8Array): void {
    const frame = readFrame(bytes);
    if (!frame || frame.kind === "unknown") return end.wire.lose();
    if (frame.kind !== "message") return void this.frames.push(frame);
    const message = JSON.parse(textOf(frame.bytes));
    if (!end.isIn) return this.hello(end, message);
    end.heard.push(message);
    this.heard.push(message);
    this.message(end, message);
  }
  private hello(end: End, hello: Hello & { type: string }): void {
    this.hellos.push(hello);
    const key = (hello.client as { key: string }).key;
    if (!this.keys.has(key)) return this.endLink(end, refuse("not_accepting").refusal);
    if (this.refusesHello) return this.endLink(end, this.refusesHello);
    end.isIn = true;
    const { id: run, received } = hello.run!, client = this.clients.get(run);
    const back = client?.key === key ? client : undefined;
    let kept: Kept[] = [], again: Again | undefined;
    if (back) {
      if (back.end) back.end.wire.lose(); // whoever comes later is the one that lives
      [end.client, back.end] = [run, end];
      this.acknowledged(back, received);
      const first = back.kept.length ? back.kept[0].serial - 1 : back.serial;
      const after = Math.min(Math.max(first, received), back.serial);
      again = { after, up_to: back.serial };
      kept = back.kept.filter((it) => it.serial > after);
    }
    const core = { machine: "0123456789abcdef", name: "Studio", epoch: `${this.epoch}`, os: "macos", arch: "arm64", managed: true, ...(this.version === undefined ? {} : { version: this.version }) };
    const commands = BROWSERS_COMMANDS as CommandName[];
    this.send(end, { type: "welcome", protocol: 2, core, store_epoch: this.storeEpoch.toString(16).padStart(16, "0"), caller: { kind: "user_in_browser", device: "dev_1" }, commands, ...(again && { again }) });
    for (const it of kept) this.sendKept(back!, it);
  }
  private endLink(end: End, refusal: Refusal): void {
    this.send(end, { type: "refused", protocol: { speaks: 2, accepts: 2 }, refusal });
    end.wire.finish();
  }
  /** It ends every link there is, and says why. */
  endLinks(refusal: Refusal): void {
    for (const end of this.ends) this.endLink(end, refusal);
  }
  private send(end: End, message: CoreMessage): void {
    end.wire.reply({ bytes: writeMessage(message), isView: message.type.startsWith("view.") }, false);
  }

  private message(end: End, message: ClientMessage): void {
    switch (message.type) {
      case "command":
        return this.command(end, { id: message.id, command: message.command, state: "running" });
      case "received": {
        const client = this.clientOf(end);
        return client && this.acknowledged(client, message.serial);
      }
      case "view.subscribe": {
        const names = message.views.flatMap((it) => (it.kind === "view" ? [it.view] : []));
        end.shown = { names, views: {}, rev: 0, waits: false };
        return this.whole(end, "full");
      }
      case "ping":
        return this.send(end, { type: "pong", n: message.n });
    }
  }

  // ---- views

  private seenBy(end: End): Views {
    return Object.fromEntries(end.shown!.names.filter((name) => this.views[name] !== undefined).map((name) => [name, copy(this.views[name])]));
  }
  private at = (rev: number): ViewRev => ({ epoch: `${this.epoch}`, rev });
  private moved(end: End, as: "delta" | "full" | "large"): void {
    const { shown } = end;
    if (!shown || shown.waits) return;
    const views = this.seenBy(end), moved = diff(shown.views, views);
    if (moved === null) return this.whole(end, as === "large" ? "large" : "full"); // a view came or went
    if (as !== "delta") return this.whole(end, as);
    if (!Object.keys(moved).length) return;
    const after = shown.rev;
    shown.rev = ++this.rev;
    shown.views = views;
    this.send(end, { type: "view.delta", after, at: this.at(shown.rev), moved });
  }
  private whole(end: End, as: "full" | "large"): void {
    const shown = end.shown!;
    shown.views = this.seenBy(end);
    const at = this.at((shown.rev = ++this.rev));
    if (as === "full") return this.send(end, { type: "view.full", at, views: shown.views });
    const { of, frames } = this.cut(json(shown.views));
    this.send(end, { type: "view.large", at, views: of });
    for (const frame of frames) end.wire.reply({ bytes: writeFrame(frame), isView: true }, true);
  }
  private cut(from: Uint8Array | string): { of: Streamed; frames: StreamFrame[] } {
    const bytes = typeof from === "string" ? new TextEncoder().encode(from) : from;
    const channel = ++this.lastChannel, frames: StreamFrame[] = [];
    for (let offset = 0; offset < bytes.length; offset += CHUNK_BYTES_MAX) frames.push({ kind: "data", channel, offset, bytes: bytes.subarray(offset, offset + CHUNK_BYTES_MAX) });
    return { of: { channel, bytes: bytes.length, hash: createHash("sha256").update(bytes).digest("hex") }, frames: [...frames, { kind: "close", channel }] };
  }

  // ---- requests

  private command(end: End, it: Request): void {
    const parts = /^req_([0-9a-f]{16})_([0-9a-f]{16})_([1-9][0-9]{0,18})$/.exec(it.id);
    const [, , run] = parts!;
    // (one link is of one run of a page, and nobody takes another's: such a request gets no answer)
    if (end.client === null) {
      if (this.clients.has(run)) return;
      this.clients.set(run, { key: end.browser.stored ?? "", serial: 0, kept: [], end });
      end.client = run;
    }
    if (end.client !== run) return;
    if (it.command.type === "request.outcome") return this.say1(it.id, { state: "final", answer: ok(this.outcome(it.command.request)) });
    const known = this.requests.get(it.id);
    if (known) return typeof known.state === "string" && known.state !== "lost" ? undefined : this.say1(it.id, { state: "final", answer: again(known) });
    if (!this.neverRan(it.id)) return this.say1(it.id, { state: "final", answer: no("interrupted") });
    const may = inBrowser(it.command.type);
    if (may === "refuse") return this.say1(it.id, { state: "final", answer: no("user_only") });
    const { command } = it;
    if (command.type === "confirm.accept" || command.type === "confirm.cancel") {
      const row = this.views.confirmations?.[command.ask], token = row?.asked.kind === "confirm" ? row.asked.token : undefined;
      if (!row) return this.say1(it.id, { state: "final", answer: no("already_answered") });
      if (command.type === "confirm.accept" && (token === undefined || token !== command.token)) return this.say1(it.id, { state: "final", answer: no("not_permitted") });
      if (command.type === "confirm.cancel" && !(row.asked.kind === "confirm" && row.asked.may_cancel)) return this.say1(it.id, { state: "final", answer: no("user_only") });
      this.done(it);
      this.decided(command.ask, command.type === "confirm.accept");
      return this.say1(it.id, { state: "final", answer: ok({}) });
    }
    const summary = this.asked.get(command.type) ?? (may === "ask" ? "This is asked at the machine itself." : undefined);
    if (summary === undefined) return this.start(it, false);
    const ask: AskId = `ask_${++this.lastAsk}`, token = may === "ask" ? {} : { token: `token-${ask}` };
    this.requests.set(it.id, { ...it, state: "asks" });
    const row: AskRow = { ask, by: { kind: "user_in_browser", device: "dev_1" }, at: this.clock.now, asked: { kind: "confirm", command: command.type, summary, may_cancel: true, ...token } };
    this.show({ confirmations: { ...this.views.confirmations, [ask]: row } });
    this.asks.set(ask, it.id);
    this.say1(it.id, { state: "needs_confirmation", ask, summary, may_cancel: true, ...token });
  }
  private readonly asks = new Map<AskId, RequestId>();
  private decided(ask: AskId, yes: boolean): void {
    const { [ask]: row, ...rest } = this.views.confirmations ?? {};
    assert.ok(row, `there is no ${ask}`);
    this.show({ confirmations: rest });
    const it = this.requests.get(this.asks.get(ask)!);
    if (it?.state !== "asks") return; // a row that the test put there
    if (yes) return this.start({ ...it, state: "running" }, true);
    this.over(it, refuse("declined"));
  }
  /** `wasSaid`: its `result` is out already, so the answer comes as `finished`. */
  private start(it: Request, wasSaid: boolean): void {
    this.requests.set(it.id, it);
    const { type, ...args } = it.command;
    const said = this.does.get(type)?.(args as never) ?? {};
    if (!(said instanceof No)) this.done(it);
    if (said !== LATER) return this.over(it, said as object, !wasSaid);
    if (!wasSaid) this.say1(it.id, { state: "pending" });
  }
  private done({ id, command }: Request): void {
    this.judge.does(id);
    this.did.push({ id, command });
  }
  private over(it: Request, reply: object, atOnce = false): void {
    const streams: StreamFrame[] = [];
    const said = reply instanceof No ? reply : Object.fromEntries(Object.entries(reply).map(([field, value]) => {
      const bytes = typeof value === "object" && value !== null ? larges.get(value) : undefined;
      if (!bytes) return [field, value];
      const { of, frames } = this.cut(bytes);
      streams.push(...frames);
      return [field, of];
    }));
    const final: Final = said instanceof No ? { end: "refused", refusal: said.refusal } : ok(said);
    // (the real one keeps nothing of what did nothing)
    if (said instanceof No && atOnce) this.requests.delete(it.id);
    else this.requests.set(it.id, { ...it, state: { final, streams: streams.length > 0 } });
    if (atOnce) this.say1(it.id, { state: "final", answer: final }, streams);
    else this.answer(it.id, (serial, needs) => ({ type: "finished", id: it.id, serial, needs, answer: final }), streams);
  }
  private say1(id: RequestId, result: Said, streams: StreamFrame[] = []): void {
    this.answer(id, (serial, needs) => ({ type: "result", id, serial, needs, result }), streams);
  }
  private answer(id: RequestId, message: (serial: number, needs: ViewRev) => CoreMessage, streams: StreamFrame[]): void {
    const client = this.clients.get(id.split("_")[2]);
    if (!client) return;
    const rev = client.end?.shown?.rev ?? this.rev + 1;
    const it = { serial: ++client.serial, id, bytes: writeMessage(message(client.serial, this.at(rev))) };
    client.kept.push(it);
    if (!client.end) return;
    this.sendKept(client, it);
    for (const frame of streams) client.end.wire.reply({ bytes: writeFrame(frame) }, true);
  }
  private sendKept(client: Client, it: Kept): void {
    client.end!.wire.reply({ bytes: it.bytes }, false);
  }
  /** It keeps those answers no longer, nor what it knew of their requests. */
  private acknowledged(client: Client, serial: number): void {
    const gone = client.kept.filter((it) => it.serial <= serial);
    client.kept = client.kept.filter((it) => it.serial > serial);
    for (const { id } of gone) {
      const it = this.requests.get(id);
      if (it && !client.kept.some((kept) => kept.id === id)) this.forgetRequest(it);
    }
  }
  private forgetRequest({ id, state }: Request): void {
    if (typeof state === "string" && state !== "lost") return;
    const [, , run, number] = id.split("_");
    this.requests.delete(id);
    this.letGo.set(run, Math.max(this.letGo.get(run) ?? 0, Number(number)));
  }
  private neverRan(id: RequestId): boolean {
    const [, epoch, run, number] = id.split("_");
    return parseInt(epoch, 16) === this.storeEpoch && Number(number) > (this.letGo.get(run) ?? 0);
  }
  private outcome(id: RequestId): Commands["request.outcome"]["reply"] {
    const it = this.requests.get(id);
    if (!it) return { state: this.neverRan(id) ? "not_run" : "unknown" };
    if (it.state === "lost") return { state: "unknown" };
    if (typeof it.state === "string") return { state: "running" };
    const { final, streams } = it.state;
    if (final.end === "refused") return { state: "refused", command: it.command.type, refusal: final.refusal };
    return { state: "done", answer: (streams ? { command: it.command.type } : { command: it.command.type, reply: final.reply }) as never };
  }
}
const ok = (reply: object): Final => ({ end: "ok", reply });
const no = (code: ErrorCode): Final => ({ end: "refused", refusal: refuse(code).refusal });
const again = ({ state }: Request): Final => (typeof state === "string" ? no("interrupted") : state.streams ? no("already_done") : state.final);

/** What turns `old` into `now`. `null`: a view came or went, and that can't be said as a change. */
export function diff(old: Views, now: Views): ViewsDelta | null {
  if (json(Object.keys(old).sort()) !== json(Object.keys(now).sort())) return null;
  const moved = VIEW_NAMES.flatMap((name) => {
    const change = now[name] === undefined ? undefined : part(SHAPES[name], old[name], now[name]);
    return change === undefined ? [] : [[name, change]];
  });
  return Object.fromEntries(moved);
}
type Fields = { [name: string]: unknown };
function part(shape: Shape, old: unknown, now: unknown): unknown {
  if (json(old) === json(now)) return undefined;
  if (shape === "whole" || old === undefined) return now;
  const [before, after] = [old as Fields, now as Fields];
  if ("fields" in shape) return Object.fromEntries(Object.keys(after).flatMap((name) => (json(before[name]) === json(after[name]) ? [] : [[name, part(shape.fields[name], before[name], after[name])]])));
  const gone = Object.keys(before).filter((key) => !Object.hasOwn(after, key)).map((key) => [key, null]);
  const moved = Object.entries(after).flatMap(([key, row]) => (json(before[key]) === json(row) ? [] : [[key, part(shape.rows, before[key], row)]]));
  return Object.fromEntries([...gone, ...moved]);
}

/** A page that is connected, with these views on it. */
export async function connected({ views = {}, names }: { views?: Views; names?: readonly [ViewName, ...ViewName[]] } = {}): Promise<{ core: ScriptedCore; browser: Browser; page: Core }> {
  const core = new ScriptedCore(views), browser = core.browser(), page = new Core(browser, names);
  page.start();
  await browser.clock.pass(20);
  assert.equal(page.shown.getState().link.is, "live");
  return { core, browser, page };
}
