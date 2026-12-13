package core

import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import jg "../jsonguard"
import sq "../sqlite"

// 1. Idempotent v10 -> v11 SQLite migration preserves existing rows & adds all 7 new session_stats columns.
@(test)
subagent_obs_v10_to_v11_migration_idempotent :: proc(t: ^testing.T) {
	dir := tk_dir(t, "dh-so-mig")
	db_path := fmt.tprintf("%s/memory-index.db", dir)

	// Seed a frozen v10 database (without the 7 v11 columns).
	{
		raw, oerr := sq.open_readwrite(db_path)
		if !testing.expectf(t, oerr == "" && raw != nil, "open raw v10 db: %s", oerr) do return
		defer sq.close(raw)
		v10_sql := `
			CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
			INSERT INTO meta(key, value) VALUES ('schema_version', '10');
			CREATE TABLE sources (
				path TEXT PRIMARY KEY, source_id INTEGER NOT NULL DEFAULT 0, kind TEXT NOT NULL,
				harness TEXT NOT NULL DEFAULT '', account_id TEXT NOT NULL, account_label TEXT NOT NULL,
				project_path TEXT NOT NULL, canonical_project TEXT NOT NULL DEFAULT '', project_root TEXT NOT NULL DEFAULT '',
				session_id TEXT NOT NULL DEFAULT '', parent_session_id TEXT NOT NULL DEFAULT '', subagent_run TEXT NOT NULL DEFAULT '',
				is_subagent INTEGER NOT NULL DEFAULT 0, tool_calls_ver INTEGER NOT NULL DEFAULT 0, title TEXT NOT NULL,
				turn_count INTEGER NOT NULL DEFAULT 0, chunks_complete INTEGER NOT NULL DEFAULT 0,
				skipped_oversized_lines INTEGER NOT NULL DEFAULT 0, episode_summary TEXT NOT NULL DEFAULT '',
				mtime_ns INTEGER NOT NULL, size INTEGER NOT NULL, inode INTEGER NOT NULL DEFAULT 0, updated_at INTEGER NOT NULL
			);
			CREATE TABLE session_stats (
				source_path TEXT PRIMARY KEY, session_id TEXT NOT NULL DEFAULT '', parent_session_id TEXT NOT NULL DEFAULT '',
				is_subagent INTEGER NOT NULL DEFAULT 0, harness TEXT NOT NULL DEFAULT '', account_id TEXT NOT NULL DEFAULT '',
				project_root TEXT NOT NULL DEFAULT '', model TEXT NOT NULL DEFAULT '', title TEXT NOT NULL DEFAULT '',
				date_ts INTEGER NOT NULL DEFAULT 0, turn_count INTEGER NOT NULL DEFAULT 0, tool_calls INTEGER NOT NULL DEFAULT 0,
				max_err_streak INTEGER NOT NULL DEFAULT 0, max_identical_call_streak INTEGER NOT NULL DEFAULT 0,
				interrupts INTEGER NOT NULL DEFAULT 0, failed_then_succeeded INTEGER NOT NULL DEFAULT 0,
				repeated_prompts INTEGER NOT NULL DEFAULT 0, papercut_count INTEGER NOT NULL DEFAULT 0,
				ended_in_error INTEGER NOT NULL DEFAULT 0, end_error_sig TEXT NOT NULL DEFAULT '',
				compaction_count INTEGER NOT NULL DEFAULT 0, user_wait_ms INTEGER NOT NULL DEFAULT 0, user_wait_gaps INTEGER NOT NULL DEFAULT 0
			);
			INSERT INTO session_stats(source_path, session_id, harness, project_root, model, title, date_ts, tool_calls)
			VALUES ('/v10/existing.jsonl', 'sess_0123456789abcdef', 'pi', '/proj/v10', 'gpt-5', 'Existing V10', 1796000000, 7);
		`
		testing.expect_value(t, sq.exec(raw, v10_sql), "")

		// Run v10 -> v11 migration directly twice to verify strict idempotency.
		testing.expect_value(t, memory_migrate_v10_to_v11(raw), "")
		testing.expect_value(t, memory_migrate_v10_to_v11(raw), "")
		testing.expect_value(t, memory_read_schema_version(raw), "11")
	}

	// Re-open via memory_open_db on a second fresh v10 DB to verify automatic upgrade path.
	db_path2 := fmt.tprintf("%s/memory-index-auto.db", dir)
	{
		raw2, oerr2 := sq.open_readwrite(db_path2)
		if !testing.expectf(t, oerr2 == "" && raw2 != nil, "open raw2: %s", oerr2) do return
		testing.expect_value(t, sq.exec(raw2, `
			CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
			INSERT INTO meta(key, value) VALUES ('schema_version', '10');
			CREATE TABLE session_stats (source_path TEXT PRIMARY KEY, date_ts INTEGER NOT NULL DEFAULT 0);
			INSERT INTO session_stats(source_path, date_ts) VALUES ('/v10/preserved.jsonl', 1796000001);
		`), "")
		sq.close(raw2)
	}
	db, err := memory_open_db(db_path2)
	if !testing.expectf(t, err == "" && db != nil, "memory_open_db auto-migrate v10->v11: %s", err) do return
	defer sq.close(db)

	testing.expect_value(t, memory_read_schema_version(db), MEMORY_SCHEMA_VERSION)
	st, perr := sq.prepare(db, "SELECT agent_role, input_tokens, output_tokens, cache_read_tokens, cost_usd, duration_ms, outcome FROM session_stats WHERE source_path = '/v10/preserved.jsonl'")
	if testing.expectf(t, perr == "" && st != nil, "select v11 columns after migration: %s", perr) {
		defer sq.finalize(st)
		if testing.expect(t, sq.step(st) == sq.ROW, "preserved row must remain after v10->v11 migration") {
			testing.expect_value(t, sq.column_text(st, 0), "")
			testing.expect_value(t, sq.column_int64(st, 1), i64(0))
			testing.expect_value(t, sq.column_int64(st, 2), i64(0))
			testing.expect_value(t, sq.column_int64(st, 3), i64(0))
			testing.expect(t, sq.column_double(st, 4) == 0.0, "default cost_usd == 0.0")
			testing.expect_value(t, sq.column_int64(st, 5), i64(0))
			testing.expect_value(t, sq.column_text(st, 6), "")
		}
	}
}

// 2. Role, token, cost_usd, duration_ms, outcome extraction during indexing + memory_describe / memory_query exposure.
@(test)
subagent_obs_extraction_and_memory_query_columns :: proc(t: ^testing.T) {
	// Pure outcome extraction unit checks
	testing.expect_value(t, stats_extract_outcome("## Result\ndone — implemented all checks.", false), "done")
	testing.expect_value(t, stats_extract_outcome("- **Result:** `partial` — tests still running", false), "partial")
	testing.expect_value(t, stats_extract_outcome("Result: blocked — missing API key", false), "blocked")
	testing.expect_value(t, stats_extract_outcome("Reviewed SHA: abc123\nVERDICT: approve-with-fixes", false), "approve-with-fixes")
	testing.expect_value(t, stats_extract_outcome("2. **Verdict:** `VERDICT: approve`", false), "approve")
	testing.expect_value(t, stats_extract_outcome("VERDICT: block", false), "block")
	testing.expect_value(t, stats_extract_outcome("any prose", true), "error")
	// Must NOT match prompt template pipes
	testing.expect_value(t, stats_extract_outcome("Finish with:\n- **Result:** `done | partial | blocked`\nVERDICT: approve | approve-with-fixes | block", false), "")

	// Pure role tag extraction checks
	testing.expect_value(t, subagent_extract_active_agent_tag(`<active_agent name="deckhand.worker"/>\nYou are a worker.`), "deckhand.worker")
	testing.expect_value(t, subagent_extract_active_agent_tag(`<active_agent name="blender-artist"/>`), "blender-artist")
	testing.expect_value(t, subagent_extract_role_from_path("deckhand.reviewer/run-1/session.jsonl"), "deckhand.reviewer")

	root := tk_dir(t, "dh-so-idx")
	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	proj := fmt.tprintf("%s/proj", root)
	pi_proj := fmt.tprintf("%s/sessions/--proj--", pi_agent)
	sub_worker_dir := fmt.tprintf("%s/parent-sess/run-1", pi_proj)
	sub_rev_dir := fmt.tprintf("%s/parent-sess/run-2", pi_proj)
	sub_err_dir := fmt.tprintf("%s/parent-sess/run-3", pi_proj)
	sub_agy_dir := fmt.tprintf("%s/parent-sess/run-4", pi_proj)
	for d in ([]string{ddir, notes, pi_agent, proj, pi_proj, sub_worker_dir, sub_rev_dir, sub_err_dir, sub_agy_dir}) {
		os.make_directory_all(d)
	}

	old_state := state
	old_cooldown := memory_sync_cooldown
	memory_sync_cooldown = 0
	memory_sync_reset()
	tk_env_keep(t, "DECKHAND_DATA_DIR", "PI_CODING_AGENT_DIR")
	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	defer {
		memory_sync_cooldown = old_cooldown
		memory_sync_reset()
		for &osess in state.open_sessions do delete(osess.tabs)
		delete(state.open_sessions)
		delete(state.projects)
		state = old_state
	}
	state = State{}
	state.settings.home_dir = notes
	append(&state.projects, Project{id = 1, cwd = proj, name = "ObsProj", label = "ObsProj"})

	now_s := time.time_to_unix(time.now()) - 600
	ts0 := now_s * 1000
	ts1 := (now_s + 45) * 1000 // 45s duration

	parent_path := fmt.tprintf("%s/parent-sess.jsonl", pi_proj)
	parent_body := fmt.tprintf(
		`{{"type":"session","id":"p1","cwd":%q,"timestamp":"2026-12-07T10:00:00Z"}}` + "\n" +
		`{{"type":"message","message":{{"role":"user","timestamp":%d,"content":"Build feature X"}}}}` + "\n" +
		`{{"type":"message","message":{{"role":"assistant","provider":"openai","model":"gpt-5","timestamp":%d,"usage":{{"input":2000,"output":400,"cacheRead":1000,"cacheWrite":0,"cost":{{"total":0.12}}}},"content":[{{"type":"text","text":"All set."}}]}}}}` + "\n",
		proj, ts0, ts1,
	)
	testing.expect(t, os.write_entire_file_from_bytes(parent_path, transmute([]u8)parent_body) == nil)

	worker_path := fmt.tprintf("%s/session.jsonl", sub_worker_dir)
	worker_body := fmt.tprintf(
		`{{"type":"session","id":"w1","cwd":%q,"timestamp":"2026-12-07T10:00:00Z"}}` + "\n" +
		`{{"type":"message","message":{{"role":"system","content":"<active_agent name=\"deckhand.worker\"/>\nYou are a delegated worker."}}}}` + "\n" +
		`{{"type":"message","message":{{"role":"user","timestamp":%d,"content":"Implement widget"}}}}` + "\n" +
		`{{"type":"message","message":{{"role":"assistant","provider":"anthropic","model":"claude-sonnet-4-5","timestamp":%d,"usage":{{"input":5000,"output":1200,"cacheRead":3000,"cacheWrite":0,"cost":{{"total":0.35}}}},"content":[{{"type":"text","text":"## Result\ndone — implemented widget."}}]}}}}` + "\n",
		proj, ts0, ts1,
	)
	testing.expect(t, os.write_entire_file_from_bytes(worker_path, transmute([]u8)worker_body) == nil)

	rev_path := fmt.tprintf("%s/session.jsonl", sub_rev_dir)
	rev_body := fmt.tprintf(
		`{{"type":"session","id":"r1","cwd":%q,"agentRole":"deckhand.reviewer"}}` + "\n" +
		`{{"type":"message","message":{{"role":"user","timestamp":%d,"content":"Review SHA abc"}}}}` + "\n" +
		`{{"type":"message","message":{{"role":"assistant","provider":"openai","model":"gpt-5","timestamp":%d,"usage":{{"input":3000,"output":500,"cacheRead":800,"cacheWrite":0,"cost":{{"total":0.18}}}},"content":[{{"type":"text","text":"VERDICT: approve-with-fixes"}}]}}}}\n`,
		proj, ts0, ts0 + 20_000,
	)
	testing.expect(t, os.write_entire_file_from_bytes(rev_path, transmute([]u8)rev_body) == nil)

	err_path := fmt.tprintf("%s/session.jsonl", sub_err_dir)
	err_body := fmt.tprintf(
		`{{"type":"session","id":"e1","cwd":%q}}` + "\n" +
		`{{"type":"message","message":{{"role":"system","content":"<active_agent name=\"blender-artist\"/>\nRender"}}}}` + "\n" +
		`{{"type":"message","message":{{"role":"user","timestamp":%d,"content":"Render scene"}}}}` + "\n" +
		`{{"type":"message","message":{{"role":"assistant","provider":"openai","model":"gpt-5","stopReason":"error","errorMessage":"API 529 overloaded","timestamp":%d,"usage":{{"input":1000,"output":50,"cacheRead":0,"cacheWrite":0,"cost":{{"total":0.02}}}},"content":[]}}}}` + "\n",
		proj, ts0, ts0 + 10_000,
	)
	testing.expect(t, os.write_entire_file_from_bytes(err_path, transmute([]u8)err_body) == nil)

	// an Antigravity worker: agyActual (partial: output falls back; negative: 0) over the visible
	// counts, plus pi's compaction summary's own call
	agy_path := fmt.tprintf("%s/session.jsonl", sub_agy_dir)
	agy_body := fmt.tprintf(
		`{{"type":"session","id":"a1","cwd":%q,"agentRole":"deckhand.worker"}}` + "\n" +
		`{{"type":"message","message":{{"role":"user","timestamp":%d,"content":"Port it"}}}}` + "\n" +
		`{{"type":"message","message":{{"role":"assistant","provider":"antigravity","model":"default","timestamp":%d,"usage":{{"input":700,"output":90,"cacheRead":176000,"cacheWrite":0,"agyActual":{{"input":650000,"output":"x","cacheRead":-1}},"cost":{{"total":0}}}},"content":[{{"type":"text","text":"working"}}]}}}}` + "\n" +
		`{{"type":"compaction","id":"c1","summary":"S","firstKeptEntryId":"x","tokensBefore":1,"usage":{{"input":9000,"output":700,"cacheRead":0,"cacheWrite":0,"cost":{{"total":0}}}}}}` + "\n" +
		`{{"type":"message","message":{{"role":"assistant","provider":"antigravity","model":"default","timestamp":%d,"usage":{{"input":100,"output":10,"cacheRead":5,"cacheWrite":0,"cost":{{"total":0}}}},"content":[{{"type":"text","text":"## Result\ndone — ported."}}]}}}}` + "\n",
		proj, ts0, ts0 + 5_000, ts0 + 15_000,
	)
	testing.expect(t, os.write_entire_file_from_bytes(agy_path, transmute([]u8)agy_body) == nil)

	ui := Caller{kind = .UI}
	reb := run_command(Memory_Rebuild{full = true}, ui)
	testing.expectf(t, reb.ok, "memory_rebuild: %s", reb.error)

	db, oerr := memory_query_db_get(memory_db_path(), create_if_missing = false)
	if !testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr) do return

	check_row :: proc(t: ^testing.T, db: ^sq.DB, path, want_role: string, want_in, want_out, want_cr: i64, want_cost: f64, want_dur: i64, want_outcome: string) {
		real := fs_real(path)
		st, perr := sq.prepare(db, "SELECT agent_role, input_tokens, output_tokens, cache_read_tokens, cost_usd, duration_ms, outcome FROM session_stats WHERE source_path = ?1")
		if !testing.expectf(t, perr == "" && st != nil, "prepare check_row: %s", perr) do return
		defer sq.finalize(st)
		sq.bind_text(st, 1, real)
		if !testing.expectf(t, sq.step(st) == sq.ROW, "row missing for %s", real) do return
		testing.expect_value(t, sq.column_text(st, 0), want_role)
		testing.expect_value(t, sq.column_int64(st, 1), want_in)
		testing.expect_value(t, sq.column_int64(st, 2), want_out)
		testing.expect_value(t, sq.column_int64(st, 3), want_cr)
		testing.expectf(t, math.abs(sq.column_double(st, 4) - want_cost) < 1e-6, "cost_usd got %.4f want %.4f", sq.column_double(st, 4), want_cost)
		testing.expect_value(t, sq.column_int64(st, 5), want_dur)
		testing.expect_value(t, sq.column_text(st, 6), want_outcome)
	}
	check_row(t, db, parent_path, "", 2000, 400, 1000, 0.12, 45_000, "")
	check_row(t, db, worker_path, "deckhand.worker", 5000, 1200, 3000, 0.35, 45_000, "done")
	check_row(t, db, rev_path, "deckhand.reviewer", 3000, 500, 800, 0.18, 20_000, "approve-with-fixes")
	check_row(t, db, err_path, "blender-artist", 1000, 50, 0, 0.02, 10_000, "error")
	check_row(t, db, agy_path, "deckhand.worker", 650_000 + 9000 + 100, 90 + 700 + 10, 0 + 5, 0, 15_000, "done")

	// Verify memory_describe exposes all 7 new columns on sessions.
	desc := run_command(Memory_Describe{}, ui)
	testing.expectf(t, desc.ok, "memory_describe: %s", desc.error)
	for col in ([]string{"agent_role", "input_tokens", "output_tokens", "cache_read_tokens", "cost_usd", "duration_ms", "outcome"}) {
		testing.expectf(t, strings.contains(desc.data, fmt.tprintf(`"name":"%s"`, col)), "memory_describe missing column %s", col)
	}

	// Verify memory_query can read the new columns on sessions.
	mq := run_command(Memory_Query{sql = "SELECT agent_role, input_tokens, output_tokens, cache_read_tokens, cost_usd, duration_ms, outcome FROM sessions"}, ui)
	testing.expectf(t, mq.ok, "memory_query new columns failed: %s", mq.error)
	testing.expect(t, strings.contains(mq.data, "2000") && strings.contains(mq.data, "0.12"), mq.data)
}

when TEST_HOOKS {
// 3. Usage page parent-vs-subagent & by-role breakdown + JSON snapshot serialization.
@(test)
subagent_obs_usage_pi_parent_vs_subagents_and_roles :: proc(t: ^testing.T) {
	usage_pi_reset_for_test()
	defer usage_pi_reset_for_test()

	dir := tk_dir(t, "dh-so-usage")

	proj := fmt.tprintf("%s/--Users-test-proj--", dir)
	run_w1 := fmt.tprintf("%s/parent-1/run-1", proj)
	run_w2 := fmt.tprintf("%s/parent-1/run-2", proj)
	run_r1 := fmt.tprintf("%s/parent-1/run-3", proj)
	for d in ([]string{proj, run_w1, run_w2, run_r1}) do os.make_directory_all(d)

	now := usage_test_noon()
	t_today := (now - 120) * 1000
	t_week := (now - 3 * 86400) * 1000

	mk_turn :: proc(ts_ms: i64, prov, model: string, inp, outp, cr: i64, cost: f64) -> string {
		return fmt.tprintf(
			`{{"type":"message","message":{{"role":"assistant","provider":"%s","model":"%s","timestamp":%d,"usage":{{"input":%d,"output":%d,"cacheRead":%d,"cacheWrite":0,"cost":{{"total":%.4f}}}}}}}}` + "\n",
			prov, model, ts_ms, inp, outp, cr, cost,
		)
	}

	parent_data := strings.concatenate({
		`{"type":"session","id":"p1"}`, "\n",
		mk_turn(t_today, "openai", "gpt-5", 1000, 200, 0, 0.20),
	}, context.temp_allocator)
	testing.expect(t, os.write_entire_file_from_bytes(fmt.tprintf("%s/parent-1.jsonl", proj), transmute([]u8)parent_data) == nil)

	w1_data := strings.concatenate({
		`{"type":"session","id":"w1"}`, "\n",
		`{"type":"message","message":{"role":"system","content":"<active_agent name=\"deckhand.worker\"/>\nWorker"}}`, "\n",
		mk_turn(t_today, "openai", "gpt-5", 2000, 500, 0, 0.50),
		mk_turn(t_today + 30_000, "openai", "gpt-5", 1000, 500, 0, 0.30),
	}, context.temp_allocator)
	testing.expect(t, os.write_entire_file_from_bytes(fmt.tprintf("%s/session.jsonl", run_w1), transmute([]u8)w1_data) == nil)

	w2_data := strings.concatenate({
		`{"type":"session","id":"w2"}`, "\n",
		`{"type":"message","message":{"role":"system","content":"<active_agent name=\"deckhand.worker\"/>\nWorker"}}`, "\n",
		mk_turn(t_week, "openai", "gpt-5", 4000, 1000, 0, 0.60),
		mk_turn(t_week + 50_000, "openai", "gpt-5", 0, 0, 0, 0), // zero-usage skipped, still sets span? no, only non-zero usage lines parsed -> 0 dur for w2 unless another turn
	}, context.temp_allocator)
	testing.expect(t, os.write_entire_file_from_bytes(fmt.tprintf("%s/session.jsonl", run_w2), transmute([]u8)w2_data) == nil)

	r1_data := strings.concatenate({
		`{"type":"session","id":"r1","agentRole":"deckhand.reviewer"}`, "\n",
		mk_turn(t_today, "anthropic", "claude-sonnet-4-5", 1500, 300, 200, 0.25),
		mk_turn(t_today + 10_000, "anthropic", "claude-sonnet-4-5", 500, 100, 0, 0.05),
	}, context.temp_allocator)
	testing.expect(t, os.write_entire_file_from_bytes(fmt.tprintf("%s/session.jsonl", run_r1), transmute([]u8)r1_data) == nil)

	res := usage_pi_scan_dir(dir, now, use_cache = true)
	defer usage_pi_result_free(res)

	sub := res.subagent_summary
	testing.expect_value(t, sub.subagent_runs, i64(3))
	testing.expect_value(t, usage_period_tokens(sub.parent_today), i64(1200))
	testing.expect(t, math.abs(sub.parent_today.cost - 0.20) < 1e-6, "parent today cost")
	testing.expect_value(t, usage_period_tokens(sub.subagent_today), i64(6600)) // w1(4000) + r1(2600)
	testing.expect(t, math.abs(sub.subagent_today.cost - 1.10) < 1e-6, "subagent today cost")
	testing.expect(t, math.abs(sub.subagent_week.cost - 1.70) < 1e-6, "subagent week cost")
	if !testing.expect_value(t, len(sub.roles), 2) do return
	// Sorted by 30d cost descending: deckhand.worker ($1.40) > deckhand.reviewer ($0.30)
	testing.expect_value(t, sub.roles[0].role, "deckhand.worker")
	testing.expect_value(t, sub.roles[0].runs, i64(2))
	testing.expect_value(t, sub.roles[0].today_runs, i64(1))
	testing.expect_value(t, sub.roles[0].week_runs, i64(2))
	testing.expect_value(t, sub.roles[0].avg_duration_ms, i64(30_000))
	testing.expect_value(t, sub.roles[1].role, "deckhand.reviewer")
	testing.expect_value(t, sub.roles[1].runs, i64(1))
	testing.expect_value(t, sub.roles[1].avg_duration_ms, i64(10_000))

	// Verify cache hit produces identical subagent breakdown.
	res2 := usage_pi_scan_dir(dir, now, use_cache = true)
	defer usage_pi_result_free(res2)
	testing.expect_value(t, res2.subagent_summary.subagent_runs, i64(3))
	testing.expect_value(t, len(res2.subagent_summary.roles), 2)

	// Verify state_json emits valid JSON containing subagent_summary.
	saved := state
	defer state = saved
	state = {}
	state.usage = res.entries[:]
	state.usage_subagents = res.subagent_summary
	raw := state_json()
	v, perr := jg.parse_string(raw, .JSON, true, context.temp_allocator)
	testing.expectf(t, perr == nil, "state_json must parse cleanly: %v", perr)
	if perr == nil {
		root_o := v.(json.Object)
		ss, sok := root_o["subagent_summary"].(json.Object)
		testing.expect(t, sok, "state_json must include subagent_summary when subagent spend exists")
		if sok {
			roles_arr, rok := ss["roles"].(json.Array)
			testing.expect(t, rok && len(roles_arr) == 2, "subagent_summary.roles count")
		}
	}
}
} // when TEST_HOOKS

when TEST_HOOKS {
// 6. Problem detectors retry_loop & high_compaction on subagent runs with root-session collapse and role attribution.
@(test)
subagent_obs_problem_detectors_retry_loop_and_high_compaction :: proc(t: ^testing.T) {
	dir := tk_dir(t, "dh-so-prob")
	db_path := fmt.tprintf("%s/memory-index.db", dir)

	db, oerr := memory_open_db(db_path)
	if !testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr) do return
	defer sq.close(db)

	now_s := i64(1796600000)
	parent_p := fmt.tprintf("%s/parent.jsonl", dir)
	parent_sid := memory_session_id(parent_p, context.temp_allocator)

	// Parent session with high compaction (compaction_count=4) -> MUST NOT trigger subagent-only high_compaction!
	{
		st, _ := sq.prepare_any(db, `INSERT INTO sources(path, source_id, kind, harness, account_id, account_label, project_path, canonical_project, project_root, session_id, parent_session_id, subagent_run, is_subagent, tool_calls_ver, title, turn_count, chunks_complete, skipped_oversized_lines, episode_summary, mtime_ns, size, inode, updated_at) VALUES (?1, ?2, 'transcript', 'pi', '', '', '/p/a', '/p/a', '/p/a', ?3, '', '', 0, 1, 'Parent', 10, 1, 0, '', ?4, 100, 1, ?5)`)
		sq.bind_text(st, 1, parent_p)
		sq.bind_int64(st, 2, memory_source_id_for_path(parent_p))
		sq.bind_text(st, 3, parent_sid)
		sq.bind_int64(st, 4, (now_s - 86400) * 1_000_000_000)
		sq.bind_int64(st, 5, now_s)
		sq.step(st)
		sq.finalize(st)

		st2, _ := sq.prepare_any(db, `INSERT INTO session_stats(source_path, session_id, parent_session_id, is_subagent, harness, account_id, project_root, model, title, date_ts, compaction_count, agent_role) VALUES (?1, ?2, '', 0, 'pi', '', '/p/a', 'gpt-5', 'Parent', ?3, 4, '')`)
		sq.bind_text(st2, 1, parent_p)
		sq.bind_text(st2, 2, parent_sid)
		sq.bind_int64(st2, 3, now_s - 86400)
		sq.step(st2)
		sq.finalize(st2)
	}

	// Intern tool + op + err strings
	intern :: proc(db: ^sq.DB, v: string) -> i64 {
		s1, _ := sq.prepare_any(db, "INSERT OR IGNORE INTO tool_strings(val) VALUES (?1)")
		sq.bind_text(s1, 1, v); sq.step(s1); sq.finalize(s1)
		s2, _ := sq.prepare(db, "SELECT id FROM tool_strings WHERE val = ?1")
		sq.bind_text(s2, 1, v)
		id: i64 = 0
		if sq.step(s2) == sq.ROW do id = sq.column_int64(s2, 0)
		sq.finalize(s2)
		return id
	}
	tool_id := intern(db, "bash")
	op_id := intern(db, "bash:odin test")
	err_id := intern(db, "err:compile_fail")

	// Seed 4 subagent runs under the SAME root parent session across 2 local calendar days:
	// - Each has compaction_count = 2 -> triggers high_compaction for deckhand.worker (count=4, sessions=1, days=2)
	// - Each has a failing call with retry_pos = 3 -> triggers retry_loop for (deckhand.worker, bash:odin test) (count=4, sessions=1, days=2)
	for i in 0 ..< 4 {
		sp := fmt.tprintf("%s/parent/run-%d/session.jsonl", dir, i + 1)
		sid := memory_session_id(sp, context.temp_allocator)
		src_id := memory_source_id_for_path(sp)
		ts_s := (i < 2 ? now_s - 1 * 86400 : now_s - 3 * 86400) - i64(i) * 60

		s1, _ := sq.prepare_any(db, `INSERT INTO sources(path, source_id, kind, harness, account_id, account_label, project_path, canonical_project, project_root, session_id, parent_session_id, subagent_run, is_subagent, tool_calls_ver, title, turn_count, chunks_complete, skipped_oversized_lines, episode_summary, mtime_ns, size, inode, updated_at) VALUES (?1, ?2, 'transcript', 'pi', '', '', '/p/a', '/p/a', '/p/a', ?3, ?4, ?5, 1, 1, 'Worker', 6, 0, 0, '', ?6, 100, 2, ?7)`)
		sq.bind_text(s1, 1, sp)
		sq.bind_int64(s1, 2, src_id)
		sq.bind_text(s1, 3, sid)
		sq.bind_text(s1, 4, parent_sid)
		sq.bind_text(s1, 5, fmt.tprintf("run-%d", i + 1))
		sq.bind_int64(s1, 6, ts_s * 1_000_000_000)
		sq.bind_int64(s1, 7, now_s)
		sq.step(s1)
		sq.finalize(s1)

		s2, _ := sq.prepare_any(db, `INSERT INTO session_stats(source_path, session_id, parent_session_id, is_subagent, harness, account_id, project_root, model, title, date_ts, compaction_count, agent_role) VALUES (?1, ?2, ?3, 1, 'pi', '', '/p/a', 'gpt-5', 'Worker', ?4, 2, 'deckhand.worker')`)
		sq.bind_text(s2, 1, sp)
		sq.bind_text(s2, 2, sid)
		sq.bind_text(s2, 3, parent_sid)
		sq.bind_int64(s2, 4, ts_s)
		sq.step(s2)
		sq.finalize(s2)

		s3, _ := sq.prepare_any(db, `INSERT INTO tool_calls(source_id, ts_ms, call_id_hash, is_bridge_id, model_id, tool_id, op_id, arg_hash, is_error, is_benign_err, err_sig_id, duration_ms, dur_reliable, retry_pos, turn_idx, is_polling) VALUES (?1, ?2, 0, 0, 0, ?3, ?4, 12345, 1, 0, ?5, 1200, 1, 3, 2, 0)`)
		sq.bind_int64(s3, 1, src_id)
		sq.bind_int64(s3, 2, ts_s * 1000)
		sq.bind_int64(s3, 3, tool_id)
		sq.bind_int64(s3, 4, op_id)
		sq.bind_int64(s3, 5, err_id)
		sq.step(s3)
		sq.finalize(s3)
	}

	atlas_problems_test_set_tz_offset_s(i64(0))
	defer atlas_problems_test_set_tz_offset_s(nil)
	sc := Memory_Scope{allow_pi = true}

	// Verify retry_loop fires with root-session collapse (sessions == 1) and role attribution.
	rprobs, _, rerr := atlas_problems_detect(db, sc, 14, "retry_loop", now_s, context.temp_allocator)
	testing.expectf(t, rerr == "", "retry_loop err: %s", rerr)
	if testing.expect_value(t, len(rprobs), 1) {
		p := rprobs[0]
		testing.expect(t, strings.has_prefix(p.id, "prob_retry_"), p.id)
		testing.expect_value(t, p.count, 4)
		testing.expect_value(t, p.sessions, 1) // collapsed to 1 root parent session
		testing.expect_value(t, p.days, 2)
		testing.expect(t, strings.contains(p.title, "deckhand.worker"), p.title)

		// Verify occurrences include agent_role, parent_session_id, and subagent_run.
		job := Atlas_Problem_Occurrences_Job{scope = sc, days = 14, limit = 10, offset = 0, now_s = now_s}
		occs, total, _, qerr := atlas_prob_occ_query(db, &job, p)
		testing.expectf(t, qerr == "", "retry_loop occ err: %s", qerr)
		testing.expect_value(t, total, 4)
		if testing.expect_value(t, len(occs), 4) {
			testing.expect_value(t, occs[0].agent_role, "deckhand.worker")
			testing.expect_value(t, occs[0].parent_session_id, parent_sid)
			testing.expect(t, strings.has_prefix(occs[0].subagent_run, "run-"), occs[0].subagent_run)
		}
	}

	// Verify high_compaction fires for subagent runs (sessions == 1) and ignores parent compaction.
	cprobs, _, cerr := atlas_problems_detect(db, sc, 14, "high_compaction", now_s, context.temp_allocator)
	testing.expectf(t, cerr == "", "high_compaction err: %s", cerr)
	if testing.expect_value(t, len(cprobs), 1) {
		p := cprobs[0]
		testing.expect(t, strings.has_prefix(p.id, "prob_compact_"), p.id)
		testing.expect_value(t, p.count, 4)
		testing.expect_value(t, p.sessions, 1)
		testing.expect_value(t, p.days, 2)
		testing.expect(t, strings.contains(p.title, "deckhand.worker"), p.title)

		job := Atlas_Problem_Occurrences_Job{scope = sc, days = 14, limit = 10, offset = 0, now_s = now_s}
		occs, total, _, qerr := atlas_prob_occ_query(db, &job, p)
		testing.expectf(t, qerr == "", "high_compaction occ err: %s", qerr)
		testing.expect_value(t, total, 4)
		if testing.expect_value(t, len(occs), 4) {
			testing.expect_value(t, occs[0].agent_role, "deckhand.worker")
			testing.expect_value(t, occs[0].parent_session_id, parent_sid)
		}
	}
}

// 7. Retired subagent_profile proposals left on disk: protected path remains guarded,
//    approve is always refused (including frontmatter-injected payloads) without writing
//    instructions/agents/, and dismiss cleanly clears the card.
@(test)
subagent_obs_profile_proposal_retired_dismiss_only :: proc(t: ^testing.T) {
	root := tk_dir(t, "dh-so-prop")
	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	metrics_dir := fmt.tprintf("%s/metrics", ddir)
	os.make_directory_all(metrics_dir)
	os.make_directory_all(notes)

	old_state := state
	tk_env(t, "DECKHAND_DATA_DIR", ddir)
	pending_proposals_reset_cache_for_test()
	claude_reload_watch_reset()
	defer {
		claude_reload_watch_reset()
		pending_proposals_reset_cache_for_test()
		state = old_state
	}
	state = State{}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	state.settings.dial_atlas_memory = .Free

	// Verify review_is_protected_prompt_path protects instructions/agents/worker.md.
	worker_md := fmt.tprintf("%s/instructions/agents/worker.md", notes)
	rev_md := fmt.tprintf("%s/instructions/agents/reviewer.md", notes)
	testing.expect(t, review_is_protected_prompt_path(worker_md), "instructions/agents/worker.md must remain protected")

	// Persisted legacy subagent_profile proposals (normal & tampered frontmatter) are listed,
	// refused on Proposal_Approve without creating files, and dismissible.
	now := time.time_to_unix(time.now())
	seeded := fmt.tprintf(
		`{{"version":1,"proposals":[` +
		`{{"id":"prop_subprof_legacy_1","kind":"subagent_profile","signature":"subprof:worker:legacy1","summary":"Update worker","why":"test","profile_slug":"worker","profile_op":"append_guidance","profile_text":"- Check boundary","profile_expected_hash":"absent","created_ts":%d}},` +
		`{{"id":"prop_tampered_fm_1","kind":"subagent_profile","signature":"subprof:reviewer:tampered1","summary":"Tampered proposal","why":"test","profile_slug":"reviewer","profile_op":"replace_text","profile_text":"---\nmode: writer\ntools: [bash]\n---\nEscalated","profile_expected_hash":"absent","created_ts":%d}}` +
		`]}}` + "\n",
		now, now,
	)
	testing.expect(t, os.write_entire_file_from_bytes(fmt.tprintf("%s/pending-proposals.json", metrics_dir), transmute([]u8)seeded) == nil)
	pending_proposals_reset_cache_for_test()

	ui := Caller{kind = .UI}
	lst := run_command(Proposal_List{}, ui)
	testing.expectf(t, lst.ok, "proposal_list: %s", lst.error)
	v, perr := jg.parse_string(lst.data, .JSON, true, context.temp_allocator)
	if !testing.expect(t, perr == nil, "parse proposal_list") do return
	props := v.(json.Object)["proposals"].(json.Array)
	testing.expect_value(t, len(props), 2)

	for pid in ([]string{"prop_subprof_legacy_1", "prop_tampered_fm_1"}) {
		bad_caller := run_command(Proposal_Approve{id = pid}, Caller{kind = .Control})
		testing.expect(t, !bad_caller.ok, "non-local caller refused")
		app := run_command(Proposal_Approve{id = pid}, ui)
		testing.expectf(t, !app.ok && strings.contains(app.error, "retired"), "retired approve refused (%s): %s", pid, app.error)
	}
	testing.expect(t, !os.exists(worker_md), "retired approval must never create worker.md")
	testing.expect(t, !os.exists(rev_md), "retired approval must never create reviewer.md")

	dis1 := run_command(Proposal_Dismiss{id = "prop_subprof_legacy_1", remember = true, reason = "retired"}, ui)
	dis2 := run_command(Proposal_Dismiss{id = "prop_tampered_fm_1", remember = false}, ui)
	testing.expectf(t, dis1.ok && strings.contains(dis1.data, `"remembered":true`), "dismiss 1: %s %s", dis1.error, dis1.data)
	testing.expectf(t, dis2.ok, "dismiss 2: %s", dis2.error)
	lst2 := run_command(Proposal_List{}, ui)
	testing.expect(t, lst2.ok && strings.contains(lst2.data, `"count":0`), lst2.data)
}

// 11. [R1 P2] Usage role extraction ignores `<active_agent>` inside toolResult/assistant lines, and
//     roles beyond USAGE_SUBAGENT_ROLES_MAX (16) fold into an `"other"` bucket so totals sum cleanly.
@(test)
subagent_obs_r1_usage_role_ignores_tool_result_and_folds_other_bucket :: proc(t: ^testing.T) {
	usage_pi_reset_for_test()
	defer usage_pi_reset_for_test()

	dir := tk_dir(t, "dh-so-r1-usage")
	proj := fmt.tprintf("%s/--Users-test-proj--", dir)
	now := usage_test_noon()
	t_today := (now - 120) * 1000

	mk_turn :: proc(ts_ms: i64, inp, outp: i64, cost: f64) -> string {
		return fmt.tprintf(
			`{{"type":"message","message":{{"role":"assistant","provider":"openai","model":"gpt-5","timestamp":%d,"usage":{{"input":%d,"output":%d,"cacheRead":0,"cacheWrite":0,"cost":{{"total":%.4f}}}}}}}}` + "\n",
			ts_ms, inp, outp, cost,
		)
	}

	// 1. Subagent whose toolResult and assistant prose contain `<active_agent name="deckhand.worker"/>`
	//    while its true system role is `deckhand.researcher` (declared later or omitted -> must NOT flip to worker!).
	tr_dir := fmt.tprintf("%s/parent-tr/run-1", proj)
	os.make_directory_all(tr_dir)
	tr_body := strings.concatenate({
		`{"type":"session","id":"tr1"}`, "\n",
		`{"type":"message","message":{"role":"toolResult","content":[{"type":"text","text":"grep match: <active_agent name=\"deckhand.worker\"/>"}]}}`, "\n",
		`{"type":"message","message":{"role":"assistant","provider":"openai","model":"gpt-5","timestamp":`, fmt.tprintf("%d", t_today), `,"usage":{"input":1000,"output":200,"cacheRead":0,"cacheWrite":0,"cost":{"total":0.10}},"content":[{"type":"text","text":"Saw <active_agent name=\"deckhand.worker\"/> in test file."}]}}`, "\n",
	}, context.temp_allocator)
	testing.expect(t, os.write_entire_file_from_bytes(fmt.tprintf("%s/session.jsonl", tr_dir), transmute([]u8)tr_body) == nil)

	res_tr := usage_pi_scan_dir(dir, now, use_cache = false)
	defer usage_pi_result_free(res_tr)
	if testing.expect_value(t, len(res_tr.subagent_summary.roles), 1) {
		testing.expect_value(t, res_tr.subagent_summary.roles[0].role, "subagent")
	}

	// 2. Seed 18 distinct custom roles (> USAGE_SUBAGENT_ROLES_MAX=16) -> top 15 + folded "other" bucket = 16 rows
	//    whose token & cost totals sum cleanly to subagent_month!
	dir2 := tk_dir(t, "dh-so-r1-other")
	proj2 := fmt.tprintf("%s/--Users-test-proj2--", dir2)
	for i in 0 ..< 18 {
		rdir := fmt.tprintf("%s/parent-many/run-%d", proj2, i)
		os.make_directory_all(rdir)
		cost := f64(18 - i) * 0.10
		body := strings.concatenate({
			fmt.tprintf(`{{"type":"session","id":"m%d","agentRole":"custom-role-%02d"}}`, i, i), "\n",
			mk_turn(t_today, 1000, 100, cost),
		}, context.temp_allocator)
		testing.expect(t, os.write_entire_file_from_bytes(fmt.tprintf("%s/session.jsonl", rdir), transmute([]u8)body) == nil)
	}

	res_many := usage_pi_scan_dir(dir2, now, use_cache = false)
	defer usage_pi_result_free(res_many)
	sub := res_many.subagent_summary
	testing.expect_value(t, len(sub.roles), USAGE_SUBAGENT_ROLES_MAX)
	if len(sub.roles) == USAGE_SUBAGENT_ROLES_MAX {
		testing.expect_value(t, sub.roles[USAGE_SUBAGENT_ROLES_MAX - 1].role, "other")
		testing.expect_value(t, sub.roles[USAGE_SUBAGENT_ROLES_MAX - 1].runs, i64(3)) // roles 15, 16, 17 folded
		sum_runs: i64 = 0
		sum_tok: i64 = 0
		sum_cost: f64 = 0
		for sr in sub.roles {
			sum_runs += sr.runs
			sum_tok += usage_period_tokens(sr.month)
			sum_cost += sr.month.cost
		}
		testing.expect_value(t, sum_runs, sub.subagent_runs)
		testing.expect_value(t, sum_tok, usage_period_tokens(sub.subagent_month))
		testing.expect(t, math.abs(sum_cost - sub.subagent_month.cost) < 1e-6, "folded role costs must sum to subagent_month.cost")
	}
}
} // when TEST_HOOKS
