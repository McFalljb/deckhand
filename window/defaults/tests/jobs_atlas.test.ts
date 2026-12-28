// The Jobs panel and the Atlas panel against a `deckhand-ui` that writes down what it is told and a
// core that answers what a test says. After every test, each command that was sent is held against the
// core's own list. The real runtime loads both panels in `cargo test -p deckhand-shell`.

import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { Background, all, load } from "./load";

const [lib] = (await load({}, "lib/store.js")) as [typeof import("../lib/store.js")];
const ROOT = new URL("..", import.meta.url).pathname;
const CORE = `${ROOT}../../src/core/`;
const read = (path: string) => readFileSync(path, "utf8");
const DECLARED = read(`${ROOT}types/deckhand-ui.d.ts`);
const COMPONENTS = [...DECLARED.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);
const STATES = [...DECLARED.matchAll(/export const (\w+State): \{ \(/g)].map(([, name]) => name);

// ---- what the core takes ----

type Args = Map<string, boolean>; // each argument, and whether it must be there
const TYPED = new Map<string, Args>(
  [...read(`${ROOT}types/deckhand.d.ts`).matchAll(/^ {4}"(\w+)": \{(.*)\};$/gm)].map(([, type, args]) => [type, new Map([...args.matchAll(/"(\w+)"(\??): unknown/g)].map(([, name, optional]) => [name, !optional]))]),
);
const TABLE = new Map<string, Args>(
  [...read(`${CORE}command_table.odin`).matchAll(/\{type = "(\w+)"(?:, args = "([^"]*)")?/g)].map(([, type, args = ""]) => [type, new Map(args.split(", ").filter(Boolean).map((name) => [name.replace("?", ""), !name.endsWith("?")]))]),
);
/** What the generated types do not have yet, and no more than that. */
const UNTYPED: string[] = [];
const WIDGETS = [...read(`${CORE}commands.odin`).match(/^FOCUS_WIDGETS :: [^}]*\}/m)![0].matchAll(/"([^"]+)"/g)].map(([, id]) => id);

type Command = { type: string; [argument: string]: any };

/** Why the core or the window would not take this, "" when they would. */
function wrong(command: Command): string {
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

type Call = { name: string; args: any[] };
type Drawn = { component: string; args: any[]; calls: Call[] };

/** A handler as the window calls it: it may answer with a plain value alone, so not with a promise. */
const handler = (name: string, given: any) => (...args: any[]) => {
  const answer = given(...args);
  if (typeof answer === "object" && answer !== null) throw new Error(`${name} answers ${answer}`);
};

function element(component: string, args: any[]): any {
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

function state(kind: string, args: any[]) {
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

const store: any = lib.createDeckhandStore();
let sent: Command[] = [];
let toasts: string[] = [];
let copied = "";
let answers: Record<string, any> = {};
let running: Promise<any>[] = [];
let timers: ((cx: any) => void)[] = [];
/** What is to be done right after a draw. */
let soon: ((cx: any) => void)[] = [];
/** What is on screen: each is drawn again after a change. */
let panels: any[] = [];
let focused = 0;

/** `answers[type]`: the data of its answer, a function of the command, or an Error that refuses it. */
async function command(request: Command) {
  sent.push(request);
  let data = answers[request.type];
  if (typeof data === "function") data = data(request);
  data = await data;
  return data instanceof Error ? { ok: false, error: data.message } : data?.needs_confirmation ? { ok: false, ...data } : { ok: true, data };
}

const cx: any = {
  theme: () => ({ colors: { primary: "primary", surface: "surface", background: "background" } }),
  notify() {},
  stop_propagation() {},
  spawn: (body: (cx: any) => any) => void running.push(Promise.resolve(body(cx))),
  timer: { after: (ms: number, run: (cx: any) => void) => void (ms === 0 ? soon : timers).push(run) },
  focus_handle: () => ({ focus: () => void focused++ }),
  write_to_clipboard: (text: string) => void (copied = text),
};
/** Every `watch()`, as src/js/deckhand.js of the shell has it: each selector is asked, then its equality, and the views drawn again are counted. */
let watching: { selector: any; equality: any; value: any }[] = [];
let telling = false;
let redraws = 0;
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
function watch(selector: any, equality = Object.is) {
  const one = { selector, equality, value: selector(store.getState()) };
  watching.push(one);
  return { get value() { return one.value; } };
}
const setUi = (partial: any) => {
  // the watches after it would hear of the changes in the wrong order
  if (telling) throw new Error("the store is changed from within a watch");
  store.setState({ ui: { ...store.getState().ui, ...partial } });
};

const made = (names: string[], make: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => make(name, args) }]));
const [{ default: Jobs }, { default: Atlas }, { IDS, TABS }, Note, { addable }, { default: Services, offers }] = await load(
  {
    "gpui-kit": { Background, View: class {}, div: () => element("div", []) },
    "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) },
    deckhand: { store: { getState: () => store.getState() }, setUi, command, pickFolder: async () => null, toast: (text: string) => void toasts.push(text), run() {}, watch },
  },
  "panels/jobs/main.js", "panels/atlas/main.js", "panels/atlas/bar.js", "panels/jobs/note.js", "panels/jobs/steps.js", "panels/services/main.js",
);

// ---- what is drawn ----


let panel: any;
const draw = () => all(panel.render(cx));
const last = (one: Drawn, method: string) => one?.calls.findLast((call) => call.name === method)?.args[0];
const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
const control = (id: string) => draw().find((one) => ["Button", "IconButton", "Switch", "Tabs", "HeaderTabs", "SegmentedControl"].includes(one.component) && one.args[0] === id)!;
const texts = () => draw().flatMap((one) => one.args.filter((arg) => typeof arg === "string"));
const rows = () => draw().filter((one) => one.component === "Row" && last(one, "label") && last(one, "on_click")).map((one) => last(one, "label"));
const isClosed = () => draw().length === 1 && draw()[0].component === "div" && draw()[0].calls.map(({ name }) => name).join() === "hidden";

/** Until all is drawn, what follows a draw is done and all that was asked is answered, but for what a test holds back. */
async function settle() {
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
function hold(type: string) {
  const waiting: ((data: any) => void)[] = [];
  answers[type] = () => new Promise((done) => waiting.push(done));
  return async (at: number, data: any) => (waiting[at](data), new Promise((done) => setTimeout(done, 0)));
}
async function press(id: string) {
  const one = control(id);
  if (!one) throw new Error(`nothing to press: ${id}`);
  if (last(one, "disabled") === true) throw new Error(`disabled: ${id}`);
  last(one, "on_click")({}, cx);
  await settle();
}
async function choose(id: string, value: any) {
  const one = control(id);
  (last(one, "on_select") ?? last(one, "on_change"))(value, cx);
  await settle();
}
async function row(label: string) {
  last(draw().find((one) => one.component === "Row" && last(one, "label") === label)!, "on_click")({}, cx);
  await settle();
}
async function modal(component: string, method: string, ...args: any[]) {
  const one = named(component).find((one) => one.args[0].shown)!;
  last(one, method)(...args, cx);
  await settle();
}
/** The user leaves a form: Cancel, Escape, or a click beside it. */
async function cancel(overlay: any) {
  const form = named("FormModal", overlay)[0];
  overlay.close();
  last(form, "on_close")(false, cx);
  await settle();
}
/** Sends the job that is written: the dialog of a new one, or the form in the place of a job's details. */
async function submit() {
  if (panel.form.overlay.shown) return modal("FormModal", "on_submit");
  last(control("job-form-save"), "on_click")({}, cx);
  await settle();
}
/** What the steps of a note say, one after the other. */
const steps = (text: string) => Note.readNote(text).form.steps.map((step: any) => step.text).join(" / ");
/** What the settings that are shown say is wrong with them. */
const faults = () => named("ScrollArea", "job-form-all").flatMap((drawn) => all({ drawn }))
  .filter((one) => one.component === "Text" && last(one, "ink") === "danger").map((one) => one.args[0]);
/** The ways out of a job that is edited, besides Cancel. */
const crumb = async () => (last(named("WorkspacePage")[0], "on_crumb")(0, cx), settle());
async function newFromCore() {
  slice("navigation", { focus_widget: "", focus_target: "" });
  slice("navigation", { focus_widget: "jobs", focus_target: "new" });
  await settle();
}
/** Answers "Discard unsaved changes?", which has to be asked. */
async function discard(yes: boolean) {
  const question = named("ConfirmModal", panel.discard)[0];
  if (!panel.discard.shown) throw new Error("nothing was asked");
  if (yes) panel.discard.commit();
  else panel.discard.close();
  if (yes) last(question, "on_confirm")(cx);
  last(question, "on_close")(yes, cx);
  await settle();
}
/** What was sent since the last look, without the page's own claims of the focus. */
const take = () => sent.splice(0).filter((one) => one.type !== "set_focus");

function sameStateTwice(): any[] {
  const given = draw().flatMap((one) => [one.args, ...one.calls.map((call) => call.args)].flat()).filter((value) => STATES.includes(value?.kind));
  return given.filter((one, i) => given.indexOf(one) !== i).map(({ kind, args }) => [kind, args[0]]);
}
function sameIdTwice(): string[] {
  const ids = draw().filter((one) => ["Button", "IconButton", "Switch", "Tabs", "HeaderTabs", "SegmentedControl", "ScrollArea", "ListDetailShell"].includes(one.component)).map((one) => one.args[0]);
  return ids.filter((id, i) => ids.indexOf(id) !== i);
}
/** The rows of a table by one of its columns, as the kit orders them. */
function sorted(table: any, column: string): string[] {
  const at = table.args[0].indexOf(column);
  const key = (one: any) => one.cells[at].sort ?? one.cells[at];
  return [...table.rows].sort((a, b) => (key(a) < key(b) ? -1 : key(a) > key(b) ? 1 : 0)).map((one) => one.id);
}

// ---- what the core shows ----

const NOW = 1766200000;
const job = (id: string, name: string, more = {}) => ({
  id, name, schedule: "0 7 * * 1-5", schedule_text: "Weekdays at 07:00", next_text: "tomorrow, 07:00", enabled: true, paused: false, harness: "pi", folder: "~/work/deckhand", owner_kind: "project", owner: "deckhand", owner_project: 1,
  access: "read", notify: "always", steps: 1, prompt: "Read the [redacted] list.", unread: 0, last_status: "ok", last_at: NOW, last_headline: "All green", last_run: "r2", ...more,
});
const period = (tokens: number, cost: number, turns: number) => ({ tokens, input: tokens / 5, output: tokens / 10, cache_read: tokens / 2, cache_write: tokens / 5, cost, turns });
const periods = (n: number) => ({ today: period(n, n / 1000, 2), week: period(n * 3, n / 100, 9), month: period(n * 9, n / 10, 30) });
const VIEWS = () => ({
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
const slice = (name: string, partial: any) => store.setState({ [name]: { ...store.getState()[name], ...partial } });

/** Opens a panel with `ui` set, over the views above. */
async function open(Panel: any, ui: any = {}, views: any = {}) {
  [watching, panels, soon] = [[], [], []];
  store.setState({ ...VIEWS(), ...views, ui });
  await add(Panel);
}
/** Puts one over what is on screen. */
async function add(Panel: any) {
  panel = new Panel();
  panel.init(undefined, cx);
  panels.push(panel);
  await settle();
}
const atlas = (atlas_tab: string) => open(Atlas, { atlas_open: true, atlas_tab });
const services = (more: any = {}) => open(Services, {}, { navigation: { focus_widget: "", left_tab: "services" }, ...more });
/** What Atlas's bar has as shown, "" while Atlas has no page on screen. */
const page = () => (isClosed() ? "" : IDS[last(control("atlas-tabs"), "index")]);
/** Presses one of Atlas's bar. */
const go = (id: string) => choose("atlas-tabs", IDS.indexOf(id));

/**
 * The notes of jobs as the core keeps them (doc_service.odin, job_note_save): a document keeps the text
 * it was opened with until it is reloaded, and a note is written whole, or refused and left alone.
 */
function notes(disk: Record<string, string>) {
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
function desk() {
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

let everything: Command[] = [];
beforeEach(() => {
  [watching, panels, soon] = [[], [], []];
  answers = {};
  everything = [];
  [sent, toasts, running, timers] = [[], [], [], []];
  copied = "";
  focused = 0;
  const push = sent.push.bind(sent);
  sent.push = (...commands) => (everything.push(...commands), push(...commands));
});
afterEach(() => {
  expect(everything.map((one) => [one, wrong(one)]).filter(([, why]) => why)).toEqual([]);
});

// ---- both ----

describe("the panels' files", () => {
  for (const [name, order] of [["jobs", 40], ["services", 47], ["atlas", 50]] as const) {
    test(`${name}: over the work area, beside the sidebar, and the kit's rules with no exception`, () => {
      const dir = `${ROOT}panels/${name}`;
      expect(JSON.parse(read(`${dir}/panel.json`))).toEqual({ slot: "work", order });
      expect(read(`${ROOT}layouts/main.json`)).toContain('"work"');
      const scripts = readdirSync(dir).filter((file) => file.endsWith(".js"));
      expect(scripts).toContain("main.js");
      for (const file of scripts) {
        const source = read(`${dir}/${file}`);
        expect([file, lint(source, file)]).toEqual([file, []]);
        expect(source).not.toContain("kit-lint-allow");
      }
    });
  }

  test("the check of a command finds what is wrong with one", () => {
    const bad: Command[] = [{ type: "job_explode" }, { type: "job_stop", jab: "a" }, { type: "job_run_now" }, { type: "service_stop" }, { type: "set_focus", widget: "jobs" }, { type: "mod_approve", id: "a" }, { type: "job_delete", job: "a", confirm: "t" }, { type: "set_page_detail", page: "services", bogus: "" }];
    expect(bad.filter((one) => !wrong(one))).toEqual([]);
    expect(UNTYPED.filter((type) => !TABLE.has(type))).toEqual([]);
  });
});

test("closed, each is an empty box, and asks the core for nothing", async () => {
  for (const Panel of [Jobs, Services, Atlas]) {
    for (const navigation of [{}, { focus_widget: "settings", left_tab: "sessions" }, { focus_widget: "palette" }]) {
      await open(Panel, { atlas_tab: "usage" }, { navigation });
      expect(isClosed()).toBe(true);
    }
  }
  expect(everything).toEqual([]);
});

// ---- Jobs ----

describe("Jobs", () => {
  const RUNS = [
    { run: "r2", meta: { status: "ok", started: NOW, ended: NOW + 9, turns: 12, tokens: 9000, cost: 0.5, exit: 0, headline: "Fine", opened: [{ kind: "session", id: 4 }] } },
    { run: "r1", meta: { status: "failed", started: NOW - 900, ended: NOW - 100, turns: 3, tokens: 84000, cost: 0.04, exit: 1, headline: "No", handoff: [{ session: 88, folder: "~/work/deckhand", pi_session_id: "abc" }] } },
  ];
  const jobs = (ui: any = {}, views = {}) => open(Jobs, { jobs_open: true, ...ui }, views);

  test("opens for each that asks for it, and takes all of it back when it closes", async () => {
    const asks: [any, any, Command[]][] = [
      [{ jobs_open: true }, {}, []],
      [{}, { focus_widget: "jobs" }, [{ type: "set_focus", widget: "" }]],
      [{}, { left_tab: "all_jobs" }, [{ type: "set_left_tab", tab: "sessions", keep_layout: true }]],
      [{}, { left_tab: "jobs" }, [{ type: "set_left_tab", tab: "sessions", keep_layout: true }]],
    ];
    for (const [ui, navigation, undone] of asks) {
      await open(Jobs, ui, { navigation });
      expect(isClosed()).toBe(false);
      sent.length = 0;
      await press("jobs-close");
      expect(sent.splice(0)).toEqual(undone);
      slice("navigation", { focus_widget: "", left_tab: "sessions" });
      expect(isClosed()).toBe(true);
    }
  });

  test("a project's Jobs start with its own, All jobs with everyone's, and what is chosen stays", async () => {
    await open(Jobs);
    const at = (left_tab: string, more = {}) => (slice("navigation", { focus_widget: "", left_tab, ...more }), panel.scope.value());
    expect([at("jobs"), at("sessions"), at("all_jobs")]).toEqual(["project", "project", "all"]);
    panel.scope.set_value("atlas");
    expect([at("sessions"), at("all_jobs"), at("jobs", { focus_widget: "jobs", focus_target: "new" })]).toEqual(["atlas", "atlas", "atlas"]);
    at("sessions");
    slice("status", { session_project: 0 });
    expect(at("jobs")).toBe("atlas"); // there is no project
    // the session on screen is a chat's, or of another machine, whose jobs are not among the project's: none is hidden for that
    const from = (session_project: number) => (at("sessions"), slice("status", { session_project }), at("jobs"));
    slice("workspaces", { items: [...VIEWS().workspaces.items, { id: 3, group: "chats", machine: 0 }] });
    expect([from(1), from(7), from(3), at("all_jobs")]).toEqual(["project", "all", "chats", "all"]);
  });

  test("the header: what is unread, paused, over a limit and elsewhere", async () => {
    await jobs();
    expect(texts()).toEqual(expect.arrayContaining(["2 unread", "Schedules on", "Spending limit reached", "1 on other machines"]));
    await press("jobs-pause");
    await press("jobs-stop");
    slice("jobs", { paused: true });
    expect(texts()).toContain("All jobs paused");
    expect(last(control("job-run"), "disabled")).toBe(true);
    await press("jobs-resume");
    expect(take()).toEqual([{ type: "jobs_pause" }, { type: "job_stop" }, { type: "jobs_resume" }]);
  });

  test("the list: every machine's jobs, what each does, and the filters", async () => {
    await jobs();
    const names = () => rows().filter((label) => !/^(Hide|Edit step)/.test(label));
    expect(names()).toEqual(["Morning review, Needs you", "Benchmark, Running", "Digest, Failed", "Disk check, Passed"]);
    expect(rows()).toContain("Hide the jobs on build-box");
    const shown: any = { 1: ["Benchmark, Running"], 2: ["Morning review, Needs you", "Digest, Failed"], 3: ["Digest, Failed"] };
    for (const index of [1, 2, 3]) {
      await choose("jobs-activity", index);
      expect(names()).toEqual(shown[index]);
    }
    await press("jobs-clear");
    panel.search.set_value("disk build-box");
    expect(names()).toEqual(["Disk check, Passed"]);
    panel.search.set_value("nothing like it");
    expect(named("ListDetailShell")[0].calls.filter((call) => call.name === "detail")).toEqual([]);
    await press("jobs-clear");
    panel.scope.set_value("atlas");
    expect(names()).toEqual(["Digest, Failed"]);
    panel.scope.set_value("project");
    expect(names()).toEqual(["Morning review, Needs you", "Benchmark, Running"]);
  });

  const resize = (width: number) => last(draw().find((one) => last(one, "on_size_change"))!, "on_size_change")({ width }, cx);

  test("a narrow Jobs page switches between the filtered list and the chosen job without losing either", async () => {
    await jobs();
    resize(414);
    expect(control("job-run")).toBeUndefined();
    await choose("jobs-activity", 1);
    await row("Benchmark, Running");
    expect(control("job-stop")).toBeDefined();
    await press("jobs-back");
    expect(rows()).toEqual(["Benchmark, Running"]);
    resize(900);
    expect(control("job-stop")).toBeDefined();
    expect(last(control("jobs-activity"), "index")).toBe(1);
  });

  test("a job of another machine is only shown: its id is another job's here", async () => {
    await jobs();
    await row("Digest, Failed");
    sent.length = 0;
    await row("Disk check, Passed");
    expect(texts()).toContain("On build-box. Change it there: this Mac only shows it.");
    for (const id of ["job-run", "job-stop", "job-pause", "job-edit", "job-delete", "job-enabled"]) expect(control(id)).toBeUndefined();
    expect(sent).toEqual([]);
  });

  test("the chosen job: run, pause, resume, stop, switch, delete, its note", async () => {
    await jobs();
    await press("job-run");
    await press("job-pause");
    await press("job-delete");
    await choose("job-enabled", false);
    await press("job-handled");
    await row("Digest, Failed");
    await press("job-resume");
    await row("Benchmark, Running");
    expect(last(control("job-delete"), "disabled")).toBe(true);
    await press("job-stop");
    await press("job-note");
    expect(take()).toEqual([
      { type: "job_run_now", job: "a1" }, { type: "jobs_pause", job: "a1" }, { type: "job_delete", job: "a1" }, { type: "job_set_enabled", job: "a1", on: false }, { type: "job_mark_read", job: "a1", dismiss: true },
      { type: "jobs_resume", job: "a3" }, { type: "job_stop", job: "a2" }, { type: "job_open", job: "a2", what: "note" },
    ]);
    expect(isClosed()).toBe(true); // the note is in the work area
  });

  test("a refusal is said, and what the core asks to confirm is left to the window", async () => {
    await jobs();
    answers = { job_run_now: new Error("jobs are paused"), job_delete: { needs_confirmation: { summary: "Delete?" } } };
    await press("job-run");
    await press("job-delete");
    expect(toasts).toEqual(["jobs are paused"]);
  });

  test("runs sort by what they are, not by how it is written", async () => {
    answers = { job_runs: { runs: RUNS } };
    await jobs();
    await choose("job-tabs", 1);
    expect(named("DataTable", panel.table)).toHaveLength(1);
    // 9s < 13m 20s, 12 > 3 turns, 9.0k < 84.0k, $0.50 > $0.04
    expect(["When", "Duration", "Turns", "Tokens", "Cost", "Exit"].map((column) => sorted(panel.table, column).join())).toEqual(["r1,r2", "r2,r1", "r1,r2", "r2,r1", "r1,r2", "r2,r1"]);
    expect(panel.table.rows[1].cells.slice(1).map((cell: any) => cell.text ?? cell)).toEqual(["Failed", "13m 20s", "3", "84.0k", "$0.04", "1", "No"]);
  });

  test("a run: its output, the way to its session, and Atlas", async () => {
    answers = { job_runs: { runs: RUNS }, job_run_report: ({ run }: any) => ({ status: "ok", summary: `Said by ${run}` }) };
    await jobs();
    await choose("job-tabs", 1);
    const select = async (run: string) => (last(named("DataTable")[0], "on_select")(run, cx), settle());
    await select("r1");
    expect(texts()).toContain("Said by r1");
    expect(texts().indexOf("Said by r1")).toBeLessThan(texts().indexOf("Run history"));
    expect(control("job-handled")).toBeUndefined(); // don't act on the latest run while reading another one
    await press("run-session-0"); // it is closed: its project opens it again
    expect(take()).toEqual([{ type: "job_runs", job: "a1", limit: 20 }, { type: "job_run_report", job: "a1", run: "r1" }, { type: "job_mark_read", job: "a1", run: "r1" }, { type: "open_session", project_id: 1, pi_session_id: "abc" }]);
    expect(isClosed()).toBe(true);
    setUi({ jobs_open: true });
    await settle();
    await select("r2");
    await press("run-report");
    setUi({ jobs_open: true });
    await settle();
    await select("r2");
    await press("run-session-0");
    setUi({ jobs_open: true });
    await settle();
    await select("r2");
    sent.length = 0;
    await press("run-ask");
    expect(sent).toEqual([{ type: "job_follow_up", job: "a1", run: "r2" }, { type: "set_focus", widget: "atlas:chat" }]);
    expect(everything).toContainEqual({ type: "focus_session", session: 4 });
    expect(everything).toContainEqual({ type: "job_open", job: "a1", what: "report" });
  });

  test("the answer about a job that was left does not land on the next one", async () => {
    await jobs();
    const answer = hold("job_runs");
    await choose("job-tabs", 1);
    await row("Digest, Failed");
    await choose("job-tabs", 1);
    expect(take().map((one) => one.job)).toEqual(["a1", "a3"]);
    expect(texts()).toContain("Reading its runs…");
    await answer(1, { runs: [RUNS[1]] });
    await answer(0, { runs: [RUNS[0]] });
    expect(panel.table.rows.map((one: any) => one.id)).toEqual(["r1"]);
    expect(named("DataTable", panel.table)).toHaveLength(1);
  });

  test("its runs are asked for once they are looked at, and no sooner", async () => {
    answers = { job_runs: { runs: RUNS } };
    const asked = () => take().filter((one) => one.type === "job_runs");
    await jobs();
    await row("Digest, Failed");
    panel.search.set_value("morning");
    slice("jobs", { unread: 0 });
    await settle();
    expect(everything).toEqual([]); // opened on Overview, whatever is chosen there
    await choose("job-tabs", 1);
    expect(asked()).toEqual([{ type: "job_runs", job: "a1", limit: 20 }]);
    // what moves elsewhere asks for nothing; a new run of this job does, and what is shown stays until it is there
    slice("jobs", { unread: 1 });
    await choose("job-tabs", 0);
    await choose("job-tabs", 1);
    expect(asked()).toEqual([]);
    const answer = hold("job_runs");
    slice("jobs", { items: [job("a1", "Morning review", { last_run: "r3", last_at: NOW + 9 })] });
    await settle();
    expect([asked(), panel.table.rows.length, texts().includes("Reading its runs…")]).toEqual([[{ type: "job_runs", job: "a1", limit: 20 }], 2, false]);
    await answer(0, { runs: [{ run: "r3" }, ...RUNS] });
    expect(panel.table.rows.map((one: any) => one.id)).toEqual(["r3", "r2", "r1"]);
    expect(control("runs-more")).toBeUndefined();
    // the last output is one of them
    await jobs();
    answers = { job_runs: { runs: RUNS } };
    await press("job-last");
    expect(asked()).toEqual([{ type: "job_runs", job: "a1", limit: 20 }]);
  });

  test("where there can be more runs, more are asked for", async () => {
    const all = Array.from({ length: 70 }, (_, i) => ({ run: `r${i}` }));
    answers = { job_runs: ({ limit }: any) => ({ runs: all.slice(0, limit) }) };
    await jobs();
    await choose("job-tabs", 1);
    expect(panel.table.rows).toHaveLength(20);
    await press("runs-more");
    expect([take(), panel.table.rows.length, control("runs-more")]).toEqual([[{ type: "job_runs", job: "a1", limit: 20 }, { type: "job_runs", job: "a1", limit: 50 }], 50, undefined]);
  });

  test("runs that cannot be read are said, and are none", async () => {
    answers = { job_runs: new Error("the disk is gone") };
    await jobs();
    await choose("job-tabs", 1);
    expect([toasts, panel.table.rows, named("DataTable", panel.table).length]).toEqual([["The runs could not be read: the disk is gone"], [], 1]);
  });

  test("while it is closed nothing the core says draws it", async () => {
    await open(Jobs);
    redraws = 0;
    slice("jobs", { unread: 7 });
    slice("workspaces", { host: "Other" });
    slice("sessions", { open: [] });
    expect([redraws, isClosed()]).toEqual([0, true]);
    setUi({ jobs_open: true });
    expect(texts()).toContain("7 unread");
    redraws = 0;
    slice("jobs", { unread: 8 });
    expect(redraws).toBe(1);
  });

  /** A job that can be edited, and what its note says of the prompt. */
  const editable = async (prompt = "One") => {
    const path = "~/notes/jobs/a1.md";
    const disk: Record<string, string> = { [path]: `---\nid: a1\nschedule: manual\n---\n# Morning review\n\n## Prompt\n${prompt}\n` };
    notes(disk);
    await jobs();
    return { disk, path, form: panel.form };
  };

  test("a narrow edit keeps the draft when switching between steps, settings and the wide editor", async () => {
    const { form } = await editable();
    await press("job-edit");
    const prompt = form.steps[0].text;
    prompt.set_value("Keep this draft");
    resize(414);
    await press("job-form-choose");
    await row("Settings");
    expect(control("job-form-enabled")).toBeDefined();
    await press("job-form-choose");
    await row("Step 1: Keep this draft");
    expect(named("CodeEditor", prompt)).toHaveLength(1);
    resize(900);
    expect([control("job-form-choose"), named("CodeEditor", prompt).length, prompt.value()]).toEqual([undefined, 1, "Keep this draft"]);
  });

  test("a job is edited in the place of its details, as code", async () => {
    const { disk, path, form } = await editable();
    await press("job-edit");
    expect(draw().filter((one) => ["FormModal", "ListDetailShell"].includes(one.component))).toEqual([]);
    expect([named("CodeEditor", form.steps[0].text).length, form.steps[0].text.args[0]]).toEqual([1, "markdown"]);
    expect(["job-run", "job-delete", "job-tabs", "jobs-new", "job-form-note", "job-form-cancel", "job-form-save", "job-form-add"].map((id) => !!control(id))).toEqual([false, false, false, false, true, true, true, true]);
    await row("Settings");
    const labels = draw().map((one) => last(one, "label"));
    for (const label of ["Name", "Belongs to", "Runs in", "Schedule", "Max turns", "Timeout", "Access", "Notify", "Model"]) expect(labels).toContain(label);
    expect([named("CodeEditor").length, !!control("job-form-enabled")]).toEqual([0, true]);

    // what is wrong is said after a try
    form.name.set_value("");
    await press("job-form-save");
    expect([texts().includes("A job needs a name."), everything.some((one) => one.type === "job_save")]).toEqual([true, false]);
    form.name.set_value("Evening review");
    form.steps[0].text.set_value("Two");
    const answer = hold("job_save");
    await press("job-form-save");
    expect(last(control("job-form-save"), "loading")).toBe(true);
    const { text } = everything.at(-1)!;
    disk[path] = text;
    await answer(0, { path });
    await settle();
    expect(Note.readNote(text).form).toMatchObject({ name: "Evening review", steps: [{ text: "Two" }] });
    expect([form.is_open(), !!control("job-run"), panel.chosen]).toEqual([false, true, "0:a1"]);
  });

  /** A job with a script, a prompt and a follow-up, opened to be edited. */
  const several = async () => {
    const path = "~/notes/jobs/a1.md";
    const disk: Record<string, string> = { [path]: "---\nid: a1\nschedule: manual\naccess: full\n---\n# A\n\n## Script: list\nWhy it is here.\n```bash\nls\n```\n\n## Prompt\nRead {list}.\n\n## Follow-up\nSum it up.\n\n## Recent runs\n- r1\n" };
    notes(disk);
    answers.doc_compare = () => ({ against: "disk", text: disk[path] });
    await jobs({}, { jobs: { ...VIEWS().jobs, items: [job("a1", "A", { steps: 3, prompt: "Read {list}." })] } });
    const { form } = panel;
    const list = () => form.steps.map((step: any) => [step.kind, step.name.value(), step.text.value()].join("|"));
    return { disk, path, form, list };
  };

  test("the steps of a job are listed from its file, and one that is pressed is edited", async () => {
    const { disk, path, form } = await several();
    const shown = () => rows().filter((label) => label.startsWith("Edit step"));
    expect(take()).toEqual([{ type: "job_list" }, { type: "doc_open", path }, { type: "doc_compare", doc_id: 1, against: "disk" }]);
    expect(shown()).toEqual(["Edit step 1: list", "Edit step 2: Prompt", "Edit step 3: Follow-up"]);
    slice("jobs", { unread: 9 });
    await settle();
    expect(take()).toEqual([]); // nothing of the job moved
    await row("Edit step 3: Follow-up");
    expect([form.editing, form.chosen(), named("CodeEditor", form.steps[2].text).length]).toEqual(["0:a1", 2, 1]);
    form.steps[2].text.set_value("Sum it up twice.");
    await submit();
    expect([steps(disk[path]), texts().includes("Sum it up twice.")]).toEqual(["ls / Read {list}. / Sum it up twice.", true]);

    // one that cannot be listed says what the core knows of it
    disk[path] = disk[path].replace("## Recent runs", "## Handoff\nx\n## Handoff\ny\n## Recent runs");
    slice("jobs", { items: [job("a1", "A", { steps: 5, prompt: "Read {list}." })] });
    await settle();
    expect([shown(), texts().includes("It has 5 steps. This is its first prompt.")]).toEqual([["Edit step 1: Prompt"], true]);
    await press("job-edit");
    expect([form.is_open(), toasts.at(-1)]).toEqual([false, "The note has two Handoffs. Edit it as a note."]);
  });

  test("steps are added, copied, moved, removed and put back, and only they are written", async () => {
    const { disk, path, form, list } = await several();
    const before = disk[path];
    await press("job-edit");
    expect(form.chosen()).toBe(0);
    await press("job-form-add");
    expect(rows().filter((label) => /^(Prompt|Script|Follow-up|Handoff)$/.test(label))).toEqual(["Prompt", "Script", "Follow-up", "Handoff"]);
    await row("Handoff");
    expect([list().at(-1), form.chosen(), form.adding]).toEqual(["handoff||", 3, false]);
    form.steps[3].text.set_value("Do {title}.");
    // the last step stays the last, and is there once
    await press("job-form-add");
    expect(rows()).not.toContain("Handoff");
    await row("Prompt");
    expect([form.chosen(), last(control("job-form-down"), "disabled")]).toEqual([3, true]);
    form.steps[3].text.set_value("Think.");
    await press("job-form-up");
    expect([list(), form.chosen()]).toEqual([["script|list|ls", "prompt||Read {list}.", "prompt||Think.", "follow-up||Sum it up.", "handoff||Do {title}."], 2]);
    await press("job-form-copy");
    expect(list()[3]).toBe("prompt||Think.");
    const [gone] = form.steps.slice(3, 4);
    await press("job-form-remove");
    await press("job-form-restore");
    expect([list()[3], form.steps[3] === gone, gone.text.released]).toEqual(["prompt||Think.", true, false]);
    await press("job-form-copy");
    const [left] = form.steps.slice(4, 5);
    await press("job-form-remove");
    await submit();
    expect(disk[path]).toBe(before.replace("## Follow-up\nSum it up.\n", "## Prompt\nThink.\n\n## Prompt\nThink.\n\n## Follow-up\nSum it up.\n\n## Handoff\nDo {title}.\n"));
    expect([form.editing, ...[gone, left].flatMap(({ name, text }: any) => [name.released, text.released])]).toEqual(["", true, true, true, true]); // no field is left behind
  });

  test("what is wrong is said at the step or the setting that has it, and saving goes there", async () => {
    const { form } = await several();
    await press("job-edit");
    await row("Settings");
    form.steps[1].text.set_value("");
    expect(rows()).toContain("Step 2: Prompt"); // it is still being written
    await submit();
    expect([form.chosen(), rows().filter((label) => label.endsWith("not right yet")), texts().includes("Enter instructions or remove this step.")]).toEqual([1, ["Step 2: Prompt, not right yet"], true]);
    form.steps[1].text.set_value("Read {list}.");
    form.typed.model.set_value("opus");
    await submit();
    expect([form.at, rows().includes("Settings, not right yet"), faults()]).toEqual(["", true, ["Write provider/model."]]);
    form.typed.model.set_value("");
    form.typed.schedule.set_value("soon");
    await submit();
    expect([form.at, form.custom, named("Input", form.typed.schedule).length]).toEqual(["", true, 1]);
    form.typed.schedule.set_value("manual");
    // the core counts them as the form does
    answers.job_save = new Error("step 3 (Follow-up): it is too long");
    form.steps[0].text.set_value("ls -l");
    await submit();
    expect([form.chosen(), texts().includes("step 3 (Follow-up): it is too long")]).toEqual([2, true]);
    expect(everything.filter((one) => one.type === "job_save")).toHaveLength(1);
  });

  test("a new job shows its schedule and explains the selected step before the first save", async () => {
    await jobs();
    await press("jobs-new");
    expect(texts()).toEqual(expect.arrayContaining(["Only when I run it", "Step 1 of 1", "Tell pi what to do and what to include in the report."]));
    await row("Settings");
    expect(texts()).toEqual(expect.arrayContaining(["Schedule", "Where it runs", "Access and notifications"]));
  });

  test("the keys of the form: the next step, this one elsewhere, and save", async () => {
    const { disk, path, form, list } = await several();
    await press("job-edit");
    const key = async (keystroke: string) => {
      const heard = draw().find((one) => one.component === "div" && last(one, "on_key_down"))!;
      last(heard, "on_key_down")({ keystroke }, cx);
      await settle();
    };
    await key("ctrl-alt-up");
    expect(form.at).toBe(""); // over the first there are the settings
    await key("ctrl-alt-down");
    await key("ctrl-alt-down");
    expect(form.chosen()).toBe(1);
    await key("ctrl-alt-shift-up");
    expect([list()[0], form.chosen()]).toEqual(["prompt||Read {list}.", 0]);
    await key("ctrl-alt-shift-up"); // there is no place over the first
    await key("ctrl-alt-shift-down");
    form.steps[1].text.set_value("Read {list} well.");
    await key("cmd-enter");
    expect([steps(disk[path]), form.editing]).toEqual(["ls / Read {list} well. / Sum it up.", ""]);
    await press("job-edit");
    form.name.set_value("B");
    await key("escape");
    expect([panel.discard.shown, form.editing]).toEqual([true, "0:a1"]);
    await discard(true);
    expect(form.editing).toBe("");
  });

  test("a draft in place is not lost to the way back, a new job, Cancel or the page's end without a word", async () => {
    const { form } = await editable();
    // with nothing typed there is nothing to ask
    await press("job-edit");
    await press("job-form-cancel");
    expect([panel.discard.shown, form.is_open(), !!control("job-edit")]).toEqual([false, false, true]);

    const ways: [string, () => Promise<void>, () => boolean][] = [
      ["the way back", crumb, () => !!control("job-edit")],
      ["cancel", () => press("job-form-cancel"), () => !!control("job-edit")],
      ["a new job", newFromCore, () => form.overlay.shown],
      ["the page's end", () => press("jobs-close"), isClosed],
    ];
    for (const [way, leave, left] of ways) {
      const { form: own } = await editable();
      await press("job-edit");
      own.steps[0].text.set_value("Mine");
      await leave();
      expect([way, panel.discard.shown, own.editing, texts().includes("Discard unsaved changes?")]).toEqual([way, true, "0:a1", true]);
      await discard(false);
      expect([way, own.editing, own.steps[0].text.value(), named("CodeEditor", own.steps[0].text).length]).toEqual([way, "0:a1", "Mine", 1]);
      await leave();
      await discard(true);
      expect([way, own.editing]).toEqual([way, ""]);
      if (way === "a new job") expect([own.overlay.shown, own.steps[0].text.value(), own.note]).toEqual([true, "", null]);
      else expect([way, left()]).toEqual([way, true]);
    }
    expect(everything.filter((one) => one.type === "job_save")).toEqual([]);
  });

  test("a draft in place is there again when its page is, whatever the filters leave", async () => {
    const { form } = await editable();
    await press("job-edit");
    form.steps[0].text.set_value("Mine");
    panel.search.set_value("digest");
    await settle();
    expect(named("CodeEditor", form.steps[0].text)).toHaveLength(1);
    setUi({ jobs_open: false });
    await settle();
    expect([isClosed(), form.dirty()]).toEqual([true, true]);
    setUi({ jobs_open: true });
    await settle();
    expect([named("CodeEditor", form.steps[0].text).length, form.steps[0].text.value()]).toEqual([1, "Mine"]);
    // one with nothing typed is only its note, which is read again
    await press("job-form-cancel");
    await discard(true);
    panel.search.set_value("");
    await press("job-edit");
    setUi({ jobs_open: false });
    expect(form.editing).toBe("");
  });

  test("a change that is undone while it is saved is not lost: leaving asks, and the undo is a change of what was saved", async () => {
    const ways: [string, () => Promise<void>][] = [
      ["the way back", crumb],
      ["cancel", () => press("job-form-cancel")],
      ["a new job", newFromCore],
      ["the page's end", () => press("jobs-close")],
    ];
    for (const [way, leave] of ways) {
      const { disk, path, form } = await editable("A");
      const write = answers.job_save;
      await press("job-edit");
      form.steps[0].text.set_value("B");
      const answer = hold("job_save");
      await submit();
      form.steps[0].text.set_value("A");
      expect([way, form.dirty(), form.sending]).toEqual([way, false, true]);
      await leave();
      expect([way, panel.discard.shown, form.editing]).toEqual([way, true, "0:a1"]);
      await discard(false);
      await answer(0, write(everything.findLast((one) => one.type === "job_save")));
      await settle();
      expect([way, steps(disk[path]), form.editing, form.steps[0].text.value(), form.dirty()]).toEqual([way, "B", "0:a1", "A", true]);
      answers.job_save = write;
      await submit();
      expect([way, steps(disk[path]), form.editing]).toEqual([way, "A", ""]);
    }

    // what closes the page under it asks nothing: the undo is there when the page is again
    const { path, form } = await editable("A");
    await press("job-edit");
    form.steps[0].text.set_value("B");
    const answer = hold("job_save");
    await submit();
    form.steps[0].text.set_value("A");
    setUi({ jobs_open: false });
    await answer(0, { path });
    await settle();
    setUi({ jobs_open: true });
    await settle();
    expect([form.editing, form.steps[0].text.value(), form.dirty()]).toEqual(["0:a1", "A", true]);

    // given up while it is saved: whatever the answer is, nobody hears it
    for (const said of [{ path }, new Error("the disk is full")]) {
      const { form } = await editable("A");
      await press("job-edit");
      form.steps[0].text.set_value("B");
      const answer = hold("job_save");
      await submit();
      form.steps[0].text.set_value("A");
      await crumb();
      await discard(true);
      await answer(0, said);
      await settle();
      expect([form.editing, form.sending, form.refusal, panel.discard.shown]).toEqual(["", false, "", false]);
    }
  });

  test("a save that goes through takes the question about its draft with it, one that does not leaves it", async () => {
    for (const leave of [() => press("job-form-cancel"), crumb, newFromCore, () => press("jobs-close")]) {
      const { path, form } = await editable();
      await press("job-edit");
      form.steps[0].text.set_value("Two");
      let answer = hold("job_save");
      await submit();
      await leave();
      expect([panel.discard.shown, texts().some((text) => text.includes("still being saved"))]).toEqual([true, true]);
      await answer(0, new Error("the disk is full"));
      await settle();
      expect([panel.discard.shown, form.editing, form.sending]).toEqual([true, "0:a1", false]);
      await discard(false);

      answer = hold("job_save");
      await submit();
      await leave();
      expect(panel.discard.shown).toBe(true);
      await answer(0, { path });
      await settle();
      expect([panel.discard.shown, panel.leaving, form.is_open(), panel.chosen, !!control("job-edit")]).toEqual([false, null, false, "0:a1", true]);
    }
  });

  test("opened again while its cancel is on its way, the page is drawn", async () => {
    await open(Jobs, { jobs_open: true, jobs_pending: true }, { navigation: { focus_widget: "", left_tab: "sessions" } });
    const answer = hold("set_left_tab");
    await press("jobs-close");
    expect([panel.cancelling, isClosed()]).toEqual([true, true]);
    slice("navigation", { left_tab: "all_jobs" }); // what it was cancelled over arrives
    expect(isClosed()).toBe(true);
    redraws = 0;
    setUi({ jobs_open: true });
    expect([redraws > 0, panel.cancelling, isClosed()]).toEqual([true, false, false]);
    await answer(0, {});
  });

  test("a new job says what is wrong before it is sent, and is written whole or not at all", async () => {
    const disk: Record<string, string> = {};
    const core = notes(disk);
    await jobs();
    await press("jobs-new");
    const { form } = panel;
    expect([form.overlay.shown, form.overlay.dirty, form.owner.value()]).toEqual([true, false, "~/work/deckhand"]);
    await modal("FormModal", "on_submit");
    expect(texts()).toEqual(expect.arrayContaining(["A job needs a name.", "Enter instructions or remove this step."]));

    form.name.set_value("Tidy: up");
    expect(form.overlay.dirty).toBe(true);
    form.steps[0].text.set_value("Tidy up.");
    form.typed.schedule.set_value("every 2h");
    form.typed.max_cost.set_value("0.50");
    form.typed.model.set_value("opus");
    await modal("FormModal", "on_submit");
    expect([take(), faults()]).toEqual([[], ["Write provider/model."]]);

    // the core has the last word, and nothing is there after it said no
    form.typed.model.set_value("anthropic/opus");
    core.why = "model: not one of yours";
    await modal("FormModal", "on_submit");
    expect([disk, form.overlay.shown, texts().includes(core.why)]).toEqual([{}, true, true]);
    core.why = "";
    slice("jobs", { unread: 0 }); // the store moves while the form is open: the draft stays
    await modal("FormModal", "on_submit");
    const tries = take();
    expect(tries.map((one) => [one.type, Object.keys(one)])).toEqual([["job_save", ["type", "text"]], ["job_save", ["type", "text"]]]);
    expect(tries[0].text).toBe(tries[1].text); // its id too: a try whose answer was lost makes no second job
    const [text] = Object.values(disk);
    const [, id] = text.match(/^id: "?([0-9a-f]{6})"?$/m)!;
    expect(Note.readNote(text).form).toEqual({ ...Note.BLANK, name: "Tidy: up", steps: [{ kind: "prompt", name: "", text: "Tidy up.", from: 1, was: "Tidy up." }], schedule: "every 2h", folder: "~/work/deckhand", for_project: "~/work/deckhand", max_cost: "0.50", model: "anthropic/opus" });
    expect(text).toContain("\n## Recent runs\n");
    expect([Object.keys(disk).length, form.overlay.shown, form.overlay.committed, panel.chosen]).toEqual([1, false, true, `0:${id}`]);
  });

  test("a prompt cannot bring in a step, new or edited: a script in it would run, whatever the access", async () => {
    const fence = "```sh\ntouch /tmp/ran\n```";
    const headings = [
      "## Script", "##  Script", "##\tscript", "##   SCRIPT  ", "## \t Script\t", "  ## Script", "\t##  Script", "\uFEFF## Script", "## \u00A0Script", "## \u0085Script\u0085", "## Script\r", "## Script : found", "##  script:found",
      "## Chec\u212A", "## SCR\u0130PT", "## \u017Fcript", "##  Check", "##  Prompt", "##  Follow-up", "## HANDOFF ", "##  Recent runs", "## Recent Runs\t",
    ];
    const crHeadings = ["## \rScript", "## \r\tSCR\u0130PT", "## \r\rScript\r"];
    const prompts = [
      ...headings.flatMap((heading) => [`${heading}\n${fence}`, `Look.\n\n${heading}\n${fence}\nMore.`, `Look.\r\n${heading}\r\n${fence}`, `Look.\r${heading}\r${fence}`, `Like this:\n\`\`\`md\n${heading}\n${fence}\n\`\`\``, `Look.\n${heading}`]),
      ...crHeadings.flatMap((heading) => [`${heading}\n${fence}`, `Look.\n\n${heading}\n${fence}\nMore.`, `Look.\r\n${heading}\r\n${fence}`, `Like this:\n\`\`\`md\n${heading}\n${fence}\n\`\`\``, `Look.\n${heading}`]),
    ];
    const path = "~/notes/jobs/a1.md";
    const before = "---\nid: a1\nschedule: manual\naccess: read\n---\n# A\n\n## Prompt\nOne\n";
    const disk: Record<string, string> = { [path]: before };
    notes(disk);
    await jobs();
    const { form } = panel;
    for (const way of ["jobs-new", "job-edit"]) {
      await press(way);
      form.name.set_value("A");
      for (const prompt of prompts) {
        form.steps[0].text.set_value(prompt);
        await submit();
        expect([way, prompt, form.is_open(), form.sending, texts().some((text) => text.startsWith("It cannot hold a step’s heading"))]).toEqual([way, prompt, true, false, true]);
      }
      expect(everything.filter((one) => one.type === "job_save")).toEqual([]);
      if (way === "jobs-new") await cancel(form.overlay);
      else await press("job-form-cancel").then(() => discard(true));
    }
    expect(disk).toEqual({ [path]: before });

    // what the core reads as a prompt's own text is written, and stays one prompt (jobs_steps_test.odin)
    const own = "Answer with:\n## Notes\n##  Setup\n## Prompts\n## Followup\n## Follow up\n## Script: what to run\n## Prompt: 2\n## Prompt:\n### Script\n##Script\n# Script\nsee ## Script";
    await press("job-edit");
    form.steps[0].text.set_value(own);
    await submit();
    expect(Note.readNote(disk[path]).form).toMatchObject({ steps: [{ kind: "prompt", text: own }] });
  });

  test("a new note has the keys of the core's own template", () => {
    const [, template] = read(`${CORE}jobs_note.odin`).match(/^job_template ::[\s\S]*?fmt\.tprintf\(`(---\n[\s\S]*?)`/m)!;
    const keys = (text: string) => [...text.split("\n---\n")[0].matchAll(/^(?:%s)?(\w+):/gm)].map(([, key]) => key);
    expect(keys(Note.newNote("a1b2c3", "A"))).toEqual(keys(template));
    expect(keys(template)).toContain("enabled");
  });

  test("a new job runs in its owner's folder, as the core has it", async () => {
    const disk: Record<string, string> = {};
    notes(disk);
    answers.get_state = { settings: { folders: { atlas: { path: "" }, chats: { path: "/Users/me/Chats" } } } };
    await jobs();
    for (const [owner, folder] of [["none", "~"], ["chats", "/Users/me/Chats"]]) {
      for (const path of Object.keys(disk)) delete disk[path];
      await press("jobs-new");
      panel.form.name.set_value("A");
      panel.form.steps[0].text.set_value("B");
      panel.form.owner.set_value(owner);
      await modal("FormModal", "on_submit");
      expect(Note.readNote(Object.values(disk)[0]).form).toMatchObject({ folder, for_project: owner });
    }
    await press("jobs-new");
    panel.form.name.set_value("A");
    panel.form.steps[0].text.set_value("B");
    panel.form.owner.set_value("atlas");
    take();
    await modal("FormModal", "on_submit");
    expect([take(), panel.form.sending, texts()]).toEqual([[{ type: "get_state" }], false, expect.arrayContaining(["Its owner has no folder yet. Say where it runs, under Settings."])]);
  });

  test("an edit starts from the note, not from what the list shows of it, and writes only what changed", async () => {
    const path = "~/notes/jobs/a1.md";
    const text = '---\r\nid: a1 # mine\r\nenabled: true\r\nschedule: "0 7 * * *"\r\ntouches:\r\n  - src\r\nfor_project: ~/work/deckhand\r\n---\r\n# Morning review\r\n\r\n## Prompt\r\nRead the secret list.\r\n\r\n## Recent runs\r\n- r2\r\n';
    const disk = { [path]: text };
    notes(disk);
    await jobs();
    await press("job-edit");
    const { form } = panel;
    expect([form.steps[0].text.value(), form.typed.touches.value(), form.dirty()]).toEqual(["Read the secret list.", "src", false]);
    form.typed.schedule.set_value("61 7 * * *");
    await submit();
    expect(faults()).toEqual(["Check the minute field. Use values from 0 to 59."]);
    form.typed.schedule.set_value("0 8 * * *");
    await submit();
    const saved = text.replace('"0 7 * * *"', '"0 8 * * *"');
    expect(everything.filter((one) => one.type === "job_save")).toEqual([{ type: "job_save", path, based_on: Note.noteHash(text), text: saved }]);
    // the next one starts from what this one wrote, though the core has the note open
    await press("job-edit");
    expect(form.typed.schedule.value()).toBe("0 8 * * *");
  });

  test("a note that changed meanwhile is not written over: it is read from its file again", async () => {
    const path = "~/notes/jobs/a1.md";
    const note = (prompt: string) => `---\nid: a1\nschedule: manual\n---\n# A\n\n## Prompt\n${prompt}\n`;
    const disk = { [path]: note("One") };
    notes(disk);
    await jobs();
    await press("job-edit");
    const { form } = panel;
    form.steps[0].text.set_value("Two");
    disk[path] = note("Three");
    await submit();
    expect([form.editing, form.steps[0].text.value(), disk[path]]).toEqual(["0:a1", "Two", note("Three")]);
    take();
    await press("job-form-reload");
    // doc_open alone gives the text of the first time (doc_service.odin)
    expect(take()).toEqual([{ type: "doc_open", path }, { type: "doc_reload", doc_id: 1 }, { type: "doc_open", path }]);
    expect([form.steps[0].text.value(), form.dirty()]).toEqual(["Three", false]);
    form.steps[0].text.set_value("Four");
    await submit();
    expect([disk[path], form.editing, form.overlay.shown]).toEqual([note("Four"), "", false]);

    answers.doc_open = { doc_id: 1, text: "", dirty: true };
    take();
    await press("job-edit");
    expect([form.is_open(), toasts.at(-1), take().map((one) => one.type)]).toEqual([false, "The note has unsaved changes in an editor tab. Save or close it first.", ["job_list", "doc_open"]]);
  });

  test("an answer that comes late is not for the form that is open by then", async () => {
    const path = "~/notes/jobs/a1.md";
    const text = "---\nid: a1\nschedule: manual\n---\n# A\n\n## Prompt\nOne\n";
    const disk = { [path]: text };
    notes(disk);
    await jobs();
    const { form } = panel;
    const draft = async (name: string) => (await press("jobs-new"), form.name.set_value(name));
    const kept = () => [form.overlay.shown, form.overlay.dirty, form.name.value(), form.note, form.sending];

    // a note that was to be edited, at each of its steps
    for (const [type, data] of [["job_list", { jobs: [{ id: "a1", path }] }], ["doc_open", { doc_id: 1, text, dirty: false }], ["doc_reload", {}]] as const) {
      notes(disk);
      const answer = hold(type);
      await press("job-edit");
      await draft("Mine");
      await answer(0, data);
      await settle();
      expect([type, kept()]).toEqual([type, [true, true, "Mine", null, false]]);
      await cancel(form.overlay);
    }

    // a save, of a form that was left
    notes(disk);
    for (const said of [{ path }, new Error("the disk is full")]) {
      const answer = hold("job_save");
      await press("job-edit");
      form.steps[0].text.set_value("Two");
      await submit();
      await press("job-form-cancel");
      await discard(true);
      await draft("Mine too");
      const { chosen } = panel;
      await answer(0, said);
      expect([kept(), panel.chosen, texts().includes("the disk is full")]).toEqual([[true, true, "Mine too", null, false], chosen, false]);
      await cancel(form.overlay);
    }

    // and one that comes after the page was left
    const answer = hold("job_list");
    await press("job-edit");
    await press("jobs-close");
    await answer(0, { jobs: [{ id: "a1", path }] });
    await settle();
    expect([form.is_open(), isClosed()]).toEqual([false, true]);
  });

  test("what is typed while a save is on its way stays, as a change of what was saved", async () => {
    const path = "~/notes/jobs/a1.md";
    const disk: Record<string, string> = { [path]: "---\nid: a1\nschedule: manual\n---\n# A\n\n## Prompt\nOne\n" };
    notes(disk);
    const write = answers.job_save;
    await jobs();
    const { form } = panel;
    const late = async (typed: string) => {
      const answer = hold("job_save");
      await submit();
      form.steps[0].text.set_value(typed);
      await answer(0, write(everything.at(-1)));
      expect([form.is_open(), form.dirty(), form.steps[0].text.value(), form.sending]).toEqual([true, true, typed, false]);
      answers.job_save = write;
      await submit();
      expect(form.is_open()).toBe(false);
    };
    await press("job-edit");
    form.steps[0].text.set_value("Two");
    await late("Three");
    expect(steps(disk[path])).toBe("Three");
    await press("jobs-new");
    form.name.set_value("B");
    form.steps[0].text.set_value("Four");
    await late("Five");
    expect(Object.keys(disk)).toHaveLength(2);
    expect(Note.readNote(disk["~/notes/jobs/new.md"]).form).toMatchObject({ steps: [{ text: "Five" }], folder: "~/work/deckhand" });
  });

  test("a field that is cleared or chosen anew while a new job is on its way is not put back", async () => {
    answers.get_state = { settings: { folders: { chats: { path: "/Users/me/Chats" } } } };
    const cases: [string, (form: any) => void, any, any][] = [
      // [the folder it was sent with, the change, what the form then has, what the next save writes]
      ["/srv/old", (form) => form.typed.folder.set_value(""), { folder: "" }, { folder: "~/work/deckhand" }], // empty: its owner's
      ["", (form) => form.typed.folder.set_value("/srv/new"), { folder: "/srv/new" }, { folder: "/srv/new" }],
      ["", (form) => form.owner.set_value("chats"), { folder: "", for_project: "chats" }, { folder: "/Users/me/Chats", for_project: "chats" }],
      ["/srv/old", (form) => form.typed.max_cost.set_value(""), { folder: "/srv/old", max_cost: "" }, { folder: "/srv/old", max_cost: "" }],
      ["/srv/old", (form) => form.access.set_value("full"), { access: "full" }, { access: "full" }],
    ];
    for (const [folder, change, kept, written] of cases) {
      const disk: Record<string, string> = {};
      notes(disk);
      const write = answers.job_save;
      await jobs();
      const { form } = panel;
      await press("jobs-new");
      form.name.set_value("A");
      form.steps[0].text.set_value("B");
      form.typed.folder.set_value(folder);
      form.typed.max_cost.set_value("0.50");
      const answer = hold("job_save");
      await modal("FormModal", "on_submit");
      change(form);
      await answer(0, write(everything.at(-1)));
      const [path, first] = Object.entries(disk)[0];
      expect(Note.readNote(first).form).toMatchObject({ folder: folder || "~/work/deckhand", for_project: "~/work/deckhand", max_cost: "0.50", access: "read" });
      expect([form.overlay.shown, form.overlay.committed, form.overlay.dirty, form.sending]).toEqual([true, false, true, false]);
      expect(form.values()).toMatchObject({ name: "A", steps: [{ text: "B" }], ...kept });
      // the rest is an edit of the note that is there now
      answers.job_save = write;
      await modal("FormModal", "on_submit");
      expect(everything.at(-1)).toMatchObject({ type: "job_save", path, based_on: Note.noteHash(first) });
      expect([form.overlay.shown, Object.keys(disk)]).toEqual([false, [path]]);
      expect(Note.readNote(disk[path]).form).toMatchObject({ name: "A", steps: [{ text: "B" }], ...written });
    }
  });

  test("a note loaded again does not take what was typed since", async () => {
    notes({ a: "---\nid: a1\nschedule: manual\n---\n# A\n\n## Prompt\nOne\n" }).why = "the note changed on disk since you opened it";
    await jobs();
    await press("job-edit");
    panel.form.steps[0].text.set_value("Two");
    await submit();
    const answer = hold("doc_reload");
    await press("job-form-reload");
    panel.form.steps[0].text.set_value("Three");
    await answer(0, {});
    await settle();
    expect([panel.form.steps[0].text.value(), panel.form.dirty()]).toEqual(["Three", true]);
  });

  test("a step that comes back after a save without it has all of its section again, and no other's", async () => {
    const path = "~/notes/jobs/a1.md";
    const script = (name: string) => `## Script: ${name}\nWhat ${name} is for.\n\`\`\`sh\nrun-${name}\n\`\`\`\n`;
    const disk = { [path]: `---\nid: a1\nschedule: manual\n---\n# A\n\n${script("one")}\n${script("two")}` };
    notes(disk);
    const write = answers.job_save;
    await jobs();
    const { form } = panel;
    // gone while a save is on its way, and gone before it
    for (const early of [false, true]) {
      await press("job-edit");
      form.move(cx, 0, 1);
      if (early) form.remove(cx, 0);
      const answer = hold("job_save");
      await submit();
      if (early) form.name.set_value("B");
      else form.remove(cx, 0);
      await answer(0, write(everything.at(-1)));
      await settle();
      form.restore(cx);
      answers.job_save = write;
      const order = form.steps.map(({ name }: any) => name.value());
      await submit();
      expect([form.editing, disk[path].slice(disk[path].indexOf("## ")).trimEnd()]).toEqual(["", order.map(script).join("\n").trimEnd()]);
    }
  });

  test("a refusal that names a step goes to the one it was sent for, wherever that is by then", async () => {
    // the first is removed by then: the page stays where it is when that is the one it says
    for (const [said, there] of [[2, 1], [1, 2]]) {
      const { form } = await several();
      await press("job-edit");
      form.steps[2].text.set_value("Sum it up twice.");
      const keys = form.steps.map(({ key }: any) => key);
      const answer = hold("job_save");
      await submit();
      form.remove(cx, 0);
      form.choose(cx, keys[2]);
      await answer(0, new Error(`step ${said} (Prompt): it is too long`));
      await settle();
      expect([said, keys.indexOf(form.at)]).toEqual([said, there]);
    }
  });

  test("a copy of a step has its text as the note has it, not as the editor shows it", async () => {
    const path = "~/notes/jobs/a1.md";
    const disk = { [path]: "---\nid: a1\nschedule: manual\n---\n# A\n\n## Script\n```sh\nif a; then\n\tb\nfi\n```\n" };
    notes(disk);
    await jobs();
    await press("job-edit");
    await press("job-form-copy");
    expect(panel.form.steps[1].text.value()).toBe("if a; then\n b\nfi");
    await submit();
    expect(steps(disk[path])).toBe("if a; then\n\tb\nfi / if a; then\n\tb\nfi");
  });

  /**
   * One user at the steps of one note, for a while: each edit is one the form offers. What a section holds
   * that the form does not show has words of its own, so that it is told which are gone, twice or elsewhere.
   */
  async function editSteps(seed: number, ways: Record<string, number>) {
    let at = seed * 7919;
    const below = (n: number) => ((at = (Math.imul(at, 1103515245) + 12345) & 0x7fffffff), Math.floor((at / 0x80000000) * n));
    const one = <T>(list: readonly T[]): T => list[below(list.length)];
    const went = (way: string) => void (ways[way] = (ways[way] ?? 0) + 1);
    let words = 0;
    const word = (what: string) => `${what}-${++words}-`;

    const WORD: Record<string, string> = { script: one(["Script", "Script", "Check"]), prompt: "Prompt", "follow-up": "Follow-up", handoff: "Handoff" };
    /** A step as the user knows it, and the words around its command, which only the note shows. */
    type Known = { kind: string; name: string; text: string; around: string[] };
    const section = (kind: string, name = ""): string => {
      const head = `## ${WORD[kind]}${name && `: ${name}`}\n`;
      if (kind !== "script") return `${head}${one(["", "\n"])}${word("ask")}\n### More\n- ${word("item")}\n\n`;
      const command = `\`\`\`bash\n${word("run")}\n\`\`\`\n`;
      const open = one(["", `\`\`\`sh\n${word("half")}\n`]);
      const about = `${word("why")}\n`;
      return `${head}${about}${old && below(2) ? open : command}${open ? "" : `\n## Notes\n${word("mine")}\n`}\n`;
    };
    const old = below(2) === 0;
    const kinds = old ? one([["script", "prompt"], ["prompt", "script"], ["script", "prompt", "handoff"], ["handoff", "script", "prompt"], ["script"]]) : one([["script", "script"], ["script", "prompt", "follow-up"], ["prompt", "script", "script", "handoff"], ["prompt", "prompt", "script"]]);
    const front = "---\nid: a1\nschedule: manual\naccess: full\n# front-0-\n---\n# A\n\nintro-0-\n\n";
    const recent = one(["", "## Recent runs\nrecent-0-\n\n"]);
    const runsAt = old && below(4) === 0 ? below(kinds.length) : -1; // over which step an old note has its runs, -1 for under all
    const eol = one(["\n", "\n", "\r\n"]);
    const path = "~/notes/jobs/a1.md";
    const disk: Record<string, string> = { [path]: (front + kinds.map((kind, i) => (i === runsAt ? recent : "") + section(kind, old ? "" : `n${i}`)).join("") + (runsAt < 0 ? recent : "")).replaceAll("\n", eol) };
    if (old) went("old note");

    const RANK = ["script", "prompt", "follow-up", "handoff"];
    /** The steps of the note as they run, by a reading of its own; `rest`: what is in none. */
    const written = () => {
      const text = disk[path].replaceAll("\r\n", "\n");
      const found: (Known & { all: string })[] = [];
      let rest = "";
      for (const part of text.split(/^(?=## (?:Script|Check|Prompt|Follow-up|Handoff|Recent runs)\b)/m)) {
        const [, title, name = "", all] = /^## (Script|Check|Prompt|Follow-up|Handoff)(?:: (\S+))?\n([^]*)$/.exec(part) ?? [];
        if (!title) {
          rest += part;
          continue;
        }
        const kind = title === "Check" ? "script" : title.toLowerCase();
        const command = /^```.*\n([^]*?)^```/m.exec(all)?.[1] ?? "";
        const around = kind === "script" ? (all.match(/\b(?:why|mine|half)-\d+-/g) ?? []) : [];
        found.push({ kind, name, text: (kind === "script" ? command : all).trim(), around, all });
      }
      const plain = found.every(({ kind, name }, i) => !name && kind !== "follow-up" && found.findIndex((other) => other.kind === kind) === i);
      return { steps: plain ? found.sort((a, b) => RANK.indexOf(a.kind) - RANK.indexOf(b.kind)) : found, rest, text };
    };

    notes(disk);
    const write = answers.job_save;
    await jobs();
    panels = []; // nothing here is about what is drawn
    const { form } = panel;
    const log: string[] = [disk[path]];
    /** What is around the command of each step there is, or was. */
    let around = new Map<string, string[]>();
    const shown = (): Known[] => form.steps.map(({ key, kind, name, text }: any) => ({ kind, name: name.value().trim(), text: text.value().trim(), around: around.get(key) ?? [] }));
    const check = (steps: Known[]) => {
      const { steps: found, rest, text } = written();
      expect({ log, steps: found.map(({ all, ...step }) => step) }).toEqual({ log, steps });
      const hidden = [...steps.flatMap((step) => step.around), "front-0-", "intro-0-", ...(recent ? ["recent-0-"] : [])];
      expect({ log, twice: hidden.filter((one) => text.split(one).length !== 2) }).toEqual({ log, twice: [] });
      expect({ log, rest: rest.replace(/\n+/g, "\n") }).toEqual({ log, rest: (front + recent).replace(/\n+/g, "\n") });
      expect({ log, mixed: eol === "\r\n" && /[^\r]\n/.test(disk[path]) }).toEqual({ log, mixed: false });
    };
    const start = async () => {
      form.edit(cx, { id: "a1" }, []);
      await settle();
      // an old note with its runs over a step cannot be listed once it is none: the core has it so too
      if (runsAt >= 0 && !form.editing) return;
      const { steps } = written();
      around = new Map(form.steps.map(({ key }: any, i: number) => [key, steps[i].around]));
      expect({ log, shown: shown() }).toEqual({ log, shown: steps.map(({ all, ...step }) => step) });
    };
    await start();

    let removedAt = 0; // how many saves there were by then
    let saves = 0;
    let sending = false;
    const edit = () => {
      const { steps } = form;
      const i = below(steps.length || 1);
      const says = (kind: string) => word(kind === "script" ? "run" : "ask");
      const ways: Record<string, () => void> = {
        add: () => {
          const kind = one(addable(steps));
          if (!kind) return;
          form.add(cx, kind);
          form.steps[form.chosen()].text.set_value(says(kind));
        },
        remove: () => steps[i] && (form.remove(cx, i), (removedAt = sending ? -1 : saves)),
        undo: () => {
          if (!form.removed || steps.length >= 12) return;
          went(sending ? "undo during a save" : removedAt < 0 ? "undo after a save" : removedAt < saves ? "undo of one gone before a save" : "undo");
          form.restore(cx);
        },
        move: () => form.move(cx, i, one([-1, 1])),
        copy: () => steps[i] && steps[i].kind !== "handoff" && steps.length < 12 && form.duplicate(cx, i),
        rename: () => steps[i]?.name.set_value(one(["", `x${++words}`, `x${++words}`])),
        type: () => steps[i]?.text.set_value(says(steps[i].kind)),
      };
      const way = one(["add", "remove", "remove", "undo", "undo", "move", "move", "copy", "rename", "type", "type"]);
      ways[way]();
      log.push(`${sending ? "  while it is saved: " : ""}${way} ${i}: ${form.steps.map(({ kind, name, text }: any) => `${kind}:${name.value()}:${text.value().split("\n")[0]}`).join(" ")}`);
    };
    for (let turn = 0; turn < 8; turn++) {
      for (let n = below(5); n > 0; n--) edit();
      if (Object.keys(Note.formErrors(form.values())).length > 0) continue;
      const [sent, before] = [shown(), written()];
      const count = everything.length;
      const answer = hold("job_save");
      form.submit(cx);
      await settle();
      const command = everything.slice(count).find(({ type }) => type === "job_save");
      if (command) {
        sending = true;
        for (let n = below(4); n > 0; n--) edit();
        const refused = below(4) === 0;
        log.push(refused ? "refused" : "saved");
        await answer(0, refused ? new Error("the disk is full") : write(command));
        await settle();
        sending = false;
        if (refused) {
          went("refused");
          expect({ log, text: written().text, sending: form.sending }).toEqual({ log, text: before.text, sending: false });
          continue;
        }
        saves++;
        went("saved");
        const names = (steps: Known[]) => steps.flatMap((step) => step.around);
        if (names(sent).join() !== names(before.steps).filter((one) => names(sent).includes(one)).join()) went("order changed");
        if (sent.some(({ text }, i) => text && sent.findIndex((other) => other.text === text) < i)) went("copy saved");
        if (before.steps.some((step) => !step.text && sent.some(({ text, around }) => text && around.join() === step.around.join()))) went("idle script written");
      }
      check(sent);
      expect({ log, released: form.steps.some(({ name, text }: any) => name.released || text.released) }).toEqual({ log, released: false });
      if (form.editing) continue;
      went("saved and closed");
      await start();
      if (!form.editing) break;
    }
    form.stop();
  }

  test("whatever is done to the steps, and however its saves are answered, a note keeps all that was not touched, once and where it was", async () => {
    const ways: Record<string, number> = {};
    for (let seed = 1; seed <= Number(process.env.JOB_FORM_SEEDS ?? 160); seed++) await editSteps(seed, ways);
    // each way was gone, and often
    for (const way of ["old note", "undo", "undo after a save", "undo during a save", "undo of one gone before a save", "idle script written", "copy saved", "order changed", "refused", "saved", "saved and closed"]) expect([way, (ways[way] ?? 0) >= 5 || ways]).toEqual([way, true]);
  }, 60_000);

  test("a run's output is the one that was opened last, though another job has a run of that name", async () => {
    answers = { job_runs: { runs: RUNS } };
    const answer = hold("job_run_report");
    await jobs();
    await press("job-last");
    await row("Digest, Failed");
    await press("job-last");
    expect([panel.run, everything.filter((one) => one.type === "job_run_report").map((one) => one.job)]).toEqual(["r2", ["a1", "a3"]]);
    await answer(1, { summary: "Of the digest" });
    await answer(0, { summary: "Of the review" });
    expect([texts().includes("Of the digest"), texts().includes("Of the review")]).toEqual([true, false]);
  });

  test("a note without an id of its own is only opened: a command by its id is another job's, or everyone's", async () => {
    const copy = "id a1 is also used by morning.md: give this note its own id";
    const items = [job("a1", "Morning review"), job("a1", "Morning copy", { broken: true, error: copy, needs_you: ["Two"] }), job("", "Nameless", { error: "id: missing" }), job("", "Nameless", { broken: true, error: "id: missing" }), job("a4", "Unreadable", { broken: true, error: "schedule: no" }), job("a1", "Unmarked copy")];
    const paths = items.map((_, i) => `~/notes/jobs/${i}.md`);
    answers = { job_list: { jobs: items.map(({ id, name }, i) => ({ id, name, path: paths[i] })) } };
    const at = [["copy", 0, 1, copy], ["nameless", 0, 2, "id: missing"], ["nameless", 1, 3, "id: missing"], ["unreadable", 0, 4, "schedule: no"], ["unmarked", 0, 5, ""]] as const;
    for (const [query, nth, place, why] of at) {
      await jobs({}, { jobs: { ...VIEWS().jobs, items } });
      panel.search.set_value(query === "copy" ? "morning copy" : query);
      last(draw().filter((one) => one.component === "Row" && last(one, "label") && last(one, "on_click"))[nth], "on_click")({}, cx);
      await settle();
      expect(draw().filter((one) => one.component === "Row" && last(one, "selected")).length).toBe(1);
      const pressable = draw().filter((one) => ["Button", "IconButton", "Switch", "Tabs"].includes(one.component)).map((one) => one.args[0]);
      expect(pressable.filter((id) => !/^jobs-|^job-form-/.test(id))).toEqual(["job-fix"]);
      expect(texts().some((text) => text.startsWith("Its note "))).toBe(true);
      if (why) expect(texts()).toContain(why);
      sent.length = 0;
      await press("job-fix");
      expect(sent).toEqual([{ type: "job_list" }, { type: "open_file", path: paths[place] }]);
    }
    // the one that has the id keeps its controls: the core finds it by that id
    await jobs({}, { jobs: { ...VIEWS().jobs, items } });
    take();
    await press("job-pause");
    expect(take()).toEqual([{ type: "jobs_pause", job: "a1" }]);
    // the core's list moved meanwhile: no note is better than another one
    await row("Unreadable, Invalid note");
    answers.job_list = { jobs: [{ id: "a4", name: "Another", path: "x" }] };
    await press("job-fix");
    expect([take(), toasts]).toEqual([[{ type: "job_list" }], ["The notes changed meanwhile. Choose the job again."]]);
  });

  test("a run that goes on can be stopped though its note is not right, by an id that is its own", async () => {
    const broken = { broken: true, running: true, error: "schedule: no" };
    const items = [job("a4", "Unreadable", broken), job("a5", "Idle", { ...broken, running: false }), job("", "Nameless", broken), job("a6", "First", broken), job("a6", "Second", broken)];
    // another machine's job may have the id: it is no twin of this one
    await jobs({}, { jobs: { ...VIEWS().jobs, items, remote: [job("a4", "Elsewhere", { machine: 2 })] } });
    const offered = () => draw().filter((one) => ["Button", "IconButton", "Switch", "Tabs"].includes(one.component) && /^job-(?!form-)/.test(one.args[0])).map((one) => one.args[0]);
    await row("Unreadable, Running");
    expect([offered(), texts().includes("schedule: no")]).toEqual([["job-stop", "job-fix"], true]);
    take();
    await press("job-stop");
    expect(take()).toEqual([{ type: "job_stop", job: "a4" }]);
    for (const label of ["Idle, Invalid note", "Nameless, Running", "First, Running", "Second, Running"]) {
      await row(label);
      expect([label, offered()]).toEqual([label, ["job-fix"]]);
    }
  });

  test("a draft outlives what closes the page under it", async () => {
    await open(Jobs, {}, { navigation: { left_tab: "all_jobs" } });
    await press("jobs-new");
    panel.form.name.set_value("Half a job");
    slice("navigation", { left_tab: "sessions" });
    expect(isClosed()).toBe(false);
    panel.form.overlay.close();
    expect(isClosed()).toBe(true);
  });

  // It asks before it closes, and lets the core quit or not: what it goes by is told by the form alone.
  test("the window knows of a form that is open, and whether something would be lost with it", async () => {
    const { form, path } = await editable();
    const told = () => store.getState().ui.job_form ?? null;
    expect(told()).toBe(null);
    await press("job-edit");
    expect(told()).toBe("edit");
    form.steps[0].text.set_value("Two");
    await settle();
    expect(told()).toBe("edit unsaved");
    slice("navigation", { left_tab: "sessions" });
    setUi({ jobs_open: false });
    await settle();
    expect(told()).toBe("edit unsaved"); // its page is closed, and it is kept
    setUi({ job_form: "edit unsaved, given up" }); // (the window, for a quit)
    form.steps[0].text.set_value("Two!");
    await settle();
    expect(told()).toBe("edit unsaved");
    form.steps[0].text.set_value("Two");
    setUi({ jobs_open: true });
    const answer = hold("job_save");
    await press("job-form-save");
    form.steps[0].text.set_value("One"); // (as it was: what becomes of the save is not known yet)
    await settle();
    expect(told()).toBe("edit unsaved");
    form.steps[0].text.set_value("Two");
    await answer(0, { path });
    await settle();
    expect(told()).toBe(null);

    await press("jobs-new");
    expect(told()).toBe("new");
    form.name.set_value("Half a job");
    await settle();
    expect(told()).toBe("new unsaved");
    form.name.set_value("");
    await settle();
    expect(told()).toBe("new");
    await cancel(form.overlay);
    expect(told()).toBe(null);
  });

  test("the core's job_sheet: a new job of whom it says, the edit of one, and the end of either after its own question", async () => {
    const { form } = await editable();
    let n = 0;
    const sheet = async (ask: any) => (setUi({ job_sheet: { job: "", owner: "", ...ask, n: ++n } }), settle());
    for (const [owner, has] of [["atlas", "atlas"], ["~/work/deckhand", "~/work/deckhand"], ["none", "none"]]) {
      await sheet({ open: true, owner });
      expect([form.overlay.shown, form.owner.value()]).toEqual([true, has]);
      const closed = last(named("FormModal", form.overlay)[0], "on_close");
      await sheet({ open: false });
      expect(form.overlay.shown).toBe(false);
      closed(false, cx); // (as the kit does then)
      await settle();
    }
    // (a note that cannot be read is listed without an id)
    const { items } = store.getState().jobs;
    slice("jobs", { items: [job("", "Broken"), ...items] });
    await sheet({ open: true });
    expect([form.overlay.shown, form.editing]).toEqual([true, ""]);
    await cancel(form.overlay);
    slice("jobs", { items });
    await sheet({ open: true, job: "a1" });
    expect([form.editing, panel.chosen]).toEqual(["0:a1", "0:a1"]);
    form.steps[0].text.set_value("Two");
    // a draft is in the way, also while its page is closed
    setUi({ jobs_open: false });
    slice("navigation", { left_tab: "sessions" });
    await sheet({ open: false });
    await discard(false);
    expect([form.editing, form.steps[0].text.value()]).toEqual(["0:a1", "Two"]);
    await sheet({ open: false });
    await discard(true);
    expect(form.editing).toBe("");
    // what was asked before is not asked again by a change of something else
    slice("jobs", { unread: 0 });
    await settle();
    expect(form.is_open()).toBe(false);
  });

  test("the core's own way to a new job opens the form once", async () => {
    await open(Jobs, {}, { navigation: { focus_widget: "jobs", focus_target: "new", left_tab: "jobs" } });
    expect(panel.form.overlay.shown).toBe(true);
    panel.form.overlay.shown = false;
    slice("jobs", { unread: 0 });
    expect(panel.form.overlay.shown).toBe(false);
  });

  test("each time the core asks for a new job there is a form, also after one was left", async () => {
    const core = desk();
    await jobs({}, {});
    const { overlay } = panel.form;
    for (const leave of [
      () => cancel(overlay),
      async () => {
        const close = last(named("FormModal", overlay)[0], "on_close");
        overlay.commit();
        close(true, cx);
        return settle();
      },
    ]) {
      await core({ type: "set_focus", widget: "jobs:new" });
      expect(overlay.shown).toBe(true);
      sent.length = 0;
      await leave();
      expect([overlay.shown, sent, isClosed()]).toEqual([false, [{ type: "set_focus", widget: "" }], false]);
      slice("jobs", { unread: 0 });
      expect(overlay.shown).toBe(false);
    }
    // a form the user opened has no focus of the core's to give back
    await press("jobs-new");
    sent.length = 0;
    await cancel(overlay);
    expect(sent).toEqual([]);
  });

  test("the answer about an owner closes the question it is of", async () => {
    const answer = hold("job_owner_reassign");
    await jobs();
    await press("job-owner");
    await modal("FormModal", "on_submit");
    await cancel(panel.reassign);
    await press("job-owner");
    await answer(0, {});
    expect(panel.reassign.shown).toBe(true);
    await modal("FormModal", "on_submit");
    await answer(1, {});
    expect(panel.reassign.shown).toBe(false);
  });

  test("a job changes its owner", async () => {
    await jobs();
    await press("job-owner");
    const dialog = all({ drawn: named("FormModal")[0] });
    expect(dialog.filter((one) => one.component === "Text").map((one) => one.args[0])).toEqual(expect.arrayContaining(["Morning review", "deckhand", "New owner"]));
    expect([panel.newOwner.value(), panel.newOwner.options.map((one: any) => one.label)]).toEqual(["1", ["Standalone", "Atlas", "Chats", "deckhand"]]);
    await modal("FormModal", "on_submit");
    await press("job-owner");
    panel.newOwner.set_value("atlas");
    await modal("FormModal", "on_submit");
    expect(take()).toEqual([{ type: "job_owner_reassign", job: "a1", project_id: 1 }, { type: "job_owner_reassign", job: "a1", owner: "atlas" }]);
  });

  test("no state and no id is in two places, whatever is shown", async () => {
    answers = { job_runs: { runs: RUNS }, job_run_report: { summary: "x" } };
    await jobs();
    await press("jobs-new");
    for (const label of ["Morning review, Needs you", "Benchmark, Running", "Disk check, Passed"]) {
      await row(label);
      for (const tab of [0, 1]) {
        panel.tab = tab;
        expect([label, tab, sameStateTwice(), sameIdTwice()]).toEqual([label, tab, [], []]);
      }
    }
    await jobs({}, { jobs: {} });
    expect(texts()).toContain("No jobs yet");
    expect(sameIdTwice()).toEqual([]);
  });

  test("with no folder for jobs there is no place for one: the page goes to the setup, and offers none", async () => {
    // Jobs can have a folder of its own, and then needs no main one
    const main = (value?: string) => ({ items: [{ id: "main_folder", ...(value !== undefined && { value }) }] });
    await jobs({}, { jobs: { no_folder: false }, settings: main("") });
    expect(texts()).toContain("No jobs yet");
    const has = (id: string) => draw().some((one) => one.args[0] === id);
    expect(has("jobs-new")).toBe(true);
    // a released core does not say: then by the main folder, as far as that is known
    for (const [value, shown] of [[undefined, true], ["/Users/me/Deckhand", true], ["", false]] as const) {
      await jobs({}, { jobs: {}, settings: main(value) });
      expect([value, has("jobs-new"), texts().includes("No jobs yet")]).toEqual([value, shown, shown]);
    }
    await jobs({}, { jobs: { no_folder: true } });
    expect(texts()).not.toContain("No jobs yet");
    expect(has("jobs-new")).toBe(false);
    await press("jobs-setup");
    panel.create(cx); // from the palette
    expect([take(), panel.form.overlay.is_open()]).toEqual([[{ type: "setup_sheet", open: true }, { type: "setup_sheet", open: true }], false]);
  });
});

describe("a job's note", () => {
  test("its hash is the core's: FNV-1a over its bytes", () => {
    // the published values of the 64-bit FNV-1a
    expect(["", "a", "foobar"].map(Note.noteHash)).toEqual(["cbf29ce484222325", "af63dc4c8601ec8c", "85944171f73967e8"]);
    expect(Note.noteHash("é")).not.toBe(Note.noteHash("e"));
  });

  test("the form changes the lines of what it changed, and leaves the rest", () => {
    const notes = ["---\nid: x\nmodel: 'a/b' # why\ntouches: [src, \"a b\"]\n---\n\n# X\n\nWords.\n\n## Prompt\nGo.\n\n## Recent runs\n- one\n", "---\r\nid: y\r\n---\r\n# Y\r\n\r\n## Prompt\r\nWrite it.\r\n", "---\nid: z\n---\n"];
    const other = { name: "Another: name", schedule: "at 2027-01-31 09:00", model: "p/m", touches: "src, docs", timeout: "20m", enabled: "false", hours: "07-22", for_project: "atlas" };
    for (const text of notes) {
      const { form } = Note.readNote(text);
      expect(Note.writeNote(text, form)).toBe(text);
      const written = Note.writeNote(text, { ...form, ...other });
      expect(Note.readNote(written).form).toEqual({ ...form, ...other });
      expect(written.includes("\r\n")).toBe(text.includes("\r\n"));
      expect([written.includes(text.match(/id: \w/)![0]), written.includes("- one")]).toEqual([true, text.includes("- one")]);
    }
  });

  test("schedules, as the core takes them", () => {
    const good = ["manual", "every 1m", "every 90s", "every 2h", "every 1d", "at 2028-02-29 09:00", "0 7 * * 1-5", "*/15 * * * *", "0,30 8-18/2 1 1,6 7"];
    const bad = ["", "every 59s", "every", "every 2w", "at 2027-02-29 09:00", "at 2027-01-01", "at 2027-01-01 24:00", "* * * *", "60 * * * *", "0 24 * * *", "0 0 0 * *", "0 0 * 13 *", "0 0 * * 8", "5-1 * * * *", "*/0 * * * *", "a * * * *"];
    expect(good.filter((one) => Note.scheduleError(one))).toEqual([]);
    expect(bad.filter((one) => !Note.scheduleError(one))).toEqual([]);
  });

  test("what a form may hold", () => {
    const form = { ...Note.BLANK, name: "A", steps: [Note.newStep("prompt", "B")] };
    expect(Note.formErrors(form)).toEqual({});
    for (const [key, value] of Object.entries({ model: "a/b:high", handoff_model: "a/b/c", hours: "07-22", max_sessions: "20", script_timeout: "5m" })) expect(Note.formErrors({ ...form, [key]: value })).toEqual({});
    const bad: any = { model: "opus", handoff_model: "-a/b", hours: "7-24", max_sessions: "21", script_timeout: "5", name: " ", steps: [Note.newStep("prompt", "x\n## Script\ny")], schedule: "soon", timeout: "20", max_turns: "0", max_cost: "-1", folder: "work" };
    for (const [key, value] of Object.entries(bad)) expect(Object.keys(Note.formErrors({ ...form, [key]: value }))).toEqual([key]);
  });
});

// ---- Atlas ----

describe("Atlas opens and closes", () => {
  test("for each that asks for one of its pages, on that page", async () => {
    const asks: [any, any, any, string][] = [
      [{ atlas_open: true }, {}, {}, "inbox"],
      [{ atlas_open: true, atlas_tab: "log" }, {}, {}, "log"],
      [{ atlas_open: true, atlas_tab: "no such tab" }, {}, {}, "inbox"],
      [{}, { focus_widget: "atlas" }, {}, "inbox"],
      [{}, { focus_widget: "atlas", focus_target: "inbox" }, {}, "inbox"],
      [{}, { focus_widget: "atlas", focus_target: "memory" }, {}, "memory"],
      [{}, { focus_widget: "atlas", focus_target: "log" }, {}, "log"],
    ];
    for (const [ui, navigation, atlas, shown] of asks) {
      await open(Atlas, ui, { navigation, atlas: { ...VIEWS().atlas, ...atlas } });
      expect([ui, navigation, page()]).toEqual([ui, navigation, shown]);
      await press("atlas-back");
      // the core does as it was told
      slice("navigation", { focus_widget: "", focus_target: undefined, left_tab: "sessions" });
      slice("atlas", { open: false });
      await settle();
      expect(page()).toBe("");
    }
  });

  test("Services, Fleet and Usage are not its pages: it does not open for them", async () => {
    expect(TABS.map(([, name]: string[]) => name)).toEqual(["Inbox", "Memory", "Activity & Audit"]);
    for (const navigation of [{ focus_widget: "fleet" }, { focus_widget: "usage" }, { focus_widget: "services" }, { left_tab: "services" }]) {
      await open(Atlas, {}, { navigation });
      expect([navigation, isClosed(), everything]).toEqual([navigation, true, []]);
    }
    // nor does it go for a window over it, where it is open
    for (const focus_widget of ["fleet", "usage"]) {
      await open(Atlas, { atlas_open: true, atlas_tab: "log" }, { navigation: {} });
      everything.length = 0;
      slice("navigation", { focus_widget });
      await settle();
      expect([focus_widget, page(), everything]).toEqual([focus_widget, "log", []]);
    }
  });

  test("closing takes back only what is there to take back", async () => {
    await open(Atlas, { atlas_open: true }, { navigation: { focus_widget: "palette" } });
    await press("atlas-back");
    expect(everything).toEqual([]);
    await open(Atlas, {}, { navigation: { focus_widget: "atlas", focus_target: "inbox" }, atlas: { ...VIEWS().atlas, open: true } });
    await press("atlas-back");
    expect(everything).toEqual([{ type: "set_focus", widget: "" }, { type: "set_home", open: false }]);
  });

  test("the last that asked chooses the page, and the core's focus follows it", async () => {
    const told = async (focus_target: string) => (slice("navigation", { focus_widget: "atlas", focus_target }), settle());
    await open(Atlas, {}, { navigation: { focus_widget: "atlas", focus_target: "inbox" } });
    await go("memory");
    expect([page(), sent.splice(0)]).toEqual(["memory", [{ type: "set_focus", widget: "atlas:memory" }]]);
    await go("log");
    await told("memory"); // its own, told late
    expect(page()).toBe("log");
    await told("log");
    expect([page(), sent.splice(0)]).toEqual(["log", [{ type: "set_focus", widget: "atlas:log" }]]);
    await told("inbox"); // the user's, from the menu
    expect(page()).toBe("inbox");
    setUi({ atlas_tab: "memory" });
    await settle();
    expect(page()).toBe("memory");
  });

  test("the keyboard that is another's is not taken", async () => {
    await open(Atlas, { atlas_open: true }, { navigation: { focus_widget: "palette" } });
    expect(everything).toEqual([]);
  });

  test("Home is its chat, whatever page was there before; a page shows when it is asked for", async () => {
    await open(Atlas, {}, { atlas: { ...VIEWS().atlas, open: true } });
    expect([page(), everything]).toEqual(["", []]); // ⌘J: nothing takes the keyboard from its terminal
    setUi({ atlas_open: true });
    await settle();
    expect(page()).toBe("inbox");
    await go("chat");
    expect(everything.at(-1)).toEqual({ type: "set_home", open: true });
    slice("navigation", { focus_widget: "" });
    await settle();
    expect([page(), store.getState().atlas.open]).toEqual(["", true]);
    for (const [atlas_open, shown] of [[true, "inbox"], [false, ""]]) {
      setUi({ atlas_open });
      await settle();
      expect(page()).toBe(shown);
    }
    slice("atlas", { open: false });
    setUi({ atlas_open: true, atlas_tab: "memory" });
    await settle();
    expect(page()).toBe("memory");
    slice("atlas", { open: true }); // ⌘J, over a page that is there without Home
    slice("navigation", { focus_widget: "" });
    await settle();
    expect([page(), store.getState().ui.atlas_open]).toEqual(["", false]);
  });

  test("the tab the core keeps for a page is that page, and its chat is there without it", async () => {
    // home_ensure_pinned_tabs, src/core/home.odin: the names are the core's
    const CORE_HOME = read(`${CORE}home.odin`);
    for (const [, name] of TABS) expect(CORE_HOME).toContain(`return "${name}"`);
    const front = async (active_tab: number) => {
      slice("sessions", { open: [{ id: 4, title: "Fix the sidebar" }, { id: 9, home: true, active_tab }] });
      await settle();
    };
    const tabs = { items: [{ id: 91, session: 9, kind: "pi", title: "Atlas" }, ...TABS.map(([, title]: string[], i: number) => ({ id: 92 + i, session: 9, kind: "atlas_view", title })), { id: 99, session: 9, kind: "shell", title: "zsh" }] };
    await open(Atlas, {}, { tabs, atlas: { ...VIEWS().atlas, open: true }, sessions: { ...VIEWS().sessions, current: 9 } });
    await front(91);
    for (const [i, [id]] of TABS.entries()) {
      await front(92 + i); // ⌘2, or the next tab
      expect(page()).toBe(id);
    }
    everything.length = 0;
    await front(99);
    expect([page(), everything.filter((one) => one.type === "focus_tab")]).toEqual(["", []]);
    // a page over that shell, and Chat is the chat, not the shell under the page
    setUi({ atlas_open: true, atlas_tab: "log" });
    await settle();
    expect(page()).toBe("log");
    await go("chat");
    expect([page(), everything.filter((one) => one.type === "focus_tab")]).toEqual(["", [{ type: "focus_tab", tab_id: 91 }]]);
    // back to the chat from such a tab: the core would show nothing of its own
    await front(93);
    everything.length = 0;
    await go("chat");
    expect(everything).toContainEqual({ type: "focus_tab", tab_id: 91 });
    await front(91);
    expect(page()).toBe("");
    // a notification's way to a tab that is not a page, also the one that was left in front, and with a page over the
    // work: that tab. (⌘J and the Atlas button ask for the chat's own: `Does::AtlasChat`.)
    for (const [left, atlas_open] of [[99, false], [99, true], [91, true]] as const) {
      await front(left);
      slice("atlas", { open: false });
      setUi({ atlas_open });
      await settle();
      everything.length = 0;
      slice("atlas", { open: true });
      await front(99);
      expect([left, page(), everything.filter((one) => one.type === "focus_tab")]).toEqual([left, "", []]);
    }
    // away with a page in front, and ⌘J: the chat; to a page's tab from elsewhere: that page
    await front(92);
    slice("atlas", { open: false });
    await settle();
    everything.length = 0;
    slice("atlas", { open: true });
    await settle();
    expect([page(), everything.at(-1)]).toEqual(["", { type: "focus_tab", tab_id: 91 }]);
    await front(91);
    slice("atlas", { open: false });
    await settle();
    slice("atlas", { open: true });
    await front(93);
    expect(page()).toBe("memory");
  });

  test("the core's way to the chat never shows the page, before Home is there or after", async () => {
    await open(Atlas, {}, { navigation: { focus_widget: "atlas", focus_target: "chat" } });
    expect([page(), everything]).toEqual(["", [{ type: "set_focus", widget: "" }, { type: "set_home", open: true }]]);
    slice("atlas", { open: true });
    await settle();
    slice("navigation", { focus_widget: "", focus_target: undefined });
    await settle();
    expect(page()).toBe("");
  });

  test("⌘J is the chat each time, and goes back; its bar and the core have ways from a page to it", async () => {
    const ways: [string, (core: any) => any][] = [["its bar", () => go("chat")], ["the core's way", (core) => core({ type: "set_focus", widget: "atlas:chat" })]];
    for (const [way, chat] of ways) {
      const core = desk();
      const there = () => [page(), store.getState().atlas.open, store.getState().navigation.focus_widget];
      await open(Atlas);
      for (let i = 0; i < 2; i++) {
        await core({ type: "set_home", open: true });
        expect([way, there()]).toEqual([way, ["", true, ""]]);
        setUi({ atlas_open: true });
        await settle();
        expect([way, there()]).toEqual([way, ["inbox", true, "atlas"]]);
        await chat(core);
        expect([way, there()]).toEqual([way, ["", true, ""]]);
        await core({ type: "set_home", open: false });
        expect([way, there()]).toEqual([way, ["", false, ""]]);
      }
    }
  });

  test("a page opened from its bar goes with Home, also when no session comes after it", async () => {
    for (const current of [0, 9]) {
      await open(Atlas, {}, { atlas: { ...VIEWS().atlas, open: true }, sessions: { current: 9, open: [{ id: 9, home: true }] } });
      setUi({ atlas_open: true, atlas_tab: "memory" });
      await settle();
      expect([page(), store.getState().ui.atlas_open]).toEqual(["memory", true]);
      slice("atlas", { open: false });
      slice("sessions", { current });
      slice("navigation", { focus_widget: "", focus_target: undefined });
      await settle();
      expect([current, page(), store.getState().ui.atlas_open]).toEqual([current, "", false]);
      slice("atlas", { open: true });
      await settle();
      expect(page()).toBe("");
    }
  });

  test("a chat that does not start is said, and the page is not lost", async () => {
    answers = { set_home: new Error("no pi") };
    await open(Atlas, { atlas_open: true, atlas_tab: "memory" });
    await go("chat");
    expect([page(), toasts]).toEqual(["memory", ["no pi"]]);
  });

  test("no state and no id is in two places on any page, through every switch", async () => {
    await atlas("inbox");
    for (const id of ["inbox", "memory", "log", "memory", "inbox", "log", "inbox", "log"]) {
      await go(id);
      expect([id, page(), sameStateTwice(), sameIdTwice()]).toEqual([id, id, [], []]);
    }
    expect(texts()).toContain("Two copies of the notes");
    await services();
    expect([sameStateTwice(), sameIdTwice()]).toEqual([[], []]);
  });

  test("whatever is pressed on any page is a command the core has", async () => {
    answers = { memory_timeline: { scopes: [{ scope: "atlas", project_id: 0, pending_count: 1, label: "Atlas" }, { scope: "/gone", project_id: 0, pending_count: 2, label: "gone" }], total_pending: 3 }, memory_search: { total: 0, hits: [] } };
    for (const show of [...TABS.map(([id]: string[]) => () => atlas(id)), () => services()]) {
      await show();
      const ids = draw().filter((one) => ["Button", "IconButton"].includes(one.component)).map((one) => one.args[0]);
      expect(ids.length).toBeGreaterThan(2);
      for (const button of ids) {
        await show();
        if (last(control(button), "disabled") !== true) await press(button);
        for (const one of named("ConfirmModal")) if (one.args[0].shown) await modal("ConfirmModal", "on_confirm");
      }
    }
    expect(new Set(everything.map((one) => one.type)).size).toBeGreaterThan(15);
  });
});

describe("Jobs, Services and Atlas over the same window", () => {
  /** All of them, as they are in the window: Atlas above Services above Jobs. */
  async function pages(ui: any = {}) {
    const core = desk();
    await open(Jobs, ui);
    const jobs = panel;
    await add(Services);
    const under = panel;
    await add(Atlas);
    const atlas = panel;
    /** What is on screen, the one on top last. */
    const seen = () => {
      const shown = [[jobs, "jobs"], [under, "services"]].filter(([one]) => ((panel = one), !isClosed())).map(([, name]) => name);
      panel = atlas;
      return [...shown, ...(isClosed() ? [] : [page()])].join(" under ");
    };
    /** The form that the core's way to a new job opened. */
    const leave = async () => {
      panel = jobs;
      if (jobs.form.overlay.shown) await cancel(jobs.form.overlay);
      panel = atlas;
    };
    return { core, seen, leave };
  }
  const JOBS = { type: "set_left_tab", tab: "all_jobs", keep_layout: true };
  const SERVICES = { type: "set_left_tab", tab: "services", keep_layout: true };

  test("from every page of Atlas, the core's way to Jobs or Services shows that, and closing it shows none", async () => {
    for (const [id] of TABS) {
      for (const [way, there] of [[JOBS, "jobs"], [{ type: "set_left_tab", tab: "jobs" }, "jobs"], [{ type: "set_focus", widget: "jobs:new" }, "jobs"], [SERVICES, "services"]] as const) {
        const { core, seen, leave } = await pages({ atlas_open: true });
        await go(id);
        expect([id, seen()]).toEqual([id, id]);
        await core(way);
        expect([id, way, seen(), store.getState().ui.atlas_open]).toEqual([id, way, there, false]);
        await leave();
        await core({ type: "set_left_tab", tab: "sessions" });
        expect([id, way, seen()]).toEqual([id, way, ""]);
      }
    }
  });

  test("a page over Jobs or Services does not leave that under it", async () => {
    const asks: [string, (core: any) => any][] = [
      ["memory", (core) => core({ type: "set_focus", widget: "atlas:memory" })],
      ["", (core) => core({ type: "set_home", open: true })],
      // the keyboard is the palette's, and Atlas does not take it
      ["inbox", async (core) => (await core({ type: "set_focus", widget: "palette" }), setUi({ atlas_open: true, atlas_tab: "inbox" }), settle())],
      ["log", async () => (setUi({ atlas_open: true, atlas_tab: "log" }), settle())],
    ];
    for (const [id, ask] of asks) {
      for (const [ui, way, there] of [[{ jobs_open: true }, JOBS, "jobs"], [{}, JOBS, "jobs"], [{}, SERVICES, "services"]] as const) {
        const { core, seen } = await pages(ui);
        if (!("jobs_open" in ui)) await core(way);
        expect(seen()).toBe(there);
        await ask(core);
        expect([id, ui, seen(), !!store.getState().ui.jobs_open]).toEqual([id, ui, id, false]);
        // the same way back works again: the core has something to change
        await core(way);
        expect([id, ui, seen()]).toEqual([id, ui, there]);
      }
    }
    for (const ui of [{ jobs_open: true }, {}]) {
      const { core, seen } = await pages(ui);
      if (!ui.jobs_open) await core(JOBS);
      await core(SERVICES);
      expect([ui, seen()]).toEqual([ui, "services"]);
      await core(JOBS);
      expect([ui, seen()]).toEqual([ui, "jobs"]);
    }
  });

  test("a focus the core gave to a new job is not taken back by a page that had asked for its own", async () => {
    answers.set_focus = () => new Promise(() => {}); // Atlas's claim is on its way
    await atlas("memory");
    slice("navigation", { focus_widget: "jobs", focus_target: "new", left_tab: "jobs" });
    await settle();
    expect([isClosed(), everything]).toEqual([true, [{ type: "set_focus", widget: "atlas:memory" }]]);
  });

  test("Fleet and Usage are over Jobs, which stays as it is", async () => {
    for (const widget of ["fleet", "usage"]) {
      const { core, seen } = await pages({ jobs_open: true });
      await core({ type: "set_focus", widget });
      expect([widget, seen(), store.getState().ui.jobs_open]).toEqual([widget, "jobs", true]);
    }
  });

  test("a panel's way to Jobs, then Atlas's chat: neither is over its terminal", async () => {
    for (const home of [false, true]) {
      const { core, seen } = await pages({ atlas_open: true });
      if (home) await go("chat");
      setUi({ atlas_open: true });
      await settle();
      await press("atlas-back");
      setUi({ jobs_open: true });
      await settle();
      expect([seen(), store.getState().ui.jobs_open]).toEqual(["jobs", true]);
      await core({ type: "set_focus", widget: "atlas:chat" });
      expect([seen(), store.getState().atlas.open, store.getState().ui.jobs_open, store.getState().ui.atlas_open]).toEqual(["", true, false, false]);
      await core(JOBS);
      expect(seen()).toBe("jobs");
      await core({ type: "set_focus", widget: "atlas:chat" });
      expect(seen()).toBe("");
    }
  });
});

const atlasWidth = (width: number) => last(draw().find((one) => last(one, "id") === "atlas-bar")!, "on_size_change")({ width }, cx);

describe("Inbox", () => {
  test("compact Inbox keeps the review open across status and resize", async () => {
    await atlas("inbox");
    atlasWidth(366);
    expect([!!control("inbox-undo"), !!control("atlas-restart")]).toEqual([true, false]);
    await press("proposal-read-p1");
    await press("inbox-status");
    expect([!!control("inbox-undo"), !!control("atlas-restart")]).toEqual([false, true]);
    await press("inbox-back");
    expect(texts()).toContain("+ lint");
    atlasWidth(825);
    expect([!!control("inbox-undo"), !!control("atlas-restart")]).toEqual([true, true]);
    expect(take()).toEqual([]);
  });

  test("reject names the mod and confirms before disabling it; Cancel changes nothing", async () => {
    await atlas("inbox");
    await press("mod-off-tidy");
    expect(take()).toEqual([]);
    const question = named("ConfirmModal").find((one) => one.args[0].shown)!;
    expect(question.args[2]).toContain("Tidy (tidy)");
    expect(question.args[2]).toContain("approval");
    question.args[0].close();
    last(question, "on_close")(false, cx);
    await settle();
    expect(take()).toEqual([]);
    await press("mod-off-tidy");
    slice("atlas", { mods: { items: [{ ...VIEWS().atlas.mods.items[0], hash: "replacement" }] } });
    await modal("ConfirmModal", "on_confirm");
    expect(take()).toEqual([]);
    expect(toasts).toContain("The mod changed. Review it again.");
    question.args[0].close();
    last(question, "on_close")(true, cx);
    expect(last(control("mod-link-tidy"), "label")).toContain("Settings");
    await press("mod-link-tidy");
    expect([isClosed(), everything.at(-1)]).toEqual([true, { type: "set_focus", widget: "settings_mods" }]);
  });

  test("Atlas's status and safety, and each thing that waits", async () => {
    await atlas("inbox");
    expect(texts()).toEqual(expect.arrayContaining(["Its chat is open", "opus", "Balanced", "Run the linter", "notes", "bench", "Tidy", "codex · install"]));
    expect(texts()).not.toContain("native");
    expect(control("atlas-tabs").args[2]).toEqual([0, 6, 0, 0]);
    await press("atlas-restart");
    await press("inbox-undo");
    await press("draft-use-notes");
    await press("draft-archive-notes");
    await press("mod-off-tidy");
    await modal("ConfirmModal", "on_confirm");
    await press("rule-use-o1");
    await press("rule-remove-o1");
    expect(take()).toEqual([
      { type: "restart_session", session: 9, tab_id: 91 }, { type: "ledger_undo", change_id: 12 }, { type: "skill_graduate", name: "notes", expected_version: 2 }, { type: "skill_write", op: "archive", name: "notes", expected_version: 2 },
      { type: "mod_disable", id: "tidy" }, { type: "harness_overlay_approve", overlay_id: "o1" }, { type: "harness_overlay_remove", overlay_id: "o1" },
    ]);
    slice("atlas", { inbox: { items: [] }, mods: {}, undo: {} });
    slice("settings", { skills: [], harness_overlays: [] });
    expect(texts()).toContain("No pending reviews");
  });

  test("a, d and x answer the proposal that is read, and only that one", async () => {
    await atlas("inbox");
    const key = async (keystroke: string) => {
      last(draw().find((one) => last(one, "on_key_down"))!, "on_key_down")({ keystroke }, cx);
      await settle();
    };
    for (const one of ["a", "d", "x"]) await key(one);
    expect(take()).toEqual([]);
    await press("proposal-read-p1");
    expect([focused, texts().includes("+ lint")]).toEqual([1, true]);
    slice("atlas", { unread: 3 }); // a refresh leaves it open
    expect(texts()).toContain("+ lint");
    for (const one of ["a", "d", "x", "cmd-a", "z"]) await key(one);
    expect(take()).toEqual([{ type: "proposal_approve", id: "p1" }, { type: "proposal_dismiss", id: "p1", remember: true }, { type: "proposal_dismiss", id: "p1" }]);
    slice("atlas", { inbox: { items: [{ id: "p2", kind: "customization", summary: "Use tabs" }] } });
    await key("a");
    expect(take()).toEqual([]);
  });

  test("a skill's files are looked at before they are trusted, or left for later", async () => {
    await atlas("inbox");
    await press("files-trust-bench");
    expect(take()).toEqual([]);
    expect(texts().some((text) => text.includes("skills/bench/SKILL.md"))).toBe(true);
    await press("files-trust-bench");
    expect(take()).toEqual([{ type: "skill_trust_assets", name: "bench" }]);
    await press("files-later-bench");
    expect(texts()).not.toContain("bench");
  });

  test("a link to Settings closes the page", async () => {
    await atlas("inbox");
    await press("proposal-link-p1");
    expect([isClosed(), everything.at(-1)]).toEqual([true, { type: "set_focus", widget: "settings:safety" }]);
  });
});

describe("Memory", () => {
  test("compact Memory returns to the same filtered selection without losing a draft", async () => {
    await atlas("memory");
    atlasWidth(366);
    const { memory } = panel.pages;
    memory.search.set_value("clang");
    await choose("memory-tier", 2);
    expect(control("memory-remember")).toBeUndefined();
    await row("Wants clang");
    expect(rows()).toEqual([]);
    expect(last(control("note-move"), "disabled")).toBe(false);
    await press("note-edit");
    memory.text.set_value("Use clang.");
    atlasWidth(825);
    expect(rows()).toEqual(["About Atlas’s memory", "Wants clang"]);
    atlasWidth(366);
    await press("memory-back");
    expect([memory.search.value(), last(control("memory-tier"), "index"), last(named("Row").find((one) => last(one, "label") === "Wants clang")!, "selected")]).toEqual(["clang", 2, true]);
    await row("About Atlas’s memory");
    memory.remember.set_value("Tea");
    await press("memory-back");
    await row("Wants clang");
    expect(named("CodeEditor")[0].args[0].value()).toBe("Use clang.");
    await press("memory-back");
    await row("About Atlas’s memory");
    expect(named("Input", memory.remember)[0].args[0].value()).toBe("Tea");
    expect(take()).toEqual([]);
  });

  test("compact search names the selected scope and returns from Read around to its results", async () => {
    await atlas("memory");
    atlasWidth(366);
    const { search, within } = panel.pages.memory;
    search.set_value("release");
    for (const [kind, scope, count] of [["timeline", "timelines", 0], ["skill", "skills", 1], ["transcript", "conversations", 2]] as const) {
      within.set_value(kind);
      answers.memory_search = { total: count, partial: count > 1, hits: Array.from({ length: count }, (_, i) => ({ id: kind + i, kind, title: `Release ${i}`, excerpt: "…" })) };
      expect(last(control("memory-find"), "label")).toContain(scope);
      await press("memory-find");
      expect(texts()).toContain(`${count} result${count === 1 ? "" : "s"} in ${scope}${count > 1 ? ", still indexing" : ""}`);
      if (!count) continue;
      answers.memory_open = { id: kind + 0, content: "Release notes" };
      await row("Release 0");
      await press("hit-open");
      expect(texts()).toContain("Release notes");
      await press("memory-back");
      expect(rows()).toContain("Release 0");
    }
  });

  test("notes with their project, and what can be done with one", async () => {
    await atlas("memory");
    expect(texts()).toEqual(expect.arrayContaining(["Indexing", "Preference · Every project", "Lesson · deckhand"]));
    await row("Wants clang");
    await press("note-lock");
    await press("note-move");
    await press("note-forget");
    await press("note-archive");
    const one = { type: "memory_curate", id: "mem_2", version: 5 };
    expect(take()).toEqual([{ ...one, op: "lock" }, { ...one, op: "move", to: "user" }, { ...one, op: "forget" }, { ...one, op: "archive" }]);
    slice("atlas", { memory: { recent: [{ id: "mem_2", version: 6, tier: "recall", kind: "lesson", title: "Wants clang", locked: true }] } });
    expect(["note-edit", "note-forget", "note-move"].map((id) => last(control(id), "disabled"))).toEqual([true, true, true]);
    await press("note-lock");
    expect(take()).toEqual([{ ...one, version: 6, op: "unlock" }]);
  });

  test("an edit keeps its draft on a refresh, and does not write over another's", async () => {
    await atlas("memory");
    await row("Small commits");
    await press("note-edit");
    expect(named("CodeEditor").map((one) => [one.args[0] === panel.pages.memory.text, one.args[0].args[0]])).toEqual([[true, "markdown"]]);
    panel.pages.memory.text.set_value("Very small commits.");
    slice("atlas", { unread: 9 });
    expect(panel.pages.memory.text.value()).toBe("Very small commits.");
    await press("note-save");
    expect(take()).toEqual([{ type: "memory_write", op: "update", id: "mem_1", version: 2, text: "Very small commits." }]);
    await press("note-edit");
    const { memory } = store.getState().atlas;
    slice("atlas", { memory: { ...memory, recent: [{ ...memory.recent[0], version: 3 }] } });
    expect(last(control("note-save"), "disabled")).toBe(true);
    await press("note-cancel");
    slice("atlas", { memory: { ...memory, recent: [{ ...memory.recent[0], body: "Token [REDACTED JWT]" }] } });
    expect(last(control("note-edit"), "disabled")).toBe(true);
  });

  test("a save that is answered late ends its own edit, and no more than was saved", async () => {
    await atlas("memory");
    const { memory } = panel.pages;
    const answer = hold("memory_write");
    const edit = async (title: string, text: string) => (await row(title), await press("note-edit"), memory.text.set_value(text));
    await edit("Small commits", "Smaller.");
    await press("note-save");
    await press("note-cancel");
    await edit("Wants clang", "Wants gcc.");
    await answer(0, { id: "mem_1", version: 3 });
    expect([memory.edited?.id, memory.text.value()]).toEqual(["mem_2", "Wants gcc."]);
    // the same note, left and begun again
    await press("note-save");
    await press("note-cancel");
    await press("note-edit");
    await answer(1, { id: "mem_2", version: 6 });
    expect(memory.edited?.id).toBe("mem_2");
    // typed on: the rest is an edit of what was saved
    memory.text.set_value("Wants zig.");
    await press("note-save");
    memory.text.set_value("Wants zig cc.");
    await answer(2, { id: "mem_2", version: 7 });
    expect([memory.edited, memory.text.value()]).toEqual([{ id: "mem_2", version: 7, text: "Wants zig." }, "Wants zig cc."]);
    const { recent } = store.getState().atlas.memory;
    slice("atlas", { memory: { recent: [recent[0], { ...recent[1], version: 7, body: "Wants zig." }] } });
    await press("note-save");
    await answer(3, { id: "mem_2", version: 8 });
    expect([memory.edited, everything.filter((one) => one.type === "memory_write").map((one) => one.version)]).toEqual([null, [2, 5, 5, 7]]);
  });

  test("what a search is kept to is a kind the core knows, and the notes' own kind is not sent", async () => {
    const [, rule] = read(`${CORE}memory_index.odin`).match(/^memory_search_apply ::[\s\S]*?\n\tif (c\.kind .*)\{/m)!;
    const known = [...rule.matchAll(/c\.kind != "(\w*)"/g)].map(([, kind]) => kind);
    expect(known).toContain("transcript");
    answers = { memory_search: { total: 0, hits: [] } };
    await atlas("memory");
    const { memory } = panel.pages;
    memory.search.set_value("clang");
    const select = (label: string) => named("Select").find((one) => last(one, "label") === label)!;
    for (const kind of select("Kind").args[0].args[0]) {
      memory.kind.set_value(kind);
      memory.search.emit("submit");
      await settle();
    }
    expect(new Set(take().map((one) => one.kind))).toEqual(new Set([undefined]));
    const within = select("Search in");
    expect(within.args[0].args[0].filter((kind: string) => !known.includes(kind))).toEqual([]);
    expect(within.args[0].args[0].length).toBe(known.length);
    for (const kind of known) {
      within.args[0].set_value(kind);
      last(within, "on_change")(kind, cx); // it is searched already: the choice asks again
      await settle();
    }
    expect(take().map((one) => one.kind ?? "")).toEqual(known);
  });

  test("what was found within one kind is not shown for the same words within another", async () => {
    answers = { memory_search: ({ kind = "all" }: any) => ({ total: 1, hits: [{ id: kind, kind: "skill", title: `Of ${kind}`, excerpt: "…" }] }) };
    await atlas("memory");
    const { memory } = panel.pages;
    const within = async (kind: string) => {
      const select = named("Select", memory.within)[0];
      memory.within.set_value(kind);
      last(select, "on_change")(kind, cx);
      await settle();
    };
    memory.search.set_value("clang");
    await within("skill");
    await press("memory-find");
    expect([take(), rows().includes("Of skill")]).toEqual([[{ type: "memory_search", query: "clang", limit: 30, kind: "skill" }], true]);
    await press("memory-clear");
    memory.search.set_value("clang");
    expect([memory.within.value(), rows().includes("Of skill")]).toEqual(["", false]);
    await press("memory-find"); // it is offered: nothing is found for these words yet
    expect([take(), rows().includes("Of all"), rows().includes("Of skill")]).toEqual([[{ type: "memory_search", query: "clang", limit: 30 }], true, false]);

    // same kind ("") across clear: cache invalidation alone clears results and offers a fresh search
    await press("memory-clear");
    memory.search.set_value("clang");
    expect([memory.within.value(), rows().includes("Of all"), !!control("memory-find")]).toEqual(["", false, true]);
    await press("memory-find");
    expect([take(), rows().includes("Of all")]).toEqual([[{ type: "memory_search", query: "clang", limit: 30 }], true]);

    // the kind chosen while other words were there
    memory.search.set_value("gcc");
    await within("skill");
    memory.search.set_value("clang");
    expect([take(), rows().includes("Of all"), !!control("memory-find")]).toEqual([[], false, true]);

    // cleared before it was answered (ok or refused): the stale reply is ignored and leaves no toast
    const answer = hold("memory_search");
    await press("memory-find");
    await press("memory-clear");
    memory.search.set_value("clang");
    await answer(0, { hits: [{ id: "late", kind: "skill", title: "Of before", excerpt: "…" }] });
    expect([rows().includes("Of before"), !!control("memory-find")]).toEqual([false, true]);
    const refused = hold("memory_search");
    await press("memory-find");
    await press("memory-clear");
    memory.search.set_value("clang");
    await press("memory-find");
    const beforeToasts = toasts.length;
    await refused(0, { ok: false, error: "stale failure" });
    expect([toasts.length, memory.asked]).toEqual([beforeToasts, { query: "clang", kind: "" }]);
    await refused(1, { hits: [{ id: "fresh", kind: "memory", title: "Fresh hit", excerpt: "…" }] });
    expect(rows().includes("Fresh hit")).toBe(true);
  });

  test("a search, a page and a hit that are answered late are not taken for the last one", async () => {
    await atlas("memory");
    const { memory } = panel.pages;
    const found = hold("memory_search");
    memory.search.set_value("clang");
    memory.search.emit("submit");
    memory.within.set_value("skill");
    memory.search.emit("submit");
    const hit = (id: string) => ({ id, kind: "skill", title: id, excerpt: id });
    await found(1, { hits: [hit("new"), hit("newer")] });
    await found(0, { hits: [hit("old")] });
    expect(rows()).toEqual(expect.arrayContaining(["new", "newer"]));
    expect(rows()).not.toContain("old");
    const opened = hold("memory_open");
    await row("new");
    await press("hit-open");
    await row("newer");
    await press("hit-open");
    await opened(1, { id: "newer", content: "All of newer" });
    await opened(0, { id: "new", content: "All of new" });
    expect(texts()).toContain("All of newer");
    await press("memory-clear");
    const page = hold("memory_list");
    await press("memory-more");
    await row("Small commits");
    await press("note-archive"); // what was read is old from here on
    await page(0, { items: [{ id: "mem_9", tier: "recall", kind: "fact", title: "Archived since" }] });
    expect(rows()).not.toContain("Archived since");
  });

  test("the search filters the notes, and asks the core for the conversations", async () => {
    answers = { memory_search: { total: 1, hits: [{ id: "h1", kind: "transcript", title: "Fixing clang", excerpt: "…clang first…", project: "deckhand", date: "2025-12-01" }] }, memory_open: { id: "h1", content: "All of it" } };
    await atlas("memory");
    const { search } = panel.pages.memory;
    search.set_value("clang");
    expect(rows()).toEqual(["About Atlas’s memory", "Wants clang"]);
    search.emit("submit");
    await settle();
    expect(take()).toEqual([{ type: "memory_search", query: "clang", limit: 30 }]);
    await row("Fixing clang");
    await press("hit-open");
    expect([take(), texts().includes("All of it")]).toEqual([[{ type: "memory_open", id: "h1" }], true]);
    search.set_value("clang x"); // other words: those hits are not theirs
    expect(rows()).not.toContain("Fixing clang");
    await press("memory-clear");
    await choose("memory-tier", 1);
    expect(rows()).toEqual(["About Atlas’s memory", "Small commits"]);
  });

  test("switches, a new note, more notes and the index", async () => {
    answers = { memory_list: { items: [{ id: "mem_3", version: 1, tier: "recall", kind: "fact", title: "A third" }], has_more: false } };
    await atlas("memory");
    await choose("memory-learns", false);
    await choose("memory-recall", true);
    expect([last(control("memory-remember"), "disabled"), last(control("memory-rebuild"), "disabled")]).toEqual([true, true]);
    panel.pages.memory.remember.set_value("Tea, not coffee");
    await press("memory-more");
    expect([rows().includes("A third"), control("memory-more")]).toEqual([true, undefined]);
    await press("memory-remember");
    slice("atlas", { memory_indexing: false });
    await press("memory-rebuild");
    expect(take()).toEqual([{ type: "set_atlas_learns", on: false }, { type: "set_prompt_recall", on: true }, { type: "memory_list", after: "pos:2" }, { type: "remember", text: "Tea, not coffee" }, { type: "memory_rebuild", async: true }]);
    expect(panel.pages.memory.remember.value()).toBe("");
  });

  test("timelines: all of them, one, into a block, and a summary forgotten", async () => {
    answers = {
      memory_timeline: ({ pending_only, scope }: any) => (pending_only ? { total_pending: 2, scopes: [{ scope: "/w", project_id: 1, pending_count: 2, label: "deckhand" }] } : { scope: scope ?? "/w", lines: [{ lo: 0, hi: 3, width: 4, kind: "summary", text: "Four things" }, { lo: 4, hi: 4, width: 1, kind: "entry", text: "One" }] }),
    };
    await atlas("memory");
    await press("timelines-list");
    expect(control("timeline-7")).toBeUndefined(); // another machine's
    await press("timeline-1");
    expect(control("timeline-zoom-4")).toBeUndefined();
    await press("timeline-zoom-0");
    await press("timeline-forget-0");
    const zoomed = { type: "memory_timeline", scope: "/w", block: "0-3" };
    expect(take()).toEqual([{ type: "memory_timeline", pending_only: true }, { type: "memory_timeline", project_id: 1 }, zoomed, { type: "memory_forget_block", scope: "/w", lo: 0, width: 4 }, zoomed]);
  });
});

describe("Services", () => {
  const left = async () => (slice("navigation", { left_tab: "sessions" }), settle());
  const back = async () => (slice("navigation", { left_tab: "services" }), settle());

  test("is a page of its own: opened by the core, closed by its button, and nothing of Atlas's on it", async () => {
    for (const [navigation, back_] of [
      [{ left_tab: "services" }, [{ type: "set_left_tab", tab: "sessions", keep_layout: true }]],
      [{ focus_widget: "services", left_tab: "sessions" }, [{ type: "set_focus", widget: "" }]],
    ] as const) {
      await services({ navigation });
      expect([isClosed(), named("WorkspacePage")[0].args[1], named("Area"), control("atlas-tabs")]).toEqual([false, ["Services"], [], undefined]);
      sent.length = 0;
      await press("services-close");
      expect(sent.splice(0)).toEqual(back_);
    }
    // while it is closed nothing the core says draws it
    await open(Services);
    redraws = 0;
    slice("services", { items: [] });
    expect(redraws).toBe(0);
  });

  test("Mods or a page of Atlas that was just asked for is not under it", async () => {
    await services();
    for (const flag of ["mods_open", "jobs_open", "atlas_open"]) {
      setUi({ [flag]: true });
      await settle();
      expect([flag, isClosed()]).toEqual([flag, true]);
      setUi({ [flag]: false });
      await settle();
    }
    expect([isClosed(), everything]).toEqual([false, []]);
  });

  test("what can be done in each status, and why not", () => {
    const able = (status: string, more = {}, state = {}) => Object.entries(offers({ status, open: "x", ...more }, state)).filter(([, on]) => on).map(([name]) => name).join();
    expect(["stopped", "failed", "backoff", "waiting", "starting", "running", "unhealthy", "stopping", "away"].map((one) => able(one))).toEqual(["start", "start", "start,stop", "stop", "stop,restart", "stop,restart,open", "stop,restart", "", ""]);
    expect([able("stopped", { changed: true }), able("stopped", {}, { keep_sessions: false }), able("running", {}, { may_run: false })]).toEqual(["start,why", "start,why", "open"]);
  });

  test("start, stop, restart, open: the ones to look at come first", async () => {
    await services();
    expect(rows()).toEqual(["Database", "Web"]);
    expect(texts()).toContain(":5432");
    await press("service-start");
    const { items } = store.getState().services;
    slice("services", { items: items.map((one: any) => ({ ...one, status: one.id === "u/db" ? "running" : "failed" })) });
    expect(rows()).toEqual(["Database", "Web"]); // nothing moves under the pointer
    slice("services", { items });
    await row("Web");
    await press("service-restart");
    await press("service-stop");
    await press("service-open");
    expect(take()).toEqual([{ type: "service_start", id: "u/db" }, { type: "service_restart", id: "u/web" }, { type: "service_stop", id: "u/web" }, { type: "set_left_tab", tab: "sessions", keep_layout: true }, { type: "browser_open", url: "http://127.0.0.1:5173/" }]);
  });

  test("a narrow Services page keeps the search, selection and open log across resizes", async () => {
    await services();
    const resize = (width: number) => last(draw().find((one) => last(one, "on_size_change"))!, "on_size_change")({ width }, cx);
    resize(366);
    expect(control("service-start")).toBeUndefined();
    panel.search.set_value("web");
    await row("Web");
    answers = { service_logs: { text: "Serving requests" } };
    await press("service-logs");
    expect(rows()).toEqual([]);
    resize(900);
    expect([rows(), texts().includes("Serving requests")]).toEqual([["Web"], true]);
    resize(366);
    await press("services-back");
    expect(rows()).toEqual(["Web"]);
    panel.search.set_value("");
    resize(900);
    expect(control("service-stop")).toBeDefined();
    expect(control("service-copy")).toBeUndefined();
    panel.search.set_value("database");
    await press("service-logs");
    resize(366);
    expect(texts()).toContain("Serving requests");
  });

  test("a log is followed while it is shown, and no longer", async () => {
    let n = 0;
    answers = { service_logs: () => ({ text: `line ${++n}\n`, from: 0 }) };
    await services();
    const tick = async () => {
      for (const run of timers.splice(0)) run(cx);
      await settle();
    };
    await press("service-logs");
    await tick();
    expect([texts().includes("line 2"), n]).toEqual([true, 2]);
    await press("service-copy");
    expect(copied).toBe("line 2\n");
    await left();
    await tick();
    await tick();
    expect([n, timers.length]).toEqual([2, 0]);
    answers.service_logs = new Error("Logs are on your Mac");
    await services();
    await press("service-logs");
    expect([texts().includes("Logs are on your Mac"), timers.length]).toEqual([true, 0]);
    answers.service_logs = { text: "Ready" };
    await press("service-retry");
    expect([texts().includes("Ready"), timers.length]).toEqual([true, 1]);
  });

  test("its text: a new one, a changed one, a refusal that keeps the draft", async () => {
    answers = { service_list: { spec: 'name = "Web"', changed_spec: 'name = "Web 2"' }, service_save: new Error("argv is missing") };
    await services();
    const page = panel;
    await press("services-new");
    expect([page.editor.shown, page.editor.dirty]).toEqual([true, false]);
    page.text.set_value('name = "New"');
    expect(page.editor.dirty).toBe(true);
    await left(); // it is over the page, which stays until it is done
    expect(page.editor.shown && named("FormModal", page.editor).length).toBe(1);
    await modal("FormModal", "on_submit");
    expect([page.editor.shown, page.text.value(), texts().includes("argv is missing")]).toEqual([true, 'name = "New"', true]);
    expect(last(named("FormModal", page.editor)[0], "footer_action").drawn.args[0]).toBe("argv is missing");
    answers.service_save = { id: "u/new" };
    const form = named("FormModal", page.editor)[0];
    await modal("FormModal", "on_submit");
    last(form, "on_close")(true, cx);
    expect([page.editor.shown, isClosed()]).toEqual([false, true]);
    await back();
    await row("Web");
    await press("service-edit");
    expect(page.text.value()).toBe('name = "Web 2"');
    expect(named("CodeEditor").map((one) => [one.args[0] === page.text, one.args[0].args[0]])).toEqual([[true, "toml"]]);
    await modal("FormModal", "on_submit");
    const save = { type: "service_save", toml: 'name = "New"' };
    expect(take()).toEqual([save, save, { type: "service_list", id: "u/web" }, { type: "service_save", id: "u/web", toml: 'name = "Web 2"' }]);
  });

  test("a text or a save that is answered late is not for the draft that is open by then", async () => {
    await services();
    const page = panel;
    const list = hold("service_list");
    const kept = () => [page.editor.shown, page.editor.dirty, page.text.value(), page.edited?.id, page.sending];
    const begin = async (text: string) => (await press("services-new"), page.text.set_value(text));
    await row("Web");
    await press("service-edit");
    await begin("mine");
    await list(0, { spec: "theirs" });
    expect(kept()).toEqual([true, true, "mine", "", false]);
    await cancel(page.editor);

    const save = hold("service_save");
    for (const [i, said] of [{ id: "u/web" }, new Error("argv is missing")].entries()) {
      await press("service-edit");
      await list(i + 1, { spec: "theirs" });
      await modal("FormModal", "on_submit");
      await cancel(page.editor);
      await begin("mine too");
      await save(i, said);
      expect([kept(), texts().includes("argv is missing")]).toEqual([[true, true, "mine too", "", false], false]);
      await cancel(page.editor);
    }

    // typed on: the rest is an edit of the one that was made
    await begin("one");
    await modal("FormModal", "on_submit");
    page.text.set_value("two");
    await save(2, { id: "u/one" });
    expect(kept()).toEqual([true, true, "two", "u/one", false]);
    take();
    await modal("FormModal", "on_submit");
    await save(3, { id: "u/one" });
    expect([take(), page.editor.shown]).toEqual([[{ type: "service_save", id: "u/one", toml: "two" }], false]);

    // the page is asked away while its form is sent: the answer is still for that form
    await begin("on its way");
    await modal("FormModal", "on_submit");
    await left();
    await save(4, new Error("argv is missing"));
    expect([kept(), texts().includes("argv is missing"), isClosed()]).toEqual([[true, true, "on its way", "", false], true, false]);
    await cancel(page.editor);
    expect(isClosed()).toBe(true);
    await back();

    // a text that comes once the page is gone does not open over what is there
    last(named("FormModal", page.editor)[0], "on_close")(true, cx);
    await press("service-edit");
    await left();
    await list(3, { spec: "theirs" });
    expect(page.editor.shown).toBe(false);
  });

  test("a deletion is asked about first", async () => {
    await services();
    await press("service-delete");
    expect(take()).toEqual([]);
    await modal("ConfirmModal", "on_confirm");
    expect(take()).toEqual([{ type: "service_delete", id: "u/db" }]);
  });

  test("none, and none that may start", async () => {
    await services({ services: { keep_sessions: false, may_save: true, items: [] } });
    expect(texts()).toContain("No services");
    await press("services-keep");
    expect(take()).toEqual([{ type: "set_keep_sessions", on: true }]);
  });
});

describe("Activity & Audit", () => {
  test("compact Activity returns from an adoption or dismissal and compares tools in Tool Library", async () => {
    await atlas("log");
    atlasWidth(366);
    expect(control("log-since")).toBeUndefined();
    await choose("log-kind", 2);
    await row("Adopted bench");
    expect(control("log-restore")).toBeDefined();
    expect(rows()).toEqual([]);
    await press("log-back");
    expect(rows()).toEqual(["Adopted bench"]);
    await press("log-dismissed");
    await row("Use spaces");
    expect(texts()).toContain("No");
    await press("log-back");
    expect(rows()).toEqual(["Use spaces"]);
    await press("log-tools");
    expect([isClosed(), everything.at(-1)]).toEqual([true, { type: "set_focus", widget: "settings_tools" }]);
  });

  test("newest first, filtered by kind and words, with who did it", async () => {
    await atlas("log");
    expect(rows()).toEqual(["Added the lint rule", "Small commits", "Adopted bench"]);
    expect(texts()).toEqual(expect.arrayContaining(["atlas", "user", "claude", "2025-12-20 · 03:06 UTC"]));
    await choose("log-kind", 3);
    expect(rows()).toEqual(["Small commits"]);
    await choose("log-kind", 0);
    panel.pages.log.search.set_value("agents.md");
    expect(rows()).toEqual(["Added the lint rule"]);
    panel.pages.log.search.set_value("");
    await press("log-dismissed");
    expect(rows()).toEqual(["Use spaces"]);
  });

  test("undo one, undo since after a question, restore, and check the files", async () => {
    answers = { ledger_check: { checked: 4, out_of_band: [{ id: "tidy", missing: true }] }, ledger_undo: { undone: 2, skipped: [] } };
    await atlas("log");
    await press("log-undo");
    await press("log-since");
    expect(take()).toEqual([{ type: "ledger_undo", change_id: 12 }]);
    const warning = named("ConfirmModal")[0].args[2];
    expect(warning).toContain("2025-12-20 · 03:06 UTC");
    expect(warning).toContain("skipped");
    await modal("ConfirmModal", "on_confirm");
    expect([take(), toasts]).toEqual([[{ type: "ledger_undo", since_ts: NOW }], ["2 changes undone."]]);
    await row("Small commits");
    expect(control("log-undo")).toBeUndefined();
    await row("Adopted bench");
    await press("log-restore");
    await press("log-check");
    expect(texts()).toContain("Changed outside Deckhand: tidy (missing)");
    await press("log-verdict");
    expect(take()).toEqual([{ type: "adoption_restore", id: "ad1" }, { type: "ledger_check" }]);
  });

  test("Atlas leaves when switching to Mods or focusing a non-Home session, without undoing Mods or breaking Home", async () => {
    // A page stays when Home becomes the session under it
    await open(Atlas, { atlas_open: true }, { atlas: { ...VIEWS().atlas, open: true }, sessions: { current: 1, open: [{ id: 1 }, { id: 9, home: true }] } });
    slice("sessions", { current: 9, open: [{ id: 1 }, { id: 9, home: true }] });
    await settle();
    expect(panel.on).toBe("inbox");

    // Switching to Mods must NOT send set_left_tab("sessions") behind Mods
    await atlas("memory");
    take();
    setUi({ mods_open: true });
    await settle();
    expect(take().filter((c) => c.type === "set_left_tab")).toEqual([]);
    expect(store.getState().ui.atlas_open).toBe(false);

    // Focusing a regular session leaves Atlas
    await atlas("memory");
    expect(store.getState().ui.atlas_open).toBe(true);
    slice("sessions", { current: 42, open: [{ id: 42 }] });
    await settle();
    expect(store.getState().ui.atlas_open).toBe(false);
  });

  test("early Close on optimistic Jobs cancels set_left_tab and ignores intermediate all_jobs echo", async () => {
    let finishCancel!: (v: any) => void;
    answers.set_left_tab = () => new Promise((r) => (finishCancel = r));
    await open(Jobs, { jobs_open: true, jobs_pending: true }, { navigation: { left_tab: "sessions" } });
    expect(isClosed()).toBe(false);
    await press("jobs-close");
    expect(take()).toEqual([{ type: "set_left_tab", tab: "sessions", keep_layout: true }]);
    // Core echoes the original optimistic all_jobs before our cancel runs
    slice("navigation", { left_tab: "all_jobs" });
    expect(isClosed()).toBe(true);
    slice("navigation", { left_tab: "sessions" });
    finishCancel({ ok: true });
    await settle();
    expect(isClosed()).toBe(true);
  });
});
