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

@(test)
curator_outcome_based_quarantine_guardrails_archival_undo_and_shared_budget :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root, err := os.make_directory_temp("", "deckhand-curator-quarantine-*", context.temp_allocator)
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
		native_memory_reset()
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
	native_memory_reset()
	atlas_north_star_cache_reset()

	state = State{}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.dial_atlas_memory = .Balanced
	state.settings.dial_atlas_skills = .Balanced

	ui := Caller{kind = .UI}
	now := time.now()._nsec / 1_000_000_000

	set_mtime :: proc(t: ^testing.T, p: string, ts: i64) {
		times := [2]posix.timespec{
			{tv_sec = posix.time_t(ts), tv_nsec = 0},
			{tv_sec = posix.time_t(ts), tv_nsec = 0},
		}
		testing.expectf(t, posix.utimensat(posix.AT_FDCWD, strings.clone_to_cstring(p, context.temp_allocator), &times, {}) == .OK, "utimensat %s", p)
	}

	// Seed Recall entries in recall/lesson.md and a decayed entry in recall/fact.md, plus Loaded USER.md / MEMORY.md.
	id_small_exp := "mem_aa000001"  // 19 exposed (<20), 8 holdout (insufficient exposed sample)
	id_small_hold := "mem_aa000002" // 20 exposed, 7 holdout (<8) (insufficient holdout sample)
	id_low_z := "mem_aa000003"      // 20 exposed (60% bad), 8 holdout (37.5% bad) -> delta=+22.5% > 15% BUT z=1.08 < 1.96 -> MUST NOT quarantine!
	id_harmful := "mem_aa000004"    // 20 exposed (75% bad), 8 holdout (25% bad) -> delta=+50%, z=2.45 >= 1.96 -> MUST quarantine!
	id_locked := "mem_aa000005"     // identical harmful stats, but locked -> untouched!
	id_pinned := "mem_aa000006"     // identical harmful stats, but pinned -> untouched!
	id_loaded := "mem_aa000007"     // identical harmful stats, in USER.md -> untouched!
	id_decay := "mem_aa000008"      // 65d decayed entry in recall/fact.md (tests shared 1-file-per-run budget!)

	os.make_directory_all(fmt.tprintf("%s/memory/recall", notes))
	lesson_path := fmt.aprintf("%s/memory/recall/lesson.md", notes)
	defer delete(lesson_path)
	lesson_raw := fmt.tprintf(
		"- [kind:lesson v:1 src:agent] Insufficient exposed sample entry <!-- ^%s -->\n"+
		"- [kind:lesson v:1 src:agent] Insufficient holdout sample entry <!-- ^%s -->\n"+
		"- [kind:lesson v:1 src:agent] Non-significant z-score recall entry <!-- ^%s -->\n"+
		"- [kind:lesson v:1 src:agent] Harmful recall entry causing high error streaks <!-- ^%s -->\n"+
		"- [kind:lesson v:1 src:user locked] Locked recall entry must never quarantine <!-- ^%s -->\n"+
		"- [kind:lesson v:1 src:user pinned] Pinned recall entry must never quarantine <!-- ^%s -->\n",
		id_small_exp, id_small_hold, id_low_z, id_harmful, id_locked, id_pinned,
	)
	_ = os.write_entire_file(lesson_path, transmute([]u8)lesson_raw)

	fact_path := fmt.aprintf("%s/memory/recall/fact.md", notes)
	defer delete(fact_path)
	fact_raw := fmt.tprintf(
		"- [kind:fact v:1 src:agent] Old decayed fact in separate file for shared budget test <!-- ^%s -->\n",
		id_decay,
	)
	_ = os.write_entire_file(fact_path, transmute([]u8)fact_raw)
	set_mtime(t, fact_path, now - 65 * 86400)

	user_path := fmt.aprintf("%s/memory/USER.md", notes)
	defer delete(user_path)
	_ = os.write_entire_file(user_path, transmute([]u8)fmt.tprintf(
		"- [kind:preference v:1 src:user] Loaded USER preference must never quarantine <!-- ^%s -->\n",
		id_loaded,
	))

	// Seed 65d history marker so recall decay is also active simultaneously.
	testing.expect(t, exposure_log_record("mem_histq001", "memory", "", "pi", "/repo/a", "prompt", now - 65 * 86400, session_key = "hist-sess-0"))

	// Seed session_stats rows in memory-index.db:
	//   - 24 bad sessions (12 via max_err_streak >= 3, 12 via interrupts >= 2)
	//   - 24 good sessions (max_err_streak = 1, interrupts = 0)
	db, oerr := memory_open_db(memory_db_path())
	if !testing.expectf(t, oerr == "", "open db: %s", oerr) do return
	ins_q_sess :: proc(t: ^testing.T, db: ^sq.DB, path: string, ts: i64, err_s, intr: int) {
		st, pe := sq.prepare_any(db, "INSERT INTO session_stats(source_path, harness, account_id, project_root, model, title, date_ts, tool_calls, max_err_streak, max_identical_call_streak, interrupts, failed_then_succeeded, repeated_prompts, papercut_count) VALUES (?1,'pi','','/repo/a','claude-sonnet','t',?2,10,?3,0,?4,0,0,0)")
		if !testing.expectf(t, pe == "" && st != nil, "prepare insert: %s", pe) do return
		defer sq.finalize(st)
		sq.bind_text(st, 1, path)
		sq.bind_int64(st, 2, ts)
		sq.bind_int64(st, 3, i64(err_s))
		sq.bind_int64(st, 4, i64(intr))
		testing.expect_value(t, sq.step(st), sq.DONE)
	}
	bad_keys: [24]string
	good_keys: [24]string
	for i in 0 ..< 24 {
		bad_keys[i] = fmt.aprintf("q-bad-uuid-%02d", i)
		good_keys[i] = fmt.aprintf("q-good-uuid-%02d", i)
		// Mix Pi-style `<ts>_<uuid>.jsonl` and Claude-style `<uuid>.jsonl` paths to test canonical matching!
		if i < 12 {
			ins_q_sess(t, db, fmt.tprintf("/tmp/pi/2026-04-01T00-00-00Z_%s.jsonl", bad_keys[i]), now - i64(i + 1) * 86400, 4, 0)
		} else {
			ins_q_sess(t, db, fmt.tprintf("/tmp/claude/%s.jsonl", bad_keys[i]), now - i64(i + 1) * 86400, 0, 2)
		}
		ins_q_sess(t, db, fmt.tprintf("/tmp/claude/%s.jsonl", good_keys[i]), now - i64(i + 1) * 86400, 1, 0)
	}
	defer {
		for i in 0 ..< 24 {
			delete(bad_keys[i])
			delete(good_keys[i])
		}
	}
	sq.close(db)

	seed_arms :: proc(t: ^testing.T, id: string, now: i64, exp_bad, exp_good, hold_bad, hold_good: int, bad_keys, good_keys: ^[24]string) {
		for i in 0 ..< exp_bad {
			testing.expect(t, exposure_log_record(id, "memory", "", "pi", "/repo/a", "prompt", now - 3600, session_key = bad_keys[i], holdout = false))
		}
		for i in 0 ..< exp_good {
			testing.expect(t, exposure_log_record(id, "memory", "", "pi", "/repo/a", "prompt", now - 3600, session_key = good_keys[i], holdout = false))
		}
		for i in 0 ..< hold_bad {
			testing.expect(t, exposure_log_record(id, "memory", "", "pi", "/repo/a", "prompt", now - 3600, session_key = bad_keys[23 - i], holdout = true))
		}
		for i in 0 ..< hold_good {
			testing.expect(t, exposure_log_record(id, "memory", "", "pi", "/repo/a", "prompt", now - 3600, session_key = good_keys[23 - i], holdout = true))
		}
	}

	// (a) Insufficient samples:
	seed_arms(t, id_small_exp, now, 19, 0, 0, 8, &bad_keys, &good_keys)  // 19 exposed (<20), 8 holdout
	seed_arms(t, id_small_hold, now, 16, 4, 1, 6, &bad_keys, &good_keys) // 20 exposed, 7 holdout (<8)
	// (b) Meets floors & >15% delta (12/20 = 60% vs 3/8 = 37.5% -> +22.5%), BUT z = 1.08 < 1.96 -> MUST NOT quarantine!
	seed_arms(t, id_low_z, now, 12, 8, 3, 5, &bad_keys, &good_keys)
	// (c) Statistically significant harmful entry (15/20 = 75% vs 2/8 = 25% -> +50% delta, z = 2.45 >= 1.96):
	seed_arms(t, id_harmful, now, 15, 5, 2, 6, &bad_keys, &good_keys)
	seed_arms(t, id_locked, now, 15, 5, 2, 6, &bad_keys, &good_keys)
	seed_arms(t, id_pinned, now, 15, 5, 2, 6, &bad_keys, &good_keys)
	seed_arms(t, id_loaded, now, 15, 5, 2, 6, &bad_keys, &good_keys)

	// Scan MUST flag ONLY id_harmful!
	qcands, q_trunc := curator_scan_quarantine_candidates(now, context.temp_allocator)
	testing.expect_value(t, q_trunc, false)
	testing.expect_value(t, len(qcands), 1)
	if len(qcands) == 1 {
		testing.expect_value(t, qcands[0].id, id_harmful)
		testing.expect_value(t, qcands[0].rel_path, "recall/lesson.md")
		testing.expect_value(t, qcands[0].exposed_count, 20)
		testing.expect_value(t, qcands[0].exposed_bad, 15)
		testing.expect_value(t, qcands[0].holdout_count, 8)
		testing.expect_value(t, qcands[0].holdout_bad, 2)
		testing.expect(t, qcands[0].z_score >= CURATOR_QUARANTINE_Z_MIN, "z_score >= 1.96")
	}

	// First curator run: strictly report-only!
	r_first := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r_first.ok, "first curator_report: %s", r_first.error) do return
	v_first, _ := jg.parse_string(r_first.data, .JSON, true, context.temp_allocator)
	o_first := v_first.(json.Object)
	q_first := o_first["quarantine"].(json.Object)
	testing.expect_value(t, int(q_first["candidates"].(json.Integer)), 1)
	testing.expect_value(t, int(q_first["archived"].(json.Integer)), 0)
	md_first := string(o_first["report_md"].(json.String))
	q_hdr := "## Holdout Outcome Attribution & Quarantine"
	q_pos := strings.index(md_first, q_hdr)
	testing.expect(t, q_pos >= 0, md_first)
	q_sec := q_pos >= 0 ? md_first[q_pos:] : ""
	testing.expect(t, strings.contains(q_sec, id_harmful), q_sec)
	testing.expect(t, !strings.contains(q_sec, id_small_exp), "small exposed sample must not be flagged in quarantine section")
	testing.expect(t, !strings.contains(q_sec, id_small_hold), "small holdout sample must not be flagged in quarantine section")
	testing.expect(t, !strings.contains(q_sec, id_low_z), "low z-score entry must not be flagged in quarantine section")

	// Second curator run with apply_archival=true:
	// - Archives ONLY id_harmful from recall/lesson.md (sharing the 1-file-per-run budget with decay!)
	// - Defers recall/fact.md decay so ARCHIVE.md is written ONCE and Ledger_Undo works cleanly!
	r_second := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r_second.ok, "second curator_report: %s", r_second.error) do return
	v_second, _ := jg.parse_string(r_second.data, .JSON, true, context.temp_allocator)
	o_second := v_second.(json.Object)
	q_second := o_second["quarantine"].(json.Object)
	testing.expect_value(t, int(q_second["candidates"].(json.Integer)), 1)
	testing.expect_value(t, int(q_second["archived"].(json.Integer)), 1)
	q_items := q_second["items"].(json.Array)
	testing.expect_value(t, len(q_items), 1)
	q_item := q_items[0].(json.Object)
	testing.expect_value(t, string(q_item["id"].(json.String)), id_harmful)
	testing.expect_value(t, bool(q_item["archived"].(json.Boolean)), true)
	cid_q := u64(q_item["change_id"].(json.Integer))
	testing.expect(t, cid_q > 0, "quarantined entry must have ledger change_id")

	// Shared 1-file-per-run budget: decay in recall/fact.md MUST be deferred (not archived in same run).
	rd_second := o_second["recall_decay"].(json.Object)
	testing.expect_value(t, int(rd_second["archived"].(json.Integer)), 0)
	testing.expect_value(t, int(rd_second["deferred_files"].(json.Integer)), 1)

	// Verify on-disk state:
	// - id_harmful removed from recall/lesson.md, archived in ARCHIVE.md with exact stamped reason
	// - id_small_exp, id_small_hold, id_low_z, id_locked, id_pinned, USER.md, recall/fact.md untouched
	// - FORGOTTEN.md untouched
	lesson_after, _, _ := memory_read_text_nofollow(lesson_path)
	testing.expect(t, !strings.contains(lesson_after, id_harmful), "harmful entry removed from recall/lesson.md")
	testing.expect(t, strings.contains(lesson_after, id_small_exp), "small exposed sample untouched")
	testing.expect(t, strings.contains(lesson_after, id_small_hold), "small holdout sample untouched")
	testing.expect(t, strings.contains(lesson_after, id_low_z), "low z-score entry untouched")
	testing.expect(t, strings.contains(lesson_after, id_locked), "locked entry untouched")
	testing.expect(t, strings.contains(lesson_after, id_pinned), "pinned entry untouched")

	user_after, _, _ := memory_read_text_nofollow(user_path)
	testing.expect(t, strings.contains(user_after, id_loaded), "Loaded USER.md must never be quarantined")
	fact_after, _, _ := memory_read_text_nofollow(fact_path)
	testing.expect(t, strings.contains(fact_after, id_decay), "deferred recall/fact.md untouched in same run")

	arch_after, arch_exists, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/ARCHIVE.md", notes))
	testing.expect(t, arch_exists && strings.contains(arch_after, id_harmful), "harmful entry written to ARCHIVE.md")
	testing.expect(t, strings.contains(arch_after, "curator quarantine: negative holdout delta (exposed 75% vs holdout 25%)"), arch_after)
	_, forgot_exists, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/FORGOTTEN.md", notes))
	testing.expect(t, !forgot_exists, "quarantine archival must never touch FORGOTTEN.md")

	// 1-click Ledger_Undo MUST cleanly restore BOTH recall/lesson.md AND ARCHIVE.md!
	r_undo := run_command(Ledger_Undo{change_id = cid_q}, ui)
	testing.expectf(t, r_undo.ok, "1-click ledger_undo failed for quarantine: %s", r_undo.error)
	lesson_restored, _, _ := memory_read_text_nofollow(lesson_path)
	testing.expect(t, strings.contains(lesson_restored, id_harmful), "ledger_undo restores quarantined entry")
	arch_restored, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/ARCHIVE.md", notes))
	testing.expect(t, !strings.contains(arch_restored, id_harmful), "paired ledger_undo reverts ARCHIVE.md cleanly")

	// Honor prior Ledger_Undo: id_harmful MUST NOT be re-flagged or re-quarantined on subsequent curator runs!
	testing.expect(t, ledger_entry_was_quarantine_undone(id_harmful, 60, now), "ledger_entry_was_quarantine_undone must detect reverted quarantine")
	r_third := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r_third.ok, "third curator_report after undo: %s", r_third.error) do return
	v_third, _ := jg.parse_string(r_third.data, .JSON, true, context.temp_allocator)
	q_third := v_third.(json.Object)["quarantine"].(json.Object)
	testing.expect_value(t, int(q_third["candidates"].(json.Integer)), 0)
	testing.expect_value(t, int(q_third["archived"].(json.Integer)), 0)
	lesson_after_third, _, _ := memory_read_text_nofollow(lesson_path)
	testing.expect(t, strings.contains(lesson_after_third, id_harmful), "undone entry must remain intact and never be re-quarantined")
}

@(test)
curator_pr4_recall_open_exposure_promote_loaded_health_and_search_health :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root, err := os.make_directory_temp("", "deckhand-curator-pr4-*", context.temp_allocator)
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
		native_memory_reset()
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
	native_memory_reset()
	atlas_north_star_cache_reset()

	state = State{}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.dial_atlas_memory = .Balanced
	state.settings.dial_atlas_skills = .Balanced

	ui := Caller{kind = .UI}
	now := time.now()._nsec / 1_000_000_000

	// 1. Seed Recall entries and Loaded USER.md (above 75% capacity with 1 locked + 2 unlocked entries + refs).
	r_hot := run_command(Memory_Write{
		op = "add", target = "recall", kind = "fact",
		text = "Hot recall entry frequently opened across multiple days SecretPromptSentinel99",
		refs = "sess_1111111111111111#1",
	}, ui)
	if !testing.expectf(t, r_hot.ok, "add hot recall: %s", r_hot.error) do return
	v_hot, _ := jg.parse_string(r_hot.data, .JSON, true, context.temp_allocator)
	id_hot := strings.clone(string(v_hot.(json.Object)["id"].(json.String)))
	defer delete(id_hot)

	r_oneday := run_command(Memory_Write{
		op = "add", target = "recall", kind = "fact",
		text = "Single-day burst recall entry must not qualify for L0 promotion",
	}, ui)
	if !testing.expectf(t, r_oneday.ok, "add oneday recall: %s", r_oneday.error) do return
	v_oneday, _ := jg.parse_string(r_oneday.data, .JSON, true, context.temp_allocator)
	id_oneday := strings.clone(string(v_oneday.(json.Object)["id"].(json.String)))
	defer delete(id_oneday)

	r_twohits := run_command(Memory_Write{
		op = "add", target = "recall", kind = "lesson",
		text = "Only two hits across two days must not qualify yet",
	}, ui)
	if !testing.expectf(t, r_twohits.ok, "add twohits recall: %s", r_twohits.error) do return
	v_twohits, _ := jg.parse_string(r_twohits.data, .JSON, true, context.temp_allocator)
	id_twohits := strings.clone(string(v_twohits.(json.Object)["id"].(json.String)))
	defer delete(id_twohits)

	r_holdout := run_command(Memory_Write{
		op = "add", target = "recall", kind = "preference",
		text = "Holdout-only recall entry must not qualify for promotion",
	}, ui)
	if !testing.expectf(t, r_holdout.ok, "add holdout recall: %s", r_holdout.error) do return
	v_holdout, _ := jg.parse_string(r_holdout.data, .JSON, true, context.temp_allocator)
	id_holdout := strings.clone(string(v_holdout.(json.Object)["id"].(json.String)))
	defer delete(id_holdout)

	// Fill USER.md >= 75% (cap 1500 -> >= 1125 budget chars): 1 locked oldest + 2 unlocked entries with refs.
	pad380 := strings.repeat("x", 380, context.temp_allocator)
	r_u_lock := run_command(Memory_Write{
		op = "add", target = "user", kind = "preference", locked = true,
		text = fmt.tprintf("Locked user preference %s", pad380),
		refs = "sess_a1b2c3d4e5f60708#1@abcdef",
	}, ui)
	testing.expectf(t, r_u_lock.ok, "add locked user: %s", r_u_lock.error)
	v_ulock, _ := jg.parse_string(r_u_lock.data, .JSON, true, context.temp_allocator)
	id_u_lock := strings.clone(string(v_ulock.(json.Object)["id"].(json.String)))
	defer delete(id_u_lock)
	ledger_set_change_ts_for_test(id_u_lock, now - 40 * 86400)

	r_u_old := run_command(Memory_Write{
		op = "add", target = "user", kind = "preference",
		text = fmt.tprintf("Oldest unlocked user preference %s", pad380),
		refs = "sess_a1b2c3d4e5f60708#2@123456",
	}, ui)
	testing.expectf(t, r_u_old.ok, "add old unlocked user: %s", r_u_old.error)
	v_uold, _ := jg.parse_string(r_u_old.data, .JSON, true, context.temp_allocator)
	id_u_old := strings.clone(string(v_uold.(json.Object)["id"].(json.String)))
	defer delete(id_u_old)
	ledger_set_change_ts_for_test(id_u_old, now - 25 * 86400)

	r_u_new := run_command(Memory_Write{
		op = "add", target = "user", kind = "preference",
		text = fmt.tprintf("Newer unlocked user preference %s", pad380),
	}, ui)
	testing.expectf(t, r_u_new.ok, "add new unlocked user: %s", r_u_new.error)
	v_unew, _ := jg.parse_string(r_u_new.data, .JSON, true, context.temp_allocator)
	id_u_new := strings.clone(string(v_unew.(json.Object)["id"].(json.String)))
	defer delete(id_u_new)
	ledger_set_change_ts_for_test(id_u_new, now - 2 * 86400)

	// 2. Index memory files and test memory_open recording trigger="memory_open" ONLY on authorized Recall opens!
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	// Search for the Recall fact chunk and Loaded USER.md chunk.
	r_s_hot := run_command(Memory_Search{query = "SecretPromptSentinel99", kind = "memory"}, ui)
	if !testing.expectf(t, r_s_hot.ok, "search hot recall: %s", r_s_hot.error) do return
	v_sh, _ := jg.parse_string(r_s_hot.data, .JSON, true, context.temp_allocator)
	sh_hits := v_sh.(json.Object)["hits"].(json.Array)
	if !testing.expect(t, len(sh_hits) > 0, "expected recall search hit") do return
	recall_chunk_id := strings.clone(string(sh_hits[0].(json.Object)["id"].(json.String)))
	defer delete(recall_chunk_id)

	r_s_user := run_command(Memory_Search{query = "Oldest unlocked user preference", kind = "memory"}, ui)
	testing.expectf(t, r_s_user.ok, "search user.md: %s", r_s_user.error)
	v_su, _ := jg.parse_string(r_s_user.data, .JSON, true, context.temp_allocator)
	su_hits := v_su.(json.Object)["hits"].(json.Array)
	testing.expect(t, len(su_hits) > 0, "expected USER.md search hit")
	user_chunk_id := strings.clone(string(su_hits[0].(json.Object)["id"].(json.String)))
	defer delete(user_chunk_id)

	// Failed/non-existent open must NOT log exposure.
	r_open_fail := run_command(Memory_Open{id = "nonexistent_chunk_999"}, ui)
	testing.expect(t, !r_open_fail.ok, "non-existent memory_open must fail")

	// Authorized open of Loaded USER.md must NOT log Recall open exposure.
	r_open_user := run_command(Memory_Open{id = user_chunk_id}, ui)
	testing.expectf(t, r_open_user.ok, "USER.md memory_open failed: %s", r_open_user.error)

	// Authorized open of Recall recall/fact.md MUST log trigger="memory_open" with zero prompt/secret leakage.
	r_open_rec := run_command(Memory_Open{id = recall_chunk_id}, ui)
	testing.expectf(t, r_open_rec.ok, "recall memory_open failed: %s", r_open_rec.error)

	exp_log_raw, exp_ok := os.read_entire_file(exposure_log_path(context.temp_allocator), context.temp_allocator)
	testing.expect(t, exp_ok == nil, "exposure log file must exist after Recall memory_open")
	exp_log_s := string(exp_log_raw)
	testing.expect(t, strings.contains(exp_log_s, fmt.tprintf(`"id":%q`, id_hot)), exp_log_s)
	testing.expect(t, strings.contains(exp_log_s, `"trigger":"memory_open"`), exp_log_s)
	testing.expect(t, !strings.contains(exp_log_s, id_u_old), "Loaded USER.md open must NOT record exposure")
	testing.expect(t, !strings.contains(exp_log_s, "SecretPromptSentinel99"), "exposure log must NEVER contain prompt/entry text")

	// Add 2 more historical exposures for id_hot on earlier days (total >=3 across >=2 distinct days).
	testing.expect(t, exposure_log_record(id_hot, "memory", "", "pi", "", "memory_open", now - 3 * 86400))
	testing.expect(t, exposure_log_record(id_hot, "memory", "", "pi", "", "memory_open", now - 5 * 86400))
	// Single-day burst (4 hits, 1 day) -> must NOT qualify.
	day1_base := (now / 86400) * 86400 + 3600
	for k in 0 ..< 4 {
		testing.expect(t, exposure_log_record(id_oneday, "memory", "", "pi", "", "memory_open", day1_base + i64(k * 60)))
	}
	// Only 2 hits across 2 days -> must NOT qualify.
	testing.expect(t, exposure_log_record(id_twohits, "memory", "", "pi", "", "memory_open", now - 2 * 86400))
	testing.expect(t, exposure_log_record(id_twohits, "memory", "", "pi", "", "memory_open", now - 4 * 86400))
	// 3 holdout-only hits across 3 days -> must NOT qualify.
	testing.expect(t, exposure_log_record(id_holdout, "memory", "", "pi", "", "prompt", now - 1 * 86400, holdout = true))
	testing.expect(t, exposure_log_record(id_holdout, "memory", "", "pi", "", "prompt", now - 2 * 86400, holdout = true))
	testing.expect(t, exposure_log_record(id_holdout, "memory", "", "pi", "", "prompt", now - 3 * 86400, holdout = true))

	// 3. Seed memory-metrics.jsonl with 7d, 30d, and >30d entries for search health telemetry.
	metrics_path := memory_metrics_path(context.temp_allocator)
	os.make_directory_all(fmt.tprintf("%s/metrics", data_root))
	metrics_lines := fmt.tprintf(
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
		now - 1 * 86400,  // 7d search, hit, 12ms
		now - 2 * 86400,  // 7d search, zero, 45ms
		now - 3 * 86400,  // 7d search, hit, 20ms
		now - 4 * 86400,  // 7d search, hit, 100ms
		now - 1 * 86400,  // 7d open found
		now - 2 * 86400,  // 7d open found
		now - 2 * 86400,  // 7d open not-found (excluded from open count)
		now - 15 * 86400, // 30d-only search, zero, 250ms
		now - 15 * 86400, // 30d-only open found
		now - 45 * 86400, // >30d search (excluded!)
	)
	_ = os.write_entire_file(metrics_path, transmute([]u8)metrics_lines)

	// Advance past first-run report-only guard and run with apply_archival=true to confirm
	// promote_to_l0 NEVER auto-promotes!
	testing.expect(t, run_command(Curator_Report{apply_archival = false}, ui).ok)
	r_rep := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r_rep.ok, "curator_report failed: %s", r_rep.error) do return

	v_rep, _ := jg.parse_string(r_rep.data, .JSON, true, context.temp_allocator)
	o_rep := v_rep.(json.Object)

	// 4. Verify promote_to_l0 JSON + never auto-promoted.
	promos := o_rep["promote_to_l0"].(json.Array)
	testing.expect_value(t, len(promos), 1)
	if len(promos) == 1 {
		po := promos[0].(json.Object)
		testing.expect_value(t, string(po["id"].(json.String)), id_hot)
		testing.expect_value(t, string(po["suggested_to"].(json.String)), "memory")
		testing.expect(t, int(po["hits"].(json.Integer)) >= 3, "hits >= 3")
		testing.expect(t, int(po["open_hits"].(json.Integer)) >= 3, "open_hits >= 3")
		testing.expect(t, int(po["distinct_days"].(json.Integer)) >= 2, "distinct_days >= 2")
	}
	// Never auto-promoted: id_hot still in recall/fact.md and NOT in MEMORY.md!
	fact_after, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/recall/fact.md", notes))
	testing.expect(t, strings.contains(fact_after, id_hot), "promote_to_l0 must NEVER auto-promote out of recall/")
	mem_after, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/MEMORY.md", notes))
	testing.expect(t, !strings.contains(mem_after, id_hot), "promote_to_l0 must NEVER auto-insert into MEMORY.md")

	// 5. Verify loaded_health JSON + oldest unlocked ordering (locked excluded) + no "unused" claim.
	lh := o_rep["loaded_health"].(json.Object)
	lu := lh["user"].(json.Object)
	testing.expect_value(t, bool(lu["at_warn"].(json.Boolean)), true)
	testing.expect_value(t, int(lu["cap"].(json.Integer)), MEMORY_USER_CAP)
	testing.expect_value(t, int(lu["entry_count"].(json.Integer)), 3)
	testing.expect_value(t, int(lu["unlocked_count"].(json.Integer)), 2)
	oldest := lu["oldest_unlocked"].(json.Array)
	testing.expect_value(t, len(oldest), 2)
	if len(oldest) == 2 {
		testing.expect_value(t, string(oldest[0].(json.Object)["id"].(json.String)), id_u_old)
		testing.expect_value(t, string(oldest[1].(json.Object)["id"].(json.String)), id_u_new)
	}

	// 6. Verify search_health JSON (7d: 4 searches, 1 zero_hit, 2 opens, p95=100ms; 30d: 5 searches, 2 zero_hits, 3 opens, p95=250ms).
	sh := o_rep["search_health"].(json.Object)
	w7 := sh["w7"].(json.Object)
	testing.expect_value(t, int(w7["searches"].(json.Integer)), 4)
	testing.expect_value(t, int(w7["zero_hits"].(json.Integer)), 1)
	testing.expect_value(t, int(w7["opens"].(json.Integer)), 2)
	testing.expect_value(t, int(w7["p95_latency_ms"].(json.Integer)), 100)
	w30 := sh["w30"].(json.Object)
	testing.expect_value(t, int(w30["searches"].(json.Integer)), 5)
	testing.expect_value(t, int(w30["zero_hits"].(json.Integer)), 2)
	testing.expect_value(t, int(w30["opens"].(json.Integer)), 3)
	testing.expect_value(t, int(w30["p95_latency_ms"].(json.Integer)), 250)

	// 7. Verify curator-latest.md surfaces all three sections cleanly without claiming Loaded entries are "unused".
	md := string(o_rep["report_md"].(json.String))
	testing.expect(t, strings.contains(md, "## Promote to Loaded (L0) Candidates"), md)
	testing.expect(t, strings.contains(md, id_hot), md)
	testing.expect(t, strings.contains(md, "## Loaded Memory Capacity Health"), md)
	testing.expect(t, strings.contains(md, id_u_old) && !strings.contains(md, id_u_lock), "oldest unlocked listed, locked excluded")
	sh_pos := strings.index(md, "## Search Health Telemetry")
	lh_pos := strings.index(md, "## Loaded Memory Capacity Health")
	testing.expect(t, sh_pos >= 0 && lh_pos > sh_pos, "both search health and loaded health sections present")
	if lh_pos >= 0 {
		lh_rest := md[lh_pos:]
		next_sec := strings.index(lh_rest[1:], "\n## ")
		lh_sec := strings.to_lower(next_sec >= 0 ? lh_rest[:next_sec + 1] : lh_rest, context.temp_allocator)
		testing.expect(t, !strings.contains(lh_sec, "unused"), "Loaded capacity health must NOT claim Loaded entries were unused")
	}
	testing.expect(t, strings.contains(md, "p95=100ms"), md)
	latest_disk, latest_err := os.read_entire_file(fmt.tprintf("%s/memory/curator-latest.md", notes), context.temp_allocator)
	testing.expect(t, latest_err == nil && strings.contains(string(latest_disk), "## Search Health Telemetry"), "curator-latest.md persisted")
}

@(test)
curator_pr4_p1_open_isolation_and_per_entry_recall_chunking :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root, err := os.make_directory_temp("", "deckhand-curator-pr4-p1-*", context.temp_allocator)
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
		native_memory_reset()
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
	native_memory_reset()
	atlas_north_star_cache_reset()

	state = State{}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.dial_atlas_memory = .Balanced
	state.settings.dial_atlas_skills = .Balanced

	ui := Caller{kind = .UI}
	now := time.now()._nsec / 1_000_000_000

	// 1. Seed memory/recall/lesson.md with 3 typed entries (A, B, C) in the same file.
	r_a := run_command(Memory_Write{op = "add", target = "recall", kind = "lesson", text = "Entry Alpha UniqueNeedleA111 for single-entry recall chunking"}, ui)
	r_b := run_command(Memory_Write{op = "add", target = "recall", kind = "lesson", text = "Entry Beta SiblingNeedleB222 co-located in recall/lesson.md"}, ui)
	r_c := run_command(Memory_Write{op = "add", target = "recall", kind = "lesson", text = "Entry Gamma SiblingNeedleC333 co-located in recall/lesson.md"}, ui)
	if !testing.expect(t, r_a.ok && r_b.ok && r_c.ok, "seed recall/lesson.md entries A/B/C") do return

	extract_id :: proc(data: string) -> string {
		v, _ := jg.parse_string(data, .JSON, true, context.temp_allocator)
		return strings.clone(string(v.(json.Object)["id"].(json.String)))
	}
	id_a := extract_id(r_a.data); defer delete(id_a)
	id_b := extract_id(r_b.data); defer delete(id_b)
	id_c := extract_id(r_c.data); defer delete(id_c)

	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	// Search for entry A and open its chunk: must return ONLY entry A (NOT co-located B or C!).
	r_sa := run_command(Memory_Search{query = "UniqueNeedleA111", kind = "memory"}, ui)
	if !testing.expectf(t, r_sa.ok, "search A: %s", r_sa.error) do return
	v_sa, _ := jg.parse_string(r_sa.data, .JSON, true, context.temp_allocator)
	hits_a := v_sa.(json.Object)["hits"].(json.Array)
	if !testing.expect(t, len(hits_a) > 0, "expected search hit for A") do return
	chunk_a := strings.clone(string(hits_a[0].(json.Object)["id"].(json.String)))
	defer delete(chunk_a)

	// Open entry A from two distinct sessions today, plus a 3rd open recorded on an earlier day.
	r_oa1 := run_command(Memory_Open{id = chunk_a}, ui)
	testing.expectf(t, r_oa1.ok, "open A #1: %s", r_oa1.error)
	testing.expect(t, strings.contains(r_oa1.data, id_a), "opened chunk must contain A")
	testing.expect(t, !strings.contains(r_oa1.data, id_b) && !strings.contains(r_oa1.data, id_c),
		"per-entry recall chunk must NOT include sibling entries B or C in chunk body")
	// Verify before/after neighbor context still works across adjacent per-entry chunks.
	r_oa_ctx := run_command(Memory_Open{id = chunk_a, after = 1}, ui)
	testing.expect(t, r_oa_ctx.ok && strings.contains(r_oa_ctx.data, id_b), "memory_open after=1 must still reach adjacent entry B")

	// Open A again (today from UI — deduplicated with earlier anonymous UI opens on the same UTC day!)
	// and record 2 distinct earlier-day opens -> 3 deduplicated opens across 3 days for A ONLY.
	testing.expect(t, run_command(Memory_Open{id = chunk_a}, ui).ok)
	testing.expect(t, exposure_log_record(id_a, "memory", "", "pi", "", "memory_open", now - 86400, session_key = "sess-day-yest"))
	testing.expect(t, exposure_log_record(id_a, "memory", "", "pi", "", "memory_open", now - 2 * 86400, session_key = "sess-day-prev"))

	// Check promote_to_l0: ONLY entry A must qualify — NEVER sibling B or C!
	promos := curator_scan_promote_to_l0_candidates(now, context.temp_allocator)
	testing.expect_value(t, len(promos), 1)
	if len(promos) == 1 {
		testing.expect_value(t, promos[0].id, id_a)
	}

	// Verify (entry_id, session_key) per UTC day deduplication in exposure_log_promotion_stats:
	// 5 repeated memory_open calls from the SAME session on day 1 + 1 on day 2 = 2 hits (<3 -> NOT promoted).
	day1 := (now / 86400) * 86400 + 3600
	day2 := day1 - 86400
	for k in 0 ..< 5 {
		testing.expect(t, exposure_log_record(id_b, "memory", "", "pi", "", "memory_open", day1 + i64(k * 10), session_key = "same-sess-spam"))
	}
	testing.expect(t, exposure_log_record(id_b, "memory", "", "pi", "", "memory_open", day2 + 100, session_key = "same-sess-spam"))
	pstats := exposure_log_promotion_stats(60, now, context.temp_allocator)
	testing.expect_value(t, pstats[id_b].hits, 2)
	testing.expect_value(t, pstats[id_b].open_hits, 2)

	// 2. Quarantine/holdout isolation + no decay last_seen refresh from memory_open:
	//    Record a holdout event for session S on entry X (id_c), then memory_open entry X in session S.
	//    exposure_log_attribution_snapshot MUST STILL count session S in holdout (NOT moved to exposed!),
	//    and exposure_log_decay_snapshot MUST NOT refresh last_seen on memory_open.
	sess_s := "holdout-session-S"
	sh_s := exposure_session_hash(sess_s, context.temp_allocator)
	old_hold_ts := now - 10 * 86400
	testing.expect(t, exposure_log_record(id_c, "memory", "", "pi", "", "prompt", old_hold_ts, session_key = sess_s, holdout = true))
	testing.expect(t, exposure_log_record(id_c, "memory", "", "pi", "", "memory_open", now - 60, session_key = sess_s, holdout = false))

	attr, _ := exposure_log_attribution_snapshot(60, now, context.temp_allocator)
	att_c, has_c := attr[id_c]
	testing.expect(t, has_c, "entry C must appear in attribution snapshot")
	testing.expect_value(t, len(att_c.exposed_sessions), 0)
	testing.expect_value(t, len(att_c.holdout_sessions), 1)
	if len(att_c.holdout_sessions) == 1 {
		testing.expect_value(t, att_c.holdout_sessions[0], sh_s)
	}

	_, decay_last := exposure_log_decay_snapshot(context.temp_allocator)
	testing.expect_value(t, decay_last[id_c], old_hold_ts)

	// 3. P2 #3: Legacy no-ledger Loaded entry sorts OLDEST ahead of a recently added ledger entry
	//    even when USER.md's file mtime is bumped to today!
	user_path := fmt.tprintf("%s/memory/USER.md", notes)
	pad500 := strings.repeat("z", 500, context.temp_allocator)
	legacy_id := "mem_1e9ac001"
	_ = os.write_entire_file(user_path, transmute([]u8)fmt.tprintf(
		"- [kind:preference v:1 src:user] Legacy hand-written preference %s <!-- ^%s -->\n",
		pad500, legacy_id,
	))
	r_recent := run_command(Memory_Write{
		op = "add", target = "user", kind = "preference",
		text = fmt.tprintf("Recent ledger-tracked preference %s", pad500),
	}, ui)
	testing.expectf(t, r_recent.ok, "add recent user pref: %s", r_recent.error)
	recent_id := extract_id(r_recent.data); defer delete(recent_id)
	r_recent2 := run_command(Memory_Write{
		op = "add", target = "user", kind = "preference",
		text = "Second recent preference to push USER.md >= 75%%",
	}, ui)
	testing.expectf(t, r_recent2.ok, "add second user pref: %s", r_recent2.error)

	lh := curator_collect_loaded_health(now, context.temp_allocator)
	testing.expect(t, lh.user.at_warn, "USER.md should be >= 75% full")
	testing.expect(t, len(lh.user.oldest_unlocked) >= 2, "expected >= 2 oldest_unlocked entries")
	if len(lh.user.oldest_unlocked) >= 2 {
		testing.expect_value(t, lh.user.oldest_unlocked[0].id, legacy_id)
		testing.expect_value(t, lh.user.oldest_unlocked[1].id, recent_id)
	}

	// 4. P2 #6: search_health window_truncated indicator when rotated memory-metrics.jsonl.1 exists
	//    and earliest retained timestamp is newer than 30d (and/or 7d) cutoff.
	mpath := memory_metrics_path(context.temp_allocator)
	os.make_directory_all(fmt.tprintf("%s/metrics", data_root))
	// Case A: rotated .1 starts at now-10d -> w30.window_truncated=true, w7.window_truncated=false!
	_ = os.write_entire_file(fmt.tprintf("%s.1", mpath), transmute([]u8)fmt.tprintf(
		`{{"ts":%d,"op":"search","hits":1,"zero_hit":false,"latency_ms":10}}` + "\n",
		now - 10 * 86400,
	))
	_ = os.write_entire_file(mpath, transmute([]u8)fmt.tprintf(
		`{{"ts":%d,"op":"search","hits":2,"zero_hit":false,"latency_ms":20}}` + "\n",
		now - 1 * 86400,
	))
	sh_a := curator_collect_search_health(now)
	testing.expect_value(t, sh_a.w30.window_truncated, true)
	testing.expect_value(t, sh_a.w7.window_truncated, false)

	// Case B: rotated .1 starts at now-2d -> BOTH w7 & w30 report window_truncated=true in JSON & markdown!
	_ = os.write_entire_file(fmt.tprintf("%s.1", mpath), transmute([]u8)fmt.tprintf(
		`{{"ts":%d,"op":"search","hits":1,"zero_hit":false,"latency_ms":15}}` + "\n",
		now - 2 * 86400,
	))
	r_sh_rep := run_command(Curator_Report{apply_archival = false}, ui)
	testing.expectf(t, r_sh_rep.ok, "curator_report window_truncated failed: %s", r_sh_rep.error)
	v_sh_rep, _ := jg.parse_string(r_sh_rep.data, .JSON, true, context.temp_allocator)
	sh_obj := v_sh_rep.(json.Object)["search_health"].(json.Object)
	testing.expect_value(t, bool(sh_obj["w7"].(json.Object)["window_truncated"].(json.Boolean)), true)
	testing.expect_value(t, bool(sh_obj["w30"].(json.Object)["window_truncated"].(json.Boolean)), true)
	testing.expect(t, strings.contains(string(v_sh_rep.(json.Object)["report_md"].(json.String)), "[window truncated by log rotation]"), "report_md notes window truncation")
}
