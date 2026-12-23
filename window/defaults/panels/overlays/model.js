// What the overlays offer, worked out from the core's views: no elements and no commands.

/** What an item does besides the window's own actions: a change of `ui`. */
export const OPENS = {
  open_file: { quick_open: true },
  open_folder: { folder_open: true },
  new_menu: { new_menu_open: true },
  new_session: { new_menu_open: true },
  show_files: { ide_open: true, ide_tab: "explorer" },
  ide_changes: { ide_open: true, ide_tab: "changes" },
  search_project: { ide_open: true, ide_tab: "search" },
  ide_close: { ide_open: false },
  dry_dock: { dry_dock_open: true },
  machines: { machines_open: true },
  handoff: { handoff_open: true },
  message_agent: { message_open: true, message_to: {} },
  kit_gallery: { kit_gallery: true },
};

/** The palette by section: an action or a key of `OPENS`, its words, more words, its shortcut in `keys.json`. */
export const COMMANDS = {
  Navigation: [
    ["next_needing_you", "Next needing you", "The next session that waits for you", "alt-cmd-a"],
    ["prev_needing_you", "Previous needing you", "", "alt-shift-cmd-a"],
    ["next_session", "Next session", "", "alt-cmd-down"],
    ["prev_session", "Previous session", "", "alt-cmd-up"],
    ["deck_view", "Toggle Deck view", "Every open session at once", "shift-cmd-\\"],
    ["toggle_agent", "Toggle Atlas", "", "cmd-j"],
    ["show_projects", "Projects", "Every folder your agents worked in", ""],
    ["show_chats", "Chats", "Agents outside of your projects", ""],
    ["show_fleet", "Fleet", "Every open session, and what needs you", ""],
    ["show_jobs", "Show jobs", "", ""],
    ["show_mods", "Show mods", "", ""],
    ["usage_page", "Usage", "Plan limits, tokens and cost", ""],
    ["dry_dock", "Open Dry Docks", "Work across several projects", ""],
    ["machines", "Open Machines", "Other computers you work on from here", ""],
    ["machine_add", "Add a machine…", "user@host, or a name from ~/.ssh/config", ""],
  ],
  Sessions: [
    ["new_menu", "New session…", "Pick a project and a harness", "cmd-n"],
    ["restart_session", "Restart session", "", ""],
    ["close_session", "Close session", "", ""],
    ["handoff", "Hand off session…", "Go on in another session", ""],
    ["message_agent", "Message an agent…", "Write to it without opening its tab", ""],
    ["mark_unread", "Mark as unread", "", "shift-cmd-u"],
    ["mark_all_read", "Mark all sessions as read", "", "alt-shift-cmd-u"],
  ],
  Tabs: [
    ["new_shell_tab", "New shell tab", "In the session on screen", "cmd-t"],
    ["new_claude_tab", "New Claude tab", "In the session on screen", "alt-cmd-t"],
    ["new_codex_tab", "New Codex tab", "In the session on screen", ""],
    ["new_copilot_tab", "New Copilot tab", "In the session on screen", ""],
    ["new_browser_tab", "New browser tab", "In the session on screen", ""],
    ["close_tab", "Close tab", "", "cmd-w"],
    ["next_tab", "Next tab", "", "shift-cmd-]"],
    ["prev_tab", "Previous tab", "", "shift-cmd-["],
    ["recent_tab", "Last used tab", "Hold ⌃ to go further back", "ctrl-tab"],
  ],
  "IDE and files": [
    ["open_file", "Open file…", "By its name, with a line of it; or a session or a project", "cmd-p"],
    ["goto_symbol", "Go to symbol…", "In the file on screen", "shift-cmd-o"],
    ["go_back", "Go back", "To where you were in the files", "ctrl--"],
    ["go_forward", "Go forward", "", "ctrl-shift--"],
    ["open_folder", "Open in IDE…", "A project, or any folder of this Mac", "cmd-o"],
    ["show_files", "Show files", "The project's file tree", "shift-cmd-e"],
    ["search_project", "Search in project…", "Text in the project's files", "shift-cmd-f"],
    ["search_next", "Next search result", "", "f4"],
    ["search_prev", "Previous search result", "", "shift-f4"],
    ["replace_project", "Replace in project…", "", "shift-cmd-h"],
    ["undo_replace", "Undo replace in project", "Puts back what the last one replaced", ""],
    ["files_reveal_active", "Reveal active file in Files", "", ""],
    ["files_collapse_all", "Collapse all folders", "", ""],
    ["files_refresh", "Refresh files", "", ""],
    ["files_toggle_ignored", "Show or hide ignored files", "", ""],
    ["save_file", "Save", "", "cmd-s"],
    ["save_all", "Save all", "", "alt-cmd-s"],
    ["recovered_files", "Show recovered files", "Unsaved text from before Deckhand stopped", ""],
    ["goto_line", "Go to line…", "", "cmd-l"],
    ["ide_close", "Close the IDE", "", ""],
  ],
  // of the file on screen; the keys are the editor's own, with the caret in it
  Editor: [
    ["find_in_file", "Find in file", "", "cmd-f"],
    ["find_replace", "Find and replace…", "", "alt-cmd-f"],
    ["find_next", "Find next", "", "cmd-g"],
    ["find_prev", "Find previous", "", "shift-cmd-g"],
    ["select_next_occurrence", "Select next occurrence", "", "cmd-d"],
    ["select_all_occurrences", "Select all occurrences", "", "shift-cmd-l"],
    ["add_cursor_above", "Add cursor above", "", "alt-cmd-up"],
    ["add_cursor_below", "Add cursor below", "", "alt-cmd-down"],
    ["toggle_wrap", "Toggle soft wrap", "Long lines go on in the next row", "alt-z"],
    ["toggle_whitespace", "Show or hide whitespace", "Spaces and tabs as marks", ""],
    ["toggle_comment", "Toggle comment", "", "cmd-/"],
    ["toggle_block_comment", "Toggle block comment", "", "alt-cmd-/"],
    ["move_line_up", "Move line up", "", "alt-up"],
    ["move_line_down", "Move line down", "", "alt-down"],
    ["duplicate_line_up", "Duplicate line up", "", "alt-shift-up"],
    ["duplicate_line_down", "Duplicate line down", "", "alt-shift-down"],
    ["delete_line", "Delete line", "", "shift-cmd-k"],
    ["join_lines", "Join lines", "The next line goes on in this one", "ctrl-j"],
    ["indent_lines", "Indent", "", "cmd-]"],
    ["outdent_lines", "Outdent", "", "cmd-["],
    ["expand_selection", "Expand selection", "To the word, the brackets, the statement round it", "ctrl-shift-cmd-right"],
    ["shrink_selection", "Shrink selection", "", "ctrl-shift-cmd-left"],
    ["goto_bracket", "Go to matching bracket", "", "shift-cmd-\\"],
    ["fold", "Fold", "", "alt-cmd-["],
    ["unfold", "Unfold", "", "alt-cmd-]"],
    ["fold_all", "Fold all", "", ""],
    ["unfold_all", "Unfold all", "", ""],
  ],
  "Git and changes": [
    ["ide_changes", "Review changes", "Stage, revert and commit", ""],
    ["changes_open", "Open the Changes tab", "", ""],
    ["git_branches", "Switch branch…", "Or make a new one, or go to another checkout", ""],
    ["git_sync", "Fetch, pull or push…", "", ""],
    ["git_history", "Show history", "The commits of the branch", ""],
    ["file_history", "Show the history of this file", "", ""],
    ["toggle_blame", "Blame the line at the cursor", "Who wrote it, when and why", ""],
    ["toggle_blame_all", "Blame every line", "", ""],
    ["show_commit", "Show the commit of this line", "", ""],
    ["diff_head", "Diff with HEAD", "The file on screen", ""],
    ["next_change", "Next change", "In the editor or the diff on screen", "alt-f5"],
    ["prev_change", "Previous change", "", "alt-shift-f5"],
    ["revert_change", "Revert change", "The one at the cursor", ""],
    ["stage_change", "Stage or unstage change", "The one at the cursor", ""],
  ],
  Layout: [
    ["toggle_left", "Toggle left column", "", "cmd-b"],
    ["toggle_right", "Toggle right panels", "", "alt-cmd-b"],
    ["split_right", "Split pane right", "", "cmd-d"],
    ["split_down", "Split pane down", "", "shift-cmd-d"],
    ["zoom_pane", "Zoom pane", "", "shift-cmd-enter"],
    ["equalize_panes", "Even out panes", "", ""],
    ["close_pane", "Close pane", "Its tabs stay", "shift-cmd-w"],
  ],
  Themes: [
    ["look_deckhand", "Look: Deckhand Signature", "", ""],
    ["look_standard", "Look: Standard", "", ""],
    ["look_ghostty", "Look: Ghostty", "", ""],
    ["look_warm", "Look: Warm", "", ""],
    ["appearance_system", "Appearance: System", "", ""],
    ["appearance_light", "Appearance: Light", "", ""],
    ["appearance_dark", "Appearance: Dark", "", ""],
    ["text_bigger", "Bigger text", "", "cmd-+"],
    ["text_smaller", "Smaller text", "", "cmd--"],
  ],
  Settings: [
    ["settings", "Settings…", "", "cmd-,"],
    ["shortcuts", "Keyboard shortcuts", "", "cmd-/"],
    ["reduce_motion", "Reduce motion", "On or off", ""],
    ["dim_panes", "Dim inactive panes", "On or off", ""],
    ["check_updates", "Check for updates…", "", ""],
    ["user_guide", "Deckhand user guide", "", ""],
  ],
  Developer: [
    ["kit_gallery", "Kit gallery", "Every component a panel can use", ""],
    ["rescan", "Rescan sessions", "", ""],
    ["restart_without_mods", "Restart without mods", "", ""],
    ["use_previous_core", "Use previous core", "The background core from before the last update", ""],
    ["restart_session_holder", "Restart session holder", "As you built it; every session keeps running", ""],
    ["take_back", "Take back the view", "", ""],
  ],
};

/** What is in the palette only while it can be done. */
const ONLY_WHEN = {
  restart_session_holder: (ui) => ui.holder_restart === true,
  take_back: (ui) => ui.core?.state === "viewed_elsewhere",
};

const item = (id, label, section, detail = "", shortcut = "") => ({ id, label, section, ...(detail && { detail }), ...(shortcut && { shortcut }) });

const NAMES = { pi: "pi", claude: "Claude Code", codex: "Codex", copilot: "Copilot", agy: "Antigravity" };

export const projectsOf = (workspaces) => (workspaces.items ?? []).filter((one) => one.machine === 0 && !one.missing && !one.hidden);
const nameOf = (project) => project?.display || project?.name || project?.label || "";

/** The open sessions, the last shown first; not Atlas's own. */
export function sessionItems({ sessions, workspaces }) {
  const names = new Map((workspaces.items ?? []).map((project) => [project.id, nameOf(project)]));
  return (sessions.open ?? [])
    .filter((one) => !one.home && one.id !== sessions.current)
    .toSorted((a, b) => (b.shown_at ?? 0) - (a.shown_at ?? 0))
    .map((one) => item(`session:${one.id}`, one.title || "Untitled session", "Open sessions", [names.get(one.project), NAMES[one.harness ?? one.agent]].filter(Boolean).join(" · ")));
}

/** Everything the palette runs. */
export const paletteItems = (state) => [
  ...Object.entries(COMMANDS).flatMap(([section, rows]) => rows.filter(([id]) => ONLY_WHEN[id]?.(state.ui) ?? true).map(([id, label, detail, shortcut]) => item(id, label, section, detail, shortcut))),
  ...sessionItems(state),
];

const projectItems = ({ workspaces }) => projectsOf(workspaces).map((one) => item(`project:${one.id}`, nameOf(one), "Projects", one.cwd));

/** What ⌘P lists for `text`: the files that were found, best first, then sessions and projects. For nothing typed, the files the user was in last come first. */
export function foundItems(state, text, files, why = "") {
  const others = [...sessionItems(state), ...projectItems(state)];
  const row = ({ path, name, folder, at, recent }) => ({ ...item(`file:${path}`, name, recent ? "Recent files" : "Files", folder), ...(text && { at: at.flat() }) });
  if (why) return [{ ...item("none", why, "Files"), ...(text && { at: [] }), disabled: true }, ...others];
  if (text) return [...files.map(row), ...others];
  return [...files.filter((one) => one.recent).map(row), ...others, ...files.filter((one) => !one.recent).map(row)];
}

/** For `:120` alone: the line in the file on screen, whose tab this is. */
export function lineItems(tab, { line, col }) {
  return [{ ...item("line:", `Go to line ${line}${col ? `, column ${col}` : ""}`, "Line", tab ? tab.title : "No file is on screen"), at: [], disabled: !tab }];
}

/** The symbols of the file on screen, in its order. */
export const symbolItems = (symbols) => symbols.map(({ name, kind, line, detail }, i) => item(`symbol:${i}`, name, "Symbols", [kind, detail, `line ${line}`].filter(Boolean).join(" · ")));

/** What "Open in IDE…" opens: the projects, the folders opened lately, and any other. */
export function folderItems({ workspaces }) {
  const projects = projectsOf(workspaces).filter((one) => one.cwd);
  const known = new Set(projects.map((one) => one.cwd));
  return [
    ...projects.map((one) => item(`browse:${one.cwd}`, nameOf(one), "Projects", one.cwd)),
    ...(workspaces.recent_folders ?? []).filter((one) => one.path && !one.missing && !known.has(one.path)).map((one) => item(`folder:${one.path}`, one.label, "Recent folders", one.path)),
    { ...item(BROWSE, "Browse…", "Another folder", "Choose it in the Mac's own window"), always: true },
  ];
}

/** The row that opens the Mac's own chooser. */
export const BROWSE = "browse";

/** What choosing a session or a project asks the core for; `null`: it is an action's or `OPENS`'. */
export function jump(id) {
  const [, kind, target] = /^(session|project):(.*)$/s.exec(id) ?? [];
  if (kind === "session") return { type: "focus_session", session: Number(target) };
  if (kind === "project") return { type: "select_project", project_id: Number(target) };
  return null;
}

/** What is typed to go to a file: its words, a line and a column, `main.rs:120:5`; `:120` is a line alone. */
export function findPlan(typed) {
  const [, text, line, col] = /^(.*?)(?::(\d{1,9})(?::(\d{1,9}))?)?:?$/s.exec(typed.trim());
  return { text: text.trim(), line: Number(line ?? 0), col: Number(col ?? 0) };
}

/** What the core's focus, moved by a shortcut or a menu, opens here. */
export function opensFor(widget, target = "") {
  if (widget === "palette") return { "": "palette_open", open_file: "quick_open" }[target] ?? "";
  if (widget === "picker" && target === "open_folder") return "folder_open";
  if (widget === "picker" && ["", "new", "choose", "new_session", "new_chat", "add_project"].includes(target)) return "new_menu_open";
  return "";
}

// ---- a new session ----

/** What a session can start with: its id, its name, its icon. @type {[string, string, string][]} */
export const HARNESSES = [
  ["pi", "pi", "pi"],
  ["claude", "Claude Code", "claude"],
  ["codex", "Codex", "codex"],
  ["agy", "Antigravity", "antigravity"],
  ["copilot", "Copilot", "copilot"],
  ["shell", "Shell", "terminal"],
  ["browser", "Browser", "browser"],
];

/** Those that open a tab in a session there is already: the core starts no session of its own for them. */
export const isTab = (harness) => harness === "shell" || harness === "browser";

/** Whether it can be given a title and a prompt: Deckhand types nothing into Antigravity (`AGY_NO_TYPING` in `src/core/agy.odin`). */
export const canTell = (harness) => !isTab(harness) && harness !== "agy";

/** Whether a harness is on this Mac, as a pill says it. @returns {["success" | "warning" | "danger" | "info", string]} */
export function installed(harness) {
  if (!harness || harness.pending) return ["info", "Checking"];
  if (!harness.installed) return ["danger", "Missing"];
  if (harness.state === "too_old") return ["warning", "Update needed"];
  return ["success", harness.version ? `Installed ${harness.version}` : "Installed"];
}

/** An agent's icon: `agy` is Antigravity to the user. */
export const iconOf = (id) => (id === "agy" ? "antigravity" : HARNESSES.some(([own]) => own === id) ? id : "terminal");

/** How each agent is installed by hand (`src/core/harness_manifest.odin`). Google's agy the core installs itself. */
const INSTALL = {
  pi: "curl --proto '=https' --proto-redir '=https' -fsSL https://pi.dev/install.sh | sh",
  claude: "curl --proto '=https' --proto-redir '=https' -fsSL https://claude.ai/install.sh | bash",
  codex: "npm install -g @openai/codex@latest",
  copilot: "brew install --cask copilot-cli",
};
const SIGN_IN = { pi: "Sign in with /login in a pi tab.", claude: "Sign in with /login in a Claude Code tab.", codex: "Sign in on its own screen, in its first tab.", agy: "Sign in from a pi tab with /antigravity login." };

/**
 * What an agent still needs, and what does it: a command to copy, or the core's own install. Nothing for one
 * that is ready or still looked for. One that is too old is updated the way it was installed, where the core says
 * how (`update_command`, `update_note`): another way makes a second copy. A released core may say neither.
 * @returns {{ text: string, command?: string, installs?: boolean } | null}
 */
export function needOf({ id, installed: here, pending, state, signed_out, update_command: command, update_note: note }) {
  if (pending) return null;
  if (!here) return id === "agy" ? { text: "Downloaded from Google and checked. You are asked first.", installs: true } : { text: "Run this in a terminal.", command: INSTALL[id] };
  if (state === "too_old") return id === "agy" ? { text: "This version is too old for Deckhand.", installs: true } : { text: `This version is too old for Deckhand.${note ? ` ${note}.` : ""}`, command: command ?? (note ? undefined : INSTALL[id]) };
  return signed_out ? { text: SIGN_IN[id] ?? "Sign in in its first tab." } : null;
}

/** The one a new session starts with unless another is picked: the last one, or the first that is there. */
export function defaultHarness({ harnesses, last_harness }) {
  const there = (harnesses ?? []).filter((one) => one.installed).map((one) => one.id);
  if (there.includes(last_harness) && HARNESSES.some(([id]) => id === last_harness)) return last_harness;
  return HARNESSES.find(([id]) => there.includes(id))?.[0] ?? "pi";
}

/** The project's session a shell or a browser opens in: the last shown. */
export const hostSession = ({ sessions }, project) =>
  (sessions.open ?? []).filter((one) => one.project === project && !one.home && !one.missing).toSorted((a, b) => (b.shown_at ?? 0) - (a.shown_at ?? 0))[0]?.id;

/** The command that starts it; `null` while it cannot. */
export function launch(state, project, harness, address) {
  if (!project) return null;
  if (isTab(harness)) {
    const session = hostSession(state, project);
    if (!session) return null;
    return harness === "shell" ? { type: "new_shell_tab", session } : { type: "browser_open", session, url: address };
  }
  const found = (state.settings.harnesses ?? []).find((one) => one.id === harness);
  if (found && !found.installed) return null;
  if (harness === "pi") return { type: "new_chat", project_id: project };
  return { type: "new_claude_session", project_id: project, ...(harness !== "claude" && { harness }) };
}

/**
 * Whether the core can name a started session by now. pi has to be up. Another agent's conversation has
 * to be in the core's history, which its hooks bring it to together with its id; Copilot's id is there
 * before that, so `transcript`, which only one in the history has, says it.
 */
export const canName = (harness, session) => (harness === "pi" ? session.pi_rename === true : Boolean(session.pi_session_id) && (harness !== "copilot" || session.transcript !== undefined));
