package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:testing"
import "core:time"
import jg "../jsonguard"
import sq "../sqlite"

// Weekly zero-LLM curator sweep (curator_sweep.odin, Self-Improving Harness v3 PR 6).
// Every fixture is synthetic: no real notes, no real index, no LLM, no pi/claude/codex.

@(private = "file")
cs_old_env: [4]string // heap

@(private = "file")
CS_HARNESS_ENVS :: [4]string{"CLAUDE_CONFIG_DIR", "PI_CODING_AGENT_DIR", "CODEX_HOME", "COPILOT_HOME"}

@(private = "file")
cs_begin :: proc(t: ^testing.T, label: string) -> IR_Env {
	tk_atlas_lock(t) // callers already use the heap allocator
	return cs_begin_locked(t, label)
}

@(private = "file")
cs_begin_locked :: proc(t: ^testing.T, label: string) -> IR_Env {
	e := ir_env_begin(t, label)
	// Resolve /tmp -> /private/tmp so SQLite and O_NOFOLLOW paths open, and isolate harness folders.
	if real := fs_real(e.root); real != "" && real != e.root {
		e.root = strings.clone(strings.trim_right(real, "/"), context.temp_allocator)
		e.notes = fmt.tprintf("%s/notes", e.root)
		e.data_root = fmt.tprintf("%s/data", e.root)
		e.proj_dir = fmt.tprintf("%s/proj", e.root)
		os.set_env("DECKHAND_DATA_DIR", e.data_root)
		home_root = e.data_root
		ledger_reset(e.data_root)
		state.settings.home_dir = e.notes
	}
	for k, i in CS_HARNESS_ENVS {
		cs_old_env[i] = strings.clone(os.get_env(k, context.temp_allocator), runtime.heap_allocator())
		d := fmt.tprintf("%s/harness-%d", e.root, i)
		os.make_directory_all(d)
		os.set_env(k, d)
	}
	atlas_cases_reset_for_test()
	curator_sweep_reset_for_test()
	exposure_log_reset("")
	skills_snapshot_reset_for_test()
	atlas_problems_reset_for_test()
	scope_canonical_project_cache_reset()
	os.make_directory_all(fmt.tprintf("%s/memory/recall", e.notes))
	return e
}

@(private = "file")
cs_end :: proc(e: ^IR_Env) {
	atlas_cases_reset_for_test()
	curator_sweep_reset_for_test()
	exposure_log_reset("")
	skills_snapshot_reset_for_test()
	atlas_problems_reset_for_test()
	scope_canonical_project_cache_reset()
	for k, i in CS_HARNESS_ENVS {
		if cs_old_env[i] != "" do os.set_env(k, cs_old_env[i])
		else do os.unset_env(k)
		delete(cs_old_env[i], runtime.heap_allocator())
		cs_old_env[i] = ""
	}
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

@(private = "file")
cs_read :: proc(path: string) -> string {
	b, err := os.read_entire_file_from_path(path, context.temp_allocator)
	return err == nil ? string(b) : ""
}

@(private = "file")
cs_write :: proc(t: ^testing.T, path, body: string) {
	testing.expectf(t, os.write_entire_file(path, transmute([]u8)body) == nil, "write %s", path)
}

@(private = "file")
cs_run :: proc(now: i64, roots: []string = nil, db_path := "", force := true, learning := true) -> (Curator_Sweep_Result, string) {
	return curator_sweep_run(Curator_Sweep_Opts{
		now_s           = now,
		learning_active = learning,
		force           = force,
		db_path         = db_path,
		scope           = Memory_Scope{all_accounts = true, allow_pi = true},
		retention_days  = 90,
		project_roots   = roots,
	})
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
cs_obj :: proc(t: ^testing.T, raw: string) -> json.Object {
	v, err := jg.parse_string(raw, .JSON, true, context.temp_allocator)
	testing.expectf(t, err == nil, "invalid JSON: %v (%s)", err, raw)
	o, _ := v.(json.Object)
	return o
}

// Non-panicking JSON lookups (a panicking test would skip cs_end).
@(private = "file")
cs_int :: proc(o: json.Object, k: string) -> int {
	if v, ok := o[k].(json.Integer); ok do return int(v)
	return -1
}

@(private = "file")
cs_arr :: proc(o: json.Object, k: string) -> json.Array {
	v, _ := o[k].(json.Array)
	return v
}

@(private = "file")
cs_sub :: proc(o: json.Object, k: string) -> json.Object {
	v, _ := o[k].(json.Object)
	return v
}

@(private = "file")
cs_s :: proc(v: json.Value) -> string {
	s, _ := v.(json.String)
	return string(s)
}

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

// An applied tool_problem Case (its baseline is recomputed op-scoped by the weekly pass).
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

// §5.1 #11: verdicts inside the weekly pass, Receipts, reopen with Undo data, 7–14 day window.
// The counter is op-scoped: uses are runs of the op set that produced the err_sig, never all calls.
@(test)
curator_sweep_rate_normalised_verification_verdicts :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-verify")
	defer cs_end(&env)

	now := time.time_to_unix(time.now())
	day :: i64(86400)
	ms :: proc(ts: i64) -> i64 {return ts * 1000}
	db_path := fmt.tprintf("%s/index.db", env.root)
	db, oerr := memory_open_db(db_path)
	if !testing.expectf(t, oerr == "" && db != nil, "memory_open_db: %s", oerr) do return
	s1 := cs_source(db, "/tmp/cs-s1.jsonl", now)
	s2 := cs_source(db, "/tmp/cs-s2.jsonl", now)
	// verified: pre-apply 10 failures + 10 successes of `npm test` (0.5); post-apply 8 clean runs.
	cs_call(db, s1, ms(now - 20 * day), "bash:npm test", "err:npm_fail", 10)
	cs_call(db, s2, ms(now - 19 * day), "bash:npm test", "", 10)
	cs_call(db, s1, ms(now - 4 * day), "bash:npm test", "", 8)
	// regressed: pre-apply 5 / 50 runs of `make` (0.1); post-apply 10 / 20 (0.5).
	cs_call(db, s1, ms(now - 18 * day), "bash:make", "err:make_fail", 5)
	cs_call(db, s2, ms(now - 18 * day), "bash:make", "", 45)
	cs_call(db, s1, ms(now - 5 * day), "bash:make", "err:make_fail", 10)
	cs_call(db, s2, ms(now - 5 * day), "bash:make", "", 10)
	// unexercised: pre-apply 10 / 15 runs of `cargo test`; after apply the op never runs, but 50
	// unrelated calls do. A total-calls denominator would fake "10 -> 0 (50 runs)".
	cs_call(db, s1, ms(now - 25 * day), "bash:cargo test", "err:cargo_fail", 10)
	cs_call(db, s2, ms(now - 25 * day), "bash:cargo test", "", 5)
	cs_call(db, s1, ms(now - 6 * day), "bash:ls", "", 25)
	cs_call(db, s2, ms(now - 6 * day), "bash:ls", "", 25)
	// sparse: 6 failures before both apply times, 2 runs after.
	cs_call(db, s1, ms(now - 20 * day), "bash:sparse", "err:sparse", 6)
	cs_call(db, s1, ms(now - 2 * day), "bash:sparse", "", 2)
	sq.close(db)

	applied := now - 10 * day
	c_schema := cs_applied_case(t, "schema", "err:npm_fail", 10, 100, applied, normalizer_ver = TOOL_CALLS_NORMALIZER_VER - 1)
	c_verified := cs_applied_case(t, "verified", "err:npm_fail", 10, 100, applied)
	c_regressed := cs_applied_case(t, "regressed", "err:make_fail", 5, 100, applied)
	c_unexercised := cs_applied_case(t, "unexercised", "err:cargo_fail", 10, 100, now - 15 * day)
	c_no_op_measure := cs_applied_case(t, "slow", "x", 10, 100, now - 15 * day, counter_query = "detector=slow_op;key=bash:make")
	c_hygiene := cs_applied_case(t, "hygiene", "dedup", 3, 3, applied, source_kind = "hygiene")
	c_young := cs_applied_case(t, "young", "err:npm_fail", 10, 100, now - 3 * day)
	c_few_wait := cs_applied_case(t, "few-wait", "err:sparse", 10, 100, now - 8 * day)
	c_few_final := cs_applied_case(t, "few-final", "err:sparse", 10, 100, now - 15 * day)
	// mark_applied never snapshots the sync's total-calls denominator as a detector baseline.
	testing.expect_value(t, cs_case(c_verified).baseline_uses, 0)

	res, err := cs_run(now, db_path = db_path)
	testing.expect_value(t, err, "")
	testing.expect(t, res.ran, "weekly pass ran")
	testing.expect_value(t, cs_case(c_schema).status, "inconclusive")
	testing.expect(t, strings.contains(cs_case(c_schema).verified_summary, "normalizer"), cs_case(c_schema).verified_summary)
	v := cs_case(c_verified)
	testing.expect_value(t, v.status, "verified")
	testing.expect_value(t, v.baseline_hits, 10)
	testing.expect_value(t, v.baseline_uses, 20)
	testing.expect_value(t, v.post_hits, 0)
	testing.expect_value(t, v.post_uses, 8)
	r := cs_case(c_regressed)
	testing.expect_value(t, r.status, "regressed")
	testing.expect(t, atlas_case_is_open_status(r.status), "regressed Case reopens")
	testing.expect_value(t, r.applied_change_id, u64(4242))
	testing.expect_value(t, r.linked_proposal_id, "prop_regressed")
	testing.expect_value(t, r.post_hits, 10)
	testing.expect_value(t, r.post_uses, 20)
	u := cs_case(c_unexercised)
	testing.expectf(t, u.status == "inconclusive", "unexercised op must be inconclusive, got %s (%s)", u.status, u.verified_summary)
	testing.expect_value(t, u.post_uses, 0)
	testing.expect_value(t, cs_case(c_no_op_measure).status, "inconclusive")
	testing.expect_value(t, cs_case(c_hygiene).status, "unverifiable")
	testing.expect_value(t, cs_case(c_young).status, "applied") // < 7 days: not evaluated yet
	testing.expect_value(t, cs_case(c_few_wait).status, "applied") // uses < 5 inside the window: wait
	ff := cs_case(c_few_final)
	testing.expect_value(t, ff.status, "inconclusive") // forced by day 14
	testing.expect(t, strings.contains(ff.verified_summary, "uses"), ff.verified_summary)
	testing.expect_value(t, res.awaiting, 2)

	// Receipts (verified in the last 14 days, before -> after) in atlas_cases_list and atlas_overview.
	ui := Caller{kind = .UI}
	lr := run_command(Atlas_Cases_List{}, ui)
	testing.expect(t, lr.ok, lr.error)
	rec := cs_sub(cs_obj(t, lr.data), "receipts")
	testing.expect_value(t, cs_int(rec, "verified_count"), 1)
	items := cs_arr(rec, "items")
	testing.expect_value(t, len(items), 1)
	if len(items) == 1 {
		it, _ := items[0].(json.Object)
		testing.expect_value(t, cs_s(it["case_id"]), c_verified)
		testing.expect_value(t, cs_int(it, "baseline_hits"), 10)
		testing.expect_value(t, cs_int(it, "post_uses"), 8)
	}
	ov := run_command(Atlas_Overview{}, ui)
	testing.expect(t, ov.ok, ov.error)
	testing.expect(t, strings.contains(ov.data, fmt.tprintf(`"receipts":{{"window_days":14,"verified_count":1`)), ov.data)
}

// A verified papercut Case keeps its verification when new papercuts arrive (upsert field ownership),
// and Receipts list only verified Cases with >= 5 measured post-apply uses.
@(test)
curator_sweep_verified_case_survives_new_observations_and_receipts_gate :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-own")
	defer cs_end(&env)
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())

	pr := run_command(Papercut_Report{target_kind = "tool", target_name = "fd", what_tried = "fd -e md", expected = "matches", actual = "no output"}, ui)
	testing.expectf(t, pr.ok, "papercut: %s", pr.error)
	testing.expect(t, run_command(Atlas_Cases_List{}, ui).ok, "ingest")
	cid := atlas_case_make_id("pc", {"tool", "fd"})
	testing.expect(t, cs_case(cid).case_id == cid, "papercut Case created")
	ok, merr := atlas_cases_mark_applied(cid, 77, "prop_pc", now - 10 * 86400)
	testing.expectf(t, ok, "mark_applied: %s", merr)
	vok, verr := atlas_cases_record_verification(cs_case(cid), "verified", "verified: rate dropped", 1, 18, 12, 20, now - 3600)
	testing.expectf(t, vok, "record_verification: %s", verr)

	// One new papercut for the same target: the ingest upserts fresh observations.
	pr2 := run_command(Papercut_Report{target_kind = "tool", target_name = "fd", what_tried = "fd -H x", expected = "hidden files", actual = "still nothing"}, ui)
	testing.expectf(t, pr2.ok, "papercut 2: %s", pr2.error)
	lr := run_command(Atlas_Cases_List{}, ui)
	testing.expect(t, lr.ok, lr.error)
	c := cs_case(cid)
	testing.expect_value(t, c.current_hits, 2) // observation updated
	testing.expect_value(t, c.status, "verified")
	testing.expect_value(t, c.last_verdict, "verified")
	testing.expect_value(t, c.post_hits, 1)
	testing.expect_value(t, c.post_uses, 18)
	testing.expect_value(t, c.baseline_hits, 12)
	testing.expect_value(t, c.baseline_uses, 20)
	testing.expect_value(t, c.applied_change_id, u64(77))
	testing.expect_value(t, c.verified_ts, now - 3600)

	// A "verified" Case without >= 5 measured post-apply uses never reaches Receipts.
	c0 := cs_applied_case(t, "zero-runs", "err:zero", 10, 100, now - 10 * 86400)
	initial := cs_case(c0)
	_, _ = atlas_cases_record_verification(initial, "verified", "verified", 0, 0, now_override = now - 60)
	rec := cs_sub(cs_obj(t, run_command(Atlas_Cases_List{}, ui).data), "receipts")
	items := cs_arr(rec, "items")
	testing.expect_value(t, cs_int(rec, "verified_count"), 1)
	for it in items {
		o, _ := it.(json.Object)
		testing.expectf(t, cs_int(o, "post_uses") >= 5, "receipt with %v runs", o["post_uses"])
		testing.expect(t, cs_s(o["case_id"]) != c0, "zero-run Case listed")
	}

	// Verification and status transitions are compare-and-set: they never overwrite a moved Case.
	wrote, _ := atlas_cases_record_verification(initial, "regressed", "late", 9, 9, now_override = now)
	testing.expect(t, !wrote, "record_verification only writes while the Case is still applied")
	testing.expect_value(t, cs_case(c0).status, "verified")
	_, _, _ = atlas_cases_upsert(Atlas_Case{case_id = c0, source_kind = "tool_problem", title = "obs"}, now,
		transition = Atlas_Case_Transition{to = "observed", from = {"change_ready"}, expect_linked = true, linked_from = "prop_zero-runs"})
	testing.expect_value(t, cs_case(c0).status, "verified")
	testing.expect_value(t, cs_case(c0).title, "obs")
}

// §5.1 #12: polarity-safe dedup over an anonymized fixture, trust rule, ARCHIVE.md, paired undo.
@(test)
curator_sweep_dedup_fixture_trust_archive_and_undo :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-dedup")
	defer cs_end(&env)
	ui := Caller{kind = .UI}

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

	testing.expect_value(t, semantic_dedup_score("Always run tests before committing changes", "Never run tests before committing changes"), 0.0)

	now := time.time_to_unix(time.now())
	res, err := cs_run(now)
	testing.expect_value(t, err, "")
	p, found := cs_pending("dedup_merge")
	if !testing.expectf(t, found, "dedup card staged (staged=%v)", res.staged_case_ids) do return
	testing.expect(t, p.case_id != "", "card is linked to its Hygiene Case")
	staged := cs_case(p.case_id)
	testing.expect_value(t, staged.source_kind, "hygiene")
	testing.expect_value(t, staged.severity_tier, ATLAS_CASE_TIER_HYGIENE)
	testing.expect_value(t, staged.status, "change_ready")
	// Group 1: survivor is the lowest-trust src:job entry; agent + user_approved are retired into it.
	// Group 2: the locked entry survives (never touched); both unlocked variants are retired.
	want := []string{"mem_aa000001", "mem_aa000003", "mem_bb000001", "mem_bb000002"}
	testing.expectf(t, len(p.cleanup_targets) == len(want), "targets %v", p.cleanup_targets)
	for id in want {
		hit := false
		for tg in p.cleanup_targets do if tg == id do hit = true
		testing.expectf(t, hit, "target %s missing from %v", id, p.cleanup_targets)
	}
	for tg in p.cleanup_targets {
		testing.expectf(t, !strings.has_prefix(tg, "mem_cc"), "polarity conflict merged: %v", p.cleanup_targets)
	}
	testing.expect(t, strings.contains(p.cleanup_preview, "Keep ^mem_aa000002"), p.cleanup_preview)
	testing.expect(t, strings.contains(p.cleanup_preview, "Keep ^mem_bb000003"), p.cleanup_preview)
	testing.expect(t, strings.contains(p.cleanup_preview, "Archive ^mem_aa000003"), p.cleanup_preview)

	ar := run_command(Proposal_Approve{id = p.id}, ui)
	if !testing.expectf(t, ar.ok, "approve: %s", ar.error) do return
	after := cs_read(lesson_path)
	testing.expect(t, strings.contains(after, "src:job] Use rg and fd instead of grep and find for repo search <!-- ^mem_aa000002"), after)
	testing.expect(t, strings.contains(after, "src:agent locked] The main session"), after)
	testing.expect(t, strings.contains(after, "mem_cc000001") && strings.contains(after, "mem_cc000002"), after)
	for id in want do testing.expectf(t, !strings.contains(after, id), "%s still in lesson.md", id)
	arch := cs_read(archive_path)
	testing.expect(t, strings.has_prefix(arch, archive_raw), arch)
	testing.expect(t, strings.contains(arch, "^mem_aa000003 --> (superseded by ^mem_aa000002"), arch)
	testing.expect(t, strings.contains(arch, "(superseded by ^mem_bb000003"), arch)
	testing.expect_value(t, cs_read(forgotten_path), forgotten_raw)
	testing.expect_value(t, cs_case(p.case_id).status, "applied")

	// Hygiene Cases verify as `unverifiable` in a later weekly pass.
	cs_run(now + 8 * 86400)
	testing.expect_value(t, cs_case(p.case_id).status, "unverifiable")

	det := cs_obj(t, ar.data)
	detail := cs_obj(t, cs_s(det["detail"]))
	cid := u64(max(cs_int(detail, "change_id"), 0))
	testing.expect(t, cid != 0, "change id")
	ur := run_command(Ledger_Undo{change_id = cid}, ui)
	testing.expectf(t, ur.ok, "undo: %s", ur.error)
	testing.expect_value(t, cs_read(lesson_path), lesson_raw)
	testing.expect_value(t, cs_read(archive_path), archive_raw)
	testing.expect_value(t, cs_read(forgotten_path), forgotten_raw)
}

@(private = "file")
cs_skill :: proc(t: ^testing.T, name, created_by: string, pinned, locked: bool, first_seen: i64) {
	dir := fmt.tprintf("%s/%s", skills_store_dir(), name)
	os.make_directory_all(dir)
	md := fmt.tprintf("---\nname: %s\ndescription: Synthetic %s skill\nversion: 1\ncreated_by: %s\nstatus: active\nlocked: %v\npinned: %v\nusage_count: 0\nlast_used_ts: 0\n---\n\n1. Run `echo ok`.\n", name, name, created_by, locked, pinned)
	cs_write(t, fmt.tprintf("%s/SKILL.md", dir), md)
	skills_record_first_seen(name, first_seen)
}

// Dead weight never flags Loaded entries or user/pinned/locked skills; at most 2 cards; priority
// (d) > (a) > (c) > (b); overflow stays observed; migration appears on the first scan only.
@(test)
curator_sweep_cap_priority_dead_weight_and_first_scan_migration :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-cap")
	defer cs_end(&env)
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
		"- [kind:fact v:1 src:user_approved] Regenerate the protocol goldens after changing a command schema [scope: projects=%s] <!-- ^mem_ab000002 -->\n", repo, repo))

	cs_skill(t, "agent-unused", "agent", false, false, old)
	cs_skill(t, "user-unused", "user", false, false, old)
	cs_skill(t, "agent-pinned", "agent", true, false, old)
	cs_skill(t, "agent-locked", "agent", false, true, old)

	res, err := cs_run(now, roots = {repo}, force = false)
	testing.expect_value(t, err, "")
	testing.expect(t, res.first_scan, "first v3 scan")
	testing.expect_value(t, res.cards_staged, 2)
	_, has_mig := cs_pending("migrate_recall")
	_, has_dedup := cs_pending("dedup_merge")
	_, has_amd := cs_pending("agents_md_promo")
	_, has_dead := cs_pending("archive_stale")
	testing.expect(t, has_mig && has_dedup, "(d) and (a) take the two slots")
	testing.expect(t, !has_amd && !has_dead, "(c) and (b) overflow")
	dead_cid := atlas_case_make_id("hygiene", {"archive_stale"})
	amd_cid := atlas_case_make_id("hygiene", {"agents_md_promo", repo})
	testing.expect_value(t, cs_case(dead_cid).status, "observed")
	testing.expect_value(t, cs_case(amd_cid).status, "observed")
	testing.expect_value(t, cs_case(dead_cid).severity_tier, ATLAS_CASE_TIER_HYGIENE)

	// Within 7 days the pass is a no-op.
	r_again, _ := cs_run(now + 86400, roots = {repo}, force = false)
	testing.expect_value(t, r_again.skipped_reason, "not_due")

	// Dismiss the migration card, keep dedup pending (it holds one slot): the next pass offers (c) only,
	// and never re-offers the one-time migration.
	mig, _ := cs_pending("migrate_recall")
	dr := run_command(Proposal_Dismiss{id = mig.id}, ui)
	testing.expectf(t, dr.ok, "dismiss: %s", dr.error)
	res2, err2 := cs_run(now + 8 * 86400, roots = {repo}, force = false)
	testing.expect_value(t, err2, "")
	testing.expect(t, !res2.first_scan, "second scan")
	testing.expect_value(t, res2.cards_staged, 1)
	amd, has_amd2 := cs_pending("agents_md_promo")
	_, has_dead2 := cs_pending("archive_stale")
	_, has_mig2 := cs_pending("migrate_recall")
	testing.expect(t, has_amd2 && !has_dead2 && !has_mig2, "(c) outranks (b); migration is first-scan only")
	testing.expect_value(t, amd.case_id, amd_cid)

	// Dead-weight checklist: agent-created unused skill only; Loaded/user/pinned/locked never flagged.
	dd, _ := cs_pending("dedup_merge")
	testing.expect(t, run_command(Proposal_Dismiss{id = dd.id}, ui).ok, "dismiss dedup")
	testing.expect(t, run_command(Proposal_Dismiss{id = amd.id}, ui).ok, "dismiss amd")
	cs_run(now + 16 * 86400, roots = {repo}, force = false)
	dead, has_dead3 := cs_pending("archive_stale")
	if !testing.expect(t, has_dead3, "dead-weight card staged once slots free up") do return
	testing.expect(t, strings.contains(dead.cleanup_preview, "agent-unused"), dead.cleanup_preview)
	for bad in ([]string{"user-unused", "agent-pinned", "agent-locked", "mem_a1000001", "mem_a2000001"}) {
		testing.expectf(t, !strings.contains(dead.cleanup_preview, bad), "%s flagged: %s", bad, dead.cleanup_preview)
		for tg in dead.cleanup_targets do testing.expectf(t, !strings.contains(tg, bad), "%s targeted", bad)
	}
}

// A stale digest on agents_md_promo approval fails closed (AGENTS.md is never overwritten).
@(test)
curator_sweep_agents_md_promo_stale_digest_fails_closed :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-amd")
	defer cs_end(&env)
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())

	mem := fmt.tprintf("%s/memory", env.notes)
	repo := cs_git_repo(t, fmt.tprintf("%s/repo", env.root))
	cs_write(t, fmt.tprintf("%s/recall/fact.md", mem), fmt.tprintf(
		"- [kind:fact v:1 src:user_approved] Run the core boundary script after editing core packages [scope: projects=%s] <!-- ^mem_ab000001 -->\n" +
		"- [kind:fact v:1 src:user_approved] Regenerate the protocol goldens after changing a command schema [scope: projects=%s] <!-- ^mem_ab000002 -->\n" +
		"- [kind:fact v:1 src:job] Untrusted job draft must never reach AGENTS.md [scope: projects=%s] <!-- ^mem_ab000003 -->\n", repo, repo, repo))
	// Not a first scan: keep the one-time migration card out of this test.
	atlas_cases_set_last_curator_scan_ts(now - 30 * 86400)

	_, err := cs_run(now, roots = {repo})
	testing.expect_value(t, err, "")
	p, found := cs_pending("agents_md_promo")
	if !testing.expect(t, found, "agents_md_promo card staged") do return
	testing.expect(t, !strings.contains(p.promo_diff_preview, "Untrusted job draft"), p.promo_diff_preview)
	testing.expectf(t, len(p.promo_mem_ids) == 2, "promo_mem_ids %v", p.promo_mem_ids)

	agents := fmt.tprintf("%s/AGENTS.md", repo)
	edited := "# Edited by the user after the card was staged\n"
	cs_write(t, agents, edited)
	ar := run_command(Proposal_Approve{id = p.id}, ui)
	testing.expect(t, !ar.ok, "stale digest must fail closed")
	testing.expect(t, strings.contains(ar.error, "digest"), ar.error)
	testing.expect_value(t, cs_read(agents), edited)
	_, still := cs_pending("agents_md_promo")
	testing.expect(t, still, "card stays pending after a refused approval")
}

// Timer: zero I/O on the core-thread check, no-op while learning is off or paused, once per 7 days,
// and the pass itself runs only on memory_sync_worker.
@(test)
curator_sweep_timer_zero_io_gated_and_off_thread :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-timer")
	defer cs_end(&env)
	now := time.time_to_unix(time.now())

	r0, w0 := atlas_cases_io_counts_for_test()
	curator_sweep_capture_request(now, false)
	testing.expect(t, !curator_sweep_is_pending(), "learning off: no request")
	curator_sweep_capture_request(now, true)
	testing.expect(t, curator_sweep_is_pending(), "due: request recorded")
	r1, w1 := atlas_cases_io_counts_for_test()
	testing.expect_value(t, r1, r0)
	testing.expect_value(t, w1, w0)
	testing.expect_value(t, sync.atomic_load(&curator_sweep_test_worker_runs), 0)

	off, _ := cs_run(now, learning = false)
	testing.expect_value(t, off.skipped_reason, "learning_off")
	state.settings.learning_paused = true
	testing.expect(t, !atlas_learning_active(), "paused")
	state.settings.learning_paused = false

	// The worker pass: a real memory sync with the post-pass refresh enabled (a home session gives the
	// worker snapshot a resolvable search scope).
	home_sess := Open_Session{id = 1, home = true, cwd = env.root}
	append(&home_sess.tabs, Tab{id = 101})
	append(&state.open_sessions, home_sess)
	defer {
		for &osess in state.open_sessions do delete(osess.tabs)
		delete(state.open_sessions)
		state.open_sessions = {}
	}
	curator_sweep_reset_for_test()
	memory_sync_reset() // also clears the worker-refresh opt-in: set it afterwards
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
	testing.expect(t, last > 0, "scan ts set after a successful pass")
	testing.expect_value(t, atlas_cases_last_curator_scan_ts_fast(), last)

	// At most once per 7 days: the in-memory check stays quiet until then.
	curator_sweep_capture_request(last + 6 * 86400, true)
	testing.expect(t, !curator_sweep_is_pending(), "not due within 7 days")
	curator_sweep_capture_request(last + 7 * 86400, true)
	testing.expect(t, curator_sweep_is_pending(), "due after 7 days")
}

// Inventory regression: counts are recomputed every pass (the stale curator-latest.md showed 0 skills
// / 0 papercuts while both existed); a BOM-prefixed SKILL.md still parses.
@(test)
curator_sweep_inventory_live_counts_and_bom_skill :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-inv")
	defer cs_end(&env)
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())

	meta, _, fm_ok, fm_err := skill_parse_frontmatter("\xef\xbb\xbf---\nname: bom-skill\ndescription: Saved by an editor with a BOM\nversion: 1\ncreated_by: user\n---\n\nBody.\n")
	testing.expectf(t, fm_ok, "BOM frontmatter: %s", fm_err)
	testing.expect_value(t, meta.name, "bom-skill")

	cs_skill(t, "inv-agent", "agent", false, false, now)
	cs_skill(t, "inv-user", "user", false, false, now)
	bdir := fmt.tprintf("%s/bom-skill", skills_store_dir())
	os.make_directory_all(bdir)
	cs_write(t, fmt.tprintf("%s/SKILL.md", bdir), "\xef\xbb\xbf---\nname: bom-skill\ndescription: Saved by an editor with a BOM\nversion: 1\ncreated_by: user\n---\n\nBody.\n")
	pr := run_command(Papercut_Report{target_kind = "tool", target_name = "fd", what_tried = "fd -e md", expected = "matches", actual = "no output"}, ui)
	testing.expectf(t, pr.ok, "papercut: %s", pr.error)

	res, err := cs_run(now)
	testing.expect_value(t, err, "")
	testing.expect_value(t, res.inventory.skills, 3)
	testing.expect_value(t, res.inventory.agent_skills, 1)
	testing.expect_value(t, res.inventory.papercuts, 1)
	lr := run_command(Atlas_Cases_List{}, ui)
	inv := cs_sub(cs_obj(t, lr.data), "curator_inventory")
	testing.expect_value(t, cs_int(inv, "skills"), 3)
	testing.expect_value(t, cs_int(inv, "papercuts"), 1)
	testing.expect_value(t, i64(cs_int(inv, "ts")), now)
	ov := run_command(Atlas_Overview{}, ui)
	testing.expect(t, strings.contains(ov.data, fmt.tprintf(`"curator_inventory":{{"skills":3,"agent_skills":1,"papercuts":1,"ts":%d}}`, now)), ov.data)
	testing.expect(t, strings.contains(ov.data, `"curator_report_md":""`), "no stale report pointer")
}

// Keyed post_tool_error lessons are suggested only for exact index keys passing memory_trigger_valid,
// and approve through the existing triggered_lesson kind.
@(test)
curator_sweep_migration_keyed_lessons_only_with_valid_key :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-mig")
	defer cs_end(&env)
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())

	db_path := fmt.tprintf("%s/index.db", env.root)
	db, oerr := memory_open_db(db_path)
	if !testing.expectf(t, oerr == "" && db != nil, "memory_open_db: %s", oerr) do return
	s1 := cs_source(db, "/tmp/cs-mig.jsonl", now)
	cs_call(db, s1, (now - 86400) * 1000, "bash:git push", "git:non_fast_forward", 3)
	cs_call(db, s1, (now - 86400) * 1000, "bash:ls", "error", 3) // in the index but never a valid key
	sq.close(db)

	mem := fmt.tprintf("%s/memory", env.notes)
	cs_write(t, fmt.tprintf("%s/recall/lesson.md", mem),
		"- [kind:lesson v:1 src:agent] On git:non_fast_forward pull with rebase before pushing again <!-- ^mem_ef000001 -->\n" +
		"- [kind:lesson v:1 src:agent] When you see error just retry the command quietly <!-- ^mem_ef000002 -->\n" +
		"- [kind:lesson v:1 src:agent] On git:unknown_signature check the remote first <!-- ^mem_ef000003 -->\n")

	_, err := cs_run(now, db_path = db_path)
	testing.expect_value(t, err, "")
	p, found := cs_pending("migrate_recall")
	if !testing.expect(t, found, "migration card on the first scan") do return
	// The migration card itself only archives and promotes; keyed lessons are their own Hygiene Cases.
	for ci in p.cleanup_items {
		testing.expectf(t, strings.has_prefix(ci, "archive:") || strings.has_prefix(ci, "promote:"), "unexpected migration item %q", ci)
	}
	testing.expect(t, strings.has_prefix(p.cleanup_preview, "2 to archive, 0 to promote to Loaded"), p.cleanup_preview)
	testing.expect(t, strings.contains(p.cleanup_preview, "1 keyed lesson offered separately"), p.cleanup_preview)
	// The keyed lesson takes the second card slot through standard triggered_lesson staging.
	tl, has_tl := cs_pending("triggered_lesson")
	if !testing.expect(t, has_tl, "keyed lesson staged as its own card") do return
	testing.expect_value(t, tl.trigger_kind, "err_sig")
	testing.expect_value(t, tl.trigger_key, "git:non_fast_forward")
	kl_cid := atlas_case_make_id("hygiene", {"keyed_lesson", "mem_ef000001"})
	testing.expect_value(t, tl.case_id, kl_cid)
	testing.expect_value(t, cs_case(kl_cid).source_kind, "hygiene")
	testing.expect_value(t, cs_case(kl_cid).status, "change_ready")
	snap0, _ := pending_proposals_snapshot(context.temp_allocator)
	testing.expect_value(t, len(snap0), 2)

	ar := run_command(Proposal_Approve{id = p.id}, ui)
	testing.expectf(t, ar.ok, "approve migration: %s", ar.error)
	// Approval stages nothing outside the 2-card cap.
	snap1, _ := pending_proposals_snapshot(context.temp_allocator)
	testing.expect_value(t, len(snap1), 1)
	// The two unkeyed agent notes were archived (dead prose), the keyed one stays for its lesson card.
	lesson := cs_read(fmt.tprintf("%s/recall/lesson.md", mem))
	testing.expect(t, strings.contains(lesson, "mem_ef000001"), lesson)
	testing.expect(t, !strings.contains(lesson, "mem_ef000002") && !strings.contains(lesson, "mem_ef000003"), lesson)

	// Not offered again on a later scan.
	cs_run(now + 8 * 86400, db_path = db_path)
	_, again := cs_pending("migrate_recall")
	testing.expect(t, !again, "migration card is first-scan only")
}

// A multi-file archive card pre-validates every file under memory_write_mu: an edited entry is
// skipped and reported, the rest applies as ONE linked ledger group (undo restores every file), and
// a retry is idempotent.
@(test)
curator_sweep_multi_file_archive_skips_edited_entry_and_undoes_all :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-multi")
	defer cs_end(&env)
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())

	mem := fmt.tprintf("%s/memory", env.notes)
	fact_path := fmt.tprintf("%s/recall/fact.md", mem)
	lesson_path := fmt.tprintf("%s/recall/lesson.md", mem)
	project_path := fmt.tprintf("%s/recall/project.md", mem)
	archive_path := fmt.tprintf("%s/ARCHIVE.md", mem)
	fact_raw := "- [kind:fact v:1 src:agent] The staging bucket rotates its keys every quarter <!-- ^mem_f1000001 -->\n" +
		"- [kind:fact v:1 src:agent] Nightly exports land in the cold storage tier <!-- ^mem_f1000002 -->\n"
	project_raw := "- [kind:project v:1 src:agent] The billing service is owned by the payments crew <!-- ^mem_f3000001 -->\n"
	cs_write(t, fact_path, fact_raw)
	cs_write(t, lesson_path, "- [kind:lesson v:1 src:agent] Prefer short feature branches for risky refactors <!-- ^mem_f2000001 -->\n")
	cs_write(t, project_path, project_raw)

	_, err := cs_run(now)
	testing.expect_value(t, err, "")
	p, found := cs_pending("migrate_recall")
	if !testing.expect(t, found, "migration card staged") do return
	testing.expect_value(t, len(p.cleanup_targets), 4)

	// The user edits the only lesson.md entry after the card was staged (version bump).
	lesson_edited := "- [kind:lesson v:2 src:agent] Prefer short feature branches, and land refactors behind a flag <!-- ^mem_f2000001 -->\n"
	cs_write(t, lesson_path, lesson_edited)

	ar := run_command(Proposal_Approve{id = p.id}, ui)
	if !testing.expectf(t, ar.ok, "approval must apply every remaining valid item: %s", ar.error) do return
	detail := cs_obj(t, cs_s(cs_obj(t, ar.data)["detail"]))
	testing.expect_value(t, cs_int(detail, "archived"), 3)
	skipped := cs_arr(detail, "skipped")
	testing.expect_value(t, len(skipped), 1)
	if len(skipped) == 1 do testing.expect(t, strings.contains(cs_s(skipped[0]), "mem_f2000001"), "skip names the edited entry")
	testing.expect_value(t, cs_read(lesson_path), lesson_edited)
	testing.expect(t, !strings.contains(cs_read(fact_path), "mem_f1"), cs_read(fact_path))
	testing.expect(t, !strings.contains(cs_read(project_path), "mem_f3"), cs_read(project_path))
	arch := cs_read(archive_path)
	for id in ([]string{"mem_f1000001", "mem_f1000002", "mem_f3000001"}) do testing.expectf(t, strings.contains(arch, id), "%s archived", id)
	testing.expect(t, !strings.contains(arch, "mem_f2000001"), "edited entry never archived")

	// Retrying the same card is idempotent: already-archived items count as done, nothing is written.
	again := curator_hygiene_cleanup_approve(p, ui)
	testing.expectf(t, again.ok, "retry: %s", again.error)
	ad := cs_obj(t, again.data)
	testing.expect_value(t, cs_int(ad, "archived"), 0)
	testing.expect_value(t, cs_int(ad, "already_archived"), 3)
	testing.expect_value(t, cs_read(archive_path), arch)

	// One undo restores every file of the linked group.
	cid := u64(max(cs_int(detail, "change_id"), 0))
	ur := run_command(Ledger_Undo{change_id = cid}, ui)
	testing.expectf(t, ur.ok, "undo: %s", ur.error)
	testing.expect_value(t, cs_read(fact_path), fact_raw)
	testing.expect_value(t, cs_read(project_path), project_raw)
	testing.expect_value(t, cs_read(lesson_path), lesson_edited)
	testing.expect(t, !strings.contains(cs_read(archive_path), "mem_f1"), cs_read(archive_path))
}

// Check persisted identities, not live caches, after staging and after approval.
@(private = "file")
cs_reload :: proc(t: ^testing.T, case_id: string) -> (Atlas_Case, []Pending_Proposal) {
	pending_proposals_reset_cache_for_test()
	atlas_cases_reset_for_test()
	cards, err := pending_proposals_snapshot(context.temp_allocator)
	testing.expect_value(t, err, "")
	return cs_case(case_id), cards[:]
}

// Exhaust independent edits to two targets before approval, with/without an open
// investigation. After undo the next weekly pass can stage the restored duplicates;
// a retry of the old card must not consume its replacement.
@(test)
curator_sweep_edit_histories :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())
	partial, skipped, reapplied := 0, 0, 0
	for edits in 0 ..< 4 do for investigate in ([]bool{false, true}) {
		env := cs_begin_locked(t, "cs-history")
		defer cs_end(&env)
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
			_, err := cs_run(now + i64(round) * 8 * 86400)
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
			change := u64(max(cs_int(detail, "change_id"), 0))
			if !testing.expectf(t, cs_int(detail, "archived") == moved && len(cs_arr(detail, "skipped")) == 2 - moved &&
				(change > 0) == (moved > 0), "approve %v: want %d moved, got %s", steps, moved, r.data) {return}
			old_id = p.id
			retry := run_command(Proposal_Approve{id = old_id}, ui)
			if !testing.expectf(t, !retry.ok && retry.error == "proposal id not found", "retry %v: %s", steps, retry.error) do return
			after, remaining := cs_reload(t, case_id)
			if !testing.expectf(t, len(remaining) == 0 && cs_read(path) == remain, "approve %v: pending=%d, source=%q", steps, len(remaining), cs_read(path)) do return
			arch := cs_read(archive)
			for id, j in ids {
				want := mask & (1 << uint(j)) == 0 ? 1 : 0
				if !testing.expectf(t, strings.count(arch, id) == want, "approve %v: want %d archived %s, got %q", steps, want, id, arch) do return
			}
			if moved == 0 {
				status := investigate ? "investigating" : "observed"
				if !testing.expectf(t, after.status == status && atlas_case_transition_check(before, after, "") && arch == "",
					"approve %s: all skipped; expected %s with no link, got %s link=%q", steps, status, after.status, after.linked_proposal_id) {return}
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
	testing.expectf(t, partial > 0 && skipped > 0 && reapplied > 0, "partial=%d skipped=%d reapplied=%d", partial, skipped, reapplied)
}

// Dedup approval verifies the survivor's recorded version and that it is not superseded; a changed
// survivor skips its group (fail closed) and the card reports it.
@(test)
curator_sweep_dedup_survivor_changed_skips_group :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-surv")
	defer cs_end(&env)
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())
	atlas_cases_set_last_curator_scan_ts(now - 30 * 86400) // not a first scan

	mem := fmt.tprintf("%s/memory", env.notes)
	lesson_path := fmt.tprintf("%s/recall/lesson.md", mem)
	cs_write(t, lesson_path,
		"- [kind:lesson v:1 src:job] Use rg and fd instead of grep and find for repo search <!-- ^mem_aa000002 -->\n" +
		"- [kind:lesson v:1 src:agent] Use rg and fd instead of grep and find for repository search <!-- ^mem_aa000001 -->\n" +
		"- [kind:lesson v:1 src:agent] The main session orchestrates and delegates implementation to worker agents <!-- ^mem_bb000001 -->\n" +
		"- [kind:lesson v:1 src:agent] The main session orchestrates and delegates the implementation to worker agents <!-- ^mem_bb000002 -->\n")
	_, err := cs_run(now)
	testing.expect_value(t, err, "")
	p, found := cs_pending("dedup_merge")
	if !testing.expect(t, found, "dedup card staged") do return

	// The user rewrites the rg/fd survivor after the card was staged (v2, different meaning).
	raw := cs_read(lesson_path)
	raw, _ = strings.replace(raw, "[kind:lesson v:1 src:job] Use rg and fd instead of grep and find for repo search", "[kind:lesson v:2 src:job] Use git grep inside submodules only", 1, context.temp_allocator)
	cs_write(t, lesson_path, raw)

	ar := run_command(Proposal_Approve{id = p.id}, ui)
	if !testing.expectf(t, ar.ok, "approve: %s", ar.error) do return
	after := cs_read(lesson_path)
	testing.expect(t, strings.contains(after, "mem_aa000001"), "group with a changed survivor is skipped")
	testing.expect(t, !strings.contains(after, "mem_bb000001") || !strings.contains(after, "mem_bb000002"), "the other group still applies")
	detail := cs_obj(t, cs_s(cs_obj(t, ar.data)["detail"]))
	sk := cs_arr(detail, "skipped")
	testing.expect(t, len(sk) >= 1, "skip reported")
	reported := false
	for x in sk do if strings.contains(cs_s(x), "mem_aa000001") do reported = true
	testing.expect(t, reported, "skip names the duplicate whose survivor changed")
}

// Cards are capped at staging to the pending-proposals reload caps (cleanup_items <= 128,
// cleanup_targets <= 64); the rest rolls over and the preview says "N of M".
@(test)
curator_sweep_dedup_card_capped_to_reload_limits :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-capsz")
	defer cs_end(&env)
	now := time.time_to_unix(time.now())
	atlas_cases_set_last_curator_scan_ts(now - 30 * 86400)

	word :: proc(i, j: int) -> string {
		letters := "bcdfghjklmnpqrstvwxz"
		vowels := "aeiou"
		b := strings.builder_make(context.temp_allocator)
		x := u32(i * 7919 + j * 104729 + 17)
		for k in 0 ..< 4 {
			x = x * 1103515245 + 12345
			strings.write_byte(&b, letters[(x >> 16) % 20])
			strings.write_byte(&b, vowels[(x >> 8) % 5])
			_ = k
		}
		return strings.to_string(b)
	}
	b := strings.builder_make(context.temp_allocator)
	id := 0
	for g in 0 ..< 70 {
		w0, w1, w2, w3 := word(g, 0), word(g, 1), word(g, 2), word(g, 3)
		fmt.sbprintf(&b, "- [kind:fact v:1 src:agent] Remember %s %s %s near %s <!-- ^mem_%08x -->\n", w0, w1, w2, w3, 0xc0000000 + id)
		id += 1
		fmt.sbprintf(&b, "- [kind:fact v:1 src:agent] Remember the %s %s %s near %s <!-- ^mem_%08x -->\n", w0, w1, w2, w3, 0xc0000000 + id)
		id += 1
	}
	cs_write(t, fmt.tprintf("%s/memory/recall/fact.md", env.notes), strings.to_string(b))
	_, err := cs_run(now)
	testing.expect_value(t, err, "")
	p, found := cs_pending("dedup_merge") // reloaded from pending-proposals.json
	if !testing.expect(t, found, "dedup card staged") do return
	testing.expectf(t, len(p.cleanup_targets) == 63, "targets %d", len(p.cleanup_targets))
	testing.expectf(t, len(p.cleanup_items) == 127, "items %d", len(p.cleanup_items))
	testing.expect(t, strings.contains(p.summary, "63 of 70"), p.summary)
	testing.expect(t, strings.contains(p.cleanup_preview, "63 of 70"), p.cleanup_preview)
}

// Users who had enabled the retired Deckhand-seeded weekly curator job: it is disabled once (never
// deleted) with one Atlas notice. A user-authored or absent note is left alone.
@(test)
curator_sweep_retires_seeded_curator_job_once :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-job")
	defer cs_end(&env)

	jobs_dir := folder_of(.Jobs)
	if !testing.expect(t, jobs_dir != "", "jobs folder") do return
	os.make_directory_all(jobs_dir)
	note := fmt.tprintf("%s/atlas-weekly-curator.md", jobs_dir)
	mdir := skills_metrics_dir(context.temp_allocator)
	os.make_directory_all(mdir)
	marker := fmt.tprintf("%s/curator-job-seeded", mdir)
	notices := proc() -> int {return len(state.notices.items)}

	// Absent note: nothing happens.
	changed, rerr := curator_retire_seeded_job()
	testing.expect_value(t, rerr, "")
	testing.expect(t, !changed, "absent note")
	testing.expect_value(t, notices(), 0)

	// A user-authored note (no seed marker) is never touched.
	user_note := "---\nid: atlas-weekly-curator\nenabled: true\nschedule: \"0 10 * * 1\"\n---\n# Mine\n"
	cs_write(t, note, user_note)
	changed, rerr = curator_retire_seeded_job()
	testing.expect(t, !changed && rerr == "", "user note untouched")
	testing.expect_value(t, cs_read(note), user_note)
	testing.expect_value(t, notices(), 0)

	// The Deckhand-seeded note the user enabled: disabled once, with one notice, never deleted.
	seeded := "---\ntype: job\nupdated_by: deckhand\nid: atlas-weekly-curator\nenabled: true\nschedule: \"0 9 * * 0\"\n---\n# Atlas Weekly Curator\n"
	cs_write(t, note, seeded)
	cs_write(t, marker, "1\n")
	changed, rerr = curator_retire_seeded_job()
	testing.expect_value(t, rerr, "")
	testing.expect(t, changed, "seeded enabled job disabled")
	after := cs_read(note)
	testing.expect(t, strings.contains(after, "\nenabled: false\n") && !strings.contains(after, "enabled: true"), after)
	testing.expect(t, strings.contains(after, "# Atlas Weekly Curator"), "rest of the note kept")
	testing.expect_value(t, notices(), 1)
	if notices() == 1 do testing.expect(t, strings.contains(state.notices.items[0].title, "weekly curator sweep"), state.notices.items[0].title)

	// Once only: re-enabling it afterwards is the user's choice.
	cs_write(t, note, seeded)
	changed, rerr = curator_retire_seeded_job()
	testing.expect(t, !changed && rerr == "", "retired only once")
	testing.expect_value(t, cs_read(note), seeded)
	testing.expect_value(t, notices(), 1)
}

// Papercut verification counts only sessions that used the Case's target: 6 papercuts before apply
// and 30 post-apply sessions that never touch the tool is inconclusive, never verified 0/30.
@(test)
curator_sweep_papercut_unused_target_is_inconclusive :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-pcden")
	defer cs_end(&env)
	now := time.time_to_unix(time.now())
	day :: i64(86400)
	applied := now - 15 * day

	db_path := fmt.tprintf("%s/index.db", env.root)
	db, oerr := memory_open_db(db_path)
	if !testing.expectf(t, oerr == "" && db != nil, "memory_open_db: %s", oerr) do return
	pb := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 6 {
		path := fmt.tprintf("/tmp/cs-pc-pre-%d.jsonl", i)
		sid := cs_source(db, path, now)
		ts := applied - 5 * day + i64(i) * 60
		cs_call(db, sid, ts * 1000, "bash:fd", "", 2)
		fmt.sbprintf(&pb, "- [date:2026-11-20 ts:%d target:tool/fd session:%s] tried: fd -e md | expected: matches | actual: no output <!-- ^pc_cs%06d -->\n",
			ts, memory_session_id(path, context.temp_allocator), i)
	}
	for i in 0 ..< 30 {
		sid := cs_source(db, fmt.tprintf("/tmp/cs-pc-post-%d.jsonl", i), now)
		cs_call(db, sid, (applied + 2 * day + i64(i) * 60) * 1000, "bash:ls", "", 3)
	}
	sq.close(db)
	os.make_directory_all(fmt.tprintf("%s/memory/papercuts", env.notes))
	cs_write(t, fmt.tprintf("%s/memory/papercuts/tool.md", env.notes), strings.to_string(pb))

	cid := atlas_case_make_id("pc", {"tool", "fd"})
	_, _, uerr := atlas_cases_upsert(Atlas_Case{
		case_id = cid, source_kind = "papercut", severity_tier = ATLAS_CASE_TIER_FRICTION, status = "change_ready",
		title = "Papercut: tool/fd", target_kind = "tool", target_name = "fd", counter_query = "papercut/tool:fd",
		normalizer_ver = TOOL_CALLS_NORMALIZER_VER, current_hits = 6, current_uses = 6, current_rate = 6,
	}, applied - day)
	testing.expect_value(t, uerr, "")
	ok, merr := atlas_cases_mark_applied(cid, 91, "prop_pc_fd", applied)
	testing.expectf(t, ok, "mark_applied: %s", merr)

	_, err := cs_run(now, db_path = db_path)
	testing.expect_value(t, err, "")
	c := cs_case(cid)
	testing.expectf(t, c.status == "inconclusive", "unused target must be inconclusive, got %s (%s; post %d/%d)", c.status, c.verified_summary, c.post_hits, c.post_uses)
	testing.expect_value(t, c.post_uses, 0)
	testing.expect_value(t, c.baseline_uses, 6)
}

// An approval where every item was skipped removes the card, reports the skips, and puts the Case
// back to observed: no mark_applied, no applied_ts, no undo with change id 0.
@(test)
curator_sweep_all_skipped_approval_reopens_case :: proc(t: ^testing.T) {
	cs_all_skipped(t, false)
}

@(private = "file")
cs_all_skipped :: proc(t: ^testing.T, investigate: bool) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-allskip")
	defer cs_end(&env)
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())

	lesson_path := fmt.tprintf("%s/memory/recall/lesson.md", env.notes)
	cs_write(t, lesson_path, "- [kind:lesson v:1 src:agent] Prefer short feature branches for risky refactors <!-- ^mem_f4000001 -->\n")
	_, err := cs_run(now)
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
	testing.expect_value(t, cs_int(detail, "archived"), 0)
	testing.expect_value(t, len(cs_arr(detail, "skipped")), 1)
	testing.expect(t, cs_int(detail, "change_id") <= 0, "no undo offered for an empty change")
	_, still := cs_pending("migrate_recall")
	testing.expect(t, !still, "card removed")
	if investigate {
		mid := cs_case(p.case_id)
		testing.expect_value(t, mid.status, "investigating")
		testing.expect_value(t, mid.linked_proposal_id, "")
		ok, why := atlas_cases_end_investigation(p.case_id, "", "", "", "")
		testing.expectf(t, ok, "end: %s", why)
	}
	c := cs_case(p.case_id)
	testing.expect_value(t, c.status, "observed")
	testing.expect_value(t, c.linked_proposal_id, "")
	testing.expect_value(t, c.applied_ts, i64(0))
	testing.expect_value(t, c.applied_change_id, u64(0))
	testing.expect_value(t, cs_read(lesson_path), edited)
}

// The op-scoped baseline is saved on the first weekly pass after apply (still `applied` at day 3),
// and later passes never recompute a saved baseline.
@(test)
curator_sweep_baseline_saved_before_verdict :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-base")
	defer cs_end(&env)
	now := time.time_to_unix(time.now())
	day :: i64(86400)
	applied := now - 3 * day

	db_path := fmt.tprintf("%s/index.db", env.root)
	db, oerr := memory_open_db(db_path)
	if !testing.expectf(t, oerr == "" && db != nil, "memory_open_db: %s", oerr) do return
	s1 := cs_source(db, "/tmp/cs-b1.jsonl", now)
	cs_call(db, s1, (applied - 4 * day) * 1000, "bash:npm test", "err:npm_fail", 10)
	cs_call(db, s1, (applied - 3 * day) * 1000, "bash:npm test", "", 10)
	sq.close(db)
	cid := cs_applied_case(t, "base3", "err:npm_fail", 10, 100, applied)

	_, err := cs_run(now, db_path = db_path)
	testing.expect_value(t, err, "")
	c := cs_case(cid)
	testing.expect_value(t, c.status, "applied")
	testing.expect_value(t, c.baseline_hits, 10)
	testing.expect_value(t, c.baseline_uses, 20)
	testing.expect(t, c.baseline_rate > 0.49 && c.baseline_rate < 0.51, "baseline rate saved")

	// More pre-apply history appearing later never changes the saved baseline.
	db2, oerr2 := memory_open_db(db_path)
	if !testing.expectf(t, oerr2 == "" && db2 != nil, "reopen: %s", oerr2) do return
	cs_call(db2, s1, (applied - 2 * day) * 1000, "bash:npm test", "err:npm_fail", 10)
	sq.close(db2)
	_, err2 := cs_run(now + 3600, db_path = db_path)
	testing.expect_value(t, err2, "")
	c2 := cs_case(cid)
	testing.expect_value(t, c2.baseline_hits, 10)
	testing.expect_value(t, c2.baseline_uses, 20)
}

// The retired Deckhand-seeded curator job, enabled and due on the very first tick after launch,
// is turned off before the due check and never runs.
@(test)
curator_sweep_seeded_job_due_on_first_tick_never_runs :: proc(t: ^testing.T) {
	when ODIN_TEST {
		context.allocator = runtime.heap_allocator()
		env := cs_begin(t, "cs-jobtick")
		defer cs_end(&env)
		jobs_reset()
		defer {
			jobs_reset()
			jobs_rows_free_all()
		}
		jobs_dir := folder_of(.Jobs)
		if !testing.expect(t, jobs_dir != "", "jobs folder") do return
		os.make_directory_all(jobs_dir)
		mdir := skills_metrics_dir(context.temp_allocator)
		os.make_directory_all(mdir)
		cs_write(t, fmt.tprintf("%s/curator-job-seeded", mdir), "1\n")
		gone := fmt.tprintf("%s/no-such-folder", env.root)
		note := fmt.tprintf("%s/atlas-weekly-curator.md", jobs_dir)
		cs_write(t, note, fmt.tprintf("---\ntype: job\nproject: atlas\nsummary: \"Atlas Weekly Curator\"\nupdated_by: deckhand\nid: atlas-weekly-curator\nenabled: true\nschedule: \"0 9 * * 0\"\nfolder: %s\nfor_project: atlas\naccess: read\nnotify: always\n---\n# Atlas Weekly Curator\n\n## Prompt\nSummarize.\n", gone))

		row :: proc() -> Job_Row {
			run_command(Jobs_Sync{})
			for j in state.jobs do if j.id == "atlas-weekly-curator" do return j
			return {}
		}
		// A previous launch (an older build, without the retirement) computed the due time.
		curator_job_retire_checked = true
		jobs_scan(true)
		jobs_check(1_800_000_000)
		due := row().next_due
		if !testing.expect(t, due > 0, "due time computed") do return

		// Relaunch (jobs_reset clears the per-process check): the first tick is past the due time.
		jobs_reset()
		jobs_scan(true)
		jobs_first_check(due + 1)
		r := row()
		testing.expectf(t, r.last_at == 0 && r.last_status != "folder_missing", "retired job ran on the first tick: %v", r.last_status)
		testing.expect(t, strings.contains(cs_read(note), "\nenabled: false\n"), cs_read(note))
	}
}

// A migration card that promotes one note and archives another from the same Recall file runs the
// promotes first, so the archive group is the last write to that file and its change id stays undoable.
@(test)
curator_sweep_migration_promote_and_archive_same_file_undoes_archive :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-migundo")
	defer cs_end(&env)
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())

	mem := fmt.tprintf("%s/memory", env.notes)
	fact_path := fmt.tprintf("%s/recall/fact.md", mem)
	memory_path := fmt.tprintf("%s/MEMORY.md", mem)
	archive_path := fmt.tprintf("%s/ARCHIVE.md", mem)
	cs_write(t, memory_path, "- [kind:fact v:1 src:agent] Loaded memory fact never flagged <!-- ^mem_a2000001 -->\n")
	cs_write(t, fact_path,
		"- [kind:fact v:1 src:user] The release train leaves every second Tuesday <!-- ^mem_f5000001 -->\n" +
		"- [kind:fact v:1 src:agent] Nightly exports land in the cold storage tier <!-- ^mem_f5000002 -->\n")

	_, err := cs_run(now)
	testing.expect_value(t, err, "")
	p, found := cs_pending("migrate_recall")
	if !testing.expect(t, found, "migration card staged") do return
	ls := run_command(Proposal_List{}, ui)
	testing.expect(t, ls.ok && strings.contains(ls.data, "promotes 1 note(s) to Loaded (move back to undo)"), ls.data)

	ar := run_command(Proposal_Approve{id = p.id}, ui)
	if !testing.expectf(t, ar.ok, "approve: %s", ar.error) do return
	detail := cs_obj(t, cs_s(cs_obj(t, ar.data)["detail"]))
	testing.expect_value(t, cs_int(detail, "archived"), 1)
	testing.expect_value(t, cs_int(detail, "promoted"), 1)
	testing.expect_value(t, cs_s(detail["promote_undo"]), "move back to undo")
	testing.expect(t, strings.contains(cs_read(memory_path), "mem_f5000001"), cs_read(memory_path))
	testing.expect(t, strings.contains(cs_read(archive_path), "mem_f5000002"), cs_read(archive_path))

	cid := u64(max(cs_int(detail, "change_id"), 0))
	if !testing.expect(t, cid > 0, "archive change id offered") do return
	ur := run_command(Ledger_Undo{change_id = cid}, ui)
	testing.expectf(t, ur.ok, "undo archive: %s", ur.error)
	fact := cs_read(fact_path)
	testing.expect(t, strings.contains(fact, "mem_f5000002"), fact)
	testing.expect(t, !strings.contains(fact, "mem_f5000001"), "the promoted note stays in Loaded")
	testing.expect(t, strings.contains(cs_read(memory_path), "mem_f5000001"), cs_read(memory_path))
	testing.expect(t, !strings.contains(cs_read(archive_path), "mem_f5000002"), cs_read(archive_path))
}

// Stack (PR 4 + PR 6): the Investigator's record on a Case (last_confidence, last_finding_summary,
// last_investigated_ts, investigate_started_ts, pre_investigate_status, detector_noise) belongs to
// begin/end investigation; an observation upsert never takes those fields from its caller.
@(test)
curator_sweep_stack_upsert_never_takes_investigation_fields :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-invown")
	defer cs_end(&env)
	now := time.time_to_unix(time.now())
	cid := "case_tool_0a0b0c0d0e0f"
	base := Atlas_Case{case_id = cid, source_kind = "tool_problem", severity_tier = 2, status = "observed", title = "t", current_hits = 3, current_uses = 9}
	_, _, uerr := atlas_cases_upsert(base, now - 100)
	testing.expect_value(t, uerr, "")
	ok, berr := atlas_cases_begin_investigation(cid, now - 90)
	testing.expectf(t, ok, "begin: %s", berr)
	ok2, eerr := atlas_cases_end_investigation(cid, "benign", "looks fine", "", "medium", now_override = now - 80)
	testing.expectf(t, ok2, "end: %s", eerr)
	ok, berr = atlas_cases_begin_investigation(cid, now - 70) // investigating again
	testing.expectf(t, ok, "begin 2: %s", berr)
	before := cs_case(cid)

	obs := base
	obs.current_hits = 4
	obs.last_confidence = "low"
	obs.last_finding_summary = "caller summary"
	obs.last_investigated_ts = 1
	obs.investigate_started_ts = 99
	obs.pre_investigate_status = "applied"
	obs.detector_noise = true
	_, _, uerr = atlas_cases_upsert(obs, now)
	testing.expect_value(t, uerr, "")
	c := cs_case(cid)
	testing.expect_value(t, c.current_hits, 4)
	testing.expect_value(t, c.status, "investigating")
	testing.expect_value(t, c.last_confidence, before.last_confidence)
	testing.expect_value(t, c.last_finding_summary, before.last_finding_summary)
	testing.expect_value(t, c.last_investigated_ts, before.last_investigated_ts)
	testing.expect_value(t, c.investigate_started_ts, before.investigate_started_ts)
	testing.expect_value(t, c.pre_investigate_status, "observed")
	testing.expect_value(t, c.detector_noise, false)
}

// Stack: an all-skipped hygiene approval while its Case is being investigated clears the link, so
// the investigation's end restores `observed` (never change_ready pointing at a removed card).
@(test)
curator_sweep_stack_all_skipped_while_investigating_restores_observed :: proc(t: ^testing.T) {
	cs_all_skipped(t, true)
}

// Stack: a keyed-lesson Hygiene Case never stages a second triggered_lesson card for a trigger that
// already has one waiting (e.g. staged by the Investigator or /learn through typed staging).
@(test)
curator_sweep_stack_keyed_lesson_skips_pending_trigger :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-klpend")
	defer cs_end(&env)
	now := time.time_to_unix(time.now())
	db_path := fmt.tprintf("%s/index.db", env.root)
	db, oerr := memory_open_db(db_path)
	if !testing.expectf(t, oerr == "" && db != nil, "memory_open_db: %s", oerr) do return
	s1 := cs_source(db, "/tmp/cs-klpend.jsonl", now)
	cs_call(db, s1, (now - 86400) * 1000, "bash:git push", "git:non_fast_forward", 3)
	sq.close(db)
	cs_write(t, fmt.tprintf("%s/memory/recall/lesson.md", env.notes),
		"- [kind:lesson v:1 src:agent] On git:non_fast_forward pull with rebase before pushing again <!-- ^mem_ef100001 -->\n" +
		"- [kind:lesson v:1 src:agent] Prefer short feature branches for risky refactors <!-- ^mem_ef100002 -->\n")
	text := "Fetch and rebase onto the remote branch, then push again"
	_, _, serr := pending_proposals_stage(Pending_Proposal{
		kind = "triggered_lesson", case_id = "case_tool_0123456789ab", summary = "Investigator lesson",
		signature = proposal_triggered_lesson_signature("err_sig", "git:non_fast_forward", text),
		trigger_kind = "err_sig", trigger_key = "git:non_fast_forward", mem_text = text, mem_kind = "lesson", mem_target = "recall",
	})
	if !testing.expect_value(t, serr, "") do return

	_, err := cs_run(now, db_path = db_path)
	testing.expect_value(t, err, "")
	snap, _ := pending_proposals_snapshot(context.temp_allocator)
	n_tl := 0
	for p in snap do if p.kind == "triggered_lesson" do n_tl += 1
	testing.expect_value(t, n_tl, 1)
	kl := cs_case(atlas_case_make_id("hygiene", {"keyed_lesson", "mem_ef100001"}))
	testing.expect(t, kl.status != "change_ready", "no keyed-lesson card while the trigger has one waiting")
	// The migration card does not count it as a keyed lesson offered separately.
	mig, has_mig := cs_pending("migrate_recall")
	if testing.expect(t, has_mig, "migration card staged") {
		testing.expect(t, !strings.contains(mig.cleanup_preview, "keyed lesson"), mig.cleanup_preview)
	}
}

// Stack: auto-investigation never picks a Hygiene Case, whatever its tier.
@(test)
curator_sweep_stack_auto_investigate_never_picks_hygiene :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-autohyg")
	defer cs_end(&env)
	for tier in ([]int{ATLAS_CASE_TIER_BREAKAGE, ATLAS_CASE_TIER_HYGIENE}) {
		c := Atlas_Case{case_id = "case_hyg_0123456789ab", source_kind = "hygiene", severity_tier = tier, status = "observed", last_seen_ts = 10}
		testing.expectf(t, !atlas_auto_investigate_case_eligible(c), "hygiene Case (tier %d) must never be auto-investigated", tier)
	}
}

// Approving a fix brief (it never runs anything) starts verification like any apply: the Case is
// `applied` with change id 0 (no undo), keeps its linked session, saves a baseline on the next weekly
// pass, and a day-8 counter regression reopens it.
@(test)
curator_sweep_fix_brief_approval_starts_verification :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-fixbrief")
	defer cs_end(&env)
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())
	day :: i64(86400)

	db_path := fmt.tprintf("%s/index.db", env.root)
	db, oerr := memory_open_db(db_path)
	if !testing.expectf(t, oerr == "" && db != nil, "memory_open_db: %s", oerr) do return
	s1 := cs_source(db, "/tmp/cs-fb1.jsonl", now)
	cs_call(db, s1, (now - 4 * day) * 1000, "bash:make", "err:make_fail", 5)
	cs_call(db, s1, (now - 3 * day) * 1000, "bash:make", "", 45)
	cs_call(db, s1, (now + 4 * day) * 1000, "bash:make", "err:make_fail", 10)
	cs_call(db, s1, (now + 5 * day) * 1000, "bash:make", "", 10)
	sq.close(db)

	cid := atlas_case_make_id("tool_problem", {"fixbrief"})
	_, _, uerr := atlas_cases_upsert(Atlas_Case{
		case_id = cid, source_kind = "tool_problem", severity_tier = ATLAS_CASE_TIER_FRICTION, status = "observed",
		title = "make fails", target_kind = "tool", target_name = "make", counter_query = "detector=recurring_failure;key=err:make_fail",
		normalizer_ver = TOOL_CALLS_NORMALIZER_VER, current_hits = 5, current_uses = 50, current_rate = 0.1,
	}, now - day)
	testing.expect_value(t, uerr, "")
	_, _, _, _ = atlas_cases_set_linked_session(cid, "sess_0123456789abcdef", "/work/deckhand")
	refs := make([dynamic]string, context.temp_allocator)
	append(&refs, "sess_0123456789abcdef#3")
	pid, _, serr := pending_proposals_stage(Pending_Proposal{
		kind = "fix_brief", case_id = cid, signature = proposal_fix_brief_signature(cid, "tool", "make"),
		summary = "Fix brief for make", fix_target_kind = "tool", fix_target_name = "make", fix_cause = "stale build dir",
		fix_evidence_refs = refs, fix_suggested_data = "clean the build dir first",
	})
	if !testing.expectf(t, serr == "" && pid != "", "stage fix_brief: %s", serr) do return

	ar := run_command(Proposal_Approve{id = pid}, ui)
	if !testing.expectf(t, ar.ok, "approve: %s", ar.error) do return
	testing.expect(t, strings.contains(ar.data, `\"commands_executed\":0`) || strings.contains(ar.data, `"commands_executed":0`), ar.data)
	testing.expect(t, !strings.contains(ar.data, "change_id"), ar.data)
	c := cs_case(cid)
	testing.expect_value(t, c.status, "applied")
	testing.expect(t, c.applied_ts > 0, "applied_ts recorded")
	testing.expect_value(t, c.applied_change_id, u64(0))
	testing.expect_value(t, c.linked_proposal_id, pid)
	testing.expect_value(t, c.linked_session_id, "sess_0123456789abcdef")

	// Day 3: baseline saved (5 / 50), still applied.
	_, err := cs_run(c.applied_ts + 3 * day, db_path = db_path)
	testing.expect_value(t, err, "")
	c3 := cs_case(cid)
	testing.expect_value(t, c3.status, "applied")
	testing.expect_value(t, c3.baseline_hits, 5)
	testing.expect_value(t, c3.baseline_uses, 50)

	// Day 8: 10 / 20 after the fix is a regression; the Case reopens.
	_, err2 := cs_run(c.applied_ts + 8 * day, db_path = db_path)
	testing.expect_value(t, err2, "")
	c8 := cs_case(cid)
	testing.expectf(t, c8.status == "regressed", "day-8 regression: got %s (%s)", c8.status, c8.verified_summary)
	testing.expect(t, atlas_case_is_open_status(c8.status), "reopened")
}

// On-demand investigation refuses a Hygiene Case before queueing or any model spend.
@(test)
curator_sweep_stack_investigate_refuses_hygiene_case :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-invhyg")
	defer cs_end(&env)
	cid := atlas_case_make_id("hygiene", {"archive_stale"})
	_, _, uerr := atlas_cases_upsert(Atlas_Case{
		case_id = cid, source_kind = "hygiene", severity_tier = ATLAS_CASE_TIER_HYGIENE, status = "observed",
		title = "Dead weight", target_kind = "hygiene", target_name = "archive_stale",
	})
	testing.expect_value(t, uerr, "")
	r := run_command(Atlas_Investigate{case_id = cid}, Caller{kind = .UI})
	testing.expect(t, !r.ok, "hygiene Case must be refused")
	testing.expect_value(t, r.error, "hygiene Cases are deterministic; nothing to investigate")
	testing.expect_value(t, cs_case(cid).status, "observed")
}

// A no-counter Case (recurring_correction) with no new evidence: inconclusive at day 14 with the
// dismissal watermark set, then auto-retired like an observed Case once stale. A measured Case
// (detector counter) left inconclusive is never auto-retired.
@(test)
curator_sweep_no_counter_inconclusive_watermark_and_auto_retire :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-nocount")
	defer cs_end(&env)
	now := time.time_to_unix(time.now())
	day :: i64(86400)
	applied := now - 15 * day

	cid := "case_corr_00aa11bb22cc"
	_, _, uerr := atlas_cases_upsert(Atlas_Case{
		case_id = cid, source_kind = "recurring_correction", severity_tier = 2, status = "observed",
		title = "Repeated correction", target_kind = "user_preference", current_hits = 4, distinct_root_sessions = 4,
		last_seen_ts = applied - day,
	}, applied - day)
	testing.expect_value(t, uerr, "")
	ok, merr := atlas_cases_mark_applied(cid, 77, "prop_corr", applied)
	testing.expectf(t, ok, "mark_applied: %s", merr)
	measured := cs_applied_case(t, "measured-inc", "err:never_seen", 5, 100, applied)

	_, err := cs_run(now)
	testing.expect_value(t, err, "")
	c := cs_case(cid)
	testing.expect_value(t, c.status, "inconclusive")
	testing.expect_value(t, c.dismissed_at_hits, 4)
	testing.expect_value(t, c.dismissed_at_sessions, 4)
	m := cs_case(measured)
	testing.expect_value(t, m.status, "inconclusive")

	// Measured Case: make it look stale too; only the no-counter Case retires.
	_, _, uerr2 := atlas_cases_upsert(Atlas_Case{case_id = measured, source_kind = "tool_problem", severity_tier = 2, title = m.title, counter_query = m.counter_query, last_seen_ts = applied - day}, now)
	testing.expect_value(t, uerr2, "")
	_, serr := atlas_cases_sync_from_problems(nil, []Atlas_Problem{}, 100, now + 60, TOOL_CALLS_NORMALIZER_VER)
	testing.expect_value(t, serr, "")
	r := cs_case(cid)
	testing.expectf(t, r.status == "resolved" && r.auto_retired_ts == now + 60, "no-counter inconclusive auto-retires (status=%s retired=%d)", r.status, r.auto_retired_ts)
	testing.expect_value(t, cs_case(measured).status, "inconclusive")
}

// If approval couldn't remove the pending card, dismissing it while a source scan is in
// flight must not invalidate the occurrence count: the next scan already knows these roots.
@(test)
curator_sweep_leftover_card_dismissal_keeps_verification :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-leftover")
	defer cs_end(&env)
	now := time.time_to_unix(time.now())
	cid := "case_corr_00aa11bb22cc"
	obs := Atlas_Case{
		case_id = cid, source_kind = "recurring_correction", severity_tier = 2, status = "change_ready",
		title = "Repeated correction", target_kind = "user_preference", linked_proposal_id = "prop_corr",
		root_session_keys = make([dynamic]string, context.temp_allocator),
	}
	append(&obs.root_session_keys, "old")
	_, _, err := atlas_cases_upsert(obs, now - 3 * 86400)
	testing.expect_value(t, err, "")
	ok, merr := atlas_cases_mark_applied(cid, 0, "prop_corr", now - 2 * 86400, stamp_watermark = true)
	if !testing.expectf(t, ok, "mark_applied: %s", merr) do return
	applied := cs_case(cid)

	append(&obs.root_session_keys, "new1", "new2")
	_, _, err = atlas_cases_upsert(obs, now - 1, replace_sets = true)
	testing.expect_value(t, err, "")
	dismissed, derr := atlas_cases_on_proposal_dismissed(cid, "prop_corr", now)
	testing.expectf(t, dismissed, "dismiss leftover: %s", derr)
	roots := make(map[string]i64, context.temp_allocator)
	roots["new1"], roots["new2"] = now - 1, now - 1
	n := atlas_case_source_new_fix_roots(applied, obs.root_session_keys[:], roots)
	total, counted := atlas_cases_add_fix_occurrences(applied, n)
	testing.expect(t, counted && total == 2, "the in-flight scan counts both roots")
	current := cs_case(cid)
	testing.expect_value(t, current.linked_proposal_id, "prop_corr")
	testing.expect_value(t, current.dismissed_at_sessions, 1)
	testing.expect_value(t, current.post_hits, 2)
	testing.expect_value(t, atlas_case_source_new_fix_roots(current, obs.root_session_keys[:], roots), 0)
}

// Finish work captured before a re-apply. Each changed field alone identifies a new window,
// including a same-second brief on a reopened Case that keeps the previous real change id.
@(test)
curator_sweep_stale_verification_after_reapply :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-reapply")
	defer cs_end(&env)
	now := time.time_to_unix(time.now())
	tags := []string{"timestamp", "change", "proposal"}
	for tag in tags {
		cid := cs_applied_case(t, tag, "err:x", 5, 100, now - 9 * 86400)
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
		ok, err := atlas_cases_mark_applied(cid, change, proposal, ts)
		testing.expectf(t, ok, "re-apply %s: %s", tag, err)
		b := cs_case(cid)

		saved, berr := atlas_cases_set_baseline(a, 6, 30)
		testing.expectf(t, !saved && berr == "", "stale baseline (%s): %s", tag, berr)
		_, added := atlas_cases_add_fix_occurrences(a, 2)
		testing.expectf(t, !added, "stale occurrences (%s)", tag)
		wrote, verr := atlas_cases_record_verification(a, "verified", "late", 1, 10, now_override = now, stamp_watermark = true)
		testing.expectf(t, !wrote && verr == "", "stale verdict (%s): %s", tag, verr)
		fresh := cs_case(cid)
		testing.expect_value(t, fresh.status, "applied")
		testing.expect_value(t, fresh.baseline_uses, 0)
		testing.expect_value(t, fresh.post_hits, 0)
		testing.expect_value(t, fresh.verified_ts, 0)
		testing.expect_value(t, fresh.dismissed_at_hits, 0)

		// Unrelated edits and this window's own counter writes do not invalidate B.
		linked, _, _, _ := atlas_cases_set_linked_session(cid, "session", "/tmp/session", now - 1)
		testing.expect(t, linked, "link session")
		saved, _ = atlas_cases_set_baseline(b, 3, 20)
		total, counted := atlas_cases_add_fix_occurrences(b, 1)
		wrote, _ = atlas_cases_record_verification(b, "regressed", "new occurrence", total, 0, now_override = now)
		testing.expect(t, saved && counted && total == 1 && wrote, "current verification")
		testing.expect_value(t, cs_case(cid).linked_session_id, "session")
	}
}

// mark_applied with change id 0 (a fix brief) on a Case already applied by a real change leaves it
// as it is; a real change id still re-applies.
@(test)
curator_sweep_mark_applied_zero_keeps_real_apply :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-ma0")
	defer cs_end(&env)
	now := time.time_to_unix(time.now())
	applied := now - 3 * 86400
	cid := cs_applied_case(t, "ma0", "err:x", 5, 100, applied)
	ok, _ := atlas_cases_set_baseline(cs_case(cid), 6, 30)
	testing.expect(t, ok, "baseline saved")
	before := cs_case(cid)

	ok2, merr := atlas_cases_mark_applied(cid, 0, "prop_fb")
	testing.expectf(t, ok2, "mark_applied 0: %s", merr)
	c := cs_case(cid)
	testing.expect_value(t, c.applied_change_id, u64(4242))
	testing.expect_value(t, c.applied_ts, before.applied_ts)
	testing.expect_value(t, c.baseline_uses, 30)
	testing.expect_value(t, c.linked_proposal_id, before.linked_proposal_id)

	ok3, _ := atlas_cases_mark_applied(cid, 99, "prop_real")
	testing.expect(t, ok3, "real change id")
	c2 := cs_case(cid)
	testing.expect_value(t, c2.applied_change_id, u64(99))
	testing.expect_value(t, c2.baseline_uses, 0)
	testing.expect(t, c2.applied_ts > before.applied_ts, "window restarts for a real change")
}

// A fix brief approved on a reopened Case (regressed after a real change) starts a new verification
// window but keeps the real change id (its Undo data).
@(test)
curator_sweep_mark_applied_zero_on_reopened_keeps_change_id :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-ma0r")
	defer cs_end(&env)
	now := time.time_to_unix(time.now())
	applied := now - 9 * 86400
	cid := cs_applied_case(t, "ma0r", "err:y", 5, 100, applied)
	initial := cs_case(cid)
	ok, _ := atlas_cases_set_baseline(initial, 6, 30)
	testing.expect(t, ok, "baseline saved")
	wrote, _ := atlas_cases_record_verification(initial, "regressed", "regressed", 9, 10, now_override = now - 86400)
	testing.expect(t, wrote, "regressed")

	ok2, merr := atlas_cases_mark_applied(cid, 0, "prop_fb", now, stamp_watermark = true)
	testing.expectf(t, ok2, "mark_applied 0: %s", merr)
	c := cs_case(cid)
	testing.expect_value(t, c.status, "applied")
	testing.expect_value(t, c.applied_change_id, u64(4242))
	testing.expect_value(t, c.applied_ts, now)
	testing.expect_value(t, c.baseline_uses, 0)
	testing.expect_value(t, c.linked_proposal_id, "prop_fb")
	testing.expect(t, c.dismissed_at_hits > 0, "watermark stamped")
}

// Real mixed cards, with one item made ineligible after staging. The two
// promotions and the final archive must see each other's edits to fact.md.
@(private = "file")
CS_Mixed :: struct {
	proposal: Pending_Proposal,
	root, fact, archive, loaded, skill, other, locked: string,
}

@(private = "file")
cs_mixed :: proc(t: ^testing.T, migration: bool) -> (m: CS_Mixed) {
	env := cs_begin(t, "cs-mixed")
	testing.cleanup(t, proc(p: rawptr) {
		memory_write_set_fail_hook(nil)
		cs_end((^IR_Env)(p))
		free(p, runtime.heap_allocator())
	}, new_clone(env, runtime.heap_allocator()))
	m.root = env.data_root
	m.fact = fmt.tprintf("%s/memory/recall/fact.md", env.notes)
	m.archive = fmt.tprintf("%s/memory/ARCHIVE.md", env.notes)
	m.loaded = fmt.tprintf("%s/memory/MEMORY.md", env.notes)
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
	_, err := cs_run(now)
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

// A v1 publication with both arrays populated has odd shape. The largest
// reachable shape is 24,511; one extra optional field takes it to 24,513.
@(private = "file")
cs_mixed_boundary :: proc(t: ^testing.T, migration: bool) {
	context.allocator = runtime.heap_allocator()
	m := cs_mixed(t, migration)
	p := m.proposal
	if len(p.cleanup_items) != 4 do return
	ui := Caller{kind = .UI}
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
	testing.expectf(t, !r.ok && strings.contains(r.error, "capacity"), "expected whole-card refusal: %s %s", r.error, r.data)
	for path, i in paths do testing.expect(t, cs_read(path) == before[i], path)
	testing.expect(t, cs_read(ledger_file_path()) == full, "ledger unchanged")
	testing.expect(t, !os.exists(fmt.tprintf("%s/%s", m.root, LEDGER_BACKUPS_DIR)), "no backup staging")
	pending, found := cs_pending(p.cleanup_op)
	if !testing.expect(t, found && pending.id == p.id && cs_case(p.case_id).status == "change_ready", "still pending") do return

	d.changes[489].linked_change_id = 0
	cs_write(t, ledger_file_path(), ledger_serialize(&d))
	ledger_reset(m.root)
	r = run_command(Proposal_Approve{id = p.id}, ui)
	if !testing.expectf(t, r.ok, "exact fit: %s", r.error) do return
	body := cs_read(ledger_file_path())
	testing.expect(t, json_shape_ok(body, 24_511) && !json_shape_ok(body, 24_510), "last readable shape")
	detail := cs_obj(t, cs_s(cs_obj(t, r.data)["detail"]))
	testing.expect_value(t, cs_int(detail, "archived"), 1)
	testing.expect_value(t, cs_int(detail, migration ? "promoted" : "skills_archived"), 2)
	testing.expect_value(t, cs_case(p.case_id).applied_change_id, u64(migration ? 1009 : 1004))
	if migration {
		testing.expect_value(t, len(cs_arr(detail, "skipped")), 1)
		testing.expect_value(t, cs_read(m.fact), "- [kind:fact v:2 src:user] Visitors now sign in upstairs <!-- ^mem_a1000004 -->\n")
		for id in ([]string{"mem_a1000002", "mem_a1000003"}) do testing.expect(t, strings.contains(cs_read(m.loaded), id), id)
	} else {
		testing.expect_value(t, cs_read(m.locked), before[5])
	}
}

@(test)
curator_sweep_mixed_migration_boundary :: proc(t: ^testing.T) {
	cs_mixed_boundary(t, true)
}

@(test)
curator_sweep_mixed_skills_boundary :: proc(t: ^testing.T) {
	cs_mixed_boundary(t, false)
}

@(private = "file")
cs_mixed_undo :: proc(t: ^testing.T, inject: bool) {
	context.allocator = runtime.heap_allocator()
	m := cs_mixed(t, false)
	p := m.proposal
	ui := Caller{kind = .UI}
	paths := []string{m.fact, m.archive, m.skill, m.other, m.locked, pending_proposals_path(), atlas_cases_path()}
	before := make([]string, len(paths), context.temp_allocator)
	for path, i in paths do before[i] = cs_read(path)
	if inject {
		memory_write_set_fail_hook(proc(path: string) -> bool {
			if !strings.has_suffix(path, "/SKILL.md") do return false
			memory_write_set_fail_hook(nil) // A later skill would succeed; it must not run.
			return true
		})
	}
	r := run_command(Proposal_Approve{id = p.id}, ui)
	memory_write_set_fail_hook(nil)
	if inject {
		testing.expectf(t, !r.ok && strings.contains(r.error, "injected") && strings.contains(r.error, "archived=1") &&
			strings.contains(r.error, "skills_archived=0") && strings.contains(r.error, "change_ids=[4]"), "partial: %s %s", r.error, r.data)
		for i in 2 ..< len(paths) do testing.expect(t, cs_read(paths[i]) == before[i], paths[i])
	} else {
		if !testing.expectf(t, r.ok, "approve: %s", r.error) do return
		for i in 2 ..< 4 do testing.expect(t, strings.contains(cs_read(paths[i]), "status: archived"), paths[i])
		testing.expect_value(t, cs_case(p.case_id).applied_change_id, u64(4))
		_, pending := cs_pending(p.cleanup_op)
		testing.expect(t, !pending, "card removed")
	}
	testing.expect(t, strings.contains(cs_read(m.archive), "mem_a1000001") && cs_read(m.fact) == "", "archive committed")
	ledger_reset(m.root)
	d, ok, err := ledger_parse(cs_read(ledger_file_path()), context.temp_allocator)
	if !testing.expectf(t, ok && !d.groups_invalid && len(d.groups) == (inject ? 1 : 3), "recoverable groups: %s", err) do return
	u := run_command(Ledger_Undo{since_ts = 1}, ui)
	testing.expectf(t, u.ok, "undo: %s", u.error)
	for i in 0 ..< 5 do testing.expect_value(t, cs_read(paths[i]), before[i])
}

@(test)
curator_sweep_mixed_skills_undo :: proc(t: ^testing.T) {
	cs_mixed_undo(t, false)
}

@(test)
curator_sweep_mixed_partial_undo :: proc(t: ^testing.T) {
	cs_mixed_undo(t, true)
}
