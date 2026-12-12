package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import sq "../sqlite"

@(private = "file")
tc_test_dir :: proc(tag: string) -> string {
	d := fmt.tprintf("%s/dh-tc-test-%s-%d", os.temp_dir(context.temp_allocator), tag, time.now()._nsec)
	os.make_directory_all(d)
	return strings.clone(d, runtime.heap_allocator())
}

@(private = "file")
tc_set_mtime :: proc(path: string, unix_sec: i64) {
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	times := [2]posix.timespec{
		{tv_sec = posix.time_t(unix_sec), tv_nsec = 0},
		{tv_sec = posix.time_t(unix_sec), tv_nsec = 0},
	}
	_ = posix.utimensat(posix.AT_FDCWD, cpath, &times, {})
}

@(private = "file")
Tc_Test_Env :: struct {
	root:             string,
	ddir:             string,
	notes:            string,
	pi_agent:         string,
	claude_a:         string,
	codex_home:       string,
	proj:             string,
	old_state:        State,
	old_cooldown:     time.Duration,
	old_pass_budget:  time.Duration,
	old_ret_days:     int,
	old_max_fts:      i64,
	old_max_stream:   i64,
	old_max_rows:     int,
	old_data_env:     string,
	old_claude_env:   string,
	old_pi_env:       string,
	old_codex_env:    string,
	old_copilot_env:  string,
}

@(private = "file")
// tc_env_teardown when t ends.
tc_env_setup :: proc(t: ^testing.T, tag: string) -> Tc_Test_Env {
	heap := runtime.heap_allocator()
	e: Tc_Test_Env
	e.root = tc_test_dir(tag)
	e.ddir = strings.clone(fmt.tprintf("%s/data", e.root), heap)
	e.notes = strings.clone(fmt.tprintf("%s/notes", e.root), heap)
	e.pi_agent = strings.clone(fmt.tprintf("%s/pi-agent", e.root), heap)
	e.claude_a = strings.clone(fmt.tprintf("%s/claude-a", e.root), heap)
	e.codex_home = strings.clone(fmt.tprintf("%s/codex-home", e.root), heap)
	e.proj = strings.clone(fmt.tprintf("%s/repo-alpha", e.root), heap)
	for d in ([]string{e.ddir, e.notes, e.pi_agent, e.claude_a, e.codex_home, e.proj, fmt.tprintf("%s/.git", e.proj)}) {
		os.make_directory_all(d)
	}

	e.old_state = state
	e.old_cooldown = memory_sync_cooldown
	e.old_pass_budget = memory_sync_pass_budget
	e.old_ret_days = tool_calls_retention_days
	e.old_max_fts = memory_max_transcript_bytes
	e.old_max_stream = memory_max_stats_stream_bytes
	e.old_max_rows = tool_calls_max_rows

	memory_sync_cooldown = 0
	memory_sync_reset()
	e.old_data_env = strings.clone(os.get_env("DECKHAND_DATA_DIR", context.temp_allocator), heap)
	e.old_claude_env = strings.clone(os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator), heap)
	e.old_pi_env = strings.clone(os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator), heap)
	e.old_codex_env = strings.clone(os.get_env("CODEX_HOME", context.temp_allocator), heap)
	e.old_copilot_env = strings.clone(os.get_env("COPILOT_HOME", context.temp_allocator), heap)

	os.set_env("DECKHAND_DATA_DIR", e.ddir)
	os.set_env("CLAUDE_CONFIG_DIR", e.claude_a)
	os.set_env("PI_CODING_AGENT_DIR", e.pi_agent)
	os.set_env("CODEX_HOME", e.codex_home)
	os.unset_env("COPILOT_HOME")

	state = State{}
	state.settings.home_dir = e.notes
	append(&state.projects, Project{id = 10, cwd = e.proj, name = "Alpha", label = "Alpha"})
	claude_accounts_gen += 1
	testing.cleanup(t, proc(p: rawptr) {
		e := (^Tc_Test_Env)(p)
		tc_env_teardown(e)
		free(e, runtime.heap_allocator())
	}, new_clone(e, heap))
	return e
}

@(private = "file")
tc_env_teardown :: proc(e: ^Tc_Test_Env) {
	heap := runtime.heap_allocator()
	memory_sync_cooldown = e.old_cooldown
	memory_sync_pass_budget = e.old_pass_budget
	tool_calls_retention_days = e.old_ret_days
	memory_max_transcript_bytes = e.old_max_fts
	memory_max_stats_stream_bytes = e.old_max_stream
	tool_calls_max_rows = e.old_max_rows
	memory_sync_reset()
	for &osess in state.open_sessions do delete(osess.tabs)
	delete(state.open_sessions)
	delete(state.projects)
	state = e.old_state
	restore_env :: proc(k, v: string) {
		if v != "" do os.set_env(k, v)
		else do os.unset_env(k)
	}
	restore_env("DECKHAND_DATA_DIR", e.old_data_env)
	restore_env("CLAUDE_CONFIG_DIR", e.old_claude_env)
	restore_env("PI_CODING_AGENT_DIR", e.old_pi_env)
	restore_env("CODEX_HOME", e.old_codex_env)
	restore_env("COPILOT_HOME", e.old_copilot_env)
	claude_accounts_gen += 1
	os.remove_all(e.root)
	delete(e.root, heap)
	delete(e.ddir, heap)
	delete(e.notes, heap)
	delete(e.pi_agent, heap)
	delete(e.claude_a, heap)
	delete(e.codex_home, heap)
	delete(e.proj, heap)
	delete(e.old_data_env, heap)
	delete(e.old_claude_env, heap)
	delete(e.old_pi_env, heap)
	delete(e.old_codex_env, heap)
	delete(e.old_copilot_env, heap)
}

@(private = "file")
tc_q_int :: proc(db: ^sq.DB, sql_s: string, p1 := "") -> i64 {
	st, err := sq.prepare_any(db, sql_s)
	if err != "" || st == nil do return -1
	defer sq.finalize(st)
	if p1 != "" do sq.bind_text(st, 1, p1)
	if sq.step(st) == sq.ROW do return sq.column_int64(st, 0)
	return -1
}

@(private = "file")
tc_iso_at :: proc(unix_sec: i64, ms: int = 0) -> string {
	t := time.unix(unix_sec, 0)
	y, mo, d := time.date(t)
	h, mi, s := time.clock_from_time(t)
	return fmt.tprintf("%04d-%02d-%02dT%02d:%02d:%02d.%03dZ", y, int(mo), d, h, mi, s, ms)
}

// 1. op_class derivation, polling detection, benign search misses, and ms timestamp parsing.
@(test)
tool_calls_op_class_polling_and_benign_search :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	// Canonical tool names & mcp__custom-tools__ prefix
	c1, b1 := tool_calls_canonical_name("mcp__custom-tools__bash")
	testing.expect_value(t, c1, "bash")
	testing.expect(t, b1, "bridge prefix must be flagged")
	c2, b2 := tool_calls_canonical_name("Bash")
	testing.expect_value(t, c2, "bash")
	testing.expect(t, !b2, "plain Bash is not a bridge prefix")

	// Shell command template derivation (cd, env, wrappers, subcommands, paths stripped)
	Case :: struct {
		cmd:      string,
		want_op:  string,
		want_pol: bool,
		want_src: bool,
	}
	cases := [?]Case{
		{"cd /tmp/worktree && FOO=1 env -u BAR ./build.sh test --fast", "bash:build.sh test", false, false},
		{"sudo -u dev timeout 30 git -C /tmp/repo diff --stat HEAD~1", "bash:git diff", false, false},
		{"python3 -I -m pytest tests/unit_test.py", "bash:python3 -m pytest", false, false},
		{"/usr/bin/python3 -c 'print(1)'", "bash:python3", false, false},
		{"cd /tmp/r && ./scripts/runner.sh check src/", "bash:runner.sh check", false, false},
		{"rg -n 'pattern' src/", "bash:rg", false, true},
		{"cd /tmp && grep -rn foo .", "bash:grep", false, true},
		{"pgrep -f worker_proc", "bash:pgrep", false, true},
		{"git diff --quiet HEAD -- src/main.odin", "bash:git diff", false, true},
		{"sleep 10", "bash:sleep", true, false},
		{"cd /tmp && until ./ctl.sh status; do sleep 5; done", "bash:ctl.sh status", true, false},
		{"tail -n +1 -f /tmp/output.log", "bash:tail", true, false},
		{"sleep 1", "bash:sleep", false, false},
		{"tail -n 20 /tmp/output.log", "bash:tail", false, false},
	}
	for tc in cases {
		op, pol, srch := tool_calls_classify_shell(tc.cmd)
		testing.expectf(t, op == tc.want_op, "cmd=%q: got op=%q want=%q", tc.cmd, op, tc.want_op)
		testing.expectf(t, pol == tc.want_pol, "cmd=%q: got polling=%v want=%v", tc.cmd, pol, tc.want_pol)
		testing.expectf(t, srch == tc.want_src, "cmd=%q: got search=%v want=%v", tc.cmd, srch, tc.want_src)
	}

	// Benign search misses vs real search errors
	testing.expect(t, tool_calls_is_benign_search_miss(true, ""), "empty rg exit-1 is benign")
	testing.expect(t, tool_calls_is_benign_search_miss(true, "(no output)\nCommand exited with code 1"), "no-output exit-1 is benign")
	testing.expect(t, tool_calls_is_benign_search_miss(true, "No matches found"), "no matches is benign")
	testing.expect(t, !tool_calls_is_benign_search_miss(true, "rg: /missing/dir: No such file or directory"), "ENOENT is a real error")
	testing.expect(t, !tool_calls_is_benign_search_miss(true, "Read-only session: mutating commands are not allowed."), "guardrail block is a real error")
	testing.expect(t, !tool_calls_is_benign_search_miss(true, "rg: error: invalid option --bad"), "invalid option is a real error")
	testing.expect(t, !tool_calls_is_benign_search_miss(false, "Command exited with code 1"), "non-search exit-1 is NOT benign")

	// Millisecond ISO-8601 timestamp parsing
	t1 := tool_calls_parse_iso_ms("2026-12-01T10:00:00.120Z")
	t2 := tool_calls_parse_iso_ms("2026-12-01T10:00:01.345Z")
	testing.expect_value(t, t2 - t1, i64(1225))
}

// 2. Error signature normalization: one test row per ERR_SIG_FAMILIES entry + general fallback merging/splitting.
@(test)
tool_calls_error_signature_normalization :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	// Every data-driven family in ERR_SIG_FAMILIES has a pair of variants that must land in ONE signature.
	Family_Case :: struct {
		tool:     string,
		op:       string,
		a:        string,
		b:        string,
		want_sig: string,
	}
	fam_cases := [?]Family_Case{
		{"bash", "bash:git diff", "Read-only session: mutating commands are not allowed.", "Error: Read-only session: mutating commands are not allowed", "bash:read_only_blocked"},
		{"bash", "bash:sleep", "<tool_use_error>Blocked: sleep 5 followed by: ssh u@host 'ls'</tool_use_error>", "Blocked: sleep 10 followed by: git status", "bash:blocked_sleep"},
		{"read", "read", "ENOENT: no such file or directory, access '/tmp/one.png'", "ENOENT: no such file or directory, open '/var/tmp/two.jpg'", "read:enoent"},
		{"bash", "bash:ls", "ls: /tmp/a/b: No such file or directory", "cat: ./missing.txt: No such file or directory", "bash:enoent"},
		{"bash", "bash:python3", "Traceback (most recent call last):\n  File \"a.py\", line 1\nModuleNotFoundError: No module named 'alpha_pkg'", "ImportError: cannot import name 'beta_fn' from 'pkg'", "bash:python_import_error"},
		{"bash", "bash:pytest", "Command timed out after 40 seconds", "Timed out after 120s waiting for process", "bash:timeout"},
		{"bash", "bash:sed", "sed: 1: \"s/foo/bar/\": invalid command code ,", "sed: 2: \"s/a/b/\": invalid command code .", "bash:sed_invalid_command"},
		{"bash", "bash:git status", "Error: Working directory no longer exists: /tmp/wt-1", "Working directory no longer exists", "bash:cwd_missing"},
		{"edit", "edit", "Could not find the exact text in /tmp/a.odin", "Error: old_string not found in file", "edit:text_not_found"},
		{"bash", "bash:clang", "clang: error: linker command failed with exit code 1", "Undefined symbols for architecture arm64:\n  \"_foo\"", "bash:compiler_linker_error"},
		{"session", "session", "rate_limit", "Quota exceeded, resets later", "session:rate_limit"},
	}
	// Verify every entry in ERR_SIG_FAMILIES is covered above.
	for fam in ERR_SIG_FAMILIES {
		covered := false
		for fc in fam_cases {
			if strings.has_suffix(fc.want_sig, fam.name) {
				covered = true
				break
			}
		}
		testing.expectf(t, covered, "ERR_SIG_FAMILIES entry %q must have a test case", fam.name)
	}
	for fc in fam_cases {
		sa := tool_calls_normalize_error(fc.tool, fc.op, fc.a)
		sb := tool_calls_normalize_error(fc.tool, fc.op, fc.b)
		testing.expectf(t, sa == fc.want_sig, "a=%q -> got %q want %q", fc.a, sa, fc.want_sig)
		testing.expectf(t, sb == fc.want_sig, "b=%q -> got %q want %q", fc.b, sb, fc.want_sig)
	}

	// General fallback: merges same bug with different IDs/paths/UUIDs, keeps distinct bugs separate.
	s_mon1 := tool_calls_normalize_error("monitor", "monitor", "No running task sh1")
	s_mon2 := tool_calls_normalize_error("monitor", "monitor", "No running task sh42")
	testing.expect_value(t, s_mon1, s_mon2)
	testing.expect_value(t, s_mon1, "monitor:no running task <task>")

	s_wf1 := tool_calls_normalize_error("subagent", "subagent:resume", "Workflow '11111111-2222-3333-4444-555555555555' has no live foreground child")
	s_wf2 := tool_calls_normalize_error("subagent", "subagent:resume", "Workflow 'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee' has no live foreground child")
	s_res := tool_calls_normalize_error("subagent", "subagent:resume", "action='resume' reuses the persisted child model and does not accept a model override")
	testing.expect_value(t, s_wf1, s_wf2)
	testing.expect(t, s_wf1 != s_res, "distinct subagent errors must NOT merge")

	s_nst1 := tool_calls_normalize_error("bash", "bash", "<tool_use_error>Error: No such tool available: bash</tool_use_error>")
	s_nst2 := tool_calls_normalize_error("foo", "foo", "<tool_use_error>Error: No such tool available: foo</tool_use_error>")
	testing.expect_value(t, s_nst1, "tool_use_error:no_such_tool:bash")
	testing.expect(t, s_nst1 != s_nst2, "distinct missing tools must NOT merge")

	// Bare exit codes stay distinct by op_class and preserve numeric exit code!
	s_b1 := tool_calls_normalize_error("bash", "bash:build.sh test", "Command exited with code 1")
	s_b2 := tool_calls_normalize_error("bash", "bash:cargo test", "Command exited with code 2")
	testing.expect_value(t, s_b1, "bash:build.sh test:exit_1")
	testing.expect_value(t, s_b2, "bash:cargo test:exit_2")
	testing.expect(t, s_b1 != s_b2, "bare exit codes from different commands must NOT merge")

	// Python runtime exceptions stay distinct by exception class!
	s_py1 := tool_calls_normalize_error("bash", "bash:python3", "Traceback (most recent call last):\n  File \"a.py\", line 10\nValueError: invalid literal")
	s_py2 := tool_calls_normalize_error("bash", "bash:python3", "Traceback (most recent call last):\n  File \"b.py\", line 2\nSyntaxError: invalid syntax")
	testing.expect(t, s_py1 != s_py2, "ValueError and SyntaxError must NOT merge")
}

// 3. Nested pi subagent coverage, durations, retries, benign search miss fix, compaction, and legacy isolation.
@(test)
tool_calls_pi_nested_subagents_and_legacy_isolation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "pi-sub")

	now_s := time.time_to_unix(time.now())
	t0 := now_s - 600
	ui := Caller{kind = .UI}

	// Top-level pi session: 3 benign `rg` exit-1 calls (must NOT inflate max_err_streak!),
	// 1 real compaction + 1 Antigravity stub compaction (must count 1, not 2!), 1 human wait gap (45s).
	parent_stem := "2026-12-01T10-00-00_parent1"
	parent_path := fmt.tprintf("%s/sessions/--repo-alpha--/%s.jsonl", env.pi_agent, parent_stem)
	parent_jsonl := fmt.tprintf(
		`{{"type":"session","version":3,"id":"parent1","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"model_change","provider":"anthropic","modelId":"claude-sonnet-4-5"}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","timestamp":%d,"content":"Search for top_level_unique_tok"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"p_rg1","name":"bash","arguments":{{"command":"rg nonexistent_aaa src/"}}}}]}}`+`}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"p_rg1","toolName":"bash","isError":true,"content":"Command exited with code 1"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"p_rg2","name":"bash","arguments":{{"command":"rg nonexistent_bbb src/"}}}}]}}`+`}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"p_rg2","toolName":"bash","isError":true,"content":"(no output)\nCommand exited with code 1"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"p_rg3","name":"bash","arguments":{{"command":"pgrep -f nonexistent_proc"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"p_rg3","toolName":"bash","isError":true,"content":""}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"text","text":"Nothing found yet."}}]}}}}`+"\n"+
		`{{"type":"compaction","tokensBefore":180000,"summary":"Real compaction summary"}}`+"\n"+
		`{{"type":"compaction","tokensBefore":25000000,"summary":"This conversation is held by Google Antigravity"}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","timestamp":%d,"content":"Try again please"}}}}`+"\n",
		tc_iso_at(t0), env.proj,
		tc_iso_at(t0 + 1), (t0 + 1) * 1000,
		tc_iso_at(t0 + 2), (t0 + 2) * 1000,
		tc_iso_at(t0 + 2, 150), (t0 + 2) * 1000 + 150,
		tc_iso_at(t0 + 3), (t0 + 3) * 1000,
		tc_iso_at(t0 + 3, 200), (t0 + 3) * 1000 + 200,
		tc_iso_at(t0 + 4), (t0 + 4) * 1000,
		tc_iso_at(t0 + 4, 100), (t0 + 4) * 1000 + 100,
		tc_iso_at(t0 + 5), (t0 + 5) * 1000,
		tc_iso_at(t0 + 50), (t0 + 50) * 1000,
	)
	testing.expect(t, tk_write(parent_path, parent_jsonl))

	// First rebuild with ONLY top-level session to capture baseline legacy consumer outputs.
	r0 := run_command(Memory_Rebuild{full = true}, ui)
	testing.expectf(t, r0.ok, "initial rebuild: %s", r0.error)

	r_sess_before := run_command(Memory_Sessions{}, ui)
	r_clust_before := run_command(Session_Clusters{days = 30, min_support = 1}, ui)
	testing.expect(t, r_sess_before.ok && r_clust_before.ok)

	// Verify benign search misses did NOT inflate max_err_streak on parent!
	db, oerr := memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr)
	if db != nil {
		real_parent := fs_real(parent_path)
		testing.expect_value(t, tc_q_int(db, "SELECT max_err_streak FROM session_stats WHERE source_path = ?1", real_parent), i64(0))
		testing.expect_value(t, tc_q_int(db, "SELECT compaction_count FROM session_stats WHERE source_path = ?1", real_parent), i64(1))
		testing.expect_value(t, tc_q_int(db, "SELECT user_wait_gaps FROM session_stats WHERE source_path = ?1", real_parent), i64(1))
		testing.expect_value(t, tc_q_int(db, "SELECT user_wait_ms FROM session_stats WHERE source_path = ?1", real_parent), i64(45_000))
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls WHERE is_benign_err = 1 AND is_error = 0"), i64(3))
		// Review 3 #2: benign search misses MUST still produce tool chunks & stay searchable identically to main!
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM chunks WHERE source_path = ?1 AND role = 'tool' AND instr(body, 'nonexistent_aaa') > 0", real_parent), i64(1))
	}
	r_rg_tool := run_command(Memory_Search{query = "nonexistent_aaa", role = "tool"}, ui)
	testing.expectf(t, r_rg_tool.ok && strings.contains(r_rg_tool.data, `"total":1`) && strings.contains(r_rg_tool.data, "nonexistent_aaa"), "exit-1 rg tool chunk must stay searchable: %s", r_rg_tool.data)

	// Now add nested pi subagent run (3 consecutive identical failing calls -> retry_pos 1,2,3 +
	// 1 multi-tool turn with dur_reliable=0 + ended_in_error=1), plus an artifact-only log and an old (past retention) subagent run!
	sub_path := fmt.tprintf("%s/sessions/--repo-alpha--/%s/runid-abc/run-1/session.jsonl", env.pi_agent, parent_stem)
	sub_jsonl := fmt.tprintf(
		`{{"type":"session","version":3,"id":"sub1","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"model_change","provider":"anthropic","modelId":"claude-sonnet-4-5"}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","timestamp":%d,"content":"Subagent secret_sub_canary_7711 task"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"sub_c1","name":"bash","arguments":{{"command":"sed -i 's/a/b/' src/a.txt"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"sub_c1","toolName":"bash","isError":true,"content":"sed: 1: \"s/a/b/\": invalid command code ,"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"sub_c2","name":"bash","arguments":{{"command":"sed -i 's/a/b/' src/a.txt"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"sub_c2","toolName":"bash","isError":true,"content":"sed: 1: \"s/a/b/\": invalid command code ,"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"sub_c3","name":"bash","arguments":{{"command":"sed -i 's/a/b/' src/a.txt"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"sub_c3","toolName":"bash","isError":true,"content":"sed: 1: \"s/a/b/\": invalid command code ,"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"sub_b1","name":"read","arguments":{{"path":"a.txt"}}}},{{"type":"toolCall","id":"sub_b2","name":"read","arguments":{{"path":"b.txt"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"sub_b1","toolName":"read","isError":false,"content":"ok"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"sub_b2","toolName":"read","isError":false,"content":"ok"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"stopReason":"error","errorMessage":"API rate limit exceeded","content":[]}}}}`+"\n",
		tc_iso_at(t0 + 100), env.proj,
		tc_iso_at(t0 + 101), (t0 + 101) * 1000,
		tc_iso_at(t0 + 102), (t0 + 102) * 1000,
		tc_iso_at(t0 + 102, 420), (t0 + 102) * 1000 + 420,
		tc_iso_at(t0 + 103), (t0 + 103) * 1000,
		tc_iso_at(t0 + 103, 500), (t0 + 103) * 1000 + 500,
		tc_iso_at(t0 + 104), (t0 + 104) * 1000,
		tc_iso_at(t0 + 104, 600), (t0 + 104) * 1000 + 600,
		tc_iso_at(t0 + 105), (t0 + 105) * 1000,
		tc_iso_at(t0 + 107), (t0 + 107) * 1000,
		tc_iso_at(t0 + 107), (t0 + 107) * 1000,
		tc_iso_at(t0 + 108), (t0 + 108) * 1000,
	)
	testing.expect(t, tk_write(sub_path, sub_jsonl))

	// Artifact-only directory (must be skipped!) and past-retention subagent (must be skipped at discovery!)
	art_path := fmt.tprintf("%s/sessions/--repo-alpha--/%s/subagent-artifacts/run-1/session.jsonl", env.pi_agent, parent_stem)
	testing.expect(t, tk_write(art_path, sub_jsonl))
	old_sub_path := fmt.tprintf("%s/sessions/--repo-alpha--/%s/runid-old/run-1/session.jsonl", env.pi_agent, parent_stem)
	testing.expect(t, tk_write(old_sub_path, sub_jsonl))
	tc_set_mtime(old_sub_path, now_s - i64(TOOL_CALLS_RETENTION_DAYS + 30) * 86400)

	r1 := run_command(Memory_Rebuild{full = false}, ui)
	testing.expectf(t, r1.ok, "incremental rebuild: %s", r1.error)

	// Verify subagent linkage, tool_calls, durations, retries, ended_in_error, zero FTS chunks!
	db, oerr = memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expectf(t, oerr == "" && db != nil, "reopen db: %s", oerr)
	if db != nil {
		real_parent := fs_real(parent_path)
		real_sub := fs_real(sub_path)
		real_art := fs_real(art_path)
		real_old_sub := fs_real(old_sub_path)
		want_parent_sid := memory_session_id(real_parent)

		testing.expect_value(t, tc_q_int(db, "SELECT is_subagent FROM sources WHERE path = ?1", real_sub), i64(1))
		testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(*) FROM sources WHERE path = ?1 AND parent_session_id = '%s' AND subagent_run = 'runid-abc/run-1'", want_parent_sid), real_sub), i64(1))
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM sources WHERE path = ?1", real_art), i64(0))
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM sources WHERE path = ?1", real_old_sub), i64(0))
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM chunks WHERE source_path = ?1", real_sub), i64(0))
		testing.expect_value(t, tc_q_int(db, "SELECT ended_in_error FROM session_stats WHERE source_path = ?1", real_sub), i64(1))
		testing.expect_value(t, tc_q_int(db, "SELECT max_err_streak FROM session_stats WHERE source_path = ?1", real_sub), i64(3))

		// Subagent tool_calls: 3 single-tool failing calls (dur_reliable=1, retry_pos 1,2,3) + 2 batch calls (dur_reliable=0)
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id WHERE s.path = ?1", real_sub), i64(5))
		testing.expect_value(t, tc_q_int(db, "SELECT MAX(retry_pos) FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id WHERE s.path = ?1", real_sub), i64(3))
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id WHERE s.path = ?1 AND tc.dur_reliable = 1", real_sub), i64(3))
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id WHERE s.path = ?1 AND tc.dur_reliable = 0", real_sub), i64(2))
		testing.expect_value(t, tc_q_int(db, "SELECT duration_ms FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id WHERE s.path = ?1 AND tc.retry_pos = 1", real_sub), i64(420))
	}

	// Legacy isolation: memory_search, memory_sessions, and curator North Star are completely unchanged by subagent runs;
	// session_clusters now surfaces subagent friction clusters with role attribution (Subagents v2 PR 2.5).
	r_search_sub := run_command(Memory_Search{query = "secret_sub_canary_7711"}, ui)
	testing.expect(t, r_search_sub.ok && strings.contains(r_search_sub.data, `"total":0`), "memory_search must not return subagent chunks")
	r_sess_after := run_command(Memory_Sessions{}, ui)
	r_clust_after := run_command(Session_Clusters{days = 30, min_support = 1}, ui)
	testing.expect_value(t, r_sess_after.data, r_sess_before.data)
	testing.expect(t, r_clust_after.ok && strings.contains(r_clust_after.data, `"cause":"err_streak"`), "session_clusters should surface subagent err_streak friction")
	_ = r_clust_before

	// Curator North Star & Policy Check also ignore subagents
	w7, _ := curator_query_north_star_sessions(now_s)
	testing.expect_value(t, w7.sessions, 1)
	testing.expect_value(t, w7.err_streak_sessions, 0)

	// Subagent transcript IS readable on demand via memory_read_session(session_id)!
	sub_sid := memory_session_id(fs_real(sub_path))
	r_read := run_command(Memory_Read_Session{session_id = sub_sid}, ui)
	testing.expectf(t, r_read.ok && strings.contains(r_read.data, "secret_sub_canary_7711"), "memory_read_session on subagent: ok=%v err=%s data=%s", r_read.ok, r_read.error, r_read.data)
}

// 4. Read-time bridge deduplication predicates (call-level & session-level):
//    twins counted once in either arrival order; Claude alone counted; pi deletion restores Claude
//    count; Claude mirrors stay searchable; session-level mirror threshold >= 50%.
@(test)
tool_calls_read_time_bridge_dedup_predicates :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "bridge-dedup")

	now_s := time.time_to_unix(time.now())
	t0 := now_s - 300
	ui := Caller{kind = .UI}

	make_claude_jsonl :: proc(cwd, prompt, tool_name, id1, id2: string, t0: i64, id3 := "") -> string {
		b := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&b,
			`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":%q}}}}`+"\n"+
			`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"tool_use","id":%q,"name":%q,"input":{{"command":"git status"}}}}]}}}}`+"\n"+
			`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":%q,"is_error":false,"content":"clean"}}]}}`+`}}`+"\n"+
			`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"tool_use","id":%q,"name":%q,"input":{{"command":"./build.sh test"}}}}]}}}}`+"\n"+
			`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":%q,"is_error":true,"content":"Command exited with code 1"}}]}}`+`}}`+"\n",
			cwd, tc_iso_at(t0), prompt,
			cwd, tc_iso_at(t0 + 1), id1, tool_name,
			cwd, tc_iso_at(t0 + 2), id1,
			cwd, tc_iso_at(t0 + 3), id2, tool_name,
			cwd, tc_iso_at(t0 + 4), id2,
		)
		if id3 != "" {
			fmt.sbprintf(&b,
				`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"tool_use","id":%q,"name":%q,"input":{{"command":"ls"}}}}]}}}}`+"\n"+
				`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":%q,"is_error":false,"content":"ok"}}]}}`+`}}`+"\n",
				cwd, tc_iso_at(t0 + 5), id3, tool_name,
				cwd, tc_iso_at(t0 + 6), id3,
			)
		}
		return strings.to_string(b)
	}
	make_pi_jsonl :: proc(cwd, prompt, id1, id2: string, t0: i64) -> string {
		b := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&b,
			`{{"type":"session","version":3,"id":"p1","timestamp":%q,"cwd":%q}}`+"\n"+
			`{{"type":"model_change","provider":"claude-bridge","modelId":"claude-sonnet-4-5"}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"user","timestamp":%d,"content":%q}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":%q,"name":"bash","arguments":{{"command":"git status"}}}}]}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":%q,"toolName":"bash","isError":false,"content":"clean"}}}}`+"\n",
			tc_iso_at(t0), cwd,
			tc_iso_at(t0), t0 * 1000, prompt,
			tc_iso_at(t0 + 1), (t0 + 1) * 1000, id1,
			tc_iso_at(t0 + 2), (t0 + 2) * 1000, id1,
		)
		if id2 != "" {
			fmt.sbprintf(&b,
				`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":%q,"name":"bash","arguments":{{"command":"./build.sh test"}}}}]}}}}`+"\n"+
				`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":%q,"toolName":"bash","isError":true,"content":"Command exited with code 1"}}}}`+"\n",
				tc_iso_at(t0 + 3), (t0 + 3) * 1000, id2,
				tc_iso_at(t0 + 4), (t0 + 4) * 1000, id2,
			)
		}
		return strings.to_string(b)
	}

	dedup_count_sql := fmt.tprintf("SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id WHERE %s", TOOL_CALLS_DEDUP_PREDICATE_SQL)
	mirror_check_sql := fmt.tprintf("SELECT CASE WHEN %s THEN 1 ELSE 0 END FROM sources s WHERE s.path = ?1", TOOL_CALLS_MIRROR_SESSION_PREDICATE_SQL)

	// Edge A: Real Claude Code session (no matching pi IDs) -> counted
	cl_real := fmt.tprintf("%s/projects/alpha/real-claude.jsonl", env.claude_a)
	testing.expect(t, tk_write(cl_real, make_claude_jsonl(env.proj, "real_claude_tok_01", "Bash", "toolu_real_claude_0001", "toolu_real_claude_0002", t0)))

	// Edge B: Claude session with mcp__custom-tools__ prefix alone (no pi twin) -> counted
	cl_mcp := fmt.tprintf("%s/projects/alpha/mcp-prefix-real.jsonl", env.claude_a)
	testing.expect(t, tk_write(cl_mcp, make_claude_jsonl(env.proj, "mcp_prefix_real_tok_02", "mcp__custom-tools__bash", "toolu_mcp_unique_0001", "toolu_mcp_unique_0002", t0 + 10)))

	// Edge C: Claude bridge log arrives BEFORE pi (Claude-first arrival order)
	cl_rev := fmt.tprintf("%s/projects/alpha/reverse-mirror.jsonl", env.claude_a)
	testing.expect(t, tk_write(cl_rev, make_claude_jsonl(env.proj, "rev_mirror_tok_03", "mcp__custom-tools__bash", "toolu_rev_shared_0001", "toolu_rev_shared_0002", t0 + 20)))

	// Edge D: pi + Claude mirror arrive together (pi-first arrival order)
	pi_fwd := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T10-01-00_fwd.jsonl", env.pi_agent)
	cl_fwd := fmt.tprintf("%s/projects/alpha/fwd-mirror.jsonl", env.claude_a)
	testing.expect(t, tk_write(pi_fwd, make_pi_jsonl(env.proj, "fwd_shared_tok_04", "toolu_fwd_shared_0001", "toolu_fwd_shared_0002", t0 + 30)))
	testing.expect(t, tk_write(cl_fwd, make_claude_jsonl(env.proj, "fwd_shared_tok_04", "mcp__custom-tools__bash", "toolu_fwd_shared_0001", "toolu_fwd_shared_0002", t0 + 30)))

	// Edge E: Partial overlap (1 of 3 Claude calls matches a pi call -> <50% -> NOT a mirror session, but the 1 twin is deduped)
	pi_part := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T10-02-00_part.jsonl", env.pi_agent)
	cl_part := fmt.tprintf("%s/projects/alpha/partial-claude.jsonl", env.claude_a)
	testing.expect(t, tk_write(pi_part, make_pi_jsonl(env.proj, "part_tok_05", "toolu_part_shared_001", "", t0 + 40)))
	testing.expect(t, tk_write(cl_part, make_claude_jsonl(env.proj, "part_tok_05", "mcp__custom-tools__bash", "toolu_part_shared_001", "toolu_part_only_00002", t0 + 40, "toolu_part_only_00003")))

	r1 := run_command(Memory_Rebuild{full = true}, ui)
	testing.expectf(t, r1.ok, "sync 1: %s", r1.error)

	db, oerr := memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr)
	if db != nil {
		// Stored rows: cl_real(2) + cl_mcp(2) + cl_rev(2) + pi_fwd(2) + cl_fwd(2) + pi_part(1) + cl_part(3) = 14
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls"), i64(14))
		// Deduplicated rows: 14 - cl_fwd(2) - cl_part_twin(1) = 11 unique calls
		testing.expect_value(t, tc_q_int(db, dedup_count_sql), i64(11))
		// Session-level mirror predicate
		testing.expect_value(t, tc_q_int(db, mirror_check_sql, fs_real(cl_real)), i64(0))
		testing.expect_value(t, tc_q_int(db, mirror_check_sql, fs_real(cl_mcp)), i64(0))
		testing.expect_value(t, tc_q_int(db, mirror_check_sql, fs_real(cl_rev)), i64(0)) // pi_rev not on disk yet
		testing.expect_value(t, tc_q_int(db, mirror_check_sql, fs_real(cl_fwd)), i64(1)) // 2/2 >= 50%
		testing.expect_value(t, tc_q_int(db, mirror_check_sql, fs_real(cl_part)), i64(0)) // 1/3 < 50%
	}

	// Claude mirrors stay searchable in memory_search (same as main)!
	r_s := run_command(Memory_Search{query = "fwd_shared_tok_04"}, ui)
	testing.expect(t, r_s.ok && strings.contains(r_s.data, `"harness":"pi"`) && strings.contains(r_s.data, `"harness":"claude"`), r_s.data)

	// Arrival order 2: pi_rev arrives AFTER cl_rev -> twins still counted once and cl_rev becomes a mirror!
	pi_rev := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T10-03-00_rev.jsonl", env.pi_agent)
	testing.expect(t, tk_write(pi_rev, make_pi_jsonl(env.proj, "rev_mirror_tok_03", "toolu_rev_shared_0001", "toolu_rev_shared_0002", t0 + 20)))
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)

	db, _ = memory_query_db_get(memory_db_path(), create_if_missing = false)
	if db != nil {
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls"), i64(16))
		testing.expect_value(t, tc_q_int(db, dedup_count_sql), i64(11)) // STILL 11 unique calls!
		testing.expect_value(t, tc_q_int(db, mirror_check_sql, fs_real(cl_rev)), i64(1))
	}

	// Delete pi_fwd -> Claude copy cl_fwd now counts in dedup query and is no longer a mirror!
	_ = os.remove(pi_fwd)
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)
	db, _ = memory_query_db_get(memory_db_path(), create_if_missing = false)
	if db != nil {
		testing.expect_value(t, tc_q_int(db, dedup_count_sql), i64(11)) // cl_fwd's 2 calls take over seamlessly!
		testing.expect_value(t, tc_q_int(db, mirror_check_sql, fs_real(cl_fwd)), i64(0))
		cl_fwd_dedup := fmt.tprintf("SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id WHERE s.path = ?1 AND %s", TOOL_CALLS_DEDUP_PREDICATE_SQL)
		testing.expect_value(t, tc_q_int(db, cl_fwd_dedup, fs_real(cl_fwd)), i64(2))
	}
}

// 5. Long-lived growing transcript crossing the tail window 3 times preserves every call exactly once (Supervisor #1).
@(test)
tool_calls_long_lived_growing_session_preserves_history :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "long-lived")

	// Force small streaming threshold so our synthetic transcript crosses into header+tail mode cleanly.
	// With max_fts=4000 and max_stream=6000, tail_cap = min(max_stream, max_fts) = 4000 bytes (~9 calls).
	// Growing by 6-7 calls (~2.7 KB) per sync pass overlaps every tail window, just like a >64 MB
	// production transcript growing by <16 MB per 60s sync interval.
	memory_max_transcript_bytes = 4000
	memory_max_stats_stream_bytes = 6000
	ui := Caller{kind = .UI}

	now_s := time.time_to_unix(time.now())
	t0 := now_s - 3600
	pi_path := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T09-00-00_long.jsonl", env.pi_agent)

	b := strings.builder_make(runtime.heap_allocator())
	defer strings.builder_destroy(&b)
	fmt.sbprintf(&b, `{{"type":"session","version":3,"id":"long1","timestamp":%q,"cwd":%q}}`+"\n", tc_iso_at(t0), env.proj)
	fmt.sbprintf(&b, `{{"type":"model_change","provider":"anthropic","modelId":"claude-sonnet-4-5"}}`+"\n")

	append_calls :: proc(b: ^strings.Builder, from_i, to_i: int, t0: i64) {
		for idx in from_i ..= to_i {
			ts_c := t0 + i64(idx * 10)
			ts_r := ts_c + 1
			fmt.sbprintf(
				b,
				`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"toolu_long_%06d","name":"bash","arguments":{{"command":"git status --step-%04d"}}}}]}}}}`+"\n"+
				`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"toolu_long_%06d","toolName":"bash","isError":false,"content":"ok %04d"}}}}`+"\n",
				tc_iso_at(ts_c), ts_c * 1000, idx, idx,
				tc_iso_at(ts_r), ts_r * 1000, idx, idx,
			)
		}
	}

	// Pass 1: 10 calls (~4.3 KB, under 6 KB stream cap -> full scan)
	append_calls(&b, 1, 10, t0)
	testing.expect(t, tk_write(pi_path, strings.to_string(b)))
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	real_pi := fs_real(pi_path)
	db, _ := memory_query_db_get(memory_db_path(), create_if_missing = false)
	rid1 := tc_q_int(db, "SELECT source_id FROM sources WHERE path = ?1", real_pi)
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(*) FROM tool_calls WHERE source_id = %d", rid1)), i64(10))

	// Pass 2: grow to 17 calls (~7.3 KB -> crosses 6 KB stream cap into header+tail partial scan)
	append_calls(&b, 11, 17, t0)
	testing.expect(t, tk_write(pi_path, strings.to_string(b)))
	tc_set_mtime(pi_path, now_s - 30)
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)

	db, _ = memory_query_db_get(memory_db_path(), create_if_missing = false)
	rid2 := tc_q_int(db, "SELECT source_id FROM sources WHERE path = ?1", real_pi)
	testing.expect_value(t, rid2, rid1)
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(*) FROM tool_calls WHERE source_id = %d", rid2)), i64(17))
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(DISTINCT call_id_hash) FROM tool_calls WHERE source_id = %d", rid2)), i64(17))

	// Pass 3: grow to 24 calls (~10.3 KB -> middle calls begin rotating out of header and tail)
	append_calls(&b, 18, 24, t0)
	testing.expect(t, tk_write(pi_path, strings.to_string(b)))
	tc_set_mtime(pi_path, now_s - 20)
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)

	db, _ = memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(*) FROM tool_calls WHERE source_id = %d", rid1)), i64(24))
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(DISTINCT call_id_hash) FROM tool_calls WHERE source_id = %d", rid1)), i64(24))

	// Pass 4: grow to 31 calls (~13.3 KB -> earlier tail calls completely outside both header and tail!)
	append_calls(&b, 25, 31, t0)
	testing.expect(t, tk_write(pi_path, strings.to_string(b)))
	tc_set_mtime(pi_path, now_s - 10)
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)

	db, _ = memory_query_db_get(memory_db_path(), create_if_missing = false)
	rid4 := tc_q_int(db, "SELECT source_id FROM sources WHERE path = ?1", real_pi)
	testing.expect_value(t, rid4, rid1)
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(*) FROM tool_calls WHERE source_id = %d", rid4)), i64(31))
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(DISTINCT call_id_hash) FROM tool_calls WHERE source_id = %d", rid4)), i64(31))
}

// 6. Additive v9 -> v10 migration preserves existing chunks/FTS live, backfills recent transcripts, and honors pass budget (Supervisor #2).
@(test)
tool_calls_additive_v9_to_v10_migration_and_backfill :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "v9-mig")

	now_s := time.time_to_unix(time.now())
	ui := Caller{kind = .UI}

	// Write two transcripts on disk: one recent (1d ago), one past retention.
	pi_recent := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-02T10-00-00_rec.jsonl", env.pi_agent)
	pi_old := fmt.tprintf("%s/sessions/--repo-alpha--/2026-09-01T10-00-00_old.jsonl", env.pi_agent)
	rec_t := now_s - 86400
	old_t := now_s - i64(TOOL_CALLS_RETENTION_DAYS + 30) * 86400
	make_one :: proc(cwd, tok, cid: string, ts: i64) -> string {
		return fmt.tprintf(
			`{{"type":"session","version":3,"id":"s","timestamp":%q,"cwd":%q}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"user","timestamp":%d,"content":"Discussion about %s"}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":%q,"name":"bash","arguments":{{"command":"git status"}}}}]}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":%q,"toolName":"bash","isError":false,"content":"ok"}}}}`+"\n",
			tc_iso_at(ts), cwd, tc_iso_at(ts), ts * 1000, tok,
			tc_iso_at(ts + 1), (ts + 1) * 1000, cid,
			tc_iso_at(ts + 2), (ts + 2) * 1000, cid,
		)
	}
	testing.expect(t, tk_write(pi_recent, make_one(env.proj, "v9_preserved_search_canary", "toolu_rec_00000001", rec_t)))
	testing.expect(t, tk_write(pi_old, make_one(env.proj, "v9_old_search_canary", "toolu_old_00000001", old_t)))
	tc_set_mtime(pi_recent, rec_t)
	tc_set_mtime(pi_old, old_t)

	real_rec := fs_real(pi_recent)
	real_old := fs_real(pi_old)
	st_rec, _ := os.stat(real_rec, context.temp_allocator)
	st_old, _ := os.stat(real_old, context.temp_allocator)
	rec_sb: posix.stat_t
	old_sb: posix.stat_t
	_ = posix.lstat(strings.clone_to_cstring(real_rec, context.temp_allocator), &rec_sb)
	_ = posix.lstat(strings.clone_to_cstring(real_old, context.temp_allocator), &old_sb)
	rec_stamp := stamp_of_stat(&rec_sb)
	old_stamp := stamp_of_stat(&old_sb)
	_ = st_rec; _ = st_old

	// Seed a genuine schema v9 database directly on disk using the frozen v9 DDL from origin/main.
	db_path := memory_db_path()
	{
		raw, err := sq.open_readwrite(db_path)
		testing.expect_value(t, err, "")
		testing.expect_value(t, sq.exec(raw, FROZEN_V9_SCHEMA_SQL), "")
		seed_sql := fmt.tprintf(`
			INSERT INTO sources VALUES ('%s','transcript','pi','','','%s','%s','%s','Recent V9',1,1,0,'',%d,%d,%d,%d);
			INSERT INTO sources VALUES ('%s','transcript','pi','','','%s','%s','%s','Old V9',1,1,0,'',%d,%d,%d,%d);
			INSERT INTO chunks(rowid,chunk_id,source_path,session_id,kind,harness,account_id,account_label,project_path,canonical_project,role,date,title,start_pos,end_pos,body)
			VALUES (1,'mem_0000000000000001','%s','%s','transcript','pi','','','%s','%s','user','2026-12-02','Recent V9',1,1,'User: Discussion about v9_preserved_search_canary');
			INSERT INTO transcript_fts(rowid, title, body) VALUES (1, 'Recent V9', 'User: Discussion about v9_preserved_search_canary');
		`,
			real_rec, env.proj, scope_canonical_project(env.proj), memory_session_id(real_rec), rec_stamp.mtime, rec_stamp.size, rec_stamp.inode, rec_t,
			real_old, env.proj, scope_canonical_project(env.proj), memory_session_id(real_old), old_stamp.mtime, old_stamp.size, old_stamp.inode, old_t,
			real_rec, memory_session_id(real_rec), env.proj, scope_canonical_project(env.proj),
		)
		testing.expect_value(t, sq.exec(raw, seed_sql), "")

		// Verify mid-migration crash/rollback leaves v9 completely intact and idempotently migratable!
		testing.expect_value(t, sq.begin_immediate(raw), "")
		testing.expect_value(t, memory_migrate_v9_to_v10(raw), "")
		sq.rollback(raw)
		testing.expect_value(t, memory_read_schema_version(raw), "9")
		sq.close(raw)
	}

	// Open DB via memory_open_db -> triggers in-place additive v9 -> v10 migration WITHOUT dropping chunks/FTS!
	rw, oerr := memory_open_db(db_path)
	testing.expectf(t, oerr == "" && rw != nil, "open & migrate v9->v10: %s", oerr)
	if rw != nil {
		testing.expect_value(t, tc_q_int(rw, "SELECT COUNT(*) FROM chunks"), i64(1))
		testing.expect_value(t, tc_q_int(rw, "SELECT tool_calls_ver FROM sources WHERE path = ?1", real_rec), i64(0))
		testing.expect_value(t, tc_q_int(rw, "SELECT COUNT(*) FROM tool_calls"), i64(0))
		sq.close(rw)
	}
	// Existing FTS search works IMMEDIATELY after migration, before backfill even runs!
	{
		ro, rerr := memory_query_db_get(db_path, create_if_missing = false)
		testing.expectf(t, rerr == "" && ro != nil, "ro query after v9->v10: %s", rerr)
		if ro != nil {
			testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM transcript_fts WHERE transcript_fts MATCH '\"v9_preserved_search_canary\"'"), i64(1))
		}
	}

	// Incremental backfill indexes recent transcript (within retention) and leaves the past-retention transcript untouched!
	r_inc := run_command(Memory_Rebuild{full = false}, ui)
	testing.expectf(t, r_inc.ok, "incremental backfill: %s", r_inc.error)
	ro, _ := memory_query_db_get(db_path, create_if_missing = false)
	testing.expect_value(t, tc_q_int(ro, "SELECT tool_calls_ver FROM sources WHERE path = ?1", real_rec), i64(TOOL_CALLS_SCHEMA_VER))
	testing.expect_value(t, tc_q_int(ro, "SELECT tool_calls_ver FROM sources WHERE path = ?1", real_old), i64(0))
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM tool_calls"), i64(1))
}

// 7. Privacy & redaction checks + retention pruning (Supervisor #9).
@(test)
tool_calls_privacy_redaction_and_retention :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "privacy")

	now_s := time.time_to_unix(time.now())
	t0 := now_s - 120
	ui := Caller{kind = .UI}

	pi_path := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T12-00-00_priv.jsonl", env.pi_agent)
	pi_jsonl := fmt.tprintf(
		`{{"type":"session","version":3,"id":"priv1","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"toolu_priv_000001","name":"bash","arguments":{{"command":"cat ~/.ssh/id_rsa"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"toolu_priv_000001","toolName":"bash","isError":true,"content":"cat: ~/.ssh/id_rsa: Permission denied SECRET_SSH_CANARY_991"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"toolu_priv_000002","name":"bash","arguments":{{"command":"sops -d secrets.yaml"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"toolu_priv_000002","toolName":"bash","isError":true,"content":"sops error SECRET_SOPS_CANARY_992"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"toolu_priv_000003","name":"bash","arguments":{{"command":"curl -H 'Authorization: Bearer sk-live-secret99999999999999' https://example.com"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"toolu_priv_000003","toolName":"bash","isError":true,"content":"Error: failed for alice@secret.example with token Bearer sk-live-secret99999999999999 and -----BEGIN RSA PRIVATE KEY-----\nMIIEowPRIVKEYCANARY\n-----END RSA PRIVATE KEY-----"}}}}`+"\n",
		tc_iso_at(t0), env.proj,
		tc_iso_at(t0 + 1), (t0 + 1) * 1000,
		tc_iso_at(t0 + 2), (t0 + 2) * 1000,
		tc_iso_at(t0 + 3), (t0 + 3) * 1000,
		tc_iso_at(t0 + 4), (t0 + 4) * 1000,
		tc_iso_at(t0 + 5), (t0 + 5) * 1000,
		tc_iso_at(t0 + 6), (t0 + 6) * 1000,
	)
	testing.expect(t, tk_write(pi_path, pi_jsonl))
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	db, _ := memory_query_db_get(memory_db_path(), create_if_missing = false)
	// Secret-path command (`cat ~/.ssh/id_rsa`) collapses to `<secret_redacted>` + arg_hash=0;
	// denylist-only command (`sops -d secrets.yaml`) keeps its template (`bash:sops`).
	testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls tc JOIN tool_strings op ON op.id = tc.op_id WHERE op.val = '<secret_redacted>' AND tc.arg_hash = 0"), i64(1))
	testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls tc JOIN tool_strings op ON op.id = tc.op_id WHERE op.val = 'bash:sops'"), i64(1))

	// Check every stored string in tool_strings for leaks!
	for leak in ([]string{"id_rsa", "secrets.yaml", "SECRET_SSH_CANARY_991", "SECRET_SOPS_CANARY_992", "sk-live-secret99999999999999", "alice@secret.example", "MIIEowPRIVKEYCANARY"}) {
		testing.expectf(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(*) FROM tool_strings WHERE instr(val, '%s') > 0", leak)) == 0, "tool_strings leaked %q", leak)
	}

	// Test daily-gated retention pruning + ts_ms = 0 expiry via memory_prune_expired_tool_calls.
	rw, _ := sq.open_readwrite(memory_db_path())
	if rw != nil {
		// Pin the prune clock to meta.tool_calls_last_prune_s recorded by Memory_Rebuild above,
		// rather than pre-rebuild now_s (a 1 s wall-clock tick during rebuild makes now_s < last_s).
		last_prune_s := tc_q_int(rw, "SELECT CAST(value AS INTEGER) FROM meta WHERE key = 'tool_calls_last_prune_s'")
		testing.expect(t, last_prune_s > 0, "Memory_Rebuild must record meta.tool_calls_last_prune_s")
		old_ms := (last_prune_s - i64(TOOL_CALLS_RETENTION_DAYS + 5) * 86400) * 1000
		_ = sq.exec(rw, fmt.tprintf("UPDATE tool_calls SET ts_ms = %d WHERE id = (SELECT MIN(id) FROM tool_calls);", old_ms))
		_ = sq.exec(rw, "INSERT INTO tool_calls(source_id, ts_ms, tool_id, op_id) VALUES (1, 0, 1, 1);")
		// Same day: gated by meta.tool_calls_last_prune_s -> zero scans / zero pruned!
		pruned_same, perr0 := memory_prune_expired_tool_calls(rw, last_prune_s)
		testing.expect_value(t, perr0, "")
		testing.expect_value(t, pruned_same, 0)
		testing.expect_value(t, tc_q_int(rw, "SELECT COUNT(*) FROM tool_calls"), i64(4))
		// Next day: prunes 1 old row + 1 ts_ms=0 row cleanly!
		pruned, perr := memory_prune_expired_tool_calls(rw, last_prune_s + 86400)
		testing.expect_value(t, perr, "")
		testing.expect_value(t, pruned, 2)
		testing.expect_value(t, tc_q_int(rw, "SELECT COUNT(*) FROM tool_calls"), i64(2))
		sq.close(rw)
	}
}

// 8. Scale, performance (perf_expect), pass-budget pause, and measured bytes/row on 500 subagents + 50 shadows (10,000 tool calls).
@(test)
tool_calls_perf_and_row_size_10000 :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "perf-10k")

	now_s := time.time_to_unix(time.now())
	t0 := now_s - 3600

	// Build 500 nested pi subagent runs × 20 tool calls each = 10,000 tool calls,
	// plus 50 Claude bridge shadow logs mirroring the first 50 subagents (must all deduplicate to 0!).
	parent_stem := "2026-12-01T08-00-00_perfparent"
	cmds := [?]string{
		"git status", "git diff --stat", "./build.sh test", "python3 -m pytest tests/",
		"rg needle src/", "ls src/core", "odin check src/core", "sed -i 's/a/b/' a.txt",
	}
	models := [?]string{"claude-sonnet-4-5", "claude-opus-4-5", "gpt-5.4"}

	sb := strings.builder_make(runtime.heap_allocator())
	defer strings.builder_destroy(&sb)
	cb := strings.builder_make(runtime.heap_allocator())
	defer strings.builder_destroy(&cb)

	for s_i in 0 ..< 500 {
		strings.builder_reset(&sb)
		m := models[s_i % len(models)]
		base_t := t0 + i64(s_i * 5)
		fmt.sbprintf(&sb, `{{"type":"session","version":3,"id":"sub_%d","timestamp":%q,"cwd":%q}}`+"\n", s_i, tc_iso_at(base_t), env.proj)
		fmt.sbprintf(&sb, `{{"type":"model_change","provider":"anthropic","modelId":%q}}`+"\n", m)

		make_shadow := s_i < 50
		if make_shadow do strings.builder_reset(&cb)

		for c_i in 0 ..< 20 {
			cid := fmt.tprintf("toolu_perf_%04d_%04d", s_i, c_i)
			cmd := cmds[(s_i + c_i) % len(cmds)]
			is_err := (c_i == 19) && (s_i % 2 == 0) // 250 errors (~2.5% realistic rate)
			out := is_err ? "sed: 1: \"s/a/b/\": invalid command code ," : "ok"
			ts_c := (base_t + i64(c_i)) * 1000
			ts_r := ts_c + i64(50 + (c_i * 37) % 900)
			fmt.sbprintf(
				&sb,
				`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":%q,"name":"bash","arguments":{{"command":%q}}}}]}}`+`}}`+"\n"+
				`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":%q,"toolName":"bash","isError":%v,"content":%q}}}}`+"\n",
				tc_iso_at(base_t + i64(c_i)), ts_c, cid, cmd,
				tc_iso_at(base_t + i64(c_i), 100), ts_r, cid, is_err, out,
			)
			if make_shadow {
				fmt.sbprintf(
					&cb,
					`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","model":%q,"content":[{{"type":"tool_use","id":%q,"name":"mcp__custom-tools__bash","input":{{"command":%q}}}}]}}`+`}}`+"\n"+
					`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":%q,"is_error":%v,"content":%q}}]}}}}`+"\n",
					env.proj, tc_iso_at(base_t + i64(c_i)), m, cid, cmd,
					env.proj, tc_iso_at(base_t + i64(c_i), 100), cid, is_err, out,
				)
			}
		}

		sub_p := fmt.tprintf("%s/sessions/--repo-alpha--/%s/r%04d/run-1/session.jsonl", env.pi_agent, parent_stem, s_i)
		testing.expect(t, tk_write(sub_p, strings.to_string(sb)))
		if make_shadow {
			sh_p := fmt.tprintf("%s/projects/alpha/shadow-%04d.jsonl", env.claude_a, s_i)
			testing.expect(t, tk_write(sh_p, strings.to_string(cb)))
		}
	}

	// Verify pass-budget pause triggers when budgeted=true and budget is tiny (resumable across passes).
	memory_sync_pass_budget = 1 * time.Nanosecond
	job_b := memory_sync_job_make(full = true, budgeted = true)
	defer memory_sync_job_free(job_b)
	bstats, berr := memory_sync_run_job(job_b)
	testing.expectf(t, berr == "", "budgeted sync error: %s", berr)
	testing.expect(t, bstats.budget_paused, "budgeted sync must pause when pass budget expires")
	testing.expect(t, bstats.indexed > 0 && bstats.indexed < 550, "budgeted sync must stop before indexing all 550 files")

	// Measure full cold backfill on the calling thread via memory_sync_run_job so thread_cpu_now captures all indexing CPU!
	memory_sync_pass_budget = MEMORY_SYNC_PASS_BUDGET
	job := memory_sync_job_make(full = true, budgeted = false)
	defer memory_sync_job_free(job)
	wall0 := time.tick_now()
	cpu0 := thread_cpu_now()
	stats, serr := memory_sync_run_job(job)
	cpu_took := thread_cpu_since(cpu0)
	wall_took := time.tick_since(wall0)

	testing.expectf(t, serr == "", "perf sync error: %s", serr)
	perf_expect(t, "tool_calls_index_500_subagents_50_shadows_10k_calls", cpu_took, 4500 * time.Millisecond)

	// Verify exact counts & measure tool_calls bytes/row (table + all 4 indexes via used-page delta).
	db_path := memory_db_path()
	rw, oerr := sq.open_readwrite(db_path)
	testing.expectf(t, oerr == "" && rw != nil, "open db for size check: %s", oerr)
	if rw != nil {
		tc_count := tc_q_int(rw, "SELECT COUNT(*) FROM tool_calls")
		dedup_sql := fmt.tprintf("SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id WHERE %s", TOOL_CALLS_DEDUP_PREDICATE_SQL)
		dedup_count := tc_q_int(rw, dedup_sql)
		testing.expect_value(t, tc_count, i64(11_000)) // 500 subagents*20 + 50 Claude mirrors*20
		testing.expect_value(t, dedup_count, i64(10_000)) // read-time dedup removes all 1,000 mirror rows

		page_sz := tc_q_int(rw, "PRAGMA page_size")
		used_with := tc_q_int(rw, "PRAGMA page_count") - tc_q_int(rw, "PRAGMA freelist_count")

		testing.expect_value(t, sq.exec(rw, "DROP TABLE tool_calls; DROP TABLE tool_strings;"), "")
		used_without := tc_q_int(rw, "PRAGMA page_count") - tc_q_int(rw, "PRAGMA freelist_count")
		sq.close(rw)

		tc_bytes := (used_with - used_without) * page_sz
		bpr := f64(tc_bytes) / f64(tc_count)
		testing.expect(t, tc_bytes > 0, "tool_calls table+indexes size must be > 0")
		fmt.printfln(
			"METRIC tool_calls_10k: rows=%d dedup=%d indexed=%d cpu=%.1fms wall=%.1fms used_pages=%d->%d(sz=%d) tc_bytes=%d bytes_per_row=%.1f",
			tc_count, dedup_count, stats.indexed,
			f64(cpu_took) / f64(time.Millisecond),
			f64(wall_took) / f64(time.Millisecond),
			used_with, used_without, page_sz,
			tc_bytes, bpr,
		)
	}
}

// Frozen verbatim v9 schema creation & drop SQL from origin/main (before v10).
@(private = "file")
FROZEN_V9_SCHEMA_SQL :: `
	CREATE TABLE IF NOT EXISTS meta (
		key TEXT PRIMARY KEY,
		value TEXT NOT NULL
	);
	CREATE TABLE IF NOT EXISTS sources (
		path TEXT PRIMARY KEY,
		kind TEXT NOT NULL,
		harness TEXT NOT NULL DEFAULT '',
		account_id TEXT NOT NULL,
		account_label TEXT NOT NULL,
		project_path TEXT NOT NULL,
		canonical_project TEXT NOT NULL DEFAULT '',
		session_id TEXT NOT NULL DEFAULT '',
		title TEXT NOT NULL,
		turn_count INTEGER NOT NULL DEFAULT 0,
		chunks_complete INTEGER NOT NULL DEFAULT 0,
		skipped_oversized_lines INTEGER NOT NULL DEFAULT 0,
		episode_summary TEXT NOT NULL DEFAULT '',
		mtime_ns INTEGER NOT NULL,
		size INTEGER NOT NULL,
		inode INTEGER NOT NULL DEFAULT 0,
		updated_at INTEGER NOT NULL
	);
	CREATE INDEX IF NOT EXISTS idx_sources_session_id ON sources(session_id);
	CREATE TABLE IF NOT EXISTS chunks (
		rowid INTEGER PRIMARY KEY,
		chunk_id TEXT UNIQUE NOT NULL,
		source_path TEXT NOT NULL,
		session_id TEXT NOT NULL DEFAULT '',
		kind TEXT NOT NULL,
		harness TEXT NOT NULL DEFAULT '',
		account_id TEXT NOT NULL,
		account_label TEXT NOT NULL,
		project_path TEXT NOT NULL,
		canonical_project TEXT NOT NULL DEFAULT '',
		role TEXT NOT NULL DEFAULT '',
		date TEXT NOT NULL,
		title TEXT NOT NULL,
		start_pos INTEGER NOT NULL,
		end_pos INTEGER NOT NULL,
		body TEXT NOT NULL
	);
	CREATE INDEX IF NOT EXISTS idx_chunks_source ON chunks(source_path, start_pos);
	CREATE INDEX IF NOT EXISTS idx_chunks_session_pos ON chunks(session_id, start_pos);
	CREATE INDEX IF NOT EXISTS idx_chunks_scope ON chunks(kind, harness, account_id, canonical_project, date);
	CREATE VIRTUAL TABLE IF NOT EXISTS curated_fts USING fts5(
		title, body, content='chunks', content_rowid='rowid',
		tokenize='porter unicode61 remove_diacritics 2'
	);
	CREATE VIRTUAL TABLE IF NOT EXISTS transcript_fts USING fts5(
		title, body, content='', contentless_delete=1,
		tokenize='porter unicode61 remove_diacritics 2'
	);
	CREATE VIRTUAL TABLE IF NOT EXISTS tool_fts USING fts5(
		title, body, content='', contentless_delete=1,
		tokenize='porter unicode61 remove_diacritics 2'
	);
	CREATE TABLE IF NOT EXISTS session_stats (
		source_path TEXT PRIMARY KEY,
		session_id TEXT NOT NULL DEFAULT '',
		harness TEXT NOT NULL DEFAULT '',
		account_id TEXT NOT NULL DEFAULT '',
		project_root TEXT NOT NULL DEFAULT '',
		model TEXT NOT NULL DEFAULT '',
		title TEXT NOT NULL DEFAULT '',
		date_ts INTEGER NOT NULL DEFAULT 0,
		turn_count INTEGER NOT NULL DEFAULT 0,
		tool_calls INTEGER NOT NULL DEFAULT 0,
		max_err_streak INTEGER NOT NULL DEFAULT 0,
		max_identical_call_streak INTEGER NOT NULL DEFAULT 0,
		interrupts INTEGER NOT NULL DEFAULT 0,
		failed_then_succeeded INTEGER NOT NULL DEFAULT 0,
		repeated_prompts INTEGER NOT NULL DEFAULT 0,
		papercut_count INTEGER NOT NULL DEFAULT 0
	);
	CREATE INDEX IF NOT EXISTS idx_session_stats_session_id ON session_stats(session_id);
	CREATE INDEX IF NOT EXISTS idx_session_stats_scope ON session_stats(harness, account_id, project_root, model, date_ts);
	CREATE INDEX IF NOT EXISTS idx_session_stats_date_harness ON session_stats(date_ts, harness, project_root, model);
	INSERT OR REPLACE INTO meta(key, value) VALUES ('schema_version', '9');
	INSERT OR REPLACE INTO meta(key, value) VALUES ('turn_numbering_version', '2');
`

@(private = "file")
FROZEN_V9_DROP_SQL :: `
	DROP TABLE IF EXISTS chunks_fts;
	DROP TABLE IF EXISTS curated_fts;
	DROP TABLE IF EXISTS transcript_fts;
	DROP TABLE IF EXISTS tool_fts;
	DROP TABLE IF EXISTS chunks;
	DROP TABLE IF EXISTS sources;
	DROP TABLE IF EXISTS session_stats;
	DELETE FROM meta WHERE key IN ('schema_version', 'turn_numbering_version');
`

// 9. Review A1 & A-backfill: downgrade->re-upgrade self-validation, rollback safety, tool-calls-only backfill, skip Codex/Copilot.
@(test)
tool_calls_review_a_downgrade_and_backfill :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "rev-a-mig")

	now_s := time.time_to_unix(time.now())
	t0 := now_s - 600
	ui := Caller{kind = .UI}

	// Build a live v10 DB with a pi bridge session P and an old (past retention) real Claude session R.
	pi_p := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-02T10-00-00_bridgep.jsonl", env.pi_agent)
	cl_r := fmt.tprintf("%s/projects/alpha/old-real-claude.jsonl", env.claude_a)
	pi_jsonl := fmt.tprintf(
		`{{"type":"session","version":3,"id":"bp1","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"toolu_downgrade_0001","name":"bash","arguments":{{"command":"git status"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"toolu_downgrade_0001","toolName":"bash","isError":false,"content":"ok"}}}}`+"\n",
		tc_iso_at(t0), env.proj,
		tc_iso_at(t0 + 1), (t0 + 1) * 1000,
		tc_iso_at(t0 + 2), (t0 + 2) * 1000,
	)
	old_t := now_s - i64(TOOL_CALLS_RETENTION_DAYS + 30) * 86400
	cl_jsonl := fmt.tprintf(
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"old_real_claude_canary"}}}}`+"\n"+
		`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","id":"msg_r1","model":"claude-sonnet-4-5","content":[{{"type":"tool_use","id":"toolu_unrelated_9999","name":"Bash","input":{{"command":"ls"}}}}]}}}}`+"\n"+
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_unrelated_9999","is_error":false,"content":"a"}}]}}`+`}}`+"\n",
		env.proj, tc_iso_at(old_t),
		env.proj, tc_iso_at(old_t + 1),
		env.proj, tc_iso_at(old_t + 2),
	)
	testing.expect(t, tk_write(pi_p, pi_jsonl))
	testing.expect(t, tk_write(cl_r, cl_jsonl))
	tc_set_mtime(cl_r, old_t)

	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	// Record deterministic source_id before downgrade and verify it stays identical across rebuilds!
	db_path := memory_db_path()
	real_pi := fs_real(pi_p)
	real_cl := fs_real(cl_r)
	sid_pi_before: i64 = 0
	sid_cl_before: i64 = 0
	{
		ro0, _ := memory_query_db_get(db_path, create_if_missing = false)
		sid_pi_before = tc_q_int(ro0, "SELECT source_id FROM sources WHERE path = ?1", real_pi)
		sid_cl_before = tc_q_int(ro0, "SELECT source_id FROM sources WHERE path = ?1", real_cl)
		testing.expect_value(t, sid_pi_before, memory_source_id_for_path(real_pi))
		testing.expect_value(t, sid_cl_before, memory_source_id_for_path(real_cl))
		testing.expect(t, sid_pi_before > 0 && sid_cl_before > 0 && sid_pi_before != sid_cl_before, "distinct positive hash ids")
	}

	// Simulate downgrade to v9 core: run FROZEN_V9_DROP_SQL + FROZEN_V9_SCHEMA_SQL,
	// inserting cl_r at rowid 1.
	memory_query_db_close()
	cl_sb: posix.stat_t
	_ = posix.lstat(strings.clone_to_cstring(real_cl, context.temp_allocator), &cl_sb)
	cl_st := stamp_of_stat(&cl_sb)
	{
		raw, oerr := sq.open_readwrite(db_path)
		testing.expect_value(t, oerr, "")
		testing.expect_value(t, sq.exec(raw, FROZEN_V9_DROP_SQL), "")
		testing.expect_value(t, sq.exec(raw, FROZEN_V9_SCHEMA_SQL), "")
		ins_sql := fmt.tprintf(
			`INSERT INTO sources(rowid,path,kind,harness,account_id,account_label,project_path,canonical_project,session_id,title,turn_count,chunks_complete,skipped_oversized_lines,episode_summary,mtime_ns,size,inode,updated_at) VALUES (1,'%s','transcript','claude','','','%s','%s','%s','Old Real',1,1,0,'',%d,%d,%d,%d);
			 INSERT INTO chunks(rowid,chunk_id,source_path,session_id,kind,harness,account_id,account_label,project_path,canonical_project,role,date,title,start_pos,end_pos,body) VALUES (77,'mem_0000000000000077','%s','%s','transcript','claude','','','%s','%s','user','2026-09-01','Old Real',1,1,'User: old_real_claude_canary');
			 INSERT INTO transcript_fts(rowid,title,body) VALUES (77,'Old Real','User: old_real_claude_canary');`,
			real_cl, env.proj, scope_canonical_project(env.proj), memory_session_id(real_cl), cl_st.mtime, cl_st.size, cl_st.inode, old_t,
			real_cl, memory_session_id(real_cl), env.proj, scope_canonical_project(env.proj),
		)
		testing.expect_value(t, sq.exec(raw, ins_sql), "")
		sq.close(raw)
	}

	// Re-open with v10 core: stale tool_calls from before downgrade MUST be wiped immediately!
	rw, oerr := memory_open_db(db_path)
	testing.expectf(t, oerr == "" && rw != nil, "re-upgrade open: %s", oerr)
	if rw != nil {
		testing.expect_value(t, tc_q_int(rw, "SELECT COUNT(*) FROM tool_calls"), i64(0))
		sq.close(rw)
	}

	// Full rebuild produces the EXACT same deterministic source_ids!
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)
	ro, _ := memory_query_db_get(db_path, create_if_missing = false)
	testing.expect_value(t, tc_q_int(ro, "SELECT source_id FROM sources WHERE path = ?1", real_pi), sid_pi_before)
	testing.expect_value(t, tc_q_int(ro, "SELECT source_id FROM sources WHERE path = ?1", real_cl), sid_cl_before)

	// Backfill: verify tool-calls-only backfill preserves existing search entries EVEN WHEN chunks_complete = 0
	// (chunk rowid stays 88!) and skips Codex sources that produce no tool_calls yet.
	pi_sb: posix.stat_t
	_ = posix.lstat(strings.clone_to_cstring(real_pi, context.temp_allocator), &pi_sb)
	pi_st := stamp_of_stat(&pi_sb)
	codex_p := fmt.tprintf("%s/sessions/2026/12/02/rollout-2026-12-02T10-00-00-c1.jsonl", env.codex_home)
	codex_jsonl := fmt.tprintf(`{{"timestamp":%q,"type":"session_meta","payload":{{"id":"c1","cwd":%q}}}}`+"\n"+`{{"timestamp":%q,"type":"event_msg","payload":{{"type":"user_message","message":"codex_backfill_skip_canary"}}}}`+"\n", tc_iso_at(t0), env.proj, tc_iso_at(t0 + 1))
	testing.expect(t, tk_write(codex_p, codex_jsonl))
	real_cx := fs_real(codex_p)
	cx_sb: posix.stat_t
	_ = posix.lstat(strings.clone_to_cstring(real_cx, context.temp_allocator), &cx_sb)
	cx_st := stamp_of_stat(&cx_sb)

	memory_query_db_close()
	{
		raw, _ := sq.open_readwrite(db_path)
		testing.expect_value(t, sq.exec(raw, FROZEN_V9_DROP_SQL), "")
		testing.expect_value(t, sq.exec(raw, FROZEN_V9_SCHEMA_SQL), "")
		// Note chunks_complete = 0 on real_pi (testing unchanged stamp keeps chunks without chunks_complete gate!)
		seed := fmt.tprintf(
			`INSERT INTO sources VALUES ('%s','transcript','pi','','','%s','%s','%s','Pi Backfill',1,0,0,'',%d,%d,%d,%d);
			 INSERT INTO chunks(rowid,chunk_id,source_path,session_id,kind,harness,account_id,account_label,project_path,canonical_project,role,date,title,start_pos,end_pos,body) VALUES (88,'mem_0000000000000088','%s','%s','transcript','pi','','','%s','%s','user','2026-12-02','Pi Backfill',1,1,'User: preserved_v9_chunk_body');
			 INSERT INTO transcript_fts(rowid,title,body) VALUES (88,'Pi Backfill','User: preserved_v9_chunk_body');
			 INSERT INTO sources VALUES ('%s','transcript','codex','','','%s','%s','%s','Codex Keep',1,1,0,'',%d,%d,%d,%d);`,
			real_pi, env.proj, scope_canonical_project(env.proj), memory_session_id(real_pi), pi_st.mtime, pi_st.size, pi_st.inode, t0,
			real_pi, memory_session_id(real_pi), env.proj, scope_canonical_project(env.proj),
			real_cx, env.proj, scope_canonical_project(env.proj), memory_session_id(real_cx), cx_st.mtime, cx_st.size, cx_st.inode, t0,
		)
		testing.expect_value(t, sq.exec(raw, seed), "")
		sq.close(raw)
	}
	// Review 3 #3: an unchanged v9 source made unreadable (chmod 000) during tool-calls-only backfill
	// MUST keep its chunks/FTS and remain searchable; once readable again, its tool_calls are filled!
	_ = posix.chmod(strings.clone_to_cstring(pi_p, context.temp_allocator), {})
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)
	ro, _ = memory_query_db_get(db_path, create_if_missing = false)
	testing.expect_value(t, tc_q_int(ro, "SELECT rowid FROM chunks WHERE source_path = ?1", real_pi), i64(88))
	r_unreadable := run_command(Memory_Search{query = "preserved_v9_chunk_body"}, ui)
	testing.expectf(t, r_unreadable.ok && strings.contains(r_unreadable.data, `"total":1`), "unreadable unchanged backfill source must stay searchable: %s", r_unreadable.data)
	testing.expect_value(t, tc_q_int(ro, "SELECT tool_calls_ver FROM sources WHERE path = ?1", real_pi), i64(0))
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM tool_calls"), i64(0))

	_ = posix.chmod(strings.clone_to_cstring(pi_p, context.temp_allocator), {.IRUSR, .IWUSR})
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)
	ro, _ = memory_query_db_get(db_path, create_if_missing = false)
	// Chunk rowid 88 and its FTS entry MUST be untouched even though chunks_complete = 0!
	testing.expect_value(t, tc_q_int(ro, "SELECT rowid FROM chunks WHERE source_path = ?1", real_pi), i64(88))
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM transcript_fts WHERE transcript_fts MATCH '\"preserved_v9_chunk_body\"'"), i64(1))
	testing.expect_value(t, tc_q_int(ro, "SELECT source_id FROM sources WHERE path = ?1", real_pi), sid_pi_before)
	testing.expect_value(t, tc_q_int(ro, "SELECT tool_calls_ver FROM sources WHERE path = ?1", real_pi), i64(TOOL_CALLS_SCHEMA_VER))
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM tool_calls WHERE source_id = ?1", fmt.tprintf("%d", sid_pi_before)), i64(1))
	// Codex source must NOT be re-parsed during backfill (tool_calls_ver stays 0 until Codex PR lands!)
	testing.expect_value(t, tc_q_int(ro, "SELECT tool_calls_ver FROM sources WHERE path = ?1", real_cx), i64(0))
}

// 10. Integrity edges: per-parse cap preserves tail history, transient read error keeps history,
//     refresh-path deterministic source_id, source_id collision skip, and subagent removal by lstat/age while truncated.
@(test)
tool_calls_review_a_integrity_edges :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "rev-a-edges")
	old_per_parse := tool_calls_max_per_parse
	old_dir_max := memory_dir_max_entries
	old_sub_max := memory_subagent_walk_max_entries
	defer {
		tool_calls_max_per_parse = old_per_parse
		memory_dir_max_entries = old_dir_max
		memory_subagent_walk_max_entries = old_sub_max
	}

	now_s := time.time_to_unix(time.now())
	t0 := now_s - 3600
	ui := Caller{kind = .UI}

	// A2: per-parse cap = 5 on a partial-scan tail holding 8 calls must NOT delete earlier kept rows!
	memory_max_transcript_bytes = 3500
	memory_max_stats_stream_bytes = 5000
	tool_calls_max_per_parse = 5

	pi_cap := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T09-00-00_cap.jsonl", env.pi_agent)
	b := strings.builder_make(runtime.heap_allocator())
	defer strings.builder_destroy(&b)
	fmt.sbprintf(&b, `{{"type":"session","version":3,"id":"cap1","timestamp":%q,"cwd":%q}}`+"\n", tc_iso_at(t0), env.proj)
	add_n :: proc(b: ^strings.Builder, a, z: int, t0: i64) {
		for idx in a ..= z {
			ts := t0 + i64(idx * 10)
			fmt.sbprintf(
				b,
				`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"toolu_cap_%06d","name":"bash","arguments":{{"command":"git status --s-%04d"}}}}]}}}}`+"\n"+
				`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"toolu_cap_%06d","toolName":"bash","isError":false,"content":"ok"}}}}`+"\n",
				tc_iso_at(ts), ts * 1000, idx, idx,
				tc_iso_at(ts + 1), (ts + 1) * 1000, idx,
			)
		}
	}
	// Pass 1: 5 calls -> 5 rows stored
	add_n(&b, 1, 5, t0)
	testing.expect(t, tk_write(pi_cap, strings.to_string(b)))
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)
	// Pass 2: grow to 10 calls (small enough to fit in full/tail, 5 new calls) -> 10 rows? Wait: full scan replaces, so grow past 5KB first in 2 steps:
	add_n(&b, 6, 15, t0) // ~6.5 KB -> triggers partial scan (header + 3.5 KB tail holding ~8 calls > cap 5!)
	testing.expect(t, tk_write(pi_cap, strings.to_string(b)))
	tc_set_mtime(pi_cap, now_s - 30)
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)
	// Pass 3: add 2 more calls (16..17); tail holds ~8 calls (10..17) > cap 5 (keeps 13..17).
	// Calls 11 & 12 were ALREADY stored in Pass 2; A2 bug deleted them because tail_min_ts_ms used dropped call 10!
	add_n(&b, 16, 17, t0)
	testing.expect(t, tk_write(pi_cap, strings.to_string(b)))
	tc_set_mtime(pi_cap, now_s - 20)
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)
	ro, _ := memory_query_db_get(memory_db_path(), create_if_missing = false)
	// Calls 1..5 (from pass 1) + 11..15 (from pass 2) + 16..17 (from pass 3) = 12 rows (at minimum calls 11 & 12 MUST survive!).
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM tool_calls"), i64(12))

	// Reset caps for remaining checks
	memory_max_transcript_bytes = MEMORY_MAX_TRANSCRIPT_BYTES
	memory_max_stats_stream_bytes = MEMORY_MAX_STATS_STREAM_BYTES
	tool_calls_max_per_parse = TOOL_CALLS_MAX_PER_PARSE

	// A-notes: transient read failure (chmod 000 on existing file) must NOT delete stored tool_calls!
	_ = posix.chmod(strings.clone_to_cstring(pi_cap, context.temp_allocator), {})
	tc_set_mtime(pi_cap, now_s - 10)
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)
	ro, _ = memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM tool_calls"), i64(12))
	_ = posix.chmod(strings.clone_to_cstring(pi_cap, context.temp_allocator), {.IRUSR, .IWUSR})

	// Refresh-path source_id: modifying an indexed transcript and calling Memory_Open exercises the
	// main-thread refresh path and assigns the deterministic path-hash source_id (never 1!).
	ref_p := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T08-00-00_refresh.jsonl", env.pi_agent)
	ref_v1 := fmt.tprintf(
		`{{"type":"session","version":3,"id":"ref1","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","timestamp":%d,"content":"refresh_path_id_canary_v1"}}}}`+"\n",
		tc_iso_at(t0), env.proj, tc_iso_at(t0 + 1), (t0 + 1) * 1000,
	)
	testing.expect(t, tk_write(ref_p, ref_v1))
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)
	r_find := run_command(Memory_Search{query = "refresh_path_id_canary_v1"}, ui)
	testing.expect(t, r_find.ok && strings.contains(r_find.data, `"id":"`), r_find.data)
	chunk_id := ""
	if id_pos := strings.index(r_find.data, `"id":"`); id_pos >= 0 {
		rest := r_find.data[id_pos + len(`"id":"`):]
		if q := strings.index_byte(rest, '"'); q > 0 do chunk_id = rest[:q]
	}
	testing.expect(t, chunk_id != "", "must locate transcript chunk id")
	// Force source_id = 0 in DB and append to file so Memory_Open runs memory_index_one on the main thread!
	real_ref := fs_real(ref_p)
	{
		memory_query_db_close()
		rw, _ := sq.open_readwrite(memory_db_path())
		_ = sq.exec(rw, fmt.tprintf("UPDATE sources SET source_id = 0 WHERE path = '%s';", real_ref))
		sq.close(rw)
	}
	ref_v2 := fmt.tprintf(
		"%s"+`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"text","text":"updated line"}}]}}`+`}}`+"\n",
		ref_v1, tc_iso_at(t0 + 2), (t0 + 2) * 1000,
	)
	testing.expect(t, tk_write(ref_p, ref_v2))
	tc_set_mtime(ref_p, now_s + 5)
	r_open := run_command(Memory_Open{id = chunk_id}, ui)
	testing.expectf(t, r_open.ok, "Memory_Open refresh failed: %s", r_open.error)
	ro, _ = memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expect_value(t, tc_q_int(ro, "SELECT source_id FROM sources WHERE path = ?1", real_ref), memory_source_id_for_path(real_ref))

	// Subagent removal while the walk is truncated (2A-4):
	// deleted or aged-out subagents ARE removed by lstat/age even when the subagent walk hits its cap,
	// while surviving recent subagents outside the truncated walk are KEPT, and top-level deletions/Claude work.
	del_pi := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T07-00-00_todel.jsonl", env.pi_agent)
	testing.expect(t, tk_write(del_pi, fmt.tprintf(`{{"type":"session","version":3,"id":"td","timestamp":%q,"cwd":%q}}`+"\n"+`{{"type":"message","timestamp":%q,"message":{{"role":"user","timestamp":%d,"content":"delete_me_canary"}}}}`+"\n", tc_iso_at(t0), env.proj, tc_iso_at(t0 + 1), (t0 + 1) * 1000)))
	sub_paths: [8]string
	for i in 0 ..< 8 {
		sp := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T09-00-00_cap/run-%02d/run-1/session.jsonl", env.pi_agent, i)
		sub_paths[i] = sp
		testing.expect(t, tk_write(sp, fmt.tprintf(`{{"type":"session","version":3,"id":"s%d","timestamp":%q,"cwd":%q}}`+"\n"+`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"toolu_sub_%04d","name":"bash","arguments":{{"command":"ls"}}}}]}}}}`+"\n"+`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"toolu_sub_%04d","toolName":"bash","isError":false,"content":"ok"}}}}`+"\n", i, tc_iso_at(t0), env.proj, tc_iso_at(t0 + 1), (t0 + 1) * 1000, i, tc_iso_at(t0 + 2), (t0 + 2) * 1000, i)))
	}
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	// Status docs count MUST exclude the 8 subagents (pi_cap, note_p, del_pi = 3 top-level docs)!
	_, docs_n, _, _ := memory_index_stats_read()
	testing.expect_value(t, docs_n, 3)

	// Delete del_pi + sub_paths[6], age sub_paths[7] past retention, add cl_new, and truncate the subagent walk!
	sub_del_real := fs_real(sub_paths[6])
	sub_old_real := fs_real(sub_paths[7])
	sub_keep_real := fs_real(sub_paths[5])
	_ = os.remove(del_pi)
	_ = os.remove(sub_paths[6])
	tc_set_mtime(sub_paths[7], now_s - i64(TOOL_CALLS_RETENTION_DAYS + 30) * 86400)
	cl_new := fmt.tprintf("%s/projects/alpha/after-sub-cap.jsonl", env.claude_a)
	testing.expect(t, tk_write(cl_new, fmt.tprintf(`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"claude_survives_subagent_cap"}}}}`+"\n", env.proj, tc_iso_at(now_s - 5))))
	memory_subagent_walk_max_entries = 3 // truncates subagent walk before reaching runs 5..7!
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)
	memory_subagent_walk_max_entries = old_sub_max

	ro, _ = memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM sources WHERE path = ?1", fs_real(del_pi)), i64(0))
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM sources WHERE path = ?1", fs_real(cl_new)), i64(1))
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM sources WHERE path = ?1", sub_del_real), i64(0))
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM sources WHERE path = ?1", sub_old_real), i64(0))
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM sources WHERE path = ?1", sub_keep_real), i64(1))

	// Collision guard: if another live source already holds a new source's source_id, indexing skips the second path!
	cl_col := fmt.tprintf("%s/projects/alpha/collision-second.jsonl", env.claude_a)
	testing.expect(t, tk_write(cl_col, fmt.tprintf(`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"collision_canary"}}}}`+"\n", env.proj, tc_iso_at(now_s))))
	real_col := fs_real(cl_col)
	col_sid := memory_source_id_for_path(real_col)
	{
		memory_query_db_close()
		rw, _ := sq.open_readwrite(memory_db_path())
		_ = sq.exec(rw, fmt.tprintf("UPDATE sources SET source_id = %d WHERE path = '%s';", col_sid, real_ref))
		sq.close(rw)
	}
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)
	ro, _ = memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM sources WHERE path = ?1", real_col), i64(0))
	testing.expect_value(t, tc_q_int(ro, "SELECT source_id FROM sources WHERE path = ?1", real_ref), col_sid)
}

// 11. Review B0 & B9 & B-nits (parser timing): pi durationMs + outer timestamp (not message.timestamp),
//     Claude Code parallel tool_use across lines with same message.id, and background launches not dur_reliable.
@(test)
tool_calls_review_b_timing_and_parallel :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "rev-b-time")

	now_s := time.time_to_unix(time.now())
	t0 := now_s - 600
	ui := Caller{kind = .UI}

	// B0: pi assistant message.timestamp = T, outer timestamp = T+30s, result durationMs = 200 -> duration_ms = 200!
	// Also test fallback when durationMs is absent (outer T+30s -> result outer T+31.5s = 1500ms, NOT 31500ms!),
	// bash_bg -> dur_reliable = 0, and user_wait uses outer timestamp (not message.timestamp).
	pi_p := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-02T11-00-00_timing.jsonl", env.pi_agent)
	pi_jsonl := fmt.tprintf(
		`{{"type":"session","version":3,"id":"tm1","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"toolu_pi_dur_001","name":"bash","arguments":{{"command":"git status"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"durationMs":200,"toolCallId":"toolu_pi_dur_001","toolName":"bash","isError":false,"content":"ok"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"toolu_pi_dur_002","name":"bash","arguments":{{"command":"git diff"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":"toolu_pi_dur_002","toolName":"bash","isError":false,"content":"ok"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"toolu_pi_bg_003","name":"bash_bg","arguments":{{"command":"./build.sh test"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"durationMs":15,"toolCallId":"toolu_pi_bg_003","toolName":"bash_bg","isError":false,"content":"started sh1"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"text","text":"Done."}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","timestamp":%d,"content":"Next step"}}}}`+"\n",
		tc_iso_at(t0), env.proj,
		// Call 1: message.timestamp = t0, outer = t0+30, result durationMs = 200
		tc_iso_at(t0 + 30), t0 * 1000,
		tc_iso_at(t0 + 30, 250), (t0 + 30) * 1000 + 250,
		// Call 2 (no durationMs): message.timestamp = t0+40, outer = t0+70, result outer = t0+71.500 -> 1500ms!
		tc_iso_at(t0 + 70), (t0 + 40) * 1000,
		tc_iso_at(t0 + 71, 500), (t0 + 71) * 1000 + 500,
		// Call 3: bash_bg -> dur_reliable = 0 even with durationMs!
		tc_iso_at(t0 + 80), (t0 + 80) * 1000,
		tc_iso_at(t0 + 80, 15), (t0 + 80) * 1000 + 15,
		// Assistant text: message.timestamp = t0+90, outer = t0+130 (40s model generation)
		// User reply: outer = t0+150 -> actual wait = 20s (< 30s min -> 0 gaps, NOT 60s!)
		tc_iso_at(t0 + 130), (t0 + 90) * 1000,
		tc_iso_at(t0 + 150), (t0 + 150) * 1000,
	)
	testing.expect(t, tk_write(pi_p, pi_jsonl))

	// B9: Claude Code writes two parallel tool_use entries on separate lines sharing message.id = "msg_par_1"
	// + one background launch (run_in_background: true) -> NONE of the 3 should get dur_reliable = 1!
	cl_p := fmt.tprintf("%s/projects/alpha/parallel-claude.jsonl", env.claude_a)
	cl_jsonl := fmt.tprintf(
		`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"id":"msg_par_1","role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"tool_use","id":"toolu_cl_p1","name":"Bash","input":{{"command":"git status"}}}}]}}}}`+"\n"+
		`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"id":"msg_par_1","role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"tool_use","id":"toolu_cl_p2","name":"Bash","input":{{"command":"git diff"}}}}]}}}}`+"\n"+
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_cl_p1","is_error":false,"content":"ok"}}]}}`+`}}`+"\n"+
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_cl_p2","is_error":false,"content":"ok"}}]}}`+`}}`+"\n"+
		`{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"id":"msg_bg_1","role":"assistant","model":"claude-sonnet-4-5","content":[{{"type":"tool_use","id":"toolu_cl_bg","name":"Bash","input":{{"command":"./build.sh","run_in_background":true}}}}]}}`+`}}`+"\n"+
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_cl_bg","is_error":false,"content":"running"}}]}}`+`}}`+"\n",
		env.proj, tc_iso_at(t0 + 10),
		env.proj, tc_iso_at(t0 + 10, 10),
		env.proj, tc_iso_at(t0 + 15),
		env.proj, tc_iso_at(t0 + 15),
		env.proj, tc_iso_at(t0 + 20),
		env.proj, tc_iso_at(t0 + 20, 50),
	)
	testing.expect(t, tk_write(cl_p, cl_jsonl))

	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)
	ro, _ := memory_query_db_get(memory_db_path(), create_if_missing = false)

	h1 := tool_calls_hash64("toolu_pi_dur_001")
	h2 := tool_calls_hash64("toolu_pi_dur_002")
	h3 := tool_calls_hash64("toolu_pi_bg_003")
	testing.expect_value(t, tc_q_int(ro, fmt.tprintf("SELECT duration_ms FROM tool_calls WHERE call_id_hash = %d", h1)), i64(200))
	testing.expect_value(t, tc_q_int(ro, fmt.tprintf("SELECT dur_reliable FROM tool_calls WHERE call_id_hash = %d", h1)), i64(1))
	testing.expect_value(t, tc_q_int(ro, fmt.tprintf("SELECT duration_ms FROM tool_calls WHERE call_id_hash = %d", h2)), i64(1500))
	testing.expect_value(t, tc_q_int(ro, fmt.tprintf("SELECT dur_reliable FROM tool_calls WHERE call_id_hash = %d", h2)), i64(1))
	testing.expect_value(t, tc_q_int(ro, fmt.tprintf("SELECT dur_reliable FROM tool_calls WHERE call_id_hash = %d", h3)), i64(0))
	testing.expect_value(t, tc_q_int(ro, "SELECT user_wait_gaps FROM session_stats WHERE source_path = ?1", fs_real(pi_p)), i64(0))

	// Claude parallel batch + background launch -> 0 reliable durations!
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id WHERE s.path = ?1 AND tc.dur_reliable = 1", fs_real(cl_p)), i64(0))
}

// 12. Review B1–B5 & B-nits: op_class, heredocs, substitutions, polling, wrappers, secret denylist, benign misses, flag values.
@(test)
tool_calls_review_b_op_class_and_benign :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	make_cmd_inp :: proc(cmd: string) -> json.Value {
		obj := make(json.Object, 1, context.temp_allocator)
		obj["command"] = json.String(cmd)
		return obj
	}

	// Row 1 (B1): classify_op on `export K=v; ./build.sh test` and `FOO=1 env -u BAR ./build.sh test`
	op1, ah1, _, _ := tool_calls_classify_op("bash", make_cmd_inp("export K=v; ./build.sh test"), "/Users/fakeuser", "/Users/fakeuser")
	testing.expect_value(t, op1, "bash:build.sh test")
	testing.expect(t, ah1 != 0, "export must keep arg_hash for retry detection")

	op1b, _, _, _ := tool_calls_classify_op("bash", make_cmd_inp("FOO=1 env -u BAR ./build.sh test"), "/Users/fakeuser", "/Users/fakeuser")
	testing.expect_value(t, op1b, "bash:build.sh test")

	// Row 2 (B2): substitution segments must NOT win op_class
	op2, _, _, _ := tool_calls_classify_op("bash", make_cmd_inp("FOO=$(git rev-parse HEAD) ./build.sh test"), "", "")
	testing.expect_value(t, op2, "bash:build.sh test")
	op2b, _, _, _ := tool_calls_classify_op("bash", make_cmd_inp("for i in $(seq 5); do ./runner.sh check; done"), "", "")
	testing.expect_value(t, op2b, "bash:runner.sh check")

	// Row 3 (B3): heredoc writing a script containing `sleep 5` and `os.environ` -> NOT polling, class `bash:cat`
	heredoc_cmd := "cat > /tmp/x.sh <<'EOF'\n#!/bin/sh\nsleep 5\npython3 -c 'import os; print(os.environ)'\nEOF"
	op3, _, poll3, _ := tool_calls_classify_op("bash", make_cmd_inp(heredoc_cmd), "", "")
	testing.expect_value(t, op3, "bash:cat")
	testing.expect(t, !poll3, "heredoc body containing sleep 5 must NOT mark polling")

	// B4: polling keeps its real op_class
	op4a, poll4a, _ := tool_calls_classify_shell("until ./ctl.sh status; do sleep 5; done")
	testing.expect_value(t, op4a, "bash:ctl.sh status")
	testing.expect(t, poll4a, "until..sleep is polling")
	op4b, poll4b, _ := tool_calls_classify_shell("sleep 30; gh pr checks")
	testing.expect_value(t, op4b, "bash:gh pr")
	testing.expect(t, poll4b, "sleep 30 is polling")

	// B5: generic wrappers (public runners + local script wrapping known runner)
	op5a, _, _ := tool_calls_classify_shell("devbox run -- ./build.sh test")
	testing.expect_value(t, op5a, "bash:build.sh test")
	op5b, _, _ := tool_calls_classify_shell("uv run pytest tests/unit_test.py")
	testing.expect_value(t, op5b, "bash:pytest")
	op5c, poll5c, _ := tool_calls_classify_shell("bash -c 'until ./ctl.sh status; do sleep 5; done'")
	testing.expect_value(t, op5c, "bash:ctl.sh status")
	testing.expect(t, poll5c, "polling inside bash -c must be detected")
	op5d, _, _ := tool_calls_classify_shell("./queue.sh devbox run -- ./build.sh test")
	testing.expect_value(t, op5d, "bash:queue.sh > build.sh test")
	op5e, _, _ := tool_calls_classify_shell("ssh buildbox 'cargo test'")
	testing.expect_value(t, op5e, "bash:ssh > cargo test")

	// B8: flag value must NEVER become op_class subcommand
	op_flag, _, _ := tool_calls_classify_shell("./x.sh --token abc123")
	testing.expect_value(t, op_flag, "bash:x.sh")

	// B-nits: sleep with unit suffixes, quoted "while" not a loop, gh run watch & wait polling, sed -i split
	_, poll_1m, _ := tool_calls_classify_shell("sleep 1m")
	testing.expect(t, poll_1m, "sleep 1m is polling")
	_, poll_qw, _ := tool_calls_classify_shell(`echo "while" && sleep 1`)
	testing.expect(t, !poll_qw, "quoted 'while' must not trigger loop polling")
	_, poll_gh, _ := tool_calls_classify_shell("gh run watch 12345")
	testing.expect(t, poll_gh, "gh run watch is polling")
	_, poll_wait, _ := tool_calls_classify_shell("wait 12345")
	testing.expect(t, poll_wait, "wait is polling")
	op_sed_i, _, _ := tool_calls_classify_shell("sed -i '' 's/a/b/' src/a.txt")
	op_sed_v, _, _ := tool_calls_classify_shell("sed -n '1,20p' src/a.txt")
	testing.expect_value(t, op_sed_i, "bash:sed -i")
	testing.expect_value(t, op_sed_v, "bash:sed")

	// B-nits: benign search misses (exit 130/137/141 NOT benign; grep -c printing 0, diff, cmp, git diff --exit-code, which, command -v, test/[ ARE benign)
	testing.expect(t, !tool_calls_is_benign_search_miss(true, "Command exited with code 130"), "exit 130 is NOT benign")
	testing.expect(t, !tool_calls_is_benign_search_miss(true, "Exit code 137"), "exit 137 is NOT benign")
	testing.expect(t, !tool_calls_is_benign_search_miss(true, "Exit code 141"), "exit 141 is NOT benign")
	testing.expect(t, tool_calls_is_benign_search_miss(true, "0\nCommand exited with code 1"), "grep -c printing 0 is benign")
	for scmd in ([]string{"git diff --exit-code HEAD", "diff a.txt b.txt", "cmp a.bin b.bin", "which nonexist", "command -v nonexist", "test -f missing", "[ -f missing ]"}) {
		_, _, is_s := tool_calls_classify_shell(scmd)
		testing.expectf(t, is_s, "command %q must be classified as benign-exit-1 search/check", scmd)
	}

	// Prep segments skipped when a later command exists (2B-2) + polling with echo
	op_prep1, _, _ := tool_calls_classify_shell("mkdir -p out && ./build.sh test")
	testing.expect_value(t, op_prep1, "bash:build.sh test")
	op_prep2, _, _ := tool_calls_classify_shell("sed -i '' 's/a/b/' src/a.txt && ./build.sh test")
	testing.expect_value(t, op_prep2, "bash:build.sh test")
	op_echo_poll, poll_echo, _ := tool_calls_classify_shell("echo waiting; sleep 5")
	testing.expect_value(t, op_echo_poll, "bash:sleep")
	testing.expect(t, poll_echo, "echo + sleep 5 is polling")
	op_echo_gh, poll_gh2, _ := tool_calls_classify_shell("echo checking; sleep 5; gh pr checks")
	testing.expect_value(t, op_echo_gh, "bash:gh pr")
	testing.expect(t, poll_gh2, "echo + sleep 5 + gh pr checks is polling")

	// Benign flag (Review 3 #1): true ONLY when every non-setup segment is search/check or read-only prep!
	_, _, b05 := tool_calls_classify_shell("./build.sh test && test -f out.bin")
	testing.expect(t, !b05, "B05: failing build followed by test -f must NOT be benign")
	_, _, b06 := tool_calls_classify_shell("./gen.sh && diff a.txt b.txt")
	testing.expect(t, !b06, "B06: failing gen.sh followed by diff must NOT be benign")
	_, _, b11 := tool_calls_classify_shell(`test -n "$X" && ./deploy.sh`)
	testing.expect(t, !b11, "B11: guard test in front of ./deploy.sh must NOT be benign")
	_, _, b12 := tool_calls_classify_shell("npm test; test $? -eq 0")
	testing.expect(t, !b12, "B12: failing npm test followed by test $? must NOT be benign")
	_, _, b_sed_rg := tool_calls_classify_shell("sed -i '' 's/a/b/' src/a.txt && rg x")
	testing.expect(t, !b_sed_rg, "writing prep sed -i before rg must NOT be benign")
	_, _, b_mkdir_rg := tool_calls_classify_shell("mkdir -p out && rg x src/")
	testing.expect(t, !b_mkdir_rg, "writing prep mkdir before rg must NOT be benign")
	op_cat_grep, _, cat_grep_s := tool_calls_classify_shell("cat x | grep foo")
	testing.expect_value(t, op_cat_grep, "bash:grep")
	testing.expect(t, cat_grep_s, "cat x | grep foo must be benign search")
	_, _, bare_rg_s := tool_calls_classify_shell("rg x")
	testing.expect(t, bare_rg_s, "bare rg x must be benign search")

	// Argument values must not leak into op_class (2B-3): P05, P08, P31, P40
	p05, _, _ := tool_calls_classify_shell("./run.sh ./config.yaml")
	testing.expect_value(t, p05, "bash:run.sh")
	p08, _, _ := tool_calls_classify_shell("./ctl.sh prod-db-01 status")
	testing.expect_value(t, p08, "bash:ctl.sh")
	p31, _, _ := tool_calls_classify_shell("./x.sh ghp_abcd1234efgh")
	testing.expect_value(t, p31, "bash:x.sh")
	p40, _, _ := tool_calls_classify_shell("./deploy.sh pi")
	testing.expect_value(t, p40, "bash:deploy.sh pi")
}

// 13. Review B5–B8: cross-harness equality, wrapper closing-line skipping, line-scoped families,
//     privacy scrubbing in err_sig, and must-differ checks for every family.
@(test)
tool_calls_review_b_signatures_and_privacy :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	// Row 6 (B7): pi `(no output)\n\nCommand exited with code 1` == Claude Code `Exit code 1`
	s_pi_silent := tool_calls_normalize_error("bash", "bash:build.sh test", "(no output)\n\nCommand exited with code 1")
	s_cl_silent := tool_calls_normalize_error("bash", "bash:build.sh test", "Exit code 1")
	testing.expect_value(t, s_pi_silent, "bash:build.sh test:exit_1")
	testing.expect_value(t, s_cl_silent, s_pi_silent)

	// Row 7 (B7): cross-harness cwd_missing, text_not_found (all wordings), read:enoent, generic MCP stripping
	s_cwd_pi := tool_calls_normalize_error("bash", "bash:git status", "Working directory no longer exists: /tmp/wt")
	s_cwd_cl := tool_calls_normalize_error("bash", "bash:git status", `Working directory "/tmp/wt" no longer exists`)
	testing.expect_value(t, s_cwd_pi, "bash:cwd_missing")
	testing.expect_value(t, s_cwd_cl, s_cwd_pi)

	s_ed1 := tool_calls_normalize_error("edit", "edit", "String to replace not found in file.")
	s_ed2 := tool_calls_normalize_error("edit", "edit", "Could not find edits[0] in a.odin")
	s_ed3 := tool_calls_normalize_error("edit", "edit", "Could not find the exact text in /tmp/a.odin")
	testing.expect_value(t, s_ed1, "edit:text_not_found")
	testing.expect_value(t, s_ed2, "edit:text_not_found")
	testing.expect_value(t, s_ed3, "edit:text_not_found")

	s_rd_pi := tool_calls_normalize_error("read", "read", "ENOENT: no such file or directory, access '/tmp/x'")
	s_rd_cl := tool_calls_normalize_error("read", "read", "File does not exist.")
	testing.expect_value(t, s_rd_pi, "read:enoent")
	testing.expect_value(t, s_rd_cl, s_rd_pi)

	mcp_fff, is_br1 := tool_calls_canonical_name("mcp__fff__ffgrep")
	testing.expect_value(t, mcp_fff, "ffgrep")
	testing.expect(t, !is_br1, "non-bridge MCP prefix is not a pi bridge prefix")
	mcp_ct, is_br2 := tool_calls_canonical_name("mcp__custom-tools__bash")
	testing.expect_value(t, mcp_ct, "bash")
	testing.expect(t, is_br2, "mcp__custom-tools__ is a bridge prefix")

	// Row 8 (B6): earlier incidental ENOENT followed by `error: failed to push some refs` -> NOT enoent!
	s_push := tool_calls_normalize_error("bash", "bash:git push", "ls: x: No such file or directory\nerror: failed to push some refs to 'origin'")
	testing.expectf(t, s_push != "bash:enoent", "real git push failure must NOT be labelled bash:enoent (got %q)", s_push)

	// Row 9 (B5): test summary line followed by devbox closing line -> signature from summary; two bare-exit targets differ!
	s_dv1 := tool_calls_normalize_error("bash", "bash:build.sh test", "FAIL: widget_test expected 1 got 2\nError: error running script \"./build.sh\" in Devbox: exit status 1")
	testing.expectf(t, !strings.contains(s_dv1, "error running script"), "devbox closing line must be skipped (got %q)", s_dv1)
	testing.expectf(t, strings.contains(s_dv1, "widget_test"), "signature must come from test summary (got %q)", s_dv1)

	s_dv_a := tool_calls_normalize_error("bash", "bash:build.sh test", "Error: error running script \"./build.sh\" in Devbox: exit status 1")
	s_dv_b := tool_calls_normalize_error("bash", "bash:build.sh check", "Error: error running script \"./build.sh\" in Devbox: exit status 1")
	testing.expectf(t, s_dv_a != s_dv_b, "bare devbox failures on different targets must differ (%q vs %q)", s_dv_a, s_dv_b)

	// Error-line picker fixes (2B-1): E31 ENOENT beats earlier code match; trailer-only noise -> structured exit_<code>
	s_e31 := tool_calls_normalize_error("bash", "bash:rg", "src/a.go:42: return fmt.Errorf(\"error: bad\")\nrg: missing.txt: No such file or directory")
	testing.expect_value(t, s_e31, "bash:enoent")
	s_brace := tool_calls_normalize_error("bash", "bash:build.sh test", "func f() {\n}\nCommand exited with code 1")
	testing.expect_value(t, s_brace, "bash:build.sh test:exit_1")
	s_brace_only := tool_calls_normalize_error("bash", "bash:build.sh test", "}")
	testing.expect_value(t, s_brace_only, "bash:build.sh test:exit_nonzero")
	s_time := tool_calls_normalize_error("bash", "bash:build.sh test", "real 0m1.2s\nuser 0m0.8s\nsys 0m0.1s\nCommand exited with code 1")
	testing.expect_value(t, s_time, "bash:build.sh test:exit_1")
	s_quit := tool_calls_normalize_error("bash", "bash:python3", "Blender quit\nCommand exited with code 1")
	testing.expect_value(t, s_quit, "bash:python3:exit_1")
	s_tb_quit := tool_calls_normalize_error("bash", "bash:python3", "Traceback (most recent call last):\n  File \"a.py\", line 10\nRuntimeError: bad mesh\nBlender quit\nCommand exited with code 1")
	testing.expect_value(t, s_tb_quit, "bash:runtimeerror: bad mesh")

	// Bare host scrubbing (2B-4): E16, E17, E33 + non-host guard
	s_e16 := tool_calls_normalize_error("bash", "bash:ssh", "ssh: Could not resolve hostname buildbox-01: nodename nor servname provided")
	testing.expectf(t, !strings.contains(s_e16, "buildbox") && strings.contains(s_e16, "hostname <host>"), "E16: %q", s_e16)
	s_e17 := tool_calls_normalize_error("bash", "bash:ssh", "ssh: connect to host gpu-node.example.net port 22: Connection refused")
	testing.expectf(t, !strings.contains(s_e17, "gpu-node") && !strings.contains(s_e17, "example.net") && strings.contains(s_e17, "host <host>"), "E17: %q", s_e17)
	s_e33 := tool_calls_normalize_error("bash", "bash:ssh", "Connection to buildbox closed by remote host.")
	testing.expectf(t, !strings.contains(s_e33, "buildbox") && strings.contains(s_e33, "connection to <host>"), "E33: %q", s_e33)
	s_hk := tool_calls_normalize_error("bash", "bash:ssh", "Host key verification failed.")
	testing.expect_value(t, s_hk, "bash:host key verification failed")

	// Row 10 (B8): privacy in err_sig via Tool_Call_Tracker (with home="/Users/fakeacct")
	tr: Tool_Call_Tracker
	tool_tracker_init(&tr, "/Users/fakeacct", "/Users/fakeacct", context.temp_allocator)
	tool_tracker_record_call(&tr, "c_priv1", "bash", nil, 1000, 1, 1, "m")
	tool_tracker_record_result(&tr, "c_priv1", "bash", true, "Error: bad ref in `/Users/fakeacct/repo/a.odin` for alice@box.example.net and bob@buildbox", 2000, 1, "m")
	tool_tracker_record_call(&tr, "c_priv2", "bash", nil, 3000, 1, 1, "m")
	tool_tracker_record_result(&tr, "c_priv2", "bash", true, "<tool_use_error>Blocked: sleep 5 followed by: ssh alice@box.example.net 'cmd'</tool_use_error>", 4000, 1, "m")
	tool_tracker_record_call(&tr, "c_priv3", "bash", nil, 5000, 1, 1, "m")
	tool_tracker_record_result(&tr, "c_priv3", "bash", true, "Error: token Bearer sk-\x1b[0mlive-secret99999999999999 rejected", 6000, 1, "m")

	testing.expect_value(t, len(tr.rows), 3)
	if len(tr.rows) == 3 {
		for r in tr.rows {
			testing.expectf(t, !strings.contains(r.err_sig, "fakeacct"), "err_sig leaked home account: %q", r.err_sig)
			testing.expectf(t, !strings.contains(r.err_sig, "@"), "err_sig leaked user@host: %q", r.err_sig)
			testing.expectf(t, !strings.contains(r.err_sig, "box.example"), "err_sig leaked hostname: %q", r.err_sig)
			testing.expectf(t, !strings.contains(r.err_sig, "buildbox"), "err_sig leaked single-label ssh host: %q", r.err_sig)
			testing.expectf(t, !strings.contains(r.err_sig, "secret99999999999999"), "err_sig leaked ANSI-split secret: %q", r.err_sig)
		}
		testing.expect_value(t, tr.rows[1].err_sig, "bash:blocked_sleep")
	}

	// Must-differ check for EVERY family in ERR_SIG_FAMILIES: near-miss / unrelated realistic errors must NOT merge into any family!
	Near_Miss :: struct {
		fam_name: string,
		tool:     string,
		op:       string,
		out:      string,
	}
	near_misses := [?]Near_Miss{
		{"read_only_blocked", "bash", "bash:git push", "remote: error: permission denied to branch main"},
		{"blocked_sleep", "bash", "bash:git commit", "Blocked: push to main requires approval"},
		{"enoent", "bash", "bash:git push", "ls: x: No such file or directory\nerror: failed to push some refs to 'origin'"},
		{"python_import_error", "bash", "bash:python3", "Traceback (most recent call last):\n  File \"a.py\", line 3\nKeyError: 'missing_key'"},
		{"timeout", "bash", "bash:curl", "curl: (7) Failed to connect to localhost port 8080: Connection refused"},
		{"sed_invalid_command", "bash", "bash:sed", "sed: unterminated substitute pattern"},
		{"cwd_missing", "bash", "bash:git status", "fatal: not a git repository (or any of the parent directories): .git"},
		{"text_not_found", "edit", "edit", "Error: File has not been read yet. Read it first before writing."},
		{"compiler_linker_error", "bash", "bash:odin check", "src/main.odin(12:4) Error: Undeclared name: foo"},
		{"rate_limit", "session", "session", "Context length limit exceeded: maximum 200000 tokens"},
	}
	for fam in ERR_SIG_FAMILIES {
		has_nm := false
		for nm in near_misses {
			if nm.fam_name == fam.name {
				has_nm = true
				got := tool_calls_normalize_error(nm.tool, nm.op, nm.out)
				testing.expectf(t, !strings.has_suffix(got, fmt.tprintf(":%s", fam.name)), "near-miss for %q must NOT match family (got %q)", fam.name, got)
				break
			}
		}
		testing.expectf(t, has_nm, "ERR_SIG_FAMILIES entry %q must have a must-differ test row", fam.name)
	}
}

// 14. Read-only viewer/search prep attribution in chains & pipelines, and perl alarm timeout wrapper.
@(test)
tool_calls_viewer_prep_and_perl_wrapper :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	Case :: struct {
		cmd:      string,
		want_op:  string,
		want_pol: bool,
		want_src: bool,
	}

	cases := [?]Case{
		// Leading read-only viewer/search followed by build/test -> build/test wins, NOT benign search.
		{"sed -n '1,40p' src/app.odin && ./build.sh test", "bash:build.sh test", false, false},
		{"grep -n needle src/app.odin; ./build.sh test", "bash:build.sh test", false, false},
		{"grep -q needle src/app.odin && ./build.sh test", "bash:build.sh test", false, false},
		{"egrep 'foo|bar' src/app.odin && ./build.sh test", "bash:build.sh test", false, false},
		{"fgrep needle src/app.odin && ./build.sh test", "bash:build.sh test", false, false},
		{"rg needle src/ | head -20; ./build.sh test", "bash:build.sh test", false, false},
		{"head -n 20 README.md && ./build.sh test", "bash:build.sh test", false, false},
		{"tail -n 20 out.log && ./build.sh test", "bash:build.sh test", false, false},
		{"wc -l src/app.odin && ./build.sh test", "bash:build.sh test", false, false},
		{"awk '{print $1}' data.txt && ./build.sh test", "bash:build.sh test", false, false},
		{"git diff --stat && ./build.sh test", "bash:build.sh test", false, false},
		{"git log -n 5 --oneline && ./build.sh test", "bash:build.sh test", false, false},
		{"git show HEAD --stat && ./build.sh test", "bash:build.sh test", false, false},
		// git branch is not on the prep list.
		{"git branch --show-current && ./build.sh test", "bash:git branch", false, false},

		// Subshell parens (both attached and standalone) classify the inner command.
		{"(cd /tmp/worktree && ./build.sh test)", "bash:build.sh test", false, false},
		{"( cd /tmp/worktree && ./build.sh test )", "bash:build.sh test", false, false},
		{"( cd /tmp/worktree && ./build.sh test; )", "bash:build.sh test", false, false},
		{"(./build.sh test)", "bash:build.sh test", false, false},

		// Build followed by viewer/search via `;`, `&&`, and `|` -> build wins, NOT benign search.
		{"./build.sh test; tail -n 20 out.log", "bash:build.sh test", false, false},
		{"./build.sh test && head -n 20 out.log", "bash:build.sh test", false, false},
		{"./build.sh test 2>&1 | tail -20", "bash:build.sh test", false, false},
		{"./build.sh test | grep FAIL", "bash:build.sh test", false, false},
		{"./build.sh test | rg ERR", "bash:build.sh test", false, false},
		{"./build.sh test | sed -n '1,20p'", "bash:build.sh test", false, false},
		{"./build.sh test | wc -l", "bash:build.sh test", false, false},
		{"./build.sh test | awk '{print $1}'", "bash:build.sh test", false, false},

		// Viewer/search only -> class from first (and search wins over leading cat), search flag preserved.
		{"grep needle f.txt | head", "bash:grep", false, true},
		{"rg needle src/ | head -20", "bash:rg", false, true},
		{"sed -n '1,5p' f.txt", "bash:sed", false, false},
		{"sed -n '1,5p' f.txt | head -5", "bash:sed", false, false},
		{"head -n 20 f.txt", "bash:head", false, false},
		{"tail -n 20 f.txt", "bash:tail", false, false},
		{"wc -l f.txt", "bash:wc", false, false},
		{"awk '{print $1}' f.txt", "bash:awk", false, false},
		{"cat f.txt | grep needle", "bash:grep", false, true},
		{"sed -n 1,5p f.txt | rg needle", "bash:rg", false, true},
		{"git diff | grep needle", "bash:grep", false, true},
		{"sleep 30; tail -5 out.log", "bash:sleep", true, false},
		{"git diff --stat", "bash:git diff", false, false},
		{"git diff --quiet HEAD", "bash:git diff", false, true},
		{"git log -n 5", "bash:git log", false, false},
		{"git show HEAD", "bash:git show", false, false},
		{"git branch --show-current", "bash:git branch", false, false},

		// tail -f / -F / --follow is still polling and NOT prep.
		{"tail -f /tmp/out.log && ./build.sh test", "bash:tail", true, false},
		{"tail -F /tmp/out.log | grep ERR", "bash:tail", true, false},
		{"tail --follow=name /tmp/out.log", "bash:tail", true, false},

		// sed -i / -I / --in-place unchanged (writing prep: skipped before build, never benign with rg).
		{"sed -i '' 's/a/b/' src/a.txt", "bash:sed -i", false, false},
		{"sed -I '' 's/a/b/' src/a.txt", "bash:sed -i", false, false},
		{"sed --in-place 's/a/b/' src/a.txt", "bash:sed -i", false, false},
		{"sed -i '' 's/a/b/' src/a.txt && ./build.sh test", "bash:build.sh test", false, false},
		{"sed -i '' 's/a/b/' src/a.txt && rg needle src/", "bash:rg", false, false},
		{"sed -I '' 's/a/b/' src/a.txt && rg needle src/", "bash:rg", false, false},

		// awk -i inplace unchanged (mutating: NOT prep, never benign).
		{"awk -i inplace '{gsub(/a/,\"b\")}1' src/a.txt", "bash:awk", false, false},
		{"awk -i inplace '{gsub(/a/,\"b\")}1' src/a.txt && ./build.sh test", "bash:awk", false, false},
		{"awk -i inplace '{gsub(/a/,\"b\")}1' src/a.txt && rg needle src/", "bash:awk", false, false},

		// Mutating git branch forms stay non-prep and never benign.
		{"git branch -D old-branch && ./build.sh test", "bash:git branch", false, false},
		{"git branch new-branch && ./build.sh test", "bash:git branch", false, false},
		{"git branch -d old-branch && rg needle src/", "bash:git branch", false, false},

		// Benign-miss invariants preserved.
		{`test -n "$X" && ./deploy.sh`, "bash:test", false, false},

		// Perl alarm timeout wrapper: three quoting variants, with/without cd, script, devbox run.
		{"perl -e 'alarm shift; exec @ARGV' 600 ./build.sh test", "bash:build.sh test", false, false},
		{`perl -e "alarm shift; exec @ARGV" 600 ./build.sh test`, "bash:build.sh test", false, false},
		{`perl -e'alarm(shift); exec(@ARGV)' 120 ./build.sh test`, "bash:build.sh test", false, false},
		{`perl -e alarm\ shift\;\ exec\ @ARGV 600 ./build.sh test`, "bash:build.sh test", false, false},
		{"cd /tmp/worktree && perl -e 'alarm shift; exec @ARGV' 600 ./build.sh test", "bash:build.sh test", false, false},
		{"perl -e 'alarm shift; exec @ARGV' 600 ./scripts/runner.sh check", "bash:runner.sh check", false, false},
		{"perl -e 'alarm shift; exec @ARGV' 600 devbox run -- ./build.sh test", "bash:build.sh test", false, false},
		{"perl -e 'alarm shift; exec @ARGV' 600 devbox run check", "bash:devbox run check", false, false},
		{"perl -e 'alarm 600; exec @ARGV' ./build.sh test", "bash:build.sh test", false, false},
		{"perl -e 'alarm 600; exec @ARGV' -- ./build.sh test", "bash:build.sh test", false, false},
		{"perl -e 'alarm(120); exec(@ARGV)' devbox run -- ./build.sh test", "bash:build.sh test", false, false},
		{"perl -e 'alarm shift; exec @ARGV' 30 tail -f /tmp/out.log", "bash:tail", true, false},
		{"perl -e 'alarm shift; exec @ARGV' 30 rg needle src/", "bash:rg", false, true},

		// Non-wrapper perl commands stay unchanged.
		{"perl -e 'print 1'", "bash:perl", false, false},
		{"perl -pe s/a/b/ f.txt", "bash:perl", false, false},
		{"perl -e 'alarm shift; exec @ARGV' notanum ./build.sh test", "bash:perl", false, false},
		{"perl -e 'alarm shift; exec @ARGV' 600", "bash:perl", false, false},
		{"perl -e 'alarm 600; exec @ARGV'", "bash:perl", false, false},
		{"perl -e 'alarm 5; print 1' ./x.sh", "bash:perl", false, false},
		{"perl -e 'alarm 10; print 1' 600 ./build.sh test", "bash:perl", false, false},
	}

	for tc in cases {
		op, pol, srch := tool_calls_classify_shell(tc.cmd)
		testing.expectf(t, op == tc.want_op, "cmd=%q: got op=%q want=%q", tc.cmd, op, tc.want_op)
		testing.expectf(t, pol == tc.want_pol, "cmd=%q: got polling=%v want=%v", tc.cmd, pol, tc.want_pol)
		testing.expectf(t, srch == tc.want_src, "cmd=%q: got search=%v want=%v", tc.cmd, srch, tc.want_src)
	}

	// Verify through tool_calls_classify_op and tool_calls_is_benign_search_miss too.
	make_cmd_inp :: proc(cmd: string) -> json.Value {
		obj := make(json.Object, 1, context.temp_allocator)
		obj["command"] = json.String(cmd)
		return obj
	}

	op_v, ah_v, _, srch_v := tool_calls_classify_op("bash", make_cmd_inp("grep -q needle f.txt && ./build.sh test"), "", "")
	testing.expect_value(t, op_v, "bash:build.sh test")
	testing.expect(t, ah_v != 0, "viewer-then-build keeps arg_hash")
	testing.expect(t, !tool_calls_is_benign_search_miss(srch_v, "Command exited with code 1"), "grep -q && ./build.sh test failing is NOT benign")

	op_gh, _, _, srch_gh := tool_calls_classify_op("bash", make_cmd_inp("grep needle f.txt | head"), "", "")
	testing.expect_value(t, op_gh, "bash:grep")
	testing.expect(t, tool_calls_is_benign_search_miss(srch_gh, "(no output)\nCommand exited with code 1"), "grep | head exit 1 with no output IS benign")

	op_p, ah_p, _, _ := tool_calls_classify_op("bash", make_cmd_inp("cd /tmp/wt && perl -e 'alarm shift; exec @ARGV' 600 ./build.sh test"), "", "")
	testing.expect_value(t, op_p, "bash:build.sh test")
	testing.expect(t, ah_p != 0, "perl wrapper keeps arg_hash")

	_, _, _, srch_dep := tool_calls_classify_op("bash", make_cmd_inp(`test -n "$X" && ./deploy.sh`), "", "")
	testing.expect(t, !tool_calls_is_benign_search_miss(srch_dep, "Command exited with code 1"), "test && ./deploy.sh failing is NOT benign")

	_, _, _, srch_sedi := tool_calls_classify_op("bash", make_cmd_inp("sed -i '' 's/a/b/' src/a.txt && rg needle src/"), "", "")
	testing.expect(t, !tool_calls_is_benign_search_miss(srch_sedi, "Command exited with code 1"), "sed -i && rg failing is NOT benign")

	// Viewer/search diagnostic lines with exit 1 must NOT be treated as benign misses (Rule 3).
	Diag_Case :: struct {
		cmd: string,
		out: string,
	}
	diag_cases := [?]Diag_Case{
		{"sed -n '/x/{p;q}' f.txt && rg y src/", "sed: 1: \"/x/{p;q}\": extra characters at the end of q command\nCommand exited with code 1"},
		{"sed -n '/x/{p;q' f.txt && rg y src/", "sed: 1: \"/x/{p;q\": unexpected EOF (pending }'s)\nCommand exited with code 1"},
		{"sed -n '0~2p' f.txt | grep y", "sed: 1: \"0~2p\": invalid command code ~\nCommand exited with code 1"},
		{"head -n -5 f.txt; rg y src/", "head: illegal line count -- -5\nCommand exited with code 1"},
		{"tail -n -x f.txt; rg y src/", "tail: illegal offset -- -x: Invalid argument\nCommand exited with code 1"},
		{"awk '{print' f.txt | grep y", "awk: unexpected end of input at source line 1\nCommand exited with code 1"},
		{"git diff badref | grep y", "fatal: ambiguous argument 'badref'\nCommand exited with code 1"},
		{"git diff | grep y", "git: 'bad' is not a git command.\nCommand exited with code 1"},
	}
	for dc in diag_cases {
		_, _, _, is_srch := tool_calls_classify_op("bash", make_cmd_inp(dc.cmd), "", "")
		testing.expectf(t, !tool_calls_is_benign_search_miss(is_srch, dc.out), "diagnostic output must NOT be benign for cmd=%q out=%q", dc.cmd, dc.out)
	}

	// Pure read-only viewer+search exit 1 with no error diagnostic stays benign, including prior rg hits.
	_, _, _, srch_sed_rg := tool_calls_classify_op("bash", make_cmd_inp("sed -n 1,5p f.txt | rg needle"), "", "")
	testing.expect(t, tool_calls_is_benign_search_miss(srch_sed_rg, "(no output)\nCommand exited with code 1"), "sed | rg exit 1 with no output IS benign")

	_, _, _, srch_two_rg := tool_calls_classify_op("bash", make_cmd_inp("rg alpha src/; rg beta src/"), "", "")
	testing.expect(t, tool_calls_is_benign_search_miss(srch_two_rg, "src/app.odin:12:alpha := 1\nsrc/app.odin:14:alpha_two := 2\nCommand exited with code 1"), "rg a; rg b with hits from first and miss on second IS benign")
}

// 15. PR 2b review 1 (D2): user aborts/interrupts do NOT set ended_in_error; quota/rate-limit endings unify to session:rate_limit.
@(test)
tool_calls_session_abort_and_rate_limit_family :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	heap := runtime.heap_allocator()

	// Multiple quota / rate-limit wordings must normalize to ONE family signature; unrelated session errors must differ.
	for msg in ([]string{
		"rate_limit",
		"Rate limit exceeded, please retry later",
		"API quota exceeded: resets at 18:00 UTC",
		"You've hit your usage limit",
		"HTTP 429 Too Many Requests",
		"status 429 rate_limit_error",
	}) {
		got := tool_calls_normalize_error("session", "session", msg)
		testing.expectf(t, got == "session:rate_limit", "quota/rate-limit wording %q -> got %q want session:rate_limit", msg, got)
	}
	for msg in ([]string{
		"Context length limit exceeded: 200000 tokens",
		"Authentication failed: invalid API key",
		"529 overloaded_error: server busy",
	}) {
		got := tool_calls_normalize_error("session", "session", msg)
		testing.expectf(t, got != "session:rate_limit", "unrelated session error %q must NOT match session:rate_limit (got %q)", msg, got)
	}

	// PR 2b review 2 (item 1): rate_limit family is session-only; non-session tool errors naming rate_limit
	// files or trailing rate-limit warnings must NEVER become <tool>:rate_limit or steal the error line.
	rs_err := tool_calls_normalize_error("bash", "bash:cargo build", "error[E0425]: cannot find value `x`\n --> src/rate_limit.rs:12:5")
	testing.expectf(t, rs_err != "bash:rate_limit" && strings.contains(rs_err, "cannot find value"), "cargo error in src/rate_limit.rs must not become bash:rate_limit (got %q)", rs_err)

	ts_err := tool_calls_normalize_error("bash", "bash:tsc", "src/rate_limit.ts(3,5): error TS2304: Cannot find name 'foo'")
	testing.expectf(t, ts_err != "bash:rate_limit" && strings.contains(ts_err, "error ts<n>") || (ts_err != "bash:rate_limit" && strings.contains(ts_err, "cannot find name")), "TS error in src/rate_limit.ts must not become bash:rate_limit (got %q)", ts_err)

	warn_err := tool_calls_normalize_error("bash", "bash:pytest", "error: build failed\nwarning: rate limit config deprecated")
	testing.expect_value(t, warn_err, "bash:error: build failed")

	dir := fmt.tprintf("/tmp/dh-tc-abort-%d", time.time_to_unix_nano(time.now()))
	os.make_directory_all(dir)
	defer os.remove_all(dir)

	parse_pi :: proc(t: ^testing.T, dir, name, body: string) -> Session_Stats_Row {
		p := fmt.tprintf("%s/%s", dir, name)
		_ = os.write_entire_file(p, transmute([]u8)body)
		real_p := fs_real(p)
		sb: posix.stat_t
		ok := posix.lstat(strings.clone_to_cstring(real_p, context.temp_allocator), &sb) == .OK
		testing.expect(t, ok, "stat pi fixture")
		st := stamp_of_stat(&sb)
		src := Memory_Source{path = real_p, root_real = fs_real(dir), kind = "transcript", harness = "pi", mtime_ns = st.mtime, size = st.size, inode = st.inode}
		_, _, _, _, row, pok := memory_chunk_pi_transcript(src, context.temp_allocator)
		testing.expect(t, pok, "parse pi fixture")
		return row
	}
	parse_claude :: proc(t: ^testing.T, dir, name, body: string) -> Session_Stats_Row {
		p := fmt.tprintf("%s/%s", dir, name)
		_ = os.write_entire_file(p, transmute([]u8)body)
		real_p := fs_real(p)
		sb: posix.stat_t
		ok := posix.lstat(strings.clone_to_cstring(real_p, context.temp_allocator), &sb) == .OK
		testing.expect(t, ok, "stat claude fixture")
		st := stamp_of_stat(&sb)
		src := Memory_Source{path = real_p, root_real = fs_real(dir), kind = "transcript", harness = "claude", mtime_ns = st.mtime, size = st.size, inode = st.inode}
		_, _, _, _, row, pok := memory_chunk_claude_transcript(src, context.temp_allocator)
		testing.expect(t, pok, "parse claude fixture")
		return row
	}

	// Pi ending with stopReason:"aborted" and non-empty errorMessage -> NOT ended_in_error!
	pi_abort := parse_pi(t, dir, "pi_abort.jsonl", strings.concatenate({
		`{"type":"session","id":"s1","timestamp":"2026-10-08T10:00:00Z","cwd":"/tmp/p"}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:01Z","message":{"role":"user","content":"run build"}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:02Z","message":{"role":"assistant","stopReason":"aborted","errorMessage":"Operation aborted","content":[]}}`, "\n",
	}, context.temp_allocator))
	testing.expect(t, !pi_abort.ended_in_error, "pi stopReason=aborted must NOT set ended_in_error")
	testing.expect_value(t, pi_abort.end_error_sig, "")

	// Pi ending with quota error -> ended_in_error = true, end_error_sig = "session:rate_limit"
	pi_quota := parse_pi(t, dir, "pi_quota.jsonl", strings.concatenate({
		`{"type":"session","id":"s2","timestamp":"2026-10-08T10:00:00Z","cwd":"/tmp/p"}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:01Z","message":{"role":"user","content":"run build"}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:02Z","message":{"role":"assistant","stopReason":"error","errorMessage":"API quota exceeded, resets at 18:00","content":[]}}`, "\n",
	}, context.temp_allocator))
	testing.expect(t, pi_quota.ended_in_error, "pi quota error must set ended_in_error")
	testing.expect_value(t, pi_quota.end_error_sig, "session:rate_limit")

	// Claude ending on user interrupt after an error -> NOT ended_in_error!
	cl_intr := parse_claude(t, dir, "cl_intr.jsonl", strings.concatenate({
		`{"type":"user","timestamp":"2026-10-08T10:00:00Z","cwd":"/tmp/p","message":{"role":"user","content":"run tests"}}`, "\n",
		`{"type":"assistant","timestamp":"2026-10-08T10:00:01Z","isApiErrorMessage":true,"error":"rate_limit","message":{"role":"assistant","content":[{"type":"text","text":"Rate limit"}]}}`, "\n",
		`{"type":"user","timestamp":"2026-10-08T10:00:02Z","message":{"role":"user","content":"[Request interrupted by user]"}}`, "\n",
	}, context.temp_allocator))
	testing.expect(t, !cl_intr.ended_in_error, "Claude ending on user interrupt must NOT set ended_in_error")
	testing.expect_value(t, cl_intr.end_error_sig, "")

	// Claude assistant error message carrying user-interrupt text -> NOT ended_in_error!
	cl_abort := parse_claude(t, dir, "cl_abort.jsonl", strings.concatenate({
		`{"type":"user","timestamp":"2026-10-08T10:00:00Z","cwd":"/tmp/p","message":{"role":"user","content":"run tests"}}`, "\n",
		`{"type":"assistant","timestamp":"2026-10-08T10:00:01Z","isApiErrorMessage":true,"message":{"role":"assistant","content":[{"type":"text","text":"Request interrupted by user"}]}}`, "\n",
	}, context.temp_allocator))
	testing.expect(t, !cl_abort.ended_in_error, "Claude aborted assistant turn must NOT set ended_in_error")
	testing.expect_value(t, cl_abort.end_error_sig, "")

	// Claude ending in rate_limit -> ended_in_error = true, end_error_sig = "session:rate_limit"
	cl_rl := parse_claude(t, dir, "cl_rl.jsonl", strings.concatenate({
		`{"type":"user","timestamp":"2026-10-08T10:00:00Z","cwd":"/tmp/p","message":{"role":"user","content":"run tests"}}`, "\n",
		`{"type":"assistant","timestamp":"2026-10-08T10:00:01Z","isApiErrorMessage":true,"error":"rate_limit","message":{"role":"assistant","content":[{"type":"text","text":"Rate limit exceeded"}]}}`, "\n",
	}, context.temp_allocator))
	testing.expect(t, cl_rl.ended_in_error, "Claude rate_limit must set ended_in_error")
	testing.expect_value(t, cl_rl.end_error_sig, "session:rate_limit")
	_ = heap
}

// 16. PR 3: Outcome-based zero-cost probes (Spec §3.2.B.1 & §5.1 #8), hardened err_sig (code/grep rejection,
//     structured <prefix>:exit_<code>, never bare bash:exit_nonzero), and external web:* signatures.
@(test)
tool_calls_pr3_outcome_probes_and_hardened_err_sig :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	// ---- A. Hardened err_sig: reject code comments, em-dash prose, and non-diagnostic grep lines ----
	s_comment := tool_calls_normalize_error("bash", "bash:build.sh test", "// error: this is just a source comment\nCommand exited with code 1")
	testing.expect_value(t, s_comment, "bash:build.sh test:exit_1")

	s_block_comment := tool_calls_normalize_error("bash", "bash:build.sh test", "/* fatal: comment banner */\n * error: another comment\nCommand exited with code 2")
	testing.expect_value(t, s_block_comment, "bash:build.sh test:exit_2")

	s_emdash := tool_calls_normalize_error("bash", "bash:build.sh test", "check_foo — error: prose explanation with em-dash\nCommand exited with code 1")
	testing.expect_value(t, s_emdash, "bash:build.sh test:exit_1")

	s_grep_line := tool_calls_normalize_error("bash", "bash:rg", "src/core/foo.odin:42: err_msg := \"error: failed to open\"\nCommand exited with code 1")
	testing.expect_value(t, s_grep_line, "bash:rg:exit_1")

	s_grep_col := tool_calls_normalize_error("bash", "bash:rg", "src/foo.c:10:5: return fatal_err;\nCommand exited with code 1")
	testing.expect_value(t, s_grep_col, "bash:rg:exit_1")

	// Genuine compiler & runtime diagnostics MUST still be extracted cleanly!
	s_clang := tool_calls_normalize_error("bash", "bash:clang", "foo.c:10:5: error: use of undeclared identifier 'x'\nCommand exited with code 1")
	testing.expectf(t, strings.contains(s_clang, "undeclared identifier"), "real clang diagnostic must be kept (got %q)", s_clang)

	s_odin := tool_calls_normalize_error("bash", "bash:odin test", "src/a.odin(10:5) Error: Undeclared name: bar\nCommand exited with code 1")
	testing.expectf(t, strings.contains(s_odin, "undeclared name"), "real Odin diagnostic must be kept (got %q)", s_odin)

	s_fail := tool_calls_normalize_error("bash", "bash:build.sh test", "FAIL: my_unit_test expected 1 got 2\nCommand exited with code 1")
	testing.expectf(t, strings.contains(s_fail, "my_unit_test"), "real FAIL summary must be kept (got %q)", s_fail)

	// Never emit bare "bash:exit_nonzero"!
	s_bare_code := tool_calls_normalize_error("bash", "bash", "Command exited with code 1")
	testing.expect_value(t, s_bare_code, "bash:cmd:exit_1")
	s_bare_nocode := tool_calls_normalize_error("bash", "bash", "}")
	testing.expect_value(t, s_bare_nocode, "bash:cmd:exit_nonzero")
	testing.expect(t, s_bare_nocode != "bash:exit_nonzero", "must never emit bare bash:exit_nonzero")

	// ---- B. External web-fetch errors encoded inside err_sig (`web:*`) ----
	testing.expect_value(t, tool_calls_normalize_error("fetch_content", "fetch_content", "HTTP 403 Forbidden (Cloudflare challenge)"), "web:http_403")
	testing.expect_value(t, tool_calls_normalize_error("web_fetch", "web_fetch", "Status 404 Not Found: page not found"), "web:http_404")
	testing.expect_value(t, tool_calls_normalize_error("fetch_content", "fetch_content", "Please enable JavaScript to view this page"), "web:js_rendered")
	testing.expect_value(t, tool_calls_normalize_error("web_fetch", "web_fetch", "Error: PDF too large (42MB exceeds page limit)"), "web:pdf_too_large")
	testing.expect_value(t, tool_calls_normalize_error("bash", "bash:curl", "curl: (22) The requested URL returned error: 403 Forbidden"), "web:http_403")
	testing.expect(t, tool_calls_is_external_web_sig("web:http_403"), "web:http_403 is external web sig")
	testing.expect(t, tool_calls_is_external_web_sig("web:pdf_too_large"), "web:pdf_too_large is external web sig")
	testing.expect(t, !tool_calls_is_external_web_sig("session:auth"), "session:auth is NOT external web sig")
	// Negative: API/auth 403 on a non-web tool must NOT become web:http_403!
	s_nonweb_403 := tool_calls_normalize_error("bash", "bash:git push", "remote: HTTP 403 Forbidden: token lacks push permission")
	testing.expectf(t, !tool_calls_is_external_web_sig(s_nonweb_403), "git push 403 must NOT be misclassified as web:* (got %q)", s_nonweb_403)

	// ---- C. Outcome-based zero-cost probes (Spec §3.2.B.1 & §5.1 #8) ----
	parse_arg :: proc(raw: string) -> json.Value {
		v, err := json.parse_string(raw, .JSON, false, context.temp_allocator)
		if err != nil do return nil
		return v
	}
	{
		tr: Tool_Call_Tracker
		tool_tracker_init(&tr, "/Users/fakeacct", "/Users/fakeacct", context.temp_allocator)

		// Turn 1: single read:enoent followed by a different successful op (glob) -> ZERO-COST PROBE!
		tool_tracker_record_call(&tr, "p1", "read", parse_arg(`{"path":"missing.txt"}`), 1000, 1, 1, "m")
		tool_tracker_record_result(&tr, "p1", "read", true, "ENOENT: no such file or directory", 1100, 1, "m")
		tool_tracker_record_call(&tr, "p2", "glob", parse_arg(`{"pattern":"*.txt"}`), 1200, 1, 1, "m")
		tool_tracker_record_result(&tr, "p2", "glob", false, "found.txt", 1300, 1, "m")

		// Turn 2: git check-ignore / test -f followed by different successful write -> ZERO-COST PROBE!
		tool_tracker_record_call(&tr, "p3", "bash", parse_arg(`{"command":"git check-ignore foo.txt"}`), 2000, 1, 2, "m")
		tool_tracker_record_result(&tr, "p3", "bash", true, "Command exited with code 1", 2100, 2, "m")
		tool_tracker_record_call(&tr, "p4", "bash", parse_arg(`{"command":"test -f bar.txt"}`), 2200, 1, 2, "m")
		tool_tracker_record_result(&tr, "p4", "bash", true, "Command exited with code 1", 2300, 2, "m")
		tool_tracker_record_call(&tr, "p5", "write", parse_arg(`{"path":"bar.txt","content":"hi"}`), 2400, 1, 2, "m")
		tool_tracker_record_result(&tr, "p5", "write", false, "ok", 2500, 2, "m")

		// Turn 3: repeated hallucinated-path read retry (same op family in same turn) -> STAYS FRICTION!
		tool_tracker_record_call(&tr, "r1", "read", parse_arg(`{"path":"bad1.txt"}`), 3000, 1, 3, "m")
		tool_tracker_record_result(&tr, "r1", "read", true, "ENOENT: no such file or directory", 3100, 3, "m")
		tool_tracker_record_call(&tr, "r2", "read", parse_arg(`{"path":"bad2.txt"}`), 3200, 1, 3, "m")
		tool_tracker_record_result(&tr, "r2", "read", true, "ENOENT: no such file or directory", 3300, 3, "m")
		tool_tracker_record_call(&tr, "r3", "glob", parse_arg(`{"pattern":"*.txt"}`), 3400, 1, 3, "m")
		tool_tracker_record_result(&tr, "r3", "glob", false, "ok", 3500, 3, "m")

		// Turn 4: single isolated error with NO subsequent different successful op in same turn -> STAYS FRICTION!
		tool_tracker_record_call(&tr, "iso1", "read", parse_arg(`{"path":"lonely.txt"}`), 4000, 1, 4, "m")
		tool_tracker_record_result(&tr, "iso1", "read", true, "ENOENT: no such file or directory", 4100, 4, "m")

		// Turn 5: Tier-1 harness breakage followed by different successful op -> NEVER demoted to probe!
		tool_tracker_record_call(&tr, "h1", "foo_missing", parse_arg(`{}`), 5000, 1, 5, "m")
		tool_tracker_record_result(&tr, "h1", "foo_missing", true, "<tool_use_error>Error: No such tool available: foo_missing</tool_use_error>", 5100, 5, "m")
		tool_tracker_record_call(&tr, "h2", "write", parse_arg(`{"path":"ok.txt"}`), 5200, 1, 5, "m")
		tool_tracker_record_result(&tr, "h2", "write", false, "ok", 5300, 5, "m")

		// Turn 6: External web:http_403 followed by different successful op -> NEVER demoted to is_benign_err!
		tool_tracker_record_call(&tr, "w1", "fetch_content", parse_arg(`{"url":"https://example.com"}`), 6000, 1, 6, "m")
		tool_tracker_record_result(&tr, "w1", "fetch_content", true, "HTTP 403 Forbidden", 6100, 6, "m")
		tool_tracker_record_call(&tr, "w2", "write", parse_arg(`{"path":"ok2.txt"}`), 6200, 1, 6, "m")
		tool_tracker_record_result(&tr, "w2", "write", false, "ok", 6300, 6, "m")

		// Turn 7: Single read:enoent followed by successful glob, BUT user interrupts in turn 8 -> STAYS FRICTION!
		tool_tracker_record_call(&tr, "i1", "read", parse_arg(`{"path":"intr.txt"}`), 7000, 1, 7, "m")
		tool_tracker_record_result(&tr, "i1", "read", true, "ENOENT: no such file or directory", 7100, 7, "m")
		tool_tracker_record_call(&tr, "i2", "glob", parse_arg(`{"pattern":"*.txt"}`), 7200, 1, 7, "m")
		tool_tracker_record_result(&tr, "i2", "glob", false, "ok", 7300, 7, "m")
		tool_tracker_record_user_interrupt(&tr, 8)

		// Turn 9: Single read:enoent followed by successful glob, BUT user sends concise correction in turn 10 -> STAYS FRICTION!
		tool_tracker_record_call(&tr, "c1", "read", parse_arg(`{"path":"corr.txt"}`), 9000, 1, 9, "m")
		tool_tracker_record_result(&tr, "c1", "read", true, "ENOENT: no such file or directory", 9100, 9, "m")
		tool_tracker_record_call(&tr, "c2", "glob", parse_arg(`{"pattern":"*.txt"}`), 9200, 1, 9, "m")
		tool_tracker_record_result(&tr, "c2", "glob", false, "ok", 9300, 9, "m")
		tool_tracker_record_user_correction(&tr, 10)

		tool_tracker_finalize(&tr)

		// Verify exact outcomes by index.
		testing.expect_value(t, len(tr.rows), 17)
		if len(tr.rows) == 17 {
			// Turn 1 p1: demoted to zero-cost probe
			testing.expect(t, tr.rows[0].is_benign_err && !tr.rows[0].is_error && tr.rows[0].err_sig == "", "Turn 1 read:enoent followed by glob must be zero-cost probe")
			// Turn 2 p3 & p4: git check-ignore + test -f (distinct op_classes bash:git check-ignore vs bash:test) followed by write -> both probes
			testing.expect(t, tr.rows[2].is_benign_err && !tr.rows[2].is_error && tr.rows[2].err_sig == "", "Turn 2 git check-ignore must be zero-cost probe")
			testing.expect(t, tr.rows[3].is_benign_err && !tr.rows[3].is_error && tr.rows[3].err_sig == "", "Turn 2 test -f must be zero-cost probe")
			// Turn 3 r1 & r2: repeated read retry -> MUST remain is_error=true
			testing.expect(t, tr.rows[5].is_error && !tr.rows[5].is_benign_err && tr.rows[5].err_sig == "read:enoent", "Turn 3 repeated read retry #1 stays error")
			testing.expect(t, tr.rows[6].is_error && !tr.rows[6].is_benign_err && tr.rows[6].err_sig == "read:enoent", "Turn 3 repeated read retry #2 stays error")
			// Turn 4 iso1: isolated error with no subsequent success -> stays error
			testing.expect(t, tr.rows[8].is_error && !tr.rows[8].is_benign_err, "Turn 4 isolated error stays error")
			// Turn 5 h1: Tier-1 harness breakage -> NEVER demoted
			testing.expect(t, tr.rows[9].is_error && !tr.rows[9].is_benign_err && tr.rows[9].err_sig == "tool_use_error:no_such_tool:foo_missing", "Turn 5 Tier-1 breakage must never be demoted")
			// Turn 6 w1: external web:http_403 -> keeps web:http_403 (not demoted to benign)
			testing.expect(t, tr.rows[11].is_error && !tr.rows[11].is_benign_err && tr.rows[11].err_sig == "web:http_403", "Turn 6 web:http_403 keeps explicit web:* err_sig")
			// Turn 7 i1: user interrupt in next turn -> stays error
			testing.expect(t, tr.rows[13].is_error && !tr.rows[13].is_benign_err, "Turn 7 error before user interrupt stays error")
			// Turn 9 c1: user correction in next turn -> stays error
			testing.expect(t, tr.rows[15].is_error && !tr.rows[15].is_benign_err, "Turn 9 error before user correction stays error")
		}
	}

	// Verify user correction prevents probe demotion explicitly in a small tracker.
	{
		tr: Tool_Call_Tracker
		tool_tracker_init(&tr, "/Users/fakeacct", "/Users/fakeacct", context.temp_allocator)
		tool_tracker_record_call(&tr, "c1", "read", `{"path":"corr.txt"}`, 1000, 1, 1, "m")
		tool_tracker_record_result(&tr, "c1", "read", true, "ENOENT: no such file or directory", 1100, 1, "m")
		tool_tracker_record_call(&tr, "c2", "glob", `{"pattern":"*.txt"}`, 1200, 1, 1, "m")
		tool_tracker_record_result(&tr, "c2", "glob", false, "ok", 1300, 1, "m")
		tool_tracker_record_user_correction(&tr, 2)
		tool_tracker_finalize(&tr)
		testing.expect_value(t, len(tr.rows), 2)
		if len(tr.rows) == 2 {
			testing.expect(t, tr.rows[0].is_error && !tr.rows[0].is_benign_err, "user correction in next turn prevents probe demotion")
		}
	}
}

// 17. PR 3 review failing-first regression tests:
//     - P1 #1: web:* never leaks onto non-web tools (wrangler/pytest) or loopback/localhost targets
//     - P2 #4 & #5: user-turn alignment for multi-step agent loops & error-end turns, plus session_stats consistency
//     - P2 #8: tsc/go/ruff/flake8 compiler/linter diagnostics preserved while grep lines stay rejected
@(test)
tool_calls_pr3_review_fixes_regression :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	heap := runtime.heap_allocator()

	parse_arg :: proc(raw: string) -> json.Value {
		v, err := json.parse_string(raw, .JSON, false, context.temp_allocator)
		if err != nil do return nil
		return v
	}

	// ---- P1 #1: web:* MUST require web tool AND exclude loopback/localhost targets ----
	s_wrangler := tool_calls_normalize_error("bash", "bash:npx wrangler", "Error: Cloudflare API authentication failed (403 Forbidden)")
	testing.expectf(t, !tool_calls_is_external_web_sig(s_wrangler), "P1#1: npx wrangler Cloudflare auth error must NOT be web:* (got %q)", s_wrangler)

	s_pytest_pdf := tool_calls_normalize_error("bash", "bash:pytest", "AssertionError: generated PDF exceeds 10MB size limit")
	testing.expectf(t, !tool_calls_is_external_web_sig(s_pytest_pdf), "P1#1: pytest PDF size error must NOT be web:* (got %q)", s_pytest_pdf)

	s_pytest_js := tool_calls_normalize_error("bash", "bash:pytest", "AssertionError: expected page not to say 'Please enable JavaScript'")
	testing.expectf(t, !tool_calls_is_external_web_sig(s_pytest_js), "P1#1: pytest JS error must NOT be web:* (got %q)", s_pytest_js)

	s_curl_local_out := tool_calls_normalize_error("bash", "bash:curl", "curl: (22) http://localhost:3000/api returned error: 404 Not Found")
	testing.expectf(t, !tool_calls_is_external_web_sig(s_curl_local_out), "P1#1: curl to localhost in output must NOT be web:* (got %q)", s_curl_local_out)

	// Loopback URL only present in tool input arguments (output only says "HTTP 404 Not Found" / "HTTP 403 Forbidden")
	{
		tr: Tool_Call_Tracker
		tool_tracker_init(&tr, "/Users/fakeacct", "/Users/fakeacct", context.temp_allocator)
		tool_tracker_record_call(&tr, "loc1", "bash", parse_arg(`{"command":"curl -f http://localhost:3000/api/health"}`), 1000, 1, 1, "m")
		tool_tracker_record_result(&tr, "loc1", "bash", true, "curl: (22) The requested URL returned error: 404 Not Found", 1100, 1, "m")
		tool_tracker_record_call(&tr, "loc2", "fetch_content", parse_arg(`{"url":"http://127.0.0.1:8080/status"}`), 2000, 1, 2, "m")
		tool_tracker_record_result(&tr, "loc2", "fetch_content", true, "HTTP 403 Forbidden", 2100, 2, "m")
		tool_tracker_record_call(&tr, "ext1", "fetch_content", parse_arg(`{"url":"https://docs.example.com/manual.pdf"}`), 3000, 1, 3, "m")
		tool_tracker_record_result(&tr, "ext1", "fetch_content", true, "HTTP 403 Forbidden", 3100, 3, "m")
		tool_tracker_finalize(&tr)
		testing.expect_value(t, len(tr.rows), 3)
		if len(tr.rows) == 3 {
			testing.expectf(t, !tool_calls_is_external_web_sig(tr.rows[0].err_sig), "P1#1: curl localhost input must NOT be web:* (got %q)", tr.rows[0].err_sig)
			testing.expectf(t, !tool_calls_is_external_web_sig(tr.rows[1].err_sig), "P1#1: fetch_content 127.0.0.1 input must NOT be web:* (got %q)", tr.rows[1].err_sig)
			testing.expect_value(t, tr.rows[2].err_sig, "web:http_403")
		}
	}

	// ---- P2 #8: Real compiler/linter diagnostics without `error:` prefix preserved; grep lines rejected ----
	s_tsc := tool_calls_normalize_error("bash", "bash:tsc", "src/app.ts:10:5 - error TS2322: Type 'string' is not assignable to type 'number'.\nCommand exited with code 2")
	testing.expectf(t, strings.contains(s_tsc, "ts2322"), "P2#8: tsc --pretty diagnostic must be preserved (got %q)", s_tsc)

	s_go_undef := tool_calls_normalize_error("bash", "bash:go build", "pkg/foo.go:42:12: undefined: myHelper\nCommand exited with code 1")
	testing.expectf(t, strings.contains(s_go_undef, "undefined: myhelper"), "P2#8: go build undefined diagnostic must be preserved (got %q)", s_go_undef)

	s_go_cannot := tool_calls_normalize_error("bash", "bash:go build", "pkg/foo.go:18:5: cannot use x (variable of type int) as string value\nCommand exited with code 1")
	testing.expectf(t, strings.contains(s_go_cannot, "cannot use"), "P2#8: go build cannot-use diagnostic must be preserved (got %q)", s_go_cannot)

	s_ruff := tool_calls_normalize_error("bash", "bash:ruff", "src/main.py:12:1: F401 `os` imported but unused\nCommand exited with code 1")
	testing.expectf(t, strings.contains(s_ruff, "f401"), "P2#8: ruff F401 diagnostic must be preserved (got %q)", s_ruff)

	s_grep_still_rej := tool_calls_normalize_error("bash", "bash:rg", "src/a.go:42: return fmt.Errorf(\"error: bad\")\nCommand exited with code 1")
	testing.expect_value(t, s_grep_still_rej, "bash:rg:exit_1")

	// ---- P2 #4 & #5: Real Pi transcript user-turn alignment & session_stats consistency ----
	dir, derr := os.make_directory_temp("", "dh-tc-pr3-rev-*", context.temp_allocator)
	if !testing.expectf(t, derr == nil, "make temp dir: %v", derr) do return
	defer os.remove_all(dir)

	parse_pi_rows :: proc(t: ^testing.T, dir, name, body: string) -> Session_Stats_Row {
		p := fmt.tprintf("%s/%s", dir, name)
		_ = os.write_entire_file(p, transmute([]u8)body)
		real_p := fs_real(p)
		sb: posix.stat_t
		ok := posix.lstat(strings.clone_to_cstring(real_p, context.temp_allocator), &sb) == .OK
		testing.expect(t, ok, "stat pi fixture")
		st := stamp_of_stat(&sb)
		src := Memory_Source{path = real_p, root_real = fs_real(dir), kind = "transcript", harness = "pi", mtime_ns = st.mtime, size = st.size, inode = st.inode}
		_, _, _, _, row, pok := memory_chunk_pi_transcript(src, context.temp_allocator)
		testing.expect(t, pok, "parse pi fixture")
		return row
	}

	// P2 #4a: Multi-step agent loop within ONE user turn with assistant prose between calls:
	//   user prompt (user_turn 1) ->
	//   asst prose + read fail (prose turn 1) ->
	//   asst prose + grep ok   (prose turn 2) ->
	//   asst prose + read retry (prose turn 3)
	// Both reads are in the SAME user turn -> read #1 MUST NOT be demoted to a probe!
	row_loop := parse_pi_rows(t, dir, "multi_step_loop.jsonl", strings.concatenate({
		`{"type":"session","id":"loop1","timestamp":"2026-10-08T10:00:00Z","cwd":"/tmp/p"}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:01Z","message":{"role":"user","content":"Check config file"}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:02Z","message":{"role":"assistant","content":[{"type":"text","text":"Let me read config.toml"},{"type":"toolCall","id":"l1","name":"read","arguments":{"path":"config.toml"}}]}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:03Z","message":{"role":"toolResult","toolCallId":"l1","toolName":"read","isError":true,"content":"ENOENT: no such file or directory"}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:04Z","message":{"role":"assistant","content":[{"type":"text","text":"Let me search for config"},{"type":"toolCall","id":"l2","name":"grep","arguments":{"pattern":"config"}}]}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:05Z","message":{"role":"toolResult","toolCallId":"l2","toolName":"grep","isError":false,"content":"cfg/settings.toml"}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:06Z","message":{"role":"assistant","content":[{"type":"text","text":"Trying another path"},{"type":"toolCall","id":"l3","name":"read","arguments":{"path":"cfg/missing.toml"}}]}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:07Z","message":{"role":"toolResult","toolCallId":"l3","toolName":"read","isError":true,"content":"ENOENT: no such file or directory"}}`, "\n",
	}, context.temp_allocator))
	testing.expect_value(t, len(row_loop.tool_call_rows), 3)
	if len(row_loop.tool_call_rows) == 3 {
		testing.expect(t, row_loop.tool_call_rows[0].is_error && !row_loop.tool_call_rows[0].is_benign_err, "P2#4: read fail before grep + read retry in same user turn must stay is_error=true")
		testing.expect(t, row_loop.tool_call_rows[2].is_error && !row_loop.tool_call_rows[2].is_benign_err, "P2#4: second read fail stays is_error=true")
	}

	// P2 #5: Clean zero-cost probe in a single user turn (read fail -> glob ok, no further read) MUST be demoted
	// AND session_stats.max_err_streak must agree (0, not 1)!
	row_probe := parse_pi_rows(t, dir, "clean_probe_stats.jsonl", strings.concatenate({
		`{"type":"session","id":"prb1","timestamp":"2026-10-08T10:00:00Z","cwd":"/tmp/p"}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:01Z","message":{"role":"user","content":"Find and write file"}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:02Z","message":{"role":"assistant","content":[{"type":"text","text":"Checking file"},{"type":"toolCall","id":"p1","name":"read","arguments":{"path":"maybe.txt"}}]}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:03Z","message":{"role":"toolResult","toolCallId":"p1","toolName":"read","isError":true,"content":"ENOENT: no such file or directory"}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:04Z","message":{"role":"assistant","content":[{"type":"text","text":"Writing it"},{"type":"toolCall","id":"p2","name":"write","arguments":{"path":"maybe.txt","content":"hi"}}]}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:05Z","message":{"role":"toolResult","toolCallId":"p2","toolName":"write","isError":false,"content":"ok"}}`, "\n",
	}, context.temp_allocator))
	testing.expect_value(t, len(row_probe.tool_call_rows), 2)
	if len(row_probe.tool_call_rows) == 2 {
		testing.expect(t, row_probe.tool_call_rows[0].is_benign_err && !row_probe.tool_call_rows[0].is_error, "P2#4: single read probe followed by write in same user turn demoted")
		testing.expect_value(t, row_probe.max_err_streak, 0)
	}

	// P2 #4b: Assistant turn ending in error after prose-incremented turn_idx in same user turn prevents probe demotion!
	row_err_end := parse_pi_rows(t, dir, "error_end_same_user_turn.jsonl", strings.concatenate({
		`{"type":"session","id":"ee1","timestamp":"2026-10-08T10:00:00Z","cwd":"/tmp/p"}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:01Z","message":{"role":"user","content":"Check and update"}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:02Z","message":{"role":"assistant","content":[{"type":"text","text":"Reading"},{"type":"toolCall","id":"e1","name":"read","arguments":{"path":"missing.txt"}}]}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:03Z","message":{"role":"toolResult","toolCallId":"e1","toolName":"read","isError":true,"content":"ENOENT: no such file or directory"}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:04Z","message":{"role":"assistant","content":[{"type":"text","text":"Writing"},{"type":"toolCall","id":"e2","name":"write","arguments":{"path":"missing.txt","content":"ok"}}]}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:05Z","message":{"role":"toolResult","toolCallId":"e2","toolName":"write","isError":false,"content":"ok"}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:06Z","message":{"role":"assistant","stopReason":"error","errorMessage":"provider failed","content":[]}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:10Z","message":{"role":"user","content":"Next unrelated task"}}`, "\n",
		`{"type":"message","timestamp":"2026-10-08T10:00:11Z","message":{"role":"assistant","content":[{"type":"text","text":"All good"}]}}`, "\n",
	}, context.temp_allocator))
	testing.expect_value(t, len(row_err_end.tool_call_rows), 2)
	if len(row_err_end.tool_call_rows) == 2 {
		testing.expect(t, row_err_end.tool_call_rows[0].is_error && !row_err_end.tool_call_rows[0].is_benign_err, "P2#4: error_end in same user turn must prevent probe demotion even when later user turn succeeds")
	}
	_ = heap
}

// PR 3 Round 2 review fixes: grep hits on `type`/`cannot` lines are not diagnostics, and session_stats
// recounts after a probe demotion use the same rules as the streaming path.
@(test)
tool_calls_pr3_round2_grep_diag_and_demotion_stats :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	// ---- P2: grep match lines are not diagnostics ----
	for out in ([]string{
		"pkg/x.go:12:type Foo struct {\nCommand exited with code 1",
		"src/a.ts:3:type Props = {\nCommand exited with code 1",
		"docs/a.md:12:cannot be used with --force\nCommand exited with code 1",
	}) {
		s := tool_calls_normalize_error("bash", "bash:rg", out)
		testing.expectf(t, s == "bash:rg:exit_1", "grep hit must be rejected as a diagnostic: %q -> %q", out, s)
	}
	s_cannot := tool_calls_normalize_error("bash", "bash:go build", "x.go:12:5: cannot use y (variable of type int) as string value\nCommand exited with code 1")
	testing.expectf(t, strings.contains(s_cannot, "cannot use"), "go build cannot-use diagnostic kept (got %q)", s_cannot)
	s_undef := tool_calls_normalize_error("bash", "bash:go build", "x.go:3:2: undefined: foo\nCommand exited with code 1")
	testing.expectf(t, strings.contains(s_undef, "undefined: foo"), "go build undefined diagnostic kept (got %q)", s_undef)
	s_ts := tool_calls_normalize_error("bash", "bash:tsc", "src/app.ts:10:5 - error TS2322: Type 'string' is not assignable to type 'number'.\nCommand exited with code 2")
	testing.expectf(t, strings.contains(s_ts, "ts2322"), "tsc diagnostic kept (got %q)", s_ts)
	s_cc := tool_calls_normalize_error("bash", "bash:make", "src/main.c:7: error: expected ';' before '}' token\nCommand exited with code 2")
	testing.expectf(t, strings.contains(s_cc, "expected"), "compiler error: diagnostic kept (got %q)", s_cc)

	// ---- P2: session_stats recount after a probe demotion ----
	dir, derr := os.make_directory_temp("", "dh-tc-pr3-r2-*", context.temp_allocator)
	if !testing.expectf(t, derr == nil, "make temp dir: %v", derr) do return
	defer os.remove_all(dir)

	parse_pi :: proc(t: ^testing.T, dir, name, body: string) -> Session_Stats_Row {
		p := fmt.tprintf("%s/%s", dir, name)
		_ = os.write_entire_file(p, transmute([]u8)body)
		real_p := fs_real(p)
		sb: posix.stat_t
		ok := posix.lstat(strings.clone_to_cstring(real_p, context.temp_allocator), &sb) == .OK
		testing.expect(t, ok, "stat pi fixture")
		st := stamp_of_stat(&sb)
		src := Memory_Source{path = real_p, root_real = fs_real(dir), kind = "transcript", harness = "pi", mtime_ns = st.mtime, size = st.size, inode = st.inode}
		_, _, _, _, row, pok := memory_chunk_pi_transcript(src, context.temp_allocator)
		testing.expect(t, pok, "parse pi fixture")
		return row
	}
	call_line :: proc(b: ^strings.Builder, id, name, args: string, sec: int) {
		fmt.sbprintf(b, `{{"type":"message","timestamp":"2026-10-08T10:%02d:%02d.000Z","message":{{"role":"assistant","content":[{{"type":"text","text":"step %s"}},{{"type":"toolCall","id":%q,"name":%q,"arguments":%s}}]}}}}`+"\n", sec / 60, sec % 60, id, id, name, args)
	}
	result_line :: proc(b: ^strings.Builder, id, name: string, is_err: bool, content: string, sec: int) {
		fmt.sbprintf(b, `{{"type":"message","timestamp":"2026-10-08T10:%02d:%02d.500Z","message":{{"role":"toolResult","toolCallId":%q,"toolName":%q,"isError":%v,"content":%q}}}}`+"\n", sec / 60, sec % 60, id, name, is_err, content)
	}
	user_line :: proc(b: ^strings.Builder, text: string, sec: int) {
		fmt.sbprintf(b, `{{"type":"message","timestamp":"2026-10-08T10:%02d:%02d.000Z","message":{{"role":"user","content":%q}}}}`+"\n", sec / 60, sec % 60, text)
	}

	// 1. Long session past the per-parse row cap (cap 5, 10 rows) with ONE demoted probe:
	//    streaming counts 9 errors -> recount MUST be 9 - 1 = 8 (not 5 retained error rows).
	{
		old_per_parse := tool_calls_max_per_parse
		defer tool_calls_max_per_parse = old_per_parse
		tool_calls_max_per_parse = 5

		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, `{"type":"session","id":"cap1","timestamp":"2026-10-08T10:00:00Z","cwd":"/tmp/p"}`+"\n")
		user_line(&b, "Create the notes file", 1)
		call_line(&b, "p1", "read", `{"path":"notes.txt"}`, 2)
		result_line(&b, "p1", "read", true, "ENOENT: no such file or directory", 2)
		call_line(&b, "p2", "write", `{"path":"notes.txt","content":"hi"}`, 3)
		result_line(&b, "p2", "write", false, "ok", 3)
		user_line(&b, "Now build every target", 10)
		for i in 0 ..< 8 {
			id := fmt.tprintf("m%d", i)
			call_line(&b, id, "bash", fmt.tprintf(`{"command":"make target%d"}`, i), 11 + i)
			result_line(&b, id, "bash", true, fmt.tprintf("make: *** No rule to make target 'target%d'.  Stop.\nCommand exited with code 2", i), 11 + i)
		}
		row := parse_pi(t, dir, "long_cap_probe.jsonl", strings.to_string(b))
		testing.expect_value(t, len(row.tool_call_rows), 5)
		testing.expectf(t, strings.contains(row.episode_summary, "8 errors"), "tool_err_count must be streaming 9 - 1 demoted = 8 (summary %q)", row.episode_summary)
		testing.expect_value(t, row.max_err_streak, 8) // rows trimmed -> streaming streak kept
	}

	// 2. Untrimmed session with a demoted probe: failed_then_succeeded keyed on stats_canonical_tool_sig.
	//    read b.txt fails, read b.txt+limit succeeds (same arg_hash, different canonical sig) -> NOT counted;
	//    read c.txt fails, read c.txt succeeds (identical call) -> counted. Streaming value = 1.
	{
		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, `{"type":"session","id":"fts1","timestamp":"2026-10-08T10:00:00Z","cwd":"/tmp/p"}`+"\n")
		user_line(&b, "Inspect files", 1)
		call_line(&b, "r1", "read", `{"path":"b.txt"}`, 2)
		result_line(&b, "r1", "read", true, "EACCES: permission denied", 2)
		call_line(&b, "r2", "read", `{"path":"b.txt","limit":5}`, 3)
		result_line(&b, "r2", "read", false, "line1", 3)
		call_line(&b, "r3", "read", `{"path":"c.txt"}`, 4)
		result_line(&b, "r3", "read", true, "EACCES: permission denied", 4)
		call_line(&b, "r4", "read", `{"path":"c.txt"}`, 5)
		result_line(&b, "r4", "read", false, "line1", 5)
		user_line(&b, "Create the notes file", 10)
		call_line(&b, "p1", "read", `{"path":"notes.txt"}`, 11)
		result_line(&b, "p1", "read", true, "ENOENT: no such file or directory", 11)
		call_line(&b, "p2", "write", `{"path":"notes.txt","content":"hi"}`, 12)
		result_line(&b, "p2", "write", false, "ok", 12)
		row := parse_pi(t, dir, "fts_keying_probe.jsonl", strings.to_string(b))
		testing.expect_value(t, len(row.tool_call_rows), 6)
		if len(row.tool_call_rows) == 6 {
			testing.expect(t, row.tool_call_rows[4].is_benign_err && !row.tool_call_rows[4].is_error, "notes.txt read probe demoted")
		}
		testing.expect_value(t, row.failed_then_succeeded, 1)
		testing.expect_value(t, row.max_err_streak, 1)
		testing.expectf(t, strings.contains(row.episode_summary, "2 errors"), "tool_err_count = 3 - 1 demoted (summary %q)", row.episode_summary)
	}
}

// A transcript indexed while retention was 60 days (tool_calls_ver 2) lost only calls older than
// now - 60 days. One that started before that is re-read and gets them back; one that started after
// is complete, so it is restamped without being re-read.
@(test)
tool_calls_widened_retention_backfills_indexed_transcripts :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "widen")

	now_s := time.time_to_unix(time.now())
	ui := Caller{kind = .UI}
	write_session :: proc(env: ^Tc_Test_Env, name, id: string, at: i64) -> string {
		path := fmt.tprintf("%s/sessions/--repo-alpha--/%s.jsonl", env.pi_agent, name)
		call := fmt.tprintf("toolu_%s_000001", id)
		ok := tk_write(path, fmt.tprintf(
			`{{"type":"session","version":3,"id":%q,"timestamp":%q,"cwd":%q}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":%q,"name":"bash","arguments":{{"command":"git status"}}}}]}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":%q,"toolName":"bash","isError":false,"content":"ok"}}}}`+"\n",
			id, tc_iso_at(at), env.proj, tc_iso_at(at + 1), (at + 1) * 1000, call, tc_iso_at(at + 2), (at + 2) * 1000, call,
		))
		if !ok do return ""
		tc_set_mtime(path, at + 2)
		return fs_real(path)
	}
	// "old" started 61 days ago: its call was dropped under 60 days. "recent" started 59 days ago.
	old_path := write_session(&env, "2026-10-01T10-00-00_old", "old", now_s - 61 * 86400)
	recent_path := write_session(&env, "2026-10-03T10-00-00_recent", "recent", now_s - 59 * 86400)
	testing.expect(t, old_path != "" && recent_path != "")

	// The core before this change: 60-day retention, sources stamped with its tool_calls_ver (2).
	tool_calls_retention_days = 60
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)
	rw, oerr := sq.open_readwrite(memory_db_path())
	testing.expect_value(t, oerr, "")
	testing.expect_value(t, tc_q_int(rw, "SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id WHERE s.path = ?1", old_path), i64(0))
	testing.expect_value(t, tc_q_int(rw, "SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id WHERE s.path = ?1", recent_path), i64(1))
	// Drop the recent one's row: a re-read would bring it back, a restamp leaves it gone.
	testing.expect_value(t, sq.exec(rw, fmt.tprintf("DELETE FROM tool_calls WHERE source_id = (SELECT source_id FROM sources WHERE path = '%s'); UPDATE sources SET tool_calls_ver = 2;", recent_path)), "")
	sq.close(rw)

	tool_calls_retention_days = TOOL_CALLS_RETENTION_DAYS
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)
	ro, _ := memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id WHERE s.path = ?1", old_path), i64(1))
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id WHERE s.path = ?1", recent_path), i64(0))
	testing.expect_value(t, tc_q_int(ro, "SELECT tool_calls_ver FROM sources WHERE path = ?1", old_path), i64(TOOL_CALLS_SCHEMA_VER))
	testing.expect_value(t, tc_q_int(ro, "SELECT tool_calls_ver FROM sources WHERE path = ?1", recent_path), i64(TOOL_CALLS_SCHEMA_VER))
}

// The restamp check's first timestamp, on the shapes a transcript can start with: none in the first
// 16 KB, a future one, Claude Code's summary line and its snapshot with a nested timestamp.
@(test)
tool_calls_first_ts_of_transcript_shapes :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := tc_test_dir("firstts")
	defer os.remove_all(dir)
	now_s := time.time_to_unix(time.now())
	at :: proc(dir, name, body: string) -> string {
		p := fmt.tprintf("%s/%s.jsonl", dir, name)
		tk_write(p, body)
		return p
	}
	old, future := now_s - 90 * 86400, now_s + 30 * 86400
	cases := []struct {
		name, body: string,
		want:       i64,
	}{
		{"pi", fmt.tprintf(`{{"type":"session","version":3,"id":"p","timestamp":%q,"cwd":"/x"}}`+"\n", tc_iso_at(old)), old * 1000},
		{"summary", fmt.tprintf(`{{"type":"summary","summary":"s","leafUuid":"u"}}`+"\n"+`{{"type":"user","uuid":"a","timestamp":%q}}`+"\n", tc_iso_at(old)), old * 1000},
		{"snapshot", fmt.tprintf(`{{"type":"file-history-snapshot","messageId":"m","snapshot":{{"messageId":"m","trackedFileBackups":{{}},"timestamp":%q}}}}`+"\n", tc_iso_at(old)), old * 1000},
		{"future", fmt.tprintf(`{{"type":"session","id":"f","timestamp":%q}}`+"\n", tc_iso_at(future)), future * 1000},
		{"none", `{"type":"summary","summary":"no time here"}` + "\n", 0},
		{"late", fmt.tprintf(`{{"type":"summary","summary":%q}}`+"\n"+`{{"timestamp":%q}}`+"\n", strings.repeat("x", 17 * 1024, context.temp_allocator), tc_iso_at(old)), 0},
	}
	for c in cases {
		testing.expectf(t, memory_transcript_first_ts_ms(at(dir, c.name, c.body)) == c.want, "%s: want %d", c.name, c.want)
	}
	link := fmt.tprintf("%s/link.jsonl", dir)
	testing.expect_value(t, os.symlink(fmt.tprintf("%s/pi.jsonl", dir), link), nil)
	testing.expect_value(t, memory_transcript_first_ts_ms(link), i64(0))
	testing.expect_value(t, memory_transcript_first_ts_ms(strings.repeat("a", 5000, context.temp_allocator)), i64(0))
}

// The row ceiling drops the oldest rows first, by ts_ms then id, and walks idx_tool_calls_ts
// rather than scanning and sorting the table inside the write lock.
@(test)
tool_calls_row_ceiling_drops_oldest_ties_by_id :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "ceiling")

	testing.expect(t, run_command(Memory_Rebuild{full = true}, Caller{kind = .UI}).ok)
	rw, oerr := sq.open_readwrite(memory_db_path())
	testing.expect_value(t, oerr, "")
	defer sq.close(rw)
	now_s := time.time_to_unix(time.now())
	tt := (now_s - 86400) * 1000
	testing.expect_value(t, sq.exec(rw, fmt.tprintf(`DELETE FROM tool_calls;
		INSERT INTO tool_calls(id, source_id, ts_ms) VALUES (1, 1, %d), (2, 1, %d), (3, 1, %d), (4, 1, %d), (5, 1, %d);
		DELETE FROM meta WHERE key = 'tool_calls_last_prune_s';`, tt, tt, tt + 1, tt, tt + 2)), "")

	tool_calls_max_rows = 3
	pruned, perr := memory_prune_expired_tool_calls(rw, now_s)
	testing.expect_value(t, perr, "")
	testing.expect_value(t, pruned, 2)
	if st, _ := sq.prepare(rw, "SELECT group_concat(id, ',') FROM (SELECT id FROM tool_calls ORDER BY id)"); st != nil {
		if sq.step(st) == sq.ROW do testing.expect_value(t, sq.column_text(st, 0), "3,4,5")
		sq.finalize(st)
	}

	plan :: proc(db: ^sq.DB, q: string) -> string {
		b := strings.builder_make(context.temp_allocator)
		st, _ := sq.prepare_any(db, strings.concatenate({"EXPLAIN QUERY PLAN ", q}, context.temp_allocator))
		if st == nil do return ""
		defer sq.finalize(st)
		for sq.step(st) == sq.ROW {
			strings.write_string(&b, sq.column_text(st, 3))
			strings.write_byte(&b, ';')
		}
		return strings.to_string(b)
	}
	p_del := plan(rw, "DELETE FROM tool_calls WHERE ts_ms < 1")
	testing.expectf(t, strings.contains(p_del, "idx_tool_calls_ts"), "the expiry delete uses idx_tool_calls_ts: %s", p_del)
	p_cap := plan(rw, "SELECT id FROM tool_calls ORDER BY ts_ms ASC, id ASC LIMIT 1")
	testing.expectf(t, strings.contains(p_cap, "idx_tool_calls_ts") && !strings.contains(p_cap, "TEMP B-TREE"), "the ceiling walks idx_tool_calls_ts without a sort: %s", p_cap)
}

// A v11 index gains idx_tool_calls_ts in place: rows kept, no rebuild.
@(test)
tool_calls_v11_to_v12_adds_ts_index_in_place :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "v12")

	testing.expect(t, run_command(Memory_Rebuild{full = true}, Caller{kind = .UI}).ok)
	db_path := memory_db_path()
	{
		raw, _ := sq.open_readwrite(db_path)
		testing.expect_value(t, sq.exec(raw, `DROP INDEX IF EXISTS idx_tool_calls_ts;
			INSERT INTO tool_calls(source_id, ts_ms) VALUES (1, 1000);
			INSERT OR REPLACE INTO meta(key, value) VALUES ('schema_version', '11');`), "")
		sq.close(raw)
	}
	rw, oerr := memory_open_db(db_path)
	testing.expect_value(t, oerr, "")
	if rw != nil {
		testing.expect_value(t, memory_read_schema_version(rw), MEMORY_SCHEMA_VERSION)
		testing.expect_value(t, tc_q_int(rw, "SELECT COUNT(*) FROM tool_calls"), i64(1))
		testing.expect_value(t, tc_q_int(rw, "SELECT COUNT(*) FROM sqlite_master WHERE name = 'idx_tool_calls_ts'"), i64(1))
		testing.expect_value(t, tc_q_int(rw, "SELECT COUNT(*) FROM meta WHERE key = 'needs_vacuum'"), i64(0))
		sq.close(rw)
	}
}

@(private = "file")
tc_q_text :: proc(db: ^sq.DB, sql_s: string, p1 := "") -> string {
	st, err := sq.prepare_any(db, sql_s)
	if err != "" || st == nil do return "<error>"
	defer sq.finalize(st)
	if p1 != "" do sq.bind_text(st, 1, p1)
	if sq.step(st) == sq.ROW do return sq.column_text(st, 0)
	return "<none>"
}

// One pi assistant message making `calls` (a JSON array's elements) and its results, at `at` seconds.
@(private = "file")
tc_pi_turn :: proc(b: ^strings.Builder, at: i64, calls: string, results: ..[3]string) {
	fmt.sbprintf(b, `{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[%s]}}}}`+"\n", tc_iso_at(at), at * 1000, calls)
	for r, i in results { // {id, "err" or "", output}
		fmt.sbprintf(b, `{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":%q,"toolName":"bash","isError":%v,"content":%q}}}}`+"\n", tc_iso_at(at, 100 + i), r[0], r[1] == "err", r[2])
	}
}

// call_text: every call's argument text, redacted (planted API keys, an Authorization header, .env
// lines, a secret path, an edit's body, the home folder); results only for an error and its 3
// neighbours on each side (not a command that dumps secrets), the error's cut to its first and last KB. batch_id: one per pi assistant
// message and per Claude Code message.id. sources.role and a pi subagent's agent_role from sections.
@(test)
tool_calls_call_text_batches_and_roles :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "calltext")
	now_s := time.time_to_unix(time.now())
	t0 := now_s - 600
	home := os.get_env("HOME", context.temp_allocator)
	SECRETS :: [?]string{"sk-ant-api03-PLANTEDKEY0123456789abcdef", "PLANTEDBEARER0123456789xyz", "sk-proj-PLANTEDENVKEY0123456789ab", "PLANTEDAWSSECRET0123456789abcdefgh", "PLANTED_EDIT_BODY", "PLANTED_RESULT_FAR", "PLANTEDPEMBODY"}

	b := strings.builder_make()
	fmt.sbprintf(&b, `{{"type":"session","version":3,"id":"ct1","timestamp":%q,"cwd":%q}}`+"\n", tc_iso_at(t0), env.proj)
	// A probe: its error is demoted (a success in another family follows), so neither it nor the
	// neighbours it gave a result at the time keep one.
	tc_pi_turn(&b, t0, `{"type":"toolCall","id":"ct_p","name":"bash","arguments":{"command":"python3 probe.py"}}`, {"ct_p", "err", "Traceback: probe failed"})
	tc_pi_turn(&b, t0 + 1,
		fmt.tprintf(`{{"type":"toolCall","id":"ct_a1","name":"bash","arguments":{{"command":"curl -H 'Authorization: Bearer %s' -H 'x-api-key: %s' https://api.example.com"}}}},{{"type":"toolCall","id":"ct_a2","name":"bash","arguments":{{"command":"ls %s/notes"}}}}`, SECRETS[1], SECRETS[0], home),
		{"ct_a1", "", "PLANTED_RESULT_FAR ok"}, {"ct_a2", "", "notes"})
	tc_pi_turn(&b, t0 + 2, `{"type":"toolCall","id":"ct_b","name":"bash","arguments":{"command":"cat ~/.ssh/id_rsa"}}`, {"ct_b", "", "no"})
	tc_pi_turn(&b, t0 + 2, fmt.tprintf(`{{"type":"toolCall","id":"ct_g","name":"subagent","arguments":{{"task":"deploy with OPENAI_API_KEY=%s then\n-----BEGIN RSA PRIVATE KEY-----\nPLANTEDPEMBODY\n-----END RSA PRIVATE KEY-----\nreport","agent":"deckhand.worker"}}}}`, SECRETS[2]), {"ct_g", "", "started"})
	tc_pi_turn(&b, t0 + 3, fmt.tprintf(`{{"type":"toolCall","id":"ct_c","name":"write","arguments":{{"path":%q,"content":"PLANTED_EDIT_BODY"}}}}`, fmt.tprintf("%s/a.txt", env.proj)), {"ct_c", "", "wrote"})
	// n1..n9 (one op family, so n5 is no probe): n5 fails with a long output that holds .env lines;
	// n3 exports a variable whose name is never a secret, so it keeps its command whole and its output.
	long_out := fmt.tprintf("HEAD_MARK\nOPENAI_API_KEY=%s\nAWS_SECRET_ACCESS_KEY=%s\n%s\nTAIL_MARK error: build failed", SECRETS[2], SECRETS[3], strings.repeat("filler line\n", 400, context.temp_allocator))
	for i in 1 ..= 9 {
		id := fmt.tprintf("ct_n%d", i)
		tc_pi_turn(&b, t0 + 10 + i64(i), fmt.tprintf(`{{"type":"toolCall","id":%q,"name":"bash","arguments":{{"command":"%scargo build --bin step%d"}}}}`, id, i == 3 ? "export RUST_LOG=debug; " : "", i),
			{id, i == 5 ? "err" : "", i == 5 ? long_out : fmt.tprintf("out-%d", i)})
	}
	pi_path := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T12-00-00_ct.jsonl", env.pi_agent)
	testing.expect(t, tk_write(pi_path, strings.to_string(b)))

	sub_path := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T12-00-00_ct/runid-x/run-0/session.jsonl", env.pi_agent)
	testing.expect(t, tk_write(sub_path, fmt.tprintf(
		`{{"type":"session","version":3,"id":"ct2","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"system","content":"","sections":{{"preamble":"<active_agent name=\"deckhand.reviewer\"/>\nYou review."}}}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":"ct_s1","name":"bash","arguments":{{"command":"git log"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"ct_s1","toolName":"bash","isError":false,"content":"ok"}}}}`+"\n",
		tc_iso_at(t0 + 30), env.proj, tc_iso_at(t0 + 30), tc_iso_at(t0 + 31), (t0 + 31) * 1000, tc_iso_at(t0 + 32))))

	cl_path := fmt.tprintf("%s/projects/alpha/ct-claude.jsonl", env.claude_a)
	cl_line :: proc(typ, cwd, ts, body: string) -> string {
		return fmt.tprintf(`{{"type":%q,"cwd":%q,"timestamp":%q,"message":%s}}`+"\n", typ, cwd, ts, body)
	}
	testing.expect(t, tk_write(cl_path, strings.concatenate({
		cl_line("assistant", env.proj, tc_iso_at(t0 + 40), `{"id":"msg_ct_1","role":"assistant","content":[{"type":"tool_use","id":"toolu_ct_p1","name":"Bash","input":{"command":"git status"}}]}`),
		cl_line("assistant", env.proj, tc_iso_at(t0 + 40, 30), `{"id":"msg_ct_1","role":"assistant","content":[{"type":"tool_use","id":"toolu_ct_p2","name":"Read","input":{"file_path":"/tmp/x"}}]}`),
		cl_line("user", env.proj, tc_iso_at(t0 + 41), `{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_ct_p1","is_error":false,"content":"ok"},{"type":"tool_result","tool_use_id":"toolu_ct_p2","is_error":false,"content":"ok"}]}`),
		cl_line("assistant", env.proj, tc_iso_at(t0 + 42), `{"id":"msg_ct_2","role":"assistant","content":[{"type":"tool_use","id":"toolu_ct_q","name":"Bash","input":{"command":"git diff"}}]}`),
		cl_line("user", env.proj, tc_iso_at(t0 + 43), `{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_ct_q","is_error":false,"content":"ok"}]}`),
	}, context.temp_allocator)))

	testing.expect(t, run_command(Memory_Rebuild{full = true}, Caller{kind = .UI}).ok)
	db, _ := memory_query_db_get(memory_db_path(), create_if_missing = false)
	if db == nil do return
	args :: proc(db: ^sq.DB, id: string) -> string {
		return tc_q_text(db, fmt.tprintf("SELECT ct.args FROM call_text ct JOIN tool_calls tc ON tc.id = ct.call_id WHERE tc.call_id_hash = %d", tool_calls_hash64(id)))
	}
	result :: proc(db: ^sq.DB, id: string) -> string {
		return tc_q_text(db, fmt.tprintf("SELECT COALESCE(ct.result, '<null>') FROM call_text ct JOIN tool_calls tc ON tc.id = ct.call_id WHERE tc.call_id_hash = %d", tool_calls_hash64(id)))
	}
	batch :: proc(db: ^sq.DB, id: string) -> i64 {
		return tc_q_int(db, fmt.tprintf("SELECT batch_id FROM tool_calls WHERE call_id_hash = %d", tool_calls_hash64(id)))
	}

	a1 := args(db, "ct_a1")
	testing.expectf(t, strings.has_prefix(a1, "curl -H 'Authorization: [REDACTED]' -H 'x-api-key: [REDACTED]'") && strings.contains(a1, "https://api.example.com"), "curl args: %s", a1)
	testing.expect_value(t, args(db, "ct_a2"), "ls ~/notes")
	testing.expect_value(t, args(db, "ct_b"), TOOL_SECRET_REDACTED_OP)
	testing.expect_value(t, args(db, "ct_c"), fmt.tprintf("%s/a.txt", env.proj))
	testing.expect_value(t, args(db, "toolu_ct_p2"), "file_path=/tmp/x")
	testing.expect_value(t, args(db, "ct_g"), "agent=deckhand.worker, task=deploy with OPENAI_API_KEY=[REDACTED] then [REDACTED PRIVATE KEY] report")

	// Results: n5 and its neighbours n2..n8; not n1, n9 or the earlier calls.
	for i in 1 ..= 9 {
		r := result(db, fmt.tprintf("ct_n%d", i))
		switch {
		case i == 5:
			testing.expectf(t, strings.has_prefix(r, "HEAD_MARK\nOPENAI_API_KEY=[REDACTED]") && strings.contains(r, "\n…\n") && strings.has_suffix(r, "TAIL_MARK error: build failed") && len(r) <= 2 * CALL_TEXT_RESULT_HALF_BYTES + 8, "n5 result: %q", r)
		case i >= 2 && i <= 8:
			testing.expect_value(t, r, fmt.tprintf("out-%d", i))
		case:
			testing.expectf(t, r == "<null>", "n%d keeps no result: %q", i, r)
		}
	}
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT is_error FROM tool_calls WHERE call_id_hash = %d", tool_calls_hash64("ct_n5"))), i64(1))
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT is_benign_err FROM tool_calls WHERE call_id_hash = %d", tool_calls_hash64("ct_p"))), i64(1))
	testing.expect_value(t, result(db, "ct_p"), "<null>")
	testing.expect_value(t, result(db, "ct_a1"), "<null>")
	testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM call_text WHERE result IS NOT NULL"), i64(7))
	testing.expect_value(t, args(db, "ct_n3"), "export RUST_LOG=debug; cargo build --bin step3")

	for s in SECRETS {
		testing.expectf(t, tc_q_int(db, "SELECT COUNT(*) FROM call_text WHERE instr(args, ?1) > 0 OR instr(COALESCE(result, ''), ?1) > 0", s) == 0, "call_text leaked %q", s)
	}
	testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM call_text WHERE instr(args, ?1) > 0", home), i64(0))

	// Batches: siblings share one, nonzero; separate messages do not.
	testing.expect(t, batch(db, "ct_a1") > 0 && batch(db, "ct_a1") == batch(db, "ct_a2"))
	testing.expect(t, batch(db, "ct_b") != batch(db, "ct_a1") && batch(db, "ct_n1") != batch(db, "ct_n2"))
	testing.expect(t, batch(db, "toolu_ct_p1") > 0 && batch(db, "toolu_ct_p1") == batch(db, "toolu_ct_p2"))
	testing.expect(t, batch(db, "toolu_ct_q") != batch(db, "toolu_ct_p1"))

	testing.expect_value(t, tc_q_text(db, "SELECT role FROM sources WHERE path = ?1", fs_real(pi_path)), "main")
	testing.expect_value(t, tc_q_text(db, "SELECT role FROM sources WHERE path = ?1", fs_real(cl_path)), "main")
	testing.expect_value(t, tc_q_text(db, "SELECT role FROM sources WHERE path = ?1", fs_real(sub_path)), "subagent")
	testing.expect_value(t, tc_q_text(db, "SELECT agent_role FROM session_stats WHERE source_path = ?1", fs_real(sub_path)), "deckhand.reviewer")
}

// A v12 index goes to v13 in place: role from is_subagent, a call_text an older core left behind
// dropped, agent_role from transcript heads with no re-read. The sync then re-reads only transcripts
// modified in the last TOOL_CALLS_V4_REREAD_DAYS and restamps the rest. The daily prune expires
// results after CALL_TEXT_RESULT_DAYS and drops call_text with its expired calls.
@(test)
tool_calls_v12_to_v13_roles_reread_and_expiry :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "v13")
	now_s := time.time_to_unix(time.now())
	write :: proc(path, id, cwd: string, at: i64, err: bool, preamble := "") -> string {
		b := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&b, `{{"type":"session","version":3,"id":%q,"timestamp":%q,"cwd":%q}}`+"\n", id, tc_iso_at(at), cwd)
		if preamble != "" do fmt.sbprintf(&b, `{{"type":"message","timestamp":%q,"message":{{"role":"system","content":"","sections":{{"preamble":%q}}}}}}`+"\n", tc_iso_at(at), preamble)
		tc_pi_turn(&b, at + 1, fmt.tprintf(`{{"type":"toolCall","id":"%s_1","name":"bash","arguments":{{"command":"cargo test"}}}}`, id), {fmt.tprintf("%s_1", id), err ? "err" : "", "test failed"})
		if !tk_write(path, strings.to_string(b)) do return ""
		tc_set_mtime(path, at + 2)
		return fs_real(path)
	}
	dir := fmt.tprintf("%s/sessions/--repo-alpha--", env.pi_agent)
	recent := write(fmt.tprintf("%s/2026-12-10T10-00-00_recent.jsonl", dir), "recent", env.proj, now_s - 3600, true)
	old := write(fmt.tprintf("%s/2026-11-01T10-00-00_old.jsonl", dir), "old", env.proj, now_s - 40 * 86400, false)
	old_sub := write(fmt.tprintf("%s/2026-11-01T10-00-00_old/runid-o/run-0/session.jsonl", dir), "oldsub", env.proj, now_s - 40 * 86400, false, `<active_agent name="deckhand.worker"/>`)
	testing.expect(t, recent != "" && old != "" && old_sub != "")
	testing.expect(t, run_command(Memory_Rebuild{full = true}, Caller{kind = .UI}).ok)

	db_path := memory_db_path()
	{ // what a v12 core left: no batch_id, role or call_text, sources stamped 3, no agent_role; then
		// an older core's rebuild left a call_text behind
		raw, _ := sq.open_readwrite(db_path)
		testing.expect_value(t, sq.exec(raw, `DROP TABLE call_text;
			ALTER TABLE tool_calls DROP COLUMN batch_id;
			ALTER TABLE sources DROP COLUMN role;
			UPDATE sources SET tool_calls_ver = 3;
			UPDATE session_stats SET agent_role = '';
			DELETE FROM meta WHERE key = 'agent_roles_filled';
			INSERT OR REPLACE INTO meta(key, value) VALUES ('schema_version', '12');
			CREATE TABLE call_text (call_id INTEGER PRIMARY KEY, ts_ms INTEGER, args TEXT, result TEXT);
			INSERT INTO call_text(call_id, args) SELECT id, 'STALE' FROM tool_calls;`), "")
		sq.close(raw)
	}
	rw, oerr := memory_open_db(db_path)
	testing.expect_value(t, oerr, "")
	if rw == nil do return
	testing.expect_value(t, memory_read_schema_version(rw), MEMORY_SCHEMA_VERSION)
	testing.expect_value(t, tc_q_int(rw, "SELECT COUNT(*) FROM call_text"), i64(0))
	testing.expect_value(t, tc_q_int(rw, "SELECT COUNT(*) FROM tool_calls"), i64(3))
	testing.expect_value(t, tc_q_text(rw, "SELECT group_concat(role, ',') FROM (SELECT role FROM sources WHERE kind = 'transcript' ORDER BY role)"), "main,main,subagent")
	testing.expect_value(t, tc_q_int(rw, "SELECT COUNT(*) FROM meta WHERE key = 'needs_vacuum'"), i64(0))
	sq.close(rw)

	testing.expect(t, run_command(Memory_Rebuild{full = false}, Caller{kind = .UI}).ok)
	ro, _ := memory_query_db_get(db_path, create_if_missing = false)
	if ro == nil do return
	ct_of :: proc(db: ^sq.DB, path: string) -> i64 {
		return tc_q_int(db, "SELECT COUNT(*) FROM call_text ct JOIN tool_calls tc ON tc.id = ct.call_id JOIN sources s ON s.source_id = tc.source_id WHERE s.path = ?1", path)
	}
	testing.expect_value(t, ct_of(ro, recent), i64(1)) // re-read
	testing.expect_value(t, ct_of(ro, old), i64(0)) // restamped
	testing.expect_value(t, ct_of(ro, old_sub), i64(0))
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM sources WHERE kind = 'transcript' AND tool_calls_ver = ?1", fmt.tprint(TOOL_CALLS_SCHEMA_VER)), i64(3))
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM tool_calls"), i64(3))
	testing.expect_value(t, tc_q_text(ro, "SELECT agent_role FROM session_stats WHERE source_path = ?1", old_sub), "deckhand.worker")
	testing.expect_value(t, tc_q_text(ro, "SELECT value FROM meta WHERE key = 'agent_roles_filled'"), "1")

	// The prune: the result expires, the argument text stays; an expired call takes its text along.
	prune, _ := sq.open_readwrite(db_path)
	defer sq.close(prune)
	testing.expect_value(t, tc_q_int(prune, "SELECT COUNT(*) FROM call_text WHERE result IS NOT NULL"), i64(1))
	testing.expect_value(t, sq.exec(prune, fmt.tprintf(`UPDATE call_text SET ts_ms = %d;
		INSERT INTO call_text(call_id, ts_ms, args) SELECT id, ts_ms, 'old args' FROM tool_calls WHERE id NOT IN (SELECT call_id FROM call_text);
		UPDATE tool_calls SET ts_ms = %d WHERE source_id = (SELECT source_id FROM sources WHERE path = '%s');
		DELETE FROM meta WHERE key = 'tool_calls_last_prune_s';`, (now_s - (CALL_TEXT_RESULT_DAYS + 1) * 86400) * 1000, (now_s - i64(TOOL_CALLS_RETENTION_DAYS + 1) * 86400) * 1000, old)), "")
	_, perr := memory_prune_expired_tool_calls(prune, now_s)
	testing.expect_value(t, perr, "")
	testing.expect_value(t, tc_q_int(prune, "SELECT COUNT(*) FROM call_text WHERE result IS NOT NULL"), i64(0))
	testing.expect_value(t, tc_q_int(prune, "SELECT COUNT(*) FROM call_text"), i64(2))
	testing.expect_value(t, tc_q_int(prune, "SELECT COUNT(*) FROM call_text WHERE call_id NOT IN (SELECT id FROM tool_calls)"), i64(0))
	// The argument text expires after CALL_TEXT_ARGS_DAYS, before its call does.
	testing.expect_value(t, sq.exec(prune, fmt.tprintf(`UPDATE call_text SET ts_ms = %d WHERE call_id = (SELECT MIN(call_id) FROM call_text);
		DELETE FROM meta WHERE key = 'tool_calls_last_prune_s';`, (now_s - (CALL_TEXT_ARGS_DAYS + 1) * 86400) * 1000)), "")
	_, perr = memory_prune_expired_tool_calls(prune, now_s)
	testing.expect_value(t, perr, "")
	testing.expect_value(t, tc_q_int(prune, "SELECT COUNT(*) FROM call_text"), i64(1))
	testing.expect_value(t, tc_q_int(prune, "SELECT COUNT(*) FROM tool_calls"), i64(2))
	for q in ([?][2]string{
		{"EXPLAIN QUERY PLAN UPDATE call_text SET result = NULL WHERE result IS NOT NULL AND ts_ms < 1", "idx_call_text_result_ts"},
		{"EXPLAIN QUERY PLAN DELETE FROM call_text WHERE ts_ms < 1", "idx_call_text_ts"},
	}) {
		st, _ := sq.prepare_any(prune, q[0])
		if st == nil do continue
		plan := sq.step(st) == sq.ROW ? sq.column_text(st, 3) : ""
		testing.expectf(t, strings.contains(plan, q[1]), "the expiry walks %s: %s", q[1], plan)
		sq.finalize(st)
	}
}

// The head read behind memory_fill_agent_roles: the tag as pi writes it (escaped in JSON), in the
// system or developer message only (not one a brief quotes), past an unnamed one, none, one past the
// first 16 KB, and a FIFO in a transcript's place (no hang).
@(test)
tool_calls_head_agent_role_shapes :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := tc_test_dir("headrole")
	defer os.remove_all(dir)
	cases := []struct {
		body, want: string,
	}{
		{`{"type":"message","message":{"role":"system","content":"","sections":{"preamble":"<active_agent name=\"deckhand.reviewer\"/>\nx"}}}`, "deckhand.reviewer"},
		{`{"type":"message","message":{"role":"user","content":"<active_agent name='blender-artist'>"}}`, ""},
		{`{"type":"message","message":{"role":"developer","content":"<active_agent name='blender-artist'>"}}`, "blender-artist"},
		{`{"type":"message","message":{"role":"user","content":"quote <active_agent name=\"deckhand.worker\"/>"}}` + "\n" + `{"type":"message","message":{"role":"system","content":"","sections":{"preamble":"<active_agent name=\"kit.reviewer\"/>"}}}`, "kit.reviewer"},
		{`{"type":"message","message":{"role":"system","content":"","sections":{"preamble":"about <active_agent> tags: <active_agent name=\"deckhand.researcher\"/>"}}}`, "deckhand.researcher"},
		{`{"type":"session","id":"s"}`, ""},
		{strings.concatenate({strings.repeat("x", 17 * 1024, context.temp_allocator), `<active_agent name=\"deckhand.worker\"/>`}, context.temp_allocator), ""},
	}
	for c, i in cases {
		p := fmt.tprintf("%s/%d.jsonl", dir, i)
		tk_write(p, c.body)
		got := memory_transcript_head_agent_role(p)
		testing.expectf(t, got == c.want, "case %d: want %q, got %q", i, c.want, got)
	}
	fifo := fmt.tprintf("%s/fifo.jsonl", dir)
	testing.expect(t, posix.mkfifo(strings.clone_to_cstring(fifo, context.temp_allocator), {.IRUSR, .IWUSR}) == .OK)
	testing.expect_value(t, memory_transcript_head_agent_role(fifo), "")
}

// call_text's own redaction pass (memory_redact feeds arg_hash and stays as it is): the shapes the
// review found stored in clear (key names with any suffix and value length, flag values, headers,
// URL userinfo and query keys, webhooks, base64), the commands the memory index treats as printing
// or setting secrets (no argument text and no result, checked on the whole command), secret paths
// beyond memory_tool_path_is_secret, and a private key whose BEGIN line falls before the kept tail of
// a neighbour's 8 KB output. None is stored in any args or result; ordinary text stays.
@(test)
tool_calls_call_text_secret_shapes :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "ctsecret")
	now_s := time.time_to_unix(time.now())
	t0 := now_s - 900
	CMDS := [?][2]string{ // {command, its output}; every call fails, so each keeps a result unless denied
		{"export SECRET_KEY=s01hunterhunter", ""},
		{"FOO_KEY=s02short ./run.sh", ""},
		{"SECRET_KEY_BASE=s03base bin/rails s", ""},
		{"export DATABASE_PASSWORD=s04hunt", ""},
		{"DATABASE_PASSWORD=s05hunt psql -h db", ""},
		{"TOKEN=s06abc ./run.sh", ""},
		{"GITHUB_TOKEN=ghs_s07 gh pr list", ""},
		{`psql "host=db password=s08hunt dbname=app"`, ""},
		{"curl -d password=s09hunt https://api.example.test/login", ""},
		{"docker login -u me -p s10hunt registry.example.test", ""},
		{"docker login -u me -ps11hunt registry.example.test", ""},
		{"sshpass -p s12hunt ssh host uptime", ""},
		{"mysql -uroot -ps13hunt app", ""},
		{"kubectl create secret generic db --from-literal=pw=s14hunt", ""},
		{"kubectl create configmap c --from-literal=api=s15hunt", ""},
		{"openssl enc -aes-256-cbc -k s16hunt -in a -out b", ""},
		{"ssh-keygen -t ed25519 -N s17hunt -f k", ""},
		{"aws configure set aws_secret_access_key s18wJalrXUtnFEMIK7MDENGbPx", ""},
		{`curl -H "Cookie: session=s19cookie; theme=s19b" https://api.example.test`, ""},
		{`curl -H "Authorization: ApiKey s20apikey" https://api.example.test`, ""},
		{`curl -H "X-Api-Key: s21key" -H "X-Auth-Token: s22tok" https://api.example.test`, ""},
		{`curl "https://api.example.test/v1?api_key=s23ab&q=1"`, ""},
		{`curl "https://bucket.example.test/f?X-Amz-Signature=s24sig&sig=s25sig&token=s26t"`, ""},
		{"curl -X POST https://hooks.slack.com/services/T0001/B0002/s27slackpath -d '{}'", ""},
		{`echo "ghp_s28abc" | gh auth login --with-token`, ""},
		{"echo dGhpcyBpcyBhIHMyOSBzZWNyZXQgcGFzc3dvcmQh | base64 -d", ""},
		{"git clone https://me:s30pass@github.com/o/r.git", ""},
		{"git clone https://s31tokenonly@github.com/o/r.git", ""},
		{"curl -u admin:s32pass https://api.example.test", ""},
		{"redis-cli -a s33pass ping", ""},
		{"vercel deploy --token s34tok", ""},
		{"python3 tool.py --client-secret s35sec --api-key=s36key", ""},
		{`curl -d '{"password":"s37pw","user":"me"}' https://api.example.test`, ""},
		{"zip -P s38zip out.zip f.txt", ""},
		{"echo Zq8Lr2Xv9Tn4Wb7Kc1Mj5Hd3Fg6Ps0Ya > key.txt", ""},
		{"gh secret set API_TOKEN --body s40body", ""},
		// Commands that print secrets: no argument text, no result.
		{"aws configure get aws_secret_access_key", "r01AWSBARESECRET"},
		{"gcloud auth print-access-token", "ya29.r02tokenvalue"},
		{"az account get-access-token", `{"accessToken": "r03token"}`},
		{"vault read secret/app", "value r04vault"},
		{"pass show email/me", "r05passstore"},
		{"kubectl config view --raw", "client-key-data: r06kcfg"},
		{"docker inspect web", `"Env": ["DB_URL=r07dburl"]`},
		{"heroku config -a app", "DATABASE_URL: r08heroku"},
		{"terraform output -json", `{"db": {"value": "r09tf"}}`},
		// Secret paths.
		{"cat ~/.config/gcloud/application_default_credentials.json", "p01gcloud"},
		{"cat ~/.azure/accessTokens.json", "p02azure"},
		{"cat ~/.vault-token", "p03vault"},
		{"cat ~/.terraform.d/credentials.tfrc.json", "p04tfrc"},
		{"cat ~/.cargo/credentials.toml", "p05cargo"},
		{"cat ~/.config/rclone/rclone.conf", "p06rclone"},
		{"cat ~/.my.cnf", "p07mycnf"},
		{"cat infra/prod.tfstate", "p08tfstate"},
		{"cat infra/prod.tfvars", "p09tfvars"},
		{"cat config/secrets.yaml", "p10secrets"},
		{"cat keys/service-account-prod.json", "p11sa"},
		// Secrets in an ordinary command's output.
		{"./run-tests.sh", "OPENAI_API_KEY=o01short\npassword: o02yaml\n{\"api_key\": \"o03json\"}\nSet-Cookie: sid=o04cookie; Path=/\nhook https://hooks.slack.com/services/T1/B2/o05slack\nbare Zq8Lr2Xv9Tn4Wb7Kc1Mj5Hd3Fg6Ps0Yo06\nFAILED"},
		// Ordinary text stays.
		{"git checkout 3f2a9c1d8e7b6a5f4c3d2e1f0a9b8c7d6e5f4a3b", ""},
		{"ls ~/.pi/agent/sessions/941f68eb-2736-8361-89cc-2e1f28d8f963", ""},
		{"cargo test --test TestCallTextBatchesAndRoles2 -- tool_calls_call_text", ""},
		{"ls src/core/ ../ docs/", ""},
		{"python3 - <<'EOF'\n#!/usr/bin/env python3\nfor x in []:\n    pass\nEOF", ""},
	}
	SECRETS :: [?]string{
		"s01hunterhunter", "s02short", "s03base", "s04hunt", "s05hunt", "s06abc", "s07", "s08hunt", "s09hunt", "s10hunt",
		"s11hunt", "s12hunt", "s13hunt", "s14hunt", "s15hunt", "s16hunt", "s17hunt", "wJalrXUtnFEMIK7MDENGbPx", "s19cookie", "s19b",
		"s20apikey", "s21key", "s22tok", "s23ab", "s24sig", "s25sig", "s26t", "s27slackpath", "s28abc", "dGhpcyBpcyBhIHMyOSBzZWNyZXQgcGFzc3dvcmQh",
		"s30pass", "s31tokenonly", "s32pass", "s33pass", "s34tok", "s35sec", "s36key", "s37pw", "s38zip", "Zq8Lr2Xv9Tn4Wb7Kc1Mj5Hd3Fg6Ps0Ya", "s40body",
		"r01AWSBARESECRET", "r02tokenvalue", "r03token", "r04vault", "r05passstore", "r06kcfg", "r07dburl", "r08heroku", "r09tf",
		"p01gcloud", "p02azure", "p03vault", "p04tfrc", "p05cargo", "p06rclone", "p07mycnf", "p08tfstate", "p09tfvars", "p10secrets", "p11sa",
		"o01short", "o02yaml", "o03json", "o04cookie", "o05slack", "Zq8Lr2Xv9Tn4Wb7Kc1Mj5Hd3Fg6Ps0Yo06", "printenv",
	}
	DENIED :: [?]int{13, 24, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55}

	// A neighbour's 8 KB output whose private key starts before the kept tail: its body and END line
	// are in the window, its BEGIN line is not. Then an error.
	key_lines := make([dynamic]string, context.temp_allocator)
	B64 := "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
	seed: u32 = 12345
	for _ in 0 ..< 48 {
		line: [64]u8
		for &c in line {
			seed = seed * 1103515245 + 12345
			c = B64[(seed >> 16) % 64]
		}
		append(&key_lines, strings.clone(string(line[:]), context.temp_allocator))
	}
	pem := fmt.tprintf("%s\n-----BEGIN RSA PRIVATE KEY-----\n%s\n-----END RSA PRIVATE KEY-----\ndone", strings.repeat("notes line\n", 430, context.temp_allocator), strings.join(key_lines[:], "\n", context.temp_allocator))
	testing.expect(t, len(pem) > 7500 && len(pem) < 8500)

	b := strings.builder_make()
	fmt.sbprintf(&b, `{{"type":"session","version":3,"id":"cts","timestamp":%q,"cwd":%q}}`+"\n", tc_iso_at(t0), env.proj)
	tc_pi_turn(&b, t0, `{"type":"toolCall","id":"cts_pem","name":"bash","arguments":{"command":"cat deploy_notes.txt"}}`, {"cts_pem", "", pem})
	tc_pi_turn(&b, t0 + 1, `{"type":"toolCall","id":"cts_err","name":"bash","arguments":{"command":"make deploy"}}`, {"cts_err", "err", "make: *** [deploy] Error 1"})
	// A secret-printing command after the first KB of a long one.
	long_cmd := fmt.tprintf("echo %s; printenv", strings.repeat("x", 1100, context.temp_allocator))
	tc_pi_turn(&b, t0 + 2, fmt.tprintf(`{{"type":"toolCall","id":"cts_long","name":"bash","arguments":{{"command":%q}}}}`, long_cmd), {"cts_long", "err", "HOME=/x printenv-output"})
	for c, i in CMDS {
		id := fmt.tprintf("cts_%d", i)
		tc_pi_turn(&b, t0 + 10 + i64(i), fmt.tprintf(`{{"type":"toolCall","id":%q,"name":"bash","arguments":{{"command":%q}}}}`, id, c[0]), {id, "err", c[1] != "" ? c[1] : "failed"})
	}
	tc_pi_turn(&b, t0 + 100, `{"type":"toolCall","id":"cts_read","name":"read","arguments":{"path":"infra/prod.tfvars"}}`, {"cts_read", "err", "p12readtool"})
	pi_path := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T12-00-00_cts.jsonl", env.pi_agent)
	testing.expect(t, tk_write(pi_path, strings.to_string(b)))
	testing.expect(t, run_command(Memory_Rebuild{full = true}, Caller{kind = .UI}).ok)
	db, _ := memory_query_db_get(memory_db_path(), create_if_missing = false)
	if db == nil do return
	args :: proc(db: ^sq.DB, id: string) -> string {
		return tc_q_text(db, fmt.tprintf("SELECT ct.args FROM call_text ct JOIN tool_calls tc ON tc.id = ct.call_id WHERE tc.call_id_hash = %d", tool_calls_hash64(id)))
	}
	result :: proc(db: ^sq.DB, id: string) -> string {
		return tc_q_text(db, fmt.tprintf("SELECT COALESCE(ct.result, '<null>') FROM call_text ct JOIN tool_calls tc ON tc.id = ct.call_id WHERE tc.call_id_hash = %d", tool_calls_hash64(id)))
	}

	testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM call_text"), i64(len(CMDS) + 4))
	for s in SECRETS {
		testing.expectf(t, tc_q_int(db, "SELECT COUNT(*) FROM call_text WHERE instr(args, ?1) > 0 OR instr(COALESCE(result, ''), ?1) > 0", s) == 0, "call_text leaked %q", s)
	}
	for i in DENIED {
		id := fmt.tprintf("cts_%d", i)
		testing.expectf(t, args(db, id) == TOOL_SECRET_REDACTED_OP && result(db, id) == "<null>", "%q: args %q, result %q", CMDS[i][0], args(db, id), result(db, id))
	}
	testing.expect_value(t, args(db, "cts_long"), TOOL_SECRET_REDACTED_OP)
	testing.expect_value(t, args(db, "cts_read"), TOOL_SECRET_REDACTED_OP)
	testing.expect_value(t, result(db, "cts_read"), "<null>")
	out := result(db, fmt.tprintf("cts_%d", len(CMDS) - 6))
	testing.expectf(t, strings.contains(out, "OPENAI_API_KEY=[REDACTED]") && strings.contains(out, "password: [REDACTED]") && strings.contains(out, "FAILED"), "output kept, redacted: %q", out)
	for i in len(CMDS) - 5 ..< len(CMDS) {
		testing.expect_value(t, args(db, fmt.tprintf("cts_%d", i)), CMDS[i][0])
	}
	testing.expect_value(t, args(db, "cts_7"), `psql "host=db password=[REDACTED] dbname=app"`)
	testing.expect_value(t, args(db, "cts_0"), "export SECRET_KEY=[REDACTED]")
	testing.expect_value(t, args(db, "cts_3"), "export DATABASE_PASSWORD=[REDACTED]")
	testing.expect_value(t, args(db, "cts_20"), `curl -H "X-Api-Key: [REDACTED]" -H "X-Auth-Token: [REDACTED]" https://api.example.test`)

	pem_res := result(db, "cts_pem")
	testing.expectf(t, strings.has_prefix(pem_res, "notes line") && strings.has_suffix(pem_res, "done"), "the neighbour keeps its head and tail: %q", pem_res)
	for l in key_lines {
		testing.expectf(t, !strings.contains(pem_res, l[20:40]), "key body leaked: %q", l[20:40])
	}
}

// Only the sync worker migrates. A core-thread read of an index that is behind answers "updating"
// (checked by result, not time: the version and a stale call_text are untouched), also while a writer
// holds the lock, and from memory_ensure_schema itself when told not to migrate. Once a worker runs, it migrates and the search works.
@(test)
tool_calls_core_thread_never_migrates :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "coremig")
	now_s := time.time_to_unix(time.now())
	b := strings.builder_make()
	fmt.sbprintf(&b, `{{"type":"session","version":3,"id":"cm","timestamp":%q,"cwd":%q}}`+"\n", tc_iso_at(now_s - 60), env.proj)
	fmt.sbprintf(&b, `{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"please run the cargo build"}}}}`+"\n", tc_iso_at(now_s - 60, 500))
	tc_pi_turn(&b, now_s - 59, `{"type":"toolCall","id":"cm_1","name":"bash","arguments":{"command":"cargo build"}}`, {"cm_1", "err", "error: build failed"})
	testing.expect(t, tk_write(fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T12-00-00_cm.jsonl", env.pi_agent), strings.to_string(b)))
	testing.expect(t, run_command(Memory_Rebuild{full = true}, Caller{kind = .UI}).ok)
	memory_sync_wait()
	memory_sync_shutdown() // no worker from here on: a kick starts none
	db_path := memory_db_path()
	raw, oerr := sq.open_readwrite(db_path)
	if !testing.expect_value(t, oerr, "") do return
	defer sq.close(raw)
	testing.expect_value(t, sq.exec(raw, `DROP TABLE call_text;
		CREATE TABLE call_text (call_id INTEGER PRIMARY KEY, ts_ms INTEGER, args TEXT, result TEXT);
		INSERT INTO call_text(call_id, args) SELECT id, 'STALE' FROM tool_calls;
		INSERT OR REPLACE INTO meta(key, value) VALUES ('schema_version', '12');`), "")
	untouched :: proc(t: ^testing.T, raw: ^sq.DB, what: string) {
		testing.expectf(t, memory_read_schema_version(raw) == "12" && tc_q_int(raw, "SELECT COUNT(*) FROM call_text WHERE args = 'STALE'") > 0, "%s: the index was migrated", what)
	}

	search :: proc(t: ^testing.T, what: string) {
		r := run_command(Memory_Search{query = "cargo"}, Caller{kind = .UI})
		testing.expectf(t, !r.ok && r.error == MEMORY_INDEX_UPDATING, "%s: search answers updating: ok=%v error=%q", what, r.ok, r.error)
		o := run_command(Memory_Open{id = "x"}, Caller{kind = .UI})
		testing.expectf(t, !o.ok && o.error == MEMORY_INDEX_UPDATING, "%s: open answers updating: %q", what, o.error)
	}
	testing.expect_value(t, sq.begin_immediate(raw), "")
	testing.expect_value(t, sq.exec(raw, "INSERT OR REPLACE INTO meta(key, value) VALUES ('held', '1');"), "")
	search(t, "writer holds the lock")
	sq.rollback(raw)
	search(t, "no writer")
	untouched(t, raw, "core-thread reads")

	// memory_ensure_schema told not to migrate refuses inside its transaction too.
	{
		rw2, _ := sq.open_readwrite(db_path, busy_ms = 150)
		_, serr := memory_ensure_schema(rw2, no_migrate = true)
		testing.expect_value(t, serr, MEMORY_INDEX_UPDATING)
		sq.close(rw2)
	}
	untouched(t, raw, "memory_ensure_schema(no_migrate)")

	// Recovery: a worker again; the next read kicks it, it migrates, and the search works.
	memory_sync_reset()
	memory_sync_cooldown = 0
	search(t, "before the worker ran")
	memory_sync_wait()
	r := run_command(Memory_Search{query = "cargo"}, Caller{kind = .UI})
	testing.expectf(t, r.ok, "after the worker migrated, search works: %q", r.error)
	testing.expect_value(t, memory_read_schema_version(raw), MEMORY_SCHEMA_VERSION)
}

// memory_open's one-source refresh of a changed transcript answers "updating", not "not found",
// when the file behind its still-current read handle has gone back a version.
@(test)
tool_calls_core_thread_open_refresh_updating :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "coreopen")
	now_s := time.time_to_unix(time.now())
	b := strings.builder_make()
	fmt.sbprintf(&b, `{{"type":"session","version":3,"id":"co","timestamp":%q,"cwd":%q}}`+"\n", tc_iso_at(now_s - 60), env.proj)
	fmt.sbprintf(&b, `{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"please run the cargo build"}}}}`+"\n", tc_iso_at(now_s - 60, 500))
	tc_pi_turn(&b, now_s - 59, `{"type":"toolCall","id":"co_1","name":"bash","arguments":{"command":"cargo build"}}`, {"co_1", "", "ok"})
	path := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T12-00-00_co.jsonl", env.pi_agent)
	testing.expect(t, tk_write(path, strings.to_string(b)))
	testing.expect(t, run_command(Memory_Rebuild{full = true}, Caller{kind = .UI}).ok)
	memory_sync_wait()
	db_path := memory_db_path()
	ro, _ := memory_query_db_get(db_path, create_if_missing = false)
	if ro == nil do return
	chunk := strings.clone(tc_q_text(ro, "SELECT chunk_id FROM chunks WHERE role = 'user' LIMIT 1"))
	o := run_command(Memory_Open{id = chunk}, Caller{kind = .UI})
	if !testing.expectf(t, o.ok, "open before: %q", o.error) do return

	memory_sync_shutdown() // no worker from here on: a kick starts none
	ro, _ = memory_query_db_get(db_path, create_if_missing = false) // cached at v13 from here on
	if ro == nil do return
	raw, _ := sq.open_readwrite(db_path)
	defer sq.close(raw)
	testing.expect_value(t, sq.exec(raw, "INSERT OR REPLACE INTO meta(key, value) VALUES ('schema_version', '12');"), "")
	testing.expect(t, tk_write(path, strings.concatenate({strings.to_string(b), `{"type":"session_info","name":"x"}` + "\n"}, context.temp_allocator)))
	o = run_command(Memory_Open{id = chunk}, Caller{kind = .UI})
	testing.expectf(t, !o.ok && o.error == MEMORY_INDEX_UPDATING, "open of a changed transcript: %q", o.error)
	testing.expect_value(t, memory_read_schema_version(raw), "12")
}

// A worker that cannot bring the index up to date (here a call_text that is a view, so the v13
// migration's DROP TABLE fails) is reported: reads answer with its error instead of "updating" for
// ever, and recover once the worker can migrate.
@(test)
tool_calls_core_thread_reports_failed_upgrade :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "coreerr")
	now_s := time.time_to_unix(time.now())
	b := strings.builder_make()
	fmt.sbprintf(&b, `{{"type":"session","version":3,"id":"ce","timestamp":%q,"cwd":%q}}`+"\n", tc_iso_at(now_s - 60), env.proj)
	fmt.sbprintf(&b, `{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"please run the cargo build"}}}}`+"\n", tc_iso_at(now_s - 60, 500))
	testing.expect(t, tk_write(fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T12-00-00_ce.jsonl", env.pi_agent), strings.to_string(b)))
	testing.expect(t, run_command(Memory_Rebuild{full = true}, Caller{kind = .UI}).ok)
	memory_sync_wait()
	memory_query_db_close()
	db_path := memory_db_path()
	raw, oerr := sq.open_readwrite(db_path)
	if !testing.expect_value(t, oerr, "") do return
	defer sq.close(raw)
	testing.expect_value(t, sq.exec(raw, `DROP TABLE call_text;
		CREATE VIEW call_text AS SELECT 1 AS call_id;
		INSERT OR REPLACE INTO meta(key, value) VALUES ('schema_version', '12');`), "")

	r := run_command(Memory_Search{query = "cargo"}, Caller{kind = .UI})
	testing.expectf(t, !r.ok && r.error == MEMORY_INDEX_UPDATING, "first read: %q", r.error)
	memory_sync_wait()
	r = run_command(Memory_Search{query = "cargo"}, Caller{kind = .UI})
	testing.expectf(t, !r.ok && r.error != MEMORY_INDEX_UPDATING && strings.contains(r.error, "view"), "after the worker failed: %q", r.error)
	testing.expect_value(t, memory_read_schema_version(raw), "12")

	testing.expect_value(t, sq.exec(raw, "DROP VIEW call_text;"), "")
	_ = run_command(Memory_Search{query = "cargo"}, Caller{kind = .UI}) // kicks a retry
	memory_sync_wait()
	r = run_command(Memory_Search{query = "cargo"}, Caller{kind = .UI})
	testing.expectf(t, r.ok, "after the worker migrated: %q", r.error)
	testing.expect_value(t, memory_read_schema_version(raw), MEMORY_SCHEMA_VERSION)
}

// Shell variable assignments in call_text: a command that only sets variables keeps its text, each
// value redacted unless its name is never a secret (PATH, LC_*, RUST_LOG, ...), whatever form sets
// it (export, env and its flags, a leading NAME=value, after && or ;, quoted, several at once); a
// command that prints the environment (bare env or export, export -p, bare set, env with no
// command, an env-set command that prints) stays <secret_redacted> with no output. Every call fails,
// so each keeps its output unless denied.
@(test)
tool_calls_call_text_assignments :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "ctassign")
	t0 := time.time_to_unix(time.now()) - 900
	CASES := [?][2]string{ // {command, stored args}
		{"export PATH=/x:$PATH; ./build.sh test", "export PATH=/x:$PATH; ./build.sh test"},
		{"export FOO=a1v; ./build.sh test", "export FOO=[REDACTED]; ./build.sh test"},
		{"FOO=a2v RUST_LOG=debug LC_ALL=C cargo test", "FOO=[REDACTED] RUST_LOG=debug LC_ALL=C cargo test"},
		{"env -i HOME=/tmp FOO=a3v ./run.sh", "env -i HOME=/tmp FOO=[REDACTED] ./run.sh"},
		{"env -u OLD_VAR FOO=a4v make", "env -u OLD_VAR FOO=[REDACTED] make"},
		{`export GREETING="a5v big world"; echo ok`, "export GREETING=[REDACTED]; echo ok"},
		{"export A=a6v B=a7v; make", "export A=[REDACTED] B=[REDACTED]; make"},
		{"cd src && export LC_ALL=C MODE=a8v && cargo build", "cd src && export LC_ALL=C MODE=[REDACTED] && cargo build"},
		{"FOO=$(cat a9v.txt) make all", "FOO=[REDACTED] make all"},
		{"export PWD=/w CI=1; make", "export PWD=/w CI=1; make"},
		{"TZ=UTC PYTHONDONTWRITEBYTECODE=1 GIT_AUTHOR_EMAIL=a15v git log", "TZ=UTC PYTHONDONTWRITEBYTECODE=1 GIT_AUTHOR_EMAIL=[REDACTED] git log"},
		{"make check FOO=a10v", "make check FOO=a10v"}, // an argument, not an assignment
		{"python3 - <<'EOF'\nx=1\nEOF\nBAR=a11v ./go", "python3 - <<'EOF'\nx=1\nEOF\nBAR=[REDACTED] ./go"},
		{"env", TOOL_SECRET_REDACTED_OP},
		{"export -p", TOOL_SECRET_REDACTED_OP},
		{"export", TOOL_SECRET_REDACTED_OP},
		{"set", TOOL_SECRET_REDACTED_OP},
		{"env FOO=a12v", TOOL_SECRET_REDACTED_OP},
		{"export FOO=a13v; printenv", TOOL_SECRET_REDACTED_OP},
		{"env FOO=a14v printenv", TOOL_SECRET_REDACTED_OP},
		{"env -0", TOOL_SECRET_REDACTED_OP},
		// Forms the assignment pass does not read as the denylist does: kept whole <secret_redacted>.
		{"export 'FOO=a16v'; make", TOOL_SECRET_REDACTED_OP},
		{"env 'FOO=a17v' make", TOOL_SECRET_REDACTED_OP},
		{"sh -c 'export FOO=a18v; make'", TOOL_SECRET_REDACTED_OP},
		{"echo $(export FOO=a19v; make)", TOOL_SECRET_REDACTED_OP},
		{`export "FOO"=a20v; make`, TOOL_SECRET_REDACTED_OP},
		{`bash -lc "env FOO=a21v make"`, TOOL_SECRET_REDACTED_OP},
		{"env $'FOO=a22v' make", TOOL_SECRET_REDACTED_OP},
		// The stored text's 1 KB cut falls inside the quoted assignment: no prefix of it is kept.
		{strings.concatenate({"echo ", strings.repeat("x", 994, context.temp_allocator), "; export 'FOO=planted_marker_value'; make"}, context.temp_allocator), TOOL_SECRET_REDACTED_OP},
	}
	b := strings.builder_make()
	fmt.sbprintf(&b, `{{"type":"session","version":3,"id":"cta","timestamp":%q,"cwd":%q}}`+"\n", tc_iso_at(t0), env.proj)
	for c, i in CASES {
		id := fmt.tprintf("cta_%d", i)
		tc_pi_turn(&b, t0 + 10 + i64(i), fmt.tprintf(`{{"type":"toolCall","id":%q,"name":"bash","arguments":{{"command":%q}}}}`, id, c[0]), {id, "err", "make: *** Error 1"})
	}
	testing.expect(t, tk_write(fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T12-00-00_cta.jsonl", env.pi_agent), strings.to_string(b)))
	testing.expect(t, run_command(Memory_Rebuild{full = true}, Caller{kind = .UI}).ok)
	db, _ := memory_query_db_get(memory_db_path(), create_if_missing = false)
	if db == nil do return
	for c, i in CASES {
		h := tool_calls_hash64(fmt.tprintf("cta_%d", i))
		got := tc_q_text(db, fmt.tprintf("SELECT ct.args FROM call_text ct JOIN tool_calls tc ON tc.id = ct.call_id WHERE tc.call_id_hash = %d", h))
		res := tc_q_text(db, fmt.tprintf("SELECT COALESCE(ct.result, '<null>') FROM call_text ct JOIN tool_calls tc ON tc.id = ct.call_id WHERE tc.call_id_hash = %d", h))
		testing.expectf(t, got == c[1], "%q: stored %q, want %q", c[0], got, c[1])
		testing.expectf(t, (res == "<null>") == (c[1] == TOOL_SECRET_REDACTED_OP), "%q: result %q", c[0], res)
	}
	for v in ([?]string{"a1v", "a2v", "a3v", "a4v", "a5v", "a6v", "a7v", "a8v", "a9v", "a11v", "a12v", "a13v", "a14v", "a15v", "a16v", "a17v", "a18v", "a19v", "a20v", "a21v", "a22v", "planted_ma"}) {
		testing.expectf(t, tc_q_int(db, "SELECT COUNT(*) FROM call_text WHERE instr(args, ?1) > 0", v) == 0, "call_text kept the value %q", v)
	}
}

// The assignment-aware denylist and call_text's assignment pass return on hostile shell text: an
// unterminated quote or substitution, an empty value, env with only flags or a flag missing its
// argument, a lone =, chained envs, a heredoc with no end, and 10 KB of assignments.
@(test)
tool_calls_call_text_assignments_terminate :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup(t, "ctterm")
	t0 := time.time_to_unix(time.now()) - 900
	big := strings.repeat("A=1 ", 2560, context.temp_allocator)
	HOSTILE := [?]string{
		`export A="abc`, "A=", "A= B=", "=", "= =", "env -i", "env -i -u", "env -u", "env -C", "env --unset=",
		"env env env", "env A=1 env B=2 env", "env A=1 env -u", "export", "export =", "export A= -p", `FOO=$(`, "FOO=${",
		"A=`x", `\`, `A=\`, "<<", "cat <<'EOF'\nA=1", "a && && ;; || A=", big, strings.concatenate({"export ", big}, context.temp_allocator),
		strings.concatenate({"env ", big}, context.temp_allocator),
	}
	for h in HOSTILE {
		_ = memory_shell_cmd_is_secret_denied(h, assign_ok = true)
		_ = memory_shell_cmd_is_secret_denied(h)
	}
	b := strings.builder_make()
	fmt.sbprintf(&b, `{{"type":"session","version":3,"id":"ctt","timestamp":%q,"cwd":%q}}`+"\n", tc_iso_at(t0), env.proj)
	for h, i in HOSTILE {
		id := fmt.tprintf("ctt_%d", i)
		tc_pi_turn(&b, t0 + 10 + i64(i), fmt.tprintf(`{{"type":"toolCall","id":%q,"name":"bash","arguments":{{"command":%q}}}}`, id, h), {id, "err", "failed"})
	}
	testing.expect(t, tk_write(fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T12-00-00_ctt.jsonl", env.pi_agent), strings.to_string(b)))
	testing.expect(t, run_command(Memory_Rebuild{full = true}, Caller{kind = .UI}).ok)
	db, _ := memory_query_db_get(memory_db_path(), create_if_missing = false)
	if db == nil do return
	testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls"), i64(len(HOSTILE)))
	// Only the heredoc's body (code, not a command) keeps its A=1.
	testing.expect_value(t, tc_q_text(db, "SELECT group_concat(args, '|') FROM call_text WHERE instr(args, 'A=1') > 0"), "cat <<'EOF'\nA=1")
}
