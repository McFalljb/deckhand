// The three layers of a document on this page, and nothing else: the core's text at a revision, one batch that was sent and has
// no answer yet, and what was typed since. What the user sees is all three. What comes from others goes into the lowest one,
// and the two above are moved over it by the core's own rule, so that the page comes to the core's text whatever crossed on
// the way.
//
// Each of these gives new layers and changes none. Where the text that the user sees becomes another one by it, and not by
// what they typed, it says as `theirs` what was done to it: carets, colours and what an input method still holds go along.

import type { Count, Serial } from "../../net/protocol.ts";
import { difference } from "./difference.ts";
import { after, composed, isFirst, transform, type Edit, type Edits } from "./edits.ts";
import { bytesIn, fitting, isBorder } from "./text.ts";

export interface Layers {
  readonly rev: Count;
  /** The core's text at `rev`. */
  readonly core: string;
  /** Of `core`. */
  readonly sent: Edits | null;
  /** Of `core` with `sent` in it. */
  readonly typed: Edits;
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

export const fresh = (core: string, rev: Count): Layers => ({ rev, core, sent: null, typed: [], text: core });
export const isPending = ({ sent, typed }: Layers): boolean => sent !== null || typed.length > 0;

/** The user changed what they see. */
export const types = (it: Layers, edits: Edits): Layers => ({ ...it, typed: composed(it.typed, edits), text: after(it.text, edits) });

/** What was typed goes, as much of it as one message takes. Never while another batch is under way. */
export function sends(it: Layers): Layers {
  if (it.sent) throw new Error("two batches of a document are under way");
  const [now, later] = cut(it.typed);
  return { ...it, sent: now, typed: later };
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
  return { ...it, rev, core: after(it.core, it.sent ?? []), sent: null };
}
/** It isn't, and never will be. So it is as if it had just been typed. */
export const wasNotTaken = (it: Layers): Layers => ({ ...it, sent: null, typed: composed(it.sent ?? [], it.typed) });

/** The next batch of the core's text is somebody else's, or an undo of our own. `mine`: this client. */
export function hears(it: Layers, theirs: Edits, by: Serial, mine: Serial): Changed {
  const first = isFirst(mine, by), sent = it.sent && transform(it.sent, theirs, first);
  const overSent = it.sent ? transform(theirs, it.sent, !first) : theirs;
  const overAll = transform(overSent, it.typed, !first);
  const layers = { rev: it.rev + 1, core: after(it.core, theirs), sent, typed: transform(it.typed, overSent, first), text: after(it.text, overAll) };
  return { layers, theirs: overAll };
}

/** The core's text came whole. By then it has to be known what became of the batch that was sent. */
export function anew(it: Layers, core: string, rev: Count): Changed {
  if (it.sent) throw new Error("nobody knows whether that text has the batch that was sent");
  const change = difference(it.core, core), theirs = transform(change, it.typed, false);
  return { layers: { rev, core, sent: null, typed: transform(it.typed, change, true), text: after(it.text, theirs) }, theirs };
}

/** For the tests: what must be true of them, whatever happened. */
export function check(it: Layers): void {
  const text = after(after(it.core, it.sent ?? []), it.typed);
  if (text !== it.text) throw new Error("what the user sees isn't the three layers");
}
