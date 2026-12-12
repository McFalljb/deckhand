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
