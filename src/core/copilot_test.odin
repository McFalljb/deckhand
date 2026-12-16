package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:testing"
import "core:time"
import jg "../jsonguard"

@(test)
copilot_args_check_rules :: proc(t: ^testing.T) {
	// Allowed flags (at most CLAUDE_ARGS_MAX = 16 per call)
	testing.expect_value(t, copilot_args_check({}), "")
	testing.expect_value(t, copilot_args_check({"--model", "gpt-5", "--effort", "high", "--reasoning-effort=medium", "--agent", "reviewer", "--add-dir", "/tmp/work", "--allow-all", "--yolo"}), "")
	testing.expect_value(t, copilot_args_check({"--allow-tool", "shell", "--deny-tool", "web", "--allow-url", "https://example.com", "--deny-url", "https://bad.example", "--sandbox", "--no-sandbox", "--no-auto-update"}), "")

	// Refused flags
	for bad in ([][]string{
		{"--resume", "abc"},
		{"-r", "abc"},
		{"--continue"},
		{"--session-id", "01a1d0d6-5353-7ff3-9308-ff91070ad530"},
		{"--plugin-dir", "/tmp/p"},
		{"--additional-mcp-config", "{}"},
		{"--config-dir", "/tmp/c"},
		{"-p", "hi"},
		{"--prompt", "hi"},
		{"--acp"},
		{"--server"},
		{"--port", "8080"},
		{"--remote"},
		{"--connect", "foo"},
		{"--worktree"},
		{"--help"},
		{"--version"},
		{"--unknown-flag"},
		{"positional"},
		{"--model"},
		{"--allow-all=true"},
		{"--model", "gpt-5\nevil"},
		{"--agent", "a\x00b"},
		{"--model", "gpt-5\revil"},
		{"--model", strings.repeat("a", 1025, context.temp_allocator)},
	}) {
		testing.expectf(t, copilot_args_check(bad) != "", "expected refusal for %v", bad)
	}
}

@(test)
copilot_mode_bypass_badge :: proc(t: ^testing.T) {
	testing.expect_value(t, claude_mode_of_args(.Copilot, {}), "")
	testing.expect_value(t, claude_mode_of_args(.Copilot, {"--model", "gpt-5", "--sandbox"}), "")
	testing.expect_value(t, claude_mode_of_args(.Copilot, {"--allow-all"}), "bypassPermissions")
	testing.expect_value(t, claude_mode_of_args(.Copilot, {"--model", "gpt-5", "--yolo"}), "bypassPermissions")
}

@(test)
copilot_command_text_rules :: proc(t: ^testing.T) {
	testing.expect_value(t, copilot_command_text("fix the build\nplease\tnow"), "")
	testing.expect_value(t, copilot_command_text("email user@example.com about it"), "")
	testing.expect(t, copilot_command_text("/clear") != "", "leading / refused")
	testing.expect(t, copilot_command_text("  !ls") != "", "leading ! refused")
	testing.expect(t, copilot_command_text("@src/main.odin") != "", "leading @ refused")
	testing.expect(t, copilot_command_text("check @file.ts now") != "", "mid-text @mention refused")
	testing.expect(t, copilot_command_text("hi\x1b[31m") != "", "control char refused")
	testing.expect(t, copilot_command_text("hi\x00") != "", "NUL refused")
}

@(test)
copilot_home_too_high_rules :: proc(t: ^testing.T) {
	home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
	if home == "" do return
	testing.expect(t, copilot_home_too_high("/"), "root is too high")
	testing.expect(t, copilot_home_too_high(home), "HOME is too high")
	testing.expect(t, copilot_home_too_high(filepath.dir(home)), "parent of HOME is too high")
	testing.expect(t, !copilot_home_too_high(strings.concatenate({home, "/.copilot"}, context.temp_allocator)), "~/.copilot is allowed")
	testing.expect(t, !copilot_home_too_high(strings.concatenate({home, "/custom/copilot"}, context.temp_allocator)), "subdir under HOME is allowed")
}

@(test)
copilot_credential_fail_closed_allowlist :: proc(t: ^testing.T) {
	home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
	if home == "" do return
	base := strings.concatenate({home, "/.copilot"}, context.temp_allocator)

	// Allowed config files and folders
	for ok_rel in ([]string{
		"settings.json",
		"copilot-instructions.md",
		"lsp-config.json",
		"instructions/go.instructions.md",
		"skills/my-skill/SKILL.md",
		"agents/reviewer.md",
	}) {
		p := strings.concatenate({base, "/", ok_rel}, context.temp_allocator)
		testing.expectf(t, !copilot_credential(p), "expected allowed: %s", p)
	}

	// Denied by default (fail-closed)
	for denied_rel in ([]string{
		"mcp-config.json",
		"config.json",
		"providers.json",
		"permissions-config.json",
		"session-state/abc/events.jsonl",
		"session-store.db",
		"logs/copilot.log",
		"installed-plugins/foo/plugin.json",
		"mcp-oauth-config/token.json",
		"mcp-secrets/key.json",
		"settings.json/nested",
		"unknown-file.json",
	}) {
		p := strings.concatenate({base, "/", denied_rel}, context.temp_allocator)
		testing.expectf(t, copilot_credential(p), "expected denied: %s", p)
	}

	// Case-insensitive APFS guard: mixed-case .COPILOT / .Copilot paths
	testing.expect(t, copilot_credential(strings.concatenate({home, "/.COPILOT/mcp-config.json"}, context.temp_allocator)), "mixed-case .COPILOT/mcp-config.json denied")
	testing.expect(t, copilot_credential(strings.concatenate({home, "/.Copilot/config.json"}, context.temp_allocator)), "mixed-case .Copilot/config.json denied")
	testing.expect(t, !copilot_credential(strings.concatenate({home, "/.COPILOT/settings.json"}, context.temp_allocator)), "mixed-case .COPILOT/settings.json allowed")

	// XDG_CONFIG_HOME/.copilot protection
	{
		old_xdg, had_xdg := os.lookup_env("XDG_CONFIG_HOME", context.temp_allocator)
		xdg_dir := strings.concatenate({home, "/.xdg-test-copilot"}, context.temp_allocator)
		os.set_env("XDG_CONFIG_HOME", xdg_dir)
		defer {
			if had_xdg do os.set_env("XDG_CONFIG_HOME", old_xdg)
			else do os.unset_env("XDG_CONFIG_HOME")
		}
		testing.expect(t, copilot_credential(strings.concatenate({xdg_dir, "/.copilot/config.json"}, context.temp_allocator)), "XDG_CONFIG_HOME/.copilot/config.json denied")
		testing.expect(t, copilot_credential(strings.concatenate({xdg_dir, "/.COPILOT/mcp-config.json"}, context.temp_allocator)), "XDG_CONFIG_HOME/.COPILOT/mcp-config.json denied")
		testing.expect(t, !copilot_credential(strings.concatenate({xdg_dir, "/.copilot/settings.json"}, context.temp_allocator)), "XDG_CONFIG_HOME/.copilot/settings.json allowed")
	}

	// COPILOT_HOME set too high (HOME): sensitive files AND mcp-oauth-config / mcp-secrets subfolders still protected
	{
		old_ch, had_ch := os.lookup_env("COPILOT_HOME", context.temp_allocator)
		os.set_env("COPILOT_HOME", home)
		defer {
			if had_ch do os.set_env("COPILOT_HOME", old_ch)
			else do os.unset_env("COPILOT_HOME")
		}
		testing.expect(t, copilot_credential(strings.concatenate({home, "/mcp-config.json"}, context.temp_allocator)), "too-high COPILOT_HOME mcp-config.json denied")
		testing.expect(t, copilot_credential(strings.concatenate({home, "/mcp-oauth-config/token.json"}, context.temp_allocator)), "too-high COPILOT_HOME mcp-oauth-config denied")
		testing.expect(t, copilot_credential(strings.concatenate({home, "/MCP-SECRETS/key.json"}, context.temp_allocator)), "too-high COPILOT_HOME mixed-case mcp-secrets denied")
	}
}

@(test)
copilot_args_and_mcp_no_secrets :: proc(t: ^testing.T) {
	sid := "01a1d0d6-5353-7ff3-9308-ff91070ad530"
	// Missing CLI or plugin fails loudly
	_, why_cli := copilot_args("", "/abs/plugin", sid)
	testing.expect(t, strings.contains(why_cli, "deckhand-cli"), why_cli)
	_, why_plg := copilot_args("/abs/deckhand-cli", "", sid)
	testing.expect(t, strings.contains(why_plg, "integrations/copilot"), why_plg)
	_, why_sid := copilot_args("/abs/deckhand-cli", "/abs/plugin", "not-a-uuid")
	testing.expect(t, why_sid != "", "bad uuid refused")

	args, why := copilot_args("/abs/deckhand-cli", "/abs/plugin", sid, {"--model", "gpt-5"})
	testing.expect_value(t, why, "")
	joined := strings.join(args, " ", context.temp_allocator)
	testing.expect(t, strings.contains(joined, "--plugin-dir /abs/plugin"), joined)
	testing.expect(t, strings.contains(joined, fmt.tprintf("--session-id %s", sid)), joined)
	testing.expect(t, strings.contains(joined, "--additional-mcp-config"), joined)
	testing.expect(t, strings.contains(joined, `"type":"local"`), joined)
	testing.expect(t, strings.contains(joined, `"command":"/abs/deckhand-cli"`), joined)
	testing.expect(t, strings.contains(joined, `"args":["mcp"]`), joined)
	testing.expect(t, strings.contains(joined, `"tools":["*"]`), joined)
	testing.expect(t, strings.contains(joined, `"env":{"DECKHAND_SOCKET":"${DECKHAND_SOCKET}","DECKHAND_CLAUDE_TOKEN":"${DECKHAND_CLAUDE_TOKEN}","DECKHAND_CLAUDE_TAB":"${DECKHAND_CLAUDE_TAB}","DECKHAND_SHOTS_DIR":"${DECKHAND_SHOTS_DIR}"}`), joined)
}

@(test)
copilot_tokens_load_round_trip :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	// tokens_load must accept both "copilot" and "agy" held kinds without rejecting tokens.json
	dir, derr := os.make_directory_temp("", "dh-cop-tok-", context.temp_allocator)
	testing.expect(t, derr == nil, "temp dir")
	defer os.remove_all(dir)

	tok_path := strings.concatenate({dir, "/tokens.json"}, context.temp_allocator)
	key: [32]u8
	for i in 0 ..< 32 do key[i] = u8(i + 1)

	socket_tokens_disable(false)
	defer socket_tokens_disable(false)
	_, _ = socket_tokens_enable(tok_path, key[:])
	socket_tokens_bind(101, 10, {kind = .Copilot})
	socket_tokens_bind(102, 11, {kind = .Agy})

	// Reload from disk into a fresh in-memory table
	socket_tokens_disable(false)
	ok, why := socket_tokens_enable(tok_path, key[:])
	testing.expectf(t, ok, "tokens_load failed: %s", why)
	s10, k10 := socket_tokens_start_of(10)
	s11, k11 := socket_tokens_start_of(11)
	testing.expect(t, k10 && s10.kind == .Copilot, "copilot held kind round-tripped")
	testing.expect(t, k11 && s11.kind == .Agy, "agy held kind round-tripped")
}

@(test)
copilot_wire_tab_and_history_isolation :: proc(t: ^testing.T) {
	// 1. Copilot tab serializes as copilot_tab (never claude_tab) and reads back as .Copilot
	tab := Tab{id = 42, kind = Claude_Tab{harness = .Copilot, args = {"--allow-all"}}, title = "Copilot"}
	b := strings.builder_make(context.temp_allocator)
	wire_write(&b, &tab, type_info_of(Tab))
	js := strings.to_string(b)
	testing.expect(t, strings.contains(js, `"kind":{"copilot_tab":{`) && !strings.contains(js, `"claude_tab"`), js)

	v, perr := jg.parse_string(js, .JSON, true, context.temp_allocator)
	testing.expect(t, perr == nil, "parse tab wire")
	decoded: Tab
	wire_read_budget(js)
	testing.expect_value(t, wire_read(v, &decoded, type_info_of(Tab), context.temp_allocator), "")
	ct, is := decoded.kind.(Claude_Tab)
	testing.expect(t, is && ct.harness == .Copilot && len(ct.args) == 1, "decoded as .Copilot")

	// 2. Copilot history is sent in "copilot_history" (never inside "claude_history") and merges back on read
	src: State
	src.claude_history = make([dynamic]Claude_Record, context.temp_allocator)
	append(&src.claude_history, Claude_Record{id = "cl-1", project = "/p", cwd = "/p", title = "Claude one", used = 100, harness = .Claude})
	append(&src.claude_history, Claude_Record{id = "01a1d0d6-5353-7ff3-9308-ff91070ad530", project = "/p", cwd = "/p", title = "Copilot one", used = 200, harness = .Copilot})

	full := state_full_json(&src)
	// Parse full JSON and inspect the "claude" section directly
	fv, ferr := jg.parse_string(full, .JSON, true, context.temp_allocator)
	testing.expect(t, ferr == nil, "parse state.full")
	claude_sec := fv.(json.Object)["state"].(json.Object)["claude"].(json.Object)
	cl_arr := claude_sec["claude_history"].(json.Array)
	cop_arr := claude_sec["copilot_history"].(json.Array)
	testing.expect_value(t, len(cl_arr), 1)
	testing.expect_value(t, len(cop_arr), 1)
	testing.expect_value(t, cl_arr[0].(json.Object)["id"].(json.String), "cl-1")
	testing.expect_value(t, cop_arr[0].(json.Object)["id"].(json.String), "01a1d0d6-5353-7ff3-9308-ff91070ad530")

	// Apply to a replica and confirm both records come back in `used`-descending order with harnesses preserved
	dst: State
	defer replica_free(&dst)
	testing.expect_value(t, replica_apply(&dst, full), "")
	testing.expect_value(t, len(dst.claude_history), 2)
	testing.expect_value(t, dst.claude_history[0].harness, Harness.Copilot)
	testing.expect_value(t, dst.claude_history[0].id, "01a1d0d6-5353-7ff3-9308-ff91070ad530")
	testing.expect_value(t, dst.claude_history[0].used, i64(200))
	testing.expect_value(t, dst.claude_history[1].harness, Harness.Claude)
	testing.expect_value(t, dst.claude_history[1].used, i64(100))
}

@(test)
copilot_machine_route_refused :: proc(t: ^testing.T) {
	// Remote machine id (machine 1) must explicitly refuse .Copilot in PR 1
	remote_pid := (u64(1) << MACHINE_ID_SHIFT) | 5
	remote_sid := (u64(1) << MACHINE_ID_SHIFT) | 7
	r1, handled1 := machine_route(New_Claude_Session{project_id = remote_pid, harness = .Copilot}, {kind = .UI}, 0)
	testing.expect(t, handled1 && !r1.ok && strings.contains(r1.error, "remote"), r1.error)
	r2, handled2 := machine_route(New_Claude_Tab{session = remote_sid, harness = .Copilot}, {kind = .UI}, 0)
	testing.expect(t, handled2 && !r2.ok && strings.contains(r2.error, "remote"), r2.error)
}

@(test)
copilot_wait_starts_until_hook_heard :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	claude_status_reset()
	defer claude_status_reset()
	tab := Tab{id = 9001, status = .Running, kind = Claude_Tab{harness = .Copilot}}
	ct := &tab.kind.(Claude_Tab)
	// Before hooks report claude.session, claude_wait_of MUST return .Starting (never ready!)
	testing.expect_value(t, claude_wait_of(&tab, ct), Claude_Wait.Starting)
	// After hooks report, it moves past .Starting (no live terminal here -> .Not_Running)
	claude_status_heard(tab.id)
	testing.expect(t, claude_wait_of(&tab, ct) != .Starting, "moved past .Starting after hook heard")
}

@(test)
copilot_persist_sessions_isolated :: proc(t: ^testing.T) {
	// Verify workspace_json writes Copilot records under copilot_sessions, never claude_sessions
	prev_hist := state.claude_history
	state.claude_history = make([dynamic]Claude_Record, context.temp_allocator)
	defer state.claude_history = prev_hist

	sid := "01a1d0d6-5353-7ff3-9308-ff91070ad530"
	append(&state.claude_history, Claude_Record{id = "cl-only", project = "/tmp/p", cwd = "/tmp/p", title = "Claude", used = 10, harness = .Claude})
	append(&state.claude_history, Claude_Record{id = sid, project = "/tmp/p", cwd = "/tmp/p", title = "Copilot", used = 20, args = {"--model", "gpt-5"}, harness = .Copilot})

	raw := workspace_json()
	v, perr := jg.parse_string(raw, .JSON, true, context.temp_allocator)
	testing.expect(t, perr == nil, "parse persist_json")
	root := v.(json.Object)
	cs := root["claude_sessions"].(json.Array)
	cops := root["copilot_sessions"].(json.Array)
	testing.expect_value(t, len(cs), 1)
	testing.expect_value(t, cs[0].(json.Object)["id"].(json.String), "cl-only")
	testing.expect_value(t, len(cops), 1)
	testing.expect_value(t, cops[0].(json.Object)["id"].(json.String), sid)
}

COPILOT_HOOKS_JSON :: #load("../../integrations/copilot/hooks/hooks.json", string)

@(test)
copilot_hooks_json_fail_open_without_cli :: proc(t: ^testing.T) {
	v, perr := jg.parse_string(COPILOT_HOOKS_JSON, .JSON, true, context.temp_allocator)
	testing.expect(t, perr == nil, "parse integrations/copilot/hooks/hooks.json")
	hooks := v.(json.Object)["hooks"].(json.Object)
	for event in ([]string{"sessionStart", "userPromptSubmitted", "agentStop", "notification"}) {
		arr, ok := hooks[event].(json.Array)
		testing.expectf(t, ok && len(arr) > 0, "missing hook %s", event)
		bash_cmd := arr[0].(json.Object)["bash"].(json.String)
		desc := os.Process_Desc{
			command = {"/usr/bin/env", "-i", "PATH=/usr/bin:/bin", "/bin/sh", "-c", string(bash_cmd)},
		}
		st, stdout, stderr, err := os.process_exec(desc, context.temp_allocator)
		testing.expectf(t, err == nil, "exec %s failed: %v", event, err)
		testing.expectf(t, st.exit_code == 0, "hook %s exited %d (stderr=%q) with DECKHAND_CLI unset", event, st.exit_code, string(stderr))
		if event == "sessionStart" {
			testing.expect_value(t, string(stdout), "{}")
		}
	}
}

@(test)
copilot_turn_report_marks_heard :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	prev_state := state
	defer state = prev_state
	claude_status_reset()
	defer claude_status_reset()

	state = {}
	sess := Open_Session{
		id = 500,
		agent = .Claude,
		cwd = "/tmp/p",
		tabs = make([dynamic]Tab, context.temp_allocator),
	}
	append(&sess.tabs, Tab{id = 5001, status = .Running, kind = Claude_Tab{harness = .Copilot, turn = .Idle}})
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	append(&state.open_sessions, sess)

	_, tab, ct := claude_tab_of(5001)
	testing.expect(t, ct != nil, "copilot tab found")
	// Simulating holder adoption: heard == false -> .Starting
	testing.expect_value(t, claude_wait_of(tab, ct), Claude_Wait.Starting)

	r := run_command(Claude_Turn_Report{tab_id = 5001, state = "idle"}, {kind = .Panel, tab_id = 5001, claude = true})
	testing.expectf(t, r.ok, "Claude_Turn_Report failed: %s", r.error)
	testing.expect(t, claude_wait_of(tab, ct) != .Starting, "Copilot tab must be marked heard on Claude_Turn_Report")
}

@(test)
copilot_send_now_refused_and_sending_label :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	prev_state := state
	defer state = prev_state
	claude_status_reset()
	defer claude_status_reset()

	state = {}
	sess := Open_Session{
		id = 600,
		agent = .Claude,
		active_tab = 6001,
		tabs = make([dynamic]Tab, context.temp_allocator),
		comments = make([dynamic]Pending_Comment, context.temp_allocator),
	}
	append(&sess.tabs, Tab{id = 6001, status = .Running, kind = Claude_Tab{harness = .Copilot}})
	append(&sess.comments, Pending_Comment{id = 1, text = "check this"})
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	append(&state.open_sessions, sess)

	ok, why := comments_can_send(&state.open_sessions[0])
	testing.expect(t, !ok, "Copilot Send Now must be refused")
	testing.expect(t, strings.contains(why, "Copilot"), why)
	ok2, why2 := comments_can_send(&state.open_sessions[0], for_tab = true)
	testing.expect(t, !ok2, "Copilot for_tab Send Now must be refused")
	testing.expect(t, strings.contains(why2, "Copilot"), why2)
}

@(test)
copilot_start_session_id_sync_and_no_leak_on_failure :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	prev_state := state
	prev_persist := persist
	prev_platform := platform
	prev_found := harness_found[.Copilot]
	prev_cli_override := claude_cli_override
	old_cmd, had_cmd := os.lookup_env("DECKHAND_COPILOT_CMD", runtime.heap_allocator())
	old_plg, had_plg := os.lookup_env("DECKHAND_COPILOT_PLUGIN", runtime.heap_allocator())
	old_shell, had_shell := os.lookup_env("SHELL", runtime.heap_allocator())
	defer {
		for _, tm in terms {
			term_free(tm)
			free(tm)
		}
		clear(&terms)
		inbox_drain()
		claude_status_reset()
		state = prev_state
		persist = prev_persist
		platform = prev_platform
		harness_found[.Copilot] = prev_found
		claude_cli_override = prev_cli_override
		if had_cmd do os.set_env("DECKHAND_COPILOT_CMD", old_cmd)
		else do os.unset_env("DECKHAND_COPILOT_CMD")
		if had_plg do os.set_env("DECKHAND_COPILOT_PLUGIN", old_plg)
		else do os.unset_env("DECKHAND_COPILOT_PLUGIN")
		if had_shell do os.set_env("SHELL", old_shell)
		else do os.unset_env("SHELL")
		delete(old_cmd)
		delete(old_plg)
		delete(old_shell)
	}

	context.allocator = tk_reset()
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_COPILOT_CMD", "sleep 30")
	wd, _ := os.get_working_directory(context.temp_allocator)
	os.set_env("DECKHAND_COPILOT_PLUGIN", fmt.tprintf("%s/integrations/copilot", wd))
	harness_found[.Copilot] = .Yes
	claude_cli_override = "/usr/bin/true"

	dir, derr := os.make_directory_temp("", "dh-cop-start-", context.temp_allocator)
	testing.expect(t, derr == nil, "temp dir")
	defer os.remove_all(dir)

	// (a) New_Claude_Session{harness = .Copilot} syncs s.pi_session_id immediately on start
	pid := run_command(Add_Project{cwd = dir}, {kind = .UI}).created_id
	r := run_command(New_Claude_Session{project_id = pid, harness = .Copilot}, {kind = .UI})
	testing.expectf(t, r.ok, "New_Claude_Session(.Copilot) failed: %s", r.error)
	s := find_session(r.created_id)
	testing.expect(t, s != nil && len(s.tabs) > 0, "session and tab created")
	ct, is_ct := s.tabs[0].kind.(Claude_Tab)
	testing.expect(t, is_ct && ct.harness == .Copilot, "tab is .Copilot")
	testing.expect(t, copilot_id_ok(ct.session_id), "ct.session_id minted")
	testing.expect_value(t, s.pi_session_id, ct.session_id)

	// (b) Failed copilot_args (bad flag via copilot_start) leaves ct.session_id == ""
	ct_fail := Claude_Tab{harness = .Copilot, args = {"--unknown-flag"}}
	tm_fail: Term
	defer term_free(&tm_fail)
	ok_fail, why_fail := copilot_start(s, &tm_fail, 99999, &ct_fail, dir, ct_fail.args)
	testing.expect(t, !ok_fail && why_fail != "", "bad flags fail copilot_start")
	testing.expect_value(t, ct_fail.session_id, "")

	// (c) Failed copilot_args (missing deckhand-cli) after minting sid leaves ct.session_id == ""
	claude_cli_override = "-"
	ct_fail2 := Claude_Tab{harness = .Copilot}
	tm_fail2: Term
	defer term_free(&tm_fail2)
	ok_fail2, why_fail2 := copilot_start(s, &tm_fail2, 99998, &ct_fail2, dir, ct_fail2.args)
	testing.expect(t, !ok_fail2 && why_fail2 != "", "missing deckhand-cli fails copilot_start")
	testing.expect_value(t, ct_fail2.session_id, "")
}

@(test)
copilot_new_tab_cross_harness_guard :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	prev_state := state
	prev_found := harness_found[.Copilot]
	defer {
		state = prev_state
		harness_found[.Copilot] = prev_found
	}

	state = {}
	harness_found[.Copilot] = .Yes
	claude_uuid := "01a1d0d6-5353-7ff3-9308-ff91070ad530"
	state.projects = make([dynamic]Project, context.temp_allocator)
	append(&state.projects, Project{id = 1, cwd = "/tmp/p"})
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	append(&state.open_sessions, Open_Session{id = 10, project_id = 1, cwd = "/tmp/p", tabs = make([dynamic]Tab, context.temp_allocator)})
	// Present only in claude_disk (not claude_history) to specifically exercise claude_conversation_seen
	state.claude_disk = make([dynamic]Claude_Disk, context.temp_allocator)
	append(&state.claude_disk, Claude_Disk{id = claude_uuid, harness = .Claude})

	r := run_command(New_Claude_Tab{session = 10, harness = .Copilot, resume = claude_uuid}, {kind = .UI})
	testing.expect(t, !r.ok, "resuming a Claude conversation in a Copilot tab must fail")
	testing.expect_value(t, r.error, "that id is another harness's conversation")
}

@(test)
copilot_reload_commands_isolated :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	prev_state := state
	defer state = prev_state

	state = {}
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	sess := Open_Session{id = 700, agent = .Claude, tabs = make([dynamic]Tab, context.temp_allocator)}
	append(&sess.tabs, Tab{id = 7001, status = .Running, kind = Claude_Tab{harness = .Copilot}})
	append(&state.open_sessions, sess)

	// 1. Watch marks Copilot reload state & tab stale, never touching state.reload.claude.
	r3 := run_command(Claude_Reload_Watch{harness = .Copilot, paths = {"/tmp/copilot-instructions.md"}, scopes = {""}}, {kind = .Internal})
	testing.expect(t, r3.ok, r3.error)
	testing.expect_value(t, state.reload.claude.gen, 0)
	testing.expect(t, state.reload.copilot.gen > 0, "state.reload.copilot.gen incremented")
	testing.expect(t, claude_bar_shows(false, .Copilot), "Copilot reload bar shows")
	testing.expect(t, !claude_bar_shows(false, .Claude), "Claude reload bar stays hidden")
	msg, _ := claude_reload_message(false, .Copilot)
	testing.expect(t, strings.contains(msg, "Copilot") && !strings.contains(msg, "Claude"), msg)

	// 2. Copilot has no update bar; Restart_Changed with no session_id returns Copilot copy.
	ru := run_command(Claude_Restart_Changed{harness = .Copilot, update = true}, {kind = .UI})
	testing.expect(t, !ru.ok && strings.contains(ru.error, "Copilot"), ru.error)
	r1 := run_command(Claude_Restart_Changed{harness = .Copilot, all = true}, {kind = .UI})
	testing.expect(t, !r1.ok && strings.contains(r1.error, "Copilot"), r1.error)

	// 3. Later dismisses Copilot bar only, leaving Claude's untouched.
	r2 := run_command(Claude_Reload_Later{harness = .Copilot}, {kind = .UI})
	testing.expect(t, r2.ok, r2.error)
	testing.expect(t, state.reload.copilot.dismissed, "state.reload.copilot.dismissed set")
	testing.expect(t, !state.reload.claude.dismissed, "state.reload.claude.dismissed must stay untouched")
	testing.expect(t, !claude_bar_shows(false, .Copilot), "Copilot reload bar hidden after Later")

	// 4. Restart_Anyway remains Claude-only.
	r4 := run_command(Claude_Restart_Anyway{tab_id = 7001}, {kind = .UI})
	testing.expect(t, !r4.ok && r4.error == "no such Claude tab", r4.error)
}

// The Codex and Copilot settings bars: every message branch and when the bar shows, the same
// words with the harness's name.
@(test)
reload_bar_codex_copilot_messages :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	prev_state, prev_waits := state, restart_waits
	defer {state = prev_state; restart_waits = prev_waits}

	Mix :: struct {idle, busy, no_bridge, queued, reloading: int}
	Case :: struct {mix: Mix, msg: string, can: bool}
	cases := []Case{
		{{idle = 1, busy = 2}, "X settings changed — Restart 1 idle X tab · 2 busy when idle", true},
		{{idle = 2}, "X settings changed — Restart 2 idle X tabs", true},
		{{busy = 1, queued = 1}, "X settings changed — 1 busy X tab restart when idle", true},
		{{queued = 2, reloading = 1}, "Restarting X — 2 tabs wait until idle", false},
		{{reloading = 1, no_bridge = 1}, "Restarting 1 X tab…", false},
		{{no_bridge = 1}, "X settings changed — 1 X tab has no conversation yet: new settings apply when you restart it", false},
		{{no_bridge = 2}, "X settings changed — 2 X tabs have no conversation yet: new settings apply when you restart them", false},
		{{}, "X settings changed — new X tabs use it", false},
	}
	for h in ([]Harness{.Codex, .Copilot}) {
		name := h == .Codex ? "Codex" : "Copilot"
		for c in cases {
			state = {}
			restart_waits = make([dynamic]Restart_Wait, context.temp_allocator)
			state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
			s := Open_Session{id = 800, agent = .Claude, tabs = make([dynamic]Tab, context.temp_allocator)}
			add := proc(s: ^Open_Session, h: Harness, k: int, turn := Claude_Turn.Idle, sid := "sid", queued := Reload_Op.None) {
				for _ in 0 ..< k do append(&s.tabs, Tab{id = u64(8001 + len(s.tabs)), status = .Running, reload = {stale = true, queued = queued}, kind = Claude_Tab{harness = h, session_id = sid, turn = turn}})
			}
			add(&s, h, c.mix.idle)
			add(&s, h, c.mix.busy, turn = .Working)
			add(&s, h, c.mix.no_bridge, sid = "")
			add(&s, h, c.mix.queued, queued = .Restart)
			for _ in 0 ..< c.mix.reloading {
				id := u64(8001 + len(s.tabs))
				append(&s.tabs, Tab{id = id, status = .Exited, reload = {note = "restarting"}, kind = Claude_Tab{harness = h}})
				append(&restart_waits, Restart_Wait{tab = id})
			}
			append(&state.open_sessions, s)
			want, _ := strings.replace_all(c.msg, "X", name, context.temp_allocator)
			msg, can := claude_reload_message(false, h)
			testing.expect_value(t, msg, want)
			testing.expect_value(t, can, c.can)
			// the bar: while a tab needs it, or after an editor save; never the update bar, never once dismissed
			testing.expect_value(t, claude_bar_shows(false, h), c.mix != {})
			testing.expect(t, !claude_bar_shows(true, h), "no update bar")
			info := h == .Codex ? &state.reload.codex : &state.reload.copilot
			info.from_save = true
			testing.expect(t, claude_bar_shows(false, h), "an editor save shows it")
			info.dismissed = true
			testing.expect(t, !claude_bar_shows(false, h), "dismissed")
		}
	}
}

@(test)
copilot_comments_mixed_pi_vs_copilot_only :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	prev_state := state
	defer state = prev_state
	claude_status_reset()
	defer claude_status_reset()

	state = {}
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)

	// 1. Mixed pi + Copilot session with the Copilot tab focused:
	// comments_claude_target and comments_claude_main must skip the .Copilot tab so Send now falls through to pi.
	mixed := Open_Session{
		id         = 800,
		agent      = .Pi,
		active_tab = 8002,
		tabs       = make([dynamic]Tab, context.temp_allocator),
		comments   = make([dynamic]Pending_Comment, context.temp_allocator),
	}
	append(&mixed.tabs, Tab{id = 8001, status = .Running, agent = .Idle, kind = Pi_Tab{}})
	append(&mixed.tabs, Tab{id = 8002, status = .Running, kind = Claude_Tab{harness = .Copilot}})
	append(&mixed.comments, Pending_Comment{id = 1, text = "send to pi"})
	append(&state.open_sessions, mixed)

	// 2. Copilot-only session (s.agent == .Claude whose main tab is .Copilot):
	// Send now must still refuse cleanly with "Copilot tabs don't attach comments yet".
	cop_only := Open_Session{
		id         = 801,
		agent      = .Claude,
		active_tab = 8011,
		tabs       = make([dynamic]Tab, context.temp_allocator),
		comments   = make([dynamic]Pending_Comment, context.temp_allocator),
	}
	append(&cop_only.tabs, Tab{id = 8011, status = .Running, kind = Claude_Tab{harness = .Copilot}})
	append(&cop_only.comments, Pending_Comment{id = 2, text = "check copilot"})
	append(&state.open_sessions, cop_only)

	s_mixed := &state.open_sessions[0]
	testing.expect(t, comments_claude_target(s_mixed) == nil, "mixed pi+Copilot must skip focused Copilot tab")
	testing.expect(t, comments_claude_main(s_mixed) == nil, "mixed pi+Copilot has no Claude main tab")
	ok_m, why_m := comments_can_send(s_mixed)
	testing.expectf(t, ok_m && why_m == "", "mixed pi+Copilot Send now must fall through to pi (got ok=%v why=%q)", ok_m, why_m)
	ok_mt, why_mt := comments_can_send(s_mixed, for_tab = true)
	testing.expectf(t, ok_mt && why_mt == "", "mixed pi+Copilot for_tab Send now must fall through to pi (got ok=%v why=%q)", ok_mt, why_mt)

	s_cop := &state.open_sessions[1]
	testing.expect(t, comments_claude_target(s_cop) != nil, "Copilot-only session targets its Copilot tab")
	testing.expect(t, comments_claude_main(s_cop) != nil, "Copilot-only session has its Copilot main tab")
	ok_c, why_c := comments_can_send(s_cop)
	testing.expect(t, !ok_c, "Copilot-only Send now must be refused")
	testing.expect_value(t, why_c, "Copilot tabs don't attach comments yet")
	ok_ct, why_ct := comments_can_send(s_cop, for_tab = true)
	testing.expect(t, !ok_ct, "Copilot-only for_tab Send now must be refused")
	testing.expect_value(t, why_ct, "Copilot tabs don't attach comments yet")
}

@(test)
copilot_hooks_silent_requires_worked_turn :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	prev_state := state
	defer state = prev_state
	claude_status_reset()
	defer claude_status_reset()

	state = {}
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	sess := Open_Session{
		id    = 810,
		agent = .Claude,
		cwd   = "/tmp/p",
		tabs  = make([dynamic]Tab, context.temp_allocator),
	}
	// Holder-adopted Copilot tab: has a persisted session_id, heard == false after core restart.
	append(&sess.tabs, Tab{
		id     = 8101,
		status = .Running,
		kind   = Claude_Tab{harness = .Copilot, session_id = "01a1d0d6-5353-7ff3-9308-ff91070ad530"},
	})
	append(&state.open_sessions, sess)

	_, tab, _ := claude_tab_of(8101)
	testing.expect(t, tab != nil, "copilot tab found")

	// Idle at its prompt for longer than CLAUDE_HOOKS_GRACE: must NOT trigger a false silent-hooks banner.
	run_command(Program_Status{tab_id = 8101, summary = {state = .Idle, app = "copilot", progress = -1}})
	t0 := time.tick_now()
	claude_status_tick(t0)
	t_idle := time.tick_add(t0, CLAUDE_HOOKS_GRACE + time.Second)
	claude_status_tick(t_idle)
	testing.expect(t, !claude_hooks_silent(tab, t_idle), "holder-adopted idle Copilot tab must not show silent-hooks banner")
	testing.expect_value(t, claude_status_message(tab, t_idle), "")

	// Once a turn actually starts (OSC 7501 working) and hooks stay silent past CLAUDE_HOOKS_GRACE: banner MUST show.
	run_command(Program_Status{tab_id = 8101, summary = {state = .Working, app = "copilot", progress = -1}})
	t_work := time.tick_add(t_idle, time.Second)
	claude_status_tick(t_work)
	testing.expect(t, !claude_hooks_silent(tab, t_work), "not silent immediately when turn begins")
	t_later := time.tick_add(t_work, CLAUDE_HOOKS_GRACE + time.Second)
	claude_status_tick(t_later)
	testing.expect(t, claude_hooks_silent(tab, t_later), "Copilot tab that ran a turn with silent hooks must trigger banner")
	testing.expect_value(t, claude_status_message(tab, t_later), COPILOT_HOOKS_SILENT)

	// Once a hook reports, the banner clears.
	claude_status_heard(8101)
	testing.expect(t, !claude_hooks_silent(tab, t_later), "silent-hooks banner clears once a hook reports")
	testing.expect_value(t, claude_status_message(tab, t_later), "")
}
