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

	state = State{}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.dial_atlas_memory = .Balanced
	state.settings.dial_atlas_skills = .Balanced

	ui := Caller{kind = .UI}
	real_now := time.now()._nsec / 1_000_000_000

	// 1. Seed Recall entries (unlocked unused, locked unused, unlocked exposed, unlocked recent)
	//    plus Loaded USER.md and MEMORY.md entries (must NEVER be touched by decay).
	r_unused := run_command(Memory_Write{
		op     = "add",
		target = "recall",
		kind   = "fact",
		text   = "Stale recall fact eligible for 60d decay archival",
	}, ui)
	testing.expectf(t, r_unused.ok, "add unused recall: %s", r_unused.error)
	v_unused, _ := jg.parse_string(r_unused.data, allocator = context.temp_allocator)
	id_unused := string(v_unused.(json.Object)["id"].(json.String))

	r_locked := run_command(Memory_Write{
		op     = "add",
		target = "recall",
		kind   = "fact",
		locked = true,
		text   = "Locked recall fact must never decay or be archived",
	}, ui)
	testing.expectf(t, r_locked.ok, "add locked recall: %s", r_locked.error)
	v_locked, _ := jg.parse_string(r_locked.data, allocator = context.temp_allocator)
	id_locked := string(v_locked.(json.Object)["id"].(json.String))

	r_exposed := run_command(Memory_Write{
		op     = "add",
		target = "recall",
		kind   = "lesson",
		text   = "Frequently recalled lesson must not decay",
	}, ui)
	testing.expectf(t, r_exposed.ok, "add exposed recall: %s", r_exposed.error)
	v_exposed, _ := jg.parse_string(r_exposed.data, allocator = context.temp_allocator)
	id_exposed := string(v_exposed.(json.Object)["id"].(json.String))

	r_recent := run_command(Memory_Write{
		op     = "add",
		target = "recall",
		kind   = "preference",
		text   = "Recent recall preference under 60 days old",
	}, ui)
	testing.expectf(t, r_recent.ok, "add recent recall: %s", r_recent.error)
	v_recent, _ := jg.parse_string(r_recent.data, allocator = context.temp_allocator)
	id_recent := string(v_recent.(json.Object)["id"].(json.String))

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

	// Backdate recall/fact.md, recall/lesson.md, USER.md, MEMORY.md to 65 days ago;
	// backdate recall/preference.md to 20 days ago (under 60d threshold).
	set_mtime :: proc(t: ^testing.T, p: string, ts: i64) {
		times := [2]posix.timespec{
			{tv_sec = posix.time_t(ts), tv_nsec = 0},
			{tv_sec = posix.time_t(ts), tv_nsec = 0},
		}
		testing.expectf(t, posix.utimensat(posix.AT_FDCWD, strings.clone_to_cstring(p, context.temp_allocator), &times, {}) == .OK, "utimensat %s", p)
	}
	set_mtime(t, fmt.tprintf("%s/memory/recall/fact.md", notes), real_now - 65 * 86400)
	set_mtime(t, fmt.tprintf("%s/memory/recall/lesson.md", notes), real_now - 65 * 86400)
	set_mtime(t, fmt.tprintf("%s/memory/recall/preference.md", notes), real_now - 20 * 86400)
	set_mtime(t, fmt.tprintf("%s/memory/USER.md", notes), real_now - 80 * 86400)
	set_mtime(t, fmt.tprintf("%s/memory/MEMORY.md", notes), real_now - 80 * 86400)

	// 2. Seed privacy-safe exposures in last 7 days:
	//    id_exposed gets 3 hits (protects it from 60d decay & puts it at #1 in top recalled),
	//    deploy-check skill gets 2 hits -> total 5 hits this week!
	testing.expect(t, exposure_log_record(id_exposed, "memory", "s1", "pi", "/repo/a", "prompt", real_now - 2 * 86400))
	testing.expect(t, exposure_log_record(id_exposed, "memory", "s2", "claude", "/repo/a", "prompt", real_now - 1 * 86400))
	testing.expect(t, exposure_log_record(id_exposed, "memory", "s3", "codex", "/repo/a", "post_tool_error", real_now - 3600))
	testing.expect(t, exposure_log_record("deploy-check", "skill", "s1", "pi", "/repo/a", "prompt", real_now - 3 * 86400))
	testing.expect(t, exposure_log_record("deploy-check", "skill", "s2", "claude", "/repo/a", "pre_tool_use", real_now - 1800))

	// 3. Seed memory-index.db session_stats rows for 7d & 30d North Star metrics:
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

	// 4. Verify Atlas_Overview exposes north_star object with exact 7d stats + decay candidate count!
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
	testing.expect_value(t, int(ns_ov["recall_decay_candidates"].(json.Integer)), 1)

	// 5. First curator run: strictly report-only (even with apply_archival=true)!
	r_first := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r_first.ok, "first curator_report: %s", r_first.error) do return
	v_first, _ := jg.parse_string(r_first.data, .JSON, true, context.temp_allocator)
	o_first := v_first.(json.Object)
	testing.expect_value(t, bool(o_first["first_run_report_only"].(json.Boolean)), true)
	testing.expect_value(t, bool(o_first["applied_archival"].(json.Boolean)), false)

	rd_first := o_first["recall_decay"].(json.Object)
	testing.expect_value(t, int(rd_first["candidates"].(json.Integer)), 1)
	testing.expect_value(t, int(rd_first["archived"].(json.Integer)), 0)

	md_first := string(o_first["report_md"].(json.String))
	testing.expect(t, strings.contains(md_first, "## North Star Metrics (7d & 30d)"), md_first)
	testing.expect(t, strings.contains(md_first, "7d: 4 sessions, 25.0% error streak (>=3), 25.0% identical retry streak (>=3), 1.50 interrupts/session"), md_first)
	testing.expect(t, strings.contains(md_first, "30d: 5 sessions, 40.0% error streak (>=3), 20.0% identical retry streak (>=3), 2.00 interrupts/session"), md_first)
	testing.expect(t, strings.contains(md_first, "Helped 5 times this week"), md_first)
	testing.expect(t, strings.contains(md_first, id_exposed), md_first)
	testing.expect(t, strings.contains(md_first, "deploy-check"), md_first)
	testing.expect(t, strings.contains(md_first, "## Recall Decay Candidates"), md_first)
	testing.expect(t, strings.contains(md_first, id_unused), md_first)
	testing.expect(t, !strings.contains(md_first, id_locked), "locked entry must not be decay candidate")
	testing.expect(t, !strings.contains(md_first, id_recent), "recent entry must not be decay candidate")

	// Verify curator-latest.md was written with the same sections.
	latest_raw, latest_exists, latest_err := memory_read_text_nofollow(fmt.tprintf("%s/memory/curator-latest.md", notes))
	testing.expect(t, latest_err == "" && latest_exists, "curator-latest.md exists")
	testing.expect(t, strings.contains(latest_raw, "## North Star Metrics (7d & 30d)"), "curator-latest.md has North Star section")
	testing.expect(t, strings.contains(latest_raw, "## Recall Decay Candidates"), "curator-latest.md has Recall Decay section")

	// 6. Second curator run with apply_archival=true: archives ONLY id_unused!
	r_second := run_command(Curator_Report{apply_archival = true}, ui)
	if !testing.expectf(t, r_second.ok, "second curator_report: %s", r_second.error) do return
	v_second, _ := jg.parse_string(r_second.data, .JSON, true, context.temp_allocator)
	o_second := v_second.(json.Object)
	testing.expect_value(t, bool(o_second["applied_archival"].(json.Boolean)), true)

	rd_second := o_second["recall_decay"].(json.Object)
	testing.expect_value(t, int(rd_second["candidates"].(json.Integer)), 1)
	testing.expect_value(t, int(rd_second["archived"].(json.Integer)), 1)
	rd_items := rd_second["items"].(json.Array)
	testing.expect_value(t, len(rd_items), 1)
	arch_cid := u64(rd_items[0].(json.Object)["change_id"].(json.Integer))
	testing.expect(t, arch_cid > 0, "archived recall decay must record undoable ledger change_id")

	// Verify on-disk state:
	// - id_unused removed from recall/fact.md and appended to ARCHIVE.md
	// - id_locked still intact in recall/fact.md
	// - id_exposed still in recall/lesson.md
	// - id_recent still in recall/preference.md
	// - USER.md & MEMORY.md untouched
	// - FORGOTTEN.md NOT created/touched (decay archival never permanently bans memory!)
	fact_after, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/recall/fact.md", notes))
	testing.expect(t, !strings.contains(fact_after, id_unused), "decayed entry must be removed from recall/fact.md")
	testing.expect(t, strings.contains(fact_after, id_locked), "locked entry must remain in recall/fact.md")

	arch_after, arch_exists, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/ARCHIVE.md", notes))
	testing.expect(t, arch_exists && strings.contains(arch_after, id_unused), "decayed entry must be archived in ARCHIVE.md")

	_, forgot_exists, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/FORGOTTEN.md", notes))
	testing.expect(t, !forgot_exists, "curator decay archival must NOT write to FORGOTTEN.md")

	lesson_after, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/recall/lesson.md", notes))
	testing.expect(t, strings.contains(lesson_after, id_exposed), "exposed recall entry must remain")
	user_after, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/USER.md", notes))
	testing.expect(t, strings.contains(user_after, "Loaded USER preference"), "USER.md untouched")
	mem_after, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/MEMORY.md", notes))
	testing.expect(t, strings.contains(mem_after, "Loaded MEMORY fact"), "MEMORY.md untouched")

	// 7. 1-click undo via ledger_undo restores id_unused cleanly back into recall/fact.md!
	r_undo := run_command(Ledger_Undo{change_id = arch_cid}, ui)
	testing.expectf(t, r_undo.ok, "ledger_undo failed: %s", r_undo.error)
	fact_restored, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/memory/recall/fact.md", notes))
	testing.expect(t, strings.contains(fact_restored, id_unused), "ledger_undo must restore archived recall entry")
	testing.expect(t, strings.contains(fact_restored, id_locked), "locked entry still intact after undo")
}
