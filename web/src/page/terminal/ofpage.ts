// The terminals of this page, drawn by xterm.js: what they ask of the page around them, and the size of their letters.

import type { Grid, TabId } from "../../net/protocol.ts";
import { TERM_FONT_MAX, TERM_FONT_MIN } from "../../termtouch.ts";
import { onLook } from "../../theme.ts";
import { storageGet, storageSet } from "../../ui/dom.ts";
import type { Page } from "../store/page.ts";
import { Screen } from "./screen.ts";
import { Terminals } from "./terminals.ts";

/** Beside the one on the screen. */
const KEPT = 6;
const KEPT_ON_A_PHONE = 3;
const FONT = "deckhand.termFont";
const FONT_PX = 13;

export function fontSize(): number {
  const it = Number(storageGet(FONT));
  return it >= TERM_FONT_MIN && it <= TERM_FONT_MAX ? it : FONT_PX;
}

const ofPages = new WeakMap<Page, Terminals>();
let last: Terminals | null = null;

export function terminalsOf(page: Page): Terminals {
  let it = ofPages.get(page);
  if (it) return it;
  it = last = new Terminals<Screen>(
    page.core,
    { says: (words) => page.says(words, true), after: (ms, then) => void window.setTimeout(then, ms) },
    () => (page.ui.getState().isPhone ? KEPT_ON_A_PHONE : KEPT),
    (of) => new Screen({ types: (...pieces) => of().types(...pieces), reports: (bytes) => of().reports(bytes), link: (url) => page.asks({ is: "link", url }), pinch: setFontSize }, fontSize()),
  );
  onLook(() => it.all.forEach(({ screen }) => screen.retheme()));
  ofPages.set(page, it);
  return it;
}
/** Of all of them, and as this browser keeps it. 0: as it was at first. */
export function setFontSize(px: number): void {
  storageSet(FONT, px ? String(Math.max(TERM_FONT_MIN, Math.min(TERM_FONT_MAX, px))) : "");
  last?.all.forEach((it) => {
    it.screen.fontSize(fontSize());
    it.resized();
  });
}
export const gridOf = (tab: TabId | null): Grid | null => last?.gridOf(tab) ?? null;
