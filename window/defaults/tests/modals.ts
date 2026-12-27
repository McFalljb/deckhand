// The machines' dialog (panels/modals/machines.js), which is still on the old core, against the shipped store and a
// `deckhand-ui` that writes down what it is told and closes its layers as the runtime does: `on_close` comes after the
// handler that closed one. What the runtime refuses is refused here too: a method a component does not have, a handler that
// answers with a promise, a command or an argument there is none of. (The other dialogs: modals_core.ts. This goes with S7.)
//
// Not a test file itself.

import { readFileSync } from "node:fs";
import { all, COMPONENTS, type Drawn, last, load, made, ROOT, STATES } from "./load";

export const [lib] = (await load({}, "lib/store.js")) as [typeof import("../lib/store.js")];
export const { applyViewDelta, applyViewFull, createDeckhandStore, store } = lib;
export const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
export const UI = read("types/deckhand-ui.d.ts");
export const API = read("types/deckhand.d.ts");
export const REFUSED = new Map([...UI.matchAll(/export type (\w+)Element = [^\n]*\{\n([\s\S]*?)\n  \};?/g)].map(([, name, body]) => [name, new Set([...body.matchAll(/^    (\w+)\(unavailable: never\)/gm)].map(([, method]) => method))]));

/** The core's commands (src/core/command_table.odin): each argument, and whether it can be left out. */
export const COMMANDS = new Map(
  [...read("../../src/core/command_table.odin").matchAll(/^\t\{type = "([\w.]+)", (?:args = "([^"]*)", )?/gm)].map(([, type, args = ""]) => [
    type, new Map(args.split(/, | \| /).filter(Boolean).map((arg) => [arg.replace("?", ""), arg.endsWith("?")])),
  ]),
);
const ACTIONS = new Set([...API.slice(API.indexOf("export type ActionId ="), API.indexOf("export interface Commands {")).matchAll(/^    \| "([\w.]+)"/gm)].map(([, id]) => id));

// ---- the runtime ----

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

export const DECKHAND = {
  store,
  setUi: mergeUi,
  pickFolder: async () => null,
  toast: (text: string) => void toasts.push(text),
  async command(request: any) {
    if (request.type === "view.focus") return sent.push(request), { end: "ok", reply: {} }; // the panel's own is the new core's
    const known = COMMANDS.get(request.type);
    if (!known) throw new Error(`no command ${request.type}`);
    const given = Object.keys(request).filter((name) => name !== "type" && request[name] !== undefined);
    const wrong = given.filter((name) => !known.has(name));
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

export const [{ default: Modals }] = await load(
  { "gpui-kit": { View: class {} }, "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) }, deckhand: DECKHAND, "../../lib/store.js": lib },
  "panels/modals/main.js",
);

// ---- looking at the panel ----

/** Another panel changes the window's own slice. */
export const setUi = (partial: any) => (mergeUi(partial), flush());

export let panel: any;
export const draw = () => all(panel.render(cx));
export const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
export const texts = () => named("Text").map((one) => one.args[0]);
export const pressable = (one: Drawn) => last(one, "on_click") && last(one, "disabled") !== true;
export const button = (id: string) => draw().find((one) => /Button$/.test(one.component) && one.args[0] === id)!;
export const act = (does: () => void) => (does(), flush());
export const press = (id: string) => {
  if (!button(id) || !pressable(button(id))) throw new Error(`cannot press ${id}`);
  act(() => last(button(id), "on_click")({}, cx));
};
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

export const session = (id: number, more: any = {}) => ({ id, project: 1, title: `Session ${id}`, agent: "pi", machine: 0, ...more });
export const VIEWS = () => ({
  workspaces: { machines_enabled: true, allowed: {}, items: [], machines: [{ no: 7, name: "box", status: "online", label: "Online" }, { no: 8, name: "mini", status: "offline", label: "Offline" }] },
  sessions: { open: [session(1), session(6, { machine: 7 }), session(7, { machine: 8 })] },
  navigation: {},
  settings: {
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
});
export let views: any;
export let rev = 0;
export const change = (edit: (views: any) => void) => {
  edit(views);
  applyViewDelta({ type: "view.delta", rev: ++rev, views: structuredClone(views) });
  flush();
};
/** (this window's focus is of the new core's views, and machines.js reads the old one's) */
export const focus = (name: string) => {
  store.setState((s: any) => ({ views: { ...s.views, navigation: { focus: name } } }));
  change((v) => ([v.navigation.focus_widget, v.navigation.focus_target] = name.split(":")));
};

export function show(edit = (_: any) => {}) {
  [sent, ran, toasts, tasks, timers, effects, watching] = [[], [], [], [], [], [], []];
  answers = {};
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
