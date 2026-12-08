package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import sq "../sqlite"

@(private = "file")
Cs_Env :: struct {
	root, notes, proj: string,
	prev_home, prev_home_dir: string,
	prev_learns, prev_paused: bool,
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
		sq.bind_text(st, 5, sess_id); sq.bind_int64(st, 6, i64(TOOL_CALLS_SCHEMA_VER)); sq.bind_int64(st, 7, mtime_s * 1_000_000_000)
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
	w, _ := skill_write_apply(Skill_Write{op = "add", name = "widget-deploy", description = "Widget deploy checklist", body = "1. Run `widget-cli check`.\n2. Run `widget-cli run`."}, Caller{kind = .UI})
	if !testing.expectf(t, w.ok, "add skill: %s", w.error) do return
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
