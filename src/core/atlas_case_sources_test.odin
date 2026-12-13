package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:slice"
import "core:strings"
import "core:testing"
import "core:time"
import sq "../sqlite"

@(private = "file")
Cs_Env :: struct {
	root, notes, proj: string,
	prev_home, prev_home_dir: string,
	prev_learns, prev_paused: bool,
	prev_data_env:          string,
}

@(private = "file")
cs_setup :: proc(tag: string) -> Cs_Env {
	heap := runtime.heap_allocator()
	tmp_raw, _ := os.temp_dir(context.temp_allocator)
	tmp := strings.trim_right(tmp_raw, "/")
	if r := fs_real(tmp); r != "" do tmp = strings.trim_right(r, "/")
	root := fmt.aprintf("%s/dh-casesrc-%s-%d", tmp, tag, time.now()._nsec, allocator = heap)
	os.make_directory_all(root)
	if r := fs_real(root); r != "" do root = strings.clone(strings.trim_right(r, "/"), heap)
	env := Cs_Env{
		root = root, notes = fmt.aprintf("%s/notes", root, allocator = heap), proj = fmt.aprintf("%s/proj", root, allocator = heap),
		prev_home = home_root, prev_home_dir = state.settings.home_dir,
		prev_learns = state.settings.atlas_learns, prev_paused = state.settings.learning_paused,
	}
	os.make_directory_all(fmt.tprintf("%s/memory/recall", env.notes))
	os.make_directory_all(env.proj)
	// Each test gets its own data dir (memory index): the process-wide fake HOME is shared by
	// every test in the binary, and the correction groups span the whole index.
	env.prev_data_env = os.get_env("DECKHAND_DATA_DIR", heap)
	ddir := fmt.tprintf("%s/data", root)
	os.make_directory_all(ddir)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	home_root = root
	state.settings.home_dir = env.notes
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	atlas_cases_reset_for_test()
	atlas_case_sources_reset_for_test()
	skills_snapshot_reset_for_test()
	return env
}

@(private = "file")
cs_teardown :: proc(env: ^Cs_Env) {
	if env.prev_data_env != "" do os.set_env("DECKHAND_DATA_DIR", env.prev_data_env)
	else do os.unset_env("DECKHAND_DATA_DIR")
	home_root = env.prev_home
	state.settings.home_dir = env.prev_home_dir
	state.settings.atlas_learns = env.prev_learns
	state.settings.learning_paused = env.prev_paused
	atlas_cases_reset_for_test()
	atlas_case_sources_reset_for_test()
	skills_snapshot_reset_for_test()
	_ = os.remove_all(env.root)
}

@(private = "file")
cs_insert_src :: proc(db: ^sq.DB, path, proj, harness: string, mtime_s: i64) -> (i64, string) {
	sid_num := memory_source_id_for_path(path)
	sess_id := memory_session_id(path, context.temp_allocator)
	st, err := sq.prepare_any(db, `
		INSERT OR REPLACE INTO sources(path, source_id, kind, harness, account_id, account_label, project_path, canonical_project, project_root,
			session_id, parent_session_id, subagent_run, is_subagent, tool_calls_ver, title, turn_count, chunks_complete, skipped_oversized_lines,
			episode_summary, mtime_ns, size, inode, updated_at)
		VALUES (?1, ?2, 'transcript', ?3, '', '', ?4, ?4, ?4, ?5, '', '', 0, ?6, 'test', 8, 1, 0, '', ?7, 200, 1, ?7)`)
	if err == "" && st != nil {
		sq.bind_text(st, 1, path); sq.bind_int64(st, 2, sid_num); sq.bind_text(st, 3, harness); sq.bind_text(st, 4, proj)
		sq.bind_text(st, 5, sess_id); sq.bind_int64(st, 6, i64(TOOL_CALLS_NORMALIZER_VER)); sq.bind_int64(st, 7, mtime_s * 1_000_000_000)
		_ = sq.step(st); sq.finalize(st)
	}
	return sid_num, sess_id
}

@(private = "file")
cs_insert_user_chunk :: proc(db: ^sq.DB, path, sess_id, body: string, turn: int) {
	st, err := sq.prepare_any(db, `INSERT INTO chunks(chunk_id, source_path, session_id, kind, harness, account_id, account_label, project_path, canonical_project, role, date, title, start_pos, end_pos, body)
		VALUES (?1, ?2, ?3, 'transcript', 'pi', '', '', '', '', 'user', '2026-01-01', 'test', ?4, ?4, ?5)`)
	if err == "" && st != nil {
		sq.bind_text(st, 1, fmt.tprintf("%s-%d", path, turn)); sq.bind_text(st, 2, path); sq.bind_text(st, 3, sess_id)
		sq.bind_int64(st, 4, i64(turn)); sq.bind_text(st, 5, fmt.tprintf("User: %s", body))
		_ = sq.step(st); sq.finalize(st)
	}
}

@(private = "file")
cs_insert_tc :: proc(db: ^sq.DB, src_id, ts_ms: i64, turn: int, is_error, benign: bool, bridge_hash: i64 = 0) {
	st, err := sq.prepare_any(db, `INSERT INTO tool_calls(source_id, ts_ms, call_id_hash, is_bridge_id, model_id, tool_id, op_id, arg_hash, is_error, is_benign_err, err_sig_id, duration_ms, dur_reliable, retry_pos, turn_idx, is_polling)
		VALUES (?1, ?2, ?3, ?4, 0, 0, 0, 1, ?5, ?6, 0, 500, 1, 0, ?7, 0)`)
	if err == "" && st != nil {
		sq.bind_int64(st, 1, src_id); sq.bind_int64(st, 2, ts_ms); sq.bind_int64(st, 3, bridge_hash); sq.bind_int64(st, 4, bridge_hash != 0 ? 1 : 0)
		sq.bind_int64(st, 5, is_error ? 1 : 0); sq.bind_int64(st, 6, benign ? 1 : 0); sq.bind_int64(st, 7, i64(turn))
		_ = sq.step(st); sq.finalize(st)
	}
}

// recurring_correction: >= 3 distinct ROOT sessions; a Claude bridge mirror twin of a pi session
// collapses into its root, so two roots + a twin never make a Case, while a third real root does.
@(test)
atlas_case_sources_recurring_correction_roots :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_setup("corr")
	defer cs_teardown(&env)
	db, oerr := memory_open_db(memory_db_path(context.temp_allocator))
	if !testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr) do return
	defer sq.close(db)
	now_s := time.time_to_unix(time.now())
	corr := []string{
		"No, don't use npm here, always use pnpm for installing packages",
		"Please don't use npm, use pnpm for installing packages in this repo",
		"Stop, don't use npm for installing packages; use pnpm instead",
	}
	// Root A (pi) + its Claude bridge mirror twin (same correction), root B (pi).
	pa := fmt.tprintf("%s/a.jsonl", env.proj)
	ida, sa := cs_insert_src(db, pa, env.proj, "pi", now_s - 3600)
	cs_insert_user_chunk(db, pa, sa, corr[0], 2)
	cs_insert_tc(db, ida, (now_s - 3600) * 1000, 1, false, false, bridge_hash = 777001)
	pm := fmt.tprintf("%s/a-mirror.jsonl", env.proj)
	idm, sm := cs_insert_src(db, pm, env.proj, "claude", now_s - 3500)
	cs_insert_user_chunk(db, pm, sm, corr[0], 2)
	cs_insert_tc(db, idm, (now_s - 3500) * 1000, 1, false, false, bridge_hash = 777001)
	pb := fmt.tprintf("%s/b.jsonl", env.proj)
	_, sb := cs_insert_src(db, pb, env.proj, "pi", now_s - 7200)
	cs_insert_user_chunk(db, pb, sb, corr[1], 3)
	// Unrelated non-correction chatter never counts.
	cs_insert_user_chunk(db, pb, sb, "Thanks, looks great", 5)

	atlas_case_sources_capture()
	n, _, err := atlas_case_sources_sync(db, now_s, nil, force = true)
	testing.expectf(t, err == "", "sync: %s", err)
	testing.expect_value(t, n, 0)
	cases0, _ := atlas_cases_list("", "recurring_correction")
	testing.expect_value(t, len(cases0), 0)

	pc := fmt.tprintf("%s/c.jsonl", env.proj)
	_, sc := cs_insert_src(db, pc, env.proj, "pi", now_s - 9000)
	cs_insert_user_chunk(db, pc, sc, corr[2], 4)
	n, _, err = atlas_case_sources_sync(db, now_s, nil, force = true)
	testing.expectf(t, err == "" && n == 1, "third root creates one Case: n=%d err=%s", n, err)
	cases1, _ := atlas_cases_list("", "recurring_correction")
	if testing.expect_value(t, len(cases1), 1) {
		c := cases1[0]
		testing.expect_value(t, c.distinct_root_sessions, 3)
		testing.expect_value(t, c.severity_tier, 2)
		testing.expect_value(t, c.status, "observed")
		testing.expect(t, strings.has_prefix(c.case_id, "case_corr_"), "case id prefix")
		testing.expect(t, len(c.evidence_refs) == 3, "one evidence ref per root")
		// Stable: re-running changes nothing, and an investigating status is preserved.
		_, _ = atlas_cases_begin_investigation(c.case_id)
		n2, _, _ := atlas_case_sources_sync(db, now_s, nil, force = true)
		testing.expect_value(t, n2, 0)
		again, _, _ := atlas_cases_get(c.case_id)
		testing.expect_value(t, again.status, "investigating")
		// Muted Cases are left untouched even with new evidence.
		_, _ = atlas_cases_end_investigation(c.case_id, "", "", "", "")
		_, _, _ = rejection_mute_case(c.case_id, c.summary, "test mute", 2, 0)
		pd := fmt.tprintf("%s/d.jsonl", env.proj)
		_, sd := cs_insert_src(db, pd, env.proj, "pi", now_s - 9500)
		cs_insert_user_chunk(db, pd, sd, corr[1], 2)
		n3, _, _ := atlas_case_sources_sync(db, now_s, nil, force = true)
		testing.expect_value(t, n3, 0)
		muted_c, _, _ := atlas_cases_get(c.case_id)
		testing.expect_value(t, muted_c.distinct_root_sessions, 3)
	}
	// Throttle: without force a second run inside the interval does nothing.
	n4, _, _ := atlas_case_sources_sync(db, now_s + 10, nil)
	testing.expect_value(t, n4, 0)
	// Learning off: no work at all.
	state.settings.atlas_learns = false
	n5, _, _ := atlas_case_sources_sync(db, now_s, nil, force = true)
	testing.expect_value(t, n5, 0)
}

@(private = "file")
cs_write_transcript :: proc(path, skill_md_path: string, passive_only: bool) {
	read_call := passive_only ? `{"type":"toolCall","id":"r1","name":"bash","arguments":{"command":"ls"}}` : fmt.tprintf(`{{"type":"toolCall","id":"r1","name":"read","arguments":{{"path":%q}}}}`, skill_md_path)
	lines := fmt.tprintf(
		`{{"type":"session","id":"s"}}` + "\n" +
		`{{"type":"message","message":{{"role":"user","content":[{{"type":"text","text":"deploy the widget [skill:widget-deploy] see %s"}}]}}}}` + "\n" +
		`{{"type":"message","message":{{"role":"assistant","content":[{{"type":"text","text":"Reading the skill"}},%s]}}}}` + "\n" +
		`{{"type":"message","message":{{"role":"toolResult","toolCallId":"r1","toolName":"read","isError":false,"content":[{{"type":"text","text":"1. Run widget-cli"}}]}}}}` + "\n" +
		`{{"type":"message","message":{{"role":"user","content":[{{"type":"text","text":"go on"}}]}}}}` + "\n" +
		`{{"type":"message","message":{{"role":"assistant","content":[{{"type":"text","text":"Running"}},{{"type":"toolCall","id":"c1","name":"bash","arguments":{{"command":"widget-cli run"}}}}]}}}}` + "\n" +
		`{{"type":"message","message":{{"role":"toolResult","toolCallId":"c1","toolName":"bash","isError":true,"content":[{{"type":"text","text":"widget failure"}}]}}}}` + "\n" +
		`{{"type":"message","message":{{"role":"user","content":[{{"type":"text","text":"Try again"}}]}}}}` + "\n",
		skill_md_path, read_call)
	_ = os.write_entire_file(path, transmute([]u8)lines)
}

// skill_friction: a managed SKILL.md read followed within 4 turns by a cost-bearing failure in
// >= 2 root sessions; passive `[skill:...]` recall tags / paths in prompts never count; benign
// failures never count.
@(test)
atlas_case_sources_skill_friction :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_setup("skfr")
	defer cs_teardown(&env)
	defer memory_sync_reset()
	w, _ := skill_write_apply(Skill_Write{op = "add", name = "widget-deploy", description = "Widget deploy checklist", body = "1. Run `widget-cli check`.\n2. Run `widget-cli run`."}, Caller{kind = .UI})
	if !testing.expectf(t, w.ok, "add skill: %s", w.error) do return
	// The skill write starts an index sync that would prune our manually inserted transcripts.
	if !testing.expect(t, memory_sync_wait_refresh(), "skill index sync timed out") do return
	skills_snapshot_reset_for_test()
	skill_md := fmt.tprintf("%s/skills/widget-deploy/SKILL.md", env.notes)

	db, oerr := memory_open_db(memory_db_path(context.temp_allocator))
	if !testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr) do return
	defer sq.close(db)
	now_s := time.time_to_unix(time.now())
	mk :: proc(db: ^sq.DB, env: ^Cs_Env, name, skill_md: string, passive, benign: bool, now_s: i64) {
		p := fmt.tprintf("%s/%s.jsonl", env.proj, name)
		cs_write_transcript(p, skill_md, passive)
		id, _ := cs_insert_src(db, p, env.proj, "pi", now_s - 600)
		cs_insert_tc(db, id, (now_s - 600) * 1000, 2, true, benign)
	}
	// One real root + one passive-only root + one benign-failure root: no Case.
	mk(db, &env, "real1", skill_md, false, false, now_s)
	mk(db, &env, "passive1", skill_md, true, false, now_s)
	mk(db, &env, "passive2", skill_md, true, false, now_s)
	mk(db, &env, "benign1", skill_md, false, true, now_s)
	atlas_case_sources_capture()
	_, f0, err := atlas_case_sources_sync(db, now_s, nil, force = true)
	testing.expectf(t, err == "" && f0 == 0, "passive recall / benign never count: f=%d err=%s", f0, err)
	cases0, _ := atlas_cases_list("", "skill_friction")
	testing.expect_value(t, len(cases0), 0)

	mk(db, &env, "real2", skill_md, false, false, now_s)
	_, f1, err1 := atlas_case_sources_sync(db, now_s, nil, force = true)
	testing.expectf(t, err1 == "" && f1 == 1, "two real roots stage one Case: f=%d err=%s", f1, err1)
	cases1, _ := atlas_cases_list("", "skill_friction")
	if testing.expect_value(t, len(cases1), 1) {
		c := cases1[0]
		testing.expect_value(t, c.target_kind, "skill")
		testing.expect_value(t, c.target_name, "widget-deploy")
		testing.expect_value(t, c.severity_tier, 2)
		testing.expect_value(t, c.distinct_root_sessions, 2)
		testing.expect(t, len(c.evidence_refs) == 2, "refs to both roots")
	}

	// Unit: only tool-call notes count; a Skill-tool call needs a managed SKILL.md.
	used := make([dynamic]string, 0, 2, context.temp_allocator)
	roots := []string{fmt.tprintf("%s/skills", env.notes)}
	atlas_skill_uses_in_note(fmt.tprintf("[tool_result: read ok] see %s", skill_md), roots, &used)
	atlas_skill_uses_in_note("User: [skill:widget-deploy]", roots, &used)
	atlas_skill_uses_in_note(`[tool_call: Skill] {"skill":"unknown-skill"}`, roots, &used)
	testing.expect_value(t, len(used), 0)
	atlas_skill_uses_in_note(`[tool_call: Skill] {"skill":"widget-deploy"}`, roots, &used)
	testing.expect_value(t, len(used), 1)
	atlas_skill_uses_in_note(fmt.tprintf(`[tool_call: read] {{"path":%q}}`, skill_md), roots, &used)
	testing.expect_value(t, len(used), 1) // same slug deduplicated
}

// Round 1 P1 #2: a source Case changes only on new evidence. A shrinking root set never reopens
// a user-resolved Case or bumps updated_ts; a genuinely new root reopens it. Both zero-LLM kinds
// are auto-retired like tool_problem Cases when unseen for ATLAS_PROB_RESOLVE_DAYS.
@(test)
atlas_case_sources_reopen_only_on_new_roots_and_stale_retire :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_setup("reopen")
	defer cs_teardown(&env)
	db, oerr := memory_open_db(memory_db_path(context.temp_allocator))
	if !testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr) do return
	defer sq.close(db)
	now_s := time.time_to_unix(time.now())
	// The same correction in every root keeps the group's representative text (and so the Case) stable.
	corr := "No, don't use npm here, always use pnpm for installing packages"
	paths := make([dynamic]string, 0, 6, context.temp_allocator)
	add_root :: proc(db: ^sq.DB, env: ^Cs_Env, paths: ^[dynamic]string, i: int, text: string, now_s: i64) {
		p := fmt.tprintf("%s/r%d.jsonl", env.proj, i)
		_, sid := cs_insert_src(db, p, env.proj, "pi", now_s - 3600 - i64(i) * 60)
		cs_insert_user_chunk(db, p, sid, text, 2)
		append(paths, p)
	}
	for i in 0 ..< 4 do add_root(db, &env, &paths, i, corr, now_s)
	atlas_case_sources_capture()
	n, _, err := atlas_case_sources_sync(db, now_s, nil, force = true)
	if !testing.expectf(t, err == "" && n == 1, "four roots create one Case: n=%d err=%s", n, err) do return
	cases, _ := atlas_cases_list("", "recurring_correction")
	if !testing.expect_value(t, len(cases), 1) do return
	cid := cases[0].case_id
	keys := cases[0].root_session_keys
	for i in 1 ..< len(keys) do testing.expectf(t, keys[i - 1] < keys[i], "root keys stored sorted: %v", keys)

	// The user resolves it; a later scan with one root fewer changes nothing.
	_, _ = atlas_cases_record_verdict(cid, "resolved", "user_resolved", now_override = now_s + 10)
	before, _, _ := atlas_cases_get(cid)
	st, perr := sq.prepare_any(db, `DELETE FROM chunks WHERE source_path = ?1`)
	if !testing.expectf(t, perr == "" && st != nil, "prepare delete: %s", perr) do return
	sq.bind_text(st, 1, paths[3]); _ = sq.step(st); sq.finalize(st)
	n, _, err = atlas_case_sources_sync(db, now_s + 60, nil, force = true)
	testing.expectf(t, err == "" && n == 0, "a shrink writes nothing: n=%d err=%s", n, err)
	after, _, _ := atlas_cases_get(cid)
	testing.expect_value(t, after.status, "resolved")
	testing.expect_value(t, after.updated_ts, before.updated_ts)

	// A genuinely new root reopens it.
	add_root(db, &env, &paths, 4, corr, now_s)
	n, _, err = atlas_case_sources_sync(db, now_s + 120, nil, force = true)
	testing.expectf(t, err == "" && n == 1, "a new root writes once: n=%d err=%s", n, err)
	reopened, _, _ := atlas_cases_get(cid)
	testing.expect_value(t, reopened.status, "observed")

	// Stale retire: unseen for ATLAS_PROB_RESOLVE_DAYS, both zero-LLM kinds retire like tool_problem.
	_, _, uerr := atlas_cases_upsert(Atlas_Case{
		case_id = "case_skfr_0123456789ab", source_kind = "skill_friction", severity_tier = 2, status = "observed",
		title = "skill friction", target_kind = "skill", target_name = "widget-deploy", last_seen_ts = now_s - 3600,
	}, now_override = now_s)
	testing.expectf(t, uerr == "", "upsert friction case: %s", uerr)
	later := now_s + i64(ATLAS_PROB_RESOLVE_DAYS + 1) * 86400
	_, serr := atlas_cases_sync_from_problems(nil, []Atlas_Problem{}, 100, later, TOOL_CALLS_NORMALIZER_VER)
	testing.expectf(t, serr == "", "sync from problems: %s", serr)
	for id in ([]string{cid, "case_skfr_0123456789ab"}) {
		c, _, _ := atlas_cases_get(id)
		testing.expectf(t, c.status == "resolved" && c.auto_retired_ts == later, "%s auto-retired (status=%s auto_retired_ts=%d)", id, c.status, c.auto_retired_ts)
	}
	// Re-detection with no new root keeps it retired; a new root reopens it.
	n, _, _ = atlas_case_sources_sync(db, now_s + 180, nil, force = true)
	testing.expect_value(t, n, 0)
	still, _, _ := atlas_cases_get(cid)
	testing.expect_value(t, still.status, "resolved")
	add_root(db, &env, &paths, 5, corr, now_s)
	n, _, _ = atlas_case_sources_sync(db, now_s + 240, nil, force = true)
	testing.expect_value(t, n, 1)
	back, _, _ := atlas_cases_get(cid)
	testing.expectf(t, back.status == "observed" && back.auto_retired_ts == 0, "a new root reopens an auto-retired Case (status=%s auto_retired_ts=%d)", back.status, back.auto_retired_ts)

	// A verified fix's link is history, not a pending card. Recurrence preserves it.
	ok, why := atlas_cases_mark_applied(cid, 42, "prop_1", now_s + 300)
	if !testing.expectf(t, ok, "apply: %s", why) do return
	ok, why = atlas_cases_record_verdict(cid, "verified", "verified", now_override = now_s + 360)
	if !testing.expectf(t, ok, "verify: %s", why) do return
	add_root(db, &env, &paths, 6, corr, now_s)
	n, _, err = atlas_case_sources_sync(db, now_s + 420, nil, force = true)
	if !testing.expectf(t, err == "" && n == 1, "reopen verified: n=%d err=%s", n, err) do return
	recurred, _, _ := atlas_cases_get(cid)
	testing.expect_value(t, recurred.status, "observed")
	testing.expect_value(t, recurred.linked_proposal_id, "prop_1")
	testing.expect_value(t, recurred.applied_change_id, u64(42))

	// The same persisted link would be stale if withdrawing a staged proposal.
	staged := recurred
	staged.status = "change_ready"
	testing.expect(t, !atlas_case_transition_check(staged, recurred, "prop_1"), "withdrawal must clear the link")
}

// Round 2 P2 #1: growth is judged against the full root set, also beyond the 32 stored keys (a
// new root sorting after them still counts); a shrink that slides an old root into the stored
// range is not growth.
@(test)
atlas_case_source_next_status_full_set_growth :: proc(t: ^testing.T) {
	defer free_all(context.temp_allocator)
	all := make([dynamic]string, 0, 41, context.temp_allocator)
	for i in 0 ..< 40 do append(&all, fmt.tprintf("sess_k%02d", i))
	stored := make([dynamic]string, 0, 32, context.temp_allocator)
	for k in all[:ATLAS_CASES_MAX_ROOT_SESSIONS] do append(&stored, k)
	cur := Atlas_Case{case_id = "case_corr_aaaaaaaaaaaa", status = "resolved", root_session_keys = stored, distinct_root_sessions = 40}

	_, w0 := atlas_case_source_next_status(cur, true, all[:])
	testing.expect(t, !w0, "the same 40 roots are not growth")
	grown := make([dynamic]string, 0, 41, context.temp_allocator)
	for k in all do append(&grown, k)
	append(&grown, "sess_zz_new") // sorts after every stored key
	s1, w1 := atlas_case_source_next_status(cur, true, grown[:])
	testing.expectf(t, w1 && s1 == "observed", "a 41st root sorting last is growth and reopens (write=%v status=%s)", w1, s1)
	_, w2 := atlas_case_source_next_status(cur, true, all[1:])
	testing.expect(t, !w2, "a shrink that slides root 33 into the stored range is not growth")
	inrange := make([dynamic]string, 0, 41, context.temp_allocator)
	for k in all do append(&inrange, k)
	append(&inrange, "sess_k15a")
	slice.sort(inrange[:]) // scans pass the full set sorted
	_, w3 := atlas_case_source_next_status(cur, true, inrange[:])
	testing.expect(t, w3, "a new key inside the stored range is growth")
	three := make([dynamic]string, 0, 3, context.temp_allocator)
	for k in all[:3] do append(&three, k)
	small := Atlas_Case{case_id = "case_corr_bbbbbbbbbbbb", status = "observed", root_session_keys = three, distinct_root_sessions = 3}
	s4, w4 := atlas_case_source_next_status(small, true, []string{"sess_k00", "sess_k01", "sess_k02", "sess_zz_new"})
	testing.expect(t, w4 && s4 == "observed", "an untruncated set grows by any new key")
}

// Round 2 P2 #1: ongoing activity in the same root sessions advances last_seen_ts silently (no
// status or updated_ts change) so the Case is not retired; a pattern whose newest evidence is
// already past the retire threshold is never created.
@(test)
atlas_case_sources_recency_keeps_alive_and_stale_never_created :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_setup("recency")
	defer cs_teardown(&env)
	db, oerr := memory_open_db(memory_db_path(context.temp_allocator))
	if !testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr) do return
	defer sq.close(db)
	now_s := time.time_to_unix(time.now())
	corr := "No, don't use npm here, always use pnpm for installing packages"

	// Stale: every root's newest evidence is 10 days old -> no Case.
	for i in 0 ..< 3 {
		p := fmt.tprintf("%s/old%d.jsonl", env.proj, i)
		_, sid := cs_insert_src(db, p, env.proj, "pi", now_s - 10 * 86400 - i64(i) * 60)
		cs_insert_user_chunk(db, p, sid, corr, 2)
	}
	atlas_case_sources_capture()
	n, _, err := atlas_case_sources_sync(db, now_s, nil, force = true)
	testing.expectf(t, err == "" && n == 0, "a stale pattern is not created: n=%d err=%s", n, err)
	c0, _ := atlas_cases_list("", "recurring_correction")
	testing.expect_value(t, len(c0), 0)

	// Fresh pattern: created. Then the same roots keep producing evidence.
	paths := make([dynamic]string, 0, 3, context.temp_allocator)
	for i in 0 ..< 3 {
		p := fmt.tprintf("%s/old%d.jsonl", env.proj, i)
		_, _ = cs_insert_src(db, p, env.proj, "pi", now_s - 3600 - i64(i) * 60)
		append(&paths, p)
	}
	n, _, err = atlas_case_sources_sync(db, now_s, nil, force = true)
	if !testing.expectf(t, err == "" && n == 1, "fresh roots create the Case: n=%d err=%s", n, err) do return
	cases, _ := atlas_cases_list("", "recurring_correction")
	if !testing.expect_value(t, len(cases), 1) do return
	cid := cases[0].case_id
	before := cases[0]
	later := now_s + 5 * 86400
	_, _ = cs_insert_src(db, paths[0], env.proj, "pi", later)
	n, _, err = atlas_case_sources_sync(db, later, nil, force = true)
	testing.expectf(t, err == "" && n == 0, "same roots write no Case update: n=%d err=%s", n, err)
	after, _, _ := atlas_cases_get(cid)
	testing.expect_value(t, after.last_seen_ts, later)
	testing.expect_value(t, after.updated_ts, before.updated_ts)
	testing.expect_value(t, after.status, "observed")
	// 9 days after creation (but 4 after the latest activity): not retired.
	_, serr := atlas_cases_sync_from_problems(nil, []Atlas_Problem{}, 100, now_s + 9 * 86400, TOOL_CALLS_NORMALIZER_VER)
	testing.expectf(t, serr == "", "sync from problems: %s", serr)
	alive, _, _ := atlas_cases_get(cid)
	testing.expect_value(t, alive.status, "observed")
}

// No-counter source Case with an approved fix (change id 0): a new root whose evidence is within
// 24h of the fix is ignored; one after applied_ts + 24h ends verification early as regressed.
@(test)
atlas_case_sources_new_root_after_fix_regresses :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_setup("fixregress")
	defer cs_teardown(&env)
	db, oerr := memory_open_db(memory_db_path(context.temp_allocator))
	if !testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr) do return
	defer sq.close(db)
	now_s := time.time_to_unix(time.now()) - 5 * 86400
	corr := "No, don't use npm here, always use pnpm for installing packages"
	add_root :: proc(db: ^sq.DB, env: ^Cs_Env, i: int, text: string, mtime_s: i64) {
		p := fmt.tprintf("%s/fr%d.jsonl", env.proj, i)
		_, sid := cs_insert_src(db, p, env.proj, "pi", mtime_s)
		cs_insert_user_chunk(db, p, sid, text, 2)
	}
	for i in 0 ..< 4 do add_root(db, &env, i, corr, now_s - 3600 - i64(i) * 60)
	atlas_case_sources_capture()
	n, _, err := atlas_case_sources_sync(db, now_s, nil, force = true)
	if !testing.expectf(t, err == "" && n == 1, "four roots create one Case: n=%d err=%s", n, err) do return
	cases, _ := atlas_cases_list("", "recurring_correction")
	if !testing.expect_value(t, len(cases), 1) do return
	cid := cases[0].case_id
	ok, merr := atlas_cases_mark_applied(cid, 0, "prop_fb", now_s)
	if !testing.expectf(t, ok, "mark_applied: %s", merr) do return

	// A new root still within the 24h grace (a session already running when the fix landed): ignored.
	add_root(db, &env, 4, corr, now_s + 3600)
	n, _, err = atlas_case_sources_sync(db, now_s + 7200, nil, force = true)
	testing.expectf(t, err == "" && n == 1, "new root writes: n=%d err=%s", n, err)
	c1, _, _ := atlas_cases_get(cid)
	testing.expect_value(t, c1.status, "applied")

	// One new root on day 3: a correction's evidence time is its transcript's mtime (a session that
	// kept running looks new), so one root alone never ends verification.
	add_root(db, &env, 5, corr, now_s + 3 * 86400)
	n, _, err = atlas_case_sources_sync(db, now_s + 3 * 86400 + 60, nil, force = true)
	testing.expectf(t, err == "" && n == 1, "new root writes: n=%d err=%s", n, err)
	c15, _, _ := atlas_cases_get(cid)
	testing.expect_value(t, c15.status, "applied")
	testing.expect_value(t, c15.post_hits, 1) // counted toward the 2 needed

	// A second new root after the grace window: a new occurrence after the fix.
	add_root(db, &env, 6, corr, now_s + 3 * 86400 + 120)
	n, _, err = atlas_case_sources_sync(db, now_s + 3 * 86400 + 180, nil, force = true)
	testing.expectf(t, err == "" && n == 1, "new root writes: n=%d err=%s", n, err)
	c2, _, _ := atlas_cases_get(cid)
	testing.expect_value(t, c2.status, "regressed")
	testing.expect(t, atlas_case_is_open_status(c2.status), "reopened")
	testing.expect(t, strings.contains(c2.verified_summary, "new occurrence after fix"), c2.verified_summary)
}

// skill_friction: the early end uses the friction event's own time, not the transcript mtime. A
// root whose event predates the fix but whose session kept running (mtime after the grace window),
// dropping out of one scan and coming back, never regresses; a genuinely new event does.
@(test)
atlas_case_sources_skill_friction_fix_uses_event_time :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_setup("skfrfix")
	defer cs_teardown(&env)
	defer memory_sync_reset()
	w, _ := skill_write_apply(Skill_Write{op = "add", name = "widget-deploy", description = "Widget deploy checklist", body = "1. Run `widget-cli check`.\n2. Run `widget-cli run`."}, Caller{kind = .UI})
	if !testing.expectf(t, w.ok, "add skill: %s", w.error) do return
	// The skill write starts an index sync that would prune our manually inserted transcripts.
	if !testing.expect(t, memory_sync_wait_refresh(), "skill index sync timed out") do return
	skills_snapshot_reset_for_test()
	skill_md := fmt.tprintf("%s/skills/widget-deploy/SKILL.md", env.notes)
	db, oerr := memory_open_db(memory_db_path(context.temp_allocator))
	if !testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr) do return
	defer sq.close(db)
	now_s := time.time_to_unix(time.now()) - 5 * 86400
	day :: i64(86400)
	mk :: proc(db: ^sq.DB, env: ^Cs_Env, name, skill_md: string, event_s, mtime_s: i64) -> i64 {
		p := fmt.tprintf("%s/%s.jsonl", env.proj, name)
		cs_write_transcript(p, skill_md, false)
		id, _ := cs_insert_src(db, p, env.proj, "pi", mtime_s)
		cs_insert_tc(db, id, event_s * 1000, 2, true, false)
		return id
	}
	mk(db, &env, "f1", skill_md, now_s - 600, now_s - 600)
	id2 := mk(db, &env, "f2", skill_md, now_s - 500, now_s - 500)
	atlas_case_sources_capture()
	_, f0, err := atlas_case_sources_sync(db, now_s, nil, force = true)
	if !testing.expectf(t, err == "" && f0 == 1, "two roots stage one Case: f=%d err=%s", f0, err) do return
	cases, _ := atlas_cases_list("", "skill_friction")
	if !testing.expect_value(t, len(cases), 1) do return
	cid := cases[0].case_id
	ok, merr := atlas_cases_mark_applied(cid, 0, "prop_fb", now_s)
	if !testing.expectf(t, ok, "mark_applied: %s", merr) do return

	// f2 drops out for one scan while f3 (event before the fix) appears: the stored set loses f2.
	st, perr := sq.prepare_any(db, `DELETE FROM tool_calls WHERE source_id = ?1`)
	if !testing.expectf(t, perr == "" && st != nil, "prepare delete: %s", perr) do return
	sq.bind_int64(st, 1, id2); _ = sq.step(st); sq.finalize(st)
	mk(db, &env, "f3", skill_md, now_s - 400, now_s - 400)
	_, _, err = atlas_case_sources_sync(db, now_s + day, nil, force = true)
	testing.expect_value(t, err, "")
	c1, _, _ := atlas_cases_get(cid)
	testing.expect_value(t, c1.status, "applied")

	// f2 comes back: same pre-fix event, but its session kept running (mtime day 2).
	mk(db, &env, "f2", skill_md, now_s - 500, now_s + 2 * day)
	_, _, err = atlas_case_sources_sync(db, now_s + 2 * day + 60, nil, force = true)
	testing.expect_value(t, err, "")
	c2, _, _ := atlas_cases_get(cid)
	testing.expectf(t, c2.status == "applied", "a pre-fix event in a still-running session never regresses (got %s: %s)", c2.status, c2.verified_summary)

	// A genuinely new friction event after the grace window.
	mk(db, &env, "f4", skill_md, now_s + 3 * day, now_s + 3 * day)
	_, _, err = atlas_case_sources_sync(db, now_s + 3 * day + 60, nil, force = true)
	testing.expect_value(t, err, "")
	c3, _, _ := atlas_cases_get(cid)
	testing.expect_value(t, c3.status, "regressed")
}

// The early end applies the stored-range rule: in a truncated stored set (32 of 40 roots), a key
// beyond the stored range may be an old root and never counts as new on its own.
@(test)
atlas_case_source_new_fix_roots_truncated_set :: proc(t: ^testing.T) {
	defer free_all(context.temp_allocator)
	all := make([dynamic]string, 0, 41, context.temp_allocator)
	for i in 0 ..< 40 do append(&all, fmt.tprintf("sess_k%02d", i))
	stored := make([dynamic]string, 0, 32, context.temp_allocator)
	for k in all[:ATLAS_CASES_MAX_ROOT_SESSIONS] do append(&stored, k)
	applied: i64 = 1_000_000
	cur := Atlas_Case{case_id = "case_skfr_aaaaaaaaaaaa", source_kind = "skill_friction", status = "applied", applied_ts = applied, root_session_keys = stored, distinct_root_sessions = 40}
	ts := make(map[string]i64, 4, context.temp_allocator)
	ts["sess_k35"] = applied + 3 * 86400 // beyond the stored range (old root, newly active)
	testing.expect_value(t, atlas_case_source_new_fix_roots(cur, all[:], ts), 0) // a key beyond the stored range is not new on its own
	inrange := make([dynamic]string, 0, 41, context.temp_allocator)
	for k in all do append(&inrange, k)
	append(&inrange, "sess_k15a")
	ts["sess_k15a"] = applied + 3 * 86400
	testing.expect_value(t, atlas_case_source_new_fix_roots(cur, inrange[:], ts), 1) // a new key inside the stored range counts
}
