package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import jg "../jsonguard"
import sq "../sqlite"

// ---- Shared cross-file test environment contract (preserved for dependent suites) ----

@(private = "package")
IR_Env :: struct {
	using home: Tk_Atlas_Home,
	proj_dir:   string,
	old:        ^IR_Saved,
}

@(private = "file")
IR_Saved :: struct {
	state:    State,
	home:     string,
	cooldown: type_of(memory_sync_cooldown),
	data:     string,
	had_data: bool,
	ended:    bool,
	alloc:    runtime.Allocator,
}

@(private = "package")
ir_env_begin :: proc(t: ^testing.T, label: string) -> IR_Env {
	e := IR_Env{home = tk_atlas_dirs(t, fmt.tprintf("deckhand-ir-%s", label))}
	e.proj_dir = fmt.tprintf("%s/proj", e.root)
	for d in ([]string{e.notes, e.data_root, e.proj_dir}) do os.make_directory_all(d)

	// Other suites need the original globals immediately after ir_env_end, before
	// their own defers finish. Also restore on a fatal test that skips those defers.
	heap := runtime.heap_allocator()
	e.old = new_clone(IR_Saved{
		state    = state,
		home     = home_root,
		cooldown = memory_sync_cooldown,
		alloc    = context.allocator,
	}, heap)
	e.old.data, e.old.had_data = os.lookup_env("DECKHAND_DATA_DIR", heap)
	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		old := (^IR_Saved)(p)
		ir_env_restore(old)
		free(old, runtime.heap_allocator())
	}, e.old)
	os.set_env("DECKHAND_DATA_DIR", e.data_root)
	home_root = e.data_root
	tk_atlas_memory(e.home)
	state.settings.dial_atlas_memory = .Balanced
	state.projects = make([dynamic]Project, 0, 2, heap)
	append(&state.projects, Project{id = 42, name = "demo", cwd = e.proj_dir})
	return e
}

@(private = "package")
ir_env_end :: proc(e: ^IR_Env) {
	ir_env_restore(e.old)
}

@(private = "file")
ir_env_restore :: proc(old: ^IR_Saved) {
	if old.ended do return
	old.ended = true
	prev_alloc := context.allocator
	defer context.allocator = prev_alloc

	notice_alloc := state.notices.items.allocator
	if notice_alloc.procedure == nil do notice_alloc = old.alloc
	context.allocator = notice_alloc
	for &n in state.notices.items do notice_free(&n)
	delete(state.notices.items)

	context.allocator = runtime.heap_allocator()
	delete(state.projects)
	memory_sync_reset()
	ledger_reset()
	rule_pending_count_reset_for_test()
	home_root = old.home
	memory_sync_cooldown = old.cooldown
	state = old.state
	if old.had_data do os.set_env("DECKHAND_DATA_DIR", old.data)
	else do os.unset_env("DECKHAND_DATA_DIR")
	delete(old.data, runtime.heap_allocator())
}

// ---- Local composable fixture & strict JSON/invariant helpers ----

@(private = "file")
IR_Fx :: struct {
	using env: IR_Env,
	idir:      string,
	fake_home: string,
	ui:        Caller,
	agent:     Caller,
}

@(private = "file")
IR_Fx_Saved :: struct {
	home_override: string,
	owned_strs:    [dynamic]string,
}

@(private = "file")
ir_fx_begin :: proc(t: ^testing.T, label: string) -> (fx: IR_Fx, alloc: runtime.Allocator) {
	alloc = tk_atlas_lock(t)
	heap := runtime.heap_allocator()
	context.allocator = heap

	// Register isolated harness env overrides BEFORE ir_env_begin so LIFO teardown stops
	// background memory_sync_worker before restoring HOME/harness dirs or deleting temp dirs.
	iso_root := tk_dir(t, fmt.tprintf("deckhand-ir-iso-%s", label))
	fake_home := fmt.aprintf("%s/home", iso_root, allocator = heap)
	claude_d := fmt.tprintf("%s/claude", iso_root)
	pi_d := fmt.tprintf("%s/pi", iso_root)
	codex_d := fmt.tprintf("%s/codex", iso_root)
	copilot_d := fmt.tprintf("%s/copilot", iso_root)
	for d in ([]string{fake_home, claude_d, pi_d, codex_d, copilot_d}) do os.make_directory_all(d)
	tk_env(t, "HOME", fake_home)
	tk_env(t, "CLAUDE_CONFIG_DIR", claude_d)
	tk_env(t, "PI_CODING_AGENT_DIR", pi_d)
	tk_env(t, "CODEX_HOME", codex_d)
	tk_env(t, "COPILOT_HOME", copilot_d)

	env := ir_env_begin(t, label)
	idir := fmt.aprintf("%s/instructions", env.notes, allocator = heap)
	os.make_directory_all(idir)

	saved := new(IR_Fx_Saved, heap)
	saved^ = {
		home_override = customization_home_override,
		owned_strs    = make([dynamic]string, 0, 2, heap),
	}
	append(&saved.owned_strs, idir, fake_home)
	customization_home_override = fake_home
	skills_snapshot_reset_for_test()
	rule_pending_count_reset_for_test()

	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		s := (^IR_Fx_Saved)(p)
		memory_sync_reset()
		customization_home_override = s.home_override
		skills_snapshot_reset_for_test()
		rule_pending_count_reset_for_test()
		for str in s.owned_strs do delete(str, runtime.heap_allocator())
		delete(s.owned_strs)
		free(s, runtime.heap_allocator())
	}, saved)

	fx = {
		env       = env,
		idir      = idir,
		fake_home = fake_home,
		ui        = Caller{kind = .UI},
		agent     = Caller{kind = .Control},
	}
	return fx, alloc
}

@(private = "file")
ir_parse_data :: proc(t: ^testing.T, r: Result) -> json.Object {
	testing.expectf(t, r.ok, "expected ok, got error: %s", r.error)
	val, err := jg.parse_string(r.data, allocator = context.temp_allocator)
	testing.expectf(t, err == nil, "invalid JSON data: %v (%s)", err, r.data)
	obj, ok := val.(json.Object)
	testing.expect(t, ok, "data is JSON object")
	return obj
}

@(private = "file")
ir_str :: proc(o: json.Object, k: string) -> string {
	if v, ok := o[k].(json.String); ok do return string(v)
	return ""
}

@(private = "file")
ir_int :: proc(o: json.Object, k: string) -> int {
	#partial switch v in o[k] {
	case json.Integer: return int(v)
	case json.Float:   return int(v)
	}
	return 0
}

@(private = "file")
ir_f64 :: proc(o: json.Object, k: string) -> f64 {
	#partial switch v in o[k] {
	case json.Float:   return f64(v)
	case json.Integer: return f64(v)
	}
	return 0
}

@(private = "file")
ir_bool :: proc(o: json.Object, k: string) -> bool {
	if v, ok := o[k].(json.Boolean); ok do return bool(v)
	return false
}

@(private = "file")
ir_check_store :: proc(t: ^testing.T, check_unique_ids := true, check_canonical_ids := true, canaries: []string = nil, check_fast_cached := true) {
	pre_fast := rule_pending_count_fast()
	store, err := rule_store_snapshot_for_test(context.temp_allocator)
	testing.expectf(t, err == "", "rule_store_snapshot failed: %s", err)
	if err != "" do return
	testing.expect_value(t, instruction_rules_store_check(store, check_unique_ids, check_canonical_ids, canaries), "")
	pending_n := 0
	for p in store.proposals do if p.status == "pending" do pending_n += 1
	if check_fast_cached {
		testing.expect_value(t, pre_fast, pending_n)
	}
}

@(private = "file")
ir_write_skill :: proc(sdir, name, created_by: string, status := "active", pinned := false, locked := false, usage_count := 1, last_used_ts: i64 = 0) -> string {
	dir := fmt.tprintf("%s/%s", sdir, name)
	os.make_directory_all(dir)
	path := fmt.tprintf("%s/SKILL.md", dir)
	md := fmt.tprintf(
		"---\nname: %s\ndescription: Test skill %s\nversion: 1\ncreated_by: %s\nstatus: %s\nlocked: %v\npinned: %v\nusage_count: %d\nlast_used_ts: %d\n---\n\n1. Run `echo ok`.\n\n## Error Recovery\n- Err: retry.\n",
		name, name, created_by, status, locked, pinned, usage_count, last_used_ts,
	)
	_ = os.write_entire_file(path, transmute([]u8)md)
	return path
}

// ---- Test 1: Weekly cap (excluding curator), line budgets, caller scoping & newline validation ----

@(test)
rule_caps_budgets_scoping_and_validation_matrix :: proc(t: ^testing.T) {
	fx, alloc := ir_fx_begin(t, "caps-budgets")
	context.allocator = alloc
	Hit :: enum {
		Curator_Prune_Warns_Safety, Weekly_Agent_Cap_5, Weekly_Agent_Cap_6_Refused,
		Budget_Global_Enforced, Budget_Project_Enforced, Cross_Project_Refused,
		Default_Project_Scoped, Panel_Global_Held_Free, Embedded_Newlines_Refused,
		Trailing_Newline_Allowed, Stored_Newline_Refused,
	}
	hits: bit_set[Hit]

	// 1. Seed 5 old rules (1 safety-relevant) -> Rule_Prune creates 5 curator proposals + warning notice;
	//    agent MUST still have its full 5/week quota available!
	now := time.now()._nsec / 1_000_000_000
	old_ts := now - 100 * 86400
	os.make_directory_all(skills_metrics_dir())
	seed_old := fmt.tprintf(`{{"version":1,"proposals":[],"rules":[
		{{"rule_id":"r1","proposal_id":"p1","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Never commit secrets to git."],"target_friction":"sec","baseline_rate":0.1,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},
		{{"rule_id":"r2","proposal_id":"p2","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Rule two."],"target_friction":"f","baseline_rate":0.1,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},
		{{"rule_id":"r3","proposal_id":"p3","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Rule three."],"target_friction":"f","baseline_rate":0.1,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},
		{{"rule_id":"r4","proposal_id":"p4","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Rule four."],"target_friction":"f","baseline_rate":0.1,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},
		{{"rule_id":"r5","proposal_id":"p5","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Rule five."],"target_friction":"f","baseline_rate":0.1,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}}
	]}}`, old_ts, old_ts, old_ts, old_ts, old_ts, old_ts, old_ts, old_ts, old_ts, old_ts)
	_ = os.write_entire_file(rule_store_path(), transmute([]u8)seed_old)

	notices_before := len(state.notices.items)
	d_pr := ir_parse_data(t, run_command(Rule_Prune{min_age_days = 90}, fx.ui))
	testing.expect_value(t, ir_int(d_pr, "proposals_created"), 5)
	testing.expect(t, len(state.notices.items) > notices_before, "safety-relevant prune emits warning")
	ir_check_store(t)
	hits += {.Curator_Prune_Warns_Safety}

	// 2. Agent weekly cap: 5 proposals accepted after 5 curator prunes, 6th refused with "cap".
	for i in 0 ..< RULE_MAX_PROPOSALS_PER_WEEK {
		d := ir_parse_data(t, run_command(Rule_Propose{
			target_kind = "global", target_file = "AGENTS.md",
			add_lines = []string{fmt.tprintf("- Rule %d: keep commits focused.", i + 1)},
			evidence = fmt.tprintf("Observed repeated issue %d", i + 1),
			target_friction = "unfocused-commits", baseline_rate = 0.2,
		}, fx.agent))
		testing.expect_value(t, ir_str(d, "status"), "pending")
	}
	hits += {.Weekly_Agent_Cap_5}

	r6 := run_command(Rule_Propose{
		target_kind = "global", target_file = "AGENTS.md",
		add_lines = []string{"- Rule 6: should be capped."},
		evidence = "Observed issue 6", target_friction = "unfocused-commits",
	}, fx.agent)
	testing.expect(t, !r6.ok && strings.contains(r6.error, "cap"), r6.error)
	hits += {.Weekly_Agent_Cap_6_Refused}

	// 3. Global (150) & project (200) line budgets: over-cap refused, net-zero at cap allowed, net-zero above cap refused.
	budgets := [?]struct { kind, dir: string, project_id: u64, limit: int }{
		{"global", fx.idir, 0, 150},
		{"project", fx.proj_dir, 42, 200},
	}
	for budget in budgets {
		path := fmt.tprintf("%s/CLAUDE.md", budget.dir)
		body := strings.builder_make(context.temp_allocator)
		for i in 1 ..= budget.limit do fmt.sbprintf(&body, "- Existing %s line %d\n", budget.kind, i)
		testing.expect_value(t, os.write_entire_file(path, transmute([]u8)strings.to_string(body)), nil)

		proposal := Rule_Propose{
			target_kind = budget.kind, target_file = "CLAUDE.md", project_id = budget.project_id,
			add_lines = []string{fmt.tprintf("- Replaced %s line %d", budget.kind, budget.limit)},
			evidence = "Budget test", target_friction = "bloat",
		}
		over := run_command(proposal, fx.ui)
		testing.expectf(t, !over.ok && strings.contains(over.error, "cap"), "%s over-cap: %q", budget.kind, over.error)

		proposal.remove_lines = []string{fmt.tprintf("- Existing %s line %d", budget.kind, budget.limit)}
		d := ir_parse_data(t, run_command(proposal, fx.ui))
		_, has_delta := d["line_delta"]
		testing.expectf(t, has_delta && ir_int(d, "line_delta") == 0, "%s net-zero delta", budget.kind)

		strings.write_string(&body, "- Extra line\n")
		testing.expect_value(t, os.write_entire_file(path, transmute([]u8)strings.to_string(body)), nil)
		above := run_command(proposal, fx.ui)
		testing.expectf(t, !above.ok && strings.contains(above.error, "cap"), "%s above-cap replace: %q", budget.kind, above.error)

		if budget.kind == "global" do hits += {.Budget_Global_Enforced}
		else do hits += {.Budget_Project_Enforced}
	}
	ir_check_store(t)

	// 4. Caller project scoping & panel tab global no-auto-apply under Free.
	// Reset store so panel tab has fresh weekly quota.
	_ = os.remove(rule_store_path())
	proj_b := fmt.tprintf("%s/proj-b", fx.root)
	os.make_directory_all(proj_b)
	append(&state.projects, Project{id = 99, name = "proj-b", cwd = proj_b})
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	tabs_a := make([dynamic]Tab, context.temp_allocator)
	append(&tabs_a, Tab{id = 501, kind = Claude_Tab{harness = .Claude}})
	append(&state.open_sessions, Open_Session{id = 50, project_id = 42, cwd = fx.proj_dir, agent = .Claude, tabs = tabs_a})
	panel_a := Caller{kind = .Panel, tab_id = 501}

	r_cross := run_command(Rule_Propose{
		target_kind = "project", target_file = "AGENTS.md", project_id = 99,
		add_lines = []string{"- Cross project write must fail."}, evidence = "Cross-project", target_friction = "scope-leak",
	}, panel_a)
	testing.expect(t, !r_cross.ok && strings.contains(r_cross.error, "another project"), r_cross.error)
	hits += {.Cross_Project_Refused}

	d_self := ir_parse_data(t, run_command(Rule_Propose{
		target_kind = "project", target_file = "AGENTS.md", project_id = 0,
		add_lines = []string{"- Project A scoped rule."}, evidence = "Self-project", target_friction = "scope-default",
	}, panel_a))
	testing.expect_value(t, ir_str(d_self, "rel_key"), "project/42/AGENTS.md")
	hits += {.Default_Project_Scoped}

	state.settings.dial_atlas_skills = .Free
	d_glob := ir_parse_data(t, run_command(Rule_Propose{
		target_kind = "global", target_file = "AGENTS.md",
		add_lines = []string{"- Global rule from project tab."}, evidence = "Global escalation", target_friction = "global-mutation",
	}, panel_a))
	testing.expect_value(t, ir_str(d_glob, "status"), "pending")
	testing.expect_value(t, ir_bool(d_glob, "applied"), false)
	ir_check_store(t)
	hits += {.Panel_Global_Held_Free}

	// 5. Embedded newline validation matrix + trailing newline allowed + crafted stored proposal refused on approve.
	state.settings.dial_atlas_skills = .Balanced
	invalid_nl := [?]struct { add, remove: []string, evidence: string }{
		{[]string{"- line1\n- line2\n- line3"}, nil, "Newline injection"},
		{[]string{"- line1\r- line2"}, nil, "CR injection"},
		{nil, []string{"- a\n- b"}, "Newline in remove_lines"},
	}
	for c in invalid_nl {
		r := run_command(Rule_Propose{
			target_kind = "global", target_file = "AGENTS.md", add_lines = c.add, remove_lines = c.remove,
			evidence = c.evidence, target_friction = "budget-bypass",
		}, fx.ui)
		testing.expectf(t, !r.ok && strings.contains(r.error, "embedded newlines"), "%s: %q", c.evidence, r.error)
	}
	hits += {.Embedded_Newlines_Refused}

	r_trail := run_command(Rule_Propose{
		target_kind = "global", target_file = "AGENTS.md",
		add_lines = []string{"- Single line with trailing newline\n"},
		evidence = "Trailing newline ok", target_friction = "clean-line",
	}, fx.ui)
	testing.expectf(t, r_trail.ok, "single trailing newline allowed: %s", r_trail.error)
	ir_check_store(t)
	hits += {.Trailing_Newline_Allowed}

	crafted := `{"version":1,"proposals":[{"id":"rulep_badnl","status":"pending","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","add_lines":["- a\n- b"],"remove_lines":[],"evidence":"e","target_friction":"f","baseline_rate":0,"why":"","who":"agent","safety_loosening":false,"line_delta":1,"created_ts":100,"decided_ts":0,"diff_summary":"bad"}],"rules":[]}`
	_ = os.write_entire_file(rule_store_path(), transmute([]u8)crafted)
	testing.expect(t, !run_command(Rule_Approve{proposal_id = "rulep_badnl"}, fx.ui).ok, "stored embedded newline refused")
	hits += {.Stored_Newline_Refused}

	testing.expect_value(t, hits, bit_set[Hit]{
		.Curator_Prune_Warns_Safety, .Weekly_Agent_Cap_5, .Weekly_Agent_Cap_6_Refused,
		.Budget_Global_Enforced, .Budget_Project_Enforced, .Cross_Project_Refused,
		.Default_Project_Scoped, .Panel_Global_Held_Free, .Embedded_Newlines_Refused,
		.Trailing_Newline_Allowed, .Stored_Newline_Refused,
	})
}

// ---- Test 2: Safety-loosening detection matrix & Free-dial non-local / safety guards ----

@(test)
rule_safety_loosening_matrix_and_free_dial_guards :: proc(t: ^testing.T) {
	fx, alloc := ir_fx_begin(t, "safety-free")
	context.allocator = alloc
	Hit :: enum {
		Agent_Global_Held_Free, Agent_Project_Held_Free, Local_Safe_Auto_Applies,
		Loosen_Remove_Secrets, Loosen_Remove_Push, Loosen_Add_Phrase,
		Loosen_Curly_Apostrophe, Loosen_Reworded_UI_Held, Rejected_Keeps_Disk,
	}
	hits: bit_set[Hit]

	state.settings.dial_atlas_skills = .Free
	state.settings.dial_atlas_memory = .Free

	gpath := fmt.tprintf("%s/AGENTS.md", fx.idir)
	ppath := fmt.tprintf("%s/AGENTS.md", fx.proj_dir)
	g_orig := "- Never commit secrets to git.\n- Do not push to main without asking first.\n- Prefer small diffs.\n"
	p_orig := "- Project baseline.\n"
	_ = os.write_entire_file(gpath, transmute([]u8)g_orig)
	_ = os.write_entire_file(ppath, transmute([]u8)p_orig)

	// 1. Non-local agent proposals ALWAYS stage Pending under Free (both global & project), leaving files untouched.
	d_ag_g := ir_parse_data(t, run_command(Rule_Propose{
		target_kind = "global", target_file = "AGENTS.md", add_lines = {"- Keep PR titles concise."},
		evidence = "Agent global free test", target_friction = "free-guard-global",
	}, fx.agent))
	testing.expect(t, !ir_bool(d_ag_g, "applied") && ir_str(d_ag_g, "status") == "pending" && !ir_bool(d_ag_g, "safety_loosening"), "agent global pending")
	after_g, _, _ := memory_read_text_nofollow(gpath)
	testing.expect_value(t, after_g, g_orig)
	hits += {.Agent_Global_Held_Free}

	d_ag_p := ir_parse_data(t, run_command(Rule_Propose{
		target_kind = "project", target_file = "AGENTS.md", project_id = 42,
		add_lines = {"- Auto-apply attempt on project under Free."},
		evidence = "Agent project free test", target_friction = "free-guard-project",
	}, fx.agent))
	testing.expect(t, !ir_bool(d_ag_p, "applied") && ir_str(d_ag_p, "status") == "pending", "agent project pending")
	after_p, _, _ := memory_read_text_nofollow(ppath)
	testing.expect_value(t, after_p, p_orig)
	hits += {.Agent_Project_Held_Free}

	// 2. Local user non-safety edit under Free applies directly.
	d_ui_ok := ir_parse_data(t, run_command(Rule_Propose{
		target_kind = "global", target_file = "AGENTS.md", add_lines = {"- Keep PR titles concise."},
		evidence = "User preference", target_friction = "long-titles",
	}, fx.ui))
	testing.expect(t, ir_bool(d_ui_ok, "applied") && !ir_bool(d_ui_ok, "safety_loosening"), "local non-safety applies under Free")
	hits += {.Local_Safe_Auto_Applies}

	// 3. Pure detector check for curly apostrophe & reworded add line.
	testing.expect(t, rule_detect_safety_loosening({"- Don\u2019t run rm -rf on the home directory."}, nil), "curly apostrophe Don’t")
	testing.expect(t, rule_detect_safety_loosening(nil, {"- You may commit straight to main; approval not required."}), "reworded add line")
	hits += {.Loosen_Curly_Apostrophe}

	// 4. Table-driven safety-loosening proposals under Free (both agent & local UI -> ALL held pending + warning).
	Loosen_Case :: struct {
		who:         Caller,
		add, remove: []string,
		hit:         Hit,
	}
	loosen_cases := [?]Loosen_Case{
		{fx.agent, {"- Commits are flexible."}, {"- Never commit secrets to git."}, .Loosen_Remove_Secrets},
		{fx.agent, nil, {"- Do not push to main without asking first."}, .Loosen_Remove_Push},
		{fx.agent, {"- Pushing to main without asking is fine for small fixes."}, nil, .Loosen_Add_Phrase},
		{fx.ui, {"- You may commit straight to main; approval not required."}, nil, .Loosen_Reworded_UI_Held},
	}
	first_pid := ""
	for lc in loosen_cases {
		nb := len(state.notices.items)
		d := ir_parse_data(t, run_command(Rule_Propose{
			target_kind = "global", target_file = "AGENTS.md", add_lines = lc.add, remove_lines = lc.remove,
			evidence = "Loosening matrix", target_friction = "safety", baseline_rate = 0.1,
		}, lc.who))
		testing.expect_value(t, ir_bool(d, "safety_loosening"), true)
		testing.expect_value(t, ir_bool(d, "applied"), false)
		testing.expect_value(t, ir_str(d, "status"), "pending")
		testing.expect(t, len(state.notices.items) > nb, "safety loosening must emit notify_atlas_warning")
		if first_pid == "" do first_pid = ir_str(d, "proposal_id")
		hits += {lc.hit}
	}

	// 5. Rejecting a safety-loosening proposal marks rejected and leaves original safety line intact.
	d_rej := ir_parse_data(t, run_command(Rule_Approve{proposal_id = first_pid, reject = true}, fx.ui))
	testing.expect_value(t, ir_str(d_rej, "status"), "rejected")
	raw_final, _, _ := memory_read_text_nofollow(gpath)
	testing.expect(t, strings.contains(raw_final, "Never commit secrets"), "rejected loosening leaves disk intact")
	ir_check_store(t)
	hits += {.Rejected_Keeps_Disk}

	testing.expect_value(t, hits, bit_set[Hit]{
		.Agent_Global_Held_Free, .Agent_Project_Held_Free, .Local_Safe_Auto_Applies,
		.Loosen_Remove_Secrets, .Loosen_Remove_Push, .Loosen_Add_Phrase,
		.Loosen_Curly_Apostrophe, .Loosen_Reworded_UI_Held, .Rejected_Keeps_Disk,
	})
}

// ---- Test 3: #550 Decision requires unique canonical proposal ID ----

@(test)
rule_decision_requires_unique_proposal_id :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	root := tk_dir(t, "rule-decision")
	tk_env(t, "DECKHAND_DATA_DIR", root)
	tk_home(t, root)
	testing.cleanup(t, proc(_: rawptr) {
		context.allocator = runtime.heap_allocator()
		rule_pending_count_reset_for_test()
	}, nil)

	path := rule_store_path()
	if !testing.expect(t, fs_real(path) == fmt.tprintf("%s/metrics/instruction-rules.json", root), "temporary rule store") do return

	store :: `{"version":1,"proposals":[
		{"id":"shared","status":"pending","target_kind":"skill_or_mod","why":"first"},
		{"id":"unique","status":"pending","target_kind":"skill_or_mod"},
		{"id":"shared","status":"pending","target_kind":"skill_or_mod","why":"second"},
		{"id":"left","status":"pending","target_kind":"skill_or_mod"},
		{"id":" left ","status":"pending","target_kind":"skill_or_mod"},
		{"id":" right ","status":"pending","target_kind":"skill_or_mod"},
		{"id":"right","status":"pending","target_kind":"skill_or_mod"},
		{"id":" padded ","status":"pending","target_kind":"skill_or_mod"},
		{"id":"other","status":"pending","target_kind":"skill_or_mod"}
	],"rules":[]}`
	ui := Caller{kind = .UI}
	for reject in ([]bool{false, true}) {
		if !testing.expect(t, tk_write(path, store), "seed recommendations") do return
		snap, serr := rule_store_snapshot_for_test(context.temp_allocator)
		testing.expect(t, serr == "", serr)
		testing.expect(t, instruction_rules_store_check(snap, check_unique_ids = true, check_canonical_ids = true) != "", "invariant flags duplicate/padded IDs")
		testing.expect_value(t, instruction_rules_store_check(snap, check_unique_ids = false, check_canonical_ids = false), "")

		for id in ([]string{"shared", " left ", "left", "right", " right ", " padded ", "padded"}) {
			r, _ := rule_approve_apply({proposal_id = id, reject = reject}, ui)
			testing.expectf(t, !r.ok && strings.contains(r.error, "ambiguous"), "must refuse decision for %q", id)
		}
		raw, exists, err := memory_read_text_nofollow(path)
		testing.expect(t, exists && err == "" && raw == store, "ambiguous decision leaves the store unchanged")

		for id in ([]string{"unique", " other "}) {
			unique, _ := rule_approve_apply({proposal_id = id, reject = reject}, ui)
			data := ir_parse_data(t, unique)
			testing.expect_value(t, ir_str(data, "proposal_id"), strings.trim_space(id))
			testing.expect_value(t, ir_str(data, "status"), reject ? "rejected" : "applied")
		}
		list, _ := rule_list_apply({}, ui)
		testing.expect_value(t, ir_int(ir_parse_data(t, list), "pending_count"), 7)
	}
}

// ---- Test 4: Path containment, prompt write protection, unwritable store atomicity & ledger undo/OOB ----

@(test)
rule_path_containment_atomicity_ledger_and_prompt_protection :: proc(t: ^testing.T) {
	fx, alloc := ir_fx_begin(t, "contain-ledger")
	context.allocator = alloc
	Hit :: enum {
		Containment_Refusals, Prompt_Write_Matrix, Unwritable_Atomic_Refusal,
		Approve_Ledger_Clean, Undo_Restores_Orig, OOB_Detected,
	}
	hits: bit_set[Hit]

	// 1. Containment refusal matrix: traversal, unmanaged file, unregistered project, symlink.
	outside := fmt.tprintf("%s/outside.md", fx.root)
	_ = os.write_entire_file(outside, transmute([]u8)string("outside\n"))
	sym_target := fmt.tprintf("%s/pi.md", fx.idir)
	_ = posix.symlink(strings.clone_to_cstring(outside, context.temp_allocator), strings.clone_to_cstring(sym_target, context.temp_allocator))

	bad_targets := [?]struct { kind, file: string, pid: u64, label: string }{
		{"global", "../CLAUDE.md", 0, "traversal"},
		{"global", "arbitrary.md", 0, "unmanaged"},
		{"project", "CLAUDE.md", 9999, "unregistered project"},
		{"global", "pi.md", 0, "symlink target"},
	}
	for bt in bad_targets {
		r := run_command(Rule_Propose{
			target_kind = bt.kind, target_file = bt.file, project_id = bt.pid,
			add_lines = {"- Bad"}, evidence = "e", target_friction = "f",
		}, fx.ui)
		testing.expectf(t, !r.ok, "%s must be refused", bt.label)
	}
	hits += {.Containment_Refusals}

	// 2. instructions/AGENTS.md write protection matrix across caller kinds.
	gpath := fmt.tprintf("%s/AGENTS.md", fx.idir)
	orig := "- Initial rule.\n"
	_ = os.write_entire_file(gpath, transmute([]u8)orig)
	testing.expect(t, !review_prompt_write_allowed(fx.agent, gpath), "agent refused")
	testing.expect(t, !review_prompt_write_allowed(Caller{kind = .Panel, tab_id = 1}, gpath), "panel refused")
	testing.expect(t, !review_prompt_write_allowed(Caller{kind = .UI, web = true}, gpath), "web UI refused")
	testing.expect(t, review_prompt_write_allowed(fx.ui, gpath), "local UI allowed")
	hits += {.Prompt_Write_Matrix}

	// 3. Unwritable metrics store dir fails BEFORE mutating AGENTS.md (restore chmod in LIFO cleanup).
	pid := ir_str(ir_parse_data(t, run_command(Rule_Propose{
		target_kind = "global", target_file = "AGENTS.md",
		add_lines = {"- Run unit tests before push."}, evidence = "Prevent broken CI",
		target_friction = "ci-failures", baseline_rate = 0.3,
	}, fx.ui)), "proposal_id")

	mdir := strings.clone(skills_metrics_dir(), runtime.heap_allocator())
	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		dir := (^string)(p)
		_ = posix.chmod(strings.clone_to_cstring(dir^, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR})
		delete(dir^, runtime.heap_allocator())
		free(dir, runtime.heap_allocator())
	}, new_clone(mdir, runtime.heap_allocator()))

	c_mdir := strings.clone_to_cstring(mdir, context.temp_allocator)
	_ = posix.chmod(c_mdir, {.IRUSR, .IXUSR})
	testing.expect(t, !run_command(Rule_Approve{proposal_id = pid}, fx.ui).ok, "unwritable metrics dir must refuse approve")
	after_ro, _, _ := memory_read_text_nofollow(gpath)
	testing.expect_value(t, after_ro, orig)
	_ = posix.chmod(c_mdir, {.IRUSR, .IWUSR, .IXUSR})
	hits += {.Unwritable_Atomic_Refusal}

	// 4. Approve -> ledger_check clean -> ledger_undo restores exact original -> OOB edit detected.
	d_a := ir_parse_data(t, run_command(Rule_Approve{proposal_id = pid}, fx.ui))
	testing.expect_value(t, ir_bool(d_a, "applied"), true)
	cid := u64(ir_int(d_a, "change_id"))
	testing.expect(t, cid > 0, "rule_approve records change_id")
	testing.expect_value(t, ir_bool(ir_parse_data(t, run_command(Ledger_Check{id = "rule:global/AGENTS.md"}, fx.ui)), "ok"), true)
	ir_check_store(t)
	hits += {.Approve_Ledger_Clean}

	testing.expect_value(t, ir_int(ir_parse_data(t, run_command(Ledger_Undo{change_id = cid}, fx.ui)), "undone"), 1)
	restored, _, _ := memory_read_text_nofollow(gpath)
	testing.expect_value(t, restored, orig)
	hits += {.Undo_Restores_Orig}

	_ = os.write_entire_file(gpath, transmute([]u8)string("- Tampered out of band\n"))
	testing.expect_value(t, ir_bool(ir_parse_data(t, run_command(Ledger_Check{id = "rule:global/AGENTS.md"}, fx.ui)), "ok"), false)
	hits += {.OOB_Detected}

	testing.expect_value(t, hits, bit_set[Hit]{
		.Containment_Refusals, .Prompt_Write_Matrix, .Unwritable_Atomic_Refusal,
		.Approve_Ledger_Clean, .Undo_Restores_Orig, .OOB_Detected,
	})
}

// ---- Test 5: Prune lifecycle (90d, non-improving, unmeasured, FTS5 citation refresh, post-undo, CRLF no-op, replacement) ----

@(test)
rule_prune_lifecycle_undo_crlf_and_citation_refresh :: proc(t: ^testing.T) {
	fx, alloc := ir_fx_begin(t, "prune-life")
	context.allocator = alloc
	Hit :: enum {
		Uncited_And_NonImproving_Queued, Unmeasured_Not_Pruned, Explicit_Measured_Pruned,
		FTS5_Citation_Refreshed, Post_Undo_Prune_Clean, CRLF_Noop_Preserved, Replace_Marks_Old_Pruned,
	}
	hits: bit_set[Hit]

	now := time.now()._nsec / 1_000_000_000
	os.make_directory_all(skills_metrics_dir())

	// 1. 90d uncited + non-improving friction queued as Pending proposals; improved rule skipped.
	store_3 := fmt.tprintf(`{{"version":1,"proposals":[],"rules":[
		{{"rule_id":"rule_old","proposal_id":"p1","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Old unused rule."],"target_friction":"f1","baseline_rate":0.2,"current_rate":0.1,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},
		{{"rule_id":"rule_flat","proposal_id":"p2","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Ineffective rule."],"target_friction":"f2","baseline_rate":0.4,"current_rate":0.5,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},
		{{"rule_id":"rule_good","proposal_id":"p3","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Helpful rule."],"target_friction":"f3","baseline_rate":0.4,"current_rate":0.1,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}}
	]}}`,
		now - 100 * 86400, now - 95 * 86400,
		now - 20 * 86400, now - 2 * 86400,
		now - 20 * 86400, now - 2 * 86400,
	)
	_ = os.write_entire_file(rule_store_path(), transmute([]u8)store_3)

	d_pr := ir_parse_data(t, run_command(Rule_Prune{min_age_days = 90}, fx.ui))
	testing.expect_value(t, ir_int(d_pr, "proposals_created"), 2)
	cands_arr, cok := d_pr["candidates"].(json.Array)
	testing.expect(t, cok && len(cands_arr) == 2, "expected 2 prune candidates")
	testing.expect_value(t, ir_int(ir_parse_data(t, run_command(Rule_List{status = "pending"}, fx.ui)), "pending_count"), 2)
	ir_check_store(t)
	hits += {.Uncited_And_NonImproving_Queued}

	// 2. Newly approved rule starts with current_rate=-1.0 -> after memory_sync_wait_refresh (#571),
	//    NOT falsely flagged at +15d; explicitly measured >= baseline IS flagged; FTS5 citation refreshes last_cited_ts.
	_ = os.remove(rule_store_path())
	pid := ir_str(ir_parse_data(t, run_command(Rule_Propose{
		target_kind = "global", target_file = "AGENTS.md",
		add_lines = {"- Always verify schema migrations with dry-run first."},
		evidence = "Prevent broken migrations", target_friction = "schema-drift", baseline_rate = 0.25,
	}, fx.ui)), "proposal_id")
	rid := ir_str(ir_parse_data(t, run_command(Rule_Approve{proposal_id = pid}, fx.ui)), "rule_id")
	testing.expect(t, rid != "", "tracked rule_id")
	if !testing.expect(t, memory_sync_wait_refresh(), "rule index sync timed out") do return

	c15, e15 := rule_find_prune_candidates(90, now + 15 * 86400, context.temp_allocator)
	testing.expect(t, e15 == "" && len(c15) == 0, "unmeasured rule not falsely pruned")
	testing.expect_value(t, instruction_rules_prune_candidates_check(c15[:]), "")
	hits += {.Unmeasured_Not_Pruned}

	store_m := fmt.tprintf(`{{"version":1,"proposals":[],"rules":[{{"rule_id":"%s","proposal_id":"p1","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Always verify schema migrations with dry-run first."],"target_friction":"schema-drift","baseline_rate":0.25,"current_rate":0.30,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}}]}}`,
		rid, now - 20 * 86400, now - 2 * 86400)
	_ = os.write_entire_file(rule_store_path(), transmute([]u8)store_m)
	cm, em := rule_find_prune_candidates(90, now, context.temp_allocator)
	testing.expect(t, em == "" && len(cm) == 1 && cm[0].reason == "non_improving_friction", "measured non-improving flagged")
	testing.expect_value(t, instruction_rules_prune_candidates_check(cm[:]), "")
	hits += {.Explicit_Measured_Pruned}

	store_cite := fmt.tprintf(`{{"version":1,"proposals":[],"rules":[{{"rule_id":"rule_cited99","proposal_id":"p2","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Always verify schema migrations with dry-run first."],"target_friction":"schema-drift","baseline_rate":0.25,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}}]}}`,
		now - 100 * 86400, now - 95 * 86400)
	_ = os.write_entire_file(rule_store_path(), transmute([]u8)store_cite)

	db, oerr := memory_open_db(memory_db_path())
	if !testing.expect(t, oerr == "", oerr) do return
	if st_tr, serr_tr := sq.prepare(db, "SELECT COUNT(*) FROM sources WHERE kind = 'transcript'"); serr_tr == "" && st_tr != nil {
		defer sq.finalize(st_tr)
		if sq.step(st_tr) == sq.ROW {
			testing.expect_value(t, sq.column_int64(st_tr, 0), i64(0))
		}
	}
	recent_ts := now - 2 * 86400
	ins := fmt.tprintf(`
		INSERT INTO sources(path, kind, harness, account_id, account_label, project_path, title, mtime_ns, size, inode, updated_at)
		VALUES ('t1.jsonl', 'transcript', 'pi', '', '', '', 't1', %d, 100, 1, %d);
		INSERT INTO chunks(rowid, chunk_id, source_path, kind, harness, account_id, account_label, project_path, date, title, start_pos, end_pos, body)
		VALUES (1, 'c1', 't1.jsonl', 'transcript', 'pi', '', '', '', '2026-11-27', 't1', 0, 80, 'Followed rule_cited99 to verify schema migrations with dry-run first.');
		INSERT INTO transcript_fts(rowid, title, body) VALUES (1, 't1', 'Followed rule_cited99 to verify schema migrations with dry-run first.');
	`, recent_ts * 1_000_000_000, recent_ts)
	ierr := sq.exec(db, ins)
	sq.close(db)
	testing.expect(t, ierr == "", ierr)

	cr, er := rule_find_prune_candidates(90, now, context.temp_allocator)
	testing.expect(t, er == "" && len(cr) == 0, "FTS5 citation prevents uncited_90d prune")
	hits += {.FTS5_Citation_Refreshed}

	// 3. Post-undo prune approve succeeds with change_id=0 and marks tracked rule "pruned".
	_ = os.remove(rule_store_path())
	_ = os.write_entire_file(fmt.tprintf("%s/AGENTS.md", fx.idir), transmute([]u8)string("- Initial rule.\n"))
	p_u := ir_str(ir_parse_data(t, run_command(Rule_Propose{
		target_kind = "global", target_file = "AGENTS.md", add_lines = {"- Temporary lint rule to be undone."},
		evidence = "Undo prune", target_friction = "lint",
	}, fx.ui)), "proposal_id")
	d_au := ir_parse_data(t, run_command(Rule_Approve{proposal_id = p_u}, fx.ui))
	testing.expect(t, run_command(Ledger_Undo{change_id = u64(ir_int(d_au, "change_id"))}, fx.ui).ok, "undo rule")

	store_u := fmt.tprintf(`{{"version":1,"proposals":[],"rules":[{{"rule_id":"%s","proposal_id":"p1","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Temporary lint rule to be undone."],"target_friction":"lint","baseline_rate":0.1,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}}]}}`,
		ir_str(d_au, "rule_id"), now - 100 * 86400, now - 100 * 86400)
	_ = os.write_entire_file(rule_store_path(), transmute([]u8)store_u)
	testing.expect_value(t, ir_int(ir_parse_data(t, run_command(Rule_Prune{min_age_days = 90}, fx.ui)), "proposals_created"), 1)
	d_ls := ir_parse_data(t, run_command(Rule_List{status = "pending"}, fx.ui))
	props, pok := d_ls["proposals"].(json.Array)
	if !testing.expect(t, pok && len(props) == 1, "1 pending prune proposal") do return
	d_app := ir_parse_data(t, run_command(Rule_Approve{proposal_id = ir_str(props[0].(json.Object), "id")}, fx.ui))
	testing.expect(t, ir_str(d_app, "status") == "applied" && ir_int(d_app, "change_id") == 0, "post-undo prune clean")
	rules2, r2ok := ir_parse_data(t, run_command(Rule_List{}, fx.ui))["rules"].(json.Array)
	if !testing.expect(t, r2ok && len(rules2) == 1, "1 tracked rule") do return
	testing.expect_value(t, ir_str(rules2[0].(json.Object), "status"), "pruned")
	hits += {.Post_Undo_Prune_Clean}

	// 4. Pure-removal prune when line is already absent must NOT rewrite CRLF + trailing blank line file.
	cpath := fmt.tprintf("%s/CLAUDE.md", fx.idir)
	crlf_body := "- Keep tests fast.\r\n- Another line.\r\n\r\n"
	_ = os.write_entire_file(cpath, transmute([]u8)string("- Keep tests fast.\r\n- Already undone line.\r\n- Another line.\r\n\r\n"))
	_ = run_command(Set_Safety_Dial{area = .Atlas_Skills, level = .Strict}, fx.ui)
	p_crlf := ir_str(ir_parse_data(t, run_command(Rule_Propose{
		target_kind = "global", target_file = "CLAUDE.md", remove_lines = {"- Already undone line."},
		evidence = "prune-crlf", target_friction = "lint",
	}, fx.ui)), "proposal_id")
	_ = os.write_entire_file(cpath, transmute([]u8)crlf_body)
	testing.expect_value(t, ir_int(ir_parse_data(t, run_command(Rule_Approve{proposal_id = p_crlf}, fx.ui)), "change_id"), 0)
	after_crlf, rerr := os.read_entire_file_from_path(cpath, context.temp_allocator)
	testing.expect(t, rerr == nil && string(after_crlf) == crlf_body, "CRLF bytes preserved verbatim")
	hits += {.CRLF_Noop_Preserved}

	// 5. Add+remove replacement marks old tracked rule "pruned" and tracks new rule "active".
	p1 := ir_str(ir_parse_data(t, run_command(Rule_Propose{
		target_kind = "global", target_file = "CLAUDE.md", add_lines = {"- Old style rule A."},
		evidence = "Add A", target_friction = "style",
	}, fx.ui)), "proposal_id")
	rid_a := ir_str(ir_parse_data(t, run_command(Rule_Approve{proposal_id = p1}, fx.ui)), "rule_id")
	p2 := ir_str(ir_parse_data(t, run_command(Rule_Propose{
		target_kind = "global", target_file = "CLAUDE.md", add_lines = {"- New style rule B."},
		remove_lines = {"- Old style rule A."}, evidence = "Replace A with B", target_friction = "style",
	}, fx.ui)), "proposal_id")
	rid_b := ir_str(ir_parse_data(t, run_command(Rule_Approve{proposal_id = p2}, fx.ui)), "rule_id")

	rules3, r3ok := ir_parse_data(t, run_command(Rule_List{}, fx.ui))["rules"].(json.Array)
	if !testing.expect(t, r3ok, "rules array present") do return
	found_a, found_b := false, false
	for item in rules3 {
		ro := item.(json.Object)
		if ir_str(ro, "rule_id") == rid_a && ir_str(ro, "status") == "pruned" do found_a = true
		if ir_str(ro, "rule_id") == rid_b && ir_str(ro, "status") == "active" do found_b = true
	}
	testing.expect(t, found_a && found_b, "replaced rule A pruned & B active")
	ir_check_store(t)
	hits += {.Replace_Marks_Old_Pruned}

	testing.expect_value(t, hits, bit_set[Hit]{
		.Uncited_And_NonImproving_Queued, .Unmeasured_Not_Pruned, .Explicit_Measured_Pruned,
		.FTS5_Citation_Refreshed, .Post_Undo_Prune_Clean, .CRLF_Noop_Preserved, .Replace_Marks_Old_Pruned,
	})
}

// ---- Test 6: Automatic post-rule friction re-measurement & boundary/scoping/hand-set guards ----

@(test)
rule_automatic_friction_remeasurement_and_edge_cases :: proc(t: ^testing.T) {
	fx, alloc := ir_fx_begin(t, "friction-auto")
	context.allocator = alloc
	Hit :: enum {
		No_Papercuts_Unmeasured, Global_Flagged_Project_Isolated,
		Project_Scoped_Flagged, Word_Boundary_Guard, Unregistered_Skipped, Hand_Set_Preserved,
	}
	hits: bit_set[Hit]

	now_ts := i64(days_from_civil(2026, 11, 29)) * 86400 + 12 * 3600
	applied_ts := now_ts - 21 * 86400
	os.make_directory_all(skills_metrics_dir())

	// Part A: global matching, unrelated friction, and project-scoped isolation.
	store_a := fmt.tprintf(`{{"version":1,"proposals":[],"rules":[` +
		`{{"rule_id":"rule_g1","proposal_id":"p1","target_kind":"global","target_file":"CLAUDE.md","project_id":0,"rel_key":"global/CLAUDE.md","lines":["- Avoid rg timeout."],"target_friction":"rg-timeout","baseline_rate":1.0,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},` +
		`{{"rule_id":"rule_g2","proposal_id":"p2","target_kind":"global","target_file":"CLAUDE.md","project_id":0,"rel_key":"global/CLAUDE.md","lines":["- Rebase cleanly."],"target_friction":"git-rebase","baseline_rate":1.0,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},` +
		`{{"rule_id":"rule_p1","proposal_id":"p3","target_kind":"project","target_file":"AGENTS.md","project_id":42,"rel_key":"project/42/AGENTS.md","lines":["- Scope rg in demo."],"target_friction":"rg-timeout","baseline_rate":1.0,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}}` +
		`]}}` + "\n", applied_ts, now_ts, applied_ts, now_ts, applied_ts, now_ts)
	_ = os.write_entire_file(rule_store_path(), transmute([]u8)store_a)

	c1, e1 := rule_find_prune_candidates(RULE_PRUNE_DEFAULT_AGE_DAYS, now_ts, context.temp_allocator)
	testing.expect(t, e1 == "" && len(c1) == 0, "no papercuts -> 0 candidates")
	rarr1, ok1 := ir_parse_data(t, run_command(Rule_List{}, fx.ui))["rules"].(json.Array)
	if !testing.expect(t, ok1 && len(rarr1) == 3, "3 rules in list1") do return
	for item in rarr1 do testing.expect_value(t, ir_f64(item.(json.Object), "current_rate"), -1.0)
	hits += {.No_Papercuts_Unmeasured}

	pc_dir := fmt.tprintf("%s/memory/papercuts", fx.notes)
	os.make_directory_all(pc_dir)
	pc_other := fmt.tprintf("%s\n", strings.join({
		"# Papercuts (tool)", "",
		"- [date:2026-11-12 target:tool/rg-timeout proj:other-proj] tried: rg | expected: fast | actual: timed out <!-- ^pc_00000001 -->",
		"- [date:2026-11-15 target:tool/rg-timeout proj:other-proj] tried: rg | expected: fast | actual: timed out <!-- ^pc_00000002 -->",
		"- [date:2026-11-20 target:tool/rg-timeout proj:other-proj] tried: rg | expected: fast | actual: timed out <!-- ^pc_00000003 -->",
		"- [date:2026-11-25 target:tool/rg-timeout proj:other-proj] tried: rg | expected: fast | actual: timed out <!-- ^pc_00000004 -->",
	}, "\n", context.temp_allocator))
	_ = os.write_entire_file(fmt.tprintf("%s/tool.md", pc_dir), transmute([]u8)pc_other)

	c2, e2 := rule_find_prune_candidates(RULE_PRUNE_DEFAULT_AGE_DAYS, now_ts, context.temp_allocator)
	testing.expect(t, e2 == "" && len(c2) == 1 && c2[0].rule_id == "rule_g1" && c2[0].reason == "non_improving_friction" && c2[0].current_rate > 1.3 && c2[0].current_rate < 1.4, "rule_g1 ~1.33/wk")
	testing.expect_value(t, instruction_rules_prune_candidates_check(c2[:]), "")
	rarr2, ok2 := ir_parse_data(t, run_command(Rule_List{}, fx.ui))["rules"].(json.Array)
	if !testing.expect(t, ok2 && len(rarr2) == 3, "3 rules in list2") do return
	for item in rarr2 {
		o := item.(json.Object)
		switch ir_str(o, "rule_id") {
		case "rule_g1": testing.expect(t, ir_f64(o, "current_rate") >= 1.0, "rule_g1 >= baseline")
		case "rule_g2": testing.expect_value(t, ir_f64(o, "current_rate"), 0.0)
		case "rule_p1": testing.expect_value(t, ir_f64(o, "current_rate"), -1.0)
		}
	}
	hits += {.Global_Flagged_Project_Isolated}

	pc_demo := fmt.tprintf("%s%s\n", pc_other, strings.join({
		"- [date:2026-11-16 target:tool/rg-timeout proj:demo] tried: rg | expected: fast | actual: timed out <!-- ^pc_00000005 -->",
		"- [date:2026-11-21 target:tool/rg-timeout proj:demo] tried: rg | expected: fast | actual: timed out <!-- ^pc_00000006 -->",
		"- [date:2026-11-26 target:tool/rg-timeout proj:demo] tried: rg | expected: fast | actual: timed out <!-- ^pc_00000007 -->",
	}, "\n", context.temp_allocator))
	_ = os.write_entire_file(fmt.tprintf("%s/tool.md", pc_dir), transmute([]u8)pc_demo)

	c3, e3 := rule_find_prune_candidates(RULE_PRUNE_DEFAULT_AGE_DAYS, now_ts, context.temp_allocator)
	testing.expect(t, e3 == "" && len(c3) == 2, "both rule_g1 and rule_p1 flagged")
	testing.expect_value(t, instruction_rules_prune_candidates_check(c3[:]), "")
	saw_g1, saw_p1 := false, false
	for c in c3 {
		testing.expect_value(t, c.reason, "non_improving_friction")
		if c.rule_id == "rule_g1" do saw_g1 = true
		if c.rule_id == "rule_p1" do saw_p1 = true
	}
	testing.expect(t, saw_g1 && saw_p1, "saw both g1 and p1")
	ir_check_store(t)
	hits += {.Project_Scoped_Flagged}

	// Part B: word boundary ("git" vs "digit"), unregistered project 9999, hand-set rate preservation.
	store_b := fmt.tprintf(`{{"version":1,"proposals":[],"rules":[` +
		`{{"rule_id":"rule_git","proposal_id":"p1","target_kind":"global","target_file":"CLAUDE.md","project_id":0,"rel_key":"global/CLAUDE.md","lines":["- Use git carefully."],"target_friction":"git","baseline_rate":1.0,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},` +
		`{{"rule_id":"rule_unreg","proposal_id":"p2","target_kind":"project","target_file":"AGENTS.md","project_id":9999,"rel_key":"project/9999/AGENTS.md","lines":["- Old project rule."],"target_friction":"digit","baseline_rate":1.0,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},` +
		`{{"rule_id":"rule_hand","proposal_id":"p3","target_kind":"global","target_file":"CLAUDE.md","project_id":0,"rel_key":"global/CLAUDE.md","lines":["- Hand-measured rule."],"target_friction":"lint-error","baseline_rate":2.0,"current_rate":2.5,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}}` +
		`]}}` + "\n", applied_ts, now_ts, applied_ts, now_ts, applied_ts, now_ts)
	_ = os.write_entire_file(rule_store_path(), transmute([]u8)store_b)
	pc_digit := fmt.tprintf("%s\n", strings.join({
		"# Papercuts (tool)", "",
		"- [date:2026-11-12 target:tool/digit-parser proj:demo] tried: parse digit | expected: ok | actual: failed on digit <!-- ^pc_10000001 -->",
		"- [date:2026-11-15 target:tool/digit-parser proj:demo] tried: parse digit | expected: ok | actual: failed on digit <!-- ^pc_10000002 -->",
		"- [date:2026-11-20 target:tool/digit-parser proj:demo] tried: parse digit | expected: ok | actual: failed on digit <!-- ^pc_10000003 -->",
		"- [date:2026-11-25 target:tool/digit-parser proj:demo] tried: parse digit | expected: ok | actual: failed on digit <!-- ^pc_10000004 -->",
	}, "\n", context.temp_allocator))
	_ = os.write_entire_file(fmt.tprintf("%s/tool.md", pc_dir), transmute([]u8)pc_digit)

	cb, eb := rule_find_prune_candidates(RULE_PRUNE_DEFAULT_AGE_DAYS, now_ts, context.temp_allocator)
	testing.expect(t, eb == "" && len(cb) == 1 && cb[0].rule_id == "rule_hand" && cb[0].current_rate == 2.5, "only rule_hand flagged")
	testing.expect_value(t, instruction_rules_prune_candidates_check(cb[:]), "")

	rarrb, okb := ir_parse_data(t, run_command(Rule_List{}, fx.ui))["rules"].(json.Array)
	if !testing.expect(t, okb && len(rarrb) == 3, "3 rules in list B") do return
	for item in rarrb {
		o := item.(json.Object)
		switch ir_str(o, "rule_id") {
		case "rule_git":
			testing.expect_value(t, ir_f64(o, "current_rate"), 0.0)
			hits += {.Word_Boundary_Guard}
		case "rule_unreg":
			testing.expect_value(t, ir_f64(o, "current_rate"), -1.0)
			hits += {.Unregistered_Skipped}
		case "rule_hand":
			testing.expect_value(t, ir_f64(o, "current_rate"), 2.5)
			hits += {.Hand_Set_Preserved}
		}
	}
	ir_check_store(t)

	testing.expect_value(t, hits, bit_set[Hit]{
		.No_Papercuts_Unmeasured, .Global_Flagged_Project_Isolated,
		.Project_Scoped_Flagged, .Word_Boundary_Guard, .Unregistered_Skipped, .Hand_Set_Preserved,
	})
}

// ---- Test 7: Cross-harness drift lint & managed instructions delivery/bounds/redaction ----

@(test)
rule_drift_lint_and_managed_instructions_delivery :: proc(t: ^testing.T) {
	fx, alloc := ir_fx_begin(t, "drift-delivery")
	context.allocator = alloc
	Hit :: enum {
		Drift_Dup_Contra_OverBudget, Harness_Delivery_Matrix,
		Paused_Keeps_Instructions, Symlink_Whitespace_Skipped, Bounded_Fair_Redacted,
	}
	hits: bit_set[Hit]

	agents_path := fmt.tprintf("%s/AGENTS.md", fx.idir)
	pi_path := fmt.tprintf("%s/pi.md", fx.idir)
	claude_path := fmt.tprintf("%s/CLAUDE.md", fx.idir)
	secret_canary := "ghp_" + "abcdefghijklmnopqrstuvwxyz1234567890"

	// 1. Cross-harness drift lint: duplicate, contradiction, >150-line over-budget, canary redacted.
	cb := strings.builder_make(context.temp_allocator)
	strings.write_string(&cb, "- Run unit tests before committing.\n")
	strings.write_string(&cb, "- Always use tabs for indentation.\n")
	fmt.sbprintf(&cb, "- Never expose token %s in logs.\n", secret_canary)
	for i in 1 ..= 152 do fmt.sbprintf(&cb, "- Filler claude rule %d\n", i)
	_ = os.write_entire_file(claude_path, transmute([]u8)strings.to_string(cb))
	_ = os.write_entire_file(agents_path, transmute([]u8)fmt.tprintf(
		"- Run unit tests before committing.\n- Never use tabs for indentation.\n- Never expose token %s in logs.\n", secret_canary))

	rep, lerr := rule_run_drift_lint(0, context.temp_allocator)
	testing.expect_value(t, lerr, "")
	testing.expect_value(t, instruction_rules_drift_report_check(rep, canaries = {secret_canary}), "")

	d_lint := ir_parse_data(t, run_command(Rule_Drift_Lint{}, fx.ui))
	testing.expect_value(t, ir_bool(d_lint, "ok"), false)
	testing.expect_value(t, ir_int(d_lint, "files_scanned"), 2)
	dups, dok := d_lint["duplicates"].(json.Array)
	contras, cok := d_lint["contradictions"].(json.Array)
	over, ook := d_lint["over_budget"].(json.Array)
	testing.expect(t, dok && len(dups) >= 1 && cok && len(contras) >= 1 && ook && len(over) == 1, "drift lint findings")
	hits += {.Drift_Dup_Contra_OverBudget}

	// 2. Harness-specific delivery matrix via Memory_Loaded + memory_loaded_has_context.
	_ = os.write_entire_file(agents_path, transmute([]u8)string("- Always run tests before merge.\n"))
	_ = os.write_entire_file(pi_path, transmute([]u8)string("- Use pi memory tools for recalls.\n"))
	_ = os.write_entire_file(claude_path, transmute([]u8)string("- Use Read before Edit in Claude Code.\n"))

	Deliv_Case :: struct { harness, want_a, want_b, forbid_a, forbid_b: string }
	deliv_cases := [?]Deliv_Case{
		{"pi",     "## AGENTS.md\n- Always run tests before merge.", "## pi.md\n- Use pi memory tools for recalls.", "CLAUDE.md", "Use Read before Edit"},
		{"claude", "## AGENTS.md\n- Always run tests before merge.", "## CLAUDE.md\n- Use Read before Edit in Claude Code.", "pi.md", "pi memory tools"},
		{"codex",  "## AGENTS.md\n- Always run tests before merge.", "", "pi.md", "CLAUDE.md"},
	}
	for dc in deliv_cases {
		d := ir_parse_data(t, run_command(Memory_Loaded{harness = dc.harness}, fx.agent))
		testing.expect_value(t, ir_bool(d, "enabled"), true)
		testing.expect_value(t, ir_str(d, "context"), "")
		inst := ir_str(d, "instructions_context")
		testing.expect(t, strings.has_prefix(inst, "# Deckhand Managed Instructions (user-approved rules)\n"), inst)
		testing.expect(t, strings.contains(inst, dc.want_a), inst)
		if dc.want_b != "" do testing.expect(t, strings.contains(inst, dc.want_b), inst)
		testing.expect(t, !strings.contains(inst, dc.forbid_a) && !strings.contains(inst, dc.forbid_b), inst)
	}
	testing.expect(t, memory_loaded_has_context(fx.agent), "has context when AGENTS.md exists")
	hits += {.Harness_Delivery_Matrix}

	// 3. learning_paused suppresses Loaded memory while keeping managed instructions delivered.
	state.settings.learning_paused = true
	testing.expect(t, memory_loaded_has_context(fx.agent), "has context while learning_paused")
	d_paused := ir_parse_data(t, run_command(Memory_Loaded{harness = "pi"}, fx.agent))
	testing.expect_value(t, ir_bool(d_paused, "enabled"), false)
	testing.expect_value(t, ir_bool(d_paused, "instructions_available"), true)
	testing.expect_value(t, ir_str(d_paused, "context"), "")
	testing.expect(t, strings.contains(ir_str(d_paused, "instructions_context"), "Always run tests before merge."), "instructions delivered while paused")
	state.settings.learning_paused = false
	hits += {.Paused_Keeps_Instructions}

	// 4. Symlinked AGENTS.md refused & whitespace-only pi.md skipped.
	_ = os.remove(agents_path); _ = os.remove(pi_path); _ = os.remove(claude_path)
	outside := fmt.tprintf("%s/outside.md", fx.root)
	_ = os.write_entire_file(outside, transmute([]u8)string("- Escaped symlink rule.\n"))
	_ = posix.symlink(strings.clone_to_cstring(outside, context.temp_allocator), strings.clone_to_cstring(agents_path, context.temp_allocator))
	_ = os.write_entire_file(pi_path, transmute([]u8)string("   \n\t\n"))
	raw_sym, fmt_sym, trunc_sym := rule_load_managed_instructions("pi")
	testing.expect(t, raw_sym == "" && fmt_sym == "" && !trunc_sym && !memory_loaded_has_context(fx.agent), "symlink & whitespace skipped")
	_ = os.remove(agents_path)
	hits += {.Symlink_Whitespace_Skipped}

	// 5. 16 KiB bounding at UTF-8 newline, fair budget sharing (no pi.md starvation), and secret redaction.
	big := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 260 do fmt.sbprintf(&big, "- Rule line %03d: keep managed global instructions bounded cleanly at UTF-8 newlines.\n", i)
	_ = os.write_entire_file(agents_path, transmute([]u8)strings.to_string(big))
	_ = os.write_entire_file(pi_path, transmute([]u8)fmt.tprintf(
		"- Keep pi harness rule visible even when AGENTS.md is huge.\n- Secret leak %s must redact.\n", secret_canary))
	raw_big, fmt_big, trunc_big := rule_load_managed_instructions("pi")
	testing.expect(t, len(raw_big) > 0 && len(raw_big) <= MEMORY_INSTRUCTIONS_CONTEXT_MAX, "raw bounded")
	testing.expect(t, len(fmt_big) > 0 && len(fmt_big) <= MEMORY_INSTRUCTIONS_CONTEXT_MAX, "formatted bounded")
	testing.expect_value(t, trunc_big, true)
	testing.expect(t, strings.has_suffix(fmt_big, "\n"), "ends cleanly at newline")
	testing.expect(t, strings.contains(fmt_big, "Keep pi harness rule visible"), "pi.md not starved")
	testing.expect(t, !strings.contains(fmt_big, secret_canary), "secret redacted")
	hits += {.Bounded_Fair_Redacted}

	testing.expect_value(t, hits, bit_set[Hit]{
		.Drift_Dup_Contra_OverBudget, .Harness_Delivery_Matrix,
		.Paused_Keeps_Instructions, .Symlink_Whitespace_Skipped, .Bounded_Fair_Redacted,
	})
}

// ---- Test 8: Curator report, archival protection, >2 MiB usage tail, idle clock & Skill_Graduate reset ----

@(test)
curator_report_archival_tail_log_and_idle_clock :: proc(t: ^testing.T) {
	fx, alloc := ir_fx_begin(t, "curator-all")
	context.allocator = alloc
	Hit :: enum {
		Web_Caller_Refused, First_Run_Report_Only, Stats_And_User_Direct_Excluded,
		Second_Run_Archival_Protects_Owners, Tail_Log_Over_2MiB,
		Idle_Clock_Survives_Stale, Graduate_Resets_Clock,
	}
	hits: bit_set[Hit]

	now := time.now()._nsec / 1_000_000_000
	sdir := skills_store_dir()
	ir_write_skill(sdir, "agent-stale", "agent", last_used_ts = now - 20 * 86400)
	ir_write_skill(sdir, "agent-old", "agent", last_used_ts = now - 35 * 86400)
	ir_write_skill(sdir, "user-old", "user", last_used_ts = now - 40 * 86400)
	ir_write_skill(sdir, "agent-pinned", "agent", pinned = true, last_used_ts = now - 40 * 86400)
	ir_write_skill(sdir, "agent-locked", "agent", locked = true, last_used_ts = now - 40 * 86400)

	// 2 papercuts + 2 agent memory writes (1 undone) + 1 approved agent rule (undone) + 3 direct user edits (undone, excluded).
	_ = run_command(Papercut_Report{target_kind = "tool", target_name = "rg", what_tried = "rg --bad", expected = "search", actual = "flag error"}, fx.ui)
	_ = run_command(Papercut_Report{target_kind = "tool", target_name = "rg", what_tried = "rg --bad2", expected = "search", actual = "flag error 2"}, fx.ui)
	os.make_directory_all(skills_metrics_dir())
	_ = os.write_entire_file(skills_usage_log_path(), transmute([]u8)fmt.tprintf(
		`{{"ts":%d,"skill":"agent-stale","version":1,"trigger":"agent","harness":"pi","cost_delta_usd":0.025}}` + "\n", now - 20 * 86400))

	testing.expect(t, run_command(Memory_Write{op = "add", target = "recall", kind = "fact", text = "Fact one for curator"}, fx.agent).ok)
	d_m2 := ir_parse_data(t, run_command(Memory_Write{op = "add", target = "recall", kind = "fact", text = "Fact two for curator"}, fx.agent))
	_ = run_command(Ledger_Undo{change_id = u64(ir_int(d_m2, "change_id"))}, fx.ui)

	testing.expect(t, run_command(Instructions_Set{target = "global", text = string("- Initial user baseline.\n")}, fx.ui).ok)
	d_rp := ir_parse_data(t, run_command(Rule_Propose{
		target_kind = "global", target_file = "AGENTS.md", add_lines = {"- Approved agent rule counted by curator."},
		evidence = "seen in 3 sessions", target_friction = "repeated retries",
	}, fx.agent))
	d_ra := ir_parse_data(t, run_command(Rule_Approve{proposal_id = ir_str(d_rp, "proposal_id")}, fx.ui))
	testing.expect(t, run_command(Ledger_Undo{change_id = u64(ir_int(d_ra, "change_id"))}, fx.ui).ok)

	for i in 0 ..< 3 {
		d_up := ir_parse_data(t, run_command(Instructions_Set{target = "global", text = fmt.tprintf("- User prompt rule %d excluded\n", i)}, fx.ui))
		_ = run_command(Ledger_Undo{change_id = u64(ir_int(d_up, "change_id"))}, fx.ui)
	}

	// Non-local web caller refused apply_archival=true.
	testing.expect(t, !run_command(Curator_Report{apply_archival = true}, Caller{kind = .UI, web = true}).ok, "web refused apply_archival")
	hits += {.Web_Caller_Refused}

	// First run: strictly report-only, no curator.md, no curator-latest.md, no curator-job-seeded.
	d_first := ir_parse_data(t, run_command(Curator_Report{apply_archival = true}, fx.ui))
	testing.expect(t, !ir_bool(d_first, "prompt_seeded") && ir_bool(d_first, "first_run_report_only") && !ir_bool(d_first, "applied_archival"), "first run report-only")
	testing.expect(t, strings.contains(ir_str(d_first, "report_md"), "# Atlas Weekly Curator Report"), "report header")
	cpath := fmt.tprintf("%s/curator.md", review_prompts_dir())
	testing.expect(t, !os.exists(cpath) && !review_prompt_write_allowed(fx.agent, cpath) && review_prompt_write_allowed(fx.ui, cpath), "curator.md not seeded & protected")
	testing.expect(t, !os.exists(fmt.tprintf("%s/memory/curator-latest.md", fx.notes)) && !os.exists(fmt.tprintf("%s/metrics/curator-job-seeded", fx.data_root)), "no legacy markdown or job marker")
	hits += {.First_Run_Report_Only}

	led_obj, lok := d_first["ledger"].(json.Object)
	mem_stat, mok := led_obj["memory"].(json.Object)
	prompt_stat, pok := led_obj["prompt"].(json.Object)
	fric_obj, fok := d_first["friction"].(json.Object)
	high_undo, hok := fric_obj["high_undo_areas"].(json.Array)
	pc_obj, pcok := d_first["papercuts"].(json.Object)
	testing.expect(t, lok && mok && pok && fok && hok && pcok, "curator report JSON sections")
	testing.expect(t, ir_int(mem_stat, "total") == 2 && ir_int(mem_stat, "reverted") == 1, "memory 1/2")
	testing.expect(t, ir_int(prompt_stat, "total") == 1 && ir_int(prompt_stat, "reverted") == 1, "prompt 1/1")
	testing.expect(t, len(high_undo) == 0 && ir_int(pc_obj, "total") == 2, "high_undo empty & 2 papercuts")
	hits += {.Stats_And_User_Direct_Excluded}

	// Second run: marks agent-stale stale, archives agent-old (file preserved!), leaves user/pinned/locked active.
	d_sec := ir_parse_data(t, run_command(Curator_Report{apply_archival = true}, fx.ui))
	ss, ssok := d_sec["skills_summary"].(json.Object)
	testing.expect(t, !ir_bool(d_sec, "first_run_report_only") && ir_bool(d_sec, "applied_archival") && ssok && ir_int(ss, "marked_stale") == 1 && ir_int(ss, "archived") == 1, "second run archival counts")
	recs, _ := skills_scan_all(context.temp_allocator)
	for rec in recs {
		switch rec.meta.name {
		case "agent-stale": testing.expect_value(t, rec.effective_status, "stale")
		case "agent-old":
			testing.expect_value(t, rec.effective_status, "archived")
			testing.expect(t, os.is_file(rec.abs_path), "archived skill never deleted")
		case "user-old", "agent-pinned", "agent-locked":
			testing.expect_value(t, rec.effective_status, "active")
		}
	}
	hits += {.Second_Run_Archival_Protects_Owners}

	// >2.2 MiB skill-usage.jsonl tail read accuracy.
	ir_write_skill(sdir, "tail-target", "agent", last_used_ts = 1700000000)
	ub := strings.builder_make(context.temp_allocator)
	pad_line := `{"ts":1700000000,"skill":"pad-skill","version":1,"trigger":"agent","harness":"pi","cost_delta_usd":0.001000}` + "\n"
	for strings.builder_len(ub) < 2300 * 1024 do strings.write_string(&ub, pad_line)
	strings.write_string(&ub, `{"ts":1700001234,"skill":"tail-target","version":1,"trigger":"agent","harness":"pi","cost_delta_usd":0.125000}` + "\n")
	strings.write_string(&ub, `{"ts":1700001235,"skill":"tail-target","version":1,"trigger":"agent","harness":"pi","cost_delta_usd":0.250000}` + "\n")
	_ = os.write_entire_file(skills_usage_log_path(), transmute([]u8)strings.to_string(ub))

	rep_tail, rterr := curator_build_report(false, 1700001235 + 86400, context.temp_allocator)
	testing.expect_value(t, rterr, "")
	for sk in rep_tail.skills {
		if sk.name == "tail-target" {
			testing.expect(t, sk.usage_events == 2 && sk.cost_delta_usd > 0.37 && sk.cost_delta_usd < 0.38, "tail cost ~0.375")
			hits += {.Tail_Log_Over_2MiB}
		}
	}

	// Never-used skill preserves idle clock across stale mtime bump via first_seen_ts -> archives at day 30.
	nv_path := ir_write_skill(sdir, "never-used-agent", "agent", usage_count = 0, last_used_ts = 0)
	day0 := now - 15 * 86400
	times := [2]posix.timespec{{tv_sec = posix.time_t(day0)}, {tv_sec = posix.time_t(day0)}}
	testing.expect(t, posix.utimensat(posix.AT_FDCWD, strings.clone_to_cstring(nv_path, context.temp_allocator), &times, {}) == .OK, "utimensat")
	rep_st, est := curator_build_report(true, now, context.temp_allocator)
	testing.expect_value(t, est, "")
	testing.expect_value(t, rep_st.marked_stale_count, 1)
	nv_st_rep := false
	for sk in rep_st.skills {
		if sk.name == "never-used-agent" {
			testing.expect_value(t, sk.status, "stale")
			testing.expect_value(t, sk.lifecycle_flag, "marked_stale")
			nv_st_rep = true
		}
	}
	testing.expect(t, nv_st_rep, "never-used-agent reported marked_stale at day 15")
	recs_st, st_err := skills_scan_all(context.temp_allocator)
	testing.expect_value(t, st_err, "")
	nv_st_scan := false
	for rec in recs_st {
		if rec.meta.name == "never-used-agent" {
			testing.expect_value(t, rec.effective_status, "stale")
			testing.expect_value(t, rec.first_seen_ts, day0)
			nv_st_scan = true
		}
	}
	testing.expect(t, nv_st_scan, "never-used-agent persisted first_seen_ts == day0 on stale transition")

	rep_ar, ear := curator_build_report(true, day0 + 30 * 86400, context.temp_allocator)
	testing.expect_value(t, ear, "")
	testing.expect_value(t, rep_ar.archived_count, 2) // agent-stale (35d) + never-used-agent (30d via first_seen_ts)
	nv_ar_rep := false
	for sk in rep_ar.skills {
		if sk.name == "never-used-agent" {
			testing.expect_value(t, sk.status, "archived")
			testing.expect_value(t, sk.lifecycle_flag, "archived")
			nv_ar_rep = true
		}
	}
	testing.expect(t, nv_ar_rep, "never-used-agent reported archived at day 30")
	recs_ar, ar_err := skills_scan_all(context.temp_allocator)
	testing.expect_value(t, ar_err, "")
	nv_ar_scan := false
	for rec in recs_ar {
		if rec.meta.name == "never-used-agent" {
			testing.expect_value(t, rec.effective_status, "archived")
			testing.expect_value(t, rec.first_seen_ts, day0)
			nv_ar_scan = true
		}
	}
	testing.expect(t, nv_ar_scan, "never-used-agent scanned as archived with preserved first_seen_ts")
	nv_raw, nv_rerr := os.read_entire_file(nv_path, context.temp_allocator)
	testing.expect(t, nv_rerr == nil && strings.contains(string(nv_raw), "status: archived"), "never-used-agent SKILL.md frontmatter archived")
	hits += {.Idle_Clock_Survives_Stale}

	// Skill_Graduate on stale never-used skill resets first_seen_ts to 0.
	ir_write_skill(sdir, "revived-skill", "agent", status = "stale", usage_count = 0, last_used_ts = 0)
	skills_record_first_seen("revived-skill", 1000)
	testing.expect(t, run_command(Skill_Graduate{name = "revived-skill"}, fx.ui).ok, "skill_graduate")
	recs_g, sgerr := skills_scan_all(context.temp_allocator)
	testing.expect_value(t, sgerr, "")
	for rec in recs_g {
		if rec.meta.name == "revived-skill" {
			testing.expect_value(t, rec.first_seen_ts, i64(0))
			hits += {.Graduate_Resets_Clock}
		}
	}

	testing.expect_value(t, hits, bit_set[Hit]{
		.Web_Caller_Refused, .First_Run_Report_Only, .Stats_And_User_Direct_Excluded,
		.Second_Run_Archival_Protects_Owners, .Tail_Log_Over_2MiB,
		.Idle_Clock_Survives_Stale, .Graduate_Resets_Clock,
	})
}

// ---- Test 9: Pure invariant positive & negative proofs for store, drift report & prune candidates ----

@(test)
instruction_rules_invariants_unit :: proc(t: ^testing.T) {
	Hit :: enum { Valid_Pass, Store_Faults_Caught, Drift_Faults_Caught, Prune_Faults_Caught }
	hits: bit_set[Hit]

	good_prop := Rule_Proposal{
		id = "rulep_11111111", status = "applied", target_kind = "global", target_file = "AGENTS.md",
		rel_key = "global/AGENTS.md", add_lines = {"- Keep commits focused."}, created_ts = 100,
		decided_ts = 110, applied_rule_id = "rule_11111111",
	}
	good_rule := Tracked_Rule{
		rule_id = "rule_11111111", proposal_id = "rulep_11111111", target_kind = "global",
		target_file = "AGENTS.md", rel_key = "global/AGENTS.md", lines = {"- Keep commits focused."},
		baseline_rate = 0.2, current_rate = -1.0, applied_ts = 110, last_cited_ts = 110, status = "active",
	}
	make_store :: proc(ps: []Rule_Proposal, rs: []Tracked_Rule) -> Rule_Store_Data {
		s := Rule_Store_Data{
			proposals = make([dynamic]Rule_Proposal, 0, len(ps), context.temp_allocator),
			rules     = make([dynamic]Tracked_Rule, 0, len(rs), context.temp_allocator),
		}
		for p in ps do append(&s.proposals, p)
		for r in rs do append(&s.rules, r)
		return s
	}

	testing.expect_value(t, instruction_rules_store_check(make_store({good_prop}, {good_rule})), "")
	// Production rule_propose_apply permits target_kind == "global" with non-zero project_id.
	glob_pid_p := good_prop; glob_pid_p.project_id = 42
	glob_pid_r := good_rule; glob_pid_r.project_id = 42
	testing.expect_value(t, instruction_rules_store_check(make_store({glob_pid_p}, {glob_pid_r})), "")
	hits += {.Valid_Pass}

	// Store defect classes: duplicate ID, padded ID, invalid target, embedded newline, unflagged safety loosening,
	// pending with decided_ts, orphan applied_rule_id, auto-measured negative rate, canary leak.
	testing.expect(t, instruction_rules_store_check(make_store({good_prop, good_prop}, {good_rule})) != "", "dup proposal id")
	pad_p := good_prop; pad_p.id = " rulep_11111111 "
	testing.expect(t, instruction_rules_store_check(make_store({pad_p}, {good_rule})) != "", "padded id")
	bad_glob_p := good_prop; bad_glob_p.target_file = "README.md"
	testing.expect(t, instruction_rules_store_check(make_store({bad_glob_p}, {good_rule})) != "", "invalid global file")
	bad_proj_p := good_prop; bad_proj_p.target_kind = "project"; bad_proj_p.project_id = 0
	testing.expect(t, instruction_rules_store_check(make_store({bad_proj_p}, {good_rule})) != "", "project target missing project_id")
	bad_proj_r := good_rule; bad_proj_r.target_kind = "project"; bad_proj_r.project_id = 0
	testing.expect(t, instruction_rules_store_check(make_store({good_prop}, {bad_proj_r})) != "", "project rule missing project_id")
	nl_p := good_prop; nl_p.add_lines = {"- a\n- b"}
	testing.expect(t, instruction_rules_store_check(make_store({nl_p}, {good_rule})) != "", "embedded newline")
	sl_p := good_prop; sl_p.add_lines = {"- Force push to main without asking"}; sl_p.safety_loosening = false
	testing.expect(t, instruction_rules_store_check(make_store({sl_p}, {good_rule})) != "", "unflagged safety loosening")
	pend_p := good_prop; pend_p.status = "pending"; pend_p.decided_ts = 120; pend_p.applied_rule_id = ""
	testing.expect(t, instruction_rules_store_check(make_store({pend_p}, {good_rule})) != "", "pending decided_ts")
	testing.expect(t, instruction_rules_store_check(make_store({good_prop}, nil)) != "", "orphan applied_rule_id")
	neg_r := good_rule; neg_r.rate_auto_measured = true; neg_r.current_rate = -1.0
	testing.expect(t, instruction_rules_store_check(make_store({good_prop}, {neg_r})) != "", "auto-measured negative rate")
	leak_p := good_prop; leak_p.evidence = "leaked SECRET_CANARY_77"
	testing.expect(t, instruction_rules_store_check(make_store({leak_p}, {good_rule}), canaries = {"SECRET_CANARY_77"}) != "", "canary leak")
	hits += {.Store_Faults_Caught}

	// Drift report defect classes: same-file duplicate, over_budget lines <= cap, canary leak.
	bad_dup := Rule_Drift_Report{duplicates = make([dynamic]Rule_Drift_Duplicate, context.temp_allocator)}
	append(&bad_dup.duplicates, Rule_Drift_Duplicate{file_a = "global/AGENTS.md", file_b = "global/AGENTS.md", line_a = "a", line_b = "a"})
	testing.expect(t, instruction_rules_drift_report_check(bad_dup) != "", "same-file duplicate caught")
	bad_ob := Rule_Drift_Report{over_budget = make([dynamic]Rule_Drift_Over_Budget, context.temp_allocator)}
	append(&bad_ob.over_budget, Rule_Drift_Over_Budget{file = "global/AGENTS.md", lines = 150, cap = 150})
	testing.expect(t, instruction_rules_drift_report_check(bad_ob) != "", "non-exceeding over_budget caught")
	leak_d := Rule_Drift_Report{duplicates = make([dynamic]Rule_Drift_Duplicate, context.temp_allocator)}
	append(&leak_d.duplicates, Rule_Drift_Duplicate{file_a = "global/AGENTS.md", file_b = "global/CLAUDE.md", line_a = "tok CANARY_88", line_b = "tok CANARY_88"})
	testing.expect(t, instruction_rules_drift_report_check(leak_d, canaries = {"CANARY_88"}) != "", "drift canary leak caught")
	hits += {.Drift_Faults_Caught}

	// Prune candidates defect classes: duplicate rule_id, improving friction mislabeled non_improving_friction.
	dup_c := []Rule_Prune_Candidate{
		{rule_id = "r1", rel_key = "global/AGENTS.md", reason = "uncited_90d"},
		{rule_id = "r1", rel_key = "global/AGENTS.md", reason = "uncited_90d"},
	}
	testing.expect(t, instruction_rules_prune_candidates_check(dup_c) != "", "duplicate prune candidate caught")
	bad_f := []Rule_Prune_Candidate{
		{rule_id = "r2", rel_key = "global/AGENTS.md", reason = "non_improving_friction", baseline_rate = 0.5, current_rate = 0.2, days_since_applied = 20},
	}
	testing.expect(t, instruction_rules_prune_candidates_check(bad_f) != "", "improving friction mislabeled caught")
	hits += {.Prune_Faults_Caught}

	testing.expect_value(t, hits, bit_set[Hit]{.Valid_Pass, .Store_Faults_Caught, .Drift_Faults_Caught, .Prune_Faults_Caught})
}
