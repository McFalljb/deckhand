// Everything around the link that isn't the protocol: the socket, the clock, whether the page is looked at, and what
// this browser keeps. The tests have a world of their own (tests/core.ts), and nothing else in net/ knows a browser.

import { forgetKey, pairKey, whoami } from "../api.ts";

export interface Socket {
  /** Whether what is sent now goes out. */
  isOpen(): boolean;
  /** Bytes that were sent and haven't left yet. */
  waiting(): number;
  send(bytes: Uint8Array): void;
  /** Nothing is heard of it any more. */
  close(): void;
}
export interface OnSocket {
  open(): void;
  message(data: unknown): void;
  close(code: number): void;
}
export interface World {
  /** A socket to the core this page came from. */
  dial(on: OnSocket): Socket;
  /** Does it once, so many ms from now. It returns how to call that off. */
  after(ms: number, then: () => void): () => void;
  /** ms that only go forward. */
  now(): number;
  /** 16 digits 0-9 a-f, at random. */
  random(): string;
  /** This page's half of the pairing. */
  key(): string | null;
  forgetKey(): void;
  /** Whether this browser is still paired. `null`: nobody answered. */
  whoami(): Promise<{ readonly paired: boolean } | null>;
  isVisible(): boolean;
  /** `wake`: it is looked at again, or the network is back. `sleep`: it is out of sight. It returns how to stop listening. */
  onSight(listener: (what: "wake" | "sleep") => void): () => void;
  /** Loads the page anew. */
  reload(): void;
  /** Whether it was loaded anew because the core refused it, and hasn't been let in since. */
  wasReloaded(): boolean;
  /** `false`: this browser can't keep it. */
  setReloaded(on: boolean): boolean;
}

const RELOADED = "deckhand.reloaded";

/** The browser's own. */
export const browserWorld: World = {
  dial(on) {
    const ws = new WebSocket(`${location.protocol === "https:" ? "wss:" : "ws:"}//${location.host}/ws`);
    ws.binaryType = "arraybuffer";
    ws.onopen = () => on.open();
    ws.onmessage = (event) => on.message(event.data);
    ws.onclose = (event) => on.close(event.code);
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
