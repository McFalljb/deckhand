package main

// Separate-core client transport (client_core.odin, client_async.odin, window_requests.odin):
// bounded client_wait, client_call_wait timeout abandonment and late-reply cleanup, Path_Changed
// redraw/now routing, and the other-login replacement table; no request id is both a result and
// abandoned (cc_check_invariants) after every test.

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import cw "corewire"

@(private = "file")
CC_Env :: struct {
	t:            ^testing.T,
	fc:           Tk_Fake_Client,
	saved_redraw: bool,
}

@(private = "file")
cc_setup :: proc(t: ^testing.T) -> (^CC_Env, runtime.Allocator) {
	testing.cleanup(t, proc(_: rawptr) {free_all(context.temp_allocator)}, nil)
	heap := runtime.heap_allocator()
	context.allocator = heap
	env := new(CC_Env, heap)
	env.t = t
	env.saved_redraw = app.redraw
	toast_clear()
	tk_fake_client(t, &env.fc)
	testing.cleanup(t, proc(raw: rawptr) {
		heap := runtime.heap_allocator()
		context.allocator = heap
		e := (^CC_Env)(raw)
		cc_check_invariants(e.t, "teardown")
		toast_clear()
		tk_fake_client_done(&e.fc)
		app.redraw = e.saved_redraw
		free(e, heap)
	}, env)
	cc_check_invariants(t, "setup")
	return env, heap
}

@(private = "file")
cc_check_invariants :: proc(t: ^testing.T, where_: string, loc := #caller_location) {
	for k in client.results {
		testing.expectf(t, !(k in client.abandoned), "%s: req_id %q in both results and abandoned", where_, k, loc = loc)
	}
}

@(private = "file")
cc_extract_id :: proc(text: string) -> string {
	if idx := strings.index(text, `"id":"`); idx >= 0 {
		rest := text[idx + 6:]
		if end := strings.index_byte(rest, '"'); end > 0 {
			return strings.clone(rest[:end], context.temp_allocator)
		}
	}
	return ""
}

@(private = "file")
cc_read_id :: proc(sock_core: ^cw.Sock_Transport, want_type: string) -> string {
	for _ in 0 ..< 32 {
		f, err := cw.sock_recv(sock_core, context.temp_allocator)
		if err != .None {
			if !cw.sock_wait(sock_core, 20) do break
			f, err = cw.sock_recv(sock_core, context.temp_allocator)
			if err != .None do break
		}
		text := string(f.payload)
		if strings.contains(text, want_type) do return cc_extract_id(text)
	}
	return ""
}

@(private = "file")
cc_send :: proc(t: ^testing.T, sock_core: ^cw.Sock_Transport, payload: string, loc := #caller_location) {
	testing.expect_value(t, cw.sock_send(sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)payload), cw.Send_Error.None, loc = loc)
	cw.sock_flush(sock_core)
}

@(private = "file")
cc_stop_ok :: proc(pid: i32, start: i64, wait: time.Duration) -> bool {return true}
@(private = "file")
cc_stop_fails :: proc(pid: i32, start: i64, wait: time.Duration) -> bool {return false}

// 1. Core transport contracts: bounded client_wait, client_call_wait timeout & late-reply cleanup,
//    Path_Changed redraw/now routing (#160), and other-login replacement table (#204).
@(test)
client_core_wait_timeout_path_changed_and_other_login :: proc(t: ^testing.T) {
	env, alloc := cc_setup(t)
	context.allocator = alloc

	// (a) client_wait is bounded by CLIENT_WAIT, marks abandoned, increments client_wait_gave_up.
	gave0 := client_wait_gave_up
	t0 := time.tick_now()
	rw := client_wait("c1")
	took := time.tick_since(t0)
	testing.expect(t, rw.ok && rw.pending, "client_wait shows as pending")
	testing.expectf(t, took >= CLIENT_WAIT && took < CLIENT_WAIT + 750 * time.Millisecond, "waited %v", took)
	testing.expect_value(t, client_wait_gave_up, gave0 + 1)
	testing.expect(t, "c1" in client.abandoned, "timed-out id marked abandoned")

	// (b) client_call_wait fails on timeout, abandons id, and drops late reply cleanly.
	r_to, _ := client_call_wait(core.Instructions_Get{}, 20 * time.Millisecond)
	testing.expect(t, !r_to.ok, "client_call_wait fails on timeout")
	to_id := cc_read_id(&env.fc.core, `"instructions_get"`)
	testing.expect(t, to_id != "" && (to_id in client.abandoned), "timed-out call abandoned")
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"global":{{}},"harnesses":{{}}}}}}}}`, to_id))
	client_io(20)
	testing.expect(t, !(to_id in client.results) && !(to_id in client.abandoned), "late reply dropped & abandoned entry cleaned")

	// (c) Path_Changed redraws idle window and sets now=true only for matching checkout when count==1.
	saved_repos := core.changes_repos
	defer core.changes_repos = saved_repos
	a := core.Changes_Repo{root = "/tmp/dh-changes-a", loaded = true}
	b := core.Changes_Repo{root = "/tmp/dh-changes-b", loaded = true}
	core.changes_repos = make([dynamic]^core.Changes_Repo, context.temp_allocator)
	append(&core.changes_repos, &a, &b)
	app.redraw = false
	window_request_run({op = .Path_Changed, path = "/tmp/dh-path-changed/n.md"})
	testing.expect(t, app.redraw, "idle window asked to redraw on Path_Changed")
	window_request_run({op = .Path_Changed, path = "/tmp/dh-changes-a", count = 1})
	testing.expect(t, a.stale && a.now && !b.now, "count=1 marks only matching checkout now")
	b.stale = false
	window_request_run({op = .Path_Changed, path = "/tmp/dh-changes-b"})
	testing.expect(t, !b.now, "plain Path_Changed keeps debounce")

	// (d) Other-login replacement table: first ok, second refused, stop-fail refused, start==0 ok.
	Login_Case :: struct {
		pid:           i32,
		start:         i64,
		init_replaced: bool,
		stop:          proc(pid: i32, start: i64, wait: time.Duration) -> bool,
		want_replaced: bool,
		want_substrs:  [2]string,
	}
	for tc, i in ([?]Login_Case{
		{4242, 99, false, cc_stop_ok, true, {"", ""}},
		{4243, 99, true, cc_stop_ok, true, {"pid 4243", "earlier login"}},
		{4244, 99, false, cc_stop_fails, false, {"pid 4244", "could not be stopped"}},
		{4245, 0, false, cc_stop_fails, true, {"", ""}},
	}) {
		rep := tc.init_replaced
		why := client_core_replace_other_login(tc.pid, tc.start, &rep, tc.stop)
		testing.expectf(t, rep == tc.want_replaced, "login case %d: replaced=%v want %v", i, rep, tc.want_replaced)
		if tc.want_substrs[0] == "" {
			testing.expectf(t, why == "", "login case %d: expected empty why, got %q", i, why)
		} else {
			testing.expectf(t, strings.contains(why, tc.want_substrs[0]) && strings.contains(why, tc.want_substrs[1]), "login case %d: %q", i, why)
		}
	}
}

// Field changes schedule a read; they must never wait for or start an FTS
// query on every keystroke.
@(test)
chat_search_burst :: proc(t: ^testing.T) {
	env, alloc := cc_setup(t)
	context.allocator = alloc
	b := UI_Host_Bridge{}
	b.pending = make([dynamic]UI_Bridge_Event, alloc)
	defer delete(b.pending)
	defer delete(b.result_json)
	old, focus, event := ui_bridge_live, state.focus_widget, core.window.test_event
	ui_bridge_live, state.focus_widget, core.window.test_event = &b, "picker:chats", ui_bridge_finished
	defer {
		ui_bridge_live, state.focus_widget, core.window.test_event = old, focus, event
		core.chat_search_delay(&b.chat_timer)
		client_async_drop(&b.chat_async)
		delete(client.pending)
	}
	term := "deployment"
	for i in 1..=10 {
		ok, why := ui_bridge_dispatch(&b, {route = .Command, trust = .Bundled, kind = .Core, action_id = "search_chats",
			args = fmt.tprintf(`{{"project_id":2,"serial":%d,"query":"%s"}}`, i, term[:i])})
		testing.expect(t, ok, why)
	}
	ui_bridge_chat_tick(&b)
	testing.expect_value(t, cc_read_id(&env.fc.core, `"search_chats"`), "")
	testing.expect_value(t, b.chat_timer.cmd.query, term)
	b.chat_timer.at._nsec -= i64(250 * time.Millisecond)
	ui_bridge_chat_tick(&b)
	ui_bridge_chat_tick(&b)
	id := cc_read_id(&env.fc.core, `"deployment"`)
	if !testing.expect(t, id != "" && b.chat_async.active, "one nonblocking read for the final text") do return
	testing.expect_value(t, cc_read_id(&env.fc.core, `"search_chats"`), "")
	// A fast core can return both frames in one read, before the next tick.
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","request_id":81,"result":{{"ok":true,"pending":true}}}}`, id))
	cc_send(t, &env.fc.core, `{"type":"finished","request_id":81,"result":{"ok":true,"data":{"serial":10,"hits":[]}}}`)
	client_io(20)
	testing.expect(t, !b.chat_async.active && b.chat_request == 0 && strings.contains(b.result_json, `"serial":10`), b.result_json)
	// The next query finishes after leaving Chats for Settings. Pairing must survive.
	b.chat_request, b.pair_until = 82, 1234
	state.focus_widget = "settings"
	delete(b.result_json)
	b.result_json = strings.clone(`{"command":"web_pair"}`, alloc)
	cc_send(t, &env.fc.core, `{"type":"finished","request_id":82,"result":{"ok":true,"data":{"serial":11,"hits":[]}}}`)
	client_io(20)
	testing.expect(t, b.chat_request == 0 && b.pair_until == 1234 && b.result_json == `{"command":"web_pair"}`, b.result_json)
}

// The core's mod list in a window with a core of its own (client_core.odin's client_mods_read,
// which the view reads while the frame builds it): a read never writes to or waits on the link;
// the ask goes after the tick, one at a time; a new list makes Atlas's lists read again, the same
// one does not; a failure or a silence keeps the last good list; what the core changes itself
// comes at the next due ask.
@(test)
client_mods_never_block_the_frame :: proc(t: ^testing.T) {
	env, alloc := cc_setup(t)
	context.allocator = alloc
	reset :: proc() {
		client_async_drop(&client_mods.async, abandon = false)
		delete(client_mods.data, runtime.heap_allocator())
		delete(client_mods.error, runtime.heap_allocator())
		client_mods = {}
	}
	reset()
	defer reset()
	saved_tab := state.layout.left_tab
	defer state.layout.left_tab = saved_tab
	state.layout.left_tab = .Mods
	LIST_A :: `{"enabled":true,"paused":false,"mods":[{"id":"a"}]}`
	LIST_B :: `{"enabled":true,"paused":false,"mods":[{"id":"a"},{"id":"b"}]}`
	asked :: proc(t: ^testing.T, env: ^CC_Env, loc := #caller_location) -> string {
		id := cc_read_id(&env.fc.core, `"mod_list"`)
		testing.expect(t, id != "", "the tick asked the core", loc = loc)
		return id
	}
	answer :: proc(t: ^testing.T, env: ^CC_Env, id: string, ok: bool, data: string) {
		cc_send(t, &env.fc.core, ok ? fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":%s}}}}`, id, data) : fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"broke"}}}}`, id))
		client_io(20)
	}
	read :: proc(t: ^testing.T, env: ^CC_Env, loc := #caller_location) -> core.Result {
		t0 := time.tick_now()
		r := client_mods_read()
		testing.expectf(t, time.tick_since(t0) < 20 * time.Millisecond, "a read waited %v", time.tick_since(t0), loc = loc)
		testing.expect(t, !cw.sock_wait(&env.fc.core, 0), "a read wrote to the link", loc = loc)
		return r
	}

	// before any answer: loading (pending), and the read only marks it wanted; the tick asks
	r := read(t, env)
	testing.expect(t, r.pending && r.error == "", "loading before the first answer")
	client_mods_tick()
	// a failed first answer: its own error, until a good one
	answer(t, env, asked(t, env), false, "")
	client_mods_tick()
	r = read(t, env)
	testing.expect(t, !r.ok && !r.pending && r.error == "broke", "the first answer's error")
	read(t, env) // the next frame's read asks again
	client_mods_tick()
	id := asked(t, env)
	// a read while the ask is out (a command of the window's since): one ask at a time, then again
	read(t, env)
	client_mods_tick()
	testing.expect(t, !cw.sock_wait(&env.fc.core, 0), "one ask at a time")
	rev := core.ui_control_plane_part_rev[.Atlas]
	answer(t, env, id, true, LIST_A)
	client_mods_tick()
	testing.expect_value(t, core.ui_control_plane_part_rev[.Atlas], rev + 1)
	r = read(t, env)
	testing.expect(t, r.ok && r.data == LIST_A, "the new list")
	client_mods_tick()
	answer(t, env, asked(t, env), true, LIST_A)
	client_mods_tick()
	testing.expect_value(t, core.ui_control_plane_part_rev[.Atlas], rev + 1) // the same list: nothing to read again

	// a failed answer, then a silence past the timeout: the last good list stays
	endings := 0 // sometimes: each ending ran
	read(t, env)
	client_mods_tick()
	answer(t, env, asked(t, env), false, "")
	client_mods_tick()
	endings += 1
	read(t, env)
	client_mods_tick()
	asked(t, env)
	client_mods.async.sent_at = time.tick_add(time.tick_now(), -CLIENT_MODS_TIMEOUT)
	client_mods_tick()
	testing.expect(t, client_mods.async.req_id == "", "the silent ask timed out")
	endings += 1
	r = read(t, env)
	testing.expect(t, r.ok && r.data == LIST_A, "a failure keeps the last good list")
	testing.expect_value(t, endings, 2)
	testing.expect_value(t, core.ui_control_plane_part_rev[.Atlas], rev + 1)

	// the core's own change: at the next due ask while the page is in front
	client_mods.wanted = false
	client_mods_tick()
	testing.expect(t, client_mods.async.req_id == "", "asked before it was due")
	client_mods.asked_at = time.tick_add(time.tick_now(), -CLIENT_MODS_EVERY_SHOWN)
	client_mods_tick()
	answer(t, env, asked(t, env), true, LIST_B)
	client_mods_tick()
	r = read(t, env)
	testing.expect(t, r.ok && r.data == LIST_B, "the core's change came")
	// the read the new list caused asks nothing
	client_mods_tick()
	testing.expect(t, client_mods.async.req_id == "", "the list's own read asked again")

	// nobody sees the window: nothing timed; a read (a frame drawn) still asks
	saved_hidden := client.hidden
	defer client.hidden = saved_hidden
	client.hidden = true
	client_mods.asked_at = time.tick_add(time.tick_now(), -CLIENT_MODS_EVERY)
	client_mods_tick()
	testing.expect(t, client_mods.async.req_id == "", "asked while hidden")
	read(t, env)
	client_mods_tick()
	asked(t, env)
}
