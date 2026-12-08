package main

// Stage 2: Native Window UI Unification tests for Atlas as a first-class multi-tab session.
// Covers:
// 1. Unified top tab bar: Atlas shows ONLY its own tabs (never previous project's), compact
//    pinned tabs with no close button, Inbox count/pause badge, squeezed labels, vertical
//    divider before dynamic tabs, horizontal clipping under many tabs, and clean switch back.
// 2. Close, drag & reopen rules: ⌘W / close_tab_click no-op on pinned tabs, close_session
//    disabled on Atlas, dynamic tabs close & record for ⇧⌘T, strip_drop clamps dynamic tabs
//    after pinned tabs, and pinned tabs allow edge-split without same-strip reorder.
// 3. Left sidebar & Files: homebutton active, project row visual selection cleared without
//    erasing state.selected_project, Files targets Atlas's folder.
// 4. Split panes in Atlas: Chat + Inbox and Inbox + Memory side by side lay out with distinct
//    Clay scroll IDs and pass layout audit cleanly.
// 5. Opening & saving files from Atlas views: opens real Editor_Tab inside Atlas and Save_File
//    triggers atlas_after_file_tab_change().

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
auu_setup :: proc(t: ^testing.T, tag: string) -> (dir: string, proj_dir: string, proj_sess: u64) {
	context.allocator = runtime.heap_allocator()
	for _, tm in core.terms {
		core.term_free(tm)
		free(tm)
	}
	clear(&core.terms)
	core.inbox_drain()
	state^ = core.State{
		layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true, right_open = true},
	}
	menu_close()
	toast_clear()
	strip_scroll_reset()
	centre_reset()
	atlas_page.has_pending_tab = false
	core.platform = {quit = proc() {}}
	win_os = {set_clipboard = proc(s: string) {}}
	if !testing.expect(t, audit_ui(), "fonts") do return
	tmp := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if tmp == "" do tmp = "/tmp"
	dir = fmt.aprintf("%s/pd-auu-%s-%d", tmp, tag, time.now()._nsec % 1_000_000_000)
	proj_dir = fmt.aprintf("%s/proj", dir)
	atlas_dir := fmt.aprintf("%s/atlas", dir)
	_ = os.make_directory_all(proj_dir)
	_ = os.make_directory_all(atlas_dir)
	core.home_root = dir
	state.settings.home_dir = strings.clone(atlas_dir)
	core.window = window_hooks_app()
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")

	// Add a project + open project session with 2 tabs so switching to/from Atlas is real.
	r := core.run_command(core.Add_Project{cwd = proj_dir}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	pid := r.created_id
	state.selected_project = pid
	ps := core.Open_Session{id = core.new_id(), project_id = pid, cwd = strings.clone(core.fs_real(proj_dir)), title = strings.clone("Proj")}
	pt1 := core.Tab{id = core.new_id(), title = strings.clone("proj-pi"), kind = core.Pi_Tab{}, has_term = true, status = .Running}
	pt2 := core.Tab{id = core.new_id(), title = strings.clone("proj-sh"), kind = core.Shell_Tab{}, has_term = true, status = .Running}
	append(&ps.tabs, pt1, pt2)
	ps.active_tab = pt1.id
	core.session_panes_init(&ps)
	append(&state.open_sessions, ps)
	state.current_session = ps.id
	proj_sess = ps.id
	return
}

@(private = "file")
auu_teardown :: proc(dir: string) {
	for _, ed in editors do if ed != nil do editor_free(ed)
	clear(&editors)
	for _, x in core.terms do core.reader_stop_and_close(x)
	clear(&core.terms)
	core.inbox_drain()
	state.home_open = false
	state.settings.learning_paused = false
	state.settings.mods_paused = false
	atlas_page.tab = .Chat
	atlas_page.overview = {}
	core.home_root = ""
	strip_scroll_reset()
	centre_reset()
	if dir != "" do os.remove_all(dir)
}

@(test)
atlas_unified_top_tab_bar_and_switching :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old_win := core.window
	defer core.window = old_win
	dir, _, proj_sess := auu_setup(t, "topbar")
	defer auu_teardown(dir)
	if dir == "" do return

	// Start Atlas: switches current_session to Atlas, showing ONLY Atlas's 5 pinned tabs.
	r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, atlas_session_active(), "Atlas session active")
	hs := core.home_session()
	if !testing.expect(t, hs != nil && len(hs.tabs) == 5, "Atlas has 5 pinned tabs") do return
	testing.expect_value(t, state.current_session, hs.id)
	testing.expect_value(t, state.last_non_home_session, proj_sess)

	// Layout at 1600x820: all 5 pinned tabs drawn, no tabclose on any pinned tab, no divider yet.
	atlas_page.res[.Overview].loaded = true
	state.atlas_pending = 3
	atlas_page.last_atlas_pending = 3
	cmds := ui_layout(1600, AUDIT_H)
	for b in audit(cmds, "atlas topbar 1600", 1600) do testing.expectf(t, false, "%s", b)
	for i in u32(0) ..< 5 {
		testing.expectf(t, clay.GetElementData(clay.ID("tab", i)).found, "pinned Atlas tab %d drawn", i)
		testing.expectf(t, !clay.GetElementData(clay.ID("tabclose", i)).found, "pinned Atlas tab %d has no close button", i)
	}
	testing.expect(t, !clay.GetElementData(clay.ID("tab_pin_div")).found, "no divider when only pinned tabs exist")

	// Inbox badge: pending count shows "3"; when 0 and paused, shows "!".
	badge_txt, badge_err := atlas_inbox_tab_badge()
	testing.expect(t, badge_txt == "3" && !badge_err, "Inbox badge shows pending count 3")
	state.atlas_pending = 0
	atlas_page.last_atlas_pending = 0
	state.settings.learning_paused = true
	badge_txt2, _ := atlas_inbox_tab_badge()
	testing.expect_value(t, badge_txt2, "!")
	state.settings.learning_paused = false

	// Squeezed label shortening for long Atlas_View_Tab labels.
	_, lbl3_full, _ := tab_display_label(hs, hs.tabs[3], false)
	_, lbl3_sq, _ := tab_display_label(hs, hs.tabs[3], true)
	_, lbl4_full, _ := tab_display_label(hs, hs.tabs[4], false)
	_, lbl4_sq, _ := tab_display_label(hs, hs.tabs[4], true)
	testing.expect_value(t, lbl3_full, "Insights & Problems")
	testing.expect_value(t, lbl3_sq, "Insights")
	testing.expect_value(t, lbl4_full, "Activity & Audit")
	testing.expect_value(t, lbl4_sq, "Activity")

	// Add dynamic tabs (files + shells): divider appears and right-side toolbar buttons stay inside window!
	for i in 0 ..< 6 {
		f := fmt.tprintf("%s/atlas/note-%d.md", dir, i)
		_ = os.write_entire_file(f, transmute([]u8)string("# note\n"))
		or := core.run_command(core.Open_File{path = f, session = hs.id}, {kind = .UI})
		testing.expect(t, or.ok, or.error)
	}
	cmds_narrow := ui_layout(1280, 900)
	testing.expect(t, clay.GetElementData(clay.ID("tabs_scroll")).found, "tabs_scroll clip container drawn")
	testing.expect(t, clay.GetElementData(clay.ID("tab_pin_div")).found, "vertical divider drawn between pinned and dynamic tabs")
	testing.expect(t, clay.GetElementData(clay.ID("tabclose", 7)).found || clay.GetElementData(clay.ID("tab", 7)).found, "dynamic tab 7 drawn")
	// Right-side toolbar buttons (e.g. Settings / Toggle_Right) must remain inside the 1280px window.
	for btn_name in ([]string{"btn_settings", "btn_toggle_right"}) {
		if bd := clay.GetElementData(clay.ID(btn_name)); bd.found {
			testing.expectf(t, bd.boundingBox.x + bd.boundingBox.width <= 1281, "%s stays inside window (right=%.1f)", btn_name, bd.boundingBox.x + bd.boundingBox.width)
		}
	}
	_ = cmds_narrow

	// Switching back to the project session shows ONLY the project's 2 tabs (no Atlas tabs).
	fr := core.run_command(core.Focus_Session{session = proj_sess}, {kind = .UI})
	testing.expect(t, fr.ok, fr.error)
	testing.expect(t, !atlas_session_active(), "left Atlas when focusing project session")
	_ = ui_layout(1600, 900)
	testing.expect(t, clay.GetElementData(clay.ID("tab", 0)).found, "project tab 0 drawn")
	testing.expect(t, clay.GetElementData(clay.ID("tab", 1)).found, "project tab 1 drawn")
	testing.expect(t, !clay.GetElementData(clay.ID("tab", 2)).found, "no Atlas tabs leak into project tab strip")
}

@(test)
atlas_unified_close_drag_and_reopen :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old_win := core.window
	defer core.window = old_win
	dir, _, _ := auu_setup(t, "closedrag")
	defer auu_teardown(dir)
	if dir == "" do return

	r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	hs := core.home_session()
	if !testing.expect(t, hs != nil && len(hs.tabs) == 5, "Atlas initialized") do return

	// close_session is disabled on Atlas.
	testing.expect(t, !action_ok("close_session"), "close_session must be disabled on Atlas")

	// ⌘W / close_tab_click on pinned Chat and Inbox tabs are safe no-ops.
	testing.expect(t, !action_ok("close_tab"), "close_tab disabled on pinned Chat tab")
	close_tab_click(hs.tabs[0].id)
	close_tab_click(hs.tabs[1].id)
	core.inbox_drain()
	testing.expect(t, atlas_session_active(), "Atlas stays active after close_tab_click on pinned tabs")
	testing.expect_value(t, len(hs.tabs), 5)

	// Open a dynamic Editor_Tab in Atlas, close it via ⌘W (close_tab), and reopen via ⇧⌘T (reopen_tab).
	f := fmt.tprintf("%s/atlas/reopen.md", dir)
	_ = os.write_entire_file(f, transmute([]u8)string("# Reopen test\n"))
	or := core.run_command(core.Open_File{path = f, session = hs.id}, {kind = .UI})
	testing.expect(t, or.ok, or.error)
	testing.expect_value(t, len(hs.tabs), 6)
	testing.expect(t, action_ok("close_tab"), "close_tab enabled on dynamic tab in Atlas")

	closed_tabs_clear()
	action_run("close_tab")
	core.inbox_drain()
	closed_tabs_settle()
	testing.expect_value(t, len(hs.tabs), 5)
	testing.expect(t, atlas_session_active(), "Atlas remains active after closing dynamic tab")
	testing.expect(t, action_ok("reopen_closed_tab"), "reopen_closed_tab enabled after closing dynamic tab in Atlas")

	action_run("reopen_closed_tab")
	core.inbox_drain()
	testing.expect_value(t, len(hs.tabs), 6)

	// Drag-drop rules: dynamic tab drop in same strip clamps >= pinned_count; pinned tab refuses same-strip reorder
	// while still permitting edge split.
	dyn_tab := hs.tabs[5].id
	pinned_tab := hs.tabs[1].id
	dtabs := [6]Drop_Tab{
		{id = hs.tabs[0].id, rect = {0, 0, 60, 36}},
		{id = hs.tabs[1].id, rect = {60, 0, 60, 36}},
		{id = hs.tabs[2].id, rect = {120, 0, 60, 36}},
		{id = hs.tabs[3].id, rect = {180, 0, 80, 36}},
		{id = hs.tabs[4].id, rect = {260, 0, 80, 36}},
		{id = hs.tabs[5].id, rect = {340, 0, 100, 36}},
	}
	drop_panes := [1]Drop_Pane{{
		id           = hs.panes[0].id,
		zone         = {0, 40, 1000, 700},
		strip        = {0, 0, 1000, 40},
		tabs         = dtabs[:],
		pinned_count = 5,
		room         = {.Left = true, .Right = true, .Up = true, .Down = true},
	}}
	// Dragging dynamic tab to x=10 (before pinned Chat) clamps gap to 5 (first dynamic slot).
	d_dyn := tab_drop_at(Tab_Drop_Input{panes = drop_panes[:], tab = dyn_tab, is_pinned = false, from = hs.panes[0].id, from_count = 6, main = hs.tabs[0].id, edge_min = 60, edge_max = 180}, 10, 20)
	testing.expect_value(t, d_dyn.kind, Tab_Drop_Kind.Strip)
	testing.expect_value(t, d_dyn.gap, 5)

	// Dragging pinned tab within same strip is a noop (cannot reorder pinned tabs).
	d_pin_strip := tab_drop_at(Tab_Drop_Input{panes = drop_panes[:], tab = pinned_tab, is_pinned = true, from = hs.panes[0].id, from_count = 6, main = hs.tabs[0].id, edge_min = 60, edge_max = 180}, 300, 20)
	testing.expect(t, d_pin_strip.kind == .None || d_pin_strip.noop, "pinned tab cannot reorder inside its own strip")

	// Dragging pinned Atlas_View_Tab to right split edge returns .Edge (.Right)!
	d_pin_split := tab_drop_at(Tab_Drop_Input{panes = drop_panes[:], tab = pinned_tab, is_pinned = true, from = hs.panes[0].id, from_count = 6, main = hs.tabs[0].id, edge_min = 60, edge_max = 180}, 950, 350)
	testing.expect_value(t, d_pin_split.kind, Tab_Drop_Kind.Edge)
	testing.expect_value(t, d_pin_split.dir, core.Pane_Dir.Right)
}

@(test)
atlas_unified_left_sidebar_and_files :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old_win := core.window
	defer core.window = old_win
	dir, _, proj_sess := auu_setup(t, "sidebar")
	defer auu_teardown(dir)
	if dir == "" do return

	saved_sel := state.selected_project
	testing.expect(t, saved_sel != 0, "project selected before opening Atlas")

	r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	hs := core.home_session()
	if !testing.expect(t, hs != nil, "home session exists") do return

	// Opening Atlas preserves state.selected_project (for sidebar expand state), highlights homebutton,
	// and points Files sidebar + files_tree_is_session at Atlas's folder.
	testing.expect_value(t, state.selected_project, saved_sel)
	testing.expect_value(t, core.files_base(), core.fs_real(core.home_files_dir()))
	testing.expect(t, files_tree_is_session(hs), "Files tree matches Atlas folder")

	cmds := ui_layout(1600, AUDIT_H)
	for b in audit(cmds, "atlas sidebar", 1600) do testing.expectf(t, false, "%s", b)
	testing.expect(t, clay.GetElementData(clay.ID("homebutton")).found, "Atlas sidebar button drawn")
	testing.expect(t, clay.GetElementData(clay.ID("proj", 0)).found, "project row stays visible in sidebar")

	// Verify returning to project session restores Files base to the project folder.
	_ = core.run_command(core.Focus_Session{session = proj_sess}, {kind = .UI})
	testing.expect(t, !atlas_session_active(), "returned to project session")
	testing.expect(t, core.files_base() != core.fs_real(core.home_files_dir()), "Files base switched back to project")
}

@(test)
atlas_unified_split_panes_and_scroll_ids :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old_win := core.window
	defer core.window = old_win
	dir, _, _ := auu_setup(t, "splits")
	defer auu_teardown(dir)
	if dir == "" do return

	r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	hs := core.home_session()
	if !testing.expect(t, hs != nil && len(hs.tabs) == 5, "Atlas initialized") do return

	// Distinct Clay scroll IDs for every Atlas_View.
	testing.expect(t, atlas_scroll_id(.Inbox).id != atlas_scroll_id(.Memory).id, "distinct scroll IDs for Inbox vs Memory")
	testing.expect(t, atlas_scroll_id(.Insights).id != atlas_scroll_id(.History_Safety).id, "distinct scroll IDs for Insights vs History_Safety")

	// Split right to put Inbox in pane 1 while Chat stays in pane 0.
	inbox_tab := hs.tabs[1].id
	mem_tab := hs.tabs[2].id
	sr := core.run_command(core.Split_Pane{direction = .Right, tab_id = inbox_tab}, {kind = .UI})
	testing.expect(t, sr.ok, sr.error)
	testing.expect_value(t, len(hs.panes), 2)

	atlas_page_sync()
	cmds1 := ui_layout(1600, AUDIT_H)
	for b in audit(cmds1, "atlas split Chat+Inbox", 1600) do testing.expectf(t, false, "%s", b)
	testing.expect(t, clay.GetElementData(atlas_scroll_id(.Inbox)).found, "Inbox rendered in split pane")

	// Switch pane 0 to Memory so Inbox and Memory are BOTH rendered side-by-side simultaneously!
	_ = core.run_command(core.Focus_Tab{mem_tab}, {kind = .UI})
	atlas_page_sync()
	testing.expect(t, atlas_view_visible(.Memory) && atlas_view_visible(.Inbox), "both Memory and Inbox visible in split panes")
	cmds2 := ui_layout(1600, AUDIT_H)
	for b in audit(cmds2, "atlas split Memory+Inbox", 1600) do testing.expectf(t, false, "%s", b)
	d_mem := clay.GetElementData(clay.ID("atlas_view_pane", u32(core.Atlas_View.Memory)))
	d_inb := clay.GetElementData(clay.ID("atlas_view_pane", u32(core.Atlas_View.Inbox)))
	testing.expect(t, d_mem.found && d_inb.found, "both Atlas views laid out simultaneously")
	testing.expect(t, d_mem.boundingBox.x + d_mem.boundingBox.width <= d_inb.boundingBox.x + 1, "side-by-side Atlas panes do not overlap")
}

@(test)
atlas_unified_file_open_and_save_refresh :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old_win := core.window
	defer core.window = old_win
	dir, _, _ := auu_setup(t, "filesave")
	defer auu_teardown(dir)
	if dir == "" do return

	r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	hs := core.home_session()
	if !testing.expect(t, hs != nil, "Atlas initialized") do return

	mem_path := fmt.tprintf("%s/atlas/MEMORY.md", dir)
	_ = os.write_entire_file(mem_path, transmute([]u8)string("# Memory\n- initial\n"))

	// Clicking Quick_File opens MEMORY.md as a real Editor_Tab inside Atlas without leaving Atlas.
	atlas_page_open(.Memory)
	core.inbox_drain()
	atlas_page.res[.Overview].loaded = true
	atlas_page.overview.paths.memory_md = mem_path
	atlas_page_click({what = .Quick_File, idx = 1})
	core.inbox_drain()
	testing.expect(t, atlas_session_active(), "Atlas stays active after Quick_File")
	ed := active_editor()
	if !testing.expect(t, ed != nil, "MEMORY.md opened as standard Editor_Tab in Atlas") do return
	testing.expect_value(t, len(hs.tabs), 6)

	// Edit and save via core.Save_File -> writes to disk AND triggers atlas_after_file_tab_change()!
	ed_insert(ed, "- saved note\n", .Typing)
	testing.expect(t, editor_dirty(ed), "editor is dirty before save")
	atlas_page.res[.Overview].loaded = false
	atlas_page.res[.Instructions].loaded = false

	sr := core.run_command(core.Save_File{tab_id = ed.tab_id}, {kind = .UI})
	testing.expect(t, sr.ok, sr.error)
	testing.expect(t, !editor_dirty(ed), "editor is clean after Save_File")
	testing.expect(t, atlas_page.res[.Overview].loaded && atlas_page.res[.Instructions].loaded,
		"Save_File on an Atlas Editor_Tab triggers atlas_after_file_tab_change()")
}

@(test)
atlas_unified_files_focus_not_eaten_by_atlas_page_event :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old_win := core.window
	defer core.window = old_win
	dir, _, _ := auu_setup(t, "filesfocus")
	defer auu_teardown(dir)
	if dir == "" do return

	r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	hs := core.home_session()
	if !testing.expect(t, hs != nil && len(hs.tabs) >= 2, "Atlas initialized") do return
	// Focus Inbox view tab
	testing.expect(t, core.run_command(core.Focus_Tab{tab_id = hs.tabs[1].id}, {kind = .UI}).ok)
	atlas_page_sync()

	// When Files sidebar holds focus, atlas_page_event must NOT eat Down, Enter, or letter keys
	state.focus_widget = "files"
	defer state.focus_widget = ""
	ev_down := sapp.Event{type = .KEY_DOWN, key_code = .DOWN}
	ev_enter := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}
	ev_char := sapp.Event{type = .CHAR, char_code = 'a'}
	ev_paste := sapp.Event{type = .CLIPBOARD_PASTED}
	testing.expect(t, !atlas_page_event(&ev_down), "atlas_page_event must not eat DOWN when files has focus")
	testing.expect(t, !atlas_page_event(&ev_enter), "atlas_page_event must not eat ENTER when files has focus")
	testing.expect(t, !atlas_page_event(&ev_char), "atlas_page_event must not eat CHAR when files has focus")
	testing.expect(t, !atlas_page_event(&ev_paste), "atlas_page_event must not eat PASTE when files has focus")
}

@(test)
atlas_unified_tab_bar_readable_pinned_scroll_and_drag_clamp :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old_win := core.window
	defer core.window = old_win
	dir, _, _ := auu_setup(t, "tabscroll")
	defer auu_teardown(dir)
	if dir == "" do return

	r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	hs := core.home_session()
	if !testing.expect(t, hs != nil && len(hs.tabs) == 5, "Atlas initialized") do return

	// Open 8 dynamic tabs inside Atlas; the 8th dynamic tab (index 12) is active
	last_tab_id: u64
	for i in 0 ..< 8 {
		f := fmt.tprintf("%s/atlas/doc-%d.md", dir, i)
		_ = os.write_entire_file(f, transmute([]u8)string("# doc\n"))
		or := core.run_command(core.Open_File{path = f, session = hs.id}, {kind = .UI})
		testing.expect(t, or.ok, or.error)
		last_tab_id = or.created_id
	}
	testing.expect_value(t, hs.active_tab, last_tab_id)

	// At 1280px and 1000px with 8 dynamic tabs:
	// 1) With Chat focused (scrolled left), the 4 Atlas_View_Tabs collapse to icon-only with full
	//    hover tooltips + shortcuts while Chat keeps its label, and every pinned tab renders non-empty
	//    content (icon or text).
	// 2) With the 8th dynamic tab (index 12) focused, tabs_scroll auto-scrolls to keep it visible,
	//    panes_drag strip drop rect stays clamped inside tabs_scroll's right edge, and mouse wheel
	//    scrolls strip_scroll[pane_key].x smoothly.
	for win_w in ([]f32{1280, 1000}) {
		testing.expect(t, core.run_command(core.Focus_Tab{tab_id = hs.tabs[0].id}, {kind = .UI}).ok)
		cmds_left := ui_layout(win_w, 900)
		// Chat (index 0) keeps its "Chat" label while the 4 Atlas_View_Tabs (1..4) collapse to icon-only
		// with compact width and full tooltip + shortcut on hover.
		chat_tb := clay.GetElementData(clay.ID("tab", 0))
		if testing.expectf(t, chat_tb.found, "Chat tab found at %.0f", win_w) {
			has_chat_txt := false
			for ci in 0 ..< cmds_left.length {
				c := &cmds_left.internalArray[ci]
				if c.commandType != .Text || c.renderData.text.stringContents.length == 0 do continue
				cx := c.boundingBox.x + c.boundingBox.width / 2
				cy := c.boundingBox.y + c.boundingBox.height / 2
				if cx >= chat_tb.boundingBox.x - 1 && cx <= chat_tb.boundingBox.x + chat_tb.boundingBox.width + 1 &&
					cy >= chat_tb.boundingBox.y - 1 && cy <= chat_tb.boundingBox.y + chat_tb.boundingBox.height + 1 {
					has_chat_txt = true
					break
				}
			}
			testing.expectf(t, has_chat_txt, "Chat tab keeps its text label at %.0f (w=%.1f)", win_w, chat_tb.boundingBox.width)
		}
		for i in u32(1) ..< 5 {
			tb := clay.GetElementData(clay.ID("tab", i))
			if !testing.expectf(t, tb.found, "pinned Atlas view tab %d found at %.0f", i, win_w) do continue
			testing.expectf(t, tb.boundingBox.width > 0 && tb.boundingBox.width < 60, "pinned view tab %d collapses to compact icon-only width at %.0f (w=%.1f)", i, win_w, tb.boundingBox.width)
			tip_label, tip_keys := hit_tip(Hit_Tab(hs.tabs[i].id))
			av, _ := hs.tabs[i].kind.(core.Atlas_View_Tab)
			testing.expect_value(t, tip_label, core.atlas_view_title(av.view))
			testing.expect_value(t, tip_keys, fmt.tprintf("⌘%d", i + 1))
		}

		testing.expect(t, core.run_command(core.Focus_Tab{tab_id = last_tab_id}, {kind = .UI}).ok)
		_ = ui_layout(win_w, 900)
		sb := clay.GetElementData(clay.ID("tabs_scroll"))
		if !testing.expectf(t, sb.found && sb.boundingBox.width > 0, "tabs_scroll laid out at %.0f", win_w) do continue
		scroll_right := sb.boundingBox.x + sb.boundingBox.width

		// Active 8th dynamic tab (index 12) must be scrolled into tabs_scroll's visible bounds
		act_tb := clay.GetElementData(clay.ID("tab", 12))
		if testing.expectf(t, act_tb.found, "active tab 12 found at %.0f", win_w) {
			testing.expectf(t, act_tb.boundingBox.x >= sb.boundingBox.x - 1 && act_tb.boundingBox.x + act_tb.boundingBox.width <= scroll_right + 1,
				"active tab 12 (%.1f..%.1f) visible inside tabs_scroll (%.1f..%.1f) at %.0f",
				act_tb.boundingBox.x, act_tb.boundingBox.x + act_tb.boundingBox.width, sb.boundingBox.x, scroll_right, win_w)
		}

		// panes_drag strip drop rect must stay clamped inside tabs_scroll's right edge
		inp := tab_drop_input(hs, last_tab_id)
		if testing.expect(t, len(inp.panes) == 1, "single pane") {
			st := inp.panes[0].strip
			testing.expectf(t, st.x + st.z <= scroll_right + 1,
				"panes_drag strip right (%.1f) <= tabs_scroll right (%.1f) at %.0f", st.x + st.z, scroll_right, win_w)
		}

		// Mouse wheel over tabs_scroll scrolls strip_scroll smoothly
		skey := strip_scroll_key(hs, nil)
		before_x := strip_scroll[skey].x
		testing.expectf(t, before_x > 0, "strip_scroll auto-scrolled to show active 8th dynamic tab at %.0f (x=%.1f)", win_w, before_x)
		wheel := sapp.Event{
			type     = .MOUSE_SCROLL,
			mouse_x  = sb.boundingBox.x + sb.boundingBox.width / 2,
			mouse_y  = sb.boundingBox.y + sb.boundingBox.height / 2,
			scroll_y = 2, // positive scroll_y scrolls back left (reduces scroll x)
		}
		testing.expectf(t, tabs_scroll_event(&wheel), "tabs_scroll_event consumes wheel over tabs_scroll at %.0f", win_w)
		testing.expectf(t, strip_scroll[skey].x < before_x, "wheel scrolled strip_scroll.x from %.1f to %.1f at %.0f", before_x, strip_scroll[skey].x, win_w)
	}
}

@(test)
atlas_unified_narrow_split_pane_icon_only_and_plus_visible :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old_win := core.window
	defer core.window = old_win
	dir, _, _ := auu_setup(t, "narrowsplit")
	defer auu_teardown(dir)
	if dir == "" do return

	r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	hs := core.home_session()
	if !testing.expect(t, hs != nil && len(hs.tabs) == 5, "Atlas initialized") do return

	// Open 4 dynamic tabs in pane 0, then split right with a 5th dynamic tab so pane 0 keeps
	// all 5 pinned tabs + 4 dynamic tabs in a ~380px split pane (1280px with both sidebars open).
	dyn_ids: [5]u64
	for i in 0 ..< 5 {
		f := fmt.tprintf("%s/atlas/split-%d.md", dir, i)
		_ = os.write_entire_file(f, transmute([]u8)string("# split\n"))
		or := core.run_command(core.Open_File{path = f, session = hs.id}, {kind = .UI})
		testing.expect(t, or.ok, or.error)
		dyn_ids[i] = or.created_id
	}
	sr := core.run_command(core.Split_Pane{direction = .Right, tab_id = dyn_ids[4]}, {kind = .UI})
	testing.expectf(t, sr.ok, "split right: %s", sr.error)
	p0 := &hs.panes[0]

	// Focus last dynamic tab in pane 0 and lay out at 1280x820 with both sidebars open
	testing.expect(t, core.run_command(core.Focus_Tab{tab_id = dyn_ids[3]}, {kind = .UI}).ok)
	cmds := ui_layout(1280, AUDIT_H)
	ui_pane_rects(hs)
	for b in audit(cmds, "atlas narrow split 1280", 1280) do testing.expectf(t, false, "%s", b)

	// 1) All 4 Atlas_View_Tabs in pane 0 collapsed cleanly to icon-only with compact width
	for i in u32(1) ..< 5 {
		tb := clay.GetElementData(clay.ID("tab", i))
		testing.expectf(t, tb.found && tb.boundingBox.width < 60, "split pane pinned view tab %d collapsed to icon-only (w=%.1f)", i, tb.boundingBox.width)
	}

	// 2) pane_new (+) stays completely inside pane_strip and is hittable/clickable
	ps_box := clay.GetElementData(pid(p0, "pane_strip")).boundingBox
	pn_data := clay.GetElementData(pid(p0, "pane_new"))
	if testing.expect(t, pn_data.found, "pane_new laid out in narrow split pane") {
		nb := pn_data.boundingBox
		testing.expectf(t, nb.x >= ps_box.x - 0.5 && nb.x + nb.width <= ps_box.x + ps_box.width + 0.5,
			"pane_new (%.1f..%.1f) stays inside pane_strip (%.1f..%.1f)", nb.x, nb.x + nb.width, ps_box.x, ps_box.x + ps_box.width)
		app.pointer = {nb.x + nb.width / 2, nb.y + nb.height / 2}
		clay.SetPointerState(app.pointer, false)
		_ = ui_layout(1280, AUDIT_H)
		testing.expect_value(t, ui_hit(), Hit(Hit_Pane_New(p0.id)))
	}

	// 3) pane_tabs_scroll auto-scrolled to show active dynamic tab and responds to wheel scroll
	psb := clay.GetElementData(pid(p0, "pane_tabs_scroll"))
	if testing.expect(t, psb.found && psb.boundingBox.width > 0, "pane_tabs_scroll laid out") {
		before_x := strip_scroll[p0.id].x
		testing.expectf(t, before_x > 0, "pane_tabs_scroll auto-scrolled to dynamic tab (x=%.1f)", before_x)
		wheel := sapp.Event{
			type     = .MOUSE_SCROLL,
			mouse_x  = psb.boundingBox.x + psb.boundingBox.width / 2,
			mouse_y  = psb.boundingBox.y + psb.boundingBox.height / 2,
			scroll_y = 2,
		}
		testing.expect(t, tabs_scroll_event(&wheel), "wheel scrolls split pane_tabs_scroll")
		testing.expectf(t, strip_scroll[p0.id].x < before_x, "pane_tabs_scroll scrolled from %.1f to %.1f", before_x, strip_scroll[p0.id].x)
	}
}

@(test)
atlas_unified_mid_drag_wheel_scroll_drop_index :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old_win := core.window
	defer core.window = old_win
	defer tab_drag = {}
	dir, _, _ := auu_setup(t, "middragscroll")
	defer auu_teardown(dir)
	if dir == "" do return

	r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	hs := core.home_session()
	if !testing.expect(t, hs != nil && len(hs.tabs) == 5, "Atlas initialized") do return

	// Open 8 dynamic tabs (indices 5..12) so the top bar overflows at 1000px.
	dyn_ids: [8]u64
	for i in 0 ..< 8 {
		f := fmt.tprintf("%s/atlas/drag-%d.md", dir, i)
		_ = os.write_entire_file(f, transmute([]u8)string("# drag\n"))
		or := core.run_command(core.Open_File{path = f, session = hs.id}, {kind = .UI})
		testing.expect(t, or.ok, or.error)
		dyn_ids[i] = or.created_id
	}

	// Focus dyn_ids[0] (index 5) so it is visible on screen at the left side of dynamic tabs.
	testing.expect(t, core.run_command(core.Focus_Tab{tab_id = dyn_ids[0]}, {kind = .UI}).ok)
	_ = ui_layout(1000, 900)
	ui_pane_rects(hs)

	// Start dragging dyn_ids[0] (index 5)
	sb := clay.GetElementData(clay.ID("tabs_scroll")).boundingBox
	t7 := clay.GetElementData(clay.ID("tab", 5)).boundingBox
	start_x, start_y := t7.x + t7.width / 2, t7.y + t7.height / 2
	tab_drag_arm(dyn_ids[0], start_x, start_y)
	tab_drag_move(sb.x + sb.width - 20, sb.y + sb.height / 2)
	testing.expect(t, tab_dragging(), "drag started")

	// Wheel-scroll RIGHT repeatedly while dragging until dyn_ids[0] (tab 5) scrolls completely
	// off the LEFT edge of tabs_scroll!
	skey := strip_scroll_key(hs, nil)
	for _ in 0 ..< 30 {
		wheel := sapp.Event{
			type     = .MOUSE_SCROLL,
			mouse_x  = sb.x + sb.width / 2,
			mouse_y  = sb.y + sb.height / 2,
			scroll_y = -4, // scroll right (increases scroll x)
		}
		if !tabs_scroll_event(&wheel) do break
		_ = ui_layout(1000, 900)
		if clay.GetElementData(clay.ID("tab", 5)).boundingBox.x + clay.GetElementData(clay.ID("tab", 5)).boundingBox.width < sb.x do break
	}
	// keep scrolling to the strip's end so the last dynamic tabs are fully visible
	for _ in 0 ..< 30 {
		before := strip_scroll[skey].x
		wheel := sapp.Event{type = .MOUSE_SCROLL, mouse_x = sb.x + sb.width / 2, mouse_y = sb.y + sb.height / 2, scroll_y = -4}
		if !tabs_scroll_event(&wheel) do break
		_ = ui_layout(1000, 900)
		if strip_scroll[skey].x <= before do break
	}
	t7_after := clay.GetElementData(clay.ID("tab", 5)).boundingBox
	testing.expectf(t, t7_after.x + t7_after.width < sb.x, "dragged tab 5 scrolled past left edge of tabs_scroll (tab_right=%.1f < scroll_left=%.1f, scroll_x=%.1f)", t7_after.x + t7_after.width, sb.x, strip_scroll[skey].x)

	// Hover right half of tab 11 (dyn_ids[6], before last tab 12): gap should be 12, index = 11 (exact, zero off-by-one!)
	t13 := clay.GetElementData(clay.ID("tab", 11)).boundingBox
	drop_x := min(t13.x + t13.width * 0.75, sb.x + sb.width - 4)
	drop_y := sb.y + sb.height / 2
	tab_drag_move(drop_x, drop_y)
	testing.expect_value(t, tab_drag.drop.kind, Tab_Drop_Kind.Strip)
	testing.expect_value(t, tab_drag.drop.gap, 12)
	testing.expect_value(t, tab_drag.drop.index, 11)

	// Releasing drops dyn_ids[0] at exact index 11 (between dyn_ids[6] and dyn_ids[7])!
	testing.expect(t, tab_drag_release(drop_x, drop_y), "drag release")
	core.inbox_drain()
	_, _, new_idx := core.find_tab(dyn_ids[0])
	testing.expect_value(t, new_idx, 11)
}

@(test)
atlas_unified_save_unrelated_file_preserves_pickers :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old_win := core.window
	defer core.window = old_win
	dir, _, _ := auu_setup(t, "scope")
	defer auu_teardown(dir)
	if dir == "" do return

	r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	hs := core.home_session()
	if !testing.expect(t, hs != nil, "Atlas initialized") do return

	// 1. Unrelated file inside notes/scratch.md
	notes_dir := fmt.tprintf("%s/atlas/notes", dir)
	_ = os.make_directory_all(notes_dir)
	scratch := fmt.tprintf("%s/scratch.md", notes_dir)
	_ = os.write_entire_file(scratch, transmute([]u8)string("# scratch\n"))

	or1 := core.run_command(core.Open_File{path = scratch, session = hs.id}, {kind = .UI})
	testing.expect(t, or1.ok, or1.error)
	ed1 := editor_of(or1.created_id)
	if !testing.expect(t, ed1 != nil, "scratch editor opened") do return

	atlas_page.skill_picker.mode = .Deckhand_Skill
	atlas_adopt_confirm_set("test-adopt", "/tmp/src", "/tmp/dst", false, false)
	atlas_page.res[.Overview].loaded = false
	defer {
		atlas_skill_picker_clear()
		atlas_drawer_clear()
	}

	ed_insert(ed1, "edit\n", .Typing)
	sr1 := core.run_command(core.Save_File{tab_id = ed1.tab_id}, {kind = .UI})
	testing.expect(t, sr1.ok, sr1.error)
	testing.expect(t, atlas_page.skill_picker.mode == .Deckhand_Skill, "saving unrelated note must not clear skill_picker")
	_, adopt_still_open := atlas_page.drawer.(Atlas_Drawer_Adopt_Restore)
	testing.expect(t, adopt_still_open, "saving unrelated note must not clear adopt_confirm")
	testing.expect(t, !atlas_page.res[.Overview].loaded, "saving unrelated note must not trigger atlas_after_file_tab_change")

	// 2. Managed Atlas file memory/USER.md DOES trigger reload
	mem_dir := fmt.tprintf("%s/atlas/memory", dir)
	_ = os.make_directory_all(mem_dir)
	user_md := fmt.tprintf("%s/USER.md", mem_dir)
	_ = os.write_entire_file(user_md, transmute([]u8)string("# User\n"))

	or2 := core.run_command(core.Open_File{path = user_md, session = hs.id}, {kind = .UI})
	testing.expect(t, or2.ok, or2.error)
	ed2 := editor_of(or2.created_id)
	if !testing.expect(t, ed2 != nil, "USER.md editor opened") do return

	ed_insert(ed2, "- pref\n", .Typing)
	sr2 := core.run_command(core.Save_File{tab_id = ed2.tab_id}, {kind = .UI})
	testing.expect(t, sr2.ok, sr2.error)
	testing.expect(t, atlas_page.skill_picker.mode == .None, "saving memory/USER.md clears skill_picker")
	testing.expect(t, atlas_page.res[.Overview].loaded, "saving memory/USER.md triggers atlas_after_file_tab_change")
}

@(test)
atlas_unified_browser_focus_blurs_on_atlas_open :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old_win := core.window
	defer core.window = old_win
	dir, _, proj_sess := auu_setup(t, "brfocus")
	defer auu_teardown(dir)
	if dir == "" do return

	ps := core.find_session(proj_sess)
	if !testing.expect(t, ps != nil, "project session exists") do return
	br_id := core.new_id()
	bt := core.Tab{id = br_id, kind = core.Browser_Tab{url = strings.clone("https://example.com")}, title = strings.clone("Example"), status = .Running, pane = ps.panes[0].id}
	append(&ps.tabs, bt)
	core.session_show_tab(ps, br_id)
	br := new(Browser)
	br.tab_id = br_id
	br.focused = true
	browsers[br_id] = br
	defer {
		delete_key(&browsers, br_id)
		free(br)
	}

	testing.expect(t, browser_wants_keys(br), "browser has keys while project browser tab is focused")
	testing.expect(t, core.run_command(core.Set_Home{open = true}, {kind = .UI}).ok)
	testing.expect(t, !browser_wants_keys(br), "browser loses keys when switching to Atlas")
	testing.expect(t, !core.tab_on_screen(br_id), "project browser tab is hidden when Atlas is active")

	// Returning from Atlas restores browser keyboard focus
	testing.expect(t, core.run_command(core.Set_Home{open = false}, {kind = .UI}).ok)
	testing.expect(t, browser_wants_keys(br), "browser regains keys when leaving Atlas back to project session")
}
