package core

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import jg "../jsonguard"
import sq "../sqlite"

@(private = "file")
sc_test_write :: proc(path, content: string) {
	_ = os.write_entire_file(path, transmute([]u8)content)
}

@(private = "file")
sc_read_stats_row :: proc(t: ^testing.T, db_path, source_path: string) -> (row: Session_Stats_Row, found: bool) {
	db, err := memory_open_db(db_path)
	if !testing.expectf(t, err == "", "open db: %s", err) do return {}, false
	defer sq.close(db)

	st, perr := sq.prepare(db, "SELECT harness, project_root, model, title, date_ts, tool_calls, max_err_streak, max_identical_call_streak, interrupts, failed_then_succeeded, repeated_prompts, papercut_count FROM session_stats WHERE source_path = ?1")
	if !testing.expectf(t, perr == "" && st != nil, "prepare: %s", perr) do return {}, false
	defer sq.finalize(st)
	sq.bind_text(st, 1, source_path)
	if sq.step(st) != sq.ROW do return {}, false
	row = Session_Stats_Row{
		valid                     = true,
		harness                   = strings.clone(sq.column_text(st, 0), context.temp_allocator),
		project_root              = strings.clone(sq.column_text(st, 1), context.temp_allocator),
		model                     = strings.clone(sq.column_text(st, 2), context.temp_allocator),
		title                     = strings.clone(sq.column_text(st, 3), context.temp_allocator),
		date_ts                   = sq.column_int64(st, 4),
		tool_calls                = int(sq.column_int64(st, 5)),
		max_err_streak            = int(sq.column_int64(st, 6)),
		max_identical_call_streak = int(sq.column_int64(st, 7)),
		interrupts                = int(sq.column_int64(st, 8)),
		failed_then_succeeded     = int(sq.column_int64(st, 9)),
		repeated_prompts          = int(sq.column_int64(st, 10)),
		papercut_count            = int(sq.column_int64(st, 11)),
	}
	return row, true
}

@(test)
session_stats_extraction_all_harnesses_streaming_and_pruning :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-session-stats-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	claude_d := fmt.tprintf("%s/claude", root)
	claude_proj := fmt.tprintf("%s/projects/p1", claude_d)
	pi_d := fmt.tprintf("%s/pi", root)
	pi_sess := fmt.tprintf("%s/sessions/enc", pi_d)
	codex_d := fmt.tprintf("%s/codex", root)
	codex_sess := fmt.tprintf("%s/sessions/2026/11/28", codex_d)
	repo_d := fmt.tprintf("%s/repo", root)
	os.make_directory_all(data_d)
	os.make_directory_all(claude_proj)
	os.make_directory_all(pi_sess)
	os.make_directory_all(codex_sess)
	os.make_directory_all(fmt.tprintf("%s/.git", repo_d))

	old_home_root := home_root
	old_claude := os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_pi := os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_codex := os.get_env("CODEX_HOME", context.temp_allocator)
	old_max_tr := memory_max_transcript_bytes
	old_max_st := memory_max_stats_stream_bytes
	defer {
		memory_sync_reset()
		home_root = old_home_root
		memory_max_transcript_bytes = old_max_tr
		memory_max_stats_stream_bytes = old_max_st
		if old_claude != "" {
			os.set_env("CLAUDE_CONFIG_DIR", old_claude)
		} else {
			os.unset_env("CLAUDE_CONFIG_DIR")
		}
		if old_pi != "" {
			os.set_env("PI_CODING_AGENT_DIR", old_pi)
		} else {
			os.unset_env("PI_CODING_AGENT_DIR")
		}
		if old_codex != "" {
			os.set_env("CODEX_HOME", old_codex)
		} else {
			os.unset_env("CODEX_HOME")
		}
	}

	memory_sync_reset()
	home_root = data_d
	os.set_env("CLAUDE_CONFIG_DIR", claude_d)
	os.set_env("PI_CODING_AGENT_DIR", pi_d)
	os.set_env("CODEX_HOME", codex_d)

	now_iso := "2026-11-28T12:00:00Z"
	real_repo := fs_real(repo_d)

	// 1. Claude transcript: 3 consecutive identical failing calls, 1 recovery (failed_then_succeeded=1),
	//    1 interrupt (paired tool_result denial + [Request interrupted...] deduplicated to 1!), 2 repeated prompts.
	//    Also includes a normal prompt mentioning "Permission denied" which must remain in FTS and NOT count as interrupt!
	claude_path := fmt.tprintf("%s/c1.jsonl", claude_proj)
	claude_lines := fmt.tprintf(
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"I get Permission denied when running deploy.sh"}}}}`+"\n"+
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"fix the build"}}}}`+"\n"+
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"Fix   The Build"}}}}`+"\n"+
		`{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"fix the build"}}}}`+"\n"+
		`{{"type":"assistant","timestamp":%q,"message":{{"role":"assistant","model":"anthropic/claude-haiku-4-5:medium","content":[{{"type":"tool_use","id":"t1","name":"Bash","input":{{"command":"make test"}}}},{{"type":"tool_use","id":"t2","name":"Bash","input":{{"command":"make test"}}}},{{"type":"tool_use","id":"t3","name":"Bash","input":{{"command":"make test"}}}}]}}}}`+"\n"+
		`{{"type":"user","timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":"ls: /root: Permission denied"}},{{"type":"tool_result","tool_use_id":"t2","is_error":true,"content":"exit code 1"}},{{"type":"tool_result","tool_use_id":"t3","is_error":true,"content":"tool use was rejected"}}]}}}}`+"\n"+
		`{{"type":"user","timestamp":%q,"message":{{"role":"user","content":"[Request interrupted by user]"}}}}`+"\n"+
		`{{"type":"assistant","timestamp":%q,"message":{{"role":"assistant","model":"anthropic/claude-haiku-4-5:medium","content":[{{"type":"tool_use","id":"t4","name":"Bash","input":{{"command":"make test"}}}}]}}}}`+"\n"+
		`{{"type":"user","timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"t4","is_error":false,"content":"ok"}}]}}}}`+"\n",
		repo_d, now_iso,
		repo_d, now_iso,
		repo_d, now_iso,
		repo_d, now_iso,
		now_iso,
		now_iso,
		now_iso,
		now_iso,
		now_iso,
	)
	sc_test_write(claude_path, claude_lines)

	// 2. pi transcript: model_change + 3 identical tool calls + 2 interrupts in separate turns.
	pi_path := fmt.tprintf("%s/2026-11-28T12-00-00Z_p1.jsonl", pi_sess)
	pi_lines := fmt.tprintf(
		`{{"type":"session","id":"p1","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"model_change","provider":"openrouter","modelId":"qwen3.5-35b-a3b"}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"run tests"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","stopReason":"aborted","content":[{{"type":"toolCall","id":"p1","name":"bash","arguments":{{"command":"go test"}}}},{{"type":"toolCall","id":"p2","name":"bash","arguments":{{"command":"go test"}}}},{{"type":"toolCall","id":"p3","name":"bash","arguments":{{"command":"go test"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"p1","toolName":"bash","isError":true,"content":"exit status 2"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"p2","toolName":"bash","isError":true,"content":"exit status 2"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"p3","toolName":"bash","isError":true,"content":"exit status 2"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"try again"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","stopReason":"aborted","content":[{{"type":"text","text":"stopping"}}]}}}}`+"\n",
		now_iso, repo_d,
		now_iso, now_iso, now_iso, now_iso, now_iso, now_iso, now_iso,
	)
	sc_test_write(pi_path, pi_lines)

	// 3. Codex transcript: turn_context model + function_call + custom_tool_call + JSON exit_code + paired turn_aborted dedup.
	codex_path := fmt.tprintf("%s/rollout-12-00-00-u1.jsonl", codex_sess)
	codex_lines := fmt.tprintf(
		`{{"timestamp":%q,"type":"session_meta","payload":{{"id":"u1","cwd":%q,"source":"cli"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"turn_context","payload":{{"model":"us.openai.gpt-5.3-codex"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"check codex"}}]}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"function_call","call_id":"fc1","name":"shell","arguments":"cargo test"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"function_call_output","call_id":"fc1","output":"{{\"exit_code\": 101}}"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"custom_tool_call","call_id":"fc2","name":"shell","input":"cargo test"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"custom_tool_call_output","call_id":"fc2","output":"{{\"exit_code\": 101}}"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"function_call","call_id":"fc3","name":"shell","arguments":"cargo test"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"function_call_output","call_id":"fc3","output":"exit code 101"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"event_msg","payload":{{"type":"turn_aborted"}}}}`+"\n"+
		`{{"timestamp":%q,"type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"<turn_aborted>"}}]}}}}`+"\n",
		now_iso, repo_d,
		now_iso, now_iso, now_iso, now_iso, now_iso, now_iso, now_iso, now_iso, now_iso, now_iso,
	)
	sc_test_write(codex_path, codex_lines)

	job := memory_sync_job_make(full = true)
	defer memory_sync_job_free(job)
	_, serr := memory_sync_run_job(job)
	if !testing.expectf(t, serr == "", "sync job failed: %s", serr) do return

	db_path := memory_db_path(context.temp_allocator)
	real_claude := fs_real(claude_path)
	real_pi := fs_real(pi_path)
	real_codex := fs_real(codex_path)

	// Verify Claude row + P1-B2 ("Permission denied" prompt stays in FTS!) + P2-B2 (1 interrupt, not 2!).
	crow, cok := sc_read_stats_row(t, db_path, real_claude)
	if testing.expect(t, cok, "claude session_stats row must exist") {
		testing.expect_value(t, crow.harness, "claude")
		testing.expect_value(t, crow.project_root, real_repo)
		testing.expect_value(t, crow.model, "claude-haiku-4-5")
		testing.expect_value(t, crow.tool_calls, 4)
		testing.expect_value(t, crow.max_err_streak, 3)
		testing.expect_value(t, crow.max_identical_call_streak, 4)
		testing.expect_value(t, crow.interrupts, 1)
		testing.expect_value(t, crow.failed_then_succeeded, 1)
		testing.expect_value(t, crow.repeated_prompts, 2)
		testing.expect(t, strings.contains(crow.title, "Permission denied"), crow.title)
	}
	{
		db, oerr := memory_open_db(db_path)
		if testing.expectf(t, oerr == "", "open db: %s", oerr) {
			defer sq.close(db)
			if st, perr := sq.prepare(db, "SELECT count(*) FROM chunks WHERE source_path = ?1 AND body LIKE '%deploy.sh%'"); perr == "" && st != nil {
				sq.bind_text(st, 1, real_claude)
				if sq.step(st) == sq.ROW {
					testing.expect_value(t, int(sq.column_int64(st, 0)), 1)
				}
				sq.finalize(st)
			}
		}
	}

	// Verify pi row
	prow, pok := sc_read_stats_row(t, db_path, real_pi)
	if testing.expect(t, pok, "pi session_stats row must exist") {
		testing.expect_value(t, prow.harness, "pi")
		testing.expect_value(t, prow.project_root, real_repo)
		testing.expect_value(t, prow.model, "qwen3.5-35b-a3b")
		testing.expect_value(t, prow.tool_calls, 3)
		testing.expect_value(t, prow.max_err_streak, 3)
		testing.expect_value(t, prow.max_identical_call_streak, 3)
		testing.expect_value(t, prow.interrupts, 2)
	}

	// Verify Codex row (including custom_tool_call + JSON exit_code + paired turn_aborted dedup = 1).
	xrow, xok := sc_read_stats_row(t, db_path, real_codex)
	if testing.expect(t, xok, "codex session_stats row must exist") {
		testing.expect_value(t, xrow.harness, "codex")
		testing.expect_value(t, xrow.project_root, real_repo)
		testing.expect_value(t, xrow.model, "gpt-5.3-codex")
		testing.expect_value(t, xrow.tool_calls, 3)
		testing.expect_value(t, xrow.max_err_streak, 3)
		testing.expect_value(t, xrow.max_identical_call_streak, 3)
		testing.expect_value(t, xrow.interrupts, 1)
	}

	// P1-B1: Lower BOTH caps so pi_path sits strictly between memory_max_transcript_bytes (512) and
	// memory_max_stats_stream_bytes (4096), while a huge_pi_path (> 4096) is skipped by discovery!
	huge_pi_path := fmt.tprintf("%s/2026-11-28T13-00-00Z_huge.jsonl", pi_sess)
	huge_pad := strings.repeat("x", 5000, context.temp_allocator)
	sc_test_write(huge_pi_path, fmt.tprintf(`{{"type":"session","id":"h","cwd":%q}}`+"\n"+`{{"type":"message","message":{{"role":"user","content":%q}}}}`+"\n", repo_d, huge_pad))
	real_huge := fs_real(huge_pi_path)

	memory_max_transcript_bytes = 512
	memory_max_stats_stream_bytes = 4096
	job_stream := memory_sync_job_make(full = true)
	defer memory_sync_job_free(job_stream)
	_, serr2 := memory_sync_run_job(job_stream)
	if !testing.expectf(t, serr2 == "", "stream sync failed: %s", serr2) do return

	{
		db, oerr := memory_open_db(db_path)
		if testing.expectf(t, oerr == "", "open db: %s", oerr) {
			defer sq.close(db)
			if st, perr := sq.prepare(db, "SELECT count(*) FROM chunks WHERE source_path = ?1"); perr == "" && st != nil {
				sq.bind_text(st, 1, real_pi)
				if sq.step(st) == sq.ROW {
					testing.expect_value(t, int(sq.column_int64(st, 0)), 0)
				}
				sq.finalize(st)
			}
		}
	}
	prow_stream, pok_stream := sc_read_stats_row(t, db_path, real_pi)
	if testing.expect(t, pok_stream, "transcript between fts cap and stream cap must still record session_stats") {
		testing.expect_value(t, prow_stream.max_err_streak, 3)
		testing.expect_value(t, prow_stream.max_identical_call_streak, 3)
	}
	huge_row, huge_found := sc_read_stats_row(t, db_path, real_huge)
	if testing.expect(t, huge_found, "transcript above memory_max_stats_stream_bytes must still be discovered and tail-streamed for session_stats") {
		testing.expect_value(t, huge_row.harness, "pi")
		testing.expect_value(t, huge_row.project_root, real_repo)
	}

	// Verify stale row pruning: delete codex_path and run incremental sync -> session_stats row removed.
	_ = os.remove(huge_pi_path)
	memory_max_transcript_bytes = MEMORY_MAX_TRANSCRIPT_BYTES
	memory_max_stats_stream_bytes = MEMORY_MAX_STATS_STREAM_BYTES
	_ = os.remove(codex_path)
	job_prune := memory_sync_job_make(full = false)
	defer memory_sync_job_free(job_prune)
	_, serr3 := memory_sync_run_job(job_prune)
	if !testing.expectf(t, serr3 == "", "prune sync failed: %s", serr3) do return

	_, still_there := sc_read_stats_row(t, db_path, real_codex)
	testing.expect(t, !still_there, "deleted source must prune its session_stats row")
}

@(test)
session_stats_streaming_chunk_boundary_overflow_and_eof_no_newline :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-stream-edge-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	pi_d := fmt.tprintf("%s/pi", root)
	pi_sess := fmt.tprintf("%s/sessions/enc", pi_d)
	os.make_directory_all(data_d)
	os.make_directory_all(pi_sess)

	old_home_root := home_root
	old_pi := os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_max_tr := memory_max_transcript_bytes
	old_max_st := memory_max_stats_stream_bytes
	defer {
		memory_sync_reset()
		home_root = old_home_root
		memory_max_transcript_bytes = old_max_tr
		memory_max_stats_stream_bytes = old_max_st
		if old_pi != "" {
			os.set_env("PI_CODING_AGENT_DIR", old_pi)
		} else {
			os.unset_env("PI_CODING_AGENT_DIR")
		}
	}

	memory_sync_reset()
	home_root = data_d
	os.set_env("PI_CODING_AGENT_DIR", pi_d)
	memory_max_transcript_bytes = 1024 // force streaming mode
	memory_max_stats_stream_bytes = 256 * 1024

	// Construct a pi transcript with:
	// 1. Padding line so next valid JSONL line crosses the 32 KiB chunk boundary.
	// 2. Failing toolResult #1.
	// 3. A >64 KiB overflow line (CLAUDE_DISK_CHUNK + 1024) which MUST reset cur_err_streak to 0!
	// 4. Failing toolResult #2 at EOF with NO trailing newline -> max_err_streak must be 1 (NOT 2) and tool_calls parsed!
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"type":"session","id":"edge","cwd":"/tmp/edge"}` + "\n")
	// Pad ~32700 bytes with valid short lines so the next line straddles 32 KiB.
	pad_txt := strings.repeat("a", 500, context.temp_allocator)
	for _ in 0 ..< 62 {
		fmt.sbprintf(&b, `{{"type":"message","message":{{"role":"assistant","content":[{{"type":"text","text":%q}}]}}}}` + "\n", pad_txt)
	}
	// Straddling 32 KiB boundary: toolCall + failing toolResult #1.
	strings.write_string(&b, `{"type":"message","message":{"role":"assistant","content":[{"type":"toolCall","id":"c1","name":"bash","arguments":{"command":"cmd1"}}]}}` + "\n")
	strings.write_string(&b, `{"type":"message","message":{"role":"toolResult","toolCallId":"c1","toolName":"bash","isError":true,"content":"exit code 1"}}` + "\n")
	// >64 KiB overflow line (must reset cur_err_streak).
	overflow_blob := strings.repeat("Z", CLAUDE_DISK_CHUNK + 1024, context.temp_allocator)
	fmt.sbprintf(&b, `{{"type":"message","message":{{"role":"toolResult","toolCallId":"c_big","isError":false,"content":%q}}}}` + "\n", overflow_blob)
	// Final valid lines: toolCall #2 + failing toolResult #2 with NO trailing newline at EOF.
	strings.write_string(&b, `{"type":"message","message":{"role":"assistant","content":[{"type":"toolCall","id":"c2","name":"bash","arguments":{"command":"cmd2"}}]}}` + "\n")
	strings.write_string(&b, `{"type":"message","message":{"role":"toolResult","toolCallId":"c2","toolName":"bash","isError":true,"content":"exit code 1"}}`) // no \n!

	edge_path := fmt.tprintf("%s/edge.jsonl", pi_sess)
	sc_test_write(edge_path, strings.to_string(b))

	job := memory_sync_job_make(full = true)
	defer memory_sync_job_free(job)
	_, serr := memory_sync_run_job(job)
	if !testing.expectf(t, serr == "", "edge sync failed: %s", serr) do return

	row, ok := sc_read_stats_row(t, memory_db_path(context.temp_allocator), fs_real(edge_path))
	if testing.expect(t, ok, "edge session_stats row must exist") {
		testing.expect_value(t, row.tool_calls, 2)
		testing.expect_value(t, row.max_err_streak, 1) // overflow line reset streak between #1 and #2!
	}
}

@(test)
session_clusters_sql_grouping_account_isolation_and_no_raw_paths :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-session-clusters-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	acct_a := fmt.tprintf("%s/claude-a", root)
	acct_b := fmt.tprintf("%s/claude-b", root)
	os.make_directory_all(data_d)
	os.make_directory_all(acct_a)
	os.make_directory_all(acct_b)

	old_home_root := home_root
	old_claude := os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_data_dir, had_data_dir := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	defer {
		home_root = old_home_root
		if old_claude != "" {
			os.set_env("CLAUDE_CONFIG_DIR", old_claude)
		} else {
			os.unset_env("CLAUDE_CONFIG_DIR")
		}
		if had_data_dir do os.set_env("DECKHAND_DATA_DIR", old_data_dir)
		else do os.unset_env("DECKHAND_DATA_DIR")
		_ = os.remove_all(root)
	}
	home_root = data_d
	os.set_env("DECKHAND_DATA_DIR", data_d)
	real_a := fs_real(acct_a)
	real_b := fs_real(acct_b)
	os.set_env("CLAUDE_CONFIG_DIR", real_a)

	db_path := memory_db_path(context.temp_allocator)
	db, oerr := memory_open_db(db_path)
	if !testing.expectf(t, oerr == "", "open db: %s", oerr) do return

	now := time.time_to_unix(time.now())
	old_ts := now - 60 * 86400 // outside default 30d window

	ins :: proc(db: ^sq.DB, path, harness, acct_id, proj, model, title: string, ts: i64, err_s, ident_s, intr, rep: int) {
		st, _ := sq.prepare_any(db, "INSERT INTO session_stats(source_path, harness, account_id, project_root, model, title, date_ts, tool_calls, max_err_streak, max_identical_call_streak, interrupts, failed_then_succeeded, repeated_prompts, papercut_count) VALUES (?1,?2,?3,?4,?5,?6,?7,10,?8,?9,?10,0,?11,0)")
		defer sq.finalize(st)
		sq.bind_text(st, 1, path)
		sq.bind_text(st, 2, harness)
		sq.bind_text(st, 3, acct_id)
		sq.bind_text(st, 4, proj)
		sq.bind_text(st, 5, model)
		sq.bind_text(st, 6, title)
		sq.bind_int64(st, 7, ts)
		sq.bind_int64(st, 8, i64(err_s))
		sq.bind_int64(st, 9, i64(ident_s))
		sq.bind_int64(st, 10, i64(intr))
		sq.bind_int64(st, 11, i64(rep))
		sq.step(st)
	}

	// 3 recent pi sessions on /proj/a with qwen hitting err_streak >= 3 and identical_retry >= 3.
	ins(db, "/secret/path/pi1.jsonl", "pi", "", "/proj/a", "qwen3.5", "Fix parser", now - 3600, 5, 4, 0, 0)
	ins(db, "/secret/path/pi2.jsonl", "pi", "", "/proj/a", "qwen3.5", "Refactor CLI", now - 7200, 4, 6, 0, 0)
	ins(db, "/secret/path/pi3.jsonl", "pi", "", "/proj/a", "qwen3.5", "Debug tests", now - 10800, 3, 3, 0, 0)
	// 2 recent claude sessions in active default account acct_a hitting interrupts >= 2.
	ins(db, "/secret/path/ca1.jsonl", "claude", real_a, "/proj/b", "claude-haiku-4-5", "Build fix", now - 1800, 1, 1, 3, 0)
	ins(db, "/secret/path/ca2.jsonl", "claude", real_a, "/proj/b", "claude-haiku-4-5", "Deploy fix", now - 5400, 0, 1, 2, 0)
	// 2 recent claude sessions in OTHER account acct_b (must NEVER leak into acct_a caller!).
	ins(db, "/secret/path/cb1.jsonl", "claude", real_b, "/proj/other-acct", "claude-opus-4", "Secret B1", now - 1000, 9, 9, 9, 9)
	ins(db, "/secret/path/cb2.jsonl", "claude", real_b, "/proj/other-acct", "claude-opus-4", "Secret B2", now - 2000, 9, 9, 9, 9)
	// 1 old session outside 30d window (must be excluded).
	ins(db, "/secret/path/old.jsonl", "codex", "", "/proj/c", "gpt-5", "Old", old_ts, 9, 9, 9, 9)
	sq.close(db)

	res := run_command(Session_Clusters{days = 30, min_support = 2}, Caller{kind = .UI})
	if !testing.expectf(t, res.ok, "session_clusters failed: %s", res.error) do return

	// P1-B3: Zero raw transcript filesystem paths and zero cross-account leakage!
	testing.expect(t, !strings.contains(res.data, "/secret/path/"), "must never emit raw transcript source_path")
	testing.expect(t, !strings.contains(res.data, "source_path"), "must not include source_path key")
	testing.expect(t, !strings.contains(res.data, "other-acct"), "must not leak other Claude account rows")
	testing.expect(t, !strings.contains(res.data, "Secret B"), "must not leak other Claude account titles")

	v, jerr := jg.parse_string(res.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, jerr == nil, "parse session_clusters JSON") do return
	obj := v.(json.Object)
	arr := obj["clusters"].(json.Array)
	testing.expect_value(t, len(arr), 3)

	// Top clusters have support_count=3 (identical_retry max_value=6 before err_streak max_value=5).
	c0 := arr[0].(json.Object)
	testing.expect_value(t, string(c0["cause"].(json.String)), "identical_retry")
	testing.expect_value(t, int(c0["support_count"].(json.Integer)), 3)
	testing.expect_value(t, int(c0["max_value"].(json.Integer)), 6)
	testing.expect(t, strings.has_prefix(string(c0["signature"].(json.String)), "cl_identical_retry_"), "deterministic signature")
	samples0 := c0["sample_sessions"].(json.Array)
	testing.expect_value(t, len(samples0), 3)
	s0 := samples0[0].(json.Object)
	testing.expect(t, strings.has_prefix(string(s0["session_id"].(json.String)), "sess_"), "opaque session_id")

	c1 := arr[1].(json.Object)
	testing.expect_value(t, string(c1["cause"].(json.String)), "err_streak")
	testing.expect_value(t, int(c1["support_count"].(json.Integer)), 3)
	testing.expect_value(t, int(c1["max_value"].(json.Integer)), 5)

	c2 := arr[2].(json.Object)
	testing.expect_value(t, string(c2["cause"].(json.String)), "interrupts")
	testing.expect_value(t, int(c2["support_count"].(json.Integer)), 2)
}

@(test)
session_stats_tail_streams_above_stream_cap_and_resets_streaks :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-tail-stream-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	pi_d := fmt.tprintf("%s/pi", root)
	pi_sess := fmt.tprintf("%s/sessions/giant", pi_d)
	repo_d := fmt.tprintf("%s/repo-giant", root)
	os.make_directory_all(data_d)
	os.make_directory_all(pi_sess)
	os.make_directory_all(repo_d)

	old_home := home_root
	old_max_tr := memory_max_transcript_bytes
	old_max_st := memory_max_stats_stream_bytes
	old_data_env, had_data := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_pi_env, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_cl_env, had_cl := os.lookup_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_cx_env, had_cx := os.lookup_env("CODEX_HOME", context.temp_allocator)
	defer {
		memory_sync_reset()
		home_root = old_home
		memory_max_transcript_bytes = old_max_tr
		memory_max_stats_stream_bytes = old_max_st
		if had_data do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi_env)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if had_cl do os.set_env("CLAUDE_CONFIG_DIR", old_cl_env)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if had_cx do os.set_env("CODEX_HOME", old_cx_env)
		else do os.unset_env("CODEX_HOME")
		_ = os.remove_all(root)
	}

	home_root = data_d
	os.set_env("DECKHAND_DATA_DIR", data_d)
	os.set_env("PI_CODING_AGENT_DIR", pi_d)
	os.set_env("CLAUDE_CONFIG_DIR", fmt.tprintf("%s/no-claude", root))
	os.set_env("CODEX_HOME", fmt.tprintf("%s/no-codex", root))

	memory_max_transcript_bytes = 1024
	memory_max_stats_stream_bytes = 2048

	b := strings.builder_make(context.temp_allocator)
	// Header: session cwd + model + 2 consecutive failing identical calls (err_streak=2, ident_streak=2).
	fmt.sbprintf(&b, `{{"type":"session","id":"giant-1","cwd":%q}}` + "\n", repo_d)
	strings.write_string(&b, `{"type":"model_change","modelId":"qwen3.5-35b"}` + "\n")
	for i in 1 ..= 2 {
		fmt.sbprintf(&b, `{{"type":"message","message":{{"role":"assistant","content":[{{"type":"toolCall","id":"h%d","name":"bash","arguments":{{"command":"make"}}}}]}}}}` + "\n", i)
		fmt.sbprintf(&b, `{{"type":"message","message":{{"role":"toolResult","toolCallId":"h%d","toolName":"bash","isError":true,"content":[{{"type":"text","text":"exit status 1"}}]}}}` + "\n", i)
	}
	// Skipped middle > 4 KB (well past max_stream=2048).
	for i in 0 ..< 50 {
		fmt.sbprintf(&b, `{{"type":"message","message":{{"role":"assistant","content":[{{"type":"text","text":"middle filler %02d xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"}}]}}}}` + "\n", i)
	}
	// Tail: 2 consecutive failing identical calls (same sig!) + 1 distinct call.
	// Because on_overflow resets active streaks across the skipped middle, max_err_streak and
	// max_identical_call_streak MUST stay 2 (never merged into 4).
	for i in 1 ..= 2 {
		fmt.sbprintf(&b, `{{"type":"message","message":{{"role":"assistant","content":[{{"type":"toolCall","id":"t%d","name":"bash","arguments":{{"command":"make"}}}}]}}}}` + "\n", i)
		fmt.sbprintf(&b, `{{"type":"message","message":{{"role":"toolResult","toolCallId":"t%d","toolName":"bash","isError":true,"content":[{{"type":"text","text":"exit status 1"}}]}}}` + "\n", i)
	}
	strings.write_string(&b, `{"type":"message","message":{"role":"assistant","content":[{"type":"toolCall","id":"t3","name":"read","arguments":{"path":"README.md"}}]}}` + "\n")

	giant_path := fmt.tprintf("%s/2026-11-30T12-00-00Z_giant.jsonl", pi_sess)
	raw := strings.to_string(b)
	testing.expect(t, len(raw) > 5000, "fixture must exceed memory_max_stats_stream_bytes")
	sc_test_write(giant_path, raw)
	real_giant := fs_real(giant_path)
	real_repo := fs_real(repo_d)

	job := memory_sync_job_make(full = true)
	defer memory_sync_job_free(job)
	_, serr := memory_sync_run_job(job)
	if !testing.expectf(t, serr == "", "tail-stream sync failed: %s", serr) do return

	db_path := memory_db_path(context.temp_allocator)
	// Must produce 0 FTS chunks for oversized transcript.
	{
		db, oerr := memory_open_db(db_path, from_worker = true)
		if testing.expectf(t, oerr == "", "open db: %s", oerr) {
			defer sq.close(db)
			if st, perr := sq.prepare(db, "SELECT count(*) FROM chunks WHERE source_path = ?1"); perr == "" && st != nil {
				sq.bind_text(st, 1, real_giant)
				if sq.step(st) == sq.ROW {
					testing.expect_value(t, int(sq.column_int64(st, 0)), 0)
				}
				sq.finalize(st)
			}
		}
	}

	row, ok := sc_read_stats_row(t, db_path, real_giant)
	if testing.expect(t, ok, "oversized transcript must record session_stats row") {
		testing.expect_value(t, row.harness, "pi")
		testing.expect_value(t, row.project_root, real_repo)
		testing.expect_value(t, row.model, "qwen3.5-35b")
		testing.expect_value(t, row.tool_calls, 5)
		testing.expect_value(t, row.max_err_streak, 2)
		testing.expect_value(t, row.max_identical_call_streak, 2)
	}
}

@(test)
session_stats_giant_tool_result_preserves_identical_call_streak :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-big-res-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	pi_d := fmt.tprintf("%s/pi", root)
	pi_sess := fmt.tprintf("%s/sessions/bigres", pi_d)
	repo_d := fmt.tprintf("%s/repo-bigres", root)
	os.make_directory_all(data_d)
	os.make_directory_all(pi_sess)
	os.make_directory_all(repo_d)

	old_home := home_root
	old_data_env, had_data := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_pi_env, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_cl_env, had_cl := os.lookup_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_cx_env, had_cx := os.lookup_env("CODEX_HOME", context.temp_allocator)
	defer {
		memory_sync_reset()
		home_root = old_home
		if had_data do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi_env)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if had_cl do os.set_env("CLAUDE_CONFIG_DIR", old_cl_env)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if had_cx do os.set_env("CODEX_HOME", old_cx_env)
		else do os.unset_env("CODEX_HOME")
		_ = os.remove_all(root)
	}

	home_root = data_d
	os.set_env("DECKHAND_DATA_DIR", data_d)
	os.set_env("PI_CODING_AGENT_DIR", pi_d)
	os.set_env("CLAUDE_CONFIG_DIR", fmt.tprintf("%s/no-claude", root))
	os.set_env("CODEX_HOME", fmt.tprintf("%s/no-codex", root))

	// 3 identical tool calls each followed by a >64 KiB (CLAUDE_DISK_CHUNK) toolResult line.
	// Overflowing a single giant result line (is_gap=false) must NOT break max_identical_call_streak!
	big_out := strings.repeat("Z", CLAUDE_DISK_CHUNK + 256, context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"type":"session","id":"bigres-1","cwd":%q}}` + "\n", repo_d)
	for i in 1 ..= 3 {
		fmt.sbprintf(&b, `{{"type":"message","message":{{"role":"assistant","content":[{{"type":"toolCall","id":"b%d","name":"bash","arguments":{{"command":"cat huge.log"}}}}]}}}}` + "\n", i)
		fmt.sbprintf(&b, `{{"type":"message","message":{{"role":"toolResult","toolCallId":"b%d","toolName":"bash","isError":false,"content":[{{"type":"text","text":%q}}]}}}}` + "\n", i, big_out)
	}

	tr_path := fmt.tprintf("%s/2026-11-30T13-00-00Z_bigres.jsonl", pi_sess)
	sc_test_write(tr_path, strings.to_string(b))
	real_tr := fs_real(tr_path)

	job := memory_sync_job_make(full = true)
	defer memory_sync_job_free(job)
	_, serr := memory_sync_run_job(job)
	if !testing.expectf(t, serr == "", "sync failed: %s", serr) do return

	row, ok := sc_read_stats_row(t, memory_db_path(context.temp_allocator), real_tr)
	if testing.expect(t, ok, "session with >64 KiB tool results must record session_stats") {
		testing.expect_value(t, row.tool_calls, 3)
		testing.expect_value(t, row.max_identical_call_streak, 3)
	}
}

@(test)
session_clusters_window_function_samples_and_index_plan :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-sc-window-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	os.make_directory_all(data_d)

	old_home_root := home_root
	old_data_dir, had_data_dir := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	memory_sync_reset()
	defer {
		memory_sync_reset()
		home_root = old_home_root
		if had_data_dir do os.set_env("DECKHAND_DATA_DIR", old_data_dir)
		else do os.unset_env("DECKHAND_DATA_DIR")
		_ = os.remove_all(root)
	}
	home_root = data_d
	os.set_env("DECKHAND_DATA_DIR", data_d)

	db_path := memory_db_path(context.temp_allocator)
	db, oerr := memory_open_db(db_path)
	if !testing.expectf(t, oerr == "", "open db: %s", oerr) do return
	defer sq.close(db)

	now := time.time_to_unix(time.now())
	ins :: proc(db: ^sq.DB, path, harness, proj, model, title: string, ts: i64, err_s, ident_s, intr, rep: int) {
		st, _ := sq.prepare_any(db, "INSERT INTO session_stats(source_path, harness, account_id, project_root, model, title, date_ts, tool_calls, max_err_streak, max_identical_call_streak, interrupts, failed_then_succeeded, repeated_prompts, papercut_count) VALUES (?1,?2,'',?3,?4,?5,?6,10,?7,?8,?9,0,?10,0)")
		defer sq.finalize(st)
		sq.bind_text(st, 1, path)
		sq.bind_text(st, 2, harness)
		sq.bind_text(st, 3, proj)
		sq.bind_text(st, 4, model)
		sq.bind_text(st, 5, title)
		sq.bind_int64(st, 6, ts)
		sq.bind_int64(st, 7, i64(err_s))
		sq.bind_int64(st, 8, i64(ident_s))
		sq.bind_int64(st, 9, i64(intr))
		sq.bind_int64(st, 10, i64(rep))
		sq.step(st)
	}

	// Insert 7 sessions for cluster A (pi, /proj/a, qwen) with err_streak >= 3 -> must cap samples at 5 most recent.
	for i in 1 ..= 7 {
		ins(db, fmt.tprintf("/p/a%d.jsonl", i), "pi", "/proj/a", "qwen3.5", fmt.tprintf("Session A%d", i), now - i64(8 - i) * 3600, 3 + i, 0, 0, 0)
	}
	// Insert 3 sessions for cluster B (pi, /proj/b, claude-haiku) with interrupts >= 2.
	for i in 1 ..= 3 {
		ins(db, fmt.tprintf("/p/b%d.jsonl", i), "pi", "/proj/b", "claude-haiku", fmt.tprintf("Session B%d", i), now - i64(4 - i) * 1800, 0, 0, 2 + i, 0)
	}

	sc := Memory_Scope{all_accounts = true, allow_pi = true}
	clusters, qerr := session_clusters_query(db, 30, 2, sc, now, context.temp_allocator)
	if !testing.expectf(t, qerr == "", "session_clusters_query failed: %s", qerr) do return
	testing.expect_value(t, len(clusters), 2)
	if len(clusters) == 2 {
		// Cluster 0: err_streak on /proj/a (support=7, max=10, 5 most recent samples A7..A3)
		testing.expect_value(t, clusters[0].cause, "err_streak")
		testing.expect_value(t, clusters[0].support_count, 7)
		testing.expect_value(t, clusters[0].max_value, 10)
		testing.expect_value(t, len(clusters[0].sample_sessions), 5)
		if len(clusters[0].sample_sessions) == 5 {
			testing.expect_value(t, clusters[0].sample_sessions[0].title, "Session A7")
			testing.expect_value(t, clusters[0].sample_sessions[4].title, "Session A3")
			testing.expect(t, strings.has_prefix(clusters[0].sample_sessions[0].session_id, "sess_"), clusters[0].sample_sessions[0].session_id)
		}
		// Cluster 1: interrupts on /proj/b (support=3, max=5, 3 samples B3..B1)
		testing.expect_value(t, clusters[1].cause, "interrupts")
		testing.expect_value(t, clusters[1].support_count, 3)
		testing.expect_value(t, len(clusters[1].sample_sessions), 3)
		if len(clusters[1].sample_sessions) == 3 {
			testing.expect_value(t, clusters[1].sample_sessions[0].title, "Session B3")
			testing.expect_value(t, clusters[1].sample_sessions[2].title, "Session B1")
		}
	}

	// Verify EXPLAIN QUERY PLAN uses idx_session_stats_date_harness!
	plan_st, perr := sq.prepare(db, `
		EXPLAIN QUERY PLAN
		SELECT harness, project_root, model, COUNT(*) AS cnt, MAX(max_err_streak) AS max_v
		FROM session_stats
		WHERE date_ts >= ?1 AND max_err_streak >= ?2
		GROUP BY harness, project_root, model
	`)
	if testing.expectf(t, perr == "" && plan_st != nil, "explain prepare: %s", perr) {
		defer sq.finalize(plan_st)
		sq.bind_int64(plan_st, 1, now - 30 * 86400)
		sq.bind_int64(plan_st, 2, 3)
		used_idx := false
		plan_lines := strings.builder_make(context.temp_allocator)
		for sq.step(plan_st) == sq.ROW {
			detail := sq.column_text(plan_st, 3)
			strings.write_string(&plan_lines, detail)
			strings.write_byte(&plan_lines, '\n')
			if strings.contains(detail, "idx_session_stats_date_harness") {
				used_idx = true
			}
		}
		testing.expectf(t, used_idx, "expected EXPLAIN QUERY PLAN to use idx_session_stats_date_harness, got:\n%s", strings.to_string(plan_lines))
	}
}
