// The sidebar, the Dry Dock sheet and the status bar, against the shipped store and a `deckhand-ui` that
// writes down what it is told. What the real runtime refuses is refused here too: a method a component
// does not have, a command or an argument the core does not know, an action there is none of.

import { beforeEach, describe, expect, mock, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { applyViewDelta, applyViewFull, createDeckhandStore, store } from "../lib/store.js";

const ROOT = new URL("..", import.meta.url).pathname;
const LANE = ["sidebar", "dry_dock", "status_bar"];
const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
const UI = read("types/deckhand-ui.d.ts");
const API = read("types/deckhand.d.ts");
const COMPONENTS = [...UI.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);
const STATES = [...UI.matchAll(/export const (\w+State): \{ \(/g)].map(([, name]) => name);

/** What the types say a component does not have. The last three they allow, and the runtime does not. */
const REFUSED = new Map([...UI.matchAll(/export type (\w+)Element = [^\n]*\{\n([\s\S]*?)\n  \};?/g)].map(([, name, body]) => [name, new Set([...body.matchAll(/^    (\w+)\(unavailable: never\)/gm)].map(([, method]) => method))]));
const NOWHERE = ["id", "group", "group_hover"];

/** The core's commands: each argument, and whether it can be left out. */
const COMMANDS = new Map(
  [...API.slice(API.indexOf("export interface Commands {")).matchAll(/^    "([\w.]+)": \{ (.*) \};$/gm)].map(([, type, args]) => [type, new Map([...args.matchAll(/"(\w+)"(\??):/g)].map(([, name, optional]) => [name, optional === "?"]))]),
);
const ACTIONS = new Set([...API.slice(API.indexOf("export type ActionId ="), API.indexOf("export interface Commands {")).matchAll(/^    \| "([\w.]+)"/gm)].map(([, id]) => id));

/** The library's icons that are in the window (gpui-kit-assets, default-icons.txt): another one draws nothing. */
const LIBRARY = new Set(
  `a-large-small arrow-down arrow-left arrow-right arrow-up asterisk ban battery-charging battery-full battery-low battery-medium battery-warning battery bell book-open bot building-2 calendar
  case-sensitive chart-pie check chevron-down chevron-left chevron-right chevron-up chevrons-up-down circle-alert circle-check circle-user circle-x close copy cpu dash delete ellipsis-vertical ellipsis
  external-link eye-off eye file-text file folder-closed folder-open folder frame gallery-vertical-end github globe hard-drive heart-off heart inbox info inspector layout-dashboard loader-circle loader map
  maximize memory-stick menu mic minimize minus moon network palette panel-bottom-open panel-bottom panel-left-close panel-left-open panel-left panel-right-close panel-right-open panel-right pause play plus
  redo-2 redo refresh-cw replace resize-corner rotate-cw search settings-2 settings sort-ascending sort-descending square-terminal square star-fill star-off star sun thumbs-down thumbs-up triangle-alert undo-2
  undo user whole-word window-close window-maximize window-minimize window-restore`.split(/\s+/),
);
const OWN = new Set(readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", "")));

// ---- the runtime ----

type Call = { name: string; args: any[] };
type Drawn = { component: string; args: any[]; calls: Call[] };

function element(component: string, args: any[]): any {
  const drawn: Drawn = { component, args, calls: [] };
  const self: any = new Proxy({}, {
    get: (_, name) => {
      if (name === "drawn") return drawn;
      if (NOWHERE.includes(String(name)) || REFUSED.get(component)?.has(String(name))) throw new TypeError(`${component} has no ${String(name)}`);
      return (...given: any[]) => {
        drawn.calls.push({ name: String(name), args: given });
        if (name === "when" && given[0]) given[1](self);
        return self;
      };
    },
  });
  return self;
}

function state(kind: string, args: any[]) {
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
    on: (event: string, handler: (event: any, cx: any) => void) => heard.push([event, handler]) > 0,
    submit: () => tell("submit"),
    set_options: (options: any[]) => void (self.options = options),
    focus: () => void (self.focused = true),
    release: () => void (self.released = true),
    open: () => void (self.shown || Object.assign(self, { shown: true, dirty: false })),
    /** With a draft it asks first, and stays. */
    close: () => void (self.dirty ? (self.asks = self.shown) : (self.shown = false)),
    commit: () => self.shown && !Object.assign(self, { shown: false, dirty: false, asks: false }).shown,
    is_open: () => self.shown,
    set_dirty: (dirty: boolean) => void (self.shown && (self.dirty = dirty)),
  };
  return self;
}

let sent: any[] = [];
let ran: string[] = [];
let toasts: string[] = [];
let answers: Record<string, any> = {};
let tasks: Promise<unknown>[] = [];
const cx: any = {
  notify() {},
  stop_propagation() {},
  sleep: async () => {},
  spawn: (body: (cx: any) => Promise<unknown>) => void tasks.push(body(cx)),
};
/** Until what the handlers started is done. */
const settled = async () => {
  for (let i = 0; i < 5; i++) await Promise.resolve();
  while (tasks.length > 0) await Promise.all(tasks.splice(0));
};

function check(request: any) {
  const known = COMMANDS.get(request.type);
  if (!known) throw new Error(`no command ${request.type}`);
  const given = Object.keys(request).filter((name) => name !== "type" && request[name] !== undefined);
  const wrong = given.filter((name) => !known.has(name));
  const missing = [...known].filter(([name, optional]) => !optional && !given.includes(name)).map(([name]) => name);
  if (wrong.length > 0 || missing.length > 0) throw new Error(`${request.type}: unknown ${wrong}, missing ${missing}`);
}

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
const setUi = (partial: any) => store.setState((now) => ({ ui: Object.fromEntries(Object.entries({ ...now.ui, ...partial }).filter(([, value]) => value != null)) }));

const made = (names: string[], make: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => make(name, args) }]));
// another test's `deckhand`, in the same run, may export less: bun would keep its list of names
for (const name of ["gpui-kit", "deckhand-ui", "deckhand"]) delete require.cache[name];
mock.module("gpui-kit", () => ({ View: class {} }));
mock.module("deckhand-ui", () => ({ ...made(COMPONENTS, element), ...made(STATES, state) }));
mock.module("deckhand", () => ({
  store,
  setUi,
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
}));

const { default: Sidebar } = (await import("../panels/sidebar/main.js")) as any;
const { default: DryDocks, ...form } = (await import("../panels/dry_dock/main.js")) as any;
const { default: StatusBar, CORE } = (await import("../panels/status_bar/main.js")) as any;
const model = (await import("../panels/sidebar/model.js")) as any;

// ---- looking at a panel ----

let panel: any;
function show(Panel: any) {
  watching = [];
  panel = new Panel();
  panel.init(undefined, cx);
  return panel;
}

function all(root: any): Drawn[] {
  const { drawn } = root;
  const inside = (value: any): Drawn[] => (Array.isArray(value) ? value.flatMap(inside) : value?.drawn ? all(value) : []);
  return [drawn, ...inside(drawn.args), ...drawn.calls.flatMap((call: Call) => inside(call.args))];
}
const draw = () => all(panel.render(cx));
const last = (one: Drawn, method: string) => one.calls.findLast((call) => call.name === method)?.args[0];
const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
const button = (id: string) => draw().find((one) => /Button$/.test(one.component) && one.args[0] === id)!;
const press = (id: string) => last(button(id), "on_click")({}, cx);
const rows = () => named("Row").filter((row) => last(row, "on_click")).map((row) => last(row, "label"));
const click = (label: string | RegExp) => {
  const row = named("Row").find((one) => last(one, "on_click") && (typeof label === "string" ? last(one, "label") === label : label.test(last(one, "label"))));
  if (!row) throw new Error(`no row ${label} in ${rows()}`);
  return last(row, "on_click")({}, cx);
};
const texts = () => named("Text").map((one) => one.args[0]);
const pills = () => named("StatusPill").map((one) => one.args);
const lastSent = () => sent.at(-1);

// ---- the core's views ----

const session = (id: number, more: any = {}) => ({
  id, project: 1, title: `Session ${id}`, agent: "pi", machine: 0, active_tab: id * 10, pi_session_id: `pi-${id}`, quick: "idle", attention_rank: 4, shown_at: id,
  sort_order: { recent: id, name: id, created: id, attention: id }, ...more,
});
const VIEWS = () => ({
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
type Views = ReturnType<typeof VIEWS>;
let views: any;
let rev = 0;
/** The core's views change, as a delta says it. */
const change = (edit: (views: any) => void) => {
  edit(views);
  applyViewDelta({ type: "view.delta", rev: ++rev, views: structuredClone(views) });
};

beforeEach(() => {
  [sent, ran, toasts, answers, tasks, watching] = [[], [], [], { list_worktrees: { ok: true, data: { worktrees: [], loading: false } } }, [], []];
  store.setState(createDeckhandStore().getState(), true);
  views = VIEWS() satisfies Views;
  applyViewFull({ type: "view.full", rev: ++rev, views: structuredClone(views) });
});

// ---- all three ----

const FILES = LANE.flatMap((name) => readdirSync(`${ROOT}panels/${name}`).filter((file) => file.endsWith(".js")).map((file) => `panels/${name}/${file}`));

describe("the files", () => {
  test("each manifest is of a slot the layout has", () => {
    const manifests = LANE.map((name) => JSON.parse(read(`panels/${name}/panel.json`)));
    expect(manifests).toEqual([{ slot: "sidebar", order: 0 }, { slot: "overlays", order: 20 }, { slot: "status_bar", order: 0 }]);
    const layout = JSON.parse(read("layouts/main.json"));
    const placed = JSON.stringify([layout.root, layout.layers]);
    for (const { slot } of manifests) expect([slot, layout.slots.includes(slot) && placed.includes(`"slot":"${slot}"`)]).toEqual([slot, true]);
  });

  test("the scripts keep to the kit, with no exception", () => {
    expect(FILES.length).toBeGreaterThanOrEqual(5);
    for (const file of FILES) {
      const source = read(file);
      expect([file, lint(source, file)]).toEqual([file, []]);
      expect(source).not.toContain("kit-lint-allow");
    }
  });

  test("every command and action they name is one there is", () => {
    expect([COMMANDS.size > 200, ACTIONS.size > 100]).toEqual([true, true]);
    const source = FILES.map(read).join("\n");
    const types = [...source.matchAll(/type: "([\w.]+)"/g)].map(([, type]) => type);
    expect(types.length).toBeGreaterThan(30);
    expect(types.filter((type) => !COMMANDS.has(type))).toEqual([]);
    expect([...source.matchAll(/\brun\("(\w+)"\)/g)].map(([, id]) => id).filter((id) => !ACTIONS.has(id))).toEqual([]);
  });
});

/** The panels in what they can look like: whatever is folded is open. */
const LOOKS: [string, () => void][] = [
  ["sessions", () => show(Sidebar).folded.clear()],
  ["sessions by project, one line each", () => Object.assign(show(Sidebar), { grouped: true, dense: true }).folded.clear()],
  ["projects", () => {
    setUi({ sidebar_tab: "projects" });
    change((v) => Object.assign(v.workspaces, { can_forget_missing: true, machines_enabled: true, machines: [{ no: 7, name: "box", status: "offline", action: "Connect", label: "Offline" }] }));
    Object.assign(show(Sidebar), { adding: true, machine: "all" });
    for (const id of [1, 2, 3]) panel.expanded.add(id);
  }],
  ["the empty sidebar", () => {
    change((v) => Object.assign(v, { sessions: { open: [] }, workspaces: { items: [] } }));
    show(Sidebar);
  }],
  ["the docks", () => {
    setUi({ dry_dock_open: true });
    show(DryDocks);
    panel.opened = "checkout";
    panel.adding = panel.folder(cx);
    press("use-full");
    panel.adding = panel.folder(cx);
  }],
  ["the status bar", () => {
    change((v) => (v.desk.holder_lost = true));
    show(StatusBar);
  }],
];

describe.each(LOOKS)("%s", (_, look) => {
  beforeEach(look);

  test("no two controls share an id, and no two a state", () => {
    const drawn = draw();
    const ids = drawn.filter((one) => ["Button", "IconButton", "SegmentedControl", "ScrollArea"].includes(one.component)).map((one) => one.args[0]);
    expect(ids.filter((id, i) => ids.indexOf(id) !== i)).toEqual([]);
    const mounted = drawn.flatMap((one) => one.args).filter((given) => STATES.includes(given?.kind));
    expect(mounted.filter((one, i) => mounted.indexOf(one) !== i || one.released)).toEqual([]);
    expect(sent).toEqual([]); // drawing does nothing but draw
  });

  test("every icon is in the window", () => {
    const icons = draw().flatMap((one) => (one.component === "Icon" ? [one.args[0]] : one.component === "IconButton" ? [one.args[1]] : one.calls.filter(({ name }) => name === "icon").map(({ args }) => args[0])));
    expect(icons.length).toBeGreaterThan(0);
    expect(icons.filter((icon) => !LIBRARY.has(icon) && !OWN.has(icon))).toEqual([]);
  });

  test("whatever is pressed, with every row's actions shown, asks the core only for what it knows", async () => {
    const pressed = new Set<string>();
    const pressAll = async () => {
      for (const { component, args } of draw().filter((one) => last(one, "on_click") && last(one, "disabled") !== true)) {
        const [id] = args;
        if (component === "Row" || pressed.has(id)) continue;
        pressed.add(id);
        look(); // each from the same start; a button of a tray is pressed with its row's tray
        if (/^more-/.test(id)) {
          press(id);
          const tray = draw().filter((one) => one.component === "Button" && String(one.args[0]).endsWith(id.slice("more".length)) && last(one, "disabled") !== true);
          expect(tray.length).toBeGreaterThanOrEqual(2); // of one whose file is gone: Pin, Hide
          for (const one of tray) last(one, "on_click")({}, cx);
        } else press(id);
        await settled();
      }
      look();
      for (const row of named("Row")) if (last(row, "disabled") !== true) last(row, "on_click")?.({}, cx);
      await settled();
    };
    await pressAll();
    expect(pressed.size + sent.length).toBeGreaterThan(0);
  });
});

test("before the core said anything, and after it said nothing much, each is drawn", () => {
  store.setState(createDeckhandStore().getState(), true);
  for (const Panel of [Sidebar, DryDocks, StatusBar]) {
    show(Panel);
    expect(draw().length).toBeGreaterThan(0);
  }
  show(Sidebar);
  expect(named("EmptyState").map((one) => one.args[0])).toEqual(["Waiting for Deckhand"]);
});

// ---- the sidebar ----

describe("the sidebar's sessions", () => {
  const titles = () => rows().filter((label) => /, (pi|Claude Code|Codex), /.test(label)).map((label) => label.split(", ")[0]);
  const saved = () => rows().filter((label) => label.startsWith("Resume ")).map((label) => label.slice(7).split(", ")[0]);
  beforeEach(() => void show(Sidebar));

  test("are in sections, with what they are up to; Atlas's own is not among them", () => {
    expect(rows().filter((label) => /, \d+$/.test(label))).toEqual(["Pinned, 1", "Active, 2", "History, 4"]);
    expect(titles()).toEqual(["Payments", "Session 1", "Fix login"]);
    expect(pills().filter(([, word]) => word !== "1 needs you")).toEqual([["accent", "Unread"], ["success", "Running"], ["warning", "Waiting"]]);
    const chosen = named("Row").filter((row) => last(row, "selected") === true).map((row) => last(row, "label"));
    expect(chosen).toEqual(["Session 1, pi, Running"]);
  });

  test("a click on one shows it", () => {
    click(/^Fix login/);
    expect(sent).toEqual([{ type: "focus_session", session: 2 }]);
  });

  test("the filters are the core's: each is asked for, and what it says is what is listed", () => {
    const FILTERS: [string, any, (v: any) => void, string[]][] = [
      ["running", { type: "set_filter", running: true }, (v) => (v.sessions.only_running = true), ["Session 1"]],
      ["waiting", { type: "set_filter", waiting: true }, (v) => Object.assign(v.sessions, { only_running: false, only_waiting: true }), ["Fix login"]],
      ["pinned", { type: "set_filter", pinned: true }, (v) => Object.assign(v.sessions, { only_waiting: false, only_pinned: true }), ["Payments"]],
      ["attention", { type: "set_sidebar_view", view: "attention" }, (v) => Object.assign(v.sessions, { only_pinned: false, view: "attention" }), ["Fix login", "Payments", "Session 1"]],
    ];
    for (const [id, request, said, expected] of FILTERS) {
      press(`only-${id}`);
      expect(lastSent()).toEqual(request);
      expect(last(button(`only-${id}`), "selected")).toBe(false); // not before the core says so
      change(said);
      expect(last(button(`only-${id}`), "selected")).toBe(true);
      expect(titles()).toEqual(expected);
    }
    press("only-attention");
    expect(lastSent()).toEqual({ type: "set_sidebar_view", view: "projects" });
  });

  test("the search finds by title, project and harness, and tells the core", () => {
    for (const [text, expected] of [["login", ["Fix login"]], ["CLAUDE website", ["Fix login"]], ["checkout", ["Payments"]], ["", ["Payments", "Session 1", "Fix login"]]] as const) {
      panel.search.set_value(text);
      expect(titles()).toEqual([...expected]);
      expect(lastSent()).toEqual({ type: "set_filter", text });
    }
  });

  test("the filter has the keyboard when the core points at it, each time and also as the column opens", async () => {
    const asked = async () => {
      await settled();
      const { focused } = panel.search;
      panel.search.focused = false;
      return [focused, sent.splice(0)];
    };
    const point = (focus_widget: string) => change((v) => (v.navigation = { focus_widget }));
    expect(await asked()).toEqual([false, []]);
    for (const _ of [1, 2]) {
      point("sidebar_filter");
      expect(await asked()).toEqual([true, [{ type: "set_focus", widget: "" }]]);
      point("");
      expect(await asked()).toEqual([false, []]);
    }
    point("palette");
    expect(await asked()).toEqual([false, []]);
    point("sidebar_filter");
    await asked();
    show(Sidebar);
    expect(await asked()).toEqual([true, [{ type: "set_focus", widget: "" }]]);
  });

  test("an echo of an earlier key does not undo a later one, and a filter from elsewhere is shown", () => {
    panel.search.set_value("a");
    panel.search.set_value("ab");
    change((v) => (v.sessions.filter = "a"));
    expect(panel.search.value()).toBe("ab");
    change((v) => (v.sessions.filter = "ab"));
    const before = sent.length;
    change((v) => (v.sessions.filter = "from the CLI"));
    expect([panel.search.value(), sent.length]).toEqual(["from the CLI", before]);
  });

  test("Enter in the search opens the first that is found: open, else saved", () => {
    panel.search.set_value("login");
    draw();
    panel.search.submit();
    expect(lastSent()).toEqual({ type: "focus_session", session: 2 });
    panel.search.set_value("old work");
    draw();
    panel.search.submit();
    expect(lastSent()).toEqual({ type: "open_session", project_id: 1, pi_session_id: "old" });
  });

  test("a hidden one is left out until it is asked for, or waits for the user", () => {
    change((v) => (v.sessions.open[0].hidden = true));
    expect(titles()).not.toContain("Session 1");
    press("hidden");
    expect(lastSent()).toEqual({ type: "set_filter", show_hidden: true });
    change((v) => (v.sessions.show_hidden = true));
    expect(titles()).toContain("Session 1");
    change((v) => ((v.sessions.show_hidden = false), (v.sessions.open[0].waiting = true)));
    expect(titles()).toContain("Session 1");
  });

  test("are sorted by the core's ranks, which its order asks for", () => {
    const { calls } = named("Select", panel.sessionSort)[0];
    calls.find(({ name }) => name === "on_change")!.args[0]("name", cx);
    expect(lastSent()).toEqual({ type: "set_sort", section: "sessions", by: "name" });
    change((v) => {
      v.sessions.sort = "name";
      v.sessions.open[0].sort_order.name = 9;
    });
    expect(titles()).toEqual(["Payments", "Fix login", "Session 1"]);
    expect(panel.sessionSort.value()).toBe("name");
  });

  test("by project", () => {
    press("grouped");
    expect(rows().filter((label) => /, \d+$/.test(label))).toEqual(["Pinned, 1", "deckhand, 1", "website, 1", "History, 4"]);
  });

  test("a folded section keeps what waits for the user", () => {
    click("Active, 2");
    expect(titles()).toEqual(["Payments", "Fix login"]);
  });

  test("the history is folded away, and a click in it resumes one", () => {
    expect(saved()).toEqual([]);
    click("History, 4");
    expect(saved()).toEqual(["Old work", "A question", "Older login work", "Lost"]);
    click(/^Resume Old work/);
    expect(lastSent()).toEqual({ type: "open_session", project_id: 1, pi_session_id: "old" });
    click(/^Resume Older login/); // by what its harness calls it, not by the core's record
    expect(lastSent()).toEqual({ type: "open_session", project_id: 2, pi_session_id: "claude-uuid" });
    const lost = named("Row").find((row) => /^Resume Lost/.test(last(row, "label")))!;
    expect(last(lost, "disabled")).toBe(true);
  });

  test("a row's own actions: pin, close, rename", async () => {
    press("pin-session-3");
    press("close-session-1");
    expect(sent).toEqual([{ type: "set_pinned", pi_session_id: "pi-3", pinned: false }, { type: "close_session", session: 1 }]);
    press("more-session-2");
    press("rename-session-2");
    expect([panel.name.value(), panel.name.focused]).toEqual(["Fix login", true]);
    panel.name.set_value("  Fix the login ");
    panel.name.submit();
    expect(lastSent()).toEqual({ type: "claude_rename", claude_session_id: "pi-2", title: "Fix the login" });
    expect(titles()).toHaveLength(3); // the field is a row again
  });

  test("a session's info is copied to the clipboard, by the core's name for it", async () => {
    press("more-session-1");
    press("info-session-1");
    await settled();
    expect(sent).toEqual([{ type: "session_info", project_id: 1, pi_session_id: "pi-1", to: "clipboard" }]);
    expect(toasts).toEqual(["Copied"]);
  });

  test("a branch is what the files on screen say, not what was asked for earlier", async () => {
    answers.list_worktrees = { ok: true, data: { loading: false, worktrees: [{ path: "/me/deckhand", branch: "main" }, { path: "/me/website", branch: "next" }] } };
    change((v) => ((v.sessions.open[0].cwd = "/me/deckhand"), (v.sessions.open[1].cwd = "/me/website")));
    panel.look(cx, views.workspaces.items[0]);
    await settled();
    expect(texts()).toEqual(expect.arrayContaining(["deckhand · main", "website · next"]));
    change((v) => (v.files.worktrees[0].branch = "feat/switched"));
    expect(texts()).toEqual(expect.arrayContaining(["deckhand · feat/switched", "website · next"]));
    expect(texts()).not.toContain("deckhand · main");
  });

  test("what the core refuses is said; what it asks about is not, for the window asks", async () => {
    answers.close_session = { ok: false, error: "it is busy" };
    press("close-session-1");
    await settled();
    expect(toasts).toEqual(["it is busy"]);
    answers.close_session = { ok: false, error: "confirm", needs_confirmation: { summary: "Close?" } };
    press("close-session-1");
    await settled();
    expect(toasts).toHaveLength(1);
  });

  test("with none, there is a way to start one, or to what is hidden, or out of the filters", () => {
    const empty = () => named("EmptyState").map((one) => one.args[0]);
    expect(empty()).toEqual([]);
    panel.search.set_value("no such thing");
    expect(empty()).toEqual(["No matching sessions"]);
    press("empty-clear");
    expect([panel.search.value(), empty(), lastSent()]).toEqual(["", [], { type: "set_filter", text: "", running: false, waiting: false, pinned: false }]);
    change((v) => (v.sessions.open = [session(1, { hidden: true })]));
    expect(empty()).toEqual(["Every session is hidden"]);
    press("empty-hidden");
    expect(lastSent()).toEqual({ type: "set_filter", show_hidden: true });
    change((v) => (v.sessions.open = []));
    expect(empty()).toEqual(["No open sessions"]);
    press("empty-new");
    expect(store.getState().ui.new_menu_open).toBe(true);
  });

  test("a change of something else does not draw it again", () => {
    const changes = () => watching.reduce((n, one) => n + one.changes, 0);
    const before = changes();
    change((v) => Object.assign(v, { usage: { today: 1 }, jobs: { unread: 2, items: [{ id: "nightly" }] }, tabs: { items: [] } }));
    change((v) => ((v.desk.right_width = 400), (v.sessions.count = 3), (v.workspaces.dock_recipes = [])));
    setUi({ palette_open: true });
    expect(changes()).toBe(before);
    change((v) => (v.sessions.open[0].title = "Renamed"));
    expect(changes()).toBe(before + 1);
  });
});

describe("the sidebar's projects", () => {
  const PROJECTS = ["Checkout", "deckhand", "website"];
  const projects = () => rows().filter((label) => [...PROJECTS, "secret"].includes(label));
  beforeEach(() => {
    show(Sidebar);
    last(named("SegmentedControl", "tab")[0], "on_select")(1, cx);
  });

  test("the switcher shows them, and goes back with the core's own tab", () => {
    expect([store.getState().ui.sidebar_tab, last(named("SegmentedControl", "tab")[0], "index")]).toEqual(["projects", 1]);
    expect(projects()).toEqual(PROJECTS);
    change((v) => (v.desk.left_tab = "all_jobs"));
    last(named("SegmentedControl", "tab")[0], "on_select")(0, cx);
    expect(lastSent()).toEqual({ type: "set_left_tab", tab: "sessions", keep_layout: true });
    expect(last(named("SegmentedControl", "tab")[0], "index")).toBe(0);
  });

  test("a tab of the core's that is about a project shows them too", () => {
    setUi({ sidebar_tab: null });
    expect(last(named("SegmentedControl", "tab")[0], "index")).toBe(0);
    change((v) => (v.desk.left_tab = "project_settings"));
    expect(last(named("SegmentedControl", "tab")[0], "index")).toBe(1);
  });

  test("a click selects one, which is marked, and asks for its checkouts until git is done", async () => {
    let asked = 0;
    Object.defineProperty(answers, "list_worktrees", { get: () => ({ ok: true, data: { loading: ++asked < 3, worktrees: [{ path: "/me/website", branch: "next", dirty: 1 }] } }) });
    click("website");
    await settled();
    expect(sent.map(({ type }) => type)).toEqual(["select_project", ...Array(3).fill("list_worktrees")]);
    expect(sent[0]).toEqual({ type: "select_project", project_id: 2 });
    change((v) => (v.workspaces.selected = 2));
    const chosen = named("Row").filter((row) => last(row, "selected") === true).map((row) => last(row, "label"));
    expect(chosen).toEqual(["website"]);
    expect(texts()).toContain("next · 1 changed");
  });

  test("each has its branch and what is not pushed; its checkouts and sessions are under it", async () => {
    expect(texts()).toContain("main · 3 changed · ↑2 ↓1");
    press("expand-project-1");
    expect(rows()).toContain("Browse feat/x");
    expect(rows()).toContain("Session 1, pi, Running");
    click("Browse feat/x");
    expect(lastSent()).toEqual({ type: "files_set_root", path: "/me/wt/x", base: "/me/deckhand" });
    expect(store.getState().ui).toMatchObject({ ide_open: true, ide_tab: "explorer" });
    press("clean-1-/me/wt/x");
    press("work-1-/me/wt/x");
    await settled();
    expect(sent).toContainEqual({ type: "worktree_cleanup", path: "/me/wt/x" });
    expect(sent).toContainEqual({ type: "worktree_session", project_id: 1, path: "/me/wt/x" });
  });

  test("two projects of one repository have the same checkouts, and buttons of their own", async () => {
    change((v) => v.files.worktrees.push({ path: "/me/website", branch: "site" }));
    press("expand-project-1");
    press("expand-project-2");
    const ids = draw().filter((one) => one.component === "IconButton").map((one) => one.args[0]);
    expect(ids.filter((id) => /^(clean|work)-.*x$/.test(id)).sort()).toEqual(["clean-1-/me/wt/x", "clean-2-/me/wt/x", "work-1-/me/wt/x", "work-2-/me/wt/x"]);
    expect(ids.filter((id, i) => ids.indexOf(id) !== i)).toEqual([]);
    press("work-2-/me/wt/x");
    expect(lastSent()).toEqual({ type: "worktree_session", project_id: 2, path: "/me/wt/x" });
    await settled();
  });

  test("the search and the order, and the hidden ones", () => {
    panel.search.set_value("web");
    expect(projects()).toEqual(["website"]);
    panel.search.set_value("no such thing");
    expect(named("EmptyState").map((one) => one.args[0])).toEqual(["No matching projects"]);
    press("empty-clear");
    change((v) => (v.workspaces.sort = "created"));
    expect(projects()).toEqual(["Checkout", "website", "deckhand"]);
    change((v) => (v.sessions.show_hidden = true));
    expect(projects()).toContain("secret");
  });

  test("pin, new session, remove, and forgetting what is gone", async () => {
    press("pin-project-1");
    expect(lastSent()).toEqual({ type: "set_pinned", project_id: 1, pinned: true });
    press("new-project-2");
    await settled();
    expect([lastSent(), store.getState().ui.new_menu_open]).toEqual([{ type: "select_project", project_id: 2 }, true]);
    press("more-project-2");
    press("hide-project-2");
    expect(lastSent()).toEqual({ type: "set_hidden", project_id: 2, hidden: true });
    expect(button("forget-missing")).toBeUndefined();
    change((v) => ((v.workspaces.can_forget_missing = true), (v.workspaces.items[1].missing = true)));
    expect(pills()).toContainEqual(["danger", "Missing"]);
    press("forget-missing");
    expect(lastSent()).toEqual({ type: "projects_forget_missing" });
  });

  test("adding one, by its path; one that is refused stays to be put right", async () => {
    press("add-project");
    answers.add_project = { ok: false, error: "no such folder" };
    panel.path.set_value(" /me/new ");
    press("add-path");
    await settled();
    expect([lastSent(), toasts, panel.adding, panel.path.value()]).toEqual([{ type: "add_project", cwd: "/me/new" }, ["no such folder"], true, " /me/new "]);
    answers = {};
    panel.path.submit();
    await settled();
    expect([panel.adding, panel.path.value()]).toEqual([false, ""]);
  });

  test("a dock's project says so, and opens the docks", () => {
    press("dock-project-3");
    expect(store.getState().ui.dry_dock_open).toBe(true);
    expect(button("dock-project-1")).toBeUndefined();
    setUi({ dry_dock_open: false });
    click("Dry Docks");
    expect(store.getState().ui.dry_dock_open).toBe(true);
  });

  test("a machine can be chosen when there are others, and is let go with them", () => {
    expect(named("Select", panel.machineChoice)).toEqual([]);
    change((v) => {
      Object.assign(v.workspaces, { machines_enabled: true, machines: [{ no: 7, name: "box", status: "offline", label: "Offline", action: "Connect" }] });
      v.workspaces.items.push({ id: 70, name: "remote", label: "remote", cwd: "/srv/remote", listed: true, machine: 7 });
    });
    expect(panel.machineChoice.options.map(({ label }: any) => label)).toEqual(["All machines", "studio", "box (Offline)"]);
    last(named("Select", panel.machineChoice)[0], "on_change")("7", cx);
    expect(rows()).toContain("remote");
    expect(projects()).toEqual([]);
    press("machine-act");
    expect(lastSent()).toEqual({ type: "machine_connect", no: 7 });
    change((v) => (v.workspaces.machines = []));
    expect(projects()).toEqual(PROJECTS);
  });
});

test("the header and the footer: a new session, the pages and what is unread in them", () => {
  show(Sidebar);
  press("new");
  expect(store.getState().ui.new_menu_open).toBe(true);
  press("next-needing");
  expect(lastSent()).toEqual({ type: "next_needing_you" });
  expect(["99+", "2", "4"].filter((n) => named("Badge", n).length === 0)).toEqual([]);
  press("page-home");
  press("page-atlas");
  press("page-jobs");
  press("page-settings");
  press("page-notifications");
  expect(sent.slice(1)).toEqual([{ type: "show_no_session" }, { type: "set_home", open: true }, { type: "set_left_tab", tab: "all_jobs", keep_layout: true }]);
  expect(ran).toEqual(["settings", "notifications"]);
  change((v) => Object.assign(v, { atlas: { unread: 0 }, jobs: {}, notifications: {} }));
  expect(["99+", "2", "4"].filter((n) => named("Badge", n).length > 0)).toEqual([]);
});

test("ago, in the one unit that says it", () => {
  expect([0, 30, 90, 7200, 200000].map((s) => model.ago(s && 1e6 - s, 1e6))).toEqual(["", "now", "1m", "2h", "2d"]);
});

// ---- the docks ----

describe("the Dry Docks", () => {
  const sheet = () => named("FormSheet")[0];
  const open = () => setUi({ dry_dock_open: true });
  /** The runtime says that it closed once it did. */
  const closed = () => {
    panel.sheet.shown = false;
    closing(false, cx);
  };
  /** The answer to whether a draft is left. */
  const question = () => named("ConfirmModal")[0];
  const discard = () => {
    question().args[0].commit();
    last(question(), "on_confirm")(cx);
  };
  const changes = () => watching.reduce((n, one) => n + one.changes, 0);
  let closing: any;
  beforeEach(() => {
    show(DryDocks);
    open();
    closing = last(sheet(), "on_close");
  });

  test("closed, nothing is drawn; the flag opens and closes it, and closing takes the flag back", () => {
    expect(panel.sheet.is_open()).toBe(true);
    closed();
    expect(store.getState().ui.dry_dock_open).toBe(false);
    expect(draw().map(({ component, calls }) => [component, calls])).toEqual([["Stack", []]]);
    open();
    expect(sheet()).toBeDefined();
    setUi({ dry_dock_open: false });
    expect(panel.sheet.is_open()).toBe(false);
  });

  test("closed, no change of the core's draws it: before it was open, and after", () => {
    const EDITS: ((v: any) => void)[] = [
      (v) => v.workspaces.items.push({ id: 6, name: "new", cwd: "/me/new", listed: true, machine: 0 }),
      (v) => v.workspaces.docks.push({ id: "new", name: "New", project: 0, resources: [] }),
      (v) => (v.workspaces.dock_recipes = []),
      (v) => (v.workspaces.allowed = { add_project: false }),
      (v) => (v.sessions.open[0].title = "Renamed"),
    ];
    const still = () => {
      for (const edit of EDITS) {
        const [before, said] = [changes(), watching.map((one) => one.select(store.getState()))];
        change(edit);
        const now = watching.map((one) => one.select(store.getState()));
        expect([now.length, now.every((value, i) => value === said[i]), changes()]).toEqual([said.length, true, before]);
      }
    };
    closed();
    still();
    views = VIEWS();
    change(() => {});
    setUi({ dry_dock_open: null });
    show(DryDocks);
    still();
  });

  test("open, a change of the docks draws it once, and so does each of the others", () => {
    for (const edit of [(v: any) => v.workspaces.docks.pop(), (v: any) => v.workspaces.items.pop(), (v: any) => (v.workspaces.dock_recipes = []), (v: any) => (v.workspaces.allowed = { add_project: false })]) {
      const before = changes();
      change(edit);
      expect(changes()).toBe(before + 1);
    }
  });

  test("one with a draft stays when it is not wanted any more, with all that is in it", () => {
    press("use-full");
    setUi({ dry_dock_open: false });
    expect([panel.sheet.is_open(), panel.sheet.asks]).toEqual([true, true]);
    expect(rows()).toContain("Checkout, 2 folders");
    expect(button("use-full")).toBeDefined();
  });

  test("the core's own action opens it, and closing tells the core", () => {
    closed();
    change((v) => (v.navigation.focus_widget = "dry_dock"));
    expect(panel.sheet.is_open()).toBe(true);
    closed();
    expect(lastSent()).toEqual({ type: "set_focus", widget: "" });
  });

  test("each dock says what it is up to, and what is in it", () => {
    expect(rows()).toContain("Checkout, 2 folders");
    expect(pills()).toEqual([["accent", "Unread"], ["neutral", "Not open"]]);
    click("Checkout, 2 folders");
    expect(texts()).toEqual(expect.arrayContaining(["app/", "feature/pay", "It is live.", "/me/docs", "Payments"]));
  });

  test("its actions: open, stop, changes, discard", async () => {
    press("open-checkout");
    await settled();
    expect(sent).toEqual([{ type: "select_project", project_id: 3 }, { type: "focus_session", session: 3 }]);
    expect(panel.sheet.is_open()).toBe(false);

    panel.sheet.open();
    press("open-idle"); // no project yet, and so no session
    await settled();
    expect([lastSent(), store.getState().ui.new_menu_open]).toEqual([{ type: "add_project", folder_id: "idle" }, true]);

    panel.sheet.open();
    click("Checkout, 2 folders");
    press("stop-checkout-3");
    expect(lastSent()).toEqual({ type: "close_session", session: 3 });
    press("remove-checkout-docs");
    expect(lastSent()).toEqual({ type: "dry_dock_remove_resource", dock_id: "checkout", alias: "docs" });
    expect(button("changes-checkout-docs")).toBeUndefined(); // a copy has no history to compare with
    press("changes-checkout-app");
    expect(sent).toContainEqual({ type: "changes_open", session: 3, path: "/docks/checkout/app" });
  });

  test.each([
    ["open-checkout", [{ type: "select_project", project_id: 3 }, { type: "focus_session", session: 3 }], undefined],
    ["open-idle", [{ type: "add_project", folder_id: "idle" }], true],
    ["changes-checkout-app", [{ type: "changes_open", session: 3, path: "/docks/checkout/app" }, { type: "focus_session", session: 3 }], undefined],
  ])("with a draft, %s does nothing until the draft is let go", async (id, expected, menu) => {
    click("Checkout, 2 folders");
    press("use-full");
    press(id);
    await settled();
    expect([sent, store.getState().ui.new_menu_open, panel.sheet.is_open(), question().args[0].is_open()]).toEqual([[], undefined, true, true]);

    question().args[0].close(); // "Keep editing"
    await settled();
    expect([sent, panel.sheet.is_open(), panel.name.value()]).toEqual([[], true, "Full stack"]);
    closed(); // and left later by Escape: what was not gone to then is not gone to now
    await settled();
    expect([sent, store.getState().ui.new_menu_open]).toEqual([[], undefined]);

    open();
    click("Checkout, 2 folders");
    press("use-full");
    press(id);
    discard();
    await settled();
    expect([sent, store.getState().ui.new_menu_open, panel.sheet.is_open()]).toEqual([expected, menu, false]);
  });

  test("a folder is added to one that is there", async () => {
    click("Checkout, 2 folders");
    press("add-checkout");
    expect(last(button("add-folder-checkout"), "disabled")).toBe(true);
    panel.adding.alias.set_value("APP");
    panel.adding.source.set_value("/me/other");
    expect(texts()).toContain("There is a folder APP already.");
    panel.adding.alias.set_value("other");
    press("add-folder-checkout");
    await settled();
    expect(lastSent()).toEqual({ type: "dry_dock_add_resource", dock_id: "checkout", alias: "other", method: "clone", source_path: "/me/other" });
    expect(panel.adding).toBeNull();
  });

  /** Fills in one more folder of the dock Checkout, and sends it. */
  const add = (alias: string, method = "clone") => {
    press("add-checkout");
    const draft = panel.adding;
    draft.method = method;
    draft.alias.set_value(alias);
    draft.source.set_value(`/me/${alias}`);
    press("add-folder-checkout");
    return draft;
  };
  const arrives = (alias: string, dock = 0) => change((v) => v.workspaces.docks[dock].resources.push({ alias, method: "symlink", source: `/me/${alias}` }));

  test("a live folder is asked about, and its draft ends when it is there", async () => {
    click("Checkout, 2 folders");
    answers.dry_dock_add_resource = { ok: false, needs_confirmation: { summary: "It is live" } };
    const draft = add("live", "symlink");
    await settled();
    arrives("another"); // not that one
    arrives("live", 1); // nor there
    expect([panel.adding === draft, panel.sheet.dirty, toasts]).toEqual([true, true, []]);
    arrives("live");
    expect([panel.adding, panel.sheet.dirty, draft.alias.released]).toEqual([null, false, true]);
    expect(texts()).not.toContain("There is a folder live already.");
  });

  test("a folder that is there ends its own draft only", async () => {
    click("Checkout, 2 folders");
    answers.dry_dock_add_resource = { ok: false, needs_confirmation: { summary: "It is live" } };
    add("live", "symlink");
    await settled();
    last(button(`drop-${panel.adding.id}`), "on_click")({}, cx);
    press("add-checkout");
    const other = panel.adding;
    other.alias.set_value("live");
    arrives("live");
    expect([panel.adding === other, other.alias.released]).toEqual([true, false]);

    // it was sent, and is another folder by the time that is there
    other.alias.set_value("next");
    other.source.set_value("/me/next");
    press("add-folder-checkout");
    await settled();
    other.alias.set_value("later");
    arrives("next");
    expect([panel.adding === other, other.alias.value(), panel.sheet.dirty]).toEqual([true, "later", true]);

    // the core refused it, and somebody else added one of that name
    answers.dry_dock_add_resource = { ok: false, error: "no such folder" };
    press("add-folder-checkout");
    await settled();
    arrives("later");
    expect(panel.adding === other).toBe(true);
  });

  test("a late answer about one folder leaves the draft of another alone", async () => {
    change((v) => (v.workspaces.docks[1].resources = [{ alias: "app", method: "copy", source: "/me/app" }]));
    click("Checkout, 2 folders");
    const first = add("first");
    click("Idle, 1 folder"); // before the core answered
    press("add-idle");
    const second = panel.adding;
    second.alias.set_value("second");
    second.source.set_value("/me/second");
    await settled();
    expect(sent.map(({ type, alias }) => [type, alias])).toEqual([["dry_dock_add_resource", "first"]]);
    expect([first.alias.released, panel.adding === second, second.alias.released, second.source.value(), panel.sheet.dirty]).toEqual([true, true, false, "/me/second", true]);
  });

  test("a new one is made of a name and folders, and only then", async () => {
    const disabled = () => last(sheet(), "submit_disabled");
    expect(disabled()).toBe(true);
    panel.name.set_value("Search ");
    expect([disabled(), texts().includes("Add at least one folder.")]).toEqual([true, true]);
    click("Add website");
    expect(rows()).not.toContain("Add website"); // it is in there
    press("other-folder");
    expect(disabled()).toBe(true);
    panel.folders[1].alias.set_value("notes");
    panel.folders[1].source.set_value("/me/notes");
    last(named("SegmentedControl", `method-${panel.folders[1].id}`)[0], "on_select")(3, cx);
    panel.folders[0].branch.set_value("feature/search");
    expect([disabled(), panel.sheet.dirty]).toEqual([false, true]);
    last(sheet(), "on_submit")(cx);
    expect(last(sheet(), "submitting")).toBe(true);
    last(sheet(), "on_submit")(cx); // twice is once
    await settled();
    expect(sent.filter(({ type }) => type === "dry_dock_create")).toEqual([
      { type: "dry_dock_create", name: "Search", open: true, resources: [{ alias: "website", method: "clone", source_path: "/me/website", branch: "feature/search" }, { alias: "notes", method: "symlink", source_path: "/me/notes" }] },
    ]);
    expect(panel.sheet.is_open()).toBe(false);
  });

  test("a template fills the form, and is kept and deleted", async () => {
    press("use-full");
    expect([panel.name.value(), ...panel.folders.map((one: any) => one.alias.value())]).toEqual(["Full stack", "app", "api"]);
    press("save-template");
    expect(lastSent()).toMatchObject({ type: "dry_dock_recipe_save", name: "Full stack", description: "App and API", resources: [{ alias: "app", method: "clone", source_path: "/me/app", branch: "main" }, { alias: "api", method: "copy", source_path: "/me/api" }] });
    last(sheet(), "on_submit")(cx);
    expect(lastSent()).toMatchObject({ type: "dry_dock_create", recipe_id: "full" });
    press("forget-full");
    expect(lastSent()).toEqual({ type: "dry_dock_recipe_delete", id: "full" });
    await settled();
  });

  test("a template that is gone is not what the new dock is from, whoever deleted it", async () => {
    const created = () => {
      last(sheet(), "on_submit")(cx);
      return sent.findLast(({ type }) => type === "dry_dock_create");
    };
    answers.dry_dock_create = { ok: false, error: "no" };
    press("use-full");
    answers.dry_dock_recipe_delete = { ok: false, error: "it is busy" };
    press("forget-full");
    await settled();
    expect(panel.recipe).toBe("full");
    answers.dry_dock_recipe_delete = { ok: true };
    press("forget-full");
    await settled();
    expect([panel.recipe, panel.name.value(), panel.folders.length]).toEqual([null, "Full stack", 2]); // the draft stays
    expect(created()).not.toHaveProperty("recipe_id");
    await settled();

    press("use-full");
    expect(created()).toHaveProperty("recipe_id", "full");
    await settled();
    change((v) => (v.workspaces.dock_recipes = [])); // by the CLI
    expect(created()).not.toHaveProperty("recipe_id");
    await settled();
  });

  test("one the core refuses keeps its draft; one it asks about ends when it is there", async () => {
    press("use-full");
    answers.dry_dock_create = { ok: false, error: "no such folder" };
    last(sheet(), "on_submit")(cx);
    await settled();
    expect([panel.sheet.is_open(), panel.name.value(), toasts, last(sheet(), "submitting")]).toEqual([true, "Full stack", ["no such folder"], false]);

    answers.dry_dock_create = { ok: false, needs_confirmation: { summary: "It is live" } };
    last(sheet(), "on_submit")(cx);
    await settled();
    expect([panel.sheet.is_open(), toasts.length]).toEqual([true, 1]);
    change((v) => v.workspaces.docks.push({ id: "full-stack", name: "Full stack", project: 0, resources: [] }));
    await settled();
    expect([panel.sheet.is_open(), toasts.at(-1)]).toEqual([false, "Full stack is ready"]);
  });

  test("closing lets go of the draft and its fields", () => {
    press("use-full");
    const fields = panel.folders.flatMap((one: any) => [one.alias, one.source, one.branch]);
    closed();
    expect(fields.every((state: any) => state.released)).toBe(true);
    expect([panel.folders, panel.name.value(), panel.recipe]).toEqual([[], "", null]);
  });

  test("with none, it says so", () => {
    change((v) => (v.workspaces.docks = []));
    expect(named("EmptyState").map((one) => one.args[0])).toEqual(["No Dry Docks yet"]);
  });

  test("a folder's rules are the core's", () => {
    const fine = { alias: "app", method: "clone", source: "/me/app", branch: "feature/x" };
    expect(form.folderProblem(fine, [])).toBe("");
    for (const wrong of [
      { alias: "" }, { alias: "a b" }, { alias: "a/b" }, { alias: ".git" }, { alias: "-x" }, { alias: "a..b" }, { alias: "a".repeat(65) }, { alias: "App" }, { source: "me/app" }, { source: "" },
      { branch: "a b" }, { branch: "-x" }, { branch: "/x" }, { branch: "x/" }, { branch: "x.lock" }, { branch: "a..b" }, { branch: "a@{b" }, { branch: "a~1" },
    ]) expect([wrong, form.folderProblem({ ...fine, ...wrong }, wrong.alias === "App" ? ["app"] : []) !== ""]).toEqual([wrong, true]);
    expect(form.folderProblem({ ...fine, method: "copy", branch: "a b" }, [])).toBe(""); // it has none
    for (const name of ["my app", "../x", "...", "é", "a..b"]) expect([name, form.folderProblem({ ...fine, alias: form.aliasOf(name) }, [])]).toEqual([name, ""]);
    for (const name of ["", "a/b", "<b>", "x".repeat(121)]) expect(form.setupProblems(name, [fine]).hint).not.toBe("");
    expect(form.setupProblems("Fine", [fine])).toEqual({ hint: "", problems: [""] });
  });
});

// ---- the status bar ----

describe("the status bar", () => {
  beforeEach(() => void show(StatusBar));

  test("says how the core is, in each of its states", () => {
    expect(pills()).toEqual([["accent", "Connecting"]]);
    for (const [state, tone, word] of [
      ["connected", "success", "Connected"], ["reconnecting", "warning", "Reconnecting"], ["disconnected", "danger", "Disconnected"], ["viewed_elsewhere", "info", "Viewed elsewhere"], ["new_one", "neutral", "New_one"],
    ]) {
      setUi({ core: { state, detail: "why" } });
      expect(pills()).toEqual([[tone, word]]);
      expect(named("Tooltip")[0].args[0]).toContain("why");
    }
    expect(Object.keys(CORE)).toEqual(expect.arrayContaining(["connected", "reconnecting", "disconnected", "viewed_elsewhere"]));
  });

  test("says where the window is, with lines between", () => {
    expect(texts()).toEqual(["studio", "deckhand", "main", "3 changed · ↑2 ↓1"]);
    expect(named("Divider").every((one) => one.calls.some(({ name }) => name === "vertical"))).toBe(true);
    change((v) => ((v.desk.machine = 7), (v.workspaces.machines = [{ no: 7, name: "box", status: "online" }])));
    expect(texts()).toEqual(["box", "deckhand"]); // the branch is of this machine's files
  });

  test("a lost session holder is said, with the way back", () => {
    expect(button("holder-recover")).toBeUndefined();
    change((v) => (v.desk.holder_lost = true));
    expect(pills()).toContainEqual(["warning", "Session holder lost"]);
    press("holder-recover");
    expect(lastSent()).toEqual({ type: "holder_recover" });
  });

  test("the columns are switched, and each switch says whether it is on", () => {
    const on = () => ["left", "ide", "right"].map((id) => last(button(`toggle-${id}`), "selected"));
    expect(on()).toEqual([true, false, false]);
    for (const id of ["left", "ide", "right"]) press(`toggle-${id}`);
    expect([ran, store.getState().ui.ide_open]).toEqual([["toggle_left", "toggle_right"], true]);
    change((v) => Object.assign(v.desk, { left_open: false, right_open: true }));
    expect(on()).toEqual([false, true, true]);
    press("toggle-ide");
    expect(on()).toEqual([false, false, true]);
  });

  test("the counts are there while something is unread", () => {
    const counts = () => ["atlas", "jobs", "notifications"].map((id) => button(`unread-${id}`)).filter(Boolean).map((one) => last(one, "label"));
    expect(counts()).toEqual(["99+", "2", "4"]);
    for (const id of ["atlas", "jobs", "notifications"]) press(`unread-${id}`);
    expect(ran).toEqual(["ask_agent", "atlas_tab_jobs", "notifications"]);
    change((v) => Object.assign(v, { atlas: { unread: 0 }, jobs: {}, notifications: {} }));
    expect(counts()).toEqual([]);
  });

  test("the theme, the palette and the kit", () => {
    expect(named("Badge").map((one) => one.args[0])).toEqual(["Warm · Dark"]);
    expect(named("Kbd").map((one) => one.args[0])).toEqual([JSON.parse(read("keys.json")).palette ?? "cmd-k"]);
    press("palette");
    press("kit");
    expect(store.getState().ui).toMatchObject({ palette_open: true, kit_gallery: true });
    expect(last(button("kit"), "selected")).toBe(true);
    press("kit");
    expect(store.getState().ui.kit_gallery).toBe(false);
  });
});
