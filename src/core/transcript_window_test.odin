package core

// The window area of the command transcripts (transcript_test.odin, TR_AREAS). `fixture window`
// attaches a fake window on the in-process link: what the core sends it that is not the state
// stream (the replica checks that) is written as `! window ...`, a request with every field it
// carries, a message of a kind it does not know as `! window unknown`, one it cannot read fails;
// a request that wants an answer is answered ok. `set window front|behind` is the window's facts;
// `hub|web|here` whose link it is; `close`, `detach` and `send` what the window does. Every line is
// masked as the core's are (a token in a result is <token#N>, and $last(token) can give it). Sending
// with no window up (none attached, or its link closed) fails the line. From the fixture on, a command that answered pending and finishes later writes `! finished` when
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
tw_on: bool // the fixture attached one (tw_ours: and the core has not let it go)
@(private = "file")
tw_saved_event: proc(ev: Event) // window.test_event before the script

// What the window does with a tab_host.call (the tabhost area's; nil: nothing, written so).
tw_host_call: proc(text: string)

tr_area_window :: proc() -> Tr_Area {
	return {
		tables = {fixtures = TW_FIXTURES[:], sets = TW_SETS[:]},
		begin = proc(_: ^Tr) {tw_saved_event = window.test_event},
		stop = proc(_: ^Tr) {
			if tw_ours() {
				l := window_link_for_test()
				l.hub, l.web = false, false
				core_detach_window()
			}
			tw_on = false
			window.test_event = tw_saved_event
		},
	}
}

@(private = "file")
TW_FIXTURES := [?]Tr_Verb {
	// window: a fake window attached
	{"window", "", 0, proc(tr: ^Tr, _: []string, _: map[string]string) {
		if tw_up() do return
		if tw_ours() {
			tr_fail(tr, "fixture window: its link is closed (set window detach first)")
			return
		}
		ok: bool
		tw_end, ok = core_attach_window(tw_frames)
		if !ok do tr_fail(tr, "window: a window is attached")
		tw_on = ok
		window.test_event = tw_event
	}},
}

@(private = "file")
TW_SETS := [?]Tr_Verb {
	// window front | behind: whether it has the keyboard (its facts); hub | web | here: the link
	// is another machine's hub's, a paired browser's, or this Mac's window's; close: the link
	// refuses what is sent; detach: the window goes; send TEXT: the window sends that message
	{"window", "", 2, proc(tr: ^Tr, args: []string, _: map[string]string) {
		USE :: "set window front|behind|hub|web|here|close|detach|send TEXT, after fixture window"
		a := args[0] if len(args) > 0 else ""
		if !tw_ours() || (len(args) != 1 && a != "send") || (a == "send" && len(args) != 2) {
			tr_fail(tr, USE)
			return
		}
		switch a {
		case "front", "behind":
			f := Window_Facts{active = a == "front"}
			if !tw_send(window_msg_facts(&f)) do return
		case "hub", "web", "here":
			l := window_link_for_test()
			l.hub, l.web = a == "hub", a == "web"
		case "close":
			if !tw_up() {
				tr_fail(tr, "set window close: its link is closed")
				return
			}
			cw.mem_close(tw_end)
		case "detach":
			core_detach_window()
			tw_on = false
			inbox_drain()
			return
		case "send":
			if !tw_send(args[1]) do return
		case:
			tr_fail(tr, USE)
			return
		}
		window_link_pump()
	}},
}

// The fixture's window is attached (the core has not let it go); tw_up: and its link is open.
@(private = "file")
tw_ours :: proc() -> bool {return tw_on && window_attached()}
tw_up :: proc() -> bool {return tw_ours() && !tw_end.t.closed}

// The window sends text; with no window up the line fails (false), nothing sent.
tw_send :: proc(text: string) -> bool {
	if !tw_up() {
		tr_fail(tr_cur, "no window to send it: fixture window first (not after set window close or detach)")
		return false
	}
	if err := cw.mem_send(tw_end, cw.JSON_CHANNEL, .Data, transmute([]u8)text); err != .None {
		tr_fail(tr_cur, fmt.tprintf("the window's send: %v", err))
		return false
	}
	return true
}

// A Finished_Event: a pending command ended.
@(private = "file")
tw_event :: proc(ev: Event) {
	f, is := ev.(Finished_Event)
	if !is || tr_cur == nil do return
	tr_write(tr_cur, fmt.tprintf("! finished req=%d%s %s", f.request_id, f.private ? " private" : "", result_json(f.result)))
}

@(private = "file")
tw_frames :: proc() {
	for {
		f, err := cw.mem_recv(tw_end, context.temp_allocator)
		if err != .None do return
		if tr_cur == nil do continue
		tr := tr_cur
		text := string(f.payload)
		if f.channel != cw.JSON_CHANNEL {
			tr_write(tr, fmt.tprintf("! window frame ch=%d %v %q", f.channel, cw.Kind(f.kind), text))
			continue
		}
		m, merr := window_msg_parse(text)
		if merr != "" {
			tr_fail(tr_cur, fmt.tprintf("window: %s: %s", merr, text))
			continue
		}
		switch m.kind {
		case .State: // the replica reads the stream (tr_changes)
		case .Case_Reject, .Case_Offer, .Case_Snapshot: tr_fail(tr_cur, "native-only Case frame on in-process link")
		case .Unknown:
			tr_write(tr, fmt.tprintf("! window unknown %s", text))
		case .Result, .Finished:
			tr_parked(tr, m.result) // a reply to what the window sent: its token is the script's
			if m.kind == .Result do text = tw_inbox_id(text)
			tr_write(tr, fmt.tprintf("! window %s", text))
		case .Toast:
			tr_write(tr, fmt.tprintf("! window toast %q%s", m.text, m.err ? " error" : ""))
		case .Confirmation_Parked:
			tr_write(tr, fmt.tprintf("! window parked %q%s", m.text, m.err ? " by_user" : ""))
		case .Term, .Doc_Patch:
			tr_write(tr, fmt.tprintf("! window %s", text))
		case .Tab_Host_Call:
			if tw_host_call != nil do tw_host_call(text)
			else do tr_write(tr, fmt.tprintf("! window %s (no answer)", json_path(text, "type")))
		case .Window_Request:
			id, q, qerr := window_request_parse(text)
			if qerr != "" {
				tr_fail(tr_cur, fmt.tprintf("window: %s: %s", qerr, text))
				continue
			}
			b := strings.builder_make(context.temp_allocator)
			fmt.sbprintf(&b, "! window %v", q.op)
			for f in reflect.struct_fields_zipped(Window_Request) do if f.name != "op" {
				p := rawptr(uintptr(&q) + f.offset)
				if slice.all_of(([^]u8)(p)[:f.type.size], 0) do continue // a field it does not carry
				v := any{p, f.type.id}
				if _, is := v.(string); is do fmt.sbprintf(&b, " %s=%q", f.name, v)
				else do fmt.sbprintf(&b, " %s=%v", f.name, v)
			}
			tr_write(tr, strings.to_string(b))
			rep := Window_Reply{ok = true}
			if id != "" do tw_send(window_msg_reply(id, &rep))
		}
	}
}

// The window's lines (and finished) are written under the line that caused them, a request with
// each field it carries; every kind of message it reads is written (a token in a result as
// <token#N>, which $last(token) gives), one it cannot read fails; its facts are what the core reads;
// hub, web and here say whose link it is (a paired browser's views not written); sending with no window up (none yet, its link closed, it
// gone) fails the line, and so does a fixture over a closed link. Nothing of it is in a script
// without `fixture window`, and its stop puts the event hook back as it was.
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
	tr_run(&tr, {"set window hub"})
	hub := window_link_hub() && !window_link_web()
	tr_run(&tr, {"set window web"})
	web := window_link_web() && !window_link_hub()
	tr_run(&tr, {"set window here"})
	here := window_link_is_window()
	window_sound("Tink")
	window_link_request({op = .View_Goto, tab_id = 5, line = 7, anchor = "intro", mode = .Dark, notify_meta = {kind = "finished", session_id = 3}}, false)
	window_toast("saved", true)
	window_confirmation_parked("Close it?", true)
	window_link_send_text(`{"type":"newer.thing","x":1}`)
	window_link_send_text(`{"type":"term.scroll","tab_id":4}`)
	window_link_send_text(`{"type":"finished","request_id":3,"result":{"ok":true}}`)
	window_link_send_text(`{"type":"result","id":"c2","result":{"ok":false,"error":"needs_confirmation","needs_confirmation":{"token":"0badc0de-0000-4000-8000-000000000001","summary":"s","by":"caller"}}}`)
	window_link_send_text(`{"type":"result","id":"c1"}`)
	window_link_send_text(`not json`)
	window_link_send_text(`{"type":"window.request","id":"q1"}`)
	window_link_send_frame(7, .Data, transmute([]u8)string("raw"))
	window_link_pump()
	tr_run(&tr, {`> {"type":"set_sidebar_view","view":$last(token)}`})
	emit_event(Finished_Event{request_id = 7, result = {ok = true}})
	tr_run(&tr, {"set window close", "set window send {}", "set window front", "fixture window", "set window detach", "set window front", "set window hub", "fixture window"})
	again := tw_up()
	core_detach_window() // the core lets it go itself
	tr_run(&tr, {"set window front"})
	out := strings.clone(strings.to_string(tr.out), context.temp_allocator)
	tr_stop(&tr)
	testing.expect(t, behind && front && hub && web && here && again, "the facts, whose link, attached again")
	for l in ([]string{
		"set window behind\n  FAILED: set window front|behind|hub|web|here|close|detach|send TEXT, after fixture window\n",
		"  ! window Sound text=\"Tink\"\n",
		`  ! window View_Goto tab_id=5 line=7 anchor="intro" mode=Dark notify_meta=Notify_Meta{front = false, session_id = 3, tab_id = 0, kind = "finished",`,
		`  ! window toast "saved" error`,
		`  ! window parked "Close it?" by_user`,
		`  ! window unknown {"type":"newer.thing","x":1}`,
		`  ! window {"type":"term.scroll","tab_id":4}`,
		`  ! window {"type":"finished","request_id":3,"result":{"ok":true}}`,
		`"needs_confirmation":{"token":"<token#1>"`,
		`  $last(token) = "<token#1>"`,
		"  [ui] parse: unknown view <token#1>\n",
		`  FAILED: window: result: missing result: {"type":"result","id":"c1"}`,
		"  FAILED: window: invalid JSON: not json",
		`  FAILED: window: `,
		`  ! window frame ch=7 Data "raw"`,
		"  ! finished req=7 {\"ok\":true}\n",
		"set window send {}\n  FAILED: no window to send it",
		"set window front\n  FAILED: no window to send it",
		"fixture window\n  FAILED: fixture window: its link is closed (set window detach first)\n",
		"set window detach\nset window front\n  FAILED: set window front|behind",
		"set window hub\n  FAILED: set window front|behind",
		"fixture window\nset window front\n  FAILED: set window front|behind",
	}) {
		testing.expectf(t, strings.contains(out, l), "%q in\n%s", l, out)
	}
	testing.expectf(t, !strings.contains(out, "req=6") && !strings.contains(out, "0badc0de") && !strings.contains(out, "~ web"), "%s", out)
	testing.expect(t, !window_attached(), "detached at the end")
	testing.expect(t, window.test_event == before, "the event hook as it was")
}

// A result's request_id is the inbox's (inbox.odin), counted across the whole test binary: written
// <inbox> (a finished's is the script's own, as its request lines say).
@(private = "file")
tw_inbox_id :: proc(text: string) -> string {
	KEY :: `"request_id":`
	i := strings.index(text, KEY)
	if i < 0 do return text
	j := i + len(KEY)
	k := j
	for k < len(text) && text[k] >= '0' && text[k] <= '9' do k += 1
	if k == j || text[j:k] == "0" do return text
	return strings.concatenate({text[:j], `"<inbox>"`, text[k:]}, context.temp_allocator)
}
