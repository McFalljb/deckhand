package core

// Claude rows and tabs at parity with pi's (claude_rows.odin; docs/CLAUDE-TABS.md §4b): the transcript
// path and model in the history, the row's session info, Reveal and Copy path, the model's
// switches, the question and error dots, the rename pushed to Claude Code, the exit's bell entry,
// Send and close in a Claude-only session, Ask Claude to review, PI_KIT_NOTES_DIR and
// `deckhand --claude DIR`. Same rules as core_test.odin: shared global State, one thread, harmless
// processes standing in for claude.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import gh "../ghostty"

@(private = "file")
R_UI :: Caller{kind = .UI}
@(private = "file")
R_SCRIPT :: Caller{kind = .Script}
@(private = "file")
R_CONTROL :: Caller{kind = .Control}

@(private = "file")
r_clip: string
@(private = "file")
r_revealed: string

@(private = "file")
r_reset :: proc() -> runtime.Allocator {
	context.allocator = tk_reset()
	dead_tab_reset()
	harness_installed_probe[.Claude] = stand_in_installed // the stand-in claude counts as installed
	r_clip, r_revealed = "", ""
	win_os = {set_clipboard = proc(s: string) {r_clip = strings.clone(s, runtime.heap_allocator())}, reveal = proc(p: string) {r_revealed = strings.clone(p, runtime.heap_allocator())}}
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	os.set_env("DECKHAND_CLAUDE_CMD", "sleep 30")
	wd, _ := os.get_working_directory(context.temp_allocator)
	os.set_env("DECKHAND_CLAUDE_PLUGIN", fmt.tprintf("%s/integrations/claude-code", wd))
	harness_found[.Claude] = .Yes
	// never the user's real Claude folder: a fake one (tests that need files make their own)
	os.set_env("CLAUDE_CONFIG_DIR", fmt.tprintf("%s/deckhand-cr-no-claude-config", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")))
	return runtime.heap_allocator()
}

@(private = "file")
r_done :: proc() {
	inbox_drain()
	for _, t in terms do reader_stop_and_close(t)
	os.set_env("DECKHAND_CLAUDE_CMD", "sleep 30")
	os.unset_env("CLAUDE_CONFIG_DIR")
}

@(private = "file")
r_dir :: proc(tag: string) -> string {return tk_temp("deckhand-cr", tag)}

// A Claude config dir (CLAUDE_CONFIG_DIR) with a transcript for sid under projects/.
@(private = "file")
r_config :: proc(tag, sid: string) -> (cfg, transcript: string) {
	cfg = r_dir(tag)
	os.set_env("CLAUDE_CONFIG_DIR", cfg)
	os.make_directory_all(fmt.tprintf("%s/projects/-x", cfg))
	transcript = fmt.aprintf("%s/projects/-x/%s.jsonl", cfg, sid)
	_ = os.write_entire_file(transcript, transmute([]u8)string("{}\n"))
	return
}

@(private = "file")
r_claude_session :: proc(t: ^testing.T, pid: u64) -> (sess, tab: u64) {
	r := run_command(New_Claude_Session{project_id = pid, harness = .Claude}, R_UI)
	testing.expect(t, r.ok, r.error)
	sess = r.created_id
	if s := find_session(sess); s != nil && len(s.tabs) > 0 do tab = s.tabs[0].id
	return
}

// SessionStart's transcript_path is kept only under Claude's config dir's projects/ (real paths:
// no `..`, no symlink out, a .jsonl file); its model is kept, one clean token.
@(test)
claude_rows_transcript_and_model :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = r_reset()
	defer r_done()
	sid := "a1a1a1a1-0000-4000-8000-000000000001"
	cfg, transcript := r_config("cfg", sid)
	dir := r_dir("proj")
	pid := run_command(Add_Project{cwd = dir}, R_UI).created_id
	_, tab := r_claude_session(t, pid)
	r := run_command(Claude_Session_Report{tab_id = tab, session_id = sid, source = "startup", transcript_path = transcript, model = "claude-opus-5[1m]"}, R_SCRIPT)
	testing.expect(t, r.ok, r.error)
	rec, _ := agent_record(sid)
	if !testing.expect(t, rec != nil) do return
	testing.expect_value(t, rec.transcript, transcript)
	testing.expect_value(t, rec.model, "claude-opus-5[1m]")
	_, _, ct := agent_tab_of(tab)
	testing.expect_value(t, ct.model, "claude-opus-5[1m]")
	// a new conversation's file may not exist yet: its folder is checked
	later := fmt.tprintf("%s/projects/-y/%s.jsonl", cfg, sid)
	testing.expect_value(t, claude_transcript_ok(later), later)
	// refused: outside, `..`, a symlink out, not .jsonl, relative, a line break
	outside := r_dir("outside")
	_ = os.write_entire_file(fmt.tprintf("%s/o.jsonl", outside), transmute([]u8)string("{}"))
	os.symlink(outside, fmt.tprintf("%s/projects/link", cfg))
	for bad in ([]string {
			fmt.tprintf("%s/o.jsonl", outside),
			fmt.tprintf("%s/projects/../evil.jsonl", cfg),
			fmt.tprintf("%s/projects/-x/../../evil.jsonl", cfg),
			fmt.tprintf("%s/projects/link/o.jsonl", cfg),
			fmt.tprintf("%s/projects/-x/%s.txt", cfg, sid),
			fmt.tprintf("%s/projects", cfg),
			fmt.tprintf("%s/settings.jsonl", cfg),
			"projects/-x/a.jsonl",
			fmt.tprintf("%s/projects/-x/a\n.jsonl", cfg),
		}) {
		testing.expectf(t, claude_transcript_ok(bad) == "", "refused: %q", bad)
	}
	// a report with one: kept as before, the bad path not
	r = run_command(Claude_Session_Report{tab_id = tab, session_id = sid, source = "resume", transcript_path = fmt.tprintf("%s/projects/link/o.jsonl", cfg)}, R_SCRIPT)
	testing.expect(t, r.ok, r.error)
	rec, _ = agent_record(sid)
	testing.expect_value(t, rec.transcript, transcript)
	testing.expect_value(t, rec.model, "claude-opus-5[1m]") // no model in this report: kept
	// models: one bounded token
	testing.expect_value(t, claude_model_clean("us.anthropic.claude-sonnet-5:0"), "us.anthropic.claude-sonnet-5:0")
	testing.expect_value(t, claude_model_clean("opus\x1b[31m"), "")
	testing.expect_value(t, claude_model_clean("a b"), "")
	testing.expect_value(t, claude_model_clean(strings.repeat("x", CLAUDE_MODEL_MAX + 1, context.temp_allocator)), "")
	// saved and restored (checked again on load)
	text := strings.clone(workspace_json())
	testing.expect(t, strings.contains(text, `"transcript"`), "saved")
	context.allocator = r_reset()
	os.set_env("CLAUDE_CONFIG_DIR", cfg)
	rescan_now()
	testing.expect_value(t, workspace_restore(text), "")
	rec, _ = agent_record(sid)
	if testing.expect(t, rec != nil) {
		testing.expect_value(t, rec.transcript, transcript)
		testing.expect_value(t, rec.model, "claude-opus-5[1m]")
	}
	// a saved path outside is dropped on load
	replaced, _ := strings.replace_all(text, transcript, fmt.tprintf("%s/o.jsonl", outside), context.temp_allocator)
	bad := strings.clone(replaced)
	context.allocator = r_reset()
	os.set_env("CLAUDE_CONFIG_DIR", cfg)
	rescan_now()
	testing.expect_value(t, workspace_restore(bad), "")
	rec, _ = agent_record(sid)
	if testing.expect(t, rec != nil) do testing.expect_value(t, rec.transcript, "")
}

// A Claude row's session info (from Deckhand's own record: never Claude's files), Copy session
// info, Reveal in Finder and Copy path (its transcript, checked again at each use).
@(test)
claude_rows_info_reveal_copy :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = r_reset()
	defer r_done()
	sid := "a2a2a2a2-0000-4000-8000-000000000001"
	cfg, transcript := r_config("info", sid)
	dir := r_dir("infoproj")
	pid := run_command(Add_Project{cwd = dir}, R_UI).created_id
	_, tab := r_claude_session(t, pid)
	run_command(Claude_Session_Report{tab_id = tab, session_id = sid, source = "startup", transcript_path = transcript, model = "claude-opus-5"}, R_SCRIPT)
	run_command(Claude_Turn_Report{tab_id = tab, state = "submitted", title = "Fix the flaky test"}, R_SCRIPT)
	// the path
	p, err := sidebar_path(pid, sid)
	testing.expect_value(t, err, "")
	testing.expect_value(t, p, transcript)
	testing.expect(t, run_command(Copy_Path{project_id = pid, pi_session_id = sid}, R_UI).ok)
	testing.expect_value(t, r_clip, transcript)
	testing.expect(t, run_command(Reveal_Path{project_id = pid, pi_session_id = sid}, R_UI).ok)
	testing.expect_value(t, r_revealed, transcript)
	// the info
	r := run_command(Session_Info{project_id = pid, pi_session_id = sid, to = "clipboard"}, R_UI)
	testing.expect(t, r.ok, r.error)
	for want in ([]string{"```claude-session\n", fmt.tprintf("id: %s\n", sid), fmt.tprintf("file: %s\n", transcript), fmt.tprintf("folder: %s\n", dir), "title: Fix the flaky test\n", "model: claude-opus-5\n", "agent: Claude Code\n", "used: "}) {
		testing.expectf(t, strings.contains(r_clip, want), "%q in %q", want, r_clip)
	}
	testing.expect_value(t, json_path(r.data, "model"), "claude-opus-5")
	testing.expect_value(t, json_path(r.data, "file"), transcript)
	_, text, ierr := session_info_build(pid, sid)
	testing.expect_value(t, ierr, "")
	testing.expect(t, strings.contains(text, sid))
	// an agent may read it (as for pi rows); only the user sends it to Atlas
	testing.expect(t, run_command(Session_Info{project_id = pid, pi_session_id = sid}, R_CONTROL).ok)
	testing.expect(t, !run_command(Session_Info{project_id = pid, pi_session_id = sid, to = "agent"}, R_CONTROL).ok)
	// another project's row: none of it
	other := run_command(Add_Project{cwd = r_dir("other")}, R_UI).created_id
	_, err = sidebar_path(other, sid)
	testing.expect(t, err != "", "not that project's")
	testing.expect(t, !run_command(Session_Info{project_id = other, pi_session_id = sid}, R_UI).ok)
	// the file replaced by a symlink out of Claude's folder: checked again, refused
	outside := r_dir("infoout")
	_ = os.write_entire_file(fmt.tprintf("%s/secret.jsonl", outside), transmute([]u8)string("x"))
	os.remove(transcript)
	os.symlink(fmt.tprintf("%s/secret.jsonl", outside), transcript)
	_, err = sidebar_path(pid, sid)
	testing.expect(t, err != "", "a symlink out")
	r_revealed = ""
	testing.expect(t, !run_command(Reveal_Path{project_id = pid, pi_session_id = sid}, R_UI).ok)
	testing.expect_value(t, r_revealed, "")
	// gone: no Reveal, the info still (without the file)
	os.remove(transcript)
	_, err = sidebar_path(pid, sid)
	testing.expect(t, err != "", "gone")
	r = run_command(Session_Info{project_id = pid, pi_session_id = sid}, R_UI)
	testing.expect(t, r.ok, r.error)
	testing.expect(t, !strings.contains(json_path(r.data, "text"), "file:"), "no file line")
	_ = cfg
}

// PostModelSwitch: claude.model sets the tab's and the history's model; shown in the tab's tooltip.
@(test)
claude_rows_model_switch :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = r_reset()
	defer r_done()
	sid := "a3a3a3a3-0000-4000-8000-000000000001"
	dir := r_dir("model")
	pid := run_command(Add_Project{cwd = dir}, R_UI).created_id
	_, tab := r_claude_session(t, pid)
	run_command(Claude_Session_Report{tab_id = tab, session_id = sid, source = "startup"}, R_SCRIPT)
	r := run_command(Claude_Model_Report{tab_id = tab, model = "claude-sonnet-5"}, R_SCRIPT)
	testing.expect(t, r.ok, r.error)
	_, ttab, ct := agent_tab_of(tab)
	testing.expect_value(t, ct.model, "claude-sonnet-5")
	rec, _ := agent_record(sid)
	testing.expect_value(t, rec.model, "claude-sonnet-5")
	testing.expect(t, strings.contains(claude_tab_tip(ttab^), "claude-sonnet-5"), claude_tab_tip(ttab^))
	testing.expect(t, strings.contains(json_path(run_command(Session_Info{project_id = pid, pi_session_id = sid}, R_UI).data, "model"), "claude-sonnet-5"))
	// a bad one is refused; unknown tab, a pi tab
	testing.expect(t, !run_command(Claude_Model_Report{tab_id = tab, model = "x\x1by"}, R_SCRIPT).ok)
	testing.expect_value(t, ct.model, "claude-sonnet-5")
	testing.expect(t, !run_command(Claude_Model_Report{tab_id = 999, model = "m"}, R_SCRIPT).ok)
	// who: the tab's own plugin (and scripts); never Atlas
	testing.expect(t, run_command(Claude_Model_Report{tab_id = tab, model = "m"}, Caller{kind = .Panel, tab_id = tab, claude = true}).ok)
	// in the snapshot
	testing.expect(t, strings.contains(state_json(), `"model":"m"`), "snapshot")
}

// Stop's question flag and StopFailure: the question and error dots when OSC 7501 says nothing
// stronger; a new turn clears them.
@(test)
claude_rows_question_error_dots :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = r_reset()
	defer r_done()
	dir := r_dir("dots")
	pid := run_command(Add_Project{cwd = dir}, R_UI).created_id
	sess, tab := r_claude_session(t, pid)
	run_command(Claude_Session_Report{tab_id = tab, session_id = "a4a4a4a4-0000-4000-8000-000000000001", source = "startup"}, R_SCRIPT)
	view :: proc(id: u64) -> Row_Status {
		_, tab, _ := find_tab(id)
		return tab_status_view(tab^).dot
	}
	run_command(Claude_Turn_Report{tab_id = tab, state = "submitted", title = "q"}, R_SCRIPT)
	testing.expect(t, run_command(Claude_Turn_Report{tab_id = tab, state = "idle", question = true}, R_SCRIPT).ok)
	testing.expect_value(t, view(tab), Row_Status.Question)
	st, _ := session_row_status(find_session(sess))
	testing.expect_value(t, st, Row_Status.Question)
	run_command(Claude_Turn_Report{tab_id = tab, state = "submitted"}, R_SCRIPT)
	testing.expect_value(t, view(tab), Row_Status.Running) // working, from the hooks (no OSC 7501 here: claude_status.odin)
	// StopFailure: error, and the turn is over (held text may go)
	testing.expect(t, run_command(Claude_Turn_Report{tab_id = tab, state = "error"}, R_SCRIPT).ok)
	testing.expect_value(t, view(tab), Row_Status.Error)
	_, _, ct := agent_tab_of(tab)
	testing.expect_value(t, ct.turn, Claude_Turn.Idle)
	// OSC 7501 working wins
	_, ttab, _ := find_tab(tab)
	ttab.prog.state = .Working
	testing.expect_value(t, view(tab), Row_Status.Running)
	ttab.prog.state = .Idle
	testing.expect_value(t, view(tab), Row_Status.Error)
	// Notification idle_prompt (idle a while after Stop) keeps it; a refused state changes nothing
	run_command(Claude_Turn_Report{tab_id = tab, state = "idle", idle_prompt = true}, R_SCRIPT)
	testing.expect_value(t, view(tab), Row_Status.Error)
	testing.expect(t, !run_command(Claude_Turn_Report{tab_id = tab, state = "bogus"}, R_SCRIPT).ok)
	testing.expect_value(t, view(tab), Row_Status.Error)
	// a Stop is authoritative: a turn with no UserPromptSubmit (a background wake, a /loop, after a
	// compaction) that ends with a statement clears an old error or question
	run_command(Claude_Turn_Report{tab_id = tab, state = "idle"}, R_SCRIPT)
	testing.expect_value(t, view(tab), Row_Status.None)
	run_command(Claude_Turn_Report{tab_id = tab, state = "idle", question = true}, R_SCRIPT)
	run_command(Claude_Turn_Report{tab_id = tab, state = "idle", idle_prompt = true}, R_SCRIPT)
	testing.expect_value(t, view(tab), Row_Status.Question)
	run_command(Claude_Turn_Report{tab_id = tab, state = "idle"}, R_SCRIPT)
	testing.expect_value(t, view(tab), Row_Status.None)
	run_command(Claude_Turn_Report{tab_id = tab, state = "idle", question = true}, R_SCRIPT)
	run_command(Claude_Turn_Report{tab_id = tab, state = "waiting"}, R_SCRIPT)
	testing.expect(t, view(tab) != .Question, "waiting ends the question")
	run_command(Claude_Turn_Report{tab_id = tab, state = "idle", question = true}, R_SCRIPT)
	run_command(Claude_Session_Report{tab_id = tab, session_id = "a4a4a4a4-0000-4000-8000-000000000002", source = "clear"}, R_SCRIPT)
	testing.expect_value(t, view(tab), Row_Status.None)
	// a compaction keeps it
	run_command(Claude_Turn_Report{tab_id = tab, state = "idle", question = true}, R_SCRIPT)
	run_command(Claude_Session_Report{tab_id = tab, session_id = "a4a4a4a4-0000-4000-8000-000000000002", source = "compact"}, R_SCRIPT)
	testing.expect_value(t, view(tab), Row_Status.Question)
}

// The user's rename goes back to Claude Code at the next SessionStart (its hook's sessionTitle);
// a title from the first prompt does not.
@(test)
claude_rows_title_push :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = r_reset()
	defer r_done()
	sid := "a5a5a5a5-0000-4000-8000-000000000001"
	dir := r_dir("title")
	pid := run_command(Add_Project{cwd = dir}, R_UI).created_id
	_, tab := r_claude_session(t, pid)
	r := run_command(Claude_Session_Report{tab_id = tab, session_id = sid, source = "startup"}, R_SCRIPT)
	testing.expect(t, !strings.contains(r.data, "title"), r.data)
	run_command(Claude_Turn_Report{tab_id = tab, state = "submitted", title = "first prompt"}, R_SCRIPT)
	r = run_command(Claude_Session_Report{tab_id = tab, session_id = sid, source = "resume"}, R_SCRIPT)
	testing.expect(t, !strings.contains(r.data, "title"), r.data)
	testing.expect(t, run_command(Claude_Rename{claude_session_id = sid, title = "Auth refactor"}, R_UI).ok)
	r = run_command(Claude_Session_Report{tab_id = tab, session_id = sid, source = "resume"}, R_SCRIPT)
	testing.expect_value(t, json_path(r.data, "title"), "Auth refactor")
	// kept over a relaunch
	text := strings.clone(workspace_json())
	context.allocator = r_reset()
	rescan_now()
	testing.expect_value(t, workspace_restore(text), "")
	rec, _ := agent_record(sid)
	if testing.expect(t, rec != nil) do testing.expect(t, rec.named, "named")
	// renamed to nothing: not pushed
	run_command(Claude_Rename{claude_session_id = sid, title = ""}, R_UI)
	rec, _ = agent_record(sid)
	testing.expect(t, !rec.named)
}

// A Claude tab that exits with an error code makes a bell entry ("Claude exited"); exit 0 (the
// user's /exit) and 127 (not installed) do not.
@(test)
claude_rows_exit_bell :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = r_reset()
	defer r_done()
	dir := r_dir("bell")
	pid := run_command(Add_Project{cwd = dir}, R_UI).created_id
	sess := run_command(New_Chat{project_id = pid}, R_UI).created_id
	for code in ([]int{0, 127, 3}) {
		os.set_env("DECKHAND_CLAUDE_CMD", fmt.tprintf("exit %d", code))
		id := run_command(New_Claude_Tab{session = sess, harness = .Claude}, R_UI).created_id
		state.current_session = 0 // not on screen
		before := len(state.notices.items)
		testing.expect(t, tk_wait_exited(id), "exited")
		got := len(state.notices.items) - before
		if code == 3 {
			testing.expect_value(t, got, 1)
			if got == 1 {
				n := state.notices.items[len(state.notices.items) - 1]
				testing.expect_value(t, n.kind, Notice_Kind.Exited)
				testing.expect_value(t, n.tab_id, id)
				testing.expect_value(t, notice_label(n), "Claude exited")
			}
		} else do testing.expectf(t, got == 0, "exit %d: no entry", code)
	}
}

// A Claude-only session: the close prompt's Send and close (a tab's comments) goes to its main
// Claude tab (its hook takes all of the session's comments with that message).
@(test)
claude_rows_send_and_close :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = r_reset()
	defer r_done()
	dir := r_dir("sendclose")
	got := fmt.tprintf("%s/claude-stdin", dir)
	pid := run_command(Add_Project{cwd = dir}, R_UI).created_id
	os.set_env("DECKHAND_CLAUDE_CMD", fmt.tprintf("exec cat > %s", got))
	sess, main := r_claude_session(t, pid)
	run_command(Claude_Session_Report{tab_id = main, session_id = "a6a6a6a6-0000-4000-8000-000000000001", source = "startup"}, R_SCRIPT)
	s := find_session(sess)
	b := Tab{id = new_id(), kind = Browser_Tab{url = "about:blank"}, title = strings.clone("Page"), status = .Running}
	pane_add_tab(s, b) // in its pane (panes.odin)
	br := b.id
	testing.expect(t, run_command(Comment_Add{source = .Browser, tab_id = br, what = "w", text = "make it blue"}).ok)
	run_command(Focus_Tab{tab_id = br}, R_UI)
	// Claude not ready yet: refused with why
	ok, why := comments_can_send(find_session(sess), for_tab = true)
	testing.expect(t, !ok, "Claude is starting")
	testing.expect(t, strings.contains(why, "Claude"), why)
	tm := term_of(main)
	msg := "\x1b[?2004h"
	gh.terminal_vt_write(tm.gt, raw_data(msg), len(msg))
	run_command(Claude_Turn_Report{tab_id = main, state = "idle"}, R_SCRIPT)
	ok, why = comments_can_send(find_session(sess), for_tab = true)
	testing.expect(t, ok, why)
	r := run_command(Close_Tab{tab_id = br, comments = .Send}, R_UI)
	testing.expect(t, r.ok, r.error)
	inbox_drain()
	_, gone, _ := find_tab(br)
	testing.expect(t, gone == nil, "the tab closed")
	for _ in 0 ..< 50 {
		claude_tick()
		time.sleep(10 * time.Millisecond)
	}
	data, _ := os.read_entire_file(got, context.temp_allocator)
	testing.expect(t, strings.contains(string(data), CLAUDE_SEND_NOW_LINE), string(data))
	// pending until the hook takes them
	testing.expect_value(t, len(find_session(sess).comments), 1)
}

// Claude tabs get PI_KIT_NOTES_DIR as pi tabs do (folders.odin notes_env), and it is Deckhand's
// even when the login profile exports its own (NOTES_DIR_SH runs after it); with no main folder,
// none at all. A fake login shell plays the profile.
@(test)
claude_rows_notes_env :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = r_reset()
	defer r_done()
	dir := r_dir("notes")
	login := fmt.tprintf("%s/login-sh", dir)
	_ = os.write_entire_file(login, transmute([]u8)string("#!/bin/sh\n[ \"$1\" = -l ] && shift\n[ \"$1\" = -c ] || exit 2\nshift\nPI_KIT_NOTES_DIR=/theirs; export PI_KIT_NOTES_DIR\nexec /bin/sh -c \"$@\"\n"))
	_ = os.chmod(login, os.perm_number(0o755))
	os.set_env("SHELL", login)
	defer os.set_env("SHELL", "/bin/sh")
	pid := run_command(Add_Project{cwd = dir}, R_UI).created_id
	defer state.settings.home_dir = ""
	for main, i in ([]string{"/m-notes", ""}) {
		state.settings.home_dir = main
		for claude in ([]bool{true, false}) {
			envf := fmt.tprintf("%s/env-%d-%v", dir, i, claude)
			dump := fmt.tprintf("env > %s.tmp; mv %s.tmp %s; exec sleep 30", envf, envf, envf)
			if claude {
				os.set_env("DECKHAND_CLAUDE_CMD", dump)
				r_claude_session(t, pid)
			} else {
				os.set_env("DECKHAND_CMD", dump)
				r := run_command(New_Chat{project_id = pid}, R_UI)
				testing.expect(t, r.ok, r.error)
			}
			text := ""
			for _ in 0 ..< 200 {
				if data, err := os.read_entire_file(envf, context.temp_allocator); err == nil && len(data) > 0 {
					text = string(data)
					break
				}
				time.sleep(20 * time.Millisecond)
			}
			what := claude ? "a Claude tab" : "a pi tab"
			testing.expectf(t, len(text) > 0, "%s started", what)
			if main != "" do testing.expectf(t, strings.contains(text, "PI_KIT_NOTES_DIR=/m-notes\n"), "%s: the main folder, over the profile's", what)
			else do testing.expectf(t, !strings.contains(text, "PI_KIT_NOTES_DIR="), "%s: no main folder, none (not the profile's)", what)
			testing.expectf(t, !strings.contains(text, "DECKHAND_NOTES_DIR"), "%s: the handoff name is gone", what)
		}
	}
	os.set_env("DECKHAND_CMD", "sleep 30")
	os.set_env("DECKHAND_CLAUDE_CMD", "sleep 30")
}

// The first transcript path of an id stays; a later report cannot repoint it
// (another projects/<slug> folder, or another file in the same one).
@(test)
claude_rows_transcript_kept :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = r_reset()
	defer r_done()
	sid := "a7a7a7a7-0000-4000-8000-000000000001"
	cfg, transcript := r_config("kept", sid)
	dir := r_dir("keptproj")
	pid := run_command(Add_Project{cwd = dir}, R_UI).created_id
	_, tab := r_claude_session(t, pid)
	testing.expect(t, run_command(Claude_Session_Report{tab_id = tab, session_id = sid, source = "startup", transcript_path = transcript}, R_SCRIPT).ok)
	for other in ([]string{fmt.tprintf("%s/projects/-y/%s.jsonl", cfg, sid), fmt.tprintf("%s/projects/-x/other.jsonl", cfg)}) {
		os.make_directory_all(fmt.tprintf("%s/projects/-y", cfg))
		_ = os.write_entire_file(other, transmute([]u8)string("{}"))
		run_command(Claude_Session_Report{tab_id = tab, session_id = sid, source = "resume", transcript_path = other}, R_SCRIPT)
		rec, _ := agent_record(sid)
		testing.expectf(t, rec.transcript == transcript, "kept %q, not %q", rec.transcript, other)
	}
}

// The permission-mode badge (claude_mode.odin): from the tab's start flags (its own and the user's
// defaults as they went), then what Claude Code's hooks report (Shift+Tab's switch, "default"
// clears it); never guessed for Codex beyond its flags. On the tab's tooltip and in the snapshot.
@(test)
claude_rows_permission_mode :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = r_reset()
	defer r_done()
	// the flags' modes
	testing.expect_value(t, claude_mode_of_args(.Claude, nil), "")
	testing.expect_value(t, claude_mode_of_args(.Claude, {"--permission-mode", "plan"}), "plan")
	testing.expect_value(t, claude_mode_of_args(.Claude, {"--permission-mode=acceptEdits"}), "acceptEdits")
	testing.expect_value(t, claude_mode_of_args(.Claude, {"--permission-mode", "default"}), "")
	testing.expect_value(t, claude_mode_of_args(.Claude, {"--model", "x", "--dangerously-skip-permissions"}), "bypassPermissions")
	testing.expect_value(t, claude_mode_of_args(.Claude, {"--allow-dangerously-skip-permissions"}), "") // only allows it
	testing.expect_value(t, claude_mode_of_args(.Claude, {"--permission-mode", "x;y"}), "") // not a word
	testing.expect_value(t, claude_mode_of_args(.Codex, {"--dangerously-bypass-approvals-and-sandbox"}), CODEX_MODE_BYPASS)
	testing.expect_value(t, claude_mode_of_args(.Codex, {"-s", "danger-full-access"}), CODEX_MODE_FULL_ACCESS)
	testing.expect_value(t, claude_mode_of_args(.Codex, {"-sread-only"}), "") // never a safer-sounding Codex badge
	testing.expect_value(t, claude_mode_of_args(.Codex, {"--sandbox=workspace-write"}), "")
	testing.expect_value(t, claude_mode_of_args(.Codex, {"--search"}), "")
	// the labels: quiet ones, the warning's
	for c in ([]struct {
			mode, label: string,
			warn:        bool,
		}{{"", "", false}, {"default", "", false}, {"plan", "plan", false}, {"acceptEdits", "accept edits", false}, {"bypassPermissions", "bypass", true}, {CODEX_MODE_FULL_ACCESS, "full access", true}, {CODEX_MODE_BYPASS, "bypass", true}, {"newMode", "newMode", true}}) {
		label, warn := claude_mode_label(c.mode)
		testing.expect_value(t, label, c.label)
		testing.expect_value(t, warn, c.warn)
	}
	dir := r_dir("mode")
	pid := run_command(Add_Project{cwd = dir}, R_UI).created_id
	// the start's flags: the tab's own
	r := run_command(New_Claude_Session{project_id = pid, args = {"--permission-mode", "plan"}, harness = .Claude}, R_UI)
	testing.expect(t, r.ok, r.error)
	tab := find_session(r.created_id).tabs[0].id
	_, ttab, ct := agent_tab_of(tab)
	testing.expect_value(t, ct.permission_mode, "plan")
	tip := claude_tab_tip(ttab^)
	testing.expectf(t, strings.contains(tip, "plan mode"), "%s", tip)
	testing.expect(t, strings.contains(state_json(), `"permission_mode":"plan"`), "snapshot")
	// the hooks say otherwise: they win; a report without it keeps it; "default" clears it
	testing.expect(t, run_command(Claude_Session_Report{tab_id = tab, session_id = "a9a9a9a9-0000-4000-8000-000000000001", source = "startup", permission_mode = "acceptEdits"}, R_SCRIPT).ok)
	testing.expect_value(t, ct.permission_mode, "acceptEdits")
	testing.expect(t, run_command(Claude_Turn_Report{tab_id = tab, state = "submitted"}, R_SCRIPT).ok)
	testing.expect_value(t, ct.permission_mode, "acceptEdits")
	testing.expect(t, run_command(Claude_Turn_Report{tab_id = tab, state = "idle", permission_mode = "bypassPermissions"}, R_SCRIPT).ok)
	testing.expect_value(t, ct.permission_mode, "bypassPermissions")
	testing.expect(t, run_command(Claude_Turn_Report{tab_id = tab, state = "idle", permission_mode = "a b"}, R_SCRIPT).ok) // a bad word is ignored, the report stands
	testing.expect_value(t, ct.permission_mode, "bypassPermissions")
	testing.expect(t, run_command(Claude_Turn_Report{tab_id = tab, state = "submitted", permission_mode = "default"}, R_SCRIPT).ok)
	testing.expect_value(t, ct.permission_mode, "")
	testing.expect_value(t, claude_tab_tip(ttab^), "")
	// the user's default (skip permissions) at a start the user makes: bypass; an agent's start: none
	state.settings.claude_skip_permissions = true
	defer state.settings.claude_skip_permissions = false
	r = run_command(New_Claude_Session{project_id = pid, harness = .Claude}, R_UI)
	testing.expect(t, r.ok, r.error)
	_, _, ct2 := agent_tab_of(find_session(r.created_id).tabs[0].id)
	testing.expect_value(t, ct2.permission_mode, "bypassPermissions")
	r = run_command(New_Claude_Tab{session = r.created_id, harness = .Claude}, R_CONTROL)
	testing.expect(t, r.ok, r.error)
	_, _, ct3 := agent_tab_of(r.created_id)
	if testing.expect(t, ct3 != nil) do testing.expect_value(t, ct3.permission_mode, "")
	// a Codex tab's hook report is not looked at (Codex reports none)
	codex := Agent_Tab{harness = .Codex}
	testing.expect(t, !claude_mode_report(0, &codex, "bypassPermissions"))
	testing.expect_value(t, codex.permission_mode, "")
}

// Every spelling codex_args_check accepts gives the same badge; Codex's
// other ways of dropping approvals or the sandbox (-c sandbox_mode, -c approval_policy, -a never,
// --approve-for-me) badge too, from the same parsing as the access decision; never a badge that
// sounds safer than Codex may be (no "read-only"). auto and an unknown word get the warning colour.
@(test)
claude_rows_permission_mode_codex_spellings :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = r_reset()
	defer r_done()
	full := []([]string) {
		{"-s=danger-full-access"}, {"-sdanger-full-access"}, {"-s", "danger-full-access"}, {"--sandbox=danger-full-access"}, {"--sandbox", "danger-full-access"},
		{"-c", `sandbox_mode="danger-full-access"`}, {"-csandbox_mode=danger-full-access"}, {"-c=sandbox_mode='danger-full-access'"}, {"--config=sandbox_mode = \"danger-full-access\""}, {"--config", "sandbox_mode=danger-full-access"},
	}
	for a in full {
		testing.expectf(t, codex_args_check(a) == "", "%v accepted: %s", a, codex_args_check(a))
		testing.expectf(t, claude_mode_of_args(.Codex, a) == CODEX_MODE_FULL_ACCESS, "%v: %q", a, claude_mode_of_args(.Codex, a))
		testing.expectf(t, codex_args_choose_access(a), "%v: the access decision agrees", a)
	}
	never := []([]string){{"-a", "never"}, {"-a=never"}, {"-anever"}, {"--ask-for-approval=never"}, {"-c", "approval_policy=never"}, {"-c", `approval_policy = "never"`}}
	for a in never {
		testing.expectf(t, codex_args_check(a) == "", "%v accepted", a)
		testing.expectf(t, claude_mode_of_args(.Codex, a) == CODEX_MODE_NEVER_ASKS, "%v: %q", a, claude_mode_of_args(.Codex, a))
		testing.expectf(t, codex_args_choose_access(a), "%v: the access decision agrees", a)
	}
	testing.expect_value(t, claude_mode_of_args(.Codex, {"--approve-for-me"}), CODEX_MODE_APPROVES)
	testing.expect_value(t, claude_mode_of_args(.Codex, {"--dangerously-bypass-approvals-and-sandbox", "-s", "read-only"}), CODEX_MODE_BYPASS)
	// the strongest wins, whatever the order
	testing.expect_value(t, claude_mode_of_args(.Codex, {"-a", "never", "-s", "danger-full-access"}), CODEX_MODE_FULL_ACCESS)
	// never safer than it may be: read-only, workspace-write, on-request say nothing
	for a in ([]([]string){{"-s", "read-only"}, {"-s=workspace-write"}, {"-a", "on-request"}, {"-c", "sandbox_mode=read-only"}, {"-m", "o3"}}) do testing.expectf(t, claude_mode_of_args(.Codex, a) == "", "%v: %q", a, claude_mode_of_args(.Codex, a))
	for m in ([]string{CODEX_MODE_BYPASS, CODEX_MODE_FULL_ACCESS, CODEX_MODE_NEVER_ASKS, CODEX_MODE_APPROVES, "auto", "someNewMode", "bypassPermissions"}) {
		label, warn := claude_mode_label(m)
		testing.expectf(t, label != "" && warn, "%s: %q warn %v", m, label, warn)
	}
	for m in ([]string{"plan", "acceptEdits", "dontAsk"}) {
		_, warn := claude_mode_label(m)
		testing.expectf(t, !warn, "%s: quiet", m)
	}
}

// A tab started with skip-permissions keeps its bypass badge whatever a
// hook report says until its process starts again (any process in the tab has its token: the
// badge is information, not a boundary); a tab started without it follows the hooks.
@(test)
claude_rows_permission_mode_floor :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = r_reset()
	defer r_done()
	dir := r_dir("modefloor")
	pid := run_command(Add_Project{cwd = dir}, R_UI).created_id
	r := run_command(New_Claude_Session{project_id = pid, args = {"--dangerously-skip-permissions"}, harness = .Claude}, R_UI)
	testing.expect(t, r.ok, r.error)
	tab := find_session(r.created_id).tabs[0].id
	_, _, ct := agent_tab_of(tab)
	testing.expect_value(t, ct.permission_mode, "bypassPermissions")
	for m in ([]string{"default", "plan", "acceptEdits"}) {
		run_command(Claude_Turn_Report{tab_id = tab, state = "idle", permission_mode = m}, R_SCRIPT)
		testing.expectf(t, ct.permission_mode == "bypassPermissions", "%s lowered it to %q", m, ct.permission_mode)
	}
	run_command(Claude_Session_Report{tab_id = tab, session_id = "abababab-0000-4000-8000-000000000001", source = "clear", permission_mode = "default"}, R_SCRIPT)
	testing.expect_value(t, ct.permission_mode, "bypassPermissions")
	// a tab started without it follows its hooks, up and down
	r = run_command(New_Claude_Session{project_id = pid, harness = .Claude}, R_UI)
	tab2 := find_session(r.created_id).tabs[0].id
	_, _, ct2 := agent_tab_of(tab2)
	run_command(Claude_Turn_Report{tab_id = tab2, state = "idle", permission_mode = "bypassPermissions"}, R_SCRIPT)
	testing.expect_value(t, ct2.permission_mode, "bypassPermissions")
	run_command(Claude_Turn_Report{tab_id = tab2, state = "idle", permission_mode = "default"}, R_SCRIPT)
	testing.expect_value(t, ct2.permission_mode, "")
}
