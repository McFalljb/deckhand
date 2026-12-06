// One-finger scrolling and optional two-finger pinch-to-resize on a terminal (phones, tablets,
// touch screens): xterm.js 6 scrolls with the wheel only (its viewport has no touch handling), so a
// drag did nothing. The drag becomes wheel lines (touchscroll.ts) handed to `scroll`, which does
// what the wheel does there (term.ts).
//
// Only one finger, and only once it has gone a few px mostly up or down: a tap still focuses (and
// brings up the keyboard), a sideways swipe is left to the page. When `pinch` is supplied and
// enabled (phones), a two-finger pinch adjusts the terminal font size instead of letting the
// browser pinch-zoom the page; otherwise a pinch is left to the page. Once it scrolls the touch is
// the scroll's alone: no page scroll or pull-to-refresh, no mouse events, no click. A flick coasts
// only where the terminal says it may (the scrollback, wheel reports; never arrow keys), and stops
// at the scrollback's end, when the page hides, and on stop() (the pane lost the keyboard, a sheet
// opened). A new touch stops a coast; while the coast was still moving, that touch's tap is not a
// tap. Mouse, trackpad and wheel are untouched.

import { TouchScroll } from "./touchscroll.ts";

export const TERM_FONT_MIN = 8;
export const TERM_FONT_MAX = 24;

export function touchDistance(a: { clientX: number; clientY: number }, b: { clientX: number; clientY: number }): number {
  return Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY);
}

// Clamped integer terminal font size for a two-finger pinch gesture.
export function pinchFontSize(
  startFont: number,
  startDist: number,
  curDist: number,
  min = TERM_FONT_MIN,
  max = TERM_FONT_MAX,
): number | null {
  if (!(startDist >= 10) || !(curDist > 0) || !Number.isFinite(startFont)) return null;
  const scaled = Math.round(startFont * (curDist / startDist));
  return Math.max(min, Math.min(max, scaled));
}

export interface TouchPinchOps {
  enabled(): boolean;
  fontSize(): number;
  setFontSize(px: number): void;
}

export interface TouchScrollOps {
  cellH(): number;
  // wheel lines (+: toward the newest output) at the point the finger is (client px); false:
  // nothing moved (the scrollback's end, nothing sent)
  scroll(lines: number, x: number, y: number): boolean;
  // a flick may coast on from here (not when the lines are keystrokes)
  coasts(): boolean;
  // two-finger pinch to resize terminal text (phones)
  pinch?: TouchPinchOps;
}

export interface TouchScrolling {
  stop(): void; // any coast ends now
  dispose(): void;
}

export function installTouchScroll(el: HTMLElement, ops: TouchScrollOps): TouchScrolling {
  const s = new TouchScroll();
  let id: number | null = null; // the finger followed (null: none; iOS WebKit can assign negative Touch.identifier)
  let at = { x: 0, y: 0 };
  let frame = 0;
  let swallow = false; // this touch stopped a coast: its tap goes nowhere
  let pinching = false;
  let pinchSwallow = false; // a pinch occurred: ignore trailing lifts/moves until all fingers lift
  let pinchStartDist = 0;
  let pinchStartFont = 0;
  let pinchLastFont = 0;

  const stopCoast = () => {
    if (frame) cancelAnimationFrame(frame);
    frame = 0;
  };
  const coast = (t: number) => {
    frame = 0;
    const n = s.step(t, ops.cellH());
    if (n && !ops.scroll(n, at.x, at.y)) s.stop(); // at the end: over, not coasting on unseen
    if (s.coasting) frame = requestAnimationFrame(coast);
  };
  const find = (list: TouchList) => {
    for (let i = 0; i < list.length; i++) if (list[i].identifier === id) return list[i];
    return null;
  };

  const start = (e: TouchEvent) => {
    stopCoast();
    if (e.touches.length !== 1) {
      // a second finger (a pinch): not a scroll any more
      s.stop();
      id = null;
      if (e.touches.length === 2 && ops.pinch?.enabled()) {
        pinching = true;
        pinchSwallow = true;
        pinchStartDist = touchDistance(e.touches[0], e.touches[1]);
        pinchStartFont = ops.pinch.fontSize();
        pinchLastFont = pinchStartFont;
      } else {
        pinching = false;
      }
      return;
    }
    if (pinchSwallow) return;
    const t = e.touches[0];
    id = t.identifier;
    at = { x: t.clientX, y: t.clientY };
    swallow = s.start(t.clientX, t.clientY, performance.now());
  };
  const move = (e: TouchEvent) => {
    if (pinching && e.touches.length === 2 && ops.pinch?.enabled()) {
      if (e.cancelable) e.preventDefault();
      const dist = touchDistance(e.touches[0], e.touches[1]);
      if (pinchStartDist < 10) {
        if (dist >= 10) {
          pinchStartDist = dist;
          pinchStartFont = ops.pinch.fontSize();
          pinchLastFont = pinchStartFont;
        }
        return;
      }
      const next = pinchFontSize(pinchStartFont, pinchStartDist, dist);
      if (next !== null && next !== pinchLastFont) {
        pinchLastFont = next;
        ops.pinch.setFontSize(next);
      }
      return;
    }
    const t = id === null || e.touches.length !== 1 ? null : find(e.changedTouches);
    if (!t) return;
    at = { x: t.clientX, y: t.clientY };
    const r = s.move(t.clientX, t.clientY, performance.now(), ops.cellH());
    if (r.state !== "scroll") return;
    if (e.cancelable) e.preventDefault();
    if (r.lines) ops.scroll(r.lines, at.x, at.y);
  };
  const end = (e: TouchEvent) => {
    if (pinching || pinchSwallow) {
      if (e.touches.length < 2) pinching = false;
      if (e.touches.length === 0) pinchSwallow = false;
      if (e.cancelable) e.preventDefault();
      return;
    }
    if (id === null || !find(e.changedTouches)) return;
    id = null;
    const scrolled = s.scrolling;
    if ((scrolled || swallow) && e.cancelable) e.preventDefault(); // no mouse events, no click
    swallow = false;
    if (s.end(performance.now())) {
      if (ops.coasts()) frame = requestAnimationFrame(coast); // rAF's time is performance.now's
      else s.stop(); // keystrokes: only while the finger moves
    }
  };
  const cancel = (e: TouchEvent) => {
    if (pinching || pinchSwallow) {
      pinching = false;
      pinchSwallow = false;
      pinchStartDist = 0;
    }
    if (id === null || !find(e.changedTouches)) return;
    id = null;
    swallow = false;
    s.stop();
  };
  const gesture = (e: Event) => {
    if (ops.pinch?.enabled() && e.cancelable) e.preventDefault();
  };

  const stop = () => {
    stopCoast();
    s.stop();
    id = null;
    swallow = false;
    pinching = false;
    pinchSwallow = false;
    pinchStartDist = 0;
  };
  const hidden = () => {
    if (document.visibilityState !== "visible") stop();
  };
  document.addEventListener("visibilitychange", hidden);
  el.addEventListener("touchstart", start, { passive: true });
  el.addEventListener("touchmove", move, { passive: false });
  el.addEventListener("touchend", end, { passive: false });
  el.addEventListener("touchcancel", cancel, { passive: true });
  if (ops.pinch) {
    el.addEventListener("gesturestart", gesture, { passive: false });
    el.addEventListener("gesturechange", gesture, { passive: false });
  }
  return {
    stop,
    dispose() {
      stop();
      document.removeEventListener("visibilitychange", hidden);
      el.removeEventListener("touchstart", start);
      el.removeEventListener("touchmove", move);
      el.removeEventListener("touchend", end);
      el.removeEventListener("touchcancel", cancel);
      if (ops.pinch) {
        el.removeEventListener("gesturestart", gesture);
        el.removeEventListener("gesturechange", gesture);
      }
    },
  };
}
