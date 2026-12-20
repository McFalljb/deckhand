import { test } from "node:test";
import assert from "node:assert/strict";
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
