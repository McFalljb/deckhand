// The dialogs over the work, against the shipped store and a `deckhand-ui` that writes down what it is
// told and closes its layers as the runtime does: `on_close` comes after the handler that closed one. What
// the runtime refuses is refused here too: a method a component does not have, a handler that answers with a
// promise, a command, an argument, an action or an icon there is none of.

import { beforeEach, describe, expect, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { Background, all, load } from "./load";

const [lib] = (await load({}, "lib/store.js")) as [typeof import("../lib/store.js")];
const { applyViewDelta, applyViewFull, createDeckhandStore, store } = lib;
const ROOT = new URL("..", import.meta.url).pathname;
const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
const UI = read("types/deckhand-ui.d.ts");
const API = read("types/deckhand.d.ts");
const COMPONENTS = [...UI.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);
const STATES = [...UI.matchAll(/export const (\w+State): \{ \(/g)].map(([, name]) => name);
const REFUSED = new Map([...UI.matchAll(/export type (\w+)Element = [^\n]*\{\n([\s\S]*?)\n  \};?/g)].map(([, name, body]) => [name, new Set([...body.matchAll(/^    (\w+)\(unavailable: never\)/gm)].map(([, method]) => method))]));

/** The core's commands (src/core/command_table.odin): each argument, and whether it can be left out. */
const COMMANDS = new Map(
  [...read("../../src/core/command_table.odin").matchAll(/^\t\{type = "([\w.]+)", (?:args = "([^"]*)", )?/gm)].map(([, type, args = ""]) => [
    type, new Map(args.split(/, | \| /).filter(Boolean).map((arg) => [arg.replace("?", ""), arg.endsWith("?")])),
  ]),
);
/** What the window's own link takes besides (`cmd:"ui"` in commands.odin; `harness` of New_Claude_Session, claude.odin). */
const BESIDES = new Map([["focus_session", ["reopen"]], ["new_claude_session", ["harness"]]]);
const ACTIONS = new Set([...API.slice(API.indexOf("export type ActionId ="), API.indexOf("export interface Commands {")).matchAll(/^    \| "([\w.]+)"/gm)].map(([, id]) => id));
/** The icons that are in the window: the library's (assets.rs of deckhand-shell compares the list with it), and Deckhand's own. */
const ICONS = new Set([...read("tests/library-icons.txt").split("\n"), ...readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""))]);

// ---- the runtime ----

type Drawn = { component: string; args: any[]; calls: { name: string; args: any[] }[] };

const guarded = (name: string, handler: any) => (...given: any[]) => {
  const answer = handler(...given);
  if (answer != null && !["boolean", "number", "string"].includes(typeof answer)) throw new TypeError(`${name}: component callbacks may only return null, boolean, finite number, or string`);
  return answer;
};

function element(component: string, args: any[]): any {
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
let effects: (() => void)[] = [];
const flush = () => {
  while (effects.length > 0) effects.shift()!();
};

function state(kind: string, args: any[]) {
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

let sent: any[] = [];
let ran: string[] = [];
let toasts: string[] = [];
let answers: Record<string, any> = {};
let tasks: Promise<unknown>[] = [];
let timers: (() => void)[] = [];
const cx: any = {
  theme: () => ({ colors: { background: "the theme's", primary: "primary", surface: "surface" } }),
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
const settled = async () => {
  for (let i = 0; i < 8; i++) {
    while (timers.length > 0) timers.shift()!();
    await Promise.resolve();
    while (tasks.length > 0) await Promise.all(tasks.splice(0));
  }
  flush();
};

type Watched = { select: (state: any) => any; same: (a: any, b: any) => boolean; value: any; changes: number };
let watching: Watched[] = [];
store.subscribe((now) => {
  for (const one of watching) {
    const next = one.select(now);
    if (one.same(one.value, next)) continue;
    one.value = next;
    one.changes++;
  }
});
const mergeUi = (partial: any) => store.setState((now) => ({ ui: Object.fromEntries(Object.entries({ ...now.ui, ...partial }).filter(([, value]) => value != null)) }));

const made = (names: string[], make: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => make(name, args) }]));
const DECKHAND = {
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

const [{ messageTo, refusalOf, sessionRefusal, takersOf }, { default: Modals, FOCUS }, { WIDTHS }, { groupOf }, { spanOf, until }] = await load(
  { "gpui-kit": { Background, View: class {}, div: () => ({ id: (id: string) => element("div", [id]) }) }, "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) }, deckhand: DECKHAND, "../../lib/store.js": lib },
  "panels/modals/agents.js", "panels/modals/main.js", "panels/modals/chrome.js", "panels/modals/fleet.js", "panels/modals/usage.js",
);

// ---- looking at the panel ----

/** Another panel changes the window's own slice. */
const setUi = (partial: any) => (mergeUi(partial), flush());

let panel: any;
const draw = () => all(panel.render(cx));
const last = (one: Drawn, method: string) => one.calls.findLast((call) => call.name === method)?.args[0];
const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
const texts = () => named("Text").map((one) => one.args[0]);
const pressable = (one: Drawn) => last(one, "on_click") && last(one, "disabled") !== true;
const button = (id: string) => draw().find((one) => /Button$/.test(one.component) && one.args[0] === id)!;
const act = (does: () => void) => (does(), flush());
const press = (id: string) => {
  if (!button(id) || !pressable(button(id))) throw new Error(`cannot press ${id}`);
  act(() => last(button(id), "on_click")({}, cx));
};
const rows = () => named("Row").filter(pressable).map((row) => last(row, "label"));
const click = (label: string) => {
  const row = named("Row").find((one) => pressable(one) && last(one, "label") === label);
  if (!row) throw new Error(`no row ${label} in ${rows().join(" | ")}`);
  act(() => last(row, "on_click")({}, cx));
};
const pick = (id: string, index: number) => act(() => last(named("SegmentedControl", id)[0], "on_select")(index, cx));
/** The dialogs on screen, by their titles. */
const open = () => named("FormModal").filter((one) => one.args[0].is_open()).map((one) => one.args[1]);
const top = () => named("FormModal").filter((one) => one.args[0].is_open()).at(-1)!;
const submit = () => {
  if (last(top(), "submit_disabled") === true) throw new Error("it cannot be submitted");
  act(() => last(top(), "on_submit")(cx));
};
/** Escape, or a click beside it: the runtime closes the layer and then says so. */
const escape = () => act(() => top().args[0].dismiss());
const flags = () => Object.keys(store.getState().ui).filter((name) => /^(projects|chats|machines|fleet|usage|notifications|message)_open$/.test(name));

// ---- the core's views ----

const NOW = Math.floor(Date.now() / 1000);
const session = (id: number, more: any = {}) => ({
  id, project: 1, title: `Session ${id}`, agent: "pi", machine: 0, active_tab: id * 10, pi_session_id: `pi-${id}`, quick: "idle", attention_rank: 4, shown_at: NOW - 60 * id,
  sort_order: { recent: id, name: id, created: id, attention: id }, ...more,
});
const spent = (tokens: number, cost: number) => ({ tokens, input: tokens, output: 0, cache_read: 0, cache_write: 0, turns: 3, cost });
const VIEWS = () => ({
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
let views: any;
let rev = 0;
const change = (edit: (views: any) => void) => {
  edit(views);
  applyViewDelta({ type: "view.delta", rev: ++rev, views: structuredClone(views) });
  flush();
};
const focus = (name: string) => change((v) => ([v.navigation.focus_widget, v.navigation.focus_target] = name.split(":")));

function show(edit = (_: any) => {}) {
  [sent, ran, toasts, tasks, timers, effects, watching] = [[], [], [], [], [], [], []];
  answers = { list_worktrees: { ok: true, data: { worktrees: [{ path: "/me/website", branch: "next" }], loading: false } } };
  store.setState(createDeckhandStore().getState(), true);
  views = VIEWS();
  edit(views);
  applyViewFull({ type: "view.full", rev: ++rev, views: structuredClone(views) });
  panel = new Modals();
  panel.init(undefined, cx);
}
const opened = async (name: string, edit?: (views: any) => void) => {
  show(edit);
  setUi({ [`${name}_open`]: true });
  draw();
  await settled();
  sent = [];
};

/** The cards on screen, by their names and how many are in each. */
const cards = () => named("SettingsGroup").map((one) => one.args[0]);

const TITLES: [string, string][] = [["projects", "Projects"], ["chats", "Chats"], ["machines", "Machines"], ["fleet", "Fleet"], ["usage", "Usage"], ["notifications", "Notifications"]];

// ---- the files ----

test("the panel is over the work, before the pages that cover it, and its scripts keep to the kit", () => {
  expect(JSON.parse(read("panels/modals/panel.json"))).toEqual({ slot: "overlays", order: 25 });
  const files = readdirSync(`${ROOT}panels/modals`).filter((file) => file.endsWith(".js"));
  expect(files.length).toBeGreaterThanOrEqual(6);
  for (const file of files) {
    const source = read(`panels/modals/${file}`);
    expect([file, lint(source, file)]).toEqual([file, []]);
    expect([file, source.includes("kit-lint-allow"), /\.close\(\)/.test(source)]).toEqual([file, false, false]);
    for (const [, type] of source.matchAll(/type: "([\w.]+)"/g)) expect([type, COMMANDS.has(type)]).toEqual([type, true]);
  }
  expect(COMMANDS.size).toBeGreaterThan(300);
});

test("no panel's handler is written to answer with a command's promise", () => {
  for (const name of ["sidebar", "dry_dock", "modals", "status_bar", "update_bar"]) {
    for (const file of readdirSync(`${ROOT}panels/${name}`).filter((file) => file.endsWith(".js"))) {
      expect([name, file, [...read(`panels/${name}/${file}`).matchAll(/=> (send|command|copied|startIn|lookAt|cx\.spawn)\(.*/g)].map(([line]) => line)]).toEqual([name, file, []]);
    }
  }
});

// ---- opening and closing ----

describe.each(TITLES)("%s", (name, title) => {
  test("closed, it is not drawn, and no change of the core's draws the panel", () => {
    show();
    const nothing = () => draw().map(({ component }) => component);
    const still = () => {
      const before = watching.map((one) => one.changes);
      change((v) => {
        v.sessions.open[0].title += "!";
        v.sessions.history.pop();
        v.sessions.chat_history.pop();
        v.workspaces.items[0].name += "!";
        v.notifications.unread++;
        v.notifications.items.pop();
        v.usage.items.pop();
        v.attention.needing_you++;
        v.files.worktrees.pop();
        v.settings.harnesses.pop();
      });
      setUi({ palette_open: !store.getState().ui.palette_open });
      expect([watching.map((one) => one.changes), nothing()]).toEqual([before, ["Stack"]]);
    };
    still();
    setUi({ [`${name}_open`]: true });
    escape();
    still(); // and after it was open
    expect(sent.filter(({ type }) => type !== "list_worktrees")).toEqual([]);
  });

  test("a field of ui opens it, and Escape takes the field back", () => {
    show();
    setUi({ [`${name}_open`]: true });
    expect([open(), named("FormSheet").length]).toEqual([[title], 0]);
    expect(top().args[0].args).toEqual(["modal"]);
    escape();
    expect([open(), flags(), sent.filter(({ type }) => type === "set_focus")]).toEqual([[], [], []]);
    setUi({ [`${name}_open`]: true });
    expect(open()).toEqual([title]);
    setUi({ [`${name}_open`]: null }); // by somebody else
    expect(open()).toEqual([]);
  });

  test("is made as the others are: from edge to edge, one bar at its top with the way out, and no footer", async () => {
    await opened(name);
    const modal = top();
    expect(modal.calls.map((call) => call.name)).toContain("frameless");
    expect(modal.calls.filter((call) => /^(submit_label|footer_action|description|height)$/.test(call.name))).toEqual([]);
    expect(Object.values(WIDTHS)).toContain(last(modal, "width"));
    const bars = named("Row").filter((one) => last(one, "inset") === "lg" && all({ drawn: one }).some(({ component, args }) => component === "IconButton" && args[1] === "close"));
    expect(bars.map((bar) => all({ drawn: bar }).filter(({ component }) => ["Icon", "Text", "IconButton"].includes(component)).map((one) => one.component === "Text" ? last(one, "size") : one.component)).map((parts) => [parts.slice(0, 2), parts.at(-1)])).toEqual([[["Icon", "lg"], "IconButton"]]);
    expect(named("HeaderBar").length).toBe(1); // it has the line under it
    press(`${name}-close`);
    expect([open(), flags()]).toEqual([[], []]);
  });

  test("the core's focus opens it, however it is written, and gets it back once", () => {
    show();
    for (const write of [() => focus(FOCUS[name]), () => change((v) => (v.navigation = { focus_widget: FOCUS[name] }))]) {
      write();
      expect(open()).toEqual([title]);
      sent = [];
      escape();
      expect([open(), sent]).toEqual([[], [{ type: "set_focus", widget: "" }]]);
      // asked for by a click before the core has told of it
      setUi({ [`${name}_open`]: true });
      expect(open()).toEqual([title]);
      change((v) => (v.navigation = {}));
      expect(open()).toEqual([title]);
      setUi({ [`${name}_open`]: null });
      expect(open()).toEqual([]);
    }
  });

  test("it is open from the start when it was asked for before, also before the core said anything", () => {
    show((v) => ([v.navigation.focus_widget, v.navigation.focus_target] = FOCUS[name].split(":")));
    expect(open()).toEqual([title]);
    watching = [];
    store.setState(createDeckhandStore().getState(), true);
    setUi({ [`${name}_open`]: true });
    panel = new Modals();
    panel.init(undefined, cx);
    expect(open()).toEqual([title]);
  });

  test("no two controls share an id, no two a state, and every icon is in the window", async () => {
    await opened(name);
    const drawn = draw();
    const ids = drawn.filter((one) => ["Button", "IconButton", "SegmentedControl", "ScrollArea", "ListDetailShell"].includes(one.component)).map((one) => one.args[0]);
    expect(ids.filter((id, i) => ids.indexOf(id) !== i)).toEqual([]);
    const states = drawn.flatMap((one) => one.args).filter((given) => STATES.includes(given?.kind));
    expect(states.filter((one, i) => states.indexOf(one) !== i)).toEqual([]);
    const icons = drawn.flatMap((one) => (one.component === "Icon" ? [one.args[0]] : one.component === "IconButton" ? [one.args[1]] : one.calls.filter((call) => call.name === "icon").map(({ args }) => args[0])));
    expect(icons.length).toBeGreaterThan(0);
    expect(icons.filter((icon) => !ICONS.has(icon))).toEqual([]);
    expect(sent).toEqual([]); // drawing does nothing but draw
  });

  test("whatever is pressed answers with nothing, and asks the core only for what it knows", async () => {
    await opened(name);
    const again = () => opened(name);
    const count = draw().filter(pressable).length;
    expect(count).toBeGreaterThan(1);
    for (let i = 0; i < count; i++) {
      act(() => last(draw().filter(pressable)[i], "on_click")({}, cx));
      await settled();
      await again();
    }
    for (const { args, calls } of named("SegmentedControl")) for (let i = 0; i < args[1].length; i++) act(() => calls.find((call) => call.name === "on_select")!.args[0](i, cx));
    await again();
    if (last(top(), "on_submit") && last(top(), "submit_disabled") !== true) submit(); // Enter
    await settled();
  });
});

test("what is done from one is done after its focus is given back, and the session on screen stays until then", async () => {
  show();
  focus("fleet");
  click("Go to Fix login, Claude Code");
  await settled();
  expect(sent).toEqual([{ type: "set_focus", widget: "" }, { type: "focus_session", session: 2, reopen: true }]);
  expect(open()).toEqual([]);
});

// ---- the projects ----

describe("the projects", () => {
  const listed = () => named("ListDetailShell")[0].calls.filter(({ name }) => name === "row").map(({ args }) => args[0].drawn).filter(({ component }) => component === "Row").map((row) => last(row, "label")).filter((label) => label && label !== "Add project…");
  const heading = () => named("Text").find((one) => last(one, "size") === "lg")?.args[0];
  beforeEach(() => opened("projects"));

  test("are all listed, by a search and a scope", () => {
    expect(listed()).toEqual(["website", "deckhand", "far", "server"]);
    expect(texts()).toContain("main · 3 changed · ↑2 ↓1");
    expect(texts()).toContain("next"); // it was asked for as this opened
    pick("projects-scope", 1);
    expect(listed()).toEqual(["website"]);
    pick("projects-scope", 2);
    expect(listed()).toEqual(["far", "server"]);
    pick("projects-scope", 0);
    panel.pages.projects.search.set_value("me/deck");
    expect([listed(), heading()]).toEqual([["deckhand"], "deckhand"]);
    panel.pages.projects.search.set_value("nothing");
    expect([listed(), named("EmptyState").map((one) => one.args[0]), last(top(), "submit_disabled")]).toEqual([[], ["No matching projects"], true]);
    press("projects-close"); // there is a way out of that too
  });

  test("are in the core's own order, which knows every saved session", () => {
    const rank: any = { website: 4, deckhand: 2, far: 0, server: 3 };
    change((v) => v.workspaces.items.forEach((one: any) => (one.rank = rank[one.name] ?? 0)));
    expect(listed()).toEqual(["deckhand", "server", "website", "far"]);
  });

  test("the one that is chosen is selected, not opened: its folder, worktrees and sessions are shown", async () => {
    expect(heading()).toBe("deckhand");
    click("website");
    await settled();
    expect(sent).toEqual([{ type: "select_project", project_id: 2 }, { type: "list_worktrees", path: "/me/website" }]);
    expect([open(), heading()]).toEqual([["Projects"], "website"]);
    expect(texts()).toEqual(expect.arrayContaining(["/me/website", "next"]));
    expect(rows()).toContain("Focus Fix login, Claude Code");
    click("deckhand");
    expect(rows()).toEqual(expect.arrayContaining(["Browse feat/x", "Focus Session 1, pi", "Resume Old work, pi"]));
    expect(rows()).not.toContain("Resume Lost work, pi"); // its file is gone
  });

  test("every saved session counted in Projects can be reached and resumed", () => {
    change((v) => { v.sessions.history = Array.from({ length: 9 }, (_, i) => ({ ...v.sessions.history[0], title: `Old ${i}`, id: `old-${i}`, updated_ts: NOW - i })); });
    expect(cards()).toContain("Saved sessions · 9");
    expect(rows()).not.toContain("Resume Old 8, pi");
    press("projects-more-saved");
    expect(button("projects-more-saved")).toBeUndefined();
    click("Resume Old 8, pi");
    expect(sent).toEqual([{ type: "open_session", project_id: 1, pi_session_id: "old-8" }]);
  });

  test("each opens in the IDE in its own folder, and a worktree in its own", () => {
    for (const [does, ui] of [
      [() => press("projects-ide"), { ide_root: "/me/deckhand" }],
      [() => click("Browse feat/x"), { ide_root: "/me/wt/x" }],
    ] as const) {
      setUi({ projects_open: true });
      does();
      expect(store.getState().ui).toEqual({ ide_open: true, ide_tab: "explorer", ...ui });
    }
    expect(sent.filter(({ type }) => type === "files_set_root")).toEqual([{ type: "files_set_root", path: "/me/wt/x", base: "/me/deckhand" }]);
  });

  test("a session starts there: with the picker, with an agent at once, in a worktree, on another machine", async () => {
    for (const does of [submit, () => press("projects-new")]) {
      await opened("projects");
      does();
      await settled();
      expect([sent.splice(0), store.getState().ui]).toEqual([[{ type: "select_project", project_id: 1 }], { new_menu_open: true }]);
    }
    const starting = async (does: () => void, project = 1) => {
      await opened("projects");
      panel.pages.projects.chosen = project;
      does();
      await settled();
      expect(open()).toEqual([]);
      return sent.at(-1);
    };
    expect(button("projects-start-codex")).toBeUndefined(); // it is not installed
    expect(await starting(() => press("projects-start-pi"))).toEqual({ type: "new_chat", project_id: 1 });
    expect(await starting(() => press("projects-start-claude"))).toEqual({ type: "new_claude_session", project_id: 1 });
    expect(await starting(() => press("projects-work-/me/wt/x"))).toEqual({ type: "worktree_session", project_id: 1, path: "/me/wt/x" });
    expect(await starting(() => press("projects-start-claude"), 6)).toEqual({ type: "new_claude_session", project_id: 6, launch_revision: "rev-1" });
    expect(await starting(submit, 6)).toEqual({ type: "new_chat", project_id: 6, launch_revision: "rev-1" });
    await opened("projects");
    panel.pages.projects.chosen = 7; // its machine is off
    expect([last(top(), "submit_disabled"), pressable(button("projects-new")), pressable(button("projects-start-pi")), button("projects-ide")]).toEqual([true, false, false, undefined]);
  });

  test("on a machine without an agent a session opens too: it is the way to a shell there", async () => {
    for (const does of [submit, () => press("projects-new")]) {
      await opened("projects");
      change((v) => (v.workspaces.machines[0].harnesses = { pi: false, claude: false, codex: false }));
      panel.pages.projects.chosen = 6;
      expect([last(top(), "submit_disabled"), pressable(button("projects-new")), button("projects-start-pi")]).toEqual([false, true, undefined]);
      does();
      await settled();
      expect(sent.splice(0).at(-1)).toEqual({ type: "new_chat", project_id: 6, launch_revision: "rev-1" });
    }
  });

  test("pin, rename, remove, forget, and to add one: it stays open for each", async () => {
    press("projects-pin-1");
    press("projects-pin-2");
    press("projects-remove");
    press("projects-forget");
    expect(sent.splice(0)).toEqual([
      { type: "set_pinned", project_id: 1, pinned: true }, { type: "set_pinned", project_id: 2, pinned: false },
      { type: "set_hidden", project_id: 1, hidden: true }, { type: "projects_forget_missing" },
    ]);
    press("projects-rename");
    panel.pages.projects.prompt.field.set_value("Desk");
    submit();
    await settled();
    click("Add project…");
    expect(open()).toEqual(["Projects", "Add project"]);
    click("Choose notes");
    await settled();
    expect([sent, open()]).toEqual([[{ type: "rename_project", project_id: 1, name: "Desk" }, { type: "add_project", cwd: "/me/notes" }], ["Projects"]]);
    change((v) => ((v.workspaces.can_forget_missing = false), (v.workspaces.allowed = { add_project: false })));
    expect([button("projects-forget"), rows().includes("Add project…")]).toEqual([undefined, false]);
  });

  test("what asks for a folder goes with the dialog, and is not a part of it", () => {
    click("Add project…");
    const modal = named("FormModal").find((one) => one.args[1] === "Projects")!;
    expect(all({ drawn: modal }).filter(({ component }) => component === "FormModal")).toHaveLength(1);
    setUi({ projects_open: null });
    expect([open(), panel.pages.projects.prompt.modal.is_open()]).toEqual([[], false]);
  });

  test("closed, it asks git for no more, and what comes late draws nothing", async () => {
    show();
    let late: (answer: any) => void = () => {};
    answers.list_worktrees = new Promise((answer) => (late = answer));
    setUi({ projects_open: true });
    draw();
    while (timers.length > 0) timers.shift()!();
    await Promise.resolve();
    escape();
    late({ ok: true, data: { worktrees: [{ path: "/me/website", branch: "late" }], loading: true } });
    await settled();
    expect([sent.filter(({ type }) => type === "list_worktrees").length, panel.pages.projects.git.size]).toEqual([1, 0]);
  });
});

// ---- the chats ----

describe("the chats", () => {
  beforeEach(() => opened("chats"));

  test("are the open and the saved ones, and only chats", () => {
    expect(rows()).toEqual(["Focus What is Odin, Claude Code", "Focus Rename me, pi", "Resume A question, pi", "Resume A record, Claude Code"]);
    expect(texts()).toContain("pi · 1h");
    panel.pages.chats.search.set_value("RECORD");
    expect(rows()).toEqual(["Resume A record, Claude Code"]);
    panel.pages.chats.search.set_value("none of them");
    expect([rows(), named("EmptyState").map((one) => one.args[0]), last(top(), "submit_disabled")]).toEqual([[], ["No chat matches “none of them”"], true]);
  });

  test("a new one, one to go to and one to resume: each closes the dialog", async () => {
    for (const [does, request] of [
      [() => press("chats-new"), { type: "new_chat", project_id: 4 }],
      [() => press("chats-start-claude"), { type: "new_claude_session", project_id: 4 }],
      [() => press("chats-go-5"), { type: "focus_session", session: 5, reopen: true }],
      [() => click("Focus What is Odin, Claude Code"), { type: "focus_session", session: 4, reopen: true }],
      [() => press("chats-go-saved-chat"), { type: "open_session", project_id: 4, pi_session_id: "chat" }],
      [() => click("Resume A record, Claude Code"), { type: "open_session", project_id: 4, pi_session_id: "claude-uuid" }],
      [() => (panel.pages.chats.search.set_value("question"), submit()), { type: "open_session", project_id: 4, pi_session_id: "chat" }],
    ] as const) {
      await opened("chats");
      does();
      await settled();
      expect([sent, open(), flags()]).toEqual([[request], [], []]);
    }
    await opened("chats", (v) => (v.workspaces.allowed = { new_chat: false }));
    expect([pressable(button("chats-new")), pressable(button("chats-start-claude"))]).toEqual([false, false]);
  });

  test("rename and hide keep it open; only what has a name to change has the first", async () => {
    const renamed = async (id: string, name: string) => {
      press(id);
      panel.pages.chats.prompt.field.set_value(name);
      submit();
      await settled();
    };
    await renamed("chats-rename-5", "One");
    await renamed("chats-rename-4", "Two");
    await renamed("chats-rename-saved-rec", "Three");
    expect(button("chats-rename-saved-chat")).toBeUndefined();
    press("chats-hide-4");
    press("chats-hide-saved-rec");
    expect(sent).toEqual([
      { type: "pi_rename", pi_session_id: "pi-5", name: "One" }, { type: "claude_rename", claude_session_id: "pi-4", title: "Two" }, { type: "claude_rename", claude_session_id: "claude-uuid", title: "Three" },
      { type: "set_hidden", pi_session_id: "pi-4", hidden: true }, { type: "set_hidden", pi_session_id: "claude-uuid", hidden: true },
    ]);
    expect(open()).toEqual(["Chats"]);
    change((v) => (v.sessions.open[3].hidden = true));
    expect(rows()).not.toContain("Focus What is Odin, Claude Code");
  });
});

// ---- the machines ----

describe("the machines", () => {
  beforeEach(() => opened("machines"));
  const page = () => panel.pages.machines;
  /** Of the form, while it is there. */
  const fields = () => named("Input").map((one) => last(one, "label")).filter((label) => /^(Address|Name)$/.test(label));
  const off = (v: any) => (v.settings.machines.enabled = v.workspaces.machines_enabled = false);

  test("are each listed with how they are, and how many sessions run there", () => {
    expect(named("StatusPill").map((one) => one.args)).toEqual([["success", "Online"], ["neutral", "Offline"], ["warning", "Needs you to log in"], ["info", "Installing…"]]);
    expect(texts()).toEqual(expect.arrayContaining(["me@box · Deckhand 0.31.3 · Linux x86_64 · 1 session", "It did not answer", "ssh: timed out"]));
  });

  test("each button sends its command, and only what goes to a tab closes the window", async () => {
    for (const [id, request, stays] of [
      ["machines-act-8", { type: "machine_connect", no: 8 }, true],
      ["machines-act-10", { type: "machine_install", no: 10, cancel: true }, true],
      ["machines-again-9", { type: "machine_connect", no: 9 }, true],
      ["machines-remove-7", { type: "machine_remove", no: 7 }, true],
      ["machines-act-9", { type: "machine_login", no: 9 }, false],
    ] as const) {
      await opened("machines");
      press(id);
      await settled();
      expect([sent, open()]).toEqual([[request], stays ? ["Machines"] : []]);
    }
    await opened("machines");
    expect(["machines-act-7", "machines-again-7", "machines-again-8", "machines-again-10"].map(button)).toEqual([undefined, undefined, undefined, undefined]);
    expect(pressable(button("machines-page-8"))).toBe(false); // it is off
    change((v) => (v.workspaces.allowed = { machine_connect: false, machine_add: false }));
    expect([pressable(button("machines-act-8")), pressable(button("machines-add"))]).toEqual([false, false]);
  });

  test("a name is changed over it; a page that opens closes it, one that does not leaves both", async () => {
    press("machines-rename-7");
    page().prompt.field.set_value("crate");
    submit();
    await settled();
    expect([sent.splice(0), open()]).toEqual([[{ type: "machine_rename", no: 7, name: "crate" }], ["Machines"]]);
    press("machines-page-7");
    page().prompt.field.set_value("3000/docs");
    answers.machine_open_page = { ok: false, error: "nothing listens there" };
    submit();
    await settled();
    expect([sent.splice(0), toasts, open()]).toEqual([[{ type: "machine_open_page", no: 7, port: 3000, path: "/docs" }], ["nothing listens there"], ["Machines", "Open web page on box"]]);
    delete answers.machine_open_page;
    submit();
    await settled();
    expect([open(), flags()]).toEqual([[], []]);
  });

  const answerDiscard = (discard: boolean) => {
    const ask = named("ConfirmModal").find((one) => one.args[0].is_open())!;
    expect([last(ask, "cancel_label"), last(ask, "confirm_label")]).toEqual(["Keep editing", "Discard"]);
    act(() => {
      if (!discard) ask.args[0].dismiss();
      else if (ask.args[0].commit()) last(ask, "on_confirm")(cx);
    });
  };

  test("leaving a machine draft asks before losing it and only dismisses the intended layer", async () => {
    for (const id of ["machines-close", "machines-cancel", "machines-act-9"]) {
      await opened("machines");
      press("machines-add");
      page().name.set_value("Build server");
      press(id);
      answerDiscard(false);
      expect([sent, open(), page().name.value()]).toEqual([[], ["Machines"], "Build server"]);
      press(id);
      answerDiscard(true);
      expect([page().name.value(), open(), sent]).toEqual(["", id === "machines-cancel" ? ["Machines"] : [], id === "machines-act-9" ? [{ type: "machine_login", no: 9 }] : []]);
    }
  });

  test("opening a web page does not silently discard an address", async () => {
    press("machines-add");
    page().target.set_value("build.local");
    press("machines-page-7");
    page().prompt.field.set_value("3000");
    submit();
    await settled();
    answerDiscard(false);
    expect([open(), page().target.value()]).toEqual([["Machines"], "build.local"]);
  });

  test("one is added right there: once, and refused it stays with the reason", async () => {
    expect(fields()).toEqual([]);
    press("machines-add");
    expect([page().target.focused > 0, last(top(), "submit_disabled")]).toEqual([true, true]);
    expect(page().modal.dirty).toBe(false);
    page().target.set_value(" me@nuc ");
    expect(page().modal.dirty).toBe(true); // so that what is typed is asked about before it is lost
    answers.machine_add = { ok: false, error: "me@nuc is already in your machines" };
    submit(); // Enter
    expect(last(top(), "submit_disabled")).toBe(true);
    await settled();
    expect([sent.splice(0), toasts, texts().includes("me@nuc is already in your machines"), page().target.value()]).toEqual([[{ type: "machine_add", target: "me@nuc" }], [], true, " me@nuc "]);
    page().name.set_value("Nook");
    expect(texts()).not.toContain("me@nuc is already in your machines");
    delete answers.machine_add;
    press("machines-add-go");
    await settled();
    expect(page().modal.dirty).toBe(false);
    expect([sent, fields(), page().target.value(), open()]).toEqual([[{ type: "machine_add", target: "me@nuc", name: "Nook" }], [], "", ["Machines"]]);
  });

  /** An answer to `type` that comes when it is called. */
  const late = (type: string) => {
    let answer: (answer: any) => void = () => {};
    answers[type] = new Promise((resolve) => (answer = resolve));
    return answer;
  };

  test("an answer that comes after its form was left, or the window closed, does nothing to what is typed since", async () => {
    for (const leave of [() => { press("machines-cancel"); answerDiscard(true); }, () => (escape(), setUi({ machines_open: true }))]) for (const said of [{ ok: true }, { ok: false, error: "no such host" }]) {
      await opened("machines");
      const answer = late("machine_add");
      press("machines-add");
      page().target.set_value("me@one");
      submit();
      leave();
      expect(fields()).toEqual([]);
      press("machines-add");
      expect(page().target.value()).toBe("");
      page().target.set_value("me@two");
      expect([last(top(), "submit_disabled"), last(button("machines-add-go"), "loading")]).toEqual([false, false]);
      answer(said);
      await settled();
      expect([page().target.value(), fields().length, last(top(), "submit_disabled"), texts().includes("no such host")]).toEqual(["me@two", 2, false, false]);
    }
  });

  test("a page that opens after the window was closed does not close the next one", async () => {
    const answer = late("machine_open_page");
    press("machines-page-7");
    page().prompt.field.set_value("3000");
    submit();
    setUi({ machines_open: null }); // by somebody else
    setUi({ machines_open: true });
    answer({ ok: true });
    await settled();
    expect(open()).toEqual(["Machines"]);
  });

  test("turned on, the form for a first one has the keyboard; not in a window that was closed since", async () => {
    const none = (v: any) => (off(v), (v.settings.machines.items = []));
    for (const [leave, focused, adding] of [[() => {}, 1, true], [escape, 0, false], [() => (escape(), setUi({ machines_open: true })), 0, false]] as const) {
      await opened("machines", none);
      const answer = late("set_remote_machines");
      press("machines-on");
      leave();
      const before = page().target.focused;
      change((v) => (v.settings.machines.enabled = true));
      answer({ ok: true });
      await settled();
      expect([page().target.focused - before, page().adding]).toEqual([focused, adding]);
    }
  });

  test("the action to add one opens the form, also when the window is there already", () => {
    for (const before of [() => {}, () => focus("settings:machines"), () => setUi({ machines_open: true })]) {
      show();
      before();
      focus("settings:machine_add");
      expect([open(), fields().length, page().target.focused]).toEqual([["Machines"], 2, 1]);
      escape();
      expect([open(), sent]).toEqual([[], [{ type: "set_focus", widget: "" }]]);
    }
  });

  test("a pending machine list shows neither a blank page nor the first-machine form", async () => {
    await opened("machines", (v) => (v.settings.machines = {}));
    expect(named("EmptyState").map((one) => one.args[0])).toEqual(["Loading machines…"]);
    expect(fields()).toHaveLength(0);
  });

  test("without any the form is there, with nothing to cancel it for", async () => {
    await opened("machines", (v) => (v.settings.machines.items = []));
    expect([fields().length, page().target.focused, button("machines-cancel"), button("machines-add"), cards()]).toEqual([2, 1, undefined, undefined, ["Add your first machine"]]);
  });

  test("off, they are kept and can be turned on here; none is acted on, and none is added", async () => {
    await opened("machines", off);
    expect([cards(), draw().filter(pressable).map((one) => one.args[0])]).toEqual([["Kept · 4"], ["machines-close", "machines-on"]]);
    expect(last(top(), "submit_disabled")).toBe(true);
    press("machines-on");
    await settled();
    expect(sent).toEqual([{ type: "set_remote_machines", on: true }]);
    change((v) => (v.settings.machines.enabled = true));
    expect(button("machines-act-8")).toBeDefined();
  });
});

// ---- the Fleet ----

describe("the Fleet", () => {
  beforeEach(() => opened("fleet"));

  test("has every session of every machine once, by how much it needs the user", () => {
    expect(cards()).toEqual(["Needs you · 1", "Waiting · 1", "Errors · 1", "Working · 1", "Idle · 3"]);
    expect(named("Badge").map((one) => one.args[0])).toEqual(["7", "1 needs you", "1 waiting", "1 error", "1 working", "3 idle"]);
    expect(rows().filter((label) => label.startsWith("Go to"))).toHaveLength(7); // not Atlas's own
    expect(texts().filter((text) => /studio|box|mini/.test(text))).toHaveLength(7);
    change((v) => (v.workspaces.machines_enabled = false));
    expect(rows().some((label) => /Far away|Out of reach/.test(label))).toBe(false);
  });

  test("a session is in the first group that fits, and idle while its machine is off", () => {
    const FITS: [any, string][] = [[{ waiting: true, error: true, question: true }, "waiting"], [{ error: true, unseen: true }, "errors"], [{ question: true, working: true }, "needs"], [{ unseen: true }, "needs"], [{ quick: "running" }, "working"], [{}, "idle"]];
    for (const [s, group] of FITS) expect([s, groupOf(s), groupOf(s, false)]).toEqual([s, group, "idle"]);
  });

  test("goes to the next, marks one or all as read, and says when nobody waits", async () => {
    press("fleet-read-5");
    press("fleet-read-all");
    expect([sent.splice(0), open()]).toEqual([[{ type: "set_unread", pi_session_id: "pi-5", unread: false }, { type: "mark_all_read" }], ["Fleet"]]);
    press("fleet-next");
    expect([sent, open()]).toEqual([[{ type: "next_needing_you" }], []]);
    await opened("fleet", (v) => ((v.attention.needing_you = 0), (v.sessions.open = [])));
    expect([pressable(button("fleet-next")), last(top(), "submit_disabled"), named("EmptyState").map((one) => one.args[0]), texts().includes("Nothing needs you.")]).toEqual([false, true, ["No open sessions"], true]);
  });
});

// ---- the usage ----

describe("the usage", () => {
  beforeEach(() => opened("usage"));
  const facts = () => named("KeyValueRow").map((one) => one.args);

  test("has the totals, and each account with its limits, its credits and its models", () => {
    expect(texts()).toEqual(expect.arrayContaining(["$1.00", "1.2k tokens · 3 turns", "$10.00", "$40.00", "4.0M tokens · 3 turns", "Claude Code · .claude-work", "Read 5m ago", "5h window", "Resets in 2h", "opus · Weekly"]));
    expect(named("Badge").map((one) => [one.args[0], last(one, "tone")])).toEqual([["Max", undefined], ["96% used", "danger"], ["Unknown", "neutral"]]);
    expect(named("StatusPill").map((one) => one.args)).toEqual([["danger", "Limit reached"]]);
    expect(facts()).toEqual([["Used", "1.2k tokens · $1.00"], ["Credits", "$4 left"], ["Extra spend", "extra usage $2"], ["opus", "1.0k tokens · $0.90"], ["Status", "Signed out"], ["Used", "Not reported"]]);
    pick("usage-models", 2);
    expect(facts().slice(3, 5)).toEqual([["opus", "3.0M tokens · $35.00"], ["haiku", "1.0k tokens · $1.00"]]);
  });

  test("is read again when asked, once at a time", () => {
    const reading = () => last(button("usage-refresh"), "loading");
    press("usage-refresh");
    expect([sent, open(), reading()]).toEqual([[{ type: "refresh_usage" }], ["Usage"], false]);
    change((v) => (v.usage.items = [{ source: "pi", failed: true, reading: true }]));
    expect(reading()).toBe(true);
    expect(named("StatusPill").map((one) => one.args)).toEqual([["accent", "Refreshing"]]);
    expect(facts()).toContainEqual(["Used", "Not reported"]);
    change((v) => Object.assign(v.usage.items[0], { reading: false, today: { tokens: 0, cost: 0 } }));
    expect(facts()).toContainEqual(["Used", "0 tokens · $0.00"]);
    expect(named("StatusPill").map((one) => one.args)).toEqual([["danger", "Refresh failed"]]);
    expect(texts()).toContain("Select Refresh to try again.");
    change((v) => (v.usage = { items: [], totals: {} }));
    expect(named("EmptyState").map((one) => one.args[0])).toEqual(["No usage reported yet"]);
  });

  test("a limit's length and the time to its reset are in one unit", () => {
    expect([10080, 4320, 300, 45, 0].map((window_mins) => spanOf({ window_mins }))).toEqual(["Weekly", "3d window", "5h window", "45m window", "Limit"]);
    expect([-5, 60, 7000, 86400 * 4].map((s) => until(1000 + s, 1000))).toEqual(["0m", "1m", "2h", "4d"]);
  });
});

// ---- the notifications ----

describe("the notifications", () => {
  beforeEach(() => opened("notifications"));
  const titles = () => rows().map((label) => label.split(" · ")[0]);

  test("are listed, all or the unread, and lead to where they are from", async () => {
    expect(titles()).toEqual(["Fix login", "Nightly", "Account"]); // the last one leads nowhere and is read
    expect(texts()).toContain("Long gone");
    pick("notices-filter", 1);
    expect([titles(), texts().includes("Long gone")]).toEqual([["Fix login", "Nightly"], false]);
    click("Fix login · Needs you · unread");
    // its tab is not the one in front of its session
    expect([sent, open()]).toEqual([[{ type: "notifications_mark_read", id: 1 }, { type: "focus_session", session: 2, reopen: true }, { type: "focus_tab", tab_id: 21 }], []]);
    await opened("notifications");
    click("Nightly · Job finished · unread");
    expect([sent, open()]).toEqual([[{ type: "notifications_mark_read", id: 2 }, { type: "set_left_tab", tab: "all_jobs", keep_layout: true }], []]);
    await opened("notifications");
    click("Account · Error");
    expect([ran, sent]).toEqual([["settings"], []]);
  });

  test("the unread count can arrive before the notifications", () => {
    change((v) => (v.notifications.items = []));
    expect(named("EmptyState").map((one) => one.args[0])).toEqual(["Loading notifications…"]);
  });

  test("are marked as read, one or all, and cleared; it stays open", () => {
    press("notice-read-2");
    press("notices-read-all");
    press("notices-clear");
    expect([sent, open()]).toEqual([[{ type: "notifications_mark_read", id: 2 }, { type: "notifications_mark_read", all: true }, { type: "notifications_clear" }], ["Notifications"]]);
    change((v) => ((v.notifications.unread = 0), v.notifications.items.forEach((one: any) => (one.read = true))));
    expect([pressable(button("notices-read-all")), titles()]).toEqual([false, ["Fix login", "Nightly", "Account"]]);
    pick("notices-filter", 1);
    expect(named("EmptyState").map((one) => one.args[0])).toEqual(["Nothing unread"]);
    change((v) => (v.notifications.items = []));
    expect([named("EmptyState").map((one) => one.args[0]), pressable(button("notices-clear"))]).toEqual([["No notifications"], false]);
  });

  test("above them is all that waits for an agent, of every session, and only while something does", async () => {
    expect(cards().filter((name) => name.startsWith("Waiting"))).toEqual([]);
    const mail = (mail_id: string, more: any = {}) => ({ mail_id, ask_id: "", from_tab: 10, from_harness: "pi", from_title: "Session 1", awaiting: true, bytes: 1536, ...more });
    const wait = (v: any) => {
      v.tabs.items = [
        { id: 10, session: 1, kind: "pi", harness: "pi", status: "running", held_texts: { count: 0 }, peer_notices: [mail("queued", { awaiting: false })] },
        { id: 21, session: 2, kind: "claude", harness: "codex", status: "running", peer_notices: [mail("m1", { ask_id: "a1" })] },
        { id: 40, session: 4, kind: "claude", harness: "claude", status: "running", peer_muted: true, peer_notices: [mail("m2")] },
        { id: 50, session: 5, kind: "claude", harness: "claude", status: "running", held_texts: { count: 2, who: "Atlas", message: "2 messages from Atlas wait: you are typing a message · “Say: Claude is working · “now””" } },
        { id: 51, session: 5, kind: "claude", harness: "claude", status: "running", waiting: true, held_texts: { count: 1, who: "you" } },
        { id: 52, session: 5, kind: "claude", harness: "claude", status: "running", held_texts: { count: 1, who: "Atlas", message: "1 message from Atlas waits: Claude is working · “Hello”" } },
      ];
    };
    change(wait);
    expect(cards()).toContain("Waiting messages · 6");
    // what the user has to approve is first
    expect(titles().slice(0, 6)).toEqual(["Show the tab: Session 1 asks Fix login", "Show the tab: Session 1 writes to What is Odin", "Show the tab: Session 1 writes to Session 1", "Show the tab: Rename me", "Show the tab: Rename me", "Show the tab: Rename me"]);
    for (const id of ["wait-approve-m1", "wait-drop-m1", "wait-unmute-m2", "wait-drop-queued", "wait-send-50", "wait-drop-held-50"]) press(id);
    await settled();
    expect([sent, open()]).toEqual([
      [
        { type: "peer_approve", mail_id: "m1" }, { type: "peer_drop", mail_id: "m1" }, { type: "peer_set_mute", tab_id: 40, muted: false }, { type: "peer_drop", mail_id: "queued" },
        { type: "claude_held", tab_id: 50, op: "send" }, { type: "claude_held", tab_id: 50, op: "drop" },
      ],
      ["Notifications"],
    ]);
    // the core refuses these: a muted tab's, one that waits for no word, and one whose agent has a question or is at work
    expect([button("wait-approve-m2"), button("wait-approve-queued"), pressable(button("wait-send-51")), pressable(button("wait-send-52"))]).toEqual([undefined, undefined, false, false]);
    expect(texts()).toContain("pi · 1.5 KB · its tab is muted: unmute it to approve");
    // approvals are counted with the unread; what is queued or held is not
    expect(named("HeaderBar").length && named("Badge").map((one) => one.args[0])).toEqual(["4"]);
    sent = [];
    click("Show the tab: Session 1 asks Fix login");
    expect([sent, open()]).toEqual([[{ type: "focus_session", session: 2, reopen: true }, { type: "focus_tab", tab_id: 21 }], []]);
  });

  test("early Escape on an optimistic open cancels core focus and ignores the late echo", async () => {
    show();
    let resolveCancel!: (v: any) => void;
    answers.set_focus = new Promise((r) => (resolveCancel = r));
    setUi({ notifications_open: true, notifications_pending: true });
    draw();
    expect(open()).toEqual(["Notifications"]);
    // Escape before core echoes focus_widget: "notifications"
    escape();
    expect([open(), sent]).toEqual([[], [{ type: "set_focus", widget: "" }]]);
    // Core's intermediate echo of the original optimistic set_focus arrives
    change((v) => (v.navigation.focus_widget = "notifications"));
    draw();
    expect(open()).toEqual([]);
    // Cancel finishes and core clears focus
    change((v) => (v.navigation.focus_widget = ""));
    resolveCancel({ ok: true });
    await settled();
    expect(open()).toEqual([]);
  });
});

test("Projects schedules worktree loading from render via cx.timer.after, not from the store hook", async () => {
  show();
  setUi({ projects_open: true });
  // Before render(), nothing was sent from the store follow() callback
  expect(sent).toEqual([]);
  draw();
  expect(timers.length).toBeGreaterThan(0);
  await settled();
  expect(sent.some((cmd) => cmd.type === "list_worktrees")).toBe(true);
});

// ---- a message to an agent ----

describe("a message", () => {
  const agent = (id: number, session: number, harness: string, more: any = {}) => ({ id, session, kind: harness === "pi" ? "pi" : "claude", harness, title: harness, status: "running", agent: "idle", waiting: false, machine: 0, peer_supported: true, held_texts: { count: 0 }, ...more });
  const TABS = () => [
    agent(10, 1, "pi"), agent(20, 2, "claude"), agent(21, 2, "codex", { title: "Reviewer" }), agent(30, 3, "copilot"), agent(60, 6, "claude", { machine: 7, peer_supported: false }),
    // none of these takes one
    agent(11, 1, "agy", { peer_supported: false }), agent(31, 3, "pi", { status: "exited" }), agent(40, 4, "claude", { status: "not_started" }), agent(50, 1, "codex", { peer_supported: false }), agent(70, 7, "pi", { machine: 8 }),
    { id: 80, session: 5, kind: "shell", status: "running" },
  ];
  const ask = (to: any = {}, edit = (_: any) => {}) => {
    show((v) => ((v.tabs.items = TABS()), edit(v)));
    setUi(messageTo(to));
  };
  const again = (to: any) => setUi(messageTo(to));
  const put = (id: number, more: any) => change((v) => Object.assign(v.tabs.items.find((one: any) => one.id === id), more));
  const field = () => named("TextArea")[0]?.args[0];
  const type = (text: string) => act(() => field().set_value(text));
  const send = async (text: string) => (type(text), press("message-send"), await settled());
  /** An answer of the core's that comes when it is told to. */
  const later = (type: string) => {
    let done: any;
    answers[type] = new Promise((resolve) => (done = resolve));
    return async (answer: any) => (done(answer), await settled());
  };
  const REFUSED = { ok: false, error: "no" };

  test("goes to the tab by its kind, as it was typed, and closes", async () => {
    for (const [tab, type] of [[10, "pi_prompt"], [20, "claude_prompt"], [21, "claude_prompt"], [30, "claude_prompt"], [60, "claude_prompt"]] as const) {
      ask({ tab });
      expect([open().length, field().focused]).toEqual([1, 1]);
      await send("  Look at it\nand run the tests ");
      expect([sent, open(), flags()]).toEqual([[{ type, tab_id: tab, text: "Look at it\nand run the tests" }], [], []]);
    }
    expect(toasts).toEqual(["Far away gets it once it is idle"]); // the other machine does not say when
    ask({ tab: 20 });
    answers.claude_prompt = { ok: true, data: { held: 1, waits: "Claude is working" } };
    type("Hello");
    submit(); // ⌘↩
    await settled();
    expect(toasts).toEqual(["Fix login gets it later: Claude is working"]);
  });

  test("only an agent that the core takes one for is offered", () => {
    ask();
    expect(rows().map((label) => label.replace(/^Message ([^,]+), .*$/, "$1"))).toEqual(["Session 1", "Fix login", "Fix login", "Broken", "Far away"]);
    const state = store.getState();
    const why = Object.fromEntries(state.tabs.items.map((tab: any) => [tab.id, refusalOf(state, tab)]));
    expect(why).toEqual({
      10: "", 20: "", 21: "", 30: "", 60: "", 11: "Antigravity takes none", 31: "Its agent is not running", 40: "Its agent is not running", 50: "Its Codex is too old", 70: "Its machine is offline", 80: null,
    });
    expect([1, 2, 4, 5, 7].map((id) => sessionRefusal(state, id))).toEqual(["", "", "Its agent is not running", null, "Its machine is offline"]);
    // a chat's Codex is never a peer, so that says nothing of its age
    change((v) => (v.tabs.items = [agent(41, 4, "codex", { peer_supported: false })]));
    expect(refusalOf(store.getState(), store.getState().tabs.items[0])).toBe("");
  });

  test("it says that a message is held only when it is", () => {
    const note = (more: any) => {
      show((v) => (v.tabs.items = [agent(30, 3, "claude", more)]));
      return takersOf(store.getState())[0].note ?? "";
    };
    expect(note({})).toBe("");
    expect(note({ held_texts: { count: 1 } })).toStartWith("Held until");
    expect(note({ waiting: true })).toContain("held");
    show((v) => ((v.tabs.items = [agent(30, 3, "claude")]), (v.sessions.open.find((one: any) => one.id === 3).working = true)));
    expect(takersOf(store.getState())[0].note).toStartWith("Held until");
  });

  test("of several agents one is chosen first: by a click, or with Enter after a search", async () => {
    ask({ session: 2 });
    expect([field(), rows().length, sent]).toEqual([undefined, 2, []]);
    click("Message Fix login, website · Reviewer · Codex");
    await send("Hello");
    expect(sent).toEqual([{ type: "claude_prompt", tab_id: 21, text: "Hello" }]);
    ask({ session: 1 }); // of its agents one takes a message
    expect(field()).toBeDefined();
    ask();
    act(() => named("Input")[0].args[0].set_value("far"));
    submit();
    await send("Hello");
    expect(sent).toEqual([{ type: "claude_prompt", tab_id: 60, text: "Hello" }]);
    show((v) => (v.tabs.items = []));
    again({});
    expect(named("EmptyState").length).toBe(1);
    press("message-new");
    expect([ran, open()]).toEqual([["new_session"], []]);
  });

  test("what was typed is kept for its agent until it is sent", async () => {
    ask({ tab: 10 });
    type("For ten");
    escape();
    again({ tab: 20 });
    expect(field().value()).toBe("");
    type("For twenty");
    press("message-other");
    click("Message Session 1, deckhand · pi");
    expect(field().value()).toBe("For ten");
    press("message-send");
    await settled();
    again({ tab: 10 });
    expect(field().value()).toBe("");
    escape();
    again({ tab: 20 });
    expect(field().value()).toBe("For twenty");
  });

  test("a refusal is said in the dialog, and the text stays", async () => {
    ask({ tab: 10 });
    for (const [error, words] of [["pi is waiting for the user", "Not sent. pi waits for your answer first."], ["no bridge connected for this tab", "Not sent. pi is not ready yet. Try again in a moment."], ["text is over 64 KB", "Not sent. Text is over 64 KB"]]) {
      answers.pi_prompt = { ok: false, error };
      await send("Hello");
      expect([open().length, field().value(), texts().includes(words), toasts]).toEqual([1, "Hello", true, []]);
    }
    type("Hello!");
    expect(texts().some((text) => String(text).startsWith("Not sent"))).toBe(false);
  });

  test("it is not sent while the core would refuse it, and the dialog says why", async () => {
    ask({ tab: 10 });
    type("Hello");
    const stopped = () => [last(button("message-send"), "disabled"), last(top(), "submit_disabled"), texts().some((text) => /takes no message|no more can|no longer running/.test(text))];
    expect(stopped()).toEqual([false, false, false]);
    put(10, { waiting: true });
    expect(stopped()).toEqual([true, true, true]);
    put(10, { waiting: false });
    expect(stopped()).toEqual([false, false, false]);
    put(10, { status: "exited" }); // it is gone while one writes
    expect([stopped(), field().value()]).toEqual([[true, true, true], "Hello"]);
    ask({ tab: 20 });
    type("Hello");
    put(20, { waiting: true, held_texts: { count: 7 } }); // held, so taken
    expect(stopped()).toEqual([false, false, false]);
    put(20, { held_texts: { count: 8 } });
    expect(stopped()).toEqual([true, true, true]);
    put(20, { held_texts: { count: 0 } });
    type("  ");
    expect(stopped()).toEqual([true, true, false]);
    expect(sent).toEqual([]);
  });

  test("an answer that comes late touches no other agent's dialog", async () => {
    for (const answer of [{ ok: true }, REFUSED]) {
      ask({ tab: 10 });
      const done = later("pi_prompt");
      type("For ten");
      press("message-send"); // nothing is settled before the core answers
      expect([last(button("message-send"), "loading"), pressable(button("message-send"))]).toEqual([true, false]); // and not twice
      escape();
      again({ tab: 20 });
      type("For twenty");
      await done(answer);
      expect([open(), field().value(), texts().some((text) => String(text).startsWith("Not sent"))]).toEqual([["Message Fix login"], "For twenty", false]);
      expect(toasts).toEqual([answer.ok ? "Sent to Session 1" : "Session 1 did not get your message, which is kept. No"]);
      escape();
      again({ tab: 10 });
      expect(field().value()).toBe(answer.ok ? "" : "For ten");
    }
  });

  test("says that an agent works only when it is that one, and where several are, nothing", () => {
    const pills = () => named("StatusPill").map((one) => one.args[1]);
    ask({ tab: 30 }, (v) => ((v.sessions.open[2] = { ...v.sessions.open[2], working: true, error: false }), (v.tabs.items = v.tabs.items.filter((one: any) => one.id !== 31))));
    expect(pills()).toEqual(["Running"]);
    ask({ tab: 21 }, (v) => (v.sessions.open[1].working = true));
    expect(pills()).toEqual([]);
    put(21, { waiting: true });
    expect(pills()).toEqual(["Waiting"]);
  });

  test("its tab is shown from it, with the text kept; closed, it watches nothing", () => {
    ask({ tab: 21 });
    type("Half a");
    press("message-tab");
    expect([sent, open()]).toEqual([[{ type: "focus_session", session: 2, reopen: true }, { type: "focus_tab", tab_id: 21 }], []]);
    const before = watching.map((one) => one.changes);
    put(21, { waiting: true });
    expect(watching.map((one) => one.changes)).toEqual(before);
    again({ tab: 21 });
    expect(field().value()).toBe("Half a");
  });
});
