package core

// The window's side of tab host routing (tabhost_link.odin, src/core/tabhost_route.odin): in the
// window's unit tests the core reaches the window's tabs over the same link as in the app
// (client_attach_host: the tab host only; `state` stays the core's).

import "base:runtime"
import "core:fmt"
import "core:testing"

// Two sessions (alpha on screen, beta), each with its pi tab and a browser tab the user opened.
@(private = "file")
tl_reset :: proc() -> (a, b, pa, pb, ta, tb: u64) {
	context.allocator = runtime.heap_allocator()
	inbox_drain()
	state = State{}
	platform, win_os = {}, {}
	for name in ([]string{"alpha", "beta"}) {
		s := Open_Session{id = new_id(), pi_session_id = fmt.aprintf("pi-%s", name), cwd = fmt.aprintf("/tmp/%s", name)}
		append(&s.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = "pi", status = .Running, agent = .Idle})
		s.active_tab = s.tabs[0].id
		append(&state.open_sessions, s)
	}
	a, b = state.open_sessions[0].id, state.open_sessions[1].id
	state.current_session = a
	pa, pb = state.open_sessions[0].tabs[0].id, state.open_sessions[1].tabs[0].id
	ta = run_command(Browser_Open{session = a, url = "https://a.example"}, {kind = .UI}).created_id
	tb = run_command(Browser_Open{session = b, url = "https://b.example"}, {kind = .UI}).created_id
	return
}


// A browser_open from an agent reaches the window as tab_host.call: the window makes the page,
// the core its record (in the agent's own session, behind the user's view).
@(test)
tab_host_browser_open_goes_by_message :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	a, b, pa, _, _, _ := tl_reset()
	state.current_session = b
	r := run_command(Browser_Open{url = "https://example.com/x"}, {kind = .Panel, tab_id = pa})
	testing.expectf(t, r.ok, "%v", r)
	s, tab, _ := find_tab(r.created_id)
	testing.expect(t, s != nil && s.id == a, "in the agent's own session")
	bt, is := tab.kind.(Browser_Tab)
	testing.expect(t, is && bt.url == "https://example.com/x", "the record (the core's)")
	testing.expect_value(t, tk_win.called, "browser_open") // the page (the window's)
	testing.expect_value(t, state.current_session, b) // the user's view stays
	testing.expect_value(t, tab_host_waiting(), 0)
}

// What CEF reports goes to the core as a tab_host.event (the tab_host caller): the record follows,
// the title from the page's.
@(test)
tab_host_page_report_is_the_tab_hosts :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	_, _, _, _, ta, _ := tl_reset()
	tk_window_event(Browser_Update{tab_id = ta, what = {.Url, .Title}, url = "https://user:pw@example.com/moved", title = "Page title"})
	inbox_drain()
	_, tab, _ := find_tab(ta)
	bt := tab.kind.(Browser_Tab)
	testing.expect_value(t, bt.url, "https://example.com/moved") // never a user name or password
	testing.expect_value(t, tab.title, "Page title")
}
