package main

// Handles responses to macOS native notifications (clicking a banner, pressing Open,
// or submitting an inline Reply for an open action item). Drained on the main thread
// from on_wake (platform_darwin.odin) and frame() (main.odin).

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:time"
import "core"

Notification_Action :: enum u8 {
	Default,
	Open,
	Reply,
}

Notification_Response :: struct {
	session_id:      u64,
	tab_id:          u64,
	action_item_rev: u64,
	kind:            string,
	action_item_id:  string,
	job_id:          string,
	action:          Notification_Action,
	user_text:       string,
	reply_truncated: bool,
}

@(private = "file")
NOTIF_PENDING_MAX :: 32

@(private = "file")
Notif_Pending_Reply :: struct {
	request_id: u64,
	tab_id:     u64,
	item_id:    string, // heap
	user_text:  string, // heap; preserved as draft if core/bridge refuses
	working:    bool,
}

@(private = "file")
Notif_Finished_Reply :: struct {
	request_id: u64,
	ok:         bool,
	error:      string, // heap
}

@(private = "file")
notif_replies: struct {
	calling:  bool,
	pending:  [dynamic]Notif_Pending_Reply,
	finished: [dynamic]Notif_Finished_Reply,
	early:    [dynamic]Notif_Finished_Reply,
}

@(private = "file")
notif_clear_early :: proc() {
	heap := runtime.heap_allocator()
	for f in notif_replies.early do delete(f.error, heap)
	clear(&notif_replies.early)
}

// Resets pending/finished inline reply tracking (unit tests).
notification_replies_reset :: proc() {
	heap := runtime.heap_allocator()
	notif_replies.calling = false
	for p in notif_replies.pending {
		delete(p.item_id, heap)
		delete(p.user_text, heap)
	}
	clear(&notif_replies.pending)
	for f in notif_replies.finished do delete(f.error, heap)
	clear(&notif_replies.finished)
	notif_clear_early()
}

// Records Finished_Event for a pending notification inline reply (hooked in main.odin's test_event).
// Never mutates focus, closes overlays, or shows toasts here (runs inside emit_event drain);
// notification_responses_tick() settles it on the next frame/wake.
notification_on_event :: proc(ev: core.Event) {
	f, ok := ev.(core.Finished_Event)
	if !ok do return
	heap := runtime.heap_allocator()
	for p in notif_replies.pending {
		if p.request_id == f.request_id {
			if len(notif_replies.finished) < NOTIF_PENDING_MAX {
				append(&notif_replies.finished, Notif_Finished_Reply{
					request_id = f.request_id,
					ok         = f.result.ok,
					error      = strings.clone(f.result.error, heap),
				})
				app.redraw = true
			}
			return
		}
	}
	if !notif_replies.calling || len(notif_replies.early) >= 16 do return
	append(&notif_replies.early, Notif_Finished_Reply{
		request_id = f.request_id,
		ok         = f.result.ok,
		error      = strings.clone(f.result.error, heap),
	})
}

notification_finish_reply :: proc(tab_id: u64, item_id, user_text: string, working, ok: bool, err: string) {
	if !ok {
		msg := err != "" ? err : "could not submit answer"
		toast_show(fmt.tprintf("Action item reply failed: %s", msg), true)
		app.redraw = true
		return
	}
	toast_show(working ? "Reply queued for end of turn" : "Reply sent", false)
	app.redraw = true
}

// Runs from frame() / on_wake: settles any pending inline replies whose bridge Finished_Event arrived.
notification_responses_tick :: proc() -> bool {
	if len(notif_replies.finished) == 0 do return false
	heap := runtime.heap_allocator()
	done := notif_replies.finished
	notif_replies.finished = nil
	defer {
		for f in done do delete(f.error, heap)
		delete(done)
	}
	changed := false
	for f in done {
		idx := -1
		for p, i in notif_replies.pending {
			if p.request_id == f.request_id {
				idx = i
				break
			}
		}
		if idx < 0 do continue
		p := notif_replies.pending[idx]
		ordered_remove(&notif_replies.pending, idx)
		item_id := strings.clone(p.item_id, context.temp_allocator)
		user_text := strings.clone(p.user_text, context.temp_allocator)
		delete(p.item_id, heap)
		delete(p.user_text, heap)
		notification_finish_reply(p.tab_id, item_id, user_text, p.working, f.ok, f.error)
		changed = true
	}
	return changed
}

// Closes overlays/pages that would obscure the navigated session or Jobs view.
@(private = "file")
notification_clear_overlays :: proc() {
	if menu.open do menu_close()
	if lua_overlay_focused() do ui_do(core.Set_Focus{""}) // a Lua dialog (ui/deckhand/root.lua)
}

// Submits an inline notification reply to an open free-text action item via Action_Item_Answer.
// Enforces the exact revision shown in the notification banner, refuses truncated replies,
// and tracks pending bridge delivery so late rejections surface an error toast.
@(private = "file")
notification_handle_reply :: proc(resp: Notification_Response) -> bool {
	if resp.action_item_id == "" do return false
	if resp.reply_truncated || len(resp.user_text) > core.ACTION_ITEM_ANSWER_TEXT_MAX {
		toast_show(fmt.tprintf("Reply is too long (max %d bytes). Answer in Deckhand instead.", core.ACTION_ITEM_ANSWER_TEXT_MAX), true)
		app.redraw = true
		return false
	}
	if strings.trim_space(resp.user_text) == "" do return false
	if resp.action_item_rev == 0 {
		toast_show("Could not verify this action item's revision. Answer in Deckhand instead.", true)
		app.redraw = true
		return false
	}

	sess: ^core.Open_Session
	tab: ^core.Tab
	if resp.tab_id != 0 {
		sess, tab, _ = find_tab(resp.tab_id)
	}
	if sess == nil && resp.session_id != 0 {
		sess = core.find_session(resp.session_id)
	}
	if tab == nil && sess != nil {
		for &t in sess.tabs {
			for it in t.action_items {
				if it.id == resp.action_item_id {
					tab = &t
					break
				}
			}
			if tab != nil do break
		}
	}
	if sess == nil {
		toast_show("Reply not sent: that session is closed", true)
		app.redraw = true
		return false
	}
	if sess.machine != 0 {
		toast_show("Reply not sent: that session is on another machine. Answer in Deckhand", true)
		app.redraw = true
		return false
	}
	if tab == nil {
		toast_show("Reply not sent: that tab is closed", true)
		app.redraw = true
		return false
	}

	item: ^core.Action_Item
	for &it in tab.action_items {
		if it.id == resp.action_item_id {
			item = &it
			break
		}
	}
	if item == nil {
		toast_show("Reply not sent: this question is no longer open", true)
		app.redraw = true
		return false
	}
	if tab.status != .Running {
		toast_show("Reply not sent: that tab exited", true)
		app.redraw = true
		return false
	}
	if item.status != .Open {
		toast_show("Reply not sent: this question was already answered", true)
		app.redraw = true
		return false
	}
	if item.mode != .Open && !item.allow_free_text {
		toast_show("Reply not sent: this question requires choosing an option. Answer in Deckhand", true)
		app.redraw = true
		return false
	}

	cur_rev := item.rev > 0 ? item.rev : 1
	if cur_rev != resp.action_item_rev {
		toast_show("The agent changed this question. Review it in Deckhand and answer again.", true)
		app.redraw = true
		return false
	}

	tab_id := tab.id
	item_id := strings.clone(item.id, context.temp_allocator)
	working := tab.agent == .Working
	notif_clear_early()
	notif_replies.calling = true
	r, rid := notification_send_user_cmd(core.Action_Item_Answer{
		tab_id  = tab_id,
		item_id = item_id,
		text    = resp.user_text,
		rev     = resp.action_item_rev,
	}, NOTIFICATION_ANSWER_WAIT)
	notif_replies.calling = false
	if !r.ok {
		notif_clear_early()
		notification_finish_reply(tab_id, item_id, resp.user_text, working, false, r.error)
		return false
	}
	if !r.pending || rid == 0 {
		notif_clear_early()
		notification_finish_reply(tab_id, item_id, resp.user_text, working, true, "")
		return true
	}
	// Fast path: Finished_Event may have arrived while ui_send_user_cmd was pumping.
	for f in notif_replies.early {
		if f.request_id == rid {
			ok := f.ok
			err := strings.clone(f.error, context.temp_allocator)
			notif_clear_early()
			notification_finish_reply(tab_id, item_id, resp.user_text, working, ok, err)
			return ok
		}
	}
	notif_clear_early()
	heap := runtime.heap_allocator()
	if len(notif_replies.pending) >= NOTIF_PENDING_MAX {
		delete(notif_replies.pending[0].item_id, heap)
		delete(notif_replies.pending[0].user_text, heap)
		ordered_remove(&notif_replies.pending, 0)
	}
	append(&notif_replies.pending, Notif_Pending_Reply{
		request_id = rid,
		tab_id     = tab_id,
		item_id    = strings.clone(item_id, heap),
		user_text  = strings.clone(resp.user_text, heap),
		working    = working,
	})
	app.redraw = true
	return true
}

// Dispatches one notification response. Returns true when an action was taken.
notification_response_handle :: proc(resp: Notification_Response) -> bool {
	if resp.action == .Reply {
		return notification_handle_reply(resp)
	}
	// Default click or explicit "Open" button
	if resp.session_id != 0 {
		s := core.find_session(resp.session_id)
		if s == nil {
			toast_show("That session is closed", true)
			app.redraw = true
			return false
		}
		if s.home do return false // stale/home session: ignore safely
		notification_clear_overlays()
		if core.session_need(s) != core.NEED_NONE {
			if tab := core.session_need_tab(s, core.session_need(s)); tab != nil && s.machine == 0 do ui_do(core.Focus_Tab{tab_id = tab.id})
			else do ui_do(core.Focus_Session{session = s.id})
		} else do ui_do(core.Focus_Session{session = s.id, reopen = true}) // a dead pi starts again
		if resp.tab_id != 0 {
			if ts, t, _ := find_tab(resp.tab_id); ts != nil && ts.id == resp.session_id && t != nil {
				ui_do(core.Focus_Tab{tab_id = resp.tab_id})
			}
		}
		ui_do(core.Notifications_Mark_Read{session = resp.session_id})
		app.redraw = true
		return true
	}
	if resp.kind == "job" || resp.job_id != "" {
		notification_clear_overlays()
		ui_do(core.Set_Left_Tab{tab = .Jobs})
		app.redraw = true
		return true
	}
	if resp.kind == "atlas" {
		notification_clear_overlays()
		ui_do(core.Set_Home{open = true}) // Atlas (deckhand.atlas)
		return true
	}
	return false
}

// Drains all queued OS notification responses on the main thread.
notification_responses_drain :: proc() -> bool {
	client.busy += 1
	defer client.busy -= 1
	handled := false
	for {
		resp, ok := platform_notify_poll()
		if !ok do break
		notification_response_handle(resp)
		handled = true
	}
	return handled
}

NOTIFICATION_ANSWER_WAIT :: 5 * time.Second

// Sends a local-user command synchronously across both transports (in-process inbox and
// separate-core socket) and returns its Result and request_id.
@(private = "file")
notification_send_user_cmd :: proc(cmd: core.Command, wait: time.Duration) -> (r: core.Result, request_id: u64) {
	if !client.attached {
		reply: core.Reply
		request_id = core.inbox_submit(cmd, {kind = .UI}, &reply)
		core.inbox_drain()
		r = core.result_clone(reply.result, context.temp_allocator)
		core.result_free(reply.result)
		return
	}
	if client.sock != nil do return client_call_wait(cmd, wait)
	client_facts()
	id := client_next_id()
	client_send_raw(core.window_msg_command(cmd, id))
	for core.window_link_pump() {}
	core.inbox_drain()
	request_id = client.pending[id] or_else 0
	return client_take_result(id), request_id
}
