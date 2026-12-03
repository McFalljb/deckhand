package core

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import jg "../jsonguard"

// Captures mock bridge traffic for peer_pi_test without starting real sockets or pi processes.
@(private = "file")
Peer_Mock_Call :: struct {
	tab_id:     u64,
	request_id: u64,
	body:       string,
}

@(private = "file")
peer_mock_calls: [dynamic]Peer_Mock_Call
@(private = "file")
peer_mock_notifies: [dynamic]Peer_Mock_Call
@(private = "file")
peer_mock_connected: map[u64]bool
@(private = "file")
peer_mock_events: [dynamic]Finished_Event

@(private = "file")
peer_test_reset :: proc() {
	peer_pi_reset()
	for c in peer_mock_calls do delete(c.body)
	delete(peer_mock_calls)
	peer_mock_calls = {}
	for c in peer_mock_notifies do delete(c.body)
	delete(peer_mock_notifies)
	peer_mock_notifies = {}
	delete(peer_mock_connected)
	peer_mock_connected = {}
	delete(peer_mock_events)
	peer_mock_events = {}
	peer_bridge_send = proc(tab_id: u64, request_id: u64, body: string) -> bool {
		if !peer_mock_connected[tab_id] do return false
		append(&peer_mock_calls, Peer_Mock_Call{tab_id = tab_id, request_id = request_id, body = strings.clone(body)})
		return true
	}
	peer_bridge_notify = proc(tab_id: u64, body: string) -> bool {
		if !peer_mock_connected[tab_id] do return false
		append(&peer_mock_notifies, Peer_Mock_Call{tab_id = tab_id, body = strings.clone(body)})
		return true
	}
	peer_bridge_connected = proc(tab_id: u64) -> bool {
		return peer_mock_connected[tab_id]
	}
}

@(private = "file")
peer_test_restore :: proc() {
	for len(state.open_sessions) > 0 {
		close_session(state.open_sessions[0].id, Caller{kind = .Internal})
	}
	close_all()
	delete(terms)
	terms = {}
	for p in state.projects do delete(p.cwd)
	delete(state.projects)
	delete(state.open_sessions)
	peer_pi_reset()
	peer_bridge_send = socket_bridge_send_raw
	peer_bridge_notify = socket_bridge_notify
	peer_bridge_connected = socket_bridge_connected
	for c in peer_mock_calls do delete(c.body)
	delete(peer_mock_calls)
	peer_mock_calls = {}
	for c in peer_mock_notifies do delete(c.body)
	delete(peer_mock_notifies)
	peer_mock_notifies = {}
	delete(peer_mock_connected)
	peer_mock_connected = {}
	delete(peer_mock_events)
	peer_mock_events = {}
}

@(private = "file")
peer_test_setup_owner :: proc(dir: string) -> (proj_id, sess_id, owner_tab_id: u64) {
	p := Project{id = new_id(), cwd = strings.clone(dir), label = "demo", group = .Projects}
	append(&state.projects, p)
	tab := Tab{id = new_id(), kind = Pi_Tab{}, title = "pi", status = .Running, agent = .Idle}
	s := Open_Session{
		id            = new_id(),
		pi_session_id = strings.clone("owner-conv-1"),
		project_id    = p.id,
		cwd           = strings.clone(dir),
		active_tab    = tab.id,
	}
	append(&s.tabs, tab)
	session_panes_init(&s)
	append(&state.open_sessions, s)
	state.current_session = s.id
	peer_mock_connected[tab.id] = true
	return p.id, s.id, tab.id
}

@(test)
peer_pi_open_status_send_wakeup_close :: proc(t: ^testing.T) {
	saved := state
	state = {}
	saved_cmd := os.get_env("DECKHAND_CMD", context.temp_allocator)
	os.set_env("DECKHAND_CMD", "sleep 60")
	peer_test_reset()
	defer {
		close_all()
		peer_test_restore()
		if saved_cmd == "" do os.unset_env("DECKHAND_CMD")
		else do os.set_env("DECKHAND_CMD", saved_cmd)
		state = saved
	}

	root, err := os.make_directory_temp("", "dh-peer-test-*", context.temp_allocator)
	testing.expect(t, err == nil, "temp dir")
	defer os.remove_all(root)
	sub := fmt.tprintf("%s/sub", root)
	_ = os.make_directory(sub)
	other, err2 := os.make_directory_temp("", "dh-peer-other-*", context.temp_allocator)
	testing.expect(t, err2 == nil, "other temp dir")
	defer os.remove_all(other)

	_, owner_sess, owner_tab := peer_test_setup_owner(root)
	owner := Caller{kind = .Panel, tab_id = owner_tab}

	// 1. Cross-project / outside-project cwd is strictly refused for .Panel.
	other_proj := Project{id = new_id(), cwd = strings.clone(other), label = "other", group = .Projects}
	append(&state.projects, other_proj)
	r_bad_cwd := run_command(Pi_Tab_Open{cwd = other}, owner)
	testing.expectf(t, !r_bad_cwd.ok, "panel must not open peer in another project, got ok")

	// 2. Flag injection in model is refused.
	r_bad_model := run_command(Pi_Tab_Open{cwd = root, model = "-e evil.ts"}, owner)
	testing.expect(t, !r_bad_model.ok, "model starting with '-' must be refused")

	// 3. Valid open behind the user's view (current_session stays on owner_sess).
	r_open := run_command(Pi_Tab_Open{cwd = sub, title = "arm-a", model = "anthropic/claude-opus-4-6", prompt = "/autoresearch go"}, owner)
	testing.expectf(t, r_open.ok, "pi_tab_open failed: %s", r_open.error)
	testing.expect_value(t, state.current_session, owner_sess)
	peer_tab := r_open.created_id
	testing.expect(t, peer_tab != 0, "created peer tab id")

	peer_s, peer_t := pi_tab(peer_tab)
	testing.expect(t, peer_s != nil && peer_t != nil, "peer session exists")
	testing.expect(t, peer_s.agent_text_delivered, "peer session must be tainted for Human_Lessons isolation")
	testing.expect_value(t, open_session_title(peer_s, refresh = false), "arm-a")

	// Title survives Pi_Session_Update clearing s.title!
	r_sess_upd := run_command(Pi_Session_Update{tab_id = peer_tab, pi_session_id = peer_s.pi_session_id, session_file = ""}, Caller{kind = .Panel, tab_id = peer_tab})
	testing.expect(t, r_sess_upd.ok)
	testing.expect_value(t, open_session_title(peer_s, refresh = false), "arm-a")

	// Depth cap = 1: peer tab cannot spawn nested peer tab.
	r_nested := run_command(Pi_Tab_Open{cwd = sub}, Caller{kind = .Panel, tab_id = peer_tab})
	testing.expect(t, !r_nested.ok, "peer tab must not spawn nested peer tab")

	// While booting (before bridge connects): status reports state="working", ready=false.
	r_st0 := run_command(Pi_Tab_Status{tab_id = peer_tab}, owner)
	testing.expect(t, r_st0.ok)
	testing.expect(t, strings.contains(r_st0.data, `"state":"working"`), "booting peer is working")
	testing.expect(t, strings.contains(r_st0.data, `"ready":false`), "booting peer not ready")

	// 4. First ready .Idle status sends pi.name + initial prompt via socket_bridge_send (NOT immediate idle wakeup!).
	peer_mock_connected[peer_tab] = true
	r_boot_idle := run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_tab})
	testing.expect(t, r_boot_idle.ok)
	testing.expect(t, len(peer_mock_notifies) == 1 && strings.contains(peer_mock_notifies[0].body, `"pi.name"`), "pi.name sent on first idle")
	testing.expect(t, len(peer_mock_calls) == 1 && peer_mock_calls[0].tab_id == peer_tab && strings.contains(peer_mock_calls[0].body, `"expand":true`), "initial prompt dispatched with expand:true")
	// Confirm Bridge_Done ok for initial prompt -> no spurious idle wakeup yet (awaiting_start=true).
	_ = run_command(Bridge_Done{request_id = peer_mock_calls[0].request_id, ok = true}, Caller{kind = .Internal})
	owner_events_before := 0
	for c in peer_mock_calls do if c.tab_id == owner_tab do owner_events_before += 1
	testing.expect_value(t, owner_events_before, 0)

	// Slash command refused while peer is awaiting_start / working.
	r_slash_busy := run_command(Pi_Tab_Send{tab_id = peer_tab, message = "/autoresearch status"}, owner, request_id = 701)
	testing.expect(t, !r_slash_busy.ok, "slash command must be refused while peer is busy/awaiting_start")

	// 5. Peer transitions to .Working, then receives a non-slash follow-up while busy (sets followup_queued, NOT awaiting_start).
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Working}, Caller{kind = .Panel, tab_id = peer_tab})
	r_fu := run_command(Pi_Tab_Send{tab_id = peer_tab, message = "also log memory usage"}, owner, request_id = 702)
	testing.expectf(t, r_fu.ok && r_fu.pending, "non-slash follow-up should dispatch while busy: %s", r_fu.error)

	// While subagent blocker is active, idle does NOT wake owner yet.
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle, blockers = {"subagent worker-1"}}, Caller{kind = .Panel, tab_id = peer_tab})
	owner_events_sub := 0
	for c in peer_mock_calls do if c.tab_id == owner_tab do owner_events_sub += 1
	testing.expect_value(t, owner_events_sub, 0)
	r_st_sub := run_command(Pi_Tab_Status{tab_id = peer_tab}, owner)
	testing.expect(t, strings.contains(r_st_sub.data, `"state":"working"`), "active subagent blocker keeps state working")

	// Subagent clears -> exactly ONE idle wakeup pushed to owner (and routine idle bell suppressed!).
	before_notices := len(state.notices.items)
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_tab})
	testing.expect_value(t, len(state.notices.items), before_notices)
	owner_wakeups := 0
	last_wakeup_req: u64 = 0
	for c in peer_mock_calls do if c.tab_id == owner_tab {
		owner_wakeups += 1
		last_wakeup_req = c.request_id
		testing.expect(t, strings.contains(c.body, `"pi.peer_event"`) && strings.contains(c.body, `"state":"idle"`), "idle wakeup payload")
	}
	testing.expect_value(t, owner_wakeups, 1)
	// Confirm delivery via Bridge_Done ok.
	_ = run_command(Bridge_Done{request_id = last_wakeup_req, ok = true}, Caller{kind = .Internal})

	// Tick far in the future: NO duplicate ran:false wakeup after follow-up!
	peer_pi_tick(time.tick_add(time.tick_now(), 60 * time.Second))
	owner_wakeups_after_tick := 0
	for c in peer_mock_calls do if c.tab_id == owner_tab do owner_wakeups_after_tick += 1
	testing.expect_value(t, owner_wakeups_after_tick, 1)

	// 6. Control/Script callers CANNOT close a non-peer user session via pi_tab_close!
	r_ctrl_owner := run_command(Pi_Tab_Close{tab_id = owner_tab}, Caller{kind = .Control})
	testing.expect(t, !r_ctrl_owner.ok, "pi_tab_close must refuse non-peer user sessions even for Control")

	// 7. Owner closes peer cleanly: no redundant stopped wakeup, tombstone returns state="stopped".
	r_close := run_command(Pi_Tab_Close{tab_id = peer_tab}, owner)
	testing.expectf(t, r_close.ok, "pi_tab_close failed: %s", r_close.error)
	owner_wakeups_after_close := 0
	for c in peer_mock_calls do if c.tab_id == owner_tab do owner_wakeups_after_close += 1
	testing.expect_value(t, owner_wakeups_after_close, 1)

	r_st_closed := run_command(Pi_Tab_Status{tab_id = peer_tab}, owner)
	testing.expectf(t, r_st_closed.ok, "tombstone status failed: %s", r_st_closed.error)
	testing.expect(t, strings.contains(r_st_closed.data, `"state":"stopped"`) && strings.contains(r_st_closed.data, `"closed":true`), "closed tombstone")
	_ = jg.parse_string
	_ = json.Object{}
}

@(test)
peer_pi_outbox_reload_adoption_and_norun_timeout :: proc(t: ^testing.T) {
	saved := state
	state = {}
	saved_cmd := os.get_env("DECKHAND_CMD", context.temp_allocator)
	os.set_env("DECKHAND_CMD", "sleep 60")
	peer_test_reset()
	defer {
		close_all()
		peer_test_restore()
		if saved_cmd == "" do os.unset_env("DECKHAND_CMD")
		else do os.set_env("DECKHAND_CMD", saved_cmd)
		state = saved
	}

	root, err := os.make_directory_temp("", "dh-peer-adopt-*", context.temp_allocator)
	testing.expect(t, err == nil)
	defer os.remove_all(root)

	_, _, owner_tab := peer_test_setup_owner(root)
	owner := Caller{kind = .Panel, tab_id = owner_tab}

	r_open := run_command(Pi_Tab_Open{cwd = root, title = "arm-b"}, owner)
	testing.expect(t, r_open.ok)
	peer_tab := r_open.created_id
	peer_s, _ := pi_tab(peer_tab)

	// Peer boots idle.
	peer_mock_connected[peer_tab] = true
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_tab})

	// Send a slash command that starts no run -> PEER_START_WAIT expiry wakes owner with ran:false.
	r_send := run_command(Pi_Tab_Send{tab_id = peer_tab, message = "/autoresearch status"}, owner, request_id = 801)
	testing.expect(t, r_send.ok && r_send.pending)
	// Simulate owner bridge failing delivery mid-reload (Bridge_Done{ ok = false }), then reconnecting via Pi_Session_Update!
	peer_pi_tick(time.tick_add(time.tick_now(), PEER_START_WAIT + time.Second))
	var_req: u64 = 0
	for c in peer_mock_calls do if c.tab_id == owner_tab && strings.contains(c.body, `"ran":false`) do var_req = c.request_id
	testing.expect(t, var_req != 0, "expected ran:false wakeup on no-run timeout")

	// Simulate failed delivery during owner reload -> outbox keeps event and replays on owner Pi_Session_Update!
	_ = run_command(Bridge_Done{request_id = var_req, ok = false, error = "bridge disconnected"}, Caller{kind = .Internal})
	before_replay := len(peer_mock_calls)
	owner_s, _ := pi_tab(owner_tab)
	_ = run_command(Pi_Session_Update{tab_id = owner_tab, pi_session_id = owner_s.pi_session_id, session_file = ""}, owner)
	testing.expect(t, len(peer_mock_calls) == before_replay + 1, "outbox replayed wakeup after owner reconnect")
	replayed := peer_mock_calls[len(peer_mock_calls) - 1]
	testing.expect(t, replayed.tab_id == owner_tab && strings.contains(replayed.body, `"ran":false`), "replayed ran:false payload")
	_ = run_command(Bridge_Done{request_id = replayed.request_id, ok = true}, Caller{kind = .Internal})

	// Local UI focuses peer session -> adopts it, notifies former owner, and refuses subsequent agent send/close!
	r_focus := run_command(Focus_Session{session = peer_s.id}, Caller{kind = .UI})
	testing.expect(t, r_focus.ok)
	adopted_seen := false
	for c in peer_mock_calls do if c.tab_id == owner_tab && strings.contains(c.body, `"state":"adopted"`) do adopted_seen = true
	testing.expect(t, adopted_seen, "owner notified of user adoption")

	r_send_after := run_command(Pi_Tab_Send{tab_id = peer_tab, message = "hi"}, owner, request_id = 802)
	testing.expect(t, !r_send_after.ok, "send must be refused after user adoption")
	r_close_after := run_command(Pi_Tab_Close{tab_id = peer_tab}, owner)
	testing.expect(t, !r_close_after.ok, "close must be refused after user adoption")
}
