package core

// Quick switch in a browser has no window action table. These are data only:
// ordinary command arguments with no authority, tokens, default flags or local
// paths. The originating link must still pass the command's normal checks.
import "core:fmt"
import "core:strings"

ui_palette_allowed :: proc(id: string) -> bool {
	spec := command_spec(id)
	return spec != nil && who_allows(.UI, spec.who) && web_may_run(id, spec.who)
}

ui_palette_actions :: proc(out: ^strings.Builder, s: ^State) {
	strings.write_string(out, `{"allowed":{`)
	// Commands with a per-machine or per-case argument supplied by the row.
	for id, i in ([]string{"machine_connect", "machine_login", "machine_install", "machine_linger", "machine_open_page", "machine_remove", "add_project", "atlas_investigate", "new_app_tab"}) {
		if i != 0 do strings.write_byte(out, ',')
		json_quote(out, id)
		uv_b(out, ":", ui_palette_allowed(id))
	}
	strings.write_string(out, `},"items":[`)
	items := strings.builder_make(context.temp_allocator)
	b := &items
	row :: proc(b: ^strings.Builder, id, title: string, cmd: Command, enabled := true, keys := "", reason := "") {
		if len(strings.to_string(b^)) > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, id)
		uv_s(b, `,"title":`, title != "" ? title : setting_action_label(id))
		if keys != "" do uv_s(b, `,"shortcut":`, keys)
		if cmd == nil {
			assert(reason != "")
			uv_s(b, `,"reason":`, reason)
		} else if !ui_palette_allowed(command_type(cmd)) {
			uv_s(b, `,"reason":`, command_type(cmd))
		} else {
			if focus, jumps := cmd.(Set_Focus); jumps && strings.has_prefix(focus.widget, "settings:") {
				if target := setting_by_id(strings.trim_prefix(focus.widget, "settings:")); target != nil && !ui_palette_allowed(target.command) {
					uv_b(b, `,"local_edit":`, true)
				}
			}
			strings.write_string(b, `,"command":`)
			strings.write_string(b, command_wire_json(cmd))
			uv_b(b, `,"enabled":`, enabled)
			strings.write_byte(b, '}')
			return
		}
		strings.write_string(b, `,"enabled":false}`)
	}
	st := &s.settings
	cs: ^Open_Session
	open := make([dynamic]u64, context.temp_allocator)
	recent, least: ^Open_Session
	for &os in s.open_sessions {
		if os.id == s.current_session do cs = &os
		if os.home || files_ad_hoc(&os) do continue
		append(&open, os.id)
		if os.id != s.current_session {
			if recent == nil || os.shown_at > recent.shown_at do recent = &os
			if least == nil || os.shown_at < least.shown_at do least = &os
		}
	}
	sid, pid := s.current_session, s.selected_project
	tab := session_focused_tab(cs)
	tid := session_focused_id(cs)
	pane := cs != nil ? cs.focused_pane : 0
	pi := cs != nil && !cs.home ? cs.pi_session_id : ""
	browser := tab != nil && tab_kind_name(tab.kind) == "browser"
	held, markdown, source := false, false, false
	save: Doc_Save
	if tab != nil {
		if et, ok := tab.kind.(Editor_Tab); ok && et.view == .File {
			for &d in s.docs do if d.path == et.path && !d.readonly && !d.conflict && !d.missing {
				save = {doc_id = u64(d.id), rev = d.rev}
				break
			}
		}
		if ct, ok := tab.kind.(Claude_Tab); ok do held = len(ct.held) != 0
		if mt, ok := tab.kind.(Markdown_Tab); ok do markdown, source = true, mt.source
	}
	row(b, "confirm_pending", "Confirm pending prompt", nil, reason = "Protected confirmation")
	row(b, "cancel_pending", "Cancel pending prompt", nil, reason = "Protected confirmation")
	row(b, "new_chat", "New chat", Set_Focus{"picker:new_chat"}, keys = "⌘N")
	row(b, "new_session", "New session", Set_Focus{"picker"}, keys = "⇧⌘N")
	row(b, "new_session_flags", "New session with flags…", Set_Focus{"picker:new_session_flags"})
	row(b, "new_shell_tab", "New shell tab", New_Shell_Tab{session = sid}, cs != nil, keys = "⌘T")
	row(b, "new_claude_tab", "New Claude tab", New_Claude_Tab{session = sid, harness = .Claude}, cs != nil && !cs.missing, keys = "⌥⌘T")
	row(b, "new_claude_tab_flags", "New Claude tab with flags…", Set_Focus{"picker:new_claude_tab_flags"})
	row(b, "new_codex_tab", "New Codex tab", New_Claude_Tab{session = sid, harness = .Codex}, cs != nil && !cs.missing)
	row(b, "new_codex_tab_flags", "New Codex tab with flags…", Set_Focus{"picker:new_codex_tab_flags"})
	row(b, "new_agy_tab", "New Antigravity tab", New_Claude_Tab{session = sid, harness = .Agy}, cs != nil && !cs.missing)
	row(b, "new_agy_tab_flags", "New Antigravity tab with flags…", Set_Focus{"picker:new_agy_tab_flags"})
	row(b, "new_copilot_tab", "New Copilot tab", New_Claude_Tab{session = sid, harness = .Copilot}, cs != nil && !cs.missing)
	row(b, "new_copilot_tab_flags", "New Copilot tab with flags…", Set_Focus{"picker:new_copilot_tab_flags"})
	row(b, "claude_default_flags", "Default Claude Code flags…", Set_Focus{"settings:claude_default_flags"})
	row(b, "codex_default_flags", "Default Codex flags…", Set_Focus{"settings:codex_default_flags"})
	row(b, "agy_default_flags", "Default Antigravity flags…", Set_Focus{"settings:agy_default_flags"})
	row(b, "copilot_default_flags", "Default Copilot flags…", Set_Focus{"settings:copilot_default_flags"})
	row(b, "pi_default_flags", "Default pi flags…", Set_Focus{"settings:pi_default_flags"})
	row(b, "review_model", "", Set_Focus{"settings:review_model"})
	row(b, "investigator_model", "", Set_Focus{"settings:investigator_model"})
	row(b, "machine_add", "", Set_Focus{"settings:machine_add"})
	row(b, "machines_settings", "Machines settings…", Set_Focus{"settings:machines"})
	row(b, "claude_skip_permissions", "", Set_Claude_Default_Flags{harness = .Claude, skip_permissions = !st.claude_skip_permissions})
	row(b, "codex_full_access", "", Set_Claude_Default_Flags{harness = .Codex, skip_permissions = !st.codex_full_access})
	row(b, "claude_usage_statusline", "", Set_Claude_Usage{statusline = st.claude_usage_statusline_off})
	row(b, "claude_usage_background", "", Set_Claude_Usage{background = st.claude_usage_background_off})
	row(b, "chats_dir_default", "Chats folder: back to the default", Set_Folder{kind = .Chats, path = ""})
	row(b, "memory_cross_project", "", Set_Memory_Cross_Project{on = !st.memory_cross_project})
	row(b, "agent_notify", "", Set_Notify{on = st.notify_off})
	row(b, "bell_dock", "", Set_Bell{dock = st.bell_dock_off})
	row(b, "separate_core", "", Set_Separate_Core{on = !st.separate_core})
	row(b, "remote_machines", "", Set_Remote_Machines{on = !st.remote_machines})
	row(b, "keep_sessions", "", Set_Keep_Sessions{on = !st.keep_sessions})
	row(b, "tidy_projects", "", Set_Tidy_Projects{on = st.tidy_off})
	row(b, "update_checks", "", Set_Update_Check{on = s.live.update.checks_off})
	row(b, "reduce_motion", "", Set_Reduce_Motion{on = !st.reduce_motion})
	row(b, "dim_panes", "", Set_Dim_Panes{on = st.dim_panes_off})
	row(b, "chats_dir", "", Set_Focus{"settings:chats_dir"})
	row(b, "home_dir", "", Set_Focus{"settings:main_folder"})
	row(b, "claude_account_add", "", Set_Focus{"settings:claude_accounts"})
	row(b, "codex_account_add", "", Set_Focus{"settings:codex_accounts"})
	row(b, "agy_account_add", "", Set_Focus{"settings:agy_accounts"})
	row(b, "chat_instructions", "Edit chat instructions", nil, reason = "Local settings files")
	row(b, "agent_prompt", "Atlas: edit prompt", nil, reason = "Local settings files")
	row(b, "edit_pi_settings", "Edit pi settings (settings.json)", nil, reason = "Local settings files")
	row(b, "edit_pi_models", "Edit pi models (models.json)", nil, reason = "Local settings files")
	row(b, "edit_pi_agents_md", "Edit global AGENTS.md", nil, reason = "Local settings files")
	row(b, "edit_project_settings", "Edit project pi settings (.pi/settings.json)", nil, reason = "Local settings files")
	row(b, "edit_claude_settings", "Edit Claude settings (settings.json)", nil, reason = "Local settings files")
	row(b, "edit_claude_md", "Edit global CLAUDE.md", nil, reason = "Local settings files")
	row(b, "edit_claude_project_settings", "Edit project Claude settings", nil, reason = "Local settings files")
	row(b, "settings_refresh", "Refresh settings files", nil, reason = "Local settings files")
	row(b, "claude_held_send", "Claude: send the waiting message now", Claude_Held_Op{tab_id = tid, op = "send"}, held)
	row(b, "claude_held_drop", "Claude: drop the waiting messages", Claude_Held_Op{tab_id = tid, op = "drop"}, held)
	row(b, "new_browser_tab", "New browser tab", Browser_Open{session = sid, url = "about:blank"}, cs != nil)
	row(b, "browser_back", "Browser: back", Browser_Back{tid}, browser)
	row(b, "browser_forward", "Browser: forward", Browser_Forward{tid}, browser)
	row(b, "browser_reload", "Browser: reload page", Browser_Reload{tid}, browser)
	row(b, "browser_external", "Browser: open in default browser", Browser_External{tid}, browser)
	row(b, "browser_zoom_in", "Browser: zoom in", Browser_Zoom{tab_id = tid, step = .In}, browser)
	row(b, "browser_zoom_out", "Browser: zoom out", Browser_Zoom{tab_id = tid, step = .Out}, browser)
	row(b, "browser_zoom_reset", "Browser: actual size", Browser_Zoom{tab_id = tid, step = .Reset}, browser)
	row(b, "browser_devtools", "Browser: DevTools", Browser_Devtools{tab_id = tid, x = -1, y = -1}, browser)
	row(b, "browser_agent_takeover", "Browser: take over from the agent", Browser_Agent_Take_Over{tab_id = tid, on = true}, browser)
	row(b, "browser_agent_handback", "Browser: hand back to the agent", Browser_Agent_Take_Over{tab_id = tid, on = false}, browser)
	row(b, "browser_agent_stop", "Browser: stop the agent", Browser_Agent_Stop{tid}, browser)
	row(b, "browser_open_popup", "Browser: open the blocked popup", Browser_Popup{tab_id = tid, open = true}, browser)
	row(b, "browser_downloads", "Browser: show downloads folder", Browser_Download{op = .Reveal}, browser)
	row(b, "browser_find", "Browser: find in page", nil, reason = "Native browser find bar")
	row(b, "close_tab", "Close tab", Close_Tab{tab_id = tid}, tab != nil && !tab.pinned, keys = "⌘W")
	row(b, "changes_open", "Show changes", Changes_Open{session = sid}, cs != nil && !cs.home)
	row(b, "restart_session", "Restart session", Restart_Session{session = sid}, cs != nil && !cs.home)
	row(b, "close_session", "Close session", Close_Session{session = sid}, cs != nil && !cs.home)
	row(b, "reopen_closed_tab", "Reopen closed tab", nil, keys = "⇧⌘T", reason = "Window closed-tab history")
	row(b, "ask_agent", "Ask Atlas…", Set_Focus{"atlas:chat"})
	row(b, "atlas_tab_chat", "Atlas: Chat", Set_Focus{"atlas:chat"})
	row(b, "atlas_tab_inbox", "Atlas: Inbox", Set_Focus{"atlas:inbox"})
	row(b, "atlas_tab_memory", "Atlas: Memory", Set_Focus{"atlas:memory"})
	row(b, "atlas_tab_insights", "Atlas: Insights & Problems", Set_Focus{"atlas:insights"})
	row(b, "atlas_tab_history_safety", "Atlas: Activity & Audit", Set_Focus{"atlas:log"})
	row(b, "atlas_tab_skills_rules", "Atlas: Instructions & Skills", Set_Focus{"settings_crew"})
	row(b, "atlas_tab_mods", "Atlas: Mods", Set_Focus{"settings_mods"})
	row(b, "notifications", "Notifications", Set_Focus{"notifications"})
	row(b, "settings", "Settings…", Set_Focus{"settings"}, keys = "⌘,")
	row(b, "shortcuts", "", Set_Focus{"shortcuts"}, keys = "⌘/")
	row(b, "usage_page", "Usage", Set_Focus{"usage"})
	row(b, "add_project", "Add project…", Set_Focus{"picker:add_project"})
	row(b, "rename_project", "Rename project", Set_Focus{"picker:rename_project"})
	row(b, "filter", "Filter projects and sessions", Set_Focus{"sidebar_filter"}, keys = "⌥⇧⌘F")
	row(b, "open_file", "Open file…", Set_Focus{"palette:open_file"}, keys = "⌘P")
	row(b, "peek_next_needing_you", "Peek at next needing you", Set_Focus{"fleet"}, keys = "⌃⌥⌘A")
	row(b, "show_fleet", "Fleet", Set_Focus{"fleet"})
	row(b, "new_dry_dock", "New Dry Dock…", Set_Focus{"dry_dock"})
	row(b, "job_new", "New job", Set_Focus{"jobs:new"})
	row(b, "agent_model", "", Agent_Model_Picker{})
	row(b, "atlas_tab_jobs", "Atlas: Jobs", Set_Left_Tab{tab = .All_Jobs, keep_layout = true})
	row(b, "show_jobs", "", Set_Left_Tab{tab = .Jobs})
	row(b, "setup", "", Setup_Sheet{open = true})
	row(b, "jobs_stop_all", "Stop all running jobs", Job_Stop{})
	row(b, "toggle_agent", "Toggle Atlas", Set_Home{open = !s.home_open}, keys = "⌘J")
	row(b, "notifications_read", "Notifications: mark all read", Notifications_Mark_Read{all = true})
	row(b, "notifications_clear", "Notifications: clear", Notifications_Clear{})
	row(b, "toggle_left", "Toggle left column", Set_Layout{left_open = !s.layout.left_open}, keys = "⌘B")
	row(b, "toggle_right", "Toggle right panels", Set_Layout{right_open = !s.layout.right_open}, keys = "⌥⌘B")
	row(b, "rescan", "", Rescan{})
	row(b, "refresh_usage", "Refresh usage", Refresh_Usage{})
	row(b, "refresh_shell_env", "", Refresh_Shell_Env{})
	row(b, "copy_control_token", "", Copy_Control_Token{})
	row(b, "check_updates", "Check for Updates…", Update_Check{})
	row(b, "update_install", "Restart to update Deckhand", Update_Install{})
	row(b, "reload_all_pi", "", Pi_Reload_All{})
	row(b, "restart_updated_pi", "Restart pi tabs on the new pi", Pi_Restart_Updated{})
	row(b, "restart_changed_claude", "Restart Claude tabs for changed settings", Claude_Restart_Changed{})
	row(b, "restart_updated_claude", "Restart Claude tabs on the new Claude Code", Claude_Restart_Changed{update = true})
	row(b, "restart_all_claude", "", Claude_Restart_Changed{all = true})
	row(b, "clear_filter", "Clear filter", Set_Filter{text = "", running = false, waiting = false, pinned = false})
	row(b, "quick_running", "Filter: running", Set_Filter{running = !s.sidebar.only_running})
	row(b, "quick_waiting", "Filter: waiting for you", Set_Filter{waiting = !s.sidebar.only_waiting})
	row(b, "quick_pinned", "Filter: pinned", Set_Filter{pinned = !s.sidebar.only_pinned})
	row(b, "show_hidden", "Show hidden projects and sessions", Set_Filter{show_hidden = !s.sidebar.show_hidden})
	row(b, "quit", "Quit Deckhand", Quit{}, keys = "⌘Q")
	row(b, "quit_stop_sessions", "Quit Deckhand and Stop All Sessions…", Quit{stop_sessions = true})
	row(b, "next_needing_you", "Next needing you", Next_Needing_You{}, keys = "⌥⌘A")
	row(b, "prev_needing_you", "Previous needing you", Next_Needing_You{back = true}, keys = "⌥⇧⌘A")
	row(b, "mark_all_read", "Mark all sessions as read", Mark_All_Read{}, keys = "⌥⇧⌘U")
	row(b, "show_sessions", "Sessions and projects", Set_Left_Tab{tab = .Sessions})
	row(b, "show_files", "Files", Set_Left_Tab{tab = .Files}, keys = "⇧⌘E")
	row(b, "show_tools", "Project tools", Set_Left_Tab{tab = .Tools})
	row(b, "show_project_settings", "Project settings", Set_Left_Tab{tab = .Project_Settings})
	row(b, "open_folder", "Open folder in IDE", nil, keys = "⌘O", reason = "Host file picker")
	row(b, "files_toggle_ignored", "Hide ignored files", Set_Files_Hide_Ignored{hide = !s.files.hide_ignored})
	row(b, "attention_view", "Toggle Attention view", Set_Sidebar_View{view = s.sidebar.view == .Attention ? .Projects : .Attention}, keys = "⌥⌘.")
	row(b, "restart_without_mods", "Restart without mods", Restart_Without_Mods{})
	row(b, "jobs_pause_all", "Pause all jobs", Jobs_Pause{}, !st.jobs_paused)
	row(b, "jobs_resume_all", "Resume all jobs", Jobs_Resume{}, st.jobs_paused)
	row(b, "look_study06", "", Set_Theme{.Study06})
	row(b, "look_graphite", "", Set_Theme{.Graphite})
	row(b, "look_warm", "", Set_Theme{.Warm})
	row(b, "look_ghostty", "", Set_Theme{.Ghostty})
	row(b, "appearance_system", "", Set_Appearance{.System})
	row(b, "appearance_light", "", Set_Appearance{.Light})
	row(b, "appearance_dark", "", Set_Appearance{.Dark})
	row(b, "text_small", "", Set_Text_Size{.Small})
	row(b, "text_medium", "", Set_Text_Size{.Medium})
	row(b, "text_default", "", Set_Text_Size{.Default})
	row(b, "text_large", "", Set_Text_Size{.Large})
	row(b, "bell_finished", "Finished: bell", Set_Bell{finished = .Finished in st.bell_off})
	row(b, "bell_waiting", "Needs you: bell", Set_Bell{waiting = .Waiting in st.bell_off})
	row(b, "bell_errors", "Errors: bell", Set_Bell{errors = .Errors in st.bell_off})
	row(b, "bell_jobs", "Jobs: bell", Set_Bell{jobs = .Jobs in st.bell_off})
	for g in Bell_Group {
		labels := [Bell_Group]string{.Finished = "Finished", .Waiting = "Needs you", .Errors = "Errors", .Jobs = "Jobs"}
		os, sound: Set_Bell
		os.macos[g] = os_when_next(bell_os_when(st^, g))
		sound.sound[g] = bell_sound_next(bell_sound_of(st^, g))
		row(b, fmt.tprintf("bell_os_%s", enum_wire_name(g)), fmt.tprintf("%s: macOS notification", labels[g]), os)
		row(b, fmt.tprintf("bell_sound_%s", enum_wire_name(g)), fmt.tprintf("%s: sound", labels[g]), sound)
	}
	row(b, "pin_project", "Pin project", Set_Pinned{project_id = pid, pinned = true}, pid != 0)
	row(b, "unpin_project", "Unpin project", Set_Pinned{project_id = pid, pinned = false}, pid != 0)
	row(b, "hide_project", "Hide project", Set_Hidden{project_id = pid, hidden = true}, pid != 0)
	row(b, "pin_session", "Pin session", Set_Pinned{pi_session_id = pi, pinned = true}, pi != "")
	row(b, "unpin_session", "Unpin session", Set_Pinned{pi_session_id = pi, pinned = false}, pi != "")
	row(b, "hide_session", "Hide session", Set_Hidden{pi_session_id = pi, hidden = true}, pi != "")
	row(b, "sort_projects", "Sort projects (next order)", Set_Sort{section = .Projects, by = Sort_By((int(s.sidebar.sort[.Projects]) + 1) % len(Sort_By))})
	row(b, "sort_sessions", "Sort sessions (next order)", Set_Sort{section = .Sessions, by = Sort_By((int(s.sidebar.sort[.Sessions]) + 1) % len(Sort_By))})
	row(b, "sort_chats", "Sort chats (next order)", Set_Sort{section = .Chats, by = Sort_By((int(s.sidebar.sort[.Chats]) + 1) % len(Sort_By))})
	row(b, "split_right", "Split pane right", Split_Pane{direction = .Right}, cs != nil, keys = "⌘D")
	row(b, "split_down", "Split pane down", Split_Pane{direction = .Down}, cs != nil, keys = "⇧⌘D")
	row(b, "close_pane", "Close pane (its tabs stay)", Close_Pane{pane}, pane != 0 && len(cs.panes) > 1, keys = "⇧⌘W")
	row(b, "equalize_panes", "Even out panes", Equalize_Panes{session = sid}, cs != nil && len(cs.panes) > 1)
	row(b, "zoom_pane", "Zoom pane", Zoom_Pane{pane = pane}, cs != nil && len(cs.panes) > 1, keys = "⇧⌘↩")
	left := cs != nil && len(cs.nodes) > 0 ? pane_neighbour(cs, pane, .Left) : u64(0)
	row(b, "focus_pane_left", "Focus pane left", Focus_Pane{direction = "left"}, left != 0, keys = "⌃⌘←")
	row(b, "move_tab_left", "Move tab to the pane left", Move_Tab{tab_id = tid, pane = left, index = -1}, left != 0 && tid != 0, keys = "⌃⇧⌘←")
	right := cs != nil && len(cs.nodes) > 0 ? pane_neighbour(cs, pane, .Right) : u64(0)
	row(b, "focus_pane_right", "Focus pane right", Focus_Pane{direction = "right"}, right != 0, keys = "⌃⌘→")
	row(b, "move_tab_right", "Move tab to the pane right", Move_Tab{tab_id = tid, pane = right, index = -1}, right != 0 && tid != 0, keys = "⌃⇧⌘→")
	up := cs != nil && len(cs.nodes) > 0 ? pane_neighbour(cs, pane, .Up) : u64(0)
	row(b, "focus_pane_up", "Focus pane up", Focus_Pane{direction = "up"}, up != 0, keys = "⌃⌘↑")
	row(b, "move_tab_up", "Move tab to the pane above", Move_Tab{tab_id = tid, pane = up, index = -1}, up != 0 && tid != 0, keys = "⌃⇧⌘↑")
	down := cs != nil && len(cs.nodes) > 0 ? pane_neighbour(cs, pane, .Down) : u64(0)
	row(b, "focus_pane_down", "Focus pane down", Focus_Pane{direction = "down"}, down != 0, keys = "⌃⌘↓")
	row(b, "move_tab_down", "Move tab to the pane below", Move_Tab{tab_id = tid, pane = down, index = -1}, down != 0 && tid != 0, keys = "⌃⇧⌘↓")
	step :: proc(ids: []u64, current: u64, delta: int) -> u64 {
		for id, i in ids do if id == current do return ids[(i + delta + len(ids)) % len(ids)]
		return len(ids) > 0 ? ids[0] : 0
	}
	strip := pane_strip(cs, cs != nil ? session_focused_pane(cs) : nil)
	row(b, "next_tab", "Next tab", Focus_Tab{step(strip, tid, 1)}, len(strip) > 1, keys = "⇧⌘]")
	row(b, "next_session", "Next session", Focus_Session{session = step(open[:], sid, 1)}, len(open) > 1 || (sid == 0 && len(open) > 0), keys = "⌥⌘↓")
	row(b, "prev_tab", "Previous tab", Focus_Tab{step(strip, tid, -1)}, len(strip) > 1, keys = "⇧⌘[")
	row(b, "prev_session", "Previous session", Focus_Session{session = step(open[:], sid, -1)}, len(open) > 1 || (sid == 0 && len(open) > 0), keys = "⌥⌘↑")
	for i in 0 ..< 6 {
		row(b, fmt.tprintf("session_%d", i+1), fmt.tprintf("Go to open session %d", i+1), Focus_Session{session = i < len(open) ? open[i] : 0}, i < len(open), fmt.tprintf("⌥⌘%d", i+1))
	}
	row(b, "recent_session", "Recent session", Focus_Session{session = recent != nil ? recent.id : 0}, recent != nil, keys = "⌥⌘`")
	row(b, "least_recent_session", "Least recent session", Focus_Session{session = least != nil ? least.id : 0}, least != nil, keys = "⌥⇧⌘`")
	row(b, "mark_unread", "Mark as unread", Set_Unread{pi_session_id = pi, unread = true}, pi != "", keys = "⇧⌘U")
	deck: Command = Show_No_Session{}
	if sid == 0 && len(open) > 0 do deck = Focus_Session{session = s.shown_before != 0 ? s.shown_before : open[0]}
	row(b, "deck_view", "Toggle Deck view", deck, sid != 0 || len(open) > 0, keys = "⇧⌘\\")
	row(b, "markdown_preview", "Markdown preview", Markdown_Set_View{tab_id = tid, source = !source}, markdown, keys = "⇧⌘V")
	row(b, "app_inspect", "Inspect app boxes", App_Inspect{tab_id = tid, on = true}, tab != nil && tab_kind_name(tab.kind) == "app")
	row(b, "use_previous_core", "Use previous core", nil, reason = "Window lifecycle")
	row(b, "restart_session_holder", "Restart session holder", nil, reason = "Window lifecycle")
	row(b, "detach_window", "Detach window", nil, reason = "Window lifecycle")
	row(b, "attach_window", "Attach window", nil, reason = "Window lifecycle")
	row(b, "text_bigger", "Bigger text", nil, keys = "⌘+", reason = "Device-local text size")
	row(b, "text_smaller", "Smaller text", nil, keys = "⌘−", reason = "Device-local text size")
	row(b, "text_reset", "Actual text size", nil, keys = "⌘0", reason = "Device-local text size")
	row(b, "markdown_edit", "Open in editor", nil, reason = "Native project tree")
	row(b, "files_reveal_active", "Reveal active file in Files", nil, reason = "Native project tree")
	row(b, "files_collapse_all", "Collapse all folders", nil, reason = "Native project tree")
	row(b, "files_refresh", "Refresh files", nil, reason = "Native project tree")
	row(b, "search_project", "Search in project…", nil, keys = "⇧⌘F", reason = "Native content search")
	row(b, "user_guide", "Deckhand user guide", nil, reason = "Local guide file")
	row(b, "save_file", "Save", save, save.doc_id != 0, keys = "⌘S")
	row(b, "find_in_file", "Find in file", nil, keys = "⌘F", reason = "Window editor buffer")
	row(b, "goto_symbol", "Go to symbol…", nil, keys = "⇧⌘O", reason = "Window editor buffer")
	row(b, "goto_line", "Go to line…", nil, keys = "⌘L", reason = "Window editor buffer")
	row(b, "select_next_occurrence", "Select next occurrence", nil, reason = "Window editor buffer")
	row(b, "select_all_occurrences", "Select all occurrences", nil, keys = "⇧⌘L", reason = "Window editor buffer")
	row(b, "add_cursor_above", "Add cursor above", nil, reason = "Window editor buffer")
	row(b, "add_cursor_below", "Add cursor below", nil, reason = "Window editor buffer")
	row(b, "toggle_wrap", "Toggle soft wrap", nil, reason = "Window editor buffer")
	row(b, "diff_head", "Diff with HEAD", nil, reason = "Window editor buffer")
	row(b, "term_find", "Find in terminal", nil, reason = "Window terminal history")
	row(b, "term_prev_prompt", "Previous prompt", nil, keys = "⇧⌘↑", reason = "Window terminal history")
	row(b, "term_next_prompt", "Next prompt", nil, keys = "⇧⌘↓", reason = "Window terminal history")
	row(b, "edit_ui", "Edit UI…", nil, reason = "Window UI editor")
	row(b, "files_reveal_finder", "Reveal in Finder", nil, reason = "Finder")
	row(b, "reveal_file", "Reveal in Finder", nil, reason = "Finder")
	row(b, "atlas_inbox_approve", "Atlas Inbox: turn on selected", nil, reason = "Window Inbox selection")
	row(b, "atlas_inbox_dismiss", "Atlas Inbox: dismiss", nil, reason = "Window Inbox selection")
	row(b, "atlas_inbox_dismiss_once", "Atlas Inbox: not now", nil, reason = "Window Inbox selection")
	row(b, "answer_action_item", "Answer open action item", nil, reason = "Local answer sheet")
	strings.write_string(out, strings.to_string(items))
	strings.write_string(out, "]}")
}
