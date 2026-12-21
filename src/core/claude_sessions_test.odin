package core

// Claude-only sessions and Claude rows in the left column (claude.odin, sidebar.odin; docs/CLAUDE-TABS.md
// §1, §4), and Deckhand without Claude Code installed. Same rules as core_test.odin: shared global
// State, one thread, harmless processes (`sleep` or a shell line standing in for claude).

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

@(private = "file")
CS_UI :: Caller{kind = .UI}
@(private = "file")
CS_SCRIPT :: Caller{kind = .Script}
@(private = "file")
CS_CONTROL :: Caller{kind = .Control}

@(private = "file")
cs_reset :: proc() -> runtime.Allocator {
	context.allocator = tk_reset()
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	os.set_env("DECKHAND_CLAUDE_CMD", "sleep 30")
	wd, _ := os.get_working_directory(context.temp_allocator)
	os.set_env("DECKHAND_CLAUDE_PLUGIN", fmt.tprintf("%s/integrations/claude-code", wd))
	harness_found[.Claude] = .Yes // the tests' stand-in for claude is installed (detection: claude_detection)
	return runtime.heap_allocator()
}

// not "deckhand-": its e-c-n-d plus an s in TMPDIR's random part made the "secnd" filter
// below match every row by its path (claude_session_rows, a flake after the rename; the
// rest of the path could still match, so that test names its project)
@(private = "file")
cs_dir :: proc(tag: string) -> string {return tk_temp("dhx-cs", tag)}

@(private = "file")
cs_project :: proc(tag: string) -> (dir: string, pid: u64) {
	dir = cs_dir(tag)
	pid = run_command(Add_Project{cwd = dir}, CS_UI).created_id
	return
}

// A Claude-only session with its Claude session id reported and a first prompt (its title).
@(private = "file")
cs_claude_session :: proc(t: ^testing.T, pid: u64, sid, title: string, caller := CS_UI) -> (sess: u64, tab: u64) {
	r := run_command(New_Claude_Session{project_id = pid, harness = .Claude}, caller)
	testing.expect(t, r.ok, r.error)
	sess = r.created_id
	s := find_session(sess)
	if s == nil || len(s.tabs) == 0 do return
	tab = s.tabs[0].id
	testing.expect(t, run_command(Claude_Session_Report{tab_id = tab, session_id = sid, source = "startup"}, CS_SCRIPT).ok)
	if title != "" do run_command(Claude_Turn_Report{tab_id = tab, state = "submitted", title = title}, CS_SCRIPT)
	run_command(Claude_Turn_Report{tab_id = tab, state = "idle"}, CS_SCRIPT)
	return
}

@(private = "file")
cs_row_ids :: proc() -> string {
	b := strings.builder_make(context.temp_allocator)
	for r, i in sidebar_sessions(.Sessions) {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, session_label(r.session^))
		if r.session.claude do strings.write_string(&b, "(c)")
	}
	return strings.to_string(b)
}

@(private = "file")
cs_wait_file :: proc(path: string) -> string {
	for _ in 0 ..< 200 {
		if data, err := os.read_entire_file(path, context.temp_allocator); err == nil && len(data) > 0 do return string(data)
		time.sleep(20 * time.Millisecond)
	}
	return ""
}

// A new Claude session: an open session whose main tab is a Claude tab (no pi tab), on screen for
// the user, behind for an agent (and without flags); the main tab closes only with its session.
@(test)
claude_session_new :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = cs_reset()
	dir, pid := cs_project("new")
	r := run_command(New_Claude_Session{project_id = pid, args = {"--model", "opus"}, harness = .Claude}, CS_UI)
	testing.expect(t, r.ok, r.error)
	s := find_session(r.created_id)
	testing.expect(t, s != nil)
	testing.expect_value(t, s.agent, Session_Agent.Claude)
	testing.expect_value(t, len(s.tabs), 1)
	ct, is := s.tabs[0].kind.(Agent_Tab)
	testing.expect(t, is && len(ct.args) == 2)
	testing.expect(t, session_pi_tab(s) == nil, "no pi tab")
	testing.expect_value(t, state.current_session, s.id)
	testing.expect_value(t, s.cwd, dir)
	testing.expect_value(t, s.project_id, pid)
	main := s.tabs[0].id
	testing.expect(t, strings.contains(run_command(Close_Tab{tab_id = main}, CS_UI).error, "cannot be closed"), "the main tab goes with its session")
	// its Claude session id is the session's key (pins, rows, status)
	sid := "c1c1c1c1-0000-4000-8000-000000000001"
	run_command(Claude_Session_Report{tab_id = main, session_id = sid}, CS_SCRIPT)
	testing.expect_value(t, find_session(r.created_id).pi_session_id, sid)
	testing.expect_value(t, open_session_title(find_session(r.created_id)), "Untitled Claude session")
	run_command(Claude_Turn_Report{tab_id = main, state = "submitted", title = "write the parser"}, CS_SCRIPT)
	testing.expect_value(t, open_session_title(find_session(r.created_id)), "write the parser")
	// other tabs open beside it, as in a pi session
	testing.expect(t, run_command(New_Shell_Tab{session = r.created_id}, CS_UI).ok)
	// an agent's: behind the user's view, and the user's flags only
	testing.expect_value(t, run_command(New_Claude_Session{project_id = pid, args = {"--verbose"}, harness = .Claude}, CS_CONTROL).error, "only the user sets Claude Code's flags")
	r2 := run_command(New_Claude_Session{project_id = pid, harness = .Claude}, CS_CONTROL)
	testing.expect(t, r2.ok, r2.error)
	testing.expect_value(t, state.current_session, r.created_id)
	testing.expect_value(t, run_command(New_Claude_Session{project_id = 99999, harness = .Claude}, CS_UI).error, "no such project")
	// a cwd outside the project is refused
	testing.expect(t, !run_command(New_Claude_Session{project_id = pid, cwd = "/", harness = .Claude}, CS_UI).ok)
	// the snapshot says what kind of session it is
	js := state_json()
	testing.expect(t, strings.contains(js, `"agent":"claude"`), js)
	testing.expect(t, strings.contains(js, `"claude_installed":true`), "Atlas learns whether it can start Claude")
	// closing it stops its tabs
	run_command(Claude_Turn_Report{tab_id = main, state = "idle"}, CS_SCRIPT)
	r3 := run_command(Close_Session{session = r.created_id}, CS_UI)
	testing.expect(t, r3.ok || r3.error == "needs_confirmation", r3.error)
}

// A project's Claude sessions are rows in its session list, from Deckhand's own history: titles,
// a Claude flag, never another project's; an open one is not listed twice.
@(test)
claude_session_rows :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = cs_reset()
	_, pid := cs_project("rows")
	// a name of its own: an unnamed project's label is its whole path, and the "secnd" filter
	// below fuzzy-matched TMPDIR's random part on CI (s-e-c-n-d scattered), so the project
	// matched and every row showed (a flake, #116)
	testing.expect(t, run_command(Rename_Project{project_id = pid, name = "rows"}, CS_UI).ok)
	_, other := cs_project("rows-other")
	cs_claude_session(t, other, "c2c2c2c2-0000-4000-8000-000000000009", "elsewhere")
	run_command(Select_Project{project_id = pid}, CS_UI)
	sess, _ := cs_claude_session(t, pid, "c2c2c2c2-0000-4000-8000-000000000001", "first claude")
	testing.expect_value(t, cs_row_ids(), "first claude(c)")
	r := run_command(Close_Session{session = sess}, CS_UI)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, cs_row_ids(), "first claude(c)") // closed: still listed (the history)
	cs_claude_session(t, pid, "c2c2c2c2-0000-4000-8000-000000000002", "second claude")
	testing.expect_value(t, len(sidebar_sessions(.Sessions)), 2)
	// a Claude tab inside a pi session is listed too: its row focuses that tab
	pi := run_command(New_Chat{project_id = pid}, CS_UI).created_id
	tab := run_command(New_Claude_Tab{session = pi, harness = .Claude}, CS_UI).created_id
	run_command(Claude_Session_Report{tab_id = tab, session_id = "c2c2c2c2-0000-4000-8000-000000000003"}, CS_SCRIPT)
	rows := cs_row_ids()
	testing.expect(t, strings.contains(rows, "first claude(c)") && strings.contains(rows, "second claude(c)"), rows)
	// the filter matches titles
	run_command(Set_Filter{text = "secnd"}, CS_UI)
	testing.expect_value(t, cs_row_ids(), "second claude(c)")
	run_command(Set_Filter{text = ""}, CS_UI)
	// rename: a Deckhand title of the user's
	testing.expect(t, run_command(Claude_Rename{claude_session_id = "c2c2c2c2-0000-4000-8000-000000000001", title = "  parser work\n"}, CS_UI).ok)
	testing.expect(t, strings.contains(cs_row_ids(), "parser work(c)"), cs_row_ids())
	rec, _ := agent_record("c2c2c2c2-0000-4000-8000-000000000001")
	testing.expect_value(t, rec.title, "parser work")
	testing.expect(t, !run_command(Claude_Rename{claude_session_id = "nope", title = "x"}, CS_UI).ok)
	testing.expect(t, !strings.contains(command_json(Claude_Rename{claude_session_id = "x", title = "secret"}, redact = true), "secret"), "titles never logged")
}

// Pin and hide work for Claude rows as for pi rows (by id); the quick filters and the attention
// sort see an open Claude session's status like a pi session's.
@(test)
claude_session_pin_hide_filters :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = cs_reset()
	_, pid := cs_project("pin")
	a := "c3c3c3c3-0000-4000-8000-00000000000a"
	b := "c3c3c3c3-0000-4000-8000-00000000000b"
	sa, _ := cs_claude_session(t, pid, a, "alpha")
	run_command(Close_Session{session = sa}, CS_UI)
	sb, tb := cs_claude_session(t, pid, b, "beta")
	pisess := run_command(New_Chat{project_id = pid}, CS_UI).created_id
	_ = pisess
	run_command(Set_Sort{section = .Sessions, by = .Name}, CS_UI)
	// pin
	testing.expect(t, run_command(Set_Pinned{pi_session_id = b, pinned = true}, CS_UI).ok)
	rows := sidebar_sessions(.Sessions)
	testing.expect(t, len(rows) > 0 && rows[0].session.id == b && rows[0].pin == 0, "pinned on top")
	run_command(Set_Pinned{pi_session_id = b, pinned = false}, CS_UI)
	// hide (and show hidden)
	testing.expect(t, run_command(Set_Hidden{pi_session_id = a, hidden = true}, CS_UI).ok)
	testing.expect(t, !strings.contains(cs_row_ids(), "alpha"), cs_row_ids())
	run_command(Set_Filter{show_hidden = true}, CS_UI)
	testing.expect(t, strings.contains(cs_row_ids(), "alpha"))
	run_command(Set_Filter{show_hidden = false}, CS_UI)
	run_command(Set_Hidden{pi_session_id = a, hidden = false}, CS_UI)
	// status: the open Claude session works (OSC 7501), the closed one does not
	s := find_session(sb)
	_, tab, _ := find_tab(tb)
	tab.prog.state = .Working
	testing.expect_value(t, session_status(b), Row_Status.Running)
	testing.expect_value(t, session_status(a), Row_Status.None)
	run_command(Set_Filter{running = true}, CS_UI)
	testing.expect_value(t, cs_row_ids(), "beta(c)")
	testing.expect(t, len(sidebar_open()) == 1 && sidebar_open()[0].id == s.id, "the Open group too")
	run_command(Set_Filter{running = false}, CS_UI)
	// attention: a Claude session that waits for the user comes before the pi session and the rest
	tab.prog.state = .Blocked
	run_command(Set_Sort{section = .Sessions, by = .Attention}, CS_UI)
	rows = sidebar_sessions(.Sessions)
	testing.expect(t, len(rows) == 3 && rows[0].session.id == b, cs_row_ids())
	testing.expect_value(t, project_status(pid), Row_Status.Waiting)
	// waiting work is never concealed: hiding it does not take the row away
	run_command(Set_Hidden{pi_session_id = b, hidden = true}, CS_UI)
	testing.expect(t, strings.contains(cs_row_ids(), "beta"))
	// a Claude tab inside a pi session: its row shows that tab's status
	tab.prog.state = .Idle
	pt := run_command(New_Claude_Tab{session = pisess, harness = .Claude}, CS_UI).created_id
	c := "c3c3c3c3-0000-4000-8000-00000000000c"
	run_command(Claude_Session_Report{tab_id = pt, session_id = c}, CS_SCRIPT)
	_, ptab, _ := find_tab(pt)
	ptab.prog.state = .Error
	testing.expect_value(t, session_status(c), Row_Status.Error)
}

// Saved and restored: a Claude-only session comes back not started, as a Claude-only session, and
// starts with --resume and its flags when shown. One whose id never came is not saved.
@(test)
claude_session_restore :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = cs_reset()
	dir, pid := cs_project("rs")
	sid := "c5c5c5c5-0000-4000-8000-000000000001"
	r := run_command(New_Claude_Session{project_id = pid, args = {"--verbose"}, harness = .Claude}, CS_UI)
	main := find_session(r.created_id).tabs[0].id
	run_command(Claude_Session_Report{tab_id = main, session_id = sid}, CS_SCRIPT)
	run_command(Claude_Turn_Report{tab_id = main, state = "submitted", title = "restore me"}, CS_SCRIPT)
	run_command(Set_Pinned{pi_session_id = sid, pinned = true}, CS_UI)
	run_command(New_Shell_Tab{session = r.created_id}, CS_UI)
	run_command(New_Claude_Session{project_id = pid, harness = .Claude}, CS_UI) // no id yet: not saved
	run_command(Focus_Session{session = r.created_id}, CS_UI)
	text := strings.clone(workspace_json())
	testing.expect(t, strings.contains(text, `"agent":"claude"`), text)
	testing.expect_value(t, strings.count(text, `"agent":"claude"`), 1)
	context.allocator = cs_reset()
	argf := fmt.tprintf("%s/argv", dir)
	os.set_env("DECKHAND_CLAUDE_CMD", fmt.tprintf(`printf '%%s\n' "$@" > %s.tmp; mv %s.tmp %s; exec sleep 30`, argf, argf, argf))
	rescan_now()
	testing.expect_value(t, workspace_restore(text), "")
	testing.expect_value(t, len(state.open_sessions), 1)
	s := &state.open_sessions[0]
	testing.expect_value(t, s.agent, Session_Agent.Claude)
	testing.expect_value(t, s.pi_session_id, sid)
	testing.expect_value(t, len(s.tabs), 2)
	ct, is := s.tabs[0].kind.(Agent_Tab)
	testing.expect(t, is && ct.session_id == sid && len(ct.args) == 1)
	testing.expect_value(t, s.tabs[0].status, Tab_Status.Not_Started)
	testing.expect_value(t, session_pinned(sid), 0)
	testing.expect_value(t, open_session_title(s), "restore me")
	persist_after_layout(skip = false)
	testing.expect_value(t, s.tabs[0].status, Tab_Status.Running)
	testing.expect(t, strings.contains(cs_wait_file(argf), fmt.tprintf("--resume\n%s\n--verbose", sid)))
	// saved again as it came
	testing.expect(t, strings.contains(workspace_json(), `"agent":"claude"`))
	// a tampered id drops the session, never reaching argv
	bad, _ := strings.replace_all(text, sid, "--plugin-dir", context.temp_allocator)
	context.allocator = cs_reset()
	rescan_now()
	workspace_restore(bad)
	testing.expect_value(t, len(state.open_sessions), 0)
}

// Files saved before Claude-only sessions: Claude tabs inside pi sessions and the history come
// back as they did; their Claude sessions become rows of their project.
@(test)
claude_session_migration :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = cs_reset()
	dir := cs_dir("mig")
	home := cs_dir("mig-home")
	name, _ := strings.replace_all(strings.trim_prefix(dir, "/"), "/", "-", context.temp_allocator)
	store := fmt.tprintf("%s/.pi/agent/sessions/--%s--", home, name)
	os.make_directory_all(store)
	header := fmt.tprintf(`{{"type":"session","version":3,"id":"mig-1","cwd":"%s"}}`+"\n", dir)
	_ = os.write_entire_file(fmt.tprintf("%s/2026-10-30T10-00-00-000Z_mig-1.jsonl", store), transmute([]u8)header)
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	defer os.set_env("HOME", old_home)
	os.set_env("HOME", home)
	rescan_now()
	sid := "c6c6c6c6-0000-4000-8000-000000000001"
	old := fmt.tprintf(`{{"v":1,"projects":[{{"cwd":%q}}],"selected_project":%q,
"open_sessions":[{{"pi_session_id":"mig-1","cwd":%q,"session_dir":"","project":%q,"tabs":[{{"kind":"pi"}},{{"kind":"claude","claude_session_id":%q,"cwd":%q,"args":["--verbose"]}}],"active_tab":1}}],"current_session":0,
"claude_sessions":[{{"id":%q,"cwd":%q,"project":%q,"title":"old one","used":1700000000,"args":["--verbose"]}},{{"id":"c6c6c6c6-0000-4000-8000-000000000002","cwd":%q,"project":%q,"title":"older","used":1690000000}}]}}`, dir, dir, dir, dir, sid, dir, sid, dir, dir, dir, dir)
	testing.expect_value(t, workspace_restore(old), "")
	testing.expect_value(t, len(state.open_sessions), 1)
	s := &state.open_sessions[0]
	testing.expect_value(t, s.agent, Session_Agent.Pi)
	testing.expect_value(t, len(s.tabs), 2)
	_, is := s.tabs[1].kind.(Agent_Tab)
	testing.expect(t, is, "the Claude tab stays in its pi session")
	testing.expect_value(t, len(state.claude_history), 2)
	rows := cs_row_ids()
	testing.expect(t, strings.contains(rows, "old one(c)") && strings.contains(rows, "older(c)"), rows)
	// the old one's row focuses its tab (open inside the pi session)
	r := run_command(Open_Session_Cmd{project_id = s.project_id, pi_session_id = sid}, CS_UI)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, len(state.open_sessions), 1)
}

// Whether Claude Code is installed: a `claude` file that can run, on the login PATH or where its
// installer puts it (~/.local/bin, ~/.claude/local); found by stat only, never run.
@(test)
claude_detection :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := cs_dir("detect")
	bin := fmt.tprintf("%s/bin", root)
	home := fmt.tprintf("%s/home", root)
	os.make_directory_all(bin)
	os.make_directory_all(fmt.tprintf("%s/.local/bin", home))
	os.make_directory_all(fmt.tprintf("%s/.claude/local", home))
	testing.expect(t, harness_find(.Claude, fmt.tprintf("/nonexistent:%s", bin), home, "") == "", "nothing there")
	write :: proc(path: string, mode: posix._mode_t) {
		_ = os.write_entire_file(path, transmute([]u8)string("#!/bin/sh\nexit 1\n"))
		posix.chmod(strings.clone_to_cstring(path, context.temp_allocator), transmute(posix.mode_t)mode)
	}
	write(fmt.tprintf("%s/claude", bin), 0o644)
	testing.expect(t, harness_find(.Claude, bin, home, "") == "", "not executable")
	write(fmt.tprintf("%s/claude", bin), 0o755)
	testing.expect(t, harness_find(.Claude, fmt.tprintf("/nonexistent:%s", bin), home, "") != "", "on PATH")
	testing.expect(t, harness_find(.Claude, "relative/bin", home, "") == "", "relative PATH entries are skipped")
	os.make_directory_all(fmt.tprintf("%s/dir/claude", root))
	testing.expect(t, harness_find(.Claude, fmt.tprintf("%s/dir", root), home, "") == "", "a folder named claude is not claude")
	write(fmt.tprintf("%s/.local/bin/claude", home), 0o755)
	testing.expect(t, harness_find(.Claude, "/usr/bin:/bin", home, "") != "", "the native installer's ~/.local/bin")
	os.remove(fmt.tprintf("%s/.local/bin/claude", home))
	write(fmt.tprintf("%s/.claude/local/claude", home), 0o755)
	testing.expect(t, harness_find(.Claude, "", home, "") != "", "the old ~/.claude/local")
	testing.expect(t, harness_find(.Claude, "", "relative", "") == "", "a relative HOME is not searched")
}

// Restored Claude tabs and sessions when claude has gone since: not started (no process), each
// says why in its terminal, no bell entry; the session stays usable and closable, and a later
// focus does not try again in a loop.
@(test)
claude_restore_not_installed :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = cs_reset()
	_, pid := cs_project("rs-missing")
	sid := "c9c9c9c9-0000-4000-8000-000000000001"
	cs_claude_session(t, pid, sid, "will be gone")
	text := strings.clone(workspace_json())
	context.allocator = cs_reset()
	harness_found[.Claude] = .No
	// still missing when looked up again (the real lookup would find this machine's claude)
	harness_installed_probe[.Claude] = proc() -> bool {return false}
	defer harness_installed_probe[.Claude] = nil
	marker := fmt.tprintf("%s/ran", cs_dir("rs-missing-ran"))
	os.set_env("DECKHAND_CLAUDE_CMD", fmt.tprintf(`touch %s; exec sleep 30`, marker))
	rescan_now()
	testing.expect_value(t, workspace_restore(text), "")
	s := &state.open_sessions[0]
	persist_after_layout(skip = false)
	testing.expect_value(t, s.tabs[0].status, Tab_Status.Exited)
	testing.expect_value(t, len(state.notices.items), 0)
	time.sleep(200 * time.Millisecond)
	testing.expect(t, !os.exists(marker), "claude never started")
	tm := term_of(s.tabs[0].id)
	testing.expect(t, tm != nil && !tm.running, "a terminal with the note, no process")
	pump_all()
	testing.expect_value(t, len(state.notices.items), 0)
	testing.expect(t, run_command(Focus_Session{session = s.id, reopen = true}, CS_UI).ok)
	r := run_command(Close_Session{session = s.id}, CS_UI)
	testing.expect(t, r.ok, r.error)
}
