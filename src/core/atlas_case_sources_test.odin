package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:slice"
import "core:strings"
import "core:testing"
import "core:sys/posix"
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

// Edit the file without changing the learning-store cache key. Decision-time reads
// must see what is on disk even when size and mtime are identical.
@(private = "file")
cs_patch_replace :: proc(path, from, to: string) -> bool {
	before, _ := learning_store_stat(path)
	raw, _, _ := memory_read_text_nofollow(path)
	changed, _ := strings.replace_all(raw, from, to, context.temp_allocator)
	if raw == changed || os.write_entire_file(path, transmute([]u8)changed) != nil do return false
	ts := posix.timespec{tv_sec = posix.time_t(before.mtime_sec), tv_nsec = before.mtime_nsec}
	times := [2]posix.timespec{ts, ts}
	_ = posix.utimensat(posix.AT_FDCWD, fmt.ctprintf("%s", path), &times, {})
	after, _ := learning_store_stat(path)
	return before == after
}

@(test)
atlas_skill_friction_patch_approval :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_setup("patch")
	defer cs_teardown(&env)
	ledger_reset(env.root); defer ledger_reset()
	pending_proposals_reset_cache_for_test(); defer pending_proposals_reset_cache_for_test()
	ui := Caller{kind = .UI}
	name := "widget-deploy"
	w, _ := skill_write_apply(Skill_Write{op = "add", name = name, description = "Widget checklist", body = "1. Run `widget check` and verify exit 0.\n\n```\n1. Run `widget test` and verify exit 0.\n```", scope_projects = env.proj, scope_harnesses = "pi", scope_models = "model-a"}, ui)
	if !testing.expectf(t, w.ok, "add skill: %s", w.error) do return
	path := fmt.tprintf("%s/skills/%s/SKILL.md", env.notes, name)
	raw, _, _ := memory_read_text_nofollow(path)
	opted_in, _ := strings.replace_all(raw, "status: active\n", "status: active\nallow_atlas_patches: true\n", context.temp_allocator)
	_ = os.write_entire_file(path, transmute([]u8)opted_in)
	skills_snapshot_reset_for_test()
	db, oerr := memory_open_db(memory_db_path(context.temp_allocator))
	if !testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr) do return
	defer sq.close(db)
	now := time.time_to_unix(time.now())
	for i in 0 ..< 2 {
		p := fmt.tprintf("%s/root%d.jsonl", env.proj, i)
		cs_write_transcript(p, path, false)
		id, _ := cs_insert_src(db, p, env.proj, "pi", now - 600)
		cs_insert_tc(db, id, (now - 600) * 1000, 2, true, false)
	}
	atlas_case_sources_capture()
	_, _, _ = atlas_case_sources_sync(db, now, nil, force = true)
	cases, _ := atlas_cases_list("", "skill_friction")
	if !testing.expect_value(t, len(cases), 1) do return
	c := cases[0]
	fix := Atlas_Typed_Fix{kind = "skill_patch", target = name, op = "append_step", content = "Run `widget verify` and verify exit 0.", refs = c.evidence_refs[:], has_case = true, case_snap = c}
	staged := atlas_stage_typed_fix(fix)
	if !testing.expectf(t, staged.outcome == "staged", "stage: %v", staged) do return
	read :: proc(t: ^testing.T, id: string) -> Proposal_Approve {
		list: Atlas_Wire_Proposal_List
		r := run_command(Proposal_List{brief = true}, Caller{kind = .UI})
		if wire_check(t, "proposal_list", r.data, &list) {
			for p in list.proposals do if p.id == id {
				if p.patch_review != "" {
					testing.expect(t, p.scope_projects == "proj" && p.scope_harnesses == "pi" && p.scope_models == "model-a", "show retained scope without private paths")
				}
				return {id = id, base_hash = p.current_body_hash, patch_review = p.patch_review}
			}
		}
		return {}
	}
	// Pending is committed before the investigation records its link. No decision yet.
	testing.expect_value(t, read(t, staged.proposal_id).patch_review, "")
	_, _ = atlas_cases_end_investigation(c.case_id, "real_problem", "", "", "high", staged.proposal_id)
	old := read(t, staged.proposal_id)
	testing.expect(t, old.patch_review != "" && old.base_hash != "", "linked review")
	learn := fix
	learn.has_case, learn.restrict_skills, learn.allowed_skills = false, true, []string{name}
	testing.expect_value(t, atlas_stage_typed_fix(fix).proposal_id, old.id)
	testing.expect_value(t, atlas_stage_typed_fix(learn).outcome, "not_staged")
	learn.content = "Run `widget info` and verify exit 0."
	other := atlas_stage_typed_fix(learn)
	if !testing.expect_value(t, other.outcome, "staged") do return
	fix.content = learn.content
	testing.expect_value(t, atlas_stage_typed_fix(fix).outcome, "not_staged")
	legacy := Pending_Proposal{kind = "skill", signature = "old", skill_op = fix.op, skill_name = name, skill_patch_text = "Run `widget VERIFY` and verify exit 0."}
	_, _, conflict := pending_proposals_stage(legacy)
	testing.expect(t, conflict != "", "legacy and typed forms cannot split ownership")
	fix.content = "Run `widget test` and verify exit 0."
	fresh := atlas_stage_typed_fix(fix)
	_, _ = atlas_cases_end_investigation(c.case_id, "real_problem", "", "", "high", fresh.proposal_id)
	testing.expect(t, !run_command(old, ui).ok, "obsolete review must not overwrite the new Case link")
	cmd := read(t, fresh.proposal_id)
	if !testing.expect(t, cmd.patch_review != "", "fresh patch review") do return
	testing.expect(t, !run_command(Proposal_Approve{id = cmd.id, base_hash = cmd.base_hash}, ui).ok, "id and body hash alone do not identify the linked patch")

	// A pre-existing split (including a legacy edit with a stale signature) is
	// ambiguous in either direction until one card is explicitly dismissed.
	pending, _, _ := memory_read_text_nofollow(pending_proposals_path())
	split, _ := strings.replace_all(pending, `"proposals":[`, `"proposals":[{"id":"legacy","kind":"skill","signature":"old","skill_name":"widget-deploy","skill_op":"append_step","skill_patch_text":"Run ` + "`widget TEST`" + ` and verify exit 0."},`, context.temp_allocator)
	_ = os.write_entire_file(pending_proposals_path(), transmute([]u8)split)
	testing.expect(t, !run_command(cmd, ui).ok && !run_command(Proposal_Approve{id = "legacy", base_hash = cmd.base_hash}, ui).ok, "do not execute either colliding card")
	testing.expect(t, run_command(Proposal_Dismiss{id = "legacy"}, ui).ok, "explicitly resolve the conflict")
	testing.expect_value(t, read(t, cmd.id), cmd)

	wrong := c
	wrong.target_name = "another-skill"
	_, _, _ = atlas_cases_upsert(wrong)
	testing.expect(t, !run_command(cmd, ui).ok && read(t, cmd.id).patch_review == "", "the Case now targets another skill")
	_, _, _ = atlas_cases_upsert(c)

	for override in ([]Proposal_Approve{{scope_projects = "*"}, {scope_harnesses = "codex"}, {scope_models = "*"}, {target = "user"}}) {
		request := override
		request.id, request.base_hash, request.patch_review = cmd.id, cmd.base_hash, cmd.patch_review
		testing.expect(t, !run_command(request, ui).ok, "a patch cannot change scope or target")
	}

	// Same id, same live skill and even the same normalized signature, different bytes.
	testing.expect(t, cs_patch_replace(pending_proposals_path(), "widget test", "widget TEST"))
	testing.expect(t, !run_command(cmd, ui).ok, "the reviewed card was replaced")
	testing.expect(t, cs_patch_replace(pending_proposals_path(), "widget TEST", "widget test"))
	testing.expect(t, cs_patch_replace(atlas_cases_path(), cmd.id, old.id))
	testing.expect(t, !run_command(cmd, ui).ok, "the Case now links another proposal")
	testing.expect(t, cs_patch_replace(atlas_cases_path(), old.id, cmd.id))
	for pair in ([][2]string{{"locked: false", "locked: true"}, {"widget check", "widget changed"}, {"name: widget-deploy", "name: different"}, {"version: 1", "version: 2"}, {"scope_harnesses: pi\n", ""}, {"model-a", "model-b"}, {env.proj, fmt.tprintf("%s/other/proj", env.root)}}) {
		changed, _ := strings.replace_all(opted_in, pair[0], pair[1], context.temp_allocator)
		_ = os.write_entire_file(path, transmute([]u8)changed)
		testing.expectf(t, !run_command(cmd, ui).ok, "refuse %s", pair[0])
		if pair[0] == "version: 1" || pair[0] == "widget check" {
			testing.expect_value(t, read(t, cmd.id).patch_review, "")
		}
	}
	_ = os.remove(path)
	testing.expect(t, !run_command(cmd, ui).ok, "missing skill")
	_ = os.write_entire_file(path, transmute([]u8)opted_in)
	skills_snapshot_reset_for_test()

	prev := memory_write_get_fail_hook()
	defer memory_write_set_fail_hook(prev)
	memory_write_set_fail_hook(proc(path: string) -> bool {return strings.has_suffix(path, "/pending-proposals.json")})
	testing.expect(t, !run_command(cmd, ui).ok, "attempt persistence failed before writing the skill")
	saved, _, _ := memory_read_text_nofollow(path)
	testing.expect_value(t, saved, opted_in)
	testing.expect_value(t, read(t, cmd.id), cmd)

	memory_write_set_fail_hook(proc(path: string) -> bool {return strings.has_suffix(path, "/atlas-cases.json")})
	partial := run_command(cmd, ui)
	memory_write_set_fail_hook(nil)
	pa: Atlas_Wire_Proposal_Approve
	if !testing.expectf(t, partial.ok, "skill saved: %s", partial.error) || !wire_check(t, "partial", partial.data, &pa) do return
	testing.expect(t, pa.approved && pa.case_id == "" && strings.contains(pa.warning, "Case not updated") && proposal_extract_json_u64(pa.detail, "change_id") > 0, "warn without claiming a linked receipt")
	atlas_cases_reset_for_test()
	pending_proposals_reset_cache_for_test()
	after, _, _ := atlas_cases_get(c.case_id)
	testing.expect(t, after.status == "change_ready" && after.applied_change_id == 0 && after.linked_proposal_id == cmd.id, "no false receipt")
	testing.expect(t, !run_command(cmd, ui).ok, "no replay after reload")
	testing.expect(t, pa.scope_projects == "proj" && pa.scope_harnesses == "pi" && pa.scope_models == "model-a", "report the retained scope")
	leftover := read(t, cmd.id)
	if !testing.expect(t, leftover.id == cmd.id && leftover.patch_review != "" && leftover.patch_review != cmd.patch_review, "fresh receipt-only review") do return
	ledger_before, _, _ := memory_read_text_nofollow(ledger_file_path())
	skill_before, _, _ := memory_read_text_nofollow(path)
	// A real ledger record isn't enough if the skill has since drifted, even back to the original base.
	_ = os.write_entire_file(path, transmute([]u8)opted_in)
	skills_snapshot_reset_for_test()
	testing.expect(t, !run_command(cmd, ui).ok && !run_command(leftover, ui).ok, "restored bytes never revive a spent approval or authorize a receipt")
	testing.expect_value(t, read(t, cmd.id).patch_review, "")
	_ = os.write_entire_file(path, transmute([]u8)skill_before)
	skills_snapshot_reset_for_test()
	// Even matching post-write bytes cannot substitute for a cold, intact ledger group.
	stripped, _ := strings.replace_all(ledger_before, `"undo_v1"`, `"lost_v1"`, context.temp_allocator)
	_ = os.write_entire_file(ledger_file_path(), transmute([]u8)stripped)
	testing.expect(t, !run_command(leftover, ui).ok && read(t, cmd.id).patch_review == "", "missing proof blocks recovery despite a warm ledger")
	_ = os.write_entire_file(ledger_file_path(), transmute([]u8)ledger_before)
	ledger_reset(env.root)
	recovered := run_command(leftover, ui)
	testing.expect(t, recovered.ok && read(t, cmd.id).id == "", recovered.error)
	atlas_cases_reset_for_test()
	receipt, _, _ := atlas_cases_get(c.case_id)
	testing.expect(t, receipt.status == "applied" && receipt.applied_change_id == proposal_extract_json_u64(pa.detail, "change_id"), "durable receipt for the same change")
	ledger_after, _, _ := memory_read_text_nofollow(ledger_file_path())
	skill_after, _, _ := memory_read_text_nofollow(path)
	testing.expect(t, ledger_before == ledger_after && skill_before == skill_after, "receipt recovery never replays the skill write")

	// A later investigation can stage a fresh patch for the same skill and Case.
	_, _ = atlas_cases_record_verdict(c.case_id, "no_effect", "no_effect")
	fix.content = "Run `widget audit` and verify exit 0."
	retry := atlas_stage_typed_fix(fix)
	_, _ = atlas_cases_end_investigation(c.case_id, "real_problem", "", "", "high", retry.proposal_id)
	decision := read(t, retry.proposal_id)
	_, _ = atlas_cases_begin_investigation(c.case_id)
	applied := run_command(decision, ui)
	if !testing.expectf(t, applied.ok, "new patch: %s", applied.error) || !wire_check(t, "approval", applied.data, &pa) do return
	_, _ = atlas_cases_end_investigation(c.case_id, "", "", "", "")
	atlas_cases_reset_for_test()
	list: Atlas_Wire_Cases_List
	result := run_command(Atlas_Cases_List{include_muted = true}, ui)
	if !wire_check(t, "atlas_cases_list", result.data, &list) || !testing.expect_value(t, len(list.cases), 1) do return
	row := list.cases[0]
	testing.expect(t, row.case_id == c.case_id && row.status == "applied" && row.linked_proposal_id == decision.id && row.verified_ts == 0, "same Case; not verified")
	testing.expect(t, row.applied_change_id > 0 && row.applied_change_id == proposal_extract_json_u64(pa.detail, "change_id"), "receipt matches the committed change")
	testing.expect(t, !run_command(decision, ui).ok && read(t, other.proposal_id).id == other.proposal_id, "one decision, unrelated card intact")
	testing.expect_value(t, read(t, decision.id).id, "")
	final, _, _ := memory_read_text_nofollow(path)
	testing.expect(t, strings.contains(final, "2. Run `widget test` and verify exit 0.\n3. Run `widget audit` and verify exit 0."), "each saved once")
}

// Fail independently at the ledger, rollback and exact-cleanup boundaries.
@(test)
atlas_patch_receipt_boundaries :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	for fault in ([]string{"capacity", "rollback", "cleanup", "replacement", "relink"}) {
		env := cs_setup(fault)
		defer cs_teardown(&env)
		defer memory_sync_reset()
		ledger_reset(env.root); defer ledger_reset()
		pending_proposals_reset_cache_for_test(); defer pending_proposals_reset_cache_for_test()
		prev_hook := memory_write_get_fail_hook()
		defer memory_write_set_fail_hook(prev_hook)
		prev_ledger_hook := ledger_write_fail_hook
		defer ledger_write_fail_hook = prev_ledger_hook
		ui := Caller{kind = .UI}
		name := "widget"
		w, _ := skill_write_apply(Skill_Write{op = "add", name = name, description = "Widget checklist", body = "1. Run `widget check` and verify exit 0."}, ui)
		if !testing.expectf(t, w.ok, "add skill: %s", w.error) do return
		path := fmt.tprintf("%s/skills/%s/SKILL.md", env.notes, name)
		raw, _, _ := memory_read_text_nofollow(path)
		opted, _ := strings.replace_all(raw, "status: active\n", "status: active\nallow_atlas_patches: true\n", context.temp_allocator)
		_ = os.write_entire_file(path, transmute([]u8)opted)
		skills_snapshot_reset_for_test()
		c := Atlas_Case{case_id = "case_skfr_0123456789ab", status = "observed", severity_tier = 2, source_kind = "skill_friction", target_kind = "skill", target_name = name}
		_, _, _ = atlas_cases_upsert(c)
		p := atlas_stage_typed_fix({kind = "skill_patch", target = name, op = "append_step", content = "Run `widget test` and verify exit 0.", has_case = true, case_snap = c})
		_, _ = atlas_cases_end_investigation(c.case_id, "real_problem", "", "", "high", p.proposal_id)
		list: Atlas_Wire_Proposal_List
		if !wire_check(t, "list", run_command(Proposal_List{}, ui).data, &list) || !testing.expect_value(t, len(list.proposals), 1) do return
		card := list.proposals[0]
		cmd := Proposal_Approve{id = card.id, patch_review = card.patch_review, base_hash = card.current_body_hash}
		switch fault {
		case "capacity":
			// An untracked skill needs a baseline AND a final change. Only the baseline fits.
			full := `{"v":1,"next_change_id":9223372036854775806,"entries":[],"changes":[]}`
			_ = os.write_entire_file(ledger_file_path(), transmute([]u8)full)
			ledger_reset(env.root)
			r := run_command(cmd, ui)
			unchanged, _, _ := memory_read_text_nofollow(path)
			pending, _, _ := memory_read_text_nofollow(pending_proposals_path())
			testing.expect(t, !r.ok && strings.contains(r.error, "capacity") && unchanged == opted && !strings.contains(pending, `"patch_attempt"`), "refusal precedes attempt and target write")
			continue
		case "rollback":
			ledger_write_fail_hook = proc() -> bool {
				memory_write_set_fail_hook(proc(path: string) -> bool {return strings.has_suffix(path, "/SKILL.md")})
				return true
			}
		case "cleanup":
			memory_write_set_fail_hook(proc(path: string) -> bool {
				if !strings.has_suffix(path, "/pending-proposals.json") do return false
				before, _, _ := memory_read_text_nofollow(path)
				return strings.contains(before, `"patch_attempt"`)
			})
		case "replacement":
			memory_write_set_fail_hook(proc(path: string) -> bool {
				if strings.has_suffix(path, "/atlas-cases.json") do _ = cs_patch_replace(pending_proposals_path(), "widget test", "widget TEST")
				return false
			})
		case "relink":
			memory_write_set_fail_hook(proc(path: string) -> bool {
				if strings.has_suffix(path, "/SKILL.md") do _ = cs_patch_replace(atlas_cases_path(), "change_ready", "inconclusive")
				return false
			})
		}
		r := run_command(cmd, ui)
		ledger_write_fail_hook = nil
		memory_write_set_fail_hook(nil)
		after, _, _ := atlas_cases_get(c.case_id)
		q, _, _ := memory_read_text_nofollow(pending_proposals_path())
		testing.expect(t, strings.contains(q, cmd.id), "preserve card through receipt failure")
		if fault == "rollback" {
			testing.expect(t, !r.ok && after.applied_change_id == 0, "uncertain skill write is not a receipt")
			_ = os.write_entire_file(path, transmute([]u8)opted)
			ledger_reset(env.root)
			pending_proposals_reset_cache_for_test()
			skills_snapshot_reset_for_test()
			testing.expect(t, !run_command(cmd, ui).ok, "restored bytes must never revive the old approval after interrupted rollback")
			blocked: Atlas_Wire_Proposal_List
			if !wire_check(t, "blocked", run_command(Proposal_List{}, ui).data, &blocked) || !testing.expect_value(t, len(blocked.proposals), 1) do return
			row := blocked.proposals[0]
			testing.expect(t, row.patch_review == "" && strings.contains(row.patch_error, "Interrupted") && row.stale, "missing proof must explicitly block, not re-arm")
			batch := make([]Pending_Proposal, PENDING_PROPOSALS_MAX_ENTRIES, context.temp_allocator)
			for &item, i in batch do item = {kind = "policy", signature = fmt.tprintf("other-%d", i)}
			_, overflow := pending_proposals_stage_batch(batch)
			testing.expect(t, overflow != "", "cap must not evict an interrupted card")
			testing.expect(t, run_command(Proposal_Dismiss{id = cmd.id}, ui).ok, "explicitly discard a blocked card")
		} else {
			pa: Atlas_Wire_Proposal_Approve
			if !testing.expectf(t, r.ok, "%s: %s", fault, r.error) || !wire_check(t, "partial", r.data, &pa) do return
			testing.expect(t, pa.warning != "", "partial outcome")
			if fault == "relink" {
				testing.expect(t, after.status == "inconclusive" && pa.case_id == "", "never overwrite a newer cycle")
			} else {
				testing.expect(t, after.status == "applied" && pa.case_id == c.case_id, "cleanup warning keeps the real receipt")
				if fault == "replacement" do testing.expect(t, strings.contains(q, "widget TEST"), "retain replacement")
				if fault == "cleanup" {
					refreshed: Atlas_Wire_Proposal_List
					if !wire_check(t, "cleanup", run_command(Proposal_List{}, ui).data, &refreshed) || !testing.expect_value(t, len(refreshed.proposals), 1) do return
					row := refreshed.proposals[0]
					testing.expect(t, row.patch_receipt == fmt.tprintf("%d", after.applied_change_id) && row.patch_review != "" && len(row.patch_diff) == 0, "cleanup only")
					before, _, _ := memory_read_text_nofollow(atlas_cases_path())
					testing.expect(t, run_command(Proposal_Approve{id = row.id, base_hash = row.current_body_hash, patch_review = row.patch_review}, ui).ok)
					unchanged, _, _ := memory_read_text_nofollow(atlas_cases_path())
					testing.expect(t, before == unchanged && pending_proposals_count_fast() == 0, "cleanup must not reset the verification window")
				}
			}
		}
	}
}

// Once ledger_execute_files has written the skill on a non-recovery approval, post-write
// verification/owner failures must still run graduation carry, snapshot/index/harness sync,
// and live state sync while leaving the card in Inbox for receipt recovery.
@(test)
atlas_patch_post_write_failure_preserves_carry_and_sync :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	for fault in ([]string{"cases_unreadable", "card_edited"}) {
		env := cs_setup(fault)
		defer cs_teardown(&env)
		defer memory_sync_reset()
		ledger_reset(env.root); defer ledger_reset()
		pending_proposals_reset_cache_for_test(); defer pending_proposals_reset_cache_for_test()
		prev_hook := memory_write_get_fail_hook()
		defer memory_write_set_fail_hook(prev_hook)
		prev_pending := state.atlas_pending
		defer state.atlas_pending = prev_pending
		ui := Caller{kind = .UI}
		agent := Caller{kind = .Control}
		name := "widget-carry"

		// Create an agent-proposed draft skill and graduate it via usage so carry == true.
		draft_body := "1. Run `widget check` and verify exit 0.\n2. Confirm the output is clean.\n\n## Error Recovery\n- Retry once on transient failure.\n"
		w, _ := skill_write_apply(Skill_Write{
			op          = "add",
			name        = name,
			description = "Graduated draft widget skill",
			body        = draft_body,
		}, agent, agent_proposed = true)
		if !testing.expectf(t, w.ok, "add draft skill: %s", w.error) do return
		path := fmt.tprintf("%s/skills/%s/SKILL.md", env.notes, name)
		raw, _, _ := memory_read_text_nofollow(path)
		opted, _ := strings.replace_all(raw, "status: draft\n", "status: draft\nallow_atlas_patches: true\n", context.temp_allocator)
		_ = os.write_entire_file(path, transmute([]u8)opted)
		skills_snapshot_reset_for_test()
		for _ in 0 ..< SKILL_GRADUATE_MIN_USES {
			ur, _ := skill_record_use_apply(Skill_Record_Use{name = name, trigger = "agent", harness = "pi"}, agent)
			if !testing.expectf(t, ur.ok, "record use: %s", ur.error) do return
		}
		// Warm the snapshot and confirm initial graduated draft state.
		recs0, _ := skills_list_records(context.temp_allocator)
		found0 := false
		for rec in recs0 {
			if rec.meta.name == name {
				found0 = true
				testing.expect(t, rec.meta.status == "draft" && rec.meta.version == 1 && rec.effective_status == "active", "graduated draft v1")
			}
		}
		if !testing.expect(t, found0, "found graduated draft skill") do return

		c := Atlas_Case{case_id = "case_skfr_carry1234567", status = "observed", severity_tier = 2, source_kind = "skill_friction", target_kind = "skill", target_name = name}
		_, _, _ = atlas_cases_upsert(c)
		p := atlas_stage_typed_fix({kind = "skill_patch", target = name, op = "append_step", content = "Run `widget test` and verify exit 0.", has_case = true, case_snap = c})
		_, _ = atlas_cases_end_investigation(c.case_id, "real_problem", "", "", "high", p.proposal_id)
		list: Atlas_Wire_Proposal_List
		if !wire_check(t, "list", run_command(Proposal_List{}, ui).data, &list) || !testing.expect_value(t, len(list.proposals), 1) do return
		card := list.proposals[0]
		cmd := Proposal_Approve{id = card.id, patch_review = card.patch_review, base_hash = card.current_body_hash}
		cases_backup, _, _ := memory_read_text_nofollow(atlas_cases_path())

		// Trigger a post-write failure right after SKILL.md is written by ledger_execute_files.
		switch fault {
		case "cases_unreadable":
			memory_write_set_fail_hook(proc(p: string) -> bool {
				if strings.has_suffix(p, "/SKILL.md") {
					_ = os.write_entire_file(atlas_cases_path(), transmute([]u8)string("{corrupt"))
				}
				return false
			})
		case "card_edited":
			memory_write_set_fail_hook(proc(p: string) -> bool {
				if strings.has_suffix(p, "/SKILL.md") {
					_ = cs_patch_replace(pending_proposals_path(), "widget test", "widget EDITED")
				}
				return false
			})
		}
		state.atlas_pending = 999
		res := run_command(cmd, ui)
		memory_write_set_fail_hook(nil)

		pa: Atlas_Wire_Proposal_Approve
		testing.expectf(t, res.ok, "%s: expected ok=true partial outcome, got err=%s", fault, res.error)
		if res.ok && wire_check(t, fault, res.data, &pa) {
			testing.expect(t, pa.approved && pa.case_id == "" && strings.contains(pa.warning, "Case not updated"), "honest partial-outcome warning")
		}
		testing.expectf(t, state.atlas_pending == 1, "%s: atlas_live_state_sync ran (got %d)", fault, state.atlas_pending)

		// Warm snapshot (without reset!) must reflect v2 with graduation carried forward.
		recs1, _ := skills_list_records(context.temp_allocator)
		found1 := false
		for rec in recs1 {
			if rec.meta.name == name {
				found1 = true
				testing.expectf(t, rec.meta.version == 2 && rec.meta.status == "draft" && rec.effective_status == "active",
					"%s: expected graduated draft v2 active, got v%d status=%s eff=%s", fault, rec.meta.version, rec.meta.status, rec.effective_status)
			}
		}
		testing.expect(t, found1, "skill present in warm snapshot")

		// Verify stats persisted graduated_version == 2 and harness export synced v2.
		stats := skills_stats_load_locked(context.temp_allocator)
		testing.expect_value(t, stats[name].graduated_version, 2)
		exported_path := fmt.tprintf("%s/pi/%s/SKILL.md", skills_harness_export_root(context.temp_allocator), name)
		exported_raw, exported_ok, _ := memory_read_text_nofollow(exported_path)
		testing.expectf(t, exported_ok && strings.contains(exported_raw, "widget test"), "%s: pi harness export synced v2", fault)

		// Card remains in Inbox for receipt recovery; restoring atlas-cases.json lets receipt finish.
		q, _, _ := memory_read_text_nofollow(pending_proposals_path())
		testing.expect(t, strings.contains(q, cmd.id), "card retained in Inbox")
		if fault == "cases_unreadable" && res.ok {
			_ = os.write_entire_file(atlas_cases_path(), transmute([]u8)cases_backup)
			atlas_cases_reset_for_test()
			refreshed: Atlas_Wire_Proposal_List
			if !wire_check(t, "recover", run_command(Proposal_List{}, ui).data, &refreshed) || !testing.expect_value(t, len(refreshed.proposals), 1) do return
			row := refreshed.proposals[0]
			testing.expect(t, row.patch_receipt != "" && row.patch_review != "", "ready for receipt recovery")
			rec_res := run_command(Proposal_Approve{id = row.id, base_hash = row.current_body_hash, patch_review = row.patch_review}, ui)
			testing.expectf(t, rec_res.ok, "finish receipt: %s", rec_res.error)
		}
	}
}

// Non-skill Cases linking a skill_patch card with a noncanonical/whitespace-padded skill_name
// must be refused before review and execution (matching proposal_patch_receipt).
@(test)
atlas_patch_review_refuses_noncanonical_skill_name :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := cs_setup("noncanon-skill")
	defer cs_teardown(&env)
	defer memory_sync_reset()
	ledger_reset(env.root); defer ledger_reset()
	pending_proposals_reset_cache_for_test(); defer pending_proposals_reset_cache_for_test()
	ui := Caller{kind = .UI}
	name := "widget-deploy"
	w, _ := skill_write_apply(Skill_Write{op = "add", name = name, description = "Widget checklist", body = "1. Run `widget check` and verify exit 0."}, ui)
	if !testing.expectf(t, w.ok, "add skill: %s", w.error) do return
	path := fmt.tprintf("%s/skills/%s/SKILL.md", env.notes, name)
	raw, _, _ := memory_read_text_nofollow(path)
	opted, _ := strings.replace_all(raw, "status: active\n", "status: active\nallow_atlas_patches: true\n", context.temp_allocator)
	_ = os.write_entire_file(path, transmute([]u8)opted)
	skills_snapshot_reset_for_test()

	// Non-skill Case (target_kind != "skill") citing a skill patch.
	c := Atlas_Case{case_id = "case_tool_0123456789ab", status = "observed", severity_tier = 2, source_kind = "tool_problem", target_kind = "tool", target_name = "widget-cli"}
	_, _, _ = atlas_cases_upsert(c)
	base_h := skill_body_sha256("1. Run `widget check` and verify exit 0.", context.temp_allocator)
	pid, _, serr := pending_proposals_stage(Pending_Proposal{
		kind               = "skill_patch",
		case_id            = c.case_id,
		signature          = proposal_skill_patch_signature(name, "append_step", "Run `widget test` and verify exit 0."),
		skill_name         = name,
		skill_op           = "append_step",
		skill_patch_text   = "Run `widget test` and verify exit 0.",
		skill_base_hash    = base_h,
		skill_base_version = 1,
		summary            = "Patch widget-deploy",
	})
	if !testing.expectf(t, serr == "" && pid != "", "stage patch: %s", serr) do return
	_, _ = atlas_cases_end_investigation(c.case_id, "real_problem", "", "", "high", pid)

	// Pad skill_name with whitespace on disk so it fails skill_name_ok().
	raw_q, _, _ := memory_read_text_nofollow(pending_proposals_path())
	padded_q, _ := strings.replace_all(raw_q, fmt.tprintf(`"skill_name":"%s"`, name), fmt.tprintf(`"skill_name":" %s "`, name), context.temp_allocator)
	testing.expect(t, padded_q != raw_q && os.write_entire_file(pending_proposals_path(), transmute([]u8)padded_q) == nil, "write whitespace-padded skill_name")
	pending_proposals_reset_cache_for_test()

	list: Atlas_Wire_Proposal_List
	if !wire_check(t, "noncanon", run_command(Proposal_List{}, ui).data, &list) || !testing.expect_value(t, len(list.proposals), 1) do return
	row := list.proposals[0]
	testing.expectf(t, row.patch_review == "" && row.patch_error != "", "whitespace-padded skill_name must be refused at review (got pin=%q err=%q)", row.patch_review, row.patch_error)

	// Even if a caller submits a pin directly (or the leaked pin before the fix), approval must refuse without modifying the skill.
	pin := row.patch_review != "" ? row.patch_review : "forged-pin"
	ap := run_command(Proposal_Approve{id = row.id, patch_review = pin, base_hash = base_h}, ui)
	testing.expect(t, !ap.ok, "approval refused for noncanonical skill_name")
	after_raw, _, _ := memory_read_text_nofollow(path)
	testing.expect_value(t, after_raw, opted)
}
