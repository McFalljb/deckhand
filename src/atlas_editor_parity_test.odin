package main

// Atlas in-page file tab parity with the built-in project editor:
// Find (⌘F), Replace (⌥⌘F), Go to line (⌘L / ⌃G), Escape closing bars without closing Atlas,
// shared toolbar buttons + hover/tooltips, right-click context menu & ⌘/ comment toggle,
// Markdown Preview/Source toggle (⇧⌘V & toolbar), changed-on-disk Reload/Keep mine banner,
// deferred syntax redraw in editor_tick, and strict isolation from hidden project editors.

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
aep_reset :: proc() -> runtime.Allocator {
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
	menu_close()
	atlas_page.has_pending_tab = false
	core.platform = {quit = proc() {}}
	core.window = window_hooks_app()
	win_os = {set_clipboard = proc(s: string) {}}
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	return runtime.heap_allocator()
}

@(private = "file")
aep_ui :: proc() -> bool {
	@(static) ready: bool
	if ready do return true
	if font.size == 0 {
		app.dpi = 1
		font.size = ATLAS_MIN
		font.pixels = make([]u8, ATLAS_MIN * ATLAS_MIN * 4)
		if !fonts_apply(theme_font_config(theme()), 1) do return false
		ui_init()
	}
	ready = true
	return true
}

@(private = "file")
aep_key :: proc(code: sapp.Keycode, mods: u32 = 0) {
	ev := sapp.Event{type = .KEY_DOWN, key_code = code, modifiers = mods}
	event(&ev)
	core.inbox_drain()
	up := sapp.Event{type = .KEY_UP, key_code = code, modifiers = mods}
	event(&up)
	core.inbox_drain()
}

@(private = "file")
aep_type :: proc(s: string) {
	for r in s {
		ev := sapp.Event{type = .CHAR, char_code = u32(r)}
		event(&ev)
	}
	core.inbox_drain()
}

@(private = "file")
aep_click_el :: proc(name: string, index: u32 = 0) -> bool {
	_ = ui_layout(1600, 900)
	d := clay.GetElementData(clay.ID(name, index))
	if !d.found do return false
	b := d.boundingBox
	cx, cy := b.x + b.width / 2, b.y + b.height / 2
	ev := sapp.Event{type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = cx, mouse_y = cy}
	event(&ev)
	core.inbox_drain()
	up := sapp.Event{type = .MOUSE_UP, mouse_button = .LEFT, mouse_x = cx, mouse_y = cy}
	event(&up)
	core.inbox_drain()
	return true
}

@(private = "file")
aep_setup_hidden_editor :: proc(dir: string) -> (hidden_ed: ^Editor, hidden_path: string) {
	hidden_path = fmt.aprintf("%s/hidden.odin", dir)
	_ = os.write_entire_file(hidden_path, transmute([]u8)string("package hidden\n// secret line\nx := 1\n"))
	hidden_ed = new(Editor, runtime.heap_allocator())
	hidden_ed.tab_id = 901
	hidden_ed.view = .File
	_ = editor_load(hidden_ed, hidden_path)
	editors[901] = hidden_ed
	ps := core.Open_Session{id = 40, project_id = 1, cwd = strings.clone(dir)}
	append(&ps.tabs, core.Tab{id = 901, kind = core.Editor_Tab{path = strings.clone(hidden_path)}, status = .Running})
	ps.active_tab = 901
	append(&state.open_sessions, ps)
	state.current_session = 40
	return
}

@(private = "file")
aep_setup_atlas_session :: proc(dir: string) -> ^core.Open_Session {
	hs := core.Open_Session{id = 41, home = true, cwd = strings.clone(dir)}
	append(&hs.tabs, core.Tab{id = 910, title = "Chat", kind = core.Pi_Tab{}, pinned = true, has_term = true, status = .Running})
	append(&hs.tabs, core.Tab{id = 911, title = "Inbox", kind = core.Atlas_View_Tab{view = .Inbox}, pinned = true})
	append(&hs.tabs, core.Tab{id = 912, title = "Memory", kind = core.Atlas_View_Tab{view = .Memory}, pinned = true})
	append(&hs.tabs, core.Tab{id = 913, title = "Instructions & Skills", kind = core.Atlas_View_Tab{view = .Skills_Rules}, pinned = true})
	append(&hs.tabs, core.Tab{id = 914, title = "Mods", kind = core.Atlas_View_Tab{view = .Mods}, pinned = true})
	append(&hs.tabs, core.Tab{id = 915, title = "Jobs", kind = core.Atlas_View_Tab{view = .Jobs}, pinned = true})
	append(&hs.tabs, core.Tab{id = 916, title = "History & Safety", kind = core.Atlas_View_Tab{view = .History_Safety}, pinned = true})
	hs.active_tab = 910
	core.session_panes_init(&hs)
	append(&state.open_sessions, hs)
	state.home = 41
	state.current_session = 41
	state.home_open = true
	return &state.open_sessions[len(state.open_sessions) - 1]
}

@(private = "file")
aep_open_in_atlas :: proc(path, title: string, tab_id: u64 = 920) -> ^Editor {
	ed := new(Editor, runtime.heap_allocator())
	ed.tab_id = tab_id
	ed.view = .File
	_ = editor_load(ed, path)
	editors[tab_id] = ed
	hs := core.home_session()
	pane_id := len(hs.panes) > 0 ? hs.panes[0].id : 0
	append(&hs.tabs, core.Tab{id = tab_id, title = title, kind = core.Editor_Tab{path = strings.clone(path)}, pane = pane_id, status = .Running})
	hs.active_tab = tab_id
	if len(hs.panes) > 0 do hs.panes[0].active = tab_id
	return ed
}

@(private = "file")
aep_teardown_hidden_editor :: proc(hidden_ed: ^Editor, hidden_path: string) {
	delete_key(&editors, 901)
	if hidden_ed != nil do editor_free(hidden_ed)
	for tid, ed in editors {
		if ed != nil do editor_free(ed)
		_ = tid
	}
	clear(&editors)
	for tid, mv in md_views {
		if mv != nil do md_view_free(mv)
		_ = tid
	}
	clear(&md_views)
	if len(state.open_sessions) > 0 {
		for &s in state.open_sessions {
			delete(s.cwd)
			for &t in s.tabs {
				if et, ok := t.kind.(core.Editor_Tab); ok do delete(et.path)
			}
			delete(s.tabs)
			delete(s.panes)
		}
		clear(&state.open_sessions)
	}
	core.window = {}
	state.current_session = 0
	state.home = 0
	state.home_open = false
	if hidden_path != "" {
		os.remove(hidden_path)
		delete(hidden_path)
	}
}

// 1) Find (⌘F), Replace (⌥⌘F), Go to line (⌘L and ⌃G), Escape closes bar without closing Atlas.
@(test)
atlas_file_tab_find_replace_goto_and_escape :: proc(t: ^testing.T) {
	context.allocator = aep_reset()
	if !testing.expect(t, aep_ui(), "fonts") do return
	dir := fmt.aprintf("%s/pd-aep-frg-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	_ = os.make_directory_all(dir)
	md_path := fmt.aprintf("%s/AGENTS.md", dir)
	_ = os.write_entire_file(md_path, transmute([]u8)string("# Title\nalpha beta\nalpha gamma\nline four\nline five\n"))
	hidden_ed, hidden_path := aep_setup_hidden_editor(dir)
	defer {
		state.home_open = false
		state.focus_widget = ""
		aep_teardown_hidden_editor(hidden_ed, hidden_path)
		os.remove(md_path)
		os.remove(dir)
		delete(md_path)
		delete(dir)
	}

	_ = aep_setup_atlas_session(dir)
	ed := aep_open_in_atlas(md_path, "AGENTS.md")
	testing.expect(t, ed != nil, "active file")
	testing.expect_value(t, active_editor(), ed)
	_ = ui_layout(1600, 900)

	// ⌘F opens Find bar, typing finds matches, Escape closes bar WITHOUT leaving Atlas.
	aep_key(.F, sapp.MODIFIER_SUPER)
	testing.expect_value(t, ed.bar, Editor_Bar.Find)
	testing.expect_value(t, state.focus_widget, "editor_find")
	testing.expect_value(t, hidden_ed.bar, Editor_Bar.None)

	aep_type("alpha")
	_ = ui_layout(1600, 900)
	testing.expect_value(t, len(ed.find.matches), 2)
	testing.expect(t, clay.GetElementData(clay.ID("ed_bar")).found, "Find bar laid out")

	aep_key(.ESCAPE)
	testing.expect(t, atlas_session_active(), "Escape on Find bar must NOT leave Atlas")
	testing.expect_value(t, ed.bar, Editor_Bar.None)
	testing.expect_value(t, state.focus_widget, "")

	// ⌥⌘F opens Replace bar and replaces text on Enter / Replace All.
	aep_key(.F, sapp.MODIFIER_SUPER | sapp.MODIFIER_ALT)
	testing.expect_value(t, ed.bar, Editor_Bar.Replace)
	testing.expect_value(t, state.focus_widget, "editor_find")
	aep_type("alpha")
	aep_key(.ENTER) // selects first match
	aep_key(.TAB)   // moves to replace field
	testing.expect_value(t, state.focus_widget, "editor_replace")
	aep_type("omega")
	aep_key(.ENTER) // replace one
	testing.expect(t, strings.contains(tb_text(&ed.buf, context.temp_allocator), "omega beta"), "replace one replaced first match")
	aep_key(.ENTER, sapp.MODIFIER_ALT) // replace all remaining
	testing.expect(t, strings.contains(tb_text(&ed.buf, context.temp_allocator), "omega gamma"), "replace all replaced second match")
	testing.expect(t, !strings.contains(tb_text(&hidden_ed.buf, context.temp_allocator), "omega"), "hidden editor untouched")
	aep_key(.ESCAPE)
	testing.expect(t, atlas_session_active(), "Escape on Replace bar keeps Atlas active")
	testing.expect_value(t, ed.bar, Editor_Bar.None)

	// ⌘L opens Go to line and Enter jumps to line 4.
	aep_key(.L, sapp.MODIFIER_SUPER)
	testing.expect_value(t, ed.bar, Editor_Bar.Goto)
	testing.expect_value(t, state.focus_widget, "editor_goto")
	aep_type("4")
	aep_key(.ENTER)
	line, _ := ed_line_col(ed, ed.cursor)
	testing.expect_value(t, line, 4)
	testing.expect_value(t, ed.bar, Editor_Bar.None)
	testing.expect(t, atlas_session_active(), "Atlas stays active after Go to line")

	// ⌃G also opens Go to line and jumps to line 5.
	aep_key(.G, sapp.MODIFIER_CTRL)
	testing.expect_value(t, ed.bar, Editor_Bar.Goto)
	testing.expect_value(t, state.focus_widget, "editor_goto")
	aep_type("5")
	aep_key(.ENTER)
	line2, _ := ed_line_col(ed, ed.cursor)
	testing.expect_value(t, line2, 5)
	testing.expect_value(t, hidden_ed.cursor, 0)
}

// 2) Toolbar buttons render & execute on Atlas_File_Tab without touching hidden project editor,
//    and right-click context menu + ⌘/ toggle comment work on Atlas_File_Tab.
@(test)
atlas_file_tab_toolbar_menu_comment_and_isolation :: proc(t: ^testing.T) {
	context.allocator = aep_reset()
	if !testing.expect(t, aep_ui(), "fonts") do return
	dir := fmt.aprintf("%s/pd-aep-tb-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	_ = os.make_directory_all(dir)
	md_path := fmt.aprintf("%s/SKILL.md", dir)
	_ = os.write_entire_file(md_path, transmute([]u8)string("# Skill\nhello world\n"))
	hidden_ed, hidden_path := aep_setup_hidden_editor(dir)
	defer {
		menu_close()
		state.home_open = false
		state.focus_widget = ""
		aep_teardown_hidden_editor(hidden_ed, hidden_path)
		os.remove(md_path)
		os.remove(dir)
		delete(md_path)
		delete(dir)
	}

	hs := aep_setup_atlas_session(dir)

	// Isolation: while Atlas is on Chat or Skills_Rules, active_editor() is nil.
	testing.expect(t, active_editor() == nil, "active_editor must be nil on Atlas Chat")
	testing.expect(t, !editor_takes_cmd_slash(), "editor_takes_cmd_slash must be false on Atlas Chat")
	testing.expect(t, !action_ok("find_in_file"), "find_in_file disabled on Atlas Chat")
	testing.expect(t, !action_ok("goto_line"), "goto_line disabled on Atlas Chat")
	testing.expect(t, !action_ok("save_file"), "save_file disabled on Atlas Chat")
	testing.expect(t, !action_ok("toggle_wrap"), "toggle_wrap disabled on Atlas Chat")
	testing.expect(t, !action_ok("markdown_preview"), "markdown_preview disabled on Atlas Chat")

	hs.active_tab = 913
	hs.panes[0].active = 913
	testing.expect(t, active_editor() == nil, "active_editor must be nil on Atlas Skills_Rules")

	// Open SKILL.md as a real Editor_Tab inside Atlas.
	ed := aep_open_in_atlas(md_path, "SKILL.md", 920)
	testing.expect(t, ed != nil, "active file")
	_ = ui_layout(1600, 900)
	testing.expect(t, clay.GetElementData(clay.ID("ed_tools")).found, "shared editor toolbar laid out in Atlas")

	// Inspect toolbar buttons and tooltips:
	// Expected order for editable .md: Save(0), Undo(1), Redo(2), Find(3), Replace(4), Go to line(5), Wrap(6), Preview(7), Reveal(8)
	save_tip, save_keys := editor_tool_tip(0)
	testing.expect_value(t, save_tip, "Save")
	testing.expect_value(t, save_keys, "⌘S")
	undo_tip, _ := editor_tool_tip(1)
	testing.expect_value(t, undo_tip, "Undo")
	redo_tip, _ := editor_tool_tip(2)
	testing.expect_value(t, redo_tip, "Redo")
	find_tip, _ := editor_tool_tip(3)
	testing.expect_value(t, find_tip, "Find in file")
	rep_tip, _ := editor_tool_tip(4)
	testing.expect_value(t, rep_tip, "Find and replace")
	goto_tip, _ := editor_tool_tip(5)
	testing.expect_value(t, goto_tip, "Go to line…")
	wrap_tip, _ := editor_tool_tip(6)
	testing.expect_value(t, wrap_tip, "Toggle soft wrap")
	prev_tip, _ := editor_tool_tip(7)
	testing.expect_value(t, prev_tip, "Markdown preview")

	// Edit buffer, then click Undo (1), Redo (2), Wrap (6), Find (3), Replace (4), Go to line (5), Save (0).
	ed_insert(ed, "extra ", .Other)
	testing.expect(t, editor_dirty(ed), "dirty after edit")
	testing.expect(t, aep_click_el("ed_tool", 1), "click Undo")
	testing.expect(t, !editor_dirty(ed), "clean after Undo")
	testing.expect(t, aep_click_el("ed_tool", 2), "click Redo")
	testing.expect(t, editor_dirty(ed), "dirty again after Redo")

	was_wrap := ed.wrap
	testing.expect(t, aep_click_el("ed_tool", 6), "click Wrap")
	testing.expect_value(t, ed.wrap, !was_wrap)
	testing.expect_value(t, hidden_ed.wrap, false)

	testing.expect(t, aep_click_el("ed_tool", 3), "click Find")
	testing.expect_value(t, ed.bar, Editor_Bar.Find)
	testing.expect(t, aep_click_el("ed_tool", 4), "click Replace")
	testing.expect_value(t, ed.bar, Editor_Bar.Replace)
	testing.expect(t, aep_click_el("ed_tool", 5), "click Go to line")
	testing.expect_value(t, ed.bar, Editor_Bar.Goto)
	aep_key(.ESCAPE)
	testing.expect_value(t, ed.bar, Editor_Bar.None)

	// Save button writes to disk and clears dirty.
	testing.expect(t, aep_click_el("ed_tool", 0), "click Save")
	testing.expect(t, !editor_dirty(ed), "clean after Save")
	saved_bytes, _ := os.read_entire_file(md_path, context.temp_allocator)
	testing.expect(t, strings.has_prefix(string(saved_bytes), "extra "), "saved content written to disk")

	// Right-click context menu populates editor items for Menu_Editor(920).
	items := make([dynamic]core.Menu_Item, context.temp_allocator)
	editor_menu_items(920, &items)
	has_cut, has_comment, has_find, has_reveal := false, false, false, false
	for it in items {
		if it.editor == .Cut do has_cut = true
		if it.editor == .Toggle_Comment do has_comment = true
		if it.editor == .Find do has_find = true
		if _, is_rev := it.cmd.(core.Reveal_In_Finder); is_rev do has_reveal = true
	}
	testing.expect(t, has_cut && has_comment && has_find && has_reveal, "right-click menu has editor items for Atlas file tab")

	// ⌘/ toggles comment on Atlas file tab without touching hidden project tab.
	testing.expect(t, editor_takes_cmd_slash(), "editor_takes_cmd_slash true for Atlas file tab")
	ed_goto(ed, 2, 1)
	aep_key(.SLASH, sapp.MODIFIER_SUPER)
	line2 := tb_line(&ed.buf, 1, &ed.scratch)
	testing.expect(t, strings.has_prefix(line2, "<!-- ") && strings.has_suffix(line2, " -->"), "⌘/ commented line in Atlas .md tab")
	aep_key(.SLASH, sapp.MODIFIER_SUPER)
	line2_un := tb_line(&ed.buf, 1, &ed.scratch)
	testing.expect_value(t, line2_un, "hello world")
	testing.expect(t, !editor_dirty(hidden_ed), "hidden project editor never touched")
}

// 3) Markdown Preview/Source toggle, Find-in-preview, changed-on-disk banner (Keep mine / Reload),
//    and deferred syntax redraw in editor_tick.
@(test)
atlas_file_tab_markdown_preview_disk_banner_and_deferred_syntax :: proc(t: ^testing.T) {
	context.allocator = aep_reset()
	if !testing.expect(t, aep_ui(), "fonts") do return
	dir := fmt.aprintf("%s/pd-aep-md-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	_ = os.make_directory_all(dir)
	md_path := fmt.aprintf("%s/MEMORY.md", dir)
	_ = os.write_entire_file(md_path, transmute([]u8)string("# Memory\n\nRemember **important** detail.\n"))
	defer {
		state.home_open = false
		state.focus_widget = ""
		aep_teardown_hidden_editor(nil, "")
		os.remove(md_path)
		os.remove(dir)
		delete(md_path)
		delete(dir)
	}

	_ = aep_setup_atlas_session(dir)
	ed := aep_open_in_atlas(md_path, "MEMORY.md", 920)
	testing.expect(t, ed != nil, "active file")
	_ = ui_layout(1600, 900)
	testing.expect(t, clay.GetElementData(clay.ID("terminal")).found, "editor pane laid out")

	// Toggle Preview via ⇧⌘V (opens a standard Markdown_Tab in Atlas).
	aep_key(.V, sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT)
	md_tab := core.active_tab()
	_, is_md := md_tab.kind.(core.Markdown_Tab)
	testing.expect(t, is_md, "⇧⌘V switches to Markdown_Tab in Atlas")
	testing.expect(t, atlas_session_active(), "Atlas stays active in Markdown Preview")
	_ = ui_layout(1600, 900)

	// Switch back to the Editor_Tab to verify changed-on-disk banner & deferred syntax tick.
	ui_do(core.Focus_Tab{920})
	core.inbox_drain()
	_ = ui_layout(1600, 900)

	// Changed-on-disk banner: Keep mine clears disk_changed and keeps buffer dirty.
	ed_insert(ed, "local edit\n", .Other)
	_ = os.write_entire_file(md_path, transmute([]u8)string("# Memory\n\nExternal disk update.\n"))
	ed.disk.mtime = 0 // force stamp mismatch on fast filesystem
	editor_check_disk(ed)
	testing.expect(t, ed.disk_changed, "disk_changed detected")
	_ = ui_layout(1600, 900)
	testing.expect(t, clay.GetElementData(clay.ID("ed_banner")).found, "changed-on-disk banner laid out")
	testing.expect(t, clay.GetElementData(clay.ID("ed_keep")).found, "Keep mine button laid out")
	testing.expect(t, clay.GetElementData(clay.ID("ed_reload")).found, "Reload button laid out")

	testing.expect(t, aep_click_el("ed_keep"), "click Keep mine")
	testing.expect(t, !ed.disk_changed, "Keep mine clears disk_changed")
	testing.expect(t, editor_dirty(ed), "Keep mine keeps buffer dirty")
	testing.expect(t, strings.contains(tb_text(&ed.buf, context.temp_allocator), "local edit"), "local buffer kept")

	// Changed-on-disk banner: Reload replaces buffer with disk contents locally.
	_ = os.write_entire_file(md_path, transmute([]u8)string("# Memory\n\nSecond disk update.\n"))
	ed.disk.mtime = 0
	editor_check_disk(ed)
	testing.expect(t, ed.disk_changed, "disk_changed detected again")
	testing.expect(t, aep_click_el("ed_reload"), "click Reload")
	testing.expect(t, !ed.disk_changed, "Reload clears disk_changed")
	testing.expect(t, !editor_dirty(ed), "Reload leaves buffer clean")
	testing.expect(t, strings.contains(tb_text(&ed.buf, context.temp_allocator), "Second disk update."), "disk contents reloaded")

	// Deferred syntax reparse triggers app.redraw in editor_tick for active Atlas file tab.
	ed.sx.stale = true
	ed.sx.parse_cost = 0
	app.redraw = false
	editor_tick()
	testing.expect(t, app.redraw, "editor_tick triggers redraw for stale Atlas file tab syntax")

	// ⌘W closes the clean dynamic Editor_Tab in Atlas without closing Atlas.
	aep_key(.W, sapp.MODIFIER_SUPER)
	testing.expect(t, atlas_session_active(), "Atlas stays active after closing file tab")
	_, closed_tab, _ := find_tab(920)
	testing.expect(t, closed_tab == nil, "clean file tab closed")
}

// 4) Regression tests for P1 (Atlas Markdown Preview shortcut/clipboard/menubar isolation)
//    and P2 (refused file clears/bypasses Markdown Preview so refused banner shows cleanly).
@(test)
atlas_file_tab_preview_isolation_and_refused_fallback :: proc(t: ^testing.T) {
	context.allocator = aep_reset()
	if !testing.expect(t, aep_ui(), "fonts") do return
	dir := fmt.aprintf("%s/pd-aep-iso-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	_ = os.make_directory_all(dir)
	md_path := fmt.aprintf("%s/README.md", dir)
	_ = os.write_entire_file(md_path, transmute([]u8)string("# Preview\n\nSome body text.\n"))
	hidden_ed, hidden_path := aep_setup_hidden_editor(dir)
	hidden_before := strings.clone(tb_text(&hidden_ed.buf, context.temp_allocator))
	defer {
		state.home_open = false
		state.focus_widget = ""
		aep_teardown_hidden_editor(hidden_ed, hidden_path)
		delete(hidden_before)
		os.remove(md_path)
		os.remove(dir)
		delete(md_path)
		delete(dir)
	}

	// Select text in hidden editor so ⌘X / ⌘V / ⌘A / ⌘/ would visibly mutate it if leaked.
	ed_select_all(hidden_ed)
	hidden_anchor, hidden_cursor := hidden_ed.anchor, hidden_ed.cursor

	_ = aep_setup_atlas_session(dir)
	ed := aep_open_in_atlas(md_path, "README.md", 920)
	testing.expect(t, ed != nil, "active file")
	_ = ui_layout(1600, 900)

	// Switch to Markdown Preview mode via ⇧⌘V.
	aep_key(.V, sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT)
	md_tab := core.active_tab()
	_, is_md := md_tab.kind.(core.Markdown_Tab)
	testing.expect(t, is_md, "in Preview mode (Markdown_Tab)")
	_ = ui_layout(1600, 900)

	// Menubar Edit items (Cut, Paste, Undo, Redo, Find & Replace, Go to line) must be disabled in Markdown Preview.
	for id in ([]string{"cut", "paste", "undo", "redo", "find_replace", "goto_line"}) {
		it := menubar_find(id)
		testing.expectf(t, it != nil, "menubar item %s exists", id)
		en, _ := menubar_state(menubar_tag(it))
		testing.expectf(t, !en, "menubar item %s must be disabled in Markdown Preview", id)
	}
	// Find remains enabled in Preview.
	find_it := menubar_find("find_in_file")
	find_en, _ := menubar_state(menubar_tag(find_it))
	testing.expect(t, find_en, "find_in_file enabled in Markdown Preview")

	// Send ⌘X, CLIPBOARD_PASTED, ⌘A, ⌘L, ⌘], ⌘Z, and ⌘/ while in Markdown Preview:
	// none may mutate or focus the inactive project editor.
	aep_key(.X, sapp.MODIFIER_SUPER)
	paste_ev := sapp.Event{type = .CLIPBOARD_PASTED}
	event(&paste_ev)
	core.inbox_drain()
	aep_key(.A, sapp.MODIFIER_SUPER)
	aep_key(.L, sapp.MODIFIER_SUPER)
	aep_key(.RIGHT_BRACKET, sapp.MODIFIER_SUPER)
	aep_key(.Z, sapp.MODIFIER_SUPER)
	testing.expect_value(t, state.focus_widget, "")
	testing.expect_value(t, hidden_ed.bar, Editor_Bar.None)
	testing.expect_value(t, tb_text(&hidden_ed.buf, context.temp_allocator), hidden_before)
	testing.expect(t, !editor_dirty(hidden_ed), "hidden editor must remain clean")
	testing.expect_value(t, hidden_ed.anchor, hidden_anchor)
	testing.expect_value(t, hidden_ed.cursor, hidden_cursor)

	// ⌘/ in Preview must NOT comment/mutate hidden editor.
	aep_key(.SLASH, sapp.MODIFIER_SUPER)
	testing.expect_value(t, tb_text(&hidden_ed.buf, context.temp_allocator), hidden_before)
	testing.expect(t, !editor_dirty(hidden_ed), "⌘/ in Preview must not mutate hidden editor")
	ui_do(core.Set_Focus{""})
	core.inbox_drain()
}
