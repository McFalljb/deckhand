package core

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:testing"
import "core:time"
import jg "../jsonguard"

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
