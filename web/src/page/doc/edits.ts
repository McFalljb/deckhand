// What a batch of edits is, and what becomes of it beside another one. `docs/edit.rs` in the core crate has the same rule,
// and tests/edits.cases.json is made by that one and played here. Nothing in here knows a document.
//
// Every batch is of one text: its places are of that text, in order, and no two edits overlap.

import type { Serial } from "../../net/protocol.ts";
import { compareSerials } from "../../net/replica.ts";

/** From `at` on `delete` units go, and `insert` comes there. */
export interface Edit {
  readonly at: number;
  readonly delete: number;
  readonly insert: string;
}
export type Edits = readonly Edit[];

export function after(text: string, edits: Edits): string {
  let out = "", at = 0;
  for (const edit of edits) {
    out += text.slice(at, edit.at) + edit.insert;
    at = edit.at + edit.delete;
  }
  return out + text.slice(at);
}

/** Whether what `a` puts in at one place comes before what `b` does. If both are one client's, `b` is in the core's text already,
 *  and comes first. */
export const isFirst = (a: Serial, b: Serial): boolean => compareSerials(a, b) < 0;

/**
 * `ours` for the text that has `theirs` already. Both are of the same text. What either deletes is gone, and what either
 * inserts stays: a deletion goes around it. Where both insert at one place, ours comes first if `oursFirst`.
 *
 * Whoever does `theirs` and then this has the same text as whoever does it the other way round, with the other order.
 */
export function transform(ours: Edits, theirs: Edits, oursFirst: boolean): Edit[] {
  const out: Edit[] = [];
  // which of theirs are wholly before our edit, and how much further that puts a place
  let next = 0, by = 0;
  for (const our of ours) {
    for (; next < theirs.length && isBefore(theirs[next], our.at); next++) by += grows(theirs[next]);
    if (our.insert) out.push({ at: by + insertAt(our.at, theirs, next, oursFirst), delete: 0, insert: our.insert });
    deleteAround(our, theirs, next, by, out, out.length - (our.insert ? 1 : 0));
  }
  return out;
}
export const grows = (edit: Edit): number => edit.insert.length - edit.delete;
const isBefore = ({ at, delete: gone }: Edit, place: number): boolean => at + gone < place || (gone > 0 && at + gone === place);
function insertAt(our: number, theirs: Edits, next: number, oursFirst: boolean): number {
  let at = our;
  for (let n = next; n < theirs.length; n++) {
    const their = theirs[n];
    // (if what it stood in is gone, theirs is in that place)
    if (their.at < our) at = their.at + their.insert.length;
    else if (their.at === our && !oursFirst) at += their.insert.length;
    if (their.at + their.delete > our || their.at > our) break;
  }
  return at;
}
/** What we delete, but for what they deleted, on both sides of each text of theirs. */
function deleteAround(our: Edit, theirs: Edits, next: number, by: number, out: Edit[], ofThis: number): void {
  const end = our.at + our.delete;
  let at = our.at;
  const go = (to: number) => {
    if (at >= to) return;
    const last = out.length > ofThis ? out[out.length - 1] : undefined;
    if (last && last.at + last.delete === at + by) out[out.length - 1] = { ...last, delete: last.delete + to - at };
    else out.push({ at: at + by, delete: to - at, insert: "" });
  };
  for (let n = next; n < theirs.length && theirs[n].at < end; n++) {
    const their = theirs[n];
    go(their.at);
    at = Math.max(at, their.at + their.delete);
    by += grows(their);
  }
  go(end);
}

/** Two batches as one. `then` is of the text that has `first`. */
export const composed = (first: Edits, then: Edits): Edits => then.reduceRight(withOne, first);
function withOne(edits: Edits, one: Edit): Edits {
  const out: Edit[] = [], end = one.at + one.delete;
  let by = 0, next = 0;
  for (; next < edits.length && edits[next].at + by + edits[next].insert.length < one.at; next++) {
    out.push(edits[next]);
    by += grows(edits[next]);
  }
  // Those that it touches become one with it.
  let at = one.at - by, to = end - by, head = "", tail = "";
  for (; next < edits.length && edits[next].at + by <= end; next++) {
    const it = edits[next], begins = it.at + by, ends = begins + it.insert.length;
    if (begins < one.at) [at, head] = [it.at, it.insert.slice(0, one.at - begins)];
    if (ends > end) tail = it.insert.slice(end - begins);
    by += grows(it);
    to = Math.max(ends, end) - by;
  }
  const whole = { at, delete: to - at, insert: head + one.insert + tail };
  if (whole.delete || whole.insert) out.push(whole);
  for (; next < edits.length; next++) out.push(edits[next]);
  return out;
}

/** Where a place is once these edits are done. What is put in right there comes behind it, or before it if `isAfter`. If what it
 *  stood in is gone, it is before what took its place, or behind it. */
export function moved(place: number, edits: Edits, isAfter: boolean): number {
  let by = 0;
  for (const { at, delete: gone, insert } of edits) {
    if (at > place || (at === place && !isAfter)) break;
    if (at + gone > place) return at + by + (isAfter ? insert.length : 0);
    by += insert.length - gone;
  }
  return place + by;
}
