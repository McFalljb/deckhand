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
    /// The core command it sends (`src/core/command_table.odin`); `None` runs in the window alone.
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
    a("palette", "Search or run a command", C::View, "cmd-k", "set_focus", "The window"),
    a("quick_settings", "Quick settings", C::Settings, "", "", "The Settings page"),
    a("confirm_pending", "Confirm pending prompt", C::Sessions, "", "", "Close dialogs and confirm actions"),
    a("cancel_pending", "Cancel pending prompt", C::Sessions, "", "cancel_confirmation", "Close dialogs and confirm actions"),
    a("new_menu", "New…", C::Sessions, "cmd-n", "set_focus", "Projects, sessions and chats"),
    a("new_chat", "New chat", C::Sessions, "", "set_focus", "Projects, sessions and chats"),
    a("new_session", "New session", C::Sessions, "shift-cmd-n", "set_focus", "Projects, sessions and chats"),
    a("new_session_flags", "New session with flags…", C::Sessions, "", "set_focus", "Projects, sessions and chats"),
    a("new_shell_tab", "New shell tab", C::Tabs, "cmd-t", "new_shell_tab", "Tabs"),
    a("new_claude_tab", "New Claude tab", C::Tabs, "alt-cmd-t", "new_claude_tab", "Claude Code tabs"),
    a("new_claude_tab_flags", "New Claude tab with flags…", C::Tabs, "", "set_focus", "Claude Code tabs"),
    a("new_codex_tab", "New Codex tab", C::Tabs, "", "new_claude_tab", "Codex tabs"),
    a("new_codex_tab_flags", "New Codex tab with flags…", C::Tabs, "", "set_focus", "Codex tabs"),
    a("new_agy_tab", "New Antigravity tab", C::Tabs, "", "new_claude_tab", "Antigravity tabs"),
    a("new_agy_tab_flags", "New Antigravity tab with flags…", C::Tabs, "", "set_focus", "Antigravity tabs"),
    a("new_copilot_tab", "New Copilot tab", C::Tabs, "", "new_claude_tab", "Copilot tabs"),
    a("new_copilot_tab_flags", "New Copilot tab with flags…", C::Tabs, "", "set_focus", "Copilot tabs"),
    a("claude_default_flags", "Default Claude Code flags…", C::Settings, "", "set_focus", "Claude Code tabs"),
    a("codex_default_flags", "Default Codex flags…", C::Settings, "", "set_focus", "Codex tabs"),
    a("agy_default_flags", "Default Antigravity flags…", C::Settings, "", "set_focus", "Antigravity tabs"),
    a("copilot_default_flags", "Default Copilot flags…", C::Settings, "", "set_focus", "Copilot tabs"),
    a("pi_default_flags", "Default pi flags…", C::Settings, "", "set_focus", "The Settings page"),
    a("machine_add", "Add a machine…", C::Settings, "", "set_focus", "Work on another machine"),
    a("machines_settings", "Machines settings…", C::Settings, "", "set_focus", "Work on another machine"),
    a("claude_skip_permissions", "Skip permissions in new tabs", C::Settings, "", "set_claude_default_flags", "Claude Code tabs"),
    a("codex_full_access", "Full access in new Codex tabs", C::Settings, "", "set_claude_default_flags", "Codex tabs"),
    a("claude_usage_statusline", "Show Claude usage (wraps your status line)", C::Settings, "", "set_claude_usage", "Usage"),
    a("claude_usage_background", "Check Claude usage in the background (starts claude briefly)", C::Settings, "", "set_claude_usage", "Usage"),
    a("chats_dir_default", "Chats folder: back to the default", C::Settings, "", "set_folder", "Chats settings"),
    a("atlas_learns", "Agent memory", C::Atlas, "", "set_atlas_learns", "Atlas"),
    a("agent_notify", "Atlas's notifications", C::Atlas, "", "set_notify", "Atlas"),
    a("bell_dock", "Badge the Dock icon", C::Notifications, "", "set_notifications", "Notifications settings"),
    a("separate_core", "Run sessions in a background core", C::App, "", "set_separate_core", "How Deckhand runs"),
    a("remote_machines", "Machines over SSH", C::Settings, "", "set_remote_machines", "Work on another machine"),
    a("keep_sessions", "Keep sessions running when Deckhand quits", C::Settings, "", "set_keep_sessions", "The Settings page"),
    a("tidy_projects", "Tidy project list", C::Projects, "", "set_tidy_projects", "Projects, sessions and chats"),
    a("update_checks", "Check for updates automatically", C::App, "", "set_update_check", "How Deckhand runs"),
    a("reduce_motion", "Reduce motion", C::Appearance, "", "set_reduce_motion", "Appearance"),
    a("dim_panes", "Dim inactive panes", C::Appearance, "", "set_dim_panes", "Appearance"),
    a("chats_dir", "Chats folder…", C::Settings, "", "set_focus", "Chats settings"),
    a("home_dir", "Main folder…", C::Settings, "", "set_focus", "The Settings page"),
    a("claude_account_add", "Add Claude account…", C::Settings, "", "set_focus", "Claude Code tabs"),
    a("codex_account_add", "Add Codex account…", C::Settings, "", "set_focus", "Codex tabs"),
    a("agy_account_add", "Add Antigravity account…", C::Settings, "", "set_focus", "Antigravity tabs"),
    a("chat_instructions", "Edit chat instructions", C::Settings, "", "", "Chats settings"),
    a("agent_prompt", "Atlas: edit prompt", C::Atlas, "", "open_file", "Atlas"),
    a("edit_pi_settings", "Edit pi settings (settings.json)", C::Settings, "", "open_file", "The Settings page"),
    a("edit_pi_models", "Edit pi models (models.json)", C::Settings, "", "open_file", "The Settings page"),
    a("edit_pi_agents_md", "Edit global AGENTS.md", C::Settings, "", "open_file", "The Settings page"),
    a("edit_project_settings", "Edit project pi settings (.pi/settings.json)", C::Projects, "", "show_file", "Projects, sessions and chats"),
    a("edit_claude_settings", "Edit Claude settings (settings.json)", C::Settings, "", "open_file", "The Settings page"),
    a("edit_claude_md", "Edit global CLAUDE.md", C::Settings, "", "open_file", "The Settings page"),
    a("edit_claude_project_settings", "Edit project Claude settings", C::Projects, "", "show_file", "Projects, sessions and chats"),
    a("settings_refresh", "Refresh settings files", C::Settings, "", "", "The Settings page"),
    a("claude_held_send", "Claude: send the waiting message now", C::Sessions, "", "claude_held", "Claude Code tabs"),
    a("claude_held_drop", "Claude: drop the waiting messages", C::Sessions, "", "claude_held", "Claude Code tabs"),
    a("new_browser_tab", "New browser tab", C::Tabs, "", "browser_open", "Tabs"),
    a("browser_back", "Browser: back", C::Browser, "", "browser_back", "Browser tabs"),
    a("browser_forward", "Browser: forward", C::Browser, "", "browser_forward", "Browser tabs"),
    a("browser_reload", "Browser: reload page", C::Browser, "", "browser_reload", "Browser tabs"),
    a("browser_external", "Browser: open in default browser", C::Browser, "", "browser_external", "Browser tabs"),
    a("browser_zoom_in", "Browser: zoom in", C::Browser, "", "browser_zoom", "Browser tabs"),
    a("browser_zoom_out", "Browser: zoom out", C::Browser, "", "browser_zoom", "Browser tabs"),
    a("browser_zoom_reset", "Browser: actual size", C::Browser, "", "browser_zoom", "Browser tabs"),
    a("browser_devtools", "Browser: DevTools", C::Browser, "", "browser_devtools", "Browser tabs"),
    a("browser_agent_takeover", "Browser: take over from the agent", C::Browser, "", "browser_agent_take_over", "Browser tabs"),
    a("browser_agent_handback", "Browser: hand back to the agent", C::Browser, "", "browser_agent_take_over", "Browser tabs"),
    a("browser_agent_stop", "Browser: stop the agent", C::Browser, "", "browser_agent_stop", "Browser tabs"),
    a("browser_open_popup", "Browser: open the blocked popup", C::Browser, "", "browser_popup", "Browser tabs"),
    a("browser_downloads", "Browser: show downloads folder", C::Browser, "", "browser_download", "Browser tabs"),
    a("browser_find", "Browser: find in page", C::Browser, "", "browser_find", "Browser tabs"),
    a("close_tab", "Close tab", C::Tabs, "cmd-w", "close_tab", "Tabs"),
    a("changes_open", "Show changes", C::Files, "", "changes_open", "The Changes tab"),
    a("restart_session", "Restart session", C::Sessions, "", "restart_session", "Projects, sessions and chats"),
    a("close_session", "Close session", C::Sessions, "", "close_session", "Projects, sessions and chats"),
    a("reopen_closed_tab", "Reopen closed tab", C::Tabs, "shift-cmd-t", "", "Tabs"),
    a("ask_agent", "Ask Atlas…", C::Atlas, "", "set_focus", "Atlas"),
    a("atlas_tab_chat", "Atlas: Chat", C::Atlas, "", "set_focus", "Atlas"),
    a("atlas_tab_inbox", "Atlas: Inbox", C::Atlas, "", "set_focus", "Atlas"),
    a("atlas_tab_memory", "Atlas: Memory", C::Atlas, "", "set_focus", "Atlas"),
    a("atlas_tab_history_safety", "Atlas: Activity & Audit", C::Atlas, "", "set_focus", "Atlas"),
    a("atlas_tab_skills_rules", "Atlas: Instructions & Skills", C::Atlas, "", "set_focus", "Atlas"),
    a("atlas_tab_mods", "Atlas: Mods", C::Atlas, "", "set_left_tab", "The Mods page"),
    a("show_mods", "Show mods", C::View, "", "set_left_tab", "The Mods page"),
    a("notifications", "Notifications", C::Notifications, "", "set_focus", "Notifications settings"),
    a("settings", "Settings…", C::Settings, "cmd-,", "set_focus", "The Settings page"),
    a("shortcuts", "Keyboard shortcuts", C::View, "cmd-/", "set_focus", "The window"),
    a("show_projects", "Projects", C::View, "", "set_focus", "Projects, sessions and chats"),
    a("show_chats", "Chats", C::View, "", "set_focus", "Projects, sessions and chats"),
    a("usage_page", "Usage", C::View, "", "set_focus", "Usage"),
    a("add_project", "Add project…", C::Projects, "", "set_focus", "Projects, sessions and chats"),
    a("rename_project", "Rename project", C::Projects, "", "set_focus", "Projects, sessions and chats"),
    a("filter", "Filter projects and sessions", C::Projects, "alt-shift-cmd-f", "set_focus", "Filter open sessions"),
    a("open_file", "Open file…", C::Files, "cmd-p", "set_focus", "The Files tab"),
    a("peek_next_needing_you", "Peek at next needing you", C::Sessions, "ctrl-alt-cmd-a", "set_focus", "What needs you, everywhere"),
    a("show_fleet", "Fleet", C::View, "", "set_focus", "Monitor Crew"),
    a("new_dry_dock", "New Dry Dock…", C::Projects, "", "set_focus", "Dry Docks"),
    a("job_new", "New job", C::Jobs, "", "set_focus", "Jobs"),
    a("agent_model", "Atlas's model…", C::Atlas, "", "agent_model_picker", "Atlas"),
    a("atlas_tab_jobs", "Atlas: Jobs", C::Atlas, "", "set_left_tab", "Atlas"),
    a("show_jobs", "Show jobs", C::Jobs, "", "set_left_tab", "Jobs"),
    a("setup", "Set up Deckhand…", C::Settings, "", "setup_sheet", "The Settings page"),
    a("jobs_stop_all", "Stop all running jobs", C::Jobs, "", "job_stop", "Jobs"),
    a("toggle_agent", "Toggle Atlas", C::Atlas, "cmd-j", "set_home", "Atlas"),
    a("notifications_read", "Notifications: mark all read", C::Notifications, "", "notifications_mark_read", "Notifications settings"),
    a("notifications_clear", "Notifications: clear", C::Notifications, "", "notifications_clear", "Notifications settings"),
    a("toggle_left", "Toggle left column", C::View, "cmd-b", "set_layout", "The window"),
    a("toggle_right", "Toggle right panels", C::View, "alt-cmd-b", "set_layout", "The window"),
    a("rescan", "Rescan sessions", C::Settings, "", "rescan", "The Settings page"),
    a("refresh_usage", "Refresh usage", C::Settings, "", "refresh_usage", "Usage"),
    a("refresh_shell_env", "Refresh shell environment", C::Settings, "", "refresh_shell_env", "The Settings page"),
    a("copy_control_token", "Copy a control token", C::App, "", "copy_control_token", "How Deckhand runs"),
    a("check_updates", "Check for Updates…", C::App, "", "update_check", "How Deckhand runs"),
    a("update_install", "Restart to update Deckhand", C::App, "", "update_install", "How Deckhand runs"),
    a("reload_all_pi", "Reload all pi tabs", C::Sessions, "", "pi_reload_all", "Projects, sessions and chats"),
    a("restart_updated_pi", "Restart pi tabs on the new pi", C::Sessions, "", "pi_restart_updated", "Projects, sessions and chats"),
    a("restart_changed_claude", "Restart Claude tabs for changed settings", C::Sessions, "", "claude_restart_changed", "Projects, sessions and chats"),
    a("restart_updated_claude", "Restart Claude tabs on the new Claude Code", C::Sessions, "", "claude_restart_changed", "Projects, sessions and chats"),
    a("restart_all_claude", "Restart all Claude tabs", C::Sessions, "", "claude_restart_changed", "Projects, sessions and chats"),
    a("clear_filter", "Clear filter", C::Projects, "", "set_filter", "Filter open sessions"),
    a("quick_running", "Filter: running", C::Projects, "", "set_filter", "Filter open sessions"),
    a("quick_waiting", "Filter: waiting for you", C::Projects, "", "set_filter", "Filter open sessions"),
    a("quick_pinned", "Filter: pinned", C::Projects, "", "set_filter", "Filter open sessions"),
    a("show_hidden", "Show hidden projects and sessions", C::View, "", "set_filter", "Filter open sessions"),
    a("quit", "Quit Deckhand", C::App, "cmd-q", "quit", "How Deckhand runs"),
    a("quit_stop_sessions", "Quit Deckhand and Stop All Sessions…", C::App, "", "quit", "How Deckhand runs"),
    a("next_needing_you", "Next needing you", C::Sessions, "alt-cmd-a", "next_needing_you", "What needs you, everywhere"),
    a("prev_needing_you", "Previous needing you", C::Sessions, "alt-shift-cmd-a", "next_needing_you", "What needs you, everywhere"),
    a("mark_all_read", "Mark all sessions as read", C::Sessions, "alt-shift-cmd-u", "mark_all_read", "What needs you, everywhere"),
    a("show_sessions", "Sessions and projects", C::View, "", "set_left_tab", "The window"),
    a("show_files", "Files", C::Files, "shift-cmd-e", "set_left_tab", "The Files tab"),
    a("show_tools", "Project tools", C::View, "", "set_focus", "The window"),
    a("show_tool_library", "Tool library", C::View, "", "set_focus", "The window"),
    a("show_project_settings", "Project settings", C::View, "", "set_focus", "The window"),
    a("open_folder", "Open in IDE…", C::Projects, "cmd-o", "set_focus", "Projects, sessions and chats"),
    a("files_toggle_ignored", "Hide ignored files", C::Files, "", "set_files_hide_ignored", "The Files tab"),
    a("attention_view", "Toggle Attention view", C::View, "alt-cmd-.", "set_sidebar_view", "What needs you, everywhere"),
    a("restart_without_mods", "Restart without mods", C::App, "", "restart_without_mods", "The Mods page"),
    a("jobs_pause_all", "Pause all jobs", C::Jobs, "", "jobs_pause", "Jobs"),
    a("jobs_resume_all", "Resume all jobs", C::Jobs, "", "jobs_resume", "Jobs"),
    a("look_warm", "Look: Warm", C::Appearance, "", "set_theme", "Appearance"),
    a("look_ghostty", "Look: Ghostty", C::Appearance, "", "set_theme", "Appearance"),
    a("look_standard", "Look: Standard", C::Appearance, "", "set_theme", "Appearance"),
    a("look_deckhand", "Look: Deckhand Signature", C::Appearance, "", "set_theme", "Appearance"),
    a("appearance_system", "Appearance: System", C::Appearance, "", "set_appearance", "Appearance"),
    a("appearance_light", "Appearance: Light", C::Appearance, "", "set_appearance", "Appearance"),
    a("appearance_dark", "Appearance: Dark", C::Appearance, "", "set_appearance", "Appearance"),
    a("text_small", "Text size: Small", C::Appearance, "", "set_text_size", "Appearance"),
    a("text_medium", "Text size: Medium", C::Appearance, "", "set_text_size", "Appearance"),
    a("text_default", "Text size: Default", C::Appearance, "", "set_text_size", "Appearance"),
    a("text_large", "Text size: Large", C::Appearance, "", "set_text_size", "Appearance"),
    a("bell_finished", "Finished: bell", C::Notifications, "", "set_notifications", "Notifications settings"),
    a("bell_waiting", "Needs you: bell", C::Notifications, "", "set_notifications", "Notifications settings"),
    a("bell_errors", "Errors: bell", C::Notifications, "", "set_notifications", "Notifications settings"),
    a("bell_jobs", "Jobs: bell", C::Notifications, "", "set_notifications", "Notifications settings"),
    a("bell_os_finished", "Finished: macOS notification", C::Notifications, "", "set_notifications", "Notifications settings"),
    a("bell_sound_finished", "Finished: sound", C::Notifications, "", "set_notifications", "Notifications settings"),
    a("bell_os_waiting", "Needs you: macOS notification", C::Notifications, "", "set_notifications", "Notifications settings"),
    a("bell_sound_waiting", "Needs you: sound", C::Notifications, "", "set_notifications", "Notifications settings"),
    a("bell_os_errors", "Errors: macOS notification", C::Notifications, "", "set_notifications", "Notifications settings"),
    a("bell_sound_errors", "Errors: sound", C::Notifications, "", "set_notifications", "Notifications settings"),
    a("bell_os_jobs", "Jobs: macOS notification", C::Notifications, "", "set_notifications", "Notifications settings"),
    a("bell_sound_jobs", "Jobs: sound", C::Notifications, "", "set_notifications", "Notifications settings"),
    a("pin_project", "Pin project", C::Projects, "", "set_pinned", "Projects, sessions and chats"),
    a("unpin_project", "Unpin project", C::Projects, "", "set_pinned", "Projects, sessions and chats"),
    a("hide_project", "Hide project", C::Projects, "", "set_hidden", "Projects, sessions and chats"),
    a("pin_session", "Pin session", C::Sessions, "", "set_pinned", "Projects, sessions and chats"),
    a("unpin_session", "Unpin session", C::Sessions, "", "set_pinned", "Projects, sessions and chats"),
    a("hide_session", "Hide session", C::Sessions, "", "set_hidden", "Projects, sessions and chats"),
    a("sort_projects", "Sort projects (next order)", C::Projects, "", "set_sort", "Projects, sessions and chats"),
    a("sort_sessions", "Sort sessions (next order)", C::Projects, "", "set_sort", "Projects, sessions and chats"),
    a("sort_chats", "Sort chats (next order)", C::Projects, "", "set_sort", "Projects, sessions and chats"),
    a("split_right", "Split pane right", C::Panes, "cmd-d", "split_pane", "Tabs"),
    a("split_down", "Split pane down", C::Panes, "shift-cmd-d", "split_pane", "Tabs"),
    a("close_pane", "Close pane (its tabs stay)", C::Panes, "shift-cmd-w", "close_pane", "Tabs"),
    a("equalize_panes", "Even out panes", C::Panes, "", "equalize_panes", "Tabs"),
    a("zoom_pane", "Zoom pane", C::Panes, "shift-cmd-enter", "zoom_pane", "Tabs"),
    a("focus_pane_left", "Focus pane left", C::Panes, "ctrl-cmd-left", "focus_pane", "Tabs"),
    a("move_tab_left", "Move tab to the pane left", C::Panes, "ctrl-shift-cmd-left", "move_tab", "Tabs"),
    a("focus_pane_right", "Focus pane right", C::Panes, "ctrl-cmd-right", "focus_pane", "Tabs"),
    a("move_tab_right", "Move tab to the pane right", C::Panes, "ctrl-shift-cmd-right", "move_tab", "Tabs"),
    a("focus_pane_up", "Focus pane up", C::Panes, "ctrl-cmd-up", "focus_pane", "Tabs"),
    a("move_tab_up", "Move tab to the pane above", C::Panes, "ctrl-shift-cmd-up", "move_tab", "Tabs"),
    a("focus_pane_down", "Focus pane down", C::Panes, "ctrl-cmd-down", "focus_pane", "Tabs"),
    a("move_tab_down", "Move tab to the pane below", C::Panes, "ctrl-shift-cmd-down", "move_tab", "Tabs"),
    a("tab_1", "Tab 1", C::Tabs, "cmd-1", "focus_tab", "Tabs"),
    a("tab_2", "Tab 2", C::Tabs, "cmd-2", "focus_tab", "Tabs"),
    a("tab_3", "Tab 3", C::Tabs, "cmd-3", "focus_tab", "Tabs"),
    a("tab_4", "Tab 4", C::Tabs, "cmd-4", "focus_tab", "Tabs"),
    a("tab_5", "Tab 5", C::Tabs, "cmd-5", "focus_tab", "Tabs"),
    a("tab_6", "Tab 6", C::Tabs, "cmd-6", "focus_tab", "Tabs"),
    a("tab_7", "Tab 7", C::Tabs, "cmd-7", "focus_tab", "Tabs"),
    a("tab_8", "Tab 8", C::Tabs, "cmd-8", "focus_tab", "Tabs"),
    a("tab_9", "Tab 9", C::Tabs, "cmd-9", "focus_tab", "Tabs"),
    a("next_tab", "Next tab", C::Tabs, "shift-cmd-]", "focus_tab", "Tabs"),
    a("recent_tab", "Last used tab", C::Tabs, "ctrl-tab", "focus_tab", "Tabs"),
    a("next_session", "Next session", C::Sessions, "alt-cmd-down", "focus_session", "Projects, sessions and chats"),
    a("prev_tab", "Previous tab", C::Tabs, "shift-cmd-[", "focus_tab", "Tabs"),
    a("prev_session", "Previous session", C::Sessions, "alt-cmd-up", "focus_session", "Projects, sessions and chats"),
    a("session_1", "Go to open session 1", C::Sessions, "alt-cmd-1", "focus_session", "Projects, sessions and chats"),
    a("session_2", "Go to open session 2", C::Sessions, "alt-cmd-2", "focus_session", "Projects, sessions and chats"),
    a("session_3", "Go to open session 3", C::Sessions, "alt-cmd-3", "focus_session", "Projects, sessions and chats"),
    a("session_4", "Go to open session 4", C::Sessions, "alt-cmd-4", "focus_session", "Projects, sessions and chats"),
    a("session_5", "Go to open session 5", C::Sessions, "alt-cmd-5", "focus_session", "Projects, sessions and chats"),
    a("session_6", "Go to open session 6", C::Sessions, "alt-cmd-6", "focus_session", "Projects, sessions and chats"),
    a("recent_session", "Recent session", C::Sessions, "alt-cmd-`", "focus_session", "Projects, sessions and chats"),
    a("least_recent_session", "Least recent session", C::Sessions, "alt-shift-cmd-`", "focus_session", "Projects, sessions and chats"),
    a("mark_unread", "Mark as unread", C::Sessions, "shift-cmd-u", "set_unread", "What needs you, everywhere"),
    a("deck_view", "Toggle Deck view", C::View, "shift-cmd-\\", "show_no_session", "The window"),
    a("markdown_preview", "Markdown preview", C::Editor, "shift-cmd-v", "markdown_view", "Markdown tabs"),
    a("inspect_ui", "Inspect UI", C::App, "alt-cmd-u", "", "Inspect UI"),
    a("app_inspect", "Inspect app boxes", C::App, "", "app_inspect", "Inspect UI"),
    a("use_previous_core", "Use previous core", C::App, "", "core_handover", "How Deckhand runs"),
    a("connect_again", "Connect again", C::App, "", "", "How Deckhand runs"),
    a("take_back", "Take back the view", C::App, "", "", "How Deckhand runs"),
    a("restart_session_holder", "Restart session holder", C::App, "", "", "How Deckhand runs"),
    a("detach_window", "Detach window", C::App, "", "", "How Deckhand runs"),
    a("attach_window", "Attach window", C::App, "", "", "How Deckhand runs"),
    a("text_bigger", "Bigger text", C::Appearance, "cmd-+", "", "Appearance"),
    a("text_smaller", "Smaller text", C::Appearance, "cmd--", "", "Appearance"),
    a("text_reset", "Actual text size", C::Appearance, "cmd-0", "", "Appearance"),
    a("markdown_edit", "Open in editor", C::Editor, "", "markdown_open", "Markdown tabs"),
    a("files_reveal_active", "Reveal active file in Files", C::Files, "", "files_reveal", "The Files tab"),
    a("files_collapse_all", "Collapse all folders", C::Files, "", "", "The Files tab"),
    a("files_refresh", "Refresh files", C::Files, "", "", "The Files tab"),
    a("search_project", "Search in project…", C::Files, "shift-cmd-f", "set_focus", "The Files tab"),
    a("search_next", "Next search result", C::Files, "f4", "", "The Files tab"),
    a("search_prev", "Previous search result", C::Files, "shift-f4", "", "The Files tab"),
    a("replace_project", "Replace in project…", C::Files, "shift-cmd-h", "", "The Files tab"),
    a("undo_replace", "Undo replace in project", C::Files, "", "", "The Files tab"),
    a("user_guide", "Deckhand user guide", C::View, "", "markdown_open", "The window"),
    a("save_file", "Save", C::Editor, "cmd-s", "doc_save", "Editor tabs"),
    a("save_all", "Save all", C::Editor, "alt-cmd-s", "doc_save", "Editor tabs"),
    a("recovered_files", "Show recovered files", C::Editor, "", "doc_recover", "Editor tabs"),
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
    a("diff_head", "Diff with HEAD", C::Files, "", "diff_file", "The Changes tab"),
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
    a("edit_ui", "Edit UI…", C::App, "", "set_focus", "Hot reload"),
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

    use gpui_kit::Keystroke;

    use super::*;

    fn repo_file(path: &str) -> String {
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join(path)).unwrap()
    }

    /// The text between `start` and the next `"`.
    fn quoted<'a>(line: &'a str, start: &str) -> Option<&'a str> {
        line.split_once(start)?.1.split('"').next()
    }

    /// `⇧⌘N`, as the core writes a shortcut, in keystroke syntax.
    fn from_glyphs(keys: &str) -> String {
        let named = [("⌃", "ctrl-"), ("⌥", "alt-"), ("⇧", "shift-"), ("⌘", "cmd-"), ("↩", "enter"), ("←", "left"), ("→", "right"), ("↑", "up"), ("↓", "down"), ("−", "-"), (r"\\", r"\")];
        named.iter().fold(keys.to_lowercase(), |keys, (glyph, name)| keys.replace(glyph, name))
    }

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

    /// Every action the core offers is here, under the same name. The looks Standard and Deckhand
    /// replaced are the only ones the new window drops.
    #[test]
    fn covers_the_core_registry() {
        let source = repo_file("src/core/ui_palette.odin");
        let rows: Vec<&str> = source.lines().map(str::trim).filter(|l| l.starts_with("{id = \"")).collect();
        assert!(rows.len() > 200, "found only {} rows in ui_palette.odin", rows.len());
        for row in rows {
            let id = quoted(row, "{id = \"").unwrap();
            if matches!(id, "look_study06" | "look_graphite") {
                assert_eq!(action(id), None);
                continue;
            }
            let ours = action(id).unwrap_or_else(|| panic!("ACTIONS lacks {id}"));
            if let Some(label) = quoted(row, ", label = \"") {
                assert_eq!(ours.label, label, "{id}");
            }
            let keys = quoted(row, ", keys = \"").map(from_glyphs);
            assert_eq!(ours.default_shortcut.map(str::to_string), keys, "{id}");
        }
    }

    #[test]
    fn commands_and_docs_sections_exist() {
        let commands = repo_file("src/core/command_table.odin");
        let guide = repo_file("docs/GUIDE.md");
        let headings: HashSet<&str> = guide.lines().filter(|l| l.starts_with("##")).map(|l| l.trim_start_matches('#').trim()).collect();
        for a in ACTIONS {
            if let Some(command) = a.command_type {
                assert!(commands.contains(&format!("{{type = \"{command}\"")), "{}: no command {command}", a.id);
            }
            assert!(headings.contains(a.docs_section), "{}: docs/GUIDE.md has no heading {:?}", a.id, a.docs_section);
        }
    }
}
