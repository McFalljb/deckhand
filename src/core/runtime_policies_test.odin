package core

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"

@(test)
runtime_policies_validation_pi_only_and_permissions :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-rtpol-val-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	os.make_directory_all(data_d)

	old_home := home_root
	defer {
		home_root = old_home
		ledger_reset()
		runtime_policies_reset_tab_counts()
	}
	home_root = data_d
	ledger_reset(data_d)
	runtime_policies_reset_tab_counts()

	ui := Caller{kind = .UI}

	// Non-local / panel / web callers refused Policy_Set (who = .User_Here).
	testing.expect(t, !run_command(Policy_Set{id = "p1", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 3}, Caller{kind = .Panel, tab_id = 1}).ok, "panel refused policy_set")
	testing.expect(t, !run_command(Policy_Set{id = "p1", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 3}, Caller{kind = .UI, web = true}).ok, "web UI refused policy_set")
	testing.expect(t, !run_command(Policy_Set{id = "p1", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 3}, Caller{kind = .UI, hub = true}).ok, "hub refused policy_set")

	// Reject unsupported / cut policy kinds.
	r_bad_kind := run_command(Policy_Set{id = "p1", kind = "pre_stop_verify", enabled = true, threshold = 3}, ui)
	testing.expect(t, !r_bad_kind.ok, "pre_stop_verify must be rejected")
	r_bad_kind2 := run_command(Policy_Set{id = "p1", kind = "exploration_budget_nudge", enabled = true, threshold = 3}, ui)
	testing.expect(t, !r_bad_kind2.ok, "exploration_budget_nudge must be rejected")

	// Reject unknown harnesses; accept pi, claude, codex, CSV, and "" (all harnesses).
	r_bad_h := run_command(Policy_Set{id = "p1", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 3, scope_harnesses = "unknown_harness"}, ui)
	testing.expect(t, !r_bad_h.ok, "unknown_harness must be rejected")
	r_claude := run_command(Policy_Set{id = "p_cl", kind = POLICY_KIND_COMMAND_GUARD, rule = POLICY_RULE_PREFER_RG, enabled = true, scope_harnesses = "claude"}, ui)
	testing.expectf(t, r_claude.ok && strings.contains(r_claude.data, `"scope_harnesses":"claude"`) && strings.contains(r_claude.data, POLICY_NUDGE_PREFER_RG), "claude command_guard must succeed: %s %s", r_claude.error, r_claude.data)
	r_codex := run_command(Policy_Set{id = "p_cx", kind = POLICY_KIND_COMMAND_GUARD, rule = POLICY_RULE_PREFER_FD, enabled = true, scope_harnesses = "codex"}, ui)
	testing.expectf(t, r_codex.ok && strings.contains(r_codex.data, `"scope_harnesses":"codex"`) && strings.contains(r_codex.data, POLICY_NUDGE_PREFER_FD), "codex command_guard must succeed: %s %s", r_codex.error, r_codex.data)
	r_multi := run_command(Policy_Set{id = "p_multi", kind = POLICY_KIND_COMMAND_GUARD, rule = POLICY_RULE_TESTS_BEFORE_PUSH, enabled = true, scope_harnesses = "pi, claude, codex"}, ui)
	testing.expectf(t, r_multi.ok && strings.contains(r_multi.data, `"scope_harnesses":"pi, claude, codex"`) && strings.contains(r_multi.data, POLICY_NUDGE_TESTS_BEFORE_PUSH), "multi-harness command_guard must succeed: %s %s", r_multi.error, r_multi.data)

	// command_guard rule validation: fail closed on missing/unknown rule; reject rule on non-command_guard.
	testing.expect(t, !run_command(Policy_Set{id = "p_bad_r1", kind = POLICY_KIND_COMMAND_GUARD, enabled = true}, ui).ok, "command_guard without rule rejected")
	testing.expect(t, !run_command(Policy_Set{id = "p_bad_r2", kind = POLICY_KIND_COMMAND_GUARD, rule = "arbitrary_regex_.*", enabled = true}, ui).ok, "unknown command_guard rule rejected")
	testing.expect(t, !run_command(Policy_Set{id = "p_bad_r3", kind = POLICY_KIND_ERROR_STREAK, rule = POLICY_RULE_PREFER_RG, enabled = true, threshold = 3}, ui).ok, "rule on error_streak rejected")

	// Threshold bounds validation: error_streak_redirect (2..10), exact_retry_blocker (2..5), command_guard (1..10, default 1).
	testing.expect(t, !run_command(Policy_Set{id = "p1", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 1}, ui).ok, "error_streak threshold 1 rejected")
	testing.expect(t, !run_command(Policy_Set{id = "p1", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 11}, ui).ok, "error_streak threshold 11 rejected")
	testing.expect(t, !run_command(Policy_Set{id = "p1", kind = POLICY_KIND_EXACT_RETRY, enabled = true, threshold = 1}, ui).ok, "exact_retry threshold 1 rejected")
	testing.expect(t, !run_command(Policy_Set{id = "p1", kind = POLICY_KIND_EXACT_RETRY, enabled = true, threshold = 6}, ui).ok, "exact_retry threshold 6 rejected")
	testing.expect(t, !run_command(Policy_Set{id = "p1", kind = POLICY_KIND_COMMAND_GUARD, rule = POLICY_RULE_PREFER_RG, enabled = true, threshold = 11}, ui).ok, "command_guard threshold 11 rejected")
	testing.expect(t, !run_command(Policy_Set{id = "p1", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 3, max_triggers_per_session = 11}, ui).ok, "max_triggers 11 rejected")

	// Fail closed on invalid scope syntax.
	testing.expect(t, !run_command(Policy_Set{id = "p1", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 3, scope_models = "[qwen]"}, ui).ok, "invalid bracket scope rejected")

	// Valid creation succeeds with fixed vetted nudge_text and preserves empty scope_harnesses (= all harnesses) or explicit "pi".
	r_ok := run_command(Policy_Set{id = "p1", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 4, max_triggers_per_session = 2, scope_harnesses = "pi", scope_models = "qwen", why = "stop error loops"}, ui)
	if testing.expectf(t, r_ok.ok, "valid policy_set failed: %s", r_ok.error) {
		testing.expect(t, strings.contains(r_ok.data, POLICY_NUDGE_ERROR_STREAK), "must return fixed vetted nudge_text")
		testing.expect(t, strings.contains(r_ok.data, `"scope_harnesses":"pi"`), "must store normalized pi harness")
	}
	r_all := run_command(Policy_Set{id = "p_all", kind = POLICY_KIND_COMMAND_GUARD, rule = POLICY_RULE_PREFER_RG, enabled = true}, ui)
	if testing.expectf(t, r_all.ok, "all-harness command_guard failed: %s", r_all.error) {
		testing.expect(t, strings.contains(r_all.data, `"scope_harnesses":""`), "empty scope_harnesses means all harnesses")
		testing.expect(t, strings.contains(r_all.data, `"threshold":1`), "command_guard threshold defaults to 1")
	}

	// Policy_List allowed for UI, refused for Panel.
	testing.expect(t, !run_command(Policy_List{}, Caller{kind = .Panel, tab_id = 1}).ok, "panel refused policy_list")
	r_list := run_command(Policy_List{}, ui)
	testing.expectf(t, r_list.ok && strings.contains(r_list.data, `"id":"p1"`), "policy_list should contain p1: %s", r_list.data)
}

@(test)
runtime_policies_per_policy_ledger_undo_and_circuit_breaker :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-rtpol-undo-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	os.make_directory_all(data_d)

	old_home := home_root
	old_paused := state.settings.learning_paused
	old_resumed := state.settings.learning_resumed_ts
	defer {
		home_root = old_home
		state.settings.learning_paused = old_paused
		state.settings.learning_resumed_ts = old_resumed
		for &x in state.notices.items do notice_free(&x)
		delete(state.notices.items)
		state.notices.items = nil
		ledger_reset()
		runtime_policies_reset_tab_counts()
	}
	home_root = data_d
	state.settings.learning_paused = false
	state.settings.learning_resumed_ts = 0
	ledger_reset(data_d)
	runtime_policies_reset_tab_counts()

	ui := Caller{kind = .UI}

	// Create two distinct policies A and B.
	ra := run_command(Policy_Set{id = "pol_a", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 3, why = "A"}, ui)
	rb := run_command(Policy_Set{id = "pol_b", kind = POLICY_KIND_EXACT_RETRY, enabled = true, threshold = 3, why = "B"}, ui)
	testing.expectf(t, ra.ok && rb.ok, "policy_set A & B must succeed: %s / %s", ra.error, rb.error)

	// Ledger check must report clean for both .Policy entries.
	chk := run_command(Ledger_Check{kind = "policy"}, ui)
	testing.expectf(t, chk.ok && strings.contains(chk.data, `"clean":2`) && strings.contains(chk.data, `"out_of_band":[]`), "ledger_check for policy must be clean: %s", chk.data)

	// Update pol_a threshold 3 -> 5, then undo ONLY policy:pol_a -> pol_a reverts to 3 while pol_b stays untouched!
	ra2 := run_command(Policy_Set{id = "pol_a", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 5, why = "raise A"}, ui)
	testing.expectf(t, ra2.ok, "update pol_a failed: %s", ra2.error)

	u1 := run_command(Ledger_Undo{id = "policy:pol_a"}, ui)
	testing.expectf(t, u1.ok && strings.contains(u1.data, `"undone":1`), "undo policy:pol_a failed: %s %s", u1.error, u1.data)

	ls1 := run_command(Policy_List{}, ui)
	testing.expect(t, strings.contains(ls1.data, `"id":"pol_a"`) && strings.contains(ls1.data, `"threshold":3`), "pol_a must revert to threshold 3")
	testing.expect(t, strings.contains(ls1.data, `"id":"pol_b"`) && strings.contains(ls1.data, `"kind":"exact_retry_blocker"`), "pol_b must remain completely untouched")

	// Undo newly-created policy:pol_b -> removes pol_b while pol_a remains intact!
	u2 := run_command(Ledger_Undo{id = "policy:pol_b"}, ui)
	testing.expectf(t, u2.ok && strings.contains(u2.data, `"undone":1`), "undo policy:pol_b failed: %s %s", u2.error, u2.data)

	ls2 := run_command(Policy_List{}, ui)
	testing.expect(t, strings.contains(ls2.data, `"id":"pol_a"`), "pol_a must remain intact after undoing pol_b")
	testing.expect(t, !strings.contains(ls2.data, `"id":"pol_b"`), "pol_b must be removed after undoing its creation")

	// Verify .Policy agent-authored changes are included in the >30% 7-day learning undo circuit breaker.
	// Create 5 agent-authored policy changes and undo 2 (40% > 30%, total >= 5) -> trips breaker!
	for i in 1 ..= 5 {
		pid := fmt.tprintf("pol_cb_%d", i)
		_, perr := policy_set_internal(pid, POLICY_KIND_ERROR_STREAK, true, 3, 3, "", "pi", "", "cluster", "atlas-policy")
		testing.expectf(t, perr == "", "agent policy_set_internal %s failed: %s", pid, perr)
	}
	testing.expect(t, run_command(Ledger_Undo{id = "policy:pol_cb_1"}, ui).ok, "undo pol_cb_1")
	st20 := review_check_circuit_breaker(apply_pause = false)
	testing.expect(t, !st20.tripped && st20.total_agent_changes == 5 && st20.reverted_changes == 1, "1/5 = 20% must not trip breaker")

	testing.expect(t, run_command(Ledger_Undo{id = "policy:pol_cb_2"}, ui).ok, "undo pol_cb_2")
	st40 := review_check_circuit_breaker(apply_pause = true)
	testing.expect(t, st40.tripped && st40.total_agent_changes == 5 && st40.reverted_changes == 2, "2/5 = 40% .Policy undo rate must trip learning circuit breaker")
	testing.expect(t, state.settings.learning_paused, "circuit breaker must auto-pause learning")
}

@(test)
runtime_policies_active_scoping_mod_denial_and_trigger_record :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-rtpol-act-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	main_repo := fmt.tprintf("%s/repo", root)
	wt_repo := fmt.tprintf("%s/repo-wt", root)
	os.make_directory_all(data_d)
	os.make_directory_all(fmt.tprintf("%s/.git/worktrees/wt1", main_repo))
	os.make_directory_all(wt_repo)
	_ = os.write_entire_file(fmt.tprintf("%s/.git/worktrees/wt1/commondir", main_repo), transmute([]u8)string("../..\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/.git/worktrees/wt1/gitdir", main_repo), transmute([]u8)fmt.tprintf("%s/.git\n", wt_repo))
	_ = os.write_entire_file(fmt.tprintf("%s/.git", wt_repo), transmute([]u8)fmt.tprintf("gitdir: %s/.git/worktrees/wt1\n", main_repo))

	old_home := home_root
	old_open := state.open_sessions
	defer {
		home_root = old_home
		state.open_sessions = old_open
		ledger_reset()
		runtime_policies_reset_tab_counts()
	}
	home_root = data_d
	ledger_reset(data_d)
	runtime_policies_reset_tab_counts()

	// Build an in-memory pi session in the linked worktree + a Claude tab in the same repo.
	pi_tab_id: u64 = 9001
	cl_tab_id: u64 = 9002
	s_pi := Open_Session{id = 8001, agent = .Pi, cwd = wt_repo}
	s_pi.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&s_pi.tabs, Tab{id = pi_tab_id, kind = Pi_Tab{model = "anthropic/claude-haiku-4-5:medium"}, title = "pi", status = .Running})
	append(&s_pi.tabs, Tab{id = cl_tab_id, kind = Claude_Tab{harness = .Claude, model = "claude-haiku-4-5"}, title = "Claude", status = .Running})
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	append(&state.open_sessions, s_pi)

	ui := Caller{kind = .UI}
	// Policy scoped to main_repo + pi + haiku (must match worktree pi tab, NOT Claude tab!).
	r1 := run_command(Policy_Set{id = "pol_match", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 3, max_triggers_per_session = 2, scope_projects = main_repo, scope_harnesses = "pi", scope_models = "haiku"}, ui)
	// Policy scoped to qwen (must NOT match haiku tab).
	r2 := run_command(Policy_Set{id = "pol_qwen", kind = POLICY_KIND_EXACT_RETRY, enabled = true, threshold = 3, scope_models = "qwen"}, ui)
	// Disabled policy (must NOT be returned).
	r3 := run_command(Policy_Set{id = "pol_off", kind = POLICY_KIND_EXACT_RETRY, enabled = false, threshold = 3}, ui)
	testing.expect(t, r1.ok && r2.ok && r3.ok, "setup policies must succeed")

	// Pi tab receives ONLY pol_match with fixed vetted nudge_text.
	act_pi := run_command(Policy_Active{}, Caller{kind = .Panel, tab_id = pi_tab_id})
	testing.expectf(t, act_pi.ok, "policy_active pi failed: %s", act_pi.error)
	testing.expect(t, strings.contains(act_pi.data, `"id":"pol_match"`) && strings.contains(act_pi.data, POLICY_NUDGE_ERROR_STREAK), "pi tab must receive matching policy")
	testing.expect(t, !strings.contains(act_pi.data, `"id":"pol_qwen"`), "non-matching model policy must be excluded")
	testing.expect(t, !strings.contains(act_pi.data, `"id":"pol_off"`), "disabled policy must be excluded")

	// Switching model parameter to qwen returns pol_qwen instead!
	act_qwen := run_command(Policy_Active{model = "openrouter/qwen3.5-35b-a3b"}, Caller{kind = .Panel, tab_id = pi_tab_id})
	testing.expect(t, act_qwen.ok && strings.contains(act_qwen.data, `"id":"pol_qwen"`) && !strings.contains(act_qwen.data, `"id":"pol_match"`), "explicit model arg overrides tab model")

	// Non-pi callers (Claude tab) receive empty list.
	act_cl := run_command(Policy_Active{}, Caller{kind = .Panel, tab_id = cl_tab_id, claude = true})
	testing.expectf(t, act_cl.ok && act_cl.data == `{"policies":[]}`, "claude tab must receive empty policies: %s", act_cl.data)

	// .Mod caller is DENIED policy_active even with all Mod_Caps.
	act_mod := run_command(Policy_Active{}, Caller{kind = .Mod, mod_id = "m1", mod_caps = MOD_CAPS_ALL})
	testing.expect(t, !act_mod.ok, ".Mod must be denied policy_active")

	// Policy_Trigger_Record: refused for UI and Claude tab; succeeds for pi tab.
	testing.expect(t, !run_command(Policy_Trigger_Record{policy_id = "pol_match"}, ui).ok, "UI refused policy_trigger_record")
	testing.expect(t, !run_command(Policy_Trigger_Record{policy_id = "pol_match"}, Caller{kind = .Panel, tab_id = cl_tab_id, claude = true}).ok, "Claude tab refused policy_trigger_record")
	testing.expect(t, !run_command(Policy_Trigger_Record{policy_id = "pol_off"}, Caller{kind = .Panel, tab_id = pi_tab_id}).ok, "disabled policy_id refused")

	tr1 := run_command(Policy_Trigger_Record{policy_id = "pol_match", triggers_in_session = 1}, Caller{kind = .Panel, tab_id = pi_tab_id})
	testing.expectf(t, tr1.ok && strings.contains(tr1.data, `"auto_paused":false`), "trigger 1 failed: %s %s", tr1.error, tr1.data)
	testing.expect(t, state.open_sessions[0].tabs[0].nudge_notice == POLICY_NOTICE_ERROR_STREAK, "tab.nudge_notice must be set")

	// 2nd trigger hits max_triggers_per_session (2) -> auto_paused = true.
	tr2 := run_command(Policy_Trigger_Record{policy_id = "pol_match", triggers_in_session = 2}, Caller{kind = .Panel, tab_id = pi_tab_id})
	testing.expectf(t, tr2.ok && strings.contains(tr2.data, `"auto_paused":true`), "trigger 2 must auto_pause: %s", tr2.data)

	// Verify privacy-safe log contains only metadata (no prompt text) and exactly 2 lines (3rd capped trigger doesn't spam log).
	_ = run_command(Policy_Trigger_Record{policy_id = "pol_match", triggers_in_session = 3}, Caller{kind = .Panel, tab_id = pi_tab_id})
	log_raw, exists, rerr := memory_read_text_nofollow(policy_triggers_log_path(context.temp_allocator), context.temp_allocator)
	testing.expectf(t, rerr == "" && exists, "policy-triggers.jsonl must exist: %s", rerr)
	lines := strings.split(strings.trim_space(log_raw), "\n", context.temp_allocator)
	testing.expect_value(t, len(lines), 2)
	testing.expect(t, strings.contains(lines[0], `"policy_id":"pol_match"`) && !strings.contains(lines[0], "prompt"), "log line must be privacy-safe metadata only")

	// Clearing tab notice works cleanly.
	testing.expect(t, tab_clear_nudge_notice(&state.open_sessions[0].tabs[0]), "tab_clear_nudge_notice should return true")
	testing.expect(t, state.open_sessions[0].tabs[0].nudge_notice == "", "tab.nudge_notice must be empty after clear")

	// P2-4: Changing pi_session_id on the same tab resets core trigger counts.
	state.open_sessions[0].pi_session_id = "new-session-uuid"
	tr_new := run_command(Policy_Trigger_Record{policy_id = "pol_match", triggers_in_session = 1}, Caller{kind = .Panel, tab_id = pi_tab_id})
	testing.expectf(t, tr_new.ok && strings.contains(tr_new.data, `"triggers_in_session":1`) && strings.contains(tr_new.data, `"auto_paused":false`), "new pi_session_id must reset core trigger counts: %s", tr_new.data)
	_ = tab_clear_nudge_notice(&state.open_sessions[0].tabs[0])
}

@(test)
runtime_policies_fail_closed_on_unknown_entries_preserving_file :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-rtpol-unk-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	os.make_directory_all(data_d)

	old_home := home_root
	defer {
		home_root = old_home
		ledger_reset()
		runtime_policies_reset_tab_counts()
	}
	home_root = data_d
	ledger_reset(data_d)
	runtime_policies_reset_tab_counts()

	ui := Caller{kind = .UI}
	ra := run_command(Policy_Set{id = "pol_a", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 3, why = "A"}, ui)
	testing.expectf(t, ra.ok, "create pol_a failed: %s", ra.error)

	// Inject an unknown/future policy entry alongside pol_a on disk.
	store_path := runtime_policies_path(context.temp_allocator)
	raw_with_future := `{"version":1,"policies":[{"id":"pol_a","kind":"error_streak_redirect","enabled":true,"threshold":3,"max_triggers_per_session":3,"scope_projects":"","scope_harnesses":"pi","scope_models":"","why":"A","created_by":"user","created_ts":1,"updated_ts":1},{"id":"future_c","kind":"future_policy_v9","enabled":true,"threshold":3,"max_triggers_per_session":3,"scope_projects":"","scope_harnesses":"pi","scope_models":"","why":"future","created_by":"user","created_ts":1,"updated_ts":1}]}`
	_ = os.write_entire_file(store_path, transmute([]u8)raw_with_future)

	// P2-2: Both Policy_Set and Ledger_Undo must fail closed rather than silently wiping future_c!
	r_set := run_command(Policy_Set{id = "pol_b", kind = POLICY_KIND_EXACT_RETRY, enabled = true, threshold = 3}, ui)
	testing.expect(t, !r_set.ok && strings.contains(r_set.error, "refusing to overwrite"), "policy_set must fail closed on unknown entry")

	r_undo := run_command(Ledger_Undo{id = "policy:pol_a"}, ui)
	testing.expect(t, !r_undo.ok && strings.contains(r_undo.error, "refusing to overwrite"), "ledger_undo must fail closed on unknown entry")

	// Verify future_c is still intact on disk.
	after_raw, exists, rerr := memory_read_text_nofollow(store_path, context.temp_allocator)
	testing.expect(t, rerr == "" && exists && strings.contains(after_raw, `"id":"future_c"`), "unknown future policy must remain intact on disk")
}

@(test)
runtime_policies_command_guard_matcher :: proc(t: ^testing.T) {
	// prefer_rg_over_grep positives
	rg_hits := []string{
		"grep -rn foo src/",
		"/usr/bin/grep foo bar.txt",
		"FOO=1 BAR=\"a b\" grep -i baz .",
		"env -u LANG LC_ALL=C grep foo file",
		"sudo -E grep foo /etc/hosts",
		"command -p grep foo src/",
		"cat foo.txt | grep bar",
		"cd src && grep -r bar .",
		"ls || egrep 'a|b' file",
		"echo ok; fgrep literal file",
		"echo $(grep foo bar)",
		"x=`grep foo bar`",
	}
	for cmd in rg_hits {
		testing.expectf(t, policy_match_command_guard(POLICY_RULE_PREFER_RG, cmd), "prefer_rg_over_grep should match: %q", cmd)
	}

	// prefer_rg_over_grep negatives
	rg_misses := []string{
		"",
		"   ",
		"rg -n foo src/",
		"git log --grep=foo",
		`git log --grep "foo bar"`,
		"echo grep",
		`echo "grep -rn foo src/"`,
		`echo 'cd src && grep foo'`,
		"pgrep -f deckhand",
		"# grep -rn foo",
		"rg foo # instead of grep",
		"python3 -c 'import os; grep = 1'",
	}
	for cmd in rg_misses {
		testing.expectf(t, !policy_match_command_guard(POLICY_RULE_PREFER_RG, cmd), "prefer_rg_over_grep must NOT match: %q", cmd)
	}

	// prefer_fd_over_find positives & negatives
	fd_hits := []string{
		"find . -name '*.odin'",
		"cd repo && /usr/bin/find src -type f",
		"FOO=1 find src -maxdepth 2",
		"sudo find /var/log -name '*.log'",
	}
	for cmd in fd_hits {
		testing.expectf(t, policy_match_command_guard(POLICY_RULE_PREFER_FD, cmd), "prefer_fd_over_find should match: %q", cmd)
	}
	fd_misses := []string{
		"fd '\\.odin$'",
		"rg --files src/",
		"echo find",
		`echo "find . -name '*.odin'"`,
		"git log --grep=find",
		"# find . -type f",
	}
	for cmd in fd_misses {
		testing.expectf(t, !policy_match_command_guard(POLICY_RULE_PREFER_FD, cmd), "prefer_fd_over_find must NOT match: %q", cmd)
	}

	// require_tests_before_push positives & negatives
	push_hits := []string{
		"git push",
		"git push origin main",
		"git -C /repo --no-pager push -u origin feat",
		"/usr/bin/git -c user.name=test push",
		"git status && git push origin feat",
	}
	for cmd in push_hits {
		testing.expectf(t, policy_match_command_guard(POLICY_RULE_TESTS_BEFORE_PUSH, cmd), "require_tests_before_push should match: %q", cmd)
	}
	push_misses := []string{
		"git push --dry-run origin main",
		"git push -n origin main",
		"git push origin feat --dry-run",
		"git status",
		`git commit -m "run tests before git push"`,
		`echo "git push origin main"`,
		"# git push origin main",
	}
	for cmd in push_misses {
		testing.expectf(t, !policy_match_command_guard(POLICY_RULE_TESTS_BEFORE_PUSH, cmd), "require_tests_before_push must NOT match: %q", cmd)
	}

	// Heredoc & ${...} parameter expansion regressions (Finding 6):
	testing.expect(t, policy_match_command_guard(POLICY_RULE_TESTS_BEFORE_PUSH, "echo ${#a} && git push"), "${#a} must not split on { and hide git push")
	testing.expect(t, policy_match_command_guard(POLICY_RULE_PREFER_RG, "echo ${FOO:-bar} | grep baz"), "${FOO:-bar} must not break pipeline matching")
	testing.expect(t, !policy_match_command_guard(POLICY_RULE_PREFER_RG, "cat <<EOF\ngrep -rn foo src/\nEOF"), "heredoc body must not match grep")
	testing.expect(t, !policy_match_command_guard(POLICY_RULE_PREFER_FD, "cat <<'EOF'\nfind . -name '*.odin'\nEOF"), "quoted heredoc body must not match find")
	testing.expect(t, !policy_match_command_guard(POLICY_RULE_TESTS_BEFORE_PUSH, "cat <<-EOF\n\tgit push origin main\n\tEOF"), "tab-stripped heredoc body must not match git push")
	testing.expect(t, policy_match_command_guard(POLICY_RULE_PREFER_RG, "cat <<EOF\nIt's a test\nEOF\ngrep foo bar"), "apostrophe in heredoc must not corrupt quoting for subsequent grep")
	testing.expect(t, policy_match_command_guard(POLICY_RULE_PREFER_RG, "cat <<EOF | grep foo\nhello\nEOF"), "command piped on same line as <<EOF must still match")
	testing.expect(t, !policy_match_command_guard(POLICY_RULE_PREFER_RG, `cat <<< "grep foo"`), "here-string must not match grep")
	testing.expect(t, policy_match_command_guard(POLICY_RULE_PREFER_RG, "cat <<< \"x\"\ngrep -rn foo ."), "here-string must not queue bogus heredoc hiding subsequent grep")
	testing.expect(t, policy_match_command_guard(POLICY_RULE_PREFER_RG, "echo $((1<<2))\ngrep foo bar"), "arithmetic bit-shift << inside $((...)) must not queue bogus heredoc")
	testing.expect(t, policy_match_command_guard(POLICY_RULE_PREFER_RG, "echo $(((1+2)<<1)) && grep foo bar"), "nested parens inside $((...)) must not break subsequent grep")

	// Unknown rule fails closed.
	testing.expect(t, !policy_match_command_guard("unknown_rule", "grep foo bar"), "unknown rule must return false")
}

@(test)
runtime_policies_cross_harness_and_shadow_mode :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-rtpol-sh-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	repo := fmt.tprintf("%s/repo", root)
	os.make_directory_all(data_d)
	os.make_directory_all(repo)

	old_home := home_root
	old_open := state.open_sessions
	defer {
		home_root = old_home
		state.open_sessions = old_open
		ledger_reset()
		runtime_policies_reset_tab_counts()
		_ = os.remove_all(root)
	}
	home_root = data_d
	ledger_reset(data_d)
	runtime_policies_reset_tab_counts()

	pi_tab_id: u64 = 9101
	cl_tab_id: u64 = 9102
	cx_tab_id: u64 = 9103
	s := Open_Session{id = 8101, agent = .Pi, cwd = repo}
	s.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&s.tabs, Tab{id = pi_tab_id, kind = Pi_Tab{model = "claude-sonnet-4"}, title = "pi", status = .Running})
	append(&s.tabs, Tab{id = cl_tab_id, kind = Claude_Tab{harness = .Claude, session_id = "cl-sess-1", model = "claude-sonnet-4"}, title = "Claude", status = .Running})
	append(&s.tabs, Tab{id = cx_tab_id, kind = Claude_Tab{harness = .Codex, session_id = "cx-sess-1", model = "gpt-5.4"}, title = "Codex", status = .Running})
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	append(&state.open_sessions, s)

	ui := Caller{kind = .UI}
	cl_caller := Caller{kind = .Panel, tab_id = cl_tab_id, claude = true}
	cx_caller := Caller{kind = .Panel, tab_id = cx_tab_id, claude = true}
	pi_caller := Caller{kind = .Panel, tab_id = pi_tab_id}

	// Create a 7-day shadow command_guard policy scoped to claude + codex.
	r_sh := run_command(Policy_Set{
		id              = "pol_rg_shadow",
		kind            = POLICY_KIND_COMMAND_GUARD,
		rule            = POLICY_RULE_PREFER_RG,
		enabled         = true,
		scope_projects  = repo,
		scope_harnesses = "claude, codex",
		shadow_mode     = true,
		shadow_days     = 7,
		why             = "test 7d shadow mode",
	}, ui)
	testing.expectf(t, r_sh.ok && strings.contains(r_sh.data, `"shadow_mode":true`) && strings.contains(r_sh.data, `"rule":"prefer_rg_over_grep"`), "create shadow policy failed: %s %s", r_sh.error, r_sh.data)

	// Claude tab calling Policy_Active{harness="claude"} receives pol_rg_shadow with shadow_mode=true!
	act_cl := run_command(Policy_Active{harness = "claude"}, cl_caller)
	testing.expectf(t, act_cl.ok && strings.contains(act_cl.data, `"id":"pol_rg_shadow"`) && strings.contains(act_cl.data, `"shadow_mode":true`) && strings.contains(act_cl.data, POLICY_NUDGE_PREFER_RG), "claude active failed: %s", act_cl.data)

	// Codex tab calling Policy_Active{harness="codex"} also receives pol_rg_shadow!
	act_cx := run_command(Policy_Active{harness = "codex"}, cx_caller)
	testing.expectf(t, act_cx.ok && strings.contains(act_cx.data, `"id":"pol_rg_shadow"`), "codex active failed: %s", act_cx.data)

	// Pi tab does NOT receive claude,codex policy, and cannot spoof harness="claude"!
	act_pi := run_command(Policy_Active{}, pi_caller)
	testing.expectf(t, act_pi.ok && act_pi.data == `{"policies":[]}`, "pi must not get claude/codex policy: %s", act_pi.data)
	act_pi_spoof := run_command(Policy_Active{harness = "claude"}, pi_caller)
	testing.expectf(t, act_pi_spoof.ok && act_pi_spoof.data == `{"policies":[]}`, "pi must not spoof claude harness: %s", act_pi_spoof.data)

	// .Mod is denied Policy_Trigger_Record even with all caps.
	testing.expect(t, !run_command(Policy_Trigger_Record{policy_id = "pol_rg_shadow", shadow = true}, Caller{kind = .Mod, mod_id = "m1", mod_caps = MOD_CAPS_ALL}).ok, ".Mod must be denied policy_trigger_record")

	// Pi tab cannot record triggers for a claude,codex policy (scope mismatch).
	testing.expect(t, !run_command(Policy_Trigger_Record{policy_id = "pol_rg_shadow", shadow = true}, pi_caller).ok, "pi tab refused trigger for claude-only policy")

	// Claude tab records 3 shadow hits -> logged with shadow:true, NO nudge_notice set on tab!
	for _ in 0 ..< 3 {
		tr := run_command(Policy_Trigger_Record{policy_id = "pol_rg_shadow", shadow = true}, cl_caller)
		testing.expectf(t, tr.ok && strings.contains(tr.data, `"shadow":true`) && strings.contains(tr.data, `"notice":""`), "shadow trigger failed: %s %s", tr.error, tr.data)
	}
	testing.expect_value(t, state.open_sessions[0].tabs[1].nudge_notice, "")

	// policy_shadow_summary returns 3 and "would have caught 3 calls this week", and policy_list surfaces it!
	hits, sum := policy_shadow_summary("pol_rg_shadow", 7)
	testing.expect_value(t, hits, 3)
	testing.expect_value(t, sum, "would have caught 3 calls this week")

	ls := run_command(Policy_List{}, ui)
	testing.expectf(t, ls.ok && strings.contains(ls.data, `"shadow_active":true`) && strings.contains(ls.data, `"shadow_hits_7d":3`) && strings.contains(ls.data, `"would have caught 3 calls this week"`), "policy_list must surface shadow summary: %s", ls.data)

	// Verify shadow window expiry logic: now >= shadow_until_ts -> policy_is_in_shadow == false.
	now := time.time_to_unix(time.now())
	testing.expect(t, policy_is_in_shadow(Runtime_Policy{shadow_mode = true, shadow_until_ts = 0}, now), "shadow_until_ts==0 stays in shadow")
	testing.expect(t, policy_is_in_shadow(Runtime_Policy{shadow_mode = true, shadow_until_ts = now + 60}, now), "before deadline stays in shadow")
	testing.expect(t, !policy_is_in_shadow(Runtime_Policy{shadow_mode = true, shadow_until_ts = now - 1}, now), "past deadline exits shadow")
	testing.expect(t, !policy_is_in_shadow(Runtime_Policy{shadow_mode = false, shadow_until_ts = now + 60}, now), "shadow_mode=false is not in shadow")

	// Finding 3: Updating an existing shadow policy with shadow_mode=true & shadow_days=0 preserves shadow_until_ts!
	saved_orig, e_orig := policy_set_internal(
		id = "pol_keep_clock", kind = POLICY_KIND_COMMAND_GUARD, enabled = true,
		raw_threshold = 1, raw_max_triggers = 2, scope_projects = repo, scope_harnesses = "claude",
		scope_models = "", why = "clock test", who = "user", allocator = context.temp_allocator,
		rule = POLICY_RULE_PREFER_FD, shadow_mode = true, shadow_days = 7, now_unix = now - 3 * 86400,
	)
	testing.expectf(t, e_orig == "", "create clock policy failed: %s", e_orig)
	saved_tog, e_tog := policy_set_internal(
		id = "pol_keep_clock", kind = POLICY_KIND_COMMAND_GUARD, enabled = false,
		raw_threshold = 1, raw_max_triggers = 2, scope_projects = repo, scope_harnesses = "claude",
		scope_models = "", why = "clock test", who = "user", allocator = context.temp_allocator,
		rule = POLICY_RULE_PREFER_FD, shadow_mode = true, shadow_days = 0, now_unix = now,
	)
	testing.expectf(t, e_tog == "", "toggle clock policy failed: %s", e_tog)
	testing.expect_value(t, saved_tog.shadow_until_ts, saved_orig.shadow_until_ts)

	// Finding 4, 5 & 9: Enforced command_guard ignores caller's c.shadow=true, sets harness-aware Claude notice,
	// omits shadow_summary in policy_list, reports capped:true beyond cap, and clears notice on Claude turn start!
	r_en := run_command(Policy_Set{
		id                       = "pol_rg_enforced",
		kind                     = POLICY_KIND_COMMAND_GUARD,
		rule                     = POLICY_RULE_PREFER_RG,
		enabled                  = true,
		max_triggers_per_session = 1,
		scope_projects           = repo,
		scope_harnesses          = "claude",
		shadow_mode              = false,
		why                      = "enforced test",
	}, ui)
	testing.expectf(t, r_en.ok, "create enforced policy failed: %s", r_en.error)

	// Agent tries to forge shadow=true on an enforced policy -> core ignores c.shadow and treats as enforced!
	tr_en1 := run_command(Policy_Trigger_Record{policy_id = "pol_rg_enforced", shadow = true}, cl_caller)
	testing.expectf(t, tr_en1.ok && strings.contains(tr_en1.data, `"shadow":false`) && strings.contains(tr_en1.data, `"recorded":true`) && strings.contains(tr_en1.data, `"capped":false`), "enforced trigger must ignore c.shadow: %s", tr_en1.data)
	testing.expect_value(t, state.open_sessions[0].tabs[1].nudge_notice, "Deckhand nudged Claude (prefer rg over grep) · Why?")

	// 2nd trigger exceeds max_triggers_per_session=1 -> capped:true, recorded:false, notice cleared/not re-set!
	_ = tab_clear_nudge_notice(&state.open_sessions[0].tabs[1])
	tr_en2 := run_command(Policy_Trigger_Record{policy_id = "pol_rg_enforced"}, cl_caller)
	testing.expectf(t, tr_en2.ok && strings.contains(tr_en2.data, `"recorded":false`) && strings.contains(tr_en2.data, `"capped":true`) && strings.contains(tr_en2.data, `"auto_paused":true`), "2nd trigger must report capped:true: %s", tr_en2.data)
	testing.expect_value(t, state.open_sessions[0].tabs[1].nudge_notice, "")

	// Re-set notice and verify Claude_Turn_Report{state="submitted"} clears tab.nudge_notice!
	tab_set_nudge_notice(&state.open_sessions[0].tabs[1], "Deckhand nudged Claude (prefer rg over grep) · Why?")
	tr_sub := run_command(Claude_Turn_Report{tab_id = cl_tab_id, state = "submitted", title = "next turn"}, cl_caller)
	testing.expectf(t, tr_sub.ok, "Claude_Turn_Report submitted failed: %s", tr_sub.error)
	testing.expect_value(t, state.open_sessions[0].tabs[1].nudge_notice, "")

	// policy_list omits shadow_summary ("") for enforced policy pol_rg_enforced.
	ls_en := run_command(Policy_List{}, ui)
	testing.expectf(t, ls_en.ok && strings.contains(ls_en.data, `"id":"pol_rg_enforced"`) && strings.contains(ls_en.data, `"shadow_active":false,"shadow_hits_7d":0,"shadow_summary":""`), "enforced policy must have empty shadow_summary: %s", ls_en.data)
}

// The cases shared with the Claude hook's and pi's copies of the matcher.
NO_FOREGROUND_SLEEP_CASES :: #load("../../integrations/pi/test/fixtures/no-foreground-sleep.json", string)

@(test)
runtime_policies_no_foreground_sleep_matcher :: proc(t: ^testing.T) {
	v, err := json.parse_string(NO_FOREGROUND_SLEEP_CASES, allocator = context.temp_allocator)
	testing.expect(t, err == nil, "fixture parses")
	o := v.(json.Object)
	n := 0
	for want in ([]bool{true, false}) {
		for c in o[want ? "match" : "no_match"].(json.Array) {
			cmd := string(c.(json.String))
			testing.expectf(t, policy_match_command_guard(POLICY_RULE_NO_FOREGROUND_SLEEP, cmd) == want, "no_foreground_sleep on %q: want %v", cmd, want)
			n += 1
		}
	}
	testing.expect(t, n >= 40, "fixture has its cases")
	// The rule is vetted, with its fixed nudge; the other rules ignore sleep.
	testing.expect(t, policy_rule_valid(POLICY_RULE_NO_FOREGROUND_SLEEP))
	testing.expect(t, strings.contains(policy_vetted_nudge_text(POLICY_KIND_COMMAND_GUARD, POLICY_RULE_NO_FOREGROUND_SLEEP), "Long waits cost a model step per check."))
	testing.expect(t, !policy_match_command_guard(POLICY_RULE_PREFER_RG, "sleep 60"))
}

@(test)
runtime_policies_builtin_sleep_shadow_trial :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/pd-rtpol-sleep-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	data_d := fmt.tprintf("%s/data", root)
	repo := fmt.tprintf("%s/repo", root)
	os.make_directory_all(data_d)
	os.make_directory_all(repo)

	old_home := home_root
	old_open := state.open_sessions
	defer {
		home_root = old_home
		state.open_sessions = old_open
		policy_builtin_sleep_on = false
		policy_now_for_test = 0
		ledger_reset()
		runtime_policies_reset_tab_counts()
		_ = os.remove_all(root)
	}
	home_root = data_d
	ledger_reset(data_d)
	runtime_policies_reset_tab_counts()
	policy_builtin_sleep_on = true
	// During the trial (the clock while it runs, so the hit log's real timestamps fall in its 7 days).
	policy_now_for_test = min(time.time_to_unix(time.now()), NO_FOREGROUND_SLEEP_SHADOW_UNTIL - 3600)

	pi_tab_id: u64 = 9201
	cl_tab_id: u64 = 9202
	s := Open_Session{id = 8201, agent = .Pi, cwd = repo}
	s.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&s.tabs, Tab{id = pi_tab_id, kind = Pi_Tab{model = "m"}, title = "pi", status = .Running})
	append(&s.tabs, Tab{id = cl_tab_id, kind = Claude_Tab{harness = .Claude, session_id = "cl-sleep", model = "m"}, title = "Claude", status = .Running})
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	append(&state.open_sessions, s)
	ui := Caller{kind = .UI}
	pi_caller := Caller{kind = .Panel, tab_id = pi_tab_id}
	cl_caller := Caller{kind = .Panel, tab_id = cl_tab_id, claude = true}

	// No approval and no stored policy: both harnesses get the shadow-only entry with the vetted text.
	for r in ([]Result{run_command(Policy_Active{}, pi_caller), run_command(Policy_Active{harness = "claude"}, cl_caller)}) {
		testing.expectf(t, r.ok && strings.contains(r.data, `"id":"builtin-no-foreground-sleep"`) && strings.contains(r.data, `"rule":"no_foreground_sleep"`) && strings.contains(r.data, `"shadow_mode":true`) && strings.contains(r.data, POLICY_NUDGE_NO_FOREGROUND_SLEEP), "builtin in policy_active: %s", r.data)
	}
	ls0, _ := os.read_entire_file(fmt.tprintf("%s/runtime-policies.json", data_d), context.temp_allocator)
	testing.expect(t, !strings.contains(string(ls0), "builtin"), "the builtin is never stored")

	// A hit is recorded as shadow, and nothing is shown or sent to the agent.
	for c in ([]Caller{pi_caller, cl_caller}) {
		tr := run_command(Policy_Trigger_Record{policy_id = POLICY_BUILTIN_SLEEP_ID, triggers_in_session = 1, shadow = false}, c)
		testing.expectf(t, tr.ok && strings.contains(tr.data, `"recorded":true`) && strings.contains(tr.data, `"shadow":true`) && strings.contains(tr.data, `"notice":""`), "shadow hit: %s %s", tr.error, tr.data)
	}
	testing.expect_value(t, state.open_sessions[0].tabs[0].nudge_notice, "")
	testing.expect_value(t, state.open_sessions[0].tabs[1].nudge_notice, "")

	// Settings → Policies shows it with its 7-day count.
	ls := run_command(Policy_List{}, ui)
	testing.expectf(t, ls.ok && strings.contains(ls.data, `"count":1`) && strings.contains(ls.data, `"id":"builtin-no-foreground-sleep"`) && strings.contains(ls.data, `"shadow_active":true`) && strings.contains(ls.data, `"shadow_hits_7d":2`) && strings.contains(ls.data, "would have caught 2 calls this week"), "builtin in policy_list: %s", ls.data)

	// After the trial: silent (not active, hits refused), listed for 7 more days, then gone.
	policy_now_for_test = NO_FOREGROUND_SLEEP_SHADOW_UNTIL
	after := run_command(Policy_Active{}, pi_caller)
	testing.expectf(t, after.ok && after.data == `{"policies":[]}`, "no builtin after the trial: %s", after.data)
	testing.expect(t, !run_command(Policy_Trigger_Record{policy_id = POLICY_BUILTIN_SLEEP_ID}, pi_caller).ok, "no hits after the trial")
	_, listed := policy_builtin_sleep(nil, NO_FOREGROUND_SLEEP_SHADOW_UNTIL, listed = true)
	testing.expect(t, listed, "listed for the 7 days after the trial")
	_, listed = policy_builtin_sleep(nil, NO_FOREGROUND_SLEEP_SHADOW_UNTIL + 7 * 86400, listed = true)
	testing.expect(t, !listed, "then gone")
	policy_now_for_test = NO_FOREGROUND_SLEEP_SHADOW_UNTIL + 7 * 86400
	gone := run_command(Policy_List{}, ui)
	testing.expectf(t, gone.ok && !strings.contains(gone.data, "builtin"), "not listed 7 days after: %s", gone.data)

	// Enforcement only from an approved policy for the rule, with the usual nudge; it replaces the builtin.
	policy_now_for_test = min(time.time_to_unix(time.now()), NO_FOREGROUND_SLEEP_SHADOW_UNTIL - 3600)
	r_en := run_command(Policy_Set{id = "pol-sleep", kind = POLICY_KIND_COMMAND_GUARD, rule = POLICY_RULE_NO_FOREGROUND_SLEEP, enabled = true, why = "owner approved"}, ui)
	testing.expectf(t, r_en.ok, "approve no_foreground_sleep: %s", r_en.error)
	act := run_command(Policy_Active{}, pi_caller)
	testing.expectf(t, act.ok && strings.contains(act.data, `"id":"pol-sleep"`) && !strings.contains(act.data, "builtin") && strings.contains(act.data, `"shadow_mode":false`), "approved policy replaces builtin: %s", act.data)
	tr := run_command(Policy_Trigger_Record{policy_id = "pol-sleep", triggers_in_session = 1}, pi_caller)
	testing.expectf(t, tr.ok && strings.contains(tr.data, `"shadow":false`), "enforced hit: %s", tr.data)
	testing.expect_value(t, state.open_sessions[0].tabs[0].nudge_notice, "Deckhand nudged pi (long foreground sleep) · Why?")
	testing.expect(t, !run_command(Policy_Trigger_Record{policy_id = POLICY_BUILTIN_SLEEP_ID}, pi_caller).ok, "builtin gone once a policy has its rule")
	_ = tab_clear_nudge_notice(&state.open_sessions[0].tabs[0])
}
