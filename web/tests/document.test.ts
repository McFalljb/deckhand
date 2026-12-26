// What a page has of a document (src/page/doc/document.ts) and what the core has come to one text, whatever crosses on the
// way or is lost with a link. Nothing that somebody typed is missing then, or there twice. The core is the real one, with its
// real documents: order of edits, undo and all.

import assert from "node:assert/strict";
import { test } from "node:test";
import fc from "fast-check";
import type { Ended } from "../src/net/requests.ts";
import { Core } from "../src/net/core.ts";
import { after } from "../src/page/doc/edits.ts";
import { isBatch } from "../src/page/doc/layers.ts";
import { given, heard, taken } from "../src/page/doc/text.ts";
import { turn } from "./browser.ts";
import { connected, large, LATER, refuse, type StandInCore } from "./core.ts";
import type { DocEdit, DocOpenReply, DocRow, Views } from "../src/net/protocol.ts";
import { isDraft } from "../src/page/doc/document.ts";
import { Documents } from "../src/page/doc/documents.ts";
import { seeded } from "./seeds.ts";
import { DOC, FILE, letter, isLetter, shows, TAB, tab, tabs, textAt, Writer, writers } from "./writers.ts";

fc.configureGlobal({ includeErrorInReport: true });
const BACK = 20_000; // however long the page waits before it dials again

type Step = { who: number; does: "types" | "erases" | "goes" | "enter" | "same" | "waits" | "waitsLong" | "cut" | "cutSilently" | "slow" | "anew" | "restarts" | "undoes" | "redoes"; n: number };
const at = (who: number, does: Step["does"], n = 0): Step => ({ who, does, n });
const step = (...does: [number, Step["does"]][]) => fc.record({ who: fc.nat(1), does: fc.oneof(...does.map(([weight, it]) => ({ weight, arbitrary: fc.constant(it) }))), n: fc.nat(30) });
const TYPING: [number, Step["does"]][] = [[8, "types"], [3, "erases"], [4, "goes"], [1, "enter"], [8, "waits"], [1, "waitsLong"]];
const TROUBLE: [number, Step["does"]][] = [[2, "cut"], [1, "cutSilently"], [1, "slow"], [2, "anew"]];
const histories = (maxLength: number, ...does: [number, Step["does"]][]) => fc.array(step(...does), { maxLength, size: "max" });
const newSeen = () => ({ lostWithABatch: 0, anewWhileTyping: 0, typedOnTop: 0, asked: 0, takenAway: 0, broughtBack: 0, nothingLeft: 0 });

const lettersIn = (text: string) => [...text].filter(isLetter);
/** Who took a letter away. `ELSE`: a core that was started anew, or an answer of the user's. */
class Gone {
  private readonly by = new Map<string, Set<number>>();
  takes(who: number, letters: Iterable<string>): void {
    for (const one of letters) this.by.set(one, (this.by.get(one) ?? new Set()).add(who));
  }
  has(one: string): boolean {
    return (this.by.get(one)?.size ?? 0) > 0;
  }
  /** What nobody can tell, the user says: Deckhand's text. With the other one goes all that they did there. */
  answers(it: Writer, who: number, seen: { asked: number }): void {
    const { mine, layers } = it.state;
    if (mine === null) return;
    seen.asked++;
    it.chooses();
    this.takes(ELSE, lettersIn(mine).filter((one) => !layers!.text.includes(one)));
    for (const one of lettersIn(layers!.text)) if (!mine.includes(one)) this.by.get(one)?.delete(who);
  }
}
const ELSE = 2;

/** Plays it. */
async function play(steps: readonly Step[], text: string, seen: ReturnType<typeof newSeen>, watches: (core: StandInCore, all: Writer[]) => Promise<void> = async () => {}) {
  const { core, all } = await writers(2, text);
  await watches(core, all);
  const typed = new Set<string>(), gone = new Gone(), undoes = steps.some(({ does }) => does === "undoes" || does === "redoes");
  // which letter stood before which, in any text at any time
  const order: [string, string][] = [];
  let next = 0;
  for (const { who, does, n } of steps) {
    const it = all[who], { browser, file } = it, last = it.text.length;
    if (does === "types") {
      const letters = Array.from({ length: 1 + (n % 3) }, () => letter(next++)).join("");
      for (const one of letters) typed.add(one);
      it.types(letters);
    } else if (does === "erases") gone.takes(who, it.types("", 1 + (n % 2)));
    else if (does === "goes") it.goes(Math.min(n, last));
    else if (does === "enter") it.types("\n");
    else if (does === "same") it.types(n % 3 ? "a" : "a\na\n");
    else if (does === "waits") await core.clock.pass(n % 5);
    else if (does === "waitsLong") await core.clock.pass(1500);
    else if (does === "cut" || does === "cutSilently") browser.wires.at(-1)?.isOpen() && browser.cut({ silently: does === "cutSilently" });
    else if (does === "slow") browser.stall(n % 4);
    else if (does === "anew") core.say({ type: "doc.anew", doc: DOC, rev: 1_000_000 });
    else if (does === "restarts") {
      // (what it had taken goes with it: nothing here is ever saved)
      const put = (edits: readonly { insert: string }[]) => edits.flatMap((edit) => lettersIn(edit.insert));
      const waits = new Set(all.flatMap(({ state: { layers } }) => layers?.list.slice(layers.isSent ? 1 : 0).flatMap((it) => (isBatch(it) ? put(it.edits) : [])) ?? []));
      for (const it of core.heard) if (it.type === "command" && it.command.type === "doc.edit") gone.takes(ELSE, put(it.command.changes).filter((one) => !waits.has(one)));
      core.restart();
    } else if (does === "undoes") file.undo();
    else file.redo();
    await turn();
    const { layers } = it.state;
    if (does.startsWith("cut") && layers?.isSent) seen.lostWithABatch++;
    if (does === "anew" && it.file.holds) seen.anewWhileTyping++;
    for (const [n, one] of all.entries()) {
      if (one.state.layers?.isSent && one.state.layers.list.length > 1) seen.typedOnTop++;
      // (an undo brings letters back in another place)
      if (!undoes) one.check();
      gone.answers(one, n, seen);
      const there = lettersIn(one.text);
      there.forEach((it, n) => n && order.push([there[n - 1], it]));
    }
  }
  all.forEach((it) => it.browser.stall(0));
  for (let n = 0; n < 3; n++) {
    // (a link that was lost without a word is found out only when something is asked of it)
    await core.clock.pass(BACK);
    all.forEach((it, who) => (gone.answers(it, who, seen), it.browser.look(true)));
  }
  const end = await textAt(core), places = new Map(lettersIn(end).map((one, n) => [one, n]));
  for (const it of all) {
    if (!undoes) assert.equal(it.state.problem, null);
    assert.deepEqual([it.state.isStuck, it.state.mine, it.state.layers!.list, it.page.hasUnsent()], [false, null, [], false], JSON.stringify(it.state));
    assert.equal(given(it.text), end, "one text for everybody");
    if (!undoes) it.check();
  }
  assert.equal(places.size, lettersIn(end).length, "no letter twice");
  // (`went`: one that comes back stands behind what was typed there meanwhile)
  const inOrder = (went = new Set<string>()) => order.forEach(([one, other]) => assert.ok(!places.has(one) || !places.has(other) || went.has(one) || went.has(other) || places.get(one)! < places.get(other)!, `${one} stood before ${other}`));
  if (!undoes) inOrder();
  core.check();
  return { end, typed, gone, all, core, inOrder };
}
const TEXTS = ["", "ab\ncd\n", "ab\r\n👩\r\n", "a\rb\r\nc\n\r"];

test("two pages and the core come to one text through lost links, and no letter is missing or there twice", async () => {
  const seen = newSeen();
  for (const how of seeded(150)) await fc.assert(
    fc.asyncProperty(histories(40, ...TYPING, ...TROUBLE), fc.constantFrom(...TEXTS), async (steps, text) => {
      const { end, typed, gone } = await play(steps, text, seen);
      assert.deepEqual(lettersIn(end).sort(), [...typed].filter((it) => !gone.has(it)).sort());
    }),
    how,
  );
  assert.ok(seen.lostWithABatch > 20 && seen.anewWhileTyping > 20 && seen.typedOnTop > 100, JSON.stringify(seen));
  // (in two or three short lines both are often in the same one)
  assert.ok(seen.asked < seen.lostWithABatch, JSON.stringify(seen));
});

test("the same with letters and lines that are there more than once: each is in its place, or the user is asked", async () => {
  const seen = newSeen();
  for (const how of seeded(100)) await fc.assert(
    fc.asyncProperty(histories(40, ...TYPING, ...TROUBLE, [8, "same"]), fc.constantFrom("aaaa", "a\na\na\n"), async (steps, text) => {
      const { end, typed, gone } = await play(steps, text, seen);
      assert.deepEqual(lettersIn(end).sort(), [...typed].filter((it) => !gone.has(it)).sort());
    }),
    { ...how, examples: [[[at(0, "types"), at(0, "waits", 3), at(0, "same"), at(1, "cut"), at(1, "same")], "aaaa"]] },
  );
  assert.ok(seen.lostWithABatch > 20 && seen.anewWhileTyping > 20 && seen.asked > 5, JSON.stringify(seen));
});

test("the same with a core that is started anew at any time: what it hadn't taken yet goes into the new document of that file", async () => {
  const seen = newSeen();
  let kept = 0;
  for (const how of seeded(150)) await fc.assert(
    fc.asyncProperty(histories(30, ...TYPING, ...TROUBLE, [3, "restarts"]), fc.constantFrom(...TEXTS), async (steps, text) => {
      const { end, typed, gone, all } = await play(steps, text, seen);
      assert.deepEqual(lettersIn(end).sort(), [...typed].filter((it) => !gone.has(it)).sort());
      if (steps.some(({ does }) => does === "restarts")) (kept += lettersIn(end).length), assert.notEqual(all[0].file.doc, DOC);
    }),
    how,
  );
  assert.ok(seen.asked > 2 && kept > 100, JSON.stringify([seen, kept]));
});

/** Found by other seeds. In none of them the page was wrong, but what this test had asked of it. */
const UNDONE: [Step[], string][] = [
  // a letter comes back behind what was typed meanwhile, also if nobody saw it go
  [[at(1, "types"), at(0, "waitsLong"), at(1, "erases"), at(1, "undoes"), at(0, "goes", 1), at(0, "types")], ""],
  [[at(0, "types"), at(0, "waitsLong"), at(0, "undoes"), at(1, "types"), at(0, "redoes"), at(0, "types")], ""],
  // it comes back before the erasing of it arrives: by a patch, and in a whole text
  [[at(0, "types"), at(0, "waits", 3), at(0, "undoes"), at(0, "redoes"), at(0, "erases")], ""],
  [[at(1, "types"), at(0, "waitsLong"), at(0, "goes", 1), at(1, "cut"), at(0, "erases"), at(1, "erases"), at(0, "undoes")], ""],
  // its writer takes it back while it is erased, and then the erasing is taken back
  [[at(0, "types"), at(0, "waits", 18), at(1, "goes", 1), at(1, "erases"), at(0, "undoes"), at(1, "undoes")], ""],
  // it was typed and erased again before it arrived, and the text has all the rest already
  [[at(0, "anew"), at(0, "waits", 6), at(1, "goes", 6), at(1, "erases", 3), at(1, "types", 22), at(1, "undoes"), at(1, "erases", 21), at(0, "goes", 6), at(0, "erases", 13), at(1, "cutSilently")], "ab\r\n👩\r\n"],
];
test("the same with undo and redo: exactly the letters of its step go and come back, and a step is all that was typed before it", async () => {
  const seen = newSeen();
  const typing = TYPING.map(([weight, it]): [number, Step["does"]] => (it === "enter" ? [4, "erases"] : [weight, it]));
  for (const how of seeded(150)) await fc.assert(
    fc.asyncProperty(histories(40, ...typing, ...TROUBLE, [6, "undoes"], [3, "redoes"]), fc.constantFrom("", "ab\r\n👩\r\n"), async (steps, text) => {
      const record: Record = { texts: new Map(), typed: [[], []], did: [] };
      const { end, inOrder } = await play(steps, text, seen, (core, all) => recorded(record, core, all));
      judged(record, end, seen);
      inOrder(new Set([...record.texts.values()].flatMap((text, n, all) => (n ? lettersIn(all[n - 1]).filter((one) => !text.includes(one)) : []))));
    }),
    { ...how, examples: UNDONE },
  );
  assert.ok(seen.lostWithABatch > 20 && seen.typedOnTop > 50 && seen.takenAway > 50 && seen.broughtBack > 20 && seen.nothingLeft > 5, JSON.stringify(seen));
});
/** What a user typed until it went, or until they pressed undo or redo: new letters, and what was there and had to go. Nothing of it is
 *  read off what reached the core. */
interface Typed {
  readonly put: string[];
  /** `since`: what the page had of the core's text then. */
  readonly took: { readonly one: string; readonly since: number }[];
  isSent: boolean;
  /** The undo step that the page gave it. */
  step?: string;
}
interface Record {
  /** The text at each revision. */
  readonly texts: Map<number, string>;
  readonly typed: readonly [Typed[], Typed[]];
  /** What made each. `after`: how much the user had typed when they pressed undo or redo. */
  readonly did: { readonly who: number; readonly type: string; readonly rev: number; readonly typed?: Typed; readonly after?: number }[];
}
async function recorded({ texts, typed, did }: Record, core: StandInCore, writers: Writer[]): Promise<void> {
  // a third page that never loses its link, and is told of each batch
  const page = new Core(core.browser());
  page.start();
  await core.clock.pass(20);
  page.hear("doc.patch", (it) => texts.set(it.rev, after(texts.get(it.rev - 1)!, heard(it.changes, texts.get(it.rev - 1)!)!)));
  texts.set(0, taken(await textAt(core)));
  void page.run("doc.open", { target: { kind: "tab", tab: TAB }, attach: true });
  await core.clock.pass(20);
  writers.forEach((it, who) => {
    const { page, file, types } = it, runs = page.run.bind(page) as (type: string, args: { group?: string }, options?: object) => Promise<Ended>;
    const all = typed[who], pressed: number[] = [];
    page.run = ((type: string, args: { group?: string; changes?: readonly unknown[] }, options?: object) => {
      const ending = runs(type, args, options), isAct = type === "doc.undo" || type === "doc.redo", next = type === "doc.edit" ? all.find((it) => !it.isSent) : undefined;
      if (!isAct && type !== "doc.edit") return ending;
      assert.ok(isAct || next, "it sends what nobody typed");
      if (next) [next.isSent, next.step] = [true, args.group];
      // (a whole text came that was what they see. What they had typed and taken away again by then was never there)
      if (next && !args.changes!.length) next.put.splice(0, Infinity, ...next.put.filter((one) => !all.some((it) => !it.isSent && it.took.some((gone) => gone.one === one))));
      const after = isAct ? pressed.shift() : undefined;
      void ending.then((ended) => {
        if (ended.end === "ok") did.push({ who, type, rev: (ended.reply as { rev: number }).rev, typed: next, after });
        else if (next) next.isSent = false;
        else pressed.length = 0; // (what was to come after it isn't done either)
      });
      return ending;
    }) as typeof page.run;
    for (const does of ["undo", "redo"] as const) {
      const presses = file[does].bind(file), waits = () => file.state.getState().layers!.list.length;
      file[does] = () => {
        const before = waits();
        presses();
        if (waits() > before) pressed.push(all.length);
      };
    }
    const chooses = file.chooses.bind(file);
    file.chooses = (mine) => (all.splice(0, Infinity, ...all.filter((it) => it.isSent)), (pressed.length = 0), chooses(mine));
    it.types = (insert, erase) => {
      const last = all.at(-1), isOpen = last && !last.isSent && pressed.at(-1) !== all.length, now = isOpen ? last : { put: [], took: [], isSent: false };
      const since = it.state.layers!.rev, gone = types.call(it, insert, erase);
      for (const one of gone) now.put.includes(one) ? now.put.splice(now.put.indexOf(one), 1) : now.took.push({ one, since });
      now.put.push(...insert);
      if (isOpen) all.pop();
      if (now.put.length || now.took.length) all.push(now); // (what goes again before anybody saw it was nothing)
      return gone;
    };
  });
}
interface Group {
  readonly who: number;
  readonly number: string | undefined;
  isDone: boolean;
}
/** The rule of undo: it takes back the last step that is done, whatever others left of it. A letter is there if the step that put it in
 *  is done, and none that took it away is. (A step goes on only if nobody else did anything in between.) What becomes of a letter that
 *  somebody else took away, or that came back before its own writer did, the core decides (`cores`), and its own tests say how. */
function judged({ texts, typed, did }: Record, end: string, seen: ReturnType<typeof newSeen>): void {
  const put = new Map<string, Group>(), took = new Map<string, Group>(), undo: Group[] = [], redo: Group[] = [], again = new Set<Group>(), cores = new Set<string>(), came = [0, 0];
  const are = (text: string) => lettersIn(text).filter((one) => !cores.has(one)).sort();
  const shouldBe = () => [...put.keys()].filter((one) => !cores.has(one) && put.get(one)!.isDone && !took.get(one)?.isDone).sort();
  did.sort((a, b) => a.rev - b.rev);
  assert.deepEqual(did.map((it) => it.rev), did.map((_, n) => n + 1), "each makes a revision");
  for (const { who, type, rev, typed: it, after } of did) {
    const before = texts.get(rev - 1)!, now = texts.get(rev)!;
    if (it) {
      const last = undo.at(-1), step = last?.who === who && last.number === it.step && !again.has(last) ? last : { who, number: it.step, isDone: true };
      if (step !== last) undo.push(step);
      redo.splice(0, Infinity, ...redo.filter((it) => it.who !== who));
      it.put.forEach((one) => put.set(one, step));
      for (const { one, since } of it.took) {
        const was = Array.from({ length: rev - since }, (_, n) => texts.get(since + n)!.includes(one));
        if (put.get(one)?.who !== who || was.slice(was.indexOf(true)).includes(false)) cores.add(one);
        else took.set(one, step);
      }
      seen.nothingLeft += Number(!it.put.length && it.took.every(({ one }) => !before.includes(one)));
      came[who]++;
    } else {
      assert.equal(came[who], after, `${type} of ${who} at ${rev} comes after all that was typed before it, and before all that was typed since`);
      const [from, to] = type === "doc.undo" ? [undo, redo] : [redo, undo], step = from.splice(from.map((it) => it.who).lastIndexOf(who), 1)[0];
      step.isDone = !step.isDone;
      to.push(step), again.add(step);
      const more = lettersIn(now).length - lettersIn(before).length;
      seen[more < 0 ? "takenAway" : "broughtBack"] += Math.abs(more);
    }
    assert.deepEqual(are(now), shouldBe(), `${type} of ${who} at ${rev}`);
  }
  assert.deepEqual(are(end), shouldBe());
  assert.ok(typed.flat().every((it) => it.isSent), "all that was typed arrived");
}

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
    assert.deepEqual([file.state.getState().layers?.text, asked()], [`${n}`, Array.from({ length: n }, (_, i) => (i ? { kind: "doc", doc: DOC } : at))]);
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
  const { core, all: [a] } = await writers(1, "ab\ncd\n");
  a.types("x");
  await core.clock.pass(20);
  core.isDown = true;
  core.restart();
  a.goes(6);
  a.types("y");
  assert.equal(a.page.hasUnsent(), true);
  core.isDown = false;
  await core.clock.pass(3000);
  assert.deepEqual([a.text, a.state.mine, a.file.holds], ["ab\ncdy\n", null, false], "`x` was the core's to keep, and it kept nothing");
  assert.equal(await textAt(core), "ab\ncdy\n");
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
    { opens: { rev: 3, mine: 2, oldest_base: 0 }, text: "0\nab\nx", is: "0\nab\nxy", mine: null, then: [[1, "3-0+x"], [3, "6-0+y"]] },
    { opens: { rev: 2, oldest_base: 1 }, text: "0\nab\n", is: "0\nab\nxy", mine: null, then: [[1, "3-0+x"], [2, "5-0+x"], [3, "6-0+y"]] },
    // the last one of this client's is older than the batch
    { opens: { rev: 2, mine: 1, oldest_base: 1 }, text: "0\nab\n", is: "0\nab\nxy", mine: null, then: [[1, "3-0+x"], [2, "5-0+x"], [3, "6-0+y"]] },
    { opens: { rev: 9, oldest_base: 5 }, text: "0ab\n", is: "0ab\n", mine: "ab\nxy", then: [[1, "3-0+x"]] },
    // another run of this page has another serial, and knows nothing of this one's
    { opens: { rev: 2, mine: 2, serial: "6" }, text: "0ab\n", is: "0ab\n", mine: "ab\nxy", then: [[1, "3-0+x"]] },
    // the same text is no question, and each step is one all the same
    { opens: { rev: 9, oldest_base: 5 }, text: "ab\nxy", is: "ab\nxy", mine: null, then: [[1, "3-0+x"], [9], [10]] },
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
    assert.deepEqual([it.text(), it.state().mine, it.edits().length], ["0ab\n", "ab\nx", 1]);
    it.file.chooses(mine);
    await it.core.clock.pass(20);
    // the save was of a text that nobody knows now: the user is told, and saves the one that they took
    assert.deepEqual([it.heard("doc.save"), /wasn't done/.test(it.state().problem!)], [0, true]);
    it.file.save();
    await it.core.clock.pass(20);
    assert.deepEqual([it.core.did.flatMap(({ command }) => (command.type === "doc.save" ? [command.rev] : [])), it.state().problem], [[mine ? 10 : 9], null]);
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
  assert.deepEqual([it.text(), it.state().problem, it.state().isStuck, it.page.hasUnsent()], ["ab\nx", "a.txt can only be read here. What you wanted done after that wasn't done.", true, true]);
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
  it.core.on("doc.open", () => reply("0\nab\n", { rev: 2 }));
  it.core.on("doc.edit", () => ({ rev: 3, rebased: false }));
  it.file.retry();
  await it.core.clock.pass(50);
  assert.deepEqual([it.text(), it.edits()], ["0\nab\nx", [[2, "5-0+x"]]]);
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
  assert.deepEqual([it.text(), it.edits().length, it.page.hasUnsent()], ["234ab\nxyz", 2, true], "the save isn't over: what is typed meanwhile is there, and goes after it");
  it.core.finish(it.core.running("doc.save"), refuse("conflict", "Another program changed a.txt."));
  await it.core.clock.pass(20);
  assert.deepEqual([it.edits().length, it.state().problem, it.state().isStuck, it.page.hasUnsent()], [3, "Another program changed a.txt.", false, false]);
});

test("a save that nobody can tell of is said to be that, also once the text is here again", async () => {
  const it = await opened();
  it.core.on("doc.save", () => LATER);
  it.core.on("doc.undo", () => ({ rev: 1 }));
  it.file.save();
  it.file.undo();
  await it.core.clock.pass(5);
  it.core.restart();
  await it.core.clock.pass(3000);
  // (what was to come after it was meant for the text as it would be then)
  assert.deepEqual([it.heard("doc.save"), it.heard("doc.open"), it.heard("doc.undo")], [1, 2, 0]);
  assert.match(it.state().problem!, /Nobody can tell whether that was done/);
  // what was said of a link that wasn't there goes with the next one
  it.core.isDown = true;
  it.browser.cut();
  await it.core.clock.pass(5);
  it.file.save();
  assert.match(it.state().problem!, /there is no link/);
  it.core.isDown = false;
  await it.core.clock.pass(BACK);
  assert.deepEqual([it.state().problem, it.heard("doc.save")], [null, 1]);
  it.core.check();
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
  assert.deepEqual([targets, it.edits()], [Array(2).fill({ kind: "doc", doc: DOC, for_tab: TAB }), [[1, "3-0+x"]]]);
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
  assert.deepEqual([left.state.getState().problem, left.state.getState().layers?.text, it.heard("doc.open"), it.page.hasUnsent()], ["This document was closed.", "ab\nxy", 2, true]);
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
  assert.ok(a.state.layers?.isSent);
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

/** A core that is started anew, and what it says of its files then. The first one is what the tab shows. The page typed `mine` in the
 *  first line of its document `DOC`, and that isn't sent. */
async function startedAnew(path: string, now: Pick<DocRow, "doc" | "path">[], texts: { [doc: string]: string }, before: Views = {}) {
  const { core, browser, page } = await connected({ views: { ...tabs(tab({ ...shows, path })), ...row({ path }) } }), docs = Documents.get(page);
  core.on("doc.open", () => reply("one\ntwo\n"));
  const file = docs.open(DOC, TAB), leaves = file.enters(TAB, true);
  await core.clock.pass(20);
  core.show(before);
  await core.clock.pass(20);
  browser.cut();
  core.isDown = true;
  core.restart();
  file.types([{ at: 3, delete: 0, insert: "mine" }], { from: 7, to: 7 }, core.clock.now);
  core.show({ ...tabs(tab({ ...shows, ...now[0] })), docs: Object.fromEntries(now.map((it) => [it.doc, { ...ROW, ...it }])) });
  core.on("doc.open", ({ target }) => {
    const row = now.find((it) => (target.kind === "doc" ? it.doc === target.doc : target.kind === "path" ? it.path === target.path : it === now[0]));
    if (!row) return refuse("not_found", "It isn't open.");
    return row.doc in texts ? reply(texts[row.doc], { doc: row.doc }) : refuse("not_now", "Not now.");
  });
  core.on("doc.edit", ({ base_rev }) => ({ rev: base_rev + 1, rebased: false }));
  core.on("doc.close", () => ({ closed: true }));
  core.isDown = false;
  await core.clock.pass(BACK);
  const edits = () => core.did.flatMap(({ command }) => (command.type === "doc.edit" ? [[command.doc, ...command.changes.map((it) => `${it.at}-${it.delete}+${it.insert}`)]] : []));
  return { core, page, docs, file, leaves, edits };
}
const whole = (name: string) => `@${"0".repeat(32)}/${name}`;

test("a core that was started anew has another document of the file: what wasn't sent goes there by itself if that is the same path, whatever its name was before", async () => {
  // the file has another name by now, and another file has the old one, in the same tab too
  const [a, b] = [whole("a.txt"), whole("b.txt")], renamed: Views = { docs: { [DOC]: { ...ROW, path: b } } };
  const it = await startedAnew(a, [{ doc: "doc_2", path: a }, { doc: "doc_3", path: b }], { doc_2: "other", doc_3: "zero\none\ntwo\n" }, renamed);
  assert.deepEqual([it.edits(), it.file.now.doc, it.file.state.getState().layers?.text], [[["doc_3", "8-0+mine"]], "doc_3", "zero\nonemine\ntwo\n"]);
  assert.equal(it.file.state.getState().selection.to, 12, "the caret, too");
  assert.deepEqual([it.docs.all.getState(), it.page.hasUnsent()], [[it.file.now], false]);
  it.leaves();
  await it.core.clock.pass(20);
  assert.equal(it.docs.all.getState().length, 0);
  it.core.check();
});

test("what was typed under a bare name, or where the file has changed so much, waits for the user: nothing is sent, and they say where it goes", async () => {
  const it = await startedAnew(FILE, [{ doc: "doc_2", path: FILE }], { doc_2: "zero\none\ntwo\n" }), now = it.docs.open("doc_2", TAB);
  now.enters(TAB, true);
  await it.core.clock.pass(20);
  assert.notEqual(now, it.file);
  assert.deepEqual([isDraft(it.file), it.file.state.getState().layers?.text, now.state.getState().layers?.text, it.edits()], [true, "onemine\ntwo\n", "zero\none\ntwo\n", []]);
  assert.deepEqual([await it.docs.settled(TAB), it.page.hasUnsent()], [false, true], "not all that was typed in this tab is there");
  // the user says that it is this file: it goes where it was typed
  assert.equal(await it.file.goesInto(now, true), true);
  await it.core.clock.pass(20);
  assert.deepEqual([now.state.getState().layers?.text, it.edits(), it.docs.all.getState(), it.page.hasUnsent()], ["zero\nonemine\ntwo\n", [["doc_2", "8-0+mine"]], [now], false]);
  it.core.check();
  // the same path, and there is nothing left of what it was typed beside: both are there
  const path = whole("a.txt");
  for (const text of ["ABC", "x".repeat(3000)]) {
    const other = await startedAnew(path, [{ doc: "doc_2", path }], { doc_2: text }), { layers, mine } = other.file.state.getState();
    assert.deepEqual([layers?.text, mine, other.edits(), other.page.hasUnsent()], [text, "onemine\ntwo\n", [], true]);
    other.core.check();
  }
});

test("a tab whose document isn't open yet: the core opens it, and it is the same one once the tab says which", async () => {
  const { core, page } = await connected({ views: tabs(tab({ ...shows, doc: undefined })) }), docs = Documents.get(page);
  core.on("doc.open", () => reply("ab"));
  const file = docs.open(undefined, TAB);
  file.enters(TAB, true);
  // (its colours can be there before the page knows its name)
  core.say({ type: "doc.syntax", doc: DOC, rev: 1, runs: [2 * 16 + 2] });
  await core.clock.pass(20);
  core.show({ ...tabs(tab(shows)), ...row() });
  await core.clock.pass(20);
  assert.equal(docs.open(DOC, TAB), file);
  assert.deepEqual([core.did.flatMap(({ command }) => (command.type === "doc.open" ? [command.target] : [])), file.state.getState().layers?.text, file.doc], [[{ kind: "tab", tab: TAB }], "ab", DOC]);
  core.check();
});

test("a page that lets go of a document while another screen of it is still opening opens it again for that one", async () => {
  const { core, page } = await connected({ views: tabs(tab({ ...shows, doc: undefined })) }), docs = Documents.get(page), order: string[] = [];
  core.on("doc.open", () => LATER);
  core.on("doc.close", () => (order.push("close"), { closed: false }));
  const leaves = docs.open(undefined, TAB).enters(TAB, false), read = docs.reads(whole("a.txt"));
  read.enters(null, false);
  await core.clock.pass(5);
  leaves();
  const [first, second] = core.runningAll("doc.open");
  core.finish(first, reply("ab"));
  await core.clock.pass(20);
  assert.deepEqual(order, ["close"]);
  core.on("doc.open", () => (order.push("open"), reply("abc", { rev: 2 })));
  core.finish(second, reply("ab"));
  await core.clock.pass(20);
  assert.deepEqual([order, read.state.getState().layers?.text], [["close", "open"], "abc"]);
  core.check();
});

test("while the text is on its way only so much is kept of what others write: then it is asked for once more", async () => {
  for (const [patches, opens] of [[1000, 1], [1001, 2]]) {
    const it = await opened("ab"), before = it.heard("doc.open");
    it.core.on("doc.open", () => LATER);
    it.core.say({ type: "doc.anew", doc: DOC, rev: 2 });
    await it.core.clock.pass(20);
    for (let n = 1; n <= patches; n++) it.core.say({ type: "doc.patch", doc: DOC, rev: 2 + n, by: "9", changes: [{ at: 0, delete: 0, insert: "x" }] });
    await it.core.clock.pass(2000); // (each message takes its time)
    const text = `${"x".repeat(patches)}ab`;
    it.core.on("doc.open", () => reply(text, { rev: 2 + patches }));
    it.core.finish(it.core.running("doc.open"), reply("ab", { rev: 2 }));
    await it.core.clock.pass(50);
    assert.deepEqual([it.text()!.length, it.text() === text, it.heard("doc.open") - before], [text.length, true, opens]);
    it.core.check();
  }
});

test("a document number from a lost store cannot identify another file", async () => {
  const { core, all: [a] } = await writers(1, "ab");
  const epoch = a.page.shown.getState().welcome!.store_epoch;
  core.restart({ store: false });
  await core.clock.pass(5);
  a.types("x");

  // Another page opens the other file before this page comes back.
  core.files([{ tab: TAB, path: "/home/ada/b.txt", text: "ab" }]);
  core.show(tabs(tab({ ...shows, path: "b.txt", doc: undefined })));
  const b = await Writer.on(core, 2);
  await core.clock.pass(50);
  assert.equal(b.file.doc, DOC, "the new store starts counting again");
  assert.notEqual(b.page.shown.getState().welcome!.store_epoch, epoch);

  await core.clock.pass(BACK);
  assert.equal(await textAt(core), "ab", "nothing from a.txt went into b.txt");
  assert.equal(a.page.hasUnsent(), true);
  assert.ok(Documents.get(a.page).all.getState().some((file) => {
    const { mine, layers } = file.state.getState();
    return (mine ?? layers?.text) === "xab";
  }));
  core.check();
});

test("undo of a deletion already done by another writer leaves the previous step alone", async () => {
  const { core, all: [a, b] } = await writers(2, "ab");
  a.browser.stall(20);
  a.goes(0);
  a.types("x");
  await turn();
  assert.ok(a.state.layers?.isSent);

  // A new step, far from x. Its undo is already queued.
  a.goes(3);
  a.types("", 1);
  a.file.undo();

  // The other writer gets the deletion in first.
  b.goes(2);
  b.types("", 1);
  await core.clock.pass(10);
  assert.equal(a.text, "xa");
  await core.clock.pass(500);
  assert.equal(await textAt(core), "xa");
  assert.equal(a.text, "xa");
  assert.equal(b.text, "xa");
  assert.equal(a.page.hasUnsent(), false);
  core.check();
});

test("a refused undo is not silently reported as success by the save behind it", async () => {
  const it = await opened("ab");
  it.core.on("doc.undo", () => LATER);
  it.core.on("doc.save", ({ rev }) => ({ saved: rev, disk: "11".repeat(32) }));
  it.file.undo();
  await it.core.clock.pass(5);
  it.file.save();
  it.core.finish(it.core.running("doc.undo"),
    refuse("not_now", "Too much was written since for this to be taken back."));
  await it.core.clock.pass(50);
  assert.match(it.state().problem ?? "", /Too much was written since/);
  assert.equal(it.text(), "ab");
  it.core.check();
});

test("a path reader whose known id vanished before its first text follows the successful path open", async () => {
  const path = whole("a.txt");
  const { core, page } = await connected({ views: row({ path, tabs: [] }) });
  const docs = Documents.get(page);
  const reader = docs.reads(path);
  assert.equal(reader.doc, DOC);
  core.show({ docs: {} });
  await core.clock.pass(10);
  core.on("doc.open", ({ target }) => target.kind === "doc"
    ? refuse("not_found", "It isn't open.")
    : reply("the replacement", { doc: "doc_2" }));
  core.on("doc.close", () => ({ closed: true }));
  const leave = reader.enters(null, false);
  await core.clock.pass(100);
  assert.equal(reader.state.getState().layers?.text, "the replacement");
  assert.equal(reader.state.getState().problem, null);
  assert.equal(reader.now.doc, "doc_2");
  assert.equal(docs.all.getState().length, 1);
  assert.equal(core.heard.filter((it) =>
    it.type === "command" && it.command.type === "doc.close").length, 0);
  leave();
  await core.clock.pass(20);
  assert.equal(docs.all.getState().length, 0);
  core.check();
});

test("the bound on waiting patches counts UTF-8 bytes, not JavaScript character positions", async () => {
  const it = await opened("ab");
  const before = it.heard("doc.open");
  it.core.on("doc.open", () => LATER);
  it.core.say({ type: "doc.anew", doc: DOC, rev: 2 });
  await it.core.clock.pass(20);
  const insert = "日".repeat(340_000);
  assert.ok(Buffer.byteLength(insert) < 1 << 20);
  assert.ok(9 * Buffer.byteLength(insert) > 8 << 20);
  for (let n = 1; n <= 9; n++) {
    it.core.say({ type: "doc.patch", doc: DOC, rev: 2 + n,
      by: "9", changes: [{ at: 0, delete: 0, insert }] });
  }
  await it.core.clock.pass(100);
  it.core.on("doc.open", () => reply(insert.repeat(9) + "ab", { rev: 11 }));
  it.core.finish(it.core.running("doc.open"), reply("ab", { rev: 2 }));
  await it.core.clock.pass(500);
  assert.equal(it.heard("doc.open") - before, 2);
  assert.equal(it.text(), insert.repeat(9) + "ab");
  // and what was taken in counts no more
  for (let rev = 12; rev <= 20; rev++) it.core.say({ type: "doc.patch", doc: DOC, rev, by: "9", changes: [{ at: 0, delete: Buffer.byteLength(insert), insert }] });
  await it.core.clock.pass(100);
  assert.deepEqual([it.heard("doc.open") - before, it.state().layers?.rev], [2, 20]);
  it.core.check();
});

test("a step that others took something of is one, also if the user deletes the rest of it themselves", async () => {
  const { core, all: [a, b] } = await writers(2, "ab");
  a.browser.stall(20);
  a.goes(0);
  a.types("x");
  await turn();
  a.goes(3);
  a.types("z", 1);
  b.goes(2);
  b.types("", 1);
  await core.clock.pass(10);
  assert.deepEqual([a.text, a.state.layers?.isSent], ["xaz", true]);
  a.types("", 1);
  a.file.undo();
  await core.clock.pass(500);
  assert.deepEqual([a.text, await textAt(core), a.state.problem], ["xa", "xa", null]);
  a.file.undo();
  await core.clock.pass(100);
  assert.equal(a.text, "a");
  core.check();
});

test("a page lets go of a document only on the link that had it", async () => {
  const { core, all: [a] } = await writers(1, "ab"), docs = Documents.get(a.page), closes = () => core.heard.filter((it) => it.type === "command" && it.command.type === "doc.close").length;
  a.browser.stall(20);
  a.leaves();
  await core.clock.pass(5);
  a.browser.cut();
  a.browser.stall(0);
  const again = docs.open(DOC, TAB), leave = again.enters(TAB, true);
  await core.clock.pass(BACK);
  assert.deepEqual([closes(), again.state.getState().layers?.text, docs.all.getState().length], [0, "ab", 1], "it has another one there by now");
  leave();
  await core.clock.pass(50);
  assert.equal(closes(), 1);
  core.check();
});

test("a step that the whole text has already is a step all the same: an undo behind it takes back no other one", async () => {
  const { core, all: [a, b] } = await writers(2, "ab");
  a.types("x");
  await core.clock.pass(1500);
  a.browser.cut();
  a.goes(3);
  a.types("", 1);
  b.goes(3);
  b.types("", 1);
  await core.clock.pass(BACK);
  for (const text of ["xa", "a"]) {
    a.file.undo();
    await core.clock.pass(50);
    assert.deepEqual([a.text, await textAt(core)], [text, text]);
  }
});

test("behind a word that isn't finished nothing is noted, and a core that was started anew gets it only when the user says so", async () => {
  const { core, all: [a] } = await writers(1, "ab\ncd\n");
  a.file.keeps([{ at: 1, delete: 0, insert: "日" }], { from: 2, to: 2 });
  a.file.save();
  assert.equal(a.state.layers?.list.length, 1);
  core.restart();
  await core.clock.pass(BACK);
  assert.deepEqual([a.text, a.state.isParked, await textAt(core)], ["a日b\ncd\n", true, "ab\ncd\n"]);
  a.file.retry();
  await core.clock.pass(50);
  assert.equal(await textAt(core), "a日b\ncd\n");
  // and if the text that comes has it already, nothing is left to be said of it
  const b = await Writer.on(core, 2);
  await core.clock.pass(50);
  a.file.keeps([{ at: 2, delete: 0, insert: "本" }], { from: 3, to: 3 });
  a.browser.cut();
  b.goes(2);
  b.types("本");
  await core.clock.pass(BACK);
  assert.deepEqual([a.text, a.state.isParked, a.page.hasUnsent()], ["a日本b\ncd\n", false, false]);
});

test("two texts of one file whose core lost its store go into its new document, each once, also one that couldn't before", async () => {
  const path = whole("a.txt"), it = await startedAnew(path, [{ doc: "doc_2", path }], {}), { core, file: draft } = it;
  assert.ok(isDraft(draft));
  core.on("doc.open", () => reply("one\ntwo\n", { doc: "doc_2" }));
  const shown = it.docs.open("doc_2", TAB);
  shown.enters(TAB, true);
  await core.clock.pass(50);
  core.restart({ store: false });
  shown.types([{ at: 7, delete: 0, insert: "x" }], { from: 8, to: 8 }, core.clock.now);
  core.show({ ...tabs(tab({ ...shows, path, doc: undefined })), docs: {} });
  core.on("doc.open", () => reply("one\ntwo\n", { doc: "doc_3" }));
  await core.clock.pass(BACK);
  assert.deepEqual([it.docs.all.getState().length, shown.now.state.getState().layers?.text, it.page.hasUnsent()], [1, "onemine\ntwox\n", false]);
  assert.equal(draft.now, shown.now);
});
