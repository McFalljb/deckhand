// The replica's web tree (state.ts) and the terminal text size keys (app/ctx.ts).

import { test } from "node:test";
import assert from "node:assert/strict";
import { Store } from "../src/state.ts";

test("web tree: keyed rows, a key alone is a top-level row, a delta changes one row", () => {
  const s = new Store();
  s.applyFull({ version: 1, state: {
    projects: { projects: [{ id: 7, group: "projects", machine: 0 }, { id: 9, group: "projects", machine: 0 }] },
    webtree: ["7", ["9", 1, 0, 1]],
    "webp:7": { id: 7, name: "alpha", path: "/a", pin: 0, hidden: false },
    "webp:9": { id: 9, name: "beta", path: "/a/b", pin: -1, hidden: false },
    "websl:7": ["s1"], "webs:7:s1": { label: "first", open: 0, pin: -1, hidden: false, dot: "none", claude: false, codex: false, modified: 0 },
  } });
  const t = s.webTree;
  assert.deepEqual(t.map((r) => [r.key, r.name, r.depth, r.forced]), [["7", "alpha", 0, false], ["9", "beta", 1, true]]);
  assert.equal(s.webSessions(7)?.[0].label, "first");
  assert.equal(s.webSessions(9), null); // not listed: the page shows "Loading…"
  assert.equal(s.webTree, t, "the same rows while nothing changed");
  s.applyDelta({ version: 2, sections: { "webp:9": { id: 9, name: "beta2", path: "/a/b", pin: -1, hidden: false } } });
  assert.equal(s.webTree[1].name, "beta2");
});

import { textSizeKey } from "../src/app/ctx.ts";

test("terminal text size keys: ⌘= ⌘- ⌘0 on a Mac, Ctrl+Shift elsewhere; nothing else", () => {
  const mac = /Mac|iPhone|iPad/.test(navigator.platform);
  const k = (code: string, o: object = {}) => ({ code, metaKey: mac, ctrlKey: !mac, shiftKey: !mac, altKey: false, ...o }) as KeyboardEvent;
  assert.equal(textSizeKey(k("Equal")), 1);
  assert.equal(textSizeKey(k("Minus")), -1);
  assert.equal(textSizeKey(k("Digit0")), 0);
  assert.equal(textSizeKey(k("KeyK")), null);
  assert.equal(textSizeKey(k("Equal", { altKey: true })), null);
  assert.equal(textSizeKey(k("Equal", { metaKey: false, ctrlKey: false, shiftKey: false })), null, "no modifier: the terminal's");
  assert.equal(textSizeKey(k("Equal", mac ? { ctrlKey: true } : { shiftKey: false })), null, "Ctrl alone is the terminal's");
});
