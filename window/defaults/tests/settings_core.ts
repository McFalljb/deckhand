// Settings on the test core that all panels have (core.ts: Deckhand's own engine): what the core shows at first, and what a
// test presses. What isn't the core's goes nowhere: `old` has what the window itself was asked for.
//
//   await start({ desk: … });  await open("web");  core.on("web.set_access", () => refuse("busy"));  await flip("web_access", true);
//
// Not a test file itself.

import { readFileSync } from "node:fs";
import type { Views } from "../../../schema/v2/protocol.gen.js";
import { standIn } from "./core";
import { all, Background, COMPONENTS, type Drawn, last, load, made, STATES } from "./load";
import { cx, element, failed, fresh, state } from "./settings_ui";
export { LATER, refuse } from "./core";
export * from "./settings_ui";

const mark = { mark: "quiet", unseen: false, missing: false, hidden: false } as const;
const notice = { bell: true, system: "background", sound: "none" } as const;
/** What there is to see at first: two projects of this Mac's, one of another's, and a session in the first. */
export const SEEN = {
  actions: { can: [...readFileSync(new URL("../../../schema/v2/protocol.gen.ts", import.meta.url), "utf8").matchAll(/^  "([\w.]+)": \{ arguments:/gm)].map(([, name]) => name) },
  projects: {
    prj_1: { project: "prj_1", name: "One", folder: "/code/one", repository: true, temporary: false, ...mark },
    prj_2: { project: "prj_2", name: "Two", folder: "/code/two", repository: true, temporary: false, ...mark },
    "prj_3@00000000000000a2": { project: "prj_3@00000000000000a2", name: "Far", folder: "/far", repository: true, temporary: false, ...mark },
  },
  sessions: { ses_1: { session: "ses_1", title: "Fix the build", placement: "host", tabs: [], created: 1, unsent_comments: 0, project: "prj_1", ...mark } },
  desk: { atlas_open: false, left_tab: "sessions", project: "prj_1", session: "ses_1" },
  navigation: { left_open: true, right_open: true, left_width: 280, right_width: 320, drawer_width: 400, drawer_pinned: false, sidebar: "projects", folded: [], sort: {} },
  settings: {
    settings: [
      { name: "theme", value: "standard" }, { name: "appearance", value: "dark" }, { name: "text_size", value: "default" }, { name: "terminal_text_size", value: 14 }, { name: "reduce_motion", value: false }, { name: "dim_panes", value: true },
      { name: "keep_sessions", value: true }, { name: "tidy_projects", value: false }, { name: "atlas_notifications", value: true }, { name: "stall_minutes", value: 10 }, { name: "close_confirm", value: { kind: "shell", rule: "auto" } },
      { name: "notifications", value: { finished: notice, waiting: notice, errors: notice, jobs: notice, dock_badge: true } },
    ],
    policy: { level: "balanced", names: {}, within: [], unread: [] },
    accounts: [], choices: [{ harness: "claude", skips_permissions: true }], folders: [],
    extensions: ["guardrails", "shell", "agents", "model-rules", "action-items"].map((extension) => ({ harness: "pi", extension, on: true })),
    usage_sources: [{ harness: "claude", status_line: true, background: false }],
    web: { on: true, listening: true, browsers: [], listen: { address: "127.0.0.1:7433" } },
    reachable: false, machines_on: true, memory_on: true, memory_days: 90, memory_links: [], plugins_on: true, plugins_paused: false, plugins_hide_rows: false, remote_panels: [], setup_done: true,
  },
  status: { version: "2.0.0", holder: "connected", update: { state: "up_to_date", checks: true, later: false, signed: true }, offers: [] },
  jobs: { jobs: [], broken: [], paused: false, unread: 0, limits: { run_usd: 5, day_usd: 20 } },
  atlas: { name: "Atlas", open: false, mark: "quiet", unread: 0, proposals: [], memory_indexing: false },
} satisfies Views;

type Rig = Awaited<ReturnType<typeof standIn>>;
let rig: Rig = await standIn(); // (the first takes a second to start, which is no test's)
export let core: Rig["core"];
export let store: Rig["store"];
export let view: any;
export let ran: string[] = [];
export let toasts: any[][] = [];
/** What was put on the clipboard as a secret. (`copied` is what was put there in the open.) */
export let secrets: string[] = [];
/** What was sent, in order; and what the window itself was asked for. */
export let sent: any[] = [];
export let old: any[] = [];
/** The subset of trust.rs's WINDOWS_OWN used by Settings. Until the native review prompt lands,
 * host.rs answers with Unsupported, not approval. */
export const WINDOW_ANSWERS = {
  choose_ui: { end: "ok", reply: {} },
  set_editor: { end: "not_run", why: "not_allowed" },
  review_remote_panel: { end: "refused", refusal: { code: "unsupported", message: "This part of Deckhand can't talk to the new background core yet" } },
};
/** What the window itself answers: to a command that is its own, to who asks for a folder, and how fast it draws. */
export const own: { answers: Record<string, any>; folder: string | null; perf: any; measured: number } = { answers: {}, folder: null, perf: undefined, measured: 0 };
/** How often a change drew it again. */
export let redrawn = 0;

export const setUi = (partial: object) => rig.store.setState((now) => ({ ui: { ...now.ui, ...partial } }));
const asks = (request: any) => {
  if (Object.hasOwn(WINDOW_ANSWERS, request.type)) return old.push(request), Promise.resolve(own.answers[request.type] ?? WINDOW_ANSWERS[request.type]);
  sent.push(request);
  return rig.deckhand.command(request);
};
// (loaded once: which core it is on is looked up at each use)
const deckhand = {
  setUi,
  get store() { return rig.store; },
  get command() { return asks; },
  watch(select: any, equality: any = Object.is) {
    rig.store.subscribeWithSelector(select, () => void redrawn++, equality);
    return rig.deckhand.watch(select, equality);
  },
  run: (id: string) => void ran.push(id),
  toast: (...said: any[]) => void toasts.push(said),
  perfSnapshot: () => (own.measured++, own.perf),
  pickFolder: async () => own.folder,
  copySecret: (text: string) => void secrets.push(text),
  Surface: { new: (...args: any[]) => element("Surface", args) },
};
export const [{ default: Settings }, model, { SWITCHES, control, setting }, { SHORTCUTS, EDITOR_KEYS }, { WIDTHS }, { openFile }, { presetOf }] = await load(
  { "gpui-kit": { Background, View: class {}, div: () => element("div", []) }, "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) }, deckhand },
  "panels/settings/main.js", "panels/settings/model.js", "panels/settings/switches.js", "panels/settings/shortcuts.js", "panels/modals/chrome.js", "panels/settings/files.js", "panels/settings/safety.js",
);

/** Some of what is seen, changed; a field with `undefined` is gone. */
export const show = (views: { [view: string]: any }) => core.show(Object.fromEntries(Object.entries(views).map(([name, value]) => [name, value && (shown[name] = { ...shown[name], ...value })])) as Views);
let shown: { [view: string]: any } = {};
/** This window's focus is put somewhere: `settings:web_pair`. */
export const focus = (widget: string) => show({ navigation: { focus: widget || undefined } });

/** All that was started comes to its end, and what comes of it is drawn. */
export async function settle() {
  await rig.settle();
  for (let turn = 0; turn < 3; turn++) await new Promise((done) => setImmediate(done));
  await rig.settle();
  if (failed.length > 0) throw failed.shift();
  view.render(cx);
}
export async function start(views: { [view: string]: any } = {}, ui: object = {}) {
  fresh();
  Object.assign(own, { answers: {}, folder: null, perf: undefined, measured: 0 });
  [ran, toasts, secrets, sent, old, redrawn, shown] = [[], [], [], [], [], 0, { ...SEEN, ...views }];
  rig = await standIn({ views: Object.fromEntries(Object.entries(shown).filter(([, view]) => view !== undefined)) as Views });
  ({ core, store } = rig);
  core.on("view.focus", ({ widget }) => (shown.navigation && focus(widget), {}));
  core.on("agent.configure", () => ({ change: "chg_1" }));
  core.on("agent.rule.list", () => ({ rules: [] })); // (read when it opens, to say how many wait)
  core.on("grant.list", () => ({ grants: [], groups: [] })); // (these two: when Safety opens)
  core.on("ledger.list", () => ({ changes: [] }));
  core.on("library.tools", () => ({ tools: [], managed_only: { everywhere: false, here: "inherit", on: false } }));
  core.on("library.instructions", () => ({ files: [], native: [] }));
  core.on("library.adoptions", () => ({ backups: [] }));
  core.on("agent.profile.list", () => ({ profiles: [], native: [], templates: [] }));
  setUi(ui);
  view = new Settings();
  view.init(undefined, cx);
  await settle();
}
/** Opens it at a page, and its part by name: `web/Machines`. */
export async function open(place = "") {
  const [page, part] = place.split("/");
  setUi({ settings_open: true });
  if (page) view.show(page, cx);
  if (part) view.turn(cx, page === "harnesses" ? { harness: part } : { tab: model.TABS[page].indexOf(part) });
  await settle();
  [sent, toasts] = [[], []];
}

// ---- what is on screen ----

export const draw = (): Drawn[] => all(view.render(cx));
export const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
export const focuses = () => sent.filter(({ type }) => type === "view.focus").map(({ widget }) => widget);
export const changes = () => sent.filter(({ type }) => type !== "view.focus");
export const shell = () => named("FormModal", view.shell);
export const escape = async () => (view.shell.close(), await settle());
export async function press(id: string) {
  const [button] = [...named("Button", id), ...named("IconButton", id)];
  if (!button || last(button, "disabled")) throw new Error(`there is no button ${id} to press`);
  last(button, "on_click")({}, cx);
  await settle();
}
/** Switches a setting on or off, wherever its page has it. */
export async function flip(id: string, on: boolean) {
  last(all(control(view, id))[0], "on_change")(on, cx);
  await settle();
}
export const field = (key: string) => view.form.fields.find((one: { key: string }) => one.key === key).state;
export async function fill(values: Record<string, string>) {
  for (const [key, value] of Object.entries(values)) field(key).set_value(value);
  last(named("FormModal", view.dialog)[0], "on_submit")(cx);
  await settle();
}
/** Answers a question with yes. */
export async function sure() {
  if (!view.sure.is_open()) throw new Error("nothing is asked");
  view.sure.commit();
  last(named("ConfirmModal")[0], "on_confirm")(cx);
  await settle();
}
