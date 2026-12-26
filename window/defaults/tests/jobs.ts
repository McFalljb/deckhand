// The Jobs panel and the Atlas panel against a `deckhand-ui` that writes down what it is told and a
// core that answers what a test says. After every test, each command that was sent is held against the
// core's own list. The real runtime loads both panels in `cargo test -p deckhand-shell`.

import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, load } from "./load";

export const [lib] = (await load({}, "lib/store.js")) as [typeof import("../lib/store.js")];
export const ROOT = new URL("..", import.meta.url).pathname;
export const CORE = `${ROOT}../../src/core/`;
export const read = (path: string) => readFileSync(path, "utf8");
export const DECLARED = read(`${ROOT}types/deckhand-ui.d.ts`);
export const COMPONENTS = [...DECLARED.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);
export const STATES = [...DECLARED.matchAll(/export const (\w+State): \{ \(/g)].map(([, name]) => name);

// ---- what the core takes ----

export type Args = Map<string, boolean>; // each argument, and whether it must be there
export const TYPED = new Map<string, Args>(
  [...read(`${ROOT}types/deckhand.d.ts`).matchAll(/^ {4}"(\w+)": \{(.*)\};$/gm)].map(([, type, args]) => [type, new Map([...args.matchAll(/"(\w+)"(\??): unknown/g)].map(([, name, optional]) => [name, !optional]))]),
);
export const TABLE = new Map<string, Args>(
  [...read(`${CORE}command_table.odin`).matchAll(/\{type = "(\w+)"(?:, args = "([^"]*)")?/g)].map(([, type, args = ""]) => [type, new Map(args.split(", ").filter(Boolean).map((name) => [name.replace("?", ""), !name.endsWith("?")]))]),
);
/** What the generated types do not have yet, and no more than that. */
export const UNTYPED: string[] = [];
export const WIDGETS = [...read(`${CORE}commands.odin`).match(/^FOCUS_WIDGETS :: [^}]*\}/m)![0].matchAll(/"([^"]+)"/g)].map(([, id]) => id);

export type Command = { type: string; [argument: string]: any };

/** Why the core or the window would not take this, "" when they would. */
export function wrong(command: Command): string {
  const { type, ...given } = command;
  const loose = UNTYPED.includes(type) && (type !== "job_mark_read" || "dismiss" in given);
  const args = (loose ? TABLE : TYPED).get(type);
  if (!args) return `no command ${type}`;
  for (const name of Object.keys(given)) if (!args.has(name) || given[name] === undefined) return `${type} has no ${name}`;
  for (const [name, needed] of args) if (needed && !(name in given)) return `${type} needs ${name}`;
  if (type === "set_focus" && given.widget !== "" && !WIDGETS.includes(given.widget)) return `no widget ${given.widget}`;
  return type === "mod_approve" || "confirm" in given ? `${type}: only the window's own prompt may answer that` : "";
}

// ---- the runtime ----

export type Call = { name: string; args: any[] };
export type Drawn = { component: string; args: any[]; calls: Call[] };

/** A handler as the window calls it: it may answer with a plain value alone, so not with a promise. */
export const handler = (name: string, given: any) => (...args: any[]) => {
  const answer = given(...args);
  if (typeof answer === "object" && answer !== null) throw new Error(`${name} answers ${answer}`);
};

export function element(component: string, args: any[]): any {
  const drawn: Drawn = { component, args, calls: [] };
  const self: any = new Proxy({}, {
    get: (_, name) =>
      name === "drawn" ? drawn : (...given: any[]) => {
        drawn.calls.push({ name: String(name), args: given.map((one) => (String(name).startsWith("on_") ? handler(String(name), one) : one)) });
        if (name === "when" && given[0]) given[1](self);
        return self;
      },
  });
  return self;
}

export function state(kind: string, args: any[]) {
  const heard: [string, (event: any, cx: any) => void][] = [];
  const self = {
    kind, args, shown: false, dirty: false, committed: false, rows: [] as any[], options: [] as any[], empty: "",
    current: ({ InputState: args[1], TextAreaState: args[1], CodeEditorState: String(args[2] ?? "").replaceAll("\t", " "), SelectState: args[2] }[kind] ?? "") as string, // (an editor shows a tab as a space)
    value: () => self.current,
    set_value: (value: string) => ((self.current = value), self.emit("change")),
    set_options: (options: any[]) => void (self.options = options),
    on: (event: string, handler: (event: any, cx: any) => void) => heard.push([event, handler]) > 0,
    emit: (event: string) => heard.filter(([name]) => name === event).forEach(([, handler]) => handler({}, cx)),
    focus: () => {},
    set_rows: (rows: any[]) => void (self.rows = rows),
    set_empty: (text: string) => void (self.empty = text),
    open: () => void Object.assign(self, { shown: true, committed: false }),
    is_open: () => self.shown,
    set_dirty: (dirty: boolean) => void (self.dirty = dirty),
    commit: () => ((self.shown = false), (self.committed = true)),
    close: () => void (self.shown = false),
    dismiss: () => void (self.shown = false),
    release: () => (self.released = true),
    released: false,
  };
  return self;
}

export const store: any = lib.createDeckhandStore();
export let sent: Command[] = [];
export let toasts: string[] = [];
export let copied = "";
export let answers: Record<string, any> = {};
export let running: Promise<any>[] = [];
export let timers: ((cx: any) => void)[] = [];
/** What is to be done right after a draw. */
export let soon: ((cx: any) => void)[] = [];
/** What is on screen: each is drawn again after a change. */
export let panels: any[] = [];
export let focused = 0;

/** `answers[type]`: the data of its answer, a function of the command, or an Error that refuses it. */
export async function command(request: Command) {
  sent.push(request);
  let data = answers[request.type];
  if (typeof data === "function") data = data(request);
  data = await data;
  return data instanceof Error ? { ok: false, error: data.message } : data?.needs_confirmation ? { ok: false, ...data } : { ok: true, data };
}

export const cx: any = {
  notify() {},
  stop_propagation() {},
  spawn: (body: (cx: any) => any) => void running.push(Promise.resolve(body(cx))),
  timer: { after: (ms: number, run: (cx: any) => void) => void (ms === 0 ? soon : timers).push(run) },
  focus_handle: () => ({ focus: () => void focused++ }),
  write_to_clipboard: (text: string) => void (copied = text),
};
/** Every `watch()`, as src/js/deckhand.js of the shell has it: each selector is asked, then its equality, and the views drawn again are counted. */
export let watching: { selector: any; equality: any; value: any }[] = [];
export let telling = false;
export let redraws = 0;
store.subscribe((state: any) => {
  telling = true;
  try {
    for (const one of watching) {
      const next = one.selector(state);
      if (one.equality(one.value, next)) continue;
      one.value = next;
      redraws++;
    }
  } finally {
    telling = false;
  }
});
export function watch(selector: any, equality = Object.is) {
  const one = { selector, equality, value: selector(store.getState()) };
  watching.push(one);
  return { get value() { return one.value; } };
}
export const setUi = (partial: any) => {
  // the watches after it would hear of the changes in the wrong order
  if (telling) throw new Error("the store is changed from within a watch");
  store.setState({ ui: { ...store.getState().ui, ...partial } });
};

export const made = (names: string[], make: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => make(name, args) }]));
export const [{ default: Jobs }, { default: Atlas }, { IDS, TABS }, Note, { addable }, { default: Services, offers }] = await load(
  {
    "gpui-kit": { View: class {}, div: () => element("div", []) },
    "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) },
    deckhand: { store: { getState: () => store.getState() }, setUi, command, pickFolder: async () => null, toast: (text: string) => void toasts.push(text), run() {}, watch },
  },
  "panels/jobs/main.js", "panels/atlas/main.js", "panels/atlas/bar.js", "panels/jobs/note.js", "panels/jobs/steps.js", "panels/services/main.js",
);

// ---- what is drawn ----


export let panel: any;
export const draw = () => all(panel.render(cx));
export const last = (one: Drawn, method: string) => one?.calls.findLast((call) => call.name === method)?.args[0];
export const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
export const control = (id: string) => draw().find((one) => ["Button", "IconButton", "Switch", "Tabs", "HeaderTabs", "SegmentedControl"].includes(one.component) && one.args[0] === id)!;
export const texts = () => draw().flatMap((one) => one.args.filter((arg) => typeof arg === "string"));
export const rows = () => draw().filter((one) => one.component === "Row" && last(one, "label") && last(one, "on_click")).map((one) => last(one, "label"));
export const isClosed = () => draw().length === 1 && draw()[0].component === "div" && draw()[0].calls.map(({ name }) => name).join() === "hidden";

/** Until all is drawn, what follows a draw is done and all that was asked is answered, but for what a test holds back. */
export async function settle() {
  for (let quiet = 0; quiet < 2; quiet++) {
    await new Promise((done) => setImmediate(done));
    for (const one of panels) one.render(cx);
    const [due, asked] = [soon.splice(0), running.splice(0)];
    for (const run of due) run(cx);
    if (asked.length > 0) await Promise.race([Promise.all(asked), new Promise((done) => setTimeout(done, 0))]);
    if (due.length + asked.length > 0) quiet = -1;
  }
}
/** Holds the answers to a command back: each is given, in any order, by its place. */
export function hold(type: string) {
  const waiting: ((data: any) => void)[] = [];
  answers[type] = () => new Promise((done) => waiting.push(done));
  return async (at: number, data: any) => (waiting[at](data), new Promise((done) => setTimeout(done, 0)));
}
export async function press(id: string) {
  const one = control(id);
  if (!one) throw new Error(`nothing to press: ${id}`);
  if (last(one, "disabled") === true) throw new Error(`disabled: ${id}`);
  last(one, "on_click")({}, cx);
  await settle();
}
export async function choose(id: string, value: any) {
  const one = control(id);
  (last(one, "on_select") ?? last(one, "on_change"))(value, cx);
  await settle();
}
export async function row(label: string) {
  last(draw().find((one) => one.component === "Row" && last(one, "label") === label)!, "on_click")({}, cx);
  await settle();
}
export async function modal(component: string, method: string, ...args: any[]) {
  const one = named(component).find((one) => one.args[0].shown)!;
  last(one, method)(...args, cx);
  await settle();
}
/** The user leaves a form: Cancel, Escape, or a click beside it. */
export async function cancel(overlay: any) {
  const form = named("FormModal", overlay)[0];
  overlay.close();
  last(form, "on_close")(false, cx);
  await settle();
}
/** Sends the job that is written: the dialog of a new one, or the form in the place of a job's details. */
export async function submit() {
  if (panel.form.overlay.shown) return modal("FormModal", "on_submit");
  last(control("job-form-save"), "on_click")({}, cx);
  await settle();
}
/** What the steps of a note say, one after the other. */
export const steps = (text: string) => Note.readNote(text).form.steps.map((step: any) => step.text).join(" / ");
/** What the settings that are shown say is wrong with them. */
export const faults = () => draw().map((one) => last(one, "error")).filter(Boolean);
/** The ways out of a job that is edited, besides Cancel. */
export const crumb = async () => (last(named("WorkspacePage")[0], "on_crumb")(0, cx), settle());
export async function newFromCore() {
  slice("navigation", { focus_widget: "", focus_target: "" });
  slice("navigation", { focus_widget: "jobs", focus_target: "new" });
  await settle();
}
/** Answers "Discard unsaved changes?", which has to be asked. */
export async function discard(yes: boolean) {
  const question = named("ConfirmModal", panel.discard)[0];
  if (!panel.discard.shown) throw new Error("nothing was asked");
  if (yes) panel.discard.commit();
  else panel.discard.close();
  if (yes) last(question, "on_confirm")(cx);
  last(question, "on_close")(yes, cx);
  await settle();
}
/** What was sent since the last look, without the page's own claims of the focus. */
export const take = () => sent.splice(0).filter((one) => one.type !== "set_focus");

export function sameStateTwice(): any[] {
  const given = draw().flatMap((one) => [one.args, ...one.calls.map((call) => call.args)].flat()).filter((value) => STATES.includes(value?.kind));
  return given.filter((one, i) => given.indexOf(one) !== i).map(({ kind, args }) => [kind, args[0]]);
}
export function sameIdTwice(): string[] {
  const ids = draw().filter((one) => ["Button", "IconButton", "Switch", "Tabs", "HeaderTabs", "SegmentedControl", "ScrollArea", "ListDetailShell"].includes(one.component)).map((one) => one.args[0]);
  return ids.filter((id, i) => ids.indexOf(id) !== i);
}
/** The rows of a table by one of its columns, as the kit orders them. */
export function sorted(table: any, column: string): string[] {
  const at = table.args[0].indexOf(column);
  const key = (one: any) => one.cells[at].sort ?? one.cells[at];
  return [...table.rows].sort((a, b) => (key(a) < key(b) ? -1 : key(a) > key(b) ? 1 : 0)).map((one) => one.id);
}

// ---- what the core shows ----

export const NOW = 1766200000;
export const job = (id: string, name: string, more = {}) => ({
  id, name, schedule: "0 7 * * 1-5", schedule_text: "Weekdays at 07:00", next_text: "tomorrow, 07:00", enabled: true, paused: false, harness: "pi", folder: "~/work/deckhand", owner_kind: "project", owner: "deckhand", owner_project: 1,
  access: "read", notify: "always", steps: 1, prompt: "Read the [redacted] list.", unread: 0, last_status: "ok", last_at: NOW, last_headline: "All green", last_run: "r2", ...more,
});
export const period = (tokens: number, cost: number, turns: number) => ({ tokens, input: tokens / 5, output: tokens / 10, cache_read: tokens / 2, cache_write: tokens / 5, cost, turns });
export const periods = (n: number) => ({ today: period(n, n / 1000, 2), week: period(n * 3, n / 100, 9), month: period(n * 9, n / 10, 30) });
export const VIEWS = () => ({
  rev: 1,
  ui: {},
  navigation: { focus_widget: "", left_tab: "sessions" },
  status: { session_project: 1 },
  settings: {
    skills: [
      { name: "notes", source: "deckhand", status: "draft", version: 2, description: "Writes notes", trusted: true },
      { name: "bench", source: "deckhand", status: "active", version: 4, trusted: false, path: "skills/bench/SKILL.md" },
      { name: "native", source: "native", trusted: false },
    ],
    harness_overlays: [{ id: "o1", harness: "codex", row_id: "install", status: "pending", content: { min_version: "1.2" } }],
  },
  workspaces: { host: "Studio", items: [{ id: 1, cwd: "~/work/deckhand", label: "deckhand", machine: 0, listed: true }, { id: 7, cwd: "~/far", label: "far", machine: 2, listed: true }], machines: [{ no: 2, name: "build-box", status: "online" }, { no: 3, name: "laptop", status: "offline" }] },
  sessions: { current: 4, home: 9, open: [{ id: 4, title: "Fix the sidebar", machine: 0 }, { id: 5, title: "Port it", machine: 2 }, { id: 9, home: true }] },
  agents: { items: [{ session: 5, tab: 51, harness: "claude", fleet_rank: 4 }, { session: 4, tab: 41, harness: "pi", fleet_rank: 1, last_message: "May I push?" }, { session: 4, tab: 42, harness: "pi", fleet_rank: 9 }] },
  jobs: {
    unread: 2, limit_reached: true, other_machines: 1, paused: false, limits: { timeout: 1200, max_turns: 30 }, runs: [{ job_id: "a2", turns: 4, duration: 83, log_tail: "bench 3 of 9" }],
    items: [job("a1", "Morning review", { unread: 1, last_status: "needs_you", needs_you: ["Two pull requests wait"] }), job("a2", "Benchmark", { running: true }), job("a3", "Digest", { paused: true, last_status: "failed", owner_kind: "atlas", owner: "", owner_project: 0 })],
    // another machine's job may have the id of one here
    remote: [job("a1", "Disk check", { machine: 2 })],
  },
  services: {
    keep_sessions: true, max: 32, may_run: true, may_save: true, may_delete: true,
    items: [{ id: "u/web", name: "Web", status: "running", health: "ok", ports: [5173], open: "http://127.0.0.1:5173/", start: "deckhand" }, { id: "u/db", name: "Database", status: "failed", ports: [5432], note: "It exited 5 times", start: "manual" }],
  },
  usage: {
    items: [
      { label: "work", source: "claude", plan: "Max", status: "ok", ...periods(900), models: [{ model: "opus", ...periods(300) }, { model: "haiku", ...periods(600) }], bars: [{ name: "", window_mins: 300, known: true, used: 96, resets_at: NOW }] },
      { label: "me", source: "codex", status: "ok", ...periods(10000), models: [{ model: "gpt", ...periods(10000) }], bars: [] },
    ],
    totals: periods(10900),
    breakdown: { parent: periods(9000), subagents: periods(1900), roles: [{ name: "reviewer", today_runs: 3, avg_ms: 4000, ...periods(1900) }] },
  },
  atlas: {
    open: false, name: "Atlas", session: 9, tab: 91, unread: 1, notes_warning: "Two copies of the notes", memory_indexing: true,
    status: { model: "opus" }, safety: { permission_level: "balanced", dial_mods: "ask" }, undo: { change_id: 12 },
    inbox: { items: [{ id: "p1", kind: "customization", summary: "Run the linter", scope: "deckhand", target: "AGENTS.md", preview: "+ lint", why: "You asked" }, { id: "p2", kind: "customization", summary: "Use tabs" }] },
    mods: { items: [{ id: "tidy", name: "Tidy", waiting_approval: true, pending_caps: ["exec"] }] },
    dismissed_log: [{ id: "p0", summary: "Use spaces", reason: "No", created_ts: NOW }],
    memory: { atlas_learns: true, prompt_recall: false, total: 9, has_more: true, next_cursor: "pos:2", recent: [{ id: "mem_1", version: 2, tier: "loaded", kind: "preference", title: "Small commits", body: "Small commits.", project: "" }, { id: "mem_2", version: 5, tier: "recall", kind: "lesson", title: "Wants clang", body: "Wants clang first.", project: "deckhand" }] },
    log: { items: [{ change_id: 11, ts: NOW - 9000, actor: "user", kind: "memory", action: "add", entry: "USER.md", summary: "Small commits" }, { change_id: 12, ts: NOW, actor: "atlas", kind: "prompt", action: "edit", entry: "AGENTS.md", summary: "Added the lint rule", undoable: true }], adoptions: [{ id: "ad1", kind: "skill", harness: "claude", name: "bench", ts: NOW - 90000 }] },
  },
});
export const slice = (name: string, partial: any) => store.setState({ [name]: { ...store.getState()[name], ...partial } });

/** Opens a panel with `ui` set, over the views above. */
export async function open(Panel: any, ui: any = {}, views: any = {}) {
  [watching, panels, soon] = [[], [], []];
  store.setState({ ...VIEWS(), ...views, ui });
  await add(Panel);
}
/** Puts one over what is on screen. */
export async function add(Panel: any) {
  panel = new Panel();
  panel.init(undefined, cx);
  panels.push(panel);
  await settle();
}
export const atlas = (atlas_tab: string) => open(Atlas, { atlas_open: true, atlas_tab });
export const services = (more: any = {}) => open(Services, {}, { navigation: { focus_widget: "", left_tab: "services" }, ...more });
/** What Atlas's bar has as shown, "" while Atlas has no page on screen. */
export const page = () => (isClosed() ? "" : IDS[last(control("atlas-tabs"), "index")]);
/** Presses one of Atlas's bar. */
export const go = (id: string) => choose("atlas-tabs", IDS.indexOf(id));

/**
 * The notes of jobs as the core keeps them (doc_service.odin, job_note_save): a document keeps the text
 * it was opened with until it is reloaded, and a note is written whole, or refused and left alone.
 */
export function notes(disk: Record<string, string>) {
  const live = new Map<string, string>();
  const paths = Object.keys(disk);
  const idOf = (text: string) => text.match(/^id: "?([\w-]+)/m)?.[1] ?? "";
  const refuses = { why: "" };
  Object.assign(answers, {
    job_list: () => ({ jobs: Object.entries(disk).map(([path, text]) => ({ id: idOf(text), name: text.match(/^# (.*?)\r?$/m)?.[1] ?? "", path })) }),
    doc_open: ({ path }: any) => {
      if (!paths.includes(path)) paths.push(path);
      if (!live.has(path)) live.set(path, disk[path]);
      return { doc_id: paths.indexOf(path) + 1, rev: 1, text: live.get(path), dirty: false };
    },
    doc_reload: ({ doc_id }: any) => (live.set(paths[doc_id - 1], disk[paths[doc_id - 1]]), { rev: 2 }),
    job_save: ({ path = "~/notes/jobs/new.md", text, based_on }: any) => {
      if (refuses.why) return new Error(refuses.why);
      if (based_on === undefined && Object.values(disk).some((one) => idOf(one) === idOf(text))) return new Error("id: another job's");
      if (based_on !== undefined && based_on !== Note.noteHash(disk[path])) return new Error("the note changed on disk since you opened it");
      disk[path] = text;
      return { path };
    },
  });
  return refuses;
}

/** The core's own part in what is on screen (commands.odin, files.odin): what it does as it is told, and tells of before it answers. */
export function desk() {
  const at = { focus: "", left: "sessions", home: false };
  const inAtlas = () => at.focus.split(":")[0] === "atlas";
  const does: Record<string, (command: any) => void> = {
    set_focus: ({ widget }) => {
      if (widget === at.focus) return;
      at.focus = widget;
      if (widget === "jobs:new") at.left = "jobs";
      if (inAtlas()) at.left = "sessions";
    },
    set_left_tab: ({ tab }) => {
      if (inAtlas()) at.focus = "";
      if (["all_jobs", "services", "docks", "inventory", "mods"].includes(tab)) at.home = false;
      at.left = tab;
    },
    set_home: ({ open }) => {
      at.home = open;
      if (inAtlas()) at.focus = "";
      if (open) at.left = "sessions";
    },
  };
  const told = (command: any) => {
    does[command.type](command);
    const [focus_widget, focus_target] = at.focus.split(":");
    store.setState({ navigation: { focus_widget, focus_target, left_tab: at.left }, atlas: { ...store.getState().atlas, open: at.home } });
    return {};
  };
  for (const type of Object.keys(does)) answers[type] = async (command: any) => (await null, told(command));
  /** The user's own way there: a menu, a shortcut, the palette. */
  return async (command: any) => (told(command), settle());
}

export let everything: Command[] = [];
export const begin = () => {
  [watching, panels, soon] = [[], [], []];
  answers = {};
  everything = [];
  [sent, toasts, running, timers] = [[], [], [], []];
  copied = "";
  focused = 0;
  const push = sent.push.bind(sent);
  sent.push = (...commands) => (everything.push(...commands), push(...commands));
};
export const end = () => {
  expect(everything.map((one) => [one, wrong(one)]).filter(([, why]) => why)).toEqual([]);
};

// ---- both ----

export const jobs = (ui: any = {}, views = {}) => open(Jobs, { jobs_open: true, ...ui }, views);

/** What a test sets anew. (It reads them by their names.) */
export const rig = {
  set answers(value: typeof answers) { answers = value; },
  set panel(value: typeof panel) { panel = value; },
  set panels(value: typeof panels) { panels = value; },
  set redraws(value: typeof redraws) { redraws = value; },
};
