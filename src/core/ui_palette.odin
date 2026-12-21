package core

// Quick switch and the menu bar share action metadata. Browser rows are data only:
// ordinary command arguments with no authority, tokens, default flags or local
// paths. The originating link must still pass the command's normal checks.
import "base:runtime"
import "core:fmt"
import "core:strings"

// Immutable after startup. Index the existing table, not a second access policy.
@(private = "file")
palette_specs: map[string]^Command_Spec

@(private = "file")
ui_actions: map[string]^Ui_Action

@(init)
palette_specs_init :: proc "contextless" () {
	context = runtime.default_context()
	palette_specs = make(map[string]^Command_Spec, len(COMMAND_SPECS))
	for &spec in COMMAND_SPECS do palette_specs[spec.type] = &spec
	ui_actions = make(map[string]^Ui_Action, len(UI_ACTIONS))
	for &a in UI_ACTIONS {
		assert(a.id != "" && a.id not_in ui_actions)
		assert(a.make != nil || a.device || a.reason != "")
		ui_actions[a.id] = &a
	}
}

ui_palette_allowed :: proc(id: string) -> bool {
	spec := palette_specs[id]
	return spec != nil && who_allows(.UI, spec.who) && web_may_run(id, spec.who)
}

// Toggle to the last real session, or the first one visible in the Bridge.
deck_view_action :: proc(web := false) -> (Command, bool) {
	if s := cur_view(); s != nil && (!web || !files_ad_hoc(s)) do return Show_No_Session{}, true
	if s := find_session(state.shown_before); s != nil && !s.home && (!web || !files_ad_hoc(s)) do return Focus_Session{session = s.id}, true
	for s in sidebar_open() do return Focus_Session{session = s.id}, true
	return Show_No_Session{}, false
}

// Use the project snapshot; Changes_Open still checks the actual checkout.
ui_palette_repo :: proc(cs: ^Open_Session) -> bool {
	if cs == nil || cs.cwd == "" do return false
	p := find_project(cs.project_id)
	return p != nil && p.repo
}

// Use the restart bar's live mask once for the whole projection.
ui_palette_pi_state :: proc(s: ^State) -> (running, updated: bool) {
	extras: u64
	for &os in s.open_sessions do if t := session_pi_tab(&os); t != nil && t.status == .Running {
		if !running do extras = pi_reload_extras()
		running = true
		if reload_outdated(t, extras) do return true, true
	}
	return
}

// The registry is in browser presentation order. The window binds its hooks
// by id, in menu/palette order. Only browser projection consults device/reason.
Ui_Action :: struct {
	id, label, keys: string,
	make: proc(c: ^Ui_Action_Context) -> (Command, bool),
	reason: string,
	device: bool,
}

ui_action_by_id :: proc(id: string) -> ^Ui_Action {return ui_actions[id]}

// Cheap inputs common to a single window activation and a browser projection.
// Expensive browser-only inputs are gathered once, not per row or keystroke.
Ui_Action_Context :: struct {
	s: ^State,
	cs: ^Open_Session,
	sid, tid: u64,
	tab: ^Tab,
	tree: ^Pane_Tree,
	local_session, agent, terminal, held: bool,
	pi: string,
	web: bool,
	root: string,
	cancel: u64,
	browser, back, forward, repo, editor, file, markdown, source, symbols: bool,
	save: Doc_Save,
	atlas, pi_running, pi_updated, stale, updated, claude_running: bool,
	open, strip: []u64,
	recent, least: ^Open_Session,
}

@(private = "file")
ui_action_context :: proc(s: ^State, cs: ^Open_Session, sid: u64, web := false) -> Ui_Action_Context {
	// Native focused-tab helpers use the core's visible tree, including in a
	// window drawing a replica. The web projection can use a supplied desk.
	desk := web ? s : &state
	c := Ui_Action_Context{s = s, cs = cs, sid = sid, web = web}
	c.tab, c.tid = session_focused_tab(cs, desk), session_focused_id(cs, desk)
	c.tree = visible_tree(cs, desk)
	c.local_session = cs != nil && cs.machine == 0
	c.agent = c.local_session && !cs.missing
	if cs != nil && (!web || !cs.home) do c.pi = cs.pi_session_id
	if t := c.tab; t != nil {
		c.terminal = tab_is_terminal(t^) && (t.machine == 0 || t.has_term)
		if web || c.local_session {
			if ct, ok := t.kind.(Agent_Tab); ok do c.held = len(ct.held) != 0
			if bt, ok := t.kind.(Browser_Tab); ok do c.browser, c.back, c.forward = true, bt.can_back, bt.can_forward
		}
	}
	return c
}

ui_window_action :: proc(id: string, s: ^State) -> (Command, bool) {
	cs := cur_view()
	c := ui_action_context(s, cs, cs != nil ? cs.id : 0)
	cmd, ok := ui_actions[id].make(&c)
	// A disabled web row still describes its command. Native makers generally
	// return nil, except for picker links that always carry their focus target.
	if !ok {
		if _, focus := cmd.(Set_Focus); !focus do return nil, false
	}
	return cmd, ok
}

@(private = "file")
ui_action_bell :: proc(s: ^State, g: Bell_Group, sound: bool) -> Set_Bell {
	cmd: Set_Bell
	if sound do cmd.sound[g] = bell_sound_next(bell_sound_of(s.settings, g))
	else do cmd.macos[g] = os_when_next(bell_os_when(s.settings, g))
	return cmd
}

@(private = "file")
ui_action_step :: proc(ids: []u64, current: u64, delta: int) -> u64 {
	for id, i in ids do if id == current do return ids[(i + delta + len(ids)) % len(ids)]
	return len(ids) > 0 ? ids[0] : 0
}

@(private = "file")
ui_action_tab :: proc(c: ^Ui_Action_Context, i: int) -> (Command, bool) {
	strip := c.strip
	if !c.web do strip = pane_strip(c.cs, session_focused_pane(c.cs))
	return Focus_Tab{i < len(strip) ? strip[i] : 0}, i < len(strip)
}

@(private = "file")
ui_action_tab_step :: proc(c: ^Ui_Action_Context, delta: int) -> (Command, bool) {
	strip := c.strip
	if !c.web {
		if !c.local_session do return nil, false
		strip = pane_strip(c.cs, session_focused_pane(c.cs))
	}
	return Focus_Tab{ui_action_step(strip, c.tid, delta)}, len(strip) > 1
}

@(private = "file")
ui_action_session_step :: proc(c: ^Ui_Action_Context, delta: int) -> (Command, bool) {
	if c.web do return Focus_Session{session = ui_action_step(c.open, c.sid, delta)}, len(c.open) > 1 || (c.sid == 0 && len(c.open) > 0)
	rows := sidebar_open()
	current := c.s.current_session
	if len(rows) == 0 || (len(rows) == 1 && rows[0].id == current) do return nil, false
	for s, i in rows do if s.id == current do return Focus_Session{session = rows[(i + delta + len(rows)) % len(rows)].id}, true
	return Focus_Session{session = rows[0].id}, true
}

@(private = "file")
ui_action_neighbour :: proc(c: ^Ui_Action_Context, d: Pane_Dir, move: bool) -> (Command, bool) {
	if !c.web && !c.local_session do return nil, false
	if !c.web && !move && len(c.tree.panes) <= 1 do return nil, false
	if !c.web && move {
		session_panes_init(c.cs)
		c.tree, c.tid = visible_tree(c.cs), session_focused_id(c.cs)
		if c.tid == 0 do return nil, false
	}
	pane := c.tree != nil ? c.tree.focused_pane : 0
	n := c.tree != nil && (!c.web || len(c.tree.nodes) > 0) ? pane_neighbour(c.cs, pane, d) : u64(0)
	if !move do return Focus_Pane{direction = enum_wire_name(d)}, n != 0
	// A native move can create a neighbour by splitting the current pane.
	if !c.web && n == 0 && pane_tab_count(c.cs, pane) > 1 && len(c.tree.panes) < PANES_MAX {
		return Split_Pane{pane = pane, direction = d, tab_id = c.tid}, true
	}
	return Move_Tab{tab_id = c.tid, pane = n, index = -1}, n != 0 && c.tid != 0
}

@(private = "file")
ui_action_atlas :: proc(c: ^Ui_Action_Context) -> bool {return c.web ? c.atlas : atlas_offered()}

@(private = "file")
ui_action_project :: proc(s: ^State) -> bool {
	p := find_project(s.selected_project)
	return p != nil && p.group != .Chats
}

UI_ACTIONS := [?]Ui_Action{
	{id = "confirm_pending", label = "Confirm pending prompt", reason = "Protected confirmation"},
	{id = "cancel_pending", label = "Cancel pending prompt", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Cancel_Confirmation{id = c.cancel}, c.cancel != 0}},
	{id = "new_menu", label = "New…", keys = "⌘N", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"picker:new"}, true}},
	{id = "new_chat", label = "New chat", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		p := chats_project()
		if !c.web {
			if p == nil do return nil, false
			return New_Chat{project_id = p.id}, true
		}
		return Set_Focus{"picker:new_chat"}, p != nil
	}},
	{id = "new_session", label = "New session", keys = "⇧⌘N", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"picker:new_session"}, true}},
	{id = "new_session_flags", label = "New session with flags…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"picker:new_session_flags"}, ui_action_project(c.s)}},
	{id = "new_shell_tab", label = "New shell tab", keys = "⌘T", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return New_Shell_Tab{session = c.sid}, c.cs != nil}},
	{id = "new_claude_tab", label = "New Claude tab", keys = "⌥⌘T", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return New_Claude_Tab{session = c.sid, harness = .Claude}, c.agent}},
	{id = "new_claude_tab_flags", label = "New Claude tab with flags…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"picker:new_claude_tab_flags"}, c.agent && claude_offered(c.sid)}},
	{id = "new_codex_tab", label = "New Codex tab", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return New_Claude_Tab{session = c.sid, harness = .Codex}, c.agent}},
	{id = "new_codex_tab_flags", label = "New Codex tab with flags…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"picker:new_codex_tab_flags"}, c.agent && codex_offered(c.sid)}},
	{id = "new_agy_tab", label = "New Antigravity tab", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return New_Claude_Tab{session = c.sid, harness = .Agy}, c.agent && agy_offered(c.sid)}},
	{id = "new_agy_tab_flags", label = "New Antigravity tab with flags…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"picker:new_agy_tab_flags"}, c.agent && agy_offered(c.sid)}},
	{id = "new_copilot_tab", label = "New Copilot tab", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return New_Claude_Tab{session = c.sid, harness = .Copilot}, c.agent && copilot_offered(c.sid)}},
	{id = "new_copilot_tab_flags", label = "New Copilot tab with flags…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"picker:new_copilot_tab_flags"}, c.agent && copilot_offered(c.sid)}},
	{id = "claude_default_flags", label = "Default Claude Code flags…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web do return Set_Harness_Flags{harness = .Claude, flags = c.s.settings.harness_flags[.Claude]}, true
		return Set_Focus{"settings:claude_default_flags"}, true
	}},
	{id = "codex_default_flags", label = "Default Codex flags…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web do return Set_Harness_Flags{harness = .Codex, flags = c.s.settings.harness_flags[.Codex]}, true
		return Set_Focus{"settings:codex_default_flags"}, true
	}},
	{id = "agy_default_flags", label = "Default Antigravity flags…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web do return Set_Harness_Flags{harness = .Agy, flags = c.s.settings.harness_flags[.Agy]}, true
		return Set_Focus{"settings:agy_default_flags"}, true
	}},
	{id = "copilot_default_flags", label = "Default Copilot flags…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web do return Set_Harness_Flags{harness = .Copilot, flags = c.s.settings.harness_flags[.Copilot]}, true
		return Set_Focus{"settings:copilot_default_flags"}, true
	}},
	{id = "pi_default_flags", label = "Default pi flags…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web do return Set_Harness_Flags{harness = .Pi, flags = c.s.settings.harness_flags[.Pi]}, true
		return Set_Focus{"settings:pi_default_flags"}, true
	}},
	{id = "machine_add", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{c.web ? "settings:machine_add" : "settings"}, true}},
	{id = "machines_settings", label = "Machines settings…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{c.web ? "settings:machines" : "settings"}, c.s.settings.remote_machines || c.s.settings.machines_reachable}},
	{id = "claude_skip_permissions", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Claude_Default_Flags{harness = .Claude, skip_permissions = !c.s.settings.claude_skip_permissions}, true}},
	{id = "codex_full_access", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Claude_Default_Flags{harness = .Codex, skip_permissions = !c.s.settings.codex_full_access}, true}},
	{id = "claude_usage_statusline", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Claude_Usage{statusline = c.s.settings.claude_usage_statusline_off}, true}},
	{id = "claude_usage_background", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Claude_Usage{background = c.s.settings.claude_usage_background_off}, true}},
	{id = "chats_dir_default", label = "Chats folder: back to the default", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Folder{kind = .Chats, path = ""}, c.web || folder_custom(.Chats)}},
	{id = "atlas_learns", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Atlas_Learns{on = c.web ? !c.s.settings.atlas_learns : !agent_memory_enabled()}, true}},
	{id = "agent_notify", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Notify{on = c.s.settings.notify_off}, true}},
	{id = "bell_dock", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Bell{dock = c.s.settings.bell_dock_off}, true}},
	{id = "separate_core", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Separate_Core{on = !c.s.settings.separate_core}, true}},
	{id = "remote_machines", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Remote_Machines{on = !c.s.settings.remote_machines}, true}},
	{id = "keep_sessions", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Keep_Sessions{on = !c.s.settings.keep_sessions}, true}},
	{id = "tidy_projects", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Tidy_Projects{on = c.s.settings.tidy_off}, true}},
	{id = "update_checks", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Update_Check{on = c.web ? c.s.live.update.checks_off : update_view().checks_off}, true}},
	{id = "reduce_motion", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Reduce_Motion{on = !c.s.settings.reduce_motion}, true}},
	{id = "dim_panes", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Dim_Panes{on = c.s.settings.dim_panes_off}, true}},
	{id = "chats_dir", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"settings:chats_dir"}, true}},
	{id = "home_dir", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"settings:main_folder"}, true}},
	{id = "claude_account_add", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"settings:claude_accounts"}, true}},
	{id = "codex_account_add", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"settings:codex_accounts"}, true}},
	{id = "agy_account_add", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"settings:agy_accounts"}, true}},
	{id = "chat_instructions", label = "Edit chat instructions", reason = "Local settings files"},
	{id = "agent_prompt", label = "Atlas: edit prompt", reason = "Local settings files"},
	{id = "edit_pi_settings", label = "Edit pi settings (settings.json)", reason = "Local settings files"},
	{id = "edit_pi_models", label = "Edit pi models (models.json)", reason = "Local settings files"},
	{id = "edit_pi_agents_md", label = "Edit global AGENTS.md", reason = "Local settings files"},
	{id = "edit_project_settings", label = "Edit project pi settings (.pi/settings.json)", reason = "Create .pi/settings.json in Files first", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		path := ui_web_project_file(c.root, ".pi/settings.json")
		if path == "" do return nil, false
		return Show_File{path = path}, true
	}},
	{id = "edit_claude_settings", label = "Edit Claude settings (settings.json)", reason = "Local settings files"},
	{id = "edit_claude_md", label = "Edit global CLAUDE.md", reason = "Local settings files"},
	{id = "edit_claude_project_settings", label = "Edit project Claude settings", reason = "Create .claude/settings.json in Files first", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		path := ui_web_project_file(c.root, ".claude/settings.json")
		if path == "" do return nil, false
		return Show_File{path = path}, true
	}},
	{id = "settings_refresh", label = "Refresh settings files", reason = "Local settings files"},
	{id = "claude_held_send", label = "Claude: send the waiting message now", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Claude_Held_Op{tab_id = c.tid, op = "send"}, c.held}},
	{id = "claude_held_drop", label = "Claude: drop the waiting messages", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Claude_Held_Op{tab_id = c.tid, op = "drop"}, c.held}},
	{id = "new_browser_tab", label = "New browser tab", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Browser_Open{session = c.sid}, c.local_session}},
	{id = "browser_back", label = "Browser: back", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Browser_Back{c.tid}, c.back}},
	{id = "browser_forward", label = "Browser: forward", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Browser_Forward{c.tid}, c.forward}},
	{id = "browser_reload", label = "Browser: reload page", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Browser_Reload{c.tid}, c.browser}},
	{id = "browser_external", label = "Browser: open in default browser", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Browser_External{c.tid}, c.browser}},
	{id = "browser_zoom_in", label = "Browser: zoom in", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Browser_Zoom{tab_id = c.tid, step = .In}, c.browser}},
	{id = "browser_zoom_out", label = "Browser: zoom out", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Browser_Zoom{tab_id = c.tid, step = .Out}, c.browser}},
	{id = "browser_zoom_reset", label = "Browser: actual size", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Browser_Zoom{tab_id = c.tid, step = .Reset}, c.browser}},
	{id = "browser_devtools", label = "Browser: DevTools", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Browser_Devtools{tab_id = c.tid, x = -1, y = -1}, c.browser}},
	{id = "browser_agent_takeover", label = "Browser: take over from the agent", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Browser_Agent_Take_Over{tab_id = c.tid, on = true}, c.browser}},
	{id = "browser_agent_handback", label = "Browser: hand back to the agent", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Browser_Agent_Take_Over{tab_id = c.tid, on = false}, c.browser}},
	{id = "browser_agent_stop", label = "Browser: stop the agent", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Browser_Agent_Stop{c.tid}, c.browser}},
	{id = "browser_open_popup", label = "Browser: open the blocked popup", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Browser_Popup{tab_id = c.tid, open = true}, c.browser}},
	{id = "browser_downloads", label = "Browser: show downloads folder", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Browser_Download{op = .Reveal}, c.browser}},
	{id = "browser_find", label = "Browser: find in page", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Browser_Find{tab_id = c.tid}, c.browser}},
	{id = "close_tab", label = "Close tab", keys = "⌘W", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Close_Tab{tab_id = c.tid}, c.tab != nil && !c.tab.pinned && c.tid != session_main_tab(c.cs)}},
	{id = "changes_open", label = "Show changes", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Changes_Open{session = c.sid}, c.web ? c.repo : c.local_session && changes_root_of(c.cs.cwd) != ""}},
	{id = "restart_session", label = "Restart session", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Restart_Session{session = c.sid}, restart_session_offered(c.cs)}},
	{id = "close_session", label = "Close session", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Close_Session{session = c.sid}, c.cs != nil && !c.cs.home}},
	{id = "reopen_closed_tab", label = "Reopen closed tab", keys = "⇧⌘T", reason = "Window closed-tab history"},
	{id = "ask_agent", label = "Ask Atlas…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web do return Set_Home{open = true}, atlas_offered()
		return Set_Focus{"atlas:chat"}, ui_action_atlas(c)
	}},
	{id = "atlas_tab_chat", label = "Atlas: Chat", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web do return Set_Home{open = true}, atlas_offered()
		return Set_Focus{"atlas:chat"}, ui_action_atlas(c)
	}},
	{id = "atlas_tab_inbox", label = "Atlas: Inbox", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web do return nil, atlas_offered()
		return Set_Focus{"atlas:inbox"}, ui_action_atlas(c)
	}},
	{id = "atlas_tab_memory", label = "Atlas: Memory", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web do return nil, atlas_offered()
		return Set_Focus{"atlas:memory"}, ui_action_atlas(c)
	}},
	{id = "atlas_tab_history_safety", label = "Atlas: Activity & Audit", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web do return nil, atlas_offered()
		return Set_Focus{"atlas:log"}, ui_action_atlas(c)
	}},
	{id = "atlas_tab_skills_rules", label = "Atlas: Instructions & Skills", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web do return nil, atlas_offered()
		return Set_Focus{"settings_crew"}, ui_action_atlas(c)
	}},
	{id = "atlas_tab_mods", label = "Atlas: Mods", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web do return nil, atlas_offered()
		return Set_Left_Tab{tab = .Mods, keep_layout = true}, ui_action_atlas(c)
	}},
	{id = "show_mods", label = "Show mods", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Left_Tab{tab = .Mods, keep_layout = true}, true}},
	{id = "notifications", label = "Notifications", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"notifications"}, true}},
	{id = "settings", label = "Settings…", keys = "⌘,", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"settings"}, true}},
	{id = "shortcuts", keys = "⌘/", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"shortcuts"}, true}},
	{id = "usage_page", label = "Usage", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"usage"}, true}},
	{id = "add_project", label = "Add project…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"picker:add_project"}, true}},
	{id = "rename_project", label = "Rename project", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"picker:rename_project"}, ui_action_project(c.s)}},
	{id = "filter", label = "Filter projects and sessions", keys = "⌥⇧⌘F", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"sidebar_filter"}, true}},
	{id = "open_file", label = "Open file…", keys = "⌘P", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"palette:open_file"}, true}},
	{id = "peek_next_needing_you", label = "Peek at next needing you", keys = "⌃⌥⌘A", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"fleet"}, true}},
	{id = "show_fleet", label = "Fleet", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"fleet"}, true}},
	{id = "new_dry_dock", label = "New Dry Dock…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"dry_dock"}, true}},
	{id = "job_new", label = "New job", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web do return Set_Left_Tab{tab = .Jobs}, folder_of(.Jobs) != ""
		return Set_Focus{"jobs:new"}, folder_path(c.s.settings, .Jobs) != ""
	}},
	{id = "agent_model", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Agent_Model_Picker{}, ui_action_atlas(c)}},
	{id = "atlas_tab_jobs", label = "Atlas: Jobs", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web do return nil, atlas_offered()
		return Set_Left_Tab{tab = .All_Jobs, keep_layout = true}, ui_action_atlas(c)
	}},
	{id = "show_jobs", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Left_Tab{tab = .Jobs}, true}},
	{id = "setup", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Setup_Sheet{open = true}, true}},
	{id = "jobs_stop_all", label = "Stop all running jobs", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		for j in c.s.jobs do if j.running do return Job_Stop{}, true
		return Job_Stop{}, false
	}},
	{id = "toggle_agent", label = "Toggle Atlas", keys = "⌘J", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Home{open = !c.s.home_open}, ui_action_atlas(c)}},
	{id = "notifications_read", label = "Notifications: mark all read", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Notifications_Mark_Read{all = true}, notices_unread() > 0}},
	{id = "notifications_clear", label = "Notifications: clear", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Notifications_Clear{}, len(c.s.notices.items) > 0}},
	{id = "toggle_left", label = "Toggle left column", keys = "⌘B", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Layout{left_open = !c.s.layout.left_open}, true}},
	{id = "toggle_right", label = "Toggle right panels", keys = "⌥⌘B", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Layout{right_open = !c.s.layout.right_open}, true}},
	{id = "rescan", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Rescan{}, true}},
	{id = "refresh_usage", label = "Refresh usage", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Refresh_Usage{}, len(c.s.usage) > 0}},
	{id = "refresh_shell_env", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Refresh_Shell_Env{}, true}},
	{id = "copy_control_token", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Copy_Control_Token{}, true}},
	{id = "check_updates", label = "Check for Updates…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Update_Check{}, true}},
	{id = "update_install", label = "Restart to update Deckhand", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Update_Install{}, (c.web ? upd.phase : update_view().phase) == .Ready}},
	{id = "reload_all_pi", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web {
			for &s in c.s.open_sessions do if t := session_pi_tab(&s); t != nil && t.status == .Running do return Pi_Reload_All{}, true
			return nil, false
		}
		return Pi_Reload_All{}, c.pi_running
	}},
	{id = "restart_updated_pi", label = "Restart pi tabs on the new pi", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web {
			for &s in c.s.open_sessions do if t := session_pi_tab(&s); t != nil && t.status == .Running && reload_outdated(t) do return Pi_Restart_Updated{}, true
			return nil, false
		}
		return Pi_Restart_Updated{}, c.pi_updated
	}},
	{id = "restart_changed_claude", label = "Restart Claude tabs for changed settings", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web {
			for x in running_claude() do if x.t.reload.stale do return Claude_Restart_Changed{}, true
			return nil, false
		}
		return Claude_Restart_Changed{}, c.stale
	}},
	{id = "restart_updated_claude", label = "Restart Claude tabs on the new Claude Code", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		if !c.web {
			for x in running_claude() do if claude_reload_outdated(x.t) do return Claude_Restart_Changed{update = true}, true
			return nil, false
		}
		return Claude_Restart_Changed{update = true}, c.updated
	}},
	{id = "restart_all_claude", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Claude_Restart_Changed{all = true}, c.web ? c.claude_running : len(running_claude()) > 0}},
	{id = "clear_filter", label = "Clear filter", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Filter{text = "", running = false, waiting = false, pinned = false}, sidebar_filtering()}},
	{id = "quick_running", label = "Filter: running", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Filter{running = !c.s.sidebar.only_running}, true}},
	{id = "quick_waiting", label = "Filter: waiting for you", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Filter{waiting = !c.s.sidebar.only_waiting}, true}},
	{id = "quick_pinned", label = "Filter: pinned", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Filter{pinned = !c.s.sidebar.only_pinned}, true}},
	{id = "show_hidden", label = "Show hidden projects and sessions", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Filter{show_hidden = !c.s.sidebar.show_hidden}, true}},
	{id = "quit", label = "Quit Deckhand", keys = "⌘Q", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Quit{}, true}},
	{id = "quit_stop_sessions", label = "Quit Deckhand and Stop All Sessions…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Quit{stop_sessions = true}, true}},
	{id = "next_needing_you", label = "Next needing you", keys = "⌥⌘A", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Next_Needing_You{}, true}},
	{id = "prev_needing_you", label = "Previous needing you", keys = "⌥⇧⌘A", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Next_Needing_You{back = true}, true}},
	{id = "mark_all_read", label = "Mark all sessions as read", keys = "⌥⇧⌘U", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Mark_All_Read{}, true}},
	{id = "show_sessions", label = "Sessions and projects", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Left_Tab{tab = .Sessions}, true}},
	{id = "show_files", label = "Files", keys = "⇧⌘E", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Left_Tab{tab = .Files}, true}},
	{id = "show_tools", label = "Project tools", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Left_Tab{tab = .Tools}, true}},
	{id = "show_tool_library", label = "Tool library", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"settings_tools"}, true}},
	{id = "show_project_settings", label = "Project settings", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Left_Tab{tab = .Project_Settings}, true}},
	{id = "open_folder", label = "Open in IDE…", keys = "⌘O", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"picker:open_folder"}, true}},
	{id = "files_toggle_ignored", label = "Hide ignored files", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Files_Hide_Ignored{hide = !c.s.files.hide_ignored}, true}},
	{id = "attention_view", label = "Toggle Attention view", keys = "⌥⌘.", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		shown := c.web || c.s.layout.left_open && c.s.layout.left_tab == .Sessions
		return Set_Sidebar_View{view = shown && c.s.sidebar.view == .Attention ? .Projects : .Attention}, true
	}},
	{id = "restart_without_mods", label = "Restart without mods", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Restart_Without_Mods{}, true}},
	{id = "jobs_pause_all", label = "Pause all jobs", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Jobs_Pause{}, !c.s.settings.jobs_paused}},
	{id = "jobs_resume_all", label = "Resume all jobs", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Jobs_Resume{}, c.s.settings.jobs_paused}},
	{id = "look_study06", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Theme{.Study06}, true}},
	{id = "look_graphite", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Theme{.Graphite}, true}},
	{id = "look_warm", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Theme{.Warm}, true}},
	{id = "look_ghostty", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Theme{.Ghostty}, true}},
	{id = "look_standard", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Theme{.Standard}, true}},
	{id = "look_deckhand", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Theme{.Deckhand}, true}},
	{id = "appearance_system", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Appearance{.System}, true}},
	{id = "appearance_light", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Appearance{.Light}, true}},
	{id = "appearance_dark", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Appearance{.Dark}, true}},
	{id = "text_small", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Text_Size{.Small}, true}},
	{id = "text_medium", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Text_Size{.Medium}, true}},
	{id = "text_default", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Text_Size{.Default}, true}},
	{id = "text_large", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Text_Size{.Large}, true}},
	{id = "bell_finished", label = "Finished: bell", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Bell{finished = .Finished in c.s.settings.bell_off}, true}},
	{id = "bell_waiting", label = "Needs you: bell", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Bell{waiting = .Waiting in c.s.settings.bell_off}, true}},
	{id = "bell_errors", label = "Errors: bell", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Bell{errors = .Errors in c.s.settings.bell_off}, true}},
	{id = "bell_jobs", label = "Jobs: bell", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Bell{jobs = .Jobs in c.s.settings.bell_off}, true}},
	{id = "bell_os_finished", label = "Finished: macOS notification", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_bell(c.s, .Finished, sound = false), true}},
	{id = "bell_sound_finished", label = "Finished: sound", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_bell(c.s, .Finished, sound = true), true}},
	{id = "bell_os_waiting", label = "Needs you: macOS notification", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_bell(c.s, .Waiting, sound = false), true}},
	{id = "bell_sound_waiting", label = "Needs you: sound", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_bell(c.s, .Waiting, sound = true), true}},
	{id = "bell_os_errors", label = "Errors: macOS notification", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_bell(c.s, .Errors, sound = false), true}},
	{id = "bell_sound_errors", label = "Errors: sound", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_bell(c.s, .Errors, sound = true), true}},
	{id = "bell_os_jobs", label = "Jobs: macOS notification", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_bell(c.s, .Jobs, sound = false), true}},
	{id = "bell_sound_jobs", label = "Jobs: sound", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_bell(c.s, .Jobs, sound = true), true}},
	{id = "pin_project", label = "Pin project", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		p := find_project(c.s.selected_project)
		return Set_Pinned{project_id = c.s.selected_project, pinned = true}, p != nil && project_pinned(p^) < 0
	}},
	{id = "unpin_project", label = "Unpin project", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		p := find_project(c.s.selected_project)
		return Set_Pinned{project_id = c.s.selected_project, pinned = false}, p != nil && project_pinned(p^) >= 0
	}},
	{id = "hide_project", label = "Hide project", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		p := find_project(c.s.selected_project)
		return Set_Hidden{project_id = c.s.selected_project, hidden = true}, p != nil && !project_hidden(p^)
	}},
	{id = "pin_session", label = "Pin session", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Pinned{pi_session_id = c.pi, pinned = true}, c.local_session && session_known(c.pi) && session_pinned(c.pi) < 0}},
	{id = "unpin_session", label = "Unpin session", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Pinned{pi_session_id = c.pi, pinned = false}, c.local_session && session_pinned(c.pi) >= 0}},
	{id = "hide_session", label = "Hide session", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Hidden{pi_session_id = c.pi, hidden = true}, c.local_session && session_known(c.pi) && !session_hidden(c.pi)}},
	{id = "sort_projects", label = "Sort projects (next order)", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Sort{section = .Projects, by = Sort_By((int(c.s.sidebar.sort[.Projects]) + 1) % len(Sort_By))}, true}},
	{id = "sort_sessions", label = "Sort sessions (next order)", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Sort{section = .Sessions, by = Sort_By((int(c.s.sidebar.sort[.Sessions]) + 1) % len(Sort_By))}, true}},
	{id = "sort_chats", label = "Sort chats (next order)", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Sort{section = .Chats, by = Sort_By((int(c.s.sidebar.sort[.Chats]) + 1) % len(Sort_By))}, true}},
	{id = "split_right", label = "Split pane right", keys = "⌘D", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Split_Pane{direction = .Right}, c.web ? c.cs != nil : c.local_session && len(c.tree.panes) < PANES_MAX}},
	{id = "split_down", label = "Split pane down", keys = "⇧⌘D", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Split_Pane{direction = .Down}, c.web ? c.cs != nil : c.local_session && len(c.tree.panes) < PANES_MAX}},
	{id = "close_pane", label = "Close pane (its tabs stay)", keys = "⇧⌘W", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		pane := c.tree != nil ? c.tree.focused_pane : 0
		return Close_Pane{pane}, (!c.web || pane != 0) && (c.web ? c.cs != nil : c.local_session) && len(c.tree.panes) > 1
	}},
	{id = "equalize_panes", label = "Even out panes", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Equalize_Panes{session = c.sid}, (c.web ? c.cs != nil : c.local_session) && len(c.tree.panes) > 1}},
	{id = "zoom_pane", label = "Zoom pane", keys = "⇧⌘↩", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Zoom_Pane{pane = c.web && c.tree != nil ? c.tree.focused_pane : 0}, (c.web ? c.cs != nil : c.local_session) && len(c.tree.panes) > 1}},
	{id = "focus_pane_left", label = "Focus pane left", keys = "⌃⌘←", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_neighbour(c, .Left, move = false)}},
	{id = "move_tab_left", label = "Move tab to the pane left", keys = "⌃⇧⌘←", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_neighbour(c, .Left, move = true)}},
	{id = "focus_pane_right", label = "Focus pane right", keys = "⌃⌘→", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_neighbour(c, .Right, move = false)}},
	{id = "move_tab_right", label = "Move tab to the pane right", keys = "⌃⇧⌘→", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_neighbour(c, .Right, move = true)}},
	{id = "focus_pane_up", label = "Focus pane up", keys = "⌃⌘↑", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_neighbour(c, .Up, move = false)}},
	{id = "move_tab_up", label = "Move tab to the pane above", keys = "⌃⇧⌘↑", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_neighbour(c, .Up, move = true)}},
	{id = "focus_pane_down", label = "Focus pane down", keys = "⌃⌘↓", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_neighbour(c, .Down, move = false)}},
	{id = "move_tab_down", label = "Move tab to the pane below", keys = "⌃⇧⌘↓", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_neighbour(c, .Down, move = true)}},
	{id = "tab_1", label = "Tab 1", keys = "⌘1", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_tab(c, 0)}},
	{id = "tab_2", label = "Tab 2", keys = "⌘2", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_tab(c, 1)}},
	{id = "tab_3", label = "Tab 3", keys = "⌘3", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_tab(c, 2)}},
	{id = "tab_4", label = "Tab 4", keys = "⌘4", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_tab(c, 3)}},
	{id = "tab_5", label = "Tab 5", keys = "⌘5", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_tab(c, 4)}},
	{id = "tab_6", label = "Tab 6", keys = "⌘6", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_tab(c, 5)}},
	{id = "tab_7", label = "Tab 7", keys = "⌘7", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_tab(c, 6)}},
	{id = "tab_8", label = "Tab 8", keys = "⌘8", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_tab(c, 7)}},
	{id = "tab_9", label = "Tab 9", keys = "⌘9", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_tab(c, 8)}},
	{id = "next_tab", label = "Next tab", keys = "⇧⌘]", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_tab_step(c, 1)}},
	{id = "next_session", label = "Next session", keys = "⌥⌘↓", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_session_step(c, 1)}},
	{id = "prev_tab", label = "Previous tab", keys = "⇧⌘[", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_tab_step(c, -1)}},
	{id = "prev_session", label = "Previous session", keys = "⌥⌘↑", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return ui_action_session_step(c, -1)}},
	{id = "session_1", label = "Go to open session 1", keys = "⌥⌘1", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Focus_Session{session = 0 < len(c.open) ? c.open[0] : 0}, 0 < len(c.open)}},
	{id = "session_2", label = "Go to open session 2", keys = "⌥⌘2", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Focus_Session{session = 1 < len(c.open) ? c.open[1] : 0}, 1 < len(c.open)}},
	{id = "session_3", label = "Go to open session 3", keys = "⌥⌘3", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Focus_Session{session = 2 < len(c.open) ? c.open[2] : 0}, 2 < len(c.open)}},
	{id = "session_4", label = "Go to open session 4", keys = "⌥⌘4", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Focus_Session{session = 3 < len(c.open) ? c.open[3] : 0}, 3 < len(c.open)}},
	{id = "session_5", label = "Go to open session 5", keys = "⌥⌘5", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Focus_Session{session = 4 < len(c.open) ? c.open[4] : 0}, 4 < len(c.open)}},
	{id = "session_6", label = "Go to open session 6", keys = "⌥⌘6", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Focus_Session{session = 5 < len(c.open) ? c.open[5] : 0}, 5 < len(c.open)}},
	{id = "recent_session", label = "Recent session", keys = "⌥⌘`", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Focus_Session{session = c.recent != nil ? c.recent.id : 0}, c.recent != nil}},
	{id = "least_recent_session", label = "Least recent session", keys = "⌥⇧⌘`", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Focus_Session{session = c.least != nil ? c.least.id : 0}, c.least != nil}},
	{id = "mark_unread", label = "Mark as unread", keys = "⇧⌘U", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {
		unread := Set_Unread{pi_session_id = c.pi, unread = true}
		if c.terminal do unread = {tab_id = c.tid, unread = true}
		return unread, c.local_session && !c.cs.home && (c.terminal || c.pi != "")
	}},
	{id = "deck_view", label = "Toggle Deck view", keys = "⇧⌘\\", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return deck_view_action(c.web)}},
	{id = "markdown_preview", label = "Markdown preview", keys = "⇧⌘V", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Markdown_Set_View{tab_id = c.tid, source = !c.source}, c.markdown}},
	{id = "inspect_ui", label = "Inspect UI", keys = "⌥⌘U", device = true},
	{id = "app_inspect", label = "Inspect app boxes", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return App_Inspect{tab_id = c.tid, on = true}, c.tab != nil && tab_kind_name(c.tab.kind) == "app"}},
	{id = "use_previous_core", label = "Use previous core", reason = "Window lifecycle"},
	{id = "restart_session_holder", label = "Restart session holder", reason = "Window lifecycle"},
	{id = "detach_window", label = "Detach window", reason = "Window lifecycle"},
	{id = "attach_window", label = "Attach window", reason = "Window lifecycle"},
	{id = "text_bigger", label = "Bigger text", keys = "⌘+", device = true},
	{id = "text_smaller", label = "Smaller text", keys = "⌘−", device = true},
	{id = "text_reset", label = "Actual text size", keys = "⌘0", device = true},
	{id = "markdown_edit", label = "Open in editor", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Markdown_Open{tab = c.tid}, c.markdown && c.local_session}},
	{id = "files_reveal_active", label = "Reveal active file in Files", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Files_Reveal{tab = c.tid}, c.file}},
	{id = "files_collapse_all", label = "Collapse all folders", reason = "Native project tree"},
	{id = "files_refresh", label = "Refresh files", device = true, make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return nil, c.root != ""}},
	{id = "search_project", label = "Search in project…", keys = "⇧⌘F", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"project_search"}, c.web || uv_files_root(c.s) != ""}},
	{id = "user_guide", label = "Deckhand user guide", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Markdown_Open{guide = true}, c.local_session && agent_guide_path() != ""}},
	{id = "save_file", label = "Save", keys = "⌘S", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return c.save, c.save.doc_id != 0}},
	{id = "find_in_file", label = "Find in file", keys = "⌘F", device = true, make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return nil, c.editor}},
	{id = "goto_symbol", label = "Go to symbol…", keys = "⇧⌘O", device = true, make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return nil, c.editor && c.symbols}},
	{id = "goto_line", label = "Go to line…", keys = "⌘L", device = true, make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return nil, c.editor}},
	{id = "select_next_occurrence", label = "Select next occurrence", reason = "Not in the web editor"},
	{id = "select_all_occurrences", label = "Select all occurrences", keys = "⇧⌘L", reason = "Not in the web editor"},
	{id = "add_cursor_above", label = "Add cursor above", reason = "Not in the web editor"},
	{id = "add_cursor_below", label = "Add cursor below", reason = "Not in the web editor"},
	{id = "toggle_wrap", label = "Toggle soft wrap", device = true, make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return nil, c.editor}},
	{id = "diff_head", label = "Diff with HEAD", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Diff_File{tab_id = c.tid, against = .Diff_Head}, c.file && c.repo}},
	{id = "term_find", label = "Find in terminal", device = true, make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return nil, c.terminal}},
	{id = "term_prev_prompt", label = "Previous prompt", keys = "⇧⌘↑", device = true, make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return nil, c.terminal}},
	{id = "term_next_prompt", label = "Next prompt", keys = "⇧⌘↓", device = true, make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return nil, c.terminal}},
	{id = "edit_ui", label = "Edit UI…", make = proc(c: ^Ui_Action_Context) -> (Command, bool) {return Set_Focus{"edit_ui"}, true}},
	{id = "files_reveal_finder", label = "Reveal in Finder", reason = "Finder"},
	{id = "reveal_file", label = "Reveal in Finder", reason = "Finder"},
	{id = "atlas_inbox_approve", label = "Atlas Inbox: turn on selected", reason = "Local proposal decision"},
	{id = "atlas_inbox_dismiss", label = "Atlas Inbox: dismiss", reason = "Local proposal decision"},
	{id = "atlas_inbox_dismiss_once", label = "Atlas Inbox: not now", reason = "Local proposal decision"},
	{id = "answer_action_item", label = "Answer open action item", reason = "Local answer sheet"},
}

ui_palette_actions :: proc(out: ^strings.Builder, s: ^State, current: u64, symbols: bool) {
	strings.write_string(out, `{"allowed":{`)
	// Commands with a dynamic argument supplied by the row.
	for id, i in ([]string{"machine_connect", "machine_login", "machine_install", "machine_linger", "machine_open_page", "machine_remove", "add_project", "new_app_tab"}) {
		if i != 0 do strings.write_byte(out, ',')
		json_quote(out, id)
		uv_b(out, ":", ui_palette_allowed(id))
	}
	strings.write_string(out, `},"items":[`)
	items := strings.builder_make(context.temp_allocator)
	b := &items
	row :: proc(b: ^strings.Builder, a: ^Ui_Action, cmd: Command, enabled: bool) {
		if len(strings.to_string(b^)) > 0 do strings.write_byte(b, ',')
		uv_s(b, `{"id":`, a.id)
		uv_s(b, `,"title":`, a.label != "" ? a.label : setting_action_label(a.id))
		if a.keys != "" do uv_s(b, `,"shortcut":`, a.keys)
		if a.device {
			uv_b(b, `,"device":`, true)
			uv_b(b, `,"enabled":`, enabled)
			strings.write_byte(b, '}')
			return
		}
		if cmd == nil {
			assert(a.reason != "")
			uv_s(b, `,"reason":`, a.reason)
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
	cs: ^Open_Session
	open := make([dynamic]u64, context.temp_allocator)
	recent, least: ^Open_Session
	for &os in s.open_sessions {
		if os.id == current do cs = &os
		if os.home || files_ad_hoc(&os) do continue
		append(&open, os.id)
		if os.id != current {
			if recent == nil || os.shown_at > recent.shown_at do recent = &os
			if least == nil || os.shown_at < least.shown_at do least = &os
		}
	}
	c := ui_action_context(s, cs, current, web = true)
	c.open, c.recent, c.least = open[:], recent, least
	c.strip = pane_strip(cs, cs != nil ? session_focused_pane(cs, s) : nil)
	c.symbols, c.repo, c.atlas = symbols, c.local_session && ui_palette_repo(cs), atlas_offered()
	if tab := c.tab; tab != nil {
		c.editor = c.local_session && tab_kind_name(tab.kind) == "editor"
		if et, ok := tab.kind.(Editor_Tab); ok && et.view == .File {
			c.file = c.editor
			for &d in s.docs do if d.path == et.path && !d.readonly && !d.conflict && !d.missing {
				c.save = {doc_id = u64(d.id), rev = d.rev}
				break
			}
		}
		if mt, ok := tab.kind.(Markdown_Tab); ok do c.markdown, c.source = true, mt.source
	}
	for &p in s.pending_confirmations do if !confirmation_mac_only(p.command) {
		c.cancel = p.id
		break
	}
	// Settings and Shortcuts only list the keys. Resolve handles only for an open palette.
	if s == &state && ui_focus_widget(s.focus_widget) == "palette" do c.root = ui_web_files_root()
	c.pi_running, c.pi_updated = ui_palette_pi_state(s)
	for x in running_claude() {
		c.claude_running = true
		if x.t.reload.stale do c.stale = true
		if claude_reload_outdated(x.t) do c.updated = true
	}
	shortcuts := settings_focus(s.focus_widget) || s.focus_widget == "shortcuts"
	for &a in UI_ACTIONS {
		if !shortcuts && strings.has_prefix(a.id, "tab_") do continue
		cmd: Command
		enabled := true
		if a.make != nil do cmd, enabled = a.make(&c)
		row(b, &a, cmd, enabled)
	}
	strings.write_string(out, strings.to_string(items))
	strings.write_string(out, "]}")
}
