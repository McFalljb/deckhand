//! The command of an action as things are now, by the core's views. What the window does by itself isn't here (`does`, app.rs).

use std::path::{Path, PathBuf};

use deckhand_protocol::command::agents::ActionItemState;
use deckhand_protocol::command::desk::{FolderKind, LeftTab, PaneStep, SidebarSection, SidebarView, SortBy};
use deckhand_protocol::command::library::{ProposalRow, ToolScope};
use deckhand_protocol::command::{Command, CommandName};
use deckhand_protocol::error::ErrorCode;
use deckhand_protocol::id::{MachineId, PaneId, SessionId, SplitId, TabId};
use deckhand_protocol::settings::{NoticeSound, NotificationSettings, NotifyBy, NotifyWhen, Setting, TabKind};
use deckhand_protocol::text::Wall;
use deckhand_protocol::view::{DocView, HolderState, MachineRow, PaneLayout, PaneLeaf, PaneNode, SessionRow, SettingsView, SidebarFilter, TabRow, TabShows, Views};
use deckhand_protocol::which::OrAll;
use deckhand_terminal::TermFont;
use serde_json::{Value, json};

use crate::host::ProjectFiles;

/// Of a terminal's text, in points (`Setting::TerminalTextSize`).
const TEXT_PT: std::ops::RangeInclusive<u16> = 9..=28;

/// Actions that only move the keyboard: to a page, a dialog, a field.
const FOCUS: &[(&str, &str)] = &[
    ("palette", "palette"),
    ("new_menu", "picker:new"),
    ("new_chat", "picker:new_chat"),
    ("new_session", "picker:new_session"),
    ("new_session_flags", "picker:new_session_flags"),
    ("new_claude_tab_flags", "picker:new_claude_tab_flags"),
    ("new_codex_tab_flags", "picker:new_codex_tab_flags"),
    ("new_agy_tab_flags", "picker:new_agy_tab_flags"),
    ("new_copilot_tab_flags", "picker:new_copilot_tab_flags"),
    ("claude_default_flags", "settings:claude_default_flags"),
    ("codex_default_flags", "settings:codex_default_flags"),
    ("agy_default_flags", "settings:agy_default_flags"),
    ("copilot_default_flags", "settings:copilot_default_flags"),
    ("pi_default_flags", "settings:pi_default_flags"),
    ("machine_add", "settings:machine_add"),
    ("machines_settings", "settings:machines"),
    ("chats_dir", "settings:chats_dir"),
    ("home_dir", "settings:main_folder"),
    ("claude_account_add", "settings:claude_accounts"),
    ("codex_account_add", "settings:codex_accounts"),
    ("agy_account_add", "settings:agy_accounts"),
    ("ask_agent", "atlas:chat"),
    ("atlas_tab_chat", "atlas:chat"),
    ("atlas_tab_inbox", "atlas:inbox"),
    ("atlas_tab_memory", "atlas:memory"),
    ("atlas_tab_history_safety", "atlas:log"),
    ("atlas_tab_skills_rules", "settings_crew"),
    ("notifications", "notifications"),
    ("settings", "settings"),
    ("quick_settings", "settings"),
    ("shortcuts", "shortcuts"),
    ("show_projects", "picker:projects"),
    ("show_chats", "picker:chats"),
    ("usage_page", "usage"),
    ("add_project", "picker:add_project"),
    ("rename_project", "picker:rename_project"),
    ("open_folder", "picker:open_folder"),
    ("filter", "sidebar_filter"),
    ("open_file", "palette:open_file"),
    ("peek_next_needing_you", "fleet"),
    ("show_fleet", "fleet"),
    ("new_dry_dock", "dry_dock"),
    ("job_new", "jobs:new"),
    ("show_tool_library", "settings_tools"),
    ("show_project_settings", "settings:project_files"),
    ("search_project", "project_search"),
];

/// The actions that open a settings file of the project on screen, and that file in it.
pub const SETTINGS_FILES: [(&str, &str); 2] = [("edit_project_settings", ".pi/settings.json"), ("edit_claude_project_settings", ".claude/settings.json")];

/// What an action's command is made from.
#[derive(Clone, Copy)]
pub struct Now<'a> {
    pub views: &'a Views,
    /// The files that were there when they were looked up last.
    pub files: &'a ProjectFiles,
}

impl<'a> Now<'a> {
    pub fn session(self) -> Option<&'a SessionRow> {
        self.row(self.views.desk.as_ref()?.session?)
    }
    fn row(self, session: SessionId) -> Option<&'a SessionRow> {
        self.views.sessions.as_ref()?.0.get(&session)
    }
    pub fn may(self, command: CommandName) -> bool {
        self.views.actions.as_ref().is_some_and(|actions| actions.can.iter().any(|name| name.known() == Some(command)))
    }
    /// The Inspector takes the first open question of the session on screen, including Atlas over another session.
    pub fn can_answer(self) -> bool {
        let Some(desk) = &self.views.desk else { return false };
        let atlas = self.views.atlas.as_ref().filter(|_| desk.atlas_open).and_then(|atlas| atlas.session);
        let Some(session) = atlas.or(desk.session).and_then(|id| self.row(id)) else { return false };
        if let Some(machine) = session.session.machine
            && !self.machine(machine).is_some_and(|row| row.state == deckhand_protocol::view::MachineState::Online)
        {
            return false;
        }
        self.may(CommandName::ActionItemAnswer)
            && session.tabs.iter().filter_map(|id| self.views.tabs.as_ref()?.0.get(id)).any(|tab| {
                tab.session == session.session && matches!(&tab.shows, TabShows::Agent(agent) if agent.action_items.iter().flatten().any(|item| matches!(item.state, ActionItemState::Open(_))))
            })
    }
    /// A panel can point at a proposal, never supply its contents. As in Inbox, only the projects may change.
    pub fn proposal(self, command: &Command) -> Option<&'a ProposalRow> {
        let (id, scope) = match command {
            Command::ProposalApprove(approve) => (&approve.proposal, approve.scope.as_ref()),
            Command::ProposalDismiss(dismiss) => (&dismiss.proposal, None),
            _ => return None,
        };
        let atlas = self.views.atlas.as_ref().filter(|atlas| atlas.proposals_problem.is_none() && self.may(command.name()))?;
        let row = atlas.proposals.iter().find(|row| &row.proposal == id)?;
        if let Some(scope) = scope {
            let parts = |scope: &OrAll<ToolScope>| match scope {
                OrAll::All(_) => ToolScope { projects: None, folders: None, harnesses: None, models: None },
                OrAll::This(parts) => parts.clone(),
            };
            let (mut offered, mut chosen) = (parts(&row.scope), parts(scope));
            let was = offered.projects.take();
            match chosen.projects.take() {
                Some(projects) => {
                    let [project] = projects.as_slice() else { return None };
                    self.views.projects.as_ref()?.0.get(project).filter(|_| project.machine.is_none())?;
                }
                None => {
                    was?;
                }
            }
            if chosen != offered {
                return None;
            }
        }
        Some(row)
    }
    /// The one with the keyboard.
    pub fn tab(self) -> Option<&'a TabRow> {
        self.views.tabs.as_ref()?.0.get(&self.views.desk.as_ref()?.tab?)
    }
    pub fn machine(self, machine: MachineId) -> Option<&'a MachineRow> {
        self.views.workspaces.as_ref()?.machines.iter().find(|row| row.machine == machine)
    }
    fn is_atlas(self, session: SessionId) -> bool {
        self.views.atlas.as_ref().is_some_and(|atlas| atlas.session == Some(session))
    }
    /// The folder of the project on screen, if it is on this machine.
    pub fn project_root(self) -> Option<PathBuf> {
        let project = self.session().and_then(|session| session.project).or(self.views.desk.as_ref()?.project).filter(|project| project.machine.is_none())?;
        Some(self.views.projects.as_ref()?.0.get(&project)?.folder.as_str().into())
    }
    fn settings(self) -> Option<&'a SettingsView> {
        self.views.settings.as_ref()
    }
    /// The first setting of which `one` has something.
    pub fn setting<T>(self, one: impl Fn(&Setting) -> Option<T>) -> Option<T> {
        self.settings()?.settings.0.iter().find_map(one)
    }
    /// A file of the user's, in the session on screen or else Atlas's.
    pub fn open_file(self, path: &Path) -> Command {
        let session = self.session().map(|session| session.session).or_else(|| self.views.atlas.as_ref()?.session);
        command(json!({ "type": "file.open", "path": path, "session": session }))
    }
    /// The pane of the tab with the keyboard, and all of its tree.
    fn pane(self) -> Option<(&'a PaneLeaf, &'a PaneLayout)> {
        let tab = self.tab()?;
        let of = self.views.panes.as_ref()?.0.get(&tab.session)?;
        [Some(&of.main), of.files.as_ref()].into_iter().flatten().find_map(|layout| Some((leaves(layout).find(|leaf| leaf.tabs.contains(&tab.tab))?, layout)))
    }

    /// The switch behind an action is on.
    pub fn is_on(self, id: &str) -> Option<bool> {
        let settings = self.settings()?;
        let skips = |harness: &str| settings.choices.iter().any(|one| one.harness.as_str() == harness && one.project.is_none() && one.skips_permissions == Some(true));
        let claudes = || settings.usage_sources.iter().find(|one| one.harness.as_str() == "claude");
        Some(match id {
            "claude_skip_permissions" => skips("claude"),
            "codex_full_access" => skips("codex"),
            "claude_usage_statusline" => claudes()?.status_line,
            "claude_usage_background" => claudes()?.background,
            "atlas_learns" => settings.memory_on,
            "remote_machines" => settings.machines_on,
            "update_checks" => self.views.status.as_ref()?.update.checks,
            "agent_notify" => self.setting(|one| if let Setting::AtlasNotifications(on) = one { Some(*on) } else { None })?,
            "keep_sessions" => self.setting(|one| if let Setting::KeepSessions(on) = one { Some(*on) } else { None })?,
            "tidy_projects" => self.setting(|one| if let Setting::TidyProjects(on) = one { Some(*on) } else { None })?,
            "reduce_motion" => self.setting(|one| if let Setting::ReduceMotion(on) = one { Some(*on) } else { None })?,
            "dim_panes" => self.setting(|one| if let Setting::DimPanes(on) = one { Some(*on) } else { None })?,
            "bell_dock" => self.notifications()?.dock_badge?,
            "bell_finished" | "bell_waiting" | "bell_errors" | "bell_jobs" => self.notified(id.strip_prefix("bell_")?)?.bell,
            _ => return None,
        })
    }
    pub fn notifications(self) -> Option<NotificationSettings> {
        self.setting(|one| if let Setting::Notifications(all) = one { Some(all.clone()) } else { None })
    }
    fn notified(self, of: &str) -> Option<NotifyBy> {
        let all = self.notifications()?;
        match of {
            "finished" => all.finished,
            "waiting" => all.waiting,
            "errors" => all.errors,
            "jobs" => all.jobs,
            _ => None,
        }
    }
}

fn leaves(layout: &PaneLayout) -> impl Iterator<Item = &PaneLeaf> {
    layout.nodes.iter().filter_map(|node| if let PaneNode::Pane(leaf) = node { Some(leaf) } else { None })
}

/// A command, by its JSON, in which what is `null` isn't said.
///
/// # Panics
/// If the protocol has none like it: every action's is made in the tests.
pub fn command(mut json: Value) -> Command {
    if let Some(fields) = json.as_object_mut() {
        fields.retain(|_, value| !value.is_null());
    }
    serde_json::from_value(json.clone()).unwrap_or_else(|why| panic!("{json}: {why}"))
}

/// `None`: it does not apply now, or it has no command.
pub fn command_of(id: &str, now: Now) -> Option<Command> {
    json_of(id, now).map(command)
}

fn json_of(id: &str, now: Now) -> Option<Value> {
    if let Some((_, widget)) = FOCUS.iter().find(|(own, _)| *own == id) {
        return Some(json!({ "type": "view.focus", "widget": widget }));
    }
    let session = || now.session().map(|session| session.session);
    // (Atlas's own is no session that is closed or marked)
    let own_session = || session().filter(|session| !now.is_atlas(*session));
    let of_kind = |kind: TabKind| now.tab().filter(|tab| tab.shows.kind() == Some(kind)).map(|tab| tab.tab);
    let browser = || now.tab().and_then(|tab| if let TabShows::Browser(page) = &tab.shows { Some((tab.tab, page)) } else { None });
    let doc = || now.tab().and_then(|tab| if let TabShows::Doc(doc) = &tab.shows { Some((tab.tab, doc)) } else { None });
    let navigation = now.views.navigation.as_ref();
    let set = |name: &str, value: Value| Some(json!({ "type": "setting.set", "setting": { "name": name, "value": value } }));
    let all = || json!({ "all": true });
    let plain = |kind: &str| Some(json!({ "type": kind }));
    if let Some(numbered) = numbered(id, now) {
        return numbered;
    }
    match id {
        "new_shell_tab" => Some(json!({ "type": "shell.open", "session": session()? })),
        "new_claude_tab" | "new_codex_tab" | "new_agy_tab" | "new_copilot_tab" => {
            let harness = match id {
                "new_agy_tab" => "antigravity",
                _ => id.trim_start_matches("new_").trim_end_matches("_tab"),
            };
            Some(json!({ "type": "agent.start", "harness": harness, "place": { "kind": "tab", "session": session()? } }))
        }
        "new_browser_tab" => Some(json!({ "type": "browser.open", "url": "about:blank", "session": session()? })),
        "browser_back" | "browser_forward" | "browser_reload" => Some(json!({ "type": id.replace('_', "."), "tab": browser()?.0 })),
        "browser_external" => Some(json!({ "type": "browser.open_outside", "tab": browser()?.0 })),
        "browser_agent_stop" => browser().filter(|(_, page)| page.agent.is_some()).map(|(tab, _)| json!({ "type": "browser.stop_agent", "tab": tab })),
        "browser_zoom_in" | "browser_zoom_out" | "browser_zoom_reset" => Some(json!({ "type": "browser.zoom", "tab": browser()?.0, "step": id.trim_start_matches("browser_zoom_") })),
        "browser_devtools" => Some(json!({ "type": "browser.devtools", "tab": browser()?.0 })),
        "browser_agent_takeover" | "browser_agent_handback" => Some(json!({ "type": "browser.take_over", "tab": browser()?.0, "on": id == "browser_agent_takeover" })),
        "browser_open_popup" => {
            let (tab, page) = browser()?;
            Some(json!({ "type": "browser.answer_popup", "tab": tab, "ask": page.popup.as_ref()?.ask, "open": true }))
        }
        "browser_downloads" => Some(json!({ "type": "browser.download", "download": browser()?.1.downloads.iter().flatten().rfind(|one| one.done)?.download, "action": "reveal" })),
        "app_inspect" => Some(json!({ "type": "app.inspect", "tab": of_kind(TabKind::App)?, "on": true })),
        "close_tab" => {
            let tab = now.tab().filter(|tab| !tab.pinned)?;
            let is_main = now.row(tab.session).is_some_and(|session| session.main == Some(tab.tab));
            (!is_main).then(|| json!({ "type": "tab.close", "tab": tab.tab }))
        }
        "changes_open" => Some(json!({ "type": "changes.open", "session": session()? })),
        "restart_session" => {
            let main = now.session()?.main.filter(|main| now.views.tabs.as_ref().and_then(|tabs| tabs.0.get(main)).is_some_and(|tab| matches!(tab.shows, TabShows::Agent(_))))?;
            Some(json!({ "type": "agent.restart", "which": { "kind": "one", "agent": main } }))
        }
        "close_session" => Some(json!({ "type": "session.close", "session": own_session()? })),
        "mark_unread" => Some(json!({ "type": "session.mark_unread", "session": own_session()?, "tab": now.tab()?.tab, "unread": true })),
        "markdown_preview" => of_kind(TabKind::Markdown).map(|tab| json!({ "type": "doc.view_source", "tab": tab, "source": true })),
        "markdown_edit" => doc().filter(|(_, doc)| doc.view == DocView::Page).map(|(_, doc)| json!({ "type": "file.open", "path": doc.path })),
        "chat_instructions" => {
            let chats = now.settings()?.folders.iter().find(|one| one.folder == FolderKind::Chats)?;
            Some(serde_json::to_value(now.open_file(&Path::new(chats.path.as_str()).join("AGENTS.md"))).expect("it is JSON"))
        }
        "user_guide" => Some(json!({ "type": "doc.open_markdown", "session": session()? })),

        "show_sessions" | "show_jobs" => Some(json!({ "type": "view.left_tab", "tab": id.trim_start_matches("show_") })),
        "show_mods" | "atlas_tab_mods" => Some(json!({ "type": "view.left_tab", "tab": "plugins", "keep_layout": true })),
        "atlas_tab_jobs" => Some(json!({ "type": "view.left_tab", "tab": "all_jobs", "keep_layout": true })),
        "toggle_left" => Some(json!({ "type": "view.layout", "left_open": !navigation?.left_open })),
        "toggle_right" => Some(json!({ "type": "view.layout", "right_open": !navigation?.right_open })),
        // (a lost one is the update bar's to bring back, and one of another build is Deckhand's own question)
        "restart_session_holder" => now.views.status.as_ref().filter(|status| status.holder == HolderState::Connected).map(|_| json!({ "type": "holder.restart" })),
        "toggle_agent" => Some(json!({ "type": "atlas.show", "open": !now.views.desk.as_ref()?.atlas_open })),
        "attention_view" => {
            let (at, desk) = (navigation?, now.views.desk.as_ref()?);
            let shown = at.left_open && desk.left_tab == LeftTab::Sessions && at.sidebar == SidebarView::Attention;
            Some(json!({ "type": "view.sidebar", "view": if shown { "projects" } else { "attention" } }))
        }
        "quick_running" | "quick_waiting" | "quick_pinned" | "show_hidden" => {
            let (field, is): (_, fn(&SidebarFilter) -> bool) = match id {
                "quick_running" => ("running", |on| on.running),
                "quick_waiting" => ("waiting", |on| on.waiting),
                "quick_pinned" => ("pinned", |on| on.pinned),
                _ => ("show_hidden", |on| on.show_hidden),
            };
            Some(json!({ "type": "view.filter", field: !navigation?.filter.as_ref().is_some_and(is) }))
        }
        "clear_filter" => Some(json!({ "type": "view.filter", "text": "", "running": false, "waiting": false, "pinned": false })),
        "deck_view" => match session() {
            Some(_) => plain("session.show_none"),
            None => Some(json!({ "type": "session.focus", "session": sessions(now).first()? })),
        },

        "split_right" | "split_down" => session().map(|_| json!({ "type": "pane.split", "direction": id.trim_start_matches("split_"), "content": { "shell": {} } })),
        "close_pane" | "equalize_panes" | "zoom_pane" => {
            let (leaf, layout) = now.pane()?;
            (leaves(layout).count() > 1).then(|| match id {
                "close_pane" => json!({ "type": "pane.close", "pane": leaf.pane }),
                "equalize_panes" => json!({ "type": "pane.equalize", "session": session() }),
                _ => json!({ "type": "pane.zoom", "pane": leaf.pane, "zoom": layout.zoomed.is_none() }),
            })
        }
        "focus_pane_left" | "focus_pane_right" | "focus_pane_up" | "focus_pane_down" => {
            let (leaf, layout) = now.pane()?;
            Some(json!({ "type": "pane.focus", "pane": beside(layout, leaf.pane, step(id)?)? }))
        }
        "move_tab_left" | "move_tab_right" | "move_tab_up" | "move_tab_down" => {
            let ((leaf, layout), tab) = (now.pane()?, now.tab()?.tab);
            match beside(layout, leaf.pane, step(id)?) {
                Some(pane) => Some(json!({ "type": "tab.move", "tab": tab, "pane": pane })), // (after its last tab)
                // as a new pane there, when it is not alone in its own
                None if leaf.tabs.len() > 1 => Some(json!({ "type": "pane.split", "pane": leaf.pane, "direction": step(id)?, "content": { "move": tab } })),
                None => None,
            }
        }

        "look_warm" | "look_ghostty" | "look_standard" | "look_deckhand" => set("theme", id.trim_start_matches("look_").into()),
        "appearance_system" | "appearance_light" | "appearance_dark" => set("appearance", id.trim_start_matches("appearance_").into()),
        "text_small" | "text_medium" | "text_default" | "text_large" => set("text_size", id.trim_start_matches("text_").into()),
        "text_bigger" | "text_smaller" | "text_reset" => {
            let own = now.setting(|one| if let Setting::TerminalTextSize(size) = one { Some(*size) } else { None })?;
            let size = if own == 0 { f32::from(TermFont::default().size) as u16 } else { own };
            let size = match id {
                "text_reset" => return if own == 0 { None } else { set("terminal_text_size", 0.into()) },
                "text_bigger" => size + 1,
                _ => size - 1,
            };
            if TEXT_PT.contains(&size) { set("terminal_text_size", size.into()) } else { None }
        }
        "agent_notify" => set("atlas_notifications", (!now.is_on(id)?).into()),
        "keep_sessions" | "tidy_projects" | "reduce_motion" | "dim_panes" => set(id, (!now.is_on(id)?).into()),
        "claude_skip_permissions" | "codex_full_access" => {
            let harness = if id == "codex_full_access" { "codex" } else { "claude" };
            Some(json!({ "type": "agent.configure", "harness": harness, "set": { "kind": "skip_permissions", "on": !now.is_on(id)? }, "place": { "default": true } }))
        }
        "claude_usage_statusline" => Some(json!({ "type": "usage.set_sources", "harness": "claude", "status_line": !now.is_on(id)? })),
        "claude_usage_background" => Some(json!({ "type": "usage.set_sources", "harness": "claude", "background": !now.is_on(id)? })),
        "atlas_learns" => Some(json!({ "type": "memory.set_enabled", "on": !now.is_on(id)? })),
        "remote_machines" => Some(json!({ "type": "machine.set_enabled", "on": !now.is_on(id)? })),
        "update_checks" => Some(json!({ "type": "update.set_check", "on": !now.is_on(id)? })),
        "bell_dock" => set("notifications", json!({ "dock_badge": !now.is_on(id)? })),

        "next_needing_you" => plain("session.next_needing_you"),
        "prev_needing_you" => Some(json!({ "type": "session.next_needing_you", "back": true })),
        "mark_all_read" => plain("session.mark_all_read"),
        "rescan" => plain("project.rescan"),
        "refresh_usage" => plain("usage.refresh"),
        "refresh_shell_env" => plain("setup.refresh_shell_env"),
        "copy_control_token" => plain("token.copy_control"),
        "check_updates" => plain("update.check"),
        "update_install" => plain("update.install"),
        "restart_without_mods" => Some(json!({ "type": "plugin.pause_all", "paused": true })),
        "agent_model" => plain("atlas.pick_model"),
        "reload_all_pi" => Some(json!({ "type": "agent.reload", "which": { "kind": "all", "harness": "pi" } })),
        "restart_updated_pi" => Some(json!({ "type": "agent.restart", "which": { "kind": "changed", "harness": "pi", "offer": "version" } })),
        "restart_changed_claude" => Some(json!({ "type": "agent.restart", "which": { "kind": "changed", "harness": "claude", "offer": "files" } })),
        "restart_updated_claude" => Some(json!({ "type": "agent.restart", "which": { "kind": "changed", "harness": "claude", "offer": "version" } })),
        "restart_all_claude" => Some(json!({ "type": "agent.restart", "which": { "kind": "all", "harness": "claude" } })),
        "jobs_pause_all" => Some(json!({ "type": "job.pause", "which": all() })),
        "jobs_resume_all" => Some(json!({ "type": "job.resume", "which": all() })),
        "jobs_stop_all" => Some(json!({ "type": "job.stop", "which": all() })),
        "notifications_read" => Some(json!({ "type": "notice.mark_read", "which": all() })),
        "notifications_clear" => plain("notice.clear"),
        "setup" => Some(json!({ "type": "setup.open", "open": true })),
        "claude_held_send" | "claude_held_drop" => {
            let tab = now.tab()?;
            let TabShows::Agent(agent) = &tab.shows else { return None };
            let action = if id == "claude_held_send" { "send_first" } else { "drop_all" };
            agent.held.as_ref().filter(|held| !held.is_empty())?;
            Some(json!({ "type": "agent.held", "agent": agent.agent, "action": action, "revision": agent.held_revision? }))
        }
        "chats_dir_default" => Some(json!({ "type": "folder.set", "folder": "chats" })),
        "files_toggle_ignored" => Some(json!({ "type": "file_tree.hide_ignored", "hide": !now.views.file_tree.as_ref()?.hide_ignored })),
        "diff_head" => doc().filter(|(_, doc)| matches!(doc.view, DocView::Editor | DocView::Page)).map(|(tab, _)| json!({ "type": "changes.diff_file", "tab": tab, "with": "head" })),
        "edit_project_settings" | "edit_claude_project_settings" => {
            // (what was found in another project says nothing of this one)
            let root = now.project_root().filter(|root| now.files.root.as_ref() == Some(root))?;
            let at = SETTINGS_FILES.iter().position(|(own, _)| *own == id)?;
            now.files.there[at].then(|| json!({ "type": "file.show", "path": root.join(SETTINGS_FILES[at].1) }))
        }
        "pin_project" | "unpin_project" | "hide_project" => {
            let project = now.views.projects.as_ref()?.0.get(&now.views.desk.as_ref()?.project?)?;
            keep(id, json!({ "kind": "project", "project": project.project }), project.pinned.is_some(), project.hidden)
        }
        "pin_session" | "unpin_session" | "hide_session" => {
            let session = now.session().filter(|session| session.session.machine.is_none())?;
            keep(id, json!({ "kind": "session", "session": session.session }), session.pinned.is_some(), session.hidden)
        }
        "sort_projects" | "sort_sessions" | "sort_chats" => {
            let section = match id {
                "sort_projects" => SidebarSection::Projects,
                "sort_sessions" => SidebarSection::Sessions,
                _ => SidebarSection::Chats,
            };
            let by = navigation?.sort.get(&section).copied().unwrap_or(SortBy::Recent);
            Some(json!({ "type": "view.sort", "section": section, "by": after(&[SortBy::Recent, SortBy::Name, SortBy::Created, SortBy::Attention], by) }))
        }
        "quit_stop_sessions" => Some(json!({ "type": "quit", "stop_sessions": true })),
        _ => bell(id.strip_prefix("bell_")?, now),
    }
}

fn step(id: &str) -> Option<PaneStep> {
    Some(match id.rsplit_once('_')?.1 {
        "left" => PaneStep::Left,
        "right" => PaneStep::Right,
        "up" => PaneStep::Up,
        "down" => PaneStep::Down,
        _ => return None,
    })
}

/// `finished`, `os_finished`, `sound_finished`: whether that rings, how, and with what.
fn bell(id: &str, now: Now) -> Option<Value> {
    use NoticeSound as S;
    let (field, kind) = id.split_once('_').unwrap_or(("bell", id));
    let mut by = now.notified(kind)?;
    match field {
        "bell" => by.bell = !by.bell,
        "os" => by.system = after(&[NotifyWhen::Never, NotifyWhen::Background, NotifyWhen::Always], by.system),
        _ => by.sound = after(&[S::None, S::Tink, S::Glass, S::Pop, S::Ping, S::Purr, S::Hero, S::Bottle, S::Basso], by.sound),
    }
    Some(json!({ "type": "setting.set", "setting": { "name": "notifications", "value": { kind: by } } }))
}

/// Pins, unpins or hides it, unless it is that already.
fn keep(id: &str, what: Value, pinned: bool, hidden: bool) -> Option<Value> {
    let (command, field, to, is) = match id.split_once('_')?.0 {
        "hide" => ("session.hide", "hidden", true, hidden),
        verb => ("session.pin", "pinned", verb == "pin", pinned),
    };
    (is != to).then(|| json!({ "type": command, "what": what, field: to }))
}

/// The one that follows `now`, around.
fn after<T: Copy + PartialEq>(all: &[T], now: T) -> T {
    let at = all.iter().position(|one| *one == now).map_or(0, |at| at + 1);
    all[at % all.len()]
}

/// Tabs by place, sessions by place and by when they were last used. `None`: not one of them.
fn numbered(id: &str, now: Now) -> Option<Option<Value>> {
    let focus_tab = |tab: TabId| json!({ "type": "tab.focus", "tab": tab });
    let focus_session = |session: SessionId| json!({ "type": "session.focus", "session": session });
    fn step<T: Copy + PartialEq>(all: &[T], at: Option<T>, back: bool) -> Option<T> {
        let to = match all.iter().position(|one| Some(*one) == at) {
            Some(i) => *all.get((i + if back { all.len() - 1 } else { 1 }) % all.len())?,
            None => *all.first()?,
        };
        (Some(to) != at).then_some(to)
    }
    let place = |prefix: &str| id.strip_prefix(prefix)?.parse::<usize>().ok()?.checked_sub(1);
    if let Some(i) = place("tab_") {
        return Some(now.pane().and_then(|(leaf, _)| leaf.tabs.get(i).copied()).map(focus_tab));
    }
    if let Some(i) = place("session_") {
        return Some(sessions(now).get(i).copied().map(focus_session));
    }
    let current = now.views.desk.as_ref().and_then(|desk| desk.session);
    Some(match id {
        "next_tab" | "prev_tab" => now.pane().and_then(|(leaf, _)| step(&leaf.tabs, now.tab().map(|tab| tab.tab), id == "prev_tab")).map(focus_tab),
        "next_session" | "prev_session" => step(&sessions(now), current, id == "prev_session").map(focus_session),
        "recent_session" | "least_recent_session" => {
            let others = rows(now).filter(|session| Some(session.session) != current).map(|session| (session.used, session.session));
            let found = if id == "recent_session" { others.max() } else { others.min() };
            found.map(|(_, session)| focus_session(session))
        }
        _ => return None,
    })
}

/// This machine's, but Atlas's.
fn rows<'a>(now: Now<'a>) -> impl Iterator<Item = &'a SessionRow> {
    now.views.sessions.iter().flat_map(|all| all.0.values()).filter(move |session| session.session.machine.is_none() && !session.hidden && !now.is_atlas(session.session))
}

/// ...in the left column's order: what is pinned first.
fn sessions(now: Now) -> Vec<SessionId> {
    let mut rows: Vec<_> = rows(now).collect();
    let by = now.views.navigation.as_ref().and_then(|at| at.sort.get(&SidebarSection::Open)).copied().unwrap_or(SortBy::Recent);
    let newest = |at: Option<Wall>| std::cmp::Reverse(at);
    match by {
        SortBy::Recent => rows.sort_by_key(|row| newest(row.used)),
        SortBy::Created => rows.sort_by_key(|row| newest(Some(row.created))),
        SortBy::Name => rows.sort_by_key(|row| row.title.as_str().to_lowercase()),
        SortBy::Attention => rows.sort_by_key(|row| (row.mark as u8, newest(row.used))),
    }
    rows.sort_by_key(|row| row.pinned.unwrap_or(u32::MAX));
    rows.into_iter().map(|row| row.session).collect()
}

/// The pane right behind the edge that way: of several, the one at this one's middle.
fn beside(layout: &PaneLayout, pane: PaneId, to: PaneStep) -> Option<PaneId> {
    // (each: from the left and the top to the right and the bottom, of 1; of a split what is left for its next one)
    type Room = [f64; 4];
    let mut splits: Vec<(SplitId, bool, Room, f64, bool)> = vec![];
    let mut panes: Vec<(PaneId, Room)> = vec![];
    for node in &layout.nodes {
        let within = match node {
            PaneNode::Pane(leaf) => leaf.within,
            PaneNode::Split(split) => split.within,
        };
        let mut room = [0., 0., 1., 1.];
        if let Some((_, across, whole, share, is_first)) = splits.iter_mut().find(|(split, ..)| Some(*split) == within) {
            room = *whole;
            let (from, to) = if *across { (0, 2) } else { (1, 3) };
            let line = whole[from] + (whole[to] - whole[from]) * *share;
            room[if *is_first { to } else { from }] = line;
            *is_first = false;
        }
        match node {
            PaneNode::Pane(leaf) => panes.push((leaf.pane, room)),
            PaneNode::Split(split) => splits.push((split.split, split.side_by_side, room, f64::from(split.per_mille) / 1000., true)),
        }
    }
    let own = panes.iter().find(|(one, _)| *one == pane)?.1;
    // (the edge that is left, that of the other one behind it, and from where to where they are beside each other)
    let (edge, near, from, until) = match to {
        PaneStep::Left => (0, 2, 1, 3),
        PaneStep::Right => (2, 0, 1, 3),
        PaneStep::Up => (1, 3, 0, 2),
        PaneStep::Down => (3, 1, 0, 2),
        PaneStep::Next | PaneStep::Previous => return None,
    };
    let middle = (own[from] + own[until]) / 2.;
    let behind = |(one, room): &&(PaneId, Room)| *one != pane && (room[near] - own[edge]).abs() < 1e-9 && room[from] < middle && middle <= room[until] + 1e-9;
    panes.iter().find(behind).map(|(one, _)| *one)
}

/// Why no script has an action send this, or itself: the user's own word, and what the window says for itself.
pub fn refused(command: &Command) -> Option<deckhand_protocol::error::Refusal> {
    deckhand_shell::is_never_a_scripts(command.name())
        .then(|| deckhand_protocol::error::Refusal::new(ErrorCode::UserOnly, format!("No script may have Deckhand do `{}`: only you can, here.", command.name().as_str())))
}

#[cfg(test)]
mod tests {
    use deckhand_kit::ACTIONS;

    use super::*;

    /// A desk on which nearly every action does something: three sessions, and in the first one two panes beside each other. The tab
    /// with the keyboard is of this `kind`.
    fn desk(shows: Value) -> Views {
        let session = |id: &str, more: Value| {
            let mut row =
                json!({ "session": id, "title": id, "mark": "quiet", "unseen": false, "placement": "host", "missing": false, "hidden": false, "tabs": [], "created": 1, "unsent_comments": 0 });
            row.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            row
        };
        let tab =
            |id: &str, shows: Value| json!({ "tab": id, "session": "ses_1", "title": id, "mark": "quiet", "unseen": false, "placement": "host", "preview": false, "pinned": false, "shows": shows });
        let shell = json!({ "kind": "shell", "state": "running" });
        let agent = json!({ "kind": "agent", "agent": "agt_1", "held": [], "held_revision": 4 });
        let on = |name: &str, value: Value| json!({ "name": name, "value": value });
        let views = json!({
            "desk": { "atlas_open": false, "left_tab": "sessions", "session": "ses_1", "tab": "tab_2", "project": "prj_1" },
            "navigation": { "left_open": true, "right_open": false, "left_width": 1, "right_width": 1, "drawer_width": 1, "drawer_pinned": false, "sidebar": "projects", "folded": [], "sort": { "chats": "attention" } },
            "projects": { "prj_1": { "project": "prj_1", "name": "p", "folder": "/p", "repository": true, "mark": "quiet", "unseen": false, "missing": false, "temporary": false, "hidden": false } },
            "sessions": {
                "ses_1": session("ses_1", json!({ "project": "prj_1", "main": "tab_9", "pinned": 0, "used": 5 })),
                "ses_2": session("ses_2", json!({ "used": 9 })), "ses_3": session("ses_3", json!({ "used": 7 })), "ses_4": session("ses_4", json!({ "used": 99 })),
            },
            "tabs": { "tab_1": tab("tab_1", shell.clone()), "tab_2": tab("tab_2", shows), "tab_3": tab("tab_3", shell), "tab_9": tab("tab_9", agent) },
            "panes": { "ses_1": { "main": { "focused": "pane_1", "nodes": [
                { "kind": "split", "split": "split_1", "side_by_side": true, "per_mille": 600 },
                { "kind": "pane", "pane": "pane_1", "within": "split_1", "tabs": ["tab_1", "tab_2", "tab_3"], "active": "tab_2" },
                { "kind": "split", "split": "split_2", "within": "split_1", "side_by_side": false, "per_mille": 300 },
                { "kind": "pane", "pane": "pane_2", "within": "split_2", "tabs": ["tab_9"], "active": "tab_9" },
                { "kind": "pane", "pane": "pane_3", "within": "split_2", "tabs": [] },
            ] } } },
            "atlas": { "name": "Atlas", "open": false, "mark": "quiet", "unread": 0, "proposals": [], "memory_indexing": false, "session": "ses_4" },
            "file_tree": null,
            "status": { "version": "1", "holder": "connected", "offers": [], "update": { "state": "up_to_date", "checks": true, "later": false, "signed": true } },
            "settings": {
                "settings": [
                    on("terminal_text_size", 14.into()), on("keep_sessions", true.into()), on("tidy_projects", true.into()), on("dim_panes", false.into()), on("reduce_motion", false.into()),
                    on("atlas_notifications", true.into()),
                    on("notifications", json!({ "dock_badge": true, "waiting": { "bell": true, "system": "always", "sound": "basso" }, "finished": { "bell": false, "system": "never", "sound": "none" } })),
                ],
                "policy": { "level": "balanced", "names": {}, "within": [], "unread": [] }, "accounts": [], "extensions": [], "remote_panels": [], "memory_links": [],
                "choices": [{ "harness": "codex", "skips_permissions": true, "used_here": false, "flag_count": 0 }], "folders": [{ "folder": "chats", "path": "/chats", "chosen": false }],
                "usage_sources": [{ "harness": "claude", "status_line": true, "background": false }], "web": { "on": false, "listening": false, "browsers": [] }, "reachable": false,
                "machines_on": false, "memory_on": true, "memory_days": 0, "plugins_on": false, "plugins_paused": false, "plugins_hide_rows": false, "setup_done": true
            },
        });
        let views: serde_json::Map<_, _> = views.as_object().unwrap().iter().filter(|(_, view)| !view.is_null()).map(|(name, view)| (name.clone(), view.clone())).collect();
        serde_json::from_value(Value::Object(views)).unwrap()
    }
    fn json_now(id: &str, views: &Views, files: &ProjectFiles) -> Option<Value> {
        command_of(id, Now { views, files }).map(|command| serde_json::to_value(command).unwrap())
    }

    #[test]
    fn an_action_is_the_command_for_what_is_on_screen() {
        let views = desk(json!({ "kind": "shell", "state": "running" }));
        let files = ProjectFiles { root: Some("/p".into()), there: [true, false] };
        let set = |name: &str, value: Value| json!({ "type": "setting.set", "setting": { "name": name, "value": value } });
        let agent = |harness: &str| json!({ "type": "agent.start", "harness": harness, "place": { "kind": "tab", "session": "ses_1" } });
        for (id, command) in [
            ("new_claude_tab", agent("claude")),
            ("new_codex_tab", agent("codex")),
            ("new_agy_tab", agent("antigravity")),
            ("new_copilot_tab", agent("copilot")),
            ("next_tab", json!({ "type": "tab.focus", "tab": "tab_3" })),
            ("tab_1", json!({ "type": "tab.focus", "tab": "tab_1" })),
            ("next_session", json!({ "type": "session.focus", "session": "ses_2" })),
            ("prev_session", json!({ "type": "session.focus", "session": "ses_3" })),
            ("recent_session", json!({ "type": "session.focus", "session": "ses_2" })),
            ("least_recent_session", json!({ "type": "session.focus", "session": "ses_3" })),
            ("close_tab", json!({ "type": "tab.close", "tab": "tab_2" })),
            ("toggle_left", json!({ "type": "view.layout", "left_open": false })),
            ("toggle_agent", json!({ "type": "atlas.show", "open": true })),
            // (the lower one of the two behind that edge is at this one's middle)
            ("move_tab_right", json!({ "type": "tab.move", "tab": "tab_2", "pane": "pane_3" })),
            ("move_tab_left", json!({ "type": "pane.split", "pane": "pane_1", "direction": "left", "content": { "move": "tab_2" } })),
            ("focus_pane_right", json!({ "type": "pane.focus", "pane": "pane_3" })),
            ("zoom_pane", json!({ "type": "pane.zoom", "pane": "pane_1", "zoom": true })),
            ("restart_session", json!({ "type": "agent.restart", "which": { "kind": "one", "agent": "tab_9" } })),
            ("keep_sessions", set("keep_sessions", false.into())),
            ("codex_full_access", json!({ "type": "agent.configure", "harness": "codex", "set": { "kind": "skip_permissions", "on": false }, "place": { "default": true } })),
            ("dim_panes", set("dim_panes", true.into())),
            ("bell_os_waiting", set("notifications", json!({ "waiting": { "bell": true, "system": "never", "sound": "basso" } }))),
            ("bell_waiting", set("notifications", json!({ "waiting": { "bell": false, "system": "always", "sound": "basso" } }))),
            ("bell_sound_waiting", set("notifications", json!({ "waiting": { "bell": true, "system": "always", "sound": "none" } }))),
            ("sort_chats", json!({ "type": "view.sort", "section": "chats", "by": "recent" })),
            ("unpin_session", json!({ "type": "session.pin", "what": { "kind": "session", "session": "ses_1" }, "pinned": false })),
            ("text_bigger", set("terminal_text_size", 15.into())),
            ("quick_waiting", json!({ "type": "view.filter", "waiting": true })),
            ("jobs_stop_all", json!({ "type": "job.stop", "which": { "all": true } })),
            ("claude_usage_background", json!({ "type": "usage.set_sources", "harness": "claude", "background": true })),
            // pages of Settings: the left column has none of these
            ("show_tool_library", json!({ "type": "view.focus", "widget": "settings_tools" })),
            ("show_project_settings", json!({ "type": "view.focus", "widget": "settings:project_files" })),
            ("chat_instructions", json!({ "type": "file.open", "path": Path::new("/chats").join("AGENTS.md"), "session": "ses_1" })),
            ("restart_session_holder", json!({ "type": "holder.restart" })),
            ("edit_project_settings", json!({ "type": "file.show", "path": Path::new("/p").join(".pi/settings.json") })),
        ] {
            assert_eq!(json_now(id, &views, &files), Some(command), "{id}");
        }
        for id in ["tab_10", "session_7", "pin_session", "markdown_edit", "app_inspect", "browser_back", "focus_pane_left", "edit_claude_project_settings", "claude_held_send"] {
            assert_eq!(json_now(id, &views, &files), None, "{id}: there is none");
        }
        let nothing: Views = serde_json::from_value(json!({})).unwrap();
        for id in ["close_tab", "next_tab", "new_shell_tab", "text_bigger", "zoom_pane", "toggle_left", "edit_project_settings"] {
            assert_eq!(json_now(id, &nothing, &files), None, "{id}: before the core said anything");
        }
        let mut views = views;
        for holder in [HolderState::Lost, HolderState::FromAnotherBuild, HolderState::Connecting] {
            views.status.as_mut().unwrap().holder = holder;
            assert_eq!(json_now("restart_session_holder", &views, &files), None, "{holder:?}");
        }
        // the first tab of a session closes with that
        views.desk.as_mut().unwrap().tab = Some("tab_9".parse().unwrap());
        assert_eq!(json_now("close_tab", &views, &files), None);
    }

    #[test]
    fn actions_that_need_local_context_or_consent_never_become_plain_commands() {
        let views = desk(json!({ "kind": "doc", "view": "editor", "path": "/p/unselected" }));
        let files = ProjectFiles::default();
        for id in ["confirm_pending", "cancel_pending", "atlas_inbox_approve", "atlas_inbox_dismiss", "atlas_inbox_dismiss_once", "answer_action_item", "files_reveal_finder", "settings_refresh"] {
            assert!(json_now(id, &views, &files).is_none(), "{id}");
        }
    }

    #[test]
    fn inbox_scope_can_only_change_projects_and_requires_the_cores_permission() {
        let mut views = desk(json!({ "kind": "shell", "state": "running" }));
        let files = ProjectFiles::default();
        let proposal = json!({ "proposal": "prop_1", "kind": "skill", "summary": "Lint", "at": 1, "scope": {"projects": ["prj_2"], "harnesses": ["claude"]} });
        views.atlas.as_mut().unwrap().proposals = serde_json::from_value(json!([proposal])).unwrap();
        let approve = |scope| command(json!({ "type": "proposal.approve", "proposal": "prop_1", "scope": scope }));
        let valid = approve(json!({"harnesses": ["claude"], "projects": ["prj_1"]}));
        assert!(Now { views: &views, files: &files }.proposal(&valid).is_none());
        views.actions = Some(serde_json::from_value(json!({ "can": ["proposal.approve"] })).unwrap());
        let now = Now { views: &views, files: &files };
        assert_eq!(now.proposal(&valid).unwrap().summary.as_str(), "Lint");
        for scope in [json!({"all": true}), json!({"harnesses": ["pi"]}), json!({"projects": ["prj_9"], "harnesses": ["claude"]})] {
            assert!(now.proposal(&approve(scope)).is_none());
        }
        assert!(now.proposal(&command(json!({"type": "proposal.dismiss", "proposal": "prop_1"}))).is_none());
    }

    // `command` panics at one that the protocol doesn't have, and the kit says what each is called.
    #[test]
    fn every_actions_command_is_one_the_core_has() {
        let files = ProjectFiles { root: Some("/p".into()), there: [true; 2] };
        let popup = json!({ "ask": "ask_1", "url": "https://b.test" });
        let kinds = [
            json!({ "kind": "browser", "url": "https://a.test", "loading": false, "page": "open", "private_page": false, "per_cent_zoom": 100, "agent": "agt_1", "popup": popup,
                "downloads": [{ "download": "dl_1", "name": "a", "received": 1, "done": true }] }),
            json!({ "kind": "agent", "agent": "agt_1", "held": [{ "at": 1, "text": "x", "from": { "kind": "user_here" }, "maybe_there": false }], "held_revision": 4 }),
            json!({ "kind": "shell", "state": "running" }),
            json!({ "kind": "app", "state": "running", "argv": [], "inspected": false }),
            json!({ "kind": "doc", "view": "page", "path": "/p/a.md" }),
            json!({ "kind": "doc", "view": "editor", "path": "/p/a.txt" }),
        ];
        // Reach the last numbered entries and both sides of each split, pin and notification switch.
        let mut more = serde_json::to_value(desk(json!({ "kind": "shell", "state": "running" }))).unwrap();
        for n in 5..=7 {
            let id = format!("ses_{n}");
            let mut row = more["sessions"]["ses_2"].clone();
            row["session"] = json!(id);
            more["sessions"][id] = row;
        }
        more["sessions"]["ses_1"].as_object_mut().unwrap().remove("pinned");
        more["projects"]["prj_1"]["pinned"] = json!(0);
        more["file_tree"] = json!({ "root": "/p", "checkouts": [], "expanded": [], "hide_ignored": false, "filter": "", "page": 0,
            "tree": { "rows": [], "pages": 1, "loading": false }, "changes": [], "loading": false, "outline": [] });
        for setting in more["settings"]["settings"].as_array_mut().unwrap() {
            if setting["name"] == "notifications" {
                for kind in ["errors", "jobs"] {
                    setting["value"][kind] = setting["value"]["waiting"].clone();
                }
            }
        }
        for n in 4..=11 {
            let id = format!("tab_{n}");
            more["tabs"][&id] = more["tabs"]["tab_1"].clone();
            more["tabs"][&id]["tab"] = json!(id);
        }
        let panes = &mut more["panes"]["ses_1"]["main"]["nodes"];
        panes[1]["tabs"] = json!(["tab_1", "tab_2", "tab_3", "tab_4", "tab_5", "tab_6", "tab_7", "tab_8", "tab_11"]);
        panes[4]["tabs"] = json!(["tab_10"]);
        panes[4]["active"] = json!("tab_10");
        let extra = ["tab_2", "tab_9", "tab_10"].map(|tab| {
            more["desk"]["tab"] = json!(tab);
            serde_json::from_value::<Views>(more.clone()).unwrap()
        });
        let mut made = std::collections::BTreeSet::new();
        for views in kinds.into_iter().map(desk).chain(extra) {
            for action in ACTIONS {
                let Some(command) = command_of(action.id, Now { views: &views, files: &files }) else { continue };
                // (a tab goes on past the last pane as a pane of its own)
                let goes_on = action.id.starts_with("move_tab_") && command.name().as_str() == "pane.split";
                if let Some(named) = action.command_type.filter(|_| !goes_on) {
                    assert_eq!(command.name().as_str(), named, "{}", action.id);
                }
                made.insert(action.id);
            }
        }
        let local = include_str!("app.rs").split_once("fn does(").unwrap().1.split_once("fn act(").unwrap().0;
        for (key, id) in [("escape", "cancel_pending"), ("enter", "confirm_pending"), ("space", "confirm_pending")] {
            let action = crate::protected::pending_action(key).expect("a fixed, protected key");
            assert_eq!(action.id, id);
            made.insert(action.id);
        }
        let mut missing = std::collections::BTreeSet::new();
        for action in ACTIONS {
            let id = action.id;
            let in_match = local
                .lines()
                .filter_map(|line| line.trim().split_once(" => "))
                .any(|(arm, _)| arm.split(" if ").next().unwrap().split(" | ").any(|pattern| pattern.strip_prefix('"').and_then(|s| s.strip_suffix('"')) == Some(id)));
            if in_match || deckhand_kit::CodeCommand::of(id).is_some() || crate::host::UserFiles::has(id) {
                made.insert(id);
            } else if !made.contains(id) {
                missing.insert(id);
            }
        }
        // Not passes: these stay open in the parity gate. Only separate_core is explicitly inactive in v1.
        let open = ["attach_window", "detach_window", "separate_core", "use_previous_core"];
        assert_eq!(missing, open.into_iter().collect());
        assert_eq!(made.len() + missing.len(), ACTIONS.len());
        assert!(["browser_downloads", "browser_open_popup", "claude_held_drop", "app_inspect", "markdown_edit", "diff_head"].iter().all(|id| made.contains(id)), "{made:?}");
    }

    // ⌘K runs its rows as a script does: one that a script may not send only says no. Who drives a page is the user's to say, so
    // these two have no use there. (The palette isn't on the core's views yet: whoever moves it takes them out.)
    #[test]
    fn of_the_palettes_rows_only_who_drives_a_page_is_refused() {
        let model = include_str!("../defaults/panels/overlays/model.js");
        let rows = model.split_once("export const COMMANDS = {").and_then(|(_, rest)| rest.split_once("\n};")).expect("the palette's rows").0;
        let rows: Vec<&str> = rows.split(": \"").filter_map(|before| before.rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_').next()).filter(|id| deckhand_kit::action(id).is_some()).collect();
        assert!(rows.len() > 150, "{rows:?}");
        let views = desk(json!({ "kind": "browser", "url": "https://a.test", "loading": false, "page": "open", "private_page": false, "per_cent_zoom": 100, "agent": "agt_1" }));
        let (files, mut refused) = (ProjectFiles::default(), vec![]);
        for id in rows {
            if command_of(id, Now { views: &views, files: &files }).is_some_and(|command| super::refused(&command).is_some()) {
                refused.push(id);
            }
        }
        assert_eq!(refused, ["browser_agent_takeover", "browser_agent_handback"]);
    }

    #[test]
    fn code_grows_and_shrinks_from_every_size() {
        let files = ProjectFiles::default();
        for (from, up, down) in [
            (9, Some(10), None),
            (14, Some(15), Some(13)),
            (28, None, Some(27)),
            (0, Some(TermFont::default().size.into()).map(|size: f32| size as u16 + 1), Some(f32::from(TermFont::default().size) as u16 - 1)),
        ] {
            let mut views = desk(json!({ "kind": "shell", "state": "running" }));
            views.settings.as_mut().unwrap().settings.0[0] = Setting::TerminalTextSize(from);
            let to = |id| json_now(id, &views, &files).map(|command| command["setting"]["value"].as_u64().unwrap() as u16);
            assert_eq!((to("text_bigger"), to("text_smaller"), to("text_reset")), (up, down, (from != 0).then_some(0)), "{from}");
        }
    }
}
