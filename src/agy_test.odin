package main

// Antigravity tabs (core/agy.odin; `./build.sh test`). As codex_test.odin: shared State, one thread,
// a shell line stands in for agy (DECKHAND_AGY_CMD); never the real agy. AGY_TAB_CMD itself runs
// under /bin/sh with a stub agy on a PATH of its own and a fake HOME.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"

@(private = "file")
AG_UI :: core.Caller{kind = .UI}
@(private = "file")
AG_SCRIPT :: core.Caller{kind = .Script}

@(private = "file")
ag_dir :: proc(tag: string) -> string {
	d := fmt.aprintf("%s/deckhand-agy-%s-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), tag, time.now()._nsec)
	os.make_directory_all(d)
	buf: [posix.PATH_MAX]u8
	r := posix.realpath(strings.clone_to_cstring(d, context.temp_allocator), raw_data(buf[:]))
	return r != nil ? strings.clone(string(r)) : d
}

// What the stand-in writes: its argv (one a line) and its environment, then it sleeps.
@(private = "file")
ag_cmd :: proc(dir: string) -> string {
	args := fmt.tprintf("%s/args", dir)
	return fmt.tprintf(`printf '%%s\n' "$@" > '%s.tmp'; env > '%s/env'; mv '%s.tmp' '%s'; exec sleep 30`, args, dir, args, args)
}

@(private = "file")
ag_saved_data: string
@(private = "file")
ag_saved_data_ok: bool
@(private = "file")
ag_saved_disable_upd: string
@(private = "file")
ag_saved_disable_upd_ok: bool
@(private = "file")
ag_saved_file_tok: string
@(private = "file")
ag_saved_file_tok_ok: bool
@(private = "file")
ag_data_tmp: string

@(private = "file")
ag_reset :: proc() -> runtime.Allocator {
	context.allocator = runtime.heap_allocator()
	for _, t in core.terms {
		core.term_free(t)
		free(t)
	}
	clear(&core.terms)
	core.inbox_drain()
	state^ = core.State {
		layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT},
	}
	core.persist = {}
	core.platform = {quit = proc() {}}
	win_os = {set_clipboard = proc(s: string) {}}
	ag_saved_data, ag_saved_data_ok = os.lookup_env("DECKHAND_DATA_DIR", runtime.heap_allocator())
	ag_saved_disable_upd, ag_saved_disable_upd_ok = os.lookup_env("AGY_CLI_DISABLE_AUTO_UPDATE", runtime.heap_allocator())
	ag_saved_file_tok, ag_saved_file_tok_ok = os.lookup_env("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", runtime.heap_allocator())
	ag_data_tmp = ag_dir("data")
	os.set_env("DECKHAND_DATA_DIR", ag_data_tmp)
	os.unset_env("AGY_CLI_DISABLE_AUTO_UPDATE")
	os.unset_env("AGY_CLI_FORCE_FILE_TOKEN_STORAGE")
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	os.set_env("DECKHAND_CLAUDE_CMD", "sleep 30")
	os.set_env("DECKHAND_AGY_CMD", "sleep 30")
	core.harness_found[.Agy] = .Yes
	core.claude_status_reset()
	core.agy_accounts_gen += 1
	return runtime.heap_allocator()
}

@(private = "file")
ag_done :: proc() {
	os.unset_env("DECKHAND_AGY_CMD")
	if ag_saved_data_ok do os.set_env("DECKHAND_DATA_DIR", ag_saved_data)
	else do os.unset_env("DECKHAND_DATA_DIR")
	if ag_saved_disable_upd_ok do os.set_env("AGY_CLI_DISABLE_AUTO_UPDATE", ag_saved_disable_upd)
	else do os.unset_env("AGY_CLI_DISABLE_AUTO_UPDATE")
	if ag_saved_file_tok_ok do os.set_env("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", ag_saved_file_tok)
	else do os.unset_env("AGY_CLI_FORCE_FILE_TOKEN_STORAGE")
	core.harness_found[.Agy] = .Unknown
	core.agy_accounts_gen += 1
}

@(private = "file")
ag_read_after :: proc(path: string, ms: int) -> string {
	for _ in 0 ..< max(1, ms / 50) {
		if data, err := os.read_entire_file(path, context.temp_allocator); err == nil && len(data) > 0 do return string(data)
		time.sleep(50 * time.Millisecond)
	}
	data, _ := os.read_entire_file(path, context.temp_allocator)
	return string(data)
}

// ---- the user's flags ----

// Only flags looked at against agy 1.5.18's --help; never one that picks another conversation,
// folder or project, print mode or a remote session, nor a word (a subcommand or a prompt).
@(test)
agy_user_flags :: proc(t: ^testing.T) {
	ok := [][]string{
		{},
		{"--model", "gemini-4-neon-high"},
		{"--model=gemini-4-neon-high", "--effort", "high"},
		{"--mode", "plan"},
		{"--mode=accept-edits", "--sandbox"},
		{"--dangerously-skip-permissions"},
		{"--sandbox=false"},
		{"--add-dir", "/w/other", "--add-dir=/w/third", "--agent", "reviewer"},
	}
	for a in ok do testing.expectf(t, core.agy_args_check(a) == "", "%v: %s", a, core.agy_args_check(a))
	bad := [][2]string{
		{"--print", "--print is refused: print mode is not a tab"},
		{"-p", "-p is refused: print mode is not a tab"},
		{"--conversation", "--conversation is refused: Deckhand resumes the tab's own conversation"},
		{"--resume=x", "--resume is refused: Deckhand resumes the tab's own conversation"},
		{"-r", "-r is refused: Deckhand resumes the tab's own conversation"},
		{"-c", "-c is refused: it would pick another conversation than the tab's"},
		{"--continue", "--continue is refused: it would pick another conversation than the tab's"},
		{"--settings={}", "--settings is refused: per-run settings are Deckhand's to set"},
		{"--project", "--project is refused: projects are agy's own, not per tab"},
		{"--new-project", "--new-project is refused: projects are agy's own, not per tab"},
		{"--remote-agent", "--remote-agent is refused: a remote agent runs elsewhere, not in this tab"},
		{"--remote-control", "--remote-control is refused: a remote connection is not the tab's"},
		{"--gemini_dir=/x", "--gemini_dir is refused: Deckhand picks agy's folder"},
		{"--gemini-dir=/x", "--gemini-dir is refused: Deckhand picks agy's folder"},
		{"--app_data_dir", "--app_data_dir is refused: Deckhand picks agy's folder"},
		{"--app-data-dir", "--app-data-dir is refused: Deckhand picks agy's folder"},
	}
	for b in bad do testing.expect_value(t, core.agy_args_check({b[0]}), b[1])
	// a word: a subcommand (acp, plugin, update…) or a prompt
	testing.expect(t, strings.contains(core.agy_args_check({"update"}), "is not a flag"))
	testing.expect(t, strings.contains(core.agy_args_check({"--model", "x", "plugin"}), "is not a flag"))
	// a flag not looked at yet, a single-dash spelling of a long one
	testing.expect(t, strings.contains(core.agy_args_check({"--log-file", "/tmp/x"}), "not a flag Deckhand passes"))
	testing.expect(t, strings.contains(core.agy_args_check({"-model", "x"}), "not a flag Deckhand passes"))
	testing.expect(t, strings.contains(core.agy_args_check({"-i", "hi"}), "not a flag Deckhand passes"))
	// a value is never the next flag, and a switch takes none but true or false
	testing.expect_value(t, core.agy_args_check({"--model"}), "--model needs a value")
	testing.expect_value(t, core.agy_args_check({"--model", "--sandbox"}), "--model needs a value")
	testing.expect_value(t, core.agy_args_check({"--model="}), "--model needs a value")
	testing.expect(t, strings.contains(core.agy_args_check({"--sandbox=yes"}), "is a switch"))
	testing.expect(t, strings.contains(core.agy_args_check({"--x\ny"}), "line break"))
	many := make([]string, core.CLAUDE_ARGS_MAX + 1, context.temp_allocator)
	for &m in many do m = "--sandbox"
	testing.expect(t, strings.contains(core.agy_args_check(many), "at most"))
	// the harness's rule is this one (Default flags, the palette's row)
	testing.expect_value(t, core.harness_args_check(.Agy, {"--print"}), "--print is refused: print mode is not a tab")
}

// The arguments after agy: the tab's conversation (a UUID only), then the user's flags.
@(test)
agy_argv :: proc(t: ^testing.T) {
	args, why := core.agy_args("", {"--model", "m"})
	testing.expect_value(t, why, "")
	testing.expect_value(t, strings.join(args, " ", context.temp_allocator), "--model m")
	id := "1d912ae1-12cd-4c23-bb7c-626eef3fcddc"
	args, why = core.agy_args(id, {"--sandbox"})
	testing.expect_value(t, why, "")
	testing.expect_value(t, strings.join(args, " ", context.temp_allocator), fmt.tprintf("--conversation %s --sandbox", id))
	_, why = core.agy_args("--continue", nil)
	testing.expect_value(t, why, "not an Antigravity conversation id")
	_, why = core.agy_args("", {"-c"})
	testing.expect(t, why != "")
	testing.expect(t, core.agy_id_ok(id) && !core.agy_id_ok("abc") && !core.agy_id_ok(""))
}

// AGY_TAB_CMD under /bin/sh: agy from PATH, else ~/.local/bin; --gemini_dir (when _dh_agy_dir is
// set) and --app_data_dir antigravity-acp when that agy takes them (its `help` exits 0), else
// fallback with a note; not found: how to install it, exit 127.
@(test)
agy_tab_cmd_script :: proc(t: ^testing.T) {
	run_script :: proc(script, home, path: string, args: ..string) -> (out: string, code: i32) {
		argv := make([dynamic]string, context.temp_allocator)
		append(&argv, "/usr/bin/env", "-i", fmt.tprintf("HOME=%s", home), fmt.tprintf("PATH=%s", path), "/bin/sh", "-c", script, "agy")
		append(&argv, ..args)
		desc := os.Process_Desc{command = argv[:]}
		state, stdout, stderr, err := os.process_exec(desc, context.temp_allocator)
		if err != nil do return "", -1
		return strings.concatenate({string(stdout), string(stderr)}, context.temp_allocator), i32(state.exit_code)
	}
	run :: proc(home, path: string, args: ..string) -> (out: string, code: i32) {
		return run_script(core.AGY_TAB_CMD, home, path, ..args)
	}
	stub :: proc(dir: string, takes_gemini, takes_app: bool) {
		os.make_directory_all(dir)
		// `help` with --gemini_dir / --app_data_dir: exit 0 or 2; else its argv
		check := "exit 0"
		if !takes_gemini && !takes_app {
			check = `case "$*" in *--gemini_dir*|*--app_data_dir*) echo "flag not defined" >&2; exit 2;; esac; exit 0`
		} else if !takes_gemini {
			check = `case "$*" in *--gemini_dir*) echo "flag not defined: -gemini_dir" >&2; exit 2;; esac; exit 0`
		} else if !takes_app {
			check = `case "$*" in *--app_data_dir*) echo "flag not defined: -app_data_dir" >&2; exit 2;; esac; exit 0`
		}
		script := fmt.tprintf("#!/bin/sh\ncase \"$*\" in *help) %s;; esac\nprintf 'ARGV:%%s\\n' \"$*\"\n", check)
		p := fmt.tprintf("%s/agy", dir)
		_ = os.write_entire_file(p, transmute([]u8)script)
		os.chmod(p, {.Read_User, .Write_User, .Execute_User})
	}
	home := ag_dir("home")
	bin := ag_dir("bin")
	stub(bin, true, true)
	out, code := run(home, fmt.tprintf("%s:/usr/bin:/bin", bin), "--model", "m")
	testing.expect_value(t, code, 0)
	testing.expect_value(t, out, "ARGV:--app_data_dir antigravity-acp --model m\n")
	// with an account folder (spaces included): passes both --gemini_dir and --app_data_dir
	acct_script := fmt.tprintf("_dh_agy_dir='/tmp/my agy/prof'; %s", core.AGY_TAB_CMD)
	out, code = run_script(acct_script, home, fmt.tprintf("%s:/usr/bin:/bin", bin), "--model", "m")
	testing.expect_value(t, code, 0)
	testing.expect_value(t, out, "ARGV:--gemini_dir /tmp/my agy/prof --app_data_dir antigravity-acp --model m\n")
	// an agy that drops --gemini_dir but keeps --app_data_dir: note + --app_data_dir
	no_gem := ag_dir("nogem")
	stub(no_gem, false, true)
	out, code = run_script(acct_script, home, fmt.tprintf("%s:/usr/bin:/bin", no_gem), "--sandbox")
	testing.expect_value(t, code, 0)
	testing.expect(t, strings.contains(out, "does not take --gemini_dir") && strings.has_suffix(out, "ARGV:--app_data_dir antigravity-acp --sandbox\n"), out)
	// an agy that drops both flags: note + plain agy
	old := ag_dir("old")
	stub(old, false, false)
	out, code = run_script(acct_script, home, fmt.tprintf("%s:/usr/bin:/bin", old), "--sandbox")
	testing.expect_value(t, code, 0)
	testing.expect(t, strings.contains(out, "does not take --gemini_dir or --app_data_dir") && strings.has_suffix(out, "ARGV:--sandbox\n"), out)
	out, code = run(home, fmt.tprintf("%s:/usr/bin:/bin", old), "--sandbox")
	testing.expect_value(t, code, 0)
	testing.expect(t, strings.contains(out, "does not take --app_data_dir") && strings.has_suffix(out, "ARGV:--sandbox\n"), out)
	// not on PATH, in ~/.local/bin: started from there, with a line saying so
	stub(fmt.tprintf("%s/.local/bin", home), true, true)
	out, code = run(home, "/usr/bin:/bin")
	testing.expect_value(t, code, 0)
	testing.expect(t, strings.contains(out, "is not on your login shell's PATH") && strings.has_suffix(out, "ARGV:--app_data_dir antigravity-acp\n"), out)
	// nowhere: how to install it
	out, code = run(ag_dir("nohome"), "/usr/bin:/bin")
	testing.expect_value(t, code, 127)
	testing.expect(t, strings.contains(out, "Antigravity (agy) was not found") && strings.contains(out, core.AGY_GET), out)
}

// ---- tabs ----

// A New Antigravity tab: agy with the user's flags only (no token, no socket, no account in its
// environment), titled Antigravity, its harness .Agy; Deckhand types nothing into it.
@(test)
agy_new_tab :: proc(t: ^testing.T) {
	context.allocator = ag_reset()
	defer ag_done()
	dir := ag_dir("tab")
	os.set_env("DECKHAND_AGY_CMD", ag_cmd(dir))
	pid := core.run_command(core.Add_Project{cwd = dir}, AG_UI).created_id
	r := core.run_command(core.New_Claude_Session{project_id = pid, harness = .Agy, args = {"--model", "m"}}, AG_UI)
	testing.expect(t, r.ok, r.error)
	s := core.find_session(r.created_id)
	if s == nil {
		testing.fail_now(t, "no session")
	}
	tab := &s.tabs[0]
	ct, is := tab.kind.(core.Claude_Tab)
	testing.expect(t, is && ct.harness == .Agy && tab.title == "Antigravity", tab.title)
	testing.expect_value(t, core.open_session_harness(s), core.Harness.Agy)
	def_dir := fmt.tprintf("%s/antigravity/profiles/default", ag_data_tmp)
	testing.expect_value(t, ag_read_after(fmt.tprintf("%s/args", dir), 3000), fmt.tprintf("--gemini_dir\n%s\n--app_data_dir\nantigravity-acp\n--model\nm\n", def_dir))
	envs := ag_read_after(fmt.tprintf("%s/env", dir), 1000)
	for no in ([]string{"DECKHAND_CLAUDE_TOKEN", "DECKHAND_SOCKET", "DECKHAND_CLAUDE_TAB", "PI_DESK_", "AGY_CLI_DISABLE_AUTO_UPDATE", "AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "DECKHAND_CLAUDE_ACCOUNT"}) do testing.expectf(t, !strings.contains(envs, no), "%s in an Antigravity tab's environment", no)
	// nothing typed into it: not a held prompt, not anyone's send_text but the user's own; the
	// user's drop (a generated paste from the window) is agy's own rule: here agy (a shell line)
	// has reported no OSC 7501, so it is starting
	pr := core.run_command(core.Claude_Prompt{tab_id = tab.id, text = "hello"}, AG_SCRIPT)
	testing.expect(t, !pr.ok && pr.error == core.AGY_NO_TYPING, pr.error)
	st := core.run_command(core.Send_Text{tab_id = tab.id, text = "hello"}, AG_SCRIPT)
	testing.expect(t, !st.ok && st.error == core.AGY_NO_TYPING, st.error)
	st = core.run_command(core.Send_Text{tab_id = tab.id, text = "hello", generated = true}, AG_SCRIPT)
	testing.expect(t, !st.ok && st.error == core.AGY_NO_TYPING, st.error)
	st = core.run_command(core.Send_Text{tab_id = tab.id, text = "'/tmp/a.txt' ", generated = true}, AG_UI)
	testing.expect(t, !st.ok && st.error == core.AGY_DROP_WHY[.Starting], st.error)
	testing.expect_value(t, core.pane_drop_action(core.pane_drop_tab_of(tab)), core.Pane_Drop.Insert_Prompt)
	testing.expect_value(t, core.claude_paste_message(tab, "Here are my comments."), core.AGY_NO_TYPING)
	// no hooks: never the "hooks aren't running" bar, however long it waits
	later := time.tick_add(time.tick_now(), core.CLAUDE_HOOKS_GRACE + time.Second)
	testing.expect(t, !core.claude_hooks_silent(tab, later), "no hooks bar")
	testing.expect_value(t, core.claude_status_message(tab, later), "")
	// a tab in a pi session, from the session's menu: the same
	n := len(s.tabs)
	r = core.run_command(core.New_Claude_Tab{session = s.id, harness = .Agy}, AG_UI)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, len(core.find_session(s.id).tabs), n + 1)
	// the user's flags only: an agent's are refused; and agy's own rule
	r = core.run_command(core.New_Claude_Tab{session = s.id, harness = .Agy, args = {"--sandbox"}}, AG_SCRIPT)
	testing.expect(t, r.ok, r.error) // a script acts as the user (codex's rule)
	r = core.run_command(core.New_Claude_Tab{session = s.id, harness = .Agy, args = {"--sandbox"}}, core.Caller{kind = .Control})
	testing.expect(t, !r.ok && strings.contains(r.error, "only the user sets Antigravity's flags"), r.error)
	r = core.run_command(core.New_Claude_Tab{session = s.id, harness = .Agy, args = {"-c"}}, AG_UI)
	testing.expect(t, !r.ok && strings.contains(r.error, "-c is refused"), r.error)
	// unknown account is refused; Claude's account commands point to Antigravity accounts
	r = core.run_command(core.New_Claude_Tab{session = s.id, harness = .Agy, account = "/x"}, AG_UI)
	testing.expect(t, !r.ok && strings.contains(r.error, "no such Antigravity account"), r.error)
	r = core.run_command(core.Add_Claude_Account{dir = dir, harness = .Agy}, AG_UI)
	testing.expect(t, !r.ok && r.error == core.AGY_NO_ACCOUNTS, r.error)
	// no permission default of Deckhand's for agy
	r = core.run_command(core.Set_Claude_Default_Flags{skip_permissions = true, harness = .Agy}, AG_UI)
	testing.expect(t, !r.ok, "no full-access default")
	// not installed: refused with how to install it
	core.harness_found[.Agy] = .No
	core.harness_installed_probe[.Agy] = proc() -> bool {return false}
	defer core.harness_installed_probe[.Agy] = nil
	r = core.run_command(core.New_Claude_Tab{session = s.id, harness = .Agy}, AG_SCRIPT)
	testing.expect(t, !r.ok && r.error == core.AGY_MISSING, r.error)
}

// agy says blocked:kind=auth for a moment at every start, then idle: that block is held back until
// agy says something else in that run, so a start never rings the bell or marks the tab unread.
@(test)
agy_start_auth_block_held :: proc(t: ^testing.T) {
	tab := core.Tab{id = 77, kind = core.Claude_Tab{harness = .Agy}}
	auth := core.Prog_Summary{state = .Blocked, kind = .Auth, app = "antigravity", progress = -1}
	idle := core.Prog_Summary{state = .Idle, app = "antigravity", progress = -1}
	defer core.agy_started_forget(77)
	// no start known (adopted from the holder): shown as it comes
	core.agy_started_forget(77)
	testing.expect(t, !core.agy_status_hold(&tab, auth), "no start: shown")
	start := time.tick_now()
	core.agy_started[77] = start
	at :: proc(start: time.Tick, d: time.Duration) -> time.Tick {return time.tick_add(start, d)}
	testing.expect(t, core.agy_status_hold(&tab, auth, at(start, 30 * time.Millisecond)), "the start's sign-in block waits")
	testing.expect(t, core.agy_status_hold(&tab, auth, at(start, core.AGY_AUTH_DEBOUNCE - time.Millisecond)), "still within the debounce")
	testing.expect(t, !core.agy_status_hold(&tab, idle, at(start, 30 * time.Millisecond)), "its idle goes at once")
	testing.expect(t, !core.agy_status_hold(&tab, auth, at(start, core.AGY_AUTH_DEBOUNCE)), "still the latest at 3 s: shown")
	perm := core.Prog_Summary{state = .Blocked, kind = .Permission, app = "antigravity", progress = -1}
	testing.expect(t, !core.agy_status_hold(&tab, perm, at(start, time.Millisecond)), "a permission block is never held")
	// never another harness's tab
	cl := core.Tab{id = 78, kind = core.Claude_Tab{harness = .Claude}}
	testing.expect(t, !core.agy_status_hold(&cl, auth))
	cx := core.Tab{id = 79, kind = core.Claude_Tab{harness = .Codex}}
	testing.expect(t, !core.agy_status_hold(&cx, auth))
}

// workspace.json: an Antigravity tab is kind "agy" (an older Deckhand drops it, never starting
// claude for it) and comes back as one; no Antigravity history entry is ever saved.
@(test)
agy_persist :: proc(t: ^testing.T) {
	context.allocator = ag_reset()
	defer ag_done()
	dir := ag_dir("persist")
	pid := core.run_command(core.Add_Project{cwd = dir}, AG_UI).created_id
	r := core.run_command(core.New_Chat{project_id = pid}, AG_UI)
	testing.expect(t, r.ok, r.error)
	sid := r.created_id
	testing.expect(t, core.run_command(core.New_Claude_Tab{session = sid, harness = .Agy, args = {"--mode", "plan"}}, AG_UI).ok)
	saved := core.workspace_json()
	testing.expect(t, strings.contains(saved, `"kind":"agy"`), saved)
	testing.expect(t, !strings.contains(saved, `"kind":"claude"`), saved)
	// back: a pi session with its Antigravity tab (not started until shown), its flags kept
	pi_id := strings.clone(core.find_session(sid).pi_session_id, context.temp_allocator)
	core.run_command(core.Close_Session{session = sid}, core.Caller{kind = .Internal})
	testing.expect_value(t, core.workspace_restore(saved), "")
	found := false
	for &o in state.open_sessions do if o.pi_session_id == pi_id {
		for tb in o.tabs do if ct, is := tb.kind.(core.Claude_Tab); is {
			testing.expect(t, ct.harness == .Agy && tb.title == "Antigravity" && strings.join(ct.args, " ", context.temp_allocator) == "--mode plan", tb.title)
			found = true
		}
	}
	testing.expect(t, found, "restored as an Antigravity tab")
	// an Antigravity entry in the history (none is made yet) is never written
	append(&state.claude_history, core.Claude_Record{id = strings.clone("1d912ae1-12cd-4c23-bb7c-626eef3fcddc"), project = strings.clone(dir), cwd = strings.clone(dir), harness = .Agy})
	saved = core.workspace_json()
	testing.expect(t, !strings.contains(saved, "1d912ae1-12cd-4c23-bb7c-626eef3fcddc"), saved)
}

// The wires: the command wire's harness "agy"; the state stream's agy_tab, which an older reader
// (that knows claude_tab only) reads as a kind it does not know, never as a Claude Code tab.
@(test)
agy_wires :: proc(t: ^testing.T) {
	for c in ([]core.Command{core.New_Claude_Session{project_id = 3, harness = .Agy}, core.New_Claude_Tab{session = 2, harness = .Agy}}) {
		js := core.command_wire_json(c)
		testing.expect(t, strings.contains(js, `"harness":"agy"`), js)
		back, perr := core.parse_command(js, context.temp_allocator)
		testing.expect_value(t, perr, "")
		#partial switch x in back {
		case core.New_Claude_Session: testing.expect(t, x.harness == .Agy, js)
		case core.New_Claude_Tab:     testing.expect(t, x.harness == .Agy, js)
		case:                         testing.fail_now(t, js)
		}
	}
	b := strings.builder_make(context.temp_allocator)
	tab := core.Tab{id = 7, kind = core.Claude_Tab{harness = .Agy, args = {"--sandbox"}}, title = "Antigravity"}
	core.wire_write(&b, &tab, type_info_of(core.Tab))
	js := strings.clone(strings.to_string(b), context.temp_allocator) // b is written again below
	testing.expect(t, strings.contains(js, `"kind":{"agy_tab":{`) && !strings.contains(js, "claude_tab"), js)
	core.wire_read_budget(js)
	v, err := json.parse_string(js, parse_integers = true, allocator = context.temp_allocator)
	testing.expect_value(t, err, json.Error.None)
	back: core.Tab
	testing.expect_value(t, core.wire_read(v, &back, type_info_of(core.Tab), context.temp_allocator), "")
	bct, is := back.kind.(core.Claude_Tab)
	testing.expect(t, is && bct.harness == .Agy && len(bct.args) == 1, "read back as an Antigravity tab")
	// a Claude and a Codex tab are as before
	strings.builder_reset(&b)
	ctab := core.Tab{id = 8, kind = core.Claude_Tab{harness = .Codex}}
	core.wire_write(&b, &ctab, type_info_of(core.Tab))
	testing.expect(t, strings.contains(strings.to_string(b), `"kind":{"claude_tab":{`) && strings.contains(strings.to_string(b), `"codex":true`), strings.to_string(b))
	// an older reader matches a variant by its type's name: no Tab_Kind type is named Agy_Tab, and a
	// variant it does not know reads as no kind at all (as this reader does with a newer one's)
	for vt in type_info_of(core.Tab_Kind).variant.(runtime.Type_Info_Named).base.variant.(runtime.Type_Info_Union).variants do testing.expect(t, !strings.equal_fold(core.wire_variant_name(vt), core.STATE_WIRE_AGY_TAB))
	newer, _ := strings.replace(js, `"agy_tab"`, `"newer_tab"`, 1, context.temp_allocator)
	core.wire_read_budget(newer)
	v, _ = json.parse_string(newer, parse_integers = true, allocator = context.temp_allocator)
	unknown: core.Tab
	testing.expect_value(t, core.wire_read(v, &unknown, type_info_of(core.Tab), context.temp_allocator), "")
	testing.expect(t, unknown.kind == nil, "a kind it does not know: none")
	// a core says it starts Antigravity tabs
	found := false
	for f in core.CORE_FEATURES do if f == core.FEATURE_AGY_TABS do found = true
	testing.expect(t, found, "agy_tabs in the hello's features")
}

// The words and marks each harness's switch places (tab_harness.odin): Antigravity's own, never
// Claude Code's.
@(test)
agy_words :: proc(t: ^testing.T) {
	testing.expect_value(t, core.harness_short(.Agy), "Antigravity")
	testing.expect_value(t, core.harness_title(.Agy), "Antigravity")
	testing.expect_value(t, core.harness_word(.Agy), "agy")
	testing.expect_value(t, core.claude_kind_harness(.Agy), core.Harness.Agy)
	testing.expect(t, !core.harness_is_claude(.Agy) && !core.harness_is_codex(.Agy))
	testing.expect_value(t, core.HARNESSES[.Agy].glyph, core.Icon.Harness_Agy)
	testing.expect_value(t, core.HELD_KIND_NAMES[.Agy], "agy")
	testing.expect_value(t, core.claude_mode_of_args(.Agy, {"--mode", "plan"}), "plan")
	testing.expect_value(t, core.claude_mode_of_args(.Agy, {"--mode=accept-edits"}), "acceptEdits")
	testing.expect_value(t, core.claude_mode_of_args(.Agy, {"--mode", "plan", "--dangerously-skip-permissions"}), "bypassPermissions")
	testing.expect_value(t, core.claude_mode_of_args(.Agy, {"--mode", "bogus"}), "")
}

// Accounts in Antigravity tabs (agy_accounts.odin + agy.odin): picker rows, --gemini_dir, file
// token storage for non-keyring accounts, default choice, removed/missing account refusals, and
// workspace save/restore of the tab's account and agy_account_last.
@(test)
agy_accounts_in_tabs :: proc(t: ^testing.T) {
	context.allocator = ag_reset()
	defer ag_done()
	dir := ag_dir("acct-proj")
	pid := core.run_command(core.Add_Project{cwd = dir}, AG_UI).created_id
	p := core.find_project(pid)
	// one account (default): no account tags, one picker row
	testing.expect(t, !core.claude_accounts_many(.Agy))
	testing.expect_value(t, core.claude_account_tag("", .Agy), "")
	// add a second account (a profile under profiles/work)
	r := core.run_command(core.Add_Antigravity_Account{name = "work", label = "Work"}, AG_UI)
	testing.expect(t, r.ok, r.error)
	testing.expect(t, core.claude_accounts_many(.Agy))
	work_dir := fmt.tprintf("%s/antigravity/profiles/work", ag_data_tmp)
	def_dir := fmt.tprintf("%s/antigravity/profiles/default", ag_data_tmp)
	testing.expect_value(t, core.claude_account_tag(work_dir, .Agy), "Work")
	testing.expect_value(t, core.claude_account_tag(def_dir, .Agy), "Default")
	// picker lists both accounts, picked first
	choices := core.new_session_choices(p, "")
	agy_labels := make([dynamic]string, context.temp_allocator)
	for c in choices do if h, ok := core.harness_of(c.cmd); ok && h == .Agy do append(&agy_labels, c.label)
	testing.expect_value(t, strings.join(agy_labels[:], "|", context.temp_allocator), "Antigravity · Default|Antigravity · Work")
	// start a tab on Work (by label): --gemini_dir is work_dir, file-mode token storage is set
	out_work := ag_dir("out-work")
	os.set_env("DECKHAND_AGY_CMD", ag_cmd(out_work))
	r = core.run_command(core.New_Claude_Session{project_id = pid, harness = .Agy, account = "Work"}, AG_UI)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, ag_read_after(fmt.tprintf("%s/args", out_work), 3000), fmt.tprintf("--gemini_dir\n%s\n--app_data_dir\nantigravity-acp\n", work_dir))
	envs_work := ag_read_after(fmt.tprintf("%s/env", out_work), 1000)
	testing.expect(t, strings.contains(envs_work, "AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1"), "non-keyring account runs in file mode")
	testing.expect_value(t, state.settings.agy_account_last, work_dir)
	// next pick follows agy_account_last; explicit default wins over last
	testing.expect_value(t, core.claude_account_pick(p, .Agy), work_dir)
	// in-place folder added, then removed on disk: refused to start
	ext_dir := ag_dir("ext-prof")
	r = core.run_command(core.Add_Antigravity_Account{dir = ext_dir, label = "Ext"}, AG_UI)
	testing.expect(t, r.ok, r.error)
	testing.expect(t, core.run_command(core.Set_Antigravity_Account_Default{account = "Ext"}, AG_UI).ok)
	testing.expect_value(t, core.claude_account_pick(p, .Agy), ext_dir)
	os.remove_all(ext_dir)
	core.agy_accounts_gen += 1
	r = core.run_command(core.New_Claude_Session{project_id = pid, harness = .Agy, account = "Ext"}, AG_UI)
	testing.expect(t, !r.ok && strings.contains(r.error, "is gone"), r.error)
	// workspace.json saves and restores a pi session's Antigravity tab's account + agy_account_last
	chat := core.run_command(core.New_Chat{project_id = pid}, AG_UI)
	testing.expect(t, chat.ok, chat.error)
	os.set_env("DECKHAND_AGY_CMD", "sleep 30")
	testing.expect(t, core.run_command(core.New_Claude_Tab{session = chat.created_id, harness = .Agy, account = "work"}, AG_UI).ok)
	saved := core.workspace_json()
	testing.expect(t, strings.contains(saved, `"agy_account_last"`), saved)
	// removing Work clears agy_account_last and prevents restoring/starting a tab on Work
	testing.expect(t, core.run_command(core.Remove_Antigravity_Account{account = "work"}, AG_UI).ok)
	testing.expect_value(t, state.settings.agy_account_last, "")
	s := core.find_session(chat.created_id)
	tab := &s.tabs[len(s.tabs) - 1]
	ct := &tab.kind.(core.Claude_Tab)
	term := core.new_term(99999)
	defer core.drop_term(99999)
	ok, why := core.agy_start(s, term, 99999, ct, dir)
	testing.expect(t, !ok && strings.contains(why, "no longer in Settings → Antigravity accounts"), why)
}
