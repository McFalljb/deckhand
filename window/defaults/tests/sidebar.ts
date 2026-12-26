// The sidebar, the Dry Docks and the status bar, against the shipped store and a `deckhand-ui` that writes
// down what it is told. What the real runtime refuses is refused here too: a method a component does not
// have, a handler that answers with a promise, a command or an argument the core does not know, an action
// there is none of.

import { test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { all, load } from "./load";

export const [lib] = (await load({}, "lib/store.js")) as [typeof import("../lib/store.js")];
export const { applyViewDelta, applyViewFull, createDeckhandStore, store } = lib;
export const ROOT = new URL("..", import.meta.url).pathname;
export const LANE = ["sidebar", "dry_dock", "status_bar"];
export const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
export const UI = read("types/deckhand-ui.d.ts");
export const API = read("types/deckhand.d.ts");
export const COMPONENTS = [...UI.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);
export const STATES = [...UI.matchAll(/export const (\w+State): \{ \(/g)].map(([, name]) => name);

/** What the types say a component does not have. The last three they allow, and the runtime does not. */
export const REFUSED = new Map([...UI.matchAll(/export type (\w+)Element = [^\n]*\{\n([\s\S]*?)\n  \};?/g)].map(([, name, body]) => [name, new Set([...body.matchAll(/^    (\w+)\(unavailable: never\)/gm)].map(([, method]) => method))]));
export const NOWHERE = ["id", "group", "group_hover"];

/** The core's commands: each argument, and whether it can be left out. */
export const COMMANDS = new Map(
  [...API.slice(API.indexOf("export interface Commands {")).matchAll(/^    "([\w.]+)": \{ (.*) \};$/gm)].map(([, type, args]) => [type, new Map([...args.matchAll(/"(\w+)"(\??):/g)].map(([, name, optional]) => [name, optional === "?"]))]),
);
export const ACTIONS = new Set([...API.slice(API.indexOf("export type ActionId ="), API.indexOf("export interface Commands {")).matchAll(/^    \| "([\w.]+)"/gm)].map(([, id]) => id));

/** The library's icons that are in the window: another one draws nothing. assets.rs of deckhand-shell compares this list with the library. */
export const LIBRARY = new Set(read("tests/library-icons.txt").split("\n"));
export const OWN = new Set(readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", "")));

// ---- the runtime ----

export type Call = { name: string; args: any[] };
export type Drawn = { component: string; args: any[]; calls: Call[] };

/** A handler as the runtime calls it: it takes no more than a plain value for an answer, and a promise is an error. */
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
      if (NOWHERE.includes(String(name)) || REFUSED.get(component)?.has(String(name))) throw new TypeError(`${component} has no ${String(name)}`);
      return (...given: any[]) => {
        drawn.calls.push({ name: String(name), args: String(name).startsWith("on_") ? given.map((one) => (typeof one === "function" ? guarded(`${component}.${String(name)}`, one) : one)) : given });
        if (name === "when" && given[0]) given[1](self);
        return self;
      };
    },
  });
  return self;
}

export function state(kind: string, args: any[]) {
  const heard: [string, (event: any, cx: any) => void][] = [];
  const tell = (event: string) => heard.forEach(([own, handler]) => own === event && handler({}, cx));
  const self = {
    kind, args, shown: false, dirty: false, asks: false, released: false, focused: false, options: [] as any[],
    current: (kind === "SelectState" ? args[2] : args[1]) ?? "",
    value: () => self.current,
    set_value(value: string) {
      if (self.released) throw new Error("a released state was changed");
      self.current = value;
      if (kind === "InputState") tell("change");
    },
    on: (event: string, handler: (event: any, cx: any) => void) => heard.push([event, guarded(`${kind}.on(${event})`, handler)]) > 0,
    submit: () => tell("submit"),
    set_options: (options: any[]) => void (self.options = options),
    set_items(items: any[]) {
      const ids = items.map((item) => item.id);
      if (new Set(ids).size < ids.length || items.some((item) => !item.label || !item.section)) throw new Error(`not a menu: ${JSON.stringify(items)}`);
      self.options = items;
    },
    focus: () => void (self.focused = true),
    release: () => void (self.released = true),
    open: () => void (self.shown || Object.assign(self, { shown: true, dirty: false })),
    /** With a draft it asks first, and stays. */
    close: () => void (self.dirty ? (self.asks = self.shown) : (self.shown = false)),
    /** This one alone, whatever it holds. */
    dismiss: () => void Object.assign(self, { shown: false, dirty: false, asks: false }),
    commit: () => self.shown && !Object.assign(self, { shown: false, dirty: false, asks: false }).shown,
    is_open: () => self.shown,
    set_dirty: (dirty: boolean) => void (self.shown && (self.dirty = dirty)),
  };
  return self;
}

/** What the Mac's folder chooser is answered with: a folder, `null` for none, or why it did not open. */
export let chosen: string | null | Error = null;
export const pickFolder = async () => {
  if (chosen instanceof Error) throw chosen;
  return chosen;
};
export let sent: any[] = [];
export let ran: string[] = [];
export let toasts: string[] = [];
export let answers: Record<string, any> = {};
export let tasks: Promise<unknown>[] = [];
export const cx: any = {
  notify() {},
  stop_propagation() {},
  sleep: async () => {},
  // a task of the runtime's, which is no answer of a handler either
  spawn: (body: (cx: any) => Promise<unknown>) => ({ task: tasks.push(body(cx)) }),
};
/** What the window's own link takes besides the table the types are made of (`cmd:"ui"` in commands.odin). */
export const WINDOW_ONLY = new Map([["focus_session", ["reopen"]], ["new_claude_session", ["harness"]]]);
/** Until what the handlers started is done. */
export const settled = async () => {
  for (let i = 0; i < 5; i++) await Promise.resolve();
  while (tasks.length > 0) await Promise.all(tasks.splice(0));
};

export function check(request: any) {
  const known = COMMANDS.get(request.type);
  if (!known) throw new Error(`no command ${request.type}`);
  const given = Object.keys(request).filter((name) => name !== "type" && request[name] !== undefined);
  const wrong = given.filter((name) => !known.has(name) && !WINDOW_ONLY.get(request.type)?.includes(name));
  const missing = [...known].filter(([name, optional]) => !optional && !given.includes(name)).map(([name]) => name);
  if (wrong.length > 0 || missing.length > 0) throw new Error(`${request.type}: unknown ${wrong}, missing ${missing}`);
}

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
export const setUi = (partial: any) => store.setState((now) => ({ ui: Object.fromEntries(Object.entries({ ...now.ui, ...partial }).filter(([, value]) => value != null)) }));

export const made = (names: string[], make: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => make(name, args) }]));
export const DECKHAND = {
  store,
  setUi,
  pickFolder: () => pickFolder(),
  toast: (text: string) => void toasts.push(text),
  async command(request: any) {
    check(request);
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

export const [{ default: Sidebar }, { default: DryDocks, ...form }, { default: StatusBar, CORE }, { default: UpdateBar }, model, { newSession, starts }, { startIn }] = await load(
  { "gpui-kit": { View: class {}, div: () => element("div", []) }, "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) }, deckhand: DECKHAND, "../../lib/store.js": lib },
  "panels/sidebar/main.js", "panels/dry_dock/main.js", "panels/status_bar/main.js", "panels/update_bar/main.js", "panels/sidebar/model.js", "panels/sidebar/menus.js", "panels/sidebar/act.js",
);

// ---- looking at a panel ----

export let panel: any;
export function show(Panel: any) {
  watching = [];
  panel = new Panel();
  panel.init(undefined, cx);
  return panel;
}

export const draw = () => all(panel.render(cx));
export const last = (one: Drawn, method: string) => one.calls.findLast((call) => call.name === method)?.args[0];
export const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
export const button = (id: string) => draw().find((one) => /Button$/.test(one.component) && one.args[0] === id)!;
export const press = (id: string) => last(button(id), "on_click")({}, cx);
export const rows = () => named("Row").filter((row) => last(row, "on_click")).map((row) => last(row, "label"));
export const click = (label: string | RegExp) => {
  const row = named("Row").find((one) => last(one, "on_click") && (typeof label === "string" ? last(one, "label") === label : label.test(last(one, "label"))));
  if (!row) throw new Error(`no row ${label} in ${rows()}`);
  return last(row, "on_click")({}, cx);
};
export const texts = () => named("Text").map((one) => one.args[0]);
export const pills = () => named("StatusPill").map((one) => one.args);
export const lastSent = () => sent.at(-1);
/** The menu on screen: each entry's id, and what a click on one does. It closes first, as the runtime has it. */
export const menu = () => (panel.menu.is_open() ? panel.menu.options : []);
export const choose = (id: string) => {
  const item = menu().find((one: any) => one.id === id);
  if (!item || item.disabled) throw new Error(`cannot choose ${id} of ${menu().map((one: any) => one.id)}`);
  panel.menu.shown = false;
  return last(named("CommandPalette", panel.menu)[0], "on_run")(id, cx);
};
export const pick = (button: string, id: string) => (press(button), choose(id));
/** The one dialog that is open, and its primary button. */
export const dialog = () => named("FormModal").find((one) => one.args[0].is_open())!;
export const submit = () => last(dialog(), "on_submit")(cx);

// ---- the core's views ----

export const session = (id: number, more: any = {}) => ({
  id, project: 1, title: `Session ${id}`, agent: "pi", machine: 0, active_tab: id * 10, pi_session_id: `pi-${id}`, quick: "idle", attention_rank: 4, shown_at: id,
  sort_order: { recent: id, name: id, created: id, attention: id }, ...more,
});
export const VIEWS = () => ({
  workspaces: {
    selected: 1, host: "studio", sort: "name", allowed: {}, recent_folders: [{ id: "r1", label: "notes", path: "/me/notes" }],
    items: [
      { id: 1, name: "deckhand", label: "me/deckhand", cwd: "/me/deckhand", repo: true, listed: true, machine: 0 },
      { id: 2, name: "website", label: "me/website", cwd: "/me/website", repo: true, listed: true, machine: 0 },
      { id: 3, label: "docks/checkout", cwd: "/docks/checkout", listed: true, machine: 0, kind: "dry_dock" },
      { id: 4, label: "Chats", group: "chats", kind: "chat", machine: 0 },
      { id: 5, name: "secret", label: "me/secret", cwd: "/me/secret", hidden: true, listed: false, machine: 0 },
    ],
    docks: [
      {
        id: "checkout", name: "Checkout", project: 3, root: "/docks/checkout",
        resources: [
          { alias: "app", method: "worktree", branch: "feature/pay", live_write: true, live_write_warning: "It is live.", source: "/me/app", mount: "/docks/checkout/app" },
          { alias: "docs", method: "copy", branch: "", live_write: false, live_write_warning: "", source: "/me/docs", mount: "/docks/checkout/docs" },
        ],
      },
      { id: "idle", name: "Idle", project: 0, root: "/docks/idle", resources: [] },
    ],
    dock_recipes: [{ id: "full", name: "Full stack", description: "App and API", resources: [{ alias: "app", method: "clone", branch: "main", source: "/me/app" }, { alias: "api", method: "copy", branch: "", source: "/me/api" }] }],
  },
  sessions: {
    current: 1, view: "projects", sort: "recent", filter: "", agent_name: "Atlas",
    open: [
      session(1, { working: true, quick: "running", attention_rank: 3 }),
      session(2, { project: 2, title: "Fix login", agent: "claude", harness: "claude", waiting: true, quick: "waiting", attention_rank: 1 }),
      session(3, { project: 3, title: "Payments", pinned: true, pin_index: 0, pin_count: 2, unseen: true, attention_rank: 2 }),
      session(9, { home: true, title: "Atlas itself" }),
    ],
    history: [
      { id: "old", project_id: 1, title: "Old work", harness: "pi", updated_ts: 100 },
      { id: "rec", resume_id: "claude-uuid", record: true, project_id: 2, title: "Older login work", harness: "claude", updated_ts: 50 },
      { id: "lost", project_id: 2, title: "Lost", harness: "pi", gone: true, updated_ts: 10 },
    ],
    chat_history: [{ id: "chat", project_id: 4, title: "A question", harness: "pi", updated_ts: 70 }],
  },
  desk: { left_tab: "sessions", left_open: true, right_open: false, session_project: 1, host_name: "studio" },
  files: { worktrees: [{ path: "/me/deckhand", branch: "main", current: true, dirty: 3, ahead: 2, behind: 1 }, { path: "/me/wt/x", branch: "feat/x", merged: true, cleanable: true }] },
  attention: { needing_you: 1 },
  navigation: {}, settings: { theme: "warm", appearance: "dark" }, jobs: { unread: 2 }, atlas: { unread: 120 }, notifications: { unread: 4 },
});
export type Views = ReturnType<typeof VIEWS>;
export let views: any;
export let rev = 0;
/** The core's views change, as a delta says it. */
export const change = (edit: (views: any) => void) => {
  edit(views);
  applyViewDelta({ type: "view.delta", rev: ++rev, views: structuredClone(views) });
};

export const begin = () => {
  [sent, ran, toasts, answers, tasks, watching] = [[], [], [], { list_worktrees: { ok: true, data: { worktrees: [], loading: false } } }, [], []];
  store.setState(createDeckhandStore().getState(), true);
  views = VIEWS() satisfies Views;
  applyViewFull({ type: "view.full", rev: ++rev, views: structuredClone(views) });
};

// ---- all three ----

export const FILES = LANE.flatMap((name) => readdirSync(`${ROOT}panels/${name}`).filter((file) => file.endsWith(".js")).map((file) => `panels/${name}/${file}`));

/** What can be pressed in the list of sessions, without the places under it. */
export const listed = () => all({ drawn: named("ScrollArea", "sessions")[0] }).filter((one) => one.component === "Row" && last(one, "on_click")).map((row) => last(row, "label"));
export const PROJECTS = ["Checkout", "deckhand", "website"];
export const projects = () => rows().filter((label) => [...PROJECTS, "secret"].includes(label));

/** What a test sets anew. (It reads them by their names.) */
export const rig = {
  set answers(value: typeof answers) { answers = value; },
  set chosen(value: typeof chosen) { chosen = value; },
  set sent(value: typeof sent) { sent = value; },
  set views(value: typeof views) { views = value; },
};
