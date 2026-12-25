// What a page has of a document (src/page/doc/document.ts) and what the core has come to one text, whatever crosses on the
// way or is lost with a link. Nothing that somebody typed is missing then, or there twice. The core is the real one, with its
// real documents: order of edits, undo and all.

import assert from "node:assert/strict";
import { test } from "node:test";
import fc from "fast-check";
import { given } from "../src/page/doc/text.ts";
import { turn } from "./browser.ts";
import { DOC, letter, isLetter, textAt, writers } from "./writers.ts";

const BACK = 20_000; // however long the page waits before it dials again

type Step = { who: number; does: "types" | "erases" | "goes" | "enter" | "waits" | "waitsLong" | "cut" | "cutSilently" | "slow" | "anew" | "undoes" | "redoes"; n: number };
const step = (...does: [number, Step["does"]][]) => fc.record({ who: fc.nat(1), does: fc.oneof(...does.map(([weight, it]) => ({ weight, arbitrary: fc.constant(it) }))), n: fc.nat(30) });
const TYPING: [number, Step["does"]][] = [[8, "types"], [3, "erases"], [4, "goes"], [1, "enter"], [8, "waits"], [1, "waitsLong"]];
const TROUBLE: [number, Step["does"]][] = [[2, "cut"], [1, "cutSilently"], [1, "slow"], [2, "anew"]];

/** Plays it. What each typed and what nobody has erased. */
async function play(steps: readonly Step[], text: string, seen: { [what: string]: number }) {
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
    for (const one of all) one.check();
  }
  all.forEach((it) => it.browser.stall(0));
  await core.clock.pass(BACK);
  // (a link that was lost without a word is found out only when something is asked of it)
  all.forEach((it) => it.browser.look(true));
  await core.clock.pass(BACK);
  const end = await textAt(core);
  for (const it of all) {
    assert.deepEqual([it.state.problem, it.state.mine, it.file.holds], [null, null, false], JSON.stringify(it.state));
    assert.equal(given(it.text), end, "one text for everybody");
    it.check();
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
