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

@(test)
curator_recall_decay_60d_locked_protection_archival_undo_and_north_star :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root, err := os.make_directory_temp("", "deckhand-curator-decay-*", context.temp_allocator)
	testing.expectf(t, err == nil, "make_directory_temp: %v", err)
	defer os.remove_all(root)

	notes := fmt.tprintf("%s/notes", root)
	data_root := fmt.tprintf("%s/data", root)
	os.make_directory_all(notes)
	os.make_directory_all(data_root)

	old_state := state
	old_home := home_root
	old_cooldown := memory_sync_cooldown
	old_data_env := strings.clone(os.get_env("DECKHAND_DATA_DIR", context.temp_allocator), runtime.heap_allocator())
	defer {
		memory_sync_reset()
		ledger_reset()
		exposure_log_reset("")
		atlas_north_star_cache_reset()
		home_root = old_home
		memory_sync_cooldown = old_cooldown
		state = old_state
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		delete(old_data_env, runtime.heap_allocator())
	}

	os.set_env("DECKHAND_DATA_DIR", data_root)
	home_root = data_root
	memory_sync_cooldown = 0
	memory_sync_reset()
	ledger_reset(data_root)
	exposure_log_reset("")
	atlas_north_star_cache_reset()

	state = State{}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.dial_atlas_memory = .Balanced
	state.settings.dial_atlas_skills = .Balanced

	ui := Caller{kind = .UI}
	real_now := time.now()._nsec / 1_000_000_000

	set_mtime :: proc(t: ^testing.T, p: string, ts: i64) {
		times := [2]posix.timespec{
			{tv_sec = posix.time_t(ts), tv_nsec = 0},
			{tv_sec = posix.time_t(ts), tv_nsec = 0},
		}
		testing.expectf(t, posix.utimensat(posix.AT_FDCWD, strings.clone_to_cstring(p, context.temp_allocator), &times, {}) == .OK, "utimensat %s", p)
	}

	// 1. Seed Recall entries:
	//    - TWO unlocked unused entries in the SAME recall/fact.md (id_unused_1, id_unused_2)
	//      plus one locked entry (id_locked) — written directly on disk with mtime 65d ago
	//      so both real-time Atlas_Overview and Curator_Report see age=65d cleanly.
	//    - One exposed entry in recall/lesson.md (age 65d, exposed 2d ago -> protected).
	//    - One recent entry in recall/preference.md written via Memory_Write (ledger_ts = real_now)
	//      whose file mtime is artificially backdated to 80d ago -> per-entry ledger_ts
	//      MUST keep it fresh (age 0d, NEVER falsely decayed!).
	//    - Loaded USER.md and MEMORY.md entries (must NEVER be touched by decay).
	id_unused_1 := "mem_aaaa1111"
	id_unused_2 := "mem_bbbb2222"
	id_locked := "mem_cccc3333"
	id_exposed := "mem_dddd4444"

	os.make_directory_all(fmt.tprintf("%s/memory/recall", notes))
	fact_path := fmt.tprintf("%s/memory/recall/fact.md", notes)
	fact_raw := fmt.tprintf(
		"- [kind:fact v:1 src:agent] Stale recall fact one eligible for 60d decay <!-- ^%s -->\n"+
		"- [kind:fact v:1 src:agent] Stale recall fact two eligible for 60d decay <!-- ^%s -->\n"+
		"- [kind:fact v:1 src:user locked] Locked recall fact must never decay <!-- ^%s -->\n",
		id_unused_1, id_unused_2, id_locked,
	)
	_ = os.write_entire_file(fact_path, transmute([]u8)fact_raw)
	set_mtime(t, fact_path, real_now - 65 * 86400)

	lesson_path := fmt.tprintf("%s/memory/recall/lesson.md", notes)
	lesson_raw := fmt.tprintf(
		"- [kind:lesson v:1 src:agent] Frequently recalled lesson must not decay <!-- ^%s -->\n",
		id_exposed,
	)
	_ = os.write_entire_file(lesson_path, transmute([]u8)lesson_raw)
	set_mtime(t, lesson_path, real_now - 65 * 86400)

	r_recent := run_command(Memory_Write{
		op     = "add",
		target = "recall",
		kind   = "preference",
		text   = "Recent recall preference with fresh ledger timestamp",
	}, ui)
	testing.expectf(t, r_recent.ok, "add recent recall: %s", r_recent.error)
	v_recent, _ := jg.parse_string(r_recent.data, .JSON, true, context.temp_allocator)
	id_recent := string(v_recent.(json.Object)["id"].(json.String))
	// Artificially backdate file mtime to 80d ago: max(ledger_ts, file_mtime) must still protect id_recent!
	set_mtime(t, fmt.tprintf("%s/memory/recall/preference.md", notes), real_now - 80 * 86400)

	r_loaded_u := run_command(Memory_Write{
		op     = "add",
		target = "user",
		kind   = "preference",
		text   = "Loaded USER preference must never decay",
	}, ui)
	testing.expectf(t, r_loaded_u.ok, "add USER.md: %s", r_loaded_u.error)

	r_loaded_m := run_command(Memory_Write{
		op     = "add",
		target = "memory",
		kind   = "fact",
		text   = "Loaded MEMORY fact must never decay",
	}, ui)
	testing.expectf(t, r_loaded_m.ok, "add MEMORY.md: %s", r_loaded_m.error)
	set_mtime(t, fmt.tprintf("%s/memory/USER.md", notes), real_now - 80 * 86400)
	set_mtime(t, fmt.tprintf("%s/memory/MEMORY.md", notes), real_now - 80 * 86400)

	// 2. Seed recent exposures ONLY (< 60d history) first -> decay MUST be skipped ("exposure log < 60d old")!
	testing.expect(t, exposure_log_record(id_exposed, "memory", "s1", "pi", "/repo/a", "prompt", real_now - 2 * 86400))
	testing.expect(t, exposure_log_record(id_exposed, "memory", "s2", "claude", "/repo/a", "prompt", real_now - 1 * 86400))
	testing.expect(t, exposure_log_record(id_exposed, "memory", "s3", "codex", "/repo/a", "post_tool_error", real_now - 3600))
	testing.expect(t, exposure_log_record("deploy-check", "skill", "s1", "pi", "/repo/a", "prompt", real_now - 3 * 86400))
	testing.expect(t, exposure_log_record("deploy-check", "skill", "s2", "claude", "/repo/a", "pre_tool_use", real_now - 1800))

	early_cands, early_skip := curator_scan_recall_decay_candidates(real_now, context.temp_allocator)
	testing.expect_value(t, len(early_cands), 0)
	testing.expect_value(t, early_skip, "exposure log < 60d old")

	rep_early, err_early := curator_build_report(apply_archival = false, now_ts = real_now, allocator = context.temp_allocator, record_run = false)
	testing.expect_value(t, err_early, "")
	testing.expect(t, strings.contains(rep_early.report_md, "Skipped (exposure log < 60d old)"), rep_early.report_md)
	testing.expect(t, strings.contains(rep_early.report_md, "Recall exposure tracking covers memory_recall hits"), rep_early.report_md)

	// 3. Now seed an older historical exposure 65 days ago so exposure telemetry has >= 60d history!
	testing.expect(t, exposure_log_record("mem_hist0001", "memory", "s0", "pi", "/repo/a", "prompt", real_now - 65 * 86400))

	// 4. Seed memory-index.db session_stats rows for 7d & 30d North Star metrics:
	//    - 4 sessions within 7d: 1 with max_err_streak=4, 1 with max_identical_call_streak=3, total interrupts=6
	//      -> 7d: 4 sessions, 25.0% err_streak, 25.0% retry_streak, 1.50 interrupts/session
	//    - 1 session 20d ago: max_err_streak=3, interrupts=4
	//      -> 30d: 5 sessions, 40.0% err_streak, 20.0% retry_streak, 2.00 interrupts/session
	//    - 1 session 45d ago: excluded from both 7d and 30d!
	db, oerr := memory_open_db(memory_db_path())
	if !testing.expectf(t, oerr == "", "open db: %s", oerr) do return
	ins_sess :: proc(t: ^testing.T, db: ^sq.DB, path: string, ts: i64, err_s, retry_s, intr: int) {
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
	ins_sess(t, db, "/tmp/s1.jsonl", real_now - 1 * 86400, 4, 1, 2)
	ins_sess(t, db, "/tmp/s2.jsonl", real_now - 2 * 86400, 1, 3, 2)
	ins_sess(t, db, "/tmp/s3.jsonl", real_now - 3 * 86400, 0, 0, 1)
	ins_sess(t, db, "/tmp/s4.jsonl", real_now - 4 * 86400, 2, 2, 1)
	ins_sess(t, db, "/tmp/s5.jsonl", real_now - 20 * 86400, 3, 0, 4)
	ins_sess(t, db, "/tmp/s6.jsonl", real_now - 45 * 86400, 5, 5, 9)
	sq.close(db)

	// 5. Verify Atlas_Overview exposes north_star object with exact 7d stats + 2 decay candidates!
	r_ov := run_command(Atlas_Overview{}, ui)
	if !testing.expectf(t, r_ov.ok, "atlas_overview: %s", r_ov.error) do return
	ov_v, ov_err := jg.parse_string(r_ov.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if !testing.expect(t, ov_err == nil, "parse atlas_overview") do return
	ns_ov, ns_ok := ov_v.(json.Object)["north_star"].(json.Object)
	if !testing.expect(t, ns_ok, "atlas_overview missing north_star object") do return
	testing.expect_value(t, int(ns_ov["sessions_7d"].(json.Integer)), 4)
	testing.expect(t, ns_ov["err_streak_pct_7d"].(json.Float) > 24.9 && ns_ov["err_streak_pct_7d"].(json.Float) < 25.1, "err_streak_pct_7d ~25.0")
	testing.expect(t, ns_ov["retry_streak_pct_7d"].(json.Float) > 24.9 && ns_ov["retry_streak_pct_7d"].(json.Float) < 25.1, "retry_streak_pct_7d ~25.0")
	testing.expect(t, ns_ov["interrupts_per_session_7d"].(json.Float) > 1.49 && ns_ov["interrupts_per_session_7d"].(json.Float) < 1.51, "interrupts_per_session_7d ~1.5")
	testing.expect_value(t, int(ns_ov["recall_hits_7d"].(json.Integer)), 5)
	testing.expect_value(t, int(ns_ov["recall_decay_candidates"].(json.Integer)), 2)

	// 6. First curator run: strictly report-only (even with apply_archival=true)!
	r_first := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r_first.ok, "first curator_report: %s", r_first.error) do return
	v_first, _ := jg.parse_string(r_first.data, .JSON, true, context.temp_allocator)
	o_first := v_first.(json.Object)
	testing.expect_value(t, bool(o_first["first_run_report_only"].(json.Boolean)), true)
	testing.expect_value(t, bool(o_first["applied_archival"].(json.Boolean)), false)

	rd_first := o_first["recall_decay"].(json.Object)
	testing.expect_value(t, int(rd_first["candidates"].(json.Integer)), 2)
	testing.expect_value(t, int(rd_first["archived"].(json.Integer)), 0)

	md_first := string(o_first["report_md"].(json.String))
	testing.expect(t, strings.contains(md_first, "## North Star Metrics (7d & 30d)"), md_first)
	testing.expect(t, strings.contains(md_first, "7d: 4 sessions, 25.0% error streak (>=3), 25.0% identical retry streak (>=3), 1.50 interrupts/session"), md_first)
	testing.expect(t, strings.contains(md_first, "30d: 5 sessions, 40.0% error streak (>=3), 20.0% identical retry streak (>=3), 2.00 interrupts/session"), md_first)
	testing.expect(t, strings.contains(md_first, "Helped 5 times this week"), md_first)
	testing.expect(t, strings.contains(md_first, id_exposed), md_first)
	testing.expect(t, strings.contains(md_first, "deploy-check"), md_first)
	testing.expect(t, strings.contains(md_first, "## Recall Decay Candidates"), md_first)
	testing.expect(t, strings.contains(md_first, id_unused_1), md_first)
	testing.expect(t, strings.contains(md_first, id_unused_2), md_first)
	testing.expect(t, !strings.contains(md_first, id_locked), "locked entry must not be decay candidate")
	testing.expect(t, !strings.contains(md_first, id_recent), "recent entry (fresh ledger_ts despite old mtime) must not be decay candidate")

	// 7. When Atlas learning is paused, apply_archival=true MUST skip Recall decay archival and surface note!
	state.settings.learning_paused = true
	r_paused := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r_paused.ok, "paused curator_report: %s", r_paused.error) do return
	v_paused, _ := jg.parse_string(r_paused.data, .JSON, true, context.temp_allocator)
	o_paused := v_paused.(json.Object)
	rd_paused := o_paused["recall_decay"].(json.Object)
	testing.expect_value(t, int(rd_paused["archived"].(json.Integer)), 0)
	testing.expect_value(t, bool(rd_paused["archival_paused"].(json.Boolean)), true)
	testing.expect(t, strings.contains(string(o_paused["report_md"].(json.String)), "Recall decay archival skipped: Atlas learning is off or paused."), "paused note must be surfaced")
	state.settings.learning_paused = false

	// 8. Active curator run with apply_archival=true: batch-archives BOTH id_unused_1 and id_unused_2
	//    from recall/fact.md in ONE atomic update + ONE paired ledger record!
	agent_writes_before := ledger_count_recent_changes(.Memory, 86400, exclude_user = true)
	r_second := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r_second.ok, "second curator_report: %s", r_second.error) do return
	v_second, _ := jg.parse_string(r_second.data, .JSON, true, context.temp_allocator)
	o_second := v_second.(json.Object)
	testing.expect_value(t, bool(o_second["applied_archival"].(json.Boolean)), true)

	rd_second := o_second["recall_decay"].(json.Object)
	testing.expect_value(t, int(rd_second["candidates"].(json.Integer)), 2)
	testing.expect_value(t, int(rd_second["archived"].(json.Integer)), 2)
	rd_items := rd_second["items"].(json.Array)
	testing.expect_value(t, len(rd_items), 2)
	cid_1 := u64(rd_items[0].(json.Object)["change_id"].(json.Integer))
	cid_2 := u64(rd_items[1].(json.Object)["change_id"].(json.Integer))
	testing.expect(t, cid_1 > 0 && cid_1 == cid_2, "same-file decayed entries must share ONE atomic ledger change_id")

	// Curator archival MUST NOT consume the 20/day agent memory write cap!
	testing.expect_value(t, ledger_count_recent_changes(.Memory, 86400, exclude_user = true), agent_writes_before)

	// Verify on-disk state:
	// - BOTH id_unused_1 and id_unused_2 removed from recall/fact.md and present in ARCHIVE.md
	// - id_locked still intact in recall/fact.md
	// - id_exposed, id_recent, USER.md, MEMORY.md untouched
	// - FORGOTTEN.md NOT created/touched
	fact_after, _, _ := memory_read_text_nofollow(fact_path)
	testing.expect(t, !strings.contains(fact_after, id_unused_1), "decayed entry 1 removed from recall/fact.md")
	testing.expect(t, !strings.contains(fact_after, id_unused_2), "decayed entry 2 removed from recall/fact.md")
	testing.expect(t, strings.contains(fact_after, id_locked), "locked entry must remain in recall/fact.md")

	arch_after, arch_exists, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/ARCHIVE.md", notes))
	testing.expect(t, arch_exists && strings.contains(arch_after, id_unused_1) && strings.contains(arch_after, id_unused_2), "both decayed entries archived in ARCHIVE.md")

	_, forgot_exists, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/FORGOTTEN.md", notes))
	testing.expect(t, !forgot_exists, "curator decay archival must NOT write to FORGOTTEN.md")

	lesson_after, _, _ := memory_read_text_nofollow(lesson_path)
	testing.expect(t, strings.contains(lesson_after, id_exposed), "exposed recall entry must remain")
	pref_after, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/recall/preference.md", notes))
	testing.expect(t, strings.contains(pref_after, id_recent), "recent entry must remain")
	user_after, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/USER.md", notes))
	testing.expect(t, strings.contains(user_after, "Loaded USER preference"), "USER.md untouched")
	mem_after, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/MEMORY.md", notes))
	testing.expect(t, strings.contains(mem_after, "Loaded MEMORY fact"), "MEMORY.md untouched")

	// 9. Single 1-click Ledger_Undo restores BOTH id_unused_1 AND id_unused_2 back into recall/fact.md
	//    AND reverts ARCHIVE.md cleanly (paired undo)!
	r_undo := run_command(Ledger_Undo{change_id = cid_1}, ui)
	testing.expectf(t, r_undo.ok, "ledger_undo failed: %s", r_undo.error)
	fact_restored, _, _ := memory_read_text_nofollow(fact_path)
	testing.expect(t, strings.contains(fact_restored, id_unused_1), "single ledger_undo must restore decayed entry 1")
	testing.expect(t, strings.contains(fact_restored, id_unused_2), "single ledger_undo must restore decayed entry 2")
	testing.expect(t, strings.contains(fact_restored, id_locked), "locked entry still intact after undo")
	arch_restored, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/ARCHIVE.md", notes))
	testing.expect(t, !strings.contains(arch_restored, id_unused_1) && !strings.contains(arch_restored, id_unused_2), "paired ledger_undo must also revert ARCHIVE.md")
}

@(test)
curator_recall_decay_one_file_per_run_undo_and_ledger_ts_age :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root, err := os.make_directory_temp("", "deckhand-curator-r2-*", context.temp_allocator)
	testing.expectf(t, err == nil, "make_directory_temp: %v", err)
	defer os.remove_all(root)

	notes := fmt.aprintf("%s/notes", root)
	data_root := fmt.aprintf("%s/data", root)
	defer delete(notes)
	defer delete(data_root)
	os.make_directory_all(notes)
	os.make_directory_all(data_root)

	old_state := state
	old_home := home_root
	old_cooldown := memory_sync_cooldown
	old_data_env := strings.clone(os.get_env("DECKHAND_DATA_DIR", context.temp_allocator), runtime.heap_allocator())
	defer {
		memory_sync_reset()
		ledger_reset()
		exposure_log_reset("")
		atlas_north_star_cache_reset()
		home_root = old_home
		memory_sync_cooldown = old_cooldown
		state = old_state
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		delete(old_data_env, runtime.heap_allocator())
	}

	os.set_env("DECKHAND_DATA_DIR", data_root)
	home_root = data_root
	memory_sync_cooldown = 0
	memory_sync_reset()
	ledger_reset(data_root)
	exposure_log_reset("")
	atlas_north_star_cache_reset()

	state = State{}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.dial_atlas_memory = .Balanced
	state.settings.dial_atlas_skills = .Balanced

	ui := Caller{kind = .UI}
	real_now := time.now()._nsec / 1_000_000_000

	set_mtime :: proc(t: ^testing.T, p: string, ts: i64) {
		times := [2]posix.timespec{
			{tv_sec = posix.time_t(ts), tv_nsec = 0},
			{tv_sec = posix.time_t(ts), tv_nsec = 0},
		}
		testing.expectf(t, posix.utimensat(posix.AT_FDCWD, strings.clone_to_cstring(p, context.temp_allocator), &times, {}) == .OK, "utimensat %s", p)
	}

	// Ensure exposure log has >= 60d history so decay scanning is active.
	testing.expect(t, exposure_log_record("mem_hist0002", "memory", "s0", "pi", "/repo/a", "prompt", real_now - 65 * 86400))

	// 1. Verify per-entry ledger_ts age rule:
	//    - Add an entry to recall/fact.md via Memory_Write and backdate ONLY its ledger change ts to 65d ago.
	//    - Then add a brand-new entry to recall/fact.md today (which bumps recall/fact.md's file_mtime to today!).
	//    - The older 65d ledger-tracked entry MUST still be detected as a decay candidate,
	//      while the fresh entry in the same file is NOT!
	r_old := run_command(Memory_Write{
		op     = "add",
		target = "recall",
		kind   = "fact",
		text   = "Aged recall fact whose ledger timestamp is 65 days old",
	}, ui)
	if !testing.expectf(t, r_old.ok, "add aged fact: %s", r_old.error) do return
	v_old, _ := jg.parse_string(r_old.data, .JSON, true, context.temp_allocator)
	id_aged_fact := strings.clone(string(v_old.(json.Object)["id"].(json.String)))
	defer delete(id_aged_fact)

	// Backdate the ledger timestamp for id_aged_fact to 65 days ago.
	ledger_set_change_ts_for_test(id_aged_fact, real_now - 65 * 86400)

	// Now add a brand-new entry to recall/fact.md today (bumps recall/fact.md's mtime to real_now!).
	r_fresh_same_file := run_command(Memory_Write{
		op     = "add",
		target = "recall",
		kind   = "fact",
		text   = "Brand-new recall fact added today into the same file",
	}, ui)
	if !testing.expectf(t, r_fresh_same_file.ok, "add fresh fact: %s", r_fresh_same_file.error) do return
	v_fresh, _ := jg.parse_string(r_fresh_same_file.data, .JSON, true, context.temp_allocator)
	id_fresh_fact := strings.clone(string(v_fresh.(json.Object)["id"].(json.String)))
	defer delete(id_fresh_fact)

	// Also add a fresh entry to recall/preference.md and backdate its file_mtime to 80d ago:
	// per-entry ledger_ts (real_now) must still protect it!
	r_pref := run_command(Memory_Write{
		op     = "add",
		target = "recall",
		kind   = "preference",
		text   = "Fresh preference with backdated file mtime must stay protected",
	}, ui)
	if !testing.expectf(t, r_pref.ok, "add fresh pref: %s", r_pref.error) do return
	v_pref, _ := jg.parse_string(r_pref.data, .JSON, true, context.temp_allocator)
	id_fresh_pref := strings.clone(string(v_pref.(json.Object)["id"].(json.String)))
	defer delete(id_fresh_pref)
	set_mtime(t, fmt.tprintf("%s/memory/recall/preference.md", notes), real_now - 80 * 86400)

	// 2. Seed a second decayed recall file (recall/lesson.md) using fallback file_mtime (no ledger ts).
	id_aged_lesson := "mem_eeee5555"
	lesson_path := fmt.aprintf("%s/memory/recall/lesson.md", notes)
	defer delete(lesson_path)
	lesson_raw := fmt.tprintf(
		"- [kind:lesson v:1 src:agent] Decayed recall lesson in second file <!-- ^%s -->\n",
		id_aged_lesson,
	)
	_ = os.write_entire_file(lesson_path, transmute([]u8)lesson_raw)
	set_mtime(t, lesson_path, real_now - 65 * 86400)

	// Verify scan finds BOTH id_aged_fact (despite today's mtime on recall/fact.md!) and id_aged_lesson,
	// and NEITHER id_fresh_fact NOR id_fresh_pref!
	cands, skip_r := curator_scan_recall_decay_candidates(real_now, context.temp_allocator)
	testing.expect_value(t, skip_r, "")
	testing.expect_value(t, len(cands), 2)
	if len(cands) == 2 {
		testing.expect_value(t, cands[0].rel_path, "recall/fact.md")
		testing.expect_value(t, cands[0].id, id_aged_fact)
		testing.expect_value(t, cands[1].rel_path, "recall/lesson.md")
		testing.expect_value(t, cands[1].id, id_aged_lesson)
	}

	// Advance past first-run report-only guard.
	r_first := run_command(Curator_Report{apply_archival = false}, ui)
	if !testing.expectf(t, r_first.ok, "first curator_report: %s", r_first.error) do return

	// 3. Run 1 with apply_archival=true: MUST archive ONLY recall/fact.md (at most 1 file per run),
	//    deferring recall/lesson.md to the next run so ARCHIVE.md is only written once and
	//    Ledger_Undo cleanly restores BOTH recall/fact.md and ARCHIVE.md!
	r_run1 := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r_run1.ok, "run1 curator_report: %s", r_run1.error) do return
	v_run1, _ := jg.parse_string(r_run1.data, .JSON, true, context.temp_allocator)
	o_run1 := v_run1.(json.Object)
	rd_run1 := o_run1["recall_decay"].(json.Object)
	testing.expect_value(t, int(rd_run1["candidates"].(json.Integer)), 2)
	testing.expect_value(t, int(rd_run1["archived"].(json.Integer)), 1)
	testing.expect_value(t, int(rd_run1["deferred_files"].(json.Integer)), 1)
	md_run1 := string(o_run1["report_md"].(json.String))
	testing.expect(t, strings.contains(md_run1, "Deferred 1 additional recall file(s) to the next curator run"), md_run1)

	rd_items := rd_run1["items"].(json.Array)
	testing.expect_value(t, len(rd_items), 2)
	fact_item := rd_items[0].(json.Object)
	lesson_item := rd_items[1].(json.Object)
	testing.expect_value(t, string(fact_item["id"].(json.String)), id_aged_fact)
	testing.expect_value(t, bool(fact_item["archived"].(json.Boolean)), true)
	cid_fact := u64(fact_item["change_id"].(json.Integer))
	testing.expect(t, cid_fact > 0, "archived recall/fact.md entry has ledger change_id")

	testing.expect_value(t, string(lesson_item["id"].(json.String)), id_aged_lesson)
	testing.expect_value(t, bool(lesson_item["archived"].(json.Boolean)), false)
	testing.expect_value(t, u64(lesson_item["change_id"].(json.Integer)), u64(0))

	// On disk: recall/fact.md lost ONLY id_aged_fact (kept id_fresh_fact); recall/lesson.md is untouched!
	fact_path := fmt.tprintf("%s/memory/recall/fact.md", notes)
	fact_after, _, _ := memory_read_text_nofollow(fact_path)
	testing.expect(t, !strings.contains(fact_after, id_aged_fact), "aged fact archived out of recall/fact.md")
	testing.expect(t, strings.contains(fact_after, id_fresh_fact), "fresh fact remains in recall/fact.md")
	lesson_after, _, _ := memory_read_text_nofollow(lesson_path)
	testing.expect(t, strings.contains(lesson_after, id_aged_lesson), "recall/lesson.md must remain intact for next run")
	arch_after, arch_exists, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/ARCHIVE.md", notes))
	testing.expect(t, arch_exists && strings.contains(arch_after, id_aged_fact) && !strings.contains(arch_after, id_aged_lesson), "ARCHIVE.md has only recall/fact.md entry")

	// 4. Ledger_Undo on cid_fact MUST succeed (not superseded!) and restore BOTH recall/fact.md & ARCHIVE.md!
	r_undo := run_command(Ledger_Undo{change_id = cid_fact}, ui)
	testing.expectf(t, r_undo.ok, "ledger_undo must succeed for 1-file-per-run archival: %s", r_undo.error)
	fact_restored, _, _ := memory_read_text_nofollow(fact_path)
	testing.expect(t, strings.contains(fact_restored, id_aged_fact), "ledger_undo restores aged fact to recall/fact.md")
	testing.expect(t, strings.contains(fact_restored, id_fresh_fact), "fresh fact still intact after undo")
	arch_restored, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/ARCHIVE.md", notes))
	testing.expect(t, !strings.contains(arch_restored, id_aged_fact), "paired ledger_undo reverts ARCHIVE.md cleanly")
}
