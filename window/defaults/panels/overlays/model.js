// What the overlays offer, worked out from what the core shows: no elements and no commands of their own.

import { ACTIONS } from "deckhand";
import { EDITOR_KEYS } from "../settings/shortcuts.js";

/** @typedef {import("deckhand").ActionId} ActionId */
/** @typedef {import("../../lib/store.js").DeckhandState} State */
/** @typedef {import("../../lib/store.js").PanelViews} Views */
/** @typedef {import("../../lib/protocol.gen.js").StartRow} StartRow */
/** @typedef {import("../../lib/protocol.gen.js").ProjectRow} ProjectRow */
/** @typedef {import("../../lib/protocol.gen.js").SessionRow} SessionRow */
/** An entry of a palette. @typedef {{ id: string, label: string, section: string, detail?: string, shortcut?: string, disabled?: boolean, always?: boolean, at?: number[] }} Item */

/** What an item does besides the window's own actions: a change of `ui`. @type {Record<string, { [field: string]: unknown }>} */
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

/** Those of `OPENS` that are no action of the window's, so they have their words here. */
const OWN = { handoff: "Hand off session…", message_agent: "Message an agent…", ide_close: "Close the IDE", ide_changes: "Review changes" };

/**
 * The palette by section: an action or one of `OWN`, and more words for it. What it is called and its key are the
 * window's (`ACTIONS`). scripts/check-docs-coverage.py reads this.
 * @type {Record<string, { [id in ActionId | keyof typeof OWN]?: string }>}
 */
export const COMMANDS = {
  Navigation: {
    next_needing_you: "The next session that waits for you", prev_needing_you: "", next_session: "", prev_session: "", deck_view: "Every open session at once",
    recent_session: "The last one you looked at", least_recent_session: "", session_1: "", session_2: "", session_3: "", session_4: "", session_5: "", session_6: "",
    attention_view: "Sessions by what needs you, or all", show_sessions: "", filter: "", clear_filter: "", quick_running: "", quick_waiting: "", quick_pinned: "",
    show_hidden: "", toggle_agent: "", ask_agent: "", atlas_tab_chat: "", atlas_tab_inbox: "", atlas_tab_memory: "", atlas_tab_history_safety: "",
    atlas_tab_skills_rules: "", atlas_tab_mods: "", atlas_tab_jobs: "Every project's", agent_model: "", agent_prompt: "ATLAS.md",
    show_projects: "Every folder your agents worked in", show_chats: "Agents outside of your projects", show_fleet: "Every open session, and what needs you",
    show_jobs: "", job_new: "", jobs_pause_all: "", jobs_resume_all: "", jobs_stop_all: "", show_mods: "", usage_page: "Plan limits, tokens and cost", refresh_usage: "",
    notifications: "", notifications_read: "", notifications_clear: "", new_dry_dock: "Work across several projects",
    machines_settings: "Other computers you work on from here", machine_add: "user@host, or a name from ~/.ssh/config",
  },
  Sessions: {
    new_menu: "Pick a project and a harness", new_chat: "Outside your projects", new_session: "On the project that is selected", add_project: "", restart_session: "",
    close_session: "", handoff: "Go on in another session", message_agent: "Write to it without opening its tab",
    answer_action_item: "The first question of the session on screen", claude_held_send: "", claude_held_drop: "", mark_unread: "", mark_all_read: "", pin_session: "",
    unpin_session: "", hide_session: "", pin_project: "The one that is selected", unpin_project: "", hide_project: "", sort_sessions: "", sort_projects: "",
    sort_chats: "", reload_all_pi: "Busy ones once they are idle", restart_updated_pi: "", restart_changed_claude: "", restart_updated_claude: "", restart_all_claude: "",
  },
  Tabs: {
    new_shell_tab: "In the session on screen", new_claude_tab: "In the session on screen", new_codex_tab: "In the session on screen",
    new_agy_tab: "In the session on screen", new_copilot_tab: "In the session on screen", new_browser_tab: "In the session on screen", close_tab: "", next_tab: "",
    prev_tab: "", recent_tab: "Hold ⌃ to go further back", reopen_closed_tab: "", term_find: "", term_prev_prompt: "In the terminal on screen", term_next_prompt: "",
    browser_back: "", browser_forward: "", browser_reload: "", browser_find: "", browser_zoom_in: "", browser_zoom_out: "", browser_zoom_reset: "", browser_devtools: "",
    browser_external: "", browser_agent_takeover: "", browser_agent_handback: "", browser_agent_stop: "", app_inspect: "",
  },
  "IDE and files": {
    open_file: "By its name, with a line of it; or a session or a project", goto_symbol: "In the file on screen", go_back: "To where you were in the files",
    go_forward: "", open_folder: "A project, or any folder of this Mac", show_files: "The project's file tree", search_project: "Text in the project's files",
    search_next: "", search_prev: "", replace_project: "", undo_replace: "Puts back what the last one replaced", files_reveal_active: "", files_collapse_all: "",
    files_refresh: "", files_toggle_ignored: "On or off", reveal_file: "The file on screen, or the project's folder", markdown_preview: "Or back to its source",
    markdown_edit: "The Markdown on screen", save_file: "", save_all: "", recovered_files: "Unsaved text from before Deckhand stopped", goto_line: "", ide_close: "",
  },
  // of the file on screen; most of the keys are the editor's own, with the caret in it
  Editor: {
    find_in_file: "", find_replace: "", find_next: "", find_prev: "", select_next_occurrence: "", select_all_occurrences: "", add_cursor_above: "", add_cursor_below: "",
    toggle_wrap: "Long lines go on in the next row", toggle_whitespace: "Spaces and tabs as marks", toggle_comment: "", toggle_block_comment: "", move_line_up: "",
    move_line_down: "", duplicate_line_up: "", duplicate_line_down: "", delete_line: "", join_lines: "The next line goes on in this one", indent_lines: "",
    outdent_lines: "", expand_selection: "To the word, the brackets, the statement round it", shrink_selection: "", goto_bracket: "", fold: "", unfold: "", fold_all: "",
    unfold_all: "",
  },
  "Git and changes": {
    ide_changes: "Stage, revert and commit", changes_open: "In a tab of the session", git_branches: "Or make a new one, or go to another checkout", git_sync: "",
    git_history: "The commits of the branch", file_history: "", toggle_blame: "Who wrote it, when and why", toggle_blame_all: "", show_commit: "",
    diff_head: "The file on screen", next_change: "In the editor or the diff on screen", prev_change: "", revert_change: "", stage_change: "",
  },
  Layout: {
    toggle_left: "", toggle_right: "", split_right: "", split_down: "", zoom_pane: "", equalize_panes: "", close_pane: "", focus_pane_left: "", focus_pane_right: "",
    focus_pane_up: "", focus_pane_down: "", move_tab_left: "", move_tab_right: "", move_tab_up: "", move_tab_down: "",
  },
  Themes: {
    look_deckhand: "", look_standard: "", look_ghostty: "", look_warm: "", appearance_system: "", appearance_light: "", appearance_dark: "", text_bigger: "",
    text_smaller: "", text_reset: "", text_small: "Of the window around the text", text_medium: "Of the window around the text",
    text_default: "Of the window around the text", text_large: "Of the window around the text",
  },
  Settings: {
    settings: "", setup: "", show_project_settings: "", show_tools: "", show_tool_library: "Every tool, and where each is on", shortcuts: "", reduce_motion: "On or off",
    dim_panes: "On or off", home_dir: "", chats_dir: "", chats_dir_default: "", chat_instructions: "The Chats folder's AGENTS.md", claude_account_add: "",
    codex_account_add: "", claude_default_flags: "", codex_default_flags: "", agy_default_flags: "", copilot_default_flags: "", pi_default_flags: "",
    claude_skip_permissions: "On or off", codex_full_access: "On or off", claude_usage_statusline: "On or off", claude_usage_background: "On or off",
    tidy_projects: "On or off", keep_sessions: "On or off", remote_machines: "On or off", agent_notify: "On or off", bell_dock: "On or off", bell_waiting: "On or off",
    bell_finished: "On or off", bell_errors: "On or off", bell_jobs: "On or off", bell_os_waiting: "The next choice", bell_os_finished: "The next choice",
    bell_os_errors: "The next choice", bell_os_jobs: "The next choice", bell_sound_waiting: "The next one", bell_sound_finished: "The next one",
    bell_sound_errors: "The next one", bell_sound_jobs: "The next one", edit_pi_settings: "", edit_pi_models: "", edit_pi_agents_md: "", edit_project_settings: "",
    edit_claude_settings: "", edit_claude_md: "", edit_claude_project_settings: "", update_checks: "On or off", check_updates: "", update_install: "",
    refresh_shell_env: "Asks your login shell again, for new tabs", user_guide: "", copy_control_token: "For deckhand --ctl", quit: "Sessions keep running",
    quit_stop_sessions: "",
  },
  Developer: {
    edit_ui: "Every component a panel can use", rescan: "", restart_without_mods: "", use_previous_core: "The background core from before the last update",
    restart_session_holder: "As you built it; every session keeps running",
  },
};

/** What is in the palette only while it can be done. @type {Record<string, (ui: { readonly [field: string]: unknown }) => boolean>} */
const ONLY_WHEN = {
  use_previous_core: (ui) => /** @type {{ state: string } | undefined} */ (ui.core)?.state === "connected",
  restart_session_holder: (ui) => ui.holder_restart === true,
};

/** Of each entry that isn't one of `OWN`, its words and its key. */
const WORDS = new Map(ACTIONS.map(({ id, label, shortcut }) => [/** @type {string} */ (id), { label, shortcut }]));
const KEYS = new Map(EDITOR_KEYS.map(([id, , shortcut]) => [id, shortcut]));

/** @returns {Item} */
const item = (id, label, section, detail = "", shortcut = "") => ({ id, label, section, ...(detail && { detail }), ...(shortcut && { shortcut }) });

/** Without a word of the link there is one: the window says it when that changes. @param {State["ui"]} ui */
export const isOffline = (ui) => (/** @type {{ state: string } | undefined} */ (ui.core)?.state ?? "connected") !== "connected";
/** An id of another machine's says which: `prj_3@00000000000000a2`. @param {string} id */
export const machineOf = (id) => id.split("@")[1] ?? "";

/** This Mac's projects, in the user's order. A hidden one only while it is `on`. @param {Views} views @returns {ProjectRow[]} */
export function projectsOf({ projects = {}, workspaces }, on = "") {
  const place = new Map((workspaces?.order ?? []).map((id, i) => [id, i]));
  return Object.values(projects)
    .filter(({ project, missing, hidden }) => !machineOf(project) && !missing && (!hidden || project === on))
    .toSorted((a, b) => (place.get(a.project) ?? Infinity) - (place.get(b.project) ?? Infinity) || a.name.localeCompare(b.name));
}

/** The sessions with an agent, the last used first; neither Atlas's own nor one with files alone. @param {Views} views @returns {SessionRow[]} */
const sessionsOf = ({ sessions = {}, atlas }) => Object.values(sessions).filter(({ session, main }) => main && session !== atlas?.session).toSorted((a, b) => (b.used ?? 0) - (a.used ?? 0));

/** What runs in a session, by its name. @param {Views} views @param {SessionRow} session */
function harnessIn({ tabs, agents, start }, { main }) {
  const shows = tabs?.[main]?.shows;
  const harness = shows?.kind === "agent" ? agents?.[shows.agent]?.harness : undefined;
  return start?.everywhere.find((one) => one.harness === harness)?.name ?? harness;
}

/** The open sessions but the one on screen. @param {Views} views */
export const sessionItems = (views) =>
  sessionsOf(views)
    .filter(({ session }) => session !== views.desk?.session)
    .map((one) => item(`session:${one.session}`, one.title || "Untitled session", "Open sessions", [views.projects?.[one.project]?.name, harnessIn(views, one)].filter(Boolean).join(" · ")));

/** Everything the palette runs. ⌘P's row is there whatever is typed: it has the projects and the files. @param {Pick<State, "ui" | "views">} state @returns {Item[]} */
export const paletteItems = ({ ui, views }) => [
  ...Object.entries(COMMANDS).flatMap(([section, rows]) =>
    Object.entries(rows).filter(([id]) => ONLY_WHEN[id]?.(ui) ?? true).map(([id, detail]) => {
      const { label, shortcut } = WORDS.get(id) ?? { label: OWN[id], shortcut: "" };
      return { ...item(id, label, section, detail, shortcut || KEYS.get(/** @type {ActionId} */ (id))), ...(id === "open_file" && { always: true }) };
    }),
  ),
  ...reached(ui, sessionItems(views)),
];

/** While there is no link they are the last ones, and nothing to choose. @param {State["ui"]} ui @param {Item[]} items */
const reached = (ui, items) => (isOffline(ui) ? items.map((one) => ({ ...one, disabled: true })) : items);

/**
 * What ⌘P lists for `text`: the files that were found, best first, then sessions and projects. For nothing typed, the files the user was in last come first.
 * @param {Pick<State, "ui" | "views">} state @param {string} text @returns {Item[]}
 */
export function foundItems({ ui, views }, text, files, why = "") {
  const others = reached(ui, [...sessionItems(views), ...projectsOf(views).map((one) => item(`project:${one.project}`, one.name, "Projects", one.folder))]);
  const row = ({ path, name, folder, at, recent }) => ({ ...item(`file:${path}`, name, recent ? "Recent files" : "Files", folder), ...(text && { at: at.flat() }) });
  if (why) return [{ ...item("none", why, "Files"), ...(text && { at: [] }), disabled: true }, ...others];
  if (text) return [...reached(ui, files.map(row)), ...others];
  return [...reached(ui, files.filter((one) => one.recent).map(row)), ...others, ...reached(ui, files.filter((one) => !one.recent).map(row))];
}

/** The tab with the file on screen, if there is one with lines. @param {Views} views */
export function fileTab({ desk, tabs }) {
  const tab = tabs?.[desk?.tab];
  return tab?.shows.kind === "doc" && (tab.shows.view === "editor" || tab.shows.view === "page") ? { tab: tab.tab, title: tab.title, page: tab.shows.view === "page" } : undefined;
}

/** For `:120` alone: the line in the file on screen, whose tab this is. @param {ReturnType<typeof fileTab>} tab @param {{ line: number, col: number }} plan @param {State["ui"]} ui @returns {Item[]} */
export const lineItems = (tab, { line, col }, ui) => [{ ...item("line:", `Go to line ${line}${col ? `, column ${col}` : ""}`, "Line", tab ? tab.title : "No file is on screen"), at: [], disabled: !tab || isOffline(ui) }];

/** The symbols of the file on screen, in its order. @param {Array<{ name: string, kind: string, line: number, detail?: string }>} symbols @param {State["ui"]} ui */
export const symbolItems = (symbols, ui) => reached(ui, symbols.map(({ name, kind, line, detail }, i) => item(`symbol:${i}`, name, "Symbols", [kind, detail, `line ${line}`].filter(Boolean).join(" · "))));

/** The row that opens the Mac's own chooser. */
export const BROWSE = "browse";

/** What "Open in IDE…" opens: the projects, the folders opened lately, and any other. @param {Pick<State, "ui" | "views">} state @returns {Item[]} */
export function folderItems({ ui, views }) {
  const projects = projectsOf(views);
  const known = new Set(projects.map((one) => one.folder));
  return [
    ...projects.map((one) => item(`browse:${one.folder}`, one.name, "Projects", one.folder)),
    ...reached(ui, recentFolders(views).filter((one) => !known.has(one.folder)).map((one) => item(`folder:${one.folder}`, one.name, "Recent folders", one.folder))),
    { ...item(BROWSE, "Browse…", "Another folder", "Choose it in the Mac's own window"), always: true, ...(isOffline(ui) && { disabled: true }) },
  ];
}

/** The folders opened last that are still there. @param {Views} views */
export const recentFolders = ({ workspaces }) => (workspaces?.recent ?? []).filter((one) => !one.missing);

/** What choosing a session or a project asks the core for; `null`: it is an action's or `OPENS`'. @param {string} id */
export function jump(id) {
  const [, kind, target] = /^(session|project):(.*)$/s.exec(id) ?? [];
  if (kind === "session") return { type: /** @type {const} */ ("session.focus"), session: /** @type {SessionRow["session"]} */ (target) };
  if (kind === "project") return { type: /** @type {const} */ ("project.select"), project: /** @type {ProjectRow["project"]} */ (target) };
  return null;
}

/** What is typed to go to a file: its words, a line and a column, `main.rs:120:5`; `:120` is a line alone. */
export function findPlan(typed) {
  const [, text, line, col] = /^(.*?)(?::(\d{1,9})(?::(\d{1,9}))?)?:?$/s.exec(typed.trim());
  return { text: text.trim(), line: Number(line ?? 0), col: Number(col ?? 0) };
}

/** What the core's focus, moved by a shortcut or a menu, opens here: `picker:new_session`. */
export function opensFor(focus = "") {
  const [widget, target = ""] = focus.split(":");
  if (widget === "palette") return { "": "palette_open", open_file: "quick_open" }[target] ?? "";
  if (widget === "picker" && target === "open_folder") return "folder_open";
  if (widget === "picker" && ["", "new", "choose", "new_session", "new_chat", "add_project"].includes(target)) return "new_menu_open";
  return "";
}

// ---- a new session ----

/** Outside of the projects, where one is chosen. */
export const CHATS = "chats";

/** What the form starts besides agents: a tab in a session there is already. */
export const TABS = [["shell", "Shell"], ["browser", "Browser"]];
export const isTab = (id) => TABS.some(([own]) => own === id);
/** Whether it can be given a title and a prompt: Deckhand types nothing into Antigravity. */
export const canTell = (id) => !isTab(id) && id !== "antigravity";

/** What can be started in a place, as the core has it for that one. @param {Views} views @param {string} place a project, or `CHATS` @returns {readonly StartRow[]} */
export function startsIn({ start }, place) {
  const machine = machineOf(place);
  return start?.projects.find((one) => one.project === place)?.rows ?? (machine ? start?.machines?.find((one) => one.machine === machine)?.rows : start?.everywhere) ?? [];
}

/** The one a new session starts with unless another is picked: the last one, or the first that is ready. @param {readonly StartRow[]} rows */
export const defaultHarness = (rows, last = "") => (rows.find((one) => one.harness === last && one.state === "ready") ?? rows.find((one) => one.state === "ready") ?? rows[0])?.harness ?? "";

/**
 * The command that starts an agent, with the account and the model that its row says and the user was shown.
 * @param {Views} views @param {string} place @param {StartRow} row
 */
export const launch = ({ projects }, place, { harness, account, model }, more = {}) => ({
  type: /** @type {const} */ ("agent.start"),
  harness,
  place: { kind: /** @type {const} */ ("session"), ...(place !== CHATS && { project: /** @type {ProjectRow["project"]} */ (place) }) },
  ...(account && { account }),
  ...(model && { model }),
  ...(projects?.[place]?.launch_revision && { launch_revision: projects[place].launch_revision }),
  ...more,
});

/** The session of a place that a shell or a browser opens in: the last used. @param {Views} views @param {string} place */
export const hostSession = (views, place) => sessionsOf(views).find((one) => (one.project ?? CHATS) === place && !one.missing && !machineOf(one.session))?.session;

/** How an agent is on this Mac, as a pill says it. @param {StartRow} row @returns {["success" | "warning" | "danger" | "info", string]} */
export function installed({ state }, version = "") {
  if (state === "looking") return ["info", "Checking"];
  if (state === "missing") return ["danger", "Missing"];
  if (state === "too_old") return ["warning", "Update needed"];
  return ["success", version ? `Installed ${version}` : "Installed"];
}
/** The version of each that is known. @param {Views} views @returns {Record<string, string>} */
export const versionsOf = ({ tools }) => Object.fromEntries((tools?.harnesses ?? []).map(({ harness, version }) => [harness, version]));

// ---- how a command ended ----

const NOT_RUN = {
  offline: "Deckhand is not connected, so nothing was done.",
  link_lost: "The connection was lost before it was done.",
  changed: "It changed meanwhile, so nothing was done. Look again.",
  too_large: "That is too large to send.",
  not_allowed: "That cannot be done from here.",
};
/** Whether it was done. @param {import("../../lib/store.js").Ended} ended */
export const went = ({ end }) => end === "ok" || end === "done";
/** Why it wasn't, for the user to read: "" when they said no themselves. @param {import("../../lib/store.js").Ended} ended */
export function whyNot(ended) {
  if (ended.end === "refused") return ended.refusal.code === "declined" ? "" : ended.refusal.message;
  if (ended.end === "not_run") return NOT_RUN[ended.why];
  return ended.end === "unknown" ? "It may have been done or not: look before you do it again." : "";
}
