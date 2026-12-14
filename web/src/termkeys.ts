// A terminal surface's touch extras that need no DOM (app/Term.tsx TermKeybar and its "↓ Newest"
// button): the scroll-back state, the key bar's sequences and its Paste.

// ---- scroll-back ("↓ Newest") ----
export interface ScrollBackState {
  scrolledUp: boolean;
  newOutput: number;
}

export const AT_BOTTOM: ScrollBackState = { scrolledUp: false, newOutput: 0 };

export function nextScrollBackState(
  prev: ScrollBackState,
  ev: { kind: "scroll"; baseY: number; viewportY: number; alternate: boolean } | { kind: "output"; lines?: number } | { kind: "reset" },
): ScrollBackState {
  if (ev.kind === "reset") return prev.scrolledUp || prev.newOutput ? AT_BOTTOM : prev;
  if (ev.kind === "output") {
    const lines = ev.lines ?? 0;
    if (!prev.scrolledUp || lines <= 0) return prev;
    return { scrolledUp: true, newOutput: prev.newOutput + lines };
  }
  const scrolledUp = !ev.alternate && ev.baseY > ev.viewportY;
  if (!scrolledUp) return prev.scrolledUp || prev.newOutput ? AT_BOTTOM : prev;
  return prev.scrolledUp ? prev : { scrolledUp: true, newOutput: 0 };
}

export function newestButtonLabel(state: ScrollBackState): string {
  if (state.newOutput <= 0) return "↓ Newest";
  return `↓ Newest · ${state.newOutput > 99 ? "99+" : state.newOutput}`;
}

// ---- the key bar ----
export const SHIFT_TAB = "\x1b[Z";

// An arrow key with the bar's sticky Ctrl (5) or Alt (3), else as the program's cursor mode asks.
export function arrowSeq(dir: "A" | "B" | "C" | "D", m: { ctrl: boolean; alt: boolean }, appCursor: boolean): string {
  const mod = m.ctrl ? 5 : m.alt ? 3 : 0;
  return mod ? `\x1b[1;${mod}${dir}` : appCursor ? `\x1bO${dir}` : `\x1b[${dir}`;
}

export type PasteResult = { kind: "pasted"; text: string } | { kind: "empty"; message: string } | { kind: "fallback"; message: string };

// The bar's Paste: the clipboard's text for the terminal, or why not (no async clipboard on a page
// that is not a secure context: the phone's own Paste on the terminal still works).
export async function readClipboardForPaste(opts: { readText?: (() => Promise<string>) | null; secureContext: boolean; attached: boolean }): Promise<PasteResult> {
  if (!opts.attached) return { kind: "empty", message: "Terminal is not connected." };
  if (!opts.secureContext || !opts.readText) {
    return { kind: "fallback", message: "Clipboard access isn't available here — tap the terminal and use your phone's Paste." };
  }
  try {
    const text = await opts.readText();
    if (!text) return { kind: "empty", message: "Clipboard is empty." };
    return { kind: "pasted", text };
  } catch {
    return { kind: "fallback", message: "Clipboard paste was blocked — tap the terminal and use your phone's Paste." };
  }
}
