package core

// Restart session (restart_session, Button.Restart_Session, sidebar/File menu/palette):
// stops an open session's agent process, waits for its PID to exit, and respawns a fresh process
// on the same conversation while keeping other tabs and split panes intact.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:testing"
import "core:time"

@(private = "file")
RS_UI :: Caller{kind = .UI}

@(private = "file")
rs_reset :: proc() -> runtime.Allocator {
	context.allocator = tk_reset()
	state.layout.left_open = true
	dead_tab_reset()
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	os.set_env("DECKHAND_CLAUDE_CMD", "sleep 30")
	os.set_env("DECKHAND_CODEX_CMD", "sleep 30")
	os.set_env("DECKHAND_AGY_CMD", "sleep 30")
	if wd, err := os.get_working_directory(context.temp_allocator); err == nil {
		os.set_env("DECKHAND_CLAUDE_PLUGIN", fmt.tprintf("%s/integrations/claude-code", wd))
	}
	harness_cli_override = "/tmp/fake-deckhand-cli"
	codex_login_set(.Signed_In) // never asks (a stand-in would only sleep)
	return runtime.heap_allocator()
}

@(private = "file")
rs_done :: proc() {
	inbox_drain()
	for _, t in terms do reader_stop_and_close(t)
	dead_tab_reset()
	harness_cli_override = ""
	codex_login_set(.Unknown)
	harness_installed_probe[.Claude] = nil
	harness_installed_probe[.Codex] = nil
	harness_installed_probe[.Agy] = nil
	os.set_env("DECKHAND_CMD", "sleep 30")
}

@(private = "file")
rs_home :: proc() -> (project: u64, session_file: string) {
	raw := fmt.tprintf("%s/deckhand-rs-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	os.make_directory_all(raw)
	home := fs_real(raw, context.allocator)
	dir, _ := filepath.join({home, ".pi", "agent", "sessions", "--tmp--"}, context.temp_allocator)
	os.make_directory_all(dir)
	os.make_directory_all(fmt.tprintf("%s/.claude", home))
	os.make_directory_all(fmt.tprintf("%s/.codex", home))
	sf := fmt.aprintf("%s/2026-10-30T10-00-00-000Z_rrrr-1.jsonl", dir)
	header := `{"type":"session","version":3,"id":"rrrr-1","cwd":"/tmp"}` + "\n"
	_ = os.write_entire_file(sf, transmute([]u8)header)
	os.set_env("HOME", home)
	os.unset_env("CLAUDE_CONFIG_DIR")
	claude_accounts_refresh()
	rescan_now()
	for p in state.projects do if p.cwd == "/tmp" do return p.id, sf
	return 0, sf
}

@(private = "file")
rs_wait_running :: proc(tab_id: u64) -> bool {
	for _ in 0 ..< 500 {
		pump_all()
		pty_reap()
		dead_tab_tick()
		if _, tab, _ := find_tab(tab_id); tab != nil && tab.status == .Running && !restart_waiting(tab_id) do return true
		time.sleep(10 * time.Millisecond)
	}
	return false
}

@(test)
restart_session_idle_pi_immediate_and_preserves_tabs :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = rs_reset()
	defer rs_done()
	pid, _ := rs_home()
	r := run_command(Open_Session_Cmd{project_id = pid, pi_session_id = "rrrr-1"}, RS_UI)
	if !testing.expect(t, r.ok, r.error) do return
	sid := r.created_id

	// Add a shell tab and split a pane to verify they stay intact across restart.
	sh := run_command(New_Shell_Tab{session = sid}, RS_UI)
	testing.expect(t, sh.ok, sh.error)
	sp := run_command(Split_Pane{direction = .Right}, RS_UI)
	testing.expect(t, sp.ok, sp.error)

	s := find_session(sid)
	pi_tab := session_pi_tab(s)
	testing.expect(t, pi_tab != nil)
	tab_count_before := len(s.tabs)
	pane_count_before := len(s.panes)
	old_pid := term_of(pi_tab.id).pty.pid

	// Mark pi idle and outdated/stale so we verify reload state clears on restart.
	pi_tab.agent = .Idle
	pi_tab.reload.stale = true
	pi_tab.reload.version = strings.clone("0.1.0")
	state.reload.pi_version = strings.clone("0.2.0")

	rr := run_command(Restart_Session{session = sid}, RS_UI)
	testing.expect(t, rr.ok, rr.error)
	testing.expect_value(t, rr.created_id, pi_tab.id)
	testing.expect_value(t, len(state.pending_confirmations), 0)
	testing.expect(t, rs_wait_running(pi_tab.id), "pi restarted and is running")

	s = find_session(sid)
	pi_tab = session_pi_tab(s)
	testing.expect_value(t, len(s.tabs), tab_count_before)
	testing.expect_value(t, len(s.panes), pane_count_before)
	testing.expect(t, term_of(pi_tab.id) != nil && term_of(pi_tab.id).pty.pid != old_pid, "fresh process spawned")
	testing.expect(t, !pi_tab.reload.stale, "stale cleared")
	testing.expect_value(t, pi_tab.reload.version, "0.2.0")
	testing.expect_value(t, pi_tab.reload.note, "")
}

@(test)
restart_session_busy_and_blocked_pi_confirms :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = rs_reset()
	defer rs_done()
	pid, _ := rs_home()
	r := run_command(Open_Session_Cmd{project_id = pid, pi_session_id = "rrrr-1"}, RS_UI)
	if !testing.expect(t, r.ok, r.error) do return
	sid := r.created_id
	s := find_session(sid)
	pi_tab := session_pi_tab(s)

	// 1. Working -> asks for Session_Restart confirmation, proceeds once confirmed.
	pi_tab.agent = .Working
	r1 := run_command(Restart_Session{session = sid}, RS_UI)
	testing.expect(t, !r1.ok && r1.error == "needs_confirmation", r1.error)
	testing.expect(t, strings.contains(r1.confirm_summary, "working"), r1.confirm_summary)
	testing.expect_value(t, len(state.pending_confirmations), 1)
	testing.expect_value(t, state.pending_confirmations[0].class, Command_Class.Session_Restart)

	r2 := run_command(Restart_Session{session = sid, confirm = r1.confirm_token}, RS_UI)
	testing.expect(t, r2.ok, r2.error)
	testing.expect(t, rs_wait_running(pi_tab.id), "restarted after confirm")

	// 2. Waiting -> asks for confirmation.
	pi_tab = session_pi_tab(find_session(sid))
	pi_tab.agent = .Idle
	pi_tab.waiting = true
	r3 := run_command(Restart_Session{session = sid}, RS_UI)
	testing.expect(t, !r3.ok && r3.error == "needs_confirmation", r3.error)
	testing.expect(t, strings.contains(r3.confirm_summary, "waiting"), r3.confirm_summary)
	run_command(Cancel_Confirmation{token = r3.confirm_token}, RS_UI)

	// 3. Blockers -> asks for confirmation naming them, proceeds once confirmed.
	pi_tab.waiting = false
	append(&pi_tab.blockers, strings.clone("shell sh1: npm test"))
	r4 := run_command(Restart_Session{session = sid}, RS_UI)
	testing.expect(t, !r4.ok && r4.error == "needs_confirmation", r4.error)
	testing.expect(t, strings.contains(r4.confirm_summary, "npm test"), r4.confirm_summary)
	r5 := run_command(Restart_Session{session = sid, confirm = r4.confirm_token}, RS_UI)
	testing.expect(t, r5.ok, r5.error)
	testing.expect(t, rs_wait_running(pi_tab.id), "restarted after blocker confirm")
}

@(test)
restart_session_unsaved_pi_vs_atlas_home :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = rs_reset()
	defer rs_done()
	pid, _ := rs_home()

	// Brand-new pi chat with no session_file yet -> asks for confirmation warning fresh conversation.
	r := run_command(New_Chat{project_id = pid}, RS_UI)
	if !testing.expect(t, r.ok, r.error) do return
	sid := r.created_id
	s := find_session(sid)
	pi_tab := session_pi_tab(s)
	pi_tab.agent = .Idle
	testing.expect_value(t, s.session_file, "")

	r1 := run_command(Restart_Session{session = sid}, RS_UI)
	testing.expect(t, !r1.ok && r1.error == "needs_confirmation", r1.error)
	testing.expect(t, strings.contains(r1.confirm_summary, "fresh conversation"), r1.confirm_summary)
	r2 := run_command(Restart_Session{session = sid, confirm = r1.confirm_token}, RS_UI)
	testing.expect(t, r2.ok, r2.error)
	testing.expect(t, rs_wait_running(pi_tab.id), "restarted unsaved chat after confirm")

	// Home (Atlas) session with empty session_file restarts immediately when idle (no confirmation).
	old_root := home_root
	data_dir := fmt.aprintf("%s/deckhand-rs-home-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	os.make_directory_all(data_dir)
	home_root = data_dir
	defer home_root = old_root
	hr := run_command(Start_Home{}, RS_UI)
	if !testing.expect(t, hr.ok, hr.error) do return
	hs := home_session()
	testing.expect(t, hs != nil && hs.home)
	htab := session_pi_tab(hs)
	htab.agent = .Idle
	r3 := run_command(Restart_Session{session = hs.id}, RS_UI)
	testing.expect(t, r3.ok, r3.error)
	testing.expect_value(t, len(state.pending_confirmations), 0)
	testing.expect(t, rs_wait_running(htab.id), "Atlas restarted immediately")
}

@(test)
restart_session_exited_pi_immediate :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = rs_reset()
	defer rs_done()
	pid, _ := rs_home()
	os.set_env("DECKHAND_CMD", "exit 0")
	r := run_command(Open_Session_Cmd{project_id = pid, pi_session_id = "rrrr-1"}, RS_UI)
	if !testing.expect(t, r.ok, r.error) do return
	sid := r.created_id
	tab_id := session_pi_tab(find_session(sid)).id
	testing.expect(t, tk_wait_exited(tab_id), "pi exited")

	os.set_env("DECKHAND_CMD", "sleep 30")
	rr := run_command(Restart_Session{session = sid}, RS_UI)
	testing.expect(t, rr.ok, rr.error)
	testing.expect_value(t, len(state.pending_confirmations), 0)
	testing.expect(t, rs_wait_running(tab_id), "exited pi restarted immediately")
}

@(test)
restart_session_claude_codex_agy :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = rs_reset()
	defer rs_done()
	pid, _ := rs_home()
	harness_installed_probe[.Claude] = proc() -> bool {return true}
	harness_installed_probe[.Codex] = proc() -> bool {return true}
	harness_installed_probe[.Agy] = proc() -> bool {return true}

	// Claude session: no session_id yet -> confirms.
	rc := run_command(New_Claude_Session{project_id = pid, harness = .Claude}, RS_UI)
	if !testing.expect(t, rc.ok, rc.error) do return
	csid := rc.created_id
	cs := find_session(csid)
	ctab := &cs.tabs[0]
	r_noid := run_command(Restart_Session{session = csid}, RS_UI)
	testing.expect(t, !r_noid.ok && r_noid.error == "needs_confirmation", r_noid.error)
	testing.expect(t, strings.contains(r_noid.confirm_summary, "fresh conversation"), r_noid.confirm_summary)
	run_command(Cancel_Confirmation{token = r_noid.confirm_token}, RS_UI)

	// Give it a session_id and idle turn -> immediate 1-click restart!
	ct := &ctab.kind.(Agent_Tab)
	ct.session_id = strings.clone("11111111-1111-4111-8111-111111111111")
	ct.turn = .Idle
	r_idle := run_command(Restart_Session{session = csid}, RS_UI)
	testing.expect(t, r_idle.ok, r_idle.error)
	testing.expect_value(t, len(state.pending_confirmations), 0)
	testing.expect(t, rs_wait_running(ctab.id), "idle Claude restarted immediately")

	// Busy Claude tab -> confirms and restarts once confirmed.
	cs = find_session(csid)
	ctab = &cs.tabs[0]
	ct = &ctab.kind.(Agent_Tab)
	ct.turn = .Working
	r_busy := run_command(Restart_Session{session = csid}, RS_UI)
	testing.expect(t, !r_busy.ok && r_busy.error == "needs_confirmation", r_busy.error)
	testing.expect(t, strings.contains(r_busy.confirm_summary, "working"), r_busy.confirm_summary)
	r_busy2 := run_command(Restart_Session{session = csid, confirm = r_busy.confirm_token}, RS_UI)
	testing.expect(t, r_busy2.ok, r_busy2.error)
	testing.expect(t, rs_wait_running(ctab.id), "busy Claude restarted after confirm")

	// Codex session: idle with session_id -> immediate restart.
	rx := run_command(New_Claude_Session{project_id = pid, harness = .Codex}, RS_UI)
	if !testing.expect(t, rx.ok, rx.error) do return
	xs := find_session(rx.created_id)
	xtab := &xs.tabs[0]
	xt := &xtab.kind.(Agent_Tab)
	xt.session_id = strings.clone("22222222-2222-4222-8222-222222222222")
	xt.turn = .Idle
	r_codex := run_command(Restart_Session{session = xs.id}, RS_UI)
	testing.expect(t, r_codex.ok, r_codex.error)
	testing.expect_value(t, len(state.pending_confirmations), 0)
	testing.expect(t, rs_wait_running(xtab.id), "idle Codex restarted immediately")

	// Antigravity session: no session_id -> confirms (fresh conversation).
	ra := run_command(New_Claude_Session{project_id = pid, harness = .Agy}, RS_UI)
	if !testing.expect(t, ra.ok, ra.error) do return
	r_agy := run_command(Restart_Session{session = ra.created_id}, RS_UI)
	testing.expect(t, !r_agy.ok && r_agy.error == "needs_confirmation", r_agy.error)
	testing.expect(t, strings.contains(r_agy.confirm_summary, "Antigravity"), r_agy.confirm_summary)
	testing.expect(t, strings.contains(r_agy.confirm_summary, "fresh conversation"), r_agy.confirm_summary)
	run_command(Cancel_Confirmation{token = r_agy.confirm_token}, RS_UI)
}

@(test)
restart_session_files_session_duplicate_and_close_cleanup :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = rs_reset()
	defer rs_done()
	pid, _ := rs_home()

	// Pure Files session has no agent tab: not offered, command fails.
	fs := Open_Session{id = 99901, project_id = pid, cwd = strings.clone("/tmp"), agent = .Files}
	append(&state.open_sessions, fs)
	testing.expect(t, !restart_session_offered(&state.open_sessions[0]), "Files session not offered")
	rf := run_command(Restart_Session{session = fs.id}, RS_UI)
	testing.expect(t, !rf.ok, "Files session refused")

	// Open a pi session; test duplicate restart while restart_waiting.
	r := run_command(Open_Session_Cmd{project_id = pid, pi_session_id = "rrrr-1"}, RS_UI)
	if !testing.expect(t, r.ok, r.error) do return
	sid := r.created_id
	s := find_session(sid)
	pi_tab := session_pi_tab(s)
	append(&restart_waits, Restart_Wait{tab = pi_tab.id, pid = 1, since = time.tick_now()})
	testing.expect(t, !restart_session_offered(s), "not offered while restart_waiting")
	rdup := run_command(Restart_Session{session = sid}, RS_UI)
	testing.expect(t, !rdup.ok && strings.contains(rdup.error, "already restarting"), rdup.error)
	dead_tab_reset()

	// Park a Restart_Session confirmation using session = 0 (current session), then close_session cancels it.
	pi_tab.agent = .Working
	rc := run_command(Restart_Session{}, RS_UI)
	testing.expect(t, !rc.ok && rc.error == "needs_confirmation", rc.error)
	testing.expect_value(t, len(state.pending_confirmations), 1)
	rclose := run_command(Close_Session{session = sid}, RS_UI)
	if !rclose.ok && rclose.error == "needs_confirmation" {
		rclose = run_command(Close_Session{session = sid, confirm = rclose.confirm_token}, RS_UI)
	}
	testing.expect(t, rclose.ok, rclose.error)
	testing.expect_value(t, len(state.pending_confirmations), 0)
}

@(test)
restart_session_unknown_pi_confirms :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = rs_reset()
	defer rs_done()
	pid, _ := rs_home()
	r := run_command(Open_Session_Cmd{project_id = pid, pi_session_id = "rrrr-1"}, RS_UI)
	if !testing.expect(t, r.ok, r.error) do return
	sid := r.created_id
	s := find_session(sid)
	pi_tab := session_pi_tab(s)
	testing.expect(t, s.session_file != "", "has saved session file")
	pi_tab.agent = .Unknown

	r1 := run_command(Restart_Session{session = sid}, RS_UI)
	testing.expect(t, !r1.ok && r1.error == "needs_confirmation", r1.error)
	testing.expect(t, strings.contains(r1.confirm_summary, "can't tell whether it is working"), r1.confirm_summary)
	testing.expect_value(t, len(state.pending_confirmations), 1)

	r2 := run_command(Restart_Session{session = sid, confirm = r1.confirm_token}, RS_UI)
	testing.expect(t, r2.ok, r2.error)
	testing.expect(t, rs_wait_running(pi_tab.id), "unknown pi restarted after confirm")
}

@(test)
restart_session_tab_bound_confirmation :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = rs_reset()
	defer rs_done()
	pid, _ := rs_home()
	harness_installed_probe[.Claude] = proc() -> bool {return true}

	// Open a pi session and add a busy Claude side tab (which becomes active).
	r := run_command(Open_Session_Cmd{project_id = pid, pi_session_id = "rrrr-1"}, RS_UI)
	if !testing.expect(t, r.ok, r.error) do return
	sid := r.created_id
	rc := run_command(New_Claude_Tab{session = sid, harness = .Claude}, RS_UI)
	if !testing.expect(t, rc.ok, rc.error) do return
	claude_id := rc.created_id

	s := find_session(sid)
	pi_tab := session_pi_tab(s)
	pi_id := pi_tab.id
	_, claude_tab, _ := find_tab(claude_id)
	testing.expect(t, claude_tab != nil)
	ct := &claude_tab.kind.(Agent_Tab)
	ct.session_id = strings.clone("33333333-3333-4333-8333-333333333333")
	ct.turn = .Working
	s.active_tab = claude_id

	old_pi_pid := term_of(pi_id).pty.pid
	old_claude_pid := term_of(claude_id).pty.pid

	// Trigger restart while Claude side tab is active -> parks confirmation bound to Claude tab_id.
	r1 := run_command(Restart_Session{session = sid}, RS_UI)
	testing.expect(t, !r1.ok && r1.error == "needs_confirmation", r1.error)
	testing.expect(t, strings.contains(r1.confirm_summary, "Claude"), r1.confirm_summary)
	testing.expect_value(t, len(state.pending_confirmations), 1)
	parked := state.pending_confirmations[0].command.(Restart_Session)
	testing.expect_value(t, parked.session, sid)
	testing.expect_value(t, parked.tab_id, claude_id)

	// Switch focus to the pi tab (also busy). Calling Restart_Session now must NOT collide
	// with the Claude tab's pending confirmation.
	ft := run_command(Focus_Tab{tab_id = pi_id}, RS_UI)
	testing.expect(t, ft.ok, ft.error)
	pi_tab = session_pi_tab(find_session(sid))
	pi_tab.agent = .Working
	r_pi := run_command(Restart_Session{session = sid}, RS_UI)
	testing.expect(t, !r_pi.ok && r_pi.error == "needs_confirmation", r_pi.error)
	testing.expect_value(t, len(state.pending_confirmations), 2)
	testing.expect(t, r_pi.confirm_token != r1.confirm_token, "distinct confirmations for distinct tabs")
	run_command(Cancel_Confirmation{token = r_pi.confirm_token}, RS_UI)
	testing.expect_value(t, len(state.pending_confirmations), 1)

	// Confirm the parked Claude confirmation while pi is still active: ONLY Claude restarts.
	parked = state.pending_confirmations[0].command.(Restart_Session)
	parked.confirm = r1.confirm_token
	r2 := run_command(parked, RS_UI)
	testing.expect(t, r2.ok, r2.error)
	testing.expect_value(t, r2.created_id, claude_id)
	testing.expect(t, rs_wait_running(claude_id), "Claude tab restarted")
	testing.expect_value(t, term_of(pi_id).pty.pid, old_pi_pid)
	testing.expect(t, term_of(claude_id).pty.pid != old_claude_pid, "Claude got a fresh process")

	// Explicit tab_id fails closed if missing from the session or not an agent tab (e.g. shell tab).
	sh := run_command(New_Shell_Tab{session = sid}, RS_UI)
	testing.expect(t, sh.ok, sh.error)
	r_missing := run_command(Restart_Session{session = sid, tab_id = 999999}, RS_UI)
	testing.expect(t, !r_missing.ok, "missing tab_id refused")
	r_shell := run_command(Restart_Session{session = sid, tab_id = sh.created_id}, RS_UI)
	testing.expect(t, !r_shell.ok, "shell tab_id refused")

	// Closing/forgetting the Claude tab dismisses its pending confirmation.
	ft2 := run_command(Focus_Tab{tab_id = claude_id}, RS_UI)
	testing.expect(t, ft2.ok, ft2.error)
	_, claude_tab, _ = find_tab(claude_id)
	ct = &claude_tab.kind.(Agent_Tab)
	ct.turn = .Working
	r3 := run_command(Restart_Session{session = sid}, RS_UI)
	testing.expect(t, !r3.ok && r3.error == "needs_confirmation", r3.error)
	testing.expect_value(t, len(state.pending_confirmations), 1)
	forget_confirmations_for(claude_id)
	testing.expect_value(t, len(state.pending_confirmations), 0)
}
