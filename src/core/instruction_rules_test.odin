package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import jg "../jsonguard"

@(private = "file")
ir_test_mu: sync.Mutex

@(private = "file")
IR_Env :: struct {
	root:          string,
	notes:         string,
	data_root:     string,
	proj_dir:      string,
	old_state:     State,
	old_home_root: string,
	old_cooldown:  type_of(memory_sync_cooldown),
	old_data_env:  string,
}

@(private = "file")
ir_env_begin :: proc(t: ^testing.T, label: string) -> IR_Env {
	e: IR_Env
	dir, err := os.make_directory_temp("", fmt.tprintf("deckhand-ir-%s-*", label), context.temp_allocator)
	testing.expectf(t, err == nil, "make_directory_temp: %v", err)
	e.root = dir
	e.notes = fmt.tprintf("%s/notes", e.root)
	e.data_root = fmt.tprintf("%s/data", e.root)
	e.proj_dir = fmt.tprintf("%s/proj", e.root)
	os.make_directory_all(e.notes)
	os.make_directory_all(e.data_root)
	os.make_directory_all(e.proj_dir)

	e.old_state = state
	e.old_home_root = home_root
	e.old_cooldown = memory_sync_cooldown
	e.old_data_env = strings.clone(os.get_env("DECKHAND_DATA_DIR", context.temp_allocator), runtime.heap_allocator())

	os.set_env("DECKHAND_DATA_DIR", e.data_root)
	home_root = e.data_root
	memory_sync_cooldown = 0
	memory_sync_reset()
	ledger_reset(e.data_root)

	state = State{}
	state.settings.home_dir = e.notes
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.dial_atlas_skills = .Balanced
	state.settings.dial_atlas_memory = .Balanced
	state.projects = make([dynamic]Project, 0, 2, runtime.heap_allocator())
	append(&state.projects, Project{
		id   = 42,
		name = "demo",
		cwd  = e.proj_dir,
	})
	return e
}

@(private = "file")
ir_env_end :: proc(e: ^IR_Env) {
	for &n in state.notices.items do notice_free(&n)
	delete(state.notices.items)
	delete(state.projects)
	memory_sync_reset()
	ledger_reset()
	home_root = e.old_home_root
	memory_sync_cooldown = e.old_cooldown
	state = e.old_state
	if e.old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", e.old_data_env)
	else do os.unset_env("DECKHAND_DATA_DIR")
	delete(e.old_data_env, runtime.heap_allocator())
	os.remove_all(e.root)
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
	if v, ok := o[k].(json.Integer); ok do return int(v)
	if v, ok := o[k].(json.Float); ok do return int(v)
	return 0
}

@(private = "file")
ir_bool :: proc(o: json.Object, k: string) -> bool {
	if v, ok := o[k].(json.Boolean); ok do return bool(v)
	return false
}

@(test)
rule_weekly_cap_and_line_budgets :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "cap-budget")
	defer ir_env_end(&env)

	agent := Caller{kind = .Control}
	ui := Caller{kind = .UI}

	// 1. Weekly proposal cap: 5 proposals accepted, 6th refused.
	for i in 0 ..< RULE_MAX_PROPOSALS_PER_WEEK {
		r := run_command(Rule_Propose{
			target_kind     = "global",
			target_file     = "AGENTS.md",
			add_lines       = []string{fmt.tprintf("- Rule %d: keep commits focused.", i + 1)},
			evidence        = fmt.tprintf("Observed repeated issue %d", i + 1),
			target_friction = "unfocused-commits",
			baseline_rate   = 0.2,
		}, agent)
		d := ir_parse_data(t, r)
		testing.expect_value(t, ir_str(d, "status"), "pending")
	}
	r6 := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = []string{"- Rule 6: should be capped."},
		evidence        = "Observed issue 6",
		target_friction = "unfocused-commits",
	}, agent)
	testing.expect(t, !r6.ok, "6th weekly proposal must be refused")
	testing.expect(t, strings.contains(r6.error, "cap"), r6.error)

	// 2. Global 150-line budget: seed 150 lines, adding without removing refused; net-zero replacement accepted.
	idir := fmt.tprintf("%s/instructions", env.notes)
	os.make_directory_all(idir)
	gpath := fmt.tprintf("%s/CLAUDE.md", idir)
	gb := strings.builder_make(context.temp_allocator)
	for i in 1 ..= RULE_GLOBAL_LINE_CAP {
		fmt.sbprintf(&gb, "- Existing global line %d\n", i)
	}
	_ = os.write_entire_file(gpath, transmute([]u8)strings.to_string(gb))

	r_over := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "CLAUDE.md",
		add_lines       = []string{"- Line 151 should fail"},
		evidence        = "Budget test",
		target_friction = "bloat",
	}, ui)
	testing.expect(t, !r_over.ok, "adding past 150-line global cap without removing must be refused")

	r_netzero := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "CLAUDE.md",
		add_lines       = []string{"- Replaced global line 150"},
		remove_lines    = []string{"- Existing global line 150"},
		evidence        = "Net-zero replacement",
		target_friction = "bloat",
	}, ui)
	d_nz := ir_parse_data(t, r_netzero)
	testing.expect_value(t, ir_int(d_nz, "line_delta"), 0)

	// 3. Project 200-line budget: seed 200 lines in registered project CLAUDE.md.
	ppath := fmt.tprintf("%s/CLAUDE.md", env.proj_dir)
	pb := strings.builder_make(context.temp_allocator)
	for i in 1 ..= RULE_PROJECT_LINE_CAP {
		fmt.sbprintf(&pb, "- Existing project line %d\n", i)
	}
	_ = os.write_entire_file(ppath, transmute([]u8)strings.to_string(pb))

	r_pover := run_command(Rule_Propose{
		target_kind     = "project",
		target_file     = "CLAUDE.md",
		project_id      = 42,
		add_lines       = []string{"- Project line 201 should fail"},
		evidence        = "Project budget test",
		target_friction = "bloat",
	}, ui)
	testing.expect(t, !r_pover.ok, "adding past 200-line project cap without removing must be refused")

	r_pnz := run_command(Rule_Propose{
		target_kind     = "project",
		target_file     = "CLAUDE.md",
		project_id      = 42,
		add_lines       = []string{"- Replaced project line 200"},
		remove_lines    = []string{"- Existing project line 200"},
		evidence        = "Project net-zero",
		target_friction = "bloat",
	}, ui)
	d_pnz := ir_parse_data(t, r_pnz)
	testing.expect_value(t, ir_int(d_pnz, "line_delta"), 0)
}

@(test)
rule_safety_loosening_requires_user_here_even_on_free_dial :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "safety-loosen")
	defer ir_env_end(&env)

	// Set Safety Dial to Free!
	state.settings.dial_atlas_skills = .Free
	state.settings.dial_atlas_memory = .Free

	idir := fmt.tprintf("%s/instructions", env.notes)
	os.make_directory_all(idir)
	gpath := fmt.tprintf("%s/AGENTS.md", idir)
	_ = os.write_entire_file(gpath, transmute([]u8)string("- Never commit secrets to git.\n- Prefer small diffs.\n"))

	agent := Caller{kind = .Control}
	ui := Caller{kind = .UI}

	// Non-safety rule auto-applies under Free dial.
	r_safe := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = []string{"- Keep PR titles concise."},
		evidence        = "User preference",
		target_friction = "long-titles",
	}, agent)
	d_safe := ir_parse_data(t, r_safe)
	testing.expect_value(t, ir_bool(d_safe, "applied"), true)
	testing.expect_value(t, ir_bool(d_safe, "safety_loosening"), false)

	// Removing "Never commit secrets to git." MUST set safety_loosening=true, emit a warning notice,
	// and stay Pending even under Safety_Dial.Free!
	notices_before := len(state.notices.items)
	r_loosen := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = []string{"- Commits are flexible."},
		remove_lines    = []string{"- Never commit secrets to git."},
		evidence        = "Loosening test",
		target_friction = "commit-checks",
	}, agent)
	d_loosen := ir_parse_data(t, r_loosen)
	testing.expect_value(t, ir_bool(d_loosen, "safety_loosening"), true)
	testing.expect_value(t, ir_bool(d_loosen, "applied"), false)
	testing.expect_value(t, ir_str(d_loosen, "status"), "pending")
	testing.expect(t, len(state.notices.items) > notices_before, "safety loosening must emit notify_atlas_warning")

	pid := ir_str(d_loosen, "proposal_id")
	// Agent cannot approve.
	r_bad_app := run_command(Rule_Approve{proposal_id = pid}, agent)
	testing.expect(t, !r_bad_app.ok, "non-local caller must not approve rules")

	// Local user (.User_Here) can reject or approve.
	r_rej := run_command(Rule_Approve{proposal_id = pid, reject = true}, ui)
	d_rej := ir_parse_data(t, r_rej)
	testing.expect_value(t, ir_str(d_rej, "status"), "rejected")

	// Original safety line must still be intact on disk.
	raw, _, _ := memory_read_text_nofollow(gpath)
	testing.expect(t, strings.contains(raw, "Never commit secrets"), "rejected loosening must leave file unchanged")
}

@(test)
rule_path_containment_ledger_check_and_undo :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "containment")
	defer ir_env_end(&env)

	ui := Caller{kind = .UI}

	// 1. Refuse traversal, arbitrary paths, unregistered project, and symlinks.
	r_trav := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "../CLAUDE.md",
		add_lines       = []string{"- Bad"},
		evidence        = "e",
		target_friction = "f",
	}, ui)
	testing.expect(t, !r_trav.ok, "traversal target_file must be refused")

	r_arb := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "arbitrary.md",
		add_lines       = []string{"- Bad"},
		evidence        = "e",
		target_friction = "f",
	}, ui)
	testing.expect(t, !r_arb.ok, "unmanaged target_file must be refused")

	r_unreg := run_command(Rule_Propose{
		target_kind     = "project",
		target_file     = "CLAUDE.md",
		project_id      = 9999,
		add_lines       = []string{"- Bad"},
		evidence        = "e",
		target_friction = "f",
	}, ui)
	testing.expect(t, !r_unreg.ok, "unregistered project_id must be refused")

	// Symlink target refused.
	idir := fmt.tprintf("%s/instructions", env.notes)
	os.make_directory_all(idir)
	outside := fmt.tprintf("%s/outside.md", env.root)
	_ = os.write_entire_file(outside, transmute([]u8)string("outside\n"))
	sym_target := fmt.tprintf("%s/pi.md", idir)
	_ = posix.symlink(strings.clone_to_cstring(outside, context.temp_allocator), strings.clone_to_cstring(sym_target, context.temp_allocator))
	r_sym := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "pi.md",
		add_lines       = []string{"- Symlink write"},
		evidence        = "e",
		target_friction = "f",
	}, ui)
	testing.expect(t, !r_sym.ok, "symlink instruction target must be refused")

	// 2. Propose + approve on global AGENTS.md -> ledger_check clean -> OOB detected -> ledger_undo restores!
	gpath := fmt.tprintf("%s/AGENTS.md", idir)
	orig := "- Initial rule.\n"
	_ = os.write_entire_file(gpath, transmute([]u8)orig)

	r_p := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = []string{"- Run unit tests before push."},
		evidence        = "Prevent broken CI",
		target_friction = "ci-failures",
		baseline_rate   = 0.3,
	}, ui)
	d_p := ir_parse_data(t, r_p)
	pid := ir_str(d_p, "proposal_id")

	r_a := run_command(Rule_Approve{proposal_id = pid}, ui)
	d_a := ir_parse_data(t, r_a)
	testing.expect_value(t, ir_bool(d_a, "applied"), true)
	cid := u64(ir_int(d_a, "change_id"))
	testing.expect(t, cid > 0, "rule_approve must record a ledger change_id")

	// ledger_check is clean immediately after rule_approve.
	r_chk1 := run_command(Ledger_Check{id = "rule:global/AGENTS.md"}, ui)
	d_chk1 := ir_parse_data(t, r_chk1)
	testing.expect_value(t, ir_bool(d_chk1, "ok"), true)

	// ledger_undo restores the original pre-rule content cleanly!
	r_undo := run_command(Ledger_Undo{change_id = cid}, ui)
	d_undo := ir_parse_data(t, r_undo)
	testing.expect_value(t, ir_int(d_undo, "undone"), 1)
	restored, _, _ := memory_read_text_nofollow(gpath)
	testing.expect_value(t, restored, orig)

	// Out-of-band external edit is flagged by ledger_check.
	_ = os.write_entire_file(gpath, transmute([]u8)string("- Tampered out of band\n"))
	r_chk2 := run_command(Ledger_Check{id = "rule:global/AGENTS.md"}, ui)
	d_chk2 := ir_parse_data(t, r_chk2)
	testing.expect_value(t, ir_bool(d_chk2, "ok"), false)
}

@(test)
rule_prune_90d_and_non_improving_friction :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "prune")
	defer ir_env_end(&env)

	ui := Caller{kind = .UI}
	now := time.now()._nsec / 1_000_000_000

	// Seed instruction-rules.json with 3 active tracked rules:
	// 1. Uncited for 95 days -> flagged "uncited_90d"
	// 2. Applied 20 days ago, cited recently, but current_rate >= baseline_rate -> flagged "non_improving_friction"
	// 3. Applied 20 days ago, cited recently, improved friction (current_rate < baseline_rate) -> NOT flagged
	mdir := skills_metrics_dir()
	os.make_directory_all(mdir)
	store_json := fmt.tprintf(`{{"version":1,"proposals":[],"rules":[
		{{"rule_id":"rule_old","proposal_id":"p1","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Old unused rule."],"target_friction":"f1","baseline_rate":0.2,"current_rate":0.1,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},
		{{"rule_id":"rule_flat","proposal_id":"p2","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Ineffective rule."],"target_friction":"f2","baseline_rate":0.4,"current_rate":0.5,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},
		{{"rule_id":"rule_good","proposal_id":"p3","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Helpful rule."],"target_friction":"f3","baseline_rate":0.4,"current_rate":0.1,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}}
	]}}`,
		now - 100 * 86400, now - 95 * 86400,
		now - 20 * 86400, now - 2 * 86400,
		now - 20 * 86400, now - 2 * 86400,
	)
	_ = os.write_entire_file(rule_store_path(), transmute([]u8)store_json)

	r := run_command(Rule_Prune{min_age_days = 90}, ui)
	d := ir_parse_data(t, r)
	testing.expect_value(t, ir_int(d, "proposals_created"), 2)
	cands, cok := d["candidates"].(json.Array)
	testing.expect(t, cok && len(cands) == 2, "expected 2 prune candidates")

	// Verify pending removal proposals were queued (never silently deleted).
	r_ls := run_command(Rule_List{status = "pending"}, ui)
	d_ls := ir_parse_data(t, r_ls)
	testing.expect_value(t, ir_int(d_ls, "pending_count"), 2)
}

@(test)
rule_drift_lint_duplicates_contradictions_and_budget :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "drift-lint")
	defer ir_env_end(&env)

	ui := Caller{kind = .UI}
	idir := fmt.tprintf("%s/instructions", env.notes)
	os.make_directory_all(idir)

	// CLAUDE.md: has duplicate, "always use tabs", and 155 lines (>150 cap!)
	cb := strings.builder_make(context.temp_allocator)
	strings.write_string(&cb, "- Run unit tests before committing.\n")
	strings.write_string(&cb, "- Always use tabs for indentation.\n")
	for i in 1 ..= 153 {
		fmt.sbprintf(&cb, "- Filler claude rule %d\n", i)
	}
	_ = os.write_entire_file(fmt.tprintf("%s/CLAUDE.md", idir), transmute([]u8)strings.to_string(cb))

	// AGENTS.md: has duplicate and contradicting "never use tabs"
	agents_md := "- Run unit tests before committing.\n- Never use tabs for indentation.\n"
	_ = os.write_entire_file(fmt.tprintf("%s/AGENTS.md", idir), transmute([]u8)agents_md)

	r := run_command(Rule_Drift_Lint{}, ui)
	d := ir_parse_data(t, r)
	testing.expect_value(t, ir_bool(d, "ok"), false)
	testing.expect_value(t, ir_int(d, "files_scanned"), 2)

	dups, _ := d["duplicates"].(json.Array)
	contras, _ := d["contradictions"].(json.Array)
	over, _ := d["over_budget"].(json.Array)
	testing.expect(t, len(dups) >= 1, "expected duplicate bullet detection across CLAUDE.md and AGENTS.md")
	testing.expect(t, len(contras) >= 1, "expected contradiction detection for always/never use tabs")
	testing.expect(t, len(over) == 1, "expected over-budget detection for 155-line global CLAUDE.md")
}

@(test)
curator_weekly_report_stale_archival_and_prompt_protection :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "curator")
	defer ir_env_end(&env)

	ui := Caller{kind = .UI}
	agent := Caller{kind = .Control}
	now := time.now()._nsec / 1_000_000_000

	// 1. Seed skills:
	// - agent-stale: created_by=agent, last_used 20d ago -> stale
	// - agent-old: created_by=agent, last_used 35d ago -> archived when apply_archival=true
	// - user-old: created_by=user, last_used 40d ago -> NEVER touched!
	// - agent-pinned: created_by=agent, pinned=true, last_used 40d ago -> NEVER touched!
	// - agent-locked: created_by=agent, locked=true, last_used 40d ago -> NEVER touched!
	sdir := skills_store_dir()
	write_skill :: proc(sdir, name, created_by: string, pinned, locked: bool, last_used_ts: i64) {
		dir := fmt.tprintf("%s/%s", sdir, name)
		os.make_directory_all(dir)
		md := fmt.tprintf("---\nname: %s\ndescription: Test skill %s\nversion: 1\ncreated_by: %s\nstatus: active\nlocked: %v\npinned: %v\nusage_count: 1\nlast_used_ts: %d\n---\n\n1. Run `echo ok`.\n\n## Error Recovery\n- Err: retry.\n",
			name, name, created_by, locked, pinned, last_used_ts)
		_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", dir), transmute([]u8)md)
	}
	write_skill(sdir, "agent-stale", "agent", false, false, now - 20 * 86400)
	write_skill(sdir, "agent-old", "agent", false, false, now - 35 * 86400)
	write_skill(sdir, "user-old", "user", false, false, now - 40 * 86400)
	write_skill(sdir, "agent-pinned", "agent", true, false, now - 40 * 86400)
	write_skill(sdir, "agent-locked", "agent", false, true, now - 40 * 86400)

	// Record a papercut cluster (2 hits) and a usage event with cost_delta_usd.
	_ = run_command(Papercut_Report{
		target_kind = "tool",
		target_name = "rg",
		what_tried  = "rg --bad",
		expected    = "search",
		actual      = "flag error",
	}, ui)
	_ = run_command(Papercut_Report{
		target_kind = "tool",
		target_name = "rg",
		what_tried  = "rg --bad2",
		expected    = "search",
		actual      = "flag error 2",
	}, ui)

	mdir := skills_metrics_dir()
	os.make_directory_all(mdir)
	_ = os.write_entire_file(skills_usage_log_path(), transmute([]u8)fmt.tprintf(
		`{{"ts":%d,"skill":"agent-stale","version":1,"trigger":"agent","harness":"pi","cost_delta_usd":0.025}}`+"\n",
		now - 20 * 86400,
	))

	// Record 2 memory changes and undo 1 -> 50% memory undo rate!
	r_m1 := run_command(Memory_Write{op = "add", target = "recall", kind = "fact", text = "Fact one for curator"}, ui)
	testing.expect(t, r_m1.ok)
	r_m2 := run_command(Memory_Write{op = "add", target = "recall", kind = "fact", text = "Fact two for curator"}, ui)
	d_m2 := ir_parse_data(t, r_m2)
	_ = run_command(Ledger_Undo{change_id = u64(ir_int(d_m2, "change_id"))}, ui)

	// 2. Non-local caller cannot pass apply_archival=true.
	web_user := Caller{kind = .UI, web = true}
	r_web_arch := run_command(Curator_Report{apply_archival = true}, web_user)
	testing.expect(t, !r_web_arch.ok, "web/hub user must not pass apply_archival=true")

	// 3. First run: even with apply_archival=true, strictly report-only! Also seeds curator.md.
	r_first := run_command(Curator_Report{apply_archival = true}, ui)
	d_first := ir_parse_data(t, r_first)
	testing.expect_value(t, ir_bool(d_first, "prompt_seeded"), true)
	testing.expect_value(t, ir_bool(d_first, "first_run_report_only"), true)
	testing.expect_value(t, ir_bool(d_first, "applied_archival"), false)
	testing.expect(t, strings.contains(ir_str(d_first, "report_md"), "# Atlas Weekly Curator Report"), "report_md header")

	// Verify curator.md is seeded & protected from agent writes.
	cpath := curator_prompt_path()
	testing.expect(t, os.is_file(cpath), "prompts/curator.md must be seeded")
	testing.expect(t, !review_prompt_write_allowed(agent, cpath), "agents must not edit prompts/curator.md")
	testing.expect(t, review_prompt_write_allowed(ui, cpath), "local user may edit prompts/curator.md")

	// Check memory undo rate = 0.5 (1 of 2 undone).
	led_obj, _ := d_first["ledger"].(json.Object)
	mem_stat, _ := led_obj["memory"].(json.Object)
	testing.expect_value(t, ir_int(mem_stat, "total"), 2)
	testing.expect_value(t, ir_int(mem_stat, "reverted"), 1)

	// Check papercuts grouped count = 2.
	pc_obj, _ := d_first["papercuts"].(json.Object)
	testing.expect_value(t, ir_int(pc_obj, "total"), 2)

	// 4. Second run with apply_archival=true: marks agent-stale stale, archives agent-old,
	//    and leaves user-old, agent-pinned, agent-locked untouched!
	r_second := run_command(Curator_Report{apply_archival = true}, ui)
	d_second := ir_parse_data(t, r_second)
	testing.expect_value(t, ir_bool(d_second, "first_run_report_only"), false)
	testing.expect_value(t, ir_bool(d_second, "applied_archival"), true)
	ss, _ := d_second["skills_summary"].(json.Object)
	testing.expect_value(t, ir_int(ss, "marked_stale"), 1)
	testing.expect_value(t, ir_int(ss, "archived"), 1)

	// Verify on-disk statuses: agent-old is archived (NOT deleted!), user/pinned/locked still active.
	recs, _ := skills_scan_all(context.temp_allocator)
	for rec in recs {
		switch rec.meta.name {
		case "agent-stale":
			testing.expect_value(t, rec.effective_status, "stale")
		case "agent-old":
			testing.expect_value(t, rec.effective_status, "archived")
			testing.expect(t, os.is_file(rec.abs_path), "archived skill must never be deleted")
		case "user-old", "agent-pinned", "agent-locked":
			testing.expect_value(t, rec.effective_status, "active")
		}
	}
}
