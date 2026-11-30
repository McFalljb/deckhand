package core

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

	// Reject claude / codex harnesses with exact pi-only error.
	r_claude := run_command(Policy_Set{id = "p1", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 3, scope_harnesses = "claude"}, ui)
	testing.expect(t, !r_claude.ok && strings.contains(r_claude.error, POLICY_PI_ONLY_ERR), "claude harness must be rejected with pi-only error")
	r_codex := run_command(Policy_Set{id = "p1", kind = POLICY_KIND_EXACT_RETRY, enabled = true, threshold = 3, scope_harnesses = "codex"}, ui)
	testing.expect(t, !r_codex.ok && strings.contains(r_codex.error, POLICY_PI_ONLY_ERR), "codex harness must be rejected with pi-only error")

	// Threshold bounds validation: error_streak_redirect (2..10), exact_retry_blocker (2..5).
	testing.expect(t, !run_command(Policy_Set{id = "p1", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 1}, ui).ok, "error_streak threshold 1 rejected")
	testing.expect(t, !run_command(Policy_Set{id = "p1", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 11}, ui).ok, "error_streak threshold 11 rejected")
	testing.expect(t, !run_command(Policy_Set{id = "p1", kind = POLICY_KIND_EXACT_RETRY, enabled = true, threshold = 1}, ui).ok, "exact_retry threshold 1 rejected")
	testing.expect(t, !run_command(Policy_Set{id = "p1", kind = POLICY_KIND_EXACT_RETRY, enabled = true, threshold = 6}, ui).ok, "exact_retry threshold 6 rejected")
	testing.expect(t, !run_command(Policy_Set{id = "p1", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 3, max_triggers_per_session = 11}, ui).ok, "max_triggers 11 rejected")

	// Fail closed on invalid scope syntax.
	testing.expect(t, !run_command(Policy_Set{id = "p1", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 3, scope_models = "[qwen]"}, ui).ok, "invalid bracket scope rejected")

	// Valid creation succeeds with fixed vetted nudge_text and scope_harnesses == "pi".
	r_ok := run_command(Policy_Set{id = "p1", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 4, max_triggers_per_session = 2, scope_models = "qwen", why = "stop error loops"}, ui)
	if testing.expectf(t, r_ok.ok, "valid policy_set failed: %s", r_ok.error) {
		testing.expect(t, strings.contains(r_ok.data, POLICY_NUDGE_ERROR_STREAK), "must return fixed vetted nudge_text")
		testing.expect(t, strings.contains(r_ok.data, `"scope_harnesses":"pi"`), "must force pi harness")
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
	// Policy scoped to main_repo + haiku (must match worktree pi tab!).
	r1 := run_command(Policy_Set{id = "pol_match", kind = POLICY_KIND_ERROR_STREAK, enabled = true, threshold = 3, max_triggers_per_session = 2, scope_projects = main_repo, scope_models = "haiku"}, ui)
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
