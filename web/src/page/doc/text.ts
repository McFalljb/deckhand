// A document's text as the page has it, and the two other ways to count in it.
//
// The core counts bytes of UTF-8, and its text has the line ends of the file. A text field counts UTF-16, and has `\n` for
// every line end. So that nobody has to count between those two, the page writes `\r\n` as one unit, CRLF. Then every place
// in the page's text is the same place in the field, no edit can come between the two, and the core's colours, which count a
// line end as one, fit too. CRLF is half of a surrogate pair by itself: no text that came as UTF-8 can have one.

import type { DocChange, LineEnd } from "../../net/protocol.ts";
import type { Edit, Edits } from "./edits.ts";

export const CRLF = "\udc0d";
export const lineEnd = (of: LineEnd): string => (of === "crlf" ? CRLF : "\n");

/** The core's text, as the page has it. */
export const taken = (text: string): string => text.replaceAll("\r\n", CRLF);
/** And back. (`u`: the same half inside a pair, as in a snake, is a letter's.) */
export const given = (text: string): string => text.replace(/\udc0d/gu, "\r\n");
/** As a text field shows it. Each place is the same. */
export const shown = (text: string): string => text.replace(/[\r\udc0d]/gu, "\n");
/** Where each line of a shown text begins. A line is cut out of the text only for whoever needs it: a long text has millions. */
export class Lines {
  readonly text: string;
  readonly count: number;
  private readonly starts: Int32Array;
  constructor(text: string) {
    let starts = new Int32Array(1024), count = 1;
    for (let at = text.indexOf("\n"); at >= 0; at = text.indexOf("\n", at + 1)) {
      if (count === starts.length) {
        const more = new Int32Array(2 * count);
        more.set(starts);
        starts = more;
      }
      starts[count++] = at + 1;
    }
    [this.text, this.count, this.starts] = [text, count, starts];
  }
  /** (Of one behind the last: the end of the text.) */
  from(line: number): number {
    return line < this.count ? this.starts[line] : this.text.length;
  }
  /** Its end, before the `\n`. */
  to(line: number): number {
    return this.from(line + 1) - (line + 1 < this.count ? 1 : 0);
  }
  line(line: number): string {
    return this.text.slice(this.from(line), this.to(line));
  }
  /** The line that a place is in. */
  of(at: number): number {
    let from = 0, to = this.count;
    while (from + 1 < to) {
      const half = (from + to) >>> 1;
      if (this.starts[half] <= at) from = half;
      else to = half;
    }
    return from;
  }
  /** Whether a line begins here, and those beside this piece are others than its first and its last. Without the second, a piece that is
   *  there once in both texts could still be another one in a row of equal lines: `b a a` is once in `b a a c` and once in `b a a a c`, and
   *  nobody can tell which `a` is the new one. */
  isByItself(from: number, to: number): boolean {
    const first = this.of(from), isRow = (line: number) => line >= 0 && sameText(this.text, this.from(line), this.to(line), this.text, this.from(line + 1), this.to(line + 1));
    return this.from(first) === from && !isRow(first - 1) && !isRow(this.of(to - 1));
  }
}
/** Whether two texts have the same from here to there. */
export function sameText(one: string, from: number, to: number, two: string, its: number, end: number): boolean {
  if (to - from !== end - its) return false;
  for (let at = from; at < to; at++) if (one.charCodeAt(at) !== two.charCodeAt(at - from + its)) return false;
  return true;
}
/** An edit as a field gives it, for this text of a file with these line ends. (Half a letter can't be sent.) A `\r` that stands
 *  alone in the file would become one line end with a `\n` that comes right behind it, and one of the two would vanish before the
 *  user's eyes. So it becomes a line end of the file. */
export function typed(edit: Edit, text: string, end: LineEnd): Edit {
  const insert = edit.insert.replace(/[\ud800-\udfff]/gu, "\ufffd").replace(/\r\n?|\n/g, lineEnd(end)), behind = edit.at + edit.delete;
  if (text[edit.at - 1] !== "\r" || (insert[0] ?? text[behind]) !== "\n") return { ...edit, insert };
  return { at: edit.at - 1, delete: edit.delete + 1, insert: lineEnd(end) + insert };
}

/** How many bytes of UTF-8 the letter that begins here takes. It has two units if those are four. */
function bytesOf(text: string, at: number): number {
  const unit = text.charCodeAt(at);
  if (unit < 0x80) return 1;
  if (unit < 0x800 || unit === 0xdc0d) return 2;
  return unit >= 0xd800 && unit < 0xdc00 ? 4 : 3;
}
/** Goes through a text once, for places that only go up. */
class Walk {
  at = 0;
  bytes = 0;
  private readonly text: string;
  constructor(text: string) {
    this.text = text;
  }
  toPlace(at: number): number {
    while (this.at < at) this.step();
    return this.bytes;
  }
  /** `null`: it is after the text, or inside a letter or a line end. */
  toByte(byte: number): number | null {
    while (this.bytes < byte && this.at < this.text.length) this.step();
    return this.bytes === byte ? this.at : null;
  }
  /** As far as so many bytes go, and to no place inside a letter. */
  within(bytes: number): number {
    while (this.at < this.text.length && this.bytes + bytesOf(this.text, this.at) <= bytes) this.step();
    return this.at;
  }
  private step(): void {
    const bytes = bytesOf(this.text, this.at);
    this.bytes += bytes;
    this.at += bytes === 4 ? 2 : 1;
  }
}
export const bytesIn = (text: string): number => new Walk(text).toPlace(text.length);
export const fitting = (text: string, bytes: number): number => new Walk(text).within(bytes);

/** A batch of this text, as the core counts. */
export function told(edits: Edits, text: string): DocChange[] {
  const walk = new Walk(text);
  return edits.map((edit) => {
    const at = walk.toPlace(edit.at);
    return { at, delete: walk.toPlace(edit.at + edit.delete) - at, insert: given(edit.insert) };
  });
}
/** A batch of this text from the core. `null`: it can't be one of this text. */
export function heard(changes: readonly DocChange[], text: string): Edit[] | null {
  const walk = new Walk(text), out: Edit[] = [];
  let before = 0;
  for (const change of changes) {
    if (change.at < before) return null;
    before = change.at + change.delete;
    const at = walk.toByte(change.at), end = at === null ? null : walk.toByte(before);
    if (at === null || end === null) return null;
    out.push({ at, delete: end - at, insert: taken(change.insert) });
  }
  return out;
}

/** What makes one letter with what stands before it: an accent, a skin tone, what joins two pictures into one. */
const JOINS = /^[\p{M}\u200d\u{1f3fb}-\u{1f3ff}]/u;
/** Whether an edit of ours may begin or end here, and not inside a letter. */
export function isBorder(text: string, at: number): boolean {
  if (at <= 0 || at >= text.length) return true;
  const letter = text.codePointAt(at)!, before = text.charCodeAt(at - 1);
  if (before >= 0xd800 && before < 0xdc00) return false;
  return before !== 0x200d && (letter < 0x300 || !JOINS.test(String.fromCodePoint(letter)));
}
