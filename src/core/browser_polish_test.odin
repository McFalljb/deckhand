package core

// Browser tab polish (browser_polish.odin; `./build.sh test`): safe download names and never
// overwriting, zoom steps, the right-click menu's "Open link in new tab" staying in the tab's own
// session, the blocked popup opening there, the commands being the user's only, the wire format.
// No CEF here: what needs a page is in tests/scripts/browser-polish*.txt.

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:testing"

@(private = "file")
bp_reset :: proc() -> (a, b: u64) {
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
	state.current_session = state.open_sessions[0].id
	return state.open_sessions[0].id, state.open_sessions[1].id
}

// The blocked popup opens in the opener's session, not the one on screen; × only drops the bar.
@(test)
browser_popup_opens_in_session :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	a, b := bp_reset()
	r := run_command(Browser_Open{session = b, url = "https://b.example"}, {kind = .UI})
	tb := r.created_id
	r = run_command(Browser_Popup{tab_id = tb, open = true}, {kind = .UI})
	testing.expect(t, !r.ok && r.error == "no popup was blocked", r.error)
	run_command(Browser_Update{tab_id = tb, what = {.Blocked}, blocked = "https://pop.example/"}, {kind = .Internal})
	r = run_command(Browser_Popup{tab_id = tb, open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	s, tab, _ := find_tab(r.created_id)
	testing.expect(t, s != nil && s.id == b && state.current_session == a, "in beta, alpha stays on screen")
	testing.expect_value(t, tab.kind.(Browser_Tab).url, "https://pop.example/")
	_, tab, _ = find_tab(tb)
	testing.expect_value(t, tab.kind.(Browser_Tab).blocked_popup, "")
	run_command(Browser_Update{tab_id = tb, what = {.Blocked}, blocked = "https://pop.example/2"}, {kind = .Internal})
	n := len(find_session(b).tabs)
	r = run_command(Browser_Popup{tab_id = tb, open = false}, {kind = .UI})
	testing.expect(t, r.ok && len(find_session(b).tabs) == n, "× opens nothing")
	_, tab, _ = find_tab(tb)
	testing.expect_value(t, tab.kind.(Browser_Tab).blocked_popup, "")
}

// file: addresses open from a file: page only (the popup bar).
@(test)
browser_file_links_only_from_file_pages :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	a, _ := bp_reset()
	r := run_command(Browser_Open{session = a, url = "https://a.example"}, {kind = .UI})
	tw := r.created_id
	r = run_command(Browser_Open{session = a, url = "file:///tmp/a.html"}, {kind = .UI})
	tf := r.created_id
	run_command(Browser_Update{tab_id = tw, what = {.Blocked}, blocked = "file:///etc/passwd"}, {kind = .Internal})
	r = run_command(Browser_Popup{tab_id = tw, open = true}, {kind = .UI})
	testing.expect(t, !r.ok && strings.contains(r.error, "file:"), r.error)
	run_command(Browser_Update{tab_id = tf, what = {.Blocked}, blocked = "file:///tmp/b.html"}, {kind = .Internal})
	r = run_command(Browser_Popup{tab_id = tf, open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
}
