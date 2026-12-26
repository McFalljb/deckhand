// The browser around a page, for its tests: time, the wire, and one tab with what it keeps. The page's own link code talks to
// a core over it, in real frames, and the wire can be slow, silent or lost at any moment. What a core says and does isn't
// decided here: that is whoever is at the other end (`Edge`). Beside the wire sits a judge, who knows the protocol's rules
// for a page and nothing of either end.
//
// Not a test file itself.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { readFrame, textOf } from "../src/net/frames.ts";
import type { ClientMessage, Command, CommandName, CoreMessage, DeviceId, Hello, Protocol, RequestId, ViewRev } from "../src/net/protocol.ts";
import { PAGE, type OnSocket, type Socket, type World } from "../src/net/world.ts";

/** What the core takes from a browser: the same table that the core decides by. */
const TABLE: { commands: { [name: string]: { users: { browser: "allow" | "ask" | "refuse" } } } } = JSON.parse(readFileSync(join(import.meta.dirname, "../../schema/smt/authority.json"), "utf8"));
export const inBrowser = (command: string): "allow" | "ask" | "refuse" => TABLE.commands[command].users.browser;
export const BROWSERS_COMMANDS = Object.keys(TABLE.commands).filter((name) => inBrowser(name) !== "refuse") as CommandName[];

/** The core's end of the wires. */
export interface Edge {
  readonly clock: Clock;
  readonly judge: Judge;
  /** Nobody answers a dial. */
  readonly isDown: boolean;
  opened(wire: Wire): void;
  /** Something that a page sent is here. */
  came(wire: Wire, bytes: Uint8Array): void;
  /** `byThem`: the page closed it, and all that it had sent came. Else it was lost. */
  closed(wire: Wire, byThem: boolean): void;
}

// ---- time

/** Time passes only here. What is due happens in its order, and after each thing promises get their turn, and whoever is at
 *  the other end does all that it has to do then. */
export class Clock {
  now = 0;
  /** What has to be over before time goes on. */
  settles: () => Promise<void> = async () => {};
  private due: { at: number; then: () => void }[] = [];
  after(ms: number, then: () => void): () => void {
    const it = { at: this.now + ms, then };
    const place = this.due.findIndex((other) => other.at > it.at);
    this.due.splice(place < 0 ? this.due.length : place, 0, it);
    return () => void (this.due = this.due.filter((other) => other !== it));
  }
  async pass(ms: number): Promise<void> {
    const end = this.now + ms;
    await this.settle();
    while (this.due.length && this.due[0].at <= end) {
      const it = this.due.shift()!;
      this.now = it.at;
      it.then();
      await this.settle();
    }
    this.now = end;
  }
  private async settle(): Promise<void> {
    await turn();
    await this.settles();
  }
}
export const turn = () => new Promise<void>((done) => setImmediate(done));

// ---- the judge

interface OnWire {
  readonly run: string;
  isIn: boolean;
  readonly terminals: Set<number>;
  /** Commands that went over this link, and have no first answer yet. */
  readonly asked: Set<RequestId>;
  /** Of each ping that has no pong yet: what had no first answer when it went. */
  readonly pings: RequestId[][];
  /** The serial of the core's next answer. */
  next: number;
  /** The last views that it brought. */
  shown: ViewRev | null;
  /** What the hello said. */
  readonly received: number;
}
/** Whether a page and the core keep to the protocol (the numbers are those of its promises, in the protocol crate's
 *  message.rs). It knows only what goes by on the wires and what the core did, and no state of either end. */
export class Judge {
  /** What one of them did that it may not. */
  readonly wrong: string[] = [];
  private readonly links = new Map<Wire, OnWire>();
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
      this.expect(["data", "report", "credit", "resize", "focus"].includes(frame.kind), `a frame ${frame.kind}`);
      return this.expect(link?.terminals.has(frame.channel) ?? false, `a frame for channel ${frame.channel}, where no terminal is`);
    }
    const message: ClientMessage | ({ type: "hello" } & Hello) = JSON.parse(textOf(frame.bytes));
    if (message.type === "hello") {
      this.expect(!link && message.client.kind === "browser", "a second hello, or not a browser's");
      const { id: run, received } = message.run!;
      for (const [other, it] of this.links) this.expect(it.run !== run || !other.isOpen(), `1: two pages use the run ${run} at the same time`);
      this.links.set(wire, { run, isIn: false, terminals: new Set(), asked: new Set(), pings: [], next: 1, shown: null, received });
      return this.acknowledged(run, received, "a hello");
    }
    if (!link?.isIn) return this.expect(false, `${message.type} before the welcome`);
    if (message.type === "received") this.acknowledged(link.run, message.serial, "received");
    if (message.type === "command") {
      this.expect(wire.browser.isWindow || inBrowser(message.command.type) !== "refuse", `${message.command.type} isn't for a browser`);
      this.command(link, message.id, message.command);
    }
    if (message.type === "ping") link.pings.push([...link.asked]);
    this.expect(!["agent_command", "tab.report", "news.seen"].includes(message.type), `${message.type} isn't for a browser to say`);
  }
  private acknowledged(run: string, serial: number, by: string): void {
    const arrived = this.answers.get(run);
    for (let each = 1; each <= serial; each++) this.expect(arrived?.has(each) ?? false, `${by} says that answer ${serial} is here, and ${each} never came`);
  }
  private command({ run, asked }: OnWire, id: RequestId, command: Command): void {
    asked.add(id);
    const said = JSON.stringify(command), before = this.commands.get(id);
    this.expect(id.split("_")[2] === run, `${id} on a link of ${run}`);
    this.expect(!before || before.said === said, `${id} was another command before`);
    this.expect(!before || before.mayRepeat, `${id} came again, and nobody had said that it didn't run`);
    this.commands.set(id, { said, outcomeOf: command.type === "request.outcome" ? command.request : null, mayRepeat: false, times: before?.times ?? 0 });
  }
  /** The core says something over this link, whether it gets there or not. */
  said(wire: Wire, message: CoreMessage): void {
    const link = this.links.get(wire);
    if (!link) return;
    if (message.type === "welcome") link.next = (message.again?.after ?? 0) + 1;
    if (message.type === "result") link.asked.delete(message.id);
    if (message.type === "result" || message.type === "finished") this.expect(message.serial === link.next++, `4: answer ${message.serial} comes where ${link.next - 1} should`);
    if (message.type === "pong") for (const id of link.pings.shift() ?? []) this.expect(!link.asked.has(id), `3: a pong before the first answer to ${id}, which went before its ping`);
    if (message.type !== "view.full" && message.type !== "view.large" && message.type !== "view.delta") return;
    // (from link to link they can go back: the store was lost, and the clock was set back)
    const { at } = message, last = link.shown;
    this.expect(!last || (at.epoch === last.epoch && at.rev > last.rev), `9: views of ${at.epoch}:${at.rev} after those of ${last?.epoch}:${last?.rev}, on one link`);
    link.shown = at;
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
      // (what is said to be gone needn't come; if the core counts anew, nothing is here of what it counts)
      const gone = message.again?.after ?? 0;
      const before = message.again && gone >= link.received ? (this.answers.get(link.run) ?? []) : [];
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

/** What is on its way to the page. `type`: of a message. `isView`: a view, or a piece of one. */
export interface Sent {
  readonly bytes: Uint8Array<ArrayBuffer>;
  readonly type?: string;
  readonly isView?: boolean;
}

/** One WebSocket. Messages go before the pieces of streams, as the core sends them, but no view comes between the pieces of
 *  another one. */
export class Wire implements Socket {
  private state: "connecting" | "open" | "closed" = "connecting";
  /** The core has its end of it. */
  private isJoined = false;
  private toCore: Uint8Array[] = [];
  private messages: Sent[] = [];
  private pieces: Sent[] = [];
  private ticks = { core: false, page: false };
  /** ms that what the page sends takes longer. */
  delay = 0;
  private readonly page: OnSocket;
  private readonly edge: Edge;
  readonly browser: Browser;
  constructor(edge: Edge, browser: Browser, page: OnSocket) {
    [this.edge, this.browser, this.page] = [edge, browser, page];
    edge.clock.after(LATENCY, () => {
      if (this.state !== "connecting") return;
      if (edge.isDown || !browser.hasCookie) return this.lose();
      [this.state, this.isJoined] = ["open", true];
      edge.opened(this);
      this.page.open();
    });
  }
  isOpen = () => this.state === "open";
  waiting = () => this.toCore.reduce((n, bytes) => n + bytes.length, 0);
  send(bytes: Uint8Array): void {
    assert.ok(this.state !== "connecting", "a socket that isn't open yet takes nothing");
    if (this.state !== "open") return;
    this.edge.judge.sent(this, bytes);
    this.toCore.push(bytes.slice());
    this.tickCore();
  }
  private tickCore(): void {
    if (this.ticks.core) return;
    if (!this.toCore.length) return this.state === "closed" ? this.leave(true) : undefined;
    this.ticks.core = true;
    this.edge.clock.after(LATENCY + this.delay, () => {
      this.ticks.core = false;
      const bytes = this.toCore.shift();
      if (bytes && this.isJoined) this.edge.came(this, bytes);
      this.tickCore();
    });
  }
  private leave(byThem: boolean): void {
    if (this.isJoined) this.edge.closed(this, byThem);
    this.isJoined = false;
  }
  /** The page closed it. What it had sent still arrives. */
  close(): void {
    this.state = "closed";
    this.messages = this.pieces = [];
    this.tickCore();
  }

  /** The core says this. `isPiece`: of a stream. */
  reply(sent: Sent, isPiece: boolean): void {
    if (this.state !== "open") return;
    (isPiece || (sent.isView && this.pieces.some((it) => it.isView)) ? this.pieces : this.messages).push(sent);
    this.tickPage();
  }
  tickPage(): void {
    const has = () => this.browser.held !== "everything" && (this.messages.length > 0 || (this.pieces.length > 0 && this.browser.held !== "pieces"));
    if (this.ticks.page || !has()) return;
    this.ticks.page = true;
    this.edge.clock.after(LATENCY, () => {
      this.ticks.page = false;
      const sent = has() ? (this.messages.shift() ?? this.pieces.shift()) : undefined;
      if (sent && !this.browser.isLost(sent)) {
        this.edge.judge.arrived(this, sent.bytes);
        this.page.message(sent.bytes.buffer);
      }
      this.tickPage();
    });
  }
  /** It is lost, both ways, with all that is under way. `silently`: the page isn't told, and what it sends goes nowhere. */
  lose({ silently = false } = {}): void {
    [this.toCore, this.messages, this.pieces] = [[], [], []];
    this.leave(false);
    if (this.state === "closed" || silently) return;
    this.state = "closed";
    this.edge.clock.after(LATENCY, () => this.page.close());
  }
  /** The core closed it, after what it sent. */
  finish(): void {
    const wait = () => (this.messages.length ? this.edge.clock.after(LATENCY, wait) : this.lose());
    wait();
  }
}

// ---- the browser

/** `pieces`: those of streams, and messages overtake them. `everything`: the page reads nothing. */
export type Held = "nothing" | "pieces" | "everything";
/** One tab of a browser: the world that the page's link lives in. */
export class Browser implements World {
  readonly client = PAGE.client;
  readonly retry = PAGE.retry;
  readonly clock: Clock;
  /** The page's half of the pairing, in the browser's storage. */
  stored: string | null = "1".repeat(64);
  /** The core's half: the key that it paired this browser with. `null`: it isn't paired. */
  paired: string | null = "1".repeat(64);
  /** The cookie of that pairing. Without it no socket opens. */
  hasCookie = true;
  /** As the core knows it. */
  device: DeviceId = "dev_1";
  /** The core takes it for Deckhand's window on its own machine: the tests of its panels (window/defaults/tests/core.ts). */
  isWindow = false;
  /** What this page says in its hello that it speaks, if it is one of another build. */
  protocol: Protocol | null = null;
  visible = true;
  reloads = 0;
  readonly wires: Wire[] = [];
  held: Held = "nothing";
  /** Timers of the page that haven't gone off. */
  timers = 0;
  private readonly losing = new Set<string>();
  private reloaded = false;
  private readonly sights = new Set<(what: "wake" | "sleep") => void>();
  private randoms = 0;
  private readonly edge: Edge;
  readonly number: number;
  constructor(edge: Edge, number: number) {
    [this.edge, this.clock, this.number] = [edge, edge.clock, number];
  }
  dial = (on: OnSocket): Socket => {
    const wire = new Wire(this.edge, this, on);
    this.wires.push(wire);
    return wire;
  };
  after = (ms: number, then: () => void) => {
    let isOver = false;
    const over = () => void (isOver || (this.timers--, (isOver = true)));
    const off = this.clock.after(ms, () => (over(), then()));
    this.timers++;
    return () => (off(), over());
  };
  now = () => this.clock.now;
  random = () => `${this.number}`.padStart(8, "0") + `${++this.randoms}`.padStart(8, "0");
  key = () => this.stored;
  forgetKey = () => void (this.stored = null);
  whoami = async () => (this.edge.isDown ? null : { paired: this.hasCookie });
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
  /** What waits on its way to the page from now on. */
  holds(held: Held): void {
    this.held = held;
    if (this.wires.length) this.wire.tickPage();
  }
  /** The next message of this type doesn't arrive, as if the core had forgotten it. `piece`: the next piece of a stream is
   *  another one than was sent. */
  loses(type: CoreMessage["type"] | "piece"): void {
    this.losing.add(type);
  }
  /** All that comes gets there again. */
  losesNothing(): void {
    this.losing.clear();
  }
  isLost({ bytes, type }: Sent): boolean {
    if (type === undefined && bytes.length > 20 && this.losing.delete("piece")) bytes[20] ^= 1;
    return type !== undefined && this.losing.delete(type);
  }
}
