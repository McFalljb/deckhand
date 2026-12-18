package main

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core"

// User-facing actions: the commands the menu bar (menubar.odin) and the shortcuts run by name,
// and the labels and shortcuts the Lua UI (ui/deckhand) shows for them. One row per action; to
// expose a new command, add a row.
// `make` builds the command from the current state; the palette submits it
// through the inbox as the user (caller ui), exactly as a click does, so
// confirmations apply. `make` returns false when the action does not apply
// now (no session, no closable tab); such actions are not listed.
//
// `prepare` (optional) runs UI-only steps first, like filling the rename
// field. `pick_folder` actions ask the OS for a folder first (platform).

Action :: struct {
	id:          string, // stable: recents, tests
	label:       string,
	title:       proc() -> string, // optional: a label that changes (the agent's name)
	keys:        string, // shortcut shown in the palette ("" = none)
	make:        proc() -> (core.Command, bool),
	detail:      proc() -> string, // optional: current value, shown muted
	checked:     proc() -> bool, // live switch state for Settings, menu checks and on/off detail
	toggle_name: string, // optional: what turns on/off ("Reduce motion")
	prepare:     proc(),
	pick_folder: bool, // make receives the picked folder in action_folder
	ui:          proc(), // runs instead of make's command (a UI step: the harness picker); make still says whether it applies
	no_palette:  bool, // a button and a shortcut only (the palette itself)
	// optional: a short toast once its command is sent ("Pinned"), for an action whose outcome
	// nothing on screen shows; read before it runs (a toggle says what it turns to)
	done:        proc() -> string,
}

// A toggle's toast: what it turns to ("Reduce motion on"), from whether it is on now.
turns :: proc(what: string, on_now: bool) -> string {return fmt.tprintf("%s %s", what, on_now ? "off" : "on")}

// Ordinary setting toggles: positive state, including for settings stored as *_off.
// Their typed commands set the opposite of what the controls show.
reduce_motion_on         :: proc() -> bool {return state.settings.reduce_motion}
dim_panes_on             :: proc() -> bool {return !state.settings.dim_panes_off}
prompt_rail_on           :: proc() -> bool {return !state.settings.prompt_rail_off}
separate_core_on         :: proc() -> bool {return state.settings.separate_core}
keep_sessions_on         :: proc() -> bool {return state.settings.keep_sessions}
remote_machines_on       :: proc() -> bool {return state.settings.remote_machines}
tidy_projects_on         :: proc() -> bool {return !state.settings.tidy_off}
memory_cross_project_on  :: proc() -> bool {return state.settings.memory_cross_project}

// File actions are offered by context alone. Only activation may look up
// the file, including the settings allowlist and project symlink checks.
settings_file_entry :: proc(group, label: string) -> (core.Command, bool) {
	return core.settings_file_action(group, label, core.cur() != nil ? 0 : state.home)
}

settings_file_edit :: proc(id: string) -> bool {
	return strings.has_prefix(id, "edit_") && id != "edit_ui"
}

// One-shot window request: the registry row determines its page and card.
@(private = "file")
settings_jump :: proc($row: string) {
	ui_bridge_request("settings:" + row)
	when row == "machine_add" do ui_bridge_focus_want("deckhand.settings", "input:machine_name")
	else when row != "machines" do ui_bridge_focus_want("deckhand.settings", "input:" + row)
	ui_do(core.Set_Focus{"settings"})
}

// The overlay focuses the Lua root shows (ui/deckhand/root.lua): an action's UI step.
@(private = "file")
lua_focus :: proc(widget: string) -> (core.Command, bool) {return core.Set_Focus{widget}, true}

// The gear's bell grid: the next choice for a group.
bell_os_step :: proc(g: core.Bell_Group) -> core.Set_Bell {
	c: core.Set_Bell
	c.macos[g] = core.os_when_next(core.bell_os_when(state.settings, g))
	return c
}
bell_os_detail :: proc(g: core.Bell_Group) -> string {return core.OS_WHEN_NAMES[core.bell_os_when(state.settings, g)]}
bell_sound_step :: proc(g: core.Bell_Group) -> core.Set_Bell {
	c: core.Set_Bell
	c.sound[g] = core.bell_sound_next(core.bell_sound_of(state.settings, g))
	return c
}
bell_sound_detail :: proc(g: core.Bell_Group) -> string {return core.BELL_SOUND_LABELS[core.bell_sound_of(state.settings, g)]}

// A Default flags row's hint: never echo possibly sensitive flags into the shared action list.
flags_default_hint :: proc(h: core.Harness) -> string {
	if state.settings.harness_flags[h] == "" do return "None · added before a tab's own flags, in the tabs you start"
	return "Configured · before a tab's own flags"
}

SORT_SHORT := [core.Sort_By]string{.Recent = "Recent", .Name = "Name", .Created = "Created", .Attention = "Attention"}

// The user's "New session" in project pid: the only harness at once, else the Lua picker
// (deckhand.picker, focus "picker").
new_session_ui :: proc(pid: u64) {
	p := core.find_project(pid)
	if p == nil do return
	for h in core.Harness do core.harness_installed_now(h) // looked up again (stat only): one installed since is offered
	items := core.new_session_choices(p, "")
	switch len(items) {
	case 0:
		if core.id_machine(pid) != 0 {
			toast_show(core.machine_no_harness_note(core.id_machine(pid)))
			ui_do_menu(core.New_Chat{project_id = pid}, "New session")
		} else do toast_show(core.NO_HARNESS, err = true)
	case 1:
		if h, ok := core.harness_of(items[0].cmd); ok do client_internal(core.Set_Last_Harness{harness = h})
		ui_do_menu(items[0].cmd, p.group == .Chats ? "New chat" : "New session")
	case:
		if p.group != .Chats && p.id != state.selected_project do ui_do(core.Select_Project{p.id})
		ui_bridge_request(p.group == .Chats ? "new_chat" : "new_session")
		ui_do(core.Set_Focus{"picker"})
	}
}

// The folder a pick_folder action got (valid while its make runs).
action_folder: string
// The subfolder the "folder_change" action sets (the row clicked).
folder_pick_kind: core.Folder_Kind

ACTIONS := [?]Action {
	{id = "palette", label = "Search or run a command", keys = "⌘K", no_palette = true, make = proc() -> (core.Command, bool) {return core.Set_Focus{"palette"}, true}},
	{id = "confirm_pending", label = "Confirm pending prompt", make = proc() -> (core.Command, bool) {
		if len(state.pending_confirmations) == 0 do return nil, false
		return nil, true
	}, ui = proc() {
		if len(state.pending_confirmations) == 0 do return
		tok := strings.clone(state.pending_confirmations[0].token, context.temp_allocator)
		if !bar_click_ok(tok) do return
		confirm_pending(tok)
	}, detail = proc() -> string {
		if len(state.pending_confirmations) == 0 do return ""
		return state.pending_confirmations[0].summary
	}},
	{id = "cancel_pending", label = "Cancel pending prompt", make = proc() -> (core.Command, bool) {
		if len(state.pending_confirmations) == 0 do return nil, false
		return nil, true
	}, ui = proc() {
		if len(state.pending_confirmations) == 0 do return
		tok := strings.clone(state.pending_confirmations[0].token, context.temp_allocator)
		if !bar_click_ok(tok) do return
		cancel_pending(tok)
	}, detail = proc() -> string {
		if len(state.pending_confirmations) == 0 do return ""
		return state.pending_confirmations[0].summary
	}},
	// a chat: outside any project (Chats); a session: in a project
	// New session always opens the picker. A chat can start immediately with a sole harness.
	{id = "new_menu", label = "New…", keys = "⌘N", make = proc() -> (core.Command, bool) {return core.Set_Focus{"picker:new"}, true}},
	{id = "new_chat", label = "New chat", make = proc() -> (core.Command, bool) {
		c := core.chats_project()
		if c == nil do return nil, false
		return core.New_Chat{project_id = c.id}, true
	}, ui = proc() {if c := core.chats_project(); c != nil do new_session_ui(c.id)}},
	{id = "new_session", label = "New session", keys = "⇧⌘N", make = proc() -> (core.Command, bool) {
		return core.Set_Focus{"picker:new_session"}, true
	}, detail = proc() -> string {
		p := core.find_project(state.selected_project)
		return p != nil && p.group != .Chats ? fmt.tprintf("in %s", core.project_name(p^)) : ""
	}},
	{id = "claude_skip_permissions", make = proc() -> (core.Command, bool) {
		return core.Set_Claude_Default_Flags{skip_permissions = !state.settings.claude_skip_permissions, harness = .Claude}, true
	}, detail = proc() -> string {return state.settings.claude_skip_permissions ? "Claude Code · on: --dangerously-skip-permissions in the tabs you start" : "Claude Code · off"}, done = proc() -> string {return turns("Skip permissions", state.settings.claude_skip_permissions)}},
	// Claude Code's usage (Settings › Harnesses & Accounts; core/usage_claude.odin)
	{id = "claude_usage_statusline", make = proc() -> (core.Command, bool) {
		return core.Set_Claude_Usage{statusline = state.settings.claude_usage_statusline_off}, true
	}, detail = proc() -> string {return state.settings.claude_usage_statusline_off ? "Claude Code · off" : "Claude Code · on: new and restarted tabs send their plan limits"}, done = proc() -> string {return turns("Show Claude usage", !state.settings.claude_usage_statusline_off)}},
	{id = "claude_usage_background", make = proc() -> (core.Command, bool) {
		return core.Set_Claude_Usage{background = state.settings.claude_usage_background_off}, true
	}, detail = proc() -> string {return state.settings.claude_usage_background_off ? "Claude Code · off" : "Claude Code · on: a headless claude's get_usage while USAGE shows"}, done = proc() -> string {return turns("Background Claude usage checks", !state.settings.claude_usage_background_off)}},
	// Default flags… per harness (Settings › Harnesses & Accounts; ui_flags.odin): the page's field
	{id = "claude_default_flags", title = proc() -> string {return "Default Claude Code flags…"}, make = proc() -> (core.Command, bool) {
		return core.Set_Harness_Flags{harness = .Claude, flags = state.settings.harness_flags[.Claude]}, true
	}, ui = proc() {settings_jump("claude_default_flags")}, detail = proc() -> string {return flags_default_hint(.Claude)}},
	{id = "codex_default_flags", title = proc() -> string {return "Default Codex flags…"}, make = proc() -> (core.Command, bool) {
		return core.Set_Harness_Flags{harness = .Codex, flags = state.settings.harness_flags[.Codex]}, true
	}, ui = proc() {settings_jump("codex_default_flags")}, detail = proc() -> string {return flags_default_hint(.Codex)}},
	{id = "agy_default_flags", title = proc() -> string {return "Default Antigravity flags…"}, make = proc() -> (core.Command, bool) {
		return core.Set_Harness_Flags{harness = .Agy, flags = state.settings.harness_flags[.Agy]}, true
	}, ui = proc() {settings_jump("agy_default_flags")}, detail = proc() -> string {return flags_default_hint(.Agy)}},
	{id = "copilot_default_flags", title = proc() -> string {return "Default Copilot flags…"}, make = proc() -> (core.Command, bool) {
		return core.Set_Harness_Flags{harness = .Copilot, flags = state.settings.harness_flags[.Copilot]}, true
	}, ui = proc() {settings_jump("copilot_default_flags")}, detail = proc() -> string {return flags_default_hint(.Copilot)}},
	{id = "pi_default_flags", title = proc() -> string {return "Default pi flags…"}, make = proc() -> (core.Command, bool) {
		return core.Set_Harness_Flags{harness = .Pi, flags = state.settings.harness_flags[.Pi]}, true
	}, ui = proc() {settings_jump("pi_default_flags")}, detail = proc() -> string {return flags_default_hint(.Pi)}},
	{id = "codex_full_access", make = proc() -> (core.Command, bool) {
		return core.Set_Claude_Default_Flags{skip_permissions = !state.settings.codex_full_access, harness = .Codex}, true
	}, detail = proc() -> string {return state.settings.codex_full_access ? "Codex · on: --dangerously-bypass-approvals-and-sandbox in the tabs you start" : "Codex · off"}, done = proc() -> string {return turns("Codex full access", state.settings.codex_full_access)}},
	{id = "claude_inline", title = proc() -> string {return "Claude inline mode"}, make = proc() -> (core.Command, bool) {
		return core.Set_Claude_Inline{on = state.settings.claude_inline_off}, true
	}, detail = proc() -> string {return state.settings.claude_inline_off ? "Claude Code · off: your tui setting" : "Claude Code · on: the classic renderer, the terminal keeps the scrollback"}, done = proc() -> string {return turns("Claude inline mode", !state.settings.claude_inline_off)}},
	{id = "codex_inline", make = proc() -> (core.Command, bool) {
		return core.Set_Codex_Inline{on = state.settings.codex_inline_off}, true
	}, detail = proc() -> string {return state.settings.codex_inline_off ? "Codex · off: full screen" : "Codex · on: --no-alt-screen, the terminal keeps the scrollback"}, done = proc() -> string {return turns("Codex inline mode", !state.settings.codex_inline_off)}},
	{id = "pi_inline", title = proc() -> string {return "pi inline mode"}, make = proc() -> (core.Command, bool) {
		return core.Set_Pi_Inline{on = state.settings.pi_inline_off}, true
	}, detail = proc() -> string {return state.settings.pi_inline_off ? "pi · off: pi's own TUI mode, full screen" : "pi · on: --tui-mode regular, the terminal keeps the scrollback"}, done = proc() -> string {return turns("pi inline mode", !state.settings.pi_inline_off)}},
	{id = "chats_dir", pick_folder = true, make = proc() -> (core.Command, bool) {
		if action_folder == "" do return core.Set_Folder{kind = .Chats, path = state.settings.folders[.Chats]}, true // listing
		return core.Set_Folder{kind = .Chats, path = action_folder}, true
	}, detail = proc() -> string {
		c := core.chats_project()
		return c != nil ? core.short_label(c.cwd) : ""
	}},
	{id = "chats_dir_default", label = "Chats folder: back to the default", make = proc() -> (core.Command, bool) {
		if !core.folder_custom(.Chats) do return nil, false
		return core.Set_Folder{kind = .Chats, path = ""}, true
	}, detail = proc() -> string {
		st := state.settings
		st.folders[.Chats] = ""
		return core.fs_display(core.folder_path(st, .Chats))
	}},
	// the chats folder's AGENTS.md (folders.odin): made with the starter if missing
	{id = "chat_instructions", label = "Edit chat instructions", make = proc() -> (core.Command, bool) {
		if core.cur() == nil do return nil, false
		d := core.chats_cwd()
		name := core.context_file(d)
		if name == "" do name = "AGENTS.md"
		return core.Open_File{path = fmt.tprintf("%s/%s", d, name)}, true
	}, prepare = proc() {
		if !os.is_dir(core.chats_cwd()) do os.make_directory_all(core.chats_cwd())
		core.chats_instructions_ensure(core.date_stamp())
	}},
	{id = "new_shell_tab", label = "New shell tab", keys = "⌘T", make = proc() -> (core.Command, bool) {
		cs := core.cur_view() // another machine's session: a shell there (machine_route.odin)
		if cs == nil do return nil, false
		return core.New_Shell_Tab{session = cs.id}, true
	}},
	// Claude Code (claude.odin): claude with Deckhand's plugin, in the session on screen's folder
	{id = "new_claude_tab", label = "New Claude tab", keys = "⌥⌘T", title = proc() -> string {return core.claude_label("New Claude tab")}, make = proc() -> (core.Command, bool) {
		cs := core.cur()
		if cs == nil || cs.missing do return nil, false // in chats and Atlas too
		if cs.machine != 0 && !core.claude_offered(cs.id) do return nil, false // another machine's: its Claude Code (harness.odin)
		return core.New_Claude_Tab{session = cs.id, harness = .Claude}, true
	}},
	// Codex (codex.odin): codex in the session on screen's folder
	{id = "new_codex_tab", label = "New Codex tab", title = proc() -> string {return core.codex_label("New Codex tab")}, make = proc() -> (core.Command, bool) {
		cs := core.cur()
		if cs == nil || cs.missing do return nil, false
		if cs.machine != 0 && !core.codex_offered(cs.id) do return nil, false // another machine's: its Codex (harness.odin)
		return core.New_Claude_Tab{session = cs.id, harness = .Codex}, true
	}},
	// Antigravity (agy.odin): agy in the session on screen's folder, this Mac's only
	{id = "new_agy_tab", label = "New Antigravity tab", title = proc() -> string {return core.agy_label("New Antigravity tab")}, make = proc() -> (core.Command, bool) {
		cs := core.cur()
		if cs == nil || cs.missing || !core.agy_offered(cs.id) do return nil, false
		return core.New_Claude_Tab{session = cs.id, harness = .Agy}, true
	}},
	// Copilot (copilot.odin): copilot in the session on screen's folder, this Mac's only
	{id = "new_copilot_tab", label = "New Copilot tab", title = proc() -> string {return core.copilot_label("New Copilot tab")}, make = proc() -> (core.Command, bool) {
		cs := core.cur()
		if cs == nil || cs.missing || !core.copilot_offered(cs.id) do return nil, false
		return core.New_Claude_Tab{session = cs.id, harness = .Copilot}, true
	}},
	// Carry the form in the focus command, as on web. A separate window request
	// can be consumed by the idle picker before the core changes focus.
	{id = "new_session_flags", label = "New session with flags…", make = proc() -> (core.Command, bool) {
		p := core.find_project(state.selected_project) // a chat has its own New chat, without flags
		return core.Set_Focus{"picker:new_session_flags"}, p != nil && p.group != .Chats
	}},
	{id = "new_claude_tab_flags", label = "New Claude tab with flags…", make = proc() -> (core.Command, bool) {
		return core.Set_Focus{"picker:new_claude_tab_flags"}, core.cur() != nil && !core.cur().missing && core.claude_offered(core.cur().id)
	}},
	{id = "new_codex_tab_flags", label = "New Codex tab with flags…", make = proc() -> (core.Command, bool) {
		return core.Set_Focus{"picker:new_codex_tab_flags"}, core.cur() != nil && !core.cur().missing && core.codex_offered(core.cur().id)
	}},
	{id = "new_agy_tab_flags", label = "New Antigravity tab with flags…", make = proc() -> (core.Command, bool) {
		return core.Set_Focus{"picker:new_agy_tab_flags"}, core.cur() != nil && !core.cur().missing && core.agy_offered(core.cur().id)
	}},
	{id = "new_copilot_tab_flags", label = "New Copilot tab with flags…", make = proc() -> (core.Command, bool) {
		return core.Set_Focus{"picker:new_copilot_tab_flags"}, core.cur() != nil && !core.cur().missing && core.copilot_offered(core.cur().id)
	}},
	{id = "claude_held_send", label = "Claude: send the waiting message now", make = proc() -> (core.Command, bool) {
		t := core.active_tab()
		if t == nil do return nil, false
		if ct, is := t.kind.(core.Claude_Tab); !is || len(ct.held) == 0 do return nil, false
		return core.Claude_Held_Op{tab_id = t.id, op = "send"}, true
	}},
	{id = "claude_held_drop", label = "Claude: drop the waiting messages", make = proc() -> (core.Command, bool) {
		t := core.active_tab()
		if t == nil do return nil, false
		if ct, is := t.kind.(core.Claude_Tab); !is || len(ct.held) == 0 do return nil, false
		return core.Claude_Held_Op{tab_id = t.id, op = "drop"}, true
	}},
	// browser tabs (browser_nav.odin): a blank page in the session on screen, its URL field focused
	{id = "new_browser_tab", label = "New browser tab", make = proc() -> (core.Command, bool) {
		cs := core.cur()
		if cs == nil do return nil, false
		return core.Browser_Open{session = cs.id}, true
	}},
	{id = "browser_back", label = "Browser: back", make = proc() -> (core.Command, bool) {
		bt, id := browser_shown()
		if bt == nil || !bt.can_back do return nil, false
		return core.Browser_Back{id}, true
	}},
	{id = "browser_forward", label = "Browser: forward", make = proc() -> (core.Command, bool) {
		bt, id := browser_shown()
		if bt == nil || !bt.can_forward do return nil, false
		return core.Browser_Forward{id}, true
	}},
	{id = "browser_reload", label = "Browser: reload page", make = proc() -> (core.Command, bool) {
		bt, id := browser_shown()
		if bt == nil do return nil, false
		return core.Browser_Reload{id}, true
	}},
	// browser tabs' polish (browser_polish.odin): the keys (⌘F, ⌘+, ⌘−, ⌘0) are the page's while a
	// browser tab is on screen; the menu bar's items with those keys stay the editor's and the text's
	{id = "browser_find", label = "Browser: find in page", make = proc() -> (core.Command, bool) {
		b := tab_browser()
		if b == nil || b.cef == 0 do return nil, false
		return core.Set_Focus{"browser_find"}, true
	}, prepare = browser_find_prepare},
	{id = "browser_zoom_in", label = "Browser: zoom in", make = proc() -> (core.Command, bool) {return browser_zoom_action(.In)}},
	{id = "browser_zoom_out", label = "Browser: zoom out", make = proc() -> (core.Command, bool) {return browser_zoom_action(.Out)}},
	{id = "browser_zoom_reset", label = "Browser: actual size", make = proc() -> (core.Command, bool) {return browser_zoom_action(.Reset)}},
	{id = "browser_devtools", label = "Browser: DevTools", make = proc() -> (core.Command, bool) {
		b := tab_browser()
		if b == nil || b.cef == 0 do return nil, false
		p := page_extras[b.tab_id]
		return core.Browser_Devtools{tab_id = b.tab_id, x = -1, y = -1, close = p != nil && p.devtools}, true
	}},
	// the agent strip's buttons (browser_agent.odin), also when a narrow pane cuts its toolbar short
	{id = "browser_agent_takeover", label = "Browser: take over from the agent", make = proc() -> (core.Command, bool) {
		t := browser_agent_shown()
		if t == nil || t.user_control do return nil, false
		return core.Browser_Agent_Take_Over{tab_id = t.tab_id, on = true}, true
	}},
	{id = "browser_agent_handback", label = "Browser: hand back to the agent", make = proc() -> (core.Command, bool) {
		t := browser_agent_shown()
		if t == nil || !t.user_control do return nil, false
		return core.Browser_Agent_Take_Over{tab_id = t.tab_id, on = false}, true
	}},
	{id = "browser_agent_stop", label = "Browser: stop the agent", make = proc() -> (core.Command, bool) {
		t := browser_agent_shown()
		if t == nil do return nil, false
		return core.Browser_Agent_Stop{t.tab_id}, true
	}},
	{id = "browser_external", label = "Browser: open in default browser", make = proc() -> (core.Command, bool) {
		bt, id := browser_shown()
		if bt == nil || !browser_external_ok(bt.url) do return nil, false
		return core.Browser_External{id}, true
	}},
	{id = "browser_open_popup", label = "Browser: open the blocked popup", make = proc() -> (core.Command, bool) {
		bt, id := browser_shown()
		if bt == nil || bt.blocked_popup == "" do return nil, false
		return core.Browser_Popup{tab_id = id, open = true}, true
	}},
	{id = "browser_downloads", label = "Browser: show downloads folder", make = proc() -> (core.Command, bool) {
		if tab_browser() == nil do return nil, false
		return core.Browser_Download{download_id = 0, op = .Reveal}, true
	}},
	{id = "close_tab", label = "Close tab", keys = "⌘W", make = proc() -> (core.Command, bool) {
		cs := core.cur_view() // another machine's: closed there
		if cs == nil || len(cs.tabs) == 0 do return nil, false
		tab := core.active_tab_view()
		if tab == nil || tab.pinned || tab.id == core.session_main_tab(cs) do return nil, false // pinned and main tabs stay
		return core.Close_Tab{tab_id = tab.id}, true
	}, prepare = proc() {
		// the user's own close (the menu bar's, the palette's): ⇧⌘T reopens it (closed_tabs.odin);
		// only the user runs actions (agents, scripts and control callers send Close_Tab)
		if tab := core.active_tab_view(); tab != nil do closed_tab_record(tab.id)
	}},
	// the Changes tab (changes.odin): the session's checkout
	{id = "changes_open", label = "Show changes", make = proc() -> (core.Command, bool) {
		cs := core.cur()
		if cs == nil || core.changes_root_of(cs.cwd) == "" do return nil, false
		return core.Changes_Open{session = cs.id}, true
	}, detail = proc() -> string {
		cs := core.cur()
		if cs == nil do return ""
		r := core.changes_repo(core.changes_root_of(cs.cwd))
		if r == nil || !r.loaded do return ""
		n := core.changes_count(r)
		return n == 1 ? "1 file" : fmt.tprintf("%d files", n)
	}},
	{id = "restart_session", label = "Restart session", make = proc() -> (core.Command, bool) {
		cs := core.cur_view() // another machine's: restarted there (machine_route.odin)
		if !core.restart_session_offered(cs) do return nil, false
		return core.Restart_Session{session = cs.id}, true
	}},
	{id = "close_session", label = "Close session", make = proc() -> (core.Command, bool) {
		cs := core.cur_view() // another machine's: closed there
		if cs == nil || cs.home do return nil, false
		return core.Close_Session{session = cs.id}, true
	}},
	// the window remembers the tabs the user closed by hand (closed_tabs.odin): "No closed tab to reopen" when none
	{id = "reopen_closed_tab", label = "Reopen closed tab", keys = "⇧⌘T", make = proc() -> (core.Command, bool) {return nil, true}, ui = closed_tab_reopen},
	{id = "ask_agent", label = "Ask Atlas…", title = proc() -> string {return fmt.tprintf("Ask %s…", core.agent_name())}, make = proc() -> (core.Command, bool) {
		if !core.atlas_offered() do return nil, false // Atlas runs on pi (harness.odin)
		return core.Set_Home{open = true}, true
	}, ui = atlas_chat_open},
	// pi's own model selector in Atlas's terminal (agent.odin)
	{id = "agent_model", title = proc() -> string {return core.setting_title("atlas_model")}, make = proc() -> (core.Command, bool) {
		if !core.atlas_offered() do return nil, false
		return core.Agent_Model_Picker{}, true
	}, prepare = proc() {atlas_want_section("chat")}, detail = proc() -> string {m := core.agent_model_short(); return m != "" ? m : "pi's default"}},
	{id = "agent_model_pop", label = "Atlas's model…", title = proc() -> string {return core.setting_title("atlas_model")}, no_palette = true, make = proc() -> (core.Command, bool) {
		if !core.atlas_offered() do return nil, false
		return core.Agent_Model_Picker{}, true
	}, prepare = proc() {atlas_want_section("chat")}, detail = proc() -> string {m := core.agent_model_short(); return m != "" ? m : "pi's default"}},
	{id = "atlas_learns", checked = core.agent_memory_enabled, toggle_name = "Agent memory", make = proc() -> (core.Command, bool) {
		return core.Set_Atlas_Learns{on = !core.agent_memory_enabled()}, true
	}},
	{id = "memory_cross_project", checked = memory_cross_project_on, toggle_name = "Cross-project memory search", make = proc() -> (core.Command, bool) {
		return core.Set_Memory_Cross_Project{on = !memory_cross_project_on()}, true
	}},
	// Atlas's prompt file (<data dir>/atlas/ATLAS.md), in an editor tab
	{id = "agent_prompt", label = "Atlas: edit prompt", title = proc() -> string {return fmt.tprintf("%s: edit prompt", core.agent_name())}, make = proc() -> (core.Command, bool) {
		if core.cur() == nil || core.home_root == "" do return nil, false
		p := core.agent_prompt_ensure()
		if p == "" do return nil, false
		return core.Open_File{path = p}, true
	}},
	// Direct section jumps into Atlas's page (deckhand.atlas opens on the section: atlas_open_section)
	{id = "atlas_tab_chat", label = "Atlas: Chat", make = proc() -> (core.Command, bool) {
		if !core.atlas_offered() do return nil, false
		return core.Set_Home{open = true}, true
	}, ui = atlas_chat_open},
	{id = "atlas_tab_inbox", label = "Atlas: Inbox", make = proc() -> (core.Command, bool) {
		if !core.atlas_offered() do return nil, false
		return nil, true
	}, ui = proc() {atlas_open_section("inbox")}},
	{id = "atlas_tab_memory", label = "Atlas: Memory", make = proc() -> (core.Command, bool) {
		if !core.atlas_offered() do return nil, false
		return nil, true
	}, ui = proc() {atlas_open_section("memory")}},
	{id = "atlas_tab_history_safety", label = "Atlas: Activity & Audit", make = proc() -> (core.Command, bool) {
		if !core.atlas_offered() do return nil, false
		return nil, true
	}, ui = proc() {atlas_open_section("log")}},
	{id = "atlas_tab_skills_rules", label = "Atlas: Instructions & Skills", make = proc() -> (core.Command, bool) {
		if !core.atlas_offered() do return nil, false
		return nil, true
	}, ui = proc() {ui_do(core.Set_Focus{"settings_crew"})}},
	{id = "atlas_tab_mods", label = "Atlas: Mods", make = proc() -> (core.Command, bool) {
		if !core.atlas_offered() do return nil, false
		return nil, true
	}, ui = proc() {ui_do(core.Set_Left_Tab{tab = .Mods, keep_layout = true})}},
	{id = "atlas_tab_jobs", label = "Atlas: Jobs", make = proc() -> (core.Command, bool) {
		if !core.atlas_offered() do return nil, false
		return nil, true
	}, ui = proc() {ui_do(core.Set_Left_Tab{tab = .All_Jobs, keep_layout = true})}},
	// the Mods page: every Lua mod as a card (mods.lua, mod_open.odin)
	{id = "show_mods", label = "Show mods", make = proc() -> (core.Command, bool) {
		return core.Set_Left_Tab{tab = .Mods, keep_layout = true}, true
	}},
	// Atlas's jobs (jobs.odin, ui_jobs.odin)
	{id = "show_jobs", make = proc() -> (core.Command, bool) {
		return core.Set_Left_Tab{tab = .Jobs}, true
	}, detail = proc() -> string {return state.jobs_unread > 0 ? fmt.tprintf("%d unread", state.jobs_unread) : ""}},
	{id = "job_new", label = "New job", make = proc() -> (core.Command, bool) {
		if core.folder_of(.Jobs) == "" do return nil, false
		return core.Set_Left_Tab{tab = .Jobs}, true
	}, prepare = proc() {ui_bridge_request("job_new")}},
	// the main folder and its subfolders (folders.odin), the first-run sheet (ui_setup.odin)
	{id = "setup", make = proc() -> (core.Command, bool) {
		return core.Setup_Sheet{open = true}, true
	}, detail = proc() -> string {return state.settings.home_dir != "" ? core.fs_display(state.settings.home_dir) : "no main folder"}},
	{id = "home_dir", pick_folder = true, make = proc() -> (core.Command, bool) {
		if action_folder == "" do return core.Set_Home_Dir{path = state.settings.home_dir}, true // listing
		return core.Set_Home_Dir{path = action_folder}, true
	}, detail = proc() -> string {return state.settings.home_dir != "" ? core.fs_display(state.settings.home_dir) : "not set"}},
	// a subfolder's Change… (the Settings tab's Folders group: folder_pick_kind first)
	{id = "folder_change", label = "Change…", no_palette = true, pick_folder = true, make = proc() -> (core.Command, bool) {
		if action_folder == "" do return core.Set_Folder{kind = folder_pick_kind, path = state.settings.folders[folder_pick_kind]}, true
		return core.Set_Folder{kind = folder_pick_kind, path = action_folder}, true
	}},
	// Settings → Claude accounts → Add account…: a Claude Code config folder (claude_accounts.odin)
	{id = "claude_account_add", pick_folder = true, make = proc() -> (core.Command, bool) {
		if action_folder == "" do return nil, false
		return core.Add_Claude_Account{dir = action_folder, harness = .Claude}, true
	}},
	// Settings → Codex accounts → Add account…: a Codex home (claude_accounts.odin with harness .Codex)
	{id = "codex_account_add", pick_folder = true, make = proc() -> (core.Command, bool) {
		if action_folder == "" do return nil, false
		return core.Add_Claude_Account{dir = action_folder, harness = .Codex}, true
	}},
	// Settings → Antigravity accounts → Add account…: an agy profile folder, used in place (agy_accounts.odin)
	{id = "agy_account_add", pick_folder = true, make = proc() -> (core.Command, bool) {
		if action_folder == "" do return nil, false
		return core.Add_Antigravity_Account{dir = action_folder}, true
	}},
	{id = "jobs_pause_all", label = "Pause all jobs", make = proc() -> (core.Command, bool) {
		if state.settings.jobs_paused do return nil, false
		return core.Jobs_Pause{}, true
	}, done = proc() -> string {return "Jobs paused"}},
	{id = "jobs_resume_all", label = "Resume all jobs", make = proc() -> (core.Command, bool) {
		if !state.settings.jobs_paused do return nil, false
		return core.Jobs_Resume{}, true
	}, done = proc() -> string {return "Jobs resumed"}},
	{id = "jobs_stop_all", label = "Stop all running jobs", make = proc() -> (core.Command, bool) {
		for r in state.jobs do if r.running do return core.Job_Stop{}, true
		return nil, false
	}},
	{id = "toggle_agent", label = "Toggle Atlas", title = proc() -> string {return fmt.tprintf("Toggle %s", core.agent_name())}, keys = "⌘J", make = proc() -> (core.Command, bool) {
		if !core.atlas_offered() do return nil, false // Atlas runs on pi (harness.odin)
		return core.Set_Home{open = !state.home_open}, true
	}, detail = proc() -> string {return state.home_open ? "shown" : ""}},
	{id = "agent_notify", title = proc() -> string {return core.setting_title("agent_notify")}, make = proc() -> (core.Command, bool) {
		return core.Set_Notify{on = state.settings.notify_off}, true
	}, detail = proc() -> string {return state.settings.notify_off ? "off" : "on"}, done = proc() -> string {return turns(core.setting_title("agent_notify"), !state.settings.notify_off)}},
	// the bell (notify.odin, ui_bell.odin)
	{id = "notifications", label = "Notifications", make = proc() -> (core.Command, bool) {
		return core.Set_Focus{"notifications"}, true
	}, detail = proc() -> string {n := core.notices_unread(); return n > 0 ? fmt.tprintf("%d unread", n) : ""}},
	{id = "notifications_read", label = "Notifications: mark all read", make = proc() -> (core.Command, bool) {
		if core.notices_unread() == 0 do return nil, false
		return core.Notifications_Mark_Read{all = true}, true
	}},
	{id = "notifications_clear", label = "Notifications: clear", make = proc() -> (core.Command, bool) {
		if len(state.notices.items) == 0 do return nil, false
		return core.Notifications_Clear{}, true
	}},
	{id = "bell_finished", label = "Finished: bell", make = proc() -> (core.Command, bool) {
		return core.Set_Bell{finished = .Finished in state.settings.bell_off}, true
	}, detail = proc() -> string {return .Finished in state.settings.bell_off ? "off" : "on"}, done = proc() -> string {return turns("Finished in the bell:", .Finished not_in state.settings.bell_off)}},
	{id = "bell_waiting", label = "Needs you: bell", make = proc() -> (core.Command, bool) {
		return core.Set_Bell{waiting = .Waiting in state.settings.bell_off}, true
	}, detail = proc() -> string {return .Waiting in state.settings.bell_off ? "off" : "on"}, done = proc() -> string {return turns("Needs you in the bell:", .Waiting not_in state.settings.bell_off)}},
	{id = "bell_errors", label = "Errors: bell", make = proc() -> (core.Command, bool) {
		return core.Set_Bell{errors = .Errors in state.settings.bell_off}, true
	}, detail = proc() -> string {return .Errors in state.settings.bell_off ? "off" : "on"}, done = proc() -> string {return turns("Errors in the bell:", .Errors not_in state.settings.bell_off)}},
	{id = "bell_jobs", label = "Jobs: bell", make = proc() -> (core.Command, bool) {
		return core.Set_Bell{jobs = .Jobs in state.settings.bell_off}, true
	}, detail = proc() -> string {return .Jobs in state.settings.bell_off ? "off" : "on"}, done = proc() -> string {return turns("Jobs in the bell:", .Jobs not_in state.settings.bell_off)}},
	// the gear's grid (ui_toolbar.odin): each steps to the next choice
	{id = "bell_os_waiting", label = "Needs you: macOS notification", make = proc() -> (core.Command, bool) {return bell_os_step(.Waiting), true}, detail = proc() -> string {return bell_os_detail(.Waiting)}},
	{id = "bell_os_finished", label = "Finished: macOS notification", make = proc() -> (core.Command, bool) {return bell_os_step(.Finished), true}, detail = proc() -> string {return bell_os_detail(.Finished)}},
	{id = "bell_os_errors", label = "Errors: macOS notification", make = proc() -> (core.Command, bool) {return bell_os_step(.Errors), true}, detail = proc() -> string {return bell_os_detail(.Errors)}},
	{id = "bell_os_jobs", label = "Jobs: macOS notification", make = proc() -> (core.Command, bool) {return bell_os_step(.Jobs), true}, detail = proc() -> string {return bell_os_detail(.Jobs)}},
	{id = "bell_sound_waiting", label = "Needs you: sound", make = proc() -> (core.Command, bool) {return bell_sound_step(.Waiting), true}, detail = proc() -> string {return bell_sound_detail(.Waiting)}},
	{id = "bell_sound_finished", label = "Finished: sound", make = proc() -> (core.Command, bool) {return bell_sound_step(.Finished), true}, detail = proc() -> string {return bell_sound_detail(.Finished)}},
	{id = "bell_sound_errors", label = "Errors: sound", make = proc() -> (core.Command, bool) {return bell_sound_step(.Errors), true}, detail = proc() -> string {return bell_sound_detail(.Errors)}},
	{id = "bell_sound_jobs", label = "Jobs: sound", make = proc() -> (core.Command, bool) {return bell_sound_step(.Jobs), true}, detail = proc() -> string {return bell_sound_detail(.Jobs)}},
	{id = "bell_dock", make = proc() -> (core.Command, bool) {
		return core.Set_Bell{dock = state.settings.bell_dock_off}, true
	}, detail = proc() -> string {return state.settings.bell_dock_off ? "off" : "on (sessions waiting for you)"}, done = proc() -> string {return turns("Dock badge", !state.settings.bell_dock_off)}},
	{id = "toggle_left", label = "Toggle left column", keys = "⌘B", make = proc() -> (core.Command, bool) {
		return core.Set_Layout{left_open = !state.layout.left_open}, true
	}},
	{id = "toggle_right", label = "Toggle right panels", keys = "⌥⌘B", make = proc() -> (core.Command, bool) {
		return core.Set_Layout{right_open = !state.layout.right_open}, true
	}},
	// the Settings page in the centre (ui_settings_page.odin): the user's only, as its focus widget
	{id = "settings", label = "Settings…", keys = "⌘,", make = proc() -> (core.Command, bool) {
		return core.Set_Focus{"settings"}, true // deckhand.settings (ui/deckhand/root.lua)
	}},
	{id = "quick_settings", label = "Quick settings", no_palette = true, make = proc() -> (core.Command, bool) {
		return core.Set_Focus{"settings"}, true
	}},
	{id = "edit_pi_settings", label = "Edit pi settings (settings.json)", make = proc() -> (core.Command, bool) {return settings_file_entry("pi", "settings.json")}},
	{id = "edit_pi_models", label = "Edit pi models (models.json)", make = proc() -> (core.Command, bool) {return settings_file_entry("pi", "models.json")}},
	{id = "edit_pi_agents_md", label = "Edit global AGENTS.md", make = proc() -> (core.Command, bool) {return settings_file_entry("pi", "AGENTS.md")}},
	{id = "edit_project_settings", label = "Edit project pi settings (.pi/settings.json)", make = proc() -> (core.Command, bool) {return settings_file_entry("project", ".pi/settings.json")}},
	// Claude Code's (settings_files.odin: the Settings tab's Claude groups; listed once Claude Code has its folder)
	{id = "edit_claude_settings", label = "Edit Claude settings (settings.json)", make = proc() -> (core.Command, bool) {return settings_file_entry("claude", "settings.json")}},
	{id = "edit_claude_md", label = "Edit global CLAUDE.md", make = proc() -> (core.Command, bool) {return settings_file_entry("claude", "CLAUDE.md")}},
	{id = "edit_claude_project_settings", label = "Edit project Claude settings", make = proc() -> (core.Command, bool) {return settings_file_entry("claude-project", ".claude/settings.json")}, detail = proc() -> string {return ".claude/settings.json"}},
	{id = "shortcuts", keys = "⌘/", make = proc() -> (core.Command, bool) {
		return core.Set_Focus{"shortcuts"}, true // Settings on its Keyboard section (deckhand.settings)
	}},
	{id = "look_study06", make = proc() -> (core.Command, bool) {return core.Set_Theme{.Study06}, true}, detail = proc() -> string {return state.settings.theme == .Study06 ? "current" : ""}},
	{id = "look_graphite", make = proc() -> (core.Command, bool) {return core.Set_Theme{.Graphite}, true}, detail = proc() -> string {return state.settings.theme == .Graphite ? "current" : ""}},
	{id = "look_warm", make = proc() -> (core.Command, bool) {return core.Set_Theme{.Warm}, true}, detail = proc() -> string {return state.settings.theme == .Warm ? "current" : ""}},
	{id = "look_ghostty", make = proc() -> (core.Command, bool) {return core.Set_Theme{.Ghostty}, true}, detail = proc() -> string {return state.settings.theme == .Ghostty ? "current" : ""}},
	{id = "appearance_system", make = proc() -> (core.Command, bool) {return core.Set_Appearance{.System}, true}, detail = proc() -> string {return state.settings.appearance == .System ? (state.system_light ? "current (light)" : "current (dark)") : ""}},
	{id = "appearance_light", make = proc() -> (core.Command, bool) {return core.Set_Appearance{.Light}, true}, detail = proc() -> string {return state.settings.appearance == .Light ? "current" : ""}},
	{id = "appearance_dark", make = proc() -> (core.Command, bool) {return core.Set_Appearance{.Dark}, true}, detail = proc() -> string {return state.settings.appearance == .Dark ? "current" : ""}},
	{id = "text_small", make = proc() -> (core.Command, bool) {return core.Set_Text_Size{.Small}, true}, detail = proc() -> string {return state.settings.text_size == .Small ? "current" : ""}},
	{id = "text_medium", make = proc() -> (core.Command, bool) {return core.Set_Text_Size{.Medium}, true}, detail = proc() -> string {return state.settings.text_size == .Medium ? "current" : ""}},
	{id = "text_default", make = proc() -> (core.Command, bool) {return core.Set_Text_Size{.Default}, true}, detail = proc() -> string {return state.settings.text_size == .Default ? "current" : ""}},
	{id = "text_large", make = proc() -> (core.Command, bool) {return core.Set_Text_Size{.Large}, true}, detail = proc() -> string {return state.settings.text_size == .Large ? "current" : ""}},
	{id = "reduce_motion", checked = reduce_motion_on, toggle_name = "Reduce motion", make = proc() -> (core.Command, bool) {
		return core.Set_Reduce_Motion{on = !reduce_motion_on()}, true
	}},
	{id = "dim_panes", checked = dim_panes_on, toggle_name = "Dim inactive panes", make = proc() -> (core.Command, bool) {
		return core.Set_Dim_Panes{on = !dim_panes_on()}, true
	}},
	{id = "prompt_rail", checked = prompt_rail_on, toggle_name = "Prompt rail", make = proc() -> (core.Command, bool) {
		return core.Set_Prompt_Rail{on = !prompt_rail_on()}, true
	}},
	{id = "rescan", make = proc() -> (core.Command, bool) {return core.Rescan{}, true}, done = proc() -> string {return "Rescanning sessions…"}},
	// the USAGE section's accounts read now (core usage.odin): only while it has accounts (Codex installed)
	{id = "refresh_usage", label = "Refresh usage", make = proc() -> (core.Command, bool) {
		if len(state.usage) == 0 do return nil, false
		return core.Refresh_Usage{}, true
	}, detail = proc() -> string {return "plan limits, from each agent"}},
	{id = "usage_page", label = "Usage", make = proc() -> (core.Command, bool) {return lua_focus("usage")}, detail = proc() -> string {return "plan limits and per-provider token & cost totals"}},
	// login_env.odin: Dock and Finder launches only (a terminal's environment is that terminal's)
	{id = "refresh_shell_env", make = proc() -> (core.Command, bool) {return core.Refresh_Shell_Env{}, true}, detail = proc() -> string {
		return core.login_env.gui ? "new tabs only" : "uses the terminal's"
	}},
	{id = "copy_control_token", make = proc() -> (core.Command, bool) {return core.Copy_Control_Token{}, true}, detail = proc() -> string {return "for deckhand --ctl"}},
	{id = "separate_core", checked = separate_core_on, make = proc() -> (core.Command, bool) {
		return core.Set_Separate_Core{on = !separate_core_on()}, true
	}},
	// machines.odin (on by default): links to the machines in Settings › Machines
	{id = "remote_machines", checked = remote_machines_on, make = proc() -> (core.Command, bool) {
		return core.Set_Remote_Machines{on = !remote_machines_on()}, true
	}},
	// the machines themselves: the same add field, commands and Settings group as the sidebar's
	// with Machines over SSH off: its Settings row (Turn on) and why, never turned on for the user
	{id = "machine_add", make = proc() -> (core.Command, bool) {
		return core.Set_Focus{"settings"}, true // Settings › Machines: its add field and its switch
	}, ui = proc() {
		settings_jump("machine_add")
		if !state.settings.remote_machines do toast_show("Turn on Machines over SSH to add a machine")
	}, detail = proc() -> string {return "over ssh"}},
	{id = "machines_settings", label = "Machines settings…", make = proc() -> (core.Command, bool) {
		return core.Set_Focus{"settings"}, state.settings.remote_machines || state.settings.machines_reachable
	}, ui = proc() {settings_jump("machines")}},
	// a separate core only (core_handover.odin): the sessions go back to the core before the last update
	{id = "use_previous_core", label = "Use previous core", make = proc() -> (core.Command, bool) {
		return core.Core_Handover{to = core.CORE_PREVIOUS}, client_separate()
	}, detail = proc() -> string {return "background core"}},
	{id = "keep_sessions", checked = keep_sessions_on, toggle_name = "Keep sessions running", make = proc() -> (core.Command, bool) {
		return core.Set_Keep_Sessions{on = !keep_sessions_on()}, true
	}},
	// development builds only (holder_restart.odin, the core's): the session holder re-execs into
	// this build's holder binary in place; sessions keep running
	{id = "restart_session_holder", label = "Restart session holder", make = proc() -> (core.Command, bool) {
		return nil, core.holder_restart_offered()
	}, ui = proc() {client_internal(core.Holder_Restart{})}, detail = proc() -> string {return "development build: upgrade in place, sessions keep running"}},
	// development builds only (client.odin, tabhost_route.odin): the window plays gone, so agents'
	// page, app and file-view calls answer no_window (M4's case, now); Attach window brings it back
	{id = "detach_window", label = "Detach window", make = proc() -> (core.Command, bool) {
		return nil, core.TEST_HOOKS && client.attached && !client_separate() // a separate core's window: ⌘Q closes it for real
	}, ui = client_detach, detail = proc() -> string {return "development build: agents' page and app calls answer no_window"}},
	{id = "attach_window", label = "Attach window", make = proc() -> (core.Command, bool) {
		return nil, core.TEST_HOOKS && client.detached
	}, ui = client_reattach, detail = proc() -> string {return "development build: the window is the core's client again"}},
	{id = "tidy_projects", checked = tidy_projects_on, make = proc() -> (core.Command, bool) {
		return core.Set_Tidy_Projects{on = !tidy_projects_on()}, true
	}},
	// Deckhand's own updates (update.odin)
	{id = "check_updates", label = "Check for Updates…", make = proc() -> (core.Command, bool) {return core.Update_Check{}, true}, detail = proc() -> string {
		if core.update_view().offered do return fmt.tprintf("%s available", core.update_view().release.version)
		return core.update_view().current != "" ? fmt.tprintf("Deckhand %s", core.update_view().current) : ""
	}},
	{id = "update_checks", make = proc() -> (core.Command, bool) {
		return core.Set_Update_Check{on = core.update_view().checks_off}, true
	}, detail = proc() -> string {return core.update_view().checks_off ? "off" : "on (about once a day)"}, done = proc() -> string {return turns("Update checks", !core.update_view().checks_off)}},
	{id = "update_install", label = "Restart to update Deckhand", make = proc() -> (core.Command, bool) {
		if core.update_view().phase != .Ready do return nil, false
		return core.Update_Install{}, true
	}, detail = proc() -> string {return core.update_view().release.version}},
	// hot reload (reload.odin): /reload every pi tab; restart them on a new pi
	{id = "reload_all_pi", make = proc() -> (core.Command, bool) {
		for &s in state.open_sessions do if t := core.session_pi_tab(&s); t != nil && t.status == .Running do return core.Pi_Reload_All{}, true
		return nil, false
	}},
	{id = "restart_updated_pi", label = "Restart pi tabs on the new pi", make = proc() -> (core.Command, bool) {
		for &s in state.open_sessions do if t := core.session_pi_tab(&s); t != nil && t.status == .Running && core.reload_outdated(t) do return core.Pi_Restart_Updated{}, true
		return nil, false
	}, detail = proc() -> string {return state.reload.pi_version != "" ? fmt.tprintf("pi %s", state.reload.pi_version) : ""}},
	// Claude tabs (claude_reload.odin): no /reload; a restart resumes each conversation, always confirmed
	{id = "restart_changed_claude", label = "Restart Claude tabs for changed settings", make = proc() -> (core.Command, bool) {
		for x in core.running_claude() do if x.t.reload.stale do return core.Claude_Restart_Changed{}, true
		return nil, false
	}},
	{id = "restart_updated_claude", label = "Restart Claude tabs on the new Claude Code", make = proc() -> (core.Command, bool) {
		for x in core.running_claude() do if core.claude_reload_outdated(x.t) do return core.Claude_Restart_Changed{update = true}, true
		return nil, false
	}, detail = proc() -> string {return state.reload.claude.version != "" ? fmt.tprintf("Claude Code %s", core.claude_version_label(state.reload.claude.version)) : ""}},
	{id = "restart_all_claude", make = proc() -> (core.Command, bool) {
		if len(core.running_claude()) == 0 do return nil, false
		return core.Claude_Restart_Changed{all = true}, true
	}},
	{id = "open_folder", label = "Open in IDE…", keys = "⌘O", make = proc() -> (core.Command, bool) {
		return core.Set_Focus{"picker:open_folder"}, true
	}},
	{id = "open_folder_browse", label = "Choose folder…", no_palette = true, pick_folder = true, make = proc() -> (core.Command, bool) {
		return core.Open_Workspace{path = action_folder}, true
	}},
	{id = "add_project", label = "Add project…", pick_folder = true, make = proc() -> (core.Command, bool) {
		if action_folder == "" do return core.Add_Project{}, true // listing: always available
		return core.Add_Project{cwd = action_folder}, true
	}},
	{id = "rename_project", label = "Rename project", make = proc() -> (core.Command, bool) {
		p := core.find_project(state.selected_project)
		return core.Set_Focus{"picker:rename_project"}, p != nil && p.group != .Chats
	}},
	// the left column (sidebar.odin): pins, hiding, filter, sort
	// the Bridge's session filter (deckhand.sidebar's field) takes the keyboard; Esc clears it
	{id = "filter", label = "Filter projects and sessions", keys = "⌥⇧⌘F", make = proc() -> (core.Command, bool) {return nil, true}, ui = proc() {
		if !state.layout.left_open do ui_do(core.Set_Layout{left_open = true})
		ui_bridge_focus_want("deckhand.sidebar", "filter")
	}},
	{id = "clear_filter", label = "Clear filter", make = proc() -> (core.Command, bool) {
		if !core.sidebar_filtering() do return nil, false
		return core.Set_Filter{text = "", running = false, waiting = false, pinned = false}, true
	}},
	{id = "quick_running", label = "Filter: running", make = proc() -> (core.Command, bool) {return core.Set_Filter{running = !state.sidebar.only_running}, true}, detail = proc() -> string {return state.sidebar.only_running ? "on" : "off"}},
	{id = "quick_waiting", label = "Filter: waiting for you", make = proc() -> (core.Command, bool) {return core.Set_Filter{waiting = !state.sidebar.only_waiting}, true}, detail = proc() -> string {return state.sidebar.only_waiting ? "on" : "off"}},
	{id = "quick_pinned", label = "Filter: pinned", make = proc() -> (core.Command, bool) {return core.Set_Filter{pinned = !state.sidebar.only_pinned}, true}, detail = proc() -> string {return state.sidebar.only_pinned ? "on" : "off"}},
	{id = "show_hidden", label = "Show hidden projects and sessions", make = proc() -> (core.Command, bool) {return core.Set_Filter{show_hidden = !state.sidebar.show_hidden}, true}, detail = proc() -> string {return state.sidebar.show_hidden ? "on" : "off"}},
	{id = "pin_project", label = "Pin project", make = proc() -> (core.Command, bool) {
		p := core.find_project(state.selected_project)
		if p == nil || core.project_pinned(p^) >= 0 do return nil, false
		return core.Set_Pinned{project_id = p.id, pinned = true}, true
	}, detail = proc() -> string {p := core.find_project(state.selected_project); return p != nil ? core.project_name(p^) : ""}, done = proc() -> string {return "Pinned"}},
	{id = "unpin_project", label = "Unpin project", make = proc() -> (core.Command, bool) {
		p := core.find_project(state.selected_project)
		if p == nil || core.project_pinned(p^) < 0 do return nil, false
		return core.Set_Pinned{project_id = p.id, pinned = false}, true
	}, detail = proc() -> string {p := core.find_project(state.selected_project); return p != nil ? core.project_name(p^) : ""}, done = proc() -> string {return "Unpinned"}},
	{id = "hide_project", label = "Hide project", make = proc() -> (core.Command, bool) {
		p := core.find_project(state.selected_project)
		if p == nil || core.project_hidden(p^) do return nil, false
		return core.Set_Hidden{project_id = p.id, hidden = true}, true
	}, detail = proc() -> string {p := core.find_project(state.selected_project); return p != nil ? core.project_name(p^) : ""}},
	{id = "pin_session", label = "Pin session", make = proc() -> (core.Command, bool) {
		cs := core.cur()
		if cs == nil || !core.session_known(cs.pi_session_id) || core.session_pinned(cs.pi_session_id) >= 0 do return nil, false
		return core.Set_Pinned{pi_session_id = cs.pi_session_id, pinned = true}, true
	}, done = proc() -> string {return "Pinned"}},
	{id = "unpin_session", label = "Unpin session", make = proc() -> (core.Command, bool) {
		cs := core.cur()
		if cs == nil || core.session_pinned(cs.pi_session_id) < 0 do return nil, false
		return core.Set_Pinned{pi_session_id = cs.pi_session_id, pinned = false}, true
	}, done = proc() -> string {return "Unpinned"}},
	{id = "hide_session", label = "Hide session", make = proc() -> (core.Command, bool) {
		cs := core.cur()
		if cs == nil || !core.session_known(cs.pi_session_id) || core.session_hidden(cs.pi_session_id) do return nil, false
		return core.Set_Hidden{pi_session_id = cs.pi_session_id, hidden = true}, true
	}},
	{id = "sort_projects", label = "Sort projects (next order)", make = proc() -> (core.Command, bool) {return next_sort(.Projects), true}, detail = proc() -> string {return SORT_SHORT[state.sidebar.sort[.Projects]]}},
	{id = "sort_sessions", label = "Sort sessions (next order)", make = proc() -> (core.Command, bool) {return next_sort(.Sessions), true}, detail = proc() -> string {return SORT_SHORT[state.sidebar.sort[.Sessions]]}},
	{id = "sort_chats", label = "Sort chats (next order)", make = proc() -> (core.Command, bool) {return next_sort(.Chats), true}, detail = proc() -> string {return SORT_SHORT[state.sidebar.sort[.Chats]]}},
	{id = "quit", label = "Quit Deckhand", keys = "⌘Q", make = proc() -> (core.Command, bool) {return core.Quit{}, true}},
	{id = "quit_stop_sessions", label = "Quit Deckhand and Stop All Sessions…", make = proc() -> (core.Command, bool) {return core.Quit{stop_sessions = true}, true}},
	// the terminals' and the editor's text size (the menu bar's View menu)
	{id = "text_bigger", label = "Bigger text", keys = "⌘+", make = proc() -> (core.Command, bool) {
		pt := int(term_text_pt())
		if pt >= core.TERM_TEXT_MAX do return nil, false
		return core.Set_Terminal_Text_Size{pt = pt + 1}, true
	}, detail = proc() -> string {return fmt.tprintf("%d pt", int(term_text_pt()))}},
	{id = "text_smaller", label = "Smaller text", keys = "⌘−", make = proc() -> (core.Command, bool) {
		pt := int(term_text_pt())
		if pt <= core.TERM_TEXT_MIN do return nil, false
		return core.Set_Terminal_Text_Size{pt = pt - 1}, true
	}, detail = proc() -> string {return fmt.tprintf("%d pt", int(term_text_pt()))}},
	{id = "text_reset", label = "Actual text size", keys = "⌘0", make = proc() -> (core.Command, bool) {
		if state.settings.term_text_pt == 0 do return nil, false
		return core.Set_Terminal_Text_Size{pt = 0}, true
	}},
	// panes (panes_commands.odin, ui_panes.odin; the Window menu)
	{id = "split_right", label = "Split pane right", keys = "⌘D", make = proc() -> (core.Command, bool) {return pane_split_action(.Right)}},
	{id = "split_down", label = "Split pane down", keys = "⇧⌘D", make = proc() -> (core.Command, bool) {return pane_split_action(.Down)}},
	{id = "close_pane", label = "Close pane (its tabs stay)", keys = "⇧⌘W", make = proc() -> (core.Command, bool) {
		cs := core.cur()
		if cs == nil || len(core.visible_tree(cs).panes) <= 1 do return nil, false
		return core.Close_Pane{pane = core.visible_tree(cs).focused_pane}, true
	}},
	{id = "equalize_panes", label = "Even out panes", make = proc() -> (core.Command, bool) {
		cs := core.cur()
		if cs == nil || len(core.visible_tree(cs).panes) <= 1 do return nil, false
		return core.Equalize_Panes{session = cs.id}, true
	}},
	// the focused pane fills the session's pane area, and back (ui_pane_motion.odin)
	{id = "zoom_pane", label = "Zoom pane", keys = "⇧⌘↩", title = proc() -> string {return pane_zoomed_now() ? "Restore panes" : "Zoom pane"}, make = proc() -> (core.Command, bool) {return pane_zoom_action()}},
	{id = "focus_pane_left", label = "Focus pane left", keys = "⌃⌘←", make = proc() -> (core.Command, bool) {return pane_focus_action(.Left)}},
	{id = "focus_pane_right", label = "Focus pane right", keys = "⌃⌘→", make = proc() -> (core.Command, bool) {return pane_focus_action(.Right)}},
	{id = "focus_pane_up", label = "Focus pane up", keys = "⌃⌘↑", make = proc() -> (core.Command, bool) {return pane_focus_action(.Up)}},
	{id = "focus_pane_down", label = "Focus pane down", keys = "⌃⌘↓", make = proc() -> (core.Command, bool) {return pane_focus_action(.Down)}},
	{id = "move_tab_left", label = "Move tab to the pane left", keys = "⌃⇧⌘←", make = proc() -> (core.Command, bool) {return pane_move_action(.Left)}},
	{id = "move_tab_right", label = "Move tab to the pane right", keys = "⌃⇧⌘→", make = proc() -> (core.Command, bool) {return pane_move_action(.Right)}},
	{id = "move_tab_up", label = "Move tab to the pane above", keys = "⌃⇧⌘↑", make = proc() -> (core.Command, bool) {return pane_move_action(.Up)}},
	{id = "move_tab_down", label = "Move tab to the pane below", keys = "⌃⇧⌘↓", make = proc() -> (core.Command, bool) {return pane_move_action(.Down)}},
	// tabs and sessions in order (the Window menu)
	{id = "next_tab", label = "Next tab", keys = "⇧⌘]", make = proc() -> (core.Command, bool) {return tab_step(1)}, ui = proc() {tab_step_run(1)}},
	{id = "prev_tab", label = "Previous tab", keys = "⇧⌘[", make = proc() -> (core.Command, bool) {return tab_step(-1)}, ui = proc() {tab_step_run(-1)}},
	{id = "tab_1", label = "Tab 1", keys = "⌘1", no_palette = true, make = proc() -> (core.Command, bool) {return tab_nth(0)}, ui = proc() {tab_nth_run(0)}},
	{id = "tab_2", label = "Tab 2", keys = "⌘2", no_palette = true, make = proc() -> (core.Command, bool) {return tab_nth(1)}, ui = proc() {tab_nth_run(1)}},
	{id = "tab_3", label = "Tab 3", keys = "⌘3", no_palette = true, make = proc() -> (core.Command, bool) {return tab_nth(2)}, ui = proc() {tab_nth_run(2)}},
	{id = "tab_4", label = "Tab 4", keys = "⌘4", no_palette = true, make = proc() -> (core.Command, bool) {return tab_nth(3)}, ui = proc() {tab_nth_run(3)}},
	{id = "tab_5", label = "Tab 5", keys = "⌘5", no_palette = true, make = proc() -> (core.Command, bool) {return tab_nth(4)}, ui = proc() {tab_nth_run(4)}},
	{id = "tab_6", label = "Tab 6", keys = "⌘6", no_palette = true, make = proc() -> (core.Command, bool) {return tab_nth(5)}, ui = proc() {tab_nth_run(5)}},
	{id = "tab_7", label = "Tab 7", keys = "⌘7", no_palette = true, make = proc() -> (core.Command, bool) {return tab_nth(6)}, ui = proc() {tab_nth_run(6)}},
	{id = "tab_8", label = "Tab 8", keys = "⌘8", no_palette = true, make = proc() -> (core.Command, bool) {return tab_nth(7)}, ui = proc() {tab_nth_run(7)}},
	{id = "tab_9", label = "Tab 9", keys = "⌘9", no_palette = true, make = proc() -> (core.Command, bool) {return tab_nth(8)}, ui = proc() {tab_nth_run(8)}},
	{id = "next_session", label = "Next session", keys = "⌥⌘↓", make = proc() -> (core.Command, bool) {return session_step(1)}},
	{id = "prev_session", label = "Previous session", keys = "⌥⌘↑", make = proc() -> (core.Command, bool) {return session_step(-1)}},
	// the core picks where (core/needing_you.odin): "Nothing needs you" when nothing does
	{id = "next_needing_you", label = "Next needing you", keys = "⌥⌘A", make = proc() -> (core.Command, bool) {return core.Next_Needing_You{}, true}},
	{id = "prev_needing_you", label = "Previous needing you", keys = "⌥⇧⌘A", make = proc() -> (core.Command, bool) {return core.Next_Needing_You{back = true}, true}},
	// "finished, not seen" by hand (core/agent_status.odin's set_unread, as the row menu's Mark as unread)
	{id = "mark_unread", label = "Mark as unread", keys = "⇧⌘U", make = mark_unread},
	// the core decides per tab as it applies (core/mark_read.odin): "Marked N as read", "Nothing unread"
	{id = "mark_all_read", label = "Mark all sessions as read", keys = "⌥⇧⌘U", make = proc() -> (core.Command, bool) {return core.Mark_All_Read{}, true}},
	// the session shown before this one, as ⌘-Tab between two apps (shown_at); ⌥⇧⌘`: the one shown
	// longest ago. ⌘ chords: ⌃⇥ is the programs' (a Kitty-protocol vim, an app, a page); ⌘` alone is macOS's
	{id = "recent_session", label = "Recent session", keys = "⌥⌘`", make = proc() -> (core.Command, bool) {return session_recent(false)}},
	{id = "least_recent_session", label = "Least recent session", keys = "⌥⇧⌘`", make = proc() -> (core.Command, bool) {return session_recent(true)}},
	// the Open section's rows as ordered now (sidebar_open)
	{id = "session_1", label = "Go to open session 1", keys = "⌥⌘1", make = proc() -> (core.Command, bool) {return session_nth(0)}, detail = proc() -> string {return session_nth_title(0)}},
	{id = "session_2", label = "Go to open session 2", keys = "⌥⌘2", make = proc() -> (core.Command, bool) {return session_nth(1)}, detail = proc() -> string {return session_nth_title(1)}},
	{id = "session_3", label = "Go to open session 3", keys = "⌥⌘3", make = proc() -> (core.Command, bool) {return session_nth(2)}, detail = proc() -> string {return session_nth_title(2)}},
	{id = "session_4", label = "Go to open session 4", keys = "⌥⌘4", make = proc() -> (core.Command, bool) {return session_nth(3)}, detail = proc() -> string {return session_nth_title(3)}},
	{id = "session_5", label = "Go to open session 5", keys = "⌥⌘5", make = proc() -> (core.Command, bool) {return session_nth(4)}, detail = proc() -> string {return session_nth_title(4)}},
	{id = "session_6", label = "Go to open session 6", keys = "⌥⌘6", make = proc() -> (core.Command, bool) {return session_nth(5)}, detail = proc() -> string {return session_nth_title(5)}},
	// the guide's copy in the data dir (agent.odin), in a Markdown tab: read-only (editor_load)
	{id = "user_guide", label = "Deckhand user guide", make = proc() -> (core.Command, bool) {
		p := core.agent_guide_path()
		if core.cur() == nil || p == "" || !os.exists(p) do return nil, false
		return core.Markdown_Open{path = p}, true
	}},
	// the Markdown tab (markdown_view.odin): an editor's .md file as a document, or a Markdown tab's other view
	{id = "markdown_preview", label = "Markdown preview", keys = "⇧⌘V", make = proc() -> (core.Command, bool) {
		tab := core.active_tab()
		if tab == nil do return nil, false
		if mt, is := tab.kind.(core.Markdown_Tab); is do return core.Markdown_Set_View{tab_id = tab.id, source = !mt.source}, true
		e := tab_editor()
		if e == nil || e.view != .File || e.refused != "" || !core.md_is_markdown_path(e.path) do return nil, false
		return core.Markdown_Open{path = e.path}, true
	}, detail = proc() -> string {
		tab := core.active_tab()
		if tab == nil do return ""
		if mt, is := tab.kind.(core.Markdown_Tab); is do return mt.source ? "show the preview" : "show the source"
		return "open in a Markdown tab"
	}},
	{id = "markdown_edit", label = "Open in editor", make = proc() -> (core.Command, bool) {
		tab := core.active_tab()
		if tab == nil do return nil, false
		mt, is := tab.kind.(core.Markdown_Tab)
		if !is do return nil, false
		return core.Open_File{path = mt.path}, true
	}},
	{id = "app_inspect", label = "Inspect app boxes", make = proc() -> (core.Command, bool) {
		a := tab_app()
		if a == nil do return nil, false
		return core.App_Inspect{tab_id = a.tab_id, on = !a.inspect}, true
	}, detail = proc() -> string {
		a := tab_app()
		return a != nil && a.inspect ? "on" : "off"
	}},
	// editor (editor_*.odin)
	{id = "open_file", label = "Open file…", keys = "⌘P", make = proc() -> (core.Command, bool) {
		if core.ui_focus_widget(state.focus_widget) == "palette" && (state.focus_widget == "palette:open_file" || ui_bridge_requested.id == "open_file") do return core.Set_Focus{""}, true
		if core.fs_base_dir() == "" || core.cur() == nil do return nil, false
		return core.Set_Focus{"palette"}, true
	}, prepare = proc() {ui_bridge_request("open_file")}},
	{id = "save_file", label = "Save", keys = "⌘S", make = proc() -> (core.Command, bool) {
		e := active_editor()
		if e == nil || e.view != .File || e.refused != "" do return nil, false
		return core.Save_File{e.tab_id}, true
	}},
	{id = "find_in_file", label = "Find in file", keys = "⌘F", make = proc() -> (core.Command, bool) {
		e := active_editor()
		if e == nil || e.refused != "" do return nil, false
		return core.Set_Focus{"editor_find"}, true
	}, prepare = proc() {if e := active_editor(); e != nil do e.bar = .Find}},
	// terminal search and OSC 133 prompt jumping (term_search.odin): ⌘F opens the find bar on a
	// terminal/agent tab (same shortcut as Find in file); ⇧⌘↑ / ⇧⌘↓ jump between shell prompts.
	{id = "term_find", label = "Find in terminal", make = proc() -> (core.Command, bool) {
		if term_search_target() == nil do return nil, false
		return core.Set_Focus{"term_find"}, true
	}, prepare = proc() {term_search_prepare(term_search_target())}},
	{id = "term_prev_prompt", label = "Previous prompt", keys = "⇧⌘↑", make = proc() -> (core.Command, bool) {
		return nil, term_search_target() != nil
	}, ui = proc() {term_jump_prompt(term_search_target(), -1)}},
	{id = "term_next_prompt", label = "Next prompt", keys = "⇧⌘↓", make = proc() -> (core.Command, bool) {
		return nil, term_search_target() != nil
	}, ui = proc() {term_jump_prompt(term_search_target(), 1)}},
	{id = "search_project", label = "Search in project…", keys = "⇧⌘F", make = proc() -> (core.Command, bool) {
		return core.Set_Focus{"project_search"}, core.uv_files_root(state) != ""
	}},
	{id = "goto_symbol", label = "Go to symbol…", keys = "⇧⌘O", make = proc() -> (core.Command, bool) {
		e := active_editor()
		return nil, e != nil && e.view == .File && e.refused == "" && !e.image_tab
	}, ui = proc() {
		if state.focus_widget != "" do ui_do(core.Set_Focus{""})
		ed_outline_toggle(active_editor(), {app.pane.x, app.pane.y}, false)
	}},
	{id = "peek_next_needing_you", label = "Peek at next needing you", keys = "⌃⌥⌘A", make = proc() -> (core.Command, bool) {
		return lua_focus("fleet")
	}, prepare = proc() {
		_, tab := core.next_needing_target()
		ui_bridge_request("peek_next_needing_you", tab != nil ? tab.id : 0)
	}},
	{id = "files_reveal_active", label = "Reveal active file in Files", make = proc() -> (core.Command, bool) {
		e := active_editor()
		if e == nil || e.view != .File do return nil, false
		return core.Files_Reveal{path = e.path}, true
	}, prepare = proc() {ui_do(core.Set_Left_Tab{tab = .Files})}},
	{id = "goto_line", label = "Go to line…", keys = "⌘L", make = proc() -> (core.Command, bool) {
		e := active_editor()
		if e == nil || e.refused != "" || md_preview_for(e) != nil do return nil, false
		return core.Set_Focus{"editor_goto"}, true
	}, prepare = proc() {
		if e := active_editor(); e != nil {
			e.bar = .Goto
			tf_set(&e.find.goto_line, "")
		}
	}},
	{id = "select_next_occurrence", label = "Select next occurrence", make = proc() -> (core.Command, bool) {
		e := active_editor()
		return nil, e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab
	}, ui = proc() {
		if e := active_editor(); e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab {
			ed_select_next_occurrence(e)
		}
	}, detail = proc() -> string {return "⌘D"}},
	{id = "select_all_occurrences", label = "Select all occurrences", keys = "⇧⌘L", make = proc() -> (core.Command, bool) {
		e := active_editor()
		return nil, e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab
	}, ui = proc() {
		if e := active_editor(); e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab {
			ed_select_all_occurrences(e)
		}
	}},
	{id = "add_cursor_above", label = "Add cursor above", make = proc() -> (core.Command, bool) {
		e := active_editor()
		return nil, e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab
	}, ui = proc() {
		if e := active_editor(); e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab {
			ed_add_cursor_vertical(e, -1)
		}
	}, detail = proc() -> string {return "⌥⌘↑"}},
	{id = "add_cursor_below", label = "Add cursor below", make = proc() -> (core.Command, bool) {
		e := active_editor()
		return nil, e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab
	}, ui = proc() {
		if e := active_editor(); e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab {
			ed_add_cursor_vertical(e, 1)
		}
	}, detail = proc() -> string {return "⌥⌘↓"}},
	{id = "toggle_wrap", label = "Toggle soft wrap", make = proc() -> (core.Command, bool) {
		e := active_editor()
		if e == nil || md_preview_for(e) != nil do return nil, false
		return core.Set_Wrap{e.tab_id, !e.wrap}, true
	}, detail = proc() -> string {
		e := active_editor()
		return e != nil && e.wrap ? "on" : "off"
	}},
	{id = "diff_head", label = "Diff with HEAD", make = proc() -> (core.Command, bool) {
		e := active_editor()
		if e == nil || e.tab_id == 0 || e.view != .File || e.refused != "" || !e.git.in_repo do return nil, false
		return core.Diff_File{e.tab_id, .Diff_Head}, true
	}},
	// the Deck (no session on screen), and from it back to the session it took off screen (else
	// the first open one)
	{id = "deck_view", label = "Toggle Deck view", keys = "⇧⌘\\", make = proc() -> (core.Command, bool) {
		return core.deck_view_action()
	}},
	{id = "attention_view", label = "Toggle Attention view", keys = "⌥⌘.", make = proc() -> (core.Command, bool) {
		shown := state.layout.left_open && state.layout.left_tab == .Sessions
		return core.Set_Sidebar_View{view = shown && state.sidebar.view == .Attention ? .Projects : .Attention}, true
	}},
	{id = "show_sessions", label = "Sessions and projects", make = proc() -> (core.Command, bool) {
		return core.Set_Left_Tab{tab = .Sessions}, true
	}},
	// the IDE's Project Files (deckhand.work's IDE mode: the files tab maps to it)
	{id = "show_files", label = "Files", keys = "⇧⌘E", make = proc() -> (core.Command, bool) {
		return core.Set_Left_Tab{tab = .Files}, true
	}},
	{id = "show_tools", label = "Project tools", make = proc() -> (core.Command, bool) {
		return core.Set_Left_Tab{tab = .Tools}, true
	}},
	{id = "show_tool_library", label = "Tool library", make = proc() -> (core.Command, bool) {return core.Set_Focus{"settings_tools"}, true}},
	{id = "show_project_settings", label = "Project settings", make = proc() -> (core.Command, bool) {
		return core.Set_Left_Tab{tab = .Project_Settings}, true
	}},
	// the Lua root's dialogs by their focus (ui/deckhand/root.lua OVERLAYS)
	{id = "show_fleet", label = "Fleet", make = proc() -> (core.Command, bool) {return lua_focus("fleet")}, ui = proc() {lua_overlay_toggle("fleet")}},
	{id = "inspect_ui", label = "Inspect UI", keys = "⌥⌘U", make = proc() -> (core.Command, bool) {return nil, true}, ui = inspect_toggle},
	{id = "edit_ui", label = "Edit UI…", make = proc() -> (core.Command, bool) {return lua_focus("edit_ui")}, ui = proc() {lua_overlay_toggle("edit_ui")}},
	{id = "new_dry_dock", label = "New Dry Dock…", make = proc() -> (core.Command, bool) {return lua_focus("dry_dock")}, ui = proc() {lua_overlay_toggle("dry_dock")}},
	{id = "files_collapse_all", label = "Collapse all folders", make = proc() -> (core.Command, bool) {
		root := core.uv_files_root(state)
		if root == "" do return nil, false
		return core.Files_Collapse_All{root = root}, true
	}, done = proc() -> string {return "Folders collapsed"}},
	// the header's eye: gitignored rows leave the tree (and the selection: core files_rows), or come back dimmed
	{id = "files_toggle_ignored", label = "Hide ignored files", title = proc() -> string {
		return state.files.hide_ignored ? "Show ignored files" : "Hide ignored files"
	}, make = proc() -> (core.Command, bool) {
		return core.Set_Files_Hide_Ignored{hide = !state.files.hide_ignored}, true
	}},
	{id = "files_refresh", label = "Refresh files", make = proc() -> (core.Command, bool) {
		root := core.uv_files_root(state)
		if root == "" do return nil, false
		return core.Set_Left_Tab{tab = .Files}, true
	}, prepare = proc() {
		// listings, git status and the file list are read again
		core.fs_model_changed(core.uv_files_root(state))
		core.files_refresh()
	}},
	{id = "files_reveal_finder", label = "Reveal in Finder", make = proc() -> (core.Command, bool) {
		root := core.uv_files_root(state)
		if root == "" do return nil, false
		p := core.files_ui.cursor
		if p == "" || !strings.has_prefix(p, root) || !os.exists(p) do p = root
		return core.Reveal_In_Finder{path = p}, true
	}},
	{id = "settings_refresh", label = "Refresh settings files", make = proc() -> (core.Command, bool) {
		return core.Set_Focus{"settings"}, true
	}, prepare = proc() {
		// every listing the page's search reads is read again
		ad := core.settings_agent_dir()
		core.files_path_changed(ad)
		for d in core.files_cached_dirs(ad) do core.files_path_changed(d)
		if cwd := core.settings_project_cwd(); cwd != "" do core.fs_model_changed(strings.concatenate({cwd, "/.pi"}, context.temp_allocator))
		core.harness_checklist_refresh() // the Harnesses & Accounts rows look again (ui_harness.odin)
		core.settings_gen += 1
	}},
	{id = "reveal_file", label = "Reveal in Finder", make = proc() -> (core.Command, bool) {
		e := active_editor()
		if e == nil || e.view != .File do return nil, false
		return core.Reveal_In_Finder{path = e.path}, true
	}},
	{id = "restart_without_mods", label = "Restart without mods", make = proc() -> (core.Command, bool) {
		return core.Restart_Without_Mods{}, true
	}, done = proc() -> string {return "Mods paused"}},
	{id = "atlas_inbox_approve", label = "Atlas Inbox: turn on selected", make = proc() -> (core.Command, bool) {return inbox_command("a")}},
	{id = "atlas_inbox_dismiss", label = "Atlas Inbox: dismiss", make = proc() -> (core.Command, bool) {return inbox_command("d")}},
	{id = "atlas_inbox_dismiss_once", label = "Atlas Inbox: not now", make = proc() -> (core.Command, bool) {return inbox_command("x")}},
	{id = "answer_action_item", label = "Answer open action item", make = proc() -> (core.Command, bool) {
		t := core.right_panels_tab(core.cur())
		return nil, t != nil && t.machine == 0 && core.tab_open_action_items_count(t^) > 0
	}, ui = proc() {
		t := core.right_panels_tab(core.cur())
		if t == nil do return
		ui_bridge_request("answer_action_item", t.id, state.current_session)
		ui_do(core.Set_Left_Tab{tab = .Sessions, keep_layout = true})
		if !state.layout.right_open do ui_do(core.Set_Layout{right_open = true})
	}},
	{id = "setup_pick_main", label = "Choose the main folder…", no_palette = true, pick_folder = true, make = setup_can_pick, ui = proc() {setup_picked("main")}},
	{id = "setup_pick_chats", label = "Choose the chats folder…", no_palette = true, pick_folder = true, make = setup_can_pick, ui = proc() {setup_picked("chats")}},
}

// The tab `d` steps from the focused one, within the focused pane's strip (panes.odin).
tab_step :: proc(d: int) -> (core.Command, bool) {
	cs := core.cur()
	if cs == nil do return nil, false
	p := core.session_focused_pane(cs)
	strip := core.pane_strip(cs, p)
	if len(strip) < 2 do return nil, false
	for id, i in strip do if id == p.active do return core.Focus_Tab{strip[(i + d + len(strip)) % len(strip)]}, true
	return core.Focus_Tab{strip[0]}, true
}

tab_step_run :: proc(d: int) {
	if cmd, ok := tab_step(d); ok do ui_do(cmd)
}

// The focused pane's i-th tab (panes.odin).
tab_nth :: proc(i: int) -> (core.Command, bool) {
	cs := core.cur_view() // another machine's: its tab there
	if cs == nil do return nil, false
	strip := core.pane_strip(cs, core.session_focused_pane(cs))
	if i >= len(strip) do return nil, false
	return core.Focus_Tab{strip[i]}, true
}

tab_nth_run :: proc(i: int) {
	if cmd, ok := tab_nth(i); ok do ui_do(cmd)
}

// The open session `d` steps from the current one, in the Open section's order.
session_step :: proc(d: int) -> (core.Command, bool) {
	rows := core.sidebar_open()
	if len(rows) == 0 || (len(rows) == 1 && rows[0].id == state.current_session) do return nil, false
	for s, i in rows do if s.id == state.current_session do return core.Focus_Session{session = rows[(i + d + len(rows)) % len(rows)].id}, true
	return core.Focus_Session{session = rows[0].id}, true
}

// The open session shown most recently before the current one (least: the one shown longest ago),
// this Mac's or an online machine's; Home never.
session_recent :: proc(least: bool) -> (core.Command, bool) {
	best: ^core.Open_Session
	for &s in state.open_sessions {
		if s.home || s.id == state.current_session do continue
		if s.machine != 0 {
			online := false
			for m in state.machines do if m.no == s.machine do online = m.status == .Online
			if !online do continue
		}
		if best == nil || (least ? s.shown_at < best.shown_at : s.shown_at > best.shown_at) do best = &s
	}
	if best == nil do return nil, false
	return core.Focus_Session{session = best.id}, true
}

// Shortcuts and palette details agree with the rendered Bridge, including folds.
session_nth :: proc(i: int) -> (core.Command, bool) {
	rows := ui_bridge_sessions()
	if i >= len(rows) || rows[i] == 0 do return nil, false
	return core.Focus_Session{session = rows[i]}, true
}

session_nth_title :: proc(i: int) -> string {
	rows := ui_bridge_sessions()
	if i < len(rows) do if s := core.find_session(rows[i]); s != nil do return core.open_session_title(s)
	return ""
}

// ⇧⌘U: the focused tab (a terminal), else the session's (its active tab, or its main tab). Another
// machine's session: the same, marked there (its packed tab id or "m<no>:" id: machine_route.odin).
mark_unread :: proc() -> (core.Command, bool) {
	cs := core.cur()
	if cs == nil || cs.home do return nil, false
	if t := core.active_tab(); t != nil && core.tab_is_terminal(t^) && (t.machine == 0 || t.has_term) do return core.Set_Unread{tab_id = t.id, unread = true}, true
	if cs.pi_session_id == "" do return nil, false
	return core.Set_Unread{pi_session_id = cs.pi_session_id, unread = true}, true
}

// Recent → Name → Created → Recent.
next_sort :: proc(sec: core.Sort_Section) -> core.Command {
	by := state.sidebar.sort[sec]
	return core.Set_Sort{section = sec, by = core.Sort_By((int(by) + 1) % len(core.Sort_By))}
}

// The labels of the actions that are settings come from the settings registry
// (core/settings_registry.odin): one name on the page, in the palette, the menu bar and the gear.
@(init)
settings_labels_init :: proc "contextless" () {
	context = runtime.default_context()
	for &a in ACTIONS do if l := core.setting_action_label(a.id, context.allocator); l != "" do a.label = l
}

action_by_id :: proc(id: string) -> ^Action {
	for &a in ACTIONS do if a.id == id do return &a
	return nil
}

// Runs an action as the user, as the palette does: a click on its button.
// Actions with a folder picker ask for the folder first (outside the event
// handler: the picker is a modal loop).
action_run :: proc(id: string, menu := "") {
	client.busy += 1 // it may hold the replica across a drain (client_on_drain)
	defer client.busy -= 1
	a := action_by_id(id)
	if a == nil do return
	if id != "quit" && (mod_prompt_open() || job_sheet_modal()) do return // modal: nothing behind it takes over (menubar.odin greys these)
	if a.pick_folder {
		for &b, i in ACTIONS do if &b == a do action_pick.pick_for = i + 1
		delete(action_pick.pick_menu)
		action_pick.pick_menu = strings.clone(menu) // its result toast after the picker (action_run_deferred)
		if core.platform.run_later != nil do core.platform.run_later(action_run_deferred)
		return
	}
	run_action(a, menu)
}

// What the action is called now (its title, else its label).
action_label :: proc(a: ^Action) -> string {return a.title != nil ? a.title() : a.label}

// What the palette (⌘K) calls an action: its title or label (a setting's comes from the settings
// registry: settings_labels_init), else what it switches, else its id in words ("Reload all
// pi"): never a raw id.
action_palette_title :: proc(a: ^Action) -> string {
	if t := action_label(a); t != "" do return t
	if a.toggle_name != "" do return a.toggle_name
	words, _ := strings.replace_all(a.id, "_", " ", context.temp_allocator)
	if words == "" do return ""
	return strings.concatenate({strings.to_upper(words[:1], context.temp_allocator), words[1:]}, context.temp_allocator)
}

// The action applies now (its make succeeds): its button is enabled.
action_ok :: proc(id: string) -> bool {
	a := action_by_id(id)
	if a == nil do return false
	_, ok := a.make()
	return ok
}

// Shortcuts that are neither actions nor in the menu bar (menubar.odin): the
// shortcuts sheet lists them after the menus', under their group.
SHORTCUTS_EXTRA := [?]struct {
	group, label, keys: string,
}{
	{"Navigation", "Lists: next, previous (outside text fields)", "J, K"},
	{"Navigation", "New…: New chat", "⌘N then ⌘2"},
	{"Navigation", "Answer: choose, submit, defer", "1–9, ⌘↩, Esc"},
	{"Terminal", "Terminal: delete to line start, word back", "⌘⌫, ⌥⌫"},
	{"Terminal", "Terminal: line start, line end", "⌘←, ⌘→"},
	{"Terminal", "Terminal: word back, word forward", "⌥←, ⌥→"},
	{"Terminal", "Terminal: open a link in the default browser (hold ⌘ to see it; ⇧: a browser tab)", "⌘-click, ⇧⌘-click"},
	{"Editor", "Editor: toggle comment (⌘/ opens the shortcuts elsewhere)", "⌘/"},
	{"Editor", "Editor: select next occurrence (⌘D splits panes elsewhere)", "⌘D"},
	{"Editor", "Editor: add cursor above, below (⌥⌘↑, ⌥⌘↓ switch sessions elsewhere)", "⌥⌘↑, ⌥⌘↓"},
	{"Editor", "Editor: add or remove cursor at click", "⌥-click"},
	{"Editor", "Editor: go to line (as ⌘L)", "⌃G"},
	{"Editor", "Editor: indent, outdent", "⌘], ⌘["},
	{"Editor", "Editor: start, end of the file", "⌘↑, ⌘↓"},
	{"Deck view", "Deck view: move between the cards, open one, back", "←→↑↓, ↩, Esc"},
	{"Files tab", "Files: move to Trash", "⌘⌫"},
	{"Files tab", "Files: rename", "F2"},
}

// A pick_folder action waiting for the folder picker (action_run_deferred).
action_pick: struct {
	pick_for:  int, // ACTIONS index + 1 (0: none)
	pick_menu: string, // owned: the menu row's label that ran it
}

// The folder picker of an action like "Add project…", run outside every
// input handler and frame: it is a modal loop, and sokol keeps calling
// frame() inside it (the display link runs in the modal run loop mode).
// platform.run_later schedules it on the main queue; tests call it directly.
action_run_deferred :: proc() {
	if action_pick.pick_for == 0 do return
	a := &ACTIONS[action_pick.pick_for - 1]
	action_pick.pick_for = 0
	menu := action_pick.pick_menu
	action_pick.pick_menu = ""
	defer delete(menu)
	if win_os.pick_folder == nil do return
	action_folder = strings.clone(win_os.pick_folder(a.id == "open_folder_browse")) // heap: frames ran during the modal loop
	defer {
		delete(action_folder)
		action_folder = ""
	}
	if action_folder == "" do return
	run_action(a, menu)
	if a.id == "add_project" {
		// Add_Project selects the folder. Show it without starting a session.
		ui_bridge_request("projects")
		ui_do(core.Set_Focus{"picker"})
	}
}

// menu: the context menu row's label that ran it (its outcome is shown, menu_result).
run_action :: proc(a: ^Action, menu := "") {
	cmd, ok := a.make()
	if !ok {
		if settings_file_edit(a.id) {
			file := a.detail != nil ? a.detail() : action_label(a)
			toast_show(fmt.tprintf("%s: missing or not allowed (check for a symlink)", file), err = true)
			return
		}
		if a.id == "user_guide" || a.id == "changes_open" {
			toast_show(fmt.tprintf("%s: %s", action_label(a), a.id == "user_guide" ? "file not found" : "not a Git checkout"), err = true)
			return
		}
		// a menu row that cannot run now: say so (the palette and menu bar grey these instead)
		if menu != "" do toast_show(fmt.tprintf("%s: not available now", strings.trim_suffix(menu, "…")), err = true)
		return
	}
	// The key and the menu take the same path. Plain Settings applies each change
	// immediately; a draft or decision must stay in front until its owner closes it.
	if core.settings_focus(state.focus_widget) || state.focus_widget == "shortcuts" {
		#partial switch _ in cmd {
		case core.New_Shell_Tab, core.New_Claude_Tab, core.Browser_Open:
			if len(state.pending_confirmations) != 0 || !ui_bridge_can_leave_settings(ui_bridge_live) {
				toast_show("Finish or cancel the current edit or prompt in Settings before opening a tab.", err = true)
				return
			}
			ui_do(core.Set_Focus{})
		}
	}
	// Read the result toast before the command changes what it reads.
	done := ""
	if a.done != nil do done = strings.clone(a.done(), context.temp_allocator)
	else if a.checked != nil && a.toggle_name != "" do done = turns(a.toggle_name, a.checked())
	if a.prepare != nil do a.prepare()
	if a.ui != nil {
		a.ui()
		return
	}
	label := menu != "" ? menu : action_label(a)
	if label == "" do label = a.id
	if done != "" {
		ui_do_checked(cmd, label, done)
	} else if menu != "" {
		ui_do_menu(cmd, menu)
	} else {
		// Focus changes and Save_File handle their own feedback (Save_File renders errors inline
		// in e.notice and clears them on save; a 4s global toast would linger after re-saving).
		#partial switch _ in cmd {
		case core.Set_Focus, core.Save_File:
			ui_do(cmd)
		case:
			ui_do_checked(cmd, label)
		}
	}
}
