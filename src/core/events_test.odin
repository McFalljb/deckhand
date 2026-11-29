package core

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:testing"
import "core:time"

@(private = "file")
ev_cap: [dynamic]string

@(private = "file")
ev_capture_start :: proc() {
	events_reset()
	for s in ev_cap do delete(s, runtime.heap_allocator())
	clear(&ev_cap)
	window.test_event = proc(ev: Event) {
		append(&ev_cap, strings.clone(event_json(ev), runtime.heap_allocator()))
	}
}

@(private = "file")
ev_capture_stop :: proc() {
	window.test_event = nil
	for s in ev_cap do delete(s, runtime.heap_allocator())
	clear(&ev_cap)
	events_reset()
}

@(private = "file")
ev_find :: proc(name: string) -> [dynamic]string {
	out := make([dynamic]string, context.temp_allocator)
	for line in ev_cap {
		if json_path(line, "event") == name do append(&out, line)
	}
	return out
}

@(test)
events_monotonic_seq_mixed_types :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ev_capture_start()
	defer ev_capture_stop()

	now := time.now()
	emit_event(Command_Event{request_id = 1, caller = {kind = .UI}, version = 1, changed = true, command = Set_Focus{widget = ""}, result = {ok = true}})
	emit_event(Finished_Event{request_id = 1, result = {ok = true}})
	emit_event(Job_Event{job = "triage", title = "Triage", status = "ok", headline = "done", run = "r1", run_dir = "/tmp", summary_path = "/tmp/s.md"})
	emit_event(Tab_Status_Event{session_id = 10, tab_id = 11, harness = "pi", from = "idle", to = "working", reason = "bridge", ts = now})
	emit_event(Turn_Finished_Event{session_id = 10, tab_id = 11, harness = "pi", status = "idle", question = true, ts = now})
	emit_event(Tab_Exited_Event{session_id = 10, tab_id = 11, kind = "pi", harness = "pi", has_exit_code = true, exit_code = 0, ts = now})
	emit_event(Session_Opened_Event{session_id = 10, project_id = 1, harness = "pi", is_chat = false, ts = now})
	emit_event(Session_Closed_Event{session_id = 10, project_id = 1, harness = "pi", is_chat = false, reason = "user", ts = now})
	emit_event(Prompt_Submitted_Event{session_id = 10, tab_id = 11, harness = "claude", title = "fix bug", ts = now})

	want_names := [?]string{
		"command", "finished", "job.finished",
		"tab.status_changed", "turn.finished", "tab.exited",
		"session.opened", "session.closed", "prompt.submitted",
	}
	if !testing.expect_value(t, len(ev_cap), len(want_names)) do return
	for want, i in want_names {
		line := ev_cap[i]
		testing.expect_value(t, json_path(line, "event"), want)
		testing.expect_value(t, json_path(line, "seq"), fmt.tprintf("%d", i + 1))
	}
	testing.expect_value(t, event_current_seq(), u64(len(want_names)))
	// Spot-check semantic fields.
	testing.expect_value(t, json_path(ev_cap[3], "from"), "idle")
	testing.expect_value(t, json_path(ev_cap[3], "to"), "working")
	testing.expect_value(t, json_path(ev_cap[3], "harness"), "pi")
	testing.expect(t, json_path(ev_cap[3], "ts") != "", "tab.status_changed has ts")
	testing.expect_value(t, json_path(ev_cap[4], "question"), "true")
	testing.expect_value(t, json_path(ev_cap[5], "exit_code"), "0")
	testing.expect_value(t, json_path(ev_cap[6], "is_chat"), "false")
	testing.expect_value(t, json_path(ev_cap[7], "reason"), "user")
	testing.expect_value(t, json_path(ev_cap[8], "title"), "fix bug")
}

@(test)
events_prompt_preview_redaction_and_truncation :: proc(t: ^testing.T) {
	// Normal single-line prompt stays readable.
	testing.expect_value(t, prompt_preview("Fix the sidebar sort bug"), "Fix the sidebar sort bug")
	// Multi-line prompt keeps only the first line.
	testing.expect_value(t, prompt_preview("First line\nSecond line with secret sk-1234567890abcdef"), "First line")
	// API keys, tokens, JWTs, auth headers, and secret assignments are redacted.
	p1 := prompt_preview("Use key sk-ant-api03-abcdef1234567890 please")
	testing.expect(t, !strings.contains(p1, "sk-ant-api03"), "Anthropic key redacted")
	testing.expect(t, strings.contains(p1, "<redacted>"), "redaction marker present")

	p2 := prompt_preview("API_KEY=supersecretvalue123 check auth")
	testing.expect(t, !strings.contains(p2, "supersecretvalue123"), "env assignment value redacted")
	testing.expect(t, strings.contains(p2, "API_KEY=<redacted>"), "key name kept, value redacted")

	p3 := prompt_preview("Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig")
	testing.expect(t, !strings.contains(p3, "eyJhbGciOi"), "JWT redacted")
	testing.expect_value(t, p3, "Bearer <redacted>")

	p4 := prompt_preview("password: my-secret-password")
	testing.expect(t, !strings.contains(p4, "my-secret-password"), "labeled secret redacted")
	testing.expect_value(t, p4, "password: <redacted>")

	p5 := prompt_preview("token ghp_1234567890abcdefghijklmnop")
	testing.expect(t, !strings.contains(p5, "ghp_"), "GitHub token redacted")

	// Review round 1 regression cases:
	p6 := prompt_preview("Authorization: Bearer abc123def456")
	testing.expect(t, !strings.contains(p6, "abc123def456"), "Authorization: Bearer credential redacted")
	testing.expect_value(t, p6, "Authorization: Bearer <redacted>")

	p7 := prompt_preview("connect postgres://admin:s3cretpw@db:5432/app")
	testing.expect(t, !strings.contains(p7, "s3cretpw"), "postgres URI password redacted")
	testing.expect(t, strings.contains(p7, "postgres://<redacted>@db:5432/app"), "postgres URI host preserved")

	p8 := prompt_preview("aws secret wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY")
	testing.expect(t, !strings.contains(p8, "wJalrXUtnFEMI"), "AWS/base64 secret with slash redacted")
	testing.expect(t, strings.contains(p8, "<redacted>"), "AWS secret replaced with marker")

	p9 := prompt_preview("login --password hunter2 now")
	testing.expect(t, !strings.contains(p9, "hunter2"), "CLI --password value redacted")
	testing.expect_value(t, p9, "login --password <redacted> now")

	p10 := prompt_preview("my password is hunter2")
	testing.expect(t, !strings.contains(p10, "hunter2"), "natural-language password redacted")
	testing.expect_value(t, p10, "my password is <redacted>")

	// Round 2 regression cases: wrapped and bare URI query/fragment secrets.
	p11 := prompt_preview("[reset](https://app.example/reset?token=Ab3xYz)")
	testing.expect(t, !strings.contains(p11, "Ab3xYz"), "markdown link query token redacted")
	testing.expect_value(t, p11, "[reset](https://app.example/reset?<redacted>)")

	p12 := prompt_preview("(postgres://db/app?password=hunter2)")
	testing.expect(t, !strings.contains(p12, "hunter2"), "wrapped postgres query password redacted")
	testing.expect_value(t, p12, "(postgres://db/app?<redacted>)")

	p13 := prompt_preview("redis://h/0?password=short")
	testing.expect(t, !strings.contains(p13, "short"), "redis query password redacted")
	testing.expect_value(t, p13, "redis://h/0?<redacted>")

	p14 := prompt_preview("https://app.example/cb#access_token=xyz123")
	testing.expect(t, !strings.contains(p14, "xyz123"), "URI fragment key=val secret redacted")
	testing.expect_value(t, p14, "https://app.example/cb#<redacted>")

	// Normal file paths must NOT be falsely redacted.
	testing.expect_value(t, prompt_preview("Edit src/core/events.odin please"), "Edit src/core/events.odin please")

	// Tight truncation cap at PROMPT_PREVIEW_MAX bytes.
	long := strings.repeat("a", 200, context.temp_allocator)
	cut := prompt_preview(long)
	testing.expect(t, len(cut) <= PROMPT_PREVIEW_MAX, "truncated to PROMPT_PREVIEW_MAX")
	testing.expect(t, strings.has_suffix(cut, "…"), "truncated preview ends with ellipsis")
}

@(test)
events_status_dedup_turn_finished_and_prompt_submitted :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ev_capture_start()
	defer ev_capture_stop()
	state = {}
	platform = {}
	defer {
		for &s in state.open_sessions {
			for &tab in s.tabs {
				tab_free_kind(&tab)
				prog_summary_free(&tab.prog)
				delete(tab.blockers)
				delete(tab.panels)
			}
			delete(s.tabs)
			session_panes_free(&s)
		}
		delete(state.open_sessions)
		delete(state.projects)
		state = {}
	}

	// Set up a project and session with a pi tab, a Claude tab, a Codex tab, and an Agy tab.
	append(&state.projects, Project{id = 1, cwd = "/tmp", label = "tmp"})
	s := Open_Session{id = 100, project_id = 1, cwd = "/tmp"}
	append(&s.tabs,
		Tab{id = 101, kind = Pi_Tab{}, status = .Running},
		Tab{id = 102, kind = Claude_Tab{harness = .Claude}, status = .Running},
		Tab{id = 103, kind = Claude_Tab{harness = .Codex}, status = .Running},
		Tab{id = 104, kind = Claude_Tab{harness = .Agy}, status = .Running},
	)
	s.active_tab = 101
	session_panes_init(&s)
	append(&state.open_sessions, s)

	// --- pi: bridge reconnect (.Unknown -> .Working without title) does NOT emit prompt.submitted ---
	run_command(Pi_Status_Update{tab_id = 101, agent = .Working}, {kind = .Panel, tab_id = 101})
	testing.expect_value(t, len(ev_find("prompt.submitted")), 0)
	// Return to idle, then start a real turn with prompt_title; also test error -> working without title.
	run_command(Pi_Status_Update{tab_id = 101, agent = .Error}, {kind = .Panel, tab_id = 101})
	run_command(Pi_Status_Update{tab_id = 101, agent = .Working}, {kind = .Panel, tab_id = 101}) // error retry without title: no prompt.submitted
	testing.expect_value(t, len(ev_find("prompt.submitted")), 0)
	run_command(Pi_Status_Update{tab_id = 101, agent = .Idle}, {kind = .Panel, tab_id = 101})

	// Clear captured events before the main transition sequence.
	ev_capture_start()

	// --- pi: idle -> working -> working (no-op) -> idle (question) -> idle (no-op) ---
	run_command(Pi_Status_Update{tab_id = 101, agent = .Working, prompt_title = "Check sk-1234567890abcdef"}, {kind = .Panel, tab_id = 101})
	run_command(Pi_Status_Update{tab_id = 101, agent = .Working}, {kind = .Panel, tab_id = 101}) // no-op status refresh
	run_command(Pi_Status_Update{tab_id = 101, agent = .Idle, question = true}, {kind = .Panel, tab_id = 101})
	run_command(Pi_Status_Update{tab_id = 101, agent = .Idle, question = true}, {kind = .Panel, tab_id = 101}) // no-op

	st_evs := ev_find("tab.status_changed")
	// Expected for pi: idle->working, working->waiting (question). No duplicates!
	pi_st := 0
	for e in st_evs do if json_path(e, "tab_id") == "101" do pi_st += 1
	testing.expect_value(t, pi_st, 2)

	tf_evs := ev_find("turn.finished")
	testing.expect_value(t, len(tf_evs), 1)
	if len(tf_evs) == 1 {
		testing.expect_value(t, json_path(tf_evs[0], "harness"), "pi")
		testing.expect_value(t, json_path(tf_evs[0], "status"), "idle")
		testing.expect_value(t, json_path(tf_evs[0], "question"), "true")
	}

	ps_evs := ev_find("prompt.submitted")
	testing.expect_value(t, len(ps_evs), 1)
	if len(ps_evs) == 1 {
		testing.expect_value(t, json_path(ps_evs[0], "harness"), "pi")
		testing.expect_value(t, json_path(ps_evs[0], "title"), "Check <redacted>")
	}

	// --- Claude Code & Codex hooks: submitted -> idle, plus idle_prompt does not re-emit turn.finished ---
	run_command(Claude_Turn_Report{tab_id = 102, state = "submitted", title = "Refactor parser"}, {kind = .Panel, tab_id = 102, claude = true})
	run_command(Claude_Turn_Report{tab_id = 102, state = "idle", question = false}, {kind = .Panel, tab_id = 102, claude = true})
	run_command(Claude_Turn_Report{tab_id = 102, state = "idle", idle_prompt = true}, {kind = .Panel, tab_id = 102, claude = true})

	run_command(Claude_Turn_Report{tab_id = 103, state = "submitted", title = "Write tests for codex"}, {kind = .Panel, tab_id = 103, claude = true})
	run_command(Claude_Turn_Report{tab_id = 103, state = "error"}, {kind = .Panel, tab_id = 103, claude = true})

	// --- Agy (OSC 7501 fallback, no hooks): working -> done ---
	run_command(Program_Status{tab_id = 104, summary = {state = .Working, app = "agy"}}, {kind = .Internal})
	run_command(Program_Status{tab_id = 104, summary = {state = .Done, app = "agy"}}, {kind = .Internal})

	ps_evs = ev_find("prompt.submitted")
	testing.expect_value(t, len(ps_evs), 3) // pi, claude, codex
	if len(ps_evs) == 3 {
		testing.expect_value(t, json_path(ps_evs[1], "harness"), "claude")
		testing.expect_value(t, json_path(ps_evs[1], "title"), "Refactor parser")
		testing.expect_value(t, json_path(ps_evs[2], "harness"), "codex")
		testing.expect_value(t, json_path(ps_evs[2], "title"), "Write tests for codex")
	}

	tf_evs = ev_find("turn.finished")
	testing.expect_value(t, len(tf_evs), 4) // pi, claude, codex, agy (idle_prompt did NOT add a 5th)
	if len(tf_evs) == 4 {
		testing.expect_value(t, json_path(tf_evs[1], "harness"), "claude")
		testing.expect_value(t, json_path(tf_evs[1], "status"), "idle")
		testing.expect_value(t, json_path(tf_evs[2], "harness"), "codex")
		testing.expect_value(t, json_path(tf_evs[2], "status"), "error")
		testing.expect_value(t, json_path(tf_evs[3], "harness"), "agy")
		testing.expect_value(t, json_path(tf_evs[3], "status"), "idle")
	}
}

@(test)
events_tab_exited_and_session_lifecycle :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ev_capture_start()
	defer ev_capture_stop()
	state = {}
	platform = {}
	defer {
		for &s in state.open_sessions {
			for &tab in s.tabs {
				tab_free_kind(&tab)
				prog_summary_free(&tab.prog)
				delete(tab.blockers)
				delete(tab.panels)
			}
			delete(s.tabs)
			session_panes_free(&s)
		}
		delete(state.open_sessions)
		delete(state.projects)
		state = {}
	}

	append(&state.projects, Project{id = 1, cwd = "/tmp", label = "tmp", group = .Chats})
	s := Open_Session{id = 200, project_id = 1, agent = .Pi, cwd = "/tmp"}
	append(&s.tabs, Tab{id = 201, kind = Pi_Tab{}, status = .Running})
	s.active_tab = 201
	session_panes_init(&s)
	append(&state.open_sessions, s)
	emit_session_opened(&state.open_sessions[0])

	// First Tab_Exited emits tab.exited + tab.status_changed (idle -> exited).
	run_command(Tab_Exited{tab_id = 201, exit = {known = true, code = 42}}, {kind = .Internal})
	// Duplicate Tab_Exited is a no-op.
	run_command(Tab_Exited{tab_id = 201, exit = {known = true, code = 42}}, {kind = .Internal})

	// Close the session (already exited, no confirmation needed).
	run_command(Close_Session{session = 200}, {kind = .UI})

	opened := ev_find("session.opened")
	testing.expect_value(t, len(opened), 1)
	if len(opened) == 1 {
		testing.expect_value(t, json_path(opened[0], "session_id"), "200")
		testing.expect_value(t, json_path(opened[0], "project_id"), "1")
		testing.expect_value(t, json_path(opened[0], "harness"), "pi")
		testing.expect_value(t, json_path(opened[0], "is_chat"), "true")
	}

	exited := ev_find("tab.exited")
	testing.expect_value(t, len(exited), 1)
	if len(exited) == 1 {
		testing.expect_value(t, json_path(exited[0], "session_id"), "200")
		testing.expect_value(t, json_path(exited[0], "tab_id"), "201")
		testing.expect_value(t, json_path(exited[0], "kind"), "pi")
		testing.expect_value(t, json_path(exited[0], "harness"), "pi")
		testing.expect_value(t, json_path(exited[0], "exit_code"), "42")
	}

	closed := ev_find("session.closed")
	testing.expect_value(t, len(closed), 1)
	if len(closed) == 1 {
		testing.expect_value(t, json_path(closed[0], "session_id"), "200")
		testing.expect_value(t, json_path(closed[0], "project_id"), "1")
		testing.expect_value(t, json_path(closed[0], "harness"), "pi")
		testing.expect_value(t, json_path(closed[0], "is_chat"), "true")
		testing.expect_value(t, json_path(closed[0], "reason"), "user")
	}
}

@(test)
events_visible_to_blocks_own_tab_and_session :: proc(t: ^testing.T) {
	state = {}
	defer {
		for &s in state.open_sessions do delete(s.tabs)
		delete(state.open_sessions)
		state = {}
	}
	s1 := Open_Session{id = 10}
	append(&s1.tabs, Tab{id = 11, kind = Pi_Tab{}}, Tab{id = 12, kind = Shell_Tab{}})
	s2 := Open_Session{id = 20}
	append(&s2.tabs, Tab{id = 21, kind = Pi_Tab{}})
	append(&state.open_sessions, s1, s2)

	bound := Caller{kind = .Control, tab_id = 11} // bound to tab 11 in session 10
	unbound := Caller{kind = .Control}

	own_events := [?]Event{
		Tab_Status_Event{session_id = 10, tab_id = 11, from = "idle", to = "working"},
		Tab_Status_Event{session_id = 10, tab_id = 12, from = "idle", to = "working"}, // sibling tab in own session
		Turn_Finished_Event{session_id = 10, tab_id = 11, harness = "pi", status = "idle"},
		Tab_Exited_Event{session_id = 10, tab_id = 12, kind = "shell"},
		Prompt_Submitted_Event{session_id = 10, tab_id = 11, harness = "pi"},
		Session_Opened_Event{session_id = 10, project_id = 1},
		Session_Closed_Event{session_id = 10, project_id = 1},
	}
	for ev in own_events {
		testing.expect(t, !event_visible_to(ev, bound), "tab-bound caller must not see own tab/session semantic events")
		testing.expect(t, event_visible_to(ev, unbound), "unbound caller sees all semantic events")
	}

	other_events := [?]Event{
		Tab_Status_Event{session_id = 20, tab_id = 21, from = "idle", to = "working"},
		Turn_Finished_Event{session_id = 20, tab_id = 21, harness = "pi", status = "idle"},
		Tab_Exited_Event{session_id = 20, tab_id = 21, kind = "pi"},
		Prompt_Submitted_Event{session_id = 20, tab_id = 21, harness = "pi"},
		Session_Opened_Event{session_id = 20, project_id = 1},
		Session_Closed_Event{session_id = 20, project_id = 1},
	}
	for ev in other_events {
		testing.expect(t, event_visible_to(ev, bound), "tab-bound caller sees other sessions' semantic events")
	}
}
