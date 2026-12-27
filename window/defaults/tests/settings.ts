// Settings' pages that are still on the old core, against a `deckhand` and a `deckhand-ui` that write down what they are
// told. Its frame, its switches and the pages that moved are tested on the new one (settings_core.ts): here the frame gets
// its views out of the old core's slices, and what it sends is written down as the old core's command (`viewsOf`,
// `OLD`). All of this goes with the last page.

import { expect, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { all, COMPONENTS, type Drawn, last, load, made, ROOT, STATES } from "./load";
import { cx, element, failed, fresh, put, state } from "./settings_ui";
export * from "./settings_ui";

export const PANEL = `${ROOT}panels/settings`;
export const FILES = readdirSync(PANEL).filter((name) => name.endsWith(".js"));
export const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
export const API = read("types/deckhand.d.ts");
/** Of each command its arguments, and whether each is needed. */
export const COMMANDS = new Map([...API.matchAll(/^    "(\w+)": \{(.*)\};$/gm)].map(([, name, args]) => [name, new Map([...args.matchAll(/"(\w+)"(\??):/g)].map(([, arg, optional]) => [arg, !optional]))]));
export const ACTIONS = new Set([...API.matchAll(/^    \| "(\w+)"/gm)].map(([, id]) => id));
/** The library's icons that Settings uses (`DeckhandAssets::has_icon` in deckhand-shell has all of lucide's), and Deckhand's own. */
export const ICONS = new Set([..."arrow-left arrow-right bell blocks book-open bot check chevron-down chevron-right circle-check circle-user close copy ellipsis file folder folder-open globe layers layout-dashboard message-circle network package palette panel-right plus refresh-cw rotate-ccw search server settings square-terminal undo-2 wrench".split(" "), ...readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""))]);
/** The core's registry of settings. */
export const REGISTRY = [...read("../../src/core/settings_registry.odin").matchAll(/^\t\{id = "(\w+)".* label = "([^"]*)".* kind = \.(\w+)/gm)].map(([, id, label, kind]) => ({ id, label, kind }));

// ---- the stand-ins ----

/** What the Mac's folder chooser is answered with. */
export let folder: string | null = null;
export let sent: any[] = [];
export let ran: string[] = [];
export let toasts: any[][] = [];
/** What the window has measured, `undefined` where nothing does, and how often it was asked. */
export let snapshot: any;
export let measured = 0;
export let replies: Record<string, any> = {};
/** The answers a test gives when it wants to, by command, the first asked for first. */
export let held: Record<string, Promise<any>[]> = {};
export function hold(type: string) {
  let answer!: (data?: any) => void;
  (held[type] ??= []).push(new Promise((done) => (answer = done)));
  return async (data?: any) => (answer(data), settle());
}
/** Lets everything that was started come to its end, and draws what comes of it: what is drawn is what hears that a layer closed. */
export async function settle() {
  for (let turn = 0; turn < 3; turn++) await new Promise((done) => setImmediate(done));
  if (failed.length > 0) throw failed.shift();
  view.render(cx);
}

/** The views the frame reads, each out of the slices it has the same in. */
const VIEWS: Record<string, [string[], (...slices: any[]) => any]> = {
  settings: [["settings"], (s) => {
    const value = (id: string) => s.items?.find((one: any) => one.id === id)?.value;
    const named = {
      theme: s.theme, appearance: s.appearance, reduce_motion: s.reduce_motion, dim_panes: s.dim_panes_off === undefined ? undefined : !s.dim_panes_off, keep_sessions: value("keep_sessions"), tidy_projects: value("tidy_projects"), atlas_notifications: value("agent_notify"),
      notifications: s.notifications && { dock_badge: value("bell_dock"), ...Object.fromEntries(s.notifications.map(({ kind, bell, os, sound }: any) => [kind, { bell, system: os, sound }])) },
    };
    return {
      settings: Object.entries(named).flatMap(([name, value]) => (value === undefined ? [] : [{ name, value }])),
      choices: [["claude", "claude_skip_permissions"], ["codex", "codex_full_access"]].map(([harness, id]) => ({ harness, skips_permissions: value(id) })),
      extensions: ["guardrails", "shell", "agents", "model-rules", "memory", "action-items"].map((extension) => ({ harness: "pi", extension, on: value(`pi_ext_${extension.replaceAll("-", "_")}`) })),
      usage_sources: [{ harness: "claude", status_line: value("claude_usage_statusline"), background: value("claude_usage_background") }],
      web: { on: s.web?.enabled, listening: s.web?.listening, browsers: (s.web?.devices ?? []).map(({ id, name }: any) => ({ device: id, name })), listen: s.web_listen && { address: s.web_listen } },
      reachable: s.machines?.reachable, machines_on: s.machines?.enabled, memory_on: s.safety?.atlas_learns, memory_days: s.memory_fts_retention, plugins_on: s.safety?.mods_enabled, plugins_hide_rows: value("mod_allow_hide_rows"), job_pi: s.pi_path, folders: [],
    };
  }],
  status: [["settings"], (s) => ({ update: { state: s.updates?.offered ? "available" : "up_to_date", checks: s.updates && !s.updates.checks_off, later: false } })],
  jobs: [["settings"], (s) => {
    const { max_cost: run_usd, timeout: run_seconds, max_turns: run_turns, day: day_usd, week: week_usd, month: month_usd, concurrency: at_once, loop_calls: same_call, stall: silent_seconds, fail_pause: failures } = s.job_limits ?? {};
    return { paused: s.items?.find((one: any) => one.id === "jobs_paused")?.value, limits: { run_usd, run_seconds, run_turns, day_usd, week_usd, month_usd, at_once, same_call, silent_seconds, failures } };
  }],
  atlas: [["settings"], (s) => ({ name: s.agent_name, last_change: s.undo?.change_id, model: s.items?.find((one: any) => one.id === "atlas_model")?.value })],
  tools: [["settings"], (s) => ({ harnesses: [{ harness: "pi", models: (s.choices?.models ?? []).map(({ id }: any) => id) }] })],
  navigation: [["navigation", "status"], (at = {}, status = {}) => ({ focus: [at.focus_widget, at.focus_target].filter(Boolean).join(":"), right_width: status.right_width })],
  desk: [["navigation", "sessions", "tools"], (at = {}, sessions = {}, tools) => ({ left_tab: at.left_tab, atlas_open: at.home_open, session: tools?.project ? sessions.current : undefined, project: tools?.project?.id })],
  sessions: [["sessions", "tools"], (sessions, tools) => Object.fromEntries((sessions.open ?? []).map(({ id, title }: any) => [id, { session: id, title, project: tools?.project?.id === CHATS ? undefined : tools?.project?.id }]))],
  projects: [["workspaces"], ({ items = [] }) => Object.fromEntries(items.filter(({ group }: any) => group !== "chats").map((one: any) => [one.machine ? `${one.id}@${one.machine}` : one.id, { project: one.id, name: one.label || one.name, folder: one.cwd ?? "", missing: Boolean(one.missing), hidden: Boolean(one.hidden || one.tidied), dock: one.kind === "dry_dock" ? "dock" : undefined }]))],
};
let views: Record<string, any> = {};
let derived: Record<string, any[]> = {};
function viewsOf(state: any) {
  for (const [name, [slices, make]] of Object.entries(VIEWS)) {
    const given = slices.map((slice) => state[slice]);
    if (derived[name]?.every((one, i) => Object.is(one, given[i]))) continue; // a view that did not move is the same object
    derived[name] = given;
    views = { ...views, [name]: given[0] === undefined ? undefined : make(...given) };
  }
  return views;
}

const on = (type: string) => ({ on }: any) => ({ type, on });
/** What the frame and the switches send, as the old core has it. */
const OLD: Record<string, (command: any) => any> = {
  "view.focus": ({ widget }) => ({ type: "set_focus", widget }),
  "file.open": (command) => ({ ...command, type: "open_file" }), "file.create": (command) => ({ ...command, type: "create_file" }), // (`openFile`, for the pages that aren't on the new core)
  "ledger.undo": ({ what }) => ({ type: "ledger_undo", change_id: what.change }),
  "setting.set": ({ setting: { name, value } }) => (name === "notifications" ? { type: "set_notifications", dock: value.dock_badge } : { type: name === "atlas_notifications" ? "set_notify" : `set_${name}`, on: value }),
  "agent.extension": ({ extension: name, on }) => ({ type: "set_pi_extension", name, on }),
  "agent.configure": ({ harness, set }) => ({ type: "set_claude_default_flags", harness, skip_permissions: set.on }),
  "usage.set_sources": ({ status_line: statusline, background }) => ({ type: "set_claude_usage", ...(statusline === undefined ? { background } : { statusline }) }),
  "plugin.set_enabled": on("set_mods_enabled"), "plugin.allow_hide_rows": on("set_mod_allow_hide_rows"), "memory.set_enabled": on("set_atlas_learns"), "job.pause": () => ({ type: "jobs_pause" }), "job.resume": () => ({ type: "jobs_resume" }),
  "machine.set_enabled": on("set_remote_machines"), "machine.set_reachable": on("set_machines_reachable"), "web.set_access": on("set_web_access"), "update.set_check": on("set_update_check"),
};
/** An answer of the old core, as the frame is told of one. (An editor's own command still looks at `ok`.) */
function ended(request: any, reply: any) {
  if (reply?.ok === false) return { ...reply, end: "refused", refusal: { code: reply.needs_confirmation ? "declined" : reply.error === "no such file" ? "not_found" : "not_now", message: reply.error || "The core refused it" } };
  const change = reply?.sync_change_id || reply?.change_id;
  const more = { ...(change && { change }), ...(request.type === "ledger_undo" && { undone: [request.change_id] }), ...(reply?.expires_in && { until: Date.now() + reply.expires_in * 1000 }) };
  return { ok: true, data: reply, created_id: reply?.created_id, end: "ok", reply: { ...reply, ...more } };
}

export let now: any = {};
/** The view's `watch`es: a change of one is what draws it again. */
export let watches: { select: (s: any) => any; value: any }[] = [];
export let redrawn = 0;
export let telling = false;
/** The store's slices are replaced, and who watches is told, as `deckhand.js` does. */
export function update(slices: any) {
  if (telling) throw new Error("a selector changes the store"); // those after it would then hear of an older state last
  now = { ...now, ...slices };
  now.views = viewsOf(now);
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
export function focus(widget: string) {
  const [focus_widget, focus_target] = widget.split(":");
  const { focus_target: _, ...navigation } = now.navigation ?? {};
  update({ navigation: { ...navigation, focus_widget, ...(focus_target && { focus_target }) } });
}
export const setUi = (partial: any) => update({ ui: { ...now.ui, ...partial } });
export async function command(given: any) {
  const request = OLD[given.type]?.(given) ?? given;
  sent.push(request);
  await null; // it is sent when what runs now is done
  const known = (await held[request.type]?.shift()) ?? replies[request.type];
  const reply = request.compare && known?.tools && !known.compare ? { ...known, compare: COMPARED(known.tools) } : known;
  if (request.type === "set_focus" && reply?.ok !== false && !reply?.told) focus(request.widget); // a change comes before the result (`told`: it came already)
  return ended(request, reply);
}

export const WINDOW: Record<string, any> = {
  "gpui-kit": { View: class {}, div: () => element("div", []) },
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

export const [{ default: Settings }, { PAGES, TABS, MORE, harnessState, index, placeFor, readLimit, search, stepText, LIMITS }, { WIDTHS }, { EDITOR_KEYS, SHORTCUTS }, { KINDS }, { profileChange }, { steps }] = await load(
  WINDOW,
  "panels/settings/main.js", "panels/settings/model.js", "panels/modals/chrome.js", "panels/settings/shortcuts.js", "panels/settings/library.js", "panels/settings/tools.js", "panels/settings/harnesses.js",
);
// The setup checklist is the overlays panel's: it reads the store by itself, and neither ⌘P nor ⌃Tab has a part in this.
export const [{ default: Overlays }] = await load(
  { ...WINDOW, "../../lib/store.js": { shallow: Object.is, store: { getState: () => now } }, "./find.js": { Find: class { state = { is_open: () => false }; } }, "./recent.js": { switcherOf: () => null, switcher: () => null } },
  "panels/overlays/main.js",
);

// ---- what the core shows ----

export const CLASSES = ["library_write", "settings_write", "fs_write", "session_restart", "delete", "tab_close", "app_quit", "open_link", "panel_action"];
export const harness = (id: string, more: any = {}) => ({ id, name: id, installed: true, pending: false, state: "ok", version: "1.2.3", signed_out: false, update_available: false, flag_count: 0, instruction_mode: "inherit", projects: [], accounts: [], ...more });
export const inProject = (project_id: number, name: string, more: any = {}) => ({ project_id, name, account: "", account_source: "global", model: "", model_source: "harness", thinking: "", thinking_source: "harness", flags: "", flags_source: "harness", flag_count: 0, ...more });
export const accounts = (name: string) => [{ id: name, name, is_default: true, can_remove: false }, { id: `${name}-work`, name: "Work", is_default: false, can_remove: true, method: "Google account", sign_in: "signed_in", models: 3 }];
export const settings = {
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
export const EDIT = { path: "/s/review/SKILL.md", hash: "h", version: 3, description: "Reviews", text: "1. Read\n2. Check\n", harnesses: [], projects: [] };
export const PROFILE = { path: "/a/worker.md", role: "worker", scope: "global", project_cwd: "", text: "Work.", frontmatter: "---\nname: worker\n---\n", description: "Works", model: "", thinking: "high", mode: "writer", harnesses: ["pi"], tools: [], skills: [], mcp_servers: [], hash: "h1" };
export const tool = (id: string, kind: string, source = "global") => ({ name: id, owner: "", origin: `/files/${id}`, version: "", local: false, locked: false, resolution: { id, kind, on: true, source, reason: "Because.", global: "on", workspace: "on" } });
/** The core's own answer: `One` has the model rules by its own choice, and Chats the review. */
export const COMPARED = (tools: any[]) => ({
  workspaces: ["", "/chats", "/code/one"],
  tools: tools.map(({ resolution: { id, on, source } }) => ({ id, global_on: on, differs: false, in: ["/chats", "/code/one"].map((cwd) => (`${cwd} ${id}` === "/chats skill:review" ? { on: !on, source: "workspace" } : { on, source })) })),
});
export const REPLIES = {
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
export const CHATS = 50;
export const CORE = {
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

export let view: any;
export const draw = () => all(view.render(cx));
export const mounted = (drawn: Drawn[]) => drawn.flatMap((one) => [one.args, ...one.calls.map((call) => call.args)].flat()).filter((given) => STATES.includes(given?.kind));
export const named = (component: string, first?: any) => draw().filter((one) => one.component === component && (first === undefined || one.args[0] === first));
export const ids = () => draw().filter((one) => ["Button", "IconButton", "Switch", "SegmentedControl", "Tabs", "SettingRow"].includes(one.component)).map((one) => one.args[0]);

export async function press(id: string) {
  const button = named("Button", id)[0] ?? named("IconButton", id)[0];
  if (!button) throw new Error(`there is no button ${id}`);
  if (last(button, "disabled")) throw new Error(`${id} is disabled`);
  last(button, "on_click")({}, cx);
  await settle();
}
export async function flip(id: string, on: boolean) {
  last(named("Switch", id)[0], "on_change")(on, cx);
  await settle();
}
/** Chooses a segment by its words. */
export async function choose(id: string, label: string) {
  const [control] = named("SegmentedControl", id);
  last(control, "on_select")(control.args[1].indexOf(label), cx);
  await settle();
}
/** Chooses the project the tools are shown for. */
export async function scope(project: string) {
  view.scope.set_value(project);
  last(named("Select", view.scope)[0], "on_change")(project, cx);
  await settle();
}
/** The cards to choose one of: their names, and which is on. */
export const cards = (kind: string) => named("Row").filter((one) => last(one, "label")?.endsWith(` ${kind}`));
export const chosen = (kind: string) => cards(kind).filter((one) => last(one, "selected")).map((one) => last(one, "label"));
export async function card(label: string) {
  last(named("Row").find((one) => last(one, "label") === label)!, "on_click")({}, cx);
  await settle();
}
export const select = async (key: string, value: string) => {
  last(named("Select", view.selects[key])[0], "on_change")(value, cx);
  await settle();
};
export const save = async (key: string, value: string) => {
  view.edits[key].current = value; // the row shows it from then on, whatever comes of it
  last(named("InlineEditRow", view.edits[key])[0], "on_save")(value, cx);
  await settle();
};
export const field = (key: string) => view.form.fields.find((one: any) => one.key === key).state;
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
/** What was sent, but for what the page reads for itself and where it has the core look. */
export const changes = () => sent.filter(({ type }) => !["catalog_list", "adoption_list", "grant_list", "get_state", "set_focus"].includes(type));
export const focuses = () => sent.filter(({ type }) => type === "set_focus").map(({ widget }) => widget);
/** The user closes it: Escape, Cancel or a click outside. */
export const shell = () => named("FormModal", view.shell);
export const escape = async () => (view.shell.close(), await settle());

/** The pages that are on the new core: settings_pages.test.ts has them. */
export const MOVED = ["appearance", "layout", "sessions", "editor", "alerts"];
/** The others and their tabs: how each is reached. */
export const SCENES: [string, () => void][] = PAGES.filter(([page]: string[]) => !MOVED.includes(page)).flatMap(([page]: string[]) =>
  page === "project_tools" ? KINDS.map(([, name]: string[], tab: number) => [`${page}: ${name}`, () => void view.set(cx, { page, tab })]) :
  page === "library" ? [
    ...KINDS.map(([, name]: string[], kind: number) => [`library: ${name}`, () => void view.set(cx, { page, by: "tool", kind, chosen: "" })]),
    ...[0, 2, CHATS].map((placed) => [`library: place ${placed}`, () => void view.set(cx, { page, by: "place", kind: 0, placed })]),
  ] :
  page === "harnesses" ? [...settings.harnesses.map(({ id }) => id), "rules"].map((harness) => [`harnesses: ${harness}`, () => void view.set(cx, { page, harness })]) : (TABS[page] ?? [""]).map((name: string, tab: number) => [name ? `${page}: ${name}` : page, () => void view.set(cx, { page, tab })]),
);
/** Goes to a page, and its tab by name. */
export const at = (page: string, tab?: string) => () => view.set(cx, { page, ...(page === "harnesses" ? { harness: tab ?? "" } : { tab: tab ? TABS[page].indexOf(tab) : 0 }) });
/** What can be unfolded or shown on top of a page. */
export const DETAILS = [{}, ...[0, 1, 2, 3].map((i) => ({ unfolded: `skill-${i}` })), ...[0, 1, 2].map((i) => ({ unfolded: `profile-${i}` })), ...["claude", "codex", "agy"].map((id) => ({ unfolded: `${id}-account-1` })), { unfolded: "pi-projects" }, { unfolded: "removed" }, { unfolded: "about" }, { unfolded: "tool-0" }, { unfolded: "grant-0", granting: { harness: "pi", actions: ["skill"] }, pairing: { code: "ABC-123", address: "http://mac:7433", ends: Date.now() + 1e9, known: ["d1"] }, planned: { harness: "claude", id: 1, name: "One", plan: REPLIES.instruction_plan.plans[0] } }];

export async function start(core: any = CORE) {
  fresh();
  [sent, ran, toasts, watches] = [[], [], [], []];
  [replies, held] = [{ ...REPLIES }, {}];
  [snapshot, measured] = [undefined, 0];
  now = { ...core, views: viewsOf(core) };
  view = new Settings();
  view.init(undefined, cx);
  await settle();
}
/** Opens it, at a page and its tab: `web/Machines`. */
export async function open(place = "") {
  const [page, tab] = place.split("/");
  setUi({ settings_open: true });
  if (page) (view.show(page, cx), at(page, tab)());
  await settle();
  sent = [];
}

export const begin = () => start();

// ---- the tests ----

/** Opens a page, does one thing, and expects just these commands. */
export const does = async (page: string, act: () => Promise<any>, ...commands: any[]) => {
  await open(page);
  await act();
  expect(changes()).toEqual(commands);
};

export const onScreen = (project: any) => update({ tools: { ...now.tools, project } });
export const TWO = { id: 2, label: "Two", harness: "claude" };

/** What a test sets anew. (It reads them by their names.) */
export const rig = {
  set copied(value: typeof copied) { put({ copied: value }); },
  set folder(value: typeof folder) { folder = value; },
  set measured(value: typeof measured) { measured = value; },
  set notified(value: typeof notified) { put({ notified: value }); },
  set question(value: typeof question) { put({ question: value }); },
  set ran(value: typeof ran) { ran = value; },
  set redrawn(value: typeof redrawn) { redrawn = value; },
  set sent(value: typeof sent) { sent = value; },
  set snapshot(value: typeof snapshot) { snapshot = value; },
  set timers(value: typeof timers) { put({ timers: value }); },
  set toasts(value: typeof toasts) { toasts = value; },
  set view(value: typeof view) { view = value; },
  set watches(value: typeof watches) { watches = value; },
};
