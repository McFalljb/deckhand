// Settings against a `deckhand` and a `deckhand-ui` that write down what they are told: closed it is
// nothing, open it draws every page, and whatever is pressed sends commands the core has. The real runtime
// loads it in `cargo test -p deckhand-shell` and `deckhand check`.

import { beforeEach, describe, expect, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { Background, all, load } from "./load";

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
/** The library's icons that Settings uses (`DeckhandAssets::has_icon` in deckhand-shell has all of lucide's), and Deckhand's own. */
const ICONS = new Set([..."arrow-left arrow-right bell blocks book-open bot check chevron-down chevron-right circle-check circle-user close copy ellipsis file folder folder-open globe layers layout-dashboard message-circle network package palette panel-right plus refresh-cw rotate-ccw search server settings square-terminal undo-2 wrench".split(" "), ...readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""))]);
/** The core's registry of settings. */
const REGISTRY = [...read("../../src/core/settings_registry.odin").matchAll(/^\t\{id = "(\w+)".* label = "([^"]*)".* kind = \.(\w+)/gm)].map(([, id, label, kind]) => ({ id, label, kind }));

// ---- the stand-ins ----

type Call = { name: string; args: any[] };
type Drawn = { component: string; args: any[]; calls: Call[] };

function element(component: string, args: any[]): any {
  if (component === "SettingRow" && !args[2]?.drawn) throw new Error(`SettingRow ${args[0]} was given ${args[2]} for its control`); // as the real one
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
  const initial = { InputState: args[1], TextAreaState: args[1], CodeEditorState: args[2], SelectState: args[2], InlineEditState: args[1] }[kind] ?? "";
  const heard: Record<string, ((event: any, cx: any) => void)[]> = {};
  const self: any = {
    kind, args, focused: 0,
    focus: () => void self.focused++,
    options: kind === "SelectState" ? (args[0] ?? []).map((value: string, i: number) => ({ value, label: args[1]?.[i] ?? value })) : ([] as any[]),
    current: initial,
    fire: (event: string) => (heard[event] ?? []).forEach((handler) => handler({}, cx)),
    value: () => self.current,
    set_value(value: string) {
      if (typeof value !== "string") throw new Error(`${kind} takes text, not ${typeof value}`);
      // mirror real GPUI SelectState: unknown values not in options clear selection
      if (kind === "SelectState" && !self.options.some((opt: any) => opt.value === value)) {
        self.current = "";
        return;
      }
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
/** What the Mac's folder chooser is answered with. */
let folder: string | null = null;
let sent: any[] = [];
let ran: string[] = [];
let toasts: any[][] = [];
let copied: string[] = [];
/** What the window has measured, `undefined` where nothing does, and how often it was asked. */
let snapshot: any;
let measured = 0;
let replies: Record<string, any> = {};
/** The answers a test gives when it wants to, by command, the first asked for first. */
let held: Record<string, Promise<any>[]> = {};
function hold(type: string) {
  let answer!: (data?: any) => void;
  (held[type] ??= []).push(new Promise((done) => (answer = done)));
  return async (data?: any) => (answer(data), settle());
}
const cx: any = {
  theme: () => ({ colors: { primary: "primary", surface: "surface" } }),
  notify: () => void notified++,
  spawn: (work: (cx: any) => Promise<void>) => void work(cx).catch((error) => failed.push(error)),
  sleep: () => new Promise((done) => setImmediate(done)),
  write_to_clipboard: (text: string) => void copied.push(text),
  timer: { after: (ms: number, run: () => void) => (timers.push({ ms, run }), { cancel: () => void (timers = timers.filter((one) => one.run !== run)) }) },
};
/** What waits for its time: a test says when that comes. */
let timers: { ms: number; run: () => void }[] = [];
/** Lets everything that was started come to its end, and draws what comes of it: what is drawn is what hears that a layer closed. */
async function settle() {
  for (let turn = 0; turn < 3; turn++) await new Promise((done) => setImmediate(done));
  if (failed.length > 0) throw failed.shift();
  view.render(cx);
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
  const known = (await held[request.type]?.shift()) ?? replies[request.type];
  const reply = request.compare && known?.tools && !known.compare ? { ...known, compare: COMPARED(known.tools) } : known;
  if (request.type === "set_focus" && reply?.ok !== false && !reply?.told) focus(request.widget); // a change comes before the result (`told`: it came already)
  return reply?.ok === false ? reply : { ok: true, data: reply, created_id: reply?.created_id };
}

const made = (names: string[], make: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => make(name, args) }]));
const WINDOW: Record<string, any> = {
  "gpui-kit": { Background, View: class {}, div: () => element("div", []) },
  "deckhand-ui": { ...made(COMPONENTS, element), ...made(STATES, state) },
  deckhand: {
    command, setUi,
    run: (id: string) => void ran.push(id),
    perfSnapshot: () => (measured++, snapshot),
    pickFolder: async () => folder,
    Surface: { new: (...args: any[]) => element("Surface", args) },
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
  },
};

const [{ default: Settings }, { PAGES, TABS, MORE, RETIRED, harnessState, index, placeFor, readLimit, search, stepText, LIMITS }, { WIDTHS }, { EDITOR_KEYS, SHORTCUTS }, { KINDS }, { profileChange }, { steps }] = await load(
  WINDOW,
  "panels/settings/main.js", "panels/settings/model.js", "panels/modals/chrome.js", "panels/settings/shortcuts.js", "panels/settings/library.js", "panels/settings/tools.js", "panels/settings/harnesses.js",
);
// The setup checklist is the overlays panel's: it reads the store by itself, and neither ⌘P nor ⌃Tab has a part in this.
const [{ default: Overlays }] = await load(
  { ...WINDOW, "../../lib/store.js": { shallow: Object.is, store: { getState: () => now } }, "./find.js": { Find: class { state = { is_open: () => false }; } }, "./recent.js": { switcherOf: () => null, switcher: () => null } },
  "panels/overlays/main.js",
);

// ---- what the core shows ----

const CLASSES = ["library_write", "settings_write", "fs_write", "session_restart", "delete", "tab_close", "app_quit", "open_link", "panel_action"];
const harness = (id: string, more: any = {}) => ({ id, name: id, installed: true, pending: false, state: "ok", version: "1.2.3", signed_out: false, update_available: false, flag_count: 0, instruction_mode: "inherit", projects: [], accounts: [], ...more });
const inProject = (project_id: number, name: string, more: any = {}) => ({ project_id, name, account: "", account_source: "global", model: "", model_source: "harness", thinking: "", thinking_source: "harness", flags: "", flags_source: "harness", flag_count: 0, ...more });
const accounts = (name: string) => [{ id: name, name, is_default: true, can_remove: false }, { id: `${name}-work`, name: "Work", is_default: false, can_remove: true, method: "Google account", sign_in: "signed_in", models: 3 }];
const settings = {
  theme: "standard", appearance: "dark", text_size: "default", term_text_pt: 14, reduce_motion: false, dim_panes_off: false, can_manage_tools: true, subagent_project: "/code/one",
  last_harness: "claude", project_harnesses_invalid: true, agent_name: "Atlas", pi_path: "", web_listen: "", memory_fts_retention: 90,
  items: REGISTRY.map(({ id, label, kind }) => ({ id, label, hint: "", keywords: "", badge: "", ...(kind === "Switch" && { value: true }) })),
  looks: ["study06", "graphite", "warm", "ghostty", "standard", "deckhand"].map((id) => ({ id, name: id })),
  undo: { change_id: 41, area: "tools" },
  memory_projects: [{ id: 2, label: "Two", linked: false }],
  choices: { sound: ["none", "tink"], models: [{ id: "a/model", thinking: true }] },
  harnesses: [
    harness("pi", { flag_count: 2, projects: [inProject(1, "One", { model: "a/model", model_source: "project" }), inProject(2, "Two", { model: "b/model", model_source: "global", thinking: "high", thinking_source: "global" })] }),
    harness("claude", { update_available: true, state: "too_old", update_command: "claude update", chosen: "claude", projects: [inProject(1, "One", { account: "Work", account_source: "project" }), inProject(2, "Two", { account: "claude", account_source: "last_used" })] }), harness("codex", { signed_out: true, projects: [inProject(1, "One")] }), harness("agy", { installed: false, state: "missing", version: "" }), harness("copilot", { pending: true }),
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
/** The core's own answer: `One` has the model rules by its own choice, and Chats the review. */
const COMPARED = (tools: any[]) => ({
  workspaces: ["", "/chats", "/code/one"],
  tools: tools.map(({ resolution: { id, on, source } }) => ({ id, global_on: on, differs: false, in: ["/chats", "/code/one"].map((cwd) => (`${cwd} ${id}` === "/chats skill:review" ? { on: !on, source: "workspace" } : { on, source })) })),
});
const REPLIES = {
  atlas_overview: { paths: { mods_dir: "/home/me/.local/share/deckhand/mods" } },
  get_state: {
    settings: { folders: { jobs: { path: "/home/me/Deckhand/jobs", custom: false }, memory: { path: "/notes", custom: true }, atlas: { path: "/home/me/Deckhand/atlas", custom: false }, chats: { path: "/chats", custom: true } } },
    claude_accounts: [{ label: "claude", dir: "/home/me/.claude", default: true }, { label: "claude-work", dir: "/home/me/.claude-work" }], codex_accounts: [{ label: "codex-work", dir: "/home/me/.codex-work" }], antigravity_accounts: [{ name: "agy-work", label: "Work", dir: "/home/me/.agy-work" }],
  },
  catalog_list: { managed_only_default: false, managed_only_here: "on", managed_only_effective: false, tools: [tool("skill:review", "skills"), tool("skill:draft", "skills", "lock"), tool("subagent:worker", "subagents"), tool("profile:project:mine", "subagents"), tool("prompt:pi:go", "prompts"), tool("extension:x", "extensions"), tool("extension:model-rules", "extensions", "workspace")] },
  set_pi_extension: {},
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
const CHATS = 50;
const CORE = {
  settings,
  status: { left_open: true, right_open: true, right_width: 320 },
  tools: {
    project: { id: 1, label: "One", harness: "claude", workspace: "/code/one" },
    project_files: [{ name: "AGENTS.md", present: true, path: "/code/one/AGENTS.md", doc: 0, dirty: false }, { name: "CLAUDE.md", present: false, path: "/code/one/CLAUDE.md", doc: 0, dirty: false }],
    plans: [{ harness: "claude", mode: "append", change_id: 77, evidence: "stale", layers: [{ kind: "harness_addition", bytes: 0 }] }, { harness: "pi", mode: "inherit", change_id: 0, layers: [] }],
    templates: {
      error: "",
      items: [
        { id: "t1", rev: 3, name: "Reviewer", harness: "claude", model: "opus", selections: [{ id: "skill:review", mode: "on" }, { id: "extension:x", mode: "off" }] },
        { id: "t2", rev: 1, name: "Plain", harness: "pi", model: "", selections: [] },
      ],
      links: [{ project: 2, label: "Two", template: "t1", mode: "live", pinned_rev: 0, applied_rev: 2, preview: { rev: 3, items: [{ id: "skill:review", mode: "on", status: "applies" }, { id: "extension:x", mode: "off", status: "missing", reason: "not installed" }] } }],
    },
  },
  workspaces: { selected: 1, items: [{ id: 1, name: "one", label: "One", group: "projects", cwd: "/code/one" }, { id: 2, name: "two", label: "Two", group: "projects", cwd: "/code/two" }, { id: CHATS, name: "chats", label: "Chats", group: "chats", cwd: "/chats" }] },
  sessions: { current: 9, open: [{ id: 9, title: "Fix the build", project: 1 }] },
  atlas: {
    mods: { items: [{ id: "m", name: "M", status: "pending_approval", waiting_approval: true, hash: "mh", pending_caps: ["exec"], caps: [], has_previous: true }, { id: "n", name: "N", status: "loaded", caps: ["ui"] }, { id: "o", name: "O", status: "disabled", hold: "disabled", caps: [], hash: "oh" }, { id: "p", name: "P", status: "disabled_blame", hold: "blamed", caps: [], hash: "ph" }] },
    log: { items: [{ change_id: 40, ts: 3, actor: "pi", action: "update", summary: "Changed review", undoable: true }] },
  },
  navigation: { focus_widget: "", left_tab: "sessions", left_open: true, home_open: false },
  ui: {
    editor: { autosave: "off", trim_spaces: false, final_newline: false, wrap_code: false, wrap_markdown: true, line_numbers: true, indent_guides: true, tab_size: 4, hard_tabs: false, problem: "", path: "/data/editor.json" },
  },
};

// ---- what is on screen ----

let view: any;
const draw = () => all(view.render(cx));
const mounted = (drawn: Drawn[]) => drawn.flatMap((one) => [one.args, ...one.calls.map((call) => call.args)].flat()).filter((given) => STATES.includes(given?.kind));
const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
const last = (one: Drawn, method: string) => one?.calls.findLast((call) => call.name === method)?.args[0];
const ids = () => draw().filter((one) => ["Button", "IconButton", "Switch", "SegmentedControl", "Tabs", "SettingRow"].includes(one.component)).map((one) => one.args[0]);

async function press(id: string) {
  const button = named("Button", id)[0] ?? named("IconButton", id)[0];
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
/** The cards to choose one of: their names, and which is on. */
const cards = (kind: string) => named("Row").filter((one) => last(one, "label")?.endsWith(` ${kind}`));
const chosen = (kind: string) => cards(kind).filter((one) => last(one, "selected")).map((one) => last(one, "label"));
async function card(label: string) {
  last(named("Row").find((one) => last(one, "label") === label)!, "on_click")({}, cx);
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
const changes = () => sent.filter(({ type }) => !["catalog_list", "adoption_list", "grant_list", "get_state", "set_focus"].includes(type));
const focuses = () => sent.filter(({ type }) => type === "set_focus").map(({ widget }) => widget);
/** The user closes it: Escape, Cancel or a click outside. */
const shell = () => named("FormModal", view.shell);
const escape = async () => (view.shell.close(), await settle());

/** The pages and their tabs: how each is reached. */
const SCENES: [string, () => void][] = PAGES.flatMap(([page]: string[]) =>
  page === "project_tools" ? KINDS.map(([, name]: string[], tab: number) => [`${page}: ${name}`, () => void view.set(cx, { page, tab })]) :
  page === "library" ? [
    ...KINDS.map(([, name]: string[], kind: number) => [`library: ${name}`, () => void view.set(cx, { page, by: "tool", kind, chosen: "" })]),
    ...[0, 2, CHATS].map((placed) => [`library: place ${placed}`, () => void view.set(cx, { page, by: "place", kind: 0, placed })]),
  ] :
  page === "harnesses" ? [...settings.harnesses.map(({ id }) => id), "rules"].map((harness) => [`harnesses: ${harness}`, () => void view.set(cx, { page, harness })]) : (TABS[page] ?? [""]).map((name: string, tab: number) => [name ? `${page}: ${name}` : page, () => void view.set(cx, { page, tab })]),
);
/** Goes to a page, and its tab by name. */
const at = (page: string, tab?: string) => () => view.set(cx, { page, ...(page === "harnesses" ? { harness: tab ?? "" } : { tab: tab ? TABS[page].indexOf(tab) : 0 }) });
/** What can be unfolded or shown on top of a page. */
const DETAILS = [{}, ...[0, 1, 2, 3].map((i) => ({ unfolded: `skill-${i}` })), ...[0, 1, 2].map((i) => ({ unfolded: `profile-${i}` })), ...["claude", "codex", "agy"].map((id) => ({ unfolded: `${id}-account-1` })), { unfolded: "pi-projects" }, { unfolded: "removed" }, { unfolded: "about" }, { unfolded: "tool-0" }, { unfolded: "grant-0", granting: { actions: ["skill"] }, pairing: { code: "ABC-123", address: "http://mac:7433", ends: Date.now() + 1e9, known: ["d1"] }, planned: { harness: "claude", id: 1, name: "One", plan: REPLIES.instruction_plan.plans[0] } }];

async function start(core: any = CORE) {
  [sent, ran, toasts, copied, failed, watches, layers, timers] = [[], [], [], [], [], [], [], []];
  [replies, held, question] = [{ ...REPLIES }, {}, null];
  [snapshot, measured] = [undefined, 0];
  notified = 0;
  now = core;
  view = new Settings();
  view.init(undefined, cx);
  await settle();
}
/** Opens it, at a page and its tab: `web/Machines`. */
async function open(place = "") {
  const [page, tab] = place.split("/");
  setUi({ settings_open: true });
  if (page) (view.show(page, cx), at(page, tab)());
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
      for (const [, module] of source.matchAll(/from "([^"]+)"/g)) expect(["deckhand", "deckhand-ui", "gpui-kit", "../modals/chrome.js", "../modals/folder.js", ...FILES.map((name) => `./${name}`)]).toContain(module);
    }
  });

  test("the shortcuts are those of keys.json, in the words of the window's own actions", () => {
    const rows = SHORTCUTS.flatMap(([, rows]: any) => rows);
    expect(Object.fromEntries(rows.map(([id, , keys]: string[]) => [id, keys]))).toEqual(JSON.parse(read("keys.json")));
    const labels = new Map([...read("../crates/deckhand-kit/src/actions.rs").matchAll(/^\s*a\("(\w+)", "((?:[^"\\]|\\.)*)"/gm)].map(([, id, label]) => [id, label]));
    for (const [id, label] of [...rows, ...EDITOR_KEYS]) expect([id, label]).toEqual([id, labels.get(id)]);
    // an editor's own keys: the first of each in COMMANDS, but those the menus have too
    const own = [...read("../crates/deckhand-kit/src/code/mod.rs").matchAll(/row\(C::\w+, "(\w+)", &\["((?:[^"\\]|\\.)*)"/g)].map(([, id, keys]) => [id, keys.replace("\\\\", "\\")]);
    const same = (keys: string) => keys.split(/-(?=.)/).sort().join();
    const menus = new Map(rows.map(([id, , keys]: string[]) => [id, same(keys)]));
    expect(EDITOR_KEYS.map(([id, , keys]: string[]) => [id, keys])).toEqual(own.filter(([id, keys]) => labels.has(id) && menus.get(id) !== same(keys)));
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
    expect(shell()).toHaveLength(1);
    await escape();
    expect(now.ui.settings_open).toBe(false);
    expect(changes()).toEqual([]);
    closed();
  });

  test("what is typed as it opens is a search, where there is one", async () => {
    const had = () => view.search.focused;
    for (const [page, more] of [["appearance", 1], ["web", 1], ["library", 0], ["project", 0], ["tools", 0]] as const) {
      const before = had();
      setUi({ settings_open: true, settings_page: page });
      await settle();
      expect([page, view.page, had() - before]).toEqual([page, page, more]);
      setUi({ ide_open: true });
      await settle();
      expect([page, had() - before]).toEqual([page, more]); // once: the keyboard is the user's then
      await escape();
    }
  });

  test("asked for again before the core knows that it closed, it opens again", async () => {
    focus("settings");
    await settle();
    const answer = hold("set_focus");
    await escape();
    focus("");
    focus("shortcuts"); // ⌘/, right after: this comes together with the answer to the closing, and is heard before it
    await settle();
    answer({ told: true });
    await settle();
    expect([shell().length, view.page, view.tab]).toEqual([1, "alerts", 1]);
  });

  test("the core's focus opens it at the setting it points at, and closing it gives the focus back", async () => {
    for (const [target, page, more] of [["web_pair", "web", { tab: 0, sought: "web_pair" }], ["codex_accounts", "harnesses", { harness: "codex" }], ["mods_enabled", "tools", { tab: 4 }], ["project_files", "project", {}], ["", "project", {}]] as const) {
      sent = [];
      focus(target ? `settings:${target}` : "settings");
      expect(focuses()).toEqual([]); // it is there already
      await settle();
      expect([shell().length, view.page]).toEqual([1, page]);
      expect(view).toMatchObject(more);
      await escape();
      expect([focuses(), now.navigation.focus_widget]).toEqual([[""], ""]);
      closed();
    }
  });

  test("it stays while either still has it open, and nothing stays over the window when neither does", async () => {
    await open("instructions");
    setUi({ settings_open: false });
    await settle();
    expect(view.shell.is_open()).toBe(true);
    await press("instructions-global-edit");
    expect(view.dialog.is_open()).toBe(true);
    expect(named("CodeEditor").map((one) => [one.args[0].args[0], last(one, "label")])).toEqual([["markdown", "Instructions"]]);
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
    expect(named("Button", "prompts-0-open")).toHaveLength(1); // of the catalog
  });

  test("it is open from the start when the store says so", async () => {
    await start({ ...CORE, ui: { settings_open: true } });
    expect(shell()).toHaveLength(1);
    expect([chosen("theme"), view.selects.width.value()]).toEqual([["Standard theme"], ""]);
    view.show("layout", cx);
    expect(view.selects.width.value()).toBe("320");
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
    const PLACES: Record<string, any> = { shortcuts: { page: "alerts" }, settings: { page: "alerts", tab: 1 }, settings_tools: { page: "library", by: "tool" }, settings_crew: { page: "tools", tab: 3 }, settings_mods: { page: "tools", tab: 4 }, settings_instructions: { page: "instructions" } };
    expect(widgets.sort()).toEqual(Object.keys(PLACES).sort());
    for (const widget of widgets) {
      Object.assign(view, { page: widget === "shortcuts" ? "tools" : "alerts", tab: 1 });
      sent = [];
      focus(widget);
      await settle();
      // (the core gathers what the other pages show only for a focus on Settings itself)
      expect([widget, view.shell.is_open(), focuses()]).toEqual([widget, true, widget === "shortcuts" ? ["settings"] : []]);
      expect({ page: view.page, tab: view.tab, by: view.by }).toMatchObject(PLACES[widget]);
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
        await open(typed === "a form" ? "sessions" : "web");
        if (typed === "a form") {
          await press("open-app-go");
          field("name").set_value("docs");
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
      await open(typed.startsWith("a form") ? "sessions" : "web");
      if (typed.startsWith("a form")) {
        await press("open-app-go");
        field("name").set_value("docs");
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

  test("closed while the agents are looked for again, it does not take the focus back", async () => {
    const WAYS: [string, () => any, string[], string][] = [
      ["another place", () => focus("notifications"), [], "notifications"],
      ["Escape", escape, [""], ""],
      ["nothing", () => {}, ["settings"], "settings"],
    ];
    for (const [name, go, asked, at] of WAYS) {
      await start();
      await open("harnesses/pi");
      const found = hold("rescan");
      await press("pi-again");
      await go();
      await settle();
      await found();
      expect([name, focuses(), now.navigation.focus_widget, view.shell.is_open()]).toEqual([name, asked, at, name === "nothing"]);
    }
  });

  test("the palette is opened from it after it has closed", async () => {
    await open("alerts/Keyboard shortcuts");
    last(named("Button", "shortcuts-open")[0], "on_click")({}, cx);
    expect([ran, focuses(), now.ui.settings_open]).toEqual([["palette"], [""], false]); // the focus is given back before the palette takes it
    await settle();
    expect([view.shell.is_open(), focuses()]).toEqual([false, [""]]);
  });
});

describe("the pages", () => {
  beforeEach(() => open());

  /** What is in the list on the left: its rows, by the words a screen reader has for them. */
  const rail = () => named("ListDetailShell")[0].calls.filter(({ name }) => name === "row").flatMap(({ args }) => all(args[0]));
  const rows = () => rail().filter((one) => one.component === "Row" && last(one, "on_click")).map((one) => [last(one, "label"), last(one, "selected"), one]);
  const click = async (label: string) => {
    const row = rows().find(([own]) => own === label);
    if (!row) throw new Error(`${label} is not in ${rows().map(([own]) => own)}`);
    last(row[2], "on_click")({}, cx);
    await settle();
  };
  const marked = () => named("Row").filter((one) => last(one, "label") === "The setting you looked for");

  test("are in groups, in one list", async () => {
    expect(rail().filter(({ component }) => component === "Text").map(({ args }) => args[0]).filter((text) => /^[A-Z]+$/.test(text))).toEqual(["WORKSPACE", "AGENTS", "SYSTEM"]);
    expect(rows().map(([label]) => label)).toEqual([
      "Appearance", "Inspector & Layout", "Sessions & Files", "Editor", "Notifications, Keys & Updates", "Harnesses", "Instructions", "Tool Library", "Atlas & Jobs", "Safety & Agent Access", "Web & Machines",
    ]);
    await click("Safety & Agent Access");
    expect([view.page, rows().filter(([, selected]) => selected).map(([label]) => label)]).toEqual(["safety", ["Safety & Agent Access"]]);
    expect(rail().filter(({ component }) => component === "Badge").map(({ args }) => args[0])).toEqual(["1", "1"]); // a setup rule and an update wait
  });

  test("each says something, before the core has and after", async () => {
    const titles = () => named("SettingsGroup").map((one) => one.args[0]);
    for (const [name, show] of SCENES) {
      show();
      view.refresh();
      await settle();
      expect([name, titles().length > 0]).toEqual([name, true]);
    }

    await start({ ui: { settings_open: true } });
    for (const [name, show] of SCENES) {
      show();
      expect([name, titles().length + named("EmptyState").length > 0]).toEqual([name, true]);
    }
  });

  test("every switch of the core's registry is on one of them, once, but for what it moves back itself", () => {
    const seen = SCENES.flatMap(([, show]) => (show(), ids()));
    for (const { id } of REGISTRY.filter(({ kind }) => kind === "Switch")) expect([id, seen.filter((one) => one === `${id}-switch`).length]).toEqual([id, RETIRED.includes(id) ? 0 : 1]);
    expect(RETIRED).toEqual(["separate_core"]);
  });

  test("a search finds settings, not only pages, and a click goes to one and marks it", async () => {
    view.search.set_value("daily spend");
    expect(rows()).toEqual([]);
    view.search.set_value("limits");
    await click("Global job limits, in Atlas & Jobs › Jobs");
    expect([view.page, view.tab, view.sought, marked().length]).toEqual(["atlas", 2, "job_limits", 1]);
    expect(named("SettingsGroup")[0].args[0]).toBe("Cost and budget"); // its cards are first: a page cannot be scrolled from here
    last(marked()[0], "on_click")({}, cx);
    expect(marked()).toEqual([]);
    // a tab is found, and by other words than a label's
    view.search.set_value("undo history");
    await click("Undo history");
    expect([view.page, view.tab, view.sought]).toEqual(["safety", 3, ""]);
    view.search.set_value("reasoning effort codex");
    await click("Default model for Codex, in Harnesses › Codex");
    expect([view.page, view.harness, marked().length]).toEqual(["harnesses", "codex", 1]);
    // the core's own hints and keywords count too
    update({ settings: { ...settings, items: settings.items.map((item) => (item.id === "tidy_projects" ? { ...item, keywords: "declutter" } : item)) } });
    view.search.set_value("declutter");
    expect(rows()).toHaveLength(1);
  });

  test("all that is found is there to be marked, whatever the core has", async () => {
    const CORES: [string, any][] = [
      ["all", CORE],
      ["nothing yet", { settings: { items: settings.items } }],
      ["another machine's", { ...CORE, settings: { ...settings, can_manage_tools: false, machines: { enabled: false, items: [] }, web: { enabled: false, devices: [] } } }],
    ];
    for (const [name, core] of CORES) {
      await start({ ...core, ui: { settings_open: true } });
      for (const one of index(now.settings.items).filter(({ id }: any) => id)) {
        view.go(cx, one);
        await settle();
        const absent = name === "nothing yet" && (one.place.startsWith("harnesses.") || one.place === "project" || one.id === "sound-finished" || one.id === "notify_grid" || one.id === "confirm_close" || one.id === "confirm_policy");
        if (!absent) expect([name, one.id, marked().length]).toEqual([name, one.id, 1]);
      }
    }
    expect(index(settings.items).some(({ id }: any) => RETIRED.includes(id))).toBe(false);
  });

  test("the button goes back to what is on screen, by its name", async () => {
    const label = () => last(named("Button", "settings-return")[0], "label");
    expect(label()).toBe("Return to Fix the build");
    update({ sessions: { current: 9, open: [{ id: 9, title: "A title that is far too long for a button to have", project: 1 }] } });
    expect(label()).toBe("Return to A title that is far too lon…");
    update({ sessions: { current: 0, open: [] } });
    expect(label()).toBe("Return to One"); // the project's
    update({ tools: { ...CORE.tools, project: null } });
    expect(label()).toBeUndefined(); // the × is there still
    for (const [component, id] of [["Button", "settings-return"], ["IconButton", "settings-close"]]) {
      await start();
      await open("alerts");
      view.search.set_value("pairing");
      last(named(component, id)[0], "on_click")({}, cx);
      await settle();
      expect([id, view.shell.is_open(), view.page, now.ui.settings_open]).toEqual([id, false, "alerts", false]);
    }
  });

  test("it is made as the other dialogs are: from edge to edge, with no footer", async () => {
    const [modal] = shell();
    const calls = modal.calls.map(({ name }) => name);
    expect([calls.includes("frameless"), last(modal, "width"), calls.filter((name) => /^(submit_label|on_submit|footer_action|description)$/.test(name))]).toEqual([true, WIDTHS.settings, []]);
    expect(named("ListDetailShell")[0].args.slice(0, 2)).toEqual(["settings", ""]);
  });

  test("every icon is in the window", () => {
    const drawn = SCENES.flatMap(([, show]) => DETAILS.flatMap((detail) => (show(), view.set(cx, detail), draw())));
    const icons = new Set(drawn.flatMap((one) => (one.component === "Icon" ? [one.args[0]] : one.component === "IconButton" ? [one.args[1]] : one.calls.filter(({ name }) => name === "icon").map(({ args }) => args[0]))));
    expect(icons.size).toBeGreaterThan(20);
    expect([...icons].filter((icon) => !ICONS.has(icon))).toEqual([]);
  });

  test("every page draws where nothing is yet: no project, no session, no agent but those looked for", async () => {
    await start({ ...CORE, workspaces: { selected: 0, items: [], recent_folders: [] }, sessions: { ...CORE.sessions, open: [], current: 0 } });
    await open();
    for (const [name, show] of SCENES) {
      show();
      await settle();
      expect([name, draw().length > 0]).toEqual([name, true]);
    }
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
    at("atlas", "Jobs")();
    const first = states();
    at("appearance")();
    expect(states().length).not.toBe(first.length);
    at("atlas", "Jobs")();
    expect(states().every((one, i) => one === first[i])).toBe(true);
    view.set(cx, { page: "harnesses", harness: "agy", unfolded: "" });
    await press("agy-account-add");
    check("a form over a page");
  });

  test("compact Settings keeps every destination and its selection when the detail is resized", async () => {
    const fit = (width: number) => last(draw().find((one) => last(one, "on_size_change"))!, "on_size_change")({ width }, cx);
    const enter = async (text: string) => {
      expect(mounted(draw())).toContain(view.search);
      view.search.set_value(text);
      view.search.fire("submit");
      await settle();
    };
    fit(360);
    await enter("Updates");
    expect(ids()).toContain("update-download");
    await enter("Project setups");
    expect(ids()).toContain("setup-save");
    await card("Tool Library");
    await card("All settings");
    await enter("Undo history");
    expect(ids()).toContain("history-open");
    await press("safety-kinds-2");
    expect(view.tab).toBe(2);
    await press("safety-kinds-3");
    expect(ids()).toContain("history-open");
    await enter("Project Tools");
    for (const [i, [, name]] of KINDS.entries()) {
      const id = `place-kinds-${i}`;
      await press(id);
      const choice = named("Button", id)[0];
      expect([last(choice, "label"), last(choice, "selected"), view.tab]).toEqual([expect.stringMatching(new RegExp(`^${name} [0-9]+$`)), true, i]);
    }
    fit(820);
    expect(last(named("Tabs", "place-kinds")[0], "index")).toBe(5);
    expect(changes()).toEqual([]);
  });

  test("the search takes Enter to the first thing it finds, and stays with nothing to find", async () => {
    const enter = async () => (view.search.fire("submit"), await settle());
    // a label is found by its letters in order, as the list finds it, and the words as they are
    for (const [query, page] of [["alerts", "alerts"], ["pair", "web"], ["harnss", "harnesses"], ["job limits", "atlas"], ["zzzq", "atlas"]]) {
      view.search.set_value(query);
      await enter();
      expect([query, view.page, view.search.value(), view.shell.is_open()]).toEqual([query, page, "", true]);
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

  const onScreen = (project: any) => update({ tools: { ...now.tools, project } });
  const TWO = { id: 2, label: "Two", harness: "claude" };

  test("the look", async () => {
    await does("appearance", () => card("Warm theme"), { type: "set_theme", name: "warm" });
    await does("appearance", () => choose("appearance-mode", "Light"), { type: "set_appearance", mode: "light" });
    await does("appearance", () => choose("appearance-mode", "Dark")); // it is that already
    await does("appearance", () => choose("text-size", "Large"), { type: "set_text_size", size: "large" });
    await does("appearance", () => press("term-text-more"), { type: "set_terminal_text_size", pt: 15 });
    await does("appearance", () => flip("reduce_motion-switch", true), { type: "set_reduce_motion", on: true });
    await does("appearance", () => flip("dim_panes-switch", false), { type: "set_dim_panes", on: false });
    expect(named("Text", "Global · All projects on this Mac")).toHaveLength(1);
    expect(cards("theme").map((one) => last(one, "label"))).toEqual(["Deckhand Signature theme", "Standard theme", "Ghostty theme", "Warm theme"]);
    // one saved under a name from before is the theme that it is now, and the user's own is there as well
    for (const [saved, theme, all] of [["study06", "Deckhand Signature theme", 4], ["graphite", "Standard theme", 4], ["my_own", "My own theme", 5]] as const) {
      update({ settings: { ...settings, theme: saved } });
      expect([saved, chosen("theme"), cards("theme").length]).toEqual([saved, [theme], all]);
    }
  });

  test("the editor: the window's own, asked for before the press is over", async () => {
    await open("editor");
    const { problem: _, path: __, ...known } = CORE.ui.editor;
    // (nothing is waited for: later the window refuses it)
    last(named("Switch", "trim_spaces-toggle")[0], "on_change")(true, cx);
    expect(sent).toEqual([{ type: "set_editor", trim_spaces: true }]);
    await settle();
    for (const id of ["final_newline", "wrap_code", "wrap_markdown", "line_numbers", "indent_guides"] as const) {
      expect(last(named("Switch", `${id}-toggle`)[0], "checked")).toBe(known[id]);
      await does("editor", () => flip(`${id}-toggle`, !known[id]), { type: "set_editor", [id]: !known[id] });
    }
    await does("editor", () => choose("autosave-when", "After a pause"), { type: "set_editor", autosave: "pause" });
    await does("editor", () => choose("hard_tabs-with", "Tabs"), { type: "set_editor", hard_tabs: true });
    await does("editor", () => choose("tab_size-width", "2"), { type: "set_editor", tab_size: 2 });
    // a width of the user's own file is one to choose too
    setUi({ editor: { ...known, tab_size: 3 } });
    expect(named("SegmentedControl", "tab_size-width")[0].args[1]).toEqual(["2", "4", "8", "3"]);

    replies.set_editor = { ok: false, error: "editor.json cannot be read" };
    await flip("wrap_code-toggle", true);
    expect(toasts).toEqual([["editor.json cannot be read", "danger"]]);
    // a file that is wrong is said here, with the way to it
    setUi({ editor: { ...known, problem: "editor.json cannot be read", path: "/data/editor.json" } });
    await does("editor", () => press("editor-file"), { type: "open_file", path: "/data/editor.json" });
    // the core opens it in Atlas's session when there is no other
    update({ sessions: { current: 0, open: [] } });
    await does("editor", () => press("editor-file"), { type: "open_file", path: "/data/editor.json", background: true });
  });

  test("the layout and the window's own files", async () => {
    await open("layout");
    await press("kit-gallery-open");
    expect([now.ui.kit_gallery, view.shell.is_open()]).toEqual([true, false]);
    // the core takes no path from ~, and says where the mods are, which are beside it
    await does("layout", () => press("ui-folder-open"), { type: "atlas_overview" }, { type: "open_workspace", path: "/home/me/.local/share/deckhand/ui" });
    expect(view.shell.is_open()).toBe(false);
    replies.atlas_overview = { paths: { mods_dir: "" } };
    await does("layout", () => press("ui-folder-open"), { type: "atlas_overview" });
    expect([copied.length, toasts.length]).toEqual([1, 1]);
    await does("layout", () => press("inspector-reset-go"), { type: "set_layout", right_open: true, right_width: 320 }); // and nothing else of the window
    await does("layout", () => flip("inspector-toggle", false), { type: "set_layout", right_open: false });
    await does("layout", () => select("width", "400"), { type: "set_layout", right_width: 400 });
    await open("layout");
    await press("layout-reset-go");
    const first = (slot: string) => JSON.parse(read("layouts/main.json")).root.column[1].row.find((one: any) => one.slot === slot).size.default;
    expect(changes()).toEqual([{ type: "set_layout", left_open: true, right_open: true, left_width: first("sidebar"), right_width: first("inspector"), drawer_width: 420, drawer_pinned: false }]);
    expect(named("Kbd").map((one) => one.args[0])).toContain("ctrl-alt-shift-escape");
  });

  test("how fast the window draws is measured when the page is opened and when it is asked for, never by drawing", async () => {
    const stats = (max_ms: number, more: any) => ({ count: 9, last_ms: 1, p50_ms: 1.25, p95_ms: 4, max_ms, slow_count: 0, ...more });
    /** The times on the page, those that hold up a frame marked. */
    const times = () => named("Text").filter(({ args }) => /^[\d.]+ ms$/.test(args[0])).map((one) => `${one.args[0]}${last(one, "ink") === "warning" ? "!" : ""}`);
    const said = (which: RegExp) => named("Text").map(({ args }) => args[0]).filter((text) => which.test(text));
    await open("layout");
    expect(named("Text", "Telemetry available in the desktop window.")).toHaveLength(1);
    expect(ids()).not.toContain("perf-refresh");
    snapshot = { frames: stats(12, {}), panels: [stats(16, { name: "rail" }), stats(40, { name: "settings" })], commands: [3, 9, 1, 7, 5, 8].map((ms) => stats(ms, { type: `c${ms}` })) };
    await open("layout");
    expect(times()).toEqual(["1.3 ms", "4.0 ms", "12.0 ms", "40.0 ms!", "16.0 ms", "9.0 ms", "8.0 ms", "7.0 ms", "5.0 ms", "3.0 ms"]);
    expect([said(/^(rail|settings)$/), said(/^c\d$/)]).toEqual([["settings", "rail"], ["c9", "c8", "c7", "c5", "c3"]]); // the slowest first
    measured = 0;
    draw();
    update({ settings: { ...settings, theme: "warm" }, status: { ...CORE.status, right_width: 400 } });
    draw();
    expect(measured).toBe(0);
    snapshot = { frames: stats(99, {}), panels: [], commands: [] };
    await press("perf-refresh");
    expect([measured, times(), changes()]).toEqual([1, ["1.3 ms", "4.0 ms", "99.0 ms!"], []]);
  });

  test("accounts, with the commands of their own agent", async () => {
    const free = settings.harnesses.map((one) => ({ ...one, projects: [] })); // no project has one chosen
    update({ settings: { ...settings, harnesses: free } });
    await open("harnesses");
    for (const [harness, use, remove, add] of [
      ["claude", { type: "set_claude_account_default", harness: "claude" }, { type: "remove_claude_account", harness: "claude" }, { type: "add_claude_account", harness: "claude", dir: "/me/.x", label: "X" }],
      ["codex", { type: "set_claude_account_default", harness: "codex" }, { type: "remove_claude_account", harness: "codex" }, { type: "add_claude_account", harness: "codex", dir: "/me/.x", label: "X" }],
      ["agy", { type: "set_antigravity_account_default" }, { type: "remove_antigravity_account" }, { type: "add_antigravity_account", dir: "/me/.x", label: "X", method: "oauth-personal" }],
    ] as const) {
      view.set(cx, { harness, unfolded: `${harness}-account-1` });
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

  test("an account a project chose is given back before it can go", async () => {
    await open("harnesses/claude");
    view.set(cx, { unfolded: "claude-account-1" });
    expect(last(named("Button", "claude-account-1-remove")[0], "disabled")).toBe(true);
    await press("claude-account-1-free-1");
    expect(changes()).toEqual([{ type: "set_project_harness", project_id: 1, harness: "claude", field: "account", value: "" }]);
    update({ settings: { ...settings, harnesses: settings.harnesses.map((one) => (one.id === "claude" ? { ...one, projects: [inProject(1, "One")] } : one)) } });
    expect(last(named("Button", "claude-account-1-remove")[0], "disabled")).toBe(false);
  });

  test("an account is signed in to, started, shown and renamed back", async () => {
    await open("harnesses/codex");
    await settle();
    const begun = { type: "new_claude_session", project_id: 1, account: "codex-work", harness: "codex" };
    for (const [act, command, leaves] of [["sign-in", begun, true], ["start", begun, true], ["reveal", { type: "reveal_in_finder", path: "/home/me/.codex-work" }, false]] as const) {
      await open("harnesses/codex");
      view.set(cx, { unfolded: "codex-account-1" });
      await press(`codex-account-1-${act}`);
      expect([act, changes(), view.shell.is_open()]).toEqual([act, [command], !leaves]);
    }
    await press("codex-account-1-rename");
    await fill({ label: "" });
    expect(changes().at(-1)).toEqual({ type: "rename_claude_account", harness: "codex", account: "codex-work", label: "" });
    view.set(cx, { harness: "agy", unfolded: "agy-account-1" });
    expect(ids()).not.toContain("agy-account-1-sign-in"); // it signs in from pi
    await press("agy-account-1-login");
    expect(copied).toEqual(["/antigravity login agy-work"]);
    // with no session on screen it asks which project
    update({ tools: { ...CORE.tools, project: null } });
    sent = [];
    await press("agy-account-1-start");
    await fill({ project: "2" });
    expect(changes()).toEqual([{ ...begun, project_id: 2, account: "agy-work", harness: "agy" }]);
  });

  test("the default model starts from what is saved, and the thinking stays when only that is changed", async () => {
    await open("harnesses/pi");
    await press("pi-model-set");
    expect([field("model").value(), field("thinking").value()]).toEqual(["b/model", "high"]); // what the project that follows it has
    expect(field("model").options.map(({ value }: any) => value)).toEqual(["", "a/model", "b/model"]); // pi's own list, and the one that is set
    await fill({ model: "a/model" });
    await press("pi-model-set");
    await fill({ thinking: "low" });
    const saved = { type: "set_harness_model", harness: "pi" };
    expect(changes()).toEqual([{ ...saved, model: "a/model", thinking: "high" }, { ...saved, model: "b/model", thinking: "low" }]);
    // when each project has its own, it is not known, and that is said instead of shown as empty
    const own = { model: "a/model", model_source: "project", thinking: "low", thinking_source: "project" };
    update({ settings: { ...settings, harnesses: [harness("pi", { projects: [inProject(1, "One", own)] })] } });
    await press("pi-model-set");
    expect(view.form.description).toContain("cannot be shown");
  });

  test("a project's choices say what decided each, and are changed and given back one by one", async () => {
    await open("project");
    const said = () => draw().filter(({ component }) => component === "StatusPill").map(({ args }) => args[1]);
    expect(said()).toEqual(expect.arrayContaining(["This project", "Harness"]));
    view.pickProject(2, cx);
    expect(said()).toEqual(expect.arrayContaining(["Last used", "Global default"]));
    view.pickProject(1, cx);
    await settle();
    sent = [];
    await press("project-harness-claude-set");
    expect(field("account").value()).toBe("claude-work"); // by its id, though the core says its name
    expect(field("thinking").options.map(({ value }: any) => value)).toEqual(["", "low", "medium", "high", "max"]);
    await fill({ thinking: "max" });
    await press("project-harness-claude-account-default");
    await press("project-harness-claude-reset");
    const about = { type: "set_project_harness", project_id: 1, harness: "claude" };
    expect(changes()).toEqual([{ ...about, field: "thinking", value: "max" }, { ...about, field: "account", value: "" }, { ...about, field: "all" }]);
    // an account whose folder is gone cannot be chosen
    update({ settings: { ...settings, claude_accounts: [settings.claude_accounts[0], settings.claude_accounts[1], { id: "lost", name: "Lost", missing: true }] } });
    await press("project-harness-claude-set");
    field("account").set_value("lost");
    expect(view.missing()).toContain("folder is gone");
    const form = named("FormModal", view.dialog)[0];
    expect(all(last(form, "footer_action")).map((one) => one.args[0])).toContain(view.missing());
    await fill({});
    expect(changes()).toHaveLength(3);
    field("account").set_value("claude-work");
    expect(last(named("FormModal", view.dialog)[0], "footer_action")).toBeUndefined();
  });

  test("an agent lists the projects that differ, each with the way to its settings", async () => {
    await open("harnesses/claude");
    const listed = () => named("SettingRow").filter(({ args }) => /^claude-project-\d+$/.test(args[0])).map((one) => [one.args[1], last(one, "description")]);
    expect(listed()).toEqual([["One", "Account: Work"]]); // Two follows the defaults
    await press("claude-project-1-open");
    expect([view.page, view.planTarget.id, changes()]).toEqual(["project", 1, []]);
    // one that is not on this Mac any more has no settings to go to: its choices can still be dropped
    await open("harnesses/claude");
    update({ settings: { ...settings, harnesses: settings.harnesses.map((one) => (one.id === "claude" ? { ...one, projects: [inProject(99, "Gone", { model: "m", model_source: "project" })] } : one)) } });
    expect(ids()).not.toContain("claude-project-99-open");
    await press("claude-project-99-reset");
    expect(changes()).toEqual([{ type: "set_project_harness", project_id: 99, harness: "claude", field: "all" }]);
  });

  test("setup rules are over an agent's settings only while one waits", async () => {
    await open("harnesses/pi");
    const at = () => [ids().indexOf("harness-rules"), ids().indexOf("pi-model")];
    const [waiting, model] = at();
    expect([waiting >= 0, waiting < model]).toEqual([true, true]);
    update({ settings: { ...settings, harness_overlays: [] } });
    expect(at()[0]).toBeGreaterThan(at()[1]);
    await press("harness-rules");
    expect([view.harness, ids().includes("overlay-add")]).toEqual(["rules", true]);
  });

  test("a setup rule is used as a template, and makes a new one", async () => {
    await open("harnesses/rules");
    const words = draw().filter(({ component }) => component === "Button").map((one) => last(one, "label"));
    expect(words).toContain("Use as template…");
    expect(words).not.toContain("Edit…");
    await press("overlay-0-template");
    expect(last(named("FormModal", view.dialog)[0], "submit_label")).toBe("Save as new overlay");
    await fill({ min_version: "1.1.0" });
    expect(changes()).toEqual([{ type: "harness_overlay_set", harness: "pi", row_id: "pi-subagents", min_version: "1.1.0", install_cmd: "pi install x" }]);
  });

  test("the agents' own files and folders", async () => {
    await open("sessions");
    // where they are is the window's to say: PI_CODING_AGENT_DIR and CLAUDE_CONFIG_DIR may put them elsewhere
    for (const [id, action] of [["pi-settings", "edit_pi_settings"], ["pi-models", "edit_pi_models"], ["pi-agents", "edit_pi_agents_md"], ["claude-settings", "edit_claude_settings"], ["claude-md", "edit_claude_md"]]) {
      ran = [];
      await does("sessions", () => press(`file-${id}-open`)); // no path is sent
      expect([ran, view.shell.is_open()]).toEqual([[action], false]);
    }
    await open("sessions");
    // one that is where it is by default has nothing to reset
    expect(ids().filter((id) => /^folder-\w+-reset$/.test(id))).toEqual(["folder-memory-reset", "folder-chats-reset"]);
    expect(ids().filter((id) => /^folder-\w+-(reveal|change)$/.test(id))).toHaveLength(8);
    await does("sessions", () => press("folder-memory-reset"), { type: "set_folder", kind: "memory", path: "" });
    // the folder before is still said to be there
    update({ settings: { ...settings, items: settings.items.map((item) => (item.id === "main_folder" ? { ...item, value: "/old" } : item)) } });
    await open("sessions");
    await press("main-folder-change");
    for (const [chosen, now] of [[null, "/old"], ["/chosen", "/chosen"]]) {
      folder = chosen;
      await press("browse-path");
      expect(field("path").value()).toBe(now); // it is in the form, to be saved
    }
    await fill({ path: "/new" });
    expect(changes()).toEqual([{ type: "set_home_dir", path: "/new", create: false }]);
    update({ settings: { ...settings, items: settings.items.map((item) => (item.id === "main_folder" ? { ...item, value: "/new" } : item)) } });
    await press("main-folder-former-reveal");
    expect(changes().at(-1)).toEqual({ type: "reveal_in_finder", path: "/old" });
  });

  test("Project Settings is of the project on screen, wherever it is opened from", async () => {
    update({ workspaces: { ...CORE.workspaces, selected: 2 } });
    focus("settings:project_files");
    await settle();
    expect([view.page, sent.filter(({ type }) => type === "catalog_list")]).toEqual(["project", [{ type: "catalog_list", project_id: 1 }]]);
    expect(named("Text", "Project · One only")).toHaveLength(1);
    expect(named("Text", "Global · All projects on this Mac")).toHaveLength(0);
    expect(named("Row").filter((one) => last(one, "label") === "The setting you looked for")).toEqual([]); // nobody looked for its files
    sent = [];
    await press("project-claude-settings-open");
    expect(changes()).toEqual([{ type: "open_file", path: "/code/one/.claude/settings.json" }]);
    // a file that is not there is made when the user says so
    await open("project");
    await press("project-file-1-open");
    expect(changes()).toEqual([{ type: "create_file", path: "/code/one/CLAUDE.md" }, { type: "open_file", path: "/code/one/CLAUDE.md" }]);
    await does("project", () => press("project-start-claude-go"), { type: "new_claude_session", project_id: 1 });
    await does("project", () => press("project-start-pi-go"), { type: "new_chat", project_id: 1 });
    // and it goes with the session
    await open("project");
    onScreen({ id: 2, label: "Two", harness: "pi", workspace: "/code/two" });
    await settle();
    expect(sent).toContainEqual({ type: "catalog_list", project_id: 2 });
    onScreen(null);
    expect([named("EmptyState").length, ids().filter((id) => id.startsWith("project-"))]).toEqual([1, ["project-new-session"]]);
  });

  test("Project Settings has the projects on its left, and shows the one that is chosen", async () => {
    const list = () => named("ListDetailShell")[0].calls.filter(({ name }) => name === "row").flatMap(({ args }) => all(args[0])).filter((one) => one.component === "Row" && last(one, "on_click"));
    const choose = async (label: string) => {
      last(list().find((one) => last(one, "label") === label)!, "on_click")({}, cx);
      await settle();
    };
    const chosen = () => list().filter((one) => last(one, "selected")).map((one) => last(one, "label"));
    await open("project");
    expect([list()[0], chosen()].map((one: any) => (Array.isArray(one) ? one : last(one, "label")))).toEqual(["All settings", ["One"]]);
    sent = [];
    await choose("Two");
    expect([chosen(), named("Text", "Project · Two only").length, sent]).toEqual([["Two"], 1, [{ type: "catalog_list", project_id: 2 }]]);
    await does("project", async () => (await choose("Two"), await press("project-start-pi-go")), { type: "new_chat", project_id: 2 });
    await open("project");
    await choose("Two");
    sent = [];
    await press("project-file-AGENTS.md-open");
    expect(changes()[0]).toEqual({ type: "open_file", path: "/code/two/AGENTS.md" });
    // what the core tells of the project on screen alone is not shown as another one's
    await open("project");
    await choose("Two");
    expect(ids().filter((id) => id.startsWith("memory-"))).toEqual([]);
    await choose("All settings");
    expect([view.page, view.planTarget.id]).toEqual(["appearance", 1]);
  });

  test("replacing the shared instructions with nothing is warned about", async () => {
    await open("instructions");
    await press("instructions-pi-edit");
    field("mode").set_value("replace");
    const warned = () => named("Text", "pi then gets no shared rules and none of its own.").length;
    expect(warned()).toBe(0);
    field("text").set_value("  ");
    expect(warned()).toBe(1);
    const form = draw();
    const editor = form.findIndex((one) => one.component === "CodeEditor");
    expect(editor).toBeGreaterThan(form.findIndex((one) => one.component === "Text" && one.args[0].includes("no shared rules")));
    await fill({ text: "" });
    expect(changes().at(-1)).toEqual({ type: "instructions_set", target: "pi", mode: "replace", text: "", expected_hash: "p" });
    // and what was last written can be taken back, for as long as its project is there
    await press("instructions-claude-plan");
    sent = [];
    await press("instructions-claude-undo");
    expect(changes()[0]).toEqual({ type: "ledger_undo", change_id: 77 });
  });

  test("the tools are found by name, agent and state", async () => {
    await open("tools");
    const shown = () => named("SettingRow").map(({ args }) => args[0]).filter((id) => /^skill-\d$/.test(id));
    const cut = (state: string, harness = "", words = "") => (view.filters.state.set_value(state), view.filters.harness.set_value(harness), view.finder.set_value(words), shown());
    expect(cut("all")).toEqual(["skill-0", "skill-1", "skill-2", "skill-3"]);
    expect(cut("all", "", "/s/draft")).toEqual(["skill-1"]);
    expect(cut("archived")).toEqual(["skill-2"]);
    expect(cut("review")).toEqual(["skill-0"]);
    expect(cut("all", "codex")).not.toContain("skill-3"); // Claude Code's own
    expect(cut("local")).toEqual([]);
    expect(named("Text", "None that the filters leave.").length).toBeGreaterThan(0);
    await press("tools-clear");
    expect(shown()).toHaveLength(4);
  });

  test("a library check points to the project picker in Skills & prompts, not to a missing picker above it", async () => {
    await open("library");
    await card("skill:review, on in 2 of 3");
    await press("tool-more");
    await press("skill-0-verify");
    expect(changes()).toEqual([{ type: "skill_verify", name: "review" }]);
    expect(named("Text").map(({ args }) => args[0]).join(" ")).toContain("Add and edit tools → Skills & prompts");
    expect(ids()).not.toContain("skill-0-run");
  });

  test("global tool pages have no project selector and keep the chosen project for checks and setups", async () => {
    await open("tools");
    await scope("2");
    for (const tab of [1, 2, 4, 5, 0, 3]) {
      await card(TABS.tools[tab]);
      const global = [1, 2, 4].includes(tab);
      expect(named("Select", view.scope)).toHaveLength(global ? 0 : 1);
      if (global) expect(named("Text", "Global · All projects on this Mac")).toHaveLength(1);
      expect(view.scope.value()).toBe("2");
    }
  });

  test("what a check of a skill says is of the project it was asked for, and of no other", async () => {
    const said = () => named("Text").filter(({ args }) => String(args[0]).startsWith("It is ")).map(({ args }) => args[0]);
    const check = async () => (view.set(cx, { unfolded: "skill-0" }), await press("skill-0-verify"));
    const reply = (status: string) => ({ ...REPLIES.skill_verify, status });
    await open("tools");
    await scope("1");
    const one = hold("skill_verify");
    await check();
    await scope("2");
    view.set(cx, { unfolded: "skill-0" });
    await one(reply("of_one"));
    expect([said(), view.verified]).toEqual([[], null]);
    // nor does it replace what was said of the other one since, or a later answer of its own project
    await scope("1");
    const [slow, late] = [hold("skill_verify"), hold("skill_verify")];
    await check();
    await check();
    await late(reply("newer"));
    await slow(reply("older"));
    expect(said()).toEqual(["It is well formed · Newer"]);
    // and what is there of one project is not drawn for another, nor for the library
    for (const [project, root, shown] of [["1", "/code/one", 1], ["1", "/code/two", 0], ["1", undefined, 0], ["0", "/code/one", 0], ["0", undefined, 1]] as const) {
      await scope(project);
      view.set(cx, { unfolded: "skill-0", verified: { ...REPLIES.skill_verify, root } });
      expect([project, root, said().length]).toEqual([project, root, shown]);
    }
    // the checks run where it was checked, also when the press comes just after another project was chosen
    await scope("2");
    await check();
    const go = last(named("Button", "skill-0-run")[0], "on_click");
    await scope("1");
    sent = [];
    go({}, cx);
    await settle();
    expect([changes(), view.verified]).toEqual([[{ type: "skill_verify", name: "review", project_root: "/code/two", run_checks: true, confirm_digest: "cd" }], null]);
  });

  test("what is made or copied is for the project that is chosen, not the one on screen", async () => {
    await open("tools");
    await scope("2"); // One is on screen
    await press("skill-add");
    expect(field("access").value()).toBe("here");
    await fill({ name: "s", description: "d" });
    view.set(cx, { unfolded: "skill-0" });
    await press("skill-0-verify");
    view.turn(cx, { tab: 3 });
    await settle();
    await press("profile-add");
    await fill({ slug: "p" });
    view.set(cx, { unfolded: "profile-0" });
    await press("profile-0-clone");
    await fill({ slug: "c" });
    await press("native-0-adopt");
    await fill({});
    const where = { scope: "project", project_cwd: "/code/two" };
    expect(changes()).toEqual([
      expect.objectContaining({ type: "skill_write", op: "add", scope_projects: "/code/two" }),
      { type: "skill_verify", name: "review", project_root: "/code/two" },
      { type: "subagent_profile_create", slug: "p", template: "blank", ...where },
      { type: "subagent_profile_clone", source_role: "worker", source_scope: "global", source_project_cwd: "", target_slug: "c", ...where },
      { type: "subagent_adopt", source_path: "/n/helper.md", ...where, archive_native: true },
    ]);
    // it is not sent anywhere else when that project goes
    await press("profile-add");
    update({ workspaces: { ...CORE.workspaces, items: CORE.workspaces.items.slice(0, 1) } });
    sent = [];
    await fill({ slug: "q" });
    expect([changes(), toasts.at(-1)?.[1]]).toEqual([[], "warning"]);
  });

  test("a skill goes to the projects that are ticked, and none ticked is no answer", async () => {
    await open("tools");
    view.set(cx, { unfolded: "skill-0" });
    await press("skill-0-share");
    field("access").set_value("some");
    expect(view.missing()).toContain("tick one or more");
    await fill({ projects: "/code/one\n/code/two", every: "some", harnesses: "pi" });
    expect(changes().at(-1)).toEqual({ type: "skill_set_scope", name: "review", harnesses: "pi", projects: "/code/one,/code/two", expected_version: 3, expected_path: EDIT.path, expected_hash: "h" });
    // the boxes are what sets them
    await press("skill-0-share");
    field("access").set_value("some");
    last(named("Checkbox", "tick-projects-1")[0], "on_change")(true, cx);
    expect(field("projects").value()).toBe("/code/two");
  });

  test("a skill is archived after a question, and one an agent hides stays listed", async () => {
    await open("tools");
    view.set(cx, { unfolded: "skill-0" });
    await press("skill-0-archive");
    expect(changes()).toEqual([]);
    await sure();
    expect(changes()).toEqual([{ type: "skill_write", op: "archive", name: "review", expected_version: 3 }]);
    update({ settings: { ...settings, skills: [settings.skills[0], { ...settings.skills[3], name: "review", enabled: false }] } });
    expect(all(named("SettingRow", "skill-1")[0].args[2]).find(({ component }) => component === "StatusPill")!.args[1]).toBe("Deckhand's is used");
    view.set(cx, { unfolded: "skill-1" });
    replies.skill_adopt = { ...REPLIES.skill_adopt, slug: "review", conflict: true };
    await press("skill-1-adopt");
    expect(field("name").value()).toBe("review-imported");
    field("name").set_value("review");
    expect(view.missing()).toContain("taken");
  });

  test("a subagent's models, other providers, tools it may not use and projects", async () => {
    await open("tools/Subagents");
    view.set(cx, { unfolded: "profile-0" });
    await press("profile-0-edit");
    await fill({ cross_provider: "yes", fallback_models: "a/x, b/y", exclude_tools: "bash", access: "some", projects: "/code/two" });
    expect(changes().at(-1)).toMatchObject({ type: "subagent_profile_set", cross_provider: true, fallback_models: ["a/x", "b/y"], exclude_tools: ["bash"], projects: ["/code/two"] });
    expect(Object.keys(changes().at(-1))).not.toContain("harnesses"); // what was not touched is not sent
    await press("profile-0-model");
    await fill({ model: "a/model" });
    expect(changes().at(-1)).toEqual({ type: "subagent_profile_set", role: "worker", scope: "global", project_cwd: "", model: "a/model", expected_hash: "h1", expected_path: PROFILE.path });
    update({ settings: { ...settings, subagent_native: [{ ...settings.subagent_native[0], already_in_deckhand: true }] } });
    await press("native-0-adopt");
    expect(field("slug").value()).toBe("helper-imported");
    await fill({});
    expect(changes().at(-1)).toMatchObject({ type: "subagent_adopt", slug: "helper-imported" });
  });

  test("memory is linked with the project on screen, by its name", async () => {
    update({ workspaces: { ...CORE.workspaces, selected: 2 } });
    await open("atlas/Memory");
    expect(named("SettingsGroup", "Memory linked with One")).toHaveLength(1);
    await flip("memory-2-linked", true);
    expect(changes()).toEqual([{ type: "set_project_memory_link", project_id: 1, target_project_id: 2, linked: true }]);
    onScreen(null);
    expect(named("Switch", "memory-2-linked")).toEqual([]);
  });

  test("a grant uses the selected agent, including the last choice, and a fresh grant starts on pi", async () => {
    await open("safety/Agent access");
    await press("grant-add");
    const agent = () => named("Select").find((one) => last(one, "label") === "Agent of the grant")!;
    agent().args[0].set_value("copilot");
    last(agent(), "on_change")("copilot", cx);
    await flip("grant-action-skill-on", true);
    expect(last(named("SettingRow", "grant-go")[0], "description")).toMatch(/Copilot.*One/);
    await press("grant-create");
    expect(changes()).toMatchObject([{ type: "grant_create", harness: "copilot", targets: ["project:1"] }]);
    await press("grant-add");
    expect(agent().args[0].value()).toBe("pi");
  });

  test("a grant is for the project on screen until another is chosen, and for none when that goes", async () => {
    update({ tools: { ...CORE.tools, project: TWO } });
    await open("safety/Agent access");
    await press("grant-add");
    expect(view.grantee.value()).toBe("2"); // not the first there is
    await flip("grant-action-skill-on", true);
    const create = () => named("Button", "grant-create")[0];
    const stale = last(create(), "on_click");
    update({ workspaces: { ...CORE.workspaces, items: CORE.workspaces.items.slice(0, 1) } });
    expect([view.grantee.value(), last(create(), "disabled")]).toEqual(["0", true]);
    stale({}, cx);
    await settle();
    expect([changes(), toasts.length]).toEqual([[], 1]);
    view.grantee.set_value("1");
    await press("grant-create");
    expect(changes()).toEqual([{ type: "grant_create", harness: "pi", profile: "default", actions: ["skill"], targets: ["project:1"], duration: "until_revoked", created_from: "ui_action" }]);
  });

  test("Atlas's prompt is opened where the core has it", async () => {
    await does("atlas", () => press("atlas-prompt-edit")); // the window's action finds it, in a folder of its own too
    expect([ran, view.shell.is_open()]).toEqual([["agent_prompt"], false]);
  });

  test("safety: one level is the core's own command, which takes back the confirmations' own rules too", async () => {
    await does("safety", () => card("Free permission level"), { type: "set_permission_level", level: "free" });
    // also the level that is shown: the dials may differ, and the rules
    await does("safety", () => press("permission-level-all"), { type: "set_permission_level", level: "balanced" });
    await does("safety", () => card("Balanced permission level"), { type: "set_permission_level", level: "balanced" });
    await does("safety", () => choose("dial-mods-level", "Balanced"), { type: "set_safety_dial", area: "mods", level: "balanced" });
    await does("safety/Confirmations", () => choose("confirm-delete-mode", "Never ask"), { type: "set_confirm_policy", caller: "control", class: "delete", mode: "auto" });
    await does("safety/Confirmations", () => choose("close-shell-rule", "Always"), { type: "set_close_confirm", tab_kind: "shell", rule: "always" });
    await does("atlas/Memory", () => select("retention", "0"), { type: "set_memory_fts_retention", days: 0 });
    await does("atlas/Jobs", () => save("max_cost", "2.5"), { type: "set_job_limits", max_cost: 2.5 });
    await does("atlas/Jobs", () => save("loop_calls", "1"));
    expect(toasts.at(-1)).toEqual(["Loop stop: Enter a whole number of 2 or more.", "danger"]);
    await does("atlas/Jobs", () => save("day", "abc"));
    expect([view.edits.loop_calls.value(), view.edits.day.value()]).toEqual(["5", "5"]); // not what was typed
    // none of these is in the core's history: Undo is of one that is, when that was the last
    replies.catalog_set_policy = { change_id: 41 };
    view.do(cx, { type: "catalog_set_policy", managed_only: "on" });
    await settle();
    await does("safety/Undo history", () => press("undo-last-go"), { type: "ledger_undo", change_id: 41 });
  });

  const FROM = "/n/CLAUDE.md";
  const setupsOf = async (project: string) => {
    await open("tools");
    await scope(project);
    view.set(cx, { tab: TABS.tools.indexOf("Project setups") });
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
    await open("instructions");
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
    await open("instructions");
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

  test("what an agent gets is of the project on screen, not of the one the sidebar has selected", async () => {
    update({ workspaces: { ...CORE.workspaces, selected: 2 } });
    await open("instructions");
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
    await open("instructions");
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
    await open("instructions");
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
    const local = ["mods-reload", "mods-pause", "mods_enabled-switch", ...["guardrails", "shell", "agents", "model_rules", "memory", "action_items"].map((name) => `pi_ext_${name}-switch`)];
    for (const scope of ["0", "1"] as const) {
      const off = new Set<string>();
      for (let tab = 0; tab < TABS.tools.length; tab++) {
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
      expect(local.filter((id) => !off.has(id))).toEqual([]);
    }
    // nor is anything switched or added where they are on
    const off = new Set<string>();
    for (const [name, show] of SCENES.filter(([name]) => /^(library|project_tools)/.test(name))) {
      for (const detail of [{}, { unfolded: "about" }]) {
        await start({ ...CORE, settings: { ...settings, can_manage_tools: false } });
        replies.catalog_list = { ...REPLIES.catalog_list, tools: [...REPLIES.catalog_list.tools, { ...tool("skill:other", "skills"), resolution: { ...tool("skill:other", "skills").resolution, on: false } }] };
        await open("library");
        show();
        view.refresh();
        await settle();
        view.set(cx, detail);
        for (const one of [...named("Switch"), ...named("Button"), ...named("IconButton")]) if (last(one, "disabled")) off.add(one.args[0]);
        expect([name, named("Switch").filter((one) => !last(one, "disabled"))]).toEqual([name, []]);
        expect([name, ids().filter((id) => /^(skill|profile)-\d/.test(id))]).toEqual([name, []]); // nothing to do with the tool itself
      }
    }
    for (const id of ["default-on", "place-1-on", `place-${CHATS}-inherit`, "everywhere-on", "everywhere-inherit", "tool-1-add", "tools-policy-on", "tools-policy-inherit"]) expect([id, off.has(id)]).toEqual([id, true]);
  });

  test("disabling, rejecting and reverting a mod ask about that revision, not the current row", async () => {
    const [pending, running] = CORE.atlas.mods.items;
    const show = (...items: any[]) => update({ atlas: { ...CORE.atlas, mods: { items } } });
    await open("tools/Mods");
    for (const [mod, action, verb, type] of [[running, "off", "Disable", "mod_disable"], [{ ...pending, approved_hash: "running" }, "off", "Disable", "mod_disable"], [pending, "off", "Reject", "mod_disable"], [pending, "revert", "Revert", "mod_revert"]] as const) {
      const ask = async () => {
        show(mod);
        await press(`mod-0-${action}`);
        expect(changes()).toEqual([]);
        expect(named("ConfirmModal")[0].args[1]).toBe(`${verb} ${mod.name}?`);
      };
      sent = [];
      await ask();
      view.sure.close();
      await settle();
      expect(changes()).toEqual([]);
      for (const changed of [[], [{ ...mod, hash: "other" }], [{ ...mod, approved_hash: "other" }], [{ ...mod, version: "2.0" }]]) {
        await ask();
        show(...changed);
        await sure();
        expect(changes()).toEqual([]);
        expect(toasts.at(-1)?.[0]).toContain("changed");
      }
      await ask();
      show({ id: "another" }, { ...mod, use_count: 42 });
      await sure();
      expect(changes()).toEqual([{ type, id: mod.id }]);
    }
  });

  test("turning off Agent memory disables recall without clearing the saved preference", async () => {
    await open("atlas/Memory");
    for (const learns of [false, true]) {
      update({ settings: { ...settings, safety: { ...settings.safety, atlas_learns: learns } } });
      const recall = named("Switch", "prompt_recall_enabled-switch")[0];
      expect([last(recall, "checked"), last(recall, "disabled"), changes()]).toEqual([true, !learns, []]);
    }
    await flip("prompt_recall_enabled-switch", false);
    expect(changes()).toEqual([{ type: "set_prompt_recall", on: false }]);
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
    await open("safety/Agent access");
    const said = (id: string) => named("SettingRow", id)[0];
    expect(last(said("grant-0"), "description")).toContain("Skills, Themes · One, File /etc/a:b, Project 99 · ");
    expect(said("saves-0").args[1]).toBe("Skill review");
    expect(last(said("saves-0"), "description")).toStartWith("pi · default · 2 saves"); // of grant 7, whose they are
    expect(JSON.stringify(draw().map(({ args }) => args.filter((arg) => typeof arg === "string")))).not.toContain("undefined");
  });

  test("each agent is offered only what the core does for it", async () => {
    const core = (path: string) => read(`../../src/core/${path}`);
    // `update_bar`: whose tabs can be restarted onto a newer version
    const updates = ["claude", "codex", "copilot"].filter((id) => core(`harness_${id}.odin`).includes("update_bar = true"));
    await open("harnesses/pi");
    for (const { id } of settings.harnesses) {
      view.set(cx, { harness: id });
      expect([id, ids().filter((id) => id.endsWith("-restart-go"))]).toEqual([id, id === "pi" || updates.includes(id) ? [`${id}-restart-go`] : []]);
    }
    view.set(cx, { harness: "claude" });
    sent = [];
    await press("claude-restart-go");
    expect(changes()).toEqual([{ type: "claude_restart_changed", harness: "claude", update: true }]);

    const refused = core("harness_overlay.odin").match(/if c\.harness != \.(\w+) && c\.harness != \.(\w+) && c\.harness != \.(\w+) \{/)!;
    await open("harnesses/rules");
    await press("overlay-add");
    expect(field("harness").options.map(({ value }: any) => value).sort()).toEqual(refused.slice(1).map((name) => name.toLowerCase()).sort());
  });

  test("MCP servers are listed, with the way to change them where they are kept", async () => {
    await open("tools");
    view.set(cx, { tab: 1 });
    expect(named("SettingRow", "mcp-0")[0].args[1]).toBe("docs");
    await press("mcp-claude-add");
    expect(copied).toEqual(["claude mcp add --scope user <name> -- <command>"]);
    expect(changes()).toEqual([]);
    expect(ids()).not.toContain("mcp-0-open"); // "user" is no file
    update({ settings: { ...settings, mcp_servers: [{ ...settings.mcp_servers[0], origin: "/home/me/.claude.json" }] } });
    await press("mcp-0-open");
    expect([changes(), view.shell.is_open()]).toEqual([[{ type: "open_file", path: "/home/me/.claude.json" }], false]);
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

  test("the web, pairing and whether machines are on", async () => {
    await does("web", () => flip("web_access-switch", false), { type: "set_web_access", on: false });
    await does("web", () => save("web_listen", " 127.0.0.1:7433 "), { type: "set_web_listen", address: "127.0.0.1:7433" });
    await does("web", () => press("web-pair-go"), { type: "web_pair" });
    expect(named("Text", "ABC-123")).toHaveLength(1);
    expect(named("StatusPill").map((one) => one.args[1])).toContain("5:00 left");
    expect(sent.some((one) => JSON.stringify(one).includes("ABC-123"))).toBe(false);
    await open("web");
    await press("device-0-revoke");
    expect(changes()).toEqual([]); // asked first
    await sure();
    expect(changes()).toEqual([{ type: "web_revoke", id: "d1" }]);
    await does("web/Machines", () => flip("remote_machines-switch", false), { type: "set_remote_machines", on: false });
  });

  test("a pairing code goes when it is over: too late, used, or web access is off", async () => {
    const code = () => named("Text", "ABC-123").length;
    const shown = async () => {
      await start();
      await open("web");
      await press("web-pair-go");
      expect([code(), timers.length]).toEqual([1, 1]);
    };
    await shown();
    timers[0].run(); // a second on
    expect([code(), timers.length]).toEqual([1, 1]);
    view.pairing.ends = Date.now();
    timers[0].run();
    expect([code(), timers.length, named("Text", "The code has expired. Show a new one.").length]).toEqual([0, 0, 1]);
    for (const [web, said] of [[{ devices: [...settings.web.devices, { id: "d2", name: "Tablet" }] }, "Tablet is paired. The code cannot be used again."], [{ enabled: false, listening: false }, "Web access is off, so the code no longer works."]] as const) {
      await shown();
      update({ settings: { ...settings, web: { ...settings.web, ...web } } });
      expect([code(), named("Text", said).length]).toEqual([0, 1]);
      timers[0]?.run();
      expect(timers).toEqual([]); // nothing counts any more
    }
  });

  test("the machines are in a window of their own: Settings leads there, and the core's focus on them does not open it", async () => {
    await open("web/Machines");
    await press("machines-show");
    expect([view.shell.is_open(), now.ui.machines_open]).toEqual([false, true]);
    await start();
    for (const target of ["machines", "machine_add"]) {
      update({ navigation: { focus_widget: "settings", focus_target: target } });
      await settle();
      expect([target, view.shell.is_open()]).toEqual([target, false]);
    }
    // from Settings the window goes there, and the focus stays where it went
    await start();
    await open("web");
    update({ navigation: { focus_widget: "settings", focus_target: "machine_add" } });
    await settle();
    expect([view.shell.is_open(), focuses()]).toEqual([false, []]);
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
    await does("alerts", () => select("os_jobs", "always"), { type: "set_notifications", macos: { jobs: "always" } });
    await does("alerts", () => select("sound_waiting", "tink"), { type: "set_notifications", sound: { waiting: "tink" } });
    await does("alerts/Updates", () => press("update-check"), { type: "update_check" });
    await does("alerts/Updates", () => press("update-download"), { type: "update_download" });
    await does("alerts/Updates", () => flip("update_checks-switch", false), { type: "set_update_check", on: false });
    expect(ids()).not.toContain("update-install");
    expect(named("StatusPill").map((one) => one.args[1])).toContain("Signed");
    update({ settings: { ...settings, updates: { ...settings.updates, phase: "ready" } } });
    await does("alerts/Updates", () => press("update-install"), { type: "update_install" });
  });

  test("what the core refuses is said, and the controls go back to what is set", async () => {
    await open("atlas/Memory");
    replies.set_memory_fts_retention = { ok: false, error: "Not now" };
    view.selects.retention.set_value("0");
    await select("retention", "0");
    expect(toasts).toEqual([["Not now", "danger"]]);
    expect(view.selects.retention.value()).toBe("90");
    // what the core asks the user itself is no refusal
    replies.set_memory_fts_retention = { ok: false, error: "", needs_confirmation: { summary: "Sure?" } };
    await select("retention", "0");
    expect(toasts).toHaveLength(1);
  });

  test("the controls follow the core", async () => {
    await open("atlas");
    update({ settings: { ...settings, theme: "ghostty", agent_name: "Ada", memory_fts_retention: 0, job_limits: { ...settings.job_limits, day: 12 } } });
    expect([view.edits.agent_name.value(), view.selects.retention.value(), view.edits.day.value()]).toEqual(["Ada", "0", "12"]);
    await open("appearance");
    expect(chosen("theme")).toEqual(["Ghostty theme"]);
  });
});

describe("who has what", () => {
  const sentTo = () => changes().flatMap(({ type, changes, name, on }) => (type === "catalog_set_activations" ? [changes] : [[type, name, on]]));
  const words = () => draw().filter(({ component }) => component === "Text").map(({ args }) => args[0]);
  /** The rows of the list on the left, by what a screen reader has for them; `go` presses one. */
  const list = () => named("ListDetailShell")[0].calls.filter(({ name }) => name === "row").flatMap(({ args }) => all(args[0])).filter((one) => one.component === "Row" && last(one, "on_click"));
  const labels = () => list().map((one) => last(one, "label"));
  const go = async (label: string) => {
    const row = list().find((one) => last(one, "label") === label);
    if (!row) throw new Error(`${label} is not in ${labels()}`);
    last(row, "on_click")({}, cx);
    await settle();
  };
  const on = (id: string) => last(named("Switch", id)[0], "checked");
  const tools = (press = "project_tools") => (setUi({ settings_open: true, settings_page: press }), settle());
  const off = (id: string, kind: string, source = "global") => ({ ...tool(id, kind, source), resolution: { ...tool(id, kind, source).resolution, on: false } });

  test("a tool has every place beside it, each with a switch of its own", async () => {
    await open("library");
    await go("skill:review, on in 2 of 3");
    expect(named("Switch").map(({ args }) => args[0])).toEqual(["default-on", `place-${CHATS}-on`, "place-1-on", "place-2-on"]);
    expect([on("default-on"), on(`place-${CHATS}-on`), on("place-1-on")]).toEqual([true, false, true]);
    expect(ids().filter((id) => /^place-.*-inherit$/.test(id))).toEqual([`place-${CHATS}-inherit`]); // only what was set there has a way back
    expect(named("StatusPill", "accent").map(({ args }) => args[1])).toEqual(["Set here"]);
    await flip("default-on", false);
    await flip("place-2-on", false); // neither is on screen
    await flip(`place-${CHATS}-on`, true);
    await press(`place-${CHATS}-inherit`);
    expect(sentTo()).toEqual([["0/skill:review=off"], ["2/skill:review=off"], [`${CHATS}/skill:review=on`], [`${CHATS}/skill:review=inherit`]]);
  });

  test("all of the places at once: only what differs is sent, in one change", async () => {
    await open("library");
    await go("skill:review, on in 2 of 3");
    await press("everywhere-on");
    await press("everywhere-off");
    await press("everywhere-inherit");
    expect(sentTo()).toEqual([[`${CHATS}/skill:review=on`], ["0/skill:review=off"], [`${CHATS}/skill:review=inherit`]]);
    // one that is locked has nothing to switch, and says so
    await go("skill:draft, on in 3 of 3");
    expect(named("Switch").every((one) => last(one, "disabled"))).toBe(true);
    expect([last(named("Button", "everywhere-off")[0], "disabled"), words().filter((text) => text === "Locked").length]).toEqual([true, 3]);
  });

  test("what an extension of Deckhand's is by default is its setting; where it is otherwise, the catalog's", async () => {
    replies.catalog_list = { ...REPLIES.catalog_list, tools: [tool("extension:model-rules", "extensions")], compare: { workspaces: ["", "/code/one"], tools: [{ id: "extension:model-rules", in: [{ on: false, source: "workspace" }] }] } };
    await open("library");
    await go("Extensions");
    await flip("default-on", false);
    await flip("place-1-on", true);
    await press("everywhere-on");
    expect(sentTo()).toEqual([["set_pi_extension", "model-rules", false], ["1/extension:model-rules=on"], ["1/extension:model-rules=on"]]);
  });

  test("one that is for some projects is read in each place the comparison has not, and no answer is another tool's", async () => {
    const limited = { ...off("skill:review", "skills", "restricted") };
    const plain = { ...REPLIES.catalog_list, tools: [limited, tool("skill:other", "skills")] };
    replies.catalog_list = { ...plain, compare: { workspaces: [""], tools: [] } };
    update({ settings: { ...settings, skills: [{ ...settings.skills[0], projects: ["/code/two"] }] } });
    const [library, chats, one, two] = [hold("catalog_list"), hold("catalog_list"), hold("catalog_list"), hold("catalog_list")];
    await open("library");
    view.chosen = "skill:review";
    await library(replies.catalog_list);
    sent = [];
    expect([on("place-2-on"), last(named("Switch", "place-2-on")[0], "disabled")]).toEqual([false, true]); // not known yet
    await chats(plain);
    await one(plain);
    await two({ tools: [tool("skill:review", "skills")] });
    expect(sent).toEqual([{ type: "catalog_list", project_id: 1, kind: "skills" }, { type: "catalog_list", project_id: 2, kind: "skills" }]);
    expect([1, 2, CHATS].map((id) => [on(`place-${id}-on`), last(named("Switch", `place-${id}-on`)[0], "disabled")])).toEqual([[false, true], [true, false], [false, true]]);
    // what it is for is changed in its own file
    await press("tool-limit");
    expect(view.form.title).toBe("Who gets review");
    view.dialog.dismiss();
    await settle();
    // another is chosen while it is read again: nothing more is asked for, and what comes is not that one's
    const late = hold("catalog_list");
    view.apart = null;
    await go("skill:review, on in Some");
    sent = [];
    await go("skill:other, on in 3 of 3");
    await late({ tools: [off("skill:review", "skills")] });
    expect([sent, on("place-2-on")]).toEqual([[], true]);
  });

  test("nothing is done to all places before each is known, and one the core refused to tell of is not known", async () => {
    // on in One and in two that no choice is set in, one of them hidden; the default is no answer for any
    update({ workspaces: { ...CORE.workspaces, items: [...CORE.workspaces.items, { id: 3, label: "Three", group: "projects", cwd: "/code/three", hidden: true }, { id: 4, label: "Four", group: "projects", cwd: "/code/four", hidden: true }] } });
    const here = (...tools: any[]) => ({ tools });
    replies.catalog_list = { ...REPLIES.catalog_list, tools: [off("skill:review", "skills", "restricted")], compare: { workspaces: ["", "/chats"], tools: [{ id: "skill:review", in: [{ on: false, source: "restricted" }] }] } };
    const bulk = () => ["everywhere-on", "everywhere-off"].map((id) => !last(named("Button", id)[0], "disabled"));
    const [library, ...reads] = Array.from({ length: 5 }, () => hold("catalog_list"));
    await open("library");
    await library(replies.catalog_list);
    const [four, one, three, two] = reads; // by their names
    await four(here(off("skill:review", "skills", "restricted")));
    await one(here(tool("skill:review", "skills")));
    expect([on("place-1-on"), bulk()]).toEqual([true, [false, false]]);
    await three(here(tool("skill:review", "skills")));
    await two({ ok: false, error: "busy" });
    expect([words().includes("On in 2 of 4 · 1 could not be read"), words().includes("Could not be read"), last(named("Switch", "place-2-on")[0], "disabled"), bulk()]).toEqual([true, true, true, [false, false]]);
    expect(ids().includes("place-4-on")).toBe(false); // hidden, and nothing to switch in it
    // asked again it is told, and all it is on in are switched
    const again = Array.from({ length: 4 }, () => hold("catalog_list"));
    await go("skill:review, on in Some");
    for (const [i, answer] of again.entries()) {
      expect(bulk()).toEqual([false, false]);
      await answer(here(i === 0 ? off("skill:review", "skills", "restricted") : tool("skill:review", "skills")));
    }
    expect([words().includes("On in 3 of 4"), bulk()]).toEqual([true, [false, true]]);
    const [look, ...looks] = Array.from({ length: 5 }, () => hold("catalog_list"));
    await press("everywhere-off");
    await look(replies.catalog_list);
    const stale = hold("catalog_list");
    for (const [i, answer] of looks.entries()) await answer(here(i === 0 ? off("skill:review", "skills", "restricted") : tool("skill:review", "skills")));
    expect(bulk()).toEqual([false, false]); // what it was before is not what it is
    await stale(replies.catalog_list);
    expect(sentTo()).toEqual([["1/skill:review=off", "3/skill:review=off", "2/skill:review=off"]]);
  });

  test("a project that comes while a tool is shown is asked about too", async () => {
    replies.catalog_list = { ...REPLIES.catalog_list, tools: [off("skill:review", "skills", "restricted")], compare: { workspaces: [""], tools: [] } };
    await open("library");
    sent = [];
    update({ workspaces: { ...CORE.workspaces, items: [...CORE.workspaces.items, { id: 5, label: "Five", group: "projects", cwd: "/code/five" }] } });
    await settle();
    expect(sent.at(0)).toEqual({ type: "catalog_list", project_id: CHATS, kind: "skills" });
    expect([sent.some(({ project_id }) => project_id === 5), words().includes("Reading…")]).toEqual([true, false]);
  });

  // ---- all places at once: those that are named, and no other ----

  const bulk = (id: string) => named("Button", id)[0];
  const ready = () => ["everywhere-on", "everywhere-off"].map((id) => !last(bulk(id), "disabled"));
  /** The comparison of the core's, with a project that a template has the review on in. */
  const pinned = (name: string) => ({ ...REPLIES.catalog_list, tools: [tool("skill:review", "skills")], compare: { workspaces: ["", `/code/${name}`], tools: [{ id: "skill:review", in: [{ on: true, source: "template" }] }] } });
  const withProjects = (...more: any[]) => update({ workspaces: { ...CORE.workspaces, items: [...CORE.workspaces.items, ...more] } });

  test("opened again, nothing is done to all places before they were compared again", async () => {
    replies.catalog_list = pinned("two");
    await open("library");
    await escape();
    const reads = [hold("catalog_list"), hold("catalog_list")];
    await open("library");
    // the tools are still known from before, and where they are on is not
    expect([ready(), last(bulk("everywhere-off"), "tooltip"), on("place-2-on"), words().includes("Reading where it is on…")]).toEqual([[false, false], "Reading where it is on…", false, true]);
    for (const answer of reads) await answer(replies.catalog_list);
    expect(last(bulk("everywhere-off"), "tooltip")).toBeUndefined();
    await press("everywhere-off");
    expect(sentTo()).toEqual([["0/skill:review=off", "2/skill:review=off"]]);
  });

  test("a hidden project that comes while the others are read is read too, before anything is done to all", async () => {
    replies.catalog_list = { ...REPLIES.catalog_list, tools: [off("skill:review", "skills", "restricted")], compare: { workspaces: [""], tools: [] } };
    const reads = Array.from({ length: 4 }, () => hold("catalog_list"));
    await open("library");
    const there = { tools: [tool("skill:review", "skills")] };
    await reads[0](replies.catalog_list);
    await reads[1](there);
    withProjects({ id: 5, label: "Five", group: "projects", cwd: "/code/five", hidden: true });
    const fifth = Array.from({ length: 4 }, () => hold("catalog_list"));
    await reads[2](there);
    await reads[3](there);
    expect(ready()).toEqual([false, false]); // of the fifth nothing is known
    for (const answer of fifth) await answer(there);
    expect([ready(), sent.some(({ project_id }) => project_id === 5)]).toEqual([[false, true], true]);
    const again = Array.from({ length: 5 }, () => hold("catalog_list"));
    await press("everywhere-off");
    expect([sentTo(), ready()]).toEqual([[], [false, false]]); // they are looked at once more first
    await again[0](replies.catalog_list);
    for (const answer of again.slice(1)) await answer(there);
    expect(sentTo()).toEqual([[`${CHATS}/skill:review=off`, "5/skill:review=off", "1/skill:review=off", "2/skill:review=off"]]);
  });

  test("all places are looked at again right before: nothing is sent when they are not what was shown", async () => {
    replies.catalog_list = pinned("one");
    await open("library");
    replies.catalog_list = pinned("two"); // done elsewhere, and nobody told
    await press("everywhere-off");
    expect([sentTo(), toasts.map(([, tone]) => tone), words().includes("From its setup")]).toEqual([[], ["warning"], true]);
    await press("everywhere-off");
    expect(sentTo()).toEqual([["0/skill:review=off", "2/skill:review=off"]]);
    // none can be pressed while a switch is still being answered
    const answered = hold("catalog_set_activations");
    await flip("place-2-on", false);
    expect(ready()).toEqual([false, false]);
    await answered();
    // nor is anything sent when a switch is pressed after it, or it is closed before that
    const [flipped, look] = [hold("catalog_set_activations"), hold("catalog_list")];
    toasts = [];
    await press("everywhere-off");
    await flip("place-1-on", false);
    await look(pinned("two"));
    expect([sentTo().slice(2), toasts.length]).toEqual([[["1/skill:review=off"]], 1]);
    await flipped();
    const late = hold("catalog_list");
    await press("everywhere-off");
    await escape();
    await late(pinned("two"));
    expect([sentTo().length, toasts.length]).toEqual([3, 2]);
  });

  // ---- Undo: of the last thing that was done, or of nothing ----

  const undoes = () => [...named("Button", "undo"), ...named("IconButton", "undo")].filter((one) => !last(one, "disabled")).length;
  /** The core made a change that it can take back. */
  const kept = (change_id: number) => ((replies.catalog_set_activations = { change_id }), update({ settings: { ...now.settings, undo: { change_id, area: "tools" } } }));

  test("Undo never takes back what is older than the last thing that was done", async () => {
    await open("library");
    await go("skill:review, on in 2 of 3");
    expect(undoes()).toBe(0); // the core has one of before: what was done after that, nobody knows here
    kept(42);
    await flip("place-2-on", false);
    expect(undoes()).toBe(1);
    // the default of one of Deckhand's extensions is in no history
    await go("Extensions");
    await go("GPT model rules, on in 3 of 3");
    const answer = hold("set_pi_extension");
    await flip("default-on", false);
    expect(undoes()).toBe(0); // nor while it is being done
    await answer({});
    expect([sentTo(), undoes()]).toEqual([[["2/skill:review=off"], ["set_pi_extension", "model-rules", false]], 0]);
    for (const page of ["appearance", "project"]) {
      view.show(page, cx);
      await settle();
      expect([page, undoes()]).toEqual([page, 0]);
    }
    view.set(cx, { page: "safety", tab: 3 });
    expect(last(named("Button", "undo-last-go")[0], "disabled")).toBe(true);
    await escape();
    await open("library");
    expect(undoes()).toBe(0);
    // what is done after it can be taken back, and is what is
    kept(43);
    await flip("place-2-on", false);
    await press("undo");
    expect([changes().at(-1), undoes()]).toEqual([{ type: "ledger_undo", change_id: 43 }, 0]);
  });

  test("Undo stays when nothing was done: only looked at, or refused", async () => {
    await open("library");
    kept(42);
    await flip("place-2-on", false);
    replies.set_pi_extension = { ok: false, error: "unknown" };
    view.do(cx, { type: "set_pi_extension", name: "shell", on: false });
    await settle();
    view.load(cx, { type: "skill_list", edit_path: "/s" }, () => {});
    view.do(cx, { type: "skill_verify", name: "review" });
    await settle();
    expect(undoes()).toBe(1);
  });

  test("the default of an extension is never changed together with choices that Undo is for", async () => {
    const listed = (own: boolean) => ({ ...REPLIES.catalog_list, tools: [tool("extension:model-rules", "extensions")], compare: { workspaces: ["", "/code/one"], tools: [{ id: "extension:model-rules", in: [own ? { on: true, source: "workspace" } : { on: true, source: "global" }] }] } });
    replies.catalog_list = listed(true);
    await open("library");
    await go("Extensions");
    expect([last(bulk("everywhere-off"), "disabled"), last(bulk("everywhere-off"), "tooltip")]).toEqual([true, "Switch its default off first: Undo is only for what is set for each place."]);
    // with nothing set for a place, the default is all there is to it
    replies.catalog_list = listed(false);
    view.refresh();
    await settle();
    await press("everywhere-off");
    expect(sentTo()).toEqual([["set_pi_extension", "model-rules", false]]);
  });

  test("a prompt of Deckhand's is not said to be on where a project may have its own of that name", async () => {
    const [bundled, own] = [tool("prompt:pi:go", "prompts"), off("prompt:go", "prompts", "missing")];
    replies.catalog_list = { ...REPLIES.catalog_list, tools: [bundled, own, tool("prompt:pi:other", "prompts")] };
    update({ workspaces: { ...CORE.workspaces, items: [...CORE.workspaces.items, { id: 3, label: "Three", group: "projects", cwd: "/code/three", hidden: true }] } }); // goes by the default, and is not asked about
    const [library, two] = [hold("catalog_list"), hold("catalog_list")];
    await open("library");
    view.set(cx, { kind: 2, chosen: "prompt:pi:go" });
    await library(replies.catalog_list);
    const second = () => [on("place-2-on"), last(named("Switch", "place-2-on")[0], "disabled")];
    expect([second(), on("place-1-on"), sent.at(-1)]).toEqual([[false, true], true, { type: "catalog_list", project_id: 2, kind: "prompts" }]);
    await two({ tools: [off("prompt:pi:go", "prompts", "restricted"), tool("prompt:go", "prompts")] });
    expect([second(), words().includes("Not allowed here"), words().includes("On in 2 of 3"), last(named("Button", "everywhere-off")[0], "disabled")]).toEqual([[false, true], true, true, false]);
    sent = [];
    update({ workspaces: { ...now.workspaces } });
    await settle();
    expect(sent).toEqual([]);
    // one that no project has its own of goes by the default without being asked about
    sent = [];
    await go("prompt:pi:other, on in 3 of 3");
    expect([second(), sent]).toEqual([[true, false], []]);
  });

  test("subagents of one name in two projects are each their own project's", async () => {
    const id = "profile:project:review";
    const at = (name: string) => `/code/${name}/.deckhand/agents/review.md`;
    const profile = (name: string) => ({ id: "review", name: "Review", role: "review", scope: "project", description: `Reviews ${name}`, archived: false, path: at(name), hash: name, project_cwd: `/code/${name}` });
    const listed = (name: string, one = tool(id, "subagents")) => ({ ...one, origin: at(name) });
    const gone = { ...settings.subagent_profiles[0], description: "An archived one", archived: true };
    update({ settings: { ...settings, subagent_profiles: [{ ...settings.subagent_profiles[0], description: "Works" }, profile("one"), profile("two"), gone] } });
    const answer = async (name: string) => {
      replies.catalog_list = { ...REPLIES.catalog_list, tools: [listed(name), tool("subagent:worker", "subagents")] };
      view.refresh();
      await settle();
      last(named("Tabs", "place-kinds")[0], "on_select")(1, cx);
    };
    await tools();
    await answer("one");
    expect(["Reviews one", "Reviews two", "Works", "An archived one"].map((text) => words().includes(text))).toEqual([true, false, true, false]);
    await go("Two");
    await answer("two");
    expect(["Reviews one", "Reviews two"].map((text) => words().includes(text))).toEqual([false, true]);
    // the library has one row for both, and says so; what is done with a file is done with that one
    replies.catalog_list = { ...REPLIES.catalog_list, tools: [listed("one", off(id, "subagents", "missing"))] };
    view.show("library", cx);
    await settle();
    view.set(cx, { kind: 1, chosen: id, unfolded: "about" });
    expect(["Reviews one", "Reviews two", "2 projects each have their own"].map((text) => words().includes(text))).toEqual([false, false, true]);
    for (const [i, name] of [[1, "one"], [2, "two"]] as const) {
      expect(words().some((text) => String(text).startsWith(at(name)))).toBe(true);
      sent = [];
      await press(`profile-${i}-edit`);
      expect(sent[0]).toEqual({ type: "subagent_profiles_get", edit_path: at(name) });
      view.dialog.dismiss();
      await settle();
    }
  });

  test("a refusal is said, and the switch is as it was", async () => {
    await open("library");
    replies.catalog_set_activations = { ok: false, error: "the file changed" };
    await flip("default-on", false);
    expect([toasts, on("default-on")]).toEqual([[["the file changed", "danger"]], true]);
  });

  test("the other way round: a place, and its tools; the policy too", async () => {
    await open("library");
    await choose("library-by", "By project");
    expect(labels()).toEqual(["All settings", "Add and edit tools", "Defaults", "Chats, 2 set here", "One, 1 set here", "Two"]);
    sent = [];
    await go("Two");
    expect(sent).toEqual([{ type: "catalog_list", project_id: 2, compare: true }]);
    await flip("tool-1-on", false);
    await flip("tools-policy-on", true);
    await press("tools-policy-inherit");
    await go("Defaults");
    await flip("tool-1-on", false);
    expect(changes()).toEqual([
      { type: "catalog_set_activations", changes: ["2/skill:review=off"] }, { type: "catalog_set_policy", project_id: 2, managed_only: "on" }, { type: "catalog_set_policy", project_id: 2, managed_only: "inherit" },
      { type: "catalog_set_activations", changes: ["0/skill:review=off"] },
    ]);
    // a project that goes while it is shown leaves the defaults
    await go("Two");
    update({ workspaces: { ...CORE.workspaces, items: CORE.workspaces.items.filter(({ id }) => id !== 2) } });
    await settle();
    expect([view.placed, view.catalog === null]).toEqual([0, false]);
  });

  test("a project's tools are its own alone: what it has, what was set there, and what it can have", async () => {
    replies.catalog_list = { ...REPLIES.catalog_list, tools: [tool("skill:a", "skills"), off("skill:b", "skills", "workspace"), off("skill:c", "skills"), off("skill:d", "skills", "restricted"), off("skill:e", "skills", "missing")] };
    await tools();
    expect([view.page, sent.filter(({ type }) => type === "catalog_list"), now.ui.settings_page]).toEqual(["project_tools", [{ type: "catalog_list", project_id: 1 }], null]);
    expect(words()).toContain("Tools in One");
    const said = JSON.stringify(all(named("ListDetailShell")[0].calls.find(({ name }) => name === "detail")!.args[0]).map(({ args }) => args.filter((arg) => typeof arg === "string")));
    for (const other of ["Two", "Chats", "Add and edit tools"]) expect([other, said.includes(other)]).toEqual([other, false]);
    expect(named("Switch").map(({ args }) => args[0])).toEqual(["tool-0-on", "tool-1-on", "tool-3-on", "tools-policy-on"]); // `c` is to be added, and `e` is another project's
    await flip("tool-0-on", false);
    await press("tool-1-inherit");
    await press("tool-2-add");
    expect(sentTo()).toEqual([["1/skill:a=off"], ["1/skill:b=inherit"], ["1/skill:c=on"]]);
    // one that is not on screen, and Chats
    await go("Two");
    await flip("tool-0-on", false);
    await go("Chats");
    await flip("tool-0-on", false);
    expect(sentTo().slice(3)).toEqual([["2/skill:a=off"], [`${CHATS}/skill:a=off`]]);
    await press("project-tools-library");
    expect([view.page, view.by]).toEqual(["library", "tool"]);
  });

  test("they are those of what is on screen: a chat's are Chats', and another machine's are not here", async () => {
    update({ tools: { ...CORE.tools, project: { id: CHATS, label: "Chats", workspace: "/chats" } } });
    await tools();
    expect([words().includes("Tools in Chats"), sent.filter(({ type }) => type === "catalog_list")]).toEqual([true, [{ type: "catalog_list", project_id: CHATS }]]);
    for (const project of [{ id: 77, label: "Far", workspace: "" }, null]) {
      update({ tools: { ...CORE.tools, project } });
      await settle();
      expect([named("EmptyState").length, named("Switch")]).toEqual([1, []]);
    }
  });

  test("Project Settings leads to the tools of the project that is chosen there, and back", async () => {
    await open("project");
    await go("Two");
    await press("project-tools-open");
    expect([view.page, words().includes("Tools in Two")]).toEqual(["project_tools", true]);
    await press("project-tools-settings");
    expect([view.page, view.planTarget.id]).toEqual(["project", 2]);
  });

  test("a hidden project's tools are its own too, and never those of the project on screen", async () => {
    update({ workspaces: { ...CORE.workspaces, items: CORE.workspaces.items.map((one) => (one.id === 2 ? { ...one, hidden: true } : one)) } });
    await open("project");
    await go("Two");
    await press("project-tools-open");
    expect([words().includes("Tools in Two"), list().filter((one) => last(one, "selected")).map((one) => last(one, "label"))]).toEqual([true, ["Two"]]);
    await flip("tool-1-on", false);
    expect(sentTo()).toEqual([["2/skill:review=off"]]);
  });

  test("the last that was pressed is what is shown, whenever the core says where it points", async () => {
    // the library was pressed, and then a project's tools before the core had heard
    const answer = hold("set_focus");
    await tools();
    focus("settings_tools");
    await settle();
    expect(view.page).toBe("project_tools");
    focus("settings");
    await answer();
    expect(view.page).toBe("project_tools");
    // pressed the other way round, it is what the core points at when it has done both
    const both = hold("set_focus");
    await tools();
    focus("settings_tools");
    await both({ ok: false }); // (so that the answer changes nothing itself)
    expect(view.page).toBe("library");
    // open on another page, and pressed twice
    await tools();
    expect(view.page).toBe("project_tools");
    view.show("web", cx);
    await tools();
    expect(view.page).toBe("project_tools");
    focus("settings_tools");
    await settle();
    expect(view.page).toBe("library");
    // closed, nothing of it is left to open it again
    await escape();
    expect([now.ui.settings_open, now.ui.settings_page, view.shell.is_open()]).toEqual([false, null, false]);
  });
});

describe("an answer that comes late", () => {
  const gone = () => {
    expect([view.shell.is_open(), view.dialog.is_open(), layers, view.form, view.pairing]).toEqual([false, false, [], null, null]);
    expect(draw().map(({ component }) => component)).toEqual(["div"]);
  };
  /** Everything that reads before it opens a form, and what it reads. */
  const FORMS: [string, any, string][] = [
    ["instructions", {}, "instructions-pi-edit"], ["tools", { unfolded: "skill-0" }, "skill-0-edit"], ["tools", { unfolded: "skill-0" }, "skill-0-share"],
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
    field("every").set_value("some");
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
    await open("instructions");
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
    await open("atlas/Memory");
    const answer = hold("set_memory_fts_retention");
    view.selects.retention.set_value("0");
    await select("retention", "0");
    await escape();
    await answer({ ok: false, error: "Not now" });
    expect(toasts).toEqual([["Not now", "danger"]]);
    await open();
    expect(view.selects.retention.value()).toBe("90");
  });
});

describe("the forms", () => {
  beforeEach(() => open("sessions"));
  const submit = () => named("FormModal", view.dialog)[0];

  test("ask before what was typed is lost, and cannot be sent half filled", async () => {
    await press("open-app-go");
    expect([view.dialog.dirty, last(submit(), "submit_disabled")]).toEqual([false, true]);
    field("name").set_value("docs");
    expect([view.dialog.dirty, last(submit(), "submit_disabled")]).toEqual([true, false]);
    field("name").set_value("");
    expect(view.dialog.dirty).toBe(false);
    last(submit(), "on_submit")(cx);
    await settle();
    expect(changes()).toEqual([]);
  });

  test("stay open with the reason when the core refuses, and close when it does not", async () => {
    await press("open-app-go");
    replies.new_app_tab = { ok: false, error: "Already added" };
    await fill({ name: "docs" });
    expect(view.dialog.is_open()).toBe(true);
    expect(named("Text", "Already added")).toHaveLength(1);
    delete replies.new_app_tab;
    last(submit(), "on_submit")(cx);
    last(submit(), "on_submit")(cx); // once is enough
    await settle();
    expect(view.dialog.is_open()).toBe(false);
    expect(changes()).toHaveLength(2);
  });
});

describe("the setup checklist", () => {
  const setup = async (more: any = {}, agents: any[] = []) => {
    await start({ ...CORE, desk: {}, ui: { welcome_open: true }, ...more });
    replies.get_state = { focus: { agents } };
    [watches, sent] = [[], []];
    view = new Overlays();
    view.init(undefined, cx);
    await settle();
    await settle();
    expect(view.layers.welcome.is_open()).toBe(true);
  };
  const form = () => named("FormModal", view.layers.welcome)[0];
  const submit = async () => (last(form(), "on_submit")(cx), await settle());
  const buttons = () => ids().filter((id) => String(id).startsWith("setup-"));

  test("opens by itself, and offers each agent what it needs", async () => {
    await setup();
    expect(sent).toEqual([{ type: "get_state" }]); // for what the core would run
    sent = [];
    expect(named("BrandMark").map((one) => last(one, "size"))).toEqual(["xl"]);
    // pi is there; Claude Code is too old, Antigravity is missing, Copilot is still looked for, Codex only wants a sign-in
    expect(buttons()).toEqual(["setup-check", "setup-copy-claude", "setup-install-agy", "setup-browse", "setup-main-folder"]);
    expect(named("Text", "Sign in on its own screen, in its first tab.")).toHaveLength(1);
    await press("setup-install-agy");
    expect(sent).toEqual([{ type: "install_agy" }]); // the core asks first
    sent = [];
    await press("setup-check");
    expect(sent).toEqual([{ type: "rescan" }, { type: "set_focus", widget: "setup" }, { type: "get_state" }]);
  });

  test("shows how the copy that is there is updated, as the core has it, and never a way to a second one", async () => {
    const old = { state: "too_old", update_available: true };
    const nix = { update_command: "nix profile upgrade pi", update_note: "Installed with nix: update it there" };
    const rows = [harness("pi", { ...old, ...nix }), harness("claude", { ...old, update_note: "Installed with mise: update it with that package manager" })];
    await setup({ settings: { ...settings, harnesses: rows } }, [{ id: "pi", action: "update", command: nix.update_command, runnable: false }, { id: "claude", action: "update", runnable: false }]);
    expect(buttons().filter((id) => /-(copy|run)-/.test(id))).toEqual(["setup-copy-pi"]);
    for (const row of rows) expect(named("Text", `This version is too old for Deckhand. ${row.update_note}.`)).toHaveLength(1);
    await press("setup-copy-pi");
    expect(copied).toEqual([nix.update_command]);
    // a released core says neither: as it was, by the plan it has, else by the maker's way
    await setup({ settings: { ...settings, harnesses: [harness("pi", old), harness("claude", old)] } }, [{ id: "pi", action: "update", command: "npm install -g pi", runnable: true }]);
    expect(named("Text", "This version is too old for Deckhand.")).toHaveLength(2);
    expect([named("Text", "npm install -g pi").length, buttons().includes("setup-run-pi"), named("Text").some((one) => String(one.args[0]).endsWith("https://claude.ai/install.sh | bash"))]).toEqual([1, true, true]);
  });

  const AGENTS = [{ id: "claude", action: "update", command: "claude update", runnable: true }, { id: "codex", action: "none" }];
  const installing = (status: string, more: any = {}) => ({ term_id: 88, item: "claude", status, code: 0, ...more });

  test("updates an agent in a terminal below it, by the core's own command", async () => {
    await setup({}, AGENTS);
    expect(buttons()).toEqual(["setup-check", "setup-copy-claude", "setup-run-claude", "setup-install-agy", "setup-browse", "setup-main-folder"]);
    sent = [];
    await press("setup-run-claude");
    expect(sent).toEqual([{ type: "harness_install", item: "claude", command: "claude update" }]);
    setUi({ harness_run: installing("running") });
    await settle();
    expect(named("Surface").map((one) => one.args)).toEqual([["install-88", { kind: "terminal", tab: 88 }]]);
    expect(["setup-run-claude", "setup-run-close"].map((id) => last(named("Button", id)[0], "disabled"))).toEqual([true, true]);
    setUi({ harness_run: installing("failed", { code: 3 }) });
    await settle();
    expect(named("Text").some((one) => String(one.args[0]).includes("exit code 3"))).toBe(true);
    sent = [];
    await press("setup-run-close");
    expect(changes()).toEqual([{ type: "harness_install", item: "", dismiss: true }]);
    setUi({ harness_run: null });
    await settle();
    expect(named("Surface")).toEqual([]);
  });

  const held = () => last(form(), "held");
  /** The user leaves it: Escape, Cancel, × or a click beside it. */
  const leave = async () => (view.layers.welcome.close(), await settle());
  const wait = async (ms: number) => {
    const due = timers.filter((one) => one.ms === ms);
    timers = timers.filter((one) => one.ms !== ms);
    for (const { run } of due) run();
    await settle();
  };

  test("has one way out beside its own button, and none while an install runs", async () => {
    await setup({}, AGENTS);
    expect([held(), last(form(), "footer_action"), ids().filter((id) => String(id).startsWith("welcome-"))]).toEqual([false, undefined, ["welcome-browse", "welcome-open"]]);
    setUi({ harness_run: installing("running") });
    await settle();
    expect(held()).toBe(true);
    // a folder can still be added: that alone does not close it
    view.welcomeFolder.set_value("/code/one");
    view.mainFolder.set_value("~/Notes");
    replies.add_project = { created_id: 1 };
    replies.set_home_dir = { ok: false, error: "no such folder" };
    sent = [];
    await submit();
    expect([sent.map((one) => one.type), view.welcomeFolder.value(), view.mainFolder.value()]).toEqual([["set_home_dir"], "/code/one", "~/Notes"]);
    view.mainFolder.set_value("");
    await submit();
    expect([sent.at(-1).type, view.welcomeFolder.value(), view.layers.welcome.is_open()]).toEqual(["add_project", "", true]);
    setUi({ harness_run: installing("done") });
    await settle();
    expect(held()).toBe(false);
    await leave();
    expect([view.layers.welcome.is_open(), sent.at(-1)]).toEqual([false, { type: "setup_sheet", open: false }]);
  });

  test("keeps what was typed until the core has it closed", async () => {
    await setup({}, AGENTS);
    view.welcomeFolder.set_value("/code/one");
    view.mainFolder.set_value("~/Notes");
    const typed = () => [view.welcomeFolder.value(), view.mainFolder.value(), view.layers.welcome.is_open()];
    // an install that this did not hear of yet
    replies.setup_sheet = { ok: false, error: "an install is running" };
    view.layers.welcome.close();
    setUi({ harness_run: installing("running") });
    await settle();
    await settle();
    expect(typed()).toEqual(["/code/one", "~/Notes", true]);
    // without a core it closes all the same
    setUi({ harness_run: null });
    await settle();
    replies.setup_sheet = { ok: false, error: "not connected" };
    await leave();
    expect(typed()).toEqual(["/code/one", "~/Notes", false]);
    setUi({ welcome_open: true });
    await settle();
    delete replies.setup_sheet;
    await leave();
    expect(typed()).toEqual(["", "", false]);
  });

  test("asks again for what the core would run while it looks for the agents, a few times", async () => {
    const asks = () => sent.filter((one) => one.type === "get_state").length;
    await setup();
    expect([asks(), buttons().includes("setup-run-claude")]).toEqual([1, false]);
    replies.get_state = { focus: { agents: AGENTS } };
    await wait(150);
    expect([asks(), buttons().includes("setup-run-claude"), timers]).toEqual([2, true, []]);
    // none ever: it gives up
    timers = [];
    await setup();
    for (let i = 0; i < 10 && timers.length > 0; i++) await wait(timers[0].ms);
    expect([asks(), timers]).toEqual([5, []]);
    // closed, it asks no more
    await setup();
    await leave();
    await wait(150);
    expect([asks(), timers]).toEqual([1, []]);
  });

  test("Check again, and a refusal, read anew what the core would run", async () => {
    const now = () => last(named("Button", "setup-run-claude")[0], "on_click");
    await setup({}, AGENTS);
    const other = [{ ...AGENTS[0], command: "npm update claude" }];
    // the core lets go of what it knew, and looks again
    replies.get_state = { focus: { agents: [] } };
    await press("setup-check");
    replies.get_state = { focus: { agents: other } };
    await wait(150);
    now()({}, cx);
    await settle();
    expect(sent.at(-1)).toEqual({ type: "harness_install", item: "claude", command: "npm update claude" });
    replies.harness_install = { ok: false, error: "The checklist changed: nothing was run" };
    replies.get_state = { focus: { agents: AGENTS } };
    now()({}, cx);
    await settle();
    expect(sent.slice(-2).map((one) => one.type)).toEqual(["harness_install", "get_state"]);
    delete replies.harness_install;
    now()({}, cx);
    await settle();
    expect(sent.at(-1).command).toBe("claude update");
  });

  test("copies the command to install or to update one, where the core runs none", async () => {
    await setup({}, [{ id: "claude", action: "update", command: "brew upgrade claude", runnable: false }]);
    await press("setup-copy-claude");
    expect([copied, buttons().includes("setup-run-claude")]).toEqual([["brew upgrade claude"], false]); // the core knows how this one was installed
    await setup({ settings: { ...settings, harnesses: ["pi", "claude", "codex", "copilot"].map((id) => harness(id, { installed: false, state: "missing" })) } });
    const manifest = read("../../src/core/harness_manifest.odin") + read("../../src/core/codex.odin");
    for (const id of ["pi", "claude", "codex", "copilot"]) {
      copied = [];
      await press(`setup-copy-${id}`);
      expect([id, copied.length, manifest.includes(copied[0])]).toEqual([id, 1, true]);
    }
    expect(changes()).toEqual([]);
  });

  test("the core is asked again while it still looks for an agent, whose command it does not know until then", async () => {
    await setup({}, [{ id: "claude", state: "unchecked" }]);
    expect([buttons().includes("setup-run-claude"), timers.length]).toEqual([false, 1]);
    replies.get_state = { focus: { agents: [{ id: "claude", state: "missing", command: "claude update", runnable: true }] } };
    sent = [];
    timers[0].run();
    await settle();
    expect([buttons().includes("setup-run-claude"), sent, timers.length]).toEqual([true, [{ type: "get_state" }], 1]);
  });

  test("offers the main folder the core found, and says how; what is typed stays, and so does what is set", async () => {
    const found = { path: "/notes", why: "named in ~/.pi/agent/AGENTS.md; it has a sessions/ folder" };
    const why = () => named("Text", `Found: ${found.why}.`).length;
    await setup({ ui: { welcome_open: true, welcome_folder: found } });
    expect([view.mainFolder.value(), why(), last(form(), "submit_disabled"), last(form(), "submit_label")]).toEqual(["/notes", 1, false, "Use folder"]);
    expect(now.ui.welcome_folder).toBeNull();
    view.mainFolder.set_value("/mine");
    await settle();
    expect(why()).toBe(0);
    // it opens by itself before the core has said, or is asked for again while it is open
    setUi({ welcome_folder: found });
    await settle();
    expect(view.mainFolder.value()).toBe("/mine");
    view.mainFolder.set_value("");
    setUi({ welcome_folder: { path: "~/Deckhand", why: "" } });
    await settle();
    expect([view.mainFolder.value(), why()]).toEqual(["~/Deckhand", 0]);
    await submit();
    expect(changes()).toEqual([{ type: "set_home_dir", path: "~/Deckhand", create: true }, { type: "setup_sheet", open: false }]);
  });

  test("sets the main folder, and then adds the project", async () => {
    await setup();
    expect(last(form(), "submit_disabled")).toBe(true);
    view.mainFolder.set_value("~/Deckhand");
    await press("setup-main-folder");
    const home = { type: "set_home_dir", path: "~/Deckhand", create: true };
    expect([changes(), view.mainFolder.value(), view.layers.welcome.is_open()]).toEqual([[home], "", true]);
    // both that were typed and not saved, in their order; when the first is refused nothing is lost
    view.mainFolder.set_value("~/Deckhand");
    view.welcomeFolder.set_value("/code/one");
    replies.set_home_dir = { ok: false, error: "no such folder" };
    sent = [];
    await submit();
    expect([changes(), view.layers.welcome.is_open(), view.welcomeFolder.value()]).toEqual([[home], true, "/code/one"]);
    replies.set_home_dir = {};
    replies.add_project = { created_id: 1 };
    sent = [];
    await submit();
    expect([sent, view.layers.welcome.is_open()]).toEqual([[home, { type: "add_project", cwd: "/code/one" }, { type: "setup_sheet", open: false }], false]);
  });
});

describe("a library with much in it", () => {
  const KINDS = ["skills", "prompts", "extensions", "subagents"];
  const many = <T>(count: number, make: (i: number) => T) => Array.from({ length: count }, (_, i) => make(i));
  /** `size` of all there is: 1 is 120 skills, 100 that were removed and 200 tools in the catalog, and as much of the rest. */
  const load = (size = 1) => {
    const [half, full] = [60 * size, 100 * size];
    const skill = (i: number, more: any) => ({ id: `s${i}`, name: `s${i}`, status: "active", enabled: true, trusted: true, version: 1, path: `/s/s${i}/SKILL.md`, description: "Does", harness: "claude", projects: ["/code/one"], ...more });
    replies.adoption_list = { adoptions: many(full, (i) => ({ id: `b${i}`, kind: i % 2 ? "skill_removed" : "native_skill_removed", source_path: `/s/lost${i}`, restored: false })) };
    replies.catalog_list = {
      ...REPLIES.catalog_list,
      tools: many(200 * size, (i) => tool(["skill:s", "prompt:pi:p", "extension:e", "subagent:a"][i % 4] + (i >> 2), KINDS[i % 4])),
      compare: { workspaces: ["", ...many(30, (i) => `/code/p${i}`)], tools: many(200 * size, (i) => ({ id: ["skill:s", "prompt:pi:p", "extension:e", "subagent:a"][i % 4] + (i >> 2), global_on: true, differs: true, in: many(30, () => ({ on: false, source: "workspace" })) })) },
    };
    update({
      workspaces: { selected: 1, items: [...CORE.workspaces.items, ...many(30, (i) => ({ id: 100 + i, name: `p${i}`, label: `p${i}`, group: "projects", cwd: `/code/p${i}` }))] },
      settings: {
        ...settings,
        skills: [...many(half, (i) => skill(i, { source: "deckhand" })), ...many(half, (i) => skill(half + i, { source: "native" }))],
        plugins: many(full, (i) => ({ harness: "claude", account: "", name: `p${i}`, enabled: true })),
        mcp_servers: many(full, (i) => ({ harness: "claude", account: "", name: `m${i}`, transport: "stdio", origin: "/x" })),
        subagent_profiles: many(half, (i) => ({ id: `a${i}`, name: `a${i}`, role: `a${i}`, scope: "global", path: `/a/a${i}.md`, hash: "h", project_cwd: "" })),
        subagent_native: many(half, (i) => ({ name: `n${i}`, harness: "claude", scope: "global", path: `/n/n${i}.md` })),
      },
    });
  };
  /** How many tools of a place are shown. */
  const switched = () => named("Switch").filter(({ args }) => /^tool-\d+-on$/.test(args[0])).length;
  /** Of each card, how many rows of a list it has. */
  const listed = () => Object.fromEntries(named("SettingsGroup").map((card) => [card.args[0], card.calls.flatMap(({ args }) => args.flat()).filter((one) => one?.drawn?.component === "SettingRow" && /-\d+$/.test(one.drawn.args[0])).length]));
  const PLACES = ["tools", "tools/MCP servers", "tools/Extensions & plugins", "tools/Subagents", "project", "library", "project_tools"];

  test("shows no more than a page of any list, and one row for all that was removed", async () => {
    load();
    await open("tools");
    expect(listed()).toMatchObject({ "Shared skills": 25, "In the agents' own folders": 25, Removed: 0, Prompts: 25 });
    expect(named("SettingRow").filter(({ args }) => String(args[0]).startsWith("removed")).map(({ args }) => args[1])).toEqual(["Removed backups (100)"]);
    await open("tools/MCP servers");
    expect(listed()["Claude Code's MCP servers"]).toBe(25);
    await open("tools/Extensions & plugins");
    expect(listed()).toMatchObject({ Plugins: 25 });
    await open("tools/Subagents");
    expect(listed()).toMatchObject({ Subagents: 25, "In the agents' own folders": 25 });
    await open("project_tools");
    expect([switched(), named("Tabs", "place-kinds")[0].args[1][0]]).toEqual([25, "Skills 50"]);
    await open("library");
    const inList = () => named("Row").filter((one) => /, on in /.test(last(one, "label") ?? "")).length;
    expect(inList()).toBe(25);
    await press("page-library-0");
    expect(inList()).toBe(50);
  });

  test("shows more when asked, and starts again for another tab, project or filter", async () => {
    load();
    await open("tools");
    const shown = () => listed()["Shared skills"];
    const more = () => named("Button").filter(({ args }) => args[0] === "page-skills").map((one) => last(one, "label"))[0];
    expect(more()).toBe("Show more (35 remaining)");
    const RESETS: [string, () => any][] = [
      ["a filter", async () => { view.filters.state.set_value("local"); last(named("Select", view.filters.state)[0], "on_change")("local", cx); }],
      ["the filters gone", () => press("tools-clear")],
      ["words", () => view.finder.set_value("s")],
      ["a project", () => scope("1")],
      ["a tab", async () => { view.turn(cx, { tab: 1 }); view.turn(cx, { tab: 0 }); }],
      ["a page", async () => { view.show("web", cx); view.show("tools", cx); }],
    ];
    for (const [name, reset] of RESETS) {
      await press("page-skills");
      expect([name, shown(), more()]).toEqual([name, 50, "Show more (10 remaining)"]);
      await reset();
      await settle();
      expect([name, shown()]).toEqual([name, 25]);
    }
    view.finder.set_value("");
    await press("page-skills");
    await press("page-skills");
    expect([shown(), more()]).toEqual([60, undefined]); // all of them, each once
    expect(new Set(ids()).size).toBe(ids().length);

    await press("removed-more");
    expect(listed().Removed).toBe(20);
    expect(last(named("Button", "page-removed")[0], "label")).toBe("Show more (80 remaining)");
    await press("page-removed");
    expect(listed().Removed).toBe(40);
    sent = [];
    await press("removed-39-restore");
    expect(changes()).toEqual([{ type: "adoption_restore", id: "b39" }]);
    await press("removed-more");
    expect(listed().Removed).toBe(0);

    await open("project_tools");
    await press("page-place-tools");
    expect(switched()).toBe(50);
    last(named("Tabs", "place-kinds")[0], "on_select")(4, cx);
    last(named("Tabs", "place-kinds")[0], "on_select")(0, cx);
    expect(switched()).toBe(25);
  });

  test("a draw asks the window for no more, however much there is, and is quick", async () => {
    /** Draws a place, and says how often a control was asked for its value, and how long the quickest of a few took. */
    const cost = async (place: string, size: number) => {
      await start();
      load(size);
      // Pick a project before entering a global tool page: those pages have no project picker.
      if (place.startsWith("tools")) {
        await open("tools");
        await scope("1");
        if (place.includes("/")) await card(place.split("/")[1]);
      } else await open(place);
      let asked = 0;
      for (const one of [view.finder, view.projectSearch, view.scope, view.filters.state, view.filters.harness]) {
        const { value } = one;
        one.value = () => (asked++, value());
      }
      view.render(cx);
      const reads = asked;
      const took = Array.from({ length: 5 }, () => { const from = Bun.nanoseconds(); view.render(cx); return (Bun.nanoseconds() - from) / 1e6; });
      return { reads, ms: Math.min(...took) };
    };
    for (const place of PLACES) {
      const [one, ten] = [await cost(place, 1), await cost(place, 10)];
      expect([place, ten.reads]).toEqual([place, one.reads]);
      expect([place, one.reads < 25]).toEqual([place, true]);
      expect([place, one.ms < 20]).toEqual([place, true]);
    }
  });

  test("a tool of the catalog is found by its id, and none of another project's", async () => {
    load();
    await open("tools");
    expect([view.tool("skill:s7")?.name, view.tool("skill:none")]).toEqual(["skill:s7", undefined]);
    const late = hold("catalog_list");
    await scope("1");
    expect(view.tool("skill:s7")).toBeUndefined();
    await late({ ...REPLIES.catalog_list, tools: [tool("skill:s7", "skills", "workspace")] });
    expect([view.tool("skill:s7").resolution.source, view.tool("skill:s8")]).toEqual(["workspace", undefined]);
  });
});

/** What only Deckhand's own prompt sends (`refusal` in `window/src/host.rs`). */
const NEVER = [...read("../src/host.rs").match(/if matches!\(\s*kind,([^)]+)\)/s)![1].matchAll(/"(\w+)"/g)].map(([, type]) => type);
/** Commands of the core that `schema/released-v1.json` has not yet: out of here, and of the panel's cast, when it does. */
const UNRELEASED = new Map<string, Map<string, boolean>>();
/** The window's own, which the core never hears of (`window/src/editor_file.rs`). */
const OWN = new Map([["set_editor", new Map(Object.keys(CORE.ui.editor).filter((key) => key !== "problem" && key !== "path").map((key) => [key, false]))]]);
/** Arguments the core takes and its list of commands leaves out (`command_harness` in `src/core/harness.odin`). */
const UNLISTED: Record<string, string[]> = { new_claude_session: ["harness"] };

test("what the panel sends that has no type yet is the core's, and approving a mod is not in it", () => {
  expect(NEVER).toEqual(expect.arrayContaining(["mod_approve", "mod_propose"]));
  for (const file of FILES) for (const type of NEVER) expect([file, readFileSync(`${PANEL}/${file}`, "utf8").includes(type)]).toEqual([file, false]);
  for (const [type, args] of UNRELEASED) {
    expect(read("../../src/core/command_table.odin")).toContain(`{type = "${type}", args = "${[...args.keys()].join(", ")}"`);
    expect([type, COMMANDS.has(type)]).toEqual([type, false]);
  }
  expect(read("../../src/core/harness.odin")).toMatch(/case New_Claude_Session: +return c\.harness, true/);
  for (const [type, args] of Object.entries(UNLISTED)) for (const arg of args) expect([type, arg, COMMANDS.get(type)!.has(arg)]).toEqual([type, arg, false]); // or it goes from here
});

test("whatever is pressed, on any page, is a command the core has, with its arguments", async () => {
  const types = new Set<string>();
  const check = () => {
    for (const { type, ...args } of sent) {
      types.add(type);
      expect(NEVER).not.toContain(type);
      const known = COMMANDS.get(type) ?? OWN.get(type) ?? UNRELEASED.get(type);
      expect([type, Boolean(known)]).toEqual([type, true]);
      expect([type, Object.keys(args).filter((arg) => !known!.has(arg) && !UNLISTED[type]?.includes(arg)), [...known!].filter(([arg, needed]) => needed && args[arg] === undefined).map(([arg]) => arg)]).toEqual([type, [], []]);
      expect([type, "confirm" in args, "confirm_token" in args]).toEqual([type, false, false]); // the window's own to send
    }
    for (const id of ran) expect([id, ACTIONS.has(id)]).toEqual([id, true]);
    [sent, ran] = [[], []];
  };
  const given: Record<string, (one: Drawn) => any[]> = { on_click: () => [{}, cx], on_change: (one) => [one.component === "Select" ? "1" : true, cx], on_select: () => [1, cx], on_save: () => ["5", cx], on_confirm: () => [cx], on_submit: () => [cx] };

  // what can be pressed, each with a name: what it is, what it says, and which of those that are and say the same
  const handlers = () => {
    const seen = new Map<string, number>();
    const drawn = draw();
    const list = new Set(drawn.find((one) => one.component === "ListDetailShell")!.calls.filter(({ name }) => name === "row").flatMap(({ args }) => all(args[0])));
    return drawn.filter((one) => !last(one, "disabled")).flatMap((one) => one.calls.filter(({ name }) => given[name]).map(({ name, args }) => {
      const what = JSON.stringify([one.component, name, one.args.filter((arg) => typeof arg === "string"), last(one, "label"), last(one, "title")]);
      seen.set(what, (seen.get(what) ?? 0) + 1);
      return { one, name, does: args[0], listed: list.has(one), key: `${what} ${seen.get(what)}` };
    }));
  };
  for (const scope of ["0", "1", "2"]) { // the second project has a setup
    const gone = new Set<string>(); // the pages of the list, which are gone to from every page for the first project, and once for each other
    for (const [, show] of SCENES) {
      const reset = async (detail: any) => {
        await start();
        await open();
        view.scope.set_value(scope);
        view.grantee.set_value("1");
        show();
        view.refresh();
        await settle();
        view.set(cx, { verified: REPLIES.skill_verify, ...detail });
        sent = [];
      };
      await reset({});
      const plain = handlers();
      const known = new Set(plain.map(({ key }) => key));
      // a detail is pressed for what it brings: the rest of its page is pressed without it
      const pressed = DETAILS.flatMap((detail: any) => {
        if (Object.keys(detail).length === 0) return plain.flatMap(({ key, listed }, i) => (listed && scope !== "0" && gone.size === gone.add(key).size ? [] : [[detail, i]]));
        const was = Object.fromEntries(Object.keys(detail).map((key) => [key, view[key]]));
        view.set(cx, detail);
        const brought = handlers().flatMap(({ key }, i) => (known.has(key) ? [] : [[detail, i]]));
        view.set(cx, was);
        return brought;
      });
      for (const [detail, i] of pressed) {
        await reset(detail);
        const { one, name, does } = handlers()[i];
        expect([one.component, one.args[0], name, typeof does(...given[name](one))?.then]).toEqual([one.component, one.args[0], name, "undefined"]); // the runtime takes no promise from a callback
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
  // each of these is somewhere to be pressed
  for (const type of [
    "set_theme", "set_appearance", "set_text_size", "set_terminal_text_size", "set_reduce_motion", "set_dim_panes", "set_layout", "open_workspace", "set_home_dir", "set_folder", "setup_sheet", "set_keep_sessions", "set_tidy_projects",
    "set_pi_path", "set_harness_model", "set_harness_flags", "set_claude_default_flags", "set_claude_usage", "set_project_harness", "reset_project_harnesses", "add_claude_account", "rename_claude_account", "set_claude_account_default", "remove_claude_account",
    "add_antigravity_account", "rename_antigravity_account", "set_antigravity_account_default", "remove_antigravity_account", "install_agy", "harness_overlay_set", "harness_overlay_approve", "harness_overlay_remove", "instructions_set", "set_agent_name", "set_agent_model",
    "catalog_set_activations", "catalog_set_policy", "skill_write", "skill_set_scope", "skill_graduate", "skill_trust_assets", "skill_verify", "skill_remove", "skill_purge", "skill_adopt", "skills_adopt_all", "skills_trust_all", "setup_template_save", "setup_template_apply", "setup_template_sync", "setup_template_unlink", "instruction_plan", "instructions_adopt", "adoption_restore", "adoption_purge", "prompt_create", "set_pi_extension",
    "subagent_profile_create", "subagent_profile_set", "subagent_profile_clone", "subagent_profile_archive", "subagent_profile_purge", "subagent_adopt", "subagents_adopt_all", "set_mods_enabled", "set_mods_paused", "mod_disable", "mod_revert", "mod_reload", "mod_check", "restart_without_mods",
    "set_permission_level", "set_safety_dial", "set_confirm_policy", "set_close_confirm", "set_job_limits", "jobs_pause", "set_memory_fts_retention", "set_project_memory_link", "set_atlas_learns", "set_prompt_recall", "grant_create", "grant_narrow", "grant_pause", "grant_resume", "grant_revoke", "grant_undo_group", "ledger_undo", "copy_control_token",
    "set_web_access", "set_web_listen", "web_pair", "web_revoke", "set_remote_machines", "set_machines_reachable",
    "new_claude_session", "new_chat", "open_file", "create_file", "reveal_in_finder", "copy_control_token", "set_notifications", "set_notify", "update_check", "update_download", "update_later", "update_skip", "set_update_check",
  ])
    expect([type, types.has(type)]).toEqual([type, true]);
}, 240_000); // (five seconds of work: a minute was not enough on a Mac with a load of 200)

describe("what is worked out", () => {
  test("a harness's state and its steps", () => {
    const of = (more: any) => harnessState(harness("pi", more))[1];
    expect([of({}), of({ pending: true, installed: false }), of({ installed: false, state: "missing" }), of({ state: "too_old" }), of({ signed_out: true }), of({ state: "error" })]).toEqual(["Installed", "Checking…", "Not installed", "Update needed", "Signed out", "Not loaded"]);
    const done = (more: any) => steps("claude", harness("claude", more)).map((step: any) => step.done);
    expect([done({}), done({ installed: false }), done({ signed_out: true }), done({ update_available: true })]).toEqual([[true, true, true], [false, false, false], [true, true, false], [true, false, true]]);
    const update = (more: any) => steps("pi", harness("pi", { update_available: true, ...more }))[1];
    expect(update({ update_command: "nix profile upgrade pi", update_note: "Installed with nix: update it there" })).toMatchObject({ command: "nix profile upgrade pi", text: "Update it: this version is too old for Deckhand · Installed with nix: update it there" });
    // a released core says neither: as it was
    expect(update({})).toEqual({ id: "version", done: false, text: "Update it: this version is too old for Deckhand", command: steps("pi", harness("pi", { installed: false }))[0].command });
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

  test("every setting of the core has a place, and only a page or a setting is one", () => {
    for (const { id } of REGISTRY) expect([id, PAGES.some(([page]: string[]) => page === placeFor(id)?.page)]).toEqual([id, true]);
    expect([placeFor("web"), placeFor("codex_accounts"), placeFor("job_limits"), placeFor("nothing"), placeFor("")]).toEqual([{ page: "web", tab: undefined }, { page: "harnesses", tab: "codex" }, { page: "atlas", tab: 2 }, undefined, undefined]);
    for (const [id, place] of MORE) expect([id, PAGES.some(([page]: string[]) => page === place.split(".")[0])]).toEqual([id, true]);
    expect(new Set(MORE.map(([id]: string[]) => id)).size).toBe(MORE.length);
  });

  test("a search has the exact name first, and letters in their order only when no words match", () => {
    const all = index(settings.items);
    const labels = (query: string) => search(all, query).map(({ label }: any) => label);
    expect(labels("kit gallery")[0]).toBe("Kit Gallery");
    expect(labels("appearance")[0]).toBe("Appearance");
    expect(labels("kt gllry")).toEqual(["Kit Gallery"]);
    expect([labels("  "), labels("zzzq")]).toEqual([[], []]);
    expect(labels("a").length).toBeLessThanOrEqual(40);
  });

  test("settings_pending clears on ack and clicking an Atlas notification preserves its new inbox focus", async () => {
    await start({ ...CORE, navigation: { focus_widget: "atlas", focus_target: "" } });
    setUi({ settings_open: true, settings_pending: true });
    update({ navigation: { focus_widget: "settings", focus_target: "" } });
    await settle();
    expect(now.ui.settings_pending).toBeFalsy();
    // Now an Atlas notification navigates to atlas:inbox
    sent = [];
    update({ navigation: { focus_widget: "atlas", focus_target: "inbox" } });
    await settle();
    expect([view.shell.is_open(), sent]).toEqual([false, []]);
  });

  test("a refused edit resets after switching away and back to its page", async () => {
    await open("atlas");
    view.turn(cx, { tab: 2 });
    const refuse = hold("set_pi_path");
    const save = last(named("InlineEditRow").find((el) => el.args[0] === view.edits.pi_path)!, "on_save");
    view.edits.pi_path.set_value("relative/pi");
    save("relative/pi", cx);
    view.show("appearance", cx);
    await refuse({ ok: false, error: "must be absolute" });
    view.show("atlas", cx);
    expect(view.edits.pi_path.value()).toBe(settings.pi_path);
  });

  test("early Escape on Settings opened over Atlas cancels in-flight set_focus and ignores late echo", async () => {
    await start({ ...CORE, navigation: { focus_widget: "atlas", focus_target: "" } });
    const finishOpen = hold("set_focus");
    const finishClose = hold("set_focus");
    setUi({ settings_open: true, settings_pending: true });
    draw();
    expect(view.shell.is_open()).toBe(true);
    // Close before core echoes focus_widget: "settings"
    view.shell.dismiss();
    view.closed();
    await settle();
    expect(sent.at(-1)).toEqual({ type: "set_focus", widget: "" });
    expect(view.shell.is_open()).toBe(false);
    // Late echo of "settings" must not reopen Settings
    update({ navigation: { focus_widget: "settings", focus_target: "" } });
    expect(view.shell.is_open()).toBe(false);
    await finishOpen({ ok: true });
    update({ navigation: { focus_widget: "", focus_target: "" } });
    await finishClose({ ok: true });
    expect(view.shell.is_open()).toBe(false);
  });
});
