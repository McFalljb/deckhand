package core

import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import sq "../sqlite"

@(private = "file")
pc_insert_stat :: proc(db: ^sq.DB, path, harness, acct, proj, model, title: string, ts: i64, err_s, ident_s: int) {
	st, _ := sq.prepare_any(db, "INSERT INTO session_stats(source_path, harness, account_id, project_root, model, title, date_ts, tool_calls, max_err_streak, max_identical_call_streak, interrupts, failed_then_succeeded, repeated_prompts, papercut_count) VALUES (?1,?2,?3,?4,?5,?6,?7,10,?8,?9,0,0,0,0)")
	defer sq.finalize(st)
	sq.bind_text(st, 1, path)
	sq.bind_text(st, 2, harness)
	sq.bind_text(st, 3, acct)
	sq.bind_text(st, 4, proj)
	sq.bind_text(st, 5, model)
	sq.bind_text(st, 6, title)
	sq.bind_int64(st, 7, ts)
	sq.bind_int64(st, 8, i64(err_s))
	sq.bind_int64(st, 9, i64(ident_s))
	sq.step(st)
}

@(test)
policy_check_past_sessions_counts_and_min_sample_floor :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-pol-chk-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	os.make_directory_all(data_d)

	old_home := home_root
	old_data_env, had_data_env := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	defer {
		home_root = old_home
		if had_data_env do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		_ = os.remove_all(root)
	}
	home_root = data_d
	os.set_env("DECKHAND_DATA_DIR", data_d)

	_ = os.remove(memory_db_path(context.temp_allocator))
	db, oerr := memory_open_db(memory_db_path(context.temp_allocator))
	if !testing.expectf(t, oerr == "", "open db: %s", oerr) do return

	now := time.time_to_unix(time.now())
	// Seed 10 matching pi sessions (below 20 floor): 3 with err_streak >= 4, 7 clean.
	for i in 0 ..< 10 {
		err_s := i < 3 ? 5 : 1
		pc_insert_stat(db, fmt.tprintf("/t/pi_a_%d.jsonl", i), "pi", "", "/proj/alpha", "openrouter/qwen3.5-35b", "S", now - i64(i + 1) * 3600, err_s, 1)
	}
	// Seed non-pi sessions (claude/codex) and old pi sessions that MUST NOT be counted.
	for i in 0 ..< 15 {
		pc_insert_stat(db, fmt.tprintf("/t/cl_%d.jsonl", i), "claude", "", "/proj/alpha", "qwen3.5", "C", now - 3600, 9, 9)
		pc_insert_stat(db, fmt.tprintf("/t/old_%d.jsonl", i), "pi", "", "/proj/alpha", "qwen3.5", "Old", now - 45 * 86400, 9, 9)
	}
	sq.close(db)

	ui := Caller{kind = .UI}

	// < 20 matching pi sessions -> enough_data = false.
	r_small := run_command(Policy_Check{kind = POLICY_KIND_ERROR_STREAK, threshold = 4, scope_projects = "/proj/alpha", scope_models = "qwen", days = 30}, ui)
	testing.expectf(t, r_small.ok, "policy_check failed: %s", r_small.error)
	testing.expect(t, strings.contains(r_small.data, `"total_sessions":10`) && strings.contains(r_small.data, `"would_fire":3`) && strings.contains(r_small.data, `"clean_sessions":7`), "counts must match 10/3/7")
	testing.expect(t, strings.contains(r_small.data, `"enough_data":false`), "10 sessions must be below 20 floor")
	testing.expect(t, strings.contains(r_small.data, "Not enough recent matching pi sessions to check yet (only 10 in the last 30 days)."), "plain-English below-floor summary")

	// Add 12 more clean matching pi sessions -> total = 22 (>= 20) -> enough_data = true.
	db2, _ := memory_open_db(memory_db_path(context.temp_allocator))
	for i in 10 ..< 22 {
		pc_insert_stat(db2, fmt.tprintf("/t/pi_a_%d.jsonl", i), "pi", "", "/proj/alpha", "qwen3.5-35b", "S", now - i64(i + 1) * 3600, 1, 1)
	}
	sq.close(db2)

	r_big := run_command(Policy_Check{kind = POLICY_KIND_ERROR_STREAK, threshold = 4, scope_projects = "/proj/alpha", scope_models = "qwen", days = 30}, ui)
	testing.expectf(t, r_big.ok, "policy_check >=20 failed: %s", r_big.error)
	testing.expect(t, strings.contains(r_big.data, `"total_sessions":22`) && strings.contains(r_big.data, `"would_fire":3`) && strings.contains(r_big.data, `"enough_data":true`), "22 sessions must satisfy >=20 floor")
	testing.expect(t, strings.contains(r_big.data, "Found 3 of 22 recent matching pi sessions with 4+ consecutive failing tool calls."), "plain-English >=20 summary")
}

@(test)
policy_suggest_deterministic_free_mode_never_auto_applies_approve_and_dismiss :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-pol-sug-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	os.make_directory_all(data_d)

	old_home := home_root
	old_data_env, had_data_env := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_dial_mem := state.settings.dial_atlas_memory
	old_dial_sk := state.settings.dial_atlas_skills
	defer {
		home_root = old_home
		if had_data_env do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		state.settings.dial_atlas_memory = old_dial_mem
		state.settings.dial_atlas_skills = old_dial_sk
		ledger_reset()
		_ = pending_proposals_refresh()
		_ = os.remove_all(root)
	}
	home_root = data_d
	os.set_env("DECKHAND_DATA_DIR", data_d)
	// Even in Free mode, policies MUST NEVER auto-apply!
	state.settings.dial_atlas_memory = .Free
	state.settings.dial_atlas_skills = .Free
	ledger_reset(data_d)
	_ = pending_proposals_refresh()

	_ = os.remove(memory_db_path(context.temp_allocator))
	db, oerr := memory_open_db(memory_db_path(context.temp_allocator))
	if !testing.expectf(t, oerr == "", "open db: %s", oerr) do return

	now := time.time_to_unix(time.now())
	// 3 pi sessions with err_streak 4..6 and identical_retry 3..4 on /proj/beta + qwen.
	pc_insert_stat(db, "/s/1.jsonl", "pi", "", "/proj/beta", "qwen3.5", "S1", now - 3600, 4, 3)
	pc_insert_stat(db, "/s/2.jsonl", "pi", "", "/proj/beta", "qwen3.5", "S2", now - 7200, 5, 4)
	pc_insert_stat(db, "/s/3.jsonl", "pi", "", "/proj/beta", "qwen3.5", "S3", now - 10800, 6, 3)
	// P2-3: Sessions with empty project_root must NEVER auto-suggest a global policy across all projects!
	pc_insert_stat(db, "/s/empty1.jsonl", "pi", "", "", "qwen3.5", "E1", now - 1000, 8, 5)
	pc_insert_stat(db, "/s/empty2.jsonl", "pi", "", "", "qwen3.5", "E2", now - 2000, 8, 5)
	sq.close(db)

	ui := Caller{kind = .UI}

	// Run Policy_Suggest (zero LLM).
	sug := run_command(Policy_Suggest{days = 30, min_support = 2}, ui)
	testing.expectf(t, sug.ok && strings.contains(sug.data, `"staged":2`), "expected 2 staged policy proposals: %s %s", sug.error, sug.data)

	// CRITICAL: Even in .Free mode, runtime-policies.json must still have 0 active policies!
	pl0 := run_command(Policy_List{}, ui)
	testing.expectf(t, pl0.ok && strings.contains(pl0.data, `"count":0`), "Free mode must NEVER auto-apply policies: %s", pl0.data)

	// Inspect Proposal_List: both proposals staged with kind="policy" and past-session check attached.
	ls := run_command(Proposal_List{}, ui)
	testing.expectf(t, ls.ok && strings.contains(ls.data, `"kind":"policy"`) && strings.contains(ls.data, `"check_total_sessions":3`), "proposal_list must include policy proposals and check stats: %s", ls.data)

	// Extract both proposal IDs (one error_streak_redirect, one exact_retry_blocker).
	err_prop_id := ""
	retry_prop_id := ""
	parts := strings.split(ls.data, `{"id":"`, context.temp_allocator)
	for part in parts[1:] {
		q := strings.index_byte(part, '"')
		if q <= 0 do continue
		pid := part[:q]
		if strings.contains(part, `"policy_kind":"error_streak_redirect"`) {
			err_prop_id = pid
		} else if strings.contains(part, `"policy_kind":"exact_retry_blocker"`) {
			retry_prop_id = pid
		}
	}
	if !testing.expect(t, err_prop_id != "" && retry_prop_id != "", "must find both staged policy proposal IDs") do return

	// 1. Approve error_streak_redirect with scope override (broaden projects to "*").
	app := run_command(Proposal_Approve{id = err_prop_id, scope_projects = "*"}, ui)
	testing.expectf(t, app.ok && strings.contains(app.data, `"approved":true`), "proposal_approve policy failed: %s %s", app.error, app.data)

	pl1 := run_command(Policy_List{}, ui)
	testing.expect(t, pl1.ok && strings.contains(pl1.data, `"count":1`) && strings.contains(pl1.data, `"kind":"error_streak_redirect"`) && strings.contains(pl1.data, `"scope_projects":""`), "approved policy must be enabled with overridden global projects scope")

	// 2. Dismiss exact_retry_blocker with remember=true -> blocks re-suggestion in code!
	dis := run_command(Proposal_Dismiss{id = retry_prop_id, remember = true, reason = "not needed"}, ui)
	testing.expectf(t, dis.ok && strings.contains(dis.data, `"remembered":true`), "proposal_dismiss failed: %s", dis.error)

	// 3. Re-run Policy_Suggest: error_streak_redirect is skipped_covered (1), exact_retry_blocker is skipped_rejected (1), staged == 0!
	sug2 := run_command(Policy_Suggest{days = 30, min_support = 2}, ui)
	testing.expectf(t, sug2.ok && strings.contains(sug2.data, `"staged":0`) && strings.contains(sug2.data, `"skipped_covered":1`) && strings.contains(sug2.data, `"skipped_rejected":1`), "re-suggestion must be blocked by coverage & rejection: %s", sug2.data)

	// 4. P2-3: Disabling the existing error_streak_redirect policy still suppresses re-suggestion!
	// Extract the policy ID from Policy_List and disable it.
	dis_pol_id := ""
	if idx := strings.index(pl1.data, `"id":"`); idx >= 0 {
		rest := pl1.data[idx + len(`"id":"`):]
		if q := strings.index_byte(rest, '"'); q > 0 {
			dis_pol_id = rest[:q]
		}
	}
	if testing.expect(t, dis_pol_id != "", "must find approved policy id") {
		r_dis := run_command(Policy_Set{id = dis_pol_id, kind = POLICY_KIND_ERROR_STREAK, enabled = false, threshold = 4, scope_models = "qwen"}, ui)
		testing.expectf(t, r_dis.ok, "disable policy failed: %s", r_dis.error)
		sug3 := run_command(Policy_Suggest{days = 30, min_support = 2}, ui)
		testing.expectf(t, sug3.ok && strings.contains(sug3.data, `"staged":0`) && strings.contains(sug3.data, `"skipped_covered":1`), "disabled policy must still suppress re-suggestion: %s", sug3.data)
	}
}
