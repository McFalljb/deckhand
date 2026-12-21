// The whole page over a core that is not there: the real client, store and components, on a link
// that records what is sent. Not a test file itself.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { flush, loadBundle, type Bundle, type FakeElement } from "./fakedom.ts";

const repo = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

// The commands the core takes from a paired browser, read from the core's own tables
// (src/core/command_table.odin, commands.odin web_may_run): what its hello lists as methods.
export function browserMethods(): Set<string> {
  const table = readFileSync(join(repo, "src/core/command_table.odin"), "utf8");
  const rules = readFileSync(join(repo, "src/core/commands.odin"), "utf8");
  const list = (name: string) => {
    const m = new RegExp(`^${name} := \\[\\?\\]string\\{([\\s\\S]*?)\\}`, "m").exec(rules);
    if (!m) throw new Error(`commands.odin has no ${name}`);
    return new Set([...m[1].matchAll(/"([^"]+)"/g)].map((x) => x[1]));
  };
  const here = list("WEB_USER_HERE_OK"), refused = list("WEB_REFUSED"), control = list("WEB_USER_CONTROL_OK");
  const out = new Set<string>();
  for (const line of table.split("\n")) {
    const type = /\{type = "([^"]+)"/.exec(line)?.[1], who = /\bwho = \.(\w+)/.exec(line)?.[1];
    if (!type || !who || refused.has(type) || who === "Internal" || who === "Report") continue;
    if (who === "User_Here" ? here.has(type) : who === "User_Control" ? control.has(type) : true) out.add(type);
  }
  return out;
}

// term.ts's stand-in: a TermView recording what the page asks of it; type() is the user typing.
export const TERM = `
const enc = new TextEncoder();
export const views = [];
export function createTerm() {
  const cb = { input: [] };
  const v = {
    keyboard: [], fonts: [], writes: 0, jumps: 0, shown: false, disposed: false,
    mount() {}, reset() {}, resize() {}, write(_d, done) { v.writes++; done && done(); },
    fit() { return { cols: 100, rows: 30, cellW: 8, cellH: 16 }; },
    scrollToBottom() { v.jumps++; }, focus() {}, blur() { v.shown = false; }, showKeyboard() { v.shown = true; },
    setKeyboard(on) { v.keyboard.push(on); }, setCovered() {}, setScrollReports() {}, stopScroll() {}, setPinch() {}, retheme() {},
    screenText() { return "SCREEN TEXT"; }, allText(n) { return "ALL TEXT " + n; },
    paste(t) { for (const f of cb.input) f(enc.encode(t)); },
    appCursor() { return false; }, setFontSize(px) { v.fonts.push(px); },
    onInput(f) { cb.input.push(f); }, onScrollInput() {}, onPlainInput() {},
    onArmed() {}, onDisarm() {}, resetField() {}, onScrollState(f) { v.scroll = f; }, onOutput(f) { v.output = f; }, onPinch() {}, onLink() {},
    dispose() { v.disposed = true; },
    type(s) { const b = enc.encode(s); for (const f of cb.input) f(b); },
  };
  views.push(v);
  return v;
}`;

export const pageBundle = () =>
  loadBundle(
    `export { Shell } from "./App.tsx";
export { ClientCtx } from "./ctx.ts";
export { TermStream } from "../termstream.ts";
export { Client } from "../net/client.ts";
export { app as store } from "../store/app.ts";
export { initialState } from "../store/store.ts";
export { Store as Replica } from "../state.ts";
export { DiffView, parseUnified } from "../views/Diff.tsx";
export { Markdown } from "../views/Doc.tsx";
export { unpairBrowser } from "../views/Settings.tsx";
export { views as termViews } from "../term.ts";`,
    TERM,
  );

const session = (id: number, o: object = {}) => ({
  id, project: 1, title: `Session ${id}`, home: false, machine: 0, agent: "pi", harness: "pi", active_tab: id * 10, tabs: 1, pinned: false, pi_session_id: `p${id}`, shown_at: 1,
  waiting: false, unseen: false, question: false, error: false, working: false, done: false, attention_tier: "done", sort_order: { recent: id, name: id, created: id, attention: id }, ...o,
});
const tab = (id: number, s: number, kind: string, o: object = {}) => ({ id, session: s, kind, title: `${kind} ${id}`, status: "running", pinned: false, machine: 0, harness: kind === "pi" || kind === "claude" ? kind : "", agent: "idle", waiting: false, ...o });

// A desk with something of everything on it.
export function views(): Record<string, any> {
  return {
    workspaces: {
      selected: 1,
      items: [{ id: 1, display: "app", machine: 0, listed: true }, { id: 2, display: "Chats", group: "chats", machine: 0, listed: false }, { id: 3, display: "far", machine: 2, listed: true, launch_revision: "run1-far" }],
      machines: [{ no: 2, name: "Linux box", status: "offline", action: "Connect", label: "Offline" }, { no: 3, name: "New box", status: "not_installed", action: "Install…", label: "Deckhand is not installed" }],
    },
    sessions: {
      current: 1, home: 9,
      open: [
        session(1, { working: true, attention_tier: "working", active_tab: 10 }),
        session(2, { waiting: true, attention_tier: "needs_you", agent: "claude", harness: "claude" }),
        session(3, { question: true, attention_tier: "needs_you" }),
        session(4, { done: true }),
        session(9, { home: true, title: "Atlas" }),
      ],
      history: [{ id: "old1", title: "An earlier one", harness: "pi", updated_ts: 5, project_id: 1 }],
    },
    tabs: { main_tab: 10, items: [tab(10, 1, "pi"), tab(11, 1, "shell", { status: "exited", exit_message: "zsh ended" }), tab(12, 1, "editor", { title: "main.ts", dirty: true }), tab(13, 1, "changes"), tab(14, 1, "browser"), tab(15, 1, "app"), tab(20, 2, "claude", { waiting: true }), tab(30, 3, "pi"), tab(40, 4, "pi"), tab(90, 9, "pi", { pinned: true })] },
    agents: {
      items: [
        { session: 1, tab: 10, harness: "pi", model: "m", state: "working", panels: [{ id: "tasks", title: "Tasks", rows: [{ id: "r1", title: "Build", badge: "ok", tone: "ok", actions: [{ id: "stop", label: "Stop" }] }] }] },
        { session: 2, tab: 20, harness: "claude", state: "idle", waiting: true, last_message: "Run rm -rf build?" },
        { session: 3, tab: 30, harness: "pi", state: "idle", question: true, action_items: [{ id: "q1", rev: 4, title: "Which one?", mode: "single", status: "open", options: [{ label: "Red" }, { label: "Blue", description: "calm" }] }, { id: "q2", rev: 1, title: "Say more", mode: "open", status: "open" }] },
        { session: 4, tab: 40, harness: "pi", state: "idle" },
      ],
    },
    files: {
      branch: "main",
      outline_symbols: [{ name: "start", kind: "function", line: 3, depth: 0 }],
      changes: {
        selected: 13, branch: "feat/x", loading: false,
        files: [
          { path: "a.ts", status: "M", scope: "uncommitted", staged: true, additions: 1, deletions: 1, selected: true, diff_loading: false, diff: "--- a/a.ts\n+++ b/a.ts\n@@ -1,2 +1,2 @@\n one\n-two\n+TWO" },
          { path: "b.ts", status: "M", scope: "uncommitted", additions: 2, deletions: 0 },
          { path: "new.ts", status: "untracked", scope: "uncommitted", untracked: true, additions: 2, deletions: 0 },
          { path: "gone.ts", status: "D", scope: "committed", additions: 0, deletions: 9 },
        ],
      },
    },
    desk: { current_session: 1, active_tab: 10, session_project: 1 },
    navigation: { left_tab: "sessions" },
    status: { session_count: 4 },
    settings: { theme: "standard", appearance: "dark", text_size: "default", updates: { current: "1.0", latest: "1.1" } },
    jobs: {
      unread: 1,
      items: [
        { id: "nightly", name: "Nightly", schedule_text: "Daily at 09:00", enabled: true, last_at: 5, last_status: "ok", last_headline: "All good", unread: 1, needs_you: ["Pick a version"], needs_you_handled: false, prompt: "Check it" },
        { id: "busy", name: "Busy", enabled: true, running: true, progress: "step 2" },
      ],
      remote: [{ id: "x", machine: 2, name: "There" }],
      runs: [{ id: "r", job_id: "busy", started_at: 1, turns: 1, log_tail: "log" }],
    },
    atlas: {
      name: "Atlas", session: 9, tab: 90, pending: 1, unread: 0, status: { model: "m" },
      inbox: { count: 1, items: [{ id: "prop_1", kind: "rule", summary: "Use tabs", why: "You said so", preview: "+ tabs" }] },
      memory: { total: 1, recent: [{ id: "n1", kind: "note", title: "Likes tea", body: "Green" }] },
      log: { items: [{ change_id: 7, ts: 1, actor: "Atlas", summary: "Changed a rule", undoable: true }] },
    },
    notifications: { unread: 1, items: [{ id: 1, kind: "waiting", title: "Session 2 waits", place: "app", read: false, session: 2, tab: 20, at: 5 }] },
    attention: { needing_you: 2 },
    usage: { items: [{ label: "Max", source: "claude", plan: "max", bars: [{ name: "5h", used: 40, known: true }] }] },
  };
}

export const STATE = {
  projects: { projects: [{ id: 1, machine: 0, group: "none", name: "app", cwd: "/w/app", label: "app" }, { id: 2, machine: 0, group: "chats", name: "Chats", cwd: "/w/chats", label: "Chats" }] },
  sessions: { open_sessions: [1, 2, 3, 4].map((id) => ({ id, cwd: "/w/app" })).concat({ id: 9, cwd: "/w/atlas" }) },
  view: { files: { checkouts: [] as { base: string; path: string }[] } },
  web: { new: [{ machine: 0, projects: [{ harness: "pi", label: "pi" }, { harness: "claude", label: "Claude Code", account: "" }], chats: [{ harness: "pi", label: "pi" }], note: "" }] },
  confirmations: { pending_confirmations: [] as any[] },
};

// The page's key is this pairing's (api.ts): each one gives another. null: the browser unpaired.
export function pairAs(n: number | null): void {
  if (n === null) localStorage.removeItem("deckhand.key");
  else localStorage.setItem("deckhand.key", String(n).repeat(64));
}

export interface Page {
  client: any;
  link: any;
  store: any; // the page's store, as the test left it
  json: any[]; // messages sent
  frames: { ch: number; kind: number; payload: Uint8Array }[];
  runs: any[]; // commands sent
  channels: Map<number, (f: any) => void>;
  emit(m: any): void; // a message from the core
  status(s: any): void; // the link's own status, as link.ts reports it
  back(): void; // the link up again: a new socket, then the core's first view.full on it
  listeners(): number; // on the link's messages of any type
  draw(): Promise<void>;
}

// The page up and drawn, at a width, with those views. onRun answers a command (default: ok).
export async function openPage(b: Bundle, root: FakeElement, opts: { profile?: "compact" | "desktop"; views?: any; state?: any; methods?: Iterable<string>; onRun?: (c: any) => any } = {}): Promise<Page> {
  b.store.setState(b.initialState(), true);
  pairAs(1);
  const json: any[] = [], frames: any[] = [], runs: any[] = [];
  const handlers = new Map<string, Set<(m: any) => void>>();
  const channels = new Map<number, (f: any) => void>();
  let hooks: any;
  const link: any = {
    up: true, serial: 1, host: "Studio", methods: new Set(opts.methods ?? browserMethods()), store: new b.Replica(), took: 0,
    sendJson: (m: any) => (json.push(m), true),
    sendFrame: (ch: number, kind: number, payload: Uint8Array) => (frames.push({ ch, kind, payload }), true),
    onChannel: (ch: number, fn: any) => void (fn ? channels.set(ch, fn) : channels.delete(ch)),
    onJson: (type: string, fn: any) => {
      handlers.set(type, (handlers.get(type) ?? new Set()).add(fn));
      return () => handlers.get(type)!.delete(fn);
    },
    run: async (c: any) => (runs.push(c), (await opts.onRun?.(c)) ?? { ok: true, data: {} }),
    start() {}, takeBack() { link.took++; }, dispose() {},
  };
  const client = new b.Client(b.store, () => null, (h: any) => ((hooks = h), link));
  const emit = (m: any) => handlers.get(m.type)?.forEach((fn) => fn(m));
  client.stream.setProfile(opts.profile ?? "desktop");
  link.store.applyFull({ version: 1, state: { ...STATE, ...opts.state } });
  hooks.status({ kind: "up" });
  hooks.up();
  const full = () => emit({ type: "view.full", rev: 1, profile: opts.profile ?? "desktop", views: opts.views ?? views() });
  full();
  const back = () => {
    link.serial++;
    hooks.status({ kind: "up" });
    hooks.up();
    full();
  };
  const listeners = () => [...handlers.values()].reduce((n, s) => n + s.size, 0);
  const draw = async () => {
    b.render(b.h(b.ClientCtx.Provider, { value: client }, b.h(b.Shell, null)), root as any);
    await flush();
  };
  await draw();
  await flush();
  return { client, link, store: b.store, json, frames, runs, channels, emit, status: (s) => hooks.status(s), back, listeners, draw };
}
