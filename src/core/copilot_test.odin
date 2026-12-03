package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:testing"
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
	testing.expect(t, strings.contains(joined, `"command":"/abs/deckhand-cli"`), joined)
	testing.expect(t, strings.contains(joined, `"args":["mcp"]`), joined)
	testing.expect(t, !strings.contains(joined, "DECKHAND_CLAUDE_TOKEN"), "never put token in argv")
}

@(test)
copilot_tokens_load_round_trip :: proc(t: ^testing.T) {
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

	// Apply to a replica and confirm both records come back with their harnesses preserved
	dst: State
	defer replica_free(&dst)
	testing.expect_value(t, replica_apply(&dst, full), "")
	testing.expect_value(t, len(dst.claude_history), 2)
	testing.expect_value(t, dst.claude_history[0].harness, Harness.Claude)
	testing.expect_value(t, dst.claude_history[1].harness, Harness.Copilot)
	testing.expect_value(t, dst.claude_history[1].id, "01a1d0d6-5353-7ff3-9308-ff91070ad530")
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
