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
	sync.lock(&ir_test_mu)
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
	sync.unlock(&ir_test_mu)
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
cs_run :: proc(now: i64, db_path := "", force := true, learning := true) -> (Curator_Sweep_Result, string) {
	return curator_sweep_run(Curator_Sweep_Opts{
		now_s           = now,
		learning_active = learning,
		force           = force,
		db_path         = db_path,
		scope           = Memory_Scope{all_accounts = true, allow_pi = true},
		retention_days  = 90,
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

// Non-panicking JSON lookups (a panicking test would skip cs_end and leave ir_test_mu locked).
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
	vok, verr := atlas_cases_record_verification(cid, "verified", "verified: rate dropped", 1, 18, 12, 20, now - 3600)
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
	_, _ = atlas_cases_record_verification(c0, "verified", "verified", 0, 0, now_override = now - 60)
	rec := cs_sub(cs_obj(t, run_command(Atlas_Cases_List{}, ui).data), "receipts")
	items := cs_arr(rec, "items")
	testing.expect_value(t, cs_int(rec, "verified_count"), 1)
	for it in items {
		o, _ := it.(json.Object)
		testing.expectf(t, cs_int(o, "post_uses") >= 5, "receipt with %v runs", o["post_uses"])
		testing.expect(t, cs_s(o["case_id"]) != c0, "zero-run Case listed")
	}

	// Verification and status transitions are compare-and-set: they never overwrite a moved Case.
	wrote, _ := atlas_cases_record_verification(c0, "regressed", "late", 9, 9, now_override = now)
	testing.expect(t, !wrote, "record_verification only writes while the Case is still applied")
	testing.expect_value(t, cs_case(c0).status, "verified")
	_, _, _ = atlas_cases_upsert(Atlas_Case{case_id = c0, source_kind = "tool_problem", title = "obs"}, now,
		transition = Atlas_Case_Transition{to = "observed", from = {"change_ready"}, expect_linked = true, linked_from = "prop_zero-runs"})
	testing.expect_value(t, cs_case(c0).status, "verified")
	testing.expect_value(t, cs_case(c0).title, "obs")
}

// The weekly curator's hygiene cards (loop v4 X2) and AGENTS.md promotion (X1) were removed: a sweep
// stages neither, and a card an older version staged stays in the queue, refuses approval without
// touching AGENTS.md or the notes, and dismisses.
@(test)
curator_sweep_removed_hygiene_and_promo_cards_refuse_old_ones :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-removed")
	defer cs_end(&env)
	ui := Caller{kind = .UI}
	now := time.time_to_unix(time.now())

	mem := fmt.tprintf("%s/memory", env.notes)
	lesson_path := fmt.tprintf("%s/recall/lesson.md", mem)
	lessons := "- [kind:lesson v:1 src:agent] Prefer the staging cluster for load tests and benchmarks <!-- ^mem_dd000001 -->\n" +
		"- [kind:lesson v:1 src:agent] Prefer the staging cluster for load tests and the benchmarks <!-- ^mem_dd000002 -->\n"
	cs_write(t, lesson_path, lessons)
	repo := cs_git_repo(t, fmt.tprintf("%s/repo", env.root))

	res, err := cs_run(now)
	testing.expect_value(t, err, "")
	testing.expect(t, res.ran, "the pass ran")
	snap, _ := pending_proposals_snapshot(context.temp_allocator)
	testing.expect_value(t, len(snap), 0)

	agents := fmt.tprintf("%s/AGENTS.md", repo)
	orig := "# The user's own AGENTS.md\n"
	cs_write(t, agents, orig)
	mem_ids := make([dynamic]string, context.temp_allocator)
	append(&mem_ids, "mem_dd000001")
	promo, _, perr := pending_proposals_stage(Pending_Proposal{
		kind = "agents_md_promo", signature = proposal_agents_md_promo_signature(repo, "deadbeef"),
		summary = "Promote 1 approved lesson(s)", promo_project_root = repo, promo_expected_digest = "deadbeef",
		promo_diff_preview = "+ - Prefer the staging cluster", promo_mem_ids = mem_ids,
	})
	targets := make([dynamic]string, context.temp_allocator)
	append(&targets, "mem_dd000002")
	items := make([dynamic]string, context.temp_allocator)
	append(&items, "archive:mem_dd000002:1:recall/lesson.md")
	hyg, _, herr := pending_proposals_stage(Pending_Proposal{
		kind = "hygiene_cleanup", signature = proposal_hygiene_signature("archive_stale", targets[:]),
		summary = "Archive 1 unused note", cleanup_op = "archive_stale", cleanup_targets = targets,
		cleanup_preview = "- Prefer the staging cluster", cleanup_items = items,
	})
	if !testing.expectf(t, perr == "" && herr == "" && promo != "" && hyg != "", "stage old cards: %s %s", perr, herr) do return

	for id in ([]string{promo, hyg}) {
		ar := run_command(Proposal_Approve{id = id}, ui)
		testing.expect(t, !ar.ok && strings.contains(ar.error, "removed"), ar.error)
	}
	testing.expect_value(t, cs_read(agents), orig)
	testing.expect_value(t, cs_read(lesson_path), lessons)
	snap, _ = pending_proposals_snapshot(context.temp_allocator)
	testing.expect_value(t, len(snap), 2)
	for id in ([]string{promo, hyg}) do testing.expect(t, run_command(Proposal_Dismiss{id = id}, ui).ok, "an old card dismisses")
	snap, _ = pending_proposals_snapshot(context.temp_allocator)
	testing.expect_value(t, len(snap), 0)
}

@(private = "file")
cs_skill :: proc(t: ^testing.T, name, created_by: string, pinned, locked: bool, first_seen: i64) {
	dir := fmt.tprintf("%s/%s", skills_store_dir(), name)
	os.make_directory_all(dir)
	md := fmt.tprintf("---\nname: %s\ndescription: Synthetic %s skill\nversion: 1\ncreated_by: %s\nstatus: active\nlocked: %v\npinned: %v\nusage_count: 0\nlast_used_ts: 0\n---\n\n1. Run `echo ok`.\n", name, name, created_by, locked, pinned)
	cs_write(t, fmt.tprintf("%s/SKILL.md", dir), md)
	skills_record_first_seen(name, first_seen)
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
	ok, _ := atlas_cases_set_baseline(cid, applied, 6, 30)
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
	ok, _ := atlas_cases_set_baseline(cid, applied, 6, 30)
	testing.expect(t, ok, "baseline saved")
	wrote, _ := atlas_cases_record_verification(cid, "regressed", "regressed", 9, 10, now_override = now - 86400)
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
