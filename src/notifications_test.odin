package main

// Window unit tests for interactive macOS notification response routing (notifications.odin):
// session/tab click (closing Atlas/Settings overlays), job click (opening Jobs tab + expanding job),
// inline Reply for open action items (via Action_Item_Answer), and safe handling of stale/invalid targets.

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:testing"
import "core"

@(private = "file")
notif_test_reset :: proc() {
	context.allocator = runtime.heap_allocator()
	if action_item_open() do action_item_close(save_draft = false)
	notification_replies_reset()
	context.allocator = tk_window_reset()
	state.layout.left_open = true
	state.layout.right_open = true
	spage.on = false
	upage.on = false
	deck.on = false
	menu = {}
	toast = {}
	jobs_ui_set("", false)
}

@(private = "file")
notif_make_session :: proc(sid, pi_tid: u64, extra_tid: u64 = 0, machine: u64 = 0) {
	s := core.Open_Session {
		id            = sid,
		agent         = .Pi,
		pi_session_id = strings.clone(fmt.tprintf("pi-notif-%d", sid)),
		cwd           = strings.clone("/tmp/notif-test"),
		active_tab    = pi_tid,
		machine       = machine,
	}
	append(&s.tabs, core.Tab{
		id      = pi_tid,
		kind    = core.Pi_Tab{},
		title   = strings.clone("pi"),
		status  = .Running,
		agent   = .Idle,
		machine = machine,
	})
	if extra_tid != 0 {
		append(&s.tabs, core.Tab{
			id      = extra_tid,
			kind    = core.Shell_Tab{},
			title   = strings.clone("shell"),
			status  = .Running,
			machine = machine,
		})
	}
	append(&state.open_sessions, s)
}

@(test)
notification_click_focuses_session_tab_and_closes_overlays :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	notif_test_reset()
	defer notif_test_reset()

	notif_make_session(10, 100)
	notif_make_session(20, 200, 201)
	state.current_session = 10
	state.home_open = true
	spage.on = true
	state.focus_widget = strings.clone("settings_page")
	append(&state.notices.items, core.Notice{id = 1, kind = .Waiting, session = 20, tab_id = 201, title = strings.clone("sess 20")})

	ok := notification_response_handle(Notification_Response{
		session_id = 20,
		tab_id     = 201,
		kind       = "waiting",
		action     = .Default,
	})
	core.inbox_drain()

	testing.expect(t, ok, "session click handled")
	testing.expect(t, !state.home_open, "Atlas page closed")
	testing.expect(t, !settings_page_shown(), "Settings page closed")
	testing.expect_value(t, state.current_session, u64(20))
	s20 := core.find_session(20)
	if testing.expect(t, s20 != nil, "session 20 exists") {
		testing.expect_value(t, s20.active_tab, u64(201))
	}
	testing.expect(t, state.notices.items[0].read, "session notification marked read")

	// Explicit "Open" action switches back to session 10 tab 100
	ok2 := notification_response_handle(Notification_Response{
		session_id = 10,
		tab_id     = 100,
		kind       = "finished",
		action     = .Open,
	})
	core.inbox_drain()
	testing.expect(t, ok2, "Open action handled")
	testing.expect_value(t, state.current_session, u64(10))
	s10 := core.find_session(10)
	if testing.expect(t, s10 != nil, "session 10 exists") {
		testing.expect_value(t, s10.active_tab, u64(100))
	}
}

@(test)
notification_click_job_opens_jobs_view :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	notif_test_reset()
	defer notif_test_reset()

	state.layout.left_open = false
	state.layout.left_tab = .Sessions
	spage.on = true
	append(&state.jobs, core.Job_Row{id = strings.clone("nightly-deps"), name = strings.clone("Nightly deps")})

	ok := notification_response_handle(Notification_Response{
		kind   = "job",
		job_id = "nightly-deps",
		action = .Default,
	})
	core.inbox_drain()

	testing.expect(t, ok, "job click handled")
	testing.expect(t, !settings_page_shown(), "Settings page closed")
	testing.expect_value(t, state.layout.left_tab, core.Left_Tab.Jobs)
	testing.expect(t, state.layout.left_open, "left sidebar opened for Jobs")
	testing.expect_value(t, jobs_expanded(), "nightly-deps")
}

@(private = "file")
notif_bridge_calls: [dynamic]string // "<tab id>|<payload>"
@(private = "file")
notif_bridge_last_rid: u64
@(private = "file")
notif_old_send: proc(tab_id: u64, request_id: u64, payload: string) -> bool

@(private = "file")
notif_bridge_clear :: proc() {
	for s in notif_bridge_calls do delete(s)
	clear(&notif_bridge_calls)
	notif_bridge_last_rid = 0
}

// A reset window whose action-item answers the bridge catches until t ends; with sid, session sid
// with pi tab tid holding an open free-text item `item` at revision rev.
@(private = "file")
notif_reply_setup :: proc(t: ^testing.T, sid, tid: u64, item: string, rev: u64) {
	notif_test_reset()
	notif_bridge_clear()
	notif_old_send = core.action_item_bridge_send
	core.action_item_bridge_send = proc(tab_id: u64, request_id: u64, payload: string) -> bool {
		notif_bridge_last_rid = request_id
		append(&notif_bridge_calls, fmt.aprintf("%d|%s", tab_id, payload, allocator = runtime.heap_allocator()))
		return true
	}
	testing.cleanup(t, proc(_: rawptr) {
		core.action_item_bridge_send = notif_old_send
		notif_bridge_clear()
		notif_test_reset()
	}, nil)
	if sid == 0 do return
	notif_make_session(sid, tid)
	tab := &core.find_session(sid).tabs[0]
	append(&tab.action_items, core.Action_Item{id = strings.clone(item), rev = rev, title = strings.clone("Question"), mode = .Open, allow_free_text = true, status = .Open})
}

// The banner's Reply: session sid, tab tid, the item and the revision it showed.
@(private = "file")
notif_reply :: proc(sid, tid: u64, item: string, rev: u64, text: string, truncated := false) -> bool {
	return notification_response_handle(Notification_Response{session_id = sid, tab_id = tid, action_item_rev = rev, kind = "waiting", action_item_id = item, action = .Reply, user_text = text, reply_truncated = truncated})
}

// An inline Reply answers an open free-text item through its tab's bridge (the item, the text, the
// revision the banner showed); with no tab id the session's pi tab is found.
@(test)
notification_reply_answers_open_action_item :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	notif_reply_setup(t, 30, 300, "q1", 3)
	testing.expect(t, notif_reply(30, 300, "q1", 3, "Go ahead and deploy"), "inline reply submitted")
	if testing.expect_value(t, len(notif_bridge_calls), 1) {
		msg := notif_bridge_calls[0]
		testing.expect(t, strings.has_prefix(msg, "300|"), msg)
		for want in ([]string{`"pi.action_item_answer"`, `"item_id":"q1"`, `"text":"Go ahead and deploy"`, `"rev":3`}) do testing.expect(t, strings.contains(msg, want), msg)
	}
	notif_bridge_clear()
	testing.expect(t, notif_reply(30, 0, "q1", 3, "Second reply"), "fallback via session_id succeeded")
	testing.expect_value(t, len(notif_bridge_calls), 1)
}

// A Reply the item cannot take is refused with an error toast and nothing sent: a banner from an
// older revision (the agent changed the question) or none, a reply the native side marked
// truncated (over 4096 bytes), one past ACTION_ITEM_ANSWER_TEXT_MAX.
@(test)
notification_reply_refusals :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	notif_reply_setup(t, 31, 310, "q", 2)
	cases := []struct {
		rev:       u64,
		text:      string,
		truncated: bool,
		says:      string,
	} {
		{1, "Old answer", false, "changed this question"},
		{0, "No rev answer", false, ""},
		{2, "partial reply", true, "too long"},
		{2, strings.repeat("a", core.ACTION_ITEM_ANSWER_TEXT_MAX + 1, context.temp_allocator), false, ""},
	}
	for c in cases {
		toast = {}
		testing.expectf(t, !notif_reply(31, 310, "q", c.rev, c.text, c.truncated), "rev %d, truncated %v: refused", c.rev, c.truncated)
		testing.expectf(t, toast.err && strings.contains(toast.text, c.says), "rev %d, truncated %v: toast %q", c.rev, c.truncated, toast.text)
		testing.expect_value(t, len(notif_bridge_calls), 0)
	}
}

// A sent reply is pending: no "Reply sent" before the bridge answers; a late refusal shows as an
// error toast (its reason), a late success as "Reply sent".
@(test)
notification_reply_tracks_pending_and_surfaces_late_failure :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	notif_reply_setup(t, 32, 320, "q-pend", 1)
	cases := []struct {
		text:  string,
		ok:    bool,
		error: string,
		toast: []string,
	} {
		{"Ship it", false, "The agent withdrew this question", {"Action item reply failed", "withdrew this question"}},
		{"Retry", true, "", {"Reply sent"}},
	}
	for c in cases {
		toast = {}
		testing.expectf(t, notif_reply(32, 320, "q-pend", 1, c.text), "%s: pending reply accepted", c.text)
		testing.expect(t, notif_bridge_last_rid != 0, "request_id recorded")
		testing.expect_value(t, toast.text, "") // must NOT claim "Reply sent" while pending
		notification_on_event(core.Finished_Event{request_id = notif_bridge_last_rid, result = {ok = c.ok, error = c.error}})
		testing.expectf(t, notification_responses_tick(), "%s: tick settled", c.text)
		testing.expectf(t, toast.err == !c.ok, "%s: error toast %v", c.text, toast.err)
		for want in c.toast do testing.expectf(t, strings.contains(toast.text, want), "%s: toast %q", c.text, toast.text)
	}
	testing.expect_value(t, toast.text, "Reply sent")
}

// Responses with nothing to act on are ignored and send nothing: a session that is gone, an item
// already answered, withdrawn, a strict single choice (no free text), a blank reply, an item of
// another machine's session.
@(test)
notification_ignores_stale_and_invalid_responses :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	notif_reply_setup(t, 0, 0, "", 0)
	notif_make_session(40, 400)
	notif_make_session(50, 500, machine = 2)
	state.current_session = 40
	tab40 := &core.find_session(40).tabs[0]
	append(&tab40.action_items, core.Action_Item{id = strings.clone("answered"), rev = 1, title = strings.clone("Already answered"), mode = .Open, allow_free_text = true, status = .Answered_Pending})
	append(&tab40.action_items, core.Action_Item{id = strings.clone("strict"), rev = 1, title = strings.clone("Strict choice"), mode = .Single, allow_free_text = false, status = .Open})
	tab50 := &core.find_session(50).tabs[0]
	append(&tab50.action_items, core.Action_Item{id = strings.clone("remote-q"), rev = 1, title = strings.clone("Remote Q"), mode = .Open, allow_free_text = true, status = .Open})

	cases := []struct {
		r:    Notification_Response,
		what: string,
	} {
		{{session_id = 99999, tab_id = 99999, kind = "waiting", action = .Default}, "stale session"},
		{{session_id = 40, tab_id = 400, action_item_id = "answered", action_item_rev = 1, action = .Reply, user_text = "late"}, "answered item"},
		{{session_id = 40, tab_id = 400, action_item_id = "withdrawn", action_item_rev = 1, action = .Reply, user_text = "late"}, "missing item"},
		{{session_id = 40, tab_id = 400, action_item_id = "strict", action_item_rev = 1, action = .Reply, user_text = "free text"}, "strict choice"},
		{{session_id = 40, tab_id = 400, action_item_id = "strict", action_item_rev = 1, action = .Reply, user_text = "  \n\t "}, "empty reply"},
		{{session_id = 50, tab_id = 500, action_item_id = "remote-q", action_item_rev = 1, action = .Reply, user_text = "hi"}, "remote item"},
	}
	for c in cases {
		testing.expectf(t, !notification_response_handle(c.r), "%s ignored", c.what)
		testing.expect_value(t, state.current_session, u64(40))
	}
	testing.expect_value(t, len(notif_bridge_calls), 0)
}
