package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import jg "../jsonguard"

@(private = "file")
pa_test_reset :: proc() {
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
			claude_work_reset(tb.id)
			tab_free_kind(&tb)
		}
		delete(os_s.tabs)
		delete(os_s.panes)
		delete(os_s.nodes)
		delete(os_s.pane_mru)
		delete(os_s.comments)
	}
	delete(state.open_sessions)
	state.open_sessions = {}
	for &si in state.sessions {
		delete(si.id)
		delete(si.title)
	}
	delete(state.sessions)
	state.sessions = {}
	state.current_session = 0
	state.home = 0
	state.home_open = false
	for len(state.pending_confirmations) > 0 do pending_confirmation_remove(0)
	delete(state.pending_confirmations)
	state.pending_confirmations = {}
	delete(show_agent_tabs)
	show_agent_tabs = {}
	claude_work_clear_all()
	free_all(context.temp_allocator)
}

@(private = "file")
pa_make_pi_tab :: proc(sid, tid: u64, cwd := "/tmp/proj", status: Tab_Status = .Running) -> (^Open_Session, ^Tab) {
	os_s := Open_Session {
		id            = sid,
		agent         = .Pi,
		pi_session_id = strings.clone(fmt.tprintf("sess-%d", sid)),
		cwd           = strings.clone(cwd),
		active_tab    = tid,
	}
	append(&os_s.tabs, Tab{
		id     = tid,
		kind   = Pi_Tab{},
		title  = strings.clone("pi"),
		status = status,
		agent  = .Idle,
	})
	append(&state.open_sessions, os_s)
	s := &state.open_sessions[len(state.open_sessions) - 1]
	return s, &s.tabs[0]
}

@(private = "file")
pa_captured_tab: u64
@(private = "file")
pa_captured_req: u64
@(private = "file")
pa_captured_body: string
@(private = "file")
pa_stub_ok: bool

@(private = "file")
pa_saved_send: type_of(panel_action_bridge_send)

// pa_test_reset now and when t ends; the bridge stubbed (answering ok) until then.
@(private = "file")
pa_begin :: proc(t: ^testing.T) {
	pa_test_reset()
	testing.cleanup(t, proc(_: rawptr) {pa_test_reset()}, nil)
	pa_saved_send = panel_action_bridge_send
	panel_action_bridge_send = pa_bridge_stub
	pa_stub_ok = true
	testing.cleanup(t, proc(_: rawptr) {
		panel_action_bridge_send = pa_saved_send
		delete(pa_captured_body)
		pa_captured_body = ""
	}, nil)
}

// Tab 101's bridge publishes Subagents with row run-1 and its one Stop action.
@(private = "file")
pa_set_stop :: proc(text := "worker", label := "Stop", confirm := true) -> bool {
	rows := []Panel_Row{{text = text, id = "run-1", actions = []Panel_Row_Action{{id = "stop", label = label, confirm = confirm}}}}
	return run_command(Panel_Set{tab_id = 101, panel = "subagents", title = "Subagents", rows = rows}, Caller{kind = .Panel, tab_id = 101}).ok
}

@(private = "file")
pa_bridge_stub :: proc(tab_id: u64, request_id: u64, body: string) -> bool {
	pa_captured_tab = tab_id
	pa_captured_req = request_id
	delete(pa_captured_body)
	pa_captured_body = strings.clone(body)
	return pa_stub_ok
}

@(test)
panel_set_structured_sanitizes_and_degrades_hostile_rows :: proc(t: ^testing.T) {
	pa_test_reset()
	defer pa_test_reset()

	_, tab := pa_make_pi_tab(10, 101)
	bridge := Caller{kind = .Panel, tab_id = 101}

	// Hostile JSON: malformed structured field types must degrade only those rows, never refuse the panel.
	raw_json := `{"type":"panel.set","panel":"subagents","title":"Subagents","rows":[` +
		`{"text":"good","tone":"accent","id":"run-1:0","subtitle":"Fix\nbug\u202e\u200b now","badge":"Wait\ting","chips":[{"label":"sonnet","tone":"muted"},{"label":"42k\u2066"}],"started_ms":1700000000000,"clickable":true,"actions":[{"id":"stop","label":"Stop\nnow","tone":"error","confirm":true}]},` +
		`{"text":"bad-chips-type","chips":"not-an-array","id":"r2","clickable":true},` +
		`{"text":"bad-ts-type","started_ms":"nope","id":"r3","clickable":true},` +
		`{"text":"bad-id-chars","id":"../escape","clickable":true,"subtitle":"should drop"},` +
		`{"text":"clickable-no-id","clickable":true,"subtitle":"should drop"},` +
		`{"text":"inverted-time","id":"r4","started_ms":2000,"ended_ms":1000},` +
		`{"text":"dup-actions","id":"r5","actions":[{"id":"a","label":"A"},{"id":"a","label":"B"}]},` +
		`{"text":"default-action","id":"r6","actions":[{"id":"default","label":"Bad"}]},` +
		`{"text":"blank-action-lbl","id":"r7","actions":[{"id":"x","label":"\u200b\u202e   "}]},` +
		`{"text":"too-many-chips","id":"r8","chips":[{"label":"1"},{"label":"2"},{"label":"3"},{"label":"4"},{"label":"5"},{"label":"6"},{"label":"7"}]}` +
	`]}`
	cmd, err := parse_command(raw_json, context.temp_allocator)
	testing.expectf(t, err == "", "panel.set with hostile structured fields must parse: %s", err)
	ps := cmd.(Panel_Set)
	ps.tab_id = 101
	r := run_command(ps, bridge)
	testing.expectf(t, r.ok, "panel.set must succeed and degrade bad rows: %s", r.error)
	testing.expect_value(t, len(tab.panels), 1)
	rows := tab.panels[0].rows[:]
	testing.expect_value(t, len(rows), 10)

	// Row 0: valid structured row, control/bidi/invisible chars stripped.
	g := rows[0]
	testing.expect_value(t, g.id, "run-1:0")
	testing.expect_value(t, g.subtitle, "Fix bug now")
	testing.expect(t, !strings.contains(g.subtitle, "\u202e") && !strings.contains(g.subtitle, "\u200b"), "bidi/zw stripped")
	testing.expect_value(t, g.badge, "Wait ing")
	testing.expect_value(t, len(g.chips), 2)
	testing.expect_value(t, g.chips[0].label, "sonnet")
	testing.expect_value(t, g.chips[1].label, "42k")
	testing.expect_value(t, g.started_ms, i64(1700000000000))
	testing.expect(t, g.clickable, "row 0 clickable")
	testing.expect_value(t, len(g.actions), 1)
	testing.expect_value(t, g.actions[0].id, "stop")
	testing.expect_value(t, g.actions[0].label, "Stop now")
	testing.expect(t, g.actions[0].confirm, "confirm preserved")

	// Rows 1..9: every hostile row degraded to plain text only!
	for idx in 1 ..< len(rows) {
		hr := rows[idx]
		testing.expectf(t, hr.id == "" && hr.subtitle == "" && hr.badge == "" && len(hr.chips) == 0 && hr.started_ms == 0 && hr.ended_ms == 0 && !hr.clickable && len(hr.actions) == 0,
			"hostile row %d (%s) must degrade to plain text", idx, hr.text)
	}

	// Invalid UTF-8 in a structured field also degrades that row to plain text.
	bad_bytes := [4]u8{'a', 0xff, 0xfe, 'b'}
	bad_utf8 := string(bad_bytes[:])
	r2 := run_command(Panel_Set{
		tab_id = 101,
		panel  = "utf8",
		rows   = []Panel_Row{
			{text = "plain-ok", id = "r-utf", subtitle = bad_utf8, clickable = true},
			{text = "sibling-ok", id = "r-good", subtitle = "clean", clickable = true},
		},
	}, bridge)
	testing.expect(t, r2.ok, "invalid UTF-8 degrades row rather than failing panel")
	testing.expect_value(t, tab.panels[1].rows[0].id, "")
	testing.expect_value(t, tab.panels[1].rows[0].subtitle, "")
	testing.expect_value(t, tab.panels[1].rows[1].id, "r-good")
	testing.expect_value(t, tab.panels[1].rows[1].subtitle, "clean")
}

@(test)
panel_action_allowlist_and_confirm_gate :: proc(t: ^testing.T) {
	pa_begin(t)

	_, _ = pa_make_pi_tab(10, 101)
	r_set := run_command(Panel_Set{
		tab_id = 101,
		panel  = "subagents",
		rows   = []Panel_Row{
			{
				text      = "worker",
				id        = "run-1",
				clickable = false,
				actions   = []Panel_Row_Action{
					{id = "open", label = "Open output"},
					{id = "interrupt", label = "Interrupt", tone = .Warning, confirm = true},
				},
			},
		},
	}, Caller{kind = .Panel, tab_id = 101})
	testing.expect(t, r_set.ok, "panel.set")

	ui := Caller{kind = .UI}
	// Only the user here or in a paired browser may act (tests/authority/matrix.golden);
	// any harness tab but pi is refused
	for harness, hi in ([]Harness{.Claude, .Codex, .Copilot, .Agy}) {
		s := Open_Session{id = u64(20 + hi), agent = .Claude, pi_session_id = strings.clone(fmt.tprintf("cl-%d", hi)), cwd = strings.clone("/tmp")}
		append(&s.tabs, Tab{id = u64(200 + hi), kind = Claude_Tab{harness = harness}, title = strings.clone("agent"), status = .Running})
		append(&state.open_sessions, s)
		testing.expectf(t, !run_command(Panel_Action{tab_id = u64(200 + hi), panel = "subagents", row = "run-1", action = "open"}, ui, request_id = 20).ok, "%v tab refused", harness)
	}
	// Row is not clickable: default action refused.
	testing.expect(t, !run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1"}, ui).ok, "non-clickable rejects default")
	// Undeclared action refused.
	testing.expect(t, !run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "steer"}, ui).ok, "undeclared action refused")
	// Declared non-confirm action forwards directly.
	r_open := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "open"}, ui, request_id = 50)
	testing.expect(t, r_open.ok && r_open.pending, "declared open forwards")
	testing.expect_value(t, pa_captured_body, `"panel.action","panel":"subagents","row":"run-1","action":"open"`)

	// Declared confirm action parks a confirmation with Deckhand wording (one line, no newline).
	r_ask := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "interrupt"}, ui, request_id = 51)
	testing.expect_value(t, r_ask.error, "needs_confirmation")
	testing.expect(t, r_ask.confirm_token != "", "confirm token returned")
	testing.expect(t, !strings.contains(r_ask.confirm_summary, "\n"), "confirm summary is one line")
	testing.expect(t, strings.contains(r_ask.confirm_summary, "Interrupt") && strings.contains(r_ask.confirm_summary, "worker"), "confirm summary names action and row")

	// Resending with token forwards to bridge.
	r_go := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "interrupt", confirm = r_ask.confirm_token}, ui, request_id = 52)
	testing.expectf(t, r_go.ok && r_go.pending, "confirmed action forwards: %s", r_go.error)
	testing.expect_value(t, pa_captured_body, `"panel.action","panel":"subagents","row":"run-1","action":"interrupt"`)

	// Single-use token: resending the same token again must fail and never forward twice.
	pa_captured_req = 0
	r_dup := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "interrupt", confirm = r_ask.confirm_token}, ui, request_id = 53)
	testing.expect(t, !r_dup.ok, "reused confirm token refused")
	testing.expect_value(t, pa_captured_req, u64(0))
}

// The paired user can send a prompt, but the bridge sees nothing for a confirmed
// action until the bar is answered. A hub still cannot do either.
@(test)
panel_action_paired_browser :: proc(t: ^testing.T) {
	pa_begin(t)
	_, _ = pa_make_pi_tab(10, 101)
	web := Caller{kind = .UI, web = true}
	hub := Caller{kind = .UI, hub = true}
	rows := []Panel_Row{{id = "worker", text = "Updating /Users/private/repo", actions = []Panel_Row_Action{
		{id = "steer", label = "Steer", prompt = "Message"}, {id = "stop", label = "Stop", confirm = true},
	}}}
	testing.expect(t, run_command(Panel_Set{tab_id = 101, panel = "crew", rows = rows}, {kind = .Panel, tab_id = 101}).ok)
	steer := Panel_Action{tab_id = 101, panel = "crew", row = "worker", action = "steer", text = "Check Safari"}
	stop := Panel_Action{tab_id = 101, panel = "crew", row = "worker", action = "stop"}
	for cmd in ([]Panel_Action{steer, stop}) do testing.expect_value(t, run_command(cmd, hub).error, "not allowed for this caller")
	testing.expect_value(t, len(state.pending_confirmations), 0)
	r := run_command(steer, web, request_id = 71)
	testing.expectf(t, r.ok && r.pending, "prompt forwarded: %s", r.error)
	testing.expect_value(t, pa_captured_body, `"panel.action","panel":"crew","row":"worker","action":"steer","text":"Check Safari"`)
	@(static) finished: bool
	finished = false
	old := window.test_event
	defer window.test_event = old
	window.test_event = proc(ev: Event) {
		if f, ok := ev.(Finished_Event); ok && f.request_id == 71 {
			finished = !f.result.ok && f.result.error != "" && !strings.contains(f.result.error, "/Users/private")
		}
	}
	_ = run_command(Bridge_Done{request_id = 71, error = "Cannot read /Users/private/work.md"}, {kind = .Internal})
	testing.expect(t, finished, "a bridge failure names no host folder")
	pa_captured_req = 0
	ask := run_command(stop, web, request_id = 72)
	testing.expect_value(t, ask.error, "needs_confirmation")
	testing.expect_value(t, pa_captured_req, u64(0))
	testing.expect(t, ask.confirm_token != "" && strings.contains(ask.confirm_summary, "Stop") && !strings.contains(ask.confirm_summary, "/Users/private"))
	if !testing.expect_value(t, len(state.pending_confirmations), 1) do return
	parked := state.pending_confirmations[0]
	defer delete(parked.token)
	defer delete(parked.summary)
	defer command_free(parked.command, context.allocator)
	testing.expect_value(t, parked.class, Command_Class.Panel_Action)
	attention, _ := ui_view_json(&state, "attention", {web = true})
	testing.expect(t, strings.contains(attention, "Stop"), "browser gets the protected bar")
	stop.confirm = ask.confirm_token
	testing.expect(t, run_command(stop, web, request_id = 73).pending)
	testing.expect_value(t, pa_captured_req, u64(73))
	testing.expect_value(t, len(state.pending_confirmations), 0)
	_ = run_command(Bridge_Done{request_id = 73, ok = true}, {kind = .Internal})
}

// A prompt parked on the Mac can later be viewed from a paired browser.
@(test)
panel_action_mac_prompt_web_views :: proc(t: ^testing.T) {
	pa_begin(t)
	_, _ = pa_make_pi_tab(10, 101)
	testing.expect(t, pa_set_stop(text = "Updating /Users/private/repo"))
	r := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, {kind = .UI})
	testing.expect_value(t, r.error, "needs_confirmation")
	if !testing.expect_value(t, len(state.pending_confirmations), 1) do return
	parked := state.pending_confirmations[0]
	defer delete(parked.token)
	defer delete(parked.summary)
	defer command_free(parked.command, context.allocator)
	web, _ := ui_view_json(&state, "attention", {web = true})
	testing.expect(t, strings.contains(web, "Updating repo") && !strings.contains(web, "/Users/private"), "browser sees the row without its host folder")
	mac, _ := ui_view_json(&state, "attention", {})
	testing.expect(t, strings.contains(mac, "Updating /Users/private/repo"), "the Mac keeps its original summary")
	s := state
	s.focus_widget = "palette"
	palette, _ := ui_view_json(&s, "actions", {web = true})
	testing.expect(t, strings.contains(palette, fmt.tprintf(`"type":"cancel_confirmation","id":%d`, parked.id)) && !strings.contains(palette, "Updating"), "palette targets the prompt by id without its summary")
}

@(test)
panel_action_confirm_lifecycle_and_wording :: proc(t: ^testing.T) {
	pa_begin(t)

	ui := Caller{kind = .UI}
	bridge := Caller{kind = .Panel, tab_id = 101}

	// Command spec must advertise confirmation class .Panel_Action.
	spec := command_spec("panel.action")
	testing.expect(t, spec != nil && spec.confirm == .Panel_Action, "panel.action spec advertises .Panel_Action confirm class")

	// 1. Confirmation wording: Deckhand's own sentence with icons, ellipsis, non-Latin text,
	//    no %q escapes, bidi stripped, and deceptive label framed inside Deckhand's sentence.
	s, _ := pa_make_pi_tab(10, 101)
	append(&state.sessions, Session{id = strings.clone(s.pi_session_id), title = strings.clone("Fix build")})
	defer {
		for &si in state.sessions {
			delete(si.id)
			delete(si.title)
		}
		clear(&state.sessions)
	}
	testing.expect(t, run_command(Panel_Set{
		tab_id = 101,
		panel  = "subagents",
		title  = "Subagents",
		rows   = []Panel_Row{{
			text    = "● 作業者…\u202e",
			id      = "run-1",
			actions = []Panel_Row_Action{{id = "stop", label = "Quit Deckhand and stop all sessions", confirm = true}},
		}},
	}, bridge).ok)

	r_ask := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, ui, request_id = 1)
	testing.expect_value(t, r_ask.error, "needs_confirmation")
	testing.expectf(t, strings.has_prefix(r_ask.confirm_summary, "Run “Quit Deckhand and stop all sessions” on “● 作業者…” (Subagents, "),
		"unexpected confirm summary: %s", r_ask.confirm_summary)
	testing.expect(t, !strings.contains(r_ask.confirm_summary, "\\u"), "no \\uXXXX escapes in confirm summary")
	testing.expect(t, !strings.contains(r_ask.confirm_summary, "\u202e"), "bidi stripped from confirm summary")
	testing.expect(t, strings.contains(r_ask.confirm_summary, "Fix build"), "confirm summary names session")

	// 2. Tab_Exited clears parked panel.action confirmation.
	testing.expect_value(t, len(state.pending_confirmations), 1)
	testing.expect_value(t, state.pending_confirmations[0].class, Command_Class.Panel_Action)
	r_ex := run_command(Tab_Exited{tab_id = 101, exit = {known = true, code = 0}}, Caller{kind = .Internal})
	testing.expectf(t, r_ex.ok && len(state.pending_confirmations) == 0, "Tab_Exited ok=%v err=%q pending=%d", r_ex.ok, r_ex.error, len(state.pending_confirmations))

	// 3. Bridge drop (Pi_Status .Unknown) clears parked panel.action confirmation.
	pa_test_reset()
	_, _ = pa_make_pi_tab(10, 101)
	testing.expect(t, pa_set_stop())
	_ = run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, ui, request_id = 2)
	testing.expect_value(t, len(state.pending_confirmations), 1)
	_ = run_command(Pi_Status_Update{tab_id = 101, agent = .Unknown}, Caller{kind = .Internal})
	testing.expect_value(t, len(state.pending_confirmations), 0)

	// 4. Close_Session clears parked panel.action confirmation.
	pa_test_reset()
	_, _ = pa_make_pi_tab(10, 101)
	testing.expect(t, pa_set_stop())
	_ = run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, ui, request_id = 3)
	testing.expect_value(t, len(state.pending_confirmations), 1)
	close_session(10, ui)
	testing.expect_value(t, len(state.pending_confirmations), 0)

	// 5. Row republished with confirm=false while bar is up:
	//    Confirm refuses (0 forwards), clears bar; second attempt fails as unknown token; fresh click forwards.
	pa_test_reset()
	_, _ = pa_make_pi_tab(10, 101)
	testing.expect(t, pa_set_stop())
	r5 := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, ui, request_id = 4)
	tok5 := strings.clone(r5.confirm_token, context.temp_allocator)
	testing.expect_value(t, len(state.pending_confirmations), 1)
	testing.expect(t, pa_set_stop(confirm = false))
	pa_captured_req = 0
	r5_c1 := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop", confirm = tok5}, ui, request_id = 5)
	testing.expect(t, !r5_c1.ok, "confirm after confirm flag flipped must not forward")
	testing.expect_value(t, r5_c1.error, "That row changed; nothing was sent.")
	testing.expect_value(t, pa_captured_req, u64(0))
	testing.expect_value(t, len(state.pending_confirmations), 0)
	r5_c2 := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop", confirm = tok5}, ui, request_id = 6)
	testing.expect(t, !r5_c2.ok, "second confirm with same token must fail")
	testing.expect_value(t, pa_captured_req, u64(0))
	// Fresh click now follows new confirm=false declaration and forwards immediately.
	r5_fresh := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, ui, request_id = 7)
	testing.expect(t, r5_fresh.ok && r5_fresh.pending, "fresh click forwards under new declaration")
	testing.expect_value(t, pa_captured_req, u64(7))

	// 6. Action label changed while bar is up: Confirm refuses, bar goes away.
	pa_test_reset()
	_, _ = pa_make_pi_tab(10, 101)
	testing.expect(t, pa_set_stop(text = "worker B (different)"))
	r6b := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, ui, request_id = 90)
	tok6b := strings.clone(r6b.confirm_token, context.temp_allocator)
	testing.expect(t, pa_set_stop(text = "worker B (different)", label = "Kill everything"))
	pa_captured_req = 0
	r6b_c := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop", confirm = tok6b}, ui, request_id = 91)
	testing.expect(t, !r6b_c.ok, "confirm after action label changed must not forward")
	testing.expect_value(t, r6b_c.error, "That row changed; nothing was sent.")
	testing.expect_value(t, pa_captured_req, u64(0))
	testing.expect_value(t, len(state.pending_confirmations), 0)

	// 7. Row removed while bar is up: bar is cleared immediately; late Confirm fails with 0 forwards.
	r7 := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, ui, request_id = 10)
	tok7 := strings.clone(r7.confirm_token, context.temp_allocator)
	testing.expect(t, run_command(Panel_Set{
		tab_id = 101, panel = "subagents", title = "Subagents",
		rows = []Panel_Row{{text = "other", id = "run-2"}},
	}, bridge).ok)
	testing.expect_value(t, len(state.pending_confirmations), 0)
	pa_captured_req = 0
	r7_c := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop", confirm = tok7}, ui, request_id = 11)
	testing.expect(t, !r7_c.ok, "confirm after row removed fails")
	testing.expect_value(t, pa_captured_req, u64(0))
	testing.expect_value(t, len(state.pending_confirmations), 0)
}

@(test)
panel_action_n2_n7_n8_confirm_key_quotes_and_replace :: proc(t: ^testing.T) {
	pa_begin(t)

	ui := Caller{kind = .UI}
	bridge := Caller{kind = .Panel, tab_id = 101}
	s, _ := pa_make_pi_tab(10, 101)
	append(&state.sessions, Session{id = strings.clone(s.pi_session_id), title = strings.clone("Fix build")})
	defer {
		for &si in state.sessions {
			delete(si.id)
			delete(si.title)
		}
		clear(&state.sessions)
	}

	// N7: curly and straight double quotes stripped from action label and row text inside confirm sentence.
	testing.expect(t, run_command(Panel_Set{
		tab_id = 101, panel = "subagents", title = "Subagents",
		rows = []Panel_Row{{
			text    = `● "worker" “1”`,
			id      = "run-q",
			actions = []Panel_Row_Action{{id = "stop", label = `Stop” on “all "sessions"`, confirm = true}},
		}},
	}, bridge).ok)
	rq := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-q", action = "stop"}, ui, request_id = 1)
	testing.expect_value(t, rq.error, "needs_confirmation")
	testing.expect_value(t, strings.count(rq.confirm_summary, "“"), 2)
	testing.expect_value(t, strings.count(rq.confirm_summary, "”"), 2)
	testing.expect(t, !strings.contains(rq.confirm_summary, `"`), "no straight double quotes inside confirm sentence")
	testing.expectf(t, strings.has_prefix(rq.confirm_summary, "Run “Stop on all sessions” on “● worker 1” (Subagents, "),
		"unexpected N7 summary: %s", rq.confirm_summary)
	for len(state.pending_confirmations) > 0 do pending_confirmation_remove(0)

	// N2a: Confirm after an identical refresh forwards ONCE.
	set_row :: proc(bridge: Caller, title, text, label: string, confirm: bool, started_ms: i64 = 1700000000000) {
		_ = run_command(Panel_Set{
			tab_id = 101, panel = "subagents", title = title,
			rows = []Panel_Row{{
				text       = text,
				id         = "run-1",
				started_ms = started_ms,
				actions    = []Panel_Row_Action{{id = "stop", label = label, confirm = confirm}},
			}},
		}, bridge)
	}
	set_row(bridge, "Subagents", "● worker 1s · Read", "Stop", true)
	r1 := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, ui, request_id = 10)
	tok1 := strings.clone(r1.confirm_token, context.temp_allocator)
	set_row(bridge, "Subagents", "● worker 1s · Read", "Stop", true) // identical refresh
	pa_captured_req = 0
	r1_go := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop", confirm = tok1}, ui, request_id = 11)
	testing.expectf(t, r1_go.ok && r1_go.pending && pa_captured_req == 11, "identical refresh forwards once: %s", r1_go.error)

	// N2b: Confirm after row text ticks three times forwards ONCE.
	r2 := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, ui, request_id = 20)
	tok2 := strings.clone(r2.confirm_token, context.temp_allocator)
	set_row(bridge, "Subagents", "● worker 2s · Grep", "Stop", true)
	set_row(bridge, "Subagents", "● worker 3s · Edit", "Stop", true)
	set_row(bridge, "Subagents", "● worker 4s · Bash", "Stop", true)
	pa_captured_req = 0
	r2_go := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop", confirm = tok2}, ui, request_id = 21)
	testing.expectf(t, r2_go.ok && r2_go.pending && pa_captured_req == 21, "ticked row text forwards once: %s", r2_go.error)

	// N2c: Confirm after panel title changes forwards ONCE.
	r3 := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, ui, request_id = 30)
	tok3 := strings.clone(r3.confirm_token, context.temp_allocator)
	set_row(bridge, "Subagents · 3 running", "● worker 5s · Bash", "Stop", true)
	pa_captured_req = 0
	r3_go := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop", confirm = tok3}, ui, request_id = 31)
	testing.expectf(t, r3_go.ok && r3_go.pending && pa_captured_req == 31, "panel title change forwards once: %s", r3_go.error)

	// N2d: Confirm after session rename forwards ONCE.
	r4 := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, ui, request_id = 40)
	tok4 := strings.clone(r4.confirm_token, context.temp_allocator)
	delete(state.sessions[0].title)
	state.sessions[0].title = strings.clone("Renamed session")
	pa_captured_req = 0
	r4_go := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop", confirm = tok4}, ui, request_id = 41)
	testing.expectf(t, r4_go.ok && r4_go.pending && pa_captured_req == 41, "session rename forwards once: %s", r4_go.error)

	// N2e: Flag flipped false -> true must ask (0 forwards); action removed while row stays refuses (0 forwards).
	set_row(bridge, "Subagents", "● worker", "Stop", false)
	set_row(bridge, "Subagents", "● worker", "Stop", true)
	pa_captured_req = 0
	r5 := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, ui, request_id = 50)
	testing.expect_value(t, r5.error, "needs_confirmation")
	testing.expect_value(t, pa_captured_req, u64(0))
	tok5 := strings.clone(r5.confirm_token, context.temp_allocator)
	// Remove action while row stays.
	testing.expect(t, run_command(Panel_Set{
		tab_id = 101, panel = "subagents", title = "Subagents",
		rows = []Panel_Row{{text = "● worker", id = "run-1"}},
	}, bridge).ok)
	r5_go := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop", confirm = tok5}, ui, request_id = 51)
	testing.expect(t, !r5_go.ok && r5_go.error == "That row changed; nothing was sent.", "removed action refused")
	testing.expect_value(t, pa_captured_req, u64(0))
	testing.expect_value(t, len(state.pending_confirmations), 0)

	// N8: Fresh click while an older bar for the same row+action is up replaces it (new sentence, new token).
	set_row(bridge, "Subagents", "● worker 1s", "Stop", true)
	rn1 := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, ui, request_id = 60)
	tok_old := strings.clone(rn1.confirm_token, context.temp_allocator)
	testing.expect_value(t, len(state.pending_confirmations), 1)
	set_row(bridge, "Subagents", "● worker 9s", "Force stop", true)
	rn2 := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, ui, request_id = 61)
	testing.expect_value(t, rn2.error, "needs_confirmation")
	testing.expect_value(t, len(state.pending_confirmations), 1)
	testing.expect(t, rn2.confirm_token != "" && rn2.confirm_token != tok_old, "fresh click issues a new token")
	testing.expectf(t, strings.contains(rn2.confirm_summary, "Force stop") && strings.contains(rn2.confirm_summary, "worker 9s"),
		"fresh click updates confirm sentence: %s", rn2.confirm_summary)
	// Confirming with the new token forwards immediately (no third click needed).
	pa_captured_req = 0
	rn_go := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop", confirm = rn2.confirm_token}, ui, request_id = 62)
	testing.expectf(t, rn_go.ok && rn_go.pending && pa_captured_req == 62, "confirming replaced bar forwards once: %s", rn_go.error)
	// Old token is gone.
	pa_captured_req = 0
	testing.expect(t, !run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop", confirm = tok_old}, ui, request_id = 63).ok)
	testing.expect_value(t, pa_captured_req, u64(0))

	// N8b: Fresh click after confirm flips true -> false clears the stale bar and forwards directly.
	set_row(bridge, "Subagents", "● worker 10s", "Stop", true)
	testing.expect_value(t, run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, ui, request_id = 64).error, "needs_confirmation")
	testing.expect_value(t, len(state.pending_confirmations), 1)
	set_row(bridge, "Subagents", "● worker 11s", "Stop", false)
	pa_captured_req = 0
	rn_direct := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1", action = "stop"}, ui, request_id = 65)
	testing.expectf(t, rn_direct.ok && rn_direct.pending && pa_captured_req == 65, "fresh click after confirm=false forwards directly: %s", rn_direct.error)
	testing.expect_value(t, len(state.pending_confirmations), 0)
}

@(test)
panel_action_n5_home_atlas_focus_and_n3_more_count :: proc(t: ^testing.T) {
	pa_begin(t)

	tmp_dir := fmt.tprintf("/tmp/dh-panel-n5-%d", new_id())
	os.make_directory(tmp_dir)
	defer os.remove_all(tmp_dir)
	log_path, _ := filepath.join({tmp_dir, "home.log"}, context.temp_allocator)
	_ = os.write_entire_file(log_path, transmute([]u8)string("home shell log\n"))

	proj_s, proj_t := pa_make_pi_tab(10, 101, cwd = tmp_dir)
	home_s, home_t := pa_make_pi_tab(20, 201, cwd = tmp_dir)
	home_s.home = true
	// Add a file tab to Home session and record it as opened during Home's panel.action.
	append(&home_s.tabs, Tab{id = 202, kind = Editor_Tab{path = strings.clone(log_path), view = .File}, title = strings.clone("home.log"), status = .Running})
	state.home = home_s.id
	state.current_session = home_s.id
	state.home_open = true // Atlas is current_session while proj_s is backgrounded

	ui := Caller{kind = .UI}
	bh := Caller{kind = .Panel, tab_id = home_t.id}
	bp := Caller{kind = .Panel, tab_id = proj_t.id}
	testing.expect(t, run_command(Panel_Set{tab_id = home_t.id, panel = "shells", rows = []Panel_Row{{text = "sh1", id = "sh1", clickable = true}}}, bh).ok)
	testing.expect(t, run_command(Panel_Set{tab_id = proj_t.id, panel = "shells", rows = []Panel_Row{{text = "sh1", id = "sh1", clickable = true}}}, bp).ok)

	// Home Shells click while Atlas page is open focuses Home's log tab.
	testing.expect(t, run_command(Panel_Action{tab_id = home_t.id, panel = "shells", row = "sh1"}, ui, request_id = 800).pending)
	panel_action_record_show_file(home_t.id, home_s.id, 202)
	run_command(Bridge_Done{request_id = 800, ok = true, focus_tab_id = 202}, Caller{kind = .Internal})
	testing.expect_value(t, home_s.active_tab, u64(202))

	// A late reply from the backgrounded project session while Atlas page is open does NOT switch proj_s's tab.
	testing.expect(t, run_command(Panel_Action{tab_id = proj_t.id, panel = "shells", row = "sh1"}, ui, request_id = 801).pending)
	r_sf := run_command(Show_File{path = log_path}, bp)
	testing.expect(t, r_sf.ok && r_sf.created_id != 0)
	run_command(Bridge_Done{request_id = 801, ok = true, focus_tab_id = r_sf.created_id}, Caller{kind = .Internal})
	testing.expect_value(t, proj_s.active_tab, proj_t.id)

	// N3 (core): Panel_Set receiving 200 rows + trailing "+50 more" preserves "+50 more" (not "+1 more").
	rows := make([]Panel_Row, PANEL_ROWS_MAX + 1, context.temp_allocator)
	for i in 0 ..< PANEL_ROWS_MAX {
		rows[i] = Panel_Row{text = fmt.tprintf("row-%d", i)}
	}
	rows[PANEL_ROWS_MAX] = Panel_Row{text = "+50 more", tone = .Muted}
	testing.expect(t, run_command(Panel_Set{tab_id = proj_t.id, panel = "shells", rows = rows}, bp).ok)
	got := proj_t.panels[0].rows[:]
	testing.expect_value(t, len(got), PANEL_ROWS_MAX + 1)
	testing.expect_value(t, got[len(got) - 1].text, "+50 more")
}

@(test)
panel_set_consecutive_entries_duplicates_and_float_timestamps :: proc(t: ^testing.T) {
	pa_test_reset()
	defer pa_test_reset()
	_, tab := pa_make_pi_tab(10, 101)
	bridge := Caller{kind = .Panel, tab_id = 101}

	// Consecutive continuation rows share an entry id; continuation with card/actions degrades;
	// non-adjacent duplicate degrades; three distinct entries keep their ids.
	r := run_command(Panel_Set{
		tab_id = 101,
		panel  = "shells",
		rows   = []Panel_Row{
			{text = "sh1 5s", id = "sh1", clickable = true},
			{text = "  npm test", id = "sh1"}, // plain continuation inherits head's clickable
			{text = "sh2 3s", id = "sh2", clickable = true},
			{text = "  bad cont", id = "sh2", subtitle = "card-not-allowed"}, // degrades
			{text = "sh3 1s", id = "sh3", clickable = false},
			{text = "sh1 again", id = "sh1", clickable = true}, // non-adjacent duplicate degrades
		},
	}, bridge)
	testing.expect(t, r.ok, "panel.set ok")
	rows := tab.panels[0].rows[:]
	testing.expect_value(t, rows[0].id, "sh1")
	testing.expect(t, rows[0].clickable, "head sh1 clickable")
	testing.expect_value(t, rows[1].id, "sh1")
	testing.expect(t, rows[1].clickable, "plain continuation inherits clickable")
	testing.expect_value(t, rows[2].id, "sh2")
	testing.expect_value(t, rows[3].id, "")
	testing.expect_value(t, rows[3].subtitle, "")
	testing.expect_value(t, rows[4].id, "sh3")
	testing.expect_value(t, rows[5].id, "")
	testing.expect(t, !rows[5].clickable, "non-adjacent duplicate degraded")

	// Whole-number floats accepted for started_ms/ended_ms; fractional floats degrade only that row.
	raw_ts := `{"type":"panel.set","panel":"times","rows":[` +
		`{"text":"whole","id":"t1","started_ms":1700000000000.0,"ended_ms":1700000005000.0},` +
		`{"text":"frac","id":"t2","started_ms":1700000000000.5}` +
	`]}`
	cmd, err := parse_command(raw_ts, context.temp_allocator)
	testing.expectf(t, err == "", "parse float timestamps: %s", err)
	ps := cmd.(Panel_Set)
	ps.tab_id = 101
	testing.expect(t, run_command(ps, bridge).ok)
	trows := tab.panels[1].rows[:]
	testing.expect_value(t, trows[0].id, "t1")
	testing.expect_value(t, trows[0].started_ms, i64(1700000000000))
	testing.expect_value(t, trows[0].ended_ms, i64(1700000005000))
	testing.expect_value(t, trows[1].id, "")
	testing.expect_value(t, trows[1].started_ms, i64(0))
}

@(test)
panel_action_inflight_cap_and_late_reply_no_yank :: proc(t: ^testing.T) {
	pa_begin(t)

	tmp_dir := fmt.tprintf("/tmp/dh-panel-late-%d", new_id())
	os.make_directory(tmp_dir)
	defer os.remove_all(tmp_dir)
	log_path, _ := filepath.join({tmp_dir, "out.log"}, context.temp_allocator)
	_ = os.write_entire_file(log_path, transmute([]u8)string("log\n"))

	s1, t1 := pa_make_pi_tab(10, 101, cwd = tmp_dir)
	s2, t2 := pa_make_pi_tab(20, 201, cwd = tmp_dir)
	state.current_session = s1.id
	ui := Caller{kind = .UI}
	b1 := Caller{kind = .Panel, tab_id = t1.id}
	b2 := Caller{kind = .Panel, tab_id = t2.id}

	testing.expect(t, run_command(Panel_Set{tab_id = t1.id, panel = "shells", rows = []Panel_Row{{text = "sh1", id = "sh1", clickable = true}}}, b1).ok)
	testing.expect(t, run_command(Panel_Set{tab_id = t2.id, panel = "shells", rows = []Panel_Row{{text = "sh1", id = "sh1", clickable = true}}}, b2).ok)

	// a tab the request's show_file did not open is never focused
	append(&s1.tabs, Tab{id = 102, kind = Editor_Tab{path = strings.clone("/tmp/other.txt")}, title = strings.clone("other.txt"), status = .Running})
	testing.expect(t, run_command(Panel_Action{tab_id = t1.id, panel = "shells", row = "sh1"}, ui, request_id = 499).pending)
	run_command(Bridge_Done{request_id = 499, ok = true, focus_tab_id = 102}, Caller{kind = .Internal})
	testing.expect_value(t, s1.active_tab, t1.id)
	// show_file during the request opens a tab the reply may focus, re-showing the open tab counts
	// too, and a later request without show_file cannot reuse it
	testing.expect(t, run_command(Panel_Action{tab_id = t1.id, panel = "shells", row = "sh1"}, ui, request_id = 497).pending)
	r_open := run_command(Show_File{path = log_path}, b1)
	testing.expectf(t, r_open.ok && r_open.created_id != 0, "show_file opened log: %s", r_open.error)
	testing.expect_value(t, s1.active_tab, t1.id)
	run_command(Bridge_Done{request_id = 497, ok = true, focus_tab_id = r_open.created_id}, Caller{kind = .Internal})
	testing.expect_value(t, s1.active_tab, r_open.created_id)
	s1.active_tab = t1.id
	testing.expect(t, run_command(Panel_Action{tab_id = t1.id, panel = "shells", row = "sh1"}, ui, request_id = 498).pending)
	testing.expect_value(t, run_command(Show_File{path = log_path}, b1).created_id, r_open.created_id)
	run_command(Bridge_Done{request_id = 498, ok = true, focus_tab_id = r_open.created_id}, Caller{kind = .Internal})
	testing.expect_value(t, s1.active_tab, r_open.created_id)
	s1.active_tab = t1.id
	testing.expect(t, run_command(Panel_Action{tab_id = t1.id, panel = "shells", row = "sh1"}, ui, request_id = 496).pending)
	run_command(Bridge_Done{request_id = 496, ok = true, focus_tab_id = r_open.created_id}, Caller{kind = .Internal})
	testing.expect_value(t, s1.active_tab, t1.id)
	// Late reply after user switched to s2 must NOT yank user back to s1 or change s1's active tab.
	testing.expect(t, run_command(Panel_Action{tab_id = t1.id, panel = "shells", row = "sh1"}, ui, request_id = 500).pending)
	r_sf := run_command(Show_File{path = log_path}, b1)
	testing.expect(t, r_sf.ok && r_sf.created_id != 0)
	state.current_session = s2.id
	run_command(Bridge_Done{request_id = 500, ok = true, focus_tab_id = r_sf.created_id}, Caller{kind = .Internal})
	testing.expect_value(t, state.current_session, s2.id)
	testing.expect_value(t, s1.active_tab, t1.id)

	// Per-tab cap of 32 in-flight actions: 33rd refused, another tab still allowed, completing one frees a slot.
	for i in 0 ..< 32 {
		res := run_command(Panel_Action{tab_id = t1.id, panel = "shells", row = "sh1"}, ui, request_id = u64(1000 + i))
		testing.expectf(t, res.ok && res.pending, "in-flight %d should succeed: %s", i, res.error)
	}
	r_over := run_command(Panel_Action{tab_id = t1.id, panel = "shells", row = "sh1"}, ui, request_id = 1099)
	testing.expect(t, !r_over.ok, "33rd in-flight action on same tab refused")
	// Another tab is independent.
	r_other := run_command(Panel_Action{tab_id = t2.id, panel = "shells", row = "sh1"}, ui, request_id = 2000)
	testing.expect(t, r_other.ok && r_other.pending, "other tab unaffected by t1 cap")
	// Completing one on t1 frees a slot.
	run_command(Bridge_Done{request_id = 1000, ok = true}, Caller{kind = .Internal})
	r_again := run_command(Panel_Action{tab_id = t1.id, panel = "shells", row = "sh1"}, ui, request_id = 1100)
	testing.expect(t, r_again.ok && r_again.pending, "slot freed after Bridge_Done")
}

@(test)
panel_wire_old_and_new_compatibility :: proc(t: ^testing.T) {
	// Old pi sending plain rows: write_rows omits all structured fields.
	plain_cmd := Panel_Set{
		tab_id = 5,
		panel  = "todos",
		title  = "Todos",
		rows   = []Panel_Row{{text = "Todos 1/2", head = true}, {text = "○ step", tone = .Dim}},
	}
	wire := command_wire_json(plain_cmd)
	testing.expect(t, !strings.contains(wire, `"id":`) && !strings.contains(wire, `"subtitle":`) && !strings.contains(wire, `"chips":`) && !strings.contains(wire, `"clickable":`), "plain rows omit structured keys")

	// New pi sending structured rows: an older window reading only {text, tone, head} sees valid text.
	rich_cmd := Panel_Set{
		tab_id = 5,
		panel  = "subagents",
		title  = "Subagents",
		rows   = []Panel_Row{{
			text       = "● worker 1m",
			tone       = .Accent,
			id         = "run-9",
			subtitle   = "Fix build",
			badge      = "Running",
			chips      = []Panel_Chip{{label = "sonnet", tone = .Muted}},
			started_ms = 1700000000000,
			clickable  = true,
		}},
	}
	rich_wire := command_wire_json(rich_cmd)
	val, jerr := jg.parse_string(rich_wire, .JSON, true, context.temp_allocator)
	testing.expect(t, jerr == nil, "rich wire is valid JSON")
	rows_arr := val.(json.Object)["rows"].(json.Array)
	row0 := rows_arr[0].(json.Object)
	testing.expect_value(t, row0["text"].(json.String), "● worker 1m")
	testing.expect_value(t, row0["tone"].(json.String), "accent")
}

@(test)
panel_subagent_card_title_and_confirm_lifecycle :: proc(t: ^testing.T) {
	pa_begin(t)

	ui := Caller{kind = .UI}
	bridge := Caller{kind = .Panel, tab_id = 101}
	_, tab := pa_make_pi_tab(10, 101)

	// 1. Structured card with separate `title`, `copy_id` (real run id), and `text` (plain fallback) parses and sanitizes cleanly.
	raw := `{"type":"panel.set","panel":"subagents","title":"Subagents","rows":[` +
		`{"text":"Subagents · 1 running","head":true},` +
		`{"text":"● deckhand.worker 12s · bash","tone":"accent","id":"run-1:task-1","copy_id":"run-1\u202e","title":"deckhand.worker\u202e","subtitle":"Implement cards","badge":"Running","chips":[{"label":"sonnet","tone":"muted"}],"started_ms":1700000000000,"clickable":true,"actions":[{"id":"interrupt","label":"Interrupt","tone":"warning","confirm":true}]}` +
	`]}`
	cmd, err := parse_command(raw, context.temp_allocator)
	testing.expectf(t, err == "", "parse subagent card with title: %s", err)
	ps := cmd.(Panel_Set)
	ps.tab_id = 101
	testing.expect(t, run_command(ps, bridge).ok)
	card := tab.panels[0].rows[1]
	testing.expect_value(t, card.title, "deckhand.worker")
	testing.expect_value(t, card.copy_id, "run-1")
	testing.expect_value(t, card.text, "● deckhand.worker 12s · bash")

	// Confirm bar uses clean `title` (agent name) instead of the noisy plain fallback text.
	r_ask := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1:task-1", action = "interrupt"}, ui, request_id = 1)
	testing.expect_value(t, r_ask.error, "needs_confirmation")
	testing.expectf(t, strings.has_prefix(r_ask.confirm_summary, "Run “Interrupt” on “deckhand.worker” (Subagents, "),
		"confirm bar should name card title: %s", r_ask.confirm_summary)
	tok1 := strings.clone(r_ask.confirm_token, context.temp_allocator)

	// Card's elapsed text, current tool chip, and badge change while the confirm bar is up: Confirm still forwards ONCE.
	testing.expect(t, run_command(Panel_Set{
		tab_id = 101, panel = "subagents", title = "Subagents",
		rows = []Panel_Row{
			{text = "Subagents · 1 running", head = true},
			{
				text = "! deckhand.worker 25s waiting", tone = .Warning, id = "run-1:task-1", copy_id = "run-1", title = "deckhand.worker",
				subtitle = "Implement cards", badge = "Waiting on supervisor",
				chips = []Panel_Chip{{label = "sonnet", tone = .Muted}, {label = "42k/200k", tone = .Dim}},
				started_ms = 1700000000000, clickable = true,
				actions = []Panel_Row_Action{{id = "interrupt", label = "Interrupt", tone = .Warning, confirm = true}},
			},
		},
	}, bridge).ok)
	pa_captured_req = 0
	r_go := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1:task-1", action = "interrupt", confirm = tok1}, ui, request_id = 2)
	testing.expectf(t, r_go.ok && r_go.pending && pa_captured_req == 2, "confirm forwards once despite live card updates: %s", r_go.error)

	// Run ends while the confirm bar is up (action disappears): Confirm sends NOTHING and clears bar.
	r_ask2 := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1:task-1", action = "interrupt"}, ui, request_id = 3)
	testing.expect_value(t, r_ask2.error, "needs_confirmation")
	tok2 := strings.clone(r_ask2.confirm_token, context.temp_allocator)
	testing.expect(t, run_command(Panel_Set{
		tab_id = 101, panel = "subagents", title = "Subagents",
		rows = []Panel_Row{
			{text = "Subagents", head = true},
			{
				text = "✓ deckhand.worker 30s", tone = .Success, id = "run-1:task-1", copy_id = "run-1", title = "deckhand.worker",
				subtitle = "Implement cards", badge = "Done",
				started_ms = 1700000000000, ended_ms = 1700000030000, clickable = true,
			},
		},
	}, bridge).ok)
	pa_captured_req = 0
	r_ended := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-1:task-1", action = "interrupt", confirm = tok2}, ui, request_id = 4)
	testing.expect(t, !r_ended.ok && r_ended.error == "That row changed; nothing was sent.", "ended run refuses confirm")
	testing.expect_value(t, pa_captured_req, u64(0))
	testing.expect_value(t, len(state.pending_confirmations), 0)
}

@(test)
panel_v2_fields_prompt_text_and_claude_transcript :: proc(t: ^testing.T) {
	pa_begin(t)

	ui := Caller{kind = .UI}
	bridge := Caller{kind = .Panel, tab_id = 101}
	_, tab := pa_make_pi_tab(10, 101)

	// 1. Parse & sanitize new additive Panel_Row fields + Panel_Row_Action.prompt.
	raw := `{"type":"panel.set","panel":"subagents","title":"Subagents","rows":[` +
		`{"text":"Subagents · 1 running","head":true},` +
		`{"text":"● worker","tone":"accent","id":"run-v2","title":"worker","badge":"Running","progress":0.82,"progress_tone":"warning","cost_text":"$0.14\u202e","indent":1,"collapsed":true,"group_id":"wf-1","worktree_cwd":"/tmp/wt-1","clickable":true,"actions":[{"id":"steer","label":"Steer…","tone":"accent","prompt":"Steer subagent\nnow…"}]},` +
		`{"text":"bad-indent","id":"bad-1","indent":99,"progress":0.5},` +
		`{"text":"bad-progress","id":"bad-2","progress":1.5}` +
	`]}`
	cmd, err := parse_command(raw, context.temp_allocator)
	testing.expectf(t, err == "", "parse v2 panel.set: %s", err)
	ps := cmd.(Panel_Set)
	ps.tab_id = 101
	testing.expect(t, run_command(ps, bridge).ok)
	r1 := tab.panels[0].rows[1]
	testing.expect_value(t, r1.cost_text, "$0.14")
	testing.expect(t, r1.progress > 0.81 && r1.progress < 0.83, "progress preserved")
	testing.expect_value(t, r1.progress_tone, Panel_Tone.Warning)
	testing.expect_value(t, r1.indent, 1)
	testing.expect_value(t, r1.collapsed, true)
	testing.expect_value(t, r1.group_id, "wf-1")
	testing.expect_value(t, r1.worktree_cwd, "/tmp/wt-1")
	testing.expect(t, len(r1.actions) == 1 && r1.actions[0].prompt == "Steer subagent now…", "action prompt sanitized")
	// Out-of-range indent / progress degrade gracefully to plain text rows.
	testing.expect_value(t, tab.panels[0].rows[2].id, "")
	testing.expect_value(t, tab.panels[0].rows[3].id, "")

	// 2. Prompted action requires non-empty text and forwards text in bridge payload.
	r_empty := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-v2", action = "steer", text = "   "}, ui, request_id = 10)
	testing.expect(t, !r_empty.ok, "empty text refused for prompted action")
	pa_captured_req = 0
	r_ok := run_command(Panel_Action{tab_id = 101, panel = "subagents", row = "run-v2", action = "steer", text = "Focus on tests"}, ui, request_id = 11)
	testing.expectf(t, r_ok.ok && r_ok.pending && pa_captured_req == 11, "prompted action forwarded: %s", r_ok.error)
	testing.expect(t, strings.contains(pa_captured_body, `"text":"Focus on tests"`), pa_captured_body)

	// 3. Claude / standalone Agy subagent card click opens validated transcript excerpt in a tab and rejects unsafe paths.
	tmp_dir := tk_dir(t, "dh-claude-sub")
	jsonl_path := fmt.tprintf("%s/agent-1.jsonl", tmp_dir)
	_ = os.write_entire_file(jsonl_path, transmute([]u8)string(`{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"Found the bug in ui_panel.odin"}]}}` + "\n"))

	cs := Open_Session{
		id            = 20,
		agent         = .Claude,
		pi_session_id = strings.clone("claude-sess"),
		cwd           = strings.clone(tmp_dir),
		active_tab    = 201,
	}
	append(&cs.tabs, Tab{
		id     = 201,
		kind   = Claude_Tab{harness = .Agy},
		title  = strings.clone("agy"),
		status = .Running,
	})
	append(&state.open_sessions, cs)
	state.current_session = 20

	claude_caller := Caller{kind = .Panel, tab_id = 201, claude = true}
	testing.expect(t, run_command(Claude_Subagent{
		tab_id          = 201,
		event           = "start",
		agent_id        = "ag-1",
		agent_type      = "Researcher",
		description     = "Check layout",
		model           = "pro",
		transcript_path = jsonl_path,
	}, claude_caller).ok)
	testing.expect(t, run_command(Claude_Subagent{
		tab_id          = 201,
		event           = "start",
		agent_id        = "ag-bad",
		agent_type      = "Evil",
		transcript_path = "/etc/passwd",
	}, claude_caller).ok)

	r_open := run_command(Panel_Action{tab_id = 201, panel = "subagents", row = "ag-1", action = "default"}, ui)
	testing.expectf(t, r_open.ok && r_open.created_id != 0, "subagent transcript opened in tab: %s", r_open.error)
	r_bad := run_command(Panel_Action{tab_id = 201, panel = "subagents", row = "ag-bad", action = "default"}, ui)
	testing.expect(t, !r_bad.ok, "disallowed transcript path outside allowed roots refused")
}

@(test)
panel_subagent_transcript_refuses_agy_and_redacts_secrets :: proc(t: ^testing.T) {
	pa_test_reset()
	defer pa_test_reset()

	base := fmt.tprintf("/tmp/dh-sub-sec-%d", time.now()._nsec)
	_ = os.make_directory_all(base)
	defer os.remove_all(base)

	fake_home := fmt.tprintf("%s/home", base)
	fake_data := fmt.tprintf("%s/data", base)
	fake_tmp := fmt.tprintf("%s/tmp", base)
	fake_cwd := fmt.tprintf("%s/work", base)
	claude_proj := fmt.tprintf("%s/.claude/projects/proj1", fake_home)
	agy_prof := fmt.tprintf("%s/antigravity/profiles/default", fake_data)
	gemini_dir := fmt.tprintf("%s/.gemini", fake_home)
	for d in ([]string{fake_home, fake_data, fake_tmp, fake_cwd, claude_proj, agy_prof, gemini_dir}) {
		_ = os.make_directory_all(d)
	}

	tk_env_keep(t, "HOME", "DECKHAND_DATA_DIR", "TMPDIR", "CLAUDE_CONFIG_DIR")
	os.set_env("HOME", fake_home)
	os.set_env("DECKHAND_DATA_DIR", fake_data)
	os.set_env("TMPDIR", fake_tmp)
	os.unset_env("CLAUDE_CONFIG_DIR")

	excerpt_dir := fmt.tprintf("%s/deckhand-subagents-%d", fake_tmp, u64(posix.getuid()))

	cs := Open_Session{
		id            = 30,
		agent         = .Claude,
		pi_session_id = strings.clone("sec-sess"),
		cwd           = strings.clone(fake_cwd),
		active_tab    = 301,
	}
	append(&cs.tabs, Tab{id = 301, kind = Claude_Tab{harness = .Claude}, title = strings.clone("claude"), status = .Running})
	append(&state.open_sessions, cs)
	state.current_session = 30

	ui := Caller{kind = .UI}
	claude_caller := Caller{kind = .Panel, tab_id = 301, claude = true}

	// 1. Files under agy_profiles_root() and ~/.gemini/ (.txt, .md, .jsonl) MUST be refused and never create temp files.
	agy_files := [?]struct {
		id:   string,
		path: string,
	}{
		{"agy-txt", fmt.tprintf("%s/notes.txt", agy_prof)},
		{"agy-md", fmt.tprintf("%s/log.md", agy_prof)},
		{"agy-jsonl", fmt.tprintf("%s/trace.jsonl", agy_prof)},
		{"gem-txt", fmt.tprintf("%s/notes.txt", gemini_dir)},
		{"gem-md", fmt.tprintf("%s/log.md", gemini_dir)},
		{"gem-jsonl", fmt.tprintf("%s/trace.jsonl", gemini_dir)},
	}
	for af in agy_files {
		_ = os.write_entire_file(af.path, transmute([]u8)string("TOP_SECRET_CREDENTIAL_DATA\n"))
		testing.expect(t, run_command(Claude_Subagent{
			tab_id          = 301,
			event           = "start",
			agent_id        = af.id,
			agent_type      = "Worker",
			transcript_path = af.path,
		}, claude_caller).ok)
		r := run_command(Panel_Action{tab_id = 301, panel = "subagents", row = af.id, action = "default"}, ui)
		testing.expectf(t, !r.ok, "credential path %s must be refused", af.path)
	}
	_, dir_err := os.stat(excerpt_dir, context.temp_allocator)
	testing.expect(t, dir_err != nil, "refused agy/gemini transcripts must not create excerpt dir or temp files")

	// 2. Non-credential .md under sess_cwd opens directly via show_file (never copied into excerpt dir).
	direct_md := fmt.tprintf("%s/subagent-out.md", fake_cwd)
	_ = os.write_entire_file(direct_md, transmute([]u8)string("# Direct output\n"))
	testing.expect(t, run_command(Claude_Subagent{
		tab_id          = 301,
		event           = "start",
		agent_id        = "direct-1",
		agent_type      = "Worker",
		transcript_path = direct_md,
	}, claude_caller).ok)
	r_dir := run_command(Panel_Action{tab_id = 301, panel = "subagents", row = "direct-1", action = "default"}, ui)
	testing.expectf(t, r_dir.ok && r_dir.created_id != 0, "non-credential .md in sess_cwd opens directly: %s", r_dir.error)
	_, dir_err2 := os.stat(excerpt_dir, context.temp_allocator)
	testing.expect(t, dir_err2 != nil, "direct .md must not be copied into excerpt temp dir")

	// 3. Claude .jsonl transcript under ~/.claude/projects/ generates a redacted excerpt, and claude_work_reset removes it.
	// Pre-seed a stale (>24h) excerpt file in excerpt_dir to verify stale sweep too.
	_ = os.make_directory_all(excerpt_dir)
	stale_ex := fmt.tprintf("%s/subagent-999-stale.md", excerpt_dir)
	_ = os.write_entire_file(stale_ex, transmute([]u8)string("stale\n"))
	old_sec := time.to_unix_nanoseconds(time.now()) / 1_000_000_000 - 48 * 3600
	times := [2]posix.timespec{{tv_sec = posix.time_t(old_sec)}, {tv_sec = posix.time_t(old_sec)}}
	_ = posix.utimensat(posix.AT_FDCWD, strings.clone_to_cstring(stale_ex, context.temp_allocator), &times, {.SYMLINK_NOFOLLOW})

	secret_ant := "sk-ant-api03-ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890"
	secret_gh := "ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890"
	claude_jsonl := fmt.tprintf("%s/sub-1.jsonl", claude_proj)
	jsonl_body := fmt.tprintf(
		`{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"Using keys %s and %s"}}]}}}}` + "\n",
		secret_ant, secret_gh,
	)
	_ = os.write_entire_file(claude_jsonl, transmute([]u8)jsonl_body)
	testing.expect(t, run_command(Claude_Subagent{
		tab_id          = 301,
		event           = "start",
		agent_id        = "cl-1",
		agent_type      = "Worker",
		description     = fmt.tprintf("Rotate %s", secret_gh),
		transcript_path = claude_jsonl,
	}, claude_caller).ok)
	r_cl := run_command(Panel_Action{tab_id = 301, panel = "subagents", row = "cl-1", action = "default"}, ui)
	testing.expectf(t, r_cl.ok && r_cl.created_id != 0, "Claude .jsonl opens redacted excerpt: %s", r_cl.error)

	ex_path := fmt.tprintf("%s/subagent-301-cl-1.md", excerpt_dir)
	ex_bytes, ex_err := os.read_entire_file(ex_path, context.temp_allocator)
	testing.expect(t, ex_err == nil, "excerpt file written")
	ex_text := string(ex_bytes)
	testing.expect(t, !strings.contains(ex_text, secret_ant), "Anthropic key redacted in excerpt")
	testing.expect(t, !strings.contains(ex_text, secret_gh), "GitHub token redacted in excerpt body and header")
	testing.expect(t, strings.contains(ex_text, "Using keys"), "non-secret text preserved")

	testing.expect(t, strings.contains(ex_text, "- **Transcript:** `sub-1.jsonl`\n") && !strings.contains(ex_text, fs_real(claude_proj)), "native header names only the transcript file")
	web := Caller{kind = .UI, web = true}
	for id, i in ([]string{"direct-1", "cl-1"}) {
		r := run_command(Panel_Action{tab_id = 301, panel = "subagents", row = id, action = "open"}, web)
		testing.expect(t, r.ok && r.created_id == (i == 0 ? r_dir.created_id : r_cl.created_id) && r.data == "", "web opens the same tab by id, without show_file's path")
	}
	web_bytes, web_err := os.read_entire_file(ex_path, context.temp_allocator)
	testing.expect(t, web_err == nil && string(web_bytes) == ex_text, "Mac then web: shared excerpt is unchanged")
	reopened := run_command(Panel_Action{tab_id = 301, panel = "subagents", row = "cl-1", action = "open"}, ui)
	testing.expect(t, reopened.ok && reopened.created_id == r_cl.created_id, "the Mac reopens the same tab")
	defer delete(reopened.data)
	mac_bytes, mac_err := os.read_entire_file(ex_path, context.temp_allocator)
	testing.expect(t, mac_err == nil && string(mac_bytes) == string(web_bytes), "web then Mac: shared excerpt is unchanged")

	// Stale excerpt (>24h) was swept on excerpt creation.
	_, stale_err := os.stat(stale_ex, context.temp_allocator)
	testing.expect(t, stale_err != nil, "stale >24h excerpt swept")

	// claude_work_reset (restart / /clear) preserves the open excerpt; tab_free_kind (tab close) deletes it
	// while preserving another tab's fresh excerpt.
	other_ex := fmt.tprintf("%s/subagent-302-keep.md", excerpt_dir)
	_ = os.write_entire_file(other_ex, transmute([]u8)string("keep\n"))
	claude_work_reset(301)
	_, ex_after_reset_err := os.stat(ex_path, context.temp_allocator)
	testing.expect(t, ex_after_reset_err == nil, "claude_work_reset preserves open excerpt file")
	tab_free_kind(&state.open_sessions[0].tabs[0])
	_, ex_after_err := os.stat(ex_path, context.temp_allocator)
	testing.expect(t, ex_after_err != nil, "tab_free_kind deletes tab's excerpt file on close")
	_, other_after_err := os.stat(other_ex, context.temp_allocator)
	testing.expect(t, other_after_err == nil, "tab_free_kind preserves other tab's excerpt file")
}

@(test)
panel_subagent_bare_stop_no_ghost_or_eviction :: proc(t: ^testing.T) {
	pa_test_reset()
	defer pa_test_reset()

	cs := Open_Session{
		id            = 31,
		agent         = .Claude,
		pi_session_id = strings.clone("ghost-sess"),
		cwd           = strings.clone("/tmp"),
		active_tab    = 311,
	}
	append(&cs.tabs, Tab{id = 311, kind = Claude_Tab{harness = .Agy}, title = strings.clone("agy"), status = .Running})
	append(&state.open_sessions, cs)
	state.current_session = 31

	caller := Caller{kind = .Panel, tab_id = 311, claude = true}
	// Bare stop on an empty tab creates no ghost card.
	r0 := run_command(Claude_Subagent{tab_id = 311, event = "stop", agent_id = "unknown-1"}, caller)
	testing.expect(t, r0.ok, "unknown bare stop succeeds silently")
	testing.expect_value(t, len(state.open_sessions[0].tabs[0].panels), 0)

	// Fill up to CLAUDE_AGENTS_MAX (16) agents.
	for i in 0 ..< CLAUDE_AGENTS_MAX {
		testing.expect(t, run_command(Claude_Subagent{
			tab_id     = 311,
			event      = "start",
			agent_id   = fmt.tprintf("ag-%d", i),
			agent_type = "Worker",
		}, caller).ok)
	}
	// Unknown bare stop (like manage_subagents kill for an untracked id) must NOT evict ag-0 or add a ghost.
	r1 := run_command(Claude_Subagent{tab_id = 311, event = "stop", agent_id = "unknown-2"}, caller)
	testing.expect(t, r1.ok, "unknown bare stop at cap succeeds silently")
	rows := state.open_sessions[0].tabs[0].panels[0].rows
	testing.expect_value(t, len(rows), 1 + CLAUDE_AGENTS_MAX)
	testing.expect_value(t, rows[1].id, "ag-0")
	for row in rows[1:] {
		testing.expectf(t, row.id != "unknown-2", "unknown bare stop must not create ghost row")
	}

	// Out-of-order Claude SubagentStop carrying agent_type still records the finished agent.
	r2 := run_command(Claude_Subagent{tab_id = 311, event = "stop", agent_id = "ooo-1", agent_type = "Explore"}, caller)
	testing.expect(t, r2.ok, "out-of-order stop with metadata accepted")
	rows2 := state.open_sessions[0].tabs[0].panels[0].rows
	testing.expect_value(t, rows2[len(rows2) - 1].id, "ooo-1")
	testing.expect_value(t, rows2[len(rows2) - 1].badge, "Done")
}

@(test)
panel_changes_open_worktree_containment :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	pa_test_reset()
	defer pa_test_reset()

	base := fmt.tprintf("/tmp/dh-panel-wt-%d", time.now()._nsec)
	repo := fmt.tprintf("%s/repo", base)
	wt := fmt.tprintf("%s/wt-child", base)
	other := fmt.tprintf("%s/unrelated", base)
	_ = os.make_directory_all(repo)
	_ = os.make_directory_all(other)
	defer os.remove_all(base)

	_, ok_init := git_run(repo, "init", "-q")
	testing.expect(t, ok_init, "git init")
	_ = os.write_entire_file(fmt.tprintf("%s/README.md", repo), transmute([]u8)string("hi\n"))
	_, _ = git_run(repo, "add", "README.md")
	_, ok_commit := git_run(repo, "-c", "user.email=test@example.com", "-c", "user.name=Test", "-c", "commit.gpgsign=false", "commit", "-q", "-m", "init")
	testing.expect(t, ok_commit, "git commit")
	_, ok_wt := git_run(repo, "worktree", "add", "-q", "-b", "wt-branch", wt)
	testing.expect(t, ok_wt, "git worktree add")
	defer { _, _ = git_run(repo, "worktree", "remove", "--force", wt) }

	// Also make `other` a real git repo outside `repo` so failure is due to containment, not "not a git repo".
	_, _ = git_run(other, "init", "-q")

	s, tab := pa_make_pi_tab(40, 401, cwd = repo)
	s2, _ := pa_make_pi_tab(41, 402, cwd = other)
	state.current_session = s.id

	panel_caller := Caller{kind = .Panel, tab_id = tab.id}
	web_caller := Caller{kind = .UI, web = true}
	ctrl_caller := Caller{kind = .Control}

	// 1. .Panel caller is allowed to open a verified sibling worktree of its own session repo.
	r_wt := run_command(Changes_Open{session = s.id, path = wt}, panel_caller)
	testing.expectf(t, r_wt.ok && r_wt.created_id != 0, ".Panel caller allowed sibling worktree: %s", r_wt.error)

	// 2. .Panel caller cannot target another session.
	r_cross := run_command(Changes_Open{session = s2.id, path = other}, panel_caller)
	testing.expect(t, !r_cross.ok, ".Panel caller refused cross-session changes_open")

	// 3. .Panel caller is refused an unrelated repo/directory outside the session repo.
	r_other := run_command(Changes_Open{session = s.id, path = other}, panel_caller)
	testing.expect(t, !r_other.ok, ".Panel caller refused unrelated directory")

	// 4. Non-.Panel callers (.UI web and .Control) do NOT get the sibling worktree exception.
	r_web := run_command(Changes_Open{session = s.id, path = wt}, web_caller)
	testing.expect(t, !r_web.ok, "web UI caller refused sibling worktree exception")
	r_ctrl := run_command(Changes_Open{session = s.id, path = wt}, ctrl_caller)
	testing.expect(t, !r_ctrl.ok, "Control caller refused sibling worktree exception")
}

// Requirement (docs/PROTOCOL.md §5, a row's details): a row's task, output, cwd, exit code,
// skills, tokens, context and thinking are kept as sent within their bounds (a task's first
// PANEL_TASK_MAX bytes, an output's last PANEL_OUTPUT_LINES lines and PANEL_OUTPUT_MAX bytes,
// line breaks kept, controls out); a row with one out of range degrades to plain text, as any
// other bad field does; writing the rows and setting them again changes nothing.
@(test)
panel_row_details_bounds_and_round_trip :: proc(t: ^testing.T) {
	pa_begin(t)
	bridge := Caller{kind = .Panel, tab_id = 101}
	_, tab := pa_make_pi_tab(10, 101)
	b := strings.builder_make(context.temp_allocator)
	for i in 1 ..= 60 do fmt.sbprintf(&b, "line %d\x1b[31m\n", i)
	output := strings.to_string(b)
	task := strings.concatenate({"First line\n\nSecond paragraph\t", strings.repeat("long words ", 500, context.temp_allocator)}, context.temp_allocator)
	set :: proc(t: ^testing.T, rows: string, bridge: Caller) {
		cmd, err := parse_command(strings.concatenate({`{"type":"panel.set","panel":"subagents","title":"Subagents","rows":`, rows, `}`}, context.temp_allocator), context.temp_allocator)
		testing.expectf(t, err == "", "parse: %s", err)
		ps := cmd.(Panel_Set)
		ps.tab_id = 101
		testing.expect(t, run_command(ps, bridge).ok)
	}
	q :: proc(s: string) -> string {
		b := strings.builder_make(context.temp_allocator)
		json_quote(&b, s)
		return strings.to_string(b)
	}
	set(t, fmt.tprintf(`[{{"text":"w","id":"w1","task":%s,"output":%s,"cwd":"/repo","exit_code":-2,"skills":["tdd","deckhand"],"tokens_in":120000,"tokens_out":9000,"tokens_cache":305000,"context_tokens":84000,"context_limit":200000,"thinking":"high"}},`+
		`{{"text":"plain","id":"p1"}},{{"text":"rel","id":"bad1","cwd":"repo"}},{{"text":"neg","id":"bad2","tokens_in":-1}},{{"text":"many","id":"bad3","skills":["a","b","c","d","e","f","g","h","i"]}},{{"text":"code","id":"bad4","exit_code":4294967296}}]`, q(task), q(output)), bridge)
	r := tab.panels[0].rows[0]
	testing.expect(t, strings.has_prefix(r.task, "First line\n\nSecond paragraph\tlong words") && len(r.task) <= PANEL_TASK_MAX, "the task's first bytes, its line breaks and tabs kept")
	lines := strings.split(r.output, "\n", context.temp_allocator)
	testing.expectf(t, len(lines) == PANEL_OUTPUT_LINES && lines[0] == "line 21 [31m" && lines[len(lines) - 1] == "line 60 [31m", "the output's last lines, controls out: %q", lines[0])
	testing.expect(t, r.cwd == "/repo" && r.exit_code == -2 && r.thinking == "high", "cwd, exit code, thinking")
	testing.expect(t, len(r.skills) == 2 && r.skills[1] == "deckhand", "skills")
	testing.expect(t, r.tokens_in == 120000 && r.tokens_out == 9000 && r.tokens_cache == 305000 && r.context_tokens == 84000 && r.context_limit == 200000, "tokens")
	p1 := tab.panels[0].rows[1]
	testing.expect(t, p1.id == "p1" && p1.exit_code == nil && p1.task == "" && p1.skills == nil, "a row without them has none")
	for i in 2 ..< 6 do testing.expectf(t, tab.panels[0].rows[i].id == "", "%s degrades to plain text", tab.panels[0].rows[i].text)
	// round trip: written and set again, the same rows
	w := strings.builder_make(context.temp_allocator)
	write_rows(&w, tab.panels[0].rows[:])
	first := strings.clone(strings.to_string(w), context.temp_allocator)
	set(t, first, bridge)
	strings.builder_reset(&w)
	write_rows(&w, tab.panels[0].rows[:])
	testing.expect_value(t, strings.to_string(w), first)
	testing.expect(t, strings.contains(first, `"exit_code":-2`) && strings.contains(first, `"skills":["tdd","deckhand"]`), first)
}

// Requirement (Claude Code subagents' details): a subagent's row carries its tokens, its context
// (the last reply's input with its cache reads and writes) and whether it thinks, read from its
// transcript; a reply written again as it streams counts once; the transcript is read on from where
// it stopped, at a hook report, and not at all while unchanged; a transcript it may not open is not
// read.
@(test)
panel_claude_subagent_usage_from_transcript :: proc(t: ^testing.T) {
	pa_begin(t)
	dir := tk_dir(t, "dh-claude-usage")
	path := fmt.tprintf("%s/agent-u.jsonl", dir)
	reply :: proc(id: string, input, cache_read, cache_new, output: int, thinking := false) -> string {
		return fmt.tprintf(`{{"type":"assistant","message":{{"id":"%s","role":"assistant","content":[%s{{"type":"text","text":"ok"}}],"usage":{{"input_tokens":%d,"cache_read_input_tokens":%d,"cache_creation_input_tokens":%d,"output_tokens":%d}}}}}}`+"\n",
			id, thinking ? `{"type":"thinking","thinking":"hmm"},` : "", input, cache_read, cache_new, output)
	}
	_ = os.write_entire_file(path, transmute([]u8)strings.concatenate({`{"type":"user","message":{"role":"user","content":"go"}}` + "\n", reply("m1", 10, 1000, 200, 5), reply("m2", 20, 1200, 0, 1)}, context.temp_allocator))
	cs := Open_Session{id = 40, agent = .Claude, pi_session_id = strings.clone("usage-sess"), cwd = strings.clone(dir), active_tab = 401}
	append(&cs.tabs, Tab{id = 401, kind = Claude_Tab{harness = .Claude}, title = strings.clone("claude"), status = .Running})
	append(&state.open_sessions, cs)
	_, tab, _ := claude_tab_of(401)
	cc := Caller{kind = .Panel, tab_id = 401, claude = true}
	row :: proc(tab: ^Tab) -> Panel_Row {
		for p in tab.panels do if p.id == "subagents" do for r in p.rows do if r.id == "ag-u" do return r
		return {}
	}
	testing.expect(t, run_command(Claude_Subagent{tab_id = 401, event = "start", agent_id = "ag-u", agent_type = "Explore", transcript_path = path}, cc).ok)
	r := row(tab)
	testing.expectf(t, r.tokens_in == 30 && r.tokens_cache == 2400 && r.tokens_out == 6 && r.context_tokens == 1220 && r.thinking == "", "two replies: %v", r)
	// the second reply again as it streams (its last report counts), then a new one that thinks
	old, _ := os.read_entire_file(path, context.temp_allocator)
	_ = os.write_entire_file(path, transmute([]u8)strings.concatenate({string(old), reply("m2", 20, 1200, 0, 40), reply("m3", 5, 1300, 50, 7, true)}, context.temp_allocator))
	testing.expect(t, run_command(Claude_Subagent{tab_id = 401, event = "tool", agent_id = "ag-u", tool_name = "Read"}, cc).ok)
	r = row(tab)
	testing.expectf(t, r.tokens_in == 35 && r.tokens_cache == 3750 && r.tokens_out == 52 && r.context_tokens == 1355 && r.thinking == "on", "a streamed reply counts once: %v", r)
	// unchanged: not read again
	before := sync.atomic_load(&claude_disk_bytes_read)
	testing.expect(t, run_command(Claude_Subagent{tab_id = 401, event = "tool", agent_id = "ag-u", tool_name = "Grep"}, cc).ok)
	testing.expect_value(t, sync.atomic_load(&claude_disk_bytes_read) - before, i64(0))
	// a transcript it may not open: nothing read, nothing shown
	testing.expect(t, run_command(Claude_Subagent{tab_id = 401, event = "start", agent_id = "ag-x", agent_type = "Evil", transcript_path = "/etc/passwd"}, cc).ok)
	for p in tab.panels do if p.id == "subagents" do for x in p.rows do if x.id == "ag-x" do testing.expect(t, x.tokens_in == 0 && x.context_tokens == 0, "not read")
}

// Requirement (review P1): a subagent's transcript path is the agent's to name. A FIFO there
// (mkfifo by anything the agent runs) never blocks the core: its reports, its row and Open
// transcript return at once, and nothing is read from it.
@(test)
panel_claude_subagent_fifo_transcript_never_blocks :: proc(t: ^testing.T) {
	pa_begin(t)
	dir := tk_dir(t, "dh-claude-fifo")
	fifo := fmt.tprintf("%s/agent-f.jsonl", dir)
	if !testing.expect(t, posix.mkfifo(strings.clone_to_cstring(fifo, context.temp_allocator), {.IRUSR, .IWUSR}) == .OK, "mkfifo") do return
	cs := Open_Session{id = 41, agent = .Claude, pi_session_id = strings.clone("fifo-sess"), cwd = strings.clone(dir), active_tab = 411}
	append(&cs.tabs, Tab{id = 411, kind = Claude_Tab{harness = .Claude}, title = strings.clone("claude"), status = .Running})
	append(&state.open_sessions, cs)
	cc := Caller{kind = .Panel, tab_id = 411, claude = true}
	before := sync.atomic_load(&claude_disk_bytes_read)
	for ev in ([]string{"start", "tool", "stop"}) {
		testing.expectf(t, run_command(Claude_Subagent{tab_id = 411, event = ev, agent_id = "ag-f", agent_type = "Explore", tool_name = "Read", transcript_path = fifo}, cc).ok, "%s returns", ev)
	}
	testing.expect_value(t, sync.atomic_load(&claude_disk_bytes_read) - before, i64(0))
	r := run_command(Panel_Action{tab_id = 411, panel = "subagents", row = "ag-f", action = "default"}, Caller{kind = .UI})
	testing.expect(t, !r.ok || r.created_id == 0, "a FIFO is not a transcript to open")
}

// Requirement (review P1): a row's task and output are the agent's text, read by every caller of
// get_state (Atlas, job runs, mods, hubs): secrets in them are masked once, as they arrive, with
// core's rules; the stored row and get_state never hold them.
@(test)
panel_row_details_secrets_masked_at_ingest :: proc(t: ^testing.T) {
	pa_begin(t)
	bridge := Caller{kind = .Panel, tab_id = 101}
	_, tab := pa_make_pi_tab(10, 101)
	SECRETS := [?]string {
		"Authorization: Bearer abcdefghijklmnop1234", "Authorization: Basic dXNlcjpwYXNzd29yZDEyMw==", "deploy --password hunter2pass", "cli --token tok_abcdefgh123",
		"mysql -u root -pS3cretPw db", "curl -u alice:Pa55word https://x", "PGPASSWORD=pgS3cret psql", "STRIPE_KEY=rk_abcdef123", "CLIENT_SECRET=cs_abcdef123",
		"sk_live_abcdefghijklmnop", "glpat-abcdefghijklmnopqrst", "hf_abcdefghijklmnopqrstuvwx", "npm_abcdefghijklmnopqrstuvwx",
	}
	LEAKS := [?]string {"abcdefghijklmnop1234", "dXNlcjpwYXNzd29yZDEyMw", "hunter2pass", "tok_abcdefgh123", "S3cretPw", "Pa55word", "pgS3cret", "rk_abcdef123", "cs_abcdef123",
		"sk_live_abcdefghijklmnop", "glpat-abcdefghijklmnopqrst", "hf_abcdefghijklmnopqrstuvwx", "npm_abcdefghijklmnopqrstuvwx"}
	text := strings.join(SECRETS[:], "\n", context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	json_quote(&b, text)
	q := strings.to_string(b)
	cmd, err := parse_command(fmt.tprintf(`{{"type":"panel.set","panel":"shells","rows":[{{"text":"sh1 5s","id":"sh1","task":%s,"output":%s}}]}}`, q, q), context.temp_allocator)
	if !testing.expectf(t, err == "", "parse: %s", err) do return
	ps := cmd.(Panel_Set)
	ps.tab_id = 101
	testing.expect(t, run_command(ps, bridge).ok)
	r := tab.panels[0].rows[0]
	testing.expect(t, strings.count(r.output, "\n") == len(SECRETS) - 1, "every line kept")
	for c in ([]Caller{{kind = .Control}, {kind = .Script}, {kind = .Mod, mod_id = "m1", mod_caps = MOD_CAPS_ALL}, {kind = .Panel, tab_id = 101}}) {
		got := run_command(Get_State{}, c)
		testing.expectf(t, got.ok && strings.contains(got.data, `"id":"sh1"`), "%v reads the row: %s", c.kind, got.error)
		for leak in LEAKS do testing.expectf(t, !strings.contains(got.data, leak), "%v: get_state holds %s", c.kind, leak)
	}
	for leak in LEAKS do testing.expectf(t, !strings.contains(r.task, leak) && !strings.contains(r.output, leak), "the stored row holds %s", leak)
}

// Requirement (review P2): a subagent's totals are whole once it stops, however much of its
// transcript is still unread then (read to its end, bounded); a transcript rewritten (smaller, or
// another file at that path) is read again from its start.
@(test)
panel_claude_subagent_usage_reads_to_end_at_stop :: proc(t: ^testing.T) {
	pa_begin(t)
	dir := tk_dir(t, "dh-claude-usage2")
	path := fmt.tprintf("%s/agent-v.jsonl", dir)
	reply :: proc(id: string, input, output: int) -> string {
		return fmt.tprintf(`{{"type":"assistant","message":{{"id":"%s","role":"assistant","content":[{{"type":"text","text":"ok"}}],"usage":{{"input_tokens":%d,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":%d}}}}}}`+"\n", id, input, output)
	}
	filler := strings.concatenate({`{"type":"user","message":{"role":"user","content":"`, strings.repeat("x", 8000, context.temp_allocator), `"}}`, "\n"}, context.temp_allocator)
	body := strings.concatenate({reply("m1", 10, 1), strings.repeat(filler, 330, context.temp_allocator), reply("m2", 20, 2)}, context.temp_allocator) // about 2.6 MiB
	_ = os.write_entire_file(path, transmute([]u8)body)
	cs := Open_Session{id = 42, agent = .Claude, pi_session_id = strings.clone("usage2-sess"), cwd = strings.clone(dir), active_tab = 421}
	append(&cs.tabs, Tab{id = 421, kind = Claude_Tab{harness = .Claude}, title = strings.clone("claude"), status = .Running})
	append(&state.open_sessions, cs)
	_, tab, _ := claude_tab_of(421)
	cc := Caller{kind = .Panel, tab_id = 421, claude = true}
	row :: proc(tab: ^Tab) -> Panel_Row {
		for p in tab.panels do if p.id == "subagents" do for r in p.rows do if r.id == "ag-v" do return r
		return {}
	}
	testing.expect(t, run_command(Claude_Subagent{tab_id = 421, event = "start", agent_id = "ag-v", agent_type = "Explore", transcript_path = path}, cc).ok)
	testing.expect(t, run_command(Claude_Subagent{tab_id = 421, event = "stop", agent_id = "ag-v", transcript_path = path}, cc).ok)
	r := row(tab)
	testing.expectf(t, r.tokens_in == 30 && r.tokens_out == 3, "read to the end at its stop: %v in, %v out", r.tokens_in, r.tokens_out)
	// rewritten smaller: from its start
	_ = os.write_entire_file(path, transmute([]u8)reply("n1", 7, 4))
	testing.expect(t, run_command(Claude_Subagent{tab_id = 421, event = "stop", agent_id = "ag-v", transcript_path = path}, cc).ok)
	r = row(tab)
	testing.expectf(t, r.tokens_in == 7 && r.tokens_out == 4, "a smaller file is read again: %v in", r.tokens_in)
	// another file at that path, as large or larger: from its start
	other := fmt.tprintf("%s/agent-v.new", dir)
	_ = os.write_entire_file(other, transmute([]u8)strings.concatenate({reply("p1", 100, 5), reply("p2", 200, 6)}, context.temp_allocator))
	testing.expect(t, os.rename(other, path) == nil)
	testing.expect(t, run_command(Claude_Subagent{tab_id = 421, event = "stop", agent_id = "ag-v", transcript_path = path}, cc).ok)
	r = row(tab)
	testing.expectf(t, r.tokens_in == 300 && r.tokens_out == 11, "another file is read from its start: %v in", r.tokens_in)
}
