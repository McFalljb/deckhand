// One-finger touch scrolling & pinch DOM wiring (src/termtouch.ts): iOS WebKit seeds
// Touch.identifier with arc4random() cast to signed 32-bit, so negative identifiers (including -1) occur.

import { test } from "node:test";
import assert from "node:assert/strict";
import fc from "fast-check";
import { installTouchScroll, pinchFontSize, TERM_FONT_MAX, TERM_FONT_MIN } from "../src/termtouch.ts";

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
    return ev;
  }
  listenerCount() {
    let n = 0;
    for (const s of this.listeners.values()) n += s.size;
    return n;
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

function withDom(
  run: (ctx: {
    el: FakeTarget;
    doc: FakeTarget & { visibilityState: string };
    fire: (t: number, type: string, touches: FakeTouch[], changed?: FakeTouch[]) => ReturnType<typeof makeTouchEvent>;
    flushRaf: (t: number) => void;
    install: (opts: Parameters<typeof installTouchScroll>[1]) => ReturnType<typeof installTouchScroll>;
  }) => void,
) {
  const g = globalThis as any;
  const cleanups: Array<() => void> = [];
  const handles: Array<ReturnType<typeof installTouchScroll>> = [];
  const save = (obj: any, key: string, val: any) => {
    const desc = Object.getOwnPropertyDescriptor(obj, key);
    Object.defineProperty(obj, key, { configurable: true, writable: true, value: val });
    cleanups.push(() => {
      if (desc) Object.defineProperty(obj, key, desc);
      else delete obj[key];
    });
  };

  const doc = Object.assign(new FakeTarget(), { visibilityState: "visible" });
  const el = new FakeTarget();
  let now = 1000;
  let nextFrame = 1;
  const frames = new Map<number, (t: number) => void>();

  let hasTeardownErr = false;
  let teardownErr: unknown;
  const runGuarded = (fn: () => void) => {
    try {
      fn();
    } catch (e) {
      if (!hasTeardownErr) {
        hasTeardownErr = true;
        teardownErr = e;
      }
    }
  };

  try {
    save(g, "document", doc);
    save(g, "requestAnimationFrame", (cb: (t: number) => void) => {
      const id = nextFrame++;
      frames.set(id, cb);
      return id;
    });
    save(g, "cancelAnimationFrame", (id: number) => void frames.delete(id));
    save(performance, "now", () => now);

    run({
      el,
      doc,
      fire(t, type, touches, changed = touches) {
        now = t;
        return el.emit(type, makeTouchEvent(touches, changed));
      },
      flushRaf(t) {
        const pending = [...frames.entries()];
        frames.clear();
        for (const [, cb] of pending) cb(t);
      },
      install(opts) {
        const handle = installTouchScroll(el as unknown as HTMLElement, opts);
        handles.push(handle);
        return handle;
      },
    });
  } finally {
    while (handles.length) {
      const handle = handles.pop()!;
      runGuarded(() => handle.dispose());
    }
    while (cleanups.length) {
      const fn = cleanups.pop()!;
      runGuarded(fn);
    }
  }
  if (hasTeardownErr) throw teardownErr;
  assert.equal(el.listenerCount(), 0, "dispose removes all el listeners");
  assert.equal(doc.listenerCount(), 0, "dispose removes all doc listeners");
}

test("vertical drag scrolls for positive, zero, and negative Touch.identifier values (iOS WebKit)", () => {
  for (const identifier of [0, 42, -1, -1428192014]) {
    withDom(({ fire, install }) => {
      const scrolled: Array<{ lines: number; x: number; y: number }> = [];
      install({ cellH: () => 16, scroll: (lines, x, y) => (scrolled.push({ lines, x, y }), true), coasts: () => true });
      const pt = (y: number): FakeTouch => ({ identifier, clientX: 120, clientY: y });

      fire(1000, "touchstart", [pt(300)]);
      // Past 8 px slop -> scroll state + preventDefault; drag up 48 px (3 cells -> +3 lines).
      assert.equal(fire(1016, "touchmove", [pt(290)]).defaultPrevented, true, `id=${identifier}: past slop`);
      assert.equal(fire(1032, "touchmove", [pt(242)]).defaultPrevented, true, `id=${identifier}: scroll move`);
      assert.deepEqual(scrolled, [{ lines: 3, x: 120, y: 242 }], `id=${identifier}`);
      assert.equal(fire(1200, "touchend", [], [pt(242)]).defaultPrevented, true, `id=${identifier}: touchend`);
    });
  }
});

test("flick coasting and touchcancel work with negative Touch.identifier", () => {
  withDom(({ fire, flushRaf, install }) => {
    const lines: number[] = [];
    install({ cellH: () => 16, scroll: (n) => (lines.push(n), true), coasts: () => true });
    const pt = (id: number, y: number): FakeTouch => ({ identifier: id, clientX: 50, clientY: y });

    fire(1000, "touchstart", [pt(-987654321, 500)]);
    fire(1016, "touchmove", [pt(-987654321, 480)]);
    fire(1032, "touchmove", [pt(-987654321, 440)]);
    fire(1048, "touchmove", [pt(-987654321, 400)]);
    fire(1056, "touchend", [], [pt(-987654321, 400)]);
    const beforeCoast = lines.length;
    flushRaf(1072);
    assert.ok(lines.length > beforeCoast, "flick with negative identifier must coast");

    // touchcancel with -1 clears active touch; subsequent vertical moves past slop do nothing.
    fire(1080, "touchstart", [pt(-1, 200)]);
    fire(1096, "touchcancel", [], [pt(-1, 200)]);
    const afterCancel = lines.length;
    assert.equal(fire(1112, "touchmove", [pt(-1, 150)]).defaultPrevented, false);
    assert.equal(fire(1128, "touchmove", [pt(-1, 100)]).defaultPrevented, false);
    assert.equal(lines.length, afterCancel, "no scroll lines emitted after touchcancel");
  });
});

test("multi-touch cancels scroll without resuming on remaining finger, and dispose removes listeners", () => {
  withDom(({ fire, install }) => {
    const lines: number[] = [];
    install({ cellH: () => 16, scroll: (n) => (lines.push(n), true), coasts: () => true });
    const a = (y: number): FakeTouch => ({ identifier: -10, clientX: 50, clientY: y });
    const b: FakeTouch = { identifier: -11, clientX: 150, clientY: 300 };

    fire(1000, "touchstart", [a(300)]);
    fire(1016, "touchstart", [a(300), b], [b]);
    assert.equal(fire(1032, "touchmove", [a(250), b], [a(250)]).defaultPrevented, false);
    fire(1048, "touchend", [a(250)], [b]);
    assert.equal(fire(1064, "touchmove", [a(200)]).defaultPrevented, false);
    assert.equal(fire(1080, "touchmove", [a(120)]).defaultPrevented, false);
    assert.equal(lines.length, 0, "second finger cancels scroll");
  });
});

test("pinchFontSize scales, clamps, is monotonic, and rejects degenerate distances", () => {
  const cases: Array<[number, number, number, number | null]> = [
    [13, 100, 100, 13],
    [13, 100, 150, 20],
    [13, 100, 50, 8],
    [13, 100, 300, TERM_FONT_MAX],
    [13, 100, 10, TERM_FONT_MIN],
    [13, 5, 100, null],
    [13, 100, 0, null],
  ];
  for (const [f, d0, d1, want] of cases) assert.equal(pinchFontSize(f, d0, d1), want, `${f},${d0}->${d1}`);

  fc.assert(
    fc.property(
      fc.integer({ min: TERM_FONT_MIN, max: TERM_FONT_MAX }),
      fc.integer({ min: 20, max: 400 }),
      fc.integer({ min: 1, max: 600 }),
      fc.integer({ min: 1, max: 600 }),
      (start, d0, d1, d2) => {
        const a = pinchFontSize(start, d0, Math.min(d1, d2))!;
        const b = pinchFontSize(start, d0, Math.max(d1, d2))!;
        assert.ok(a >= TERM_FONT_MIN && a <= TERM_FONT_MAX);
        assert.ok(b >= TERM_FONT_MIN && b <= TERM_FONT_MAX);
        assert.ok(a <= b, "pinchFontSize is monotonic in current distance");
      },
    ),
    { numRuns: 40 },
  );
});

test("two-finger pinch resizes font without scrolling or synthetic click, handles Safari gesturestart, and preserves single-finger scroll", () => {
  withDom(({ fire, install }) => {
    const lines: number[] = [];
    const fonts: number[] = [];
    let font = 13;
    let enabled = true;
    install({
      cellH: () => 16,
      scroll: (n) => (lines.push(n), true),
      coasts: () => true,
      pinch: { enabled: () => enabled, fontSize: () => font, setFontSize: (px) => ((font = px), fonts.push(px)) },
    });

    const a0: FakeTouch = { identifier: 1, clientX: 100, clientY: 200 };
    const b = (x: number): FakeTouch => ({ identifier: 2, clientX: x, clientY: 200 });
    fire(1000, "touchstart", [a0]);
    fire(1010, "touchstart", [a0, b(200)], [b(200)]);

    // Spread 100->150px (13*1.5->20), then pinch to 50px (clamped 8); zero scroll lines.
    assert.equal(fire(1026, "touchmove", [a0, b(250)], [b(250)]).defaultPrevented, true);
    assert.equal(font, 20);
    assert.equal(fire(1042, "touchmove", [a0, b(150)], [b(150)]).defaultPrevented, true);
    assert.deepEqual(fonts, [20, 8]);
    assert.equal(lines.length, 0);

    // Lifting fingers prevents synthetic click and suppresses trailing single-finger drift.
    assert.equal(fire(1060, "touchend", [a0], [b(150)]).defaultPrevented, true);
    const aDrift: FakeTouch = { identifier: 1, clientX: 100, clientY: 120 };
    fire(1076, "touchmove", [aDrift]);
    assert.equal(lines.length, 0, "trailing finger drag after pinch does not scroll");
    assert.equal(fire(1090, "touchend", [], [aDrift]).defaultPrevented, true);

    // Safari gesturestart prevented iff pinch enabled.
    assert.equal(fire(1100, "gesturestart", []).defaultPrevented, true);
    enabled = false;
    assert.equal(fire(1110, "gesturestart", []).defaultPrevented, false);

    // Single-finger scroll works cleanly right after pinch.
    enabled = true;
    const s = (y: number): FakeTouch => ({ identifier: 5, clientX: 120, clientY: y });
    fire(1200, "touchstart", [s(300)]);
    fire(1216, "touchmove", [s(280)]);
    fire(1232, "touchmove", [s(248)]);
    assert.deepEqual(lines, [2]);
  });
});
