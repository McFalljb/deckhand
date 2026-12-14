package main

// State changes you can see (ui.odin flash, status_flash; term_view.odin's copy shine; actions'
// done toasts): the one-shot curve and its end, which statuses flash and which never do (working,
// idle, a repeat report, a stale one, a connect's, Reduce motion), the wash's contrast in every
// look, the mark's pop inside its box, frames only while a flash is seen, and the toasts. Same
// rules as core_test.odin: shared State, one thread.

import "base:runtime"
import "core:fmt"
import "core:testing"
import "core:time"
import "core"
import clay "../build/clay-odin"

// col at alpha a over the opaque surface bg.
@(private = "file")
wash_of :: proc(bg, col: core.Rgba, a: f32) -> core.Rgba {
	out := bg
	for i in 0 ..< 3 do out[i] = u8(f32(col[i]) * a + f32(bg[i]) * (1 - a) + 0.5)
	return out
}

// An overlay colour (with its alpha) over an opaque surface.
@(private = "file")
mix_over :: proc(over, bg: core.Rgba) -> core.Rgba {return wash_of(bg, {over.r, over.g, over.b, 255}, f32(over.a) / 255)}

@(private = "file")
fl_reset :: proc() -> (sid, sh_tab: u64) {
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	state^ = core.State{}
	app.window_active = true
	core.platform = {notify = proc(title, body: string) {}}
	p := core.Project{id = core.new_id(), group = .Projects, cwd = "/tmp/fl-proj", label = "fl-proj"}
	append(&state.projects, p)
	state.selected_project = p.id
	s := core.Open_Session{id = core.new_id(), project_id = p.id, pi_session_id = "pi-fl", cwd = "/tmp/fl-proj", title = "Flash the rows"}
	append(&state.sessions, core.Session{id = "pi-fl", path = "/tmp/fl-proj/s.jsonl", title = "Flash the rows"})
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Running})
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Shell_Tab{}, title = "shell 1", status = .Running})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	state.layout.left_open, state.layout.left_width, state.layout.left_tab = true, 300, .Sessions
	return s.id, s.tabs[1].id
}

@(private = "file")
fl_report :: proc(tab: u64, reps: ..core.Prog_Report) {
	r: core.Prog_Records
	defer core.prog_free(&r)
	for x in reps do core.prog_apply(&r, x)
	core.run_command(core.Program_Status{tab_id = tab, summary = core.prog_summary(&r)})
}

// The background of element name/i in the last layout ({} = none drawn).
@(private = "file")
bg_of :: proc(cmds: clay.ClayArray(clay.RenderCommand), name: string, i: u32) -> clay.Color {
	id := clay.ID(name, i).id
	for k in 0 ..< cmds.length {
		c := &cmds.internalArray[k]
		if c.commandType == .Rectangle && c.id == id do return c.renderData.rectangle.backgroundColor
	}
	return {}
}

// The largest drawn scale of a status mark in the last layout, and whether every mark keeps its box.
@(private = "file")
mark_pop :: proc(cmds: clay.ClayArray(clay.RenderCommand)) -> (top: f32, boxed: bool) {
	top, boxed = 1, true
	for k in 0 ..< cmds.length {
		c := &cmds.internalArray[k]
		if c.commandType != .Custom do continue
		ic, _, _ := icon_of_command(c)
		if ic < .Mark_Idle || ic > .Mark_Error do continue
		top = max(top, icon_scale_of_command(c))
		if c.boundingBox.width != px(MARK) || c.boundingBox.height != px(MARK) do boxed = false
	}
	return
}

// Actions whose outcome nothing on screen shows say it in a toast; their wording follows the toggle.
@(test)
action_done_toasts :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fl_reset()
	defer {
		core.inbox_drain()
		toast_clear()
		core.platform = {}
		state^ = core.State{}
	}
	run := proc(id: string) -> string {
		toast_clear()
		run_action(action_by_id(id))
		core.inbox_drain()
		return toast.text
	}
	testing.expect_value(t, run("reduce_motion"), "Reduce motion on")
	testing.expect(t, state.settings.reduce_motion, "it ran")
	testing.expect_value(t, run("reduce_motion"), "Reduce motion off")
	testing.expect_value(t, run("bell_finished"), "Finished in the bell: off")
	testing.expect_value(t, run("bell_finished"), "Finished in the bell: on")
	testing.expect_value(t, run("pin_session"), "Pinned")
	testing.expect(t, core.session_pinned("pi-fl") >= 0, "pinned")
	testing.expect_value(t, run("unpin_session"), "Unpinned")
	testing.expect_value(t, run("pin_project"), "Pinned")
	testing.expect_value(t, run("unpin_project"), "Unpinned")
	// an action that shows itself has no toast of its own
	testing.expect_value(t, run("toggle_left"), "")
}
