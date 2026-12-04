package core

import "base:runtime"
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
tc_write_file :: proc(path, content: string) -> bool {
	os.make_directory_all(filepath.dir(path))
	return os.write_entire_file(path, transmute([]u8)content) == nil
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
	old_max_per_sess: int,
	old_max_rows:     int,
	old_data_env:     string,
	old_claude_env:   string,
	old_pi_env:       string,
	old_codex_env:    string,
	old_copilot_env:  string,
}

@(private = "file")
tc_env_setup :: proc(tag: string) -> Tc_Test_Env {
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
	e.old_max_per_sess = tool_calls_max_per_session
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
	tool_calls_max_per_session = e.old_max_per_sess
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
		{"sleep 10", "bash:sleep/poll", true, false},
		{"cd /tmp && until ./ctl.sh status; do sleep 5; done", "bash:sleep/poll", true, false},
		{"tail -n +1 -f /tmp/output.log", "bash:tail-f", true, false},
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
		{"read", "read", "ENOENT: no such file or directory, access '/tmp/one.png'", "ENOENT: no such file or directory, open '/var/tmp/two.jpg'", "read:enoent"},
		{"bash", "bash:ls", "ls: /tmp/a/b: No such file or directory", "cat: ./missing.txt: No such file or directory", "bash:enoent"},
		{"bash", "bash:python3", "Traceback (most recent call last):\n  File \"a.py\", line 1\nModuleNotFoundError: No module named 'alpha_pkg'", "ImportError: cannot import name 'beta_fn' from 'pkg'", "bash:python_import_error"},
		{"bash", "bash:pytest", "Command timed out after 40 seconds", "Timed out after 120s waiting for process", "bash:timeout"},
		{"bash", "bash:sed", "sed: 1: \"s/foo/bar/\": invalid command code ,", "sed: 2: \"s/a/b/\": invalid command code .", "bash:sed_invalid_command"},
		{"bash", "bash:git status", "Error: Working directory no longer exists: /tmp/wt-1", "Working directory no longer exists", "bash:cwd_missing"},
		{"edit", "edit", "Could not find the exact text in /tmp/a.odin", "Error: old_string not found in file", "edit:text_not_found"},
		{"bash", "bash:clang", "clang: error: linker command failed with exit code 1", "Undefined symbols for architecture arm64:\n  \"_foo\"", "bash:compiler_linker_error"},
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
		sa, _ := tool_calls_normalize_error(fc.tool, fc.op, fc.a, false)
		sb, _ := tool_calls_normalize_error(fc.tool, fc.op, fc.b, false)
		testing.expectf(t, sa == fc.want_sig, "a=%q -> got %q want %q", fc.a, sa, fc.want_sig)
		testing.expectf(t, sb == fc.want_sig, "b=%q -> got %q want %q", fc.b, sb, fc.want_sig)
	}

	// General fallback: merges same bug with different IDs/paths/UUIDs, keeps distinct bugs separate.
	s_mon1, _ := tool_calls_normalize_error("monitor", "monitor", "No running task sh1", false)
	s_mon2, _ := tool_calls_normalize_error("monitor", "monitor", "No running task sh42", false)
	testing.expect_value(t, s_mon1, s_mon2)
	testing.expect_value(t, s_mon1, "monitor:no running task <task>")

	s_wf1, _ := tool_calls_normalize_error("subagent", "subagent:resume", "Workflow '11111111-2222-3333-4444-555555555555' has no live foreground child", false)
	s_wf2, _ := tool_calls_normalize_error("subagent", "subagent:resume", "Workflow 'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee' has no live foreground child", false)
	s_res, _ := tool_calls_normalize_error("subagent", "subagent:resume", "action='resume' reuses the persisted child model and does not accept a model override", false)
	testing.expect_value(t, s_wf1, s_wf2)
	testing.expect(t, s_wf1 != s_res, "distinct subagent errors must NOT merge")

	s_nst1, _ := tool_calls_normalize_error("bash", "bash", "<tool_use_error>Error: No such tool available: bash</tool_use_error>", false)
	s_nst2, _ := tool_calls_normalize_error("foo", "foo", "<tool_use_error>Error: No such tool available: foo</tool_use_error>", false)
	testing.expect_value(t, s_nst1, "tool_use_error:no_such_tool:bash")
	testing.expect(t, s_nst1 != s_nst2, "distinct missing tools must NOT merge")

	// Bare exit codes stay distinct by op_class!
	s_b1, _ := tool_calls_normalize_error("bash", "bash:build.sh test", "Command exited with code 1", false)
	s_b2, _ := tool_calls_normalize_error("bash", "bash:cargo test", "Command exited with code 2", false)
	testing.expect_value(t, s_b1, "bash:build.sh test:exit_nonzero")
	testing.expect_value(t, s_b2, "bash:cargo test:exit_nonzero")
	testing.expect(t, s_b1 != s_b2, "bare exit codes from different commands must NOT merge")

	// Python runtime exceptions stay distinct by exception class!
	s_py1, _ := tool_calls_normalize_error("bash", "bash:python3", "Traceback (most recent call last):\n  File \"a.py\", line 10\nValueError: invalid literal", false)
	s_py2, _ := tool_calls_normalize_error("bash", "bash:python3", "Traceback (most recent call last):\n  File \"b.py\", line 2\nSyntaxError: invalid syntax", false)
	testing.expect(t, s_py1 != s_py2, "ValueError and SyntaxError must NOT merge")
}

// 3. Nested pi subagent coverage, durations, retries, benign search miss fix, compaction, and legacy isolation.
@(test)
tool_calls_pi_nested_subagents_and_legacy_isolation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup("pi-sub")
	defer tc_env_teardown(&env)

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
	testing.expect(t, tc_write_file(parent_path, parent_jsonl))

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
	}

	// Now add nested pi subagent run (3 consecutive identical failing calls -> retry_pos 1,2,3 +
	// 1 multi-tool turn with dur_reliable=0 + ended_in_error=1), plus an artifact-only log and an old (>60d) subagent run!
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
	testing.expect(t, tc_write_file(sub_path, sub_jsonl))

	// Artifact-only directory (must be skipped!) and 90-day-old subagent (must be skipped at discovery!)
	art_path := fmt.tprintf("%s/sessions/--repo-alpha--/%s/subagent-artifacts/run-1/session.jsonl", env.pi_agent, parent_stem)
	testing.expect(t, tc_write_file(art_path, sub_jsonl))
	old_sub_path := fmt.tprintf("%s/sessions/--repo-alpha--/%s/runid-old/run-1/session.jsonl", env.pi_agent, parent_stem)
	testing.expect(t, tc_write_file(old_sub_path, sub_jsonl))
	tc_set_mtime(old_sub_path, now_s - 90 * 86400)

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
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.rowid = tc.source_id WHERE s.path = ?1", real_sub), i64(5))
		testing.expect_value(t, tc_q_int(db, "SELECT MAX(retry_pos) FROM tool_calls tc JOIN sources s ON s.rowid = tc.source_id WHERE s.path = ?1", real_sub), i64(3))
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.rowid = tc.source_id WHERE s.path = ?1 AND tc.dur_reliable = 1", real_sub), i64(3))
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.rowid = tc.source_id WHERE s.path = ?1 AND tc.dur_reliable = 0", real_sub), i64(2))
		testing.expect_value(t, tc_q_int(db, "SELECT duration_ms FROM tool_calls tc JOIN sources s ON s.rowid = tc.source_id WHERE s.path = ?1 AND tc.retry_pos = 1", real_sub), i64(420))
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_sig_samples WHERE err_sig = 'bash:sed_invalid_command'"), i64(1))
	}

	// Legacy isolation: memory_search, memory_sessions, session_clusters, curator North Star are completely unchanged by subagent runs!
	r_search_sub := run_command(Memory_Search{query = "secret_sub_canary_7711"}, ui)
	testing.expect(t, r_search_sub.ok && strings.contains(r_search_sub.data, `"total":0`), "memory_search must not return subagent chunks")
	r_sess_after := run_command(Memory_Sessions{}, ui)
	r_clust_after := run_command(Session_Clusters{days = 30, min_support = 1}, ui)
	testing.expect_value(t, r_sess_after.data, r_sess_before.data)
	testing.expect_value(t, r_clust_after.data, r_clust_before.data)

	// Curator North Star & Policy Check also ignore subagents
	w7, _ := curator_query_north_star_sessions(now_s)
	testing.expect_value(t, w7.sessions, 1)
	testing.expect_value(t, w7.err_streak_sessions, 0)

	// Subagent transcript IS readable on demand via memory_read_session(session_id)!
	sub_sid := memory_session_id(fs_real(sub_path))
	r_read := run_command(Memory_Read_Session{session_id = sub_sid}, ui)
	testing.expectf(t, r_read.ok && strings.contains(r_read.data, "secret_sub_canary_7711"), "memory_read_session on subagent: ok=%v err=%s data=%s", r_read.ok, r_read.error, r_read.data)
}

// 4. Bridge shadow deduplication & all 4 required edge cases (Supervisor #8).
@(test)
tool_calls_claude_bridge_shadow_dedup_edges :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup("bridge-dedup")
	defer tc_env_teardown(&env)

	now_s := time.time_to_unix(time.now())
	t0 := now_s - 300
	ui := Caller{kind = .UI}

	make_claude_jsonl :: proc(cwd, prompt, tool_name, id1, id2: string, t0: i64) -> string {
		return fmt.tprintf(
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
	}
	make_pi_jsonl :: proc(cwd, prompt, id1, id2: string, t0: i64) -> string {
		return fmt.tprintf(
			`{{"type":"session","version":3,"id":"p1","timestamp":%q,"cwd":%q}}`+"\n"+
			`{{"type":"model_change","provider":"claude-bridge","modelId":"claude-sonnet-4-5"}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"user","timestamp":%d,"content":%q}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":%q,"name":"bash","arguments":{{"command":"git status"}}}}]}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":%q,"toolName":"bash","isError":false,"content":"clean"}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","timestamp":%d,"content":[{{"type":"toolCall","id":%q,"name":"bash","arguments":{{"command":"./build.sh test"}}}}]}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","timestamp":%d,"toolCallId":%q,"toolName":"bash","isError":true,"content":"Command exited with code 1"}}}}`+"\n",
			tc_iso_at(t0), cwd,
			tc_iso_at(t0), t0 * 1000, prompt,
			tc_iso_at(t0 + 1), (t0 + 1) * 1000, id1,
			tc_iso_at(t0 + 2), (t0 + 2) * 1000, id1,
			tc_iso_at(t0 + 3), (t0 + 3) * 1000, id2,
			tc_iso_at(t0 + 4), (t0 + 4) * 1000, id2,
		)
	}

	// Edge A: Real Claude Code session (no matching IDs) -> untouched
	cl_real := fmt.tprintf("%s/projects/alpha/real-claude.jsonl", env.claude_a)
	testing.expect(t, tc_write_file(cl_real, make_claude_jsonl(env.proj, "real_claude_tok_01", "Bash", "toolu_real_claude_0001", "toolu_real_claude_0002", t0)))

	// Edge B: Real Claude Code session using mcp__custom-tools__ prefix with NO matching pi IDs -> NOT dropped!
	cl_mcp_prefix := fmt.tprintf("%s/projects/alpha/mcp-prefix-real.jsonl", env.claude_a)
	testing.expect(t, tc_write_file(cl_mcp_prefix, make_claude_jsonl(env.proj, "mcp_prefix_real_tok_02", "mcp__custom-tools__bash", "toolu_mcp_unique_0001", "toolu_mcp_unique_0002", t0 + 10)))

	// Edge C: Shadow indexed BEFORE its pi session arrives (reverse-order self-healing test!)
	cl_rev_shadow := fmt.tprintf("%s/projects/alpha/reverse-shadow.jsonl", env.claude_a)
	testing.expect(t, tc_write_file(cl_rev_shadow, make_claude_jsonl(env.proj, "rev_shadow_tok_03", "mcp__custom-tools__bash", "toolu_rev_shared_0001", "toolu_rev_shared_0002", t0 + 20)))

	// Edge D: Shadow alongside its pi session (pi-first normal path)
	pi_fwd := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T10-01-00_fwd.jsonl", env.pi_agent)
	cl_fwd_shadow := fmt.tprintf("%s/projects/alpha/fwd-shadow.jsonl", env.claude_a)
	testing.expect(t, tc_write_file(pi_fwd, make_pi_jsonl(env.proj, "fwd_shared_tok_04", "toolu_fwd_shared_0001", "toolu_fwd_shared_0002", t0 + 30)))
	testing.expect(t, tc_write_file(cl_fwd_shadow, make_claude_jsonl(env.proj, "fwd_shared_tok_04", "mcp__custom-tools__bash", "toolu_fwd_shared_0001", "toolu_fwd_shared_0002", t0 + 30)))

	// Sync 1: pi_fwd + cl_fwd_shadow deduplicate immediately; cl_rev_shadow is kept once (pi not on disk yet = orphaned bridge case too!).
	r1 := run_command(Memory_Rebuild{full = true}, ui)
	testing.expectf(t, r1.ok, "sync 1: %s", r1.error)

	db, oerr := memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr)
	if db != nil {
		testing.expect_value(t, tc_q_int(db, "SELECT is_shadow FROM sources WHERE path = ?1", fs_real(cl_real)), i64(0))
		testing.expect_value(t, tc_q_int(db, "SELECT is_shadow FROM sources WHERE path = ?1", fs_real(cl_mcp_prefix)), i64(0))
		testing.expect_value(t, tc_q_int(db, "SELECT is_shadow FROM sources WHERE path = ?1", fs_real(cl_rev_shadow)), i64(0)) // orphaned: kept once!
		testing.expect_value(t, tc_q_int(db, "SELECT is_shadow FROM sources WHERE path = ?1", fs_real(cl_fwd_shadow)), i64(1)) // shadowed by pi_fwd!
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.rowid = tc.source_id WHERE s.path = ?1", fs_real(cl_fwd_shadow)), i64(0))
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM chunks WHERE source_path = ?1", fs_real(cl_fwd_shadow)), i64(0))
		// 4 active sources (cl_real, cl_mcp_prefix, cl_rev_shadow, pi_fwd) × 2 calls = 8 tool calls total
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls"), i64(8))
	}

	// memory_search for fwd_shared_tok_04 returns ONLY pi hits, never the Claude shadow duplicate!
	r_s := run_command(Memory_Search{query = "fwd_shared_tok_04"}, ui)
	testing.expect(t, r_s.ok && strings.contains(r_s.data, `"harness":"pi"`) && !strings.contains(r_s.data, `"harness":"claude"`), r_s.data)

	// Now pi_rev arrives on disk AFTER cl_rev_shadow was already indexed -> must self-heal!
	pi_rev := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-01T10-02-00_rev.jsonl", env.pi_agent)
	testing.expect(t, tc_write_file(pi_rev, make_pi_jsonl(env.proj, "rev_shadow_tok_03", "toolu_rev_shared_0001", "toolu_rev_shared_0002", t0 + 20)))

	r2 := run_command(Memory_Rebuild{full = false}, ui)
	testing.expectf(t, r2.ok, "sync 2 (self-heal): %s", r2.error)

	db, oerr = memory_query_db_get(memory_db_path(), create_if_missing = false)
	if db != nil {
		testing.expect_value(t, tc_q_int(db, "SELECT is_shadow FROM sources WHERE path = ?1", fs_real(cl_rev_shadow)), i64(1))
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.rowid = tc.source_id WHERE s.path = ?1", fs_real(cl_rev_shadow)), i64(0))
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM session_stats WHERE source_path = ?1", fs_real(cl_rev_shadow)), i64(0))
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM chunks WHERE source_path = ?1", fs_real(cl_rev_shadow)), i64(0))
		// Real Claude + MCP-prefix real Claude are STILL untouched!
		testing.expect_value(t, tc_q_int(db, "SELECT is_shadow FROM sources WHERE path = ?1", fs_real(cl_real)), i64(0))
		testing.expect_value(t, tc_q_int(db, "SELECT is_shadow FROM sources WHERE path = ?1", fs_real(cl_mcp_prefix)), i64(0))
		testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls"), i64(8)) // still 8 unique calls, zero duplicates!
	}
}

// 5. Long-lived growing transcript crossing the tail window 3 times preserves every call exactly once (Supervisor #1).
@(test)
tool_calls_long_lived_growing_session_preserves_history :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup("long-lived")
	defer tc_env_teardown(&env)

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
	testing.expect(t, tc_write_file(pi_path, strings.to_string(b)))
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	real_pi := fs_real(pi_path)
	db, _ := memory_query_db_get(memory_db_path(), create_if_missing = false)
	rid1 := tc_q_int(db, "SELECT rowid FROM sources WHERE path = ?1", real_pi)
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(*) FROM tool_calls WHERE source_id = %d", rid1)), i64(10))

	// Pass 2: grow to 17 calls (~7.3 KB -> crosses 6 KB stream cap into header+tail partial scan)
	append_calls(&b, 11, 17, t0)
	testing.expect(t, tc_write_file(pi_path, strings.to_string(b)))
	tc_set_mtime(pi_path, now_s - 30)
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)

	db, _ = memory_query_db_get(memory_db_path(), create_if_missing = false)
	rid2 := tc_q_int(db, "SELECT rowid FROM sources WHERE path = ?1", real_pi)
	testing.expect_value(t, rid2, rid1)
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(*) FROM tool_calls WHERE source_id = %d", rid2)), i64(17))
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(DISTINCT call_id_hash) FROM tool_calls WHERE source_id = %d", rid2)), i64(17))

	// Pass 3: grow to 24 calls (~10.3 KB -> middle calls begin rotating out of header and tail)
	append_calls(&b, 18, 24, t0)
	testing.expect(t, tc_write_file(pi_path, strings.to_string(b)))
	tc_set_mtime(pi_path, now_s - 20)
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)

	db, _ = memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(*) FROM tool_calls WHERE source_id = %d", rid1)), i64(24))
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(DISTINCT call_id_hash) FROM tool_calls WHERE source_id = %d", rid1)), i64(24))

	// Pass 4: grow to 31 calls (~13.3 KB -> earlier tail calls completely outside both header and tail!)
	append_calls(&b, 25, 31, t0)
	testing.expect(t, tc_write_file(pi_path, strings.to_string(b)))
	tc_set_mtime(pi_path, now_s - 10)
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)

	db, _ = memory_query_db_get(memory_db_path(), create_if_missing = false)
	rid4 := tc_q_int(db, "SELECT rowid FROM sources WHERE path = ?1", real_pi)
	testing.expect_value(t, rid4, rid1)
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(*) FROM tool_calls WHERE source_id = %d", rid4)), i64(31))
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(DISTINCT call_id_hash) FROM tool_calls WHERE source_id = %d", rid4)), i64(31))

	// Verify accumulated per-session cap drops oldest excess calls cleanly.
	tool_calls_max_per_session = 20
	append_calls(&b, 32, 35, t0)
	testing.expect(t, tc_write_file(pi_path, strings.to_string(b)))
	tc_set_mtime(pi_path, now_s)
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)
	db, _ = memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(*) FROM tool_calls WHERE source_id = %d", rid1)), i64(20))
	testing.expect_value(t, tc_q_int(db, fmt.tprintf("SELECT MIN(ts_ms) FROM tool_calls WHERE source_id = %d", rid1)), (t0 + 16 * 10 + 1) * 1000)
}

// 6. Additive v9 -> v10 migration preserves existing chunks/FTS live, backfills recent transcripts, and honors pass budget (Supervisor #2).
@(test)
tool_calls_additive_v9_to_v10_migration_and_backfill :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup("v9-mig")
	defer tc_env_teardown(&env)

	now_s := time.time_to_unix(time.now())
	ui := Caller{kind = .UI}

	// Write two transcripts on disk: one recent (1d ago), one old (90d ago).
	pi_recent := fmt.tprintf("%s/sessions/--repo-alpha--/2026-12-02T10-00-00_rec.jsonl", env.pi_agent)
	pi_old := fmt.tprintf("%s/sessions/--repo-alpha--/2026-09-01T10-00-00_old.jsonl", env.pi_agent)
	rec_t := now_s - 86400
	old_t := now_s - 90 * 86400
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
	testing.expect(t, tc_write_file(pi_recent, make_one(env.proj, "v9_preserved_search_canary", "toolu_rec_00000001", rec_t)))
	testing.expect(t, tc_write_file(pi_old, make_one(env.proj, "v9_old_search_canary", "toolu_old_00000001", old_t)))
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

	// Seed a schema v9 database directly on disk with existing sources, chunks, and transcript_fts.
	db_path := memory_db_path()
	{
		raw, err := sq.open_readwrite(db_path)
		testing.expect_value(t, err, "")
		v9_sql := fmt.tprintf(`
			CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
			INSERT INTO meta(key, value) VALUES ('schema_version', '9'), ('turn_numbering_version', '2');
			CREATE TABLE sources (
				path TEXT PRIMARY KEY, kind TEXT NOT NULL, harness TEXT NOT NULL DEFAULT '',
				account_id TEXT NOT NULL, account_label TEXT NOT NULL, project_path TEXT NOT NULL,
				canonical_project TEXT NOT NULL DEFAULT '', session_id TEXT NOT NULL DEFAULT '',
				title TEXT NOT NULL, turn_count INTEGER NOT NULL DEFAULT 0, chunks_complete INTEGER NOT NULL DEFAULT 0,
				skipped_oversized_lines INTEGER NOT NULL DEFAULT 0, episode_summary TEXT NOT NULL DEFAULT '',
				mtime_ns INTEGER NOT NULL, size INTEGER NOT NULL, inode INTEGER NOT NULL DEFAULT 0, updated_at INTEGER NOT NULL
			);
			CREATE TABLE chunks (
				rowid INTEGER PRIMARY KEY, chunk_id TEXT UNIQUE NOT NULL, source_path TEXT NOT NULL,
				session_id TEXT NOT NULL DEFAULT '', kind TEXT NOT NULL, harness TEXT NOT NULL DEFAULT '',
				account_id TEXT NOT NULL, account_label TEXT NOT NULL, project_path TEXT NOT NULL,
				canonical_project TEXT NOT NULL DEFAULT '', role TEXT NOT NULL DEFAULT '', date TEXT NOT NULL,
				title TEXT NOT NULL, start_pos INTEGER NOT NULL, end_pos INTEGER NOT NULL, body TEXT NOT NULL
			);
			CREATE VIRTUAL TABLE curated_fts USING fts5(title, body, content='chunks', content_rowid='rowid', tokenize='porter unicode61 remove_diacritics 2');
			CREATE VIRTUAL TABLE transcript_fts USING fts5(title, body, content='', contentless_delete=1, tokenize='porter unicode61 remove_diacritics 2');
			CREATE VIRTUAL TABLE tool_fts USING fts5(title, body, content='', contentless_delete=1, tokenize='porter unicode61 remove_diacritics 2');
			CREATE TABLE session_stats (
				source_path TEXT PRIMARY KEY, session_id TEXT NOT NULL DEFAULT '', harness TEXT NOT NULL DEFAULT '',
				account_id TEXT NOT NULL DEFAULT '', project_root TEXT NOT NULL DEFAULT '', model TEXT NOT NULL DEFAULT '',
				title TEXT NOT NULL DEFAULT '', date_ts INTEGER NOT NULL DEFAULT 0, turn_count INTEGER NOT NULL DEFAULT 0,
				tool_calls INTEGER NOT NULL DEFAULT 0, max_err_streak INTEGER NOT NULL DEFAULT 0,
				max_identical_call_streak INTEGER NOT NULL DEFAULT 0, interrupts INTEGER NOT NULL DEFAULT 0,
				failed_then_succeeded INTEGER NOT NULL DEFAULT 0, repeated_prompts INTEGER NOT NULL DEFAULT 0, papercut_count INTEGER NOT NULL DEFAULT 0
			);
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
		testing.expect_value(t, sq.exec(raw, v9_sql), "")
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

	// Incremental backfill indexes recent transcript (within 60d) and leaves >60d transcript untouched!
	r_inc := run_command(Memory_Rebuild{full = false}, ui)
	testing.expectf(t, r_inc.ok, "incremental backfill: %s", r_inc.error)
	ro, _ := memory_query_db_get(db_path, create_if_missing = false)
	testing.expect_value(t, tc_q_int(ro, "SELECT tool_calls_ver FROM sources WHERE path = ?1", real_rec), i64(1))
	testing.expect_value(t, tc_q_int(ro, "SELECT tool_calls_ver FROM sources WHERE path = ?1", real_old), i64(0))
	testing.expect_value(t, tc_q_int(ro, "SELECT COUNT(*) FROM tool_calls"), i64(1))
}

// 7. Privacy & redaction checks + 60-day retention pruning (Supervisor #9).
@(test)
tool_calls_privacy_redaction_and_retention :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup("privacy")
	defer tc_env_teardown(&env)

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
	testing.expect(t, tc_write_file(pi_path, pi_jsonl))
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	db, _ := memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_calls tc JOIN tool_strings op ON op.id = tc.op_id WHERE op.val = '<secret_redacted>' AND tc.arg_hash = 0"), i64(2))
	// Zero samples stored for secret-redacted calls; 1 redacted sample for the curl error.
	testing.expect_value(t, tc_q_int(db, "SELECT COUNT(*) FROM tool_sig_samples"), i64(1))

	// Check every stored string in tool_strings and tool_sig_samples for leaks!
	for leak in ([]string{"id_rsa", "secrets.yaml", "SECRET_SSH_CANARY_991", "SECRET_SOPS_CANARY_992", "sk-live-secret99999999999999", "alice@secret.example", "MIIEowPRIVKEYCANARY"}) {
		testing.expectf(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(*) FROM tool_strings WHERE instr(val, '%s') > 0", leak)) == 0, "tool_strings leaked %q", leak)
		testing.expectf(t, tc_q_int(db, fmt.tprintf("SELECT COUNT(*) FROM tool_sig_samples WHERE instr(sample_line, '%s') > 0 OR instr(err_sig, '%s') > 0", leak, leak)) == 0, "tool_sig_samples leaked %q", leak)
	}
	testing.expect(t, tc_q_int(db, "SELECT MAX(length(sample_line)) FROM tool_sig_samples") <= TOOL_SAMPLE_MAX_BYTES, "sample_line must be capped <= 200B")

	// Test 60-day retention pruning via memory_prune_expired_tool_calls.
	rw, _ := sq.open_readwrite(memory_db_path())
	if rw != nil {
		old_ms := (now_s - 65 * 86400) * 1000
		_ = sq.exec(rw, fmt.tprintf("UPDATE tool_calls SET ts_ms = %d WHERE id = (SELECT MIN(id) FROM tool_calls);", old_ms))
		pruned, perr := memory_prune_expired_tool_calls(rw, now_s)
		testing.expect_value(t, perr, "")
		testing.expect_value(t, pruned, 1)
		testing.expect_value(t, tc_q_int(rw, "SELECT COUNT(*) FROM tool_calls"), i64(2))
		sq.close(rw)
	}
}

// 8. Scale, performance (perf_expect), pass-budget pause, and measured bytes/row on 500 subagents + 50 shadows (10,000 tool calls).
@(test)
tool_calls_perf_and_row_size_10000 :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := tc_env_setup("perf-10k")
	defer tc_env_teardown(&env)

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
		testing.expect(t, tc_write_file(sub_p, strings.to_string(sb)))
		if make_shadow {
			sh_p := fmt.tprintf("%s/projects/alpha/shadow-%04d.jsonl", env.claude_a, s_i)
			testing.expect(t, tc_write_file(sh_p, strings.to_string(cb)))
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
	perf_expect(t, "tool_calls_index_500_subagents_50_shadows_10k_calls", cpu_took, 3500 * time.Millisecond)

	// Verify exact counts & measure tool_calls bytes/row (table + all 4 indexes via used-page delta).
	db_path := memory_db_path()
	rw, oerr := sq.open_readwrite(db_path)
	testing.expectf(t, oerr == "" && rw != nil, "open db for size check: %s", oerr)
	if rw != nil {
		tc_count := tc_q_int(rw, "SELECT COUNT(*) FROM tool_calls")
		sh_count := tc_q_int(rw, "SELECT COUNT(*) FROM sources WHERE is_shadow = 1")
		testing.expect_value(t, tc_count, i64(10_000))
		testing.expect_value(t, sh_count, i64(50))

		page_sz := tc_q_int(rw, "PRAGMA page_size")
		used_with := tc_q_int(rw, "PRAGMA page_count") - tc_q_int(rw, "PRAGMA freelist_count")

		testing.expect_value(t, sq.exec(rw, "DROP TABLE tool_calls; DROP TABLE tool_strings;"), "")
		used_without := tc_q_int(rw, "PRAGMA page_count") - tc_q_int(rw, "PRAGMA freelist_count")
		sq.close(rw)

		tc_bytes := (used_with - used_without) * page_sz
		bpr := f64(tc_bytes) / f64(tc_count)
		testing.expect(t, tc_bytes > 0, "tool_calls table+indexes size must be > 0")
		fmt.printfln(
			"METRIC tool_calls_10k: rows=%d shadows=%d indexed=%d cpu=%.1fms wall=%.1fms used_pages=%d->%d(sz=%d) tc_bytes=%d bytes_per_row=%.1f",
			tc_count, sh_count, stats.indexed,
			f64(cpu_took) / f64(time.Millisecond),
			f64(wall_took) / f64(time.Millisecond),
			used_with, used_without, page_sz,
			tc_bytes, bpr,
		)
	}
}
