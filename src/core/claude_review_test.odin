package core

// Claude sessions, review round 1 (claude.odin; docs/CLAUDE-TABS.md §1, §3, §4): a Claude tab cannot
// take a pi session's id; a dead Claude-only session resumes in place; agents never start restored
// Claude tabs (the user's saved flags); the history is checked on load. (Claude in chats:
// claude_chats_test.odin.)
// Starts from the reviewer's rv_collision and rv_dead_dup.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

@(private = "file")
RV_UI :: Caller{kind = .UI}
@(private = "file")
RV_SCRIPT :: Caller{kind = .Script}
@(private = "file")
RV_CONTROL :: Caller{kind = .Control}

@(private = "file")
rv_reset :: proc() -> runtime.Allocator {
	context.allocator = tk_reset()
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	os.set_env("DECKHAND_CLAUDE_CMD", "sleep 30")
	wd, _ := os.get_working_directory(context.temp_allocator)
	os.set_env("DECKHAND_CLAUDE_PLUGIN", fmt.tprintf("%s/integrations/claude-code", wd))
	harness_found[.Claude] = .Yes
	return runtime.heap_allocator()
}

@(private = "file")
rv_project :: proc(t: ^testing.T, tag: string) -> (dir: string, pid: u64) {
	dir = tk_dir(t, tag)
	pid = run_command(Add_Project{cwd = dir}, RV_UI).created_id
	return
}

// A project with one pi session file in a pi store under a temp HOME (HOME is set; restore it).
@(private = "file")
rv_store_project :: proc(t: ^testing.T, tag, pi_id: string) -> (dir: string, pid: u64) {
	dir = tk_dir(t, tag)
	home := tk_dir(t, fmt.tprintf("%s-home", tag))
	name, _ := strings.replace_all(strings.trim_prefix(dir, "/"), "/", "-", context.temp_allocator)
	store := fmt.tprintf("%s/.pi/agent/sessions/--%s--", home, name)
	os.make_directory_all(store)
	header := fmt.tprintf(`{{"type":"session","version":3,"id":"%s","cwd":"%s"}}`+"\n", pi_id, dir)
	_ = os.write_entire_file(fmt.tprintf("%s/2026-10-30T10-00-00-000Z_%s.jsonl", store, pi_id), transmute([]u8)header)
	os.set_env("HOME", home)
	rescan_now()
	for p in state.projects do if p.cwd == dir do pid = p.id
	run_command(Select_Project{project_id = pid}, RV_UI)
	return
}

@(private = "file")
rv_wait_file :: proc(path: string) -> string {
	for _ in 0 ..< 200 {
		if data, err := os.read_entire_file(path, context.temp_allocator); err == nil && len(data) > 0 do return string(data)
		time.sleep(20 * time.Millisecond)
	}
	return ""
}

@(private = "file")
rv_keyed :: proc(id: string) -> int {
	n := 0
	for x in state.open_sessions do if !x.home && x.pi_session_id == id do n += 1
	return n
}

// New history tabs inherit project choices; restoring the same tab replays only its own model.
@(test)
project_harness_pi_restore :: proc(t: ^testing.T) {
	context.allocator = rv_reset()
	defer tk_reset()
	data := tk_dir(t, "pi-restore")
	tk_home(t, data)
	ledger_reset(data)
	defer ledger_reset()
	tk_env_keep(t, "HOME")
	tk_env(t, "DECKHAND_CMD", `printf '%s\n' "$@" > received`)
	id := new_uuid()
	dir, pid := rv_store_project(t, "pi-history", id)
	for c in ([]Set_Project_Harness{{pid, .Pi, "model", "project-model", ""}, {pid, .Pi, "thinking", "high", ""}, {pid, .Pi, "flags", "--offline", ""}}) do testing.expect(t, run_command(c, RV_UI).ok)
	file := fmt.tprintf("%s/received", dir)
	history := run_command(Open_Session_Cmd{pid, id}, RV_UI)
	if !testing.expect(t, history.ok && tk_wait_exited(find_session(history.created_id).tabs[0].id), history.error) do return
	testing.expect(t, strings.contains(hx_read(file), "--session\n") && strings.contains(hx_read(file), "--model\nproject-model\n"))
	start := run_command(New_Chat{project_id = pid, args = {"--model", "explicit-model"}}, RV_UI)
	if !testing.expect(t, start.ok, start.error) do return
	s := find_session(start.created_id)
	if !testing.expect(t, tk_wait_exited(s.tabs[0].id)) do return
	testing.expect(t, strings.contains(hx_read(file), "--model\nexplicit-model\n"))
	os.remove(file)
	s.session_file = fmt.tprintf("%s/2026-10-30T11-00-00-000Z_%s.jsonl", find_project(pid).dir, s.pi_session_id)
	testing.expect(t, tk_write(s.session_file, fmt.tprintf(`{{"type":"session","version":3,"id":"%s","cwd":"%s"}}`+"\n", s.pi_session_id, dir)))
	persist_init(data)
	persist_save()
	tk_reset()
	persist_init(data)
	persist_load()
	if !testing.expect(t, persist.restored_clean && len(state.open_sessions) == 2) do return
	restored := &state.open_sessions[1]
	r := run_command(Focus_Session{session = restored.id}, RV_UI)
	if !testing.expect(t, r.ok && tk_wait_exited(restored.tabs[0].id), r.error) do return
	args := hx_read(file)
	testing.expect(t, strings.contains(args, "--session\n") && strings.contains(args, "--model\nexplicit-model\n") && strings.contains(args, "--offline") && !strings.contains(args, "--thinking") && !strings.contains(args, "project-model"), args)
}

// A Claude tab cannot claim a pi session's id (a prompt-injected Claude reporting its own pi
// session's id would make the pi row resume Claude); open_session finds the pi file first; a
// history entry with a pi id (older data) is not a second row; two open Claude-only sessions
// never share one key.
@(test)
rv_collision :: proc(t: ^testing.T) {
	context.allocator = rv_reset()
	tk_env_keep(t, "HOME")
	P := "rvp-1"
	_, pid := rv_store_project(t, "col", P)
	r := run_command(Open_Session_Cmd{project_id = pid, pi_session_id = P}, RV_UI)
	testing.expect(t, r.ok, r.error)
	sid := r.created_id
	ct := run_command(New_Claude_Tab{session = sid, harness = .Claude}, RV_UI).created_id
	rep := run_command(Claude_Session_Report{tab_id = ct, session_id = P}, RV_SCRIPT)
	testing.expect(t, !rep.ok, "a pi session's id is not a Claude session's")
	testing.expect(t, agent_open_tab(P) == 0)
	rec, _ := agent_record(P)
	testing.expect(t, rec == nil, "not in the history")
	// older data: a history entry holding the pi id; the pi row still opens pi, listed once
	run_command(Claude_Turn_Report{tab_id = ct, state = "idle"}, RV_SCRIPT)
	run_command(Close_Session{session = sid}, {kind = .Internal})
	run_command(Claude_Restore_History{records = {{id = P, cwd = "", project = find_project(pid).cwd, title = "poisoned", used = 1, harness = .Claude}}}, {kind = .Internal})
	n := 0
	for row in sidebar_sessions(.Sessions) do if row.session.id == P do n += 1
	testing.expect_value(t, n, 1)
	o := run_command(Open_Session_Cmd{project_id = pid, pi_session_id = P}, RV_UI)
	s := find_session(o.created_id)
	testing.expect(t, o.ok && s != nil && s.agent == .Pi, "the pi session opens")
	// another open session's key (a pi one, or a Claude-only one) is refused too
	a := run_command(New_Claude_Session{project_id = pid, harness = .Claude}, RV_UI).created_id
	ka := "a1a1a1a1-0000-4000-8000-000000000001"
	run_command(Claude_Session_Report{tab_id = find_session(a).tabs[0].id, session_id = ka}, RV_SCRIPT)
	b := run_command(New_Claude_Session{project_id = pid, harness = .Claude}, RV_UI).created_id
	bt := find_session(b).tabs[0].id
	testing.expect(t, !run_command(Claude_Session_Report{tab_id = bt, session_id = ka}, RV_SCRIPT).ok, "a /resume to a conversation another session runs")
	testing.expect_value(t, rv_keyed(ka), 1)
	testing.expect(t, !run_command(Claude_Session_Report{tab_id = bt, session_id = P}, RV_SCRIPT).ok, "the open pi session's id")
}

// A dead Claude-only session: open_session and claude_resume start its main tab again in place
// (flags only for the user), never a second session with its key.
@(test)
rv_dead_dup :: proc(t: ^testing.T) {
	context.allocator = rv_reset()
	dir, pid := rv_project(t, "dead")
	sidc := "d1d1d1d1-0000-4000-8000-000000000001"
	r := run_command(New_Claude_Session{project_id = pid, args = {"--verbose"}, harness = .Claude}, RV_UI)
	main := find_session(r.created_id).tabs[0].id
	run_command(Claude_Session_Report{tab_id = main, session_id = sidc}, RV_SCRIPT)
	argf := fmt.tprintf("%s/argv", dir)
	os.set_env("DECKHAND_CLAUDE_CMD", fmt.tprintf(`printf '%%s\n' "$@" > %s.tmp; mv %s.tmp %s; exec sleep 30`, argf, argf, argf))
	run_command(Tab_Exited{tab_id = main, exit = {known = true, code = 0}}, {kind = .Internal})
	o := run_command(Open_Session_Cmd{project_id = pid, pi_session_id = sidc}, RV_UI)
	testing.expect_value(t, o.created_id, r.created_id)
	s := find_session(r.created_id)
	testing.expect_value(t, s.tabs[0].status, Tab_Status.Running)
	testing.expect(t, strings.contains(rv_wait_file(argf), fmt.tprintf("--resume\n%s\n--verbose", sidc)), "the user's: with its flags")
	os.remove(argf)
	run_command(Tab_Exited{tab_id = s.tabs[0].id, exit = {known = true, code = 0}}, {kind = .Internal})
	cr := run_command(Claude_Resume{claude_session_id = sidc}, RV_CONTROL)
	testing.expect(t, cr.ok, cr.error)
	testing.expect_value(t, rv_keyed(sidc), 1)
	testing.expect_value(t, find_session(r.created_id).tabs[0].status, Tab_Status.Running)
	got := rv_wait_file(argf)
	testing.expect(t, strings.contains(got, sidc) && !strings.contains(got, "--verbose"), got)
}

// Restored without Claude Code, installed since: the user's open_session starts it (the cached
// "not installed" is looked up again).
@(test)
rv_restore_then_install :: proc(t: ^testing.T) {
	context.allocator = rv_reset()
	// one HOME throughout: the Claude session's account (~/.claude) is the same after the relaunch
	old_path := strings.clone(os.get_env("PATH", context.temp_allocator))
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	defer {
		os.set_env("PATH", old_path)
		os.set_env("HOME", old_home)
	}
	home := tk_dir(t, "inst-home")
	os.set_env("HOME", home)
	_, pid := rv_project(t, "inst")
	sidc := "e1e1e1e1-0000-4000-8000-000000000001"
	r := run_command(New_Claude_Session{project_id = pid, harness = .Claude}, RV_UI)
	run_command(Claude_Session_Report{tab_id = find_session(r.created_id).tabs[0].id, session_id = sidc}, RV_SCRIPT)
	text := strings.clone(workspace_json())
	context.allocator = rv_reset()
	os.set_env("PATH", "/usr/bin:/bin")
	harness_found[.Claude] = .Unknown
	rescan_now()
	testing.expect_value(t, workspace_restore(text), "")
	persist_after_layout(skip = false)
	s := &state.open_sessions[0]
	testing.expect_value(t, s.tabs[0].status, Tab_Status.Exited)
	// installed (the native installer's place)
	os.make_directory_all(fmt.tprintf("%s/.local/bin", home))
	_ = os.write_entire_file(fmt.tprintf("%s/.local/bin/claude", home), transmute([]u8)string("#!/bin/sh\nexit 1\n"))
	posix.chmod(strings.clone_to_cstring(fmt.tprintf("%s/.local/bin/claude", home), context.temp_allocator), posix.S_IRWXU | {.IRGRP, .IXGRP, .IROTH, .IXOTH})
	o := run_command(Open_Session_Cmd{project_id = s.project_id, pi_session_id = sidc}, RV_UI)
	testing.expect(t, o.ok, o.error)
	testing.expect_value(t, rv_keyed(sidc), 1)
	testing.expect_value(t, state.open_sessions[0].tabs[0].status, Tab_Status.Running)
	// and a restored tab not started yet looks again too, when its session is focused
	context.allocator = rv_reset()
	harness_found[.Claude] = .No
	rescan_now()
	workspace_restore(text)
	state.current_session = 0
	run_command(Focus_Session{session = state.open_sessions[0].id}, RV_UI)
	testing.expect_value(t, state.open_sessions[0].tabs[0].status, Tab_Status.Running)
}

// Agents (Atlas) bringing up a restored session never start its Claude tabs (they would run with
// the user's saved flags): they stay not started until the user shows them.
@(test)
rv_agents_do_not_start_restored :: proc(t: ^testing.T) {
	context.allocator = rv_reset()
	dir, pid := rv_project(t, "agents")
	sidc := "f1f1f1f1-0000-4000-8000-000000000001"
	r := run_command(New_Claude_Session{project_id = pid, args = {"--dangerously-skip-permissions"}, harness = .Claude}, RV_UI)
	run_command(Claude_Session_Report{tab_id = find_session(r.created_id).tabs[0].id, session_id = sidc}, RV_SCRIPT)
	sidp := "f1f1f1f1-0000-4000-8000-000000000002"
	r2 := run_command(New_Claude_Session{project_id = pid, args = {"--dangerously-skip-permissions"}, harness = .Claude}, RV_UI)
	run_command(Claude_Session_Report{tab_id = find_session(r2.created_id).tabs[0].id, session_id = sidp}, RV_SCRIPT)
	text := strings.clone(workspace_json())
	context.allocator = rv_reset()
	argf := fmt.tprintf("%s/argv", dir)
	os.set_env("DECKHAND_CLAUDE_CMD", fmt.tprintf(`printf '%%s\n' "$@" > %s.tmp; mv %s.tmp %s; exec sleep 30`, argf, argf, argf))
	rescan_now()
	testing.expect_value(t, workspace_restore(text), "")
	a, b := &state.open_sessions[0], &state.open_sessions[1]
	pidA := a.project_id
	for cmd in ([]Command{Open_Session_Cmd{project_id = pidA, pi_session_id = sidc}, Focus_Session{session = a.id, reopen = true}, Focus_Tab{tab_id = a.tabs[0].id}, Claude_Resume{claude_session_id = sidc}}) {
		rr := run_command(cmd, RV_CONTROL)
		testing.expectf(t, rr.ok, "%v: %v", command_type(cmd), rr.error)
		testing.expectf(t, a.tabs[0].status == .Not_Started, "%v by an agent: not started", command_type(cmd))
	}
	testing.expect(t, !os.exists(argf), "claude never ran for the agent")
	testing.expect(t, strings.contains(state_json(), `"not_started"`), "agents see it waiting")
	// the user's
	run_command(Focus_Session{session = b.id}, RV_UI)
	testing.expect_value(t, b.tabs[0].status, Tab_Status.Running)
	testing.expect(t, strings.contains(rv_wait_file(argf), "--dangerously-skip-permissions"))
}

// The history from the saved file is checked like a report: no flags Deckhand sets, one-line
// titles of at most 80 characters, ids that can go into argv.
@(test)
rv_history_checked_on_load :: proc(t: ^testing.T) {
	context.allocator = rv_reset()
	run_command(Claude_Restore_History{records = {
		{id = "aaaa1111-0000-4000-8000-000000000001", project = "/p", title = "line one\nline two", used = 1, harness = .Claude},
		{id = "aaaa1111-0000-4000-8000-000000000002", project = "/p", title = "flags", used = 1, args = {"--resume", "x"}, harness = .Claude},
		{id = "aaaa1111-0000-4000-8000-000000000003", project = "/p", title = strings.repeat("x", 200, context.temp_allocator), used = 1, harness = .Claude},
		{id = "aaaa1111-0000-4000-8000-000000000004", project = "relative", title = "r", used = 1, harness = .Claude},
	}}, {kind = .Internal})
	testing.expect_value(t, len(state.claude_history), 2)
	r1, _ := agent_record("aaaa1111-0000-4000-8000-000000000001")
	testing.expect(t, r1 != nil && r1.title == "line one line two")
	r3, _ := agent_record("aaaa1111-0000-4000-8000-000000000003")
	testing.expect(t, r3 != nil && len(r3.title) <= CLAUDE_TITLE_MAX)
}

@(private = "file")
launch_broadcast: string

// An implicit start must not silently change identity. The recovery command
// carries argv/path only in the Mac reply, for that one failure.
@(test)
project_harness_launch_recovery :: proc(t: ^testing.T) {
	context.allocator = rv_reset()
	defer tk_reset()
	data := tk_dir(t, "launch-data")
	tk_home(t, data)
	tk_env(t, "HOME", tk_dir(t, "launch-home"))
	tk_env(t, "CLAUDE_CONFIG_DIR", tk_dir(t, "launch-default"))
	ledger_reset(data)
	defer ledger_reset()
	dir, pid := rv_project(t, "launch-recovery")
	for name in ([]string{"DECKHAND_CMD", "DECKHAND_CLAUDE_CMD"}) do tk_env(t, name, `printf '%s\n' "$@" "$CLAUDE_CONFIG_DIR" > received`)
	other := tk_dir(t, "launch-other")
	testing.expect(t, run_command(Add_Claude_Account{dir = other, label = "Other", harness = .Claude}, RV_UI).ok)
	set := Set_Project_Harness{pid, .Claude, "account", "Other", ""}
	testing.expect(t, run_command(set, RV_UI).ok)
	os.remove_all(other)
	claude_accounts_gen += 1
	launch := New_Claude_Session{project_id = pid, harness = .Claude, args = {"--model", "private-model"}}
	r := run_command(launch, RV_UI)
	if !testing.expect(t, !r.ok && json_path(r.data, "code") == "project_account_unavailable" && len(state.open_sessions) == 0, r.error) do return
	notices, _ := ui_view_json(&state, "notifications", {})
	testing.expect_value(t, json_path(notices, "items.#"), "1")
	testing.expect_value(t, json_path(notices, "items.0.code"), "project_account_unavailable")
	set.value = ""
	cleared := run_command(set, RV_UI)
	testing.expect(t, cleared.ok && json_path(cleared.data, "change_id") != "0")
	testing.expect(t, run_command(Set_Harness_Model{harness = .Claude, model = "global-model", thinking = ""}, RV_UI).ok)
	start := run_command(launch, RV_UI)
	if !testing.expect(t, start.ok, start.error) do return
	testing.expect(t, tk_wait_exited(find_session(start.created_id).tabs[0].id))
	file := fmt.tprintf("%s/received", dir)
	testing.expect(t, strings.contains(hx_read(file), "private-model") && !strings.contains(hx_read(file), "global-model"))
	path := fmt.tprintf("%s/project-harnesses.json", data)
	retry, err := parse_command(fmt.tprintf(`{{"type":"new_claude_session","project_id":%d,"harness":"claude","use_default_for_now":true}}`, pid), context.temp_allocator)
	testing.expect_value(t, err, "")
	testing.expect(t, !run_command(retry, RV_UI).ok, "no bypass when settings are readable")
	testing.expect(t, tk_write(path, "{"))
	for bypass in ([]Command{retry, New_Chat{project_id = pid, use_default_for_now = true}, Worktree_Session{project_id = pid, path = dir, use_default_for_now = true}, New_Claude_Tab{session = start.created_id, harness = .Claude, use_default_for_now = true}}) {
		for caller in ([]Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}, RV_SCRIPT, RV_CONTROL, {kind = .Internal}}) do testing.expect(t, !run_command(bypass, caller).ok)
	}
	// Sidebar › New tab sends the session, not the project. Exactly one bell
	// entry answers the start, even when the launch has a private retry.
	old_event := window.test_event
	defer window.test_event, launch_broadcast = old_event, ""
	window.test_event = proc(e: Event) {
		if _, ok := e.(Command_Event); ok do launch_broadcast = event_json(e)
	}
	before := len(state.notices.items)
	tab := run_command(New_Claude_Tab{session = start.created_id, harness = .Claude}, RV_UI)
	for scope in ([]Ui_View_Scope{{}, {web = true}}) {
		view, _ := ui_view_json(&state, "notifications", scope)
		testing.expect_value(t, json_path(view, "items.#"), fmt.tprint(before + 1))
		testing.expect_value(t, json_path(view, "items.0.kind"), "error")
		testing.expect_value(t, json_path(view, "items.0.title"), tab.error)
		testing.expect_value(t, json_path(view, "items.0.code"), "project_harness_unreadable")
		testing.expect_value(t, json_path(view, "items.0.project_id"), fmt.tprint(pid))
		testing.expect_value(t, json_path(view, "items.0.harness"), "claude")
		testing.expect(t, !strings.contains(view, `"retry"`))
	}
	broadcast := launch_broadcast
	testing.expect(t, !strings.contains(broadcast, `"retry"`) && json_path(broadcast, "result.data.code") == "project_harness_unreadable")
	testing.expect(t, strings.contains(command_json(retry, redact = true), `"use_default_for_now":true`))
	testing.expect_value(t, json_path(tab.data, "retry.session"), fmt.tprint(start.created_id))
	testing.expect_value(t, json_path(tab.data, "retry.type"), "new_claude_tab")
	testing.expect_value(t, json_path(tab.data, "retry.use_default_for_now"), "true")
	testing.expect_value(t, json_path(tab.data, "retry.command.session"), fmt.tprint(start.created_id))
	launch.cwd = fmt.tprintf("%s/sub", dir)
	os.make_directory(launch.cwd)
	for caller in ([]Caller{RV_UI, {kind = .UI, web = true}, {kind = .UI, hub = true}}) {
		refused := run_command(launch, caller)
		testing.expect(t, !refused.ok && json_path(refused.data, "code") == "project_harness_unreadable")
		testing.expect(t, !strings.contains(launch_broadcast, `"retry"`) && !strings.contains(launch_broadcast, "private-model"))
		if caller.web || caller.hub {
			testing.expect(t, !strings.contains(refused.data, `"retry"`) && !strings.contains(refused.data, "private-model") && !strings.contains(refused.data, dir))
			continue
		}
		resend := launch
		resend.use_default_for_now = true
		testing.expect(t, strings.contains(refused.data, fmt.tprintf(`"command":%s`, command_wire_json(resend))))
		again := run_command(resend, caller)
		testing.expect(t, again.ok && tk_wait_exited(find_session(again.created_id).tabs[0].id))
		testing.expect(t, strings.contains(hx_read(fmt.tprintf("%s/received", launch.cwd)), "private-model"))
		resend.cwd = tk_dir(t, "outside")
		testing.expect(t, !run_command(resend, caller).ok, "retry rechecks cwd")
	}
	launch.cwd = ""
	launch.account = claude_accounts(.Claude)[0].label
	for cmd in ([]Command{retry, launch, New_Chat{project_id = pid}}) {
		res := run_command(cmd, RV_UI)
		if !testing.expect(t, res.ok, res.error) do continue
		testing.expect(t, tk_wait_exited(find_session(res.created_id).tabs[0].id))
		if command_type(cmd) == "new_claude_session" do testing.expect(t, strings.contains(hx_read(file), cmd.(New_Claude_Session).account == "" ? "global-model" : "private-model"))
	}
	testing.expect(t, !run_command(New_Claude_Session{project_id = pid, harness = .Claude}, RV_UI).ok)
	testing.expect_value(t, hx_read(path), "{")
	cp := ui_control_plane_gather(atlas = false, settings = false)
	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}}) {
		text, _ := ui_view_json(&state, "settings", scope, &cp)
		testing.expect_value(t, json_path(text, "project_harnesses_invalid"), "true")
		testing.expect(t, !strings.contains(text, path) && !strings.contains(text, "cannot read project harness settings"))
	}
	reset, why := parse_command(`{"type":"reset_project_harnesses"}`, context.temp_allocator)
	if !testing.expect_value(t, why, "") do return
	for caller in ([]Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}, {kind = .Mod}, RV_SCRIPT, RV_CONTROL, {kind = .Internal}}) {
		testing.expect(t, !run_command(reset, caller).ok && hx_read(path) == "{")
	}
	fixed := run_command(reset, RV_UI)
	if !testing.expect(t, fixed.ok && json_path(hx_read(path), "v") == "1", fixed.error) do return
	cp = ui_control_plane_gather(atlas = false, settings = false)
	text, _ := ui_view_json(&state, "settings", {}, &cp)
	testing.expect_value(t, json_path(text, "project_harnesses_invalid"), "false")
	testing.expect_value(t, json_path(text, "undo.area"), "harnesses")
	testing.expect_value(t, json_path(text, "undo.project_id"), "0")
	testing.expect_value(t, json_path(text, "undo.change_id"), json_path(fixed.data, "change_id"))
	started := run_command(New_Claude_Session{project_id = pid, harness = .Claude}, RV_UI)
	testing.expect(t, started.ok && tk_wait_exited(find_session(started.created_id).tabs[0].id))
	testing.expect(t, run_command(Ledger_Undo{change_id = cp.undo_change}, RV_UI).ok)
	testing.expect_value(t, hx_read(path), "{")
}

@(test)
claude_bridge_mirror_evidence :: proc(t: ^testing.T) {
	user :: `{"type":"user","entrypoint":"cli","version":"2.1.83","gitBranch":"HEAD","slug":"calm-blue-river","message":{"role":"user","content":"hello"}}` + "\n"
	reply :: `{"type":"assistant","requestId":"req_syn_abcdef012345456789abcdef","message":{"role":"assistant","id":"msg_syn_0123456789ab4def81234567"}}` + "\n"
	sdk :: `{"type":"assistant","entrypoint":"sdk-cli","message":{"role":"assistant","id":"msg_real"}}` + "\n"
	resumed :: `{"type":"user","entrypoint":"cli","promptId":"interactive","message":{"role":"user","content":"continue"}}` + "\n"
	testing.expect(t, claude_bridge_mirror(user + reply + sdk))
	pair :: user + reply
	for text in ([]string{user + sdk, reply + user, pair + resumed, pair + "{\n", pair[:len(pair) - 3]}) {
		testing.expect(t, !claude_bridge_mirror(text))
	}
	for field in ([]string{"cli", "2.1.83", "HEAD", "calm-blue-river", "requestId", "msg_syn_", "abcdef012345456789abcdef"}) {
		changed, _ := strings.replace_all(user + reply, field, "", context.temp_allocator)
		testing.expect(t, !claude_bridge_mirror(changed), field)
	}
	quoted, _ := strings.replace_all(user, "hello", `msg_syn_0123456789ab4def81234567 req_syn_abcdef012345456789abcdef`, context.temp_allocator)
	testing.expect(t, !claude_bridge_mirror(strings.concatenate({quoted, sdk}, context.temp_allocator)))
}
