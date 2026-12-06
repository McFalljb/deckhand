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
	core.platform = {quit = proc() {}}
	win_os = {set_clipboard = proc(s: string) {}}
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
aep_teardown_hidden_editor :: proc(hidden_ed: ^Editor, hidden_path: string) {
	delete_key(&editors, 901)
	if hidden_ed != nil do editor_free(hidden_ed)
	if len(state.open_sessions) > 0 {
		for &s in state.open_sessions {
			delete(s.cwd)
			for &t in s.tabs {
				if et, ok := t.kind.(core.Editor_Tab); ok do delete(et.path)
			}
			delete(s.tabs)
		}
		clear(&state.open_sessions)
	}
	state.current_session = 0
	os.remove(hidden_path)
	delete(hidden_path)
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
		atlas_file_close_all()
		state.home_open = false
		state.focus_widget = ""
		atlas_page.tab = .Chat
		aep_teardown_hidden_editor(hidden_ed, hidden_path)
		os.remove(md_path)
		os.remove(dir)
		delete(md_path)
		delete(dir)
	}

	state.home_open = true
	atlas_page.tab = .Skills_Rules
	testing.expect(t, atlas_file_open(md_path, "AGENTS.md"), "open file in Atlas")
	ft := atlas_active_file()
	testing.expect(t, ft != nil && ft.ed != nil, "active file")
	testing.expect_value(t, active_editor(), ft.ed)
	_ = ui_layout(1600, 900)

	// ⌘F opens Find bar, typing finds matches, Escape closes bar WITHOUT closing Atlas.
	aep_key(.F, sapp.MODIFIER_SUPER)
	testing.expect_value(t, ft.ed.bar, Editor_Bar.Find)
	testing.expect_value(t, state.focus_widget, "editor_find")
	testing.expect_value(t, hidden_ed.bar, Editor_Bar.None)

	aep_type("alpha")
	_ = ui_layout(1600, 900)
	testing.expect_value(t, len(ft.ed.find.matches), 2)
	testing.expect(t, clay.GetElementData(clay.ID("ed_bar")).found, "Find bar laid out")

	aep_key(.ESCAPE)
	testing.expect(t, atlas_page_shown(), "Escape on Find bar must NOT close Atlas")
	testing.expect_value(t, ft.ed.bar, Editor_Bar.None)
	testing.expect_value(t, state.focus_widget, "")

	// ⌥⌘F opens Replace bar and replaces text on Enter / Replace All.
	aep_key(.F, sapp.MODIFIER_SUPER | sapp.MODIFIER_ALT)
	testing.expect_value(t, ft.ed.bar, Editor_Bar.Replace)
	testing.expect_value(t, state.focus_widget, "editor_find")
	aep_type("alpha")
	aep_key(.ENTER) // selects first match
	aep_key(.TAB)   // moves to replace field
	testing.expect_value(t, state.focus_widget, "editor_replace")
	aep_type("omega")
	aep_key(.ENTER) // replace one
	testing.expect(t, strings.contains(tb_text(&ft.ed.buf, context.temp_allocator), "omega beta"), "replace one replaced first match")
	aep_key(.ENTER, sapp.MODIFIER_ALT) // replace all remaining
	testing.expect(t, strings.contains(tb_text(&ft.ed.buf, context.temp_allocator), "omega gamma"), "replace all replaced second match")
	testing.expect(t, !strings.contains(tb_text(&hidden_ed.buf, context.temp_allocator), "omega"), "hidden editor untouched")
	aep_key(.ESCAPE)
	testing.expect(t, atlas_page_shown(), "Escape on Replace bar keeps Atlas open")
	testing.expect_value(t, ft.ed.bar, Editor_Bar.None)

	// ⌘L opens Go to line and Enter jumps to line 4.
	aep_key(.L, sapp.MODIFIER_SUPER)
	testing.expect_value(t, ft.ed.bar, Editor_Bar.Goto)
	testing.expect_value(t, state.focus_widget, "editor_goto")
	aep_type("4")
	aep_key(.ENTER)
	line, _ := ed_line_col(ft.ed, ft.ed.cursor)
	testing.expect_value(t, line, 4)
	testing.expect_value(t, ft.ed.bar, Editor_Bar.None)
	testing.expect(t, atlas_page_shown(), "Atlas stays open after Go to line")

	// ⌃G also opens Go to line and jumps to line 5.
	aep_key(.G, sapp.MODIFIER_CTRL)
	testing.expect_value(t, ft.ed.bar, Editor_Bar.Goto)
	testing.expect_value(t, state.focus_widget, "editor_goto")
	aep_type("5")
	aep_key(.ENTER)
	line2, _ := ed_line_col(ft.ed, ft.ed.cursor)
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
		atlas_file_close_all()
		menu_close()
		state.home_open = false
		state.focus_widget = ""
		atlas_page.tab = .Chat
		aep_teardown_hidden_editor(hidden_ed, hidden_path)
		os.remove(md_path)
		os.remove(dir)
		delete(md_path)
		delete(dir)
	}

	state.home_open = true

	// Isolation: while Atlas is on .Chat or .Skills_Rules (active_file == -1), active_editor() is nil.
	atlas_page.tab = .Chat
	testing.expect(t, active_editor() == nil, "active_editor must be nil on Atlas Chat")
	testing.expect(t, !editor_takes_cmd_slash(), "editor_takes_cmd_slash must be false on Atlas Chat")
	testing.expect(t, !action_ok("find_in_file"), "find_in_file disabled on Atlas Chat")
	testing.expect(t, !action_ok("goto_line"), "goto_line disabled on Atlas Chat")
	testing.expect(t, !action_ok("save_file"), "save_file disabled on Atlas Chat")
	testing.expect(t, !action_ok("toggle_wrap"), "toggle_wrap disabled on Atlas Chat")
	testing.expect(t, !action_ok("markdown_preview"), "markdown_preview disabled on Atlas Chat")

	atlas_page.tab = .Skills_Rules
	testing.expect(t, active_editor() == nil, "active_editor must be nil on Atlas Skills_Rules")

	// Open SKILL.md in Atlas.
	testing.expect(t, atlas_file_open(md_path, "SKILL.md"), "open SKILL.md in Atlas")
	ft := atlas_active_file()
	testing.expect(t, ft != nil && ft.ed != nil, "active file")
	_ = ui_layout(1600, 900)
	testing.expect(t, clay.GetElementData(clay.ID("ed_tools")).found, "shared editor toolbar laid out in Atlas")

	// Inspect toolbar buttons and tooltips:
	// Expected order for editable .md in Atlas: Save(0), Undo(1), Redo(2), Find(3), Replace(4), Go to line(5), Wrap(6), Preview(7), Reveal(8)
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
	ed_insert(ft.ed, "extra ", .Other)
	testing.expect(t, editor_dirty(ft.ed), "dirty after edit")
	testing.expect(t, aep_click_el("ed_tool", 1), "click Undo")
	testing.expect(t, !editor_dirty(ft.ed), "clean after Undo")
	testing.expect(t, aep_click_el("ed_tool", 2), "click Redo")
	testing.expect(t, editor_dirty(ft.ed), "dirty again after Redo")

	was_wrap := ft.ed.wrap
	testing.expect(t, aep_click_el("ed_tool", 6), "click Wrap")
	testing.expect_value(t, ft.ed.wrap, !was_wrap)
	testing.expect_value(t, hidden_ed.wrap, false)

	testing.expect(t, aep_click_el("ed_tool", 3), "click Find")
	testing.expect_value(t, ft.ed.bar, Editor_Bar.Find)
	testing.expect(t, aep_click_el("ed_tool", 4), "click Replace")
	testing.expect_value(t, ft.ed.bar, Editor_Bar.Replace)
	testing.expect(t, aep_click_el("ed_tool", 5), "click Go to line")
	testing.expect_value(t, ft.ed.bar, Editor_Bar.Goto)
	aep_key(.ESCAPE)
	testing.expect_value(t, ft.ed.bar, Editor_Bar.None)

	// Save button writes to disk and clears dirty + confirm_close.
	ft.confirm_close = true
	testing.expect(t, aep_click_el("ed_tool", 0), "click Save")
	testing.expect(t, !editor_dirty(ft.ed), "clean after Save")
	testing.expect(t, !ft.confirm_close, "confirm_close cleared on Save")
	saved_bytes, _ := os.read_entire_file(md_path, context.temp_allocator)
	testing.expect(t, strings.has_prefix(string(saved_bytes), "extra "), "saved content written to disk")

	// Right-click context menu populates editor items for Menu_Editor(0).
	items := make([dynamic]core.Menu_Item, context.temp_allocator)
	editor_menu_items(0, &items)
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
	ed_goto(ft.ed, 2, 1)
	aep_key(.SLASH, sapp.MODIFIER_SUPER)
	line2 := tb_line(&ft.ed.buf, 1, &ft.ed.scratch)
	testing.expect(t, strings.has_prefix(line2, "<!-- ") && strings.has_suffix(line2, " -->"), "⌘/ commented line in Atlas .md tab")
	aep_key(.SLASH, sapp.MODIFIER_SUPER)
	line2_un := tb_line(&ft.ed.buf, 1, &ft.ed.scratch)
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
		atlas_file_close_all()
		state.home_open = false
		state.focus_widget = ""
		atlas_page.tab = .Chat
		os.remove(md_path)
		os.remove(dir)
		delete(md_path)
		delete(dir)
	}

	state.home_open = true
	atlas_page.tab = .Memory
	testing.expect(t, atlas_file_open(md_path, "MEMORY.md"), "open MEMORY.md")
	ft := atlas_active_file()
	testing.expect(t, ft != nil && ft.ed != nil, "active file")
	_ = ui_layout(1600, 900)
	_, _, _, _, _, ed_ok := atlas_file_editor_rect()
	testing.expect(t, ed_ok, "atlas_file_editor_rect valid in Source mode")

	// Toggle Preview via ⇧⌘V.
	aep_key(.V, sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT)
	testing.expect(t, ft.md_preview && ft.md != nil, "switched to Markdown Preview mode")
	_ = ui_layout(1600, 900)
	_, _, _, _, _, ed_ok_prev := atlas_file_editor_rect()
	testing.expect(t, !ed_ok_prev, "atlas_file_editor_rect false in Preview mode")
	_, _, bw, bh, box_ok := atlas_file_box_rect()
	testing.expect(t, box_ok && bw > 100 && bh > 100, "atlas_file_box_rect valid in Preview mode")

	// Layout Markdown preview and verify Find-in-preview works.
	md_ensure_layout(ft.md, ft.ed, bw)
	ft.md.area = {0, 0, bw, bh}
	aep_key(.F, sapp.MODIFIER_SUPER)
	testing.expect_value(t, ft.ed.bar, Editor_Bar.Find)
	aep_type("important")
	md_find_update(ft.md, ft.ed)
	testing.expect_value(t, len(ft.ed.find.matches), 1)
	aep_key(.ESCAPE)
	testing.expect(t, atlas_page_shown(), "Escape in Preview Find keeps Atlas open")
	testing.expect_value(t, ft.ed.bar, Editor_Bar.None)

	// Toggle back to Source via toolbar ("Source" is button 2 in preview: Save(0), Find(1), Source(2), Reveal(3)).
	src_tip, _ := editor_tool_tip(2)
	testing.expect_value(t, src_tip, "Markdown preview")
	testing.expect(t, aep_click_el("ed_tool", 2), "click Source toolbar button")
	testing.expect(t, !ft.md_preview, "switched back to Source mode")
	_ = ui_layout(1600, 900)
	_, _, _, _, _, ed_ok_src := atlas_file_editor_rect()
	testing.expect(t, ed_ok_src, "atlas_file_editor_rect valid again in Source mode")

	// Changed-on-disk banner: Keep mine clears disk_changed and keeps buffer dirty.
	ed_insert(ft.ed, "local edit\n", .Other)
	_ = os.write_entire_file(md_path, transmute([]u8)string("# Memory\n\nExternal disk update.\n"))
	ft.ed.disk.mtime = 0 // force stamp mismatch on fast filesystem
	editor_check_disk(ft.ed)
	testing.expect(t, ft.ed.disk_changed, "disk_changed detected")
	_ = ui_layout(1600, 900)
	testing.expect(t, clay.GetElementData(clay.ID("ed_banner")).found, "changed-on-disk banner laid out")
	testing.expect(t, clay.GetElementData(clay.ID("ed_keep")).found, "Keep mine button laid out")
	testing.expect(t, clay.GetElementData(clay.ID("ed_reload")).found, "Reload button laid out")
	testing.expect(t, !clay.GetElementData(clay.ID("ed_compare")).found, "Compare omitted for Atlas tab")

	testing.expect(t, aep_click_el("ed_keep"), "click Keep mine")
	testing.expect(t, !ft.ed.disk_changed, "Keep mine clears disk_changed")
	testing.expect(t, editor_dirty(ft.ed), "Keep mine keeps buffer dirty")
	testing.expect(t, strings.contains(tb_text(&ft.ed.buf, context.temp_allocator), "local edit"), "local buffer kept")

	// Changed-on-disk banner: Reload replaces buffer with disk contents locally.
	_ = os.write_entire_file(md_path, transmute([]u8)string("# Memory\n\nSecond disk update.\n"))
	ft.ed.disk.mtime = 0
	editor_check_disk(ft.ed)
	testing.expect(t, ft.ed.disk_changed, "disk_changed detected again")
	testing.expect(t, aep_click_el("ed_reload"), "click Reload")
	testing.expect(t, !ft.ed.disk_changed, "Reload clears disk_changed")
	testing.expect(t, !editor_dirty(ft.ed), "Reload leaves buffer clean")
	testing.expect(t, strings.contains(tb_text(&ft.ed.buf, context.temp_allocator), "Second disk update."), "disk contents reloaded")

	// Deferred syntax reparse triggers app.redraw in editor_tick for active Atlas file tab.
	ft.ed.sx.stale = true
	ft.ed.sx.parse_cost = 0
	app.redraw = false
	editor_tick()
	testing.expect(t, app.redraw, "editor_tick triggers redraw for stale Atlas file tab syntax")

	// Closing frees Md_View cleanly without leaking.
	testing.expect(t, atlas_file_close(0), "close clean file tab")
	testing.expect(t, atlas_active_file() == nil, "no active file tab")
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
		atlas_file_close_all()
		state.home_open = false
		state.focus_widget = ""
		atlas_page.tab = .Chat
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

	state.home_open = true
	atlas_page.tab = .Memory
	testing.expect(t, atlas_file_open(md_path, "README.md"), "open README.md in Atlas")
	ft := atlas_active_file()
	testing.expect(t, ft != nil && ft.ed != nil, "active file")
	_ = ui_layout(1600, 900)

	// Switch to Markdown Preview mode.
	aep_key(.V, sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT)
	testing.expect(t, ft.md_preview && ft.md != nil, "in Preview mode")
	_ = ui_layout(1600, 900)

	// Menubar Edit items (Cut, Paste, Select All, Undo, Redo, Find & Replace, Go to line) must be disabled in Preview.
	for id in ([]string{"cut", "paste", "select_all", "undo", "redo", "find_replace", "goto_line"}) {
		it := menubar_find(id)
		testing.expectf(t, it != nil, "menubar item %s exists", id)
		en, _ := menubar_state(menubar_tag(it))
		testing.expectf(t, !en, "menubar item %s must be disabled in Atlas Markdown Preview", id)
	}
	// Find remains enabled in Preview.
	find_it := menubar_find("find_in_file")
	find_en, _ := menubar_state(menubar_tag(find_it))
	testing.expect(t, find_en, "find_in_file enabled in Atlas Markdown Preview")

	// Send ⌘X, CLIPBOARD_PASTED, ⌘A, ⌘L, ⌘], ⌘Z, and ⌘/ while in Atlas Markdown Preview:
	// none may mutate or focus the hidden project editor or open an invisible goto bar.
	aep_key(.X, sapp.MODIFIER_SUPER)
	paste_ev := sapp.Event{type = .CLIPBOARD_PASTED}
	event(&paste_ev)
	core.inbox_drain()
	aep_key(.A, sapp.MODIFIER_SUPER)
	aep_key(.L, sapp.MODIFIER_SUPER)
	aep_key(.RIGHT_BRACKET, sapp.MODIFIER_SUPER)
	aep_key(.Z, sapp.MODIFIER_SUPER)
	testing.expect_value(t, state.focus_widget, "")
	testing.expect_value(t, ft.ed.bar, Editor_Bar.None)
	testing.expect_value(t, hidden_ed.bar, Editor_Bar.None)
	testing.expect_value(t, tb_text(&hidden_ed.buf, context.temp_allocator), hidden_before)
	testing.expect(t, !editor_dirty(hidden_ed), "hidden editor must remain clean")
	testing.expect_value(t, hidden_ed.anchor, hidden_anchor)
	testing.expect_value(t, hidden_ed.cursor, hidden_cursor)

	// ⌘/ in Preview must NOT comment/mutate hidden editor (opens shortcuts sheet instead).
	aep_key(.SLASH, sapp.MODIFIER_SUPER)
	testing.expect_value(t, tb_text(&hidden_ed.buf, context.temp_allocator), hidden_before)
	testing.expect(t, !editor_dirty(hidden_ed), "⌘/ in Preview must not mutate hidden editor")
	ui_do(core.Set_Focus{""})
	core.inbox_drain()

	// P2: if the file becomes refused (e.g. binary/oversized on reload), Preview clears/bypasses
	// so the refused banner in editor_draw is shown cleanly.
	delete(ft.ed.refused)
	ft.ed.refused = strings.clone("Binary file: not shown")
	testing.expect(t, md_preview_for(ft.ed) == nil, "md_preview_for returns nil for refused file")
	_ = ui_layout(1600, 900)
	testing.expect(t, !ft.md_preview, "layout clears md_preview when file is refused")
	ed, _, _, ew, eh, ed_ok := atlas_file_editor_rect()
	testing.expect(t, ed_ok && ed == ft.ed && ew > 100 && eh > 100, "refused file falls back to editor_draw rect")
}
