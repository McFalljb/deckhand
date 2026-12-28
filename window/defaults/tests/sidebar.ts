// The sidebar and the status bar, against the shipped store and a `deckhand-ui` that writes
// down what it is told. What the real runtime refuses is refused here too: a method a component does not
// have, a handler that answers with a promise, a command or an argument the core does not know, an action
// there is none of.

import type { Views } from "../../../schema/v2/protocol.gen.js";
import { readFileSync, readdirSync } from "node:fs";
import { all, Background, COMPONENTS, type Drawn, last, load, made, ROOT, STATES } from "./load";
import { standIn } from "./core";
import { SEEN, TREE, checkout, conversation, project, session } from "./modals_core";
export { LATER, refuse } from "./core";
export { SEEN, TREE, checkout, project, session, agent, tab, BOX, MINI, at } from "./modals_core";

let rig = await standIn();
export let { core, store } = rig;
export const LANE = ["sidebar", "status_bar"];
export const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
export const UI = read("types/deckhand-ui.d.ts");
export const API = read("types/deckhand.d.ts");

/** What the types say a component does not have. The last three they allow, and the runtime does not. */
export const REFUSED = new Map([...UI.matchAll(/export type (\w+)Element = [^\n]*\{\n([\s\S]*?)\n  \};?/g)].map(([, name, body]) => [name, new Set([...body.matchAll(/^    (\w+)\(unavailable: never\)/gm)].map(([, method]) => method))]));
export const NOWHERE = ["id", "group", "group_hover"];

export const COMMANDS = new Set([...read("../../schema/v2/protocol.gen.ts").matchAll(/^  "([\w.]+)": \{ arguments:/gm)].map(([, type]) => type));
export const ACTIONS = new Set([...API.slice(API.indexOf("export type ActionId ="), API.indexOf("export interface Commands {")).matchAll(/^    \| "([\w.]+)"/gm)].map(([, id]) => id));

/** The library's icons that are in the window: another one draws nothing. assets.rs of deckhand-shell compares this list with the library. */
export const LIBRARY = new Set(read("tests/library-icons.txt").split("\n"));
export const OWN = new Set(readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", "")));

// ---- the runtime ----

/** A handler as the runtime calls it: it takes no more than a plain value for an answer, and a promise is an error. */
export const guarded = (name: string, handler: any) => (...given: any[]) => {
  const answer = handler(...given);
  if (answer != null && !["boolean", "number", "string"].includes(typeof answer)) throw new TypeError(`${name}: component callbacks may only return null, boolean, finite number, or string`);
  return answer;
};

export function element(component: string, args: any[]): any {
  const drawn: Drawn = { component, args, calls: [] };
  const self: any = new Proxy({}, {
    get: (_, name) => {
      if (name === "drawn") return drawn;
      if (NOWHERE.includes(String(name)) || REFUSED.get(component)?.has(String(name))) throw new TypeError(`${component} has no ${String(name)}`);
      return (...given: any[]) => {
        drawn.calls.push({ name: String(name), args: String(name).startsWith("on_") ? given.map((one) => (typeof one === "function" ? guarded(`${component}.${String(name)}`, one) : one)) : given });
        if (name === "when" && given[0]) given[1](self);
        return self;
      };
    },
  });
  return self;
}

export function state(kind: string, args: any[]) {
  const heard: [string, (event: any, cx: any) => void][] = [];
  const tell = (event: string) => heard.forEach(([own, handler]) => own === event && handler({}, cx));
  const self = {
    kind, args, shown: false, dirty: false, asks: false, released: false, focused: false, options: [] as { id: string; label: string; section: string; disabled?: boolean }[],
    current: (kind === "SelectState" ? args[2] : args[1]) ?? "",
    value: () => self.current,
    set_value(value: string) {
      if (self.released) throw new Error("a released state was changed");
      self.current = value;
      if (kind === "InputState") tell("change");
    },
    on: (event: string, handler: (event: any, cx: any) => void) => heard.push([event, guarded(`${kind}.on(${event})`, handler)]) > 0,
    submit: () => tell("submit"),
    set_options: (options: any[]) => void (self.options = options),
    set_items(items: any[]) {
      const ids = items.map((item) => item.id);
      if (new Set(ids).size < ids.length || items.some((item) => !item.label || !item.section)) throw new Error(`not a menu: ${JSON.stringify(items)}`);
      self.options = items;
    },
    focus: () => void (self.focused = true),
    release: () => void (self.released = true),
    open: () => void (self.shown || Object.assign(self, { shown: true, dirty: false })),
    /** With a draft it asks first, and stays. */
    close: () => void (self.dirty ? (self.asks = self.shown) : (self.shown = false)),
    /** This one alone, whatever it holds. */
    dismiss: () => void Object.assign(self, { shown: false, dirty: false, asks: false }),
    commit: () => self.shown && !Object.assign(self, { shown: false, dirty: false, asks: false }).shown,
    is_open: () => self.shown,
    set_dirty: (dirty: boolean) => void (self.shown && (self.dirty = dirty)),
  };
  return self;
}

/** What the Mac's folder chooser is answered with: a folder, `null` for none, or why it did not open. */
export let chosen: string | null | Error = null;
export const pickFolder = async () => {
  if (chosen instanceof Error) throw chosen;
  return chosen;
};
export let sent: any[] = [];
export let ran: string[] = [];
export let toasts: string[] = [];
export let tasks: Promise<unknown>[] = [];
export const cx: any = {
  theme: () => ({ colors: { primary: "primary", surface: "surface" } }),
  notify() {},
  stop_propagation() {},
  sleep: async () => {},
  // a task of the runtime's, which is no answer of a handler either
  spawn: (body: (cx: any) => Promise<unknown>) => ({ task: tasks.push(body(cx)) }),
};
export const settled = async () => {
  for (let i = 0; i < 4; i++) await rig.settle();
};
export let changes = 0;
export const setUi = (partial: any) => store.setState((now) => ({ ui: Object.fromEntries(Object.entries({ ...now.ui, ...partial }).filter(([, value]) => value != null)) }));

export const DECKHAND = {
  ACTIONS: [],
  get store() { return store; },
  setUi,
  pickFolder,
  toast: (text: string) => void toasts.push(text),
  get command() { return asks; },
  run(id: string) {
    if (!ACTIONS.has(id)) throw new Error(`no action ${id}`);
    ran.push(id);
  },
  watch(select: any, same: any = Object.is) {
    const one = { value: select(store.getState()) };
    store.subscribeWithSelector(select, (value) => { changes++; one.value = value; }, same);
    return one;
  },
};
const asks = (request: object) => (sent.push(request), rig.deckhand.command(request));

export const [{ default: Sidebar }, { default: StatusBar, CORE }, { default: UpdateBar }, model] = await load(
  { "gpui-kit": { Background, View: class {}, div: () => element("div", []) }, "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) }, deckhand: DECKHAND },
  "panels/sidebar/main.js", "panels/status_bar/main.js", "panels/update_bar/main.js", "panels/sidebar/model.js",
);

// ---- looking at a panel ----

export let panel: any;
export function show(Panel: any) {
  changes = 0;
  panel = new Panel();
  panel.init(undefined, cx);
  return panel;
}

export const draw = () => all(panel.render(cx));
export const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
export const button = (id: string) => draw().find((one) => /Button$/.test(one.component) && one.args[0] === id)!;
export const press = (id: string) => last(button(id), "on_click")({}, cx);
export const rows = () => named("Row").filter((row) => last(row, "on_click")).map((row) => last(row, "label"));
export const click = (label: string | RegExp) => {
  const row = named("Row").find((one) => last(one, "on_click") && (typeof label === "string" ? last(one, "label") === label : label.test(last(one, "label"))));
  if (!row) throw new Error(`no row ${label} in ${rows()}`);
  return last(row, "on_click")({}, cx);
};
export const texts = () => named("Text").map((one) => one.args[0]);
export const pills = () => named("StatusPill").map((one) => one.args);
export const lastSent = () => sent.at(-1);
/** The menu on screen: each entry's id, and what a click on one does. It closes first, as the runtime has it. */
export const menu = () => (panel.menu.is_open() ? panel.menu.options : []);
export const choose = (id: string) => {
  const item = menu().find((one: any) => one.id === id);
  if (!item || item.disabled) throw new Error(`cannot choose ${id} of ${menu().map((one: any) => one.id)}`);
  panel.menu.shown = false;
  return last(named("CommandPalette", panel.menu)[0], "on_run")(id, cx);
};
export const pick = (button: string, id: string) => (press(button), choose(id));
/** The one dialog that is open, and its primary button. */
export const dialog = () => named("FormModal").find((one) => one.args[0].is_open())!;
export const submit = () => last(dialog(), "on_submit")(cx);

// ---- the core's views ----

export const CAN = ["agent.start", "agent.resume", "agent.restart", "agent.send", "conversation.info", "conversation.rename", "conversation.resume_copy", "session.focus", "session.open", "session.pin", "session.hide", "session.mark_unread", "session.mark_all_read", "session.close", "project.select", "project.add", "project.rename", "project.rescan", "project.forget_missing", "workspace.open", "workspace.forget", "file_tree.set_root", "file.copy_path", "file.reveal_outside", "machine.open_page", "machine.connect", "machine.repair", "machine.rename", "machine.remove", "machine.update", "view.left_tab", "view.fold", "view.expand_row", "view.focus", "view.sidebar", "view.filter", "view.sort", "worktree.list", "worktree.session", "worktree.remove"];
export const FILTER = { text: "", running: false, waiting: false, pinned: false, show_hidden: false };
export const CHECKOUTS = [checkout("/me/deckhand", "main", { changed: 3, ahead: 2, behind: 1 }), checkout("/me/wt/x", "feat/x", { merged: true })];
export const defaults = () => ({
  ...SEEN, actions: { can: CAN },
  workspaces: { ...SEEN.workspaces, machines: [], order: [], docks: [{ dock: "dock_1", name: "Checkout", project: "prj_3", resources: [], created: 1 }] },
  projects: { prj_1: project("prj_1", "deckhand"), prj_2: project("prj_2", "website"), prj_3: project("prj_3", "checkout", { dock: "dock_1" }) },
  sessions: {
    ses_1: session(1, "Session 1", { mark: "working", folder: "/me/deckhand", conversation: "conv_11", on_disk: true }),
    ses_2: session(2, "Fix login", { project: "prj_2", mark: "waiting", conversation: "conv_12" }),
    ses_3: session(3, "Payments", { project: "prj_3", pinned: 0, unseen: true }),
    ses_4: session(4, "What is Odin", { project: undefined }), ses_9: SEEN.sessions.ses_9,
  },
  history: { conv_1: conversation(1, "Old work", { project: "prj_1" }), conv_2: conversation(2, "Lost", { project: "prj_2", gone: true }), conv_3: conversation(3, "A question") },
  atlas: { ...SEEN.atlas, agent: "agt_90" }, file_tree: { ...TREE, checkouts: CHECKOUTS },
});
export const update = async (views: object) => { core.show(views); await settled(); };
export const navigate = (patch: object) => update({ navigation: { ...SEEN.navigation, ...patch } });
export const folder = (path: string | null) => { chosen = path; };
export const facts = (conversation: string) => ({ conversation, title: `Info of ${conversation}`, folder: "/me/deckhand", harness: "pi", text: "The facts", file: "/me/history" });
export async function begin(views: object = defaults()) {
  [sent, ran, toasts, tasks, chosen] = [[], [], [], [], null];
  rig = await standIn({ views: views as Views });
  ({ core, store } = rig);
  core.on("worktree.list", ({ path }) => ({ root: path!, worktrees: [], loading: false, branches: [] }));
  core.on("project.select", ({ project }) => (core.show({ desk: { ...store.getState().views.desk!, project } }), {}));
  core.on("project.add", () => ({ project: "prj_8" }));
  core.on("conversation.info", ({ conversation }) => facts(conversation));
  core.on("view.left_tab", ({ tab }) => (core.show({ desk: { ...store.getState().views.desk!, left_tab: tab } }), {}));
  core.on("workspace.open", () => ({ session: "ses_8" }));
  core.on("session.open", () => ({ session: "ses_8" }));
  core.on("session.mark_all_read", () => ({ count: 1 }));
  core.on("worktree.session", () => ({ session: "ses_8" }));
  core.on("agent.start", () => ({ session: "ses_8", tab: "tab_80", agent: "agt_80" }));
  core.on("agent.restart", () => ({ now: [], once_idle: [], cant: [] }));
  core.on("file.copy_path", ({ path }) => ({ text: path }));
  show(Sidebar);
}

export const FILES = LANE.flatMap((name) => readdirSync(`${ROOT}panels/${name}`).filter((file) => file.endsWith(".js")).map((file) => `panels/${name}/${file}`));

/** What can be pressed in the list of sessions, without the places under it. */
export const listed = () => all({ drawn: named("ScrollArea", "sessions")[0] }).filter((one) => one.component === "Row" && last(one, "on_click")).map((row) => last(row, "label"));
export const PROJECTS = ["Checkout", "deckhand", "website"];
export const projects = () => rows().filter((label) => [...PROJECTS, "secret"].includes(label));
