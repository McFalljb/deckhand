package core

// Agents read pages (browser_agent.odin; `./build.sh test`): a pi tab reads only its own session's
// browser tabs, the caps, console and network recording off until asked for, a read's text kept
// out of the log and other subscribers, the strip's state. No CEF here (the tabs have no page):
// the page itself (text, outline, hidden values, waits, screenshots, recording) is the scene
// tests/scripts/browser-agent.txt.

import "base:runtime"
import "core:c"
import "core:fmt"
import "core:strings"
import "core:testing"

// Two sessions (alpha on screen, beta), each with its pi tab and a browser tab.
@(private = "file")
ba_reset :: proc() -> (a, b, pa, pb, ta, tb: u64) {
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

@(test)
browser_agent_session_scope :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	_, b, pa, _, ta, tb := ba_reset()
	pi_a := Caller{kind = .Panel, tab_id = pa}
	OWN :: "a pi tab drives only its own session's browser tabs"
	// another session's tab: every reading command is refused for a pi tab
	cmds := []Command {
		Browser_Read{tab_id = tb},
		Browser_Screenshot{tab_id = tb},
		Browser_Page_Wait{tab_id = tb, what = "load"},
		Browser_Console{tab_id = tb},
		Browser_Network{tab_id = tb},
	}
	for c in cmds {
		r := run_command(c, pi_a)
		testing.expectf(t, !r.ok && r.error == OWN, "%s on another session's tab: %v", command_type(c), r)
	}
	testing.expect_value(t, len(tk_win.ops), 0) // refused before the window sees it
	// the comments and the tab list are the window's to scope: it is told who asks
	for c in ([]Command{Browser_Comments{tab_id = tb}, Browser_Comments{session = b}, Browser_Tabs{session = b}}) {
		tk_win.called, tk_win.caller = "", {}
		run_command(c, pi_a)
		testing.expect_value(t, tk_win.called, command_type(c))
		testing.expect(t, tk_win.caller.kind == .Panel && tk_win.caller.tab_id == pa, command_type(c))
	}
	// its own: accepted (pending until the page answers)
	r := run_command(Browser_Read{tab_id = ta, mode = "outline"}, pi_a)
	testing.expect(t, r.ok && r.pending, r.error)
	r = run_command(Browser_Screenshot{tab_id = ta}, pi_a)
	testing.expect(t, r.ok && r.pending, r.error)
	r = run_command(Browser_Page_Wait{tab_id = ta, what = "selector", value = "#x"}, pi_a)
	testing.expect(t, r.ok && r.pending, r.error)
	testing.expect_value(t, len(tk_win.ops), 3)
	r = run_command(Browser_Read{tab_id = tb}, {kind = .Control})
	testing.expect(t, r.ok && r.pending, r.error)
	// not a browser tab
	r = run_command(Browser_Read{tab_id = pa}, pi_a)
	testing.expect_value(t, r.error, "not a browser tab")
}

// The wire: browser_wait's "for", browser_screenshot's rect. A waited-for text (it may be what the
// user typed) is never in events or the log.
@(test)
browser_agent_parse_and_redact :: proc(t: ^testing.T) {
	c, err := parse_command(`{"type":"browser_wait","tab_id":7,"for":"text","value":"Done","timeout_ms":500}`, context.temp_allocator)
	testing.expect_value(t, err, "")
	w, is_wait := c.(Browser_Page_Wait)
	testing.expect(t, is_wait && w.tab_id == 7 && w.what == "text" && w.value == "Done" && w.timeout_ms == 500)
	ev := command_json(c, redact = true)
	testing.expect(t, !strings.contains(ev, "Done") && strings.contains(ev, `"value_bytes":4`), ev)
	c, err = parse_command(`{"type":"browser_screenshot","tab_id":7,"rect":{"x":1,"y":2,"w":30,"h":40}}`, context.temp_allocator)
	testing.expect_value(t, err, "")
	s, is_shot := c.(Browser_Screenshot)
	testing.expect(t, is_shot && s.has_rect && s.rect == {1, 2, 30, 40})
}

// A read's text is the page's: its requester gets it, the log and other subscribers its size.
@(test)
browser_agent_page_text_stays_private :: proc(t: ^testing.T) {
	ev := Finished_Event{request_id = 9, result = {ok = true, data = `{"text":"secret page text"}`}, private = true}
	logged, full := event_json(ev), event_json(ev, full = true)
	testing.expect(t, !strings.contains(logged, "secret") && strings.contains(logged, `"private_bytes":27`), logged)
	testing.expect(t, strings.contains(full, "secret page text"), full)
	plain := event_json(Finished_Event{request_id = 9, result = {ok = true, data = `{"path":"/x.png"}`}})
	testing.expect(t, strings.contains(plain, "/x.png"), plain)
}
