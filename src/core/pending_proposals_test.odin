package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import jg "../jsonguard"

// ---- Composable LIFO fixture & strict JSON/invariant helpers ----

@(private = "file")
PP_Fixture :: struct {
	root, data_d, notes_d, claude_d, fake_home, proj_a, proj_b: string,
	ui: Caller,
}

@(private = "file")
PP_Saved :: struct {
	state:         State,
	cooldown:      type_of(memory_sync_cooldown),
	home_override: string,
	alloc:         runtime.Allocator,
	owned_strs:    [dynamic]string,
}

@(private = "file")
pp_fx_begin :: proc(t: ^testing.T, tag: string, with_review := false, with_proj_b := false) -> (fx: PP_Fixture, alloc: runtime.Allocator) {
	caller_alloc := context.allocator
	heap := tk_atlas_lock(t)
	context.allocator = heap

	root := tk_dir(t, fmt.tprintf("pp-%s", tag))
	data_d := fmt.aprintf("%s/data", root, allocator = heap)
	notes_d := fmt.aprintf("%s/notes", root, allocator = heap)
	claude_d := fmt.aprintf("%s/claude", root, allocator = heap)
	pi_d := fmt.tprintf("%s/pi", root)
	codex_d := fmt.tprintf("%s/codex", root)
	copilot_d := fmt.tprintf("%s/copilot", root)
	fake_home := fmt.aprintf("%s/home", root, allocator = heap)
	proj_a := fmt.aprintf("%s/proj-alpha", root, allocator = heap)
	proj_b := fmt.aprintf("%s/proj-beta", root, allocator = heap)

	os.make_directory_all(fmt.tprintf("%s/metrics", data_d))
	os.make_directory_all(fmt.tprintf("%s/memory/recall", notes_d))
	os.make_directory_all(claude_d)
	os.make_directory_all(pi_d)
	os.make_directory_all(codex_d)
	os.make_directory_all(copilot_d)
	os.make_directory_all(fake_home)
	os.make_directory_all(fmt.tprintf("%s/.git", proj_a))
	if with_proj_b do os.make_directory_all(fmt.tprintf("%s/.git", proj_b))

	// Register env/home cleanups before pp_fx_cleanup so LIFO stops workers & resets
	// caches while temp dir exists, restores env/home next, and deletes temp dir last.
	tk_env(t, "DECKHAND_DATA_DIR", data_d)
	tk_env(t, "CLAUDE_CONFIG_DIR", claude_d)
	tk_env(t, "PI_CODING_AGENT_DIR", pi_d)
	tk_env(t, "CODEX_HOME", codex_d)
	tk_env(t, "COPILOT_HOME", copilot_d)
	tk_env(t, "HOME", fake_home)
	tk_home(t, data_d)

	saved := new(PP_Saved, heap)
	saved^ = {
		state         = state,
		cooldown      = memory_sync_cooldown,
		home_override = customization_home_override,
		alloc         = caller_alloc,
		owned_strs    = make([dynamic]string, 0, 6, heap),
	}
	append(&saved.owned_strs, data_d, notes_d, claude_d, fake_home, proj_a, proj_b)

	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		s := (^PP_Saved)(p)
		atlas_runner_reset("")
		memory_sync_reset()
		ledger_reset("")
		runtime_policies_reset_tab_counts()
		mod_host_reset()
		pending_proposals_reset_count_for_test()
		atlas_cases_reset_for_test()
		skills_snapshot_reset_for_test()
		scope_canonical_project_cache_reset()
		notice_alloc := state.notices.items.allocator
		if notice_alloc.procedure == nil do notice_alloc = s.alloc
		context.allocator = notice_alloc
		for &n in state.notices.items do notice_free(&n)
		delete(state.notices.items)
		context.allocator = runtime.heap_allocator()
		state = s.state
		memory_sync_cooldown = s.cooldown
		customization_home_override = s.home_override
		for str in s.owned_strs do delete(str, runtime.heap_allocator())
		delete(s.owned_strs)
		free(s, runtime.heap_allocator())
	}, saved)

	memory_sync_cooldown = 0
	memory_sync_reset()
	state = State{}
	state.settings.home_dir = notes_d
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.review_disabled = false
	state.settings.dial_atlas_memory = .Balanced
	state.settings.dial_atlas_skills = .Balanced
	state.settings.prompt_recall_enabled = true
	customization_home_override = fake_home

	ledger_reset(data_d)
	runtime_policies_reset_tab_counts()
	mod_host_reset()
	pending_proposals_reset_count_for_test()
	atlas_cases_reset_for_test()
	skills_snapshot_reset_for_test()
	scope_canonical_project_cache_reset()
	if with_review {
		atlas_runner_reset(data_d)
		atlas_runner_install_jobs_launcher()
	} else {
		atlas_runner_reset("")
	}

	return PP_Fixture{
		root      = root,
		data_d    = data_d,
		notes_d   = notes_d,
		claude_d  = claude_d,
		fake_home = fake_home,
		proj_a    = proj_a,
		proj_b    = proj_b,
		ui        = Caller{kind = .UI},
	}, heap
}

@(private = "file")
pp_parse_obj :: proc(t: ^testing.T, raw: string, label := "JSON") -> (json.Object, bool) {
	v, err := jg.parse_string(raw, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expectf(t, err == nil, "parse %s failed: %v (%s)", label, err, raw) do return nil, false
	o, ok := v.(json.Object)
	if !testing.expectf(t, ok, "%s root must be JSON object", label) do return nil, false
	return o, true
}

@(private = "file")
pp_str :: proc(o: json.Object, k: string) -> string {
	if v, ok := o[k].(json.String); ok do return string(v)
	return ""
}

@(private = "file")
pp_int :: proc(o: json.Object, k: string) -> int {
	#partial switch v in o[k] {
	case json.Integer: return int(v)
	case json.Float:   return int(v)
	}
	return 0
}

@(private = "file")
pp_list :: proc(t: ^testing.T, cmd: Proposal_List = {}, caller: Caller = {kind = .UI}) -> (count: int, items: []json.Object, raw: string, ok: bool) {
	res := run_command(cmd, caller)
	if !testing.expectf(t, res.ok, "proposal_list failed: %s", res.error) do return 0, nil, "", false
	obj, pok := pp_parse_obj(t, res.data, "proposal_list")
	if !pok do return 0, nil, res.data, false
	arr, aok := obj["proposals"].(json.Array)
	if !testing.expect(t, aok, "proposal_list missing proposals array") do return 0, nil, res.data, false
	out := make([dynamic]json.Object, 0, len(arr), context.temp_allocator)
	for el in arr {
		eo, eok := el.(json.Object)
		if !testing.expect(t, eok, "proposal_list element must be JSON object") do return 0, nil, res.data, false
		append(&out, eo)
	}
	return pp_int(obj, "count"), out[:], res.data, true
}

@(private = "file")
pp_check_invariants :: proc(t: ^testing.T, check_known_kinds := true, canaries: []string = nil, check_fast_cached := true) {
	testing.expect_value(t, pending_proposals_cache_check(), "")
	pre_fast := pending_proposals_count_fast()
	entries, err := pending_proposals_snapshot(context.temp_allocator)
	testing.expectf(t, err == "", "pending_proposals_snapshot failed: %s", err)
	if err != "" do return
	testing.expect_value(t, pending_proposals_store_check(entries[:], check_known_kinds = check_known_kinds, canaries = canaries), "")
	if check_fast_cached {
		testing.expect_value(t, pre_fast, len(entries))
	}
	testing.expect_value(t, pending_proposals_cache_check(), "")
	testing.expect_value(t, pending_proposals_count_fast(), len(entries))
}

// ---- Test 1: Fix-brief staging lifecycle, rejection/restore & security regressions ----

@(test)
pending_proposals_typed_staging_lifecycle_and_regressions :: proc(t: ^testing.T) {
	fx, alloc := pp_fx_begin(t, "learn-life")
	context.allocator = alloc
	Hit :: enum {
		Staged_Fix_Brief, Deduped, Dismissed_Remembered,
		Suppressed_Free, Restored_Restaged,
		Bad_Brief_Refused, Corrupt_Rej_Closed, Paused_Refused,
	}
	hits: bit_set[Hit]

	refs := []string{"sess_0000000000000001#1-1"}
	stage_brief :: proc(sid: string, refs: []string) -> Investigate_Route {
		return atlas_stage_fix_brief(
			target     = "pre-commit hook",
			content    = "Run scripts/check-core-boundary.sh in a pre-commit hook",
			summary    = "Add a pre-commit hook for the core boundary check",
			cause      = "The boundary check is run by hand and gets skipped",
			why        = "caught in investigation",
			refs       = refs,
			session_id = sid,
		)
	}

	// 1. Staging creates 1 pending fix_brief without auto-applying to memory or skills.
	r_brf1 := stage_brief("s-bal-1", refs)
	atlas_live_state_sync()
	testing.expect(t, r_brf1.outcome == "staged", r_brf1.note)
	testing.expect(t, !os.exists(fmt.tprintf("%s/memory/recall/lesson.md", fx.notes_d)), "staging must not auto-apply memory")
	testing.expect(t, !os.exists(fmt.tprintf("%s/skills/inbox-test-skill/SKILL.md", fx.notes_d)), "staging must not create skills")
	testing.expect_value(t, pending_proposals_count_fast(), 1)
	testing.expect_value(t, state.atlas_pending, 1)
	pp_check_invariants(t)
	hits += {.Staged_Fix_Brief}

	// Re-staging identical fix_brief dedupes (count stays 1).
	r_brf2 := stage_brief("s-bal-1b", refs)
	testing.expect(t, r_brf2.outcome == "staged", r_brf2.note)
	testing.expect_value(t, pending_proposals_count_fast(), 1)
	pp_check_invariants(t)
	hits += {.Deduped}

	// Proposal_List: paired web UI allowed to list.
	_, arr, _, lok := pp_list(t)
	if !lok do return
	testing.expect_value(t, len(arr), 1)
	testing.expect(t, run_command(Proposal_List{}, Caller{kind = .UI, web = true}).ok, "web UI allowed proposal_list")
	brief_id := pp_str(arr[0], "id")
	testing.expect_value(t, pp_str(arr[0], "kind"), "fix_brief")

	// 2. Dismiss fix_brief with remember=true -> removes from inbox & records rejection.
	dm := run_command(Proposal_Dismiss{id = brief_id, remember = true, reason = "handled by git hook"}, fx.ui)
	if !testing.expectf(t, dm.ok, "proposal_dismiss failed: %s", dm.error) do return
	testing.expect_value(t, pending_proposals_count_fast(), 0)
	testing.expect_value(t, state.atlas_pending, 0)
	dm_obj, dm_ok := pp_parse_obj(t, dm.data, "dismiss")
	if !dm_ok do return
	rej_id := pp_str(dm_obj, "rejection_id")
	testing.expect(t, strings.has_prefix(rej_id, "rej_"), rej_id)
	pp_check_invariants(t)
	hits += {.Dismissed_Remembered}

	// 3. Next staging under Free dial suppresses rejected fix_brief.
	state.settings.dial_atlas_skills = .Free
	state.settings.dial_atlas_memory = .Free
	r_brf_sup := stage_brief("s-bal-2", refs)
	testing.expect(t, r_brf_sup.outcome == "not_staged" && pending_proposals_count_fast() == 0, r_brf_sup.note)
	hits += {.Suppressed_Free}

	// 4. Restore rejection -> Balanced staging re-stages fix_brief.
	rest := run_command(Rejection_Restore{id = rej_id}, fx.ui)
	if !testing.expectf(t, rest.ok, "rejection_restore failed: %s", rest.error) do return
	state.settings.dial_atlas_skills = .Balanced
	state.settings.dial_atlas_memory = .Balanced
	r_brf_rest := stage_brief("s-bal-3", refs)
	testing.expect(t, r_brf_rest.outcome == "staged", r_brf_rest.note)
	testing.expect_value(t, pending_proposals_count_fast(), 1)
	_, arr_r, _, rok := pp_list(t)
	if !rok || !testing.expect_value(t, len(arr_r), 1) do return
	testing.expect(t, run_command(Proposal_Dismiss{id = pp_str(arr_r[0], "id")}, fx.ui).ok, "clear restored brief")
	hits += {.Restored_Restaged}

	// 5. Regressions: invalid fix_brief/secret canary refused, corrupt rejection store fails closed, paused learning refuses.
	bad_sk_tok := "sk-proj-" + "secret1234567890abcdef"
	rt_bad := atlas_stage_fix_brief(
		target = "build", content = fmt.tprintf("use %s", bad_sk_tok), summary = "bad", cause = "", why = "test", refs = refs, session_id = "s-reg-1",
	)
	testing.expect(t, rt_bad.outcome == "not_staged", "empty cause refused")
	testing.expect_value(t, pending_proposals_count_fast(), 0)
	hits += {.Bad_Brief_Refused}

	rej_path := rejection_store_path(context.temp_allocator)
	_ = os.write_entire_file(rej_path, transmute([]u8)string("{corrupt"))
	rt_corrupt := stage_brief("s-reg-2", refs)
	testing.expect(t, rt_corrupt.outcome == "not_staged" && pending_proposals_count_fast() == 0, rt_corrupt.note)
	_ = os.remove(rej_path)
	hits += {.Corrupt_Rej_Closed}

	state.settings.learning_paused = true
	rt_paused := stage_brief("s-reg-3", refs)
	testing.expect(t, rt_paused.outcome == "not_staged" && pending_proposals_count_fast() == 0, rt_paused.note)
	pp_check_invariants(t, canaries = {bad_sk_tok})
	hits += {.Paused_Refused}

	testing.expect_value(t, hits, bit_set[Hit]{
		.Staged_Fix_Brief, .Deduped, .Dismissed_Remembered,
		.Suppressed_Free, .Restored_Restaged,
		.Bad_Brief_Refused, .Corrupt_Rej_Closed, .Paused_Refused,
	})
}

// ---- Test 2: Startup hydrate, zero-disk-I/O tick, stage_batch, warm cache & brief/limit ----

@(test)
pending_proposals_cache_batch_hydrate_and_brief_list :: proc(t: ^testing.T) {
	fx, alloc := pp_fx_begin(t, "cache-batch")
	context.allocator = alloc
	Hit :: enum { Hydrated, Zero_Tick_IO, Refresh_Zeroed, Batch_Single_IO, Warm_Brief_Limit }
	hits: bit_set[Hit]

	// 1. Startup hydrate from disk v1 JSON (persisted legacy card) + zero-disk-I/O tick after deletion.
	pfile := pending_proposals_path(context.temp_allocator)
	raw_v1 := `{"version":1,"proposals":[{"id":"prop_a1b2c3d4","kind":"memory","signature":"mem_0123456789abcdef","scope_key":"","scope_projects":"","scope_harnesses":"","scope_models":"","session_id":"s1","project_tag":"","summary":"test","why":"w","mem_text":"test","mem_kind":"lesson","skill_name":"","skill_description":"","skill_body":"","skill_evidence":"","created_ts":1}]}` + "\n"
	_ = os.write_entire_file(pfile, transmute([]u8)raw_v1)

	testing.expect_value(t, pending_proposals_refresh(), 1)
	testing.expect_value(t, pending_proposals_count_fast(), 1)
	atlas_live_state_sync()
	testing.expect_value(t, state.atlas_pending, 1)
	pp_check_invariants(t)
	hits += {.Hydrated}

	_ = os.remove(pfile)
	atlas_live_state_sync()
	testing.expect_value(t, pending_proposals_count_fast(), 1)
	testing.expect_value(t, state.atlas_pending, 1)
	hits += {.Zero_Tick_IO}

	testing.expect_value(t, pending_proposals_refresh(), 0)
	atlas_live_state_sync()
	testing.expect_value(t, state.atlas_pending, 0)
	hits += {.Refresh_Zeroed}

	// 2. stage_batch: 3 active proposals (1 fix_brief + 2 duplicate policy cards) -> 1 read, 1 write.
	pending_proposals_reset_cache_for_test()
	batch := [3]Pending_Proposal{
		{
			kind = "fix_brief", signature = proposal_fix_brief_signature("case_pc_batch1", "deckhand", "tabs"),
			summary = "Fix brief batch 1", why = "repeated friction",
			fix_target_kind = "deckhand", fix_target_name = "tabs",
			fix_cause = "tab focus lost on close", fix_suggested_data = "restore focus cleanly",
		},
		{
			kind = "policy", signature = proposal_policy_signature("exact_retry", "scope_a"),
			scope_key = "scope_a", summary = "Break identical retry loops", why = "caught in sessions",
			policy_kind = POLICY_KIND_EXACT_RETRY, policy_threshold = 3, session_id = "sess-batch-1",
		},
		{
			kind = "policy", signature = proposal_policy_signature("exact_retry", "scope_a"),
			scope_key = "scope_a", summary = "Break identical retry loops", why = "duplicate in same batch",
			policy_kind = POLICY_KIND_EXACT_RETRY, policy_threshold = 3, session_id = "sess-batch-2",
		},
	}

	res, berr := pending_proposals_stage_batch(batch[:], context.temp_allocator)
	testing.expect_value(t, berr, "")
	testing.expect_value(t, len(res), 3)
	testing.expect(t, !res[0].already_pending && res[0].id != "", "fix_brief staged")
	testing.expect(t, !res[1].already_pending && res[1].id != "", "policy staged")
	testing.expect(t, res[2].already_pending && res[2].id == res[1].id, "in-batch duplicate deduplicated")

	reads, writes := pending_proposals_io_counts_for_test()
	testing.expect_value(t, reads, 1)
	testing.expect_value(t, writes, 1)
	hits += {.Batch_Single_IO}

	// 3. Warm cache serves full, brief, and brief+limit=1 with 0 additional disk reads.
	_, _, _, ok1 := pp_list(t)
	_, _, brief_raw, ok2 := pp_list(t, Proposal_List{brief = true})
	cnt_lim, arr_lim, _, ok3 := pp_list(t, Proposal_List{brief = true, limit = 1})
	if !ok1 || !ok2 || !ok3 do return
	testing.expect(t, strings.contains(brief_raw, `"preview"`), "brief keeps preview")
	testing.expect_value(t, cnt_lim, 2)
	testing.expect_value(t, len(arr_lim), 1)

	reads2, writes2 := pending_proposals_io_counts_for_test()
	testing.expect_value(t, reads2, 1)
	testing.expect_value(t, writes2, 1)
	pp_check_invariants(t)
	hits += {.Warm_Brief_Limit}

	testing.expect_value(t, hits, bit_set[Hit]{.Hydrated, .Zero_Tick_IO, .Refresh_Zeroed, .Batch_Single_IO, .Warm_Brief_Limit})
}

// ---- Test 3: Active Inbox kinds end-to-end (policy, customization, fix_brief), v2 envelope & invariants ----

@(test)
pending_proposals_active_kinds_v2_envelope_and_invariants :: proc(t: ^testing.T) {
	fx, alloc := pp_fx_begin(t, "active-v2")
	context.allocator = alloc
	Hit :: enum {
		V1_And_Future_Roundtrip, Policy_Card_And_Command_Guard,
		Customization_Card_And_Apply, Fix_Brief_No_Exec_Applied,
		Case_Dismiss_Resets_Observed, Budget_Dedup, Store_Faults_Caught,
	}
	hits: bit_set[Hit]

	// 1. Persisted v1 legacy + unknown future v2 kind preserved across v2 write.
	ppath := pending_proposals_path(context.temp_allocator)
	legacy_v1 := `{"version":1,"proposals":[{"id":"prop_legacy01","kind":"memory","signature":"mem_0123456789abcdef","scope_key":"","summary":"Legacy note","why":"v1 test","mem_text":"Always keep v1 compatibility","mem_kind":"lesson","mem_target":"recall","seen_sessions":1,"created_ts":1760000001},{"id":"prop_future01","kind":"future_widget","signature":"fut_0123456789abcdef","scope_key":"","summary":"Future kind","why":"forward compat","payload":{"alpha":42,"beta":"keep"},"created_ts":1760000002}]}` + "\n"
	_ = os.write_entire_file(ppath, transmute([]u8)legacy_v1)
	pending_proposals_reset_cache_for_test()
	testing.expect_value(t, pending_proposals_refresh(), 2)

	// 2. Policy card presentation (exact_retry + command_guard shadow guardrail) & Claude Policy_Active activation.
	cl_tab_id: u64 = 9501
	s := Open_Session{id = 8501, agent = .Claude, cwd = fx.proj_a}
	s.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&s.tabs, Tab{id = cl_tab_id, kind = Claude_Tab{harness = .Claude, session_id = "cl-e2e-1", model = "claude-sonnet-4"}, title = "Claude", status = .Running})
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	append(&state.open_sessions, s)
	cl_caller := Caller{kind = .Panel, tab_id = cl_tab_id, claude = true}

	p_retry, _, e_retry := pending_proposals_stage(Pending_Proposal{
		kind = "policy", signature = "pol_test_pres",
		scope_key = proposal_scope_key("/tmp/deckhand", "pi", ""), scope_projects = "/tmp/deckhand", scope_harnesses = "pi",
		summary = "Break identical retry loops", policy_kind = POLICY_KIND_EXACT_RETRY, policy_threshold = 3,
	})
	testing.expect(t, e_retry == "" && p_retry != "", e_retry)

	sk_cg := proposal_scope_key(fx.proj_a, "", "", context.temp_allocator)
	p_cg, al_cg, e_cg := pending_proposals_stage(Pending_Proposal{
		kind = "policy", signature = proposal_policy_signature("command_guard:prefer_rg_over_grep", sk_cg, context.temp_allocator),
		scope_key = sk_cg, scope_projects = fx.proj_a, scope_harnesses = "",
		summary = "Shadow guardrail (7d) · Prefer rg over grep", why = "Repeated grep calls",
		policy_kind = POLICY_KIND_COMMAND_GUARD, policy_rule = POLICY_RULE_PREFER_RG,
		policy_threshold = POLICY_GUARD_DEF_THRESHOLD, policy_shadow_mode = true, policy_shadow_days = 7,
	}, context.temp_allocator)
	if !testing.expectf(t, e_cg == "" && !al_cg && p_cg != "", "stage command_guard: %s", e_cg) do return

	// Disk envelope preserves v1 + future_widget under version 2.
	disk_raw, _ := os.read_entire_file(ppath, context.temp_allocator)
	disk_s := string(disk_raw)
	testing.expect(t, strings.has_prefix(disk_s, `{"version":2,"proposals":[`) &&
		strings.contains(disk_s, `"future_widget"`) && strings.contains(disk_s, `"alpha":42`), disk_s)
	hits += {.V1_And_Future_Roundtrip}

	pending_proposals_reset_cache_for_test()
	_, arr_p, cg_raw, cg_ok := pp_list(t)
	if !cg_ok do return
	found_retry := false
	for o in arr_p {
		if pp_str(o, "id") == p_retry {
			found_retry = true
			testing.expect_value(t, pp_str(o, "target_file"), "pi policy")
			testing.expect(t, strings.contains(pp_str(o, "delivery"), "adds a pi safety check in deckhand."), pp_str(o, "delivery"))
			testing.expect(t, strings.contains(pp_str(o, "preview"), "After 3 identical tool calls"), pp_str(o, "preview"))
		}
	}
	testing.expect(t, found_retry, "exact_retry policy card listed")
	testing.expect(t, strings.contains(cg_raw, `"policy_rule":"prefer_rg_over_grep"`) &&
		strings.contains(cg_raw, `"policy_shadow_mode":true`) &&
		strings.contains(cg_raw, `"policy_shadow_days":7`) &&
		strings.contains(cg_raw, "adds a shadow guardrail (claude)"), cg_raw)
	testing.expect(t, run_command(Proposal_Approve{id = p_cg}, fx.ui).ok, "approve command_guard")
	act := run_command(Policy_Active{harness = "claude"}, cl_caller)
	testing.expectf(t, act.ok && strings.contains(act.data, `"kind":"command_guard"`) &&
		strings.contains(act.data, `"rule":"prefer_rg_over_grep"`) &&
		strings.contains(act.data, `"shadow_mode":true`) &&
		strings.contains(act.data, POLICY_NUDGE_PREFER_RG), "policy_active: %s %s", act.error, act.data)
	hits += {.Policy_Card_And_Command_Guard}

	// 3. Customization card: stage & approve instructions_set -> writes instructions/pi.md and records ledger.
	p_cust, _, e_cust := pending_proposals_stage(Pending_Proposal{
		kind = "customization", signature = "cust_pi_instr_01",
		summary = "Update pi instructions", why = "requested by user",
		custom_cmd_type = "instructions_set",
		custom_cmd_json = `{"type":"instructions_set","target":"pi","mode":"append","text":"- Keep diffs focused.\n"}`,
	})
	if !testing.expectf(t, e_cust == "" && p_cust != "", "stage customization: %s", e_cust) do return
	_, arr_c, _, ok_c := pp_list(t)
	if !ok_c do return
	found_cust := false
	for o in arr_c {
		if pp_str(o, "id") == p_cust {
			found_cust = true
			testing.expect_value(t, pp_str(o, "custom_cmd_type"), "instructions_set")
			testing.expect(t, strings.contains(pp_str(o, "delivery"), "If you turn this on:"), pp_str(o, "delivery"))
		}
	}
	testing.expect(t, found_cust, "customization card listed")
	ap_cust := run_command(Proposal_Approve{id = p_cust}, fx.ui)
	testing.expectf(t, ap_cust.ok, "approve customization: %s", ap_cust.error)
	pi_md, pi_err := os.read_entire_file(fmt.tprintf("%s/instructions/pi.md", fx.notes_d), context.temp_allocator)
	testing.expect(t, pi_err == nil && strings.contains(string(pi_md), "Keep diffs focused."), string(pi_md))
	hits += {.Customization_Card_And_Apply}

	// 4. Fix brief: bad-ref filtered, canary redacted, approve -> commands_executed=0 & Case "applied"; dismiss -> Case resets to "observed".
	cid_fix := atlas_case_make_id("pc", {"deckhand", "tabs"})
	cid_dis := atlas_case_make_id("pc", {"deckhand", "dismiss-me"})
	_, _, _ = atlas_cases_upsert(Atlas_Case{case_id = cid_fix, source_kind = "papercut", severity_tier = 2, status = "observed", title = "Deckhand tab papercut", target_kind = "deckhand", target_name = "tabs", core_stamped = true})
	fix_refs := make([dynamic]string, context.temp_allocator)
	append(&fix_refs, "sess_0123456789abcdef#5", "bad-ref")
	secret_canary := "ghp_" + "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"
	p_fix, _, e_fix := pending_proposals_stage(Pending_Proposal{
		kind = "fix_brief", case_id = cid_fix, signature = proposal_fix_brief_signature(cid_fix, "deckhand", "tabs"),
		summary = "Fix brief for deckhand/tabs", fix_target_kind = "deckhand", fix_target_name = "tabs",
		fix_origin_project_id = 42, fix_core_stamped = true, fix_cause = "tab lost focus",
		fix_evidence_refs = fix_refs, fix_suggested_data = fmt.tprintf("check focus restore without %s", secret_canary),
	})
	if !testing.expectf(t, e_fix == "" && p_fix != "", "stage fix_brief: %s", e_fix) do return
	_, _, ls_fix, ok_fix := pp_list(t)
	if !ok_fix do return
	testing.expect(t, strings.contains(ls_fix, `"fix_origin_project_id":42`) && !strings.contains(ls_fix, `"bad-ref"`) && !strings.contains(ls_fix, secret_canary), ls_fix)
	ap_fix := run_command(Proposal_Approve{id = p_fix}, fx.ui)
	testing.expectf(t, ap_fix.ok && strings.contains(ap_fix.data, "commands_executed"), "approve fix_brief: %s %s", ap_fix.error, ap_fix.data)
	c_fix, _, _ := atlas_cases_get(cid_fix)
	testing.expect_value(t, c_fix.status, "applied")
	testing.expect_value(t, c_fix.applied_change_id, u64(0))
	hits += {.Fix_Brief_No_Exec_Applied}

	p_dis, _, edis := pending_proposals_stage(Pending_Proposal{
		kind = "fix_brief", case_id = cid_dis, signature = proposal_fix_brief_signature(cid_dis, "deckhand", "dismiss-me"),
		summary = "Dismiss me later", fix_target_kind = "deckhand", fix_target_name = "dismiss-me",
	})
	testing.expect(t, edis == "" && p_dis != "", edis)
	_, _, ls_dis, dok := pp_list(t)
	if !dok do return
	testing.expect(t, strings.contains(ls_dis, "No Fix Session for this brief") && !strings.contains(ls_dis, "Unverified source Fix Brief"), ls_dis)
	_, _, _ = atlas_cases_upsert(Atlas_Case{case_id = cid_dis, source_kind = "papercut", severity_tier = 2, status = "change_ready", title = "Dismiss test case", linked_proposal_id = p_dis})
	testing.expect(t, run_command(Proposal_Dismiss{id = p_dis, remember = false}, fx.ui).ok, "dismiss linked fix_brief")
	c_dis, _, _ := atlas_cases_get(cid_dis)
	testing.expect_value(t, c_dis.status, "observed")
	testing.expect_value(t, c_dis.linked_proposal_id, "")
	hits += {.Case_Dismiss_Resets_Observed}

	// 5. review_budget_sessions_24h deduplicates repeated entries for the same session_id.
	_, _ = review_budget_record(100, "sess-dup-1")
	_, _ = review_budget_record(200, "sess-dup-1")
	_, _ = review_budget_record(150, "sess-dup-2")
	testing.expect_value(t, review_budget_sessions_24h(), 2)
	hits += {.Budget_Dedup}

	// 6. Pure store structural invariant positive & negative proofs.
	base_pol := Pending_Proposal{
		id = "prop_11111111", kind = "policy", signature = "pol_0123456789abcdef",
		summary = "Keep tests green", policy_kind = POLICY_KIND_EXACT_RETRY, policy_threshold = 3, seen_sessions = 1, created_ts = 100,
	}
	testing.expect_value(t, pending_proposals_store_check([]Pending_Proposal{base_pol}, check_known_kinds = true), "")
	testing.expect(t, pending_proposals_store_check([]Pending_Proposal{base_pol, base_pol}) != "", "duplicate id caught")
	bad_fix := Pending_Proposal{
		id = "prop_33333333", kind = "fix_brief", signature = "fix_0123456789abcdef",
		fix_core_stamped = true, fix_unverified_source = true, fix_origin_project_id = 5, seen_sessions = 1,
	}
	testing.expect(t, pending_proposals_store_check([]Pending_Proposal{bad_fix}) != "", "contradictory fix_brief caught")
	testing.expect(t, pending_proposals_store_check([]Pending_Proposal{bad_fix}, strict_normalized = false) != "", "contradictory fix_brief caught non-strict")
	unver_fix := Pending_Proposal{
		id = "prop_33333334", kind = "fix_brief", signature = "fix_0123456789abcde0",
		fix_core_stamped = false, fix_unverified_source = true, fix_origin_project_id = 5, seen_sessions = 1,
	}
	testing.expect(t, pending_proposals_store_check([]Pending_Proposal{unver_fix}, strict_normalized = false) != "", "unverified fix_brief with origin_project_id caught")
	hand_fix := Pending_Proposal{
		id = "prop_33333335", kind = "fix_brief", signature = "fix_0123456789abcde1",
		fix_core_stamped = false, fix_unverified_source = false, fix_origin_project_id = 5, seen_sessions = 1,
	}
	testing.expect(t, pending_proposals_store_check([]Pending_Proposal{hand_fix}) != "", "unstamped fix_brief with origin_project_id caught under strict_normalized")
	testing.expect_value(t, pending_proposals_store_check([]Pending_Proposal{hand_fix}, strict_normalized = false), "")
	bad_refs := make([dynamic]string, context.temp_allocator)
	append(&bad_refs, "bad-ref")
	bad_ref_fix := Pending_Proposal{
		id = "prop_33333336", kind = "fix_brief", signature = "fix_0123456789abcde2",
		fix_evidence_refs = bad_refs, seen_sessions = 1,
	}
	testing.expect(t, pending_proposals_store_check([]Pending_Proposal{bad_ref_fix}, strict_normalized = false) != "", "invalid fix_evidence_ref caught")
	leak_pol := base_pol; leak_pol.summary = "leaked CANARY_TOKEN_99"
	testing.expect(t, pending_proposals_store_check([]Pending_Proposal{leak_pol}, canaries = {"CANARY_TOKEN_99"}) != "", "canary leak caught")
	hits += {.Store_Faults_Caught}

	pp_check_invariants(t, check_known_kinds = false, canaries = {secret_canary})
	testing.expect_value(t, hits, bit_set[Hit]{
		.V1_And_Future_Roundtrip, .Policy_Card_And_Command_Guard,
		.Customization_Card_And_Apply, .Fix_Brief_No_Exec_Applied,
		.Case_Dismiss_Resets_Observed, .Budget_Dedup, .Store_Faults_Caught,
	})
}

// ---- Test 4: Persisted legacy Inbox cards refuse approve (zero disk mutation), dismiss cleanly, and cannot be newly staged ----

@(test)
pending_proposals_persisted_legacy_cards_refuse_approve_and_dismiss_cleanly :: proc(t: ^testing.T) {
	fx, alloc := pp_fx_begin(t, "legacy-retired")
	context.allocator = alloc

	retired_kinds := [?]string{
		"memory", "skill", "subagent_profile", "skill_patch",
		"rule_proposal", "triggered_lesson", "hygiene_cleanup", "agents_md_promo",
	}

	// 1. New staging of any retired kind is refused cleanly with zero disk writes.
	ppath := pending_proposals_path(context.temp_allocator)
	for kind in retired_kinds {
		id, already, serr := pending_proposals_stage(Pending_Proposal{
			kind = kind, signature = fmt.tprintf("sig_%s", kind), summary = fmt.tprintf("Retired %s", kind),
		})
		testing.expectf(t, id == "" && !already && strings.contains(serr, "retired"), "stage %s must refuse: id=%q err=%q", kind, id, serr)
	}
	testing.expect(t, !os.exists(ppath), "staging retired kinds must not create pending-proposals.json")

	// 2. Persist all 8 legacy kinds directly to pending-proposals.json (simulating pre-upgrade disk state).
	now_ts := time.time_to_unix(time.now()) - 60
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"version":2,"proposals":[`)
	for kind, i in retired_kinds {
		if i > 0 do strings.write_byte(&b, ',')
		fmt.sbprintf(&b, `{{"id":"prop_leg_%02d","kind":%q,"signature":"sig_leg_%02d","scope_key":"","summary":"Legacy %s card","why":"pre-upgrade","created_ts":%d}}`,
			i, kind, i, kind, now_ts - i64(i))
	}
	strings.write_string(&b, "]}\n")
	disk_before := strings.to_string(b)
	_ = os.write_entire_file(ppath, transmute([]u8)disk_before)
	pending_proposals_reset_cache_for_test()

	// 3. Lenient load + Proposal_List returns unified retired delivery notice for every legacy card.
	cnt, arr, _, ok_ls := pp_list(t)
	if !ok_ls do return
	testing.expect_value(t, cnt, len(retired_kinds))
	testing.expect_value(t, len(arr), len(retired_kinds))
	for o in arr {
		del := pp_str(o, "delivery")
		testing.expectf(t, del == PROPOSAL_RETIRED_DELIVERY && !strings.contains(del, "If you turn this on:"),
			"kind=%s delivery=%q", pp_str(o, "kind"), del)
	}

	// 4. Proposal_Approve refuses EVERY retired card with zero disk mutation (pending-proposals.json byte-identical, no ledger/notes files created).
	for kind, i in retired_kinds {
		pid := fmt.tprintf("prop_leg_%02d", i)
		app := run_command(Proposal_Approve{id = pid}, fx.ui)
		testing.expectf(t, !app.ok && app.error == PROPOSAL_RETIRED_APPROVE_ERR,
			"approve %s (%s): ok=%v err=%q", pid, kind, app.ok, app.error)
	}
	disk_after_approve, rerr := os.read_entire_file(ppath, context.temp_allocator)
	testing.expectf(t, rerr == nil && string(disk_after_approve) == disk_before, "pending-proposals.json must be byte-identical after refused approvals")
	testing.expect(t, !os.exists(fmt.tprintf("%s/ledger.json", fx.data_d)), "no ledger.json created on refused legacy approvals")

	// 5. Proposal_Dismiss cleanly removes every legacy card from disk.
	for kind, i in retired_kinds {
		pid := fmt.tprintf("prop_leg_%02d", i)
		dis := run_command(Proposal_Dismiss{id = pid, remember = (i % 2 == 0)}, fx.ui)
		testing.expectf(t, dis.ok, "dismiss %s (%s): %s", pid, kind, dis.error)
	}
	pending_proposals_reset_cache_for_test()
	cnt_after, arr_after, _, ok_after := pp_list(t)
	if !ok_after do return
	testing.expect_value(t, cnt_after, 0)
	testing.expect_value(t, len(arr_after), 0)
	pp_check_invariants(t)
}
