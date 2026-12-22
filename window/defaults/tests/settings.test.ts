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
        for (const child of name === "child" ? given : name === "children" ? given[0] : []) if (!child?.drawn) throw new Error(`${component}.${String(name)} was given ${child}`);
        if (name === "when" && given[0]) given[1](self);
        return self;
      },
  });
  return self;
}

function state(kind: string, args: any[]) {
  const initial = { InputState: args[1], TextAreaState: args[1], SelectState: args[2], InlineEditState: args[1] }[kind] ?? "";
  const heard: ((event: any, cx: any) => void)[] = [];
  const self = {
    kind, args, shown: false, dirty: false, options: [] as any[], current: initial,
    value: () => self.current,
    set_value(value: string) {
      if (typeof value !== "string") throw new Error(`${kind} takes text, not ${typeof value}`);
      self.current = value;
      for (const handler of heard) handler({}, cx);
    },
    set_options: (options: any[]) => void (self.options = options),
    on: (_: string, handler: (event: any, cx: any) => void) => heard.push(handler) > 0,
    open: () => void (self.shown = true),
    close: () => void (self.shown = false),
    commit: () => void (self.shown = false),
    is_open: () => self.shown,
    set_dirty: (dirty: boolean) => void (self.dirty = dirty),
  };
  return self;
}

let notified = 0;
let pending: Promise<void>[] = [];
let sent: any[] = [];
let ran: string[] = [];
let toasts: any[][] = [];
let copied: string[] = [];
let replies: Record<string, any> = {};
const cx: any = {
  notify: () => void notified++,
  spawn: (work: (cx: any) => Promise<void>) => void pending.push(work(cx)),
  write_to_clipboard: (text: string) => void copied.push(text),
};
async function settle() {
  while (pending.length > 0) await pending.shift();
  await new Promise((done) => setImmediate(done)); // what the page reads for itself
}

let now: any = {};
/** The view's `watch`es: a change of one is what draws it again. */
let watches: { select: (s: any) => any; value: any }[] = [];
let redrawn = 0;
let listeners: { select: (s: any) => any; was: any; hear: (value: any) => void }[] = [];
/** The store's slices are replaced, and who listens is told, as `lib/store.js` does. */
function update(slices: any) {
  now = { ...now, ...slices };
  for (const one of [...listeners]) {
    const value = one.select(now);
    if (Object.is(value, one.was)) continue;
    one.was = value;
    one.hear(value);
  }
  for (const one of watches) {
    const value = one.select(now);
    if (!Object.is(value, one.value)) redrawn++;
    one.value = value;
  }
}
const setUi = (partial: any) => update({ ui: { ...now.ui, ...partial } });
async function command(request: any) {
  sent.push(request);
  if (request.type === "set_focus") update({ navigation: { ...now.navigation, focus_widget: request.widget } });
  const reply = replies[request.type];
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
    subscribeWithSelector: (select: any, hear: any) => void listeners.push({ select, was: select(now), hear }),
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
  web_pair: { code: "ABC-123", expires_in: 300, until: 9, address: "http://mac:7433" },
  mod_check: { checked: 2, out_of_band: [] },
  grant_list: {
    grants: [{ id: 7, agent: { harness: "pi", profile: "default" }, actions: ["skill", "theme"], targets: [{ kind: "project", id: "1" }], duration: "until_revoked", state: "active", last_used_ts: 5 }, { id: 8, agent: { harness: "codex", profile: "default" }, actions: ["skill"], targets: [], duration: "session", state: "paused" }],
    groups: [{ id: 9, grant: 7, target: { kind: "skill", id: "review" }, commits: 2, last_ts: 4, state: "closed" }], propose_only: ["mods"],
  },
};
const CORE = {
  settings,
  status: { left_open: true, right_open: true, right_width: 320 },
  workspaces: { selected: 1, items: [{ id: 1, name: "one", label: "One", group: "projects" }, { id: 2, name: "two", label: "Two", group: "projects" }] },
  atlas: {
    mods: { items: [{ id: "m", name: "M", status: "pending_approval", waiting_approval: true, hash: "mh", pending_caps: ["exec"], caps: [], has_previous: true }, { id: "n", name: "N", status: "loaded", caps: ["ui"] }] },
    log: { items: [{ change_id: 40, ts: 3, actor: "pi", action: "update", summary: "Changed review", undoable: true }] },
  },
  navigation: { focus_widget: "", focus_target: "" },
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
const select = async (key: string, value: string) => {
  last(named("Select", view.selects[key])[0], "on_change")(value, cx);
  await settle();
};
const save = async (key: string, value: string) => {
  last(named("InlineEditRow", view.edits[key])[0], "on_save")(value, cx);
  await settle();
};
const field = (key: string) => view.form.fields.find((one: any) => one.key === key).state;
async function fill(values: Record<string, string>) {
  for (const [key, value] of Object.entries(values)) field(key).set_value(value);
  last(named("FormModal", view.dialog)[0], "on_submit")(cx);
  await settle();
}
/** What was sent, but for what the page reads for itself. */
const changes = () => sent.filter(({ type }) => !["catalog_list", "adoption_list", "grant_list"].includes(type));

/** The pages, and those of the tools: how each is reached. */
const SCENES: [string, () => void][] = PAGES.flatMap(([page]: string[]) =>
  page === "tools" ? TABS.map((name: string, tab: number) => [`tools: ${name}`, () => void view.set(cx, { page, tab })]) : page === "harnesses" ? settings.harnesses.map(({ id }) => [`harnesses: ${id}`, () => void view.set(cx, { page, harness: id })]) : [[page, () => void view.set(cx, { page })]],
);
/** What can be unfolded or shown on top of a page. */
const DETAILS = [{}, ...[0, 1, 2, 3].map((i) => ({ unfolded: `skill-${i}` })), ...[0, 1, 2].map((i) => ({ unfolded: `profile-${i}` })), { unfolded: "grant-0", granting: { harness: "pi", actions: ["skill"], project: 0 }, pairing: REPLIES.web_pair }];

async function start(core: any = CORE) {
  [sent, ran, toasts, copied, pending, listeners, watches] = [[], [], [], [], [], [], []];
  replies = { ...REPLIES };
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
    view.shell.close();
    last(view_root(), "on_close")(false, cx);
    await settle();
    expect(now.ui.settings_open).toBe(false);
    expect(changes()).toEqual([]);
    closed();
  });
  // the element that was drawn while it was open: a native overlay tells it after it has closed
  const view_root = () => {
    view.shell.shown = true;
    const [root] = named("FormModal", view.shell);
    view.shell.shown = false;
    return root;
  };

  test("the core's focus opens it at the setting it points at, and closing it gives the focus back", async () => {
    for (const [target, page, more] of [["web_pair", "web", {}], ["codex_accounts", "harnesses", { harness: "codex" }], ["mods_enabled", "tools", { tab: 4 }], ["", "tools", {}]] as const) {
      update({ navigation: { focus_widget: "settings", focus_target: target } });
      await settle();
      expect(named("SettingsShell")[0].args[2]).toBe(page);
      expect(view).toMatchObject(more);
      last(view_root(), "on_close")(false, cx);
      await settle();
      expect(changes().at(-1)).toEqual({ type: "set_focus", widget: "" });
      closed();
    }
  });

  test("it stays while either still has it open, and nothing stays over the window when neither does", async () => {
    await open("harnesses");
    update({ navigation: { focus_widget: "settings", focus_target: "" } });
    setUi({ settings_open: false });
    expect(view.shell.is_open()).toBe(true);
    await press("instructions-global-edit");
    expect(view.dialog.is_open()).toBe(true);
    update({ navigation: { focus_widget: "" } });
    expect([view.shell, view.dialog, view.sure].map((overlay) => overlay.is_open())).toEqual([false, false, false]);
    closed();
  });

  test("what is read when it opens is drawn when it comes, though a listener of the store asked for it", async () => {
    view.page = "tools";
    setUi({ settings_open: true });
    expect(sent.map(({ type }) => type)).toEqual(["catalog_list", "adoption_list"]);
    [redrawn, notified] = [0, 0];
    await settle();
    expect(redrawn).toBeGreaterThan(0); // `cx.notify()` would draw nothing here
    expect(named("Switch", "skill-0-on")).toHaveLength(1);
  });

  test("it is open from the start when the store says so", async () => {
    await start({ ...CORE, ui: { settings_open: true } });
    expect(named("SettingsShell")).toHaveLength(1);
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

  test("the search takes Enter to the first page that has it; without one, Enter is Done", () => {
    const enter = () => last(named("FormModal", view.shell)[0], "on_submit")(cx);
    view.search.set_value("pairing");
    enter();
    expect([view.page, view.search.value()]).toEqual(["web", ""]);
    enter();
    expect(view.shell.is_open()).toBe(false);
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
    expect(view.selects.look.args[0]).toEqual(["standard", "deckhand", "ghostty", "warm", "study06"]);
  });

  test("the layout and the window's own files", async () => {
    await open("appearance");
    await press("kit-gallery-open");
    expect([now.ui.kit_gallery, view.shell.is_open()]).toEqual([true, false]);
    view.shell.open();
    // the core takes no path from ~, and says where the mods are, which are beside it
    await does("appearance", () => press("ui-folder-open"), { type: "atlas_overview" }, { type: "open_workspace", path: "/home/me/.local/share/deckhand/ui" });
    expect(view.shell.is_open()).toBe(false);
    view.shell.open();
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
      await press(`${harness}-account-add`);
      field("dir").set_value("~/.x"); // the core knows ~ only for Antigravity's
      expect([harness, named("Text", "Give the whole path, from /.").length]).toEqual([harness, harness === "agy" ? 0 : 1]);
      await fill({ dir: "/me/.x", label: "X" });
      expect(changes()).toEqual([{ ...use, account: `${harness}-work` }, { ...remove, account: `${harness}-work` }, add]);
      expect(ids()).not.toContain(`${harness}-account-0-remove`);
    }
  });

  test("safety: one level is the three dials together", async () => {
    await does("safety", () => choose("permission-level", "Free"), ...["mods", "atlas_memory", "atlas_skills"].map((area) => ({ type: "set_safety_dial", area, level: "free" })));
    // also to the level that is shown, when the three differ
    await does("safety", () => press("permission-level-all"), ...["mods", "atlas_memory", "atlas_skills"].map((area) => ({ type: "set_safety_dial", area, level: "balanced" })));
    await does("safety", () => choose("dial-mods-level", "Balanced"), { type: "set_safety_dial", area: "mods", level: "balanced" });
    await does("safety", () => choose("confirm-delete-mode", "Never ask"), { type: "set_confirm_policy", caller: "control", class: "delete", mode: "auto" });
    await does("safety", () => choose("close-shell-rule", "Always"), { type: "set_close_confirm", tab_kind: "shell", rule: "always" });
    await does("safety", () => select("retention", "0"), { type: "set_memory_fts_retention", days: 0 });
    await does("safety", () => save("max_cost", "2.5"), { type: "set_job_limits", max_cost: 2.5 });
    await does("safety", () => save("loop_calls", "1"));
    expect(toasts.at(-1)).toEqual(["Loop stop: Enter a whole number of 2 or more.", "danger"]);
    await does("safety", () => press("undo-last-go"), { type: "ledger_undo", change_id: 41 });
  });

  test("tools: the library's choice, a project's own, and back to the library's", async () => {
    await open("tools");
    await flip("skill-0-on", false);
    view.scope.set_value("1");
    await flip("skill-0-on", true);
    await press("skill-0-inherit");
    expect(changes().map(({ type, changes }) => [type, ...changes])).toEqual([["catalog_set_activations", "0/skill:review=off"], ["catalog_set_activations", "1/skill:review=on"], ["catalog_set_activations", "1/skill:review=inherit"]]);
    expect(last(named("Switch", "skill-1-on")[0], "disabled")).toBe(true); // locked
  });

  test("tools are only looked at where they cannot be managed", async () => {
    await start({ ...CORE, settings: { ...settings, can_manage_tools: false } });
    await open("tools");
    for (let tab = 0; tab < TABS.length; tab++) {
      view.set(cx, { tab });
      expect(named("Switch").filter((one) => !last(one, "disabled")).map((one) => one.args[0]).filter((id) => !id.startsWith("pi_ext_"))).toEqual([]);
      expect(ids().filter((id) => /-(add|edit|adopt-all|approve|off)$/.test(id) && !id.startsWith("mcp-"))).toEqual([]);
    }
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
    last(named("ConfirmModal")[0], "on_confirm")(cx);
    await settle();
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
    last(named("FormModal", view.shell)[0], "on_close")(false, cx);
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

test("whatever is pressed, on any page, is a command the core has, with its arguments", async () => {
  const types = new Set<string>();
  const check = () => {
    for (const { type, ...args } of sent) {
      types.add(type);
      const known = COMMANDS.get(type);
      expect([type, Boolean(known)]).toEqual([type, true]);
      expect([type, Object.keys(args).filter((arg) => !known!.has(arg)), [...known!].filter(([arg, needed]) => needed && args[arg] === undefined).map(([arg]) => arg)]).toEqual([type, [], []]);
      expect([type, "confirm" in args, "confirm_token" in args]).toEqual([type, false, false]); // the window's own to send
    }
    for (const id of ran) expect([id, ACTIONS.has(id)]).toEqual([id, true]);
    [sent, ran] = [[], []];
  };
  const given: Record<string, (one: Drawn) => any[]> = { on_click: () => [{}, cx], on_change: (one) => [one.component === "Select" ? "1" : true, cx], on_select: (one) => [one.component === "SettingsShell" ? "web" : 1, cx], on_save: () => ["5", cx], on_confirm: () => [cx], on_submit: () => [cx] };

  for (const scope of ["0", "1"]) {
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
          if (view.question) last(named("ConfirmModal")[0], "on_confirm")?.(cx);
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
    "catalog_set_activations", "catalog_set_policy", "skill_write", "skill_set_scope", "skill_graduate", "skill_trust_assets", "skill_verify", "skill_remove", "skill_purge", "skill_adopt", "skills_adopt_all", "adoption_restore", "adoption_purge", "prompt_create", "set_pi_extension",
    "subagent_profile_create", "subagent_profile_set", "subagent_profile_clone", "subagent_profile_archive", "subagent_profile_purge", "subagent_adopt", "subagents_adopt_all", "set_mods_enabled", "set_mods_paused", "mod_approve", "mod_disable", "mod_revert", "mod_reload", "mod_check", "restart_without_mods",
    "set_safety_dial", "set_confirm_policy", "set_close_confirm", "set_job_limits", "jobs_pause", "set_memory_fts_retention", "set_project_memory_link", "set_atlas_learns", "set_prompt_recall", "grant_create", "grant_narrow", "grant_pause", "grant_resume", "grant_revoke", "grant_undo_group", "ledger_undo", "copy_control_token",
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
