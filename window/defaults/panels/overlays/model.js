// What the overlays offer, worked out from the core's views: no elements and no commands.

/** What an item does besides the window's own actions: a change of `ui`. */
export const OPENS = {
  open_file: { quick_open: true },
  open_folder: { folder_open: true },
  new_menu: { new_menu_open: true },
  show_files: { ide_open: true, ide_tab: "explorer" },
  ide_changes: { ide_open: true, ide_tab: "changes" },
  search_project: { ide_open: true, ide_tab: "search" },
  ide_close: { ide_open: false },
  handoff: { handoff_open: true },
  message_agent: { message_open: true, message_to: {} },
  answer_action_item: { answer_open: true },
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
    ["recent_session", "Recent session", "The last one you looked at", "alt-cmd-`"],
    ["least_recent_session", "Least recent session", "", "alt-shift-cmd-`"],
    ["session_1", "Go to open session 1", "", "alt-cmd-1"],
    ["session_2", "Go to open session 2", "", "alt-cmd-2"],
    ["session_3", "Go to open session 3", "", "alt-cmd-3"],
    ["session_4", "Go to open session 4", "", "alt-cmd-4"],
    ["session_5", "Go to open session 5", "", "alt-cmd-5"],
    ["session_6", "Go to open session 6", "", "alt-cmd-6"],
    ["attention_view", "Toggle Attention view", "Sessions by what needs you, or all", "alt-cmd-."],
    ["show_sessions", "Sessions and projects", "", ""],
    ["filter", "Filter projects and sessions", "", "alt-shift-cmd-f"],
    ["clear_filter", "Clear filter", "", ""],
    ["quick_running", "Filter: running", "", ""],
    ["quick_waiting", "Filter: waiting for you", "", ""],
    ["quick_pinned", "Filter: pinned", "", ""],
    ["show_hidden", "Show hidden projects and sessions", "", ""],
    ["toggle_agent", "Toggle Atlas", "", "cmd-j"],
    ["ask_agent", "Ask Atlas…", "", ""],
    ["atlas_tab_chat", "Atlas: Chat", "", ""],
    ["atlas_tab_inbox", "Atlas: Inbox", "", ""],
    ["atlas_tab_memory", "Atlas: Memory", "", ""],
    ["atlas_tab_history_safety", "Atlas: Activity & Audit", "", ""],
    ["atlas_tab_skills_rules", "Atlas: Instructions & Skills", "", ""],
    ["atlas_tab_mods", "Atlas: Mods", "", ""],
    ["atlas_tab_jobs", "Atlas: Jobs", "Every project's", ""],
    ["agent_model", "Atlas's model…", "", ""],
    ["agent_prompt", "Atlas: edit prompt", "ATLAS.md", ""],
    ["show_projects", "Projects", "Every folder your agents worked in", ""],
    ["show_chats", "Chats", "Agents outside of your projects", ""],
    ["show_fleet", "Fleet", "Every open session, and what needs you", ""],
    ["show_jobs", "Show jobs", "", ""],
    ["job_new", "New job", "", ""],
    ["jobs_pause_all", "Pause all jobs", "", ""],
    ["jobs_resume_all", "Resume all jobs", "", ""],
    ["jobs_stop_all", "Stop all running jobs", "", ""],
    ["show_mods", "Show mods", "", ""],
    ["usage_page", "Usage", "Plan limits, tokens and cost", ""],
    ["refresh_usage", "Refresh usage", "", ""],
    ["notifications", "Notifications", "", ""],
    ["notifications_read", "Notifications: mark all read", "", ""],
    ["notifications_clear", "Notifications: clear", "", ""],
    ["new_dry_dock", "New Dry Dock…", "Work across several projects", ""],
    ["machines_settings", "Machines settings…", "Other computers you work on from here", ""],
    ["machine_add", "Add a machine…", "user@host, or a name from ~/.ssh/config", ""],
  ],
  Sessions: [
    ["new_menu", "New…", "Pick a project and a harness", "cmd-n"],
    ["new_chat", "New chat", "Outside your projects", ""],
    ["new_session", "New session", "On the project that is selected", "shift-cmd-n"],
    ["add_project", "Add project…", "", ""],
    ["restart_session", "Restart session", "", ""],
    ["close_session", "Close session", "", ""],
    ["handoff", "Hand off session…", "Go on in another session", ""],
    ["message_agent", "Message an agent…", "Write to it without opening its tab", ""],
    ["answer_action_item", "Answer open action item", "The first question of the session on screen", ""],
    ["claude_held_send", "Claude: send the waiting message now", "", ""],
    ["claude_held_drop", "Claude: drop the waiting messages", "", ""],
    ["mark_unread", "Mark as unread", "", "shift-cmd-u"],
    ["mark_all_read", "Mark all sessions as read", "", "alt-shift-cmd-u"],
    ["pin_session", "Pin session", "", ""],
    ["unpin_session", "Unpin session", "", ""],
    ["hide_session", "Hide session", "", ""],
    ["pin_project", "Pin project", "The one that is selected", ""],
    ["unpin_project", "Unpin project", "", ""],
    ["hide_project", "Hide project", "", ""],
    ["sort_sessions", "Sort sessions (next order)", "", ""],
    ["sort_projects", "Sort projects (next order)", "", ""],
    ["sort_chats", "Sort chats (next order)", "", ""],
    ["reload_all_pi", "Reload all pi tabs", "Busy ones once they are idle", ""],
    ["restart_updated_pi", "Restart pi tabs on the new pi", "", ""],
    ["restart_changed_claude", "Restart Claude tabs for changed settings", "", ""],
    ["restart_updated_claude", "Restart Claude tabs on the new Claude Code", "", ""],
    ["restart_all_claude", "Restart all Claude tabs", "", ""],
  ],
  Tabs: [
    ["new_shell_tab", "New shell tab", "In the session on screen", "cmd-t"],
    ["new_claude_tab", "New Claude tab", "In the session on screen", "alt-cmd-t"],
    ["new_codex_tab", "New Codex tab", "In the session on screen", ""],
    ["new_agy_tab", "New Antigravity tab", "In the session on screen", ""],
    ["new_copilot_tab", "New Copilot tab", "In the session on screen", ""],
    ["new_browser_tab", "New browser tab", "In the session on screen", ""],
    ["close_tab", "Close tab", "", "cmd-w"],
    ["next_tab", "Next tab", "", "shift-cmd-]"],
    ["prev_tab", "Previous tab", "", "shift-cmd-["],
    ["recent_tab", "Last used tab", "Hold ⌃ to go further back", "ctrl-tab"],
    ["reopen_closed_tab", "Reopen closed tab", "", "shift-cmd-t"],
    ["term_find", "Find in terminal", "", ""],
    ["term_prev_prompt", "Previous prompt", "In the terminal on screen", "shift-cmd-up"],
    ["term_next_prompt", "Next prompt", "", "shift-cmd-down"],
    ["browser_back", "Browser: back", "", ""],
    ["browser_forward", "Browser: forward", "", ""],
    ["browser_reload", "Browser: reload page", "", ""],
    ["browser_find", "Browser: find in page", "", ""],
    ["browser_zoom_in", "Browser: zoom in", "", ""],
    ["browser_zoom_out", "Browser: zoom out", "", ""],
    ["browser_zoom_reset", "Browser: actual size", "", ""],
    ["browser_devtools", "Browser: DevTools", "", ""],
    ["browser_external", "Browser: open in default browser", "", ""],
    ["browser_agent_takeover", "Browser: take over from the agent", "", ""],
    ["browser_agent_handback", "Browser: hand back to the agent", "", ""],
    ["browser_agent_stop", "Browser: stop the agent", "", ""],
    ["app_inspect", "Inspect app boxes", "", ""],
  ],
  "IDE and files": [
    ["open_file", "Open file…", "By its name, with a line of it; or a session or a project", "cmd-p"],
    ["goto_symbol", "Go to symbol…", "In the file on screen", "shift-cmd-o"],
    ["go_back", "Go back", "To where you were in the files", "ctrl--"],
    ["go_forward", "Go forward", "", "ctrl-shift--"],
    ["open_folder", "Open in IDE…", "A project, or any folder of this Mac", "cmd-o"],
    ["show_files", "Files", "The project's file tree", "shift-cmd-e"],
    ["search_project", "Search in project…", "Text in the project's files", "shift-cmd-f"],
    ["search_next", "Next search result", "", "f4"],
    ["search_prev", "Previous search result", "", "shift-f4"],
    ["replace_project", "Replace in project…", "", "shift-cmd-h"],
    ["undo_replace", "Undo replace in project", "Puts back what the last one replaced", ""],
    ["files_reveal_active", "Reveal active file in Files", "", ""],
    ["files_collapse_all", "Collapse all folders", "", ""],
    ["files_refresh", "Refresh files", "", ""],
    ["files_toggle_ignored", "Hide ignored files", "On or off", ""],
    ["reveal_file", "Reveal in Finder", "The file on screen, or the project's folder", ""],
    ["markdown_preview", "Markdown preview", "Or back to its source", "shift-cmd-v"],
    ["markdown_edit", "Open in editor", "The Markdown on screen", ""],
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
    ["changes_open", "Show changes", "In a tab of the session", ""],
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
    ["revert_change", "Revert change at cursor", "", ""],
    ["stage_change", "Stage or unstage change at cursor", "", ""],
  ],
  Layout: [
    ["toggle_left", "Toggle left column", "", "cmd-b"],
    ["toggle_right", "Toggle right panels", "", "alt-cmd-b"],
    ["split_right", "Split pane right", "", "cmd-d"],
    ["split_down", "Split pane down", "", "shift-cmd-d"],
    ["zoom_pane", "Zoom pane", "", "shift-cmd-enter"],
    ["equalize_panes", "Even out panes", "", ""],
    ["close_pane", "Close pane (its tabs stay)", "", "shift-cmd-w"],
    ["focus_pane_left", "Focus pane left", "", "ctrl-cmd-left"],
    ["focus_pane_right", "Focus pane right", "", "ctrl-cmd-right"],
    ["focus_pane_up", "Focus pane up", "", "ctrl-cmd-up"],
    ["focus_pane_down", "Focus pane down", "", "ctrl-cmd-down"],
    ["move_tab_left", "Move tab to the pane left", "", "ctrl-shift-cmd-left"],
    ["move_tab_right", "Move tab to the pane right", "", "ctrl-shift-cmd-right"],
    ["move_tab_up", "Move tab to the pane above", "", "ctrl-shift-cmd-up"],
    ["move_tab_down", "Move tab to the pane below", "", "ctrl-shift-cmd-down"],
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
    ["text_reset", "Actual text size", "", "cmd-0"],
    ["text_small", "Text size: Small", "Of the window around the text", ""],
    ["text_medium", "Text size: Medium", "Of the window around the text", ""],
    ["text_default", "Text size: Default", "Of the window around the text", ""],
    ["text_large", "Text size: Large", "Of the window around the text", ""],
  ],
  Settings: [
    ["settings", "Settings…", "", "cmd-,"],
    ["setup", "Set up Deckhand…", "", ""],
    ["show_project_settings", "Project settings", "", ""],
    ["show_tools", "Project tools", "", ""],
    ["show_tool_library", "Tool library", "Every tool, and where each is on", ""],
    ["shortcuts", "Keyboard shortcuts", "", "cmd-/"],
    ["reduce_motion", "Reduce motion", "On or off", ""],
    ["dim_panes", "Dim inactive panes", "On or off", ""],
    ["home_dir", "Main folder…", "", ""],
    ["chats_dir", "Chats folder…", "", ""],
    ["chats_dir_default", "Chats folder: back to the default", "", ""],
    ["chat_instructions", "Edit chat instructions", "The Chats folder's AGENTS.md", ""],
    ["claude_account_add", "Add Claude account…", "", ""],
    ["codex_account_add", "Add Codex account…", "", ""],
    ["claude_default_flags", "Default Claude Code flags…", "", ""],
    ["codex_default_flags", "Default Codex flags…", "", ""],
    ["agy_default_flags", "Default Antigravity flags…", "", ""],
    ["copilot_default_flags", "Default Copilot flags…", "", ""],
    ["pi_default_flags", "Default pi flags…", "", ""],
    ["claude_skip_permissions", "Skip permissions in new tabs", "On or off", ""],
    ["codex_full_access", "Full access in new Codex tabs", "On or off", ""],
    ["claude_usage_statusline", "Show Claude usage (wraps your status line)", "On or off", ""],
    ["claude_usage_background", "Check Claude usage in the background (starts claude briefly)", "On or off", ""],
    ["tidy_projects", "Tidy project list", "On or off", ""],
    ["keep_sessions", "Keep sessions running when Deckhand quits", "On or off", ""],
    ["remote_machines", "Machines over SSH", "On or off", ""],
    ["agent_notify", "Atlas's notifications", "On or off", ""],
    ["bell_dock", "Badge the Dock icon", "On or off", ""],
    ["bell_waiting", "Needs you: bell", "On or off", ""],
    ["bell_finished", "Finished: bell", "On or off", ""],
    ["bell_errors", "Errors: bell", "On or off", ""],
    ["bell_jobs", "Jobs: bell", "On or off", ""],
    ["bell_os_waiting", "Needs you: macOS notification", "The next choice", ""],
    ["bell_os_finished", "Finished: macOS notification", "The next choice", ""],
    ["bell_os_errors", "Errors: macOS notification", "The next choice", ""],
    ["bell_os_jobs", "Jobs: macOS notification", "The next choice", ""],
    ["bell_sound_waiting", "Needs you: sound", "The next one", ""],
    ["bell_sound_finished", "Finished: sound", "The next one", ""],
    ["bell_sound_errors", "Errors: sound", "The next one", ""],
    ["bell_sound_jobs", "Jobs: sound", "The next one", ""],
    ["edit_pi_settings", "Edit pi settings (settings.json)", "", ""],
    ["edit_pi_models", "Edit pi models (models.json)", "", ""],
    ["edit_pi_agents_md", "Edit global AGENTS.md", "", ""],
    ["edit_project_settings", "Edit project pi settings (.pi/settings.json)", "", ""],
    ["edit_claude_settings", "Edit Claude settings (settings.json)", "", ""],
    ["edit_claude_md", "Edit global CLAUDE.md", "", ""],
    ["edit_claude_project_settings", "Edit project Claude settings", "", ""],
    ["update_checks", "Check for updates automatically", "On or off", ""],
    ["check_updates", "Check for Updates…", "", ""],
    ["update_install", "Restart to update Deckhand", "", ""],
    ["refresh_shell_env", "Refresh shell environment", "Asks your login shell again, for new tabs", ""],
    ["user_guide", "Deckhand user guide", "", ""],
    ["copy_control_token", "Copy a control token", "For deckhand --ctl", ""],
    ["quit", "Quit Deckhand", "Sessions keep running", "cmd-q"],
    ["quit_stop_sessions", "Quit Deckhand and Stop All Sessions…", "", ""],
  ],
  Developer: [
    ["edit_ui", "Edit UI…", "Every component a panel can use", ""],
    ["rescan", "Rescan sessions", "", ""],
    ["restart_without_mods", "Restart without mods", "", ""],
    ["use_previous_core", "Use previous core", "The background core from before the last update", ""],
    ["restart_session_holder", "Restart session holder", "As you built it; every session keeps running", ""],
    ["take_back", "Take back the view", "", ""],
  ],
};

/** What is in the palette only while it can be done. */
const ONLY_WHEN = {
  use_previous_core: (ui) => ui.core?.state === "connected",
  restart_session_holder: (ui) => ui.holder_restart === true,
  take_back: (ui) => ui.core?.state === "viewed_elsewhere",
};

const item = (id, label, section, detail = "", shortcut = "") => ({ id, label, section, ...(detail && { detail }), ...(shortcut && { shortcut }) });

const NAMES = { pi: "pi", claude: "Claude Code", codex: "Codex", copilot: "Copilot", agy: "Antigravity" };

export const projectsOf = (workspaces, on = 0) => (workspaces.items ?? []).filter((one) => one.machine === 0 && !one.missing && (!one.hidden || one.id === on));
export const nameOf = (project) => project?.display || project?.name || project?.label || "";

/** The open sessions, the last shown first; not Atlas's own. */
export function sessionItems({ sessions, workspaces }) {
  const names = new Map((workspaces.items ?? []).map((project) => [project.id, nameOf(project)]));
  return (sessions.open ?? [])
    .filter((one) => !one.home && one.id !== sessions.current)
    .toSorted((a, b) => (b.shown_at ?? 0) - (a.shown_at ?? 0))
    .map((one) => item(`session:${one.id}`, one.title || "Untitled session", "Open sessions", [names.get(one.project), NAMES[one.harness ?? one.agent]].filter(Boolean).join(" · ")));
}

/** Everything the palette runs. ⌘P's row is there whatever is typed: it has the projects and the files. */
export const paletteItems = (state) => [
  ...Object.entries(COMMANDS).flatMap(([section, rows]) =>
    rows.filter(([id]) => ONLY_WHEN[id]?.(state.ui) ?? true).map(([id, label, detail, shortcut]) => ({ ...item(id, label, section, detail, shortcut), ...(id === "open_file" && { always: true }) })),
  ),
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

/** What ⌘K asks about first, as it cannot be taken back: the words, the command, and `of` what. `about`: the action, and the tab. `null`: nothing is lost. */
export function lossOf([id, on], state) {
  const { jobs, tabs } = /** @type {any} */ (state);
  const many = (n, one) => `${n} ${one}${n === 1 ? "" : "s"}`;
  const running = (jobs.items ?? []).filter((job) => job.running).map((job) => job.id);
  if (id === "jobs_stop_all" && running.length) return { title: "Stop all running jobs?", message: `${many(running.length, "job")} will be stopped now, whatever they are at.`, label: "Stop jobs", of: running.sort(), command: { type: "job_stop" } };
  const tab = id === "claude_held_drop" && (tabs?.items ?? []).find((one) => one.id === on && one.kind === "claude");
  // (what waits for a tab of another machine is not told here: its count is always 0)
  const { count, id: first } = (!tab?.machine && tab?.held_texts) || {};
  if (!tab || count === 0) return null;
  return { title: "Drop the waiting messages?", message: `${count ? many(count, "message") : "Every message that waits"} for Claude will be dropped, and not sent.`, label: "Drop messages", of: first, command: { type: "claude_held", tab_id: tab.id, op: "drop" } };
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
 * that is ready or still looked for.
 * @returns {{ text: string, command?: string, installs?: boolean } | null}
 */
export function needOf({ id, installed: here, pending, state, signed_out }) {
  if (pending) return null;
  if (!here) return id === "agy" ? { text: "Downloaded from Google and checked. You are asked first.", installs: true } : { text: "Run this in a terminal.", command: INSTALL[id] };
  if (state === "too_old") return id === "agy" ? { text: "This version is too old for Deckhand.", installs: true } : { text: "This version is too old for Deckhand.", command: INSTALL[id] };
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
