// Settings against a `deckhand` and a `deckhand-ui` that write down what they are told: closed it is
// nothing, open it draws every page, and whatever is pressed sends commands the core has. The real runtime
// loads it in `cargo test -p deckhand-shell` and `deckhand check`.

import { plugin } from "bun";
import { beforeEach, describe, expect, mock, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";

const ROOT = new URL("..", import.meta.url).pathname;
const PANEL = `${ROOT}panels/settings`;
const FILES = readdirSync(PANEL).filter((name) => name.endsWith(".js"));
const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
const DECLARED = read("types/deckhand-ui.d.ts");
const API = read("types/deckhand.d.ts");
const COMPONENTS = [...DECLARED.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);
const STATES = [...DECLARED.matchAll(/export const (\w+State): \{ \(/g)].map(([, name]) => name);
/** Of each command its arguments, and whether each is needed. */
const COMMANDS = new Map([...API.matchAll(/^    "(\w+)": \{(.*)\};$/gm)].map(([, name, args]) => [name, new Map([...args.matchAll(/"(\w+)"(\??):/g)].map(([, arg, optional]) => [arg, !optional]))]));
const ACTIONS = new Set([...API.matchAll(/^    \| "(\w+)"/gm)].map(([, id]) => id));
/** The core's registry of settings. */
const REGISTRY = [...read("../../src/core/settings_registry.odin").matchAll(/^\t\{id = "(\w+)".* label = "([^"]*)".* kind = \.(\w+)/gm)].map(([, id, label, kind]) => ({ id, label, kind }));

// ---- the stand-ins ----

type Call = { name: string; args: any[] };
type Drawn = { component: string; args: any[]; calls: Call[] };

function element(component: string, args: any[]): any {
  const drawn: Drawn = { component, args, calls: [] };
  const self: any = new Proxy({}, {
    get: (_, name) =>
      name === "drawn" ? drawn : (...given: any[]) => {
        drawn.calls.push({ name: String(name), args: given });
        // as strict as the real one: elements, not lists in lists or what `cond &&` leaves
        if (name === "on_close" && args[0]?.kind === "OverlayState") args[0].left = given[0];
        for (const child of name === "child" ? given : name === "children" ? given[0] : []) if (!child?.drawn) throw new Error(`${component}.${String(name)} was given ${child}`);
        if (name === "when" && given[0]) given[1](self);
        return self;
      },
  });
  return self;
}

function state(kind: string, args: any[]) {
  const initial = { InputState: args[1], TextAreaState: args[1], SelectState: args[2], InlineEditState: args[1] }[kind] ?? "";
  const heard: Record<string, ((event: any, cx: any) => void)[]> = {};
  const self: any = {
    kind, args, options: [] as any[], current: initial,
    fire: (event: string) => (heard[event] ?? []).forEach((handler) => handler({}, cx)),
    value: () => self.current,
    set_value(value: string) {
      if (typeof value !== "string") throw new Error(`${kind} takes text, not ${typeof value}`);
      self.current = value;
      self.fire("change");
    },
    set_options: (options: any[]) => void (self.options = options),
    on: (event: string, handler: (event: any, cx: any) => void) => (heard[event] ??= []).push(handler) > 0,
    ...(kind === "InlineEditState" && {
      edit() {
        if (layers.some((layer) => layer.owner === self)) return;
        if (layers.at(-1)?.owner.kind === kind) layers.pop();
        layers.push({ owner: self, dirty: false });
      },
      cancel: () => dismiss(self),
      type: (text: string) => void (layers.find((layer) => layer.owner === self)!.dirty = text !== self.current),
    }),
  };
  if (kind === "OverlayState") Object.defineProperties(self, Object.getOwnPropertyDescriptors(overlay(() => self)));
  return self;
}

/** The window's layers, bottom first, and the one the user is asked about ("Discard changes?"): `overlay.rs` of deckhand-kit. */
let layers: { owner: any; dirty: boolean }[] = [];
let question: any = null;
/** Takes out the layer of one owner, whatever it holds, and none over it; a question goes with the last draft it was about. */
function dismiss(owner: any) {
  const at = layers.findIndex((layer) => layer.owner === owner);
  if (at < 0) return;
  layers.splice(at, 1);
  const asked = layers.findIndex((layer) => layer.owner === question);
  if (asked < 0 || !layers.slice(asked).some(({ dirty }) => dirty)) question = null;
  queueMicrotask(() => owner.gone?.(false));
}
function overlay(self: () => any) {
  let open = false; // until it is told that it closed, which is after what runs now
  const at = () => layers.findIndex((layer) => layer.owner === self());
  const blocked = () => layers.slice(at() + 1).some(({ dirty }) => dirty);
  const end = (committed: boolean) => {
    question = null;
    for (const { owner } of layers.splice(at()).reverse()) queueMicrotask(() => owner.gone?.(committed && owner === self()));
    return true;
  };
  return {
    get dirty() {
      return layers[at()]?.dirty ?? false;
    },
    open() {
      if (open) return;
      open = true;
      question = null;
      layers.push({ owner: self(), dirty: false });
    },
    close: () => void (at() >= 0 && (layers[at()].dirty || blocked() ? (question = self()) : end(false))),
    dismiss: () => dismiss(self()),
    commit: () => at() >= 0 && !blocked() && end(true),
    is_open: () => open,
    set_dirty: (dirty: boolean) => void (at() >= 0 && (layers[at()].dirty = dirty)),
    gone(committed: boolean) {
      open = false;
      self().left?.(committed, cx);
    },
  };
}

let notified = 0;
let failed: any[] = [];
let sent: any[] = [];
let ran: string[] = [];
let toasts: any[][] = [];
let copied: string[] = [];
let replies: Record<string, any> = {};
/** The answers a test gives when it wants to, by command, the first asked for first. */
let held: Record<string, Promise<any>[]> = {};
function hold(type: string) {
  let answer!: (data?: any) => void;
  (held[type] ??= []).push(new Promise((done) => (answer = done)));
  return async (data?: any) => (answer(data), settle());
}
const cx: any = {
  notify: () => void notified++,
  spawn: (work: (cx: any) => Promise<void>) => void work(cx).catch((error) => failed.push(error)),
  sleep: () => new Promise((done) => setImmediate(done)),
  write_to_clipboard: (text: string) => void copied.push(text),
};
/** Lets everything that was started come to its end, and draws what comes of it: what is drawn is what hears that a layer closed. */
async function settle() {
  for (let turn = 0; turn < 3; turn++) await new Promise((done) => setImmediate(done));
  if (failed.length > 0) throw failed.shift();
  draw();
}

let now: any = {};
/** The view's `watch`es: a change of one is what draws it again. */
let watches: { select: (s: any) => any; value: any }[] = [];
let redrawn = 0;
let telling = false;
/** The store's slices are replaced, and who watches is told, as `deckhand.js` does. */
function update(slices: any) {
  if (telling) throw new Error("a selector changes the store"); // those after it would then hear of an older state last
  now = { ...now, ...slices };
  telling = true;
  try {
    for (const one of watches) {
      const value = one.select(now);
      if (!Object.is(value, one.value)) redrawn++;
      one.value = value;
    }
  } finally {
    telling = false;
  }
}
/** The core puts its focus somewhere: `settings:web_pair` has a target. */
function focus(widget: string) {
  const [focus_widget, focus_target] = widget.split(":");
  const { focus_target: _, ...navigation } = now.navigation ?? {};
  update({ navigation: { ...navigation, focus_widget, ...(focus_target && { focus_target }) } });
}
const setUi = (partial: any) => update({ ui: { ...now.ui, ...partial } });
async function command(request: any) {
  sent.push(request);
  await null; // it is sent when what runs now is done
  const reply = (await held[request.type]?.shift()) ?? replies[request.type];
  if (request.type === "set_focus" && reply?.ok !== false) focus(request.widget); // a change comes before the result
  return reply?.ok === false ? reply : { ok: true, data: reply };
}

const made = (names: string[], make: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => make(name, args) }]));
// A stand-in is every test file's: the panel gets these under names of its own, or it would be given the
// ones of the file that ran first.
plugin({
  name: "the settings' own stand-ins",
  setup: (build) => void build.onLoad({ filter: /panels\/settings\/\w+\.js$/ }, ({ path }) => ({ loader: "js", contents: readFileSync(path, "utf8").replace(/from "(deckhand|deckhand-ui|gpui-kit)"/g, 'from "settings-test/$1"') })),
});
mock.module("settings-test/gpui-kit", () => ({ View: class {}, div: () => element("div", []) }));
mock.module("settings-test/deckhand-ui", () => ({ ...made(COMPONENTS, element), ...made(STATES, state) }));
mock.module("settings-test/deckhand", () => ({
  command, setUi,
  run: (id: string) => void ran.push(id),
  toast: (...args: any[]) => void toasts.push(args),
  store: {
    getState: () => now,
    subscribeWithSelector: () => {
      throw new Error("a subscription to the store outlives a reload of the panel");
    },
  },
  watch: (select: any) => {
    const one = { select, value: select(now) };
    watches.push(one);
    return one;
  },
}));

const { default: Settings } = (await import("../panels/settings/main.js")) as any;
const { PAGES, PAGE_OF, harnessState, pageOf, readLimit, stepText, LIMITS } = (await import("../panels/settings/model.js")) as any;
const { SHORTCUTS } = (await import("../panels/settings/shortcuts.js")) as any;
const { TABS, profileChange } = (await import("../panels/settings/tools.js")) as any;
const { machineCommand } = (await import("../panels/settings/web.js")) as any;
const { steps } = (await import("../panels/settings/harnesses.js")) as any;

// ---- what the core shows ----

const CLASSES = ["library_write", "settings_write", "fs_write", "session_restart", "delete", "tab_close", "app_quit", "open_link", "panel_action"];
const harness = (id: string, more: any = {}) => ({ id, name: id, installed: true, pending: false, state: "ok", version: "1.2.3", signed_out: false, update_available: false, flag_count: 0, instruction_mode: "inherit", projects: [], accounts: [], ...more });
const accounts = (name: string) => [{ id: name, name, is_default: true, can_remove: false }, { id: `${name}-work`, name: "Work", is_default: false, can_remove: true, method: "Google account", sign_in: "signed_in", models: 3 }];
const settings = {
  theme: "standard", appearance: "dark", text_size: "default", term_text_pt: 14, reduce_motion: false, dim_panes_off: false, can_manage_tools: true, subagent_project: "/code/one",
  last_harness: "claude", project_harnesses_invalid: true, agent_name: "Atlas", pi_path: "", web_listen: "", memory_fts_retention: 90,
  items: REGISTRY.map(({ id, label, kind }) => ({ id, label, hint: "", keywords: "", badge: "", ...(kind === "Switch" && { value: true }) })),
  looks: [{ id: "study06", name: "Study 06" }, { id: "standard", name: "Standard" }],
  undo: { change_id: 41, area: "tools" },
  memory_projects: [{ id: 2, label: "Two", linked: false }],
  choices: { sound: ["none", "tink"], models: [{ id: "a/model", thinking: true }] },
  harnesses: [
    harness("pi", { flag_count: 2, projects: [{ project_id: 1, name: "One", account_source: "global", model_source: "project", thinking_source: "harness", flags_source: "harness" }] }),
    harness("claude", { update_available: true, state: "too_old" }), harness("codex", { signed_out: true }), harness("agy", { installed: false, state: "missing", version: "" }), harness("copilot", { pending: true }),
  ],
  claude_accounts: accounts("claude"), codex_accounts: accounts("codex"), agy_accounts: accounts("agy"),
  harness_overlays: [{ id: "o1", harness: "pi", scope: "mod", row_id: "pi-subagents", status: "pending", content: { min_version: "1.0.0", install_cmd: "pi install x", update_cmd: "" } }, { id: "o2", harness: "claude", scope: "user", row_id: "claude", status: "active", content: { min_version: "2.0.0" } }],
  plugins: [{ harness: "claude", account: "", name: "review", enabled: true }],
  mcp_servers: [{ harness: "claude", account: "", name: "docs", transport: "stdio", origin: "user" }],
  skills: [
    { id: "review", name: "review", source: "deckhand", status: "active", enabled: true, trusted: false, version: 3, path: "/s/review/SKILL.md", description: "Reviews", harness: "", projects: [] },
    { id: "draft", name: "draft", source: "deckhand", status: "draft", enabled: false, trusted: true, version: 1, path: "/s/draft/SKILL.md", locked: true },
    { id: "old", name: "old", source: "deckhand", status: "archived", enabled: false, trusted: true, version: 2, path: "/s/old/SKILL.md" },
    { id: "native:claude:0", name: "own", source: "native", harness: "claude", enabled: true, trusted: false, path: "/n/own" },
  ],
  subagent_templates: [{ id: "blank", title: "Blank", description: "" }, { id: "docs-writer", title: "Docs writer", description: "Writes docs" }],
  subagent_native: [{ name: "helper", harness: "claude", scope: "global", path: "/n/helper.md", can_archive: true, already_in_deckhand: false }],
  subagent_profiles: [
    { id: "worker", name: "Worker", role: "worker", scope: "global", builtin: true, customized: true, archived: false, path: "/a/worker.md", hash: "h1", harnesses: ["pi"], project_cwd: "" },
    { id: "mine", name: "Mine", role: "mine", scope: "project", builtin: false, archived: false, path: "/code/one/.deckhand/agents/mine.md", hash: "h2", project_cwd: "/code/one" },
    { id: "gone", name: "Gone", role: "gone", scope: "global", builtin: false, archived: true, path: "/a/.archived/gone.md", hash: "h3", project_cwd: "" },
  ],
  safety: {
    permission_level: "balanced", permission_summary: "Asks before what cannot be undone.", permission_levels: { strict: "s", balanced: "b", free: "f" }, trust_root_note: "Agents never change this page.",
    dial_mods: "strict", dial_atlas_memory: "balanced", dial_atlas_skills: "balanced", dials_mixed: true, confirm_overrides_count: 1, atlas_learns: true, mods_enabled: true, mods_paused: false,
  },
  confirm_policy: ["script", "control", "panel"].flatMap((caller) => CLASSES.map((name) => ({ caller, class: name, mode: "ask" }))),
  close_confirm: ["pi", "shell", "editor"].map((tab_kind) => ({ tab_kind, rule: "auto" })),
  job_limits: Object.fromEntries(Object.keys(LIMITS).map((id) => [id, 5])),
  machines: { enabled: true, reachable: false, items: [{ no: 1, name: "nuc", status: "online", label: "Online", action: "", target: "me@nuc" }, { no: 2, name: "far", status: "needs_login", label: "Needs login", action: "Log in…" }, { no: 3, name: "new", status: "not_installed", label: "Not installed", action: "Install…" }] },
  web: { enabled: true, listening: true, failed: false, address: "http://mac:7433", devices: [{ id: "d1", name: "Phone", paired: 1, last_seen: 2, linked: true }] },
  notifications: ["finished", "waiting", "errors", "jobs"].map((kind) => ({ kind, bell: true, os: "background", sound: "none" })),
  updates: { current: "0.9.0", phase: "none", latest: "0.9.1", offered: true, signed: true, checks_off: false, can_install: true, last_ok: 3 },
};
const EDIT = { path: "/s/review/SKILL.md", hash: "h", version: 3, description: "Reviews", text: "1. Read\n2. Check\n", harnesses: [], projects: [] };
const PROFILE = { path: "/a/worker.md", role: "worker", scope: "global", project_cwd: "", text: "Work.", frontmatter: "---\nname: worker\n---\n", description: "Works", model: "", thinking: "high", mode: "writer", harnesses: ["pi"], tools: [], skills: [], mcp_servers: [], hash: "h1" };
const tool = (id: string, kind: string, source = "global") => ({ name: id, owner: "", origin: `/files/${id}`, version: "", local: false, locked: false, resolution: { id, kind, on: true, source, reason: "Because.", global: "on", workspace: "on" } });
const REPLIES = {
  atlas_overview: { paths: { mods_dir: "/home/me/.local/share/deckhand/mods" } },
  catalog_list: { managed_only_default: false, managed_only_here: "on", managed_only_effective: false, tools: [tool("skill:review", "skills"), tool("skill:draft", "skills", "lock"), tool("subagent:worker", "subagents"), tool("profile:project:mine", "subagents"), tool("prompt:pi:go", "prompts"), tool("extension:x", "extensions")] },
  adoption_list: { adoptions: [{ id: "b1", kind: "skill_removed", source_path: "/s/lost", restored: false }] },
  skill_list: { edit: EDIT },
  subagent_profiles_get: { edit: PROFILE },
  skill_adopt: { dry_run: true, slug: "own", digest: "dg", file_count: 1, can_archive: true },
  skills_adopt_all: { dry_run: true, digest: "all", items: [{ slug: "own" }] },
  skill_verify: { name: "review", lint_ok: true, status: "ready", checks: [["bun", "test"]], checks_digest: "cd", commands_missing: [] },
  instructions_get: { global: { text: "Be kind.", hash: "g" }, harnesses: { pi: { mode: "append", override_text: "Pi.", override_hash: "p" } } },
  prompt_create: { path: "/p/go.md" },
  instruction_plan: { plans: [{ layers: [{ kind: "shared", path: "~/AGENTS.md", delivery: "managed", reason: "" }, { kind: "native_unmanaged", path: "/n/CLAUDE.md", delivery: "native", reason: "", digest: "nd" }], conflicts: ["Both name a style"], managed_text: "Be kind.", evidence: { status: "stale" } }], targets: [] },
  instructions_adopt: { dry_run: true, source_path: "/n/CLAUDE.md", dest_path: "/d/claude.md", digest: "nd", conflict: true, can_archive: true },
  setup_template_apply: { preview: { rev: 3, items: [{ id: "skill:review", mode: "on", status: "applies" }, { id: "extension:x", mode: "off", status: "blocked", reason: "policy" }] } },
  skills_trust_all: { trusted_count: 1, failed: [] },
  web_pair: { code: "ABC-123", expires_in: 300, until: 9, address: "http://mac:7433" },
  mod_check: { checked: 2, out_of_band: [] },
  grant_list: {
    grants: [{ id: 7, agent: { harness: "pi", profile: "default" }, actions: ["skill", "theme"], targets: ["project:1", "file:/etc/a:b", "project:99"], duration: "until_revoked", state: "active", last_used_ts: 5 }, { id: 8, agent: { harness: "codex", profile: "default" }, actions: ["skill"], targets: [], duration: "session", state: "paused" }],
    groups: [{ id: 9, grant: 7, target: "skill:review", commits: 2, last_ts: 4, state: "closed" }], propose_only: ["mods"],
  },
};
const CORE = {
  settings,
  status: { left_open: true, right_open: true, right_width: 320 },
  tools: {
    project: { id: 1, label: "One", harness: "claude" },
    templates: {
      error: "",
      items: [
        { id: "t1", rev: 3, name: "Reviewer", harness: "claude", model: "opus", selections: [{ id: "skill:review", mode: "on" }, { id: "extension:x", mode: "off" }] },
        { id: "t2", rev: 1, name: "Plain", harness: "pi", model: "", selections: [] },
      ],
      links: [{ project: 2, label: "Two", template: "t1", mode: "live", pinned_rev: 0, applied_rev: 2, preview: { rev: 3, items: [{ id: "skill:review", mode: "on", status: "applies" }, { id: "extension:x", mode: "off", status: "missing", reason: "not installed" }] } }],
    },
  },
  workspaces: { selected: 1, items: [{ id: 1, name: "one", label: "One", group: "projects" }, { id: 2, name: "two", label: "Two", group: "projects" }] },
  atlas: {
    mods: { items: [{ id: "m", name: "M", status: "pending_approval", waiting_approval: true, hash: "mh", pending_caps: ["exec"], caps: [], has_previous: true }, { id: "n", name: "N", status: "loaded", caps: ["ui"] }, { id: "o", name: "O", status: "disabled", hold: "disabled", caps: [], hash: "oh" }, { id: "p", name: "P", status: "disabled_blame", hold: "blamed", caps: [], hash: "ph" }] },
    log: { items: [{ change_id: 40, ts: 3, actor: "pi", action: "update", summary: "Changed review", undoable: true }] },
  },
  navigation: { focus_widget: "", left_tab: "sessions", left_open: true, home_open: false },
  ui: {},
};

// ---- what is on screen ----

let view: any;
/** Every element under one, itself first, wherever it was given. */
function all(root: any): Drawn[] {
  const { drawn } = root;
  const inside = (value: any): Drawn[] => (Array.isArray(value) ? value.flatMap(inside) : value?.drawn ? all(value) : []);
  return [drawn, ...inside(drawn.args), ...drawn.calls.flatMap((call: Call) => inside(call.args))];
}
const draw = () => all(view.render(cx));
const mounted = (drawn: Drawn[]) => drawn.flatMap((one) => [one.args, ...one.calls.map((call) => call.args)].flat()).filter((given) => STATES.includes(given?.kind));
const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
const last = (one: Drawn, method: string) => one?.calls.findLast((call) => call.name === method)?.args[0];
const ids = () => draw().filter((one) => ["Button", "IconButton", "Switch", "SegmentedControl", "Tabs", "SettingRow"].includes(one.component)).map((one) => one.args[0]);

async function press(id: string) {
  const button = named("Button", id)[0];
  if (!button) throw new Error(`there is no button ${id}`);
  if (last(button, "disabled")) throw new Error(`${id} is disabled`);
  last(button, "on_click")({}, cx);
  await settle();
}
async function flip(id: string, on: boolean) {
  last(named("Switch", id)[0], "on_change")(on, cx);
  await settle();
}
/** Chooses a segment by its words. */
async function choose(id: string, label: string) {
  const [control] = named("SegmentedControl", id);
  last(control, "on_select")(control.args[1].indexOf(label), cx);
  await settle();
}
/** Chooses the project the tools are shown for. */
async function scope(project: string) {
  view.scope.set_value(project);
  last(named("Select", view.scope)[0], "on_change")(project, cx);
  await settle();
}
const select = async (key: string, value: string) => {
  last(named("Select", view.selects[key])[0], "on_change")(value, cx);
  await settle();
};
const save = async (key: string, value: string) => {
  view.edits[key].current = value; // the row shows it from then on, whatever comes of it
  last(named("InlineEditRow", view.edits[key])[0], "on_save")(value, cx);
  await settle();
};
const field = (key: string) => view.form.fields.find((one: any) => one.key === key).state;
async function fill(values: Record<string, string>) {
  for (const [key, value] of Object.entries(values)) field(key).set_value(value);
  last(named("FormModal", view.dialog)[0], "on_submit")(cx);
  await settle();
}
/** Answers a question with yes. */
async function sure() {
  if (!view.sure.is_open()) throw new Error("nothing is asked");
  view.sure.commit();
  last(named("ConfirmModal")[0], "on_confirm")(cx);
  await settle();
}
/** What was sent, but for what the page reads for itself and where it has the core look. */
const changes = () => sent.filter(({ type }) => !["catalog_list", "adoption_list", "grant_list", "set_focus"].includes(type));
const focuses = () => sent.filter(({ type }) => type === "set_focus").map(({ widget }) => widget);
/** The user closes it: Escape, Cancel or a click outside. */
const escape = async () => (view.shell.close(), await settle());

/** The pages, and those of the tools: how each is reached. */
const SCENES: [string, () => void][] = PAGES.flatMap(([page]: string[]) =>
  page === "tools" ? TABS.map((name: string, tab: number) => [`tools: ${name}`, () => void view.set(cx, { page, tab })]) : page === "harnesses" ? settings.harnesses.map(({ id }) => [`harnesses: ${id}`, () => void view.set(cx, { page, harness: id })]) : [[page, () => void view.set(cx, { page })]],
);
/** What can be unfolded or shown on top of a page. */
const DETAILS = [{}, ...[0, 1, 2, 3].map((i) => ({ unfolded: `skill-${i}` })), ...[0, 1, 2].map((i) => ({ unfolded: `profile-${i}` })), { unfolded: "grant-0", granting: { harness: "pi", actions: ["skill"], project: 0 }, pairing: REPLIES.web_pair, planned: { harness: "claude", id: 1, name: "One", plan: REPLIES.instruction_plan.plans[0] } }];

async function start(core: any = CORE) {
  [sent, ran, toasts, copied, failed, watches, layers] = [[], [], [], [], [], [], []];
  [replies, held, question] = [{ ...REPLIES }, {}, null];
  notified = 0;
  now = core;
  view = new Settings();
  view.init(undefined, cx);
  await settle();
}
async function open(page?: string) {
  setUi({ settings_open: true });
  if (page) view.show(page, cx);
  await settle();
  sent = [];
}

beforeEach(() => start());

// ---- the tests ----

describe("the panel's files", () => {
  test("the manifest puts it over the window", () => {
    expect(JSON.parse(readFileSync(`${PANEL}/panel.json`, "utf8"))).toEqual({ slot: "overlays", order: 30 });
    expect(JSON.stringify(JSON.parse(read("layouts/main.json")).layers)).toContain('"overlays"');
  });

  test("every script keeps to the kit, with no exception", () => {
    expect(FILES).toContain("main.js");
    for (const file of FILES) {
      const source = readFileSync(`${PANEL}/${file}`, "utf8");
      expect([file, lint(source, file)]).toEqual([file, []]);
      expect(source).not.toContain("kit-lint-allow");
      for (const [, module] of source.matchAll(/from "([^"]+)"/g)) expect(["deckhand", "deckhand-ui", "gpui-kit", ...FILES.map((name) => `./${name}`)]).toContain(module);
    }
  });

  test("the shortcuts are those of keys.json, in the words of the window's own actions", () => {
    const rows = SHORTCUTS.flatMap(([, rows]: any) => rows);
    expect(Object.fromEntries(rows.map(([id, , keys]: string[]) => [id, keys]))).toEqual(JSON.parse(read("keys.json")));
    const labels = new Map([...read("../crates/deckhand-kit/src/actions.rs").matchAll(/^\s*a\("(\w+)", "((?:[^"\\]|\\.)*)"/gm)].map(([, id, label]) => [id, label]));
    for (const [id, label] of rows) expect([id, label]).toEqual([id, labels.get(id)]);
  });
});

describe("open and closed", () => {
  const closed = () => {
    const drawn = draw();
    expect(drawn.map(({ component }) => component)).toEqual(["div"]);
    expect(drawn[0].calls).toEqual([{ name: "hidden", args: [] }]);
    expect(mounted(drawn)).toEqual([]);
  };

  test("closed it is one hidden element, and asks the core for nothing", async () => {
    closed();
    expect(sent).toEqual([]);
    await start({}); // before the core has said anything
    closed();
  });

  test("the window's own flag opens it, and closing it takes the flag back", async () => {
    await open();
    expect(named("SettingsShell")).toHaveLength(1);
    await escape();
    expect(now.ui.settings_open).toBe(false);
    expect(changes()).toEqual([]);
    closed();
  });

  test("the core's focus opens it at the setting it points at, and closing it gives the focus back", async () => {
    for (const [target, page, more] of [["web_pair", "web", {}], ["codex_accounts", "harnesses", { harness: "codex" }], ["mods_enabled", "tools", { tab: 4 }], ["", "tools", {}]] as const) {
      sent = [];
      focus(target ? `settings:${target}` : "settings");
      expect(focuses()).toEqual([]); // it is there already
      await settle();
      expect(named("SettingsShell")[0].args[2]).toBe(page);
      expect(view).toMatchObject(more);
      await escape();
      expect([focuses(), now.navigation.focus_widget]).toEqual([[""], ""]);
      closed();
    }
  });

  test("it stays while either still has it open, and nothing stays over the window when neither does", async () => {
    await open("harnesses");
    setUi({ settings_open: false });
    await settle();
    expect(view.shell.is_open()).toBe(true);
    await press("instructions-global-edit");
    expect(view.dialog.is_open()).toBe(true);
    focus("");
    await settle();
    expect([view.shell, view.dialog, view.sure].map((overlay) => overlay.is_open())).toEqual([false, false, false]);
    closed();
  });

  test("what is read when it opens is drawn when it comes, though a selector asked for it", async () => {
    view.page = "tools";
    setUi({ settings_open: true });
    expect(sent.map(({ type }) => type)).toEqual(["set_focus", "catalog_list", "adoption_list"]);
    [redrawn, notified] = [0, 0];
    await settle();
    expect(redrawn).toBeGreaterThan(0); // `cx.notify()` would draw nothing here
    expect(named("Switch", "skill-0-on")).toHaveLength(1);
  });

  test("it is open from the start when the store says so", async () => {
    await start({ ...CORE, ui: { settings_open: true } });
    expect(named("SettingsShell")).toHaveLength(1);
    expect(view.selects.look.value()).toBe("standard");
  });

  test("closed, no change of the store is looked into, wakes it or is subscribed to", async () => {
    const trap = (name: string) => new Proxy({}, { get: (_, key) => { throw new Error(`${name}.${String(key)} was read`); } });
    const wakes = () => {
      [redrawn, sent] = [0, []];
      const before = watches.map(({ value }) => value);
      for (const name of ["settings", "status", "sessions", "atlas", "mods", "jobs"]) update({ [name]: trap(name) });
      update({ sessions: { open: [{ id: 9 }] }, workspaces: { selected: 2, items: [] }, notifications: { items: [] } });
      expect(watches.map((one) => Object.is(one.select(now), one.value))).toEqual(watches.map(() => true));
      expect([redrawn, watches.map(({ value }, i) => Object.is(value, before[i])), sent]).toEqual([0, before.map(() => true), []]);
    };
    expect(watches.length).toBeGreaterThan(6);
    wakes();
    await start();
    await open("tools");
    await escape();
    wakes(); // and so again after it was open
    update({ settings, status: CORE.status, workspaces: CORE.workspaces, atlas: CORE.atlas });
    await open("safety");
    redrawn = 0;
    update({ settings: { ...settings, theme: "warm" } });
    expect(redrawn).toBe(1); // open, it is drawn again
  });

  test("each of the core's widgets for Settings opens its own page", async () => {
    const [, body] = read("../../src/core/commands.odin").match(/settings_focus :: proc\(widget: string\) -> bool \{([^}]*)\}/)!;
    const widgets = [...body.matchAll(/== "(\w+)"/g)].map(([, widget]) => widget);
    widgets.push("shortcuts"); // a sheet of its own to the core, and a part of Settings here
    const PLACES: Record<string, any> = { shortcuts: { page: "alerts" }, settings: { page: "alerts", tab: 1 }, settings_tools: { page: "tools", tab: 0 }, settings_crew: { page: "tools", tab: 3 }, settings_mods: { page: "tools", tab: 4 }, settings_instructions: { page: "harnesses" } };
    expect(widgets.sort()).toEqual(Object.keys(PLACES).sort());
    for (const widget of widgets) {
      Object.assign(view, { page: widget === "shortcuts" ? "tools" : "alerts", tab: 1 });
      sent = [];
      focus(widget);
      await settle();
      // (the core gathers what the other pages show only for a focus on Settings itself)
      expect([widget, view.shell.is_open(), focuses()]).toEqual([widget, true, widget === "shortcuts" ? ["settings"] : []]);
      expect(view).toMatchObject(PLACES[widget]);
      await escape();
      expect([widget, focuses().at(-1), now.navigation.focus_widget]).toEqual([widget, "", ""]);
      closed();
    }
    // from one to the other while it is open — must invalidate the GPUI view
    focus("settings_crew");
    const before = redrawn;
    focus("settings_mods");
    expect([view.tab, redrawn > before]).toEqual([4, true]);
  });

  test("moving focus elsewhere while set_focus('settings') is in flight does not clobber the new focus", async () => {
    const release = hold("set_focus");
    sent = [];
    setUi({ settings_open: true });
    expect(focuses()).toEqual(["settings"]);
    // external focus moves to palette before set_focus("settings") resolves
    focus("palette");
    await settle();
    expect(focuses()).toEqual(["settings"]); // never sent set_focus("") over "palette"
    await release({ ok: true });
  });

  test("the window's own flag has the core look at Settings too, which is when it gathers the lists", async () => {
    setUi({ settings_open: true });
    await settle();
    expect([focuses(), now.navigation.focus_widget]).toEqual([["settings"], "settings"]);
    await escape();
    expect([focuses(), now.navigation.focus_widget]).toEqual([["settings", ""], ""]);
    // closed before the core has answered: it does not come back, and the core is not left there
    sent = [];
    setUi({ settings_open: true });
    draw();
    view.shell.close();
    await settle();
    expect([focuses(), now.navigation.focus_widget, view.shell.is_open()]).toEqual([["settings", ""], "", false]);
    closed();
    // and opened again before the core knows it was closed
    await open();
    sent = [];
    view.shell.close();
    await Promise.resolve();
    await Promise.resolve();
    setUi({ settings_open: true });
    await settle();
    expect([focuses(), now.navigation.focus_widget, view.shell.is_open()]).toEqual([["", "settings"], "settings", true]);
  });

  test("it goes when the window goes elsewhere, and asks nothing over that", async () => {
    const navigation = (more: any) => () => update({ navigation: { ...now.navigation, ...more } });
    const WAYS: [string, () => void, string[]][] = [
      ["notifications", () => focus("notifications"), []],
      ["Atlas", () => focus("atlas:chat"), []],
      ["nothing", () => focus(""), []],
      ["jobs", navigation({ left_tab: "all_jobs" }), [""]],
      ["mods", navigation({ left_tab: "mods" }), [""]],
      ["home", navigation({ home_open: true }), [""]],
      ["palette", () => setUi({ palette_open: true }), [""]],
    ];
    for (const [name, go, released] of WAYS) {
      for (const typed of ["nothing", "a form", "a row"]) {
        await start();
        await open("web");
        if (typed === "a form") {
          await press("machine-add");
          field("target").set_value("me@box");
          expect(view.dialog.dirty).toBe(true);
        }
        if (typed === "a row") {
          view.edits.web_listen.edit();
          view.edits.web_listen.type("1.2.3.4:5");
        }
        go();
        await settle();
        expect([name, typed, view.shell.is_open(), view.dialog.is_open(), question, layers, now.ui.settings_open]).toEqual([name, typed, false, false, null, [], false]);
        expect([name, focuses()]).toEqual([name, released]); // what has the focus now keeps it
        closed();
      }
    }
    // a change that goes nowhere leaves it
    await start();
    await open("web");
    update({ navigation: { ...now.navigation, left_open: false }, sessions: { open: [] } });
    await settle();
    expect(view.shell.is_open()).toBe(true);
  });

  test("what the window opened over it stays, whatever is typed under that", async () => {
    for (const typed of ["nothing", "a form", "a form that is asked about", "a row"]) {
      await start();
      await open("web");
      if (typed.startsWith("a form")) {
        await press("machine-add");
        field("target").set_value("me@box");
      }
      if (typed === "a form that is asked about") view.dialog.close();
      if (typed === "a row") {
        view.edits.web_listen.edit();
        view.edits.web_listen.type("1.2.3.4:5");
      }
      const under = { nothing: [view.shell], "a row": [view.shell, view.edits.web_listen] }[typed] ?? [view.shell, view.dialog];
      const palette = state("OverlayState", ["modal"]);
      const asked = question;
      palette.open();
      question = asked; // the worst of it: still asked when Settings goes
      expect([typed, layers.map(({ owner }) => under.indexOf(owner))]).toEqual([typed, [...under.keys(), -1]]);
      setUi({ palette_open: true });
      await settle();
      expect([typed, layers.length, layers[0]?.owner === palette, palette.is_open(), question]).toEqual([typed, 1, true, true, null]);
      expect([typed, view.shell.is_open(), view.dialog.is_open(), now.ui.settings_open]).toEqual([typed, false, false, false]);
      closed();
    }
  });

  test("the palette is opened from it after it has closed", async () => {
    await open("alerts");
    last(named("Button", "shortcuts-open")[0], "on_click")({}, cx);
    expect([ran, focuses(), now.ui.settings_open]).toEqual([["palette"], [""], false]); // the focus is given back before the palette takes it
    await settle();
    expect([view.shell.is_open(), focuses()]).toEqual([false, [""]]);
  });
});

describe("the pages", () => {
  beforeEach(() => open());

  test("are six, with the settings on them in what the search looks at", () => {
    const [shell] = named("SettingsShell");
    expect(shell.args[1].map(([id]: string[]) => id)).toEqual(["appearance", "harnesses", "tools", "safety", "web", "alerts"]);
    for (const { id, label } of REGISTRY) expect([id, shell.args[1].find(([page]: string[]) => page === PAGE_OF[id])?.[3].includes(label)]).toEqual([id, true]);
  });

  test("each says something, before the core has and after", async () => {
    const titles = () => named("SettingsGroup").map((one) => one.args[0]);
    const seen: Record<string, string[]> = {};
    for (const [name, show] of SCENES) {
      show();
      seen[name] = titles();
      expect(seen[name].length).toBeGreaterThan(0);
    }
    expect(seen.appearance).toEqual(expect.arrayContaining(["Look", "Layout", "Edit UI", "Folders"]));
    expect(seen["harnesses: claude"]).toEqual(expect.arrayContaining(["Coding agents", "Claude Code accounts", "Instructions", "Setup rules"]));
    expect(seen.safety).toEqual(expect.arrayContaining(["Permission level", "When Deckhand asks you", "When you close a tab", "Job limits", "Memory", "Agent access", "Undo"]));
    expect(seen.web).toEqual(["Web access", "Paired browsers", "Machines"]);
    expect(seen.alerts).toEqual(expect.arrayContaining(["Updates", "Finished", "Needs you", "Errors", "Jobs", "Shortcuts"]));

    await start({ ui: { settings_open: true } });
    for (const [, show] of SCENES) {
      show();
      expect(titles().length).toBeGreaterThan(0);
    }
  });

  test("every switch of the core's registry is on one of them, once", () => {
    const seen = SCENES.filter(([name]) => !name.startsWith("harnesses: ") || /: (pi|claude|codex)$/.test(name)).flatMap(([, show]) => (show(), ids()));
    for (const { id } of REGISTRY.filter(({ kind }) => kind === "Switch")) expect([id, seen.filter((one) => one === `${id}-switch`).length]).toEqual([id, 1]);
  });

  test("ids are said once, and a state is drawn in one place, on every page and in every form", async () => {
    const check = (where: string) => {
      const [said, states] = [ids(), mounted(draw())];
      expect([where, said.filter((id, i) => said.indexOf(id) !== i)]).toEqual([where, []]);
      expect([where, states.filter((one, i) => states.indexOf(one) !== i).map(({ kind, args }) => [kind, ...args])]).toEqual([where, []]);
    };
    for (const [name, show] of SCENES) {
      for (const detail of DETAILS) {
        show();
        view.set(cx, detail);
        check(name);
      }
    }
    // there and back again: the same states, not new ones
    const states = () => mounted(draw());
    view.set(cx, { page: "safety" });
    const first = states();
    view.set(cx, { page: "web" });
    expect(states()).not.toEqual(first);
    view.set(cx, { page: "safety" });
    expect(states().every((one, i) => one === first[i])).toBe(true);
    view.set(cx, { page: "harnesses", harness: "agy" });
    await press("agy-account-add");
    check("a form over a page");
  });

  const done = async () => (last(named("FormModal", view.shell)[0], "on_submit")(cx), await settle());
  /** The form is told of Enter first, and the field of its own right after. */
  const enter = async () => {
    last(named("FormModal", view.shell)[0], "on_submit")(cx);
    view.search.fire("submit");
    await settle();
  };

  test("the search takes Enter to the first page that has it; without one, Enter is Done", async () => {
    // a label is found by its letters in order, as the list finds it, and the words as they are
    for (const [query, page] of [["pairing", "web"], ["w m p", "web"], ["Harnss", "harnesses"], ["claude code", "harnesses"], ["zzz", "harnesses"]]) {
      view.search.set_value(query);
      await enter();
      expect([query, view.page, view.search.value(), view.shell.is_open()]).toEqual([query, page, "", true]);
    }
    await enter();
    expect(view.shell.is_open()).toBe(false);
  });

  test("Done closes it whatever is in the search", async () => {
    for (const query of ["", "pairing", "zzz"]) {
      await open();
      view.show("alerts", cx);
      view.search.set_value(query);
      await done();
      expect([query, view.shell.is_open(), view.page, now.ui.settings_open]).toEqual([query, false, "alerts", false]);
    }
  });
});

describe("what is changed", () => {
  /** Opens a page, does one thing, and expects just these commands. */
  const does = async (page: string, act: () => Promise<any>, ...commands: any[]) => {
    await open(page);
    await act();
    expect(changes()).toEqual(commands);
  };

  test("the look", async () => {
    await does("appearance", () => select("look", "warm"), { type: "set_theme", name: "warm" });
    await does("appearance", () => choose("appearance-mode", "Light"), { type: "set_appearance", mode: "light" });
    await does("appearance", () => choose("appearance-mode", "Dark")); // it is that already
    await does("appearance", () => choose("text-size", "Large"), { type: "set_text_size", size: "large" });
    await does("appearance", () => press("term-text-more"), { type: "set_terminal_text_size", pt: 15 });
    await does("appearance", () => flip("reduce_motion-switch", true), { type: "set_reduce_motion", on: true });
    await does("appearance", () => flip("dim_panes-switch", false), { type: "set_dim_panes", on: false });
    expect(view.selects.look.options.map(({ value }: any) => value)).toEqual(["standard", "deckhand", "ghostty", "warm", "study06"]);
  });

  test("the layout and the window's own files", async () => {
    await open("appearance");
    await press("kit-gallery-open");
    expect([now.ui.kit_gallery, view.shell.is_open()]).toEqual([true, false]);
    // the core takes no path from ~, and says where the mods are, which are beside it
    await does("appearance", () => press("ui-folder-open"), { type: "atlas_overview" }, { type: "open_workspace", path: "/home/me/.local/share/deckhand/ui" });
    expect(view.shell.is_open()).toBe(false);
    replies.atlas_overview = { paths: { mods_dir: "" } };
    await does("appearance", () => press("ui-folder-open"), { type: "atlas_overview" });
    expect([copied.length, toasts.length]).toEqual([1, 1]);
    await open("appearance");
    await press("layout-reset-go");
    expect(changes()).toEqual([{ type: "set_layout", left_open: true, right_open: true, left_width: 300, right_width: 320, drawer_width: 420, drawer_pinned: false }]);
    expect(named("Kbd").map((one) => one.args[0])).toContain("ctrl-alt-shift-escape");
  });

  test("accounts, with the commands of their own agent", async () => {
    await open("harnesses");
    for (const [harness, use, remove, add] of [
      ["claude", { type: "set_claude_account_default", harness: "claude" }, { type: "remove_claude_account", harness: "claude" }, { type: "add_claude_account", harness: "claude", dir: "/me/.x", label: "X" }],
      ["codex", { type: "set_claude_account_default", harness: "codex" }, { type: "remove_claude_account", harness: "codex" }, { type: "add_claude_account", harness: "codex", dir: "/me/.x", label: "X" }],
      ["agy", { type: "set_antigravity_account_default" }, { type: "remove_antigravity_account" }, { type: "add_antigravity_account", dir: "/me/.x", label: "X", method: "oauth-personal" }],
    ] as const) {
      view.set(cx, { harness });
      sent = [];
      await press(`${harness}-account-1-use`);
      await press(`${harness}-account-1-remove`);
      expect([view.sure.is_open(), changes().length]).toEqual([true, 1]); // asked first
      await sure();
      await press(`${harness}-account-add`);
      field("dir").set_value("~/.x"); // the core knows ~ only for Antigravity's
      expect([harness, named("Text", "Give the whole path, from /.").length]).toEqual([harness, harness === "agy" ? 0 : 1]);
      await fill({ dir: "/me/.x", label: "X" });
      expect(changes()).toEqual([{ ...use, account: `${harness}-work` }, { ...remove, account: `${harness}-work` }, add]);
      expect(ids()).not.toContain(`${harness}-account-0-remove`);
    }
  });

  test("safety: one level is the core's own command, which takes back the confirmations' own rules too", async () => {
    await does("safety", () => choose("permission-level", "Free"), { type: "set_permission_level", level: "free" });
    // also the level that is shown: the dials may differ, and the rules
    await does("safety", () => press("permission-level-all"), { type: "set_permission_level", level: "balanced" });
    await does("safety", () => choose("permission-level", "Balanced"), { type: "set_permission_level", level: "balanced" });
    await does("safety", () => choose("dial-mods-level", "Balanced"), { type: "set_safety_dial", area: "mods", level: "balanced" });
    await does("safety", () => choose("confirm-delete-mode", "Never ask"), { type: "set_confirm_policy", caller: "control", class: "delete", mode: "auto" });
    await does("safety", () => choose("close-shell-rule", "Always"), { type: "set_close_confirm", tab_kind: "shell", rule: "always" });
    await does("safety", () => select("retention", "0"), { type: "set_memory_fts_retention", days: 0 });
    await does("safety", () => save("max_cost", "2.5"), { type: "set_job_limits", max_cost: 2.5 });
    await does("safety", () => save("loop_calls", "1"));
    expect(toasts.at(-1)).toEqual(["Loop stop: Enter a whole number of 2 or more.", "danger"]);
    await does("safety", () => save("day", "abc"));
    expect([view.edits.loop_calls.value(), view.edits.day.value()]).toEqual(["5", "5"]); // not what was typed
    await does("safety", () => press("undo-last-go"), { type: "ledger_undo", change_id: 41 });
  });

  test("tools: the library's choice, a project's own, and back to the library's", async () => {
    await open("tools");
    await flip("skill-0-on", false);
    await scope("1");
    await flip("skill-0-on", true);
    await press("skill-0-inherit");
    expect(changes().map(({ type, changes }) => [type, ...changes])).toEqual([["catalog_set_activations", "0/skill:review=off"], ["catalog_set_activations", "1/skill:review=on"], ["catalog_set_activations", "1/skill:review=inherit"]]);
    expect(last(named("Switch", "skill-1-on")[0], "disabled")).toBe(true); // locked
  });

  const FROM = "/n/CLAUDE.md";
  const setupsOf = async (project: string) => {
    await open("tools");
    await scope(project);
    view.set(cx, { tab: TABS.indexOf("Project setups") });
    await settle();
    sent = [];
  };

  test("every changed skill file is trusted at once, after a question", async () => {
    await open("tools");
    await press("skills-trust-all");
    expect(changes()).toEqual([]);
    replies.skills_trust_all = { trusted_count: 0, failed: [{ name: "review", error: "unsafe" }] };
    await sure();
    expect(changes()).toEqual([{ type: "skills_trust_all" }]);
    expect(toasts).toEqual([["Not trusted: review (unsafe)", "danger"]]);
    // an agent's own and an archived one are not Deckhand's to trust
    update({ settings: { ...settings, skills: settings.skills.map((skill) => ({ ...skill, trusted: skill.source !== "native" && skill.status !== "archived" })) } });
    expect(ids()).not.toContain("skills-trust-all");
  });

  test("a project's setup is saved with its own choices, and edited without losing them", async () => {
    replies.catalog_list = { ...REPLIES.catalog_list, tools: [tool("skill:review", "skills", "workspace"), tool("skill:draft", "skills"), { ...tool("extension:x", "extensions", "template"), resolution: { ...tool("extension:x", "extensions", "template").resolution, on: false } }] };
    await setupsOf("1");
    await press("setup-save");
    await fill({ name: "Mine", harness: "codex" });
    await press("setup-0-change");
    await fill({ name: "Reviewer 2" });
    const selections = ["skill:review=on", "extension:x=off"];
    expect(changes()).toEqual([
      { type: "setup_template_save", name: "Mine", harness: "codex", selections },
      { type: "setup_template_save", id: "t1", name: "Reviewer 2", harness: "claude", model: "opus", selections },
    ]);
  });

  test("a setup is not saved from the choices of the project that was shown before", async () => {
    const disabled = () => last(named("Button", "setup-save")[0], "disabled");
    const own = (id: string) => ({ ...REPLIES.catalog_list, tools: [tool(id, "skills", "workspace")] });
    replies.catalog_list = own("skill:one");
    await setupsOf("1");
    expect(disabled()).toBe(false);
    const [late, again] = [hold("catalog_list"), hold("catalog_list")];
    await scope("2");
    expect([disabled(), named("SettingRow", "setup-new")[0].args[1]]).toEqual([true, "Save Two's setup"]);
    await scope("1");
    await scope("2");
    await late(own("skill:late")); // of the first time: another was asked for since
    await again(own("skill:one"));
    expect(disabled()).toBe(false); // the third answer came at once
    const refused = hold("catalog_list");
    await scope("1");
    expect(disabled()).toBe(true);
    await refused({ ok: false, error: "Unreadable" });
    expect(disabled()).toBe(true);
    replies.catalog_list = own("skill:two");
    await scope("2");
    await press("setup-save");
    await fill({ name: "Second" });
    expect(changes()).toEqual([{ type: "setup_template_save", name: "Second", harness: "pi", selections: ["skill:two=on"] }]);
  });

  test("when the project of the tools goes, the library's are read", async () => {
    await open("tools");
    await scope("2");
    sent = [];
    update({ workspaces: { ...CORE.workspaces, items: CORE.workspaces.items.slice(0, 1) } });
    await settle();
    expect(sent).toContainEqual({ type: "catalog_list", project_id: 0 });
    expect(view.catalog.tools).toHaveLength(REPLIES.catalog_list.tools.length);
  });

  test("a setup says what it would do, then is used, live or pinned", async () => {
    await setupsOf("1");
    await press("setup-0-apply");
    expect(view.form.description).toContain("1 of 2 choices apply");
    expect(view.form.description).toContain("extension:x: Blocked (policy)");
    await fill({ mode: "pinned" });
    const about = { type: "setup_template_apply", template_id: "t1", project_id: 1 };
    expect(changes()).toEqual([{ ...about, preview: true }, { ...about, mode: "pinned" }]);
  });

  test("a setup is synced to who follows it, and a project unlinked from it", async () => {
    await setupsOf("2");
    expect(named("StatusPill").map((one) => one.args[1])).toContain("Sync pending");
    expect(last(named("Button", "setup-1-apply")[0], "disabled")).toBe(true); // it follows another
    await press("setup-0-sync");
    await press("setup-0-unlink");
    expect(changes()).toEqual([{ type: "setup_template_sync", template_id: "t1" }, { type: "setup_template_unlink", project_id: 2 }]);
    await setupsOf("0"); // no project
    expect(last(named("Button", "setup-save")[0], "disabled")).toBe(true);
    expect(ids().filter((id) => /^setup-\d-(apply|unlink)$/.test(id))).toEqual([]);
  });

  test("what an agent gets is read, and written when asked", async () => {
    await open("harnesses");
    await press("instructions-claude-plan");
    for (const text of ["Claude Code in One reads, in this order:", "Both name a style", "Be kind."]) expect([text, named("Text", text).length]).toEqual([text, 1]);
    replies.instruction_plan = { ...REPLIES.instruction_plan, targets: [{ status: "failed", error: "read-only disk" }] };
    await press("instructions-claude-write");
    expect(toasts).toEqual([["read-only disk", "danger"]]);
    const about = { type: "instruction_plan", project_id: 1, harness: "claude" };
    expect(changes()).toEqual([about, { ...about, apply: true }]);
    await press("instructions-claude-hide");
    expect(ids()).not.toContain("instructions-claude-write");
  });

  test("an agent's own file is copied in as it was read, for all or for that agent", async () => {
    await open("harnesses");
    await press("instructions-claude-plan");
    sent = [];
    await press("instructions-native-0-global");
    expect(view.form.description).toContain("This replaces what is there now");
    await fill({ original: "keep" });
    const kept = { type: "instructions_adopt", source_path: FROM, target: "global" };
    expect(changes().filter(({ type }) => type === "instructions_adopt")).toEqual([kept, { ...kept, expected_digest: "nd", archive_source: false, cleanup_symlinks: false }]);
    sent = [];
    await press("instructions-native-0-own");
    await fill({ mode: "replace" });
    const own = { ...kept, target: "claude" };
    expect(changes().filter(({ type }) => type === "instructions_adopt")).toEqual([own, { ...own, mode: "replace", expected_digest: "nd", archive_source: true, cleanup_symlinks: true }]);
    expect(changes().at(-1).type).toBe("instruction_plan"); // read again
  });

  const onScreen = (project: any) => update({ tools: { ...now.tools, project } });
  const TWO = { id: 2, label: "Two", harness: "claude" };

  test("what an agent gets is of the project on screen, not of the one the sidebar has selected", async () => {
    update({ workspaces: { ...CORE.workspaces, selected: 2 } });
    await open("harnesses");
    await press("instructions-claude-plan");
    await press("instructions-claude-write");
    const about = { type: "instruction_plan", project_id: 1, harness: "claude" };
    expect(changes()).toEqual([about, { ...about, apply: true }]);
    update({ workspaces: { ...CORE.workspaces, selected: 1 } });
    expect(ids()).toContain("instructions-claude-write"); // the sidebar has no say in it
    onScreen(null);
    sent = [];
    await press("instructions-claude-plan");
    expect(changes()).toEqual([{ ...about, project_id: 0 }]);
    expect(named("Text", "Claude Code reads, in this order:")).toHaveLength(1);
  });

  test("a plan goes with its project, and nothing is written or copied in from it after that", async () => {
    await open("harnesses");
    await press("instructions-claude-plan");
    const click = (id: string) => last(named("Button", id)[0], "on_click");
    const stale = ["write", "native-0-global"].map((id) => click(id === "write" ? "instructions-claude-write" : `instructions-${id}`));
    sent = [];
    onScreen(TWO);
    expect([view.planned, ids().filter((id) => /^instructions-(claude-write|native)/.test(id))]).toEqual([null, []]);
    for (const press of stale) press({}, cx);
    await settle();
    expect([changes(), toasts.length]).toEqual([[], 2]);
    onScreen(CORE.tools.project);
    expect(view.planned).toBeNull(); // nor does it come back
    // one that is still being read is of the project that was left
    const late = hold("instruction_plan");
    await press("instructions-claude-plan");
    onScreen(TWO);
    await late(REPLIES.instruction_plan);
    expect(view.planned).toBeNull();
  });

  test("a file is not copied in once another project is on screen", async () => {
    await open("harnesses");
    await press("instructions-claude-plan");
    const late = hold("instructions_adopt");
    await press("instructions-native-0-own");
    onScreen(TWO);
    await late(REPLIES.instructions_adopt);
    expect(view.form).toBeNull();
    onScreen(CORE.tools.project);
    await press("instructions-claude-plan");
    await press("instructions-native-0-own");
    onScreen(TWO);
    sent = [];
    await fill({ mode: "replace" });
    expect([changes(), view.dialog.is_open(), toasts.length]).toEqual([[], false, 2]);
  });

  test("tools are only looked at where they cannot be managed", async () => {
    /** What another machine's user or a browser's may do to the mods all the same (`src/core/command_table.odin`): stop them, and look; and take back the last change. */
    const ANYONES = ["set_mods_paused", "mod_check", "restart_without_mods", "ledger_undo"];
    const local = ["skill-0-inherit", "tools-policy-inherit", "tools-policy-on", "mods-reload", "mods-pause", "mods_enabled-switch", "skill-0-on", "profile-0-on", ...["guardrails", "shell", "agents", "model_rules", "memory", "action_items"].map((name) => `pi_ext_${name}-switch`)];
    const DISABLED = { "0": local.filter((id) => !id.endsWith("-inherit")), "1": local };
    for (const scope of ["0", "1"] as const) {
      const off = new Set<string>();
      for (let tab = 0; tab < TABS.length; tab++) {
        for (const paused of [false, true]) {
          const show = async () => {
            await start({ ...CORE, settings: { ...settings, can_manage_tools: false, safety: { ...settings.safety, mods_paused: paused } } });
            await open("tools");
            view.scope.set_value(scope);
            view.set(cx, { tab, unfolded: "skill-0" });
            view.refresh();
            await settle();
            sent = [];
          };
          await show();
          for (const one of named("Switch")) expect([scope, tab, one.args[0], last(one, "disabled")]).toEqual([scope, tab, one.args[0], true]);
          const controls = draw().filter(({ component }) => component === "Button" || component === "Switch");
          for (const one of controls) if (last(one, "disabled")) off.add(one.args[0]);
          expect(ids().filter((id) => /-(add|edit|adopt-all|off|revert)$/.test(id) && !id.startsWith("mcp-"))).toEqual([]);
          // and whatever can still be pressed changes nothing that is this Mac's to change
          for (const { args } of controls.filter((one) => one.component === "Button" && !last(one, "disabled"))) {
            await show();
            await press(args[0]);
            if (view.sure.is_open()) await sure();
            for (const { type, ...rest } of changes()) if (type !== "open_file") expect([args[0], type, ANYONES.includes(type) && rest.paused !== false]).toEqual([args[0], type, true]);
          }
        }
      }
      expect(DISABLED[scope].filter((id) => !off.has(id))).toEqual([]);
    }
  });

  test("a mod is approved in Deckhand's own prompt: here it says so, and shows the way", async () => {
    await open("tools");
    view.set(cx, { tab: 4 });
    const about = (i: number) => [named("SettingRow", `mod-${i}`)[0]].map((one) => [last(one, "description"), all(one.args[2]).find(({ component }) => component === "StatusPill")!.args[1]])[0];
    expect(about(0)).toEqual(["May use: exec · Deckhand asks you itself before this version runs.", "Needs your approval"]);
    expect(about(1)).toEqual(["May use: ui", "On"]);
    expect(about(2)).toEqual(["It runs again after you approve it in Deckhand's own prompt.", "Off"]);
    expect(about(3)).toEqual(["It runs again after you approve it in Deckhand's own prompt.", "Stopped after errors"]);
    expect(ids().filter((id) => /^mod-\d-page$/.test(id))).toEqual(["mod-0-page", "mod-2-page", "mod-3-page"]);
    await press("mod-0-page");
    expect([ran, changes(), view.shell.is_open()]).toEqual([["show_mods"], [], false]);
  });

  test("what an agent may change is named, as the core names it", async () => {
    await open("safety");
    const said = (id: string) => named("SettingRow", id)[0];
    expect(last(said("grant-0"), "description")).toContain("Skills, Themes · One, File /etc/a:b, Project 99 · ");
    expect(said("saves-0").args[1]).toBe("Skill review");
    expect(JSON.stringify(draw().map(({ args }) => args.filter((arg) => typeof arg === "string")))).not.toContain("undefined");
  });

  test("each agent is offered only what the core does for it", async () => {
    const core = (path: string) => read(`../../src/core/${path}`);
    // `update_bar`: whose tabs can be restarted onto a newer version
    const updates = ["claude", "codex", "copilot"].filter((id) => core(`harness_${id}.odin`).includes("update_bar = true"));
    await open("harnesses");
    for (const { id } of settings.harnesses) {
      view.set(cx, { harness: id });
      expect([id, ids().filter((id) => id.endsWith("-restart-go"))]).toEqual([id, id === "pi" || updates.includes(id) ? [`${id}-restart-go`] : []]);
    }
    view.set(cx, { harness: "claude" });
    sent = [];
    await press("claude-restart-go");
    expect(changes()).toEqual([{ type: "claude_restart_changed", harness: "claude", update: true }]);

    const refused = core("harness_overlay.odin").match(/if c\.harness != \.(\w+) && c\.harness != \.(\w+) && c\.harness != \.(\w+) \{/)!;
    await press("overlay-add");
    expect(field("harness").options.map(({ value }: any) => value).sort()).toEqual(refused.slice(1).map((name) => name.toLowerCase()).sort());
  });

  test("MCP servers are listed, with the way to change them where they are kept", async () => {
    await open("tools");
    view.set(cx, { tab: 1 });
    expect(named("SettingRow", "mcp-0")[0].args[1]).toBe("docs");
    await press("mcp-claude-add");
    expect(copied).toEqual(["claude mcp add --scope user <name> -- <command>"]);
    await press("mcp-claude-open");
    expect(ran).toEqual(["edit_claude_settings"]);
    expect(changes()).toEqual([]);
  });

  test("a skill is saved over the file that was read, and only over it", async () => {
    await open("tools");
    view.set(cx, { unfolded: "skill-0" });
    await press("skill-0-edit");
    await fill({ body: "1. New\n2. Steps\n" });
    expect(changes()).toEqual([
      { type: "skill_list", edit_path: "/s/review/SKILL.md" },
      { type: "skill_write", op: "update", name: "review", description: "Reviews", body: "1. New\n2. Steps\n", expected_version: 3, expected_path: EDIT.path, expected_hash: "h" },
    ]);
  });

  test("a subagent keeps the rules that were not touched", () => {
    const values = { text: "Do.", description: "Works", mode: "writer", model: "", thinking: "high", harnesses: "pi", tools: "", skills: "", mcp_servers: "" };
    const same = { type: "subagent_profile_set", role: "worker", scope: "global", project_cwd: "", text: `${PROFILE.frontmatter}Do.`, expected_hash: "h1", expected_path: PROFILE.path };
    expect(profileChange(PROFILE, values)).toEqual(same);
    expect(profileChange(PROFILE, { ...values, harnesses: "", tools: "read, bash", mode: "read-only" })).toEqual({ ...same, mode: "read-only", harnesses: [""], tools: ["read", "bash"] });
  });

  test("the web, pairing and machines", async () => {
    await does("web", () => flip("web_access-switch", false), { type: "set_web_access", on: false });
    await does("web", () => save("web_listen", " 127.0.0.1:7433 "), { type: "set_web_listen", address: "127.0.0.1:7433" });
    await does("web", () => press("web-pair-go"), { type: "web_pair" });
    expect(named("Text", "ABC-123")).toHaveLength(1);
    expect(sent.some((one) => JSON.stringify(one).includes("ABC-123"))).toBe(false);
    await open("web");
    await press("device-0-revoke");
    expect(changes()).toEqual([]); // asked first
    await sure();
    expect(changes()).toEqual([{ type: "web_revoke", id: "d1" }]);
    await does("web", async () => (await press("machine-add"), fill({ target: "me@box" })), { type: "machine_add", target: "me@box" });
    expect(machineCommand({ no: 1, action: "Cancel" })).toEqual({ type: "machine_install", no: 1, cancel: true });
    expect(["Cancel", "Install…", "Update", "Retry", "Log in…", "Keep running…", "Connect", "Take back", "Try again", ""].map((action) => machineCommand({ no: 1, action, status: "offline" })?.type)).toEqual([
      "machine_install", "machine_install", "machine_install", "machine_install", "machine_login", "machine_linger", "machine_connect", "machine_connect", "machine_connect", undefined,
    ]);
  });

  test("a pairing code goes with the page", async () => {
    await open("web");
    await press("web-pair-go");
    expect(view.pairing).not.toBeNull();
    await escape();
    expect(view.pairing).toBeNull();
  });

  test("notifications and updates", async () => {
    await does("alerts", () => flip("bell-errors-on", false), { type: "set_notifications", errors: false });
    await does("alerts", () => choose("os-jobs-when", "Always"), { type: "set_notifications", macos: { jobs: "always" } });
    await does("alerts", () => select("sound_waiting", "tink"), { type: "set_notifications", sound: { waiting: "tink" } });
    await does("alerts", () => press("update-check"), { type: "update_check" });
    await does("alerts", () => press("update-download"), { type: "update_download" });
    await does("alerts", () => flip("update_checks-switch", false), { type: "set_update_check", on: false });
    expect(ids()).not.toContain("update-install");
    update({ settings: { ...settings, updates: { ...settings.updates, phase: "ready" } } });
    await does("alerts", () => press("update-install"), { type: "update_install" });
  });

  test("what the core refuses is said, and the controls go back to what is set", async () => {
    await open("appearance");
    replies.set_theme = { ok: false, error: "No such theme" };
    view.selects.look.set_value("warm");
    await select("look", "warm");
    expect(toasts).toEqual([["No such theme", "danger"]]);
    expect(view.selects.look.value()).toBe("standard");
    // what the core asks the user itself is no refusal
    replies.set_theme = { ok: false, error: "", needs_confirmation: { summary: "Sure?" } };
    await select("look", "warm");
    expect(toasts).toHaveLength(1);
  });

  test("the controls follow the core", async () => {
    await open("safety");
    update({ settings: { ...settings, theme: "ghostty", agent_name: "Ada", memory_fts_retention: 0, job_limits: { ...settings.job_limits, day: 12 } } });
    expect([view.selects.look.value(), view.edits.agent_name.value(), view.selects.retention.value(), view.edits.day.value()]).toEqual(["ghostty", "Ada", "0", "12"]);
  });
});

describe("an answer that comes late", () => {
  const gone = () => {
    expect([view.shell.is_open(), view.dialog.is_open(), layers, view.form, view.pairing]).toEqual([false, false, [], null, null]);
    expect(draw().map(({ component }) => component)).toEqual(["div"]);
  };
  /** Everything that reads before it opens a form, and what it reads. */
  const FORMS: [string, any, string][] = [
    ["harnesses", {}, "instructions-pi-edit"], ["tools", { unfolded: "skill-0" }, "skill-0-edit"], ["tools", { unfolded: "skill-0" }, "skill-0-share"],
    ["tools", { unfolded: "skill-3" }, "skill-3-adopt"], ["tools", {}, "skills-adopt-all"], ["tools", { tab: 3, unfolded: "profile-0" }, "profile-0-edit"],
  ];

  test("opens no form over a window that has closed Settings, or has opened it anew", async () => {
    for (const [page, more, id] of FORMS) {
      for (const again of [false, true]) {
        await start();
        await open(page);
        view.set(cx, more);
        const type = await (async () => {
          await press(id);
          const { type } = changes()[0];
          expect([id, view.dialog.is_open()]).toEqual([id, true]); // when nobody closes it
          view.dialog.commit();
          await settle();
          return type;
        })();
        const answer = hold(type);
        await press(id);
        await escape();
        if (again) await open(page);
        await answer();
        if (again) expect([id, view.dialog.is_open(), view.form]).toEqual([id, false, null]);
        else gone();
      }
    }
    await start();
    view.ask(cx, { title: "Any", submit: "Go", fields: [], run: () => [] });
    gone();
  });

  test("leaves no pairing code behind", async () => {
    await open("web");
    for (const again of [false, true]) {
      const answer = hold("web_pair");
      await press("web-pair-go");
      await escape();
      if (again) await open("web");
      await answer();
      if (!again) gone();
      expect(view.pairing).toBeNull();
      await open("web");
      expect(named("Text", "ABC-123")).toEqual([]);
    }
  });

  test("does not replace a newer form", async () => {
    await open("tools");
    view.set(cx, { unfolded: "skill-0" });
    const [first, second] = [hold("skill_list"), hold("skill_list")];
    await press("skill-0-edit");
    await press("skill-0-share");
    await second();
    expect(view.form.title).toBe("Who gets review");
    field("harnesses").set_value("pi");
    await first();
    expect([view.form.title, field("harnesses").value()]).toEqual(["Who gets review", "pi"]);
    // nor one that needed nothing read, nor comes after that was closed
    for (const close of [false, true]) {
      await start();
      await open("tools");
      view.set(cx, { unfolded: "skill-0" });
      const late = hold("skill_list");
      for (const id of close ? ["skill-add", "skill-0-edit"] : ["skill-0-edit", "skill-add"]) await press(id);
      if (close) (view.dialog.close(), await settle());
      await late();
      expect(view.form?.title).toBe(close ? undefined : "New skill");
    }
  });

  test("does not replace what was read after it", async () => {
    const list = (id: string) => ({ ...REPLIES.catalog_list, tools: [tool(id, "extensions")] });
    const shown = () => view.catalog.tools.map(({ name }: any) => name);
    await open("tools");
    const [first, second] = [hold("catalog_list"), hold("catalog_list")];
    view.refresh();
    view.refresh();
    await second(list("new"));
    await first(list("old"));
    expect(shown()).toEqual(["new"]);
    // nor what was read when it was open before
    const before = hold("catalog_list");
    view.refresh();
    await escape();
    [redrawn, sent] = [0, []];
    await before(list("before"));
    expect([shown(), redrawn]).toEqual([["new"], 0]);
    for (const [page, type, keeps] of [["tools", "adoption_list", "backups"], ["safety", "grant_list", "access"]]) {
      await open(page);
      const [first, second] = [hold(type), hold(type)];
      view.refresh();
      view.refresh();
      await second({ mark: 2 });
      await first({ mark: 1 });
      expect([type, view[keeps]]).toEqual([type, { mark: 2 }]);
    }
  });

  test("does not replace the plan of the agent that was asked for after it, nor bring one back", async () => {
    const plan = (text: string) => ({ plans: [{ layers: [], conflicts: [], managed_text: text }] });
    await open("harnesses");
    const [first, second, third] = [hold("instruction_plan"), hold("instruction_plan"), hold("instruction_plan")];
    await press("instructions-pi-plan");
    await press("instructions-claude-plan");
    await second(plan("claude's"));
    await first(plan("pi's"));
    expect([view.planned.harness, view.planned.plan.managed_text]).toEqual(["claude", "claude's"]);
    await press("instructions-pi-plan");
    await press("instructions-claude-hide");
    await third(plan("pi's"));
    expect(view.planned).toBeNull();
    const last = hold("instruction_plan");
    await press("instructions-pi-plan");
    await escape();
    await last(plan("pi's"));
    expect(view.planned).toBeNull();
  });

  test("what the pages show is read once, also when the core points elsewhere at once", async () => {
    const reads = () => sent.filter(({ type }) => type === "catalog_list").length;
    focus("settings:skills");
    await settle();
    expect(reads()).toBe(1);
    await escape();
    sent = [];
    view.page = "tools";
    setUi({ settings_open: true }); // the core then says it has its focus there
    await settle();
    expect([reads(), focuses()]).toEqual([1, ["settings"]]);
  });

  test("a refusal is still said, and the control is as it was when it opens again", async () => {
    await open("appearance");
    const answer = hold("set_theme");
    view.selects.look.set_value("warm");
    await select("look", "warm");
    await escape();
    await answer({ ok: false, error: "No such theme" });
    expect(toasts).toEqual([["No such theme", "danger"]]);
    await open();
    expect(view.selects.look.value()).toBe("standard");
  });
});

describe("the forms", () => {
  beforeEach(() => open("web"));
  const submit = () => named("FormModal", view.dialog)[0];

  test("ask before what was typed is lost, and cannot be sent half filled", async () => {
    await press("machine-add");
    expect([view.dialog.dirty, last(submit(), "submit_disabled")]).toEqual([false, true]);
    field("target").set_value("me@box");
    expect([view.dialog.dirty, last(submit(), "submit_disabled")]).toEqual([true, false]);
    field("target").set_value("");
    expect(view.dialog.dirty).toBe(false);
    last(submit(), "on_submit")(cx);
    await settle();
    expect(changes()).toEqual([]);
  });

  test("stay open with the reason when the core refuses, and close when it does not", async () => {
    await press("machine-add");
    replies.machine_add = { ok: false, error: "Already added" };
    await fill({ target: "me@box" });
    expect(view.dialog.is_open()).toBe(true);
    expect(named("Text", "Already added")).toHaveLength(1);
    delete replies.machine_add;
    last(submit(), "on_submit")(cx);
    last(submit(), "on_submit")(cx); // once is enough
    await settle();
    expect(view.dialog.is_open()).toBe(false);
    expect(changes()).toHaveLength(2);
  });
});

/** What only Deckhand's own prompt sends (`refusal` in `window/src/host.rs`). */
const NEVER = [...read("../src/host.rs").match(/if matches!\(\s*kind,([^)]+)\)/s)![1].matchAll(/"(\w+)"/g)].map(([, type]) => type);
/** Commands of the core that `schema/released-v1.json` has not yet: out of here, and of the panel's cast, when it does. */
const UNRELEASED = new Map<string, Map<string, boolean>>();

test("what the panel sends that has no type yet is the core's, and approving a mod is not in it", () => {
  expect(NEVER).toEqual(expect.arrayContaining(["mod_approve", "mod_propose"]));
  for (const file of FILES) for (const type of NEVER) expect([file, readFileSync(`${PANEL}/${file}`, "utf8").includes(type)]).toEqual([file, false]);
  for (const [type, args] of UNRELEASED) {
    expect(read("../../src/core/command_table.odin")).toContain(`{type = "${type}", args = "${[...args.keys()].join(", ")}"`);
    expect([type, COMMANDS.has(type)]).toEqual([type, false]);
  }
});

test("whatever is pressed, on any page, is a command the core has, with its arguments", async () => {
  const types = new Set<string>();
  const check = () => {
    for (const { type, ...args } of sent) {
      types.add(type);
      expect(NEVER).not.toContain(type);
      const known = COMMANDS.get(type) ?? UNRELEASED.get(type);
      expect([type, Boolean(known)]).toEqual([type, true]);
      expect([type, Object.keys(args).filter((arg) => !known!.has(arg)), [...known!].filter(([arg, needed]) => needed && args[arg] === undefined).map(([arg]) => arg)]).toEqual([type, [], []]);
      expect([type, "confirm" in args, "confirm_token" in args]).toEqual([type, false, false]); // the window's own to send
    }
    for (const id of ran) expect([id, ACTIONS.has(id)]).toEqual([id, true]);
    [sent, ran] = [[], []];
  };
  const given: Record<string, (one: Drawn) => any[]> = { on_click: () => [{}, cx], on_change: (one) => [one.component === "Select" ? "1" : true, cx], on_select: (one) => [one.component === "SettingsShell" ? "web" : 1, cx], on_save: () => ["5", cx], on_confirm: () => [cx], on_submit: () => [cx] };

  for (const scope of ["0", "1", "2"]) { // the second project has a setup
    for (const [, show] of SCENES) {
      for (const detail of DETAILS) {
        const reset = async () => {
          await start();
          await open();
          view.scope.set_value(scope);
          show();
          view.refresh();
          await settle();
          view.set(cx, { verified: REPLIES.skill_verify, ...detail });
          sent = [];
        };
        await reset();
        const handlers = () => draw().filter((one) => !last(one, "disabled")).flatMap((one) => one.calls.filter(({ name }) => given[name]).map((call) => [one, call] as const));
        const count = handlers().length;
        if (Object.keys(detail).length > 0 && count === plain.get(show)) continue; // this page has no such detail
        if (Object.keys(detail).length === 0) plain.set(show, count);
        for (let i = 0; i < count; i++) {
          await reset();
          const [one, { name, args }] = handlers()[i];
          args[0](...given[name](one));
          await settle();
          if (view.sure.is_open()) await sure();
          if (view.form) {
            for (const { key, optional, state } of view.form.fields) if (!optional && !state.value()) state.set_value(({ port: "80", dir: "/x" } as any)[key] ?? "x");
            const spare = view.form.fields.find(({ state, kind }: any) => kind === "text" && !state.value());
            if (view.missing()) spare?.state.set_value("x");
            expect([view.form.title, view.missing()]).toEqual([view.form.title, ""]);
            last(named("FormModal", view.dialog)[0], "on_submit")(cx);
          }
          await settle();
          check();
        }
      }
    }
  }
  // each of these is somewhere to be pressed
  for (const type of [
    "set_theme", "set_appearance", "set_text_size", "set_terminal_text_size", "set_reduce_motion", "set_dim_panes", "set_layout", "open_workspace", "set_home_dir", "set_folder", "setup_sheet", "set_keep_sessions", "set_separate_core", "set_tidy_projects",
    "set_pi_path", "set_harness_model", "set_harness_flags", "set_claude_default_flags", "set_claude_usage", "set_project_harness", "reset_project_harnesses", "add_claude_account", "rename_claude_account", "set_claude_account_default", "remove_claude_account",
    "add_antigravity_account", "rename_antigravity_account", "set_antigravity_account_default", "remove_antigravity_account", "install_agy", "harness_overlay_set", "harness_overlay_approve", "harness_overlay_remove", "instructions_set", "set_agent_name", "set_agent_model",
    "catalog_set_activations", "catalog_set_policy", "skill_write", "skill_set_scope", "skill_graduate", "skill_trust_assets", "skill_verify", "skill_remove", "skill_purge", "skill_adopt", "skills_adopt_all", "skills_trust_all", "setup_template_save", "setup_template_apply", "setup_template_sync", "setup_template_unlink", "instruction_plan", "instructions_adopt", "adoption_restore", "adoption_purge", "prompt_create", "set_pi_extension",
    "subagent_profile_create", "subagent_profile_set", "subagent_profile_clone", "subagent_profile_archive", "subagent_profile_purge", "subagent_adopt", "subagents_adopt_all", "set_mods_enabled", "set_mods_paused", "mod_disable", "mod_revert", "mod_reload", "mod_check", "restart_without_mods",
    "set_permission_level", "set_safety_dial", "set_confirm_policy", "set_close_confirm", "set_job_limits", "jobs_pause", "set_memory_fts_retention", "set_project_memory_link", "set_atlas_learns", "set_prompt_recall", "grant_create", "grant_narrow", "grant_pause", "grant_resume", "grant_revoke", "grant_undo_group", "ledger_undo", "copy_control_token",
    "set_web_access", "set_web_listen", "web_pair", "web_revoke", "set_remote_machines", "set_machines_reachable", "machine_add", "machine_connect", "machine_install", "machine_login", "machine_open_page", "machine_rename", "machine_remove",
    "set_notifications", "set_notify", "update_check", "update_download", "update_later", "update_skip", "set_update_check",
  ])
    expect([type, types.has(type)]).toEqual([type, true]);
}, 60_000);
const plain = new Map<() => void, number>();

describe("what is worked out", () => {
  test("a harness's state and its steps", () => {
    const of = (more: any) => harnessState(harness("pi", more))[1];
    expect([of({}), of({ pending: true, installed: false }), of({ installed: false, state: "missing" }), of({ state: "too_old" }), of({ signed_out: true }), of({ state: "error" })]).toEqual(["Installed", "Checking…", "Not installed", "Update needed", "Signed out", "Not loaded"]);
    const done = (more: any) => steps("claude", harness("claude", more)).map((step: any) => step.done);
    expect([done({}), done({ installed: false }), done({ signed_out: true }), done({ update_available: true })]).toEqual([[true, true, true], [false, false, false], [true, true, false], [true, false, true]]);
  });

  test("a limit is a number the core takes", () => {
    expect(readLimit("max_cost", "0.5")).toEqual([0.5, ""]);
    expect(readLimit("stall", " 1 ")).toEqual([1, ""]);
    for (const [id, text] of [["stall", "0"], ["max_turns", "1.5"], ["day", "-1"], ["day", ""], ["day", "x"], ["day", "Infinity"], ["max_turns", "1e10"]]) expect([id, text, readLimit(id, text)[0]]).toEqual([id, text, null]);
  });

  test("the terminal's text stays within 9 to 28 points, below which is the theme's own", () => {
    for (let pt = 0, i = 0; i < 40; i++) expect((pt = stepText(pt, 1)) >= 9 && pt <= 28).toBe(true);
    expect([stepText(9, -1), stepText(28, 1), stepText(14, -1)]).toEqual([0, 28, 13]);
  });

  test("every setting of the core has a page, and only a page is one", () => {
    for (const { id } of REGISTRY) expect([id, PAGES.some(([page]: string[]) => page === pageOf(id))]).toEqual([id, true]);
    expect([pageOf("web"), pageOf("nothing"), pageOf("")]).toEqual(["web", undefined, undefined]);
  });
});
