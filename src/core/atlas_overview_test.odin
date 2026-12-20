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
overview_counts_active_proposals :: proc(t: ^testing.T) {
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

	// Active proposals are counted in atlas_overview's pending_proposals and total_pending.
	_, _, serr := pending_proposals_stage(Pending_Proposal{
		kind             = "customization",
		signature        = "cust_overview",
		summary          = "overview check",
	})
	if !testing.expectf(t, serr == "", "stage proposal: %s", serr) do return
	r_ov := run_command(Atlas_Overview{}, Caller{kind = .UI})
	if !testing.expectf(t, r_ov.ok, "atlas_overview: %s", r_ov.error) do return
	ov_v, ov_err := jg.parse_string(r_ov.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, ov_err == nil, "parse atlas_overview") do return
	ov_obj := ov_v.(json.Object)
	testing.expect(t, "pending_rules" not_in ov_obj)
	testing.expect_value(t, int(ov_obj["pending_proposals"].(json.Integer)), 1)
	testing.expect_value(t, int(ov_obj["total_pending"].(json.Integer)), 1)
	testing.expect_value(t, state.atlas_pending, 1)
	// Legacy instruction-rules.json was never deleted or mutated.
	after_raw, rerr := os.read_entire_file(rules_file, context.temp_allocator)
	testing.expect(t, rerr == nil && string(after_raw) == raw, "legacy instruction-rules.json left untouched")
	_ = os.remove(pending_proposals_path(context.temp_allocator))
	_ = pending_proposals_refresh()
}

// Bucket B.1 read-only commands admit local non-job .Control (Atlas) and refuse job runs,
// remote hubs, .Panel, .Mod, and .Script; instruction_plan refuses apply=true for .Control.
@(test)
b1_readonly_commands_control_authority_matrix :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	root := tk_dir(t, "dh-b1-auth")
	notes := fmt.tprintf("%s/notes", root)
	data := fmt.tprintf("%s/data", root)
	os.make_directory_all(fmt.tprintf("%s/memory", notes))
	os.make_directory_all(data)
	tk_home(t, data)
	state.settings.home_dir = notes
	mod_host_reset(data, no_spawn = true)
	defer mod_host_reset()
	ledger_reset(data)
	defer ledger_reset()

	ctl := Caller{kind = .Control}
	ctl_job := Caller{kind = .Control, job_run = 42}
	ctl_hub := Caller{kind = .Control, hub = true}
	ui_hub := Caller{kind = .UI, hub = true}
	panel := Caller{kind = .Panel, tab_id = 1}
	mod := Caller{kind = .Mod, mod_id = "m", mod_caps = MOD_CAPS_ALL}
	script := Caller{kind = .Script}

	b1_read := []Command{
		Atlas_Overview{},
		Proposal_List{},
		Rejection_List{},
		Instruction_Plan{},
		Dry_Dock_List{},
		Memory_List{},
	}
	for cmd in b1_read {
		r_ctl := run_command(cmd, ctl)
		testing.expectf(t, r_ctl.ok, "%s should succeed for local non-job .Control: %s", command_type(cmd), r_ctl.error)
		for bad in ([]Caller{ctl_job, ctl_hub, ui_hub, panel, mod, script}) {
			r_bad := run_command(cmd, bad)
			testing.expectf(t, !r_bad.ok, "%s must refuse %v", command_type(cmd), bad)
		}
	}

	// instruction_plan with apply=true MUST remain refused for .Control (read-only in PR 1).
	r_apply_ctl := run_command(Instruction_Plan{apply = true}, ctl)
	testing.expect(t, !r_apply_ctl.ok, "instruction_plan apply=true must refuse .Control")
	r_apply_ui := run_command(Instruction_Plan{apply = true}, Caller{kind = .UI})
	testing.expectf(t, r_apply_ui.ok, "instruction_plan apply=true must succeed for local UI: %s", r_apply_ui.error)
}
