// The dialogs over the work, against the shipped store and a `deckhand-ui` that writes down what it is
// told and closes its layers as the runtime does: `on_close` comes after the handler that closed one. What
// the runtime refuses is refused here too: a method a component does not have, a handler that answers with a
// promise, a command, an argument, an action or an icon there is none of.

import { test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { all, load } from "./load";

export const [lib] = (await load({}, "lib/store.js")) as [typeof import("../lib/store.js")];
export const { applyViewDelta, applyViewFull, createDeckhandStore, store } = lib;
export const ROOT = new URL("..", import.meta.url).pathname;
export const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
export const UI = read("types/deckhand-ui.d.ts");
export const API = read("types/deckhand.d.ts");
export const COMPONENTS = [...UI.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);
export const STATES = [...UI.matchAll(/export const (\w+State): \{ \(/g)].map(([, name]) => name);
export const REFUSED = new Map([...UI.matchAll(/export type (\w+)Element = [^\n]*\{\n([\s\S]*?)\n  \};?/g)].map(([, name, body]) => [name, new Set([...body.matchAll(/^    (\w+)\(unavailable: never\)/gm)].map(([, method]) => method))]));

/** The core's commands (src/core/command_table.odin): each argument, and whether it can be left out. */
export const COMMANDS = new Map(
  [...read("../../src/core/command_table.odin").matchAll(/^\t\{type = "([\w.]+)", (?:args = "([^"]*)", )?/gm)].map(([, type, args = ""]) => [
    type, new Map(args.split(/, | \| /).filter(Boolean).map((arg) => [arg.replace("?", ""), arg.endsWith("?")])),
  ]),
);
/** What the window's own link takes besides (`cmd:"ui"` in commands.odin; `harness` of New_Claude_Session, claude.odin). */
export const BESIDES = new Map([["focus_session", ["reopen"]], ["new_claude_session", ["harness"]]]);
export const ACTIONS = new Set([...API.slice(API.indexOf("export type ActionId ="), API.indexOf("export interface Commands {")).matchAll(/^    \| "([\w.]+)"/gm)].map(([, id]) => id));
/** The icons that are in the window: the library's (assets.rs of deckhand-shell compares the list with it), and Deckhand's own. */
export const ICONS = new Set([...read("tests/library-icons.txt").split("\n"), ...readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""))]);

// ---- the runtime ----

export type Drawn = { component: string; args: any[]; calls: { name: string; args: any[] }[] };

export const guarded = (name: string, handler: any) => (...given: any[]) => {
  const answer = handler(...given);
  if (answer != null && !["boolean", "number", "string"].includes(typeof answer)) throw new TypeError(`${name}: component callbacks may only return null, boolean, finite number, or string`);
  return answer;
};

export function element(component: string, args: any[]): any {
  const drawn: Drawn = { component, args, calls: [] };
  const self: any = new Proxy({}, {
    get: (_, name) => {
      if (name === "drawn") return drawn;
      if (["id", "group", "group_hover"].includes(String(name)) || REFUSED.get(component)?.has(String(name))) throw new TypeError(`${component} has no ${String(name)}`);
      return (...given: any[]) => {
        const handles = String(name).startsWith("on_");
        drawn.calls.push({ name: String(name), args: handles ? [guarded(`${component}.${String(name)}`, given[0])] : given });
        if (name === "on_close") args[0].on_close = drawn.calls.at(-1)!.args[0];
        if (name === "when" && given[0]) given[1](self);
        return self;
      };
    },
  });
  return self;
}

/** What the runtime does once a handler has returned. */
export let effects: (() => void)[] = [];
export const flush = () => {
  while (effects.length > 0) effects.shift()!();
};

export function state(kind: string, args: any[]) {
  const heard: [string, any][] = [];
  const close = (committed: boolean) => {
    if (!self.shown) return false;
    self.shown = false;
    effects.push(() => self.on_close?.(committed, cx));
    return true;
  };
  const self = {
    kind, args, shown: false, dirty: false, focused: 0, current: args[1] ?? "", on_close: undefined as any,
    value: () => self.current,
    set_value(value: string) {
      self.current = value;
      for (const [event, handler] of heard) if (event === "change") handler({}, cx);
    },
    on: (event: string, handler: any) => heard.push([event, guarded(`${kind}.on(${event})`, handler)]) > 0,
    focus: () => void self.focused++,
    open: () => void (self.shown || Object.assign(self, { shown: true, dirty: false })),
    is_open: () => self.shown,
    dismiss: () => void close(false),
    commit: () => close(true),
    close() {
      throw new Error("close() takes every layer over this one with it: dismiss()");
    },
    set_dirty: (dirty: boolean) => void (self.shown && (self.dirty = dirty)),
    release() {},
  };
  return self;
}

export let sent: any[] = [];
export let ran: string[] = [];
export let toasts: string[] = [];
export let answers: Record<string, any> = {};
export let tasks: Promise<unknown>[] = [];
export let timers: (() => void)[] = [];
export const cx: any = {
  theme: () => ({ colors: { background: "the theme's" } }),
  notify() {},
  stop_propagation() {},
  sleep: async () => {},
  timer: {
    after: (_ms: number, body: (cx: any) => unknown) => {
      let gone = false;
      timers.push(() => !gone && body(cx));
      return { cancel: () => (gone = true) };
    },
  },
  spawn: (body: (cx: any) => Promise<unknown>) => ({ task: tasks.push(body(cx)) }),
};
export const settled = async () => {
  for (let i = 0; i < 8; i++) {
    while (timers.length > 0) timers.shift()!();
    await Promise.resolve();
    while (tasks.length > 0) await Promise.all(tasks.splice(0));
  }
  flush();
};

export type Watched = { select: (state: any) => any; same: (a: any, b: any) => boolean; value: any; changes: number };
export let watching: Watched[] = [];
store.subscribe((now) => {
  for (const one of watching) {
    const next = one.select(now);
    if (one.same(one.value, next)) continue;
    one.value = next;
    one.changes++;
  }
});
export const mergeUi = (partial: any) => store.setState((now) => ({ ui: Object.fromEntries(Object.entries({ ...now.ui, ...partial }).filter(([, value]) => value != null)) }));

export const made = (names: string[], make: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => make(name, args) }]));
export const DECKHAND = {
  store,
  setUi: mergeUi,
  pickFolder: async () => null,
  toast: (text: string) => void toasts.push(text),
  async command(request: any) {
    const known = COMMANDS.get(request.type);
    if (!known) throw new Error(`no command ${request.type}`);
    const given = Object.keys(request).filter((name) => name !== "type" && request[name] !== undefined);
    const wrong = given.filter((name) => !known.has(name) && !BESIDES.get(request.type)?.includes(name));
    const missing = [...known].filter(([name, optional]) => !optional && !given.includes(name)).map(([name]) => name);
    if (wrong.length > 0 || missing.length > 0) throw new Error(`${request.type}: unknown ${wrong}, missing ${missing}`);
    sent.push(request);
    return answers[request.type] ?? { ok: true };
  },
  run(id: string) {
    if (!ACTIONS.has(id)) throw new Error(`no action ${id}`);
    ran.push(id);
  },
  watch(select: any, same: any = Object.is) {
    const one: Watched = { select, same, value: select(store.getState()), changes: 0 };
    watching.push(one);
    return { get value() { return one.value; } };
  },
};

export const [{ messageTo, refusalOf, sessionRefusal, takersOf }, { default: Modals, FOCUS }, { WIDTHS }, { groupOf }, { spanOf, until }] = await load(
  { "gpui-kit": { View: class {} }, "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) }, deckhand: DECKHAND, "../../lib/store.js": lib },
  "panels/modals/agents.js", "panels/modals/main.js", "panels/modals/chrome.js", "panels/modals/fleet.js", "panels/modals/usage.js",
);

// ---- looking at the panel ----

/** Another panel changes the window's own slice. */
export const setUi = (partial: any) => (mergeUi(partial), flush());

export let panel: any;
export const draw = () => all(panel.render(cx));
export const last = (one: Drawn, method: string) => one.calls.findLast((call) => call.name === method)?.args[0];
export const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
export const texts = () => named("Text").map((one) => one.args[0]);
export const pressable = (one: Drawn) => last(one, "on_click") && last(one, "disabled") !== true;
export const button = (id: string) => draw().find((one) => /Button$/.test(one.component) && one.args[0] === id)!;
export const act = (does: () => void) => (does(), flush());
export const press = (id: string) => {
  if (!button(id) || !pressable(button(id))) throw new Error(`cannot press ${id}`);
  act(() => last(button(id), "on_click")({}, cx));
};
export const rows = () => named("Row").filter(pressable).map((row) => last(row, "label"));
export const click = (label: string) => {
  const row = named("Row").find((one) => pressable(one) && last(one, "label") === label);
  if (!row) throw new Error(`no row ${label} in ${rows().join(" | ")}`);
  act(() => last(row, "on_click")({}, cx));
};
export const pick = (id: string, index: number) => act(() => last(named("SegmentedControl", id)[0], "on_select")(index, cx));
/** The dialogs on screen, by their titles. */
export const open = () => named("FormModal").filter((one) => one.args[0].is_open()).map((one) => one.args[1]);
export const top = () => named("FormModal").filter((one) => one.args[0].is_open()).at(-1)!;
export const submit = () => {
  if (last(top(), "submit_disabled") === true) throw new Error("it cannot be submitted");
  act(() => last(top(), "on_submit")(cx));
};
/** Escape, or a click beside it: the runtime closes the layer and then says so. */
export const escape = () => act(() => top().args[0].dismiss());
export const flags = () => Object.keys(store.getState().ui).filter((name) => /^(projects|chats|machines|fleet|usage|notifications|message)_open$/.test(name));

// ---- the core's views ----

export const NOW = Math.floor(Date.now() / 1000);
export const session = (id: number, more: any = {}) => ({
  id, project: 1, title: `Session ${id}`, agent: "pi", machine: 0, active_tab: id * 10, pi_session_id: `pi-${id}`, quick: "idle", attention_rank: 4, shown_at: NOW - 60 * id,
  sort_order: { recent: id, name: id, created: id, attention: id }, ...more,
});
export const spent = (tokens: number, cost: number) => ({ tokens, input: tokens, output: 0, cache_read: 0, cache_write: 0, turns: 3, cost });
export const VIEWS = () => ({
  workspaces: {
    selected: 1, host: "studio", sort: "name", allowed: {}, can_forget_missing: true, recent_folders: [{ id: "r1", label: "notes", path: "/me/notes" }], machines_enabled: true,
    machines: [{ no: 7, name: "box", status: "online", label: "Online", harnesses: { pi: true, claude: true, codex: false } }, { no: 8, name: "mini", status: "offline", label: "Offline", harnesses: {} }],
    items: [
      { id: 1, name: "deckhand", label: "me/deckhand", cwd: "/me/deckhand", repo: true, listed: true, machine: 0 },
      { id: 2, name: "website", label: "me/website", cwd: "/me/website", repo: true, listed: true, pinned: true, pin_index: 0, machine: 0 },
      { id: 4, label: "Chats", group: "chats", kind: "chat", machine: 0 },
      { id: 6, name: "server", label: "me/server", cwd: "/srv/server", repo: true, listed: true, machine: 7, launch_revision: "rev-1" },
      { id: 7, name: "far", label: "me/far", cwd: "/srv/far", repo: true, listed: true, machine: 8 },
    ],
    docks: [],
  },
  sessions: {
    current: 1,
    open: [
      session(1, { working: true, quick: "running", attention_rank: 3 }),
      session(2, { project: 2, title: "Fix login", agent: "claude", harness: "claude", waiting: true, quick: "waiting", attention_rank: 1 }),
      session(3, { title: "Broken", error: true, attention_rank: 1 }),
      session(4, { project: 4, title: "What is Odin", agent: "claude", harness: "claude" }),
      session(5, { project: 4, title: "Rename me", pi_rename: true, unseen: true, done: true, attention_rank: 2 }),
      session(6, { project: 6, machine: 7, title: "Far away" }),
      session(7, { project: 7, machine: 8, title: "Out of reach", working: true }),
      session(9, { home: true, title: "Atlas itself" }),
    ],
    history: [{ id: "old", project_id: 1, title: "Old work", harness: "pi", updated_ts: NOW - 7200 }, { id: "gone", project_id: 1, title: "Lost work", harness: "pi", gone: true, updated_ts: 10 }],
    chat_history: [{ id: "chat", project_id: 4, title: "A question", harness: "pi", updated_ts: NOW - 3600 }, { id: "rec", resume_id: "claude-uuid", record: true, project_id: 4, title: "A record", harness: "claude", updated_ts: 50 }],
  },
  desk: { left_tab: "sessions", left_open: true },
  files: { worktrees: [{ path: "/me/deckhand", branch: "main", dirty: 3, ahead: 2, behind: 1 }, { path: "/me/wt/x", branch: "feat/x", merged: true }] },
  attention: { needing_you: 2 },
  navigation: {},
  settings: {
    harnesses: [{ id: "pi", installed: true }, { id: "claude", installed: true }, { id: "codex", installed: false }],
    machines: {
      enabled: true,
      items: [
        { no: 7, name: "box", status: "online", label: "Online", action: "", target: "me@box", version: "0.31.3", os: "linux", arch: "x86_64" },
        { no: 8, name: "mini", status: "offline", label: "Offline", action: "Connect", target: "mini", why: "It did not answer", raw: "ssh: timed out" },
        { no: 9, name: "far", status: "needs_login", label: "Needs you to log in", action: "Log in…", target: "me@far", why: "ssh wants a password or a key" },
        { no: 10, name: "new", status: "not_installed", label: "Installing…", action: "Cancel", target: "new" },
      ],
    },
  },
  tabs: { items: [{ id: 20, session: 2 }, { id: 21, session: 2 }] },
  usage: {
    items: [
      {
        label: ".claude-work", source: "claude", provider: "Claude Code", plan: "Max", status: "ok", age: "5m ago", limit_hit: true, credits: "$4 left", extra_spend: "extra usage $2",
        today: spent(1200, 1), week: spent(12000, 10), month: spent(4_000_000, 40),
        bars: [{ name: "", known: true, used: 96, window_mins: 300, resets_at: NOW + 7000 }, { name: "opus", known: false, used: 0, window_mins: 10080, resets_at: 0 }],
        models: [{ model: "opus", today: spent(1000, 0.9), week: spent(11000, 9), month: spent(3_000_000, 35) }, { model: "haiku", today: spent(0, 0), week: spent(1000, 1), month: spent(1000, 1) }],
      },
      { label: "codex", source: "codex", status: "signed_out", bars: [], models: [] },
    ],
    totals: { today: spent(1200, 1), week: spent(12000, 10), month: spent(4_000_000, 40) },
  },
  notifications: {
    unread: 2,
    items: [
      { id: 1, kind: "waiting", title: "Fix login", place: "website", read: false, session: 2, tab: 21, job: "", at: NOW - 60 },
      { id: 2, kind: "job_finished", title: "Nightly", place: "", read: false, session: 0, tab: 0, job: "nightly", at: NOW - 120 },
      { id: 3, kind: "error", title: "Account", place: "", read: true, session: 0, tab: 0, job: "", code: "project_account_unavailable", at: NOW - 180 },
      { id: 4, kind: "finished", title: "Long gone", place: "", read: true, session: 0, tab: 0, job: "", at: NOW - 240 },
    ],
  },
});
export let views: any;
export let rev = 0;
export const change = (edit: (views: any) => void) => {
  edit(views);
  applyViewDelta({ type: "view.delta", rev: ++rev, views: structuredClone(views) });
  flush();
};
export const focus = (name: string) => change((v) => ([v.navigation.focus_widget, v.navigation.focus_target] = name.split(":")));

export function show(edit = (_: any) => {}) {
  [sent, ran, toasts, tasks, timers, effects, watching] = [[], [], [], [], [], [], []];
  answers = { list_worktrees: { ok: true, data: { worktrees: [{ path: "/me/website", branch: "next" }], loading: false } } };
  store.setState(createDeckhandStore().getState(), true);
  views = VIEWS();
  edit(views);
  applyViewFull({ type: "view.full", rev: ++rev, views: structuredClone(views) });
  panel = new Modals();
  panel.init(undefined, cx);
}
export const opened = async (name: string, edit?: (views: any) => void) => {
  show(edit);
  setUi({ [`${name}_open`]: true });
  draw();
  await settled();
  sent = [];
};

/** The cards on screen, by their names and how many are in each. */
export const cards = () => named("SettingsGroup").map((one) => one.args[0]);

export const TITLES: [string, string][] = [["projects", "Projects"], ["chats", "Chats"], ["machines", "Machines"], ["fleet", "Fleet"], ["usage", "Usage"], ["notifications", "Notifications"]];

// ---- the files ----

/** What a test sets anew. (It reads them by their names.) */
export const rig = {
  set panel(value: typeof panel) { panel = value; },
  set sent(value: typeof sent) { sent = value; },
  set watching(value: typeof watching) { watching = value; },
};
