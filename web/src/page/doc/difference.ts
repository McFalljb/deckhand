// What makes one text of another: for a text that came whole, for what a text field has now, and for comparing by lines.

import type { Edit } from "./edits.ts";
import { isBorder, Lines } from "./text.ts";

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

/** The edits that make `to` of `from`, as few letters as can be. So a caret or an edit in what stayed keeps its place. */
export const difference = (from: string, to: string): Edit[] => changes(from, to, false).edits;
/** The same, and which places differ so much that it only knows that they do (`coarse`). Of `aa` and `aaa` nobody can tell which `a`
 *  is the new one: the last by this, or the first if `isBack`. */
export function changes(from: string, to: string, isBack: boolean): { edits: Edit[]; coarse: Edit[] } {
  if (from === to) return { edits: [], coarse: [] };
  const same = (a: number, b: number) => from.charCodeAt(a) === to.charCodeAt(b), ends = sameEnds(from.length, to.length, same, isBack);
  const coarse: Part[] = [];
  const parts = search(ends, LETTERS_MAX, same, isBack) ?? byLines(from, to, ends, isBack).flatMap((part) => search(part, IN_LINES_MAX, same, isBack) ?? (coarse.push(part), [part]));
  const edit = ({ at, to: end, atB, toB }: Part) => ({ at, delete: end - at, insert: to.slice(atB, toB) });
  return { edits: whole(parts, from, to).map(edit), coarse: coarse.map(edit) };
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

/** So many lines are told at most. (Of a long run that is the same, only its ends.) */
export const TOLD_MAX = 4000;
const SAME_MAX = 200;
/** The lines that make `b` of `a`: the first `TOLD_MAX`. If they differ too much: all of `a` out, and all of `b` in. `isCut`: there are
 *  more. */
export function lineDifference(a: string, b: string): { lines: DiffLine[]; isCut: boolean } {
  const x = new Lines(a), y = new Lines(b), lines: DiffLine[] = [];
  const same = (i: number, j: number) => x.isSame(i, y, j), ends = sameEnds(x.count, y.count, same, false);
  let i = 0, j = 0;
  const hasRoom = () => lines.length < TOLD_MAX;
  const both = (to: number) => {
    const skips = to - i > SAME_MAX ? to - i - SAME_MAX : 0;
    while (i < to && hasRoom()) {
      if (skips && to - i === SAME_MAX / 2 + skips) {
        lines.push({ op: " ", text: `… ${skips} more lines that are the same …`, a: 0, b: 0 });
        [i, j] = [i + skips, j + skips];
      }
      lines.push({ op: " ", text: x.line(i), a: ++i, b: ++j });
    }
  };
  for (const part of search(ends, LINES_MAX, same, false) ?? [ends]) {
    both(part.at);
    while (i < part.to && hasRoom()) lines.push({ op: "-", text: x.line(i), a: ++i, b: 0 });
    while (j < part.toB && hasRoom()) lines.push({ op: "+", text: y.line(j), a: 0, b: ++j });
  }
  both(x.count);
  return { lines, isCut: i < x.count || j < y.count };
}

type Same = (a: number, b: number) => boolean;
function sameEnds(a: number, b: number, same: Same, isBack: boolean): Part {
  const most = Math.min(a, b);
  let at = 0, behind = 0;
  const begins = () => {
    while (at < most - behind && same(at, at)) at++;
  };
  if (!isBack) begins();
  while (behind < most - at && same(a - 1 - behind, b - 1 - behind)) behind++;
  begins();
  return { at, to: a - behind, atB: at, toB: b - behind };
}

/** The parts of this one that differ, with as few steps as can be. `isBack`: looked for from its end. `null`: with more than `most`. */
function search(part: Part, most: number, same: Same, isBack: boolean): Part[] | null {
  if (!isBack) return forward(part, most, same);
  const { to, toB } = part, turned = forward({ at: 0, to: to - part.at, atB: 0, toB: toB - part.atB }, most, (a, b) => same(to - 1 - a, toB - 1 - b));
  return turned && turned.map((it) => ({ at: to - it.to, to: to - it.at, atB: toB - it.toB, toB: toB - it.atB })).reverse();
}
/** Myers' O(ND) search. */
function forward({ at, to, atB, toB }: Part, most: number, same: Same): Part[] | null {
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

function byLines(from: string, to: string, { at, to: end, atB, toB }: Part, isBack: boolean): Part[] {
  const [a, b] = [linesOf(from.slice(at, end)), linesOf(to.slice(atB, toB))];
  const parts = search({ at: 0, to: a.length, atB: 0, toB: b.length }, LINES_MAX, (i, j) => a[i] === b[j], isBack);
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
