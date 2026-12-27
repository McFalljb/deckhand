// Atlas's pages on the test core that all panels have (core.ts: Deckhand's own engine): what the core shows at first, what it
// does as it is told to go somewhere, and what a test presses. What there is to see of the memory is memory.test.ts' own.
//
//   await open("log");   core.on("ledger.undo", () => refuse("busy"));   await press("log-undo");   expect(take()).toEqual([…]);
//
// Not a test file itself.

import type { Views } from "../../../schema/v2/protocol.gen.js";
import { refuse, standIn } from "./core";
import { all, COMPONENTS, type Drawn, last, load, made, STATES } from "./load";
import { cx as ui, element, failed, fresh, state } from "./settings_ui";
export { LATER, refuse } from "./core";

export const NOW = 1766200000000;
const quiet = { mark: "quiet", unseen: false, missing: false, hidden: false };
const session = (id: string, tabs: string[], more: object = {}) => ({ [id]: { session: id, title: id, placement: "host", tabs, active: tabs[0], created: 1, unsent_comments: 0, ...quiet, ...more } });
const tab = (id: string, title: string, shows: object) => ({ [id]: { tab: id, session: "ses_9", title, mark: "quiet", unseen: false, placement: "host", preview: false, pinned: true, shows } });
const project = (id: string, name: string) => ({ [id]: { project: id, name, folder: `/code/${name}`, repository: true, temporary: false, ...quiet } });
export const agent = (id: string, more: object = {}) => ({ [id]: { agent: id, run: 1, harness: "pi", role: "tab_agent", activity: { state: "idle" }, placement: "host", confinement: "none", ...more } });
export const proposal = (id: string, summary: string, more: object = {}) => ({ proposal: id, kind: "customization", summary, at: NOW, scope: { all: true }, ...more });
export const skill = (name: string, more: object = {}) => ({ skill: name, description: "", version: 1, status: "active", origin: "user", by_agent: true, locked: false, pinned: false, uses: 0, atlas_may_change: true, scope: { all: true }, files: { count: 0, bytes: 0, trusted: true, changed: false }, ...more });
export const mod = (id: string, state: string, more: object = {}) => ({ [id]: { about: { plugin: id, name: id, version: "1", state, package: "ab".repeat(32), capabilities: [], errors: 0, ...more }, shown: { bars: [], styles: [], actions: [] }, data: {} } });
export const HASH = "cd".repeat(32);

/** What there is to see at first: a session of the project "deckhand", and Atlas with its chat and its pages' tabs behind it. */
export const SEEN = {
  desk: { atlas_open: false, left_tab: "sessions", project: "prj_1", session: "ses_1" },
  navigation: { left_open: true, right_open: false, left_width: 280, right_width: 320, drawer_width: 400, drawer_pinned: false, sidebar: "projects", folded: [], sort: {} },
  sessions: { ...session("ses_1", [], { project: "prj_1" }), ...session("ses_2", [], { project: "prj_2" }), ...session("ses_9", ["tab_90", "tab_91", "tab_92", "tab_93", "tab_99"]) },
  tabs: { ...tab("tab_90", "Atlas", { kind: "agent", agent: "agt_9" }), ...tab("tab_91", "Inbox", { kind: "atlas", page: "inbox" }), ...tab("tab_92", "Memory", { kind: "atlas", page: "memory" }), ...tab("tab_93", "Activity & Audit", { kind: "atlas", page: "log" }), ...tab("tab_99", "zsh", { kind: "shell", state: "running" }) },
  projects: { ...project("prj_1", "deckhand"), ...project("prj_2", "website") },
  agents: { ...agent("agt_9", { role: "atlas" }), ...agent("agt_1", { title: "Fix the sidebar" }) },
  atlas: {
    name: "Atlas", open: false, mark: "quiet", unread: 1, memory_indexing: false, agent: "agt_9", session: "ses_9", tab: "tab_90", model: "opus", last_change: "chg_12", notes_problem: "Two copies of the notes",
    proposals: [proposal("prop_1", "Run the linter", { agent: "agt_1", scope: { projects: ["prj_2"], harnesses: ["claude"] }, target: "AGENTS.md", preview: "+ lint", why: "You asked", command: "library.instructions_set", sessions: 3, similar_to: "prop_2" }), proposal("prop_2", "Use tabs", { conflict: "It says to use spaces now." })],
  },
  attention: { rows: [], proposals: 6, mail: 0 },
  library: {
    skills: [skill("notes", { status: "draft", version: 2, description: "Writes notes" }), skill("bench", { version: 4, path: "/me/skills/bench/SKILL.md", files: { count: 2, bytes: 90, trusted: false, changed: true, hash: HASH } }), skill("old", { status: "archived", files: { count: 1, bytes: 1, trusted: false, changed: false } })],
    profiles: [], native: [], refreshing: false,
  },
  plugins: { ...mod("tidy", "waiting_for_review", { name: "Tidy", asks_for: ["exec"] }), ...mod("off", "disabled") },
  tools: { place: { default: true }, harnesses: [{ harness: "claude", name: "Claude Code", installed: true, can: {}, isolation: "no", terminals: true }], tools: [], managed_only: { everywhere: false, here: "inherit", on: false }, instruction_files: [], templates: [], links: [] },
  settings: {
    settings: [], policy: { level: "balanced", names: {}, within: [], unread: [] }, accounts: [], choices: [], folders: [], extensions: [], usage_sources: [], web: { on: false, listening: false, browsers: [], listen: { address: "127.0.0.1:7433" } },
    reachable: false, machines_on: true, memory_on: true, memory_days: 90, memory_links: [], plugins_on: true, plugins_paused: false, plugins_hide_rows: false, remote_panels: [], setup_done: true,
  },
};
export const RULES = [{ rule: "rule_1", harness: "claude", row: "install", pending: true, status: [], by: { kind: "script" }, min_version: "1.2" }, { rule: "rule_2", harness: "claude", row: "plugin", pending: false, status: [], by: { kind: "user_here" } }];
export const change = (n: number, more: object = {}) => ({ change: `chg_${n}`, kind: "memory", action: "add", state: "active", path: "memory", at: NOW - (12 - n) * 9_000_000, undoable: true, ...more });
export const CHANGES = [change(12, { kind: "prompt", action: "edit", path: "AGENTS.md", summary: "Added the lint rule", by: { kind: "agent", agent: "agt_9", role: "atlas" } }), change(11, { summary: "Small commits", by: { kind: "user_here" }, undoable: false }), change(10, { kind: "grant", action: "give", path: "claude", state: "reverted", undoable: false })];
export const BACKUPS = [{ backup: "adopt_1", name: "bench", kind: "skill", at: NOW - 90_000_000, archived: true, harness: "claude", source: "/me/.claude/skills/bench", to: "/me/skills/bench" }];
export const REJECTED = [{ rejection: "rej_1", target: "AGENTS.md", summary: "Use spaces", at: NOW, reason: "No" }];

type Seen = Record<string, any>;
type Rig = Awaited<ReturnType<typeof standIn>>;
let rig: Rig = await standIn(); // (the first takes a second to start, which is no test's)
export let core: Rig["core"];
export let store: Rig["store"];
export let panel: any;
export let sent: any[] = [];
export let toasts: string[] = [];
export let ran: string[] = [];
export let focused = 0;
/** How often a change drew it again. */
export let redrawn = 0;
/** How often `cx.notify()` invalidated the view. */
export let notified = 0;
/** What the Mac's own chooser answers. */
export const own: { folder: string | null } = { folder: null };
/** What only reads: the pages do that by themselves. */
export const READS = ["agent.rule.list", "ledger.list", "library.adoptions", "memory.open", "memory.search", "proposal.rejected"];
/** What was sent since the last look, without what is read and the page's own claims of the focus. */
export const take = () => sent.splice(0).filter(({ type }) => type !== "view.focus" && !READS.includes(type));

export const cx: any = { ...ui, notify() { notified++; ui.notify?.(); }, stop_propagation() {}, focus_handle: () => ({ focus: () => void focused++ }) };
export const setUi = (partial: object) => rig.store.setState((now) => ({ ui: { ...now.ui, ...partial } }));
const asks = (request: any) => (sent.push(request), rig.deckhand.command(request));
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
  toast: (said: string) => void toasts.push(said),
  pickFolder: async () => own.folder,
};
export const [{ default: Atlas }, { IDS, TABS, waitsOf }] = await load(
  { "gpui-kit": { View: class {}, div: () => element("div", []) }, "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, (kind, args) => Object.assign(state(kind, args), { release: () => true })) }, deckhand },
  "panels/atlas/main.js", "panels/atlas/bar.js",
);

let shown: Seen = {};
const plain = (value: any) => JSON.parse(JSON.stringify(value));
/** Fields of views are like this now, and the others stay; `null` takes a view away. */
export const put = (views: Seen) => core.show(Object.fromEntries(Object.entries(views).map(([name, value]) => [name, value && (shown[name] = plain({ ...shown[name], ...value }))])) as any);
export const show = async (views: Seen) => (put(views), settle());
/** The tab that is in front in Atlas's session. */
export const front = (active: string) => show({ sessions: { ses_9: { ...shown.sessions.ses_9, active } } });

/** All that was started comes to its end, and what comes of it is drawn. */
export async function settle() {
  await rig.settle();
  for (let turn = 0; turn < 3; turn++) await new Promise((done) => setImmediate(done));
  await rig.settle();
  if (failed.length > 0) throw failed.shift();
  draw();
}

/** What the core does with what is in front, as it is told. */
const DOES: Record<string, (command: any) => void> = {
  "view.focus": ({ widget }) => put({ navigation: { focus: widget || undefined }, ...(widget.startsWith("atlas") && shown.desk && { desk: { left_tab: "sessions" } }) }),
  "view.left_tab": ({ tab }) => put({ desk: { left_tab: tab, ...(tab !== "sessions" && { atlas_open: false }) }, ...(shown.navigation.focus?.startsWith("atlas") && { navigation: { focus: undefined } }) }),
  "atlas.show": ({ open }) => put({ desk: { atlas_open: open, ...(open && { left_tab: "sessions" }) }, ...(shown.navigation.focus?.startsWith("atlas") && { navigation: { focus: undefined } }) }),
  "session.focus": ({ session }) => put({ desk: { session }, navigation: { focus: undefined } }),
  "tab.focus": ({ tab }) => put({ sessions: { ses_9: { ...shown.sessions.ses_9, active: tab } } }),
};
/** The user's own way there: a menu, a shortcut, the palette. */
export const goes = (type: string, args: object) => (DOES[type](args), settle());

/** A new window over these views. `undefined`: one that isn't read yet. */
export async function start(ui: object = {}, views: Seen = {}) {
  fresh();
  [sent, toasts, ran, focused, own.folder] = [[], [], [], 0, null];
  shown = plain({ ...SEEN, ...Object.fromEntries(Object.entries(views).map(([name, value]) => [name, value && { ...(SEEN as Seen)[name], ...value }])) });
  rig = await standIn({ views: shown as Views });
  ({ core, store } = rig);
  for (const [type, does] of Object.entries(DOES)) core.on(type as any, (args: any) => (does(args), {}) as any);
  core.on("agent.rule.list", () => ({ rules: RULES }) as any);
  core.on("ledger.list", () => ({ changes: CHANGES }) as any);
  core.on("library.adoptions", () => ({ backups: BACKUPS }) as any);
  core.on("proposal.rejected", () => ({ rejected: REJECTED }) as any);
  core.on("memory.search", () => ({ hits: [] }));
  core.on("memory.open", () => refuse("not_found"));
  core.on("ledger.undo", () => ({ undone: ["chg_12"], skipped: [] }));
  core.on("ledger.check", () => ({ checked: 4, changed_outside: [] }));
  for (const type of ["proposal.approve", "proposal.dismiss"] as const) core.on(type, ({ proposal }) => ({ proposal }));
  core.on("skill.trust", () => ({ trusted: ["bench"], failed: [] }));
  for (const type of ["skill.graduate", "skill.write"] as const) core.on(type, ({ skill }) => ({ skill, version: 3, status: "active" }));
  core.on("plugin.disable", () => ({ warnings: [] }));
  core.on("agent.restart", () => ({ now: ["agt_9"], once_idle: [], cant: [] }));
  core.on("atlas.start", () => ({ session: "ses_9", tab: "tab_90" }));
  setUi(ui);
  panel = new Atlas();
  panel.init(undefined, cx);
  await settle();
  redrawn = 0;
  notified = 0;
}
/** One of its pages, as the user has it open. */
export const open = (atlas_tab: string, views: Seen = {}) => start({ atlas_open: true, atlas_tab }, views);

// ---- what is on screen ----

export const draw = (): Drawn[] => all(panel.render(cx));
export const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
const CONTROLS = ["Button", "IconButton", "Switch", "HeaderTabs", "SegmentedControl"];
export const controls = () => draw().filter((one) => CONTROLS.includes(one.component));
export const control = (id: string) => controls().find((one) => one.args[0] === id)!;
export const isOff = (id: string) => last(control(id), "disabled") === true;
export const texts = () => draw().flatMap((one) => one.args.filter((arg) => typeof arg === "string"));
export const says = (part: string) => texts().some((text) => text.includes(part));
export const rows = () => draw().filter((one) => one.component === "Row" && last(one, "label") && last(one, "on_click")).map((one) => last(one, "label"));
export const isClosed = () => draw().length === 1 && draw()[0].calls.map(({ name }) => name).join() === "hidden";
/** What Atlas's bar has as shown, "" while Atlas has no page on screen. */
export const page = () => (isClosed() ? "" : IDS[last(control("atlas-tabs"), "index")]);

/** Does something as the window calls a handler: it may answer with a plain value, never with a promise. */
async function does(handler: any, ...args: any[]) {
  const answer = handler(...args, cx);
  if (typeof answer === "object" && answer !== null) throw new Error(`a handler answers ${answer}`);
  await settle();
}
export async function press(id: string) {
  if (!control(id)) throw new Error(`nothing to press: ${id}`);
  if (isOff(id)) throw new Error(`disabled: ${id}`);
  await does(last(control(id), "on_click"), {});
}
export const choose = (id: string, index: number) => does(last(control(id), "on_select"), index);
/** Presses one of Atlas's bar. */
export const go = (id: string) => choose("atlas-tabs", IDS.indexOf(id));
export const row = (label: string) => does(last(draw().find((one) => one.component === "Row" && last(one, "label") === label), "on_click"), {});
export const key = (keystroke: string) => does(last(draw().find((one) => last(one, "on_key_down")), "on_key_down"), { keystroke });
/** Says yes to the question that is on screen, or leaves it. */
export async function decide(yes: boolean) {
  const question = named("ConfirmModal").find((one) => one.args[0].is_open())!;
  if (yes) {
    question.args[0].commit();
    last(question, "on_confirm")(cx);
  } else question.args[0].dismiss();
  await settle();
  last(question, "on_close")?.(yes, cx);
  await settle();
}
