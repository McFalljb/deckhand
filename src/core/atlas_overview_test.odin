package core

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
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
	// The curator's north star, the native-memory import and routing telemetry were removed (loop v4
	// X2): their fields stay on the wire, always zero.
	testing.expect_value(t, int(ov_obj["north_star"].(json.Object)["recall_hits_7d"].(json.Integer)), 0)
	testing.expect_value(t, int(ov_obj["native_import"].(json.Object)["total_items"].(json.Integer)), 0)
	testing.expect_value(t, int(ov_obj["routing_recommendations_count"].(json.Integer)), 0)
	testing.expect_value(t, string(ov_obj["routing_top_recommendation"].(json.String)), "")
	testing.expect_value(t, int(ov_obj["total_pending"].(json.Integer)), 1)
	testing.expect_value(t, state.atlas_pending, 1)
	_ = os.remove(pending_proposals_path(context.temp_allocator))
	_ = pending_proposals_refresh()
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

@(test)
atlas_overview_weekly_learned_surfaces_and_ledger_undo_removes :: proc(t: ^testing.T) {
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	root := fmt.aprintf("%s/pd-atlas-wl-%d", tmp, time.now()._nsec)
	notes := fmt.aprintf("%s/notes", root)
	data := fmt.aprintf("%s/data", root)
	os.make_directory_all(fmt.tprintf("%s/memory/recall", notes))
	os.make_directory_all(fmt.tprintf("%s/metrics", data))

	old_home_root := home_root
	old_state := state
	defer {
		review_loop_reset("")
		ledger_reset("")
		memory_sync_reset()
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
	state.settings.dial_atlas_memory = .Balanced
	memory_sync_reset()
	ledger_reset(data)
	review_loop_reset(data)
	mod_host_reset()

	// Seed a real Recall atlas_auto memory entry through memory_write_apply + weekly_learned_record.
	wres, _ := memory_write_apply(Memory_Write{
		op      = "add",
		text    = "Run ./build.sh test before committing [scope: projects=/work/deckhand]",
		tier    = "recall",
		target  = "recall",
		kind    = "lesson",
		why     = "User typed testing convention",
		source  = "atlas_auto",
		project = "deckhand",
	}, REVIEW_CALLER, ledger_who = "atlas", allow_atlas_auto = true)
	if !testing.expectf(t, wres.ok, "memory_write_apply failed: %s", wres.error) do return
	mem_id, cid := review_parse_mem_write_ids(wres.data)
	testing.expect(t, mem_id != "" && cid > 0, "must extract mem_id and change_id")

	wok, werr := weekly_learned_record(Weekly_Learned_Entry{
		id        = mem_id,
		text      = "Run ./build.sh test before committing",
		why       = "User typed testing convention",
		kind      = "lesson",
		project   = "deckhand",
		ts        = time.now()._nsec / 1_000_000_000,
		change_id = cid,
	})
	testing.expectf(t, wok && werr == "", "weekly_learned_record failed: %s", werr)

	// 1. atlas_overview surfaces weekly_learned entry with matching id & change_id.
	r1 := run_command(Atlas_Overview{}, Caller{kind = .UI})
	if !testing.expectf(t, r1.ok, "atlas_overview 1 failed: %s", r1.error) do return
	v1, jerr1 := jg.parse_string(r1.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, jerr1 == nil, "parse atlas_overview 1") do return
	wl1, wl1_ok := v1.(json.Object)["weekly_learned"].(json.Array)
	if !testing.expect(t, wl1_ok, "weekly_learned array present") do return
	testing.expect_value(t, len(wl1), 1)
	if len(wl1) == 1 {
		o := wl1[0].(json.Object)
		testing.expect_value(t, string(o["id"].(json.String)), mem_id)
		testing.expect_value(t, u64(o["change_id"].(json.Integer)), cid)
		testing.expect_value(t, string(o["project"].(json.String)), "deckhand")
	}

	// 2. 1-click Undo via Ledger_Undo reverts the memory write AND immediately removes it from weekly-learned.json and atlas_overview!
	ru := run_command(Ledger_Undo{change_id = cid}, Caller{kind = .UI})
	if !testing.expectf(t, ru.ok, "ledger_undo failed: %s", ru.error) do return

	r2 := run_command(Atlas_Overview{}, Caller{kind = .UI})
	if !testing.expectf(t, r2.ok, "atlas_overview 2 failed: %s", r2.error) do return
	v2, jerr2 := jg.parse_string(r2.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, jerr2 == nil, "parse atlas_overview 2") do return
	wl2, wl2_ok := v2.(json.Object)["weekly_learned"].(json.Array)
	if !testing.expect(t, wl2_ok, "weekly_learned array present after undo") do return
	testing.expect_value(t, len(wl2), 0)

	// 3. Per-entry 1-click Undo via Memory_Write(op="archive", id=mem_id):
	//    When two lessons are written to the same recall/lesson.md, undoing the FIRST (older)
	//    lesson succeeds, removes ONLY the first from recall/lesson.md & weekly-learned.json,
	//    adds it to FORGOTTEN.md, and keeps the SECOND intact in both!
	w1, _ := memory_write_apply(Memory_Write{
		op = "add", text = "Run scripts/check-core-boundary.sh before PR [scope: projects=/work/deckhand]",
		tier = "recall", target = "recall", kind = "lesson", why = "first lesson", source = "atlas_auto", project = "deckhand",
	}, REVIEW_CALLER, ledger_who = "atlas", allow_atlas_auto = true)
	if !testing.expectf(t, w1.ok, "write 1 failed: %s", w1.error) do return
	id1, cid1 := review_parse_mem_write_ids(w1.data)
	_, _ = weekly_learned_record(Weekly_Learned_Entry{
		id = id1, text = "Run scripts/check-core-boundary.sh before PR", why = "first lesson",
		kind = "lesson", project = "deckhand", ts = time.now()._nsec / 1_000_000_000 - 10, change_id = cid1,
	})

	w2, _ := memory_write_apply(Memory_Write{
		op = "add", text = "Use Homebrew python3 when running tomllib scenes [scope: projects=/work/deckhand]",
		tier = "recall", target = "recall", kind = "lesson", why = "second lesson", source = "atlas_auto", project = "deckhand",
	}, REVIEW_CALLER, ledger_who = "atlas", allow_atlas_auto = true)
	if !testing.expectf(t, w2.ok, "write 2 failed: %s", w2.error) do return
	id2, cid2 := review_parse_mem_write_ids(w2.data)
	_, _ = weekly_learned_record(Weekly_Learned_Entry{
		id = id2, text = "Use Homebrew python3 when running tomllib scenes", why = "second lesson",
		kind = "lesson", project = "deckhand", ts = time.now()._nsec / 1_000_000_000, change_id = cid2,
	})

	// Archive the FIRST (older) lesson by mem_id (exact command dispatched by UI "Undo" button).
	ra := run_command(Memory_Write{
		op = "archive", target = "recall", kind = "lesson", id = id1, version = 1, why = "Reverted from Learned this week",
	}, Caller{kind = .UI})
	if !testing.expectf(t, ra.ok, "archive older mem_id failed: %s", ra.error) do return

	r3 := run_command(Atlas_Overview{}, Caller{kind = .UI})
	if !testing.expectf(t, r3.ok, "atlas_overview 3 failed: %s", r3.error) do return
	v3, jerr3 := jg.parse_string(r3.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, jerr3 == nil, "parse atlas_overview 3") do return
	wl3, wl3_ok := v3.(json.Object)["weekly_learned"].(json.Array)
	if !testing.expect(t, wl3_ok, "weekly_learned array present after per-entry undo") do return
	testing.expect_value(t, len(wl3), 1)
	if len(wl3) == 1 {
		testing.expect_value(t, string(wl3[0].(json.Object)["id"].(json.String)), id2)
	}

	rec_raw, rec_ex, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/recall/lesson.md", notes), context.temp_allocator)
	testing.expect(t, rec_ex, "recall/lesson.md must still exist")
	testing.expect(t, !strings.contains(rec_raw, id1), "older undone lesson must be removed from recall/lesson.md")
	testing.expect(t, strings.contains(rec_raw, id2), "second lesson must remain intact in recall/lesson.md")

	forg_raw, forg_ex, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/FORGOTTEN.md", notes), context.temp_allocator)
	testing.expect(t, forg_ex && strings.contains(forg_raw, id1), "undone lesson must be appended to FORGOTTEN.md")
}
