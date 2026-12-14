package main

// Terminal input without a process: the macOS line-editing keys, the key
// encoder's Option keys, and mouse selection while a drag is under way, on a
// window copy (Term_View) with no core behind it: what the program would get
// is caught from term_view_input (term_view_input_hook) instead of its stream.

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:testing"
import "core"
import gh "ghostty"
import sapp "../vendor/sokol-odin/sokol/app"

// What each test view sent the "app" (term_view_input_hook), until read with sent.
@(private = "file")
test_sent: map[^Term_View][dynamic]u8

// A 40x5 copy with 10x20 px cells at 0,0, set up as a decoded one is (core.gt_setup); what it
// sends the "app" is read with sent.
@(private = "file")
test_term :: proc(term: ^Term_View) -> ^Term_View {
	core.app_context = context
	font.cell_w, font.cell_h = 10, 20
	term_view_init(term)
	gh.terminal_new(nil, &term.gt, 40, 5)
	core.gt_setup(term.gt, core.term_colors())
	gh.terminal_resize(term.gt, 40, 5, 10, 20)
	term.cols, term.rows = 40, 5
	term.w, term.h = 400, 100
	term_view_input_hook = proc(v: ^Term_View, b: []u8) {
		if v not_in test_sent do test_sent[v] = make([dynamic]u8, runtime.heap_allocator())
		append(&test_sent[v], ..b)
	}
	return term
}

@(private = "file")
test_term_free :: proc(term: ^Term_View) {
	term_view_free(term)
	if buf, ok := test_sent[term]; ok do delete(buf)
	delete_key(&test_sent, term)
	if len(test_sent) == 0 do term_view_input_hook = nil
}

@(private = "file")
sent :: proc(term: ^Term_View) -> string {
	buf, ok := &test_sent[term]
	if !ok do return ""
	s := strings.clone(string(buf[:]), context.temp_allocator)
	clear(buf)
	return s
}

@(private = "file")
key :: proc(term: ^Term_View, k: sapp.Keycode, mods: u32) {
	e := sapp.Event{type = .KEY_DOWN, key_code = k, modifiers = mods}
	term_key_down(term, &e)
	e.type = .KEY_UP
	term_key_up(term, &e)
}

@(private = "file")
mouse :: proc(term: ^Term_View, type: sapp.Event_Type, col, row: f32, mods: u32 = 0, clicks := 1) {
	e := sapp.Event{type = type, mouse_button = .LEFT, mouse_x = term_pad() + (col + 0.5) * font.cell_w, mouse_y = term_pad() + (row + 0.5) * font.cell_h, modifiers = mods}
	#partial switch type {
	case .MOUSE_DOWN: term_mouse_down(term, &e, clicks)
	case .MOUSE_MOVE: term_mouse_move(term, &e)
	case .MOUSE_UP:   term_mouse_up(term, &e)
	}
}

// Selected cells as term_draw counts them (drawn_selected; the scene's assert_drawn_selection):
// the render state's .Selected flag, read without drawing.
@(private = "file")
render_selected_cells :: proc(t: ^Term_View) -> int {
	gh.render_state_update(t.rs, t.gt)
	gh.render_state_get(t.rs, .Row_Iterator, &t.it)
	n := 0
	for gh.render_state_row_iterator_next(t.it) {
		gh.render_state_row_get(t.it, .Cells, &t.cells)
		for gh.render_state_row_cells_next(t.cells) {
			selected: bool
			gh.render_state_row_cells_get(t.cells, .Selected, &selected)
			if selected do n += 1
		}
	}
	return n
}

@(test)
mac_line_editing_keys :: proc(t: ^testing.T) {
	SUPER, ALT, SHIFT: u32 = sapp.MODIFIER_SUPER, sapp.MODIFIER_ALT, sapp.MODIFIER_SHIFT
	testing.expect_value(t, mac_key_text(.BACKSPACE, SUPER, false), "\x15")
	testing.expect_value(t, mac_key_text(.LEFT, SUPER, true), "\x01")
	testing.expect_value(t, mac_key_text(.RIGHT, SUPER, true), "\x05")
	testing.expect_value(t, mac_key_text(.LEFT, ALT, true), "\x1bb")
	testing.expect_value(t, mac_key_text(.RIGHT, ALT, false), "\x1bf")
	testing.expect_value(t, mac_key_text(.DELETE, ALT, false), "\x1bd")
	testing.expect_value(t, mac_key_text(.DELETE, ALT, true), "") // kitty: the encoder's CSI 3;3~
	// other modifier sets keep the encoder (⌥⇧← selects in apps that know it)
	testing.expect_value(t, mac_key_text(.LEFT, ALT | SHIFT, false), "")
	testing.expect_value(t, mac_key_text(.BACKSPACE, SUPER | SHIFT, false), "")
	testing.expect_value(t, mac_key_text(.BACKSPACE, ALT, false), "")
	testing.expect_value(t, mac_key_text(.BACKSPACE, 0, false), "")

	term: Term_View
	fd := test_term(&term)
	defer test_term_free(&term)
	key(&term, .BACKSPACE, ALT)
	testing.expect_value(t, sent(fd), "\x1b\x7f") // ⌥⌫: delete word back (zsh, readline, pi)
	key(&term, .BACKSPACE, SUPER)
	testing.expect_value(t, sent(fd), "\x15") // ⌘⌫: delete to line start
	key(&term, .LEFT, ALT)
	key(&term, .RIGHT, ALT)
	key(&term, .LEFT, SUPER)
	key(&term, .RIGHT, SUPER)
	key(&term, .DELETE, ALT)
	testing.expect_value(t, sent(fd), "\x1bb\x1bf\x01\x05\x1bd")
	key(&term, .LEFT, 0)
	testing.expect_value(t, sent(fd), "\x1b[D") // plain keys: the encoder, as before

	// pi turns on the kitty keyboard protocol: the bound keys stay legacy
	// text (no release events for them), ⌥⌫ and ⌥⌦ are what pi reads as
	// alt+backspace and alt+delete
	kitty := "\x1b[>1u"
	gh.terminal_vt_write(term.gt, raw_data(kitty), len(kitty))
	testing.expect_value(t, kitty_flags(&term), 1)
	key(&term, .BACKSPACE, SUPER)
	key(&term, .LEFT, ALT)
	testing.expect_value(t, sent(fd), "\x15\x1bb")
	key(&term, .BACKSPACE, ALT)
	testing.expect_value(t, sent(fd), "\x1b[127;3u")
	key(&term, .DELETE, ALT)
	testing.expect_value(t, sent(fd), "\x1b[3;3~")
}

// The selection follows the drag (drawn every move), not just the release.
@(test)
selection_updates_during_drag :: proc(t: ^testing.T) {
	term: Term_View
	fd := test_term(&term)
	defer test_term_free(&term)
	line := "hello-world foo.bar"
	gh.terminal_vt_write(term.gt, raw_data(line), len(line))

	mouse(&term, .MOUSE_DOWN, 2, 0)
	testing.expect_value(t, core.gt_selection_text(term.gt), "")
	term.changed = false
	mouse(&term, .MOUSE_MOVE, 8, 0)
	testing.expect_value(t, core.gt_selection_text(term.gt), "llo-wor") // before any release
	testing.expect(t, term.changed, "a drag step must ask for a redraw")
	testing.expect(t, render_selected_cells(&term) > 0, "the frame drawn now shows the selection")
	mouse(&term, .MOUSE_MOVE, 12, 0)
	testing.expect_value(t, core.gt_selection_text(term.gt), "llo-world f")
	mouse(&term, .MOUSE_UP, 12, 0)
	testing.expect_value(t, core.gt_selection_text(term.gt), "llo-world f")

	// ⇧-click extends from where the selection started
	mouse(&term, .MOUSE_DOWN, 16, 0, sapp.MODIFIER_SHIFT)
	mouse(&term, .MOUSE_UP, 16, 0, sapp.MODIFIER_SHIFT)
	testing.expect_value(t, core.gt_selection_text(term.gt), "llo-world foo.b")
	// a click without a drag clears it
	mouse(&term, .MOUSE_DOWN, 4, 0)
	mouse(&term, .MOUSE_UP, 4, 0)
	testing.expect_value(t, core.gt_selection_text(term.gt), "")
	testing.expect_value(t, render_selected_cells(&term), 0)
	// double-click a word, triple-click the line
	mouse(&term, .MOUSE_DOWN, 14, 0, clicks = 2)
	mouse(&term, .MOUSE_UP, 14, 0)
	testing.expect_value(t, core.gt_selection_text(term.gt), "foo.bar")
	mouse(&term, .MOUSE_DOWN, 14, 0, clicks = 3)
	mouse(&term, .MOUSE_UP, 14, 0)
	testing.expect_value(t, core.gt_selection_text(term.gt), line)
	testing.expect_value(t, sent(fd), "") // no mouse mode: nothing reported
}

// An app that tracks button motion (1002 + SGR 1006, as pi does) gets the
// drag with its button: 32+0, not 35 ("no button"), which pi ignores.
@(test)
reported_drag_carries_its_button :: proc(t: ^testing.T) {
	term: Term_View
	fd := test_term(&term)
	defer test_term_free(&term)
	modes := "hello\x1b[?1002h\x1b[?1006h"
	gh.terminal_vt_write(term.gt, raw_data(modes), len(modes))

	mouse(&term, .MOUSE_DOWN, 2, 0)
	mouse(&term, .MOUSE_MOVE, 5, 0)
	mouse(&term, .MOUSE_UP, 5, 0)
	testing.expect_value(t, sent(fd), "\x1b[<0;3;1M\x1b[<32;6;1M\x1b[<0;6;1m")
	testing.expect_value(t, core.gt_selection_text(term.gt), "")

	// ⇧+drag selects instead, and is not reported
	mouse(&term, .MOUSE_DOWN, 0, 0, sapp.MODIFIER_SHIFT)
	mouse(&term, .MOUSE_MOVE, 3, 0, sapp.MODIFIER_SHIFT)
	testing.expect_value(t, core.gt_selection_text(term.gt), "hell")
	mouse(&term, .MOUSE_UP, 3, 0, sapp.MODIFIER_SHIFT)
	testing.expect_value(t, sent(fd), "")
	// a reported click clears that selection
	mouse(&term, .MOUSE_DOWN, 1, 0)
	mouse(&term, .MOUSE_UP, 1, 0)
	testing.expect_value(t, core.gt_selection_text(term.gt), "")
}

// A drag above the grid scrolls back a row per step; the selection follows.
@(test)
selection_drag_autoscrolls :: proc(t: ^testing.T) {
	term: Term_View
	fd := test_term(&term)
	defer test_term_free(&term)
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 20 do strings.write_string(&b, i < 19 ? "line\r\n" : "last")
	text := strings.to_string(b)
	gh.terminal_vt_write(term.gt, raw_data(text), len(text))

	mouse(&term, .MOUSE_DOWN, 0, 2)
	mouse(&term, .MOUSE_MOVE, 0, -3) // above the pane: row 0
	testing.expect_value(t, strings.count(core.gt_selection_text(term.gt), "\n"), 2)
	term_drag_tick(&term, true)
	testing.expect_value(t, strings.count(core.gt_selection_text(term.gt), "\n"), 3)
	term_drag_tick(&term, true) // within AUTOSCROLL_STEP: no second step yet
	testing.expect_value(t, strings.count(core.gt_selection_text(term.gt), "\n"), 3)
	mouse(&term, .MOUSE_UP, 0, -3)
	term.drag_scrolled = {}
	term_drag_tick(&term, true) // released: nothing moves
	testing.expect_value(t, strings.count(core.gt_selection_text(term.gt), "\n"), 3)
}

// Output streams in during a drag and the scrollback limit drops the oldest
// rows: the selection keeps its start on the text it was pressed on.
@(test)
selection_anchor_survives_scrollback_trim :: proc(t: ^testing.T) {
	term: Term_View
	fd := test_term(&term)
	defer test_term_free(&term)
	max_bytes: uint = 1 // as little as libghostty keeps: older pages go
	gh.terminal_set(term.gt, .Scrollback_Max_Bytes, &max_bytes)
	lines :: proc(term: ^Term_View, from, to: int) {
		b := strings.builder_make(context.temp_allocator)
		for i in from ..< to do fmt.sbprintf(&b, "\r\nrow %06d", i)
		s := strings.to_string(b)
		gh.terminal_vt_write(term.gt, raw_data(s), len(s))
	}
	lines(&term, 0, 2000)
	mouse(&term, .MOUSE_DOWN, 0, 2) // on "row 001997"
	mouse(&term, .MOUSE_MOVE, 5, 2)
	testing.expect_value(t, core.gt_selection_text(term.gt), "row 00")
	lines(&term, 2000, 3000) // trims the oldest rows (about 1600 kept), not this one
	mouse(&term, .MOUSE_MOVE, 9, 4)
	got := core.gt_selection_text(term.gt)
	testing.expectf(t, strings.has_prefix(got, "row 001997"), "selection drifted: starts %q", got[:min(len(got), 40)])
	mouse(&term, .MOUSE_UP, 9, 4)
}

// ⇧+right press with mouse tracking on: neither reported (⇧ overrides) nor a
// selection; the moves and the release after it report no button or release.
@(test)
shift_right_press_reports_nothing :: proc(t: ^testing.T) {
	term: Term_View
	fd := test_term(&term)
	defer test_term_free(&term)
	modes := "hello\x1b[?1002h\x1b[?1006h"
	gh.terminal_vt_write(term.gt, raw_data(modes), len(modes))
	e := sapp.Event{type = .MOUSE_DOWN, mouse_button = .RIGHT, mouse_x = term_pad() + 25, mouse_y = term_pad() + 10, modifiers = sapp.MODIFIER_SHIFT}
	term_mouse_down(&term, &e, 1)
	e.type, e.mouse_x = .MOUSE_MOVE, term_pad() + 55
	term_mouse_move(&term, &e)
	e.type = .MOUSE_UP
	term_mouse_up(&term, &e)
	testing.expect_value(t, sent(fd), "")
}

// A drag whose release never arrived (no left button down any more) stops,
// and term_cancel_drag ends one outright.
@(test)
drag_ends_without_the_button :: proc(t: ^testing.T) {
	term: Term_View
	fd := test_term(&term)
	defer test_term_free(&term)
	b := strings.builder_make(context.temp_allocator)
	for _ in 0 ..< 20 do strings.write_string(&b, "line\r\n")
	gh.terminal_vt_write(term.gt, raw_data(strings.to_string(b)), len(strings.to_string(b)))
	mouse(&term, .MOUSE_DOWN, 0, 2)
	mouse(&term, .MOUSE_MOVE, 0, -3)
	n := strings.count(core.gt_selection_text(term.gt), "\n")
	term_drag_tick(&term, false) // the button is up: no scroll, the drag is over
	testing.expect_value(t, strings.count(core.gt_selection_text(term.gt), "\n"), n)
	testing.expect(t, !term.selecting, "drag still on")
	mouse(&term, .MOUSE_DOWN, 0, 2)
	mouse(&term, .MOUSE_MOVE, 0, -3)
	term_cancel_drag(&term)
	testing.expect(t, !term.selecting && !term.mouse_down, "drag still on")
	term_drag_tick(&term, true)
	testing.expect_value(t, strings.count(core.gt_selection_text(term.gt), "\n"), n)
}

// Through the app's event handler (moved from the term scene): ⌘ chords without a mapping send
// the terminal nothing (they are the app's or nobody's), ⌘← alone is line editing; a drag
// belongs to the tab it started in: a tab switch, or the window going to the background, ends
// it, so a later move past the top edge neither extends the selection nor scrolls.
@(test)
terminal_through_the_app :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator() // a focus event may queue a command (Set_Unread: the window is in front again)
	a, b: Term_View
	fda := test_term(&a)
	_ = test_term(&b)
	a.tab_id, b.tab_id = 9102, 9103
	s := core.Open_Session{id = 9101}
	append(&s.tabs, core.Tab{id = 9102, kind = core.Shell_Tab{}}, core.Tab{id = 9103, kind = core.Shell_Tab{}})
	s.active_tab = 9102
	saved_sessions, saved_current := state.open_sessions, state.current_session
	state.open_sessions = {}
	append(&state.open_sessions, s)
	state.current_session = 9101
	term_views[9102], term_views[9103] = &a, &b
	defer {
		delete_key(&term_views, 9102)
		delete_key(&term_views, 9103)
		delete(state.open_sessions[0].tabs)
		delete(state.open_sessions)
		state.open_sessions, state.current_session = saved_sessions, saved_current
		test_term_free(&a); test_term_free(&b)
	}
	app_key :: proc(k: sapp.Keycode, mods: u32) {
		e := sapp.Event{type = .KEY_DOWN, key_code = k, modifiers = mods}
		event(&e)
		e.type = .KEY_UP
		event(&e)
	}
	app_key(.LEFT, sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT)
	app_key(.BACKSPACE, sapp.MODIFIER_SUPER | sapp.MODIFIER_ALT)
	app_key(.RIGHT, sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL)
	testing.expect_value(t, sent(fda), "")
	app_key(.LEFT, sapp.MODIFIER_SUPER)
	testing.expect_value(t, sent(fda), "\x01")

	drags_follow_focus()
	mouse(&a, .MOUSE_DOWN, 2, 2)
	mouse(&a, .MOUSE_MOVE, 2, 3)
	testing.expect(t, a.selecting, "dragging")
	state.open_sessions[0].active_tab = 9103 // ⌘2
	drags_follow_focus()
	state.open_sessions[0].active_tab = 9102 // ⌘1
	drags_follow_focus()
	testing.expect(t, !a.selecting && !a.mouse_down, "a tab switch ends the drag")

	mouse(&a, .MOUSE_DOWN, 2, 2)
	mouse(&a, .MOUSE_MOVE, 2, 3)
	testing.expect(t, a.selecting, "dragging again")
	e := sapp.Event{type = .UNFOCUSED}
	event(&e)
	testing.expect(t, !a.selecting && !a.mouse_down, "the window going to the background ends the drag")
	e.type = .FOCUSED
	event(&e)
}

// R2 (UX P1, sec P2): what the keys reach while Atlas's page or a Lua dialog covers the panes,
// through the app's event handler and the input method. A project session on screen, a Home
// session whose Pi tab is Atlas's Chat terminal:
//   - Atlas opened by its focus (Atlas: Inbox, then Chat) with its Chat on screen: a character,
//     ⌘⌫ and the input method's text go to the Home tab, never the hidden project terminal;
//   - Atlas on a section without Chat, or a Lua dialog with no field (the palette): none of them
//     reach any terminal, and the input method's composition is cancelled;
//   - nothing covering the panes: the project terminal gets them as always.
// Ask Atlas… and Atlas: Chat put the Home session on screen as ⌘J does (Set_Home).
@(test)
atlas_chat_and_dialogs_contain_the_keys :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p, h: Term_View
	_ = test_term(&p)
	_ = test_term(&h)
	p.tab_id, h.tab_id = 9402, 9412
	ps := core.Open_Session{id = 9401}
	append(&ps.tabs, core.Tab{id = 9402, kind = core.Shell_Tab{}})
	ps.active_tab = 9402
	hs := core.Open_Session{id = 9411, home = true}
	append(&hs.tabs, core.Tab{id = 9412, kind = core.Pi_Tab{}})
	hs.active_tab = 9412
	saved_sessions, saved_current, saved_home, saved_open, saved_focus := state.open_sessions, state.current_session, state.home, state.home_open, state.focus_widget
	saved_live := ui_bridge_live
	state.open_sessions = {}
	append(&state.open_sessions, ps, hs)
	state.current_session, state.home, state.home_open = 9401, 9411, false
	state.focus_widget = ""
	ui_bridge_live = nil
	term_views[9402], term_views[9412] = &p, &h
	defer {
		delete_key(&term_views, 9402)
		delete_key(&term_views, 9412)
		for &x in state.open_sessions do delete(x.tabs)
		delete(state.open_sessions)
		state.open_sessions, state.current_session, state.home, state.home_open = saved_sessions, saved_current, saved_home, saved_open
		state.focus_widget, ui_bridge_live = saved_focus, saved_live
		surface_forget(9412)
		surface_forget(9402)
		test_term_free(&p); test_term_free(&h)
	}
	// a typed character (its KEY_DOWN, which the terminal leaves to the CHAR, clears what an
	// earlier ⌘⌫ marked handled: char_handled)
	type :: proc(c: rune, views: ..^Term_View) {
		app.key_taken, app.key_in_widget = false, false
		for v in views do v.char_handled = false
		e := sapp.Event{type = .CHAR, char_code = u32(c)}
		event(&e)
	}
	cmd_bs :: proc() {
		e := sapp.Event{type = .KEY_DOWN, key_code = .BACKSPACE, modifiers = sapp.MODIFIER_SUPER}
		event(&e)
	}
	shown :: proc(view: u64, on: bool) {
		surface_forget(view)
		if !on do return
		surface_place(view, .Terminal, 1, 0, .Surfaces, true)
		surface_registry.surfaces[surface_registry.by_view[view]].visible = true
	}
	// nothing covers the panes: the project's terminal
	shown(9402, true)
	type('a', &p, &h)
	cmd_bs()
	ime_commit("あ")
	testing.expect_value(t, sent(&p), "a\x15あ")
	testing.expect_value(t, sent(&h), "")
	// A work canvas replaced the panes. No text, Enter or interrupt reaches a hidden PTY.
	shown(9402, false)
	bridge: UI_Host_Bridge
	ui_bridge_live = &bridge
	mode := state.layout.left_tab
	for tab in ([]core.Left_Tab{.Files, .Jobs, .Tools}) {
		state.layout.left_tab = tab
		type('y', &p, &h)
		event(&sapp.Event{type = .KEY_DOWN, key_code = .ENTER})
		event(&sapp.Event{type = .KEY_DOWN, key_code = .C, modifiers = sapp.MODIFIER_CTRL})
		testing.expect_value(t, sent(&p), "")
	}
	state.layout.left_tab = mode
	ui_bridge_live = nil
	// Atlas opened by its focus over the project session, on its Chat: the Home tab's terminal
	state.focus_widget = "atlas"
	shown(9402, false)
	shown(9412, true)
	testing.expect(t, !ui_bridge_keys_contained() && ui_bridge_key_tab() != nil && ui_bridge_key_tab().id == 9412, "Atlas's Chat takes the keys")
	type('x', &p, &h)
	cmd_bs()
	ime_commit("い")
	testing.expect_value(t, sent(&h), "x\x15い")
	testing.expect_value(t, sent(&p), "")
	// Atlas on its Inbox: no terminal on screen, nothing reaches one
	shown(9412, false)
	cancels := ime.os_cancels
	type('y', &p, &h)
	cmd_bs()
	ime_set_marked("か", 1)
	ime_commit("う")
	testing.expect_value(t, sent(&h), "")
	testing.expect_value(t, sent(&p), "")
	testing.expect(t, ime.os_cancels == cancels + 1 && ime.marked == "", "the composition cancelled, never shown on a hidden terminal")
	// a Lua dialog with no field over the project's terminal: the same
	state.focus_widget = "palette"
	shown(9402, true)
	type('z', &p, &h)
	cmd_bs()
	ime_set_marked("さ", 1)
	ime_commit("え")
	testing.expect_value(t, sent(&p), "")
	testing.expect_value(t, ime.os_cancels, cancels + 2)
	// the Home session on screen (⌘J, Ask Atlas…, Atlas: Chat): its tab is the key tab
	state.focus_widget, state.current_session, state.home_open = "atlas", 9411, true
	shown(9402, false)
	shown(9412, true)
	type('w', &p, &h)
	testing.expect_value(t, sent(&h), "w")
	for id in ([]string{"ask_agent", "atlas_tab_chat"}) {
		a := action_by_id(id)
		if !testing.expectf(t, a != nil && a.ui == atlas_chat_open, "%s opens Atlas's Chat", id) do continue
		if cmd, ok := a.make(); ok {
			sh, is := cmd.(core.Set_Home)
			testing.expectf(t, is && sh.open, "%s: the Home session on screen (%v)", id, cmd)
		}
	}
}
