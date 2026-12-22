// What Settings knows without drawing: its pages, where each setting is, and the names people read.
// `src/core/settings_registry.odin` owns the settings; the ids here are its own.

/** The pages: id, label, icon, and words that find it besides the settings on it. */
export const PAGES = [
  ["appearance", "Appearance & Layout", "palette", "theme look dark light font size inspector sidebar layout edit ui gallery reset folders sessions"],
  ["harnesses", "Harnesses & Agent Setup", "bot", "pi claude code codex antigravity copilot accounts sign in install version flags model thinking instructions overlays"],
  ["tools", "Tools, MCP, Skills & Subagents", "settings-2", "tool library mcp servers skills plugins extensions subagents crew profiles prompts mods"],
  ["safety", "Safety, Confirmations & Limits", "circle-check", "permission strict balanced free confirm close tabs job limits cost retention memory undo agent access grants"],
  ["web", "Web, Machines & Pairing", "globe", "browser phone pair code device revoke listen address ssh remote machine hub"],
  ["alerts", "Notifications, Keys & Updates", "bell", "bell sound macos dock keyboard keys shortcuts update version download restart"],
];

/** The page of each setting of the core's registry: a link to a setting opens that page. */
export const PAGE_OF = Object.fromEntries(
  Object.entries({
    appearance:
      "appearance look text_size term_text reduce_motion dim_panes keep_sessions separate_core tidy_projects main_folder subfolders chats_dir rescan refresh_shell_env reload_all_pi restart_all_claude setup edit_ui project_files",
    harnesses:
      "pi_status pi_default_flags claude_status claude_accounts claude_skip_permissions claude_usage_statusline claude_usage_background claude_default_flags codex_status codex_accounts codex_full_access codex_default_flags agy_status agy_accounts agy_default_flags copilot_status copilot_default_flags agent_name atlas_model pi_path overlays",
    tools:
      "pi_ext_guardrails pi_ext_shell pi_ext_agents pi_ext_model_rules pi_ext_memory pi_ext_action_items claude_plugins claude_mcp codex_plugins mods_enabled mod_allow_hide_rows skills crew",
    safety: "permission_level confirm_policy confirm_close control_token atlas_learns prompt_recall_enabled memory_fts_retention_days jobs_paused job_limits jobs safety",
    web: "remote_machines machines machine_add web_access web_listen web_pair web_devices machines_reachable",
    alerts: "notify_grid bell_dock agent_notify shortcuts update_checks",
  }).flatMap(([page, ids]) => ids.split(" ").map((id) => [id, page])),
);

/** The tab of the tools a setting is on. */
export const tabOf = (id) => (id.startsWith("pi_ext_") ? 2 : ({ claude_mcp: 1, claude_plugins: 2, codex_plugins: 2, crew: 3, mods_enabled: 4, mod_allow_hide_rows: 4 }[id] ?? 0));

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

/** @type {Record<string, "neutral" | "success" | "warning" | "danger" | "info">} */
export const MACHINE_TONE = { online: "success", connecting: "info", offline: "neutral", needs_login: "warning", needs_update: "warning", not_installed: "warning", taken: "warning", refused: "danger", unsupported: "danger" };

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

/** The page of a widget the core has its focus on (`settings:claude_accounts` has the target `claude_accounts`). */
export const pageOf = (target) => PAGE_OF[target] ?? (PAGES.some(([id]) => id === target) ? target : undefined);

/** The widgets that are Settings to the core (`settings_focus` in `src/core/commands.odin`), and the keyboard shortcuts, which are in it here; and what those that are a part of it point at. */
const WIDGETS = { settings: "", shortcuts: "shortcuts", settings_tools: "tools", settings_crew: "crew", settings_mods: "mods_enabled", settings_instructions: "harnesses" };

export const focused = (s) => Object.hasOwn(WIDGETS, s.navigation?.focus_widget ?? "");
export const isOpen = (s) => s.ui?.settings_open === true || focused(s);

/** The page or setting the core's focus points at; "" for none. */
export const targetOf = (s) => (focused(s) ? WIDGETS[s.navigation.focus_widget] || s.navigation.focus_target || "" : "");

/** What Settings goes by to open, close and keep its controls: compared at each change of the store. */
export const placeOf = (s) => ({
  asked: s.ui?.settings_open === true,
  focused: focused(s),
  widget: s.navigation?.focus_widget ?? "",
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

/** Whether a page is found by what is typed, as the list of them does it (`filter_settings` of deckhand-kit): the label loosely, its words as they are. */
export function finds(query, label, words) {
  const letters = [...query.toLowerCase()].filter((letter) => letter.trim());
  let at = 0;
  for (const letter of label.toLowerCase()) if (letter === letters[at]) at += 1;
  return at === letters.length || words.toLowerCase().includes(query.trim().toLowerCase());
}
