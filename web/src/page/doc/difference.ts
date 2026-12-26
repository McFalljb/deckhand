// What makes one text of another: for a text that came whole, for what a text field has now, and for comparing by lines.

import type { Edit } from "./edits.ts";
import { isBorder, Lines, sameText, shown } from "./text.ts";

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

/** The edits that make `to` of `from`, as few letters as can be. So a caret or a colour in what stayed keeps its place. (Of `aa` and
 *  `aaa` nobody can tell which `a` is the new one. So nothing that somebody typed is placed by this.) */
export function difference(from: string, to: string): Edit[] {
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

/** So many lines are told at most. (Of a long run that is the same, only its ends.) */
export const TOLD_MAX = 4000;
const SAME_MAX = 200;
/** The lines that make `b` of `a`: the first `TOLD_MAX`. If they differ too much: all of `a` out, and all of `b` in. `isCut`: there are
 *  more. */
export function lineDifference(a: string, b: string): { lines: DiffLine[]; isCut: boolean } {
  const x = new Lines(a), y = new Lines(b), lines: DiffLine[] = [];
  const same = (i: number, j: number) => sameText(a, x.from(i), x.to(i), b, y.from(j), y.to(j)), ends = sameEnds(x.count, y.count, same);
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
  for (const part of search(ends, LINES_MAX, same) ?? [ends]) {
    both(part.at);
    while (i < part.to && hasRoom()) lines.push({ op: "-", text: x.line(i), a: ++i, b: 0 });
    while (j < part.toB && hasRoom()) lines.push({ op: "+", text: y.line(j), a: 0, b: ++j });
  }
  both(x.count);
  return { lines, isCut: i < x.count || j < y.count };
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
  const a = new Lines(shown(from.slice(at, end))), b = new Lines(shown(to.slice(atB, toB)));
  // (with its end, which can be another one)
  const same = (i: number, j: number) => sameText(from, at + a.from(i), at + a.from(i + 1), to, atB + b.from(j), atB + b.from(j + 1));
  const parts = search({ at: 0, to: a.count, atB: 0, toB: b.count }, LINES_MAX, same);
  if (!parts) return [{ at, to: end, atB, toB }];
  return parts.map((part) => ({ at: at + a.from(part.at), to: at + a.from(part.to), atB: atB + b.from(part.atB), toB: atB + b.from(part.toB) }));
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
