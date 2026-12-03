// One-finger touch scrolling DOM wiring (src/termtouch.ts): iOS WebKit (Safari and Chrome on iOS)
// seeds Touch.identifier with arc4random() cast to a signed 32-bit long, so half of all browser
// processes emit negative identifiers (including -1) for every touch.

import { test } from "node:test";
import assert from "node:assert/strict";
import { installTouchScroll } from "../src/termtouch.ts";

interface FakeTouch {
  identifier: number;
  clientX: number;
  clientY: number;
}

class FakeTarget {
  listeners = new Map<string, Set<(e: any) => void>>();
  addEventListener(type: string, fn: (e: any) => void) {
    let set = this.listeners.get(type);
    if (!set) this.listeners.set(type, (set = new Set()));
    set.add(fn);
  }
  removeEventListener(type: string, fn: (e: any) => void) {
    this.listeners.get(type)?.delete(fn);
  }
  emit(type: string, ev: any) {
    for (const fn of [...(this.listeners.get(type) ?? [])]) fn(ev);
  }
}

function makeTouchEvent(touches: FakeTouch[], changed: FakeTouch[], cancelable = true) {
  let prevented = false;
  return {
    touches,
    changedTouches: changed,
    cancelable,
    preventDefault() {
      prevented = true;
    },
    get defaultPrevented() {
      return prevented;
    },
  };
}

function withDom(run: (ctx: { el: FakeTarget; doc: FakeTarget & { visibilityState: string }; flushRaf(t: number): void; setNow(t: number): void }) => void) {
  const g = globalThis as any;
  const origDoc = g.document;
  const origRaf = g.requestAnimationFrame;
  const origCancelRaf = g.cancelAnimationFrame;
  const origNow = performance.now;

  const doc = Object.assign(new FakeTarget(), { visibilityState: "visible" });
  const el = new FakeTarget();
  let now = 1000;
  let nextFrame = 1;
  const frames = new Map<number, (t: number) => void>();

  g.document = doc;
  g.requestAnimationFrame = (cb: (t: number) => void) => {
    const id = nextFrame++;
    frames.set(id, cb);
    return id;
  };
  g.cancelAnimationFrame = (id: number) => {
    frames.delete(id);
  };
  performance.now = () => now;

  try {
    run({
      el,
      doc,
      setNow(t: number) {
        now = t;
      },
      flushRaf(t: number) {
        const pending = [...frames.entries()];
        frames.clear();
        for (const [, cb] of pending) cb(t);
      },
    });
  } finally {
    g.document = origDoc;
    g.requestAnimationFrame = origRaf;
    g.cancelAnimationFrame = origCancelRaf;
    performance.now = origNow;
  }
}

test("vertical drag scrolls for positive, zero, and negative Touch.identifier values (iOS WebKit)", () => {
  for (const identifier of [0, 42, -1, -1428192014]) {
    withDom(({ el, setNow }) => {
      const scrolled: { lines: number; x: number; y: number }[] = [];
      const handle = installTouchScroll(el as unknown as HTMLElement, {
        cellH: () => 16,
        scroll: (lines, x, y) => {
          scrolled.push({ lines, x, y });
          return true;
        },
        coasts: () => true,
      });

      const t0 = { identifier, clientX: 120, clientY: 300 };
      setNow(1000);
      el.emit("touchstart", makeTouchEvent([t0], [t0]));

      // Past 8 px slop: enters scroll state and calls preventDefault.
      const t1 = { identifier, clientX: 120, clientY: 290 };
      setNow(1016);
      const ev1 = makeTouchEvent([t1], [t1]);
      el.emit("touchmove", ev1);
      assert.equal(ev1.defaultPrevented, true, `id=${identifier}: touchmove past slop must preventDefault`);

      // Drag up 48 px (3 cells -> +3 lines toward newest output).
      const t2 = { identifier, clientX: 120, clientY: 242 };
      setNow(1032);
      const ev2 = makeTouchEvent([t2], [t2]);
      el.emit("touchmove", ev2);
      assert.equal(ev2.defaultPrevented, true, `id=${identifier}: scroll touchmove must preventDefault`);
      assert.deepEqual(scrolled, [{ lines: 3, x: 120, y: 242 }], `id=${identifier}: expected 3 lines scrolled`);

      // Lift finger: prevents click/mouse emulation and ends cleanly.
      setNow(1200);
      const evEnd = makeTouchEvent([], [t2]);
      el.emit("touchend", evEnd);
      assert.equal(evEnd.defaultPrevented, true, `id=${identifier}: touchend after scroll must preventDefault`);

      handle.dispose();
    });
  }
});

test("flick coasting and touchcancel work with negative Touch.identifier", () => {
  withDom(({ el, setNow, flushRaf }) => {
    const identifier = -987654321;
    const lines: number[] = [];
    const handle = installTouchScroll(el as unknown as HTMLElement, {
      cellH: () => 16,
      scroll: (n) => {
        lines.push(n);
        return true;
      },
      coasts: () => true,
    });

    const t = (y: number) => ({ identifier, clientX: 50, clientY: y });
    setNow(1000);
    el.emit("touchstart", makeTouchEvent([t(500)], [t(500)]));
    setNow(1016);
    el.emit("touchmove", makeTouchEvent([t(480)], [t(480)]));
    setNow(1032);
    el.emit("touchmove", makeTouchEvent([t(440)], [t(440)]));
    setNow(1048);
    el.emit("touchmove", makeTouchEvent([t(400)], [t(400)]));
    setNow(1056);
    el.emit("touchend", makeTouchEvent([], [t(400)]));

    const beforeCoast = lines.length;
    flushRaf(1072);
    assert.ok(lines.length > beforeCoast, "flick with negative identifier must coast");

    // Touch cancel with negative identifier clears active touch; subsequent vertical moves past slop do nothing.
    const t2Start = { identifier: -1, clientX: 50, clientY: 200 };
    setNow(1080);
    el.emit("touchstart", makeTouchEvent([t2Start], [t2Start]));
    setNow(1096);
    el.emit("touchcancel", makeTouchEvent([], [t2Start]));
    const afterCancelCount = lines.length;
    const t2Move1 = { identifier: -1, clientX: 50, clientY: 150 };
    setNow(1112);
    const evAfter1 = makeTouchEvent([t2Move1], [t2Move1]);
    el.emit("touchmove", evAfter1);
    const t2Move2 = { identifier: -1, clientX: 50, clientY: 100 };
    setNow(1128);
    const evAfter2 = makeTouchEvent([t2Move2], [t2Move2]);
    el.emit("touchmove", evAfter2);
    assert.equal(evAfter1.defaultPrevented, false, "move past slop after touchcancel is ignored");
    assert.equal(evAfter2.defaultPrevented, false, "further move after touchcancel is ignored");
    assert.equal(lines.length, afterCancelCount, "no scroll lines emitted after touchcancel");

    handle.dispose();
  });
});

test("multi-touch cancels scroll and dispose removes listeners", () => {
  withDom(({ el, doc, setNow }) => {
    const lines: number[] = [];
    const handle = installTouchScroll(el as unknown as HTMLElement, {
      cellH: () => 16,
      scroll: (n) => {
        lines.push(n);
        return true;
      },
      coasts: () => true,
    });

    const a = { identifier: -10, clientX: 50, clientY: 300 };
    const b = { identifier: -11, clientX: 150, clientY: 300 };
    setNow(1000);
    el.emit("touchstart", makeTouchEvent([a], [a]));
    setNow(1016);
    el.emit("touchstart", makeTouchEvent([a, b], [b]));

    // Moves while both fingers are down are ignored.
    const a1 = { ...a, clientY: 250 };
    setNow(1032);
    const evBoth = makeTouchEvent([a1, b], [a1]);
    el.emit("touchmove", evBoth);
    assert.equal(evBoth.defaultPrevented, false, "two-finger move does not scroll");

    // Even after the second finger lifts, the cancelled gesture does not resume scrolling.
    setNow(1048);
    el.emit("touchend", makeTouchEvent([a1], [b]));
    const a2 = { ...a, clientY: 200 };
    setNow(1064);
    const evAfter1 = makeTouchEvent([a2], [a2]);
    el.emit("touchmove", evAfter1);
    const a3 = { ...a, clientY: 120 };
    setNow(1080);
    const evAfter2 = makeTouchEvent([a3], [a3]);
    el.emit("touchmove", evAfter2);
    assert.equal(evAfter1.defaultPrevented, false, "first finger does not re-enter scroll after pinch");
    assert.equal(evAfter2.defaultPrevented, false, "subsequent move stays ignored after pinch");
    assert.equal(lines.length, 0, "second finger cancels scroll");

    handle.dispose();
    for (const set of el.listeners.values()) assert.equal(set.size, 0);
    for (const set of doc.listeners.values()) assert.equal(set.size, 0);
  });
});
