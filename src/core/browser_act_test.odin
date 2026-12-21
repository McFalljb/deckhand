package core

// Agents act on pages (tabhost_route.odin): who may act on which tab. The rest is the window's.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:testing"

// Two sessions (alpha on screen, beta), each with its pi tab and a browser tab.
@(private = "file")
act_reset :: proc() -> (a, b, pa, pb, ta, tb: u64) {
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

@(private = "file")
tmp_file :: proc(name: string) -> string {
	dir := fmt.tprintf("build/test-data/act-%d-%d", os.get_pid(), new_id())
	os.make_directory_all(dir)
	p := fmt.tprintf("%s/%s", dir, name)
	_ = os.write_entire_file(p, transmute([]u8)string("x"))
	abs, _ := os.get_absolute_path(p, context.temp_allocator)
	return abs
}

// A pi tab acts only on its own session's browser tabs; its own: accepted, pending.
@(test)
browser_act_session_scope :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	_, _, pa, _, ta, tb := act_reset()
	pi_a := Caller{kind = .Panel, tab_id = pa}
	OWN :: "a pi tab drives only its own session's browser tabs"
	f := tmp_file("a.txt")
	paths := []string{f}
	for tab in ([]u64{tb, ta}) {
		cmds := []Command {
			Browser_Click{tab_id = tab, target = {selector = "#buy"}},
			Browser_Type{tab_id = tab, selector = "#name", text = "hi"},
			Browser_Press{tab_id = tab, keys = "Tab"},
			Browser_Scroll{tab_id = tab, dy = 300},
			Browser_Select{tab_id = tab, selector = "#size", label = "Large", has_label = true},
			Browser_Hover{tab_id = tab, target = {x = 10, y = 10, has_xy = true}},
			Browser_Upload{tab_id = tab, selector = "#file", paths = paths},
		}
		for c in cmds {
			r := run_command(c, pi_a)
			if tab == tb do testing.expectf(t, !r.ok && r.error == OWN, "%s on another session's tab: %v", command_type(c), r)
			else do testing.expectf(t, r.ok && r.pending, "%s on its own tab: %v", command_type(c), r)
		}
	}
	testing.expect_value(t, len(tk_win.ops), 7)
}
