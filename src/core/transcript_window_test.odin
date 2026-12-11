package core

// The window area of the command transcripts (transcript_test.odin, TR_AREAS). `fixture window`
// attaches a fake window on the in-process link: what the core sends it that is not the state
// stream (the replica checks that) is written as `! window ...`; a request that wants an answer is
// answered ok. `set window front|behind` is the window's facts. A command that answered pending and
// finishes later writes `! finished` when it does, window or not.

import "core:fmt"
import "core:strings"
import "core:testing"
import cw "../corewire"

@(private = "file")
tw_end: cw.Mem_End
@(private = "file")
tw_on: bool

tr_area_window :: proc() -> Tr_Area {
	return {
		tables = {fixtures = TW_FIXTURES[:], sets = TW_SETS[:]},
		begin = proc(_: ^Tr) {window.test_event = tw_event},
		stop = proc(_: ^Tr) {
			window.test_event = nil
			if tw_on do core_detach_window()
			tw_on = false
		},
	}
}

@(private = "file")
TW_FIXTURES := [?]Tr_Verb {
	// window: a fake window attached
	{"window", "", 0, proc(tr: ^Tr, _: []string, _: map[string]string) {
		if tw_on do return
		ok: bool
		tw_end, ok = core_attach_window(tw_frames)
		if !ok do tr_fail(tr, "window: a window is attached")
		tw_on = ok
	}},
}

@(private = "file")
TW_SETS := [?]Tr_Verb {
	// window front | behind: whether it has the keyboard (its facts)
	{"window", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		if !tw_on || len(args) != 1 || (args[0] != "front" && args[0] != "behind") {
			tr_fail(tr, "set window front|behind, after fixture window")
			return
		}
		f := Window_Facts{active = args[0] == "front"}
		tw_send(window_msg_facts(&f))
		window_link_pump()
	}},
}

tw_send :: proc(text: string) {
	assert(cw.mem_send(tw_end, cw.JSON_CHANNEL, .Data, transmute([]u8)text) == .None)
}

// A Finished_Event: a pending command ended.
@(private = "file")
tw_event :: proc(ev: Event) {
	f, is := ev.(Finished_Event)
	if !is || tr_cur == nil do return
	fmt.sbprintf(&tr_cur.out, "  ! finished req=%d %s\n", f.request_id, result_json(f.result))
}

@(private = "file")
tw_frames :: proc() {
	for {
		f, err := cw.mem_recv(tw_end, context.temp_allocator)
		if err != .None do return
		if tr_cur == nil do continue
		out := &tr_cur.out
		text := string(f.payload)
		if f.channel != cw.JSON_CHANNEL {
			fmt.sbprintf(out, "  ! window frame ch=%d %v %q\n", f.channel, cw.Kind(f.kind), text)
			continue
		}
		m, _ := window_msg_parse(text)
		#partial switch m.kind {
		case .Toast:
			fmt.sbprintf(out, "  ! window toast %q%s\n", m.text, m.err ? " error" : "")
		case .Confirmation_Parked:
			fmt.sbprintf(out, "  ! window parked %q%s\n", m.text, m.err ? " by_user" : "")
		case .Term:
			fmt.sbprintf(out, "  ! window %s\n", text)
		case .Tab_Host_Call:
			fmt.sbprintf(out, "  ! window %s (no answer)\n", json_path(text, "type"))
		case .Window_Request:
			id, q, _ := window_request_parse(text)
			fmt.sbprintf(out, "  ! window %v", q.op)
			if q.tab_id != 0 do fmt.sbprintf(out, " tab=%d", q.tab_id)
			if q.text != "" do fmt.sbprintf(out, " text=%q", q.text)
			if q.path != "" do fmt.sbprintf(out, " path=%q", q.path)
			if q.message != "" do fmt.sbprintf(out, " message=%q", q.message)
			if q.count != 0 do fmt.sbprintf(out, " count=%d", q.count)
			fmt.sbprintf(out, "\n")
			rep := Window_Reply{ok = true}
			if id != "" do tw_send(window_msg_reply(id, &rep))
		}
	}
}

// The window's lines (and finished) are written under the line that caused them; its facts are
// what the core reads; a set before the fixture is the script's mistake.
@(test)
cmd_harness_window :: proc(t: ^testing.T) {
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	tr_run(&tr, {"set window behind", "fixture window", "set window behind"})
	behind := !window_is_active()
	tr_run(&tr, {"set window front", `> {"type":"set_sidebar_view","view":"attention"}`})
	window_sound("Tink")
	window_link_pump()
	emit_event(Finished_Event{request_id = 7, result = {ok = true}})
	out := strings.clone(strings.to_string(tr.out), context.temp_allocator)
	tr_stop(&tr)
	testing.expect(t, behind && window_is_active(), "the facts")
	testing.expectf(t, tr.failures == 1 && strings.contains(out, "FAILED: set window front|behind, after fixture window") && strings.contains(out, "  ! window Sound text=\"Tink\"\n") && strings.contains(out, "  ! finished req=7 {\"ok\":true}\n"), "%s", out)
	testing.expect(t, !window_attached(), "detached at the end")
}
