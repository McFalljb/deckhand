package core

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:testing"
import "core:time"
import jg "../jsonguard"
import sq "../sqlite"

@(test)
atlas_overview_user_only_and_paths :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-atlas-overview-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	notes := fmt.tprintf("%s/notes", root)
	data := fmt.tprintf("%s/data", root)
	os.make_directory_all(fmt.tprintf("%s/memory", notes))
	os.make_directory_all(data)

	old_home_root := home_root
	old_home_dir := state.settings.home_dir
	old_pending := state.atlas_pending
	old_indexing := state.memory_indexing
	defer {
		home_root = old_home_root
		state.settings.home_dir = old_home_dir
		state.atlas_pending = old_pending
		state.memory_indexing = old_indexing
		mod_host_reset()
	}

	home_root = data
	state.settings.home_dir = notes
	mod_host_reset()

	// Non-user callers are refused.
	r_panel := run_command(Atlas_Overview{}, Caller{kind = .Panel})
	testing.expect(t, !r_panel.ok, "panel caller must be refused atlas_overview")

	// User caller succeeds; non-existent paths are empty strings.
	r_ui := run_command(Atlas_Overview{}, Caller{kind = .UI})
	if !testing.expect(t, r_ui.ok, r_ui.error) do return

	v, jerr := jg.parse_string(r_ui.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, jerr == nil, "parse atlas_overview JSON") do return
	obj, ook := v.(json.Object)
	if !testing.expect(t, ook, "root object") do return
	paths, pok := obj["paths"].(json.Object)
	if !testing.expect(t, pok, "paths object") do return
	if s, ok := paths["user_md"].(json.String); ok {
		testing.expect_value(t, string(s), "")
	}
	ns, ns_ok := obj["north_star"].(json.Object)
	if !testing.expect(t, ns_ok, "north_star object") do return
	testing.expect_value(t, int(ns["sessions_7d"].(json.Integer)), 0)
	testing.expect_value(t, int(ns["recall_hits_7d"].(json.Integer)), 0)
	testing.expect_value(t, int(ns["recall_decay_candidates"].(json.Integer)), 0)
	_, has_err_pct := ns["err_streak_pct_7d"].(json.Float)
	_, has_retry_pct := ns["retry_streak_pct_7d"].(json.Float)
	_, has_intr := ns["interrupts_per_session_7d"].(json.Float)
	testing.expect(t, has_err_pct && has_retry_pct && has_intr, "north_star float rates present")

	// Creating USER.md causes paths.user_md to report its exact path.
	user_md := fmt.tprintf("%s/memory/USER.md", notes)
	_ = os.write_entire_file(user_md, transmute([]u8)string("# User\n"))
	r_ui2 := run_command(Atlas_Overview{}, Caller{kind = .UI})
	if !testing.expect(t, r_ui2.ok, r_ui2.error) do return
	v2, jerr2 := jg.parse_string(r_ui2.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, jerr2 == nil, "parse atlas_overview JSON 2") do return
	obj2 := v2.(json.Object)
	paths2 := obj2["paths"].(json.Object)
	testing.expect_value(t, string(paths2["user_md"].(json.String)), user_md)

	// Live sync runs with zero disk I/O and keeps state fields coherent.
	atlas_live_state_sync()
	testing.expect_value(t, state.memory_indexing, false)
}

@(test)
rule_pending_startup_refresh_and_missing_file_zeroes_cache :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-rule-startup-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data := fmt.tprintf("%s/data", root)
	metrics := fmt.tprintf("%s/metrics", data)
	os.make_directory_all(metrics)

	old_home_root := home_root
	old_pending := state.atlas_pending
	defer {
		home_root = old_home_root
		state.atlas_pending = old_pending
		mod_host_reset()
		_ = rule_pending_count_refresh()
		_ = pending_proposals_refresh()
	}

	home_root = data
	mod_host_reset()
	_ = pending_proposals_refresh()

	// Seed a pending rule proposal on disk before startup refresh.
	rules_file := fmt.tprintf("%s/instruction-rules.json", metrics)
	raw := `{"version":1,"proposals":[{"id":"rulep_1","status":"pending","target_kind":"global","target_file":"AGENTS.md","rel_key":"global/AGENTS.md","add_lines":["- check tests"],"remove_lines":[],"evidence":"e","target_friction":"f","baseline_rate":0.1,"why":"w","who":"atlas","safety_loosening":false,"line_delta":1,"created_ts":1,"decided_ts":0,"applied_rule_id":"","diff_summary":""}],"rules":[]}` + "\n"
	_ = os.write_entire_file(rules_file, transmute([]u8)raw)

	// Startup refresh loads pending rules into cached count and state.atlas_pending.
	testing.expect_value(t, rule_pending_count_refresh(), 1)
	atlas_live_state_sync()
	testing.expect_value(t, state.atlas_pending, 1)

	// Removing the file must zero the cached count even on early return.
	_ = os.remove(rules_file)
	testing.expect_value(t, rule_pending_count_refresh(), 0)
	testing.expect_value(t, rule_pending_count_fast(), 0)
	atlas_live_state_sync()
	testing.expect_value(t, state.atlas_pending, 0)

	// Pending proposals are also included in atlas_overview's pending_proposals and total_pending.
	_, _, serr := pending_proposals_stage(Pending_Proposal{
		kind      = "memory",
		signature = proposal_memory_signature("lesson", "overview check"),
		summary   = "overview check",
		mem_text  = "overview check",
		mem_kind  = "lesson",
	})
	if !testing.expectf(t, serr == "", "stage proposal: %s", serr) do return
	r_ov := run_command(Atlas_Overview{}, Caller{kind = .UI})
	if !testing.expectf(t, r_ov.ok, "atlas_overview: %s", r_ov.error) do return
	ov_v, ov_err := jg.parse_string(r_ov.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, ov_err == nil, "parse atlas_overview") do return
	ov_obj := ov_v.(json.Object)
	testing.expect_value(t, int(ov_obj["pending_proposals"].(json.Integer)), 1)
	testing.expect_value(t, int(ov_obj["total_pending"].(json.Integer)), 1)
	testing.expect_value(t, state.atlas_pending, 1)
	_ = os.remove(pending_proposals_path(context.temp_allocator))
	_ = pending_proposals_refresh()
}

@(test)
atlas_overview_north_star_cached_zero_disk_rereads :: proc(t: ^testing.T) {
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	root := fmt.aprintf("%s/pd-atlas-ns-cache-%d", tmp, time.now()._nsec)
	notes := fmt.aprintf("%s/notes", root)
	data := fmt.aprintf("%s/data", root)
	os.make_directory_all(fmt.tprintf("%s/memory", notes))
	os.make_directory_all(fmt.tprintf("%s/metrics", data))

	old_home_root := home_root
	old_home_dir := state.settings.home_dir
	old_data_env, had_data_env := os.lookup_env("DECKHAND_DATA_DIR", context.allocator)
	defer {
		home_root = old_home_root
		state.settings.home_dir = old_home_dir
		if had_data_env {
			os.set_env("DECKHAND_DATA_DIR", old_data_env)
			delete(old_data_env)
		} else {
			os.unset_env("DECKHAND_DATA_DIR")
		}
		memory_sync_reset()
		exposure_log_reset("")
		native_memory_reset()
		atlas_north_star_cache_reset()
		mod_host_reset()
		os.remove_all(root)
		delete(data)
		delete(notes)
		delete(root)
	}

	os.set_env("DECKHAND_DATA_DIR", data)
	home_root = data
	state.settings.home_dir = notes
	memory_sync_reset()
	exposure_log_reset("")
	native_memory_reset()
	atlas_north_star_cache_reset()
	mod_host_reset()

	now := time.time_to_unix(time.now())
	testing.expect(t, exposure_log_record("mem_cache111", "memory", "s1", "pi", "/repo/a", "prompt", now - 60))
	reads_after_seed := exposure_log_disk_reads_for_test()
	native_reads_before := native_memory_disk_reads_for_test()

	// 1. First atlas_overview computes north_star once (0 extra exposure JSONL disk reads because cache is already warm).
	r1 := run_command(Atlas_Overview{}, Caller{kind = .UI})
	if !testing.expectf(t, r1.ok, "overview 1: %s", r1.error) do return
	v1, _ := jg.parse_string(r1.data, .JSON, true, context.temp_allocator, max_depth = 8)
	testing.expect_value(t, int(v1.(json.Object)["north_star"].(json.Object)["recall_hits_7d"].(json.Integer)), 1)
	ni1, ni1_ok := v1.(json.Object)["native_import"].(json.Object)
	testing.expect(t, ni1_ok, "atlas_overview includes native_import object")
	if ni1_ok {
		testing.expect_value(t, int(ni1["total_items"].(json.Integer)), 0)
	}
	testing.expect_value(t, atlas_north_star_recomputes_for_test(), 1)
	testing.expect_value(t, exposure_log_disk_reads_for_test(), reads_after_seed)
	native_reads_after_1 := native_memory_disk_reads_for_test()
	testing.expect_value(t, native_reads_after_1, native_reads_before + 1)

	// 2. Repeated atlas_overview calls with unchanged generations hit the cache (0 recomputes, 0 disk reads).
	r2 := run_command(Atlas_Overview{}, Caller{kind = .UI})
	if !testing.expectf(t, r2.ok, "overview 2: %s", r2.error) do return
	testing.expect_value(t, atlas_north_star_recomputes_for_test(), 1)
	testing.expect_value(t, exposure_log_disk_reads_for_test(), reads_after_seed)
	testing.expect_value(t, native_memory_disk_reads_for_test(), native_reads_after_1)

	// 3. Recording another exposure bumps exposure_log_gen -> recomputes north_star cleanly from in-memory cache (still 0 extra disk reads!).
	testing.expect(t, exposure_log_record("deploy-check", "skill", "s1", "claude", "/repo/a", "pre_tool_use", now - 10))
	r3 := run_command(Atlas_Overview{}, Caller{kind = .UI})
	if !testing.expectf(t, r3.ok, "overview 3: %s", r3.error) do return
	v3, _ := jg.parse_string(r3.data, .JSON, true, context.temp_allocator, max_depth = 8)
	testing.expect_value(t, int(v3.(json.Object)["north_star"].(json.Object)["recall_hits_7d"].(json.Integer)), 2)
	testing.expect_value(t, atlas_north_star_recomputes_for_test(), 2)
	testing.expect_value(t, exposure_log_disk_reads_for_test(), reads_after_seed)
}

@(test)
atlas_overview_routing_summary_cached_zero_extra_sql_on_warm_hits :: proc(t: ^testing.T) {
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	root := fmt.aprintf("%s/pd-atlas-rt-cache-%d", tmp, time.now()._nsec)
	notes := fmt.aprintf("%s/notes", root)
	data := fmt.aprintf("%s/data", root)
	os.make_directory_all(fmt.tprintf("%s/memory", notes))
	os.make_directory_all(fmt.tprintf("%s/metrics", data))

	old_home_root := home_root
	old_home_dir := state.settings.home_dir
	old_data_env, had_data_env := os.lookup_env("DECKHAND_DATA_DIR", context.allocator)
	defer {
		home_root = old_home_root
		state.settings.home_dir = old_home_dir
		if had_data_env {
			os.set_env("DECKHAND_DATA_DIR", old_data_env)
			delete(old_data_env)
		} else {
			os.unset_env("DECKHAND_DATA_DIR")
		}
		memory_sync_reset()
		exposure_log_reset("")
		native_memory_reset()
		atlas_north_star_cache_reset()
		mod_host_reset()
		os.remove_all(root)
		delete(data)
		delete(notes)
		delete(root)
	}

	os.set_env("DECKHAND_DATA_DIR", data)
	home_root = data
	state.settings.home_dir = notes
	memory_sync_reset()
	exposure_log_reset("")
	native_memory_reset()
	atlas_north_star_cache_reset()
	mod_host_reset()

	now := time.now()._nsec / 1_000_000_000
	db, oerr := memory_open_db(memory_db_path())
	if !testing.expectf(t, oerr == "", "open db: %s", oerr) do return
	ins :: proc(t: ^testing.T, db: ^sq.DB, path, harness, model: string, ts: i64, err_s: int) {
		st, pe := sq.prepare_any(db, "INSERT INTO session_stats(source_path, harness, account_id, project_root, model, title, date_ts, tool_calls, max_err_streak, max_identical_call_streak, interrupts, failed_then_succeeded, repeated_prompts, papercut_count) VALUES (?1,?2,'','/work/atlas-app',?3,'t',?4,10,?5,0,0,0,0,0)")
		if !testing.expectf(t, pe == "" && st != nil, "prepare: %s", pe) do return
		defer sq.finalize(st)
		sq.bind_text(st, 1, path)
		sq.bind_text(st, 2, harness)
		sq.bind_text(st, 3, model)
		sq.bind_int64(st, 4, ts)
		sq.bind_int64(st, 5, i64(err_s))
		testing.expect_value(t, sq.step(st), sq.DONE)
	}
	for i in 0 ..< 12 {
		ins(t, db, fmt.tprintf("/tmp/ov-g-%d.jsonl", i), "claude", "sonnet", now - i64(i + 1) * 60, i == 0 ? 3 : 0)
	}
	for i in 0 ..< 12 {
		ins(t, db, fmt.tprintf("/tmp/ov-b-%d.jsonl", i), "pi", "legacy", now - i64(i + 1) * 60, i < 6 ? 3 : 0)
	}
	sq.close(db)

	routing_query_count_reset_for_test()

	// 1. First atlas_overview queries SQLite once and caches routing summary.
	r1 := run_command(Atlas_Overview{}, Caller{kind = .UI})
	if !testing.expectf(t, r1.ok, "overview 1: %s", r1.error) do return
	v1, jerr1 := jg.parse_string(r1.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, jerr1 == nil, "parse overview 1") do return
	o1 := v1.(json.Object)
	testing.expect_value(t, int(o1["routing_recommendations_count"].(json.Integer)), 1)
	top1 := string(o1["routing_top_recommendation"].(json.String))
	testing.expect_value(t, top1, "In atlas-app: claude/sonnet had 8% bad-session rate (n=12) vs pi/legacy 50% (n=12)")
	testing.expect_value(t, atlas_north_star_recomputes_for_test(), 1)
	testing.expect_value(t, routing_query_count_for_test(), 1)

	// 2. Repeated warm atlas_overview calls perform ZERO recomputes and ZERO extra SQLite queries!
	for _ in 0 ..< 3 {
		rw := run_command(Atlas_Overview{}, Caller{kind = .UI})
		if !testing.expectf(t, rw.ok, "warm overview: %s", rw.error) do return
		vw, jerrw := jg.parse_string(rw.data, .JSON, true, context.temp_allocator, max_depth = 8)
		if !testing.expect(t, jerrw == nil, "parse warm overview") do return
		ow := vw.(json.Object)
		testing.expect_value(t, int(ow["routing_recommendations_count"].(json.Integer)), 1)
		testing.expect_value(t, string(ow["routing_top_recommendation"].(json.String)), top1)
	}
	testing.expect_value(t, atlas_north_star_recomputes_for_test(), 1)
	testing.expect_value(t, routing_query_count_for_test(), 1)
}

@(test)
atlas_overview_surfaces_dismissal_breaker_fields :: proc(t: ^testing.T) {
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	root := fmt.aprintf("%s/pd-atlas-ov-dismiss-%d", tmp, time.now()._nsec)
	notes := fmt.aprintf("%s/notes", root)
	data := fmt.aprintf("%s/data", root)
	os.make_directory_all(fmt.tprintf("%s/memory", notes))
	os.make_directory_all(fmt.tprintf("%s/metrics", data))

	old_home_root := home_root
	old_state := state
	defer {
		review_loop_reset("")
		ledger_reset("")
		home_root = old_home_root
		state = old_state
		mod_host_reset()
		os.remove_all(root)
		delete(data)
		delete(notes)
		delete(root)
	}

	home_root = data
	state = {}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	ledger_reset(data)
	review_loop_reset(data)
	mod_host_reset()

	now := time.now()._nsec / 1_000_000_000
	for i in 0 ..< 6 {
		_, _ = review_quality_record_decision(false, "memory", now_override = now - 60 + i64(i))
	}
	for i in 0 ..< 2 {
		_, _ = review_quality_record_decision(true, "skill", now_override = now - 30 + i64(i))
	}

	r := run_command(Atlas_Overview{}, Caller{kind = .UI})
	if !testing.expectf(t, r.ok, "atlas_overview failed: %s", r.error) do return
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, jerr == nil, "parse atlas_overview JSON") do return
	rc, rc_ok := v.(json.Object)["review_circuit"].(json.Object)
	if !testing.expect(t, rc_ok, "review_circuit object") do return
	testing.expect_value(t, bool(rc["tripped"].(json.Boolean)), true)
	testing.expect_value(t, bool(rc["dismiss_tripped"].(json.Boolean)), true)
	testing.expect_value(t, int(rc["dismiss_decided_7d"].(json.Integer)), 8)
	testing.expect_value(t, int(rc["dismiss_dismissed_7d"].(json.Integer)), 6)
	rate_pct, rpok := rc["dismiss_rate_pct"].(json.Float)
	testing.expect(t, rpok && rate_pct >= 74.9 && rate_pct <= 75.1, "dismiss_rate_pct should be 75.0")
	reason, rok := rc["reason"].(json.String)
	testing.expect(t, rok && string(reason) == REVIEW_CIRCUIT_BREAKER_DISMISS_REASON, "reason must describe dismissal breaker")

	// Resetting breaker clears dismissal fields in atlas_overview.
	_, _ = review_reset_breaker()
	r2 := run_command(Atlas_Overview{}, Caller{kind = .UI})
	if !testing.expectf(t, r2.ok, "atlas_overview 2 failed: %s", r2.error) do return
	v2, jerr2 := jg.parse_string(r2.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, jerr2 == nil, "parse atlas_overview 2") do return
	rc2 := v2.(json.Object)["review_circuit"].(json.Object)
	testing.expect_value(t, bool(rc2["tripped"].(json.Boolean)), false)
	testing.expect_value(t, bool(rc2["dismiss_tripped"].(json.Boolean)), false)
	testing.expect_value(t, int(rc2["dismiss_decided_7d"].(json.Integer)), 0)
}
