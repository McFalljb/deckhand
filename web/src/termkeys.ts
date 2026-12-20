// A terminal surface's touch extras that need no DOM (app/Term.tsx PhoneTerm, its "↓ Newest"
// button and composer): the scroll-back state, the key bar's sequences, its Paste, the composer and quick replies.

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

// ---- a phone's message composer (agent tabs: Term.tsx PhoneTerm) ----
// A dictation- and autocorrect-friendly text box under an agent's terminal: its text goes once as
// a paste (bracketed when the program asked), then Enter apart.

export const COMPOSER_MIN_HEIGHT = 44;
export const COMPOSER_MAX_HEIGHT = 132; // ~5 lines

// The box grows with its text up to the cap, then scrolls.
export function composerHeight(scrollHeight: number): { height: number; overflowY: "hidden" | "auto" } {
  const height = Math.max(COMPOSER_MIN_HEIGHT, Math.min(scrollHeight, COMPOSER_MAX_HEIGHT));
  return { height, overflowY: scrollHeight > COMPOSER_MAX_HEIGHT ? "auto" : "hidden" };
}

export function insertTextAt(draft: string, start: number, end: number, text: string): { text: string; cursor: number } {
  const s = Math.max(0, Math.min(start, draft.length));
  const e = Math.max(s, Math.min(end, draft.length));
  return { text: draft.slice(0, s) + text + draft.slice(e), cursor: s + text.length };
}

// Return is a new line in the box; Cmd+Enter or Ctrl+Enter (a hardware keyboard) sends.
export function isComposerSendKey(e: { key: string; metaKey?: boolean; ctrlKey?: boolean; isComposing?: boolean }): boolean {
  return e.key === "Enter" && !e.isComposing && !!(e.metaKey || e.ctrlKey);
}

// Send: a blank box sends nothing (never a bare Enter into a waiting prompt); a terminal not
// attached (a reconnect, a tab starting) sends nothing and keeps the text.
export type ComposePlan = { paste: string } | { noop: true } | { keep: true; error: string };
export function composeSend(text: string, attached: boolean): ComposePlan {
  if (text.trim().length === 0) return { noop: true };
  if (!attached) return { keep: true, error: "Not sent: this tab's terminal is not connected. Your text is still in the box." };
  return { paste: text };
}

// Unsent text per tab (kept across tab and session switches for this page), and whether a tab is
// in Keys rather than the composer; both forget tabs that closed.
export class TabMemo<T> {
  private m = new Map<number, T>();
  get(tabId: number): T | undefined {
    return this.m.get(tabId);
  }
  set(tabId: number, v: T | undefined): void {
    if (v === undefined || (v as unknown) === "") this.m.delete(tabId);
    else this.m.set(tabId, v);
  }
  prune(live: ReadonlySet<number>): void {
    for (const id of this.m.keys()) if (!live.has(id)) this.m.delete(id);
  }
  get size(): number {
    return this.m.size;
  }
}

// ---- quick replies while an agent waits ----
// 1 2 3 y n with ↑ ↓ Enter Esc ^C, in the order each harness's prompts use most.
export type QuickKey = { kind: "seq"; label: string; seq: string; aria?: string } | { kind: "arrow"; label: "↑" | "↓"; dir: "A" | "B"; aria: "Up" | "Down" } | { kind: "ctrl_c"; label: "^C"; aria: "Control C" };

const Q = (label: string, seq = label): QuickKey => ({ kind: "seq", label, seq });
const QK = {
  "1": Q("1"),
  "2": Q("2"),
  "3": Q("3"),
  y: Q("y"),
  n: Q("n"),
  up: { kind: "arrow", label: "↑", dir: "A", aria: "Up" } as QuickKey,
  down: { kind: "arrow", label: "↓", dir: "B", aria: "Down" } as QuickKey,
  enter: Q("Enter", "\r"),
  esc: Q("Esc", "\x1b"),
  cc: { kind: "ctrl_c", label: "^C", aria: "Control C" } as QuickKey,
};
const QUICK_NUMBERED = [QK["1"], QK["2"], QK["3"], QK.up, QK.down, QK.enter, QK.esc, QK.cc, QK.y, QK.n];
const QUICK_YES_NO = [QK.y, QK.n, QK.up, QK.down, QK.enter, QK.esc, QK.cc, QK["1"], QK["2"], QK["3"]];
const QUICK_SHELL = [QK.y, QK.n, QK.enter, QK.cc, QK.esc, QK.up, QK.down, QK["1"], QK["2"], QK["3"]];

// harness: state.ts agentTabKind (null: not an agent)
export function quickReplyKeys(harness: string | null | undefined): readonly QuickKey[] {
  if (harness === "claude" || harness === "codex") return QUICK_NUMBERED;
  if (harness === "pi" || harness === "agy" || harness === "copilot") return QUICK_YES_NO;
  return QUICK_SHELL;
}

export type KeybarKey = QuickKey
  | { kind: "arrow"; label: "←" | "→"; dir: "D" | "C"; aria: "Left" | "Right" }
  | { kind: "modifier"; label: "Ctrl" | "Alt"; mod: "ctrl" | "alt"; aria?: string }
  | { kind: "paste"; label: "Paste"; aria: string };

const NORMAL: readonly KeybarKey[] = [
  QK.esc, Q("Tab", "\t"), { kind: "seq", label: "⇧Tab", seq: SHIFT_TAB, aria: "Shift Tab" },
  { kind: "modifier", label: "Ctrl", mod: "ctrl" }, { kind: "modifier", label: "Alt", mod: "alt" },
  QK.cc, QK.up, QK.down,
  { kind: "arrow", label: "←", dir: "D", aria: "Left" }, { kind: "arrow", label: "→", dir: "C", aria: "Right" },
  { kind: "paste", label: "Paste", aria: "Paste from clipboard" },
];

export function keybarKeys({ waiting, harness }: { waiting: boolean; harness: string | null | undefined }): readonly KeybarKey[] {
  if (!waiting) return NORMAL;
  return quickReplyKeys(harness).map(k => k === QK.enter ? { kind: "seq", label: "↵", seq: "\r", aria: "Enter" } : k);
}
