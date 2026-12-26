// The work area against a `deckhand-ui` that writes down what it is told, on the window's real store.
// Every command it sends is checked against the core's own list (types/deckhand.d.ts). The real
// runtime loads the panel in `cargo test -p deckhand-shell` and `deckhand check`.

import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { all, load } from "./load";

export const [lib] = (await load({}, "lib/store.js")) as [typeof import("../lib/store.js")];
export const { createDeckhandStore } = lib;
export const ROOT = new URL("..", import.meta.url).pathname;
export const PANEL = `${ROOT}panels/work`;
export const DECLARED = readFileSync(`${ROOT}types/deckhand-ui.d.ts`, "utf8");
export const HOST = readFileSync(`${ROOT}types/deckhand.d.ts`, "utf8");
export const COMPONENTS = [...DECLARED.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);
export const STATES = [...DECLARED.matchAll(/export const (\w+State): \{ \(/g)].map(([, name]) => name);

export type Call = { name: string; args: any[] };
export type Drawn = { component: string; args: any[]; calls: Call[] };

/** A handler, which may not give a promise back: the runtime says that the panel failed. */
export const answered = (name: string, handler: any) => (...given: any[]) => {
  const said = handler(...given);
  if (typeof said === "object" && said !== null) wrong.push(`${name} gave back ${said}`);
  return said;
};

/** An element: every method is written down and gives it back; `when` runs its branch, as the real one. */
export function element(component: string, args: any[]): any {
  const drawn: Drawn = { component, args, calls: [] };
  const self: any = new Proxy({}, {
    get: (_, name) =>
      name === "drawn" ? drawn : (...given: any[]) => {
        given = given.map((one) => (String(name).startsWith("on_") && typeof one === "function" ? answered(`${component}.${String(name)}`, one) : one));
        drawn.calls.push({ name: String(name), args: given });
        if (name === "when" && given[0]) given[1](self);
        if (name === "on_close") args[0].closed = given[0];
        return self;
      },
  });
  return self;
}

/** The overlays, in the order they opened. */
export let layers: any[] = [];

/** A state; an overlay's tells the form that was drawn with it when it closes, as the real one. */
export function state(kind: string, args: any[]) {
  const heard: ((event: any, cx: any) => void)[] = [];
  const shut = (committed: boolean) => {
    if (!self.shown) return false;
    Object.assign(self, { shown: false, dirty: false });
    self.closed?.(committed, cx);
    return true;
  };
  const self = {
    kind, args, shown: false, dirty: false, options: [] as any[], current: "", closed: null as any,
    value: () => self.current,
    set_value(value: string) {
      self.current = value;
      for (const handler of heard) handler({}, cx);
    },
    set_options: (options: any[]) => void (self.options = options),
    set_items: (items: any[]) => void (self.options = items),
    on: (_: string, handler: (event: any, cx: any) => void) => heard.push(handler) > 0,
    focus() {},
    open: () => void ((self.shown = true), (layers = [...layers.filter((one) => one !== self), self])),
    is_open: () => self.shown,
    set_dirty: (dirty: boolean) => void (self.dirty = dirty),
    // with all that is over it, and not while one of those holds a draft: the user is asked about that
    close() {
      const over = layers.slice(layers.indexOf(self)).filter((one) => one.shown);
      if (over.every((one) => !one.dirty)) for (const one of over.reverse()) one.dismiss();
    },
    dismiss: () => void shut(false),
    commit: () => shut(true),
    release: () => !(self.shown = false),
  };
  return self;
}

// ---- the host ----

export let store: ReturnType<typeof createDeckhandStore>;
export let watching: { selector: any; equality: any; value: any }[];
/** How often a change of the store would have drawn the panel again. */
export let refreshed: number;
export let sent: any[];
/** What was wrong with any of it, by the core's list: nothing, after every test. */
export let wrong: string[];
export let ran: string[];
export let toasted: any[][];
/** What the core says to a command, by its type; `ok` to the others. */
export let answers: Record<string, any>;
export let pending: Promise<unknown>[];

export const cx: any = { notify() {}, theme: () => ({ colors: { primary: "primary", border: "border" } }), spawn: (task: (cx: any) => Promise<unknown>) => void pending.push(task(cx)) };
export const setUi = (partial: any) => store.setState((s: any) => ({ ui: { ...s.ui, ...partial } }));

/** As src/js/deckhand.js of the shell has it: asks each selector, then its equality, and refreshes. */
export function tell() {
  for (const one of watching) {
    const next = one.selector(store.getState());
    if (one.equality(one.value, next)) continue;
    one.value = next;
    refreshed++;
  }
}

export const made = (names: string[], make: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => make(name, args) }]));
export const DECKHAND = {
  ...made(["Surface", "ModSlot"], element),
  store: { getState: () => store.getState() },
  watch(selector: any, equality = Object.is) {
    const one = { selector, equality, value: selector(store.getState()) };
    watching.push(one);
    return { get value() { return one.value; } };
  },
  command: async (request: any) => (sent.push(request), wrong.push(...faults(request)), answers[request.type] ?? { ok: true }),
  run: (id: string) => void ran.push(id),
  toast: (...args: any[]) => void toasted.push(args),
  setUi,
};

export const [{ default: Work }, { iconOf, inIde, panesOf, statusOf, surfaceKindOf }, { targetsOf }] = await load(
  { "gpui-kit": { View: class {}, div: () => element("div", []) }, "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) }, deckhand: DECKHAND, "../../lib/store.js": lib },
  "panels/work/main.js", "panels/work/model.js", "panels/work/handoff.js",
);

// ---- the core's lists ----

export const COMMANDS = new Map([...HOST.matchAll(/^    "([\w.]+)": \{(.*)\};$/gm)].map(([, type, fields]) => [type, [...fields.matchAll(/"(\w+)"(\??):/g)].map(([, name, optional]) => ({ name, optional: optional === "?" }))]));
export const ACTIONS = new Set([...HOST.slice(HOST.indexOf("type ActionId")).split(";")[0].matchAll(/"(\w+)"/g)].map(([, id]) => id));
/** What the core's parser takes and its list does not say (`harness_ct`, src/core/claude.odin). */
export const UNLISTED: Record<string, string[]> = { new_claude_tab: ["harness"], focus_session: ["reopen"] };
/** What the window sends to the core as its own when a panel asks it (`as_the_windows`, window/src/host.rs). */
export const WINDOWS = { claude_status_dismiss: ["tab_id"] };
/** The commands the panel sends that are newer than that list, with their fields: the core's table has them, for the user here. */
export const SINCE = { ...WINDOWS, peer_approve: ["mail_id"], peer_drop: ["mail_id"], peer_set_mute: ["tab_id", "muted"] };
export const TABLE = readFileSync(`${ROOT}../../src/core/command_table.odin`, "utf8").split("\n");
for (const [type, fields] of Object.entries(SINCE)) COMMANDS.set(type, fields.map((name) => ({ name, optional: false })));

/** What is wrong with a command, by the core's list. */
export function faults({ type, ...given }: any): string[] {
  const fields = COMMANDS.get(type);
  if (!fields) return [`no command ${type}`];
  const known = [...fields.map(({ name }) => name), ...(UNLISTED[type] ?? [])];
  return [
    ...fields.filter(({ name, optional }) => !optional && given[name] === undefined).map(({ name }) => `${type} without ${name}`),
    ...Object.keys(given).filter((name) => !known.includes(name) || given[name] === undefined).map((name) => `${type} with ${name}: ${given[name]}`),
  ];
}

// ---- what is on screen ----

export const tab = (id: number, kind: string, title: string, more = {}) => ({ id, session: 7, kind, title, set: "session", pane: 1, status: "running", harness: "", agent: "idle", ...more });
export const SESSION = { id: 7, title: "Fix the release", agent: "claude", harness: "codex", project: 2, pi_session_id: "abc", pinned: false, working: true, active_tab: 70, cwd: "/w/deckhand", machine: 0 };
export const TABS = [
  tab(70, "claude", "Fix the release", { harness: "codex", agent: "working" }),
  tab(71, "shell", "zsh"),
  tab(72, "browser", "localhost", { pane: 2 }),
  tab(73, "markdown", "PLAN.md", { pane: 3 }),
  tab(80, "editor", "main.odin", { set: "ide", pane: 5 }),
  tab(81, "editor", "logo.png", { set: "ide", pane: 5 }),
  tab(90, "shell", "another session's", { session: 8 }),
];
export const IDE = { active: 80, focused: 5, zoomed: 0, panes: [{ id: 5, active: 80 }], layout: { pane: 5 } };
export const ONE = { session: 7, active: 70, focused: 1, zoomed: 0, panes: [{ id: 1, active: 70 }], layout: { pane: 1 }, ide: IDE };
export const SPLIT = {
  ...ONE,
  panes: [{ id: 1, active: 70 }, { id: 2, active: 72 }, { id: 3, active: 73 }],
  layout: { split: 50, dir: "right", per_mille: 600, per_100k: 60_000, a: { pane: 1 }, b: { split: 51, dir: "down", per_mille: 300, per_100k: 30_000, a: { pane: 2 }, b: { pane: 3 } } },
};

export const put = (partial: any) => store.setState(partial);
export const putPanes = (tree: any) => put({ panes: { sessions: [tree] } });
export const putSession = (more: any) => put({ sessions: { open: [{ ...SESSION, ...more }] } });
export const putTab = (id: number, more: any) => put((s: any) => ({ tabs: { ...s.tabs, items: s.tabs.items.map((one: any) => (one.id === id ? { ...one, ...more } : one)) } }));
export const showSet = (left_tab: string) => put((s: any) => ({ desk: { ...s.desk, left_tab } }));

export let work: any;
export function start(partial: any = {}) {
  layers = [];
  store = createDeckhandStore();
  watching = [];
  put({
    desk: { current_session: 7, left_tab: "sessions" },
    sessions: { open: [SESSION] },
    workspaces: { items: [{ id: 2, name: "deckhand", group: "projects" }] },
    files: { worktrees: [{ branch: "feat/x", current: true, main: false }] },
    settings: { harnesses: [{ id: "pi", installed: true }, { id: "claude", installed: true }, { id: "codex", installed: true }, { id: "agy", installed: false }] },
    tabs: { main_tab: 70, items: TABS },
    panes: { sessions: [ONE] },
    ...partial,
  });
  store.subscribe(tell);
  work = new Work();
  work.init(undefined, cx);
  refreshed = 0;
}

export const draw = () => all(work.render(cx));
export const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
export const last = (one: Drawn, method: string) => one.calls.findLast((call) => call.name === method)?.args[0];
export const button = (id: string) => [...named("Button", id), ...named("IconButton", id)][0];
export const has = (id: string) => button(id) !== undefined;
export const box = (id: string) => named("div").find((one) => last(one, "id") === id)!;
export const label = (title: string) => named("Row").find((one) => String(last(one, "label") ?? "").split(", ")[0] === title)!;

/** Everything a press started, and what that started. */
export async function settle() {
  await new Promise((done) => setTimeout(done, 0));
  while (pending.length) await pending.shift();
}
export async function press(id: string) {
  expect([id, last(button(id), "disabled") ?? false]).toEqual([id, false]);
  last(button(id), "on_click")({ click_count: 1 }, cx);
  await settle();
}
export async function submit(form: string, title: string) {
  const one = draw().find((it) => it.component === form && it.args[1] === title)!;
  expect(last(one, "submit_disabled") ?? false).toBe(false);
  last(one, "on_submit")(cx);
  await settle();
}
/** What was sent since the last look, but for the count the + asks for. */
export const took = () => sent.splice(0).filter(({ type }) => type !== "changes_list");
/** What the menu that was opened last offers, and what of it can be chosen. */
export const items = () => work.menus.palette.options as any[];
export const offered = () => items().filter((one) => !one.disabled).map((one) => one.id);
/** Runs an entry of the open menu. */
export async function run(entry: string) {
  last(named("CommandPalette")[0], "on_run")(entry, cx);
  work.menus.palette.shown = false;
  await settle();
}
/** Opens the menu of a button and chooses from it. */
export async function pick(id: string, entry: string) {
  await press(id);
  expect([work.menus.palette.shown, offered()]).toEqual([true, expect.arrayContaining([entry])]);
  await run(entry);
}
/** The tabs in front, as they are called. */
export const inFront = () => named("Row").map((one) => String(last(one, "label") ?? "")).filter((said) => said.endsWith(", in front")).map((said) => said.replace(", in front", ""));

export const begin = () => {
  [sent, wrong, ran, toasted, pending, answers] = [[], [], [], [], [], {}];
  start();
};

export const end = () => {
  expect(wrong).toEqual([]);
  expect(ran.filter((id) => !ACTIONS.has(id))).toEqual([]);
};

/** What a test sets anew. (It reads them by their names.) */
export const rig = {
  set answers(value: typeof answers) { answers = value; },
  set refreshed(value: typeof refreshed) { refreshed = value; },
  set store(value: typeof store) { store = value; },
  set watching(value: typeof watching) { watching = value; },
  set work(value: typeof work) { work = value; },
};
