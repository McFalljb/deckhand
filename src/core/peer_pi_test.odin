package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import cw "../corewire"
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
peer_saved_shell: string
@(private = "file")
peer_had_shell: bool

@(private = "file")
peer_test_reset :: proc() {
	peer_saved_shell, peer_had_shell = os.lookup_env("SHELL", runtime.heap_allocator())
	os.set_env("SHELL", "/bin/sh")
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
	if peer_had_shell do os.set_env("SHELL", peer_saved_shell)
	else do os.unset_env("SHELL")
	delete(peer_saved_shell, runtime.heap_allocator())
	peer_saved_shell, peer_had_shell = "", false
}

// An empty State and peer_test_reset, with DECKHAND_CMD a sleep; when t ends every session is
// closed, peer_test_restore, and the State put back.
@(private = "file")
peer_begin :: proc(t: ^testing.T) {
	@(static) saved: State
	saved = state
	state = {}
	tk_env(t, "DECKHAND_CMD", "sleep 60")
	peer_test_reset()
	testing.cleanup(t, proc(_: rawptr) {
		close_all()
		peer_test_restore()
		state = saved
	}, nil)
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
	peer_begin(t)

	root := tk_dir(t, "dh-peer-test")
	sub := fmt.tprintf("%s/sub", root)
	_ = os.make_directory(sub)
	other := tk_dir(t, "dh-peer-other")

	_, owner_sess, owner_tab := peer_test_setup_owner(root)
	owner := Caller{kind = .Panel, tab_id = owner_tab}

	// 1. Another registered local project: allowed for .Panel, attached under that project.
	other_proj := Project{id = new_id(), cwd = strings.clone(other), label = "other", group = .Projects}
	append(&state.projects, other_proj)
	r_other := run_command(Pi_Tab_Open{cwd = other}, owner)
	testing.expectf(t, r_other.ok, "panel must open a peer in another local project: %s", r_other.error)
	testing.expect_value(t, state.current_session, owner_sess)
	if other_s, _ := pi_tab(r_other.created_id); testing.expect(t, other_s != nil, "cross-project peer session exists") {
		testing.expect_value(t, other_s.project_id, other_proj.id)
	}
	r_other_close := run_command(Pi_Tab_Close{tab_id = r_other.created_id}, owner)
	testing.expectf(t, r_other_close.ok, "closing the cross-project peer failed: %s", r_other_close.error)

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
	_ = run_command(Bridge_Done{request_id = 702, ok = true}, Caller{kind = .Internal})

	// While the peer's own work runs (a subagent, a background shell, a shell's notice pi has yet to
	// take), its idle turn does NOT wake the owner, and its status and peer list state stay working.
	for blocker in ([]string{"subagent worker-1", "shell sh1: gh run watch 7", "shell notice: not delivered yet"}) {
		_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle, blockers = {blocker}}, Caller{kind = .Panel, tab_id = peer_tab})
		for c in peer_mock_calls do testing.expectf(t, c.tab_id != owner_tab, "owner woken while %q runs", blocker)
		r_st := run_command(Pi_Tab_Status{tab_id = peer_tab}, owner)
		testing.expectf(t, strings.contains(r_st.data, `"state":"working"`), "%q keeps state working", blocker)
		ep, ep_ok := peer_endpoint_of(peer_tab)
		testing.expectf(t, ep_ok && ep.state == "working", "%q keeps the peer list's state working: %q", blocker, ep.state)
	}

	// The work ends (a timer is no work) -> exactly ONE idle wakeup pushed to owner (and routine idle bell suppressed!).
	before_notices := len(state.notices.items)
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle, blockers = {"timer wk1: look again"}}, Caller{kind = .Panel, tab_id = peer_tab})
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
peer_pi_outbox_reload_and_norun_timeout :: proc(t: ^testing.T) {
	peer_begin(t)

	root := tk_dir(t, "dh-peer-adopt")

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
	_ = run_command(Bridge_Done{request_id = 801, ok = true}, Caller{kind = .Internal})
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

	// Peer flag survives socket_forget_tab (hot reload / pi_restart) until session closes or detaches.
	socket_forget_tab(peer_tab)
	testing.expect(t, socket_is_peer_tab(peer_tab), "socket_is_peer_tab must survive socket_forget_tab across restart/reload")
	_ = peer_s
}

// A peer whose background shell runs is busy however its turn ended and whatever its bridge did.
@(test)
peer_pi_shell_blocks_error_wakeup_and_parked_slash :: proc(t: ^testing.T) {
	peer_begin(t)
	root := tk_dir(t, "dh-peer-busy")
	_, _, owner_tab := peer_test_setup_owner(root)
	owner := Caller{kind = .Panel, tab_id = owner_tab}
	r_open := run_command(Pi_Tab_Open{cwd = root, title = "arm"}, owner)
	testing.expect(t, r_open.ok)
	peer_tab := r_open.created_id
	peer := Caller{kind = .Panel, tab_id = peer_tab}
	shell := []string{"shell sh1: gh run watch 7"}
	calls :: proc(tab_id: u64, part: string) -> (n: int) {
		for c in peer_mock_calls do if c.tab_id == tab_id && strings.contains(c.body, part) do n += 1
		return
	}
	peer_mock_connected[peer_tab] = true
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle}, peer)

	// 1. The turn ends in an error while the shell runs: no wakeup until the shell is done, then one.
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Working, blockers = shell}, peer)
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Error, blockers = shell}, peer)
	testing.expect_value(t, calls(owner_tab, `"pi.peer_event"`), 0)
	testing.expect(t, strings.contains(run_command(Pi_Tab_Status{tab_id = peer_tab}, owner).data, `"state":"working"`))
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Error}, peer)
	testing.expect_value(t, calls(owner_tab, `"agent":"error"`), 1)
	_ = run_command(Bridge_Done{request_id = peer_mock_calls[len(peer_mock_calls) - 1].request_id, ok = true}, Caller{kind = .Internal})

	// 2. A slash command parked while the bridge is away waits for the shell after the reconnect.
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle}, peer)
	peer_mock_connected[peer_tab] = false
	r_slash := run_command(Pi_Tab_Send{tab_id = peer_tab, message = "/one"}, owner, request_id = 1201)
	testing.expectf(t, r_slash.ok && r_slash.pending, "parked while away: %s", r_slash.error)
	peer_mock_connected[peer_tab] = true
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle, blockers = shell}, peer)
	testing.expect_value(t, calls(peer_tab, "/one"), 0)
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle}, peer)
	testing.expect_value(t, calls(peer_tab, "/one"), 1)

	// 3. A plain message is no command: pi queues it, so it does not wait for the shell.
	_ = run_command(Bridge_Done{request_id = 1201, ok = true}, Caller{kind = .Internal})
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Working}, peer)
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle}, peer)
	peer_mock_connected[peer_tab] = false
	r_text := run_command(Pi_Tab_Send{tab_id = peer_tab, message = "three"}, owner, request_id = 1203)
	testing.expect(t, r_text.ok && r_text.pending)
	peer_mock_connected[peer_tab] = true
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle, blockers = shell}, peer)
	testing.expect_value(t, calls(peer_tab, "three"), 1)
}

// A slash command parked over a disconnect goes out when the turn it waited for ends, in place of
// that turn's wakeup. The owner still gets exactly one, however the command ends.
@(test)
peer_pi_parked_slash_never_loses_or_repeats_the_wakeup :: proc(t: ^testing.T) {
	peer_begin(t)
	root := tk_dir(t, "dh-peer-parked")
	_, _, owner_tab := peer_test_setup_owner(root)
	owner := Caller{kind = .Panel, tab_id = owner_tab}
	r_open := run_command(Pi_Tab_Open{cwd = root, title = "arm"}, owner)
	testing.expect(t, r_open.ok)
	peer_tab := r_open.created_id
	peer := Caller{kind = .Panel, tab_id = peer_tab}
	shell := []string{"shell sh1: gh run watch 7"}
	wakeups :: proc(owner_tab: u64) -> (n: int) {
		for c in peer_mock_calls do if c.tab_id == owner_tab && strings.contains(c.body, `"state":"idle"`) do n += 1
		return
	}
	// The peer's turn starts, its bridge drops, `/model` is parked, and it reconnects with a shell; then all work ends.
	park :: proc(t: ^testing.T, peer_tab: u64, owner, peer: Caller, shell: []string, req: u64) {
		peer_mock_connected[peer_tab] = true
		_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle}, peer)
		_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Working}, peer)
		peer_mock_connected[peer_tab] = false
		_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Unknown}, Caller{kind = .Internal})
		r := run_command(Pi_Tab_Send{tab_id = peer_tab, message = "/model x"}, owner, request_id = req)
		testing.expectf(t, r.ok && r.pending, "parked: %s", r.error)
		peer_mock_connected[peer_tab] = true
		_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle, blockers = shell}, peer)
		_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle}, peer)
		last := peer_mock_calls[len(peer_mock_calls) - 1]
		testing.expect(t, last.tab_id == peer_tab && last.request_id == req, "the parked command goes out when the work ends")
	}
	ack :: proc() { _ = run_command(Bridge_Done{request_id = peer_mock_calls[len(peer_mock_calls) - 1].request_id, ok = true}, Caller{kind = .Internal}) }

	// 1. The peer refuses the command: the finished turn's wakeup is still owed.
	park(t, peer_tab, owner, peer, shell, 1301)
	testing.expect_value(t, wakeups(owner_tab), 0)
	_ = run_command(Bridge_Done{request_id = 1301, error = "unknown command"}, Caller{kind = .Internal})
	testing.expect_value(t, wakeups(owner_tab), 1)
	ack()

	// 2. The command starts no run: the timeout's wakeup is the only one.
	park(t, peer_tab, owner, peer, shell, 1302)
	_ = run_command(Bridge_Done{request_id = 1302, ok = true}, Caller{kind = .Internal})
	peer_pi_tick(time.tick_add(time.tick_now(), PEER_START_WAIT + time.Second))
	testing.expect_value(t, wakeups(owner_tab), 2)
	ack()
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle}, peer)
	testing.expect_value(t, wakeups(owner_tab), 2)
}

@(test)
peer_pi_focus_keeps_control_and_input_protects_close :: proc(t: ^testing.T) {
	saved := state
	state = {}
	saved_cmd := os.get_env("DECKHAND_CMD", context.temp_allocator)
	os.set_env("DECKHAND_CMD", "sleep 60")
	old_pi_send := pi_prompt_send
	pi_prompt_send = proc(tab_id: u64, request_id: u64, cmd: Command) -> bool { return true }
	peer_test_reset()
	defer {
		term_streams_window_gone()
		close_all()
		peer_test_restore()
		pi_prompt_send = old_pi_send
		if saved_cmd == "" do os.unset_env("DECKHAND_CMD")
		else do os.set_env("DECKHAND_CMD", saved_cmd)
		state = saved
	}

	root := tk_dir(t, "dh-peer-keep")

	_, _, owner_tab := peer_test_setup_owner(root)
	owner := Caller{kind = .Panel, tab_id = owner_tab}

	// 1. Local UI focusing / selecting a peer session or tab NEVER changes ownership or close protection.
	r_open_a := run_command(Pi_Tab_Open{cwd = root, title = "watch-a"}, owner)
	testing.expectf(t, r_open_a.ok, "open peer A: %s", r_open_a.error)
	peer_a := r_open_a.created_id
	peer_a_s, _ := pi_tab(peer_a)
	peer_mock_connected[peer_a] = true
	_ = run_command(Pi_Status_Update{tab_id = peer_a, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_a})

	testing.expect(t, run_command(Focus_Session{session = peer_a_s.id}, Caller{kind = .UI}).ok, "Focus_Session peer A")
	testing.expect(t, run_command(Focus_Tab{tab_id = peer_a}, Caller{kind = .UI}).ok, "Focus_Tab peer A")
	focus_session(peer_a_s.id, Caller{kind = .UI})

	testing.expect(t, socket_is_peer_tab(peer_a), "focusing peer keeps socket_is_peer_tab")
	testing.expect(t, peer_pi_is_owned(peer_a), "focusing peer keeps ownership")
	for c in peer_mock_calls {
		testing.expect(t, !strings.contains(c.body, `"state":"adopted"`), "focusing must never emit adopted event")
	}
	r_st_a := run_command(Pi_Tab_Status{tab_id = peer_a}, owner)
	testing.expectf(t, r_st_a.ok, "status after focus failed: %s", r_st_a.error)
	r_send_a := run_command(Pi_Tab_Send{tab_id = peer_a, message = "/autoresearch go"}, owner, request_id = 1101)
	testing.expectf(t, r_send_a.ok && r_send_a.pending, "send after focus failed: %s", r_send_a.error)
	_ = run_command(Bridge_Done{request_id = 1101, ok = true}, Caller{kind = .Internal})
	before_w_a := len(peer_mock_calls)
	_ = run_command(Pi_Status_Update{tab_id = peer_a, agent = .Working}, Caller{kind = .Panel, tab_id = peer_a})
	_ = run_command(Pi_Status_Update{tab_id = peer_a, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_a})
	testing.expect(t, len(peer_mock_calls) == before_w_a + 1 && strings.contains(peer_mock_calls[len(peer_mock_calls) - 1].body, `"state":"idle"`), "wakeup works after focus")
	_ = run_command(Bridge_Done{request_id = peer_mock_calls[len(peer_mock_calls) - 1].request_id, ok = true}, Caller{kind = .Internal})
	r_close_a := run_command(Pi_Tab_Close{tab_id = peer_a}, owner)
	testing.expectf(t, r_close_a.ok, "close after focus-only must succeed: %s", r_close_a.error)

	attach_peer_stream :: proc(tab_id: u64, req: string) -> u32 {
		obj := make(json.Object, context.temp_allocator)
		obj["tab_id"] = json.Integer(tab_id)
		term_stream_message("term.attach", obj, req)
		for st in term_streams() do if st.tab_id == tab_id do return st.channel
		return 0
	}

	// 2. Terminal .Focus frames and bare focus-reporting (\x1b[I / \x1b[O) or empty .Data frames do NOT mark user_interacted.
	r_open_b := run_command(Pi_Tab_Open{cwd = root, title = "focus-seq-b"}, owner)
	testing.expectf(t, r_open_b.ok, "open peer B: %s", r_open_b.error)
	peer_b := r_open_b.created_id
	ch_b := attach_peer_stream(peer_b, "ts-b")
	testing.expect(t, ch_b != 0, "attached term stream for peer B")

	focus_in := [1]u8{1}
	focus_out := [1]u8{0}
	term_stream_frame(cw.Frame{channel = ch_b, kind = u8(cw.Kind.Focus), payload = focus_in[:]})
	term_stream_frame(cw.Frame{channel = ch_b, kind = u8(cw.Kind.Focus), payload = focus_out[:]})
	term_stream_frame(cw.Frame{channel = ch_b, kind = u8(cw.Kind.Data), payload = nil})
	term_stream_frame(cw.Frame{channel = ch_b, kind = u8(cw.Kind.Data), payload = transmute([]u8)string("\x1b[I")})
	term_stream_frame(cw.Frame{channel = ch_b, kind = u8(cw.Kind.Data), payload = transmute([]u8)string("\x1b[O")})
	term_stream_frame(cw.Frame{channel = ch_b, kind = u8(cw.Kind.Data), payload = transmute([]u8)string("\x1b[I\x1b[O")})
	r_close_b := run_command(Pi_Tab_Close{tab_id = peer_b}, owner)
	testing.expectf(t, r_close_b.ok, "focus sequences and empty DATA must not block owner pi_tab_close: %s", r_close_b.error)

	// 3. Real terminal .Data keystrokes mark user_interacted WITHOUT detaching (parked sends, status, send, wakeups, depth cap all survive; non-UI close refused; UI close allowed).
	r_open_c := run_command(Pi_Tab_Open{cwd = root, title = "typed-c"}, owner)
	testing.expectf(t, r_open_c.ok, "open peer C: %s", r_open_c.error)
	peer_c := r_open_c.created_id
	r_parked := run_command(Pi_Tab_Send{tab_id = peer_c, message = "initial parked"}, owner, request_id = 1102)
	testing.expectf(t, r_parked.ok && r_parked.pending, "parked send before typing: %s", r_parked.error)

	ch_c := attach_peer_stream(peer_c, "ts-c")
	testing.expect(t, ch_c != 0, "attached term stream for peer C")
	term_stream_frame(cw.Frame{channel = ch_c, kind = u8(cw.Kind.Data), payload = transmute([]u8)string("steer\r")})

	testing.expect(t, socket_is_peer_tab(peer_c), "typing in peer must keep socket_is_peer_tab (depth cap = 1)")
	testing.expect(t, !run_command(Pi_Tab_Open{cwd = root}, Caller{kind = .Panel, tab_id = peer_c}).ok, "typed peer still cannot spawn nested peers")
	for c in peer_mock_calls {
		testing.expect(t, !strings.contains(c.body, `"state":"adopted"`), "typing must never emit adopted event")
	}

	// Parked send still flushes when peer connects and reports idle.
	peer_mock_connected[peer_c] = true
	calls_before_flush := len(peer_mock_calls)
	_ = run_command(Pi_Status_Update{tab_id = peer_c, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_c})
	testing.expect(t, len(peer_mock_calls) == calls_before_flush + 1 && peer_mock_calls[len(peer_mock_calls) - 1].request_id == 1102, "parked send flushed after user typed")
	_ = run_command(Bridge_Done{request_id = 1102, ok = true}, Caller{kind = .Internal})
	_ = run_command(Pi_Status_Update{tab_id = peer_c, agent = .Working}, Caller{kind = .Panel, tab_id = peer_c})
	calls_before_wake := len(peer_mock_calls)
	_ = run_command(Pi_Status_Update{tab_id = peer_c, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_c})
	testing.expect(t, len(peer_mock_calls) == calls_before_wake + 1 && strings.contains(peer_mock_calls[len(peer_mock_calls) - 1].body, `"state":"idle"`), "native wakeup still delivered after user typed")
	_ = run_command(Bridge_Done{request_id = peer_mock_calls[len(peer_mock_calls) - 1].request_id, ok = true}, Caller{kind = .Internal})

	// Follow-up status and send continue working.
	testing.expect(t, run_command(Pi_Tab_Status{tab_id = peer_c}, owner).ok, "pi_tab_status still works after user typed")
	r_send_c := run_command(Pi_Tab_Send{tab_id = peer_c, message = "/autoresearch go"}, owner, request_id = 1103)
	testing.expectf(t, r_send_c.ok && r_send_c.pending, "pi_tab_send still works after user typed: %s", r_send_c.error)
	_ = run_command(Bridge_Done{request_id = 1103, ok = true}, Caller{kind = .Internal})

	// Non-UI pi_tab_close is refused for Panel, Control, and Script; local UI can still close it.
	for c in ([]Caller{owner, Caller{kind = .Control}, Caller{kind = .Script}}) {
		r_cl := run_command(Pi_Tab_Close{tab_id = peer_c}, c)
		testing.expect(t, !r_cl.ok, "non-UI pi_tab_close must be refused after user typed")
		testing.expect(t, strings.contains(r_cl.error, "user typed or prompted"), "expected user-input refusal message")
	}
	r_ui_close_c := run_command(Pi_Tab_Close{tab_id = peer_c}, Caller{kind = .UI})
	testing.expectf(t, r_ui_close_c.ok, "local UI pi_tab_close must still succeed: %s", r_ui_close_c.error)

	// 4. Local UI Send_Text marks user_interacted; non-UI Pi_Tab_Close refused; status/send still work.
	r_open_d := run_command(Pi_Tab_Open{cwd = root, title = "paste-d"}, owner)
	testing.expectf(t, r_open_d.ok, "open peer D: %s", r_open_d.error)
	peer_d := r_open_d.created_id
	peer_mock_connected[peer_d] = true
	_ = run_command(Pi_Status_Update{tab_id = peer_d, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_d})
	r_paste := run_command(Send_Text{tab_id = peer_d, text = "pasted steer"}, Caller{kind = .UI})
	testing.expectf(t, r_paste.ok, "UI Send_Text failed: %s", r_paste.error)
	testing.expect(t, run_command(Pi_Tab_Status{tab_id = peer_d}, owner).ok, "status after UI Send_Text")
	r_send_d := run_command(Pi_Tab_Send{tab_id = peer_d, message = "follow-up"}, owner, request_id = 1104)
	testing.expectf(t, r_send_d.ok && r_send_d.pending, "send after UI Send_Text: %s", r_send_d.error)
	_ = run_command(Bridge_Done{request_id = 1104, ok = true}, Caller{kind = .Internal})
	r_close_d := run_command(Pi_Tab_Close{tab_id = peer_d}, owner)
	testing.expect(t, !r_close_d.ok && strings.contains(r_close_d.error, "user typed or prompted"), "owner close refused after UI Send_Text")
	testing.expect(t, run_command(Pi_Tab_Close{tab_id = peer_d}, Caller{kind = .UI}).ok, "UI close after UI Send_Text")

	// 5. Local UI Pi_Prompt marks user_interacted, whereas non-local Control Pi_Prompt does NOT.
	r_open_e1 := run_command(Pi_Tab_Open{cwd = root, title = "prompt-ctrl"}, owner)
	testing.expectf(t, r_open_e1.ok, "open peer E1: %s", r_open_e1.error)
	peer_e1 := r_open_e1.created_id
	peer_mock_connected[peer_e1] = true
	_ = run_command(Pi_Status_Update{tab_id = peer_e1, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_e1})
	testing.expect(t, run_command(Pi_Prompt{tab_id = peer_e1, text = "ctrl prompt"}, Caller{kind = .Control}, request_id = 1105).ok, "Control Pi_Prompt")
	testing.expect(t, run_command(Pi_Tab_Close{tab_id = peer_e1}, owner).ok, "Control Pi_Prompt must not block owner pi_tab_close")

	r_open_e2 := run_command(Pi_Tab_Open{cwd = root, title = "prompt-ui"}, owner)
	testing.expectf(t, r_open_e2.ok, "open peer E2: %s", r_open_e2.error)
	peer_e2 := r_open_e2.created_id
	peer_mock_connected[peer_e2] = true
	_ = run_command(Pi_Status_Update{tab_id = peer_e2, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_e2})
	testing.expect(t, run_command(Pi_Prompt{tab_id = peer_e2, text = "user prompt"}, Caller{kind = .UI}, request_id = 1106).ok, "UI Pi_Prompt")
	testing.expect(t, run_command(Pi_Tab_Status{tab_id = peer_e2}, owner).ok, "status after UI Pi_Prompt")
	r_close_e2 := run_command(Pi_Tab_Close{tab_id = peer_e2}, owner)
	testing.expect(t, !r_close_e2.ok && strings.contains(r_close_e2.error, "user typed or prompted"), "owner close refused after UI Pi_Prompt")
	testing.expect(t, run_command(Pi_Tab_Close{tab_id = peer_e2}, Caller{kind = .UI}).ok, "UI close after UI Pi_Prompt")

	// 6. Control (tab_id=0) opened peer + terminal .Data keystroke still protects pi_tab_close.
	ctl := Caller{kind = .Control, tab_id = 0}
	r_open_f := run_command(Pi_Tab_Open{cwd = root, title = "ctl-typed"}, ctl)
	testing.expectf(t, r_open_f.ok, "open peer F: %s", r_open_f.error)
	peer_f := r_open_f.created_id
	ch_f := attach_peer_stream(peer_f, "ts-f")
	testing.expect(t, ch_f != 0, "attached term stream for peer F")
	term_stream_frame(cw.Frame{channel = ch_f, kind = u8(cw.Kind.Data), payload = transmute([]u8)string("x")})
	r_close_f := run_command(Pi_Tab_Close{tab_id = peer_f}, ctl)
	testing.expect(t, !r_close_f.ok && strings.contains(r_close_f.error, "user typed or prompted"), "Control close refused after user typed in tab_id=0 peer")
	testing.expect(t, run_command(Pi_Tab_Close{tab_id = peer_f}, Caller{kind = .UI}).ok, "UI close after user typed in tab_id=0 peer")
}

@(test)
peer_pi_review_regressions :: proc(t: ^testing.T) {
	peer_begin(t)

	root := tk_dir(t, "dh-peer-reg")

	_, _, owner_tab := peer_test_setup_owner(root)
	owner := Caller{kind = .Panel, tab_id = owner_tab}

	r_open := run_command(Pi_Tab_Open{cwd = root, title = "arm-c"}, owner)
	testing.expect(t, r_open.ok)
	peer_tab := r_open.created_id
	peer_mock_connected[peer_tab] = true
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_tab})

	// 1. Refused external pi_tab_send (Bridge_Done ok=false) clears awaiting_start immediately (no deadlock, no spurious ran:false).
	r_bad_slash := run_command(Pi_Tab_Send{tab_id = peer_tab, message = "/model opus"}, owner, request_id = 901)
	testing.expect(t, r_bad_slash.ok && r_bad_slash.pending)
	_ = run_command(Bridge_Done{request_id = 901, ok = false, error = "unknown slash command /model"}, Caller{kind = .Internal})
	r_st1 := run_command(Pi_Tab_Status{tab_id = peer_tab}, owner)
	testing.expect(t, strings.contains(r_st1.data, `"state":"idle"`), "refused pi_tab_send must clear awaiting_start")
	before_tick := len(peer_mock_calls)
	peer_pi_tick(time.tick_add(time.tick_now(), PEER_START_WAIT + time.Second))
	testing.expect_value(t, len(peer_mock_calls), before_tick)

	// 2. Peer in .Error + no-run slash command: PEER_START_WAIT clears awaiting_start instead of sticking "working" forever.
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Working}, Caller{kind = .Panel, tab_id = peer_tab})
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Error}, Caller{kind = .Panel, tab_id = peer_tab})
	// Confirm the error wakeup in outbox first.
	err_req := peer_mock_calls[len(peer_mock_calls) - 1].request_id
	_ = run_command(Bridge_Done{request_id = err_req, ok = true}, Caller{kind = .Internal})

	r_err_cmd := run_command(Pi_Tab_Send{tab_id = peer_tab, message = "/autoresearch status"}, owner, request_id = 902)
	testing.expect(t, r_err_cmd.ok && r_err_cmd.pending)
	_ = run_command(Bridge_Done{request_id = 902, ok = true}, Caller{kind = .Internal})
	peer_pi_tick(time.tick_add(time.tick_now(), PEER_START_WAIT + time.Second))
	last_call := peer_mock_calls[len(peer_mock_calls) - 1]
	testing.expect(t, last_call.tab_id == owner_tab && strings.contains(last_call.body, `"agent":"error"`) && strings.contains(last_call.body, `"ran":false`), "no-run command in .Error must expire awaiting_start")

	// 3. Outbox failed delivery retries via peer_pi_tick (after PEER_OUTBOX_RETRY) even with no Pi_Session_Update!
	_ = run_command(Bridge_Done{request_id = last_call.request_id, ok = false, error = "old socket closed"}, Caller{kind = .Internal})
	before_retry := len(peer_mock_calls)
	peer_pi_tick(time.tick_add(time.tick_now(), PEER_OUTBOX_RETRY + 100 * time.Millisecond))
	testing.expect_value(t, len(peer_mock_calls), before_retry + 1)
	retry_req := peer_mock_calls[len(peer_mock_calls) - 1].request_id
	_ = run_command(Bridge_Done{request_id = retry_req, ok = true}, Caller{kind = .Internal})

	// 4. Follow-up status race: send while .Working, receive stale .Idle before Bridge_Done -> NO early idle wakeup!
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Working}, Caller{kind = .Panel, tab_id = peer_tab})
	r_race := run_command(Pi_Tab_Send{tab_id = peer_tab, message = "second step"}, owner, request_id = 903)
	testing.expect(t, r_race.ok && r_race.pending)
	calls_before_stale_idle := len(peer_mock_calls)
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_tab})
	testing.expect_value(t, len(peer_mock_calls), calls_before_stale_idle) // NO early wakeup while 903 is in flight!
	_ = run_command(Bridge_Done{request_id = 903, ok = true}, Caller{kind = .Internal})
	// Now peer starts its follow-up run and finishes -> exactly one idle wakeup.
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Working}, Caller{kind = .Panel, tab_id = peer_tab})
	_ = run_command(Pi_Status_Update{tab_id = peer_tab, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_tab})
	testing.expect_value(t, len(peer_mock_calls), calls_before_stale_idle + 1)

	// 5. Owner switches conversation (/new -> new pi_session_id): queued outbox events from old conversation are DROPPED!
	stale_wakeup_req := peer_mock_calls[len(peer_mock_calls) - 1].request_id
	_ = run_command(Bridge_Done{request_id = stale_wakeup_req, ok = false, error = "disconnected during /new"}, Caller{kind = .Internal})
	calls_before_new := len(peer_mock_calls)
	_ = run_command(Pi_Session_Update{tab_id = owner_tab, pi_session_id = "owner-conv-2", session_file = ""}, owner)
	peer_pi_tick(time.tick_add(time.tick_now(), PEER_OUTBOX_RETRY + time.Second))
	testing.expect_value(t, len(peer_mock_calls), calls_before_new) // stale event dropped, never pushed to new conversation!

	// 6. Control caller without tab_id (CLI control token: tab_id=0) can open, inspect, send, park behind in-flight send, and close its own peer!
	ctl := Caller{kind = .Control, tab_id = 0}
	r_ctl_open := run_command(Pi_Tab_Open{cwd = root, title = "cli-peer"}, ctl)
	testing.expectf(t, r_ctl_open.ok, "Control open failed: %s", r_ctl_open.error)
	ctl_peer := r_ctl_open.created_id
	peer_mock_connected[ctl_peer] = true
	_ = run_command(Pi_Status_Update{tab_id = ctl_peer, agent = .Working}, Caller{kind = .Panel, tab_id = ctl_peer})
	r_ctl_st := run_command(Pi_Tab_Status{tab_id = ctl_peer}, ctl)
	testing.expectf(t, r_ctl_st.ok, "Control status on own tab_id=0 peer failed: %s", r_ctl_st.error)

	// Send A (in-flight) + B (parked behind A while Working); Bridge_Done for A flushes B immediately!
	r_a := run_command(Pi_Tab_Send{tab_id = ctl_peer, message = "msg A"}, ctl, request_id = 910)
	testing.expectf(t, r_a.ok && r_a.pending, "send A failed: %s", r_a.error)
	r_b := run_command(Pi_Tab_Send{tab_id = ctl_peer, message = "msg B"}, ctl, request_id = 911)
	testing.expectf(t, r_b.ok && r_b.pending, "send B should park behind A: %s", r_b.error)
	calls_before_a_done := len(peer_mock_calls)
	_ = run_command(Bridge_Done{request_id = 910, ok = true}, Caller{kind = .Internal})
	testing.expect_value(t, len(peer_mock_calls), calls_before_a_done + 1)
	testing.expect(t, peer_mock_calls[len(peer_mock_calls) - 1].request_id == 911, "parked send B flushed on A's Bridge_Done")
	_ = run_command(Bridge_Done{request_id = 911, ok = true}, Caller{kind = .Internal})

	r_ctl_close_own := run_command(Pi_Tab_Close{tab_id = ctl_peer}, ctl)
	testing.expectf(t, r_ctl_close_own.ok, "Control close on own tab_id=0 peer failed: %s", r_ctl_close_own.error)
}

@(private = "file")
peer_git :: proc(dir: string, args: ..string) -> bool {
	full := make([dynamic]string, context.temp_allocator)
	append(&full, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main")
	append(&full, ..args)
	_, ok := git_run(dir, ..full[:])
	return ok
}

// Atlas (Home: home = true, project_id = 0) and any project pi tab may open peers in any
// registered local project or a git worktree of one; never in .git, a folder outside every
// project (Atlas's own folder, an open session's folder that is no project, a stray temp dir),
// and never from a peer (depth 1).
@(test)
peer_pi_any_project_and_atlas :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	heap := runtime.heap_allocator()
	old_home, had_home := os.lookup_env("HOME", heap)
	old_nosys, had_nosys := os.lookup_env("GIT_CONFIG_NOSYSTEM", heap)
	defer {
		if had_home do os.set_env("HOME", old_home)
		else do os.unset_env("HOME")
		if had_nosys do os.set_env("GIT_CONFIG_NOSYSTEM", old_nosys)
		else do os.unset_env("GIT_CONFIG_NOSYSTEM")
		delete(old_home, heap)
		delete(old_nosys, heap)
	}
	defer wt_refresh() // wt_where_forget (file-private): forgets the temp repositories' cached places
	peer_begin(t)

	base := tk_dir(t, "dh-peer-any")
	base = fs_real(base)
	proj := fmt.tprintf("%s/proj", base)
	nested := fmt.tprintf("%s/proj/nested", base)
	notes := fmt.tprintf("%s/notes", base)
	stray := fmt.tprintf("%s/stray", base)
	loose := fmt.tprintf("%s/loose", base)
	for d in ([]string{proj, nested, notes, stray, loose, fmt.tprintf("%s/proj/.git", base), fmt.tprintf("%s/proj/sub", base)}) do os.make_directory_all(d)

	// The owning project of an unrelated project pi tab, plus the target projects.
	os.make_directory_all(fmt.tprintf("%s/owner", base))
	owner_proj, _, owner_tab := peer_test_setup_owner(fmt.tprintf("%s/owner", base))
	target := Project{id = new_id(), cwd = strings.clone(proj), label = "target", group = .Projects}
	append(&state.projects, target)
	inner := Project{id = new_id(), cwd = strings.clone(nested), label = "inner", group = .Projects}
	append(&state.projects, inner)

	// An open session in a folder that is no registered project (still an fs_roots entry).
	loose_s := Open_Session{id = new_id(), pi_session_id = strings.clone("loose"), cwd = strings.clone(loose)}
	session_panes_init(&loose_s)
	append(&state.open_sessions, loose_s)

	// Atlas: Home, no project, its own folder outside every project.
	atlas_tab := Tab{id = new_id(), kind = Pi_Tab{}, title = "Atlas", status = .Running, agent = .Idle}
	atlas_s := Open_Session{id = new_id(), home = true, project_id = 0, pi_session_id = strings.clone("atlas-conv"), cwd = strings.clone(notes), active_tab = atlas_tab.id}
	append(&atlas_s.tabs, atlas_tab)
	session_panes_init(&atlas_s)
	append(&state.open_sessions, atlas_s)
	peer_mock_connected[atlas_tab.id] = true
	atlas := Caller{kind = .Panel, tab_id = atlas_tab.id}
	owner := Caller{kind = .Panel, tab_id = owner_tab}

	// Atlas opens a peer in a registered project, gets its ids, inspects and closes it.
	r_open := run_command(Pi_Tab_Open{cwd = proj, title = "atlas-arm"}, atlas)
	testing.expectf(t, r_open.ok, "Atlas pi_tab_open failed: %s", r_open.error)
	peer_tab := r_open.created_id
	testing.expect(t, peer_tab != 0, "Atlas got a peer tab id")
	testing.expect(t, strings.contains(r_open.data, fmt.tprintf(`"tab_id":%d`, peer_tab)) && strings.contains(r_open.data, `"session_id":`), "open returns tab and session ids")
	peer_s, _ := pi_tab(peer_tab)
	if testing.expect(t, peer_s != nil, "Atlas's peer session exists") {
		testing.expect_value(t, peer_s.project_id, target.id)
		testing.expect(t, !peer_s.home, "a peer is never Home")
	}
	r_st := run_command(Pi_Tab_Status{tab_id = peer_tab}, atlas)
	testing.expectf(t, r_st.ok, "Atlas pi_tab_status failed: %s", r_st.error)
	// The other pi tab does not own it.
	r_st_other := run_command(Pi_Tab_Status{tab_id = peer_tab}, owner)
	testing.expect(t, !r_st_other.ok, "a non-owner pi tab must not see Atlas's peer")

	// Depth 1: Atlas's peer cannot open a peer of its own, even in a registered project.
	r_nested := run_command(Pi_Tab_Open{cwd = proj}, Caller{kind = .Panel, tab_id = peer_tab})
	testing.expect(t, !r_nested.ok, "a peer must not open a nested peer")

	r_close := run_command(Pi_Tab_Close{tab_id = peer_tab}, atlas)
	testing.expectf(t, r_close.ok, "Atlas pi_tab_close failed: %s", r_close.error)

	// A project nested in another: the most specific project owns the peer.
	r_inner := run_command(Pi_Tab_Open{cwd = nested}, atlas)
	testing.expectf(t, r_inner.ok, "open in nested project failed: %s", r_inner.error)
	if s, _ := pi_tab(r_inner.created_id); testing.expect(t, s != nil) do testing.expect_value(t, s.project_id, inner.id)
	_ = run_command(Pi_Tab_Close{tab_id = r_inner.created_id}, atlas)

	// A project pi tab opens a peer in another project's subfolder; relative paths start from its own folder.
	r_sub := run_command(Pi_Tab_Open{cwd = fmt.tprintf("%s/sub", proj)}, owner)
	testing.expectf(t, r_sub.ok, "project tab open in another project failed: %s", r_sub.error)
	if s, _ := pi_tab(r_sub.created_id); testing.expect(t, s != nil) do testing.expect_value(t, s.project_id, target.id)
	_ = run_command(Pi_Tab_Close{tab_id = r_sub.created_id}, owner)
	r_rel := run_command(Pi_Tab_Open{cwd = "."}, owner)
	testing.expectf(t, r_rel.ok, "relative cwd from a project tab failed: %s", r_rel.error)
	if s, _ := pi_tab(r_rel.created_id); testing.expect(t, s != nil) do testing.expect_value(t, s.project_id, owner_proj)
	_ = run_command(Pi_Tab_Close{tab_id = r_rel.created_id}, owner)

	// Still refused for .Panel callers (Atlas and project tabs alike).
	for c in ([]Caller{atlas, owner}) {
		for bad in ([]string{stray, notes, loose, fmt.tprintf("%s/proj/.git", base), base, "/"}) {
			r := run_command(Pi_Tab_Open{cwd = bad}, c)
			testing.expectf(t, !r.ok, "panel %d must not open a peer in %s", c.tab_id, bad)
		}
	}
	r_rel_atlas := run_command(Pi_Tab_Open{cwd = "."}, atlas) // Atlas's own folder
	testing.expect(t, !r_rel_atlas.ok, "Atlas's own folder is no project")

	// A git worktree of a registered project's repository (outside every project folder).
	home := fmt.tprintf("%s/home", base)
	os.make_directory_all(home)
	os.set_env("HOME", home)
	os.set_env("GIT_CONFIG_NOSYSTEM", "1")
	repo := fmt.tprintf("%s/repo", base)
	wt := fmt.tprintf("%s/repo-wt", base)
	os.make_directory_all(repo)
	if !peer_git(repo, "init", "-q") do return // no git here
	_ = os.write_entire_file(fmt.tprintf("%s/a.txt", repo), transmute([]u8)string("a\n"))
	peer_git(repo, "add", ".")
	peer_git(repo, "commit", "-qm", "init")
	if !peer_git(repo, "worktree", "add", "-q", "-b", "feature", wt) do return
	repo_proj := Project{id = new_id(), cwd = strings.clone(repo), label = "repo", group = .Projects}
	append(&state.projects, repo_proj)
	r_wt := run_command(Pi_Tab_Open{cwd = wt}, atlas)
	testing.expectf(t, r_wt.ok, "Atlas open in a worktree of a project failed: %s", r_wt.error)
	if s, _ := pi_tab(r_wt.created_id); testing.expect(t, s != nil) do testing.expect_value(t, s.project_id, repo_proj.id)
	_ = run_command(Pi_Tab_Close{tab_id = r_wt.created_id}, atlas)
	r_wt_git := run_command(Pi_Tab_Open{cwd = fmt.tprintf("%s/.git", repo)}, atlas)
	testing.expect(t, !r_wt_git.ok, "a repository's .git is refused")

	// A linked worktree inside .git (the project's own, or a .git folder outside every project).
	in_git := fmt.tprintf("%s/.git/wt", repo)
	outer_git := fmt.tprintf("%s/outer/.git/repo-wt", base)
	os.make_directory_all(fmt.tprintf("%s/outer/.git", base))
	if testing.expect(t, peer_git(repo, "worktree", "add", "-q", "-b", "in-git", in_git), "worktree in .git") &&
	   testing.expect(t, peer_git(repo, "worktree", "add", "-q", "-b", "outer-git", outer_git), "worktree in an outer .git") {
		for c in ([]Caller{atlas, owner}) do for bad in ([]string{in_git, outer_git}) {
			r := run_command(Pi_Tab_Open{cwd = bad}, c)
			if r.ok do _ = run_command(Pi_Tab_Close{tab_id = r.created_id}, c)
			testing.expectf(t, !r.ok, "panel %d must not open a peer in a worktree inside .git: %s", c.tab_id, bad)
		}
	}

	// A monorepo with only a package registered: its top folder is not the package's worktree.
	mono := fmt.tprintf("%s/mono", base)
	os.make_directory_all(fmt.tprintf("%s/pkg-a", mono))
	if testing.expect(t, peer_git(mono, "init", "-q"), "git init mono") {
		append(&state.projects, Project{id = new_id(), cwd = strings.clone(fmt.tprintf("%s/pkg-a", mono)), label = "pkg-a", group = .Projects})
		r := run_command(Pi_Tab_Open{cwd = mono}, atlas)
		if r.ok do _ = run_command(Pi_Tab_Close{tab_id = r.created_id}, atlas)
		testing.expect(t, !r.ok, "a monorepo's top folder is refused when only a package is registered")
	}

	// Credential and account folders, inside a registered project, registered themselves, or
	// inside a worktree of a project.
	creds := fmt.tprintf("%s/creds", proj)
	cjson := fmt.tprintf("%s/cjson", proj)
	os.make_directory_all(creds)
	os.make_directory_all(cjson)
	_ = os.write_entire_file(fmt.tprintf("%s/.credentials.json", creds), transmute([]u8)string("{}"))
	_ = os.write_entire_file(fmt.tprintf("%s/.claude.json", cjson), transmute([]u8)string("{}"))
	claude_dir := fmt.tprintf("%s/.claude", home)
	agent_dir := strings.clone(pi_agent_dir(), context.temp_allocator)
	for d in ([]string{claude_dir, agent_dir}) {
		os.make_directory_all(d)
		append(&state.projects, Project{id = new_id(), cwd = strings.clone(d), label = "account", group = .Projects})
	}
	// a fresh worktree: claude_marked remembers a folder for a second
	wt_cred := fmt.tprintf("%s/repo-wt-cred", base)
	testing.expect(t, peer_git(repo, "worktree", "add", "-q", "-b", "cred", wt_cred), "worktree with a credential file")
	_ = os.write_entire_file(fmt.tprintf("%s/.claude.json", wt_cred), transmute([]u8)string("{}"))
	for c in ([]Caller{atlas, owner}) do for bad in ([]string{creds, cjson, claude_dir, agent_dir, wt_cred}) {
		r := run_command(Pi_Tab_Open{cwd = bad}, c)
		if r.ok do _ = run_command(Pi_Tab_Close{tab_id = r.created_id}, c)
		testing.expectf(t, !r.ok, "panel %d must not open a peer in a credential folder %s", c.tab_id, bad)
	}

	// HOME itself, even as a (dotfiles) repository holding a registered project.
	os.make_directory_all(fmt.tprintf("%s/code", home))
	if testing.expect(t, peer_git(home, "init", "-q"), "git init HOME") {
		wt_refresh() // HOME was looked up before it held .git
		append(&state.projects, Project{id = new_id(), cwd = strings.clone(fmt.tprintf("%s/code", home)), label = "code", group = .Projects})
		r := run_command(Pi_Tab_Open{cwd = home}, atlas)
		if r.ok do _ = run_command(Pi_Tab_Close{tab_id = r.created_id}, atlas)
		testing.expectf(t, !r.ok, "HOME is refused even as a repository holding a project (%s)", r.error)
	}
}

@(test)
peer_pi_review_round1_fixes :: proc(t: ^testing.T) {
	peer_begin(t)
	defer term_streams_window_gone()

	root := tk_dir(t, "dh-peer-r1")

	_, owner_sess, owner_tab := peer_test_setup_owner(root)
	owner := Caller{kind = .Panel, tab_id = owner_tab}

	attach_stream :: proc(tab_id: u64, req: string) -> u32 {
		obj := make(json.Object, context.temp_allocator)
		obj["tab_id"] = json.Integer(tab_id)
		term_stream_message("term.attach", obj, req)
		for st in term_streams() do if st.tab_id == tab_id do return st.channel
		return 0
	}

	// 1. P1: SGR, X10, urxvt mouse reports and coalesced focus+mouse over .Data do NOT mark user_interacted.
	r_m1 := run_command(Pi_Tab_Open{cwd = root, title = "mouse-only"}, owner)
	testing.expectf(t, r_m1.ok, "open mouse-only peer: %s", r_m1.error)
	peer_m1 := r_m1.created_id
	ch_m1 := attach_stream(peer_m1, "r1-m1")
	testing.expect(t, ch_m1 != 0, "attached stream for mouse-only peer")

	non_input_payloads := [?]string{
		"\x1b[<0;12;34M", // SGR left press
		"\x1b[<0;12;34m", // SGR left release
		"\x1b[<64;10;20M", // SGR wheel up
		"\x1b[<65;10;20M", // SGR wheel down
		"\x1b[<32;12;34m", // SGR drag
		"\x1b[M !\"", // X10 normal mouse (6 bytes)
		"\x1b[32;10;20M", // urxvt press
		"\x1b[96;5;12M", // urxvt wheel
		"\x1b[I\x1b[<0;12;34M\x1b[M !\"\x1b[32;10;20M\x1b[O", // coalesced focus + all mouse kinds
	}
	for payload in non_input_payloads {
		term_stream_frame(cw.Frame{channel = ch_m1, kind = u8(cw.Kind.Data), payload = transmute([]u8)payload})
	}
	r_close_m1 := run_command(Pi_Tab_Close{tab_id = peer_m1}, owner)
	testing.expectf(t, r_close_m1.ok, "mouse/focus reports must not block owner pi_tab_close: %s", r_close_m1.error)

	// Real keystrokes (arrow key, non-urxvt CSI \x1b[1M, mouse + trailing char) DO mark user_interacted.
	real_input_payloads := [?]string{
		"\x1b[A", // arrow up
		"\x1b[1M", // CSI 1 M (not 3-part urxvt mouse)
		"\x1b[<0;12;34Mx", // SGR mouse followed by keystroke 'x'
	}
	for payload, idx in real_input_payloads {
		r_mk := run_command(Pi_Tab_Open{cwd = root, title = fmt.tprintf("key-%d", idx)}, owner)
		testing.expectf(t, r_mk.ok, "open key peer %d: %s", idx, r_mk.error)
		peer_mk := r_mk.created_id
		ch_mk := attach_stream(peer_mk, fmt.tprintf("r1-mk-%d", idx))
		testing.expect(t, ch_mk != 0, "attached stream for key peer")
		term_stream_frame(cw.Frame{channel = ch_mk, kind = u8(cw.Kind.Data), payload = transmute([]u8)payload})
		r_cl_owner := run_command(Pi_Tab_Close{tab_id = peer_mk}, owner)
		testing.expectf(t, !r_cl_owner.ok && strings.contains(r_cl_owner.error, "user typed or prompted"), "real input %q must protect pi_tab_close (got ok=%v err=%q)", payload, r_cl_owner.ok, r_cl_owner.error)
		testing.expect(t, run_command(Pi_Tab_Close{tab_id = peer_mk}, Caller{kind = .UI}).ok, "UI close key peer")
	}

	// 2. P2: Bell & unseen dot stay suppressed on background peers (even after focus/mouse scroll),
	//    and are restored once the user actually types/prompts in the peer tab.
	r_n := run_command(Pi_Tab_Open{cwd = root, title = "notify-peer"}, owner)
	testing.expectf(t, r_n.ok, "open notify peer: %s", r_n.error)
	peer_n := r_n.created_id
	peer_n_s, peer_n_t := pi_tab(peer_n)
	peer_mock_connected[peer_n] = true
	_ = run_command(Pi_Status_Update{tab_id = peer_n, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_n})

	// Focus + mouse scroll, then return to owner so peer is off-screen.
	_ = run_command(Focus_Session{session = peer_n_s.id}, Caller{kind = .UI})
	ch_n := attach_stream(peer_n, "r1-n")
	term_stream_frame(cw.Frame{channel = ch_n, kind = u8(cw.Kind.Data), payload = transmute([]u8)string("\x1b[<64;10;20M")})
	_ = run_command(Focus_Session{session = owner_sess}, Caller{kind = .UI})
	testing.expect(t, peer_pi_suppress_notify(peer_n), "peer_pi_suppress_notify must stay true before real user input")

	notices_before_bg := len(state.notices.items)
	_ = run_command(Pi_Status_Update{tab_id = peer_n, agent = .Working}, Caller{kind = .Panel, tab_id = peer_n})
	_ = run_command(Pi_Status_Update{tab_id = peer_n, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_n})
	testing.expect_value(t, len(state.notices.items), notices_before_bg)
	testing.expect(t, !peer_n_t.unseen, "background peer unseen dot stays suppressed before real user input")
	if len(peer_mock_calls) > 0 {
		_ = run_command(Bridge_Done{request_id = peer_mock_calls[len(peer_mock_calls) - 1].request_id, ok = true}, Caller{kind = .Internal})
	}

	// Real user input -> now off-screen Finished bell AND unseen dot are restored!
	term_stream_frame(cw.Frame{channel = ch_n, kind = u8(cw.Kind.Data), payload = transmute([]u8)string("hi\r")})
	testing.expect(t, !peer_pi_suppress_notify(peer_n), "peer_pi_suppress_notify must become false after real user input")
	notices_before_ui := len(state.notices.items)
	_ = run_command(Pi_Status_Update{tab_id = peer_n, agent = .Working}, Caller{kind = .Panel, tab_id = peer_n})
	_ = run_command(Pi_Status_Update{tab_id = peer_n, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_n})
	testing.expect(t, len(state.notices.items) == notices_before_ui + 1, "Finished bell restored after user input")
	testing.expect(t, peer_n_t.unseen, "unseen dot restored after user input")
	if len(peer_mock_calls) > 0 {
		_ = run_command(Bridge_Done{request_id = peer_mock_calls[len(peer_mock_calls) - 1].request_id, ok = true}, Caller{kind = .Internal})
	}
	testing.expect(t, run_command(Pi_Tab_Close{tab_id = peer_n}, Caller{kind = .UI}).ok, "UI close notify peer")

	// 3. P2: Peer tab switching sessions via /resume or /new (Pi_Session_Update with new pi_session_id)
	//    detaches from coordinator, clears socket_is_peer_tab, notifies owner,
	//    and refuses subsequent pi_tab_status / pi_tab_send / pi_tab_close.
	r_sw := run_command(Pi_Tab_Open{cwd = root, title = "switch-peer"}, owner)
	testing.expectf(t, r_sw.ok, "open switch peer: %s", r_sw.error)
	peer_sw := r_sw.created_id
	peer_sw_s, _ := pi_tab(peer_sw)
	peer_mock_connected[peer_sw] = true
	_ = run_command(Pi_Status_Update{tab_id = peer_sw, agent = .Idle}, Caller{kind = .Panel, tab_id = peer_sw})

	// Same pi_session_id update (normal boot/reload) does NOT detach.
	r_same := run_command(Pi_Session_Update{tab_id = peer_sw, pi_session_id = peer_sw_s.pi_session_id, session_file = ""}, Caller{kind = .Panel, tab_id = peer_sw})
	testing.expect(t, r_same.ok)
	testing.expect(t, socket_is_peer_tab(peer_sw), "same pi_session_id must keep peer attached")
	testing.expect(t, peer_pi_is_owned(peer_sw), "same pi_session_id keeps ownership")

	// Different pi_session_id (/resume or /new) detaches immediately.
	calls_before_sw := len(peer_mock_calls)
	r_diff := run_command(Pi_Session_Update{tab_id = peer_sw, pi_session_id = "resumed-personal-conv-99", session_file = ""}, Caller{kind = .Panel, tab_id = peer_sw})
	testing.expectf(t, r_diff.ok, "peer Pi_Session_Update failed: %s", r_diff.error)
	testing.expect(t, !socket_is_peer_tab(peer_sw), "switched peer must clear socket_is_peer_tab")
	testing.expect(t, !peer_pi_is_owned(peer_sw) && !peer_pi_is_tracked(peer_sw), "switched peer must detach from peer_tabs")

	adopted_sent := false
	for i := calls_before_sw; i < len(peer_mock_calls); i += 1 {
		c := peer_mock_calls[i]
		if c.tab_id == owner_tab && strings.contains(c.body, `"pi.peer_event"`) && strings.contains(c.body, `"state":"adopted"`) {
			adopted_sent = true
		}
	}
	testing.expect(t, adopted_sent, "owner must receive adopted wakeup when peer switches sessions")
	testing.expect(t, !run_command(Pi_Tab_Status{tab_id = peer_sw}, owner).ok, "pi_tab_status must fail after peer switched sessions")
	testing.expect(t, !run_command(Pi_Tab_Send{tab_id = peer_sw, message = "hi"}, owner, request_id = 1201).ok, "pi_tab_send must fail after peer switched sessions")
	testing.expect(t, !run_command(Pi_Tab_Close{tab_id = peer_sw}, owner).ok, "pi_tab_close must fail after peer switched sessions")
}

// A peer starts behind the owner in a subdirectory. Its explicit model wins,
// the project supplies the other choices, and global flags never reach it.
@(test)
peer_pi_project_harness :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	peer_begin(t)
	root, data := tk_dir(t, "peer-root"), tk_dir(t, "peer-data")
	tk_home(t, data)
	ledger_reset(data)
	defer ledger_reset()
	tk_env(t, "DECKHAND_CMD", `printf '%s\n' "$@" > peer-argv`)
	pid, _, tab := peer_test_setup_owner(root)
	sub := fmt.tprintf("%s/sub", root)
	os.make_directory(sub)
	ui := Caller{kind = .UI}
	testing.expect(t, run_command(Set_Harness_Flags{harness = .Pi, flags = "--verbose"}, ui).ok)
	for c in ([]Set_Project_Harness{{pid, .Pi, "model", "project-model", ""}, {pid, .Pi, "thinking", "high", ""}, {pid, .Pi, "flags", "--offline", ""}}) {
		r := run_command(c, ui)
		testing.expect(t, r.ok, r.error)
	}
	r := run_command(Pi_Tab_Open{cwd = sub, model = "role-model"}, {kind = .Panel, tab_id = tab})
	if !testing.expect(t, r.ok, r.error) do return
	testing.expect(t, tk_wait_exited(r.created_id))
	args := hx_read(fmt.tprintf("%s/peer-argv", sub))
	testing.expect(t, strings.contains(args, "--model\nrole-model\n") && strings.contains(args, "--thinking\nhigh\n") && strings.contains(args, "--offline\n"))
	testing.expect(t, !strings.contains(args, "project-model") && !strings.contains(args, "--verbose"))
}

// Lifetime per-owner spawn cap is removed (>32 sequential open/close cycles succeed);
// live concurrency caps are 16 per owner and 32 global.
@(test)
peer_pi_no_lifetime_cap_and_live_concurrency_caps :: proc(t: ^testing.T) {
	peer_begin(t)
	root := tk_dir(t, "dh-peer-caps")
	_, _, owner1_tab := peer_test_setup_owner(root)
	owner1 := Caller{kind = .Panel, tab_id = owner1_tab}

	// Second owner tab in the same project to verify global cap (32) across owners.
	p_id := state.projects[0].id
	tab2 := Tab{id = new_id(), kind = Pi_Tab{}, title = "pi2", status = .Running, agent = .Idle}
	s2 := Open_Session{id = new_id(), pi_session_id = strings.clone("owner-conv-2"), project_id = p_id, cwd = strings.clone(root), active_tab = tab2.id}
	append(&s2.tabs, tab2)
	session_panes_init(&s2)
	append(&state.open_sessions, s2)
	peer_mock_connected[tab2.id] = true
	owner2 := Caller{kind = .Panel, tab_id = tab2.id}

	// Third owner tab to verify 33rd live peer hits global cap of 32.
	tab3 := Tab{id = new_id(), kind = Pi_Tab{}, title = "pi3", status = .Running, agent = .Idle}
	s3 := Open_Session{id = new_id(), pi_session_id = strings.clone("owner-conv-3"), project_id = p_id, cwd = strings.clone(root), active_tab = tab3.id}
	append(&s3.tabs, tab3)
	session_panes_init(&s3)
	append(&state.open_sessions, s3)
	peer_mock_connected[tab3.id] = true
	owner3 := Caller{kind = .Panel, tab_id = tab3.id}

	// 1. Sequential open + close past the old 32 lifetime cap (35 spawns) succeeds.
	for i in 0 ..< 35 {
		r := run_command(Pi_Tab_Open{cwd = root}, owner1)
		if !testing.expectf(t, r.ok, "sequential spawn %d failed: %s", i, r.error) do return
		rc := run_command(Pi_Tab_Close{tab_id = r.created_id}, owner1)
		if !testing.expectf(t, rc.ok, "sequential close %d failed: %s", i, rc.error) do return
	}

	// 2. Live per-owner cap is 16 (17th simultaneous live peer fails).
	live1: [PEER_PI_TABS_PER_OWNER_MAX]u64
	for i in 0 ..< PEER_PI_TABS_PER_OWNER_MAX {
		r := run_command(Pi_Tab_Open{cwd = root}, owner1)
		if !testing.expectf(t, r.ok, "owner1 live %d failed: %s", i, r.error) do return
		live1[i] = r.created_id
	}
	r_own_over := run_command(Pi_Tab_Open{cwd = root}, owner1)
	testing.expect(t, !r_own_over.ok && strings.contains(r_own_over.error, "max 16"), r_own_over.error)

	// 3. Live global cap is 32 (owner2 opens 16 more -> 32 total; owner3's 33rd fails).
	live2: [PEER_PI_TABS_PER_OWNER_MAX]u64
	for i in 0 ..< PEER_PI_TABS_PER_OWNER_MAX {
		r := run_command(Pi_Tab_Open{cwd = root}, owner2)
		if !testing.expectf(t, r.ok, "owner2 live %d failed: %s", i, r.error) do return
		live2[i] = r.created_id
	}
	r_glob_over := run_command(Pi_Tab_Open{cwd = root}, owner3)
	testing.expect(t, !r_glob_over.ok && strings.contains(r_glob_over.error, "max 32"), r_glob_over.error)

	for tid in live1 do _ = run_command(Pi_Tab_Close{tab_id = tid}, owner1)
	for tid in live2 do _ = run_command(Pi_Tab_Close{tab_id = tid}, owner2)
}
