package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

@(private = "file")
Atlas_Metrics_Test_Env :: struct {
	root:         string,
	notes_dir:    string,
	data_dir:     string,
	claude_dir:   string,
	old_home:     string,
	old_state:    State,
	old_claude:   string,
	had_claude:   bool,
	old_data_dir: string,
	had_data_dir: bool,
}

@(private = "file")
atlas_metrics_test_setup :: proc() -> Atlas_Metrics_Test_Env {
	context.allocator = runtime.heap_allocator()
	root := fmt.aprintf("/tmp/deckhand-atlas-metrics-test-%d", time.now()._nsec, allocator = context.temp_allocator)
	notes_dir := fmt.aprintf("%s/notes", root, allocator = context.temp_allocator)
	data_dir := fmt.aprintf("%s/data", root, allocator = context.temp_allocator)
	claude_dir := fmt.aprintf("%s/claude", root, allocator = context.temp_allocator)
	_ = os.make_directory_all(notes_dir)
	_ = os.make_directory_all(data_dir)
	_ = os.make_directory_all(claude_dir)

	old_claude, had_claude := os.lookup_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_data_dir, had_data_dir := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	os.set_env("CLAUDE_CONFIG_DIR", claude_dir)
	os.set_env("DECKHAND_DATA_DIR", data_dir)

	env := Atlas_Metrics_Test_Env{
		root         = root,
		notes_dir    = notes_dir,
		data_dir     = data_dir,
		claude_dir   = claude_dir,
		old_home     = home_root,
		old_state    = state,
		old_claude   = old_claude,
		had_claude   = had_claude,
		old_data_dir = old_data_dir,
		had_data_dir = had_data_dir,
	}

	home_root = data_dir
	state = {}
	state.settings.home_dir = notes_dir
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.settings.learning_resumed_ts = 0
	state.settings.review_disabled = false
	state.settings.review_model = "test/review-model"
	state.settings.dial_atlas_memory = .Balanced
	state.settings.dial_atlas_skills = .Balanced

	memory_sync_reset()
	ledger_reset(data_dir)
	review_loop_reset(data_dir)
	_ = pending_proposals_refresh()
	return env
}

@(private = "file")
atlas_metrics_test_teardown :: proc(env: Atlas_Metrics_Test_Env) {
	review_loop_reset("")
	ledger_reset("")
	memory_sync_reset()
	for &n in state.notices.items do notice_free(&n)
	clear(&state.notices.items)
	delete(state.notices.items)
	state = env.old_state
	home_root = env.old_home
	_ = pending_proposals_refresh()
	if env.had_claude do os.set_env("CLAUDE_CONFIG_DIR", env.old_claude)
	else do os.unset_env("CLAUDE_CONFIG_DIR")
	if env.had_data_dir do os.set_env("DECKHAND_DATA_DIR", env.old_data_dir)
	else do os.unset_env("DECKHAND_DATA_DIR")
	_ = os.remove_all(env.root)
}

@(test)
atlas_metrics_review_quality_persistence_security_and_caps :: proc(t: ^testing.T) {
	env := atlas_metrics_test_setup()
	defer atlas_metrics_test_teardown(env)

	now := time.now()._nsec / 1_000_000_000
	qpath := review_quality_path(context.temp_allocator)
	testing.expect(t, strings.has_suffix(qpath, "/metrics/review-quality.json"), qpath)

	// 1. Atomic write with 0600 permissions + 90-day retention pruning.
	old_ts := now - REVIEW_QUALITY_RETENTION_SECS - 3600
	ok1, err1 := review_quality_record_decision(false, "memory", now_override = old_ts)
	testing.expectf(t, ok1 && err1 == "", "record old failed: %s", err1)
	ok2, err2 := review_quality_record_decision(false, "skill", now_override = now - 60)
	testing.expectf(t, ok2 && err2 == "", "record recent failed: %s", err2)

	cpath := strings.clone_to_cstring(qpath, context.temp_allocator)
	st: posix.stat_t
	testing.expect(t, posix.lstat(cpath, &st) == .OK, "review-quality.json must exist")
	perms := st.st_mode & {.IRUSR, .IWUSR, .IXUSR, .IRGRP, .IWGRP, .IXGRP, .IROTH, .IWOTH, .IXOTH}
	testing.expect_value(t, perms, posix.mode_t{.IRUSR, .IWUSR})

	dec, app, dis, rate := review_quality_stats(0, now_override = now)
	testing.expect_value(t, dec, 1)
	testing.expect_value(t, app, 0)
	testing.expect_value(t, dis, 1)
	testing.expect(t, rate > 0.99, "only recent in-window decision counts")

	// 2. Oversized file (> REVIEW_QUALITY_FILE_MAX) fails closed on read.
	big_path := fmt.tprintf("%s/metrics/review-quality-big.json", env.data_dir)
	big_buf := make([]u8, REVIEW_QUALITY_FILE_MAX + 32, context.temp_allocator)
	for i in 0 ..< len(big_buf) do big_buf[i] = ' '
	_ = os.write_entire_file(big_path, big_buf)
	review_quality_set_path_override(big_path)
	dec_big, _, _, _ := review_quality_stats(0, now_override = now)
	testing.expect_value(t, dec_big, 0)
	testing.expect(t, !review_quality_is_paused(now_override = now), "oversized file must not panic or trip")

	// 3. Corrupt JSON fails closed on read and recovers cleanly on next write.
	corrupt_path := fmt.tprintf("%s/metrics/review-quality-corrupt.json", env.data_dir)
	_ = os.write_entire_file(corrupt_path, transmute([]u8)string("{not valid json"))
	review_quality_set_path_override(corrupt_path)
	dec_c, _, _, _ := review_quality_stats(0, now_override = now)
	testing.expect_value(t, dec_c, 0)
	ok_rec, err_rec := review_quality_record_decision(true, "memory", now_override = now)
	testing.expectf(t, ok_rec && err_rec == "", "corrupt file should recover on write: %s", err_rec)
	dec_r, app_r, _, _ := review_quality_stats(0, now_override = now)
	testing.expect_value(t, dec_r, 1)
	testing.expect_value(t, app_r, 1)

	// 4. Symlink target is refused (O_NOFOLLOW).
	target := fmt.tprintf("%s/real-target.json", env.root)
	_ = os.write_entire_file(target, transmute([]u8)string(`{"version":1,"outcomes":[]}`))
	sym := fmt.tprintf("%s/metrics/review-quality-sym.json", env.data_dir)
	_ = posix.symlink(strings.clone_to_cstring(target, context.temp_allocator), strings.clone_to_cstring(sym, context.temp_allocator))
	review_quality_set_path_override(sym)
	ok_sym, err_sym := review_quality_record_decision(false, "memory", now_override = now)
	testing.expect(t, !ok_sym && err_sym != "", "symlink review-quality.json must be refused")
}

@(test)
atlas_metrics_dismissal_breaker_threshold_policy_exclusion_and_resets :: proc(t: ^testing.T) {
	env := atlas_metrics_test_setup()
	defer atlas_metrics_test_teardown(env)

	now := time.now()._nsec / 1_000_000_000

	// 1. Model-free "policy" loop-breakers are strictly excluded (even 10 dismissals).
	for i in 0 ..< 10 {
		ok, err := review_quality_record_decision(false, "policy", now_override = now - i64(100 - i))
		testing.expectf(t, ok && err == "", "policy record should succeed as no-op: %s", err)
	}
	dec_p, _, dis_p, _ := review_quality_stats(0, now_override = now)
	testing.expect_value(t, dec_p, 0)
	testing.expect_value(t, dis_p, 0)
	testing.expect(t, !review_quality_is_paused(now_override = now), "policy dismissals must never trip breaker")

	// 2. Below minimum window (< 8 decisions): 7 decisions (5 dismissed, 2 approved) does NOT trip.
	for i in 0 ..< 5 {
		_, _ = review_quality_record_decision(false, "memory", now_override = now - 50 + i64(i))
	}
	for i in 0 ..< 2 {
		_, _ = review_quality_record_decision(true, "skill", now_override = now - 40 + i64(i))
	}
	testing.expect(t, !review_quality_is_paused(now_override = now), "7 decisions (< 8) must not pause")

	// 3. 5/8 = 62.5% (< 75%) -> NOT paused.
	_, _ = review_quality_record_decision(true, "memory", now_override = now - 30)
	dec58, app58, dis58, _ := review_quality_stats(0, now_override = now)
	testing.expect_value(t, dec58, 8)
	testing.expect_value(t, app58, 3)
	testing.expect_value(t, dis58, 5)
	testing.expect(t, !review_quality_is_paused(now_override = now), "5/8 (62.5%) must not pause")

	// Reset cleanly via review_reset_breaker to test exact 6/8 (75.0%) boundary.
	rok, rerr := review_reset_breaker(now_override = now - 20)
	testing.expectf(t, rok && rerr == "", "review_reset_breaker failed: %s", rerr)
	testing.expect(t, !review_quality_is_paused(now_override = now), "reset breaker must clear stats")

	// 4. Exact boundary: 6/8 dismissed = 75.0% -> PAUSED!
	for i in 0 ..< 6 {
		_, _ = review_quality_record_decision(false, i % 2 == 0 ? "memory" : "skill", now_override = now - 15 + i64(i))
	}
	for i in 0 ..< 2 {
		_, _ = review_quality_record_decision(true, "memory", now_override = now - 8 + i64(i))
	}
	dec68, _, dis68, rate68 := review_quality_stats(state.settings.learning_resumed_ts, now_override = now)
	testing.expect_value(t, dec68, 8)
	testing.expect_value(t, dis68, 6)
	testing.expect(t, rate68 >= 0.749 && rate68 <= 0.751, "6/8 should be 0.75")
	testing.expect(t, review_quality_is_paused(now_override = now), "6/8 (75%) must pause review runs")

	// 5. User approval while tripped resets the dismissal breaker cleanly (even from 8/10!).
	_, _ = review_quality_record_decision(false, "skill", now_override = now - 4)
	_, _ = review_quality_record_decision(false, "memory", now_override = now - 3)
	testing.expect(t, review_quality_is_paused(now_override = now), "8/10 (80%) must still be paused")
	_, _ = review_quality_record_decision(true, "memory", now_override = now - 1)
	testing.expect(t, !review_quality_is_paused(now_override = now), "user approval while tripped must reset dismissal breaker")
	dec_after, app_after, dis_after, _ := review_quality_stats(state.settings.learning_resumed_ts, now_override = now)
	testing.expect_value(t, dec_after, 1)
	testing.expect_value(t, app_after, 1)
	testing.expect_value(t, dis_after, 0)

	// 6. Manual user pause (set_learning_paused(true)) is NEVER overridden by an approval.
	res_mp, _ := apply_set_learning_paused(Set_Learning_Paused{paused = true}, Caller{kind = .UI})
	testing.expect(t, res_mp.ok && state.settings.learning_paused, "manual pause must set learning_paused")
	for i in 0 ..< 8 {
		_, _ = review_quality_record_decision(false, "memory", now_override = now + i64(i))
	}
	_, _ = review_quality_record_decision(true, "memory", now_override = now + 20)
	testing.expect(t, state.settings.learning_paused, "approval must NOT override a manual user pause")
	testing.expect(t, !review_quality_is_paused(now_override = now + 21), "dismissal window itself still resets")
}

@(test)
atlas_metrics_pending_proposals_and_review_run_breaker_e2e :: proc(t: ^testing.T) {
	env := atlas_metrics_test_setup()
	defer atlas_metrics_test_teardown(env)

	ui := Caller{kind = .UI}
	tr_path := fmt.tprintf("%s/e2e-breaker.jsonl", env.claude_dir)
	_ = os.write_entire_file(tr_path, transmute([]u8)string(
		`{"type":"user","cwd":"/work/app","message":{"role":"user","content":"Always run ./build.sh test before committing changes"}}` + "\n",
	))

	// 1. Stage & dismiss 8 "policy" proposals -> MUST NOT count or trip breaker.
	pol_batch := make([dynamic]Pending_Proposal, 0, 8, context.temp_allocator)
	for i in 0 ..< 8 {
		append(&pol_batch, Pending_Proposal{
			kind             = "policy",
			signature        = fmt.tprintf("pol-sig-%d", i),
			scope_key        = "global",
			summary          = fmt.tprintf("Policy loop breaker %d", i),
			policy_kind      = "error_streak_redirect",
			policy_threshold = 4 + i,
		})
	}
	pol_res, perr := pending_proposals_stage_batch(pol_batch[:], context.temp_allocator)
	testing.expectf(t, perr == "" && len(pol_res) == 8, "stage policy batch failed: %s", perr)
	for pr in pol_res {
		dr, _ := proposal_dismiss_apply(Proposal_Dismiss{id = pr.id, remember = true}, ui)
		testing.expectf(t, dr.ok, "dismiss policy failed: %s", dr.error)
	}
	dec0, _, dis0, _ := review_quality_stats(0)
	testing.expect_value(t, dec0, 0)
	testing.expect_value(t, dis0, 0)
	testing.expect(t, !review_quality_is_paused(), "policy dismissals must never trip breaker")

	// 2. Stage 2 "memory" proposals and dismiss with remember=false ("Not now") -> MUST NOT count.
	notnow_batch := []Pending_Proposal{
		{
			kind       = "memory",
			signature  = "notnow-1",
			scope_key  = "global",
			summary    = "Prefer explicit UTC timestamps in metrics",
			mem_text   = "Prefer explicit UTC timestamps in metrics logs",
			mem_kind   = "lesson",
			mem_target = "recall",
		},
		{
			kind       = "memory",
			signature  = "notnow-2",
			scope_key  = "global",
			summary    = "Use Homebrew python3 for tomllib scenes",
			mem_text   = "Use Homebrew python3 when running tomllib scenes",
			mem_kind   = "lesson",
			mem_target = "recall",
		},
	}
	nn_res, nn_err := pending_proposals_stage_batch(notnow_batch, context.temp_allocator)
	testing.expectf(t, nn_err == "" && len(nn_res) == 2, "stage not-now batch failed: %s", nn_err)
	for pr in nn_res {
		dr, _ := proposal_dismiss_apply(Proposal_Dismiss{id = pr.id, remember = false}, ui)
		testing.expectf(t, dr.ok, "not-now dismiss failed: %s", dr.error)
	}
	dec_nn, _, _, _ := review_quality_stats(0)
	testing.expect_value(t, dec_nn, 0)

	// 3. Stage 9 distinct memory/skill proposals: approve 2, dismiss 6 (remember=true) -> 6/8 = 75% -> PAUSED!
	//    Keep the 9th staged to test approval-driven reset afterwards.
	mem_texts := [?]string{
		"Use SQLite WAL mode for concurrent index readers",
		"Prefer ripgrep over GNU grep when scanning monorepos",
		"Keep Odin temp allocator usage bounded inside tight loops",
		"Verify symlink refusal with O_NOFOLLOW on metrics files",
		"Isolate every git feature branch inside a sibling worktree",
	}
	ms_batch := make([dynamic]Pending_Proposal, 0, 9, context.temp_allocator)
	mi := 0
	for i in 0 ..< 9 {
		if i % 2 == 0 {
			txt := mem_texts[mi]
			mi += 1
			append(&ms_batch, Pending_Proposal{
				kind       = "memory",
				signature  = fmt.tprintf("mem-sig-%d", i),
				scope_key  = "global",
				summary    = txt,
				mem_text   = txt,
				mem_kind   = "lesson",
				mem_target = "recall",
			})
		} else {
			append(&ms_batch, Pending_Proposal{
				kind              = "skill",
				signature         = fmt.tprintf("sk-sig-%d", i),
				scope_key         = "global",
				summary           = fmt.tprintf("Skill workflow %d", i),
				skill_name        = fmt.tprintf("breaker-skill-%d", i),
				skill_description = fmt.tprintf("Breaker test skill %d", i),
				skill_body        = "1. Run `./scripts/check-core-boundary.sh` and verify exit 0.\n2. Run `./build.sh test` and confirm all unit tests pass.\n\n## Error Recovery\n- Fix any failing unit test before retrying.",
			})
		}
	}
	ms_res, ms_err := pending_proposals_stage_batch(ms_batch[:], context.temp_allocator)
	testing.expectf(t, ms_err == "" && len(ms_res) == 9, "stage memory/skill batch failed: %s", ms_err)

	// Approve 2 (index 0 memory, index 1 skill).
	for i in 0 ..< 2 {
		ar, _ := proposal_approve_apply(Proposal_Approve{id = ms_res[i].id}, ui)
		testing.expectf(t, ar.ok, "approve %d failed: %s", i, ar.error)
	}
	// Dismiss 6 (indices 2..7) with remember=true.
	for i in 2 ..< 8 {
		dr, _ := proposal_dismiss_apply(Proposal_Dismiss{id = ms_res[i].id, remember = true}, ui)
		testing.expectf(t, dr.ok, "dismiss %d failed: %s", i, dr.error)
	}

	testing.expect(t, review_quality_is_paused(), "6/8 memory+skill dismissals must pause review runs")

	// 4. review_run_apply refuses and auto-pauses learning with clear reason + warning notice.
	rr, _ := review_run_apply(Review_Run{session_id = "s-brk-1", harness = "claude", transcript_path = tr_path, dry_run = true}, ui)
	testing.expect(t, !rr.ok, "review_run must be refused when dismissal breaker trips")
	testing.expect(t, strings.contains(rr.error, REVIEW_CIRCUIT_BREAKER_DISMISS_REASON), rr.error)
	testing.expect(t, state.settings.learning_paused, "dismissal breaker must auto-pause learning")
	testing.expect(t, len(state.notices.items) > 0, "dismissal breaker must emit an Atlas warning notice")

	// 5. Approving the 9th staged proposal resets the dismissal breaker AND clears the auto-pause!
	ar_reset, _ := proposal_approve_apply(Proposal_Approve{id = ms_res[8].id}, ui)
	testing.expectf(t, ar_reset.ok, "approval after breaker trip failed: %s", ar_reset.error)
	testing.expect(t, !review_quality_is_paused(), "approval must reset dismissal breaker")
	testing.expect(t, !state.settings.learning_paused, "approval must clear dismissal-breaker auto-pause")

	rr_ok, _ := review_run_apply(Review_Run{session_id = "s-brk-2", harness = "claude", transcript_path = tr_path, dry_run = true}, ui)
	testing.expectf(t, rr_ok.ok, "review_run should succeed after approval reset: %s", rr_ok.error)

	// 6. Re-trip breaker and verify toggling learning back on via set_learning_paused(false) also resets cleanly.
	now := time.now()._nsec / 1_000_000_000
	for i in 0 ..< 8 {
		_, _ = review_quality_record_decision(false, "memory", now_override = now + i64(i))
	}
	rr_trip2, _ := review_run_apply(Review_Run{session_id = "s-brk-3", harness = "claude", transcript_path = tr_path, dry_run = true}, ui)
	testing.expect(t, !rr_trip2.ok && state.settings.learning_paused, "second trip must pause learning")

	res_unpause, changed := apply_set_learning_paused(Set_Learning_Paused{paused = false}, ui)
	testing.expectf(t, res_unpause.ok && changed, "set_learning_paused(false) failed: %s", res_unpause.error)
	testing.expect(t, !review_quality_is_paused(), "toggling learning back on must reset dismissal breaker")
	rr_after, _ := review_run_apply(Review_Run{session_id = "s-brk-4", harness = "claude", transcript_path = tr_path, dry_run = true}, ui)
	testing.expectf(t, rr_after.ok, "review_run should succeed after set_learning_paused(false): %s", rr_after.error)
}

@(test)
atlas_metrics_approval_after_window_decay_clears_auto_pause :: proc(t: ^testing.T) {
	env := atlas_metrics_test_setup()
	defer atlas_metrics_test_teardown(env)

	now := time.now()._nsec / 1_000_000_000

	// 1. Record 6 dismissals + 2 approvals at current time -> trip breaker via review_check_circuit_breaker
	//    so state.settings.learning_paused == true and store.auto_paused == true.
	for i in 0 ..< 6 {
		_, _ = review_quality_record_decision(false, "memory", now_override = now - 60 + i64(i))
	}
	for i in 0 ..< 2 {
		_, _ = review_quality_record_decision(true, "skill", now_override = now - 30 + i64(i))
	}
	st := review_check_circuit_breaker(apply_pause = true)
	testing.expect(t, st.tripped && st.dismiss_tripped, "6/8 dismissals must trip breaker")
	testing.expect(t, state.settings.learning_paused, "breaker must auto-pause learning")

	// 2. Simulate >90 days passing so old dismissals age out of the retention window (decided == 0 < 8).
	future := now + REVIEW_QUALITY_RETENTION_SECS + 3600
	dec_fut, _, _, _ := review_quality_stats(state.settings.learning_resumed_ts, now_override = future)
	testing.expect_value(t, dec_fut, 0)
	testing.expect(t, !review_quality_is_paused(now_override = future), "expired retention window is no longer >=8")
	testing.expect(t, state.settings.learning_paused, "learning is still paused from earlier auto-pause")

	// 3. Approving a proposal after retention decay MUST still clear store.auto_paused and unpause learning!
	ok, err := review_quality_record_decision(true, "memory", now_override = future)
	testing.expectf(t, ok && err == "", "approval after decay failed: %s", err)
	testing.expect(t, !state.settings.learning_paused, "approval after retention decay must clear auto_paused and unpause learning")
}

@(test)
atlas_metrics_sliding_count_window_low_volume_and_v3_kinds :: proc(t: ^testing.T) {
	env := atlas_metrics_test_setup()
	defer atlas_metrics_test_teardown(env)

	now := time.now()._nsec / 1_000_000_000

	// 1. Low-volume Inbox: 6 dismissals + 2 approvals spread across 22 days (>14d, well past old 7d window)
	//    MUST still trip the sliding-8 dismissal circuit breaker!
	v3_kinds := [8]string{
		"skill_patch",
		"rule_proposal",
		"triggered_lesson",
		"hygiene_cleanup",
		"agents_md_promo",
		"fix_brief",
		"memory",
		"skill",
	}
	for i in 0 ..< 6 {
		ts := now - i64(22 - i * 3) * 86400
		ok, err := review_quality_record_decision(false, v3_kinds[i], now_override = ts)
		testing.expectf(t, ok && err == "", "record v3 dismiss %d failed: %s", i, err)
	}
	for i in 6 ..< 8 {
		ts := now - i64(4 - (i - 6)) * 86400
		ok, err := review_quality_record_decision(true, v3_kinds[i], now_override = ts)
		testing.expectf(t, ok && err == "", "record v3 approve %d failed: %s", i, err)
	}
	// Policy dismissals are still strictly excluded even mixed in.
	for i in 0 ..< 4 {
		_, _ = review_quality_record_decision(false, "policy", now_override = now - 10 + i64(i))
	}

	dec, app, dis, rate := review_quality_stats(state.settings.learning_resumed_ts, now_override = now)
	testing.expect_value(t, dec, 8)
	testing.expect_value(t, app, 2)
	testing.expect_value(t, dis, 6)
	testing.expect(t, rate >= 0.749 && rate <= 0.751, "expected 75% dismissal rate over >14d low-volume window")
	testing.expect(t, review_quality_is_paused(now_override = now), "6/8 dismissals across >14d must trip sliding-8 breaker")

	st := review_check_circuit_breaker(apply_pause = true)
	testing.expect(t, st.tripped && st.dismiss_tripped, "review_check_circuit_breaker must trip on >14d low-volume 6/8 dismissals")
	testing.expect(t, state.settings.learning_paused, "learning must auto-pause")

	// 2. Reset cleanly via review_reset_breaker -> clears breaker and unpauses learning.
	rok, rerr := review_reset_breaker(now_override = now)
	testing.expectf(t, rok && rerr == "", "review_reset_breaker failed: %s", rerr)
	testing.expect(t, !state.settings.learning_paused, "review_reset_breaker must unpause learning")
	testing.expect(t, !review_quality_is_paused(now_override = now + 1), "reset must clear sliding-8 window")

	// 3. Sliding-8 sensitivity after good history: 10 approvals followed by 6 dismissals (16 total decisions)
	//    -> last 8 decisions are 2 approvals + 6 dismissals (6/8 = 75%) -> MUST trip!
	base_ts := max(now + 10, state.settings.learning_resumed_ts + 10)
	for i in 0 ..< 10 {
		ok, err := review_quality_record_decision(true, "skill_patch", now_override = base_ts + i64(i))
		testing.expectf(t, ok && err == "", "approve %d failed: %s", i, err)
	}
	testing.expect(t, !review_quality_is_paused(now_override = base_ts + 15), "10 approvals must not trip")
	for i in 0 ..< 5 {
		ok, err := review_quality_record_decision(false, "fix_brief", now_override = base_ts + 20 + i64(i))
		testing.expectf(t, ok && err == "", "dismiss %d failed: %s", i, err)
	}
	testing.expect(t, !review_quality_is_paused(now_override = base_ts + 26), "last 8 has 5/8 dismissed (62.5%), must not trip yet")
	ok6, err6 := review_quality_record_decision(false, "rule_proposal", now_override = base_ts + 30)
	testing.expectf(t, ok6 && err6 == "", "6th dismiss failed: %s", err6)
	dec_s, app_s, dis_s, _ := review_quality_stats(state.settings.learning_resumed_ts, now_override = base_ts + 31)
	testing.expect_value(t, dec_s, 8)
	testing.expect_value(t, app_s, 2)
	testing.expect_value(t, dis_s, 6)
	testing.expect(t, review_quality_is_paused(now_override = base_ts + 31), "10 approvals then 6 dismissals -> last 8 is 6/8 (75%) -> must trip")

	// 4. Approving while tripped resets the sliding window cleanly.
	ok_app, err_app := review_quality_record_decision(true, "triggered_lesson", now_override = base_ts + 40)
	testing.expectf(t, ok_app && err_app == "", "recovery approval failed: %s", err_app)
	testing.expect(t, !review_quality_is_paused(now_override = base_ts + 41), "approval while tripped must clear sliding-8 breaker")
}

@(test)
atlas_metrics_weekly_learned_persistence_caps_security_and_undo_removal :: proc(t: ^testing.T) {
	env := atlas_metrics_test_setup()
	defer atlas_metrics_test_teardown(env)

	now := time.now()._nsec / 1_000_000_000
	wpath := weekly_learned_path(context.temp_allocator)
	testing.expect(t, strings.has_suffix(wpath, "/metrics/weekly-learned.json"), wpath)

	// 1. Persists with 0600 perms, prunes >7d entries, redacts secrets.
	old_ts := now - WEEKLY_LEARNED_WINDOW_SECS - 3600
	ok0, err0 := weekly_learned_record(Weekly_Learned_Entry{
		id = "mem_old11111", text = "Expired entry", why = "old", kind = "lesson", project = "deckhand", ts = old_ts, change_id = 10,
	}, now_override = old_ts)
	testing.expectf(t, ok0 && err0 == "", "record old failed: %s", err0)

	ok1, err1 := weekly_learned_record(Weekly_Learned_Entry{
		id = "mem_rec11111", text = "Always run ./build.sh test with token sk-ant-api03-secret1234567890abcdef", why = "user typed", kind = "lesson", project = "deckhand", ts = now - 60, change_id = 41,
	}, now_override = now)
	testing.expectf(t, ok1 && err1 == "", "record recent 1 failed: %s", err1)
	ok2, err2 := weekly_learned_record(Weekly_Learned_Entry{
		id = "mem_rec22222", text = "Prefer rg over grep in deckhand", why = "user correction", kind = "fact", project = "deckhand", ts = now - 30, change_id = 42,
	}, now_override = now)
	testing.expectf(t, ok2 && err2 == "", "record recent 2 failed: %s", err2)

	cpath := strings.clone_to_cstring(wpath, context.temp_allocator)
	st: posix.stat_t
	testing.expect(t, posix.lstat(cpath, &st) == .OK, "weekly-learned.json must exist")
	perms := st.st_mode & {.IRUSR, .IWUSR, .IXUSR, .IRGRP, .IWGRP, .IXGRP, .IROTH, .IWOTH, .IXOTH}
	testing.expect_value(t, perms, posix.mode_t{.IRUSR, .IWUSR})

	items, lerr := weekly_learned_list(context.temp_allocator, now_override = now)
	testing.expect_value(t, lerr, "")
	testing.expect_value(t, len(items), 2)
	if len(items) == 2 {
		testing.expect_value(t, items[0].id, "mem_rec11111")
		testing.expect(t, !strings.contains(items[0].text, "sk-ant-api03-secret"), "secrets must be redacted in weekly-learned.json")
		testing.expect_value(t, items[1].change_id, u64(42))
	}

	// 2. Removing by change_id AND by mem_id (with or without '^' prefix) deletes matching entries cleanly.
	weekly_learned_remove_change_id(41, now_override = now)
	items2, lerr2 := weekly_learned_list(context.temp_allocator, now_override = now)
	testing.expect_value(t, lerr2, "")
	testing.expect_value(t, len(items2), 1)
	if len(items2) == 1 {
		testing.expect_value(t, items2[0].id, "mem_rec22222")
		testing.expect_value(t, items2[0].change_id, u64(42))
	}

	weekly_learned_remove_mem_id("^mem_rec22222", now_override = now)
	items2b, lerr2b := weekly_learned_list(context.temp_allocator, now_override = now)
	testing.expect_value(t, lerr2b, "")
	testing.expect_value(t, len(items2b), 0)

	// 3. Bounded cap (WEEKLY_LEARNED_MAX_ENTRIES = 64) keeps newest entries.
	for i in 0 ..< WEEKLY_LEARNED_MAX_ENTRIES + 10 {
		_, _ = weekly_learned_record(Weekly_Learned_Entry{
			id = fmt.tprintf("mem_cap%05d", i),
			text = fmt.tprintf("Lesson number %d", i),
			kind = "lesson",
			project = "deckhand",
			ts = now + i64(i),
			change_id = u64(100 + i),
		}, now_override = now + i64(i))
	}
	capped, cerr := weekly_learned_list(context.temp_allocator, now_override = now + 100)
	testing.expect_value(t, cerr, "")
	testing.expect_value(t, len(capped), WEEKLY_LEARNED_MAX_ENTRIES)
	if len(capped) == WEEKLY_LEARNED_MAX_ENTRIES {
		testing.expect_value(t, capped[len(capped) - 1].id, fmt.tprintf("mem_cap%05d", WEEKLY_LEARNED_MAX_ENTRIES + 9))
	}

	// 4. Symlink & oversized file fail closed.
	sym_path := fmt.tprintf("%s/metrics/weekly-sym.json", env.data_dir)
	_ = posix.symlink(strings.clone_to_cstring(wpath, context.temp_allocator), strings.clone_to_cstring(sym_path, context.temp_allocator))
	weekly_learned_set_path_override(sym_path)
	_, serr := weekly_learned_list(context.temp_allocator, now_override = now)
	testing.expect(t, serr != "", "symlink weekly-learned.json must fail closed")

	big_path := fmt.tprintf("%s/metrics/weekly-big.json", env.data_dir)
	big_buf := make([]u8, WEEKLY_LEARNED_FILE_MAX + 32, context.temp_allocator)
	for i in 0 ..< len(big_buf) do big_buf[i] = ' '
	_ = os.write_entire_file(big_path, big_buf)
	weekly_learned_set_path_override(big_path)
	_, berr := weekly_learned_list(context.temp_allocator, now_override = now)
	testing.expect(t, berr != "", "oversized weekly-learned.json must fail closed")
	weekly_learned_set_path_override("")
}

@(test)
atlas_metrics_resume_learning_clears_tripped_dismissal_breaker_before_review_run :: proc(t: ^testing.T) {
	env := atlas_metrics_test_setup()
	defer atlas_metrics_test_teardown(env)

	ui := Caller{kind = .UI}
	now := time.now()._nsec / 1_000_000_000

	// Reproduce exact user flow: dismiss 8+ Inbox items (trips dismissal breaker while
	// state.settings.learning_paused is still false because no review_run has executed yet).
	for i in 0 ..< 8 {
		ok, err := review_quality_record_decision(false, "memory", now_override = now - 10 + i64(i))
		testing.expectf(t, ok && err == "", "record dismiss %d failed: %s", i, err)
	}
	testing.expect(t, !state.settings.learning_paused, "learning_paused is still false before review_run")
	cb_before := review_check_circuit_breaker(apply_pause = false)
	testing.expect(t, cb_before.tripped && cb_before.dismiss_tripped, "overview breaker must report tripped")

	// Clicking "Resume Learning" sends Set_Learning_Paused{paused = false} while learning_paused == false.
	// It MUST clear the tripped dismissal breaker, reset review-quality.json, and advance learning_resumed_ts.
	res, changed := apply_set_learning_paused(Set_Learning_Paused{paused = false}, ui)
	testing.expectf(t, res.ok && changed, "Set_Learning_Paused(false) must clear tripped breaker even when learning_paused==false: %s", res.error)
	testing.expect(t, !state.settings.learning_paused, "learning must remain unpaused")
	testing.expect(t, state.settings.learning_resumed_ts > 0, "learning_resumed_ts must advance")
	testing.expect(t, !review_quality_is_paused(), "dismissal breaker must be cleared after resume")
	cb_after := review_check_circuit_breaker(apply_pause = false)
	testing.expect(t, !cb_after.tripped && !cb_after.dismiss_tripped, "overview breaker must report untripped after resume")

	// Calling resume a second time when already unpaused and untripped must be a clean no-op.
	res2, changed2 := apply_set_learning_paused(Set_Learning_Paused{paused = false}, ui)
	testing.expect(t, res2.ok && !changed2, "second resume when untripped must be a no-op")

	// 8 new dismissals AFTER resume must trip the breaker again (confirming new outcomes are stamped >= learning_resumed_ts).
	for i in 0 ..< 8 {
		ok, err := review_quality_record_decision(false, "memory")
		testing.expectf(t, ok && err == "", "post-resume dismiss %d failed: %s", i, err)
	}
	testing.expect(t, review_quality_is_paused(), "8 new dismissals after resume must re-trip breaker")

	// Manually pausing while tripped must set learning_paused=true and MUST NOT clear the breaker.
	res_p, ch_p := apply_set_learning_paused(Set_Learning_Paused{paused = true}, ui)
	testing.expect(t, res_p.ok && ch_p && state.settings.learning_paused, "manual pause must set learning_paused")
	testing.expect(t, review_quality_is_paused(), "manual pause must not clear tripped dismissal breaker")
}
