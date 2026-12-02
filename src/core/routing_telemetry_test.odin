package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import jg "../jsonguard"
import sq "../sqlite"

@(private = "file")
rt_insert_session :: proc(
	t: ^testing.T,
	db: ^sq.DB,
	path: string,
	harness: string,
	project_root: string,
	model: string,
	ts: i64,
	tool_calls: int,
	max_err_streak: int,
	max_ident_streak: int,
	interrupts: int,
) {
	st, pe := sq.prepare_any(
		db,
		"INSERT INTO session_stats(source_path, harness, account_id, project_root, model, title, date_ts, tool_calls, max_err_streak, max_identical_call_streak, interrupts, failed_then_succeeded, repeated_prompts, papercut_count) VALUES (?1,?2,'',?3,?4,'t',?5,?6,?7,?8,?9,0,0,0)",
	)
	if !testing.expectf(t, pe == "" && st != nil, "prepare insert: %s", pe) do return
	defer sq.finalize(st)
	sq.bind_text(st, 1, path)
	sq.bind_text(st, 2, harness)
	sq.bind_text(st, 3, project_root)
	sq.bind_text(st, 4, model)
	sq.bind_int64(st, 5, ts)
	sq.bind_int64(st, 6, i64(tool_calls))
	sq.bind_int64(st, 7, i64(max_err_streak))
	sq.bind_int64(st, 8, i64(max_ident_streak))
	sq.bind_int64(st, 9, i64(interrupts))
	testing.expect_value(t, sq.step(st), sq.DONE)
}

@(test)
routing_telemetry_filtering_spread_ranking_tiebreak_and_curator_surfacing :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root, err := os.make_directory_temp("", "deckhand-routing-telemetry-*", context.temp_allocator)
	testing.expectf(t, err == nil, "make_directory_temp: %v", err)
	defer os.remove_all(root)

	notes := fmt.tprintf("%s/notes", root)
	data_root := fmt.tprintf("%s/data", root)
	os.make_directory_all(fmt.tprintf("%s/memory", notes))
	os.make_directory_all(data_root)

	old_state := state
	old_home := home_root
	old_data_env, had_data_env := os.lookup_env("DECKHAND_DATA_DIR", runtime.heap_allocator())
	defer {
		memory_sync_reset()
		ledger_reset()
		exposure_log_reset("")
		atlas_north_star_cache_reset()
		home_root = old_home
		state = old_state
		if had_data_env {
			os.set_env("DECKHAND_DATA_DIR", old_data_env)
			delete(old_data_env, runtime.heap_allocator())
		} else {
			os.unset_env("DECKHAND_DATA_DIR")
		}
	}

	os.set_env("DECKHAND_DATA_DIR", data_root)
	home_root = data_root
	memory_sync_reset()
	ledger_reset(data_root)
	exposure_log_reset("")
	atlas_north_star_cache_reset()
	state = State{}
	state.settings.home_dir = notes

	now := time.now()._nsec / 1_000_000_000

	db, oerr := memory_open_db(memory_db_path())
	if !testing.expectf(t, oerr == "", "open db: %s", oerr) do return

	seq := 0
	next_path :: proc(seq: ^int) -> string {
		seq^ += 1
		return fmt.tprintf("/tmp/rt-sess-%d.jsonl", seq^)
	}

	// 1. Project "deckhand" (/private/workspace/deckhand):
	//    - Cell A: claude / claude-sonnet-4-6 -> 24 sessions, 2 bad (1 err_streak=3, 1 interrupts=2),
	//      3 retry (max_identical_call_streak=2), 10 tool_calls each -> bad_rate = 2/24 (~8.33%)
	//    - Cell B: pi / gpt-5 -> 18 sessions, 7 bad (5 err_streak=4, 2 interrupts=3), 20 tool_calls each
	//      -> bad_rate = 7/18 (~38.89%), spread = 0.3056 (>= 0.12), z = 2.388 (>= 1.96)
	//    - Excluded cell (< 10 sessions): codex / o4-mini -> 9 sessions, ALL bad (100% bad_rate!)
	//      MUST be ignored due to min_sessions=10 floor!
	//    - Excluded cell (<synthetic> model): claude / <synthetic> -> 15 sessions, ALL bad
	//      MUST be ignored!
	//    - Excluded cell (empty model): pi / "" -> 12 sessions, ALL bad
	//      MUST be ignored!
	//    - Excluded rows (older than 60d): pi / claude-sonnet-4-6 -> 12 sessions at now - 75d, ALL bad
	//      MUST be ignored!
	for i in 0 ..< 24 {
		err_s := i == 0 ? 3 : 0
		intr := i == 1 ? 2 : 0
		retry_s := i < 3 ? 2 : 0
		rt_insert_session(t, db, next_path(&seq), "claude", "/private/workspace/deckhand", "claude-sonnet-4-6", now - i64(i + 1) * 3600, 10, err_s, retry_s, intr)
	}
	for i in 0 ..< 18 {
		err_s := i < 5 ? 4 : 0
		intr := (i >= 5 && i < 7) ? 3 : 0
		rt_insert_session(t, db, next_path(&seq), "pi", "/private/workspace/deckhand", "gpt-5", now - i64(i + 1) * 3600, 20, err_s, 0, intr)
	}
	for i in 0 ..< 9 {
		rt_insert_session(t, db, next_path(&seq), "codex", "/private/workspace/deckhand", "o4-mini", now - i64(i + 1) * 3600, 5, 5, 4, 3)
	}
	for i in 0 ..< 15 {
		rt_insert_session(t, db, next_path(&seq), "claude", "/private/workspace/deckhand", "<synthetic>", now - i64(i + 1) * 3600, 5, 5, 4, 3)
	}
	for i in 0 ..< 12 {
		rt_insert_session(t, db, next_path(&seq), "pi", "/private/workspace/deckhand", "", now - i64(i + 1) * 3600, 5, 5, 4, 3)
	}
	for i in 0 ..< 12 {
		rt_insert_session(t, db, next_path(&seq), "pi", "/private/workspace/deckhand", "old-model", now - 75 * 86400 - i64(i) * 60, 5, 5, 4, 3)
	}
	// Excluded empty project_root:
	for i in 0 ..< 12 {
		rt_insert_session(t, db, next_path(&seq), "pi", "", "gpt-5", now - i64(i + 1) * 3600, 5, 5, 4, 3)
	}

	// 2. Project "noisy-small-spread" (/private/workspace/noisy-small-spread):
	//    - Cell A: 10 sessions, 1 bad (10%)
	//    - Cell B: 10 sessions, 2 bad (20%) -> spread = 0.10 (< 0.12) -> MUST NOT emit recommendation!
	for i in 0 ..< 10 {
		rt_insert_session(t, db, next_path(&seq), "claude", "/private/workspace/noisy-small-spread", "sonnet", now - i64(i + 1) * 3600, 8, i == 0 ? 3 : 0, 0, 0)
	}
	for i in 0 ..< 10 {
		rt_insert_session(t, db, next_path(&seq), "pi", "/private/workspace/noisy-small-spread", "opus", now - i64(i + 1) * 3600, 8, i < 2 ? 3 : 0, 0, 0)
	}

	// 2b. Project "noisy-low-z" (/private/workspace/noisy-low-z):
	//    - Cell A: 10 sessions, 1 bad (10%)
	//    - Cell B: 12 sessions, 3 bad (25%) -> spread = 0.15 (>= 0.12) and both n >= 10,
	//      but two-proportion z = 0.908 (< 1.96) -> MUST NOT emit recommendation!
	for i in 0 ..< 10 {
		rt_insert_session(t, db, next_path(&seq), "claude", "/private/workspace/noisy-low-z", "sonnet", now - i64(i + 1) * 3600, 8, i == 0 ? 3 : 0, 0, 0)
	}
	for i in 0 ..< 12 {
		rt_insert_session(t, db, next_path(&seq), "pi", "/private/workspace/noisy-low-z", "opus", now - i64(i + 1) * 3600, 8, i < 3 ? 3 : 0, 0, 0)
	}

	// 3. Project "tiebreak-app" (/private/workspace/tiebreak-app):
	//    Test deterministic tie-breaking (sessions DESC, then harness ASC, then model ASC):
	//    - Best tie at 10% bad_rate:
	//        pi/model-a (n=10, 1 bad) vs claude/model-z (n=20, 2 bad) -> claude/model-z wins on sessions DESC!
	//    - Worst tie at 50% bad_rate, same sessions=10:
	//        pi/model-b (n=10, 5 bad) vs codex/model-z (n=10, 5 bad) -> codex/model-z wins on harness ASC!
	//    - Spread = 0.50 - 0.10 = 0.40 (ranks ABOVE deckhand's 0.1944!)
	for i in 0 ..< 10 {
		rt_insert_session(t, db, next_path(&seq), "pi", "/private/workspace/tiebreak-app", "model-a", now - i64(i + 1) * 3600, 12, i == 0 ? 3 : 0, 0, 0)
	}
	for i in 0 ..< 20 {
		rt_insert_session(t, db, next_path(&seq), "claude", "/private/workspace/tiebreak-app", "model-z", now - i64(i + 1) * 3600, 12, i < 2 ? 3 : 0, 0, 0)
	}
	for i in 0 ..< 10 {
		rt_insert_session(t, db, next_path(&seq), "pi", "/private/workspace/tiebreak-app", "model-b", now - i64(i + 1) * 3600, 12, i < 5 ? 3 : 0, 0, 0)
	}
	for i in 0 ..< 10 {
		rt_insert_session(t, db, next_path(&seq), "codex", "/private/workspace/tiebreak-app", "model-z", now - i64(i + 1) * 3600, 12, i < 5 ? 3 : 0, 0, 0)
	}

	sq.close(db)

	ins := routing_query_insights(60, 10, now, context.temp_allocator)
	testing.expect_value(t, ins.window_days, 60)
	testing.expect_value(t, ins.min_sessions, 10)
	// Qualifying cells: deckhand (2) + noisy-small-spread (2) + noisy-low-z (2) + tiebreak-app (4) = 10
	testing.expect_value(t, ins.qualifying_cells, 10)
	// Recommendations: tiebreak-app (spread 0.40, z=2.44) then deckhand (spread 0.3056, z=2.39).
	// Both noisy-small-spread (spread < 0.12) and noisy-low-z (z < 1.96) are excluded!
	if !testing.expect_value(t, len(ins.recommendations), 2) do return

	// Verify rate computation on deckhand claude/claude-sonnet-4-6 cell.
	found_cell := false
	for c in ins.cells {
		if c.project_name == "deckhand" && c.harness == "claude" && c.model == "claude-sonnet-4-6" {
			found_cell = true
			testing.expect_value(t, c.sessions, 24)
			testing.expect(t, math.abs(c.err_streak_rate - 1.0/24.0) < 1e-6, "err_streak_rate")
			testing.expect(t, math.abs(c.retry_rate - 3.0/24.0) < 1e-6, "retry_rate")
			testing.expect(t, math.abs(c.interrupt_rate - 1.0/24.0) < 1e-6, "interrupt_rate")
			testing.expect(t, math.abs(c.bad_rate - 2.0/24.0) < 1e-6, "bad_rate")
			testing.expect(t, math.abs(c.avg_tool_calls - 10.0) < 1e-6, "avg_tool_calls")
		}
	}
	testing.expect(t, found_cell, "expected qualifying deckhand cell")

	// Verify #1 recommendation (tiebreak-app, deterministic tie-breaking).
	r0 := ins.recommendations[0]
	testing.expect_value(t, r0.project_name, "tiebreak-app")
	testing.expect_value(t, r0.best_harness, "claude")
	testing.expect_value(t, r0.best_model, "model-z")
	testing.expect_value(t, r0.best_sessions, 20)
	testing.expect_value(t, r0.worst_harness, "codex")
	testing.expect_value(t, r0.worst_model, "model-z")
	testing.expect_value(t, r0.worst_sessions, 10)
	testing.expect_value(t, r0.summary, "In tiebreak-app: claude/model-z had 10% bad-session rate (n=20) vs codex/model-z 50% (n=10)")

	// Verify #2 recommendation (deckhand) and privacy (no full path).
	r1 := ins.recommendations[1]
	testing.expect_value(t, r1.project_name, "deckhand")
	testing.expect_value(t, r1.best_harness, "claude")
	testing.expect_value(t, r1.best_model, "claude-sonnet-4-6")
	testing.expect_value(t, r1.worst_harness, "pi")
	testing.expect_value(t, r1.worst_model, "gpt-5")
	testing.expect(t, r1.z_score >= ROUTING_MIN_Z_SCORE, "recommendation must have z_score >= 1.96")
	testing.expect_value(t, r1.summary, "In deckhand: claude/claude-sonnet-4-6 had 8% bad-session rate (n=24) vs pi/gpt-5 39% (n=18)")
	testing.expect(t, !strings.contains(r1.summary, "/private/workspace"), "must never emit raw project path")

	// Verify curator_report surfaces both Markdown section and grow-only JSON routing object.
	res := run_command(Curator_Report{apply_archival = false}, Caller{kind = .UI})
	if !testing.expectf(t, res.ok, "curator_report failed: %s", res.error) do return
	v, jerr := jg.parse_string(res.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, jerr == nil, "parse curator_report JSON") do return
	obj := v.(json.Object)

	routing_obj, rok := obj["routing"].(json.Object)
	if !testing.expect(t, rok, "curator_report missing routing JSON object") do return
	testing.expect_value(t, int(routing_obj["window_days"].(json.Integer)), 60)
	testing.expect_value(t, int(routing_obj["min_sessions"].(json.Integer)), 10)
	testing.expect_value(t, int(routing_obj["qualifying_cells"].(json.Integer)), 10)
	recs_arr, aok := routing_obj["recommendations"].(json.Array)
	if !testing.expect(t, aok && len(recs_arr) == 2, "expected 2 recommendations in curator JSON") do return
	rec0_obj := recs_arr[0].(json.Object)
	testing.expect_value(t, string(rec0_obj["project"].(json.String)), "tiebreak-app")
	testing.expect(t, !strings.contains(res.data, "/private/workspace"), "curator JSON must not leak raw project_root paths")

	md := string(obj["report_md"].(json.String))
	testing.expect(t, strings.contains(md, "## Model & Harness Routing Insights"), md)
	testing.expect(t, strings.contains(md, r0.summary), md)
	testing.expect(t, strings.contains(md, r1.summary), md)
	testing.expect(t, !strings.contains(md, "noisy-small-spread"), "sub-0.12 spread project must not appear")
	testing.expect(t, !strings.contains(md, "noisy-low-z"), "sub-1.96 z-score project must not appear")

	// Verify curator-latest.md written to disk also has the section.
	latest_raw, latest_err := os.read_entire_file(fmt.tprintf("%s/memory/curator-latest.md", notes), context.temp_allocator)
	testing.expectf(t, latest_err == nil, "curator-latest.md should exist: %v", latest_err)
	testing.expect(t, strings.contains(string(latest_raw), "## Model & Harness Routing Insights"), "curator-latest.md missing routing section")
}

@(test)
routing_telemetry_caps_recommendations_at_top_8_projects :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root, err := os.make_directory_temp("", "deckhand-routing-cap-*", context.temp_allocator)
	testing.expectf(t, err == nil, "make_directory_temp: %v", err)
	defer os.remove_all(root)

	data_root := fmt.tprintf("%s/data", root)
	os.make_directory_all(data_root)

	old_home := home_root
	old_data_env, had_data_env := os.lookup_env("DECKHAND_DATA_DIR", runtime.heap_allocator())
	defer {
		memory_sync_reset()
		home_root = old_home
		if had_data_env {
			os.set_env("DECKHAND_DATA_DIR", old_data_env)
			delete(old_data_env, runtime.heap_allocator())
		} else {
			os.unset_env("DECKHAND_DATA_DIR")
		}
	}

	os.set_env("DECKHAND_DATA_DIR", data_root)
	home_root = data_root
	memory_sync_reset()

	now := time.now()._nsec / 1_000_000_000
	db, oerr := memory_open_db(memory_db_path())
	if !testing.expectf(t, oerr == "", "open db: %s", oerr) do return

	seq := 0
	// Seed 10 projects with increasing spreads (0.30..0.75, all z >= 2.65 >= 1.96) -> must return top 8 descending.
	for p in 0 ..< 10 {
		proj := fmt.tprintf("/work/proj-%02d", p)
		// Best cell: 0% bad (n=20)
		for i in 0 ..< 20 {
			seq += 1
			rt_insert_session(t, db, fmt.tprintf("/tmp/c-%d.jsonl", seq), "claude", proj, "good", now - i64(i + 1) * 60, 5, 0, 0, 0)
		}
		// Worst cell: (6 + p) / 20 bad -> spreads 0.30..0.75, all z >= 2.65.
		bad_n := 6 + p
		for i in 0 ..< 20 {
			seq += 1
			rt_insert_session(t, db, fmt.tprintf("/tmp/c-%d.jsonl", seq), "pi", proj, "bad", now - i64(i + 1) * 60, 5, i < bad_n ? 3 : 0, 0, 0)
		}
	}
	sq.close(db)

	ins := routing_query_insights(60, 10, now, context.temp_allocator)
	testing.expect_value(t, ins.qualifying_cells, 20)
	if !testing.expect_value(t, len(ins.recommendations), ROUTING_MAX_RECOMMENDATIONS) do return
	testing.expect_value(t, ins.recommendations[0].project_name, "proj-09")
	testing.expect_value(t, ins.recommendations[7].project_name, "proj-02")
}

@(test)
routing_telemetry_disambiguates_colliding_project_basenames :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root, err := os.make_directory_temp("", "deckhand-routing-collide-*", context.temp_allocator)
	testing.expectf(t, err == nil, "make_directory_temp: %v", err)
	defer os.remove_all(root)

	data_root := fmt.tprintf("%s/data", root)
	os.make_directory_all(data_root)

	old_home := home_root
	old_data_env, had_data_env := os.lookup_env("DECKHAND_DATA_DIR", runtime.heap_allocator())
	defer {
		memory_sync_reset()
		home_root = old_home
		if had_data_env {
			os.set_env("DECKHAND_DATA_DIR", old_data_env)
			delete(old_data_env, runtime.heap_allocator())
		} else {
			os.unset_env("DECKHAND_DATA_DIR")
		}
	}

	os.set_env("DECKHAND_DATA_DIR", data_root)
	home_root = data_root
	memory_sync_reset()

	now := time.now()._nsec / 1_000_000_000
	db, oerr := memory_open_db(memory_db_path())
	if !testing.expectf(t, oerr == "", "open db: %s", oerr) do return

	seq := 0
	seed_proj :: proc(t: ^testing.T, db: ^sq.DB, seq: ^int, proj: string, worst_bad: int, now: i64) {
		for i in 0 ..< 20 {
			seq^ += 1
			rt_insert_session(t, db, fmt.tprintf("/tmp/col-%d.jsonl", seq^), "claude", proj, "good", now - i64(i + 1) * 60, 5, 0, 0, 0)
		}
		for i in 0 ..< 20 {
			seq^ += 1
			rt_insert_session(t, db, fmt.tprintf("/tmp/col-%d.jsonl", seq^), "pi", proj, "bad", now - i64(i + 1) * 60, 5, i < worst_bad ? 3 : 0, 0, 0)
		}
	}
	// Unique basename stays "<basename>".
	seed_proj(t, db, &seq, "/secret/org/solo-repo", 12, now)
	// Colliding basenames disambiguate to "<parent>/<basename>" without leaking "/secret/".
	seed_proj(t, db, &seq, "/secret/team-b/app", 10, now)
	seed_proj(t, db, &seq, "/secret/team-a/app", 8, now)
	sq.close(db)

	ins := routing_query_insights(60, 10, now, context.temp_allocator)
	if !testing.expect_value(t, len(ins.recommendations), 3) do return
	testing.expect_value(t, ins.recommendations[0].project_name, "solo-repo")
	testing.expect_value(t, ins.recommendations[1].project_name, "team-b/app")
	testing.expect_value(t, ins.recommendations[2].project_name, "team-a/app")
	for rec in ins.recommendations {
		testing.expect(t, !strings.contains(rec.summary, "/secret"), "must never leak parent prefix path")
	}
}
