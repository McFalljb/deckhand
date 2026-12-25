// What this page has of a document, and nothing else: the core's text at a revision, and one list of what the user did to it
// since, in the order in which they did it. A thing in the list is a batch of typing, or an act like undo or save. The first is
// under way or comes next, and nothing overtakes. What the user sees is the core's text with every batch in it: an act changes
// nothing until the core has done it. What comes from others goes into the core's text, and every batch is moved over it by the
// core's own rule, so that the page comes to the core's text whatever crossed on the way.
//
// Each of these gives new layers and changes none. Where the text that the user sees becomes another one by it, and not by
// what they typed, it says as `theirs` what was done to it: carets, colours and what an input method still holds go along.

import type { Count, OnDisk, Serial } from "../../net/protocol.ts";
import { changes } from "./difference.ts";
import { after, composed, isFirst, transform, type Edit, type Edits } from "./edits.ts";
import { bytesIn, fitting, isBorder } from "./text.ts";

/** Of the text that has every batch before it. `step`: the undo step that it belongs to. */
export interface Batch {
  readonly edits: Edits;
  readonly step: number;
}
/** `save`: the revision that the user saw, or that what they did before it came to. */
export type Act =
  | { readonly does: "undo" | "redo" | "keep" }
  | { readonly does: "reload"; readonly losing?: Count }
  | { readonly does: "save"; readonly rev: Count; readonly replacing?: OnDisk };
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
  return { ...it, list: all.length ? [...before, { edits: all, step: last?.step ?? step }] : before, text: after(it.text, edits) };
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
export const wasNotTaken = (it: Layers): Layers => ({ ...it, isSent: false, list: tidy(it.list, false) });
/** Without the batches of which nothing is left. The one that was sent still has an answer to come. */
const tidy = (list: readonly Thing[], isSent: boolean): readonly Thing[] => list.filter((it, n) => !isBatch(it) || it.edits.length > 0 || (isSent && n === 0));

/** Moves every batch over what was done to the text that they are of. `isMineFirst`: at one place, what was typed here. */
function over(it: Layers, theirs: Edits, isMineFirst: boolean): { list: readonly Thing[]; theirs: Edits } {
  const list = it.list.map((thing) => {
    if (!isBatch(thing)) return thing;
    const edits = transform(thing.edits, theirs, isMineFirst);
    theirs = transform(theirs, thing.edits, !isMineFirst);
    return { ...thing, edits };
  });
  return { list: tidy(list, it.isSent), theirs };
}
/** The next batch of the core's text is somebody else's, or an undo of our own. `mine`: this client. */
export function hears(it: Layers, edits: Edits, by: Serial, mine: Serial): Changed {
  const { list, theirs } = over(it, edits, isFirst(mine, by));
  return { layers: { ...it, rev: it.rev + 1, core: after(it.core, edits), list, text: after(it.text, theirs) }, theirs };
}

/** The core's text came whole. By then it has to be known what became of the batch that was sent. `null`: nobody can tell where
 *  what was typed belongs in that text. */
export function anew(it: Layers, core: string, rev: Count): Changed | null {
  if (it.isSent) throw new Error("nobody knows whether that text has the batch that was sent");
  const edits = between(it.core, core, unsent(it));
  if (!edits) return null;
  const { list, theirs } = over(it, edits, true);
  return { layers: { ...it, rev, core, list, text: after(it.text, theirs) }, theirs };
}
/** What was typed in another copy of the same file, as edits of what the user sees in this one. `null`: nobody can tell. */
export function takesOver(it: Layers, old: Layers): Edits | null {
  const mine = unsent(old), edits = old.isSent ? null : between(old.core, it.core, mine);
  return edits && transform(transform(mine, edits, true), unsent(it), false);
}
/** What made `to` of `from`. `null`: that isn't known well enough for `mine`, which is of `from` and belongs in both. Either it was
 *  typed where so much differs that nobody looked closer, or there are two ways to tell the difference (one more of the same
 *  lines: which of them is the new one?), and what was typed would stand in another place by each. */
function between(from: string, to: string, mine: Edits): Edits | null {
  const one = changes(from, to, false);
  if (!mine.length) return one.edits;
  const other = changes(from, to, true), touches = (edits: Edits) => edits.some((edit) => mine.some((it) => it.at <= edit.at + edit.delete && edit.at <= it.at + it.delete));
  if (touches(one.coarse) || touches(other.coarse)) return null;
  const [a, b] = [one, other].map(({ edits }) => transform(mine, edits, true)), gone = (edits: Edits) => edits.flatMap((it) => (it.delete ? [`${it.at}-${it.delete}`] : [])).join();
  return gone(a) === gone(b) && after(to, a) === after(to, b) ? one.edits : null;
}

/** For the tests: what must be true of them, whatever happened. */
export function check({ core, list, isSent, text }: Layers): void {
  if (list.filter(isBatch).reduce((text, { edits }) => after(text, edits), core) !== text) throw new Error("what the user sees isn't the core's text with every batch");
  if (isSent && !isBatch(list[0])) throw new Error("something was sent that isn't a batch");
  if (tidy(list, isSent).length < list.length) throw new Error("an empty batch waits to be sent");
}
