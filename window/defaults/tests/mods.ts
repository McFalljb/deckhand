// The Mods page and the example mods, against a `deckhand-ui` that writes down what it is told. Every
// command the page sends is held to the core's own table as it is sent; the examples' workers run over
// the real `deck` (src/js_sandbox/prelude.js) with a core that answers from a list. The real runtime
// loads the page in `deckhand check`, and mod_surfaces_test.odin runs the examples in the real host.

import { expect, test } from "bun:test";
import { AsyncLocalStorage } from "node:async_hooks";
import { readFileSync, readdirSync } from "node:fs";
import { createContext, runInContext } from "node:vm";
import { all, load } from "./load";

export const ROOT = new URL("..", import.meta.url).pathname;
export const REPO = `${ROOT}../../`;
export const EXAMPLES = `${REPO}examples/mods`;
export const read = (path: string) => readFileSync(path, "utf8");
export const KIT = read(`${ROOT}types/deckhand-ui.d.ts`);
export const COMPONENTS = [...KIT.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);

// ---- the core's commands ----

export const COMMANDS = new Map(
  [...read(`${REPO}src/core/command_table.odin`).matchAll(/^\t\{type = "([\w.]+)", (?:args = "([^"]*)", )?.*who = \.(\w+)[,}]/gm)].map(([, type, args = "", who]) => [
    type,
    { who, args: args.split(", ").filter(Boolean).map((arg) => ({ name: arg.replace("?", ""), optional: arg.endsWith("?") })) },
  ]),
);

/** Whether the handler of a click still runs, before its first `await`: `in_user_gesture` of gpui-shell. */
export let gesture = false;
/** The page is the user's at this Mac: it may send what they may, and never what host.rs keeps to its own prompt. */
export function assertCommand({ type, ...given }: any) {
  if (type === "review_mod") {
    // the window's own (provider.rs), and not in the core's table
    if (!gesture) throw new Error("review_mod is the user's to ask for");
    return expect(given).toEqual({ id: expect.stringMatching(/./) });
  }
  const known = COMMANDS.get(type);
  if (!known) throw new Error(`the core has no command ${type}`);
  if (["mod_approve", "mod_propose", "cancel_confirmation"].includes(type) || "confirm" in given || "confirm_token" in given) throw new Error(`a script may not send ${type}`);
  if (!["Anyone", "Query", "User", "User_Here", "User_Control"].includes(known.who)) throw new Error(`${type} is not the user's`);
  for (const [name, value] of Object.entries(given)) {
    if (!known.args.some((arg) => arg.name === name)) throw new Error(`${type} takes no ${name}`);
    if (value === undefined || value === "" || Number.isNaN(value)) throw new Error(`${type} was sent ${name}: ${value}`);
  }
  for (const { name, optional } of known.args) if (!optional && !(name in given)) throw new Error(`${type} needs ${name}`);
}

// ---- the window ----

/** Those of the library's icons (gpui-kit-assets' `default-icons.txt`) that are used here: another name draws nothing. */
export const ICONS = ["bell", "circle-check", "close", "copy", "external-link", "folder-open", "layout-dashboard", "play", "plus", "refresh-cw", "rotate-cw", ...readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""))];
export const assertIcon = (name: string) => {
  if (!ICONS.includes(name)) throw new Error(`no icon ${name} is built in`);
};

/**
 * Whose turn it is (scope.rs of gpui-shell): a draw, a handler or a timer of the view, and nobody's in a
 * hook of the store. What is asked for goes on as whose it was, and `cx.notify()` as nobody does nothing.
 */
export const turn = new AsyncLocalStorage<"draw" | "event" | undefined>();
/** What a draw may not do, nor a promise it made: that goes on in whichever panel's turn it is. */
export const notInADraw = (what: string) => {
  if (turn.getStore() === "draw") throw new Error(`${what} in a draw`);
};
export let due = false;
/** What the window drew last by itself, and no test did. */
export let shown: Drawn[] = [];
/** The window draws the view again, once, when all that is under way is done. */
export function invalidate() {
  if (due) return;
  due = true;
  setImmediate(() => {
    due = false;
    shown = draw();
  });
}

/** A handler as the window calls it: a promise from one is refused. */
export const handler = (name: string, given: any) => (...args: any[]) => {
  gesture = name === "on_click";
  try {
    if (turn.run("event", () => given(...args)) instanceof Promise) throw new Error(`${name} answers a promise`);
  } finally {
    gesture = false;
  }
};

export type Call = { name: string; args: any[] };
export type Drawn = { component: string; args: any[]; calls: Call[] };

/** An element: every method is written down and gives it back; `when` runs its branch, as the real one. */
export const elements = (refused: string[] = []) => (component: string, args: any[]): any => {
  const drawn: Drawn = { component, args, calls: [] };
  if (component === "Icon") assertIcon(args[0]);
  if (component === "IconButton") assertIcon(args[1]);
  const self: any = new Proxy({}, {
    get: (_, name: string) =>
      name === "drawn" ? drawn : (...given: any[]) => {
        if (refused.includes(name)) throw new TypeError(`${name} is not available to a mod`);
        if (name === "icon") assertIcon(given[0]);
        drawn.calls.push({ name, args: given.map((one) => (name.startsWith("on_") ? handler(name, one) : one)) });
        if (name === "when" && given[0]) given[1](self);
        return self;
      },
  });
  return self;
};

/** What was opened, in that order. */
export let layers: State[] = [];
export class State {
  text: string;
  shown = false;
  focus = () => {
    notInADraw("focus()");
    focused = this;
  };
  heard: any[] = [];
  constructor(public kind: string, args: any[]) {
    this.text = kind === "SelectState" ? args[2] : "";
  }
  value = () => this.text;
  set_value = (text: string) => {
    this.text = text;
    for (const hear of this.heard) hear({}, cx);
  };
  on = (_: string, hear: any) => this.heard.push(hear) > 0;
  open = () => void ((this.shown = true), layers.push(this));
  is_open = () => this.shown;
  dismiss = () => void (this.shown = false);
  /** With all that is over it. */
  close = () => layers.splice(layers.indexOf(this)).forEach((one) => one.dismiss());
}

export let views: any;
/** What has the keyboard: a field, or a handle of the page's. */
export let focused: any;
export let sent: any[] = [];
export let toasts: string[] = [];
export let copied: string[] = [];
export let answers: Record<string, (request: any) => any> = {};
export let watchers: { select: any; equal: any; value: any }[] = [];
export const cx: any = {
  notify: () => void (turn.getStore() && invalidate()),
  focus_handle: () => new State("FocusHandle", []),
  timer: { after: (_: number, work: any) => void setImmediate(turn.run.bind(turn, turn.getStore() && "event", work, cx)) },
  stop_propagation() {}, write_to_clipboard: (text: string) => void copied.push(text), spawn: (work: any) => void work(cx),
};

/** What a view watches changes as the window has it. Returns how many values did: each draws the view. */
export function change(slices: any): number {
  views = { ...views, ...Object.fromEntries(Object.entries<any>(slices).map(([name, slice]) => [name, { ...views[name], ...slice }])) };
  const moved = watchers.filter((one) => {
    const next = one.select(views);
    if (one.equal(one.value, next)) return false;
    one.value = next;
    return true;
  }).length;
  if (moved > 0) invalidate();
  return moved;
}
export function watch(select: any, equal = Object.is) {
  const one = { select, equal, value: select(views) };
  watchers.push(one);
  return one;
}

export const make = (names: string[], of: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => of(name, args) }]));
export const element = elements();
export const WINDOW: Record<string, any> = {
  "gpui-kit": { View: class {}, div: () => element("div", []) },
  "deckhand-ui": { ...make(COMPONENTS, element), ...make(["InputState", "SelectState", "OverlayState"], (kind, args) => new State(kind, args)) },
  deckhand: {
    ...make(["ModSlot"], element),
    watch,
    store: { getState: () => views },
    setUi: (partial: any) => void change({ ui: partial }),
    toast: (text: string) => void toasts.push(text),
    async command(request: any) {
      notInADraw(request.type);
      assertCommand(request);
      sent.push(request);
      return (await answers[request.type]?.(request)) ?? { ok: true };
    },
  },
};

export const [{ default: Mods }, model] = await load(WINDOW, "panels/mods/main.js", "panels/mods/model.js");

export let view: any;
export function start(View: any, slices: any = {}) {
  watchers = [];
  change(slices);
  view = new View();
  turn.run("event", () => view.init(undefined, cx));
  invalidate();
}

export const draw = () => all(turn.run("draw", () => view.render(cx)));
export const last = (one: Drawn | undefined, method: string) => one?.calls.findLast((call) => call.name === method)?.args[0];
export const named = (component: string) => draw().filter((one) => one.component === component);
export const said = () => draw().flatMap((one) => [...one.args, ...one.calls.filter((call) => call.name !== "when").flatMap((call) => call.args)]).filter((value) => typeof value === "string").join("\n");
export const button = (id: string) => draw().find((one) => ["Button", "IconButton"].includes(one.component) && one.args[0] === id);
export function press(id: string) {
  const one = button(id);
  if (!one) throw new Error(`no button ${id}`);
  expect([id, last(one, "disabled") ?? false]).toEqual([id, false]);
  last(one, "on_click")({}, cx);
}
export const row = (name: string) => named("Row").find((one) => last(one, "label")?.startsWith(`${name},`))!;
export const choose = (name: string) => last(row(name), "on_click")({}, cx);
export const rows = () => named("Row").map((one) => last(one, "label")).filter(Boolean).map((label: string) => label.split(",")[0]);
/** All that is under way: a draw, what it asks for after it, the answers and the draw of those. */
export const settle = async () => {
  for (let i = 0; i < 4; i++) await new Promise((done) => setImmediate(done));
};
export const of = (type: string) => sent.filter((one) => one.type === type);
export const confirm = () => last(named("ConfirmModal")[0], "on_confirm")(cx);

// ---- some mods ----

export const HASH = (letter: string) => letter.repeat(64);
export const mod = (id: string, name: string, more: any = {}) => ({
  id, name, version: "1.2.0", description: `${name} for everyone`, created_by: "user", status: "loaded", hold: "none", hash: HASH(id[0]), approved_hash: HASH(id[0]), waiting_approval: false, has_previous: false,
  caps: ["display"], pending_caps: [], errors: 0, last_error: "", archived: false, open: "details", open_label: "Opens its details", claim: "", use_count: 0, last_used: "", actions: [], ...more,
});
export const ADDS = {
  actions: [{ id: "fetch", label: "Fetch it all", shortcut: "cmd-shift-f", description: "Fetches", handler: "fetch" }],
  events: ["tab.*"],
  panes: [
    { id: "main", title: "Results", kind: "gpui", placement: "split", entry: "ui/main.js" },
    { id: "tui", title: "Lazygit", kind: "command", placement: "tab", command: "lazygit", args: ["--path", "it's here"], cwd: "/w/app" },
  ],
  link_handlers: [{ id: "commit", pattern: "[0-9a-f]{40}", pane: "tui" }, { id: "pr", pattern: "/pull/", action: "fetch" }],
};
export const GIT = mod("git", "Git Tools", { caps: ["display", "exec"], has_previous: true, use_count: 2, last_used: "2h", actions: [{ id: "fetch", title: "Fetch it all" }, { id: "extra", title: "Extra one" }] });
export const NEW = mod("new", "New Thing", { status: "pending_approval", approved_hash: "", waiting_approval: true, caps: [], pending_caps: ["network", "time_travel"], created_by: "agent" });
export const UPDATE = mod("up", "Updated", { status: "pending_approval", hash: HASH("v"), waiting_approval: true, pending_caps: ["display", "send_text"] });
export const OFF = mod("off", "Off One", { status: "disabled", hold: "disabled" });
export const BAD = mod("bad", "Bad One", { status: "disabled_blame", hold: "blamed", errors: 3, last_error: "TypeError: x is undefined" });
export const OLD = mod("zold", "Old One", { status: "disabled", archived: true });
export const ITEMS = [GIT, NEW, UPDATE, OFF, BAD, OLD];
export const LIVE = [{ id: "git", hash: GIT.hash, caps: GIT.caps, contributes: ADDS }];
export const LIST = [{ ...GIT, contributes: ADDS }, { ...NEW, pending_contributes: ADDS }, UPDATE, OFF, BAD, OLD];
export const FOLDER = "/Users/me/data/mods";

export const open = async (slices: any = {}) => {
  start(Mods, { ui: { mods_open: true }, ...slices });
  await settle();
};

export const begin = () => {
  [sent, toasts, copied, watchers, shown, layers, focused] = [[], [], [], [], [], [], undefined];
  answers = { mod_list: () => ({ ok: true, data: { mods: LIST } }), atlas_overview: () => ({ ok: true, data: { paths: { mods_dir: FOLDER } } }), new_shell_tab: () => ({ ok: true, created_id: 41 }) };
  views = Object.fromEntries(["workspaces", "sessions", "navigation", "atlas", "ui"].map((name) => [name, {}]));
  change({ mods: { items: LIVE }, atlas: { mods: { enabled: true, paused: false, error: "", items: ITEMS } }, sessions: { current: 7 }, navigation: { left_tab: "sessions" } });
};

// ---- the page ----

export const manifest = (id: string): any => Bun.TOML.parse(read(`${EXAMPLES}/${id}/mod.toml`));
export const files = (id: string) => (readdirSync(`${EXAMPLES}/${id}`, { recursive: true }) as string[]).filter((file) => /\.\w+$/.test(file)).sort();

/** A mod's worker over the real `deck`: `core` answers its commands. */
export async function worker(id: string, core: (command: any) => any = () => ({})) {
  const calls: any[] = [];
  const logs: string[] = [];
  const said: any[] = [];
  const { events = [], actions = [], capabilities } = manifest(id);
  const context = createContext({});
  const host = {
    call(text: string) {
      const command = JSON.parse(text);
      const known = COMMANDS.get(command.type);
      if (!known) throw new Error(`no command ${command.type}`);
      for (const name of Object.keys(command)) if (name !== "type" && !known.args.some((arg) => arg.name === name || arg.name.split(" ").includes(name))) throw new Error(`${command.type} takes no ${name}`);
      if (command.type === "mod_register_action") return JSON.stringify({ ok: true, data: { actions: actions.filter((one: any) => (one.handler ?? one.id) === command.action_id).map((one: any) => one.id) } });
      calls.push(command);
      return JSON.stringify({ ok: true, ...core(command) });
    },
    log: (line: string) => void logs.push(line),
  };
  const driver = runInContext(read(`${REPO}src/js_sandbox/prelude.js`), context)(host, { mode: "mod", args: [], events: events.map((one: any) => one.match) });
  context.fail = (error: any) => said.push(error);
  await runInContext(`(async () => {"use strict";${read(`${EXAMPLES}/${id}/worker/main.js`)}\n})().catch(fail)`, context);
  await settle();
  driver.loaded();
  expect(said).toEqual([]);
  return {
    calls, logs, capabilities,
    async send(name: string, event: any = {}) {
      driver.dispatch(name, event, event.action_id);
      await settle();
    },
    act: async (action_id: string, more: any = {}) => (driver.dispatch("mod.action", { action_id, ...more }, action_id), await settle()),
    of: (type: string) => calls.filter((one) => one.type === type),
  };
}

export let asked: string[] = [];

/** What a test sets anew. (It reads them by their names.) */
export const rig = {
  set asked(value: typeof asked) { asked = value; },
  set focused(value: typeof focused) { focused = value; },
  set sent(value: typeof sent) { sent = value; },
};
