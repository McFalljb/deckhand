// One document that this page has open: its text with all that the user did to it, and all that goes to and fro about it.
//
// **It is one document of the core from its first reply to its end.** What was typed in it goes only into that one, which is asked for
// by its id. If the core doesn't have it any more (it was started anew, say, or lost its store, which counts the ids), what was typed
// goes on by itself only into the same file: one of the same whole path. Else it stays here as a draft, and the user says what becomes
// of it.
//
// **One thing at a time, in the order in which the user did them** (layers.ts). The next one begins when it is known what became of the
// last. So there are never two batches under way. And when the text comes again, after a lost link too, all that was sent before it has
// ended: the link's own code finds that out. Only of what ends as `unknown` the document's history has to say whether it was taken. If
// not even that can, both texts are shown and the user chooses.
//
// While something is under way, typing goes on, and all of it is the next batch. (v1 waited 16 ms before each. That only made the first
// letter late: a batch is as long on its way as that, or nobody types so fast.)

import { createStore, type StoreApi } from "zustand/vanilla";
import type { Core, Heard } from "../../net/core.ts";
import type { Count, DocId, DocOpenReply, DocRow, DocSyntax, DocTarget, ErrorCode, FileArg, LineEnd, OnDisk, Serial, TabId } from "../../net/protocol.ts";
import type { Ended } from "../../net/requests.ts";
import { textOf } from "../../net/frames.ts";
import { after as coloursAfter, over, said, type Colours } from "./colours.ts";
import { difference } from "./difference.ts";
import { after, composed, moved, transform, type Edits } from "./edits.ts";
import * as layered from "./layers.ts";
import { isBatch, type Act as Wish, type Batch, type Layers } from "./layers.ts";
import { bytesIn, heard, taken, told, typed } from "./text.ts";
import { words } from "../words.ts";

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
  /** An input method was still at its last word when the field went. So nothing is sent until the user types on or says so. */
  readonly isParked: boolean;
  /** This page's text, if nobody can tell where in the core's all that belongs which was typed, or whether it is there. `layers` has
   *  the core's then, and the user chooses one of the two. */
  readonly mine: string | null;
  /** The core doesn't have it any more. If it is stuck, too, it is a draft: what was typed in it is only here. */
  readonly isOver: boolean;
  /** A screen shows it as its tab does, with all that is asked about it. */
  readonly isShown: boolean;
}
const NOTHING: State = { layers: null, selection: { from: 0, to: 0 }, colours: null, isPlain: false, problem: null, isStuck: false, isParked: false, mine: null, isOver: false, isShown: false };
/** What went wrong, or what is asked, in words for the user. */
export const says = ({ problem, isParked }: State): string | null => (isParked ? "The last word wasn't finished, so it wasn't sent." : problem);
/** What an editor does when somebody outside of it asks, like the palette. `line`: from 1 on. */
export type Act = "find" | "wrap" | { readonly line: number };
/** What the core says of a document by itself. */
export type Said = Extract<Heard, { type: "doc.patch" | "doc.anew" | "doc.syntax" }>;
/** The others that this page has (documents.ts). */
export interface Others {
  /** The page doesn't have this one any more. `closes`: the core still has it open for the page. */
  gone(it: Document, closes: boolean): void;
  /** Another one that is the same of the core's. */
  sameAs(it: Document): Document | undefined;
  /** What its file is now, if the core doesn't have this one any more. `null`: nobody can tell which file that is. */
  next(it: Document): Document | null;
}

/** The text is asked for so many times in a row, if each time it doesn't arrive or what was typed isn't taken on it. */
const TRIES_MAX = 3;
/** So much of what others do is kept while the text is on its way. If it is more, the text is asked for once more. */
const WAITING_MAX = 1000;
const WAITING_BYTES_MAX = 8 << 20;
/** An edit is refused like this if the text that it was of isn't the core's any more. */
const OF_ANOTHER_TEXT: readonly ErrorCode[] = ["stale", "not_found", "bad_arguments"];
/** Typing goes on in one undo step if it goes on at the same place within so many milliseconds. */
const PAUSE_MS = 1000;
const NO_LINK = words({ end: "not_run", why: "offline" });
/** Why nothing goes on as it was meant to, and that nothing is done any more of what the user wanted after that. */
const whyEnds = (why: string | null, { list }: Layers): string | null => [why, list.every(isBatch) ? null : "What you wanted done after that wasn't done."].filter(Boolean).join(" ") || null;

let made = 0;
/** Undo steps have numbers of their own as long as the page lives: the core joins two of one number. */
let steps = 0;
export class Document {
  /** For whoever draws it. It is the same one as long as this page has it, and goes on with what it becomes. */
  key = ++made;
  private readonly own: StoreApi<State> = createStore<State>(() => NOTHING);
  /** As the core names it. `null`: it hasn't said so yet. */
  doc: DocId | null;
  /** The tab that shows it, or did last. `null`: none ever did. */
  tab: TabId | null;
  /** Its row in the views, or the last one that it had. */
  row: DocRow | null = null;
  /** The user types in it here. */
  isEditor = false;
  /** An input method holds text in the field that isn't typed yet. */
  isMarking = false;
  /** The editor that shows it. */
  editor: ((act: Act) => boolean) | null = null;
  /** Those that show it, each by its tab (or inline editor when `tab` is null and `isEditor` is true). */
  private screens: { readonly tab: TabId | null; readonly isEditor: boolean }[] = [];
  private readonly core: Core;
  private readonly others: Others;
  /** Whoever shows this one shows that one now. */
  private heir: Document | null = null;

  /** The text has to come whole: at first, and when something of it was missed. */
  private needsText = true;
  private tries = 0;
  /** Of the core, and not taken in yet: the text that they are of isn't here. And how many bytes they take, about. */
  private waiting: Said[] = [];
  private waitingBytes = 0;
  /** Where a save or action refusal goes if every editor screen closed before the command finished. */
  onLostProblem: ((problem: string) => void) | null = null;
  private isOpening = false;
  /** The core has it open for this page. */
  private isAttached = false;
  private isGone = false;
  /** This client, as the document's history has it. */
  private serial: Serial = "0";
  private lineEnd: LineEnd = "lf";
  private isReadonly = false;
  private savedRev: Count | undefined = undefined;
  private readonly named: FileArg;
  /** What the batch under way was of, and whose. `isDone`: the core said that it was taken, and not as which revision. */
  private sent: { readonly base: Count; readonly serial: Serial; readonly isDone: boolean } | null = null;
  private working: Promise<void> | null = null;
  private coloured: Colours | null = null;
  /** The undo step that is being typed, where it goes on, and until when. */
  private step = { number: 0, at: -1, until: 0 };
  /** What was done to the text since the field that shows it had it. `null`: there is none. */
  private since: Edits | null = null;

  /** `named`: its file, until the views have a row of it. */
  constructor(core: Core, doc: DocId | null, tab: TabId | null, named: FileArg, others: Others) {
    [this.core, this.doc, this.tab, this.named, this.others] = [core, doc, tab, named, others];
    this.looks();
  }

  // ---- for the screens

  /** The one to show in its place. */
  get now(): Document {
    return this.heir?.now ?? this;
  }
  get state(): StoreApi<State> {
    return this.now.own;
  }
  /** Where its file is, as far as this page was told. */
  get path(): FileArg {
    return this.row?.path ?? this.named;
  }
  /** A screen shows it, as this tab does, as an inline editor, or only to read it. What comes back: it doesn't any more. */
  enters(tab: TabId | null, isEditor: boolean): () => void {
    if (this.heir) return this.heir.enters(tab, isEditor);
    if ((tab && this.tab !== tab) || (isEditor && !this.isEditor)) {
      if (tab) this.tab = tab;
      this.isEditor ||= isEditor;
      this.needsText = true;
    }
    const screen = { tab, isEditor };
    this.shown([...this.screens, screen]);
    return () => {
      const { now } = this, { screens } = now, at = screens.indexOf(screen);
      now.shown(screens.filter((_, n) => n !== at));
    };
  }
  private shown(screens: { readonly tab: TabId | null; readonly isEditor: boolean }[]): void {
    this.screens = screens;
    this.state.setState({ isShown: screens.some((it) => it.tab !== null || it.isEditor) });
    void this.work();
  }
  /** Fallback row from `doc.open`/`doc.save` replies when `views.docs` has not published a row yet. */
  fallbackRow(): DocRow | null {
    const layers = this.state.getState().layers;
    if (!this.doc || !layers) return null;
    return {
      doc: this.doc,
      path: this.path,
      rev: layers.rev,
      saved: this.savedRev,
      disk: "same",
      line_end: this.lineEnd,
      readonly: this.isReadonly,
      tabs: [],
      recovery: "kept",
    };
  }
  /** Something that was typed isn't in the core's text, as far as this page knows. */
  get holds(): boolean {
    const { layers, mine } = this.state.getState();
    return this.isMarking || mine !== null || (layers !== null && layers.list.some(isBatch));
  }
  /** All that was typed is in the core's text. `false`: some of it couldn't be sent. */
  async settled(): Promise<boolean> {
    await this.work();
    return this.heir ? this.heir.settled() : !this.holds;
  }

  /** What the user did in a field with this text. `at`: when, in milliseconds. */
  types(raw: Edits, selection: Selection, at: number): void {
    if (this.heir) return this.heir.types(raw, selection, at);
    const { layers, mine } = this.state.getState(), { step } = this;
    if (!layers || mine !== null || !raw.length) return this.selects(selection);
    const edits = raw.map((edit) => typed(edit, layers.text, this.row?.line_end ?? this.lineEnd)), [first, last] = [edits[0], edits[edits.length - 1]];
    const goesOn = edits.length === 1 && at < step.until && (first.at === step.at || first.at + first.delete === step.at);
    // (what still waits to be sent goes as one batch, and so in one step)
    if (!goesOn && !layered.isOpen(layers)) step.number = ++steps;
    this.show(layered.types(layers, edits, step.number), edits, { selection, isParked: false, ...(this.needsText ? {} : { isStuck: false, problem: null }) });
    [step.at, step.until] = [moved(last.at, edits, true), at + PAUSE_MS];
    void this.work();
  }
  selects(selection: Selection): void {
    const { from, to } = this.state.getState().selection;
    if (from !== selection.from || to !== selection.to) this.state.setState({ selection });
  }
  /** A text field has the text as it is now. (`false`: it is gone.) */
  seen(isThere = true): void {
    this.now.since = isThere ? [] : null;
  }
  /** What the user did in that field, as edits of what it had then. */
  reads(edits: Edits, { from, to }: Selection, at: number): void {
    if (this.heir) return this.heir.reads(edits, { from, to }, at);
    const theirs = this.since ?? [], over = transform(theirs, edits, false);
    this.types(transform(edits, theirs, true), { from: moved(from, over, false), to: moved(to, over, false) }, at);
    this.since = over;
  }
  /** The field is gone, and an input method still held this in it. It is typed text now, and goes when the user goes on or says so. */
  keeps(edits: Edits, selection: Selection): void {
    if (this.heir) return this.heir.keeps(edits, selection);
    const { mine } = this.state.getState();
    this.isMarking = false;
    if (!edits.length) return;
    if (mine !== null) return this.state.setState({ mine: after(mine, transform(edits, this.since ?? [], true)) });
    this.reads(edits, selection, 0);
    this.state.setState({ isParked: true });
  }

  undo(): void {
    this.wants({ does: "undo" });
  }
  redo(): void {
    this.wants({ does: "redo" });
  }
  /** The file's text again. `losing`: the unsaved revision that the user agreed to lose. */
  reload(losing: Count | undefined): void {
    this.wants({ does: "reload", losing });
  }
  keep(): void {
    this.wants({ does: "keep" });
  }
  /** Writes all that was typed until now to the file. `replacing`: what is there, which the user saw beside this text (`seen`) and chose to
   *  write over. */
  save(replacing?: OnDisk, seen?: string): void {
    const { layers } = this.state.getState();
    if (layers) this.wants({ does: "save", rev: layers.rev, replacing, seen });
  }
  private wants(wish: Wish): void {
    if (this.heir) return this.heir.wants(wish);
    const { layers, isStuck, isParked, mine } = this.state.getState();
    // (it says already why nothing goes on)
    if (!layers || isStuck || isParked || mine !== null) return;
    if (this.core.shown.getState().link.is !== "live") return this.state.setState({ problem: NO_LINK });
    this.step.until = 0;
    this.state.setState({ layers: layered.wants(layers, wish) });
    void this.work();
  }
  /** After a problem: once more. */
  retry(): void {
    [this.needsText, this.tries] = [true, 0];
    this.state.setState({ isStuck: false, isParked: false, problem: null });
    void this.work();
  }
  /** Which of the two texts it is. */
  chooses(mine: boolean): void {
    const { layers, mine: text } = this.state.getState();
    if (!layers || text === null) return;
    const edits = mine ? difference(layers.text, text) : [];
    this.show(layered.types(layers, edits, ++steps), edits, { mine: null });
    void this.work();
  }
  /** Nobody needs it any more, or the user gives up what couldn't be sent. */
  drops(): void {
    if (this.isGone) return;
    this.goes();
    this.others.gone(this, this.isAttached);
  }

  // ---- what the core says

  /** A new link: whatever was said since the last one is missed. */
  comes(): void {
    const { isStuck, problem } = this.state.getState();
    [this.needsText, this.tries, this.isAttached] = [true, 0, false];
    if (isStuck || problem === NO_LINK) this.state.setState({ isStuck: false, problem: null });
    void this.work();
  }
  /** Its pairing is over. */
  goes(): void {
    this.isGone = true;
    this.own.setState(NOTHING);
  }
  /** The core doesn't have it any more. From here on its id says nothing: another one can have it, if the core lost its store. */
  ends(): void {
    if (!this.doc) return;
    [this.doc, this.isAttached] = [null, false];
    this.state.setState({ isOver: true });
  }
  /** The views are other ones. */
  looks(): void {
    this.row = this.core.shown.getState().views.docs?.[this.doc!] ?? this.row;
  }
  /** Something is said of a document. */
  hears(message: Said): void {
    if (this.doc === null ? !this.isOpening : message.doc !== this.doc) return;
    if (this.doc && message.type === "doc.syntax") return this.colour(message);
    // (the text that is asked for next has all that is said before)
    if (this.needsText) return;
    this.waiting.push(message);
    this.waitingBytes += sizeOf(message);
    if (this.waiting.length > WAITING_MAX || this.waitingBytes > WAITING_BYTES_MAX) [this.waiting, this.needsText] = [[], true];
    this.takesIn();
  }
  /** All that waits and is of the text that is here now. */
  private takesIn(): void {
    while (this.waiting.length && !this.isOpening && !this.needsText) {
      const [next] = this.waiting, layers = this.state.getState().layers!;
      if (next.doc === this.doc && next.type === "doc.syntax") this.colour(next);
      else if (next.doc === this.doc && next.type !== "doc.syntax" && next.rev > layers.rev) {
        // (the one between can be our own batch, whose answer isn't here yet)
        if (next.rev > layers.rev + 1 && layers.isSent) return;
        const edits = next.type === "doc.patch" && next.rev === layers.rev + 1 ? heard(next.changes, layers.core) : null;
        if (!edits || next.type !== "doc.patch") {
          [this.waiting, this.needsText] = [[], true];
          break;
        }
        const { layers: now, theirs } = layered.hears(layers, edits, next.by, this.serial);
        this.show(now, theirs);
      }
      this.waiting.shift();
    }
    if (!this.waiting.length) this.waitingBytes = 0;
    if (this.needsText) void this.work();
  }
  private colour(message: Extract<Said, DocSyntax>): void {
    this.coloured = said(this.coloured, message);
    const { layers } = this.state.getState();
    if (layers && this.coloured?.rev === layers.rev) this.show(layers, []);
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
    if (!this.isNeeded) this.drops();
  }
  private get isNeeded(): boolean {
    return this.screens.length > 0 || this.holds || (this.state.getState().layers?.list.length ?? 0) > 0;
  }
  private next(): (() => Promise<void>) | undefined {
    const { layers, mine, isStuck, isParked, isOver } = this.state.getState();
    if (this.isGone || isStuck || !this.isNeeded || this.core.shown.getState().link.is !== "live") return;
    if (isOver) return () => this.goesOn();
    if (!layers || this.needsText) return () => this.opens();
    const first = mine === null && !isParked ? layers.list[0] : undefined;
    return first && (isBatch(first) ? () => this.sends(layers) : () => this.does(first));
  }
  /** Nothing goes on until the user has seen why. */
  private stops(problem: string | null): void {
    const { layers } = this.state.getState();
    this.state.setState({ isStuck: true, ...(layers ? { problem: whyEnds(problem, layers), layers: layered.typedOnly(layers) } : { problem }) });
  }
  /** Something went wrong that another text may mend. */
  private again(problem: string | null): void {
    this.needsText = true;
    if (++this.tries >= TRIES_MAX) this.stops(problem);
  }

  private async opens(): Promise<void> {
    const { doc, tab } = this, { link } = this.core.shown.getState();
    const target: DocTarget = doc ? { kind: "doc", doc, for_tab: tab ?? undefined } : tab ? { kind: "tab", tab } : { kind: "path", path: this.path };
    [this.isOpening, this.needsText, this.waiting, this.waitingBytes] = [true, false, [], 0];
    const ended = await this.core.run("doc.open", { target, attach: true, interactive: this.isEditor }, { link: link.no });
    if (this.isGone) return;
    if (ended.end === "ok") {
      // (whatever becomes of its text, from here on the page can let go of it)
      this.doc ??= ended.reply.doc;
      this.isAttached ||= ended.reply.doc === this.doc;
      this.looks();
      const same = this.others.sameAs(this);
      if (same) return this.becomes(same);
    }
    const isAnother = doc && (ended.end === "ok" ? ended.reply.doc !== doc : ended.end === "refused" && ended.refusal.code === "not_found");
    const text = ended.end === "ok" && !isAnother ? await this.core.payload(ended.reply.text) : null;
    this.isOpening = false;
    if (this.isGone) return;
    if (isAnother) return this.ends();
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
    const { layers: before, problem } = this.state.getState(), rev = reply.rev;
    let now = before ?? layered.fresh(text, rev), changed: layered.Changed | null = null;
    const fate = now.isSent ? fateOf(reply, this.sent!) : "none";
    if (fate === "taken") now = layered.wasTaken(now, reply.mine ?? rev);
    if (fate === "not_taken") now = layered.wasNotTaken(now);
    if (fate !== "unknown") changed = layered.anew(now, text, rev);
    [this.serial, this.lineEnd, this.isReadonly, this.savedRev, this.sent] = [reply.serial, reply.line_end, reply.readonly, reply.saved, null];
    if (changed) return this.show(changed.layers, changed.theirs);
    if (now.text === text) return this.show(layered.hasAll(now, rev), [], { isParked: false });
    // Nobody can tell. (What the user wanted done with that text isn't done with another one.)
    const { since } = this;
    this.show(layered.fresh(text, rev), difference(now.text, text), { mine: now.text, isParked: false, problem: whyEnds(problem, now) });
    this.since = since; // (the field still has that text, and no other from here on)
  }

  private async sends(layers: Layers): Promise<void> {
    const now = layered.sends(layers), { edits, step } = now.list[0] as Batch;
    this.sent = { base: now.rev, serial: this.serial, isDone: false };
    this.show(now, []);
    const ended = await this.core.run("doc.edit", { doc: this.doc!, base_rev: now.rev, changes: told(edits, now.core), group: `${step}` });
    if (this.isGone) return;
    // (nobody can tell, or not as what: the text's history may)
    if (ended.end === "unknown" || ended.end === "done") [this.sent, this.needsText] = [{ ...this.sent, isDone: ended.end === "done" }, true];
    else this.answered(ended);
    this.takesIn();
  }
  private answered(ended: Exclude<Ended<"doc.edit">, { end: "unknown" | "done" }>): void {
    const layers = this.state.getState().layers!;
    this.sent = null;
    if (ended.end === "ok") {
      if (ended.reply.rev !== layers.rev + 1) this.needsText = true;
      this.tries = 0;
      return this.show(layered.wasTaken(layers, ended.reply.rev), []);
    }
    this.show(layered.wasNotTaken(layers), []);
    // (the link isn't there: the next one brings the text)
    if (ended.end === "not_run" && (ended.why === "offline" || ended.why === "link_lost")) this.needsText = true;
    else if (ended.end === "refused" && OF_ANOTHER_TEXT.includes(ended.refusal.code)) this.again(words(ended));
    else this.stops(words(ended));
  }

  private asks(wish: Wish): Promise<Ended<"doc.save" | "doc.reload" | "doc.keep" | "doc.undo" | "doc.redo">> {
    const { core } = this, doc = this.doc!;
    if (wish.does === "save") return core.run("doc.save", { doc, rev: wish.rev, replacing: wish.replacing });
    if (wish.does === "reload") return core.run("doc.reload", { doc, losing: wish.losing });
    return core.run(`doc.${wish.does}`, { doc });
  }
  private async does(wish: Wish): Promise<void> {
    const { core } = this.state.getState().layers!;
    // (whoever writes over a file agreed to one text there, and to no other)
    const isAnother = wish.does === "save" && wish.seen !== undefined && wish.seen !== core, end = isAnother ? null : await this.asks(wish);
    if (this.isGone) return;
    // The core tells everybody of a text that it changes itself, also whoever asked, and before it answers.
    const made = end?.end === "ok" && "rev" in end.reply ? end.reply.rev : null, now = layered.acted(this.state.getState().layers!, made);
    if (made === null ? end?.end === "unknown" || end?.end === "done" : made > now.rev) this.needsText = true;
    if (wish.does === "save" && end?.end === "ok" && "saved" in end.reply) this.savedRev = end.reply.saved;
    if (end?.end === "ok" || end?.end === "done") return this.state.setState({ layers: now, problem: null });
    // (what comes after it was meant for the text as it would be then)
    const problem = whyEnds(end ? words(end) : "The text is another one now, so nothing was written: compare again.", now);
    this.state.setState({ layers: layered.typedOnly(now), problem });
    if (this.screens.length === 0 && problem) this.onLostProblem?.(problem);
  }

  // ---- one document in place of another

  /** Whoever shows this one shows that one. */
  private becomes(heir: Document): void {
    if (!heir.screens.length) heir.key = this.key;
    heir.isAttached ||= heir.doc === this.doc && this.isAttached;
    heir.isEditor ||= this.isEditor;
    this.goes();
    this.heir = heir;
    heir.shown([...heir.screens, ...this.screens]);
    this.others.gone(this, false);
  }
  /** The core doesn't have it any more: its file may be another one there. */
  private async goesOn(): Promise<void> {
    const next = this.others.next(this);
    // (there is nothing here to go along)
    if (next && !this.state.getState().layers) return this.becomes(next);
    if (!next || !(await this.goesInto(next, false))) this.stops("This document was closed.");
  }
  /** What was typed in this one goes into that one: the user says so (`isAsked`), or it is the same file. `false`: it stays here. */
  async goesInto(next: Document, isAsked: boolean): Promise<boolean> {
    const leaves = next.enters(null, false), hasText = await next.hasText(), it = next.now;
    if (this.isGone) return leaves(), true;
    const goes = hasText && (isAsked || it.path === this.path) && it.inherits(this, this.state.getState().isParked && !isAsked);
    leaves();
    if (goes) this.becomes(it);
    return goes;
  }
  /** `false`: it won't come by itself. */
  private hasText(): Promise<boolean> {
    return new Promise((done) => {
      const looks = ({ layers, isStuck }: State) => (layers || isStuck || (this.isGone && !this.heir)) && (stop(), done(layers !== null));
      const stop = this.state.subscribe(looks);
      looks(this.state.getState());
    });
  }
  private inherits(from: Document, isParked: boolean): boolean {
    const { layers, mine: has } = this.state.getState(), { layers: old, mine, selection, isStuck, problem: was } = from.state.getState();
    if (!layers || !old || has !== null) return false;
    const problem = whyEnds(isStuck ? null : was, old), text = mine ?? old.text, isKnown = mine === null && !old.isSent;
    // (nobody else was here: it is the same screen that goes on, with its caret and with what its field holds)
    const isAlone = this.screens.length === 1 && !layers.list.length, changed = isAlone && isKnown ? layered.anew(layered.typedOnly(old), layers.core, layers.rev) : null;
    if (isAlone) [this.since, this.isMarking] = [from.since, from.isMarking], this.selects(selection);
    if (changed) return this.show(changed.layers, changed.theirs, { problem, isParked }), true;
    const edits = isKnown ? layered.takesOver(layers, old) : null;
    if (edits) return this.show(layered.types(layers, edits, ++steps), edits, { problem, isParked }), true;
    // (one text can wait for the user here, and nothing else beside it)
    if (text !== layers.text && layers.list.length) return false;
    this.show(layers, isAlone ? difference(text, layers.text) : [], { mine: text === layers.text ? null : text, problem });
    return true;
  }

  // ---- what the user sees

  /** `moves`: what makes the new text of the one that is shown. */
  private show(layers: Layers, moves: Edits, more: Partial<State> = {}): void {
    let { selection, colours } = this.state.getState();
    if (moves.length) [selection, colours] = [along(selection, moves), colours && coloursAfter(colours, moves)];
    // (others can put a `\n` behind a `\r`. That is one line end then, and here it would be two)
    if (layers.core.includes("\r\n")) this.needsText = true;
    this.since &&= composed(this.since, moves);
    this.step.at = moved(this.step.at, moves, false);
    if (this.coloured?.rev === layers.rev) colours = over(this.coloured, layers);
    this.state.setState({ layers, selection, colours, isPlain: this.coloured !== null && this.coloured.tokens === null, ...more });
  }
}
function along({ from, to }: Selection, moves: Edits): Selection {
  const end = moved(to, moves, false);
  return { from: from === to ? end : Math.min(moved(from, moves, true), end), to: end };
}
const sizeOf = (it: Said): number => (it.type === "doc.patch" ? it.changes.reduce((n, { insert }) => n + 100 + bytesIn(insert), 0) : it.type === "doc.syntax" ? 8 * (it.runs?.length ?? 0) : 0);

/** Whether the batch is in the text that came, by what the history says: which revision is this client's last, and how far back
 *  it is known. (Nothing else of this client's was under way.) */
function fateOf(reply: DocOpenReply, { base, serial, isDone }: { readonly base: Count; readonly serial: Serial; readonly isDone: boolean }): "taken" | "not_taken" | "unknown" {
  if (isDone) return "taken";
  if (reply.serial !== serial) return "unknown";
  if (reply.mine !== undefined && reply.mine > base) return "taken";
  return reply.oldest_base <= base ? "not_taken" : "unknown";
}

/** Whether a document has text that isn't in its file. */
export const isUnsaved = (row: DocRow | undefined): boolean => row !== undefined && row.saved !== row.rev;
/** What was typed in one that the core doesn't have any more, and that nobody can tell where it belongs. It is only here. */
export function isDraft(it: Document): boolean {
  const { isOver, isStuck } = it.state.getState();
  return isOver && isStuck;
}
