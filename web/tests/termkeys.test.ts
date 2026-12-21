// A terminal surface's helpers that need no DOM: the "↓ Newest" scroll-back state, the key bar's
// sequences and Paste (src/termkeys.ts), what covers a terminal (app/ctx.ts), reopening a stream
// after Restart (state.ts ReopenGuard), and the SHA-256 the web editor's Overwrite sends
// (src/sha256.ts).

import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fc from "fast-check";
import {
  AT_BOTTOM,
  arrowSeq,
  COMPOSER_MAX_HEIGHT,
  COMPOSER_MIN_HEIGHT,
  composeSend,
  composerHeight,
  insertTextAt,
  isComposerSendKey,
  newestButtonLabel,
  nextScrollBackState,
  quickReplyKeys,
  keybarKeys,
  readClipboardForPaste,
  SHIFT_TAB,
  TabMemo,
} from "../src/termkeys.ts";
import { covering, paletteKey } from "../src/app/ctx.ts";
import { REOPEN_TRIES, ReopenGuard } from "../src/state.ts";
import { scrollBackOutputLines } from "../src/termtext.ts";
import { sha256Hex } from "../src/sha256.ts";

test("scroll-back: scrolled up counts new output; back at the bottom, an alternate screen or a reset clears it", () => {
  let s = AT_BOTTOM;
  assert.equal(nextScrollBackState(s, { kind: "output", lines: 5 }), AT_BOTTOM);
  assert.equal(nextScrollBackState(s, { kind: "scroll", baseY: 50, viewportY: 50, alternate: false }), AT_BOTTOM);
  s = nextScrollBackState(s, { kind: "scroll", baseY: 50, viewportY: 20, alternate: false });
  assert.deepEqual(s, { scrolledUp: true, newOutput: 0 });
  assert.equal(newestButtonLabel(s), "↓ Newest");
  s = nextScrollBackState(s, { kind: "output", lines: 3 });
  assert.deepEqual(s, { scrolledUp: true, newOutput: 3 });
  assert.equal(newestButtonLabel(s), "↓ Newest · 3");
  assert.equal(nextScrollBackState(s, { kind: "output", lines: 0 }), s);
  assert.equal(nextScrollBackState(s, { kind: "output" }), s);
  assert.equal(nextScrollBackState(s, { kind: "scroll", baseY: 53, viewportY: 20, alternate: false }), s);
  s = nextScrollBackState(s, { kind: "output", lines: 120 });
  assert.equal(newestButtonLabel(s), "↓ Newest · 99+");
  assert.deepEqual(nextScrollBackState(s, { kind: "scroll", baseY: 0, viewportY: 0, alternate: true }), AT_BOTTOM);
  assert.deepEqual(nextScrollBackState(s, { kind: "scroll", baseY: 173, viewportY: 173, alternate: false }), AT_BOTTOM);
  assert.deepEqual(nextScrollBackState(s, { kind: "reset" }), AT_BOTTOM);
  for (const [b0, b1, cap, nl, want] of [[100, 100, 5000, 0, 0], [100, 100, 5000, 3, 0], [100, 104, 5000, 4, 4], [5000, 5000, 5000, 0, 0], [5000, 5000, 5000, 2, 2]]) {
    assert.equal(scrollBackOutputLines(b0, b1, cap, nl), want);
  }
});

test("key bar: arrows as the program's cursor mode asks, sticky Ctrl/Alt as xterm modifiers; Shift+Tab", () => {
  for (const d of ["A", "B", "C", "D"] as const) {
    assert.equal(arrowSeq(d, { ctrl: false, alt: false }, false), `\x1b[${d}`);
    assert.equal(arrowSeq(d, { ctrl: false, alt: false }, true), `\x1bO${d}`);
    assert.equal(arrowSeq(d, { ctrl: true, alt: false }, true), `\x1b[1;5${d}`);
    assert.equal(arrowSeq(d, { ctrl: false, alt: true }, false), `\x1b[1;3${d}`);
    assert.equal(arrowSeq(d, { ctrl: true, alt: true }, false), `\x1b[1;5${d}`, "Ctrl wins");
  }
  assert.equal(SHIFT_TAB, "\x1b[Z");
});

test("key bar Paste: the clipboard's text, or why not (not connected, no secure context, blocked, empty)", async () => {
  const deny = async (): Promise<string> => {
    throw new Error("NotAllowedError");
  };
  assert.deepEqual(await readClipboardForPaste({ readText: async () => "hello world", secureContext: true, attached: true }), { kind: "pasted", text: "hello world" });
  assert.deepEqual(await readClipboardForPaste({ readText: async () => "", secureContext: true, attached: true }), { kind: "empty", message: "Clipboard is empty." });
  assert.deepEqual(await readClipboardForPaste({ readText: async () => "x", secureContext: true, attached: false }), { kind: "empty", message: "Terminal is not connected." });
  for (const r of [await readClipboardForPaste({ readText: null, secureContext: false, attached: true }), await readClipboardForPaste({ readText: deny, secureContext: true, attached: true })]) {
    assert.equal(r.kind, "fallback");
    assert.match(r.kind === "fallback" ? r.message : "", /phone's Paste/);
  }
});

test("covering: any of the page's sheets, drawers or the palette is over the terminal; none, nothing", () => {
  const none = { overlay: { link: null, copy: null, select: null, closing: null }, drawer: "" as const, palette: null };
  assert.equal(covering(none), false);
  for (const o of [{ link: "https://x" }, { copy: "" }, { copy: "t" }, { select: "" }, { select: "all" }, { closing: { type: "close_tab", tab_id: 1 } }]) assert.equal(covering({ ...none, overlay: { ...none.overlay, ...o } }), true, JSON.stringify(o));
  assert.equal(covering({ ...none, drawer: "tabs" }), true);
  assert.equal(covering({ ...none, palette: "" }), true);
});

test("the palette's keys: \u2318K on a Mac; elsewhere Ctrl+K, but Ctrl+Shift+K in a terminal (Ctrl+K is the shell's)", () => {
  const mac = /Mac|iPhone|iPad/.test(navigator.platform);
  const k = (o: object = {}) => ({ code: "KeyK", metaKey: mac, ctrlKey: !mac, shiftKey: false, altKey: false, ...o }) as KeyboardEvent;
  assert.equal(paletteKey(k(), false), true);
  assert.equal(paletteKey(k(), true), mac);
  if (!mac) assert.equal(paletteKey(k({ shiftKey: true }), true), true);
  assert.equal(paletteKey(k({ code: "KeyJ" }), false), false);
  assert.equal(paletteKey(k({ metaKey: false, ctrlKey: false }), false), false, "typing a k");
});

test("ReopenGuard: a restarted tab reattaches, capped (no loop); exited resets the cap", () => {
  const g1 = new ReopenGuard();
  assert.equal(g1.want("running", true), true);
  g1.live();
  assert.equal(g1.want("exited", true), false);
  assert.equal(g1.want("running", true), true);
  assert.equal(g1.want("running", false), false);
  assert.equal(g1.want(undefined, true), false);
  const g2 = new ReopenGuard();
  let tries = 0;
  for (let i = 0; i < 50; i++) if (g2.want("running", true)) tries++;
  assert.equal(tries, REOPEN_TRIES, "capped: no loop");
  g2.status("exited");
  assert.equal(g2.want("running", true), true, "exited resets cap for next Restart");
  const g3 = new ReopenGuard();
  assert.equal(g3.want("running", true), true);
  g3.status("exited");
  assert.equal(g3.want("running", true), true, "error before bytes does not block next Restart");
});

test("sha256Hex agrees with node's crypto on any text (UTF-8, block edges)", () => {
  const sha = (s: string) => createHash("sha256").update(s, "utf8").digest("hex");
  for (const s of ["", "abc", "a".repeat(55), "a".repeat(56), "a".repeat(64), "x".repeat(300), "polling_loop\u0000bash:sleep 5 é 🚀"]) assert.equal(sha256Hex(s), sha(s));
  fc.assert(fc.property(fc.string({ unit: "grapheme", maxLength: 200 }), (s) => sha256Hex(s) === sha(s)), { seed: 14, numRuns: 200 });
});

// The phone's message composer (Term.tsx PhoneTerm) and its quick replies.
test("composer: a blank send is nothing, a detached one keeps the text, else the text as typed; only Cmd/Ctrl+Enter sends", () => {
  fc.assert(
    fc.property(fc.string(), fc.boolean(), (text, attached) => {
      const p = composeSend(text, attached);
      if (text.trim() === "") assert.deepEqual(p, { noop: true });
      else if (!attached) assert.ok("keep" in p);
      else assert.deepEqual(p, { paste: text });
    }),
    { seed: 14 },
  );
  assert.equal(isComposerSendKey({ key: "Enter" }), false);
  assert.equal(isComposerSendKey({ key: "Enter", metaKey: true }), true);
  assert.equal(isComposerSendKey({ key: "Enter", ctrlKey: true }), true);
  assert.equal(isComposerSendKey({ key: "Enter", metaKey: true, isComposing: true }), false);
  assert.equal(isComposerSendKey({ key: "a", metaKey: true }), false);
});

test("composer: its height is monotone and clamped, scrolling only past the cap; an insert puts the caret after it", () => {
  fc.assert(
    fc.property(fc.nat(1000), fc.nat(1000), (a, b) => {
      const [x, y] = [composerHeight(Math.min(a, b)), composerHeight(Math.max(a, b))];
      assert.ok(x.height <= y.height);
      assert.ok(x.height >= COMPOSER_MIN_HEIGHT && y.height <= COMPOSER_MAX_HEIGHT);
      assert.equal(y.overflowY, Math.max(a, b) > COMPOSER_MAX_HEIGHT ? "auto" : "hidden");
    }),
    { seed: 14 },
  );
  fc.assert(
    fc.property(fc.string(), fc.integer({ min: -5, max: 50 }), fc.integer({ min: -5, max: 50 }), fc.string(), (d, s, e, t) => {
      const r = insertTextAt(d, s, e, t);
      const a = Math.max(0, Math.min(s, d.length));
      assert.equal(r.text.slice(r.cursor - t.length, r.cursor), t);
      assert.equal(r.text.slice(0, a), d.slice(0, a), "the text before stays");
    }),
    { seed: 14 },
  );
});

test("composer drafts and modes: per tab, an empty one is none, a closed tab's goes on prune", () => {
  const m = new TabMemo<string>();
  m.set(1, "a");
  m.set(2, "b");
  m.set(3, "");
  assert.equal(m.size, 2);
  assert.equal(m.get(1), "a");
  m.prune(new Set([2]));
  assert.equal(m.get(1), undefined);
  assert.equal(m.get(2), "b");
  m.set(2, undefined);
  assert.equal(m.size, 0);
});

test("quick replies: every harness gets the same ten keys (1 2 3 y n ↑ ↓ Enter Esc ^C), in its own order", () => {
  const ten = ["1", "2", "3", "y", "n", "↑", "↓", "Enter", "Esc", "^C"].sort();
  for (const h of ["claude", "codex", "pi", "agy", "copilot", null]) assert.deepEqual(quickReplyKeys(h).map((k) => k.label).sort(), ten, String(h));
  assert.equal(quickReplyKeys("claude")[0].label, "1");
  assert.equal(quickReplyKeys("pi")[0].label, "y");
  for (const k of quickReplyKeys(null)) if (k.kind === "seq") assert.equal(k.seq, { Enter: "\r", Esc: "\x1b" }[k.label] ?? k.label);
});

test("one compact key row switches by harness only while waiting", () => {
  for (const harness of ["claude", "codex", "pi", "agy", "copilot", null, undefined]) {
    assert.equal(keybarKeys({ waiting: false, harness }).map(k => k.label).join(" "), "Esc Tab ⇧Tab Ctrl Alt ^C ↑ ↓ ← → Paste");
    const keys = keybarKeys({ waiting: true, harness });
    assert.equal(keys.map(k => k.label).join(" "), !harness ? "y n ↵ ^C Esc ↑ ↓ 1 2 3" :
      harness === "claude" || harness === "codex" ? "1 2 3 ↑ ↓ ↵ Esc ^C y n" : "y n ↑ ↓ ↵ Esc ^C 1 2 3");
    assert.equal(keys.find(k => k.label === "↵")?.aria, "Enter");
  }
});
