package core

import "core:encoding/json"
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

@(test)
policy_check_cross_harness_filtering :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-pol-xh-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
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
	for i in 0 ..< 5 {
		pc_insert_stat(db, fmt.tprintf("/t/pi_%d.jsonl", i), "pi", "", "/proj/xh", "sonnet", "P", now - 3600, i < 2 ? 5 : 1, 1)
	}
	for i in 0 ..< 8 {
		pc_insert_stat(db, fmt.tprintf("/t/cl_%d.jsonl", i), "claude", "", "/proj/xh", "sonnet", "C", now - 3600, i < 3 ? 6 : 1, 1)
	}
	for i in 0 ..< 9 {
		pc_insert_stat(db, fmt.tprintf("/t/cx_%d.jsonl", i), "codex", "", "/proj/xh", "sonnet", "X", now - 3600, i < 1 ? 5 : 1, 1)
	}
	sq.close(db)

	ui := Caller{kind = .UI}

	// Default scope_harnesses="" -> pi only (5 total, 2 would_fire).
	r_def := run_command(Policy_Check{kind = POLICY_KIND_ERROR_STREAK, threshold = 4, scope_projects = "/proj/xh", days = 30}, ui)
	testing.expectf(t, r_def.ok && strings.contains(r_def.data, `"total_sessions":5`) && strings.contains(r_def.data, `"would_fire":2`), "default pi check failed: %s %s", r_def.error, r_def.data)

	// scope_harnesses="claude" -> claude only (8 total, 3 would_fire).
	r_cl := run_command(Policy_Check{kind = POLICY_KIND_ERROR_STREAK, threshold = 4, scope_projects = "/proj/xh", scope_harnesses = "claude", days = 30}, ui)
	testing.expectf(t, r_cl.ok && strings.contains(r_cl.data, `"total_sessions":8`) && strings.contains(r_cl.data, `"would_fire":3`) && strings.contains(r_cl.data, "matching claude sessions"), "claude check failed: %s %s", r_cl.error, r_cl.data)

	// scope_harnesses="*" -> all harnesses (22 total >= 20 floor, 6 would_fire, enough_data=true).
	r_all := run_command(Policy_Check{kind = POLICY_KIND_ERROR_STREAK, threshold = 4, scope_projects = "/proj/xh", scope_harnesses = "*", days = 30}, ui)
	testing.expectf(t, r_all.ok && strings.contains(r_all.data, `"total_sessions":22`) && strings.contains(r_all.data, `"would_fire":6`) && strings.contains(r_all.data, `"enough_data":true`), "all-harness check failed: %s %s", r_all.error, r_all.data)

	// command_guard kind rejected cleanly on Policy_Check.
	r_cg := run_command(Policy_Check{kind = POLICY_KIND_COMMAND_GUARD, threshold = 1, days = 30}, ui)
	testing.expect(t, !r_cg.ok, "command_guard must be rejected by policy_check")
}

@(test)
policy_suggest_prose_escalations_stages_shadow_guardrail :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-pol-prose-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	notes_d := fmt.tprintf("%s/notes", root)
	mem_d := fmt.tprintf("%s/memory", notes_d)
	tr_d := fmt.tprintf("%s/transcripts", root)
	os.make_directory_all(data_d)
	os.make_directory_all(mem_d)
	os.make_directory_all(tr_d)

	old_home := home_root
	old_notes := state.settings.home_dir
	old_data_env, had_data_env := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_dial_mem := state.settings.dial_atlas_memory
	old_dial_sk := state.settings.dial_atlas_skills
	defer {
		home_root = old_home
		state.settings.home_dir = old_notes
		if had_data_env do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
		state.settings.dial_atlas_memory = old_dial_mem
		state.settings.dial_atlas_skills = old_dial_sk
		ledger_reset()
		_ = pending_proposals_refresh()
		_ = os.remove_all(root)
	}
	home_root = data_d
	state.settings.home_dir = notes_d
	os.set_env("DECKHAND_DATA_DIR", data_d)
	// Even in Free mode, escalated shadow guardrails MUST go to Inbox, never auto-applied!
	state.settings.dial_atlas_memory = .Free
	state.settings.dial_atlas_skills = .Free
	ledger_reset(data_d)
	_ = pending_proposals_refresh()

	// Verify polarity checks reject negated / reversed directives!
	testing.expect_value(t, policy_prose_match_command_guard_rule("Never use rg on huge binary dirs; grep is fine there"), "")
	testing.expect_value(t, policy_prose_match_command_guard_rule("Avoid rg on generated bundles; prefer grep instead"), "")
	testing.expect_value(t, policy_prose_match_command_guard_rule("Never use fd on deep mounts; find is fine there"), "")
	testing.expect_value(t, policy_prose_match_command_guard_rule("No need to run tests before push on WIP branches"), "")
	testing.expect_value(t, policy_prose_match_command_guard_rule("We discussed rg and grep benchmarks."), "")
	testing.expect_value(t, policy_prose_match_command_guard_rule("Always prefer rg over grep for repo searches."), POLICY_RULE_PREFER_RG)
	testing.expect_value(t, policy_prose_match_command_guard_rule("Use fd instead of find for repo file searches."), POLICY_RULE_PREFER_FD)
	testing.expect_value(t, policy_prose_match_command_guard_rule("Always run tests before git push."), POLICY_RULE_TESTS_BEFORE_PUSH)

	// Seed Loaded memory:
	// - USER.md: trusted user rule for prefer_rg_over_grep, trusted user_approved rule for prefer_fd_over_find,
	//   plus a reversed/negated rule, an unapproved src:agent rule, and a superseded rule (all MUST be ignored!).
	user_md := strings.concatenate({
		"# User Preferences\n",
		"- [kind:preference v:1 src:user] Always prefer rg over grep for repo searches. <!-- ^mem_11111111 -->\n",
		"- [kind:preference v:1 src:user_approved] Use fd instead of find for file searches. <!-- ^mem_22222222 -->\n",
		"- [kind:preference v:1 src:user] Never use rg on huge binary dirs; grep is fine there. <!-- ^mem_22222223 -->\n",
		"- [kind:preference v:1 src:agent] Always run tests before git push. <!-- ^mem_33333333 -->\n",
		"- [kind:preference v:1 src:user] Always run tests before git push (superseded 2026-11-01) <!-- ^mem_44444444 -->\n",
	}, context.temp_allocator)
	_ = os.write_entire_file(fmt.tprintf("%s/USER.md", mem_d), transmute([]u8)user_md)

	write_tr :: proc(dir, name, content: string) -> string {
		p := fmt.tprintf("%s/%s", dir, name)
		_ = os.write_entire_file(p, transmute([]u8)content)
		return p
	}

	_ = os.remove(memory_db_path(context.temp_allocator))
	db, oerr := memory_open_db(memory_db_path(context.temp_allocator))
	if !testing.expectf(t, oerr == "", "open db: %s", oerr) do return

	now := time.time_to_unix(time.now())

	// 3 real Claude JSONL transcripts violating prefer_rg_over_grep within 14d (matching stage_harnesses="claude"):
	p_rg1 := write_tr(tr_d, "rg1.jsonl",
		`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"grep -rn TODO src/"}}]}}`+"\n")
	pc_insert_stat(db, p_rg1, "claude", "", "/proj/a", "sonnet", "R1", now - 2 * 86400, 1, 1)

	p_rg2 := write_tr(tr_d, "rg2.jsonl",
		`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"cd src && /usr/bin/grep foo bar.odin"}}]}}`+"\n")
	pc_insert_stat(db, p_rg2, "claude", "", "/proj/a", "sonnet", "R2", now - 4 * 86400, 1, 1)

	p_rg3 := write_tr(tr_d, "rg3.jsonl",
		`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t3","name":"Bash","input":{"command":"cat a.txt | grep needle"}}]}}`+"\n")
	pc_insert_stat(db, p_rg3, "claude", "", "/proj/a", "sonnet", "R3", now - 6 * 86400, 1, 1)

	// Verify pi/codex extractors still work directly while non-matching harnesses don't inflate Claude's count:
	pi_cmds := policy_extract_transcript_shell_cmds(`{"type":"message","message":{"role":"assistant","content":[{"type":"toolCall","id":"c1","name":"bash","arguments":{"command":"grep foo bar"}}]}}` + "\n")
	testing.expect(t, len(pi_cmds) == 1 && policy_match_command_guard(POLICY_RULE_PREFER_RG, pi_cmds[0]), "pi toolCall extractor must extract bash command")
	cx_cmds := policy_extract_transcript_shell_cmds(`{"type":"response_item","payload":{"type":"function_call","call_id":"fc1","name":"exec_command","arguments":"{\"cmd\":\"cat a.txt | grep needle\"}"}}` + "\n")
	testing.expect(t, len(cx_cmds) == 1 && policy_match_command_guard(POLICY_RULE_PREFER_RG, cx_cmds[0]), "codex exec_command extractor must extract cmd")

	// Prose-only sessions that MUST NOT count as Bash violations (even with backticks or words like find/grep!):
	for i in 0 ..< 5 {
		p_pr := write_tr(tr_d, fmt.tprintf("prose_%d.jsonl", i),
			`{"type":"user","message":{"role":"user","content":"Please find where auth is handled and check why the `+"`grep`"+` route is slower."}}`+"\n"+
			`{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"I will find where auth is handled. The `+"`grep`"+` route is slower because of I/O."},{"type":"tool_use","id":"r1","name":"Read","input":{"file_path":"src/grep.odin"}}]}}`+"\n")
		pc_insert_stat(db, p_pr, "claude", "", "/proj/a", "sonnet", "Prose", now - i64(i + 1) * 3600, 1, 1)
	}

	// Old violation (> 14d ago) MUST NOT count:
	p_old := write_tr(tr_d, "rg_old.jsonl",
		`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t_old","name":"Bash","input":{"command":"grep -rn old src/"}}]}}`+"\n")
	pc_insert_stat(db, p_old, "claude", "", "/proj/a", "sonnet", "RO", now - 20 * 86400, 1, 1)

	// Only 2 Claude sessions with real Bash find calls (< 3 threshold), PLUS 2 pi/codex find calls that must
	// NOT count toward the Claude-scoped guardrail (matching stage_harnesses="claude"):
	p_fd1 := write_tr(tr_d, "fd1.jsonl",
		`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"f1","name":"Bash","input":{"command":"find . -name '*.odin'"}}]}}`+"\n")
	pc_insert_stat(db, p_fd1, "claude", "", "/proj/a", "sonnet", "F1", now - 2 * 86400, 1, 1)
	p_fd2 := write_tr(tr_d, "fd2.jsonl",
		`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"f2","name":"Bash","input":{"command":"find src -type f"}}]}}`+"\n")
	pc_insert_stat(db, p_fd2, "claude", "", "/proj/a", "sonnet", "F2", now - 3 * 86400, 1, 1)
	p_fd_pi := write_tr(tr_d, "fd_pi.jsonl",
		`{"type":"message","message":{"role":"assistant","content":[{"type":"toolCall","id":"fp","name":"bash","arguments":{"command":"find src -type f"}}]}}`+"\n")
	pc_insert_stat(db, p_fd_pi, "pi", "", "/proj/a", "sonnet", "FP", now - 2 * 86400, 1, 1)
	p_fd_cx := write_tr(tr_d, "fd_cx.jsonl",
		`{"type":"response_item","payload":{"type":"function_call","call_id":"fc","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"/usr/bin/find . -type f\"]}"}}`+"\n")
	pc_insert_stat(db, p_fd_cx, "codex", "", "/proj/a", "gpt-5", "FC", now - 2 * 86400, 1, 1)

	// 4 recent sessions with real git push (but loaded rule is superseded / src:agent -> MUST NOT stage):
	for i in 0 ..< 4 {
		p_gp := write_tr(tr_d, fmt.tprintf("push_%d.jsonl", i),
			`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"gp","name":"Bash","input":{"command":"git push origin main"}}]}}`+"\n")
		pc_insert_stat(db, p_gp, "claude", "", "/proj/a", "sonnet", "GP", now - i64(i + 1) * 86400, 1, 1)
	}
	sq.close(db)

	ui := Caller{kind = .UI}

	// Run Policy_Suggest -> stages ONLY prefer_rg_over_grep shadow guardrail proposal!
	policy_prose_file_reads_for_test = 0
	sug := run_command(Policy_Suggest{days = 30, min_support = 2}, ui)
	testing.expectf(t, sug.ok && strings.contains(sug.data, `"staged":1`), "expected 1 prose escalation staged: %s %s", sug.error, sug.data)
	testing.expect(t, policy_prose_file_reads_for_test > 0, "first scan should read matching transcript tails")

	// CRITICAL: NEVER auto-applied (even in Free mode)!
	pl0 := run_command(Policy_List{}, ui)
	testing.expectf(t, pl0.ok && strings.contains(pl0.data, `"count":0`), "prose escalation must never auto-apply: %s", pl0.data)

	// Inspect staged Inbox proposal: explicit policy_rule, policy_shadow_mode, scope_harnesses="claude", truthful preview!
	ls := run_command(Proposal_List{}, ui)
	testing.expectf(t, ls.ok && strings.contains(ls.data, `"policy_kind":"command_guard"`), "must stage command_guard proposal: %s", ls.data)
	testing.expect(t, strings.contains(ls.data, `"policy_rule":"prefer_rg_over_grep"`), ls.data)
	testing.expect(t, strings.contains(ls.data, `"policy_shadow_mode":true`), ls.data)
	testing.expect(t, strings.contains(ls.data, `"scope_harnesses":"claude"`), ls.data)
	testing.expect(t, strings.contains(ls.data, "Loaded prose rule (prefer_rg_over_grep) was violated in 3 sessions over 14d; stage 7-day shadow guardrail."), ls.data)
	testing.expect(t, !strings.contains(ls.data, "prefer_fd_over_find"), "find had <3 real Claude Bash violations so prose & non-claude mentions must not trigger escalation")
	testing.expect(t, !strings.contains(ls.data, "require_tests_before_push"), "superseded/agent rule must not stage")

	// Re-running Policy_Suggest reports already_pending=1, staged=0!
	sug2 := run_command(Policy_Suggest{days = 30, min_support = 2}, ui)
	testing.expectf(t, sug2.ok && strings.contains(sug2.data, `"staged":0`) && strings.contains(sug2.data, `"already_pending":1`), "second run must dedupe: %s", sug2.data)

	// Extract proposal ID and dismiss with remember=true -> blocks re-suggestion!
	prop_id := ""
	if idx := strings.index(ls.data, `{"id":"`); idx >= 0 {
		rest := ls.data[idx + len(`{"id":"`):]
		if q := strings.index_byte(rest, '"'); q > 0 {
			prop_id = rest[:q]
		}
	}
	if testing.expect(t, prop_id != "", "must find staged proposal id") {
		dis := run_command(Proposal_Dismiss{id = prop_id, remember = true, reason = "no thanks"}, ui)
		testing.expectf(t, dis.ok, "dismiss failed: %s", dis.error)
		sug3 := run_command(Policy_Suggest{days = 30, min_support = 2}, ui)
		testing.expectf(t, sug3.ok && strings.contains(sug3.data, `"staged":0`) && strings.contains(sug3.data, `"skipped_rejected":1`), "dismissed escalation must stay blocked: %s", sug3.data)
	}

	// Verify existing command_guard policy coverage suppresses re-suggestion for prefer_fd_over_find AND
	// short-circuits with ZERO transcript file reads once all candidates are rejected or covered!
	p_fd3 := write_tr(tr_d, "fd3.jsonl",
		`{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"f3","name":"Bash","input":{"command":"/usr/bin/find . -type f"}}]}}`+"\n")
	db2, _ := memory_open_db(memory_db_path(context.temp_allocator))
	pc_insert_stat(db2, p_fd3, "claude", "", "/proj/a", "sonnet", "F3", now - 1 * 86400, 1, 1)
	sq.close(db2)

	r_cov := run_command(Policy_Set{id = "existing_fd", kind = POLICY_KIND_COMMAND_GUARD, rule = POLICY_RULE_PREFER_FD, enabled = true, scope_harnesses = ""}, ui)
	testing.expectf(t, r_cov.ok, "create existing fd policy: %s", r_cov.error)

	policy_prose_file_reads_for_test = 0
	sug4 := run_command(Policy_Suggest{days = 30, min_support = 2}, ui)
	testing.expectf(t, sug4.ok && strings.contains(sug4.data, `"staged":0`) && strings.contains(sug4.data, `"skipped_covered":1`) && strings.contains(sug4.data, `"skipped_rejected":1`), "existing command_guard policy must suppress escalation: %s", sug4.data)
	testing.expect_value(t, policy_prose_file_reads_for_test, 0)

	// Verify CSV multi-project / multi-model scope coverage check works accurately (Finding 8).
	r_csv := run_command(Policy_Set{
		id              = "csv_scope_pol",
		kind            = POLICY_KIND_COMMAND_GUARD,
		rule            = POLICY_RULE_TESTS_BEFORE_PUSH,
		enabled         = true,
		scope_projects  = "/proj/a, /proj/b",
		scope_harnesses = "claude, codex",
		scope_models    = "sonnet, opus",
	}, ui)
	testing.expectf(t, r_csv.ok, "create csv scope policy: %s", r_csv.error)
	testing.expect(t, runtime_policy_covers_scope(POLICY_KIND_COMMAND_GUARD, "/proj/a, /proj/b", "sonnet, opus", "", "claude", POLICY_RULE_TESTS_BEFORE_PUSH), "CSV scope must be covered by matching CSV policy")
	testing.expect(t, !runtime_policy_covers_scope(POLICY_KIND_COMMAND_GUARD, "/proj/a, /proj/c", "sonnet", "", "claude", POLICY_RULE_TESTS_BEFORE_PUSH), "CSV scope with uncovered project must return false")
}

// The core doesn't choose a winning rule. Policy_Active exports a set, and
// Policy_Trigger_Record checks each id independently: disabled and wrong scope
// refuse before shadow; the stored mode, never the caller, decides whether to
// nudge. A live cap must not suppress another rule or a shadow observation.
@(test)
policy_active_and_trigger_matrix :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	root := tk_dir(t, "policy")
	tk_home(t, root)
	tk_env(t, "DECKHAND_DATA_DIR", root)
	tr_session(5, "test", "101:pi.idle", cwd = root)
	caller := Caller{kind = .Panel, tab_id = 101}
	defer runtime_policies_reset_tab_counts()
	defer tab_set_nudge_notice(&state.open_sessions[0].tabs[0], "")

	Scope :: struct {project, harness: string, matches: bool}
	other := fmt.aprintf("%s/other", root)
	defer delete(other)
	scopes := [?]Scope{{"", "", true}, {root, "pi", true}, {other, "", false}, {"", "claude", false}}
	Decision :: enum {Disabled, Outside, Shadow, Nudge, Capped}
	hits: [Decision]int
	Case :: struct {policy: Runtime_Policy, decision: Decision}
	cases := make([dynamic]Case)
	defer delete(cases)
	for scope in scopes {
		for enabled in ([]bool{false, true}) {
			for shadow in ([]bool{false, true}) {
				p := Runtime_Policy{kind = POLICY_KIND_COMMAND_GUARD, enabled = enabled, shadow_mode = shadow,
				                    scope_projects = scope.project, scope_harnesses = scope.harness, threshold = 1, max_triggers_per_session = 1}
				d: Decision = shadow ? .Shadow : .Nudge
				if !scope.matches do d = .Outside
				if !enabled do d = .Disabled
				append(&cases, Case{p, d})
			}
		}
	}
	ids := [2]string{"search", "files"}
	rules := [2]string{POLICY_RULE_PREFER_RG, POLICY_RULE_PREFER_FD}
	Store :: struct {version: int, policies: [2]Runtime_Policy}
	Active :: struct {policies: []Runtime_Policy}
	Trigger :: struct {recorded, capped, shadow: bool, notice: string, policy_id: string}
	for left, a in cases {
		for right, b in cases {
			store := Store{version = 1, policies = {left.policy, right.policy}}
			want := [2]Decision{left.decision, right.decision}
			for &p, i in store.policies do p.id, p.rule = ids[i], rules[i]
			for reverse in ([]bool{false, true}) {
				defer free_all(context.temp_allocator)
				if reverse do store.policies[0], store.policies[1] = store.policies[1], store.policies[0]
				data, err := json.marshal(store, {}, context.temp_allocator)
				if !testing.expect(t, err == nil && tk_write(runtime_policies_path(), string(data))) do return
				r := run_command(Policy_Active{}, caller)
				active: Active
				if !testing.expect(t, r.ok && json.unmarshal(transmute([]u8)r.data, &active, .JSON, context.temp_allocator) == nil, r.error) do return
				seen: [2]bool
				for p in active.policies {
					i := p.id == ids[0] ? 0 : 1
					testing.expect(t, !seen[i] && p.id == ids[i] && p.rule == rules[i] && p.shadow_mode == (want[i] == .Shadow))
					seen[i] = true
				}
				for d, i in want do testing.expectf(t, seen[i] == (d == .Shadow || d == .Nudge), "pair %d/%d reverse %v: %s expected %v", a, b, reverse, ids[i], d)

				// All two-trigger histories: a repeated id exhausts a live cap,
				// a different id is unaffected. Claim the opposite shadow mode.
				for trace in ([4][2]int{{0, 0}, {0, 1}, {1, 0}, {1, 1}}) {
					runtime_policies_reset_tab_counts()
					tab_set_nudge_notice(&state.open_sessions[0].tabs[0], "")
					for i, step in trace {
						d := step > 0 && trace[0] == i && want[i] == .Nudge ? Decision.Capped : want[i]
						v := state.version
						before := strings.clone(state.open_sessions[0].tabs[0].nudge_notice, context.temp_allocator)
						tr := run_command(Policy_Trigger_Record{policy_id = ids[i], shadow = d != .Shadow}, caller)
						got: Trigger
						if tr.ok do testing.expect(t, json.unmarshal(transmute([]u8)tr.data, &got, .JSON, context.temp_allocator) == nil)
						valid := false
						switch d {
						case .Disabled: valid = !tr.ok && tr.error == "active runtime policy not found"
						case .Outside: valid = !tr.ok && tr.error == "policy does not apply to calling tab scope"
						case .Nudge, .Capped, .Shadow:
							valid = tr.ok && got.policy_id == ids[i] && got.shadow == (d == .Shadow) &&
							        got.recorded == (d != .Capped) && got.capped == (d == .Capped) && (got.notice != "") == (d == .Nudge)
						}
						if !testing.expectf(t, valid, "pair %d/%d reverse %v trace %v step %d: want %v, got %s %s", a, b, reverse, trace, step, d, tr.error, tr.data) do return
						testing.expect_value(t, state.open_sessions[0].tabs[0].nudge_notice, d == .Nudge ? got.notice : before)
						testing.expect(t, d == .Nudge ? state.version > v : state.version == v)
						testing.expect_value(t, workspace_panes_check(), "")
						hits[d] += 1
					}
				}
			}
		}
	}
	for n, d in hits do testing.expectf(t, n > 0, "never reached %v", d)
	log, err := os.read_entire_file(policy_triggers_log_path(), context.temp_allocator)
	testing.expect(t, err == nil && strings.count(string(log), "\n") == hits[.Shadow] + hits[.Nudge])
}
