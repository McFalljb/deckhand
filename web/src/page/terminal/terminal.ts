// One terminal that this page has: its screen, which program it is of, and all that goes to and fro about it.
//
// **It is one from when its tab is first shown here until the page lets it go,** over every link. What changes under it is told by
// the core: on which `channel` it is now, and which `run` it is of. Another run can be another program, so nothing goes over from one
// to the next: neither what was drawn nor a key.
//
// **What was typed** stays here until the core has taken it. Then one of these holds, and the user hears of all but the first:
//
//   taken        by `input` and `credit`. It is never sent again
//   not heard    the link or the channel went first. It is sent once more on the next one, from where the core is
//   refused      the program doesn't read, or no more. It is never sent again
//   too late     another program runs there by now, or the terminal is gone. It is never sent again
//
// The promises that this keeps are the tenth in the protocol's `message.rs`.

import { createStore, type StoreApi } from "zustand/vanilla";
import type { Core } from "../../net/core.ts";
import type { StreamFrame } from "../../net/frames.ts";
import { CHUNK_BYTES_MAX, type ErrorCode, type Grid, type TabId, type TerminalAttached, type TerminalGone, type TerminalTo } from "../../net/protocol.ts";
import type { Channel, Listener, ToTerminal } from "../../net/streams.ts";
import type { Screen } from "./screen.ts";

/** What a terminal needs of what draws it. */
export type Draws = Pick<Screen, "shows" | "prints" | "sizes" | "goesDown" | "toEnd" | "room" | "lacksRun" | "dispose">;
/** And of the page around it. */
export interface Around {
  readonly core: Core;
  /** Another one each time: the number of a `terminal.attach`. */
  number(): number;
  /** The user has to know this. */
  says(words: string): void;
  /** All that was typed here is with the core. */
  settled(): void;
  after(ms: number, then: () => void): void;
}
/** `opening`: there is nothing to be seen yet. `gone`: the core has none for this tab, or what it sends can't be shown. */
export type Stands = { readonly is: "opening" } | { readonly is: "on" } | { readonly is: "gone"; readonly why: string };
type Typed = Extract<ToTerminal, { kind: "data" | "report" }>;

const CREDIT_BYTES = 32 * 1024;
const CREDIT_MS = 25;
/** A keyboard that slides in changes the size once, and not with each of its steps. */
const ROOM_MS = 150;
/** Before the first letter is drawn there is nothing to measure. */
const ROOM_AGAIN_MS = 100;
const ROOM_TRIES = 20;
/** As much as the core itself lets wait for a program. */
const TYPED_MAX = 8 << 20;
const REPORTS_MAX = 64 * 1024;
const GAPS_MAX = 3;
const WORDS: { readonly [code in ErrorCode]?: string } = { not_found: "No terminal for this tab yet.", gone: "This tab's terminal closed." };
/** So long the page shows a message. */
const SAID_MS = 7000;
/** A place where no output is: the core sends the picture then. */
const NOWHERE = Number.MAX_SAFE_INTEGER;

export class Terminal<S extends Draws = Screen> implements Listener {
  readonly state: StoreApi<Stands> = createStore<Stands>(() => ({ is: "opening" }));
  readonly tab: TabId;
  readonly screen: S;
  private readonly around: Around;
  /** Which program it is of. `null`: the core hasn't said yet. */
  run: string | null = null;
  /** The `terminal.attach` that has no answer yet. */
  private asked: number | null = null;
  on: (Channel & { readonly no: number; readonly gives: (bytes: number) => void }) | null = null;

  /** The screen has all output before this. `null`: it has nothing of this run. */
  private read: number | null = null;
  /** A picture comes before the next byte. */
  private needsPicture = true;
  /** The run that the user sees something of. Before that they can't mean it with what they type. */
  private drawn: string | null = null;
  private gaps = 0;

  /** The end of what was typed for this run, how much of it the core has taken, and what it hasn't. */
  private typed = 0;
  private took = 0;
  private open: Typed[] = [];
  private refused = 0;
  private takes = false;
  private saidNo = -Infinity;

  /** Whether something else runs in its tab since it was asked for. */
  private hasMoved = false;
  /** The user looks at it, and types into it. */
  private isLooked = false;
  private isHeld = false;
  private room: Grid | null = null;
  private roomTimer: object | null = null;

  constructor(around: Around, tab: TabId, screen: S) {
    [this.around, this.tab, this.screen] = [around, tab, screen];
  }

  // ---- where it is

  /** On each new link, and when something is missing. `anew`: with a picture, whatever is here. */
  attach({ anew = false } = {}): void {
    const { run, read, refused, around, tab } = this;
    this.leaves();
    this.hasMoved = false;
    this.asked = around.number();
    around.core.tell({ type: "terminal.attach", tab, attach: this.asked, formats: ["vt"], ...(run !== null && read !== null && { have: { run, offset: anew ? NOWHERE : read, refused } }) });
  }
  /** The user wants to see it anew. */
  again(): void {
    this.gaps = 0;
    this.attach({ anew: true });
  }
  dispose(): void {
    this.around.core.tell({ type: "terminal.detach", tab: this.tab });
    this.ends("gone");
    this.screen.dispose();
  }
  private leaves(): void {
    this.on?.stop();
    this.on = this.asked = null;
  }
  private isMeant(to: TerminalTo): boolean {
    return "attach" in to ? to.attach === this.asked : to.channel === this.on?.no;
  }
  lost(): void {
    this.leaves();
  }

  attached(it: TerminalAttached): void {
    if (!this.isMeant(it.to)) return;
    this.leaves();
    const channel = this.around.core.channel(it, this);
    this.on = { ...channel, no: it.channel, gives: givesBack(channel, this.around) };
    const isAnother = it.run !== this.run;
    if (isAnother) {
      this.drops("Another program runs in this terminal now. It got nothing of what you typed for the one before, and that may not have got all of it.");
      [this.run, this.read, this.refused] = [it.run, null, it.refused];
    }
    this.shown();
    if (isAnother) this.screen.lacksRun(); // (only now: what the keyboard still says with that goes nowhere)
    this.takes = it.takes;
    this.taken(it.input);
    if (!it.takes) this.drops("This terminal takes nothing any more. The end of what you typed didn't get there.");
    // (what the program had no room for the core says itself, right behind this. A link that breaks between the two loses the words)
    else if (it.refused > this.refused) this.drops(null);
    this.refused = it.refused;
    if (!this.open.length) this.typed = it.input;
    this.needsPicture = this.read !== it.output;
    this.room = null;
    if (this.isLooked) this.measures(ROOM_TRIES);
    if (this.isHeld) this.on.send({ kind: "focus", gained: true });
    for (const piece of this.open) this.on.send(piece);
  }
  private shown(): void {
    this.state.setState({ is: this.drawn === this.run ? "on" : "opening" }, true);
  }
  gone({ to, refusal }: TerminalGone): void {
    if (!this.isMeant(to)) return;
    this.ends(WORDS[refusal.code] ?? refusal.message);
    if (this.hasMoved) this.attach();
  }
  /** Something else runs in its tab: that comes before the one that was there is gone, or after it. */
  moved(): void {
    this.hasMoved = true;
    if (this.state.getState().is === "gone") this.attach();
  }
  private ends(why: string): void {
    this.leaves();
    this.drops("This terminal is gone. Not all that you typed last may have got there.");
    this.state.setState({ is: "gone", why }, true);
  }

  // ---- what is printed

  frame(it: StreamFrame): void {
    switch (it.kind) {
      case "snapshot": {
        const { run } = this;
        [this.read, this.needsPicture, this.gaps] = [it.offset, false, 0];
        return this.screen.shows(it.grid, it.bytes, () => {
          this.drawn = run;
          if (this.state.getState().is === "opening") this.shown();
        });
      }
      case "data": {
        if (this.isGap(it.offset)) return;
        this.read! += it.bytes.length;
        this.gaps = 0;
        const { gives } = this.on!; // (what is drawn later belongs to this channel still)
        return this.screen.prints(it.bytes, () => gives(it.bytes.length));
      }
      case "resize":
        return this.isGap(it.offset) ? undefined : this.screen.sizes(it.grid);
      case "scroll":
        return this.isGap(it.offset) ? undefined : this.screen.goesDown();
      case "credit":
        return this.taken(this.took + it.bytes);
      case "close":
        return this.lacks();
    }
  }
  /** Whether something is missing before this. Then it is asked for anew. */
  private isGap(offset: number): boolean {
    const isGap = this.needsPicture || offset !== this.read;
    if (isGap) this.lacks();
    return isGap;
  }
  private lacks(): void {
    if (++this.gaps <= GAPS_MAX) return this.attach();
    this.ends("Some of this terminal's output didn't get here.");
  }

  // ---- what is typed

  /** Whether what is typed now goes to the program that is on the screen, at once or as soon as the core says where. */
  canType(): boolean {
    return this.takes && this.state.getState().is === "on" && this.around.core.shown.getState().link.is === "live";
  }
  /** Something here isn't with the core yet. */
  get holds(): boolean {
    return this.open.some((it) => it.kind === "data");
  }
  private readonly waits = () => this.open.reduce((n, it) => n + it.bytes.length, 0);
  /** All of these, one after the other, or `false`: none, and the user hears why. */
  types(...pieces: Uint8Array[]): boolean {
    const count = pieces.reduce((n, it) => n + it.length, 0);
    if (!this.canType()) return this.saysNo(this.state.getState().is === "on" && !this.takes ? "This terminal takes nothing that is typed." : "Nothing was typed: this terminal isn't connected yet.");
    if (this.waits() + count > TYPED_MAX) return this.saysNo("Nothing was typed: this is too much at once for a terminal.");
    this.screen.toEnd();
    for (const bytes of pieces) this.puts("data", bytes);
    return true;
  }
  /** Nobody misses it if it gets nowhere, so it waits only behind so much. */
  reports(bytes: Uint8Array): void {
    if (this.on && this.canType() && this.waits() <= REPORTS_MAX) this.puts("report", bytes);
  }
  private puts(kind: Typed["kind"], bytes: Uint8Array): void {
    for (let from = 0; from < bytes.length; from += CHUNK_BYTES_MAX) {
      const piece = { kind, offset: this.typed, bytes: bytes.slice(from, from + CHUNK_BYTES_MAX) };
      this.typed += piece.bytes.length;
      this.open.push(piece);
      this.on?.send(piece);
    }
  }
  /** The core has all before this. */
  private taken(to: number): void {
    const had = this.open.length;
    this.took = to;
    this.open = this.open.flatMap((it) => (it.offset + it.bytes.length <= to ? [] : it.offset >= to ? [it] : [{ ...it, offset: to, bytes: it.bytes.subarray(to - it.offset) }]));
    if (had && !this.open.length) this.around.settled();
  }
  /** What the core hasn't taken never goes there. `words`: what the user hears if there was any. */
  private drops(words: string | null): void {
    if (this.holds && words) this.around.says(words);
    this.open = [];
  }
  /** Not with each key anew. */
  private saysNo(words: string): false {
    const now = performance.now();
    if (now - this.saidNo < SAID_MS) return false;
    this.saidNo = now;
    this.around.says(words);
    return false;
  }

  // ---- who looks at it, and how large it is there

  /** `isLooked`: it is on the screen, so what there is room for here can count. `isHeld`: and it has the keyboard, so that it
   *  does count, for everybody. */
  looked(isLooked: boolean, isHeld = isLooked): void {
    const before = { isLooked: this.isLooked, isHeld: this.isHeld };
    [this.isLooked, this.isHeld] = [isLooked, isHeld];
    if (!isLooked) this.roomTimer = null;
    else if (!before.isLooked) this.measures(ROOM_TRIES);
    if (isHeld !== before.isHeld) this.on?.send({ kind: "focus", gained: isHeld });
  }
  /** Its place is another one, or the letters are. */
  resized(): void {
    if (this.isLooked) this.later(ROOM_MS, ROOM_TRIES);
  }
  private later(ms: number, tries: number): void {
    const timer = (this.roomTimer = {});
    this.around.after(ms, () => this.roomTimer === timer && this.measures(tries));
  }
  private measures(tries: number): void {
    this.roomTimer = null;
    const room = this.screen.room(), had = this.room;
    if (!room) return tries > 0 ? this.later(ROOM_AGAIN_MS, tries - 1) : undefined;
    if (had && had.cols === room.cols && had.rows === room.rows && had.width === room.width && had.height === room.height) return;
    if (this.on?.send({ kind: "resize", offset: this.read ?? 0, grid: room })) this.room = room;
  }
}

/** Tells the core how much is drawn: not each letter by itself. */
function givesBack(channel: Channel, { after }: Around): (bytes: number) => void {
  let owed = 0, isWaiting = false;
  const gives = () => {
    if (owed) channel.send({ kind: "credit", bytes: owed });
    owed = 0;
  };
  return (bytes) => {
    owed += bytes;
    if (owed >= CREDIT_BYTES) return gives();
    if (isWaiting) return;
    isWaiting = true;
    after(CREDIT_MS, () => {
      isWaiting = false;
      gives();
    });
  };
}
