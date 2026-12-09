// Phone reading mode rules that need no DOM (Changes.tsx, Code.tsx, Files.tsx, and tests).

import { pinchFontSize } from "../termtouch.ts";
import { storageGet, storageSet } from "../ui/dom.ts";

// ---- Code reading font size (persisted per browser) ----

export const CODE_FONT_KEY = "deckhand.codeFont";
export const CODE_FONT_DEFAULT = 13;
export const CODE_FONT_MIN = 10;
export const CODE_FONT_MAX = 22;

export function clampCodeFont(px: number): number {
  if (!Number.isFinite(px)) return CODE_FONT_DEFAULT;
  return Math.max(CODE_FONT_MIN, Math.min(CODE_FONT_MAX, Math.round(px)));
}

export function codeLineHeight(fontSize: number): number {
  return Math.round(clampCodeFont(fontSize) * 1.45);
}

export function loadCodeFont(store: { get(k: string): string | null } = { get: storageGet }): number {
  const raw = store.get(CODE_FONT_KEY);
  if (!raw) return CODE_FONT_DEFAULT;
  const n = Number(raw);
  if (!Number.isFinite(n) || n <= 0) return CODE_FONT_DEFAULT;
  return clampCodeFont(n);
}

export function saveCodeFont(px: number, store: { set(k: string, v: string): void } = { set: storageSet }): number {
  const clamped = clampCodeFont(px);
  store.set(CODE_FONT_KEY, String(clamped));
  return clamped;
}

export function pinchCodeFont(startFont: number, startDist: number, curDist: number): number | null {
  return pinchFontSize(startFont, startDist, curDist, CODE_FONT_MIN, CODE_FONT_MAX);
}

// ---- Diff reading defaults & horizontal file-step swipe ----

export const defaultDiffWrap = (phone: boolean): boolean => phone;

export const DIFF_SWIPE_MIN_X = 60;
export const DIFF_SWIPE_MAX_MS = 600;
export const DIFF_SWIPE_AXIS_RATIO = 1.5;

export interface DiffSwipeInput {
  startX: number;
  startY: number;
  endX: number;
  endY: number;
  elapsedMs: number;
  wrapped: boolean;
  startScrollLeft: number;
  endScrollLeft: number;
  maxScrollLeft: number;
  hasSelection?: boolean;
}

// Returns +1 (swipe left -> next file), -1 (swipe right -> previous file), or 0 (not a file swipe).
// When unwrapped and the diff overflows horizontally, horizontal scrolling wins: only a clean
// swipe starting at the edge without scrolling triggers a file step.
export function detectDiffSwipe(ev: DiffSwipeInput): -1 | 0 | 1 {
  if (ev.hasSelection) return 0;
  if (ev.elapsedMs < 0 || ev.elapsedMs > DIFF_SWIPE_MAX_MS) return 0;
  const dx = ev.endX - ev.startX;
  const dy = ev.endY - ev.startY;
  const ax = Math.abs(dx);
  const ay = Math.abs(dy);
  if (ax < DIFF_SWIPE_MIN_X) return 0;
  if (ax <= ay * DIFF_SWIPE_AXIS_RATIO) return 0;

  if (!ev.wrapped && ev.maxScrollLeft > 2) {
    if (Math.abs(ev.endScrollLeft - ev.startScrollLeft) > 2) return 0;
    if (dx < 0 && ev.startScrollLeft < ev.maxScrollLeft - 2) return 0;
    if (dx > 0 && ev.startScrollLeft > 2) return 0;
  }

  return dx < 0 ? 1 : -1;
}

export function stagedLabel(staged?: "none" | "partly" | "all"): string {
  if (staged === "all") return "Staged";
  if (staged === "partly") return "Partly";
  return "Unstaged";
}

export function joinCheckoutPath(root: string, rel: string): string {
  if (!root) return rel;
  if (!rel) return root;
  if (rel.startsWith("/")) return rel;
  return root.replace(/\/+$/, "") + "/" + rel.replace(/^\/+/, "");
}

// ---- the desktop diff: unified or side by side (persisted per browser; src/ui_changes.odin Split) ----

export type DiffMode = "unified" | "split";
export const DIFF_MODE_KEY = "deckhand.diffMode";

export function loadDiffMode(store: { get(k: string): string | null } = { get: storageGet }): DiffMode {
  return store.get(DIFF_MODE_KEY) === "split" ? "split" : "unified";
}

export function saveDiffMode(mode: DiffMode, store: { set(k: string, v: string): void } = { set: storageSet }): DiffMode {
  store.set(DIFF_MODE_KEY, mode);
  return mode;
}

// One row of the side-by-side diff: a hunk's header across both sides, or the old file's line
// beside the new file's (a side with no line there: null).
export type SplitRow =
  | { hunk: string }
  | { left: { n: number; text: string; del: boolean } | null; right: { n: number; text: string; add: boolean } | null };

// A unified diff's hunks as side-by-side rows: context lines on both sides, a run of removed
// lines beside the added lines that follow it (the longer run goes on alone), with each file's
// own line numbers from the hunk's header ("@@ -a,b +c,d @@").
export function splitDiffRows(text: string): SplitRow[] {
  const lines = text.split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  const out: SplitRow[] = [];
  let a = 0;
  let b = 0;
  let dels: string[] = [];
  let adds: string[] = [];
  const flush = () => {
    const n = Math.max(dels.length, adds.length);
    for (let i = 0; i < n; i++) {
      out.push({
        left: i < dels.length ? { n: a++, text: dels[i], del: true } : null,
        right: i < adds.length ? { n: b++, text: adds[i], add: true } : null,
      });
    }
    dels = [];
    adds = [];
  };
  for (const ln of lines) {
    if (ln.startsWith("@@")) {
      flush();
      const m = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(ln);
      a = m ? Number(m[1]) : 0;
      b = m ? Number(m[2]) : 0;
      out.push({ hunk: ln });
    } else if (ln[0] === "-") {
      if (adds.length) flush(); // removed lines after added ones: a new change
      dels.push(ln.slice(1));
    } else if (ln[0] === "+") adds.push(ln.slice(1));
    else if (ln[0] === "\\") {
      // "\ No newline at end of file": said beside the side it follows
      flush();
      out.push({ hunk: ln });
    } else {
      flush();
      const t = ln.slice(1);
      out.push({ left: { n: a++, text: t, del: false }, right: { n: b++, text: t, add: false } });
    }
  }
  flush();
  return out;
}

// The new file's line of a diff's first hunk (1-based; 0: no hunk): where Open in editor lands.
export function firstHunkLine(text: string): number {
  const m = /^@@ -\d+(?:,\d+)? \+(\d+)(?:,\d+)? @@/m.exec(text);
  return m ? Math.max(Number(m[1]), 1) : 0;
}

// How many digits the side-by-side diff's line-number gutters hold: the widest line number in the
// whole diff (at least 3), so both gutters have one width on every row and the column between the
// two files stays straight (a row sized by its own digits would step at line 1000).
export function splitGutterDigits(rows: SplitRow[]): number {
  let max = 0;
  for (const r of rows) if (!("hunk" in r)) max = Math.max(max, r.left?.n ?? 0, r.right?.n ?? 0);
  return Math.max(3, String(max).length);
}
