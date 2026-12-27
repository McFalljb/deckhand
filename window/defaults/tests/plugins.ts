// The Mods page on the test core that all panels have (core.ts: Deckhand's own engine): some mods to see, and what a test
// presses. How the window draws and calls back is in examples.ts: whose turn it is, and what is refused in a draw.
//
//   await open({ desk: { left_tab: "plugins" } });  core.on("plugin.reload", () => refuse("busy"));  press("mod-reload");  await settle();
//
// Not a test file itself.

import type { PluginAdds, PluginRow, Views } from "../../../schema/v2/protocol.gen.js";
import type { Ended } from "../lib/store.js";
import { standIn } from "./core";
import { begin, elements, gesture, invalidate, make, mount, named, notInADraw, settle as turns, State, turn } from "./examples";
import { COMPONENTS, last, load } from "./load";
export { LATER, refuse } from "./core";
export { button, choose, copied, cx, draw, focused, named, press, read, REPO, rig, row, rows, said, shown, State, view } from "./examples";

// ---- some mods ----

export const HASH = (letter: string) => letter.charCodeAt(0).toString(16).repeat(32);
export const ADDS: PluginAdds = {
  actions: [{ id: "fetch", title: "Fetch it all", shortcut: "cmd-shift-f", subtitle: "Fetches", handler: "fetch" }],
  events: [{ event: "tab.*" }],
  panes: [
    { id: "main", title: "Results", kind: "panel", placement: "split", entry: "ui/main.js" },
    { id: "tui", title: "Lazygit", kind: "terminal", placement: "tab", argv: ["lazygit", "--path", "it's here"], folder: "/w/app" },
  ],
  link_handlers: [{ id: "commit", pattern: "[0-9a-f]{40}", pane: "tui" }, { id: "pr", pattern: "/pull/", action: "fetch" }],
  services: [{ name: "Watcher", cmd: "watch" }],
};
export const NOTHING: PluginAdds = { actions: [], events: [], panes: [], link_handlers: [], services: [] };
export const mod = (plugin: string, name: string, more: Partial<PluginRow> = {}): PluginRow => ({
  plugin, name, version: "1.2.0", description: `${name} for everyone`, state: "running", package: HASH(plugin[0]), approved: HASH(plugin[0]), capabilities: ["display"], errors: 0, adds: NOTHING, ...more,
});
export const GIT = mod("git", "Git Tools", {
  capabilities: ["display", "exec"], can_revert: true, adds: ADDS, actions: [{ id: "fetch", title: "Fetch it all" }, { id: "extra", title: "Extra one" }], used: { runs: 2, errors: 0, ms: 9, first: 1, last: Date.now() - 2 * 3_600_000 - 60_000 },
});
export const NEW = mod("new", "New Thing", { state: "waiting_for_review", approved: undefined, capabilities: [], adds: undefined, asks_for: ["network", "service"], would_add: ADDS, by_agent: true });
export const UPDATE = mod("up", "Updated", { state: "waiting_for_review", package: HASH("v"), asks_for: ["display", "send_text"], would_add: NOTHING });
export const OFF = mod("off", "Off One", { state: "disabled" });
export const BAD = mod("bad", "Bad One", { state: "quarantined", errors: 3, last_error: "TypeError: x is undefined" });
export const OLD = mod("zold", "Old One", { state: "disabled", archived: true });
export const ITEMS = [GIT, NEW, UPDATE, OFF, BAD, OLD];
export const FOLDER = "/Users/me/data/plugins";
/** The view of these. */
export const seen = (...mods: PluginRow[]) => Object.fromEntries(mods.map((about) => [about.plugin, { about, shown: { bars: [], styles: [], actions: [] }, data: {} }]));

// ---- the page ----

type Rig = Awaited<ReturnType<typeof standIn>>;
let on: Rig = await standIn(); // (the first takes a second to start, which is no test's)
export let core: Rig["core"];
export let link: Rig["link"];
/** What was sent, in order, and what was said. */
export let sent: any[] = [], toasts: string[] = [];
/** How many changes of the store drew the page. */
export let moved = 0;
/** What the window itself answers when it is to open Deckhand's prompt. */
export const own: { review: Ended } = { review: { end: "done" } };
let has: { [view: string]: any } = {};

const LEFT = { left_open: true, right_open: true, left_width: 280, right_width: 320, drawer_width: 400, drawer_pinned: false, sidebar: "projects", folded: [], sort: {} };
const SETTINGS = {
  settings: [], policy: { level: "balanced", names: {}, within: [], unread: [] }, accounts: [], choices: [], folders: [], extensions: [], usage_sources: [], web: { on: false, listening: false, browsers: [], listen: { address: "127.0.0.1:7433" } },
  reachable: false, machines_on: true, memory_on: true, memory_days: 90, memory_links: [], plugins_on: true, plugins_paused: false, plugins_hide_rows: false, remote_panels: [], setup_done: true,
};
export const CAN = ["view.left_tab", "workspace.open", "atlas.overview", "shell.open", "terminal.send_text", "plugin.list", "plugin.check", "plugin.reload", "plugin.open", "plugin.approve", "plugin.disable", "plugin.revert", "plugin.set_enabled", "plugin.pause_all", "plugin.allow_hide_rows", "plugin.action"];
const SEEN = { actions: { can: CAN }, plugins: seen(...ITEMS), settings: SETTINGS, desk: { atlas_open: false, left_tab: "sessions", session: "ses_7" }, navigation: LEFT };

function asks(request: any) {
  notInADraw(request.type);
  sent.push(request);
  if (request.type !== "review_mod") return on.deckhand.command(request);
  // the window's own (REVIEW_MOD, provider.rs), and only the press itself may ask for it
  if (!gesture || JSON.stringify(Object.keys(request)) !== '["type","id"]') throw new Error("review_mod is the user's to ask for, by the mod's id");
  return Promise.resolve(own.review);
}
/** As deckhand.js has it: what hears of a change is not what the user pressed, and it is one call of `equal`. */
function watch(select: any, equal: any = Object.is) {
  const one = { value: select(on.store.getState()) };
  on.store.subscribeWithSelector(select, (value: any) => (moved++, (one.value = value), invalidate()), equal);
  return one;
}
export const setUi = (partial: object) => turn.run(undefined, () => on.store.setState((now) => ({ ui: Object.fromEntries(Object.entries({ ...now.ui, ...partial }).filter(([, value]) => value != null)) })));
export const ui = () => on.store.getState().ui;
/** What the window runs of the mods, by its own word. */
export const runsNow = (...items: { id: string; hash: string }[]) => on.store.setState({ mods: { items: items.map((one) => ({ ...one, caps: [] })) } });

const element = elements();
// (loaded once: which core it is on is looked up at each use)
export const [{ default: Mods }, model] = await load(
  {
    "gpui-kit": { View: class {}, div: () => element("div", []) },
    "deckhand-ui": { ...make(COMPONENTS, element), ...make(["InputState", "SelectState", "OverlayState"], (kind, args) => new State(kind, args)) },
    deckhand: { ...make(["ModSlot"], element), ACTIONS: [], watch, setUi, command: asks, toast: (text: string) => void toasts.push(text), get store() { return on.store; } },
  },
  "panels/plugins/main.js", "panels/plugins/model.js",
);

/** Some of what is seen, changed: a view keeps what isn't named, but `plugins` is all there are. `undefined` takes a view away. */
export function show(views: { [view: string]: any }) {
  const now = Object.entries(views).map(([name, value]) => [name, value === undefined ? null : name === "plugins" ? value : { ...has[name], ...value }]);
  Object.assign(has, Object.fromEntries(now));
  core.show(Object.fromEntries(now));
}
/** All that is under way: what was sent, its answer, and the draws of it. */
export async function settle() {
  for (let i = 0; i < 2; i++) (await turns(), await on.settle());
  await turns();
}
/** The page is there, closed, over what is seen at first. */
export async function start(views: { [view: string]: any } = {}) {
  begin();
  [sent, toasts, moved, own.review] = [[], [], 0, { end: "done" }];
  has = Object.fromEntries(Object.entries({ ...SEEN, ...views }).filter(([, value]) => value !== undefined).map(([name, value]) => [name, name === "plugins" ? value : { ...SEEN[name as keyof typeof SEEN], ...value }]));
  on = await standIn({ views: has as Views });
  ({ core, link } = on);
  core.on("atlas.overview", () => ({ proposals: 0, drafts: 0, plugins_waiting: 0, jobs_unread: 0, memory_indexing: false, memory_texts: 0, memory_bytes: 0, asks_again: false, plugins_folder: FOLDER }));
  for (const type of ["plugin.list", "plugin.check", "plugin.reload"] as const) core.on(type, () => ({ plugins: [], enabled: true, paused: false }));
  core.on("plugin.disable", () => ({ warnings: [] }));
  core.on("plugin.revert", ({ plugin }) => ({ plugin, package: HASH("p"), state: "disabled", went_back: true }));
  core.on("plugin.open", () => ({ opened: "action" }));
  core.on("shell.open", ({ session }) => ({ tab: "tab_41", session }));
  core.on("workspace.open", () => ({ session: "ses_8" }));
  core.on("view.left_tab", ({ tab }) => (show({ desk: { left_tab: tab } }), {}));
  runsNow({ id: "git", hash: GIT.approved! });
  mount(Mods);
  await settle();
}
/** And opened by a panel, unless the left column has it open. */
export async function open(views: { [view: string]: any } = {}) {
  await start(views);
  if (views.desk?.left_tab !== "plugins") setUi({ plugins_open: true });
  await settle();
}
export const of = (type: string) => sent.filter((one) => one.type === type);
/** What the page asks for by itself isn't here. */
export const changes = () => sent.filter(({ type }) => !["plugin.list", "atlas.overview"].includes(type));
export const confirm = () => last(named("ConfirmModal")[0], "on_confirm")({});
