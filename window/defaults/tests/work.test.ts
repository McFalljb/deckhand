// The work area against a `deckhand-ui` that writes down what it is told, on the window's real store.
// Every command it sends is checked against the core's own list (types/deckhand.d.ts). The real
// runtime loads the panel in `cargo test -p deckhand-shell` and `deckhand check`.

import { afterEach, beforeEach, describe, expect, mock, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { createDeckhandStore } from "../lib/store.js";

const ROOT = new URL("..", import.meta.url).pathname;
const PANEL = `${ROOT}panels/work`;
const DECLARED = readFileSync(`${ROOT}types/deckhand-ui.d.ts`, "utf8");
const HOST = readFileSync(`${ROOT}types/deckhand.d.ts`, "utf8");
const COMPONENTS = [...DECLARED.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);
const STATES = [...DECLARED.matchAll(/export const (\w+State): \{ \(/g)].map(([, name]) => name);

type Call = { name: string; args: any[] };
type Drawn = { component: string; args: any[]; calls: Call[] };

/** A component's own handlers, which may not give a promise back: the runtime says that the panel failed. */
const ANSWERED = new Set(["on_submit", "on_close", "on_select", "on_change", "on_run"]);
const answered = (name: string, handler: any) => (...given: any[]) => {
  const said = handler(...given);
  if (typeof said === "object" && said !== null) wrong.push(`${name} gave back ${said}`);
  return said;
};

/** An element: every method is written down and gives it back; `when` runs its branch, as the real one. */
function element(component: string, args: any[]): any {
  const drawn: Drawn = { component, args, calls: [] };
  const self: any = new Proxy({}, {
    get: (_, name) =>
      name === "drawn" ? drawn : (...given: any[]) => {
        given = given.map((one) => (component !== "div" && ANSWERED.has(String(name)) ? answered(`${component}.${String(name)}`, one) : one));
        drawn.calls.push({ name: String(name), args: given });
        if (name === "when" && given[0]) given[1](self);
        if (name === "on_close") args[0].closed = given[0];
        return self;
      },
  });
  return self;
}

/** A state; an overlay's tells the form that was drawn with it when it closes, as the real one. */
function state(kind: string, args: any[]) {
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
    open: () => void (self.shown = true),
    is_open: () => self.shown,
    set_dirty: (dirty: boolean) => void (self.dirty = dirty),
    close: () => void shut(false),
    commit: () => shut(true),
    release: () => !(self.shown = false),
  };
  return self;
}

// ---- the host ----

let store: ReturnType<typeof createDeckhandStore>;
let watching: { selector: any; equality: any; value: any }[];
/** How often a change of the store would have drawn the panel again. */
let refreshed: number;
let sent: any[];
/** What was wrong with any of it, by the core's list: nothing, after every test. */
let wrong: string[];
let ran: string[];
let toasted: any[][];
/** What the core says to a command, by its type; `ok` to the others. */
let answers: Record<string, any>;
let pending: Promise<unknown>[];

const cx: any = { notify() {}, spawn: (task: (cx: any) => Promise<unknown>) => void pending.push(task(cx)) };
const setUi = (partial: any) => store.setState((s: any) => ({ ui: { ...s.ui, ...partial } }));

/** As src/js/deckhand.js of the shell has it: asks each selector, then its equality, and refreshes. */
function tell() {
  for (const one of watching) {
    const next = one.selector(store.getState());
    if (one.equality(one.value, next)) continue;
    one.value = next;
    refreshed++;
  }
}

const made = (names: string[], make: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => make(name, args) }]));
// another test's mock of the same module may stand, and a mock on top of it cannot add an export
for (const name of ["gpui-kit", "deckhand-ui", "deckhand"]) delete require.cache[name];
mock.module("gpui-kit", () => ({ View: class {}, div: () => element("div", []) }));
mock.module("deckhand-ui", () => ({ ...made(COMPONENTS, element), ...made(STATES, state) }));
mock.module("deckhand", () => ({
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
}));

const { default: Work } = (await import("../panels/work/main.js")) as any;
const { iconOf, inIde, panesOf, statusOf, surfaceKindOf } = (await import("../panels/work/model.js")) as any;
const { targetsOf } = (await import("../panels/work/handoff.js")) as any;

// ---- the core's lists ----

const COMMANDS = new Map([...HOST.matchAll(/^    "([\w.]+)": \{(.*)\};$/gm)].map(([, type, fields]) => [type, [...fields.matchAll(/"(\w+)"(\??):/g)].map(([, name, optional]) => ({ name, optional: optional === "?" }))]));
const ACTIONS = new Set([...HOST.slice(HOST.indexOf("type ActionId")).split(";")[0].matchAll(/"(\w+)"/g)].map(([, id]) => id));
/** What the core's parser takes and its list does not say (`harness_ct`, src/core/claude.odin). */
const UNLISTED: Record<string, string[]> = { new_claude_tab: ["harness"] };

/** What is wrong with a command, by the core's list. */
function faults({ type, ...given }: any): string[] {
  const fields = COMMANDS.get(type);
  if (!fields) return [`no command ${type}`];
  const known = [...fields.map(({ name }) => name), ...(UNLISTED[type] ?? [])];
  return [
    ...fields.filter(({ name, optional }) => !optional && given[name] === undefined).map(({ name }) => `${type} without ${name}`),
    ...Object.keys(given).filter((name) => !known.includes(name) || given[name] === undefined).map((name) => `${type} with ${name}: ${given[name]}`),
  ];
}

// ---- what is on screen ----

const tab = (id: number, kind: string, title: string, more = {}) => ({ id, session: 7, kind, title, set: "session", pane: 1, status: "running", harness: "", agent: "idle", ...more });
const SESSION = { id: 7, title: "Fix the release", agent: "claude", harness: "codex", project: 2, pi_session_id: "abc", pinned: false, working: true, active_tab: 70, cwd: "/w/deckhand", machine: 0 };
const TABS = [
  tab(70, "claude", "Fix the release", { harness: "codex", agent: "working" }),
  tab(71, "shell", "zsh"),
  tab(72, "browser", "localhost", { pane: 2 }),
  tab(73, "markdown", "PLAN.md", { pane: 3 }),
  tab(80, "editor", "main.odin", { set: "ide", pane: 5 }),
  tab(81, "editor", "logo.png", { set: "ide", pane: 5 }),
  tab(90, "shell", "another session's", { session: 8 }),
];
const IDE = { active: 80, focused: 5, zoomed: 0, panes: [{ id: 5, active: 80 }], layout: { pane: 5 } };
const ONE = { session: 7, active: 70, focused: 1, zoomed: 0, panes: [{ id: 1, active: 70 }], layout: { pane: 1 }, ide: IDE };
const SPLIT = {
  ...ONE,
  panes: [{ id: 1, active: 70 }, { id: 2, active: 72 }, { id: 3, active: 73 }],
  layout: { split: 50, dir: "right", per_mille: 600, per_100k: 60_000, a: { pane: 1 }, b: { split: 51, dir: "down", per_mille: 300, per_100k: 30_000, a: { pane: 2 }, b: { pane: 3 } } },
};

const put = (partial: any) => store.setState(partial);
const putPanes = (tree: any) => put({ panes: { sessions: [tree] } });
const putSession = (more: any) => put({ sessions: { open: [{ ...SESSION, ...more }] } });
const putTab = (id: number, more: any) => put((s: any) => ({ tabs: { ...s.tabs, items: s.tabs.items.map((one: any) => (one.id === id ? { ...one, ...more } : one)) } }));
const showSet = (left_tab: string) => put((s: any) => ({ desk: { ...s.desk, left_tab } }));

let work: any;
function start(partial: any = {}) {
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

function all(root: any): Drawn[] {
  const inside = (value: any): Drawn[] => (Array.isArray(value) ? value.flatMap(inside) : value?.drawn ? all(value) : []);
  return [root.drawn, ...inside(root.drawn.args), ...root.drawn.calls.flatMap((call: Call) => inside(call.args))];
}
const draw = () => all(work.render(cx));
const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
const last = (one: Drawn, method: string) => one.calls.findLast((call) => call.name === method)?.args[0];
const button = (id: string) => [...named("Button", id), ...named("IconButton", id)][0];
const has = (id: string) => button(id) !== undefined;
const box = (id: string) => named("div").find((one) => last(one, "id") === id)!;
const label = (title: string) => named("Row").find((one) => String(last(one, "label") ?? "").split(", ")[0] === title)!;

/** Everything a press started, and what that started. */
async function settle() {
  await new Promise((done) => setTimeout(done, 0));
  while (pending.length) await pending.shift();
}
async function press(id: string) {
  expect([id, last(button(id), "disabled") ?? false]).toEqual([id, false]);
  last(button(id), "on_click")({ click_count: 1 }, cx);
  await settle();
}
async function submit(form: string, title: string) {
  const one = draw().find((it) => it.component === form && it.args[1] === title)!;
  expect(last(one, "submit_disabled") ?? false).toBe(false);
  last(one, "on_submit")(cx);
  await settle();
}
/** What was sent since the last look. */
const took = () => sent.splice(0);

beforeEach(() => {
  [sent, wrong, ran, toasted, pending, answers] = [[], [], [], [], [], {}];
  start();
});

afterEach(() => {
  expect(wrong).toEqual([]);
  expect(ran.filter((id) => !ACTIONS.has(id))).toEqual([]);
});

describe("the panel's files", () => {
  test("the manifest names the work slot, which the layout has", () => {
    expect(JSON.parse(readFileSync(`${PANEL}/panel.json`, "utf8"))).toEqual({ slot: "work", order: 0 });
    expect(readFileSync(`${ROOT}layouts/main.json`, "utf8")).toContain('"work"');
  });

  test("every script keeps to the kit, with no exception", () => {
    const files = readdirSync(PANEL).filter((file) => file.endsWith(".js"));
    expect(files).toContain("main.js");
    for (const file of files) {
      const source = readFileSync(`${PANEL}/${file}`, "utf8");
      expect(lint(source, file)).toEqual([]);
      expect(source).not.toContain("kit-lint-allow");
    }
  });

  test("the check of the commands finds what is wrong with one", () => {
    expect(COMMANDS.size).toBeGreaterThan(200);
    expect(ACTIONS.size).toBeGreaterThan(50);
    expect(faults({ type: "close_tab", tab_id: 1 })).toEqual([]);
    expect(faults({ type: "no_such" })).toEqual(["no command no_such"]);
    expect(faults({ type: "close_tab", tab: 1 })).toEqual(["close_tab without tab_id", "close_tab with tab: 1"]);
  });
});

describe("what a tab shows", () => {
  test("every kind of tab has its surface", () => {
    const kinds: [string, string, string | null][] = [
      ["pi", "x", "terminal"], ["claude", "x", "terminal"], ["shell", "x", "terminal"],
      ["editor", "main.odin", "editor"], ["editor", "main.odin ↔ HEAD", "diff"], ["editor", "logo.png ↔ disk", "diff"],
      ["changes", "Changes", "diff"], ["markdown", "PLAN.md", "markdown"], ["browser", "x", "browser"], ["app", "x", "app"], ["atlas_view", "x", null],
    ];
    for (const [kind, title, surface] of kinds) expect([kind, title, surfaceKindOf({ kind, title })]).toEqual([kind, title, surface]);
    // `is_image`, which decides what the window opens in the place that the panel names
    const [, taken] = readFileSync(`${ROOT}../src/surfaces.rs`, "utf8").match(/fn is_image[\s\S]*?matches!\((.*)\)/)!;
    const images = [...taken.matchAll(/"(\w+)"/g)].map(([, ext]) => ext);
    expect(images).toEqual(expect.arrayContaining(["png", "svg", "ico", "avif", "tif", "tiff"]));
    for (const ext of images) for (const title of [`logo.${ext}`, `Logo.${ext.toUpperCase()}`]) expect([title, surfaceKindOf({ kind: "editor", title })]).toEqual([title, "image"]);
    expect(surfaceKindOf({ kind: "editor", title: "svg" })).toBe("editor");
    kinds.push(["editor", "Logo.PNG", "image"]);
    const every = HOST.match(/type SurfaceKind = (.*);/)![1].match(/\w+/g)!;
    expect(new Set(kinds.map(([, , surface]) => surface).filter(Boolean))).toEqual(new Set(every));
  });

  test("the surface is the tab's: its id, its kind and its session", () => {
    expect(named("Surface").map((one) => one.args)).toEqual([["tab-70", { kind: "terminal", tab: 70, session: 7 }]]);
    for (const [title, kind] of [["main.odin", "editor"], ["main.odin ↔ HEAD", "diff"], ["logo.png", "image"]]) {
      showSet("files");
      putTab(80, { title });
      expect(named("Surface").map((one) => one.args)).toEqual([["tab-80", { kind, tab: 80, session: 7 }]]);
    }
  });

  test("a mod's tab is the mod's pane, and one without a surface says so", () => {
    for (const kind of ["mod", "gpui"]) {
      putTab(70, { kind, mod_id: "notes", pane_id: "board" });
      expect(named("ModSlot").map((one) => one.args)).toEqual([["mod-70", { mod: "notes", pane: "board" }]]);
      expect(named("Surface")).toEqual([]);
    }
    putTab(70, { kind: "atlas_view", mod_id: undefined });
    expect(named("ModSlot").length + named("Surface").length).toBe(0);
    expect(named("EmptyState", "Fix the release")).toHaveLength(1);
  });

  test("its id stays wherever the tab goes and whatever else changes", () => {
    const ids = () => named("Surface").map((one) => one.args[0]);
    putTab(70, { title: "Other", dirty: true, agent: "idle", pinned: true });
    expect(ids()).toEqual(["tab-70"]);
    putPanes(SPLIT);
    expect(ids()).toEqual(["tab-70", "tab-72", "tab-73"]);
    putTab(70, { pane: 2 });
    putPanes({ ...SPLIT, panes: [{ id: 1, active: 71 }, { id: 2, active: 70 }, { id: 3, active: 73 }] });
    expect(ids()).toEqual(["tab-71", "tab-70", "tab-73"]);
  });
});

describe("the panes", () => {
  test("one pane fills the area and has no controls of a split", () => {
    expect(box("pane-1")).toBeDefined();
    expect(["close-pane-1", "zoom-1"].filter(has)).toEqual([]);
    expect(draw().some((one) => String(last(one, "id")).startsWith("split-"))).toBe(false);
  });

  test("a session that never split has one pane, and one without tabs says so", async () => {
    put({ panes: {} });
    expect(named("Surface").map((one) => one.args[0])).toEqual(["tab-70"]);
    await press("new-shell-0");
    expect(took()).toEqual([{ type: "new_shell_tab", session: 7 }]);
    put({ tabs: { items: [] } });
    await press("empty-shell");
    expect(took()).toEqual([{ type: "new_shell_tab", session: 7 }]);
    expect(panesOf(null, [], false)).toEqual([]);
  });

  test("the tree is drawn as the core has it: right beside, down below, by its shares", () => {
    putPanes(SPLIT);
    const calls = (id: string) => box(id).calls.map((call) => call.name);
    expect(calls("split-50")).not.toContain("flex_col");
    expect(calls("split-51")).toContain("flex_col");
    const shares = (id: string) => box(id).calls.filter((call) => call.name === "child").map((call) => last(call.args[0].drawn, "flex_grow")).filter((part) => part !== undefined);
    expect(shares("split-50")).toEqual([0.6, 0.4]);
    expect(shares("split-51")).toEqual([0.3, 0.7]);
    // each strip has the tabs of its own pane
    for (const [pane, titles] of [[1, ["Fix the release", "zsh"]], [2, ["localhost"]], [3, ["PLAN.md"]]] as const) {
      expect(last(box(`tabs-${pane}`), "children").map((one: any) => String(last(all(one).find((it) => last(it, "label"))!, "label")))).toEqual([...titles]);
    }
  });

  test("splitting, zooming and closing a pane name that pane", async () => {
    await press("header-split-h");
    await press("header-split-v");
    expect(took()).toEqual([{ type: "split_pane", direction: "right", pane: 1 }, { type: "split_pane", direction: "down", pane: 1 }]);
    putPanes({ ...SPLIT, focused: 2 });
    await press("header-split-h");
    await press("pane-3-split-v");
    await press("zoom-3");
    await press("close-pane-2");
    expect(took()).toEqual([
      { type: "split_pane", direction: "right", pane: 2 }, { type: "split_pane", direction: "down", pane: 3 }, { type: "zoom_pane", pane: 3, zoom: true }, { type: "close_pane", pane: 2 },
    ]);
  });

  test("a zoomed pane is alone until it is not", async () => {
    putPanes({ ...SPLIT, zoomed: 3 });
    expect(named("Surface").map((one) => one.args[0])).toEqual(["tab-73"]);
    await press("zoom-3");
    expect(took()).toEqual([{ type: "zoom_pane", pane: 3, zoom: false }]);
  });

  test("a press in another pane focuses it, one in the focused pane sends nothing", () => {
    putPanes(SPLIT);
    const down = (id: string) => box(id).calls.find((call) => call.name === "on_mouse_down");
    expect(down("pane-1")).toBeUndefined();
    down("pane-2")!.args[1]({}, cx);
    expect(took()).toEqual([{ type: "focus_pane", pane: 2 }]);
  });

  test("a divider follows the pointer, and the core hears where it was let go", async () => {
    putPanes(SPLIT);
    const on = (id: string, name: string) => box(id).calls.find((call) => call.name === name)?.args.at(-1);
    const share = () => last(box("split-51").calls.find((call) => call.name === "child")!.args[0].drawn, "flex_grow");
    expect(on("split-51", "on_mouse_move")).toBeUndefined();
    on("divider-51", "on_mouse_down")({}, cx);
    const move = (y: number, pressed_button: string | null = "left") => on("split-51", "on_mouse_move")({ local_position: { x: 0, y }, bounds: { width: 100, height: 200 }, pressed_button }, cx);
    move(100);
    expect(share()).toBe(0.5);
    move(20, null);
    expect(share()).toBe(0.5);
    move(1000);
    expect(share()).toBe(0.95);
    move(-5);
    expect(share()).toBe(0.05);
    expect(took()).toEqual([]);
    on("split-51", "on_window_mouse_up")({}, cx);
    await settle();
    expect(took()).toEqual([{ type: "set_split", split: 51, ratio: 0.05 }]);
    expect(share()).toBe(0.3); // the core's word again
  });
});

describe("the session's files", () => {
  test("are a set of panes of their own, as the core decides", async () => {
    const s = (left_tab: string, more = {}) => inIde({ desk: { current_session: 7, left_tab }, sessions: { open: [{ ...SESSION, ...more }] }, tabs: { items: TABS } });
    expect([s("files"), s("sessions"), s("jobs"), s("jobs", { active_tab: 80 }), s("files", { home: true }), s("files", { machine: 2 }), s("sessions", { agent: "files" }), s("sessions", { active_tab: 80 })]).toEqual([true, false, false, true, false, false, true, false]);
    last(named("SegmentedControl", "set")[0], "on_select")(1, cx);
    expect(took()).toEqual([{ type: "set_left_tab", tab: "files", keep_layout: true }]);
    showSet("files");
    expect(last(named("SegmentedControl", "set")[0], "index")).toBe(1);
    expect(label("logo.png")).toBeDefined();
    expect(label("zsh")).toBeUndefined();
    expect(["new-shell-5", "new-browser-5"].filter(has)).toEqual([]);
  });

  test("a split there takes the tab in front along, and needs another to stay", async () => {
    showSet("files");
    await press("header-split-h");
    expect(took()).toEqual([{ type: "split_pane", direction: "right", pane: 5, tab_id: 80 }]);
    put({ tabs: { main_tab: 70, items: TABS.filter((one) => one.id !== 81) } });
    expect(last(button("header-split-h"), "disabled")).toBe(true);
    put({ tabs: { main_tab: 70, items: [] }, panes: {} });
    await press("empty-explorer");
    expect((store.getState() as any).ui).toEqual({ ide_open: true, ide_tab: "explorer" });
  });
});

describe("a folder that is no project", () => {
  // `files_ad_hoc`: the core leaves its session out of `sessions.open`, and shows its tabs and panes
  const FILE = { ...tab(10, "editor", "main.odin", { set: "ide", pane: 4 }), session: 9 };
  const FOLDER = {
    desk: { current_session: 9, back_session: 2, left_tab: "files", session_project: 0, workspace: "scratch" },
    sessions: { open: [] },
    files: {},
    tabs: { main_tab: 0, files_only: true, items: [FILE] },
    panes: { sessions: [{ session: 9, active: 0, focused: 0, zoomed: 0, panes: [], ide: { active: 10, focused: 4, zoomed: 0, panes: [{ id: 4, active: 10 }], layout: { pane: 4 } } }] },
  };

  test("has its header, its files and the way back, though it is in no list", async () => {
    start(FOLDER);
    expect(named("EmptyState")).toEqual([]);
    expect(named("Text", "Files")).toHaveLength(1);
    expect(named("Badge").map((one) => one.args[0])).toEqual(["scratch"]);
    for (const [kind, title, surface] of [["editor", "main.odin", "editor"], ["editor", "main.odin ↔ HEAD", "diff"], ["markdown", "PLAN.md", "markdown"], ["editor", "logo.svg", "image"]]) {
      putTab(10, { kind, title });
      expect(named("Surface").map((one) => one.args)).toEqual([["tab-10", { kind: surface, tab: 10, session: 9 }]]);
      expect(label(title)).toBeDefined();
    }
    await press("back");
    await press("close-10");
    await press("close-session");
    expect(took()).toEqual([{ type: "focus_session", session: 2 }, { type: "close_tab", tab_id: 10 }, { type: "close_session", session: 9 }]);
    expect(["handoff", "rename", "new-shell-4"].filter(has)).toEqual([]);
  });

  test("is there by its tabs alone", () => {
    start({ ...FOLDER, desk: { current_session: 9, back_session: 2 } });
    expect([named("Surface").length, has("back")]).toEqual([1, true]);
  });

  test("before a file of it is open it has no session", async () => {
    start({ ...FOLDER, desk: { ...FOLDER.desk, current_session: 0 }, tabs: { items: [] }, panes: { sessions: [] } });
    expect(named("EmptyState").map((one) => one.args[0])).toEqual(["No file is open"]);
    expect(has("close-session")).toBe(false);
    await press("back");
    expect(took()).toEqual([{ type: "focus_session", session: 2 }]);
  });

  test("does not stand for Atlas, or for nothing", () => {
    start({ ...FOLDER, desk: { ...FOLDER.desk, home_open: true }, sessions: { home: 1, open: [] } });
    expect(named("EmptyState", "Nothing is open")).toHaveLength(1);
    start({ ...FOLDER, desk: { current_session: 0 } });
    expect(named("EmptyState", "Nothing is open")).toHaveLength(1);
  });
});

describe("a session of another machine", () => {
  // `mirror_merge`: one pane, whose id is the session's own and means nothing over there
  const mirrored = () => {
    putSession({ machine: 2, pi_session_id: "m2:abc" });
    put({ tabs: { main_tab: 70, items: [tab(70, "claude", "Fix the release", { pane: 7, machine: 2 }), tab(71, "shell", "zsh", { pane: 7, machine: 2 })] } });
    putPanes({ session: 7, active: 70, focused: 7, zoomed: 0, panes: [{ id: 7, active: 70 }], layout: { pane: 7 }, ide: { panes: [] } });
  };

  test("a new shell names no pane, as the one here is made up", async () => {
    mirrored();
    await press("new-shell-7");
    expect(took()).toEqual([{ type: "new_shell_tab", session: 7 }]);
  });

  test("nothing of it splits or moves", async () => {
    expect(has("header-split-h")).toBe(true);
    mirrored();
    expect(draw().filter((one) => one.component === "IconButton" && String(one.args[2]).startsWith("Split"))).toEqual([]);
    expect(draw().flatMap((one) => one.calls).filter((call) => ["drag_paths", "on_drop"].includes(call.name))).toEqual([]);
    await press("tab-menu-7");
    expect(work.tabMenu.options.map((one: any) => one.id)).toEqual(["close", "close-others"]);
  });
});

describe("the mods' panes", () => {
  // as `mod_contributes_write` (src/core/mod_host.odin) has them, without the files (`mods_slice`)
  const pane = (id: string, more = {}) => ({ id, title: id.toUpperCase(), kind: "gpui", placement: "tab", entry: `ui/${id}.js`, ...more });
  const mod = (id: string, ...panes: any[]) => ({ id, hash: "h", caps: ["display"], contributes: { actions: [], events: [], panes, link_handlers: [] } });
  const MODS = { items: [mod("notes", pane("board"), pane("side", { placement: "split" }), pane("ask", { placement: "modal" }), { id: "log", title: "Log", kind: "command", placement: "tab", command: "git", args: ["log"], cwd: "" }), { id: "quiet", hash: "h", caps: [] }] };
  const slots = () => named("ModSlot").map((one) => one.args);
  const click = (title: string) => last(label(title), "on_click")({ click_count: 1 }, cx);
  const selected = () => named("Row").filter((one) => last(one, "label") && last(one, "selected")).map((one) => last(one, "label"));

  test("one that is made to be a tab is in the strip, and opens there", () => {
    expect(label("BOARD")).toBeUndefined();
    put({ mods: MODS });
    expect(["BOARD", "SIDE", "ASK", "Log"].filter(label)).toEqual(["BOARD"]);
    expect(last(label("BOARD"), "label")).toBe("BOARD, mod notes");
    expect(slots()).toEqual([]);
    click("BOARD");
    expect(slots()).toEqual([["mod-notes-board", { mod: "notes", pane: "board" }]]);
    expect([named("Surface"), selected()]).toEqual([[], ["BOARD, mod notes"]]);
    expect(took()).toEqual([]); // the core has no such tab
  });

  test("a tab of the core's comes back over it, by a click or by the core", () => {
    put({ mods: MODS });
    click("BOARD");
    click("Fix the release");
    expect(took()).toEqual([{ type: "focus_tab", tab_id: 70 }]);
    expect([slots(), selected()]).toEqual([[], ["Fix the release"]]);
    click("BOARD");
    putPanes({ ...ONE, active: 71, panes: [{ id: 1, active: 71 }] });
    expect([slots(), selected()]).toEqual([[], ["zsh"]]);
  });

  test("the core's tab that comes back does so without it, each time", () => {
    const front = (id: number) => putPanes({ ...ONE, active: id, panes: [{ id: 1, active: id }] });
    put({ mods: MODS });
    for (let i = 0; i < 2; i++) {
      click("BOARD");
      expect(selected()).toEqual(["BOARD, mod notes"]);
      front(71);
      front(70);
      expect([slots(), selected()]).toEqual([[], ["Fix the release"]]);
    }
    // nor does it when another session was on screen
    click("BOARD");
    put({ desk: { current_session: 8, left_tab: "sessions" } });
    put({ desk: { current_session: 7, left_tab: "sessions" } });
    expect([slots(), selected()]).toEqual([[], ["Fix the release"]]);
  });

  test("a change of the core's that leaves its tab in front leaves it there", () => {
    put({ mods: MODS });
    click("BOARD");
    putTab(71, { dirty: true });
    putPanes(SPLIT);
    putPanes({ ...SPLIT, focused: 2, panes: [{ id: 1, active: 70 }, { id: 2, active: 72 }, { id: 3, active: 0 }] });
    expect(slots()).toHaveLength(1);
  });

  test("the menu of the tab under it is not there, and an open one closes", () => {
    put({ mods: MODS });
    putPanes(SPLIT);
    const menus = () => [1, 2, 3].filter((id) => has(`tab-menu-${id}`));
    expect(menus()).toEqual([1, 2, 3]);
    last(button("tab-menu-1"), "on_click")({ click_count: 1 }, cx);
    const opened = work.tabMenu;
    expect(opened.shown).toBe(true);
    click("BOARD");
    expect([opened.shown, work.tabMenu.shown, menus()]).toEqual([false, false, [2, 3]]);
    expect(named("CommandPalette")[0].args).toEqual([work.tabMenu]);
    click("Fix the release");
    expect(menus()).toEqual([1, 2, 3]);
    took();
  });

  test("it is in one pane only, and goes with its mod", () => {
    put({ mods: MODS });
    putPanes(SPLIT);
    const tabs = () => named("Row").filter((one) => last(one, "label") === "BOARD, mod notes").length;
    click("BOARD");
    expect([tabs(), slots().length, named("Surface").map((one) => one.args[0])]).toEqual([1, 1, ["tab-72", "tab-73"]]);
    putPanes({ ...SPLIT, zoomed: 3 });
    expect([tabs(), slots(), named("Surface").map((one) => one.args[0])]).toEqual([1, [], ["tab-73"]]);
    putPanes(SPLIT);
    expect(slots()).toHaveLength(1);
    put({ mods: { items: [] } });
    expect([tabs(), slots(), named("Surface").length]).toEqual([0, [], 3]);
  });
});

describe("what can be done with a tab", () => {
  const items = () => work.tabMenu.options as any[];
  const offered = () => items().filter((one) => !one.disabled).map((one) => one.id);
  /** A right click on the tab, then the entry. */
  const choose = async (id: number, entry: string) => {
    const [button_, open] = box(`strip-tab-${id}`).calls.find((call) => call.name === "on_mouse_down")!.args;
    expect(button_).toBe("right");
    open({}, cx);
    expect([work.tabMenu.shown, offered()]).toEqual([true, expect.arrayContaining([entry])]);
    last(named("CommandPalette")[0], "on_run")(entry, cx);
    work.tabMenu.shown = false;
    await settle();
    return took();
  };
  const FOUR = [70, 71, 74, 75].map((id) => tab(id, id === 70 ? "claude" : "shell", `t${id}`));

  test("the menu's commands are the core's own", async () => {
    put({ tabs: { main_tab: 70, items: FOUR } });
    expect(await choose(74, "split-right")).toEqual([{ type: "split_pane", direction: "right", pane: 1, tab_id: 74 }]);
    expect(await choose(74, "split-down")).toEqual([{ type: "split_pane", direction: "down", pane: 1, tab_id: 74 }]);
    expect(await choose(74, "move-left")).toEqual([{ type: "move_tab", tab_id: 74, pane: 1, index: 1 }]);
    expect(await choose(74, "move-right")).toEqual([{ type: "move_tab", tab_id: 74, pane: 1, index: 3 }]);
    expect(await choose(74, "close")).toEqual([{ type: "close_tab", tab_id: 74 }]);
    expect(await choose(74, "close-others")).toEqual([{ type: "close_tab", tab_id: 71 }, { type: "close_tab", tab_id: 75 }]);
    putTab(74, { preview: true });
    expect(await choose(74, "keep")).toEqual([{ type: "keep_tab", tab_id: 74 }]);
  });

  test("a tab goes to the pane beside its own", async () => {
    // each pane's neighbours, as `uv_view_panes` (src/core/ui_view_desk.odin) has them
    putPanes({ ...SPLIT, panes: [{ id: 1, active: 70, right: 2 }, { id: 2, active: 72, left: 1, down: 3 }, { id: 3, active: 73, left: 1, up: 2 }] });
    expect(await choose(71, "pane-right")).toEqual([{ type: "move_tab", tab_id: 71, pane: 2 }]);
    expect(await choose(72, "pane-down")).toEqual([{ type: "move_tab", tab_id: 72, pane: 3 }]);
    expect(items().map((one) => one.id)).not.toContain("keep");
    // alone in its pane, there is nothing to split it from
    expect(offered()).toEqual(["pane-left", "pane-down", "close"]);
  });

  test("the main tab and a pinned one stay first and open", async () => {
    put({ tabs: { main_tab: 70, items: FOUR } });
    putTab(71, { pinned: true });
    await press("tab-menu-1"); // of the tab in front
    expect(offered()).toEqual(["split-right", "split-down", "close-others"]);
    expect(await choose(70, "close-others")).toEqual([{ type: "close_tab", tab_id: 74 }, { type: "close_tab", tab_id: 75 }]);
    await choose(74, "move-right");
    expect(offered()).not.toContain("move-left");
    await choose(75, "move-left");
    expect(offered()).not.toContain("move-right");
  });

  test("it goes by what is so when it is chosen", async () => {
    put({ tabs: { main_tab: 70, items: FOUR } });
    await press("tab-menu-1");
    work.menuTab = 74;
    const run = (id: string) => (last(named("CommandPalette")[0], "on_run")(id, cx), settle());
    put({ tabs: { main_tab: 70, items: [FOUR[0], FOUR[2], FOUR[3]] } });
    await run("move-right");
    expect(took()).toEqual([{ type: "move_tab", tab_id: 74, pane: 1, index: 2 }]);
    put({ tabs: { main_tab: 70, items: [FOUR[0]] } });
    await run("close");
    expect(took()).toEqual([]);
  });

  test("closing others goes on past a question of the window's, but asks about comments one at a time", async () => {
    put({ tabs: { main_tab: 70, items: FOUR } });
    answers.close_tab = { ok: false, needs_confirmation: { summary: "It works", by: "", token: "" } };
    expect(await choose(70, "close-others")).toHaveLength(3);
    answers.close_tab = { ok: false, error: "pending_comments" };
    expect(await choose(70, "close-others")).toEqual([{ type: "close_tab", tab_id: 71 }]);
    expect(toasted).toEqual([]);
  });

  test("a tab is dragged to a place in a strip, to another pane and to a split", () => {
    putPanes(SPLIT);
    const drag = (id: number) => last(box(`strip-tab-${id}`), "drag_paths");
    const drop = (id: string, paths: string[]) => (last(box(id), "on_drop")({ paths }, cx), took());
    putTab(71, { title: "src/zsh" });
    expect(drag(71)[0].split("/").at(-1)).toBe("src∕zsh"); // what is seen under the pointer
    expect(drop("strip-tab-70", drag(71))).toEqual([{ type: "move_tab", tab_id: 71, pane: 1, index: 0 }]);
    expect(drop("strip-tab-72", drag(71))).toEqual([{ type: "move_tab", tab_id: 71, pane: 2, index: 0 }]);
    expect(drop("tabs-3", drag(71))).toEqual([{ type: "move_tab", tab_id: 71, pane: 3 }]);
    expect(drop("body-2", drag(71))).toEqual([{ type: "move_tab", tab_id: 71, pane: 2 }]);
    expect(drop("pane-2-split-v-drop", drag(71))).toEqual([{ type: "split_pane", direction: "down", pane: 2, tab_id: 71 }]);
    expect(drop("header-split-h-drop", drag(71))).toEqual([{ type: "split_pane", direction: "right", pane: 1, tab_id: 71 }]);
    // on itself, where it is, one that is gone, and a file from the desktop
    expect([drop("strip-tab-71", drag(71)), drop("body-1", drag(71)), drop("tabs-1", ["/deckhand-tab/999/x"]), drop("tabs-1", ["/Users/me/71/a.txt"])]).toEqual([[], [], [], []]);
  });
});

describe("the strip", () => {
  test("a click focuses a tab; a second one keeps a preview", () => {
    const click = (title: string, click_count = 1) => last(label(title), "on_click")({ click_count }, cx);
    click("zsh");
    click("zsh", 2);
    putTab(71, { preview: true });
    click("zsh");
    click("zsh", 2);
    expect(took()).toEqual([{ type: "focus_tab", tab_id: 71 }, { type: "focus_tab", tab_id: 71 }, { type: "focus_tab", tab_id: 71 }, { type: "keep_tab", tab_id: 71 }]);
  });

  test("the tab in front is marked, and follows the core", () => {
    const front = () => named("Row").filter((one) => last(one, "label") && last(one, "selected")).map((one) => last(one, "label"));
    expect(front()).toEqual(["Fix the release"]);
    putPanes({ ...ONE, active: 71, panes: [{ id: 1, active: 71 }] });
    expect(front()).toEqual(["zsh"]);
    expect(named("Surface").map((one) => one.args[0])).toEqual(["tab-71"]);
  });

  test("unsaved, preview and pinned are seen and said", () => {
    const inside = () => all({ drawn: label("zsh") });
    const title = () => inside().find((one) => one.component === "Text" && one.args[0] === "zsh")!;
    const seen = () => [inside().some((one) => one.args[0] === "●"), title().calls.some((call) => call.name === "italic"), inside().some((one) => one.args[0] === "star-fill"), last(label("zsh"), "label")];
    expect(seen()).toEqual([false, false, false, "zsh"]);
    putTab(71, { dirty: true });
    expect(seen()).toEqual([true, false, false, "zsh, unsaved changes"]);
    putPanes({ ...ONE, panes: [{ id: 1, active: 71 }] });
    putTab(71, { dirty: false, preview: true });
    expect(seen()).toEqual([false, true, false, "zsh, preview"]);
    expect(last(title(), "ink")).not.toBe("primary");
    putTab(71, { preview: false, pinned: true });
    expect(seen()).toEqual([false, false, true, "zsh, pinned"]);
  });

  test("what a tab wants of the user is said, the most pressing first", () => {
    const said = (more: any) => (putTab(71, { waiting: false, question: false, unseen: false, agent: "idle", ...more }), last(label("zsh"), "label"));
    expect([said({ waiting: true, unseen: true }), said({ agent: "error" }), said({ question: true }), said({ unseen: true })]).toEqual(["zsh, waiting for you", "zsh, stopped with an error", "zsh, asked a question", "zsh, unread"]);
  });

  test("a tab closes from its own button, but not the main or a pinned one", async () => {
    await press("close-71");
    expect(took()).toEqual([{ type: "close_tab", tab_id: 71 }]);
    expect(has("close-70")).toBe(false);
    putTab(71, { pinned: true });
    expect(has("close-71")).toBe(false);
  });

  test("new shells, browsers and chats", async () => {
    putPanes(SPLIT);
    await press("new-shell-2");
    await press("new-browser-1");
    expect(took()).toEqual([{ type: "new_shell_tab", session: 7, pane: 2 }, { type: "browser_open", session: 7, url: "" }]);
    // it opens where the focus is, so the focus goes first; and not at all when that is refused
    await press("new-browser-2");
    expect(took()).toEqual([{ type: "focus_pane", pane: 2 }, { type: "browser_open", session: 7, url: "" }]);
    answers.focus_pane = { ok: false, error: "gone" };
    await press("new-browser-2");
    expect(took()).toEqual([{ type: "focus_pane", pane: 2 }]);
    expect(toasted).toEqual([["gone", "danger"]]);
    await press("new-chat-1");
    expect((store.getState() as any).ui.new_menu_open).toBe(true);
  });
});

describe("the header", () => {
  test("says the harness, the project, the branch and what the session does", () => {
    expect(named("Icon")[0].args).toEqual(["codex"]);
    expect(named("Badge").map((one) => one.args[0])).toEqual(["deckhand", "feat/x"]);
    expect(named("Tooltip").map((one) => one.args[0])).toEqual(["Worktree"]);
    expect(named("StatusPill")[0].args).toEqual(["info", "Running"]);
    putSession({ working: false, waiting: true });
    expect(named("StatusPill")[0].args).toEqual(["warning", "Waiting"]);
    put({ files: {} });
    expect(named("Badge").map((one) => one.args[0])).toEqual(["deckhand"]);
  });

  test("the most pressing state wins", () => {
    const flags = ["waiting", "error", "question", "working", "done"];
    const words = flags.map((_, i) => statusOf(Object.fromEntries(flags.slice(i).map((flag) => [flag, true])))[1]);
    expect([...words, statusOf({})[1]]).toEqual(["Waiting", "Error", "Blocked", "Running", "Done", "Idle"]);
  });

  test("back is there when there is a session to go back to", async () => {
    expect(has("back")).toBe(false);
    put((s: any) => ({ desk: { ...s.desk, back_session: 3 } }));
    await press("back");
    expect(took()).toEqual([{ type: "focus_session", session: 3 }]);
  });

  test("the sides, the pin and the handoff", async () => {
    await press("ide");
    expect((store.getState() as any).ui.ide_open).toBe(true);
    expect(last(button("ide"), "selected")).toBe(true);
    await press("ide");
    expect((store.getState() as any).ui.ide_open).toBe(false);
    await press("inspector");
    expect(ran).toEqual(["toggle_right"]);
    await press("pin");
    putSession({ pinned: true });
    await press("pin");
    expect(took()).toEqual([{ type: "set_pinned", pi_session_id: "abc", pinned: true }, { type: "set_pinned", pi_session_id: "abc", pinned: false }]);
    await press("handoff");
    expect((store.getState() as any).ui.handoff_open).toBe(true);
  });

  test("an agent is stopped, restarted or resumed by what it does now", async () => {
    const press_ = async (words: string) => (expect(button("restart").args[2]).toBe(words), await press("restart"), took()[0]);
    expect(await press_("Stop and restart")).toEqual({ type: "restart_session", session: 7, tab_id: 70 });
    putTab(70, { agent: "idle" });
    expect(await press_("Restart")).toEqual({ type: "restart_session", session: 7, tab_id: 70 });
    putTab(70, { status: "exited" });
    expect(await press_("Resume")).toEqual({ type: "claude_restart", tab_id: 70 });
    putTab(70, { kind: "pi" });
    expect(await press_("Resume")).toEqual({ type: "pi_restart", tab_id: 70 });
  });

  test("a loading page is stopped and an app restarted", async () => {
    expect(["stop", "restart-app"].filter(has)).toEqual([]);
    putTab(70, { kind: "browser", loading: true });
    await press("stop");
    putTab(70, { kind: "app" });
    await press("restart-app");
    expect(took()).toEqual([{ type: "browser_stop", tab_id: 70 }, { type: "app_restart", tab_id: 70 }]);
  });

  test("a rename goes to the session it was asked of", async () => {
    await press("rename");
    expect([work.renaming.shown, work.name.value(), work.renaming.dirty]).toEqual([true, "Fix the release", false]);
    work.name.set_value("  ");
    expect(work.renaming.dirty).toBe(true);
    expect(last(named("FormModal").find((one) => one.args[1] === "Rename session")!, "submit_disabled")).toBe(true);
    work.name.set_value(" Ship it ");
    put({ desk: { current_session: 0 } });
    answers.claude_rename = { ok: false, error: "busy" };
    await submit("FormModal", "Rename session");
    expect([work.renaming.shown, toasted]).toEqual([true, [["busy", "danger"]]]); // and the name is not lost
    answers = {};
    await submit("FormModal", "Rename session");
    expect(work.renaming.shown).toBe(false);
    const rename = { type: "claude_rename", claude_session_id: "abc", title: "Ship it" };
    expect(took()).toEqual([rename, rename]);
  });

  test("an answer to a rename that was left is not for the one after it", async () => {
    for (const said of [{ ok: true }, { ok: false, error: "busy" }]) {
      let answer!: (said: any) => void;
      answers.claude_rename = new Promise((done) => (answer = done));
      await press("rename");
      work.name.set_value("First");
      last(named("FormModal").find((one) => one.args[1] === "Rename session")!, "on_submit")(cx);
      draw();
      work.renaming.close();
      await press("rename");
      work.name.set_value("Second");
      answer(said);
      await settle();
      expect([work.renaming.shown, work.renaming.dirty, work.name.value(), toasted]).toEqual([true, true, "Second", []]);
      answers = {};
      await submit("FormModal", "Rename session");
      expect(work.renaming.shown).toBe(false);
      expect(took().map((one) => one.title)).toEqual(["First", "Second"]);
    }
  });

  test("a pi session is renamed by pi, and only when it can be", async () => {
    putSession({ agent: "pi", harness: "", pi_rename: true });
    await press("rename");
    work.name.set_value("Ship it");
    await submit("FormModal", "Rename session");
    expect(took()).toEqual([{ type: "pi_rename", pi_session_id: "abc", name: "Ship it" }]);
    for (const more of [{ agent: "pi", pi_rename: false }, { machine: 2 }, { home: true }, { pi_session_id: "" }]) {
      putSession(more);
      expect([more, has("rename")]).toEqual([more, false]);
    }
  });

  test("home has no name, pin, split, handoff or close of its own", () => {
    put({ desk: { home_open: true }, sessions: { home: 7, open: [{ ...SESSION, home: true }] } });
    expect(["rename", "pin", "handoff", "close-session", "header-split-h"].filter(has)).toEqual([]);
    expect(["ide", "inspector"].every(has)).toBe(true);
  });
});

describe("closing", () => {
  test("a refusal is said, unless the window asks about it", async () => {
    await press("close-session");
    expect(took()).toEqual([{ type: "close_session", session: 7 }]);
    answers.close_session = { ok: false, needs_confirmation: { summary: "It works", by: "", token: "" } };
    await press("close-session");
    expect(toasted).toEqual([]);
    answers.close_session = { ok: false, error: "not now" };
    await press("close-session");
    expect(toasted).toEqual([["not now", "danger"]]);
  });

  test("a session with unsent comments asks first", async () => {
    answers.close_session = { ok: false, error: "pending_comments" };
    await press("close-session");
    expect([work.unsent.shown, toasted]).toEqual([true, []]);
    answers = {};
    took();
    await submit("FormModal", "Drop this session's comments?");
    expect(took()).toContainEqual({ type: "close_session", session: 7, comments: "drop" });
    expect(work.unsent.shown).toBe(false);
  });

  test("a tab with unsent comments asks whoever closed it, and sends or drops them", async () => {
    for (const [answer, go] of [["send", () => submit("FormModal", "Send this tab's comments first?")], ["drop", () => press("drop-comments")]] as const) {
      putTab(71, { comments_ask: true });
      expect(work.unsent.shown).toBe(true);
      await go();
      expect(took()).toEqual([{ type: "close_tab", tab_id: 71, comments: answer }]);
      putTab(71, { comments_ask: false });
      expect(work.unsent.shown).toBe(false);
    }
    // cancelled: the core stops asking
    putTab(71, { comments_ask: true });
    draw();
    work.unsent.close();
    expect(took()).toEqual([{ type: "comments_ask_cancel" }]);
  });
});

test("comments that were asked about before the panel was there are asked about", async () => {
  start({ tabs: { main_tab: 70, items: TABS.map((one) => (one.id === 71 ? { ...one, comments_ask: true } : one)) } });
  expect(work.unsent.shown).toBe(true);
  await submit("FormModal", "Send this tab's comments first?");
  expect(took()).toEqual([{ type: "close_tab", tab_id: 71, comments: "send" }]);
  start();
  expect(work.unsent.shown).toBe(false);
});

describe("the notices", () => {
  const putTabs = (more: any) => put((s: any) => ({ tabs: { ...s.tabs, ...more } }));
  const says = (text: string) => named("Text", text).length > 0;
  /** An answer that is given when the test wants to. */
  const hold = (type: string) => {
    let answer!: (result: any) => void;
    answers[type] = new Promise((done) => (answer = done));
    return async (result: any = { ok: true }) => (answer(result), settle());
  };

  test("there are none while the core has nothing to say", () => {
    expect(work.notices.render(work.session.value, work.focusedTab())).toBeNull();
  });

  test("each reload and update has its own commands, on a session and without one", async () => {
    const bars: [string, any, any][] = [
      ["pi_update", { type: "pi_restart_updated" }, { type: "pi_reload_later", restart: true }],
      ["pi_reload", { type: "pi_reload_all", only_changed: true }, { type: "pi_reload_later" }],
      ["claude_reload", { type: "claude_restart_changed" }, { type: "claude_reload_later" }],
      ["claude_update", { type: "claude_restart_changed", update: true }, { type: "claude_reload_later", update: true }],
    ];
    for (const desk of [{ current_session: 7 }, {}]) {
      put({ desk });
      for (const [key, now, later] of bars) {
        putTabs({ [key]: { message: `${key} says`, can: true, details: ["one tab"] } });
        expect([key, says(`${key} says`), says("one tab")]).toEqual([key, true, false]);
        await press(`${key}-details`);
        expect([key, says("one tab")]).toEqual([key, true]);
        await press(`${key}-now`);
        await press(`${key}-later`);
        expect(took()).toEqual([now, later]);
        putTabs({ [key]: { message: "busy", can: false } });
        expect([key, has(`${key}-now`), has(`${key}-later`)]).toEqual([key, false, true]);
        putTabs({ [key]: undefined });
        expect([key, has(`${key}-later`)]).toEqual([key, false]);
      }
    }
  });

  test("the files that changed for Claude Code are listed", async () => {
    putTabs({ claude_reload: { message: "2 files changed", can: true, files: ["~/a.md", "~/b.md"] } });
    await press("claude_reload-details");
    expect(["~/a.md", "~/b.md"].filter(says)).toEqual(["~/a.md", "~/b.md"]);
  });

  test("the tab in front is reloaded alone, by its own agent's command", async () => {
    putTab(70, { reload: "changed" });
    await press("tab-reload");
    putTab(70, { kind: "pi", harness: "pi" });
    await press("tab-reload");
    expect(took()).toEqual([{ type: "claude_restart_changed", harness: "codex" }, { type: "pi_reload", tab_id: 70 }]);
    for (const other of [{ reload: "update" }, { reload: "" }, { reload: "changed", kind: "claude", harness: "claude" }]) {
      putTab(70, other);
      expect(has("tab-reload")).toBe(false);
    }
  });

  test("a warning is dismissed here until it says something else, and the core is told nothing", async () => {
    putTab(70, { harness_warnings: ["Hooks missing"], update_command: "claude update", hooks_silent: true });
    let copied = "";
    last(button("warning-copy"), "on_click")({}, { ...cx, write_to_clipboard: (text: string) => void (copied = text) });
    expect([copied, toasted.length]).toEqual(["claude update", 1]);
    await press("warning-settings");
    expect(took()).toEqual([{ type: "set_focus", widget: "settings:claude_status" }]);
    await press("warning-dismiss");
    expect([says("Hooks missing"), took()]).toEqual([false, []]);
    putTab(70, { harness_warnings: ["Too old"] });
    expect(says("Too old")).toBe(true);
    putTab(70, { kind: "pi" }); // pi's goes when it is put right
    expect([says("Too old"), has("warning-dismiss")]).toEqual([true, false]);
  });

  test("messages that wait are sent or dropped", async () => {
    putTab(70, { held_texts: { count: 2, who: "Atlas" } });
    expect(says("2 messages from Atlas waiting")).toBe(true);
    await press("held-send");
    await press("held-drop");
    expect(took()).toEqual([{ type: "claude_held", tab_id: 70, op: "send" }, { type: "claude_held", tab_id: 70, op: "drop" }]);
  });

  describe("comments", () => {
    beforeEach(() => {
      putTabs({ pending_comments: 2, session_comments: [{ id: 5, text: "Review layout", resolved: false }] });
      putTab(70, { comment_list: [{ id: 6, text: "Rename it", file: "a.ts", line: 3, resolved: false }, { id: 8, text: "hidden", resolved: false, redacted: true }] });
    });

    test("are listed when asked for, sent now, and deleted", async () => {
      expect([says("2 comments not sent yet"), has("comment-delete-5")]).toEqual([true, false]);
      await press("comments-send");
      await press("comments-show");
      expect(["a.ts:3 · Rename it", "Review layout"].filter(says)).toHaveLength(2);
      expect([5, 6, 8].map((id) => has(`comment-edit-${id}`))).toEqual([true, true, false]); // a shortened text would be saved as it is shown
      await press("comment-delete-8");
      expect(took()).toEqual([{ type: "comments_send_now", session: 7 }, { type: "comment_delete", comment_id: 8 }]);
      await press("comments-show");
      expect(has("comment-delete-5")).toBe(false);
    });

    const pageInFront = (id = 72) => putPanes({ ...SPLIT, panes: SPLIT.panes.map((pane) => (pane.id === 2 ? { ...pane, active: id } : pane)), focused: 2, active: id });
    const words = (id: string) => last(button(id), "label");

    test("a page's go to pi without the others", async () => {
      putSession({ agent: "pi" });
      pageInFront();
      putTab(72, { comments: 1, comment_list: [{ id: 9, text: "Too wide", resolved: false }] });
      expect([words("comments-send-tab"), words("comments-send")]).toEqual(["Send this page's", "Send now"]);
      await press("comments-send-tab");
      expect(took()).toEqual([{ type: "comments_send_now", session: 7, tab_id: 72 }]);
    });

    test("without pi a page's take all of the session's along, and the button says so", async () => {
      put((s: any) => ({ tabs: { ...s.tabs, session_comments: [], items: [...s.tabs.items.map((one: any) => ({ ...one, comments: 0, comment_list: [] })), tab(74, "browser", "docs", { pane: 2 })] } }));
      const on = (id: number, resolved = false) => ({ comments: 1, comment_list: [{ id, text: "Too wide", resolved }] });
      putTab(72, on(9));
      putTab(74, on(10));
      for (const id of [72, 74]) {
        pageInFront(id);
        expect([id, words("comments-send-tab"), has("comments-send")]).toEqual([id, "Send all 2 pending", false]); // the core refuses the session's own while a page is in front
        await press("comments-send-tab");
        expect(took()).toEqual([{ type: "comments_send_now", session: 7, tab_id: id }]);
      }
      // one that is resolved is not sent
      putTab(72, on(9, true));
      putTabs({ pending_comments: 1 });
      expect(words("comments-send-tab")).toBe("Send this page's");
    });

    test("one is written again, not as nothing, and stays with the words when it is refused", async () => {
      await press("comments-show");
      await press("comment-edit-6");
      expect(work.notices.text.value()).toBe("Rename it");
      work.notices.text.set_value("  ");
      expect(last(button("comment-save"), "disabled")).toBe(true);
      work.notices.text.set_value(" Rename both ");
      answers.comment_edit = { ok: false, error: "gone" };
      await press("comment-save");
      expect([toasted, work.notices.text.value()]).toEqual([[["gone", "danger"]], " Rename both "]);
      answers = {};
      await press("comment-save");
      expect(took()).toEqual(Array(2).fill({ type: "comment_edit", comment_id: 6, text: "Rename both" }));
      expect(has("comment-save")).toBe(false);
    });

    test("an answer to one that was left does not close the one after it", async () => {
      await press("comments-show");
      await press("comment-edit-6");
      const answer = hold("comment_edit");
      last(button("comment-save"), "on_click")({}, cx); // (`press` would wait for the answer)
      last(button("comment-cancel"), "on_click")({}, cx);
      last(button("comment-edit-5"), "on_click")({}, cx);
      work.notices.text.set_value("Half typed");
      await answer();
      expect([has("comment-save"), work.notices.text.value()]).toEqual([true, "Half typed"]);
    });

    test("nor does it take what was typed since, in the same field or in that comment's opened again", async () => {
      const save = () => last(button("comment-save"), "on_click")({}, cx);
      await press("comments-show");
      await press("comment-edit-6");
      work.notices.text.set_value("First");
      const first = hold("comment_edit");
      save();
      work.notices.text.set_value("First, and more");
      await first();
      expect([has("comment-save"), work.notices.text.value()]).toEqual([true, "First, and more"]);
      const second = hold("comment_edit");
      save();
      last(button("comment-cancel"), "on_click")({}, cx);
      last(button("comment-edit-6"), "on_click")({}, cx);
      work.notices.text.set_value("First, and more"); // the very words that were sent: it is another edit all the same
      await second();
      expect([has("comment-save"), work.notices.text.value()]).toEqual([true, "First, and more"]);
      const third = hold("comment_edit");
      save();
      await third();
      expect(has("comment-save")).toBe(false);
      expect(took().map(({ text }) => text)).toEqual(["First", "First, and more", "First, and more"]);
    });
  });
});

describe("the project's apps", () => {
  const menu = () => named("CommandPalette", work.appMenu)[0];

  test("are read when asked for, and the one chosen opens in the session they were read for", async () => {
    answers.app_declared = { ok: true, data: { apps: [{ name: "board", argv: ["bun", "board.ts"] }] } };
    await press("new-app-1");
    expect([work.appMenu.shown, work.appMenu.options]).toEqual([true, [{ id: "board", label: "board", section: "Apps", detail: "bun board.ts" }]]);
    last(menu(), "on_run")("board", cx);
    await settle();
    expect(took()).toEqual([{ type: "app_declared", session: 7 }, { type: "new_app_tab", session: 7, name: "board" }]);
  });

  test("of two with one name only the first is offered: the core opens that one for either", async () => {
    answers.app_declared = { ok: true, data: { apps: [{ name: "board", argv: ["bun", "board.ts"] }, { name: "docs", argv: ["docs"] }, { name: "board", argv: ["rm", "board.ts"] }] } };
    await press("new-app-1");
    expect(work.appMenu.options.map(({ id, detail }: any) => [id, detail])).toEqual([["board", "bun board.ts"], ["docs", "docs"]]);
  });

  test("none, a refusal and another session open nothing", async () => {
    answers.app_declared = { ok: true, data: { apps: [] } };
    await press("new-app-1");
    expect(toasted[0][0]).toContain(".deckhand/apps.json");
    answers.app_declared = { ok: false, error: "bad apps.json" };
    await press("new-app-1");
    expect(toasted[1]).toEqual(["bad apps.json", "danger"]);
    let answer!: (result: any) => void;
    answers.app_declared = new Promise((done) => (answer = done));
    await press("new-app-1");
    put({ desk: { current_session: 8 } });
    answer({ ok: true, data: { apps: [{ name: "board" }] } });
    await settle();
    expect(work.appMenu.shown).toBe(false);
    putSession({ machine: 1 });
    put({ desk: { current_session: 7 } });
    expect(last(button("new-app-1"), "disabled")).toBe(true);
  });
});

describe("nothing on screen", () => {
  test("offers a chat, a shell, a project and the palette", async () => {
    start({ desk: {}, sessions: { open: [{ id: 3, shown_at: 5 }, { id: 4, shown_at: 9 }, { id: 5, home: true, shown_at: 20 }] } });
    expect(named("EmptyState", "Nothing is open")).toHaveLength(1);
    expect(named("Surface")).toEqual([]);
    await press("home-chat");
    await press("home-palette");
    expect((store.getState() as any).ui).toEqual({ new_menu_open: true, palette_open: true });
    await press("home-project");
    expect(ran).toEqual(["add_project"]);
    await press("home-shell");
    expect(took()).toEqual([{ type: "new_shell_tab", session: 4 }]); // the one shown last
  });

  test("a shell needs a session, and an empty store draws", () => {
    store = createDeckhandStore();
    watching = [];
    work = new Work();
    work.init(undefined, cx);
    expect(last(button("home-shell"), "disabled")).toBe(true);
  });
});

describe("the handoff", () => {
  const ui = () => (store.getState() as any).ui;
  const options = () => work.handoff.target.options.map((one: any) => one.value);
  const handOff = async (to: string, note = "") => {
    setUi({ handoff_open: true });
    work.handoff.target.set_value(to);
    work.handoff.note.set_value(note);
    await submit("FormSheet", "Hand off");
    return took();
  };

  test("the sheet follows `ui.handoff_open`, and closing it clears that", () => {
    expect(work.handoff.sheet.args).toEqual(["sheet"]);
    expect(work.handoff.sheet.shown).toBe(false);
    setUi({ handoff_open: true });
    expect(work.handoff.sheet.shown).toBe(true);
    work.handoff.note.set_value("half a note");
    expect(work.handoff.sheet.dirty).toBe(true);
    draw();
    work.handoff.sheet.close();
    expect([ui().handoff_open, work.handoff.note.value()]).toEqual([false, ""]);
    setUi({ handoff_open: true });
    draw();
    setUi({ handoff_open: false });
    expect(work.handoff.sheet.shown).toBe(false);
    start({ ui: { handoff_open: true } });
    expect(work.handoff.sheet.shown).toBe(true); // it was asked for before the panel was there
  });

  test("offers the agents installed here, another than this one first", () => {
    setUi({ handoff_open: true });
    expect(options()).toEqual(["pi", "claude", "codex"]);
    expect(work.handoff.target.value()).toBe("pi");
    const harnesses = [{ id: "pi", installed: true }, { id: "claude", installed: true }, { id: "new", installed: true }];
    const to = (session: any) => targetsOf(session, harnesses).map((one: any) => one.value);
    expect([to(SESSION), to({ ...SESSION, machine: 2 }), to({ ...SESSION, home: true }), to(null)]).toEqual([["pi", "claude"], ["claude"], [], []]);
  });

  test("an agent beside this one gets the note as its first prompt", async () => {
    answers.new_claude_tab = { ok: true, created_id: 99 };
    expect(await handOff("claude", " Look at x ")).toEqual([{ type: "new_claude_tab", session: 7 }, { type: "claude_prompt", tab_id: 99, text: "Look at x" }]);
    expect([work.handoff.sheet.shown, ui().handoff_open]).toEqual([false, false]);
    expect(await handOff("codex")).toEqual([{ type: "new_claude_tab", session: 7, harness: "codex" }]);
    answers.pi_tab_open = { ok: true, created_id: 98 };
    expect(await handOff("pi", "Look")).toEqual([{ type: "pi_tab_open", cwd: "/w/deckhand", title: "Fix the release", prompt: "Look" }, { type: "focus_tab", tab_id: 98 }]);
  });

  test("a pi conversation goes to another machine whole", async () => {
    const copy = { project_id: 2, pi_session_id: "abc", to_project_id: 9, run: true, folder: "/w" };
    putSession({ agent: "pi", harness: "", handoff: [{ ...copy, label: "studio" }] });
    expect(await handOff("machine:9")).toEqual([{ type: "pi_handoff", ...copy }]);
    setUi({ handoff_open: true });
    work.handoff.target.set_value("machine:9");
    expect(named("TextArea")).toEqual([]); // it takes no note
  });

  test("a refusal keeps the sheet and the note, and it is sent once", async () => {
    answers.new_claude_tab = { ok: false, error: "too many tabs" };
    setUi({ handoff_open: true });
    work.handoff.target.set_value("claude");
    work.handoff.note.set_value("Look");
    const sheet = named("FormSheet")[0];
    last(sheet, "on_submit")(cx);
    last(sheet, "on_submit")(cx);
    await settle();
    expect(took()).toEqual([{ type: "new_claude_tab", session: 7 }]);
    expect([work.handoff.sheet.shown, work.handoff.note.value(), toasted]).toEqual([true, "Look", [["too many tabs", "danger"]]]);
  });

  test("an answer to one that was left is not for the sheet that is open now", async () => {
    for (const said of [{ ok: true, created_id: 99 }, { ok: false, error: "too many tabs" }]) {
      const waiting: ((said: any) => void)[] = [];
      const go = () => {
        answers.new_claude_tab = new Promise((done) => waiting.push(done));
        last(named("FormSheet")[0], "on_submit")(cx);
      };
      const open = (note: string) => {
        setUi({ handoff_open: true });
        work.handoff.target.set_value("claude");
        work.handoff.note.set_value(note);
      };
      const shows = () => [work.handoff.sheet.shown, ui().handoff_open, work.handoff.note.value(), last(named("FormSheet")[0], "submitting"), toasted];
      open("");
      go();
      draw();
      work.handoff.sheet.close();
      open("Second");
      expect(shows()).toEqual([true, true, "Second", false, []]);
      waiting[0](said);
      await settle();
      expect(shows()).toEqual([true, true, "Second", false, []]);
      // nor does it end the wait of one that is sent meanwhile
      go();
      work.handoff.sheet.close();
      open("Third");
      go();
      waiting[1](said);
      await new Promise((done) => setTimeout(done, 0));
      expect(shows()).toEqual([true, true, "Third", true, []]);
      waiting[2]({ ok: true, created_id: 98 });
      await settle();
      expect(shows()).toEqual([false, false, "", false, []]);
      // and what was left goes no further: its tab gets no note
      const opens = { type: "new_claude_tab", session: 7 };
      expect(took()).toEqual([opens, opens, opens, { type: "claude_prompt", tab_id: 98, text: "Third" }]);
    }
  });

  test("a pi tab that opens after its sheet was left is not focused", async () => {
    for (const again of [false, true]) {
      let answer!: (said: any) => void;
      answers.pi_tab_open = new Promise((done) => (answer = done));
      setUi({ handoff_open: true });
      work.handoff.target.set_value("pi");
      last(named("FormSheet")[0], "on_submit")(cx);
      draw();
      work.handoff.sheet.close();
      if (again) setUi({ handoff_open: true });
      answer({ ok: true, created_id: 98 });
      await settle();
      expect(took().map((one) => one.type)).toEqual(["pi_tab_open"]);
      expect(work.handoff.sheet.shown).toBe(again);
    }
  });

  test("goes on from the session it was opened for", async () => {
    setUi({ handoff_open: true });
    put({ desk: { current_session: 0 } });
    work.handoff.target.set_value("claude");
    await submit("FormSheet", "Hand off");
    expect(took()).toEqual([{ type: "new_claude_tab", session: 7 }]);
  });

  test("without a session nobody can take it", () => {
    start({ desk: {} });
    setUi({ handoff_open: true });
    expect(last(named("FormSheet")[0], "submit_disabled")).toBe(true);
  });
});

describe("what draws it again", () => {
  const again = (change: () => void) => ((refreshed = 0), change(), refreshed);

  test("nothing of the other panels", () => {
    putPanes(SPLIT);
    for (const slice of ["jobs", "notifications", "atlas", "navigation", "status", "mods"]) expect([slice, again(() => put({ [slice]: { items: [1] } }))]).toEqual([slice, 0]);
    expect(again(() => put({ settings: { theme: "warm", harnesses: [] } }))).toBe(0);
    expect(again(() => setUi({ palette_open: true, dry_dock_open: true, ide_tab: "search" }))).toBe(0);
  });

  test("nothing of other sessions, or of what it does not show of its own", () => {
    const other = { id: 8, title: "Other" };
    expect(again(() => put({ sessions: { open: [{ ...SESSION, shown_at: 99, tokens: 5 }, other] } }))).toBe(0);
    expect(again(() => putTab(90, { title: "changed" }))).toBe(0);
    expect(again(() => put((s: any) => ({ panes: { sessions: [...s.panes.sessions, { ...ONE, session: 8 }] } })))).toBe(0);
  });

  test("what it does show", () => {
    for (const change of [() => putSession({ title: "New" }), () => putTab(71, { dirty: true }), () => putPanes(SPLIT), () => setUi({ ide_open: true })]) expect(again(change)).toBeGreaterThan(0);
  });
});

test("each harness has Deckhand's own icon", () => {
  const own = readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""));
  for (const harness of ["pi", "claude", "codex", "agy", "copilot"]) expect(own).toContain(iconOf({ kind: "claude", harness }));
});

test("ids are said once, so no two controls share a state", () => {
  putPanes(SPLIT);
  const ids = draw().flatMap((one) => (one.component === "div" ? [last(one, "id")] : ["Button", "IconButton", "Surface", "SegmentedControl"].includes(one.component) ? [one.args[0]] : [])).filter(Boolean);
  expect(ids.filter((id, i) => ids.indexOf(id) !== i)).toEqual([]);
});
