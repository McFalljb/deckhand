package main

// Unit tests for terminal scrollback search (⌘F, ⌘G, ⇧⌘G) and OSC 133 prompt jumping (⇧⌘↑, ⇧⌘↓).

import "base:runtime"
import "core:fmt"
import "core:mem"
import "core:strings"
import "core:testing"
import "core"
import gh "ghostty"
import sapp "../vendor/sokol-odin/sokol/app"
import clay "../build/clay-odin"

@(private = "file")
ts_make_term :: proc(tv: ^Term_View, cols: u16 = 40, rows: u16 = 5) {
	core.app_context = context
	font.cell_w, font.cell_h = 10, 20
	term_view_init(tv)
	gh.terminal_new(nil, &tv.gt, cols, rows)
	core.gt_setup(tv.gt, core.term_colors())
	gh.terminal_resize(tv.gt, cols, rows, 10, 20)
	tv.cols, tv.rows = cols, rows
	tv.w, tv.h = f32(cols) * 10, f32(rows) * 20
}

@(private = "file")
ts_write :: proc(tv: ^Term_View, s: string) {
	gh.terminal_vt_write(tv.gt, raw_data(s), len(s))
	tv.search_gen += 1
}

@(test)
term_search_plain_and_case_sensitivity :: proc(t: ^testing.T) {
	tv: Term_View
	ts_make_term(&tv, 40, 5)
	defer term_view_free(&tv)

	ts_write(&tv, "Alpha alpha ALPHA\r\n")
	ts_write(&tv, "line 2 nothing here\r\n")
	ts_write(&tv, "line 3\r\n")
	ts_write(&tv, "line 4\r\n")
	ts_write(&tv, "line 5\r\n")
	ts_write(&tv, "line 6\r\n")
	ts_write(&tv, "final alpha match")

	tv.search.open = true
	tf_set(&tv.search.query, "alpha")
	term_search_update(&tv, jump = false)

	// 3 matches on row 0 (scrolled off) + 1 match on row 6 (active screen)
	testing.expect_value(t, len(tv.search.matches), 4)
	if len(tv.search.matches) == 4 {
		testing.expect_value(t, tv.search.matches[0], Term_Match{start_row = 0, start_col = 0, end_row = 0, end_col = 5})
		testing.expect_value(t, tv.search.matches[1], Term_Match{start_row = 0, start_col = 6, end_row = 0, end_col = 11})
		testing.expect_value(t, tv.search.matches[2], Term_Match{start_row = 0, start_col = 12, end_row = 0, end_col = 17})
		testing.expect_value(t, tv.search.matches[3], Term_Match{start_row = 6, start_col = 6, end_row = 6, end_col = 11})
	}
	testing.expect_value(t, tv.search.extract_count, 1)

	// Repeated update with no changes must not re-extract from Ghostty.
	term_search_update(&tv, jump = false)
	testing.expect_value(t, tv.search.extract_count, 1)

	// Toggling case sensitivity re-searches cached text without re-extracting.
	tv.search.case_sensitive = true
	term_search_update(&tv, jump = false)
	testing.expect_value(t, tv.search.extract_count, 1)
	testing.expect_value(t, len(tv.search.matches), 2)
	if len(tv.search.matches) == 2 {
		testing.expect_value(t, tv.search.matches[0], Term_Match{start_row = 0, start_col = 6, end_row = 0, end_col = 11})
		testing.expect_value(t, tv.search.matches[1], Term_Match{start_row = 6, start_col = 6, end_row = 6, end_col = 11})
	}

	// No-match and empty query cases.
	tf_set(&tv.search.query, "does-not-exist")
	term_search_update(&tv, jump = false)
	testing.expect_value(t, len(tv.search.matches), 0)
	testing.expect_value(t, tv.search.current, -1)

	tf_set(&tv.search.query, "")
	term_search_update(&tv, jump = false)
	testing.expect_value(t, len(tv.search.matches), 0)
	testing.expect_value(t, tv.search.current, -1)

	// New output arriving while bar is open triggers incremental re-extraction and picks up new matches.
	tv.search.case_sensitive = false
	tf_set(&tv.search.query, "alpha")
	term_search_update(&tv, jump = false)
	testing.expect_value(t, len(tv.search.matches), 4)
	extracts_before := tv.search.extract_count

	ts_write(&tv, "\r\nmore ALPHA output")
	term_search_update(&tv, jump = false)
	testing.expect_value(t, tv.search.extract_count, extracts_before + 1)
	testing.expect_value(t, len(tv.search.matches), 5)
}

@(test)
term_search_regex_and_errors :: proc(t: ^testing.T) {
	tv: Term_View
	ts_make_term(&tv, 40, 5)
	defer term_view_free(&tv)

	ts_write(&tv, "err42 warn7 ERR99\r\nok")
	tv.search.open = true
	tv.search.regex = true

	// Case-insensitive regex
	tf_set(&tv.search.query, "err[0-9]+")
	term_search_update(&tv, jump = false)
	testing.expect_value(t, tv.search.error, "")
	testing.expect_value(t, len(tv.search.matches), 2)
	if len(tv.search.matches) == 2 {
		testing.expect_value(t, tv.search.matches[0], Term_Match{start_row = 0, start_col = 0, end_row = 0, end_col = 5})
		testing.expect_value(t, tv.search.matches[1], Term_Match{start_row = 0, start_col = 12, end_row = 0, end_col = 17})
	}

	// Case-sensitive regex
	tv.search.case_sensitive = true
	term_search_update(&tv, jump = false)
	testing.expect_value(t, len(tv.search.matches), 1)
	if len(tv.search.matches) == 1 {
		testing.expect_value(t, tv.search.matches[0], Term_Match{start_row = 0, start_col = 0, end_row = 0, end_col = 5})
	}

	// Invalid regex reports error and clears matches
	tf_set(&tv.search.query, "[unclosed")
	term_search_update(&tv, jump = false)
	testing.expect_value(t, tv.search.error, "bad pattern")
	testing.expect_value(t, len(tv.search.matches), 0)

	// Zero-width regex terminates cleanly
	tf_set(&tv.search.query, "z*")
	term_search_update(&tv, jump = false)
	testing.expect_value(t, tv.search.error, "")
	testing.expect_value(t, len(tv.search.matches), 0)
}

@(test)
term_search_unicode_wide_and_wrapped :: proc(t: ^testing.T) {
	tv: Term_View
	ts_make_term(&tv, 12, 6)
	defer term_view_free(&tv)

	// Row 0: empty (leading blank line)
	// Row 1: "你好 abc" -> '你' cols [0,2), '好' cols [2,4), ' ' col [4,5), 'a' col 5, 'b' col 6, 'c' col 7
	// Row 2-3: 16 chars "1234567890abcdef" wraps across 12-col row 2 (cols 0..12) and row 3 (cols 0..4)
	ts_write(&tv, "\r\n你好 abc\r\n1234567890abcdef")

	tv.search.open = true
	// Wide char match: "好" must cover columns [2, 4) on screen row 1
	tf_set(&tv.search.query, "好")
	term_search_update(&tv, jump = false)
	testing.expect_value(t, len(tv.search.matches), 1)
	if len(tv.search.matches) == 1 {
		testing.expect_value(t, tv.search.matches[0], Term_Match{start_row = 1, start_col = 2, end_row = 1, end_col = 4})
	}

	// ASCII after wide chars: "abc" must start at cell col 5 (not byte offset 7!)
	tf_set(&tv.search.query, "abc")
	term_search_update(&tv, jump = false)
	testing.expect_value(t, len(tv.search.matches), 2)
	if len(tv.search.matches) == 2 {
		testing.expect_value(t, tv.search.matches[0], Term_Match{start_row = 1, start_col = 5, end_row = 1, end_col = 8})
		// Second "abc" spans the soft-wrap boundary between row 2 (cols 10..12: "ab") and row 3 (cols 0..1: "c")!
		testing.expect_value(t, tv.search.matches[1], Term_Match{start_row = 2, start_col = 10, end_row = 3, end_col = 1})
	}

	// Longer match crossing the soft-wrap boundary: "90abcd" spans row 2 col 8 to row 3 col 2
	tf_set(&tv.search.query, "90abcd")
	term_search_update(&tv, jump = false)
	testing.expect_value(t, len(tv.search.matches), 1)
	if len(tv.search.matches) == 1 {
		testing.expect_value(t, tv.search.matches[0], Term_Match{start_row = 2, start_col = 8, end_row = 3, end_col = 2})
	}
}

@(test)
term_search_navigation_and_viewport_scroll :: proc(t: ^testing.T) {
	tv: Term_View
	ts_make_term(&tv, 40, 5)
	defer term_view_free(&tv)

	for i in 0 ..< 30 {
		if i == 2 || i == 12 || i == 28 {
			ts_write(&tv, fmt.tprintf("row %02d needle here\r\n", i))
		} else {
			ts_write(&tv, fmt.tprintf("row %02d filler\r\n", i))
		}
	}

	// Viewport starts at bottom (scrollback offset > 20).
	sb: gh.Scrollbar
	gh.terminal_get(tv.gt, .Scrollbar, &sb)
	testing.expect(t, sb.offset >= 20, "viewport starts at bottom")

	tv.search.open = true
	tf_set(&tv.search.query, "needle")
	term_search_update(&tv, jump = true)
	testing.expect_value(t, len(tv.search.matches), 3)
	// Initial selection picks the latest visible/nearest match (row 28, index 2).
	testing.expect_value(t, tv.search.current, 2)

	// Previous match -> index 1 (row 12), must scroll row 12 into viewport!
	term_search_step(&tv, -1)
	testing.expect_value(t, tv.search.current, 1)
	gh.terminal_get(tv.gt, .Scrollbar, &sb)
	testing.expectf(t, sb.offset <= 12 && 12 < sb.offset + sb.len, "row 12 visible in [%d, %d)", sb.offset, sb.offset + sb.len)

	// Previous match -> index 0 (row 2), must scroll row 2 into viewport!
	term_search_step(&tv, -1)
	testing.expect_value(t, tv.search.current, 0)
	gh.terminal_get(tv.gt, .Scrollbar, &sb)
	testing.expectf(t, sb.offset <= 2 && 2 < sb.offset + sb.len, "row 2 visible in [%d, %d)", sb.offset, sb.offset + sb.len)

	// Previous match wraps to index 2 (row 28)!
	term_search_step(&tv, -1)
	testing.expect_value(t, tv.search.current, 2)
	gh.terminal_get(tv.gt, .Scrollbar, &sb)
	testing.expectf(t, sb.offset <= 28 && 28 < sb.offset + sb.len, "row 28 visible in [%d, %d)", sb.offset, sb.offset + sb.len)

	// Next match wraps forward to index 0 (row 2)!
	term_search_step(&tv, 1)
	testing.expect_value(t, tv.search.current, 0)
	gh.terminal_get(tv.gt, .Scrollbar, &sb)
	testing.expectf(t, sb.offset <= 2 && 2 < sb.offset + sb.len, "row 2 visible after wrap in [%d, %d)", sb.offset, sb.offset + sb.len)
}

@(test)
term_search_osc133_prompt_jumping :: proc(t: ^testing.T) {
	tv: Term_View
	ts_make_term(&tv, 40, 5)
	defer term_view_free(&tv)

	// Emit 3 OSC 133 prompts separated by enough output to scroll into history.
	for p in 1 ..= 3 {
		ts_write(&tv, fmt.tprintf("\x1b]133;A\x07$ cmd%d\x1b]133;B\x07\x1b]133;C\x07\r\n", p))
		for l in 0 ..< 6 {
			ts_write(&tv, fmt.tprintf("out %d.%d\r\n", p, l))
		}
		ts_write(&tv, "\x1b]133;D;0\x07")
	}
	ts_write(&tv, "\x1b]133;A\x07$ current\x1b]133;B\x07")

	sb0, sb1, sb2, sb3: gh.Scrollbar
	gh.terminal_get(tv.gt, .Scrollbar, &sb0)
	testing.expect(t, sb0.offset > 0, "scrolled into history")

	// Jump to previous prompt: offset moves upward
	moved := term_jump_prompt(&tv, -1)
	testing.expect(t, moved, "previous prompt moved viewport")
	gh.terminal_get(tv.gt, .Scrollbar, &sb1)
	testing.expectf(t, sb1.offset < sb0.offset, "prev prompt moved up: %d -> %d", sb0.offset, sb1.offset)

	// Jump to earlier prompt again
	moved = term_jump_prompt(&tv, -1)
	testing.expect(t, moved, "second previous prompt moved viewport")
	gh.terminal_get(tv.gt, .Scrollbar, &sb2)
	testing.expectf(t, sb2.offset < sb1.offset, "earlier prompt moved up: %d -> %d", sb1.offset, sb2.offset)

	// Jump forward to next prompt: offset moves downward
	moved = term_jump_prompt(&tv, 1)
	testing.expect(t, moved, "next prompt moved viewport")
	gh.terminal_get(tv.gt, .Scrollbar, &sb3)
	testing.expectf(t, sb3.offset > sb2.offset, "next prompt moved down: %d -> %d", sb2.offset, sb3.offset)
}

@(test)
term_search_actions_dispatch_and_selection_prefill :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_window := core.window
	defer core.window = saved_window
	core.window = window_hooks_app()
	core.window.state_changed = proc() {}

	core.inbox_drain()
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}}
	term_views_drop_all()
	defer term_views_drop_all()

	tab_id := core.new_id()
	sess_id := core.new_id()
	s := core.Open_Session{id = sess_id, pi_session_id = strings.clone("ts-1"), active_tab = tab_id}
	append(&s.tabs, core.Tab{id = tab_id, kind = core.Shell_Tab{}, title = "zsh", status = .Running, has_term = true})
	append(&state.open_sessions, s)
	state.current_session = sess_id

	tv := new(Term_View, runtime.heap_allocator())
	tv.tab_id = tab_id
	ts_make_term(tv, 40, 5)
	term_views[tab_id] = tv

	ts_write(tv, "first foo line\r\nsecond foo line\r\nthird bar line")

	// Select "foo" on row 0 so ⌘F pre-fills the query with the single-line selection!
	ra, rb := gh.Grid_Ref{size = size_of(gh.Grid_Ref)}, gh.Grid_Ref{size = size_of(gh.Grid_Ref)}
	pa := gh.Point{tag = .Screen}
	pa.value.coordinate = {6, 0}
	pb := gh.Point{tag = .Screen}
	pb.value.coordinate = {8, 0}
	testing.expect_value(t, gh.terminal_grid_ref(tv.gt, pa, &ra), gh.Result.Success)
	testing.expect_value(t, gh.terminal_grid_ref(tv.gt, pb, &rb), gh.Result.Success)
	sel := gh.Selection{size = size_of(gh.Selection), start = ra, end = rb}
	gh.terminal_set(tv.gt, .Selection, &sel)
	testing.expect_value(t, core.gt_selection_text(tv.gt), "foo")

	// ⌘F opens find bar, pre-fills "foo", and focuses "term_find"
	ev := sapp.Event{type = .KEY_DOWN, key_code = .F, modifiers = sapp.MODIFIER_SUPER}
	testing.expect(t, term_search_event(nil, &ev), "⌘F consumed")
	core.inbox_drain()
	testing.expect(t, tv.search.open, "search bar opened")
	testing.expect_value(t, state.focus_widget, "term_find")
	testing.expect_value(t, tf_text(&tv.search.query), "foo")
	testing.expect_value(t, len(tv.search.matches), 2)
	testing.expect_value(t, tv.search.current, 1)

	// Menu bar Find next / Find previous enabled while terminal find bar has query
	en_next, _ := menubar_state(menubar_tag(menubar_find("find_next")))
	en_prev, _ := menubar_state(menubar_tag(menubar_find("find_prev")))
	testing.expect(t, en_next, "Edit ▸ Find next enabled")
	testing.expect(t, en_prev, "Edit ▸ Find previous enabled")

	// ⌘G steps forward (wraps 1 -> 0)
	ev = sapp.Event{type = .KEY_DOWN, key_code = .G, modifiers = sapp.MODIFIER_SUPER}
	testing.expect(t, term_search_event(nil, &ev), "⌘G consumed")
	testing.expect_value(t, tv.search.current, 0)

	// ⇧⌘G steps backward (wraps 0 -> 1)
	ev = sapp.Event{type = .KEY_DOWN, key_code = .G, modifiers = sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT}
	testing.expect(t, term_search_event(nil, &ev), "⇧⌘G consumed")
	testing.expect_value(t, tv.search.current, 1)

	// Enter / Shift+Enter step matches
	ev = sapp.Event{type = .KEY_DOWN, key_code = .ENTER}
	testing.expect(t, term_search_event(nil, &ev), "Enter consumed")
	testing.expect_value(t, tv.search.current, 0)
	ev = sapp.Event{type = .KEY_DOWN, key_code = .ENTER, modifiers = sapp.MODIFIER_SHIFT}
	testing.expect(t, term_search_event(nil, &ev), "Shift+Enter consumed")
	testing.expect_value(t, tv.search.current, 1)

	// Esc closes find bar and returns focus to terminal ("")
	ev = sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	testing.expect(t, term_search_event(nil, &ev), "Esc consumed")
	core.inbox_drain()
	testing.expect(t, !tv.search.open, "search bar closed")
	testing.expect_value(t, state.focus_widget, "")

	// Menu bar Find next disabled once search bar closes
	en_next, _ = menubar_state(menubar_tag(menubar_find("find_next")))
	testing.expect(t, !en_next, "Edit ▸ Find next disabled when closed")
}

@(test)
term_search_zero_leaks :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	context.allocator = mem.tracking_allocator(&track)

	{
		tv: Term_View
		ts_make_term(&tv, 30, 4)
		defer term_view_free(&tv)

		ts_write(&tv, "Hello 世界\r\nhello world\r\n123456789012345678901234567890wrapped")
		tv.search.open = true
		tf_set(&tv.search.query, "hello")
		term_search_update(&tv, jump = true)
		tv.search.case_sensitive = true
		term_search_update(&tv, jump = true)
		tv.search.regex = true
		tf_set(&tv.search.query, "[bad")
		term_search_update(&tv, jump = false)
		tf_set(&tv.search.query, "wrap.*")
		term_search_update(&tv, jump = true)
		term_search_step(&tv, 1)
		term_search_step(&tv, -1)
		term_search_close(&tv)
	}

	testing.expectf(t, len(track.allocation_map) == 0, "expected 0 leaked allocations, got %d", len(track.allocation_map))
	testing.expectf(t, len(track.bad_free_array) == 0, "expected 0 bad frees, got %d", len(track.bad_free_array))
}

@(private = "file")
ts_pty_bytes: int

@(test)
term_search_bar_overlay_and_mouse_isolation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	saved_window := core.window
	defer core.window = saved_window
	core.window = window_hooks_app()
	core.window.state_changed = proc() {}

	core.inbox_drain()
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}}
	term_views_drop_all()
	defer term_views_drop_all()

	tab_id := core.new_id()
	sess_id := core.new_id()
	s := core.Open_Session{id = sess_id, pi_session_id = strings.clone("ts-ui"), active_tab = tab_id}
	append(&s.tabs, core.Tab{id = tab_id, kind = core.Shell_Tab{}, title = "zsh", status = .Running, has_term = true})
	append(&state.open_sessions, s)
	state.current_session = sess_id

	tv := new(Term_View, runtime.heap_allocator())
	tv.tab_id = tab_id
	ts_make_term(tv, 60, 10)
	term_views[tab_id] = tv

	// Enable mouse tracking so any click leaking to the terminal would emit bytes to the PTY.
	ts_write(tv, "\x1b[?1000hFoo foo\r\nFOO\r\n")
	ts_pty_bytes = 0
	term_view_input_hook = proc(v: ^Term_View, b: []u8) {
		_ = v
		ts_pty_bytes += len(b)
	}
	defer term_view_input_hook = nil
	tv.search.open = true
	tf_set(&tv.search.query, "foo")
	term_search_update(tv, jump = true)
	testing.expect_value(t, len(tv.search.matches), 3)

	cmds := ui_layout(1280, 820)
	fp := core.focused_pane()
	bar_id := pid(fp, "term_find_bar")
	bar_idx := cmds.length
	for i in 0 ..< cmds.length do if cmds.internalArray[i].id == bar_id.id {
		bar_idx = i
		break
	}
	ov_idx := frame_overlay_start(cmds)
	testing.expect(t, bar_idx < cmds.length, "term_find_bar laid out")
	testing.expectf(t, ov_idx <= bar_idx, "overlay split (%d) must be <= term_find_bar (%d) so bar draws above terminal", ov_idx, bar_idx)

	click_el :: proc(t: ^testing.T, fp: ^core.Pane, name: string) {
		d := clay.GetElementData(pid(fp, name))
		testing.expectf(t, d.found, "element %s found", name)
		if !d.found do return
		ev := sapp.Event{
			type         = .MOUSE_DOWN,
			mouse_button = .LEFT,
			mouse_x      = d.boundingBox.x + d.boundingBox.width / 2,
			mouse_y      = d.boundingBox.y + d.boundingBox.height / 2,
		}
		testing.expectf(t, term_search_event(fp, &ev), "click on %s consumed", name)
	}

	// Click Aa -> toggles case sensitivity (3 matches -> 1 match "foo")
	click_el(t, fp, "term_find_case")
	testing.expect(t, tv.search.case_sensitive, "Aa toggled on")
	testing.expect_value(t, len(tv.search.matches), 1)
	click_el(t, fp, "term_find_case")
	testing.expect(t, !tv.search.case_sensitive, "Aa toggled off")
	testing.expect_value(t, len(tv.search.matches), 3)

	// Click .* -> toggles regex
	click_el(t, fp, "term_find_regex")
	testing.expect(t, tv.search.regex, ".* toggled on")
	click_el(t, fp, "term_find_regex")
	testing.expect(t, !tv.search.regex, ".* toggled off")

	// Click ↑ / ↓ -> steps matches
	before := tv.search.current
	click_el(t, fp, "term_find_prev")
	testing.expect(t, tv.search.current != before, "↑ moved active match")
	click_el(t, fp, "term_find_next")
	testing.expect_value(t, tv.search.current, before)

	// Click × -> closes find bar
	click_el(t, fp, "term_find_close")
	testing.expect(t, !tv.search.open, "× closed find bar")
	testing.expect_value(t, ts_pty_bytes, 0)
}
