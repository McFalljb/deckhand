// The phone's choices that need no DOM (Phone.tsx, Palette.tsx, Files.tsx use them; tests too).

import { agentTabKind, isClaudeFamilyTab, tabKind, isTerminalTab, type Panel, type Tab, type WebView } from "../state.ts";
import type { MenuItem, Overlay } from "./ctx.ts";

// ---- agent tabs & composer ----
// Agent tabs (pi, Claude, Codex, Antigravity, Copilot) default to the persistent multi-line
// message composer on phones; shell tabs keep raw terminal typing as the default.
export function isAgentTab(tab: Tab | undefined | null): boolean {
  return agentTabKind(tab) !== null;
}

export const COMPOSER_MIN_HEIGHT = 44;
export const COMPOSER_MAX_HEIGHT = 132; // ~5 lines at 16px * 1.35 + padding

export function composerHeight(
  scrollHeight: number,
  minHeight = COMPOSER_MIN_HEIGHT,
  maxHeight = COMPOSER_MAX_HEIGHT,
): { height: number; overflowY: "hidden" | "auto" } {
  const height = Math.max(minHeight, Math.min(scrollHeight, maxHeight));
  return { height, overflowY: scrollHeight > maxHeight ? "auto" : "hidden" };
}

export function insertTextAt(draft: string, start: number, end: number, text: string): { text: string; cursor: number } {
  const s = Math.max(0, Math.min(start, draft.length));
  const e = Math.max(s, Math.min(end, draft.length));
  return {
    text: draft.slice(0, s) + text + draft.slice(e),
    cursor: s + text.length,
  };
}

// Inside the phone composer, plain Return/Enter inserts a real newline (\n);
// Cmd+Enter or Ctrl+Enter sends from an external hardware keyboard.
export function isComposerSendKey(e: { key: string; metaKey?: boolean; ctrlKey?: boolean; isComposing?: boolean }): boolean {
  return e.key === "Enter" && !e.isComposing && !!(e.metaKey || e.ctrlKey);
}

// Unsent composer drafts per tab id, surviving tab switches, Files/Changes/Deck navigation, and
// Atlas drawer switches, and pruned whenever tabs disappear so the map never leaks.
export class ComposerDrafts {
  private m = new Map<number, string>();
  get(tabId: number): string {
    return this.m.get(tabId) ?? "";
  }
  set(tabId: number, text: string): void {
    if (text) this.m.set(tabId, text);
    else this.m.delete(tabId);
  }
  appendPath(tabId: number, formattedPath: string): string {
    const cur = this.get(tabId);
    const sep = cur && !/\s$/.test(cur) ? " " : "";
    const next = cur + sep + formattedPath;
    this.set(tabId, next);
    return next;
  }
  clear(tabId: number): void {
    this.m.delete(tabId);
  }
  prune(liveTabIds: ReadonlySet<number>): void {
    for (const id of this.m.keys()) {
      if (!liveTabIds.has(id)) this.m.delete(id);
    }
  }
  get size(): number {
    return this.m.size;
  }
  reset(): void {
    this.m.clear();
  }
}

export const composerDrafts = new ComposerDrafts();

// Per-tab composer/keys mode overrides, pruned alongside drafts when tabs disappear so switching
// tab A to Keys, visiting tab B, and returning to tab A remembers tab A's mode.
export class ComposerModes {
  private m = new Map<number, boolean>();
  get(tabId: number): boolean | undefined {
    return this.m.get(tabId);
  }
  set(tabId: number, on: boolean): void {
    this.m.set(tabId, on);
  }
  clear(tabId: number): void {
    this.m.delete(tabId);
  }
  prune(liveTabIds: ReadonlySet<number>): void {
    for (const id of this.m.keys()) {
      if (!liveTabIds.has(id)) this.m.delete(id);
    }
  }
  get size(): number {
    return this.m.size;
  }
  reset(): void {
    this.m.clear();
  }
}

export const composerModes = new ComposerModes();

// ---- typing ----
// A phone types straight into the terminal (its hidden field: termfield.ts). The text box is a
// one-time compose from the session menu, never a saved mode. Before, the keyboard button switched
// to the box and saved that in this browser for good ("deckhand.phoneTyping" = "field"), so the
// terminal never took the keyboard again: that saved choice is dropped once, and never written.
export const OLD_TYPING_KEY = "deckhand.phoneTyping";

// True when this browser was left in the old text-box mode and is now switched back (the caller
// says so once). At most once per page load; a storage that throws, or keeps the key after the
// remove (removeItem failing quietly), counts as done: no toast on every load.
const pageOnce = { done: false };
export function forgetTypingMode(store: { get(k: string): string | null; remove(k: string): void }, once = pageOnce): boolean {
  if (once.done) return false;
  once.done = true;
  try {
    const was = store.get(OLD_TYPING_KEY);
    if (was === null) return false;
    store.remove(OLD_TYPING_KEY);
    return was === "field" && store.get(OLD_TYPING_KEY) === null;
  } catch {
    return false;
  }
}

// The compose box's Send: its text goes once as a paste (bracketed when the program asked), then
// Enter apart. In persistent composer mode (agent tabs), an empty or whitespace-only send is a
// no-op so an accidental tap never sends bare Enter into a waiting permission prompt; in a shell's
// one-time text box, an empty box sends Enter alone and closes. While the terminal is not attached
// (a reconnect, a tab starting) nothing goes: the box stays open with its text.
export type ComposePlan = { paste: string | null; enter: true; close: boolean } | { noop: true } | { keep: true; error: string };
export function composeSend(text: string, attached: boolean, persistent = false): ComposePlan {
  if (persistent && text.trim().length === 0) return { noop: true };
  if (!attached) return { keep: true, error: "Not sent: this tab's terminal is not connected. Your text is still in the box." };
  return { paste: text ? text : null, enter: true, close: !persistent };
}

// The session's ⋯ menu on a phone.
export function phoneSessionItems(o: {
  tab: Tab | undefined;
  terminal: boolean; // the tab on screen is a terminal (the text box types into it)
  composing?: boolean; // the tab currently shows the composer / text box
  smaller(): void;
  larger(): void;
  copy(): void;
  compose(): void;
  toggleCompose?: () => void;
  select(): void; // the terminal's text in a sheet to select from (Phone.tsx SelectSheet)
  closeTab(): void;
  closeSession(): void;
}): MenuItem[] {
  const items: MenuItem[] = [
    { label: "Text smaller", run: o.smaller },
    { label: "Text larger", run: o.larger },
    { label: "Copy screen text", run: o.copy },
  ];
  if (o.terminal) {
    items.push({ label: "Select text", run: o.select });
    if (isAgentTab(o.tab)) {
      const toggle = o.toggleCompose ?? o.compose;
      items.push({ label: o.composing ? "Terminal keys" : "Message composer", run: toggle });
    } else if (o.composing) {
      items.push({ label: "Terminal keys", run: o.toggleCompose ?? o.compose });
    } else {
      items.push({ label: "Type in a text box", run: o.compose });
    }
  }
  items.push({ sep: true });
  if (o.tab && tabKind(o.tab) !== "pi_tab") items.push({ label: "Close this tab", run: o.closeTab });
  items.push({ label: "Close session", run: o.closeSession });
  return items;
}

// ---- an exited tab ----
// The bar over a terminal whose process exited, as the desktop's (Panes.tsx): Restart for an agent
// (pi, Claude, Codex: a Claude tab record), Close for any tab but pi's (it closes with its session).
export function exitBar(tab: Tab): { text: string; restart: string; close: boolean } | null {
  if (tab.status !== "exited") return null;
  const code = tab.exit?.known ? (tab.exit.signal ? `signal ${tab.exit.signal}` : `code ${tab.exit.code}`) : "";
  const k = tabKind(tab);
  return {
    text: `Exited${code ? ` (${code})` : ""}`,
    restart: k === "pi_tab" ? "pi_restart" : isClaudeFamilyTab(k) ? "claude_restart" : "",
    close: k !== "pi_tab",
  };
}

// ---- the palette ----
// Entries that change the desktop window's layout or view: on a phone (one tab at a time, no
// columns) they would only rearrange the Mac's window or a desktop browser's, unseen from here.
// Show the Deck, Show jobs, Filter and New shell tab stay, phone-local there (Palette.tsx).
const DESKTOP_ONLY = new Set([
  "toggle_left",
  "toggle_right",
  "split_right",
  "split_down",
  "close_pane",
  "equalize_panes",
  "zoom_pane",
  "focus_pane_left",
  "focus_pane_right",
  "focus_pane_up",
  "focus_pane_down",
  "dim_panes",
  // a Changes tab placed in the Mac's panes; the left column's sorts and Show hidden (the Mac's
  // sidebar; the filter and its chips are each browser's own)
  "show_changes",
  "show_hidden",
  "sort_projects",
  "sort_sessions",
  "sort_chats",
]);
export const paletteShows = (id: string, phone: boolean): boolean => !(phone && DESKTOP_ONLY.has(id));

// ---- Insert path ----
// A file's path typed into the session's terminal on screen (the focused pane's), by the Mac's drop
// rule (src/core/files_drops.odin pane_drop_text): a shell's path shell-quoted; an agent's prompt's
// plain, quoted only when it must be (a space or a quote, or a word starting / ! $ @, which an
// empty prompt may read as a command or a picker); a space after it, never Enter. Marked
// generated, as the Mac's drop: the core then applies a Codex composer's rule (no picker, not
// while it waits). A name with a control character (C0, DEL, C1) is refused: never typed.
// null: that tab is not a running terminal.
export type InsertPath = { cmd: { type: "send_text"; tab_id: number; text: string; generated: true } } | { error: string };
const CONTROL = /[\x00-\x1f\x7f-\x9f]/;
const MUST_QUOTE = /[ \t'"\\`$]/;
export function insertPath(tabs: Tab[], active: number, path: string): InsertPath | null {
  const t = tabs.find((x) => x.id === active);
  if (!t || !isTerminalTab(t) || t.status !== "running") return null;
  if (CONTROL.test(path)) return { error: "a name has a control character" };
  const shell = !isAgentTab(t);
  const quote = shell || MUST_QUOTE.test(path) || "/!$@".includes(path[0] ?? "");
  const text = (quote ? "'" + path.replaceAll("'", "'\\''") + "'" : path) + " ";
  return { cmd: { type: "send_text", tab_id: t.id, text, generated: true } };
}

// ---- what covers a terminal ----
// A menu, sheet, the palette, another overlay or the agent drawer is over the page: nothing types
// into or scrolls a terminal's program under it. The drawer's own terminal (inDrawer) is not under
// it: it types and scrolls (a menu over it still covers it).
export function covering(o: Overlay, homeOpen: boolean, inDrawer = false): boolean {
  return !!(o.menu || o.sheet || o.palette || o.bell || o.link || o.copy || o.job || o.peek || o.panels || o.select !== null && o.select !== undefined || (homeOpen && !inDrawer));
}

// Whether the Atlas drawer shows. The core's home_open is one flag for the Mac's window (an agent
// may set it too): a phone follows it no more, or a drawer opened at the Mac would cover the phone
// whole. A phone shows its own (Overlay.atlas), opened and closed from the phone.
export function drawerShown(phone: boolean, o: Overlay, homeOpen: boolean): boolean {
  return phone ? !!o.atlas : homeOpen;
}

// Atlas shown or hidden from a button or the palette. A phone opens and closes its own (never the
// core's home_open: the Mac's drawer). The desktop follows the core (set_home).
export function atlasToggle(phone: boolean, localOpen: boolean, homeOpen: boolean): { atlas: boolean; cmd: { type: "set_home"; open: boolean } | null } {
  if (phone) return { atlas: !localOpen, cmd: null };
  return { atlas: false, cmd: { type: "set_home", open: !homeOpen } };
}

// Navigating away from Atlas on desktop web closes the core's home_open so the clicked view renders
// immediately instead of staying hidden behind AtlasPage. On a phone, core's home_open is untouched.
export function desktopLeaveAtlasCmd(phone: boolean, homeOpen: boolean): { type: "set_home"; open: false } | null {
  return !phone && homeOpen ? { type: "set_home", open: false } : null;
}

// Atlas's pi is not running yet (never started, or restored and not started): a phone shows Start
// Atlas, which sends ATLAS_START.
export const atlasNeedsStart = (status: string | undefined): boolean => !status || status === "not_started";

// Atlas's button (the phone's home bar, the desktop's top bar, the palette): once Atlas has a
// session, or before its first start when the core offers it ("web".atlas: pi installed). With no
// session yet the phone's Atlas screen shows Start Atlas, and the desktop's set_home makes it.
export const atlasShown = (homeSession: number, web: WebView | null): boolean => !!homeSession || !!web?.atlas;

// Start Atlas on a phone: the core's start_home starts Atlas's pi and leaves the Mac's drawer and
// keyboard as they are (set_home would open the drawer at the Mac and take its keyboard).
export const ATLAS_START = { type: "start_home" } as const;

// ---- the right column's panels ----
// What the session's agents publish (a pi bridge's panels; a Claude tab's Todos, Subagents and
// Background: claude_panels.odin), as the desktop's right column lists them (Bars.tsx RightPanels):
// each tab's in tab order, one per id (the first). A phone shows them in a sheet (Phone.tsx).
export function sessionPanels(tabs: Tab[], panelsOf: (tabId: number) => Panel[]): Panel[] {
  const out: Panel[] = [];
  const seen = new Set<string>();
  for (const t of tabs)
    for (const p of panelsOf(t.id))
      if (!seen.has(p.id)) {
        seen.add(p.id);
        out.push(p);
      }
  return out;
}

// The phone's own folds in its panels sheet, per session (a fold in one session's sheet never
// folds another's Todos), never sent to the core (the Mac's folds are set_panel_collapsed).
export class PanelFolds {
  private m = new Map<number, Set<string>>();
  has(session: number, panel: string): boolean {
    return !!this.m.get(session)?.has(panel);
  }
  toggle(session: number, panel: string): void {
    const s = this.m.get(session) ?? new Set<string>();
    if (s.has(panel)) s.delete(panel);
    else s.add(panel);
    this.m.set(session, s);
  }
}

// A panel as drawn: a bridge's first head row is its title ("Todos 3/4"), as the window draws it.
export function panelView(p: Panel): { head: string; rows: Panel["rows"] } {
  return p.rows[0]?.head ? { head: p.rows[0].text, rows: p.rows.slice(1) } : { head: p.title, rows: p.rows };
}

// ---- file editing ----
// The file editor (Code.tsx CodeEdit) on a phone: 16 px text (iOS and Chrome on iOS zoom the page
// into a field whose text is smaller, and stay zoomed), so a taller line (.code-edit.phone).
export function codeMetrics(phone: boolean): { cls: string; lineH: number } {
  return phone ? { cls: "code-edit phone", lineH: 22 } : { cls: "code-edit", lineH: 18 };
}

// ---- Atlas mobile tabs ----
// Narrow phone screens use crisp short labels so all 6 tabs fit cleanly in a horizontal strip.
export type AtlasTabId = "chat" | "inbox" | "instructions" | "mods" | "memory" | "history";

export function atlasTabs(phone: boolean): ReadonlyArray<readonly [AtlasTabId, string]> {
  return phone
    ? [
        ["chat", "Chat"],
        ["inbox", "Inbox"],
        ["instructions", "Skills"],
        ["mods", "Mods"],
        ["memory", "Memory"],
        ["history", "Safety"],
      ]
    : [
        ["chat", "Chat"],
        ["inbox", "Inbox"],
        ["instructions", "Instructions & Skills"],
        ["mods", "Mods"],
        ["memory", "Memory"],
        ["history", "History & Safety"],
      ];
}

// ---- Bell notification routing ----
// On a phone, job notifications open the phone's Jobs screen directly without changing the Mac's
// sidebar tab; on desktop, they switch the left column to Jobs and show home.
export type BellRoute =
  | { kind: "session"; sessionId: number; tabId?: number }
  | { kind: "jobs"; screen: "jobs" | "home"; setLeftTab: boolean }
  | { kind: "none" };

export function bellNotificationRoute(
  entry: { session_id?: number; tab_id?: number; job_id?: string },
  hasSession: boolean,
  phone: boolean,
): BellRoute {
  if (entry.session_id && hasSession) {
    return { kind: "session", sessionId: entry.session_id, tabId: entry.tab_id || undefined };
  }
  if (entry.job_id) {
    return phone
      ? { kind: "jobs", screen: "jobs", setLeftTab: false }
      : { kind: "jobs", screen: "home", setLeftTab: true };
  }
  return { kind: "none" };
}

// ---- phone terminal scroll-back ("↓ Newest") ----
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

// ---- phone key bar: Shift+Tab & Paste ----
export const SHIFT_TAB = "\x1b[Z";

export type PasteResult =
  | { kind: "pasted"; text: string }
  | { kind: "empty"; message: string }
  | { kind: "fallback"; openCompose: boolean; message: string };

export async function readClipboardForPaste(opts: {
  readText?: (() => Promise<string>) | null;
  secureContext: boolean;
  attached: boolean;
  canCompose: boolean;
}): Promise<PasteResult> {
  if (!opts.attached) {
    return { kind: "empty", message: "Terminal is not connected." };
  }
  if (!opts.secureContext || !opts.readText) {
    return {
      kind: "fallback",
      openCompose: opts.canCompose,
      message: opts.canCompose
        ? "Clipboard access isn't available here — paste into the text box below."
        : "Clipboard access isn't available here — tap the terminal and use your phone's Paste.",
    };
  }
  try {
    const text = await opts.readText();
    if (!text) return { kind: "empty", message: "Clipboard is empty." };
    return { kind: "pasted", text };
  } catch {
    return {
      kind: "fallback",
      openCompose: opts.canCompose,
      message: opts.canCompose
        ? "Clipboard paste was blocked — paste into the text box below."
        : "Clipboard paste was blocked — tap the terminal and use your phone's Paste.",
    };
  }
}

export async function readClipboardForComposer(opts: {
  readText?: (() => Promise<string>) | null;
  secureContext: boolean;
}): Promise<PasteResult> {
  if (!opts.secureContext || !opts.readText) {
    return {
      kind: "fallback",
      openCompose: false,
      message: "Clipboard access isn't available here — tap the message box and use your phone's Paste.",
    };
  }
  try {
    const text = await opts.readText();
    if (!text) return { kind: "empty", message: "Clipboard is empty." };
    return { kind: "pasted", text };
  } catch {
    return {
      kind: "fallback",
      openCompose: false,
      message: "Clipboard paste was blocked — tap the message box and use your phone's Paste.",
    };
  }
}
