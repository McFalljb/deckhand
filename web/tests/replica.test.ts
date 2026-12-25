// The page's copy of the views (src/net/replica.ts) is what `Replica` in the protocol crate is, whatever comes. That
// one makes the cases, and a Rust test holds the file to it: crates/deckhand-protocol/src/replica_cases.rs.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import type { ViewDelta, ViewFull, ViewLarge, ViewName, ViewRev, Views } from "../src/net/protocol.ts";
import { compareSerials, covers, delta, full, NOTHING, SHAPES, VIEW_NAMES, type Replica } from "../src/net/replica.ts";
import { Channels, type Payload } from "../src/net/streams.ts";
import { textOf } from "../src/net/frames.ts";

/** `views`: what is there after a change that is taken. */
type Step = { how: string; taken: boolean; covers: [ViewRev, boolean][]; full?: ViewFull; large?: ViewLarge; bytes?: string; delta?: ViewDelta; views?: Views };
type Case = { of: ViewName[]; steps: Step[] };
const cases: Case[] = JSON.parse(readFileSync(join(import.meta.dirname, "replica.cases.json"), "utf8"));

/** The bytes of a stream as they come over the link, and what the page makes of them. */
function received(of: ViewLarge["views"], bytes: Uint8Array, max = 1 << 28): Payload {
  const channels = new Channels(() => false);
  let got: Payload | undefined;
  channels.receive(of, max, (payload) => (got = payload));
  for (let at = 0; at < bytes.length; at += 1000) channels.frame({ kind: "data", channel: of.channel, offset: at, bytes: bytes.subarray(at, at + 1000) });
  assert.equal(got, undefined, "nothing before the end");
  channels.frame({ kind: "close", channel: of.channel });
  return got!;
}

test("the copy of the views is what the core's own is, after every step of every case", () => {
  const seen = new Set<string>();
  for (const [n, it] of cases.entries()) {
    let replica: Replica = NOTHING;
    for (const [at, step] of it.steps.entries()) {
      const before = replica, kept = JSON.stringify(before);
      if (step.full) replica = full(replica.views, step.full);
      else if (step.delta) replica = delta(replica, step.delta);
      else {
        const payload = received(step.large!.views, new TextEncoder().encode(step.bytes));
        assert.ok(payload.end === "whole", "the hash is the one that Rust worked out");
        replica = full(replica.views, { at: step.large!.at, views: JSON.parse(textOf(payload.bytes)) });
      }
      const what = `case ${n} (${it.of}), step ${at}: ${step.how}`;
      const whole = step.full?.views ?? (step.bytes === undefined ? step.views : JSON.parse(step.bytes));
      assert.deepEqual(replica, step.taken ? { at: (step.full ?? step.large ?? step.delta)!.at, views: whole } : { at: null, views: {} }, what);
      for (const [needed, is] of step.covers) assert.equal(covers(replica, needed), is, `${what}: ${JSON.stringify(needed)}`);
      assert.equal(JSON.stringify(before), kept, `${what}: what a screen holds is never changed`);
      for (const view of it.of) seen.add(`${view} ${step.how}`);
    }
  }
  for (const view of VIEW_NAMES) for (const how of ["Full", "Change", "Goes", "Comes", "Large", "FullOfAnotherRun", "AfterAGap", "OfAViewNotAskedFor"]) assert.ok(seen.has(`${view} ${how}`), `${view}: ${how}`);
});

test("a row that didn't move stays the same object, also when everything comes whole again", () => {
  const row = (title: string) => ({ row: "doc_1", title, tabs: [1, 2] });
  const views = (one: string, two: string) => ({ docs: { doc_1: row(one), doc_2: row(two) }, start: { a: [1], b: { c: 2 } } }) as unknown as Views;
  const at = (rev: number) => ({ epoch: "3", rev });
  const first = full({}, { at: at(1), views: views("one", "two") });
  const moved = delta(first, { after: 1, at: at(2), moved: { docs: { doc_2: row("zwei") } } as never });
  assert.equal(moved.views.docs!.doc_1, first.views.docs!.doc_1);
  assert.equal(moved.views.start, first.views.start);
  const again = full(moved.views, { at: at(9), views: views("one", "drei") });
  assert.equal(again.views.docs!.doc_1, first.views.docs!.doc_1);
  assert.equal(again.views.start, first.views.start);
  assert.deepEqual(again.views, views("one", "drei"));
});

test("a key can be any word, and a view of a later build is left out", () => {
  const one = full({}, { at: { epoch: "1", rev: 1 }, views: JSON.parse('{"recoverable":{"__proto__":{"a":1},"b":{"a":2}},"later":{"x":1}}') });
  assert.deepEqual(Object.keys(one.views), ["recoverable"]);
  assert.deepEqual(Object.keys(one.views.recoverable!), ["__proto__", "b"]);
  const two = delta(one, { after: 1, at: { epoch: "1", rev: 2 }, moved: JSON.parse('{"recoverable":{"b":null,"constructor":{"a":3}},"later":{"x":2}}') });
  assert.equal(JSON.stringify(two.views), '{"recoverable":{"__proto__":{"a":1},"constructor":{"a":3}}}');
  const three = delta(two, { after: 2, at: { epoch: "1", rev: 3 }, moved: JSON.parse('{"recoverable":{"__proto__":null}}') });
  assert.equal(JSON.stringify(three.views), '{"recoverable":{"constructor":{"a":3}}}');
});

test("serials are compared as numbers", () => {
  const rising = ["0", "2", "9", "10", "9007199254740993", "9007199254740994", "9999999999999999999"];
  for (const [i, a] of rising.entries()) for (const [j, b] of rising.entries()) assert.equal(Math.sign(compareSerials(a, b)), Math.sign(i - j), `${a} ${b}`);
  assert.equal(Object.keys(SHAPES).length, VIEW_NAMES.length);
});
