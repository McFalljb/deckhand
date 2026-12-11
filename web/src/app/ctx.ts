// What every component reaches: the link, the replica, running a command, and the app-wide
// overlays (menus, sheets, the bell, toasts). One context, no store library.

import { createContext } from "preact";
import { useContext } from "preact/hooks";
import type { Link, Result } from "../link.ts";
import type { Store } from "../state.ts";

export interface MenuItem {
  label?: string;
  sep?: boolean;
  check?: boolean;
  danger?: boolean;
  note?: boolean; // a line of text, not an action
  keys?: string;
  run?: () => void;
}

export interface Overlay {
  menu: { items: MenuItem[]; x: number; y: number } | null;
  bell: boolean | { x: number; y: number }; // open; on a desktop, at its button's foot
  sheet: { title: string; body?: string; items: MenuItem[] } | null;
  link: string | null; // a URL waiting for a tap
  copy: string | null; // text to copy by hand (no async clipboard here)
  atlas: boolean; // this page's own Atlas (AtlasPage.tsx), never the Mac's home_open
  select: string | null; // the Select text sheet: the terminal's text (Phone.tsx SelectSheet)
  panels: number | null; // the sheet of a session's agent panels (Phone.tsx PanelsSheet): that session's id
}

export interface App {
  link: Link;
  store: Store;
  phone: boolean;
  run(command: object): Promise<Result>;
  toast(text: string, err?: boolean, action?: ToastAction): void;
  overlay: Overlay;
  setOverlay(o: Partial<Overlay>): void;
  // the session the page shows (home: none; deck: the phone's Deck)
  route: { screen: "home" | "session" | "deck"; session: number; project: number };
  go(r: Partial<App["route"]>): void;
  // the terminal pane that has the keyboard (desktop), for window.request term_fit and keys
  fit(): { cols: number; rows: number; cellW: number; cellH: number } | null;
  unpair(): void;
  // Draws what a click asked for at once, before the core's state says it (wished).
  wish(key: string, value: unknown): void;
}

// Going to a route (a sidebar row, New session, the Bell, a link, a push tap): Atlas is drawn over
// the route, so it closes and what was asked for shows. The other overlays stay.
export function routed(o: Overlay): Overlay {
  return o.atlas ? { ...o, atlas: false } : o;
}

// A toast's button (Undo): text only.
export interface ToastAction {
  label: string;
  run: () => void;
}

export const AppCtx = createContext<App>(null as unknown as App);
export const useApp = () => useContext(AppCtx);

export function menuAt(app: App, e: { clientX: number; clientY: number }, items: MenuItem[]): void {
  if (app.phone) app.setOverlay({ sheet: { title: "", items } });
  else app.setOverlay({ menu: { items, x: e.clientX, y: e.clientY } });
}

// The terminal text size keys (⌘= ⌘- ⌘0; Ctrl+Shift off a Mac, Ctrl alone is the terminal's):
// one bigger (1), smaller (-1), back to the default (0), or not one (null).
const IS_MAC = /Mac|iPhone|iPad/.test(typeof navigator === "undefined" ? "" : navigator.platform);
const TEXT_SIZE_KEYS: Record<string, number> = { Equal: 1, Minus: -1, Digit0: 0 };
export function textSizeKey(e: KeyboardEvent): number | null {
  const mod = IS_MAC ? e.metaKey && !e.ctrlKey && !e.shiftKey : e.ctrlKey && e.shiftKey && !e.metaKey;
  return mod && !e.altKey && e.code in TEXT_SIZE_KEYS ? TEXT_SIZE_KEYS[e.code] : null;
}

// "2m", "3h", "4d" since a time in ns (State's time.Time); "" unknown.
export function ago(ns: number | undefined, now = Date.now()): string {
  if (!ns || ns <= 0) return "";
  const s = Math.max(0, Math.floor((now - ns / 1e6) / 1000));
  if (s < 60) return "now";
  if (s < 3600) return Math.floor(s / 60) + "m";
  if (s < 86400) return Math.floor(s / 3600) + "h";
  return Math.floor(s / 86400) + "d";
}

// A click's effect drawn before the core confirms it: the wished value until the core's state
// equals it, or for WISH_MS at most (a refused command: the state's value comes back).
const WISH_MS = 3000;
export const wishes = new Map<string, { v: unknown; at: number }>();
export function wished<T>(key: string, actual: T, eq: (a: T, b: T) => boolean = Object.is): T {
  const w = wishes.get(key);
  if (!w) return actual;
  if (eq(w.v as T, actual) || performance.now() - w.at > WISH_MS) {
    wishes.delete(key);
    return actual;
  }
  return w.v as T;
}

// The session the page shows (0: none).
export function shownSession(app: App): number {
  return app.route.screen === "session" ? app.route.session : 0;
}
