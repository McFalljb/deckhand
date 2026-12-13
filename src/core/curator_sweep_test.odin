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

// Weekly zero-LLM curator sweep (curator_sweep.odin, Self-Improving Harness v3).
// Every fixture is synthetic: no real notes, no real index, no LLM, no pi/claude/codex.

@(private = "file")
CS_HARNESS_ENVS :: [4]string{"CLAUDE_CONFIG_DIR", "PI_CODING_AGENT_DIR", "CODEX_HOME", "COPILOT_HOME"}

@(private = "package")
cs_reset_globals :: proc() {
	context.allocator = runtime.heap_allocator()
	memory_write_set_fail_hook(nil)
	memory_sync_reset()
	atlas_cases_reset_for_test()
	curator_sweep_reset_for_test()
	exposure_log_reset("")
	skills_snapshot_reset_for_test()
	atlas_problems_reset_for_test()
	scope_canonical_project_cache_reset()
	native_memory_reset()
	atlas_north_star_cache_reset()
	pending_proposals_reset_cache_for_test()
}

// Composable LIFO fixture shared by curator_sweep_test and curator_decay_test.
// Acquires tk_atlas_lock, creates realpath temp dirs, isolates harness env vars,
// and resets every curator/atlas/memory global in LIFO order before temp dir removal.
@(private = "package")
cs_env :: proc(t: ^testing.T, label: string) -> IR_Env {
	_ = tk_atlas_lock(t)
	return cs_env_locked(t, label)
}

@(private = "package")
cs_env_locked :: proc(t: ^testing.T, label: string) -> IR_Env {
	context.allocator = runtime.heap_allocator()
	e := ir_env_begin(t, label)
	for k, i in CS_HARNESS_ENVS {
		d := fmt.tprintf("%s/harness-%d", e.root, i)
		os.make_directory_all(d)
		tk_env(t, k, d)
	}
	cs_reset_globals()
	testing.cleanup(t, proc(_: rawptr) {
		context.allocator = runtime.heap_allocator()
		cs_reset_globals()
	}, nil)
	os.make_directory_all(fmt.tprintf("%s/memory/recall", e.notes))
	return e
}

// Explicit mid-test teardown for loop iterations (testing.cleanup still guards fail_now).
@(private = "package")
cs_sub_end :: proc(e: ^IR_Env) {
	context.allocator = runtime.heap_allocator()
	cs_reset_globals()
	ir_env_end(e)
}

@(private = "file")
cs_git_repo :: proc(t: ^testing.T, dir: string) -> string {
	os.make_directory_all(dir)
	_, ok := git_run(dir, "init", "-q")
	testing.expect(t, ok, "git init failed")
	real := fs_real(dir)
	return real != "" ? strings.trim_right(real, "/") : dir
}

@(private = "package")
cs_read :: proc(path: string) -> string {
	b, err := os.read_entire_file_from_path(path, context.temp_allocator)
	return err == nil ? string(b) : ""
}

@(private = "package")
cs_write :: proc(t: ^testing.T, path, body: string) {
	if i := strings.last_index_byte(path, '/'); i > 0 do os.make_directory_all(path[:i])
	testing.expectf(t, os.write_entire_file(path, transmute([]u8)body) == nil, "write %s", path)
}

@(private = "package")
cs_set_mtime :: proc(t: ^testing.T, p: string, ts: i64) {
	times := [2]posix.timespec{
		{tv_sec = posix.time_t(ts), tv_nsec = 0},
		{tv_sec = posix.time_t(ts), tv_nsec = 0},
	}
	testing.expectf(t, posix.utimensat(posix.AT_FDCWD, strings.clone_to_cstring(p, context.temp_allocator), &times, {}) == .OK, "utimensat %s", p)
}

@(private = "file")
cs_run :: proc(t: ^testing.T, now: i64, roots: []string = nil, db_path := "", force := true, learning := true, cancel: ^bool = nil) -> (Curator_Sweep_Result, string) {
	res, err := curator_sweep_run(Curator_Sweep_Opts{
		now_s           = now,
		learning_active = learning,
		force           = force,
		db_path         = db_path,
		scope           = Memory_Scope{all_accounts = true, allow_pi = true},
		retention_days  = 90,
		project_roots   = roots,
		cancel          = cancel,
	})
	if err == "" {
		testing.expect_value(t, curator_sweep_result_check(res, now), "")
		testing.expect_value(t, curator_sweep_store_check(), "")
	}
	return res, err
}

@(private = "file")
cs_pending :: proc(op_or_kind: string) -> (Pending_Proposal, bool) {
	snap, _ := pending_proposals_snapshot(context.temp_allocator)
	for p in snap {
		if p.kind == op_or_kind || (p.kind == "hygiene_cleanup" && p.cleanup_op == op_or_kind) do return p, true
	}
	return {}, false
}

@(private = "file")
cs_case :: proc(case_id: string) -> Atlas_Case {
	c, _, _ := atlas_cases_get(case_id, context.temp_allocator)
	return c
}

@(private = "file")
cs_reload :: proc(t: ^testing.T, case_id: string) -> (Atlas_Case, []Pending_Proposal) {
	pending_proposals_reset_cache_for_test()
	atlas_cases_reset_for_test()
	cards, err := pending_proposals_snapshot(context.temp_allocator)
	testing.expect_value(t, err, "")
	return cs_case(case_id), cards[:]
}

@(private = "package")
cs_obj :: proc(t: ^testing.T, raw: string, max_depth := 0) -> json.Object {
	v: json.Value
	err: json.Error
	if max_depth > 0 {
		v, err = jg.parse_string(raw, .JSON, true, context.temp_allocator, max_depth = max_depth)
	} else {
		v, err = jg.parse_string(raw, .JSON, true, context.temp_allocator)
	}
	testing.expectf(t, err == nil, "invalid JSON: %v (%s)", err, raw)
	o, _ := v.(json.Object)
	return o
}

@(private = "package")
curj_int  :: proc(o: json.Object, k: string) -> int        { if v, ok := o[k].(json.Integer); ok do return int(v); return -1 }
@(private = "package")
curj_bool :: proc(o: json.Object, k: string) -> bool       { if v, ok := o[k].(json.Boolean); ok do return bool(v); return false }
@(private = "package")
cs_f64  :: proc(o: json.Object, k: string) -> f64        { if v, ok := o[k].(json.Float); ok do return f64(v); if v, ok := o[k].(json.Integer); ok do return f64(v); return 0 }
@(private = "package")
curj_arr  :: proc(o: json.Object, k: string) -> json.Array { v, _ := o[k].(json.Array); return v }
@(private = "package")
cs_elem :: proc(a: json.Array, i: int) -> json.Object    { if i < 0 || i >= len(a) do return nil; v, _ := a[i].(json.Object); return v }
@(private = "package")
cs_sub  :: proc(o: json.Object, k: string) -> json.Object { v, _ := o[k].(json.Object); return v }
@(private = "package")
cs_s    :: proc(v: json.Value) -> string                 { s, _ := v.(json.String); return string(s) }

@(private = "file")
cs_intern :: proc(db: ^sq.DB, val: string) -> i64 {
	if val == "" do return 0
	if ins, e := sq.prepare_any(db, "INSERT OR IGNORE INTO tool_strings(val) VALUES (?1)"); e == "" && ins != nil {
		sq.bind_text(ins, 1, val)
		_ = sq.step(ins)
		sq.finalize(ins)
	}
	id: i64 = 0
	if sel, e := sq.prepare(db, "SELECT id FROM tool_strings WHERE val = ?1"); e == "" && sel != nil {
		sq.bind_text(sel, 1, val)
		if sq.step(sel) == sq.ROW do id = sq.column_int64(sel, 0)
		sq.finalize(sel)
	}
	return id
}

@(private = "file")
cs_source :: proc(db: ^sq.DB, path: string, now_s: i64) -> i64 {
	sid := memory_source_id_for_path(path)
	st, err := sq.prepare_any(db, `
		INSERT OR REPLACE INTO sources(
			path, source_id, kind, harness, account_id, account_label,
			project_path, canonical_project, project_root,
			session_id, parent_session_id, subagent_run, is_subagent, tool_calls_ver,
			title, turn_count, chunks_complete, skipped_oversized_lines, episode_summary,
			mtime_ns, size, inode, updated_at
		) VALUES (?1, ?2, 'transcript', 'pi', '', '', '/tmp/cs-repo', '/tmp/cs-repo', '/tmp/cs-repo', ?3, '', '', 0, ?4, 'test', 5, 1, 0, '', ?5, 100, 1, ?5)
	`)
	if err != "" || st == nil do return 0
	defer sq.finalize(st)
	sq.bind_text(st, 1, path)
	sq.bind_int64(st, 2, sid)
	sq.bind_text(st, 3, memory_session_id(path, context.temp_allocator))
	sq.bind_int64(st, 4, i64(TOOL_CALLS_NORMALIZER_VER))
	sq.bind_int64(st, 5, now_s * 1_000_000_000)
	_ = sq.step(st)
	return sid
}

@(private = "file")
cs_call :: proc(db: ^sq.DB, source_id, ts_ms: i64, op_class, err_sig: string, n: int) {
	tool_id := cs_intern(db, "bash")
	op_id := cs_intern(db, op_class)
	err_id := cs_intern(db, err_sig)
	for i in 0 ..< n {
		st, perr := sq.prepare_any(db, `
			INSERT INTO tool_calls(
				source_id, ts_ms, call_id_hash, is_bridge_id, model_id,
				tool_id, op_id, arg_hash, is_error, is_benign_err, err_sig_id,
				duration_ms, dur_reliable, retry_pos, turn_idx, is_polling
			) VALUES (?1, ?2, ?3, 0, 0, ?4, ?5, ?3, ?6, 0, ?7, 10, 1, 0, 0, 0)
		`)
		if perr != "" || st == nil do return
		sq.bind_int64(st, 1, source_id)
		sq.bind_int64(st, 2, ts_ms + i64(i) * 1000)
		sq.bind_int64(st, 3, ts_ms + i64(i) + source_id)
		sq.bind_int64(st, 4, tool_id)
		sq.bind_int64(st, 5, op_id)
		sq.bind_int64(st, 6, err_sig != "" ? 1 : 0)
		sq.bind_int64(st, 7, err_id)
		_ = sq.step(st)
		sq.finalize(st)
	}
}

@(private = "file")
cs_applied_case :: proc(t: ^testing.T, tag, err_sig: string, hits, uses: int, applied_ts: i64, normalizer_ver := 0, source_kind := "tool_problem", counter_query := "") -> string {
	cid := atlas_case_make_id("tool_problem", {tag})
	cq := counter_query != "" ? counter_query : fmt.tprintf("detector=recurring_failure;key=%s", err_sig)
	_, _, uerr := atlas_cases_upsert(Atlas_Case{
		case_id        = cid,
		source_kind    = source_kind,
		severity_tier  = source_kind == "hygiene" ? ATLAS_CASE_TIER_HYGIENE : ATLAS_CASE_TIER_FRICTION,
		status         = "change_ready",
		title          = fmt.tprintf("Case %s", tag),
		target_kind    = "tool",
		target_name    = err_sig,
		counter_query  = cq,
		normalizer_ver = normalizer_ver,
		current_hits   = hits,
		current_uses   = uses,
		current_rate   = uses > 0 ? f64(hits) / f64(uses) : 0,
	}, applied_ts - 86400)
	testing.expect_value(t, uerr, "")
	ok, merr := atlas_cases_mark_applied(cid, 4242, fmt.tprintf("prop_%s", tag), applied_ts)
	testing.expectf(t, ok, "mark_applied %s: %s", tag, merr)
	return cid
}

@(private = "file")
cs_skill :: proc(t: ^testing.T, name, created_by: string, pinned, locked: bool, first_seen: i64) {
	dir := fmt.tprintf("%s/%s", skills_store_dir(), name)
	os.make_directory_all(dir)
	md := fmt.tprintf("---\nname: %s\ndescription: Synthetic %s skill\nversion: 1\ncreated_by: %s\nstatus: active\nlocked: %v\npinned: %v\nusage_count: 0\nlast_used_ts: 0\n---\n\n1. Run `echo ok`.\n", name, name, created_by, locked, pinned)
	cs_write(t, fmt.tprintf("%s/SKILL.md", dir), md)
	skills_record_first_seen(name, first_seen)
}

// 1. Structural invariant self-checks, timer zero-I/O gating, live inventory (+ BOM SKILL.md),
//    worker off-thread execution, 7-day cadence, cancellation, and idempotent re-sweep.
@(test)
curator_sweep_invariants_and_cadence_worker :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_env(t, "cs-cadence")
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())

	// Rule 1 self-check: prove read-only structural invariants reject malformed results, candidates, and groups.
	bad_caught := 0
	if curator_sweep_result_check(Curator_Sweep_Result{ran = false, skipped_reason = "bogus"}, now) != "" do bad_caught += 1
	if curator_sweep_result_check(Curator_Sweep_Result{ran = true, next_due_s = now + CURATOR_SWEEP_INTERVAL_SECS, inventory = {ts = now, skills = 1, agent_skills = 2}}, now) != "" do bad_caught += 1
	if curator_sweep_result_check(Curator_Sweep_Result{ran = true, next_due_s = now + CURATOR_SWEEP_INTERVAL_SECS, inventory = {ts = now}, hygiene_cases = 3, cards_staged = CURATOR_SWEEP_MAX_CARDS + 1}, now) != "" do bad_caught += 1
	bad_cand := Curator_Hygiene_Candidate{
		priority = CURATOR_HYGIENE_PRIO_MIGRATION, case_id = "c1", items = 1,
		proposal = {kind = "hygiene_cleanup", cleanup_op = "migrate_recall", signature = "sig"},
	}
	if curator_hygiene_candidates_check({bad_cand}, first_scan = false) != "" do bad_caught += 1
	e_ok := Ledger_File_Edit{item = {id = "x", path = "/tmp/recall/fact.md"}}
	e_bad := Ledger_File_Edit{item = {id = "x", path = "/tmp/FORGOTTEN.md"}}
	bad_order := [2]Curator_Group{{action = .Archive, edits = {e_ok}, primary = 0}, {action = .Promote, edits = {e_ok}, primary = 0}}
	if curator_cleanup_groups_check("migrate_recall", bad_order[:]) != "" do bad_caught += 1
	if curator_cleanup_groups_check("archive_stale", {{action = .Archive, edits = {e_bad}, primary = 0}}) != "" do bad_caught += 1
	if curator_cleanup_groups_check("archive_stale", {{action = .Archive, edits = {e_ok, e_ok}, primary = 0}}) != "" do bad_caught += 1
	testing.expect_value(t, bad_caught, 7)

	// Zero disk I/O on core-thread check; gated on learning_active and cancellation.
	r0, w0 := atlas_cases_io_counts_for_test()
	curator_sweep_capture_request(now, false)
	testing.expect(t, !curator_sweep_is_pending(), "learning off: no request")
	curator_sweep_capture_request(now, true)
	testing.expect(t, curator_sweep_is_pending(), "due: request recorded")
	r1, w1 := atlas_cases_io_counts_for_test()
	testing.expect_value(t, r1, r0)
	testing.expect_value(t, w1, w0)
	testing.expect_value(t, sync.atomic_load(&curator_sweep_test_worker_runs), 0)

	off, _ := cs_run(t, now, learning = false)
	testing.expect_value(t, off.skipped_reason, "learning_off")
	state.settings.learning_paused = true
	testing.expect(t, !atlas_learning_active(), "paused")
	state.settings.learning_paused = false
	cancelled_flag := true
	canc, cerr := cs_run(t, now, cancel = &cancelled_flag)
	testing.expect_value(t, cerr, "")
	testing.expect_value(t, canc.skipped_reason, "cancelled")

	// Live inventory recomputed every pass + BOM-prefixed SKILL.md parses cleanly.
	bom_md := "\xef\xbb\xbf---\nname: bom-skill\ndescription: Saved by an editor with a BOM\nversion: 1\ncreated_by: user\n---\n\nBody.\n"
	meta, _, fm_ok, fm_err := skill_parse_frontmatter(bom_md)
	testing.expectf(t, fm_ok && meta.name == "bom-skill", "BOM frontmatter: %s", fm_err)
	cs_skill(t, "inv-agent", "agent", false, false, now)
	cs_skill(t, "inv-user", "user", false, false, now)
	cs_write(t, fmt.tprintf("%s/bom-skill/SKILL.md", skills_store_dir()), bom_md)
	pr := run_command(Papercut_Report{target_kind = "tool", target_name = "fd", what_tried = "fd -e md", expected = "matches", actual = "no output"}, ui)
	testing.expectf(t, pr.ok, "papercut: %s", pr.error)

	res, err := cs_run(t, now)
	testing.expect_value(t, err, "")
	testing.expect_value(t, res.inventory.skills, 3)
	testing.expect_value(t, res.inventory.agent_skills, 1)
	testing.expect_value(t, res.inventory.papercuts, 1)
	inv := cs_sub(cs_obj(t, run_command(Atlas_Cases_List{}, ui).data), "curator_inventory")
	testing.expect_value(t, curj_int(inv, "skills"), 3)
	testing.expect_value(t, curj_int(inv, "papercuts"), 1)
	testing.expect_value(t, i64(curj_int(inv, "ts")), now)
	ov := run_command(Atlas_Overview{}, ui)
	testing.expect(t, strings.contains(ov.data, fmt.tprintf(`"curator_inventory":{{"skills":3,"agent_skills":1,"papercuts":1,"ts":%d}}`, now)), ov.data)
	testing.expect(t, strings.contains(ov.data, `"curator_report_md":""`), "no stale report pointer")

	// Idempotent re-sweep on clean state keeps inventory and card counts identical.
	res_idem, err_idem := cs_run(t, now + 8 * 86400, force = false)
	testing.expect_value(t, err_idem, "")
	testing.expect(t, res_idem.ran && !res_idem.first_scan && res_idem.cards_staged == 0 && res_idem.inventory.skills == 3 && res_idem.inventory.papercuts == 1, "idempotent re-sweep")

	// Worker pass runs off the core thread via memory_sync_worker and enforces 7-day cadence.
	atlas_cases_set_last_curator_scan_ts(0)
	home_sess := Open_Session{id = 1, home = true, cwd = env.root}
	append(&home_sess.tabs, Tab{id = 101})
	append(&state.open_sessions, home_sess)
	testing.cleanup(t, proc(_: rawptr) {
		context.allocator = runtime.heap_allocator()
		sync.atomic_store(&atlas_problems_test_enable_worker_refresh, false)
		memory_sync_reset()
		for &osess in state.open_sessions do delete(osess.tabs)
		delete(state.open_sessions)
		state.open_sessions = {}
	}, nil)
	curator_sweep_reset_for_test()
	memory_sync_reset()
	memory_sync_cooldown = 1 * time.Hour
	sync.atomic_store(&atlas_problems_test_enable_worker_refresh, true)
	kicked := memory_sync_kick_if_needed(memory_db_path(context.temp_allocator))
	testing.expect(t, memory_sync_wait_refresh(), "memory_sync_wait_refresh timed out")
	testing.expect(t, kicked, "memory sync started")
	sync.atomic_store(&atlas_problems_test_enable_worker_refresh, false)
	testing.expect_value(t, sync.atomic_load(&curator_sweep_test_worker_runs), 1)
	wt := sync.atomic_load(&curator_sweep_test_worker_thread)
	testing.expect(t, wt != 0 && wt != sync.current_thread_id(), "pass runs off the core thread")
	last, _ := atlas_cases_last_curator_scan_ts_load()
	testing.expect(t, last > 0 && atlas_cases_last_curator_scan_ts_fast() == last, "scan ts persisted and cached")
	curator_sweep_capture_request(last + 6 * 86400, true)
	testing.expect(t, !curator_sweep_is_pending(), "not due within 7 days")
	curator_sweep_capture_request(last + 7 * 86400, true)
	testing.expect(t, curator_sweep_is_pending(), "due after 7 days")

	// Hand-edited markdown with duplicate mem_* IDs must not trigger false invariant failures
	// across migrate_recall, dedup_merge, archive_stale, or keyed_lesson scans under ODIN_TEST.
	{
		dup_env := cs_env_locked(t, "cs-dupid")
		defer cs_sub_end(&dup_env)
		day :: i64(86400)
		fact_p := fmt.tprintf("%s/memory/recall/fact.md", dup_env.notes)
		cs_write(t, fact_p,
			"- [kind:fact v:1 src:agent] Always run the full lint suite before cutting a release build <!-- ^mem_d0000001 -->\n" +
			"- [kind:fact v:1 src:agent] Always run the full lint suite before cutting a release build <!-- ^mem_d0000001 -->\n" +
			"- [kind:fact v:1 src:agent] Always run the full lint suite before cutting a release build <!-- ^mem_d0000001 -->\n")
		cs_set_mtime(t, fact_p, now - 65 * day)
		lesson_p := fmt.tprintf("%s/memory/recall/lesson.md", dup_env.notes)
		cs_write(t, lesson_p,
			"- [kind:lesson v:1 src:agent] When bash:make fails on stale objects, clean first <!-- ^mem_d0000002 -->\n" +
			"- [kind:lesson v:1 src:agent] When bash:make fails on stale objects, rebuild clean <!-- ^mem_d0000002 -->\n")
		cs_set_mtime(t, lesson_p, now - 65 * day)
		testing.expect(t, exposure_log_record("mem_hist0001", "memory", "s0", "pi", "/repo/a", "prompt", now - 65 * day))
		dup_db := fmt.tprintf("%s/index.db", dup_env.root)
		db, oerr := memory_open_db(dup_db)
		if !testing.expectf(t, oerr == "" && db != nil, "open dup db: %s", oerr) do return
		s0 := cs_source(db, "/tmp/cs-dup.jsonl", now)
		cs_call(db, s0, (now - 2 * day) * 1000, "bash:make", "", 2)
		sq.close(db)

		res_dup, err_dup := cs_run(t, now, db_path = dup_db)
		testing.expectf(t, err_dup == "" && res_dup.ran && res_dup.hygiene_cases >= 4, "duplicate mem_* IDs sweep failed: err=%q cases=%d", err_dup, res_dup.hygiene_cases)
	}
}

// 2. Rate-normalised op-scoped verification matrix: all verdict outcomes, Receipts,
//    day-3 baseline freeze, papercut target-only denominator, and no-counter auto-retire.
@(test)
curator_sweep_verification_verdicts_and_baseline_matrix :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_env(t, "cs-verify")
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())
	day :: i64(86400)
	ms :: proc(ts: i64) -> i64 {return ts * 1000}

	db_path := fmt.tprintf("%s/index.db", env.root)
	db, oerr := memory_open_db(db_path)
	if !testing.expectf(t, oerr == "" && db != nil, "memory_open_db: %s", oerr) do return
	s1 := cs_source(db, "/tmp/cs-s1.jsonl", now)
	s2 := cs_source(db, "/tmp/cs-s2.jsonl", now)
	applied_base := now - 3 * day
	Call_Seed :: struct { src, ts: i64, op, sig: string, n: int }
	for sc in ([?]Call_Seed{
		// verified (10/20 -> 0/8)
		{s1, now - 20 * day, "bash:npm test", "err:npm_fail", 10},
		{s2, now - 19 * day, "bash:npm test", "", 10},
		{s1, now - 4 * day, "bash:npm test", "", 8},
		// regressed (5/50 -> 10/20)
		{s1, now - 18 * day, "bash:make", "err:make_fail", 5},
		{s2, now - 18 * day, "bash:make", "", 45},
		{s1, now - 5 * day, "bash:make", "err:make_fail", 10},
		{s2, now - 5 * day, "bash:make", "", 10},
		// unexercised op (10/15 pre; 50 unrelated bash:ls post -> post_uses=0)
		{s1, now - 25 * day, "bash:cargo test", "err:cargo_fail", 10},
		{s2, now - 25 * day, "bash:cargo test", "", 5},
		{s1, now - 6 * day, "bash:ls", "", 25},
		{s2, now - 6 * day, "bash:ls", "", 25},
		// sparse (6 pre, 2 post)
		{s1, now - 20 * day, "bash:sparse", "err:sparse", 6},
		{s1, now - 2 * day, "bash:sparse", "", 2},
		// baseline freeze op (10/20 before day-3 apply)
		{s1, applied_base - 4 * day, "bash:yarn test", "err:yarn_fail", 10},
		{s1, applied_base - 3 * day, "bash:yarn test", "", 10},
	}) {
		cs_call(db, sc.src, ms(sc.ts), sc.op, sc.sig, sc.n)
	}
	// papercut tool/fd: 6 pre-apply uses + 30 post-apply unrelated bash:ls sessions
	pc_applied := now - 15 * day
	pb := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 6 {
		path := fmt.tprintf("/tmp/cs-pc-pre-%d.jsonl", i)
		sid := cs_source(db, path, now)
		ts := pc_applied - 5 * day + i64(i) * 60
		cs_call(db, sid, ms(ts), "bash:fd", "", 2)
		fmt.sbprintf(&pb, "- [date:2026-11-20 ts:%d target:tool/fd session:%s] tried: fd -e md | expected: matches | actual: no output <!-- ^pc_cs%06d -->\n",
			ts, memory_session_id(path, context.temp_allocator), i)
	}
	for i in 0 ..< 30 {
		sid := cs_source(db, fmt.tprintf("/tmp/cs-pc-post-%d.jsonl", i), now)
		cs_call(db, sid, ms(pc_applied + 2 * day + i64(i) * 60), "bash:ls", "", 3)
	}
	sq.close(db)
	cs_write(t, fmt.tprintf("%s/memory/papercuts/tool.md", env.notes), strings.to_string(pb))

	applied := now - 10 * day
	c_schema := cs_applied_case(t, "schema", "err:npm_fail", 10, 100, applied, normalizer_ver = TOOL_CALLS_NORMALIZER_VER - 1)
	c_verified := cs_applied_case(t, "verified", "err:npm_fail", 10, 100, applied)
	c_regressed := cs_applied_case(t, "regressed", "err:make_fail", 5, 100, applied)
	c_unexercised := cs_applied_case(t, "unexercised", "err:cargo_fail", 10, 100, now - 15 * day)
	c_no_op := cs_applied_case(t, "slow", "x", 10, 100, now - 15 * day, counter_query = "detector=slow_op;key=bash:make")
	c_hygiene := cs_applied_case(t, "hygiene", "dedup", 3, 3, applied, source_kind = "hygiene")
	c_young := cs_applied_case(t, "young", "err:yarn_fail", 10, 100, applied_base)
	c_few_wait := cs_applied_case(t, "few-wait", "err:sparse", 10, 100, now - 8 * day)
	c_few_final := cs_applied_case(t, "few-final", "err:sparse", 10, 100, now - 15 * day)
	c_pc := atlas_case_make_id("pc", {"tool", "fd"})
	_, _, uerr := atlas_cases_upsert(Atlas_Case{
		case_id = c_pc, source_kind = "papercut", severity_tier = ATLAS_CASE_TIER_FRICTION, status = "change_ready",
		title = "Papercut: tool/fd", target_kind = "tool", target_name = "fd", counter_query = "papercut/tool:fd",
		normalizer_ver = TOOL_CALLS_NORMALIZER_VER, current_hits = 6, current_uses = 6, current_rate = 6,
	}, pc_applied - day)
	testing.expect_value(t, uerr, "")
	ok_pc, _ := atlas_cases_mark_applied(c_pc, 91, "prop_pc_fd", pc_applied)
	testing.expect(t, ok_pc, "mark_applied papercut")
	c_nocount := "case_corr_00aa11bb22cc"
	_, _, uerr2 := atlas_cases_upsert(Atlas_Case{
		case_id = c_nocount, source_kind = "recurring_correction", severity_tier = 2, status = "observed",
		title = "Repeated correction", target_kind = "user_preference", current_hits = 4, distinct_root_sessions = 4,
		last_seen_ts = pc_applied - day,
	}, pc_applied - day)
	testing.expect_value(t, uerr2, "")
	ok_nc, _ := atlas_cases_mark_applied(c_nocount, 77, "prop_corr", pc_applied)
	testing.expect(t, ok_nc, "mark_applied no-counter")
	testing.expect_value(t, cs_case(c_verified).baseline_uses, 0) // mark_applied never snapshots total-calls denominator

	res, err := cs_run(t, now, db_path = db_path)
	testing.expect_value(t, err, "")
	testing.expect(t, res.ran, "weekly pass ran")

	Expect :: struct {
		cid, status, summary_sub:          string,
		base_h, base_u, post_h, post_u:    int, // -1 = skip check
	}
	cases := [?]Expect{
		{c_schema, "inconclusive", "normalizer", -1, -1, -1, -1},
		{c_verified, "verified", "", 10, 20, 0, 8},
		{c_regressed, "regressed", "", 5, 50, 10, 20},
		{c_unexercised, "inconclusive", "", 10, 15, 0, 0},
		{c_no_op, "inconclusive", "", -1, -1, -1, -1},
		{c_hygiene, "unverifiable", "", -1, -1, -1, -1},
		{c_young, "applied", "", 10, 20, 0, 0},
		{c_few_wait, "applied", "", -1, -1, -1, -1},
		{c_few_final, "inconclusive", "uses", -1, -1, 0, 2},
		{c_pc, "inconclusive", "", 6, 6, 0, 0},
		{c_nocount, "inconclusive", "", -1, -1, -1, -1},
	}
	hit_ver, hit_reg, hit_inc, hit_unv, hit_wait := 0, 0, 0, 0, 0
	for row in cases {
		c := cs_case(row.cid)
		testing.expectf(t, c.status == row.status, "%s: want %s got %s (%s)", row.cid, row.status, c.status, c.verified_summary)
		if row.summary_sub != "" do testing.expect(t, strings.contains(c.verified_summary, row.summary_sub), c.verified_summary)
		if row.base_h >= 0 do testing.expect_value(t, c.baseline_hits, row.base_h)
		if row.base_u >= 0 do testing.expect_value(t, c.baseline_uses, row.base_u)
		if row.post_h >= 0 do testing.expect_value(t, c.post_hits, row.post_h)
		if row.post_u >= 0 do testing.expect_value(t, c.post_uses, row.post_u)
		switch c.status {
		case "verified":     hit_ver += 1
		case "regressed":    hit_reg += 1
		case "inconclusive": hit_inc += 1
		case "unverifiable": hit_unv += 1
		case "applied":      hit_wait += 1
		}
	}
	testing.expect(t, hit_ver == 1 && hit_reg == 1 && hit_inc == 6 && hit_unv == 1 && hit_wait == 2, "all verdict branches hit")
	testing.expect_value(t, res.awaiting, 2)
	r := cs_case(c_regressed)
	testing.expect(t, atlas_case_is_open_status(r.status) && r.applied_change_id == 4242 && r.linked_proposal_id == "prop_regressed", "regressed keeps Undo data")

	// Receipts in Atlas_Cases_List and Atlas_Overview.
	rec := cs_sub(cs_obj(t, run_command(Atlas_Cases_List{}, ui).data), "receipts")
	testing.expect_value(t, curj_int(rec, "verified_count"), 1)
	items := curj_arr(rec, "items")
	testing.expect_value(t, len(items), 1)
	if len(items) == 1 {
		it, _ := items[0].(json.Object)
		testing.expect(t, cs_s(it["case_id"]) == c_verified && curj_int(it, "baseline_hits") == 10 && curj_int(it, "post_uses") == 8, "receipt payload")
	}
	ov := run_command(Atlas_Overview{}, ui)
	testing.expect(t, ov.ok && strings.contains(ov.data, `"receipts":{"window_days":14,"verified_count":1`), ov.data)

	// Day-3 baseline is frozen: more pre-apply rows appearing later never recompute it.
	testing.expect(t, cs_case(c_young).baseline_rate > 0.49 && cs_case(c_young).baseline_rate < 0.51, "baseline rate saved")
	db2, oerr2 := memory_open_db(db_path)
	if !testing.expectf(t, oerr2 == "" && db2 != nil, "reopen: %s", oerr2) do return
	cs_call(db2, s1, ms(applied_base - 2 * day), "bash:yarn test", "err:yarn_fail", 10)
	sq.close(db2)
	_, err2 := cs_run(t, now + 3600, db_path = db_path)
	testing.expect_value(t, err2, "")
	testing.expect(t, cs_case(c_young).baseline_hits == 10 && cs_case(c_young).baseline_uses == 20, "saved baseline stays frozen")

	// No-counter inconclusive stamps dismissal watermark and auto-retires; measured inconclusive never auto-retires.
	nc := cs_case(c_nocount)
	testing.expect(t, nc.dismissed_at_hits == 4 && nc.dismissed_at_sessions == 4, "no-counter watermark")
	m := cs_case(c_unexercised)
	_, _, uerr3 := atlas_cases_upsert(Atlas_Case{case_id = c_unexercised, source_kind = "tool_problem", severity_tier = 2, title = m.title, counter_query = m.counter_query, last_seen_ts = pc_applied - day}, now)
	testing.expect_value(t, uerr3, "")
	_, serr := atlas_cases_sync_from_problems(nil, []Atlas_Problem{}, 100, now + 60, TOOL_CALLS_NORMALIZER_VER)
	testing.expect_value(t, serr, "")
	ret := cs_case(c_nocount)
	testing.expect(t, ret.status == "resolved" && ret.auto_retired_ts == now + 60, "no-counter inconclusive auto-retires")
	testing.expect_value(t, cs_case(c_unexercised).status, "inconclusive")
}

// 3. Case field ownership (verified & investigation records), Receipts >= 5 uses gate,
//    hygiene investigation refusals, and hygiene reopen clearing linked_proposal_id.
@(test)
curator_sweep_case_ownership_receipts_and_hygiene_reopen :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_env(t, "cs-own")
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())

	// Verified papercut survives new observation upsert; Receipts excludes post_uses < 5; CAS refuses stale transitions.
	testing.expect(t, run_command(Papercut_Report{target_kind = "tool", target_name = "fd", what_tried = "fd -e md", expected = "matches", actual = "no output"}, ui).ok)
	testing.expect(t, run_command(Atlas_Cases_List{}, ui).ok)
	cid := atlas_case_make_id("pc", {"tool", "fd"})
	ok_ma, _ := atlas_cases_mark_applied(cid, 77, "prop_pc", now - 10 * 86400)
	testing.expect(t, ok_ma, "mark_applied")
	vok, _ := atlas_cases_record_verification(cs_case(cid), "verified", "verified: rate dropped", 1, 18, 12, 20, now - 3600)
	testing.expect(t, vok, "record_verification")
	testing.expect(t, run_command(Papercut_Report{target_kind = "tool", target_name = "fd", what_tried = "fd -H x", expected = "hidden", actual = "nothing"}, ui).ok)
	testing.expect(t, run_command(Atlas_Cases_List{}, ui).ok)
	c := cs_case(cid)
	testing.expect(t, c.current_hits == 2 && c.status == "verified" && c.last_verdict == "verified" &&
		c.post_hits == 1 && c.post_uses == 18 && c.baseline_hits == 12 && c.baseline_uses == 20 &&
		c.applied_change_id == 77 && c.verified_ts == now - 3600, "verified fields preserved across new observation")

	c0 := cs_applied_case(t, "zero-runs", "err:zero", 10, 100, now - 10 * 86400)
	initial := cs_case(c0)
	_, _ = atlas_cases_record_verification(initial, "verified", "verified", 0, 0, now_override = now - 60)
	rec := cs_sub(cs_obj(t, run_command(Atlas_Cases_List{}, ui).data), "receipts")
	testing.expect_value(t, curj_int(rec, "verified_count"), 1)
	for it in curj_arr(rec, "items") {
		o, _ := it.(json.Object)
		testing.expect(t, curj_int(o, "post_uses") >= 5 && cs_s(o["case_id"]) != c0, "zero-run Case excluded from Receipts")
	}
	wrote, _ := atlas_cases_record_verification(initial, "regressed", "late", 9, 9, now_override = now)
	testing.expect(t, !wrote && cs_case(c0).status == "verified", "CAS rejects late verification")
	_, _, _ = atlas_cases_upsert(Atlas_Case{case_id = c0, source_kind = "tool_problem", title = "obs"}, now,
		transition = Atlas_Case_Transition{to = "observed", from = {"change_ready"}, expect_linked = true, linked_from = "prop_zero-runs"})
	testing.expect(t, cs_case(c0).status == "verified" && cs_case(c0).title == "obs", "CAS refuses mismatched transition while updating observation")

	// Observation upsert never overwrites Investigator-owned fields.
	inv_id := "case_tool_0a0b0c0d0e0f"
	base := Atlas_Case{case_id = inv_id, source_kind = "tool_problem", severity_tier = 2, status = "observed", title = "t", current_hits = 3, current_uses = 9}
	_, _, _ = atlas_cases_upsert(base, now - 100)
	ok_b1, _ := atlas_cases_begin_investigation(inv_id, now - 90)
	ok_e1, _ := atlas_cases_end_investigation(inv_id, "benign", "looks fine", "", "medium", now_override = now - 80)
	ok_b2, _ := atlas_cases_begin_investigation(inv_id, now - 70)
	testing.expect(t, ok_b1 && ok_e1 && ok_b2, "investigation cycle")
	before := cs_case(inv_id)
	obs := base
	obs.current_hits, obs.last_confidence, obs.last_finding_summary = 4, "low", "caller summary"
	obs.last_investigated_ts, obs.investigate_started_ts, obs.pre_investigate_status, obs.detector_noise = 1, 99, "applied", true
	_, _, _ = atlas_cases_upsert(obs, now)
	after := cs_case(inv_id)
	testing.expect(t, after.current_hits == 4 && after.status == "investigating" &&
		after.last_confidence == before.last_confidence && after.last_finding_summary == before.last_finding_summary &&
		after.last_investigated_ts == before.last_investigated_ts && after.investigate_started_ts == before.investigate_started_ts &&
		after.pre_investigate_status == "observed" && !after.detector_noise, "investigation fields owned by begin/end")

	// Hygiene Cases are never auto-investigated (any tier) and refused by on-demand Atlas_Investigate.
	for tier in ([]int{ATLAS_CASE_TIER_BREAKAGE, ATLAS_CASE_TIER_HYGIENE}) {
		hc := Atlas_Case{case_id = "case_hyg_0123456789ab", source_kind = "hygiene", severity_tier = tier, status = "observed", last_seen_ts = 10}
		testing.expectf(t, !atlas_auto_investigate_case_eligible(hc), "hygiene tier %d must not auto-investigate", tier)
	}
	dead_cid := atlas_case_make_id("hygiene", {"archive_stale"})
	_, _, _ = atlas_cases_upsert(Atlas_Case{case_id = dead_cid, source_kind = "hygiene", severity_tier = ATLAS_CASE_TIER_HYGIENE, status = "observed", title = "Dead weight", target_kind = "hygiene", target_name = "archive_stale"})
	ir := run_command(Atlas_Investigate{case_id = dead_cid}, ui)
	testing.expect(t, !ir.ok && ir.error == "hygiene Cases are deterministic; nothing to investigate" && cs_case(dead_cid).status == "observed", ir.error)

	// Hygiene Case reopen matrix: verified / unverifiable / auto-retired resolved / stale change_ready
	// all reopen to `observed` clearing linked_proposal_id (and can then stage cleanly).
	Reopen_Case :: struct {
		status:          string,
		auto_retired_ts: i64,
		linked_id:       string,
	}
	reopen_matrix := [?]Reopen_Case{
		{"verified", 0, "prop_old_ver"},
		{"unverifiable", 0, "prop_old_unv"},
		{"resolved", now - 86400, "prop_old_ret"},
		{"change_ready", 0, "prop_stale_gone"},
	}
	reopened := 0
	for rc, idx in reopen_matrix {
		sub := cs_env_locked(t, fmt.tprintf("cs-reopen-%d", idx))
		defer cs_sub_end(&sub)
		atlas_cases_set_last_curator_scan_ts(now - 30 * 86400)
		cs_skill(t, "idle-reopen", "agent", false, false, now - 90 * 86400)
		// Fill the 2-card cap with unrelated pending hygiene cards so the reopened Case stays `observed`
		// and lets us observe the cleared linked_proposal_id directly before staging.
		for k in 0 ..< CURATOR_SWEEP_MAX_CARDS {
			hold_cid := fmt.tprintf("case_hyg_hold%d0000000", k)
			pid, _, serr := pending_proposals_stage(Pending_Proposal{
				kind = "hygiene_cleanup", case_id = hold_cid, cleanup_op = "archive_stale",
				signature = fmt.tprintf("sig_hold_%d", k), summary = "hold",
			})
			testing.expect_value(t, serr, "")
			_, _, uerr := atlas_cases_upsert(Atlas_Case{
				case_id = hold_cid, source_kind = "hygiene", severity_tier = ATLAS_CASE_TIER_HYGIENE,
				status = "change_ready", title = "hold", target_kind = "hygiene", target_name = "hold",
				linked_proposal_id = pid,
			}, now - 86400)
			testing.expect_value(t, uerr, "")
		}
		_, _, uerr := atlas_cases_upsert(Atlas_Case{
			case_id = dead_cid, source_kind = "hygiene", severity_tier = ATLAS_CASE_TIER_HYGIENE,
			status = rc.status, title = "Dead weight", target_kind = "hygiene", target_name = "archive_stale",
			linked_proposal_id = rc.linked_id, auto_retired_ts = rc.auto_retired_ts,
		}, now - 86400)
		testing.expect_value(t, uerr, "")

		_, err := cs_run(t, now)
		testing.expect_value(t, err, "")
		got := cs_case(dead_cid)
		testing.expectf(t, got.status == "observed" && got.linked_proposal_id == "", "reopen from %s: got status=%s link=%q", rc.status, got.status, got.linked_proposal_id)
		reopened += 1
	}
	testing.expect_value(t, reopened, len(reopen_matrix))
}

// 4. Fix brief approval verification window, stale verification rejection across re-apply
//    (timestamp / change / proposal), mark_applied(0) preservation rules, and leftover dismissal.
@(test)
curator_sweep_reapply_fix_brief_and_leftover_dismissal :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_env(t, "cs-reapply")
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())
	day :: i64(86400)

	// Fix brief approval: 0 commands, no change_id, keeps linked_session, day-3 baseline, day-8 regression.
	db_path := fmt.tprintf("%s/index.db", env.root)
	db, oerr := memory_open_db(db_path)
	if !testing.expectf(t, oerr == "" && db != nil, "memory_open_db: %s", oerr) do return
	s1 := cs_source(db, "/tmp/cs-fb1.jsonl", now)
	cs_call(db, s1, (now - 4 * day) * 1000, "bash:make", "err:make_fail", 5)
	cs_call(db, s1, (now - 3 * day) * 1000, "bash:make", "", 45)
	cs_call(db, s1, (now + 4 * day) * 1000, "bash:make", "err:make_fail", 10)
	cs_call(db, s1, (now + 5 * day) * 1000, "bash:make", "", 10)
	sq.close(db)

	fb_cid := atlas_case_make_id("tool_problem", {"fixbrief"})
	_, _, uerr := atlas_cases_upsert(Atlas_Case{
		case_id = fb_cid, source_kind = "tool_problem", severity_tier = ATLAS_CASE_TIER_FRICTION, status = "observed",
		title = "make fails", target_kind = "tool", target_name = "make", counter_query = "detector=recurring_failure;key=err:make_fail",
		normalizer_ver = TOOL_CALLS_NORMALIZER_VER, current_hits = 5, current_uses = 50, current_rate = 0.1,
	}, now - day)
	testing.expect_value(t, uerr, "")
	_, _, _, _ = atlas_cases_set_linked_session(fb_cid, "sess_0123456789abcdef", "/work/deckhand")
	refs := make([dynamic]string, context.temp_allocator)
	append(&refs, "sess_0123456789abcdef#3")
	pid, _, serr := pending_proposals_stage(Pending_Proposal{
		kind = "fix_brief", case_id = fb_cid, signature = proposal_fix_brief_signature(fb_cid, "tool", "make"),
		summary = "Fix brief for make", fix_target_kind = "tool", fix_target_name = "make", fix_cause = "stale build dir",
		fix_evidence_refs = refs, fix_suggested_data = "clean the build dir first",
	})
	if !testing.expectf(t, serr == "" && pid != "", "stage fix_brief: %s", serr) do return
	ar := run_command(Proposal_Approve{id = pid}, ui)
	if !testing.expectf(t, ar.ok, "approve fix_brief: %s", ar.error) do return
	testing.expect(t, (strings.contains(ar.data, `\"commands_executed\":0`) || strings.contains(ar.data, `"commands_executed":0`)) && !strings.contains(ar.data, "change_id"), ar.data)
	c := cs_case(fb_cid)
	testing.expect(t, c.status == "applied" && c.applied_ts > 0 && c.applied_change_id == 0 && c.linked_proposal_id == pid && c.linked_session_id == "sess_0123456789abcdef", "fix_brief applied state")
	_, err := cs_run(t, c.applied_ts + 3 * day, db_path = db_path)
	testing.expect(t, err == "" && cs_case(fb_cid).status == "applied" && cs_case(fb_cid).baseline_hits == 5 && cs_case(fb_cid).baseline_uses == 50, "day-3 baseline")
	_, err2 := cs_run(t, c.applied_ts + 8 * day, db_path = db_path)
	c8 := cs_case(fb_cid)
	testing.expect(t, err2 == "" && c8.status == "regressed" && atlas_case_is_open_status(c8.status), "day-8 regression reopens")

	// Stale verification after re-apply: changing any of {timestamp, change, proposal} rejects stale writes.
	reapply_checked := 0
	for tag in ([]string{"timestamp", "change", "proposal"}) {
		cid := cs_applied_case(t, tag, "err:x", 5, 100, now - 9 * day)
		a := cs_case(cid)
		ts, change, proposal := a.applied_ts, a.applied_change_id, a.linked_proposal_id
		switch tag {
		case "timestamp": ts += 1
		case "change":    change += 1
		case "proposal":
			wrote, _ := atlas_cases_record_verification(a, "regressed", "reopen", 1, 0, now_override = ts)
			testing.expect(t, wrote, "reopen before brief")
			change, proposal = 0, "prop_brief"
		}
		ok, merr := atlas_cases_mark_applied(cid, change, proposal, ts)
		testing.expectf(t, ok, "re-apply %s: %s", tag, merr)
		b := cs_case(cid)
		saved, berr := atlas_cases_set_baseline(a, 6, 30)
		_, added := atlas_cases_add_fix_occurrences(a, 2)
		wrote, verr := atlas_cases_record_verification(a, "verified", "late", 1, 10, now_override = now, stamp_watermark = true)
		fresh := cs_case(cid)
		testing.expectf(t, !saved && berr == "" && !added && !wrote && verr == "" &&
			fresh.status == "applied" && fresh.baseline_uses == 0 && fresh.post_hits == 0 && fresh.verified_ts == 0 && fresh.dismissed_at_hits == 0,
			"stale writes rejected (%s)", tag)
		linked, _, _, _ := atlas_cases_set_linked_session(cid, "session", "/tmp/session", now - 1)
		saved, _ = atlas_cases_set_baseline(b, 3, 20)
		total, counted := atlas_cases_add_fix_occurrences(b, 1)
		wrote, _ = atlas_cases_record_verification(b, "regressed", "new occurrence", total, 0, now_override = now)
		testing.expect(t, linked && saved && counted && total == 1 && wrote && cs_case(cid).linked_session_id == "session", "current window writes succeed")
		reapply_checked += 1
	}
	testing.expect_value(t, reapply_checked, 3)

	// mark_applied(0) on already-applied real change is a no-op; real change_id restarts; on reopened keeps change_id.
	cid0 := cs_applied_case(t, "ma0", "err:x", 5, 100, now - 3 * day)
	ok_b, _ := atlas_cases_set_baseline(cs_case(cid0), 6, 30)
	testing.expect(t, ok_b, "baseline")
	b0 := cs_case(cid0)
	ok_z, _ := atlas_cases_mark_applied(cid0, 0, "prop_fb")
	c0 := cs_case(cid0)
	testing.expect(t, ok_z && c0.applied_change_id == 4242 && c0.applied_ts == b0.applied_ts && c0.baseline_uses == 30 && c0.linked_proposal_id == b0.linked_proposal_id, "zero keeps active real apply")
	ok_r, _ := atlas_cases_mark_applied(cid0, 99, "prop_real")
	c0r := cs_case(cid0)
	testing.expect(t, ok_r && c0r.applied_change_id == 99 && c0r.baseline_uses == 0 && c0r.applied_ts > b0.applied_ts, "real change restarts window")

	cidr := cs_applied_case(t, "ma0r", "err:y", 5, 100, now - 9 * day)
	initr := cs_case(cidr)
	_, _ = atlas_cases_set_baseline(initr, 6, 30)
	wreg, _ := atlas_cases_record_verification(initr, "regressed", "regressed", 9, 10, now_override = now - day)
	ok_zr, _ := atlas_cases_mark_applied(cidr, 0, "prop_fb", now, stamp_watermark = true)
	cr := cs_case(cidr)
	testing.expect(t, wreg && ok_zr && cr.status == "applied" && cr.applied_change_id == 4242 && cr.applied_ts == now &&
		cr.baseline_uses == 0 && cr.linked_proposal_id == "prop_fb" && cr.dismissed_at_hits > 0, "zero on reopened keeps prior change_id")

	// Leftover card dismissal while a source scan is in flight keeps verification & avoids double-counting roots.
	lcid := "case_corr_00aa11bb22cc"
	obs := Atlas_Case{
		case_id = lcid, source_kind = "recurring_correction", severity_tier = 2, status = "change_ready",
		title = "Repeated correction", target_kind = "user_preference", linked_proposal_id = "prop_corr",
		root_session_keys = make([dynamic]string, context.temp_allocator),
	}
	append(&obs.root_session_keys, "old")
	_, _, _ = atlas_cases_upsert(obs, now - 3 * day)
	ok_lm, _ := atlas_cases_mark_applied(lcid, 0, "prop_corr", now - 2 * day, stamp_watermark = true)
	if !testing.expect(t, ok_lm, "mark_applied leftover") do return
	applied_l := cs_case(lcid)
	append(&obs.root_session_keys, "new1", "new2")
	_, _, _ = atlas_cases_upsert(obs, now - 1, replace_sets = true)
	d_ok, _ := atlas_cases_on_proposal_dismissed(lcid, "prop_corr", now)
	testing.expect(t, d_ok, "dismiss leftover")
	roots := make(map[string]i64, context.temp_allocator)
	roots["new1"], roots["new2"] = now - 1, now - 1
	n := atlas_case_source_new_fix_roots(applied_l, obs.root_session_keys[:], roots)
	total, counted := atlas_cases_add_fix_occurrences(applied_l, n)
	cur := cs_case(lcid)
	testing.expect(t, counted && total == 2 && cur.linked_proposal_id == "prop_corr" && cur.dismissed_at_sessions == 1 &&
		cur.post_hits == 2 && atlas_case_source_new_fix_roots(cur, obs.root_session_keys[:], roots) == 0, "leftover dismissal preserves in-flight counts")
}

// 5. Polarity-safe semantic dedup, lowest-trust & locked survivor rules, survivor-changed fail-closed,
//    ARCHIVE.md / FORGOTTEN.md safety, paired undo, and reload-cap rollover (63 of 70).
@(test)
curator_sweep_dedup_trust_survivor_cap_and_undo :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())

	testing.expect_value(t, semantic_dedup_score("Always run tests before committing changes", "Never run tests before committing changes"), 0.0)

	// (a) Trust rule, locked survivor, polarity guard, ARCHIVE.md, day-8 unverifiable, paired undo.
	{
		env := cs_env(t, "cs-dedup")
		defer cs_sub_end(&env)
		mem := fmt.tprintf("%s/memory", env.notes)
		lesson_path := fmt.tprintf("%s/recall/lesson.md", mem)
		archive_path := fmt.tprintf("%s/ARCHIVE.md", mem)
		forgotten_path := fmt.tprintf("%s/FORGOTTEN.md", mem)
		lesson_raw :=
			"- [kind:lesson v:1 src:agent] Use rg and fd instead of grep and find for repository search <!-- ^mem_aa000001 -->\n" +
			"- [kind:lesson v:1 src:job] Use rg and fd instead of grep and find for repo search <!-- ^mem_aa000002 -->\n" +
			"- [kind:lesson v:1 src:user_approved] Use rg and fd instead of grep or find for repository search <!-- ^mem_aa000003 -->\n" +
			"- [kind:lesson v:1 src:agent] The main session orchestrates and delegates implementation to worker agents <!-- ^mem_bb000001 -->\n" +
			"- [kind:lesson v:1 src:agent] The main session orchestrates and delegates the implementation to worker agents <!-- ^mem_bb000002 -->\n" +
			"- [kind:lesson v:1 src:agent locked] The main session orchestrates and delegates implementation to the worker agents <!-- ^mem_bb000003 -->\n" +
			"- [kind:lesson v:1 src:agent] Always run tests before committing changes <!-- ^mem_cc000001 -->\n" +
			"- [kind:lesson v:1 src:agent] Never run tests before committing changes <!-- ^mem_cc000002 -->\n"
		archive_raw := "- [kind:fact v:1 src:agent] Older archived note (archived 2026-01-01) <!-- ^mem_99000001 -->\n"
		forgotten_raw := "- forgotten: never touch this file\n"
		cs_write(t, lesson_path, lesson_raw)
		cs_write(t, archive_path, archive_raw)
		cs_write(t, forgotten_path, forgotten_raw)

		_, err := cs_run(t, now)
		testing.expect_value(t, err, "")
		p, found := cs_pending("dedup_merge")
		if !testing.expect(t, found, "dedup card staged") do return
		staged := cs_case(p.case_id)
		testing.expect(t, staged.source_kind == "hygiene" && staged.severity_tier == ATLAS_CASE_TIER_HYGIENE && staged.status == "change_ready", "hygiene case staged")
		want := []string{"mem_aa000001", "mem_aa000003", "mem_bb000001", "mem_bb000002"}
		testing.expect_value(t, len(p.cleanup_targets), len(want))
		for id in want do testing.expectf(t, strings.contains(p.cleanup_preview, id), "preview missing %s", id)
		for tg in p.cleanup_targets do testing.expectf(t, !strings.has_prefix(tg, "mem_cc"), "polarity conflict merged: %v", p.cleanup_targets)
		testing.expect(t, strings.contains(p.cleanup_preview, "Keep ^mem_aa000002") && strings.contains(p.cleanup_preview, "Keep ^mem_bb000003"), p.cleanup_preview)

		ar := run_command(Proposal_Approve{id = p.id}, ui)
		if !testing.expectf(t, ar.ok, "approve: %s", ar.error) do return
		after := cs_read(lesson_path)
		testing.expect(t, strings.contains(after, "src:job] Use rg and fd instead of grep and find for repo search <!-- ^mem_aa000002") &&
			strings.contains(after, "src:agent locked] The main session") &&
			strings.contains(after, "mem_cc000001") && strings.contains(after, "mem_cc000002"), after)
		for id in want do testing.expectf(t, !strings.contains(after, id), "%s still in lesson.md", id)
		arch := cs_read(archive_path)
		testing.expect(t, strings.has_prefix(arch, archive_raw) && strings.contains(arch, "^mem_aa000003 --> (superseded by ^mem_aa000002") && strings.contains(arch, "(superseded by ^mem_bb000003"), arch)
		testing.expect_value(t, cs_read(forgotten_path), forgotten_raw)
		testing.expect_value(t, cs_case(p.case_id).status, "applied")

		cs_run(t, now + 8 * 86400)
		testing.expect_value(t, cs_case(p.case_id).status, "unverifiable")

		detail := cs_obj(t, cs_s(cs_obj(t, ar.data)["detail"]))
		cid := u64(max(curj_int(detail, "change_id"), 0))
		ur := run_command(Ledger_Undo{change_id = cid}, ui)
		testing.expectf(t, cid != 0 && ur.ok, "undo: %s", ur.error)
		testing.expect(t, cs_read(lesson_path) == lesson_raw && cs_read(archive_path) == archive_raw && cs_read(forgotten_path) == forgotten_raw, "paired undo exact restore")
	}

	// (b) Survivor edited after staging -> entire group fails closed while sibling group still applies.
	{
		env := cs_env_locked(t, "cs-surv")
		defer cs_sub_end(&env)
		atlas_cases_set_last_curator_scan_ts(now - 30 * 86400)
		lesson_path := fmt.tprintf("%s/memory/recall/lesson.md", env.notes)
		cs_write(t, lesson_path,
			"- [kind:lesson v:1 src:job] Use rg and fd instead of grep and find for repo search <!-- ^mem_aa000002 -->\n" +
			"- [kind:lesson v:1 src:agent] Use rg and fd instead of grep and find for repository search <!-- ^mem_aa000001 -->\n" +
			"- [kind:lesson v:1 src:agent] The main session orchestrates and delegates implementation to worker agents <!-- ^mem_bb000001 -->\n" +
			"- [kind:lesson v:1 src:agent] The main session orchestrates and delegates the implementation to worker agents <!-- ^mem_bb000002 -->\n")
		_, err := cs_run(t, now)
		testing.expect_value(t, err, "")
		p, found := cs_pending("dedup_merge")
		if !testing.expect(t, found, "dedup card staged") do return
		raw, _ := strings.replace(cs_read(lesson_path), "[kind:lesson v:1 src:job] Use rg and fd instead of grep and find for repo search", "[kind:lesson v:2 src:job] Use git grep inside submodules only", 1, context.temp_allocator)
		cs_write(t, lesson_path, raw)
		ar := run_command(Proposal_Approve{id = p.id}, ui)
		if !testing.expectf(t, ar.ok, "approve: %s", ar.error) do return
		after := cs_read(lesson_path)
		testing.expect(t, strings.contains(after, "mem_aa000001") && (!strings.contains(after, "mem_bb000001") || !strings.contains(after, "mem_bb000002")), after)
		sk := curj_arr(cs_obj(t, cs_s(cs_obj(t, ar.data)["detail"])), "skipped")
		reported := false
		for x in sk do if strings.contains(cs_s(x), "mem_aa000001") do reported = true
		testing.expect(t, reported, "skip names duplicate whose survivor changed")
	}

	// (c) Reload cap rollover: 70 duplicate groups -> capped at 63 targets / 127 items ("63 of 70").
	{
		env := cs_env_locked(t, "cs-capsz")
		defer cs_sub_end(&env)
		atlas_cases_set_last_curator_scan_ts(now - 30 * 86400)
		word :: proc(i, j: int) -> string {
			letters, vowels := "bcdfghjklmnpqrstvwxz", "aeiou"
			b := strings.builder_make(context.temp_allocator)
			x := u32(i * 7919 + j * 104729 + 17)
			for _ in 0 ..< 4 {
				x = x * 1103515245 + 12345
				strings.write_byte(&b, letters[(x >> 16) % 20])
				strings.write_byte(&b, vowels[(x >> 8) % 5])
			}
			return strings.to_string(b)
		}
		b := strings.builder_make(context.temp_allocator)
		for g in 0 ..< 70 {
			w0, w1, w2, w3 := word(g, 0), word(g, 1), word(g, 2), word(g, 3)
			fmt.sbprintf(&b, "- [kind:fact v:1 src:agent] Remember %s %s %s near %s <!-- ^mem_%08x -->\n", w0, w1, w2, w3, 0xc0000000 + g * 2)
			fmt.sbprintf(&b, "- [kind:fact v:1 src:agent] Remember the %s %s %s near %s <!-- ^mem_%08x -->\n", w0, w1, w2, w3, 0xc0000000 + g * 2 + 1)
		}
		cs_write(t, fmt.tprintf("%s/memory/recall/fact.md", env.notes), strings.to_string(b))
		_, err := cs_run(t, now)
		testing.expect_value(t, err, "")
		p, found := cs_pending("dedup_merge")
		testing.expect(t, found && len(p.cleanup_targets) == 63 && len(p.cleanup_items) == 127 &&
			strings.contains(p.summary, "63 of 70") && strings.contains(p.cleanup_preview, "63 of 70"), "dedup reload cap rollover")
	}
}

// 6. Weekly 2-card cap, priority (d)>(a)>(c)>(b), first-scan migration, dead-weight exclusions,
//    AGENTS.md stale-digest fail-closed, and malformed/symlink cleanup refusals.
@(test)
curator_sweep_priority_cap_dead_weight_agents_md_and_refusals :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_env(t, "cs-cap")
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())
	old := now - 90 * 86400

	mem := fmt.tprintf("%s/memory", env.notes)
	cs_write(t, fmt.tprintf("%s/USER.md", mem), "- [kind:preference v:1 src:user] Loaded user preference never flagged <!-- ^mem_a1000001 -->\n")
	cs_write(t, fmt.tprintf("%s/MEMORY.md", mem), "- [kind:fact v:1 src:agent] Loaded memory fact never flagged <!-- ^mem_a2000001 -->\n")
	cs_write(t, fmt.tprintf("%s/recall/lesson.md", mem),
		"- [kind:lesson v:1 src:agent] Prefer the staging cluster for load tests and benchmarks <!-- ^mem_dd000001 -->\n" +
		"- [kind:lesson v:1 src:agent] Prefer the staging cluster for load tests and the benchmarks <!-- ^mem_dd000002 -->\n")
	repo := cs_git_repo(t, fmt.tprintf("%s/repo", env.root))
	cs_write(t, fmt.tprintf("%s/recall/fact.md", mem), fmt.tprintf(
		"- [kind:fact v:1 src:user_approved] Run the core boundary script after editing core packages [scope: projects=%s] <!-- ^mem_ab000001 -->\n" +
		"- [kind:fact v:1 src:user_approved] Regenerate the protocol goldens after changing a command schema [scope: projects=%s] <!-- ^mem_ab000002 -->\n" +
		"- [kind:fact v:1 src:job] Untrusted job draft must never reach AGENTS.md [scope: projects=%s] <!-- ^mem_ab000003 -->\n", repo, repo, repo))
	cs_skill(t, "agent-unused", "agent", false, false, old)
	cs_skill(t, "user-unused", "user", false, false, old)
	cs_skill(t, "agent-pinned", "agent", true, false, old)
	cs_skill(t, "agent-locked", "agent", false, true, old)

	// Pass 1 (first scan): (d) migrate_recall and (a) dedup_merge fill the 2 slots; (c) and (b) stay observed.
	res, err := cs_run(t, now, roots = {repo}, force = false)
	testing.expect(t, err == "" && res.first_scan && res.cards_staged == 2, "first scan stages 2")
	_, has_mig := cs_pending("migrate_recall")
	_, has_dedup := cs_pending("dedup_merge")
	_, has_amd := cs_pending("agents_md_promo")
	_, has_dead := cs_pending("archive_stale")
	testing.expect(t, has_mig && has_dedup && !has_amd && !has_dead, "(d) and (a) win; (c) and (b) overflow")
	dead_cid := atlas_case_make_id("hygiene", {"archive_stale"})
	amd_cid := atlas_case_make_id("hygiene", {"agents_md_promo", repo})
	testing.expect(t, cs_case(dead_cid).status == "observed" && cs_case(amd_cid).status == "observed" && cs_case(dead_cid).severity_tier == ATLAS_CASE_TIER_HYGIENE, "overflow observed")

	// Within 7 days: no-op.
	r_again, _ := cs_run(t, now + 86400, roots = {repo}, force = false)
	testing.expect_value(t, r_again.skipped_reason, "not_due")

	// Dismiss migration while dedup holds 1 slot: pass 2 stages only (c) agents_md_promo, never re-offers migration.
	mig, _ := cs_pending("migrate_recall")
	testing.expect(t, run_command(Proposal_Dismiss{id = mig.id}, ui).ok, "dismiss migration")
	res2, err2 := cs_run(t, now + 8 * 86400, roots = {repo}, force = false)
	testing.expect(t, err2 == "" && !res2.first_scan && res2.cards_staged == 1, "second scan stages 1")
	amd, has_amd2 := cs_pending("agents_md_promo")
	_, has_dead2 := cs_pending("archive_stale")
	_, has_mig2 := cs_pending("migrate_recall")
	if !testing.expect(t, has_amd2 && !has_dead2 && !has_mig2 && amd.case_id == amd_cid, "(c) outranks (b); migration is first-scan only") do return
	testing.expect(t, !strings.contains(amd.promo_diff_preview, "Untrusted job draft") && len(amd.promo_mem_ids) == 2, "untrusted draft excluded from AGENTS.md promo")

	// Stale digest on agents_md_promo approval fails closed without overwriting AGENTS.md.
	agents := fmt.tprintf("%s/AGENTS.md", repo)
	edited := "# Edited by the user after the card was staged\n"
	cs_write(t, agents, edited)
	ar_amd := run_command(Proposal_Approve{id = amd.id}, ui)
	_, still_amd := cs_pending("agents_md_promo")
	testing.expect(t, !ar_amd.ok && strings.contains(ar_amd.error, "digest") && cs_read(agents) == edited && still_amd, "stale digest fails closed")

	// Free slots -> dead-weight checklist flags only agent-unused; never Loaded/user/pinned/locked.
	dd, _ := cs_pending("dedup_merge")
	testing.expect(t, run_command(Proposal_Dismiss{id = dd.id}, ui).ok && run_command(Proposal_Dismiss{id = amd.id}, ui).ok, "dismiss slots")
	_, _ = cs_run(t, now + 16 * 86400, roots = {repo}, force = false)
	dead, has_dead3 := cs_pending("archive_stale")
	if !testing.expect(t, has_dead3, "dead-weight staged") do return
	testing.expect(t, strings.contains(dead.cleanup_preview, "agent-unused"), dead.cleanup_preview)
	for bad in ([]string{"user-unused", "agent-pinned", "agent-locked", "mem_a1000001", "mem_a2000001"}) {
		testing.expectf(t, !strings.contains(dead.cleanup_preview, bad), "%s flagged", bad)
		for tg in dead.cleanup_targets do testing.expectf(t, !strings.contains(tg, bad), "%s targeted", bad)
	}

	// Malformed/unsupported cleanup cards fail closed; non-recall targets (USER.md/FORGOTTEN.md) are skipped; symlinks refused.
	refused := 0
	if !curator_hygiene_cleanup_approve(Pending_Proposal{kind = "hygiene_cleanup", cleanup_op = "archive_stale"}, ui).ok do refused += 1
	bad_items := make([dynamic]string, context.temp_allocator)
	append(&bad_items, "archive:mem_a1000001:1:USER.md")
	if !curator_hygiene_cleanup_approve(Pending_Proposal{kind = "hygiene_cleanup", cleanup_op = "bogus_op", cleanup_items = bad_items}, ui).ok do refused += 1
	if !curator_hygiene_cleanup_approve(Pending_Proposal{kind = "hygiene_cleanup", cleanup_op = "dedup_merge", cleanup_items = bad_items}, ui).ok do refused += 1
	skip_non_recall := curator_hygiene_cleanup_approve(Pending_Proposal{kind = "hygiene_cleanup", cleanup_op = "archive_stale", cleanup_items = bad_items}, ui)
	if skip_non_recall.ok && curj_int(cs_obj(t, skip_non_recall.data), "archived") == 0 && len(curj_arr(cs_obj(t, skip_non_recall.data), "skipped")) == 1 do refused += 1
	// Symlinked recall file must never be followed during scan.
	secret_out := fmt.tprintf("%s/outside.md", env.root)
	cs_write(t, secret_out, "- [kind:project v:1 src:agent] Outside symlink target <!-- ^mem_59000001 -->\n")
	sym_proj := fmt.tprintf("%s/recall/project.md", mem)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(secret_out, context.temp_allocator), strings.clone_to_cstring(sym_proj, context.temp_allocator)) == .OK, "symlink")
	atlas_cases_set_last_curator_scan_ts(0)
	_, serr := cs_run(t, now + 24 * 86400)
	testing.expect_value(t, serr, "")
	if m2, ok_m2 := cs_pending("migrate_recall"); !ok_m2 || !strings.contains(m2.cleanup_preview, "mem_59000001") do refused += 1
	testing.expect_value(t, refused, 5)
}

// 7. Keyed post_tool_error lessons (exact valid index keys only; pending trigger dedup),
//    multi-file migration archive + same-file promote-first order, idempotent retry, and paired undo.
@(test)
curator_sweep_migration_keyed_lessons_multi_file_and_promote_undo :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())

	// (a) Keyed lessons: external pending trigger suppresses duplicate card; once clear, exact valid index key stages in slot 2.
	{
		env := cs_env(t, "cs-mig")
		defer cs_sub_end(&env)
		db_path := fmt.tprintf("%s/index.db", env.root)
		db, oerr := memory_open_db(db_path)
		if !testing.expectf(t, oerr == "" && db != nil, "memory_open_db: %s", oerr) do return
		s1 := cs_source(db, "/tmp/cs-mig.jsonl", now)
		cs_call(db, s1, (now - 86400) * 1000, "bash:git push", "git:non_fast_forward", 3)
		cs_call(db, s1, (now - 86400) * 1000, "bash:ls", "error", 3) // in index, invalid key
		sq.close(db)

		mem := fmt.tprintf("%s/memory", env.notes)
		cs_write(t, fmt.tprintf("%s/recall/lesson.md", mem),
			"- [kind:lesson v:1 src:agent] On git:non_fast_forward pull with rebase before pushing again <!-- ^mem_ef000001 -->\n" +
			"- [kind:lesson v:1 src:agent] When you see error just retry the command quietly <!-- ^mem_ef000002 -->\n" +
			"- [kind:lesson v:1 src:agent] On git:unknown_signature check the remote first <!-- ^mem_ef000003 -->\n")

		// Another Case's pending triggered_lesson holds the trigger: no second card and omitted from migration preview.
		ext_text := "Fetch and rebase onto the remote branch, then push again"
		ext_id, _, serr := pending_proposals_stage(Pending_Proposal{
			kind = "triggered_lesson", case_id = "case_tool_0123456789ab", summary = "Investigator lesson",
			signature = proposal_triggered_lesson_signature("err_sig", "git:non_fast_forward", ext_text),
			trigger_kind = "err_sig", trigger_key = "git:non_fast_forward", mem_text = ext_text, mem_kind = "lesson", mem_target = "recall",
		})
		if !testing.expect_value(t, serr, "") do return
		_, err := cs_run(t, now, db_path = db_path)
		testing.expect_value(t, err, "")
		snap_ext, _ := pending_proposals_snapshot(context.temp_allocator)
		n_tl := 0
		for p in snap_ext do if p.kind == "triggered_lesson" do n_tl += 1
		kl_cid := atlas_case_make_id("hygiene", {"keyed_lesson", "mem_ef000001"})
		mig0, has_mig0 := cs_pending("migrate_recall")
		testing.expect(t, n_tl == 1 && cs_case(kl_cid).status != "change_ready" && has_mig0 && !strings.contains(mig0.cleanup_preview, "keyed lesson"), "pending trigger suppresses duplicate")

		// Dismiss external + migration cards and reset cases store so the next run is a clean first scan:
		// keyed lesson now gets slot 2 alongside migrate_recall.
		testing.expect(t, run_command(Proposal_Dismiss{id = ext_id}, ui).ok && run_command(Proposal_Dismiss{id = mig0.id}, ui).ok)
		_ = os.remove(atlas_cases_path())
		atlas_cases_reset_for_test()
		_, err = cs_run(t, now, db_path = db_path)
		testing.expect_value(t, err, "")
		p, found := cs_pending("migrate_recall")
		tl, has_tl := cs_pending("triggered_lesson")
		if !testing.expect(t, found && has_tl, "migration + keyed lesson staged") do return
		for ci in p.cleanup_items {
			testing.expectf(t, strings.has_prefix(ci, "archive:") || strings.has_prefix(ci, "promote:"), "unexpected item %q", ci)
		}
		testing.expect(t, strings.has_prefix(p.cleanup_preview, "2 to archive, 0 to promote to Loaded") && strings.contains(p.cleanup_preview, "1 keyed lesson offered separately"), p.cleanup_preview)
		testing.expect(t, tl.trigger_kind == "err_sig" && tl.trigger_key == "git:non_fast_forward" && tl.case_id == kl_cid &&
			cs_case(kl_cid).source_kind == "hygiene" && cs_case(kl_cid).status == "change_ready", "keyed lesson hygiene case")
		snap0, _ := pending_proposals_snapshot(context.temp_allocator)
		testing.expect_value(t, len(snap0), 2)

		ar := run_command(Proposal_Approve{id = p.id}, ui)
		testing.expectf(t, ar.ok, "approve migration: %s", ar.error)
		snap1, _ := pending_proposals_snapshot(context.temp_allocator)
		lesson := cs_read(fmt.tprintf("%s/recall/lesson.md", mem))
		testing.expect(t, len(snap1) == 1 && strings.contains(lesson, "mem_ef000001") && !strings.contains(lesson, "mem_ef000002") && !strings.contains(lesson, "mem_ef000003"), lesson)
		cs_run(t, now + 8 * 86400, db_path = db_path)
		_, again := cs_pending("migrate_recall")
		testing.expect(t, !again, "migration is first-scan only")
	}

	// (b) Multi-file archive + same-file promote-first order + edited entry skip + idempotent retry + paired undo.
	{
		env := cs_env_locked(t, "cs-multi")
		defer cs_sub_end(&env)
		mem := fmt.tprintf("%s/memory", env.notes)
		fact_path := fmt.tprintf("%s/recall/fact.md", mem)
		lesson_path := fmt.tprintf("%s/recall/lesson.md", mem)
		project_path := fmt.tprintf("%s/recall/project.md", mem)
		memory_path := fmt.tprintf("%s/MEMORY.md", mem)
		archive_path := fmt.tprintf("%s/ARCHIVE.md", mem)
		cs_write(t, memory_path, "- [kind:fact v:1 src:agent] Loaded memory fact never flagged <!-- ^mem_a2000001 -->\n")
		fact_promote :: "- [kind:fact v:1 src:user] The release train leaves every second Tuesday <!-- ^mem_f5000001 -->\n"
		fact_arch :: "- [kind:fact v:1 src:agent] The staging bucket rotates its keys every quarter <!-- ^mem_f1000001 -->\n" +
			"- [kind:fact v:1 src:agent] Nightly exports land in the cold storage tier <!-- ^mem_f1000002 -->\n"
		project_raw := "- [kind:project v:1 src:agent] The billing service is owned by the payments crew <!-- ^mem_f3000001 -->\n"
		cs_write(t, fact_path, fact_promote + fact_arch)
		cs_write(t, lesson_path, "- [kind:lesson v:1 src:agent] Prefer short feature branches for risky refactors <!-- ^mem_f2000001 -->\n")
		cs_write(t, project_path, project_raw)

		_, err := cs_run(t, now)
		testing.expect_value(t, err, "")
		p, found := cs_pending("migrate_recall")
		if !testing.expect(t, found && len(p.cleanup_targets) == 4 && len(p.cleanup_items) == 5, "migration card staged") do return
		ls := run_command(Proposal_List{}, ui)
		testing.expect(t, ls.ok && strings.contains(ls.data, "promotes 1 note(s) to Loaded (move back to undo)"), ls.data)

		lesson_edited := "- [kind:lesson v:2 src:agent] Prefer short feature branches, and land refactors behind a flag <!-- ^mem_f2000001 -->\n"
		cs_write(t, lesson_path, lesson_edited)

		ar := run_command(Proposal_Approve{id = p.id}, ui)
		if !testing.expectf(t, ar.ok, "approve: %s", ar.error) do return
		detail := cs_obj(t, cs_s(cs_obj(t, ar.data)["detail"]))
		skipped := curj_arr(detail, "skipped")
		testing.expect(t, curj_int(detail, "archived") == 3 && curj_int(detail, "promoted") == 1 &&
			cs_s(detail["promote_undo"]) == "move back to undo" && len(skipped) == 1 &&
			strings.contains(cs_s(skipped[0]), "mem_f2000001"), ar.data)
		testing.expect(t, cs_read(lesson_path) == lesson_edited && strings.contains(cs_read(memory_path), "mem_f5000001") &&
			!strings.contains(cs_read(fact_path), "mem_f1") && !strings.contains(cs_read(project_path), "mem_f3"), "files after approve")
		arch := cs_read(archive_path)
		testing.expect(t, strings.contains(arch, "mem_f1000001") && strings.contains(arch, "mem_f1000002") &&
			strings.contains(arch, "mem_f3000001") && !strings.contains(arch, "mem_f2000001"), arch)

		// Idempotent direct retry: already-archived items count as done, nothing rewritten.
		again := curator_hygiene_cleanup_approve(p, ui)
		ad := cs_obj(t, again.data)
		testing.expect(t, again.ok && curj_int(ad, "archived") == 0 && curj_int(ad, "already_archived") == 3 && cs_read(archive_path) == arch, again.data)

		// Single Ledger_Undo restores archived notes across fact.md + project.md + ARCHIVE.md while keeping promoted note in MEMORY.md.
		cid := u64(max(curj_int(detail, "change_id"), 0))
		ur := run_command(Ledger_Undo{change_id = cid}, ui)
		testing.expectf(t, cid > 0 && ur.ok, "undo: %s", ur.error)
		testing.expect(t, cs_read(fact_path) == fact_arch && cs_read(project_path) == project_raw &&
			cs_read(lesson_path) == lesson_edited && strings.contains(cs_read(memory_path), "mem_f5000001") &&
			!strings.contains(cs_read(archive_path), "mem_f1"), "paired undo preserves promoted note and edited lesson")
	}
}

// 8. Exhaustive edit-history model (Wave 2B #568) + migrate_recall all-skipped histories:
//    independent target edits before approval, with/without an open investigation, stale retries,
//    paired undo, and clean re-staging after undo.
@(test)
curator_sweep_edit_histories :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())
	partial, skipped, reapplied, mig_skipped := 0, 0, 0, 0

	for edits in 0 ..< 4 do for investigate in ([]bool{false, true}) {
		env := cs_env_locked(t, "cs-history")
		defer cs_sub_end(&env)
		path := fmt.tprintf("%s/memory/recall/lesson.md", env.notes)
		archive := fmt.tprintf("%s/memory/ARCHIVE.md", env.notes)
		atlas_cases_set_last_curator_scan_ts(now - 30 * 86400) // skip one-off migration
		keep := "- [kind:lesson v:1 src:job] Use rg and fd instead of grep and find for repo search <!-- ^mem_aa000002 -->\n"
		ids := [2]string{"mem_aa000001", "mem_aa000003"}
		line :: proc(id: string, version: int) -> string {
			return fmt.tprintf("- [kind:lesson v:%d src:agent] Use rg and fd instead of grep and find for repository search <!-- ^%s -->\n", version, id)
		}
		lines := [2]string{line(ids[0], 1), line(ids[1], 1)}
		cs_write(t, path, strings.concatenate({keep, lines[0], lines[1]}, context.temp_allocator))
		old_id, case_id := "", ""
		last_change: u64
		for mask, round in ([2]int{edits, 0}) {
			steps := fmt.tprintf("edits=%02b investigate=%v round=%d", edits, investigate, round)
			_, err := cs_run(t, now + i64(round) * 8 * 86400)
			if !testing.expectf(t, err == "", "stage %v: %s", steps, err) do return
			p, found := cs_pending("dedup_merge")
			if !testing.expectf(t, found && p.id != old_id && len(p.cleanup_targets) == 2, "stage %v: expected fresh two-entry card", steps) do return
			if round == 0 do case_id = p.case_id
			if old_id != "" {
				r := run_command(Proposal_Approve{id = old_id}, ui)
				if !testing.expectf(t, !r.ok && r.error == "proposal id not found", "stale retry %v: %s", steps, r.error) do return
			}
			before, cards := cs_reload(t, case_id)
			if !testing.expectf(t, len(cards) == 1 && cards[0].id == p.id && cards[0].case_id == case_id &&
				before.status == "change_ready" && before.linked_proposal_id == p.id, "stage %s: missing pending backlink", steps) {return}
			if round == 0 && investigate {
				ok, why := atlas_cases_begin_investigation(case_id)
				if !testing.expectf(t, ok, "begin %s: %s", steps, why) do return
				before = cs_case(case_id)
			}

			// Model: only the still-current entries move, in original order.
			remain, moved := keep, 2
			for id, j in ids {
				if mask & (1 << uint(j)) == 0 do continue
				lines[j] = line(id, 2)
				remain = strings.concatenate({remain, lines[j]}, context.temp_allocator)
				moved -= 1
			}
			original := strings.concatenate({keep, lines[0], lines[1]}, context.temp_allocator)
			if mask != 0 do cs_write(t, path, original)
			r := run_command(Proposal_Approve{id = p.id}, ui)
			if !testing.expectf(t, r.ok, "approve %v: %s", steps, r.error) do return
			detail := cs_obj(t, cs_s(cs_obj(t, r.data)["detail"]))
			change := u64(max(curj_int(detail, "change_id"), 0))
			if !testing.expectf(t, curj_int(detail, "archived") == moved && len(curj_arr(detail, "skipped")) == 2 - moved &&
				(change > 0) == (moved > 0), "approve %v: want %d moved, got %s", steps, moved, r.data) {return}
			old_id = p.id
			retry := run_command(Proposal_Approve{id = old_id}, ui)
			if !testing.expectf(t, !retry.ok && retry.error == "proposal id not found", "retry %v: %s", steps, retry.error) do return
			after, remaining := cs_reload(t, case_id)
			testing.expect_value(t, curator_sweep_store_check(), "")
			if !testing.expectf(t, len(remaining) == 0 && cs_read(path) == remain, "approve %v: pending=%d, source=%q", steps, len(remaining), cs_read(path)) do return
			arch := cs_read(archive)
			for id, j in ids {
				want := mask & (1 << uint(j)) == 0 ? 1 : 0
				if !testing.expectf(t, strings.count(arch, id) == want, "approve %v: want %d archived %s, got %q", steps, want, id, arch) do return
			}
			if moved == 0 {
				status := investigate ? "investigating" : "observed"
				if !testing.expectf(t, after.status == status && atlas_case_transition_check(before, after, "") &&
					after.applied_ts == 0 && after.applied_change_id == 0 && arch == "",
					"approve %s: all skipped; expected %s with no link/apply, got %s link=%q", steps, status, after.status, after.linked_proposal_id) {return}
				if investigate {
					ok, why := atlas_cases_end_investigation(case_id, "", "", "", "")
					if !testing.expectf(t, ok && cs_case(case_id).status == "observed", "end %s: %s", steps, why) do return
				}
				skipped += 1
				break
			}
			if !testing.expectf(t, after.status == "applied" && after.linked_proposal_id == p.id && after.applied_change_id == change &&
				change != last_change, "approve %v: expected linked change %d, got %s/%d", steps, change, after.status, after.applied_change_id) {return}
			if moved == 1 do partial += 1
			if last_change != 0 do reapplied += 1
			last_change = change
			u := run_command(Ledger_Undo{change_id = change}, ui)
			_, pending := cs_reload(t, case_id)
			if !testing.expectf(t, u.ok && len(pending) == 0 && cs_read(path) == original && cs_read(archive) == "",
				"undo %s: %s; pending=%d source=%q", steps, u.error, len(pending), cs_read(path)) {return}
		}
	}

	// All-skipped migrate_recall approval (with and without open investigation) reopens to observed with no apply/undo.
	for investigate in ([]bool{false, true}) {
		env := cs_env_locked(t, "cs-allskip")
		defer cs_sub_end(&env)
		lesson_path := fmt.tprintf("%s/memory/recall/lesson.md", env.notes)
		cs_write(t, lesson_path, "- [kind:lesson v:1 src:agent] Prefer short feature branches for risky refactors <!-- ^mem_f4000001 -->\n")
		_, err := cs_run(t, now)
		testing.expect_value(t, err, "")
		p, found := cs_pending("migrate_recall")
		if !testing.expect(t, found, "migration card staged") do return
		if investigate {
			ok, why := atlas_cases_begin_investigation(p.case_id)
			if !testing.expectf(t, ok, "begin: %s", why) do return
		}
		edited := "- [kind:lesson v:2 src:agent] Prefer short feature branches behind a flag <!-- ^mem_f4000001 -->\n"
		cs_write(t, lesson_path, edited)
		ar := run_command(Proposal_Approve{id = p.id}, ui)
		if !testing.expectf(t, ar.ok, "approve: %s", ar.error) do return
		detail := cs_obj(t, cs_s(cs_obj(t, ar.data)["detail"]))
		_, still := cs_pending("migrate_recall")
		testing.expect(t, curj_int(detail, "archived") == 0 && len(curj_arr(detail, "skipped")) == 1 && curj_int(detail, "change_id") <= 0 && !still, ar.data)
		if investigate {
			mid := cs_case(p.case_id)
			testing.expect(t, mid.status == "investigating" && mid.linked_proposal_id == "", "link cleared during investigation")
			ok, why := atlas_cases_end_investigation(p.case_id, "", "", "", "")
			testing.expectf(t, ok, "end: %s", why)
		}
		c := cs_case(p.case_id)
		testing.expect(t, c.status == "observed" && c.linked_proposal_id == "" && c.applied_ts == 0 && c.applied_change_id == 0 && cs_read(lesson_path) == edited, "all-skipped reopened cleanly")
		testing.expect_value(t, curator_sweep_store_check(), "")
		mig_skipped += 1
	}
	testing.expectf(t, partial > 0 && skipped > 0 && reapplied > 0 && mig_skipped == 2, "partial=%d skipped=%d reapplied=%d mig_skipped=%d", partial, skipped, reapplied, mig_skipped)
}

// 9. Retired Deckhand-seeded weekly curator job: disabled once with one notice (never user-authored),
//    and turned off before the due check on the first tick after relaunch.
@(test)
curator_sweep_retires_seeded_job_and_first_tick :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	{
		env := cs_env(t, "cs-job")
		defer cs_sub_end(&env)
		jobs_dir := folder_of(.Jobs)
		if !testing.expect(t, jobs_dir != "", "jobs folder") do return
		os.make_directory_all(jobs_dir)
		note := fmt.tprintf("%s/atlas-weekly-curator.md", jobs_dir)
		mdir := skills_metrics_dir(context.temp_allocator)
		os.make_directory_all(mdir)
		marker := fmt.tprintf("%s/curator-job-seeded", mdir)
		notices := proc() -> int {return len(state.notices.items)}

		changed, rerr := curator_retire_seeded_job()
		testing.expect(t, rerr == "" && !changed && notices() == 0, "absent note")

		user_note := "---\nid: atlas-weekly-curator\nenabled: true\nschedule: \"0 10 * * 1\"\n---\n# Mine\n"
		cs_write(t, note, user_note)
		changed, rerr = curator_retire_seeded_job()
		testing.expect(t, rerr == "" && !changed && cs_read(note) == user_note && notices() == 0, "user note untouched")

		seeded := "---\ntype: job\nupdated_by: deckhand\nid: atlas-weekly-curator\nenabled: true\nschedule: \"0 9 * * 0\"\n---\n# Atlas Weekly Curator\n"
		cs_write(t, note, seeded)
		cs_write(t, marker, "1\n")
		changed, rerr = curator_retire_seeded_job()
		after := cs_read(note)
		testing.expect(t, rerr == "" && changed && strings.contains(after, "\nenabled: false\n") && !strings.contains(after, "enabled: true") &&
			strings.contains(after, "# Atlas Weekly Curator") && notices() == 1 && strings.contains(state.notices.items[0].title, "weekly curator sweep"), after)

		// Re-enabling afterwards is the user's choice: retired once only.
		cs_write(t, note, seeded)
		changed, rerr = curator_retire_seeded_job()
		testing.expect(t, rerr == "" && !changed && cs_read(note) == seeded && notices() == 1, "retired once only")
	}

	when ODIN_TEST {
		env := cs_env_locked(t, "cs-jobtick")
		jobs_reset()
		testing.cleanup(t, proc(_: rawptr) {
			context.allocator = runtime.heap_allocator()
			jobs_reset()
			jobs_rows_free_all()
			delete(state.jobs)
			state.jobs = {}
		}, nil)
		jobs_dir := folder_of(.Jobs)
		if !testing.expect(t, jobs_dir != "", "jobs folder") do return
		os.make_directory_all(jobs_dir)
		mdir := skills_metrics_dir(context.temp_allocator)
		os.make_directory_all(mdir)
		cs_write(t, fmt.tprintf("%s/curator-job-seeded", mdir), "1\n")
		note := fmt.tprintf("%s/atlas-weekly-curator.md", jobs_dir)
		cs_write(t, note, fmt.tprintf("---\ntype: job\nproject: atlas\nsummary: \"Atlas Weekly Curator\"\nupdated_by: deckhand\nid: atlas-weekly-curator\nenabled: true\nschedule: \"0 9 * * 0\"\nfolder: %s/no-such-folder\nfor_project: atlas\naccess: read\nnotify: always\n---\n# Atlas Weekly Curator\n\n## Prompt\nSummarize.\n", env.root))
		row :: proc() -> Job_Row {
			run_command(Jobs_Sync{})
			for j in state.jobs do if j.id == "atlas-weekly-curator" do return j
			return {}
		}
		curator_job_retire_checked = true
		jobs_scan(true)
		jobs_check(1_800_000_000)
		due := row().next_due
		if !testing.expect(t, due > 0, "due time computed") do return
		jobs_reset()
		jobs_scan(true)
		jobs_first_check(due + 1)
		r := row()
		testing.expectf(t, r.last_at == 0 && r.last_status != "folder_missing" && strings.contains(cs_read(note), "\nenabled: false\n"), "retired job ran on first tick: %v", r.last_status)
	}
}

// Real mixed cards (#580), with one item made ineligible after staging. The two
// promotions and the final archive must see each other's edits to fact.md.
@(private = "file")
CS_Mixed :: struct {
	env:                                              IR_Env,
	proposal:                                         Pending_Proposal,
	root, fact, archive, loaded, skill, other, locked: string,
}

@(private = "file")
cs_mixed_locked :: proc(t: ^testing.T, migration: bool) -> (m: CS_Mixed) {
	m.env = cs_env_locked(t, migration ? "cs-mix-mig" : "cs-mix-sk")
	m.root = m.env.data_root
	m.fact = fmt.tprintf("%s/memory/recall/fact.md", m.env.notes)
	m.archive = fmt.tprintf("%s/memory/ARCHIVE.md", m.env.notes)
	m.loaded = fmt.tprintf("%s/memory/MEMORY.md", m.env.notes)
	m.skill = fmt.tprintf("%s/idle-one/SKILL.md", skills_store_dir())
	m.other = fmt.tprintf("%s/idle-two/SKILL.md", skills_store_dir())
	m.locked = fmt.tprintf("%s/idle-locked/SKILL.md", skills_store_dir())
	cs_write(t, m.loaded, "# Loaded\n")
	cs_write(t, m.archive, "# Archive\n")
	archive :: "- [kind:fact v:1 src:agent] Nightly exports land in cold storage <!-- ^mem_a1000001 -->\n"
	body :: archive + "- [kind:fact v:1 src:user] Release trains leave every second Tuesday <!-- ^mem_a1000002 -->\n" +
		"- [kind:fact v:1 src:user] The cafeteria serves soup on Thursdays <!-- ^mem_a1000003 -->\n"
	now := time.time_to_unix(time.now())
	if migration {
		cs_write(t, m.fact, body + "- [kind:fact v:1 src:user] Visitors sign in downstairs <!-- ^mem_a1000004 -->\n")
	} else {
		cs_write(t, m.fact, archive)
		for name in ([]string{"idle-one", "idle-two", "idle-locked"}) do cs_skill(t, name, "agent", false, false, now)
		testing.expect(t, exposure_log_record("mem_hist0001", "memory", "s0", "pi", "/repo/a", "prompt", now))
		now += 90 * 86400
	}
	_, err := cs_run(t, now)
	testing.expect_value(t, err, "")
	m.proposal, _ = cs_pending(migration ? "migrate_recall" : "archive_stale")
	testing.expect_value(t, len(m.proposal.cleanup_items), 4)
	if migration {
		cs_write(t, m.fact, body + "- [kind:fact v:2 src:user] Visitors now sign in upstairs <!-- ^mem_a1000004 -->\n")
	} else {
		cs_skill(t, "idle-locked", "agent", false, true, now)
	}
	return
}

// 10. #580 whole-card ledger admission boundary (24,513 refusal vs 24,511 exact fit)
//     for both mixed migration (2 promotes + 1 archive) and mixed dead-weight (1 archive + 2 skills).
@(test)
curator_sweep_mixed_cleanup_boundary_matrix :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	ui := Caller{kind = .UI}
	checked := 0
	for migration in ([]bool{true, false}) {
		m := cs_mixed_locked(t, migration)
		defer cs_sub_end(&m.env)
		p := m.proposal
		if len(p.cleanup_items) != 4 do return
		paths := []string{m.fact, m.archive, m.loaded, m.skill, m.other, m.locked, pending_proposals_path(), atlas_cases_path()}
		before := make([]string, len(paths), context.temp_allocator)
		for path, i in paths do before[i] = cs_read(path)
		d := Ledger_Data{next_change_id = 1000, entries = make([dynamic]Ledger_Entry, context.temp_allocator), changes = make([dynamic]Ledger_Change, context.temp_allocator)}
		// Leave room for exactly the eligible targets and their baselines:
		// migration adds 3 entries / 9 changes, dead weight 4 / 8.
		for i in 0 ..< (migration ? 509 : 508) {
			append(&d.entries, Ledger_Entry{id = fmt.tprintf("pad%d", i), kind = .Prompt, path = fmt.tprintf("/pad%d", i),
				hash = LEDGER_REMOVED_HASH, status = .Out_Of_Band, pre_oob_status = .Pending, last_oob = "missing",
				snapshot_path = "a.bak", change_id = u64(i + 1)})
		}
		for i in 0 ..< 490 {
			append(&d.changes, Ledger_Change{entry_id = d.entries[i].id, kind = .Prompt, change_id = u64(i + 1),
				linked_change_id = i < (migration ? 81 : 96) ? u64((i ~ 1) + 1) : 0})
		}
		d.changes[489].linked_change_id = 489
		full := ledger_serialize(&d)
		cs_write(t, ledger_file_path(), full)
		ledger_reset(m.root)
		r := run_command(Proposal_Approve{id = p.id}, ui)
		testing.expectf(t, !r.ok && strings.contains(r.error, "capacity"), "expected whole-card refusal (migration=%v): %s %s", migration, r.error, r.data)
		for path, i in paths do testing.expect(t, cs_read(path) == before[i], path)
		testing.expect(t, cs_read(ledger_file_path()) == full && !os.exists(fmt.tprintf("%s/%s", m.root, LEDGER_BACKUPS_DIR)), "zero disk or backup staging on refusal")
		pending, found := cs_pending(p.cleanup_op)
		if !testing.expect(t, found && pending.id == p.id && cs_case(p.case_id).status == "change_ready", "still pending") do return

		d.changes[489].linked_change_id = 0
		cs_write(t, ledger_file_path(), ledger_serialize(&d))
		ledger_reset(m.root)
		r = run_command(Proposal_Approve{id = p.id}, ui)
		if !testing.expectf(t, r.ok, "exact fit (migration=%v): %s", migration, r.error) do return
		body := cs_read(ledger_file_path())
		testing.expect(t, json_shape_ok(body, 24_511) && !json_shape_ok(body, 24_510), "last readable shape")
		detail := cs_obj(t, cs_s(cs_obj(t, r.data)["detail"]))
		testing.expect_value(t, curj_int(detail, "archived"), 1)
		testing.expect_value(t, curj_int(detail, migration ? "promoted" : "skills_archived"), 2)
		testing.expect_value(t, cs_case(p.case_id).applied_change_id, u64(migration ? 1009 : 1004))
		if migration {
			testing.expect_value(t, len(curj_arr(detail, "skipped")), 1)
			testing.expect_value(t, cs_read(m.fact), "- [kind:fact v:2 src:user] Visitors now sign in upstairs <!-- ^mem_a1000004 -->\n")
			for id in ([]string{"mem_a1000002", "mem_a1000003"}) do testing.expect(t, strings.contains(cs_read(m.loaded), id), id)
		} else {
			testing.expect_value(t, cs_read(m.locked), before[5])
		}
		testing.expect_value(t, curator_sweep_store_check(), "")
		checked += 1
	}
	testing.expect_value(t, checked, 2)
}

// 11. #580 mixed dead-weight undo & partial-failure matrix:
//     - Clean: all 3 groups commit and Undo after restart restores all 5 files;
//     - Fail_First_Skill: honest partial error (archived=1, skills_archived=0), 2nd skill skipped, Undo restores;
//     - Fail_Second_Skill_And_Retry: honest partial error (archived=1, skills_archived=1), LIFO defer invalidates
//       skills snapshot immediately, retry finishes remaining skill cleanly, and Undo restores all 5 files.
@(test)
curator_sweep_mixed_cleanup_undo_and_partial_failure_matrix :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	ui := Caller{kind = .UI}
	Mode :: enum {Clean, Fail_First_Skill, Fail_Second_Skill_And_Retry}
	modes_hit := 0

	for mode in Mode {
		m := cs_mixed_locked(t, false)
		defer cs_sub_end(&m.env)
		p := m.proposal
		paths := []string{m.fact, m.archive, m.skill, m.other, m.locked, pending_proposals_path(), atlas_cases_path()}
		before := make([]string, len(paths), context.temp_allocator)
		for path, i in paths do before[i] = cs_read(path)

		switch mode {
		case .Clean:
		case .Fail_First_Skill:
			memory_write_set_fail_hook(proc(path: string) -> bool {
				if !strings.has_suffix(path, "/SKILL.md") do return false
				memory_write_set_fail_hook(nil) // A later skill would succeed; it must not run.
				return true
			})
		case .Fail_Second_Skill_And_Retry:
			// Populate skills snapshot cache before approval so LIFO invalidation is observable.
			_, _ = skills_scan_all(context.temp_allocator)
			memory_write_set_fail_hook(proc(path: string) -> bool {
				if !strings.has_suffix(path, "/idle-two/SKILL.md") do return false
				memory_write_set_fail_hook(nil)
				return true
			})
		}

		r := run_command(Proposal_Approve{id = p.id}, ui)
		memory_write_set_fail_hook(nil)
		switch mode {
		case .Clean:
			if !testing.expectf(t, r.ok, "approve: %s", r.error) do return
			for i in 2 ..< 4 do testing.expect(t, strings.contains(cs_read(paths[i]), "status: archived"), paths[i])
			testing.expect_value(t, cs_case(p.case_id).applied_change_id, u64(4))
			_, pending := cs_pending(p.cleanup_op)
			testing.expect(t, !pending, "card removed")
		case .Fail_First_Skill:
			testing.expectf(t, !r.ok && strings.contains(r.error, "injected") && strings.contains(r.error, "archived=1") &&
				strings.contains(r.error, "skills_archived=0") && strings.contains(r.error, "change_ids=[4]"), "partial: %s %s", r.error, r.data)
			for i in 2 ..< len(paths) do testing.expect(t, cs_read(paths[i]) == before[i], paths[i])
		case .Fail_Second_Skill_And_Retry:
			testing.expectf(t, !r.ok && strings.contains(r.error, "injected") && strings.contains(r.error, "archived=1") &&
				strings.contains(r.error, "skills_archived=1") && strings.contains(r.error, "change_ids=[4,"), "partial2: %s %s", r.error, r.data)
			// LIFO defer must have invalidated the skills snapshot even on failure!
			recs, serr := skills_scan_all(context.temp_allocator)
			testing.expect_value(t, serr, "")
			seen_one_arch, seen_two_act := false, false
			for rec in recs {
				if rec.meta.name == "idle-one" && rec.effective_status == "archived" do seen_one_arch = true
				if rec.meta.name == "idle-two" && rec.effective_status == "active" do seen_two_act = true
			}
			testing.expect(t, seen_one_arch && seen_two_act, "LIFO defer invalidated skills snapshot after partial skill commit")
			testing.expect(t, cs_read(m.other) == before[3] && cs_read(m.locked) == before[4], "uncommitted skills untouched")
			// Retry completes idle-two while counting already-archived recall note cleanly.
			r2 := run_command(Proposal_Approve{id = p.id}, ui)
			if !testing.expectf(t, r2.ok, "retry approve: %s", r2.error) do return
			d2 := cs_obj(t, cs_s(cs_obj(t, r2.data)["detail"]))
			testing.expect(t, curj_int(d2, "archived") == 0 && curj_int(d2, "already_archived") == 1 && curj_int(d2, "skills_archived") == 1, r2.data)
			testing.expect(t, strings.contains(cs_read(m.other), "status: archived"), "idle-two archived on retry")
			_, pending := cs_pending(p.cleanup_op)
			testing.expect(t, !pending, "card removed on retry")
		}

		testing.expect(t, strings.contains(cs_read(m.archive), "mem_a1000001") && cs_read(m.fact) == "", "archive committed")
		ledger_reset(m.root)
		d, ok, err := ledger_parse(cs_read(ledger_file_path()), context.temp_allocator)
		want_groups := mode == .Fail_First_Skill ? 1 : 3
		if !testing.expectf(t, ok && !d.groups_invalid && len(d.groups) == want_groups, "recoverable groups (%v): %s", mode, err) do return
		u := run_command(Ledger_Undo{since_ts = 1}, ui)
		testing.expectf(t, u.ok, "undo (%v): %s", mode, u.error)
		for i in 0 ..< 5 do testing.expect_value(t, cs_read(paths[i]), before[i])
		modes_hit += 1
	}
	testing.expect_value(t, modes_hit, 3)
}
