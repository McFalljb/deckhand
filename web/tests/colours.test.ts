// The colours of a text that somebody types in (src/page/doc/colours.ts): each letter has the colour that the core gave it, or
// none, and never that of another one.

import assert from "node:assert/strict";
import { test } from "node:test";
import fc from "fast-check";
import type { DocSyntax } from "../src/net/protocol.ts";
import { after as moved, COLOURED_MAX, over, said, type Colours } from "../src/page/doc/colours.ts";
import { fresh, hears, sends, types, wasTaken, type Layers } from "../src/page/doc/layers.ts";
import type { Edit } from "../src/page/doc/edits.ts";
import { seeded } from "./seeds.ts";
import { DOC, letter, writers } from "./writers.ts";

const syntax = (rev: number, more: Partial<DocSyntax>): DocSyntax => ({ doc: DOC, rev, ...more });
/** The colour that a letter has whenever the core sees it. */
const colourOf = (one: string) => 1 + (one.charCodeAt(0) % 15);
const runs = (text: string) => [...text].map((one) => 16 + colourOf(one));
/** Each letter in its colour or in none. How many have one. */
function fits(text: string, tokens: Uint8Array | null): number {
  if (!tokens) return 0;
  assert.equal(tokens.length, text.length);
  [...text].forEach((one, at) => assert.ok(tokens[at] === 0 || tokens[at] === colourOf(one), `${one} at ${at} has the colour of another letter`));
  return tokens.filter((it) => it > 0).length;
}

test("colours come whole or as a part of those before, and one that isn't of those changes nothing", () => {
  const all = said(null, syntax(1, { runs: [3 * 16 + 2, 16, 2 * 16 + 5] }))!;
  assert.deepEqual([...all.tokens!], [2, 2, 2, 0, 5, 5]);
  const part = said(all, syntax(3, { runs: [2 * 16 + 7], splice: { base: 1, at: 1, delete: 3 } }))!;
  assert.deepEqual([part.rev, ...part.tokens!], [3, 2, 7, 7, 5, 5]);
  assert.equal(said(all, syntax(3, { runs: [], splice: { base: 2, at: 0, delete: 0 } })), all, "of others");
  assert.equal(said(all, syntax(3, { runs: [], splice: { base: 1, at: 5, delete: 2 } })), all, "more than there is");
  assert.equal(said(null, syntax(3, { runs: [], splice: { base: 1, at: 0, delete: 0 } })), null);
  assert.equal(said(part, syntax(2, { runs: [] })), part, "older");
  assert.deepEqual(said(part, syntax(4, {})), { rev: 4, tokens: null });
  assert.deepEqual(said(null, syntax(1, { runs: [(COLOURED_MAX + 1) * 16] })), { rev: 1, tokens: null }, "too much of it");
  assert.equal(moved(new Uint8Array(COLOURED_MAX), [{ at: 0, delete: 0, insert: "x" }]), null);
});

test("whatever is typed and comes in between, no letter has the colour of another one", () => {
  const step = fc.record({ does: fc.constantFrom("type", "type", "send", "taken", "theirs", "colours", "colours", "part"), at: fc.nat(20), gone: fc.nat(2) });
  let painted = 0, moves = 0;
  for (const how of seeded(1000)) fc.assert(
    fc.property(fc.array(step, { maxLength: 30, size: "max" }), (steps) => {
      let layers: Layers = fresh([0, 1, 2, 3].map(letter).join(""), 1), next = 4, base: Colours | null = null, before = layers.core;
      for (const { does, at, gone } of steps) {
        const edit = (of: string): Edit[] => [{ at: Math.min(at, of.length), delete: Math.min(gone, of.length - Math.min(at, of.length)), insert: letter(next++) }];
        if (does === "type") layers = types(layers, edit(layers.text), 1);
        else if (does === "send" && !layers.isSent && layers.list.length) layers = sends(layers);
        else if (does === "taken" && layers.isSent) layers = wasTaken(layers, layers.rev + 1);
        else if (does === "theirs") layers = hears(layers, edit(layers.core), "9", "5").layers;
        else if (does === "colours") [base, before] = [said(base, syntax(layers.rev, { runs: runs(layers.core) })), layers.core];
        else if (does === "part" && base?.rev === layers.rev - 1) {
          // only what is another text since then
          let same = 0;
          while (same < before.length && before[same] === layers.core[same]) same++;
          [base, before] = [said(base, syntax(layers.rev, { runs: runs(layers.core.slice(same)), splice: { base: base.rev, at: same, delete: before.length - same } })), layers.core];
        }
        if (base) painted += fits(layers.text, over(base, layers));
        if (base && layers.list.length > (layers.isSent ? 1 : 0)) moves++;
      }
    }),
    how,
  );
  assert.ok(painted > 1000 && moves > 1000, `${painted}, ${moves}`);
});

test("in an open document old colours go along with their letters, and new ones wait for the text that they are of", async () => {
  const { core, all: [a, b] } = await writers(2, [0, 1, 2, 3].map(letter).join(""));
  const colours = () => a.state.colours && [...a.state.colours];
  const own = (text: string) => [...text].map(colourOf);
  const start = a.text;
  core.say({ type: "doc.syntax", ...syntax(0, { runs: runs(start) }) });
  await core.clock.pass(10);
  assert.deepEqual(colours(), own(start));
  a.goes(2);
  a.types(letter(10));
  const moved = [...own(start.slice(0, 2)), 0, ...own(start.slice(2))];
  assert.deepEqual(colours(), moved, "at once");
  b.goes(0);
  // those of the next text overtake the answer that says that this is it
  a.browser.holds("everything");
  core.say({ type: "doc.syntax", ...syntax(1, { runs: [16 + colourOf(letter(10))], splice: { base: 0, at: 2, delete: 0 } }) });
  await core.clock.pass(10);
  assert.deepEqual(colours(), moved);
  a.browser.holds("nothing");
  await core.clock.pass(20);
  assert.deepEqual(colours(), own(a.text));
  // somebody else's letter has none, and the rest keep theirs
  b.types(letter(11));
  await core.clock.pass(20);
  assert.deepEqual(colours(), [0, ...own(a.text.slice(1))]);
  core.say({ type: "doc.syntax", ...syntax(2, {}) });
  await core.clock.pass(20);
  assert.deepEqual([colours(), a.state.isPlain], [null, true]);
});
