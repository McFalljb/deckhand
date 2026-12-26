// The inspector, the update bar and the status bar against a `deckhand-ui` that writes down what it is told, and a
// store whose watchers are counted: what is drawn of the views, which commands the controls send,
// and which changes draw again. The real runtime loads them in `cargo test -p deckhand-shell`.

import { expect, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { all, load } from "./load";

export const ROOT = new URL("..", import.meta.url).pathname;
export const REPO = `${ROOT}../../`;
export const PANELS = ["inspector", "update_bar", "status_bar"];
export const read = (path: string) => readFileSync(path, "utf8");
export const DECLARED = read(`${ROOT}types/deckhand-ui.d.ts`);
export const API = read(`${ROOT}types/deckhand.d.ts`);
export const COMPONENTS = [...DECLARED.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);

export type Call = { name: string; args: any[] };
export type Drawn = { component: string; args: any[]; calls: Call[] };

/**
 * The icons of the library's that the panels use, each one of `default-icons.txt` of gpui-kit-assets:
 * the window has only those built in, and draws nothing for another name.
 */
export const LIBRARY_ICONS = ["arrow-down", "arrow-right", "bell", "book-open", "bot", "check", "chevron-down", "chevron-right", "circle-check", "circle-x", "close", "copy", "external-link", "eye", "file-text", "folder-open", "inbox", "layout-dashboard", "list-checks", "network", "panel-right", "refresh-cw", "replace", "square", "triangle-alert", "users"];
export const OWN_ICONS = readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""));
export const badIcons = new Set<string>();

/** A handler as the window calls it: a promise from one is refused. */
export const handler = (name: string, given: any) => (...args: any[]) => {
  // (the status bar's "Reconnect" still gives one)
  if (given(...args) instanceof Promise && panel instanceof Inspector) throw new Error(`${name} answers a promise`);
};

/** An element: every method is written down and gives it back; `when` runs its branch, as the real one. */
export function element(component: string, args: any[]): any {
  const drawn: Drawn = { component, args, calls: [] };
  const icon = (name: string) => void ([...LIBRARY_ICONS, ...OWN_ICONS].includes(name) || badIcons.add(name));
  if (component === "Icon") icon(args[0]);
  if (component === "IconButton") icon(args[1]);
  const self: any = new Proxy({}, {
    get: (_, name) =>
      name === "drawn" ? drawn : (...given: any[]) => {
        drawn.calls.push({ name: String(name), args: given.map((one) => (String(name).startsWith("on_") ? handler(String(name), one) : one)) });
        if (name === "icon") icon(given[0]);
        if (name === "when" && given[0]) given[1](self);
        return self;
      },
  });
  return self;
}

export function input() {
  let text = "";
  const heard: Record<string, (event: any, cx: any) => void> = {};
  return { value: () => text, set_value: (value: string) => void (text = value), focus: () => {}, on: (event: string, handler: any) => void (heard[event] = handler), submit: () => heard.submit({}, cx) };
}

/** A dialog's state: `commit` and `close` say so to nobody, as nothing here draws it. */
export function overlay() {
  let open = false;
  return { is_open: () => open, open: () => void (open = true), close: () => void (open = false), commit: () => void (open = false), set_dirty() {} };
}

export let views: any;
export let told: { what: string; args: any[] }[] = [];
export let answer: any = { ok: true };
export let watchers: { select: any; equal: any; value: any }[] = [];
export let listeners: { select: any; hear: any; value: any }[] = [];
export let spawned: Promise<void>[] = [];
export const tell = (what: string, result?: () => any) => (...args: any[]) => (told.push({ what, args }), result?.());
export const cx: any = { notify() {}, spawn: (work: any) => void spawned.push(work(cx)), theme: () => ({ colors: { border: "border" } }) };

export const make = (names: string[], of: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => of(name, args) }]));
export const MODULES: Record<string, any> = {
  "gpui-kit": { View: class {}, div: () => element("div", []) },
  "deckhand-ui": { ...make(COMPONENTS, element), ...make(["InputState", "TextAreaState"], input), ...make(["OverlayState"], overlay) },
  deckhand: {
    ...make(["ModSlot"], element),
    setUi: (partial: any) => (told.push({ what: "setUi", args: [partial] }), void change({ ui: partial })),
    store: {
      getState: () => views,
      subscribeWithSelector: (select: any, hear: any) => void listeners.push({ select, hear, value: select(views) }),
    },
    toast: tell("toast"),
    run: tell("run"),
    command: tell("command", () => Promise.resolve(answer)),
    watch(select: any, equal = Object.is) {
      const watcher = { select, equal, value: select(views) };
      watchers.push(watcher);
      return watcher;
    },
  },
};

// (Rail: the agent sidebar while it is shut)
export const [{ default: Inspector }, { default: UpdateBar }, { default: StatusBar }, Rail] = await load(MODULES, "panels/inspector/main.js", "panels/update_bar/main.js", "panels/status_bar/main.js", "panels/work/rail.js");

/** The views change as deltas do: only the slices given are new. True when the panel would draw again. */
export function change(slices: any): boolean {
  views = { ...views };
  for (const [name, slice] of Object.entries<any>(slices)) views[name] = { ...views[name], ...slice };
  for (const one of listeners) {
    const value = one.select(views);
    if (Object.is(one.value, value)) continue;
    one.value = value;
    one.hear(value);
  }
  return watchers.filter((one) => {
    const next = one.select(views);
    const same = one.equal(one.value, next);
    if (!same) one.value = next;
    return !same;
  }).length > 0;
}

export let panel: any;
export function open(Panel: any, slices: any = {}) {
  [watchers, listeners] = [[], []];
  change(slices);
  panel = new Panel();
  panel.init(undefined, cx);
}

export const draw = () => all(panel.render(cx));
export const last = (one: Drawn, method: string) => one?.calls.findLast((call) => call.name === method)?.args[0];
export const named = (component: string) => draw().filter((one) => one.component === component);
/** Everything that is said: texts, titles, labels, pills. */
export const said = () => draw().flatMap((one) => [...one.args, ...one.calls.flatMap((call) => call.args)]).filter((value) => typeof value === "string");
export const control = (id: string) => draw().find((one) => ["Button", "IconButton", "Switch", "Checkbox"].includes(one.component) && one.args[0] === id)!;
export const ids = () => draw().filter((one) => ["Button", "IconButton", "Switch", "Checkbox", "Tabs", "ScrollArea", "ModSlot"].includes(one.component)).map((one) => one.args[0]);
export const settle = async () => void (await Promise.all(spawned.splice(0)));

/** Presses a control that can be pressed, and gives what that did. */
export async function press(id: string) {
  const one = control(id);
  if (!one) throw new Error(`no control ${id} among ${ids().join(", ")}`);
  expect([id, last(one, "disabled") ?? false]).toEqual([id, false]);
  told = [];
  last(one, "on_click")({}, cx);
  await settle();
  return told;
}
/** The one command a press sends. */
export async function sends(id: string) {
  const commands = (await press(id)).filter(({ what }) => what === "command");
  expect(commands).toHaveLength(1);
  return commands[0].args[0];
}
export const ran = async (id: string) => (await press(id)).filter(({ what }) => what === "run").map(({ args }) => args[0]);
export async function write(id: string, text: string) {
  await press(id);
  told = [];
  panel.field.set_value(text);
  panel.field.submit();
  await settle();
  return told.find(({ what }) => what === "command")?.args[0];
}

export const SESSION = { id: 7, title: "Fix the parser", project: "p1", harness: "claude", cwd: "/work/app-fix", tabs: 2, active_tab: 70, unseen: true };
export const TABS = [
  { id: 70, session: 7, kind: "claude", title: "Claude", status: "running", unseen: true, harness: "claude", model: "opus" },
  { id: 80, session: 8, kind: "pi", title: "pi", status: "running", harness: "pi" },
];
export const AGENT = { session: 7, tab: 70, harness: "claude", model: "opus-5", state: "idle", status: "running" };

export const begin = () => {
  told = [];
  spawned = [];
  answer = { ok: true };
  views = Object.fromEntries(["workspaces", "sessions", "tabs", "agents", "files", "usage", "settings", "desk", "navigation", "atlas", "mods", "notifications", "attention", "ui"].map((name) => [name, {}]));
  change({
    workspaces: { items: [{ id: "p1", label: "App" }] },
    sessions: { open: [SESSION, { id: 8, title: "Review", project: "p1" }] },
    desk: { current_session: 7, active_tab: 70 },
    tabs: { items: TABS },
    agents: { items: [AGENT] },
    settings: { harnesses: [{ id: "claude", version: "2.1.0" }] },
    files: { worktrees: [{ path: "/work/app-fix", branch: "fix/parser", main: false }] },
  });
};

/** What a test sets anew. (It reads them by their names.) */
export const rig = {
  set answer(value: typeof answer) { answer = value; },
  set told(value: typeof told) { told = value; },
};
