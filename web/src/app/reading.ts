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
