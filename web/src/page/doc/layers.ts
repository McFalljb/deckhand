// What this page has of a document, and nothing else: the core's text at a revision, and one list of what the user did to it
// since, in the order in which they did it. A thing in the list is a batch of typing, or an act like undo or save. The first is
// under way or comes next, and nothing overtakes. What the user sees is the core's text with every batch in it: an act changes
// nothing until the core has done it. What comes from others goes into the core's text, and every batch is moved over it by the
// core's own rule, so that the page comes to the core's text whatever crossed on the way.
//
// Each of these gives new layers and changes none. Where the text that the user sees becomes another one by it, and not by
// what they typed, it says as `theirs` what was done to it: carets, colours and what an input method still holds go along.

import type { Count, OnDisk, Serial } from "../../net/protocol.ts";
import { difference } from "./difference.ts";
import { after, composed, isFirst, transform, type Edit, type Edits } from "./edits.ts";
import { bytesIn, fitting, isBorder, Lines, shown } from "./text.ts";

/** Of the text that has every batch before it. `step`: the undo step that it belongs to. It goes to the core also if others left
 *  nothing of it: an undo behind it is of this step. `isLess`: others took something of it. Without that mark this step would vanish if
 *  the user deletes the rest of it themselves before it goes, and the undo would take back the step before it. */
export interface Batch {
  readonly edits: Edits;
  readonly step: number;
  readonly isLess?: boolean;
}
/** `save`: the revision that the user saw, or that what they did before it came to. What it writes over (`replacing`) they saw beside one
 *  text of theirs (`seen`), and it writes no other. */
export type Act =
  | { readonly does: "undo" | "redo" | "keep" }
  | { readonly does: "reload"; readonly losing?: Count }
  | { readonly does: "save"; readonly rev: Count; readonly replacing?: OnDisk; readonly seen?: string };
export type Thing = Batch | Act;
export const isBatch = (it: Thing | undefined): it is Batch => it !== undefined && "edits" in it;

export interface Layers {
  readonly rev: Count;
  /** The core's text at `rev`. */
  readonly core: string;
  readonly list: readonly Thing[];
  /** The first of the list is a batch, and it was sent. */
  readonly isSent: boolean;
  /** All of it: what the user sees. */
  readonly text: string;
}
export interface Changed {
  readonly layers: Layers;
  /** Of the text that the user saw until now. */
  readonly theirs: Edits;
}

/** What one `doc.edit` takes (`DOC_OPS_MAX` and `DOC_EDIT_BYTES_MAX` in the protocol crate). */
export const CHANGES_MAX = 1000;
export const BYTES_MAX = 1 << 20;

export const fresh = (core: string, rev: Count): Layers => ({ rev, core, list: [], isSent: false, text: core });
/** All that the user typed and the core's text doesn't have, as one batch of that. */
export const unsent = ({ list }: Layers): Edits => list.filter(isBatch).reduce<Edits>((all, { edits }) => composed(all, edits), []);

/** Whether what is typed next belongs to the last batch. An act behind that closes it, and that it was sent. */
export const isOpen = ({ list, isSent }: Layers): boolean => isBatch(list[list.length - 1]) && !(isSent && list.length === 1);
/** The user changed what they see. */
export function types(it: Layers, edits: Edits, step: number): Layers {
  const last = isOpen(it) ? (it.list[it.list.length - 1] as Batch) : null, before = last ? it.list.slice(0, -1) : it.list;
  const all = composed(last?.edits ?? [], edits);
  // (what was typed and deleted again before it went is no step)
  return { ...it, list: all.length || last?.isLess ? [...before, { step, ...last, edits: all }] : before, text: after(it.text, edits) };
}
/** The user wants something done, once all that they did before it is. */
export const wants = (it: Layers, act: Act): Layers => ({ ...it, list: [...it.list, act] });
/** The first of the list, an act, is over. `rev`: what it made of the text. */
export function acted(it: Layers, rev: Count | null): Layers {
  if (isBatch(it.list[0])) throw new Error("typing would be lost with an act that is over");
  return { ...it, list: named(it.list.slice(1), rev) };
}
/** Nothing is done any more of what the user wanted. */
export const typedOnly = (it: Layers): Layers => ({ ...it, list: it.list.filter(isBatch) });
/** What was done comes to this revision. So that is the one which a save behind it means. */
const named = (list: readonly Thing[], rev: Count | null): readonly Thing[] =>
  rev === null ? list : list.map((it) => (!isBatch(it) && it.does === "save" ? { ...it, rev } : it));

/** The first of the list, a batch, goes, as much of it as one message takes. Never while another one is under way. */
export function sends(it: Layers): Layers {
  const [first, ...rest] = it.list;
  if (it.isSent || !isBatch(first)) throw new Error("two things are under way in a document, or none is to be sent");
  const [now, later] = cut(first.edits);
  return { ...it, isSent: true, list: [{ ...first, edits: now }, ...(later.length ? [{ ...first, edits: later }] : []), ...rest] };
}
function cut(edits: Edits): [Edit[], Edit[]] {
  const now: Edit[] = [], later: Edit[] = [];
  let room = BYTES_MAX, by = 0;
  for (const edit of edits) {
    const part = later.length || now.length === CHANGES_MAX ? 0 : fits(edit.insert, room);
    if (part === edit.insert.length && !later.length && now.length < CHANGES_MAX) now.push(edit);
    else if (part) {
      now.push({ ...edit, insert: edit.insert.slice(0, part) });
      later.push({ at: edit.at + by + part, delete: 0, insert: edit.insert.slice(part) });
    } else {
      later.push({ ...edit, at: edit.at + by });
      continue;
    }
    const { insert, delete: gone } = now[now.length - 1];
    room -= bytesIn(insert);
    by += insert.length - gone;
  }
  return [now, later];
}
/** How much of it has room, without cutting a letter from its accents. (Only one that has a hundred of them is.) */
function fits(text: string, room: number): number {
  const most = fitting(text, room);
  for (let at = most; at > 0 && at > most - 100; at--) if (isBorder(text, at)) return at;
  return most;
}

/** The batch that was sent is in the core's text, as this revision. */
export function wasTaken(it: Layers, rev: Count): Layers {
  return { ...it, rev, core: after(it.core, (it.list[0] as Batch).edits), isSent: false, list: named(it.list.slice(1), rev) };
}
/** It isn't, and never will be. */
export const wasNotTaken = (it: Layers): Layers => ({ ...it, isSent: false });

/** Moves every batch over what was done to the text that they are of. `isMineFirst`: at one place, what was typed here. */
function over(it: Layers, theirs: Edits, isMineFirst: boolean): { list: readonly Thing[]; theirs: Edits } {
  const list = it.list.map((thing) => {
    if (!isBatch(thing)) return thing;
    const edits = transform(thing.edits, theirs, isMineFirst);
    theirs = transform(theirs, thing.edits, !isMineFirst);
    return { ...thing, edits, isLess: thing.isLess || deletes(edits) < deletes(thing.edits) };
  });
  return { list, theirs };
}
const deletes = (edits: Edits): number => edits.reduce((n, edit) => n + edit.delete, 0);
/** The next batch of the core's text is somebody else's, or an undo of our own. `mine`: this client. */
export function hears(it: Layers, edits: Edits, by: Serial, mine: Serial): Changed {
  const { list, theirs } = over(it, edits, isFirst(mine, by));
  return { layers: { ...it, rev: it.rev + 1, core: after(it.core, edits), list, text: after(it.text, theirs) }, theirs };
}

/** The core's text came whole. By then it has to be known what became of the batch that was sent. `null`: nobody can tell where
 *  what was typed belongs in that text. (The core could say what was done since a revision, and then nobody would have to ask. That is
 *  more protocol than it is worth.) */
export function anew(it: Layers, core: string, rev: Count): Changed | null {
  if (it.isSent) throw new Error("nobody knows whether that text has the batch that was sent");
  const edits = between(it.core, core, unsent(it));
  if (!edits) return null;
  const { list, theirs } = over(it, edits, true);
  return { layers: { ...it, rev, core, list, text: after(it.text, theirs) }, theirs };
}
/** The core's text came whole, and is what the user sees already: of each step nothing is left to do. It is still a step. */
export const hasAll = (it: Layers, rev: Count): Layers => ({ rev, core: it.text, text: it.text, isSent: false, list: it.list.map((thing) => (isBatch(thing) ? { ...thing, edits: [], isLess: true } : thing)) });
/** What was typed in another copy of the same file, as edits of what the user sees in this one. `null`: nobody can tell. */
export function takesOver(it: Layers, old: Layers): Edits | null {
  const mine = unsent(old), edits = old.isSent ? null : between(old.core, it.core, mine);
  return edits && transform(transform(mine, edits, true), unsent(it), false);
}
/** Both texts begin and end with this line, which no text has (it is half a letter). So whatever stands at an end stands beside something, as
 *  in the middle. */
const EDGE = "\udc00\n";
/** So many letters are looked through at most, each time that a place is looked for: about a second. */
const LOOKED_AT_MAX = 1 << 30;
/** What others did to make `to` of `from`, if nothing of that touches `mine`, which is of `from`: the lines that stand around each edit are
 *  there once in both, and in the same order. `null`: nobody can tell where it belongs. */
function between(from: string, to: string, mine: Edits): Edits | null {
  if (from === to || !mine.length) return difference(from, to);
  const [old, now] = [from, to].map((text) => EDGE + text + EDGE), lines = new Lines(shown(old)), theirs: Edit[] = [];
  if (mine.length * (old.length + now.length) > LOOKED_AT_MAX) return null;
  // both are known up to here
  let at = EDGE.length, atNow = at;
  const others = (end: number, endNow: number) => theirs.push(...difference(old.slice(at, end), now.slice(atNow, endNow)).map((it) => ({ ...it, at: it.at + at - EDGE.length })));
  for (const edit of mine) {
    const [begins, ends, is] = around(edit, old, now, lines);
    // (what overlaps the piece before has to stand there as that does)
    if (is < 0 || (begins < at ? is - begins !== atNow - at : is < atNow)) return null;
    others(begins, is);
    if (ends > at) [at, atNow] = [ends, is + ends - begins];
  }
  others(old.length - EDGE.length, now.length - EDGE.length);
  return theirs;
}
/** Where the lines stand `now` that an edit takes something of, or that a place stands between. They are looked for twice: with as many
 *  above them as it takes until there is no other such piece, and with as many below. If others changed something only above, those below
 *  still tell where it is, and the other way round. By one piece of both nobody could tell in a row of equal lines: `b a a` is once in
 *  `b a a c` and once in `b a a a c`, and which `a` is the new one? The same goes for `p a b a c` and `p a b a b a c`.
 *  What comes back: both pieces as one, and where that is. Below 0: it isn't there, or the two name two places. */
function around({ at: place, delete: gone }: Edit, old: string, now: string, lines: Lines): [number, number, number] {
  // (whatever is right beside the edit belongs to a piece, so nothing that others did touches it)
  const at = place + EDGE.length, first = lines.of(at - 1), last = lines.of(at + gone) + 1;
  let begins = lines.from(first), ends = lines.from(last);
  const [from, to] = gone ? [lines.from(lines.of(at)), lines.from(lines.of(at + gone - 1) + 1)] : [begins, ends];
  for (let more = 1; onlyPlaceOf(old.slice(begins, to), old) < 0; more *= 2) begins = lines.from(Math.max(first - more, 0));
  for (let more = 1; onlyPlaceOf(old.slice(from, ends), old) < 0; more *= 2) ends = lines.from(Math.min(last + more, lines.count - 1));
  const above = onlyPlaceOf(old.slice(begins, to), now), below = onlyPlaceOf(old.slice(from, ends), now);
  // (a line that is a piece of a longer one now is another line)
  const isThere = above >= 0 && below >= 0 && above - begins === below - from && (above === 0 || shown(now[above - 1]) === "\n");
  return [begins, ends, isThere ? above : -1];
}
/** Below 0: it isn't there, or more than once. */
function onlyPlaceOf(piece: string, text: string): number {
  const at = text.indexOf(piece);
  return text.indexOf(piece, at + 1) < 0 ? at : -1;
}

/** For the tests: what must be true of them, whatever happened. */
export function check({ core, list, isSent, text }: Layers): void {
  if (list.filter(isBatch).reduce((text, { edits }) => after(text, edits), core) !== text) throw new Error("what the user sees isn't the core's text with every batch");
  if (isSent && !isBatch(list[0])) throw new Error("something was sent that isn't a batch");
}
