// What a page has of a document (src/page/doc/document.ts) and what the core has come to one text, whatever crosses on the
// way or is lost with a link. Nothing that somebody typed is missing then, or there twice. The core is the real one, with its
// real documents: order of edits, undo and all.

import assert from "node:assert/strict";
import { test } from "node:test";
import fc from "fast-check";
import { given } from "../src/page/doc/text.ts";
import { turn } from "./browser.ts";
import { connected, large, LATER, refuse, type StandInCore } from "./core.ts";
import type { DocEdit, DocId, DocOpenReply, DocRow, Views } from "../src/net/protocol.ts";
import { Documents } from "../src/page/doc/documents.ts";
import { DOC, FILE, letter, isLetter, shows, TAB, tab, tabs, textAt, Writer, writers } from "./writers.ts";

const BACK = 20_000; // however long the page waits before it dials again

type Step = { who: number; does: "types" | "erases" | "goes" | "enter" | "waits" | "waitsLong" | "cut" | "cutSilently" | "slow" | "anew" | "undoes" | "redoes"; n: number };
const step = (...does: [number, Step["does"]][]) => fc.record({ who: fc.nat(1), does: fc.oneof(...does.map(([weight, it]) => ({ weight, arbitrary: fc.constant(it) }))), n: fc.nat(30) });
const TYPING: [number, Step["does"]][] = [[8, "types"], [3, "erases"], [4, "goes"], [1, "enter"], [8, "waits"], [1, "waitsLong"]];
const TROUBLE: [number, Step["does"]][] = [[2, "cut"], [1, "cutSilently"], [1, "slow"], [2, "anew"]];

/** Plays it. What each typed and what nobody has erased. */
async function play(steps: readonly Step[], text: string, seen: { [what: string]: number }, undoes = false) {
  const { core, all } = await writers(2, text);
  const typed = new Set<string>(), erased = new Set<string>();
  let next = 0;
  for (const { who, does, n } of steps) {
    const it = all[who], { browser, file } = it, last = it.text.length;
    if (does === "types") {
      const letters = Array.from({ length: 1 + (n % 3) }, () => letter(next++)).join("");
      for (const one of letters) typed.add(one);
      it.types(letters);
    } else if (does === "erases") for (const gone of it.types("", 1 + (n % 2))) erased.add(gone);
    else if (does === "goes") it.goes(Math.min(n, last));
    else if (does === "enter") it.types("\n");
    else if (does === "waits") await core.clock.pass(n % 5);
    else if (does === "waitsLong") await core.clock.pass(1500);
    else if (does === "cut" || does === "cutSilently") browser.wires.at(-1)?.isOpen() && browser.cut({ silently: does === "cutSilently" });
    else if (does === "slow") browser.stall(n % 4);
    else if (does === "anew") core.say({ type: "doc.anew", doc: DOC, rev: 1_000_000 });
    else if (does === "undoes") file.undo();
    else file.redo();
    await turn();
    const { layers } = it.state;
    if (does.startsWith("cut") && layers?.sent) seen.lostWithABatch++;
    if (does === "anew" && layers && layers.typed.length + (layers.sent?.length ?? 0)) seen.anewWhileTyping++;
    for (const { state } of all) if (state.layers?.sent && state.layers.typed.length) seen.typedOnTop++;
    // (an undo brings letters back in another place)
    if (!undoes) for (const one of all) one.check();
  }
  all.forEach((it) => it.browser.stall(0));
  await core.clock.pass(BACK);
  // (a link that was lost without a word is found out only when something is asked of it)
  all.forEach((it) => it.browser.look(true));
  await core.clock.pass(BACK);
  const end = await textAt(core);
  for (const it of all) {
    if (!undoes) assert.equal(it.state.problem, null);
    assert.deepEqual([it.state.isStuck, it.state.mine, it.file.holds], [false, null, false], JSON.stringify(it.state));
    assert.equal(given(it.text), end, "one text for everybody");
    if (!undoes) it.check();
  }
  core.check();
  return { end, typed, erased, all, core };
}
const letters = (text: string) => [...text].filter(isLetter).sort();

test("two pages and the core come to one text through lost links, and no letter is missing or there twice", async () => {
  const seen = { lostWithABatch: 0, anewWhileTyping: 0, typedOnTop: 0 };
  await fc.assert(
    fc.asyncProperty(fc.array(step(...TYPING, ...TROUBLE), { maxLength: 40, size: "max" }), fc.constantFrom("", "ab\ncd\n", "ab\r\n👩\r\n", "a\rb\r\nc\n\r"), async (steps, text) => {
      const { end, typed, erased } = await play(steps, text, seen);
      assert.deepEqual(letters(end), [...typed].filter((it) => !erased.has(it)).sort());
    }),
    { seed: 3, numRuns: 150 },
  );
  assert.ok(seen.lostWithABatch > 20 && seen.anewWhileTyping > 20 && seen.typedOnTop > 100, JSON.stringify(seen));
});

test("the same with undo and redo: one text for everybody, and no letter twice", async () => {
  const seen = { lostWithABatch: 0, anewWhileTyping: 0, typedOnTop: 0 };
  await fc.assert(
    fc.asyncProperty(fc.array(step(...TYPING, ...TROUBLE, [6, "undoes"], [3, "redoes"]), { maxLength: 40, size: "max" }), fc.constantFrom("", "ab\r\n👩\r\n"), async (steps, text) => {
      const { end, typed } = await play(steps, text, seen, true);
      const there = letters(end);
      assert.equal(new Set(there).size, there.length, "no letter twice");
      assert.ok(there.every((it) => typed.has(it)));
    }),
    { seed: 4, numRuns: 100 },
  );
  assert.ok(seen.lostWithABatch > 20 && seen.typedOnTop > 50, JSON.stringify(seen));
});

test("the caret and the selection stay between their letters, whenever the whole text comes again", async () => {
  // Two write at once, each in a line of their own and at times in the other's. The whole text comes after so many steps.
  const history: ((a: Writer, b: Writer) => void)[] = [
    (a) => a.goes(2), (a) => a.types("\u4e00\u4e01"), (_, b) => b.goes(0), (_, b) => b.types("\u4e02\u4e03\n"), (a) => a.types("\u4e04", 1), (_, b) => b.goes(b.text.length),
    (_, b) => b.types("\u4e05"), (a) => a.types("\n\u4e06"), (_, b) => b.goes(1), (_, b) => b.types("\u4e07\u4e08\u4e09"), (a) => a.types("\u4e0a"),
  ];
  const ways = {
    "the core says so": ({ core }: { core: StandInCore }) => core.say({ type: "doc.anew", doc: DOC, rev: 1_000_000 }),
    "its link was lost": ({ all }: { all: Writer[] }) => all[0].browser.cut(),
  };
  for (const [way, comes] of Object.entries(ways)) {
    let whole = 0;
    for (let at = 0; at <= history.length; at++) {
      for (const pause of [0, 1, 3, 20]) {
        const rig = await writers(2, "ab\r\ncd\r\n"), { core, all } = rig, [a] = all;
        for (const [n, does] of [...history, () => {}].entries()) {
          if (n === at) comes(rig), whole++;
          does(all[0], all[1]);
          await core.clock.pass(pause);
          all.forEach((it) => it.check());
        }
        // the same letters are selected as before
        const { layers } = a.state, from = layers!.text.indexOf("\u4e06"), to = layers!.text.length;
        a.file.selects({ from, to });
        const selected = layers!.text.slice(from, to);
        if (at === history.length) comes(rig);
        all[1].goes(0);
        all[1].types("\u4e10");
        await core.clock.pass(3000);
        const { selection } = a.state;
        assert.equal(a.text.slice(selection.from, selection.to), selected, `${way}, after ${at} steps`);
        assert.equal(given(a.text), await textAt(core));
      }
    }
    assert.ok(whole > 40);
  }
});

test("what is typed without a pause is one step of the undo, and a pause or another place begins the next", async () => {
  const { core, all: [a] } = await writers(1, "");
  const is = async (ms: number, text: string) => (await core.clock.pass(ms), assert.equal(a.text, text));
  a.types("a");
  await is(300, "a");
  a.types("b");
  await is(300, "ab");
  a.types("c", 1); // a mistake that is mended at once
  await is(1200, "ac");
  a.types("d");
  await is(300, "acd");
  a.goes(0);
  a.types("e");
  await is(50, "eacd");
  a.file.undo();
  await is(50, "acd");
  a.types("f"); // right after an undo, where the last step was
  await is(50, "facd");
  for (const text of ["acd", "ac", "", ""]) (a.file.undo(), await is(50, text));
  assert.match(a.state.problem!, /nothing to undo/);
  a.file.redo();
  await is(50, "ac");
  assert.equal(a.state.problem, null);
});

test("more than one edit may carry goes as several, one after the other, and no letter is cut", async () => {
  const { core, all: [a, other] } = await writers(2, "ab");
  const sizes = () => core.heard.flatMap((it) => (it.type === "command" && it.command.type === "doc.edit" ? [(it.command as unknown as DocEdit).changes] : []));
  // (the first piece can end only inside of a letter, or before it)
  a.types(`x${"👩".repeat(300_000)}`);
  await core.clock.pass(100);
  assert.deepEqual(sizes().map((changes) => changes.map((it) => new TextEncoder().encode(it.insert).length)), [[(1 << 20) - 3], [1_200_001 - (1 << 20) + 3]]);
  const seen = () => [other.text === a.text, a.text.length];
  assert.deepEqual(seen(), [true, 600_003]);
  a.file.types(Array.from({ length: 1500 }, (_, n) => ({ at: n * 4 + 1, delete: 2, insert: "" })), { from: 0, to: 0 }, core.clock.now);
  await core.clock.pass(100);
  assert.deepEqual(sizes().slice(2).map((changes) => changes.length), [1000, 500]);
  assert.deepEqual(seen(), [true, 597_003]);
  core.check();
});

test("a page that shows a document in two tabs has it once, and lets go of it once neither does", async () => {
  const { core, all: [a] } = await writers(1, "ab");
  const again = Documents.get(a.page).open(DOC, "tab_2");
  assert.equal(again, a.file);
  const leave = again.enters("tab_2", false);
  a.leaves();
  await core.clock.pass(20);
  a.goes(1);
  a.types("x");
  assert.equal(await Promise.race([Documents.get(a.page).settled(TAB), Promise.resolve("waits")]), "waits", "the first tab shows it, too");
  leave();
  assert.equal(a.page.hasUnsent(), true);
  await core.clock.pass(50);
  assert.deepEqual([Documents.get(a.page).all.getState().length, a.page.hasUnsent()], [0, false], "it was taken first");
  const closes = core.heard.filter((it) => it.type === "command" && it.command.type === "doc.close");
  assert.equal(closes.length, 1);
  assert.equal(await textAt(core), "axb");
  core.check();
});

test("a file is read by its path without a tab: after each lost link too, and a tab that shows it has the same document", async () => {
  const path = `@${"0".repeat(32)}/src/a.txt`, at = { kind: "path", path } as const;
  const { core, browser, page } = await connected(), docs = Documents.get(page), file = docs.reads(path), leaves = file.enters(null, false);
  assert.equal(docs.reads(path), file);
  const asked = () => core.did.flatMap(({ command }) => (command.type === "doc.open" ? [command.target] : []));
  for (let n = 1; n <= 4; n++) {
    core.on("doc.open", () => reply(`${n}`, { rev: n }));
    await core.clock.pass(3000);
    assert.deepEqual([file.state.getState().layers?.text, asked()], [`${n}`, Array.from({ length: n }, () => at)]);
    if (n < 4) browser.cut();
  }
  core.say({ type: "doc.patch", doc: DOC, rev: 5, by: "9", changes: [{ at: 0, delete: 0, insert: "x" }] });
  await core.clock.pass(20);
  assert.equal(file.state.getState().layers?.text, "x4");
  assert.equal(docs.open(DOC, TAB), file);
  core.on("doc.close", () => ({ closed: true }));
  leaves();
  await core.clock.pass(20);
  assert.deepEqual([docs.all.getState().length, core.did.at(-1)!.command], [0, { type: "doc.close", doc: DOC, which: { all: true } }]);
  // one that somebody has open already
  core.show({ docs: { [DOC]: { ...ROW, path } } });
  await core.clock.pass(20);
  const known = docs.open(DOC, TAB);
  assert.equal(docs.reads(path), known);
  core.check();
});

test("a file that a tab opened while the core hadn't said yet which document it is stays open for that tab", async () => {
  const { core, browser, page } = await connected({ views: tabs(tab(shows)) }), docs = Documents.get(page);
  core.on("doc.open", () => LATER);
  const read = docs.reads(FILE), leaves = read.enters(null, false);
  await core.clock.pass(5);
  const file = docs.open(DOC, TAB);
  file.enters(TAB, true);
  await core.clock.pass(5);
  assert.notEqual(file, read);
  for (const id of core.runningAll("doc.open")) core.finish(id, reply("ab"));
  await core.clock.pass(20);
  assert.deepEqual([read, file].map((it) => it.state.getState().layers?.text), ["ab", "ab"]);
  leaves();
  await core.clock.pass(20);
  core.say({ type: "doc.patch", doc: DOC, rev: 2, by: "9", changes: [{ at: 0, delete: 0, insert: "x" }] });
  await core.clock.pass(20);
  assert.deepEqual([docs.all.getState(), file.state.getState().layers?.text], [[file], "xab"]);
  assert.deepEqual(core.did.map((it) => it.command.type).filter((it) => it === "doc.close"), []);
  browser.cut();
  core.check();
});

test("the core was started anew, and read the file again: the text is that, and what isn't in it is still there", async () => {
  const { core, all: [a] } = await writers(1, "ab\n");
  a.types("x");
  await core.clock.pass(20);
  core.isDown = true;
  core.restart();
  a.types("y");
  assert.equal(a.page.hasUnsent(), true);
  core.isDown = false;
  await core.clock.pass(3000);
  assert.deepEqual([a.text, a.state.mine, a.file.holds], ["yab\n", null, false], "`x` was the core's to keep, and it kept nothing");
  assert.equal(await textAt(core), "yab\n");
});

// ---- a core that says what a test wants

const ROW: DocRow = { doc: DOC, path: FILE, rev: 1, saved: 1, disk: "same", line_end: "lf", readonly: false, tabs: [TAB], recovery: "kept" };
const row = (more: Partial<DocRow> = {}): Views => ({ docs: { [DOC]: { ...ROW, ...more } } });
const reply = (text: string, more: Partial<DocOpenReply> = {}): DocOpenReply => ({ doc: DOC, rev: 1, line_end: "lf", readonly: false, serial: "5", oldest_base: 0, saved: 1, text: large(text), ...more });
/** A page that has this text open, and what the core heard of it. */
async function opened(text = "ab\n") {
  const { core, browser, page } = await connected({ views: { ...tabs(tab(shows)), ...row() } });
  core.on("doc.open", () => reply(text));
  const file = Documents.get(page).open(DOC, TAB), leave = file.enters(TAB, true);
  await core.clock.pass(20);
  const state = () => file.state.getState(), textNow = () => state().layers?.text;
  const types = (insert: string, at = textNow()!.length) => file.types([{ at, delete: 0, insert }], { from: at + insert.length, to: at + insert.length }, core.clock.now);
  const edits = () => core.did.flatMap(({ command }) => (command.type === "doc.edit" ? [command as DocEdit] : [])).map((it) => [it.base_rev, ...it.changes.map((change) => `${change.at}-${change.delete}+${change.insert}`)]);
  const heard = (type: string) => core.heard.filter((it) => it.type === "command" && it.command.type === type).length;
  return { core, browser, page, file, leave, state, text: textNow, types, edits, heard };
}

test("a batch that nobody can tell of: the history says whether it was taken, and else both texts are there to choose from", async () => {
  const cases: { opens: Partial<DocOpenReply>; text: string; is: string; mine: string | null; then: unknown[] }[] = [
    { opens: { rev: 3, mine: 2, oldest_base: 0 }, text: "0ab\nx", is: "0ab\nxy", mine: null, then: [[1, "3-0+x"], [3, "5-0+y"]] },
    { opens: { rev: 2, oldest_base: 1 }, text: "0ab\n", is: "0ab\nxy", mine: null, then: [[1, "3-0+x"], [2, "4-0+xy"]] },
    // the last one of this client's is older than the batch
    { opens: { rev: 2, mine: 1, oldest_base: 1 }, text: "0ab\n", is: "0ab\nxy", mine: null, then: [[1, "3-0+x"], [2, "4-0+xy"]] },
    { opens: { rev: 9, oldest_base: 5 }, text: "0ab\n", is: "0ab\n", mine: "ab\nxy", then: [[1, "3-0+x"]] },
    // another run of this page has another serial, and knows nothing of this one's
    { opens: { rev: 2, mine: 2, serial: "6" }, text: "0ab\n", is: "0ab\n", mine: "ab\nxy", then: [[1, "3-0+x"]] },
    { opens: { rev: 2, mine: 2, doc: "doc_7" as DocId }, text: "0ab\n", is: "0ab\n", mine: "ab\nxy", then: [[1, "3-0+x"]] },
    // the same text is no question
    { opens: { rev: 9, oldest_base: 5 }, text: "ab\nxy", is: "ab\nxy", mine: null, then: [[1, "3-0+x"]] },
  ];
  for (const { opens, text, is, mine, then } of cases) {
    const it = await opened();
    it.core.on("doc.edit", () => LATER);
    it.types("x");
    await it.core.clock.pass(5);
    it.types("y");
    it.core.on("doc.open", () => reply(text, opens));
    it.core.on("doc.edit", ({ base_rev }) => ({ rev: base_rev + 1, rebased: false }));
    it.core.restart();
    await it.core.clock.pass(3000);
    assert.deepEqual([it.text(), it.state().mine, it.edits()], [is, mine, then], JSON.stringify(opens));
    assert.equal(it.page.hasUnsent(), mine !== null);
    it.core.check();
  }
});

test("of two texts the user takes one, and the other is never gone before that", async () => {
  for (const mine of [true, false]) {
    const it = await opened();
    it.core.on("doc.edit", () => LATER);
    it.types("x");
    await it.core.clock.pass(5);
    it.file.save();
    it.core.on("doc.open", () => reply("0ab\n", { rev: 9, oldest_base: 5 }));
    it.core.on("doc.edit", () => ({ rev: 10, rebased: false }));
    it.core.on("doc.save", ({ rev }) => ({ saved: rev, disk: "11".repeat(32) }));
    it.core.restart();
    await it.core.clock.pass(3000);
    // nothing is typed or sent meanwhile, and another lost link changes nothing
    it.types("z");
    it.browser.cut();
    await it.core.clock.pass(3000);
    const saves = () => it.core.did.flatMap(({ command }) => (command.type === "doc.save" ? [command.rev] : []));
    assert.deepEqual([it.text(), it.state().mine, it.edits().length, saves()], ["0ab\n", "ab\nx", 1, []], "and no text is saved that the user didn't choose");
    it.file.chooses(mine);
    await it.core.clock.pass(20);
    assert.deepEqual(saves(), [mine ? 10 : 9]);
    assert.deepEqual([it.text(), it.state().mine, it.edits().slice(1)], [mine ? "ab\nx" : "0ab\n", null, mine ? [[9, "0-1+", "4-0+x"]] : []]);
  }
});

test("what is said of a document while its text is still coming is kept, and one that misses something is opened again", async () => {
  const it = await opened();
  const opens = () => it.heard("doc.open");
  const patch = (rev: number, insert: string) => it.core.say({ type: "doc.patch", doc: DOC, rev, by: "9", changes: [{ at: 0, delete: 0, insert }] });
  // the text at 5 is on its way, and 5, 6 and 7 are heard before it
  it.core.on("doc.open", () => reply("5ab\n", { rev: 5 }));
  it.browser.holds("pieces");
  it.core.say({ type: "doc.anew", doc: DOC, rev: 2 });
  await it.core.clock.pass(20);
  patch(5, "5"), patch(6, "6"), patch(7, "7");
  await it.core.clock.pass(20);
  assert.deepEqual([it.text(), opens()], ["ab\n", 2]);
  it.browser.holds("nothing");
  await it.core.clock.pass(20);
  assert.deepEqual([it.text(), it.state().layers!.rev, opens()], ["765ab\n", 7, 2]);
  // the same with a batch that can't be sent: one that is older than the text says nothing, and a later one asks again
  for (const [rev, asks] of [[8, 1], [9, 2]]) {
    const before = opens();
    it.core.on("doc.open", () => reply("8", { rev: 8 }));
    it.browser.holds("pieces");
    it.core.say({ type: "doc.anew", doc: DOC, rev: 20 });
    await it.core.clock.pass(20);
    it.core.on("doc.open", () => reply("9", { rev: 9 }));
    it.core.say({ type: "doc.anew", doc: DOC, rev });
    await it.core.clock.pass(20);
    it.browser.holds("nothing");
    await it.core.clock.pass(50);
    assert.deepEqual([it.text(), opens() - before], [`${rev}`, asks]);
    if (rev === 8) it.core.on("doc.open", () => reply("8", { rev: 8 }));
  }
  // a gap, and changes that are of no text of ours
  it.core.on("doc.open", () => reply("late", { rev: 30 }));
  patch(11, "x");
  await it.core.clock.pass(50);
  assert.equal(it.text(), "late");
  it.core.on("doc.open", () => reply("later", { rev: 40 }));
  it.core.say({ type: "doc.patch", doc: DOC, rev: 31, by: "9", changes: [{ at: 99, delete: 0, insert: "x" }] });
  await it.core.clock.pass(50);
  assert.equal(it.text(), "later");
  assert.equal(it.file.holds, false);
});

test("an edit that is refused stays as it was typed, with the core's words, and nothing goes on until the user does", async () => {
  const it = await opened();
  it.core.on("doc.edit", () => refuse("no_access", "a.txt can only be read here."));
  it.types("x");
  it.file.save();
  await it.core.clock.pass(50);
  assert.deepEqual([it.text(), it.state().problem, it.state().isStuck, it.page.hasUnsent()], ["ab\nx", "a.txt can only be read here.", true, true]);
  assert.deepEqual([it.heard("doc.edit"), it.heard("doc.save"), await it.file.settled()], [1, 0, false], "nothing is saved without it");
  it.core.on("doc.edit", ({ base_rev }) => ({ rev: base_rev + 1, rebased: false }));
  it.types("y");
  await it.core.clock.pass(50);
  assert.deepEqual([it.text(), it.state().problem, it.edits(), it.page.hasUnsent()], ["ab\nxy", null, [[1, "3-0+xy"]], false]);
  // one that is of an old text is opened again, but not for ever
  it.core.on("doc.edit", () => refuse("stale", "Open it again."));
  it.core.on("doc.open", () => reply("ab\nxy", { rev: 2 }));
  const before = it.heard("doc.edit");
  it.types("z");
  await it.core.clock.pass(100);
  assert.deepEqual([it.heard("doc.edit") - before, it.state().problem, it.text()], [3, "Open it again.", "ab\nxyz"]);
});

test("a text that can't be opened, or comes damaged, is asked for again by the user and not for ever by the page", async () => {
  const { core, browser, page } = await connected({ views: { ...tabs(tab(shows)), ...row() } });
  const file = Documents.get(page).open(DOC, TAB), state = () => file.state.getState();
  core.on("doc.open", () => refuse("not_readable", "This is a binary file."));
  file.enters(TAB, true);
  await core.clock.pass(20);
  assert.deepEqual([state().layers, state().problem, state().isStuck], [null, "This is a binary file.", true]);
  core.on("doc.open", () => (browser.loses("piece"), reply("ab".repeat(50))));
  file.retry();
  await core.clock.pass(200);
  assert.deepEqual([state().layers, state().problem], [null, "The text of this document doesn't arrive."]);
  assert.equal(core.did.length, 3);
  core.on("doc.open", () => reply("ab"));
  file.retry();
  await core.clock.pass(20);
  assert.deepEqual([state().layers?.text, state().problem, state().isStuck], ["ab", null, false]);
  core.check();
});

test("a text that didn't come again stops all that would be of the old one", async () => {
  const it = await opened();
  it.core.on("doc.open", () => refuse("busy", "Not now."));
  it.core.say({ type: "doc.anew", doc: DOC, rev: 2 });
  await it.core.clock.pass(20);
  it.types("x");
  it.file.undo();
  await it.core.clock.pass(50);
  assert.deepEqual([it.heard("doc.edit"), it.heard("doc.undo"), it.state().problem], [0, 0, "Not now."]);
  it.core.on("doc.open", () => reply("0ab\n", { rev: 2 }));
  it.core.on("doc.edit", () => ({ rev: 3, rebased: false }));
  it.file.retry();
  await it.core.clock.pass(50);
  assert.deepEqual([it.text(), it.edits()], ["0ab\nx", [[2, "4-0+x"]]]);
});

test("a save goes after all that was typed before it, also over a gap, and typing goes on meanwhile", async () => {
  const it = await opened();
  it.core.on("doc.edit", () => LATER);
  it.types("x");
  await it.core.clock.pass(5);
  it.types("y");
  it.file.save();
  await it.core.clock.pass(20);
  assert.equal(it.heard("doc.save"), 0);
  // others wrote 2 to 4, and this page wasn't told: its batch is 5
  it.core.on("doc.open", () => reply("234ab\nx", { rev: 5 }));
  it.core.on("doc.edit", ({ base_rev }) => ({ rev: base_rev + 1, rebased: false }));
  it.core.on("doc.save", () => LATER);
  it.core.finish(it.core.running("doc.edit"), { rev: 5, rebased: true });
  await it.core.clock.pass(50);
  const saves = () => it.core.did.flatMap(({ command }) => (command.type === "doc.save" ? [command.rev] : []));
  assert.deepEqual([it.text(), it.edits(), saves()], ["234ab\nxy", [[1, "3-0+x"], [5, "7-0+y"]], [6]]);
  it.types("z");
  await it.core.clock.pass(20);
  assert.deepEqual([it.edits().length, it.page.hasUnsent()], [3, true], "the save isn't over");
  it.core.finish(it.core.running("doc.save"), refuse("conflict", "Another program changed a.txt."));
  await it.core.clock.pass(20);
  assert.deepEqual([it.state().problem, it.state().isStuck, it.page.hasUnsent()], ["Another program changed a.txt.", false, false]);
});

test("what was typed for one pairing never goes to another", async () => {
  const it = await opened();
  it.core.on("doc.edit", () => LATER);
  it.types("x");
  await it.core.clock.pass(5);
  it.types("y");
  it.browser.stored = it.browser.paired = "2".repeat(64);
  it.browser.cut();
  await it.core.clock.pass(3000);
  assert.deepEqual([Documents.get(it.page).all.getState().length, it.page.hasUnsent()], [0, false]);
  it.page.start();
  it.types("z", 0);
  await it.core.clock.pass(3000);
  assert.equal(it.page.shown.getState().link.is, "live");
  assert.equal(it.heard("doc.edit"), 1);
  // the same tab is another document's now
  const again = Documents.get(it.page).open(DOC, TAB);
  assert.notEqual(again, it.file);
  again.enters(TAB, true);
  await it.core.clock.pass(20);
  assert.equal(again.state.getState().layers?.text, "ab\n");
});

test("a tab that shows another file by now: its last document is opened again where it still is, and never as that file", async () => {
  const it = await opened(), other = { kind: "doc", view: "editor", path: "b.txt", doc: "doc_2" } as const;
  it.core.isDown = true;
  it.browser.cut();
  it.types("x");
  it.leave();
  it.core.show({ ...tabs(tab(other), tab(shows, "tab_2")), ...row({ tabs: ["tab_2"] }) });
  it.core.on("doc.edit", ({ base_rev }) => ({ rev: base_rev + 1, rebased: false }));
  it.core.on("doc.close", () => ({ closed: false }));
  it.core.isDown = false;
  await it.core.clock.pass(20_000);
  const targets = it.core.did.flatMap(({ command }) => (command.type === "doc.open" ? [command.target] : []));
  assert.deepEqual([targets, it.edits()], [[{ kind: "tab", tab: TAB }, { kind: "tab", tab: "tab_2" }], [[1, "3-0+x"]]]);
  assert.equal(Documents.get(it.page).all.getState().length, 0);
});

test("a tab that is closed while something typed in it is on its way: it is taken, or kept for the user", async () => {
  const it = await opened(), docs = Documents.get(it.page);
  it.core.on("doc.edit", () => LATER);
  it.types("x");
  const settled = docs.settled(TAB);
  await it.core.clock.pass(5);
  it.types("y");
  it.leave();
  it.core.on("doc.edit", () => refuse("not_found", "It isn't open."));
  it.core.on("doc.open", () => refuse("not_found", "This tab shows no document."));
  it.core.finish(it.core.running("doc.edit"), { rev: 2, rebased: false });
  it.core.show({ ...tabs(), docs: {} });
  await it.core.clock.pass(50);
  assert.equal(await settled, false);
  const [left] = docs.all.getState();
  assert.deepEqual([left.state.getState().problem, left.state.getState().layers?.text, it.heard("doc.open"), it.page.hasUnsent()], ["This document was closed.", "ab\nxy", 1, true]);
  it.core.on("doc.close", () => ({ closed: true }));
  left.drops();
  await it.core.clock.pass(20);
  assert.deepEqual([docs.all.getState().length, it.page.hasUnsent()], [0, false]);
});

test("an open that resolves to another file never transfers unsent typing", async () => {
  const it = await opened("ab");
  it.core.on("doc.open", () => LATER);
  it.core.on("doc.edit", ({ base_rev }) => ({ rev: base_rev + 1, rebased: false }));
  it.core.say({ type: "doc.anew", doc: DOC, rev: 2 });
  await it.core.clock.pass(20);
  it.types("x");
  const other = { ...shows, doc: "doc_2", path: "b.txt" } as const;
  it.core.show({
    ...tabs(tab(other)),
    docs: { doc_2: { ...ROW, doc: "doc_2", path: "b.txt" } },
  });
  it.core.finish(it.core.running("doc.open"), reply("other", { doc: "doc_2" }));
  await it.core.clock.pass(50);
  assert.equal(it.heard("doc.edit"), 0);
  assert.equal(it.page.hasUnsent(), true);
  assert.equal(it.state().mine ?? it.text(), "abx");
  it.core.check();
});

test("a bare name after a restart is not proof that this is the same file", async () => {
  const it = await opened("ab");
  it.core.isDown = true;
  it.core.restart();
  await it.core.clock.pass(5);
  it.types("x");
  it.core.show({
    ...tabs(tab({ ...shows, doc: "doc_2" })),
    docs: { doc_2: { ...ROW, doc: "doc_2" } },
  });
  it.core.on("doc.open", () => reply("other", { doc: "doc_2" }));
  it.core.on("doc.edit", ({ base_rev }) => ({ rev: base_rev + 1, rebased: false }));
  it.core.isDown = false;
  await it.core.clock.pass(BACK);
  assert.equal(it.heard("doc.edit"), 0);
  assert.equal(it.page.hasUnsent(), true);
  assert.equal(it.state().mine ?? it.text(), "abx");
  it.core.check();
});

test("a reader and editor opened together see this page's own edits too", async () => {
  const { core, page } = await connected({ views: tabs(tab(shows)) });
  const docs = Documents.get(page);
  core.on("doc.open", () => LATER);
  const reader = docs.reads(FILE);
  const leaveReader = reader.enters(null, false);
  await core.clock.pass(5);
  const editor = docs.open(DOC, TAB);
  const leaveEditor = editor.enters(TAB, true);
  await core.clock.pass(5);
  core.show(row());
  for (const id of core.runningAll("doc.open")) core.finish(id, reply("ab"));
  await core.clock.pass(20);
  core.on("doc.edit", () => ({ rev: 2, rebased: false }));
  editor.types([{ at: 1, delete: 0, insert: "x" }], { from: 2, to: 2 }, core.clock.now);
  await core.clock.pass(20);
  assert.equal(reader.state.getState().layers?.text, "axb");
  assert.equal(editor.state.getState().layers?.text, "axb");
  assert.equal(docs.all.getState().length, 1);
  core.on("doc.close", () => ({ closed: true }));
  leaveReader();
  leaveEditor();
  await core.clock.pass(20);
  core.check();
});

test("leaving a path whose opening payload was damaged still releases the attachment", async () => {
  const { core, browser, page } = await connected();
  core.on("doc.open", () => reply("a document long enough for a piece"));
  core.on("doc.close", () => ({ closed: true }));
  browser.holds("pieces");
  const file = Documents.get(page).reads(`@${"0".repeat(32)}/a.txt`);
  const leave = file.enters(null, false);
  await core.clock.pass(20);
  assert.equal(file.state.getState().layers, null);
  leave();
  browser.loses("piece");
  browser.holds("nothing");
  await core.clock.pass(50);
  const closes = core.heard.flatMap((it) =>
    it.type === "command" && it.command.type === "doc.close" ? [it.command.doc] : []);
  assert.deepEqual(closes, [DOC]);
  assert.equal(Documents.get(page).all.getState().length, 0);
  core.check();
});

test("undo acts on what was typed before the undo, not while it waited", async () => {
  const { core, all: [a] } = await writers(1, "");
  a.types("x");
  await turn();
  assert.ok(a.state.layers?.sent);
  a.file.undo();
  a.types("y");
  await core.clock.pass(100);
  assert.equal(a.text, "y");
  assert.equal(await textAt(core), "y");
  assert.equal(a.file.holds, false);
  core.check();
});

test("returning to an editor starts a fresh undo group in the same client run", async () => {
  const { core, all: [a] } = await writers(1, "");
  a.types("x");
  await core.clock.pass(50);
  a.leaves();
  await core.clock.pass(1500);
  const docs = Documents.get(a.page);
  const file = docs.open(DOC, TAB);
  const leave = file.enters(TAB, true);
  await core.clock.pass(50);
  assert.equal(file.state.getState().layers?.text, "x");
  file.types([{ at: 1, delete: 0, insert: "y" }], { from: 2, to: 2 }, core.clock.now);
  await core.clock.pass(50);
  file.undo();
  await core.clock.pass(50);
  assert.equal(file.state.getState().layers?.text, "x");
  assert.equal(await textAt(core), "x");
  leave();
  await core.clock.pass(20);
  core.check();
});

test("a broad replacement must not silently cancel a deletion in its unchanged middle", async () => {
  const old = "a".repeat(501) + "K" + "b".repeat(501);
  const next = "x".repeat(501) + "K" + "y".repeat(501);
  const it = await opened(old);
  it.core.isDown = true;
  it.browser.cut();
  await it.core.clock.pass(5);
  it.file.types([{ at: 501, delete: 1, insert: "" }], { from: 501, to: 501 }, it.core.clock.now);
  it.core.on("doc.open", () => reply(next, { rev: 2 }));
  it.core.on("doc.edit", () => ({ rev: 3, rebased: false }));
  it.core.isDown = false;
  await it.core.clock.pass(BACK);
  if (it.state().mine !== null) {
    assert.equal(it.state().mine, old.replace("K", ""));
    assert.equal(it.page.hasUnsent(), true);
  } else {
    assert.equal(it.text(), next.replace("K", ""));
    assert.deepEqual(it.edits(), [[2, "501-1+"]]);
  }
  it.core.check();
});

test("closing the first tab waits also when the second was last to show this document", async () => {
  const { core, all: [a] } = await writers(1, "ab");
  const docs = Documents.get(a.page);
  const leave = docs.open(DOC, "tab_2").enters("tab_2", false);
  a.leaves();
  await core.clock.pass(20);
  a.browser.holds("everything");
  a.types("x");
  let answer: boolean | undefined;
  const settled = docs.settled(TAB).then((it) => { answer = it; });
  await turn();
  await core.clock.pass(20);
  assert.equal(answer, undefined, "the edit still has no answer");
  a.browser.holds("nothing");
  await core.clock.pass(50);
  await settled;
  assert.equal(answer, true);
  leave();
  await core.clock.pass(20);
  core.check();
});

test("a save queued behind typing does not silently include later typing", async () => {
  const it = await opened("ab");
  it.core.on("doc.edit", () => LATER);
  it.types("x");
  await it.core.clock.pass(5);
  it.file.save();
  it.types("y");
  it.core.on("doc.edit", ({ base_rev }) => ({ rev: base_rev + 1, rebased: false }));
  it.core.on("doc.save", ({ rev }) => ({ saved: rev, disk: "11".repeat(32) }));
  it.core.finish(it.core.running("doc.edit"), { rev: 2, rebased: false });
  await it.core.clock.pass(100);
  const saved = it.core.did.flatMap(({ command }) =>
    command.type === "doc.save" ? [command.rev] : []);
  assert.deepEqual(saved, [2]);
  assert.equal(it.text(), "abxy");
  it.core.check();
});

test("a late success cannot erase the refusal of a newer save", async () => {
  const it = await opened("ab");
  it.core.on("doc.save", () => LATER);
  it.file.save();
  await it.core.clock.pass(10);
  const first = it.core.running("doc.save");
  it.core.on("doc.save", () => refuse("conflict", "The file changed again."));
  it.file.save();
  await it.core.clock.pass(10);
  const secondWasSent = it.heard("doc.save") === 2;
  it.core.finish(first, { saved: 1, disk: "11".repeat(32) });
  await it.core.clock.pass(50);
  if (secondWasSent || it.heard("doc.save") === 2) {
    assert.equal(it.state().problem, "The file changed again.");
  } else {
    assert.equal(it.heard("doc.save"), 1, "duplicate press suppressed");
  }
  it.core.check();
});

test("picture loading yields when the socket closes before its close event", async (t) => {
  const { Pictures } = await import("../src/page/doc/pictures.ts");
  const { core, browser, page } = await connected();
  const calls = t.mock.method(page, "run");
  browser.cut();
  assert.equal(page.shown.getState().link.is, "live");
  const cancel = new Pictures(page).wants(DOC, "a.png", () => {});
  try {
    for (let i = 0; i < 20; i++) await Promise.resolve();
    assert.ok(calls.mock.callCount() <= 1, "do not spin on an offline socket");
  } finally {
    cancel();
  }
  await core.clock.pass(10);
  core.check();
});
