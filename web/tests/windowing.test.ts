// The windowed list's slice (src/app/windowing.ts): the rows in view plus a margin.

import { test } from "node:test";
import assert from "node:assert/strict";
import { windowSlice } from "../src/app/windowing.ts";

const rows = (n: number) => Array.from({ length: n }, () => ({ h: 10 }));

test("only the rows in range, spacers for the rest", () => {
  const s = windowSlice(rows(100), 200, 300);
  assert.deepEqual(s.map((p) => p.i), Array.from({ length: 12 }, (_, k) => 19 + k));
  assert.equal(s[0].before, 190);
  assert.equal(s.at(-1)!.after, 100 * 10 - 310);
});

test("every row's height is accounted for exactly once", () => {
  const s = windowSlice(rows(100), 400, 500);
  assert.equal(s.reduce((a, p) => a + p.before + 10, 0) + s.at(-1)!.after, 1000);
});
