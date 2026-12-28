// The overlays (panels/overlays) on the test core that all panels have (core.ts: Deckhand's own engine): what the core shows
// at first, and what a test presses. A `deckhand-ui` that writes down what it is told; layers close as the window's do.
//
// Not a test file itself.

import { expect } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import type { TabRow, Views } from "../../../schema/v2/protocol.gen.js";
import { standIn } from "./core";
import { all, Background, COMPONENTS, type Drawn, last, load, made, ROOT, STATES } from "./load";
export { LATER, NOT_YET, refuse } from "./core";

export const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
/** What the window hands over: its own table. */
export const ACTIONS = [...read("../crates/deckhand-kit/src/actions.rs").matchAll(/^    a\("(\w+)", "([^"]*)", C::\w+, "((?:[^"\\]|\\.)*)"/gm)].map(([, id, label, shortcut]) => ({ id, label, shortcut: shortcut.replaceAll("\\\\", "\\") || null }));

const ICONS = new Set([...read("tests/library-icons.txt").split("\n"), ...readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""))]);
const handler = (name: string, given: any) => (...args: any[]) => {
  const answer = given(...args);
  if (answer !== null && ["object", "function"].includes(typeof answer)) throw new Error(`${name} answers ${answer}`); // as the window
  return answer;
};
function element(component: string, args: any[]): any {
  const drawn: Drawn = { component, args, calls: [] };
  const icon = { Icon: args[0], IconButton: args[1] }[component];
  if (icon !== undefined && !ICONS.has(icon)) throw new Error(`no icon ${icon} is built in`);
  const self: any = new Proxy({}, {
    get: (_, name) =>
      name === "drawn" ? drawn : (...given: any[]) => {
        drawn.calls.push({ name: String(name), args: given.map((one) => (String(name).startsWith("on_") ? handler(String(name), one) : one)) });
        for (const child of name === "child" ? given : name === "children" ? given[0] : []) if (!child?.drawn) throw new Error(`${component}.${String(name)} was given ${child}`);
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
  const heard: ((event: any, cx: any) => void)[] = [];
  const self: any = {
    kind, args, shown: false, dirty: false, items: [] as any[], options: [] as any[], focused: 0, current: kind === "SelectState" ? null : (args[1] ?? ""),
    value: () => self.current,
    set_value(value: string) {
      if (typeof value !== "string") throw new Error(`${kind} takes text, not ${value}`);
      self.current = kind !== "SelectState" || self.options.some((one: any) => one.value === value) ? value : null;
      for (const one of heard) one({}, cx);
    },
    focus: () => void self.focused++,
    on: (event: string, given: any) => event === "change" && heard.push(handler(event, given)) > 0,
    set_options: (options: any[]) => void (self.options = options),
    open: () => void ((self.shown = true), (layers = [...layers.filter((one) => one !== self), self])),
    is_open: () => self.shown,
  };
  if (kind === "OverlayState") {
    self.set_dirty = (dirty: boolean) => void (self.dirty = dirty);
    self.leave = (committed = false) => {
      self.shown = self.dirty = false;
      last(named("FormModal", self)[0] ?? named("ConfirmModal", self)[0], "on_close")?.(committed, cx);
    };
    // with all that is over it, and not while one of those holds a draft: the user is asked about that
    self.close = () => {
      const over = layers.slice(layers.indexOf(self)).filter((one) => one.shown);
      if (over.every((one) => !one.dirty)) for (const one of over.reverse()) one.dismiss ? one.dismiss() : (one.shown = false);
    };
    self.dismiss = () => queueMicrotask(() => self.shown && self.leave());
    self.commit = () => (self.leave(true), true);
  }
  if (kind === "PaletteState") {
    const taken = (items: any[]) => {
      if (items.reduce((sum, one) => sum + Object.keys(one).length, 0) > 1024) throw new RangeError("component delegate objects contain too many keys"); // gpui-shell's own limit
      return items;
    };
    Object.assign(self, {
      query: "", settled: 0, settle: () => void self.settled++, set_query: (text: string) => void (self.query = text),
      set_items: (items: any[]) => void (self.items = taken(items)), append: (items: any[]) => void (self.items = [...self.items, ...taken(items)]),
    });
  }
  return self;
}

// ---- a desk ----

const quiet = { mark: "quiet", unseen: false, missing: false, hidden: false } as const;
export const REPO = "/work/deckhand";
export const project = (id: string, name: string, more: object = {}) => ({ project: id, name, folder: `/work/${name}`, repository: true, temporary: false, ...quiet, ...more });
export const session = (n: number, title: string, more: object = {}) => ({ session: `ses_${n}`, title, placement: "host", tabs: [`tab_${n}0`], main: `tab_${n}0`, active: `tab_${n}0`, created: 1, unsent_comments: 0, project: "prj_1", ...quiet, ...more });
export const tab = (n: number, shows: object, more: object = {}) => ({ tab: `tab_${n}`, session: `ses_${Math.floor(n / 10) || 1}`, title: `Tab ${n}`, mark: "quiet", unseen: false, placement: "host", preview: false, pinned: false, shows, ...more }) as unknown as TabRow;
const agent = (n: number, harness: string) => ({ agent: `agt_${n}`, run: 1, harness, role: "tab_agent", activity: { state: "idle" }, placement: "host", confinement: "none", tab: `tab_${n}0`, session: `ses_${n}` });
export const STARTS = [
  { harness: "pi", name: "pi", state: "ready", model: "opus" },
  { harness: "claude", name: "Claude Code", state: "ready", account: "Work", model: "sonnet" },
  { harness: "codex", name: "Codex", state: "missing", install: { item: "cli", target: "copy", command: "npm install -g codex", update: false, runs_here: false } },
  { harness: "antigravity", name: "Antigravity", state: "ready" },
  { harness: "copilot", name: "Copilot", state: "looking" },
];
export const SEEN = {
  projects: { prj_1: project("prj_1", "deckhand") },
  sessions: { ses_7: session(7, "Port the renderer", { used: 9 }), ses_8: session(8, "Fix the handshake", { used: 5 }), ses_2: session(2, "Atlas", { used: 99, project: undefined }) },
  tabs: { tab_70: tab(70, { kind: "agent", agent: "agt_7" }), tab_80: tab(80, { kind: "agent", agent: "agt_8" }), tab_20: tab(20, { kind: "agent", agent: "agt_2" }) },
  agents: { agt_7: agent(7, "pi"), agt_8: agent(8, "codex"), agt_2: { ...agent(2, "pi"), role: "atlas" } },
  panes: {},
  docs: {},
  desk: { atlas_open: false, left_tab: "sessions", project: "prj_1", session: "ses_7", tab: "tab_70" },
  navigation: { left_open: true, right_open: false, left_width: 280, right_width: 320, drawer_width: 400, drawer_pinned: false, sidebar: "projects", folded: [], sort: {} },
  start: { everywhere: STARTS, projects: [], last: "claude" },
  workspaces: { here: { machine: "00000000000000a1", name: "Mac", state: "here", os: "macOS", arch: "arm64" }, machines: [], order: [], recent: [], docks: [], recipes: [] },
  jobs: { jobs: [], broken: [], paused: false, unread: 0, limits: {} },
  atlas: { name: "Atlas", open: false, mark: "quiet", unread: 0, proposals: [], memory_indexing: false, session: "ses_2" },
  settings: {
    settings: [], policy: { level: "balanced", names: {}, within: [], unread: [] }, accounts: [], choices: [], folders: [{ folder: "chats", path: "/me/Chats", chosen: false }], extensions: [], usage_sources: [],
    web: { on: false, listening: false, browsers: [], listen: { address: "127.0.0.1:7433" } }, reachable: false, machines_on: false, memory_on: true, memory_days: 90, memory_links: [], plugins_on: true, plugins_paused: false, plugins_hide_rows: false, remote_panels: [], setup_done: true,
  },
} as unknown as Views;

// ---- the window ----

type Rig = Awaited<ReturnType<typeof standIn>>;
let rig: Rig = await standIn(); // (the first takes a second to start, which is no test's)
export let core: Rig["core"];
export let store: Rig["store"];
export let view: any;
let shown: { [view: string]: any } = {};
/** What was sent, in order, what the window was to do, and what it said. */
export let sent: any[] = [], ran: string[] = [], toasts: any[][] = [], copied: string[] = [];
/** What the window looked up in the files, and what it is told: `null` is its end. */
export let looks: { request: any; stopped: boolean; say: (said: any) => void }[] = [];
/** How often a change drew it again. */
export let redraws = 0;
/** What the Mac's folder chooser is answered with. */
export const own: { folder: string | null } = { folder: null };

let failed: any[] = [];
export const cx: any = {
  theme: () => ({ colors: { primary: "primary", surface: "surface" } }),
  notify() {},
  spawn: (work: (cx: any) => Promise<void>) => void work(cx).catch((error) => failed.push(error)),
  write_to_clipboard: (text: string) => void copied.push(text),
};
export const setUi = (partial: any) => rig.store.setState((s) => ({ ui: Object.fromEntries(Object.entries({ ...s.ui, ...partial }).filter(([, value]) => value != null)) }));
export const ui = () => store.getState().ui as any;
function look(request: any) {
  const [told, heard]: [any[], ((said: any) => void)[]] = [[], []];
  const one = { request, stopped: false, say: (said: any) => void (heard.shift() ?? ((it: any) => told.push(it)))(said) };
  looks.push(one);
  return { next: () => new Promise((done) => (one.stopped ? done(null) : told.length ? done(told.shift()) : heard.push(done))), stop: () => void (one.stopped = true) }; // (the window ends it later: `say(null)`)
}
function asks(request: any) {
  sent.push(request);
  return rig.deckhand.command(request);
}
const deckhand = {
  ACTIONS, setUi, look,
  get store() { return rig.store; },
  command: asks,
  watch(select: any, equality: any = Object.is) {
    rig.store.subscribeWithSelector(select, () => void redraws++, equality);
    return rig.deckhand.watch(select, equality);
  },
  run: (id: string) => void ran.push(id),
  toast: (...said: any[]) => void toasts.push(said),
  pickFolder: async () => own.folder,
  Surface: { new: (...args: any[]) => element("Surface", args) },
};
// (loaded once: which core it is on is looked up at each use)
export const [{ default: Overlays }, model, { EDITOR_KEYS }] = await load(
  { "gpui-kit": { Background, View: class {}, div: () => element("div", []) }, "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) }, deckhand, "../../lib/store.js": { shallow: rig.lib.shallow, get store() { return rig.store; } } },
  "panels/overlays/main.js", "panels/overlays/model.js", "panels/settings/shortcuts.js",
);

/** Some of what is seen, changed. A view that is a map or a record keeps what isn't named; `undefined` takes that out. */
export const show = (views: { [view: string]: any }) => core.show(Object.fromEntries(Object.entries(views).map(([name, value]) => [name, (shown[name] = JSON.parse(JSON.stringify({ ...shown[name], ...value })))])) as any);
/** This window's focus is put somewhere: `picker:new_session`. */
export const focus = (widget: string) => show({ navigation: { focus: widget || undefined } });

/** All that was started comes to its end, and what comes of it is drawn. */
export async function settle() {
  for (let turn = 0; turn < 3; turn++) {
    view.render(cx);
    await new Promise((done) => setImmediate(done));
    await rig.settle();
  }
  if (failed.length > 0) throw failed.shift();
  view.render(cx);
}
/** A new window. A view that is `undefined` was not read yet. */
export async function start(uiFields: object = {}, views: { [view: string]: any } = {}) {
  [sent, ran, toasts, copied, looks, layers, failed, redraws, own.folder] = [[], [], [], [], [], [], [], 0, null];
  shown = Object.fromEntries(Object.entries({ ...SEEN, ...views }).filter(([, value]) => value !== undefined).map(([name, value]) => [name, JSON.parse(JSON.stringify({ ...(SEEN as any)[name], ...value }))]));
  rig = await standIn({ views: shown as Views });
  ({ core, store } = rig);
  core.on("view.focus", ({ widget }) => (focus(widget), {}));
  core.on("agent.start", () => ({ agent: "agt_9", session: "ses_9", tab: "tab_90" }));
  core.on("project.add", () => ({ project: "prj_5" }));
  setUi(uiFields);
  view = new Overlays();
  view.init(undefined, cx);
  await settle();
}

// ---- what is on screen ----

export const draw = () => all(view.render(cx));
export const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
export const button = (id: string) => [...named("Button", id), ...named("IconButton", id)][0];
export async function press(id: string) {
  if (!button(id) || last(button(id), "disabled")) throw new Error(`there is no button ${id} to press`);
  last(button(id), "on_click")({}, cx);
  await settle();
}
export const row = (label: string) => named("Row").find((one) => last(one, "label") === label)!;
export const texts = () => named("Text").map((one) => String(one.args[0]));
export const layer = (name: string) => view.layers[name];
export const opened = () => Object.keys(view.layers).filter((name) => layer(name).is_open());
export const form = (name: string) => named("FormModal", layer(name))[0];
export async function submit(name: string) {
  last(form(name), "on_submit")(cx);
  await settle();
}
/** Escape, or a click beside it. */
export async function escape(name: string) {
  layer(name).close ? layer(name).close() : (layer(name).shown = false);
  await settle();
}
/** Chooses an entry of a palette, which has closed when it says so. `aside`: with ⌘. */
export async function choose(name: string, id: string, aside = false) {
  layer(name).shown = false;
  last(named("CommandPalette", layer(name))[0], aside ? "on_aside" : "on_run")(id, cx);
  await settle();
}
export const of = (type: string) => sent.filter((one) => one.type === type);

/** Nothing on screen may share a state: two controls would write one text. */
export function mountedOnce() {
  const states = draw().flatMap((one) => [one.args, ...one.calls.map((call) => call.args)].flat()).filter((given) => STATES.includes(given?.kind));
  expect(states.filter((one, i) => states.indexOf(one) !== i).map(({ kind, args }) => [kind, ...args])).toEqual([]);
}
