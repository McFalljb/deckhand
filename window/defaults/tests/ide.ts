// The IDE drawer, over the window's own store and a `deckhand-ui` that writes down
// what it is told. Every command they send is held to the core's own list as it is sent. The real runtime
// loads them in `cargo test -p deckhand-shell -- check` and `deckhand check`.

import { standIn, LATER } from "./core";
import type { CommandName, Views, ChangeRow, WorktreeRow, SessionRow, TabRow } from "../../../schema/v2/protocol.gen.js";
import { readdirSync, readFileSync } from "node:fs";
import { all, Background, COMPONENTS, type Drawn, last, load, made, ROOT, STATES } from "./load";
let connection = await standIn();
export let { store, core } = connection;
export const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
export const SCRIPTS = readdirSync(`${ROOT}panels/ide`).filter((name) => name.endsWith(".js")).map((name) => `ide/${name}`);
export const COMMANDS = [...read("../../schema/v2/protocol.gen.ts").matchAll(/^  "([\w.]+)": \{ arguments:/gm)].map(([, name]) => name);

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
    kind, args, shown: false, dirty: false, items: [], options: [], focused: 0, on_close: undefined,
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
  await settle();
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
  theme: () => ({ colors: { primary: "primary", surface: "surface", background: "background" } }),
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
  get store() { return store; },
  copyFiles: (paths: string[]) => void (board = [...paths]),
  copiedFiles: async () => board,
  fileStamps: async (paths: string[]) => paths.map((path) => stamps(path)),
  setUi,
  look,
  git: (request: any) => follow(gits, request),
  pickFolder: async () => chosen,
  Surface: { new: (...args: any[]) => element("Surface", args) },
  get watch() { return connection.deckhand.watch; },
  run: (id: string) => void ran.push(id),
  toast: (...args: any[]) => void toasts.push(args),
  get command() { return dispatch; },
};

export const [{ default: Ide }, { changeGroups, folderOf, repoRoot, uncommitted }, { Ops }, { pathsToType }] = await load(
  { "gpui-kit": { Background, View: class {}, div: () => element("div", []) }, "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) }, deckhand: WINDOW },
  "panels/ide/main.js", "panels/ide/model.js", "panels/ide/ops.js", "lib/paths.js",
);

export let view: any;
export const draw = () => all(view.render(cx));
export const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
export const button = (id: string) => [...named("Button", id), ...named("IconButton", id)][0];
export const press = (id: string) => last(button(id), "on_click")({}, cx);
export const row = (label: string) => named("Row").find((one) => last(one, "label") === label)!;
export const titles = () => named("EmptyState").map((one) => one.args[0]);
/** Lets everything that was sent be answered, and what follows from it be drawn. */
export async function settle() {
  for (let i = 0; i < 3; i++) {
    await connection.settle();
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
const mark = { mark: "quiet", unseen: false, missing: false, hidden: false } as const;
export const PROJECT = { project: "prj_1", name: "deckhand", folder: REPO, branch: "main", repository: true, temporary: false, ...mark } as const;
export const SESSIONS: SessionRow[] = [
  { session: "ses_7", project: "prj_1", title: "Port the renderer", used: 9, main: "tab_70", active: "tab_70", tabs: ["tab_70", "tab_30", "tab_41", "tab_42"], placement: "host", created: 1, unsent_comments: 0, ...mark },
  { session: "ses_8", project: "prj_1", title: "Fix the handshake", used: 5, main: "tab_80", active: "tab_80", tabs: ["tab_80"], placement: "host", created: 2, unsent_comments: 0, ...mark },
  { session: "ses_2", title: "Atlas", used: 99, active: "tab_20", tabs: ["tab_20"], placement: "host", created: 3, unsent_comments: 0, ...mark },
];
export const sessions = (rows: SessionRow[]) => Object.fromEntries(rows.map((row) => [row.session, row]));
export const tree = (path: string, branch = "main", git = {}, more = {}): WorktreeRow => ({ path, main: path === REPO, can_remove: false, git: { branch, bare: false, detached: false, locked: false, missing: false, forgettable: false, ...git }, ...more });
export const change = (path: string, state: ChangeRow["file"]["state"] = "modified", more: Partial<ChangeRow> = {}): ChangeRow => ({ file: { path, state }, scope: "uncommitted", staged: "none", binary: false, credential: false, ...more });
export const CHANGED = [change("src/a.rs", "modified", { staged: "partly", added: 3, removed: 1 }), change("src/gone.rs", "deleted", { added: 0, removed: 8 }), change("new.md", "untracked", { added: 9, removed: 0 }), change("old.rs", "added", { scope: "committed", added: 1, removed: 0 })];
export const FILES = { filter: "", hide_ignored: false, root: REPO, page: 0, tree: { rows: [], pages: 1, loading: false }, expanded: [], outline: [], checkouts: [tree(REPO)], changes: CHANGED, loading: false };
const tab = (tab: TabRow["tab"], shows: TabRow["shows"]): TabRow => ({ tab, session: "ses_7", title: tab, mark: "quiet", unseen: false, placement: "host", preview: false, pinned: false, shows });
export const changesTab = (root: string) => tab("tab_30", { kind: "changes", root });
export const VIEWS = {
  projects: { prj_1: PROJECT }, sessions: sessions(SESSIONS),
  desk: { left_tab: "files", project: "prj_1", session: "ses_7", tab: "tab_30", atlas_open: false },
  tabs: { tab_30: changesTab(REPO), tab_70: tab("tab_70", { kind: "agent", agent: "agt_1" }), tab_41: tab("tab_41", { kind: "doc", path: `${REPO}/src/deep/b.rs`, view: "editor" }), tab_42: tab("tab_42", { kind: "doc", path: `${REPO}/a.md`, view: "page" }) },
  atlas: { name: "Atlas", session: "ses_2", open: false, mark: "quiet", unread: 0, proposals: [], memory_indexing: false },
  start: { everywhere: [{ harness: "pi", name: "pi", state: "ready" }, { harness: "claude", name: "Claude Code", state: "ready" }, { harness: "codex", name: "Codex", state: "missing" }], projects: [] },
  file_tree: FILES, actions: { can: COMMANDS },
} satisfies Views;
export const NOTHING = { projects: {}, file_tree: null, tabs: {}, desk: { left_tab: "files", atlas_open: false }, sessions: {} } satisfies Views;
export const panes = (ids: number[][], focused = 1) => {
  const files = { focused: `pane_${focused}`, nodes: ids.map((tabs, i) => ({ kind: "pane", pane: `pane_${i + 1}`, tabs: tabs.map((n) => `tab_${n}`) })) };
  return { ses_7: { main: { focused: "pane_9", nodes: [{ kind: "pane", pane: "pane_9", tabs: ["tab_70"] }] }, files } };
};

// A delayed test reply holds the engine request; even these pass through schema validation.
const defaults: typeof answers = {
  "file.list": ({ path }) => ({ path, git_pending: false, entries: [] }),
  "file.open": () => ({ tab: "tab_41", session: "ses_7" }), "changes.open": () => ({ tab: "tab_31", session: "ses_7" }), "changes.diff_file": () => ({ tab: "tab_32", session: "ses_7" }),
  "changes.list": ({ path }) => ({ root: path, files: [], truncated: false, loading: false }),
  "file.create_folder": ({ path }) => ({ path }), "file.create": ({ path }) => ({ path }),
  "shell.open": () => ({ tab: "tab_99", session: "ses_7" }), "worktree.session": () => ({ session: "ses_99" }), "pane.split": () => ({ pane: "pane_3" }),
};
const dispatch = (request: Parameters<typeof connection.deckhand.command>[0] | { type: "save_and_rename"; from: string; to: string }) => {
  sent.push(request);
  if (request.type === "save_and_rename") return Promise.resolve(answers.save_and_rename(request));
  return connection.deckhand.command(request);
};
export const show = (views: Views) => core.show(views);
export const start = async (View: typeof Ide, ui = {}, views: Views = VIEWS) => {
  [layers, ticks] = [[], []];
  connection = await standIn({ views });
  ({ store, core } = connection);
  const here = core;
  for (const type of COMMANDS as CommandName[]) here.on(type, (args) => {
    const reply = (answers[type] ?? defaults[type])?.(args) ?? {};
    if (!(reply instanceof Promise)) return reply;
    const previous = here.runningAll(type);
    queueMicrotask(() => {
      const id = here.runningAll(type).find((id) => !previous.includes(id))!;
      void reply.then((said) => here.finish(id, said));
    });
    return LATER;
  });
  setUi(ui);
  view = new View();
  view.init(undefined, cx);
};

// For tests driving Ops directly, let the engine clock run to the end of each command.
export async function done<T>(pending: Promise<T>) {
  await connection.settle();
  return pending;
}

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
  set stamps(value: typeof stamps) { stamps = value; },
};
