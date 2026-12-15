package core

// Panes' commands are tests/cmd/panes.cmd. Here: what no command can make, a tab with no pane.

import "core:testing"

// A tab with no pane in a session that has panes (added around pane_add_tab) is adopted by the
// focused pane: focus_tab shows it, closing it hands over, s.active_tab never names a closed tab.
@(test)
panes_orphan_tab_adopted :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	s := tr_session(10, "one", "101:pi.idle", "102")
	append(&s.tabs, tr_tab("103")) // no pane
	testing.expect(t, session_check(s) != "", "the orphan breaks the check until adopted")
	testing.expect(t, run_command(Focus_Tab{tab_id = 103}, {kind = .UI}).ok, "focus")
	testing.expect_value(t, s.active_tab, 103)
	testing.expect_value(t, s.panes[0].active, 103)
	testing.expect_value(t, session_check(s), "")
	// another orphan named by s.active_tab (written around session_show_tab), then closed
	append(&s.tabs, tr_tab("104"))
	s.active_tab = 104
	testing.expect(t, run_command(Close_Tab{tab_id = 104}, {kind = .UI}).ok, "close")
	_, gone, _ := find_tab(s.active_tab)
	testing.expect(t, gone != nil, "s.active_tab names an open tab")
	testing.expect_value(t, session_check(s), "")
}

@(test)
pane_modes_and_callers :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	s := tr_session(10, "one", "101:pi.idle", "102:editor", "103:editor")
	state.current_session = s.id
	ui := Caller{kind = .UI}
	for widget, i in ([]string{"files_filter", "sidebar_filter"}) {
		testing.expect(t, run_command(Set_Focus{widget}, ui).ok)
		testing.expect_value(t, s.active_tab, u64(102-i))
		testing.expect_value(t, session_check(s), "")
	}
	s.active_tab = 102
	testing.expect(t, session_check(s) != "", "wrong tree's active tab is stale")
	s.active_tab = 101
	old := s.ide.panes[0].id
	s.ide.panes[0].id = s.panes[0].id
	testing.expect(t, session_check(s) != "", "pane ids cannot alias across trees")
	s.ide.panes[0].id = old
	for mode in ([]Left_Tab{.Jobs, .Tools, .Project_Settings, .Docks}) do for kind in ([]Caller_Kind{.Script, .Control}) {
		testing.expect(t, run_command(Set_Left_Tab{tab = mode}, ui).ok)
		testing.expect(t, run_command(Focus_Tab{tab_id = 102}, {kind = kind}).ok)
		testing.expect_value(t, state.layout.left_tab, mode)
		testing.expect_value(t, session_check(s), "")
	}
	assert(run_command(Set_Left_Tab{tab = .Sessions}, ui).ok)
	assert(run_command(Focus_Tab{tab_id = 102}, {kind = .Script}).ok)
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Files)
	assert(run_command(Focus_Tab{tab_id = 101}, {kind = .Control}).ok)
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Sessions)
	assert(run_command(Focus_Tab{tab_id = 102}, {kind = .Control}).ok)
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Files)
	state.current_session = 0
	pane_tab_gone(s, 102)
	ordered_remove(&s.tabs, 1)
	testing.expect_value(t, s.active_tab, 103)
	// The same handover when the focused file is the only tab in its leaf.
	for close_tab in ([]bool{false, true}) {
		other := pane_split(s, s.ide.focused_pane, .Right)
		pane_add_tab(s, Tab{id = 104, kind = Editor_Tab{}}, pane = other)
		pane_focus(s, other)
		testing.expect_value(t, s.active_tab, 104)
		if !close_tab do pane_close(s, other)
		pane_tab_gone(s, 104)
		ordered_remove(&s.tabs, 2)
		testing.expect_value(t, s.active_tab, 103)
		testing.expect_value(t, session_check(s), "")
	}
	remote := tr_session(20, "remote", "201:pi.idle", "202:editor")
	remote.machine = 1
	session_panes_free(remote)
	session_panes_init(remote)
	testing.expect_value(t, session_check(remote), "")
	view, _ := ui_view_json(&state, "tabs", {})
	testing.expect_value(t, json_path(view, "items.3.set"), "session")
}
