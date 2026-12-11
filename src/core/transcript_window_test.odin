package core

// The window area of the command transcripts (transcript_test.odin, TR_AREAS). `fixture window`
// attaches a fake window on the in-process link: what the core sends it that is not the state
// stream (the replica checks that) is written as `! window ...`, a request with every field it
// carries, a message of a kind it does not know as `! window unknown`, one it cannot read fails;
// a request that wants an answer is answered ok. `set window front|behind` is the window's facts.
// From the fixture on, a command that answered pending and finishes later writes `! finished` when
// it does, window or not. A script without the fixture has none of it.

import "core:fmt"
import "core:reflect"
import "core:slice"
import "core:strings"
import "core:testing"
import cw "../corewire"

@(private = "file")
tw_end: cw.Mem_End
@(private = "file")
tw_on: bool
@(private = "file")
tw_saved_event: proc(ev: Event) // window.test_event before the script

// What the window does with a tab_host.call (the tabhost area's; nil: nothing, written so).
tw_host_call: proc(text: string)

tr_area_window :: proc() -> Tr_Area {
	return {
		tables = {fixtures = TW_FIXTURES[:], sets = TW_SETS[:]},
		begin = proc(_: ^Tr) {tw_saved_event = window.test_event},
		stop = proc(_: ^Tr) {
			if l := window_link_for_test(); l != nil do l.hub = false
			if tw_on do core_detach_window()
			tw_on = false
			window.test_event = tw_saved_event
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
		window.test_event = tw_event
	}},
}

@(private = "file")
TW_SETS := [?]Tr_Verb {
	// window front | behind: whether it has the keyboard (its facts); hub | here: the link is
	// another machine's hub's, or this Mac's window's; close: the link refuses what is sent;
	// detach: the window goes; send TEXT: the window sends that message
	{"window", "", 2, proc(tr: ^Tr, args: []string, _: map[string]string) {
		a := args[0] if len(args) > 0 else ""
		if !tw_on || (len(args) != 1 && a != "send") || (a == "send" && len(args) != 2) {
			tr_fail(tr, "set window front|behind|hub|here|close|detach|send TEXT, after fixture window")
			return
		}
		switch a {
		case "front", "behind":
			f := Window_Facts{active = a == "front"}
			tw_send(window_msg_facts(&f))
		case "hub", "here": window_link_for_test().hub = a == "hub"
		case "close":       cw.mem_close(tw_end)
		case "detach":
			core_detach_window()
			tw_on = false
			inbox_drain()
			return
		case "send":        tw_send(args[1])
		case:
			tr_fail(tr, "set window front|behind|hub|here|close|detach|send TEXT, after fixture window")
			return
		}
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
	fmt.sbprintf(&tr_cur.out, "  ! finished req=%d%s %s\n", f.request_id, f.private ? " private" : "", result_json(f.result))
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
		m, merr := window_msg_parse(text)
		if merr != "" {
			tr_fail(tr_cur, fmt.tprintf("window: %s: %s", merr, text))
			continue
		}
		switch m.kind {
		case .State: // the replica reads the stream (tr_changes)
		case .Unknown:
			fmt.sbprintf(out, "  ! window unknown %s\n", text)
		case .Result, .Finished:
			fmt.sbprintf(out, "  ! window %s\n", text)
		case .Toast:
			fmt.sbprintf(out, "  ! window toast %q%s\n", m.text, m.err ? " error" : "")
		case .Confirmation_Parked:
			fmt.sbprintf(out, "  ! window parked %q%s\n", m.text, m.err ? " by_user" : "")
		case .Term:
			fmt.sbprintf(out, "  ! window %s\n", text)
		case .Tab_Host_Call:
			if tw_host_call != nil do tw_host_call(text)
			else do fmt.sbprintf(out, "  ! window %s (no answer)\n", json_path(text, "type"))
		case .Window_Request:
			id, q, qerr := window_request_parse(text)
			if qerr != "" {
				tr_fail(tr_cur, fmt.tprintf("window: %s: %s", qerr, text))
				continue
			}
			fmt.sbprintf(out, "  ! window %v", q.op)
			for f in reflect.struct_fields_zipped(Window_Request) do if f.name != "op" {
				p := rawptr(uintptr(&q) + f.offset)
				if slice.all_of(([^]u8)(p)[:f.type.size], 0) do continue // a field it does not carry
				v := any{p, f.type.id}
				if _, is := v.(string); is do fmt.sbprintf(out, " %s=%q", f.name, v)
				else do fmt.sbprintf(out, " %s=%v", f.name, v)
			}
			fmt.sbprintf(out, "\n")
			rep := Window_Reply{ok = true}
			if id != "" do tw_send(window_msg_reply(id, &rep))
		}
	}
}

// The window's lines (and finished) are written under the line that caused them, a request with
// each field it carries; a message it cannot read or does not know is written too (one it cannot
// read fails); its facts are what the core reads; a set before the fixture is the script's
// mistake. Nothing of it is in a script without `fixture window`, and its stop puts the event hook
// back as it was.
@(test)
cmd_harness_window :: proc(t: ^testing.T) {
	before := proc(_: Event) {}
	window.test_event = before
	defer window.test_event = nil
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	emit_event(Finished_Event{request_id = 6, result = {ok = true}})
	tr_run(&tr, {"set window behind", "fixture window", "set window behind"})
	behind := !window_is_active()
	tr_run(&tr, {"set window front", `> {"type":"set_sidebar_view","view":"attention"}`})
	front := window_is_active()
	window_sound("Tink")
	window_link_request({op = .View_Goto, tab_id = 5, line = 7, anchor = "intro", mode = .Dark, notify_meta = {kind = "finished", session_id = 3}}, false)
	window_link_send_text(`{"type":"newer.thing","x":1}`)
	window_link_send_text(`{"type":"result","id":"c1"}`)
	window_link_send_text(`not json`)
	window_link_pump()
	emit_event(Finished_Event{request_id = 7, result = {ok = true}})
	out := strings.clone(strings.to_string(tr.out), context.temp_allocator)
	tr_stop(&tr)
	testing.expect(t, behind && front, "the facts")
	for l in ([]string{
		"FAILED: set window front|behind|hub|here|close|detach|send TEXT, after fixture window",
		"  ! window Sound text=\"Tink\"\n",
		`  ! window View_Goto tab_id=5 line=7 anchor="intro" mode=Dark notify_meta=Notify_Meta{front = false, session_id = 3, tab_id = 0, kind = "finished",`,
		`  ! window unknown {"type":"newer.thing","x":1}`,
		`  FAILED: window: result: missing result: {"type":"result","id":"c1"}`,
		"  FAILED: window: invalid JSON: not json",
		"  ! finished req=7 {\"ok\":true}\n",
	}) {
		testing.expectf(t, strings.contains(out, l), "%q in\n%s", l, out)
	}
	testing.expectf(t, tr.failures == 3 && !strings.contains(out, "req=6"), "%s", out)
	testing.expect(t, !window_attached(), "detached at the end")
	testing.expect(t, window.test_event == before, "the event hook as it was")
}
