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
	sq.bind_int64(st, 4, i64(TOOL_CALLS_SCHEMA_VER))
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

// An applied tool_problem Case whose apply-time baseline is hits/uses (snapshotted by mark_applied).
@(private = "file")
cs_applied_case :: proc(t: ^testing.T, tag, err_sig: string, hits, uses: int, applied_ts: i64, normalizer_ver := 0, source_kind := "tool_problem") -> string {
	cid := atlas_case_make_id("tool_problem", {tag})
	_, _, uerr := atlas_cases_upsert(Atlas_Case{
		case_id        = cid,
		source_kind    = source_kind,
		severity_tier  = source_kind == "hygiene" ? ATLAS_CASE_TIER_HYGIENE : ATLAS_CASE_TIER_FRICTION,
		status         = "change_ready",
		title          = fmt.tprintf("Case %s", tag),
		target_kind    = "tool",
		target_name    = err_sig,
		counter_query  = fmt.tprintf("detector=recurring_failure;key=%s", err_sig),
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
@(test)
curator_sweep_rate_normalised_verification_verdicts :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_begin(t, "cs-verify")
	defer cs_end(&env)

	now := time.time_to_unix(time.now())
	db_path := fmt.tprintf("%s/index.db", env.root)
	db, oerr := memory_open_db(db_path)
	if !testing.expectf(t, oerr == "" && db != nil, "memory_open_db: %s", oerr) do return
	s1 := cs_source(db, "/tmp/cs-s1.jsonl", now)
	s2 := cs_source(db, "/tmp/cs-s2.jsonl", now)
	post := (now - 5 * 86400) * 1000
	cs_call(db, s1, post, "bash:ls", "", 20)
	cs_call(db, s2, post, "bash:ls", "", 20)
	cs_call(db, s1, post, "bash:make", "err:worse_after", 10) // 10 / 50 = 0.20
	sq.close(db)

	applied := now - 10 * 86400
	c_schema := cs_applied_case(t, "schema", "err:fixed_schema", 10, 100, applied, normalizer_ver = TOOL_CALLS_SCHEMA_VER - 1)
	c_verified := cs_applied_case(t, "verified", "err:fixed_ok", 10, 100, applied) // 0.10 -> 0.00
	c_regressed := cs_applied_case(t, "regressed", "err:worse_after", 5, 100, applied) // 0.05 -> 0.20
	c_hygiene := cs_applied_case(t, "hygiene", "dedup", 3, 3, applied, source_kind = "hygiene")
	c_young := cs_applied_case(t, "young", "err:fixed_ok", 10, 100, now - 3 * 86400)

	res, err := cs_run(now, db_path = db_path)
	testing.expect_value(t, err, "")
	testing.expect(t, res.ran, "weekly pass ran")
	testing.expect_value(t, cs_case(c_schema).status, "inconclusive")
	testing.expect(t, strings.contains(cs_case(c_schema).verified_summary, "normalizer"), cs_case(c_schema).verified_summary)
	v := cs_case(c_verified)
	testing.expect_value(t, v.status, "verified")
	testing.expect_value(t, v.post_hits, 0)
	testing.expect_value(t, v.post_uses, 50)
	r := cs_case(c_regressed)
	testing.expect_value(t, r.status, "regressed")
	testing.expect(t, atlas_case_is_open_status(r.status), "regressed Case reopens")
	testing.expect_value(t, r.applied_change_id, u64(4242))
	testing.expect_value(t, r.linked_proposal_id, "prop_regressed")
	testing.expect_value(t, r.post_hits, 10)
	testing.expect_value(t, cs_case(c_hygiene).status, "unverifiable")
	testing.expect_value(t, cs_case(c_young).status, "applied") // < 7 days: not evaluated yet
	testing.expect_value(t, res.awaiting, 1)

	// Receipts (verified in the last 14 days, before -> after) in atlas_cases_list and atlas_overview.
	ui := Caller{kind = .UI}
	lr := run_command(Atlas_Cases_List{}, ui)
	testing.expect(t, lr.ok, lr.error)
	rec := cs_obj(t, lr.data)["receipts"].(json.Object)
	testing.expect_value(t, int(rec["verified_count"].(json.Integer)), 1)
	items := rec["items"].(json.Array)
	testing.expect_value(t, len(items), 1)
	if len(items) == 1 {
		it := items[0].(json.Object)
		testing.expect_value(t, string(it["case_id"].(json.String)), c_verified)
		testing.expect_value(t, int(it["baseline_hits"].(json.Integer)), 10)
		testing.expect_value(t, int(it["post_uses"].(json.Integer)), 50)
	}
	ov := run_command(Atlas_Overview{}, ui)
	testing.expect(t, ov.ok, ov.error)
	testing.expect(t, strings.contains(ov.data, fmt.tprintf(`"receipts":{{"window_days":14,"verified_count":1`)), ov.data)

	// Uses < 5: waits inside the window (day 8), forced inconclusive by day 14.
	db2_path := fmt.tprintf("%s/sparse.db", env.root)
	db2, oerr2 := memory_open_db(db2_path)
	if !testing.expectf(t, oerr2 == "" && db2 != nil, "memory_open_db: %s", oerr2) do return
	s3 := cs_source(db2, "/tmp/cs-s3.jsonl", now)
	cs_call(db2, s3, (now - 2 * 86400) * 1000, "bash:ls", "", 2)
	sq.close(db2)
	c_few_wait := cs_applied_case(t, "few-wait", "err:sparse", 10, 100, now - 8 * 86400)
	c_few_final := cs_applied_case(t, "few-final", "err:sparse", 10, 100, now - 15 * 86400)
	_, err2 := cs_run(now, db_path = db2_path)
	testing.expect_value(t, err2, "")
	testing.expect_value(t, cs_case(c_few_wait).status, "applied")
	ff := cs_case(c_few_final)
	testing.expect_value(t, ff.status, "inconclusive")
	testing.expect(t, strings.contains(ff.verified_summary, "uses"), ff.verified_summary)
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
	testing.expect_value(t, cs_case(p.case_id).source_kind, "hygiene")
	testing.expect_value(t, cs_case(p.case_id).severity_tier, ATLAS_CASE_TIER_HYGIENE)
	testing.expect_value(t, cs_case(p.case_id).status, "change_ready")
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
	detail := cs_obj(t, string(det["detail"].(json.String)))
	cid := u64(detail["change_id"].(json.Integer))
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
	inv := cs_obj(t, lr.data)["curator_inventory"].(json.Object)
	testing.expect_value(t, int(inv["skills"].(json.Integer)), 3)
	testing.expect_value(t, int(inv["papercuts"].(json.Integer)), 1)
	testing.expect_value(t, i64(inv["ts"].(json.Integer)), now)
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
	n_lessons := 0
	for ci in p.cleanup_items {
		if strings.has_prefix(ci, "lesson:") {
			n_lessons += 1
			testing.expect_value(t, ci, "lesson:mem_ef000001:1:err_sig=git:non_fast_forward")
		}
	}
	testing.expect_value(t, n_lessons, 1)
	testing.expect(t, strings.contains(p.cleanup_preview, "Keyed lesson (err_sig=git:non_fast_forward) ^mem_ef000001"), p.cleanup_preview)

	ar := run_command(Proposal_Approve{id = p.id}, ui)
	testing.expectf(t, ar.ok, "approve migration: %s", ar.error)
	tl, has_tl := cs_pending("triggered_lesson")
	testing.expect(t, has_tl, "keyed lesson staged through the triggered_lesson kind")
	testing.expect_value(t, tl.trigger_kind, "err_sig")
	testing.expect_value(t, tl.trigger_key, "git:non_fast_forward")
	// The two unkeyed agent notes were archived (dead prose), the keyed one stays until its lesson is approved.
	lesson := cs_read(fmt.tprintf("%s/recall/lesson.md", mem))
	testing.expect(t, strings.contains(lesson, "mem_ef000001"), lesson)
	testing.expect(t, !strings.contains(lesson, "mem_ef000002") && !strings.contains(lesson, "mem_ef000003"), lesson)

	// Not offered again on a later scan.
	cs_run(now + 8 * 86400, db_path = db_path)
	_, again := cs_pending("migrate_recall")
	testing.expect(t, !again, "migration card is first-scan only")
}
