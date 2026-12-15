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
pp_fx_begin :: proc(t: ^testing.T, tag: string, with_proj_b := false) -> (fx: PP_Fixture, alloc: runtime.Allocator) {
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
		memory_sync_reset()
		ledger_reset("")
		mod_host_reset()
		pending_proposals_reset_count_for_test()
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
	state.settings.dial_atlas_memory = .Balanced
	state.settings.dial_atlas_skills = .Balanced
	state.settings.prompt_recall_enabled = true
	customization_home_override = fake_home

	ledger_reset(data_d)
	mod_host_reset()
	pending_proposals_reset_count_for_test()
	skills_snapshot_reset_for_test()
	scope_canonical_project_cache_reset()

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
		testing.expect_value(t, pre_fast, pending_proposals_active_count(entries[:]))
	}
	testing.expect_value(t, pending_proposals_cache_check(), "")
	testing.expect_value(t, pending_proposals_count_fast(), pending_proposals_active_count(entries[:]))
}

@(test)
pending_proposals_customization_approval :: proc(t: ^testing.T) {
	fx, alloc := pp_fx_begin(t, "customization")
	context.allocator = alloc
	// Customization card: stage & approve instructions_set -> writes instructions/pi.md and records ledger.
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
	pp_check_invariants(t)
}

@(test)
pending_proposals_persisted_legacy_cards_refuse_approve_and_dismiss_cleanly :: proc(t: ^testing.T) {
	fx, alloc := pp_fx_begin(t, "legacy-retired")
	context.allocator = alloc

	retired_kinds := [?]string{
		"memory", "skill", "subagent_profile", "skill_patch", "policy", "fix_brief",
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

	// 2. Persist legacy kinds directly to pending-proposals.json (simulating pre-upgrade disk state).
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

	cnt, arr, _, listed := pp_list(t)
	testing.expect(t, listed && cnt == 0 && len(arr) == 0)

	// 3. Proposal_Approve refuses EVERY retired card with zero disk mutation (pending-proposals.json byte-identical, no ledger/notes files created).
	for kind, i in retired_kinds {
		pid := fmt.tprintf("prop_leg_%02d", i)
		app := run_command(Proposal_Approve{id = pid}, fx.ui)
		testing.expect(t, !run_command(Proposal_Dismiss{id = pid}, fx.ui).ok)
		testing.expectf(t, !app.ok && app.error == PROPOSAL_RETIRED_APPROVE_ERR,
			"approve %s (%s): ok=%v err=%q", pid, kind, app.ok, app.error)
	}
	disk_after_approve, rerr := os.read_entire_file(ppath, context.temp_allocator)
	testing.expectf(t, rerr == nil && string(disk_after_approve) == disk_before, "pending-proposals.json must be byte-identical after refused approvals")
	testing.expect(t, !os.exists(fmt.tprintf("%s/ledger.json", fx.data_d)), "no ledger.json created on refused legacy approvals")

	// Later customizations must not erase or surface old cards in the same file.
	id, _, stage_err := pending_proposals_stage({kind = "customization", signature = "cust_new"})
	if !testing.expect(t, stage_err == "", stage_err) do return
	pending_proposals_reset_cache_for_test()
	count, cards, _, ok := pp_list(t)
	testing.expect(t, ok && count == 1 && len(cards) == 1 && pp_str(cards[0], "id") == id)
	testing.expect(t, run_command(Proposal_Dismiss{id = id}, fx.ui).ok)
	disk_after, read_err := os.read_entire_file(ppath, context.temp_allocator)
	testing.expect(t, read_err == nil)
	for kind in retired_kinds do testing.expect(t, strings.contains(string(disk_after), fmt.tprintf("Legacy %s card", kind)))
}

@(test)
pending_proposals_full_store :: proc(t: ^testing.T) {
	_, alloc := pp_fx_begin(t, "full")
	context.allocator = alloc
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"version":2,"proposals":[`)
	for i in 0 ..< PENDING_PROPOSALS_MAX_ENTRIES {
		if i > 0 do strings.write_byte(&b, ',')
		kind := i == 1 ? "policy" : "customization"
		fmt.sbprintf(&b, `{{"id":"old%d","kind":%q,"signature":"old%d"}}`, i, kind, i)
	}
	strings.write_string(&b, `]}`)
	path := pending_proposals_path(context.temp_allocator)
	testing.expect(t, tk_write(path, strings.to_string(b)))
	for i in 0 ..< 2 {
		id, _, err := pending_proposals_stage({kind = "customization", signature = fmt.tprintf("new%d", i)})
		testing.expect(t, err == "", err)
		pending_proposals_reset_cache_for_test()
		count, _, raw, ok := pp_list(t)
		testing.expect(t, ok && count == PENDING_PROPOSALS_MAX_ENTRIES && strings.contains(raw, id))
		testing.expect_value(t, strings.contains(raw, `"id":"old0"`), i == 0)
	}
}
