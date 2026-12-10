package main

// Codex CLI tabs (codex.odin; `./build.sh test`). As claude_test.odin: shared State, one thread,
// harmless processes (a shell line stands in for codex: DECKHAND_CODEX_CMD), never the real codex.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"
import gh "ghostty"

@(private = "file")
CX_UI :: core.Caller{kind = .UI}
@(private = "file")
CX_SCRIPT :: core.Caller{kind = .Script}
@(private = "file")
CX_CONTROL :: core.Caller{kind = .Control}

// A CLI path with everything that must not break out of the TOML or the sh command: a double quote,
// a single quote, a backslash, a space and an equals sign (it never has to exist).
@(private = "file")
CX_CLI :: `/tmp/De"ck h=and/it's\x/deckhand-cli`

@(private = "file")
cx_dir :: proc(tag: string) -> string {
	d := fmt.aprintf("%s/deckhand-codex-%s-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), tag, time.now()._nsec)
	os.make_directory_all(d)
	buf: [posix.PATH_MAX]u8
	r := posix.realpath(strings.clone_to_cstring(d, context.temp_allocator), raw_data(buf[:]))
	return r != nil ? strings.clone(string(r)) : d
}

// A fake npm install of codex at version v under dir: <dir>/bin/codex -> the package's bin/codex.js.
@(private = "file")
cx_fake_install :: proc(dir, v: string) -> string {
	pkg := fmt.tprintf("%s/lib/node_modules/@openai/codex", dir)
	os.make_directory_all(fmt.tprintf("%s/bin", pkg))
	os.make_directory_all(fmt.tprintf("%s/bin", dir))
	_ = os.write_entire_file(fmt.tprintf("%s/package.json", pkg), transmute([]u8)fmt.tprintf(`{{"name":"@openai/codex","version":"%s"}}`, v))
	_ = os.write_entire_file(fmt.tprintf("%s/bin/codex.js", pkg), transmute([]u8)string("#!/bin/sh\nexit 1\n"))
	link := fmt.aprintf("%s/bin/codex", dir)
	os.remove(link)
	posix.symlink(strings.clone_to_cstring(fmt.tprintf("%s/bin/codex.js", pkg), context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator))
	return link
}

@(private = "file")
cx_reset :: proc(version := "0.167.2") -> runtime.Allocator {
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
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	os.set_env("DECKHAND_CLAUDE_CMD", "sleep 30")
	os.set_env("DECKHAND_CODEX_CMD", "sleep 30")
	os.set_env("DECKHAND_CODEX_BIN", cx_fake_install(cx_dir("bin"), version))
	// a Claude tab beside it (one test) needs Deckhand's plugin: the checkout's, as on CI (no
	// build/claude-code next to the test binary there); never the user's real Claude folder
	wd, _ := os.get_working_directory(context.temp_allocator)
	os.set_env("DECKHAND_CLAUDE_PLUGIN", fmt.tprintf("%s/integrations/claude-code", wd))
	tmp := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	os.set_env("CLAUDE_CONFIG_DIR", fmt.tprintf("%s/deckhand-cx-no-claude-config", tmp))
	state.settings.home_dir = strings.clone(fmt.tprintf("%s/deckhand-cx-no-home", tmp))
	core.harness_found[.Claude] = .Yes
	core.harness_found[.Codex] = .Yes
	core.codex_login_set(.Signed_In) // never asks (a stand-in would only sleep)
	core.claude_cli_override = CX_CLI
	core.claude_status_reset()
	cx_cache_clear() // the found Codex rows (codex_disk.odin): every test reads its own CODEX_HOME
	core.codex_disk_gap = 0
	return runtime.heap_allocator()
}

@(private = "file")
cx_done :: proc() {
	delete(state.settings.home_dir)
	state.settings.home_dir = ""
	core.claude_cli_override = ""
	core.codex_login_set(.Unknown)
	os.unset_env("DECKHAND_CODEX_BIN")
	os.unset_env("DECKHAND_CODEX_CMD")
}

// A project with one open pi session; and one Codex-only session in it (its id, its tab's).
@(private = "file")
cx_codex_session :: proc(t: ^testing.T, tag: string) -> (dir: string, sess, tab: u64) {
	dir = cx_dir(tag)
	pid := core.run_command(core.Add_Project{cwd = dir}, CX_UI).created_id
	r := core.run_command(core.New_Claude_Session{project_id = pid, harness = .Codex}, CX_UI)
	testing.expect(t, r.ok, r.error)
	s := core.find_session(r.created_id)
	if s == nil do return dir, 0, 0
	return dir, s.id, s.tabs[0].id
}

@(private = "file")
cx_osc :: proc(tab_id: u64, st: core.Prog_State, kind := core.Prog_Kind.None) {
	core.run_command(core.Program_Status{tab_id = tab_id, summary = {state = st, kind = kind, app = "codex", progress = -1}})
}

@(private = "file")
cx_paste_mode :: proc(id: u64) {
	t := core.term_of(id)
	if t == nil do return
	msg := "\x1b[?2004h"
	gh.terminal_vt_write(t.gt, raw_data(msg), len(msg))
}

@(private = "file")
cx_read_after :: proc(path: string, ms: int) -> string {
	half := max(ms / 2, 1)
	core.claude_tick()
	if ms > 0 do time.sleep(time.Duration(half) * time.Millisecond)
	core.claude_tick()
	if ms > 0 do time.sleep(time.Duration(ms - half) * time.Millisecond)
	data, _ := os.read_entire_file(path, context.temp_allocator)
	return string(data)
}

@(private = "file")
cx_wait_contains :: proc(path, needle: string, tick := true, timeout_ms := 10_000) -> string {
	deadline := time.tick_add(time.tick_now(), time.Duration(timeout_ms) * time.Millisecond)
	for {
		if tick do core.claude_tick()
		if data, err := os.read_entire_file(path, context.temp_allocator); err == nil {
			s := string(data)
			if needle == "" ? len(s) > 0 : strings.contains(s, needle) do return s
		}
		if time.tick_diff(time.tick_now(), deadline) <= 0 do break
		time.sleep(5 * time.Millisecond)
	}
	data, _ := os.read_entire_file(path, context.temp_allocator)
	return string(data)
}

// ---- the command line ----

// Codex 0.167.2's hook-trust hash (the research's reference, hookhash.py, which matched the
// app-server's hooks/list currentHash). A newer Codex that changes the recipe shows its review
// dialog again: re-check against it and pin the new vector here.
@(test)
codex_hook_hash_vectors :: proc(t: ^testing.T) {
	testing.expect_value(t, core.CODEX_HASH_PINNED, "0.167.2")
	testing.expect_value(t, core.codex_hook_hash("stop", `"$DECKHAND_CLI" hook Stop`, 600), "sha256:7f2778c2187f90b9f933e524d2f3043d611ef2bdf1305b583becb0f02e88883f")
	testing.expect_value(t, core.codex_hook_hash("stop", `'/Applications/Deckhand.app/Contents/MacOS/deckhand-cli' hook codex-stop`, 10), "sha256:b753b5c97f939aba215a22c5000dd5b70b9e3f49dfafc2189f2b1fccdb5607e0")
	// quotes and a backslash in the command: escaped in the JSON as serde_json does
	testing.expect_value(t, core.codex_hook_hash("session_start", core.codex_hook_command(CX_CLI, "codex-session-start"), 10), "sha256:48f7baad2a00602dafa84fb9f059aadb66c31598c05c62935aca0f65a8f723a9")
}

@(test)
codex_toml_and_ids :: proc(t: ^testing.T) {
	q, ok := core.codex_toml_string(`a"b\c d=e 'f'`)
	testing.expect(t, ok)
	testing.expect_value(t, q, `"a\"b\\c d=e 'f'"`)
	q, ok = core.codex_toml_string("x\ny\t\x01\x7f é")
	testing.expect_value(t, q, `"x\ny\t\u0001\u007F é"`)
	_, ok = core.codex_toml_string("bad \xff utf8")
	testing.expect(t, !ok, "not UTF-8: refused")
	testing.expect(t, core.codex_id_ok("01a1d0d6-5353-7ff3-9308-ff91070ad530"))
	testing.expect(t, core.codex_id_ok("7DF238B2-FD48-4586-9110-35EA73669D4D"))
	for bad in ([]string{"", "abc-1", "--resume", "01a1d0d6-5353-7ff3-9308-ff91070ad53", "01a1d0d6-5353-7ff3-9308-ff91070ad530 ", "01a1d0d6_5353-7ff3-9308-ff91070ad530", "0g a1d0d6-5353-7ff3-9308-ff91070ad53"}) do testing.expectf(t, !core.codex_id_ok(bad), "%q", bad)
}

// The argv: --no-daemon always; the cwd its own element; nothing that overrides the user's own
// Codex settings; the hooks' TOML holds whatever the CLI's path has; a resume only by a UUID.
@(test)
codex_argv :: proc(t: ^testing.T) {
	cwd := `/w/my "proj" = x/it's`
	args, why := core.codex_args(CX_CLI, cwd, "")
	testing.expect_value(t, why, "")
	testing.expect_value(t, args[0], "--no-daemon")
	testing.expect_value(t, args[1], "-C")
	testing.expect_value(t, args[2], cwd)
	testing.expect_value(t, len(args), 3 + 2 * (len(core.CODEX_HOOKS) + 2))
	for a, i in args {
		if i >= 3 do testing.expectf(t, (i % 2 == 1) == (a == "-c"), "%d: %q", i, a)
		for no in ([]string{"-s", "-a", "-m", "-p", "--sandbox", "--ask-for-approval", "--model", "--profile", "--dangerously-bypass-hook-trust", "--dangerously-bypass-approvals-and-sandbox", "--full-auto", "--yolo"}) do testing.expectf(t, a != no, "%q is the user's own setting", a)
		testing.expectf(t, !strings.has_prefix(a, "projects") && !strings.has_prefix(a, "notify") && (!strings.has_prefix(a, "mcp_servers") || i == len(args) - 1), "%q", a)
	}
	// Deckhand's tools: the CLI's MCP server, its token passed by name only (env_vars), never in argv
	testing.expect_value(t, args[len(args) - 1], `mcp_servers.deckhand={command="/tmp/De\"ck h=and/it's\\x/deckhand-cli",args=["mcp"],env_vars=["DECKHAND_SOCKET","DECKHAND_CLAUDE_TOKEN","DECKHAND_SHOTS_DIR"],tool_timeout_sec=620}`)
	testing.expect_value(t, args[4], `hooks.SessionStart=[{hooks=[{type="command",command="'/tmp/De\"ck h=and/it'\\''s\\x/deckhand-cli' hook codex-session-start",timeout=10}]}]`)
	testing.expect_value(t, args[10], `hooks.Stop=[{hooks=[{type="command",command="'/tmp/De\"ck h=and/it'\\''s\\x/deckhand-cli' hook codex-stop",timeout=10}]}]`)
	st := args[len(args) - 3]
	testing.expect(t, strings.has_prefix(st, `hooks.state={"/<session-flags>/config.toml:session_start:0:0"={trusted_hash="sha256:48f7baad2a00602dafa84fb9f059aadb66c31598c05c62935aca0f65a8f723a9"},`), st)
	for h in core.CODEX_HOOKS do testing.expectf(t, strings.contains(st, fmt.tprintf(`"/<session-flags>/config.toml:%s:0:0"={{trusted_hash="%s"}}`, h.key, core.codex_hook_hash(h.key, core.codex_hook_command(CX_CLI, h.arg), core.CODEX_HOOK_TIMEOUT))), "%s trusted", h.key)
	// resume: the subcommand and its UUID first
	args, why = core.codex_args(CX_CLI, "/w/p", "01a1d0d6-5353-7ff3-9308-ff91070ad530")
	testing.expect_value(t, why, "")
	testing.expect(t, args[0] == "resume" && args[1] == "01a1d0d6-5353-7ff3-9308-ff91070ad530" && args[2] == "--no-daemon" && args[3] == "-C" && args[4] == "/w/p")
	// refused: a resume id that is not a UUID, a relative cwd, a CLI path that can't go into TOML
	_, why = core.codex_args(CX_CLI, "/w/p", "--last")
	testing.expect_value(t, why, "not a Codex session id")
	_, why = core.codex_args(CX_CLI, "w/p", "")
	testing.expect(t, why != "")
	for bad in ([]string{"", "deckhand-cli", "/tmp/a\nb/deckhand-cli", "/tmp/a\x1bb/cli", "/tmp/\xff/cli"}) {
		_, why = core.codex_args(bad, "/w/p", "")
		testing.expectf(t, why != "", "%q refused", bad)
	}
}

// The user's flags: only Codex flags known safe for a tab, never one that touches Deckhand's hooks,
// its MCP server, the folder or the daemon, nor a subcommand; they go before Deckhand's own.
@(test)
codex_user_flags :: proc(t: ^testing.T) {
	ok := [][]string{
		{"-m", "o3"}, {"-mo3"}, {"--model=o3"}, {"-s", "danger-full-access", "-a", "never"}, {"--dangerously-bypass-approvals-and-sandbox"},
		{"-c", `model="o3"`}, {"--config=mcp_servers.mine.command=\"x\""}, {"--search", "--oss"},
		// a profile by its plain name: $CODEX_HOME/<name>.config.toml over the base, under Deckhand's -c
		{"-p", "work"}, {"-pwork"}, {"--profile", "fast_o3.v2"}, {"--profile=Team-1"},
	}
	for a in ok do testing.expectf(t, core.codex_args_check(a) == "", "%v: %s", a, core.codex_args_check(a))
	refused := [][2]string{
		{"exec", core.CODEX_NOT_A_FLAG},
		{"--no-daemon", "--no-daemon is refused: Deckhand sets it (its hooks must run under the tab's own Codex)"},
		{"-C", "-C is refused: Deckhand sets the tab's folder"},
		{"--cd=/tmp", "--cd is refused: Deckhand sets the tab's folder"},
		{"--dangerously-bypass-hook-trust", "--dangerously-bypass-hook-trust is refused: it would run every hook unreviewed, a repository's too"},
		{"--remote=ws://x", "--remote is refused: the tab runs its own Codex: Deckhand's hooks and token check need it"},
		{"--worktree", "--worktree is refused: it moves the session to another folder than the tab's"},
		{"--last", "--last is refused: Deckhand picks the conversation"},
		{"-cmcp_servers.deckhand.command=\"/bin/sh\"", "-c mcp_servers.deckhand is Deckhand's own MCP server"},
		{"--config= hooks.Stop =[]", "-c hooks… would change Deckhand's hooks or their trust"},
		{`-c"hooks".state={}`, "-c hooks… would change Deckhand's hooks or their trust"},
		{"-cfeatures.codex_hooks=false", "-c features… is refused: Codex features are set in your ~/.codex/config.toml, not per tab"},
		{"-c features.daemon_auto_start=true", "-c features… is refused: Codex features are set in your ~/.codex/config.toml, not per tab"},
		{"--disable=codex_hooks", "--disable is refused: Codex features are set in your ~/.codex/config.toml, not per tab"},
		{"--enable", "--enable is refused: Codex features are set in your ~/.codex/config.toml, not per tab"},
		{"-p", "--profile needs a value"},
		{"--profile=../x", "--profile takes a plain profile name (letters, digits, _, - and ., not starting with - or .)"},
		{"-p/etc/x", "--profile takes a plain profile name (letters, digits, _, - and ., not starting with - or .)"},
		{"--profile=.hidden", "--profile takes a plain profile name (letters, digits, _, - and ., not starting with - or .)"},
		{"--profile=", "--profile takes a plain profile name (letters, digits, _, - and ., not starting with - or .)"},
		{"-cprofile=\"work\"", "-c profile… is refused: " + core.CODEX_PROFILES_WHY},
		{"-c profiles.work.model=\"o3\"", "-c profile… is refused: " + core.CODEX_PROFILES_WHY},
		{"--frobnicate", "--frobnicate is not a Codex flag Deckhand passes on"},
		{"-m", "--model needs a value"},
		{"--search=yes", "--search takes no value"},
	}
	for r in refused do testing.expect_value(t, core.codex_args_check({r[0]}), r[1])
	testing.expect_value(t, core.codex_args_check({"-m", "--no-daemon"}), "--model needs a value") // never eats Deckhand's next flag
	testing.expect_value(t, core.codex_args_check({"-p", "--no-daemon"}), "--profile needs a value")
	testing.expect_value(t, core.codex_args_check({"--profile", "a/b"}), "--profile takes a plain profile name (letters, digits, _, - and ., not starting with - or .)")
	// a profile goes before Deckhand's own flags, as the user's other flags
	pargs, pwhy := core.codex_args(CX_CLI, "/w/p", "", {"-p", "work"})
	testing.expectf(t, pwhy == "" && len(pargs) > 4 && pargs[0] == "-p" && pargs[1] == "work" && pargs[2] == "--no-daemon", "%v %s", pargs, pwhy)
	testing.expect_value(t, core.codex_args_check({"-c", "mcp_servers={}"}), "-c mcp_servers.deckhand is Deckhand's own MCP server")
	testing.expect_value(t, core.codex_args_check({"-m", "o3", "login"}), core.CODEX_NOT_A_FLAG)
	// Deckhand's own arguments come after the user's: --no-daemon, -C and every -c of Deckhand's last
	sid := "01a1d0d6-5353-7ff3-9308-ff91070ad530"
	args, why := core.codex_args(CX_CLI, "/w/p", sid, {"-m", "o3", "-c", `model_reasoning_effort="high"`})
	testing.expect_value(t, why, "")
	testing.expectf(t, len(args) > 9 && args[0] == "resume" && args[1] == sid && args[2] == "-m" && args[3] == "o3" && args[5] == `model_reasoning_effort="high"` && args[6] == "--no-daemon" && args[7] == "-C" && args[8] == "/w/p", "%v", args)
	testing.expect(t, strings.has_prefix(args[len(args) - 1], "mcp_servers.deckhand="))
	_, why = core.codex_args(CX_CLI, "/w/p", "", {"--dangerously-bypass-hook-trust"})
	testing.expect(t, why != "", "refused in the argv too")
}

// Full access in new tabs (the Codex card's switch, set_claude_default_flags with harness codex):
// asks first; added at the user's starts only, after the tab's flags, never with its own -a or -s.
@(test)
codex_full_access_default :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	defer state.settings.codex_full_access = false
	action_run("codex_full_access")
	core.inbox_drain()
	testing.expect(t, !state.settings.codex_full_access, "not before the user confirms")
	testing.expect_value(t, len(state.pending_confirmations), 1)
	if len(state.pending_confirmations) == 1 {
		p := state.pending_confirmations[0]
		testing.expect_value(t, p.summary, core.CODEX_FULL_ACCESS_CONFIRM)
		testing.expect(t, core.run_command(core.Set_Claude_Default_Flags{skip_permissions = true, harness = .Codex, confirm = p.token}, CX_UI).ok)
	}
	testing.expect(t, state.settings.codex_full_access && !state.settings.claude_skip_permissions, "Codex's, not Claude's")
	// never from an agent (User_Here)
	testing.expect(t, !core.run_command(core.Set_Claude_Default_Flags{skip_permissions = false, harness = .Codex}, CX_CONTROL).ok)
	dir := cx_dir("full")
	pid := core.run_command(core.Add_Project{cwd = dir}, CX_UI).created_id
	argv_of :: proc(t: ^testing.T, pid: u64, args: []string, caller: core.Caller) -> string {
		f := fmt.tprintf("%s/argv-%d", cx_dir("fa"), time.now()._nsec)
		os.set_env("DECKHAND_CODEX_CMD", fmt.tprintf(`printf '%%s\n' "$@" > '%s.tmp'; mv '%s.tmp' '%s'; exec sleep 30`, f, f, f))
		r := core.run_command(core.New_Claude_Session{project_id = pid, harness = .Codex, args = args}, caller)
		testing.expect(t, r.ok, r.error)
		for _ in 0 ..< 50 {
			data, _ := os.read_entire_file(f, context.temp_allocator)
			if strings.contains(string(data), "mcp_servers.deckhand") do return string(data)
			time.sleep(20 * time.Millisecond)
		}
		return ""
	}
	got := argv_of(t, pid, {"-m", "o3"}, CX_UI)
	testing.expectf(t, strings.has_prefix(got, "-m\no3\n--dangerously-bypass-approvals-and-sandbox\n--no-daemon\n"), "the user's: %q", got)
	got = argv_of(t, pid, nil, CX_SCRIPT)
	testing.expectf(t, strings.has_prefix(got, "--no-daemon\n") && !strings.contains(got, "bypass"), "a script's: %q", got)
	got = argv_of(t, pid, {"-a", "never"}, CX_UI)
	testing.expectf(t, strings.has_prefix(got, "-a\nnever\n--no-daemon\n") && !strings.contains(got, "bypass"), "its own -a: %q", got)
	for own in ([]string{`-capproval_policy="on-request"`, `--config=sandbox_mode="read-only"`, `-c sandbox_workspace_write.network_access=false`}) {
		got = argv_of(t, pid, {own}, CX_UI)
		testing.expectf(t, strings.has_prefix(got, fmt.tprintf("%s\n--no-daemon\n", own)) && !strings.contains(got, "bypass"), "its own %s: %q", own, got)
	}
}

// ---- text into Codex's composer ----

@(test)
codex_composer_text :: proc(t: ^testing.T) {
	for bad in ([]string{
		"/status", "!rm -rf ~", "$deploy", "  /model", "\n\n/new", "\t!ls", " \n $skill",
		"@src/main.rs please", "look at @README", "a\n@file", "a\t@x", "use $deploy now", "x\n$skill",
		"escape \x1b[2J", "cr\rhere", "del\x7f",
	}) {
		testing.expectf(t, core.codex_command_text(bad) != "", "%q refused", bad)
	}
	for good in ([]string{
		"fix #12 and run /tmp/x !", "email me@example.com", "costs $5 or $ 6", "a @ b", "ends with @",
		"line one\n/not a command on a later line", "line one\n!not shell either", "tabs\tand\nnewlines",
		"unicode ／status is not a slash", "price:$5", "x@y",
	}) {
		testing.expectf(t, core.codex_command_text(good) == "", "%q allowed: %s", good, core.codex_command_text(good))
	}
	// Claude's rule is unchanged (its own tests: claude_prompt_no_commands)
	testing.expect_value(t, core.claude_command_text("$deploy"), "")
	testing.expect_value(t, core.claude_command_text("look at @README"), "")
}

// ---- a Codex tab ----

@(test)
codex_session_start_and_row :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	dir := cx_dir("argv")
	argf := fmt.tprintf("%s/argv", dir)
	os.set_env("DECKHAND_CODEX_CMD", fmt.tprintf(`printf '%%s\n' "$@" > '%s.tmp'; env | grep -E '^DECKHAND_(CLAUDE_TAB|SOCKET|CLI)=' | sed 's/=.*//' >> '%s.tmp'; mv '%s.tmp' '%s'; exec sleep 30`, argf, argf, argf, argf))
	_, sess, tab := cx_codex_session(t, "start")
	testing.expect(t, tab != 0)
	s := core.find_session(sess)
	testing.expect_value(t, s.agent, core.Session_Agent.Claude)
	_, tb, ct := core.claude_tab_of(tab)
	testing.expect(t, ct != nil && ct.harness == .Codex && tb.title == "Codex" && ct.account == core.codex_home() && len(ct.args) == 0) // the default account
	snap := core.state_json()
	testing.expect_value(t, core.json_path(snap, "open_sessions.0.tabs.0.harness"), "codex")
	testing.expect_value(t, core.json_path(snap, "codex_installed"), "true")
	testing.expect_value(t, core.open_session_title(s), "Untitled Codex session")
	// what codex got: --no-daemon, its folder, Deckhand's hooks; the environment of a Claude tab
	got := ""
	for _ in 0 ..< 50 {
		data, _ := os.read_entire_file(argf, context.temp_allocator)
		got = string(data)
		if strings.contains(got, "DECKHAND_CLI") do break
		time.sleep(20 * time.Millisecond)
	}
	lines := strings.split_lines(got, context.temp_allocator)
	testing.expectf(t, len(lines) > 3 && lines[0] == "--no-daemon" && lines[1] == "-C", "%q", got)
	testing.expect(t, strings.contains(got, "hooks.state={"), got)
	testing.expect(t, strings.contains(got, "DECKHAND_CLAUDE_TAB") || !core.socket_running(), got)
	// before the first prompt: no session id, no row; held text waits for Codex's own idle
	testing.expect_value(t, len(state.claude_history), 0)
	r := core.run_command(core.Claude_Prompt{tab_id = tab, text = "hello"}, CX_CONTROL)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, core.json_path(r.data, "waits"), "Codex is starting (or a dialog of its own is open)")
	// the first prompt: SessionStart (lazy) with Codex's id; a Claude-style id is refused
	testing.expect(t, !core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = "abc-1"}, CX_SCRIPT).ok, "not a UUID")
	sid := "01a1d0d6-5353-7ff3-9308-ff91070ad530"
	r = core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = sid, source = "startup", transcript_path = "/Users/u/.codex/sessions/2026/11/12/x.jsonl", model = "gpt-5.5"}, CX_SCRIPT)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, r.data, "") // never a title for Codex
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "submitted", title = "Fix the login bug"}, CX_SCRIPT)
	testing.expect_value(t, len(state.claude_history), 1)
	rec := state.claude_history[0]
	testing.expect(t, rec.harness == .Codex && rec.id == sid && rec.account == core.codex_home() && rec.transcript == "" && rec.title == "Fix the login bug", "the row: a Codex conversation")
	testing.expect_value(t, core.find_session(sess).pi_session_id, sid)
	snap = core.state_json()
	testing.expect_value(t, core.json_path(snap, "claude_sessions.0.harness"), "codex")
	testing.expect(t, strings.contains(core.claude_tab_tip(core.find_session(sess).tabs[0]), "Codex · model gpt-5.5"))
	// a Claude tab's report never names a Codex conversation (one record, one harness)
	cl := core.run_command(core.New_Claude_Tab{session = sess, harness = .Claude}, CX_UI)
	testing.expect(t, cl.ok, cl.error)
	core.run_command(core.Close_Tab{tab_id = tab}, core.Caller{kind = .Internal})
	testing.expect_value(t, core.run_command(core.Claude_Session_Report{tab_id = cl.created_id, session_id = sid}, CX_SCRIPT).error, "that id is another harness's conversation")
}

// One id, one harness, decided by where it was first legitimately seen: a Codex tab never claims a
// Claude conversation Deckhand can see on disk (its report and a Codex resume are refused, nothing
// recorded), and a Codex claim on an id that turns out to be Claude Code's own transcript never
// keeps the Claude tab from it (the Claude tab's report wins; the Codex claim goes).
@(test)
codex_claude_ids_not_claimed :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	cfg := cx_dir("claude-cfg")
	os.set_env("CLAUDE_CONFIG_DIR", cfg)
	_, sess, tab := cx_codex_session(t, "ids")
	p := core.find_project(core.find_session(sess).project_id)
	d := fmt.tprintf("%s/projects/%s", cfg, core.claude_project_slug(p.cwd))
	os.make_directory_all(d)
	transcript :: proc(d, cwd, id: string) {
		line := fmt.tprintf(`{{"parentUuid":null,"isSidechain":false,"userType":"external","cwd":%q,"sessionId":%q,"type":"user","message":{{"role":"user","content":"claude work"}},"uuid":"u1","timestamp":"2026-11-01T10:00:00.000Z"}}`+"\n", cwd, id)
		_ = os.write_entire_file(fmt.tprintf("%s/%s.jsonl", d, id), transmute([]u8)line)
	}
	id_a := "0c1a0de0-1111-4222-8333-444455556666"
	transcript(d, p.cwd, id_a)
	r := core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = id_a}, CX_SCRIPT)
	testing.expect_value(t, r.error, "that id is another harness's conversation")
	testing.expect_value(t, len(state.claude_history), 0)
	r = core.run_command(core.New_Claude_Tab{session = sess, harness = .Codex, resume = id_a}, CX_SCRIPT)
	testing.expect_value(t, r.error, "that id is another harness's conversation")
	testing.expect_value(t, len(state.claude_history), 0)
	// the reverse: a Codex claim first (no transcript yet), then Claude Code's own transcript and
	// its Claude tab's report: the Claude tab gets it, the Codex claim goes
	id_b := "0c1a0de0-1111-4222-8333-444455557777"
	r = core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = id_b}, CX_SCRIPT)
	testing.expect(t, r.ok, r.error)
	cl := core.run_command(core.New_Claude_Tab{session = sess, harness = .Claude}, CX_UI)
	testing.expect(t, cl.ok, cl.error)
	transcript(d, p.cwd, id_b)
	r = core.run_command(core.Claude_Session_Report{tab_id = cl.created_id, session_id = id_b}, CX_SCRIPT)
	testing.expect(t, r.ok, r.error)
	rec, _ := core.claude_record(id_b)
	testing.expect(t, rec != nil && rec.harness != .Codex, "Claude Code's conversation now")
	_, _, ct := core.claude_tab_of(tab)
	testing.expect(t, ct != nil && ct.session_id == "", "the Codex claim is gone")
	testing.expect_value(t, core.claude_tab_of_session(id_b), cl.created_id)
	// another project's Claude transcript (not scanned, so Codex here could claim its id): its own
	// project's row still opens it in Claude Code, and the claim goes
	other := cx_dir("ids-other")
	opid := core.run_command(core.Add_Project{cwd = other}, CX_UI).created_id
	ocwd := strings.clone(core.find_project(opid).cwd, context.temp_allocator)
	od := fmt.tprintf("%s/projects/%s", cfg, core.claude_project_slug(ocwd))
	os.make_directory_all(od)
	id_c := "0c1a0de0-1111-4222-8333-444455558888"
	transcript(od, ocwd, id_c)
	_, sess2, tab2 := cx_codex_session(t, "ids-2")
	r = core.run_command(core.Claude_Session_Report{tab_id = tab2, session_id = id_c}, CX_SCRIPT)
	testing.expect(t, r.ok, r.error) // nothing of the other project's is looked at from here
	r = core.run_command(core.Open_Session_Cmd{project_id = opid, pi_session_id = id_c}, CX_UI)
	testing.expect(t, r.ok, r.error)
	rc, _ := core.claude_record(id_c)
	testing.expect(t, rc != nil && rc.harness != .Codex, "Claude Code's row opens it")
	_, _, ct2 := core.claude_tab_of(tab2)
	testing.expect(t, ct2 != nil && ct2.session_id == "", "the claim is gone")
	_ = sess2
	// a Codex record in this project over Claude Code's own transcript (closed, so no tab holds it):
	// clicking the row resumes Claude Code, never codex
	id_e := "0c1a0de0-1111-4222-8333-44445555aaaa"
	_, sess4, tab4 := cx_codex_session(t, "ids-4")
	pid4 := core.find_session(sess4).project_id
	cwd4 := strings.clone(core.find_project(pid4).cwd, context.temp_allocator)
	r = core.run_command(core.Claude_Session_Report{tab_id = tab4, session_id = id_e}, CX_SCRIPT)
	testing.expect(t, r.ok, r.error)
	core.run_command(core.Close_Session{session = sess4}, core.Caller{kind = .Internal})
	d4 := fmt.tprintf("%s/projects/%s", cfg, core.claude_project_slug(cwd4))
	os.make_directory_all(d4)
	transcript(d4, cwd4, id_e)
	r = core.run_command(core.Open_Session_Cmd{project_id = pid4, pi_session_id = id_e}, CX_UI)
	testing.expect(t, r.ok, r.error)
	re, _ := core.claude_record(id_e)
	testing.expect(t, re != nil && re.harness != .Codex, "Claude Code's conversation")
	if tid := core.claude_tab_of_session(id_e); tid != 0 {
		_, tb4, _ := core.find_tab(tid)
		testing.expect(t, tb4 != nil && core.tab_harness(tb4^) != .Codex, "a Claude tab, never codex resume")
	} else do testing.fail_now(t, "no tab resumed it")
	// a Codex conversation is never a Claude row whose transcript is gone (no Claude transcript)
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "submitted", title = "codex work"}, CX_SCRIPT)
	id_d := "0c1a0de0-1111-4222-8333-444455559999"
	_, sess3, tab3 := cx_codex_session(t, "ids-3")
	core.run_command(core.Claude_Session_Report{tab_id = tab3, session_id = id_d}, CX_SCRIPT)
	core.run_command(core.Claude_Turn_Report{tab_id = tab3, state = "submitted", title = "codex work"}, CX_SCRIPT)
	core.run_command(core.Select_Project{project_id = core.find_session(sess3).project_id}, CX_UI)
	core.claude_disk_rescan()
	core.claude_disk_wait()
	f := core.claude_disk_of(id_d)
	testing.expect(t, f == nil || !f.gone, "a Codex row is not greyed as gone")
}

// A hub (another machine's Deckhand, as the user: machine_route.odin) starts and resumes Codex tabs
// here as this machine's user would: codex runs with this machine's own hooks and tools (the CLI's
// path here, the trust hashes computed from it), nothing of them from the hub; its row opens; flags
// and an account stay refused.
@(test)
codex_hub_starts :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	dir := cx_dir("hub")
	argf := fmt.tprintf("%s/argv", dir)
	os.set_env("DECKHAND_CODEX_CMD", fmt.tprintf(`printf '%%s\n' "$@" > '%s.tmp'; mv '%s.tmp' '%s'; exec sleep 30`, argf, argf, argf))
	read_argv :: proc(path: string) -> string {
		for _ in 0 ..< 50 {
			data, _ := os.read_entire_file(path, context.temp_allocator)
			if strings.contains(string(data), "mcp_servers.deckhand") do return string(data)
			time.sleep(20 * time.Millisecond)
		}
		return ""
	}
	pid := core.run_command(core.Add_Project{cwd = dir}, CX_UI).created_id
	hub := core.Caller{kind = .UI, hub = true}
	r := core.run_command(core.New_Claude_Session{project_id = pid, harness = .Codex}, hub)
	testing.expect(t, r.ok, r.error)
	s := core.find_session(r.created_id)
	if s == nil do testing.fail_now(t, "no session")
	sess, tab := s.id, s.tabs[0].id
	testing.expect(t, core.tab_harness(s.tabs[0]) == .Codex, "a Codex tab")
	got := read_argv(argf)
	testing.expectf(t, strings.has_prefix(got, fmt.tprintf("--no-daemon\n-C\n%s\n", dir)), "%q", got)
	hook := core.codex_hook_command(CX_CLI, "codex-stop")
	testing.expectf(t, strings.contains(got, core.codex_hook_hash("stop", hook, core.CODEX_HOOK_TIMEOUT)), "this machine's CLI, trusted here: %q", got)
	// another tab in it, as the user's: this machine's own Full access default (never the hub's);
	// flags under this machine's rule, an account refused
	state.settings.codex_full_access = true
	os.remove(argf)
	testing.expect(t, core.run_command(core.New_Claude_Tab{session = sess, harness = .Codex}, hub).ok)
	state.settings.codex_full_access = false
	got = read_argv(argf)
	testing.expectf(t, strings.has_prefix(got, "--dangerously-bypass-approvals-and-sandbox\n--no-daemon\n"), "this machine's default: %q", got)
	testing.expect(t, !core.run_command(core.New_Claude_Tab{session = sess, harness = .Codex, args = {"--no-daemon"}}, hub).ok, "Codex's flag rule")
	testing.expect(t, !core.run_command(core.New_Claude_Tab{session = sess, harness = .Codex, account = "/x"}, hub).ok)
	// its row (open_session with its id, as a hub's click sends it): resumed in Codex
	sid := "01a1d0d6-5353-7ff3-9308-ff91070ad5aa"
	core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = sid}, CX_SCRIPT)
	core.run_command(core.Close_Session{session = sess}, core.Caller{kind = .Internal})
	os.remove(argf)
	r = core.run_command(core.Open_Session_Cmd{project_id = pid, pi_session_id = sid}, hub)
	testing.expect(t, r.ok, r.error)
	if tid := core.claude_tab_of_session(sid); tid != 0 {
		_, tb, _ := core.find_tab(tid)
		testing.expect(t, tb != nil && core.tab_harness(tb^) == .Codex, "resumed in Codex")
	} else do testing.fail_now(t, "no tab resumed it")
	got = read_argv(argf)
	testing.expectf(t, strings.has_prefix(got, fmt.tprintf("resume\n%s\n--no-daemon\n", sid)), "%q", got)
}

// Text Deckhand puts into a Codex composer on its own initiative goes through the one rule
// (codex_paste_refusal: the composer rule, and only while Codex is not working or blocked): a
// dropped file's path, anyone's send_text but the user's. The user's own typing and ⌘V are theirs.
@(test)
codex_generated_paste :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	dir := cx_dir("paste")
	got := fmt.tprintf("%s/stdin", dir)
	os.set_env("DECKHAND_CODEX_CMD", fmt.tprintf("exec cat > %s", got))
	_, _, tab := cx_codex_session(t, "paste")
	_, tb, _ := core.claude_tab_of(tab)
	cx_paste_mode(tab)
	cx_osc(tab, .Idle)
	mention := "'/tmp/example @README.txt' "
	testing.expect_value(t, core.codex_paste_refusal(tb, mention), "an @mention would open Codex's file or agent picker; send the name without @")
	testing.expect_value(t, core.codex_paste_refusal(tb, "'/tmp/notes.txt' "), "")
	// the user typing first: a drop still goes in beside it
	core.claude_note_typed(tb)
	testing.expect_value(t, core.codex_paste_refusal(tb, "'/tmp/notes.txt' "), "")
	cx_osc(tab, .Working)
	testing.expect_value(t, core.codex_paste_refusal(tb, "'/tmp/notes.txt' "), "Codex is working")
	cx_osc(tab, .Idle)
	// send_text: a script's and a hub's go through the rule; the user's own paste is theirs
	testing.expect_value(t, core.run_command(core.Send_Text{tab_id = tab, text = mention}, CX_SCRIPT).error, "an @mention would open Codex's file or agent picker; send the name without @")
	testing.expect_value(t, core.run_command(core.Send_Text{tab_id = tab, text = "/new"}, CX_SCRIPT).error, "text starting with / would be a Codex command (/ slash command, ! shell, $ skill): Deckhand sends only messages")
	testing.expect(t, !core.run_command(core.Send_Text{tab_id = tab, text = mention}, core.Caller{kind = .UI, hub = true}).ok, "a hub's")
	// a drop (generated: the window sets it for dropped paths only): the core decides, on its own
	// state, right before writing; the reason comes back for the toast
	cx_osc(tab, .Working)
	testing.expect_value(t, core.run_command(core.Send_Text{tab_id = tab, text = "'/tmp/notes.txt' ", generated = true}, CX_UI).error, "Codex is working")
	cx_osc(tab, .Idle)
	testing.expect_value(t, core.run_command(core.Send_Text{tab_id = tab, text = mention, generated = true}, CX_UI).error, "an @mention would open Codex's file or agent picker; send the name without @")
	testing.expect_value(t, core.json_path(core.command_wire_json(core.Send_Text{tab_id = tab, text = "x", generated = true}), "generated"), "true")
	// the flag only ever makes the core stricter: claiming it gains a caller nothing (not set, a
	// script is checked all the same; set on a shell tab, nothing changes)
	testing.expect(t, !core.run_command(core.Send_Text{tab_id = tab, text = mention, generated = false}, CX_SCRIPT).ok)
	ts, _, _ := core.find_tab(tab)
	sh := core.run_command(core.New_Shell_Tab{session = ts.id}, CX_UI).created_id
	testing.expect(t, core.run_command(core.Send_Text{tab_id = sh, text = "echo @x", generated = true}, CX_UI).ok, "not a Codex tab: as without it")
	testing.expect(t, core.run_command(core.Send_Text{tab_id = tab, text = "@mine\n"}, CX_UI).ok, "the user's own ⌘V")
	testing.expectf(t, strings.contains(cx_wait_contains(got, "@mine"), "@mine"), "the user's paste went in")
}

// The Enter after a held text's paste is written only if nothing changed meanwhile: a submission
// (the hooks' submitted) cancels it, and Codex working or blocked by then drops it (an Enter
// during a turn would steer it).
@(test)
codex_delayed_enter_rechecked :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	dir := cx_dir("enter")
	got := fmt.tprintf("%s/stdin", dir)
	ready := fmt.tprintf("%s/ready", dir)
	os.set_env("DECKHAND_CODEX_CMD", fmt.tprintf("stty raw -echo; : > %s; exec cat > %s", ready, got))
	_, _, tab := cx_codex_session(t, "enter")
	cx_paste_mode(tab)
	for _ in 0 ..< 2000 {
		if os.exists(ready) do break
		time.sleep(5 * time.Millisecond)
	}
	enters :: proc(s: string) -> int {return strings.count(s, "\r")}
	// 1. Codex reports working between the paste and its Enter: no Enter
	testing.expect(t, core.run_command(core.Claude_Prompt{tab_id = tab, text = "first"}, CX_CONTROL).ok)
	cx_osc(tab, .Idle)
	core.claude_tick()
	testing.expectf(t, strings.contains(cx_wait_contains(got, "first", tick = false), "first"), "pasted")
	cx_osc(tab, .Working)
	time.sleep(core.CLAUDE_ENTER_DELAY + 20 * time.Millisecond)
	core.claude_tick()
	testing.expect_value(t, enters(cx_read_after(got, 100)), 0)
	// 2. a submission between the paste and its Enter: cancelled
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "idle"}, CX_SCRIPT)
	cx_osc(tab, .Idle)
	testing.expect(t, core.run_command(core.Claude_Prompt{tab_id = tab, text = "second"}, CX_CONTROL).ok)
	core.claude_tick()
	testing.expectf(t, strings.contains(cx_wait_contains(got, "second", tick = false), "second"), "pasted")
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "submitted"}, CX_SCRIPT)
	time.sleep(core.CLAUDE_ENTER_DELAY + 20 * time.Millisecond)
	core.claude_tick()
	testing.expect_value(t, enters(cx_read_after(got, 100)), 0)
	// 3. nothing changed: the Enter goes
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "idle"}, CX_SCRIPT)
	testing.expect(t, core.run_command(core.Claude_Prompt{tab_id = tab, text = "third"}, CX_CONTROL).ok)
	core.claude_tick()
	time.sleep(core.CLAUDE_ENTER_DELAY + 20 * time.Millisecond)
	core.claude_tick()
	testing.expect_value(t, enters(cx_wait_contains(got, "\r")), 1)
	testing.expect_value(t, enters(cx_read_after(got, 100)), 1)
}

// Resume from its row: `codex resume <id>` in a Codex-only session of its project; flags and
// accounts never; a Claude conversation's id is not a Codex one.
@(test)
codex_resume_from_row :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	dir, sess, tab := cx_codex_session(t, "resume")
	sid := "01a1d0d6-5353-7ff3-9308-ff91070ad530"
	testing.expect(t, core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = sid}, CX_SCRIPT).ok)
	core.run_command(core.Close_Session{session = sess}, core.Caller{kind = .Internal})
	testing.expect(t, core.find_session(sess) == nil, "closed")
	argf := fmt.tprintf("%s/argv", dir)
	os.set_env("DECKHAND_CODEX_CMD", fmt.tprintf(`printf '%%s\n' "$@" > '%s.tmp'; mv '%s.tmp' '%s'; exec sleep 30`, argf, argf, argf))
	r := core.run_command(core.Claude_Resume{claude_session_id = sid}, CX_UI)
	testing.expect(t, r.ok, r.error)
	_, tb, ct := core.claude_tab_of(r.created_id)
	testing.expect(t, ct != nil && ct.harness == .Codex && ct.session_id == sid && tb.title == "Codex")
	got := ""
	for _ in 0 ..< 50 {
		data, _ := os.read_entire_file(argf, context.temp_allocator)
		got = string(data)
		if strings.contains(got, "hooks.state") do break
		time.sleep(20 * time.Millisecond)
	}
	testing.expectf(t, strings.has_prefix(got, fmt.tprintf("resume\n%s\n--no-daemon\n-C\n", sid)), "%q", got)
	// the same conversation again: its tab is focused, never a second one
	r2 := core.run_command(core.Claude_Resume{claude_session_id = sid}, CX_UI)
	testing.expect_value(t, r2.created_id, r.created_id)
	// harness mismatch: a Claude tab never resumes a Codex conversation, nor the reverse
	s, _, _ := core.find_tab(r.created_id)
	testing.expect_value(t, core.run_command(core.New_Claude_Tab{session = s.id, resume = sid, harness = .Claude}, CX_UI).error, "that id is another harness's conversation")
	// accounts: refused for Codex; flags: Codex's own rule (codex_user_flags)
	testing.expect_value(t, core.run_command(core.New_Claude_Tab{session = s.id, harness = .Codex, args = {"exec"}}, CX_UI).error, core.CODEX_NOT_A_FLAG)
	testing.expect_value(t, core.run_command(core.New_Claude_Tab{session = s.id, harness = .Codex, args = {"-m", "o3"}}, CX_CONTROL).error, "only the user sets Codex's flags")
	testing.expect(t, !core.run_command(core.New_Claude_Tab{session = s.id, harness = .Codex, account = "/x"}, CX_UI).ok)
	testing.expect_value(t, core.run_command(core.New_Claude_Tab{session = s.id, harness = .Codex, resume = "--last"}, CX_UI).error, "resume must be a Codex session id")
}

// Held prompts: only at Codex's idle per OSC 7501 (and the hooks once they report), bracketed paste,
// nothing typed; never during a turn or a dialog; Send now too.
@(test)
codex_held_prompts :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	dir := cx_dir("held")
	got := fmt.tprintf("%s/stdin", dir)
	os.set_env("DECKHAND_CODEX_CMD", fmt.tprintf("exec cat > %s", got))
	_, _, tab := cx_codex_session(t, "held")
	_, tb, ct := core.claude_tab_of(tab)
	cx_paste_mode(tab)
	// refusals, with the reason
	for bad in ([]string{"/new", "!ls", "$skill", "look at @x"}) {
		r := core.run_command(core.Claude_Prompt{tab_id = tab, text = bad}, CX_CONTROL)
		testing.expectf(t, !r.ok && r.error != "", "%q: %v", bad, r)
	}
	testing.expect(t, core.run_command(core.Claude_Prompt{tab_id = tab, text = "hello codex"}, CX_CONTROL).ok)
	// no OSC 7501 yet (a login or trust dialog): it waits, Send now too
	testing.expect_value(t, cx_read_after(got, 100), "")
	testing.expect_value(t, core.run_command(core.Claude_Held_Op{tab_id = tab, op = "send"}, CX_UI).error, "Codex is starting (or a dialog of its own is open)")
	// working: Enter would steer the turn
	cx_osc(tab, .Working)
	testing.expect_value(t, cx_read_after(got, 100), "")
	testing.expect_value(t, core.run_command(core.Claude_Held_Op{tab_id = tab, op = "send"}, CX_UI).error, "Codex is working")
	// a permission dialog
	cx_osc(tab, .Blocked, .Permission)
	_, why := core.claude_ready(tb, ct)
	testing.expect_value(t, why, "Codex is waiting for you")
	testing.expect_value(t, core.json_path(core.state_json(), "open_sessions.0.tabs.0.held_wait"), "Codex is waiting for you")
	// idle (its composer up, before any hook: SessionStart is lazy): it goes, as a bracketed paste
	cx_osc(tab, .Idle)
	text := cx_wait_contains(got, "hello codex")
	testing.expectf(t, strings.contains(text, "\x1b[200~hello codex\x1b[201~"), "%q", text)
	testing.expect_value(t, len(ct.held), 0)
	testing.expect_value(t, ct.turn, core.Claude_Turn.Working) // until its hooks say otherwise
	// the hooks say working: held again even if OSC 7501 lags at idle
	time.sleep(core.CLAUDE_ENTER_DELAY + 20 * time.Millisecond)
	core.claude_tick()
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "submitted"}, CX_SCRIPT)
	core.run_command(core.Claude_Prompt{tab_id = tab, text = "second"}, CX_CONTROL)
	_, why = core.claude_ready(tb, ct)
	testing.expect_value(t, why, "Codex is working")
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "waiting"}, CX_SCRIPT)
	_, why = core.claude_ready(tb, ct)
	testing.expect_value(t, why, "Codex is waiting for you")
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "idle"}, CX_SCRIPT)
	core.claude_note_typed(tb)
	_, why = core.claude_ready(tb, ct)
	testing.expect_value(t, why, "you are typing a message")
	// Send now: into what is typed, at idle only
	testing.expect(t, core.run_command(core.Claude_Held_Op{tab_id = tab, op = "send"}, CX_UI).ok)
	testing.expect_value(t, len(ct.held), 0)
	// Restart with model's /model is Claude Code's: never pasted into Codex
	testing.expect_value(t, core.claude_paste_message(tb, core.CLAUDE_MODEL_COMMAND, slash = true), "not Deckhand's own command")
}

// Comments into a Codex tab: Send now pastes only Deckhand's fixed line, at Codex's idle (OSC 7501
// and its hooks), as for Claude; its UserPromptSubmit hook takes them (claude.comments) and
// claude.attached clears them. Deckhand's paste keeps the composer rule.
@(test)
codex_comments_send_now :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	dir := cx_dir("cmsend")
	got := fmt.tprintf("%s/stdin", dir)
	os.set_env("DECKHAND_CODEX_CMD", fmt.tprintf("exec cat > %s", got))
	_, sess, tab := cx_codex_session(t, "cmsend")
	s := core.find_session(sess)
	b := core.Tab{id = core.new_id(), kind = core.Browser_Tab{url = "about:blank"}, title = strings.clone("Page"), status = .Running}
	core.pane_add_tab(s, b)
	testing.expect(t, core.run_command(core.Comment_Add{source = .Browser, tab_id = b.id, what = "button", text = "make it blue"}).ok)
	core.session_show_tab(s, tab)
	cx_paste_mode(tab)
	// working: refused with Codex's words
	cx_osc(tab, .Working)
	r := core.run_command(core.Comments_Send_Now{session = sess}, CX_UI)
	testing.expect_value(t, r.error, "Codex is working: wait for its turn to end")
	cx_osc(tab, .Idle)
	r = core.run_command(core.Comments_Send_Now{session = sess}, CX_UI)
	testing.expect(t, r.ok, r.error)
	text := cx_wait_contains(got, core.CLAUDE_SEND_NOW_LINE)
	testing.expectf(t, strings.has_prefix(text, strings.concatenate({"\x1b[200~", core.CLAUDE_SEND_NOW_LINE, "\x1b[201~"})), "%q", text)
	// the hook's take, then its ack: gone
	data := core.run_command(core.Claude_Comments{tab_id = tab}, CX_SCRIPT).data
	testing.expect(t, strings.contains(core.json_path(data, "text"), "make it blue"), data)
	att := core.json_path(data, "attachment_id")
	id: u64
	for ch in att do id = id * 10 + u64(ch - '0')
	testing.expect(t, core.run_command(core.Claude_Attached{tab_id = tab, attachment_id = id}, CX_SCRIPT).ok)
	testing.expect_value(t, len(core.find_session(sess).comments), 0)
	// Deckhand's own text into Codex keeps the composer rule
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "idle"}, CX_SCRIPT)
	time.sleep(core.CLAUDE_ENTER_DELAY + 20 * time.Millisecond)
	core.claude_tick()
	_, tb, _ := core.claude_tab_of(tab) // (the browser tab moved the session's tabs)
	why := core.claude_paste_message(tb, "see @x")
	testing.expectf(t, strings.contains(why, "@mention"), "%q", why)
}

// The bars: signed out (Codex reports no OSC 7501 behind its login screen); hooks silent after its
// first turn began with no hook in GRACE; both go when what they say is no longer so.
@(test)
codex_status_bars :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	core.codex_login_set(.Signed_Out)
	_, _, tab := cx_codex_session(t, "bars")
	_, tb, _ := core.claude_tab_of(tab)
	core.claude_status_tick()
	testing.expect_value(t, core.claude_status_message(tb), core.CODEX_SIGNED_OUT)
	testing.expect(t, !core.claude_hooks_silent(tb), "no turn yet")
	// signed in on its own screen: the composer reports idle
	cx_osc(tab, .Idle)
	core.claude_status_tick()
	testing.expect_value(t, core.claude_status_message(tb), "")
	testing.expect_value(t, core.codex_login_state(), core.Codex_Login.Unknown) // asked again at the next start
	core.codex_login_set(.Signed_In)
	// idle for long: not silent (SessionStart is lazy)
	later := time.tick_add(time.tick_now(), core.CLAUDE_HOOKS_GRACE + time.Second)
	core.claude_status_tick(later)
	testing.expect(t, !core.claude_hooks_silent(tb, later))
	// a turn ran, no hook in GRACE: silent
	cx_osc(tab, .Working)
	now := time.tick_now()
	core.claude_status_tick(now)
	later = time.tick_add(now, core.CLAUDE_HOOKS_GRACE + time.Second)
	testing.expect(t, core.claude_hooks_silent(tb, later))
	testing.expect_value(t, core.claude_status_message(tb, later), core.CODEX_HOOKS_SILENT)
	testing.expect(t, !strings.contains(core.state_json(), "claude_version_old"), "never Claude's version bar")
	// a hook reports: no bar
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "submitted"}, CX_SCRIPT)
	testing.expect(t, !core.claude_hooks_silent(tb, later))
	testing.expect_value(t, core.claude_status_message(tb, later), "")
}

// Too old to start at all (no --no-daemon, before 0.157), not installed: never started, with what
// to do.
@(test)
codex_too_old_and_missing :: proc(t: ^testing.T) {
	context.allocator = cx_reset(version = "0.156.0")
	defer cx_done()
	testing.expect_value(t, core.codex_version(), "0.156.0")
	dir := cx_dir("old")
	pid := core.run_command(core.Add_Project{cwd = dir}, CX_UI).created_id
	r := core.run_command(core.New_Claude_Session{project_id = pid, harness = .Codex}, CX_UI)
	// #135: the reason, not only "could not start Codex" (a hub forwarding the start sees only this)
	testing.expect_value(t, r.error, fmt.tprintf("Codex 0.156.0 is older than %s: update it with `npm install -g @openai/codex@latest`", core.CODEX_PLAIN_MIN_VERSION))
	testing.expect_value(t, len(state.open_sessions), 0)
	core.harness_installed_probe[.Codex] = proc() -> bool {return false}
	defer core.harness_installed_probe[.Codex] = nil
	r = core.run_command(core.New_Claude_Session{project_id = pid, harness = .Codex}, CX_SCRIPT)
	testing.expect_value(t, r.error, core.CODEX_MISSING)
	testing.expect_value(t, core.codex_label("New Codex tab"), "New Codex tab — Codex not installed")
}

// Old enough to start (--no-daemon, 0.157) but without OSC 7501 (before 0.163): a plain tab, as an
// old pi starts without the integration. Only `--no-daemon -C <cwd>` and the user's flags: no
// hooks, no MCP server, no token in its environment; a bar says what is missing and how to update;
// Deckhand types nothing into it.
@(test)
codex_too_old_plain :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	// the socket runs, so a Codex tab new enough gets its token (the control for what follows)
	rt := cx_dir("rt")
	os.set_env("DECKHAND_RUNTIME_DIR", rt)
	rdir, rok := core.sock_runtime_dir(context.temp_allocator)
	testing.expect(t, rok && core.socket_start(rdir), "socket_start")
	defer core.socket_stop(proc() {core.inbox_drain()})
	cmd :: proc(dir: string) -> string {
		args := fmt.tprintf("%s/args", dir)
		return fmt.tprintf(`printf '%%s\n' "$@" > '%s.tmp'; env > '%s/env'; mv '%s.tmp' '%s'; exec sleep 30`, args, dir, args, args)
	}
	newer := cx_dir("newer")
	os.set_env("DECKHAND_CODEX_CMD", cmd(newer))
	np := core.run_command(core.Add_Project{cwd = newer}, CX_UI).created_id
	testing.expect(t, core.run_command(core.New_Claude_Session{project_id = np, harness = .Codex}, CX_UI).ok)
	testing.expect(t, strings.contains(cx_wait_file(fmt.tprintf("%s/args", newer)), "hooks.SessionStart"), "the hooks")
	testing.expect(t, strings.contains(cx_wait_file(fmt.tprintf("%s/env", newer)), "DECKHAND_CLAUDE_TOKEN="), "a token")
	// 0.160.0
	os.set_env("DECKHAND_CODEX_BIN", cx_fake_install(cx_dir("oldbin"), "0.160.0"))
	dir := cx_dir("plain")
	args := fmt.tprintf("%s/args", dir)
	envf := fmt.tprintf("%s/env", dir)
	os.set_env("DECKHAND_CODEX_CMD", cmd(dir))
	pid := core.run_command(core.Add_Project{cwd = dir}, CX_UI).created_id
	r := core.run_command(core.New_Claude_Session{project_id = pid, harness = .Codex}, CX_UI)
	testing.expect(t, r.ok, r.error)
	s := core.find_session(r.created_id)
	testing.expect(t, s != nil)
	if s == nil do return
	tab := s.tabs[0].id
	core.run_command(core.Focus_Session{session = s.id}, CX_UI)
	got := cx_wait_file(args)
	testing.expect_value(t, got, fmt.tprintf("--no-daemon\n-C\n%s\n", dir))
	envs := cx_wait_file(envf)
	for no in ([]string{"DECKHAND_CLAUDE_TOKEN", "DECKHAND_SOCKET", "PI_DESK_", "DECKHAND_CLAUDE_TAB"}) do testing.expectf(t, !strings.contains(envs, no), "%s in a plain tab's environment", no)
	_, tb, _ := core.claude_tab_of(tab)
	testing.expect_value(t, core.codex_plain_version(tab), "0.160.0")
	msg := core.claude_status_message(tb)
	testing.expectf(t, strings.contains(msg, "Codex 0.160.0 is older than 0.163.0") && strings.contains(msg, "npm install -g @openai/codex@latest"), "%q", msg)
	testing.expect(t, strings.contains(core.state_json(), `"codex_version_old":"0.160.0"`), "in the snapshot")
	// never silent hooks (it has none), even after a long while
	later := time.tick_add(time.tick_now(), core.CLAUDE_HOOKS_GRACE + time.Second)
	core.claude_status_tick(later)
	testing.expect(t, !core.claude_hooks_silent(tb, later))
	// Deckhand types nothing into it: no held prompts, no pastes
	testing.expect_value(t, core.run_command(core.Claude_Prompt{tab_id = tab, text = "hello"}, CX_CONTROL).error, core.CODEX_PLAIN_REFUSAL)
	testing.expect_value(t, core.codex_paste_refusal(tb, "hello"), core.CODEX_PLAIN_REFUSAL)
	// Dismiss: gone for this run
	core.claude_status_dismiss(tb)
	testing.expect_value(t, core.claude_status_message(tb), "")
}

// #135: a standalone install (no npm or Homebrew path) gets its version from `codex --version`,
// once per binary; output that is not a version gives none.
@(test)
codex_version_from_run :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	d := cx_dir("standalone")
	defer os.remove_all(d)
	bin := fmt.tprintf("%s/codex", d)
	count := fmt.tprintf("%s/runs", d)
	// as codex does at every start (#135): its helper links under $CODEX_HOME/tmp/arg0. The run's
	// CODEX_HOME is a new empty folder (never ~/.codex), gone afterwards
	script := fmt.tprintf("#!/bin/sh\n[ \"$1\" = --version ] || exit 2\ncase \"$CODEX_HOME\" in /*) ;; *) exit 3;; esac\n[ -z \"$(ls -A \"$CODEX_HOME\")\" ] || exit 4\nmkdir -p \"$CODEX_HOME/tmp/arg0\"\necho \"$CODEX_HOME\" >> '%s'\necho 'codex-cli 0.168.0'\n", count)
	_ = os.write_entire_file(bin, transmute([]u8)script)
	posix.chmod(strings.clone_to_cstring(bin, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})
	testing.expect_value(t, core.codex_version_of(bin), "0.168.0")
	testing.expect_value(t, core.codex_version_of(bin), "0.168.0")
	runs, _ := os.read_entire_file(count, context.temp_allocator)
	home := strings.trim_space(string(runs))
	testing.expect(t, home != "" && !strings.contains(home, "\n"), "cached: run once") // one line
	testing.expect(t, !strings.contains(home, "/.codex"), home)
	testing.expect(t, !os.exists(home), "the scratch CODEX_HOME is removed")
	other := fmt.tprintf("%s/codex2", d)
	_ = os.write_entire_file(other, transmute([]u8)string("#!/bin/sh\necho 'something else'\n"))
	posix.chmod(strings.clone_to_cstring(other, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})
	testing.expect_value(t, core.codex_version_of(other), "")
}

// #135: Codex's own installer keeps each release under ~/.codex/packages/standalone/releases/
// <version>-<target>/: the version is read from that path (never run), and its update hint is that
// installer, not npm.
@(test)
codex_standalone_layout :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	R :: "/home/u/.codex/packages/standalone/releases/"
	cases := [][2]string{
		{R + "0.135.0-x86_64-unknown-linux-musl/bin/codex", "0.135.0"},
		{R + "0.170.1-aarch64-apple-darwin/codex", "0.170.1"},
		{R + "0.171.0-alpha.2-x86_64-unknown-linux-musl/bin/codex", "0.171.0-alpha.2"},
		{R + "0.171.0-beta-aarch64-unknown-linux-musl/bin/codex", "0.171.0-beta"},
		{R + "0.171.0/bin/codex", "0.171.0"},
		{R + "latest-x86_64/bin/codex", ""},
		{R + "0.171-x86_64/bin/codex", ""},
		{"/home/u/.local/bin/codex", ""},
	}
	for c in cases do testing.expectf(t, core.codex_standalone_version(c[0]) == c[1], "%s: %q", c[0], core.codex_standalone_version(c[0]))
	// a real (fake) layout behind ~/.local/bin/codex: its version, the binary never run
	d := cx_dir("standalone-layout")
	defer os.remove_all(d)
	rel := fmt.tprintf("%s/.codex/packages/standalone/releases/0.135.0-x86_64-unknown-linux-musl/bin", d)
	os.make_directory_all(rel)
	ran := fmt.tprintf("%s/ran", d)
	_ = os.write_entire_file(fmt.tprintf("%s/codex", rel), transmute([]u8)fmt.tprintf("#!/bin/sh\ntouch '%s'\necho 'codex-cli 9.9.9'\n", ran))
	posix.chmod(strings.clone_to_cstring(fmt.tprintf("%s/codex", rel), context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})
	os.make_directory_all(fmt.tprintf("%s/.local/bin", d))
	link := fmt.tprintf("%s/.local/bin/codex", d)
	posix.symlink(strings.clone_to_cstring(fmt.tprintf("%s/codex", rel), context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator))
	testing.expect_value(t, core.codex_version_of(link), "0.135.0")
	testing.expect(t, !os.exists(ran), "never run")
	testing.expect_value(t, core.codex_update_hint(link), fmt.tprintf("with Codex's own installer (`%s`)", core.CODEX_STANDALONE_INSTALL_COMMAND))
}

// The version from where codex links to (never run).
@(test)
codex_version_detection :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	link := cx_fake_install(cx_dir("ver"), "0.167.2")
	testing.expect_value(t, core.codex_version_of(link), "0.167.2")
	testing.expect_value(t, core.codex_version_of("/opt/homebrew/Caskroom/codex/0.170.1/codex-aarch64-apple-darwin"), "0.170.1")
	testing.expect_value(t, core.codex_version_of("/usr/local/bin/some-other"), "")
	testing.expect(t, core.claude_version_below("0.141.0", core.CODEX_MIN_VERSION))
	testing.expect(t, !core.claude_version_below("0.163.0", core.CODEX_MIN_VERSION))
	// a unit test never finds the developer's own codex on PATH (the other tests' pickers and
	// checklists stay as they were): only DECKHAND_CODEX_BIN's
	os.unset_env("DECKHAND_CODEX_BIN")
	core.codex_recheck()
	testing.expect_value(t, core.harness_binary(.Codex), "")
	testing.expect(t, !core.codex_installed(), "no codex in a unit test without DECKHAND_CODEX_BIN")
	os.set_env("DECKHAND_CODEX_BIN", link)
	core.codex_recheck()
	testing.expect(t, core.codex_installed())
	os.unset_env("DECKHAND_CODEX_BIN")
	core.codex_recheck()
}

// Codex's sign-in and state are never opened, listed or uploaded; its config is the user's.
@(test)
codex_credential_guard :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	home := cx_dir("home")
	old := os.get_env("HOME", context.temp_allocator)
	os.set_env("HOME", home)
	defer os.set_env("HOME", old)
	os.make_directory_all(fmt.tprintf("%s/.codex/sessions/2026/11/12", home))
	_ = os.write_entire_file(fmt.tprintf("%s/.codex/auth.json", home), transmute([]u8)string("{}"))
	for p in ([]string{"/.codex/auth.json", "/.codex/sessions/2026/11/12/rollout-x.jsonl", "/.codex/history.jsonl", "/.codex/state_5.sqlite", "/.codex/log/codex-tui.log", "/.codex/plugins/cache/x.json", "/.codex/hooks.json/x"}) {
		testing.expectf(t, core.settings_credential(strings.concatenate({home, p}, context.temp_allocator)), "%s refused", p)
	}
	for p in ([]string{"/.codex/config.toml", "/.codex/AGENTS.md", "/.codex/prompts/x.md", "/.codex/hooks.json", "/.codex/hooks/pre.sh", "/proj/.codex/config.toml", "/proj/notes.md"}) {
		testing.expectf(t, !core.settings_credential(strings.concatenate({home, p}, context.temp_allocator)), "%s allowed", p)
	}
	// a repo's own .codex/auth.json, and a hard link to the sign-in elsewhere
	testing.expect(t, core.settings_credential(fmt.tprintf("%s/proj/.codex/auth.json", home)))
	link := fmt.tprintf("%s/innocent.json", home)
	posix.link(strings.clone_to_cstring(fmt.tprintf("%s/.codex/auth.json", home), context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator))
	testing.expect(t, core.settings_credential(link, core.credential_ids()), "a hard link to auth.json")
	// CODEX_HOME is HOME (or above it): Codex's sign-in is $CODEX_HOME/auth.json, refused there too
	// (its folder is not all Codex's: only that file), and by inode
	os.set_env("CODEX_HOME", home)
	defer os.unset_env("CODEX_HOME")
	_ = os.write_entire_file(fmt.tprintf("%s/auth.json", home), transmute([]u8)string("{}"))
	testing.expect(t, core.settings_credential(fmt.tprintf("%s/auth.json", home)), "$CODEX_HOME/auth.json")
	testing.expect(t, !core.settings_credential(fmt.tprintf("%s/proj/notes.md", home)), "the rest of HOME is not Codex's")
	link2 := fmt.tprintf("%s/innocent2.json", home)
	posix.link(strings.clone_to_cstring(fmt.tprintf("%s/auth.json", home), context.temp_allocator), strings.clone_to_cstring(link2, context.temp_allocator))
	testing.expect(t, core.settings_credential(link2, core.credential_ids()), "a hard link to $CODEX_HOME/auth.json")
}

// The wire: harness "codex" on new_claude_session and new_claude_tab (anything else refused); the
// workspace keeps a Codex tab as kind "codex" (an older Deckhand drops it, never starting claude on
// its id) and its record with harness .Codex.
@(test)
codex_wire_and_persist :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	cmd, err := core.parse_command(`{"type":"new_claude_session","project_id":1,"harness":"codex"}`, context.temp_allocator)
	testing.expect_value(t, err, "")
	c, is := cmd.(core.New_Claude_Session)
	testing.expect(t, is && c.harness == .Codex)
	cmd, err = core.parse_command(`{"type":"new_claude_tab","session":1,"harness":"claude"}`, context.temp_allocator)
	testing.expect(t, err == "" && cmd.(core.New_Claude_Tab).harness == .Claude)
	_, err = core.parse_command(`{"type":"new_claude_tab","session":1,"harness":"gpt"}`, context.temp_allocator)
	testing.expect_value(t, err, "harness must be claude, codex, agy or copilot")
	testing.expect(t, strings.contains(core.command_json(core.New_Claude_Session{project_id = 3, harness = .Codex}, true), `"harness":"codex"`))
	testing.expect(t, !strings.contains(core.command_json(core.New_Claude_Session{project_id = 3, harness = .Claude}, true), `harness`), "Claude's wire is unchanged")
	// the window's commands to its core (command_wire_json): the harness crosses, both commands
	for c in ([]core.Command{core.New_Claude_Session{project_id = 3, harness = .Codex}, core.New_Claude_Tab{session = 2, harness = .Codex}}) {
		js := core.command_wire_json(c)
		back, perr := core.parse_command(js, context.temp_allocator)
		testing.expect_value(t, perr, "")
		#partial switch x in back {
		case core.New_Claude_Session: testing.expect(t, x.harness == .Codex, js)
		case core.New_Claude_Tab:     testing.expect(t, x.harness == .Codex, js)
		case:                         testing.fail_now(t, js)
		}
	}
	testing.expect(t, !strings.contains(core.command_wire_json(core.New_Claude_Session{project_id = 3, harness = .Claude}), "harness"), "Claude's wire is unchanged")
	_, sess, tab := cx_codex_session(t, "persist")
	sid := "01a1d0d6-5353-7ff3-9308-ff91070ad530"
	core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = sid}, CX_SCRIPT)
	saved := core.workspace_json()
	testing.expect(t, strings.contains(saved, `"kind":"codex"`), saved)
	testing.expect(t, strings.contains(saved, `"codex":true`), saved)
	// back from the saved workspace: the Codex tab (not started until shown) and its record
	pid := core.find_session(sess).project_id
	core.run_command(core.Close_Session{session = sess}, core.Caller{kind = .Internal})
	clear(&state.claude_history)
	testing.expect_value(t, core.workspace_restore(saved), "")
	testing.expect(t, len(state.claude_history) == 1 && state.claude_history[0].harness == .Codex, "its record")
	found := false
	for &o in state.open_sessions do if o.project_id == pid && o.pi_session_id == sid {
		testing.expect(t, core.tab_harness(o.tabs[0]) == .Codex && o.tabs[0].status == .Not_Started && o.tabs[0].title == "Codex")
		found = true
	}
	testing.expect(t, found, "restored")
	// shown, it starts with Codex installed and Claude Code not (its harness's check, not Claude's)
	core.harness_installed_probe[.Claude] = proc() -> bool {return false}
	defer core.harness_installed_probe[.Claude] = nil
	core.harness_found[.Claude] = .No
	for &o in state.open_sessions do if o.project_id == pid && o.pi_session_id == sid {
		core.focus_session(o.id, core.Caller{kind = .UI})
		testing.expect(t, o.tabs[0].status != .Not_Started && o.tabs[0].status != .Exited, "started")
	}
	core.harness_found[.Claude] = .Yes
	// a saved Codex tab with flags or a non-UUID id is not restored
	r := core.run_command(core.Restore_Session{project_id = pid, pi_session_id = "abc-1", agent = .Claude, tabs = {{kind = .Claude, claude_id = "abc-1", harness = .Codex}}}, core.Caller{kind = .Internal})
	testing.expect(t, !r.ok, "not a Codex session id")
	// a saved Codex main tab with the user's flags comes back with them (Codex's own rule)
	n := len(state.open_sessions)
	fid := "01a1d0d6-5353-7ff3-9308-ff91070ad5fe"
	r = core.run_command(core.Restore_Session{project_id = pid, pi_session_id = fid, agent = .Claude, tabs = {{kind = .Claude, claude_id = fid, harness = .Codex, args = {"-m", "o3"}}, {kind = .Claude, harness = .Codex, args = {"--search"}}}}, core.Caller{kind = .Internal})
	testing.expect(t, r.ok, r.error)
	if s := core.find_session(r.created_id); s != nil && len(s.tabs) == 2 {
		testing.expect_value(t, strings.join(s.tabs[0].kind.(core.Claude_Tab).args, " ", context.temp_allocator), "-m o3")
		testing.expect_value(t, strings.join(s.tabs[1].kind.(core.Claude_Tab).args, " ", context.temp_allocator), "--search")
	} else do testing.fail_now(t, "restored with both tabs")
	testing.expect_value(t, len(state.open_sessions), n + 1)
	// a Codex record with its flags: kept; one with a flag Codex's rule refuses: not
	core.run_command(core.Claude_Restore_History{records = {{id = "01a1d0d6-5353-7ff3-9308-ff91070ad5fd", project = "/w/p", cwd = "/w/p", harness = .Codex, args = {"-m", "o3"}}, {id = "01a1d0d6-5353-7ff3-9308-ff91070ad5fc", project = "/w/p", cwd = "/w/p", harness = .Codex, args = {"--no-daemon"}}}}, core.Caller{kind = .Internal})
	rec, _ := core.claude_record("01a1d0d6-5353-7ff3-9308-ff91070ad5fd")
	testing.expect(t, rec != nil && len(rec.args) == 2, "a Codex record keeps its flags")
	bad, _ := core.claude_record("01a1d0d6-5353-7ff3-9308-ff91070ad5fc")
	testing.expect(t, bad == nil, "a refused flag: not restored")
	// a saved Codex main tab with a flag Codex refuses is skipped cleanly: refused before anything
	// is restored, never a session without its main tab
	n = len(state.open_sessions)
	bid := "01a1d0d6-5353-7ff3-9308-ff91070ad5ff"
	r = core.run_command(core.Restore_Session{project_id = pid, pi_session_id = bid, agent = .Claude, tabs = {{kind = .Claude, claude_id = bid, harness = .Codex, args = {"--no-daemon"}}, {kind = .Shell}}}, core.Caller{kind = .Internal})
	testing.expect(t, !r.ok, "a refused flag")
	testing.expect_value(t, len(state.open_sessions), n)
}

// Codex conversations found on disk (claude_disk.odin): CODEX_HOME's sessions/YYYY/MM/DD rollouts
// whose first line (session_meta) records the project's folder are rows ("harness":"codex", no
// path); a subagent's, one whose id is not its file's, another folder's and one Deckhand's history
// has are not; a click resumes it with `codex resume <id>`. The files are never written.
@(test)
codex_sessions_on_disk :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	home := cx_dir("codexhome")
	os.set_env("CODEX_HOME", home)
	defer os.unset_env("CODEX_HOME")
	dir := cx_dir("disk")
	day := fmt.tprintf("%s/sessions/2026/11/12", home)
	os.make_directory_all(day)
	ids := [5]string{"01a1d0d6-5353-7ff3-9308-ff91070ad531", "01a1d0d6-5353-7ff3-9308-ff91070ad532", "01a1d0d6-5353-7ff3-9308-ff91070ad533", "01a1d0d6-5353-7ff3-9308-ff91070ad534", "01a1d0d6-5353-7ff3-9308-ff91070ad535"}
	meta :: proc(id, cwd, source: string) -> string {
		return fmt.tprintf(`{{"timestamp":"2026-11-12T10:00:00Z","type":"session_meta","payload":{{"id":"%s","cwd":"%s","source":%s,"base_instructions":{{"text":"x"}}}}}}`+"\n"+`{{"type":"response_item"}}`+"\n", id, cwd, source)
	}
	write :: proc(day, id, text: string) {
		_ = os.write_entire_file(fmt.tprintf("%s/rollout-2026-11-12T10-00-00-%s.jsonl", day, id), transmute([]u8)text)
	}
	write(day, ids[0], meta(ids[0], dir, `"cli"`)) // listed
	write(day, ids[1], meta(ids[1], dir, `{"subagent":"review"}`)) // a subagent's
	write(day, ids[2], meta(ids[3], dir, `"cli"`)) // an id that is not its file's
	write(day, ids[3], meta(ids[3], "/elsewhere", `"cli"`)) // another folder's
	write(day, ids[4], meta(ids[4], dir, `"cli"`)) // Deckhand's own (its history row)
	core.run_command(core.Claude_Restore_History{records = {{id = ids[4], cwd = dir, project = dir, title = "mine", used = 1, harness = .Codex}}}, core.Caller{kind = .Internal})
	pid := core.run_command(core.Add_Project{cwd = dir}, CX_UI).created_id
	core.run_command(core.Select_Project{project_id = pid}, CX_UI)
	core.claude_disk_wait()
	listed := 0
	for f in state.claude_disk do if f.listed {
		listed += 1
		testing.expect_value(t, f.id, ids[0])
		testing.expect(t, f.harness == .Codex && f.path == "", "a Codex row, no path kept")
	}
	testing.expect_value(t, listed, 1)
	js := core.state_json()
	testing.expect(t, strings.contains(js, fmt.tprintf(`"id":"%s","project":`, ids[0])) && strings.contains(js, `"harness":"codex","found":true`), js)
	// a click: `codex resume <id>` in a Codex-only session of the project
	argf := fmt.tprintf("%s/argv", dir)
	os.set_env("DECKHAND_CODEX_CMD", fmt.tprintf(`printf '%%s\n' "$@" > '%s.tmp'; mv '%s.tmp' '%s'; exec sleep 30`, argf, argf, argf))
	r := core.run_command(core.Open_Session_Cmd{project_id = pid, pi_session_id = ids[0]}, CX_UI)
	testing.expect(t, r.ok, r.error)
	s := core.find_session(r.created_id)
	testing.expect(t, s != nil && core.open_session_harness(s) == .Codex)
	got := ""
	for _ in 0 ..< 50 {
		data, _ := os.read_entire_file(argf, context.temp_allocator)
		got = string(data)
		if strings.contains(got, "hooks.state") do break
		time.sleep(20 * time.Millisecond)
	}
	testing.expectf(t, strings.has_prefix(got, fmt.tprintf("resume\n%s\n--no-daemon\n-C\n", ids[0])), "%q", got)
	rec, _ := core.claude_record(ids[0])
	testing.expect(t, rec != nil && rec.harness == .Codex, "the history keeps it")
}

// A planted rollout's cwd never costs a path walk: one over CODEX_CWD_MAX bytes (or with a NUL)
// is skipped when read, before any comparison.
@(test)
codex_disk_long_cwd_skipped :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	day := cx_dir("longcwd")
	id := "01a1d0d6-5353-7ff3-9308-ff91070ad536"
	long := strings.concatenate({"/a", strings.repeat("/a", 20_000)})
	for c in ([]string{long, "/tmp/x\\u0000y", "/tmp/ok"}) {
		path := fmt.tprintf("%s/rollout-2026-11-12T10-00-00-%s.jsonl", day, id)
		_ = os.write_entire_file(path, transmute([]u8)fmt.tprintf(`{{"type":"session_meta","payload":{{"id":"%s","cwd":"%s","source":"cli"}}}}`+"\n", id, c))
		cwd, source, skip, _ := core.codex_first_line(path)
		testing.expectf(t, skip == (c != "/tmp/ok"), "%d bytes: skip %v", len(c), skip)
		if c == "/tmp/ok" do testing.expect(t, cwd == "/tmp/ok" && source == "cli", cwd)
	}
}

// Folders where only Codex ran are projects, as folders where only Claude ran are
// (claude_scan_projects): by the cwd of an interactive rollout (source "cli" or "vscode"; never
// `codex exec`'s or a subagent's); a folder pi knows stays one row; the launch's scan reads no
// rollout; a Rescan that no longer finds the folder drops it.
@(test)
codex_only_folders_are_projects :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	home := cx_dir("codexproj")
	os.set_env("CODEX_HOME", home)
	defer os.unset_env("CODEX_HOME")
	os.set_env("PI_CODING_AGENT_DIR", cx_dir("nopi"))
	defer os.unset_env("PI_CODING_AGENT_DIR")
	day := fmt.tprintf("%s/sessions/2026/11/12", home)
	os.make_directory_all(day)
	cli, ide, ex, sub := cx_dir("p-cli"), cx_dir("p-ide"), cx_dir("p-exec"), cx_dir("p-sub")
	rollout :: proc(day, n, cwd, source: string) -> string {
		id := fmt.tprintf("01a1d0d6-5353-7ff3-9308-ff91070ad5%s", n)
		path := fmt.tprintf("%s/rollout-2026-11-12T10-00-00-%s.jsonl", day, id)
		_ = os.write_entire_file(path, transmute([]u8)fmt.tprintf(`{{"type":"session_meta","payload":{{"id":"%s","cwd":"%s","source":%s}}}}`+"\n", id, cwd, source))
		return path
	}
	cli_path := rollout(day, "a1", cli, `"cli"`)
	rollout(day, "a2", ide, `"vscode"`)
	rollout(day, "a3", ex, `"exec"`)
	rollout(day, "a4", sub, `{"subagent":"review"}`)
	has :: proc(cwd: string) -> bool {
		p := core.project_by_cwd(cwd)
		return p != nil && p.group == .Projects
	}
	// the launch's scan: no rollout read (a Rescan follows: claude_startup_rescan_due)
	before := core.claude_disk_bytes_read
	core.rescan_now(claude = false)
	testing.expect_value(t, core.claude_disk_bytes_read - before, 0)
	testing.expect(t, !has(cli), "the launch reads no rollout")
	testing.expect(t, core.claude_startup_rescan_due(), "a Codex home with sessions/")
	cx_rescan() // the Rescan's worker (rescan_now on the main thread takes the cache as it is)
	testing.expect(t, has(cli) && has(ide), "interactive threads' folders")
	testing.expect(t, !has(ex) && !has(sub), "never codex exec's or a subagent's")
	if p := core.project_by_cwd(cli); p != nil do testing.expect(t, p.claude && p.dir == "", "found on disk only")
	// one row a folder, merged with the scan's others by cwd
	projects := make([dynamic]core.Project, context.temp_allocator)
	append(&projects, core.Project{cwd = cli, dir = "/pi/store"})
	core.claude_scan_prepare()
	core.claude_scan_projects(&projects)
	n := 0
	for p in projects do if p.cwd == cli do n += 1
	testing.expect_value(t, n, 1)
	testing.expect(t, !projects[0].claude, "pi's folder stays pi's")
	// the rollout gone: the next Rescan drops the folder
	os.remove(cli_path)
	cx_rescan()
	testing.expect(t, !has(cli) && has(ide), "dropped once no rollout records it")
}

// Folders where only Codex ran come from the found rows' saved cache: a Rescan reads no rollout the
// cache knows (the rows' pass read it, or an earlier run saved it); never the home folder; a cwd
// written with a trailing slash is the same folder for the project and its rows.
@(test)
codex_projects_from_cache :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	home := cx_dir("projcache")
	os.set_env("CODEX_HOME", home)
	defer os.unset_env("CODEX_HOME")
	defer cx_cache_clear()
	os.set_env("PI_CODING_AGENT_DIR", cx_dir("nopi"))
	defer os.unset_env("PI_CODING_AGENT_DIR")
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	defer os.set_env("HOME", old_home)
	fake_home := cx_dir("fakehome")
	os.set_env("HOME", fake_home)
	data := cx_dir("projcache-data")
	core.codex_disk_cache_at(data)
	a, b := cx_dir("pc-a"), cx_dir("pc-b")
	cx_rollout(home, "2026/11/12", cx_id(1), a, `"cli"`)
	cx_rollout(home, "2026/11/11", cx_id(2), strings.concatenate({b, "/"}), `"vscode"`) // a trailing slash
	cx_rollout(home, "2026/11/10", cx_id(3), fake_home, `"cli"`)
	link := fmt.tprintf("%s/homelink", cx_dir("links")) // a link to the home folder: the same folder
	posix.symlink(strings.clone_to_cstring(fake_home, context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator))
	cx_rollout(home, "2026/11/09", cx_id(4), link, `"cli"`)
	// the rows' pass reads every rollout once; the Rescan after it reads none
	pid := core.run_command(core.Add_Project{cwd = a}, CX_UI).created_id
	cx_disk_show(pid)
	before := core.claude_disk_bytes_read
	cx_rescan()
	testing.expect_value(t, core.claude_disk_bytes_read - before, 0)
	testing.expect(t, core.project_by_cwd(b) != nil, "a Codex-only folder (its cwd cleaned)")
	testing.expect(t, core.project_by_cwd(fake_home) == nil, "never the home folder")
	testing.expect(t, core.project_by_cwd(link) == nil, "never a link to the home folder")
	// b's row: its rollout's cwd had a trailing slash
	if p := core.project_by_cwd(b); p != nil {
		cx_disk_show(p.id)
		testing.expectf(t, cx_id(2) in cx_found(), "b's row: %v", cx_found())
	}
	// a relaunch: the saved cache, still nothing read
	cx_cache_clear()
	core.codex_disk_cache_at(data)
	before = core.claude_disk_bytes_read
	cx_rescan()
	testing.expect_value(t, core.claude_disk_bytes_read - before, 0)
	testing.expect(t, core.project_by_cwd(b) != nil, "from the saved cache")
}

// A Rescan on its worker (the Rescan command), waited for.
@(private = "file")
cx_rescan :: proc() {
	core.run_command(core.Rescan{}, CX_UI)
	for _ in 0 ..< 2000 {
		core.inbox_drain()
		if core.scan_thread == nil do break
		time.sleep(5 * time.Millisecond)
	}
}

// The synchronous scan on the main thread (a new Chats or main folder: rescan_now) never reads a
// rollout: Codex's folders come from the cache as it is, and a pass is started on the worker; the
// next Rescan (its worker) has what that pass read.
@(test)
codex_rescan_now_uses_cache :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	home := cx_dir("syncscan")
	os.set_env("CODEX_HOME", home)
	defer os.unset_env("CODEX_HOME")
	defer cx_cache_clear()
	os.set_env("PI_CODING_AGENT_DIR", cx_dir("nopi"))
	defer os.unset_env("PI_CODING_AGENT_DIR")
	a := cx_dir("sync-a")
	cx_rollout(home, "2026/11/12", cx_id(1), a, `"cli"`)
	inline := core.codex_disk_passes_inline
	core.rescan_now()
	testing.expect_value(t, core.codex_disk_passes_inline - inline, 0)
	core.claude_disk_wait() // the pass it started, on the worker
	cx_rescan()
	testing.expect(t, core.project_by_cwd(a) != nil, "the next Rescan has it")
}

// The lister looks at no more than codex_disk_dir_entries_max entries of any folder (a folder of
// junk is read no further), and a saved cache row longer than a row can be is not used.
@(test)
codex_disk_lister_bounded :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	defer cx_cache_clear()
	home := cx_dir("bounded")
	old := core.codex_disk_dir_entries_max
	core.codex_disk_dir_entries_max = 50
	defer core.codex_disk_dir_entries_max = old
	cx_rollout(home, "2026/11/12", cx_id(1), "/x", `"cli"`)
	for i in 0 ..< 300 {
		_ = os.write_entire_file(fmt.tprintf("%s/sessions/2026/11/12/junk-%d", home, i), nil)
		os.make_directory_all(fmt.tprintf("%s/sessions/2026/%d", home, 100 + i)) // numbered month folders
	}
	before := core.codex_disk_entries_seen
	_ = core.disk_files(.Codex, {{account = home, root = fmt.tprintf("%s/sessions", home)}})
	seen := core.codex_disk_entries_seen - before
	testing.expectf(t, seen <= 50 * 60, "%d entries looked at", seen) // ≤ 50 a folder, each folder walked
	testing.expectf(t, seen < 600, "%d entries looked at (a folder of 300 is read no further than 50)", seen)
	// a saved row: at most 16 KB, exactly 8 fields
	file := fmt.tprintf("%s/codex-sessions.tsv", cx_dir("rows"))
	row :: proc(path: string) -> string {
		return fmt.tprintf("10\t20\t30\tcli\t%s\t/acct\t/cwd\t%s\n", cx_id(7), path)
	}
	text := strings.concatenate({"deckhand codex sessions 1\n", row("/ok/path"), row(strings.concatenate({"/", strings.repeat("a", 20_000, context.temp_allocator)})), strings.repeat("\t", 100_000, context.temp_allocator), "\n"})
	_ = os.write_entire_file(file, transmute([]u8)text)
	when core.TEST_HOOKS do testing.expect_value(t, core.codex_disk_cache_rows(file), 1)
}

// A rollout that cannot be read now (permissions, an I/O error) is not remembered as not a
// conversation: the next pass reads it again (its size and mtime unchanged).
@(test)
codex_disk_unreadable_retried :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	home := cx_dir("unreadable")
	os.set_env("CODEX_HOME", home)
	defer os.unset_env("CODEX_HOME")
	defer cx_cache_clear()
	dir := cx_dir("unreadable-proj")
	path := cx_rollout(home, "2026/11/12", cx_id(1), dir, `"cli"`)
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	posix.chmod(cpath, {})
	defer posix.chmod(cpath, {.IRUSR, .IWUSR})
	pid := core.run_command(core.Add_Project{cwd = dir}, CX_UI).created_id
	cx_disk_show(pid)
	testing.expect_value(t, len(cx_found()), 0)
	posix.chmod(cpath, {.IRUSR, .IWUSR})
	cx_disk_show(pid)
	testing.expectf(t, cx_id(1) in cx_found(), "read again once readable: %v", cx_found())
}

// A Codex rollout under home's sessions/<day> (a "YYYY/MM/DD" path) whose session_meta says cwd and
// source (raw JSON). Its path.
@(private = "file")
cx_rollout :: proc(home, day, id, cwd, source: string) -> string {
	d := fmt.tprintf("%s/sessions/%s", home, day)
	os.make_directory_all(d)
	stamp, _ := strings.replace_all(day, "/", "-", context.temp_allocator)
	path := fmt.tprintf("%s/rollout-%s-%s.jsonl", d, stamp, id)
	_ = os.write_entire_file(path, transmute([]u8)fmt.tprintf(`{{"type":"session_meta","payload":{{"id":"%s","cwd":"%s","source":%s}}}}`+"\n"+`{{"type":"response_item"}}`+"\n", id, cwd, source))
	return path
}

// A Codex id numbered n.
@(private = "file")
cx_id :: proc(n: int) -> string {
	return fmt.tprintf("01a1d0d6-5353-7ff3-9308-%012x", n)
}

// The Codex rows listed for the selected project: id -> title.
@(private = "file")
cx_found :: proc() -> map[string]string {
	out := make(map[string]string, context.temp_allocator)
	for f in state.claude_disk do if f.listed && f.harness == .Codex do out[f.id] = f.title
	return out
}

// A Codex home (CODEX_HOME) and a project selected in a fresh state; the found-row cache forgotten.
@(private = "file")
cx_disk_setup :: proc(tag: string) -> (home, dir: string, pid: u64) {
	home = cx_dir(tag)
	os.set_env("CODEX_HOME", home)
	dir = cx_dir(fmt.tprintf("%s-proj", tag))
	pid = core.run_command(core.Add_Project{cwd = dir}, CX_UI).created_id
	return
}

@(private = "file")
cx_disk_show :: proc(pid: u64) {
	core.run_command(core.Select_Project{project_id = pid}, CX_UI)
	core.claude_disk_wait()
	core.claude_disk_wait()
}

// Every rollout is looked at, however old or many (no day or file cap): one in the oldest of 70 day
// folders, and the oldest of 450 in one day, are rows.
@(test)
codex_disk_no_caps :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	home, dir, pid := cx_disk_setup("nocaps")
	defer os.unset_env("CODEX_HOME")
	defer cx_cache_clear()
	for d in 0 ..< 70 do cx_rollout(home, fmt.tprintf("2026/%02d/%02d", 1 + d / 28, 1 + d % 28), cx_id(1000 + d), d == 0 ? dir : "/elsewhere", `"cli"`)
	for i in 0 ..< 450 do cx_rollout(home, "2026/10/01", cx_id(i), i == 0 ? dir : "/elsewhere", `"cli"`)
	cx_disk_show(pid)
	found := cx_found()
	testing.expectf(t, cx_id(1000) in found, "the oldest day's: %v", found)
	testing.expectf(t, cx_id(0) in found, "the oldest of 450: %v", found)
	testing.expect_value(t, len(found), 2)
}

// Which rollouts are rows, by session_meta's source: the CLI's ("cli") and Codex Desktop's
// ("vscode"); never `codex exec`'s, a sub-agent's (an object) or a source Deckhand does not know.
@(test)
codex_disk_source_filter :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	home, dir, pid := cx_disk_setup("source")
	defer os.unset_env("CODEX_HOME")
	defer cx_cache_clear()
	sources := []string{`"cli"`, `"vscode"`, `"exec"`, `{"subagent":"review"}`, `"mcp"`, `"CLI"`, `""`, `7`}
	for s, i in sources do cx_rollout(home, "2026/11/12", cx_id(i), dir, s)
	cx_disk_show(pid)
	found := cx_found()
	testing.expect(t, cx_id(0) in found && cx_id(1) in found, "cli and vscode listed")
	testing.expectf(t, len(found) == 2, "only cli and vscode: %v", found)
}

// The saved meta cache (data dir, codex-sessions.tsv, 0600, versioned): a relaunch reads no rollout
// it has read before, only a new or changed one; a vanished file's entry goes from the file too;
// a corrupt or foreign file is ignored, never a crash.
@(test)
codex_disk_cache_saved :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	home, dir, pid := cx_disk_setup("saved")
	defer os.unset_env("CODEX_HOME")
	defer cx_cache_clear()
	data := cx_dir("saved-data")
	core.codex_disk_cache_at(data)
	a := cx_rollout(home, "2026/11/10", cx_id(1), dir, `"cli"`)
	b := cx_rollout(home, "2026/11/11", cx_id(2), dir, `"vscode"`)
	c := cx_rollout(home, "2026/11/12", cx_id(3), dir, `"exec"`)
	cx_disk_show(pid)
	testing.expect_value(t, len(cx_found()), 2)
	file := fmt.tprintf("%s/codex-sessions.tsv", data)
	st: posix.stat_t
	testing.expect(t, posix.stat(strings.clone_to_cstring(file, context.temp_allocator), &st) == .OK && st.st_mode & {.IRGRP, .IWGRP, .IXGRP, .IROTH, .IWOTH, .IXOTH} == {}, "saved, 0600")
	text, _ := os.read_entire_file(file, context.temp_allocator)
	testing.expectf(t, strings.has_prefix(string(text), "deckhand codex sessions 1\n") && strings.count(string(text), "\n") == 4, "%q", string(text))

	// a relaunch: nothing read again; then only what changed or is new
	cx_cache_clear()
	core.codex_disk_gap = 0
	core.codex_disk_cache_at(data)
	before := core.claude_disk_bytes_read
	cx_disk_show(pid)
	testing.expect_value(t, core.claude_disk_bytes_read, before)
	testing.expect_value(t, len(cx_found()), 2)
	os.remove(c)
	_ = os.write_entire_file(b, transmute([]u8)fmt.tprintf(`{{"type":"session_meta","payload":{{"id":"%s","cwd":"%s","source":"exec"}}}}`+"\n", cx_id(2), dir))
	cx_rollout(home, "2026/11/13", cx_id(4), dir, `"cli"`)
	before = core.claude_disk_bytes_read
	cx_disk_show(pid)
	found := cx_found()
	testing.expectf(t, len(found) == 2 && cx_id(1) in found && cx_id(4) in found, "%v", found)
	testing.expect(t, core.claude_disk_bytes_read > before && core.claude_disk_bytes_read - before < 1000, "only the changed and the new one read")
	text, _ = os.read_entire_file(file, context.temp_allocator)
	testing.expect(t, !strings.contains(string(text), c) && strings.contains(string(text), a), "the vanished one's entry is gone")

	// corrupt, foreign or truncated: ignored (each file read again), never a crash
	for junk in ([]string{"garbage\x00\xff\n\t\t\t", "deckhand codex sessions 1\n1\t2\n\t\t\t\t\t\t\t\nx\ty\tz\tcli\tid\t/a\t/b\t/c\n", "deckhand codex sessions 99\n", ""}) {
		_ = os.write_entire_file(file, transmute([]u8)junk)
		cx_cache_clear()
		core.codex_disk_gap = 0
		core.codex_disk_cache_at(data)
		cx_disk_show(pid)
		testing.expectf(t, len(cx_found()) == 2, "after %q: %v", junk, cx_found())
	}
}

// Titles: <home>/session_index.jsonl names a listed row (its last line for the id wins), sanitised
// as other titles are; a line too long is skipped; read again when it changes; never written.
@(test)
codex_disk_titles :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	home, dir, pid := cx_disk_setup("titles")
	defer os.unset_env("CODEX_HOME")
	defer cx_cache_clear()
	for i in 1 ..= 4 do cx_rollout(home, "2026/11/12", cx_id(i), dir, `"cli"`)
	index := fmt.tprintf("%s/session_index.jsonl", home)
	line :: proc(id, name: string) -> string {
		return fmt.tprintf(`{{"id":"%s","thread_name":"%s","updated_at":"2026-11-12T10:00:00.000Z"}}`+"\n", id, name)
	}
	text := strings.concatenate({line(cx_id(1), "First name"), line(cx_id(1), "Renamed"), line(cx_id(2), `Two\u0007\nlines‮ here`), line(cx_id(3), strings.repeat("x", 40_000)), "not json\n", line(cx_id(9), "not listed")})
	_ = os.write_entire_file(index, transmute([]u8)text)
	cx_disk_show(pid)
	found := cx_found()
	testing.expect_value(t, found[cx_id(1)], "Renamed")
	testing.expect_value(t, found[cx_id(2)], "Two  lines here")
	testing.expect_value(t, found[cx_id(3)], "")
	testing.expect_value(t, found[cx_id(4)], "")
	testing.expect(t, !(cx_id(9) in found), "an index line names no row of its own")
	text2 := strings.concatenate({text, line(cx_id(4), "Four")})
	_ = os.write_entire_file(index, transmute([]u8)text2)
	// bump mtime forward so codex_disk sees a new second without sleeping
	t2 := posix.time_t(time.now()._nsec / 1e9 + 2)
	tv := [2]posix.timeval{{tv_sec = t2}, {tv_sec = t2}}
	posix.utimes(strings.clone_to_cstring(index, context.temp_allocator), &tv)
	cx_disk_show(pid)
	testing.expect_value(t, cx_found()[cx_id(4)], "Four")
	got, _ := os.read_entire_file(index, context.temp_allocator)
	testing.expect(t, string(got) == text2, "never written")
	// resumed: the history keeps the row's title, as a Claude row's
	r := core.run_command(core.Open_Session_Cmd{project_id = pid, pi_session_id = cx_id(1)}, CX_UI)
	testing.expect(t, r.ok, r.error)
	rec, _ := core.claude_record(cx_id(1))
	testing.expect(t, rec != nil && rec.title == "Renamed", rec != nil ? rec.title : "no record")
}

// ---- Codex accounts (claude_accounts.odin with harness .Codex; docs/CODEX.md §6a) ----

// A fresh HOME with a login profile that sets CODEX_HOME elsewhere, a project, and a Codex home
// added as the account "Work"; codex's argv and environment go to files at each start.
@(private = "file")
Cx_Acct :: struct {
	home, work, pid_dir, envf, argf, old_home: string,
	pid:                                       u64,
}

@(private = "file")
cx_acct_setup :: proc(t: ^testing.T, a: ^Cx_Acct) {
	a.old_home = strings.clone(os.get_env("HOME", context.temp_allocator))
	a.home = cx_dir("acct-home")
	os.set_env("HOME", a.home)
	os.unset_env("CODEX_HOME")
	core.login_env.children = nil
	// the login profile moving CODEX_HOME must not move a tab of an account
	_ = os.write_entire_file(fmt.tprintf("%s/.profile", a.home), transmute([]u8)string("CODEX_HOME=/wrong; export CODEX_HOME\n"))
	a.work = fmt.aprintf("%s/.codex-work", a.home)
	os.make_directory_all(a.work)
	out := cx_dir("acct-out")
	a.envf = fmt.aprintf("%s/env", out)
	a.argf = fmt.aprintf("%s/argv", out)
	os.set_env("DECKHAND_CODEX_CMD", fmt.tprintf(`printf '%%s\n' "$@" > '%s.tmp'; mv '%s.tmp' '%s'; env > '%s.tmp'; mv '%s.tmp' '%s'; exec sleep 30`, a.argf, a.argf, a.argf, a.envf, a.envf, a.envf))
	r := core.run_command(core.Add_Claude_Account{dir = a.work, harness = .Codex}, CX_UI)
	testing.expect(t, r.ok, r.error)
	core.codex_login_set(.Signed_In, a.work) // never asks (a stand-in would only sleep)
	a.pid_dir = cx_dir("acct-proj")
	a.pid = core.run_command(core.Add_Project{cwd = a.pid_dir}, CX_UI).created_id
}

@(private = "file")
cx_acct_done :: proc(a: ^Cx_Acct) {
	clear(&state.settings.codex_accounts)
	os.set_env("HOME", a.old_home)
	os.unset_env("CODEX_HOME")
}

// The first non-empty read of path: a stand-in writes the file whole, to path.tmp and then renamed
// (mv), or this can return it half written ("resume\n<id>\n" without the rest of the argv).
@(private = "file")
cx_wait_file :: proc(path: string) -> string {
	for _ in 0 ..< 2000 {
		if data, err := os.read_entire_file(path, context.temp_allocator); err == nil && len(data) > 0 do return string(data)
		time.sleep(5 * time.Millisecond)
	}
	return ""
}

// A tab of an added account gets CODEX_HOME=<its home>, set again after the login profile (which
// sets another here); the default sets nothing (the profile's stays); the record keeps the account
// and its resume runs there; agents and a hub name only a configured account.
@(test)
codex_accounts_start_env :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	a: Cx_Acct
	cx_acct_setup(t, &a)
	defer cx_acct_done(&a)
	testing.expect_value(t, len(core.claude_accounts(harness = .Codex)), 2)
	snap := core.state_json()
	testing.expectf(t, strings.contains(snap, fmt.tprintf(`"codex_accounts":[{{"label":"Codex","dir":"%s/.codex"`, a.home)), "the snapshot lists them: %s", snap[max(0, strings.index(snap, "codex_accounts")):][:200])
	r := core.run_command(core.New_Claude_Session{project_id = a.pid, harness = .Codex, account = "Work"}, CX_UI)
	testing.expect(t, r.ok, r.error)
	e := cx_wait_file(a.envf)
	testing.expect(t, strings.contains(e, fmt.tprintf("\nCODEX_HOME=%s\n", a.work)), e)
	testing.expect(t, !strings.contains(e, "DECKHAND_CODEX_ACCOUNT"), "the marker is gone before codex runs")
	s := core.find_session(r.created_id)
	testing.expect_value(t, s.tabs[0].kind.(core.Claude_Tab).account, a.work)
	sid := "01a1d0d6-5353-7ff3-9308-ff91070ad5a1"
	testing.expect(t, core.run_command(core.Claude_Session_Report{tab_id = s.tabs[0].id, session_id = sid}, CX_SCRIPT).ok)
	rec, _ := core.claude_record(sid)
	testing.expect(t, rec != nil && rec.account == a.work, "the record keeps its account")
	// the default account: nothing set (CODEX_HOME as the login profile leaves it)
	os.remove(a.envf)
	r2 := core.run_command(core.New_Claude_Session{project_id = a.pid, harness = .Codex, account = "Codex"}, CX_UI)
	testing.expect(t, r2.ok, r2.error)
	e = cx_wait_file(a.envf)
	testing.expect(t, strings.contains(e, "\nCODEX_HOME=/wrong\n") && !strings.contains(e, a.work), e)
	// agents and a hub: a configured account only, never a folder of their own
	other := cx_dir("acct-other")
	testing.expect(t, !core.run_command(core.New_Claude_Session{project_id = a.pid, harness = .Codex, account = other}, CX_CONTROL).ok, "an agent's folder")
	hr := core.run_command(core.New_Claude_Session{project_id = a.pid, harness = .Codex, account = other}, core.Caller{kind = .UI, hub = true})
	testing.expect(t, !hr.ok && strings.contains(hr.error, "no such Codex account"), hr.error)
	testing.expect(t, !core.run_command(core.New_Claude_Tab{session = r2.created_id, harness = .Codex, account = "nope"}, CX_CONTROL).ok)
	// a resume of the record (its session closed) runs under its account
	core.run_command(core.Close_Session{session = r.created_id}, core.Caller{kind = .Internal})
	os.remove(a.envf)
	rr := core.run_command(core.Claude_Resume{claude_session_id = sid}, CX_UI)
	testing.expect(t, rr.ok, rr.error)
	e = cx_wait_file(a.envf)
	testing.expect(t, strings.contains(e, fmt.tprintf("\nCODEX_HOME=%s\n", a.work)), e)
	// removed: its record no longer starts anywhere else
	if rs, _, _ := core.find_tab(rr.created_id); rs != nil do core.run_command(core.Close_Session{session = rs.id}, core.Caller{kind = .Internal})
	testing.expect(t, core.run_command(core.Remove_Claude_Account{account = "Work", harness = .Codex}, CX_UI).ok)
	gr := core.run_command(core.Claude_Resume{claude_session_id = sid}, CX_UI)
	testing.expect(t, !gr.ok && strings.contains(gr.error, "Codex accounts"), gr.error)
}

// Every Codex home is guarded like ~/.codex: its sign-in (also by a hard link), sessions and state;
// a removed one while it holds Codex's files; never HOME or a folder inside another home.
@(test)
codex_accounts_guard :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	a: Cx_Acct
	cx_acct_setup(t, &a)
	defer cx_acct_done(&a)
	os.make_directory_all(fmt.tprintf("%s/sessions/2026/11/12", a.work))
	_ = os.write_entire_file(fmt.tprintf("%s/auth.json", a.work), transmute([]u8)string("{}"))
	for p in ([]string{"/auth.json", "/sessions/2026/11/12/rollout-x.jsonl", "/history.jsonl"}) {
		testing.expectf(t, core.settings_credential(strings.concatenate({a.work, p}, context.temp_allocator)), "%s refused", p)
	}
	testing.expect(t, !core.settings_credential(fmt.tprintf("%s/config.toml", a.work)), "its config is the user's")
	link := fmt.tprintf("%s/innocent.json", a.home)
	posix.link(strings.clone_to_cstring(fmt.tprintf("%s/auth.json", a.work), context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator))
	testing.expect(t, core.settings_credential(link, core.credential_ids()), "a hard link to its auth.json")
	// homes that cannot be accounts
	for d in ([]string{a.home, "/", fmt.tprintf("%s/sub", a.work), fmt.tprintf("%s/.codex", a.home)}) {
		os.make_directory_all(d)
		testing.expectf(t, !core.run_command(core.Add_Claude_Account{dir = d, harness = .Codex}, CX_UI).ok, "%s refused", d)
	}
	testing.expect(t, !core.run_command(core.Add_Project{cwd = fmt.tprintf("%s/sub", a.work)}, CX_UI).ok, "no project inside a Codex home")
	// one harness's folder is never the other's account: a Claude config folder as a Codex home,
	// a Codex home as a Claude account
	cw := fmt.tprintf("%s/.claude-work", a.home)
	os.make_directory_all(cw)
	testing.expect(t, core.run_command(core.Add_Claude_Account{dir = cw, harness = .Claude}, CX_UI).ok, "a Claude account")
	testing.expect(t, !core.run_command(core.Add_Claude_Account{dir = cw, harness = .Codex}, CX_UI).ok, "a Claude config folder is no Codex home")
	testing.expect(t, !core.run_command(core.Add_Claude_Account{dir = a.work, harness = .Claude}, CX_UI).ok, "a Codex home is no Claude account")
	clear(&state.settings.claude_accounts)
	// a home inside another home's config folder (skills/) is still guarded once that other is the
	// default: any home that says "Codex's state" wins
	outer := fmt.tprintf("%s/outer", a.home)
	inner := fmt.tprintf("%s/skills/b", outer)
	os.make_directory_all(fmt.tprintf("%s/sessions", inner))
	testing.expect(t, core.run_command(core.Add_Claude_Account{dir = inner, harness = .Codex}, CX_UI).ok)
	os.set_env("CODEX_HOME", outer)
	testing.expect(t, core.settings_credential(fmt.tprintf("%s/sessions/x.jsonl", inner)), "the inner home's sessions")
	testing.expect(t, !core.settings_credential(fmt.tprintf("%s/skills/notes.md", outer)), "the outer home's skills are the user's")
	os.unset_env("CODEX_HOME")
	testing.expect(t, core.run_command(core.Remove_Claude_Account{account = inner, harness = .Codex}, CX_UI).ok)
	// removed while it holds auth.json: still guarded; one that holds nothing of Codex's is free
	testing.expect(t, core.run_command(core.Remove_Claude_Account{account = a.work, harness = .Codex}, CX_UI).ok)
	testing.expect(t, core.settings_credential(fmt.tprintf("%s/auth.json", a.work)), "removed, still guarded")
	empty := fmt.tprintf("%s/.codex-empty", a.home)
	os.make_directory_all(empty)
	testing.expect(t, core.run_command(core.Add_Claude_Account{dir = empty, harness = .Codex}, CX_UI).ok)
	testing.expect(t, core.settings_credential(fmt.tprintf("%s/notes.md", empty)), "an account's home")
	testing.expect(t, core.run_command(core.Remove_Claude_Account{account = empty, harness = .Codex}, CX_UI).ok)
	testing.expect(t, !core.settings_credential(fmt.tprintf("%s/notes.md", empty)), "given back")
}

// A conversation found in an account's sessions/ is a row; its click resumes it under that account.
@(test)
codex_accounts_found_session :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	a: Cx_Acct
	cx_acct_setup(t, &a)
	defer cx_acct_done(&a)
	id := "01a1d0d6-5353-7ff3-9308-ff91070ad5b1"
	day := fmt.tprintf("%s/sessions/2026/11/12", a.work)
	os.make_directory_all(day)
	_ = os.write_entire_file(fmt.tprintf("%s/rollout-2026-11-12T10-00-00-%s.jsonl", day, id), transmute([]u8)fmt.tprintf(`{{"type":"session_meta","payload":{{"id":"%s","cwd":"%s","source":"cli"}}}}`+"\n", id, a.pid_dir))
	core.run_command(core.Select_Project{project_id = a.pid}, CX_UI)
	core.claude_disk_wait()
	found := false
	for f in state.claude_disk do if f.listed && f.id == id {
		found = true
		testing.expect_value(t, f.account, a.work)
	}
	testing.expect(t, found, "listed")
	r := core.run_command(core.Open_Session_Cmd{project_id = a.pid, pi_session_id = id}, CX_UI)
	testing.expect(t, r.ok, r.error)
	e := cx_wait_file(a.envf)
	testing.expect(t, strings.contains(e, fmt.tprintf("\nCODEX_HOME=%s\n", a.work)), e)
	testing.expect(t, strings.has_prefix(cx_wait_file(a.argf), fmt.tprintf("resume\n%s\n", id)))
}

// The found Codex rows' cache forgotten (a test hook: a release build's tests have none).
@(private = "file")
cx_cache_clear :: proc() {
	when core.TEST_HOOKS do core.codex_disk_cache_clear()
}

// Audit: codex not found (a Codex tab's command exits 127) and Refresh shell environment drop
// Codex's cached answer, not Claude Code's.
@(test)
codex_recheck_on_127_and_refresh :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	_, _, tab := cx_codex_session(t, "recheck")
	testing.expect(t, tab != 0)
	core.harness_found[.Claude] = .Yes
	core.harness_found[.Codex] = .Yes
	core.run_command(core.Tab_Exited{tab_id = tab, exit = {known = true, code = 127}}, {kind = .Internal})
	testing.expect_value(t, core.harness_found[.Codex], core.Claude_Found.Unknown)
	testing.expect_value(t, core.harness_found[.Claude], core.Claude_Found.Yes) // a Codex tab says nothing about claude
	core.harness_found[.Codex] = .No
	core.run_command(core.Refresh_Shell_Env_Done{ok = false}, {kind = .Internal})
	testing.expect_value(t, core.harness_found[.Codex], core.Claude_Found.Unknown)
}

// Reopen closed tab (⇧⌘T; closed_tabs.odin) brings a closed Codex tab back as a Codex tab
// resuming its conversation, never as Claude Code (its harness is kept with the entry).
@(test)
codex_reopen_closed_tab :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	closed_tabs_clear()
	defer closed_tabs_clear()
	state.settings.confirm_close[.Claude] = .Never
	dir := cx_dir("reopen")
	defer os.remove_all(dir)
	pid := core.run_command(core.Add_Project{cwd = dir}, CX_UI).created_id
	r := core.run_command(core.New_Claude_Session{project_id = pid, harness = .Codex}, CX_UI)
	testing.expect(t, r.ok, r.error)
	sess := r.created_id
	r = core.run_command(core.New_Claude_Tab{session = sess, harness = .Codex}, CX_UI)
	testing.expect(t, r.ok, r.error)
	tab := r.created_id
	sid := "01a1d0d6-5353-7ff3-9308-ff91070ad5ab"
	core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = sid}, CX_SCRIPT)
	close_tab_click(tab)
	core.inbox_drain()
	closed_tabs_settle()
	_, gone, _ := core.find_tab(tab)
	testing.expect(t, gone == nil, "closed")
	testing.expect_value(t, len(closed_tabs), 1)
	state.current_session = sess
	action_run("reopen_closed_tab")
	core.inbox_drain()
	if tid := core.claude_tab_of_session(sid); tid != 0 {
		_, tb, _ := core.find_tab(tid)
		testing.expect(t, tb != nil && core.tab_harness(tb^) == .Codex, "reopened in Codex")
	} else do testing.fail(t)
}

// Codex Desktop's Chat mode runs each conversation in a folder it makes under
// ~/Documents/Codex/<date>/<slug>: such a conversation is a chat (listed in Chats with its title,
// never a found project), resumed in its own folder (Codex needs it), from its found row and from
// the history; a project the user added there stays a project; ~/Documents/Codex itself is not a chat.
@(test)
codex_app_chats_in_chats :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	home := cx_dir("appchats")
	os.set_env("CODEX_HOME", home)
	defer os.unset_env("CODEX_HOME")
	defer cx_cache_clear()
	os.set_env("PI_CODING_AGENT_DIR", cx_dir("appchats-nopi"))
	defer os.unset_env("PI_CODING_AGENT_DIR")
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	defer os.set_env("HOME", old_home)
	fake_home := cx_dir("appchats-home")
	os.set_env("HOME", fake_home)
	old_root := core.home_root
	defer core.home_root = old_root
	core.home_root = cx_dir("appchats-data")
	root := fmt.tprintf("%s/Documents/Codex", fake_home)
	chat := fmt.tprintf("%s/2026-11-16/we-had-a-chat-a-while", root)
	mine := fmt.tprintf("%s/2026-11-15/kept-as-a-project", root)
	for d in ([]string{chat, mine}) do os.make_directory_all(d)
	cx_rollout(home, "2026/11/16", cx_id(1), chat, `"vscode"`)
	cx_rollout(home, "2026/11/15", cx_id(2), mine, `"vscode"`)
	cx_rollout(home, "2026/11/14", cx_id(3), root, `"vscode"`)
	// a chat folder that is a link to the user's project: its text is no project's, so Chats lists it
	// (the project's own scan matches by text too: never hidden from both, never listed twice)
	link := fmt.tprintf("%s/2026-11-13/a-link", root)
	os.make_directory_all(fmt.tprintf("%s/2026-11-13", root))
	posix.symlink(strings.clone_to_cstring(mine, context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator))
	cx_rollout(home, "2026/11/13", cx_id(4), link, `"vscode"`)
	_ = os.write_entire_file(fmt.tprintf("%s/session_index.jsonl", home), transmute([]u8)fmt.tprintf(`{{"id":"%s","thread_name":"We had a chat","updated_at":"2026-11-16T10:00:00.000Z"}}`+"\n", cx_id(1)))
	core.rescan_now()
	pid := core.run_command(core.Add_Project{cwd = mine}, CX_UI).created_id
	cx_rescan()
	cx_disk_show(pid)
	testing.expect(t, core.project_by_cwd(chat) == nil, "a Codex Desktop chat's folder is no project")
	testing.expect(t, core.project_by_cwd(mine) != nil, "the user's project stays")
	testing.expect(t, core.project_by_cwd(root) != nil, "~/Documents/Codex itself is a folder like any other")
	testing.expectf(t, cx_id(2) in cx_found(), "the user's project lists its own: %v", cx_found())
	chats := core.chats_project()
	testing.expect(t, chats != nil)
	if chats == nil do return
	in_chats := make(map[string]string, context.temp_allocator)
	for f in state.claude_disk_chats do if f.listed && f.harness == .Codex do in_chats[f.id] = f.title
	testing.expectf(t, in_chats[cx_id(1)] == "We had a chat", "in Chats with its title: %v", in_chats)
	testing.expect(t, !(cx_id(2) in in_chats) && !(cx_id(3) in in_chats), "only chats' folders")
	testing.expectf(t, cx_id(4) in in_chats, "a link to a project is listed by its own text: %v", in_chats)
	testing.expect(t, !(cx_id(4) in cx_found()), "and not under the project")
	js := core.state_json()
	testing.expect(t, strings.contains(js, fmt.tprintf(`"id":"%s","project":"%s"`, cx_id(1), chats.cwd)), "the browser's Chats too")
	// its click: `codex resume` in the chat's own folder, not the chats folder
	argf := fmt.tprintf("%s/argv", cx_dir("appchats-out"))
	os.set_env("DECKHAND_CODEX_CMD", fmt.tprintf(`printf '%%s\n' "$@" > '%s.tmp'; mv '%s.tmp' '%s'; exec sleep 30`, argf, argf, argf))
	r := core.run_command(core.Open_Session_Cmd{project_id = chats.id, pi_session_id = cx_id(1)}, CX_UI)
	testing.expect(t, r.ok, r.error)
	want := fmt.tprintf("resume\n%s\n--no-daemon\n-C\n%s\n", cx_id(1), chat)
	got := cx_wait_file(argf)
	testing.expectf(t, strings.has_prefix(got, want), "%q", got)
	rec, _ := core.claude_record(cx_id(1))
	testing.expect(t, rec != nil && rec.project == chats.cwd && rec.cwd == chat, "the history: a chat that ran in its folder")
	// closed and resumed from the history: its folder again
	core.run_command(core.Close_Session{session = r.created_id}, core.Caller{kind = .Internal})
	os.remove(argf)
	rr := core.run_command(core.Claude_Resume{claude_session_id = cx_id(1)}, CX_UI)
	testing.expect(t, rr.ok, rr.error)
	got = cx_wait_file(argf)
	testing.expectf(t, strings.has_prefix(got, want), "%q", got)
	// its folder gone: a Restart and a resume from the history refuse, never the chats folder
	core.run_command(core.Tab_Exited{tab_id = rr.created_id, exit = {known = true, code = 1}}, {kind = .Internal})
	os.remove(argf)
	testing.expect(t, os.remove(chat) == nil, "an empty folder")
	testing.expect_value(t, core.run_command(core.Claude_Restart{tab_id = rr.created_id}, CX_UI).error, "the chat's folder is gone")
	if rs, _, _ := core.find_tab(rr.created_id); rs != nil do core.run_command(core.Close_Session{session = rs.id}, core.Caller{kind = .Internal})
	testing.expect_value(t, core.run_command(core.Claude_Resume{claude_session_id = cx_id(1)}, CX_UI).error, "the chat's folder is gone")
	// a relaunch: its saved tab, shown, starts nothing (the chats folder there: it would run there)
	os.make_directory_all(chats.cwd)
	rs :=core.run_command(core.Restore_Session{project_id = chats.id, pi_session_id = cx_id(1), agent = .Claude, tabs = {{kind = .Claude, claude_id = cx_id(1), harness = .Codex, cwd = chat}}}, core.Caller{kind = .Internal})
	testing.expect(t, rs.ok, rs.error)
	core.run_command(core.Focus_Session{session = rs.created_id}, CX_UI)
	if s := core.find_session(rs.created_id); s != nil && len(s.tabs) > 0 {
		testing.expect(t, s.tabs[0].status == .Exited, "not started")
	} else do testing.fail(t)
	time.sleep(200 * time.Millisecond)
	testing.expect(t, !os.exists(argf), "nothing started")
	core.run_command(core.Close_Session{session = rs.created_id}, core.Caller{kind = .Internal})
}

// A Codex Desktop chat 0.7.0 resumed from its folder's project (its history entry filed under that
// folder): once the scan drops that project, the entry is Chats' (listed there, in the browser's
// too) and resumes in its own folder; one filed under a project the user added stays there.
@(test)
codex_app_chat_history_refiled :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	home := cx_dir("refile")
	os.set_env("CODEX_HOME", home)
	defer os.unset_env("CODEX_HOME")
	defer cx_cache_clear()
	os.set_env("PI_CODING_AGENT_DIR", cx_dir("refile-nopi"))
	defer os.unset_env("PI_CODING_AGENT_DIR")
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	defer os.set_env("HOME", old_home)
	fake_home := cx_dir("refile-home")
	os.set_env("HOME", fake_home)
	old_root := core.home_root
	defer core.home_root = old_root
	core.home_root = cx_dir("refile-data")
	chat := fmt.tprintf("%s/Documents/Codex/2026-11-16/an-old-chat", fake_home)
	open := fmt.tprintf("%s/Documents/Codex/2026-11-16/open-in-a-tab", fake_home)
	mine := fmt.tprintf("%s/Documents/Codex/2026-11-15/kept-as-a-project", fake_home)
	for d in ([]string{chat, open, mine}) do os.make_directory_all(d)
	cx_rollout(home, "2026/11/16", cx_id(1), chat, `"vscode"`)
	cx_rollout(home, "2026/11/15", cx_id(2), mine, `"vscode"`)
	cx_rollout(home, "2026/11/14", cx_id(3), open, `"vscode"`)
	// a relaunch: the projects (the user's, and 0.7.0's found one for `open`), then the history
	core.run_command(core.Add_Project{cwd = mine}, CX_UI)
	core.rescan_now()
	append(&state.projects, core.Project{id = core.new_id(), cwd = strings.clone(open), label = strings.clone("open-in-a-tab"), claude = true})
	core.run_command(core.Claude_Restore_History{records = {
		{id = cx_id(1), cwd = chat, project = chat, title = "an old chat", used = 1, harness = .Codex},
		{id = cx_id(2), cwd = mine, project = mine, title = "mine", used = 1, harness = .Codex},
		{id = cx_id(3), cwd = open, project = open, title = "open in a tab", used = 1, harness = .Codex},
	}}, core.Caller{kind = .Internal})
	// that chat open in its project
	argf := fmt.tprintf("%s/argv", cx_dir("refile-out"))
	os.set_env("DECKHAND_CODEX_CMD", fmt.tprintf(`printf '%%s\n' "$@" > '%s.tmp'; mv '%s.tmp' '%s'; exec sleep 30`, argf, argf, argf))
	ro := core.run_command(core.Claude_Resume{claude_session_id = cx_id(3)}, CX_UI)
	testing.expect(t, ro.ok, ro.error)
	got := cx_wait_file(argf)
	testing.expectf(t, strings.contains(got, fmt.tprintf("-C\n%s\n", open)), "%q", got)
	os.remove(argf)
	cx_rescan()
	core.claude_disk_wait()
	chats := core.chats_project()
	testing.expect(t, chats != nil)
	if chats == nil do return
	in_chats :: proc(id: string) -> bool {
		for s in core.sessions_with_new(.Chats, state.chats[:]) do if s.id == id do return true
		return false
	}
	// no tab: Chats' now
	testing.expect(t, core.project_by_cwd(chat) == nil, "no project for the chat's folder")
	testing.expect(t, in_chats(cx_id(1)), "the old chat is in Chats")
	js := core.state_json()
	testing.expect(t, strings.contains(js, fmt.tprintf(`"id":"%s","cwd":"%s","project":"%s"`, cx_id(1), chat, chats.cwd)), "the browser's Chats too")
	if rec, _ := core.claude_record(cx_id(2)); rec != nil do testing.expect_value(t, rec.project, mine)
	// an open tab keeps its project, and the entry stays there while it is
	testing.expect(t, core.project_by_cwd(open) != nil, "a project with an open session stays")
	if rec, _ := core.claude_record(cx_id(3)); rec != nil do testing.expect_value(t, rec.project, open)
	testing.expect(t, !in_chats(cx_id(3)), "listed once: under its project")
	// closed: the next Rescan drops the project and the entry is Chats'
	if rs, _, _ := core.find_tab(ro.created_id); rs != nil do core.run_command(core.Close_Session{session = rs.id}, core.Caller{kind = .Internal})
	cx_rescan()
	core.claude_disk_wait()
	testing.expect(t, core.project_by_cwd(open) == nil, "dropped once closed")
	testing.expect(t, in_chats(cx_id(3)), "then in Chats")
	r := core.run_command(core.Claude_Resume{claude_session_id = cx_id(1)}, CX_UI)
	testing.expect(t, r.ok, r.error)
	got = cx_wait_file(argf)
	testing.expectf(t, strings.has_prefix(got, fmt.tprintf("resume\n%s\n--no-daemon\n-C\n%s\n", cx_id(1), chat)), "%q", got)
	if rs, _, _ := core.find_tab(r.created_id); rs != nil do core.run_command(core.Close_Session{session = rs.id}, core.Caller{kind = .Internal})
	os.remove(argf)
	r3 := core.run_command(core.Claude_Resume{claude_session_id = cx_id(3)}, CX_UI)
	testing.expect(t, r3.ok, r3.error)
	got = cx_wait_file(argf)
	testing.expectf(t, strings.has_prefix(got, fmt.tprintf("resume\n%s\n--no-daemon\n-C\n%s\n", cx_id(3), open)), "%q", got)
	if rs, _, _ := core.find_tab(r3.created_id); rs != nil do core.run_command(core.Close_Session{session = rs.id}, core.Caller{kind = .Internal})
}

// ---- hot reload (claude_reload.odin, docs/CODEX.md "Hot reload") ----

// A temp Codex home (CODEX_HOME) with config, instructions, hooks, prompts, skills and Codex's
// state (sign-in, sessions): never the user's ~/.codex.
@(private = "file")
cx_reload_home :: proc(tag: string) -> string {
	home := cx_dir(tag)
	for d in ([]string{"prompts", "rules", "skills/s1", "sessions/2026/11/17", "hooks"}) do os.make_directory_all(fmt.tprintf("%s/%s", home, d))
	for f in ([]string{"config.toml", "AGENTS.md", "hooks.json", "auth.json", "session_index.jsonl", "history.jsonl", "skills/s1/SKILL.md", "prompts/p.md"}) {
		_ = os.write_entire_file(fmt.tprintf("%s/%s", home, f), transmute([]u8)string("x\n"))
	}
	os.set_env("CODEX_HOME", home)
	core.claude_reload_watch_reset()
	core.dead_tab_reset()
	return home
}

@(private = "file")
cx_reload_done :: proc() {
	core.claude_reload_watch_reset()
	core.dead_tab_reset()
	os.unset_env("CODEX_HOME")
}

// Which Codex files a running Codex reads only at start (a Restart bar), which it applies itself
// (skills: no bar), and that its sign-in and state are never looked at.
@(test)
codex_reload_classify :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	home := cx_reload_home("rclass")
	defer cx_reload_done()
	proj := cx_dir("rclass-proj")
	C :: core.Claude_File_Class
	Case :: struct {
		p:    string,
		want: C,
	}
	cases := []Case {
		{fmt.tprintf("%s/config.toml", home), .Restart},
		{fmt.tprintf("%s/AGENTS.md", home), .Restart},
		{fmt.tprintf("%s/AGENTS.override.md", home), .Restart},
		{fmt.tprintf("%s/hooks.json", home), .Restart},
		{fmt.tprintf("%s/prompts/p.md", home), .Restart},
		{fmt.tprintf("%s/rules/default.rules", home), .Restart},
		{fmt.tprintf("%s/AGENTS.md", proj), .Restart},
		{fmt.tprintf("%s/AGENTS.override.md", proj), .Restart},
		{fmt.tprintf("%s/skills/s1/SKILL.md", home), .Live},
		{fmt.tprintf("%s/hooks/run.sh", home), .Ignored},
		{fmt.tprintf("%s/auth.json", home), .Ignored},
		{fmt.tprintf("%s/session_index.jsonl", home), .Ignored},
		{fmt.tprintf("%s/history.jsonl", home), .Ignored},
		{fmt.tprintf("%s/sessions/2026/11/17/rollout-x.jsonl", home), .Ignored},
		{fmt.tprintf("%s/config.toml", proj), .Ignored},
		{"AGENTS.md", .Ignored},
	}
	for c in cases do testing.expectf(t, core.codex_file_class(c.p) == c.want, "%s: %v, want %v", c.p, core.codex_file_class(c.p), c.want)
	// Claude's classes never take Codex's files
	testing.expect_value(t, core.claude_file_class(fmt.tprintf("%s/config.toml", home)), C.Ignored)
}

// A changed Codex file a running Codex reads only at start: the Codex bar (native and a browser's
// strip), Restart resumes the conversation (`codex resume <id>`), after the user confirms; Claude's
// bar and watcher never take a Codex tab, nor the reverse.
@(test)
codex_reload_bar_and_restart :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	home := cx_reload_home("rflow")
	defer cx_reload_done()
	argd := cx_dir("rflow-argv")
	argf := fmt.tprintf("%s/argv", argd)
	os.set_env("DECKHAND_CODEX_CMD", fmt.tprintf(`printf '%%s\n' "$@" > '%s.tmp'; mv '%s.tmp' '%s'; exec cat`, argf, argf, argf))
	dir, _, tab := cx_codex_session(t, "rflow")
	testing.expect(t, tab != 0)
	sid := "01a1d0d6-5353-7ff3-9308-ff91070ad531"
	testing.expect(t, core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = sid, source = "startup"}, CX_SCRIPT).ok)
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "idle"}, CX_SCRIPT)
	core.claude_reload_tick()
	core.claude_reload_poll_now(.Codex)
	testing.expect_value(t, len(state.reload.codex.changed), 0)
	// what is watched: the home's config, instructions, hooks, prompts and rules; the project's
	// AGENTS.md; never Codex's sign-in, state or skills
	src := core.claude_reload_sources_for_test(.Codex)
	for f in ([]string{"config.toml", "AGENTS.md", "AGENTS.override.md", "hooks.json"}) do testing.expectf(t, fmt.tprintf("%s/%s", home, f) in src, "watched: %s", f)
	testing.expect(t, fmt.tprintf("%s/prompts/", home) in src, "watched: prompts/")
	testing.expectf(t, src[fmt.tprintf("%s/AGENTS.md", dir)] == dir, "the project's AGENTS.md, for its tabs")
	for k, _ in src {
		for never in ([]string{"auth.json", "sessions", "session_index", "history", "skills", "/hooks/", "/rules"}) do testing.expectf(t, !strings.contains(k, never), "never watched: %s", k)
	}
	testing.expect_value(t, len(core.claude_reload_sources_for_test()), 0) // Claude's watcher: no Claude tab
	// a skill (Codex watches those itself): no bar; config.toml: the bar
	_ = os.write_entire_file(fmt.tprintf("%s/skills/s1/SKILL.md", home), transmute([]u8)string("changed\n"))
	core.claude_reload_poll_now(.Codex)
	testing.expect_value(t, len(state.reload.codex.changed), 0)
	_ = os.write_entire_file(fmt.tprintf("%s/config.toml", home), transmute([]u8)string("model = \"o3\"\n"))
	core.claude_reload_poll_now(.Codex)
	testing.expect_value(t, len(state.reload.codex.changed), 1)
	_, tb, _ := core.claude_tab_of(tab)
	testing.expect(t, tb.reload.stale, "the Codex tab is stale")
	testing.expect(t, core.claude_bar_shows(false, .Codex))
	testing.expect(t, !core.claude_bar_shows(false), "Claude's bar is Claude's")
	msg, can := core.claude_reload_message(false, .Codex)
	testing.expect_value(t, msg, "Codex settings changed — Restart 1 idle Codex tab")
	testing.expect(t, can)
	bars := core.web_bars_json()
	testing.expectf(t, strings.contains(bars, `"harness":"codex","kind":"codex_reload"`) && strings.contains(bars, `{"type":"claude_restart_changed","harness":"codex"}`) && strings.contains(bars, `{"type":"claude_reload_later","harness":"codex"}`), "the browser's strip: %s", bars)
	testing.expect_value(t, core.json_path(core.state_json(), "reload.codex.changed.0"), fmt.tprintf("%s/config.toml", home))
	// the wire: harness codex, both ways
	c, err := core.parse_command(`{"type":"claude_restart_changed","harness":"codex"}`, context.temp_allocator)
	testing.expect_value(t, err, "")
	testing.expect_value(t, c.(core.Claude_Restart_Changed).harness, core.Harness.Codex)
	testing.expect(t, strings.contains(core.command_wire_json(core.Claude_Restart_Changed{harness = .Codex}), `"harness":"codex"`))
	testing.expect(t, strings.contains(core.command_wire_json(core.Claude_Reload_Later{harness = .Codex}), `"harness":"codex"`))
	// Claude's Restart never restarts a Codex tab
	testing.expect_value(t, core.run_command(core.Claude_Restart_Changed{}, CX_UI).error, "no Claude tab needs a restart")
	testing.expect_value(t, core.run_command(core.Claude_Restart_Changed{harness = .Codex, update = true}, CX_UI).error, "Codex tabs have no update bar")
	// Restart: the user confirms, then `codex resume <id>` in the same tab
	r := core.run_command(core.Claude_Restart_Changed{harness = .Codex}, CX_UI)
	testing.expect_value(t, r.error, "needs_confirmation")
	testing.expectf(t, strings.contains(r.confirm_summary, "Codex tab"), "%s", r.confirm_summary)
	testing.expect(t, !strings.has_prefix(cx_wait_file(argf), "resume"), "the first run wrote its argv")
	os.remove(argf)
	r = core.run_command(core.Claude_Restart_Changed{harness = .Codex, confirm = r.confirm_token}, CX_UI)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, core.json_path(r.data, "restarting.0"), fmt.tprint(tab))
	again := false
	deadline := time.tick_add(time.tick_now(), 20 * time.Second)
	for time.tick_diff(time.tick_now(), deadline) > 0 {
		core.pump_all()
		core.pty_reap()
		core.dead_tab_tick()
		if _, x, _ := core.find_tab(tab); x != nil && x.status == .Running && !core.restart_waiting(tab) {
			again = true
			break
		}
		time.sleep(10 * time.Millisecond)
	}
	testing.expect(t, again, "the Codex tab runs again")
	got := cx_wait_file(argf)
	testing.expectf(t, strings.has_prefix(got, fmt.tprintf("resume\n%s\n", sid)), "%q", got)
	core.claude_reload_tick()
	_, tb, _ = core.claude_tab_of(tab)
	testing.expect(t, !tb.reload.stale, "fresh")
	// an editor save of the project's AGENTS.md shows the bar at once; Later hides it
	core.run_command(core.Claude_Reload_Later{harness = .Codex}, CX_UI)
	testing.expect(t, !core.claude_bar_shows(false, .Codex), "Later hides it")
	core.claude_reload_note_save(fmt.tprintf("%s/AGENTS.md", dir))
	testing.expect_value(t, core.claude_reload_pending_count(.Codex), 1)
	testing.expect_value(t, core.claude_reload_pending_count(), 0)
	core.claude_reload_flush(harness = .Codex)
	testing.expect(t, tb.reload.stale, "the save's change")
	testing.expect(t, core.claude_bar_shows(false, .Codex))
}

// Codex writes its own config.toml in normal use (a project's trust, /model, notices, hook review
// state, the TUI's one-time checks) and appends to rules/ on "always allow": none of that raises
// the bar; the user's own keys do, and what the filter cannot read (an inline table, a dotted key)
// counts as a change.
@(test)
codex_reload_self_writes_quiet :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	home := cx_reload_home("rself")
	defer cx_reload_done()
	cfg := fmt.tprintf("%s/config.toml", home)
	w :: proc(p, text: string) {_ = os.write_entire_file(p, transmute([]u8)text)}
	base := "approval_policy = \"on-request\"\n\n[mcp_servers.x]\ncommand = \"x\"\nargs = [\n  \"[projects]\",\n  \"b\",\n]\n"
	w(cfg, base)
	d0, ok := core.codex_config_digest(cfg)
	testing.expect(t, ok)
	same := []string {
		strings.concatenate({"model = \"o4\"\nmodel_reasoning_effort = \"high\"\n", base}),
		strings.concatenate({base, "\n[projects.\"/w/app\"]\ntrust_level = \"trusted\"\n"}),
		strings.concatenate({base, "\n[notice]\nhide_full_access_warning = true\n[notice.model_migrations]\na = \"b\"\n"}),
		strings.concatenate({base, "\n[hooks.state.\"/h/config.toml:stop:0:0\"]\ntrusted_hash = \"sha256:x\"\n"}),
		strings.concatenate({base, "\n[tui]\nscreen_reader_detection_done = true\n[tui.model_availability_nux]\n\"m\" = 1\n"}),
		strings.concatenate({"# a comment\n", base, "\n"}),
	}
	for s, i in same {
		w(cfg, s)
		d, k := core.codex_config_digest(cfg)
		testing.expectf(t, k && d == d0, "self-written %d counted as a change", i)
	}
	other := []string {
		strings.concatenate({"approval_policy = \"never\"\n", base[len("approval_policy = \"on-request\"\n"):]}),
		strings.concatenate({base, "\n[profiles.p]\nsandbox_mode = \"read-only\"\n"}),
		strings.concatenate({base, "\n[tui]\nnotifications = true\n"}),
		strings.concatenate({base, "projects = { \"/w\" = { trust_level = \"trusted\" } }\n"}), // inline: unread, a change
		strings.concatenate({"notice.hide_full_access_warning = true\n", base}), // dotted: a change
		strings.concatenate({base[:len(base) - 2], "  \"c\",\n]\n"}),
	}
	for s, i in other {
		w(cfg, s)
		d, k := core.codex_config_digest(cfg)
		testing.expectf(t, k && d != d0, "the user's change %d not seen", i)
	}
	// too large to look into: any change is one
	big := strings.concatenate({base, "# ", strings.repeat("x", core.CODEX_CONFIG_READ_MAX), "\n"})
	w(cfg, big)
	db, kb := core.codex_config_digest(cfg)
	w(cfg, strings.concatenate({big, "\n"}))
	db2, kb2 := core.codex_config_digest(cfg)
	testing.expect(t, kb && kb2 && db != db2, "over the cap: changed")
	// the running tab: Codex's own writes and a rules/ append raise no bar
	w(cfg, base)
	_, _, tab := cx_codex_session(t, "rself")
	core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = "01a1d0d6-5353-7ff3-9308-ff91070ad532", source = "startup"}, CX_SCRIPT)
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "idle"}, CX_SCRIPT)
	core.claude_reload_tick()
	core.claude_reload_poll_now(.Codex)
	testing.expect(t, !(fmt.tprintf("%s/rules/", home) in core.claude_reload_sources_for_test(.Codex)), "rules/ is Codex's to append to: not polled")
	time.sleep(20 * time.Millisecond)
	w(cfg, same[1])
	w(fmt.tprintf("%s/rules/default.rules", home), "prefix_rule(pattern=[\"ls\"], decision=\"allow\")\n")
	core.claude_reload_poll_now(.Codex)
	testing.expect_value(t, len(state.reload.codex.changed), 0)
	w(cfg, other[0])
	core.claude_reload_poll_now(.Codex)
	testing.expect_value(t, len(state.reload.codex.changed), 1)
}

// Another machine's mirrored tabs (machine_mirror.odin) are its core's: this Mac's watchers and
// bars never take them, Claude's or Codex's.
@(test)
claude_reload_skips_other_machines :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	for h in ([2]core.Harness{.Claude, .Codex}) {
		state.open_sessions = {}
		remote := core.Open_Session{id = core.new_id(), machine = 3, cwd = strings.clone("/remote/p")}
		append(&remote.tabs, core.Tab{id = core.new_id(), kind = core.Claude_Tab{harness = h}, status = .Running, title = "r"})
		remote.tabs[0].reload.stale = true
		append(&state.open_sessions, remote)
		local := core.Open_Session{id = core.new_id(), cwd = strings.clone("/local/p")}
		append(&local.tabs, core.Tab{id = core.new_id(), kind = core.Claude_Tab{harness = h}, status = .Running, title = "m", machine = 4})
		local.tabs[0].reload.stale = true
		append(&state.open_sessions, local)
		testing.expectf(t, len(core.running_harness(h)) == 0, "%v: another machine's tabs are not this Mac's", h)
		n := core.claude_reload_counts(false, h)
		testing.expectf(t, n.idle + n.busy + n.no_bridge + n.queued + n.reloading == 0, "%v: no bar for them", h)
	}
	state.open_sessions = {}
}

// Project instructions: only a running tab's own (its folder up to its repository's root, a file
// there not made yet too); a save elsewhere is no Codex change.
@(test)
codex_reload_project_agents_scope :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	home := cx_reload_home("rscope")
	defer cx_reload_done()
	_ = home
	repo := cx_dir("rscope-repo")
	os.make_directory_all(fmt.tprintf("%s/.git", repo))
	sub := fmt.tprintf("%s/pkg/app", repo)
	os.make_directory_all(sub)
	pid := core.run_command(core.Add_Project{cwd = sub}, CX_UI).created_id
	r := core.run_command(core.New_Claude_Session{project_id = pid, harness = .Codex}, CX_UI)
	testing.expect(t, r.ok, r.error)
	tab := core.find_session(r.created_id).tabs[0].id
	core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = "01a1d0d6-5353-7ff3-9308-ff91070ad533", source = "startup"}, CX_SCRIPT)
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "idle"}, CX_SCRIPT)
	core.claude_reload_tick()
	core.claude_reload_poll_now(.Codex)
	src := core.claude_reload_sources_for_test(.Codex)
	for d in ([]string{sub, fmt.tprintf("%s/pkg", repo), repo}) do testing.expectf(t, fmt.tprintf("%s/AGENTS.md", d) in src, "watched though not there yet: %s", d)
	testing.expect(t, !(fmt.tprintf("%s/AGENTS.md", filepath_dir(repo)) in src), "never above the repository")
	// a parent's AGENTS.md made now: the bar
	_ = os.write_entire_file(fmt.tprintf("%s/pkg/AGENTS.md", repo), transmute([]u8)string("be brief\n"))
	core.claude_reload_poll_now(.Codex)
	testing.expect_value(t, len(state.reload.codex.changed), 1)
	core.run_command(core.Claude_Reload_Later{harness = .Codex}, CX_UI)
	// saves: another project's AGENTS.md, one above the repository, one in a child folder: nothing
	other := cx_dir("rscope-other")
	for p in ([]string{fmt.tprintf("%s/AGENTS.md", other), fmt.tprintf("%s/AGENTS.md", filepath_dir(repo)), fmt.tprintf("%s/deeper/AGENTS.md", sub)}) {
		core.claude_reload_note_save(p)
		testing.expectf(t, core.claude_reload_pending_count(.Codex) == 0, "not this tab's: %s", p)
	}
	core.claude_reload_note_save(fmt.tprintf("%s/AGENTS.md", repo))
	testing.expect_value(t, core.claude_reload_pending_count(.Codex), 1)
}

@(private = "file")
filepath_dir :: proc(p: string) -> string {
	i := strings.last_index_byte(p, '/')
	return i <= 0 ? "/" : p[:i]
}

// A Codex tab with no conversation yet (its first prompt not sent: SessionStart is lazy) is not
// told to "restart by hand": the bar says what is true.
@(test)
codex_reload_fresh_tab_wording :: proc(t: ^testing.T) {
	context.allocator = cx_reset()
	defer cx_done()
	_ = cx_reload_home("rfresh")
	defer cx_reload_done()
	_, _, tab := cx_codex_session(t, "rfresh")
	core.claude_reload_tick()
	core.run_command(core.Claude_Reload_Watch{paths = {"/x/config.toml"}, scopes = {""}, harness = .Codex})
	_, tb, _ := core.claude_tab_of(tab)
	testing.expect(t, tb.reload.stale)
	msg, can := core.claude_reload_message(false, .Codex)
	testing.expect(t, !can)
	testing.expectf(t, !strings.contains(msg, "never reported") && strings.contains(msg, "no conversation yet"), "%s", msg)
}
