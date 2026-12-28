// The work area on the test core that all panels have (core.ts: Deckhand's own engine): what the core shows at first, and what a
// test presses. A command, a view or a reply that the protocol doesn't have fails the test.
//
//   await start({ desk: … });   core.on("tab.close", () => refuse("busy"));   await press("close-tab_71");   expect(took())…
//
// Not a test file itself.

import { expect } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import type { Views } from "../../../schema/v2/protocol.gen.js";
import { standIn } from "./core";
import { all, Background, COMPONENTS, type Drawn, last, load, made, ROOT, STATES } from "./load";
import { cx as ui, element, failed, fresh, state as formState } from "./settings_ui";
export { LATER, NOT_YET, refuse } from "./core";
export { copied, layers } from "./settings_ui";

export const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
const API = read("types/deckhand.d.ts");
export const ACTIONS = new Set([...API.slice(API.indexOf("type ActionId")).split(";")[0].matchAll(/"(\w+)"/g)].map(([, id]) => id));
const ICONS = new Set([...read("tests/library-icons.txt").split("\n"), ...readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""))]);
/** What `can` has unless a test takes it away: each command that a panel may send. */
export const NEVER = new Set([...read("lib/store.d.ts").match(/export type NeverFromAPanel =([^;]*);/)![1].matchAll(/"([^"]+)"/g)].map(([, name]) => name));
export const CAN = [...read("../../schema/v2/protocol.gen.ts").match(/export type CommandName = ([^;]*);/)![1].matchAll(/"([^"]+)"/g)].map(([, name]) => name).filter((name) => !NEVER.has(name));

// ---- what there is to see at first ----

export const BOX = "00000000000000a2";
const quiet = { mark: "quiet", unseen: false };
export const by = (id: string, ...rows: any[]) => Object.fromEntries(rows.map((row) => [row[id], row]));
export const tab = (n: number | string, shows: object, title = "", more: object = {}) => ({ tab: `tab_${n}`, session: "ses_7", title, placement: "host", preview: false, pinned: false, shows, ...quiet, ...more });
export const shell = (n: number | string, title = "zsh", more: object = {}) => tab(n, { kind: "shell", state: "at_prompt" }, title, more);
export const doc = (n: number, path: string, view = "editor", more: object = {}) => tab(n, { kind: "doc", view, path, doc: `doc_${n}` }, path, more);
export const page = (n: number, title: string, more: object = {}, own: object = {}) => tab(n, { kind: "browser", url: "http://localhost:3000/", loading: false, page: "open", private_page: false, per_cent_zoom: 100, ...own }, title, more);
export const agentTab = (n: number | string, title: string, shows: object = {}, more: object = {}) => tab(n, { kind: "agent", agent: `agt_${n}`, ...shows }, title, more);
export const agent = (n: number | string, harness = "codex", more: object = {}) => ({ agent: `agt_${n}`, run: 1, harness, role: "tab_agent", activity: { state: "idle" }, placement: "host", confinement: "none", tab: `tab_${n}`, ...more });
export const session = (n: number | string, title: string, tabs: string[], more: object = {}) => ({ session: `ses_${n}`, title, placement: "host", missing: false, hidden: false, tabs, created: 1, unsent_comments: 0, main: tabs[0], active: tabs[0], ...quiet, ...more });
export const project = (id: string, name: string, more: object = {}) => ({ project: id, name, folder: `/w/${name}`, repository: true, temporary: false, missing: false, hidden: false, ...quiet, ...more });
export const document_ = (n: number, more: object = {}) => ({ doc: `doc_${n}`, path: `/w/deckhand/${n}`, rev: 1, saved: 1, disk: "same", line_end: "lf", readonly: false, tabs: [`tab_${n}`], recovery: "kept", ...more });
export const plugin = (id: string, panes: object[], state = "running") => ({ about: { plugin: id, name: id, version: "1", state, package: "a".repeat(64), capabilities: ["display"], errors: 0, adds: { actions: [], events: [], panes, link_handlers: [], services: [] } }, shown: { bars: [], styles: [], actions: [] }, data: {} });
export const checkout = (path: string, branch: string | undefined, main = false) => ({ path, main, can_remove: !main, git: { bare: false, detached: !branch, locked: false, missing: false, forgettable: false, ...(branch && { branch }) } });
export const tree = (more: object = {}) => ({ root: "/w/deckhand", checkouts: [checkout("/w/deckhand", "feat/x")], expanded: [], hide_ignored: true, filter: "", page: 1, tree: { rows: [], pages: 1, loading: false }, changes: [], loading: false, outline: [], ...more });
export const machine = (id: string, name: string, state = "online") => ({ machine: id, name, state, os: "macOS", arch: "arm64" });
export const workspaces = (more: object = {}) => ({ here: machine("00000000000000a1", "Mac", "here"), machines: [], order: [], recent: [], docks: [], recipes: [], ...more });
export const harness = (id: string, name: string, can: object = {}) => ({ harness: id, name, installed: true, can, isolation: "yes", terminals: true });
export const tools = (more: object = {}) => ({
  place: { default: true }, harnesses: [harness("pi", "pi"), harness("claude", "Claude Code"), harness("codex", "Codex"), harness("antigravity", "Antigravity", { prompt: "no", rename: "no", model: "no" })], tools: [],
  managed_only: { everywhere: false, here: "inherit", on: false }, instruction_files: [], templates: [], links: [], ...more,
});
export const starts = (...ready: string[]) => ["pi", "claude", "codex", "antigravity"].map((id) => ({ harness: id, name: { pi: "pi", claude: "Claude Code", codex: "Codex" }[id] ?? "Antigravity", state: ready.includes(id) ? "ready" : "missing" }));
export const status = (more: object = {}) => ({ version: "2.0.0", holder: "connected", update: { state: "up_to_date", checks: true, later: false, signed: false }, offers: [], ...more });
export const comment = (n: number, text: string, more: object = {}) => ({ comment: `com_${n}`, number: n, source: "code", session: "ses_7", what: "a line", text, resolved: false, has_crop: false, ...more });
export const proposals = (n: number) => ({ rows: [], proposals: n, mail: 0 });

/** The tree of panes that each session has. */
const leaf = (n: number, tabs: number[], active = tabs[0], within?: number) => ({ kind: "pane", pane: `pane_${n}`, tabs: tabs.map((id) => `tab_${id}`), ...(active && { active: `tab_${active}` }), ...(within && { within: `split_${within}` }) });
export const FILES = { nodes: [leaf(5, [80, 81])], focused: "pane_5" };
export const one = (active = 70, tabs = [70, 71]) => ({ main: { nodes: [leaf(1, tabs, active)], focused: "pane_1" }, files: FILES });
/** Pane 1 on the left, and on the right 2 over 3. */
export const split = (more: object = {}, actives: { [pane: number]: number } = {}, tabs: { [pane: number]: number[] } = {}) => {
  const own = (n: number, ids: number[], within: number) => leaf(n, tabs[n] ?? ids, actives[n] ?? (tabs[n] ?? ids)[0], within);
  return {
    main: {
      nodes: [
        { kind: "split", split: "split_50", side_by_side: true, per_mille: 600 }, own(1, [70, 71], 50),
        { kind: "split", split: "split_51", side_by_side: false, per_mille: 300, within: "split_50" }, own(2, [72], 51), own(3, [73], 51),
      ],
      focused: "pane_1", ...more,
    },
    files: FILES,
  };
};

export const TABS = [agentTab(70, "Fix the release", {}, { mark: "working" }), shell(71), page(72, "localhost"), doc(73, "PLAN.md", "page"), doc(80, "main.rs"), doc(81, "logo.png", "image"), shell(90, "another session's", { session: "ses_8" }), agentTab(50, "Atlas", {}, { session: "ses_5", pinned: true })];
export const SESSION = session(7, "Fix the release", TABS.slice(0, 6).map((it) => it.tab), { project: "prj_2", conversation: "conv_abc", mark: "working", used: 9 });
export const SEEN: { [view: string]: any } = {
  desk: { atlas_open: false, left_tab: "sessions", project: "prj_2", session: "ses_7", tab: "tab_70" },
  sessions: by("session", SESSION, session(8, "Docs", ["tab_90"], { project: "prj_2", used: 5 }), session(5, "Atlas", ["tab_50"])),
  tabs: by("tab", ...TABS),
  agents: by("agent", agent(70, "codex", { activity: { state: "working" } }), agent(50, "pi", { role: "atlas" })),
  panes: { ses_7: one(), ses_8: { main: { nodes: [leaf(8, [90])], focused: "pane_8" } }, ses_5: { main: { nodes: [leaf(9, [50])], focused: "pane_9" } } },
  docs: by("doc", document_(73), document_(80), document_(81)),
  projects: by("project", project("prj_2", "deckhand", { branch: "main" })),
  file_tree: tree(),
  workspaces: workspaces(),
  tools: tools(),
  start: { everywhere: starts("pi", "claude", "codex"), projects: [] },
  atlas: { name: "Atlas", open: false, mark: "quiet", unread: 0, proposals: [], memory_indexing: false, session: "ses_5", agent: "agt_50", tab: "tab_50" },
  attention: proposals(0),
  notifications: { unread: 0, rows: [] },
  navigation: { left_open: true, right_open: true, left_width: 280, right_width: 320, drawer_width: 400, drawer_pinned: false, sidebar: "projects", folded: [], sort: {} },
  status: status(),
  recoverable: {},
  plugins: {},
  actions: { can: CAN },
};

// ---- the window ----

type Rig = Awaited<ReturnType<typeof standIn>>;
let rig: Rig = await standIn(); // (the first takes a second to start, which is no test's)
export let core: Rig["core"];
export let store: Rig["store"];
export let work: any;
/** What was sent, in order; what the window was to do; and what it said. */
export let sent: any[] = [];
export let ran: string[] = [];
export let toasted: any[][] = [];
/** How often a change drew it again. */
export let redrawn = 0;
let notices: any;

/** A menu, beside the states that the forms have. */
function state(kind: string, args: any[]) {
  if (kind !== "PaletteState") return formState(kind, args);
  const self: any = { kind, args, shown: false, options: [], open: () => void (self.shown = true), is_open: () => self.shown, set_items: (items: any[]) => void (self.options = items) };
  return self;
}
/** An element, whose icon has to be one that is built in. */
function drawn(component: string, args: any[]) {
  const icon = { Icon: args[0], IconButton: args[1] }[component];
  if (icon !== undefined && !ICONS.has(icon)) throw new Error(`no icon ${icon} is built in`);
  return element(component, args);
}
export const cx: any = { ...ui, theme: () => ({ colors: { border: "border", primary: "primary", surface: "surface" } }), stop_propagation() {} };
export const setUi = (partial: object) => rig.store.setState((s) => ({ ui: { ...s.ui, ...partial } }));
export const inUi = () => Object.fromEntries(Object.entries(store.getState().ui).filter(([, value]) => value != null));
const asks = (request: any) => (sent.push(JSON.parse(JSON.stringify(request))), rig.deckhand.command(request));
// (loaded once: which core it is on is looked up at each use)
const deckhand = {
  setUi,
  get store() { return rig.store; },
  get command() { return asks; },
  watch(select: any, equality: any = Object.is) {
    // (as the shell has it: asks each selector, then its equality, and draws)
    const it = { value: select(rig.store.getState()) };
    rig.store.subscribe((now) => {
      const next = select(now);
      if (!equality(it.value, next)) (it.value = next), redrawn++;
    });
    return it;
  },
  run: (id: string) => void ran.push(id),
  toast: (...said: any[]) => void toasted.push(said),
  ...made(["Surface", "ModSlot"], drawn),
};
export const [{ default: Work }, model, rail] = await load(
  { "gpui-kit": { Background, View: class {}, div: () => element("div", []) }, "deckhand-ui": { ...made(COMPONENTS, drawn), ...made(STATES, state) }, deckhand },
  "panels/work/main.js", "panels/work/model.js", "panels/work/rail.js",
);

/** These views are like this now; the others stay. */
export async function show(views: { [view: string]: any }) {
  if ("notifications" in views) notices = views.notifications;
  core.show(views as any);
  await settle();
}
const shown = (view: string) => JSON.parse(JSON.stringify((store.getState().views as any)[view]));
/** One entry of a view is like this now, beside what it has. */
export const change = (view: string, id: string, more: object) => show({ [view]: { ...shown(view), [id]: { ...shown(view)[id], ...more } } });
export const showTab = (n: number, more: any) => change("tabs", `tab_${n}`, { ...more, ...(more.shows && { shows: { ...shown("tabs")[`tab_${n}`].shows, ...more.shows } }) });
export const showAgent = (more: object, n = 70) => change("agents", `agt_${n}`, more);
export const showSession = (more: object, id = "ses_7") => change("sessions", id, more);
export const showPanes = (panes: object) => change("panes", "ses_7", { files: undefined, ...panes });
/** This tab has the keyboard. */
export const front = (n: number) => show({ desk: { ...shown("desk"), tab: `tab_${n}` } });
export const can = (...without: string[]) => show({ actions: { can: CAN.filter((name) => !without.includes(name)) } });
/** The link to the core goes, and is there again. */
export const OFF = { core: { state: "reconnecting" } }, ON = { core: { state: "connected" } };

/** All that was started comes to its end, and what comes of it is drawn. */
export async function settle() {
  await rig.settle();
  for (let turn = 0; turn < 3; turn++) await new Promise((done) => setImmediate(done));
  await rig.settle();
  // (the core of the tests writes in this view that a command was done: web/tests/core.ts, `done`)
  if (JSON.stringify(store.getState().views.notifications) !== JSON.stringify(notices)) core.show({ notifications: notices ?? null }), await rig.settle();
  if (failed.length > 0) throw failed.shift();
  work.render(cx);
}
/** A new window on a core with these views. `undefined`: one that isn't read yet. */
export async function start(views: { [view: string]: any } = {}, ui: object = {}, setup?: () => void) {
  fresh();
  [sent, ran, toasted] = [[], [], []];
  const seen = Object.fromEntries(Object.entries({ ...SEEN, ...views }).filter(([, view]) => view !== undefined));
  notices = seen.notifications;
  rig = await standIn({ views: seen as Views });
  ({ core, store } = rig);
  const opens = (n: number) => () => ({ tab: `tab_${n}`, session: "ses_7" }) as any;
  for (const name of ["shell.open", "browser.open", "file.open", "doc.open_markdown", "changes.open", "app.open"] as const) core.on(name, opens(99));
  core.on("pane.split", () => ({ pane: "pane_9" }));
  for (const name of ["agent.restart", "agent.reload"] as const) core.on(name, () => ({ now: [], once_idle: [], cant: [] }));
  for (const name of ["agent.start", "agent.resume"] as const) core.on(name, () => ({ agent: "agt_99", session: "ses_7", tab: "tab_99" }));
  core.on("conversation.resume_copy", () => ({ session: "ses_9" }));
  core.on("changes.list", () => ({ root: "/w/deckhand", loading: false, files: [], truncated: false }));
  core.on("comment.list", () => ({ comments: [] }));
  core.on("app.list", () => ({ session: "ses_7", apps: [] }));
  setup?.();
  setUi(ui);
  work = new Work();
  work.init(undefined, cx);
  await settle();
  redrawn = 0;
}
export const begin = () => start();
/** After every test: whatever was run is an action of the window's, and what was sent the core of the tests has looked at (core.ts). */
export const end = () => expect(ran.filter((id) => !ACTIONS.has(id))).toEqual([]);

// ---- what is on screen ----

export const draw = (): Drawn[] => all(work.render(cx));
export const named = (component: string, first?: any) => draw().filter((it) => it.component === component && (first === undefined || it.args[0] === first));
export const button = (id: string) => [...named("Button", id), ...named("IconButton", id)][0];
export const has = (id: string) => button(id) !== undefined;
export const isOff = (id: string) => last(button(id), "disabled") ?? false;
export const says = (text: string) => named("Text", text).length > 0;
export const nothings = () => named("EmptyState").map((it) => it.args[0]);
export const surfaces = () => named("Surface").map((it) => it.args[0]);
export const box = (id: string) => named("div").find((it) => last(it, "id") === id)!;
export const label = (title: string) => named("Row").find((it) => String(last(it, "label") ?? "").split(", ")[0] === title)!;
/** The tabs in front, as they are called. */
export const inFront = () => named("Row").map((it) => String(last(it, "label") ?? "")).filter((said) => said.endsWith(", in front")).map((said) => said.replace(", in front", ""));
/** As the window calls a handler: it refuses a promise from one. */
export async function does(handler: any, ...args: any[]) {
  const said = handler(...args, cx);
  if (typeof said === "object" && said !== null) throw new Error(`a handler answers ${said}`);
  await settle();
}
/** What was sent since the last look, but for what only reads. */
export const took = () => sent.splice(0).filter(({ type }) => type !== "comment.list" && type !== "changes.list");
/** Presses it when it can be pressed, and does not wait for what comes of it. */
export function start_(id: string) {
  expect([id, has(id), isOff(id)]).toEqual([id, true, false]);
  last(button(id), "on_click")({ click_count: 1 }, cx);
}
export async function press(id: string) {
  start_(id);
  await settle();
}
export const click = (title: string, click_count = 1) => does(last(label(title), "on_click"), { click_count });
/** The form that is open, by its title. */
export const form = (title: string) => draw().find((it) => /^Form/.test(it.component) && it.args[1] === title)!;
export async function submit(title: string) {
  expect([title, last(form(title), "submit_disabled") ?? false]).toEqual([title, false]);
  await does(last(form(title), "on_submit"));
}
/** What the menu that was opened last offers, and what of it can be chosen. */
export const items = () => work.menus.palette.options as any[];
export const offered = () => items().filter((it) => !it.disabled).map((it) => it.id);
export const item = (id: string) => items().find((it) => it.id === id);
/** Runs an entry of the open menu. */
export async function run(entry: string) {
  work.menus.palette.shown = false;
  await does(last(named("CommandPalette")[0], "on_run"), entry);
}
/** Opens the menu of a button and chooses from it. */
export async function pick(id: string, entry: string) {
  await press(id);
  expect([work.menus.palette.shown, offered()]).toEqual([true, expect.arrayContaining([entry])]);
  await run(entry);
}
/** Opens the menu of a tab, as a right click does. */
export async function menuOf(n: number) {
  const [which, open] = box(`strip-tab-tab_${n}`).calls.find((call) => call.name === "on_mouse_down")!.args;
  expect(which).toBe("right");
  await does(open, {});
}
