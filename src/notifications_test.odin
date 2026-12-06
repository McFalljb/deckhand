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
	core.inbox_drain()
	state^ = core.State {
		layout = {
			left_width  = core.LEFT_WIDTH_DEFAULT,
			right_width = core.RIGHT_WIDTH_DEFAULT,
			left_open   = true,
			right_open  = true,
		},
	}
	spage.on = false
	upage.on = false
	deck.on = false
	menu = {}
	toast = {}
	jobs_ui_set("", false)
	core.platform = {quit = proc() {}}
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
notif_bridge_calls: [dynamic]string

@(private = "file")
notif_bridge_clear :: proc() {
	for s in notif_bridge_calls do delete(s)
	clear(&notif_bridge_calls)
}

@(test)
notification_reply_answers_open_action_item :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	notif_test_reset()
	notif_bridge_clear()
	old_send := core.action_item_bridge_send
	core.action_item_bridge_send = proc(tab_id: u64, request_id: u64, payload: string) -> bool {
		append(&notif_bridge_calls, fmt.aprintf("%d|%s", tab_id, payload))
		return true
	}
	defer {
		core.action_item_bridge_send = old_send
		notif_bridge_clear()
		notif_test_reset()
	}

	notif_make_session(30, 300)
	tab := &core.find_session(30).tabs[0]
	append(&tab.action_items, core.Action_Item{
		id              = strings.clone("q1"),
		rev             = 3,
		title           = strings.clone("Approve rollout?"),
		mode            = .Open,
		allow_free_text = true,
		status          = .Open,
	})

	ok := notification_response_handle(Notification_Response{
		session_id     = 30,
		tab_id         = 300,
		kind           = "waiting",
		action_item_id = "q1",
		action         = .Reply,
		user_text      = "Go ahead and deploy",
	})
	testing.expect(t, ok, "inline reply submitted")
	testing.expect_value(t, len(notif_bridge_calls), 1)
	if len(notif_bridge_calls) == 1 {
		msg := notif_bridge_calls[0]
		testing.expect(t, strings.has_prefix(msg, "300|"), msg)
		testing.expect(t, strings.contains(msg, `"pi.action_item_answer"`), msg)
		testing.expect(t, strings.contains(msg, `"item_id":"q1"`), msg)
		testing.expect(t, strings.contains(msg, `"text":"Go ahead and deploy"`), msg)
		testing.expect(t, strings.contains(msg, `"rev":3`), msg)
	}

	// Fallback resolution via session_id when tab_id == 0
	notif_bridge_clear()
	ok2 := notification_response_handle(Notification_Response{
		session_id     = 30,
		tab_id         = 0,
		kind           = "waiting",
		action_item_id = "q1",
		action         = .Reply,
		user_text      = "Second reply",
	})
	testing.expect(t, ok2, "fallback via session_id succeeded")
	testing.expect_value(t, len(notif_bridge_calls), 1)
}

@(test)
notification_ignores_stale_and_invalid_responses :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	notif_test_reset()
	notif_bridge_clear()
	old_send := core.action_item_bridge_send
	core.action_item_bridge_send = proc(tab_id: u64, request_id: u64, payload: string) -> bool {
		append(&notif_bridge_calls, strings.clone(payload))
		return true
	}
	defer {
		core.action_item_bridge_send = old_send
		notif_bridge_clear()
		notif_test_reset()
	}

	notif_make_session(40, 400)
	notif_make_session(50, 500, machine = 2)
	state.current_session = 40

	tab40 := &core.find_session(40).tabs[0]
	append(&tab40.action_items, core.Action_Item{
		id              = strings.clone("answered"),
		rev             = 1,
		title           = strings.clone("Already answered"),
		mode            = .Open,
		allow_free_text = true,
		status          = .Answered_Pending,
	})
	append(&tab40.action_items, core.Action_Item{
		id              = strings.clone("strict"),
		rev             = 1,
		title           = strings.clone("Strict choice"),
		mode            = .Single,
		allow_free_text = false,
		status          = .Open,
	})
	tab50 := &core.find_session(50).tabs[0]
	append(&tab50.action_items, core.Action_Item{
		id              = strings.clone("remote-q"),
		rev             = 1,
		title           = strings.clone("Remote Q"),
		mode            = .Open,
		allow_free_text = true,
		status          = .Open,
	})

	// Deleted/stale session
	testing.expect(t, !notification_response_handle(Notification_Response{session_id = 99999, tab_id = 99999, kind = "waiting", action = .Default}), "stale session ignored")
	testing.expect_value(t, state.current_session, u64(40))

	// Already answered item
	testing.expect(t, !notification_response_handle(Notification_Response{session_id = 40, tab_id = 400, action_item_id = "answered", action = .Reply, user_text = "late"}), "answered item ignored")

	// Withdrawn/non-existent item
	testing.expect(t, !notification_response_handle(Notification_Response{session_id = 40, tab_id = 400, action_item_id = "withdrawn", action = .Reply, user_text = "late"}), "missing item ignored")

	// Strict single-choice item (disallows free text)
	testing.expect(t, !notification_response_handle(Notification_Response{session_id = 40, tab_id = 400, action_item_id = "strict", action = .Reply, user_text = "free text"}), "strict choice ignored")

	// Whitespace-only reply
	testing.expect(t, !notification_response_handle(Notification_Response{session_id = 40, tab_id = 400, action_item_id = "strict", action = .Reply, user_text = "  \n\t "}), "empty reply ignored")

	// Remote machine session action item
	testing.expect(t, !notification_response_handle(Notification_Response{session_id = 50, tab_id = 500, action_item_id = "remote-q", action = .Reply, user_text = "hi"}), "remote item ignored")

	testing.expect_value(t, len(notif_bridge_calls), 0)
}
