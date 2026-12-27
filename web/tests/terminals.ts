// The terminals of a core for tests. The stand-in has none, so what `crates/deckhand-terminal/src/terminal/viewers.rs` and `typing.rs`
// do is here once more, as short as it can be said: programs that print and read, and what each page is owed of them. Its messages
// and a terminal's bytes keep one order, as the core's do. (Only what is large is overtaken.) Not a test file itself.

import assert from "node:assert/strict";
import { readFrame, textOf, writeFrame, writeMessage, type StreamFrame } from "../src/net/frames.ts";
import type { ClientMessage, CoreMessage, Grid, TabId, TerminalTo } from "../src/net/protocol.ts";
import type { Wire } from "./browser.ts";
import { StandInCore } from "./core.ts";

const encoder = new TextEncoder(), bytesOf = (text: string) => encoder.encode(text).length;
export const GRID: Grid = { cols: 80, rows: 24, width: 640, height: 384 };

/** One that runs in a tab. */
export class Program {
  readonly number: number;
  printed = "";
  /** What came to it. */
  got = "";
  grid = GRID;
  /** What stands among its bytes. */
  readonly marks: { readonly at: number; readonly what: Grid | "scroll" }[] = [];
  /** `full`: it doesn't read, and no more has room. `over`: it never reads again. */
  reads: "yes" | "full" | "over" = "yes";
  /** (A piece can end in the middle of a letter.) */
  readonly hears = new TextDecoder();
  readonly typists = new Map<string, { taken: number; refused: number; wasRefused: boolean }>();
  constructor(number: number, says = `P${number}:`) {
    [this.number, this.printed] = [number, says];
  }
}
interface Viewer {
  readonly wire: Wire;
  readonly tab: TabId;
  channel: number;
  of: Program;
  run: string;
  /** All bytes and marks before this were sent. */
  at: number;
  marks: number;
  onWay: number;
  needsPicture: boolean;
  takes: boolean;
}

export class TerminalsCore extends StandInCore {
  readonly programs = new Map<TabId, Program>();
  viewers: Viewer[] = [];
  /** Bytes that can be on their way to a page. */
  credit = 256 << 10;
  /** How often it sent a picture, and how many `terminal.attach` came. */
  pictures = 0;
  attaches = 0;
  /** And how often a page went on without one. */
  wentOn = 0;
  private numbers = 0;
  private begun = 0;

  // ---- what the test says

  /** A program begins in this tab, in the place of the one that was there. */
  begins(tab: TabId, says?: string): Program {
    const program = new Program(++this.begun, says);
    this.programs.set(tab, program);
    for (const it of this.viewers.filter((it) => it.tab === tab)) this.tells(it, { channel: it.channel }, program);
    return program;
  }
  prints(tab: TabId, text: string): void {
    this.programs.get(tab)!.printed += text;
    this.sends();
  }
  /** Deckhand types there for somebody. */
  scrolls(tab: TabId): void {
    this.marks(this.programs.get(tab)!, "scroll");
  }
  /** It reads again, or not. Whoever looks hears that it never does again when they type next. */
  reads(tab: TabId, how: Program["reads"]): void {
    const program = this.programs.get(tab)!;
    assert.ok(program.reads !== "over" || how === "over", "that is for ever");
    program.reads = how;
  }
  /** The tab has no terminal any more. */
  ends(tab: TabId): void {
    this.programs.delete(tab);
    for (const it of this.viewers.filter((it) => it.tab === tab)) this.gone(it.wire, tab, { channel: it.channel });
    this.viewers = this.viewers.filter((it) => it.tab !== tab);
  }
  /** So many bytes never get to whoever looks, and they aren't told. */
  skips(tab: TabId, count: number): void {
    for (const it of this.viewers.filter((it) => it.tab === tab && !it.needsPicture)) it.at = Math.min(it.at + count, bytesOf(it.of.printed));
  }
  /** Everybody who looks gets another picture. */
  draws(tab: TabId): void {
    for (const it of this.viewers.filter((it) => it.tab === tab)) it.needsPicture = true;
    this.sends();
  }
  /** It knows nobody any more: it was started anew. */
  forgets(): void {
    for (const program of this.programs.values()) program.typists.clear();
  }

  // ---- what a page says

  override came(wire: Wire, bytes: Uint8Array): void {
    const frame = readFrame(bytes)!;
    if (frame.kind === "message") {
      const message: ClientMessage = JSON.parse(textOf(frame.bytes));
      if (message.type === "terminal.attach") return this.attach(wire, message);
      if (message.type === "terminal.detach") this.viewers = this.viewers.filter((it) => it.wire !== wire || it.tab !== message.tab);
    }
    super.came(wire, bytes);
    if (frame.kind !== "message" && frame.kind !== "unknown") this.onChannel(wire, frame);
  }
  override closed(wire: Wire, byThem: boolean): void {
    this.viewers = this.viewers.filter((it) => it.wire !== wire);
    super.closed(wire, byThem);
  }
  private attach(wire: Wire, message: Extract<ClientMessage, { type: "terminal.attach" }>): void {
    this.heard.push(message);
    this.attaches++;
    const { tab, attach, have } = message, of = this.programs.get(tab);
    this.viewers = this.viewers.filter((it) => it.wire !== wire || it.tab !== tab);
    if (!of) return this.gone(wire, tab, { attach });
    const it: Viewer = { wire, tab, of, channel: 0, run: "", at: 0, marks: 0, onWay: 0, needsPicture: true, takes: false };
    this.viewers.push(it);
    this.tells(it, { attach }, of, have);
  }
  /** It hears which program it has now. */
  private tells(it: Viewer, to: TerminalTo, of: Program, have?: { run: string; offset: number; refused: number }): void {
    const typist = have && of.typists.get(have.run), goesOn = typist !== undefined && have!.offset <= bytesOf(of.printed);
    [it.of, it.run] = [of, typist ? have!.run : `run${++this.numbers}`];
    if (!typist) of.typists.set(it.run, { taken: 0, refused: 0, wasRefused: false });
    [it.at, it.needsPicture] = goesOn ? [have!.offset, false] : [bytesOf(of.printed), true];
    // (which of the marks just there it had, nobody knows)
    it.marks = goesOn ? of.marks.filter(({ at }) => at < it.at).length : of.marks.length;
    this.wentOn += Number(goesOn);
    this.saysWhere(it, to);
    if (typist && typist.refused > have!.refused) this.warns(it.wire);
    this.sends();
  }
  private beginsAnew(it: Viewer): void {
    this.saysWhere(it, { channel: it.channel });
    this.sends();
  }
  private saysWhere(it: Viewer, to: TerminalTo): void {
    const { taken, refused } = it.of.typists.get(it.run)!;
    [it.channel, it.onWay, it.takes] = [1000 + ++this.numbers, 0, it.of.reads !== "over"];
    this.tellsOne(it.wire, { type: "terminal.attached", tab: it.tab, to, channel: it.channel, run: it.run, output: it.at, input: taken, refused, takes: it.takes, grid: it.of.grid });
  }
  private gone(wire: Wire, tab: TabId, to: TerminalTo): void {
    this.tellsOne(wire, { type: "terminal.gone", tab, to, refusal: "attach" in to ? { code: "not_found", message: `There is no terminal in ${tab}.` } : { code: "gone", message: `The terminal in ${tab} is gone.` } });
  }
  private warns(wire: Wire): void {
    this.tellsOne(wire, { type: "toast", text: "The program in this terminal isn't reading.", tone: "warning" });
  }
  private onChannel(wire: Wire, frame: StreamFrame): void {
    const it = this.viewers.find((it) => it.wire === wire && it.channel === frame.channel);
    if (!it) return;
    if (frame.kind === "credit") {
      assert.ok(frame.bytes <= it.onWay, "it gives back more than it was sent");
      it.onWay -= frame.bytes;
    } else if (frame.kind === "resize" && JSON.stringify(frame.grid) !== JSON.stringify(it.of.grid)) {
      it.of.grid = frame.grid;
      this.marks(it.of, frame.grid);
    } else if (frame.kind === "data" || frame.kind === "report") this.typed(it, frame.kind === "data", frame.offset, frame.bytes);
    this.sends();
  }
  private typed(it: Viewer, isData: boolean, offset: number, bytes: Uint8Array): void {
    const { of, run, wire } = it, typist = of.typists.get(run)!;
    if (!it.takes || (!isData && of.reads === "over")) return;
    if (offset > typist.taken || (of.reads !== "yes" && isData)) {
      typist.refused++;
      this.beginsAnew(it);
      if (!typist.wasRefused) this.warns(wire);
      typist.wasRefused = true;
      return;
    }
    const isNew = bytes.subarray(typist.taken - offset);
    typist.taken += isNew.length;
    if (isNew.length) typist.wasRefused = false;
    if (of.reads === "yes") of.got += of.hears.decode(isNew, { stream: true });
    if (isNew.length) this.bytes(it, { kind: "credit", channel: it.channel, bytes: isNew.length });
  }

  // ---- what it sends

  private marks(program: Program, what: Grid | "scroll"): void {
    program.marks.push({ at: bytesOf(program.printed), what });
    this.sends();
  }
  private tellsOne(wire: Wire, message: CoreMessage): void {
    wire.reply({ bytes: writeMessage(message), type: message.type }, false);
  }
  private bytes(it: Viewer, frame: StreamFrame): void {
    it.wire.reply({ bytes: writeFrame(frame) }, false);
  }
  private sends(): void {
    for (const it of this.viewers) {
      const { channel, of } = it, all = encoder.encode(of.printed);
      if (it.needsPicture && it.onWay === 0) {
        this.pictures++;
        [it.needsPicture, it.at, it.marks] = [false, all.length, of.marks.length];
        this.bytes(it, { kind: "snapshot", channel, offset: it.at, grid: of.grid, format: "vt", bytes: all });
      }
      while (!it.needsPicture) {
        const mark = of.marks[it.marks], isHere = mark && mark.at <= it.at;
        if (isHere) {
          it.marks++;
          this.bytes(it, mark.what === "scroll" ? { kind: "scroll", channel, offset: it.at } : { kind: "resize", channel, offset: it.at, grid: mark.what });
          continue;
        }
        const count = Math.min((mark?.at ?? all.length) - it.at, this.credit - it.onWay, 1000);
        if (count <= 0) break;
        this.bytes(it, { kind: "data", channel, offset: it.at, bytes: all.slice(it.at, it.at + count) });
        [it.at, it.onWay] = [it.at + count, it.onWay + count];
      }
    }
  }
}
