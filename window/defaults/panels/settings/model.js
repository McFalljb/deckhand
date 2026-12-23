// What Settings knows without drawing: its pages, where each setting is, what a search finds, and the names
// people read.
// `src/core/settings_registry.odin` owns the settings; the ids here are its own.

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
  safety: ["Permissions", "Confirmations", "Agent access", "Undo history"],
  web: ["Web access", "Machines"],
};

/** Where each setting of the core's registry is: its page, and `.` its tab. A link to a setting opens that. */
const PLACES = Object.fromEntries(
  Object.entries({
    appearance: "appearance look text_size term_text reduce_motion dim_panes",
    layout: "edit_ui",
    sessions: "keep_sessions separate_core tidy_projects main_folder subfolders chats_dir rescan refresh_shell_env reload_all_pi restart_all_claude setup",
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
    "tools.2": "pi_ext_guardrails pi_ext_shell pi_ext_agents pi_ext_model_rules pi_ext_memory pi_ext_action_items claude_plugins codex_plugins",
    "tools.3": "crew",
    "tools.4": "mods_enabled mod_allow_hide_rows",
    project: "project_files",
    "atlas.0": "agent_name atlas_model",
    "atlas.1": "atlas_learns prompt_recall_enabled memory_fts_retention_days",
    "atlas.2": "jobs_paused job_limits pi_path jobs",
    "safety.0": "permission_level safety control_token",
    "safety.1": "confirm_policy confirm_close",
    "web.0": "web_access web_listen web_pair web_devices",
    "web.1": "remote_machines machines machine_add machines_reachable",
  }).flatMap(([place, ids]) => ids.split(" ").map((id) => [id, place])),
);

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
  ["dial-mods", "safety.0", "Mods safety dial", "strict balanced free"],
  ["dial-atlas_memory", "safety.0", "Memory safety dial", "strict balanced free"],
  ["dial-atlas_skills", "safety.0", "Skills safety dial", "strict balanced free"],
  ["grant-new", "safety.2", "Give an agent access", "grant permission"],
  ["undo-last", "safety.3", "Undo the last change", "revert history"],
];

/** Settings the core still names and moves back by itself: there is nothing to choose, so none is found or drawn. */
export const RETIRED = ["separate_core"];

/** The page's name, and its part's: `Harnesses › Codex`. */
export function placeName(place) {
  const { page, tab } = placeFor(place) ?? { page: place.split(".")[0], tab: place.split(".")[1] };
  const name = PAGES.find(([id]) => id === page)?.[1] ?? "";
  const part = page === "harnesses" ? (tab === "rules" ? "Setup rules" : tab && harnessName(tab)) : TABS[page]?.[tab];
  return part ? `${name} › ${part}` : name;
}

/** Everything a search looks through: `{ id, place, label, hint, words }`. The pages and their parts have no `id`. */
export function index(items = []) {
  const settings = items.filter(({ id }) => PLACES[id] && !RETIRED.includes(id)).map(({ id, label, hint, keywords }) => ({ id, place: PLACES[id], label, hint: hint ?? "", words: keywords ?? "" }));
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

/** How to install each harness by hand (`src/core/harness_manifest.odin`), and what comes after. */
export const INSTALL = {
  pi: ["curl --proto '=https' --proto-redir '=https' -fsSL https://pi.dev/install.sh | sh", "Sign in with /login in a pi tab."],
  claude: ["curl --proto '=https' --proto-redir '=https' -fsSL https://claude.ai/install.sh | bash", "Sign in with /login in a Claude Code tab."],
  codex: ["npm install -g @openai/codex@latest", "Sign in on Codex's own screen, in its first tab."],
  agy: ["", "Sign in from a pi tab with /antigravity login."],
  copilot: ["brew install --cask copilot-cli", "Copilot signs in itself, in its first tab."],
};

/**
 * A harness's state as a pill: its tone and words.
 * @returns {["neutral" | "success" | "warning" | "danger" | "info", string]}
 */
export function harnessState(h) {
  if (h.pending) return ["info", "Checking…"];
  if (h.state === "error" || h.state === "not_loaded") return ["danger", "Not loaded"];
  if (h.state === "missing" || h.installed === false) return ["neutral", "Not installed"];
  if (h.state === "too_old" || h.update_available) return ["warning", "Update needed"];
  if (h.signed_out) return ["warning", "Signed out"];
  if (h.state === "unchecked") return ["neutral", "Not checked"];
  return ["success", "Installed"];
}

export const CALLERS = { control: "Atlas", script: "Scripts", panel: "Project tabs" };
export const CLASSES = {
  library_write: "Library writes",
  settings_write: "Settings and links",
  fs_write: "Files outside the project",
  session_restart: "Session restarts",
  delete: "Deletes",
  tab_close: "Close tabs",
  app_quit: "Quit Deckhand",
  open_link: "Open links",
  panel_action: "Panel actions",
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

export const plural = (count, one, many = `${one}s`) => `${count} ${count === 1 ? one : many}`;

/** Unix seconds as a day and a time here; "never" for 0. */
export const when = (seconds) => (seconds ? new Date(seconds * 1000).toLocaleString() : "never");

/** Facts on one line, without the empty ones. */
export const facts = (...parts) => parts.filter(Boolean).join(" · ");

/** The widgets that are Settings to the core (`settings_focus` in `src/core/commands.odin`), and the keyboard shortcuts, which are in it here; and what those that are a part of it point at. */
const WIDGETS = { settings: "", shortcuts: "shortcuts", settings_tools: "library", settings_crew: "crew", settings_mods: "mods_enabled", settings_instructions: "instructions" };

/** The machines have a window of their own (`modals/machines.js`), though the core's focus on them is on a part of Settings. */
const onMachines = ({ navigation: at }) => /^settings:(machines|machine_add)$/.test([at?.focus_widget, at?.focus_target].filter(Boolean).join(":"));

export const focused = (s) => Object.hasOwn(WIDGETS, s.navigation?.focus_widget ?? "") && !onMachines(s);
export const isOpen = (s) => s.ui?.settings_open === true || focused(s);

/** The page or setting the core's focus points at; "" for none. */
export const targetOf = (s) => (focused(s) ? WIDGETS[s.navigation.focus_widget] || s.navigation.focus_target || "" : "");

/** What Settings goes by to open, close and keep its controls: compared at each change of the store. */
export const placeOf = (s) => ({
  asked: s.ui?.settings_open === true,
  focused: focused(s),
  /** A page the window asked for itself (`show_tools`): the core knows none of its own for it. */
  turned: s.ui?.settings_page ?? "",
  widget: onMachines(s) ? "machines" : (s.navigation?.focus_widget ?? ""),
  target: targetOf(s),
  tab: s.navigation?.left_tab,
  home: s.navigation?.home_open === true,
  palette: s.ui?.palette_open === true,
  settings: s.settings,
  status: s.status,
  projects: s.workspaces?.items,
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

/** Why a harness's field has the value it has (`Ui_Cp_Harness_Project` in `src/core/ui_control_plane.odin`). */
export const SOURCE = { project: "This project", global: "Global default", last_used: "Last used", harness: "Harness" };

/** What the harness itself calls how much it thinks. */
export const effortOf = (harness) => ({ codex: "Reasoning effort", agy: "Effort", copilot: "Effort" })[harness] ?? "Thinking";

/**
 * The model or the thinking every project starts with. The core shows it only where a project follows it;
 * `null` when each has its own, so that nothing can be said of it.
 */
export function globalChoice(h, field) {
  const rows = h?.projects ?? [];
  const follows = rows.find((project) => project[`${field}_source`] === "global");
  if (follows) return follows[field] ?? "";
  return rows.some((project) => project[`${field}_source`] !== "project") ? "" : null;
}

/** The name a project goes by. */
export const nameOf = (project) => project?.label || project?.display || project?.name || "";

/** Four themes there are, with what `themes/*.json` says of each; what was saved under a name from before is one of them (`window/crates/deckhand-kit/src/theme.rs`). */
export const LOOKS = [
  ["deckhand", "Deckhand Signature", "Slate ink with warm brass and crisp teal, layered like a chart table."],
  ["standard", "Standard", "Neutral graphite and slate with a sharp blue accent."],
  ["ghostty", "Ghostty", "Terminal-native obsidian and paper with vivid ANSI accents."],
  ["warm", "Warm", "Espresso and paper stone with terracotta and amber, tuned for low glare."],
];
const FORMER = { graphite: "standard", study06: "deckhand" };
export const lookNow = (theme = "") => FORMER[theme] ?? theme;
