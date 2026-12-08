// The phone's choices that need no DOM (Phone.tsx, Palette.tsx, Files.tsx use them; tests too).

import {
  agentTabKind,
  isClaudeFamilyTab,
  isPinnedTab,
  tabKind,
  isTerminalTab,
  type ActionItem,
  type AgentTabKind,
  type Panel,
  type PendingConfirmation,
  type Store,
  type Tab,
  type WebAttention,
  type WebView,
} from "../state.ts";
import { tabView, type Dot } from "../status.ts";
import type { WebBar } from "./bars.ts";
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
  if (o.tab && !isPinnedTab(o.tab) && tabKind(o.tab) !== "pi_tab") items.push({ label: "Close this tab", run: o.closeTab });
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
// A menu, sheet, the palette, another overlay or the phone's Atlas overlay is over the page:
// nothing types into or scrolls a terminal's program under it. The phone Atlas overlay's own
// terminal (inDrawer) is not under it: it types and scrolls (a menu over it still covers it).
// On desktop, Atlas renders as a regular session inside <SessionPanes> (drawerShown is false),
// so Atlas's Chat, Shell, and Claude terminals receive full keyboard and scroll input.
export function covering(o: Overlay, atlasOverlayShown: boolean, inDrawer = false): boolean {
  return !!(o.menu || o.sheet || o.palette || o.bell || o.link || o.copy || o.job || o.peek || o.panels || o.compactPanels || (o.select !== null && o.select !== undefined) || (atlasOverlayShown && !inDrawer));
}

// Whether an Atlas overlay drawer covers the underlying view. Only a phone shows Atlas as an overlay
// (Overlay.atlas, independent of the Mac's current_session / home_open). Desktop renders Atlas
// directly inside <SessionPanes> like any other session, never as a covering overlay.
export function drawerShown(phone: boolean, o: Overlay, _homeOpen = false): boolean {
  return phone && !!o.atlas;
}

// Atlas shown or hidden from a button or the palette. A phone opens and closes its own (never the
// core's home_open: the Mac's current session). The desktop toggles Atlas as current_session via set_home.
export function atlasToggle(phone: boolean, localOpen: boolean, homeOpen: boolean): { atlas: boolean; cmd: { type: "set_home"; open: boolean } | null } {
  if (phone) return { atlas: !localOpen, cmd: null };
  return { atlas: false, cmd: { type: "set_home", open: !homeOpen } };
}

// On desktop, focusing another session already clears home_open in core, and switching sidebar tabs
// (Files, Jobs, Settings) keeps Atlas active; on a phone, core's home_open is untouched.
export function desktopLeaveAtlasCmd(_phone: boolean, _homeOpen: boolean): null {
  return null;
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

// ---- attention-first initial phone route ----
// When the phone web app opens on the default root route (no explicit #s/<id>, #deck, #jobs, or
// #settings hash), land directly on the Deck once initial state arrives if any session needs
// attention. One-shot: once resolved or once the user explicitly navigates, never hijack back.
export function hasDeckAttention(web: WebView | null | undefined): boolean {
  if (!web) return false;
  if ((web.fleet?.waiting ?? 0) > 0 || (web.fleet?.errors ?? 0) > 0) return true;
  return Array.isArray(web.deck) && web.deck.some((r) => r.group === "needs_you");
}

export function initialPhoneScreen(opts: {
  phone: boolean;
  ready: boolean;
  web: WebView | null;
  hash: string;
  currentScreen: "home" | "session" | "deck" | "jobs" | "settings" | "usage";
  alreadyResolved: boolean;
}): { resolved: boolean; nextScreen: "deck" | null } {
  if (opts.alreadyResolved) return { resolved: true, nextScreen: null };
  const cleanHash = opts.hash.replace(/^#/, "");
  if (cleanHash !== "" || opts.currentScreen !== "home") {
    return { resolved: true, nextScreen: null };
  }
  if (!opts.ready || !opts.web) return { resolved: false, nextScreen: null };
  if (opts.phone && hasDeckAttention(opts.web)) {
    return { resolved: true, nextScreen: "deck" };
  }
  return { resolved: true, nextScreen: null };
}

// ---- inline Needs-you actions on Deck cards ----
// Builds the safe Confirm command for a parked confirmation matching Overlays.tsx ConfirmBar:
// verifies the token is still pending and has a command object before returning { ...cmd, confirm }.
export function confirmPendingCommand(
  confirmations: readonly PendingConfirmation[],
  token: string,
): { ok: true; command: Record<string, unknown>; fsChanged: boolean } | { ok: false; stale?: boolean; error?: string } {
  const c = confirmations.find((x) => x.token === token);
  if (!c) return { ok: false, stale: true };
  if (!c.command || typeof c.command !== "object") {
    return { ok: false, error: "This needs a newer page to confirm: cancel it, or confirm it at the Mac" };
  }
  const cmd = c.command as { type?: string };
  return {
    ok: true,
    command: { ...c.command, confirm: token },
    fsChanged: cmd.type === "delete_path" || cmd.type === "rename_path",
  };
}

// Finds a pending confirmation originated by one of this session's tabs (preferring preferredTabId).
// Matches caller.tab_id only (never target command.tab_id / command.session) so a foreign caller
// targeting this session cannot hijack its Needs-you card.
export function sessionPendingConfirmation(
  confirmations: readonly PendingConfirmation[],
  tabIds: ReadonlySet<number>,
  preferredTabId = 0,
): PendingConfirmation | null {
  const callerTabId = (c: PendingConfirmation): number =>
    typeof c.caller?.tab_id === "number" ? c.caller.tab_id : 0;
  if (preferredTabId && tabIds.has(preferredTabId)) {
    const exact = confirmations.find((c) => callerTabId(c) === preferredTabId);
    if (exact) return exact;
  }
  for (const c of confirmations) {
    const tid = callerTabId(c);
    if (tid && tabIds.has(tid)) return c;
  }
  return null;
}

export interface SessionActionItem {
  tabId: number;
  item: ActionItem;
}

// Open (unanswered) action items published across a session's tabs, preferring preferredTabId first.
export function sessionActionItems(
  tabs: readonly Tab[],
  itemsOf: (tabId: number) => readonly ActionItem[],
  preferredTabId = 0,
): SessionActionItem[] {
  const ordered = preferredTabId
    ? [...tabs.filter((t) => t.id === preferredTabId), ...tabs.filter((t) => t.id !== preferredTabId)]
    : tabs;
  const out: SessionActionItem[] = [];
  for (const t of ordered) {
    for (const it of itemsOf(t.id)) {
      if (it.status === "open") out.push({ tabId: t.id, item: it });
    }
  }
  return out;
}

export type DeckCardAction =
  | { kind: "confirmation"; confirmation: PendingConfirmation }
  | { kind: "bar"; bar: WebBar }
  | { kind: "action_item"; tabId: number; item: ActionItem; more: number; previewOptions: string[] }
  | { kind: "jump"; label: "Reply" | "Open" }
  | { kind: "none" };

// Decides the compact inline action strip for a Needs-you Deck card.
// Safety rules:
// - Never sends blind raw terminal input ("y"/"\r") from a Deck card.
// - Never sends action_item_answer from web (core enforces who = .User_Here for local Mac only):
//   surfaces the open action item preview + "Answer" jump into the session/Panels view instead.
// - Only attaches confirmations originated by this session's tabs (caller.tab_id).
// - Only surfaces waiting-tone per-tab webbars (b.tab === targetTab.id && b.tone === "waiting"),
//   never info/error bars (such as Restart/Reload) or harness-wide bars (b.tab === 0), and ranks
//   open action items ahead of waiting bars.
export function deckCardAction(opts: {
  group: WebAttention["group"];
  tabs: readonly Tab[];
  targetTab: Tab | undefined;
  confirmations: readonly PendingConfirmation[];
  tabBars: readonly WebBar[];
  openActionItems: readonly SessionActionItem[];
  dot: Dot;
  phone: boolean;
}): DeckCardAction {
  if (opts.group !== "needs_you") return { kind: "none" };
  const tabIds = new Set(opts.tabs.map((t) => t.id));
  const preferredTabId = opts.targetTab?.id ?? 0;

  const conf = sessionPendingConfirmation(opts.confirmations, tabIds, preferredTabId);
  if (conf) return { kind: "confirmation", confirmation: conf };

  if (opts.openActionItems.length > 0) {
    const first = opts.openActionItems[0];
    const options = Array.isArray(first.item.options) ? first.item.options : [];
    const previewOptions =
      (first.item.mode === "single" || first.item.mode === "multi") && options.length > 0
        ? options.slice(0, 3).map((o) => o.label)
        : [];
    return {
      kind: "action_item",
      tabId: first.tabId,
      item: first.item,
      more: opts.openActionItems.length - 1,
      previewOptions,
    };
  }

  if (preferredTabId) {
    const bar = opts.tabBars.find((b) => b.tab === preferredTabId && b.tone === "waiting" && b.actions.length > 0);
    if (bar) return { kind: "bar", bar };
  }

  if (opts.phone) {
    return { kind: "jump", label: opts.dot === "error" ? "Open" : "Reply" };
  }
  return { kind: "none" };
}

// ---- agent-aware waiting key bar ----
// Keeps ↑, ↓, Enter, Esc, and ^C always accessible alongside quick answers (1, 2, 3, y, n),
// ordered by each harness's highest-frequency prompts so key controls sit immediately on screen.
export type WaitingBarKey =
  | { kind: "seq"; label: string; seq: string; aria?: string; wide?: boolean }
  | { kind: "arrow"; label: "↑" | "↓"; dir: "A" | "B"; aria: "Up" | "Down" }
  | { kind: "ctrl_c"; label: "^C"; aria: "Control C" };

const WK_1: WaitingBarKey = { kind: "seq", label: "1", seq: "1" };
const WK_2: WaitingBarKey = { kind: "seq", label: "2", seq: "2" };
const WK_3: WaitingBarKey = { kind: "seq", label: "3", seq: "3" };
const WK_Y: WaitingBarKey = { kind: "seq", label: "y", seq: "y" };
const WK_N: WaitingBarKey = { kind: "seq", label: "n", seq: "n" };
const WK_UP: WaitingBarKey = { kind: "arrow", label: "↑", dir: "A", aria: "Up" };
const WK_DOWN: WaitingBarKey = { kind: "arrow", label: "↓", dir: "B", aria: "Down" };
const WK_ENTER: WaitingBarKey = { kind: "seq", label: "Enter", seq: "\r", wide: true };
const WK_ESC: WaitingBarKey = { kind: "seq", label: "Esc", seq: "\x1b" };
const WK_CTRL_C: WaitingBarKey = { kind: "ctrl_c", label: "^C", aria: "Control C" };

const WAITING_CLAUDE_CODEX: readonly WaitingBarKey[] = [WK_1, WK_2, WK_3, WK_UP, WK_DOWN, WK_ENTER, WK_ESC, WK_CTRL_C, WK_Y, WK_N];
const WAITING_PI_FAMILY: readonly WaitingBarKey[] = [WK_Y, WK_N, WK_UP, WK_DOWN, WK_ENTER, WK_ESC, WK_CTRL_C, WK_1, WK_2, WK_3];
const WAITING_SHELL: readonly WaitingBarKey[] = [WK_Y, WK_N, WK_ENTER, WK_CTRL_C, WK_ESC, WK_UP, WK_DOWN, WK_1, WK_2, WK_3];

export function waitingBarKeys(harness: AgentTabKind | null | undefined): readonly WaitingBarKey[] {
  if (harness === "claude" || harness === "codex") return WAITING_CLAUDE_CODEX;
  if (harness === "pi" || harness === "agy" || harness === "copilot") return WAITING_PI_FAMILY;
  return WAITING_SHELL;
}

// ---- "Next waiting" navigation & guarded header swipe ----
export interface WaitingTargetResult {
  target: WebAttention | null;
  count: number;
}

export function nextWaitingTarget(
  deckRows: readonly WebAttention[] | null | undefined,
  currentSessionId: number,
  currentTabId = 0,
  direction: 1 | -1 = 1,
): WaitingTargetResult {
  const needs = (deckRows ?? []).filter((r) => r.group === "needs_you");
  if (needs.length === 0) return { target: null, count: 0 };

  const isCurrent = (r: WebAttention): boolean =>
    r.session === currentSessionId && (r.tab === 0 || currentTabId === 0 || r.tab === currentTabId);

  const othersCount = needs.reduce((n, r) => n + (isCurrent(r) ? 0 : 1), 0);
  if (othersCount === 0) return { target: null, count: 0 };

  const curIdx = needs.findIndex(isCurrent);
  if (curIdx < 0) {
    return { target: direction >= 0 ? needs[0] : needs[needs.length - 1], count: othersCount };
  }

  const step = direction >= 0 ? 1 : -1;
  for (let offset = 1; offset < needs.length; offset++) {
    const idx = (curIdx + step * offset + needs.length) % needs.length;
    if (!isCurrent(needs[idx])) return { target: needs[idx], count: othersCount };
  }
  return { target: null, count: 0 };
}

export const HEADER_SWIPE_MIN_X = 48;
export const HEADER_SWIPE_MAX_MS = 600;
export const HEADER_SWIPE_AXIS_RATIO = 1.5;
export const HEADER_SWIPE_EDGE_PX = 24;

export interface HeaderSwipeInput {
  startX: number;
  startY: number;
  endX: number;
  endY: number;
  elapsedMs: number;
  multiTouch?: boolean;
}

// Guarded horizontal swipe on PhoneSession's header (.phone-bar):
// Returns +1 (swipe left -> next waiting), -1 (swipe right -> previous waiting), or 0.
// Ignores swipes starting within the left screen edge (< 24px, e.g. iOS Safari back-swipe).
export function detectHeaderSwipe(ev: HeaderSwipeInput): -1 | 0 | 1 {
  if (ev.multiTouch) return 0;
  if (ev.startX < HEADER_SWIPE_EDGE_PX) return 0;
  if (ev.elapsedMs < 0 || ev.elapsedMs > HEADER_SWIPE_MAX_MS) return 0;
  const dx = ev.endX - ev.startX;
  const dy = ev.endY - ev.startY;
  const ax = Math.abs(dx);
  const ay = Math.abs(dy);
  if (ax < HEADER_SWIPE_MIN_X) return 0;
  if (ax <= ay * HEADER_SWIPE_AXIS_RATIO) return 0;
  return dx < 0 ? 1 : -1;
}

// ---- PhoneHome Atlas header status ----
export interface AtlasHeaderStatus {
  dot: "waiting" | "error" | "working" | "unseen" | "none";
  unread: number;
}

export function atlasHeaderStatus(store: Store): AtlasHeaderStatus {
  const unread = Math.max(0, Number(store.agent?.unread ?? 0));
  const home = store.session(store.homeSession);
  const tab = home ? store.tabs(home.id)[0] : undefined;
  if (!tab) return { dot: "none", unread };
  const tv = tabView(store, tab);
  if (tv.dot === "waiting" || tv.dot === "question" || tab.waiting || tab.question) {
    return { dot: "waiting", unread };
  }
  if (tv.dot === "error" || tab.agent === "error") {
    return { dot: "error", unread };
  }
  if (tv.dot === "working" || tab.agent === "working") {
    return { dot: "working", unread };
  }
  if (tv.dot === "unseen" || tab.unseen) {
    return { dot: "unseen", unread };
  }
  return { dot: "none", unread };
}

export function atlasButtonLabel(name: string, status: AtlasHeaderStatus): string {
  const parts = [name];
  if (status.dot === "waiting") parts.push("needs you");
  else if (status.dot === "error") parts.push("error");
  else if (status.dot === "working") parts.push("working");
  else if (status.dot === "unseen") parts.push("finished");
  if (status.unread > 0) parts.push(`${status.unread} unread`);
  return parts.join(", ");
}
