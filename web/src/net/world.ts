// The browser that the page's link lives in: the socket, the clock, whether the page is looked at, and what this browser keeps.
// The tests have a world of their own (tests/browser.ts), and nothing else in net/ knows a browser.

import { forgetKey, pairKey, whoami } from "../api.ts";
import type { Outside } from "./outside.ts";

export type { OnSocket, Socket } from "./outside.ts";
export interface World extends Outside {
  /** Loads the page anew. */
  reload(): void;
  /** Whether it was loaded anew because the core refused it, and hasn't been let in since. */
  wasReloaded(): boolean;
  /** `false`: this browser can't keep it. */
  setReloaded(on: boolean): boolean;
}

/** As a browser says hello, and how soon a page dials again. */
export const PAGE: Pick<Outside, "client" | "retry"> = {
  client: (key) => ({ kind: "browser", key }),
  retry: { first: 100, ms: 1000, most: 15_000 },
};
const RELOADED = "deckhand.reloaded";

/** The browser's own. */
export const browserWorld: World = {
  ...PAGE,
  dial(on) {
    const ws = new WebSocket(`${location.protocol === "https:" ? "wss:" : "ws:"}//${location.host}/ws`);
    ws.binaryType = "arraybuffer";
    ws.onopen = () => on.open();
    ws.onmessage = (event) => on.message(event.data);
    ws.onclose = () => on.close();
    return {
      isOpen: () => ws.readyState === WebSocket.OPEN,
      waiting: () => ws.bufferedAmount,
      send: (bytes) => ws.send(bytes as Uint8Array<ArrayBuffer>),
      close() {
        ws.onopen = ws.onmessage = ws.onclose = null;
        ws.close();
      },
    };
  },
  after(ms, then) {
    const timer = window.setTimeout(then, ms);
    return () => window.clearTimeout(timer);
  },
  now: () => performance.now(),
  random: () => Array.from(crypto.getRandomValues(new Uint8Array(8)), (byte) => byte.toString(16).padStart(2, "0")).join(""),
  key: pairKey,
  forgetKey,
  whoami,
  isVisible: () => document.visibilityState !== "hidden",
  onSight(listener) {
    const look = () => listener(document.visibilityState === "hidden" ? "sleep" : "wake");
    const wake = () => listener("wake");
    document.addEventListener("visibilitychange", look);
    window.addEventListener("online", wake);
    window.addEventListener("pageshow", wake);
    return () => {
      document.removeEventListener("visibilitychange", look);
      window.removeEventListener("online", wake);
      window.removeEventListener("pageshow", wake);
    };
  },
  reload: () => location.reload(),
  wasReloaded() {
    try {
      return sessionStorage.getItem(RELOADED) === "1";
    } catch {
      return false;
    }
  },
  setReloaded(on) {
    try {
      if (on) sessionStorage.setItem(RELOADED, "1");
      else sessionStorage.removeItem(RELOADED);
      return (sessionStorage.getItem(RELOADED) === "1") === on;
    } catch {
      return false;
    }
  },
};
