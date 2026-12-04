package core

import "core:fmt"
import "core:strings"
import "core:testing"

@(private = "file")
ai_test_reset :: proc() {
	for &os_s in state.open_sessions {
		delete(os_s.pi_session_id)
		delete(os_s.session_dir)
		delete(os_s.session_file)
		delete(os_s.cwd)
		delete(os_s.title)
		for &tb in os_s.tabs {
			delete(tb.title)
			delete(tb.cwd)
			tab_clear_panels(&tb)
			delete(tb.panels)
			tab_clear_action_items(&tb)
			delete(tb.action_items)
			for bl in tb.blockers do delete(bl)
			delete(tb.blockers)
			prog_summary_free(&tb.prog)
		}
		delete(os_s.tabs)
		delete(os_s.panes)
		delete(os_s.nodes)
		delete(os_s.pane_mru)
		delete(os_s.comments)
	}
	delete(state.open_sessions)
	state.open_sessions = {}
	state.current_session = 0
	for &n in state.notices.items do notice_free(&n)
	delete(state.notices.items)
	state.notices = {}
}

@(private = "file")
ai_make_pi_tab :: proc(sid, tid: u64, agent: Agent_State = .Idle, status: Tab_Status = .Running) -> ^Tab {
	os_s := Open_Session {
		id            = sid,
		agent         = .Pi,
		pi_session_id = strings.clone(fmt.tprintf("sess-%d", sid)),
		cwd           = strings.clone("/tmp/proj"),
		active_tab    = tid,
	}
	append(&os_s.tabs, Tab{
		id     = tid,
		kind   = Pi_Tab{},
		title  = strings.clone("pi"),
		status = status,
		agent  = agent,
	})
	append(&state.open_sessions, os_s)
	return &state.open_sessions[len(state.open_sessions) - 1].tabs[0]
}

@(private = "file")
ai_captured_tab: u64
@(private = "file")
ai_captured_req: u64
@(private = "file")
ai_captured_body: string
@(private = "file")
ai_stub_ok: bool

@(private = "file")
ai_bridge_stub :: proc(tab_id: u64, request_id: u64, body: string) -> bool {
	ai_captured_tab = tab_id
	ai_captured_req = request_id
	delete(ai_captured_body)
	ai_captured_body = strings.clone(body)
	return ai_stub_ok
}

@(test)
action_items_set_callers_bounds_and_sanitizing :: proc(t: ^testing.T) {
	ai_test_reset()
	defer ai_test_reset()

	tab := ai_make_pi_tab(10, 101, .Working)
	own_bridge := Caller{kind = .Panel, tab_id = 101}
	other_bridge := Caller{kind = .Panel, tab_id = 999}
	claude_bridge := Caller{kind = .Panel, tab_id = 101, claude = true}

	item := Action_Item_In {
		id              = "ai-1",
		title           = "Pick\nstrategy\u202e\x07",
		body            = "Line 1\r\nLine\u202e 2\x01\tindented",
		mode            = .Single,
		options         = []Action_Item_Option_In{
			{label = "Redis\nfast", description = "Shared\tcache\u2066"},
			{label = "SQLite", description = "Local file"},
		},
		allow_free_text = true,
		default_plan    = "Using in-memory\nstub",
		status          = .Open,
	}
	cmd := Action_Items_Set{tab_id = 101, items = []Action_Item_In{item}}

	// Caller rules: only the tab's own non-Claude pi bridge may call action_items.set.
	testing.expect(t, !run_command(cmd, Caller{kind = .UI}).ok, "UI must not call action_items.set")
	testing.expect(t, !run_command(cmd, Caller{kind = .Control}).ok, "Control must not call action_items.set")
	testing.expect(t, !run_command(cmd, Caller{kind = .Mod, mod_id = "m", mod_caps = {.Display}}).ok, "Mod must not call action_items.set")
	testing.expect(t, !run_command(cmd, Caller{kind = .App, tab_id = 101}).ok, "App must not call action_items.set")
	testing.expect(t, !run_command(cmd, other_bridge).ok, "other tab's bridge must be refused")
	testing.expect(t, !run_command(cmd, claude_bridge).ok, "Claude tab token must be refused")

	// Own bridge succeeds and sanitizes untrusted text.
	r := run_command(cmd, own_bridge)
	testing.expectf(t, r.ok, "own bridge should succeed: %s", r.error)
	testing.expect_value(t, len(tab.action_items), 1)
	got := tab.action_items[0]
	testing.expect_value(t, got.id, "ai-1")
	testing.expect_value(t, got.title, "Pick strategy")
	testing.expect(t, !strings.contains(got.title, "\u202e"), "bidi override stripped from title")
	testing.expect_value(t, got.body, "Line 1\nLine 2 \tindented")
	testing.expect(t, !strings.contains(got.body, "\u202e"), "bidi override stripped from context")
	testing.expect_value(t, got.options[0].label, "Redis fast")
	testing.expect_value(t, got.options[0].description, "Shared cache")
	testing.expect_value(t, got.default_plan, "Using in-memory stub")

	// Bounds & validation checks.
	bad_id := Action_Items_Set{tab_id = 101, items = []Action_Item_In{{id = "bad id!", title = "x", mode = .Open}}}
	testing.expect(t, !run_command(bad_id, own_bridge).ok, "invalid id chars refused")

	dup_id := Action_Items_Set{tab_id = 101, items = []Action_Item_In{
		{id = "ai-1", title = "A", mode = .Open},
		{id = "ai-1", title = "B", mode = .Open},
	}}
	testing.expect(t, !run_command(dup_id, own_bridge).ok, "duplicate id refused")

	open_with_opts := Action_Items_Set{tab_id = 101, items = []Action_Item_In{
		{id = "ai-2", title = "Open", mode = .Open, options = []Action_Item_Option_In{{label = "X"}}},
	}}
	testing.expect(t, !run_command(open_with_opts, own_bridge).ok, "open item with options refused")

	choice_no_opts := Action_Items_Set{tab_id = 101, items = []Action_Item_In{
		{id = "ai-3", title = "Single", mode = .Single},
	}}
	testing.expect(t, !run_command(choice_no_opts, own_bridge).ok, "single item without options refused")

	too_many := make([]Action_Item_In, ACTION_ITEMS_MAX + 1, context.temp_allocator)
	for i in 0 ..< len(too_many) {
		too_many[i] = Action_Item_In{id = fmt.tprintf("ai-%d", i + 1), title = "T", mode = .Open}
	}
	testing.expect(t, !run_command(Action_Items_Set{tab_id = 101, items = too_many}, own_bridge).ok, "over max items refused")

	// Bridge disconnect (agent = .Unknown, posted internally by socket layer) clears action items.
	r_disc := run_command(Pi_Status_Update{tab_id = 101, agent = .Unknown}, Caller{kind = .Internal})
	testing.expect(t, r_disc.ok, "disconnect status update ok")
	testing.expect_value(t, len(tab.action_items), 0)

	// Exited tab refuses action_items.set.
	tab.status = .Exited
	testing.expect(t, !run_command(cmd, own_bridge).ok, "exited tab refuses action_items.set")
}

@(test)
action_item_answer_callers_validation_and_redaction :: proc(t: ^testing.T) {
	ai_test_reset()
	defer ai_test_reset()
	saved := action_item_bridge_send
	action_item_bridge_send = ai_bridge_stub
	defer {
		action_item_bridge_send = saved
		delete(ai_captured_body)
		ai_captured_body = ""
	}

	_ = ai_make_pi_tab(11, 201, .Working)
	own_bridge := Caller{kind = .Panel, tab_id = 201}
	ui := Caller{kind = .UI}

	r_set := run_command(Action_Items_Set{
		tab_id = 201,
		items  = []Action_Item_In{
			{
				id              = "ai-1",
				title           = "Pick DB",
				mode            = .Single,
				options         = []Action_Item_Option_In{{label = "Postgres"}, {label = "SQLite"}},
				allow_free_text = false,
				status          = .Open,
			},
			{
				id              = "ai-2",
				title           = "Open question",
				mode            = .Open,
				allow_free_text = true,
				status          = .Open,
			},
			{
				id              = "ai-3",
				title           = "Multi choice",
				mode            = .Multi,
				options         = []Action_Item_Option_In{{label = "A"}, {label = "B"}, {label = "C"}},
				allow_free_text = true,
				status          = .Answered_Pending,
				answer_selected = []int{0},
				answer_text     = "old note",
			},
		},
	}, own_bridge)
	testing.expect(t, r_set.ok, "seed items ok")

	ai_stub_ok = true
	ans_ok := Action_Item_Answer{tab_id = 201, item_id = "ai-1", selected = []int{1}}

	// Caller rules: only local .UI / .Internal (.User_Here).
	testing.expect(t, !run_command(ans_ok, own_bridge).ok, "bridge cannot answer")
	testing.expect(t, !run_command(ans_ok, Caller{kind = .Control}).ok, "control cannot answer")
	testing.expect(t, !run_command(ans_ok, Caller{kind = .Mod, mod_id = "m", mod_caps = {.Display}}).ok, "mod cannot answer")
	testing.expect(t, !run_command(ans_ok, Caller{kind = .Script}).ok, "script cannot answer")
	testing.expect(t, !run_command(ans_ok, Caller{kind = .UI, hub = true}).ok, "remote hub cannot answer")

	// Validation rules.
	testing.expect(t, !run_command(Action_Item_Answer{tab_id = 201, item_id = "missing", selected = []int{0}}, ui).ok, "unknown item refused")
	testing.expect(t, !run_command(Action_Item_Answer{tab_id = 201, item_id = "ai-1", selected = []int{5}}, ui).ok, "out-of-range option refused")
	testing.expect(t, !run_command(Action_Item_Answer{tab_id = 201, item_id = "ai-1", selected = []int{-1}}, ui).ok, "negative option refused")
	testing.expect(t, !run_command(Action_Item_Answer{tab_id = 201, item_id = "ai-1", selected = []int{0, 1}}, ui).ok, "single mode rejects 2 selections")
	testing.expect(t, !run_command(Action_Item_Answer{tab_id = 201, item_id = "ai-1", selected = []int{0}, text = "extra"}, ui).ok, "free text refused when allow_free_text=false")
	testing.expect(t, !run_command(Action_Item_Answer{tab_id = 201, item_id = "ai-1"}, ui).ok, "empty answer refused")
	testing.expect(t, !run_command(Action_Item_Answer{tab_id = 201, item_id = "ai-2", selected = []int{0}, text = "hi"}, ui).ok, "open mode rejects option selection")
	testing.expect(t, !run_command(Action_Item_Answer{tab_id = 201, item_id = "ai-2", text = "   "}, ui).ok, "whitespace-only open answer refused")

	// Disconnected bridge fails cleanly.
	ai_stub_ok = false
	r_disc := run_command(ans_ok, ui)
	testing.expect(t, !r_disc.ok && strings.contains(r_disc.error, "no bridge"), "disconnected bridge returns clear error")

	// Valid answer forwards pi.action_item_answer to bridge.
	ai_stub_ok = true
	r1 := run_command(ans_ok, ui, request_id = 42)
	testing.expect(t, r1.ok && r1.pending, "valid answer is pending bridge reply")
	testing.expect_value(t, ai_captured_tab, u64(201))
	testing.expect_value(t, ai_captured_req, u64(42))
	testing.expect_value(t, ai_captured_body, `"pi.action_item_answer","item_id":"ai-1","selected":[1],"text":""`)

	// Editing an answered_pending multi-choice item with duplicate indices deduplicates cleanly.
	r2 := run_command(Action_Item_Answer{tab_id = 201, item_id = "ai-3", selected = []int{2, 0, 2}, text = "updated\nnote"}, ui, request_id = 43)
	testing.expect(t, r2.ok && r2.pending, "editing answered_pending succeeds")
	testing.expect_value(t, ai_captured_body, `"pi.action_item_answer","item_id":"ai-3","selected":[2,0],"text":"updated\nnote"`)

	// Redaction check: neither user answer text nor untrusted agent item fields leak in redacted logs.
	red_set := command_json(Action_Items_Set{
		tab_id = 201,
		items  = []Action_Item_In{{id = "ai-1", title = "SECRET_AGENT_TITLE", body = "SECRET_CONTEXT", mode = .Open}},
	}, redact = true)
	testing.expect(t, !strings.contains(red_set, "SECRET_AGENT_TITLE"), "agent title redacted from commands.log")
	testing.expect(t, !strings.contains(red_set, "SECRET_CONTEXT"), "agent context redacted from commands.log")
	testing.expect(t, strings.contains(red_set, "<redacted 1 items>"), "action_items.set logs item count only")

	red_ans := command_json(Action_Item_Answer{tab_id = 201, item_id = "ai-2", text = "MY_SECRET_ANSWER"}, redact = true)
	testing.expect(t, !strings.contains(red_ans, "MY_SECRET_ANSWER"), "user answer redacted from commands.log")
	testing.expect(t, strings.contains(red_ans, "<redacted 16 bytes>"), "action_item_answer logs byte count only")
}

@(test)
action_items_state_wire_and_attention :: proc(t: ^testing.T) {
	ai_test_reset()
	defer ai_test_reset()

	tab := ai_make_pi_tab(12, 301, .Idle)
	own_bridge := Caller{kind = .Panel, tab_id = 301}

	// Initially idle with no open items -> no dot.
	testing.expect_value(t, tab_status_view(tab^).dot, Row_Status.None)

	// Publish 1 open item while idle -> softer .Question dot, NOT .Waiting, tooltip names open action item.
	r := run_command(Action_Items_Set{
		tab_id = 301,
		items  = []Action_Item_In{{
			id              = "ai-1",
			title           = "Confirm rollout",
			body            = "Details **here**",
			mode            = .Single,
			options         = []Action_Item_Option_In{{label = "Canary"}, {label = "Full"}},
			allow_free_text = true,
			default_plan    = "Staging only",
			status          = .Open,
		}},
	}, own_bridge)
	testing.expect(t, r.ok, "set open item ok")
	testing.expect(t, !tab.waiting, "open action item must never set tab.waiting")
	testing.expect_value(t, tab_status_view(tab^).dot, Row_Status.Question)
	testing.expect(t, strings.contains(status_explain(tab^), "1 open action item"), "tooltip mentions open action item")
	testing.expect_value(t, tab_need(tab^), NEED_WAITING)

	// While agent is working -> dot stays .Running (never .Waiting or .Question).
	tab.agent = .Working
	testing.expect_value(t, tab_status_view(tab^).dot, Row_Status.Running)
	testing.expect(t, !tab.waiting, "working with open item must not set tab.waiting")

	// Back to idle, mark item answered_pending -> no longer counts as open, so dot clears to .None.
	tab.agent = .Idle
	r_pend := run_command(Action_Items_Set{
		tab_id = 301,
		items  = []Action_Item_In{{
			id              = "ai-1",
			title           = "Confirm rollout",
			body            = "Details **here**",
			mode            = .Single,
			options         = []Action_Item_Option_In{{label = "Canary"}, {label = "Full"}},
			allow_free_text = true,
			status          = .Answered_Pending,
			answer_selected = []int{0},
			answer_text     = "10% first",
		}},
	}, own_bridge)
	testing.expect(t, r_pend.ok, "set answered_pending ok")
	testing.expect_value(t, tab_status_view(tab^).dot, Row_Status.None)

	// State wire round-trip (state.full + state.delta clear).
	sent: State_Sent
	defer state_sent_free(&sent)
	full := state_full_json(&state, &sent)
	testing.expect(t, strings.contains(full, `"context":"Details **here**"`), "state wire uses context key, not body")
	testing.expect(t, !strings.contains(full, `"body":"Details **here**"`), "state wire must not use body key")
	replica: State
	defer replica_free(&replica)
	err := replica_apply(&replica, full)
	testing.expectf(t, err == "", "replica state.full failed: %s", err)
	testing.expect_value(t, len(replica.open_sessions), 1)
	testing.expect_value(t, len(replica.open_sessions[0].tabs[0].action_items), 1)
	rep_it := replica.open_sessions[0].tabs[0].action_items[0]
	testing.expect_value(t, rep_it.id, "ai-1")
	testing.expect_value(t, rep_it.rev, u64(1))
	testing.expect_value(t, rep_it.body, "Details **here**")
	testing.expect_value(t, rep_it.status, Action_Item_Status.Answered_Pending)
	testing.expect_value(t, len(rep_it.answer_selected), 1)
	testing.expect_value(t, rep_it.answer_selected[0], 0)
	testing.expect_value(t, rep_it.answer_text, "10% first")

	// Clear items -> delta removes action_items:301 and replica clears its slice.
	r_clr := run_command(Action_Items_Set{tab_id = 301, items = nil}, own_bridge)
	testing.expect(t, r_clr.ok, "clear items ok")
	delta, has_delta := state_delta_json(&state, &sent)
	testing.expect(t, has_delta, "clearing items produces delta")
	err2 := replica_apply(&replica, delta)
	testing.expectf(t, err2 == "", "replica state.delta failed: %s", err2)
	testing.expect_value(t, len(replica.open_sessions[0].tabs[0].action_items), 0)
}

@(test)
action_item_answer_rev_mismatch_and_web_caller_refused :: proc(t: ^testing.T) {
	ai_test_reset()
	defer ai_test_reset()

	prev_send := action_item_bridge_send
	action_item_bridge_send = ai_bridge_stub
	defer {
		action_item_bridge_send = prev_send
		delete(ai_captured_body)
		ai_captured_body = ""
	}
	ai_stub_ok = true

	_ = ai_make_pi_tab(13, 401, .Working)
	own_bridge := Caller{kind = .Panel, tab_id = 401}

	r := run_command(Action_Items_Set{
		tab_id = 401,
		items  = []Action_Item_In{{
			id      = "ai-1",
			rev     = 1,
			title   = "API compatibility",
			mode    = .Single,
			options = []Action_Item_Option_In{{label = "Keep v1"}, {label = "Drop v1"}},
		}},
	}, own_bridge)
	testing.expect(t, r.ok, "initial rev 1 set ok")

	// Agent updates the item (reorders options) and bumps rev -> 2.
	r_upd := run_command(Action_Items_Set{
		tab_id = 401,
		items  = []Action_Item_In{{
			id      = "ai-1",
			rev     = 2,
			title   = "API compatibility",
			mode    = .Single,
			options = []Action_Item_Option_In{{label = "Drop v1"}, {label = "Keep v1"}},
		}},
	}, own_bridge)
	testing.expect(t, r_upd.ok, "updated rev 2 set ok")

	// Stale answer echoing rev 1 is refused in core before reaching the bridge.
	ai_captured_req = 0
	r_stale := run_command(Action_Item_Answer{
		tab_id   = 401,
		item_id  = "ai-1",
		selected = []int{0},
		rev      = 1,
	}, {kind = .UI}, request_id = 88)
	testing.expect(t, !r_stale.ok, "stale rev must be refused")
	testing.expect(t, strings.contains(r_stale.error, "The agent changed this question"), "clear stale-question error")
	testing.expect_value(t, ai_captured_req, u64(0))

	// Web caller (Caller{kind=.UI, web=true}) is refused action_item_answer (User_Here only).
	r_web := run_command(Action_Item_Answer{
		tab_id   = 401,
		item_id  = "ai-1",
		selected = []int{1},
		rev      = 2,
	}, {kind = .UI, web = true}, request_id = 89)
	testing.expect(t, !r_web.ok, "web UI caller must be refused action_item_answer")
	testing.expect_value(t, ai_captured_req, u64(0))

	// Matching rev 2 from local UI succeeds and forwards rev to the bridge.
	r_ok := run_command(Action_Item_Answer{
		tab_id   = 401,
		item_id  = "ai-1",
		selected = []int{1},
		rev      = 2,
	}, {kind = .UI}, request_id = 90)
	testing.expect(t, r_ok.ok && r_ok.pending, "matching rev accepted and pending")
	testing.expect_value(t, ai_captured_req, u64(90))
	testing.expect(t, strings.contains(ai_captured_body, `"rev":2`), "bridge payload includes rev")
}
