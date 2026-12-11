package main

// Buttons (ui_toolbar.odin): every action that has a button names a real
// action, has exactly one control, and that control is reachable in a real
// layout (Clay, with the system fonts) at its centre; its tooltip is the
// action's label and shortcut from the table. Same rules as core_test.odin
// (one thread, harmless processes).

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
bt_reset :: proc() -> runtime.Allocator {
	context.allocator = runtime.heap_allocator()
	for _, t in core.terms {
		core.term_free(t)
		free(t)
	}
	clear(&core.terms)
	core.inbox_drain()
	state^ = core.State {
		layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true, right_open = true},
	}
	menu = {}
	core.platform = {quit = proc() {}}
	win_os = {set_clipboard = proc(s: string) {}}
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	return runtime.heap_allocator()
}

// Fonts and Clay once, at 1x, without a window (layout only, no drawing).
@(private = "file")
bt_ui :: proc() -> bool {
	@(static) ready: bool
	if ready do return true
	app.dpi = 1
	font.size = ATLAS_MIN
	font.pixels = make([]u8, ATLAS_MIN * ATLAS_MIN * 4)
	if !fonts_apply(theme_font_config(theme()), 1) do return false
	ui_init()
	ready = true
	return true
}

// Lays out a window, then reports what a click at element `name`'s centre hits.
@(private = "file")
hit_at :: proc(name: string, index: u32 = 0) -> (Hit, bool) {
	_ = ui_layout(1400, 860)
	d := clay.GetElementData(clay.ID(name, index))
	if !d.found do return nil, false
	b := d.boundingBox
	clay.SetPointerState({b.x + b.width / 2, b.y + b.height / 2}, false)
	return ui_hit(), true
}

// What set_hover records, without the window's pointer shape (no window here).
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
	testing.expectf(t, label == a.label && keys == a.keys, "tooltip of %v: %q %q, want %q %q", h, label, keys, a.label, a.keys, loc = loc)
}

// Quick settings' rows keep their element ids ("pop" N): scenes hover and click them by number
// (reload, claude-runtime, login-path, buttons, font). A row is retired in place, never removed:
// #133 removed Chats_Readonly, and every row after it moved down one.
@(test)
pop_item_ids_stay_put :: proc(t: ^testing.T) {
	testing.expect_value(t, int(Pop_Item.Appearance_Dark), 2)
	testing.expect_value(t, int(Pop_Item.Look_Ghostty), 5)
	testing.expect_value(t, int(Pop_Item.Rescan), 17)
	testing.expect_value(t, int(Pop_Item.Text_Small), 20)
	testing.expect_value(t, int(Pop_Item.Text_Large), 23)
	testing.expect_value(t, int(Pop_Item.Reload_Pi), 25)
	testing.expect_value(t, int(Pop_Item.Refresh_Env), 28)
	testing.expect_value(t, int(Pop_Item.Restart_Claude), 29)
	testing.expect_value(t, int(Pop_Item.Dim_Panes), 43)
}

@(test)
buttons_name_actions_once :: proc(t: ^testing.T) {
	seen := make(map[string]string, context.temp_allocator) // action -> control
	for b in Button {
		info := BUTTONS[b]
		if info.action == "" do continue
		testing.expectf(t, action_by_id(info.action) != nil, "button %v: no action %q", b, info.action)
		if b != .Fleet do expect_tip(t, Hit_Button(b), info.action) // the pill's says its counts in words (fleet_tip)
		// the empty states repeat a toolbar action on purpose (a bigger target)
		if b == .Empty_New_Chat || b == .Empty_Close || b == .Empty_Next do continue
		testing.expectf(t, info.action not_in seen, "action %q has two toolbar buttons (%s, %v)", info.action, seen[info.action], b)
		seen[info.action] = fmt.tprint(b)
	}
	for it in Pop_Item {
		if it == .Bell_OS || it == .Chats_Readonly do continue // retired: not drawn
		id := POP_ACTIONS[it]
		testing.expectf(t, action_by_id(id) != nil, "popover row %v: no action %q", it, id)
		testing.expectf(t, id not_in seen, "action %q has a toolbar button and a popover row", id)
		seen[id] = fmt.tprint(it)
	}
	// element ids are unique
	names := make(map[string]bool, context.temp_allocator)
	for b in Button {
		testing.expectf(t, BUTTONS[b].element not_in names, "element %q twice", BUTTONS[b].element)
		names[BUTTONS[b].element] = true
	}
	// every shortcut in the sheet comes from the table (or the short extra list)
	for r in shortcut_rows() do testing.expect(t, r.label != "" && (r.keys != "") != r.head)
	testing.expect(t, len(shortcut_rows()) >= 10)
	testing.expect_value(t, NEW_MENU_TIP != "", true)
}

@(test)
buttons_reachable_in_layout :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	if !testing.expect(t, bt_ui(), "fonts") do return
	dir := fmt.tprintf("%s/pd-bt-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	os.make_directory_all(dir)
	// Chats (New chat, ⌘N) needs a data dir; an empty pi store under a temp HOME
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator), context.temp_allocator)
	os.set_env("HOME", fmt.tprintf("%s/home", dir))
	defer os.set_env("HOME", old_home)
	old_root := core.home_root
	core.home_root = fmt.tprintf("%s/data", dir)
	defer core.home_root = old_root
	core.rescan_now()
	r := core.run_command(core.Add_Project{cwd = dir}, {kind = .UI})
	testing.expect(t, r.ok, r.error)

	// no session open: the toolbar, minus the tab strip's; the empty state's New chat and Add project…
	for b in ([]Button{.Toggle_Left, .New_Chat, .Search, .Settings, .Toggle_Right, .Empty_New_Chat, .Empty_Add_Project}) {
		h, found := hit_at(BUTTONS[b].element)
		testing.expectf(t, found, "%v: not laid out", b)
		testing.expectf(t, h == Hit(Hit_Button(b)), "%v: a click at its centre hits %v", b, h)
	}
	// a session open: the tab strip's buttons, every tab's close button
	core.run_command(core.New_Chat{project_id = state.selected_project}, {kind = .UI})
	core.run_command(core.New_Shell_Tab{session = core.cur().id}, {kind = .UI})
	for b in ([]Button{.Toggle_Left, .New_Chat, .Search, .New_Tab, .New_Menu, .Restart_Session, .Settings, .Toggle_Right}) {
		h, found := hit_at(BUTTONS[b].element)
		testing.expectf(t, found, "%v: not laid out", b)
		testing.expectf(t, h == Hit(Hit_Button(b)), "%v: a click at its centre hits %v", b, h)
	}
	_, empty := hit_at(BUTTONS[.Empty_New_Chat].element)
	testing.expect(t, !empty, "the empty state is gone while a tab shows")
	cs := core.cur()
	for tab, i in cs.tabs {
		h, found := hit_at("tabclose", u32(i))
		testing.expectf(t, found && h == Hit(Hit_Close_Tab(tab.id)), "tab %d: close hits %v", i, h)
	}
	expect_tip(t, Hit_Close_Tab(cs.tabs[0].id), "close_session") // the pi tab's closes the session
	expect_tip(t, Hit_Close_Tab(cs.tabs[1].id), "close_tab")
	expect_tip(t, Hit_Home{}, "toggle_agent") // the agent's button, far right
	ha, founda := hit_at("homebutton")
	testing.expectf(t, founda && ha == Hit(Hit_Home{}), "the agent's button: hits %v", ha)

	// the left column hidden: its two buttons move to the top bar
	core.run_command(core.Set_Layout{left_open = false}, {kind = .UI})
	for b in ([]Button{.Toggle_Left, .New_Chat}) {
		h, found := hit_at(BUTTONS[b].element)
		testing.expectf(t, found && h == Hit(Hit_Button(b)), "%v (left hidden): hits %v", b, h)
	}
	core.run_command(core.Set_Layout{left_open = true}, {kind = .UI})

	// Quick settings: every row and choice; the looks' tooltips
	r = core.run_command(core.Set_Folder{kind = .Chats, path = dir}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	core.run_command(core.Set_Focus{"settings"}, {kind = .UI})
	_ = ui_layout(1400, 860) // the popover anchors to the button's last box
	for it in POP_ORDER {
		// Reload all pi tabs, Restart all Claude tabs: only while such a tab runs (pop_item_shown);
		// tests/scripts/claude-runtime.txt clicks the Claude one
		if !pop_item_shown(it) do continue
		popover.selected = int(it) // in view, should the list scroll (pop_scroll_to)
		h, found := hit_at("pop", u32(it))
		testing.expectf(t, found && h == Hit(Hit_Pop(it)), "popover %v: hits %v", it, h)
		if it >= .Look_Graphite && it <= .Look_Ghostty do expect_tip(t, h, POP_ACTIONS[it])
	}
	// nothing under it is hit
	h, _ := hit_at(BUTTONS[.Search].element)
	testing.expect(t, h == nil, "the popover covers the rest")
	core.run_command(core.Set_Focus{""}, {kind = .UI})

	// the shortcuts sheet: its close button
	core.run_command(core.Set_Focus{"shortcuts"}, {kind = .UI})
	h2, found2 := hit_at("sheet_close")
	testing.expect(t, found2 && h2 == Hit(Hit_Sheet_Close{}))
	core.run_command(core.Set_Focus{""}, {kind = .UI})

	// a project row's "…" (laid out while the row is hovered)
	if p := core.find_project(state.selected_project); p != nil {
		hover(Hit_Project(p.id))
		_ = ui_layout(1400, 860) // fades start at their target: shown at once
		h3, found3 := hit_at("projmore", 0)
		testing.expectf(t, found3 && h3 == Hit(Hit_More_Project(p.id)), "project row …: hits %v", h3)
		hover(nil)
	}
	core.run_command(core.Close_Session{session = core.cur().id}, {kind = .UI})
	for p in state.pending_confirmations do core.run_command(core.Cancel_Confirmation{token = p.token}, {kind = .UI})
}

@(test)
buttons_run_their_actions :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	ui := core.Caller{kind = .UI}
	// what a click runs goes through the inbox as the user
	button_click(.Toggle_Left)
	core.inbox_drain()
	testing.expect_value(t, state.layout.left_open, false)
	button_click(.Toggle_Right)
	core.inbox_drain()
	testing.expect_value(t, state.layout.right_open, false)
	button_click(.Search)
	core.inbox_drain()
	testing.expect_value(t, state.focus_widget, "palette")
	button_click(.Settings)
	core.inbox_drain()
	testing.expect_value(t, state.focus_widget, "settings")
	button_click(.Settings) // again: closes
	core.inbox_drain()
	testing.expect_value(t, state.focus_widget, "")
	pop_run(.Appearance_Dark)
	pop_run(.Look_Warm)
	pop_run(.Reduce_Motion)
	core.inbox_drain()
	testing.expect_value(t, state.settings.appearance, core.Appearance.Dark)
	testing.expect_value(t, state.settings.theme, core.Theme_Id.Warm)
	testing.expect_value(t, state.settings.reduce_motion, true)
	core.run_command(core.Set_Focus{"settings"}, ui)
	pop_run(.Shortcuts) // the sheet replaces the popover
	core.inbox_drain()
	testing.expect_value(t, state.focus_widget, "shortcuts")
	// tooltips wait TIP_DELAY, then show once; a click hides them
	hover(Hit_Button(.New_Chat))
	testing.expect(t, !tip_due(), "not yet")
	tip.since = time.tick_add(time.tick_now(), -TIP_DELAY)
	testing.expect(t, tip_due(), "due")
	testing.expect(t, !tip_due(), "only once: no redraw loop")
	tip_dismiss()
	testing.expect(t, !tip.shown)
	hover(nil)
	core.run_command(core.Set_Focus{""}, ui)
}

// Review fix 1: the pi tab's × and ⌘W close a whole session, so they always
// ask (the confirmation bar), even while pi is idle and no shell runs.
@(test)
pi_tab_close_always_asks :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	dir := fmt.tprintf("%s/pd-bt-close-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	os.make_directory_all(dir)
	ui := core.Caller{kind = .UI}
	core.run_command(core.Add_Project{cwd = dir}, ui)
	core.run_command(core.New_Chat{project_id = state.selected_project}, ui)
	cs := core.cur()
	if !testing.expect(t, cs != nil) do return
	cs.tabs[0].agent = .Idle // pi idle: closing would not need a confirmation by itself
	id := cs.id
	close_tab_click(cs.tabs[0].id)
	core.inbox_drain()
	testing.expect_value(t, len(state.pending_confirmations), 1)
	testing.expect(t, core.find_session(id) != nil, "still open until the user confirms")
	// confirming (the bar's Confirm resends with the token) closes it
	if len(state.pending_confirmations) == 1 {
		confirm_pending(state.pending_confirmations[0].token)
		core.inbox_drain()
	}
	testing.expect(t, core.find_session(id) == nil, "closed after the confirmation")
	testing.expect_value(t, len(state.pending_confirmations), 0)
}

// Review fix 2: only the user opens the palette, the settings popover and the
// shortcuts sheet (they take the user's keys).
@(test)
overlays_are_the_users :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	for kind in ([]core.Caller_Kind{.Control, .Script, .Panel}) {
		for w in ([]string{"settings", "shortcuts", "palette"}) {
			r := core.run_command(core.Set_Focus{w}, {kind = kind})
			testing.expectf(t, !r.ok, "%v opened %s", kind, w)
			testing.expect_value(t, state.focus_widget, "")
		}
	}
	r := core.run_command(core.Set_Focus{"settings"}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	core.run_command(core.Set_Focus{""}, {kind = .Control}) // closing is fine for anyone
	testing.expect_value(t, state.focus_widget, "")
}

// Review fix 3: hiding the left column mid-drag must not save its width as 0
// (clamped to the minimum).
@(test)
hide_left_during_drag_keeps_width :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	state.layout.left_width = 333
	divider = {active = true, which = 0, x0 = 0, w0 = 333, value = 360}
	core.run_command(core.Set_Layout{left_open = false}, {kind = .UI})
	divider_release()
	core.inbox_drain()
	testing.expect_value(t, state.layout.left_width, 333)
	testing.expect(t, !divider.active)
}

// Unified Atlas session: Set_Home opens Atlas as the active session with its 7 pinned tabs
// in the main top tab bar (no close buttons), Chat renders in the standard terminal pane,
// switching to Inbox renders the Inbox view in the centre pane, and Set_Home{open=false} leaves Atlas.
@(test)
drawer_edge_resizes_not_terminal :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	if !testing.expect(t, bt_ui(), "fonts") do return
	core.home_root = fmt.aprintf("%s/pd-atlas-page-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(core.home_root)
	defer {
		state.home_open = false
		state.settings.reduce_motion = true
		_ = ui_layout(1600, 900)
		for _, x in core.terms do core.reader_stop_and_close(x)
		core.home_root = ""
		divider = {}
	}
	r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, core.agent_term() != nil, "Atlas's terminal")
	testing.expect(t, atlas_session_active(), "Atlas session is active")
	_ = ui_layout(1600, 900)
	tabs := clay.GetElementData(clay.ID("tabs"))
	term := clay.GetElementData(clay.ID("terminal"))
	testing.expect(t, tabs.found && term.found, "Unified Atlas lays out top tab bar and terminal pane")
	testing.expect(t, !clay.GetElementData(clay.ID("atlas_page")).found, "legacy atlas_page overlay retired")
	testing.expect(t, !clay.GetElementData(clay.ID("atlas_head")).found, "legacy atlas_head retired")
	testing.expect(t, !clay.GetElementData(clay.ID("tabclose", 0)).found, "pinned Atlas Chat tab has no close button")
	_, _, tw, th, tok := ui_terminal_rect()
	testing.expect(t, tok && tw > 100 && th > 100, "Atlas Chat terminal has a valid bounding rect")
	// Switching to Inbox tab renders the Atlas_View_Tab inside the centre pane (no terminal element)
	atlas_page_open(.Inbox)
	core.inbox_drain()
	atlas_page_sync()
	_ = ui_layout(1600, 900)
	testing.expect(t, clay.GetElementData(atlas_scroll_id(.Inbox)).found, "Inbox view laid out in pane")
	testing.expect(t, !clay.GetElementData(clay.ID("terminal")).found, "terminal element hidden on Inbox view")
	atlas_page_open(.Chat)
	core.inbox_drain()
	// Closing Atlas returns to no-session (no prior session)
	r = core.run_command(core.Set_Home{open = false}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	_ = ui_layout(1600, 900)
	testing.expect(t, !atlas_session_active(), "Atlas session is no longer active")
}

// Regression test for P1/P2 review fixes:
// - Opening Atlas via Open_Inbox activates the Inbox pinned tab so Chat terminal never captures keys.
// - Switching to Chat via atlas_page_open(.Chat) focuses Atlas's Chat terminal (key_tab() == home_tab()).
// - Clicking Resume_Learning / Resume_Mods explicitly sets paused=false instead of toggling.
@(test)
atlas_inbox_clears_agent_focus_and_sync_recovers_chat :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	if !testing.expect(t, bt_ui(), "fonts") do return
	core.home_root = fmt.aprintf("%s/pd-atlas-focus-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(core.home_root)
	defer {
		state.home_open = false
		atlas_page.tab = .Chat
		state.settings.learning_paused = false
		state.settings.mods_paused = false
		for _, x in core.terms do core.reader_stop_and_close(x)
		core.home_root = ""
	}

	// Open directly to Inbox: active tab is Inbox, NOT Chat, so Chat terminal does not receive key_tab().
	atlas_page_click({what = .Open_Inbox})
	core.inbox_drain()
	atlas_page_sync()
	testing.expect(t, atlas_session_active(), "Atlas session opened")
	av, is_av := atlas_active_view()
	testing.expect(t, is_av && av == .Inbox, "Inbox tab is active")
	testing.expect(t, core.home_tab() != nil, "home tab exists")
	testing.expect(t, core.key_tab() != core.home_tab(), "Chat terminal must not receive key_tab() on Inbox")

	// Switching back to Chat focuses Atlas's Chat terminal.
	atlas_page_open(.Chat)
	core.inbox_drain()
	atlas_page_sync()
	testing.expect_value(t, atlas_page.tab, Atlas_Tab.Chat)
	testing.expect(t, core.key_tab() == core.home_tab(), "Chat tab focuses Atlas terminal")

	// Resume_Learning / Resume_Mods explicitly unpause even when already unpaused (never toggle to paused).
	state.settings.learning_paused = false
	state.settings.mods_paused = false
	atlas_page_click({what = .Resume_Learning})
	atlas_page_click({what = .Resume_Mods})
	testing.expect(t, !state.settings.learning_paused, "Resume_Learning must not pause when already unpaused")
	testing.expect(t, !state.settings.mods_paused, "Resume_Mods must not pause when already unpaused")
}

@(test)
atlas_restart_button_restarts_process_not_reload :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	if !testing.expect(t, bt_ui(), "fonts") do return
	old_cmd := os.get_env("DECKHAND_CMD", context.temp_allocator)
	os.set_env("DECKHAND_CMD", "sleep 30")
	core.home_root = fmt.aprintf("%s/pd-atlas-restart-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(core.home_root)
	defer {
		if old_cmd != "" do os.set_env("DECKHAND_CMD", old_cmd)
		else do os.unset_env("DECKHAND_CMD")
		state.home_open = false
		atlas_page.tab = .Chat
		core.dead_tab_reset()
		for _, x in core.terms do core.reader_stop_and_close(x)
		core.home_root = ""
	}

	r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
	if !testing.expect(t, r.ok, r.error) do return
	hs := core.home_session()
	ht := core.home_tab()
	if !testing.expect(t, hs != nil && ht != nil && ht.status == .Running, "Atlas started") do return
	tm1 := core.term_of(ht.id)
	if !testing.expect(t, tm1 != nil && tm1.pty.pid > 0, "Atlas has a running pid") do return
	pid1 := tm1.pty.pid

	// When Atlas is working (e.g. stuck on a tool), Restart asks to confirm Restart_Session
	// instead of silently writing "/reload\r" to the wedged terminal.
	ht.agent = .Working
	action_run("restart_session")
	core.inbox_drain()
	if !testing.expect_value(t, len(state.pending_confirmations), 1) do return
	pc := state.pending_confirmations[0]
	rs, is_rs := pc.command.(core.Restart_Session)
	testing.expect(t, is_rs && rs.session == hs.id && rs.tab_id == ht.id, "pending confirmation is Restart_Session for Atlas")

	// Confirming stops the old process and spawns a fresh PID.
	cr := core.run_command(core.Restart_Session{session = hs.id, confirm = pc.token}, {kind = .UI})
	if !testing.expect(t, cr.ok, cr.error) do return
	deadline := time.tick_add(time.tick_now(), 4 * time.Second)
	for time.tick_diff(time.tick_now(), deadline) > 0 {
		core.pump_all()
		core.pty_reap()
		core.dead_tab_tick()
		if ht.status == .Running && !core.restart_waiting(ht.id) do break
		time.sleep(15 * time.Millisecond)
	}
	tm2 := core.term_of(ht.id)
	if !testing.expect(t, ht.status == .Running && tm2 != nil && tm2.pty.pid > 0 && tm2.pty.pid != pid1, "Atlas respawned with a fresh PID after confirm") do return
	pid2 := tm2.pty.pid

	// When Atlas is idle, Restart immediately stops and respawns a fresh PID without confirmation.
	ht.agent = .Idle
	action_run("restart_session")
	core.inbox_drain()
	testing.expect_value(t, len(state.pending_confirmations), 0)
	deadline = time.tick_add(time.tick_now(), 4 * time.Second)
	for time.tick_diff(time.tick_now(), deadline) > 0 {
		core.pump_all()
		core.pty_reap()
		core.dead_tab_tick()
		if ht.status == .Running && !core.restart_waiting(ht.id) do break
		time.sleep(15 * time.Millisecond)
	}
	tm3 := core.term_of(ht.id)
	testing.expect(t, ht.status == .Running && tm3 != nil && tm3.pty.pid > 0 && tm3.pty.pid != pid2, "Atlas respawned immediately when idle")

	// Stale reload.note == "restarting" alone must NOT wedge atlas_restarting() or disable Restart/Start.
	ht.reload.note = strings.clone("restarting")
	testing.expect(t, !atlas_restarting(), "stale reload.note alone does not report restarting")
	ht.reload.note = ""

	// While a restart is waiting for the old PID to exit, Start_Home refuses instead of spawning a duplicate process.
	append(&core.restart_waits, core.Restart_Wait{tab = ht.id, pid = tm3.pty.pid, since = time.tick_now()})
	testing.expect(t, atlas_restarting(), "restart_waiting reports restarting")
	sr := core.run_command(core.Start_Home{}, {kind = .UI})
	testing.expect(t, !sr.ok && strings.contains(sr.error, "restarting"), sr.error)
	core.dead_tab_reset()
}

// Unified Atlas tabs: opening MEMORY.md from Atlas opens a real closable Editor_Tab
// right inside Atlas's top tab bar without leaving Atlas, and closing it keeps Atlas active.
@(test)
atlas_file_tab_opens_inside_atlas_without_closing :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	if !testing.expect(t, bt_ui(), "fonts") do return
	dir := fmt.aprintf("%s/pd-atlas-ftab-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(dir)
	old_home := core.home_root
	old_notes := state.settings.home_dir
	core.home_root = dir
	state.settings.home_dir = dir
	mem_path := fmt.aprintf("%s/MEMORY.md", dir)
	_ = os.write_entire_file(mem_path, transmute([]u8)string("# Memory\n- test note\n"))
	defer {
		for _, ed in editors do if ed != nil do editor_free(ed)
		clear(&editors)
		for _, x in core.terms do core.reader_stop_and_close(x)
		state.home_open = false
		atlas_page.tab = .Chat
		atlas_page.overview.paths.memory_md = ""
		core.home_root = old_home
		state.settings.home_dir = old_notes
		os.remove_all(dir)
	}

	old_win := core.window
	core.window = window_hooks_app()
	defer core.window = old_win
	r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	atlas_page_open(.Memory)
	core.inbox_drain()
	atlas_page_sync()
	atlas_page.res[.Overview].loaded = true
	atlas_page.overview.paths.memory_md = mem_path

	atlas_page_click({what = .Quick_File, idx = 1})
	core.inbox_drain()
	testing.expect(t, atlas_session_active(), "opening MEMORY.md must NOT leave Atlas")
	ed := active_editor()
	testing.expect(t, ed != nil, "real Editor_Tab opened inside Atlas")
	if ed == nil do return
	ftab_id := ed.tab_id

	_ = ui_layout(1600, 900)
	testing.expect(t, clay.GetElementData(clay.ID("tab_pin_div")).found, "vertical divider separates pinned Atlas views from dynamic Editor_Tab")
	testing.expect(t, clay.GetElementData(clay.ID("ed_tools")).found, "standard editor toolbar laid out in Atlas")

	// Closing the clean file tab keeps Atlas active and returns to a pinned tab.
	ui_do(core.Close_Tab{tab_id = ftab_id})
	core.inbox_drain()
	testing.expect(t, atlas_session_active(), "closing file tab keeps Atlas active")
	testing.expect(t, active_editor() == nil, "no active editor after close")

	// Dirty-close & unsaved-on-quit protection:
	atlas_page_click({what = .Quick_File, idx = 1})
	core.inbox_drain()
	ed = active_editor()
	testing.expect(t, ed != nil, "reopened MEMORY.md")
	if ed == nil do return
	ed_insert(ed, "\n- unsaved edit", .Typing)
	testing.expect(t, editor_dirty(ed), "Atlas Editor_Tab buffer is dirty")
	testing.expect(t, editors_unsaved() >= 1, "editors_unsaved includes dirty Atlas Editor_Tab")
	unsaved := tab_views_unsaved_paths()
	found_unsaved := false
	for up in unsaved do if up == ed.path do found_unsaved = true
	testing.expect(t, found_unsaved, "tab_views_unsaved_paths includes dirty Atlas Editor_Tab")
}

// Self-Improving Harness v2.1: Inbox keyboard triage (↑/↓/j/k, Enter, A Turn on, X Dismiss,
// D Don't ask again), CHAR/KEY_DOWN leak prevention (P1-1), key_repeat guard, and real scope
// filtering for atlas_applied_to_tab (P1-6).
@(test)
atlas_inbox_keyboard_triage_and_applied_to_tab :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	if !testing.expect(t, bt_ui(), "fonts") do return
	dir := fmt.aprintf("%s/pd-atlas-inb-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	notes_root := fmt.aprintf("%s/notes", dir)
	_ = os.make_directory_all(notes_root)
	old_home := core.home_root
	old_notes := state.settings.home_dir
	core.home_root = dir
	state.settings.home_dir = notes_root
	defer {
		for _, x in core.terms do core.reader_stop_and_close(x)
		settings_page_off()
		atlas_clear_tab_scope_filter()
		state.home_open = false
		atlas_page.tab = .Chat
		atlas_page.inbox_selected = 0
		atlas_page.inbox_expanded = -1
		tf_set(&atlas_page.sr_field, "")
		_ = atlas_prop_reset_arena()
		core.home_root = old_home
		state.settings.home_dir = old_notes
		os.remove_all(dir)
	}

	// Stage 3 real pending proposals in core so A / X / D exercise real Proposal_Approve / Proposal_Dismiss.
	p1_id, _, e1 := core.pending_proposals_stage(core.Pending_Proposal{
		kind           = "memory",
		signature      = core.proposal_memory_signature("preference", "Keep answers concise"),
		scope_key      = core.proposal_scope_key("/tmp/deckhand", "", ""),
		scope_projects = "/tmp/deckhand",
		summary        = "Keep answers concise",
		why            = "You asked for shorter replies.",
		mem_text       = "Keep answers concise",
		mem_kind       = "preference",
		mem_target     = "recall",
	})
	testing.expect(t, e1 == "" && p1_id != "", "stage p1")
	p2_id, _, e2 := core.pending_proposals_stage(core.Pending_Proposal{
		kind       = "memory",
		signature  = core.proposal_memory_signature("lesson", "Dismiss me once"),
		scope_key  = "",
		summary    = "Dismiss me once",
		why        = "One-off suggestion.",
		mem_text   = "Dismiss me once",
		mem_kind   = "lesson",
		mem_target = "recall",
	})
	testing.expect(t, e2 == "" && p2_id != "", "stage p2")
	p3_id, _, e3 := core.pending_proposals_stage(core.Pending_Proposal{
		kind       = "memory",
		signature  = core.proposal_memory_signature("lesson", "Never suggest again"),
		scope_key  = "",
		summary    = "Never suggest again",
		why        = "Unwanted suggestion.",
		mem_text   = "Never suggest again",
		mem_kind   = "lesson",
		mem_target = "recall",
	})
	testing.expect(t, e3 == "" && p3_id != "", "stage p3")

	_ = core.run_command(core.Set_Home{open = true}, {kind = .UI})
	atlas_page_open(.Inbox)
	core.inbox_drain()
	atlas_page_sync()
	state.focus_widget = ""
	atlas_page.res[.Overview].loaded = true
	atlas_proposals_refresh()
	testing.expect_value(t, len(atlas_page.proposals), 3)
	atlas_page.inbox_selected = 0

	// Down / J selects next card; Up / K selects previous card; Enter toggles details.
	ev_down := sapp.Event{type = .KEY_DOWN, key_code = .DOWN}
	testing.expect(t, atlas_page_event(&ev_down), "Down key handled in Inbox")
	testing.expect_value(t, atlas_page.inbox_selected, 1)

	ev_j := sapp.Event{type = .KEY_DOWN, key_code = .J}
	testing.expect(t, atlas_page_event(&ev_j), "J key handled in Inbox")
	testing.expect_value(t, atlas_page.inbox_selected, 2)

	ev_k := sapp.Event{type = .KEY_DOWN, key_code = .K}
	testing.expect(t, atlas_page_event(&ev_k), "K key handled in Inbox")
	testing.expect_value(t, atlas_page.inbox_selected, 1)

	ev_enter := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}
	testing.expect(t, atlas_page_event(&ev_enter), "Enter key handled in Inbox")
	testing.expect_value(t, atlas_page.inbox_expanded, 1)

	// key_repeat on X must be consumed without dismissing.
	ev_x_rep := sapp.Event{type = .KEY_DOWN, key_code = .X, key_repeat = true}
	testing.expect(t, atlas_page_event(&ev_x_rep), "repeated X key consumed")
	testing.expect_value(t, len(atlas_page.proposals), 3)

	// Dismiss (X) on selected card (index 1 = p2, newest-first order: [p3, p2, p1]) calls Proposal_Dismiss{remember = false}.
	ev_x := sapp.Event{type = .KEY_DOWN, key_code = .X}
	testing.expect(t, atlas_page_event(&ev_x), "X key dismisses selected card")
	testing.expect_value(t, len(atlas_page.proposals), 2)
	atlas_rejections_refresh()
	testing.expect_value(t, len(atlas_page.rejections), 0) // remember=false must NOT add to rejected list

	// Don't ask again (D) on index 0 (= p3) calls Proposal_Dismiss{remember = true} and records rejection.
	atlas_page.inbox_selected = 0
	ev_d := sapp.Event{type = .KEY_DOWN, key_code = .D}
	testing.expect(t, atlas_page_event(&ev_d), "D key dismisses and remembers")
	testing.expect_value(t, len(atlas_page.proposals), 1)
	atlas_rejections_refresh()
	testing.expect_value(t, len(atlas_page.rejections), 1)

	// Remaining card is p1 (mem_target="recall", scope_projects="/tmp/deckhand").
	// Switch target to "loaded" (Every session) and scope to "All projects", then Turn on (A).
	atlas_page_click({what = .Proposal_Target_Loaded, idx = 0})
	atlas_page_click({what = .Proposal_Scope_All, idx = 0})
	p0_ui := atlas_prop_ui_get(atlas_page.proposals[0].id)
	testing.expect_value(t, p0_ui.override_target, "loaded")
	testing.expect_value(t, p0_ui.broad_projects, true)

	// P1-1 regression: BOTH KEY_DOWN and CHAR 'a' (plus KEY_UP) must be consumed on Inbox
	// so nothing ever leaks to a hidden project tab's terminal or editor.
	ev_a_down := sapp.Event{type = .KEY_DOWN, key_code = .A}
	ev_a_char := sapp.Event{type = .CHAR, char_code = 'a'}
	ev_a_up := sapp.Event{type = .KEY_UP, key_code = .A}
	testing.expect(t, atlas_page_event(&ev_a_down), "KEY_DOWN 'a' consumed on Inbox")
	testing.expect(t, atlas_page_event(&ev_a_char), "CHAR 'a' consumed on Inbox (no leak to hidden tab)")
	testing.expect(t, atlas_page_event(&ev_a_up), "KEY_UP 'a' consumed on Inbox")
	testing.expect_value(t, len(atlas_page.proposals), 0)

	// Verify p1 was written to USER.md (since override_target="loaded" + mem_kind="preference") without project scope tag.
	user_md_bytes, read_err := os.read_entire_file(fmt.tprintf("%s/memory/USER.md", notes_root), context.temp_allocator)
	testing.expect(t, read_err == nil, "USER.md created after approving with target=loaded")
	user_md := string(user_md_bytes)
	testing.expect(t, strings.contains(user_md, "Keep answers concise"), "USER.md contains approved preference")
	testing.expect(t, !strings.contains(user_md, "[scope:"), "broad_projects cleared project scope tag")

	// P1-6 regression: real scope filtering via core.scope_matches for a worktree/repo + pi + qwen tab.
	atlas_open_applied_to_tab()
	core.inbox_drain()
	atlas_page_sync()
	testing.expect(t, settings_page_shown() && spage.section == .Instructions, "atlas_applied_to_tab opens Settings → Instructions")
	testing.expect(t, atlas_page.tab_scope_filter.active, "tab_scope_filter is active")

	atlas_set_tab_scope_filter("/Users/me/deckhand", "pi", "openrouter/qwen-2.5-coder")
	testing.expect(t, atlas_tab_scope_matches("", "", ""), "All-projects skill matches")
	testing.expect(t, atlas_tab_scope_matches("/Users/me/deckhand", "pi", "qwen"), "repo + pi + qwen policy matches")
	testing.expect(t, !atlas_tab_scope_matches("/Users/me/deckhand", "pi", "haiku"), "unrelated model policy is hidden")
	testing.expect(t, !atlas_tab_scope_matches("/Users/me/other-repo", "pi", "qwen"), "unrelated project policy is hidden")
	atlas_page_click({what = .Sr_Scope_Clear})
	testing.expect(t, !atlas_page.tab_scope_filter.active, "Clear button clears tab_scope_filter")
}

// PR 3 review regressions:
// - Retargeting ("Every session" / "Only when relevant") preserves explicit "user"/"memory" defaults
//   and writes to the exact file shown on the card.
// - Flipping a supersede proposal to "Only when relevant" writes to recall and leaves the old Loaded entry intact.
// - Background refresh inserting a new proposal at index 0 keeps inbox_selected and inbox_expanded pinned by id.
@(test)
atlas_inbox_retargeting_supersede_flip_and_id_pinning :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	if !testing.expect(t, bt_ui(), "fonts") do return
	dir := fmt.aprintf("%s/pd-atlas-retarget-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	notes_root := fmt.aprintf("%s/notes", dir)
	_ = os.make_directory_all(notes_root)
	old_home := core.home_root
	old_notes := state.settings.home_dir
	core.home_root = dir
	state.settings.home_dir = notes_root
	defer {
		state.home_open = false
		atlas_page.tab = .Chat
		atlas_inbox_set_selected(0)
		atlas_inbox_set_expanded(-1)
		_ = atlas_prop_reset_arena()
		core.home_root = old_home
		state.settings.home_dir = old_notes
		os.remove_all(dir)
	}

	// Seed an existing USER.md entry to test supersede flip -> recall.
	w0 := client_run(core.Memory_Write{
		op     = "add",
		tier   = "loaded",
		target = "user",
		kind   = "preference",
		text   = "Original user note stays intact",
		source = "user",
	})
	if !testing.expectf(t, w0.ok, "seed USER.md: %s", w0.error) do return
	v0, _ := jg.parse_string(w0.data, .JSON, true, context.temp_allocator, max_depth = 6)
	orig_id := strings.clone(string(v0.(json.Object)["id"].(json.String)), context.temp_allocator)

	// 1. mem_target="memory" with mem_kind="preference": must display MEMORY.md and stay MEMORY.md when re-clicking Every session.
	id_mem_pref, _, _ := core.pending_proposals_stage(core.Pending_Proposal{
		kind       = "memory",
		signature  = core.proposal_memory_signature("preference", "Project preference stored in MEMORY"),
		scope_key  = "",
		summary    = "Mem pref",
		mem_text   = "Project preference stored in MEMORY",
		mem_kind   = "preference",
		mem_target = "memory",
	})
	// 2. mem_target="user" with mem_kind="fact": must display USER.md and stay USER.md when re-clicking Every session.
	id_user_fact, _, _ := core.pending_proposals_stage(core.Pending_Proposal{
		kind       = "memory",
		signature  = core.proposal_memory_signature("fact", "Personal fact stored in USER"),
		scope_key  = "",
		summary    = "User fact",
		mem_text   = "Personal fact stored in USER",
		mem_kind   = "fact",
		mem_target = "user",
	})
	// 3. Supersede proposal (default user) that user will flip to Only when relevant.
	id_sup, _, _ := core.pending_proposals_stage(core.Pending_Proposal{
		kind          = "memory",
		signature     = core.proposal_memory_signature("preference", "Flipped supersede goes to recall"),
		scope_key     = "",
		summary       = "Supersede flip",
		mem_text      = "Flipped supersede goes to recall",
		mem_kind      = "preference",
		mem_target    = "user",
		supersedes_id = orig_id,
	})

	state.home_open = true
	atlas_page.tab = .Inbox
	atlas_proposals_refresh()
	testing.expect_value(t, len(atlas_page.proposals), 3)

	// ID pinning: select and expand id_mem_pref (index 2 in newest-first order), then stage a 4th proposal
	// (which inserts at index 0 on refresh) and verify selection & expansion stay pinned to id_mem_pref.
	idx_mp := -1
	for p, i in atlas_page.proposals do if p.id == id_mem_pref do idx_mp = i
	testing.expect(t, idx_mp >= 0, "found id_mem_pref")
	atlas_inbox_set_selected(idx_mp)
	atlas_inbox_set_expanded(idx_mp)

	id_extra, _, _ := core.pending_proposals_stage(core.Pending_Proposal{
		kind       = "memory",
		signature  = core.proposal_memory_signature("lesson", "Newly arrived card at index 0"),
		scope_key  = "",
		summary    = "New arrival",
		mem_text   = "Newly arrived card at index 0",
		mem_kind   = "lesson",
		mem_target = "recall",
	})
	testing.expect(t, id_extra != "", "staged extra card")
	atlas_proposals_refresh()
	testing.expect_value(t, len(atlas_page.proposals), 4)
	testing.expect_value(t, atlas_page.proposals[0].id, id_extra)
	testing.expect_value(t, atlas_page.proposals[atlas_page.inbox_selected].id, id_mem_pref)
	testing.expect_value(t, atlas_page.proposals[atlas_page.inbox_expanded].id, id_mem_pref)

	// Re-clicking Every session on id_mem_pref preserves mem_target="memory" and writes to MEMORY.md.
	sel := atlas_page.inbox_selected
	testing.expect_value(t, atlas_prop_effective_file(atlas_page.proposals[sel]), "MEMORY.md")
	atlas_page_click({what = .Proposal_Target_Recall, idx = sel})
	testing.expect_value(t, atlas_prop_effective_file(atlas_page.proposals[sel]), "recall/preference.md")
	atlas_page_click({what = .Proposal_Target_Loaded, idx = sel})
	testing.expect_value(t, atlas_prop_ui_get(atlas_page.proposals[sel].id).override_target, "")
	testing.expect_value(t, atlas_prop_effective_file(atlas_page.proposals[sel]), "MEMORY.md")
	atlas_page_click({what = .Proposal_Approve, idx = sel})
	mem_bytes, merr := os.read_entire_file(fmt.tprintf("%s/memory/MEMORY.md", notes_root), context.temp_allocator)
	testing.expect(t, merr == nil && strings.contains(string(mem_bytes), "Project preference stored in MEMORY"), "wrote to MEMORY.md")

	// Re-clicking Every session on id_user_fact preserves mem_target="user" and writes to USER.md.
	idx_uf := -1
	for p, i in atlas_page.proposals do if p.id == id_user_fact do idx_uf = i
	testing.expect(t, idx_uf >= 0, "found id_user_fact")
	testing.expect_value(t, atlas_prop_effective_file(atlas_page.proposals[idx_uf]), "USER.md")
	atlas_page_click({what = .Proposal_Target_Loaded, idx = idx_uf})
	testing.expect_value(t, atlas_prop_ui_get(atlas_page.proposals[idx_uf].id).override_target, "")
	atlas_page_click({what = .Proposal_Approve, idx = idx_uf})
	user_bytes, uerr := os.read_entire_file(fmt.tprintf("%s/memory/USER.md", notes_root), context.temp_allocator)
	testing.expect(t, uerr == nil && strings.contains(string(user_bytes), "Personal fact stored in USER"), "wrote to USER.md")

	// Flipping supersede proposal id_sup to Only when relevant writes to recall/preference.md and leaves orig_id intact in USER.md.
	idx_sup := -1
	for p, i in atlas_page.proposals do if p.id == id_sup do idx_sup = i
	testing.expect(t, idx_sup >= 0, "found id_sup")
	atlas_page_click({what = .Proposal_Target_Recall, idx = idx_sup})
	testing.expect_value(t, atlas_prop_effective_file(atlas_page.proposals[idx_sup]), "recall/preference.md")
	atlas_page_click({what = .Proposal_Approve, idx = idx_sup})
	rec_bytes, rerr := os.read_entire_file(fmt.tprintf("%s/memory/recall/preference.md", notes_root), context.temp_allocator)
	testing.expect(t, rerr == nil && strings.contains(string(rec_bytes), "Flipped supersede goes to recall"), "wrote flipped supersede to recall/preference.md")
	user_bytes2, _ := os.read_entire_file(fmt.tprintf("%s/memory/USER.md", notes_root), context.temp_allocator)
	testing.expect(t, strings.contains(string(user_bytes2), "Original user note stays intact"), "original USER.md entry remains intact")
}

// Round 2 regression:
// 1) Switching from Memory to Chat in Atlas without "agent_input" focus must NOT route IME commits
//    or ime_anchor() to the hidden project terminal tab; focusing "agent_input" routes to Atlas's own tab.
// 2) While Atlas is shown, goto_line (⌘L) and find_in_file (⌘F) must NOT open/focus a hidden project editor bar.
@(test)
atlas_ime_chat_no_hidden_leak_and_no_hidden_editor_bars :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	if !testing.expect(t, bt_ui(), "fonts") do return

	@(static) got_proj: [dynamic]u8
	@(static) got_home: [dynamic]u8
	clear(&got_proj)
	clear(&got_home)

	proj_v := new(Term_View, runtime.heap_allocator())
	term_view_init(proj_v)
	proj_v.tab_id = 501
	proj_v.cursor_px = {444, 555}
	term_views[501] = proj_v

	home_v := new(Term_View, runtime.heap_allocator())
	term_view_init(home_v)
	home_v.tab_id = 502
	home_v.cursor_px = {111, 222}
	term_views[502] = home_v

	hidden_ed := new(Editor, runtime.heap_allocator())
	hidden_ed.tab_id = 503
	hidden_ed.view = .File
	editors[503] = hidden_ed

	prev_hook := term_view_input_hook
	prev_caret := ime.caret_rect
	term_view_input_hook = proc(v: ^Term_View, b: []u8) {
		if v.tab_id == 501 do append(&got_proj, ..b)
		if v.tab_id == 502 do append(&got_home, ..b)
	}
	defer {
		term_view_input_hook = prev_hook
		ime.caret_rect = prev_caret
		delete_key(&term_views, 501)
		delete_key(&term_views, 502)
		delete_key(&editors, 503)
		term_view_free(proj_v)
		free(proj_v)
		term_view_free(home_v)
		free(home_v)
		editor_free(hidden_ed)
		delete(got_proj)
		delete(got_home)
		got_proj = nil
		got_home = nil
		state.home = 0
		state.home_open = false
		state.focus_widget = ""
		atlas_page.tab = .Chat
	}

	ps := core.Open_Session{id = 10, project_id = 1, cwd = "/tmp"}
	append(&ps.tabs, core.Tab{id = 501, kind = core.Shell_Tab{}, has_term = true, status = .Running})
	append(&ps.tabs, core.Tab{id = 503, kind = core.Editor_Tab{path = "/tmp/a.txt"}, status = .Running})
	ps.active_tab = 501
	append(&state.open_sessions, ps)
	state.current_session = 10

	hs := core.Open_Session{id = 11, home = true, cwd = "/tmp"}
	append(&hs.tabs, core.Tab{id = 502, title = "Chat", kind = core.Pi_Tab{}, pinned = true, has_term = true, status = .Running})
	append(&hs.tabs, core.Tab{id = 504, title = "Memory", kind = core.Atlas_View_Tab{view = .Memory}, pinned = true})
	append(&hs.tabs, core.Tab{id = 505, title = "Inbox", kind = core.Atlas_View_Tab{view = .Inbox}, pinned = true})
	hs.active_tab = 504
	core.session_panes_init(&hs)
	append(&state.open_sessions, hs)
	state.home = 11

	// Open Atlas on Memory (no terminal focused): IME commit must NOT leak to inactive project tab or Chat tab.
	state.current_session = 11
	state.home_open = true
	state.focus_widget = ""

	ime.caret_rect = {10, 20, 2, 16}
	ime_commit("你好")
	testing.expect_value(t, string(got_proj[:]), "")
	testing.expect_value(t, string(got_home[:]), "")
	anchor_unfocused := ime_anchor()
	testing.expect_value(t, anchor_unfocused, ime.caret_rect)

	// Switching to Atlas Chat tab routes IME commit and candidate anchor to Atlas (never inactive project tab).
	ui_do(core.Focus_Tab{502})
	core.inbox_drain()
	ime_commit("你好")
	testing.expect_value(t, string(got_proj[:]), "")
	testing.expect_value(t, string(got_home[:]), "你好")
	anchor_focused := ime_anchor()
	testing.expect_value(t, anchor_focused.x, f32(111))
	testing.expect_value(t, anchor_focused.y, f32(222))

	// With an inactive project editor active in another session, goto_line and find_in_file on Atlas Inbox must do nothing.
	state.open_sessions[0].active_tab = 503
	state.focus_widget = ""
	ui_do(core.Focus_Tab{505})
	core.inbox_drain()
	action_run("goto_line")
	action_run("find_in_file")
	core.inbox_drain()
	testing.expect_value(t, state.focus_widget, "")
	testing.expect_value(t, hidden_ed.bar, Editor_Bar.None)
}

// Review fix: a bare click on a left/right column divider saves nothing (not even the width a
// small window clamped it to), and dragging the right column divider updates right_width cleanly.
@(test)
divider_bare_click_and_pinned_panels :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	if !testing.expect(t, bt_ui(), "fonts") do return
	defer {
		state.home_open = false
		divider = {}
	}
	// a small window draws the columns narrower than saved; a bare click keeps the saved widths
	state.layout.left_width, state.layout.right_width = 480, 560
	_ = ui_layout(900, 700)
	for which in 0 ..< 2 {
		divider_press(which, 0, 1)
		divider_release()
		core.inbox_drain()
	}
	testing.expect_value(t, state.layout.left_width, 480)
	testing.expect_value(t, state.layout.right_width, 560)
	state.layout.left_width, state.layout.right_width = core.LEFT_WIDTH_DEFAULT, core.RIGHT_WIDTH_DEFAULT
	_ = ui_layout(1600, 900)
	x := clay.GetElementData(clay.ID("right")).boundingBox.x
	divider_press(1, x, 1)
	divider_move(x + 40)
	divider_release()
	core.inbox_drain()
	testing.expect_value(t, state.layout.right_width, 280)
}

// The input method's candidate window follows the job sheet's caret (the
// marked text's caret): on the caret's own line of a multi-line, wrapped
// Prompt, after the text before it on that line; not the field's last line.
@(test)
job_sheet_ime_anchor_follows_caret :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	if !testing.expect(t, bt_ui(), "fonts") do return
	defer {
		job_sheet.open, job_sheet.focus, job_sheet.n_steps = false, .Name, 0
		tf_set(&job_sheet.fields[sheet_step_field(0)], "")
		state.focus_widget = ""
		delete(ime.marked)
		ime.marked, ime.caret = "", 0
	}
	job_sheet.open, job_sheet.focus, job_sheet.n_steps, job_sheet.step_kind[0] = true, sheet_step_field(0), 1, .Prompt
	state.focus_widget = "job_sheet"
	tf := &job_sheet.fields[sheet_step_field(0)]
	tf.multiline = true
	long := strings.repeat("word ", 80, context.temp_allocator) // wraps
	head := "first line\nsecond line\nthird: "
	tf_set(tf, strings.concatenate({head, "the caret is here\n", long, "end"}, context.temp_allocator))
	tf.cursor, tf.anchor = len(head), len(head)
	lh := text_line_height(.UI)
	cmds := ui_layout(1400, 860)
	d := clay.GetElementData(clay.ID("jstext"))
	if !testing.expect(t, d.found, "the Prompt's text laid out") do return
	b := d.boundingBox
	testing.expectf(t, b.height > 5 * lh, "the long line wraps (%v high)", b.height)
	r, ok := job_sheet_caret_rect(cmds)
	if !testing.expect(t, ok, "a caret rect") do return
	testing.expectf(t, abs(r.y - (b.y + 2 * lh)) < 1, "third line: y %v, text top %v, line %v", r.y, b.y, lh)
	testing.expectf(t, abs(r.x - (b.x + text_width("third: ", .UI))) < 1, "after \"third: \": x %v, text left %v", r.x, b.x)
	// the composition's caret: after the marked text before it
	ime.marked, ime.caret = strings.clone("´e"), len("´") // a byte offset
	cmds = ui_layout(1400, 860)
	r2, ok2 := job_sheet_caret_rect(cmds)
	testing.expect(t, ok2, "a caret rect while composing")
	testing.expectf(t, abs(r2.x - (b.x + text_width("third: ´", .UI))) < 1, "after the marked \"´\": x %v", r2.x)
	// at the end of the wrapped text: below the third line
	tf.cursor, tf.anchor = len(tf.buf), len(tf.buf)
	delete(ime.marked)
	ime.marked, ime.caret = "", 0
	cmds = ui_layout(1400, 860)
	r3, ok3 := job_sheet_caret_rect(cmds)
	testing.expect(t, ok3, "a caret rect at the end")
	testing.expectf(t, r3.y > b.y + 4 * lh - 1 && r3.y < b.y + b.height, "last line: y %v in %v..%v", r3.y, b.y, b.y + b.height)
}

// Renaming a nested project: the field stays at the row's indent (the
// chevron's column), as a top-level row's does at its own.
@(test)
rename_field_keeps_tree_indent :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	if !testing.expect(t, bt_ui(), "fonts") do return
	defer {
		state.focus_widget = ""
		clear(&state.projects)
		clear(&state.sidebar.expanded)
	}
	append(&state.projects, core.Project{id = 101, group = .Projects, cwd = "/pd-test/parent", label = "parent"})
	append(&state.projects, core.Project{id = 102, group = .Projects, cwd = "/pd-test/parent/child", label = "child", parent = 101})
	append(&state.sidebar.expanded, "/pd-test/parent")
	field_x := proc(id: u64) -> (f32, bool) {
		state.selected_project = id
		state.focus_widget = "rename_project"
		_ = ui_layout(1400, 860)
		d := clay.GetElementData(clay.ID("rename_text"))
		return d.boundingBox.x, d.found
	}
	top, ok1 := field_x(101)
	nested, ok2 := field_x(102)
	if !testing.expect(t, ok1 && ok2, "the rename field laid out for both") do return
	testing.expectf(t, abs(nested - top - px(TREE_INDENT)) < 0.5, "nested %v, top %v: one level in (%v)", nested, top, px(TREE_INDENT))
}

// The rename field's keys (moved from the phase05 scene): typing replaces the
// selected name, Backspace edits, Enter renames and gives focus back, Cmd-A
// then typing replaces everything, Escape leaves the name as it was.
@(test)
rename_field_keys :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	defer {
		state.focus_widget = ""
		clear(&state.projects)
		tf_set(&rename_field, "")
	}
	append(&state.projects, core.Project{id = 201, group = .Projects, cwd = "/pd-test/proj", label = "proj"})
	state.selected_project = 201
	key :: proc(code: sapp.Keycode, mods: u32 = 0) {
		e := sapp.Event{type = .KEY_DOWN, key_code = code, modifiers = mods}
		widget_event(&e)
	}
	type :: proc(s: string) {
		for r in s {
			e := sapp.Event{type = .CHAR, char_code = u32(r)}
			widget_event(&e)
		}
	}
	open :: proc() {
		core.run_command(core.Set_Focus{widget = "rename_project"}, {kind = .UI})
		tf_set(&rename_field, core.project_name(core.find_project(201)^)) // as the palette's Rename project does
	}

	open()
	testing.expect_value(t, tf_selected_text(&rename_field), "proj")
	type("Renamed 1")
	key(.BACKSPACE)
	type("x")
	key(.LEFT)
	key(.LEFT, sapp.MODIFIER_SHIFT)
	key(.C, sapp.MODIFIER_SUPER) // copy leaves the text alone
	key(.ENTER)
	core.inbox_drain()
	testing.expect_value(t, core.find_project(201).name, "Renamed x")
	testing.expect_value(t, state.focus_widget, "")

	open()
	key(.A, sapp.MODIFIER_SUPER)
	type("Other")
	key(.ESCAPE)
	core.inbox_drain()
	testing.expect_value(t, core.find_project(201).name, "Renamed x")
	testing.expect_value(t, state.focus_widget, "")

	open()
	key(.A, sapp.MODIFIER_SUPER)
	type("Pasted name")
	key(.ENTER)
	core.inbox_drain()
	testing.expect_value(t, core.find_project(201).name, "Pasted name")
}

// A panel whose only row is its head row (pi-kit's "Todos 3/3" with the
// done items hidden) is just a header: no fold arrow, no empty body, not a
// toggle. A panel with rows keeps its arrow and folds.
@(test)
panel_head_only_is_not_a_dropdown :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	if !testing.expect(t, bt_ui(), "fonts") do return
	s := core.Open_Session{id = core.new_id(), pi_session_id = "pi-x", cwd = "/pd-test"}
	pi := core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi"}
	todos := core.Panel{id = strings.clone("todos"), title = strings.clone("Todos")}
	append(&todos.rows, core.Panel_Row{text = strings.clone("Todos 3/3"), head = true}, core.Panel_Row{text = ""})
	shells := core.Panel{id = strings.clone("shells"), title = strings.clone("Shells")}
	append(&shells.rows, core.Panel_Row{text = strings.clone("Shells 1"), head = true}, core.Panel_Row{text = strings.clone("● npm test")})
	append(&pi.panels, todos, shells)
	append(&s.tabs, pi)
	s.active_tab = pi.id
	append(&state.open_sessions, s)
	state.current_session = s.id
	state.layout.right_open = true
	defer {
		state.current_session = 0
		clear(&state.open_sessions)
		clear(&state.layout.collapsed)
	}
	drawn := proc(cmds: clay.ClayArray(clay.RenderCommand), text: string) -> int {
		n := 0
		for i in 0 ..< cmds.length {
			c := &cmds.internalArray[i]
			if c.commandType != .Text do continue
			td := c.renderData.text
			if string(td.stringContents.chars[:td.stringContents.length]) == text do n += 1
		}
		return n
	}
	for folded in ([]bool{false, true}) {
		clear(&state.layout.collapsed)
		if folded do append(&state.layout.collapsed, "todos", "shells")
		cmds := ui_layout(1400, 860)
		testing.expectf(t, drawn(cmds, "Todos 3/3") == 1, "folded=%v: the head row is the header", folded)
		testing.expectf(t, drawn(cmds, "▾") + drawn(cmds, "▸") == 1, "folded=%v: one arrow (the shells panel's), got ▾ %d ▸ %d", folded, drawn(cmds, "▾"), drawn(cmds, "▸"))
		testing.expectf(t, drawn(cmds, "● npm test") == (folded ? 0 : 1), "folded=%v: the shells panel's row", folded)
	}
	clear(&state.layout.collapsed)
	_ = ui_layout(1400, 860)
	for i in u32(0) ..< 2 {
		d := clay.GetElementData(clay.ID("panelhead", i))
		if !testing.expectf(t, d.found, "panel %d's header laid out", i) do continue
		b := d.boundingBox
		clay.SetPointerState({b.x + b.width / 2, b.y + b.height / 2}, false)
		h := ui_hit()
		if i == 0 do testing.expectf(t, h == nil, "a head-only header is not a toggle: %v", h)
		else do testing.expectf(t, h == Hit(Hit_Panel_Head("shells")), "the shells header folds: %v", h)
	}
}

// The right column scrolled down a long panel list, then shows a shorter one (another session's,
// or its own rows removed): the panels are in view, not left above it until the next wheel. Clay
// keeps one scroll offset per container and clamps it only on scroll input.
@(test)
panels_scroll_follows_shorter_content :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	if !testing.expect(t, bt_ui(), "fonts") do return
	session :: proc(pi_id: string, rows: int) -> core.Open_Session {
		s := core.Open_Session{id = core.new_id(), pi_session_id = pi_id, cwd = "/pd-test"}
		pi := core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi"}
		p := core.Panel{id = strings.clone("subagents"), title = strings.clone("Subagents")}
		append(&p.rows, core.Panel_Row{text = strings.clone("Subagents"), head = true})
		for i in 0 ..< rows do append(&p.rows, core.Panel_Row{text = fmt.aprintf("● agent %d", i)})
		append(&pi.panels, p)
		append(&s.tabs, pi)
		s.active_tab = pi.id
		return s
	}
	append(&state.open_sessions, session("pi-long", 120), session("pi-short", 3))
	long, short := state.open_sessions[0].id, state.open_sessions[1].id
	defer {
		state.current_session = 0
		clear(&state.open_sessions)
	}
	// the first header's top is inside the column's scroll box
	in_view :: proc() -> (bool, f32, f32) {
		col := clay.GetElementData(clay.ID("panels"))
		head := clay.GetElementData(clay.ID("panelhead", 0))
		if !col.found || !head.found do return false, -1, -1
		return head.boundingBox.y >= col.boundingBox.y - 0.5, head.boundingBox.y, col.boundingBox.y
	}
	scroll_down :: proc() {
		for _ in 0 ..< 20 { // a wheel event between frames, as main.odin's event does
			_ = ui_layout(1400, 860)
			b := clay.GetElementData(clay.ID("panels")).boundingBox
			clay.SetPointerState({b.x + b.width / 2, b.y + b.height / 2}, false)
			clay.UpdateScrollContainers(false, {0, -40}, 1.0 / 60)
		}
		_ = ui_layout(1400, 860)
	}
	// another session's shorter list: in view on the first layout after the switch
	state.current_session = long
	scroll_down()
	ok, y, top := in_view()
	testing.expectf(t, !ok, "the long list scrolled down (header at %v, column at %v)", y, top)
	state.current_session = short
	_ = ui_layout(1400, 860)
	ok, y, top = in_view()
	testing.expectf(t, ok, "after the switch the short list is in view (header at %v, column at %v)", y, top)
	// the same session's rows removed while scrolled: in view by the next frame
	state.current_session = long
	scroll_down()
	ok, y, top = in_view()
	testing.expectf(t, !ok, "the long list scrolled down again (header at %v, column at %v)", y, top)
	// as frame() runs: the frame that lays out the shorter list was built at the old offset, then
	// app.redraw is overwritten after drawing (font_frame_done); the next frame's start must still
	// want a frame, or the column stays blank until some other event
	resize(&state.open_sessions[0].tabs[0].panels[0].rows, 4)
	_ = ui_layout(1400, 860)
	app.redraw = false
	testing.expect(t, ui_wants_frame(), "a frame is wanted after the offset was clamped")
	_ = ui_layout(1400, 860)
	ok, y, top = in_view()
	testing.expectf(t, ok, "after its rows went the list is in view (header at %v, column at %v)", y, top)
	// and the offset is within the content now: the clamp does not ask again (no frame loop)
	d := clay.GetScrollContainerData(clay.ID("panels"))
	end := -max(d.contentDimensions.height - d.scrollContainerDimensions.height, 0)
	if testing.expect(t, d.found, "the panels scroll container") do testing.expectf(t, d.scrollPosition.y >= end, "the offset %v is within the content (end %v)", d.scrollPosition.y, end)
}

// The New chat buttons (top bar, the empty centre) open the harness picker under the button, not
// mid-window (harness.odin).
@(test)
new_chat_button_picker_at_button :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	if !bt_ui() {
		testing.fail_now(t, "no fonts")
	}
	core.harness_installed_probe[.Pi] = proc() -> bool {return true}
	core.harness_installed_probe[.Claude] = proc() -> bool {return true}
	defer {
		core.harness_installed_probe[.Pi] = nil
		core.harness_installed_probe[.Claude] = nil
		if menu.open do menu_close()
	}
	// Chats needs a data dir; an empty pi store under a temp HOME (as buttons_reachable_in_layout)
	dir := fmt.tprintf("%s/pd-bt-nchat-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	os.make_directory_all(dir)
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator), context.temp_allocator)
	os.set_env("HOME", fmt.tprintf("%s/home", dir))
	defer os.set_env("HOME", old_home)
	old_root := core.home_root
	core.home_root = fmt.tprintf("%s/data", dir)
	defer core.home_root = old_root
	core.rescan_now()
	testing.expect(t, core.chats_project() != nil, "a Chats project")
	for b in ([]Button{.New_Chat, .Empty_New_Chat}) {
		_ = ui_layout(1400, 860)
		d := clay.GetElementData(clay.ID(BUTTONS[b].element))
		if !d.found do continue // the empty centre's button: only with no session open
		button_click(b)
		testing.expectf(t, menu.open, "%v: the picker opens", b)
		_, is_ns := menu.target.(core.Menu_New_Session)
		testing.expectf(t, is_ns, "%v: the harness picker", b)
		bb := d.boundingBox
		testing.expectf(t, abs(menu.at.x - bb.x) < 1 && menu.at.y >= bb.y + bb.height && menu.at.y < bb.y + bb.height + px(SP_4), "%v: at the button %v, not %v", b, bb, menu.at)
		if menu.open do menu_close()
	}
}

// A command's long absolute path breaks after a "/" inside the setup card instead of widening it
// past the sheet (its button off screen); the words that fit are left alone.
@(test)
harness_command_breaks_long_paths :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	if !testing.expect(t, bt_ui(), "fonts") do return
	cmd := "$ /Users/someone/workspace/projects/deckhand-harness-setup/build/harness-setup/home-old/.pi/agent/bin/pi update --self"
	room := text_width("$ /Users/someone/workspace/projects/", .Mono)
	shown := break_long_words(cmd, room, .Mono)
	joined, _ := strings.replace_all(shown, "\n", "", context.temp_allocator)
	testing.expect_value(t, joined, cmd)
	for line in strings.split(shown, "\n", context.temp_allocator) {
		for word in strings.fields(line, context.temp_allocator) do testing.expectf(t, text_width(word, .Mono) <= room, "%q fits", word)
	}
	testing.expect(t, strings.contains(shown, "/\n"), "breaks after a slash")
	testing.expect_value(t, break_long_words("$ npm update", room, .Mono), "$ npm update")
	long := strings.repeat("x", 200, context.temp_allocator)
	testing.expect_value(t, strings.count(break_long_words(long, room, .Mono), "\n") > 0, true)
}

// Phase 3a review regressions:
// - atlas_inst_edit_target never truncates an externally-created AGENTS.md when UI cache is stale.
// - atlas_skills_refresh parses scope_models, scope_invalid, and also_codex, and atlas_skill_toggle_harness updates scope.
// - Adoption_Restore_Remove opens inline confirmation instead of deleting on 1 click.
@(test)
atlas_instructions_and_skills_ui_helpers :: proc(t: ^testing.T) {
	context.allocator = bt_reset()
	if !testing.expect(t, bt_ui(), "fonts") do return

	dir := fmt.aprintf("%s/pd-atlas-is-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	notes_root := fmt.aprintf("%s/notes", dir)
	inst_dir := fmt.aprintf("%s/instructions", notes_root)
	sk_dir := fmt.aprintf("%s/skills/demo-sk", notes_root)
	_ = os.make_directory_all(inst_dir)
	_ = os.make_directory_all(sk_dir)

	old_home := core.home_root
	old_notes := state.settings.home_dir
	core.home_root = dir
	state.settings.home_dir = notes_root
	defer {
		for _, ed in editors do if ed != nil do editor_free(ed)
		clear(&editors)
		for _, x in core.terms do core.reader_stop_and_close(x)
		atlas_drawer_clear()
		atlas_skill_picker_clear()
		state.home_open = false
		atlas_page.tab = .Chat
		core.home_root = old_home
		state.settings.home_dir = old_notes
		os.remove_all(dir)
	}

	_ = core.run_command(core.Set_Home{open = true}, {kind = .UI})

	// 1. Externally-created AGENTS.md must NOT be truncated when stale global_exists is false.
	agents_md := fmt.aprintf("%s/AGENTS.md", inst_dir)
	orig_content := "# External Global Instructions\nKeep tests green.\n"
	_ = os.write_entire_file(agents_md, transmute([]u8)orig_content)
	atlas_page.instructions.global.exists = false
	atlas_page.instructions.global.path = ""

	atlas_inst_edit_target("global", "", "AGENTS.md", false)
	core.inbox_drain()
	got_bytes, rerr := os.read_entire_file(agents_md, context.temp_allocator)
	testing.expect(t, rerr == nil, "AGENTS.md readable after edit click")
	testing.expect_value(t, string(got_bytes), orig_content)
	cur_t := core.active_tab()
	_, is_ed := cur_t.kind.(core.Editor_Tab)
	testing.expect(t, is_ed, "AGENTS.md opened as an Editor_Tab in Atlas")

	// 2. atlas_skills_refresh parses scope_models, and atlas_skill_toggle_harness toggles harnesses.
	_ = os.write_entire_file(
		fmt.tprintf("%s/SKILL.md", sk_dir),
		transmute([]u8)string("---\nname: demo-sk\ndescription: Demo skill\nversion: 1\ncreated_by: user\nstatus: active\nscope_models: qwen\n---\nBody\n"),
	)
	atlas_skills_refresh()
	testing.expect_value(t, len(atlas_page.skills), 1)
	testing.expect_value(t, atlas_page.skills[0].name, "demo-sk")
	testing.expect_value(t, strings.join(atlas_page.skills[0].scope_models, ", ", context.temp_allocator), "qwen")
	testing.expect(t, !atlas_page.skills[0].scope_invalid, "valid scope_invalid is false")

	atlas_skill_toggle_harness(atlas_page.skills[0], 1) // All -> pi
	testing.expect_value(t, strings.join(atlas_page.skills[0].scope_harnesses, ", ", context.temp_allocator), "pi")
	atlas_skill_toggle_harness(atlas_page.skills[0], 2) // pi -> pi, claude
	testing.expect_value(t, strings.join(atlas_page.skills[0].scope_harnesses, ", ", context.temp_allocator), "pi, claude")
	atlas_skill_toggle_harness(atlas_page.skills[0], 0) // -> All
	testing.expect_value(t, strings.join(atlas_page.skills[0].scope_harnesses, ", ", context.temp_allocator), "")

	// 3. Adoption_Restore_Remove opens inline confirmation banner instead of deleting immediately.
	aa := atlas_res_reset_arena(.Adoptions)
	adopts := make([dynamic]core.Atlas_Wire_Adoption, 0, 1, aa)
	append(&adopts, core.Atlas_Wire_Adoption{
		id          = strings.clone("adopt-test-1", aa),
		kind        = strings.clone("instruction", aa),
		harness     = strings.clone("pi", aa),
		account     = strings.clone("default", aa),
		source_path = strings.clone("/tmp/fake-native/AGENTS.md", aa),
		dest_path   = strings.clone(agents_md, aa),
		archived    = true,
		restored    = false,
	})
	atlas_page.adoptions = adopts[:]
	atlas_page_click({what = .Adoption_Restore_Remove, idx = 0})
	ar, ar_ok := atlas_page.drawer.(Atlas_Drawer_Adopt_Restore)
	testing.expect(t, ar_ok, "Restore & remove opens inline confirmation")
	testing.expect(t, ar.remove_deckhand_copy, "remove_deckhand_copy flag set")
	testing.expect(t, !ar.force_overwrite, "force_overwrite initially false")
	testing.expect(t, os.exists(agents_md), "AGENTS.md NOT deleted before user confirms")
	atlas_page_click({what = .Adoption_Restore_Cancel})
	_, ar_still := atlas_page.drawer.(Atlas_Drawer_Adopt_Restore)
	testing.expect(t, !ar_still, "Cancel closes confirmation banner")
}
