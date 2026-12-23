package core

// The core's window hooks (window_hooks.odin): redraws reach the window only through them, once
// per command that changed State, as app.redraw did (toasts are messages: window_link.odin).

import "base:runtime"
import "core:testing"

@(private = "file")
wh_redraws: int

@(private = "file")
wh_fake :: proc() -> Window_Hooks {
	h := window
	h.state_changed = proc() {wh_redraws += 1}
	return h
}

@(private = "file")
wh_reset :: proc() {
	context.allocator = tk_reset()
	wh_redraws = 0
}

@(test)
window_hooks_redraw_once_per_changed_command :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	saved := window
	defer window = saved
	window = wh_fake()
	wh_reset()
	r := run_command(Set_Left_Tab{tab = .Files})
	testing.expect(t, r.ok)
	testing.expect_value(t, wh_redraws, 1)
	// nothing changed: no redraw
	r = run_command(Set_Left_Tab{tab = .Files})
	testing.expect(t, r.ok)
	testing.expect_value(t, wh_redraws, 1)
	r = run_command(Get_State{})
	testing.expect_value(t, wh_redraws, 1)
	// a refused command: none either
	r = run_command(Set_Focus{widget = "no such widget"})
	testing.expect(t, !r.ok)
	testing.expect_value(t, wh_redraws, 1)
	r = run_command(Set_Layout{left_open = false})
	testing.expect_value(t, wh_redraws, 2)
}

// No window: a toast and a redraw signal go nowhere, and nothing breaks.
@(test)
window_hooks_no_window :: proc(t: ^testing.T) {
	tk_window(t)
	saved := window
	defer window = saved
	tk_window_off()
	window = wh_fake()
	window.state_changed = nil
	wh_reset()
	window_toast("nobody")
	window_state_changed()
	testing.expect_value(t, wh_redraws, 0)
}

@(test)
window_hooks_tab_host_commands_need_a_window :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	wh_reset()
	tk_window_off()
	r := run_command(Browser_Tabs{}, {kind = .Script})
	testing.expect(t, !r.ok)
	// on a Mac one may attach; no other OS has one, so nothing will ever answer there (tab_host_absent)
	testing.expect_value(t, json_path(r.data, "code"), ODIN_OS == .Darwin ? "no_window" : "browser_not_here")
	// with one, the window's host answers
	tk_window_on()
	r = run_command(Browser_Tabs{}, {kind = .Script})
	testing.expectf(t, r.ok, "%v", r)
}
