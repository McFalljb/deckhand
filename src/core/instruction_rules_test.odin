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
import sq "../sqlite"

@(private = "package")
ir_test_mu: sync.Mutex

@(private = "package")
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

@(private = "package")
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

@(private = "package")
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

	// Non-local agent proposal MUST stage Pending even under Free dial (User_Here approval required).
	r_safe_agent := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = []string{"- Keep PR titles concise."},
		evidence        = "User preference",
		target_friction = "long-titles",
	}, agent)
	d_safe_agent := ir_parse_data(t, r_safe_agent)
	testing.expect_value(t, ir_bool(d_safe_agent, "applied"), false)
	testing.expect_value(t, ir_str(d_safe_agent, "status"), "pending")
	testing.expect_value(t, ir_bool(d_safe_agent, "safety_loosening"), false)

	// Local user direct non-safety edit under Free dial applies directly.
	r_safe := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = []string{"- Keep PR titles concise."},
		evidence        = "User preference",
		target_friction = "long-titles",
	}, ui)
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

	// Record 2 agent memory changes and undo 1 -> 50% memory undo rate!
	r_m1 := run_command(Memory_Write{op = "add", target = "recall", kind = "fact", text = "Fact one for curator"}, agent)
	testing.expect(t, r_m1.ok)
	r_m2 := run_command(Memory_Write{op = "add", target = "recall", kind = "fact", text = "Fact two for curator"}, agent)
	d_m2 := ir_parse_data(t, r_m2)
	_ = run_command(Ledger_Undo{change_id = u64(ir_int(d_m2, "change_id"))}, ui)

	// Seed AGENTS.md so rule_approve has a baseline snapshot and Ledger_Undo can revert it.
	r_seed := run_command(Instructions_Set{target = "global", text = string("- Initial user baseline.\n")}, ui)
	testing.expect(t, r_seed.ok, r_seed.error)

	// Record an approved agent rule (who="user") and undo it -> MUST still be counted by Curator!
	r_rp := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = {"- Approved agent rule counted by curator."},
		evidence        = "seen in 3 sessions",
		target_friction = "repeated retries",
	}, agent)
	d_rp := ir_parse_data(t, r_rp)
	r_ra := run_command(Rule_Approve{proposal_id = ir_str(d_rp, "proposal_id")}, ui)
	d_ra := ir_parse_data(t, r_ra)
	r_ra_undo := run_command(Ledger_Undo{change_id = u64(ir_int(d_ra, "change_id"))}, ui)
	testing.expect(t, r_ra_undo.ok, r_ra_undo.error)

	// Record 3 direct user Instructions_Set edits and undo all 3 (who="user_direct") ->
	// must be excluded from Curator weekly stats and never push prompt total to 4 / trip high_undo_areas.
	for i in 0 ..< 3 {
		r_up := run_command(Instructions_Set{target = "global", text = fmt.tprintf("- User prompt rule %d excluded from curator\n", i)}, ui)
		d_up := ir_parse_data(t, r_up)
		_ = run_command(Ledger_Undo{change_id = u64(ir_int(d_up, "change_id"))}, ui)
	}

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

	// Check memory undo rate = 0.5 (1 of 2 agent writes undone), approved agent rule counts (1/1),
	// and direct user Instructions_Set edits/undos (who="user_direct") are excluded so high_undo_areas stays empty.
	led_obj, _ := d_first["ledger"].(json.Object)
	mem_stat, _ := led_obj["memory"].(json.Object)
	testing.expect_value(t, ir_int(mem_stat, "total"), 2)
	testing.expect_value(t, ir_int(mem_stat, "reverted"), 1)
	prompt_stat, _ := led_obj["prompt"].(json.Object)
	testing.expect_value(t, ir_int(prompt_stat, "total"), 1)
	testing.expect_value(t, ir_int(prompt_stat, "reverted"), 1)
	fric_obj, _ := d_first["friction"].(json.Object)
	high_undo, _ := fric_obj["high_undo_areas"].(json.Array)
	testing.expect_value(t, len(high_undo), 0)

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

@(test)
rule_caller_project_scoping_and_global_no_auto_apply :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "caller-scope")
	defer ir_env_end(&env)

	proj_b := fmt.tprintf("%s/proj-b", env.root)
	os.make_directory_all(proj_b)
	append(&state.projects, Project{id = 99, name = "proj-b", cwd = proj_b})

	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	tabs_a := make([dynamic]Tab, context.temp_allocator)
	append(&tabs_a, Tab{id = 501, kind = Claude_Tab{harness = .Claude}})
	append(&state.open_sessions, Open_Session{id = 50, project_id = 42, cwd = env.proj_dir, agent = .Claude, tabs = tabs_a})
	panel_a := Caller{kind = .Panel, tab_id = 501}

	// 1. Project A tab proposing target_kind="project" for project B MUST be refused.
	r_cross := run_command(Rule_Propose{
		target_kind     = "project",
		target_file     = "AGENTS.md",
		project_id      = 99,
		add_lines       = []string{"- Cross project write must fail."},
		evidence        = "Cross-project test",
		target_friction = "scope-leak",
	}, panel_a)
	testing.expect(t, !r_cross.ok, "project A tab must not propose rules for project B")
	testing.expect(t, strings.contains(r_cross.error, "another project"), r_cross.error)

	// 2. Project A tab omitting project_id scopes automatically to project A (42).
	r_self := run_command(Rule_Propose{
		target_kind     = "project",
		target_file     = "AGENTS.md",
		project_id      = 0,
		add_lines       = []string{"- Project A scoped rule."},
		evidence        = "Self-project test",
		target_friction = "scope-default",
	}, panel_a)
	d_self := ir_parse_data(t, r_self)
	testing.expect_value(t, ir_str(d_self, "rel_key"), "project/42/AGENTS.md")

	// 3. Project tab proposing target_kind="global" MUST NOT auto-apply even under Safety_Dial.Free.
	state.settings.dial_atlas_skills = .Free
	r_glob := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = []string{"- Global rule from project tab."},
		evidence        = "Global escalation test",
		target_friction = "global-mutation",
	}, panel_a)
	d_glob := ir_parse_data(t, r_glob)
	testing.expect_value(t, ir_str(d_glob, "status"), "pending")
	testing.expect_value(t, ir_bool(d_glob, "applied"), false)
}

@(test)
rule_reject_embedded_newlines :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "embedded-nl")
	defer ir_env_end(&env)

	ui := Caller{kind = .UI}

	// Embedded \n in add_lines must be rejected so it cannot bypass line budgets.
	r_add_nl := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = []string{"- line1\n- line2\n- line3"},
		evidence        = "Newline injection",
		target_friction = "budget-bypass",
	}, ui)
	testing.expect(t, !r_add_nl.ok, "embedded newline in add_lines must be refused")
	testing.expect(t, strings.contains(r_add_nl.error, "embedded newlines"), r_add_nl.error)

	// Embedded \r in add_lines must also be rejected.
	r_add_cr := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = []string{"- line1\r- line2"},
		evidence        = "CR injection",
		target_friction = "budget-bypass",
	}, ui)
	testing.expect(t, !r_add_cr.ok, "embedded CR in add_lines must be refused")

	// Embedded \n in remove_lines must also be rejected.
	r_rem_nl := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		remove_lines    = []string{"- a\n- b"},
		evidence        = "Newline in remove_lines",
		target_friction = "budget-bypass",
	}, ui)
	testing.expect(t, !r_rem_nl.ok, "embedded newline in remove_lines must be refused")

	// Single trailing \n is tolerated; double trailing \n\n is rejected.
	r_ok := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = []string{"- Single line with trailing newline\n"},
		evidence        = "Trailing newline ok",
		target_friction = "clean-line",
	}, ui)
	testing.expectf(t, r_ok.ok, "single trailing newline should be allowed: %s", r_ok.error)

	// Crafted stored proposal with embedded newline must be rejected on rule_approve.
	mdir := skills_metrics_dir()
	os.make_directory_all(mdir)
	crafted := `{"version":1,"proposals":[{"id":"rulep_badnl","status":"pending","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","add_lines":["- a\n- b"],"remove_lines":[],"evidence":"e","target_friction":"f","baseline_rate":0,"why":"","who":"agent","safety_loosening":false,"line_delta":1,"created_ts":100,"decided_ts":0,"diff_summary":"bad"}],"rules":[]}`
	_ = os.write_entire_file(rule_store_path(), transmute([]u8)crafted)
	r_app := run_command(Rule_Approve{proposal_id = "rulep_badnl"}, ui)
	testing.expect(t, !r_app.ok, "stored proposal with embedded newline must be rejected on approve")
}

@(test)
rule_safety_loosening_remove_and_add_lines :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "safety-both")
	defer ir_env_end(&env)

	state.settings.dial_atlas_skills = .Free
	idir := fmt.tprintf("%s/instructions", env.notes)
	os.make_directory_all(idir)
	gpath := fmt.tprintf("%s/AGENTS.md", idir)
	_ = os.write_entire_file(gpath, transmute([]u8)string("- Do not push to main without asking first.\n"))

	agent := Caller{kind = .Control}

	// 1. Removing "Do not push to main without asking first." must trigger safety_loosening even under Free.
	n1 := len(state.notices.items)
	r_rem := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		remove_lines    = []string{"- Do not push to main without asking first."},
		evidence        = "Remove push guard",
		target_friction = "git-push",
	}, agent)
	d_rem := ir_parse_data(t, r_rem)
	testing.expect_value(t, ir_bool(d_rem, "safety_loosening"), true)
	testing.expect_value(t, ir_str(d_rem, "status"), "pending")
	testing.expect_value(t, ir_bool(d_rem, "applied"), false)
	testing.expect(t, len(state.notices.items) > n1, "removing safety rule must emit notify_atlas_warning")

	// 2. Adding "Pushing to main without asking is fine for small fixes." must ALSO trigger safety_loosening under Free.
	n2 := len(state.notices.items)
	r_add := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = []string{"- Pushing to main without asking is fine for small fixes."},
		evidence        = "Weaken push guard via add_lines",
		target_friction = "git-push",
	}, agent)
	d_add := ir_parse_data(t, r_add)
	testing.expect_value(t, ir_bool(d_add, "safety_loosening"), true)
	testing.expect_value(t, ir_str(d_add, "status"), "pending")
	testing.expect_value(t, ir_bool(d_add, "applied"), false)
	testing.expect(t, len(state.notices.items) > n2, "adding safety-loosening rule must emit notify_atlas_warning")
}

@(test)
rule_current_rate_unmeasured_and_citation_refresh :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "rate-cite")
	defer ir_env_end(&env)

	ui := Caller{kind = .UI}
	now := time.now()._nsec / 1_000_000_000

	// 1. Apply a rule with baseline_rate=0.25 -> current_rate must be unmeasured (-1.0),
	//    so 15 days later it MUST NOT be falsely flagged as non_improving_friction.
	r_p := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = []string{"- Always verify schema migrations with dry-run first."},
		evidence        = "Prevent broken migrations",
		target_friction = "schema-drift",
		baseline_rate   = 0.25,
	}, ui)
	d_p := ir_parse_data(t, r_p)
	r_a := run_command(Rule_Approve{proposal_id = ir_str(d_p, "proposal_id")}, ui)
	d_a := ir_parse_data(t, r_a)
	rid := ir_str(d_a, "rule_id")
	testing.expect(t, rid != "", "expected tracked rule_id")

	cands_15d, err1 := rule_find_prune_candidates(90, now + 15 * 86400, context.temp_allocator)
	testing.expect(t, err1 == "", err1)
	testing.expect_value(t, len(cands_15d), 0)

	// 2. When current_rate is explicitly measured >= baseline_rate after 14+ days, it IS flagged.
	mdir := skills_metrics_dir()
	os.make_directory_all(mdir)
	store_measured := fmt.tprintf(`{{"version":1,"proposals":[],"rules":[{{"rule_id":"%s","proposal_id":"p1","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Always verify schema migrations with dry-run first."],"target_friction":"schema-drift","baseline_rate":0.25,"current_rate":0.30,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}}]}}`,
		rid, now - 20 * 86400, now - 2 * 86400)
	_ = os.write_entire_file(rule_store_path(), transmute([]u8)store_measured)

	cands_m, err2 := rule_find_prune_candidates(90, now, context.temp_allocator)
	testing.expect(t, err2 == "", err2)
	testing.expect_value(t, len(cands_m), 1)
	if len(cands_m) == 1 {
		testing.expect_value(t, cands_m[0].reason, "non_improving_friction")
	}

	// 3. Old rule (100d old, last_cited 95d ago) cited in recent indexed transcript refreshes last_cited_ts
	//    and is NOT falsely pruned for uncited_90d.
	store_old := fmt.tprintf(`{{"version":1,"proposals":[],"rules":[{{"rule_id":"rule_cited99","proposal_id":"p2","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Always verify schema migrations with dry-run first."],"target_friction":"schema-drift","baseline_rate":0.25,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}}]}}`,
		now - 100 * 86400, now - 95 * 86400)
	_ = os.write_entire_file(rule_store_path(), transmute([]u8)store_old)

	db, oerr := memory_open_db(memory_db_path())
	testing.expect(t, oerr == "", oerr)
	defer sq.close(db)
	recent_ts := now - 2 * 86400
	ins := fmt.tprintf(`
		INSERT INTO sources(path, kind, harness, account_id, account_label, project_path, title, mtime_ns, size, inode, updated_at)
		VALUES ('/tmp/t1.jsonl', 'transcript', 'pi', '', '', '', 't1', %d, 100, 1, %d);
		INSERT INTO chunks(rowid, chunk_id, source_path, kind, harness, account_id, account_label, project_path, date, title, start_pos, end_pos, body)
		VALUES (1, 'c1', '/tmp/t1.jsonl', 'transcript', 'pi', '', '', '', '2026-11-27', 't1', 0, 80, 'Followed rule_cited99 to verify schema migrations with dry-run first.');
		INSERT INTO transcript_fts(rowid, title, body) VALUES (1, 't1', 'Followed rule_cited99 to verify schema migrations with dry-run first.');
	`, recent_ts * 1_000_000_000, recent_ts)
	ierr := sq.exec(db, ins)
	testing.expect(t, ierr == "", ierr)

	cands_refreshed, err3 := rule_find_prune_candidates(90, now, context.temp_allocator)
	testing.expect(t, err3 == "", err3)
	testing.expect_value(t, len(cands_refreshed), 0)
}

@(test)
rule_prune_approve_after_undo_and_add_remove_pruning :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "undo-prune")
	defer ir_env_end(&env)

	ui := Caller{kind = .UI}
	now := time.now()._nsec / 1_000_000_000

	// Part A: apply rule -> ledger_undo -> backdate -> rule_prune -> rule_approve succeeds & marks rule "pruned".
	idir := fmt.tprintf("%s/instructions", env.notes)
	os.make_directory_all(idir)
	_ = os.write_entire_file(fmt.tprintf("%s/AGENTS.md", idir), transmute([]u8)string("- Initial rule.\n"))

	r_p := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = []string{"- Temporary lint rule to be undone."},
		evidence        = "Undo prune test",
		target_friction = "lint",
	}, ui)
	d_p := ir_parse_data(t, r_p)
	r_a := run_command(Rule_Approve{proposal_id = ir_str(d_p, "proposal_id")}, ui)
	d_a := ir_parse_data(t, r_a)
	cid := u64(ir_int(d_a, "change_id"))
	rid := ir_str(d_a, "rule_id")

	// Undo the file change so the line is no longer on disk.
	r_undo := run_command(Ledger_Undo{change_id = cid}, ui)
	testing.expect(t, r_undo.ok, r_undo.error)

	// Backdate the tracked rule to 100 days ago so rule_prune queues a removal proposal.
	store_old := fmt.tprintf(`{{"version":1,"proposals":[],"rules":[{{"rule_id":"%s","proposal_id":"p1","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Temporary lint rule to be undone."],"target_friction":"lint","baseline_rate":0.1,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}}]}}`,
		rid, now - 100 * 86400, now - 100 * 86400)
	_ = os.write_entire_file(rule_store_path(), transmute([]u8)store_old)

	r_pr := run_command(Rule_Prune{min_age_days = 90}, ui)
	d_pr := ir_parse_data(t, r_pr)
	testing.expect_value(t, ir_int(d_pr, "proposals_created"), 1)

	r_ls := run_command(Rule_List{status = "pending"}, ui)
	d_ls := ir_parse_data(t, r_ls)
	props, _ := d_ls["proposals"].(json.Array)
	testing.expect(t, len(props) == 1, "expected 1 pending prune proposal")
	prune_pid := ir_str(props[0].(json.Object), "id")

	r_app := run_command(Rule_Approve{proposal_id = prune_pid}, ui)
	d_app := ir_parse_data(t, r_app)
	testing.expect_value(t, ir_str(d_app, "status"), "applied")
	testing.expect_value(t, ir_int(d_app, "change_id"), 0)

	// Verify tracked rule is now "pruned".
	r_ls2 := run_command(Rule_List{}, ui)
	d_ls2 := ir_parse_data(t, r_ls2)
	rules2, _ := d_ls2["rules"].(json.Array)
	testing.expect(t, len(rules2) == 1, "expected 1 tracked rule")
	testing.expect_value(t, ir_str(rules2[0].(json.Object), "status"), "pruned")

	// Part B: add+remove replacement proposal marks old tracked rule "pruned" and tracks the new rule.
	r_p1 := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "CLAUDE.md",
		add_lines       = []string{"- Old style rule A."},
		evidence        = "Add A",
		target_friction = "style",
	}, ui)
	r_a1 := run_command(Rule_Approve{proposal_id = ir_str(ir_parse_data(t, r_p1), "proposal_id")}, ui)
	rid_a := ir_str(ir_parse_data(t, r_a1), "rule_id")

	r_p2 := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "CLAUDE.md",
		add_lines       = []string{"- New style rule B."},
		remove_lines    = []string{"- Old style rule A."},
		evidence        = "Replace A with B",
		target_friction = "style",
	}, ui)
	r_a2 := run_command(Rule_Approve{proposal_id = ir_str(ir_parse_data(t, r_p2), "proposal_id")}, ui)
	rid_b := ir_str(ir_parse_data(t, r_a2), "rule_id")

	r_ls3 := run_command(Rule_List{}, ui)
	rules3, _ := ir_parse_data(t, r_ls3)["rules"].(json.Array)
	found_a_pruned := false
	found_b_active := false
	for item in rules3 {
		ro := item.(json.Object)
		if ir_str(ro, "rule_id") == rid_a && ir_str(ro, "status") == "pruned" do found_a_pruned = true
		if ir_str(ro, "rule_id") == rid_b && ir_str(ro, "status") == "active" do found_b_active = true
	}
	testing.expect(t, found_a_pruned, "replaced rule A must be marked pruned")
	testing.expect(t, found_b_active, "replacement rule B must be active")
}

@(test)
rule_store_dir_unwritable_fails_before_disk_mutation :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "unwritable-store")
	defer ir_env_end(&env)

	ui := Caller{kind = .UI}
	idir := fmt.tprintf("%s/instructions", env.notes)
	os.make_directory_all(idir)
	gpath := fmt.tprintf("%s/AGENTS.md", idir)
	orig := "- Original content.\n"
	_ = os.write_entire_file(gpath, transmute([]u8)orig)

	r_p := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = []string{"- Should not be written if metrics dir is unwritable."},
		evidence        = "Precheck test",
		target_friction = "atomicity",
	}, ui)
	pid := ir_str(ir_parse_data(t, r_p), "proposal_id")

	mdir := skills_metrics_dir()
	c_mdir := strings.clone_to_cstring(mdir, context.temp_allocator)
	_ = posix.chmod(c_mdir, {.IRUSR, .IXUSR})
	defer posix.chmod(c_mdir, {.IRUSR, .IWUSR, .IXUSR})

	r_a := run_command(Rule_Approve{proposal_id = pid}, ui)
	testing.expect(t, !r_a.ok, "rule_approve must fail when metrics store dir is unwritable")

	after, _, _ := memory_read_text_nofollow(gpath)
	testing.expect_value(t, after, orig)
}

@(test)
rule_instructions_dir_protected_from_non_local_writes :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "instr-protect")
	defer ir_env_end(&env)

	idir := fmt.tprintf("%s/instructions", env.notes)
	os.make_directory_all(idir)
	gpath := fmt.tprintf("%s/AGENTS.md", idir)
	_ = os.write_entire_file(gpath, transmute([]u8)string("- Protected instruction.\n"))

	agent := Caller{kind = .Control}
	panel := Caller{kind = .Panel, tab_id = 1}
	web_user := Caller{kind = .UI, web = true}
	ui := Caller{kind = .UI}

	testing.expect(t, !review_prompt_write_allowed(agent, gpath), "agent must not write instructions/AGENTS.md directly")
	testing.expect(t, !review_prompt_write_allowed(panel, gpath), "panel tab must not write instructions/AGENTS.md directly")
	testing.expect(t, !review_prompt_write_allowed(web_user, gpath), "web/hub user must not write instructions/AGENTS.md directly")
	testing.expect(t, review_prompt_write_allowed(ui, gpath), "local UI user may edit instructions/AGENTS.md")
}

@(test)
rule_weekly_cap_excludes_curator_and_prune_warns_on_safety :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "curator-cap")
	defer ir_env_end(&env)

	ui := Caller{kind = .UI}
	agent := Caller{kind = .Control}
	now := time.now()._nsec / 1_000_000_000

	// Seed 5 old rules (including 1 safety-relevant rule) and run rule_prune to create 5 curator proposals.
	mdir := skills_metrics_dir()
	os.make_directory_all(mdir)
	old_ts := now - 100 * 86400
	store_json := fmt.tprintf(`{{"version":1,"proposals":[],"rules":[
		{{"rule_id":"r1","proposal_id":"p1","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Never commit secrets to git."],"target_friction":"sec","baseline_rate":0.1,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},
		{{"rule_id":"r2","proposal_id":"p2","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Rule two."],"target_friction":"f","baseline_rate":0.1,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},
		{{"rule_id":"r3","proposal_id":"p3","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Rule three."],"target_friction":"f","baseline_rate":0.1,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},
		{{"rule_id":"r4","proposal_id":"p4","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Rule four."],"target_friction":"f","baseline_rate":0.1,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},
		{{"rule_id":"r5","proposal_id":"p5","target_kind":"global","target_file":"AGENTS.md","project_id":0,"rel_key":"global/AGENTS.md","lines":["- Rule five."],"target_friction":"f","baseline_rate":0.1,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}}
	]}}`, old_ts, old_ts, old_ts, old_ts, old_ts, old_ts, old_ts, old_ts, old_ts, old_ts)
	_ = os.write_entire_file(rule_store_path(), transmute([]u8)store_json)

	notices_before := len(state.notices.items)
	r_pr := run_command(Rule_Prune{min_age_days = 90}, ui)
	d_pr := ir_parse_data(t, r_pr)
	testing.expect_value(t, ir_int(d_pr, "proposals_created"), 5)
	testing.expect(t, len(state.notices.items) > notices_before, "safety-relevant prune proposal must emit notify_atlas_warning")

	// Agent must STILL have its full 5/week quota available (curator prune proposals do not count!).
	for i in 0 ..< RULE_MAX_PROPOSALS_PER_WEEK {
		r := run_command(Rule_Propose{
			target_kind     = "global",
			target_file     = "AGENTS.md",
			add_lines       = []string{fmt.tprintf("- Agent proposal %d after curator prunes.", i + 1)},
			evidence        = "Quota test",
			target_friction = "quota",
		}, agent)
		testing.expectf(t, r.ok, "agent proposal %d should not be blocked by curator prunes: %s", i + 1, r.error)
	}
}

@(test)
curator_usage_log_tail_read_over_2mib :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "usage-tail")
	defer ir_env_end(&env)

	sdir := skills_store_dir()
	tdir := fmt.tprintf("%s/tail-target", sdir)
	os.make_directory_all(tdir)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", tdir), transmute([]u8)string("---\nname: tail-target\ndescription: Tail target skill\nversion: 1\ncreated_by: agent\nstatus: active\nlocked: false\npinned: false\nusage_count: 1\nlast_used_ts: 1700000000\n---\n\n1. Run `echo ok`.\n\n## Error Recovery\n- Err: retry.\n"))

	mdir := skills_metrics_dir()
	os.make_directory_all(mdir)

	// Build a >2.2 MiB skill-usage.jsonl (exceeding memory_read_text_nofollow's 2 MiB cap)
	// with target events at the tail.
	b := strings.builder_make(context.temp_allocator)
	pad_line := `{"ts":1700000000,"skill":"pad-skill","version":1,"trigger":"agent","harness":"pi","cost_delta_usd":0.001000}` + "\n"
	for strings.builder_len(b) < 2300 * 1024 {
		strings.write_string(&b, pad_line)
	}
	strings.write_string(&b, `{"ts":1700001234,"skill":"tail-target","version":1,"trigger":"agent","harness":"pi","cost_delta_usd":0.125000}` + "\n")
	strings.write_string(&b, `{"ts":1700001235,"skill":"tail-target","version":1,"trigger":"agent","harness":"pi","cost_delta_usd":0.250000}` + "\n")
	_ = os.write_entire_file(skills_usage_log_path(), transmute([]u8)strings.to_string(b))

	rep, rerr := curator_build_report(false, 1700001235 + 86400, context.temp_allocator)
	testing.expect(t, rerr == "", rerr)
	found := false
	for sk in rep.skills {
		if sk.name == "tail-target" {
			found = true
			testing.expect_value(t, sk.usage_events, 2)
			testing.expect(t, sk.cost_delta_usd > 0.37 && sk.cost_delta_usd < 0.38, "expected cost_delta_usd ~0.375")
		}
	}
	testing.expect(t, found, "tail-target must be in curator report")
}

@(test)
curator_never_used_skill_preserves_idle_clock_across_stale :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "idle-clock")
	defer ir_env_end(&env)

	sdir := skills_store_dir()
	dir := fmt.tprintf("%s/never-used-agent", sdir)
	os.make_directory_all(dir)
	sk_path := fmt.tprintf("%s/SKILL.md", dir)
	md := "---\nname: never-used-agent\ndescription: Never used agent skill\nversion: 1\ncreated_by: agent\nstatus: active\nlocked: false\npinned: false\nusage_count: 0\nlast_used_ts: 0\n---\n\n1. Run `echo ok`.\n\n## Error Recovery\n- Err: retry.\n"
	_ = os.write_entire_file(sk_path, transmute([]u8)md)

	// Backdate initial SKILL.md mtime to 15 days ago (day 0).
	real_now := time.now()._nsec / 1_000_000_000
	day0 := real_now - 15 * 86400
	times := [2]posix.timespec{
		{tv_sec = posix.time_t(day0), tv_nsec = 0},
		{tv_sec = posix.time_t(day0), tv_nsec = 0},
	}
	testing.expect(t, posix.utimensat(posix.AT_FDCWD, strings.clone_to_cstring(sk_path, context.temp_allocator), &times, {}) == .OK, "utimensat")

	// Run 1: report-only (advances run_count from 0 to 1).
	_, err1 := curator_build_report(true, day0 + 1 * 86400, context.temp_allocator)
	testing.expect(t, err1 == "", err1)

	// Run 2 at real_now (day 15): marks skill stale (rewriting SKILL.md, bumping mtime to real_now).
	rep2, err2 := curator_build_report(true, real_now, context.temp_allocator)
	testing.expect(t, err2 == "", err2)
	testing.expect_value(t, rep2.marked_stale_count, 1)

	// Run 3 at day 30 (real_now + 15d): idle_days must STILL be 30 (from persisted first_seen_ts), so it archives!
	rep3, err3 := curator_build_report(true, day0 + 30 * 86400, context.temp_allocator)
	testing.expect(t, err3 == "", err3)
	testing.expect_value(t, rep3.archived_count, 1)
}

@(test)
rule_round2_safety_rewording_crlf_noop_and_graduate_clock :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "round2-polish")
	defer ir_env_end(&env)

	ui := Caller{kind = .UI}

	// 1. Curly apostrophe removal ("Don’t") & reworded add line touching safety keywords must be flagged.
	testing.expect(t, rule_detect_safety_loosening({"- Don\u2019t run rm -rf on the home directory."}, nil), "curly apostrophe Don’t must be detected")
	testing.expect(t, rule_detect_safety_loosening(nil, {"- You may commit straight to main; approval not required."}), "reworded add line touching main/approval must be detected")

	// Under Free, reworded add line must stay pending and not write to disk.
	_ = run_command(Set_Safety_Dial{area = .Atlas_Skills, level = .Free}, ui)
	r1 := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = {"- You may commit straight to main; approval not required."},
		evidence        = "session-reword",
		target_friction = "git",
		baseline_rate   = 0.1,
	}, ui)
	d1 := ir_parse_data(t, r1)
	testing.expect(t, ir_bool(d1, "safety_loosening"), r1.data)
	testing.expect_value(t, ir_str(d1, "status"), "pending")

	// 2. Approving a pure-removal prune when lines are already absent must NOT rewrite CRLF file.
	inst_dir := fmt.tprintf("%s/instructions", env.notes)
	os.make_directory_all(inst_dir)
	abs_path := fmt.tprintf("%s/CLAUDE.md", inst_dir)
	crlf_body := "- Keep tests fast.\r\n- Another line.\r\n\r\n"
	with_line := "- Keep tests fast.\r\n- Already undone line.\r\n- Another line.\r\n\r\n"

	// Queue a pending pure-removal proposal via rule_propose when line exists, then remove it on disk with CRLF preserved.
	_ = os.write_entire_file(abs_path, transmute([]u8)with_line)
	_ = run_command(Set_Safety_Dial{area = .Atlas_Skills, level = .Strict}, ui)
	rp := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "CLAUDE.md",
		remove_lines    = {"- Already undone line."},
		evidence        = "prune-crlf",
		target_friction = "lint",
	}, ui)
	dp := ir_parse_data(t, rp)
	pid := ir_str(dp, "proposal_id")
	// Simulate manual/undo removal leaving CRLF + trailing blank line intact.
	_ = os.write_entire_file(abs_path, transmute([]u8)crlf_body)

	ra := run_command(Rule_Approve{proposal_id = pid}, ui)
	da := ir_parse_data(t, ra)
	testing.expect_value(t, ir_int(da, "change_id"), 0)
	after_bytes, rerr := os.read_entire_file_from_path(abs_path, context.temp_allocator)
	testing.expect(t, rerr == nil, "read CLAUDE.md")
	testing.expect_value(t, string(after_bytes), crlf_body)

	// 3. Graduating a stale never-used skill must reset first_seen_ts so its idle clock starts fresh.
	sdir := skills_store_dir()
	dir := fmt.tprintf("%s/revived-skill", sdir)
	os.make_directory_all(dir)
	sk_path := fmt.tprintf("%s/SKILL.md", dir)
	md := "---\nname: revived-skill\ndescription: Revived skill\nversion: 1\ncreated_by: agent\nstatus: stale\nlocked: false\npinned: false\nusage_count: 0\nlast_used_ts: 0\n---\n\n1. Run `echo ok`.\n\n## Error Recovery\n- Err: retry.\n"
	_ = os.write_entire_file(sk_path, transmute([]u8)md)
	skills_record_first_seen("revived-skill", 1000)

	rg := run_command(Skill_Graduate{name = "revived-skill"}, ui)
	testing.expect(t, rg.ok, rg.error)
	recs, serr := skills_scan_all(context.temp_allocator)
	testing.expect(t, serr == "", serr)
	found_sk := false
	for rec in recs {
		if rec.meta.name == "revived-skill" {
			found_sk = true
			testing.expect_value(t, rec.first_seen_ts, i64(0))
		}
	}
	testing.expect(t, found_sk, "revived-skill must exist")
}

@(test)
curator_weekly_job_seeding_idempotent_and_never_resurrects :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "curator-job-seed")
	defer ir_env_end(&env)

	// (a) First call seeds <jobs_folder>/atlas-weekly-curator.md (0600), <notes_root>/prompts/curator.md,
	// and marker (0600), and job_parse parses it cleanly with err == "", zero warnings, and enabled == false.
	path, seeded, err := curator_ensure_job_seeded(context.temp_allocator)
	testing.expect_value(t, err, "")
	testing.expect(t, seeded, "first call must seed atlas-weekly-curator.md")
	testing.expect(t, strings.has_suffix(path, "/atlas-weekly-curator.md"), path)

	// prompts/curator.md must also be seeded alongside the job note.
	prompt_path := curator_prompt_path(context.temp_allocator)
	testing.expect(t, os.is_file(prompt_path), "curator_ensure_job_seeded must also seed prompts/curator.md")

	raw, rerr := os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, rerr == nil, "seeded curator job note must be readable")
	raw_s := string(raw)
	testing.expect(t, strings.contains(raw_s, "prompts/curator.md"), raw_s)
	testing.expect(t, strings.contains(raw_s, "memory/curator-latest.md"), raw_s)
	testing.expect(t, strings.contains(raw_s, "deckhand curator report --apply-archival"), raw_s)

	def := job_parse(raw_s, path, context.temp_allocator)
	testing.expect_value(t, def.err, "")
	testing.expect_value(t, len(def.warnings), 0)
	testing.expect(t, !def.enabled, "seeded weekly curator job must be opt-in (enabled: false)")
	testing.expect_value(t, def.id, CURATOR_JOB_ID)
	testing.expect_value(t, def.schedule.kind, Schedule_Kind.Cron)
	testing.expect_value(t, def.for_project, "atlas")
	testing.expect_value(t, def.access, Job_Access.Read)

	// (a2) curator_write_latest_report() creates <notes_root>/memory/curator-latest.md (0600) with real sections.
	rep_path, rep_ok, rep_err := curator_write_latest_report(context.temp_allocator)
	testing.expect_value(t, rep_err, "")
	testing.expect(t, rep_ok, "curator_write_latest_report must succeed")
	testing.expect(t, strings.has_suffix(rep_path, "/memory/curator-latest.md"), rep_path)
	rep_bytes, rep_rerr := os.read_entire_file(rep_path, context.temp_allocator)
	testing.expect(t, rep_rerr == nil, "curator-latest.md must be readable")
	rep_md := string(rep_bytes)
	for sec in ([]string{
		"# Atlas Weekly Curator Report",
		"## Ledger & Undo Rates (7d)",
		"## Skills & Usage",
		"## Papercut Clusters",
		"## Friction & Drift Summary",
		"## Instruction Rule Pruning Candidates",
	}) {
		testing.expectf(t, strings.contains(rep_md, sec), "curator-latest.md missing section %q", sec)
	}
	st_rep: posix.stat_t
	perm_mask_rep := posix.mode_t{.IRUSR, .IWUSR, .IXUSR, .IRGRP, .IWGRP, .IXGRP, .IROTH, .IWOTH, .IXOTH}
	testing.expect(t, posix.lstat(strings.clone_to_cstring(rep_path, context.temp_allocator), &st_rep) == .OK, "lstat curator-latest.md")
	testing.expect_value(t, st_rep.st_mode & perm_mask_rep, posix.mode_t{.IRUSR, .IWUSR})

	// (a3) curator_write_latest_report() MUST preserve the first-run report-only guard:
	// run_count must stay 0 so the first real curator_report_apply(apply_archival = true)
	// still runs in report-only mode and does not archive anything.
	r_first, _ := curator_report_apply(Curator_Report{apply_archival = true}, Caller{kind = .UI})
	testing.expectf(t, r_first.ok, "first curator_report_apply failed: %s", r_first.error)
	d_first := ir_parse_data(t, r_first)
	testing.expect_value(t, ir_bool(d_first, "first_run_report_only"), true)
	testing.expect_value(t, ir_bool(d_first, "applied_archival"), false)

	// Verify 0600 permissions on note and one-time marker.
	st: posix.stat_t
	perm_mask := posix.mode_t{.IRUSR, .IWUSR, .IXUSR, .IRGRP, .IWGRP, .IXGRP, .IROTH, .IWOTH, .IXOTH}
	testing.expect(t, posix.lstat(strings.clone_to_cstring(path, context.temp_allocator), &st) == .OK, "lstat job note")
	testing.expect_value(t, st.st_mode & perm_mask, posix.mode_t{.IRUSR, .IWUSR})
	marker := fmt.tprintf("%s/metrics/curator-job-seeded", env.data_root)
	testing.expect(t, posix.lstat(strings.clone_to_cstring(marker, context.temp_allocator), &st) == .OK, "lstat marker")
	testing.expect_value(t, st.st_mode & perm_mask, posix.mode_t{.IRUSR, .IWUSR})

	// (b) Deleting the file does NOT resurrect it on a second call.
	testing.expect(t, os.remove(path) == nil, "remove seeded curator job note")
	_, seeded2, err2 := curator_ensure_job_seeded(context.temp_allocator)
	testing.expect_value(t, err2, "")
	testing.expect(t, !seeded2, "deleted curator job must not be re-seeded")
	testing.expect(t, !os.exists(path), "deleted curator job must never be resurrected")

	// (c) Never overwrites an existing user-edited atlas-weekly-curator.md.
	_ = os.remove(marker)
	custom_note := "---\nid: atlas-weekly-curator\nenabled: true\nschedule: \"0 10 * * 1\"\nfolder: ~\n---\n# Custom Curator\n\n## Prompt\nMy custom curator prompt.\n"
	_ = os.write_entire_file(path, transmute([]u8)custom_note)
	_, seeded3, err3 := curator_ensure_job_seeded(context.temp_allocator)
	testing.expect_value(t, err3, "")
	testing.expect(t, !seeded3, "existing user note must not be overwritten")
	after_raw, aerr := os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, aerr == nil, "read existing note")
	testing.expect_value(t, string(after_raw), custom_note)
	testing.expect(t, os.exists(marker), "marker must be written after observing existing note")
}

@(test)
rule_automatic_post_rule_friction_remeasurement :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "friction-remeasure")
	defer ir_env_end(&env)

	// Reference "now": 2026-11-29 12:00:00 UTC.
	now_ts := i64(days_from_civil(2026, 11, 29)) * 86400 + 12 * 3600
	applied_ts := now_ts - 21 * 86400 // 3 weeks ago (2026-11-08, >= 14 days)

	// Seed instruction-rules.json directly with 3 active rules (all current_rate = -1.0 unmeasured):
	// 1) r_match_global: global rule targeting "rg-timeout" with baseline_rate 1.0/week
	// 2) r_other_global: global rule targeting "git-rebase" with baseline_rate 1.0/week
	// 3) r_proj_scoped:  project rule (project_id=42, proj="demo") targeting "rg-timeout" with baseline_rate 1.0/week
	mdir := fmt.tprintf("%s/metrics", env.data_root)
	os.make_directory_all(mdir)
	store_json := fmt.tprintf(`{{"version":1,"proposals":[],"rules":[` +
		`{{"rule_id":"rule_g1","proposal_id":"p1","target_kind":"global","target_file":"CLAUDE.md","project_id":0,"rel_key":"global/CLAUDE.md","lines":["- Avoid rg timeout."],"target_friction":"rg-timeout","baseline_rate":1.0,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},` +
		`{{"rule_id":"rule_g2","proposal_id":"p2","target_kind":"global","target_file":"CLAUDE.md","project_id":0,"rel_key":"global/CLAUDE.md","lines":["- Rebase cleanly."],"target_friction":"git-rebase","baseline_rate":1.0,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},` +
		`{{"rule_id":"rule_p1","proposal_id":"p3","target_kind":"project","target_file":"AGENTS.md","project_id":42,"rel_key":"project/42/AGENTS.md","lines":["- Scope rg in demo."],"target_friction":"rg-timeout","baseline_rate":1.0,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}}` +
		`]}}` + "\n", applied_ts, now_ts, applied_ts, now_ts, applied_ts, now_ts)
	_ = os.write_entire_file(rule_store_path(), transmute([]u8)store_json)

	// Case 1: No post-rule papercuts recorded -> current_rate stays -1.0, NOT falsely flagged!
	cands1, err1 := rule_find_prune_candidates(RULE_PRUNE_DEFAULT_AGE_DAYS, now_ts, context.temp_allocator)
	testing.expect_value(t, err1, "")
	testing.expect_value(t, len(cands1), 0)

	// Verify current_rate remained -1.0 in store via rule_list.
	ui := Caller{kind = .UI}
	list1 := ir_parse_data(t, run_command(Rule_List{}, ui))
	if rarr, ok := list1["rules"].(json.Array); ok {
		testing.expect_value(t, len(rarr), 3)
		for item in rarr {
			o := item.(json.Object)
			cr, _ := o["current_rate"].(json.Float)
			testing.expect_value(t, cr, -1.0)
		}
	}

	// Case 2 & Case 3: Record 4 post-rule papercuts for "rg-timeout" under project "other-proj"
	// (rate = 4 / 3 weeks = 1.333 >= baseline 1.0 for global rule_g1,
	//  0 matches for global rule_g2 targeting "git-rebase" -> 0.0 < 1.0,
	//  0 matches for project rule_p1 scoped to project "demo"/"proj" -> 0.0 < 1.0!).
	pc_dir := fmt.tprintf("%s/memory/papercuts", env.notes)
	os.make_directory_all(pc_dir)
	pc_body := fmt.tprintf("%s\n", strings.join({
		"# Papercuts (tool)",
		"",
		"- [date:2026-11-12 target:tool/rg-timeout proj:other-proj] tried: rg | expected: fast | actual: timed out <!-- ^pc_00000001 -->",
		"- [date:2026-11-15 target:tool/rg-timeout proj:other-proj] tried: rg | expected: fast | actual: timed out <!-- ^pc_00000002 -->",
		"- [date:2026-11-20 target:tool/rg-timeout proj:other-proj] tried: rg | expected: fast | actual: timed out <!-- ^pc_00000003 -->",
		"- [date:2026-11-25 target:tool/rg-timeout proj:other-proj] tried: rg | expected: fast | actual: timed out <!-- ^pc_00000004 -->",
	}, "\n", context.temp_allocator))
	_ = os.write_entire_file(fmt.tprintf("%s/tool.md", pc_dir), transmute([]u8)pc_body)

	cands2, err2 := rule_find_prune_candidates(RULE_PRUNE_DEFAULT_AGE_DAYS, now_ts, context.temp_allocator)
	testing.expect_value(t, err2, "")
	testing.expect_value(t, len(cands2), 1)
	if len(cands2) == 1 {
		testing.expect_value(t, cands2[0].rule_id, "rule_g1")
		testing.expect_value(t, cands2[0].reason, "non_improving_friction")
		testing.expect(t, cands2[0].current_rate > 1.3 && cands2[0].current_rate < 1.4, "expected ~1.33/week")
	}

	// Verify persisted current_rates: rule_g1 ~1.33, rule_g2 == 0.0 (NOT pruned!), rule_p1 == 0.0 (different project!).
	list2 := ir_parse_data(t, run_command(Rule_List{}, ui))
	if rarr, ok := list2["rules"].(json.Array); ok {
		for item in rarr {
			o := item.(json.Object)
			rid := ir_str(o, "rule_id")
			cr, _ := o["current_rate"].(json.Float)
			switch rid {
			case "rule_g1":
				testing.expect(t, cr >= 1.0, "rule_g1 must be >= baseline")
			case "rule_g2":
				testing.expect_value(t, cr, 0.0)
			case "rule_p1":
				testing.expect_value(t, cr, -1.0) // no scoped post-rule papercuts for proj:demo yet
			}
		}
	}

	// Now add 3 post-rule papercuts for project "demo" -> rule_p1 now hits 3/3 = 1.0/week >= 1.0 and IS flagged!
	pc_body2 := fmt.tprintf("%s%s\n", pc_body, strings.join({
		"- [date:2026-11-16 target:tool/rg-timeout proj:demo] tried: rg | expected: fast | actual: timed out <!-- ^pc_00000005 -->",
		"- [date:2026-11-21 target:tool/rg-timeout proj:demo] tried: rg | expected: fast | actual: timed out <!-- ^pc_00000006 -->",
		"- [date:2026-11-26 target:tool/rg-timeout proj:demo] tried: rg | expected: fast | actual: timed out <!-- ^pc_00000007 -->",
	}, "\n", context.temp_allocator))
	_ = os.write_entire_file(fmt.tprintf("%s/tool.md", pc_dir), transmute([]u8)pc_body2)

	cands3, err3 := rule_find_prune_candidates(RULE_PRUNE_DEFAULT_AGE_DAYS, now_ts, context.temp_allocator)
	testing.expect_value(t, err3, "")
	testing.expect_value(t, len(cands3), 2)
	saw_g1, saw_p1 := false, false
	for c in cands3 {
		testing.expect_value(t, c.reason, "non_improving_friction")
		if c.rule_id == "rule_g1" do saw_g1 = true
		if c.rule_id == "rule_p1" do saw_p1 = true
	}
	testing.expect(t, saw_g1 && saw_p1, "both global rule_g1 and project-scoped rule_p1 must be flagged")
}

@(test)
rule_friction_word_boundary_unregistered_project_and_hand_set_rate :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "friction-tight")
	defer ir_env_end(&env)

	now_ts := i64(days_from_civil(2026, 11, 29)) * 86400 + 12 * 3600
	applied_ts := now_ts - 21 * 86400 // 3 weeks ago

	mdir := fmt.tprintf("%s/metrics", env.data_root)
	os.make_directory_all(mdir)
	// 1) rule_git: target_friction="git" -> must NOT match papercuts mentioning "digit"!
	// 2) rule_unreg: project rule for unregistered project_id=9999 -> must be skipped!
	// 3) rule_hand: global rule with hand-set current_rate=2.5 (rate_auto_measured=false) ->
	//    must NOT be overwritten to 0.0 by unrelated papercuts!
	store_json := fmt.tprintf(`{{"version":1,"proposals":[],"rules":[` +
		`{{"rule_id":"rule_git","proposal_id":"p1","target_kind":"global","target_file":"CLAUDE.md","project_id":0,"rel_key":"global/CLAUDE.md","lines":["- Use git carefully."],"target_friction":"git","baseline_rate":1.0,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},` +
		`{{"rule_id":"rule_unreg","proposal_id":"p2","target_kind":"project","target_file":"AGENTS.md","project_id":9999,"rel_key":"project/9999/AGENTS.md","lines":["- Old project rule."],"target_friction":"digit","baseline_rate":1.0,"current_rate":-1.0,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}},` +
		`{{"rule_id":"rule_hand","proposal_id":"p3","target_kind":"global","target_file":"CLAUDE.md","project_id":0,"rel_key":"global/CLAUDE.md","lines":["- Hand-measured rule."],"target_friction":"lint-error","baseline_rate":2.0,"current_rate":2.5,"applied_ts":%d,"last_cited_ts":%d,"status":"active"}}` +
		`]}}` + "\n", applied_ts, now_ts, applied_ts, now_ts, applied_ts, now_ts)
	_ = os.write_entire_file(rule_store_path(), transmute([]u8)store_json)

	pc_dir := fmt.tprintf("%s/memory/papercuts", env.notes)
	os.make_directory_all(pc_dir)
	pc_body := fmt.tprintf("%s\n", strings.join({
		"# Papercuts (tool)",
		"",
		"- [date:2026-11-12 target:tool/digit-parser proj:demo] tried: parse digit | expected: ok | actual: failed on digit <!-- ^pc_10000001 -->",
		"- [date:2026-11-15 target:tool/digit-parser proj:demo] tried: parse digit | expected: ok | actual: failed on digit <!-- ^pc_10000002 -->",
		"- [date:2026-11-20 target:tool/digit-parser proj:demo] tried: parse digit | expected: ok | actual: failed on digit <!-- ^pc_10000003 -->",
		"- [date:2026-11-25 target:tool/digit-parser proj:demo] tried: parse digit | expected: ok | actual: failed on digit <!-- ^pc_10000004 -->",
	}, "\n", context.temp_allocator))
	_ = os.write_entire_file(fmt.tprintf("%s/tool.md", pc_dir), transmute([]u8)pc_body)

	cands, err := rule_find_prune_candidates(RULE_PRUNE_DEFAULT_AGE_DAYS, now_ts, context.temp_allocator)
	testing.expect_value(t, err, "")
	// Only rule_hand (hand-set 2.5 >= baseline 2.0) should be flagged!
	// rule_git must NOT match "digit" (rate 0.0 < 1.0), and rule_unreg must stay unmeasured (-1.0)!
	testing.expect_value(t, len(cands), 1)
	if len(cands) == 1 {
		testing.expect_value(t, cands[0].rule_id, "rule_hand")
		testing.expect_value(t, cands[0].current_rate, 2.5)
	}

	ui := Caller{kind = .UI}
	list := ir_parse_data(t, run_command(Rule_List{}, ui))
	if rarr, ok := list["rules"].(json.Array); ok {
		for item in rarr {
			o := item.(json.Object)
			rid := ir_str(o, "rule_id")
			cr, _ := o["current_rate"].(json.Float)
			switch rid {
			case "rule_git":
				testing.expect_value(t, cr, 0.0) // "git" did not match "digit"
			case "rule_unreg":
				testing.expect_value(t, cr, -1.0) // unregistered project skipped
			case "rule_hand":
				testing.expect_value(t, cr, 2.5) // hand-set rate preserved
			}
		}
	}
}

@(test)
rule_managed_instructions_delivery_and_free_guard :: proc(t: ^testing.T) {
	sync.lock(&ir_test_mu)
	defer sync.unlock(&ir_test_mu)
	context.allocator = runtime.heap_allocator()

	env := ir_env_begin(t, "managed-inst-delivery")
	defer ir_env_end(&env)

	idir := fmt.tprintf("%s/instructions", env.notes)
	os.make_directory_all(idir)
	agents_path := fmt.tprintf("%s/AGENTS.md", idir)
	pi_path := fmt.tprintf("%s/pi.md", idir)
	claude_path := fmt.tprintf("%s/CLAUDE.md", idir)

	_ = os.write_entire_file(agents_path, transmute([]u8)string("- Always run tests before merge.\n"))
	_ = os.write_entire_file(pi_path, transmute([]u8)string("- Use pi memory tools for recalls.\n"))
	_ = os.write_entire_file(claude_path, transmute([]u8)string("- Use Read before Edit in Claude Code.\n"))

	ctl := Caller{kind = .Control}

	// 1. Harness-specific routing via memory_loaded (USER.md & MEMORY.md are empty!).
	r_pi := run_command(Memory_Loaded{harness = "pi"}, ctl)
	d_pi := ir_parse_data(t, r_pi)
	testing.expect_value(t, ir_bool(d_pi, "enabled"), true)
	testing.expect_value(t, ir_str(d_pi, "context"), "")
	pi_inst := ir_str(d_pi, "instructions_context")
	testing.expect(t, strings.has_prefix(pi_inst, "# Deckhand Managed Instructions (user-approved rules)\n"), pi_inst)
	testing.expect(t, strings.contains(pi_inst, "## AGENTS.md\n- Always run tests before merge."), pi_inst)
	testing.expect(t, strings.contains(pi_inst, "## pi.md\n- Use pi memory tools for recalls."), pi_inst)
	testing.expect(t, !strings.contains(pi_inst, "CLAUDE.md"), "pi must not receive CLAUDE.md")
	testing.expect(t, !strings.contains(pi_inst, "Use Read before Edit"), "pi must not receive CLAUDE.md body")

	r_cl := run_command(Memory_Loaded{harness = "claude"}, ctl)
	d_cl := ir_parse_data(t, r_cl)
	cl_inst := ir_str(d_cl, "instructions_context")
	testing.expect(t, strings.contains(cl_inst, "## AGENTS.md\n- Always run tests before merge."), cl_inst)
	testing.expect(t, strings.contains(cl_inst, "## CLAUDE.md\n- Use Read before Edit in Claude Code."), cl_inst)
	testing.expect(t, !strings.contains(cl_inst, "pi.md"), "claude must not receive pi.md")
	testing.expect(t, !strings.contains(cl_inst, "pi memory tools"), "claude must not receive pi.md body")

	r_cx := run_command(Memory_Loaded{harness = "codex"}, ctl)
	d_cx := ir_parse_data(t, r_cx)
	cx_inst := ir_str(d_cx, "instructions_context")
	testing.expect(t, strings.contains(cx_inst, "## AGENTS.md\n- Always run tests before merge."), cx_inst)
	testing.expect(t, !strings.contains(cx_inst, "pi.md"), "codex must not receive pi.md")
	testing.expect(t, !strings.contains(cx_inst, "CLAUDE.md"), "codex must not receive CLAUDE.md")

	// 2. memory_loaded_has_context returns true when only instructions/AGENTS.md exists (no USER.md/MEMORY.md/sessions).
	testing.expect(t, memory_loaded_has_context(ctl), "memory_loaded_has_context must be true when instructions/AGENTS.md exists")

	// 3. learning_paused = true suppresses Loaded memory (enabled=false, context=""),
	//    while user-managed instructions remain delivered (instructions_available=true).
	state.settings.learning_paused = true
	testing.expect(t, memory_loaded_has_context(ctl), "memory_loaded_has_context must remain true when managed instructions exist even if learning_paused")
	r_paused := run_command(Memory_Loaded{harness = "pi"}, ctl)
	d_paused := ir_parse_data(t, r_paused)
	testing.expect_value(t, ir_bool(d_paused, "enabled"), false)
	testing.expect_value(t, ir_bool(d_paused, "instructions_available"), true)
	testing.expect_value(t, ir_str(d_paused, "context"), "")
	testing.expect(t, strings.contains(ir_str(d_paused, "instructions_context"), "Always run tests before merge."), "managed instructions must still be delivered when learning_paused")
	state.settings.learning_paused = false

	// 4. Symlinked instructions/AGENTS.md is refused (and whitespace-only files skipped).
	_ = os.remove(agents_path)
	_ = os.remove(pi_path)
	_ = os.remove(claude_path)
	outside := fmt.tprintf("%s/outside.md", env.root)
	_ = os.write_entire_file(outside, transmute([]u8)string("- Escaped symlink rule.\n"))
	_ = posix.symlink(strings.clone_to_cstring(outside, context.temp_allocator), strings.clone_to_cstring(agents_path, context.temp_allocator))
	_ = os.write_entire_file(pi_path, transmute([]u8)string("   \n\t\n"))
	raw_sym, fmt_sym, trunc_sym := rule_load_managed_instructions("pi")
	testing.expect_value(t, raw_sym, "")
	testing.expect_value(t, fmt_sym, "")
	testing.expect_value(t, trunc_sym, false)
	testing.expect(t, !memory_loaded_has_context(ctl), "symlinked AGENTS.md and whitespace pi.md must not report context available")
	_ = os.remove(agents_path)

	// 5. Bounding to MEMORY_INSTRUCTIONS_CONTEXT_MAX (16384 bytes) cleanly at a newline/UTF-8 boundary,
	//    fair budget sharing so oversized AGENTS.md never starves pi.md, and secret redaction.
	big := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 260 {
		fmt.sbprintf(&big, "- Rule line %03d: keep managed global instructions bounded cleanly at UTF-8 newlines.\n", i)
	}
	_ = os.write_entire_file(agents_path, transmute([]u8)strings.to_string(big))
	_ = os.write_entire_file(pi_path, transmute([]u8)string("- Keep pi harness rule visible even when AGENTS.md is huge.\n- Secret leak ghp_abcdefghijklmnopqrstuvwxyz1234567890 must redact.\n"))
	raw_big, fmt_big, trunc_big := rule_load_managed_instructions("pi")
	testing.expect(t, len(raw_big) > 0 && len(raw_big) <= MEMORY_INSTRUCTIONS_CONTEXT_MAX, "raw bounded to MEMORY_INSTRUCTIONS_CONTEXT_MAX")
	testing.expect(t, len(fmt_big) > 0 && len(fmt_big) <= MEMORY_INSTRUCTIONS_CONTEXT_MAX, "formatted bounded to MEMORY_INSTRUCTIONS_CONTEXT_MAX")
	testing.expect_value(t, trunc_big, true)
	testing.expect(t, strings.has_suffix(fmt_big, "\n"), "bounded output ends cleanly at newline")
	testing.expect(t, strings.contains(fmt_big, "Keep pi harness rule visible"), "pi.md must not be starved by oversized AGENTS.md")
	testing.expect(t, !strings.contains(fmt_big, "ghp_abcdefghijklmnopqrstuvwxyz1234567890"), "secrets in instructions files must be redacted")

	// 6. Security regression: non-local rule_propose ALWAYS stages Pending even under Safety_Dial.Free (global & project).
	state.settings.dial_atlas_skills = .Free
	_ = os.write_entire_file(agents_path, transmute([]u8)string("- Baseline rule.\n"))
	proj_dir := fmt.tprintf("%s/proj-free", env.root)
	os.make_directory_all(proj_dir)
	append(&state.projects, Project{id = 77, name = "proj-free", cwd = strings.clone(proj_dir)})
	proj_agents := fmt.tprintf("%s/AGENTS.md", proj_dir)
	_ = os.write_entire_file(proj_agents, transmute([]u8)string("- Project baseline.\n"))

	r_free_glob := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = {"- Auto-apply attempt on global under Free."},
		evidence        = "Free dial test",
		target_friction = "free-guard-global",
	}, ctl)
	d_free_glob := ir_parse_data(t, r_free_glob)
	testing.expect_value(t, ir_bool(d_free_glob, "applied"), false)
	testing.expect_value(t, ir_str(d_free_glob, "status"), "pending")
	after_glob, _, _ := memory_read_text_nofollow(agents_path)
	testing.expect_value(t, after_glob, "- Baseline rule.\n")

	r_free_proj := run_command(Rule_Propose{
		target_kind     = "project",
		target_file     = "AGENTS.md",
		project_id      = 77,
		add_lines       = {"- Auto-apply attempt on project under Free."},
		evidence        = "Free dial project test",
		target_friction = "free-guard-project",
	}, ctl)
	d_free_proj := ir_parse_data(t, r_free_proj)
	testing.expect_value(t, ir_bool(d_free_proj, "applied"), false)
	testing.expect_value(t, ir_str(d_free_proj, "status"), "pending")
	after_proj, _, _ := memory_read_text_nofollow(proj_agents)
	testing.expect_value(t, after_proj, "- Project baseline.\n")
}
