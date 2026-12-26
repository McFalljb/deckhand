// A core for tests: the real engine (`deckhand-sim stand-in`), over the wire of tests/browser.ts. The page's own link code
// talks to it in real frames. Links, answers, questions, views and streams, what is kept and what is told after a restart are
// the engine's own. What a command does and what there is to see is the test's. Time stands still until the test lets it go.
//
//   const { core, browser, page } = await connected({ views: { docs: {} } });
//   core.on("tab.close", ({ tab }) => { core.show({ tabs: … }); return {}; });     what a command does
//   core.asksFirst("file.trash", "3 files.");                                       the user is asked before
//   core.on("agent.start", () => LATER);   core.finish(core.running("agent.start"), reply);
//   core.files([{ path: "/home/ada/a.txt", text: "ab", tab: "tab_1" }]);            the documents are the core's own from now on
//   browser.cut();   core.restart();   await core.clock.pass(100);
//   core.check();                                                                   both kept to the protocol
//
// Whatever a test says to the core is done before time goes on, so at the next `pass`. A view or a reply that can't exist
// fails the test there, with the field's name. Not a test file itself.

import assert from "node:assert/strict";
import { Core } from "../src/net/core.ts";
import { readFrame, textOf, writeFrame, type StreamFrame } from "../src/net/frames.ts";
import { CHUNK_BYTES_MAX, PROTOCOL, type AskId, type ClientMessage, type Command, type CommandName, type Commands, type CoreMessage, type ErrorCode, type Hello, type Refusal, type RequestId, type Streamed, type ViewName, type Views } from "../src/net/protocol.ts";
import { delta, full, NOTHING, type Replica } from "../src/net/replica.ts";
import { Browser, Clock, Judge, turn, type Edge, type Wire } from "./browser.ts";
import { Program, type Does as Done, type File, type FromTest, type Runs, type Said, type Then } from "./stand_in.ts";

// ---- what a command does

/** Its answer comes later: `core.finish`. Something of it is done already, so if the core is killed now, nobody can tell how
 *  far it was. `NOT_YET`: nothing is done yet, and it would be said not to have run. */
export const LATER = Symbol("later");
export const NOT_YET = Symbol("not yet");
/** It is refused: `return refuse("busy")`. */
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
  larges.set(marker, Buffer.from(bytes as string).toString("base64"));
  return marker;
}
const larges = new WeakMap<object, string>();
export type Does<C extends CommandName> = (args: Commands[C]["arguments"]) => Commands[C]["reply"] | No | typeof LATER | typeof NOT_YET;
type Reply = Commands[CommandName]["reply"] | No;

function then(said: Reply | typeof LATER | typeof NOT_YET): Then {
  if (said === LATER || said === NOT_YET) return { how: "later", did: said === LATER };
  if (said instanceof No) return { how: "refused", refusal: said.refusal };
  const large: { [place: string]: string } = {}, reply: { [field: string]: unknown } = {};
  for (const [field, value] of Object.entries(said as object)) {
    const bytes = typeof value === "object" && value !== null ? larges.get(value) : undefined;
    if (bytes === undefined) reply[field] = value;
    else large[`/${field}`] = bytes;
  }
  return { how: "done", reply, large };
}

// ---- the core

export interface Begins {
  /** What there is to see at first. */
  readonly views?: Views;
  readonly version?: string;
  /** A view of everything goes in pieces if it has more bytes than this. (Else only one that no frame holds.) */
  readonly largeView?: number;
}

export class StandInCore implements Edge {
  readonly clock = new Clock();
  readonly judge = new Judge();
  readonly browsers: Browser[] = [];
  /** Nobody answers a dial. */
  isDown = false;
  /** All that it did, in order. A command that was refused isn't here. */
  readonly did: { readonly id: RequestId; readonly command: Command }[] = [];
  /** What the pages said, of all links in order. */
  readonly heard: ClientMessage[] = [];
  readonly hellos: Hello[] = [];
  /** What they said on the channels of terminals. */
  readonly frames: StreamFrame[] = [];
  private readonly program = Program.get();
  /** All that it was told, one after the other. */
  private told: Promise<void> = Promise.resolve();
  private now = 0;
  private due = () => {};
  private version: string | undefined;
  private readonly wires = new Map<number, Wire>();
  private readonly links = new Map<Wire, number>();
  private lastLink = 0;
  /** The channels on which a view comes. */
  private readonly views = new Set<number>();
  private readonly does = new Map<string, Does<CommandName>>();
  /** While a command is done: what it changes. */
  private changes: { [view: string]: unknown } | null = null;
  /** Commands that aren't over. */
  private readonly later = new Map<RequestId, { readonly command: Command; readonly did: boolean }>();
  /** The machine's own window, once somebody is to answer there. */
  private window: { readonly link: number; replica: Replica } | null = null;

  constructor({ views = {}, version = "2.0.0", largeView }: Begins = {}) {
    this.version = version;
    this.clock.settles = async () => {
      for (let seen; seen !== this.told; await turn()) await (seen = this.told);
    };
    this.tell({ do: "begin", version, large_view: largeView ?? null });
    this.show(views);
  }
  browser(): Browser {
    const browser = new Browser(this, this.browsers.length + 1);
    this.browsers.push(browser);
    return browser;
  }

  // ---- what the test says

  /** What a command does. What `show` says meanwhile is what it changed. Without this it is just done, with an empty reply. */
  on<C extends CommandName>(command: C, does: Does<C>): void {
    this.does.set(command, does as unknown as Does<CommandName>);
  }
  /** The user is asked before it. `words`: what would be lost. */
  asksFirst(command: CommandName, words: string): void {
    if (!this.window && !this.browsers.some((it) => it.isWindow)) this.opensWindow(); // (a second one would take its place)
    this.tell({ do: "ask_first", command, words });
  }
  /** These views look like this now. The others stay, and `null` takes one away. */
  show(views: { readonly [V in ViewName]?: Views[V] | null }): void {
    if (this.changes) Object.assign(this.changes, views);
    else if (Object.keys(views).length) this.tell({ do: "show", views });
  }
  /** These files are there, each shown by a tab. From now on documents are the core's own: `doc.open`, `doc.edit`, `doc.undo`,
   *  `doc.redo`, `doc.close`, what it tells of them, and the view `docs`. */
  files(files: readonly File[]): void {
    this.tell({ do: "files", files });
  }
  /** The id of the command that isn't over, for `finish`. */
  running(command: CommandName): RequestId {
    const [id] = this.runningAll(command);
    assert.ok(id, `${command} isn't running`);
    return id;
  }
  runningAll(command: CommandName): RequestId[] {
    return [...this.later].filter(([, it]) => it.command.type === command).map(([id]) => id);
  }
  finish(id: RequestId, said: Reply): void {
    const it = this.later.get(id);
    assert.ok(it, `${id} isn't running`);
    this.later.delete(id);
    const views = (this.changes = {});
    if (!it.did && !(said instanceof No)) this.done(id, it.command);
    this.changes = null;
    this.tell({ do: "finish", request: id, does: { views, then: then(said) } });
  }
  /** Says something by itself, to every page: what a domain says, like `toast` or `terminal.attached`. (Use channels from
   *  1000 up. The engine has the first ones.) */
  say(message: CoreMessage): void {
    for (const link of this.links.values()) this.tell({ do: "send", link, message });
  }
  /** The same with any message at all, like one of a later build. The engine doesn't know of it. */
  sayRaw(message: object): void {
    for (const wire of this.links.keys()) wire.reply({ bytes: framed(JSON.stringify(message)) }, false);
  }
  /** Bytes of a terminal, to every page. */
  frame(frame: StreamFrame): void {
    for (const wire of this.links.keys()) wire.reply({ bytes: writeFrame(frame) }, true);
  }
  /** All questions that wait for the user, as the machine's own window sees them. */
  asks(): AskId[] {
    return Object.keys(this.window?.replica.views.confirmations ?? {}) as AskId[];
  }
  /** The user answers there. */
  userAnswers(ask: AskId, yes: boolean): void {
    this.tell({ do: "decide", ask, yes });
  }
  /** The same for all that waits when it comes to it. */
  userAnswersAll(yes: boolean): void {
    this.then(async () => {
      for (const ask of this.asks()) await this.exchange({ do: "decide", ask, yes });
    });
  }
  /** The core ends every link of a page, and says why. */
  endLinks(why: Refusal): void {
    for (const link of this.links.values()) this.tell({ do: "end_link", link, why });
  }

  /** It is killed, and starts again. `store`: whether what it had written down is still there. */
  restart({ store = true, version = this.version }: { store?: boolean; version?: string } = {}): void {
    const wires = [...this.links.keys()];
    this.wires.clear();
    this.links.clear();
    wires.forEach((wire) => wire.lose());
    this.version = version;
    this.later.clear();
    this.tell({ do: "restart", keeps_store: store, version: version ?? null });
    if (this.window) this.opensWindow();
  }
  /** Nobody comes back for an hour: it knows of no page any more. */
  async forgetPages(): Promise<void> {
    this.isDown = true;
    this.browsers.forEach((browser) => browser.wires.length && browser.cut());
    await this.clock.pass(3_600_001);
    this.later.clear();
    this.isDown = false;
  }

  /** The page kept to the protocol in all that it said, and the core to its promises. */
  check(): void {
    assert.deepEqual(this.judge.wrong, []);
  }

  // ---- the wires

  opened(wire: Wire): void {
    const link = ++this.lastLink;
    this.wires.set(link, wire);
    this.links.set(wire, link);
    this.tell({ do: "open", link, peer: wire.browser.isWindow ? { kind: "window" } : { kind: "browser", device: wire.browser.device, key: wire.browser.paired } });
  }
  came(wire: Wire, bytes: Uint8Array): void {
    const link = this.links.get(wire), frame = readFrame(bytes);
    if (link === undefined || !frame || frame.kind === "unknown") return;
    if (frame.kind !== "message") return void this.frames.push(frame);
    let text = textOf(frame.bytes);
    const message = JSON.parse(text);
    if (message.type === "hello") {
      const { protocol, isWindow } = wire.browser;
      if (protocol || isWindow) text = JSON.stringify({ ...message, protocol: protocol ?? message.protocol, client: isWindow ? { kind: "window", token: "window" } : message.client });
      this.hellos.push(message);
    } else this.heard.push(message);
    this.tell({ do: "say", link, text });
  }
  closed(wire: Wire, byThem: boolean): void {
    const link = this.links.get(wire);
    if (link === undefined) return;
    this.wires.delete(link);
    this.links.delete(wire);
    this.tell({ do: "close", link, by_them: byThem });
  }

  // ---- the program

  private then(what: () => Promise<void>): void {
    this.told = this.told.then(what);
    this.told.catch(() => {}); // (the next `pass` fails with it)
  }
  private tell(line: FromTest): void {
    this.then(() => this.exchange(line));
  }
  private async exchange(line: FromTest): Promise<void> {
    if (this.clock.now > this.now) {
      this.now = this.clock.now;
      await this.ask({ do: "time", now: this.now });
    }
    if (line.do !== "time") await this.ask(line);
  }
  private async ask(line: FromTest): Promise<void> {
    let failed: unknown;
    const due = await this.program.ask(this, line, (said) => this.hear(said), (it) => {
      try {
        return this.runs(it);
      } catch (why) {
        failed = why;
        return { views: {}, then: { how: "refused", refusal: refuse("internal").refusal } };
      }
    });
    if (failed) throw failed;
    this.due();
    this.due = due === undefined ? () => {} : this.clock.after(Math.max(due - this.clock.now, 0), () => this.tell({ do: "time", now: this.clock.now }));
  }
  private runs({ request, command }: Runs): Done {
    const { type, ...args } = command;
    this.changes = {};
    const views = this.changes;
    try {
      const said = this.does.get(type)?.(args as never) ?? {};
      if (said === LATER || said === NOT_YET) this.later.set(request, { command, did: said === LATER });
      if (!(said instanceof No) && said !== NOT_YET) this.done(request, command);
      return { views, then: then(said) };
    } finally {
      this.changes = null;
    }
  }
  /** Each leaves a mark in what there is to see. One that changes nothing has never run, for the engine: it is done anew if
   *  it comes again, and no test could tell that from a mistake. */
  private done(id: RequestId, command: Command): void {
    this.judge.does(id);
    this.did.push({ id, command });
    this.show({ notifications: { unread: this.did.length, rows: [] } });
  }
  private hear(said: Said): void {
    if (said.link === this.window?.link) return this.inWindow(said);
    const wire = this.wires.get(said.link);
    if (said.is === "ended") {
      this.wires.delete(said.link);
      if (wire) this.links.delete(wire);
      return wire?.finish();
    }
    if (said.is === "message") {
      const message: CoreMessage = JSON.parse(said.text), isView = message.type.startsWith("view.");
      if (message.type === "view.large") this.views.add(message.views.channel);
      if (wire) this.judge.said(wire, message);
      return wire?.reply({ bytes: framed(said.text), type: message.type, isView }, false);
    }
    const { channel } = said, bytes = Buffer.from(said.bytes, "base64"), isView = this.views.has(channel);
    for (let offset = 0; offset < bytes.length; offset += CHUNK_BYTES_MAX) wire?.reply({ bytes: writeFrame({ kind: "data", channel, offset, bytes: bytes.subarray(offset, offset + CHUNK_BYTES_MAX) }), isView }, true);
    wire?.reply({ bytes: writeFrame({ kind: "close", channel }), isView }, true);
  }

  // ---- the machine's own window: it only looks at the questions

  private opensWindow(): void {
    const link = ++this.lastLink;
    this.window = { link, replica: NOTHING };
    this.tell({ do: "open", link, peer: { kind: "window" } });
    this.tell({ do: "say", link, text: JSON.stringify({ type: "hello", protocol: PROTOCOL, client: { kind: "window", token: "window" } }) });
    this.tell({ do: "say", link, text: JSON.stringify({ type: "view.subscribe", views: [{ kind: "view", view: "confirmations" }] }) });
  }
  private large: Extract<CoreMessage, { type: "view.large" }> | null = null;
  private inWindow(said: Said): void {
    const window = this.window!;
    if (said.is === "stream" && this.large) window.replica = full({}, { at: this.large.at, views: JSON.parse(Buffer.from(said.bytes, "base64").toString()) });
    if (said.is !== "message") return assert.notEqual(said.is, "ended", "the machine's own window lost its link");
    const message: CoreMessage = JSON.parse(said.text);
    if (message.type === "view.full") window.replica = full({}, message);
    if (message.type === "view.large") this.large = message;
    if (message.type !== "view.delta") return;
    window.replica = delta(window.replica, message);
    assert.ok(window.replica.at, "the window's copy of the views is out of step");
  }
}
const framed = (text: string) => writeFrame({ kind: "message", bytes: new TextEncoder().encode(text) });

/** Something to see: a document for each of these paths. */
export const docs = (...paths: string[]) => ({ docs: Object.fromEntries(paths.map((path, n) => [`doc_${n + 1}`, { doc: `doc_${n + 1}`, path, rev: 1, disk: "same", line_end: "lf", readonly: false, tabs: [], recovery: "kept" }])) }) as Views;
/** 4 KB of it for each row. */
export const many = (path: string, rows = 50) => docs(...Array.from({ length: rows }, (_, n) => `${path}${n}/${"x".repeat(4000)}`));

/** A page that is connected, with these views on it. `names`: those that it asks for. */
export async function connected({ names, ...begins }: Begins & { readonly names?: readonly [ViewName, ...ViewName[]] } = {}): Promise<{ core: StandInCore; browser: Browser; page: Core }> {
  const core = new StandInCore(begins), browser = core.browser(), page = new Core(browser, names);
  page.start();
  await core.clock.pass(20);
  assert.equal(page.shown.getState().link.is, "live");
  return { core, browser, page };
}
