package main

// Buttons, toolbar, quick settings, dividers, Atlas UI tabs/inbox/IME, rename/job-sheet fields,
// and panel scroll/fold contracts (ui_toolbar.odin, ui_atlas*.odin, ui_panels.odin).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import jg "jsonguard"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
bt_reset :: proc(t: ^testing.T) -> runtime.Allocator {
	testing.cleanup(t, proc(_: rawptr) { free_all(context.temp_allocator) }, nil)
	context.allocator = tk_window_reset()
	state.layout.left_open = true
	state.layout.right_open = true
	menu = {}
	divider = {}
	core.tk_env(t, "SHELL", "/bin/sh")
	core.tk_env(t, "DECKHAND_CMD", "sleep 30")
	return runtime.heap_allocator()
}

@(private = "file")
Bt_Atlas_Env :: struct {
	dir, notes: string,
	old_home:   string,
	old_notes:  string,
	old_win:    core.Window_Hooks,
}

@(private = "file")
bt_atlas_env :: proc(t: ^testing.T, with_window_hooks := false) -> ^Bt_Atlas_Env {
	e := new(Bt_Atlas_Env, runtime.heap_allocator())
	e.dir = core.tk_dir(t, "pd-bt-atlas")
	e.notes = fmt.aprintf("%s/notes", e.dir)
	_ = os.make_directory_all(e.notes)
	e.old_home = core.home_root
	e.old_notes = state.settings.home_dir
	e.old_win = core.window
	core.home_root = e.dir
	state.settings.home_dir = e.notes
	if with_window_hooks do core.window = window_hooks_app()
	testing.cleanup(t, proc(p: rawptr) {
		e := (^Bt_Atlas_Env)(p)
		for _, ed in editors do if ed != nil do editor_free(ed)
		clear(&editors)
		for _, x in core.terms do core.reader_stop_and_close(x)
		settings_page_off()
		atlas_clear_tab_scope_filter()
		atlas_drawer_clear()
		atlas_skill_picker_clear()
		state.home_open = false
		state.settings.learning_paused = false
		state.settings.mods_paused = false
		atlas_page.tab = .Chat
		atlas_page.overview.paths.memory_md = ""
		atlas_inbox_set_selected(0)
		atlas_inbox_set_expanded(-1)
		tf_set(&atlas_page.sr_field, "")
		_ = atlas_prop_reset_arena()
		core.dead_tab_reset()
		core.window = e.old_win
		core.home_root = e.old_home
		state.settings.home_dir = e.old_notes
		divider = {}
		delete(e.notes, runtime.heap_allocator())
		free(e, runtime.heap_allocator())
	}, e)
	return e
}

@(private = "file")
hit_at :: proc(name: string, index: u32 = 0) -> (Hit, bool) {
	_ = ui_layout(1400, 860)
	d := clay.GetElementData(clay.ID(name, index))
	if !d.found do return nil, false
	b := d.boundingBox
	clay.SetPointerState({b.x + b.width / 2, b.y + b.height / 2}, false)
	return ui_hit(), true
}

@(private = "file")
hover :: proc(h: Hit) {
	ui_hover = h
	tip_hover_changed()
}

@(private = "file")
expect_tip :: proc(t: ^testing.T, h: Hit, action_id: string, loc := #caller_location) {
	a := action_by_id(action_id)
	if !testing.expectf(t, a != nil, "no action %q", action_id, loc = loc) do return
	label, keys := hit_tip(h)
	testing.expectf(t, label == a.label && keys == a.keys, "tooltip %v: %q %q, want %q %q", h, label, keys, a.label, a.keys, loc = loc)
}

// 1. Quick settings' rows keep their element ids ("pop" N) for scenes; retire in place, never remove.
@(test)
pop_item_ids_stay_put :: proc(t: ^testing.T) {
	Row :: struct { it: Pop_Item, id: int }
	for r in ([]Row{
		{.Appearance_Dark, 2}, {.Look_Ghostty, 5}, {.Rescan, 17}, {.Text_Small, 20},
		{.Text_Large, 23}, {.Reload_Pi, 25}, {.Refresh_Env, 28}, {.Restart_Claude, 29}, {.Dim_Panes, 43},
	}) {
		testing.expect_value(t, int(r.it), r.id)
	}
}

// 2. Action/button uniqueness, reachability in real Clay layouts, click dispatch, tooltips,
//    pi tab close confirmation, overlay caller authority, harness picker anchoring, path wrapping.
@(test)
buttons_actions_reachability_and_dispatch :: proc(t: ^testing.T) {
	context.allocator = bt_reset(t)
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return
	ui := core.Caller{kind = .UI}

	// Table invariants: unique actions, unique element ids, tooltips agree with ACTIONS
	seen := make(map[string]string, context.temp_allocator)
	elems := make(map[string]bool, context.temp_allocator)
	for b in Button {
		info := BUTTONS[b]
		testing.expectf(t, info.element not_in elems, "duplicate element %q", info.element)
		elems[info.element] = true
		if info.action == "" do continue
		testing.expectf(t, action_by_id(info.action) != nil, "button %v: unknown action %q", b, info.action)
		if b != .Fleet do expect_tip(t, Hit_Button(b), info.action)
		if b == .Empty_New_Chat || b == .Empty_Close || b == .Empty_Next do continue
		testing.expectf(t, info.action not_in seen, "duplicate action %q (%s, %v)", info.action, seen[info.action], b)
		seen[info.action] = fmt.tprint(b)
	}
	for it in Pop_Item {
		if it == .Bell_OS || it == .Chats_Readonly do continue
		id := POP_ACTIONS[it]
		testing.expectf(t, action_by_id(id) != nil && id not_in seen, "popover %v action %q", it, id)
		seen[id] = fmt.tprint(it)
	}
	for r in shortcut_rows() do testing.expect(t, r.label != "" && (r.keys != "") != r.head)
	testing.expect(t, len(shortcut_rows()) >= 10 && NEW_MENU_TIP != "", "shortcuts & menu tip")

	// Empty state + open session + left hidden + quick settings popover + shortcuts sheet + hover …
	dir := core.tk_dir(t, "pd-bt")
	core.tk_env(t, "HOME", fmt.tprintf("%s/home", dir))
	old_root := core.home_root
	core.home_root = fmt.tprintf("%s/data", dir)
	defer core.home_root = old_root
	core.rescan_now()
	testing.expect(t, core.run_command(core.Add_Project{cwd = dir}, ui).ok)

	// New chat picker anchors under New_Chat and Empty_New_Chat
	core.harness_installed_probe[.Pi] = proc() -> bool { return true }
	core.harness_installed_probe[.Claude] = proc() -> bool { return true }
	defer {
		core.harness_installed_probe[.Pi] = nil
		core.harness_installed_probe[.Claude] = nil
		if menu.open do menu_close()
	}
	testing.expect(t, core.chats_project() != nil, "Chats project")
	for b in ([]Button{.New_Chat, .Empty_New_Chat}) {
		_ = ui_layout(1400, 860)
		d := clay.GetElementData(clay.ID(BUTTONS[b].element))
		if !testing.expect(t, d.found, "new chat button laid out") do continue
		button_click(b)
		_, is_ns := menu.target.(core.Menu_New_Session)
		bb := d.boundingBox
		testing.expect(t, menu.open && is_ns && abs(menu.at.x - bb.x) < 1 && menu.at.y >= bb.y + bb.height && menu.at.y < bb.y + bb.height + px(SP_4), "picker anchored under button")
		menu_close()
	}

	for b in ([]Button{.Toggle_Left, .New_Chat, .Search, .Settings, .Toggle_Right, .Empty_New_Chat, .Empty_Add_Project}) {
		h, found := hit_at(BUTTONS[b].element)
		testing.expectf(t, found && h == Hit(Hit_Button(b)), "empty %v: %v", b, h)
	}
	core.run_command(core.New_Chat{project_id = state.selected_project}, ui)
	core.run_command(core.New_Shell_Tab{session = core.cur().id}, ui)
	for b in ([]Button{.Toggle_Left, .New_Chat, .Search, .New_Tab, .New_Menu, .Restart_Session, .Settings, .Toggle_Right}) {
		h, found := hit_at(BUTTONS[b].element)
		testing.expectf(t, found && h == Hit(Hit_Button(b)), "open %v: %v", b, h)
	}
	_, empty_still := hit_at(BUTTONS[.Empty_New_Chat].element)
	testing.expect(t, !empty_still, "empty state gone with open tab")
	cs := core.cur()
	for tab, i in cs.tabs {
		h, found := hit_at("tabclose", u32(i))
		testing.expectf(t, found && h == Hit(Hit_Close_Tab(tab.id)), "tab %d close: %v", i, h)
	}
	expect_tip(t, Hit_Close_Tab(cs.tabs[0].id), "close_session")
	expect_tip(t, Hit_Close_Tab(cs.tabs[1].id), "close_tab")
	expect_tip(t, Hit_Home{}, "toggle_agent")
	ha, founda := hit_at("homebutton")
	testing.expect(t, founda && ha == Hit(Hit_Home{}), "homebutton hit")

	core.run_command(core.Set_Layout{left_open = false}, ui)
	for b in ([]Button{.Toggle_Left, .New_Chat}) {
		h, found := hit_at(BUTTONS[b].element)
		testing.expectf(t, found && h == Hit(Hit_Button(b)), "left hidden %v: %v", b, h)
	}
	core.run_command(core.Set_Layout{left_open = true}, ui)

	testing.expect(t, core.run_command(core.Set_Folder{kind = .Chats, path = dir}, ui).ok)
	core.run_command(core.Set_Focus{"settings"}, ui)
	_ = ui_layout(1400, 860)
	for it in POP_ORDER {
		if !pop_item_shown(it) do continue
		popover.selected = int(it)
		h, found := hit_at("pop", u32(it))
		testing.expectf(t, found && h == Hit(Hit_Pop(it)), "pop %v: %v", it, h)
		if it >= .Look_Graphite && it <= .Look_Ghostty do expect_tip(t, h, POP_ACTIONS[it])
	}
	under, _ := hit_at(BUTTONS[.Search].element)
	testing.expect(t, under == nil, "popover covers underlying toolbar")
	core.run_command(core.Set_Focus{"shortcuts"}, ui)
	hs, founds := hit_at("sheet_close")
	testing.expect(t, founds && hs == Hit(Hit_Sheet_Close{}), "sheet_close hit")
	core.run_command(core.Set_Focus{""}, ui)

	if p := core.find_project(state.selected_project); p != nil {
		hover(Hit_Project(p.id))
		_ = ui_layout(1400, 860)
		hm, foundm := hit_at("projmore", 0)
		testing.expect(t, foundm && hm == Hit(Hit_More_Project(p.id)), "project … hit")
		hover(nil)
	}

	// Pi tab close always confirms even when idle
	cs.tabs[0].agent = .Idle
	sid := cs.id
	close_tab_click(cs.tabs[0].id)
	core.inbox_drain()
	testing.expect(t, len(state.pending_confirmations) == 1 && core.find_session(sid) != nil, "pi tab close asks")
	if len(state.pending_confirmations) == 1 {
		confirm_pending(state.pending_confirmations[0].token)
		core.inbox_drain()
	}
	testing.expect(t, core.find_session(sid) == nil && len(state.pending_confirmations) == 0, "confirmed close")

	// Click dispatch + tooltips + overlay caller authority
	button_click(.Toggle_Left); button_click(.Toggle_Right); button_click(.Search)
	core.inbox_drain()
	testing.expect(t, !state.layout.left_open && !state.layout.right_open && state.focus_widget == "palette", "toolbar clicks")
	button_click(.Settings); core.inbox_drain()
	testing.expect_value(t, state.focus_widget, "settings")
	button_click(.Settings); core.inbox_drain()
	testing.expect_value(t, state.focus_widget, "")
	pop_run(.Appearance_Dark); pop_run(.Look_Warm); pop_run(.Reduce_Motion); core.inbox_drain()
	testing.expect(t, state.settings.appearance == .Dark && state.settings.theme == .Warm && state.settings.reduce_motion, "popover runs")
	core.run_command(core.Set_Focus{"settings"}, ui)
	pop_run(.Shortcuts); core.inbox_drain()
	testing.expect_value(t, state.focus_widget, "shortcuts")
	core.run_command(core.Set_Focus{""}, ui)

	hover(Hit_Button(.New_Chat))
	testing.expect(t, !tip_due(), "tip waits delay")
	tip.since = time.tick_add(time.tick_now(), -TIP_DELAY)
	testing.expect(t, tip_due() && !tip_due(), "tip due once")
	tip_dismiss()
	testing.expect(t, !tip.shown, "tip dismissed")
	hover(nil)

	for kind in ([]core.Caller_Kind{.Control, .Script}) {
		for w in ([]string{"settings", "shortcuts", "palette"}) {
			r := core.run_command(core.Set_Focus{w}, {kind = kind})
			testing.expect(t, !r.ok && state.focus_widget == "", "non-UI refused overlay")
		}
	}
	testing.expect(t, core.run_command(core.Set_Focus{"settings"}, ui).ok)
	core.run_command(core.Set_Focus{""}, {kind = .Control})
	testing.expect_value(t, state.focus_widget, "")

	// Harness setup card path wrapping
	cmd := "$ /Users/someone/workspace/projects/deckhand-harness-setup/build/harness-setup/home-old/.pi/agent/bin/pi update --self"
	room := text_width("$ /Users/someone/workspace/projects/", .Mono)
	shown := break_long_words(cmd, room, .Mono)
	joined, _ := strings.replace_all(shown, "\n", "", context.temp_allocator)
	testing.expect(t, joined == cmd && strings.contains(shown, "/\n"), "breaks after slash losslessly")
	for ln in strings.split(shown, "\n", context.temp_allocator) {
		for w in strings.fields(ln, context.temp_allocator) do testing.expectf(t, text_width(w, .Mono) <= room, "%q fits", w)
	}
	testing.expect_value(t, break_long_words("$ npm update", room, .Mono), "$ npm update")
	testing.expect(t, strings.count(break_long_words(strings.repeat("x", 200, context.temp_allocator), room, .Mono), "\n") > 0, "unbroken wraps")
}

// 3. Divider drag invariants: hiding mid-drag preserves width, bare click at small window keeps
//    saved widths, dragging right divider updates right_width accurately.
@(test)
divider_drag_and_clamp_invariants :: proc(t: ^testing.T) {
	context.allocator = bt_reset(t)
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return
	defer divider = {}

	state.layout.left_width = 333
	divider = {active = true, which = 0, x0 = 0, w0 = 333, value = 360}
	core.run_command(core.Set_Layout{left_open = false}, {kind = .UI})
	divider_release()
	core.inbox_drain()
	testing.expect(t, state.layout.left_width == 333 && !divider.active, "hide mid-drag preserves width")

	state.layout.left_open, state.layout.right_open = true, true
	state.layout.left_width, state.layout.right_width = 480, 560
	_ = ui_layout(900, 700)
	for which in 0 ..< 2 {
		divider_press(which, 0, 1)
		divider_release()
		core.inbox_drain()
	}
	testing.expect(t, state.layout.left_width == 480 && state.layout.right_width == 560, "bare click keeps saved widths")

	state.layout.left_width, state.layout.right_width = core.LEFT_WIDTH_DEFAULT, core.RIGHT_WIDTH_DEFAULT
	_ = ui_layout(1600, 900)
	x := clay.GetElementData(clay.ID("right")).boundingBox.x
	divider_press(1, x, 1)
	divider_move(x + 40)
	divider_release()
	core.inbox_drain()
	testing.expect_value(t, state.layout.right_width, 280)
}

// 4. Unified Atlas session: pinned tabs (no close button), Inbox vs Chat terminal focus,
//    Resume_Learning/Mods non-toggle idempotence, and closable/dirty Editor_Tab inside Atlas.
@(test)
atlas_session_tabs_focus_and_file_tabs :: proc(t: ^testing.T) {
	context.allocator = bt_reset(t)
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return
	env := bt_atlas_env(t, with_window_hooks = true)
	mem_path := fmt.tprintf("%s/MEMORY.md", env.dir)
	_ = os.write_entire_file(mem_path, transmute([]u8)string("# Memory\n- test note\n"))

	// Open directly to Inbox: active view is Inbox and Chat terminal never gets key_tab()
	atlas_page_click({what = .Open_Inbox})
	core.inbox_drain()
	atlas_page_sync()
	av, is_av := atlas_active_view()
	testing.expect(t, atlas_session_active() && is_av && av == .Inbox && core.home_tab() != nil && core.key_tab() != core.home_tab(), "Inbox does not focus Chat term")
	_ = ui_layout(1600, 900)
	testing.expect(t, clay.GetElementData(atlas_scroll_id(.Inbox)).found && !clay.GetElementData(clay.ID("terminal")).found, "Inbox laid out without terminal")

	// Switch to Chat: focuses Atlas terminal, pinned tab has no close button, legacy overlays retired
	atlas_page_open(.Chat)
	core.inbox_drain()
	atlas_page_sync()
	testing.expect(t, atlas_page.tab == .Chat && core.key_tab() == core.home_tab() && core.agent_term() != nil, "Chat focuses Atlas term")
	_ = ui_layout(1600, 900)
	testing.expect(t, clay.GetElementData(clay.ID("tabs")).found && clay.GetElementData(clay.ID("terminal")).found, "unified Atlas layout")
	testing.expect(t, !clay.GetElementData(clay.ID("atlas_page")).found && !clay.GetElementData(clay.ID("atlas_head")).found && !clay.GetElementData(clay.ID("tabclose", 0)).found, "pinned tabs, no legacy overlay")
	_, _, tw, th, tok := ui_terminal_rect()
	testing.expect(t, tok && tw > 100 && th > 100, "valid terminal rect")

	// Resume_Learning / Resume_Mods are idempotent unpause (never toggle to paused)
	state.settings.learning_paused, state.settings.mods_paused = false, false
	atlas_page_click({what = .Resume_Learning})
	atlas_page_click({what = .Resume_Mods})
	testing.expect(t, !state.settings.learning_paused && !state.settings.mods_paused, "Resume never pauses")

	// Quick_File MEMORY.md opens real Editor_Tab inside Atlas; close stays in Atlas; dirty tracked
	atlas_page_open(.Memory)
	core.inbox_drain()
	atlas_page_sync()
	atlas_page.res[.Overview].loaded = true
	atlas_page.overview.paths.memory_md = mem_path
	atlas_page_click({what = .Quick_File, idx = 1})
	core.inbox_drain()
	ed := active_editor()
	if !testing.expect(t, atlas_session_active() && ed != nil, "MEMORY.md opened in Atlas") do return
	_ = ui_layout(1600, 900)
	testing.expect(t, clay.GetElementData(clay.ID("tab_pin_div")).found && clay.GetElementData(clay.ID("ed_tools")).found, "divider & editor toolbar")
	ui_do(core.Close_Tab{tab_id = ed.tab_id})
	core.inbox_drain()
	testing.expect(t, atlas_session_active() && active_editor() == nil, "close stays in Atlas")

	atlas_page_click({what = .Quick_File, idx = 1})
	core.inbox_drain()
	ed = active_editor()
	if !testing.expect(t, ed != nil, "reopened MEMORY.md") do return
	ed_insert(ed, "\n- unsaved edit", .Typing)
	found_unsaved := false
	for up in tab_views_unsaved_paths() do if up == ed.path do found_unsaved = true
	testing.expect(t, editor_dirty(ed) && editors_unsaved() >= 1 && found_unsaved, "dirty Atlas editor tracked")

	// Set_Home{open=false} leaves Atlas
	testing.expect(t, core.run_command(core.Set_Home{open = false}, {kind = .UI}).ok)
	_ = ui_layout(1600, 900)
	testing.expect(t, !atlas_session_active(), "left Atlas")
}

// 5. Atlas Restart_Session: confirms when working -> fresh PID, immediate when idle -> fresh PID,
//    stale reload.note never wedges atlas_restarting(), restart_waiting blocks Start_Home.
@(test)
atlas_restart_process_and_wait_guard :: proc(t: ^testing.T) {
	context.allocator = bt_reset(t)
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return
	_ = bt_atlas_env(t)

	wait_respawn :: proc(ht: ^core.Tab) {
		deadline := time.tick_add(time.tick_now(), 4 * time.Second)
		for time.tick_diff(time.tick_now(), deadline) > 0 {
			core.pump_all()
			core.pty_reap()
			core.dead_tab_tick()
			if ht.status == .Running && !core.restart_waiting(ht.id) do break
			time.sleep(15 * time.Millisecond)
		}
	}

	if !testing.expect(t, core.run_command(core.Set_Home{open = true}, {kind = .UI}).ok, "Set_Home") do return
	hs, ht := core.home_session(), core.home_tab()
	tm1 := ht != nil ? core.term_of(ht.id) : nil
	if !testing.expect(t, hs != nil && ht != nil && ht.status == .Running && tm1 != nil && tm1.pty.pid > 0, "Atlas running") do return
	pid1 := tm1.pty.pid

	ht.agent = .Working
	action_run("restart_session")
	core.inbox_drain()
	if !testing.expect_value(t, len(state.pending_confirmations), 1) do return
	pc := state.pending_confirmations[0]
	rs, is_rs := pc.command.(core.Restart_Session)
	testing.expect(t, is_rs && rs.session == hs.id && rs.tab_id == ht.id, "Restart_Session confirmation")
	if !testing.expect(t, core.run_command(core.Restart_Session{session = hs.id, confirm = pc.token}, {kind = .UI}).ok) do return
	wait_respawn(ht)
	tm2 := core.term_of(ht.id)
	if !testing.expect(t, ht.status == .Running && tm2 != nil && tm2.pty.pid > 0 && tm2.pty.pid != pid1, "fresh PID after confirm") do return
	pid2 := tm2.pty.pid

	ht.agent = .Idle
	action_run("restart_session")
	core.inbox_drain()
	testing.expect_value(t, len(state.pending_confirmations), 0)
	wait_respawn(ht)
	tm3 := core.term_of(ht.id)
	if !testing.expect(t, ht.status == .Running && tm3 != nil && tm3.pty.pid > 0 && tm3.pty.pid != pid2, "immediate respawn when idle") do return

	ht.reload.note = "restarting"
	testing.expect(t, !atlas_restarting(), "stale note does not wedge")
	ht.reload.note = ""
	append(&core.restart_waits, core.Restart_Wait{tab = ht.id, pid = tm3.pty.pid, since = time.tick_now()})
	testing.expect(t, atlas_restarting(), "restart_waiting reports restarting")
	sr := core.run_command(core.Start_Home{}, {kind = .UI})
	testing.expect(t, !sr.ok && strings.contains(sr.error, "restarting"), sr.error)
}

// 6. Atlas Inbox keyboard triage (↓/j/k/Enter/X/D/A + key_repeat + CHAR/KEY_UP leak guard),
//    scope filtering, ID pinning across background refresh, and retargeting/supersede-flip writes.
@(test)
atlas_inbox_triage_retargeting_and_scope :: proc(t: ^testing.T) {
	context.allocator = bt_reset(t)
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return
	env := bt_atlas_env(t)

	stage :: proc(t: ^testing.T, p: core.Pending_Proposal) -> string {
		id, _, err := core.pending_proposals_stage(p)
		testing.expect(t, err == "" && id != "", err)
		return id
	}
	p1 := stage(t, {kind = "memory", signature = core.proposal_memory_signature("preference", "Keep answers concise"), scope_key = core.proposal_scope_key("/tmp/deckhand", "", ""), scope_projects = "/tmp/deckhand", summary = "Keep answers concise", mem_text = "Keep answers concise", mem_kind = "preference", mem_target = "recall"})
	_ = stage(t, {kind = "memory", signature = core.proposal_memory_signature("lesson", "Dismiss me once"), summary = "Dismiss me once", mem_text = "Dismiss me once", mem_kind = "lesson", mem_target = "recall"})
	_ = stage(t, {kind = "memory", signature = core.proposal_memory_signature("lesson", "Never suggest again"), summary = "Never suggest again", mem_text = "Never suggest again", mem_kind = "lesson", mem_target = "recall"})
	_ = p1

	_ = core.run_command(core.Set_Home{open = true}, {kind = .UI})
	atlas_page_open(.Inbox)
	core.inbox_drain()
	atlas_page_sync()
	state.focus_widget = ""
	atlas_page.res[.Overview].loaded = true
	atlas_proposals_refresh()
	testing.expect_value(t, len(atlas_page.proposals), 3)
	atlas_page.inbox_selected = 0

	send_ev :: proc(e: sapp.Event) -> bool { ev := e; return atlas_page_event(&ev) }
	testing.expect(t, send_ev({type = .KEY_DOWN, key_code = .DOWN}) && atlas_page.inbox_selected == 1, "Down")
	testing.expect(t, send_ev({type = .KEY_DOWN, key_code = .J}) && atlas_page.inbox_selected == 2, "J")
	testing.expect(t, send_ev({type = .KEY_DOWN, key_code = .K}) && atlas_page.inbox_selected == 1, "K")
	testing.expect(t, send_ev({type = .KEY_DOWN, key_code = .ENTER}) && atlas_page.inbox_expanded == 1, "Enter")
	testing.expect(t, send_ev({type = .KEY_DOWN, key_code = .X, key_repeat = true}) && len(atlas_page.proposals) == 3, "key_repeat ignored")
	testing.expect(t, send_ev({type = .KEY_DOWN, key_code = .X}) && len(atlas_page.proposals) == 2, "X dismisses once")
	atlas_rejections_refresh()
	testing.expect_value(t, len(atlas_page.rejections), 0)
	atlas_page.inbox_selected = 0
	testing.expect(t, send_ev({type = .KEY_DOWN, key_code = .D}) && len(atlas_page.proposals) == 1, "D remembers rejection")
	atlas_rejections_refresh()
	testing.expect_value(t, len(atlas_page.rejections), 1)

	atlas_page_click(atlas_proposal_hit(.Proposal_Target_Loaded, 0))
	atlas_page_click(atlas_proposal_hit(.Proposal_Scope_All, 0))
	p0_ui := atlas_prop_ui_get(atlas_page.proposals[0].id)
	testing.expect(t, p0_ui.override_target == "loaded" && p0_ui.broad_projects, "target & scope overridden")
	testing.expect(t, send_ev({type = .KEY_DOWN, key_code = .A}) && send_ev({type = .CHAR, char_code = 'a'}) && send_ev({type = .KEY_UP, key_code = .A}), "A consumes down+char+up")
	testing.expect_value(t, len(atlas_page.proposals), 0)
	um, uerr := os.read_entire_file(fmt.tprintf("%s/memory/USER.md", env.notes), context.temp_allocator)
	testing.expect(t, uerr == nil && strings.contains(string(um), "Keep answers concise") && !strings.contains(string(um), "[scope:"), "wrote USER.md without project scope")

	// Scope filter matrix
	atlas_open_applied_to_tab()
	core.inbox_drain()
	atlas_page_sync()
	testing.expect(t, settings_page_shown() && spage.section == .Instructions && atlas_page.tab_scope_filter.active, "applied_to_tab opens Instructions")
	atlas_set_tab_scope_filter("/Users/me/deckhand", "pi", "openrouter/qwen-2.5-coder")
	testing.expect(t, atlas_tab_scope_matches("", "", "") && atlas_tab_scope_matches("/Users/me/deckhand", "pi", "qwen"), "matching scopes")
	testing.expect(t, !atlas_tab_scope_matches("/Users/me/deckhand", "pi", "haiku") && !atlas_tab_scope_matches("/Users/me/other-repo", "pi", "qwen"), "non-matching scopes")
	atlas_page_click({what = .Sr_Scope_Clear})
	testing.expect(t, !atlas_page.tab_scope_filter.active, "clear resets scope filter")

	// ID pinning + retargeting (memory/user preserved) + supersede flip -> recall leaves USER.md intact
	settings_page_off()
	w0 := client_run(core.Memory_Write{op = "add", tier = "loaded", target = "user", kind = "preference", text = "Original user note stays intact", source = "user"})
	if !testing.expect(t, w0.ok, w0.error) do return
	v0, _ := jg.parse_string(w0.data, .JSON, true, context.temp_allocator, max_depth = 6)
	orig_id := strings.clone(string(v0.(json.Object)["id"].(json.String)), context.temp_allocator)
	id_mp := stage(t, {kind = "memory", signature = core.proposal_memory_signature("preference", "Project preference stored in MEMORY"), summary = "Mem pref", mem_text = "Project preference stored in MEMORY", mem_kind = "preference", mem_target = "memory"})
	id_uf := stage(t, {kind = "memory", signature = core.proposal_memory_signature("fact", "Personal fact stored in USER"), summary = "User fact", mem_text = "Personal fact stored in USER", mem_kind = "fact", mem_target = "user"})
	id_sup := stage(t, {kind = "memory", signature = core.proposal_memory_signature("preference", "Flipped supersede goes to recall"), summary = "Sup", mem_text = "Flipped supersede goes to recall", mem_kind = "preference", mem_target = "user", supersedes_id = orig_id})
	state.home_open = true
	atlas_page.tab = .Inbox
	atlas_proposals_refresh()
	find_idx :: proc(id: string) -> int {
		for p, i in atlas_page.proposals do if p.id == id do return i
		return -1
	}
	atlas_inbox_set_selected(find_idx(id_mp))
	atlas_inbox_set_expanded(find_idx(id_mp))
	id_extra := stage(t, {kind = "memory", signature = core.proposal_memory_signature("lesson", "Newly arrived card at index 0"), summary = "New", mem_text = "Newly arrived card at index 0", mem_kind = "lesson", mem_target = "recall"})
	atlas_proposals_refresh()
	testing.expect(t, atlas_page.proposals[0].id == id_extra && atlas_page.proposals[atlas_page.inbox_selected].id == id_mp && atlas_page.proposals[atlas_page.inbox_expanded].id == id_mp, "ID pinned across refresh")

	sel := atlas_page.inbox_selected
	testing.expect_value(t, atlas_prop_effective_file(atlas_page.proposals[sel]), "MEMORY.md")
	atlas_page_click(atlas_proposal_hit(.Proposal_Target_Recall, sel))
	testing.expect_value(t, atlas_prop_effective_file(atlas_page.proposals[sel]), "recall/preference.md")
	atlas_page_click(atlas_proposal_hit(.Proposal_Target_Loaded, sel))
	testing.expect(t, atlas_prop_ui_get(atlas_page.proposals[sel].id).override_target == "" && atlas_prop_effective_file(atlas_page.proposals[sel]) == "MEMORY.md", "memory target preserved")
	atlas_page_click(atlas_proposal_hit(.Proposal_Approve, sel))
	mb, merr := os.read_entire_file(fmt.tprintf("%s/memory/MEMORY.md", env.notes), context.temp_allocator)
	testing.expect(t, merr == nil && strings.contains(string(mb), "Project preference stored in MEMORY"), "wrote MEMORY.md")

	idx_uf := find_idx(id_uf)
	testing.expect_value(t, atlas_prop_effective_file(atlas_page.proposals[idx_uf]), "USER.md")
	atlas_page_click(atlas_proposal_hit(.Proposal_Target_Loaded, idx_uf))
	testing.expect_value(t, atlas_prop_ui_get(atlas_page.proposals[idx_uf].id).override_target, "")
	atlas_page_click(atlas_proposal_hit(.Proposal_Approve, idx_uf))
	ub, uerr2 := os.read_entire_file(fmt.tprintf("%s/memory/USER.md", env.notes), context.temp_allocator)
	testing.expect(t, uerr2 == nil && strings.contains(string(ub), "Personal fact stored in USER"), "wrote USER.md")

	idx_sup := find_idx(id_sup)
	atlas_page_click(atlas_proposal_hit(.Proposal_Target_Recall, idx_sup))
	atlas_page_click(atlas_proposal_hit(.Proposal_Approve, idx_sup))
	rb, rerr := os.read_entire_file(fmt.tprintf("%s/memory/recall/preference.md", env.notes), context.temp_allocator)
	ub2, _ := os.read_entire_file(fmt.tprintf("%s/memory/USER.md", env.notes), context.temp_allocator)
	testing.expect(t, rerr == nil && strings.contains(string(rb), "Flipped supersede goes to recall") && strings.contains(string(ub2), "Original user note stays intact"), "supersede flip wrote recall & kept USER.md")
}

// 7. Atlas IME & editor bar isolation (no leak to hidden project tabs), plus instructions edit
//    non-truncation, skills refresh/harness toggle cycle, and adoption inline confirmation.
@(test)
atlas_ime_isolation_and_instructions_skills :: proc(t: ^testing.T) {
	context.allocator = bt_reset(t)
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return

	@(static) got_proj: [dynamic]u8
	@(static) got_home: [dynamic]u8
	clear(&got_proj); clear(&got_home)

	mk_tv :: proc(id: u64, pos: [2]f32) -> ^Term_View {
		v := new(Term_View, runtime.heap_allocator())
		term_view_init(v)
		v.tab_id, v.cursor_px = id, pos
		term_views[id] = v
		return v
	}
	proj_v, home_v := mk_tv(501, {444, 555}), mk_tv(502, {111, 222})
	hidden_ed := new(Editor, runtime.heap_allocator())
	hidden_ed.tab_id, hidden_ed.view = 503, .File
	editors[503] = hidden_ed

	prev_hook, prev_caret := term_view_input_hook, ime.caret_rect
	term_view_input_hook = proc(v: ^Term_View, b: []u8) {
		if v.tab_id == 501 do append(&got_proj, ..b)
		if v.tab_id == 502 do append(&got_home, ..b)
	}
	defer {
		term_view_input_hook, ime.caret_rect = prev_hook, prev_caret
		delete_key(&term_views, 501); delete_key(&term_views, 502); delete_key(&editors, 503)
		term_view_free(proj_v); free(proj_v); term_view_free(home_v); free(home_v); editor_free(hidden_ed)
		delete(got_proj); delete(got_home); got_proj, got_home = nil, nil
		state.home, state.home_open, state.focus_widget, atlas_page.tab = 0, false, "", .Chat
	}

	ps := core.Open_Session{id = 10, project_id = 1, cwd = "/tmp", active_tab = 501}
	append(&ps.tabs, core.Tab{id = 501, kind = core.Shell_Tab{}, has_term = true, status = .Running}, core.Tab{id = 503, kind = core.Editor_Tab{path = "/tmp/a.txt"}, status = .Running})
	hs := core.Open_Session{id = 11, home = true, cwd = "/tmp", active_tab = 504}
	append(&hs.tabs, core.Tab{id = 502, title = "Chat", kind = core.Pi_Tab{}, pinned = true, has_term = true, status = .Running}, core.Tab{id = 504, title = "Memory", kind = core.Atlas_View_Tab{view = .Memory}, pinned = true}, core.Tab{id = 505, title = "Inbox", kind = core.Atlas_View_Tab{view = .Inbox}, pinned = true})
	core.session_panes_init(&hs)
	append(&state.open_sessions, ps, hs)
	state.home, state.current_session, state.home_open, state.focus_widget = 11, 11, true, ""

	ime.caret_rect = {10, 20, 2, 16}
	ime_commit("你好")
	testing.expect(t, len(got_proj) == 0 && len(got_home) == 0 && ime_anchor() == ime.caret_rect, "unfocused Memory blocks IME leak")
	ui_do(core.Focus_Tab{502}); core.inbox_drain()
	ime_commit("你好")
	anc := ime_anchor()
	testing.expect(t, len(got_proj) == 0 && string(got_home[:]) == "你好" && anc.x == 111 && anc.y == 222, "Chat routes IME to Atlas")
	state.open_sessions[0].active_tab = 503
	state.focus_widget = ""
	ui_do(core.Focus_Tab{505}); core.inbox_drain()
	action_run("goto_line"); action_run("find_in_file"); core.inbox_drain()
	testing.expect(t, state.focus_widget == "" && hidden_ed.bar == .None, "no hidden project editor bar")

	// Instructions non-truncation, skills refresh/toggle cycle, adoption restore confirm
	env := bt_atlas_env(t)
	inst_dir := fmt.tprintf("%s/instructions", env.notes)
	sk_dir := fmt.tprintf("%s/skills/demo-sk", env.notes)
	_ = os.make_directory_all(inst_dir); _ = os.make_directory_all(sk_dir)
	_ = core.run_command(core.Set_Home{open = true}, {kind = .UI})

	agents_md := fmt.tprintf("%s/AGENTS.md", inst_dir)
	orig := "# External Global Instructions\nKeep tests green.\n"
	_ = os.write_entire_file(agents_md, transmute([]u8)orig)
	atlas_page.instructions.global.exists, atlas_page.instructions.global.path = false, ""
	atlas_inst_edit_target("global", "", "AGENTS.md", false)
	core.inbox_drain()
	gb, rerr := os.read_entire_file(agents_md, context.temp_allocator)
	_, is_ed := core.active_tab().kind.(core.Editor_Tab)
	testing.expect(t, rerr == nil && string(gb) == orig && is_ed, "external AGENTS.md opened without truncation")

	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", sk_dir), transmute([]u8)string("---\nname: demo-sk\ndescription: Demo\nversion: 1\ncreated_by: user\nstatus: active\nscope_models: qwen\n---\nBody\n"))
	atlas_skills_refresh()
	if testing.expect(t, len(atlas_page.skills) == 1 && atlas_page.skills[0].name == "demo-sk" && !atlas_page.skills[0].scope_invalid, "skill parsed") {
		testing.expect_value(t, strings.join(atlas_page.skills[0].scope_models, ", ", context.temp_allocator), "qwen")
		for step in ([]struct{ btn: int, want: string }{{1, "pi"}, {2, "pi, claude"}, {0, ""}}) {
			atlas_skill_toggle_harness(atlas_page.skills[0], step.btn)
			testing.expect_value(t, strings.join(atlas_page.skills[0].scope_harnesses, ", ", context.temp_allocator), step.want)
		}
	}

	aa := atlas_res_reset_arena(.Adoptions)
	adopts := make([dynamic]core.Atlas_Wire_Adoption, 0, 1, aa)
	append(&adopts, core.Atlas_Wire_Adoption{id = strings.clone("adopt-1", aa), kind = strings.clone("instruction", aa), harness = strings.clone("pi", aa), account = strings.clone("default", aa), source_path = strings.clone("/tmp/fake/AGENTS.md", aa), dest_path = strings.clone(agents_md, aa), archived = true})
	atlas_page.adoptions = adopts[:]
	atlas_page_click({what = .Adoption_Restore_Remove, idx = 0})
	ar, ar_ok := atlas_page.drawer.(Atlas_Drawer_Adopt_Restore)
	testing.expect(t, ar_ok && ar.remove_deckhand_copy && !ar.force_overwrite && os.exists(agents_md), "inline confirm before delete")
	atlas_page_click({what = .Adoption_Restore_Cancel})
	_, ar_still := atlas_page.drawer.(Atlas_Drawer_Adopt_Restore)
	testing.expect(t, !ar_still, "cancel closes confirm")
}

// 8. Rename project field (tree indent + editing/Enter/Escape keys) and wrapped multi-line
//    job-sheet Prompt IME caret tracking (mid-line, marked composition, end-of-wrapped-text).
@(test)
rename_field_and_job_sheet_ime :: proc(t: ^testing.T) {
	context.allocator = bt_reset(t)
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return
	defer {
		state.focus_widget = ""
		clear(&state.projects)
		clear(&state.sidebar.expanded)
		tf_set(&rename_field, "")
		job_sheet.open, job_sheet.focus, job_sheet.n_steps = false, .Name, 0
		tf_set(&job_sheet.fields[sheet_step_field(0)], "")
		delete(ime.marked)
		ime.marked, ime.caret = "", 0
	}

	// Nested rename field keeps tree indent
	append(&state.projects, core.Project{id = 101, group = .Projects, cwd = "/pd-test/parent", label = "parent"}, core.Project{id = 102, group = .Projects, cwd = "/pd-test/parent/child", label = "child", parent = 101})
	append(&state.sidebar.expanded, "/pd-test/parent")
	field_x := proc(id: u64) -> (f32, bool) {
		state.selected_project, state.focus_widget = id, "rename_project"
		_ = ui_layout(1400, 860)
		d := clay.GetElementData(clay.ID("rename_text"))
		return d.boundingBox.x, d.found
	}
	top, ok1 := field_x(101)
	nested, ok2 := field_x(102)
	testing.expect(t, ok1 && ok2 && abs(nested - top - px(TREE_INDENT)) < 0.5, "nested rename indent")

	// Rename field keys: initial selection, backspace, copy, Enter, Escape cancels, Cmd-A replaces
	key :: proc(code: sapp.Keycode, mods: u32 = 0) { e := sapp.Event{type = .KEY_DOWN, key_code = code, modifiers = mods}; widget_event(&e) }
	type_str :: proc(s: string) { for r in s { e := sapp.Event{type = .CHAR, char_code = u32(r)}; widget_event(&e) } }
	open_rn :: proc() {
		state.selected_project = 101
		core.run_command(core.Set_Focus{widget = "rename_project"}, {kind = .UI})
		tf_set(&rename_field, core.project_name(core.find_project(101)^))
	}
	open_rn()
	testing.expect_value(t, tf_selected_text(&rename_field), "parent")
	type_str("Renamed 1"); key(.BACKSPACE); type_str("x"); key(.LEFT); key(.LEFT, sapp.MODIFIER_SHIFT); key(.C, sapp.MODIFIER_SUPER); key(.ENTER)
	core.inbox_drain()
	testing.expect(t, core.find_project(101).name == "Renamed x" && state.focus_widget == "", "Enter commits rename")
	open_rn(); key(.A, sapp.MODIFIER_SUPER); type_str("Other"); key(.ESCAPE); core.inbox_drain()
	testing.expect(t, core.find_project(101).name == "Renamed x" && state.focus_widget == "", "Escape keeps name")
	open_rn(); key(.A, sapp.MODIFIER_SUPER); type_str("Pasted name"); key(.ENTER); core.inbox_drain()
	testing.expect_value(t, core.find_project(101).name, "Pasted name")

	// Job sheet wrapped Prompt IME anchor: line 3, composing marked text, and end of wrapped text
	job_sheet.open, job_sheet.focus, job_sheet.n_steps, job_sheet.step_kind[0] = true, sheet_step_field(0), 1, .Prompt
	state.focus_widget = "job_sheet"
	tf := &job_sheet.fields[sheet_step_field(0)]
	tf.multiline = true
	head := "first line\nsecond line\nthird: "
	tf_set(tf, strings.concatenate({head, "the caret is here\n", strings.repeat("word ", 80, context.temp_allocator), "end"}, context.temp_allocator))
	tf.cursor, tf.anchor = len(head), len(head)
	lh := text_line_height(.UI)
	cmds := ui_layout(1400, 860)
	d := clay.GetElementData(clay.ID("jstext"))
	if !testing.expect(t, d.found && d.boundingBox.height > 5 * lh, "wrapped Prompt laid out") do return
	b := d.boundingBox
	r, ok := job_sheet_caret_rect(cmds)
	testing.expect(t, ok && abs(r.y - (b.y + 2 * lh)) < 1 && abs(r.x - (b.x + text_width("third: ", .UI))) < 1, "caret on line 3")
	ime.marked, ime.caret = strings.clone("´e"), len("´")
	r2, js_ok2 := job_sheet_caret_rect(ui_layout(1400, 860))
	testing.expect(t, js_ok2 && abs(r2.x - (b.x + text_width("third: ´", .UI))) < 1, "composing caret")
	tf.cursor, tf.anchor = len(tf.buf), len(tf.buf)
	delete(ime.marked); ime.marked, ime.caret = "", 0
	r3, js_ok3 := job_sheet_caret_rect(ui_layout(1400, 860))
	testing.expect(t, js_ok3 && r3.y > b.y + 4 * lh - 1 && r3.y < b.y + b.height, "caret at wrapped end")
}

// 9. Right-column panels: head-only panel has no dropdown arrow or toggle hit; panel with rows folds;
//    scrolled long list clamps cleanly on session switch and on live row shrinkage without redraw loop.
@(test)
panels_header_fold_and_scroll_clamp :: proc(t: ^testing.T) {
	context.allocator = bt_reset(t)
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return
	defer {
		state.current_session = 0
		clear(&state.open_sessions)
		clear(&state.layout.collapsed)
		if clay.GetCurrentContext() != nil {
			if sc := clay.GetScrollContainerData(clay.ID("panels")); sc.found && sc.scrollPosition != nil do sc.scrollPosition^ = {}
		}
	}

	mk_sess :: proc(pi_id: string, long_rows: int) -> core.Open_Session {
		s := core.Open_Session{id = core.new_id(), pi_session_id = pi_id, cwd = "/pd-test"}
		pi := core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi"}
		if long_rows == 0 {
			todos := core.Panel{id = strings.clone("todos"), title = strings.clone("Todos")}
			append(&todos.rows, core.Panel_Row{text = strings.clone("Todos 3/3"), head = true}, core.Panel_Row{text = ""})
			shells := core.Panel{id = strings.clone("shells"), title = strings.clone("Shells")}
			append(&shells.rows, core.Panel_Row{text = strings.clone("Shells 1"), head = true}, core.Panel_Row{text = strings.clone("● npm test")})
			append(&pi.panels, todos, shells)
		} else {
			p := core.Panel{id = strings.clone("subagents"), title = strings.clone("Subagents")}
			append(&p.rows, core.Panel_Row{text = strings.clone("Subagents"), head = true})
			for i in 0 ..< long_rows do append(&p.rows, core.Panel_Row{text = fmt.aprintf("● agent %d", i)})
			append(&pi.panels, p)
		}
		append(&s.tabs, pi)
		s.active_tab = pi.id
		return s
	}
	append(&state.open_sessions, mk_sess("pi-fold", 0), mk_sess("pi-long", 120), mk_sess("pi-short", 3))
	s_fold, s_long, s_short := state.open_sessions[0].id, state.open_sessions[1].id, state.open_sessions[2].id
	state.current_session = s_fold
	state.layout.right_open = true

	drawn :: proc(cmds: clay.ClayArray(clay.RenderCommand), text: string) -> (n: int) {
		for i in 0 ..< cmds.length {
			c := &cmds.internalArray[i]
			if c.commandType == .Text && string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length]) == text do n += 1
		}
		return
	}
	for folded in ([]bool{false, true}) {
		clear(&state.layout.collapsed)
		if folded do append(&state.layout.collapsed, "todos", "shells")
		cmds := ui_layout(1400, 860)
		testing.expect(t, drawn(cmds, "Todos 3/3") == 1 && drawn(cmds, "▾") + drawn(cmds, "▸") == 1 && drawn(cmds, "● npm test") == (folded ? 0 : 1), "fold visibility")
	}
	clear(&state.layout.collapsed)
	_ = ui_layout(1400, 860)
	h0, f0 := hit_at("panelhead", 0)
	h1, f1 := hit_at("panelhead", 1)
	testing.expect(t, f0 && h0 == nil && f1 && h1 == Hit(Hit_Panel_Head("shells")), "head-only nil hit, shells folds")

	// Scroll clamp on session switch & live row shrinkage
	in_view :: proc() -> bool {
		col, head := clay.GetElementData(clay.ID("panels")), clay.GetElementData(clay.ID("panelhead", 0))
		return col.found && head.found && head.boundingBox.y >= col.boundingBox.y - 0.5
	}
	scroll_down :: proc() {
		for _ in 0 ..< 20 {
			_ = ui_layout(1400, 860)
			b := clay.GetElementData(clay.ID("panels")).boundingBox
			clay.SetPointerState({b.x + b.width / 2, b.y + b.height / 2}, false)
			clay.UpdateScrollContainers(false, {0, -40}, 1.0 / 60)
		}
		_ = ui_layout(1400, 860)
	}
	state.current_session = s_long
	scroll_down()
	testing.expect(t, !in_view(), "long scrolled down")
	state.current_session = s_short
	_ = ui_layout(1400, 860)
	testing.expect(t, in_view(), "short session in view on first frame")

	state.current_session = s_long
	scroll_down()
	testing.expect(t, !in_view(), "long scrolled down again")
	resize(&state.open_sessions[1].tabs[0].panels[0].rows, 4)
	_ = ui_layout(1400, 860)
	app.redraw = false
	testing.expect(t, ui_wants_frame(), "clamp requests 1 frame")
	_ = ui_layout(1400, 860)
	testing.expect(t, in_view(), "trimmed list back in view")
	d := clay.GetScrollContainerData(clay.ID("panels"))
	end := -max(d.contentDimensions.height - d.scrollContainerDimensions.height, 0)
	testing.expect(t, d.found && d.scrollPosition.y >= end, "offset clamped within content")
}
