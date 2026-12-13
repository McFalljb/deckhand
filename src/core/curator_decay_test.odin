package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import sq "../sqlite"

// Recall decay, outcome-based quarantine, North Star metrics, Promote-to-L0,
// Loaded capacity health, and Search health telemetry (curator.odin).

@(private = "file")
cd_add_mem :: proc(t: ^testing.T, target, kind, text: string, locked := false, refs := "") -> string {
	r := run_command(Memory_Write{op = "add", target = target, kind = kind, text = text, locked = locked, refs = refs}, Caller{kind = .UI})
	testing.expectf(t, r.ok, "Memory_Write(%s/%s): %s", target, kind, r.error)
	return cs_s(cs_obj(t, r.data)["id"])
}

@(private = "file")
cd_ins_sess :: proc(t: ^testing.T, db: ^sq.DB, path: string, ts: i64, err_s, retry_s, intr: int) {
	st, pe := sq.prepare_any(db, "INSERT INTO session_stats(source_path, harness, account_id, project_root, model, title, date_ts, tool_calls, max_err_streak, max_identical_call_streak, interrupts, failed_then_succeeded, repeated_prompts, papercut_count) VALUES (?1,'pi','','/repo/a','claude-sonnet','t',?2,10,?3,?4,?5,0,0,0)")
	if !testing.expectf(t, pe == "" && st != nil, "prepare insert: %s", pe) do return
	defer sq.finalize(st)
	sq.bind_text(st, 1, path)
	sq.bind_int64(st, 2, ts)
	sq.bind_int64(st, 3, i64(err_s))
	sq.bind_int64(st, 4, i64(retry_s))
	sq.bind_int64(st, 5, i64(intr))
	testing.expect_value(t, sq.step(st), sq.DONE)
}

// 1. Report structural invariant self-checks, 60d recall decay eligibility (including per-entry
//    ledger_ts, locked/pinned/exposed/Loaded/symlink guards), North Star 7d/30d, first-run & paused
//    gates, 1-file-per-run atomic archival deferral, and 1-click paired Ledger_Undo.
@(test)
curator_decay_invariants_recall_lifecycle_and_north_star :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_env(t, "cd-decay")
	ui := Caller{kind = .UI}
	now := time.now()._nsec / 1_000_000_000
	day :: i64(86400)

	// Rule 1 self-check: prove curator_report_check rejects malformed Curator_Report_Data states.
	base_rep := Curator_Report_Data{
		generated_ts  = now,
		loaded_health = {user = {file = "USER.md", cap = MEMORY_USER_CAP}, memory = {file = "MEMORY.md", cap = MEMORY_MEMORY_CAP}},
	}
	testing.expect_value(t, curator_report_check(base_rep), "")
	bad_caught := 0
	{
		r := base_rep; r.first_run_report_only = true; r.applied_archival = true
		if curator_report_check(r) != "" do bad_caught += 1
	}
	{
		r := base_rep; r.skills = make([dynamic]Curator_Skill_Summary, context.temp_allocator)
		append(&r.skills, Curator_Skill_Summary{name = "u", created_by = "user", lifecycle_flag = "stale_candidate"})
		r.stale_candidates = 1
		if curator_report_check(r) != "" do bad_caught += 1
	}
	{
		r := base_rep; r.recall_decay_candidates = make([dynamic]Curator_Recall_Decay_Candidate, context.temp_allocator)
		append(&r.recall_decay_candidates, Curator_Recall_Decay_Candidate{id = "mem_1", kind = "fact", rel_path = "USER.md", age_days = 70})
		if curator_report_check(r) != "" do bad_caught += 1
	}
	{
		r := base_rep; r.applied_archival = true; r.recall_archived_count = 2
		r.recall_decay_candidates = make([dynamic]Curator_Recall_Decay_Candidate, context.temp_allocator)
		append(&r.recall_decay_candidates, Curator_Recall_Decay_Candidate{id = "mem_1", kind = "fact", rel_path = "recall/fact.md", age_days = 70, archived = true, change_id = 1})
		append(&r.recall_decay_candidates, Curator_Recall_Decay_Candidate{id = "mem_2", kind = "lesson", rel_path = "recall/lesson.md", age_days = 70, archived = true, change_id = 2})
		if curator_report_check(r) != "" do bad_caught += 1
	}
	{
		r := base_rep; r.applied_archival = true; r.quarantine_archived_count = 1; r.recall_archived_count = 1
		r.quarantine_candidates = make([dynamic]Curator_Quarantine_Candidate, context.temp_allocator)
		append(&r.quarantine_candidates, Curator_Quarantine_Candidate{id = "mem_1", kind = "lesson", rel_path = "recall/lesson.md", exposed_count = 20, exposed_bad = 15, holdout_count = 8, holdout_bad = 2, delta = 0.5, z_score = 2.45, archived = true, change_id = 1})
		r.recall_decay_candidates = make([dynamic]Curator_Recall_Decay_Candidate, context.temp_allocator)
		append(&r.recall_decay_candidates, Curator_Recall_Decay_Candidate{id = "mem_2", kind = "fact", rel_path = "recall/fact.md", age_days = 70, archived = true, change_id = 2})
		if curator_report_check(r) != "" do bad_caught += 1
	}
	{
		r := base_rep; r.search_health.w7.searches = 5; r.search_health.w30.searches = 3
		if curator_report_check(r) != "" do bad_caught += 1
	}
	testing.expect_value(t, bad_caught, 6)

	// Seed Recall entries across all 4 kinds + Loaded USER.md / MEMORY.md:
	//   - recall/fact.md (65d mtime): 2 unlocked unused + 1 locked + 1 pinned
	//   - recall/lesson.md (65d mtime): 1 recently exposed (protected)
	//   - recall/preference.md (80d backdated mtime, fresh ledger_ts): protected by per-entry ledger_ts
	//   - recall/project.md (today mtime): 1 aged ledger_ts (65d -> MUST decay despite today mtime!) + 1 fresh entry (protected)
	//   - USER.md & MEMORY.md (80d mtime): NEVER touched
	id_unused_1, id_unused_2, id_locked, id_pinned, id_exposed := "mem_aaaa1111", "mem_bbbb2222", "mem_cccc3333", "mem_cccc4444", "mem_dddd4444"
	fact_path := fmt.tprintf("%s/memory/recall/fact.md", env.notes)
	lesson_path := fmt.tprintf("%s/memory/recall/lesson.md", env.notes)
	pref_path := fmt.tprintf("%s/memory/recall/preference.md", env.notes)
	proj_path := fmt.tprintf("%s/memory/recall/project.md", env.notes)
	arch_path := fmt.tprintf("%s/memory/ARCHIVE.md", env.notes)
	forgot_path := fmt.tprintf("%s/memory/FORGOTTEN.md", env.notes)

	cs_write(t, fact_path, fmt.tprintf(
		"- [kind:fact v:1 src:agent] Stale recall fact one eligible for 60d decay <!-- ^%s -->\n" +
		"- [kind:fact v:1 src:agent] Stale recall fact two eligible for 60d decay <!-- ^%s -->\n" +
		"- [kind:fact v:1 src:user locked] Locked recall fact must never decay <!-- ^%s -->\n" +
		"- [kind:fact v:1 src:user pinned] Pinned recall fact must never decay <!-- ^%s -->\n",
		id_unused_1, id_unused_2, id_locked, id_pinned))
	cs_set_mtime(t, fact_path, now - 65 * day)
	cs_write(t, lesson_path, fmt.tprintf("- [kind:lesson v:1 src:agent] Frequently recalled lesson must not decay <!-- ^%s -->\n", id_exposed))
	cs_set_mtime(t, lesson_path, now - 65 * day)

	id_fresh_pref := cd_add_mem(t, "recall", "preference", "Fresh preference with backdated file mtime must stay protected")
	cs_set_mtime(t, pref_path, now - 80 * day)
	id_aged_proj := cd_add_mem(t, "recall", "project", "Aged recall project whose ledger timestamp is 65 days old")
	ledger_set_change_ts_for_test(id_aged_proj, now - 65 * day)
	id_fresh_proj := cd_add_mem(t, "recall", "project", "Brand-new recall project added today into the same file")
	_ = cd_add_mem(t, "user", "preference", "Loaded USER preference must never decay")
	_ = cd_add_mem(t, "memory", "fact", "Loaded MEMORY fact must never decay")
	cs_set_mtime(t, fmt.tprintf("%s/memory/USER.md", env.notes), now - 80 * day)
	cs_set_mtime(t, fmt.tprintf("%s/memory/MEMORY.md", env.notes), now - 80 * day)

	// Recent exposures ONLY (< 60d history) -> decay skipped.
	testing.expect(t, exposure_log_record(id_exposed, "memory", "s1", "pi", "/repo/a", "prompt", now - 2 * day))
	testing.expect(t, exposure_log_record(id_exposed, "memory", "s2", "claude", "/repo/a", "prompt", now - 1 * day))
	testing.expect(t, exposure_log_record(id_exposed, "memory", "s3", "codex", "/repo/a", "post_tool_error", now - 3600))
	testing.expect(t, exposure_log_record("deploy-check", "skill", "s1", "pi", "/repo/a", "prompt", now - 3 * day))
	testing.expect(t, exposure_log_record("deploy-check", "skill", "s2", "claude", "/repo/a", "pre_tool_use", now - 1800))

	skipped_early, first_blocked, paused_blocked, batched, deferred, undone := 0, 0, 0, 0, 0, 0
	early_cands, early_skip := curator_scan_recall_decay_candidates(now, context.temp_allocator)
	testing.expect(t, len(early_cands) == 0 && early_skip == "exposure log < 60d old", early_skip)
	rep_early, err_early := curator_build_report(apply_archival = false, now_ts = now, allocator = context.temp_allocator, record_run = false)
	testing.expect(t, err_early == "" && strings.contains(rep_early.report_md, "Skipped (exposure log < 60d old)") &&
		strings.contains(rep_early.report_md, "Recall exposure tracking covers memory_recall hits"), rep_early.report_md)
	skipped_early += 1

	// Unlock 60d exposure history + seed 7d & 30d session_stats for North Star metrics.
	testing.expect(t, exposure_log_record("mem_hist0001", "memory", "s0", "pi", "/repo/a", "prompt", now - 65 * day))
	db, oerr := memory_open_db(memory_db_path())
	if !testing.expectf(t, oerr == "", "open db: %s", oerr) do return
	cd_ins_sess(t, db, "/tmp/s1.jsonl", now - 1 * day, 4, 1, 2)
	cd_ins_sess(t, db, "/tmp/s2.jsonl", now - 2 * day, 1, 3, 2)
	cd_ins_sess(t, db, "/tmp/s3.jsonl", now - 3 * day, 0, 0, 1)
	cd_ins_sess(t, db, "/tmp/s4.jsonl", now - 4 * day, 2, 2, 1)
	cd_ins_sess(t, db, "/tmp/s5.jsonl", now - 20 * day, 3, 0, 4)
	cd_ins_sess(t, db, "/tmp/s6.jsonl", now - 45 * day, 5, 5, 9) // excluded from 7d & 30d
	sq.close(db)

	// Scan finds exact 3 candidates: 2 in recall/fact.md + 1 aged-ledger entry in recall/project.md.
	cands, skip_r := curator_scan_recall_decay_candidates(now, context.temp_allocator)
	testing.expect(t, skip_r == "" && len(cands) == 3, "exact 3 decay candidates")
	if len(cands) == 3 {
		testing.expect(t, cands[0].rel_path == "recall/fact.md" && cands[0].id == id_unused_1 &&
			cands[1].rel_path == "recall/fact.md" && cands[1].id == id_unused_2 &&
			cands[2].rel_path == "recall/project.md" && cands[2].id == id_aged_proj, "sorted candidates")
	}

	// Atlas_Overview exposes exact 7d North Star + 3 decay candidates.
	r_ov := run_command(Atlas_Overview{}, ui)
	if !testing.expectf(t, r_ov.ok, "atlas_overview: %s", r_ov.error) do return
	ns_ov := cs_sub(cs_obj(t, r_ov.data, max_depth = 8), "north_star")
	testing.expect(t, curj_int(ns_ov, "sessions_7d") == 4 &&
		cs_f64(ns_ov, "err_streak_pct_7d") > 24.9 && cs_f64(ns_ov, "err_streak_pct_7d") < 25.1 &&
		cs_f64(ns_ov, "retry_streak_pct_7d") > 24.9 && cs_f64(ns_ov, "retry_streak_pct_7d") < 25.1 &&
		cs_f64(ns_ov, "interrupts_per_session_7d") > 1.49 && cs_f64(ns_ov, "interrupts_per_session_7d") < 1.51 &&
		curj_int(ns_ov, "recall_hits_7d") == 5 && curj_int(ns_ov, "recall_decay_candidates") == 3, "Atlas_Overview north_star")

	// Gate 1: First curator run is strictly report-only even with apply_archival=true.
	r1 := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r1.ok, "first curator_report: %s", r1.error) do return
	o1 := cs_obj(t, r1.data)
	rd1 := cs_sub(o1, "recall_decay")
	md1 := cs_s(o1["report_md"])
	testing.expect(t, curj_bool(o1, "first_run_report_only") && !curj_bool(o1, "applied_archival") &&
		curj_int(rd1, "candidates") == 3 && curj_int(rd1, "archived") == 0, "first run report-only")
	testing.expect(t, strings.contains(md1, "7d: 4 sessions, 25.0% error streak (>=3), 25.0% identical retry streak (>=3), 1.50 interrupts/session") &&
		strings.contains(md1, "30d: 5 sessions, 40.0% error streak (>=3), 20.0% identical retry streak (>=3), 2.00 interrupts/session") &&
		strings.contains(md1, "Helped 5 times this week") && strings.contains(md1, id_exposed) && strings.contains(md1, "deploy-check") &&
		strings.contains(md1, id_unused_1) && strings.contains(md1, id_unused_2) && strings.contains(md1, id_aged_proj) &&
		!strings.contains(md1, id_locked) && !strings.contains(md1, id_pinned) && !strings.contains(md1, id_fresh_pref) && !strings.contains(md1, id_fresh_proj), md1)
	first_blocked += 1

	// Gate 2: Paused learning skips archival and surfaces paused note.
	state.settings.learning_paused = true
	r_p := run_command(Curator_Report{apply_archival = true}, ui)
	state.settings.learning_paused = false
	if !testing.expectf(t, r_p.ok, "paused curator_report: %s", r_p.error) do return
	op := cs_obj(t, r_p.data)
	rdp := cs_sub(op, "recall_decay")
	testing.expect(t, curj_int(rdp, "archived") == 0 && curj_bool(rdp, "archival_paused") &&
		strings.contains(cs_s(op["report_md"]), "Recall decay archival skipped: Atlas learning is off or paused."), "paused gate")
	paused_blocked += 1

	// Gate 3: Active run archives ONLY recall/fact.md (2 entries in ONE atomic batch), defers recall/project.md,
	//         does not consume agent write cap, and never touches FORGOTTEN.md.
	agent_writes_before := ledger_count_recent_changes(.Memory, 86400, exclude_user = true)
	r2 := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r2.ok, "active curator_report: %s", r2.error) do return
	o2 := cs_obj(t, r2.data)
	rd2 := cs_sub(o2, "recall_decay")
	items2 := curj_arr(rd2, "items")
	testing.expect(t, curj_bool(o2, "applied_archival") && curj_int(rd2, "candidates") == 3 &&
		curj_int(rd2, "archived") == 2 && curj_int(rd2, "deferred_files") == 1 && len(items2) == 3 &&
		strings.contains(cs_s(o2["report_md"]), "Deferred 1 additional recall file(s) to the next curator run"), "1-file-per-run batch & deferral")
	cid_1 := u64(curj_int(cs_elem(items2, 0), "change_id"))
	cid_2 := u64(curj_int(cs_elem(items2, 1), "change_id"))
	proj_item := cs_elem(items2, 2)
	testing.expect(t, cid_1 > 0 && cid_1 == cid_2 && !curj_bool(proj_item, "archived") && curj_int(proj_item, "change_id") == 0, "shared change_id & deferred item")
	testing.expect_value(t, ledger_count_recent_changes(.Memory, 86400, exclude_user = true), agent_writes_before)
	batched += 1; deferred += 1

	fact_after := cs_read(fact_path)
	arch_after := cs_read(arch_path)
	proj_after := cs_read(proj_path)
	testing.expect(t, !strings.contains(fact_after, id_unused_1) && !strings.contains(fact_after, id_unused_2) &&
		strings.contains(fact_after, id_locked) && strings.contains(fact_after, id_pinned), fact_after)
	testing.expect(t, strings.contains(arch_after, id_unused_1) && strings.contains(arch_after, id_unused_2) && !strings.contains(arch_after, id_aged_proj), arch_after)
	testing.expect(t, !os.exists(forgot_path), "FORGOTTEN.md untouched")
	testing.expect(t, strings.contains(proj_after, id_aged_proj) && strings.contains(proj_after, id_fresh_proj) &&
		strings.contains(cs_read(lesson_path), id_exposed) && strings.contains(cs_read(pref_path), id_fresh_pref) &&
		strings.contains(cs_read(fmt.tprintf("%s/memory/USER.md", env.notes)), "Loaded USER preference") &&
		strings.contains(cs_read(fmt.tprintf("%s/memory/MEMORY.md", env.notes)), "Loaded MEMORY fact"), "protected & deferred files intact")

	// Single 1-click paired Ledger_Undo restores BOTH decayed entries in recall/fact.md AND reverts ARCHIVE.md.
	r_undo := run_command(Ledger_Undo{change_id = cid_1}, ui)
	testing.expectf(t, r_undo.ok, "ledger_undo: %s", r_undo.error)
	fact_rest := cs_read(fact_path)
	arch_rest := cs_read(arch_path)
	testing.expect(t, strings.contains(fact_rest, id_unused_1) && strings.contains(fact_rest, id_unused_2) &&
		strings.contains(fact_rest, id_locked) && !strings.contains(arch_rest, id_unused_1) && !strings.contains(arch_rest, id_unused_2), "paired undo restored")
	undone += 1

	// Symlinked recall file is never followed by recall decay scan.
	out_sym := fmt.tprintf("%s/outside-decay.md", env.root)
	cs_write(t, out_sym, "- [kind:lesson v:1 src:agent] Outside symlinked lesson <!-- ^mem_59595959 -->\n")
	cs_set_mtime(t, out_sym, now - 90 * day)
	_ = os.remove(lesson_path)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(out_sym, context.temp_allocator), strings.clone_to_cstring(lesson_path, context.temp_allocator)) == .OK, "symlink")
	cands_sym, _ := curator_scan_recall_decay_candidates(now, context.temp_allocator)
	for c in cands_sym do testing.expect(t, c.id != "mem_59595959", "symlinked recall file followed")

	// Hand-edited markdown with duplicate mem_* IDs must pass curator_report_check cleanly
	// (decay, promote_to_l0, loaded_health, and apply_archival=true).
	{
		dup_env := cs_env_locked(t, "cd-dupid")
		defer cs_sub_end(&dup_env)
		dfact := fmt.tprintf("%s/memory/recall/fact.md", dup_env.notes)
		cs_write(t, dfact,
			"- [kind:fact v:1 src:agent] Duplicate stale recall bullet one <!-- ^mem_d1000001 -->\n" +
			"- [kind:fact v:1 src:agent] Duplicate stale recall bullet two <!-- ^mem_d1000001 -->\n")
		cs_set_mtime(t, dfact, now - 65 * day)
		dlesson := fmt.tprintf("%s/memory/recall/lesson.md", dup_env.notes)
		cs_write(t, dlesson,
			"- [kind:lesson v:1 src:agent] Duplicate hot lesson one <!-- ^mem_d1000002 -->\n" +
			"- [kind:lesson v:1 src:agent] Duplicate hot lesson two <!-- ^mem_d1000002 -->\n")
		pad420 := strings.repeat("p", 420, context.temp_allocator)
		cs_write(t, fmt.tprintf("%s/memory/USER.md", dup_env.notes), fmt.tprintf(
			"- [kind:preference v:1 src:user] Duplicate user pref one %s <!-- ^mem_d1000003 -->\n" +
			"- [kind:preference v:1 src:user] Duplicate user pref two %s <!-- ^mem_d1000003 -->\n" +
			"- [kind:preference v:1 src:user] Extra user pref three %s <!-- ^mem_d1000004 -->\n",
			pad420, pad420, pad420))
		testing.expect(t, exposure_log_record("mem_hist0001", "memory", "s0", "pi", "/repo/a", "prompt", now - 65 * day))
		for d in 1 ..= 3 do testing.expect(t, exposure_log_record("mem_d1000002", "memory", fmt.tprintf("sd-%d", d), "pi", "/repo/a", "memory_open", now - i64(d) * day))

		r_dup1 := run_command(Curator_Report{apply_archival = false}, ui)
		testing.expectf(t, r_dup1.ok, "duplicate-id report-only failed: %s", r_dup1.error)
		if r_dup1.ok {
			od1 := cs_obj(t, r_dup1.data)
			testing.expect(t, curj_int(cs_sub(od1, "recall_decay"), "candidates") == 2 &&
				len(curj_arr(od1, "promote_to_l0")) == 2 &&
				curj_bool(cs_sub(cs_sub(od1, "loaded_health"), "user"), "at_warn"), "all duplicate-ID report sections populated")
		}
		r_dup2 := run_command(Curator_Report{apply_archival = true}, ui)
		testing.expectf(t, r_dup2.ok, "duplicate-id apply_archival failed: %s", r_dup2.error)
		if r_dup2.ok {
			testing.expect_value(t, curj_int(cs_sub(cs_obj(t, r_dup2.data), "recall_decay"), "archived"), 2)
		}
	}

	testing.expect(t, skipped_early == 1 && first_blocked == 1 && paused_blocked == 1 && batched == 1 && deferred == 1 && undone == 1, "all lifecycle branches hit")
}

// 2. Outcome-based quarantine statistical guardrails (min exposed/holdout, delta & z-score),
//    locked/pinned/Loaded protection, shared 1-file-per-run ARCHIVE.md budget with recall decay,
//    paired Ledger_Undo, and prior-undo re-quarantine protection.
@(test)
curator_decay_quarantine_guardrails_shared_budget_and_undo :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_env(t, "cd-quarantine")
	ui := Caller{kind = .UI}
	now := time.now()._nsec / 1_000_000_000
	day :: i64(86400)

	Arm_Case :: struct {
		id, label:                         string,
		exp_bad, exp_good, hold_bad, hold_good: int,
		expect_quarantine:                 bool,
	}
	cases := [?]Arm_Case{
		{"mem_aa000001", "small_exp", 19, 0, 0, 8, false},    // 19 exposed (<20)
		{"mem_aa000002", "small_hold", 16, 4, 1, 6, false},   // 7 holdout (<8)
		{"mem_aa000003", "low_z", 12, 8, 3, 5, false},        // 60% vs 37.5% (+22.5%) but z=1.08 < 1.96
		{"mem_aa000004", "harmful", 15, 5, 2, 6, true},       // 75% vs 25% (+50%), z=2.45 >= 1.96
		{"mem_aa000005", "locked", 15, 5, 2, 6, false},
		{"mem_aa000006", "pinned", 15, 5, 2, 6, false},
		{"mem_aa000007", "loaded", 15, 5, 2, 6, false},
	}
	id_harmful, id_decay := "mem_aa000004", "mem_aa000008"
	lesson_path := fmt.tprintf("%s/memory/recall/lesson.md", env.notes)
	fact_path := fmt.tprintf("%s/memory/recall/fact.md", env.notes)
	user_path := fmt.tprintf("%s/memory/USER.md", env.notes)
	arch_path := fmt.tprintf("%s/memory/ARCHIVE.md", env.notes)
	forgot_path := fmt.tprintf("%s/memory/FORGOTTEN.md", env.notes)

	cs_write(t, lesson_path,
		"- [kind:lesson v:1 src:agent] Insufficient exposed sample entry <!-- ^mem_aa000001 -->\n" +
		"- [kind:lesson v:1 src:agent] Insufficient holdout sample entry <!-- ^mem_aa000002 -->\n" +
		"- [kind:lesson v:1 src:agent] Non-significant z-score recall entry <!-- ^mem_aa000003 -->\n" +
		"- [kind:lesson v:1 src:agent] Harmful recall entry causing high error streaks <!-- ^mem_aa000004 -->\n" +
		"- [kind:lesson v:1 src:user locked] Locked recall entry must never quarantine <!-- ^mem_aa000005 -->\n" +
		"- [kind:lesson v:1 src:user pinned] Pinned recall entry must never quarantine <!-- ^mem_aa000006 -->\n")
	cs_write(t, fact_path, "- [kind:fact v:1 src:agent] Old decayed fact in separate file for shared budget test <!-- ^mem_aa000008 -->\n")
	cs_set_mtime(t, fact_path, now - 65 * day)
	cs_write(t, user_path, "- [kind:preference v:1 src:user] Loaded USER preference must never quarantine <!-- ^mem_aa000007 -->\n")
	testing.expect(t, exposure_log_record("mem_histq001", "memory", "", "pi", "/repo/a", "prompt", now - 65 * day, session_key = "hist-sess-0"))

	// Seed 24 bad sessions (12 Pi `<ts>_<uuid>` via err_streak>=3, 12 Claude `<uuid>` via interrupts>=2) + 24 good sessions.
	db, oerr := memory_open_db(memory_db_path())
	if !testing.expectf(t, oerr == "", "open db: %s", oerr) do return
	bad_keys, good_keys: [24]string
	for i in 0 ..< 24 {
		bad_keys[i] = fmt.tprintf("q-bad-uuid-%02d", i)
		good_keys[i] = fmt.tprintf("q-good-uuid-%02d", i)
		if i < 12 {
			cd_ins_sess(t, db, fmt.tprintf("/tmp/pi/2026-04-01T00-00-00Z_%s.jsonl", bad_keys[i]), now - i64(i + 1) * day, 4, 0, 0)
		} else {
			cd_ins_sess(t, db, fmt.tprintf("/tmp/claude/%s.jsonl", bad_keys[i]), now - i64(i + 1) * day, 0, 0, 2)
		}
		cd_ins_sess(t, db, fmt.tprintf("/tmp/claude/%s.jsonl", good_keys[i]), now - i64(i + 1) * day, 1, 0, 0)
	}
	sq.close(db)

	for row in cases {
		for i in 0 ..< row.exp_bad do testing.expect(t, exposure_log_record(row.id, "memory", "", "pi", "/repo/a", "prompt", now - 3600, session_key = bad_keys[i], holdout = false))
		for i in 0 ..< row.exp_good do testing.expect(t, exposure_log_record(row.id, "memory", "", "pi", "/repo/a", "prompt", now - 3600, session_key = good_keys[i], holdout = false))
		for i in 0 ..< row.hold_bad do testing.expect(t, exposure_log_record(row.id, "memory", "", "pi", "/repo/a", "prompt", now - 3600, session_key = bad_keys[23 - i], holdout = true))
		for i in 0 ..< row.hold_good do testing.expect(t, exposure_log_record(row.id, "memory", "", "pi", "/repo/a", "prompt", now - 3600, session_key = good_keys[23 - i], holdout = true))
	}

	qcands, q_trunc := curator_scan_quarantine_candidates(now, context.temp_allocator)
	testing.expect(t, !q_trunc && len(qcands) == 1 && qcands[0].id == id_harmful && qcands[0].rel_path == "recall/lesson.md" &&
		qcands[0].exposed_count == 20 && qcands[0].exposed_bad == 15 && qcands[0].holdout_count == 8 && qcands[0].holdout_bad == 2 &&
		qcands[0].z_score >= CURATOR_QUARANTINE_Z_MIN, "only harmful qualifies")

	// First run: report-only; quarantine section mentions ONLY id_harmful.
	r1 := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r1.ok, "first report: %s", r1.error) do return
	o1 := cs_obj(t, r1.data)
	q1 := cs_sub(o1, "quarantine")
	md1 := cs_s(o1["report_md"])
	q_pos := strings.index(md1, "## Holdout Outcome Attribution & Quarantine")
	q_sec := q_pos >= 0 ? md1[q_pos:] : ""
	testing.expect(t, curj_int(q1, "candidates") == 1 && curj_int(q1, "archived") == 0 && strings.contains(q_sec, id_harmful), q_sec)
	rejected_non_qual := 0
	for row in cases {
		if !row.expect_quarantine {
			testing.expectf(t, !strings.contains(q_sec, row.id), "%s should not appear in quarantine section", row.label)
			rejected_non_qual += 1
		}
	}
	testing.expect_value(t, rejected_non_qual, 6)

	// Second run: archives id_harmful, defers recall/fact.md decay (shared 1-file-per-run budget!), stamps exact reason.
	r2 := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r2.ok, "second report: %s", r2.error) do return
	o2 := cs_obj(t, r2.data)
	q2 := cs_sub(o2, "quarantine")
	rd2 := cs_sub(o2, "recall_decay")
	q_items := curj_arr(q2, "items")
	if !testing.expect(t, curj_int(q2, "candidates") == 1 && curj_int(q2, "archived") == 1 && len(q_items) == 1 &&
		curj_int(rd2, "archived") == 0 && curj_int(rd2, "deferred_files") == 1, "quarantine + deferred decay") {
		return
	}
	q_item := cs_elem(q_items, 0)
	cid_q := u64(curj_int(q_item, "change_id"))
	testing.expect(t, cs_s(q_item["id"]) == id_harmful && curj_bool(q_item, "archived") && cid_q > 0, "quarantine item")

	lesson_after := cs_read(lesson_path)
	testing.expect(t, !strings.contains(lesson_after, id_harmful), "harmful removed")
	for row in cases {
		if !row.expect_quarantine && row.label != "loaded" do testing.expectf(t, strings.contains(lesson_after, row.id), "%s untouched", row.label)
	}
	testing.expect(t, strings.contains(cs_read(user_path), "mem_aa000007") && strings.contains(cs_read(fact_path), id_decay) &&
		strings.contains(cs_read(arch_path), id_harmful) &&
		strings.contains(cs_read(arch_path), "curator quarantine: negative holdout delta (exposed 75% vs holdout 25%)") &&
		!os.exists(forgot_path), "on-disk quarantine state")

	// 1-click Ledger_Undo restores recall/lesson.md + ARCHIVE.md and protects id_harmful from re-quarantine.
	r_undo := run_command(Ledger_Undo{change_id = cid_q}, ui)
	testing.expectf(t, r_undo.ok, "undo quarantine: %s", r_undo.error)
	testing.expect(t, strings.contains(cs_read(lesson_path), id_harmful) && !strings.contains(cs_read(arch_path), id_harmful), "undo restored")
	testing.expect(t, ledger_entry_was_quarantine_undone(id_harmful, 60, now), "undo detected")

	// Third run: id_harmful stays protected (0 quarantine candidates) AND deferred recall/fact.md decay now runs!
	r3 := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r3.ok, "third report: %s", r3.error) do return
	o3 := cs_obj(t, r3.data)
	q3, rd3 := cs_sub(o3, "quarantine"), cs_sub(o3, "recall_decay")
	testing.expect(t, curj_int(q3, "candidates") == 0 && curj_int(q3, "archived") == 0 &&
		strings.contains(cs_read(lesson_path), id_harmful) && curj_int(rd3, "archived") == 1, "prior undo honored & deferred decay drained")
}

// 3. Memory_Open exposure recording + secret redaction, Promote-to-L0 threshold matrix
//    (never auto-promoted), Loaded capacity health (no "unused" claim, no curator-latest.md),
//    and 7d/30d Search health telemetry.
@(test)
curator_decay_promote_loaded_health_and_search_telemetry :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_env(t, "cd-promo")
	ui := Caller{kind = .UI}
	now := time.now()._nsec / 1_000_000_000
	day :: i64(86400)

	// 1. Seed Recall entries + USER.md >= 75% (1 locked oldest + 2 unlocked entries with refs).
	id_hot := cd_add_mem(t, "recall", "fact", "Hot recall entry frequently opened across multiple days SecretPromptSentinel99", refs = "sess_1111111111111111#1")
	id_hot_pref := cd_add_mem(t, "recall", "preference", "Hot recall preference across multiple days")
	id_oneday := cd_add_mem(t, "recall", "fact", "Single-day burst recall entry must not qualify for L0 promotion")
	id_twohits := cd_add_mem(t, "recall", "lesson", "Only two hits across two days must not qualify yet")
	id_holdout := cd_add_mem(t, "recall", "preference", "Holdout-only recall entry must not qualify for promotion")

	pad380 := strings.repeat("x", 380, context.temp_allocator)
	id_u_lock := cd_add_mem(t, "user", "preference", fmt.tprintf("Locked user preference %s", pad380), locked = true, refs = "sess_a1b2c3d4e5f60708#1@abcdef")
	ledger_set_change_ts_for_test(id_u_lock, now - 40 * day)
	id_u_old := cd_add_mem(t, "user", "preference", fmt.tprintf("Oldest unlocked user preference %s", pad380), refs = "sess_a1b2c3d4e5f60708#2@123456")
	ledger_set_change_ts_for_test(id_u_old, now - 25 * day)
	id_u_new := cd_add_mem(t, "user", "preference", fmt.tprintf("Newer unlocked user preference %s", pad380))
	ledger_set_change_ts_for_test(id_u_new, now - 2 * day)

	// 2. Rebuild index & verify Memory_Open logs trigger="memory_open" ONLY for authorized Recall opens (never leaks text).
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)
	search_id :: proc(t: ^testing.T, q: string) -> string {
		r := run_command(Memory_Search{query = q, kind = "memory"}, Caller{kind = .UI})
		testing.expectf(t, r.ok, "search %q: %s", q, r.error)
		hits := curj_arr(cs_obj(t, r.data), "hits")
		if !testing.expectf(t, len(hits) > 0, "no hit for %q", q) do return ""
		return cs_s(cs_elem(hits, 0)["id"])
	}
	recall_chunk := search_id(t, "SecretPromptSentinel99")
	user_chunk := search_id(t, "Oldest unlocked user preference")
	testing.expect(t, !run_command(Memory_Open{id = "nonexistent_chunk_999"}, ui).ok, "non-existent open fails")
	testing.expect(t, run_command(Memory_Open{id = user_chunk}, ui).ok, "USER.md open succeeds")
	testing.expect(t, run_command(Memory_Open{id = recall_chunk}, ui).ok, "recall open succeeds")

	exp_log := cs_read(exposure_log_path(context.temp_allocator))
	testing.expect(t, strings.contains(exp_log, fmt.tprintf(`"id":%q`, id_hot)) &&
		strings.contains(exp_log, `"trigger":"memory_open"`) &&
		!strings.contains(exp_log, id_u_old) && !strings.contains(exp_log, "SecretPromptSentinel99"), "exposure log privacy & scoping")

	// Seed exposure patterns for Promote-to-L0 matrix.
	testing.expect(t, exposure_log_record(id_hot, "memory", "", "pi", "", "memory_open", now - 3 * day))
	testing.expect(t, exposure_log_record(id_hot, "memory", "", "pi", "", "memory_open", now - 5 * day))
	for d in 1 ..= 3 do testing.expect(t, exposure_log_record(id_hot_pref, "memory", "", "pi", "", "prompt", now - i64(d) * day))
	day1_base := (now / day) * day + 3600
	for k in 0 ..< 4 do testing.expect(t, exposure_log_record(id_oneday, "memory", "", "pi", "", "memory_open", day1_base + i64(k * 60)))
	testing.expect(t, exposure_log_record(id_twohits, "memory", "", "pi", "", "memory_open", now - 2 * day))
	testing.expect(t, exposure_log_record(id_twohits, "memory", "", "pi", "", "memory_open", now - 4 * day))
	for d in 1 ..= 3 do testing.expect(t, exposure_log_record(id_holdout, "memory", "", "pi", "", "prompt", now - i64(d) * day, holdout = true))

	// 3. Seed memory-metrics.jsonl for 7d & 30d search health telemetry.
	cs_write(t, memory_metrics_path(context.temp_allocator), fmt.tprintf(
		`{{"ts":%d,"op":"search","hits":3,"zero_hit":false,"latency_ms":12}}` + "\n" +
		`{{"ts":%d,"op":"search","hits":0,"zero_hit":true,"latency_ms":45}}` + "\n" +
		`{{"ts":%d,"op":"search","hits":2,"zero_hit":false,"latency_ms":20}}` + "\n" +
		`{{"ts":%d,"op":"search","hits":1,"zero_hit":false,"latency_ms":100}}` + "\n" +
		`{{"ts":%d,"op":"open","found":true,"latency_ms":4}}` + "\n" +
		`{{"ts":%d,"op":"open","found":true,"latency_ms":5}}` + "\n" +
		`{{"ts":%d,"op":"open","found":false,"latency_ms":3}}` + "\n" +
		`{{"ts":%d,"op":"search","hits":0,"zero_hit":true,"latency_ms":250}}` + "\n" +
		`{{"ts":%d,"op":"open","found":true,"latency_ms":6}}` + "\n" +
		`{{"ts":%d,"op":"search","hits":0,"zero_hit":true,"latency_ms":999}}` + "\n",
		now - 1 * day, now - 2 * day, now - 3 * day, now - 4 * day,
		now - 1 * day, now - 2 * day, now - 2 * day,
		now - 15 * day, now - 15 * day, now - 45 * day))

	// Advance past first-run guard and run with apply_archival=true: promote_to_l0 must NEVER auto-promote.
	testing.expect(t, run_command(Curator_Report{apply_archival = false}, ui).ok)
	r_rep := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r_rep.ok, "curator_report: %s", r_rep.error) do return
	o_rep := cs_obj(t, r_rep.data)

	promos := curj_arr(o_rep, "promote_to_l0")
	testing.expect_value(t, len(promos), 2)
	seen_hot, seen_pref := false, false
	for _, idx in promos {
		po := cs_elem(promos, idx)
		switch cs_s(po["id"]) {
		case id_hot:
			testing.expect(t, cs_s(po["suggested_to"]) == "memory" && curj_int(po, "hits") >= 3 && curj_int(po, "open_hits") >= 3 && curj_int(po, "distinct_days") >= 2, "hot fact promo")
			seen_hot = true
		case id_hot_pref:
			testing.expect(t, cs_s(po["suggested_to"]) == "user" && curj_int(po, "hits") >= 3 && curj_int(po, "distinct_days") >= 2, "hot pref promo")
			seen_pref = true
		}
	}
	testing.expect(t, seen_hot && seen_pref, "both fact->memory and preference->user qualified")
	testing.expect(t, strings.contains(cs_read(fmt.tprintf("%s/memory/recall/fact.md", env.notes)), id_hot) &&
		!strings.contains(cs_read(fmt.tprintf("%s/memory/MEMORY.md", env.notes)), id_hot), "never auto-promoted")

	// Loaded capacity health.
	lu := cs_sub(cs_sub(o_rep, "loaded_health"), "user")
	oldest := curj_arr(lu, "oldest_unlocked")
	testing.expect(t, curj_bool(lu, "at_warn") && curj_int(lu, "cap") == MEMORY_USER_CAP &&
		curj_int(lu, "entry_count") == 3 && curj_int(lu, "unlocked_count") == 2 && len(oldest) == 2 &&
		cs_s(cs_elem(oldest, 0)["id"]) == id_u_old && cs_s(cs_elem(oldest, 1)["id"]) == id_u_new, "loaded health oldest_unlocked")

	// Search health 7d & 30d.
	sh := cs_sub(o_rep, "search_health")
	w7, w30 := cs_sub(sh, "w7"), cs_sub(sh, "w30")
	testing.expect(t, curj_int(w7, "searches") == 4 && curj_int(w7, "zero_hits") == 1 && curj_int(w7, "opens") == 2 && curj_int(w7, "p95_latency_ms") == 100 &&
		curj_int(w30, "searches") == 5 && curj_int(w30, "zero_hits") == 2 && curj_int(w30, "opens") == 3 && curj_int(w30, "p95_latency_ms") == 250, "search health windows")

	// Markdown sections & non-claims + no curator-latest.md.
	md := cs_s(o_rep["report_md"])
	sh_pos := strings.index(md, "## Search Health Telemetry")
	lh_pos := strings.index(md, "## Loaded Memory Capacity Health")
	testing.expect(t, sh_pos >= 0 && lh_pos > sh_pos && strings.contains(md, "## Promote to Loaded (L0) Candidates") &&
		strings.contains(md, id_hot) && strings.contains(md, id_u_old) && !strings.contains(md, id_u_lock) && strings.contains(md, "p95=100ms"), md)
	if lh_pos >= 0 {
		lh_rest := md[lh_pos:]
		next_sec := strings.index(lh_rest[1:], "\n## ")
		lh_sec := strings.to_lower(next_sec >= 0 ? lh_rest[:next_sec + 1] : lh_rest, context.temp_allocator)
		testing.expect(t, !strings.contains(lh_sec, "unused"), "Loaded health must not claim unused")
	}
	testing.expect(t, !os.exists(fmt.tprintf("%s/memory/curator-latest.md", env.notes)), "curator-latest.md never written")
}

// 4. Per-entry recall chunk isolation, (entry, session) per UTC day deduplication, holdout isolation
//    + non-refresh of decay last_seen, legacy no-ledger Loaded ordering, and rotated log truncation.
@(test)
curator_decay_open_isolation_legacy_order_and_log_truncation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_env(t, "cd-iso")
	ui := Caller{kind = .UI}
	now := time.now()._nsec / 1_000_000_000
	day :: i64(86400)

	// 1. Per-entry recall chunking + promotion isolation + per-session-per-day dedup.
	id_a := cd_add_mem(t, "recall", "lesson", "Entry Alpha UniqueNeedleA111 for single-entry recall chunking")
	id_b := cd_add_mem(t, "recall", "lesson", "Entry Beta SiblingNeedleB222 co-located in recall/lesson.md")
	id_c := cd_add_mem(t, "recall", "lesson", "Entry Gamma SiblingNeedleC333 co-located in recall/lesson.md")
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	r_sa := run_command(Memory_Search{query = "UniqueNeedleA111", kind = "memory"}, ui)
	hits_a := curj_arr(cs_obj(t, r_sa.data), "hits")
	if !testing.expect(t, r_sa.ok && len(hits_a) > 0, "search A") do return
	chunk_a := cs_s(cs_elem(hits_a, 0)["id"])

	r_oa1 := run_command(Memory_Open{id = chunk_a}, ui)
	testing.expect(t, r_oa1.ok && strings.contains(r_oa1.data, id_a) && !strings.contains(r_oa1.data, id_b) && !strings.contains(r_oa1.data, id_c), "single-entry chunk body")
	r_oa_ctx := run_command(Memory_Open{id = chunk_a, after = 1}, ui)
	testing.expect(t, r_oa_ctx.ok && strings.contains(r_oa_ctx.data, id_b), "after=1 reaches sibling B")

	// Repeated anonymous UI open today dedups; 2 earlier-day opens -> 3 hits across 3 days for A ONLY.
	testing.expect(t, run_command(Memory_Open{id = chunk_a}, ui).ok)
	testing.expect(t, exposure_log_record(id_a, "memory", "", "pi", "", "memory_open", now - day, session_key = "sess-day-yest"))
	testing.expect(t, exposure_log_record(id_a, "memory", "", "pi", "", "memory_open", now - 2 * day, session_key = "sess-day-prev"))
	promos := curator_scan_promote_to_l0_candidates(now, context.temp_allocator)
	testing.expect(t, len(promos) == 1 && promos[0].id == id_a, "only A promoted")

	// 5 opens same session day 1 + 1 day 2 = 2 hits (<3).
	day1 := (now / day) * day + 3600
	for k in 0 ..< 5 do testing.expect(t, exposure_log_record(id_b, "memory", "", "pi", "", "memory_open", day1 + i64(k * 10), session_key = "same-sess-spam"))
	testing.expect(t, exposure_log_record(id_b, "memory", "", "pi", "", "memory_open", day1 - day + 100, session_key = "same-sess-spam"))
	pstats := exposure_log_promotion_stats(60, now, context.temp_allocator)
	testing.expect(t, pstats[id_b].hits == 2 && pstats[id_b].open_hits == 2, "per-(entry,session,day) dedup")

	// 2. Holdout isolation & no decay last_seen refresh from memory_open.
	sess_s := "holdout-session-S"
	sh_s := exposure_session_hash(sess_s, context.temp_allocator)
	old_hold_ts := now - 10 * day
	testing.expect(t, exposure_log_record(id_c, "memory", "", "pi", "", "prompt", old_hold_ts, session_key = sess_s, holdout = true))
	testing.expect(t, exposure_log_record(id_c, "memory", "", "pi", "", "memory_open", now - 60, session_key = sess_s, holdout = false))
	attr, _ := exposure_log_attribution_snapshot(60, now, context.temp_allocator)
	att_c, has_c := attr[id_c]
	testing.expect(t, has_c && len(att_c.exposed_sessions) == 0 && len(att_c.holdout_sessions) == 1 && att_c.holdout_sessions[0] == sh_s, "holdout session preserved")
	_, decay_last := exposure_log_decay_snapshot(context.temp_allocator)
	testing.expect_value(t, decay_last[id_c], old_hold_ts)

	// 3. Legacy no-ledger Loaded entry sorts OLDEST (age_unknown=true) ahead of recent ledger entries.
	pad500 := strings.repeat("z", 500, context.temp_allocator)
	legacy_id := "mem_1e9ac001"
	cs_write(t, fmt.tprintf("%s/memory/USER.md", env.notes), fmt.tprintf("- [kind:preference v:1 src:user] Legacy hand-written preference %s <!-- ^%s -->\n", pad500, legacy_id))
	recent_id := cd_add_mem(t, "user", "preference", fmt.tprintf("Recent ledger-tracked preference %s", pad500))
	_ = cd_add_mem(t, "user", "preference", "Second recent preference to push USER.md >= 75%")
	lh := curator_collect_loaded_health(now, context.temp_allocator)
	testing.expect(t, lh.user.at_warn && len(lh.user.oldest_unlocked) >= 2 &&
		lh.user.oldest_unlocked[0].id == legacy_id && lh.user.oldest_unlocked[0].age_unknown &&
		lh.user.oldest_unlocked[1].id == recent_id && !lh.user.oldest_unlocked[1].age_unknown, "legacy entry sorts oldest")

	// 4. Rotated memory-metrics.jsonl.1 window_truncated matrix.
	mpath := memory_metrics_path(context.temp_allocator)
	cs_write(t, mpath, fmt.tprintf(`{{"ts":%d,"op":"search","hits":2,"zero_hit":false,"latency_ms":20}}` + "\n", now - 1 * day))
	Trunc_Case :: struct {
		rot_age_days: i64,
		want_w7:      bool,
		want_w30:     bool,
	}
	trunc_cases := [?]Trunc_Case{
		{10, false, true},
		{2, true, true},
	}
	trunc_hit := 0
	for tc in trunc_cases {
		cs_write(t, fmt.tprintf("%s.1", mpath), fmt.tprintf(`{{"ts":%d,"op":"search","hits":1,"zero_hit":false,"latency_ms":10}}` + "\n", now - tc.rot_age_days * day))
		sh := curator_collect_search_health(now)
		testing.expectf(t, sh.w7.window_truncated == tc.want_w7 && sh.w30.window_truncated == tc.want_w30, "rot %dd", tc.rot_age_days)
		if tc.want_w7 {
			r_sh := run_command(Curator_Report{apply_archival = false}, ui)
			o_sh := cs_obj(t, r_sh.data)
			sh_o := cs_sub(o_sh, "search_health")
			testing.expect(t, r_sh.ok && curj_bool(cs_sub(sh_o, "w7"), "window_truncated") && curj_bool(cs_sub(sh_o, "w30"), "window_truncated") &&
				strings.contains(cs_s(o_sh["report_md"]), "[window truncated by log rotation]"), "window_truncated JSON & markdown")
		}
		trunc_hit += 1
	}
	testing.expect_value(t, trunc_hit, 2)
}
