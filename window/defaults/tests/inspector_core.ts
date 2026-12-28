// The inspector on the test core that all panels have (core.ts: Deckhand's own engine): what the core shows at first, and
// what a test presses.
//
//   await start({ tabs: … });   core.on("action_item.answer", () => refuse("stale"));   await press("answer-…");
//
// Not a test file itself.

import type { Views } from "../../../schema/v2/protocol.gen.js";
import { standIn } from "./core";
import { all, Background, COMPONENTS, type Drawn, last, load, made, STATES } from "./load";
import { cx as ui, element, failed, fresh, state } from "./settings_ui";
export { LATER, refuse } from "./core";
export { copied, timers } from "./settings_ui";

const row = { mark: "quiet", unseen: false, placement: "host" };
export const tab = (id: string, shows: object, more: object = {}) => ({ [id]: { tab: id, session: "ses_1", title: id, preview: false, pinned: false, shows, ...row, ...more } });
export const agent = (id: string, more: object = {}) => ({ [id]: { agent: id, run: 1, harness: "claude", role: "tab_agent", activity: { state: "idle" }, placement: "host", confinement: "none", ...more } });
export const session = (id: string, tabs: string[], more: object = {}) => ({ [id]: { session: id, title: "Fix the parser", missing: false, hidden: false, tabs, created: 1, unsent_comments: 0, project: "prj_1", active: tabs[0], ...row, ...more } });
export const project = (id: string, more: object = {}) => ({ [id]: { project: id, name: "App", folder: "/code/app", repository: true, temporary: false, missing: false, hidden: false, mark: "quiet", unseen: false, ...more } });
export const machine = (id: string, more: object = {}) => ({ machine: id, name: "Studio", state: "online", os: "macos", arch: "aarch64", ...more });
export const workspaces = (more: object = {}) => ({ here: machine("00000000000000a1", { state: "here" }), machines: [], order: [], recent: [], docks: [], recipes: [], ...more });
export const tools = (more: object = {}) => ({ place: { default: true }, harnesses: [{ harness: "claude", name: "Claude Code", installed: true, can: {}, isolation: "no", terminals: true }], tools: [], managed_only: { everywhere: false, here: "inherit", on: false }, instruction_files: [], templates: [], links: [], ...more });
export const CAN = ["action_item.answer", "agent.stop", "conversation.resume_copy", "panel.action", "tab.focus"];

/** What there is to see at first: a session with one agent, that has nothing to say. */
export const SEEN: { [view: string]: any } = {
  desk: { atlas_open: false, left_tab: "sessions", project: "prj_1", session: "ses_1", tab: "tab_1" },
  sessions: session("ses_1", ["tab_1"]),
  tabs: tab("tab_1", { kind: "agent", agent: "agt_1" }),
  agents: agent("agt_1"),
  projects: project("prj_1"),
  workspaces: workspaces(),
  plugins: {},
  docs: {},
  tools: tools(),
  actions: { can: CAN },
};

type Rig = Awaited<ReturnType<typeof standIn>>;
let rig: Rig = await standIn(); // (the first takes a second to start, which is no test's)
export let core: Rig["core"];
export let store: Rig["store"];
export let view: any;
/** What was sent, in order; what the window was asked to do; and what was said. */
export let sent: any[] = [];
export let ran: string[] = [];
export let toasts: string[] = [];
/** How often a change drew it again. */
export let redrawn = 0;

export const cx: any = { ...ui, theme: () => ({ colors: { border: "border", primary: "primary", surface: "surface" } }) };
export const setUi = (partial: object) => rig.store.setState((now) => ({ ui: { ...now.ui, ...partial } }));
const asks = (request: any) => (sent.push(request), rig.deckhand.command(request));
// (loaded once: which core it is on is looked up at each use)
const deckhand = {
  setUi,
  get command() { return asks; },
  watch(select: any, equality: any = Object.is) {
    rig.store.subscribeWithSelector(select, () => void redrawn++, equality);
    return rig.deckhand.watch(select, equality);
  },
  run: (id: string) => void ran.push(id),
  toast: (said: string) => void toasts.push(said),
  ModSlot: { new: (...args: any[]) => element("ModSlot", args) },
};
export const [{ default: Inspector }, model] = await load(
  { "gpui-kit": { Background, View: class {}, div: () => element("div", []) }, "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) }, deckhand },
  "panels/inspector/main.js", "panels/inspector/model.js",
);

/** These views are like this now; the others stay. */
export async function show(views: { [view: string]: any }) {
  core.show(views as any);
  await settle();
}
/** All that was started comes to its end, and what comes of it is drawn. */
export async function settle() {
  await rig.settle();
  for (let turn = 0; turn < 3; turn++) await new Promise((done) => setImmediate(done));
  await rig.settle();
  if (failed.length > 0) throw failed.shift();
  view.render(cx);
}
/** `undefined`: a view that isn't read yet. */
export async function start(views: { [view: string]: any } = {}, ui: object = {}) {
  fresh();
  [sent, ran, toasts] = [[], [], []];
  rig = await standIn({ views: Object.fromEntries(Object.entries({ ...SEEN, ...views }).filter(([, view]) => view !== undefined)) as Views });
  ({ core, store } = rig);
  setUi(ui);
  view = new Inspector();
  view.init(undefined, cx);
  await settle();
  redrawn = 0;
}

// ---- what is on screen ----

export const draw = (): Drawn[] => all(view.render(cx));
export const named = (component: string) => draw().filter((one) => one.component === component);
/** Everything that is said: texts, titles, labels, pills. */
export const said = () => draw().flatMap((one) => [...one.args, ...one.calls.flatMap((call) => call.args)]).filter((value) => typeof value === "string");
const controlId = (one: Drawn) => one.component === "Row" ? last(one, "id") : ["Button", "IconButton", "Checkbox"].includes(one.component) ? one.args[0] : undefined;
export const ids = (): string[] => draw().map(controlId).filter(Boolean);
export const control = (id: string) => draw().find((one) => controlId(one) === id);
export const isOff = (id: string) => last(control(id), "disabled") ?? false;
/** As the window calls a handler: a promise from one is refused. */
export async function does(handler: any, ...args: any[]) {
  if (handler(...args, cx) instanceof Promise) throw new Error("a handler answers a promise");
  await settle();
}
/** Presses a control that can be pressed, and gives what that sent. */
export async function press(id: string) {
  if (!control(id)) throw new Error(`no control ${id} among ${ids().join(", ")}`);
  if (isOff(id)) throw new Error(`${id} can't be pressed`);
  sent = [];
  await does(last(control(id), "on_click"), {});
  return sent;
}
export const tick = (id: string, on: boolean) => does(last(control(id), "on_change"), on);
/** Presses the row that is called `label`: of several the last, which is that of a dialog. */
export const pick = (label: string) => does(last(draw().findLast((one) => one.component === "Row" && last(one, "label") === label), "on_click"), {});
/** Writes into the field that `id` opens, and sends it. */
export async function write(id: string, text: string) {
  await press(id);
  view.field.set_value(text);
  sent = [];
  view.field.fire("submit");
  await settle();
  return sent;
}
