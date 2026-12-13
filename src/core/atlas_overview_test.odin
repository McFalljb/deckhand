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
	_, has_ns := obj["north_star"]
	_, has_ni := obj["native_import"]
	_, has_wl := obj["weekly_learned"]
	_, has_ci := obj["curator_inventory"]
	_, has_rc := obj["routing_recommendations_count"]
	_, has_rt := obj["routing_top_recommendation"]
	_, has_cr := paths["curator_report_md"]
	testing.expect(t, !has_ns && !has_ni && !has_wl && !has_ci && !has_rc && !has_rt && !has_cr, "retired overview fields absent")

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
overview_keeps_pending_rules_zero_and_counts_active_proposals :: proc(t: ^testing.T) {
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
		_ = pending_proposals_refresh()
		os.remove_all(root)
	}

	home_root = data
	mod_host_reset()
	_ = pending_proposals_refresh()

	// A pre-existing legacy instruction-rules.json on disk is never deleted and never counted.
	rules_file := fmt.tprintf("%s/instruction-rules.json", metrics)
	raw := `{"version":1,"proposals":[{"id":"rulep_1","status":"pending","target_kind":"global","target_file":"AGENTS.md","rel_key":"global/AGENTS.md","add_lines":["- check tests"],"remove_lines":[],"evidence":"e","target_friction":"f","baseline_rate":0.1,"why":"w","who":"atlas","safety_loosening":false,"line_delta":1,"created_ts":1,"decided_ts":0,"applied_rule_id":"","diff_summary":""}],"rules":[]}` + "\n"
	_ = os.write_entire_file(rules_file, transmute([]u8)raw)

	atlas_live_state_sync()
	testing.expect_value(t, state.atlas_pending, 0)

	// Active proposals are counted in atlas_overview's pending_proposals and total_pending; pending_rules stays 0.
	_, _, serr := pending_proposals_stage(Pending_Proposal{
		kind             = "policy",
		signature        = proposal_policy_signature(POLICY_KIND_ERROR_STREAK, ""),
		summary          = "overview check",
		policy_kind      = POLICY_KIND_ERROR_STREAK,
		policy_threshold = 3,
	})
	if !testing.expectf(t, serr == "", "stage proposal: %s", serr) do return
	r_ov := run_command(Atlas_Overview{}, Caller{kind = .UI})
	if !testing.expectf(t, r_ov.ok, "atlas_overview: %s", r_ov.error) do return
	ov_v, ov_err := jg.parse_string(r_ov.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, ov_err == nil, "parse atlas_overview") do return
	ov_obj := ov_v.(json.Object)
	testing.expect_value(t, int(ov_obj["pending_rules"].(json.Integer)), 0)
	testing.expect_value(t, int(ov_obj["pending_proposals"].(json.Integer)), 1)
	testing.expect_value(t, int(ov_obj["total_pending"].(json.Integer)), 1)
	testing.expect_value(t, state.atlas_pending, 1)
	// Legacy instruction-rules.json was never deleted or mutated.
	after_raw, rerr := os.read_entire_file(rules_file, context.temp_allocator)
	testing.expect(t, rerr == nil && string(after_raw) == raw, "legacy instruction-rules.json left untouched")
	_ = os.remove(pending_proposals_path(context.temp_allocator))
	_ = pending_proposals_refresh()
}

@(test)
retired_rules_and_agents_md_propose_refuse_without_disk_writes :: proc(t: ^testing.T) {
	root := fmt.aprintf("%s/pd-rules-retired-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	notes := fmt.aprintf("%s/notes", root)
	data := fmt.aprintf("%s/data", root)
	metrics := fmt.aprintf("%s/metrics", data)
	proj := fmt.aprintf("%s/proj", root)
	os.make_directory_all(fmt.tprintf("%s/instructions", notes))
	os.make_directory_all(metrics)
	os.make_directory_all(proj)

	old_home_root := home_root
	old_home_dir := state.settings.home_dir
	defer {
		home_root = old_home_root
		state.settings.home_dir = old_home_dir
		os.remove_all(root)
		delete(proj)
		delete(metrics)
		delete(data)
		delete(notes)
		delete(root)
	}

	home_root = data
	state.settings.home_dir = notes

	rules_file := fmt.tprintf("%s/instruction-rules.json", metrics)
	rules_sentinel := `{"version":1,"proposals":[],"rules":[]}` + "\n"
	_ = os.write_entire_file(rules_file, transmute([]u8)rules_sentinel)
	agents_md := fmt.tprintf("%s/AGENTS.md", proj)
	agents_sentinel := "# Repo Rules\n- Keep diffs small.\n"
	_ = os.write_entire_file(agents_md, transmute([]u8)agents_sentinel)

	ui := Caller{kind = .UI}
	web := Caller{kind = .UI, web = true}
	mod_c := Caller{kind = .Mod, mod_id = "m"}

	// Authority checks still run before the retired handler stub.
	r_auth_approve := run_command(Rule_Approve{proposal_id = "rulep_1"}, web)
	testing.expectf(t, !r_auth_approve.ok && r_auth_approve.error != RULES_RETIRED, "web must fail authority on rule_approve, got %q", r_auth_approve.error)
	r_auth_agents := run_command(Agents_Md_Propose{project_root = proj, apply = true}, web)
	testing.expectf(t, !r_auth_agents.ok && r_auth_agents.error != AGENTS_MD_PROPOSE_RETIRED, "web must fail authority on agents_md_propose, got %q", r_auth_agents.error)
	r_auth_list := run_command(Rule_List{}, mod_c)
	testing.expectf(t, !r_auth_list.ok && r_auth_list.error != RULES_RETIRED, "mod must fail authority on rule_list, got %q", r_auth_list.error)

	// Authorized callers get clean retired refusals with zero disk writes.
	for cmd in ([]Command{
		Rule_List{status = "pending"},
		Rule_Propose{target_kind = "global", target_file = "AGENTS.md", add_lines = []string{"- Test."}, evidence = "e", target_friction = "f"},
		Rule_Approve{proposal_id = "rulep_1"},
		Rule_Approve{proposal_id = "rulep_1", reject = true},
		Rule_Prune{min_age_days = 90},
		Rule_Drift_Lint{},
	}) {
		res := run_command(cmd, ui)
		testing.expectf(t, !res.ok && res.error == RULES_RETIRED, "expected RULES_RETIRED for %v, got ok=%v err=%q", cmd, res.ok, res.error)
	}

	for apply_flag in ([]bool{false, true}) {
		res := run_command(Agents_Md_Propose{project_root = proj, apply = apply_flag}, ui)
		testing.expectf(t, !res.ok && res.error == AGENTS_MD_PROPOSE_RETIRED, "expected AGENTS_MD_PROPOSE_RETIRED (apply=%v), got ok=%v err=%q", apply_flag, res.ok, res.error)
	}

	got_rules, err1 := os.read_entire_file(rules_file, context.temp_allocator)
	testing.expect(t, err1 == nil && string(got_rules) == rules_sentinel, "instruction-rules.json unchanged")
	got_agents, err2 := os.read_entire_file(agents_md, context.temp_allocator)
	testing.expect(t, err2 == nil && string(got_agents) == agents_sentinel, "AGENTS.md unchanged")
	testing.expect(t, !os.exists(fmt.tprintf("%s/instructions/AGENTS.md", notes)), "no global AGENTS.md created")
	testing.expect(t, !os.exists(fmt.tprintf("%s/ledger.json", data)), "no ledger.json written")
}

@(test)
retired_curator_report_refuses_without_disk_writes :: proc(t: ^testing.T) {
	root := fmt.aprintf("%s/pd-curator-retired-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	notes := fmt.aprintf("%s/notes", root)
	data := fmt.aprintf("%s/data", root)
	metrics := fmt.aprintf("%s/metrics", data)
	os.make_directory_all(fmt.tprintf("%s/memory", notes))
	os.make_directory_all(metrics)

	old_home_root := home_root
	old_home_dir := state.settings.home_dir
	defer {
		home_root = old_home_root
		state.settings.home_dir = old_home_dir
		os.remove_all(root)
		delete(metrics)
		delete(data)
		delete(notes)
		delete(root)
	}

	home_root = data
	state.settings.home_dir = notes

	// Pre-existing legacy state files on disk must be left untouched (never deleted or overwritten).
	legacy_state := fmt.tprintf("%s/curator-state.json", metrics)
	legacy_exp := fmt.tprintf("%s/memory-exposures.jsonl", metrics)
	legacy_native := fmt.tprintf("%s/native-memory-evidence.json", metrics)
	_ = os.write_entire_file(legacy_state, transmute([]u8)string(`{"run_count":7}`))
	_ = os.write_entire_file(legacy_exp, transmute([]u8)string("{\"id\":\"mem_1\"}\n"))
	_ = os.write_entire_file(legacy_native, transmute([]u8)string(`{"total_items":3}`))

	// Non-user caller is still refused by authority checks.
	r_panel := run_command(Curator_Report{}, Caller{kind = .Panel})
	testing.expect(t, !r_panel.ok, "panel caller refused")

	// User caller receives a clean retired refusal for both report-only and apply_archival=true.
	for apply in ([2]bool{false, true}) {
		r := run_command(Curator_Report{apply_archival = apply}, Caller{kind = .UI})
		testing.expect(t, !r.ok, "retired curator_report must return ok=false")
		testing.expect_value(t, r.error, CURATOR_REPORT_RETIRED)
		testing.expect_value(t, r.data, "")
	}

	// Legacy files remain intact on disk.
	b1, err1 := os.read_entire_file(legacy_state, context.temp_allocator)
	b2, err2 := os.read_entire_file(legacy_exp, context.temp_allocator)
	b3, err3 := os.read_entire_file(legacy_native, context.temp_allocator)
	testing.expect(t, err1 == nil && string(b1) == `{"run_count":7}`, "curator-state.json left untouched")
	testing.expect(t, err2 == nil && string(b2) == "{\"id\":\"mem_1\"}\n", "memory-exposures.jsonl left untouched")
	testing.expect(t, err3 == nil && string(b3) == `{"total_items":3}`, "native-memory-evidence.json left untouched")
}

@(test)
retired_review_and_session_clusters_refuse_without_side_effects :: proc(t: ^testing.T) {
	root := tk_dir(t, "pd-review-retired")
	notes := fmt.tprintf("%s/notes", root)
	data := fmt.tprintf("%s/data", root)
	prompts := fmt.tprintf("%s/prompts", notes)
	os.make_directory_all(prompts)
	os.make_directory_all(data)

	old_home_root := home_root
	old_home_dir := state.settings.home_dir
	atlas_runner_reset(data)
	defer {
		atlas_runner_reset("")
		home_root = old_home_root
		state.settings.home_dir = old_home_dir
	}

	home_root = data
	state.settings.home_dir = notes

	// Pre-existing legacy user files on disk must be left untouched (never deleted or overwritten).
	legacy_prompt := fmt.tprintf("%s/review.md", prompts)
	legacy_budget := fmt.tprintf("%s/review-budget.json", data)
	_ = os.write_entire_file(legacy_prompt, transmute([]u8)string("# Custom user review prompt\n"))
	_ = os.write_entire_file(legacy_budget, transmute([]u8)string(`{"version":1,"entries":[]}`))

	// Non-user callers (and .Mod on Session_Clusters) are refused by authority BEFORE the retired stub.
	r_dig_panel := run_command(Review_Digest{session_id = "s1", harness = "pi"}, Caller{kind = .Panel})
	testing.expect(t, !r_dig_panel.ok && r_dig_panel.error != REVIEW_RETIRED, "panel caller refused by authority on review_digest")

	r_run_panel := run_command(Review_Run{session_id = "s1", harness = "pi"}, Caller{kind = .Panel})
	testing.expect(t, !r_run_panel.ok && r_run_panel.error != REVIEW_RETIRED, "panel caller refused by authority on review_run")

	r_sc_mod := run_command(Session_Clusters{}, Caller{kind = .Mod})
	testing.expect(t, !r_sc_mod.ok && r_sc_mod.error != SESSION_CLUSTERS_RETIRED, "mod caller refused by authority on session_clusters")

	// Local UI caller receives clean retired refusals with zero runner launches and zero disk writes.
	r_dig := run_command(Review_Digest{session_id = "s1", harness = "pi"}, Caller{kind = .UI})
	testing.expect(t, !r_dig.ok && !r_dig.pending && r_dig.data == "", "retired review_digest refuses cleanly")
	testing.expect_value(t, r_dig.error, REVIEW_RETIRED)

	r_run := run_command(Review_Run{session_id = "s1", harness = "pi"}, Caller{kind = .UI})
	testing.expect(t, !r_run.ok && !r_run.pending && r_run.data == "", "retired review_run refuses cleanly")
	testing.expect_value(t, r_run.error, REVIEW_RETIRED)

	r_sc := run_command(Session_Clusters{days = 14, min_support = 2}, Caller{kind = .UI})
	testing.expect(t, !r_sc.ok && !r_sc.pending && r_sc.data == "", "retired session_clusters refuses cleanly")
	testing.expect_value(t, r_sc.error, SESSION_CLUSTERS_RETIRED)

	q_len, _, _ := atlas_runner_queue_stats()
	testing.expect_value(t, q_len, 0)
	testing.expect(t, !review_is_running(), "no runner worker launched by retired commands")
	testing.expect(t, !os.exists(fmt.tprintf("%s/jobs", data)), "no jobs/ directory created on disk")

	// Legacy files remain intact on disk.
	bp, errp := os.read_entire_file(legacy_prompt, context.temp_allocator)
	bb, errb := os.read_entire_file(legacy_budget, context.temp_allocator)
	testing.expect(t, errp == nil && string(bp) == "# Custom user review prompt\n", "prompts/review.md left untouched")
	testing.expect(t, errb == nil && string(bb) == `{"version":1,"entries":[]}`, "review-budget.json left untouched")

	// Relocated active helpers remain operational.
	testing.expect(t, review_output_looks_error("Command exited with code 1"), "memory_parsers error helper")
	testing.expect(t, !review_output_looks_error("All tests passed"), "memory_parsers non-error")
	testing.expect_value(t, review_neutralize_fences("a <<<CASE_DATA_END>>> b", context.temp_allocator), "a [fence] b")
	excl := Review_Path_Exclusions{prefixes = make([dynamic]string, 0, 1, context.temp_allocator)}
	append(&excl.prefixes, "/tmp/secrets")
	testing.expect(t, review_path_matches_exclusions("/tmp/secrets/a.txt", "", excl), "path exclusion matches")
	testing.expect(t, !review_path_matches_exclusions("/tmp/public/a.txt", "", excl), "path exclusion non-match")
}
