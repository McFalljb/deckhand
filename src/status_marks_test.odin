package main

// Status marks (agent_status.odin status_mark, ui.odin status_mark_el, icons.odin draw_mark): the
// mark each status and kind gets, progress in the view (bounded), since (a change moves it, a
// repeat report does not), another machine's status (cleaned, bounded, its since skew-safe), and
// the rows and tabs as drawn: the mark, the open row's "3m · what it asks", and no tab or row
// moving when its status changes. Same rules as core_test.odin: shared State, one thread.

import "base:runtime"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import clay "../build/clay-odin"

// A fresh State: one project, one open session (current) with its pi tab and a shell.
@(private = "file")
sm_reset :: proc() -> (sid, pi_tab, sh_tab: u64) {
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	state^ = core.State{}
	app.window_active = true
	core.platform = {notify = proc(title, body: string) {}}
	p := core.Project{id = core.new_id(), group = .Projects, cwd = "/tmp/sm-proj", label = "sm-proj"}
	append(&state.projects, p)
	state.selected_project = p.id
	s := core.Open_Session{id = core.new_id(), project_id = p.id, pi_session_id = "pi-sm", cwd = "/tmp/sm-proj", title = "Mark the rows"}
	append(&state.sessions, core.Session{id = "pi-sm", path = "/tmp/sm-proj/s.jsonl", title = "Mark the rows"})
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Running})
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Shell_Tab{}, title = "shell 1", status = .Running})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	return s.id, s.tabs[0].id, s.tabs[1].id
}

@(private = "file")
sm_report :: proc(tab: u64, reps: ..core.Prog_Report) {
	r: core.Prog_Records
	defer core.prog_free(&r)
	for x in reps do core.prog_apply(&r, x)
	core.run_command(core.Program_Status{tab_id = tab, summary = core.prog_summary(&r)})
}

@(test)
status_progress_and_since :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_, _, sh_id := sm_reset()
	defer core.platform = {}
	_, sh, _ := core.find_tab(sh_id)
	// progress: while working only, 0..1
	sm_report(sh_id, {state = .Working, progress = 40, msg = "building"})
	v := core.tab_status_view(sh^)
	testing.expect_value(t, v.progress, f32(0.4))
	testing.expect_value(t, core.status_mark(v), core.Status_Mark.Progress)
	sh.prog.progress = 120 // never more than all of it, whatever the field holds
	testing.expect_value(t, core.tab_status_view(sh^).progress, f32(1))
	sm_report(sh_id, {state = .Blocked, kind = .Permission, progress = 50, msg = "Apply these edits?"})
	v = core.tab_status_view(sh^)
	testing.expect_value(t, v.progress, f32(-1))
	testing.expect_value(t, core.status_mark(v), core.Status_Mark.Permission)

	// since: set when the status changes, kept on a repeat report or a new message
	long_ago := time.time_add(time.now(), -time.Hour)
	sh.status_since = long_ago
	sm_report(sh_id, {state = .Blocked, kind = .Permission, msg = "Apply these edits?"})
	sm_report(sh_id, {state = .Blocked, kind = .Permission, msg = "Apply these other edits?"})
	testing.expect_value(t, sh.status_since, long_ago)
	testing.expect_value(t, core.tab_status_view(sh^).since, long_ago)
	// another kind is another status
	sm_report(sh_id, {state = .Blocked, kind = .Question, msg = "Which one?"})
	testing.expectf(t, time.diff(sh.status_since, time.now()) < time.Minute, "a new kind: since now, got %v", sh.status_since)
	sh.status_since = long_ago
	sm_report(sh_id, {state = .Working, progress = 10})
	testing.expect(t, sh.status_since != long_ago, "working again: since now")
	sh.status_since = long_ago
	sm_report(sh_id, {state = .Working, progress = 90}) // progress is not a new status
	testing.expect_value(t, sh.status_since, long_ago)
	// the tooltip says how long, in words
	sh.status_since = time.time_add(time.now(), -3 * time.Minute - 5 * time.Second)
	sm_report(sh_id, {state = .Working, progress = 90})
	tip := core.status_explain(sh^)
	testing.expectf(t, strings.has_suffix(tip, "working · OSC 7501, for 3m"), "%q", tip)
}

@(test)
status_mirror_cleaned_and_skew_safe :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	now := time.now()
	// a hostile summary: an unknown state, a kind off blocked, progress out of range, a message
	// with escapes, bidi and newlines, a time in the future
	bad := core.Prog_Summary{state = core.Prog_State(42), progress = 7}
	testing.expect_value(t, core.mirror_prog(bad, now, context.temp_allocator).state, core.Prog_State.None)
	h := core.Prog_Summary {
		state    = .Working,
		kind     = .Auth,
		progress = 120,
		app      = "deploy\x1b]0;pwned\x07",
		msg      = strings.concatenate({"Approve\u202e?\n\x1b[31mrm -rf /\x00 ", strings.repeat("x", 600, context.temp_allocator)}, context.temp_allocator),
		records  = 99999,
		at       = time.time_add(now, time.Hour),
	}
	m := core.mirror_prog(h, now, context.temp_allocator)
	testing.expect_value(t, m.state, core.Prog_State.Working)
	testing.expect_value(t, m.kind, core.Prog_Kind.None)
	testing.expect_value(t, m.progress, i8(-1))
	testing.expect_value(t, m.records, core.PROG_RECORDS_MAX)
	testing.expect(t, m.at == now, "never ahead of this Mac's clock")
	testing.expect(t, len(m.msg) <= core.PROG_MSG_MAX, "bounded")
	for r in m.msg do testing.expectf(t, r >= ' ' && r != 0x7f && r != 0x202e, "a control or bidi character kept: %q", m.msg)
	for r in m.app do testing.expectf(t, r >= ' ' && r != 0x7f, "%q", m.app)
	testing.expect(t, strings.has_prefix(m.msg, "Approve"), m.msg)
	m2 := core.mirror_prog({state = .Blocked, kind = .Permission, progress = 30}, now, context.temp_allocator)
	testing.expect_value(t, m2.kind, core.Prog_Kind.Permission)
	testing.expect_value(t, m2.progress, i8(30))

	// since: first seen, theirs, never ahead or absurd; then this Mac's clock
	k := u16(3)
	_, s := core.mirror_since(k, time.time_add(now, time.Hour), {}, false, now)
	testing.expect(t, s == now, "ahead: now")
	_, s = core.mirror_since(k, time.time_add(now, -5 * time.Minute), {}, false, now)
	testing.expect(t, s == time.time_add(now, -5 * time.Minute), "theirs")
	_, s = core.mirror_since(k, time.time_add(now, -3 * 365 * 24 * time.Hour), {}, false, now)
	testing.expect(t, s == {}, "absurdly old: not known")
	_, s = core.mirror_since(k, {}, {}, false, now)
	testing.expect(t, s == {}, "none: not known")
	old := time.time_add(now, -time.Hour)
	_, s = core.mirror_since(k, time.time_add(now, time.Hour), {key = k, since = old}, true, now)
	testing.expect(t, s == old, "unchanged: kept, whatever their clock says")
	last := time.time_add(now, -time.Minute)
	_, s = core.mirror_since(k, old, {key = k + 1, since = old, at = last}, true, now)
	testing.expect(t, s == last, "changed since the last merge: not before it")

	// through a merge: the tab's mark and message as this Mac shows them
	state^ = core.State{}
	state.settings.remote_machines = true
	state.machines = make([]core.Machine_View, 1)
	state.machines[0] = {no = 3, name = "nuc", target = "me@nuc", status = .Online}
	r: core.State
	append(&r.projects, core.Project{id = 5, group = .Projects, cwd = strings.clone("/home/me/garden"), label = strings.clone("garden")})
	os := core.Open_Session{id = 9, project_id = 5, pi_session_id = strings.clone("abc"), cwd = strings.clone("/home/me/garden"), title = strings.clone("Plant the beans")}
	tab := core.Tab{id = 10, kind = core.Claude_Tab{harness = .Claude}, title = strings.clone("claude"), status = .Running, status_since = time.time_add(now, 10 * time.Minute)}
	tab.prog = {state = .Blocked, kind = .Permission, progress = -1, app = strings.clone("claude-code"), msg = strings.clone("Apply\u202e these\nedits?"), at = now}
	append(&os.tabs, tab)
	os.active_tab = 10
	append(&r.open_sessions, os)
	mm: core.Machine_Mirror
	core.mirror_merge(3, &r, &mm)
	defer {
		core.mirror_unmerge(3)
		core.mirror_free(&mm)
		core.replica_free(&r, runtime.heap_allocator())
		state^ = core.State{}
	}
	tid, _ := core.id_pack(3, 10)
	_, mt, _ := core.find_tab(tid)
	if !testing.expect(t, mt != nil, "merged") do return
	v := core.tab_status_view(mt^)
	testing.expect_value(t, core.status_mark(v), core.Status_Mark.Permission)
	testing.expect_value(t, v.msg, "Apply these edits?")
	testing.expectf(t, v.since != {} && time.diff(v.since, time.now()) >= 0, "never ahead: %v", v.since)
	first := v.since
	// a delta with the same status keeps it; a new one is this Mac's now
	core.mirror_merge(3, &r, &mm)
	_, mt, _ = core.find_tab(tid)
	testing.expect(t, mt.status_since == first, "the same status: kept")
	r.open_sessions[0].tabs[0].prog.state = .Working
	r.open_sessions[0].tabs[0].status_since = time.time_add(now, -48 * time.Hour) // their clock: ignored now
	core.mirror_merge(3, &r, &mm)
	_, mt, _ = core.find_tab(tid)
	testing.expect_value(t, core.status_mark(core.tab_status_view(mt^)), core.Status_Mark.Working)
	testing.expectf(t, time.diff(mt.status_since, time.now()) < time.Minute, "changed while watched: %v", mt.status_since)
}

// The custom elements of a layout that are status marks: icon and parameter, in order.
@(private = "file")
marks_drawn :: proc(cmds: clay.ClayArray(clay.RenderCommand)) -> (out: [dynamic][2]int) {
	out.allocator = context.temp_allocator
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.commandType != .Custom do continue
		ic, _, param := icon_of_command(c)
		if ic < .Mark_Idle || ic > .Mark_Error do continue
		b := c.boundingBox
		append(&out, b.width == px(MARK) && b.height == px(MARK) ? [2]int{int(ic), int(param)} : [2]int{-1, -1}) // -1: not one box
	}
	return
}

@(private = "file")
has_mark :: proc(got: [dynamic][2]int, ic: core.Icon, param := -1) -> bool {
	for x in got do if x[0] == int(ic) && (param < 0 || x[1] == param) do return true
	return false
}

@(private = "file")
texts_drawn :: proc(cmds: clay.ClayArray(clay.RenderCommand)) -> string {
	all := strings.builder_make(context.temp_allocator)
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.commandType != .Text do continue
		tx := c.renderData.text
		strings.write_string(&all, string(tx.stringContents.chars[:tx.stringContents.length]))
		strings.write_byte(&all, '\n')
	}
	return strings.to_string(all)
}

@(private = "file")
box_of_id :: proc(name: string, i: u32) -> clay.BoundingBox {
	return clay.GetElementData(clay.ID(name, i)).boundingBox
}

// A status that changed while the link was down (or between two deltas) keeps that
// machine's own time for the change, bounded by when this Mac last saw the old status and by now.
@(test)
status_mirror_change_keeps_their_time :: proc(t: ^testing.T) {
	now := time.now()
	k := u16(3)
	seen_at := time.time_add(now, -4 * time.Hour) // the last merge that showed the old status
	prev := core.Mirror_Since{key = k + 1, since = time.time_add(now, -5 * time.Hour), at = seen_at}
	_, s := core.mirror_since(k, time.time_add(now, -3 * time.Hour), prev, true, now)
	testing.expectf(t, s == time.time_add(now, -3 * time.Hour), "theirs, inside the bounds: %v", s)
	_, s = core.mirror_since(k, time.time_add(now, -6 * time.Hour), prev, true, now)
	testing.expect(t, s == seen_at, "before the last time the old status was seen: that time")
	_, s = core.mirror_since(k, time.time_add(now, time.Hour), prev, true, now)
	testing.expect(t, s == now, "ahead: now")
	_, s = core.mirror_since(k, {}, prev, true, now)
	testing.expect(t, s == now, "none sent: now")
}
