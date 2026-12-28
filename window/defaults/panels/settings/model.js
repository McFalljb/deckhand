// What Settings knows without drawing: its pages, where each setting is, what a search finds, and the names
// people read. The values are the core's (`Settings` and `SettingsView` of the protocol). What a setting is called and where
// it is stands here, once.

/** @param {import("../../lib/store.js").DeckhandState} state */
export const isOffline = ({ ui }) => (/** @type {{ state: string } | undefined} */ (ui?.core)?.state ?? "connected") !== "connected";

/** @typedef {import("../../lib/protocol.gen.js").SettingsView} SettingsView */
/** @typedef {import("../../lib/store.js").PanelViews} Views */

/**
 * The pages: id, label, icon, words that find it besides the settings on it, and the part of the list it is in.
 * One in no part is reached from another: it has a list of its own on its left.
 */
export const PAGES = [
  ["appearance", "Appearance", "palette", "theme look dark light font size colour", "Workspace"],
  ["layout", "Inspector & Layout", "panel-right", "sidebar columns width reset edit ui kit gallery panels problems", "Workspace"],
  ["sessions", "Sessions & Files", "folder", "folders chats config repair setup", "Workspace"],
  ["editor", "Editor", "pencil", "code file save autosave wrap indent tabs spaces editorconfig", "Workspace"],
  ["alerts", "Notifications, Keys & Updates", "bell", "bell sound macos dock keyboard version download", "Workspace"],
  ["harnesses", "Harnesses", "terminal", "agents pi claude code codex antigravity copilot accounts", "Agents"],
  ["instructions", "Instructions", "book-open", "agents.md claude.md rules prompt", "Agents"],
  ["library", "Tool Library", "wrench", "tools skills prompts subagents crew mcp servers plugins extensions assign projects chats on off default compare", "Agents"],
  ["tools", "Add and edit tools", "pencil", "skills mcp servers plugins extensions subagents crew mods setups import create", ""],
  ["project_tools", "Project Tools", "wrench", "this project's tools assign on off chats", ""],
  ["project", "Project Settings", "folder-open", "this project overrides environment", ""],
  ["atlas", "Atlas & Jobs", "bot", "memory schedule cost limits", "System"],
  ["safety", "Safety & Agent Access", "circle-user", "permission strict balanced free confirm grants undo", "System"],
  ["web", "Web & Machines", "globe", "browser phone pair ssh remote hub", "System"],
];
export const GROUPS = ["Workspace", "Agents", "System"];

/** The parts of the pages that have some, by the tab each is. Those of Harnesses are the harnesses, and "rules". */
export const TABS = {
  alerts: ["Notifications", "Keyboard shortcuts", "Updates"],
  tools: ["Skills & prompts", "MCP servers", "Extensions & plugins", "Subagents", "Mods", "Project setups"],
  atlas: ["Atlas", "Memory", "Jobs"],
  safety: ["Permissions", "Approvals", "Agent access", "Undo history"],
  web: ["Web access", "Machines"],
};

/** Where each setting is: its page, and `.` its tab. A link to a setting opens that. (One without `WORDS` is only linked to.) */
const PLACES = Object.fromEntries(
  Object.entries({
    appearance: "appearance look text_size term_text reduce_motion dim_panes",
    layout: "edit_ui",
    sessions: "keep_sessions tidy_projects main_folder subfolders chats_dir rescan refresh_shell_env reload_all_pi restart_all_claude setup",
    "alerts.0": "notify_grid bell_dock agent_notify",
    "alerts.1": "shortcuts",
    "alerts.2": "update_checks",
    "harnesses.pi": "pi_status pi_default_flags",
    "harnesses.claude": "claude_status claude_accounts claude_skip_permissions claude_usage_statusline claude_usage_background claude_default_flags",
    "harnesses.codex": "codex_status codex_accounts codex_full_access codex_default_flags",
    "harnesses.agy": "agy_status agy_accounts agy_default_flags",
    "harnesses.copilot": "copilot_status copilot_default_flags",
    "harnesses.rules": "overlays",
    "tools.0": "skills",
    "tools.1": "claude_mcp",
    "tools.2": "pi_ext_guardrails pi_ext_shell pi_ext_agents pi_ext_model_rules pi_ext_action_items claude_plugins codex_plugins",
    "tools.3": "crew stall_minutes subagent_hours",
    "tools.4": "mods_enabled mod_allow_hide_rows",
    project: "project_files",
    "atlas.0": "agent_name atlas_model",
    "atlas.1": "atlas_learns memory_fts_retention_days",
    "atlas.2": "jobs_paused job_limits pi_path jobs",
    "safety.0": "permission_level safety confirm_policy control_token",
    "safety.1": "confirm_close",
    "web.0": "web_access web_listen web_pair web_devices",
    "web.1": "remote_machines machines machine_add machines_reachable",
  }).flatMap(([place, ids]) => ids.split(" ").map((id) => [id, place])),
);

/** What each is called, what is said of it, and more words that find it. */
const WORDS = {
  appearance: ["Appearance", "System follows macOS", "light dark system mode"],
  look: ["Look", "The window, terminals and editor follow the look", "theme warm ghostty standard deckhand signature colour color"],
  text_size: ["Text size", "Sidebar, tabs, menus and panels", "font small medium default large chrome"],
  term_text: ["Terminal and editor text", "Also ⌘+, ⌘− and ⌘0", "font size zoom points pt bigger smaller actual"],
  reduce_motion: ["Reduce motion", "", "animation fade slide"],
  dim_panes: ["Dim inactive panes", "Split panes without the keyboard dim slightly", "split focus"],
  update_checks: ["Check for updates automatically", "About once a day", "update version release deckhand"],
  setup: ["Set up Deckhand…", "Coding agents, main folder, chats", "first run setup deckhand"],
  shortcuts: ["Keyboard shortcuts", "", "keys shortcuts deckhand"],
  control_token: ["Copy a control token", "For deckhand --ctl scripts", "token ctl script control deckhand"],
  keep_sessions: ["Keep sessions running when Deckhand quits", "The session holder keeps them; reopening Deckhand takes them back", "quit quitting holder keep update"],
  tidy_projects: ["Tidy project list", "Hide temp and missing folders, nest subfolders", "projects tidy hidden temp nest"],
  main_folder: ["Main folder…", "jobs/, memory/, atlas/ and chats/ live here", "home folder notes vault folders"],
  subfolders: ["Subfolders", "Each one default or yours", "jobs memory atlas chats folder custom reset folders"],
  chats_dir: ["Chats folder…", "", "chats folder directory folders"],
  permission_level: ["Permission level", "Strict, Balanced or Free, for all agents or for one kind of them", "safety permissions permission level policy preset strict balanced free custom autonomy atlas mods memory skills"],
  confirm_policy: ["Changes by scripts", "Which kinds of change deckhand --ctl asks you about", "safety confirm policy script ctl ask allow deny delete restart library write"],
  confirm_close: ["Close tab confirmation", "When closing a running tab asks first, per tab kind", "safety close confirm tab pi shell claude editor auto always never"],
  rescan: ["Rescan sessions", "Look for projects and sessions again", "refresh stale"],
  refresh_shell_env: ["Refresh shell environment", "Your login shell's PATH and variables, for new tabs", "env path login shell stale"],
  reload_all_pi: ["Reload all pi tabs", "pi reads its settings again", "reload pi stale"],
  restart_all_claude: ["Restart all Claude tabs", "Each resumes its conversation", "restart claude stale"],
  notify_grid: ["Notify me about", "Bell, macOS notification and sound for each kind", "bell macos notification sound needs you waiting finished errors jobs tink alert"],
  bell_dock: ["Badge the Dock icon", "Sessions that need you, on every machine", "dock badge count"],
  agent_notify: ["Atlas's notifications", "macOS notifications from Atlas while Deckhand is in the background", "agent notifications"],
  pi_status: ["pi", "Its version, Deckhand's integration and the recommended packages", "install update version recommended packages pi-subagents rpiv-todo checklist"],
  pi_ext_guardrails: ["Guardrails", "Ask/block rules, secret redaction · pi tabs, not jobs · Next start", "extension redact secrets rules block ask"],
  pi_ext_shell: ["Background shells", "Deckhand's shell extension: background shells, monitors, timers · Next start", "extension shell monitor timer bash_bg"],
  pi_ext_agents: ["Bundled subagents", "worker, reviewer, researcher and simplifier subagents with workflow skills and prompts · Next start", "extension subagents worker reviewer researcher simplifier delegate review simplify research"],
  pi_ext_model_rules: ["GPT model rules", "Short GPT-specific rules when a pi tab runs an OpenAI GPT model · Next start", "extension model rules gpt openai"],
  pi_ext_action_items: ["Action items", "Non-blocking questions and choices the agent leaves for you in the right sidebar (action_item tool) · Next start", "extension action items questions choices sidebar"],
  pi_default_flags: ["Default flags…", "Before a session's own flags, in the pi sessions you start", "flags default model provider thinking command line arguments"],
  claude_status: ["Claude Code", "Its version and Deckhand's plugin", "claude install update version plugin checklist"],
  claude_accounts: ["Add Claude account…", "Another Claude Code config folder (CLAUDE_CONFIG_DIR)", "accounts config folder default rename remove scan"],
  claude_plugins: ["Plugins", "enabledPlugins in settings.json. Turn one on or off with /plugin in Claude Code; running tabs then offer Restart", "plugins marketplace enabledPlugins extensions"],
  claude_mcp: ["MCP servers (user)", "Names and transports only. Add or remove them with `claude mcp`", "mcp servers tools user scope"],
  claude_skip_permissions: ["Skip permissions in new tabs", "Claude acts without asking. Tabs you start only, never an agent's.", "claude dangerously flags default permissions"],
  claude_usage_statusline: ["Show Claude usage (wraps your status line)", "Plan limits in the USAGE section from each tab's status line; yours still shows · Next start", "usage limits quota status line statusline 5h weekly rate"],
  claude_usage_background: ["Check Claude usage in the background (starts claude briefly)", "While the USAGE section shows and no tab gave newer numbers; never a prompt", "usage limits quota background get_usage headless"],
  claude_default_flags: ["Default flags…", "Before a tab's own flags, in the tabs you start", "claude flags default model permission mode mcp config command line arguments"],
  codex_status: ["Codex", "Its version", "codex openai install update version checklist"],
  codex_accounts: ["Add Codex account…", "Another Codex home (CODEX_HOME); sign in on Codex's screen in its first tab", "accounts codex home default rename remove login sign in"],
  codex_plugins: ["Plugins", "Installed in plugins/cache, by folder name. Install or remove them in Codex", "codex plugins marketplace extensions"],
  codex_full_access: ["Full access in new Codex tabs", "Codex acts without asking, outside its sandbox. Tabs you start only, never an agent's.", "codex dangerously bypass approvals sandbox flags default permissions"],
  codex_default_flags: ["Default flags…", "Before a tab's own flags, in the tabs you start", "codex flags default model sandbox approval search profile command line arguments"],
  agy_status: ["Antigravity", "Its version and Install agy…", "antigravity agy install update version checklist"],
  agy_accounts: ["Add Antigravity account…", "An agy profile folder (its --gemini-dir), used in place; sign in from a pi tab with /antigravity login", "antigravity agy gemini google accounts profile default rename remove scan oauth enterprise gcp"],
  agy_default_flags: ["Default flags…", "Before a tab's own flags, in the tabs you start", "antigravity agy flags default model command line arguments"],
  copilot_status: ["Copilot", "Its version and Deckhand's plugin", "copilot github install update version plugin checklist"],
  copilot_default_flags: ["Default flags…", "Before a tab's own flags, in the tabs you start", "copilot flags default model effort agent sandbox command line arguments"],
  agent_name: ["Atlas name…", "Display name used in tabs, questions and notifications", "agent name rename atlas identity"],
  atlas_model: ["Atlas's model…", "pi's model selector in Atlas's terminal", "agent model provider chat"],
  atlas_learns: ["Agent memory", "Let agents read and write shared memory and skills across sessions", "agent memory skills"],
  memory_fts_retention_days: ["Transcript search retention", "How many days of transcripts stay in the FTS5 index (30d, 90d, 365d, or Unlimited)", "memory fts retention days transcript history index"],
  jobs_paused: ["Pause all jobs", "Kill switch: stop scheduled jobs from starting new runs (running ones finish)", "jobs pause resume kill switch schedule"],
  pi_path: ["pi binary path for jobs…", "Custom pi executable for scheduled job runs (empty = pi on PATH)", "pi path binary executable jobs schedule"],
  job_limits: ["Global job limits", "Cost, timeout, turns, daily/weekly/monthly spend, concurrency and loop/stall/fail stops", "jobs limits cost timeout turns spend day week month concurrency loop stall fail"],
  jobs: ["Show jobs", "Atlas's scheduled jobs, their runs and limits", "jobs schedule limits pause cost"],
  crew: ["Subagents", "The roles an agent can hand work to", "crew delegate worker agents"],
  stall_minutes: ["When an agent stands still", "Minutes without anything happening in it before you are told. 1 to 1440.", "crew subagents stall threshold minutes silent"],
  subagent_hours: ["How long a subagent may be at work", "Hours, unless its own profile says otherwise. 1 to 168.", "crew subagents limit time hours timeout"],
  mods_enabled: ["Mods enabled", "Run approved extensions in Deckhand's sandboxed mod host", "mods extensions enabled"],
  mod_allow_hide_rows: ["Mods may hide rows", "Allow approved mods to hide non-urgent sidebar and file rows", "mods hide rows sidebar files"],
  remote_machines: ["Machines over SSH", "Off: no link to any machine; your list is kept", "machines remote ssh links"],
  machines: ["Your machines", "Connect, log in, update, rename or remove", "machine remote ssh connect log in login update install rename remove"],
  machine_add: ["Add a machine…", "user@host or a name from ~/.ssh/config", "machine new ssh remote host via jump"],
  web_access: ["Web access", "Browsers you pair see and drive this machine's sessions, over plain HTTP. Asks first.", "web browser phone http remote access pair"],
  web_listen: ["Listen address…", "Plain HTTP: use it over Tailscale, a VPN or an HTTPS proxy", "web browser address port listen tailscale http"],
  web_pair: ["Pair a browser…", "A one-time code to type in the browser", "web browser phone pair code"],
  web_devices: ["Paired browsers", "Revoke one to sign it out", "web browser paired revoke devices"],
  machines_reachable: ["Allow other machines to connect to this Mac", "A machine you allow acts as you here. Asks first.", "machines reachable hub inbound connect"],
};

/**
 * The setting that shows each of what `setting.set` changes, and each field of the core's view. One that the schema gains,
 * loses or renames fails the typecheck here.
 * @type {{ set: Record<import("../../lib/protocol.gen.js").SettingName, string>, view: Record<Exclude<keyof SettingsView, "settings">, string> }}
 */
export const SHOWN = {
  set: {
    theme: "look", appearance: "appearance", text_size: "text_size", terminal_text_size: "term_text", reduce_motion: "reduce_motion", dim_panes: "dim_panes",
    keep_sessions: "keep_sessions", tidy_projects: "tidy_projects", atlas_notifications: "agent_notify", notifications: "notify_grid", close_confirm: "confirm_close", stall_minutes: "stall_minutes", subagent_hours: "subagent_hours",
  },
  view: {
    ui_look: "look", policy: "permission_level", accounts: "claude_accounts", choices: "claude_default_flags", choices_problem: "claude_default_flags", folders: "subfolders", extensions: "pi_ext_shell", usage_sources: "claude_usage_statusline",
    web: "web_access", reachable: "machines_reachable", machines_on: "remote_machines", remote_panels: "machines", memory_on: "atlas_learns", memory_days: "memory_fts_retention_days", memory_links: "memory-links",
    plugins_on: "mods_enabled", plugins_paused: "mods-paused", plugins_hide_rows: "mod_allow_hide_rows", setup: "setup", setup_done: "setup", job_pi: "pi_path",
  },
};

/** The words of a setting: nothing for one there is none of. @returns {{ label?: string, hint?: string }} */
export const described = (id) => (WORDS[id] ? { label: WORDS[id][0], hint: WORDS[id][1] } : {});

/** @typedef {import("../../lib/protocol.gen.js").Setting} Setting */
/**
 * What `setting.set` has a setting at now. `undefined`: nothing was read yet, or this core doesn't have it.
 */
export const valueOf = /** @type {<N extends Setting["name"]>(view: SettingsView | undefined, name: N) => Extract<Setting, { name: N }>["value"] | undefined} */ (
  (view, name) => view?.settings.find((one) => one.name === name)?.value
);

/**
 * Why there is nothing to show, in words: "" when there is something. Empty isn't unknown.
 * @param {unknown} view what it is a part of, `undefined` before that was read
 * @param {unknown} value
 * @param {string} [problem] why it couldn't be read
 */
export function lacking(view, value, problem = "") {
  if (view === undefined || view === null) return "Not read yet";
  if (problem) return "Could not be read";
  if (value === undefined) return "Not available yet";
  return Array.isArray(value) && value.length === 0 ? "None" : "";
}

/** Whether a command was done. @param {import("../../lib/store.js").Ended} ended */
export const went = ({ end }) => end === "ok" || end === "done";

const NOT_RUN = {
  offline: "Deckhand is not connected, so nothing was done.",
  link_lost: "The connection was lost before it was done.",
  changed: "It changed meanwhile, so nothing was done. Look again.",
  too_large: "That is too large to send.",
  not_allowed: "That cannot be done from here.",
};

/** Why it wasn't, for the user to read: "" when they said no themselves. @param {import("../../lib/store.js").Ended} ended */
export function whyNot(ended) {
  if (ended.end === "refused") return ended.refusal.code === "declined" ? "" : ended.refusal.message;
  if (ended.end === "not_run") return NOT_RUN[ended.why];
  return ended.end === "unknown" ? "It may have been done or not: look before you do it again." : "";
}

/** Where a widget or a setting is: `{ page, tab }`, `tab` a number, or a harness's id; `undefined` for neither. */
export function placeFor(target) {
  const [page, tab] = (PLACES[target] ?? (PAGES.some(([id]) => id === target) ? target : "")).split(".");
  return page ? { page, tab: tab === undefined || page === "harnesses" ? tab : Number(tab) } : undefined;
}

/** What is on a page and not in the registry: the id of its row, its place, its name, and more words for it. */
export const MORE = [
  ["inspector", "layout", "Show or hide the Inspector", "right panel sidebar"],
  ["inspector-width", "layout", "Inspector width", "right panel size"],
  ["inspector-reset", "layout", "Reset Inspector", "right panel default"],
  ["layout-reset", "layout", "Reset layout", "columns default"],
  ["kit-gallery", "layout", "Kit Gallery", "components"],
  ["ui-reset", "layout", "Back to the shipped layout and keys", "emergency reset shortcut recover"],
  ["panel-problems", "layout", "Panel problems", "error reload customization"],
  ["perf", "layout", "Frontend performance", "telemetry speed slow frame render panel command"],
  ["file-pi-settings", "sessions", "Edit pi's settings.json", "configuration global"],
  ["file-pi-models", "sessions", "Edit pi's models.json", "configuration global provider"],
  ["file-pi-agents", "sessions", "Edit pi's AGENTS.md", "configuration global instructions"],
  ["file-claude-settings", "sessions", "Edit Claude Code's settings.json", "configuration global"],
  ["file-claude-md", "sessions", "Edit Claude Code's CLAUDE.md", "configuration global instructions"],
  ["autosave", "editor", "Autosave", "save by itself automatically pause leave focus delay"],
  ["trim_spaces", "editor", "Trim spaces at line ends", "save trailing whitespace"],
  ["final_newline", "editor", "End the file with a new line", "save final newline eof"],
  ["wrap_code", "editor", "Wrap long lines in code", "soft word wrap"],
  ["wrap_markdown", "editor", "Wrap long lines in Markdown", "soft word wrap"],
  ["line_numbers", "editor", "Line numbers", "gutter"],
  ["indent_guides", "editor", "Indent guides", "vertical lines"],
  ["hard_tabs", "editor", "Indent with", "tabs spaces indentation"],
  ["tab_size", "editor", "Tab size", "width indentation spaces"],
  ["sound-finished", "alerts.0", "Notification sound", "bell tink audio"],
  ["os-all", "alerts.0", "macOS notifications", "notification center quiet"],
  ["update-now", "alerts.2", "Check for updates", "version signature signed"],
  ...["pi", "claude", "codex", "agy", "copilot"].flatMap((id) => [
    [`${id}-model`, `harnesses.${id}`, `Default model for ${{ pi: "pi", claude: "Claude Code", codex: "Codex", agy: "Antigravity", copilot: "Copilot" }[id]}`, "thinking reasoning effort global"],
    [`${id}-projects`, `harnesses.${id}`, `Projects that use ${{ pi: "pi", claude: "Claude Code", codex: "Codex", agy: "Antigravity", copilot: "Copilot" }[id]} differently`, "per project override default account"],
  ]),
  ["instructions-global", "instructions", "Shared instructions", "AGENTS.md every agent rules"],
  ["instructions-own", "instructions", "Instructions of one harness", "inherit append replace override"],
  ["instructions-project", "instructions", "The project's AGENTS.md and CLAUDE.md", "create edit"],
  ["instructions-order", "instructions", "What an agent reads, in order", "effective preview plan undo last write adopt native"],
  ["tools-policy", "library", "Only what Deckhand assigns", "managed isolation policy"],
  ["skill-new", "tools.0", "Write a skill", "new create"],
  ["prompt-new", "tools.0", "Write a prompt", "new create command"],
  ["profile-new", "tools.3", "New subagent", "create crew profile"],
  ["mods-paused", "tools.4", "Pause every mod", "stop"],
  ["setup-new", "tools.5", "Save a project's setup", "template live pinned"],
  ["project-start", "project", "New session in this project", "start launch"],
  ["project-harness-pi", "project", "This project's harnesses", "account model thinking launch options override"],
  ["project-memory", "project", "Linked memory projects", "share recall"],
  ["project-tools", "project", "This project's tools", "count set here"],
  ["atlas-prompt", "atlas.0", "Edit Atlas's prompt", "ATLAS.md agent_prompt"],
  ["memory-links", "atlas.1", "Linked memory projects", "share recall"],
  ["jobs-show", "atlas.2", "Show jobs", "schedules runs costs"],
  ["policy-reach", "safety.0", "How far agents reach", "session project linked mac machines scope"],
  ["policy-control", "safety.0", "What agents may handle", "control own work workspace deckhand"],
  ["policy-areas", "safety.0", "Areas and changes agents are allowed", "deny ask allow files git browser memory library jobs services skills mods delete capability"],
  ["policy-projects", "safety.0", "Projects with permissions of their own", "per project override follow default"],
  ["approval-new", "safety.1", "Standing approvals", "merge push without asking instruction"],
  ["grant-new", "safety.2", "Give an agent access", "grant permission"],
  ["undo-last", "safety.3", "Undo the last change", "revert history"],
];

/** The page's name, and its part's: `Harnesses › Codex`. */
export function placeName(place) {
  const { page, tab } = placeFor(place) ?? { page: place.split(".")[0], tab: place.split(".")[1] };
  const name = PAGES.find(([id]) => id === page)?.[1] ?? "";
  const part = page === "harnesses" ? (tab === "rules" ? "Setup rules" : tab && harnessName(tab)) : TABS[page]?.[tab];
  return part ? `${name} › ${part}` : name;
}

/** Everything a search looks through: `{ id, place, label, hint, words }`. The pages and their parts have no `id`. */
export function index() {
  const settings = Object.entries(WORDS).map(([id, [label, hint, words]]) => ({ id, place: PLACES[id], label, hint, words }));
  const more = MORE.map(([id, place, label, words]) => ({ id, place, label, hint: "", words }));
  const pages = PAGES.map(([id, label, , words]) => ({ id: "", place: id, label, hint: "", words }));
  const tabs = [...Object.entries(TABS).flatMap(([page, names]) => names.map((label, i) => ({ id: "", place: `${page}.${i}`, label, hint: "", words: "" }))), ...[...Object.keys(HARNESSES), "rules"].map((id) => ({ id: "", place: `harnesses.${id}`, label: id === "rules" ? "Setup rules" : harnessName(id), hint: "", words: "" }))];
  return [...pages, ...tabs, ...settings, ...more];
}

/** Whether the letters of `query` are in `label`, in their order: how a label is found when nothing has the words. */
function loosely(query, label) {
  let at = 0;
  const letters = [...query].filter((letter) => letter.trim());
  for (const letter of label.toLowerCase()) if (letter === letters[at]) at += 1;
  return at === letters.length;
}

export const FOUND_MAX = 40;

/** What of `all` a query finds, the best first: each of its words has to be in it. */
export function search(all, query) {
  const text = query.trim().toLowerCase();
  if (!text) return [];
  const words = text.split(/\s+/);
  const score = ({ label, hint, words: more, place }) => {
    const [name, about] = [label.toLowerCase(), `${label} ${hint} ${more} ${placeName(place)}`.toLowerCase()];
    if (!words.every((word) => about.includes(word))) return 0;
    if (name === text) return 5;
    if (name.startsWith(text)) return 4;
    return name.includes(text) ? 3 : words.every((word) => name.includes(word)) ? 2 : 1;
  };
  const found = all.map((one) => ({ one, score: score(one) })).filter(({ score }) => score > 0);
  if (found.length === 0) return all.filter(({ label }) => loosely(text, label)).slice(0, FOUND_MAX);
  return found.toSorted((a, b) => b.score - a.score).map(({ one }) => one).slice(0, FOUND_MAX);
}

/** The harnesses, as the core names them: name, icon, thinking levels, and whether it has accounts. */
export const HARNESSES = {
  pi: { name: "pi", icon: "pi", accounts: false, levels: ["off", "minimal", "low", "medium", "high", "xhigh"] },
  claude: { name: "Claude Code", icon: "claude", accounts: true, levels: ["low", "medium", "high", "max"] },
  codex: { name: "Codex", icon: "codex", accounts: true, levels: ["minimal", "low", "medium", "high", "xhigh"] },
  agy: { name: "Antigravity", icon: "antigravity", accounts: true, levels: ["low", "medium", "high"] },
  copilot: { name: "Copilot", icon: "copilot", accounts: false, levels: ["low", "medium", "high", "xhigh"] },
};

export const harnessName = (id) => HARNESSES[id]?.name ?? id;
/** Antigravity goes by the name of its program here, and by its own in the core. @param {string} id */
export const coreId = (id) => (id === "agy" ? "antigravity" : id);

/** How the user signs in to each, which only they can do. */
export const SIGN_IN = {
  pi: "Sign in with /login in a pi tab.",
  claude: "Sign in with /login in a Claude Code tab.",
  codex: "Sign in on Codex's own screen, in its first tab.",
  agy: "Sign in from a pi tab with /antigravity login.",
  copilot: "Copilot signs in itself, in its first tab.",
};

/** Of a job: what it is called, the least it can be, and whether it may have a fraction. */
export const LIMITS = {
  max_cost: ["Cost per run", "Dollars", 0, true],
  timeout: ["Timeout", "Seconds", 0, false],
  max_turns: ["Turns", "Per run", 0, false],
  day: ["Daily spend", "Dollars", 0, true],
  week: ["Weekly spend", "Dollars", 0, true],
  month: ["Monthly spend", "Dollars", 0, true],
  concurrency: ["At once", "Runs", 0, false],
  loop_calls: ["Loop stop", "Same call this many times", 2, false],
  stall: ["Stall stop", "Seconds without output", 1, false],
  fail_pause: ["Failure stop", "Failed runs before a job pauses", 1, false],
};

/** Which part of the core's limits each of them is. @type {Record<string, keyof import("../../lib/protocol.gen.js").JobSetLimits>} */
export const LIMIT = { max_cost: "run_usd", timeout: "run_seconds", max_turns: "run_turns", day: "day_usd", week: "week_usd", month: "month_usd", concurrency: "at_once", loop_calls: "same_call", stall: "silent_seconds", fail_pause: "failures" };

/** The number a limit is set to, or why it cannot be: `[number, ""]` or `[null, reason]`. */
export function readLimit(id, text) {
  const [, , least, fraction] = LIMITS[id];
  const number = text.trim() === "" ? NaN : Number(text);
  if (!Number.isFinite(number) || number < least || (!fraction && !Number.isInteger(number))) return [null, `Enter ${fraction ? "an amount" : "a whole number"} of ${least} or more.`];
  if (!fraction && number > (id === "timeout" || id === "stall" ? 2 ** 40 : 2 ** 30)) return [null, "This limit is too high."];
  return [number, ""];
}

/** The terminal's text one step smaller or bigger: 9 to 28 points, and 0 for the look's own. */
export const stepText = (pt, by) => (by < 0 ? (pt <= 9 ? 0 : Math.min(pt - 1, 28)) : pt < 9 ? 9 : Math.min(pt + 1, 28));

/** `needs_login` as `Needs login`. */
export const titled = (name) => (name ? (name[0].toUpperCase() + name.slice(1)).replaceAll("_", " ") : "");

export { plural } from "../../lib/words.js";

/** Unix seconds as a day and a time here; "never" for 0. */
export const when = (seconds) => (seconds ? new Date(seconds * 1000).toLocaleString() : "never");

/** Facts on one line, without the empty ones. */
export const facts = (...parts) => parts.filter(Boolean).join(" · ");

/** The widgets that are Settings, and the keyboard shortcuts, which are in it here; and what those that are a part of it point at. */
const WIDGETS = { settings: "", shortcuts: "shortcuts", settings_tools: "library", settings_crew: "crew", settings_mods: "mods_enabled", settings_instructions: "instructions" };

/** The machines have a window of their own (`modals/machines.js`), though the focus on them is on a part of Settings. */
const onMachines = (focus) => /^settings:(machines|machine_add)$/.test(focus);

/** What this window's focus is on: the widget, and `:` what it points at there. @param {{ views: Views }} s */
export const focusOf = ({ views }) => views.navigation?.focus ?? "";
const widgetOf = (s) => focusOf(s).split(":")[0];

export const focused = (s) => Object.hasOwn(WIDGETS, widgetOf(s)) && !onMachines(focusOf(s));
export const isOpen = (s) => s.ui?.settings_open === true || focused(s);

/** The page or setting the focus points at; "" for none. */
export const targetOf = (s) => (focused(s) ? WIDGETS[widgetOf(s)] || focusOf(s).split(":")[1] || "" : "");

/**
 * What Settings shows of the core's. `offline`: these are the last ones, and nothing can be sent. (Before the window has
 * said how its link is, there are no views either.)
 * @param {import("../../lib/store.js").DeckhandState} s
 */
export const viewsOf = (s) => {
  const { settings, status, jobs, atlas, navigation, desk, tools, projects, start, usage, workspaces, plugins, library, actions, docs } = s.views;
  return { offline: isOffline(s), settings, status, jobs, atlas, navigation, desk, tools, projects, start, usage, workspaces, plugins, library, actions, docs };
};

/** Whether nothing may be changed now: there is no link, or a change is under way and what is shown may be from before it. @param {{ views: { offline?: boolean }, sending: number }} v */
export const held = (v) => v.views.offline === true || v.sending > 0;

/** Whether this may be sent now: nothing is held, and the core takes it from this window. @param {{ views: { offline?: boolean, actions?: Views["actions"] }, sending: number }} v @param {string} type */
export const able = (v, type) => !held(v) && v.views.actions?.can.includes(type) === true;

/** Why nothing can be changed, in words; "" when it can. @param {{ views: Partial<ReturnType<typeof viewsOf>> }} v @param {import("../../lib/protocol.gen.js").CommandName} type */
export function barred({ views: { offline, actions } }, type, what = "Tools") {
  if (offline) return "Deckhand is not connected: this is how it was last.";
  if (!actions) return "Not read yet: nothing can be changed before that.";
  return actions.can.includes(type) ? "" : `${what} can be changed only at the Mac that Deckhand runs on.`;
}

/** The project of the session on screen; without one, the one that is chosen. @param {{ views: Views }} s */
export const projectOnScreen = ({ views: { desk, sessions } }) => (desk?.session ? sessions?.[desk.session]?.project : desk?.project);

/** What Settings goes by to open, close and keep its controls: compared at each change of the store. */
export const placeOf = (s) => ({
  asked: s.ui?.settings_open === true,
  focused: focused(s),
  /** A page the window asked for itself (`show_tools`): the core knows none of its own for it. */
  turned: s.ui?.settings_page ?? "",
  widget: onMachines(focusOf(s)) ? "machines" : widgetOf(s),
  target: targetOf(s),
  tab: s.views.desk?.left_tab,
  home: s.views.desk?.atlas_open === true,
  palette: s.ui?.palette_open === true,
  views: viewsOf(s),
});

/**
 * Whether the window went elsewhere between two places: nothing has Settings open, or the core's focus, its
 * left column, Atlas or the palette moved on. While the core is `asked` for its focus, it may still say it has none.
 */
export function elsewhere(was, now, asked) {
  if (!now.asked && !now.focused) return true;
  const moved = !now.focused && now.widget !== was.widget && (now.widget !== "" || (was.focused && !asked));
  return moved || Boolean(was.tab && now.tab && now.tab !== was.tab) || (now.home && !was.home) || (now.palette && !was.palette);
}

/** What the harness itself calls how much it thinks. */
export const effortOf = (harness) => ({ codex: "Reasoning effort", agy: "Effort", copilot: "Effort" })[harness] ?? "Thinking";

/** Four themes there are, with what `themes/*.json` says of each. */
export const LOOKS = [
  ["deckhand", "Deckhand Signature", "Slate ink with warm brass and crisp teal, layered like a chart table."],
  ["standard", "Standard", "Neutral graphite and slate with a sharp blue accent."],
  ["ghostty", "Ghostty", "Terminal-native obsidian and paper with vivid ANSI accents."],
  ["warm", "Warm", "Espresso and paper stone with terracotta and amber, tuned for low glare."],
];
