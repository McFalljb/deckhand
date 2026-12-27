// The dialogs over the work (panels/modals) on the test core that all panels have (core.ts: Deckhand's own engine): what the
// core shows at first, and what a test presses. A `deckhand-ui` that writes down what it is told, refuses what the window
// refuses, and closes its layers as that does: `on_close` comes after the handler that closed one. The machines' dialog is
// still on the old core (modals.ts): what it sends is in `old`.
//
// Not a test file itself.

import { readdirSync, readFileSync } from "node:fs";
import type { Views } from "../../../schema/v2/protocol.gen.js";
import { standIn } from "./core";
import { all, COMPONENTS, type Drawn, last, load, made, ROOT, STATES } from "./load";
export { LATER, NOT_YET, refuse } from "./core";

export const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
const API = read("types/deckhand.d.ts");
const REFUSED = new Map([...read("types/deckhand-ui.d.ts").matchAll(/export type (\w+)Element = [^\n]*\{\n([\s\S]*?)\n  \};?/g)].map(([, name, body]) => [name, new Set([...body.matchAll(/^    (\w+)\(unavailable: never\)/gm)].map(([, method]) => method))]));
const ACTIONS = new Set([...API.slice(API.indexOf("export type ActionId ="), API.indexOf("export interface Commands {")).matchAll(/^    \| "([\w.]+)"/gm)].map(([, id]) => id));
/** The icons that are in the window: the library's, and Deckhand's own. */
export const ICONS = new Set([...read("tests/library-icons.txt").split("\n"), ...readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""))]);

// ---- the runtime ----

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
function state(kind: string, args: any[]) {
  const heard: any[] = [];
  const end = (committed: boolean) => {
    if (!self.shown) return false;
    self.shown = self.dirty = false;
    queueMicrotask(() => self.on_close?.(committed, cx));
    return true;
  };
  const self = {
    kind, args, shown: false, dirty: false, focused: 0, current: args[1] ?? "", on_close: undefined as any,
    value: () => self.current,
    set_value(value: string) {
      if (typeof value !== "string") throw new TypeError(`${kind} takes text, not ${value}`);
      self.current = value;
      for (const one of heard) one({}, cx);
    },
    on: (event: string, handler: any) => event === "change" && heard.push(guarded(`${kind}.on`, handler)) > 0,
    focus: () => void self.focused++,
    open: () => void (self.shown ||= true),
    is_open: () => self.shown,
    dismiss: () => void end(false),
    commit: () => end(true),
    set_dirty: (dirty: boolean) => void (self.dirty = dirty && self.shown),
    release() {},
  };
  return self;
}

// ---- what there is to see at first ----

export const NOW = Date.now();
const [MINUTE, HOUR] = [60_000, 3_600_000];
const quiet = { mark: "quiet", unseen: false, missing: false, hidden: false } as const;
/** Two other machines: the first answers, the second is off. */
export const [BOX, MINI] = ["00000000000000a2", "00000000000000a3"];
export const at = (id: string, machine = BOX) => `${id}@${machine}`;
export const project = (id: string, name: string, more: object = {}) => ({ project: id, name, folder: `/me/${name}`, repository: true, temporary: false, ...quiet, ...more });
/** A session with an agent in its first tab. `ses_4` has `tab_40`; `at` a machine all of it has. */
export const session = (n: number, title: string, more: object = {}, where = (id: string) => id) => ({
  session: where(`ses_${n}`), title, placement: "host", tabs: [where(`tab_${n}0`)], main: where(`tab_${n}0`), active: where(`tab_${n}0`), created: 1, unsent_comments: 0, used: NOW - n * MINUTE, project: "prj_1", ...quiet, ...more,
});
/** A tab with an agent; what waits for that is in `shows`. */
export const tab = (n: number, title: string, { shows = {}, ...more }: any = {}, where = (id: string) => id) => ({
  tab: where(`tab_${n}`), session: where(`ses_${Math.floor(n / 10)}`), title, mark: "quiet", unseen: false, placement: "host", preview: false, pinned: false, shows: { kind: "agent", agent: where(`agt_${n}`), ...shows }, ...more,
});
export const agent = (n: number, harness: string, more: object = {}, where = (id: string) => id) => ({
  agent: where(`agt_${n}`), harness, role: "tab_agent", activity: { state: "idle" }, placement: "host", confinement: "none", tab: where(`tab_${n}`), session: where(`ses_${Math.floor(n / 10)}`), ...more,
});
export const conversation = (n: number, title: string, more: object = {}) => ({ conversation: `conv_${n}`, harness: "pi", title, changed: NOW - HOUR, hidden: false, gone: false, ...more });
export const checkout = (path: string, branch: string, work: object = {}, more: object = {}) => ({ path, main: path === "/me/deckhand", can_remove: true, git: { bare: false, detached: false, locked: false, missing: false, forgettable: false, branch }, work: { changed: 0, merged: false, ...work }, ...more });
export const TREE = { root: "/me/deckhand", checkouts: [] as object[], expanded: [], hide_ignored: true, filter: "", page: 1, tree: { rows: [], pages: 1, loading: false }, changes: [], loading: false, outline: [] };
const machine = (id: string, name: string, state = "online") => ({ machine: id, name, state, os: "linux", arch: "x86_64" });
const sum = (tokens: number, usd: number) => ({ tokens, turns: 3, usd });
const starts = (...ready: string[]) => [["pi", "pi"], ["claude", "Claude Code"], ["codex", "Codex"]].map(([harness, name]) => ({ harness, name, state: ready.includes(harness) ? "ready" : "missing" }));
const harness = (id: string, name: string, prompt = "yes") => ({ harness: id, name, installed: true, can: { prompt }, isolation: "yes", terminals: true });
const BY = (list: any[], id: string) => Object.fromEntries(list.map((one) => [one[id], one]));
const far = (id: string) => at(id, MINI);

export const SEEN = {
  projects: BY([
    project("prj_1", "deckhand"), project("prj_2", "website", { pinned: 1 }),
    project(at("prj_6"), "server", { folder: "/srv/server", launch_revision: "rev-1" }), project(far("prj_7"), "far", { folder: "/srv/far" }),
  ], "project"),
  sessions: BY([
    session(1, "Session 1", { mark: "working" }), session(2, "Fix login", { project: "prj_2", mark: "waiting" }), session(3, "Broken", { mark: "error" }),
    session(4, "What is Odin", { project: undefined }), session(5, "Rename me", { project: undefined, unseen: true, conversation: "conv_5" }),
    session(6, "Far away", { project: at("prj_6") }, at), session(7, "Out of reach", { project: far("prj_7"), mark: "working" }, far),
    session(9, "Atlas itself", { project: undefined }),
  ], "session"),
  tabs: BY([
    tab(10, "pi", { mark: "working" }), tab(20, "Claude", { mark: "waiting" }), tab(21, "Reviewer"), tab(30, "Copilot", { mark: "error" }), tab(40, "Claude"), tab(50, "pi"),
    tab(60, "Claude", {}, at), tab(70, "pi", {}, far), tab(90, "pi"), tab(80, "zsh", { session: "ses_5", shows: { kind: "shell", agent: undefined, state: "running" } }),
  ], "tab"),
  agents: BY([
    agent(10, "pi", { title: "Session 1", activity: { state: "working" } }), agent(20, "claude"), agent(21, "codex"), agent(30, "copilot"), agent(40, "claude"), agent(50, "pi"),
    agent(60, "claude", {}, at), agent(70, "pi", {}, far), agent(90, "pi", { role: "atlas" }),
  ], "agent"),
  history: BY([
    conversation(1, "Old work", { project: "prj_1", changed: NOW - 2 * HOUR }), conversation(2, "Lost work", { project: "prj_1", gone: true, changed: 10_000 }),
    conversation(3, "A question"), conversation(4, "A record", { harness: "claude", changed: 50_000 }),
  ], "conversation"),
  desk: { atlas_open: false, left_tab: "sessions", project: "prj_1", session: "ses_1", tab: "tab_10" },
  navigation: { left_open: true, right_open: false, left_width: 280, right_width: 320, drawer_width: 400, drawer_pinned: false, sidebar: "projects", folded: [], sort: {} },
  workspaces: {
    here: { ...machine("00000000000000a1", "studio", "here"), os: "macOS" }, machines: [machine(BOX, "box"), machine(MINI, "mini", "offline")],
    order: ["prj_2", "prj_1", far("prj_7"), at("prj_6")], recent: [{ folder: "/me/notes", name: "notes", missing: false }], docks: [], recipes: [],
  },
  start: { everywhere: starts("pi", "claude"), projects: [], machines: [{ machine: BOX, rows: starts("pi", "claude") }, { machine: MINI, rows: starts("pi") }], last: "pi" },
  tools: { place: { default: true }, harnesses: [harness("pi", "pi"), harness("claude", "Claude Code"), harness("codex", "Codex"), harness("copilot", "Copilot"), harness("antigravity", "Antigravity", "no")], tools: [], managed_only: { everywhere: false, here: "inherit", on: false }, instruction_files: [], templates: [], links: [] },
  attention: { rows: [{ mark: "waiting", unseen: false, title: "Fix login", at: NOW, session: "ses_2" }, { mark: "error", unseen: false, title: "Broken", at: NOW, session: "ses_3" }], proposals: 0, mail: 0 },
  atlas: { name: "Atlas", open: false, mark: "quiet", unread: 0, proposals: [], memory_indexing: false, session: "ses_9" },
  settings: {
    settings: [], policy: { level: "balanced", names: {}, within: [], unread: [] }, accounts: [], choices: [], folders: [], extensions: [], usage_sources: [],
    web: { on: false, listening: false, browsers: [], listen: { address: "127.0.0.1:7433" } }, reachable: false, machines_on: true, memory_on: true, memory_days: 90, memory_links: [], plugins_on: true, plugins_paused: false, plugins_hide_rows: false, remote_panels: [], setup_done: true,
  },
  usage: {
    rows: [
      {
        harness: "claude", state: { kind: "read" }, refreshing: false, limit_reached: true, at: NOW - 5 * MINUTE, account: ".claude-work", plan: "Max", credits: "$4 left",
        today: sum(1200, 1), week: sum(12000, 10), month: sum(4_000_000, 40),
        limits: [{ name: "", percent: 96, minutes: 300, resets: NOW + 7_000_000 }, { name: "opus", minutes: 10080 }],
        models: [{ model: "opus", today: sum(1000, 0.9), week: sum(11000, 9), month: sum(3_000_000, 35) }, { model: "haiku", today: sum(0, 0), week: sum(1000, 1), month: sum(1000, 1) }].map(({ model, ...sums }) => ({ model, ...Object.fromEntries(Object.entries(sums).map(([period, { tokens, usd }]) => [period, { tokens, usd }])) })),
      },
      { harness: "codex", state: { kind: "signed_out" }, refreshing: false, limit_reached: false, account: "work" },
    ],
    roles: [],
  },
  notifications: {
    unread: 2,
    rows: [
      { notice: "ntc_1", kind: "waiting", title: "Fix login", at: NOW - MINUTE, read: false, project: "prj_2", session: "ses_2", tab: "tab_21" },
      { notice: "ntc_2", kind: "job", ended: "finished", title: "Nightly", at: NOW - 2 * MINUTE, read: false, job: "job_1" },
      { notice: "ntc_3", kind: "error", title: "Account", at: NOW - 3 * MINUTE, read: true, harness: "claude" },
      { notice: "ntc_4", kind: "finished", title: "Long gone", at: NOW - 4 * MINUTE, read: true, session: "ses_99" },
    ],
  },
};
type Seen = Record<string, any>;

// ---- the window ----

type Rig = Awaited<ReturnType<typeof standIn>>;
let rig: Rig = await standIn(); // (the first takes a second to start, which is no test's)
export let core: Rig["core"];
export let store: Rig["store"];
export let panel: any;
let shown: Seen = {};
/** What was sent, in order; what was asked of the old core; what the window was to do; and what it said. */
export let sent: any[] = [], old: any[] = [], ran: string[] = [], toasts: string[] = [];
/** How often a change drew the panel again. */
export let redraws = 0;
export let timers: (() => void)[] = [];
export const own: { folder: string | null } = { folder: null };
let failed: any[] = [];
export const forget = () => void (sent = []);

export const cx: any = {
  theme: () => ({ colors: { background: "the theme's" } }),
  notify() {},
  stop_propagation() {},
  sleep: async () => {},
  timer: { after: (_: number, body: (cx: any) => unknown) => void timers.push(() => body(cx)) },
  spawn: (work: (cx: any) => Promise<void>) => void work(cx).catch((error) => failed.push(error)),
};
export const setUi = (partial: any) => rig.store.setState((s) => ({ ui: Object.fromEntries(Object.entries({ ...s.ui, ...partial }).filter(([, value]) => value != null)) }));
const deckhand = {
  setUi,
  get store() { return rig.store; },
  command(request: any) {
    if (!request.type.includes(".")) return old.push(request), Promise.resolve({ ok: true });
    sent.push(request);
    return rig.deckhand.command(request);
  },
  run(id: string) {
    if (!ACTIONS.has(id)) throw new Error(`no action ${id}`);
    ran.push(id);
  },
  watch(select: any, equality: any = Object.is) {
    rig.store.subscribeWithSelector(select, () => void redraws++, equality);
    return rig.deckhand.watch(select, equality);
  },
  toast: (text: string) => void toasts.push(text),
  pickFolder: async () => own.folder,
};
// (loaded once: which core it is on is looked up at each use)
export const [{ messageTo, refusalOf, sessionRefusal }, { default: Modals, FOCUS }, { WIDTHS }, { groupOf }, { spanOf, until }, { takersOf }, { PAGES }] = await load(
  { "gpui-kit": { View: class {} }, "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) }, deckhand, "../../lib/store.js": { shallow: rig.lib.shallow, get store() { return rig.store; } } },
  "panels/modals/agents.js", "panels/modals/main.js", "panels/modals/chrome.js", "panels/modals/fleet.js", "panels/modals/usage.js", "panels/modals/message.js", "panels/settings/model.js",
);

const plain = (value: any) => JSON.parse(JSON.stringify(value));
/** Changes what is to be seen, all of it: `change((v) => (v.sessions.ses_1.title = "Other"))`. */
export async function change(edit: (views: Seen) => void) {
  const before = plain(shown);
  edit(shown);
  shown = plain(shown);
  core.show(Object.fromEntries(Object.keys(shown).filter((name) => JSON.stringify(shown[name]) !== JSON.stringify(before[name])).map((name) => [name, shown[name]])) as any);
  await settled();
}
export const focus = (widget: string) => change((v) => (v.navigation.focus = widget || undefined));
/** The link to the core goes, and is there again. */
export const OFF = { core: { state: "reconnecting" } }, ON = { core: { state: "connected" } };

export const draw = () => all(panel.render(cx));
/** All that was started comes to its end, and what comes of it is drawn. */
export async function settled() {
  for (let turn = 0; turn < 3; turn++) {
    draw();
    while (timers.length > 0) timers.shift()!();
    await new Promise((done) => setImmediate(done));
    await rig.settle();
    // (the core of the tests writes in this view that a command was done: web/tests/core.ts, `done`)
    if (JSON.stringify(store.getState().views.notifications) !== JSON.stringify(shown.notifications)) core.show({ notifications: shown.notifications ?? null }), await rig.settle();
  }
  if (failed.length > 0) throw failed.shift();
}

/** A new window, on a core with these views. `null`: it said nothing yet. */
export async function show(edit: ((views: Seen) => void) | null = () => {}, ui: object = {}) {
  [sent, old, ran, toasts, timers, failed, redraws, own.folder] = [[], [], [], [], [], [], 0, null];
  shown = edit ? plain(SEEN) : {};
  edit?.(shown);
  shown = plain(shown);
  rig = await standIn({ views: shown as Views });
  ({ core, store } = rig);
  core.on("view.focus", ({ widget }) => ((shown.navigation = { ...shown.navigation, focus: widget || undefined }), core.show({ navigation: plain(shown.navigation) }), {}) as any);
  core.on("worktree.list", ({ path }) => ({ root: path, loading: false, worktrees: path === "/me/website" ? [checkout(path, "next")] : [checkout("/me/deckhand", "main", { changed: 3, ahead: 2, behind: 1 }), checkout("/me/wt/x", "feat/x", { merged: true })], branches: [] }) as any);
  core.on("agent.start", () => ({ agent: "agt_99", session: "ses_99", tab: "tab_990" }));
  core.on("worktree.session", () => ({ session: "ses_99", tab: "tab_990" }));
  for (const name of ["session.mark_all_read", "project.forget_missing"] as const) core.on(name, () => ({ count: 1 }));
  core.on("usage.refresh", () => ({ items: [] }));
  core.on("project.add", () => ({ project: "prj_9" }));
  core.on("session.open", () => ({ session: "ses_99", tab: "tab_990" }));
  core.on("session.next_needing_you", () => ({ session: "ses_2" }));
  core.on("agent.send", () => ({ mail: "mail_1", state: "delivered" }));
  setUi(ui);
  panel = new Modals();
  panel.init(undefined, cx);
}
export async function opened(name: string, edit?: ((views: Seen) => void) | null) {
  await show(edit, { [`${name}_open`]: true });
  await settled();
  forget();
}

// ---- what is on screen ----

export const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
export const texts = () => named("Text").map((one) => one.args[0]);
export const pressable = (one: Drawn) => last(one, "on_click") && last(one, "disabled") !== true;
export const button = (id: string) => draw().find((one) => /Button$/.test(one.component) && one.args[0] === id)!;
const act = async (does: () => void) => (does(), await settled());
export async function press(id: string) {
  if (!button(id) || !pressable(button(id))) throw new Error(`cannot press ${id}`);
  await act(() => last(button(id), "on_click")({}, cx));
}
export const rows = () => named("Row").filter(pressable).map((row) => last(row, "label"));
export async function click(label: string) {
  const row = named("Row").find((one) => pressable(one) && last(one, "label") === label);
  if (!row) throw new Error(`no row ${label} in ${rows().join(" | ")}`);
  await act(() => last(row, "on_click")({}, cx));
}
export const pick = (id: string, index: number) => act(() => last(named("SegmentedControl", id)[0], "on_select")(index, cx));
/** The dialogs on screen, by their titles. */
export const open = () => named("FormModal").filter((one) => one.args[0].is_open()).map((one) => one.args[1]);
export const top = () => named("FormModal").filter((one) => one.args[0].is_open()).at(-1)!;
export async function submit() {
  if (last(top(), "submit_disabled") === true) throw new Error("it cannot be submitted");
  await act(() => last(top(), "on_submit")(cx));
}
/** Escape, or a click beside it: the runtime closes the layer and then says so. */
export const escape = () => act(() => top().args[0].dismiss());
export const flags = () => Object.keys(store.getState().ui).filter((name) => /^(projects|chats|machines|fleet|usage|notifications|message)_open$/.test(name));
export const cards = () => named("SettingsGroup").map((one) => one.args[0]);
export const nothings = () => named("EmptyState").map((one) => one.args[0]);
