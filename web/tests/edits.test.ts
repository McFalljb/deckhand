// A batch of edits in the page (src/page/doc/edits.ts, text.ts, difference.ts) is what the core makes of one: its own cases
// are played here (crates/deckhand-core/src/docs/edit_cases.rs makes them, and holds the file to its rule). The rest are laws
// for any text at all, with letters of one to four bytes, accents and both line ends.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import fc from "fast-check";
import type { DocChange, LineEnd, Serial } from "../src/net/protocol.ts";
import { difference, lineDifference, TOLD_MAX, typedIn } from "../src/page/doc/difference.ts";
import { after, composed, isFirst, moved, transform, type Edit } from "../src/page/doc/edits.ts";
import { anew, fresh, types } from "../src/page/doc/layers.ts";
import { seeded } from "./seeds.ts";
import { bytesIn, CRLF, given, heard, isBorder, shown, taken, told, typed } from "../src/page/doc/text.ts";

const UNITS = ["a", "b", " ", "\n", "\r\n", "\r", "é", "€", "𝄞", "👩", "\u0301", "\u200d", "🐍"];
const text = fc.array(fc.constantFrom(...UNITS), { maxLength: 12 }).map((units) => taken(units.join("")));
/** Where an edit may begin and end: at no place inside a surrogate pair. */
const places = (of: string) => Array.from({ length: of.length + 1 }, (_, at) => at).filter((at) => !(at > 0 && at < of.length && /^[\ud800-\udbff]$/.test(of[at - 1])));
const batch = (of: string) =>
  fc.array(fc.tuple(fc.nat(), fc.nat(), text), { maxLength: 4 }).map((parts) => {
    const at = places(of), edits: Edit[] = [];
    let from = 0;
    for (const [skip, take, insert] of parts) {
      const a = Math.min(from + (skip % 4), at.length - 1), b = Math.min(a + (take % 4), at.length - 1);
      if (a < b || insert) edits.push({ at: at[a], delete: at[b] - at[a], insert });
      from = b;
    }
    return edits;
  });
const withBatch = text.chain((of) => fc.record({ of: fc.constant(of), a: batch(of), b: batch(of) }));
const holds = <T>(what: fc.Arbitrary<T>, law: (it: T) => void) => seeded(3000).forEach((how) => fc.assert(fc.property(what, law), how));
/** In order, without overlaps, and at no place inside a letter. */
function isBatch(edits: readonly Edit[], of: string): void {
  let from = 0;
  for (const edit of edits) {
    assert.ok(edit.at >= from && edit.at + edit.delete <= of.length, `${JSON.stringify(edits)} isn't a batch of ${JSON.stringify(of)}`);
    from = edit.at + edit.delete;
    assert.ok(places(of).includes(edit.at) && places(of).includes(from), `${JSON.stringify(edits)} cuts a letter of ${JSON.stringify(of)}`);
  }
}

test("a batch moved over another one is what the core makes of it, in every case that the core wrote down", () => {
  type Side = { changes: DocChange[]; serial: Serial };
  const cases: { text: string; a: Side; b: Side; end: string }[] = JSON.parse(readFileSync(join(import.meta.dirname, "edits.cases.json"), "utf8"));
  const seen = { oneClient: 0, bothWays: 0 };
  for (const { text, a, b, end } of cases) {
    const of = taken(text), ours = heard(a.changes, of)!, theirs = heard(b.changes, of)!;
    assert.deepEqual([told(ours, of), told(theirs, of)], [a.changes, b.changes], "the places are the core's");
    // (with one serial `a` is in the core's text already)
    const aFirst = !isFirst(b.serial, a.serial);
    assert.equal(given(after(after(of, ours), transform(theirs, ours, !aFirst))), end);
    assert.equal(given(after(after(of, theirs), transform(ours, theirs, aFirst))), end);
    if (a.serial === b.serial) seen.oneClient++;
    else assert.notEqual(isFirst(a.serial, b.serial), isFirst(b.serial, a.serial)), seen.bothWays++;
  }
  assert.ok(cases.length >= 700 && seen.oneClient > 50 && seen.bothWays > 50, JSON.stringify([cases.length, seen]));
});

test("whoever does two batches comes to one text, whichever they do first", () => {
  holds(fc.tuple(withBatch, fc.boolean()), ([{ of, a, b }, aFirst]) => {
    const [overA, overB] = [transform(b, a, !aFirst), transform(a, b, aFirst)];
    isBatch(overA, after(of, a));
    isBatch(overB, after(of, b));
    assert.equal(after(after(of, a), overA), after(after(of, b), overB));
  });
});

test("two batches one after the other are one batch", () => {
  holds(withBatch.chain(({ of, a }) => fc.record({ of: fc.constant(of), a: fc.constant(a), then: batch(after(of, a)) })), ({ of, a, then }) => {
    const both = composed(a, then);
    isBatch(both, of);
    assert.equal(after(of, both), after(after(of, a), then));
  });
});

test("the core's places and texts come back as they were, and one that can't be is refused", () => {
  holds(withBatch, ({ of, a }) => {
    assert.equal(taken(given(of)), of);
    assert.equal(bytesIn(of), Buffer.byteLength(given(of)));
    const changes = told(a, of), bytes = Buffer.from(given(of));
    assert.deepEqual(heard(changes, of), a);
    let out = "", at = 0;
    for (const change of changes) [out, at] = [out + bytes.subarray(at, change.at).toString() + change.insert, change.at + change.delete];
    assert.equal(out + bytes.subarray(at).toString(), given(after(of, a)), "what the core comes to");
  });
  // inside a letter, either end; inside a line end; after the text
  for (const [at, gone] of [[1, 0], [0, 1], [3, 0], [5, 0]]) assert.equal(heard([{ at, delete: gone, insert: "x" }], taken("é\r\n")), null, `${at}`);
  assert.equal(heard([{ at: 2, delete: 0, insert: "a" }, { at: 0, delete: 0, insert: "b" }], "abc"), null, "out of order");
});

test("a text field shows one letter for each line end, and what is typed gets those of the file", () => {
  assert.equal(shown(taken("a\r\nb\rc\nd🐍")), "a\nb\nc\nd🐍");
  const puts = (insert: string, end: LineEnd) => typed({ at: 0, delete: 0, insert }, "x", end).insert;
  assert.equal(given(puts("a\nb\r\nc\r", "crlf")), "a\r\nb\r\nc\r\n");
  assert.equal(puts("a\nb\r\nc\r", "lf"), "a\nb\nc\n");
  assert.equal(puts("🐍\ud83d", "lf"), "🐍\ufffd", "half a letter is none");
  // (the end of 🐍 is the unit that stands for a line end)
  assert.ok("🐍".endsWith(CRLF));
  assert.equal(given(`🐍${CRLF}`), "🐍\r\n");
});

test("a \\r that stands alone never takes a line end that is typed, or comes, right behind it into itself", () => {
  holds(fc.tuple(withBatch, fc.constantFrom("lf" as const, "crlf" as const)), ([{ of, a }, end]) => {
    if (a.length !== 1) return;
    const [raw] = a, edit = typed({ ...raw, insert: shown(raw.insert) }, of, end), to = after(of, [edit]);
    assert.equal(shown(to), after(shown(of), [{ ...raw, insert: shown(raw.insert) }]), "what the user sees is what they did");
    if (taken(of) === of) assert.equal(taken(to), to, "and all of it is still there when the text comes back");
  });
  assert.deepEqual(typed({ at: 2, delete: 0, insert: "\n" }, "a\rb", "lf"), { at: 1, delete: 1, insert: "\n\n" });
  assert.deepEqual(typed({ at: 2, delete: 0, insert: "\n" }, "\r\r", "lf"), { at: 0, delete: 2, insert: "\n\n\n" });
  assert.deepEqual(typed({ at: 2, delete: 1, insert: "" }, "a\rb\n", "lf"), { at: 1, delete: 2, insert: "\n" });
});

test("a place stays beside the letters that it stood beside", () => {
  holds(withBatch, ({ of, a }) => {
    const to = after(of, a);
    let before = [0, 0];
    for (const at of places(of)) {
      const now = [moved(at, a, false), moved(at, a, true)];
      assert.ok(now[0] <= now[1] && now[0] >= before[0] && now[1] >= before[1] && now[1] <= to.length, "places keep their order");
      before = now;
      const touched = a.some((edit) => edit.at <= at && at <= edit.at + edit.delete);
      if (touched) continue;
      assert.equal(now[0], now[1]);
      assert.deepEqual([to[now[0] - 1], to[now[0]]], [of[at - 1], of[at]]);
    }
  });
});

test("the difference of two texts makes one of the other, and no letter that stayed is in it", () => {
  holds(fc.tuple(text, text), ([a, b]) => {
    const edits = difference(a, b);
    isBatch(edits, a);
    assert.equal(after(a, edits), b);
    for (const { at, delete: gone } of edits) assert.ok(isBorder(a, at) && isBorder(a, at + gone), "whole letters, with their accents");
  });
  // the words between what others changed aren't touched, in a text of any size
  const line = (n: number) => `line ${n}: ${"x".repeat(40)}\n`;
  const long = Array.from({ length: 5000 }, (_, n) => line(n));
  const other = long.map((it, n) => (n % 100 === 0 ? it.replace("line", "LINE") : it));
  const edits = difference(long.join(""), other.join(""));
  assert.equal(after(long.join(""), edits), other.join(""));
  assert.ok(edits.every((edit) => edit.insert.length <= 4), "only the words");
  // one that differs in everything is still one
  const [from, to] = [Array.from({ length: 6000 }, (_, n) => `a${n}\n`).join(""), Array.from({ length: 6000 }, (_, n) => `b${n * 7}\n`).join("")];
  assert.equal(after(from, difference(from, to)), to);
});

test("over a text that comes whole, what was typed is where the changes themselves would have put it, or nobody can tell", () => {
  const joined = (of: readonly string[], maxLength: number) => fc.array(fc.constantFrom(...of), { maxLength }).map((it) => it.join(""));
  const some = (of: string, put: fc.Arbitrary<string>, maxLength: number) =>
    fc.array(fc.tuple(fc.nat(of.length), fc.nat(3), put), { minLength: 1, maxLength }).map((all) => {
      const edits: Edit[] = [];
      for (const [at, gone, insert] of all.sort(([a], [b]) => a - b)) if (at > (edits.at(-1)?.at ?? -2) + (edits.at(-1)?.delete ?? 0) && (gone || insert)) edits.push({ at, delete: Math.min(gone, of.length - at), insert });
      return edits;
    });
  // the lines that an edit touches: of a place between two, both
  const begin = (of: string, at: number) => (at > 1 ? of.lastIndexOf("\n", at - 2) + 1 : 0), end = (of: string, at: number) => (of.indexOf("\n", at) + 1 || of.length + 1) - 1;
  const play = (texts: fc.Arbitrary<string>, put: fc.Arbitrary<string>, isEachPlaced: boolean) => {
    const seen = { placed: 0, asked: 0, again: 0, alone: 0 };
    for (const how of seeded(5000)) fc.assert(
      fc.property(texts.chain((of) => fc.tuple(fc.constant(of), some(of, put, 3), some(of, joined(["M"], 2), 2))), ([of, theirs, typed]) => {
        // (each letter another one, and none that others have)
        let n = 0;
        const mine = typed.map((it) => ({ ...it, insert: it.insert.replace(/M/g, () => "KLMN"[n++]) }));
        const next = after(of, theirs), is = anew(types(fresh(of, 1), mine, 1), next, 2)?.layers.text, says = JSON.stringify([of, theirs, mine, is]);
        const isAlone = (from: number, to: number) => theirs.every((it) => it.at + it.delete < from || it.at > to);
        const areLinesAlone = mine.every((it) => isAlone(begin(of, it.at), end(of, it.at + it.delete)));
        seen.alone += Number(areLinesAlone);
        seen[is === undefined ? "asked" : "placed"]++;
        if (is === undefined) return assert.ok(!isEachPlaced || !areLinesAlone, says);
        assert.equal(is.replace(/[^K-N]/g, ""), mine.map((it) => it.insert).join(""), `all that was typed, in its order: ${says}`);
        if (is === after(next, transform(mine, theirs, true))) return;
        // Others changed something right beside it, or on both sides, and the same stands there again. The text doesn't say so. If they
        // left its lines alone, it stands between the same ones as before.
        const isOnOneSide = mine.every((it) => {
          const from = it.delete && it.at ? of.lastIndexOf("\n", it.at - 1) + 1 : begin(of, it.at), to = of.indexOf("\n", it.at + Math.max(it.delete - 1, 0)) + 1 || Infinity;
          return theirs.every(({ at, delete: gone }) => at + gone <= from && at + gone < it.at) || theirs.every(({ at }) => at >= to && at > it.at + it.delete);
        });
        assert.ok(!isOnOneSide, `the lines on its other side say where it is: ${says}`);
        const mines = after(of, mine), areBeside = (at: number, to: number) => is.includes(mines.slice(begin(mines, begin(mines, at)), end(mines, Math.min(end(mines, to) + 1, mines.length))));
        let by = 0;
        for (const it of areLinesAlone ? mine : []) assert.ok(areBeside(it.at + by, it.at + (by += it.insert.length - it.delete) + it.delete), `it stands between other lines: ${says}`);
        seen.again++;
      }),
      { ...how, examples: isEachPlaced ? [] : [[["a\nb\n\nb\n\na\na\n", [{ at: 8, delete: 1, insert: "" }, { at: 12, delete: 0, insert: "a\n" }], [{ at: 11, delete: 0, insert: "M" }]]]] },
    );
    return seen;
  };
  const letters = play(joined(["a", "a", "b", "\n"], 9), joined(["a", "b", "\n", "X"], 3), false), lines = play(joined(["a\n", "b\n", "\n"], 7), joined(["a\n", "b\n", "\n", "X\n"], 2), false);
  const differ = play(fc.shuffledSubarray(["ab\n", "cd\n", "ef\n", "gh\n", "ij\n", "kl\n", "mn\n"], { minLength: 5 }).map((it) => it.join("")), joined(["a", "c", "\n", "X"], 3), true);
  const says = JSON.stringify({ letters, lines, differ });
  assert.ok(letters.placed > 300 && lines.placed > 500 && differ.placed > 1500, says);
  assert.ok(differ.alone > 1500 && differ.again < differ.placed / 100 && [letters, lines].every((it) => it.again < it.placed / 5), says);
  // in another line it doesn't matter that a line is there twice, or that a line is another one
  const far = (from: string, to: string) => anew(types(fresh(from, 1), [{ at: 1, delete: 1, insert: "M" }], 1), to, 2)?.layers.text;
  assert.equal(far("abc\n\n\n", "abc\n\n\n\n"), "aMc\n\n\n\n");
  assert.equal(far(`abc\n${"x".repeat(5000)}`, `abc\n${"y".repeat(5000)}`), `aMc\n${"y".repeat(5000)}`);
  assert.equal(far("x".repeat(5000), "y".repeat(5000)), undefined);
  // and a text that has nothing says nothing of where it was
  const inNone = (to: string) => anew(types(fresh("", 1), [{ at: 0, delete: 0, insert: "M" }], 1), to, 2)?.layers.text;
  assert.deepEqual([inNone(""), inNone("a\n")], ["M", undefined]);
});

test("what was typed in a field is one edit, right where the caret is", () => {
  const at = (from: string, to: string, caret: number) => typedIn(from, to, caret);
  assert.deepEqual(at("aaaa", "aaaaa", 2), { at: 1, delete: 0, insert: "a" });
  assert.deepEqual(at("aaaa", "aaaaa", 5), { at: 4, delete: 0, insert: "a" });
  assert.deepEqual(at("aaaa", "aaa", 1), { at: 1, delete: 1, insert: "" });
  assert.deepEqual(at("say 👩 now", "say 🧔 now", 6), { at: 4, delete: 2, insert: "🧔" }, "both halves of a letter");
  assert.equal(at("same", "same", 2), null);
  holds(withBatch.filter(({ a }) => a.length === 1), ({ of, a: [edit] }) => {
    const to = after(of, [edit]), is = typedIn(of, to, edit.at + edit.insert.length);
    assert.equal(after(of, is ? [is] : []), to);
  });
});

test("lines are compared, also of texts that have nothing in common", () => {
  const says = (a: string, b: string) => lineDifference(a, b).lines.map((line) => `${line.op}${line.text} ${line.a} ${line.b}`);
  assert.deepEqual(says("one\ntwo\nthree", "one\n2\nthree\nfour"), [" one 1 1", "-two 2 0", "+2 0 2", " three 3 3", "+four 0 4"]);
  assert.deepEqual(says("same", "same"), [" same 1 1"]);
  const lines = (of: string, n: number) => Array.from({ length: n }, (_, i) => `${of}${i}`).join("\n");
  holds(fc.tuple(fc.array(fc.constantFrom("a", "b", "c"), { maxLength: 9 }), fc.array(fc.constantFrom("a", "b", "c"), { maxLength: 9 })), ([a, b]) => {
    const { lines: out, isCut } = lineDifference(a.join("\n"), b.join("\n"));
    assert.equal(isCut, false);
    assert.deepEqual(out.filter((line) => line.op !== "+").map((line) => line.text), a.length ? a : [""]);
    assert.deepEqual(out.filter((line) => line.op !== "-").map((line) => line.text), b.length ? b : [""]);
  });
  // only so many of them, and of a long run that is the same only its ends
  const most = lineDifference(lines("a", 4000), lines("b", 4000));
  assert.deepEqual([most.lines.length, most.isCut, new Set(most.lines.map((line) => line.op)).size], [TOLD_MAX, true, 1]);
  const all = lines("a", 3_000), { lines: some, isCut } = lineDifference(`x\n${all}\ny`, `z\n${all}\ny`);
  assert.deepEqual([some.length, isCut], [203, false]);
  assert.deepEqual(some.slice(101, 104).map((line) => [line.text, line.a, line.b]), [["a99", 101, 101], ["… 2801 more lines that are the same …", 0, 0], ["a2901", 2903, 2903]]);
});

test("BOM, lone CR, LF-CR, a final CR and the snake survive the wire round trip", () => {
  for (const original of [
    "\ufeffa\r\nb\n\rc\r",
    "\r",
    "\n\r",
    "\r\r\n",
    "🐍\r\n🐍\r",
    "e\u0301\r\n\ufeff",
  ]) {
    const text = taken(original);
    assert.equal(given(text), original);
    assert.equal(bytesIn(text), Buffer.byteLength(original));
    assert.equal(shown(text), original.replace(/\r\n?/g, "\n"));
    const edit = { at: text.length, delete: 0, insert: "!" };
    const wire = told([edit], text);
    assert.equal(wire[0].at, Buffer.byteLength(original));
    assert.deepEqual(heard(wire, text), [edit]);
  }
});

test("of equal lines, or of the same few again, nobody can tell which are the new ones", () => {
  for (const [of, line, to] of [["baac", 1, "baaac"], ["pabac", 1, "pababac"], ["cabap", 3, "cababap"]] as const) {
    const [from, next] = [of, to].map((it) => [...it].map((letter) => `${letter}\n`).join(""));
    assert.equal(anew(types(fresh(from, 1), [{ at: 2 * line + 1, delete: 0, insert: "!" }], 1), next, 2), null, `${of} ${to}`);
  }
});

test("others moved one of two blocks over the other: what was typed in both isn't put into one of them, or beside them", () => {
  const mine = [{ at: 1, delete: 0, insert: "K" }, { at: 5, delete: 0, insert: "L" }];
  assert.equal(anew(types(fresh("a\nb\nc\nd\n", 1), mine, 1), "c\nd\na\nb\n", 2), null);
});

test("two identical readings of a difference do not prove where a surviving letter was", () => {
  for (const unit of ["a", "a\n"]) {
    const of = unit.repeat(3), width = unit.length;
    const theirs = [
      { at: 0, delete: width, insert: "" },
      { at: 2 * width, delete: 0, insert: unit === "a" ? "X" : "X\n" },
    ];
    const next = after(of, theirs);
    for (const mine of [
      { at: width, delete: width, insert: "" },
      { at: width, delete: 0, insert: "!" },
    ]) {
      const changed = anew(types(fresh(of, 1), [mine], 1), next, 2);
      const expected = after(next, transform([mine], theirs, true));
      assert.ok(changed === null || changed.layers.text === expected,
        JSON.stringify({ of, next, mine, expected, got: changed?.layers.text }));
    }
  }
});
