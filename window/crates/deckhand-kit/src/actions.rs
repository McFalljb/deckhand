//! `ACTIONS`: every user-facing action, once.
//!
//! The command palette, the menu bar, `keys.json` and the docs-coverage check all read this table,
//! so an action has one id, one label and one default shortcut everywhere. It holds metadata only:
//! the arguments of an action's command depend on what is on screen, and the core still decides
//! who may run it.

use gpui_kit::Action;

/// Where an action is listed: a palette section and a menu.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ActionCategory {
    App,
    Appearance,
    Atlas,
    Browser,
    Editor,
    Files,
    Jobs,
    Notifications,
    Panes,
    Projects,
    Sessions,
    Settings,
    Tabs,
    Terminal,
    View,
}

impl ActionCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::App => "Deckhand",
            Self::Appearance => "Appearance",
            Self::Atlas => "Atlas",
            Self::Browser => "Browser",
            Self::Editor => "Editor",
            Self::Files => "Files",
            Self::Jobs => "Jobs",
            Self::Notifications => "Notifications",
            Self::Panes => "Panes",
            Self::Projects => "Projects",
            Self::Sessions => "Sessions",
            Self::Settings => "Settings",
            Self::Tabs => "Tabs",
            Self::Terminal => "Terminal",
            Self::View => "View",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ActionSpec {
    /// Stable: `keys.json`, recents and tests name it.
    pub id: &'static str,
    pub label: &'static str,
    pub category: ActionCategory,
    /// In GPUI keystroke syntax (`shift-cmd-n`), as `keys.json` writes it.
    pub default_shortcut: Option<&'static str>,
    /// The core command it sends (`deckhand_protocol::command`); `None`: it runs in the window alone.
    pub command_type: Option<&'static str>,
    /// The `docs/GUIDE.md` heading that covers it.
    pub docs_section: &'static str,
}

/// Runs one entry of [`ACTIONS`]: the window does it. Not registered, so no script can name or build one.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = deckhand, no_json, no_register)]
pub struct RunAction {
    id: &'static str,
}

impl RunAction {
    pub fn new(id: &str) -> Option<Self> {
        action(id).map(Self::of)
    }

    pub fn of(spec: &'static ActionSpec) -> Self {
        Self { id: spec.id }
    }

    pub fn spec(&self) -> &'static ActionSpec {
        action(self.id).expect("made from ACTIONS")
    }
}

/// An action by id.
pub fn action(id: &str) -> Option<&'static ActionSpec> {
    ACTIONS.iter().find(|a| a.id == id)
}

/// A row; `""` is no shortcut, or no core command.
const fn a(id: &'static str, label: &'static str, category: ActionCategory, shortcut: &'static str, command: &'static str, docs_section: &'static str) -> ActionSpec {
    const fn some(s: &'static str) -> Option<&'static str> {
        if s.is_empty() { None } else { Some(s) }
    }
    ActionSpec { id, label, category, default_shortcut: some(shortcut), command_type: some(command), docs_section }
}

use ActionCategory as C;

pub const ACTIONS: &[ActionSpec] = &[
    a("palette", "Search or run a command", C::View, "cmd-k", "view.focus", "The window"),
    a("quick_settings", "Quick settings", C::Settings, "", "", "The Settings page"),
    a("confirm_pending", "Confirm pending prompt", C::Sessions, "", "", "Close dialogs and confirm actions"),
    a("cancel_pending", "Cancel pending prompt", C::Sessions, "", "confirm.cancel", "Close dialogs and confirm actions"),
    a("new_menu", "New…", C::Sessions, "cmd-n", "view.focus", "Projects, sessions and chats"),
    a("new_chat", "New chat", C::Sessions, "", "view.focus", "Projects, sessions and chats"),
    a("new_session", "New session", C::Sessions, "shift-cmd-n", "view.focus", "Projects, sessions and chats"),
    a("new_session_flags", "New session with flags…", C::Sessions, "", "view.focus", "Projects, sessions and chats"),
    a("new_shell_tab", "New shell tab", C::Tabs, "cmd-t", "shell.open", "Tabs"),
    a("new_claude_tab", "New Claude tab", C::Tabs, "alt-cmd-t", "agent.start", "Claude Code tabs"),
    a("new_claude_tab_flags", "New Claude tab with flags…", C::Tabs, "", "view.focus", "Claude Code tabs"),
    a("new_codex_tab", "New Codex tab", C::Tabs, "", "agent.start", "Codex tabs"),
    a("new_codex_tab_flags", "New Codex tab with flags…", C::Tabs, "", "view.focus", "Codex tabs"),
    a("new_agy_tab", "New Antigravity tab", C::Tabs, "", "agent.start", "Antigravity tabs"),
    a("new_agy_tab_flags", "New Antigravity tab with flags…", C::Tabs, "", "view.focus", "Antigravity tabs"),
    a("new_copilot_tab", "New Copilot tab", C::Tabs, "", "agent.start", "Copilot tabs"),
    a("new_copilot_tab_flags", "New Copilot tab with flags…", C::Tabs, "", "view.focus", "Copilot tabs"),
    a("claude_default_flags", "Default Claude Code flags…", C::Settings, "", "view.focus", "Claude Code tabs"),
    a("codex_default_flags", "Default Codex flags…", C::Settings, "", "view.focus", "Codex tabs"),
    a("agy_default_flags", "Default Antigravity flags…", C::Settings, "", "view.focus", "Antigravity tabs"),
    a("copilot_default_flags", "Default Copilot flags…", C::Settings, "", "view.focus", "Copilot tabs"),
    a("pi_default_flags", "Default pi flags…", C::Settings, "", "view.focus", "The Settings page"),
    a("machine_add", "Add a machine…", C::Settings, "", "view.focus", "Work on another machine"),
    a("machines_settings", "Machines settings…", C::Settings, "", "view.focus", "Work on another machine"),
    a("claude_skip_permissions", "Skip permissions in new tabs", C::Settings, "", "agent.configure", "Claude Code tabs"),
    a("codex_full_access", "Full access in new Codex tabs", C::Settings, "", "agent.configure", "Codex tabs"),
    a("claude_usage_statusline", "Show Claude usage (wraps your status line)", C::Settings, "", "usage.set_sources", "Usage"),
    a("claude_usage_background", "Check Claude usage in the background (starts claude briefly)", C::Settings, "", "usage.set_sources", "Usage"),
    a("chats_dir_default", "Chats folder: back to the default", C::Settings, "", "folder.set", "Chats settings"),
    a("atlas_learns", "Agent memory", C::Atlas, "", "memory.set_enabled", "Atlas"),
    a("agent_notify", "Atlas's notifications", C::Atlas, "", "setting.set", "Atlas"),
    a("bell_dock", "Badge the Dock icon", C::Notifications, "", "setting.set", "Notifications settings"),
    a("separate_core", "Run sessions in a background core", C::App, "", "", "How Deckhand runs"),
    a("remote_machines", "Machines over SSH", C::Settings, "", "machine.set_enabled", "Work on another machine"),
    a("keep_sessions", "Keep sessions running when Deckhand quits", C::Settings, "", "setting.set", "The Settings page"),
    a("tidy_projects", "Tidy project list", C::Projects, "", "setting.set", "Projects, sessions and chats"),
    a("update_checks", "Check for updates automatically", C::App, "", "update.set_check", "How Deckhand runs"),
    a("reduce_motion", "Reduce motion", C::Appearance, "", "setting.set", "Appearance"),
    a("dim_panes", "Dim inactive panes", C::Appearance, "", "setting.set", "Appearance"),
    a("chats_dir", "Chats folder…", C::Settings, "", "view.focus", "Chats settings"),
    a("home_dir", "Main folder…", C::Settings, "", "view.focus", "The Settings page"),
    a("claude_account_add", "Add Claude account…", C::Settings, "", "view.focus", "Claude Code tabs"),
    a("codex_account_add", "Add Codex account…", C::Settings, "", "view.focus", "Codex tabs"),
    a("agy_account_add", "Add Antigravity account…", C::Settings, "", "view.focus", "Antigravity tabs"),
    a("chat_instructions", "Edit chat instructions", C::Settings, "", "", "Chats settings"),
    a("agent_prompt", "Atlas: edit prompt", C::Atlas, "", "file.open", "Atlas"),
    a("edit_pi_settings", "Edit pi settings (settings.json)", C::Settings, "", "file.open", "The Settings page"),
    a("edit_pi_models", "Edit pi models (models.json)", C::Settings, "", "file.open", "The Settings page"),
    a("edit_pi_agents_md", "Edit global AGENTS.md", C::Settings, "", "file.open", "The Settings page"),
    a("edit_project_settings", "Edit project pi settings (.pi/settings.json)", C::Projects, "", "file.show", "Projects, sessions and chats"),
    a("edit_claude_settings", "Edit Claude settings (settings.json)", C::Settings, "", "file.open", "The Settings page"),
    a("edit_claude_md", "Edit global CLAUDE.md", C::Settings, "", "file.open", "The Settings page"),
    a("edit_claude_project_settings", "Edit project Claude settings", C::Projects, "", "file.show", "Projects, sessions and chats"),
    a("settings_refresh", "Refresh settings files", C::Settings, "", "", "The Settings page"),
    a("claude_held_send", "Claude: send the waiting message now", C::Sessions, "", "agent.held", "Claude Code tabs"),
    a("claude_held_drop", "Claude: drop the waiting messages", C::Sessions, "", "agent.held", "Claude Code tabs"),
    a("new_browser_tab", "New browser tab", C::Tabs, "", "browser.open", "Tabs"),
    a("browser_back", "Browser: back", C::Browser, "", "browser.back", "Browser tabs"),
    a("browser_forward", "Browser: forward", C::Browser, "", "browser.forward", "Browser tabs"),
    a("browser_reload", "Browser: reload page", C::Browser, "", "browser.reload", "Browser tabs"),
    a("browser_external", "Browser: open in default browser", C::Browser, "", "browser.open_outside", "Browser tabs"),
    a("browser_zoom_in", "Browser: zoom in", C::Browser, "", "browser.zoom", "Browser tabs"),
    a("browser_zoom_out", "Browser: zoom out", C::Browser, "", "browser.zoom", "Browser tabs"),
    a("browser_zoom_reset", "Browser: actual size", C::Browser, "", "browser.zoom", "Browser tabs"),
    a("browser_devtools", "Browser: DevTools", C::Browser, "", "browser.devtools", "Browser tabs"),
    a("browser_agent_takeover", "Browser: take over from the agent", C::Browser, "", "browser.take_over", "Browser tabs"),
    a("browser_agent_handback", "Browser: hand back to the agent", C::Browser, "", "browser.take_over", "Browser tabs"),
    a("browser_agent_stop", "Browser: stop the agent", C::Browser, "", "browser.stop_agent", "Browser tabs"),
    a("browser_open_popup", "Browser: open the blocked popup", C::Browser, "", "browser.answer_popup", "Browser tabs"),
    a("browser_downloads", "Browser: show downloads folder", C::Browser, "", "browser.download", "Browser tabs"),
    a("browser_find", "Browser: find in page", C::Browser, "", "browser.find", "Browser tabs"),
    a("close_tab", "Close tab", C::Tabs, "cmd-w", "tab.close", "Tabs"),
    a("changes_open", "Show changes", C::Files, "", "changes.open", "The Changes tab"),
    a("restart_session", "Restart session", C::Sessions, "", "agent.restart", "Projects, sessions and chats"),
    a("close_session", "Close session", C::Sessions, "", "session.close", "Projects, sessions and chats"),
    a("reopen_closed_tab", "Reopen closed tab", C::Tabs, "shift-cmd-t", "", "Tabs"),
    a("ask_agent", "Ask Atlas…", C::Atlas, "", "view.focus", "Atlas"),
    a("atlas_tab_chat", "Atlas: Chat", C::Atlas, "", "view.focus", "Atlas"),
    a("atlas_tab_inbox", "Atlas: Inbox", C::Atlas, "", "view.focus", "Atlas"),
    a("atlas_tab_memory", "Atlas: Memory", C::Atlas, "", "view.focus", "Atlas"),
    a("atlas_tab_history_safety", "Atlas: Activity & Audit", C::Atlas, "", "view.focus", "Atlas"),
    a("atlas_tab_skills_rules", "Atlas: Instructions & Skills", C::Atlas, "", "view.focus", "Atlas"),
    a("atlas_tab_mods", "Atlas: Mods", C::Atlas, "", "view.left_tab", "The Mods page"),
    a("show_mods", "Show mods", C::View, "", "view.left_tab", "The Mods page"),
    a("notifications", "Notifications", C::Notifications, "", "view.focus", "Notifications settings"),
    a("settings", "Settings…", C::Settings, "cmd-,", "view.focus", "The Settings page"),
    a("shortcuts", "Keyboard shortcuts", C::View, "cmd-/", "view.focus", "The window"),
    a("show_projects", "Projects", C::View, "", "view.focus", "Projects, sessions and chats"),
    a("show_chats", "Chats", C::View, "", "view.focus", "Projects, sessions and chats"),
    a("usage_page", "Usage", C::View, "", "view.focus", "Usage"),
    a("add_project", "Add project…", C::Projects, "", "view.focus", "Projects, sessions and chats"),
    a("rename_project", "Rename project", C::Projects, "", "view.focus", "Projects, sessions and chats"),
    a("filter", "Filter projects and sessions", C::Projects, "alt-shift-cmd-f", "view.focus", "Filter open sessions"),
    a("open_file", "Open file…", C::Files, "cmd-p", "view.focus", "The Files tab"),
    a("peek_next_needing_you", "Peek at next needing you", C::Sessions, "ctrl-alt-cmd-a", "view.focus", "What needs you, everywhere"),
    a("show_fleet", "Fleet", C::View, "", "view.focus", "Monitor Crew"),
    a("new_dry_dock", "New Dry Dock…", C::Projects, "", "view.focus", "Dry Docks"),
    a("job_new", "New job", C::Jobs, "", "view.focus", "Jobs"),
    a("agent_model", "Atlas's model…", C::Atlas, "", "atlas.pick_model", "Atlas"),
    a("atlas_tab_jobs", "Atlas: Jobs", C::Atlas, "", "view.left_tab", "Atlas"),
    a("show_jobs", "Show jobs", C::Jobs, "", "view.left_tab", "Jobs"),
    a("setup", "Set up Deckhand…", C::Settings, "", "setup.open", "The Settings page"),
    a("jobs_stop_all", "Stop all running jobs", C::Jobs, "", "job.stop", "Jobs"),
    a("toggle_agent", "Toggle Atlas", C::Atlas, "cmd-j", "atlas.show", "Atlas"),
    a("notifications_read", "Notifications: mark all read", C::Notifications, "", "notice.mark_read", "Notifications settings"),
    a("notifications_clear", "Notifications: clear", C::Notifications, "", "notice.clear", "Notifications settings"),
    a("toggle_left", "Toggle left column", C::View, "cmd-b", "view.layout", "The window"),
    a("toggle_right", "Toggle right panels", C::View, "alt-cmd-b", "view.layout", "The window"),
    a("rescan", "Rescan sessions", C::Settings, "", "project.rescan", "The Settings page"),
    a("refresh_usage", "Refresh usage", C::Settings, "", "usage.refresh", "Usage"),
    a("refresh_shell_env", "Refresh shell environment", C::Settings, "", "setup.refresh_shell_env", "The Settings page"),
    a("copy_control_token", "Copy a control token", C::App, "", "token.copy_control", "How Deckhand runs"),
    a("check_updates", "Check for Updates…", C::App, "", "update.check", "How Deckhand runs"),
    a("update_install", "Restart to update Deckhand", C::App, "", "update.install", "How Deckhand runs"),
    a("reload_all_pi", "Reload all pi tabs", C::Sessions, "", "agent.reload", "Projects, sessions and chats"),
    a("restart_updated_pi", "Restart pi tabs on the new pi", C::Sessions, "", "agent.restart", "Projects, sessions and chats"),
    a("restart_changed_claude", "Restart Claude tabs for changed settings", C::Sessions, "", "agent.restart", "Projects, sessions and chats"),
    a("restart_updated_claude", "Restart Claude tabs on the new Claude Code", C::Sessions, "", "agent.restart", "Projects, sessions and chats"),
    a("restart_all_claude", "Restart all Claude tabs", C::Sessions, "", "agent.restart", "Projects, sessions and chats"),
    a("clear_filter", "Clear filter", C::Projects, "", "view.filter", "Filter open sessions"),
    a("quick_running", "Filter: running", C::Projects, "", "view.filter", "Filter open sessions"),
    a("quick_waiting", "Filter: waiting for you", C::Projects, "", "view.filter", "Filter open sessions"),
    a("quick_pinned", "Filter: pinned", C::Projects, "", "view.filter", "Filter open sessions"),
    a("show_hidden", "Show hidden projects and sessions", C::View, "", "view.filter", "Filter open sessions"),
    a("quit", "Quit Deckhand", C::App, "cmd-q", "quit", "How Deckhand runs"),
    a("quit_stop_sessions", "Quit Deckhand and Stop All Sessions…", C::App, "", "quit", "How Deckhand runs"),
    a("next_needing_you", "Next needing you", C::Sessions, "alt-cmd-a", "session.next_needing_you", "What needs you, everywhere"),
    a("prev_needing_you", "Previous needing you", C::Sessions, "alt-shift-cmd-a", "session.next_needing_you", "What needs you, everywhere"),
    a("mark_all_read", "Mark all sessions as read", C::Sessions, "alt-shift-cmd-u", "session.mark_all_read", "What needs you, everywhere"),
    a("show_sessions", "Sessions and projects", C::View, "", "view.left_tab", "The window"),
    a("show_files", "Files", C::Files, "shift-cmd-e", "view.left_tab", "The Files tab"),
    a("show_tools", "Project tools", C::View, "", "view.focus", "The window"),
    a("show_tool_library", "Tool library", C::View, "", "view.focus", "The window"),
    a("show_project_settings", "Project settings", C::View, "", "view.focus", "The window"),
    a("open_folder", "Open in IDE…", C::Projects, "cmd-o", "view.focus", "Projects, sessions and chats"),
    a("files_toggle_ignored", "Hide ignored files", C::Files, "", "file_tree.hide_ignored", "The Files tab"),
    a("attention_view", "Toggle Attention view", C::View, "alt-cmd-.", "view.sidebar", "What needs you, everywhere"),
    a("restart_without_mods", "Restart without mods", C::App, "", "plugin.pause_all", "The Mods page"),
    a("jobs_pause_all", "Pause all jobs", C::Jobs, "", "job.pause", "Jobs"),
    a("jobs_resume_all", "Resume all jobs", C::Jobs, "", "job.resume", "Jobs"),
    a("look_warm", "Look: Warm", C::Appearance, "", "setting.set", "Appearance"),
    a("look_ghostty", "Look: Ghostty", C::Appearance, "", "setting.set", "Appearance"),
    a("look_standard", "Look: Standard", C::Appearance, "", "setting.set", "Appearance"),
    a("look_deckhand", "Look: Deckhand Signature", C::Appearance, "", "setting.set", "Appearance"),
    a("appearance_system", "Appearance: System", C::Appearance, "", "setting.set", "Appearance"),
    a("appearance_light", "Appearance: Light", C::Appearance, "", "setting.set", "Appearance"),
    a("appearance_dark", "Appearance: Dark", C::Appearance, "", "setting.set", "Appearance"),
    a("text_small", "Text size: Small", C::Appearance, "", "setting.set", "Appearance"),
    a("text_medium", "Text size: Medium", C::Appearance, "", "setting.set", "Appearance"),
    a("text_default", "Text size: Default", C::Appearance, "", "setting.set", "Appearance"),
    a("text_large", "Text size: Large", C::Appearance, "", "setting.set", "Appearance"),
    a("bell_finished", "Finished: bell", C::Notifications, "", "setting.set", "Notifications settings"),
    a("bell_waiting", "Needs you: bell", C::Notifications, "", "setting.set", "Notifications settings"),
    a("bell_errors", "Errors: bell", C::Notifications, "", "setting.set", "Notifications settings"),
    a("bell_jobs", "Jobs: bell", C::Notifications, "", "setting.set", "Notifications settings"),
    a("bell_os_finished", "Finished: macOS notification", C::Notifications, "", "setting.set", "Notifications settings"),
    a("bell_sound_finished", "Finished: sound", C::Notifications, "", "setting.set", "Notifications settings"),
    a("bell_os_waiting", "Needs you: macOS notification", C::Notifications, "", "setting.set", "Notifications settings"),
    a("bell_sound_waiting", "Needs you: sound", C::Notifications, "", "setting.set", "Notifications settings"),
    a("bell_os_errors", "Errors: macOS notification", C::Notifications, "", "setting.set", "Notifications settings"),
    a("bell_sound_errors", "Errors: sound", C::Notifications, "", "setting.set", "Notifications settings"),
    a("bell_os_jobs", "Jobs: macOS notification", C::Notifications, "", "setting.set", "Notifications settings"),
    a("bell_sound_jobs", "Jobs: sound", C::Notifications, "", "setting.set", "Notifications settings"),
    a("pin_project", "Pin project", C::Projects, "", "session.pin", "Projects, sessions and chats"),
    a("unpin_project", "Unpin project", C::Projects, "", "session.pin", "Projects, sessions and chats"),
    a("hide_project", "Hide project", C::Projects, "", "session.hide", "Projects, sessions and chats"),
    a("pin_session", "Pin session", C::Sessions, "", "session.pin", "Projects, sessions and chats"),
    a("unpin_session", "Unpin session", C::Sessions, "", "session.pin", "Projects, sessions and chats"),
    a("hide_session", "Hide session", C::Sessions, "", "session.hide", "Projects, sessions and chats"),
    a("sort_projects", "Sort projects (next order)", C::Projects, "", "view.sort", "Projects, sessions and chats"),
    a("sort_sessions", "Sort sessions (next order)", C::Projects, "", "view.sort", "Projects, sessions and chats"),
    a("sort_chats", "Sort chats (next order)", C::Projects, "", "view.sort", "Projects, sessions and chats"),
    a("split_right", "Split pane right", C::Panes, "cmd-d", "pane.split", "Tabs"),
    a("split_down", "Split pane down", C::Panes, "shift-cmd-d", "pane.split", "Tabs"),
    a("close_pane", "Close pane (its tabs stay)", C::Panes, "shift-cmd-w", "pane.close", "Tabs"),
    a("equalize_panes", "Even out panes", C::Panes, "", "pane.equalize", "Tabs"),
    a("zoom_pane", "Zoom pane", C::Panes, "shift-cmd-enter", "pane.zoom", "Tabs"),
    a("focus_pane_left", "Focus pane left", C::Panes, "ctrl-cmd-left", "pane.focus", "Tabs"),
    a("move_tab_left", "Move tab to the pane left", C::Panes, "ctrl-shift-cmd-left", "tab.move", "Tabs"),
    a("focus_pane_right", "Focus pane right", C::Panes, "ctrl-cmd-right", "pane.focus", "Tabs"),
    a("move_tab_right", "Move tab to the pane right", C::Panes, "ctrl-shift-cmd-right", "tab.move", "Tabs"),
    a("focus_pane_up", "Focus pane up", C::Panes, "ctrl-cmd-up", "pane.focus", "Tabs"),
    a("move_tab_up", "Move tab to the pane above", C::Panes, "ctrl-shift-cmd-up", "tab.move", "Tabs"),
    a("focus_pane_down", "Focus pane down", C::Panes, "ctrl-cmd-down", "pane.focus", "Tabs"),
    a("move_tab_down", "Move tab to the pane below", C::Panes, "ctrl-shift-cmd-down", "tab.move", "Tabs"),
    a("tab_1", "Tab 1", C::Tabs, "cmd-1", "tab.focus", "Tabs"),
    a("tab_2", "Tab 2", C::Tabs, "cmd-2", "tab.focus", "Tabs"),
    a("tab_3", "Tab 3", C::Tabs, "cmd-3", "tab.focus", "Tabs"),
    a("tab_4", "Tab 4", C::Tabs, "cmd-4", "tab.focus", "Tabs"),
    a("tab_5", "Tab 5", C::Tabs, "cmd-5", "tab.focus", "Tabs"),
    a("tab_6", "Tab 6", C::Tabs, "cmd-6", "tab.focus", "Tabs"),
    a("tab_7", "Tab 7", C::Tabs, "cmd-7", "tab.focus", "Tabs"),
    a("tab_8", "Tab 8", C::Tabs, "cmd-8", "tab.focus", "Tabs"),
    a("tab_9", "Tab 9", C::Tabs, "cmd-9", "tab.focus", "Tabs"),
    a("next_tab", "Next tab", C::Tabs, "shift-cmd-]", "tab.focus", "Tabs"),
    a("recent_tab", "Last used tab", C::Tabs, "ctrl-tab", "tab.focus", "Tabs"),
    a("next_session", "Next session", C::Sessions, "alt-cmd-down", "session.focus", "Projects, sessions and chats"),
    a("prev_tab", "Previous tab", C::Tabs, "shift-cmd-[", "tab.focus", "Tabs"),
    a("prev_session", "Previous session", C::Sessions, "alt-cmd-up", "session.focus", "Projects, sessions and chats"),
    a("session_1", "Go to open session 1", C::Sessions, "alt-cmd-1", "session.focus", "Projects, sessions and chats"),
    a("session_2", "Go to open session 2", C::Sessions, "alt-cmd-2", "session.focus", "Projects, sessions and chats"),
    a("session_3", "Go to open session 3", C::Sessions, "alt-cmd-3", "session.focus", "Projects, sessions and chats"),
    a("session_4", "Go to open session 4", C::Sessions, "alt-cmd-4", "session.focus", "Projects, sessions and chats"),
    a("session_5", "Go to open session 5", C::Sessions, "alt-cmd-5", "session.focus", "Projects, sessions and chats"),
    a("session_6", "Go to open session 6", C::Sessions, "alt-cmd-6", "session.focus", "Projects, sessions and chats"),
    a("recent_session", "Recent session", C::Sessions, "alt-cmd-`", "session.focus", "Projects, sessions and chats"),
    a("least_recent_session", "Least recent session", C::Sessions, "alt-shift-cmd-`", "session.focus", "Projects, sessions and chats"),
    a("mark_unread", "Mark as unread", C::Sessions, "shift-cmd-u", "session.mark_unread", "What needs you, everywhere"),
    a("deck_view", "Toggle Deck view", C::View, "shift-cmd-\\", "session.show_none", "The window"),
    a("markdown_preview", "Markdown preview", C::Editor, "shift-cmd-v", "doc.view_source", "Markdown tabs"),
    a("inspect_ui", "Inspect UI", C::App, "alt-cmd-u", "", "Inspect UI"),
    a("app_inspect", "Inspect app boxes", C::App, "", "app.inspect", "Inspect UI"),
    a("use_previous_core", "Use previous core", C::App, "", "", "How Deckhand runs"),
    a("connect_again", "Connect again", C::App, "", "", "How Deckhand runs"),
    a("take_back", "Take back the view", C::App, "", "", "How Deckhand runs"),
    a("restart_session_holder", "Restart session holder", C::App, "", "", "How Deckhand runs"),
    a("detach_window", "Detach window", C::App, "", "", "How Deckhand runs"),
    a("attach_window", "Attach window", C::App, "", "", "How Deckhand runs"),
    a("text_bigger", "Bigger text", C::Appearance, "cmd-+", "", "Appearance"),
    a("text_smaller", "Smaller text", C::Appearance, "cmd--", "", "Appearance"),
    a("text_reset", "Actual text size", C::Appearance, "cmd-0", "", "Appearance"),
    a("markdown_edit", "Open in editor", C::Editor, "", "doc.open_markdown", "Markdown tabs"),
    a("files_reveal_active", "Reveal active file in Files", C::Files, "", "file_tree.reveal", "The Files tab"),
    a("files_collapse_all", "Collapse all folders", C::Files, "", "", "The Files tab"),
    a("files_refresh", "Refresh files", C::Files, "", "", "The Files tab"),
    a("search_project", "Search in project…", C::Files, "shift-cmd-f", "view.focus", "The Files tab"),
    a("search_next", "Next search result", C::Files, "f4", "", "The Files tab"),
    a("search_prev", "Previous search result", C::Files, "shift-f4", "", "The Files tab"),
    a("replace_project", "Replace in project…", C::Files, "shift-cmd-h", "", "The Files tab"),
    a("undo_replace", "Undo replace in project", C::Files, "", "", "The Files tab"),
    a("user_guide", "Deckhand user guide", C::View, "", "doc.open_markdown", "The window"),
    a("save_file", "Save", C::Editor, "cmd-s", "doc.save", "Editor tabs"),
    a("save_all", "Save all", C::Editor, "alt-cmd-s", "doc.save", "Editor tabs"),
    a("recovered_files", "Show recovered files", C::Editor, "", "doc.recover", "Editor tabs"),
    a("find_in_file", "Find in file", C::Editor, "cmd-f", "", "Editor tabs"),
    a("find_replace", "Find and replace…", C::Editor, "alt-cmd-f", "", "Editor tabs"),
    a("find_next", "Find next", C::Editor, "cmd-g", "", "Editor tabs"),
    a("find_prev", "Find previous", C::Editor, "shift-cmd-g", "", "Editor tabs"),
    a("goto_symbol", "Go to symbol…", C::Editor, "shift-cmd-o", "", "Editor tabs"),
    a("go_back", "Go back", C::Editor, "ctrl--", "", "Editor tabs"),
    a("go_forward", "Go forward", C::Editor, "ctrl-shift--", "", "Editor tabs"),
    a("goto_line", "Go to line…", C::Editor, "cmd-l", "", "Editor tabs"),
    a("select_next_occurrence", "Select next occurrence", C::Editor, "", "", "Editor tabs"),
    a("select_all_occurrences", "Select all occurrences", C::Editor, "shift-cmd-l", "", "Editor tabs"),
    a("add_cursor_above", "Add cursor above", C::Editor, "", "", "Editor tabs"),
    a("add_cursor_below", "Add cursor below", C::Editor, "", "", "Editor tabs"),
    a("toggle_wrap", "Toggle soft wrap", C::Editor, "", "", "Editor tabs"),
    a("toggle_whitespace", "Show or hide whitespace", C::Editor, "", "", "Editor tabs"),
    a("toggle_comment", "Toggle comment", C::Editor, "", "", "Editor tabs"),
    a("toggle_block_comment", "Toggle block comment", C::Editor, "", "", "Editor tabs"),
    a("move_line_up", "Move line up", C::Editor, "", "", "Editor tabs"),
    a("move_line_down", "Move line down", C::Editor, "", "", "Editor tabs"),
    a("duplicate_line_up", "Duplicate line up", C::Editor, "", "", "Editor tabs"),
    a("duplicate_line_down", "Duplicate line down", C::Editor, "", "", "Editor tabs"),
    a("delete_line", "Delete line", C::Editor, "", "", "Editor tabs"),
    a("join_lines", "Join lines", C::Editor, "", "", "Editor tabs"),
    a("indent_lines", "Indent", C::Editor, "", "", "Editor tabs"),
    a("outdent_lines", "Outdent", C::Editor, "", "", "Editor tabs"),
    a("expand_selection", "Expand selection", C::Editor, "", "", "Editor tabs"),
    a("shrink_selection", "Shrink selection", C::Editor, "", "", "Editor tabs"),
    a("goto_bracket", "Go to matching bracket", C::Editor, "", "", "Editor tabs"),
    a("fold", "Fold", C::Editor, "", "", "Editor tabs"),
    a("unfold", "Unfold", C::Editor, "", "", "Editor tabs"),
    a("fold_all", "Fold all", C::Editor, "", "", "Editor tabs"),
    a("unfold_all", "Unfold all", C::Editor, "", "", "Editor tabs"),
    a("diff_head", "Diff with HEAD", C::Files, "", "changes.diff_file", "The Changes tab"),
    a("next_change", "Next change", C::Editor, "", "", "Editor tabs"),
    a("prev_change", "Previous change", C::Editor, "", "", "Editor tabs"),
    a("revert_change", "Revert change at cursor", C::Editor, "", "", "Editor tabs"),
    a("stage_change", "Stage or unstage change at cursor", C::Editor, "", "", "Editor tabs"),
    a("git_branches", "Switch branch…", C::Files, "", "", "Branches, fetch, pull and push"),
    a("git_sync", "Fetch, pull or push…", C::Files, "", "", "Branches, fetch, pull and push"),
    a("git_history", "Show history", C::Files, "", "", "History and blame"),
    a("file_history", "Show the history of this file", C::Files, "", "", "History and blame"),
    a("toggle_blame", "Blame the line at the cursor", C::Editor, "", "", "History and blame"),
    a("toggle_blame_all", "Blame every line", C::Editor, "", "", "History and blame"),
    a("show_commit", "Show the commit of this line", C::Editor, "", "", "History and blame"),
    a("term_find", "Find in terminal", C::Terminal, "", "", "The terminal"),
    a("term_prev_prompt", "Previous prompt", C::Terminal, "shift-cmd-up", "", "The terminal"),
    a("term_next_prompt", "Next prompt", C::Terminal, "shift-cmd-down", "", "The terminal"),
    a("edit_ui", "Edit UI…", C::App, "", "view.focus", "Hot reload"),
    a("files_reveal_finder", "Reveal in Finder", C::Files, "", "", "The Files tab"),
    a("reveal_file", "Reveal in Finder", C::Files, "", "", "The Files tab"),
    a("atlas_inbox_approve", "Atlas Inbox: turn on selected", C::Atlas, "", "", "Atlas"),
    a("atlas_inbox_dismiss", "Atlas Inbox: dismiss", C::Atlas, "", "", "Atlas"),
    a("atlas_inbox_dismiss_once", "Atlas Inbox: not now", C::Atlas, "", "", "Atlas"),
    a("answer_action_item", "Answer open action item", C::Sessions, "", "", "Action items"),
];

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, fs, path::Path};

    use deckhand_protocol::command::CommandName;
    use gpui_kit::Keystroke;

    use super::*;

    #[test]
    fn ids_and_shortcuts_are_unique_and_parse() {
        let (mut ids, mut keys) = (HashSet::new(), HashSet::new());
        for a in ACTIONS {
            assert!(ids.insert(a.id), "{} is listed twice", a.id);
            assert!(!a.label.is_empty(), "{} has no label", a.id);
            assert_eq!(action(a.id), Some(a));
            if let Some(shortcut) = a.default_shortcut {
                let stroke = Keystroke::parse(shortcut).unwrap_or_else(|e| panic!("{}: {e}", a.id));
                // (a terminal keeps these for its program: `key_bindings` in window/src/menubar.rs)
                let is_programs = stroke.key.strip_prefix('f').is_some_and(|n| n.parse::<u8>().is_ok()) || stroke.modifiers.control;
                assert!(stroke.modifiers.platform || is_programs, "{}: {shortcut} would swallow typing in a terminal", a.id);
                assert!(keys.insert(stroke.unparse(gpui_kit::OperatingSystem::Mac)), "{} reuses {shortcut}", a.id);
            }
        }
    }

    #[test]
    fn commands_and_docs_sections_exist() {
        let guide = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/GUIDE.md")).unwrap();
        let headings: HashSet<&str> = guide.lines().filter(|l| l.starts_with("##")).map(|l| l.trim_start_matches('#').trim()).collect();
        for a in ACTIONS {
            if let Some(command) = a.command_type {
                assert!(CommandName::from_name(command).is_some(), "{}: no command {command}", a.id);
            }
            assert!(headings.contains(a.docs_section), "{}: docs/GUIDE.md has no heading {:?}", a.id, a.docs_section);
        }
    }
}
