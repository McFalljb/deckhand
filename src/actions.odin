package main

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core"

// User-facing actions: the commands the menu bar (menubar.odin) and the shortcuts run by name,
// and the labels and shortcuts the Lua UI (ui/deckhand) shows for them. One row per action; to
// expose a new command, add its core/ui_palette.odin row and bind its hooks here.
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
separate_core_on         :: proc() -> bool {return state.settings.separate_core}
keep_sessions_on         :: proc() -> bool {return state.settings.keep_sessions}
remote_machines_on       :: proc() -> bool {return state.settings.remote_machines}
tidy_projects_on         :: proc() -> bool {return !state.settings.tidy_off}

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

bell_os_detail :: proc(g: core.Bell_Group) -> string {return core.OS_WHEN_NAMES[core.bell_os_when(state.settings, g)]}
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

// Keep the native order and window hooks. A local maker is needed only for
// actions whose inputs or operation belong to the window (editor, CEF, etc.).
ACTIONS: [dynamic]Action

@(init)
actions_init :: proc "contextless" () {
	context = runtime.default_context()
	ACTIONS = make([dynamic]Action, 0, len(core.UI_ACTIONS))
	bind :: proc($id: string, hooks := Action{}) {
		a := hooks
		a.id = id
		if spec := core.ui_action_by_id(id); spec != nil {
			a.label, a.keys = spec.label, spec.keys
			if a.make == nil {
				assert(spec.make != nil)
				a.make = proc() -> (core.Command, bool) {return core.ui_window_action(id, state)}
			}
		} else do assert(a.no_palette && a.make != nil)
		// Settings, the menu bar and the gear use the same setting labels.
		if l := core.setting_action_label(id, context.allocator); l != "" do a.label = l
		append(&ACTIONS, a)
	}

	bind("palette", {label = "Search or run a command", keys = "⌘K", no_palette = true, make = proc() -> (core.Command, bool) {return core.Set_Focus{"palette"}, true}})
	bind("confirm_pending", {make = proc() -> (core.Command, bool) {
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
	}})
	bind("cancel_pending", {make = proc() -> (core.Command, bool) {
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
	}})
	// a chat: outside any project (Chats); a session: in a project
	// New session always opens the picker. A chat can start immediately with a sole harness.
	bind("new_menu")
	bind("new_chat", {ui = proc() {if c := core.chats_project(); c != nil do new_session_ui(c.id)}})
	bind("new_session", {detail = proc() -> string {
		p := core.find_project(state.selected_project)
		return p != nil && p.group != .Chats ? fmt.tprintf("in %s", core.project_name(p^)) : ""
	}})
	bind("claude_skip_permissions", {detail = proc() -> string {return state.settings.claude_skip_permissions ? "Claude Code · on: --dangerously-skip-permissions in the tabs you start" : "Claude Code · off"}, done = proc() -> string {return turns("Skip permissions", state.settings.claude_skip_permissions)}})
	// Claude Code's usage (Settings › Harnesses & Accounts; core/usage_claude.odin)
	bind("claude_usage_statusline", {detail = proc() -> string {return state.settings.claude_usage_statusline_off ? "Claude Code · off" : "Claude Code · on: new and restarted tabs send their plan limits"}, done = proc() -> string {return turns("Show Claude usage", !state.settings.claude_usage_statusline_off)}})
	bind("claude_usage_background", {detail = proc() -> string {return state.settings.claude_usage_background_off ? "Claude Code · off" : "Claude Code · on: a headless claude's get_usage while USAGE shows"}, done = proc() -> string {return turns("Background Claude usage checks", !state.settings.claude_usage_background_off)}})
	// Default flags… per harness (Settings › Harnesses & Accounts; ui_flags.odin): the page's field
	bind("claude_default_flags", {title = proc() -> string {return core.ui_action_by_id("claude_default_flags").label}, ui = proc() {settings_jump("claude_default_flags")}, detail = proc() -> string {return flags_default_hint(.Claude)}})
	bind("codex_default_flags", {title = proc() -> string {return core.ui_action_by_id("codex_default_flags").label}, ui = proc() {settings_jump("codex_default_flags")}, detail = proc() -> string {return flags_default_hint(.Codex)}})
	bind("agy_default_flags", {title = proc() -> string {return core.ui_action_by_id("agy_default_flags").label}, ui = proc() {settings_jump("agy_default_flags")}, detail = proc() -> string {return flags_default_hint(.Agy)}})
	bind("copilot_default_flags", {title = proc() -> string {return core.ui_action_by_id("copilot_default_flags").label}, ui = proc() {settings_jump("copilot_default_flags")}, detail = proc() -> string {return flags_default_hint(.Copilot)}})
	bind("pi_default_flags", {title = proc() -> string {return core.ui_action_by_id("pi_default_flags").label}, ui = proc() {settings_jump("pi_default_flags")}, detail = proc() -> string {return flags_default_hint(.Pi)}})
	bind("codex_full_access", {detail = proc() -> string {return state.settings.codex_full_access ? "Codex · on: --dangerously-bypass-approvals-and-sandbox in the tabs you start" : "Codex · off"}, done = proc() -> string {return turns("Codex full access", state.settings.codex_full_access)}})
	bind("chats_dir", {pick_folder = true, make = proc() -> (core.Command, bool) {
		if action_folder == "" do return core.Set_Folder{kind = .Chats, path = state.settings.folders[.Chats]}, true // listing
		return core.Set_Folder{kind = .Chats, path = action_folder}, true
	}, detail = proc() -> string {
		c := core.chats_project()
		return c != nil ? core.short_label(c.cwd) : ""
	}})
	bind("chats_dir_default", {detail = proc() -> string {
		st := state.settings
		st.folders[.Chats] = ""
		return core.fs_display(core.folder_path(st, .Chats))
	}})
	// the chats folder's AGENTS.md (folders.odin): made with the starter if missing
	bind("chat_instructions", {make = proc() -> (core.Command, bool) {
		if core.cur() == nil do return nil, false
		d := core.chats_cwd()
		name := core.context_file(d)
		if name == "" do name = "AGENTS.md"
		return core.Open_File{path = fmt.tprintf("%s/%s", d, name)}, true
	}, prepare = proc() {
		if !os.is_dir(core.chats_cwd()) do os.make_directory_all(core.chats_cwd())
		core.chats_instructions_ensure(core.date_stamp())
	}})
	bind("new_shell_tab")
	// Claude Code (claude.odin): claude with Deckhand's plugin, in the session on screen's folder
	bind("new_claude_tab", {title = proc() -> string {return core.claude_label("New Claude tab")}})
	// Codex (codex.odin): codex in the session on screen's folder
	bind("new_codex_tab", {title = proc() -> string {return core.codex_label("New Codex tab")}})
	// Antigravity (agy.odin): agy in the session on screen's folder, this Mac's only
	bind("new_agy_tab", {title = proc() -> string {return core.agy_label("New Antigravity tab")}})
	// Copilot (copilot.odin): copilot in the session on screen's folder, this Mac's only
	bind("new_copilot_tab", {title = proc() -> string {return core.copilot_label("New Copilot tab")}})
	// Carry the form in the focus command, as on web. A separate window request
	// can be consumed by the idle picker before the core changes focus.
	bind("new_session_flags")
	bind("new_claude_tab_flags")
	bind("new_codex_tab_flags")
	bind("new_agy_tab_flags")
	bind("new_copilot_tab_flags")
	bind("claude_held_send")
	bind("claude_held_drop")
	// browser tabs (browser_nav.odin): a blank page in the session on screen, its URL field focused
	bind("new_browser_tab")
	bind("browser_back")
	bind("browser_forward")
	bind("browser_reload")
	// browser tabs' polish (browser_polish.odin): the keys (⌘F, ⌘+, ⌘−, ⌘0) are the page's while a
	// browser tab is on screen; the menu bar's items with those keys stay the editor's and the text's
	bind("browser_find", {make = proc() -> (core.Command, bool) {
		b := tab_browser()
		if b == nil || b.cef == 0 do return nil, false
		return core.Set_Focus{"browser_find"}, true
	}, prepare = browser_find_prepare})
	bind("browser_zoom_in", {make = proc() -> (core.Command, bool) {return browser_zoom_action(.In)}})
	bind("browser_zoom_out", {make = proc() -> (core.Command, bool) {return browser_zoom_action(.Out)}})
	bind("browser_zoom_reset", {make = proc() -> (core.Command, bool) {return browser_zoom_action(.Reset)}})
	bind("browser_devtools", {make = proc() -> (core.Command, bool) {
		b := tab_browser()
		if b == nil || b.cef == 0 do return nil, false
		p := page_extras[b.tab_id]
		return core.Browser_Devtools{tab_id = b.tab_id, x = -1, y = -1, close = p != nil && p.devtools}, true
	}})
	// the agent strip's buttons (browser_agent.odin), also when a narrow pane cuts its toolbar short
	bind("browser_agent_takeover", {make = proc() -> (core.Command, bool) {
		t := browser_agent_shown()
		if t == nil || t.user_control do return nil, false
		return core.Browser_Agent_Take_Over{tab_id = t.tab_id, on = true}, true
	}})
	bind("browser_agent_handback", {make = proc() -> (core.Command, bool) {
		t := browser_agent_shown()
		if t == nil || !t.user_control do return nil, false
		return core.Browser_Agent_Take_Over{tab_id = t.tab_id, on = false}, true
	}})
	bind("browser_agent_stop", {make = proc() -> (core.Command, bool) {
		t := browser_agent_shown()
		if t == nil do return nil, false
		return core.Browser_Agent_Stop{t.tab_id}, true
	}})
	bind("browser_external", {make = proc() -> (core.Command, bool) {
		bt, id := browser_shown()
		if bt == nil || !browser_external_ok(bt.url) do return nil, false
		return core.Browser_External{id}, true
	}})
	bind("browser_open_popup", {make = proc() -> (core.Command, bool) {
		bt, id := browser_shown()
		if bt == nil || bt.blocked_popup == "" do return nil, false
		return core.Browser_Popup{tab_id = id, open = true}, true
	}})
	bind("browser_downloads", {make = proc() -> (core.Command, bool) {
		if tab_browser() == nil do return nil, false
		return core.Browser_Download{download_id = 0, op = .Reveal}, true
	}})
	bind("close_tab", {prepare = proc() {
		// the user's own close (the menu bar's, the palette's): ⇧⌘T reopens it (closed_tabs.odin);
		// only the user runs actions (agents, scripts and control callers send Close_Tab)
		if tab := core.active_tab_view(); tab != nil do closed_tab_record(tab.id)
	}})
	// the Changes tab (changes.odin): the session's checkout
	bind("changes_open", {detail = proc() -> string {
		cs := core.cur()
		if cs == nil do return ""
		r := core.changes_repo(core.changes_root_of(cs.cwd))
		if r == nil || !r.loaded do return ""
		n := core.changes_count(r)
		return n == 1 ? "1 file" : fmt.tprintf("%d files", n)
	}})
	bind("restart_session")
	bind("close_session")
	// the window remembers the tabs the user closed by hand (closed_tabs.odin): "No closed tab to reopen" when none
	bind("reopen_closed_tab", {make = proc() -> (core.Command, bool) {return nil, true}, ui = closed_tab_reopen})
	bind("ask_agent", {title = proc() -> string {return fmt.tprintf("Ask %s…", core.agent_name())}, ui = atlas_chat_open})
	// pi's own model selector in Atlas's terminal (agent.odin)
	bind("agent_model", {title = proc() -> string {return core.setting_title("atlas_model")}, prepare = proc() {atlas_want_section("chat")}, detail = proc() -> string {m := core.agent_model_short(); return m != "" ? m : "pi's default"}})
	bind("agent_model_pop", {label = "Atlas's model…", title = proc() -> string {return core.setting_title("atlas_model")}, no_palette = true, make = proc() -> (core.Command, bool) {
		if !core.atlas_offered() do return nil, false
		return core.Agent_Model_Picker{}, true
	}, prepare = proc() {atlas_want_section("chat")}, detail = proc() -> string {m := core.agent_model_short(); return m != "" ? m : "pi's default"}})
	bind("atlas_learns", {checked = core.agent_memory_enabled, toggle_name = "Agent memory"})
	// Atlas's prompt file (<data dir>/atlas/ATLAS.md), in an editor tab
	bind("agent_prompt", {title = proc() -> string {return fmt.tprintf("%s: edit prompt", core.agent_name())}, make = proc() -> (core.Command, bool) {
		if core.cur() == nil || core.home_root == "" do return nil, false
		p := core.agent_prompt_ensure()
		if p == "" do return nil, false
		return core.Open_File{path = p}, true
	}})
	// Direct section jumps into Atlas's page (deckhand.atlas opens on the section: atlas_open_section)
	bind("atlas_tab_chat", {ui = atlas_chat_open})
	bind("atlas_tab_inbox", {ui = proc() {atlas_open_section("inbox")}})
	bind("atlas_tab_memory", {ui = proc() {atlas_open_section("memory")}})
	bind("atlas_tab_history_safety", {ui = proc() {atlas_open_section("log")}})
	bind("atlas_tab_skills_rules", {ui = proc() {ui_do(core.Set_Focus{"settings_crew"})}})
	bind("atlas_tab_mods", {ui = proc() {ui_do(core.Set_Left_Tab{tab = .Mods, keep_layout = true})}})
	bind("atlas_tab_jobs", {ui = proc() {ui_do(core.Set_Left_Tab{tab = .All_Jobs, keep_layout = true})}})
	// the Mods page: every Lua mod as a card (mods.lua, mod_open.odin)
	bind("show_mods")
	// Atlas's jobs (jobs.odin, ui_jobs.odin)
	bind("show_jobs", {detail = proc() -> string {return state.jobs_unread > 0 ? fmt.tprintf("%d unread", state.jobs_unread) : ""}})
	bind("job_new", {prepare = proc() {ui_bridge_request("job_new")}})
	// the main folder and its subfolders (folders.odin), the first-run sheet (ui_setup.odin)
	bind("setup", {detail = proc() -> string {return state.settings.home_dir != "" ? core.fs_display(state.settings.home_dir) : "no main folder"}})
	bind("home_dir", {pick_folder = true, make = proc() -> (core.Command, bool) {
		if action_folder == "" do return core.Set_Home_Dir{path = state.settings.home_dir}, true // listing
		return core.Set_Home_Dir{path = action_folder}, true
	}, detail = proc() -> string {return state.settings.home_dir != "" ? core.fs_display(state.settings.home_dir) : "not set"}})
	// a subfolder's Change… (the Settings tab's Folders group: folder_pick_kind first)
	bind("folder_change", {label = "Change…", no_palette = true, pick_folder = true, make = proc() -> (core.Command, bool) {
		if action_folder == "" do return core.Set_Folder{kind = folder_pick_kind, path = state.settings.folders[folder_pick_kind]}, true
		return core.Set_Folder{kind = folder_pick_kind, path = action_folder}, true
	}})
	// Settings → Claude accounts → Add account…: a Claude Code config folder (claude_accounts.odin)
	bind("claude_account_add", {pick_folder = true, make = proc() -> (core.Command, bool) {
		if action_folder == "" do return nil, false
		return core.Add_Claude_Account{dir = action_folder, harness = .Claude}, true
	}})
	// Settings → Codex accounts → Add account…: a Codex home (claude_accounts.odin with harness .Codex)
	bind("codex_account_add", {pick_folder = true, make = proc() -> (core.Command, bool) {
		if action_folder == "" do return nil, false
		return core.Add_Claude_Account{dir = action_folder, harness = .Codex}, true
	}})
	// Settings → Antigravity accounts → Add account…: an agy profile folder, used in place (agy_accounts.odin)
	bind("agy_account_add", {pick_folder = true, make = proc() -> (core.Command, bool) {
		if action_folder == "" do return nil, false
		return core.Add_Antigravity_Account{dir = action_folder}, true
	}})
	bind("jobs_pause_all", {done = proc() -> string {return "Jobs paused"}})
	bind("jobs_resume_all", {done = proc() -> string {return "Jobs resumed"}})
	bind("jobs_stop_all")
	bind("toggle_agent", {title = proc() -> string {return fmt.tprintf("Toggle %s", core.agent_name())}, detail = proc() -> string {return state.home_open ? "shown" : ""}})
	bind("agent_notify", {title = proc() -> string {return core.setting_title("agent_notify")}, detail = proc() -> string {return state.settings.notify_off ? "off" : "on"}, done = proc() -> string {return turns(core.setting_title("agent_notify"), !state.settings.notify_off)}})
	// the bell (notify.odin, ui_bell.odin)
	bind("notifications", {detail = proc() -> string {n := core.notices_unread(); return n > 0 ? fmt.tprintf("%d unread", n) : ""}})
	bind("notifications_read")
	bind("notifications_clear")
	bind("bell_finished", {detail = proc() -> string {return .Finished in state.settings.bell_off ? "off" : "on"}, done = proc() -> string {return turns("Finished in the bell:", .Finished not_in state.settings.bell_off)}})
	bind("bell_waiting", {detail = proc() -> string {return .Waiting in state.settings.bell_off ? "off" : "on"}, done = proc() -> string {return turns("Needs you in the bell:", .Waiting not_in state.settings.bell_off)}})
	bind("bell_errors", {detail = proc() -> string {return .Errors in state.settings.bell_off ? "off" : "on"}, done = proc() -> string {return turns("Errors in the bell:", .Errors not_in state.settings.bell_off)}})
	bind("bell_jobs", {detail = proc() -> string {return .Jobs in state.settings.bell_off ? "off" : "on"}, done = proc() -> string {return turns("Jobs in the bell:", .Jobs not_in state.settings.bell_off)}})
	// the gear's grid (ui_toolbar.odin): each steps to the next choice
	bind("bell_os_waiting", {detail = proc() -> string {return bell_os_detail(.Waiting)}})
	bind("bell_os_finished", {detail = proc() -> string {return bell_os_detail(.Finished)}})
	bind("bell_os_errors", {detail = proc() -> string {return bell_os_detail(.Errors)}})
	bind("bell_os_jobs", {detail = proc() -> string {return bell_os_detail(.Jobs)}})
	bind("bell_sound_waiting", {detail = proc() -> string {return bell_sound_detail(.Waiting)}})
	bind("bell_sound_finished", {detail = proc() -> string {return bell_sound_detail(.Finished)}})
	bind("bell_sound_errors", {detail = proc() -> string {return bell_sound_detail(.Errors)}})
	bind("bell_sound_jobs", {detail = proc() -> string {return bell_sound_detail(.Jobs)}})
	bind("bell_dock", {detail = proc() -> string {return state.settings.bell_dock_off ? "off" : "on (sessions waiting for you)"}, done = proc() -> string {return turns("Dock badge", !state.settings.bell_dock_off)}})
	bind("toggle_left")
	bind("toggle_right")
	// the Settings page in the centre (ui_settings_page.odin): the user's only, as its focus widget
	bind("settings")
	bind("quick_settings", {label = "Quick settings", no_palette = true, make = proc() -> (core.Command, bool) {
		return core.Set_Focus{"settings"}, true
	}})
	bind("edit_pi_settings", {make = proc() -> (core.Command, bool) {return settings_file_entry("pi", "settings.json")}})
	bind("edit_pi_models", {make = proc() -> (core.Command, bool) {return settings_file_entry("pi", "models.json")}})
	bind("edit_pi_agents_md", {make = proc() -> (core.Command, bool) {return settings_file_entry("pi", "AGENTS.md")}})
	bind("edit_project_settings", {make = proc() -> (core.Command, bool) {return settings_file_entry("project", ".pi/settings.json")}})
	// Claude Code's (settings_files.odin: the Settings tab's Claude groups; listed once Claude Code has its folder)
	bind("edit_claude_settings", {make = proc() -> (core.Command, bool) {return settings_file_entry("claude", "settings.json")}})
	bind("edit_claude_md", {make = proc() -> (core.Command, bool) {return settings_file_entry("claude", "CLAUDE.md")}})
	bind("edit_claude_project_settings", {make = proc() -> (core.Command, bool) {return settings_file_entry("claude-project", ".claude/settings.json")}, detail = proc() -> string {return ".claude/settings.json"}})
	bind("shortcuts")
	bind("look_study06", {detail = proc() -> string {return state.settings.theme == .Study06 ? "current" : ""}})
	bind("look_graphite", {detail = proc() -> string {return state.settings.theme == .Graphite ? "current" : ""}})
	bind("look_warm", {detail = proc() -> string {return state.settings.theme == .Warm ? "current" : ""}})
	bind("look_ghostty", {detail = proc() -> string {return state.settings.theme == .Ghostty ? "current" : ""}})
	bind("look_standard", {detail = proc() -> string {return state.settings.theme == .Standard ? "current" : ""}})
	bind("look_deckhand", {detail = proc() -> string {return state.settings.theme == .Deckhand ? "current" : ""}})
	bind("appearance_system", {detail = proc() -> string {return state.settings.appearance == .System ? (state.system_light ? "current (light)" : "current (dark)") : ""}})
	bind("appearance_light", {detail = proc() -> string {return state.settings.appearance == .Light ? "current" : ""}})
	bind("appearance_dark", {detail = proc() -> string {return state.settings.appearance == .Dark ? "current" : ""}})
	bind("text_small", {detail = proc() -> string {return state.settings.text_size == .Small ? "current" : ""}})
	bind("text_medium", {detail = proc() -> string {return state.settings.text_size == .Medium ? "current" : ""}})
	bind("text_default", {detail = proc() -> string {return state.settings.text_size == .Default ? "current" : ""}})
	bind("text_large", {detail = proc() -> string {return state.settings.text_size == .Large ? "current" : ""}})
	bind("reduce_motion", {checked = reduce_motion_on, toggle_name = "Reduce motion"})
	bind("dim_panes", {checked = dim_panes_on, toggle_name = "Dim inactive panes"})
	bind("rescan", {done = proc() -> string {return "Rescanning sessions…"}})
	// the USAGE section's accounts read now (core usage.odin): only while it has accounts (Codex installed)
	bind("refresh_usage", {detail = proc() -> string {return "plan limits, from each agent"}})
	bind("usage_page", {detail = proc() -> string {return "plan limits and per-provider token & cost totals"}})
	// login_env.odin: Dock and Finder launches only (a terminal's environment is that terminal's)
	bind("refresh_shell_env", {detail = proc() -> string {
		return core.login_env.gui ? "new tabs only" : "uses the terminal's"
	}})
	bind("copy_control_token", {detail = proc() -> string {return "for deckhand --ctl"}})
	bind("separate_core", {checked = separate_core_on})
	// machines.odin (on by default): links to the machines in Settings › Machines
	bind("remote_machines", {checked = remote_machines_on})
	// the machines themselves: the same add field, commands and Settings group as the sidebar's
	// with Machines over SSH off: its Settings row (Turn on) and why, never turned on for the user
	bind("machine_add", {ui = proc() {
		settings_jump("machine_add")
		if !state.settings.remote_machines do toast_show("Turn on Machines over SSH to add a machine")
	}, detail = proc() -> string {return "over ssh"}})
	bind("machines_settings", {ui = proc() {settings_jump("machines")}})
	// a separate core only (core_handover.odin): the sessions go back to the core before the last update
	bind("use_previous_core", {make = proc() -> (core.Command, bool) {
		return core.Core_Handover{to = core.CORE_PREVIOUS}, client_separate()
	}, detail = proc() -> string {return "background core"}})
	bind("keep_sessions", {checked = keep_sessions_on, toggle_name = "Keep sessions running"})
	// development builds only (holder_restart.odin, the core's): the session holder re-execs into
	// this build's holder binary in place; sessions keep running
	bind("restart_session_holder", {make = proc() -> (core.Command, bool) {
		return nil, core.holder_restart_offered()
	}, ui = proc() {client_internal(core.Holder_Restart{})}, detail = proc() -> string {return "development build: upgrade in place, sessions keep running"}})
	// development builds only (client.odin, tabhost_route.odin): the window plays gone, so agents'
	// page, app and file-view calls answer no_window (M4's case, now); Attach window brings it back
	bind("detach_window", {make = proc() -> (core.Command, bool) {
		return nil, core.TEST_HOOKS && client.attached && !client_separate() // a separate core's window: ⌘Q closes it for real
	}, ui = client_detach, detail = proc() -> string {return "development build: agents' page and app calls answer no_window"}})
	bind("attach_window", {make = proc() -> (core.Command, bool) {
		return nil, core.TEST_HOOKS && client.detached
	}, ui = client_reattach, detail = proc() -> string {return "development build: the window is the core's client again"}})
	bind("tidy_projects", {checked = tidy_projects_on})
	// Deckhand's own updates (update.odin)
	bind("check_updates", {detail = proc() -> string {
		if core.update_view().offered do return fmt.tprintf("%s available", core.update_view().release.version)
		return core.update_view().current != "" ? fmt.tprintf("Deckhand %s", core.update_view().current) : ""
	}})
	bind("update_checks", {detail = proc() -> string {return core.update_view().checks_off ? "off" : "on (about once a day)"}, done = proc() -> string {return turns("Update checks", !core.update_view().checks_off)}})
	bind("update_install", {detail = proc() -> string {return core.update_view().release.version}})
	// hot reload (reload.odin): /reload every pi tab; restart them on a new pi
	bind("reload_all_pi")
	bind("restart_updated_pi", {detail = proc() -> string {return state.reload.pi_version != "" ? fmt.tprintf("pi %s", state.reload.pi_version) : ""}})
	// Claude tabs (claude_reload.odin): no /reload; a restart resumes each conversation, always confirmed
	bind("restart_changed_claude")
	bind("restart_updated_claude", {detail = proc() -> string {return state.reload.claude.version != "" ? fmt.tprintf("Claude Code %s", core.claude_version_label(state.reload.claude.version)) : ""}})
	bind("restart_all_claude")
	bind("open_folder")
	bind("open_folder_browse", {label = "Choose folder…", no_palette = true, pick_folder = true, make = proc() -> (core.Command, bool) {
		return core.Open_Workspace{path = action_folder}, true
	}})
	bind("add_project", {pick_folder = true, make = proc() -> (core.Command, bool) {
		if action_folder == "" do return core.Add_Project{}, true // listing: always available
		return core.Add_Project{cwd = action_folder}, true
	}})
	bind("rename_project")
	// the left column (sidebar.odin): pins, hiding, filter, sort
	// the Bridge's session filter (deckhand.sidebar's field) takes the keyboard; Esc clears it
	bind("filter", {make = proc() -> (core.Command, bool) {return nil, true}, ui = proc() {
		if !state.layout.left_open do ui_do(core.Set_Layout{left_open = true})
		ui_bridge_focus_want("deckhand.sidebar", "filter")
	}})
	bind("clear_filter")
	bind("quick_running", {detail = proc() -> string {return state.sidebar.only_running ? "on" : "off"}})
	bind("quick_waiting", {detail = proc() -> string {return state.sidebar.only_waiting ? "on" : "off"}})
	bind("quick_pinned", {detail = proc() -> string {return state.sidebar.only_pinned ? "on" : "off"}})
	bind("show_hidden", {detail = proc() -> string {return state.sidebar.show_hidden ? "on" : "off"}})
	bind("pin_project", {detail = proc() -> string {p := core.find_project(state.selected_project); return p != nil ? core.project_name(p^) : ""}, done = proc() -> string {return "Pinned"}})
	bind("unpin_project", {detail = proc() -> string {p := core.find_project(state.selected_project); return p != nil ? core.project_name(p^) : ""}, done = proc() -> string {return "Unpinned"}})
	bind("hide_project", {detail = proc() -> string {p := core.find_project(state.selected_project); return p != nil ? core.project_name(p^) : ""}})
	bind("pin_session", {done = proc() -> string {return "Pinned"}})
	bind("unpin_session", {done = proc() -> string {return "Unpinned"}})
	bind("hide_session")
	bind("sort_projects", {detail = proc() -> string {return SORT_SHORT[state.sidebar.sort[.Projects]]}})
	bind("sort_sessions", {detail = proc() -> string {return SORT_SHORT[state.sidebar.sort[.Sessions]]}})
	bind("sort_chats", {detail = proc() -> string {return SORT_SHORT[state.sidebar.sort[.Chats]]}})
	bind("quit")
	bind("quit_stop_sessions")
	// the terminals' and the editor's text size (the menu bar's View menu)
	bind("text_bigger", {make = proc() -> (core.Command, bool) {
		pt := int(term_text_pt())
		if pt >= core.TERM_TEXT_MAX do return nil, false
		return core.Set_Terminal_Text_Size{pt = pt + 1}, true
	}, detail = proc() -> string {return fmt.tprintf("%d pt", int(term_text_pt()))}})
	bind("text_smaller", {make = proc() -> (core.Command, bool) {
		pt := int(term_text_pt())
		if pt <= core.TERM_TEXT_MIN do return nil, false
		return core.Set_Terminal_Text_Size{pt = pt - 1}, true
	}, detail = proc() -> string {return fmt.tprintf("%d pt", int(term_text_pt()))}})
	bind("text_reset", {make = proc() -> (core.Command, bool) {
		if state.settings.term_text_pt == 0 do return nil, false
		return core.Set_Terminal_Text_Size{pt = 0}, true
	}})
	// panes (panes_commands.odin, ui_panes.odin; the Window menu)
	bind("split_right")
	bind("split_down")
	bind("close_pane")
	bind("equalize_panes")
	// the focused pane fills the session's pane area, and back (ui_pane_motion.odin)
	bind("zoom_pane", {title = proc() -> string {return pane_zoomed_now() ? "Restore panes" : "Zoom pane"}})
	bind("focus_pane_left")
	bind("focus_pane_right")
	bind("focus_pane_up")
	bind("focus_pane_down")
	bind("move_tab_left")
	bind("move_tab_right")
	bind("move_tab_up")
	bind("move_tab_down")
	// tabs and sessions in order (the Window menu)
	bind("next_tab", {ui = proc() {ui_tab_action("next_tab")}})
	bind("prev_tab", {ui = proc() {ui_tab_action("prev_tab")}})
	bind("tab_1", {no_palette = true, ui = proc() {tab_nth_run(0)}})
	bind("tab_2", {no_palette = true, ui = proc() {tab_nth_run(1)}})
	bind("tab_3", {no_palette = true, ui = proc() {tab_nth_run(2)}})
	bind("tab_4", {no_palette = true, ui = proc() {tab_nth_run(3)}})
	bind("tab_5", {no_palette = true, ui = proc() {tab_nth_run(4)}})
	bind("tab_6", {no_palette = true, ui = proc() {tab_nth_run(5)}})
	bind("tab_7", {no_palette = true, ui = proc() {tab_nth_run(6)}})
	bind("tab_8", {no_palette = true, ui = proc() {tab_nth_run(7)}})
	bind("tab_9", {no_palette = true, ui = proc() {tab_nth_run(8)}})
	bind("next_session")
	bind("prev_session")
	// the core picks where (core/needing_you.odin): "Nothing needs you" when nothing does
	bind("next_needing_you")
	bind("prev_needing_you")
	// "finished, not seen" by hand (core/agent_status.odin's set_unread, as the row menu's Mark as unread)
	bind("mark_unread")
	// the core decides per tab as it applies (core/mark_read.odin): "Marked N as read", "Nothing unread"
	bind("mark_all_read")
	// the session shown before this one, as ⌘-Tab between two apps (shown_at); ⌥⇧⌘`: the one shown
	// longest ago. ⌘ chords: ⌃⇥ is the programs' (a Kitty-protocol vim, an app, a page); ⌘` alone is macOS's
	bind("recent_session", {make = proc() -> (core.Command, bool) {return session_recent(false)}})
	bind("least_recent_session", {make = proc() -> (core.Command, bool) {return session_recent(true)}})
	// the Open section's rows as ordered now (sidebar_open)
	bind("session_1", {make = proc() -> (core.Command, bool) {return session_nth(0)}, detail = proc() -> string {return session_nth_title(0)}})
	bind("session_2", {make = proc() -> (core.Command, bool) {return session_nth(1)}, detail = proc() -> string {return session_nth_title(1)}})
	bind("session_3", {make = proc() -> (core.Command, bool) {return session_nth(2)}, detail = proc() -> string {return session_nth_title(2)}})
	bind("session_4", {make = proc() -> (core.Command, bool) {return session_nth(3)}, detail = proc() -> string {return session_nth_title(3)}})
	bind("session_5", {make = proc() -> (core.Command, bool) {return session_nth(4)}, detail = proc() -> string {return session_nth_title(4)}})
	bind("session_6", {make = proc() -> (core.Command, bool) {return session_nth(5)}, detail = proc() -> string {return session_nth_title(5)}})
	// the guide's copy in the data dir (agent.odin), in a Markdown tab: read-only (editor_load)
	bind("user_guide", {make = proc() -> (core.Command, bool) {
		p := core.agent_guide_path()
		if core.cur() == nil || p == "" || !os.exists(p) do return nil, false
		return core.Markdown_Open{path = p}, true
	}})
	// the Markdown tab (markdown_view.odin): an editor's .md file as a document, or a Markdown tab's other view
	bind("markdown_preview", {make = proc() -> (core.Command, bool) {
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
	}})
	bind("markdown_edit", {make = proc() -> (core.Command, bool) {
		tab := core.active_tab()
		if tab == nil do return nil, false
		mt, is := tab.kind.(core.Markdown_Tab)
		if !is do return nil, false
		return core.Open_File{path = mt.path}, true
	}})
	bind("app_inspect", {make = proc() -> (core.Command, bool) {
		a := tab_app()
		if a == nil do return nil, false
		return core.App_Inspect{tab_id = a.tab_id, on = !a.inspect}, true
	}, detail = proc() -> string {
		a := tab_app()
		return a != nil && a.inspect ? "on" : "off"
	}})
	// editor (editor_*.odin)
	bind("open_file", {make = proc() -> (core.Command, bool) {
		if core.ui_focus_widget(state.focus_widget) == "palette" && (state.focus_widget == "palette:open_file" || ui_bridge_requested.id == "open_file") do return core.Set_Focus{""}, true
		if core.fs_base_dir() == "" || core.cur() == nil do return nil, false
		return core.Set_Focus{"palette"}, true
	}, prepare = proc() {ui_bridge_request("open_file")}})
	bind("save_file", {make = proc() -> (core.Command, bool) {
		e := active_editor()
		if e == nil || e.view != .File || e.refused != "" do return nil, false
		return core.Save_File{e.tab_id}, true
	}})
	bind("find_in_file", {make = proc() -> (core.Command, bool) {
		e := active_editor()
		if e == nil || e.refused != "" do return nil, false
		return core.Set_Focus{"editor_find"}, true
	}, prepare = proc() {if e := active_editor(); e != nil do e.bar = .Find}})
	// terminal search and OSC 133 prompt jumping (term_search.odin): ⌘F opens the find bar on a
	// terminal/agent tab (same shortcut as Find in file); ⇧⌘↑ / ⇧⌘↓ jump between shell prompts.
	bind("term_find", {make = proc() -> (core.Command, bool) {
		if term_search_target() == nil do return nil, false
		return core.Set_Focus{"term_find"}, true
	}, prepare = proc() {term_search_prepare(term_search_target())}})
	bind("term_prev_prompt", {make = proc() -> (core.Command, bool) {
		return nil, term_search_target() != nil
	}, ui = proc() {term_jump_prompt(term_search_target(), -1)}})
	bind("term_next_prompt", {make = proc() -> (core.Command, bool) {
		return nil, term_search_target() != nil
	}, ui = proc() {term_jump_prompt(term_search_target(), 1)}})
	bind("search_project")
	bind("goto_symbol", {make = proc() -> (core.Command, bool) {
		e := active_editor()
		return nil, e != nil && e.view == .File && e.refused == "" && !e.image_tab
	}, ui = proc() {
		if state.focus_widget != "" do ui_do(core.Set_Focus{""})
		ed_outline_toggle(active_editor(), {app.pane.x, app.pane.y}, false)
	}})
	bind("peek_next_needing_you", {prepare = proc() {
		_, tab := core.next_needing_target()
		ui_bridge_request("peek_next_needing_you", tab != nil ? tab.id : 0)
	}})
	bind("files_reveal_active", {make = proc() -> (core.Command, bool) {
		e := active_editor()
		if e == nil || e.view != .File do return nil, false
		return core.Files_Reveal{path = e.path}, true
	}, prepare = proc() {ui_do(core.Set_Left_Tab{tab = .Files})}})
	bind("goto_line", {make = proc() -> (core.Command, bool) {
		e := active_editor()
		if e == nil || e.refused != "" || md_preview_for(e) != nil do return nil, false
		return core.Set_Focus{"editor_goto"}, true
	}, prepare = proc() {
		if e := active_editor(); e != nil {
			e.bar = .Goto
			tf_set(&e.find.goto_line, "")
		}
	}})
	bind("select_next_occurrence", {make = proc() -> (core.Command, bool) {
		e := active_editor()
		return nil, e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab
	}, ui = proc() {
		if e := active_editor(); e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab {
			ed_select_next_occurrence(e)
		}
	}, detail = proc() -> string {return "⌘D"}})
	bind("select_all_occurrences", {make = proc() -> (core.Command, bool) {
		e := active_editor()
		return nil, e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab
	}, ui = proc() {
		if e := active_editor(); e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab {
			ed_select_all_occurrences(e)
		}
	}})
	bind("add_cursor_above", {make = proc() -> (core.Command, bool) {
		e := active_editor()
		return nil, e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab
	}, ui = proc() {
		if e := active_editor(); e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab {
			ed_add_cursor_vertical(e, -1)
		}
	}, detail = proc() -> string {return "⌥⌘↑"}})
	bind("add_cursor_below", {make = proc() -> (core.Command, bool) {
		e := active_editor()
		return nil, e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab
	}, ui = proc() {
		if e := active_editor(); e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab {
			ed_add_cursor_vertical(e, 1)
		}
	}, detail = proc() -> string {return "⌥⌘↓"}})
	bind("toggle_wrap", {make = proc() -> (core.Command, bool) {
		e := active_editor()
		if e == nil || md_preview_for(e) != nil do return nil, false
		return core.Set_Wrap{e.tab_id, !e.wrap}, true
	}, detail = proc() -> string {
		e := active_editor()
		return e != nil && e.wrap ? "on" : "off"
	}})
	bind("diff_head", {make = proc() -> (core.Command, bool) {
		e := active_editor()
		if e == nil || e.tab_id == 0 || e.view != .File || e.refused != "" || !e.git.in_repo do return nil, false
		return core.Diff_File{e.tab_id, .Diff_Head}, true
	}})
	// the Deck (no session on screen), and from it back to the session it took off screen (else
	// the first open one)
	bind("deck_view")
	bind("attention_view")
	bind("show_sessions")
	// the IDE's Project Files (deckhand.work's IDE mode: the files tab maps to it)
	bind("show_files")
	bind("show_tools")
	bind("show_tool_library")
	bind("show_project_settings")
	// the Lua root's dialogs by their focus (ui/deckhand/root.lua OVERLAYS)
	bind("show_fleet", {ui = proc() {lua_overlay_toggle("fleet")}})
	bind("inspect_ui", {make = proc() -> (core.Command, bool) {return nil, true}, ui = inspect_toggle})
	bind("edit_ui", {ui = proc() {lua_overlay_toggle("edit_ui")}})
	bind("new_dry_dock", {ui = proc() {lua_overlay_toggle("dry_dock")}})
	bind("files_collapse_all", {make = proc() -> (core.Command, bool) {
		root := core.uv_files_root(state)
		if root == "" do return nil, false
		return core.Files_Collapse_All{root = root}, true
	}, done = proc() -> string {return "Folders collapsed"}})
	// the header's eye: gitignored rows leave the tree (and the selection: core files_rows), or come back dimmed
	bind("files_toggle_ignored", {title = proc() -> string {
		return state.files.hide_ignored ? "Show ignored files" : "Hide ignored files"
	}})
	bind("files_refresh", {make = proc() -> (core.Command, bool) {
		root := core.uv_files_root(state)
		if root == "" do return nil, false
		return core.Set_Left_Tab{tab = .Files}, true
	}, prepare = proc() {
		// listings, git status and the file list are read again
		core.ui_native_refresh(core.uv_files_root(state), web = false)
	}})
	bind("files_reveal_finder", {make = proc() -> (core.Command, bool) {
		root := core.uv_files_root(state)
		if root == "" do return nil, false
		p := core.files_ui.cursor
		if p == "" || !strings.has_prefix(p, root) || !os.exists(p) do p = root
		return core.Reveal_In_Finder{path = p}, true
	}})
	bind("settings_refresh", {make = proc() -> (core.Command, bool) {
		return core.Set_Focus{"settings"}, true
	}, prepare = proc() {
		// every listing the page's search reads is read again
		ad := core.settings_agent_dir()
		core.files_path_changed(ad)
		for d in core.files_cached_dirs(ad) do core.files_path_changed(d)
		if cwd := core.settings_project_cwd(); cwd != "" do core.fs_model_changed(strings.concatenate({cwd, "/.pi"}, context.temp_allocator))
		core.harness_checklist_refresh() // the Harnesses & Accounts rows look again (ui_harness.odin)
		core.settings_gen += 1
	}})
	bind("reveal_file", {make = proc() -> (core.Command, bool) {
		e := active_editor()
		if e == nil || e.view != .File do return nil, false
		return core.Reveal_In_Finder{path = e.path}, true
	}})
	bind("restart_without_mods", {done = proc() -> string {return "Mods paused"}})
	bind("atlas_inbox_approve", {make = proc() -> (core.Command, bool) {return inbox_command("a")}})
	bind("atlas_inbox_dismiss", {make = proc() -> (core.Command, bool) {return inbox_command("d")}})
	bind("atlas_inbox_dismiss_once", {make = proc() -> (core.Command, bool) {return inbox_command("x")}})
	bind("answer_action_item", {make = proc() -> (core.Command, bool) {
		t := core.right_panels_tab(core.cur())
		return nil, t != nil && t.machine == 0 && core.tab_open_action_items_count(t^) > 0
	}, ui = proc() {
		t := core.right_panels_tab(core.cur())
		if t == nil do return
		ui_bridge_request("answer_action_item", t.id, state.current_session)
		ui_do(core.Set_Left_Tab{tab = .Sessions, keep_layout = true})
		if !state.layout.right_open do ui_do(core.Set_Layout{right_open = true})
	}})
	bind("setup_pick_main", {label = "Choose the main folder…", no_palette = true, pick_folder = true, make = setup_can_pick, ui = proc() {setup_picked("main")}})
	bind("setup_pick_chats", {label = "Choose the chats folder…", no_palette = true, pick_folder = true, make = setup_can_pick, ui = proc() {setup_picked("chats")}})
}

// Tab shortcuts submit directly (without a checked command toast).
tab_nth_run :: proc(i: int) {ui_tab_action(fmt.tprintf("tab_%d", i + 1))}

ui_tab_action :: proc(id: string) {
	if cmd, ok := core.ui_window_action(id, state); ok do ui_do(cmd)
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
// registry: actions_init), else what it switches, else its id in words ("Reload all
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
