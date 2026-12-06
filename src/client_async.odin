package main

// Reusable non-blocking separate-core command dispatch for window UI actions.
//
// In-process / unattached (tests): runs synchronously via client_run (or client_call when now=true)
// and returns ready=true with the immediate core.Result.
// Separate core (client.sock != nil): dispatches via client_send_raw without blocking for
// CLIENT_WAIT (250 ms) so slow mutations never stall the UI thread or return a synthetic
// r.pending=true result. Callers poll client_async_poll each frame / tick and apply the reply
// only when .Done arrives, or surface errors cleanly on .Lost / .Timed_Out.

import "base:runtime"
import "core:strings"
import "core:time"
import "core"

CLIENT_ASYNC_DEFAULT_TIMEOUT :: 30 * time.Second

Client_Async_Status :: enum u8 {
	Idle,
	Pending,
	Done,
	Lost,
	Timed_Out,
}

Client_Async :: struct {
	req_id:  string, // heap; non-empty while a separate-core request is in flight
	sent_at: time.Tick,
	sock:    rawptr, // client.sock when sent (detects reconnect / link swap)
	active:  bool,
}

// Frees req_id and abandons an uncompleted request on the active separate-core link so its late
// reply is discarded by client_io rather than leaking into client.results.
client_async_drop :: proc(a: ^Client_Async, taken := false, abandon := true) {
	heap := runtime.heap_allocator()
	if a.req_id != "" {
		if taken {
		} else if a.req_id in client.results {
			_ = client_take_result(a.req_id)
		} else if abandon && client.sock != nil && rawptr(client.sock) == a.sock && !client.lost {
			if client.abandoned == nil do client.abandoned = make(map[string]bool, heap)
			client.abandoned[strings.clone(a.req_id, heap)] = true
		}
		delete(a.req_id, heap)
		a.req_id = ""
	}
	a.sock = nil
	a.active = false
}

// Dispatches cmd. When ready=true, r holds the synchronous result (in-process / tests).
// When ready=false and err=="", the request is in flight on client.sock and must be polled.
client_async_start :: proc(a: ^Client_Async, cmd: core.Command, now := false, kind: core.Caller_Kind = .UI) -> (r: core.Result, ready: bool, err: string) {
	assert(kind == .UI || kind == .Internal)
	if !client.attached || client.sock == nil {
		client_async_drop(a)
		if kind == .Internal || now do return client_call(cmd, kind), true, ""
		return client_run(cmd), true, ""
	}
	if kind == .UI {
		if client_lost_refuse(note = false) {
			client_async_drop(a, abandon = false)
			app.redraw = true
			return {}, false, LOST_NOTE
		}
	} else if client.lost {
		client_async_drop(a, abandon = false)
		app.redraw = true
		return {}, false, LOST_NOTE
	}
	client_async_drop(a)
	client_facts()
	id := client_next_id()
	text: string
	if kind == .UI {
		text = core.window_msg_command(cmd, id, now = now)
	} else {
		ok: bool
		text, ok = core.window_msg_internal(cmd, id, now = now)
		if !ok {
			app.redraw = true
			return {}, false, "not a window command"
		}
	}
	if !client_send_raw(text) {
		app.redraw = true
		return {}, false, "Could not reach Deckhand's background core"
	}
	a.req_id = strings.clone(id, runtime.heap_allocator())
	a.sent_at = time.tick_now()
	a.sock = rawptr(client.sock)
	a.active = true
	app.redraw = true
	return {}, false, ""
}

// Polls an in-flight request. On .Done, r is temp-allocated (via client_take_result) and a is cleared.
client_async_poll :: proc(a: ^Client_Async, timeout := CLIENT_ASYNC_DEFAULT_TIMEOUT) -> (status: Client_Async_Status, r: core.Result) {
	if a.req_id == "" do return .Idle, {}
	if a.req_id in client.results {
		res := client_take_result(a.req_id)
		client_async_drop(a, taken = true)
		return .Done, res
	}
	if rawptr(client.sock) != a.sock || (client.sock != nil && client.lost) {
		client_async_drop(a, abandon = false)
		return .Lost, {}
	}
	if time.tick_since(a.sent_at) >= timeout {
		client_async_drop(a, abandon = true)
		return .Timed_Out, {}
	}
	return .Pending, {}
}

// Polls all non-Atlas window async operations each frame (main.odin).
ui_async_tick :: proc() -> bool {
	changed := false
	if settings_page_tick() do changed = true
	if browser_async_tick() do changed = true
	if annot_async_tick() do changed = true
	if job_sheet_tick() do changed = true
	return changed
}

// Frees all pending window async state on shutdown (main.odin cleanup).
ui_async_shutdown :: proc() {
	settings_page_async_clear(abandon = false)
	browser_async_clear(abandon = false)
	annot_async_clear(abandon = false)
	job_sheet_async_clear(abandon = false)
}
