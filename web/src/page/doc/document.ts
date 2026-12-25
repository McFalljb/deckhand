// One document that this page has open: its text in three layers, and all that goes to and fro about it.
//
// **One thing at a time.** Whatever may change the text goes one after the other: what was typed, an undo, the whole text anew.
// The next one begins when it is known what became of the last. So there are never two batches under way. And when the text
// comes again, after a lost link too, all that was sent before it has ended: the link's own code finds that out. Only of what
// ends as `unknown` the document's history has to say whether it was taken. If not even that can, the user chooses.
//
// While a batch is under way, typing goes on, and all of it is the next batch. (v1 waited 16 ms before each. That only made the
// first letter late: a batch is as long on its way as that, or nobody types so fast.)

import { createStore, type StoreApi } from "zustand/vanilla";
import type { Core } from "../../net/core.ts";
import type { Count, DocAnew, DocId, DocOpenReply, DocPatch, DocRow, DocSyntax, DocTarget, ErrorCode, FileArg, OnDisk, Serial, TabId } from "../../net/protocol.ts";
import type { Ended } from "../../net/requests.ts";
import { textOf } from "../../net/frames.ts";
import { after as coloursAfter, over, said, type Colours } from "./colours.ts";
import { difference } from "./difference.ts";
import { moved, type Edits } from "./edits.ts";
import * as layered from "./layers.ts";
import type { Layers } from "./layers.ts";
import { heard, taken, told, typed } from "./text.ts";
import { words } from "./words.ts";

/** Places in the text. If both are one, it is the caret. */
export interface Selection {
  readonly from: number;
  readonly to: number;
}
export interface State {
  /** `null`: no text is here yet. */
  readonly layers: Layers | null;
  readonly selection: Selection;
  /** Of `layers.text`. */
  readonly colours: Uint8Array | null;
  /** The core said that this text has no colours. */
  readonly isPlain: boolean;
  /** What went wrong last, in words for the user. */
  readonly problem: string | null;
  /** Because of that nothing is sent any more, until the user types again or says so. */
  readonly isStuck: boolean;
  /** This page's text, if nobody can tell whether its last batch is in the core's. `layers` has the core's then, and the user
   *  chooses one of the two. */
  readonly mine: string | null;
  /** A screen shows it. */
  readonly isShown: boolean;
}
const NOTHING: State = { layers: null, selection: { from: 0, to: 0 }, colours: null, isPlain: false, problem: null, isStuck: false, mine: null, isShown: false };
/** What an editor does when somebody outside of it asks, like the palette. `line`: from 1 on. */
export type Act = "find" | "wrap" | { readonly line: number };

/** The text is asked for so many times in a row, if each time it doesn't arrive or what was typed isn't taken on it. */
const TRIES_MAX = 3;
/** An edit is refused like this if the text that it was of isn't the core's any more. */
const OF_ANOTHER_TEXT: readonly ErrorCode[] = ["stale", "not_found", "bad_arguments"];
/** Typing goes on in one undo step if it goes on at the same place within so many milliseconds. */
const PAUSE_MS = 1000;

let made = 0;
export class Document {
  /** For whoever draws a list of them. It is the same one as long as this page has it. */
  readonly key = ++made;
  readonly state: StoreApi<State> = createStore<State>(() => NOTHING);
  /** As the core names it. It is another one if a core that was started anew has read the file again. `null`: it hasn't said so
   *  yet, of a file that is read by its path. Once there is a text, there is a name. */
  doc: DocId | null;
  /** The tab that shows it, or did last. `null`: none ever did. */
  tab: TabId | null;
  path: FileArg;
  /** The user types in it here. */
  isEditor = false;
  /** An input method holds text in the field that isn't typed yet. */
  isMarking = false;
  /** The editor that shows it. */
  editor: ((act: Act) => boolean) | null = null;
  private screens = 0;
  private readonly core: Core;
  private readonly ended: (isAttached: boolean) => void;

  /** The text has to come whole: at first, and when something of it was missed. */
  private needsText = true;
  private tries = 0;
  /** Of others, and not taken in yet: the text that they are of isn't here. */
  private waiting: (DocPatch | DocAnew)[] = [];
  private isOpening = false;
  /** The core has it open for this page. */
  private isAttached = false;
  private isGone = false;
  /** This client, as the document's history has it. */
  private serial: Serial = "0";
  /** What the batch under way was of, and whose. */
  private sent: { readonly base: Count; readonly serial: Serial } | null = null;
  /** What the user asked for. Each comes after all that was typed before it. */
  private wishes: (() => Promise<void>)[] = [];
  private working: Promise<void> | null = null;
  private coloured: Colours | null = null;
  /** The undo step that is being typed, where it goes on, and until when. */
  private step = { number: 0, at: -1, until: 0 };

  /** `ended`: nobody shows it any more, and nothing of it would be lost. The core still has it open for this page, if
   *  `isAttached`. */
  constructor(core: Core, doc: DocId | null, tab: TabId | null, path: FileArg, ended: (isAttached: boolean) => void) {
    [this.core, this.doc, this.tab, this.path, this.ended] = [core, doc, tab, path, ended];
  }

  // ---- for the screens

  /** A screen shows it, as this tab does, or to read it without one. What comes back: it doesn't any more. */
  enters(tab: TabId | null, isEditor: boolean): () => void {
    this.shown(1);
    if (tab && (this.tab !== tab || (isEditor && !this.isEditor))) [this.tab, this.isEditor, this.needsText] = [tab, isEditor || this.isEditor, true];
    void this.work();
    return () => {
      this.shown(-1);
      void this.work();
    };
  }
  private shown(more: 1 | -1): void {
    this.screens += more;
    this.state.setState({ isShown: this.screens > 0 });
  }
  /** Something that was typed isn't in the core's text, as far as this page knows. */
  get holds(): boolean {
    const { layers, mine } = this.state.getState();
    return this.isMarking || mine !== null || (layers !== null && layered.isPending(layers));
  }
  /** All that was typed is in the core's text. `false`: some of it couldn't be sent. */
  async settled(): Promise<boolean> {
    await this.work();
    return !this.holds;
  }

  /** What the user did in a field with this text. `at`: when, in milliseconds. */
  types(raw: Edits, selection: Selection, at: number): void {
    const { layers, mine } = this.state.getState(), { views } = this.core.shown.getState();
    if (!layers || mine !== null || !raw.length) return this.selects(selection);
    const edits = raw.map((edit) => typed(edit, layers.text, views.docs?.[this.doc!]?.line_end ?? "lf"));
    const [first, last] = [edits[0], edits[edits.length - 1]], { step } = this;
    const goesOn = edits.length === 1 && at < step.until && (first.at === step.at || first.at + first.delete === step.at);
    // (what waits to be sent goes as one batch, and so in one step)
    if (!goesOn && !layers.typed.length) step.number++;
    this.show(layered.types(layers, edits), edits, { selection, ...(this.needsText ? {} : { isStuck: false, problem: null }) });
    [step.at, step.until] = [moved(last.at, edits, true), at + PAUSE_MS];
    void this.work();
  }
  selects(selection: Selection): void {
    const { from, to } = this.state.getState().selection;
    if (from !== selection.from || to !== selection.to) this.state.setState({ selection });
  }

  undo(): void {
    this.step.until = 0;
    this.wants(() => this.changes(this.core.run("doc.undo", { doc: this.doc! })));
  }
  redo(): void {
    this.step.until = 0;
    this.wants(() => this.changes(this.core.run("doc.redo", { doc: this.doc! })));
  }
  /** The file's text again. `losing`: the unsaved revision that the user agreed to lose. */
  reload(losing: Count | undefined): void {
    this.wants(() => this.changes(this.core.run("doc.reload", { doc: this.doc!, losing })));
  }
  /** Writes all that was typed until now to the file. `replacing`: what the user saw there, and chose to write over. */
  save(replacing?: OnDisk): void {
    this.wants(async () => {
      // (it can take long, and typing goes on meanwhile)
      void this.says(this.core.run("doc.save", { doc: this.doc!, rev: this.state.getState().layers!.rev, replacing }));
    });
  }
  private wants(wish: () => Promise<void>): void {
    if (this.core.shown.getState().link.is !== "live") return this.state.setState({ problem: words({ end: "not_run", why: "offline" }) });
    // (it says already why nothing goes on)
    if (this.state.getState().isStuck) return;
    this.wishes.push(wish);
    void this.work();
  }
  keep(): void {
    void this.says(this.core.run("doc.keep", { doc: this.doc! }));
  }
  /** After a problem: once more. */
  retry(): void {
    [this.needsText, this.tries] = [true, 0];
    this.state.setState({ isStuck: false, problem: null });
    void this.work();
  }
  /** Which of the two texts it is. */
  chooses(mine: boolean): void {
    const { layers, mine: text } = this.state.getState();
    if (!layers || text === null) return;
    this.state.setState({ mine: null });
    const edits = mine ? difference(layers.text, text) : [];
    if (edits.length) this.show(layered.types(layers, edits), edits);
    void this.work();
  }
  /** The user gives up what couldn't be sent. */
  drops(): void {
    this.state.setState(NOTHING);
    this.ended(this.isAttached);
  }

  // ---- what the core says

  /** A new link: whatever was said since the last one is missed. */
  comes(): void {
    [this.needsText, this.tries] = [true, 0];
    if (this.state.getState().isStuck) this.state.setState({ isStuck: false });
    void this.work();
  }
  /** Its pairing is over. */
  goes(): void {
    this.isGone = true;
    this.state.setState(NOTHING);
  }
  patched(message: DocPatch | DocAnew): void {
    if (!this.isOpening && message.doc !== this.doc) return;
    this.waiting.push(message);
    this.takesIn();
  }
  colour(message: DocSyntax): void {
    if (message.doc !== this.doc) return;
    this.coloured = said(this.coloured, message);
    const { layers } = this.state.getState();
    if (layers && this.coloured?.rev === layers.rev) this.show(layers, []);
  }
  /** All that waits and is of the text that is here now. */
  private takesIn(): void {
    while (this.waiting.length && !this.isOpening && !this.needsText) {
      const [next] = this.waiting, layers = this.state.getState().layers!;
      if (next.doc === this.doc && next.rev > layers.rev) {
        // (the one between can be our own batch, whose answer isn't here yet)
        if (next.rev > layers.rev + 1 && layers.sent) return;
        const edits = "changes" in next && next.rev === layers.rev + 1 ? heard(next.changes, layers.core) : null;
        if (!edits || !("changes" in next)) {
          this.needsText = true;
          break;
        }
        const { layers: now, theirs } = layered.hears(layers, edits, next.by, this.serial);
        this.show(now, theirs);
      }
      this.waiting.shift();
    }
    if (this.needsText) void this.work();
  }

  // ---- one thing after the other

  private work(): Promise<void> {
    return (this.working ??= this.works());
  }
  private async works(): Promise<void> {
    await null; // (whoever called this goes on first)
    try {
      for (let next; (next = this.next()); ) await next();
    } finally {
      this.working = null;
    }
    if (this.isNeeded || this.isGone) return;
    this.ended(this.isAttached);
  }
  private get isNeeded(): boolean {
    return this.screens > 0 || this.holds || this.wishes.length > 0;
  }
  private next(): (() => Promise<void>) | undefined {
    const { layers, mine, isStuck } = this.state.getState();
    if (this.isGone || isStuck || !this.isNeeded || this.core.shown.getState().link.is !== "live") return;
    if (!layers || this.needsText) return () => this.opens();
    if (mine !== null) return;
    return layers.typed.length ? () => this.sends(layers) : this.wishes.shift();
  }
  /** Nothing goes on until the user has seen why. */
  private stops(problem: string | null): void {
    this.wishes = [];
    this.state.setState({ problem, isStuck: true });
  }

  /** Something went wrong that another text may mend. */
  private again(problem: string | null): void {
    this.needsText = true;
    if (++this.tries >= TRIES_MAX) this.stops(problem);
  }

  /** Where the core finds it. A tab that shows another file by now isn't asked. */
  private target(): DocTarget | null {
    const { views } = this.core.shown.getState(), row = this.doc ? views.docs?.[this.doc] : undefined;
    if (!this.tab) return { kind: "path", path: this.path };
    const shows = views.tabs?.[this.tab]?.shows;
    if (shows?.kind === "doc" && (shows.doc === this.doc || shows.path === (row?.path ?? this.path))) return { kind: "tab", tab: this.tab };
    // (a browser gets only the name of a file that is in no folder shown to it, and can't open it by that)
    return row?.tabs.length ? { kind: "tab", tab: row.tabs[0] } : row ? { kind: "path", path: row.path } : null;
  }
  private async opens(): Promise<void> {
    const target = this.target(), { link } = this.core.shown.getState();
    if (!target) return this.stops("This document was closed.");
    [this.isOpening, this.needsText, this.waiting] = [true, false, []];
    const ended = await this.core.run("doc.open", { target, attach: true, interactive: this.isEditor }, { link: link.no });
    const text = ended.end === "ok" ? await this.core.payload(ended.reply.text) : null;
    this.isOpening = false;
    if (this.isGone) return;
    this.isAttached ||= ended.end === "ok";
    if (ended.end === "refused" || (ended.end === "not_run" && ended.why === "not_allowed")) {
      this.needsText = true;
      return this.stops(words(ended));
    }
    // (it was lost, or damaged: once more, on this link or on the next)
    if (ended.end !== "ok" || text?.end !== "whole") return this.again("The text of this document doesn't arrive.");
    this.opened(ended.reply, taken(textOf(text.bytes)));
    this.takesIn();
  }
  private opened(reply: DocOpenReply, text: string): void {
    const { layers, mine } = this.state.getState();
    let now = layers ?? layered.fresh(text, reply.rev), lost = mine;
    if (now.sent) {
      const fate = reply.doc === this.doc ? fateOf(reply, this.sent!) : "unknown";
      if (fate === "unknown") {
        if (now.text !== text) lost = now.text;
        now = layered.fresh(now.text, now.rev);
      } else now = fate === "taken" ? layered.wasTaken(now, reply.rev) : layered.wasNotTaken(now);
      this.sent = null;
    }
    if (reply.doc !== this.doc) this.coloured = null;
    [this.doc, this.serial] = [reply.doc, reply.serial];
    const { layers: all, theirs } = layered.anew(now, text, reply.rev);
    this.show(all, theirs, { mine: lost, problem: null });
  }

  private async sends(layers: Layers): Promise<void> {
    const now = layered.sends(layers);
    this.sent = { base: now.rev, serial: this.serial };
    this.show(now, []);
    const ended = await this.core.run("doc.edit", { doc: this.doc!, base_rev: now.rev, changes: told(now.sent!, now.core), group: `${this.step.number}` });
    if (this.isGone) return;
    // (nobody can tell: the text's history may)
    if (ended.end === "unknown") return void (this.needsText = true);
    this.answered(ended);
    this.sent = null;
    this.takesIn();
  }
  private answered(ended: Exclude<Ended<"doc.edit">, { end: "unknown" }>): void {
    const layers = this.state.getState().layers!;
    if (ended.end === "ok" || ended.end === "done") {
      const rev = ended.end === "ok" ? ended.reply.rev : null;
      if (rev !== layers.rev + 1) this.needsText = true;
      this.tries = 0;
      return this.show(layered.wasTaken(layers, rev ?? layers.rev), []);
    }
    this.show(layered.wasNotTaken(layers), []);
    // (the link isn't there: the next one brings the text)
    if (ended.end === "not_run" && (ended.why === "offline" || ended.why === "link_lost")) this.needsText = true;
    else if (ended.end === "refused" && OF_ANOTHER_TEXT.includes(ended.refusal.code)) this.again(words(ended));
    else this.stops(words(ended));
  }

  /** The core changes the text itself, and tells everybody: also whoever asked, and before it answers. */
  private async changes(ending: Promise<Ended<"doc.undo" | "doc.redo" | "doc.reload">>): Promise<void> {
    const ended = await this.says(ending), { layers } = this.state.getState();
    if (ended.end === "ok" && layers && ended.reply.rev > layers.rev) this.needsText = true;
  }
  private async says<E extends Ended>(ending: Promise<E>): Promise<E> {
    const ended = await ending;
    if (!this.isGone) this.state.setState({ problem: words(ended) });
    return ended;
  }

  // ---- what the user sees

  /** `moves`: what makes the new text of the one that is shown. */
  private show(layers: Layers, moves: Edits, more: Partial<State> = {}): void {
    const before = this.state.getState();
    let { selection, colours } = before;
    if (moves.length) {
      const { from, to } = selection, end = moved(to, moves, false);
      selection = { from: from === to ? end : Math.min(moved(from, moves, true), end), to: end };
      colours = colours && coloursAfter(colours, moves);
    }
    // (others can put a `\n` behind a `\r`. That is one line end then, and here it would be two)
    if (layers.core.includes("\r\n")) this.needsText = true;
    this.step.at = moved(this.step.at, moves, false);
    if (this.coloured?.rev === layers.rev) colours = over(this.coloured, layers);
    this.state.setState({ layers, selection, colours, isPlain: this.coloured !== null && this.coloured.tokens === null, ...more });
  }
}

/** Whether the batch is in the text that came, by what the history says: which revision is this client's last, and how far back
 *  it is known. (Nothing else of this client's was under way.) */
function fateOf(reply: DocOpenReply, { base, serial }: { readonly base: Count; readonly serial: Serial }): "taken" | "not_taken" | "unknown" {
  if (reply.serial !== serial) return "unknown";
  if (reply.mine !== undefined && reply.mine > base) return "taken";
  return reply.oldest_base <= base ? "not_taken" : "unknown";
}

/** Whether a document has text that isn't in its file. */
export const isUnsaved = (row: DocRow | undefined): boolean => row !== undefined && row.saved !== row.rev;
