package main

// Codex CLI tabs (codex.odin, codex_disk.odin; `./build.sh test`). Shared State, one thread,
// harmless stand-in processes (DECKHAND_CODEX_CMD), purely synthetic temp fixtures, never real codex.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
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
cx_pure_begin :: proc(t: ^testing.T) {
	testing.cleanup(t, proc(_: rawptr) {free_all(context.temp_allocator)}, nil)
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
cx_parent :: proc(p: string) -> string {
	i := strings.last_index_byte(p, '/')
	return i <= 0 ? "/" : p[:i]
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
cx_osc :: proc(tab_id: u64, st: core.Prog_State, kind := core.Prog_Kind.None) {
	core.run_command(core.Program_Status{tab_id = tab_id, summary = {state = st, kind = kind, app = "codex", progress = -1}})
}

@(private = "file")
cx_paste_mode :: proc(id: u64) {
	if t := core.term_of(id); t != nil {
		msg := "\x1b[?2004h"
		gh.terminal_vt_write(t.gt, raw_data(msg), len(msg))
	}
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

@(private = "file")
cx_wait_file :: proc(path: string) -> string {
	for _ in 0 ..< 2000 {
		if data, err := os.read_entire_file(path, context.temp_allocator); err == nil && len(data) > 0 do return string(data)
		time.sleep(5 * time.Millisecond)
	}
	return ""
}

@(private = "file")
cx_rescan :: proc() {
	core.run_command(core.Rescan{}, CX_UI)
	cx_drain_scan()
}

@(private = "file")
cx_id :: proc(n: int) -> string {return fmt.tprintf("01a1d0d6-5353-7ff3-9308-%012x", n)}

@(private = "file")
cx_rollout :: proc(home, day, id, cwd, source: string, meta_id := "") -> string {
	d := fmt.tprintf("%s/sessions/%s", home, day)
	os.make_directory_all(d)
	stamp, _ := strings.replace_all(day, "/", "-", context.temp_allocator)
	path := fmt.tprintf("%s/rollout-%s-%s.jsonl", d, stamp, id)
	mid := meta_id != "" ? meta_id : id
	cx_write(path, fmt.tprintf(`{{"timestamp":"2026-11-12T10:00:00Z","type":"session_meta","payload":{{"id":"%s","cwd":"%s","source":%s,"base_instructions":{{"text":"x"}}}}}}`+"\n"+`{{"type":"response_item"}}`+"\n", mid, cwd, source))
	return path
}

@(private = "file")
cx_found :: proc() -> map[string]string {
	out := make(map[string]string, context.temp_allocator)
	for f in state.claude_disk do if f.listed && f.harness == .Codex do out[f.id] = f.title
	return out
}

@(private = "file")
cx_disk_show :: proc(pid: u64) {
	core.run_command(core.Select_Project{project_id = pid}, CX_UI)
	core.claude_disk_wait()
	core.claude_disk_wait()
}

// Structural invariant over any generated core.codex_args slice.
@(private = "file")
cx_argv_check :: proc(t: ^testing.T, args: []string, cli, cwd, resume: string, user: []string = nil) {
	pos := 0
	if resume != "" {
		testing.expect(t, len(args) >= 2 && args[0] == "resume" && args[1] == resume && core.codex_id_ok(resume))
		pos = 2
	}
	for u in user {
		testing.expect(t, pos < len(args) && args[pos] == u, "user flag before Deckhand's")
		pos += 1
	}
	want_tail := 3 + 2 * (len(core.CODEX_HOOKS) + 2)
	testing.expect_value(t, len(args) - pos, want_tail)
	if len(args) - pos != want_tail do return
	testing.expect(t, args[pos] == "--no-daemon" && args[pos + 1] == "-C" && args[pos + 2] == cwd)
	deck := args[pos:]
	for a, i in deck {
		if i >= 3 do testing.expectf(t, (i % 2 == 1) == (a == "-c"), "deck[%d]=%q", i, a)
		for no in ([]string{"-s", "-a", "-m", "-p", "--sandbox", "--ask-for-approval", "--model", "--profile", "--dangerously-bypass-hook-trust", "--dangerously-bypass-approvals-and-sandbox", "--full-auto", "--yolo"}) {
			testing.expectf(t, a != no, "forbidden user override %q", a)
		}
		testing.expectf(t, !strings.has_prefix(a, "projects") && !strings.has_prefix(a, "notify") && (!strings.has_prefix(a, "mcp_servers") || i == len(deck) - 1), "%q", a)
	}
	st := deck[len(deck) - 3]
	testing.expect(t, strings.has_prefix(st, "hooks.state={") && strings.has_suffix(st, "}"), st)
	for h in core.CODEX_HOOKS {
		want := fmt.tprintf(`"/<session-flags>/config.toml:%s:0:0"={{trusted_hash="%s"}}`, h.key, core.codex_hook_hash(h.key, core.codex_hook_command(cli, h.arg), core.CODEX_HOOK_TIMEOUT))
		testing.expectf(t, strings.contains(st, want), "%s trusted", h.key)
	}
	mcp := deck[len(deck) - 1]
	testing.expect(t, strings.has_prefix(mcp, "mcp_servers.deckhand={") && strings.contains(mcp, `env_vars=["DECKHAND_SOCKET","DECKHAND_CLAUDE_TOKEN","DECKHAND_SHOTS_DIR"]`), mcp)
}

// ---- 1. Pure contracts: CODEX_HASH_PINNED, TOML, UUIDs, argv, user flags & composer ----

@(test)
codex_codec_hash_flags_and_composer :: proc(t: ^testing.T) {
	cx_pure_begin(t)
	Hit :: enum {Hash, Toml_Ok, Toml_Bad, Id_Ok, Id_Bad, Argv_Ok, Argv_Bad, Flag_Ok, Flag_Bad, Text_Bad, Text_Ok}
	hits: bit_set[Hit]

	// Codex 0.167.2 hook-trust vectors (docs/CODEX.md:209) + sensitivity property
	testing.expect_value(t, core.CODEX_HASH_PINNED, "0.167.2")
	for v in ([]struct {ev, cmd: string, to: int, want: string}{
		{"stop", `"$DECKHAND_CLI" hook Stop`, 600, "sha256:7f2778c2187f90b9f933e524d2f3043d611ef2bdf1305b583becb0f02e88883f"},
		{"stop", `'/Applications/Deckhand.app/Contents/MacOS/deckhand-cli' hook codex-stop`, 10, "sha256:b753b5c97f939aba215a22c5000dd5b70b9e3f49dfafc2189f2b1fccdb5607e0"},
		{"session_start", core.codex_hook_command(CX_CLI, "codex-session-start"), 10, "sha256:48f7baad2a00602dafa84fb9f059aadb66c31598c05c62935aca0f65a8f723a9"},
	}) {
		got := core.codex_hook_hash(v.ev, v.cmd, v.to)
		testing.expect(t, got == v.want && got == core.codex_hook_hash(v.ev, v.cmd, v.to) && got != core.codex_hook_hash(v.ev, v.cmd, v.to + 1), got)
		hits += {.Hash}
	}

	// TOML escaping & UTF-8 refusal
	for c in ([]struct {s, want: string, ok: bool}{
		{`a"b\c d=e 'f'`, `"a\"b\\c d=e 'f'"`, true},
		{"x\ny\t\x01\x7f é", `"x\ny\t\u0001\u007F é"`, true},
		{"bad \xff utf8", "", false},
	}) {
		q, ok := core.codex_toml_string(c.s)
		testing.expect(t, ok == c.ok && (!c.ok || q == c.want), q)
		hits += {c.ok ? .Toml_Ok : .Toml_Bad}
	}

	// UUID matrix
	for good in ([]string{"01a1d0d6-5353-7ff3-9308-ff91070ad530", "7DF238B2-FD48-4586-9110-35EA73669D4D"}) {
		testing.expect(t, core.codex_id_ok(good))
		hits += {.Id_Ok}
	}
	for bad in ([]string{"", "abc-1", "--resume", "01a1d0d6-5353-7ff3-9308-ff91070ad53", "01a1d0d6-5353-7ff3-9308-ff91070ad530 ", "01a1d0d6_5353-7ff3-9308-ff91070ad530", "0g a1d0d6-5353-7ff3-9308-ff91070ad53"}) {
		testing.expect(t, !core.codex_id_ok(bad))
		hits += {.Id_Bad}
	}

	// Argv invariant + exact TOML/MCP/hook pin + refusal matrix
	sid := "01a1d0d6-5353-7ff3-9308-ff91070ad530"
	cwd := `/w/my "proj" = x/it's`
	args, why := core.codex_args(CX_CLI, cwd, "")
	testing.expect_value(t, why, "")
	cx_argv_check(t, args, CX_CLI, cwd, "")
	testing.expect_value(t, args[len(args) - 1], `mcp_servers.deckhand={command="/tmp/De\"ck h=and/it's\\x/deckhand-cli",args=["mcp"],env_vars=["DECKHAND_SOCKET","DECKHAND_CLAUDE_TOKEN","DECKHAND_SHOTS_DIR"],tool_timeout_sec=620}`)
	testing.expect_value(t, args[4], `hooks.SessionStart=[{hooks=[{type="command",command="'/tmp/De\"ck h=and/it'\\''s\\x/deckhand-cli' hook codex-session-start",timeout=10}]}]`)
	testing.expect_value(t, args[10], `hooks.Stop=[{hooks=[{type="command",command="'/tmp/De\"ck h=and/it'\\''s\\x/deckhand-cli' hook codex-stop",timeout=10}]}]`)
	for c in ([]struct {res: string, user: []string}{
		{sid, nil}, {"", {"-p", "work"}}, {sid, {"-m", "o3", "-c", `model_reasoning_effort="high"`}},
	}) {
		a, w := core.codex_args(CX_CLI, "/w/p", c.res, c.user)
		testing.expect_value(t, w, "")
		cx_argv_check(t, a, CX_CLI, "/w/p", c.res, c.user)
		hits += {.Argv_Ok}
	}
	for b in ([]struct {cli, cwd, res: string, user: []string, exact: string}{
		{CX_CLI, "/w/p", "--last", nil, "not a Codex session id"},
		{CX_CLI, "w/p", "", nil, ""},
		{"", "/w/p", "", nil, ""},
		{"deckhand-cli", "/w/p", "", nil, ""},
		{"/tmp/a\nb/cli", "/w/p", "", nil, ""},
		{"/tmp/a\x1bb/cli", "/w/p", "", nil, ""},
		{"/tmp/\xff/cli", "/w/p", "", nil, ""},
		{CX_CLI, "/w/p", "", {"--dangerously-bypass-hook-trust"}, ""},
	}) {
		_, bw := core.codex_args(b.cli, b.cwd, b.res, b.user)
		testing.expect(t, b.exact != "" ? bw == b.exact : bw != "", bw)
		hits += {.Argv_Bad}
	}

	// Flag allowlist & refusal matrix
	for a in ([][]string{
		{"-m", "o3"}, {"-mo3"}, {"--model=o3"}, {"-s", "danger-full-access", "-a", "never"},
		{"--dangerously-bypass-approvals-and-sandbox"}, {"-c", `model="o3"`},
		{"--config=mcp_servers.mine.command=\"x\""}, {"--search", "--oss"},
		{"-p", "work"}, {"-pwork"}, {"--profile", "fast_o3.v2"}, {"--profile=Team-1"},
	}) {
		testing.expectf(t, core.codex_args_check(a) == "", "%v: %s", a, core.codex_args_check(a))
		hits += {.Flag_Ok}
	}
	for r in ([]struct {a: []string, want: string}{
		{{"exec"}, core.CODEX_NOT_A_FLAG},
		{{"--no-daemon"}, "--no-daemon is refused: Deckhand sets it (its hooks must run under the tab's own Codex)"},
		{{"-C"}, "-C is refused: Deckhand sets the tab's folder"},
		{{"--cd=/tmp"}, "--cd is refused: Deckhand sets the tab's folder"},
		{{"--dangerously-bypass-hook-trust"}, "--dangerously-bypass-hook-trust is refused: it would run every hook unreviewed, a repository's too"},
		{{"--remote=ws://x"}, "--remote is refused: the tab runs its own Codex: Deckhand's hooks and token check need it"},
		{{"--worktree"}, "--worktree is refused: it moves the session to another folder than the tab's"},
		{{"--last"}, "--last is refused: Deckhand picks the conversation"},
		{{"-cmcp_servers.deckhand.command=\"/bin/sh\""}, "-c mcp_servers.deckhand is Deckhand's own MCP server"},
		{{"-c", "mcp_servers={}"}, "-c mcp_servers.deckhand is Deckhand's own MCP server"},
		{{"--config= hooks.Stop =[]"}, "-c hooks… would change Deckhand's hooks or their trust"},
		{{`-c"hooks".state={}`}, "-c hooks… would change Deckhand's hooks or their trust"},
		{{"-cfeatures.codex_hooks=false"}, "-c features… is refused: " + core.CODEX_FEATURES_WHY},
		{{"-c features.daemon_auto_start=true"}, "-c features… is refused: " + core.CODEX_FEATURES_WHY},
		{{"--disable=codex_hooks"}, "--disable is refused: " + core.CODEX_FEATURES_WHY},
		{{"--enable"}, "--enable is refused: " + core.CODEX_FEATURES_WHY},
		{{"-p"}, "--profile needs a value"},
		{{"-p", "--no-daemon"}, "--profile needs a value"},
		{{"--profile=../x"}, core.CODEX_PROFILE_NAME_WHY},
		{{"-p/etc/x"}, core.CODEX_PROFILE_NAME_WHY},
		{{"--profile=.hidden"}, core.CODEX_PROFILE_NAME_WHY},
		{{"--profile="}, core.CODEX_PROFILE_NAME_WHY},
		{{"--profile", "a/b"}, core.CODEX_PROFILE_NAME_WHY},
		{{"-cprofile=\"work\""}, "-c profile… is refused: " + core.CODEX_PROFILES_WHY},
		{{"-c profiles.work.model=\"o3\""}, "-c profile… is refused: " + core.CODEX_PROFILES_WHY},
		{{"--frobnicate"}, "--frobnicate is not a Codex flag Deckhand passes on"},
		{{"-m"}, "--model needs a value"},
		{{"-m", "--no-daemon"}, "--model needs a value"},
		{{"--search=yes"}, "--search takes no value"},
		{{"-m", "o3", "login"}, core.CODEX_NOT_A_FLAG},
	}) {
		testing.expect_value(t, core.codex_args_check(r.a), r.want)
		hits += {.Flag_Bad}
	}

	// Composer text matrix + Claude non-regression
	for bad in ([]string{"/status", "!rm -rf ~", "$deploy", "  /model", "\n\n/new", "\t!ls", " \n $skill", "@src/main.rs please", "look at @README", "a\n@file", "a\t@x", "use $deploy now", "x\n$skill", "escape \x1b[2J", "cr\rhere", "del\x7f"}) {
		testing.expectf(t, core.codex_command_text(bad) != "", "%q", bad)
		hits += {.Text_Bad}
	}
	for good in ([]string{"fix #12 and run /tmp/x !", "email me@example.com", "costs $5 or $ 6", "a @ b", "ends with @", "line one\n/not a command", "line one\n!not shell", "tabs\tand\nnewlines", "unicode ／status", "price:$5", "x@y"}) {
		testing.expectf(t, core.codex_command_text(good) == "", "%q", good)
		hits += {.Text_Ok}
	}
	testing.expect(t, core.claude_command_text("$deploy") == "" && core.claude_command_text("look at @README") == "")
	testing.expect_value(t, hits, bit_set[Hit]{.Hash, .Toml_Ok, .Toml_Bad, .Id_Ok, .Id_Bad, .Argv_Ok, .Argv_Bad, .Flag_Ok, .Flag_Bad, .Text_Bad, .Text_Ok})
}

// ---- 2. Version detection, standalone layout & --version scratch CODEX_HOME ----

@(test)
codex_version_and_standalone_matrix :: proc(t: ^testing.T) {
	env, alloc := cx_begin(t)
	context.allocator = alloc
	Hit :: enum {Install_Ver, Standalone_Table, Standalone_Real, Run_Cached, Run_Bad, Recheck}
	hits: bit_set[Hit]

	link := cx_fake_install(cx_mkdir(env.root, "ver"), "0.167.2")
	testing.expect_value(t, core.codex_version_of(link), "0.167.2")
	testing.expect_value(t, core.codex_version_of("/opt/homebrew/Caskroom/codex/0.170.1/codex-aarch64-apple-darwin"), "0.170.1")
	testing.expect_value(t, core.codex_version_of("/usr/local/bin/some-other"), "")
	testing.expect(t, core.harness_version_below("0.141.0", core.CODEX_MIN_VERSION) && core.harness_version_below("0.156.0", core.CODEX_PLAIN_MIN_VERSION) && !core.harness_version_below("0.157.0", core.CODEX_PLAIN_MIN_VERSION) && !core.harness_version_below("0.163.0", core.CODEX_MIN_VERSION))
	hits += {.Install_Ver}

	R :: "/home/u/.codex/packages/standalone/releases/"
	for c in ([][2]string{
		{R + "0.135.0-x86_64-unknown-linux-musl/bin/codex", "0.135.0"},
		{R + "0.170.1-aarch64-apple-darwin/codex", "0.170.1"},
		{R + "0.171.0-alpha.2-x86_64-unknown-linux-musl/bin/codex", "0.171.0-alpha.2"},
		{R + "0.171.0-beta-aarch64-unknown-linux-musl/bin/codex", "0.171.0-beta"},
		{R + "0.171.0/bin/codex", "0.171.0"},
		{R + "latest-x86_64/bin/codex", ""},
		{R + "0.171-x86_64/bin/codex", ""},
		{"/home/u/.local/bin/codex", ""},
	}) {
		testing.expect_value(t, core.codex_standalone_version(c[0]), c[1])
		hits += {.Standalone_Table}
	}

	// Standalone symlink behind ~/.local/bin/codex: version from path, binary never executed (#135)
	sl := cx_mkdir(env.root, "sl")
	rel := fmt.tprintf("%s/.codex/packages/standalone/releases/0.135.0-x86_64-unknown-linux-musl/bin", sl)
	ran := fmt.tprintf("%s/ran", sl)
	cx_write(fmt.tprintf("%s/codex", rel), fmt.tprintf("#!/bin/sh\ntouch '%s'\necho 'codex-cli 9.9.9'\n", ran))
	posix.chmod(strings.clone_to_cstring(fmt.tprintf("%s/codex", rel), context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})
	os.make_directory_all(fmt.tprintf("%s/.local/bin", sl))
	slink := fmt.tprintf("%s/.local/bin/codex", sl)
	posix.symlink(strings.clone_to_cstring(fmt.tprintf("%s/codex", rel), context.temp_allocator), strings.clone_to_cstring(slink, context.temp_allocator))
	testing.expect(t, core.codex_version_of(slink) == "0.135.0" && !os.exists(ran))
	testing.expect_value(t, core.codex_update_hint(slink), fmt.tprintf("with Codex's own installer (`%s`)", core.CODEX_STANDALONE_INSTALL_COMMAND))
	hits += {.Standalone_Real}

	// Plain standalone binary: --version run once in clean scratch CODEX_HOME, cleaned after (#135)
	sd := cx_mkdir(env.root, "sr")
	bin, count := fmt.tprintf("%s/codex", sd), fmt.tprintf("%s/runs", sd)
	cx_write(bin, fmt.tprintf("#!/bin/sh\n[ \"$1\" = --version ] || exit 2\ncase \"$CODEX_HOME\" in /*) ;; *) exit 3;; esac\n[ -z \"$(ls -A \"$CODEX_HOME\")\" ] || exit 4\nmkdir -p \"$CODEX_HOME/tmp/arg0\"\necho \"$CODEX_HOME\" >> '%s'\necho 'codex-cli 0.168.0'\n", count))
	posix.chmod(strings.clone_to_cstring(bin, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})
	testing.expect(t, core.codex_version_of(bin) == "0.168.0" && core.codex_version_of(bin) == "0.168.0")
	runs, _ := os.read_entire_file(count, context.temp_allocator)
	home := strings.trim_space(string(runs))
	testing.expect(t, home != "" && !strings.contains(home, "\n") && !strings.contains(home, "/.codex") && !os.exists(home), home)
	hits += {.Run_Cached}

	other := fmt.tprintf("%s/codex2", sd)
	cx_write(other, "#!/bin/sh\necho 'something else'\n")
	posix.chmod(strings.clone_to_cstring(other, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})
	testing.expect_value(t, core.codex_version_of(other), "")
	hits += {.Run_Bad}

	os.unset_env("DECKHAND_CODEX_BIN")
	core.codex_recheck()
	testing.expect(t, core.harness_binary(.Codex) == "" && !core.codex_installed())
	os.set_env("DECKHAND_CODEX_BIN", link)
	core.codex_recheck()
	testing.expect(t, core.codex_installed())
	hits += {.Recheck}
	testing.expect_value(t, hits, bit_set[Hit]{.Install_Ver, .Standalone_Table, .Standalone_Real, .Run_Cached, .Run_Bad, .Recheck})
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

// ---- 4. One id, one harness isolation ----

@(test)
codex_harness_id_isolation :: proc(t: ^testing.T) {
	env, alloc := cx_begin(t)
	context.allocator = alloc
	Hit :: enum {Disk_Blocks, Live_Wins, Other_Proj_Wins, Closed_Wins, Never_Gone}
	hits: bit_set[Hit]

	cfg := cx_mkdir(env.root, "claude-cfg")
	core.tk_env(t, "CLAUDE_CONFIG_DIR", cfg)
	_, sess, tab := cx_codex_session(t, env.root, "ids")
	p := core.find_project(core.find_session(sess).project_id)
	d := fmt.tprintf("%s/projects/%s", cfg, core.claude_project_slug(p.cwd))
	tr :: proc(dir, cwd, id: string) {
		cx_write(fmt.tprintf("%s/%s.jsonl", dir, id), fmt.tprintf(`{{"parentUuid":null,"isSidechain":false,"userType":"external","cwd":%q,"sessionId":%q,"type":"user","message":{{"role":"user","content":"claude work"}},"uuid":"u1","timestamp":"2026-11-01T10:00:00.000Z"}}`+"\n", cwd, id))
	}

	// 1. Existing Claude transcript blocks Codex report & resume
	id_a := "0c1a0de0-1111-4222-8333-444455556666"
	tr(d, p.cwd, id_a)
	testing.expect_value(t, core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = id_a}, CX_SCRIPT).error, "that id is another harness's conversation")
	testing.expect_value(t, core.run_command(core.New_Claude_Tab{session = sess, harness = .Codex, resume = id_a}, CX_SCRIPT).error, "that id is another harness's conversation")
	testing.expect_value(t, len(state.claude_history), 0)
	hits += {.Disk_Blocks}

	// 2. Codex claim yields to live Claude tab report
	id_b := "0c1a0de0-1111-4222-8333-444455557777"
	testing.expect(t, core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = id_b}, CX_SCRIPT).ok)
	cl := core.run_command(core.New_Claude_Tab{session = sess, harness = .Claude}, CX_UI)
	tr(d, p.cwd, id_b)
	testing.expect(t, core.run_command(core.Claude_Session_Report{tab_id = cl.created_id, session_id = id_b}, CX_SCRIPT).ok)
	rec, _ := core.agent_record(id_b)
	_, _, ct := core.agent_tab_of(tab)
	testing.expect(t, rec != nil && rec.harness != .Codex && ct != nil && ct.session_id == "" && core.agent_tab_of_session(id_b) == cl.created_id)
	hits += {.Live_Wins}

	// 3. Another project's Claude transcript wins on Open_Session_Cmd & clears Codex claim
	other := cx_mkdir(env.root, "ids-other")
	opid := core.run_command(core.Add_Project{cwd = other}, CX_UI).created_id
	ocwd := strings.clone(core.find_project(opid).cwd, context.temp_allocator)
	id_c := "0c1a0de0-1111-4222-8333-444455558888"
	tr(fmt.tprintf("%s/projects/%s", cfg, core.claude_project_slug(ocwd)), ocwd, id_c)
	_, _, tab2 := cx_codex_session(t, env.root, "ids-2")
	testing.expect(t, core.run_command(core.Claude_Session_Report{tab_id = tab2, session_id = id_c}, CX_SCRIPT).ok)
	testing.expect(t, core.run_command(core.Open_Session_Cmd{project_id = opid, pi_session_id = id_c}, CX_UI).ok)
	rc, _ := core.agent_record(id_c)
	_, _, ct2 := core.agent_tab_of(tab2)
	testing.expect(t, rc != nil && rc.harness != .Codex && ct2 != nil && ct2.session_id == "")
	hits += {.Other_Proj_Wins}

	// 4. Closed Codex record over Claude transcript opens Claude tab, never codex
	id_e := "0c1a0de0-1111-4222-8333-44445555aaaa"
	_, sess4, tab4 := cx_codex_session(t, env.root, "ids-4")
	pid4 := core.find_session(sess4).project_id
	cwd4 := strings.clone(core.find_project(pid4).cwd, context.temp_allocator)
	core.run_command(core.Claude_Session_Report{tab_id = tab4, session_id = id_e}, CX_SCRIPT)
	core.run_command(core.Close_Session{session = sess4}, CX_INTERNAL)
	tr(fmt.tprintf("%s/projects/%s", cfg, core.claude_project_slug(cwd4)), cwd4, id_e)
	testing.expect(t, core.run_command(core.Open_Session_Cmd{project_id = pid4, pi_session_id = id_e}, CX_UI).ok)
	re, _ := core.agent_record(id_e)
	_, tb4, _ := core.find_tab(core.agent_tab_of_session(id_e))
	testing.expect(t, re != nil && re.harness != .Codex && tb4 != nil && core.tab_harness(tb4^) != .Codex)
	hits += {.Closed_Wins}

	// 5. Codex conversation never marked gone
	id_d := "0c1a0de0-1111-4222-8333-444455559999"
	_, sess3, tab3 := cx_codex_session(t, env.root, "ids-3")
	core.run_command(core.Claude_Session_Report{tab_id = tab3, session_id = id_d}, CX_SCRIPT)
	core.run_command(core.Claude_Turn_Report{tab_id = tab3, state = "submitted", title = "codex work"}, CX_SCRIPT)
	core.run_command(core.Select_Project{project_id = core.find_session(sess3).project_id}, CX_UI)
	core.claude_disk_rescan()
	core.claude_disk_wait()
	f := core.claude_disk_of(id_d)
	testing.expect(t, f == nil || !f.gone)
	cx_check(t)
	hits += {.Never_Gone}
	testing.expect_value(t, hits, bit_set[Hit]{.Disk_Blocks, .Live_Wins, .Other_Proj_Wins, .Closed_Wins, .Never_Gone})
}

// ---- 5. Composer held prompts, generated paste, comments send-now & delayed Enter ----

@(test)
codex_composer_held_paste_and_comments :: proc(t: ^testing.T) {
	env, alloc := cx_begin(t)
	context.allocator = alloc
	Hit :: enum {Held_Flow, Paste_Matrix, Comments_Flow}
	hits: bit_set[Hit]

	os.set_env("DECKHAND_CODEX_CMD", fmt.tprintf("exec cat > '%s'", env.stdinf))
	_, sess, tab := cx_codex_session(t, env.root, "composer")
	_, tb, ct := core.agent_tab_of(tab)
	cx_paste_mode(tab)

	// 1. Held prompts: refusals, waits (starting/working/blocked), idle bracketed paste, hooks & Send now
	for bad in ([]string{"/new", "!ls", "$skill", "look at @x"}) {
		testing.expect(t, !core.run_command(core.Claude_Prompt{tab_id = tab, text = bad}, CX_CONTROL).ok)
	}
	testing.expect(t, core.run_command(core.Claude_Prompt{tab_id = tab, text = "hello codex"}, CX_CONTROL).ok)
	testing.expect_value(t, cx_read_after(env.stdinf, 60), "")
	testing.expect_value(t, core.run_command(core.Claude_Held_Op{tab_id = tab, op = "send"}, CX_UI).error, "Codex is starting (or a dialog of its own is open)")
	cx_osc(tab, .Working)
	testing.expect_value(t, core.run_command(core.Claude_Held_Op{tab_id = tab, op = "send"}, CX_UI).error, "Codex is working")
	cx_osc(tab, .Blocked, .Permission)
	_, why := core.agent_tab_ready(tb, ct)
	testing.expect(t, why == "Codex is waiting for you" && core.json_path(core.state_json(), "open_sessions.0.tabs.0.held_wait") == why)
	cx_osc(tab, .Idle)
	testing.expect(t, strings.contains(cx_wait_contains(env.stdinf, "hello codex"), "\x1b[200~hello codex\x1b[201~"))
	testing.expect(t, len(ct.held) == 0 && ct.turn == .Working)
	time.sleep(core.CLAUDE_ENTER_DELAY + 20 * time.Millisecond)
	core.claude_tick()
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "submitted"}, CX_SCRIPT)
	core.run_command(core.Claude_Prompt{tab_id = tab, text = "second"}, CX_CONTROL)
	_, why = core.agent_tab_ready(tb, ct)
	testing.expect_value(t, why, "Codex is working")
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "waiting"}, CX_SCRIPT)
	_, why = core.agent_tab_ready(tb, ct)
	testing.expect_value(t, why, "Codex is waiting for you")
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "idle"}, CX_SCRIPT)
	core.claude_note_typed(tb)
	_, why = core.agent_tab_ready(tb, ct)
	testing.expect_value(t, why, "you are typing a message")
	testing.expect(t, core.run_command(core.Claude_Held_Op{tab_id = tab, op = "send"}, CX_UI).ok && len(ct.held) == 0)
	testing.expect_value(t, core.claude_paste_message(tb, core.CLAUDE_MODEL_COMMAND, slash = true), "not Deckhand's own command")
	time.sleep(core.CLAUDE_ENTER_DELAY + 20 * time.Millisecond)
	core.claude_tick()
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "idle"}, CX_SCRIPT)
	hits += {.Held_Flow}

	// 2. Comments Send_Now + hook attach/ack (before Send_Text adds shell tab / user typing)
	s := core.find_session(sess)
	b := core.Tab{id = core.new_id(), kind = core.Browser_Tab{url = "about:blank"}, title = strings.clone("Page"), status = .Running}
	core.pane_add_tab(s, b)
	testing.expect(t, core.run_command(core.Comment_Add{source = .Browser, tab_id = b.id, what = "button", text = "make it blue"}).ok)
	core.session_show_tab(s, tab)
	cx_osc(tab, .Working)
	testing.expect_value(t, core.run_command(core.Comments_Send_Now{session = sess}, CX_UI).error, "Codex is working: wait for its turn to end")
	cx_osc(tab, .Idle)
	testing.expect(t, core.run_command(core.Comments_Send_Now{session = sess}, CX_UI).ok)
	testing.expect(t, strings.contains(cx_wait_contains(env.stdinf, core.CLAUDE_SEND_NOW_LINE), strings.concatenate({"\x1b[200~", core.CLAUDE_SEND_NOW_LINE, "\x1b[201~"}, context.temp_allocator)))
	data := core.run_command(core.Claude_Comments{tab_id = tab}, CX_SCRIPT).data
	testing.expect(t, strings.contains(core.json_path(data, "text"), "make it blue"), data)
	att := core.json_path(data, "attachment_id")
	id: u64
	for ch in att do id = id * 10 + u64(ch - '0')
	testing.expect(t, core.run_command(core.Claude_Attached{tab_id = tab, attachment_id = id}, CX_SCRIPT).ok && len(core.find_session(sess).comments) == 0)
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "idle"}, CX_SCRIPT)
	time.sleep(core.CLAUDE_ENTER_DELAY + 20 * time.Millisecond)
	core.claude_tick()
	_, tb, _ = core.agent_tab_of(tab)
	testing.expect(t, strings.contains(core.claude_paste_message(tb, "see @x"), "@mention"))
	hits += {.Comments_Flow}

	// 3. Generated paste & Send_Text caller/flag matrix
	mention := "'/tmp/example @README.txt' "
	testing.expect_value(t, core.codex_paste_refusal(tb, mention), "an @mention would open Codex's file or agent picker; send the name without @")
	testing.expect_value(t, core.codex_paste_refusal(tb, "'/tmp/notes.txt' "), "")
	core.claude_note_typed(tb)
	testing.expect_value(t, core.codex_paste_refusal(tb, "'/tmp/notes.txt' "), "")
	cx_osc(tab, .Working)
	testing.expect(t, core.codex_paste_refusal(tb, "'/tmp/notes.txt' ") == "Codex is working" && core.run_command(core.Send_Text{tab_id = tab, text = "'/tmp/notes.txt' ", generated = true}, CX_UI).error == "Codex is working")
	cx_osc(tab, .Idle)
	testing.expect_value(t, core.run_command(core.Send_Text{tab_id = tab, text = mention}, CX_SCRIPT).error, "an @mention would open Codex's file or agent picker; send the name without @")
	testing.expect_value(t, core.run_command(core.Send_Text{tab_id = tab, text = "/new"}, CX_SCRIPT).error, "text starting with / would be a Codex command (/ slash command, ! shell, $ skill): Deckhand sends only messages")
	testing.expect(t, !core.run_command(core.Send_Text{tab_id = tab, text = mention}, CX_HUB).ok)
	testing.expect(t, !core.run_command(core.Send_Text{tab_id = tab, text = mention, generated = true}, CX_UI).ok)
	testing.expect(t, !core.run_command(core.Send_Text{tab_id = tab, text = mention, generated = false}, CX_SCRIPT).ok)
	testing.expect_value(t, core.json_path(core.command_wire_json(core.Send_Text{tab_id = tab, text = "x", generated = true}), "generated"), "true")
	sh := core.run_command(core.New_Shell_Tab{session = sess}, CX_UI).created_id
	testing.expect(t, core.run_command(core.Send_Text{tab_id = sh, text = "echo @x", generated = true}, CX_UI).ok)
	testing.expect(t, core.run_command(core.Send_Text{tab_id = tab, text = "@mine\n"}, CX_UI).ok)
	testing.expect(t, strings.contains(cx_wait_contains(env.stdinf, "@mine"), "@mine"))
	cx_check(t)
	hits += {.Paste_Matrix}
	testing.expect_value(t, hits, bit_set[Hit]{.Held_Flow, .Paste_Matrix, .Comments_Flow})
}

@(test)
codex_delayed_enter_rechecked :: proc(t: ^testing.T) {
	env, alloc := cx_begin(t)
	context.allocator = alloc
	Hit :: enum {Working_Drops, Submitted_Cancels, Unchanged_Sends}
	hits: bit_set[Hit]

	ready := fmt.tprintf("%s/ready", env.out)
	os.set_env("DECKHAND_CODEX_CMD", fmt.tprintf("stty raw -echo; : > '%s'; exec cat > '%s'", ready, env.stdinf))
	_, _, tab := cx_codex_session(t, env.root, "enter")
	cx_paste_mode(tab)
	for _ in 0 ..< 2000 {
		if os.exists(ready) do break
		time.sleep(5 * time.Millisecond)
	}
	testing.expect(t, os.exists(ready))
	enters :: proc(s: string) -> int {return strings.count(s, "\r")}

	cx_osc(tab, .Idle)
	for c in ([]struct {text: string, interrupt: int, want: int, hit: Hit}{
		{"first", 1, 0, .Working_Drops},
		{"second", 2, 0, .Submitted_Cancels},
		{"third", 0, 1, .Unchanged_Sends},
	}) {
		core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "idle"}, CX_SCRIPT)
		cx_osc(tab, .Idle)
		testing.expect(t, core.run_command(core.Claude_Prompt{tab_id = tab, text = c.text}, CX_CONTROL).ok)
		core.claude_tick()
		testing.expect(t, strings.contains(cx_wait_contains(env.stdinf, c.text, tick = false), c.text))
		if c.interrupt == 1 do cx_osc(tab, .Working)
		else if c.interrupt == 2 do core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "submitted"}, CX_SCRIPT)
		time.sleep(core.CLAUDE_ENTER_DELAY + 20 * time.Millisecond)
		core.claude_tick()
		if c.want > 0 do _ = cx_wait_contains(env.stdinf, "\r")
		testing.expect_value(t, enters(cx_read_after(env.stdinf, 60)), c.want)
		hits += {c.hit}
	}
	cx_check(t)
	testing.expect_value(t, hits, bit_set[Hit]{.Working_Drops, .Submitted_Cancels, .Unchanged_Sends})
}

// ---- 6. Plain mode, too-old/missing, status bars & exit-127 / shell-env recheck ----

@(test)
codex_plain_status_bars_and_recheck :: proc(t: ^testing.T) {
	env, alloc := cx_begin(t, version = "0.156.0")
	context.allocator = alloc
	Hit :: enum {Too_Old_Missing, Plain_Vs_Modern, Status_Bars, Recheck_127}
	hits: bit_set[Hit]

	// 1. Too old (< 0.157) & missing probe
	pid_old := core.run_command(core.Add_Project{cwd = cx_mkdir(env.root, "old")}, CX_UI).created_id
	r := core.run_command(core.New_Claude_Session{project_id = pid_old, harness = .Codex}, CX_UI)
	testing.expect(t, r.error == fmt.tprintf("Codex 0.156.0 is older than %s: update it with `npm install -g @openai/codex@latest`", core.CODEX_PLAIN_MIN_VERSION) && len(state.open_sessions) == 0, r.error)
	core.harness_installed_probe[.Codex] = proc() -> bool {return false}
	testing.expect_value(t, core.run_command(core.New_Claude_Session{project_id = pid_old, harness = .Codex}, CX_SCRIPT).error, core.CODEX_MISSING)
	testing.expect_value(t, core.codex_label("New Codex tab"), "New Codex tab — Codex not installed")
	core.harness_installed_probe[.Codex] = nil
	hits += {.Too_Old_Missing}

	// 2. Socket running: modern (0.167.2) gets hooks+token vs plain (0.160.0) gets plain argv & no token
	os.set_env("DECKHAND_CODEX_BIN", cx_fake_install(cx_mkdir(env.root, "bin-new"), "0.167.2"))
	os.set_env("DECKHAND_RUNTIME_DIR", cx_mkdir(env.root, "rt"))
	rdir, rok := core.sock_runtime_dir(context.temp_allocator)
	testing.expect(t, rok && core.socket_start(rdir))
	defer core.socket_stop(proc() {core.inbox_drain()})

	newer := cx_mkdir(env.root, "newer")
	os.set_env("DECKHAND_CODEX_CMD", cx_capture_cmd(fmt.tprintf("%s/args", newer), fmt.tprintf("%s/env", newer)))
	np := core.run_command(core.Add_Project{cwd = newer}, CX_UI).created_id
	testing.expect(t, core.run_command(core.New_Claude_Session{project_id = np, harness = .Codex}, CX_UI).ok)
	testing.expect(t, strings.contains(cx_wait_file(fmt.tprintf("%s/args", newer)), "hooks.SessionStart") && strings.contains(cx_wait_file(fmt.tprintf("%s/env", newer)), "DECKHAND_CLAUDE_TOKEN="))

	os.set_env("DECKHAND_CODEX_BIN", cx_fake_install(cx_mkdir(env.root, "bin-old"), "0.160.0"))
	pdir := cx_mkdir(env.root, "plain")
	os.set_env("DECKHAND_CODEX_CMD", cx_capture_cmd(fmt.tprintf("%s/args", pdir), fmt.tprintf("%s/env", pdir)))
	pp := core.run_command(core.Add_Project{cwd = pdir}, CX_UI).created_id
	pr := core.run_command(core.New_Claude_Session{project_id = pp, harness = .Codex}, CX_UI)
	ps := core.find_session(pr.created_id)
	if !testing.expect(t, pr.ok && ps != nil && len(ps.tabs) > 0) do return
	ptab := ps.tabs[0].id
	core.run_command(core.Focus_Session{session = ps.id}, CX_UI)
	testing.expect_value(t, cx_wait_file(fmt.tprintf("%s/args", pdir)), fmt.tprintf("--no-daemon\n-C\n%s\n", pdir))
	envs := cx_wait_file(fmt.tprintf("%s/env", pdir))
	for no in ([]string{"DECKHAND_CLAUDE_TOKEN", "DECKHAND_SOCKET", "PI_DESK_", "DECKHAND_CLAUDE_TAB"}) do testing.expectf(t, !strings.contains(envs, no), "%s", no)
	_, ptb, _ := core.agent_tab_of(ptab)
	testing.expect_value(t, core.codex_plain_version(ptab), "0.160.0")
	cx_check(t)
	msg := core.claude_status_message(ptb)
	testing.expect(t, strings.contains(msg, "Codex 0.160.0 is older than 0.163.0") && strings.contains(msg, "npm install -g @openai/codex@latest") && strings.contains(core.state_json(), `"codex_version_old":"0.160.0"`), msg)
	later := time.tick_add(time.tick_now(), core.CLAUDE_HOOKS_GRACE + time.Second)
	core.claude_status_tick(later)
	testing.expect(t, !core.claude_hooks_silent(ptb, later) && core.run_command(core.Claude_Prompt{tab_id = ptab, text = "hi"}, CX_CONTROL).error == core.CODEX_PLAIN_REFUSAL && core.codex_paste_refusal(ptb, "hi") == core.CODEX_PLAIN_REFUSAL)
	core.claude_status_dismiss(ptb)
	testing.expect_value(t, core.claude_status_message(ptb), "")
	hits += {.Plain_Vs_Modern}

	// 3. Status bars (Signed_Out, lazy idle not silent, Working+GRACE silent cleared by hook) & recheck
	os.set_env("DECKHAND_CODEX_BIN", cx_fake_install(cx_mkdir(env.root, "bin-bars"), "0.167.2"))
	os.set_env("DECKHAND_CODEX_CMD", "sleep 30")
	core.codex_login_set(.Signed_Out)
	_, _, btab := cx_codex_session(t, env.root, "bars")
	_, btb, _ := core.agent_tab_of(btab)
	core.claude_status_tick()
	testing.expect(t, core.claude_status_message(btb) == core.CODEX_SIGNED_OUT && !core.claude_hooks_silent(btb))
	cx_osc(btab, .Idle)
	core.claude_status_tick()
	testing.expect(t, core.claude_status_message(btb) == "" && core.codex_login_state() == .Unknown)
	core.codex_login_set(.Signed_In)
	later = time.tick_add(time.tick_now(), core.CLAUDE_HOOKS_GRACE + time.Second)
	core.claude_status_tick(later)
	testing.expect(t, !core.claude_hooks_silent(btb, later))
	cx_osc(btab, .Working)
	now := time.tick_now()
	core.claude_status_tick(now)
	later = time.tick_add(now, core.CLAUDE_HOOKS_GRACE + time.Second)
	testing.expect(t, core.claude_hooks_silent(btb, later) && core.claude_status_message(btb, later) == core.CODEX_HOOKS_SILENT && !strings.contains(core.state_json(), "claude_version_old"))
	core.run_command(core.Claude_Turn_Report{tab_id = btab, state = "submitted"}, CX_SCRIPT)
	testing.expect(t, !core.claude_hooks_silent(btb, later) && core.claude_status_message(btb, later) == "")
	hits += {.Status_Bars}

	core.harness_found[.Claude], core.harness_found[.Codex] = .Yes, .Yes
	core.run_command(core.Tab_Exited{tab_id = btab, exit = {known = true, code = 127}}, CX_INTERNAL)
	testing.expect(t, core.harness_found[.Codex] == .Unknown && core.harness_found[.Claude] == .Yes)
	core.harness_found[.Codex] = .No
	core.run_command(core.Refresh_Shell_Env_Done{ok = false}, CX_INTERNAL)
	testing.expect_value(t, core.harness_found[.Codex], core.Claude_Found.Unknown)
	cx_check(t)
	hits += {.Recheck_127}
	testing.expect_value(t, hits, bit_set[Hit]{.Too_Old_Missing, .Plain_Vs_Modern, .Status_Bars, .Recheck_127})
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

// ---- 8. Codex credential guard & multi-account lifecycle/env/discovery ----

@(test)
codex_accounts_guard_env_and_discovery :: proc(t: ^testing.T) {
	env, alloc := cx_begin(t)
	context.allocator = alloc
	Hit :: enum {Default_Guard, Home_As_Codex, Acct_Guard_Matrix, Profile_Env, Found_Resume, Removed_Flow}
	hits: bit_set[Hit]

	// 1. Default ~/.codex guard + hardlink + CODEX_HOME == HOME
	os.make_directory_all(fmt.tprintf("%s/.codex/sessions/2026/11/12", env.home))
	cx_write(fmt.tprintf("%s/.codex/auth.json", env.home), "{}")
	for p in ([]string{"/.codex/auth.json", "/.codex/sessions/2026/11/12/rollout-x.jsonl", "/.codex/history.jsonl", "/.codex/state_5.sqlite", "/.codex/log/codex-tui.log", "/.codex/plugins/cache/x.json", "/.codex/hooks.json/x", "/proj/.codex/auth.json"}) {
		testing.expectf(t, core.settings_credential(strings.concatenate({env.home, p}, context.temp_allocator)), "%s refused", p)
	}
	for p in ([]string{"/.codex/config.toml", "/.codex/AGENTS.md", "/.codex/prompts/x.md", "/.codex/hooks.json", "/.codex/hooks/pre.sh", "/proj/.codex/config.toml", "/proj/notes.md"}) {
		testing.expectf(t, !core.settings_credential(strings.concatenate({env.home, p}, context.temp_allocator)), "%s allowed", p)
	}
	link := fmt.tprintf("%s/innocent.json", env.home)
	posix.link(strings.clone_to_cstring(fmt.tprintf("%s/.codex/auth.json", env.home), context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator))
	testing.expect(t, core.settings_credential(link, core.credential_ids()))
	hits += {.Default_Guard}

	os.set_env("CODEX_HOME", env.home)
	cx_write(fmt.tprintf("%s/auth.json", env.home), "{}")
	link2 := fmt.tprintf("%s/innocent2.json", env.home)
	posix.link(strings.clone_to_cstring(fmt.tprintf("%s/auth.json", env.home), context.temp_allocator), strings.clone_to_cstring(link2, context.temp_allocator))
	testing.expect(t, core.settings_credential(fmt.tprintf("%s/auth.json", env.home)) && !core.settings_credential(fmt.tprintf("%s/proj/notes.md", env.home)) && core.settings_credential(link2, core.credential_ids()))
	os.unset_env("CODEX_HOME")
	hits += {.Home_As_Codex}

	// 2. Added Work account guard, refused dirs, cross-harness exclusion & nested outer CODEX_HOME
	cx_write(fmt.tprintf("%s/.profile", env.home), "CODEX_HOME=/wrong; export CODEX_HOME\n")
	work := fmt.tprintf("%s/.codex-work", env.home)
	os.make_directory_all(fmt.tprintf("%s/sessions/2026/11/12", work))
	cx_write(fmt.tprintf("%s/auth.json", work), "{}")
	testing.expect(t, core.run_command(core.Add_Claude_Account{dir = work, harness = .Codex}, CX_UI).ok)
	core.codex_login_set(.Signed_In, work)
	when ODIN_TEST do testing.expect_value(t, core.claude_accounts_check(core.claude_accounts(.Codex), .Codex), "")
	testing.expect(t, core.settings_credential(fmt.tprintf("%s/auth.json", work)) && core.settings_credential(fmt.tprintf("%s/sessions/2026/11/12/rollout-x.jsonl", work)) && !core.settings_credential(fmt.tprintf("%s/config.toml", work)))
	wlink := fmt.tprintf("%s/w-innocent.json", env.home)
	posix.link(strings.clone_to_cstring(fmt.tprintf("%s/auth.json", work), context.temp_allocator), strings.clone_to_cstring(wlink, context.temp_allocator))
	testing.expect(t, core.settings_credential(wlink, core.credential_ids()))
	for d in ([]string{env.home, "/", fmt.tprintf("%s/sub", work), fmt.tprintf("%s/.codex", env.home)}) {
		if d != "/" do os.make_directory_all(d)
		testing.expect(t, !core.run_command(core.Add_Claude_Account{dir = d, harness = .Codex}, CX_UI).ok)
	}
	testing.expect(t, !core.run_command(core.Add_Project{cwd = fmt.tprintf("%s/sub", work)}, CX_UI).ok)
	cw := fmt.tprintf("%s/.claude-work", env.home)
	os.make_directory_all(cw)
	testing.expect(t, core.run_command(core.Add_Claude_Account{dir = cw, harness = .Claude}, CX_UI).ok && !core.run_command(core.Add_Claude_Account{dir = cw, harness = .Codex}, CX_UI).ok && !core.run_command(core.Add_Claude_Account{dir = work, harness = .Claude}, CX_UI).ok)
	clear(&state.settings.claude_accounts)
	outer := fmt.tprintf("%s/outer", env.home)
	inner := fmt.tprintf("%s/skills/b", outer)
	os.make_directory_all(fmt.tprintf("%s/sessions", inner))
	testing.expect(t, core.run_command(core.Add_Claude_Account{dir = inner, harness = .Codex}, CX_UI).ok)
	os.set_env("CODEX_HOME", outer)
	testing.expect(t, core.settings_credential(fmt.tprintf("%s/sessions/x.jsonl", inner)) && !core.settings_credential(fmt.tprintf("%s/skills/notes.md", outer)))
	os.unset_env("CODEX_HOME")
	testing.expect(t, core.run_command(core.Remove_Claude_Account{account = inner, harness = .Codex}, CX_UI).ok)
	hits += {.Acct_Guard_Matrix}

	// 3. Account env override vs default .profile, caller restriction, discovery & resume
	os.set_env("DECKHAND_CODEX_CMD", cx_capture_cmd(env.argf, env.envf))
	pdir := cx_mkdir(env.root, "acct-proj")
	pid := core.run_command(core.Add_Project{cwd = pdir}, CX_UI).created_id
	testing.expect(t, strings.contains(core.state_json(), fmt.tprintf(`"codex_accounts":[{{"label":"Codex","dir":"%s/.codex"`, env.home)))
	r := core.run_command(core.New_Claude_Session{project_id = pid, harness = .Codex, account = "Work"}, CX_UI)
	e := cx_wait_file(env.envf)
	testing.expect(t, r.ok && strings.contains(e, fmt.tprintf("\nCODEX_HOME=%s\n", work)) && !strings.contains(e, "DECKHAND_CODEX_ACCOUNT"), e)
	s := core.find_session(r.created_id)
	sid := "01a1d0d6-5353-7ff3-9308-ff91070ad5a1"
	core.run_command(core.Claude_Session_Report{tab_id = s.tabs[0].id, session_id = sid}, CX_SCRIPT)
	os.remove(env.envf)
	r2 := core.run_command(core.New_Claude_Session{project_id = pid, harness = .Codex, account = "Codex"}, CX_UI)
	e = cx_wait_file(env.envf)
	testing.expect(t, r2.ok && strings.contains(e, "\nCODEX_HOME=/wrong\n") && !strings.contains(e, work), e)
	other := cx_mkdir(env.root, "acct-other")
	hr := core.run_command(core.New_Claude_Session{project_id = pid, harness = .Codex, account = other}, CX_HUB)
	testing.expect(t, !core.run_command(core.New_Claude_Session{project_id = pid, harness = .Codex, account = other}, CX_CONTROL).ok && !hr.ok && strings.contains(hr.error, "no such Codex account") && !core.run_command(core.New_Claude_Tab{session = r2.created_id, harness = .Codex, account = "nope"}, CX_CONTROL).ok)
	hits += {.Profile_Env}

	fid := "01a1d0d6-5353-7ff3-9308-ff91070ad5b1"
	cx_rollout(work, "2026/11/12", fid, pdir, `"cli"`)
	cx_disk_show(pid)
	found_row := false
	for f in state.claude_disk do if f.listed && f.id == fid && f.account == work do found_row = true
	testing.expect(t, found_row)
	os.remove(env.envf)
	os.remove(env.argf)
	testing.expect(t, core.run_command(core.Open_Session_Cmd{project_id = pid, pi_session_id = fid}, CX_UI).ok)
	testing.expect(t, strings.contains(cx_wait_file(env.envf), fmt.tprintf("\nCODEX_HOME=%s\n", work)) && strings.has_prefix(cx_wait_file(env.argf), fmt.tprintf("resume\n%s\n", fid)))
	hits += {.Found_Resume}

	// 4. Close & resume under Work; transition codex_account_last from ~/.codex -> work to force UAF write site
	core.run_command(core.Close_Session{session = r.created_id}, CX_INTERNAL)
	delete(state.settings.codex_account_last, runtime.heap_allocator())
	state.settings.codex_account_last = strings.clone(core.codex_home(), runtime.heap_allocator())
	os.remove(env.envf)
	rr := core.run_command(core.Claude_Resume{claude_session_id = sid}, CX_UI)
	testing.expect(t, rr.ok && strings.contains(cx_wait_file(env.envf), fmt.tprintf("\nCODEX_HOME=%s\n", work)))
	testing.expect_value(t, state.settings.codex_account_last, work)
	if rs, _, _ := core.find_tab(rr.created_id); rs != nil do core.run_command(core.Close_Session{session = rs.id}, CX_INTERNAL)
	testing.expect(t, core.run_command(core.Remove_Claude_Account{account = "Work", harness = .Codex}, CX_UI).ok)
	gr := core.run_command(core.Claude_Resume{claude_session_id = sid}, CX_UI)
	testing.expect(t, !gr.ok && strings.contains(gr.error, "Codex accounts") && core.settings_credential(fmt.tprintf("%s/auth.json", work)))
	empty := fmt.tprintf("%s/.codex-empty", env.home)
	os.make_directory_all(empty)
	testing.expect(t, core.run_command(core.Add_Claude_Account{dir = empty, harness = .Codex}, CX_UI).ok && core.settings_credential(fmt.tprintf("%s/notes.md", empty)))
	testing.expect(t, core.run_command(core.Remove_Claude_Account{account = empty, harness = .Codex}, CX_UI).ok && !core.settings_credential(fmt.tprintf("%s/notes.md", empty)))
	when ODIN_TEST do testing.expect_value(t, core.claude_accounts_check(core.claude_accounts(.Codex), .Codex), "")
	cx_check(t)
	hits += {.Removed_Flow}
	testing.expect_value(t, hits, bit_set[Hit]{.Default_Guard, .Home_As_Codex, .Acct_Guard_Matrix, .Profile_Env, .Found_Resume, .Removed_Flow})
}

// ---- 9. Atomic disk cache persistence, corrupt recovery, lister & no-caps bounds (#531) ----

@(test)
codex_disk_cache_saved :: proc(t: ^testing.T) {
	env, alloc := cx_begin(t)
	context.allocator = alloc
	Hit :: enum {Saved_0600, Warm_Zero, Delta_Prune, Corrupt_Ok, No_Caps, Dir_Cap, Row_Cap}
	hits: bit_set[Hit]

	chome := cx_mkdir(env.root, "saved")
	dir := cx_mkdir(env.root, "saved-proj")
	data := cx_mkdir(env.root, "saved-data")
	core.tk_env(t, "CODEX_HOME", chome)
	core.codex_disk_cache_at(data)
	a := cx_rollout(chome, "2026/11/10", cx_id(1), dir, `"cli"`)
	b := cx_rollout(chome, "2026/11/11", cx_id(2), dir, `"vscode"`)
	c := cx_rollout(chome, "2026/11/12", cx_id(3), dir, `"exec"`)
	// #531 race fix: rollouts and cache path prepared BEFORE Add_Project starts scans.
	pid := core.run_command(core.Add_Project{cwd = dir}, CX_UI).created_id
	cx_disk_show(pid)
	testing.expect_value(t, len(cx_found()), 2)
	file := fmt.tprintf("%s/codex-sessions.tsv", data)
	st: posix.stat_t
	testing.expect(t, posix.stat(strings.clone_to_cstring(file, context.temp_allocator), &st) == .OK && st.st_mode & {.IRGRP, .IWGRP, .IXGRP, .IROTH, .IWOTH, .IXOTH} == {})
	text, _ := os.read_entire_file(file, context.temp_allocator)
	testing.expect(t, strings.has_prefix(string(text), "deckhand codex sessions 1\n") && strings.count(string(text), "\n") == 4)
	cx_check(t)
	hits += {.Saved_0600}

	// Relaunch: 0 rollout bytes read
	cx_cache_clear()
	core.codex_disk_gap = 0
	core.codex_disk_cache_at(data)
	before := core.claude_disk_bytes_read
	cx_disk_show(pid)
	testing.expect(t, core.claude_disk_bytes_read == before && len(cx_found()) == 2)
	hits += {.Warm_Zero}

	// Incremental delta & vanished prune
	os.remove(c)
	cx_write(b, fmt.tprintf(`{{"type":"session_meta","payload":{{"id":"%s","cwd":"%s","source":"exec"}}}}`+"\n", cx_id(2), dir))
	cx_rollout(chome, "2026/11/13", cx_id(4), dir, `"cli"`)
	before = core.claude_disk_bytes_read
	cx_disk_show(pid)
	found := cx_found()
	testing.expect(t, len(found) == 2 && cx_id(1) in found && cx_id(4) in found && core.claude_disk_bytes_read > before && core.claude_disk_bytes_read - before < 1000)
	text, _ = os.read_entire_file(file, context.temp_allocator)
	testing.expect(t, !strings.contains(string(text), c) && strings.contains(string(text), a))
	hits += {.Delta_Prune}

	// Corrupt/foreign/truncated cache ignored cleanly
	for junk in ([]string{"garbage\x00\xff\n\t\t\t", "deckhand codex sessions 1\n1\t2\n\t\t\t\t\t\t\t\nx\ty\tz\tcli\tid\t/a\t/b\t/c\n", "deckhand codex sessions 99\n", ""}) {
		cx_write(file, junk)
		cx_cache_clear()
		core.codex_disk_gap = 0
		core.codex_disk_cache_at(data)
		cx_disk_show(pid)
		testing.expect_value(t, len(cx_found()), 2)
		cx_check(t)
		hits += {.Corrupt_Ok}
	}

	// Row cap (<= 16 KB, 8 fields) & per-folder lister cap
	rfile := fmt.tprintf("%s/rows.tsv", env.out)
	row :: proc(path: string) -> string {return fmt.tprintf("10\t20\t30\tcli\t%s\t/acct\t/cwd\t%s\n", cx_id(7), path)}
	cx_write(rfile, strings.concatenate({"deckhand codex sessions 1\n", row("/ok/path"), row(strings.concatenate({"/", strings.repeat("a", 20_000, context.temp_allocator)}, context.temp_allocator)), strings.repeat("\t", 100_000, context.temp_allocator), "\n"}, context.temp_allocator))
	when core.TEST_HOOKS {
		testing.expect_value(t, core.codex_disk_cache_rows(rfile), 1)
		hits += {.Row_Cap}
	}

	bhome := cx_mkdir(env.root, "bounded")
	core.codex_disk_dir_entries_max = 50
	cx_rollout(bhome, "2026/11/12", cx_id(1), "/x", `"cli"`)
	for i in 0 ..< 300 {
		cx_write(fmt.tprintf("%s/sessions/2026/11/12/junk-%d", bhome, i), "")
		os.make_directory_all(fmt.tprintf("%s/sessions/2026/%d", bhome, 100 + i))
	}
	seen0 := core.codex_disk_entries_seen
	_ = core.disk_files(.Codex, {{account = bhome, root = fmt.tprintf("%s/sessions", bhome)}})
	testing.expect(t, core.codex_disk_entries_seen - seen0 < 600)
	core.codex_disk_dir_entries_max = 20_000
	hits += {.Dir_Cap}

	// No artificial day/file cap: 70 days + 450 in one day
	nc := cx_mkdir(env.root, "nocaps")
	nd := cx_mkdir(env.root, "nocaps-proj")
	core.tk_env(t, "CODEX_HOME", nc)
	cx_cache_clear()
	for d in 0 ..< 70 do cx_rollout(nc, fmt.tprintf("2026/%02d/%02d", 1 + d / 28, 1 + d % 28), cx_id(1000 + d), d == 0 ? nd : "/elsewhere", `"cli"`)
	for i in 0 ..< 450 do cx_rollout(nc, "2026/10/01", cx_id(i), i == 0 ? nd : "/elsewhere", `"cli"`)
	npid := core.run_command(core.Add_Project{cwd = nd}, CX_UI).created_id
	cx_disk_show(npid)
	nf := cx_found()
	testing.expect(t, cx_id(1000) in nf && cx_id(0) in nf && len(nf) == 2)
	cx_check(t)
	hits += {.No_Caps}
	want_hits := bit_set[Hit]{.Saved_0600, .Warm_Zero, .Delta_Prune, .Corrupt_Ok, .No_Caps, .Dir_Cap}
	when core.TEST_HOOKS do want_hits += {.Row_Cap}
	testing.expect_value(t, hits, want_hits)
}

// ---- 10. Rollout filtering, titles, unreadable retry, Codex-only projects & Desktop chats ----

@(test)
codex_disk_discovery_projects_and_chats :: proc(t: ^testing.T) {
	env, alloc := cx_begin(t)
	context.allocator = alloc
	Hit :: enum {Cwd_Guard, Source_Titles_Retry, Projects_Cache, Desktop_Chats_Refile}
	hits: bit_set[Hit]

	// 1. Long / NUL cwd skipped by codex_first_line
	ldir := cx_mkdir(env.root, "longcwd")
	lid := "01a1d0d6-5353-7ff3-9308-ff91070ad536"
	for c in ([]string{strings.concatenate({"/a", strings.repeat("/a", 20_000, context.temp_allocator)}, context.temp_allocator), "/tmp/x\\u0000y", "/tmp/ok"}) {
		p := fmt.tprintf("%s/rollout-2026-11-12T10-00-00-%s.jsonl", ldir, lid)
		cx_write(p, fmt.tprintf(`{{"type":"session_meta","payload":{{"id":"%s","cwd":"%s","source":"cli"}}}}`+"\n", lid, c))
		cwd, src, skip, _ := core.codex_first_line(p)
		testing.expect(t, skip == (c != "/tmp/ok") && (skip || (cwd == "/tmp/ok" && src == "cli")))
		hits += {.Cwd_Guard}
	}

	// 2. Source filter (8 sources), mismatch, dedup, titles (clean/cap/reload/read-only), chmod 0 retry, resume
	chome := cx_mkdir(env.root, "chome")
	cdata := cx_mkdir(env.root, "cdata")
	core.tk_env(t, "CODEX_HOME", chome)
	core.codex_disk_cache_at(cdata)
	dir := cx_mkdir(env.root, "disk-proj")
	for s, i in ([]string{`"cli"`, `"vscode"`, `"exec"`, `{"subagent":"review"}`, `"mcp"`, `"CLI"`, `""`, `7`}) do cx_rollout(chome, "2026/11/12", cx_id(10 + i), dir, s)
	cx_rollout(chome, "2026/11/12", cx_id(20), dir, `"cli"`, meta_id = cx_id(21))
	cx_rollout(chome, "2026/11/12", cx_id(21), "/elsewhere", `"cli"`)
	cx_rollout(chome, "2026/11/12", cx_id(22), dir, `"cli"`)
	cx_rollout(chome, "2026/11/12", cx_id(23), dir, `"cli"`)
	cx_rollout(chome, "2026/11/12", cx_id(24), dir, `"cli"`)
	unr := cx_rollout(chome, "2026/11/12", cx_id(25), dir, `"cli"`)
	cunr := strings.clone_to_cstring(unr, context.temp_allocator)
	posix.chmod(cunr, {})
	defer posix.chmod(cunr, {.IRUSR, .IWUSR})
	index := fmt.tprintf("%s/session_index.jsonl", chome)
	iline :: proc(id, name: string) -> string {return fmt.tprintf(`{{"id":"%s","thread_name":"%s","updated_at":"2026-11-12T10:00:00.000Z"}}`+"\n", id, name)}
	t1 := strings.concatenate({iline(cx_id(10), "First"), iline(cx_id(10), "Renamed"), iline(cx_id(11), `Two\u0007\nlines‮ here`), iline(cx_id(23), strings.repeat("x", 40_000, context.temp_allocator)), "not json\n", iline(cx_id(99), "not listed")}, context.temp_allocator)
	cx_write(index, t1)
	core.run_command(core.Claude_Restore_History{records = {{id = cx_id(22), cwd = dir, project = dir, title = "mine", used = 1, harness = .Codex}}}, CX_INTERNAL)
	pid := core.run_command(core.Add_Project{cwd = dir}, CX_UI).created_id
	cx_disk_show(pid)
	f := cx_found()
	testing.expect(t, len(f) == 4 && f[cx_id(10)] == "Renamed" && f[cx_id(11)] == "Two  lines here" && f[cx_id(23)] == "" && f[cx_id(24)] == "" && !(cx_id(25) in f))
	testing.expect(t, strings.contains(core.state_json(), `"harness":"codex","found":true`))
	t2_text := strings.concatenate({t1, iline(cx_id(24), "Four")}, context.temp_allocator)
	cx_write(index, t2_text)
	t2 := posix.time_t(time.now()._nsec / 1e9 + 2)
	tv := [2]posix.timeval{{tv_sec = t2}, {tv_sec = t2}}
	posix.utimes(strings.clone_to_cstring(index, context.temp_allocator), &tv)
	posix.chmod(cunr, {.IRUSR, .IWUSR})
	cx_disk_show(pid)
	f = cx_found()
	got_idx, _ := os.read_entire_file(index, context.temp_allocator)
	testing.expect(t, f[cx_id(24)] == "Four" && cx_id(25) in f && string(got_idx) == t2_text)
	os.set_env("DECKHAND_CODEX_CMD", cx_capture_cmd(env.argf))
	testing.expect(t, core.run_command(core.Open_Session_Cmd{project_id = pid, pi_session_id = cx_id(10)}, CX_UI).ok)
	testing.expect(t, strings.has_prefix(cx_wait_file(env.argf), fmt.tprintf("resume\n%s\n--no-daemon\n-C\n", cx_id(10))))
	rec10, _ := core.agent_record(cx_id(10))
	testing.expect(t, rec10 != nil && rec10.harness == .Codex && rec10.title == "Renamed")
	cx_check(t)
	hits += {.Source_Titles_Retry}

	// 3. Codex-only projects: launch 0-byte, rescan_now 0-inline, trailing slash, HOME/link excluded, pi merge, relaunch 0-byte, removal drops
	pcli, pide, pex, psub := cx_mkdir(env.root, "p-cli"), cx_mkdir(env.root, "p-ide"), cx_mkdir(env.root, "p-exec"), cx_mkdir(env.root, "p-sub")
	hlink := fmt.tprintf("%s/homelink", cx_mkdir(env.root, "hlinks"))
	posix.symlink(strings.clone_to_cstring(env.home, context.temp_allocator), strings.clone_to_cstring(hlink, context.temp_allocator))
	cli_path := cx_rollout(chome, "2026/11/13", cx_id(31), pcli, `"cli"`)
	cx_rollout(chome, "2026/11/13", cx_id(32), strings.concatenate({pide, "/"}, context.temp_allocator), `"vscode"`)
	cx_rollout(chome, "2026/11/13", cx_id(33), pex, `"exec"`)
	cx_rollout(chome, "2026/11/13", cx_id(34), psub, `{"subagent":"review"}`)
	cx_rollout(chome, "2026/11/13", cx_id(35), env.home, `"cli"`)
	cx_rollout(chome, "2026/11/13", cx_id(36), hlink, `"cli"`)
	cx_cache_clear()
	core.codex_disk_cache_at(cdata)
	b0 := sync.atomic_load(&core.claude_disk_bytes_read)
	core.rescan_now(claude = false)
	core.claude_disk_wait()
	testing.expect(t, sync.atomic_load(&core.claude_disk_bytes_read) == b0 && core.project_by_cwd(pcli) == nil && core.claude_startup_rescan_due())
	inl := core.codex_disk_passes_inline
	core.rescan_now()
	testing.expect_value(t, core.codex_disk_passes_inline, inl)
	core.claude_disk_wait()
	b0 = sync.atomic_load(&core.claude_disk_bytes_read)
	cx_rescan()
	testing.expect(t, sync.atomic_load(&core.claude_disk_bytes_read) == b0 && core.project_by_cwd(pcli) != nil && core.project_by_cwd(pide) != nil && core.project_by_cwd(pex) == nil && core.project_by_cwd(psub) == nil && core.project_by_cwd(env.home) == nil && core.project_by_cwd(hlink) == nil)
	testing.expect(t, core.project_by_cwd(pcli).claude && core.project_by_cwd(pcli).dir == "")
	cx_disk_show(core.project_by_cwd(pide).id)
	testing.expect(t, cx_id(32) in cx_found())
	projs := make([dynamic]core.Project, context.temp_allocator)
	append(&projs, core.Project{cwd = pcli, dir = "/pi/store"})
	core.claude_scan_prepare()
	core.claude_scan_projects(&projs)
	n_cli := 0
	for p in projs do if p.cwd == pcli do n_cli += 1
	testing.expect(t, n_cli == 1 && !projs[0].claude)
	cx_cache_clear()
	core.codex_disk_cache_at(cdata)
	b0 = sync.atomic_load(&core.claude_disk_bytes_read)
	cx_rescan()
	testing.expect(t, sync.atomic_load(&core.claude_disk_bytes_read) == b0 && core.project_by_cwd(pide) != nil)
	os.remove(cli_path)
	cx_rescan()
	testing.expect(t, core.project_by_cwd(pcli) == nil && core.project_by_cwd(pide) != nil)
	hits += {.Projects_Cache}

	// 4. Codex Desktop chats (~/Documents/Codex/<date>/<slug>) & 0.7.0 refiling + deleted-folder refusal
	croot := fmt.tprintf("%s/Documents/Codex", env.home)
	chat, mine, old_chat, open_chat := fmt.tprintf("%s/2026-11-16/chat-a", croot), fmt.tprintf("%s/2026-11-15/mine", croot), fmt.tprintf("%s/2026-11-16/old", croot), fmt.tprintf("%s/2026-11-16/open", croot)
	for d in ([]string{chat, mine, old_chat, open_chat}) do os.make_directory_all(d)
	clink := fmt.tprintf("%s/2026-11-13/link", croot)
	os.make_directory_all(fmt.tprintf("%s/2026-11-13", croot))
	posix.symlink(strings.clone_to_cstring(mine, context.temp_allocator), strings.clone_to_cstring(clink, context.temp_allocator))
	cx_rollout(chome, "2026/11/16", cx_id(41), chat, `"vscode"`)
	cx_rollout(chome, "2026/11/15", cx_id(42), mine, `"vscode"`)
	cx_rollout(chome, "2026/11/14", cx_id(43), croot, `"vscode"`)
	cx_rollout(chome, "2026/11/13", cx_id(44), clink, `"vscode"`)
	cx_rollout(chome, "2026/11/16", cx_id(45), old_chat, `"vscode"`)
	cx_rollout(chome, "2026/11/14", cx_id(46), open_chat, `"vscode"`)
	cx_write(index, iline(cx_id(41), "We had a chat"))
	t3 := posix.time_t(time.now()._nsec / 1e9 + 4)
	tv3 := [2]posix.timeval{{tv_sec = t3}, {tv_sec = t3}}
	posix.utimes(strings.clone_to_cstring(index, context.temp_allocator), &tv3)
	mpid := core.run_command(core.Add_Project{cwd = mine}, CX_UI).created_id
	append(&state.projects, core.Project{id = core.new_id(), cwd = strings.clone(open_chat), label = strings.clone("open"), claude = true})
	core.run_command(core.Claude_Restore_History{records = {
		{id = cx_id(45), cwd = old_chat, project = old_chat, title = "old", used = 1, harness = .Codex},
		{id = cx_id(42), cwd = mine, project = mine, title = "mine", used = 1, harness = .Codex},
		{id = cx_id(46), cwd = open_chat, project = open_chat, title = "open", used = 1, harness = .Codex},
	}}, CX_INTERNAL)
	ro := core.run_command(core.Claude_Resume{claude_session_id = cx_id(46)}, CX_UI)
	testing.expect(t, ro.ok)
	cx_rescan()
	cx_disk_show(mpid)
	chats := core.chats_project()
	if !testing.expect(t, chats != nil) do return
	testing.expect(t, core.project_by_cwd(chat) == nil && core.project_by_cwd(old_chat) == nil && core.project_by_cwd(mine) != nil && core.project_by_cwd(croot) != nil && core.project_by_cwd(open_chat) != nil)
	in_dc := make(map[string]string, context.temp_allocator)
	for x in state.claude_disk_chats do if x.listed && x.harness == .Codex do in_dc[x.id] = x.title
	testing.expect(t, in_dc[cx_id(41)] == "We had a chat" && cx_id(44) in in_dc && !(cx_id(44) in cx_found()) && !(cx_id(42) in in_dc) && !(cx_id(43) in in_dc))
	in_cr :: proc(id: string) -> bool {
		for s in core.sessions_with_new(.Chats, state.chats[:]) do if s.id == id do return true
		return false
	}
	testing.expect(t, in_cr(cx_id(45)) && !in_cr(cx_id(46)))
	if rs, _, _ := core.find_tab(ro.created_id); rs != nil do core.run_command(core.Close_Session{session = rs.id}, CX_INTERNAL)
	cx_rescan()
	core.claude_disk_wait()
	testing.expect(t, core.project_by_cwd(open_chat) == nil && in_cr(cx_id(46)))
	chats = core.chats_project()
	if !testing.expect(t, chats != nil) do return
	os.remove(env.argf)
	rc := core.run_command(core.Open_Session_Cmd{project_id = chats.id, pi_session_id = cx_id(41)}, CX_UI)
	want := fmt.tprintf("resume\n%s\n--no-daemon\n-C\n%s\n", cx_id(41), chat)
	testing.expect(t, rc.ok && strings.has_prefix(cx_wait_file(env.argf), want))
	core.run_command(core.Close_Session{session = rc.created_id}, CX_INTERNAL)
	os.remove(env.argf)
	rr := core.run_command(core.Claude_Resume{claude_session_id = cx_id(41)}, CX_UI)
	testing.expect(t, rr.ok && strings.has_prefix(cx_wait_file(env.argf), want))
	core.run_command(core.Tab_Exited{tab_id = rr.created_id, exit = {known = true, code = 1}}, CX_INTERNAL)
	os.remove(env.argf)
	testing.expect(t, os.remove(chat) == nil)
	testing.expect_value(t, core.run_command(core.Claude_Restart{tab_id = rr.created_id}, CX_UI).error, "the chat's folder is gone")
	if rs, _, _ := core.find_tab(rr.created_id); rs != nil do core.run_command(core.Close_Session{session = rs.id}, CX_INTERNAL)
	testing.expect_value(t, core.run_command(core.Claude_Resume{claude_session_id = cx_id(41)}, CX_UI).error, "the chat's folder is gone")
	os.make_directory_all(chats.cwd)
	rs := core.run_command(core.Restore_Session{project_id = chats.id, pi_session_id = cx_id(41), agent = .Claude, tabs = {{kind = .Claude, claude_id = cx_id(41), harness = .Codex, cwd = chat}}}, CX_INTERNAL)
	core.run_command(core.Focus_Session{session = rs.created_id}, CX_UI)
	time.sleep(100 * time.Millisecond)
	testing.expect(t, core.find_session(rs.created_id).tabs[0].status == .Exited && !os.exists(env.argf))
	core.run_command(core.Close_Session{session = rs.created_id}, CX_INTERNAL)
	cx_check(t)
	hits += {.Desktop_Chats_Refile}
	testing.expect_value(t, hits, bit_set[Hit]{.Cwd_Guard, .Source_Titles_Retry, .Projects_Cache, .Desktop_Chats_Refile})
}

// ---- 11. Hot reload: classification, metamorphic digest, scope, mirrored tabs & restart ----

@(test)
codex_reload_matrix_and_restart :: proc(t: ^testing.T) {
	env, alloc := cx_begin(t)
	context.allocator = alloc
	Hit :: enum {Classify, Digest_Meta, Mirrored_Skip, Scope_SelfWrite, Fresh_Bar_Restart}
	hits: bit_set[Hit]

	home := cx_mkdir(env.root, "rhome")
	for d in ([]string{"prompts", "rules", "skills/s1", "sessions/2026/11/17", "hooks"}) do os.make_directory_all(fmt.tprintf("%s/%s", home, d))
	for f in ([]string{"config.toml", "AGENTS.md", "hooks.json", "auth.json", "session_index.jsonl", "history.jsonl", "skills/s1/SKILL.md", "prompts/p.md"}) do cx_write(fmt.tprintf("%s/%s", home, f), "x\n")
	core.tk_env(t, "CODEX_HOME", home)

	// 1. 16-row classification matrix + Claude isolation
	proj := cx_mkdir(env.root, "rproj")
	C :: core.Claude_File_Class
	for c in ([]struct {p: string, want: C}{
		{fmt.tprintf("%s/config.toml", home), .Restart}, {fmt.tprintf("%s/AGENTS.md", home), .Restart},
		{fmt.tprintf("%s/AGENTS.override.md", home), .Restart}, {fmt.tprintf("%s/hooks.json", home), .Restart},
		{fmt.tprintf("%s/prompts/p.md", home), .Restart}, {fmt.tprintf("%s/rules/default.rules", home), .Restart},
		{fmt.tprintf("%s/AGENTS.md", proj), .Restart}, {fmt.tprintf("%s/AGENTS.override.md", proj), .Restart},
		{fmt.tprintf("%s/skills/s1/SKILL.md", home), .Live}, {fmt.tprintf("%s/hooks/run.sh", home), .Ignored},
		{fmt.tprintf("%s/auth.json", home), .Ignored}, {fmt.tprintf("%s/session_index.jsonl", home), .Ignored},
		{fmt.tprintf("%s/history.jsonl", home), .Ignored}, {fmt.tprintf("%s/sessions/2026/11/17/rollout-x.jsonl", home), .Ignored},
		{fmt.tprintf("%s/config.toml", proj), .Ignored}, {"AGENTS.md", .Ignored},
	}) {
		testing.expectf(t, core.codex_file_class(c.p) == c.want, "%s", c.p)
		hits += {.Classify}
	}
	testing.expect_value(t, core.claude_file_class(fmt.tprintf("%s/config.toml", home)), C.Ignored)

	// 2. Metamorphic config.toml digest equivalence (self-writes == d0, user edits != d0, over-cap !=)
	cfg := fmt.tprintf("%s/config.toml", home)
	base := "approval_policy = \"on-request\"\n\n[mcp_servers.x]\ncommand = \"x\"\nargs = [\n  \"[projects]\",\n  \"b\",\n]\n"
	cx_write(cfg, base)
	d0, ok0 := core.codex_config_digest(cfg)
	testing.expect(t, ok0)
	same := []string {
		strings.concatenate({"model = \"o4\"\nmodel_reasoning_effort = \"high\"\n", base}, context.temp_allocator),
		strings.concatenate({base, "\n[projects.\"/w/app\"]\ntrust_level = \"trusted\"\n"}, context.temp_allocator),
		strings.concatenate({base, "\n[notice]\nhide_full_access_warning = true\n[notice.model_migrations]\na = \"b\"\n"}, context.temp_allocator),
		strings.concatenate({base, "\n[hooks.state.\"/h/config.toml:stop:0:0\"]\ntrusted_hash = \"sha256:x\"\n"}, context.temp_allocator),
		strings.concatenate({base, "\n[tui]\nscreen_reader_detection_done = true\n[tui.model_availability_nux]\n\"m\" = 1\n"}, context.temp_allocator),
		strings.concatenate({"# a comment\n", base, "\n"}, context.temp_allocator),
	}
	other := []string {
		strings.concatenate({"approval_policy = \"never\"\n", base[len("approval_policy = \"on-request\"\n"):]}, context.temp_allocator),
		strings.concatenate({base, "\n[profiles.p]\nsandbox_mode = \"read-only\"\n"}, context.temp_allocator),
		strings.concatenate({base, "\n[tui]\nnotifications = true\n"}, context.temp_allocator),
		strings.concatenate({base, "projects = { \"/w\" = { trust_level = \"trusted\" } }\n"}, context.temp_allocator),
		strings.concatenate({"notice.hide_full_access_warning = true\n", base}, context.temp_allocator),
		strings.concatenate({base[:len(base) - 2], "  \"c\",\n]\n"}, context.temp_allocator),
	}
	for s, i in same {
		cx_write(cfg, s)
		d, k := core.codex_config_digest(cfg)
		testing.expectf(t, k && d == d0, "self-write %d", i)
	}
	for s, i in other {
		cx_write(cfg, s)
		d, k := core.codex_config_digest(cfg)
		testing.expectf(t, k && d != d0, "user edit %d", i)
	}
	big := strings.concatenate({base, "# ", strings.repeat("x", core.CODEX_CONFIG_READ_MAX, context.temp_allocator), "\n"}, context.temp_allocator)
	cx_write(cfg, big)
	db, kb := core.codex_config_digest(cfg)
	cx_write(cfg, strings.concatenate({big, "\n"}, context.temp_allocator))
	db2, kb2 := core.codex_config_digest(cfg)
	testing.expect(t, kb && kb2 && db != db2)
	hits += {.Digest_Meta}

	// 3. Mirrored other-machine tabs excluded for Claude & Codex
	for h in ([2]core.Harness{.Claude, .Codex}) {
		clear(&state.open_sessions)
		rem := core.Open_Session{id = core.new_id(), machine = 3, cwd = strings.clone("/remote/p")}
		append(&rem.tabs, core.Tab{id = core.new_id(), kind = core.Agent_Tab{harness = h}, status = .Running, title = "r"})
		rem.tabs[0].reload.stale = true
		loc := core.Open_Session{id = core.new_id(), cwd = strings.clone("/local/p")}
		append(&loc.tabs, core.Tab{id = core.new_id(), kind = core.Agent_Tab{harness = h}, status = .Running, title = "m", machine = 4})
		loc.tabs[0].reload.stale = true
		append(&state.open_sessions, rem, loc)
		n := core.claude_reload_counts(false, h)
		testing.expect(t, len(core.running_harness(h)) == 0 && n.idle + n.busy + n.no_bridge + n.queued + n.reloading == 0)
		hits += {.Mirrored_Skip}
	}
	clear(&state.open_sessions)

	// 4. Git-repo AGENTS.md scope + self-write/rules quiet + fresh wording + confirmed Restart
	cx_write(cfg, base)
	repo := cx_mkdir(env.root, "repo")
	os.make_directory_all(fmt.tprintf("%s/.git", repo))
	sub := fmt.tprintf("%s/pkg/app", repo)
	os.make_directory_all(sub)
	os.set_env("DECKHAND_CODEX_CMD", cx_capture_cmd(env.argf, tail = "exec cat"))
	pid := core.run_command(core.Add_Project{cwd = sub}, CX_UI).created_id
	r := core.run_command(core.New_Claude_Session{project_id = pid, harness = .Codex}, CX_UI)
	tab := core.find_session(r.created_id).tabs[0].id
	// Fresh tab (no SessionStart yet) bar wording
	core.claude_reload_tick()
	core.run_command(core.Claude_Reload_Watch{paths = {"/x/config.toml"}, scopes = {""}, harness = .Codex})
	fmsg, fcan := core.claude_reload_message(false, .Codex)
	testing.expect(t, !fcan && !strings.contains(fmsg, "never reported") && strings.contains(fmsg, "no conversation yet"), fmsg)
	// Reset reload state cleanly before live polling assertions
	clear(&state.reload.codex.changed)
	state.reload.codex.dismissed = false
	_, tb, _ := core.agent_tab_of(tab)
	tb.reload.stale = false
	core.claude_reload_watch_reset()

	sid := "01a1d0d6-5353-7ff3-9308-ff91070ad531"
	core.run_command(core.Claude_Session_Report{tab_id = tab, session_id = sid, source = "startup"}, CX_SCRIPT)
	core.run_command(core.Claude_Turn_Report{tab_id = tab, state = "idle"}, CX_SCRIPT)
	core.claude_reload_tick()
	core.claude_reload_poll_now(.Codex)
	testing.expect_value(t, len(state.reload.codex.changed), 0)
	src := core.claude_reload_sources_for_test(.Codex)
	for f in ([]string{"config.toml", "AGENTS.md", "AGENTS.override.md", "hooks.json"}) do testing.expect(t, fmt.tprintf("%s/%s", home, f) in src)
	for d in ([]string{sub, fmt.tprintf("%s/pkg", repo), repo}) do testing.expect(t, fmt.tprintf("%s/AGENTS.md", d) in src)
	testing.expect(t, fmt.tprintf("%s/prompts/", home) in src && !(fmt.tprintf("%s/AGENTS.md", cx_parent(repo)) in src) && len(core.claude_reload_sources_for_test()) == 0)
	for k, _ in src do for never in ([]string{"auth.json", "sessions", "session_index", "history", "skills", "/hooks/", "/rules"}) do testing.expectf(t, !strings.contains(k, never), "%s", k)

	// Self-write, rules/, skill edit, and out-of-scope note_save are all quiet
	time.sleep(20 * time.Millisecond)
	cx_write(cfg, same[1])
	cx_write(fmt.tprintf("%s/rules/default.rules", home), "prefix_rule(pattern=[\"ls\"], decision=\"allow\")\n")
	cx_write(fmt.tprintf("%s/skills/s1/SKILL.md", home), "changed\n")
	core.claude_reload_poll_now(.Codex)
	testing.expect_value(t, len(state.reload.codex.changed), 0)
	other_proj := cx_mkdir(env.root, "rother")
	for p in ([]string{fmt.tprintf("%s/AGENTS.md", other_proj), fmt.tprintf("%s/AGENTS.md", cx_parent(repo)), fmt.tprintf("%s/deeper/AGENTS.md", sub)}) {
		core.claude_reload_note_save(p)
		testing.expect_value(t, core.claude_reload_pending_count(.Codex), 0)
	}
	hits += {.Scope_SelfWrite}

	// User config.toml edit -> bar, web strip, wire round-trip, refusals, confirmed Restart -> fresh
	cx_write(cfg, other[0])
	core.claude_reload_poll_now(.Codex)
	testing.expect_value(t, len(state.reload.codex.changed), 1)
	_, tb, _ = core.agent_tab_of(tab)
	msg, can := core.claude_reload_message(false, .Codex)
	bars := core.web_bars_json()
	testing.expect(t, tb.reload.stale && core.claude_bar_shows(false, .Codex) && !core.claude_bar_shows(false) && can && msg == "Codex settings changed — Restart 1 idle Codex tab")
	testing.expect(t, strings.contains(bars, `"harness":"codex","kind":"codex_reload"`) && strings.contains(bars, `{"type":"claude_restart_changed","harness":"codex"}`) && core.json_path(core.state_json(), "reload.codex.changed.0") == cfg)
	pc, perr := core.parse_command(`{"type":"claude_restart_changed","harness":"codex"}`, context.temp_allocator)
	testing.expect(t, perr == "" && pc.(core.Claude_Restart_Changed).harness == .Codex && strings.contains(core.command_wire_json(core.Claude_Reload_Later{harness = .Codex}), `"harness":"codex"`))
	testing.expect_value(t, core.run_command(core.Claude_Restart_Changed{}, CX_UI).error, "no Claude tab needs a restart")
	testing.expect_value(t, core.run_command(core.Claude_Restart_Changed{harness = .Codex, update = true}, CX_UI).error, "Codex tabs have no update bar")
	rr := core.run_command(core.Claude_Restart_Changed{harness = .Codex}, CX_UI)
	testing.expect(t, rr.error == "needs_confirmation" && strings.contains(rr.confirm_summary, "Codex tab") && !strings.has_prefix(cx_wait_file(env.argf), "resume"))
	os.remove(env.argf)
	rr = core.run_command(core.Claude_Restart_Changed{harness = .Codex, confirm = rr.confirm_token}, CX_UI)
	testing.expect(t, rr.ok && core.json_path(rr.data, "restarting.0") == fmt.tprint(tab))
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
	testing.expect(t, again && strings.has_prefix(cx_wait_file(env.argf), fmt.tprintf("resume\n%s\n", sid)))
	core.claude_reload_tick()
	_, tb, _ = core.agent_tab_of(tab)
	testing.expect(t, !tb.reload.stale)
	// Later + in-scope project AGENTS.md save flushes bar
	core.run_command(core.Claude_Reload_Later{harness = .Codex}, CX_UI)
	testing.expect(t, !core.claude_bar_shows(false, .Codex))
	core.claude_reload_note_save(fmt.tprintf("%s/AGENTS.md", repo))
	testing.expect(t, core.claude_reload_pending_count(.Codex) == 1 && core.claude_reload_pending_count() == 0)
	core.claude_reload_flush(harness = .Codex)
	testing.expect(t, tb.reload.stale && core.claude_bar_shows(false, .Codex))
	cx_check(t)
	hits += {.Fresh_Bar_Restart}
	testing.expect_value(t, hits, bit_set[Hit]{.Classify, .Digest_Meta, .Mirrored_Skip, .Scope_SelfWrite, .Fresh_Bar_Restart})
}
