// The IDE drawer and the overlays, over the window's own store and a `deckhand-ui` that writes down
// what it is told. Every command they send is held to the core's own list as it is sent. The real runtime
// loads them in `cargo test -p deckhand-shell -- check` and `deckhand check`.

import { afterAll, beforeAll, beforeEach, describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { Background, all, load } from "./load";

const [lib] = (await load({}, "lib/store.js")) as [typeof import("../lib/store.js")];
const { applyViewDelta, applyViewFull, store } = lib;
const ROOT = new URL("..", import.meta.url).pathname;
const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
const KIT = read("types/deckhand-ui.d.ts");
const DECKHAND = read("types/deckhand.d.ts");
const PROTOCOL = read("../../docs/PROTOCOL.md");
const SCRIPTS = ["ide/main.js", "ide/model.js", "ide/tree.js", "ide/explorer.js", "ide/ops.js", "ide/checkouts.js", "ide/git.js", "ide/git_model.js", "ide/history.js", "ide/search.js", "ide/outline.js", "ide/open.js", "overlays/main.js", "overlays/find.js", "overlays/model.js", "overlays/recent.js"];
const COMPONENTS = [...KIT.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);
const STATES = [...KIT.matchAll(/export const (\w+State): \{ \(/g)].map(([, name]) => name);

// ---- the core's commands ----

const COMMANDS = new Map(
  [...DECKHAND.matchAll(/^    "([\w.]+)": \{(.*)\};$/gm)].map(([, type, fields]) => [type, [...fields.matchAll(/"(\w+)"(\??):/g)].map(([, name, optional]) => ({ name, optional: optional === "?" }))]),
);
/** What the core has beyond the released schema the types are made from; docs/PROTOCOL.md has to say so. */
const SINCE: Record<string, string[]> = {
  changes_stage: ["status"],
  changes_unstage: ["status"],
  changes_discard: ["status"],
  new_claude_session: ["harness"],
};

/** The window's own (provider.rs), which are no commands of the core's. */
const OWN: Record<string, string[]> = { save_and_rename: ["from", "to"], harness_install: ["item", "command"] };

function assertCommand({ type, ...args }: any) {
  if (OWN[type]) return expect(Object.keys(args)).toEqual(OWN[type]);
  const known = COMMANDS.get(type);
  if (!known && !SINCE[type]) throw new Error(`the core has no command ${type}`);
  const fields = [...(known ?? []).map((one) => one.name), ...(SINCE[type] ?? [])];
  for (const [name, value] of Object.entries(args)) {
    if (!fields.includes(name)) throw new Error(`${type} takes no ${name}`);
    if (value === undefined || Number.isNaN(value)) throw new Error(`${type} was sent ${name}: ${value}`);
  }
  for (const { name, optional } of known ?? []) if (!optional && !(name in args)) throw new Error(`${type} needs ${name}`);
}

// ---- the window ----

/** The icons in the window: its own, and the library's. Another name draws nothing. */
const ICONS = new Set([...read("tests/library-icons.txt").split("\n"), ...readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""))]);

function assertIcon(name: unknown) {
  if (!ICONS.has(name as string)) throw new Error(`no icon ${name} is built in`);
}

/** A handler as the window calls it: it may answer with a plain value alone, so not with a promise. */
const handler = (name: string, given: any) => (...args: any[]) => {
  const answer = given(...args);
  if (answer !== null && ["object", "function"].includes(typeof answer)) throw new Error(`${name} answers ${answer}`);
  return answer;
};

type Call = { name: string; args: any[] };
type Drawn = { component: string; args: any[]; calls: Call[] };

/** An element: every method is written down and gives it back; `when` runs its branch, as the real one. */
function element(component: string, args: any[]): any {
  const drawn: Drawn = { component, args, calls: [] };
  const icon = { Icon: 0, IconButton: 1, TreeRow: 2 }[component];
  if (icon !== undefined) assertIcon(args[icon]);
  const self: any = new Proxy({}, {
    get: (_, name) =>
      name === "drawn" ? drawn : (...given: any[]) => {
        if (name === "icon") assertIcon(given[0]);
        drawn.calls.push({ name: String(name), args: given.map((one) => (String(name).startsWith("on_") ? handler(String(name), one) : one)) });
        if (name === "when" && given[0]) given[1](self);
        return self;
      },
  });
  return self;
}

/** What was opened, in that order. */
let layers: any[] = [];

/** A state. One of a layer closes as the real one: its panel is drawn again, and hears of it after. */
function state(kind: string, args: any[]) {
  const heard: Record<string, ((event: any, cx: any) => void)[]> = {};
  const self: any = {
    kind, args, shown: false, dirty: false, items: [] as any[], options: [] as any[], focused: 0, on_close: undefined,
    current: kind === "SelectState" ? null : (args[1] ?? ""),
    value: () => self.current,
    set_value(value: string) {
      self.current = value;
      self.fire("change");
    },
    fire: (event: string) => (heard[event] ?? []).forEach((one) => one({}, cx)),
    focus: () => void self.focused++,
    select_all() {},
    on: (event: string, given: (event: any, cx: any) => void) => (heard[event] ??= []).push(handler(event, given)) > 0,
    set_items: (items: any[]) => void (self.items = items),
    set_options: (options: any[]) => void (self.options = options),
    open: () => void ((self.shown = true), (layers = [...layers.filter((one) => one !== self), self])),
    is_open: () => self.shown,
    set_dirty: (dirty: boolean) => void (self.dirty = dirty),
    leave(committed = false) {
      self.shown = self.dirty = false;
      last(named("FormModal", self)[0], "on_close")?.(committed, cx);
    },
    // with all that is over it, and not while one of those holds a draft: the user is asked about that
    close() {
      const over = layers.slice(layers.indexOf(self)).filter((one) => one.shown);
      if (over.every((one) => !one.dirty)) for (const one of over.reverse()) one.dismiss();
    },
    dismiss: () => queueMicrotask(() => self.shown && self.leave()),
    commit: () => (self.leave(true), true),
  };
  if (kind === "InputState") self.select_start = (length: number) => void (self.selected = self.current.slice(0, length));
  if (kind === "TreeState") {
    Object.assign(self, { is_focused: () => keyboard === self, focus: () => void (keyboard = self), leave: () => void (keyboard = null), bounds: () => ({ x: 10, y: 100, width: 300, height: 480, scrolled: 0 }) });
    Object.assign(self, { reveal: (row: number) => void (self.revealed = row), set_dragged: (paths: string[]) => void (self.dragged = paths) });
  }
  if (kind === "MenuState") {
    self.open = (items: any[], x: number, y: number) => {
      for (const { icon } of items) if (icon) assertIcon(icon);
      Object.assign(self, { shown: true, items, at: [x, y] });
    };
  }
  if (kind === "RowListState") rowList(self);
  if (kind === "PaletteState") {
    // (gpui-shell's own limit)
    const taken = (items: any[]) => {
      if (items.reduce((sum, one) => sum + Object.keys(one).length, 0) > 1024) throw new RangeError("component delegate objects contain too many keys");
      return items;
    };
    Object.assign(self, { query: "", settled: 0, settle: () => void self.settled++, set_query: (text: string) => void (self.query = text) });
    self.set_items = (items: any[]) => void (self.items = taken(items));
    self.append = (items: any[]) => void (self.items = [...self.items, ...taken(items)]);
  }
  // the palette has no way to be closed from a script
  if (kind === "PaletteState") for (const name of ["close", "dismiss"]) delete self[name];
  return self;
}

/** Its rows, which of them is selected, and what opening one tells the panel. */
function rowList(self: any) {
  Object.assign(self, { rows: [], chosen: null, folded: new Set() });
  self.selected = () => self.chosen;
  self.select = (id: string | null) => void (self.chosen = self.rows.some((one: any) => one.id === id) ? id : null);
  // (gpui-shell's own limit)
  const taken = (rows: any[]) => {
    if (rows.reduce((sum, one) => sum + Object.keys(one).length, 0) > 1024) throw new RangeError("component delegate objects contain too many keys");
    return rows;
  };
  self.set_rows = (rows: any[]) => void ((self.rows = taken(rows)), rows.some((one) => one.id === self.chosen) || (self.chosen = null));
  self.append = (rows: any[]) => void (self.rows = [...self.rows, ...taken(rows)]);
  self.step = (by: number, headings = false) => {
    let heading = "";
    const shown = self.rows.filter((one: any) => (one.heading && (heading = one.id), one.heading || !self.folded.has(heading)));
    let at = shown.findIndex((one: any) => one.id === self.chosen);
    if (at < 0 && by < 0) at = 0;
    for (let i = 0; i < shown.length; i++) {
      at = (at + by + shown.length) % shown.length;
      if (headings || !shown[at].heading) return (self.chosen = shown[at].id);
    }
    return null;
  };
  self.open_selected = (aside = false) => last(named("RowList", self)[0], "on_open")(self.chosen ?? self.step(1), aside, cx);
  self.fold_all = (folded: boolean) => void (self.folded = new Set(folded ? self.rows.filter((one: any) => one.heading).map((one: any) => one.id) : []));
  self.set_buttons = (buttons: any[]) => void (self.buttons = buttons);
  const under = (id: string) => {
    const at = self.rows.findIndex((one: any) => one.id === id);
    const next = self.rows.findIndex((one: any, i: number) => i > at && one.heading);
    return self.rows[at]?.heading ? self.rows.slice(at, next < 0 ? undefined : next) : self.rows.slice(at, at + 1);
  };
  self.set_off = (id: string, off: boolean) => under(id).forEach((one: any) => one.acts && (one.off = off));
  self.remove = (id: string) => {
    const gone = under(id);
    self.rows = self.rows.filter((one: any) => !gone.includes(one));
    self.rows = self.rows.filter((one: any, i: number, rows: any[]) => !one.heading || (rows[i + 1] && !rows[i + 1].heading));
  };
}

const timers = new Set<() => void>();
/** When each of them is due, by the clock the panels read. */
const dues = new Map<() => void, number>();
let now = 0;
const clock = Date.now;
beforeAll(() => void (Date.now = () => now));
afterAll(() => void (Date.now = clock));
/** Lets the time go by: what is due in it runs then. */
async function pass(ms: number) {
  for (const until = now + ms; ; ) {
    const [next] = [...timers].filter((run) => dues.get(run)! <= until).sort((a, b) => dues.get(a)! - dues.get(b)!);
    now = next ? Math.max(now, dues.get(next)!) : until;
    if (!next) return settle();
    if (timers.delete(next)) next();
    await settle();
  }
}
/** What the view does again and again. */
let ticks: (() => void)[] = [];
/** The next time it does. */
const poll = () => {
  now += 4000;
  for (const run of ticks) run();
};
/** How often it asked to be drawn. */
let notified = 0;
let copied = "";
let keyboard: any = null;
const cx = {
  theme: () => ({ colors: { primary: "primary", surface: "surface" } }),
  notify: () => void notified++,
  write_to_clipboard: (text: string) => void (copied = text),
  stop_propagation() {},
  spawn: (body: any) => body(cx),
  /** The one that took the keyboard last has it. */
  focus_handle() {
    const own = { focus: () => void (keyboard = own), is_focused: () => keyboard === own };
    return own;
  },
  timer: {
    every: (_: number, run: any) => (ticks.push(() => void run(cx)), { cancel() {} }),
    after(ms: number, handler: any) {
      const run = () => handler(cx);
      if (ms === 0) {
        const mine = view; // the next turn, unless its view went by then
        return void setImmediate(() => view === mine && run());
      }
      timers.add(run);
      dues.set(run, now + ms);
      return { cancel: () => timers.delete(run) };
    },
  },
};

const sent: any[] = [];
const ran: string[] = [];
const toasts: any[][] = [];
let answers: Record<string, (request: any) => any> = {};
const setUi = (partial: any) => store.setState((s: any) => ({ ui: Object.fromEntries(Object.entries({ ...s.ui, ...partial }).filter(([, value]) => value != null)) }));

/** Every `watch()` of the view on test. As the window's, each keeps its value and hears of every change, on screen or not. */
let watching: { select: (state: any) => any; equality: (a: any, b: any) => boolean; value: any }[] = [];
let redraws = 0;
let telling = false;
store.subscribe((state) => {
  // the watches after it would hear of the changes in the wrong order
  if (telling) throw new Error("the store is changed from within a watch");
  telling = true;
  try {
    for (const one of watching) {
      const next = one.select(state);
      if (one.equality(one.value, next)) continue;
      one.value = next;
      redraws++;
    }
  } finally {
    telling = false;
  }
});
function watch(select: any, equality = Object.is) {
  const one = { select, equality, value: select(store.getState()) };
  watching.push(one);
  return { get value() { return one.value; } };
}

const made = (names: string[], make: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => make(name, args) }]));
/** What the Mac's folder chooser is answered with. */
let chosen: string | null = null;
/** The files on the clipboard. */
let board: string[] = [];
let stamps: (path: string) => any = () => null;
/** What the panels looked up in the files, and what each is told: `null` is its end. */
type Look = { request: any; stopped: boolean; say: (said: any) => void };
let looks: Look[] = [];
/** What git says of a checkout, by the kind of the question; nothing, where a test does not say. */
let gitSays: Record<string, (request: any) => any> = {};
let gitLooks: Look[] = [];
/** What the user had git do, and what each is told. */
let gits: Look[] = [];
const ofGit = (request: any) => {
  const own: Look = { request, stopped: false, say() {} };
  gitLooks.push(own);
  const said = gitSays[request.type]?.(request);
  return { next: async () => said ?? null, stop: () => void (own.stopped = true) };
};
const look = (request: any) => (String(request.type).startsWith("git_") ? ofGit(request) : follow(looks, request));
function follow(all: Look[], request: any) {
  const [told, heard]: [any[], ((said: any) => void)[]] = [[], []];
  const say = (said: any) => void (heard.shift() ?? ((one: any) => told.push(one)))(said);
  const own: Look = { request, stopped: false, say };
  all.push(own);
  return { next: () => new Promise((done) => (own.stopped ? done(null) : told.length > 0 ? done(told.shift()) : heard.push(done))), stop: () => void ((own.stopped = true), heard.splice(0).forEach((one) => one(null))) };
}
/** What was asked to be replaced, and what the panel is told of it. */
let replaces: Look[] = [];
const WINDOW = {
  replace: (request: any) => follow(replaces, request),
  store,
  copyFiles: (paths: string[]) => void (board = [...paths]),
  copiedFiles: async () => board,
  fileStamps: async (paths: string[]) => paths.map((path) => stamps(path)),
  setUi,
  look,
  git: (request: any) => follow(gits, request),
  pickFolder: async () => chosen,
  Surface: { new: (...args: any[]) => element("Surface", args) },
  watch,
  run: (id: string) => void ran.push(id),
  toast: (...args: any[]) => void toasts.push(args),
  async command(request: any) {
    assertCommand(request);
    sent.push(request);
    return answers[request.type]?.(request) ?? { ok: true };
  },
};

const [{ default: Ide }, { default: Overlays }, { changeGroups, folderOf, repoRoot, uncommitted }, { Ops }, { pathsToType }, model, { machineRows }, { EDITOR_KEYS }] = await load(
  { "gpui-kit": { Background, View: class {}, div: () => element("div", []) }, "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) }, deckhand: WINDOW, "../../lib/store.js": lib },
  "panels/ide/main.js", "panels/overlays/main.js", "panels/ide/model.js", "panels/ide/ops.js", "lib/paths.js", "panels/overlays/model.js", "panels/overlays/machines.js", "panels/settings/shortcuts.js",
);


let view: any;
const draw = () => all(view.render(cx));
const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
const last = (one: Drawn | undefined, method: string) => one?.calls.findLast((call) => call.name === method)?.args[0];
const button = (id: string) => [...named("Button", id), ...named("IconButton", id)][0];
const press = (id: string) => last(button(id), "on_click")({}, cx);
const row = (label: string) => named("Row").find((one) => last(one, "label") === label)!;
const titles = () => named("EmptyState").map((one) => one.args[0]);
/** Lets everything that was sent be answered, and what follows from it be drawn. */
async function settle() {
  for (let i = 0; i < 6; i++) {
    view.render(cx);
    await new Promise((done) => setImmediate(done));
  }
}
async function typed() {
  for (const run of [...timers]) timers.delete(run) && run();
  await settle();
}
const of = (type: string) => sent.filter((one) => one.type === type);

/** Nothing on screen may share a state: two controls would write one text. */
function mountedOnce() {
  const states = draw().flatMap((one) => [one.args, ...one.calls.map((call) => call.args)].flat()).filter((given) => STATES.includes(given?.kind));
  expect(states.filter((one, i) => states.indexOf(one) !== i).map(({ kind, args }) => [kind, ...args])).toEqual([]);
}

// ---- a desk ----

const REPO = "/work/deckhand";
const PROJECT = { id: 1, display: "deckhand", machine: 0, missing: false, hidden: false, group: "projects", cwd: REPO };
const HARNESSES = [
  { id: "pi", name: "pi", installed: true, pending: false, state: "ok", version: "1.2.0" },
  { id: "claude", name: "Claude Code", installed: true, pending: false, state: "too_old", version: "2.0" },
  { id: "codex", name: "Codex", installed: false, pending: false, state: "missing", version: "" },
  { id: "agy", name: "Antigravity", installed: true, pending: false, state: "ok", version: "1.5.25" },
  { id: "copilot", name: "Copilot", installed: false, pending: true, state: "unchecked", version: "" },
];
const SESSIONS = [
  { id: 7, project: 1, title: "Port the renderer", agent: "pi", home: false, shown_at: 9, active_tab: 70, pi_session_id: "pi-7" },
  { id: 8, project: 1, title: "Fix the handshake", agent: "claude", harness: "codex", home: false, shown_at: 5, active_tab: 80, pi_session_id: "cl-8" },
  { id: 2, project: 0, title: "Atlas", agent: "pi", home: true, shown_at: 99, active_tab: 20 },
];
const VISIBLE = [
  { path: REPO, rel: "", name: "deckhand", dir: true, expanded: true },
  { path: `${REPO}/src`, rel: "src", name: "src", dir: true, expanded: false },
  { path: `${REPO}/README.md`, rel: "README.md", name: "README.md" },
  { path: `${REPO}/out.log`, rel: "out.log", name: "out.log", ignored: true },
];
const CHANGED = [
  { path: "src/a.rs", status: "M", scope: "uncommitted", staged: true, unstaged: true, binary: false, additions: 3, deletions: 1 },
  { path: "src/gone.rs", status: "D", scope: "uncommitted", staged: false, unstaged: true, binary: false, additions: 0, deletions: 8 },
  { path: "new.md", status: "untracked", scope: "uncommitted", staged: false, unstaged: true, untracked: true, binary: false, additions: 9, deletions: 0 },
  { path: "old.rs", status: "A", scope: "committed", staged: false, unstaged: false, binary: false, additions: 1, deletions: 0 },
];
const FILES = {
  filter: "", hide_ignored: false, root: REPO, page: 0, pages: 1, visible: VISIBLE, entries: [], search_results: [],
  worktrees: [{ path: REPO, branch: "main", current: true }],
  changes: { repos: [{ tab_id: 30, root: REPO }], selected: 30, root: REPO, loading: false, error: "", files: CHANGED },
};
const VIEWS = {
  workspaces: { selected: 1, items: [PROJECT], recent_folders: [] },
  sessions: { current: 7, open: SESSIONS },
  desk: { left_tab: "files", session_project: 1, current_session: 7 },
  navigation: { focus_widget: "" },
  settings: { last_harness: "claude", harnesses: HARNESSES },
  files: FILES,
  docs: { items: [{ tab: 41, kind: "editor", name: "lib.rs", dirty: true }, { tab: 30, kind: "changes", name: "" }] },
};
const NOTHING = { workspaces: { items: [], recent_folders: [] }, files: { worktrees: [], changes: { repos: [], selected: 0, files: [] } }, desk: { left_tab: "files" }, sessions: { open: [] } };

let rev = 1;
const show = (views: any) => applyViewDelta({ type: "view.delta", rev: ++rev, views } as any);
const start = (View: any, ui: any = {}, views: any = VIEWS) => {
  [watching, layers, ticks] = [[], [], []];
  store.setState({ rev: null, ui: {} } as any);
  if (views) applyViewFull({ type: "view.full", rev: ++rev, views } as any);
  setUi(ui);
  view = new View();
  view.init(undefined, cx);
};

beforeEach(() => {
  sent.length = ran.length = toasts.length = 0;
  timers.clear();
  now += 60_000;
  answers = {};
  board = [];
  stamps = () => null;
  keyboard = null;
  looks = [];
  replaces = [];
  gits = [];
  gitSays = {};
  gitLooks = [];
});

describe("the panels' files", () => {
  test("each names its slot, which the layout has", () => {
    expect(JSON.parse(read("panels/ide/panel.json"))).toEqual({ slot: "ide", order: 0 });
    expect(JSON.parse(read("panels/overlays/panel.json"))).toEqual({ slot: "overlays", order: 0 });
    const layout = JSON.parse(read("layouts/main.json"));
    expect(JSON.stringify(layout.root)).toContain('{"slot":"ide","when":"ui.ide_open"');
    expect(layout.layers.at(-1)).toEqual({ slot: "overlays" });
  });

  test("the scripts keep to the kit, with no exception", () => {
    for (const script of SCRIPTS) {
      expect([script, lint(read(`panels/${script}`), script)]).toEqual([script, []]);
      expect(read(`panels/${script}`)).not.toContain("kit-lint-allow");
    }
  });

  test("every command they name is the core's; what the types lack, the protocol has", () => {
    const names = SCRIPTS.flatMap((script) => [...read(`panels/${script}`).matchAll(/\btype: "(\w+)"/g)].map(([, type]) => type));
    expect(new Set(names).size).toBeGreaterThan(25);
    const looked = ["search", "files", "symbols", "git_state", "git_branches", "git_name", "git_log", "git_commit"]; // `look`'s, which are no commands
    expect(names.filter((type) => !COMMANDS.has(type) && !SINCE[type] && !OWN[type] && !looked.includes(type))).toEqual([]);
    for (const [type, fields] of Object.entries(SINCE)) {
      const said = PROTOCOL.split("\n").filter((line) => line.includes(`\`${type}\``)).join("\n");
      expect([type, fields.filter((field) => !new RegExp(`[\`"]${field}[\`"]`).test(said))]).toEqual([type, []]);
      // once the types have it, it leaves this list
      expect([type, fields.filter((field) => COMMANDS.get(type)?.some((one) => one.name === field))]).toEqual([type, []]);
    }
  });
});

describe("the explorer", () => {
  const open = async (views: any = VIEWS) => {
    start(Ide, { ide_open: true, ide_tab: "explorer" }, views);
    await settle();
  };

  test("the header names the checkout, closes, and has the tab `ui` says", async () => {
    await open();
    expect(named("Text", "deckhand")).toHaveLength(1);
    expect(last(button("ide-checkout"), "label")).toBe("main");
    const tabs = () => named("Tabs", "ide-tabs")[0];
    expect(tabs().args[1]).toEqual(["Explorer", "Changes 3", "History", "Search"]);
    last(tabs(), "on_select")(3, cx);
    expect([store.getState().ui.ide_tab, last(tabs(), "index")]).toEqual(["search", 3]);
    press("ide-close");
    expect(store.getState().ui.ide_open).toBe(false);
  });

  test("all four IDE views stay reachable at minimum width, with the same selection after resizing", async () => {
    await open();
    setUi({ ide_width: 300 }); // saved width, squeezed by the rest of the window
    const resize = (width: number) => last(draw().find((one) => last(one, "on_size_change")), "on_size_change")({ width, height: 480 }, cx);
    resize(230);
    expect(button("ide-view-search").args[2]).toBe("Search");
    resize(200);
    for (const tab of ["changes", "history", "tree", "search"]) {
      press(`ide-view-${tab}`);
      expect(store.getState().ui.ide_tab).toBe(tab);
      expect(last(button(`ide-view-${tab}`), "selected")).toBe(true);
    }
    resize(300);
    expect(last(named("Tabs", "ide-tabs")[0], "index")).toBe(3);
    resize(200);
    expect(last(button("ide-view-search"), "selected")).toBe(true);
  });

  test("git's word is on the files, and on the folders they are in, by their path from the repository", async () => {
    for (const root of [REPO, `${REPO}/src`]) {
      answers.list_dir = ({ path }) => ({ ok: true, data: { hash: path, entries: path === REPO ? [{ name: "src", kind: "dir" }, { name: "new.md", kind: "file" }] : [{ name: "a.rs", kind: "file" }, { name: "same.rs", kind: "file" }] } });
      await open({ ...VIEWS, files: { ...FILES, root, worktrees: [], changes: { ...FILES.changes, root: REPO, files: CHANGED } } });
      const marks = named("TreeRow").map((one) => [one.args[1], last(one, "letter"), last(one, "ink"), one.calls.some((call) => call.name === "dot")]);
      expect(marks).toEqual(root === REPO ? [["src", undefined, "warning", true], ["new.md", "?", "success", false]] : [["a.rs", "M", "warning", false], ["same.rs", undefined, undefined, false]]);
    }
  });

  test("says what there is when there are no files to draw", async () => {
    answers.list_dir = () => new Promise(() => {});
    await open();
    expect(titles()).toEqual(["Reading the files…"]);
    show(NOTHING);
    expect(titles()).toEqual(["No project is open"]);
    press("ide-add");
    expect(store.getState().ui.new_menu_open).toBe(true);
  });
});

describe("the outline", () => {
  const FILE = [{ id: 41, kind: "editor", title: "lib.rs", set: "ide", session: 7 }, { id: 42, kind: "markdown", title: "a.md", set: "ide", session: 7 }, { id: 70, kind: "pi", title: "pi", session: 7 }];
  const on = (active_tab: number) => ({ ...VIEWS, tabs: { items: FILE }, desk: { ...VIEWS.desk, active_tab } });
  const symbol = (name: string, line: number, depth = 0) => ({ name, kind: "fn", line, column: 4, depth });
  const say = async (said: any) => (looks.at(-1)!.say(said), await settle());
  const list = () => named("RowList")[0]?.args[0];
  const open = async (active_tab = 41, ui: any = {}) => {
    start(Ide, { ide_open: true, ide_tab: "tree", ...ui }, on(active_tab));
    await settle();
  };

  test("lists the symbols of the file on screen and marks the one the cursor is in", async () => {
    await open();
    expect(looks.map((one) => one.request)).toEqual([{ type: "symbols", tab: 41 }]);
    expect(list()).toBeUndefined(); // nothing for a file that has none, or not yet
    await say({ symbols: [symbol("Thing", 3), symbol("new", 9, 1)], at: 1 });
    expect([list().rows, list().chosen]).toEqual([[{ id: "0", label: "Thing" }, { id: "1", label: "new", depth: 1 }], "1"]);
    await say({ at: 0 });
    expect(list().chosen).toBe("0");
    await say({ at: null });
    expect(list().chosen).toBeNull();
    last(named("RowList")[0], "on_open")("1", false, cx);
    expect(sent.at(-1)).toEqual({ type: "goto", tab_id: 41, line: 9, col: 4 });
  });

  test("goes with the file on screen: an older one says nothing more, and a row of it goes nowhere", async () => {
    await open();
    const first = looks.at(-1)!;
    await say({ symbols: Array.from({ length: 2000 }, (_, i) => symbol(`f${i}`, i + 1)), at: null });
    expect(list().rows).toHaveLength(2000);
    show(on(42));
    await settle();
    expect([first.stopped, looks.at(-1)!.request.tab, list().rows.length]).toEqual([true, 42, 2000]);
    sent.length = 0;
    last(named("RowList")[0], "on_open")("5", false, cx);
    expect(sent.filter((one) => one.type === "goto" || one.type === "markdown_scroll")).toEqual([]);
    await say({ symbols: [symbol("Install", 12)], at: null });
    last(named("RowList")[0], "on_open")("0", false, cx);
    expect(sent.at(-1)).toEqual({ type: "markdown_scroll", tab_id: 42, line: 12 });
    // a terminal has none, and while the drawer shows its changes nothing is followed
    show(on(70));
    await settle();
    expect([list(), looks.at(-1)!.stopped, looks.length]).toEqual([undefined, true, 2]);
    show(on(41));
    setUi({ ide_tab: "changes" });
    await settle();
    expect(looks).toHaveLength(2);
    setUi({ ide_tab: "tree" });
    await settle();
    expect(looks.at(-1)!.request.tab).toBe(41);
  });

  test("folds, and stays so", async () => {
    await open();
    await say({ symbols: [symbol("a", 1)], at: 0 });
    press("outline-fold");
    expect([list(), button("outline-fold").args[1]]).toEqual([undefined, "chevron-right"]);
    setUi({ ide_open: false });
    await settle();
    setUi({ ide_open: true });
    await settle();
    await say({ symbols: [symbol("a", 1)], at: 0 });
    expect(list()).toBeUndefined();
    press("outline-fold");
    expect(list().rows).toHaveLength(1);
  });
});

describe("the explorer's tree", () => {
  // the core streams a tree for its Files tab alone, and that tab puts the project's files in the session's place
  const DESK = { ...VIEWS.desk, left_tab: "sessions", current_session: 7 };
  const { visible, ...REST } = FILES;
  const BESIDE = { ...VIEWS, desk: DESK, files: { ...REST, root: "" } };
  const DIRS: Record<string, any[]> = {
    [REPO]: [{ name: "src", kind: "dir" }, { name: "README.md", kind: "file" }, { name: "out.log", kind: "file", ignored: true }],
    [`${REPO}/src`]: [{ name: "core", kind: "dir" }, { name: "main.rs", kind: "file" }],
    [`${REPO}/src/core`]: [{ name: "a.odin", kind: "file" }],
    "/work/site": [{ name: "index.html", kind: "file" }],
  };
  const open = async (views: any = BESIDE) => {
    answers.list_dir = ({ path, since }) => (since === path ? { ok: true, data: { path, hash: path, same: true } } : DIRS[path] ? { ok: true, data: { path, hash: path, entries: DIRS[path] } } : { ok: false, error: "no such folder" });
    answers.changes_list = () => ({ ok: true, data: { files: [] } });
    start(Ide, { ide_open: true, ide_tab: "tree" }, views);
    await settle();
  };
  const listed = () => named("TreeRow").map((one) => one.args[1]).filter(Boolean);
  const click = async (name: string) => (last(named("TreeRow").find((one) => one.args[1] === name), "on_click")({ modifiers: {}, click_count: 1 }, cx), settle());
  const filter = (text: string) => view.explorer.filter.set_value(text);

  test("lists the folders itself, and leaves the core's left tab as it is", async () => {
    await open();
    expect(sent[0]).toEqual({ type: "list_dir", path: REPO, ignored: true });
    expect(listed()).toEqual(["src", "README.md", "out.log"]);
    await click("src");
    await click("core");
    expect(listed()).toEqual(["src", "core", "a.odin", "main.rs", "README.md", "out.log"]);
    await click("README.md");
    expect(sent.at(-1)).toEqual({ type: "open_file", path: `${REPO}/README.md`, preview: true });
    await click("src");
    expect(listed()).toEqual(["src", "README.md", "out.log"]);
    await click("src"); // what was open in it is closed too
    press("files-collapse");
    expect(listed()).toHaveLength(3);
    expect(["set_left_tab", "files_expand", "files_collapse_all", "explorer_page"].flatMap(of)).toEqual([]);
    // the tab leads back to this one, not to the name that turns the core's on
    last(named("Tabs", "ide-tabs")[0], "on_select")(0, cx);
    expect(store.getState().ui.ide_tab).toBe("tree");
  });

  test("the second of two clicks waits for what the first one opened", async () => {
    await open();
    const waiting: ((said: any) => void)[] = [];
    answers.open_file = () => new Promise((done) => waiting.push(done));
    const row = named("TreeRow").find((one) => one.args[1] === "README.md");
    for (const click_count of [1, 2]) last(row, "on_click")({ modifiers: {}, click_count }, cx);
    await settle();
    const path = `${REPO}/README.md`;
    expect(of("open_file")).toEqual([{ type: "open_file", path, preview: true }]);
    waiting[0]({ ok: true });
    await settle();
    expect(of("open_file")).toEqual([{ type: "open_file", path, preview: true }, { type: "open_file", path }]);
    waiting[1]({ ok: true });
  });

  test("a folder that cannot be read stays shut, and says why", async () => {
    await open();
    answers.list_dir = () => ({ ok: false, error: "Can't open: permission denied" });
    await click("src");
    expect([toasts.at(-1), last(named("TreeRow").find((one) => one.args[1] === "src"), "folder")]).toEqual([["src: Can't open: permission denied", "warning"], false]);
  });

  test("asks again with what it knows, and at once after a change of its own", async () => {
    await open();
    sent.length = 0;
    view.explorer.asked("refresh");
    await settle();
    expect(of("list_dir")).toEqual([{ type: "list_dir", path: REPO, ignored: true, since: REPO }]);
    expect(listed()).toHaveLength(3);
    sent.length = 0;
    press("files-new-folder");
    await settle();
    view.explorer.name.set_value("lib");
    view.explorer.name.fire("submit");
    await settle();
    expect(sent.map((one) => one.type).slice(0, 2)).toEqual(["create_dir", "list_dir"]);
  });

  test("the filter finds files in all of the checkout, and an older answer is dropped", async () => {
    await open();
    const waiting: ((said: any) => void)[] = [];
    answers.find_files = () => new Promise((done) => waiting.push(done));
    filter("a");
    await typed();
    filter("a.od");
    await typed();
    expect([of("find_files").map(({ root, query }) => [root, query]), titles(), of("set_files_filter")]).toEqual([[[REPO, "a"], [REPO, "a.od"]], ["Reading the files…"], []]);
    waiting[1]({ ok: true, data: { paths: ["src/core/a.odin"], more: true } });
    waiting[0]({ ok: true, data: { paths: ["README.md"] } });
    await settle();
    expect([listed(), named("TreeRow", "file-more").length]).toEqual([["a.odin"], 1]);
    expect(last(named("TreeRow")[0], "note")).toBe("src/core");
    // a cold index is asked again
    filter("zzz");
    await typed();
    waiting[2]({ ok: true, data: { loading: true } });
    await settle();
    await typed();
    waiting[3]({ ok: true, data: { paths: [] } });
    await settle();
    expect(titles()).toEqual(["No file matches “zzz”"]);
    filter("");
    await typed();
    expect(listed()).toHaveLength(3);
  });

  test("while the core reads the files they are asked for again by one timer, and not beside it", async () => {
    await open();
    timers.clear();
    const waiting: ((said: any) => void)[] = [];
    answers.find_files = () => new Promise((done) => waiting.push(done));
    const reading = async (at: number) => (waiting[at]({ ok: true, data: { loading: true } }), settle());
    const tick = async () => (poll(), settle());
    filter("a");
    await typed();
    await reading(0);
    expect(timers.size).toBe(1);
    for (const _ of ["4s", "8s"]) await tick();
    expect([of("find_files").length, timers.size]).toEqual([1, 1]);
    // two that were sent before either was answered leave one timer
    await typed();
    await tick();
    expect(of("find_files")).toHaveLength(3);
    await reading(1);
    await reading(2);
    expect(timers.size).toBe(1);
    // other words, and another checkout, end the wait for the ones before
    const [old] = timers;
    filter("b");
    for (const run of [...timers]) if (run !== old) timers.delete(run) && run();
    await settle();
    expect([timers.has(old), of("find_files").at(-1).query]).toEqual([false, "b"]);
    await reading(3);
    expect(timers.size).toBe(1);
    show({ files: { ...BESIDE.files, worktrees: [{ path: "/work/site", branch: "gh-pages", current: true }] } });
    await settle();
    expect([timers.size, of("find_files").at(-1).root]).toEqual([0, "/work/site"]);
  });

  test("files that changed are read again at once, and not while the drawer is shut", async () => {
    await open();
    for (const [n, ide_open, read] of [[1, true, true], [1, true, false], [2, false, false]] as const) {
      sent.length = 0;
      now += 4000;
      setUi({ files_touched: n, ide_open });
      await settle();
      expect([n, of("list_dir").length > 0]).toEqual([n, read]);
    }
  });

  // each `list_dir` has the core read a folder and ask git about it, on the one thread it does everything on
  test("a storm of changes is a handful of readings, one at a time with a rest between them, and the last state shows", async () => {
    await open();
    const folders = Array.from({ length: 10 }, (_, i) => `d${i}`);
    let [files, going, most] = [0, 0, 0];
    const waves: { from: number; to: number }[] = [];
    answers.list_dir = ({ path }) => {
      if (going++ === 0) waves.push({ from: now, to: NaN });
      most = Math.max(most, going);
      const entries = path === REPO ? folders.map((name) => ({ name, kind: "dir" })) : [{ name: `f${files}`, kind: "file" }];
      return new Promise((done) => cx.timer.after(200, () => (--going === 0 && (waves.at(-1)!.to = now), done({ ok: true, data: { path, hash: `${files}`, entries } }))));
    };
    for (const name of folders) view.explorer.tree.open.add(`${REPO}/${name}`);
    view.explorer.asked("refresh");
    await pass(4000);
    waves.length = most = 0;
    for (files = 1; files <= 2000; files++) {
      if (files % 40 === 0) await pass(60); // 3 s of it
      setUi({ files_touched: files });
    }
    const last = --files;
    await pass(2000);
    expect(waves.length).toBeGreaterThan(1);
    expect([waves.length <= 6, most]).toEqual([true, 11]);
    for (const [i, { from }] of waves.entries()) if (i > 0) expect(from - waves[i - 1].to).toBeGreaterThanOrEqual(500);
    expect(listed().filter((name) => name === `f${last}`)).toHaveLength(10);
  });

  test("what the user asks for while a reading is under way is one more after it, without the rest", async () => {
    await open();
    const waiting: (() => void)[] = [];
    answers.list_dir = ({ path }) => new Promise((done) => waiting.push(() => done({ ok: true, data: { path, hash: "", entries: [{ name: `n${waiting.length}`, kind: "file" }] } })));
    sent.length = 0;
    for (const _ of ["one", "two", "three"]) view.explorer.asked("refresh");
    await settle();
    expect(of("list_dir")).toHaveLength(1);
    waiting[0]();
    await settle();
    expect(of("list_dir")).toHaveLength(2);
    waiting[1]();
    await settle();
    expect([of("list_dir").length, listed()]).toEqual([2, ["n2"]]);
  });

  test("the branch is read again where git's own folder changed, not for every file", async () => {
    await open();
    const read = async (ui: any) => {
      now += 4000;
      gitLooks = [];
      setUi(ui);
      await settle();
      return gitLooks.filter((one) => one.request.type === "git_state").length;
    };
    expect([await read({ files_touched: 1 }), await read({ git_touched: 1 })]).toEqual([0, 1]);
  });

  test("what is found or listed again as it was draws nothing", async () => {
    const again = async () => {
      await settle();
      notified = 0;
      sent.length = 0;
      poll();
      await settle();
      return [sent.map((one) => one.type).filter((type) => type !== "changes_list"), notified];
    };
    await open();
    expect(await again()).toEqual([["list_dir"], 0]);
    answers.list_dir = ({ path }) => ({ ok: true, data: { path, hash: "", entries: DIRS[REPO] } }); // a folder of a core that has no `same`
    await again();
    expect(await again()).toEqual([["list_dir"], 0]);
    answers.list_dir = () => ({ ok: true, data: { hash: "", entries: [] } });
    expect(await again()).toEqual([["list_dir"], 1]);
    let paths = ["src/a.rs"];
    answers.find_files = () => ({ ok: true, data: { paths: [...paths] } });
    filter("a");
    await typed();
    expect(await again()).toEqual([["find_files"], 0]);
    paths = ["src/a.rs", "src/b.rs"];
    expect(await again()).toEqual([["find_files"], 1]);
  });

  test("another checkout is asked about at once, also while git's word on the one before is on its way", async () => {
    let answer!: (result: any) => void;
    answers.changes_list = ({ path }) => (path === REPO ? new Promise((done) => (answer = done)) : { ok: true, data: { root: path, files: [{ path: "b.rs", status: "M", scope: "uncommitted", staged: "none" }] } });
    start(Ide, { ide_open: true, ide_tab: "changes" }, { ...VIEWS, files: NOTHING.files });
    await settle();
    setUi({ ide_root: "/work/other" });
    await settle();
    answer({ ok: true, data: { root: REPO, files: [] } });
    await settle();
    expect(of("changes_list").map((one) => one.path)).toEqual([REPO, "/work/other"]);
    expect(named("Tabs", "ide-tabs")[0].args[1]).toEqual(["Explorer", "Changes 1", "History", "Search"]);
  });

  test("a Changes tab with nothing chosen in it has the list of changes beside it, until the user goes elsewhere", async () => {
    const tabs = (changes: any) => ({ files: { ...FILES, changes: { ...FILES.changes, ...changes } } });
    const tab = async () => (await settle(), store.getState().ui.ide_tab);
    answers.changes_list = () => ({ ok: true, data: { root: REPO, files: [] } });
    start(Ide, { ide_open: true, ide_tab: "tree" }, { ...VIEWS, ...tabs({ selected: 0, repos: [], files: [] }) });
    expect(await tab()).toBe("tree");
    show(tabs({ loading: true, files: [] })); // it opened, whoever asked for it
    expect(await tab()).toBe("tree");
    show(tabs({}));
    expect(await tab()).toBe("changes");
    setUi({ ide_tab: "tree" });
    show(tabs({ files: CHANGED.slice(1) }));
    expect(await tab()).toBe("tree");
    // of a clean checkout the first reading is all it waits for, and none once the user went to Search
    const again = async (...then: (() => void)[]) => {
      show(tabs({ selected: 0, files: [] }));
      setUi({ ide_tab: "tree" });
      show(tabs({ files: [] })); // not read yet
      for (const next of then) next();
      show(tabs({}));
      return tab();
    };
    const [reads, read] = [() => show(tabs({ loading: true, files: [] })), () => show(tabs({ loading: false, files: [] }))];
    expect(await again(reads)).toBe("changes");
    expect(await again(reads, read)).toBe("tree");
    expect(await again(reads, () => setUi({ ide_tab: "search" }), () => setUi({ ide_tab: "tree" }))).toBe("tree");
    // one that shows a file already asks for none
    show(tabs({ selected: 0 }));
    show(tabs({ files: CHANGED.map((file, i) => ({ ...file, selected: i === 0 })) }));
    expect(await tab()).toBe("tree");
  });

  test("git's word that is still being read is asked for again by one timer, without the files", async () => {
    await open({ ...BESIDE, files: { ...BESIDE.files, changes: { repos: [] } } }); // no Changes tab says it
    timers.clear();
    answers.changes_list = () => ({ ok: true, data: { files: [], loading: true } });
    sent.length = 0;
    for (const _ of ["4s", "8s"]) {
      poll();
      await settle();
      expect(timers.size).toBe(1);
    }
    sent.length = 0;
    await typed();
    expect([sent.map((one) => one.type), timers.size]).toEqual([["changes_list"], 1]);
  });

  test("Atlas, and a session of another machine, have no files here: none of an unrelated project are shown", async () => {
    const REMOTE = { ...SESSIONS[0], machine: 2, cwd: "/work/deckhand" };
    for (const [name, views] of Object.entries<any>({
      Home: { desk: { ...DESK, home_open: true, session_project: 0 }, sessions: { ...VIEWS.sessions, home: 2 } },
      "Home, before its session is there": { desk: { ...DESK, home_open: true, session_project: 0 }, sessions: { open: SESSIONS.slice(0, 2) } },
      "Atlas's session": { desk: { ...DESK, current_session: 2, session_project: 0 } },
      Atlas: { desk: { ...DESK, session_project: 0 }, atlas: { open: true } },
      "another machine": { desk: { ...DESK, session_project: 9 }, sessions: { open: [REMOTE] } },
    })) {
      await open({ ...BESIDE, ...views });
      expect([name, titles(), sent]).toEqual([name, ["No project is open"], []]);
    }
  });

  test("a folder that was asked for by its path is shown, until the drawer closes or another session comes", async () => {
    const root = () => store.getState().ui.ide_root;
    await open();
    setUi({ ide_root: "/work/site" });
    await settle();
    expect([listed(), named("Text", "site").length, root()]).toEqual([["index.html"], 1, "/work/site"]);
    // what else moves leaves it
    show({ sessions: { ...VIEWS.sessions, open: [...SESSIONS].reverse() }, workspaces: { ...VIEWS.workspaces, selected: 5 } });
    setUi({ ide_tab: "changes" });
    await settle();
    expect(root()).toBe("/work/site");
    setUi({ ide_open: false });
    await settle();
    expect(root()).toBeUndefined();
    setUi({ ide_open: true, ide_tab: "tree", ide_root: "/work/site" });
    await settle();
    expect(listed()).toEqual(["index.html"]);
    show({ desk: { ...DESK, current_session: 8 } });
    await settle();
    expect([root(), listed()]).toEqual([undefined, ["src", "README.md", "out.log"]]);
    // over Atlas too, which has no files of its own
    show({ desk: { ...DESK, home_open: true }, sessions: { ...VIEWS.sessions, home: 2 } });
    await settle();
    setUi({ ide_root: "/work/site" });
    await settle();
    expect(listed()).toEqual(["index.html"]);
  });

  test("another checkout is another tree; what cannot be read says why", async () => {
    await open();
    await click("src");
    show({ files: { ...BESIDE.files, worktrees: [{ path: "/work/site", branch: "gh-pages", current: true }] } });
    await settle();
    expect([listed(), last(button("ide-checkout"), "label")]).toEqual([["index.html"], "gh-pages"]);
    show({ files: { ...BESIDE.files, worktrees: [{ path: "/work/gone", branch: "x", current: true }] } });
    await settle();
    expect([titles(), last(named("EmptyState")[0], "description")]).toEqual([["The files could not be read"], "no such folder"]);
    // a session in a folder without git is where it says
    show({ files: { ...BESIDE.files, worktrees: [] }, sessions: { open: [{ ...SESSIONS[0], cwd: "/work/site" }] } });
    await settle();
    expect([listed(), button("ide-checkout")]).toEqual([["index.html"], undefined]);
  });

  test("ignored files go and come with the switch", async () => {
    await open();
    answers.set_files_hide_ignored = ({ hide }) => (show({ files: { ...BESIDE.files, hide_ignored: hide } }), { ok: true });
    press("files-more");
    last(named("ContextMenu")[0], "on_run")("ignored", cx);
    await settle();
    expect(of("list_dir").at(-1)).toEqual({ type: "list_dir", path: REPO, ignored: false });
  });
});

describe("the checkouts", () => {
  const TREES = [{ path: REPO, branch: "main", current: true, main: true }, { path: "/work/fix", branch: "fix/parser", dirty: 2, ahead: 1 }, { path: "/work/old", branch: "", missing: true }, { path: "/work/bare", bare: true }];
  const menu = (which: "menu" | "more" = "menu") => view.checkouts[which];
  const ids = (which: "menu" | "more" = "menu") => menu(which).items.filter((one: any) => !one.disabled).map((one: any) => one.id);
  const choose = async (id: string, which: "menu" | "more" = "menu") => {
    expect([menu(which).shown, ids(which)]).toEqual([true, expect.arrayContaining([id])]);
    menu(which).shown = false;
    last(named("CommandPalette", menu(which))[0], "on_run")(id, cx);
    await settle();
    return sent.splice(0);
  };
  const ask = async (more: any = {}, desk: any = {}) => {
    start(Ide, { ide_open: true, ide_tab: "changes" }, { ...VIEWS, desk: { ...VIEWS.desk, current_session: 7, ...desk }, files: { ...FILES, worktrees: TREES, ...more } });
    await settle();
    sent.length = 0;
    press("ide-checkout");
    await settle();
  };

  test("the drawer goes to another one", async () => {
    await ask();
    const item = (id: string) => menu().items.find((one: any) => one.id === id);
    expect([item("switch:/work/fix").label, item("switch:/work/fix").detail, item("switch:/work/old").disabled]).toEqual(["fix/parser", "↑1 · 2 changed", true]);
    expect(menu().items.some((one: any) => one.id.includes("bare") || one.id === `switch:${REPO}`)).toBe(false);
    expect(await choose("switch:/work/fix")).toEqual([{ type: "files_set_root", path: "/work/fix" }]);
    await ask({ worktree_switchable: false });
    expect(ids().filter((id: string) => id.startsWith("switch:"))).toEqual([]);
  });

  test("a terminal, the changes, a session and the path are of this one", async () => {
    await ask();
    const run = async (id: string) => (await ask(), choose(id));
    expect(await run("terminal")).toEqual([{ type: "new_shell_tab", session: 7, cwd: REPO }]);
    expect(await run("changes")).toEqual([{ type: "changes_open", session: 7, path: REPO }]);
    expect(await run("session:pi")).toEqual([{ type: "worktree_session", project_id: 1, path: REPO }]);
    expect(await run("session:claude")).toEqual([{ type: "new_claude_session", project_id: 1, cwd: REPO }]);
    expect(await run("reveal")).toEqual([{ type: "reveal_in_finder", path: REPO }]);
    expect([await run("copy-path"), copied]).toEqual([[], REPO]);
    expect([await run("copy-branch"), copied]).toEqual([[], "main"]);
    await ask({}, { current_session: 0 });
    expect(ids()).not.toContain("terminal"); // it needs a session to be in
    expect(ids()).not.toContain("session:codex"); // it is not installed
  });

  test("the same is done in another one without going there", async () => {
    await ask();
    expect(ids().filter((id: string) => id.startsWith("more:"))).toEqual(["more:/work/fix"]);
    expect(await choose("more:/work/fix")).toEqual([]);
    expect(await choose("terminal", "more")).toEqual([{ type: "new_shell_tab", session: 7, cwd: "/work/fix" }]);
  });

  test("a list that comes once the drawer closed, or shows another checkout, opens no menu", async () => {
    const trees = TREES.map(({ current, ...tree }) => tree);
    answers.changes_list = () => ({ ok: true, data: { files: [] } });
    for (const [name, leave] of Object.entries<() => void>({
      closed: () => setUi({ ide_open: false }),
      "closed and opened": () => (setUi({ ide_open: false }), setUi({ ide_open: true })),
      moved: () => show({ files: { ...FILES, worktrees: [], root: "/work/site" } }),
      "asked for by its path": () => setUi({ ide_root: "/work/site" }),
    })) {
      let answer: any;
      answers.list_worktrees = () => new Promise((done) => (answer = done));
      await ask({ worktrees: [], branch: "main" });
      leave();
      await settle();
      answer({ ok: true, data: { worktrees: trees } });
      await settle();
      expect([name, menu().shown]).toEqual([name, false]);
    }
    // of two that were asked for, the last one's
    const waiting: any[] = [];
    answers.list_worktrees = () => new Promise((done) => waiting.push(done));
    await ask({ worktrees: [], branch: "main" });
    press("ide-checkout");
    waiting[0]({ ok: true, data: { worktrees: [] } });
    await settle();
    expect(menu().shown).toBe(false);
    waiting[1]({ ok: true, data: { worktrees: trees } });
    await settle();
    expect([menu().shown, ids().includes("switch:/work/fix")]).toEqual([true, true]);
  });

  test("of a folder that was asked for by its path, they are its own, and so is what is done in one", async () => {
    answers.changes_list = () => ({ ok: true, data: { files: [] } });
    const SITE = { ...PROJECT, id: 5, display: "site", cwd: "/work/site", branch: "trunk" };
    answers.list_worktrees = () => ({ ok: true, data: { worktrees: [{ path: "/work/site", branch: "trunk", main: true }, { path: "/work/draft", branch: "draft" }] } });
    const on = async () => {
      start(Ide, { ide_open: true, ide_tab: "changes", ide_root: "/work/site" }, { ...VIEWS, workspaces: { ...VIEWS.workspaces, items: [PROJECT, SITE] }, desk: { ...VIEWS.desk, current_session: 7 }, files: { ...FILES, worktrees: TREES } });
      await settle();
      sent.length = 0;
      press("ide-checkout");
      await settle();
    };
    await on();
    expect([sent.splice(0), ids().filter((id: string) => id.startsWith("switch:"))]).toEqual([[{ type: "list_worktrees", path: "/work/site" }], ["switch:/work/draft"]]);
    expect(await choose("session:pi")).toEqual([{ type: "worktree_session", project_id: 5, path: "/work/site" }]);
    // to another of it: the core's checkout stays the session's own
    await on();
    sent.length = 0;
    expect((await choose("switch:/work/draft")).filter((one) => one.type === "files_set_root")).toEqual([]);
    expect([store.getState().ui.ide_root, last(button("ide-checkout"), "label")]).toEqual(["/work/draft", undefined]);
    // back to one of the session's: the core has it from there on
    setUi({ ide_root: "/work/fix" });
    await settle();
    press("ide-checkout");
    await settle();
    sent.length = 0;
    expect((await choose(`switch:${REPO}`))[0]).toEqual({ type: "files_set_root", path: REPO });
    expect(store.getState().ui.ide_root).toBeUndefined();
  });

  test("the core is asked for them where its view has none", async () => {
    answers.list_worktrees = () => ({ ok: true, data: { worktrees: TREES.map(({ current, ...tree }) => tree) } });
    await ask({ worktrees: [], branch: "main" });
    expect(sent).toEqual([{ type: "list_worktrees", path: REPO }]);
    expect(ids()).toContain("switch:/work/fix");
    expect(menu().items.some((one: any) => one.id === `switch:${REPO}`)).toBe(false);
  });
});

describe("the branch, and the other side", () => {
  const STATE = { root: REPO, branch: "main", head: "a1b2c3d", upstream: "origin/main", ahead: 0, behind: 0, target: "origin/main", unpushed: 0, remotes: ["origin"], why: null, doing: null, conflicts: 0, seen: { on: "refs/heads/main", at: "a1b2c3d", remote: "origin", upstream: { at: "1" } } };
  const { seen } = STATE;
  const branch = (name: string, more: any = {}) => ({ name, ref: `refs/${more.remote ? "remotes" : "heads"}/${name}`, commit: `c-${name}`, own: name, remote: null, here: false, tree: null, upstream: null, at: 1_700_000_000, subject: "a commit", merged: false, ...more });
  const open = async (state: any = {}, views: any = {}, ui: any = {}) => {
    gitSays.git_state = () => ({ state: { ...STATE, ...state } });
    start(Ide, { ide_open: true, ide_tab: "changes", ...ui }, { ...VIEWS, desk: { ...VIEWS.desk, current_session: 7 }, ...views });
    await settle();
  };
  const asked = () => gits.map((one) => one.request);
  const end = async (said: any) => (gits.at(-1)!.say({ state: STATE, ...said }), gits.at(-1)!.say(null), settle());
  const choose = async (palette: any, id: string) => {
    expect([palette.shown, palette.items.filter((one: any) => !one.disabled).map((one: any) => one.id)]).toEqual([true, expect.arrayContaining([id])]);
    palette.shown = false;
    last(named("CommandPalette", palette)[0], "on_run")(id, cx);
    await settle();
  };
  const told = () => named("FormModal", view.branch.telling)[0];
  const words = (one: Drawn) => one.calls.flatMap((call) => call.args).filter((arg) => arg?.drawn).flatMap(all).filter((drawn) => drawn.component === "Text").map((drawn) => drawn.args[0]);
  /** An agent of the session on screen that works in this checkout. */
  const AT_WORK = { sessions: { ...VIEWS.sessions, open: SESSIONS.map((one) => (one.id === 7 ? { ...one, cwd: `${REPO}/src`, working: true } : one)) } };

  test("one button does the next step, and it alone reaches the network", async () => {
    const step = async (state: any) => {
      await open(state);
      for (const tick of ticks) tick();
      await settle();
      expect(asked()).toEqual([]); // nothing by itself
      const next = button("git-next");
      if (!next) return null;
      press("git-next");
      const [request] = asked();
      gits = [];
      return [next.component === "Button" ? last(next, "label") : next.args[2], request.do];
    };
    expect(await step({})).toEqual(["Fetch: see what is new on origin, and change nothing here", "fetch"]);
    expect(await step({ behind: 2 })).toEqual(["Pull 2", "pull"]);
    expect(await step({ ahead: 3, unpushed: 3 })).toEqual(["Push 3", "push"]);
    expect(await step({ ahead: 3, unpushed: 3, behind: 1 })).toEqual(["Pull 1", "pull"]);
    expect(await step({ upstream: null, unpushed: null })).toEqual(["Publish", "push"]);
    expect(await step({ branch: null, upstream: null, target: null, unpushed: null })).toEqual(["Fetch: see what is new on origin, and change nothing here", "fetch"]);
    expect(await step({ head: null, upstream: null, target: null, unpushed: null, remotes: [], seen: { ...seen, remote: null } })).toBeNull();
    expect(await step({ doing: "rebase" })).toBeNull();
  });

  test("it says how far it is, it stops, and a second thing waits", async () => {
    await open({ unpushed: 1, ahead: 1 });
    press("git-next");
    gits[0].say({ progress: 40 });
    await settle();
    expect([named("Text", "Pushing 40%").length, button("git-next")]).toEqual([1, undefined]);
    view.branch.start(view.branch.state, { do: "fetch" });
    press("git-stop");
    expect(asked()).toEqual([{ do: "push", root: REPO, seen }, { do: "stop", root: REPO }]);
    gits[0].say({ ok: false, kind: "stopped", why: "Stopped", state: { ...STATE, unpushed: 1 } });
    gits[0].say(null);
    await settle();
    expect([toasts.at(-1), last(button("git-next"), "label")]).toEqual([["Stopped", "neutral"], "Push 1"]);
  });

  test("while an agent works in this checkout, what changes its files is asked about first", async () => {
    await open({ behind: 1 }, AT_WORK);
    press("git-next");
    expect([asked(), view.branch.asking.shown]).toEqual([[], true]);
    expect(named("ConfirmModal", view.branch.asking)[0].args[2]).toContain("“Port the renderer” is working");
    last(named("ConfirmModal", view.branch.asking)[0], "on_confirm")(cx);
    expect(asked()).toEqual([{ do: "pull", root: REPO, seen }]);
    // a push changes nothing here; nor does one that works in a checkout inside this one matter
    await open({ unpushed: 1 }, AT_WORK);
    press("git-next");
    expect(asked().at(-1)).toEqual({ do: "push", root: REPO, seen });
    await open({ behind: 1 }, { ...AT_WORK, files: { ...FILES, worktrees: [{ path: REPO, current: true }, { path: `${REPO}/src` }] } });
    gits = [];
    press("git-next");
    expect(asked()).toEqual([{ do: "pull", root: REPO, seen }]);
  });

  test("when both sides have commits, the user says how they are joined", async () => {
    const fetched = { ...seen, upstream: { at: "2" } };
    const apart = async () => {
      await open({ behind: 2, ahead: 1 });
      press("git-next");
      await end({ ok: false, kind: "apart", why: "Both sides have commits of their own", state: { ...STATE, behind: 2, ahead: 1, seen: fetched } });
      gits = [];
    };
    await apart();
    expect(words(told()).join()).toContain("main has 1 commit of its own, and origin/main has 2");
    last(told(), "on_submit")(cx);
    expect(asked()).toEqual([{ do: "join", root: REPO, how: "merge", seen: fetched }]);
    await apart();
    press("git-rebase");
    expect(asked()).toEqual([{ do: "join", root: REPO, how: "rebase", seen: fetched }]);
    // one that stops is left as git does, with a way back that is asked about
    const doing = { ...STATE, doing: "rebase", conflicts: 1 };
    gitSays.git_state = () => ({ state: doing });
    await end({ ok: false, kind: "conflict", why: "1 file is in conflict", state: doing });
    expect(named("Text", "Rebase: 1 file in conflict")).toHaveLength(1);
    press("git-abort");
    expect(asked()).toHaveLength(1);
    last(named("ConfirmModal", view.branch.asking)[0], "on_confirm")(cx);
    expect(asked().at(-1)).toEqual({ do: "abort", root: REPO, seen });
  });

  test("each refusal says what gets the user on", async () => {
    const refused = async (said: any) => {
      await open({ unpushed: 1, ahead: 1 });
      sent.length = ran.length = 0;
      press("git-next");
      await end({ ok: false, ...said, state: { ...STATE, unpushed: 1, ahead: 1 } });
    };
    await refused({ kind: "pull_first", why: "" });
    expect([toasts.at(-1), last(button("git-next"), "label")]).toEqual([["origin/main has commits that are not here. Pull first.", "warning"], "Pull"]);
    await refused({ kind: "sign_in", why: "Git needs a password or a key", said: "fatal: could not read Username" });
    last(told(), "on_submit")(cx);
    expect([told().args[1], of("new_shell_tab")]).toEqual(["Git needs to sign in", [{ type: "new_shell_tab", session: 7, cwd: REPO }]]);
    await refused({ kind: "unsaved", why: "", files: ["src/a.rs"] });
    last(told(), "on_submit")(cx);
    expect([words(told()).includes("src/a.rs"), ran]).toEqual([true, ["save_all"]]);
    await refused({ kind: "in_the_way", why: "", files: ["src/a.rs", "b.md"] });
    expect(words(told())).toEqual(expect.arrayContaining(["src/a.rs", "b.md"]));
    await refused({ kind: "would_lose", why: "Git does not have these files, and would write over them", files: ["local"] });
    expect(words(told())).toEqual(["Git does not have these files, and would write over them:", "local", expect.stringContaining("in a terminal")]);
    await refused({ kind: "moved", why: "This checkout is on wip now. Nothing was done: look again" });
    expect(toasts.at(-1)).toEqual(["This checkout is on wip now. Nothing was done: look again", "warning"]);
    await refused({ kind: "failed", why: "no such thing", said: "fatal: no such thing\nmore" });
    expect(words(told()).filter((text: string) => text.includes("no such thing"))).toEqual(["fatal: no such thing"]);
    sent.length = 0;
    last(told(), "on_submit")(cx);
    expect(of("new_shell_tab")).toHaveLength(1);
  });

  test("the branches are in the menu of the one it is on", async () => {
    const BRANCHES = [
      branch("main", { here: true, upstream: "refs/remotes/origin/main" }),
      branch("fix/parser", { tree: "/work/fix" }),
      branch("--odd", { merged: true }),
      branch("wip"),
      branch("origin/main", { remote: "origin", own: "main" }),
      branch("team/x/feat/new", { remote: "team/x", own: "feat/new" }),
      branch("mine", { upstream: "refs/remotes/origin/theirs" }), // (here under another name)
      branch("origin/theirs", { remote: "origin", own: "theirs" }),
      branch("origin/wip"), // (one of this repository is called so)
      branch("origin/wip", { remote: "origin", own: "wip", upstream: null }),
      ...Array.from({ length: 300 }, (_, i) => branch(`old/${i}`)),
    ];
    gitSays.git_branches = () => ({ branches: BRANCHES });
    const ask = async () => {
      await open({}, { files: { ...FILES, worktrees: [{ path: REPO, branch: "main", current: true }, { path: "/work/fix", branch: "fix/parser" }] } });
      gits = [];
      sent.length = 0;
      press("ide-checkout");
      await settle();
    };
    const { menu } = (await ask(), view.checkouts);
    const ids = menu.items.map((one: any) => one.id);
    // one that is checked out elsewhere is gone to there, and one of the other side's that is here already is not offered again
    expect(ids.filter((id: string) => /^(switch|branch|remote):(?!refs.heads.old)/.test(id))).toEqual(["branch:refs/heads/--odd", "branch:refs/heads/wip", "branch:refs/heads/mine", "branch:refs/heads/origin/wip", "switch:/work/fix", "remote:refs/remotes/team/x/feat/new"]);
    expect(new Set(ids).size).toBe(ids.length);
    expect(ids).toContain("branch:refs/heads/old/299");
    await choose(menu, "branch:refs/heads/origin/wip");
    expect(asked()).toEqual([{ do: "switch", root: REPO, branch: { ref: "refs/heads/origin/wip", commit: "c-origin/wip" }, seen }]);
    await ask();
    await choose(view.checkouts.menu, "remote:refs/remotes/team/x/feat/new");
    expect(asked()).toEqual([{ do: "create", root: REPO, name: "feat/new", from: { ref: "refs/remotes/team/x/feat/new", commit: "c-team/x/feat/new" }, follows: true, seen }]);
    await ask();
    await choose(view.checkouts.menu, "branch-delete");
    expect(view.branch.goners.items.map((one: any) => one.id)).toEqual(["refs/heads/--odd"]);
    await choose(view.branch.goners, "refs/heads/--odd");
    expect([asked(), sent]).toEqual([[{ do: "delete", root: REPO, branch: { ref: "refs/heads/--odd", commit: "c---odd" }, seen }], []]);
  });

  test("git says of a new branch's name whether it takes it, and a late word is not of another name", async () => {
    await open();
    view.branch.startNew(view.branch.state, [branch("wip")]);
    const { naming, name, from } = view.branch;
    const form = () => named("FormModal", naming)[0];
    gitSays.git_name = (request: any) => ({ problem: request.name.includes("..") ? "Git takes no branch of this name" : null });
    name.set_value("a..b");
    await settle();
    last(form(), "on_submit")(cx);
    expect([words(form()), last(form(), "submit_disabled"), asked()]).toEqual([["Git takes no branch of this name"], true, []]);
    let late = (_: any) => {};
    const says = gitSays.git_name;
    gitSays.git_name = () => new Promise((resolve) => (late = resolve));
    name.set_value("a..");
    gitSays.git_name = says;
    name.set_value("good");
    expect(last(form(), "submit_disabled")).toBe(true);
    await settle();
    late({ problem: "Git takes no branch of this name" });
    await settle();
    expect(last(form(), "submit_disabled")).toBe(false);
    from.set_value("refs/heads/wip");
    last(form(), "on_submit")(cx);
    expect(asked()).toEqual([{ do: "create", root: REPO, name: "good", from: { ref: "refs/heads/wip", commit: "c-wip" }, seen }]);
  });
});

describe("a press is about the checkout it was made in", () => {
  const [A, B] = [REPO, "/work/other"];
  const stateOf = (root: string, more: any = {}) => ({ root, branch: "main", head: "a", upstream: "origin/main", ahead: 1, behind: 1, target: "origin/main", unpushed: 1, remotes: ["origin"], why: null, doing: null, conflicts: 0, seen: { at: `of ${root}`, remote: "origin", upstream: { at: "1" } }, ...more });
  const asked = () => gits.map((one) => one.request);
  const open = async (more: any = {}) => {
    gitSays.git_state = ({ root }) => ({ state: stateOf(root, more) });
    gitSays.git_branches = () => ({ branches: [] });
    answers.changes_list = () => ({ ok: true, data: { files: [] } });
    start(Ide, { ide_open: true, ide_tab: "changes" }, VIEWS);
    await settle();
  };
  const go = async (root: string) => (setUi({ ide_root: root }), await settle(), tick(), await settle());
  const tick = poll;
  const end = async (own: Look, said: any) => (own.say(said), own.say(null), settle());

  test("a late answer opens nothing over another one, and marks nothing there", async () => {
    await open();
    press("git-next");
    const [pull] = gits;
    await go(B);
    expect(view.branch.state.root).toBe(B);
    await end(pull, { ok: false, kind: "apart", why: "Both sides have commits of their own", state: stateOf(A) });
    expect([view.branch.telling.shown, view.branch.state.root, toasts.at(-1)]).toEqual([false, B, ["The pull failed in deckhand: Both sides have commits of their own", "warning"]]);
    // a push refused there does not have this one pull first
    await open({ behind: 0 });
    press("git-next");
    const push = gits.at(-1)!;
    await go(B);
    await end(push, { ok: false, kind: "pull_first", why: "", state: stateOf(A, { behind: 0 }) });
    expect(last(button("git-next"), "label")).toBe("Push 1");
    await go(A);
    expect(last(button("git-next"), "label")).toBe("Pull");
  });

  test("a dialog goes with its checkout, and does nothing in another", async () => {
    await open();
    press("git-next");
    await end(gits[0], { ok: false, kind: "apart", why: "", state: stateOf(A) });
    const { telling, asking } = view.branch;
    const merge = last(named("FormModal", telling)[0], "on_submit");
    expect(telling.shown).toBe(true);
    await go(B);
    expect(telling.shown).toBe(false);
    merge(cx);
    expect([gits.length, toasts.at(-1)?.[1]]).toEqual([1, "info"]);
    await open({ doing: "merge" });
    press("git-abort");
    const abort = last(named("ConfirmModal", asking)[0] ?? named("ConfirmModal", view.branch.asking)[0], "on_confirm");
    await go(B);
    expect(view.branch.asking.shown).toBe(false);
    const before = gits.length;
    abort(cx);
    expect(gits).toHaveLength(before);
  });

  test("the window's own actions ask of the checkout on screen, as it is now", async () => {
    await open({ behind: 0, unpushed: 1 });
    setUi({ ide_open: false });
    await settle();
    gitSays.git_state = ({ root }) => ({ state: stateOf(root, { behind: 0, unpushed: 5 }) });
    setUi({ ide_open: true, ide_root: B, ide_git_ask: { what: "sync", n: 1 } });
    await settle();
    expect([view.branch.menu.shown, view.branch.items[0].detail]).toEqual([true, "Push 5 commits to origin/main"]);
    view.branch.items[0].on(cx);
    expect(asked().at(-1)).toEqual({ do: "push", root: B, seen: stateOf(B).seen });
    // a repository without a commit has no branch yet, and may have a new one
    await open({ head: null });
    setUi({ ide_git_ask: { what: "branches", n: 2 } });
    await settle();
    expect(view.checkouts.items.map((one: any) => one.id)).toContain("branch-new");
  });

  test("git that is slow for once hides nothing, and what is not waited for any more ends", async () => {
    await open();
    press("git-next");
    gitSays.git_state = () => ({ error: "Git took too long" });
    tick();
    await settle();
    expect([view.branch.state.root, button("git-stop") !== undefined]).toEqual([A, true]);
    gitSays.git_state = () => new Promise(() => {});
    tick();
    await settle();
    await go(B);
    expect(gitLooks.filter((one) => one.request.type === "git_state" && one.request.root === A).at(-1)!.stopped).toBe(true);
  });

  test("a fetch and a push say what they did", async () => {
    const said = async (does: string, before: any, after: any, more: any = {}) => {
      await open(before);
      view.branch.start(view.branch.state, { do: does });
      await end(gits.at(-1)!, { ok: true, state: stateOf(A, after), ...more });
      return toasts.at(-1)[0];
    };
    const at = (commit: string) => ({ at: `of ${A}`, remote: "origin", upstream: { at: commit } });
    expect(await said("fetch", { behind: 3 }, { behind: 3 })).toBe("Fetched origin: nothing new on origin/main");
    expect(await said("fetch", { behind: 3 }, { behind: 5, seen: at("2") })).toBe("Fetched origin: 2 new commits on origin/main");
    expect(await said("fetch", { behind: 3 }, { behind: 1, seen: at("2") })).toBe("Fetched origin: origin/main is another now");
    expect(await said("fetch", { upstream: null, behind: 0 }, { upstream: null, behind: 0 })).toBe("Fetched origin");
    expect(await said("push", {}, { target: "origin/main" }, { to: "fork/review" })).toBe("Pushed to fork/review");
  });

  test("what cannot be read once it is done is not said to be as before, and is asked for again", async () => {
    for (const [does, says] of [["fetch", "Fetched"], ["pull", "Pulled"], ["push", "Pushed"]]) {
      await open();
      view.branch.start(view.branch.state, { do: does });
      const reads = () => gitLooks.filter((one) => one.request.type === "git_state").length;
      const before = reads();
      await end(gits.at(-1)!, { ok: true, state: null, to: "origin/main" });
      expect([toasts.at(-1)[0], reads()]).toEqual([says, before + 1]);
    }
  });
});

describe("the history", () => {
  const commit = (n: number) => ({ hash: `hash-${n}`, short: `h${n}`, author: "Ada", at: 1_700_000_000, subject: `step ${n}`, refs: [] });
  const WHOLE = { hash: "hash-1", short: "h1", author: "Ada", email: "", at: 1, message: "step 1\n\nwhy", merge: false, count: 2, files: [{ path: "src/new.rs", from: "src/old.rs", status: "R", added: 1, removed: 0 }, { path: "b.md", status: "A", added: null, removed: null }] };
  let log: any[] = [];
  const open = async (ui: any = {}) => {
    log = [];
    gitSays.git_state = () => ({ state: { root: REPO, branch: "main", head: "a", upstream: null, ahead: 0, behind: 0, target: null, unpushed: null, remotes: [], why: null, doing: null, conflicts: 0, seen: { remote: null, upstream: null } } });
    gitSays.git_log = (request) => (log.push(request), { commits: request.text === "none" ? [] : [commit(request.skip + 1), commit(request.skip + 2)], more: request.skip === 0 });
    gitSays.git_commit = ({ hash }) => (hash === "gone" ? { error: "This repository does not have this commit" } : { commit: { ...WHOLE, hash } });
    start(Ide, { ide_open: true, ide_tab: "history", ...ui }, VIEWS);
    await settle();
  };
  const rows = () => view.commits.list.rows.map((one: any) => one.id);
  const choose = async (list: any, id: string) => (last(named("RowList", list)[0], "on_open")(id, false, cx), settle());
  const shown = () => (store.getState() as any).ui.ide_commit;
  const escape = async () => {
    const box = named("div").find((one) => last(one, "on_key_down") && all({ drawn: one } as any).some((inner) => inner.component === "RowList"))!;
    last(box, "on_key_down")({ keystroke: "escape" }, cx);
    await settle();
  };

  test("it comes a page at a time, and is searched when the typing stops", async () => {
    await open();
    expect([log.length, log[0], rows()]).toEqual([1, expect.objectContaining({ type: "git_log", root: REPO, text: "", skip: 0 }), ["hash-1", "hash-2", "/more"]]);
    await choose(view.commits.list, "/more");
    expect([log[1].skip, rows()]).toEqual([2, ["hash-1", "hash-2", "hash-3", "hash-4"]]);
    view.commits.words.set_value("no");
    view.commits.words.set_value("none");
    expect(log).toHaveLength(2);
    await typed();
    expect([log.length, log[2].text, titles()]).toEqual([3, "none", ["No matches"]]);
  });

  test("a commit shows its message and its files, and a file its diff until the user goes to a tab", async () => {
    await open();
    await choose(view.commits.list, "hash-2");
    expect([named("Text", "step 1").length, named("Text", "why").length, view.commits.files.rows.map((one: any) => one.id)]).toEqual([1, 1, ["src/new.rs", "b.md"]]);
    await choose(view.commits.files, "src/new.rs");
    expect(shown()).toEqual({ root: REPO, hash: "hash-2", short: "h1", subject: "step 1", path: "src/new.rs", from: "src/old.rs" });
    press("history-copy");
    expect(copied).toBe("hash-2");
    // Escape goes back a step at a time
    await escape();
    expect([shown(), view.commits.commit?.hash]).toEqual([undefined, "hash-2"]);
    await escape();
    expect(view.commits.commit).toBeNull();
    for (const leave of [() => setUi({ ide_tab: "changes" }), () => setUi({ ide_open: false }), () => show({ desk: { ...VIEWS.desk, active_tab: 99 } })]) {
      await open();
      await choose(view.commits.list, "hash-1");
      await choose(view.commits.files, "b.md");
      expect(shown()?.path).toBe("b.md");
      leave();
      await settle();
      expect(shown()).toBeUndefined();
    }
  });

  test("the editor asks for a file's commits and for one of them, in the checkout the file is of", async () => {
    answers.changes_list = () => ({ ok: true, data: { files: [] } });
    await open({ ide_tab: "tree" });
    setUi({ ide_tab: "history", ide_git_ask: { what: "history", root: REPO, path: "src/new.rs", hash: "hash-1", n: 1 } });
    await settle();
    expect([log.at(-1).path, shown()?.path, store.getState().ui.ide_git_ask, store.getState().ui.ide_root]).toEqual(["src/new.rs", "src/new.rs", undefined, undefined]);
    press("history-all");
    await settle();
    expect(log.at(-1).path).toBeUndefined();
    setUi({ ide_git_ask: { what: "history", root: "/work/other", path: "x.rs", hash: null, n: 2 } });
    await settle();
    expect([store.getState().ui.ide_root, log.at(-1)]).toEqual(["/work/other", expect.objectContaining({ root: "/work/other", path: "x.rs" })]);
    // a line from before the file had this name
    gitSays.git_commit = ({ hash }) => ({ commit: { ...WHOLE, hash, files: [{ path: "src/old.rs", status: "A", added: 1, removed: 0 }] } });
    setUi({ ide_root: null, ide_git_ask: { what: "history", root: REPO, path: "src/new.rs", was: "src/old.rs", hash: "hash-1", n: 3 } });
    await settle();
    expect([log.at(-1).path, shown()?.path, view.commits.list.selected()]).toEqual(["src/new.rs", "src/old.rs", "hash-1"]);
    // the list may be read after the commit is
    let late = (_: any) => {};
    gitSays.git_log = () => new Promise((resolve) => (late = resolve));
    setUi({ ide_git_ask: { what: "history", root: REPO, path: "src/new.rs", was: "src/old.rs", hash: "hash-7", n: 4 } });
    await settle();
    late({ commits: [commit(1), commit(7)], more: false });
    await settle();
    expect(view.commits.list.selected()).toBe("hash-7");
    gitSays.git_commit = () => ({ error: "This repository does not have this commit" });
    // a commit that is not there leaves what is shown
    await view.commits.show("gone");
    expect(toasts.at(-1)).toEqual(["This repository does not have this commit", "danger"]);
  });

  test("a page that could not be read can be asked for again", async () => {
    const reads = () => log.length;
    await open();
    const says = gitSays.git_log;
    gitSays.git_log = () => ({ error: "Git took too long" });
    await choose(view.commits.list, "/more");
    expect([toasts.at(-1), rows()]).toEqual([["Git took too long", "danger"], ["hash-1", "hash-2", "/more"]]);
    gitSays.git_log = says;
    await choose(view.commits.list, "/more");
    expect(rows()).toHaveLength(4);
    // the first one too: by the button, by Enter, and when the tab is gone to again
    const agains = [() => press("history-again"), () => view.commits.words.fire("submit"), async () => (setUi({ ide_tab: "changes" }), await settle(), setUi({ ide_tab: "history" }))];
    for (const again of agains) {
      gitSays.git_log = () => ({ error: "Git took too long" });
      view.commits.start();
      await settle();
      expect(titles()).toEqual(["No history to show"]);
      gitSays.git_log = says;
      const before = reads();
      await again();
      await settle();
      expect([reads(), rows()[0]]).toEqual([before + 1, "hash-1"]);
    }
  });

  test("a commit that comes when it is not waited for any more is let go, and git ends", async () => {
    for (const leave of [() => setUi({ ide_root: "/work/other" }), escape, () => setUi({ ide_open: false })]) {
      await open();
      answers.changes_list = () => ({ ok: true, data: { files: [] } });
      let late = (_: any) => {};
      gitSays.git_commit = () => new Promise((resolve) => (late = resolve));
      await choose(view.commits.list, "hash-1");
      await leave();
      await settle();
      expect(gitLooks.filter((one) => one.request.type === "git_commit").at(-1)!.stopped).toBe(true);
      late({ commit: WHOLE });
      await settle();
      expect(view.commits.commit).toBeNull();
    }
    // another file's commits, or the whole branch's
    for (const path of ["b.rs", ""]) {
      await open();
      let late = (_: any) => {};
      gitSays.git_commit = () => new Promise((resolve) => (late = resolve));
      setUi({ ide_git_ask: { what: "history", root: REPO, path: "src/new.rs", hash: "hash-1", n: 1 } });
      await settle();
      setUi({ ide_git_ask: { what: "history", root: REPO, path, hash: null, n: 2 } });
      await settle();
      expect(gitLooks.filter((one) => one.request.type === "git_commit").at(-1)!.stopped).toBe(true);
      late({ commit: WHOLE });
      await settle();
      expect([view.commits.path, view.commits.commit, shown()]).toEqual([path, null, undefined]);
    }
    // the first of two waits still for where the checkout is
    await open();
    const state = gitSays.git_state({});
    let known = (_: any) => {};
    gitSays.git_state = () => new Promise((resolve) => (known = resolve));
    setUi({ ide_git_ask: { what: "history", root: REPO, path: "src/new.rs", hash: "hash-1", n: 3 } });
    await settle();
    setUi({ ide_git_ask: { what: "history", n: 4 } });
    await settle();
    known(state);
    await settle();
    expect([view.commits.path, view.commits.commit, shown()]).toEqual(["", null, undefined]);
    // the keyboard is not left in a list that is gone
    await open();
    await choose(view.commits.list, "hash-1");
    const { focused } = view.commits.words;
    await escape();
    expect(view.commits.words.focused).toBe(focused + 1);
  });
});

/** A disk as the core's commands see it: they put nothing where something is, and the Trash gives back what it took. */
class Disk {
  files = new Map<string, { id: number; text: string; dir: boolean }>();
  bin = new Map<string, [string, any][]>();
  next = 1;
  constructor(paths: string[]) {
    for (const path of paths) this.make(path.replace(/\/$/, ""), path.endsWith("/"));
  }
  make(path: string, dir = false, text = path) {
    for (let up = folderOf(path); up.length > REPO.length; up = folderOf(up)) if (!this.files.has(up)) this.files.set(up, { id: this.next++, text: "", dir: true });
    this.files.set(path, { id: this.next++, text: dir ? "" : text, dir });
  }
  under = (path: string) => [...this.files].filter(([one]) => one === path || one.startsWith(`${path}/`));
  has = (path: string) => [...this.files.keys()].some((one) => one.normalize("NFC").toLowerCase() === path.normalize("NFC").toLowerCase());
  names = (folder: string) => [...this.files].filter(([path]) => folderOf(path) === folder).map(([path, { dir }]) => ({ name: path.split("/").pop()!, kind: dir ? "dir" : "file" }));
  stamp = (path: string) => {
    const file = this.files.get(path);
    return file ? { file: `${file.id}`, state: JSON.stringify(this.under(path).sort(([a], [b]) => (a < b ? -1 : 1)).map(([one, { id, text }]) => [one.slice(path.length), id, text])), empty: this.under(path).length === 1 } : null;
  };
  /** Every path with what is in it, whatever became of the files' ids. */
  shot = () => Object.fromEntries([...this.files].map(([path, { text }]) => [path, text] as const).sort(([a], [b]) => (a < b ? -1 : 1)));
  answers(): typeof answers {
    const no = (error: string) => ({ ok: false, error });
    const trash = (paths: string[]) => {
      if (paths.some((path) => !this.files.has(path))) return no("no such file");
      const restore = paths.map((path) => {
        const id = `r${this.next++}`;
        this.bin.set(id, this.under(path));
        for (const [one] of this.bin.get(id)!) this.files.delete(one);
        return { path, id };
      });
      return { ok: true, data: { trashed: paths.length, restore } };
    };
    return {
      changes_list: () => ({ ok: true, data: { files: [] } }),
      list_dir: ({ path }) => (path === REPO || this.files.get(path)?.dir ? { ok: true, data: { hash: JSON.stringify(this.names(path)), entries: this.names(path).sort((a, b) => (a.kind + a.name < b.kind + b.name ? -1 : 1)) } } : no("no such folder")),
      create_file: ({ path }) => (this.has(path) ? no("it exists") : (this.make(path), { ok: true, data: { path } })),
      create_dir: ({ path }) => (this.has(path) ? no("it exists") : (this.make(path, true), { ok: true, data: { path } })),
      rename_path: ({ from, to }) => {
        if (!this.files.has(from)) return no("no such file");
        if (this.has(to) && from.toLowerCase() !== to.toLowerCase()) return no("the target already exists");
        const moved = this.under(from);
        for (const [path] of moved) this.files.delete(path);
        for (const [path, file] of moved) this.files.set(to + path.slice(from.length), file);
        return { ok: true };
      },
      fs_copy: ({ from, to, unique }) => {
        const source = this.files.has(from) ? this.under(from) : [[from, { text: "outside", dir: false }] as any];
        const [stem, end] = to.includes(".") ? [to.slice(0, to.lastIndexOf(".")), to.slice(to.lastIndexOf("."))] : [to, ""];
        let free = to;
        for (let i = 1; unique && this.has(free); i++) free = `${stem} copy${i > 1 ? ` ${i}` : ""}${end}`;
        if (this.has(free)) return no("the target already exists");
        for (const [path, { text, dir }] of source) this.make(free + path.slice(from.length), dir, text);
        return { ok: true, data: { path: free, copied: source.length } };
      },
      delete_path: ({ path, paths }) => trash(paths ?? [path]),
      restore_path: ({ id }) => {
        const kept = this.bin.get(id);
        if (!kept || this.has(kept[0][0])) return no("its place is taken");
        for (const [path, file] of kept) this.files.set(path, file);
        this.bin.delete(id);
        return { ok: true };
      },
      open_file: () => ({ ok: true, created_id: 41 }),
      editor_state: () => ({ ok: true, data: { path: `${REPO}/src/deep/b.rs` } }),
      set_files_hide_ignored: () => ({ ok: true }),
    };
  }
}

describe("the explorer's files", () => {
  const DESK = { ...VIEWS.desk, left_tab: "sessions" };
  const TABS = { main_tab: 70, items: [{ id: 70, session: 7, kind: "pi", status: "running", set: "session" }, { id: 41, session: 7, kind: "editor", title: "b.rs", set: "ide", pane: 1 }] };
  let disk: Disk;
  const open = async (paths = ["src/", "src/a.rs", "src/deep/", "src/deep/b.rs", "docs/", "README.md", "zoo.txt"], views: any = {}) => {
    disk = new Disk(paths.map((path) => `${REPO}/${path}`));
    answers = disk.answers();
    stamps = disk.stamp;
    start(Ide, { ide_open: true, ide_tab: "tree" }, { ...VIEWS, desk: DESK, tabs: TABS, ...views });
    await settle();
    keyboard = view.explorer.list;
    sent.length = 0;
  };
  const rows = () => named("TreeRow");
  const line = (rel: string) => rows().find((one) => one.args[0] === `file:${REPO}/${rel}`);
  const listed = () => rows().map((one) => one.args[0].replace(`file:${REPO}/`, ""));
  const chosen = () => rows().filter((one) => last(one, "selected")).map((one) => one.args[0].replace(`file:${REPO}/`, ""));
  const cursor = () => rows().find((one) => last(one, "cursor"))?.args[0].replace(`file:${REPO}/`, "");
  const key = async (...keys: string[]) => {
    view.explorer.jumped = undefined; // the last letter was long ago
    for (const one of keys) {
      last(named("TreeList")[0], "on_key")(one, one.length === 1 ? one : "", cx);
      await settle();
    }
  };
  const click = async (rel: string, modifiers: any = {}, click_count = 1) => (last(line(rel), "on_click")({ modifiers, click_count }, cx), settle());
  const enter = async (name: string) => {
    view.explorer.name.set_value(name);
    view.explorer.name.fire("submit");
    await settle();
  };
  const menu = () => view.explorer.menu.items.map((one: any) => one.id);
  const run = async (id: string) => {
    const item = view.explorer.menu.items.find((one: any) => one.id === id);
    if (!item || item.disabled) throw new Error(`${id} is not offered`);
    last(named("ContextMenu")[0], "on_run")(id, cx);
    await settle();
  };
  const right = async (rel: string) => (last(rel ? line(rel) : named("TreeList")[0], "on_menu")(30, 140, cx), settle());
  const drop = async (paths: string[], rel = "", copy = false) => (last(rel ? line(rel) : named("TreeList")[0], "on_drop")(paths, copy, cx), settle());
  const changes = () => sent.filter(({ type }) => !["list_dir", "changes_list", "open_file", "find_files"].includes(type));
  /** An answer that is given when the test wants to. */
  const hold = (type: string) => {
    let answer!: (result: any) => void;
    answers[type] = () => new Promise((done) => (answer = done));
    return async (result: any = { ok: true }) => (answer(result), settle());
  };

  describe("the keyboard", () => {
    test("goes through the rows, in and out of folders, and to a name that is typed", async () => {
      await open();
      await key("down");
      expect([cursor(), listed()]).toEqual(["docs", ["docs", "src", "README.md", "zoo.txt"]]);
      await key("down", "right", "right", "right"); // opens it, goes in, opens that
      expect([cursor(), listed()]).toEqual(["src/deep", ["docs", "src", "src/deep", "src/deep/b.rs", "src/a.rs", "README.md", "zoo.txt"]]);
      await key("left", "left", "left"); // closes it, goes out, closes that
      expect([cursor(), listed().length]).toEqual(["src", 4]);
      await key("end");
      expect(cursor()).toBe("zoo.txt");
      await key("down", "home", "up");
      expect(cursor()).toBe("docs");
      await key("r");
      expect(cursor()).toBe("README.md");
      await key("z", "o");
      expect(cursor()).toBe("zoo.txt");
      expect(view.explorer.list.revealed).toBe(3);
    });

    test("is the tree's when the files are asked for, before they are read too", async () => {
      await open();
      keyboard = null;
      setUi({ explorer_ask: { what: "focus" } });
      await settle();
      expect([keyboard, cursor()]).toEqual([view.explorer.list, "docs"]);
      await key("end");
      keyboard = null;
      setUi({ explorer_ask: { what: "focus" } });
      await settle();
      expect([keyboard, cursor()]).toEqual([view.explorer.list, "zoo.txt"]);
      start(Ide, { ide_open: true, ide_tab: "tree", explorer_ask: { what: "focus" } });
      await settle();
      expect([keyboard, cursor()]).toEqual([view.explorer.list, "docs"]);
    });

    test("Space looks at a file and keeps the keyboard, Enter opens it to stay and gives it away", async () => {
      await open();
      await key("r", "space");
      expect([of("open_file"), keyboard]).toEqual([[{ type: "open_file", path: `${REPO}/README.md`, preview: true }], view.explorer.list]);
      await key("enter");
      expect([of("open_file").at(-1), keyboard]).toEqual([{ type: "open_file", path: `${REPO}/README.md` }, null]);
    });

    test("the filter: ↓ goes to what it found, Enter opens the best of it, once it is found", async () => {
      await open();
      const waiting: ((said: any) => void)[] = [];
      answers.find_files = () => new Promise((done) => waiting.push(done));
      view.explorer.filter.set_value("b.r");
      view.explorer.filter.fire("submit");
      await settle();
      expect(of("open_file")).toEqual([]);
      waiting[0]({ ok: true, data: { paths: ["src/deep/b.rs", "web/b.rs"] } });
      await settle();
      expect(of("open_file")).toEqual([{ type: "open_file", path: `${REPO}/src/deep/b.rs` }]);
      last(named("SearchInput")[0], "on_step")(1, cx);
      expect([cursor(), keyboard]).toEqual(["src/deep/b.rs", view.explorer.list]);
    });

    test("the cursor and what is chosen stay through a refresh; what is gone leaves its place to the next", async () => {
      await open();
      await key("r", "shift-down");
      expect([cursor(), chosen()]).toEqual(["zoo.txt", ["README.md", "zoo.txt"]]);
      disk.make(`${REPO}/NEWS.md`);
      poll();
      await settle();
      expect([listed().length, cursor(), chosen()]).toEqual([5, "zoo.txt", ["README.md", "zoo.txt"]]);
      disk.files.delete(`${REPO}/zoo.txt`);
      poll();
      await settle();
      expect([cursor(), chosen()]).toEqual(["README.md", ["README.md"]]);
    });

    test("ten thousand files are a page of rows, and the last is a key away", async () => {
      await open(Array.from({ length: 10_000 }, (_, i) => `f${String(i).padStart(5, "0")}`));
      expect([last(named("TreeList")[0], "rows"), rows().length]).toEqual([10_000, 60]);
      await key("end");
      expect(view.explorer.list.revealed).toBe(9_999);
      last(named("TreeList")[0], "on_range")(9_980, 10_000, cx);
      expect([listed().at(-1), rows().length, cursor()]).toEqual(["f09999", 40, "f09999"]);
      // more than the core takes together, or the window's bridge
      await key("cmd-a", "cmd-backspace", "cmd-c", "cmd-d");
      expect([changes(), board, view.explorer.list.dragged, toasts.length]).toEqual([[], [], [], 3]);
    });
  });

  describe("choosing", () => {
    test("⌘-click, ⇧-click and ⌘A; a plain click chooses one and shows it, two keep it open", async () => {
      await open();
      await click("README.md");
      expect([chosen(), of("open_file")]).toEqual([["README.md"], [{ type: "open_file", path: `${REPO}/README.md`, preview: true }]]);
      await click("docs", { platform: true });
      expect(chosen()).toEqual(["docs", "README.md"]);
      await click("docs", { platform: true });
      expect(chosen()).toEqual(["README.md"]);
      await click("README.md");
      await click("docs", { shift: true });
      expect(chosen()).toEqual(["docs", "src", "README.md"]);
      await key("cmd-a");
      expect([chosen().length, view.explorer.list.dragged.length]).toEqual([4, 4]);
      expect(line("src")!.args[3]).toBe(view.explorer.list);
      sent.length = 0;
      await click("zoo.txt", {}, 2);
      expect([of("open_file"), chosen()]).toEqual([[{ type: "open_file", path: `${REPO}/zoo.txt` }], ["zoo.txt"]]);
      expect(last(line("zoo.txt"), "drag")).toBe(`${REPO}/zoo.txt`);
    });

    test("two clicks on a folder open it, and do not close it again", async () => {
      await open();
      await click("src");
      await click("src", {}, 2);
      expect(listed()).toContain("src/a.rs");
    });

    test("all that is chosen goes to the Trash at once, a folder with what is chosen in it", async () => {
      await open();
      await click("src");
      await click("src/a.rs", { shift: true });
      await click("zoo.txt", { platform: true });
      await key("cmd-backspace");
      expect(changes()).toEqual([{ type: "delete_path", paths: [`${REPO}/src`, `${REPO}/zoo.txt`], undoable: true }]);
      expect([listed(), cursor()]).toEqual([["docs", "README.md"], "README.md"]);
      await key("cmd-z");
      expect([listed().length, chosen()]).toEqual([4, ["src", "zoo.txt"]]);
    });
  });

  describe("names", () => {
    test("F2 writes over the name in its row, the end of it apart; Escape leaves it", async () => {
      await open();
      await key("r", "f2");
      const { name } = view.explorer;
      expect([name.value(), name.selected, last(line("README.md"), "field")?.drawn.component]).toEqual(["README.md", "README", "Input"]);
      await key("escape");
      expect([last(line("README.md"), "field"), keyboard]).toEqual([undefined, view.explorer.list]);
      await key("f2");
      await enter("ABOUT.md");
      expect([changes(), cursor()]).toEqual([[{ type: "rename_path", from: `${REPO}/README.md`, to: `${REPO}/ABOUT.md` }], "ABOUT.md"]);
      await key("f2");
      await enter("zoo.txt");
      expect([toasts, name.value(), view.explorer.naming.op]).toEqual([[["the target already exists", "danger"]], "zoo.txt", "rename"]);
    });

    // The window refuses it, as the core has the text by the old name alone.
    test("a file with unsaved text is renamed once it is saved, or not at all", async () => {
      await open();
      const { rename_path } = answers;
      const refused = { ok: false, error: "Not renamed", unsaved: [`${REPO}/README.md`] };
      [answers.rename_path, answers.save_and_rename] = [() => refused, rename_path];
      const rename = { type: "rename_path", from: `${REPO}/README.md`, to: `${REPO}/ABOUT.md` };
      const answer = async (yes: boolean) => (last(named("ConfirmModal", view.explorer.saving)[0], "on_close")(yes, cx), yes && last(named("ConfirmModal", view.explorer.saving)[0], "on_confirm")(cx), settle());
      await key("r", "f2");
      await enter("ABOUT.md");
      expect([view.explorer.saving.shown, changes(), last(named("ConfirmModal", view.explorer.saving)[0], "confirm_label")]).toEqual([true, [rename], "Save and rename"]);
      await answer(false);
      expect([changes(), view.explorer.name.value(), view.explorer.naming.sending, toasts]).toEqual([[rename], "ABOUT.md", false, []]);
      await enter("ABOUT.md");
      await answer(true);
      expect([changes(), cursor(), toasts]).toEqual([[rename, rename, { ...rename, type: "save_and_rename" }], "ABOUT.md", []]);
      // it could not be saved: that is said, and asked once
      answers.save_and_rename = () => refused;
      await drop([`${REPO}/ABOUT.md`], "src");
      expect(last(named("ConfirmModal", view.explorer.saving)[0], "confirm_label")).toBe("Save and move");
      await answer(true);
      expect(toasts).toEqual([["Not renamed", "danger"]]);
    });

    test("⌘N asks for a file in the folder that is chosen, and opens it; the button by the filter too", async () => {
      await open();
      await key("s", "cmd-n");
      expect(listed().slice(0, 4)).toEqual(["docs", "src", "file-new", "src/deep"]);
      await enter(" new/mod.rs ");
      expect(changes()).toEqual([{ type: "create_file", path: `${REPO}/src/new/mod.rs` }]);
      expect([of("open_file").at(-1), chosen()]).toEqual([{ type: "open_file", path: `${REPO}/src/new/mod.rs` }, ["src/new/mod.rs"]]);
      sent.length = 0;
      press("files-new-folder");
      await settle();
      await enter("sub");
      expect([changes(), of("open_file")]).toEqual([[{ type: "create_dir", path: `${REPO}/src/new/sub` }], []]);
    });

    test("a click elsewhere takes a good name, and lets go of none or a bad one", async () => {
      await open();
      const { name } = view.explorer;
      for (const [text, made] of [["", 0], ["../x", 0], ["good.md", 1]] as const) {
        sent.length = 0;
        press("files-new-file");
        await settle();
        name.set_value(text);
        name.fire("blur");
        await settle();
        expect([text, changes().length, view.explorer.naming]).toEqual([text, made, null]);
      }
    });

    test("a path that leads out of the folder is not sent", async () => {
      await open();
      press("files-new-file");
      await settle();
      for (const name of ["/etc/x", "../x", "a//b", "a/./b", "a/", "a\u0007"]) {
        await enter(name);
        expect([name, changes(), last(named("Input")[0], "invalid")]).toEqual([name, [], true]);
      }
    });

    test("an answer for a name, a checkout or a drawer that was left opens nothing in what came after", async () => {
      const other = { ...FILES, root: "/work/site", worktrees: [{ path: "/work/site", branch: "main", current: true }] };
      const leave: [string, () => void][] = [
        ["Escape", () => last(named("TreeList")[0], "on_key")("escape", "", cx)],
        ["another checkout", () => show({ files: other })],
        ["there and back", () => (show({ files: other }), show({ files: FILES }))],
        ["closed", () => setUi({ ide_open: false })],
        ["closed and opened", () => (setUi({ ide_open: false }), setUi({ ide_open: true }))],
      ];
      for (const [how, go] of leave) {
        await open();
        press("files-new-file");
        await settle();
        const late = hold("create_file");
        await enter("a.md");
        view.explorer.name.fire("submit");
        go();
        expect([how, view.explorer.naming]).toEqual([how, null]);
        await late({ ok: true, data: { path: `${REPO}/a.md` } });
        expect([how, of("create_file").length, of("open_file")]).toEqual([how, 1, []]);
      }
    });
  });

  describe("the menu", () => {
    test("is at the pointer, for the row it is on or for all that is chosen, and the same behind its ⋯", async () => {
      await open();
      await right("README.md");
      expect([view.explorer.menu.at, chosen()]).toEqual([[30, 140], ["README.md"]]);
      expect(menu()).toEqual(["open", "open-side", "compare", "new-file", "new-folder", "terminal", "cut", "copy", "paste", "duplicate", "copy-path", "copy-relative", "reveal", "prompt", "rename", "trash"]);
      await click("docs", { platform: true });
      await right("README.md");
      expect(chosen()).toEqual(["docs", "README.md"]); // it is one of them
      await run("copy-relative");
      expect(copied).toBe("docs\nREADME.md");
      await right("zoo.txt");
      expect(chosen()).toEqual(["zoo.txt"]);
      await run("reveal");
      expect(changes()).toEqual([{ type: "reveal_in_finder", path: `${REPO}/zoo.txt` }]);
      await right("");
      expect(menu()).toEqual(["new-file", "new-folder", "terminal", "paste", "reveal"]);
      await key("shift-f10");
      expect(menu()).toContain("trash");
    });

    test("a terminal in the folder, the paths in the prompt, the file against HEAD", async () => {
      await open(undefined, { files: { ...FILES, changes: { ...FILES.changes, files: [{ ...CHANGED[0], path: "README.md" }] } } });
      await right("src");
      await run("terminal");
      await run("prompt");
      await right("README.md");
      await run("compare");
      expect(sent.filter(({ type }) => !["list_dir", "changes_list"].includes(type))).toEqual([
        { type: "new_shell_tab", session: 7, cwd: `${REPO}/src` },
        { type: "send_text", tab_id: 70, text: `'${REPO}/src' `, generated: true },
        { type: "open_file", path: `${REPO}/README.md`, preview: true },
        { type: "diff_file", tab_id: 41, against: "head" },
      ]);
      await right("zoo.txt");
      expect(view.explorer.menu.items.find((one: any) => one.id === "compare").disabled).toBe(true); // as it was committed
    });

    test("to the side is the other pane, or a new one where the file is not alone", async () => {
      const ide = (panes: any[], items: any[]) => ({ desk: { ...DESK, left_tab: "files" }, panes: { sessions: [{ session: 7, ide: { focused: 1, panes, layout: {} } }] }, tabs: { main_tab: 70, items } });
      const [, file] = TABS.items;
      const cases: [string, any, any[]][] = [
        ["alone", ide([{ id: 1, active: 41 }], [file]), []],
        ["with another", ide([{ id: 1, active: 41 }], [file, { ...file, id: 42 }]), [{ type: "split_pane", direction: "right", tab_id: 41 }]],
        ["two panes", ide([{ id: 1, active: 41 }, { id: 2, active: 42 }], [file, { ...file, id: 42, pane: 2 }]), [{ type: "move_tab", tab_id: 41, pane: 2 }]],
        ["it is there", ide([{ id: 1, active: 42 }, { id: 2, active: 41 }], [{ ...file, pane: 2 }, { ...file, id: 42 }]), []],
      ];
      for (const [name, views, wanted] of cases) {
        await open(undefined, views);
        await key("r", "cmd-enter");
        expect([name, changes()]).toEqual([name, wanted]);
      }
    });
  });

  describe("cut, copy, paste and drop", () => {
    test("a copy goes into the folder that is chosen, and beside itself in its own", async () => {
      await open();
      await key("r", "cmd-c");
      expect(board).toEqual([`${REPO}/README.md`]);
      await key("home", "cmd-v");
      expect(changes()).toEqual([{ type: "fs_copy", from: `${REPO}/README.md`, to: `${REPO}/docs/README.md` }]);
      expect(cursor()).toBe("docs/README.md");
      await key("r", "cmd-c", "cmd-v");
      expect(disk.has(`${REPO}/README copy.md`)).toBe(true);
      await key("s", "cmd-c", "cmd-v"); // a folder does not go into itself
      expect(disk.has(`${REPO}/src copy/deep/b.rs`)).toBe(true);
    });

    test("what was cut moves once; once other files are on the clipboard it is a copy of those", async () => {
      await open();
      await key("r", "cmd-x");
      expect(last(line("README.md"), "faded")).toBe(true);
      await key("home", "cmd-v");
      expect(changes()).toEqual([{ type: "rename_path", from: `${REPO}/README.md`, to: `${REPO}/docs/README.md` }]);
      expect([board, view.explorer.cut]).toEqual([[`${REPO}/docs/README.md`], []]);
      await key("z", "cmd-x");
      board = ["/Users/me/Desktop/pic.png"]; // in the Finder
      sent.length = 0;
      await key("home", "cmd-v");
      expect(changes()).toEqual([{ type: "fs_copy", from: "/Users/me/Desktop/pic.png", to: `${REPO}/docs/pic.png` }]);
    });

    test("names that are taken are asked about once, for all of them", async () => {
      const say = { keep: () => last(named("FormModal")[0], "on_submit")(cx), replace: () => press("clash-replace"), skip: () => press("clash-skip"), leave: () => view.explorer.asking.leave() };
      const wanted: Record<string, any> = {
        keep: { "docs/a.rs": "old", "docs/a copy.rs": "new", "docs/b.rs": "b" },
        replace: { "docs/a.rs": "new", "docs/b.rs": "b" },
        skip: { "docs/a.rs": "old", "a.rs": "new", "docs/b.rs": "b" },
        leave: { "docs/a.rs": "old", "a.rs": "new", "b.rs": "b" },
      };
      for (const copy of [false, true]) {
        for (const [answer, go] of Object.entries(say)) {
          await open([]);
          for (const [path, text] of [["docs/a.rs", "old"], ["a.rs", "new"], ["b.rs", "b"]]) disk.make(`${REPO}/${path}`, false, text);
          poll();
          await settle();
          const before = disk.shot();
          await drop([`${REPO}/a.rs`, `${REPO}/b.rs`], "docs", copy);
          expect([answer, view.explorer.asking.shown, disk.shot()]).toEqual([answer, true, before]);
          go();
          await settle();
          const all = copy ? { "a.rs": "new", "b.rs": "b", ...wanted[answer] } : wanted[answer];
          if (copy && answer === "leave") delete all["docs/b.rs"];
          expect([copy, answer, disk.shot()]).toEqual([copy, answer, { [`${REPO}/docs`]: "", ...Object.fromEntries(Object.entries(all).map(([path, text]) => [`${REPO}/${path}`, text])) }]);
          // and all of it is undone, what was replaced too
          for (let i = 0; i < 3; i++) await key("cmd-z");
          expect([copy, answer, disk.shot()]).toEqual([copy, answer, before]);
        }
      }
    });

    test("what is put back goes to the Trash again from where it was put", async () => {
      await open(["README.md"]);
      await click("README.md");
      await key("cmd-backspace");
      // the folder was a link, and leads elsewhere since
      const { restore_path: restore } = answers;
      answers.restore_path = (one) => ({ ...restore(one), data: { path: "/real/README.md" } });
      stamps = (path) => disk.stamp(path.replace("/real", REPO));
      await key("cmd-z");
      sent.length = 0;
      await key("shift-cmd-z");
      expect(sent.filter((one: any) => one.type === "delete_path")).toEqual([{ type: "delete_path", path: "/real/README.md", undoable: true }]);
    });

    test("a file is not replaced by one that does not come after all", async () => {
      for (const copy of [false, true]) {
        for (const come of [[], ["a.rs"]]) {
          await open([]);
          for (const [path, text] of [["docs/a.rs", "old a"], ["docs/b.rs", "old b"], ["a.rs", "new a"], ["b.rs", "new b"]]) disk.make(`${REPO}/${path}`, false, text);
          poll();
          await settle();
          const before = disk.shot();
          const { rename_path: rename, fs_copy: copies, delete_path: trash } = answers;
          // (the core tells where the folder is that a link leads to)
          answers.delete_path = (one) => {
            const { data } = trash(one);
            return { ok: true, data: { ...data, restore: data.restore.map(({ path, id }: any) => ({ path: path.replace(REPO, "/real"), id })) } };
          };
          // (the user leaves the question whether it is saved first; a copy has none)
          const comes = (one: any) => come.includes(one.from.split("/").pop());
          answers.rename_path = (one) => (comes(one) ? rename(one) : { ok: false, error: "Not renamed", unsaved: [one.from] });
          answers.fs_copy = (one) => (comes(one) ? copies(one) : { ok: false, error: "the disk is full" });
          await drop([`${REPO}/a.rs`, `${REPO}/b.rs`], "docs", copy);
          press("clash-replace");
          await settle();
          if (!copy) last(named("ConfirmModal", view.explorer.saving)[0], "on_close")(false, cx);
          await settle();
          const after = { ...before, ...(come.length > 0 && { [`${REPO}/docs/a.rs`]: "new a" }) };
          if (come.length > 0 && !copy) delete after[`${REPO}/a.rs`];
          expect([copy, come, disk.shot()]).toEqual([copy, come, after]);
          for (let i = 0; i < 3; i++) await key("cmd-z");
          Object.assign(answers, { rename_path: rename, fs_copy: copies });
          for (let i = 0; i < 3; i++) await key("cmd-z");
          expect([copy, come, disk.shot()]).toEqual([copy, come, before]);
        }
      }
    });

    test("a name is taken however its letters are written, and one of two alike is no old file to replace", async () => {
      await open(["docs/", "docs/cafe\u0301.txt"]);
      const both = async (paths: string[], answer: string) => (await drop(paths, "docs"), press(answer), settle());
      await both(["/Users/me/caf\u00e9.txt"], "clash-replace");
      expect(changes()).toEqual([{ type: "delete_path", path: `${REPO}/docs/cafe\u0301.txt`, undoable: true }, { type: "fs_copy", from: "/Users/me/caf\u00e9.txt", to: `${REPO}/docs/caf\u00e9.txt` }]);
      sent.length = 0;
      await both(["/a/x.txt", "/b/x.txt"], "clash-replace");
      expect(changes()).toEqual([{ type: "fs_copy", from: "/a/x.txt", to: `${REPO}/docs/x.txt` }, { type: "fs_copy", from: "/b/x.txt", to: `${REPO}/docs/x.txt`, unique: true }]);
      expect([disk.has(`${REPO}/docs/x copy.txt`), toasts]).toEqual([true, []]);
    });

    test("rows move to where they are dropped, the Finder's files are copied there", async () => {
      await open();
      await drop([`${REPO}/README.md`, `${REPO}/zoo.txt`], "src");
      expect(changes()).toEqual(["README.md", "zoo.txt"].map((name) => ({ type: "rename_path", from: `${REPO}/${name}`, to: `${REPO}/src/${name}` })));
      sent.length = 0;
      await drop(["/Users/me/pic.png"], "src/a.rs"); // on a file: in its folder
      await drop(["/Users/me/pic.png"]);
      expect(changes()).toEqual(["src/", ""].map((folder) => ({ type: "fs_copy", from: "/Users/me/pic.png", to: `${REPO}/${folder}pic.png` })));
      // nowhere else, into itself, and a tab
      sent.length = 0;
      await drop([`${REPO}/src`]);
      await drop([`${REPO}/src`], "src/deep");
      await drop(["/deckhand-tab/71/zsh"], "src");
      expect([changes(), toasts]).toEqual([[], [["src cannot go into itself", "warning"]]]);
    });

    test("paths are typed so that no shell reads more in them", () => {
      expect(pathsToType(["/a b/it's", "-rf"])).toBe(`'/a b/it'\\''s' './-rf' `);
      expect(pathsToType([`${REPO}/src/a.rs`, `${REPO}/a;b`, "/etc/x", `${REPO}/#x`], { agent: true, cwd: REPO })).toBe("src/a.rs 'a;b' '/etc/x' './#x' ");
      expect(pathsToType(["/a\nrm"])).toBe("");
    });
  });

  describe("undo", () => {
    test("whatever was done, undoing all of it is how it was, and doing it again is how it became", async () => {
      let seed = 7;
      const pick = (n: number) => (seed = (seed * 48271) % 2147483647) % n;
      const kinds = new Set<string>();
      for (let round = 0; round < 60; round++) {
        disk = new Disk(["src/", "src/a", "src/deep/b", "docs/", "c", "d"].map((path) => `${REPO}/${path}`));
        answers = disk.answers();
        stamps = disk.stamp;
        const ops = new Ops(async (request: any) => (assertCommand(request), answers[request.type](request)), () => {});
        const shots = [disk.shot()];
        for (let i = 0; i < 8; i++) {
          const paths = [...disk.files.keys()];
          const one = paths[pick(paths.length)];
          const folders = [REPO, ...paths.filter((path) => disk.files.get(path)!.dir && !path.startsWith(one))];
          const into = folders[pick(folders.length)];
          const before = ops.of(REPO).undo.length;
          const kind = ["create", "folder", "move", "copy", "trash"][pick(5)];
          if (!one && ["move", "copy", "trash"].includes(kind)) continue;
          if (kind === "create" || kind === "folder") await ops.create(REPO, `${into}/n${i}`, kind === "folder");
          if (kind === "move") await ops.move(REPO, [{ from: one, to: `${into}/m${i}` }]);
          if (kind === "copy") await ops.copy(REPO, [{ from: one, to: `${into}/k${i}` }, { from: one, to: one, unique: true }]);
          if (kind === "trash") await ops.trash(REPO, [one]);
          if (ops.of(REPO).undo.length > before) shots.push(disk.shot()), kinds.add(kind);
        }
        for (const turn of [0, 1]) {
          for (let i = shots.length - 2; i >= 0; i--) expect([round, turn, i, (await ops.back(REPO, "undo"), disk.shot())]).toEqual([round, turn, i, shots[i]]);
          for (let i = 1; i < shots.length; i++) expect([round, turn, i, (await ops.back(REPO, "redo"), disk.shot())]).toEqual([round, turn, i, shots[i]]);
        }
      }
      expect([kinds.size, toasts]).toEqual([5, []]);
    });

    test("what somebody wrote to since stays, and so does what took a file's place", async () => {
      await open();
      const refuses = async (change: () => void, why: string) => {
        change();
        const before = disk.shot();
        toasts.length = 0;
        await key("cmd-z");
        expect([toasts, disk.shot()]).toEqual([[[expect.stringContaining(why), expect.any(String)]], before]);
      };
      press("files-new-file");
      await settle();
      await enter("new.md");
      await refuses(() => (disk.files.get(`${REPO}/new.md`)!.text = "words"), "new.md changed since");
      await key("r", "f2");
      await enter("moved.md");
      await refuses(() => disk.make(`${REPO}/README.md`), "already exists"); // the core's own word
      await refuses(() => disk.make(`${REPO}/moved.md`), "moved.md is another file now");
      await key("z", "cmd-backspace");
      await refuses(() => disk.make(`${REPO}/zoo.txt`), "its place is taken");
      disk.files.delete(`${REPO}/zoo.txt`);
      // where the system does not say which file one is
      stamps = (path) => disk.stamp(path) && { ...disk.stamp(path), file: null };
      press("files-new-file");
      await settle();
      await enter("untold.md");
      await refuses(() => {}, "files cannot be told apart");
      [stamps] = [disk.stamp, view.explorer.ops.of(REPO).undo.pop()];
      await key("cmd-z"); // and can be tried again
      expect(disk.has(`${REPO}/zoo.txt`)).toBe(true);
    });

    test("each of several is known as it was made, whatever happens to it while the rest are", async () => {
      await open();
      const { ops } = view.explorer;
      const own = answers.fs_copy;
      answers.fs_copy = async (request: any) => {
        if (request.to.endsWith("big")) disk.files.get(`${REPO}/small`)!.text = "words"; // saved in an editor
        return own(request);
      };
      await ops.copy(REPO, [{ from: "/a/small", to: `${REPO}/small` }, { from: "/a/big", to: `${REPO}/big` }]);
      await ops.back(REPO, "undo");
      expect([disk.has(`${REPO}/small`), toasts]).toEqual([true, [["Not undone: small changed since", "warning"]]]);
    });

    test("twenty of them are kept, for each checkout, and a new one ends what could be done again", async () => {
      await open([]);
      const { ops } = view.explorer;
      for (let i = 0; i < 25; i++) await ops.create(REPO, `${REPO}/n${i}`, false);
      expect([ops.of(REPO).undo.length, ops.of("/work/site").undo.length]).toEqual([20, 0]);
      await ops.back(REPO, "undo");
      expect(ops.next(REPO, "redo")).toBe("Put n24 back");
      await ops.create(REPO, `${REPO}/other`, false);
      expect(ops.next(REPO, "redo")).toBe("");
    });

    test("one thing at a time", async () => {
      await open();
      const answer = hold("fs_copy");
      await right("README.md");
      await run("duplicate");
      expect(last(line("README.md"), "busy")).toBe(true);
      await key("cmd-backspace");
      expect([changes().length, toasts]).toEqual([1, [["Another file operation is still running", "warning"]]]);
      await answer({ ok: true, data: { path: `${REPO}/README copy.md`, skipped: [{ path: ".env", why: "a credential: not copied" }] } });
      expect([last(line("README.md"), "busy"), toasts.at(-1)]).toEqual([false, ["Left out of the copy: .env", "warning"]]);
    });
  });

  describe("the file in front", () => {
    const FRONT = { desk: { ...DESK, left_tab: "files" }, panes: { sessions: [{ session: 7, ide: { active: 41, focused: 1, panes: [{ id: 1, active: 41 }] } }] } };

    test("is marked when it is asked for, in the folders it is in", async () => {
      await open(undefined, FRONT);
      const ask = async (what: string, n: number) => (setUi({ explorer_ask: { what, n } }), settle());
      await ask("reveal", 1);
      expect([cursor(), listed().includes("src/deep/b.rs")]).toEqual(["src/deep/b.rs", true]);
      await ask("collapse", 2);
      expect(listed()).toHaveLength(4);
      await ask("reveal", 3);
      expect(cursor()).toBe("src/deep/b.rs");
      // each is asked once
      expect(store.getState().ui.explorer_ask).toBeUndefined();
      sent.length = 0;
      setUi({ ide_tab: "changes" });
      await settle();
      expect(of("editor_state")).toEqual([]);
    });

    test("is followed only when the user has it so", async () => {
      await open(undefined, FRONT);
      expect(of("editor_state")).toEqual([]);
      press("files-more");
      await run("follow");
      expect(cursor()).toBe("src/deep/b.rs");
      press("files-more");
      expect(view.explorer.menu.items.find((one: any) => one.id === "follow").checked).toBe(true);
    });
  });
});

describe("the changes", () => {
  const open = async (files: any = FILES) => {
    start(Ide, { ide_open: true, ide_tab: "changes" }, { ...VIEWS, files });
    await settle();
  };
  const groups = () => named("Section").map((one) => [one.args[0], last(one, "count")]);

  test("are in groups with counts; a partly staged file is in two, one of the branch's commits in a folded one", async () => {
    await open();
    expect(groups()).toEqual([["Staged", 1], ["Unstaged", 2], ["Untracked", 1], ["Committed", 1]]);
    expect(named("Badge").map((one) => one.args[0])).toEqual(["M", "M", "D", "?"]);
    expect(named("Text", "+3")).toHaveLength(2);
    expect(named("Text", "-8")).toHaveLength(1);
    for (const files of [uncommitted(CHANGED), []]) for (const file of files) expect(changeGroups(files).some((group: any) => group.files.includes(file))).toBe(true);
  });

  /** The rows of the changes that are marked, by their group. */
  const marked = () => named("Row").filter((one) => last(one, "id")?.startsWith("change:") && last(one, "selected")).map((one) => last(one, "id").slice(7));
  const key = (keystroke: string) => draw().map((one) => last(one, "on_key_down")).find(Boolean)({ keystroke }, cx);
  /** The core's view once it has the change chosen. */
  const chosen = (path: string, more: any = {}) => ({ ...FILES, changes: { ...FILES.changes, files: CHANGED.map((file) => (file.path === path ? { ...file, selected: true, showing_staged: false, ...more } : file)) } });

  test("a press shows it in the big area, whichever half of it, and never in the drawer", async () => {
    await open();
    const [staged, unstaged] = named("Row").filter((one) => last(one, "label") === "src/a.rs");
    last(staged, "on_click")({}, cx);
    expect(marked()).toEqual(["staged:M:src/a.rs"]); // at once
    await settle();
    last(unstaged, "on_click")({}, cx);
    await settle();
    const select = { type: "changes_select", tab_id: 30, path: "src/a.rs", scope: "uncommitted", status: "M" };
    expect(sent).toEqual([{ ...select, staged: true }, { ...select, staged: false }]);
    expect(marked()).toEqual(["unstaged:M:src/a.rs"]); // taken, and the view that says so is yet to come
    // then it is marked as the core has it
    show({ files: chosen("src/a.rs", { showing_staged: true, diff: "@@ -1 +1 @@\n-old\n+new" }) });
    expect(marked()).toEqual(["staged:M:src/a.rs"]);
    expect(named("Text", "+new")).toEqual([]);
    show({ files: { ...FILES, changes: { ...FILES.changes } } });
    expect(marked()).toEqual([]);
    // one that is refused is not marked
    answers.changes_select = () => ({ ok: false, error: "that file no longer has changes" });
    last(row("new.md"), "on_click")({}, cx);
    expect(marked()).toEqual(["untracked:untracked:new.md"]);
    await settle();
    expect(marked()).toEqual([]);
  });

  test("the arrow keys go through the list from the one that is shown, and keep the keyboard", async () => {
    await open();
    const went = async (...keys: string[]) => {
      sent.length = 0;
      for (const one of keys) {
        key(one);
        await settle();
      }
      expect(view.keys.is_focused()).toBe(true);
      return sent.map((one) => [one.path, one.staged]);
    };
    view.keys.focus();
    expect(await went("up")).toEqual([["src/a.rs", true]]);
    expect(await went("up")).toEqual([]); // that is the first
    expect(await went("down", "down", "down", "down")).toEqual([["src/a.rs", false], ["src/gone.rs", false], ["new.md", false]]);
    expect(await went("up")).toEqual([["src/gone.rs", false]]);
    expect(await went("enter")).toEqual([["src/gone.rs", false]]); // its tab was closed, say
    expect(await went("left", "cmd-down")).toEqual([]);
    // it is committed: the next one took its place
    show({ files: { ...FILES, changes: { ...FILES.changes, files: CHANGED.filter((file) => file.path !== "src/gone.rs") } } });
    expect(await went("down")).toEqual([["new.md", false]]);
    // on a button of a row, Enter is the button's
    keyboard = null;
    sent.length = 0;
    key("enter");
    await settle();
    expect(sent).toEqual([]);
  });

  test("what the branch committed unfolds, and is looked at like the rest but not staged", async () => {
    await open();
    expect(row("old.rs")).toBeUndefined();
    press("commits-fold");
    last(row("old.rs"), "on_click")({}, cx);
    await settle();
    expect(sent).toEqual([{ type: "changes_select", tab_id: 30, path: "old.rs", scope: "committed", status: "A", staged: false }]);
    expect(["stage", "revert", "unstage"].map((id) => button(`${id}:committed:A:old.rs`))).toEqual([undefined, undefined, undefined]);
    // a file that was committed and changed again is two
    const both = [{ ...CHANGED[1], path: "old.rs", status: "M" }, { ...CHANGED[3], selected: true }];
    show({ files: { ...FILES, changes: { ...FILES.changes, files: both } } });
    expect(marked()).toEqual(["committed:A:old.rs"]);
    key("space");
    key("k");
    await settle();
    expect(sent.slice(1).map((one) => [one.type, one.scope])).toEqual([["changes_select", "uncommitted"]]);
  });

  test("J, K and the buttons go through the files; Space stages one and goes on to the next", async () => {
    await open();
    view.keys.focus();
    for (const go of [() => key("j"), () => key("j"), () => key("k"), () => press("change-next")]) {
      go();
      await settle();
    }
    expect(sent.map((one) => [one.path, one.staged])).toEqual([["src/a.rs", true], ["src/a.rs", false], ["src/a.rs", true], ["src/a.rs", false]]);
    sent.length = 0;
    key("space");
    await settle();
    expect(sent.map((one) => [one.type, one.path])).toEqual([["changes_stage", "src/a.rs"], ["changes_select", "src/gone.rs"]]);
    // one that is refused stays the one that is chosen
    answers.changes_stage = () => ({ ok: false, error: "no" });
    sent.length = 0;
    key("space");
    await settle();
    expect(sent.map((one) => one.type)).toEqual(["changes_stage"]);
  });

  test("a whole group is staged a file at a time, without conflicts and secrets, and can be stopped", async () => {
    const more = ["b.rs", "c.rs", "d.rs"].map((path) => ({ ...CHANGED[1], path, status: "M" }));
    const odd = [{ ...CHANGED[1], path: "both.rs", status: "U" }, { ...CHANGED[1], path: ".env", status: "M", credential: true }];
    await open({ ...FILES, changes: { ...FILES.changes, files: [CHANGED[0], ...more, ...odd] } });
    const held: any[] = [];
    answers.changes_stage = () => new Promise((done) => held.push(done));
    press("all:unstaged");
    await settle();
    expect(of("changes_stage").map((one) => one.path)).toEqual(["src/a.rs"]); // the core does one at a time
    expect(last(button("stage:unstaged:M:b.rs"), "disabled")).toBe(true);
    held[0]({ ok: true });
    await settle();
    press("all:unstaged"); // enough
    held[1]({ ok: false, error: "the index is locked" });
    await settle();
    expect(of("changes_stage").map((one) => [one.path, one.status])).toEqual([["src/a.rs", "M"], ["b.rs", "M"]]);
    expect(toasts.map(([text]) => text)).toEqual(["b.rs: the index is locked", "Left out, stage by itself: both.rs, .env"]);
    press("all:staged");
    await settle();
    expect(of("changes_unstage")).toEqual([{ type: "changes_unstage", tab_id: 30, path: "src/a.rs", status: "M" }]);
  });

  test("of several chosen before the tab is there, only the last is shown", async () => {
    let opened: any;
    answers.changes_list = () => ({ ok: true, data: { files: CHANGED } });
    answers.changes_open = () => new Promise((done) => (opened = () => done({ ok: true, created_id: 31 })));
    await open({ ...FILES, changes: { repos: [], selected: 0, files: [] } });
    last(row("src/gone.rs"), "on_click")({}, cx);
    const first = opened;
    last(row("new.md"), "on_click")({}, cx);
    opened();
    await settle();
    first();
    await settle();
    expect(of("changes_select").map((one) => one.path)).toEqual(["new.md"]);
  });

  test("once staged, the mark follows the file to its other half", async () => {
    await open(chosen("new.md"));
    expect(marked()).toEqual(["untracked:untracked:new.md"]);
    const files = [{ ...CHANGED[2], status: "A", staged: true, unstaged: false, untracked: false, selected: true, showing_staged: true }];
    show({ files: { ...FILES, changes: { ...FILES.changes, files } } });
    expect(marked()).toEqual(["staged:A:new.md"]);
  });

  describe("with none of this Mac's sessions on screen", () => {
    const NO_TAB = { ...FILES, changes: { repos: [], selected: 0, files: [] } };
    const DECK = { left_tab: "files", session_project: 1, current_session: 0 };
    const FOLDER = { id: 12, project: 1, agent: "files", cwd: REPO, shown_at: 1 };
    const AGENT = { id: 7, project: 1, agent: "pi", cwd: REPO, shown_at: 9 };
    const without = async (files: any[], open: any[] = [], more: any = {}) => {
      sent.length = toasts.length = 0;
      answers.changes_list = () => ({ ok: true, data: { files, ...more.listed } });
      answers.changes_open ??= () => ({ ok: true, created_id: 31 });
      start(Ide, { ide_open: true, ide_tab: "changes", ...more.ui }, { ...VIEWS, desk: DECK, sessions: { open }, files: NO_TAB, ...more.views });
      await settle();
    };
    const click = (path: string) => last(row(path), "on_click")({}, cx);
    const did = () => sent.filter((one) => one.type !== "changes_list");
    const select = (path: string) => expect.objectContaining({ type: "changes_select", tab_id: 31, path });
    const told = () => (store.getState() as any).ui.ide_note?.title;

    test("one of the folder's own is asked for by its id, the core's Files session first", async () => {
      const away = { ...AGENT, id: 9, machine: 2, shown_at: 99 };
      const cases: [any[], number, any?][] = [
        [[AGENT, FOLDER, away], 12],
        [[{ ...AGENT, id: 6, shown_at: 3 }, AGENT, away, { ...AGENT, id: 5, cwd: "/work/site", shown_at: 50 }], 7],
        [[{ ...away }, AGENT], 7, { views: { desk: { ...DECK, current_session: 9 } }, ui: { ide_root: REPO } }],
      ];
      for (const [open, session, more] of cases) {
        await without(CHANGED, open, more);
        click("src/gone.rs");
        await settle();
        expect(did()).toEqual([{ type: "changes_open", session, path: REPO }, select("src/gone.rs")]);
      }
    });

    test("a changed file is opened when there is none, once, and stays: no tab is closed or replaced", async () => {
      let opened: any;
      answers.open_file = () => new Promise((done) => (opened = () => ((keyboard = null), show({ desk: { ...DECK, current_session: 12 } }), done({ ok: true, created_id: 55 }))));
      for (const [path, file] of [["new.md", "new.md"], ["src/gone.rs", "src/a.rs"]]) {
        await without(CHANGED);
        click(path);
        await settle();
        click("src/gone.rs"); // before the first is answered
        opened();
        await settle();
        expect(did()).toEqual([{ type: "open_file", path: `${REPO}/${file}` }, { type: "changes_open", path: REPO }, select("src/gone.rs")]);
        expect(view.keys.is_focused()).toBe(true); // the file had taken the keyboard
      }
    });

    test("the drawer stays in the folder that was asked for, though its session comes on screen", async () => {
      answers.open_file = () => (show({ desk: { ...DECK, current_session: 12 } }), { ok: true, created_id: 55 });
      await without(CHANGED, [], { ui: { ide_root: "/work/site" } });
      click("new.md");
      await settle();
      expect([did().map((one) => one.type), (store.getState() as any).ui.ide_root]).toEqual([["open_file", "changes_open", "changes_select"], "/work/site"]);
    });

    test("in a folder of a repository, it is a file of that folder", async () => {
      const files = ["api/x.go", "apps/web/a.ts", "apps/web/b.ts"].map((path) => ({ ...CHANGED[1], status: "M", path }));
      const at = (root: string, listed: any) => without(files, [], { listed, views: { files: { ...NO_TAB, root, worktrees: [] } } });
      await at("/work/mono/apps/web", { root: "/work/mono" });
      click("api/x.go");
      await settle();
      expect(of("open_file")).toEqual([{ type: "open_file", path: "/work/mono/apps/web/a.ts" }]);
      // the core has the folder by its real name
      await at("/tmp/mono", { root: "/private/tmp/mono" });
      click("api/x.go");
      await settle();
      expect(of("open_file")).toEqual([{ type: "open_file", path: "/private/tmp/mono/api/x.go" }]);
    });

    test("nothing is opened when no file of it can be: the big area says so, until that is no longer so", async () => {
      const closed = [CHANGED[1], { ...CHANGED[2], path: ".env", credential: true }, { ...CHANGED[2], path: "a.bin", binary: true }, { ...CHANGED[2], path: "sub/" }];
      const press_it = async () => {
        await without(closed);
        click("src/gone.rs");
        await settle();
        expect([did(), told(), marked()]).toEqual([[], "deckhand has no session yet", []]);
      };
      await press_it();
      for (const gone of [() => setUi({ ide_tab: "tree" }), () => setUi({ ide_open: false }), () => setUi({ ide_root: "/work/site" }), () => show({ desk: { ...DECK, current_session: 7 } })]) {
        await press_it();
        gone();
        await settle();
        expect(told()).toBeUndefined();
      }
      // so it does when the core refuses the file, which says why
      answers.open_file = () => ({ ok: false, error: "Open a session to open files outside a project" });
      await without(CHANGED);
      press("stage:unstaged:M:src/a.rs");
      await settle();
      expect([did().map((one) => one.type), told(), toasts]).toEqual([["open_file"], "deckhand has no session yet", [["Open a session to open files outside a project", "danger"]]]);
      // and the next try starts without it
      answers.open_file = () => ({ ok: true, created_id: 55 });
      click("new.md");
      await settle();
      expect(told()).toBeUndefined();
    });

    test("a checkout that was left while its session was made gets no Changes tab", async () => {
      let opened: any;
      answers.open_file = () => new Promise((done) => (opened = () => done({ ok: true, created_id: 55 })));
      await without(CHANGED);
      click("new.md");
      setUi({ ide_root: "/work/site" });
      opened();
      await settle();
      expect(did().map((one) => one.type)).toEqual(["open_file"]);
    });
  });

  test("what is chosen in one checkout is not in the next", async () => {
    const listed = [CHANGED[0], CHANGED[1], CHANGED[2]];
    answers.changes_list = () => ({ ok: true, data: { files: listed } });
    // taken by the core, whose view does not move
    await open();
    last(row("new.md"), "on_click")({}, cx);
    await settle();
    expect(marked()).toEqual(["untracked:untracked:new.md"]);
    setUi({ ide_root: "/work/site" });
    await settle();
    expect(marked()).toEqual([]);
    answers.changes_open = () => ({ ok: true, created_id: 31 });
    key("down"); // from the top, not from where it was in the other
    await settle();
    expect(of("changes_select").at(-1)).toMatchObject({ tab_id: 31, path: "src/a.rs", staged: true });
    // on its way still
    let opened: any;
    answers.changes_open = () => new Promise((done) => (opened = () => done({ ok: true, created_id: 31 })));
    await open({ ...FILES, changes: { repos: [], selected: 0, files: [] } });
    sent.length = 0;
    last(row("new.md"), "on_click")({}, cx);
    setUi({ ide_root: "/work/site" });
    await settle();
    expect(marked()).toEqual([]);
    opened();
    await settle();
    expect([of("changes_select"), marked()]).toEqual([[], []]);
  });

  test("without a Changes tab in front they are asked for, and one is opened to act", async () => {
    answers.changes_list = () => ({ ok: true, data: { loading: false, files: [{ path: "b.rs", status: "M", scope: "uncommitted", staged: "partly", added: 2, removed: 0 }] } });
    answers.changes_open = () => ({ ok: true, created_id: 31 });
    await open({ ...FILES, changes: { repos: [], selected: 0, files: [] } });
    expect(sent[0]).toEqual({ type: "changes_list", path: REPO });
    expect(groups()).toEqual([["Staged", 1], ["Unstaged", 1]]);
    last(row("b.rs"), "on_click")({}, cx);
    await settle();
    expect(of("changes_open")).toEqual([{ type: "changes_open", path: REPO }]);
    expect(of("changes_select").map((one) => one.tab_id)).toEqual([31]);
  });

  describe("of a project in a folder of its repository", () => {
    const TOP = "/work/mono";
    const AT = `${TOP}/apps/web`;
    const CHANGE = { ...CHANGED[0], path: "apps/web/src/a.ts" };
    const inside = (root: string, repos: any[], worktrees: string[] = [TOP]) => ({
      ...FILES, root, visible: [], worktrees: worktrees.map((path) => ({ path, branch: "main", current: path === root })),
      changes: { ...FILES.changes, repos, root: repos.at(-1).root, selected: repos.at(-1).tab_id, files: [CHANGE] },
    });

    test("are the repository's: its tab is used again", async () => {
      await open(inside(AT, [{ tab_id: 30, root: TOP }]));
      expect(groups()).toEqual([["Staged", 1], ["Unstaged", 1]]);
      last(row(CHANGE.path), "on_click")({}, cx);
      await settle();
      press(`stage:unstaged:M:${CHANGE.path}`);
      await settle();
      expect(sent.map((one) => [one.type, one.tab_id])).toEqual([["changes_select", 30], ["changes_stage", 30]]);
    });

    test("are never those of a repository it is not in, or of one around its own", async () => {
      const cases: [string, any[], string[]][] = [
        ["/work/mono-two", [{ tab_id: 30, root: TOP }], []],
        [`${TOP}/.worktrees/fix`, [{ tab_id: 30, root: TOP }], [TOP, `${TOP}/.worktrees/fix`]],
      ];
      for (const [root, repos, worktrees] of cases) {
        sent.length = 0;
        answers.changes_open = () => ({ ok: true, created_id: 31 });
        answers.changes_list = () => ({ ok: true, data: { files: [{ path: "b.rs", status: "M", scope: "uncommitted", staged: "none" }] } });
        await open(inside(root, repos, worktrees));
        press("stage:unstaged:M:b.rs");
        await settle();
        expect([of("changes_open"), of("changes_stage").map((one) => one.tab_id)]).toEqual([[{ type: "changes_open", path: root }], [31]]);
      }
      // both open: the deepest
      expect(repoRoot(`${TOP}/vendor/lib/src`, { changes: { repos: [{ root: `${TOP}/vendor/lib` }, { root: TOP }] } })).toBe(`${TOP}/vendor/lib`);
      expect([repoRoot(TOP, { changes: { root: AT } }), repoRoot("", FILES), repoRoot(AT, undefined)]).toEqual(["", "", ""]);
    });
  });

  test("stage, unstage and revert name the entry; the core asks before it reverts", async () => {
    await open();
    answers.changes_discard = () => ({ ok: false, error: "needs_confirmation", needs_confirmation: { summary: "Discard?", by: "user", token: "" } });
    for (const id of ["unstage:staged:M:src/a.rs", "stage:unstaged:D:src/gone.rs", "revert:untracked:untracked:new.md"]) {
      press(id);
      expect(last(button(id), "loading")).toBe(true); // and nothing else can start
      press("stage:unstaged:M:src/a.rs");
      await settle();
    }
    expect(sent).toEqual([
      { type: "changes_unstage", tab_id: 30, path: "src/a.rs", status: "M" },
      { type: "changes_stage", tab_id: 30, path: "src/gone.rs", status: "D" },
      { type: "changes_discard", tab_id: 30, path: "new.md", status: "untracked" },
    ]);
    expect(toasts).toEqual([]);
  });

  test("a commit needs a message and something staged, and keeps the message when it is refused", async () => {
    await open();
    const disabled = () => last(button("commit"), "disabled");
    expect(disabled()).toBe(true);
    view.message.set_value("Fix it ");
    expect(disabled()).toBe(false);
    answers.changes_commit = () => ({ ok: false, error: "the hook said no" });
    press("commit");
    await settle();
    expect([view.message.value(), toasts]).toEqual(["Fix it ", [["the hook said no", "danger"]]]);
    answers = {};
    // ⌘Return commits from the message and from the list
    key("cmd-enter");
    await settle();
    expect(of("changes_commit").at(-1)).toEqual({ type: "changes_commit", tab_id: 30, message: "Fix it" });
    expect(view.message.value()).toBe("");
    view.message.set_value("More");
    show({ files: { ...FILES, changes: { ...FILES.changes, files: CHANGED.slice(1) } } });
    expect(disabled()).toBe(true);
    key("cmd-enter");
    await settle();
    expect(of("changes_commit")).toHaveLength(2);
  });

  test("none, still reading, and no repository", async () => {
    await open({ ...FILES, changes: { ...FILES.changes, files: [] } });
    expect(titles()).toEqual(["No changes"]);
    show({ files: { ...FILES, changes: { ...FILES.changes, files: [], loading: true } } });
    expect(titles()).toEqual(["Reading the changes…"]);
    answers.changes_list = () => ({ ok: false, error: "not in a git repository" });
    await open({ ...FILES, changes: { repos: [], selected: 0, files: [] } });
    expect(titles()).toEqual(["No changes to show"]);
    expect(toasts).toEqual([]);
  });
});

test("a file that is dropped on the commit message is taken for nothing, so the window does not open it", async () => {
  start(Ide, { ide_open: true, ide_tab: "changes" });
  await settle();
  const box = draw().find((one) => one.component === "div" && all({ drawn: one }).some((inside) => inside.component === "TextArea") && last(one, "on_drop"))!;
  last(box, "on_drop")({ paths: ["/tmp/a.txt"] }, cx);
  expect(toasts).toEqual([]);
});

describe("the search", () => {
  const FOUND = [
    { path: `${REPO}/docs/b.md`, rel: "docs/b.md", count: 1, hits: [{ line: 3, column: 3, text: "A needle.", at: [2, 8] }] },
    { path: `${REPO}/src/a.rs`, rel: "src/a.rs", count: 2, hits: [{ line: 12, column: 9, text: "let needle = 1;", at: [4, 10] }, { line: 40, column: 1, text: "needles();", at: [0, 6] }] },
  ];
  const search = () => view.search;
  const open = async (ui = {}) => {
    start(Ide, { ide_open: true, ide_tab: "search", ...ui });
    await settle();
  };
  const find = async (text: string, found: any[] = FOUND, more = false) => {
    search().words.set_value(text);
    await typed();
    if (found.length > 0) looks.at(-1)!.say({ files: found });
    looks.at(-1)!.say({ done: true, more });
    looks.at(-1)!.say(null);
    await settle();
  };
  const rows = () => search().list.rows.map((one: any) => one.id);
  const opened = () => of("open_file").map(({ path, line, col, preview }) => [path.slice(REPO.length + 1), line, col, preview]);

  test("looks once the typing stops, and shows by file what comes, as it comes", async () => {
    await open();
    expect([search().words.focused, titles()]).toEqual([1, ["Search this project"]]);
    for (const text of ["n", "need", "needle"]) search().words.set_value(text);
    expect(looks).toEqual([]);
    await typed();
    expect(looks.map((one) => one.request)).toEqual([{ type: "search", root: REPO, text: "needle", case: false, word: false, regex: false, ignored: false, include: "", exclude: "" }]);
    expect(titles()).toEqual(["Searching…"]);
    looks[0].say({ files: FOUND.slice(0, 1) });
    await settle();
    expect(rows()).toEqual(["/docs/b.md", "docs/b.md:3:3"]);
    const [, { hits, ...file }] = FOUND; // in two portions
    looks[0].say({ files: [{ ...file, hits: hits.slice(0, 1) }] });
    looks[0].say({ files: [{ ...file, rest: true, hits: hits.slice(1) }] });
    looks[0].say({ done: true, more: true });
    await settle();
    expect(rows()).toEqual(["/docs/b.md", "docs/b.md:3:3", "/src/a.rs", "src/a.rs:12:9", "src/a.rs:40:1"]);
    expect(search().list.rows[3]).toMatchObject({ label: "let needle = 1;", at: [4, 10], lead: "12" });
    expect(named("Text", "3+")).toHaveLength(1);
    expect(sent).toEqual([]);
  });

  test("a great many come in, and a file at the top is in no folder", async () => {
    await open();
    const hits = Array.from({ length: 400 }, (_, i) => ({ line: i + 1, column: 1, text: "needle", at: [0, 6] }));
    await find("needle", [{ path: `${REPO}/README.md`, rel: "README.md", count: 400, hits }]);
    expect(rows()).toHaveLength(401);
    expect(search().list.rows[0]).toMatchObject({ label: "README.md", detail: "" });
    expect(named("Text", "400 in 1 file")).toHaveLength(1);
  });

  test("the next key stops it, and what it still says is for nobody", async () => {
    await open();
    await find("needle");
    search().words.set_value("other");
    await typed();
    const [, other] = looks;
    expect(rows()).toHaveLength(5); // until there is another answer
    search().words.set_value("others");
    expect(other.stopped).toBe(true);
    other.say({ files: FOUND.slice(0, 1) });
    await settle();
    expect(rows()).toHaveLength(5);
    last(named("RowList")[0], "on_open")("src/a.rs:40:1", false, cx); // a stale click must not open the file either
    search().words.fire("submit"); // at once, and it opens nothing of the old ones
    expect([looks.length, opened()]).toEqual([3, []]);
    looks[2].say({ done: true, more: false });
    looks[2].say(null);
    await settle();
    expect([rows(), titles()]).toEqual([[], ["No matches"]]);
  });

  test("the switches and the globs are part of what it asks, and what is wrong is said", async () => {
    await open();
    await find("needle");
    for (const id of ["search-case", "search-word", "search-regex", "search-files"]) press(id);
    last(named("Switch", "search-ignored")[0], "on_change")(true, cx);
    search().include.set_value("src/**");
    search().exclude.set_value("*.lock");
    await typed();
    expect(looks).toHaveLength(2);
    expect(looks[1].request).toMatchObject({ case: true, word: true, regex: true, ignored: true, include: "src/**", exclude: "*.lock" });
    looks[1].say({ error: "unclosed group" });
    await settle();
    expect([last(named("SearchInput")[0], "invalid"), named("Text", "unclosed group").length, rows()]).toEqual([true, 1, []]);
    press("search-files"); // folds the fields away, which asks nothing
    await typed();
    expect(looks).toHaveLength(2);
  });

  test("a row opens at its line and column, by a press, by Enter and by F4 from anywhere", async () => {
    await open();
    await find("needle");
    last(named("RowList")[0], "on_open")("src/a.rs:40:1", false, cx);
    expect(opened()).toEqual([["src/a.rs", 40, 1, true]]);
    search().words.fire("submit");
    last(named("SearchInput")[0], "on_step")(1, cx);
    expect(search().list.selected()).toBe("/src/a.rs"); // the arrows go over the names of the files too
    setUi({ ide_open: false });
    for (const step of ["1 1", "2 1", "3 -1"]) {
      setUi({ ide_search_step: step });
      await settle();
    }
    expect(opened().slice(1)).toEqual([["docs/b.md", 3, 3, true], ["src/a.rs", 12, 9, true], ["src/a.rs", 40, 1, true], ["src/a.rs", 12, 9, true]]);
    expect(store.getState().ui.ide_open).toBe(false);
  });

  test("F4 opens what the files that are folded have, however they were folded", async () => {
    await open();
    await find("needle");
    for (const file of FOUND) search().list.folded.add(`/${file.rel}`);
    search().list.select(`/${FOUND[1].rel}`);
    setUi({ ide_search_step: "1 1" });
    await settle();
    expect(opened()).toEqual([["src/a.rs", 12, 9, true]]);
  });

  test("the file in front is another, and the keyboard stays where it is", async () => {
    const tabs = { main_tab: 70, items: [41, 42].map((id) => ({ id, session: 7, kind: "editor", title: `${id}`, set: "ide", pane: 1 })) };
    const front = (active: number) => ({ tabs, panes: { sessions: [{ session: 7, ide: { active, focused: 1, panes: [{ id: 1, active }] } }] } });
    start(Ide, { ide_open: true, ide_tab: "search", ide_follow: true }, { ...VIEWS, ...front(41) });
    await settle();
    await find("needle");
    const { focused } = search().words;
    show(front(42));
    await settle();
    show(front(41));
    await settle();
    expect(search().words.focused).toBe(focused);
    setUi({ ide_search_focus: 1 }); // and it is asked for as ever
    await settle();
    expect(search().words.focused).toBe(focused + 1);
  });

  test("F4 with nothing found goes to the search", async () => {
    start(Ide, { ide_open: false });
    setUi({ ide_search_step: "1 1" });
    await settle();
    expect(store.getState().ui).toMatchObject({ ide_open: true, ide_tab: "search" });
  });

  test("⌘ opens it beside the file that is there", async () => {
    answers.open_file = () => ({ ok: true, created_id: 90 });
    const aside = async (views: any) => {
      start(Ide, { ide_open: true, ide_tab: "search" }, { ...VIEWS, ...views });
      await settle();
      await find("needle");
      sent.length = 0;
      last(named("RowList")[0], "on_open")("docs/b.md:3:3", true, cx);
      await settle();
      return sent.slice(1);
    };
    const tab = { id: 41, session: 7, set: "ide" };
    const panes = (ids: number[], focused: number) => ({ sessions: [{ session: 7, ide: { focused, panes: ids.map((id) => ({ id })) } }] });
    expect(await aside({})).toEqual([]);
    expect(of("open_file")).toEqual([{ type: "open_file", path: `${REPO}/docs/b.md`, line: 3, col: 3 }]);
    expect(await aside({ tabs: { items: [tab] } })).toEqual([{ type: "split_pane", direction: "right", tab_id: 90 }]);
    expect(await aside({ tabs: { items: [tab] }, panes: panes([1, 2, 3], 2) })).toEqual([{ type: "move_tab", tab_id: 90, pane: 3 }]);
    expect(await aside({ tabs: { items: [tab] }, panes: panes([1, 2], 2) })).toEqual([{ type: "move_tab", tab_id: 90, pane: 1 }]);
  });

  test("what was looked for before is there while the field is empty", async () => {
    await open();
    for (const text of ["one", "two", "one"]) {
      await find(text);
      search().words.fire("submit");
    }
    await find("never opened");
    search().words.set_value("");
    expect(search().list.rows.map((one: any) => one.label)).toEqual(["Recent searches", "one", "two"]);
    last(named("RowList")[0], "on_open")("past:1", false, cx);
    expect([search().words.value(), looks.at(-1)!.request.text]).toEqual(["two", "two"]);
  });

  test("⇧⌘F looks for what is selected, once, and has the keyboard every time", async () => {
    await open({ ide_search_text: "chosen words" });
    expect([search().words.value(), looks.map((one) => one.request.text), store.getState().ui.ide_search_text]).toEqual(["chosen words", ["chosen words"], undefined]);
    search().words.set_value("mine");
    setUi({ ide_open: false });
    setUi({ ide_open: true });
    await settle();
    expect([search().words.focused, search().words.value()]).toEqual([2, "mine"]);
    show({ files: { ...FILES, filter: "x" } });
    await settle();
    setUi({ ide_tab: "explorer" });
    await settle();
    setUi({ ide_open: false });
    setUi({ ide_open: true });
    await settle();
    expect(search().words.focused).toBe(2);
  });

  test("another checkout is looked through instead, and git is asked once how many files it changed", async () => {
    answers.changes_list = () => ({ ok: true, data: { files: [{ path: "b.rs", status: "M", scope: "uncommitted", staged: "none" }] } });
    await open();
    await find("needle");
    setUi({ ide_root: "/work/other" });
    await settle();
    expect(looks.at(-1)!.request).toMatchObject({ root: "/work/other", text: "needle" });
    expect(named("Tabs", "ide-tabs")[0].args[1]).toEqual(["Explorer", "Changes 1", "History", "Search"]);
    await find("other");
    expect(of("changes_list")).toEqual([{ type: "changes_list", path: "/work/other" }]);
  });
});

describe("replacing what the search found", () => {
  const hit = (line: number, column: number, at: number[], instead: string | undefined = "pin") => ({ line, column, text: "needle needle", at, ...(instead !== undefined && { with: instead }) });
  const FOUND = [
    { path: `${REPO}/a.rs`, rel: "a.rs", count: 3, stays: null, hits: [hit(1, 1, [0, 6]), hit(1, 8, [7, 13]), hit(5, 1, [0, 6])] },
    { path: `${REPO}/src/b.rs`, rel: "src/b.rs", count: 1, stays: null, hits: [hit(2, 1, [0, 6])] },
    { path: `${REPO}/old.txt`, rel: "old.txt", count: 1, stays: "not UTF-8", hits: [{ line: 1, column: 1, text: "needle", at: [0, 6] }] },
  ];
  const search = () => view.search;
  const answer = async (plan: number, found: any[] = FOUND, more = false, note = "") => {
    await typed();
    looks.at(-1)!.say({ files: found });
    looks.at(-1)!.say({ done: true, more, note, plan });
    looks.at(-1)!.say(null);
    await settle();
  };
  const open = async () => {
    start(Ide, { ide_open: true, ide_tab: "search" });
    await settle();
    search().words.set_value("needle");
    await answer(0, FOUND.map((file) => ({ ...file, stays: undefined, hits: file.hits.map(({ line, column, text, at }: any) => ({ line, column, text, at })) })));
    press("search-replace");
    search().with.set_value("pin");
    await answer(7);
  };
  const all = () => last(button("search-replace-all"), "label");
  const act = (id: string, name: string) => last(named("RowList")[0], "on_act")(id, name, cx);
  const row = (id: string) => search().list.rows.find((one: any) => one.id === id);
  const rows = () => search().list.rows.map((one: any) => one.id);
  const ends = async (end: any) => {
    replaces.at(-1)!.say({ done: 1, of: 2 });
    replaces.at(-1)!.say({ over: true, places: 1, files: 1, left: [], moved: {}, ...end });
    replaces.at(-1)!.say(null);
    await settle();
  };

  test("each place shows what would be there, and the one button says how much that is", async () => {
    await open();
    expect(looks.at(-1)!.request).toMatchObject({ text: "needle", replace: "pin" });
    expect([row("a.rs:1:1"), row("old.txt:1:1")]).toMatchObject([{ with: "pin", acts: true }, { label: "needle" }]);
    expect([row("old.txt:1:1").acts, row("/old.txt").acts, row("/old.txt").detail]).toEqual([undefined, undefined, "Not replaced: not UTF-8"]);
    expect(all()).toBe("Replace 4 in 2 files");
    press("search-replace-all");
    expect(replaces.map((one) => one.request)).toEqual([{ plan: 7, out: [] }]);
  });

  test("a place or a file is left out and taken back in, and stays so while the new words change", async () => {
    await open();
    act("a.rs:1:8", "leave");
    act("a.rs:1:8", "leave");
    act("/src/b.rs", "leave");
    act("old.txt:1:1", "leave");
    expect([all(), row("a.rs:1:8").off, row("/src/b.rs").off]).toEqual(["Replace 2 in 1 file", true, true]);
    act("/src/b.rs", "take");
    expect(all()).toBe("Replace 3 in 2 files");
    search().with.set_value("pins");
    expect(last(button("search-replace-all"), "disabled")).toBe(true); // what is shown is for the old words
    press("search-replace-all");
    act("a.rs:1:1", "replace");
    act("a.rs:1:8", "take"); // the old preview must not put this back in the new plan
    expect(replaces).toEqual([]);
    await answer(8);
    expect([all(), row("a.rs:1:8").off]).toEqual(["Replace 3 in 2 files", true]);
    press("search-replace-all");
    expect(replaces.map((one) => one.request)).toEqual([{ plan: 8, out: ["a.rs:1:8"] }]);
    await ends({});
    search().words.set_value("other");
    await answer(9);
    expect(all()).toBe("Replace 4 in 2 files"); // another search leaves nothing out
  });

  test("one place goes from the list, and what is left of its line is looked at again", async () => {
    await open();
    act("a.rs:5:1", "replace");
    expect(replaces[0].request).toEqual({ plan: 7, out: [], only: "a.rs:5:1" });
    const asked = looks.length;
    await ends({});
    expect([looks.length, rows(), all()]).toEqual([asked, ["/a.rs", "a.rs:1:1", "a.rs:1:8", "/src/b.rs", "src/b.rs:2:1", "/old.txt", "old.txt:1:1"], "Replace 3 in 2 files"]);
    // (one of what is left can be taken back in by itself)
    act("/a.rs", "leave");
    act("a.rs:1:1", "take");
    expect(all()).toBe("Replace 2 in 2 files");
    act("a.rs:1:8", "take");
    act("/src/b.rs", "replace");
    await ends({});
    expect([looks.length, rows(), all()]).toEqual([asked, ["/a.rs", "a.rs:1:1", "a.rs:1:8", "/old.txt", "old.txt:1:1"], "Replace 2 in 1 file"]);
    act("a.rs:1:8", "leave");
    act("a.rs:1:1", "replace");
    await ends({ moved: { "a.rs:1:8": 5 } });
    expect(looks.at(-1)!.request).toMatchObject({ again: true, replace: "pin" });
    await answer(8, [{ ...FOUND[0], count: 1, hits: [hit(1, 5, [4, 10])] }]);
    expect(row("a.rs:1:5").off).toBe(true); // it is where it is now
  });

  test("a file that was left as it is says why, and the undo has the choices of before", async () => {
    await open();
    act("a.rs:1:8", "leave");
    press("search-replace-all");
    act("a.rs:1:8", "take"); // not while it runs
    expect(button("search-undo")).toBeUndefined();
    press("search-stop");
    expect(replaces.at(-1)!.request).toEqual({ stop: true });
    replaces.pop();
    await ends({ left: [["src/b.rs", "it changed meanwhile"]], moved: { "a.rs:1:8": 5 } });
    setUi({ ide_replaced: { n: 1, undone: false, can_undo: true } });
    await answer(8, [{ ...FOUND[0], count: 1, hits: [hit(1, 5, [4, 10])] }, FOUND[1]]);
    expect([row("/src/b.rs").detail, row("a.rs:1:5").off]).toEqual(["Not replaced: it changed meanwhile", true]);
    press("search-undo");
    expect(ran).toEqual(["undo_replace"]);
    setUi({ ide_replaced: { n: 2, undone: true, can_undo: false } });
    await settle();
    expect(looks.at(-1)!.request.again).toBeUndefined();
    await answer(9);
    expect([row("a.rs:1:8").off, all(), row("/src/b.rs").detail, button("search-undo")]).toEqual([true, "Replace 3 in 2 files", "src", undefined]);
  });

  test("other words while it runs are looked for at its end, and an error is said", async () => {
    await open();
    press("search-replace-all");
    const { length } = looks;
    search().words.set_value("other");
    await typed();
    expect(looks.length).toBe(length);
    replaces[0].say({ error: "it is gone" });
    replaces[0].say(null);
    await settle();
    expect([toasts, looks.length, looks.at(-1)!.request.text, looks.at(-1)!.request.again]).toEqual([[["it is gone", "danger"]], length + 1, "other", undefined]);
  });

  test("a search asked for while one place is replaced comes after it, and offers nothing of what was put in", async () => {
    await open();
    act("a.rs:1:8", "leave");
    act("a.rs:5:1", "replace");
    const { length } = looks;
    press("search-again");
    await settle();
    expect([looks.length, button("search-replace-all") !== undefined, last(button("search-replace-all"), "disabled")]).toEqual([length, true, true]);
    await ends({});
    expect([looks.length, looks.at(-1)!.request.again]).toEqual([length + 1, true]);
    await answer(8, [{ ...FOUND[0], hits: [hit(1, 1, [0, 6]), hit(1, 8, [7, 13]), { line: 5, column: 1, text: "needle", at: [0, 6] }] }, FOUND[1]]);
    expect(all()).toBe("Replace 2 in 2 files"); // as the list shows: the one that was done is no part of it
    press("search-replace-all");
    expect(replaces.at(-1)!.request).toEqual({ plan: 8, out: ["a.rs:1:8"] });
    // other words to put in, meanwhile: what is left out is so where it is now
    search().with.set_value("pins");
    await typed();
    await ends({ moved: { "a.rs:1:8": 5 } });
    expect(looks.at(-1)!.request).toMatchObject({ replace: "pins" });
    await answer(9, [{ ...FOUND[0], count: 1, hits: [hit(1, 5, [4, 10])] }]);
    expect([row("a.rs:1:5").off, all()]).toEqual([true, "Replace"]);
  });

  test("a file that is left out is so with all that is found in it later", async () => {
    await open();
    const nothing = { line: 1, column: 8, text: "needle needle", at: [7, 13] }; // it is there already, in other letters
    const file = (hits: any[], more: any = {}) => ({ ...FOUND[0], count: 2, hits, ...more });
    search().with.set_value("Needle");
    await typed();
    looks.at(-1)!.say({ files: [file([nothing, hit(2, 1, [0, 6])], { count: 3 })] });
    await settle();
    act("/a.rs", "leave");
    act("a.rs:2:1", "take"); // not before the others are here: they would come in with it
    looks.at(-1)!.say({ files: [file([hit(5, 1, [0, 6])], { count: 3, rest: true }), FOUND[1]] });
    looks.at(-1)!.say({ done: true, more: false, note: "", plan: 8 });
    looks.at(-1)!.say(null);
    await settle();
    expect([row("/a.rs").off, row("a.rs:5:1").off, all()]).toEqual([true, true, "Replace 1 in 1 file"]);
    search().with.set_value("pin");
    await answer(9, [file([hit(1, 8, [7, 13]), hit(5, 1, [0, 6])]), FOUND[1]]);
    expect([row("a.rs:1:8").off, all()]).toEqual([true, "Replace 1 in 1 file"]);
    press("search-replace-all");
    expect(replaces.map((one) => one.request)).toEqual([{ plan: 9, out: ["/a.rs"] }]);
    await ends({});
    await answer(10, [file([hit(1, 8, [7, 13]), hit(5, 1, [0, 6])]), FOUND[1]]);
    // one of it is taken back in: the others stay out
    act("a.rs:5:1", "take");
    expect([row("a.rs:1:8").off, all()]).toEqual([true, "Replace 2 in 2 files"]);
    press("search-replace-all");
    expect(replaces.at(-1)!.request).toEqual({ plan: 10, out: ["a.rs:1:8"] });
  });

  test("more than there is room for, and a pattern that may not be meant, are said", async () => {
    await open();
    search().with.set_value("$2");
    await answer(8, FOUND, true, "The pattern has no group 2: nothing is put in for it.");
    expect([named("Text", "There are more. Only those shown are replaced."), named("Text", "The pattern has no group 2: nothing is put in for it.")].map((one) => one.length)).toEqual([1, 1]);
  });

  test("⇧⌘H opens the row and has the keyboard in it, once there is something to look for", async () => {
    start(Ide, { ide_open: false });
    setUi({ ide_open: true, ide_tab: "search", ide_search_text: null, ide_replace_focus: 1 });
    await settle();
    expect([search().on.replace, search().words.focused, search().with.focused ?? 0]).toEqual([true, 1, 0]);
    setUi({ ide_search_text: "chosen", ide_replace_focus: 2 });
    await settle();
    expect([search().words.value(), looks.at(-1)!.request.replace, search().with.focused]).toEqual(["chosen", "", 1]);
    setUi({ ide_search_focus: 1 });
    await settle();
    expect([search().words.focused, search().with.focused]).toEqual([2, 1]);
  });
});

test("the palette has each machine by name, with what it needs now, and asks for a port or a folder there", async () => {
  const machines = [{ no: 7, name: "box", status: "offline", action: "Connect" }, { no: 8, name: "mini", status: "online", action: "", hub_add_project: true }, { no: 9, name: "far", status: "needs_login", action: "Log in…" }, { no: 10, name: "raw", status: "not_installed", action: "Install…" }];
  const views = { ...VIEWS, workspaces: { ...VIEWS.workspaces, machines } };
  const rows = (allowed = {}) => machineRows({ workspaces: { machines, allowed } }).map((one: any) => one.label);
  expect(rows()).toEqual(["Connect to box", "Remove machine box", "Open web page on mini", "Add folder on mini", "Remove machine mini", "Log in to far", "Remove machine far", "Remove machine raw"]);
  expect(rows({ machine_remove: false, machine_login: false })).toEqual(["Connect to box", "Open web page on mini", "Add folder on mini"]);
  start(Overlays, { palette_open: true }, views);
  await settle();
  const choose = async (id: string) => (last(named("CommandPalette")[0], "on_run")(id, cx), await settle());
  await choose("machine-back:7");
  await choose("machine-remove:8");
  expect(sent).toEqual([{ type: "machine_connect", no: 7 }, { type: "machine_remove", no: 8 }]);
  await choose("machine-folder:8");
  view.asking.field.set_value("~/work");
  answers.add_project = () => ({ ok: false, error: "no such folder" });
  view.asking.submit(cx);
  await settle();
  // the core says it in a toast of its own (`route_toast`): here it is only at the field
  expect([sent.at(-1), view.asking.problem, toasts]).toEqual([{ type: "add_project", cwd: "~/work", machine: 8 }, "no such folder", []]);
});

test("the palette's way to an open question shows the Inspector, which has it", async () => {
  start(Overlays, { palette_open: true });
  await settle();
  last(named("CommandPalette")[0], "on_run")("answer_action_item", cx);
  await settle();
  expect([store.getState().ui.answer_open, sent.at(-1)]).toEqual([true, { type: "set_layout", right_open: true }]);
});

test.each(["undo_replace", "take_back", "restart_session_holder"])("the palette does %s by the press itself, before anything is waited for", async (id) => {
  start(Overlays, { palette_open: true });
  await settle();
  last(named("CommandPalette")[0], "on_run")(id, cx);
  expect(ran).toEqual([id]);
  await settle();
  expect(ran).toEqual([id]);
});

test.each([
  ["take_back", { core: { state: "viewed_elsewhere" } }, { core: { state: "connected" } }],
  ["restart_session_holder", { holder_restart: true }, {}],
  ["use_previous_core", { core: { state: "connected" } }, { core: { state: "offline" } }],
])("the palette has %s only while it can be done", (id, can, cannot) => {
  const has = (ui: any) => model.paletteItems({ ui, sessions: { open: [] }, workspaces: { items: [] } }).some((one: any) => one.id === id);
  expect([has(can), has(cannot)]).toEqual([true, false]);
});

test("no state is in two places, whichever tab the IDE shows", async () => {
  for (const ide_tab of ["explorer", "changes", "search"]) {
    start(Ide, { ide_open: true, ide_tab });
    await settle();
    mountedOnce();
  }
});

describe("the overlays", () => {
  const open = async (ui: any = {}, views: any = VIEWS) => {
    start(Overlays, ui, views);
    await settle();
  };
  const layer = (name: string) => view.layers[name];
  const opened = () => Object.keys(view.layers).filter((name) => layer(name).is_open());
  const ui = () => store.getState().ui as any;
  const choose = async (name: string, id: string) => {
    layer(name).shown = false; // it has closed when it says what was chosen
    last(named("CommandPalette", layer(name))[0], "on_run")(id, cx);
    await settle();
  };

  test("take no room and send nothing while nothing is open", async () => {
    await open();
    expect(opened()).toEqual([]);
    const [root] = draw();
    expect(root.calls.map((call) => call.name)).toEqual(["absolute", "child", "child", "child", "child", "child", "child"]);
    expect(root.calls.slice(1).map((call) => call.args[0].drawn.component)).toEqual(["FormModal", "FormModal", "CommandPalette", "CommandPalette", "CommandPalette", "FormModal"]);
    expect(sent).toEqual([]);
    mountedOnce();
  });

  test("⌃Tab's list is there while the window says so, at the tab it says, and draws again for nothing else", async () => {
    const tab = (id: number, more: any = {}) => ({ id, title: `Tab ${id}`, session: 1, kind: "shell", ...more });
    const items = [...Array(30)].map((_, i) => tab(i + 1, i === 1 ? { kind: "editor", title: "a.rs", dirty: true } : i === 2 ? { waiting: true } : {}));
    await open({}, { ...VIEWS, tabs: { ...VIEWS.tabs, items } });
    const rows = () => named("HeldList").flatMap(({ calls }) => calls.filter(({ name }) => name === "option").map(({ args }) => [args[0], args[2]]));
    expect(rows()).toEqual([]);
    setUi({ tab_switcher: { tabs: [3, 2, 99, 1], at: 1 } });
    // (99 has closed, and the core's list has it no more)
    expect(rows()).toEqual([["Tab 3, waiting for you", false], ["a.rs, unsaved changes", true], ["Tab 1", false]]);
    const was = redraws;
    applyViewDelta({ type: "view.delta", rev: 1000, views: { status: { ...(VIEWS as any).status, left_width: 301 } } } as any);
    expect(redraws).toBe(was);
    // of many, those around the one it is at
    for (const [at, first, end] of [[0, 1, 12], [15, 10, 21], [29, 19, 30]]) {
      setUi({ tab_switcher: { tabs: items.map(({ id }) => id), at } });
      expect([rows().length, rows()[0][0], rows().at(-1)![0], rows().filter(([, chosen]) => chosen)]).toEqual([12, `Tab ${first}`, `Tab ${end}`, [[`Tab ${at + 1}`, true]]]);
    }
    setUi({ tab_switcher: null });
    expect([rows(), sent]).toEqual([[], []]);
  });

  test("the palette opens with its field, and its field goes with it", async () => {
    await open({ palette_open: true });
    expect(opened()).toEqual(["palette_open"]);
    layer("palette_open").shown = false; // Escape
    await settle();
    expect([opened(), "palette_open" in ui()]).toEqual([[], false]);
    setUi({ palette_open: true });
    await settle();
    expect(opened()).toEqual(["palette_open"]);
  });

  test("one closed and asked for again before it is drawn opens again", async () => {
    const at = (focus_widget: string, focus_target = "") => show({ navigation: { focus_widget, focus_target } });
    await open();
    for (const target of ["new_session", "new_chat"]) {
      at("");
      at("picker", target);
      await settle();
      expect([target, opened()]).toEqual([target, ["new_menu_open"]]);
      layer("new_menu_open").shown = false; // Escape
      await settle();
      expect([opened(), sent.at(-1)]).toEqual([[], { type: "set_focus", widget: "" }]);
    }
    at("");
    at("palette");
    at(""); // and one that is over before it is drawn does not
    await settle();
    expect(opened()).toEqual([]);
  });

  test("one that opened before the core knew takes its focus back, however early it closes", async () => {
    const at = (focus_widget: string, focus_target = "") => show({ navigation: { focus_widget, focus_target } });
    for (const [name, target] of [["palette_open", ""], ["quick_open", "open_file"]]) {
      await open();
      at("");
      sent.length = 0;
      setUi({ [name]: true, [`${name}_pending`]: true });
      await settle();
      expect([opened(), sent]).toEqual([[name], []]);
      let answer: any;
      answers.set_focus = () => new Promise((done) => (answer = done));
      layer(name).shown = false; // Escape, before the core said anything
      await settle();
      expect([opened(), sent]).toEqual([[], [{ type: "set_focus", widget: "" }]]);
      at("palette", target); // it says what was asked first
      await settle();
      expect(opened()).toEqual([]);
      at("");
      answer({ ok: true });
      delete answers.set_focus;
      await settle();
      expect([opened(), name in ui(), `${name}_pending` in ui()]).toEqual([[], false, false]);
      at("palette", target); // and later it opens as ever
      await settle();
      expect(opened()).toEqual([name]);
    }
  });

  test("a file the core opens shows the Explorer beside it, which leaves the keyboard to the file", async () => {
    await open({}, { ...VIEWS, desk: { ...VIEWS.desk, left_tab: "sessions" } });
    show({ desk: { ...VIEWS.desk, left_tab: "files" } });
    await settle();
    expect(ui()).toMatchObject({ ide_open: true, ide_tab: "explorer" });
    expect("explorer_ask" in ui()).toBe(false);
  });

  test("the palette has every section, real actions and the shortcuts of keys.json", async () => {
    await open({ palette_open: true });
    const items = layer("palette_open").items;
    expect([...new Set(items.map((item: any) => item.section))]).toEqual(["Navigation", "Sessions", "Tabs", "IDE and files", "Editor", "Git and changes", "Layout", "Themes", "Settings", "Developer", "Open sessions"]);
    expect(items.filter((item: any, i: number) => items.findIndex((one: any) => one.id === item.id) !== i)).toEqual([]);
    const actions = DECKHAND.slice(DECKHAND.indexOf("type ActionId ="), DECKHAND.indexOf("export interface Commands"));
    const own = items.filter((item: any) => !model.jump(item.id));
    expect(own.filter((item: any) => !(item.id in model.OPENS) && !actions.includes(`"${item.id}"`))).toEqual([]);
    // an editor's own keys are in no keys.json
    const keys = { ...JSON.parse(read("keys.json")), ...Object.fromEntries(EDITOR_KEYS.map(([id, , shortcut]: string[]) => [id, shortcut])) };
    expect(own.filter((item: any) => item.shortcut !== keys[item.id]).map((item: any) => [item.id, item.shortcut, keys[item.id]])).toEqual([]);
    expect(items.filter((item: any) => item.section === "Open sessions").map((item: any) => [item.label, item.detail])).toEqual([["Fix the handshake", "deckhand · Codex"]]);
  });

  describe("⌘K starts and stops as the buttons do", () => {
    const CHATS = { id: 4, label: "Chats", machine: 0, group: "chats", cwd: "/me/Chats" };
    const FAR = { ...PROJECT, id: 6, display: "far", machine: 8, launch_revision: "r" };
    const run = async (id: string, views: any = {}) => {
      sent.length = ran.length = 0;
      await open({ palette_open: true }, { ...VIEWS, workspaces: { ...VIEWS.workspaces, items: [PROJECT, CHATS, FAR] }, ...views });
      await choose("palette_open", id);
    };
    const on = (selected: number) => ({ workspaces: { selected, items: [PROJECT, CHATS, FAR], machines: [{ no: 8, name: "box" }] } });
    const question = () => named("ConfirmModal").find((one) => one.args[0].is_open());
    const waiting = (count: number, more: any = {}) => ({ status: { active_tab: 80 }, tabs: { items: [{ id: 80, session: 8, kind: "claude", machine: 0, held_texts: { count }, ...more }] } });

    test("a new chat is outside the projects, with the last agent", async () => {
      await run("new_chat");
      expect([sent, opened()]).toEqual([[{ type: "new_claude_session", project_id: 4 }], []]);
      await run("new_chat", { workspaces: { selected: 1, items: [PROJECT] } });
      expect([sent, toasts]).toEqual([[], [["The Chats folder is not available", "danger"]]]);
    });

    test("a new session is on the selected project, on its own machine", async () => {
      await run("new_session", on(1));
      expect([sent, opened(), view.project.value()]).toEqual([[], ["new_menu_open"], "1"]);
      await run("new_session", on(6));
      expect([sent, opened()]).toEqual([[{ type: "new_chat", project_id: 6, launch_revision: "r" }], []]);
    });

    test("the form says it when the selected project is not one of its own; a new chat's is on Chats", async () => {
      const says = () => named("Text").some((one) => String(one.args[0]).includes("“far” is on another machine"));
      for (const [focus_target, selected, project, said] of [["new_session", 6, "1", true], ["new_session", 1, "1", false], ["new_chat", 6, "4", false]] as const) {
        await open({}, { ...VIEWS, ...on(selected), navigation: { focus_widget: "picker", focus_target } });
        expect([focus_target, opened(), view.project.value(), says()]).toEqual([focus_target, ["new_menu_open"], project, said]);
      }
    });

    test("what cannot be taken back is always asked about, in words that hold for whatever is there at the yes", async () => {
      const jobs = (...running: boolean[]) => ({ jobs: { items: running.map((on, i) => ({ id: `${i}`, running: on })) } });
      const STOP = [["Stop all running jobs?", "Every job that runs now will be stopped, whatever it is at."], { type: "job_stop" }] as const;
      const DROP = [["Drop the waiting messages?", "Every message that waits for Claude in this tab will be dropped, and not sent."], { type: "claude_held", tab_id: 80, op: "drop" }] as const;
      for (const [id, views, [words, command], later] of [
        ["jobs_stop_all", jobs(true, false), STOP, jobs(true, true)],
        ["jobs_stop_all", jobs(true), STOP, jobs(false)],
        ["claude_held_drop", waiting(1), DROP, waiting(2)],
        ["claude_held_drop", waiting(0, { machine: 8 }), DROP, waiting(0)], // how many wait there is not known here
        ["claude_held_drop", waiting(1), DROP, { status: { active_tab: 81 }, tabs: { items: [{ id: 81, kind: "claude" }] } }], // its own tab, gone or not
      ] as const) {
        await run(id, views);
        expect([id, question()!.args.slice(1), sent, ran]).toEqual([id, [...words], [], []]);
        show(later);
        await settle();
        expect([id, question()!.args.slice(1), sent, ran]).toEqual([id, [...words], [], []]);
        const yes = last(question(), "on_confirm");
        question()!.args[0].dismiss();
        await settle();
        expect([id, question(), sent]).toEqual([id, undefined, []]); // no
        yes(cx);
        await settle();
        expect([id, sent, ran]).toEqual([id, [command], []]);
      }
    });

    test("it is about the tab that was in front when it was chosen, not one that came there since", async () => {
      let answer: any;
      answers.set_focus = () => new Promise((done) => (answer = done));
      await run("claude_held_drop", { ...waiting(1), navigation: { focus_widget: "palette" } });
      show({ status: { active_tab: 81 }, tabs: { items: [...waiting(1).tabs.items, { id: 81, kind: "claude", held_texts: { count: 5 } }] } });
      answer({ ok: true });
      delete answers.set_focus;
      await settle();
      last(question(), "on_confirm")(cx);
      await settle();
      expect(sent.at(-1)).toEqual({ type: "claude_held", tab_id: 80, op: "drop" });
    });

    test("with nothing to stop or drop it says so, and sends nothing", async () => {
      for (const [id, views, said] of [
        ["jobs_stop_all", { jobs: { items: [{ id: "a", running: false }] } }, "No job runs"],
        ["jobs_stop_all", { jobs: { items: [] } }, "No job runs"],
        ["claude_held_drop", waiting(0), "No message waits for Claude"],
        ["claude_held_drop", waiting(0, { kind: "shell" }), "“Claude: drop the waiting messages” cannot be done here now"],
      ] as const) {
        toasts.length = 0;
        await run(id, views);
        expect([id, sent, ran, question(), toasts]).toEqual([id, [], [], undefined, [[said, "info"]]]);
      }
    });

    test("the form is on the project it was opened for, also one that is hidden", async () => {
      const HIDDEN = { ...PROJECT, id: 9, display: "tidied", hidden: true };
      const items = [PROJECT, HIDDEN, { ...HIDDEN, id: 10 }];
      const shown = () => [view.project.value(), view.project.options.map((one: any) => one.value)];
      await open({ new_menu_open: true }, { ...VIEWS, workspaces: { selected: 9, items } });
      expect(shown()).toEqual(["9", ["1", "9"]]);
      show({ workspaces: { selected: 1, items } }); // something else selects another meanwhile
      await settle();
      expect(shown()).toEqual(["9", ["1", "9"]]);
    });

    test("whatever is typed, there is the way to ⌘P, which has the projects by name", async () => {
      await run("open_file");
      const { items } = layer("palette_open");
      expect(items.filter((one: any) => one.always).map((one: any) => [one.id, one.detail])).toEqual([["open_file", "By its name, with a line of it; or a session or a project"]]);
      expect(model.foundItems({ ...VIEWS, ...on(1) }, "deck", []).map((one: any) => one.id)).toContain("project:1");
    });
  });

  describe("Go to file", () => {
    const tabs = { items: [{ id: 41, kind: "editor", title: "lib.rs", set: "ide", session: 7 }, { id: 42, kind: "markdown", title: "a.md", set: "ide", session: 7 }, { id: 70, kind: "pi", title: "pi", session: 7 }] };
    const start = (active_tab = 41, ui: any = {}) => open({ quick_open: true, ...ui }, { ...VIEWS, tabs, desk: { ...VIEWS.desk, active_tab } });
    const palette = () => layer("quick_open");
    const type = async (text: string) => (last(named("CommandPalette", palette())[0], "on_type")(text, cx), await settle());
    const file = (rel: string, more: any = {}) => ({ path: `${REPO}/${rel}`, name: rel.split("/").at(-1), folder: rel.split("/").slice(0, -1).join("/"), at: [], recent: false, ...more });
    const answer = async (said: any) => (looks.at(-1)!.say(said), await settle());
    const listed = () => palette().items.map((one: any) => [one.section, one.label]);

    test("closing it stops what is looked up, and opened again it looks anew", async () => {
      await start();
      const [first] = looks;
      palette().shown = false;
      await settle();
      expect(first.stopped).toBe(true);
      setUi({ quick_open: true });
      await settle();
      first.say(null); // what was stopped ends, and says nothing
      await settle();
      expect([looks.length, looks[1]?.stopped]).toEqual([2, false]);
      await answer({ files: [file("src/a.rs")] });
      expect(listed()).toContainEqual(["Files", "a.rs"]);
    });
    const beside = async (id: string) => {
      palette().shown = false;
      last(named("CommandPalette", palette())[0], "on_aside")(id, cx);
      await settle();
    };

    test("with nothing typed: the files the user was in, sessions, projects, and the other files", async () => {
      await start();
      expect(looks.map((one) => one.request)).toEqual([{ type: "files", root: REPO, text: "", most: 50 }]);
      expect([sent, palette().settled]).toEqual([[], 0]); // the core is asked for nothing
      await answer({ files: [file("src/a.rs", { recent: true }), file("README.md")] });
      expect(listed()).toEqual([["Recent files", "a.rs"], ["Open sessions", "Fix the handshake"], ["Projects", "deckhand"], ["Files", "README.md"]]);
      expect([palette().settled, palette().items.some((one: any) => "at" in one)]).toEqual([1, false]);
      for (const [id, command] of [["session:8", { type: "focus_session", session: 8 }], ["project:1", { type: "select_project", project_id: 1 }]] as const) {
        await start();
        await choose("quick_open", id);
        expect(sent.at(-1)).toEqual(command);
      }
    });

    test("why no files are listed is said among the rest, and is nothing to choose", async () => {
      await start();
      await answer({ files: [], error: "Files are not listed here" });
      expect(palette().items[0]).toEqual({ id: "none", label: "Files are not listed here", section: "Files", disabled: true });
      expect(listed()).toContainEqual(["Open sessions", "Fix the handshake"]);
    });

    test("what is typed is looked up one at a time, and only the last of it is shown", async () => {
      await start();
      for (const text of ["m", "ma", "main"]) await type(text);
      expect(looks).toHaveLength(1);
      await answer({ files: [file("old.rs")] });
      expect([looks.map((one) => one.request.text), palette().items, palette().settled]).toEqual([["", "main"], [], 0]);
      await answer({ files: [file("src/main.rs", { at: [[0, 4]] }), file("main/b.rs")] });
      expect(palette().items.slice(0, 2)).toEqual([
        { id: `file:${REPO}/src/main.rs`, label: "main.rs", section: "Files", detail: "src", at: [0, 4] },
        { id: `file:${REPO}/main/b.rs`, label: "b.rs", section: "Files", detail: "main", at: [] }, // its folder matched
      ]);
      // the sessions and projects are still there, for the palette to find
      expect(listed().slice(2)).toEqual([["Open sessions", "Fix the handshake"], ["Projects", "deckhand"]]);
    });

    test("a file opens at its line and column, and with ⌘ beside the one there", async () => {
      await start();
      await answer({ files: [] });
      await type("main:12:5");
      expect(looks.at(-1)!.request.text).toBe("main");
      await answer({ files: [file("a:b.rs")] });
      answers.open_file = () => ({ ok: true, created_id: 50 });
      await choose("quick_open", `file:${REPO}/a:b.rs`);
      expect([of("open_file"), of("split_pane"), opened()]).toEqual([[{ type: "open_file", path: `${REPO}/a:b.rs`, line: 12, col: 5 }], [], []]);
      await start();
      await answer({ files: [file("b.rs")] });
      await beside(`file:${REPO}/b.rs`);
      expect([of("open_file").at(-1), of("split_pane")]).toEqual([{ type: "open_file", path: `${REPO}/b.rs` }, [{ type: "split_pane", direction: "right", tab_id: 50 }]]);
    });

    test("a line alone is one of the file on screen", async () => {
      for (const [tab, command] of [[41, { type: "goto", tab_id: 41, line: 120, col: 3 }], [42, { type: "markdown_scroll", tab_id: 42, line: 120 }]] as const) {
        await start(tab);
        await answer({ files: [] });
        await type(":120:3");
        await answer({ files: [] });
        expect(palette().items.map((one: any) => [one.label, one.disabled])).toEqual([["Go to line 120, column 3", false]]);
        await choose("quick_open", "line:");
        expect(sent.splice(0)).toEqual([command]);
      }
      await start(70); // an agent's tab
      await answer({ files: [] });
      await type(":7");
      await answer({ files: [] });
      expect(palette().items.map((one: any) => [one.label, one.detail, one.disabled])).toEqual([["Go to line 7", "No file is on screen", true]]);
    });

    test("@ is a symbol of the file on screen, from ⇧⌘O too", async () => {
      const symbols = [{ name: "Thing", kind: "struct", line: 3, column: 8, depth: 0 }, { name: "new", kind: "method", line: 9, column: 5, depth: 1, detail: "Thing" }];
      await start(41, { quick_open_text: "@" });
      expect([palette().query, looks.at(-1)!.request, "quick_open_text" in ui()]).toEqual(["@", { type: "symbols", tab: 41 }, false]);
      await answer({ symbols });
      expect(palette().items.map((one: any) => [one.label, one.detail])).toEqual([["Thing", "struct · line 3"], ["new", "method · Thing · line 9"]]);
      expect(looks.at(-1)!.stopped).toBe(true);
      const { settled } = palette();
      await type("@ne"); // the palette finds it itself
      expect([looks.length, palette().settled]).toEqual([1, settled + 1]);
      await choose("quick_open", "symbol:1");
      expect(sent.splice(0)).toEqual([{ type: "goto", tab_id: 41, line: 9, col: 5 }]);
      await start(42, { quick_open_text: "@" });
      await answer({ symbols: Array.from({ length: 2000 }, (_, i) => ({ name: `h${i}`, kind: "heading", line: i + 1, column: 1, depth: 0 })) });
      expect(palette().items).toHaveLength(2000);
      await choose("quick_open", "symbol:1999");
      expect(sent).toEqual([{ type: "markdown_scroll", tab_id: 42, line: 2000 }]);
      await start(70, { quick_open_text: "@" });
      expect([looks.filter((one) => one.request.type === "symbols").length, palette().items]).toEqual([2, []]);
    });

    test("an answer after it closed is dropped, and it opens empty", async () => {
      await start();
      palette().shown = false; // Escape
      await settle();
      await answer({ files: [file("late.rs")] });
      expect([palette().items, opened()]).toEqual([[], []]);
      setUi({ quick_open: true });
      await settle();
      expect(looks.at(-1)!.request.text).toBe("");
    });

    test("what is typed is words, a line and a column", () => {
      const plan = (text: string, line = 0, col = 0) => ({ text, line, col });
      expect(["main.rs:120", "main.rs:", "main.rs:12:5", ":7", "a b", " x: ", "a:b:3", ""].map(model.findPlan)).toEqual([
        plan("main.rs", 120), plan("main.rs"), plan("main.rs", 12, 5), plan("", 7), plan("a b"), plan("x"), plan("a:b", 3), plan(""),
      ]);
    });
  });

  test("an item runs its action, opens its part of the window, or shows its session", async () => {
    await open({ palette_open: true });
    await choose("palette_open", "split_right");
    expect([ran, sent, "palette_open" in ui()]).toEqual([["split_right"], [], false]);
    for (const [id, fields] of Object.entries<any>(model.OPENS)) {
      setUi({ palette_open: true });
      await settle();
      await choose("palette_open", id);
      expect([id, Object.fromEntries(Object.keys(fields).map((field) => [field, ui()[field]]))]).toEqual([id, fields]);
      setUi({ quick_open: null, new_menu_open: null, folder_open: null });
      layer("quick_open").shown = layer("folder_open").shown = false;
      await settle();
    }
    expect(ran).toEqual(["split_right"]);
    await choose("palette_open", "session:8");
    expect(sent.at(-1)).toEqual({ type: "focus_session", session: 8 });
  });

  test("one that goes leaves what is over it, and what is typed there", async () => {
    await open({ welcome_open: true });
    setUi({ new_menu_open: true });
    await settle();
    view.title.set_value("Audit");
    setUi({ welcome_open: false });
    await settle();
    expect([opened(), view.title.value(), ui().new_menu_open]).toEqual([["new_menu_open"], "Audit", true]);
  });

  test("the core's picker of projects is not the new session's form", async () => {
    await open({}, { ...VIEWS, navigation: { focus_widget: "picker", focus_target: "projects" } });
    expect([opened(), sent, model.opensFor("picker", "projects")]).toEqual([[], [], ""]);
    for (const target of ["", "new", "choose", "new_session", "new_chat", "add_project"]) expect([target, model.opensFor("picker", target)]).toEqual([target, "new_menu_open"]);
  });

  test("Open in IDE… opens a project's files, a folder's, or one the Mac's chooser gives", async () => {
    const workspaces = { ...VIEWS.workspaces, recent_folders: [{ id: "@1", label: "site", path: "/work/site" }, { id: "@2", label: "gone", path: "/gone", missing: true }, { id: "@3", label: "deckhand", path: REPO }] };
    const start = async () => {
      await open({}, { ...VIEWS, workspaces, desk: { ...VIEWS.desk, left_tab: "sessions" }, navigation: { focus_widget: "picker", focus_target: "open_folder" } });
      sent.length = 0;
    };
    await start();
    expect(opened()).toEqual(["folder_open"]);
    expect(layer("folder_open").items.map((item: any) => [item.section, item.label, item.always ?? false])).toEqual([["Projects", "deckhand", false], ["Recent folders", "site", false], ["Another folder", "Browse…", true]]);
    await choose("folder_open", `browse:${REPO}`);
    expect([sent, ui()]).toEqual([[{ type: "set_focus", widget: "" }], { ide_open: true, ide_tab: "explorer", ide_root: REPO }]);
    for (const [picked, id, path] of [[null, "folder:/work/site", "/work/site"], ["/me/new", "browse", "/me/new"], [null, "browse", ""]] as const) {
      chosen = picked;
      await start();
      await choose("folder_open", id);
      expect([id, of("open_workspace"), ui().ide_open === true]).toEqual([id, path ? [{ type: "open_workspace", path }] : [], path !== ""]);
    }
    await start();
    answers.open_workspace = () => ({ ok: false, error: "Your home folder is no workspace" });
    await choose("folder_open", "folder:/work/site");
    expect([ui().ide_open, toasts.at(-1)]).toEqual([undefined, ["Your home folder is no workspace", "danger"]]);
  });

  test("a shortcut's focus opens its layer, and is given back before what was chosen runs", async () => {
    await open();
    for (const [focus, name] of [[{ focus_widget: "palette" }, "palette_open"], [{ focus_widget: "palette", focus_target: "open_file" }, "quick_open"], [{ focus_widget: "picker", focus_target: "new" }, "new_menu_open"]] as [any, string][]) {
      show({ navigation: focus });
      await settle();
      expect([name, opened(), ui()[name]]).toEqual([name, [name], true]);
      if (name === "new_menu_open") layer(name).leave();
      else await choose(name, "settings");
      await settle();
      expect(sent).toEqual([{ type: "set_focus", widget: "" }]);
      show({ navigation: { focus_widget: "" } });
      await settle();
      expect(opened()).toEqual([]);
      sent.length = 0;
    }
    show({ navigation: { focus_widget: "project_search" } });
    await settle();
    expect(ui()).toMatchObject({ ide_open: true, ide_tab: "search" });
  });

  test("the project's search has the keyboard every time it is asked for", async () => {
    await open();
    answers.set_focus = ({ widget }) => (show({ navigation: { focus_widget: widget } }), { ok: true });
    const ide = new Ide();
    ide.init(undefined, cx);
    const after = async () => {
      await settle();
      if (ui().ide_open) ide.render(cx); // as the layout has it: closed, it is not drawn
      await settle();
      return ide.search.words.focused;
    };
    const shortcut = () => (show({ navigation: { focus_widget: "project_search" } }), after());
    expect(await shortcut()).toBe(1);
    expect(await shortcut()).toBe(2); // the keyboard was in another pane
    setUi({ ide_open: false });
    expect(await after()).toBe(2);
    expect(await shortcut()).toBe(3);
    await choose("palette_open", "search_project");
    expect(await after()).toBe(4);
  });

  test("while all are closed nothing the core says draws them again", async () => {
    await open();
    const values = () => watching.map((one) => one.select(store.getState()));
    const news = [
      { sessions: { ...VIEWS.sessions, open: SESSIONS.map((one) => ({ ...one, shown_at: 100 })) } },
      { workspaces: { selected: 2, items: [PROJECT, { ...PROJECT, id: 2 }], recent_folders: [{ id: "@1", label: "site", path: "/work/site" }] } },
      { settings: { last_harness: "pi", harnesses: HARNESSES.slice(1) } },
      { files: { ...FILES, root: "/other", visible: [] }, docs: { items: [] } },
    ];
    expect(watching.length).toBeGreaterThan(8);
    for (const [name, drawn] of [["", false], ["new_menu_open", true]] as const) {
      show(VIEWS);
      if (name) setUi({ [name]: true });
      await settle();
      redraws = 0;
      for (const views of news.slice(0, 3)) {
        const before = values();
        const count = redraws;
        show(views);
        if (!drawn) expect(values().map((value, i) => [i, value === before[i]])).toEqual(before.map((_, i) => [i, true]));
        expect([Object.keys(views), redraws > count]).toEqual([Object.keys(views), drawn]);
      }
      const count = redraws;
      show(news[3]);
      expect(redraws).toBe(count);
    }
  });

  test("opening the Explorer leaves the core on sessions, and turning Files on shows the Explorer", async () => {
    const left = (left_tab: string) => show({ desk: { ...VIEWS.desk, left_tab } });
    await open({}, { ...VIEWS, desk: { ...VIEWS.desk, left_tab: "sessions" } });
    setUi({ ide_open: true });
    await settle();
    expect(sent).toEqual([]);
    setUi({ ide_open: false });
    await settle();
    expect(sent).toEqual([]);
    left("files"); // shift-cmd-e
    await settle();
    expect([ui().ide_open, ui().ide_tab, sent.length]).toEqual([true, "explorer", 0]);
    setUi({ ide_open: false });
    await settle();
    expect(sent.map((one) => one.tab)).toEqual(["sessions"]);
    // another page of the core's is left as it is
    left("jobs");
    await settle();
    expect(sent).toHaveLength(1);
  });

  describe("a new session", () => {
    const submit = async () => {
      last(named("FormModal", layer("new_menu_open"))[0], "on_submit")(cx);
      await settle();
    };
    const pick = (name: string) => last(row(name), "on_click")({}, cx);
    const disabled = () => last(named("FormModal", layer("new_menu_open"))[0], "submit_disabled");

    test("starts each harness with its own command, in the project picked", async () => {
      const starts = {
        pi: { type: "new_chat", project_id: 1 },
        "Claude Code": { type: "new_claude_session", project_id: 1 },
        Copilot: { type: "new_claude_session", project_id: 1, harness: "copilot" },
        Shell: { type: "new_shell_tab", session: 7 },
        Browser: { type: "browser_open", session: 7, url: "localhost:3000" },
      };
      const ready = { ...VIEWS, settings: { ...VIEWS.settings, harnesses: HARNESSES.map((one) => ({ ...one, installed: one.id !== "codex" })) } };
      for (const [name, command] of Object.entries(starts)) {
        sent.length = 0;
        await open({ new_menu_open: true }, ready);
        expect(view.project.options).toEqual([{ value: "1", label: `deckhand · ${REPO}` }]);
        expect(view.project.value()).toBe("1");
        pick(name);
        view.address.set_value("localhost:3000");
        mountedOnce();
        await submit();
        expect([name, sent[0]]).toEqual([name, command]);
        expect([opened(), "new_menu_open" in ui()]).toEqual([[], false]);
      }
    });

    test("offers what is installed, and starts with the last one used", async () => {
      await open({ new_menu_open: true });
      const form = all(view.newSession());
      expect(form.filter((one) => one.component === "StatusPill").map((one) => one.args)).toEqual([["warning", "Update needed"], ["danger", "Missing"]]);
      expect(form.filter((one) => one.component === "Text").map((one) => one.args[0])).toEqual(expect.arrayContaining(["Installed 1.2.0", "Installed 1.5.25", "Checking", "Built in"]));
      expect(["pi", "Claude Code", "Codex"].map((name) => last(row(name), "selected"))).toEqual([false, true, false]);
      expect(last(row("Codex"), "disabled")).toBe(true);
      expect(model.defaultHarness({ last_harness: "codex", harnesses: HARNESSES })).toBe("pi");
    });

    test("Antigravity is given no title and no prompt, as nothing is typed into it", async () => {
      await open({ new_menu_open: true });
      const asked = () => [...named("TextArea", view.prompt), ...named("Input", view.title)].length;
      expect(asked()).toBe(2);
      view.title.set_value("Audit");
      view.prompt.set_value("Go");
      pick("Antigravity");
      expect(asked()).toBe(0);
      answers.new_claude_session = () => ({ ok: true, created_id: 9 });
      await submit();
      expect([sent, view.starting]).toEqual([[{ type: "new_claude_session", project_id: 1, harness: "agy" }], []]);
    });

    test("a folder from the Mac's chooser becomes a project at once", async () => {
      await open({ new_menu_open: true });
      answers.add_project = () => ({ ok: true, created_id: 5 });
      chosen = "/work/site";
      press("new-browse");
      await settle();
      expect(of("add_project")).toEqual([{ type: "add_project", cwd: "/work/site" }]);
    });

    test("a shell needs a session to open in", async () => {
      await open({ new_menu_open: true }, { ...VIEWS, sessions: { open: [SESSIONS[2]] } });
      expect(disabled()).toBe(false);
      pick("Shell");
      expect(disabled()).toBe(true);
      await submit();
      expect(sent).toEqual([]);
    });

    test("Enter adds the typed folder, never starting the previous project even before the new list arrives", async () => {
      await open({ new_menu_open: true });
      const form = () => named("FormModal", layer("new_menu_open"))[0];
      const start = last(form(), "on_submit");
      press("new-path");
      view.folder.set_value("/work/site");
      answers.add_project = () => ({ ok: false, error: "Not a folder" });
      await submit();
      expect(sent).toEqual([{ type: "add_project", cwd: "/work/site" }]);
      expect(last(form(), "submit_label")).toBe("Add folder");
      expect([view.folder.value(), layer("new_menu_open").dirty]).toEqual(["/work/site", true]);
      answers.add_project = () => ({ ok: true, created_id: 5 });
      const add = last(form(), "on_submit");
      add(cx);
      add(cx);
      await settle();
      start(cx);
      expect(sent).toEqual(Array(2).fill({ type: "add_project", cwd: "/work/site" }));
      show({ workspaces: { ...VIEWS.workspaces, items: [PROJECT, { ...PROJECT, id: 5, cwd: "/work/site" }] } });
      await settle();
      add(cx); // a delayed Add must not start a session either
      expect([sent.length, view.project.value(), view.folder.value()]).toEqual([2, "5", ""]);
      await submit();
      expect(sent.at(-1)).toEqual({ type: "new_claude_session", project_id: 5 });
    });

    test("focus follows the visible field, leaving Shell and Antigravity to the modal", async () => {
      await open({ new_menu_open: true }, { ...VIEWS, workspaces: NOTHING.workspaces });
      expect([view.folder.focused, view.title.focused]).toEqual([1, 0]);
      await open({ new_menu_open: true }, { ...VIEWS, settings: { ...VIEWS.settings, last_harness: "agy" } });
      expect(view.title.focused).toBe(0);
      pick("Browser");
      expect(view.address.focused).toBe(1);
      pick("Shell");
      expect([view.title.focused, view.address.focused]).toEqual([0, 1]);
      pick("pi");
      expect(view.title.focused).toBe(1);
    });

    test("a folder becomes a project, and is the one picked", async () => {
      await open({ new_menu_open: true });
      answers.add_project = () => (show({ workspaces: { ...VIEWS.workspaces, items: [PROJECT, { ...PROJECT, id: 5, display: "site", cwd: "/work/site" }] } }), { ok: true, created_id: 5 });
      chosen = null;
      press("new-browse");
      await settle();
      expect(sent).toEqual([]);
      expect(named("Input", view.folder)).toHaveLength(0);
      press("new-path");
      expect(named("Input", view.folder)).toHaveLength(1);
      view.folder.set_value("   ");
      expect(disabled()).toBe(true);
      await submit();
      expect(sent).toEqual([]);
      view.folder.set_value(" /work/site ");
      await submit();
      expect(sent).toEqual([{ type: "add_project", cwd: "/work/site" }]);
      expect([view.project.value(), view.folder.value()]).toEqual(["5", ""]);
      await submit();
      expect(sent.at(-1)).toEqual({ type: "new_claude_session", project_id: 5 });
    });

    test("pi hears its name and prompt when it is up, once", async () => {
      await open({ new_menu_open: true });
      const session = { id: 9, project: 1, title: "", agent: "pi", home: false, active_tab: 90, pi_session_id: "pi-9", pi_rename: false };
      answers.new_chat = () => (show({ sessions: { open: [...SESSIONS, session] } }), { ok: true, created_id: 9 });
      pick("pi");
      view.title.set_value("Audit");
      view.prompt.set_value("Check the lockfiles");
      await submit();
      expect(sent.map((one) => one.type)).toEqual(["new_chat"]);
      for (let i = 0; i < 2; i++) {
        show({ sessions: { open: [...SESSIONS, { ...session, pi_rename: true, shown_at: i }] } });
        await settle();
      }
      expect(sent.slice(1)).toEqual([{ type: "pi_rename", pi_session_id: "pi-9", name: "Audit" }, { type: "pi_prompt", tab_id: 90, text: "Check the lockfiles" }]);
    });

    test("another agent gets its prompt at once, which the core holds, and its name when the core knows its conversation, once", async () => {
      const ready = { ...VIEWS, settings: { ...VIEWS.settings, harnesses: HARNESSES.map((one) => ({ ...one, installed: true })) } };
      for (const [name, harness] of [["Claude Code", "claude"], ["Codex", "codex"], ["Copilot", "copilot"]]) {
        await open({ new_menu_open: true }, ready);
        sent.length = 0;
        const session = { id: 9, project: 1, title: "", agent: "claude", harness, home: false, active_tab: 90, pi_session_id: "" };
        const now = async (fields: any) => (show({ sessions: { open: [...SESSIONS, { ...session, ...fields }] } }), await settle());
        answers.new_claude_session = () => (show({ sessions: { open: [...SESSIONS, session] } }), { ok: true, created_id: 9 });
        pick(name);
        view.title.set_value("Audit");
        view.prompt.set_value("Go");
        await submit();
        redraws = 0;
        await now({ shown_at: 1 });
        expect([name, sent.slice(1)]).toEqual([name, [{ type: "claude_prompt", tab_id: 90, text: "Go" }]]);
        if (harness === "copilot") {
          await now({ pi_session_id: "cl-new" }); // its id is there before its conversation is in the history
          expect(of("claude_rename")).toEqual([]);
        }
        for (const shown_at of [2, 3]) await now({ pi_session_id: "cl-new", transcript: false, shown_at });
        expect([name, sent.slice(2)]).toEqual([name, [{ type: "claude_rename", claude_session_id: "cl-new", title: "Audit" }]]);
        expect([view.starting, view.unfollow, redraws]).toEqual([[], undefined, 0]);
      }
    });

    test("a session that is closed before it has its conversation is not waited for", async () => {
      await open({ new_menu_open: true });
      const session = { id: 9, project: 1, agent: "claude", active_tab: 90, pi_session_id: "" };
      answers.new_claude_session = () => (show({ sessions: { open: [...SESSIONS, session] } }), { ok: true, created_id: 9 });
      view.title.set_value("Audit");
      await submit();
      expect([view.starting.length, typeof view.unfollow]).toEqual([1, "function"]);
      show({ sessions: { open: SESSIONS } });
      expect([view.starting, view.unfollow, of("claude_rename")]).toEqual([[], undefined, []]);
    });

    test("opens on the project the sidebar is on, each time, and keeps what is picked while it is open", async () => {
      const items = [PROJECT, { ...PROJECT, id: 5, display: "site", cwd: "/work/site" }];
      const on = (selected: number, more: any[] = []) => show({ workspaces: { ...VIEWS.workspaces, selected, items: [...items, ...more] } });
      const reopen = async () => (setUi({ new_menu_open: true }), await settle(), view.project.value());
      await open();
      on(1);
      const { focused } = view.title;
      expect(await reopen()).toBe("1");
      expect(view.title.focused).toBe(focused + 1); // Enter starts it
      setUi({ new_menu_open: false });
      await settle();
      on(5);
      expect(await reopen()).toBe("5");
      view.project.set_value("1");
      on(5, [{ ...PROJECT, id: 6, display: "new" }]);
      await settle();
      expect([view.project.options.length, view.project.value()]).toEqual([3, "1"]);
      layer("new_menu_open").leave();
      await settle();
      expect(await reopen()).toBe("5");
      await submit();
      expect(of("new_claude_session")).toEqual([{ type: "new_claude_session", project_id: 5 }]);
    });

    test("a refusal is said and keeps the form; a draft is not dropped unasked", async () => {
      await open({ new_menu_open: true });
      answers.new_claude_session = () => ({ ok: false, error: "the folder is gone" });
      view.title.set_value("Audit");
      await submit();
      expect([toasts, opened(), view.title.value()]).toEqual([[["the folder is gone", "danger"]], ["new_menu_open"], "Audit"]);
      setUi({ new_menu_open: false });
      await settle();
      expect([opened(), ui().new_menu_open]).toEqual([["new_menu_open"], true]);
      view.title.set_value("");
      setUi({ new_menu_open: false });
      await settle();
      expect([opened(), "new_menu_open" in ui()]).toEqual([[], false]);
    });
  });

  describe("the welcome", () => {
    const EMPTY = { ...VIEWS, ...NOTHING, desk: { left_tab: "sessions" }, workspaces: { items: [], recent_folders: [{ id: "@1", label: "site", path: "/work/site" }, { id: "@2", label: "gone", path: "/work/gone", missing: true }] } };

    /** What was sent that does something: it reads what the core would install, too. */
    const told = () => sent.filter(({ type }) => type !== "get_state");

    test("the core opens it, whatever there is or is not on the desk", async () => {
      for (const views of [EMPTY, VIEWS]) {
        await open({}, views);
        expect(opened()).toEqual([]);
        await open({ welcome_open: true }, views);
        expect(opened()).toEqual(["welcome"]);
      }
    });

    test("a held setup explains how to stop the install above the scrolling output", async () => {
      const run = { term_id: 88, item: "claude", status: "running" };
      await open({ welcome_open: true, harness_run: run });
      const header = () => last(named("FormModal", layer("welcome"))[0], "description");
      expect(header()).toContain("Control-C");
      setUi({ harness_run: { ...run, status: "done" } });
      expect(header()).toBeUndefined();
    });

    test("the core hears that it closed, wherever its focus is by then: it opens it by itself no more", async () => {
      await open({}, { ...VIEWS, desk: { left_tab: "sessions" } });
      for (const focus_widget of ["setup", ""]) {
        sent.length = 0;
        show({ navigation: { focus_widget } });
        setUi({ welcome_open: true });
        await settle();
        expect(opened()).toEqual(["welcome"]);
        view.layers.welcome.close();
        await settle();
        expect([opened(), ui(), told()]).toEqual([[], {}, [{ type: "setup_sheet", open: false }]]);
        show({ navigation: { focus_widget: "" } });
      }
    });

    test("a recent folder or a typed one becomes a project", async () => {
      for (const add of [() => last(row("Add site"), "on_click")({}, cx), () => (view.welcomeFolder.set_value("/work/site"), last(named("FormModal", layer("welcome"))[0], "on_submit")(cx))]) {
        sent.length = 0;
        answers.add_project = () => ({ ok: true, created_id: 5 });
        await open({ welcome_open: true }, EMPTY);
        expect(row("Add gone")).toBeUndefined();
        add();
        await settle();
        expect([told(), opened()]).toEqual([[{ type: "add_project", cwd: "/work/site" }, { type: "setup_sheet", open: false }], []]);
      }
      await open({ welcome_open: true }, EMPTY);
      chosen = "/work/site";
      press("welcome-browse");
      await settle();
      press("welcome-open");
      await settle();
      expect(sent.at(-2)).toEqual({ type: "open_workspace", path: "/work/site" });
    });
  });
});
