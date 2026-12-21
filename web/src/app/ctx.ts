// What every component reaches: this page's client (net/client.ts), and the terminal's keys.

import { createContext } from "preact";
import { useContext } from "preact/hooks";
import type { Client } from "../net/client.ts";
import type { Ui } from "../store/types.ts";

export const ClientCtx = createContext<Client>(null as unknown as Client);
export const useClient = () => useContext(ClientCtx);

// Something of the page's is over the terminal: nothing types into or scrolls its program.
export function covering(ui: Pick<Ui, "overlay" | "drawer" | "palette">): boolean {
  const o = ui.overlay;
  return o.link !== null || o.copy !== null || o.select !== null || o.closing !== null || ui.drawer !== "" || ui.palette !== null;
}

export const IS_MAC = /Mac|iPhone|iPad/.test(typeof navigator === "undefined" ? "" : navigator.platform);

// The terminal text size keys (⌘= ⌘- ⌘0; Ctrl+Shift off a Mac, Ctrl alone is the terminal's):
// one bigger (1), smaller (-1), back to the default (0), or not one (null).
const TEXT_SIZE_KEYS: Record<string, number> = { Equal: 1, Minus: -1, Digit0: 0 };
export function textSizeKey(e: KeyboardEvent): number | null {
  const mod = IS_MAC ? e.metaKey && !e.ctrlKey && !e.shiftKey : e.ctrlKey && e.shiftKey && !e.metaKey;
  return mod && !e.altKey && e.code in TEXT_SIZE_KEYS ? TEXT_SIZE_KEYS[e.code] : null;
}

// The palette's: ⌘K on a Mac. Elsewhere Ctrl+K is a shell's own (kill line), so while a terminal
// has the keyboard it takes Ctrl+Shift+K.
export function paletteKey(e: KeyboardEvent, inTerminal: boolean): boolean {
  if (e.altKey || e.code !== "KeyK") return false;
  if (IS_MAC) return e.metaKey && !e.ctrlKey && !e.shiftKey;
  return e.ctrlKey && !e.metaKey && (inTerminal ? e.shiftKey : true);
}
