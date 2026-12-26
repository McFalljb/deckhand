// The IDE drawer and the overlays, over the window's own store and a `deckhand-ui` that writes down
// what it is told. Every command they send is held to the core's own list as it is sent. The real runtime
// loads them in `cargo test -p deckhand-shell -- check` and `deckhand check`.

import { expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { all, load } from "./load";

export const [lib] = (await load({}, "lib/store.js")) as [typeof import("../lib/store.js")];
export const { applyViewDelta, applyViewFull, store } = lib;
export const ROOT = new URL("..", import.meta.url).pathname;
export const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
export const KIT = read("types/deckhand-ui.d.ts");
export const DECKHAND = read("types/deckhand.d.ts");
export const PROTOCOL = read("../../docs/PROTOCOL.md");
export const SCRIPTS = ["ide/main.js", "ide/model.js", "ide/tree.js", "ide/explorer.js", "ide/ops.js", "ide/checkouts.js", "ide/git.js", "ide/git_model.js", "ide/history.js", "ide/search.js", "ide/outline.js", "ide/open.js", "overlays/main.js", "overlays/find.js", "overlays/model.js", "overlays/recent.js"];
export const COMPONENTS = [...KIT.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);
export const STATES = [...KIT.matchAll(/export const (\w+State): \{ \(/g)].map(([, name]) => name);

// ---- the core's commands ----

export const COMMANDS = new Map(
  [...DECKHAND.matchAll(/^    "([\w.]+)": \{(.*)\};$/gm)].map(([, type, fields]) => [type, [...fields.matchAll(/"(\w+)"(\??):/g)].map(([, name, optional]) => ({ name, optional: optional === "?" }))]),
);
/** What the core has beyond the released schema the types are made from; docs/PROTOCOL.md has to say so. */
export const SINCE: Record<string, string[]> = {
  changes_stage: ["status"],
  changes_unstage: ["status"],
  changes_discard: ["status"],
  new_claude_session: ["harness"],
};

/** The window's own (provider.rs), which are no commands of the core's. */
export const OWN: Record<string, string[]> = { save_and_rename: ["from", "to"], harness_install: ["item", "command"] };

export function assertCommand({ type, ...args }: any) {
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
export const ICONS = new Set([...read("tests/library-icons.txt").split("\n"), ...readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""))]);

export function assertIcon(name: unknown) {
  if (!ICONS.has(name as string)) throw new Error(`no icon ${name} is built in`);
}

/** A handler as the window calls it: it may answer with a plain value alone, so not with a promise. */
export const handler = (name: string, given: any) => (...args: any[]) => {
  const answer = given(...args);
  if (answer !== null && ["object", "function"].includes(typeof answer)) throw new Error(`${name} answers ${answer}`);
  return answer;
};

export type Call = { name: string; args: any[] };
export type Drawn = { component: string; args: any[]; calls: Call[] };

/** An element: every method is written down and gives it back; `when` runs its branch, as the real one. */
export function element(component: string, args: any[]): any {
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
export let layers: any[] = [];

/** A state. One of a layer closes as the real one: its panel is drawn again, and hears of it after. */
export function state(kind: string, args: any[]) {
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
export function rowList(self: any) {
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

export const timers = new Set<() => void>();
/** When each of them is due, by the clock the panels read. */
export const dues = new Map<() => void, number>();
export let now = 0;
export const clock = Date.now;
export const stopClock = () => void (Date.now = () => now);
export const goOnClock = () => void (Date.now = clock);
/** Lets the time go by: what is due in it runs then. */
export async function pass(ms: number) {
  for (const until = now + ms; ; ) {
    const [next] = [...timers].filter((run) => dues.get(run)! <= until).sort((a, b) => dues.get(a)! - dues.get(b)!);
    now = next ? Math.max(now, dues.get(next)!) : until;
    if (!next) return settle();
    if (timers.delete(next)) next();
    await settle();
  }
}
/** What the view does again and again. */
export let ticks: (() => void)[] = [];
/** The next time it does. */
export const poll = () => {
  now += 4000;
  for (const run of ticks) run();
};
/** How often it asked to be drawn. */
export let notified = 0;
export let copied = "";
export let keyboard: any = null;
export const cx = {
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

export const sent: any[] = [];
export const ran: string[] = [];
export const toasts: any[][] = [];
export let answers: Record<string, (request: any) => any> = {};
export const setUi = (partial: any) => store.setState((s: any) => ({ ui: Object.fromEntries(Object.entries({ ...s.ui, ...partial }).filter(([, value]) => value != null)) }));

/** Every `watch()` of the view on test. As the window's, each keeps its value and hears of every change, on screen or not. */
export let watching: { select: (state: any) => any; equality: (a: any, b: any) => boolean; value: any }[] = [];
export let redraws = 0;
export let telling = false;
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
export function watch(select: any, equality = Object.is) {
  const one = { select, equality, value: select(store.getState()) };
  watching.push(one);
  return { get value() { return one.value; } };
}

export const made = (names: string[], make: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => make(name, args) }]));
/** What the Mac's folder chooser is answered with. */
export let chosen: string | null = null;
/** The files on the clipboard. */
export let board: string[] = [];
export let stamps: (path: string) => any = () => null;
/** What the panels looked up in the files, and what each is told: `null` is its end. */
export type Look = { request: any; stopped: boolean; say: (said: any) => void };
export let looks: Look[] = [];
/** What git says of a checkout, by the kind of the question; nothing, where a test does not say. */
export let gitSays: Record<string, (request: any) => any> = {};
export let gitLooks: Look[] = [];
/** What the user had git do, and what each is told. */
export let gits: Look[] = [];
export const ofGit = (request: any) => {
  const own: Look = { request, stopped: false, say() {} };
  gitLooks.push(own);
  const said = gitSays[request.type]?.(request);
  return { next: async () => said ?? null, stop: () => void (own.stopped = true) };
};
export const look = (request: any) => (String(request.type).startsWith("git_") ? ofGit(request) : follow(looks, request));
export function follow(all: Look[], request: any) {
  const [told, heard]: [any[], ((said: any) => void)[]] = [[], []];
  const say = (said: any) => void (heard.shift() ?? ((one: any) => told.push(one)))(said);
  const own: Look = { request, stopped: false, say };
  all.push(own);
  return { next: () => new Promise((done) => (own.stopped ? done(null) : told.length > 0 ? done(told.shift()) : heard.push(done))), stop: () => void ((own.stopped = true), heard.splice(0).forEach((one) => one(null))) };
}
/** What was asked to be replaced, and what the panel is told of it. */
export let replaces: Look[] = [];
export const WINDOW = {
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

export const [{ default: Ide }, { default: Overlays }, { changeGroups, folderOf, repoRoot, uncommitted }, { Ops }, { pathsToType }, model, { machineRows }, { EDITOR_KEYS }] = await load(
  { "gpui-kit": { View: class {}, div: () => element("div", []) }, "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) }, deckhand: WINDOW, "../../lib/store.js": lib },
  "panels/ide/main.js", "panels/overlays/main.js", "panels/ide/model.js", "panels/ide/ops.js", "lib/paths.js", "panels/overlays/model.js", "panels/overlays/machines.js", "panels/settings/shortcuts.js",
);


export let view: any;
export const draw = () => all(view.render(cx));
export const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
export const last = (one: Drawn | undefined, method: string) => one?.calls.findLast((call) => call.name === method)?.args[0];
export const button = (id: string) => [...named("Button", id), ...named("IconButton", id)][0];
export const press = (id: string) => last(button(id), "on_click")({}, cx);
export const row = (label: string) => named("Row").find((one) => last(one, "label") === label)!;
export const titles = () => named("EmptyState").map((one) => one.args[0]);
/** Lets everything that was sent be answered, and what follows from it be drawn. */
export async function settle() {
  for (let i = 0; i < 6; i++) {
    view.render(cx);
    await new Promise((done) => setImmediate(done));
  }
}
export async function typed() {
  for (const run of [...timers]) timers.delete(run) && run();
  await settle();
}
export const of = (type: string) => sent.filter((one) => one.type === type);

/** Nothing on screen may share a state: two controls would write one text. */
export function mountedOnce() {
  const states = draw().flatMap((one) => [one.args, ...one.calls.map((call) => call.args)].flat()).filter((given) => STATES.includes(given?.kind));
  expect(states.filter((one, i) => states.indexOf(one) !== i).map(({ kind, args }) => [kind, ...args])).toEqual([]);
}

// ---- a desk ----

export const REPO = "/work/deckhand";
export const PROJECT = { id: 1, display: "deckhand", machine: 0, missing: false, hidden: false, group: "projects", cwd: REPO };
export const HARNESSES = [
  { id: "pi", name: "pi", installed: true, pending: false, state: "ok", version: "1.2.0" },
  { id: "claude", name: "Claude Code", installed: true, pending: false, state: "too_old", version: "2.0" },
  { id: "codex", name: "Codex", installed: false, pending: false, state: "missing", version: "" },
  { id: "agy", name: "Antigravity", installed: true, pending: false, state: "ok", version: "1.5.25" },
  { id: "copilot", name: "Copilot", installed: false, pending: true, state: "unchecked", version: "" },
];
export const SESSIONS = [
  { id: 7, project: 1, title: "Port the renderer", agent: "pi", home: false, shown_at: 9, active_tab: 70, pi_session_id: "pi-7" },
  { id: 8, project: 1, title: "Fix the handshake", agent: "claude", harness: "codex", home: false, shown_at: 5, active_tab: 80, pi_session_id: "cl-8" },
  { id: 2, project: 0, title: "Atlas", agent: "pi", home: true, shown_at: 99, active_tab: 20 },
];
export const VISIBLE = [
  { path: REPO, rel: "", name: "deckhand", dir: true, expanded: true },
  { path: `${REPO}/src`, rel: "src", name: "src", dir: true, expanded: false },
  { path: `${REPO}/README.md`, rel: "README.md", name: "README.md" },
  { path: `${REPO}/out.log`, rel: "out.log", name: "out.log", ignored: true },
];
export const CHANGED = [
  { path: "src/a.rs", status: "M", scope: "uncommitted", staged: true, unstaged: true, binary: false, additions: 3, deletions: 1 },
  { path: "src/gone.rs", status: "D", scope: "uncommitted", staged: false, unstaged: true, binary: false, additions: 0, deletions: 8 },
  { path: "new.md", status: "untracked", scope: "uncommitted", staged: false, unstaged: true, untracked: true, binary: false, additions: 9, deletions: 0 },
  { path: "old.rs", status: "A", scope: "committed", staged: false, unstaged: false, binary: false, additions: 1, deletions: 0 },
];
export const FILES = {
  filter: "", hide_ignored: false, root: REPO, page: 0, pages: 1, visible: VISIBLE, entries: [], search_results: [],
  worktrees: [{ path: REPO, branch: "main", current: true }],
  changes: { repos: [{ tab_id: 30, root: REPO }], selected: 30, root: REPO, loading: false, error: "", files: CHANGED },
};
export const VIEWS = {
  workspaces: { selected: 1, items: [PROJECT], recent_folders: [] },
  sessions: { current: 7, open: SESSIONS },
  desk: { left_tab: "files", session_project: 1, current_session: 7 },
  navigation: { focus_widget: "" },
  settings: { last_harness: "claude", harnesses: HARNESSES },
  files: FILES,
  docs: { items: [{ tab: 41, kind: "editor", name: "lib.rs", dirty: true }, { tab: 30, kind: "changes", name: "" }] },
};
export const NOTHING = { workspaces: { items: [], recent_folders: [] }, files: { worktrees: [], changes: { repos: [], selected: 0, files: [] } }, desk: { left_tab: "files" }, sessions: { open: [] } };

export let rev = 1;
export const show = (views: any) => applyViewDelta({ type: "view.delta", rev: ++rev, views } as any);
export const start = (View: any, ui: any = {}, views: any = VIEWS) => {
  [watching, layers, ticks] = [[], [], []];
  store.setState({ rev: null, ui: {} } as any);
  if (views) applyViewFull({ type: "view.full", rev: ++rev, views } as any);
  setUi(ui);
  view = new View();
  view.init(undefined, cx);
};

export const begin = () => {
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
};

/** What a test sets anew. (It reads them by their names.) */
export const rig = {
  set answers(value: typeof answers) { answers = value; },
  set board(value: typeof board) { board = value; },
  set chosen(value: typeof chosen) { chosen = value; },
  set gitLooks(value: typeof gitLooks) { gitLooks = value; },
  set gits(value: typeof gits) { gits = value; },
  set keyboard(value: typeof keyboard) { keyboard = value; },
  set notified(value: typeof notified) { notified = value; },
  set now(value: typeof now) { now = value; },
  set redraws(value: typeof redraws) { redraws = value; },
  set stamps(value: typeof stamps) { stamps = value; },
};
