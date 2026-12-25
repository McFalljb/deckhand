// What makes one text of another: for a text that came whole, for what a text field has now, and for comparing by lines.

import type { Edit } from "./edits.ts";
import { isBorder } from "./text.ts";

/** `a` and `b`: which line of either it is, from 1 on. 0: it isn't in that one. */
export interface DiffLine {
  op: " " | "-" | "+";
  text: string;
  a: number;
  b: number;
}

/** Of `a` from `at` to `to` becomes what `b` has from `atB` to `toB`. All between two of them is the same. */
interface Part {
  at: number;
  to: number;
  atB: number;
  toB: number;
}
/** So many letters or lines may differ. The search takes as much memory as the square of it. */
const LETTERS_MAX = 1000;
const LINES_MAX = 2000;
/** Letters, in each place where lines differ. */
const IN_LINES_MAX = 200;

/** The edits that make `to` of `from`, as few letters as can be. So a caret or an edit in what stayed keeps its place. Only of
 *  texts that differ a lot it knows no more than which lines did, or that all between their same ends did. */
export function difference(from: string, to: string): Edit[] {
  if (from === to) return [];
  const same = (a: number, b: number) => from.charCodeAt(a) === to.charCodeAt(b), ends = sameEnds(from.length, to.length, same);
  const parts = search(ends, LETTERS_MAX, same) ?? byLines(from, to, ends).flatMap((part) => search(part, IN_LINES_MAX, same) ?? [part]);
  return whole(parts, from, to).map(({ at, to: end, atB, toB }) => ({ at, delete: end - at, insert: to.slice(atB, toB) }));
}

/** What was typed in a text field that had `from`, as one edit. `caret`: where it stands now. What comes after it stood there
 *  before, so of several same letters it is the one that was typed. */
export function typedIn(from: string, to: string, caret: number): Edit | null {
  if (from === to) return null;
  const most = Math.min(from.length, to.length);
  let behind = 0, before = 0;
  const isSame = (n: number) => from.charCodeAt(from.length - 1 - n) === to.charCodeAt(to.length - 1 - n);
  while (behind < Math.min(most, to.length - caret) && isSame(behind)) behind++;
  while (before < most - behind && from.charCodeAt(before) === to.charCodeAt(before)) before++;
  while (behind < most - before && isSame(behind)) behind++;
  const [part] = whole([{ at: before, to: from.length - behind, atB: before, toB: to.length - behind }], from, to);
  return { at: part.at, delete: part.to - part.at, insert: to.slice(part.atB, part.toB) };
}

/** The lines that make `b` of `a`. If they differ too much: all of `a` out, and all of `b` in. */
export function lineDifference(a: string, b: string): DiffLine[] {
  const x = a.split("\n"), y = b.split("\n"), out: DiffLine[] = [];
  const same = (i: number, j: number) => x[i] === y[j], ends = sameEnds(x.length, y.length, same);
  let i = 0, j = 0;
  const both = (to: number) => {
    while (i < to) out.push({ op: " ", text: x[i], a: ++i, b: ++j });
  };
  for (const part of search(ends, LINES_MAX, same) ?? [ends]) {
    both(part.at);
    while (i < part.to) out.push({ op: "-", text: x[i], a: ++i, b: 0 });
    while (j < part.toB) out.push({ op: "+", text: y[j], a: 0, b: ++j });
  }
  both(x.length);
  return out;
}

type Same = (a: number, b: number) => boolean;
function sameEnds(a: number, b: number, same: Same): Part {
  const most = Math.min(a, b);
  let at = 0, behind = 0;
  while (at < most && same(at, at)) at++;
  while (behind < most - at && same(a - 1 - behind, b - 1 - behind)) behind++;
  return { at, to: a - behind, atB: at, toB: b - behind };
}

/** The parts of this one that differ, with as few steps as can be (Myers' O(ND) search). `null`: with more than `most`. */
function search({ at, to, atB, toB }: Part, most: number, same: Same): Part[] | null {
  const n = to - at, m = toB - atB, limit = Math.min(n + m, most);
  if (Math.abs(n - m) > limit) return null;
  // `reach[k]`: how far one gets in `a` with so many steps, if one is `k` further there than in `b`
  const reach = new Int32Array(2 * limit + 3), all: Int32Array[] = [], middle = limit + 1;
  for (let steps = 0; steps <= limit; steps++) {
    all.push(reach.slice(middle - steps - 1, middle + steps + 2));
    for (let k = -steps; k <= steps; k += 2) {
      let x = k === -steps || (k !== steps && reach[middle + k - 1] < reach[middle + k + 1]) ? reach[middle + k + 1] : reach[middle + k - 1] + 1;
      while (x < n && x - k < m && same(at + x, atB + x - k)) x++;
      reach[middle + k] = x;
      if (x >= n && x - k >= m) return back(all, n, m).map((part) => ({ at: at + part.at, to: at + part.to, atB: atB + part.atB, toB: atB + part.toB }));
    }
  }
  return null;
}
/** The way that the search took, from its end. */
function back(all: readonly Int32Array[], n: number, m: number): Part[] {
  const parts: Part[] = [];
  let x = n, y = m;
  for (let steps = all.length - 1; steps > 0; steps--) {
    const reach = (k: number) => all[steps][k + steps + 1], k = x - y;
    const isPut = k === -steps || (k !== steps && reach(k - 1) < reach(k + 1));
    const beforeX = isPut ? reach(k + 1) : reach(k - 1), beforeY = beforeX - (isPut ? k + 1 : k - 1);
    const toX = isPut ? beforeX : beforeX + 1, toY = isPut ? beforeY + 1 : beforeY;
    const last = parts[0];
    if (last && last.at === toX && last.atB === toY) [last.at, last.atB] = [beforeX, beforeY];
    else parts.unshift({ at: beforeX, to: toX, atB: beforeY, toB: toY });
    [x, y] = [beforeX, beforeY];
  }
  return parts;
}

function byLines(from: string, to: string, { at, to: end, atB, toB }: Part): Part[] {
  const [a, b] = [linesOf(from.slice(at, end)), linesOf(to.slice(atB, toB))];
  const parts = search({ at: 0, to: a.length, atB: 0, toB: b.length }, LINES_MAX, (i, j) => a[i] === b[j]);
  if (!parts) return [{ at, to: end, atB, toB }];
  const [placesA, placesB] = [places(a, at), places(b, atB)];
  return parts.map((part) => ({ at: placesA[part.at], to: placesA[part.to], atB: placesB[part.atB], toB: placesB[part.toB] }));
}
/** Each with its end. */
const linesOf = (text: string): string[] => text.match(/[^\n\r\udc0d]*[\n\r\udc0d]|[^\n\r\udc0d]+$/gu) ?? [];
function places(lines: readonly string[], at: number): number[] {
  return [at, ...lines.map((line) => (at += line.length))];
}

/** The same parts, none of which begins or ends inside a letter. One that reaches the next becomes one with it. */
function whole(parts: readonly Part[], from: string, to: string): Part[] {
  const out: Part[] = [];
  const cuts = (a: number, b: number) => !isBorder(from, a) || !isBorder(to, b);
  for (let n = 0; n < parts.length; n++) {
    let part = { ...parts[n] };
    const before = out[out.length - 1];
    while (part.at > (before?.to ?? 0) && cuts(part.at, part.atB)) part.at--, part.atB--;
    if (before && part.at === before.to) part = { ...out.pop()!, to: part.to, toB: part.toB };
    for (;;) {
      const next = parts[n + 1];
      while (part.to < (next?.at ?? from.length) && cuts(part.to, part.toB)) part.to++, part.toB++;
      if (!next || part.to < next.at) break;
      [part.to, part.toB] = [next.to, next.toB];
      n++;
    }
    out.push(part);
  }
  return out;
}
