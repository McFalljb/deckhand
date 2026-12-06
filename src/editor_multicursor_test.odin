package main

// Unit tests for multi-cursor editing (⌘D, ⇧⌘L, ⌥Click, ⌥⌘↑/↓, Esc collapse,
// multi-cursor typing/deleting/navigation/copy/cut/paste, single-step atomic
// undo/redo, cursor merging, zero memory leaks, and editor_takes_cmd_d() guard).

import "base:runtime"
import "core:fmt"
import "core:mem"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
mc_make_editor :: proc(src: string, path := "/tmp/mc_test.odin", alloc := context.allocator) -> ^Editor {
	e := new(Editor, alloc)
	e.view = .File
	e.eol = "\n"
	e.indent_w = 4
	e.goal_col = -1
	e.mc_search_pos = -1
	e.path = strings.clone(path, alloc)
	tb_init(&e.buf, transmute([]u8)strings.clone(src, alloc))
	return e
}

@(private = "file")
mc_text :: proc(e: ^Editor) -> string {
	return tb_text(&e.buf, context.temp_allocator)
}

@(test)
multicursor_cmd_d_word_next_wrap_and_skip_dups :: proc(t: ^testing.T) {
	e := mc_make_editor("foo bar Foo\nfoo baz foo\n")
	defer editor_free(e)

	// Cursor in the middle of the 2nd "foo" (line 2, col 2).
	p2 := tb_line_start(&e.buf, 1) + 1
	ed_set_cursor(e, p2, false)

	// 1st ⌘D selects the word under cursor ("foo").
	testing.expect(t, ed_select_next_occurrence(e), "1st Cmd+D selects word")
	testing.expect_value(t, ed_cursor_count(e), 1)
	testing.expect_value(t, ed_selected_text(e), "foo")

	// 2nd ⌘D selects the 3rd "foo" on line 2 (case-sensitive, skipping "Foo").
	testing.expect(t, ed_select_next_occurrence(e), "2nd Cmd+D selects next occurrence")
	testing.expect_value(t, ed_cursor_count(e), 2)

	// 3rd ⌘D wraps around to the 1st "foo" at byte 0.
	testing.expect(t, ed_select_next_occurrence(e), "3rd Cmd+D wraps around")
	testing.expect_value(t, ed_cursor_count(e), 3)

	// 4th ⌘D finds no unselected case-sensitive matches (skips "Foo" and already-selected matches).
	testing.expect(t, !ed_select_next_occurrence(e), "4th Cmd+D does not duplicate")
	testing.expect_value(t, ed_cursor_count(e), 3)

	// Replacing all 3 selected occurrences in one edit leaves "Foo" untouched.
	ed_insert(e, "qux")
	testing.expect_value(t, mc_text(e), "qux bar Foo\nqux baz qux\n")
	testing.expect_value(t, ed_cursor_count(e), 3)

	// Adjacent occurrences ("foofoo") stay separate selections and edit cleanly.
	e2 := mc_make_editor("foofoo")
	defer editor_free(e2)
	e2.anchor, e2.cursor = 0, 3
	testing.expect(t, ed_select_next_occurrence(e2), "adjacent occurrence selected")
	testing.expect_value(t, ed_cursor_count(e2), 2)
	ed_insert(e2, "x")
	testing.expect_value(t, mc_text(e2), "xx")
	testing.expect_value(t, ed_cursor_count(e2), 2)
}

@(test)
multicursor_select_all_occurrences_and_cap :: proc(t: ^testing.T) {
	e := mc_make_editor("alpha beta alpha ALPHA alpha")
	defer editor_free(e)

	// No selection initially: selects word under cursor and all case-sensitive matches.
	ed_set_cursor(e, 2, false)
	n := ed_select_all_occurrences(e)
	testing.expect_value(t, n, 3)
	testing.expect_value(t, ed_cursor_count(e), 3)
	ed_insert(e, "omega")
	testing.expect_value(t, mc_text(e), "omega beta omega ALPHA omega")

	// Cap test: > EDITOR_CURSORS_MAX occurrences must cap at EDITOR_CURSORS_MAX.
	sb := strings.builder_make(context.temp_allocator)
	for i in 0 ..< EDITOR_CURSORS_MAX + 50 {
		if i > 0 do strings.write_byte(&sb, ' ')
		strings.write_string(&sb, "x")
	}
	e2 := mc_make_editor(strings.to_string(sb))
	defer editor_free(e2)
	ed_set_cursor(e2, 0, false)
	got := ed_select_all_occurrences(e2)
	testing.expect_value(t, got, EDITOR_CURSORS_MAX)
	testing.expect_value(t, ed_cursor_count(e2), EDITOR_CURSORS_MAX)
}

@(test)
multicursor_alt_click_add_remove_and_esc_collapse :: proc(t: ^testing.T) {
	e := mc_make_editor("one\ntwo\nthree\n")
	defer editor_free(e)

	ed_set_cursor(e, 0, false)
	// ⌥Click adds secondary cursors at line 2 and line 3.
	l2 := tb_line_start(&e.buf, 1)
	l3 := tb_line_start(&e.buf, 2)
	ed_toggle_cursor_at(e, l2)
	ed_toggle_cursor_at(e, l3)
	testing.expect_value(t, ed_cursor_count(e), 3)

	// ⌥Click directly on secondary cursor at l2 removes it.
	ed_toggle_cursor_at(e, l2)
	testing.expect_value(t, ed_cursor_count(e), 2)

	// ⌥Click on primary cursor when secondary exists removes primary and promotes secondary.
	ed_toggle_cursor_at(e, 0)
	testing.expect_value(t, ed_cursor_count(e), 1)
	testing.expect_value(t, e.cursor, l3)

	// ⌥Click on the last remaining cursor keeps at least 1 cursor!
	ed_toggle_cursor_at(e, l3)
	testing.expect_value(t, ed_cursor_count(e), 1)

	// Esc collapses extra cursors BEFORE closing Find bar.
	ed_set_cursor(e, 0, false)
	ed_toggle_cursor_at(e, l2)
	e.bar = .Find
	testing.expect_value(t, ed_cursor_count(e), 2)
	esc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	saved_focus := state.focus_widget
	state.focus_widget = ""
	defer state.focus_widget = saved_focus
	testing.expect(t, editor_event(e, &esc), "Esc handled")
	testing.expect_value(t, ed_cursor_count(e), 1)
	testing.expect_value(t, e.cursor, 0)
	testing.expect_value(t, e.bar, Editor_Bar.Find) // Find bar still open after collapsing cursors!

	// Second Esc closes Find bar.
	testing.expect(t, editor_event(e, &esc), "2nd Esc handled")
	testing.expect_value(t, e.bar, Editor_Bar.None)

	// Plain click collapses secondary cursors to clicked position.
	ed_toggle_cursor_at(e, l2)
	testing.expect_value(t, ed_cursor_count(e), 2)
	ed_click(e, l3, 1, false)
	testing.expect_value(t, ed_cursor_count(e), 1)
	testing.expect_value(t, e.cursor, l3)
}

@(test)
multicursor_vertical_add_above_and_below :: proc(t: ^testing.T) {
	e := mc_make_editor("abcdef\nxy\n123456\nzzzzzz\n")
	defer editor_free(e)

	// Start on line 0, col 4 ("abcd|ef").
	ed_set_cursor(e, 4, false)
	testing.expect(t, !ed_add_cursor_vertical(e, -1), "cannot add above line 0")

	// Add below onto short line ("xy|"), then again onto line 2 ("1234|56") keeping col 4!
	testing.expect(t, ed_add_cursor_vertical(e, 1))
	testing.expect(t, ed_add_cursor_vertical(e, 1))
	testing.expect_value(t, ed_cursor_count(e), 3)

	ed_insert(e, "!")
	testing.expect_value(t, mc_text(e), "abcd!ef\nxy!\n1234!56\nzzzzzz\n")

	// Start at line 3 col 2 ("zz|zzzz") and add cursor above twice.
	ed_click(e, tb_line_start(&e.buf, 3) + 2, 1, false)
	testing.expect(t, ed_add_cursor_vertical(e, -1))
	testing.expect(t, ed_add_cursor_vertical(e, -1))
	testing.expect_value(t, ed_cursor_count(e), 3)
	ed_insert(e, "*")
	testing.expect_value(t, mc_text(e), "abcd!ef\nxy*!\n12*34!56\nzz*zzzz\n")
}

@(test)
multicursor_edits_navigation_and_merge :: proc(t: ^testing.T) {
	e := mc_make_editor("aa\nbb\ncc\n")
	defer editor_free(e)

	// Cursors at start of all 3 lines.
	ed_set_cursor(e, 0, false)
	ed_add_cursor_vertical(e, 1)
	ed_add_cursor_vertical(e, 1)
	testing.expect_value(t, ed_cursor_count(e), 3)

	// Tab inserts spaces (4 spaces per line), Shift+Tab outdents back.
	ed_tab(e)
	testing.expect_value(t, mc_text(e), "    aa\n    bb\n    cc\n")
	ed_indent_lines(e, true)
	testing.expect_value(t, mc_text(e), "aa\nbb\ncc\n")

	// Move right by 1, insert '-', backspace, delete forward.
	ed_move_char(e, 1, false)
	ed_insert(e, "-")
	testing.expect_value(t, mc_text(e), "a-a\nb-b\nc-c\n")
	ed_backspace(e)
	testing.expect_value(t, mc_text(e), "aa\nbb\ncc\n")
	ed_delete_forward(e)
	testing.expect_value(t, mc_text(e), "a\nb\nc\n")

	// Move left to line start, then newline at every cursor.
	ed_line_home(e, false)
	ed_newline(e)
	testing.expect_value(t, mc_text(e), "\na\n\nb\n\nc\n")

	// Moving all cursors up enough times collides them at offset 0 and merges into 1 cursor!
	for _ in 0 ..< 10 do ed_move_lines(e, -1, false)
	testing.expect_value(t, ed_cursor_count(e), 1)
	testing.expect_value(t, e.cursor, 0)
}

@(test)
multicursor_copy_cut_and_line_per_cursor_paste :: proc(t: ^testing.T) {
	e := mc_make_editor("one two three\n")
	defer editor_free(e)

	// Select "one", "two", "three" with 3 cursors.
	e.anchor, e.cursor = 0, 3
	append(&e.extra_cursors, Ed_Cursor{anchor = 4, pos = 7, goal_col = -1})
	append(&e.extra_cursors, Ed_Cursor{anchor = 8, pos = 13, goal_col = -1})
	ed_normalize_cursors(e)

	// Copy joins all 3 selections with "\n".
	copied := ed_copy_text(e)
	testing.expect_value(t, copied, "one\ntwo\nthree")

	// Paste with matching 3 lines distributes 1 line per cursor!
	ed_paste(e, "111\n222\n333")
	testing.expect_value(t, mc_text(e), "111 222 333\n")
	testing.expect_value(t, ed_cursor_count(e), 3)

	// Paste with non-matching line count (2 lines for 3 cursors) pastes full text at every cursor.
	ed_undo(e)
	testing.expect_value(t, mc_text(e), "one two three\n")
	testing.expect_value(t, ed_cursor_count(e), 3)
	ed_paste(e, "A\nB")
	testing.expect_value(t, mc_text(e), "A\nB A\nB A\nB\n")

	// Undo restores original 3 selections; Cut removes all 3 in one undo group!
	ed_undo(e)
	testing.expect_value(t, mc_text(e), "one two three\n")
	cut_s := ed_cut(e)
	testing.expect_value(t, cut_s, "one\ntwo\nthree")
	testing.expect_value(t, mc_text(e), "  \n")
	ed_undo(e)
	testing.expect_value(t, mc_text(e), "one two three\n")
	testing.expect_value(t, ed_cursor_count(e), 3)
}

@(test)
multicursor_atomic_undo_redo_and_zero_leaks :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	ta := mem.tracking_allocator(&track)
	context.allocator = ta

	{
		e := mc_make_editor("foo = 1\nfoo = 2\nfoo = 3\n", "/tmp/leak.odin", ta)
		defer editor_free(e)

		// Select all 3 "foo" occurrences.
		ed_set_cursor(e, 0, false)
		testing.expect_value(t, ed_select_all_occurrences(e), 3)

		// Multi-cursor edit replaces selection -> ONE undo group.
		ed_insert(e, "bar")
		testing.expect_value(t, mc_text(e), "bar = 1\nbar = 2\nbar = 3\n")
		testing.expect_value(t, len(e.undo), 1)

		// Typing burst with 3 cursors ("_1") joins into one additional undo group.
		ed_insert(e, "_")
		ed_insert(e, "1")
		testing.expect_value(t, mc_text(e), "bar_1 = 1\nbar_1 = 2\nbar_1 = 3\n")
		testing.expect_value(t, len(e.undo), 2)

		// Single Undo undoes the entire "_1" burst across all 3 cursors.
		testing.expect(t, ed_undo(e))
		testing.expect_value(t, mc_text(e), "bar = 1\nbar = 2\nbar = 3\n")
		testing.expect_value(t, ed_cursor_count(e), 3)

		// Second Undo restores original "foo" and all 3 selections!
		testing.expect(t, ed_undo(e))
		testing.expect_value(t, mc_text(e), "foo = 1\nfoo = 2\nfoo = 3\n")
		testing.expect_value(t, ed_cursor_count(e), 3)
		testing.expect_value(t, ed_selected_text(e), "foo")

		// Redo brings both steps back cleanly.
		testing.expect(t, ed_redo(e))
		testing.expect_value(t, mc_text(e), "bar = 1\nbar = 2\nbar = 3\n")
		testing.expect(t, ed_redo(e))
		testing.expect_value(t, mc_text(e), "bar_1 = 1\nbar_1 = 2\nbar_1 = 3\n")
	}

	testing.expectf(t, len(track.allocation_map) == 0, "multicursor leaked %d allocations", len(track.allocation_map))
	testing.expectf(t, len(track.bad_free_array) == 0, "multicursor had %d bad frees", len(track.bad_free_array))
}

@(test)
multicursor_cmd_d_guard_and_actions :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	saved_win := core.window
	defer core.window = saved_win
	core.window = window_hooks_app()

	ids := make([dynamic]u64, context.temp_allocator)
	for id, _ in editors do append(&ids, id)
	for id in ids do editor_drop(id)
	core.inbox_drain()
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}}
	core.platform = {quit = proc() {}}
	win_os = {set_clipboard = proc(s: string) {}}

	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	dir := fmt.aprintf("%s/deckhand-mc-guard-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	os.make_directory_all(dir)
	defer {
		os.remove_all(dir)
		delete(dir)
	}
	real_dir := core.fs_real(dir)

	p := core.Project{id = 1, group = .Projects, cwd = strings.clone(real_dir), label = strings.clone("mcproj")}
	append(&state.projects, p)
	state.selected_project = p.id
	s := core.Open_Session{id = 10, project_id = 1, pi_session_id = strings.clone("s-mc"), cwd = strings.clone(real_dir), title = strings.clone("MC")}
	append(&s.tabs, core.Tab{id = 11, kind = core.Shell_Tab{}, title = strings.clone("sh"), status = .Exited})
	s.active_tab = 11
	core.session_panes_init(&s)
	append(&state.open_sessions, s)
	state.current_session = 10

	// Non-editor tab (shell): editor_takes_cmd_d() MUST be false, pane_key(⌘D) MUST split!
	testing.expect(t, !editor_takes_cmd_d(), "shell tab: Cmd+D not taken by editor")
	testing.expect(t, !action_ok("select_next_occurrence"), "action disabled on shell tab")
	testing.expect(t, !action_ok("select_all_occurrences"), "action disabled on shell tab")
	testing.expect(t, !action_ok("add_cursor_above"), "action disabled on shell tab")
	testing.expect(t, !action_ok("add_cursor_below"), "action disabled on shell tab")

	d_ev := sapp.Event{type = .KEY_DOWN, key_code = .D, modifiers = sapp.MODIFIER_SUPER}
	core.pane_centre_set(300, 300, 1) // hold Split_Pane at room check so no real PTY spawns
	testing.expect(t, pane_key(&d_ev), "shell tab: pane_key takes Cmd+D for split_right")
	core.inbox_drain()

	// Editable file tab: editor_takes_cmd_d() MUST be true, pane_key(⌘D) MUST return false!
	code_path := fmt.tprintf("%s/demo.odin", real_dir)
	_ = os.write_entire_file(code_path, transmute([]u8)string("package p\nfoo := 1\nfoo := 2\n"))
	r := core.run_command(core.Open_File{path = code_path}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	ed := editor_of(r.created_id)
	if !testing.expect(t, ed != nil, "code editor opened") do return
	defer editor_drop(ed.tab_id)

	testing.expect(t, editor_takes_cmd_d(), "editable code tab: editor takes Cmd+D")
	testing.expect(t, !pane_key(&d_ev), "editable code tab: pane_key does NOT steal Cmd+D")
	testing.expect(t, action_ok("select_next_occurrence"), "select_next_occurrence enabled")
	testing.expect(t, action_ok("select_all_occurrences"), "select_all_occurrences enabled")
	testing.expect(t, action_ok("add_cursor_above"), "add_cursor_above enabled")
	testing.expect(t, action_ok("add_cursor_below"), "add_cursor_below enabled")

	// Read-only editor: editor_takes_cmd_d() MUST be false!
	ed.readonly = true
	testing.expect(t, !editor_takes_cmd_d(), "read-only editor: Cmd+D not taken")
	testing.expect(t, !action_ok("select_next_occurrence"), "disabled in read-only editor")
	ed.readonly = false

	// Image tab: editor_takes_cmd_d() MUST be false!
	ed.image_tab = true
	testing.expect(t, !editor_takes_cmd_d(), "image tab: Cmd+D not taken")
	ed.image_tab = false

	// Refused (binary) file: editor_takes_cmd_d() MUST be false!
	bin_path := fmt.tprintf("%s/b.bin", real_dir)
	_ = os.write_entire_file(bin_path, transmute([]u8)string("\x00\x01\x02"))
	rb := core.run_command(core.Open_File{path = bin_path}, {kind = .UI})
	testing.expect(t, rb.ok, rb.error)
	defer editor_drop(rb.created_id)
	testing.expect(t, !editor_takes_cmd_d(), "refused file: Cmd+D not taken")

	// Markdown Preview tab: editor_takes_cmd_d() MUST be false!
	md_path := fmt.tprintf("%s/doc.md", real_dir)
	_ = os.write_entire_file(md_path, transmute([]u8)string("# Title\n\nhello\n"))
	rm := core.run_command(core.Markdown_Open{path = md_path}, {kind = .UI})
	testing.expect(t, rm.ok, rm.error)
	defer editor_drop(rm.created_id)
	testing.expect(t, !editor_takes_cmd_d(), "Markdown preview: Cmd+D not taken")
}

@(test)
multicursor_reload_shorter_text_undo_redo :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	ta := mem.tracking_allocator(&track)
	context.allocator = ta

	{
		orig := "aaaa1111\nbbbb2222\ncccc3333\ndddd4444\n"
		e := mc_make_editor(orig, "/tmp/reload_mc.odin", ta)
		defer editor_free(e)

		// Place 3 cursors across lines 0, 2, 3 (offsets far past shorter text's length).
		l2 := tb_line_start(&e.buf, 2) + 4
		l3 := tb_line_start(&e.buf, 3) + 6
		ed_set_cursor(e, 2, false)
		ed_toggle_cursor_at(e, l2)
		ed_toggle_cursor_at(e, l3)
		testing.expect_value(t, ed_cursor_count(e), 3)

		// Reload much shorter text from disk.
		short := "a\nb\n"
		editor_reload_text(e, short)
		testing.expect_value(t, mc_text(e), short)
		limit := tb_len(&e.buf)
		testing.expect(t, e.cursor >= 0 && e.cursor <= limit && e.anchor >= 0 && e.anchor <= limit, "primary clamped after reload")
		for c in e.extra_cursors {
			testing.expect(t, c.pos >= 0 && c.pos <= limit && c.anchor >= 0 && c.anchor <= limit, "extra cursor clamped after reload")
		}

		// Undo restores original text and all 3 cursors.
		testing.expect(t, ed_undo(e))
		testing.expect_value(t, mc_text(e), orig)
		testing.expect_value(t, ed_cursor_count(e), 3)

		// Redo restores shorter text with in-bounds, normalized cursors (never stale out-of-bounds offsets!).
		testing.expect(t, ed_redo(e))
		testing.expect_value(t, mc_text(e), short)
		limit = tb_len(&e.buf)
		testing.expect(t, e.cursor >= 0 && e.cursor <= limit && e.anchor >= 0 && e.anchor <= limit, "primary in-bounds after redo")
		prev_hi := -1
		for c in ed_all_cursors_sorted(e) {
			lo, hi := min(c.pos, c.anchor), max(c.pos, c.anchor)
			testing.expect(t, lo >= 0 && hi <= limit, "all cursors in-bounds after redo")
			testing.expect(t, lo > prev_hi, "all cursors strictly normalized after redo")
			prev_hi = hi
		}

		// Subsequent multi-cursor insert works cleanly.
		ed_insert(e, "!")
		testing.expect(t, strings.contains(mc_text(e), "!"), "post-redo insert succeeded")
	}

	testing.expectf(t, len(track.allocation_map) == 0, "reload undo/redo leaked %d allocations", len(track.allocation_map))
	testing.expectf(t, len(track.bad_free_array) == 0, "reload undo/redo had %d bad frees", len(track.bad_free_array))
}

@(test)
multicursor_whole_line_copy_cut_paste_roundtrip :: proc(t: ^testing.T) {
	// Case 1: Two carets on line 0 + one caret on line 2 (no selections).
	// Copy/cut must deduplicate line 0 and include trailing newlines so Cut -> Paste round-trips cleanly.
	e := mc_make_editor("alpha\nbeta\ngamma\n")
	defer editor_free(e)

	l2 := tb_line_start(&e.buf, 2)
	ed_set_cursor(e, 1, false)
	ed_toggle_cursor_at(e, 4) // second caret on line 0
	ed_toggle_cursor_at(e, l2 + 2) // third caret on line 2
	testing.expect_value(t, ed_cursor_count(e), 3)

	copied := ed_copy_text(e)
	testing.expect_value(t, copied, "alpha\ngamma\n")

	cut := ed_cut(e)
	testing.expect_value(t, cut, "alpha\ngamma\n")
	testing.expect_value(t, mc_text(e), "beta\n")
	testing.expect_value(t, ed_cursor_count(e), 2)

	// Pasting back into the 2 remaining cursors distributes whole lines cleanly without gluing.
	ed_paste(e, cut)
	testing.expect_value(t, mc_text(e), "alpha\nbeta\ngamma\n")

	// Case 2: Adjacent lines (line 0 and line 1) cut -> cursors merge to 1 caret -> Paste round-trips without gluing!
	e2 := mc_make_editor("alpha\nbeta\ngamma\n")
	defer editor_free(e2)
	ed_set_cursor(e2, 2, false)
	ed_toggle_cursor_at(e2, tb_line_start(&e2.buf, 1) + 2)
	cut2 := ed_cut(e2)
	testing.expect_value(t, cut2, "alpha\nbeta\n")
	testing.expect_value(t, mc_text(e2), "gamma\n")
	testing.expect_value(t, ed_cursor_count(e2), 1)
	ed_paste(e2, cut2)
	testing.expect_value(t, mc_text(e2), "alpha\nbeta\ngamma\n")
}

@(test)
multicursor_toggle_comment_block_language_markdown :: proc(t: ^testing.T) {
	e := mc_make_editor("first line\nsecond line\nthird line\n", "/tmp/notes.md")
	defer editor_free(e)
	syntax_open(&e.sx, language_by_name("markdown"), &e.buf)

	// Two carets on line 0 (must deduplicate, not double-wrap) + one caret on line 2.
	l2 := tb_line_start(&e.buf, 2)
	ed_set_cursor(e, 1, false)
	ed_toggle_cursor_at(e, 6)
	ed_toggle_cursor_at(e, l2 + 2)
	testing.expect_value(t, ed_cursor_count(e), 3)

	// Toggle comment ON across all distinct cursor line ranges in one atomic undo group.
	testing.expect(t, ed_toggle_comment(e), "markdown multi-cursor block comment ON")
	testing.expect_value(t, mc_text(e), "<!-- first line -->\nsecond line\n<!-- third line -->\n")
	testing.expect_value(t, len(e.undo), 1)

	// Toggle comment OFF cleanly removes block comments on both lines.
	testing.expect(t, ed_toggle_comment(e), "markdown multi-cursor block comment OFF")
	testing.expect_value(t, mc_text(e), "first line\nsecond line\nthird line\n")

	// Undo restores commented form; second undo restores original.
	testing.expect(t, ed_undo(e))
	testing.expect_value(t, mc_text(e), "<!-- first line -->\nsecond line\n<!-- third line -->\n")
	testing.expect(t, ed_undo(e))
	testing.expect_value(t, mc_text(e), "first line\nsecond line\nthird line\n")
}
