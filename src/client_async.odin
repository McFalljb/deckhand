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
import "core:fmt"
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

// Dispatches cmd. When ready=true, r holds the synchronous result (in-process / tests) and
// out_req_id (if non-nil) receives the core request id when r.pending is true.
// When ready=false and err=="", the request is in flight on client.sock and must be polled.
client_async_start :: proc(a: ^Client_Async, cmd: core.Command, now := false, kind: core.Caller_Kind = .UI, case_watch: i64 = 0, fix_capture: i64 = 0, admit_token: u64 = 0, out_req_id: ^u64 = nil) -> (r: core.Result, ready: bool, err: string) {
	assert(kind == .UI || kind == .Internal)
	if out_req_id != nil do out_req_id^ = 0
	if !client.attached || client.sock == nil {
		client_async_drop(a)
		if fix_capture != 0 || admit_token != 0 do return {}, false, LOST_NOTE // never fall back to ordinary Investigate
		if kind == .Internal || now do return client_call(cmd, kind), true, ""
		res, req_id := client_run_with_req_id(cmd)
		if out_req_id != nil do out_req_id^ = req_id
		return res, true, ""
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
	if fix_capture != 0 || admit_token != 0 {
		inv, ok := cmd.(core.Atlas_Investigate)
		if !ok || kind != .UI || case_watch <= 0 || fix_capture <= 0 do return {}, false, "Refresh Cases to investigate this Fix."
		if admit_token != 0 do text = core.window_msg_case_admit(id, inv.case_id, case_watch, fix_capture, admit_token)
		else do text = core.window_msg_case_fix(id, inv.case_id, case_watch, fix_capture)
	} else if kind == .UI {
		text = core.window_msg_command(cmd, id, now = now, case_watch = case_watch)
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

CHECKED_OPS_MAX :: 32

@(private = "file")
Checked_Op :: struct {
	async:           Client_Async,
	label:           string, // heap
	done:            string, // heap
	done_on_pending: bool,
}

@(private = "file")
checked_ops: [dynamic]Checked_Op

@(private = "file")
checked_op_free :: proc(op: ^Checked_Op, abandon := true) {
	client_async_drop(&op.async, abandon = abandon)
	heap := runtime.heap_allocator()
	delete(op.label, heap)
	delete(op.done, heap)
	op.label, op.done = "", ""
}

// Applies the core.Result of a checked mutation:
// - needs_confirmation and CLAUDE_MISSING are handled by their own UI (no toast)
// - failures toast "<Label>: <reason>" (err = true)
// - pending without done_on_pending does not toast; with done_on_pending and r.ok it toasts `done`
// - ok with non-empty done toasts done (never before core accepts)
checked_op_apply :: proc(label, done: string, r: core.Result, done_on_pending := false) {
	if r.error == "needs_confirmation" || r.error == core.CLAUDE_MISSING do return
	if !r.ok {
		if r.pending do return
		why := r.error != "" ? r.error : "it did not work"
		lbl := strings.trim_suffix(label, "…")
		toast_show(lbl != "" ? fmt.tprintf("%s: %s", lbl, why) : why, err = true)
		app.redraw = true
		return
	}
	if r.pending && !done_on_pending do return
	if done != "" {
		toast_show(done)
		app.redraw = true
	}
}

// Dispatches a checked command whose reply must be tracked (so `done` is shown ONLY when
// r.ok && (!r.pending || done_on_pending) && r.error != "needs_confirmation", never optimistically).
client_checked_start :: proc(cmd: core.Command, label, done: string, done_on_pending := false) {
	a: Client_Async
	r, ready, err := client_async_start(&a, cmd)
	if err != "" {
		lbl := strings.trim_suffix(label, "…")
		toast_show(lbl != "" ? fmt.tprintf("%s: %s", lbl, err) : err, err = true)
		app.redraw = true
		return
	}
	if ready {
		checked_op_apply(label, done, r, done_on_pending = done_on_pending)
		return
	}
	heap := runtime.heap_allocator()
	if len(checked_ops) >= CHECKED_OPS_MAX {
		checked_op_free(&checked_ops[0], abandon = true)
		ordered_remove(&checked_ops, 0)
	}
	append(&checked_ops, Checked_Op{
		async           = a,
		label           = strings.clone(label, heap),
		done            = strings.clone(done, heap),
		done_on_pending = done_on_pending,
	})
}

checked_ops_tick :: proc(timeout := CLIENT_ASYNC_DEFAULT_TIMEOUT) -> bool {
	if len(checked_ops) == 0 do return false
	changed := false
	for i := len(checked_ops) - 1; i >= 0; i -= 1 {
		status, r := client_async_poll(&checked_ops[i].async, timeout)
		if status == .Idle || status == .Pending do continue
		changed = true
		lbl := strings.clone(checked_ops[i].label, context.temp_allocator)
		done := strings.clone(checked_ops[i].done, context.temp_allocator)
		done_on_pending := checked_ops[i].done_on_pending
		checked_op_free(&checked_ops[i], abandon = false)
		ordered_remove(&checked_ops, i)
		#partial switch status {
		case .Done:
			checked_op_apply(lbl, done, r, done_on_pending = done_on_pending)
		case .Lost:
			toast_show(LOST_NOTE, err = true)
			app.redraw = true
		case .Timed_Out:
			clean := strings.trim_suffix(lbl, "…")
			toast_show(clean != "" ? fmt.tprintf("%s: timed out waiting for Deckhand's background core", clean) : "Timed out waiting for Deckhand's background core", err = true)
			app.redraw = true
		}
	}
	return changed
}

checked_ops_clear :: proc(abandon := false) {
	for &op in checked_ops do checked_op_free(&op, abandon = abandon)
	clear(&checked_ops)
}

// Polls all non-Atlas window async operations each frame (main.odin).
ui_async_tick :: proc() -> bool {
	changed := false
	if checked_ops_tick() do changed = true
	if settings_page_tick() do changed = true
	if usage_page_tick() do changed = true
	if browser_async_tick() do changed = true
	if annot_async_tick() do changed = true
	if job_sheet_tick() do changed = true
	return changed
}

// Frees all pending window async state on shutdown (main.odin cleanup).
ui_async_shutdown :: proc() {
	checked_ops_clear(abandon = false)
	settings_page_async_clear(abandon = false)
	usage_page_async_clear(abandon = false)
	browser_async_clear(abandon = false)
	annot_async_clear(abandon = false)
	job_sheet_async_clear(abandon = false)
}
