// What every component reaches: the link, the replica, running a command, and the page's own
// overlays (a link waiting for a tap, text to copy or select, the This browser sheet), toasts. One context,
// no store library. Everything else on screen is the core's UI tree (uitree/Host.tsx).

import { createContext } from "preact";
import { useContext } from "preact/hooks";
import type { Link, Result } from "../link.ts";
import type { Store } from "../state.ts";
import type { UiTreeClient } from "../uitree/store.ts";

export interface Overlay {
  inspect?: boolean;
  link: string | null; // a URL waiting for a tap
  copy: string | null; // text to copy by hand (no async clipboard here)
  select: string | null; // a terminal's text to select from (Term.tsx PhoneTerm's Select text)
  device: boolean; // the This browser sheet (push notifications, unpair)
}

export const NO_OVERLAY: Overlay = { link: null, copy: null, select: null, device: false };

export interface App {
  link: Link;
  store: Store;
  phone: boolean;
  run(command: object): Promise<Result>;
  toast(text: string, err?: boolean, action?: ToastAction): void;
  overlay: Overlay;
  setOverlay(o: Partial<Overlay>): void;
  // the terminal pane that has the keyboard, for window.request term_fit
  fit(): { cols: number; rows: number; cellW: number; cellH: number } | null;
  unpair(): Promise<boolean>; // false: not unpaired (said so; the page stays)
  // The core's UI tree (ui_tree_v1): what the page shows once paired (uitree/Host.tsx).
  ui?: UiTreeClient;
}

// A toast's button (Undo): text only.
export interface ToastAction {
  label: string;
  run: () => void;
}

export const AppCtx = createContext<App>(null as unknown as App);
export const useApp = () => useContext(AppCtx);

// One of the page's overlays is over the terminal: nothing types into or scrolls its program.
export function covering(o: Overlay): boolean {
  return !!(o.link || o.copy !== null || o.select !== null || o.device);
}

// The terminal text size keys (⌘= ⌘- ⌘0; Ctrl+Shift off a Mac, Ctrl alone is the terminal's):
// one bigger (1), smaller (-1), back to the default (0), or not one (null).
export const IS_MAC = /Mac|iPhone|iPad/.test(typeof navigator === "undefined" ? "" : navigator.platform);
const TEXT_SIZE_KEYS: Record<string, number> = { Equal: 1, Minus: -1, Digit0: 0 };
export function textSizeKey(e: KeyboardEvent): number | null {
  const mod = IS_MAC ? e.metaKey && !e.ctrlKey && !e.shiftKey : e.ctrlKey && e.shiftKey && !e.metaKey;
  return mod && !e.altKey && e.code in TEXT_SIZE_KEYS ? TEXT_SIZE_KEYS[e.code] : null;
}
