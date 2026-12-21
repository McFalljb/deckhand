package main

// Codex CLI tabs (codex.odin, codex_disk.odin; `./build.sh test`). Shared State, one thread,
// harmless stand-in processes (DECKHAND_CODEX_CMD), purely synthetic temp fixtures, never real codex.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"

@(private = "file")
CX_UI :: core.Caller{kind = .UI}
@(private = "file")
CX_SCRIPT :: core.Caller{kind = .Script}
@(private = "file")
CX_CONTROL :: core.Caller{kind = .Control}
@(private = "file")
CX_HUB :: core.Caller{kind = .UI, hub = true}
@(private = "file")
CX_INTERNAL :: core.Caller{kind = .Internal}

// CLI path exercising quotes, backslash, space, and equals sign in TOML & sh quoting.
@(private = "file")
CX_CLI :: `/tmp/De"ck h=and/it's\x/deckhand-cli`

@(private = "file")
Cx_Env :: struct {
	root, home, data, out, argf, envf, stdinf: string,
}

@(private = "file")
cx_mkdir :: proc(root, rel: string) -> string {
	d := fmt.tprintf("%s/%s", root, rel)
	os.make_directory_all(d)
	return d
}

@(private = "file")
cx_write :: proc(path, text: string) {
	if i := strings.last_index_byte(path, '/'); i > 0 do os.make_directory_all(path[:i])
	_ = os.write_entire_file(path, transmute([]u8)text)
}

@(private = "file")
cx_fake_install :: proc(dir, v: string) -> string {
	pkg := fmt.tprintf("%s/lib/node_modules/@openai/codex", dir)
	os.make_directory_all(fmt.tprintf("%s/bin", pkg))
	os.make_directory_all(fmt.tprintf("%s/bin", dir))
	cx_write(fmt.tprintf("%s/package.json", pkg), fmt.tprintf(`{{"name":"@openai/codex","version":"%s"}}`, v))
	cx_write(fmt.tprintf("%s/bin/codex.js", pkg), "#!/bin/sh\nexit 1\n")
	link := fmt.tprintf("%s/bin/codex", dir)
	os.remove(link)
	posix.symlink(strings.clone_to_cstring(fmt.tprintf("%s/bin/codex.js", pkg), context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator))
	return link
}

@(private = "file")
cx_cache_clear :: proc() {
	when core.TEST_HOOKS do core.codex_disk_cache_clear()
}

@(private = "file")
cx_drain_scan :: proc() {
	for _ in 0 ..< 2000 {
		core.inbox_drain()
		if core.scan_thread == nil do break
		time.sleep(5 * time.Millisecond)
	}
}

// Isolated LIFO cleanup fixture for Codex tests:
//   1. Drain workers & reset caches/reload/closed_tabs/login/state (under heap_allocator).
//   2. Restore all env vars (tk_env), then remove isolated temp root (tk_dir).
//   3. free_all(context.temp_allocator) runs last.
@(private = "file")
cx_begin :: proc(t: ^testing.T, version := "0.167.2") -> (env: Cx_Env, alloc: runtime.Allocator) {
	testing.cleanup(t, proc(_: rawptr) {free_all(context.temp_allocator)}, nil)
	root := core.tk_dir(t, "dh-cx")
	env = {
		root   = root,
		home   = cx_mkdir(root, "home"),
		data   = cx_mkdir(root, "data"),
		out    = cx_mkdir(root, "out"),
		argf   = fmt.tprintf("%s/out/argv", root),
		envf   = fmt.tprintf("%s/out/env", root),
		stdinf = fmt.tprintf("%s/out/stdin", root),
	}
	wd, _ := os.get_working_directory(context.temp_allocator)
	core.tk_env(t, "HOME", env.home)
	core.tk_env(t, "DECKHAND_DATA_DIR", env.data)
	core.tk_env_unset(t, "CODEX_HOME")
	core.tk_env(t, "CLAUDE_CONFIG_DIR", fmt.tprintf("%s/no-claude", root))
	core.tk_env_unset(t, "CLAUDE_CODE_PROJECT_DIR_NAME")
	core.tk_env(t, "PI_CODING_AGENT_DIR", cx_mkdir(root, "no-pi"))
	core.tk_env(t, "COPILOT_HOME", cx_mkdir(root, "no-copilot"))
	core.tk_env(t, "XDG_CONFIG_HOME", cx_mkdir(root, "xdg"))
	core.tk_env(t, "SHELL", "/bin/sh")
	core.tk_env(t, "DECKHAND_CMD", "sleep 30")
	core.tk_env(t, "DECKHAND_CLAUDE_CMD", "sleep 30")
	core.tk_env(t, "DECKHAND_CODEX_CMD", "sleep 30")
	core.tk_env(t, "DECKHAND_CODEX_BIN", cx_fake_install(cx_mkdir(root, "bin"), version))
	core.tk_env(t, "DECKHAND_CLAUDE_PLUGIN", fmt.tprintf("%s/integrations/claude-code", wd))
	core.tk_env_keep(t, "DECKHAND_RUNTIME_DIR")

	Saved :: struct {home_root: string, disk_gap: time.Duration, entries_max: int}
	saved := new_clone(Saved{core.home_root, core.codex_disk_gap, core.codex_disk_dir_entries_max}, runtime.heap_allocator())
	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		s := (^Saved)(p)
		cx_drain_scan()
		core.claude_disk_wait()
		cx_cache_clear()
		core.claude_reload_watch_reset()
		core.dead_tab_reset()
		closed_tabs_clear()
		core.harness_installed_probe[.Claude] = nil
		core.harness_installed_probe[.Codex] = nil
		core.harness_cli_override = ""
		core.codex_login_set(.Unknown)
		core.codex_disk_gap = s.disk_gap
		core.codex_disk_dir_entries_max = s.entries_max
		core.home_root = s.home_root
		delete(state.settings.home_dir)
		state.settings.home_dir = ""
		state.settings.codex_full_access = false
		clear(&state.settings.codex_accounts)
		clear(&state.settings.claude_accounts)
		_ = tk_window_reset()
		free(s, runtime.heap_allocator())
	}, saved)

	cx_drain_scan()
	core.claude_disk_wait()
	context.allocator = tk_window_reset()
	core.login_env.children = nil
	core.home_root = env.data
	state.settings.home_dir = strings.clone(fmt.tprintf("%s/no-home", root))
	core.harness_found[.Claude] = .Yes
	core.harness_found[.Codex] = .Yes
	core.codex_login_set(.Signed_In)
	core.harness_cli_override = CX_CLI
	core.claude_status_reset()
	core.claude_reload_watch_reset()
	core.dead_tab_reset()
	closed_tabs_clear()
	cx_cache_clear()
	core.codex_disk_gap = 0
	return env, runtime.heap_allocator()
}

@(private = "file")
cx_check :: proc(t: ^testing.T, loc := #caller_location) {
	when ODIN_TEST {
		testing.expect_value(t, core.codex_runtime_check(), "", loc)
		testing.expect_value(t, core.codex_cache_check(), "", loc)
		testing.expect_value(t, core.claude_accounts_cache_check(.Codex), "", loc)
	}
}

@(private = "file")
cx_capture_cmd :: proc(argf: string, envf := "", tail := "exec sleep 30") -> string {
	if envf == "" do return fmt.tprintf(`printf '%%s\n' "$@" > '%s.tmp'; mv '%s.tmp' '%s'; %s`, argf, argf, argf, tail)
	return fmt.tprintf(`printf '%%s\n' "$@" > '%s.tmp'; mv '%s.tmp' '%s'; env > '%s.tmp'; mv '%s.tmp' '%s'; %s`, argf, argf, argf, envf, envf, envf, tail)
}

@(private = "file")
cx_codex_session :: proc(t: ^testing.T, root, tag: string) -> (dir: string, sess, tab: u64) {
	dir = cx_mkdir(root, tag)
	pid := core.run_command(core.Add_Project{cwd = dir}, CX_UI).created_id
	r := core.run_command(core.New_Claude_Session{project_id = pid, harness = .Codex}, CX_UI)
	testing.expect(t, r.ok, r.error)
	s := core.find_session(r.created_id)
	if !testing.expect(t, s != nil && len(s.tabs) > 0, "codex session") do return dir, 0, 0
	return dir, s.id, s.tabs[0].id
}

@(private = "file")
cx_wait_file :: proc(path: string) -> string {
	for _ in 0 ..< 2000 {
		if data, err := os.read_entire_file(path, context.temp_allocator); err == nil && len(data) > 0 do return string(data)
		time.sleep(5 * time.Millisecond)
	}
	return ""
}

// ---- 3. Session lifecycle, resume, hub forwarding, and full-access confirmation ----

@(test)
codex_session_hub_and_full_access :: proc(t: ^testing.T) {
	env, alloc := cx_begin(t)
	context.allocator = alloc
	Hit :: enum {Start, Report, Resume_UAF_Safe, Hub_Flow, Full_Access_Gate, Defaults_Matrix}
	hits: bit_set[Hit]

	os.set_env("DECKHAND_CODEX_CMD", fmt.tprintf(`printf '%%s\n' "$@" > '%s.tmp'; env | grep -E '^DECKHAND_(CLAUDE_TAB|SOCKET|CLI)=' | sed 's/=.*//' >> '%s.tmp'; mv '%s.tmp' '%s'; exec sleep 30`, env.argf, env.argf, env.argf, env.argf))
	dir, sess, tab := cx_codex_session(t, env.root, "start")
	s := core.find_session(sess)
	_, tb, ct := core.agent_tab_of(tab)
	testing.expect(t, s.agent == .Claude && ct != nil && ct.harness == .Codex && tb.title == "Codex" && ct.account == core.codex_home() && len(ct.args) == 0)
	snap := core.state_json()
	testing.expect(t, core.json_path(snap, "open_sessions.0.tabs.0.harness") == "codex" && core.json_path(snap, "codex_installed") == "true" && core.open_session_title(s) == "Untitled Codex session")
	got := cx_wait_file(env.argf)
	testing.expect(t, strings.has_prefix(got, fmt.tprintf("--no-daemon\n-C\n%s\n", dir)) && strings.contains(got, "hooks.state={") && (strings.contains(got, "DECKHAND_CLAUDE_TAB") || !core.socket_running()), got)
	testing.expect(t, !strings.contains(got, "--no-alt-screen"), got) // Codex's own default screen: Deckhand passes no --no-alt-screen
	testing.expect_value(t, len(state.claude_history), 0)
	r := core.run_command(core.Claude_Prompt{tab_id = tab, text = "hello"}, CX_CONTROL)
	testing.expect(t, r.ok && core.json_path(r.data, "waits") == "Codex is starting (or a dialog of its own is open)")
	cx_check(t)
	hits += {.Start}

	// Lazy SessionStart report + Turn_Report + cross-harness Claude report refusal
	testing.expect(t, !core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = "abc-1"}, CX_SCRIPT).ok)
	sid := "01a1d0d6-5353-7ff3-9308-ff91070ad530"
	r = core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = sid, source = "startup", transcript_path = "/Users/u/.codex/sessions/2026/11/12/x.jsonl", model = "gpt-5.5"}, CX_SCRIPT)
	testing.expect(t, r.ok && r.data == "")
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "submitted", title = "Fix the login bug"}, CX_SCRIPT)
	rec := state.claude_history[0]
	testing.expect(t, rec.harness == .Codex && rec.id == sid && rec.account == core.codex_home() && rec.transcript == "" && rec.title == "Fix the login bug")
	testing.expect(t, core.find_session(sess).pi_session_id == sid && core.json_path(core.state_json(), "claude_sessions.0.harness") == "codex" && strings.contains(core.claude_tab_tip(core.find_session(sess).tabs[0]), "Codex · model gpt-5.5"))
	cl := core.run_command(core.New_Claude_Tab{session = sess, harness = .Claude}, CX_UI)
	core.run_command(core.Close_Tab{tab_id = tab}, CX_INTERNAL)
	testing.expect_value(t, core.run_command(core.Claude_Session_Report{tab_id = cl.created_id, session_id = sid}, CX_SCRIPT).error, "that id is another harness's conversation")
	cx_check(t)
	hits += {.Report}

	// Close & resume from history (exercises Claude_Resume UAF fix + codex_account_last invariant)
	core.run_command(core.Close_Session{session = sess}, CX_INTERNAL)
	delete(state.settings.codex_account_last, runtime.heap_allocator())
	state.settings.codex_account_last = ""
	os.remove(env.argf)
	os.set_env("DECKHAND_CODEX_CMD", cx_capture_cmd(env.argf))
	r = core.run_command(core.Claude_Resume{claude_session_id = sid}, CX_UI)
	testing.expect(t, r.ok, r.error)
	testing.expect(t, strings.has_prefix(cx_wait_file(env.argf), fmt.tprintf("resume\n%s\n--no-daemon\n-C\n", sid)))
	testing.expect_value(t, state.settings.codex_account_last, core.codex_home())
	testing.expect_value(t, core.run_command(core.Claude_Resume{claude_session_id = sid}, CX_UI).created_id, r.created_id)
	rs, _, _ := core.find_tab(r.created_id)
	for bad in ([]struct {cmd: core.New_Claude_Tab, caller: core.Caller, want: string}{
		{{session = rs.id, resume = sid, harness = .Claude}, CX_UI, "that id is another harness's conversation"},
		{{session = rs.id, harness = .Codex, args = {"exec"}}, CX_UI, core.CODEX_NOT_A_FLAG},
		{{session = rs.id, harness = .Codex, args = {"-m", "o3"}}, CX_CONTROL, "only the user sets Codex's flags"},
		{{session = rs.id, harness = .Codex, account = "/x"}, CX_UI, ""},
		{{session = rs.id, harness = .Codex, resume = "--last"}, CX_UI, "resume must be a Codex session id"},
	}) {
		br := core.run_command(bad.cmd, bad.caller)
		testing.expect(t, !br.ok && (bad.want == "" || br.error == bad.want), br.error)
	}
	cx_check(t)
	core.run_command(core.Close_Session{session = rs.id}, CX_INTERNAL)
	hits += {.Resume_UAF_Safe}

	// Hub forwarding: local CLI trust hash, local full-access default, hub refusals & hub resume
	hdir := cx_mkdir(env.root, "hub")
	hpid := core.run_command(core.Add_Project{cwd = hdir}, CX_UI).created_id
	os.remove(env.argf)
	hr := core.run_command(core.New_Claude_Session{project_id = hpid, harness = .Codex}, CX_HUB)
	hs := core.find_session(hr.created_id)
	testing.expect(t, hr.ok && hs != nil && core.tab_harness(hs.tabs[0]) == .Codex)
	got = cx_wait_file(env.argf)
	testing.expect(t, strings.has_prefix(got, fmt.tprintf("--no-daemon\n-C\n%s\n", hdir)) && strings.contains(got, core.codex_hook_hash("stop", core.codex_hook_command(CX_CLI, "codex-stop"), core.CODEX_HOOK_TIMEOUT)))
	state.settings.codex_full_access = true
	os.remove(env.argf)
	testing.expect(t, core.run_command(core.New_Claude_Tab{session = hs.id, harness = .Codex}, CX_HUB).ok)
	state.settings.codex_full_access = false
	testing.expect(t, strings.has_prefix(cx_wait_file(env.argf), "--dangerously-bypass-approvals-and-sandbox\n--no-daemon\n"))
	testing.expect(t, !core.run_command(core.New_Claude_Tab{session = hs.id, harness = .Codex, args = {"--no-daemon"}}, CX_HUB).ok)
	testing.expect(t, !core.run_command(core.New_Claude_Tab{session = hs.id, harness = .Codex, account = "/x"}, CX_HUB).ok)
	hsid := "01a1d0d6-5353-7ff3-9308-ff91070ad5aa"
	core.run_command(core.Claude_Session_Report{tab_id = hs.tabs[0].id, session_id = hsid}, CX_SCRIPT)
	core.run_command(core.Close_Session{session = hs.id}, CX_INTERNAL)
	os.remove(env.argf)
	testing.expect(t, core.run_command(core.Open_Session_Cmd{project_id = hpid, pi_session_id = hsid}, CX_HUB).ok)
	testing.expect(t, strings.has_prefix(cx_wait_file(env.argf), fmt.tprintf("resume\n%s\n--no-daemon\n", hsid)))
	cx_check(t)
	hits += {.Hub_Flow}

	// Full-access confirmation gate + pure codex_with_defaults matrix + real UI vs Script spawn check
	action_run("codex_full_access")
	core.inbox_drain()
	testing.expect(t, !state.settings.codex_full_access && len(state.pending_confirmations) == 1)
	if len(state.pending_confirmations) == 1 {
		p := state.pending_confirmations[0]
		testing.expect_value(t, p.summary, core.CODEX_FULL_ACCESS_CONFIRM)
		testing.expect(t, core.run_command(core.Set_Claude_Default_Flags{skip_permissions = true, harness = .Codex, confirm = p.token}, CX_UI).ok)
		hits += {.Full_Access_Gate}
	}
	testing.expect(t, state.settings.codex_full_access && !state.settings.claude_skip_permissions)
	for c in ([]struct {in_: []string, bypass: bool}{
		{{"-m", "o3"}, true},
		{{"-a", "never"}, false},
		{{`-capproval_policy="on-request"`}, false},
		{{`--config=sandbox_mode="read-only"`}, false},
		{{`-c sandbox_workspace_write.network_access=false`}, false},
	}) {
		joined := strings.join(core.codex_with_defaults(c.in_), "\n", context.temp_allocator)
		testing.expectf(t, strings.contains(joined, "--dangerously-bypass-approvals-and-sandbox") == c.bypass, "%v -> %q", c.in_, joined)
		hits += {.Defaults_Matrix}
	}
	os.remove(env.argf)
	testing.expect(t, core.run_command(core.New_Claude_Session{project_id = hpid, harness = .Codex, args = {"-m", "o3"}}, CX_UI).ok)
	testing.expect(t, strings.has_prefix(cx_wait_file(env.argf), "-m\no3\n--dangerously-bypass-approvals-and-sandbox\n--no-daemon\n"))
	os.remove(env.argf)
	testing.expect(t, core.run_command(core.New_Claude_Session{project_id = hpid, harness = .Codex}, CX_SCRIPT).ok)
	s_got := cx_wait_file(env.argf)
	testing.expect(t, strings.has_prefix(s_got, "--no-daemon\n") && !strings.contains(s_got, "bypass"))
	cx_check(t)
	testing.expect_value(t, hits, bit_set[Hit]{.Start, .Report, .Resume_UAF_Safe, .Hub_Flow, .Full_Access_Gate, .Defaults_Matrix})
}

// ---- 7. Wire round-trips, workspace persistence & reopen closed tab ----

@(test)
codex_wire_persist_and_reopen :: proc(t: ^testing.T) {
	env, alloc := cx_begin(t)
	context.allocator = alloc
	Hit :: enum {Wire, Workspace_Roundtrip, Restore_Matrix, Reopen}
	hits: bit_set[Hit]

	for wc in ([]core.Command{core.New_Claude_Session{project_id = 3, harness = .Codex}, core.New_Claude_Tab{session = 2, harness = .Codex}}) {
		js := core.command_wire_json(wc)
		back, perr := core.parse_command(js, context.temp_allocator)
		testing.expect_value(t, perr, "")
		#partial switch x in back {
		case core.New_Claude_Session: testing.expect_value(t, x.harness, core.Harness.Codex)
		case core.New_Claude_Tab:     testing.expect_value(t, x.harness, core.Harness.Codex)
		case:                         testing.fail_now(t, js)
		}
	}
	_, bad_err := core.parse_command(`{"type":"new_claude_tab","session":1,"harness":"gpt"}`, context.temp_allocator)
	testing.expect_value(t, bad_err, "harness must be claude, codex, agy or copilot")
	testing.expect(t, strings.contains(core.command_json(core.New_Claude_Session{project_id = 3, harness = .Codex}, true), `"harness":"codex"`) && !strings.contains(core.command_wire_json(core.New_Claude_Session{project_id = 3, harness = .Claude}), "harness"))
	hits += {.Wire}

	_, sess, tab := cx_codex_session(t, env.root, "persist")
	sid := "01a1d0d6-5353-7ff3-9308-ff91070ad530"
	core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = sid}, CX_SCRIPT)
	saved := core.workspace_json()
	testing.expect(t, strings.contains(saved, `"kind":"codex"`) && strings.contains(saved, `"codex":true`))
	pid := core.find_session(sess).project_id
	core.run_command(core.Close_Session{session = sess}, CX_INTERNAL)
	clear(&state.claude_history)
	testing.expect_value(t, core.workspace_restore(saved), "")
	testing.expect(t, len(state.claude_history) == 1 && state.claude_history[0].harness == .Codex)
	core.harness_installed_probe[.Claude] = proc() -> bool {return false}
	core.harness_found[.Claude] = .No
	found := false
	for &o in state.open_sessions do if o.project_id == pid && o.pi_session_id == sid {
		testing.expect(t, core.tab_harness(o.tabs[0]) == .Codex && o.tabs[0].status == .Not_Started)
		core.focus_session(o.id, CX_UI)
		testing.expect(t, o.tabs[0].status != .Not_Started && o.tabs[0].status != .Exited)
		found = true
	}
	core.harness_installed_probe[.Claude] = nil
	core.harness_found[.Claude] = .Yes
	testing.expect(t, found)
	hits += {.Workspace_Roundtrip}

	// Restore validation: bad UUID & refused flag rejected without partial session; valid flags kept
	n := len(state.open_sessions)
	testing.expect(t, !core.run_command(core.Restore_Session{project_id = pid, pi_session_id = "abc-1", agent = .Claude, tabs = {{kind = .Claude, claude_id = "abc-1", harness = .Codex}}}, CX_INTERNAL).ok)
	bid := "01a1d0d6-5353-7ff3-9308-ff91070ad5ff"
	testing.expect(t, !core.run_command(core.Restore_Session{project_id = pid, pi_session_id = bid, agent = .Claude, tabs = {{kind = .Claude, claude_id = bid, harness = .Codex, args = {"--no-daemon"}}, {kind = .Shell}}}, CX_INTERNAL).ok)
	testing.expect_value(t, len(state.open_sessions), n)
	fid := "01a1d0d6-5353-7ff3-9308-ff91070ad5fe"
	r := core.run_command(core.Restore_Session{project_id = pid, pi_session_id = fid, agent = .Claude, tabs = {{kind = .Claude, claude_id = fid, harness = .Codex, args = {"-m", "o3"}}, {kind = .Claude, harness = .Codex, args = {"--search"}}}}, CX_INTERNAL)
	if s := core.find_session(r.created_id); testing.expect(t, r.ok && s != nil && len(s.tabs) == 2) {
		testing.expect(t, strings.join(s.tabs[0].kind.(core.Agent_Tab).args, " ", context.temp_allocator) == "-m o3" && strings.join(s.tabs[1].kind.(core.Agent_Tab).args, " ", context.temp_allocator) == "--search")
	}
	core.run_command(core.Claude_Restore_History{records = {
		{id = "01a1d0d6-5353-7ff3-9308-ff91070ad5fd", project = "/w/p", cwd = "/w/p", harness = .Codex, args = {"-m", "o3"}},
		{id = "01a1d0d6-5353-7ff3-9308-ff91070ad5fc", project = "/w/p", cwd = "/w/p", harness = .Codex, args = {"--no-daemon"}},
	}}, CX_INTERNAL)
	rec_ok, _ := core.agent_record("01a1d0d6-5353-7ff3-9308-ff91070ad5fd")
	rec_bad, _ := core.agent_record("01a1d0d6-5353-7ff3-9308-ff91070ad5fc")
	testing.expect(t, rec_ok != nil && len(rec_ok.args) == 2 && rec_bad == nil)
	hits += {.Restore_Matrix}

	// Reopen closed tab preserves Codex harness
	state.settings.confirm_close[.Claude] = .Never
	r2 := core.run_command(core.New_Claude_Session{project_id = pid, harness = .Codex}, CX_UI)
	r3 := core.run_command(core.New_Claude_Tab{session = r2.created_id, harness = .Codex}, CX_UI)
	rsid := "01a1d0d6-5353-7ff3-9308-ff91070ad5ab"
	core.run_command(core.Claude_Session_Report{tab_id = r3.created_id, session_id = rsid}, CX_SCRIPT)
	close_tab_click(r3.created_id)
	core.inbox_drain()
	closed_tabs_settle()
	state.current_session = r2.created_id
	action_run("reopen_closed_tab")
	core.inbox_drain()
	_, rtb, _ := core.find_tab(core.agent_tab_of_session(rsid))
	testing.expect(t, rtb != nil && core.tab_harness(rtb^) == .Codex)
	cx_check(t)
	hits += {.Reopen}
	testing.expect_value(t, hits, bit_set[Hit]{.Wire, .Workspace_Roundtrip, .Restore_Matrix, .Reopen})
}
