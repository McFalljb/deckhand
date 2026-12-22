// The IDE drawer and the overlays, over the window's own store and a `deckhand-ui` that writes down
// what it is told. Every command they send is held to the core's own list as it is sent. The real runtime
// loads them in `cargo test -p deckhand-shell -- check` and `deckhand check`.

import { beforeEach, describe, expect, mock, test } from "bun:test";
import { readFileSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { applyViewDelta, applyViewFull, store } from "../lib/store.js";

const ROOT = new URL("..", import.meta.url).pathname;
const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
const KIT = read("types/deckhand-ui.d.ts");
const DECKHAND = read("types/deckhand.d.ts");
const PROTOCOL = read("../../docs/PROTOCOL.md");
const SCRIPTS = ["ide/main.js", "ide/model.js", "ide/tree.js", "ide/checkouts.js", "ide/search.js", "ide/open.js", "overlays/main.js", "overlays/find.js", "overlays/model.js"];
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

function assertCommand({ type, ...args }: any) {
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

/** The icons in the window: its own, and the few of the library's that are built in (gpui-kit-assets' `default-icons.txt`). Another name draws nothing. */
const ICONS = new Set(`
  antigravity app-tab browser claude codex copilot deckhand dry-dock pencil pi split-h split-v terminal worktree
  a-large-small arrow-down arrow-left arrow-right arrow-up asterisk ban battery-charging battery-full battery-low battery-medium battery-warning battery bell book-open bot
  building-2 calendar case-sensitive chart-pie check chevron-down chevron-left chevron-right chevron-up chevrons-up-down circle-alert circle-check circle-user circle-x
  close copy cpu dash delete ellipsis-vertical ellipsis external-link eye-off eye file-text file folder-closed folder-open folder frame gallery-vertical-end github globe
  hard-drive heart-off heart inbox info inspector layout-dashboard loader-circle loader map maximize memory-stick menu mic minimize minus moon network palette
  panel-bottom-open panel-bottom panel-left-close panel-left-open panel-left panel-right-close panel-right-open panel-right pause play plus redo-2 redo refresh-cw replace
  resize-corner rotate-cw search settings-2 settings sort-ascending sort-descending square-terminal square star-fill star-off star sun thumbs-down thumbs-up triangle-alert
  undo-2 undo user whole-word window-close window-maximize window-minimize window-restore
`.trim().split(/\s+/));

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
  if (component === "Icon" || component === "IconButton") assertIcon(args[component === "Icon" ? 0 : 1]);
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
  Object.assign(self, { rows: [], chosen: null });
  self.selected = () => self.chosen;
  // (gpui-shell's own limit)
  const taken = (rows: any[]) => {
    if (rows.reduce((sum, one) => sum + Object.keys(one).length, 0) > 1024) throw new RangeError("component delegate objects contain too many keys");
    return rows;
  };
  self.set_rows = (rows: any[]) => void ((self.rows = taken(rows)), rows.some((one) => one.id === self.chosen) || (self.chosen = null));
  self.append = (rows: any[]) => void (self.rows = [...self.rows, ...taken(rows)]);
  self.step = (by: number, headings = false) => {
    const { rows } = self;
    let at = rows.findIndex((one: any) => one.id === self.chosen);
    if (at < 0 && by < 0) at = 0;
    do at = (at + by + rows.length) % rows.length;
    while (rows[at].heading && !headings);
    return (self.chosen = rows[at].id);
  };
  self.open_selected = (aside = false) => last(named("RowList", self)[0], "on_open")(self.chosen ?? self.step(1), aside, cx);
  self.fold_all = () => {};
}

const timers = new Set<() => void>();
/** What the view does again and again. */
let ticks: (() => void)[] = [];
/** How often it asked to be drawn. */
let notified = 0;
let copied = "";
let keyboard: any = null;
const cx = {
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
    after(_: number, handler: any) {
      const run = () => handler(cx);
      timers.add(run);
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
// A test file that ran before this one has its own stand-ins in the panels it loaded, which this one shares.
for (const name of ["gpui-kit", "deckhand-ui", "deckhand"]) delete require.cache[name];
for (const name of Object.keys(require.cache)) if (name.includes("/defaults/panels/")) delete require.cache[name];
mock.module("gpui-kit", () => ({ View: class {}, div: () => element("div", []) }));
mock.module("deckhand-ui", () => ({ ...made(COMPONENTS, element), ...made(STATES, state) }));
/** What the Mac's folder chooser is answered with. */
let chosen: string | null = null;
/** What the panels looked up in the files, and what each is told: `null` is its end. */
type Look = { request: any; stopped: boolean; say: (said: any) => void };
let looks: Look[] = [];
function look(request: any) {
  const [told, heard]: [any[], ((said: any) => void)[]] = [[], []];
  const say = (said: any) => void (heard.shift() ?? ((one: any) => told.push(one)))(said);
  const own: Look = { request, stopped: false, say };
  looks.push(own);
  return { next: () => new Promise((done) => (own.stopped ? done(null) : told.length > 0 ? done(told.shift()) : heard.push(done))), stop: () => void ((own.stopped = true), heard.splice(0).forEach((one) => one(null))) };
}
mock.module("deckhand", () => ({
  setUi,
  look,
  pickFolder: async () => chosen,
  watch,
  run: (id: string) => void ran.push(id),
  toast: (...args: any[]) => void toasts.push(args),
  async command(request: any) {
    assertCommand(request);
    sent.push(request);
    return answers[request.type]?.(request) ?? { ok: true };
  },
}));

const { default: Ide } = (await import("../panels/ide/main.js")) as any;
const { default: Overlays } = (await import("../panels/overlays/main.js")) as any;
const { changeGroups, repoRoot, uncommitted } = (await import("../panels/ide/model.js")) as any;
const model = (await import("../panels/overlays/model.js")) as any;

/** Every element under one, itself first, wherever it was given. */
function all(root: any): Drawn[] {
  const { drawn } = root;
  const inside = (value: any): Drawn[] => (Array.isArray(value) ? value.flatMap(inside) : value?.drawn ? all(value) : []);
  return [drawn, ...inside(drawn.args), ...drawn.calls.flatMap((call: Call) => inside(call.args))];
}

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
    draw();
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
  answers = {};
  looks = [];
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
    const looked = ["search", "files", "symbols"]; // `look`'s, which are no commands
    expect(names.filter((type) => !COMMANDS.has(type) && !SINCE[type] && !looked.includes(type))).toEqual([]);
    for (const [type, fields] of Object.entries(SINCE)) {
      const said = PROTOCOL.split("\n").filter((line) => line.includes(`\`${type}\``)).join("\n");
      expect([type, fields.filter((field) => !new RegExp(`[\`"]${field}[\`"]`).test(said))]).toEqual([type, []]);
      // once the types have it, it leaves this list
      expect([type, fields.filter((field) => COMMANDS.get(type)?.some((one) => one.name === field))]).toEqual([type, []]);
    }
  });
});

describe("the explorer", () => {
  const open = async () => {
    start(Ide, { ide_open: true, ide_tab: "explorer" });
    await settle();
  };

  test("the header names the checkout, closes, and has the tab `ui` says", async () => {
    await open();
    expect(named("Text", "deckhand")).toHaveLength(1);
    expect(last(button("ide-checkout"), "label")).toBe("main");
    const tabs = () => named("Tabs", "ide-tabs")[0];
    expect(tabs().args[1]).toEqual(["Explorer", "Changes 3", "Search"]);
    last(tabs(), "on_select")(2, cx);
    expect([store.getState().ui.ide_tab, last(tabs(), "index")]).toEqual(["search", 2]);
    press("ide-close");
    expect(store.getState().ui.ide_open).toBe(false);
  });

  test("a folder opens and closes, a file opens in the editor, each with git's word on it", async () => {
    await open();
    last(row("src, folder"), "on_click")({}, cx);
    last(row("README.md"), "on_click")({}, cx);
    expect(sent).toEqual([{ type: "files_expand", path: `${REPO}/src`, expanded: true }, { type: "open_file", path: `${REPO}/README.md`, preview: true }]);
    show({ files: { ...FILES, visible: [{ path: `${REPO}/new.md`, rel: "new.md", name: "new.md" }] } });
    expect(named("Badge").map((one) => [one.args[0], last(one, "tone")])).toEqual([["?", "neutral"]]);
  });

  test("ignored files, the filter, collapse and refresh", async () => {
    await open();
    const ignored = () => named("Switch", "files-ignored")[0];
    expect(last(ignored(), "checked")).toBe(true);
    last(ignored(), "on_change")(false, cx);
    view.filter.set_value("a");
    view.filter.set_value("é".repeat(150)); // 300 bytes
    await typed();
    press("files-collapse");
    press("files-refresh");
    expect(sent).toEqual([
      { type: "set_files_hide_ignored", hide: true },
      { type: "set_files_filter", text: "é".repeat(100) },
      { type: "files_collapse_all", root: REPO },
      { type: "explorer_page", page: 0 },
    ]);
  });

  test("pages: only where there are more, and no further than there are", async () => {
    await open();
    expect(button("files-next")).toBeUndefined();
    show({ files: { ...FILES, page: 1, pages: 3 } });
    press("files-previous");
    press("files-next");
    expect(sent).toEqual([{ type: "explorer_page", page: 0 }, { type: "explorer_page", page: 2 }]);
    show({ files: { ...FILES, page: 2, pages: 3 } });
    expect([last(button("files-previous"), "disabled"), last(button("files-next"), "disabled")]).toEqual([false, true]);
  });

  test("says what there is when there are no files to draw", async () => {
    await open();
    show({ files: { ...FILES, visible: [], loading: true } });
    expect(titles()).toEqual(["Reading the files…"]);
    show({ files: { ...FILES, visible: [], filter: "zzz" } });
    expect(titles()).toEqual(["No file matches “zzz”"]);
    show(NOTHING);
    expect(titles()).toEqual(["No project is open"]);
    press("ide-add");
    expect(store.getState().ui.new_menu_open).toBe(true);
  });
});

describe("the explorer beside a session", () => {
  // the core streams its tree for its Files tab alone, and that tab puts the project's files in the session's place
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
  const listed = () => named("Row").map((one) => last(one, "label")).filter(Boolean);
  const click = async (label: string) => (last(row(label), "on_click")({}, cx), settle());

  test("lists the folders itself, and leaves the core's left tab as it is", async () => {
    await open();
    expect(sent[0]).toEqual({ type: "list_dir", path: REPO, ignored: true });
    expect(listed()).toEqual(["src, folder", "README.md", "out.log"]);
    await click("src, folder");
    await click("core, folder");
    expect(listed()).toEqual(["src, folder", "core, folder", "a.odin", "main.rs", "README.md", "out.log"]);
    await click("README.md");
    expect(sent.at(-1)).toEqual({ type: "open_file", path: `${REPO}/README.md`, preview: true });
    await click("src, folder");
    expect(listed()).toEqual(["src, folder", "README.md", "out.log"]);
    await click("src, folder"); // what was open in it is closed too
    press("files-collapse");
    expect(listed()).toHaveLength(3);
    expect(["set_left_tab", "files_expand", "files_collapse_all", "explorer_page"].flatMap(of)).toEqual([]);
    // the tab leads back to this one, not to the name that turns the core's on
    last(named("Tabs", "ide-tabs")[0], "on_select")(0, cx);
    expect(store.getState().ui.ide_tab).toBe("tree");
  });

  test("asks again with what it knows, and at once after a change of its own", async () => {
    await open();
    sent.length = 0;
    press("files-refresh");
    await settle();
    expect(of("list_dir")).toEqual([{ type: "list_dir", path: REPO, ignored: true, since: REPO }]);
    expect(listed()).toHaveLength(3);
    sent.length = 0;
    press("files-new-folder");
    view.name.set_value("lib");
    view.name.fire("submit");
    await settle();
    expect(sent.map((one) => one.type).slice(0, 2)).toEqual(["create_dir", "list_dir"]);
  });

  test("the filter finds files in all of the checkout, and an older answer is dropped", async () => {
    await open();
    const waiting: ((said: any) => void)[] = [];
    answers.find_files = () => new Promise((done) => waiting.push(done));
    view.filter.set_value("a");
    await typed();
    view.filter.set_value("a.od");
    await typed();
    expect([of("find_files").map(({ root, query }) => [root, query]), titles(), of("set_files_filter")]).toEqual([[[REPO, "a"], [REPO, "a.od"]], ["Reading the files…"], []]);
    waiting[1]({ ok: true, data: { paths: ["src/core/a.odin"], more: true } });
    waiting[0]({ ok: true, data: { paths: ["README.md"] } });
    await settle();
    expect([listed(), named("Text", "There are others: use more words").length]).toEqual([["a.odin"], 1]);
    expect(named("Text", "src/core/a.odin")).toHaveLength(1);
    // a cold index is asked again
    view.filter.set_value("zzz");
    await typed();
    waiting[2]({ ok: true, data: { loading: true } });
    await settle();
    await typed();
    waiting[3]({ ok: true, data: { paths: [] } });
    await settle();
    expect(titles()).toEqual(["No file matches “zzz”"]);
    view.filter.set_value("");
    await typed();
    expect(listed()).toHaveLength(3);
  });

  test("while the core reads the files they are asked for again by one timer, and not beside it", async () => {
    await open();
    timers.clear();
    const waiting: ((said: any) => void)[] = [];
    answers.find_files = () => new Promise((done) => waiting.push(done));
    const reading = async (at: number) => (waiting[at]({ ok: true, data: { loading: true } }), settle());
    const tick = async () => (ticks.forEach((run) => run()), settle());
    view.filter.set_value("a");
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
    view.filter.set_value("b");
    for (const run of [...timers]) if (run !== old) timers.delete(run) && run();
    await settle();
    expect([timers.has(old), of("find_files").at(-1).query]).toEqual([false, "b"]);
    await reading(3);
    expect(timers.size).toBe(1);
    show({ files: { ...BESIDE.files, worktrees: [{ path: "/work/site", branch: "gh-pages", current: true }] } });
    await settle();
    expect([timers.size, of("find_files").at(-1).root]).toEqual([0, "/work/site"]);
  });

  test("what is found or listed again as it was draws nothing", async () => {
    const again = async () => {
      await settle();
      notified = 0;
      sent.length = 0;
      ticks.forEach((run) => run());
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
    view.filter.set_value("a");
    await typed();
    expect(await again()).toEqual([["find_files"], 0]);
    paths = ["src/a.rs", "src/b.rs"];
    expect(await again()).toEqual([["find_files"], 1]);
  });

  test("git's word that is still being read is asked for again by one timer, without the files", async () => {
    await open({ ...BESIDE, files: { ...BESIDE.files, changes: { repos: [] } } }); // no Changes tab says it
    timers.clear();
    answers.changes_list = () => ({ ok: true, data: { files: [], loading: true } });
    sent.length = 0;
    for (const _ of ["4s", "8s"]) {
      ticks.forEach((run) => run());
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
    expect([root(), listed()]).toEqual([undefined, ["src, folder", "README.md", "out.log"]]);
    // over Atlas too, which has no files of its own
    show({ desk: { ...DESK, home_open: true }, sessions: { ...VIEWS.sessions, home: 2 } });
    await settle();
    setUi({ ide_root: "/work/site" });
    await settle();
    expect(listed()).toEqual(["index.html"]);
  });

  test("another checkout is another tree; what cannot be read says why", async () => {
    await open();
    await click("src, folder");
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
    last(named("Switch", "files-ignored")[0], "on_change")(false, cx);
    await settle();
    expect(of("list_dir").at(-1)).toEqual({ type: "list_dir", path: REPO, ignored: false });
  });

  test("the core's tree is drawn once its Files tab is on, with the same filter", async () => {
    await open();
    answers.find_files = () => ({ ok: true, data: { paths: [] } });
    view.filter.set_value("READ");
    await typed();
    show({ desk: { ...DESK, left_tab: "files" }, files: FILES });
    await settle();
    expect(of("set_files_filter")).toEqual([{ type: "set_files_filter", text: "READ" }]);
    expect(listed()).toEqual(["src, folder", "README.md", "out.log"]);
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

describe("the explorer's files", () => {
  const open = async () => {
    start(Ide, { ide_open: true, ide_tab: "explorer" });
    await settle();
  };
  const more = (path: string) => press(`file-more:${REPO}/${path}`);
  const enter = async (name: string) => {
    view.name.set_value(name);
    view.name.fire("submit");
    await settle();
  };
  /** An answer that is given when the test wants to. */
  const hold = (type: string) => {
    let answer!: (result: any) => void;
    answers[type] = () => new Promise((done) => (answer = done));
    return async (result: any = { ok: true }) => (answer(result), settle());
  };

  test("a new file opens once it is there, a new folder does not", async () => {
    await open();
    expect(named("Input")).toEqual([]);
    press("files-new-file");
    expect(view.name.focused).toBe(1);
    expect(last(button("file-name-go"), "disabled")).toBe(true);
    answers.create_file = ({ path }) => ({ ok: true, data: { path } });
    await enter(" docs/new.md ");
    expect(sent).toEqual([{ type: "create_file", path: `${REPO}/docs/new.md` }, { type: "open_file", path: `${REPO}/docs/new.md`, preview: true }]);
    expect(button("file-name-go")).toBeUndefined();
    sent.length = 0;
    press("files-new-folder");
    await enter("lib");
    expect(sent).toEqual([{ type: "create_dir", path: `${REPO}/lib` }]);
  });

  test("in a folder's row they go into it, and it is opened to show them", async () => {
    await open();
    more("src");
    press(`folder-new:${REPO}/src`);
    expect(named("Text", "New folder in src")).toHaveLength(1);
    view.name.set_value("deep");
    press("file-name-go");
    await settle();
    expect(sent).toEqual([{ type: "create_dir", path: `${REPO}/src/deep` }, { type: "files_expand", path: `${REPO}/src`, expanded: true }]);
    more("README.md");
    expect(button(`file-new:${REPO}/README.md`)).toBeUndefined(); // a file has nothing in it
  });

  test("a rename starts from the path it has, and stays with the reason when the core refuses", async () => {
    await open();
    more("README.md");
    press(`file-rename:${REPO}/README.md`);
    expect(view.name.value()).toBe("README.md");
    answers.rename_path = () => ({ ok: false, error: "something is there" });
    await enter("docs/README.md");
    expect([toasts, view.name.value()]).toEqual([[["something is there", "danger"]], "docs/README.md"]);
    answers = {};
    press("file-name-go");
    await settle();
    expect(of("rename_path")).toEqual(Array(2).fill({ type: "rename_path", from: `${REPO}/README.md`, to: `${REPO}/docs/README.md` }));
    expect(button("file-name-go")).toBeUndefined();
  });

  test("a path that leads out of the folder is not sent", async () => {
    await open();
    press("files-new-file");
    for (const name of ["", "/etc/x", "../x", "a//b", "a/./b", "a/", "a\u0007"]) {
      await enter(name);
      expect([name, sent, last(button("file-name-go"), "disabled")]).toEqual([name, [], true]);
    }
    press("file-name-cancel");
    expect(button("file-name-go")).toBeUndefined();
  });

  test("an answer to a name that was left is for nobody, and nothing is sent twice", async () => {
    await open();
    press("files-new-file");
    const answer = hold("create_file");
    await enter("a.md");
    view.name.fire("submit");
    press("file-name-cancel");
    press("files-new-folder");
    view.name.set_value("typed");
    await answer();
    expect(sent).toEqual([{ type: "create_file", path: `${REPO}/a.md` }]); // not opened
    expect([view.naming.op, view.name.value()]).toEqual(["folder", "typed"]);
    // nor does it open over a drawer that was closed
    press("file-name-cancel");
    press("files-new-file");
    const late = hold("create_file");
    await enter("b.md");
    setUi({ ide_open: false });
    await late();
    expect(of("open_file")).toEqual([]);
  });

  test("an answer for a checkout that was left opens nothing in the one after it", async () => {
    const other = { ...FILES, root: "/work/site", worktrees: [{ path: "/work/site", branch: "main", current: true }], visible: [] };
    const leave: [string, () => void][] = [
      ["another checkout", () => show({ files: other })],
      ["there and back", () => (show({ files: other }), show({ files: FILES }))],
      ["closed", () => setUi({ ide_open: false })],
      ["closed and opened", () => (setUi({ ide_open: false }), setUi({ ide_open: true }))],
    ];
    answers.changes_list = () => ({ ok: true, data: { files: [] } });
    for (const [how, go] of leave) {
      for (const kind of ["file", "folder"]) {
        sent.length = 0;
        await open();
        more("src");
        press(`${kind}-new:${REPO}/src`);
        const type = kind === "file" ? "create_file" : "create_dir";
        const late = hold(type);
        await enter("a.md");
        go();
        expect([how, view.naming]).toEqual([how, null]);
        await late({ ok: true, data: { path: `${REPO}/src/a.md` } });
        expect([how, kind, of(type).length, of("open_file"), of("files_expand")]).toEqual([how, kind, 1, [], []]);
      }
    }
  });

  test("a copy takes a free name beside it, one at a time, and says what was left out", async () => {
    await open();
    more("README.md");
    const answer = hold("fs_copy");
    press(`file-duplicate:${REPO}/README.md`);
    expect(last(button(`file-trash:${REPO}/README.md`), "disabled")).toBe(true);
    await answer({ ok: true, data: { path: `${REPO}/README copy.md`, copied: 1, skipped: [{ path: ".env", why: "a credential: not copied" }] } });
    expect(sent).toEqual([{ type: "fs_copy", from: `${REPO}/README.md`, to: `${REPO}/README.md`, unique: true }]);
    expect(toasts).toEqual([["Left out of the copy: .env", "warning"]]);
    expect(button(`file-trash:${REPO}/README.md`)).toBeUndefined();
  });

  test("a row is shown in Finder, and its path copied", async () => {
    await open();
    more("src");
    press(`file-reveal:${REPO}/src`);
    press(`file-copy-path:${REPO}/src`);
    expect([sent, copied]).toEqual([[{ type: "reveal_in_finder", path: `${REPO}/src` }], `${REPO}/src`]);
  });

  test("what goes to the Trash can be brought back, until it is in its place", async () => {
    await open();
    expect(button("file-restore")).toBeUndefined();
    more("README.md");
    answers.delete_path = ({ path }) => ({ ok: true, data: { trashed: 1, restore: [{ path, id: "r1" }] } });
    press(`file-trash:${REPO}/README.md`);
    await settle();
    expect(named("Text", "README.md is in the Trash")).toHaveLength(1);
    answers.restore_path = () => ({ ok: false, error: "its place is taken" });
    press("file-restore");
    await settle();
    expect(toasts).toEqual([["its place is taken", "danger"]]);
    delete answers.restore_path;
    press("file-restore");
    await settle();
    expect(sent).toEqual([{ type: "delete_path", path: `${REPO}/README.md`, undoable: true }, ...Array(2).fill({ type: "restore_path", id: "r1" })]);
    expect(button("file-restore")).toBeUndefined();
    // without an id, or refused, there is nothing to offer
    for (const answer of [{ ok: true, data: { trashed: 1 } }, { ok: false, error: "", needs_confirmation: { summary: "Move it?", by: "user", token: "" } }]) {
      answers.delete_path = () => answer;
      if (!button(`file-trash:${REPO}/README.md`)) more("README.md");
      press(`file-trash:${REPO}/README.md`);
      await settle();
      expect(button("file-restore")).toBeUndefined();
    }
  });

  test("the field and the Trash are of the checkout they were asked in", async () => {
    await open();
    press("files-new-file");
    view.trashed = { id: "r1", path: `${REPO}/a`, root: REPO };
    answers.changes_list = () => ({ ok: true, data: { files: [] } });
    const other = { ...FILES, root: "/work/site", worktrees: [{ path: "/work/site", branch: "main", current: true }], visible: [] };
    show({ files: other });
    expect(["file-name-go", "file-restore"].map(button)).toEqual([undefined, undefined]);
    await enter("a.md");
    expect(of("create_file")).toEqual([]);
    show({ files: FILES });
    expect(button("file-restore")).toBeDefined();
  });
});

describe("the changes", () => {
  const open = async (files: any = FILES) => {
    start(Ide, { ide_open: true, ide_tab: "changes" }, { ...VIEWS, files });
    await settle();
  };
  const groups = () => named("Section").map((one) => [one.args[0], last(one, "count")]);

  test("are in groups with counts; a partly staged file is in two, a committed one in none", async () => {
    await open();
    expect(groups()).toEqual([["Staged", 1], ["Unstaged", 2], ["Untracked", 1]]);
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

  test("in a folder without a session, opening a changed file makes the one its tab needs", async () => {
    const none = { ...VIEWS, desk: { left_tab: "files", session_project: 1, current_session: 0 }, files: { ...FILES, changes: { repos: [], selected: 0, files: [] } } };
    answers.changes_list = () => ({ ok: true, data: { files: CHANGED } });
    answers.open_file = () => ({ ok: true, created_id: 55 });
    answers.changes_open = () => ({ ok: true, created_id: 31 });
    for (const [path, opened] of [["new.md", "new.md"], ["src/gone.rs", "src/a.rs"]]) {
      sent.length = 0;
      start(Ide, { ide_open: true, ide_tab: "changes" }, none);
      await settle();
      last(row(path), "on_click")({}, cx);
      await settle();
      expect(sent.filter((one) => one.type !== "changes_list").map(({ type, path, tab_id }) => [type, path ?? tab_id])).toEqual([["open_file", `${REPO}/${opened}`], ["changes_open", REPO], ["close_tab", 55], ["changes_select", path]]);
    }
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
    press("commit");
    await settle();
    expect(of("changes_commit").at(-1)).toEqual({ type: "changes_commit", tab_id: 30, message: "Fix it" });
    expect(view.message.value()).toBe("");
    view.message.set_value("More");
    show({ files: { ...FILES, changes: { ...FILES.changes, files: CHANGED.slice(1) } } });
    expect(disabled()).toBe(true);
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

  test("another checkout is looked through instead", async () => {
    await open();
    await find("needle");
    setUi({ ide_root: "/work/other" });
    await settle();
    expect(looks.at(-1)!.request).toMatchObject({ root: "/work/other", text: "needle" });
  });
});

test("no state is in two places, whichever tab the IDE shows", () => {
  for (const ide_tab of ["explorer", "changes", "search"]) {
    start(Ide, { ide_open: true, ide_tab });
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
    expect(root.calls.map((call) => call.name)).toEqual(["absolute", "child", "child", "child", "child", "child"]);
    expect(root.calls.slice(1).map((call) => call.args[0].drawn.component)).toEqual(["FormModal", "FormModal", "CommandPalette", "CommandPalette", "CommandPalette"]);
    expect(sent).toEqual([]);
    mountedOnce();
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

  test("the palette has every section, real actions and the shortcuts of keys.json", async () => {
    await open({ palette_open: true });
    const items = layer("palette_open").items;
    expect([...new Set(items.map((item: any) => item.section))]).toEqual(["Navigation", "Sessions", "Tabs", "IDE and files", "Git and changes", "Layout", "Themes", "Settings", "Developer", "Open sessions"]);
    expect(items.filter((item: any, i: number) => items.findIndex((one: any) => one.id === item.id) !== i)).toEqual([]);
    const actions = DECKHAND.slice(DECKHAND.indexOf("type ActionId ="), DECKHAND.indexOf("export interface Commands"));
    const own = items.filter((item: any) => !model.jump(item.id));
    expect(own.filter((item: any) => !(item.id in model.OPENS) && !actions.includes(`"${item.id}"`))).toEqual([]);
    const keys = JSON.parse(read("keys.json"));
    expect(own.filter((item: any) => item.shortcut !== keys[item.id]).map((item: any) => [item.id, item.shortcut, keys[item.id]])).toEqual([]);
    expect(items.filter((item: any) => item.section === "Open sessions").map((item: any) => [item.label, item.detail])).toEqual([["Fix the handshake", "deckhand · Codex"]]);
  });

  describe("Go to file", () => {
    const tabs = { items: [{ id: 41, kind: "editor", title: "lib.rs", set: "ide", session: 7 }, { id: 42, kind: "markdown", title: "a.md", set: "ide", session: 7 }, { id: 70, kind: "pi", title: "pi", session: 7 }] };
    const start = (active_tab = 41, ui: any = {}) => open({ quick_open: true, ...ui }, { ...VIEWS, tabs, desk: { ...VIEWS.desk, active_tab } });
    const palette = () => layer("quick_open");
    const type = async (text: string) => (last(named("CommandPalette", palette())[0], "on_type")(text, cx), await settle());
    const file = (rel: string, more: any = {}) => ({ path: `${REPO}/${rel}`, name: rel.split("/").at(-1), folder: rel.split("/").slice(0, -1).join("/"), at: [], recent: false, ...more });
    const answer = async (said: any) => (looks.at(-1)!.say(said), await settle());
    const listed = () => palette().items.map((one: any) => [one.section, one.label]);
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
      const form = all(view.newSession()).filter((one) => one.component === "StatusPill");
      expect(form.map((one) => one.args)).toEqual([["success", "Installed 1.2.0"], ["warning", "Update needed"], ["danger", "Missing"], ["success", "Installed 1.5.25"], ["info", "Checking"], ["success", "Built in"], ["success", "Built in"]]);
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

    test("a folder becomes a project, and is the one picked", async () => {
      await open({ new_menu_open: true });
      answers.add_project = () => (show({ workspaces: { ...VIEWS.workspaces, items: [PROJECT, { ...PROJECT, id: 5, display: "site", cwd: "/work/site" }] } }), { ok: true, created_id: 5 });
      chosen = null;
      press("new-browse");
      await settle();
      expect(sent).toEqual([]);
      view.folder.set_value(" /work/site ");
      press("new-add");
      await settle();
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
      expect(await reopen()).toBe("1");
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

    test("shows only when the core has spoken, there is no project, and it was not dismissed", async () => {
      const cases: [string, any, any, string[]][] = [
        ["no word yet", null, {}, []],
        ["no project", EMPTY, {}, ["welcome"]],
        ["the Chats folder alone", { ...EMPTY, workspaces: { items: [{ id: 3, group: "chats", machine: 0 }] } }, {}, ["welcome"]],
        ["dismissed", EMPTY, { welcome_dismissed: true }, []],
        ["a project", VIEWS, {}, []],
      ];
      for (const [name, views, fields, shown] of cases) {
        store.setState({ workspaces: { items: [] } } as any); // an empty list says nothing before the core has
        await open(fields, views);
        expect([name, opened()]).toEqual([name, shown]);
      }
    });

    test("Set up Deckhand… opens it again, whatever there is by now, and the core hears that it closed", async () => {
      await open({ welcome_dismissed: true }, { ...VIEWS, desk: { left_tab: "sessions" } });
      for (const _ of [1, 2]) {
        sent.length = 0;
        show({ navigation: { focus_widget: "setup" } });
        setUi({ welcome_open: true });
        await settle();
        expect(opened()).toEqual(["welcome"]);
        press("welcome-dismiss");
        await settle();
        expect([opened(), ui(), sent]).toEqual([[], { welcome_dismissed: true }, [{ type: "setup_sheet", open: false }]]);
        show({ navigation: { focus_widget: "" } });
      }
    });

    test("dismissing it, or going to the gallery, is for good", async () => {
      for (const [id, fields] of [["welcome-dismiss", { welcome_dismissed: true }], ["welcome-gallery", { welcome_dismissed: true, kit_gallery: true }]] as const) {
        await open({}, EMPTY);
        press(id);
        await settle();
        expect([id, opened(), ui()]).toEqual([id, [], fields]);
      }
    });

    test("a recent folder or a typed one becomes a project", async () => {
      for (const add of [() => last(row("Add site"), "on_click")({}, cx), () => (view.welcomeFolder.set_value("/work/site"), last(named("FormModal", layer("welcome"))[0], "on_submit")(cx))]) {
        sent.length = 0;
        answers.add_project = () => ({ ok: true, created_id: 5 });
        await open({}, EMPTY);
        expect(row("Add gone")).toBeUndefined();
        add();
        await settle();
        expect([sent, opened()]).toEqual([[{ type: "add_project", cwd: "/work/site" }], []]);
      }
      await open({}, EMPTY);
      chosen = "/work/site";
      press("welcome-browse");
      await settle();
      press("welcome-open");
      await settle();
      expect(sent.at(-1)).toEqual({ type: "open_workspace", path: "/work/site" });
    });
  });
});
