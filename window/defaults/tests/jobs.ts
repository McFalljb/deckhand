// The Jobs panel on the test core that all panels have (core.ts: Deckhand's own engine).
// Every view, command and reply is checked against the v2 protocol schema.
//
// Not a test file itself.

import { readFileSync } from "node:fs";
import type { CommandName, RequestId, Views } from "../../../schema/v2/protocol.gen.js";
import { LATER, refuse, standIn } from "./core";
import { all, Background, COMPONENTS, type Drawn, last, load, made, ROOT, STATES } from "./load";
import { cx as ui, element, failed, fresh, put as putUi, timers } from "./settings_ui";
export { LATER, refuse } from "./core";

export const read = (path: string) => readFileSync(path, "utf8");

export const NOW = 1766200000000;
export const HERE = "00000000000000a1";
export const REMOTE = "00000000000000a2";
export const OFFLINE_BOX = "00000000000000a3";

export const CAN: CommandName[] = [
  "file.open",
  "job.create",
  "job.follow_up",
  "job.list",
  "job.mark_read",
  "job.open",
  "job.pause",
  "job.report",
  "job.resume",
  "job.run",
  "job.runs",
  "job.save",
  "job.set_enabled",
  "job.set_owner",
  "job.stop",
  "job.trash",
  "session.focus",
  "session.open",
  "setup.open",
  "view.focus",
  "view.left_tab",
];

const quiet = { mark: "quiet", unseen: false, missing: false, hidden: false };
const machine = (id: string, name: string, state = "online") => ({ machine: id, name, state, os: "linux", arch: "x86_64" });
const project = (id: string, name: string, folder: string, more: object = {}) => ({ [id]: { project: id, name, folder, repository: true, temporary: false, ...quiet, ...more } });
const session = (id: string, title: string, more: object = {}) => ({ [id]: { session: id, title, placement: "host", tabs: [], created: 1, unsent_comments: 0, ...quiet, ...more } });

export const job = (id: string, name: string, more: Record<string, any> = {}) => ({
  job: id,
  name,
  schedule: "0 7 * * 1-5",
  schedule_words: "Weekdays at 07:00",
  enabled: true,
  paused: false,
  queued: false,
  unread: 0,
  placement: "host",
  owner: { kind: "project", project: "prj_1" },
  owner_name: "deckhand",
  folder: "~/work/deckhand",
  project: "prj_1",
  next: NOW + 86_400_000,
  note: { access: "read", notify: "always", steps: 1, prompt: "Read the [redacted] list." },
  last: { run: "run_2", status: "ok", started: NOW, ended: NOW + 9000, read: true, headline: "All green" },
  ...more,
});

export const SEEN = {
  desk: { atlas_open: false, left_tab: "sessions", project: "prj_1", session: "ses_4" },
  navigation: { left_open: true, right_open: false, left_width: 280, right_width: 320, drawer_width: 400, drawer_pinned: false, sidebar: "projects", folded: [], sort: {} },
  projects: {
    ...project("prj_1", "deckhand", "~/work/deckhand"),
    ...project(`prj_7@${REMOTE}`, "far", "~/far"),
  },
  workspaces: {
    here: { machine: HERE, name: "Studio", state: "here", os: "macos", arch: "arm64" },
    machines: [machine(REMOTE, "build-box", "online"), machine(OFFLINE_BOX, "laptop", "offline")],
    order: ["prj_1"],
    recent: [],
    docks: [],
    recipes: [],
  },
  sessions: {
    ...session("ses_4", "Fix the sidebar", { project: "prj_1" }),
    ...session(`ses_5@${REMOTE}`, "Port it"),
    ...session("ses_9", "Atlas"),
  },
  atlas: {
    name: "Atlas",
    open: false,
    mark: "quiet",
    unread: 1,
    memory_indexing: false,
    session: "ses_9",
    proposals: [],
  },
  settings: {
    settings: [],
    policy: { level: "balanced", names: {}, within: [], unread: [] },
    accounts: [],
    choices: [],
    folders: [
      { folder: "main", path: "/Users/me/Deckhand", chosen: true },
      { folder: "chats", path: "/Users/me/Chats", chosen: true },
    ],
    extensions: [],
    usage_sources: [],
    web: { on: false, listening: false, browsers: [], listen: { address: "127.0.0.1:7433" } },
    reachable: false,
    machines_on: true,
    memory_on: true,
    memory_days: 90,
    memory_links: [],
    plugins_on: true,
    plugins_paused: false,
    plugins_hide_rows: false,
    remote_panels: [],
    setup_done: true,
  },
  actions: { can: CAN },
  docs: {},
  jobs: {
    unread: 2,
    limit_reached: true,
    paused: false,
    limits: { run_seconds: 1200, run_turns: 30 },
    broken: [],
    jobs: [
      job("a1", "Morning review", {
        unread: 1,
        last: { run: "run_2", status: "needs_you", started: NOW, ended: NOW + 9000, read: false, headline: "All green", needs_you: ["Two pull requests wait"], handled: false },
      }),
      job("a2", "Benchmark", {
        current: { run: "run_9", started: NOW - 83_000, turns: 4, output: "bench 3 of 9" },
      }),
      job("a3", "Digest", {
        paused: true,
        owner: { kind: "atlas" },
        owner_name: "Atlas",
        project: undefined,
        last: { run: "run_2", status: "failed", started: NOW, ended: NOW + 9000, read: true, headline: "All green" },
      }),
      // another machine's job may have the same base id as one here
      job(`a1@${REMOTE}`, "Disk check", {
        owner: { kind: "project", project: `prj_7@${REMOTE}` },
        owner_name: "far",
        project: `prj_7@${REMOTE}`,
      }),
    ],
  },
};

type Seen = Record<string, any>;
type Rig = Awaited<ReturnType<typeof standIn>>;
let rig: Rig = await standIn(); // (the first takes a second to start, which is no test's)
export let core: Rig["core"];
export let store: Rig["store"];
export let panel: any;
export let sent: any[] = [];
export let everything: any[] = [];
export let toasts: string[] = [];
export let focused = 0;
export let redraws = 0;
export let telling = false;
let dirty = false;

/** State stub matching the real window: CodeEditorState renders tabs as spaces, DataTableState stores rows/empty, release() marks released. */
function state(kind: string, args: any[]) {
  const heard: [string, (event: any, cx: any) => void][] = [];
  const self = {
    kind, args, shown: false, dirty: false, committed: false, rows: [] as any[], options: [] as any[], empty: "",
    current: ({ InputState: args[1], TextAreaState: args[1], CodeEditorState: String(args[2] ?? "").replaceAll("\t", " "), SelectState: args[2] }[kind] ?? "") as string,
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

export const cx: any = {
  ...ui,
  theme: () => ({ colors: { primary: "primary", surface: "surface", background: "background" } }),
  notify: () => (ui.notify(), void (dirty = true)),
  spawn: (work: (cx: any) => Promise<void>) => void work(cx).catch((error) => failed.push(error)),
  stop_propagation() {},
  focus_handle: () => ({ focus: () => void focused++ }),
};

export const setUi = (partial: Record<string, any>) => {
  if (telling) throw new Error("the store is changed from within a watch");
  rig.store.setState((now) => ({ ui: Object.fromEntries(Object.entries({ ...now.ui, ...partial }).filter(([, value]) => value != null)) }));
};

const asks = (request: any) => (sent.push(request), everything.push(request), rig.deckhand.command(request));
const deckhand = {
  setUi,
  get store() { return rig.store; },
  get command() { return asks; },
  watch(select: any, equality: any = Object.is) {
    rig.store.subscribeWithSelector(select, () => ((redraws++), (dirty = true)), equality);
    return rig.deckhand.watch(select, equality);
  },
  run() {},
  toast: (said: string) => void toasts.push(said),
  pickFolder: async () => null,
};

export const [{ default: Jobs }, { default: Atlas }, Note, { addable }] = await load(
  {
    "gpui-kit": { Background, View: class {}, div: () => element("div", []) },
    "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) },
    deckhand,
    "../../lib/store.js": { shallow: rig.lib.shallow },
  },
  "panels/jobs/main.js",
  "panels/atlas/main.js",
  "panels/jobs/note.js",
  "panels/jobs/steps.js",
);

let shown: Seen = {};
const plain = (value: any) => JSON.parse(JSON.stringify(value));

/** Replaces fields of views in the test core; `null` removes a view. */
export function put(views: Seen) {
  const delta: Seen = {};
  for (const [name, value] of Object.entries(views)) {
    if (value === undefined || value === null) {
      delete shown[name];
      delta[name] = null;
    } else if (["projects", "sessions", "docs", "tabs", "agents", "services", "plugins"].includes(name)) {
      shown[name] = plain(value);
      delta[name] = plain(value);
    } else {
      shown[name] = plain({ ...(shown[name] ?? {}), ...value });
      delta[name] = plain(shown[name]);
    }
  }
  core.show(delta as any);
}

export async function show(views: Seen) {
  put(views);
  await settle();
}

export const connected = async (is: boolean) => (setUi({ core: { state: is ? "connected" : "offline" } }), await settle());

/** Flushes timers scheduled for `ms === 0` after a draw, plus core settlement. */
async function dueZero() {
  const now = timers.filter(({ ms }) => ms === 0);
  putUi({ timers: timers.filter((one) => !now.includes(one)) });
  for (const { run } of now) run(cx);
}

export async function settle() {
  for (let turn = 0; turn < 6; turn++) {
    if (panel && dirty) {
      dirty = false;
      all(panel.render(cx));
    }
    await dueZero();
    await new Promise((done) => setImmediate(done));
    await rig.settle();
    if (!dirty && timers.every(({ ms }) => ms !== 0)) break;
  }
  if (failed.length > 0) throw failed.shift();
}

/** What the core does with navigation/desk commands when asked. */
const DOES: Record<string, (command: any) => void> = {
  "view.focus": ({ widget }) => {
    put({ navigation: { focus: widget || undefined } });
    if (widget.split(":")[0] === "atlas") put({ desk: { left_tab: "sessions" } });
  },
  "view.left_tab": ({ tab }) => {
    if ((shown.navigation?.focus ?? "").split(":")[0] === "atlas") put({ navigation: { focus: undefined } });
    const home = ["all_jobs", "services", "docks", "inventory", "plugins"].includes(tab) ? false : shown.desk?.atlas_open;
    put({ desk: { left_tab: tab, atlas_open: home } });
  },
  "atlas.show": ({ open }) => {
    if ((shown.navigation?.focus ?? "").split(":")[0] === "atlas") put({ navigation: { focus: undefined } });
    put({ desk: { atlas_open: open, ...(open && { left_tab: "sessions" }) } });
  },
};

/** Sends a navigation change as the core/user would (shortcut, menu, palette). */
export async function goes(type: string, args: object) {
  DOES[type](args);
  await settle();
}

/** Starts a fresh test core and mounts `Panel` (default `Jobs`). Pass `undefined` for a view to omit it ("not read yet"). */
export async function open(Panel: any = Jobs, uiState: Record<string, any> = {}, views: Seen = {}, before: () => void = () => {}) {
  fresh();
  [sent, everything, toasts, focused] = [[], [], [], 0];
  shown = plain(SEEN);
  for (const [name, value] of Object.entries(views)) {
    if (value === undefined) delete shown[name];
    else if (["projects", "sessions", "docs", "tabs", "agents", "services", "plugins"].includes(name)) shown[name] = plain(value);
    else shown[name] = plain({ ...(shown[name] ?? {}), ...value });
  }
  rig = await standIn({ views: shown as Views });
  ({ core, store } = rig);
  // Default handlers for v2 commands so clicks without custom overrides stay protocol-valid
  for (const [type, does] of Object.entries(DOES)) core.on(type as any, (args: any) => (does(args), {}) as any);
  core.on("job.run", ({ job: id }) => ({ job: id }));
  core.on("job.stop", () => ({ count: 1 }));
  core.on("job.pause", () => ({}));
  core.on("job.resume", () => ({}));
  core.on("job.set_enabled", () => ({}));
  core.on("job.mark_read", () => ({}));
  core.on("job.trash", () => ({}));
  core.on("job.set_owner", () => ({}));
  core.on("job.follow_up", () => ({}));
  core.on("job.open", () => ({}));
  core.on("job.runs", () => ({ runs: [] }));
  core.on("job.report", ({ run }) => ({ run: { run: run ?? "run_1", status: "ok", started: NOW, read: true }, text: "", truncated: false }));
  core.on("job.list", () => ({ jobs: shown.jobs?.jobs ?? [], broken: shown.jobs?.broken ?? [], paused: shown.jobs?.paused ?? false, unread: shown.jobs?.unread ?? 0 }));
  core.on("file.open", () => ({ tab: "tab_1", session: "ses_4" }));
  core.on("setup.open", () => ({}));
  core.on("session.focus", () => ({}));
  core.on("session.open", () => ({ session: "ses_88" }));
  before();
  setUi(uiState);
  panel = new Panel();
  panel.init(undefined, cx);
  dirty = true;
  await settle();
  redraws = 0;
}

export const jobs = (uiState: Record<string, any> = {}, views: Seen = {}, before: () => void = () => {}) => open(Jobs, { jobs_open: true, ...uiState }, views, before);

/** Holds back answers for `type`; call `answer(index, replyOrRefuse)` to finish the `index`-th in-flight request in any order. */
export function hold(type: CommandName) {
  const ids: RequestId[] = [];
  core.on(type as any, () => LATER);
  return async (at: number, data: any) => {
    for (const id of core.runningAll(type)) if (!ids.includes(id)) ids.push(id);
    core.finish(ids[at], data);
    await settle();
  };
}

/**
 * Disk-backed job notes for v2 `job.list` (returning exact bytes + SHA-256) and `job.save` (checking SHA-256 `hash`).
 * Returns `{ refuses, save }` so tests can inject refusals or replay saves after `hold("job.save")`.
 */
export function notes(disk: Record<string, string>) {
  const idOf = (text: string) => text.match(/^id: "?([\w-]+)"?/m)?.[1] ?? "";
  const pathOf = (id: string) => Object.keys(disk).find((path) => idOf(disk[path]) === id);
  const refuses = { code: "" as any, why: "" };
  const save = ({ job: id, hash, text }: { job?: string; hash?: string; text: string }) => {
    if (refuses.why) return refuse(refuses.code || "conflict", refuses.why);
    const noteId = id ?? idOf(text);
    if (hash === undefined) {
      if (Object.values(disk).some((one) => idOf(one) === noteId)) return refuse("conflict", "id: another job's");
      const path = `/Users/me/Deckhand/jobs/${noteId || "new"}.md`;
      disk[path] = text;
      return { job: noteId, path };
    }
    const path = pathOf(noteId);
    if (!path || hash !== Note.noteHash(disk[path])) return refuse("stale", "The note was changed or deleted since it was opened.");
    disk[path] = text;
    return { job: noteId, path };
  };
  core.on("job.list", ({ job: wanted }) => {
    const entries = Object.entries(disk);
    const matched = wanted ? entries.filter(([, text]) => idOf(text) === wanted) : entries;
    const rows = matched.map(([path, text]) => job(idOf(text), text.match(/^# (.*?)\r?$/m)?.[1] ?? "", { path }));
    const note = wanted && matched[0] ? { text: matched[0][1], hash: Note.noteHash(matched[0][1]) } : undefined;
    return { jobs: rows, broken: [], paused: false, unread: 0, ...(note && { note }) };
  });
  core.on("job.save", save as any);
  return { refuses, save };
}

// ---- what is drawn ----

export const draw = (): Drawn[] => all(panel.render(cx));
export const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
export const control = (id: string) => draw().find((one) => ["Button", "IconButton", "Switch", "Tabs", "HeaderTabs", "SegmentedControl"].includes(one.component) && one.args[0] === id)!;
export const isOff = (id: string) => last(control(id), "disabled") === true;
export const texts = () => draw().flatMap((one) => one.args.filter((arg) => typeof arg === "string"));
export const rows = () => draw().filter((one) => one.component === "Row" && last(one, "label") && last(one, "on_click")).map((one) => last(one, "label"));
export const isClosed = () => draw().length === 1 && draw()[0].component === "div" && draw()[0].calls.map(({ name }) => name).join() === "hidden";

export async function press(id: string) {
  const one = control(id);
  if (!one) throw new Error(`nothing to press: ${id}`);
  if (last(one, "disabled") === true) throw new Error(`disabled: ${id}`);
  const answer = last(one, "on_click")({}, cx);
  if (answer instanceof Promise) throw new Error(`on_click(${id}) returned a promise`);
  await settle();
}

export async function choose(id: string, value: any) {
  const one = control(id);
  if (!one) throw new Error(`nothing to choose: ${id}`);
  if (last(one, "disabled") === true) throw new Error(`disabled: ${id}`);
  const answer = (last(one, "on_select") ?? last(one, "on_change"))(value, cx);
  if (answer instanceof Promise) throw new Error(`on_select(${id}) returned a promise`);
  await settle();
}

export async function row(label: string) {
  const found = draw().find((one) => one.component === "Row" && last(one, "label") === label);
  if (!found) throw new Error(`no row ${label}`);
  last(found, "on_click")({}, cx);
  await settle();
}

export async function modal(component: string, method: string, ...args: any[]) {
  const one = named(component).find((one) => one.args[0].shown)!;
  last(one, method)(...args, cx);
  await settle();
}

export async function cancel(overlay: any) {
  const form = named("FormModal", overlay)[0];
  overlay.close();
  last(form, "on_close")(false, cx);
  await settle();
}

export async function submit() {
  if (panel.form.overlay.shown) return modal("FormModal", "on_submit");
  last(control("job-form-save"), "on_click")({}, cx);
  await settle();
}

export const steps = (text: string) => Note.readNote(text).form.steps.map((step: any) => step.text).join(" / ");
export const faults = () => named("ScrollArea", "job-form-all").flatMap((drawn) => all({ drawn }))
  .filter((one) => one.component === "Text" && last(one, "ink") === "danger").map((one) => one.args[0]);
export const switchJob = () => row("Digest, Failed");

export async function newFromCore() {
  await show({ navigation: { focus: undefined } });
  await show({ navigation: { focus: "jobs:new" } });
}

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
export const take = () => sent.splice(0).filter((one) => one.type !== "view.focus");

export function sameStateTwice(): any[] {
  const given = draw().flatMap((one) => [one.args, ...one.calls.map((call) => call.args)].flat()).filter((value) => STATES.includes(value?.kind));
  return given.filter((one, i) => given.indexOf(one) !== i).map(({ kind, args }) => [kind, args[0]]);
}

export function sameIdTwice(): string[] {
  const ids = draw().filter((one) => ["Button", "IconButton", "Switch", "Tabs", "HeaderTabs", "SegmentedControl", "ScrollArea", "ListDetailShell"].includes(one.component)).map((one) => one.args[0]);
  return ids.filter((id, i) => ids.indexOf(id) !== i);
}

export function sorted(table: any, column: string): string[] {
  const at = table.args[0].indexOf(column);
  const key = (one: any) => one.cells[at].sort ?? one.cells[at];
  return [...table.rows].sort((a, b) => (key(a) < key(b) ? -1 : key(a) > key(b) ? 1 : 0)).map((one) => one.id);
}

export const resetRedraws = () => void (redraws = 0);
export const detachPanel = () => void (panel = null);
export { ROOT };
