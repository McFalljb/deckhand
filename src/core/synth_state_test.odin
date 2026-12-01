package core

import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"

@(private = "file")
synth_state_test_setup :: proc(t: ^testing.T, tag: string) -> (tmp_root: string, prev_home: string) {
	td, _ := os.temp_dir(context.temp_allocator)
	tmp_root = fmt.tprintf("%s/dh-synth-state-%s", td, tag)
	_ = os.remove_all(tmp_root)
	_ = os.make_directory_all(tmp_root)
	prev_home = home_root
	home_root = tmp_root
	synth_state_reset_cache_for_test()
	return tmp_root, prev_home
}

@(test)
synth_state_persistence_0600_nofollow_and_cap_200 :: proc(t: ^testing.T) {
	tmp, prev_home := synth_state_test_setup(t, "persist")
	defer {
		home_root = prev_home
		synth_state_reset_cache_for_test()
		_ = os.remove_all(tmp)
	}

	// Build 210 clusters with ascending last_run_ts; save must prune to <= 200 keeping the newest.
	st := Synth_State{
		last_sweep_ts = 1_700_000_000,
		clusters      = make([dynamic]Synth_Cluster_State, 0, 210, context.temp_allocator),
	}
	for i in 0 ..< 210 {
		pids := make([dynamic]string, 0, 1, context.temp_allocator)
		append(&pids, fmt.tprintf("prop_%03d", i))
		append(&st.clusters, Synth_Cluster_State{
			cluster_sig        = fmt.tprintf("cl_err_streak_%06d", i),
			last_run_ts        = 1_700_000_000 + i64(i * 60),
			last_session_count = 3 + (i % 5),
			last_status        = "ok",
			last_proposal_ids  = pids,
		})
	}
	ok, err := synth_state_save(st)
	testing.expectf(t, ok && err == "", "synth_state_save failed: %s", err)

	// Verify 0600 permissions on synth-state.json.
	path := synth_state_path(context.temp_allocator)
	sb: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(path, context.temp_allocator), &sb) == .OK, "lstat synth-state.json")
	perm_mask := posix.mode_t{.IRUSR, .IWUSR, .IXUSR, .IRGRP, .IWGRP, .IXGRP, .IROTH, .IWOTH, .IXOTH}
	testing.expect(t, (sb.st_mode & perm_mask) == {.IRUSR, .IWUSR}, "expected 0600 mode on synth-state.json")

	// Reload using heap allocator and verify <= 200 cap + oldest entries (0..9) pruned + newest kept.
	loaded, lerr := synth_state_load(context.allocator)
	defer synth_state_destroy(&loaded, context.allocator)
	testing.expectf(t, lerr == "", "synth_state_load failed: %s", lerr)
	testing.expect_value(t, loaded.last_sweep_ts, i64(1_700_000_000))
	testing.expect_value(t, len(loaded.clusters), SYNTH_STATE_MAX_CLUSTERS)
	testing.expect(t, synth_state_find_cluster(&loaded, "cl_err_streak_000000") == nil, "oldest entry 0 must be pruned")
	testing.expect(t, synth_state_find_cluster(&loaded, "cl_err_streak_000209") != nil, "newest entry 209 must be retained")

	// O_NOFOLLOW check: replacing synth-state.json with a symlink must fail closed.
	target := fmt.tprintf("%s/outside.json", tmp)
	_ = os.write_entire_file(target, transmute([]u8)string(`{"version":1,"last_sweep_ts":0,"clusters":[]}`))
	_ = os.remove(path)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(target, context.temp_allocator), strings.clone_to_cstring(path, context.temp_allocator)) == .OK, "create symlink")
	loaded_sym, sym_err := synth_state_load(context.allocator)
	defer synth_state_destroy(&loaded_sym, context.allocator)
	testing.expect(t, sym_err != "", "symlinked synth-state.json must be refused")
}

@(test)
synth_state_cooldowns_pending_suppression_24h_sweep_and_90d_dismiss :: proc(t: ^testing.T) {
	tmp, prev_home := synth_state_test_setup(t, "cooldowns")
	defer {
		home_root = prev_home
		synth_state_reset_cache_for_test()
		_ = os.remove_all(tmp)
	}

	t0: i64 = 1_750_000_000
	sig := session_cluster_signature("err_streak", "pi", "/work/repo", "claude-sonnet", context.temp_allocator)

	// Fresh state: sweep is due, cluster with support=2 is ineligible, support=3 is eligible.
	st0, e0 := synth_state_load(context.allocator)
	defer synth_state_destroy(&st0, context.allocator)
	testing.expect_value(t, e0, "")
	testing.expect(t, synth_sweep_is_due(st0, t0), "empty state sweep must be due")

	elig2, _ := synth_cluster_check_eligibility(&st0, sig, 2, false, t0)
	testing.expect(t, !elig2, "support < 3 must be ineligible")

	elig3, _ := synth_cluster_check_eligibility(&st0, sig, 3, false, t0)
	testing.expect(t, elig3, "fresh cluster with support >= 3 must be eligible")

	elig_pend, _ := synth_cluster_check_eligibility(&st0, sig, 3, true, t0)
	testing.expect(t, !elig_pend, "cluster with pending proposal must be suppressed")

	// Record a run with 2 staged proposals at t0, support=3.
	ok, rerr := synth_state_record_run(sig, 3, "ok", {"prop_a", "prop_b"}, update_sweep_ts = true, now_unix = t0)
	testing.expectf(t, ok && rerr == "", "record run failed: %s", rerr)

	st1, e1 := synth_state_load(context.allocator)
	defer synth_state_destroy(&st1, context.allocator)
	testing.expect_value(t, e1, "")

	// 24h sweep throttle: blocked at t0 + 23h, due at t0 + 24h.
	testing.expect(t, !synth_sweep_is_due(st1, t0 + 23 * 3600), "sweep must be throttled within 24h")
	testing.expect(t, synth_sweep_is_due(st1, t0 + 24 * 3600), "sweep must be due after 24h")

	// 7-day + >= 2 new sessions cooldown:
	// - 6 days later with +5 sessions -> still blocked by 7d cooldown
	el_6d, _ := synth_cluster_check_eligibility(&st1, sig, 8, false, t0 + 6 * 86400)
	testing.expect(t, !el_6d, "must be blocked within 7-day cooldown")
	// - 8 days later with only +1 new session (4 vs 3) -> still blocked by >= 2 new sessions rule
	el_8d_1, _ := synth_cluster_check_eligibility(&st1, sig, 4, false, t0 + 8 * 86400)
	testing.expect(t, !el_8d_1, "must require >= 2 new sessions after 7 days")
	// - 8 days later with +2 new sessions (5 vs 3) -> eligible!
	el_8d_2, _ := synth_cluster_check_eligibility(&st1, sig, 5, false, t0 + 8 * 86400)
	testing.expect(t, el_8d_2, "must be eligible after 7 days AND >= 2 new sessions")

	// 90-day all-dismissed cooldown:
	// Dismissing only 1 of 2 with remember=true does NOT trigger 90d cooldown yet.
	synth_state_on_proposal_dismissed(sig, "prop_a", true, now_unix = t0 + 100)
	st2, _ := synth_state_load(context.allocator)
	defer synth_state_destroy(&st2, context.allocator)
	el_partial, _ := synth_cluster_check_eligibility(&st2, sig, 10, false, t0 + 8 * 86400)
	testing.expect(t, el_partial, "partial dismissal must not trigger 90d cooldown")

	// Dismissing the 2nd proposal with remember=false also does NOT trigger 90d cooldown.
	synth_state_on_proposal_dismissed(sig, "prop_b", false, now_unix = t0 + 200)
	st3, _ := synth_state_load(context.allocator)
	defer synth_state_destroy(&st3, context.allocator)
	el_norem, _ := synth_cluster_check_eligibility(&st3, sig, 10, false, t0 + 8 * 86400)
	testing.expect(t, el_norem, "remember=false dismissal must not trigger 90d cooldown")

	// Dismissing the 2nd proposal with remember=true triggers 90d cooldown!
	synth_state_on_proposal_dismissed(sig, "prop_b", true, now_unix = t0 + 300)
	st4, _ := synth_state_load(context.allocator)
	defer synth_state_destroy(&st4, context.allocator)
	el_30d, _ := synth_cluster_check_eligibility(&st4, sig, 10, false, t0 + 300 + 30 * 86400)
	testing.expect(t, !el_30d, "all-dismissed cluster must be blocked during 90d cooldown")
	el_91d, _ := synth_cluster_check_eligibility(&st4, sig, 10, false, t0 + 300 + 91 * 86400)
	testing.expect(t, el_91d, "all-dismissed cluster must become eligible after 90d cooldown")

	// Finding #6 regression: transient outcomes ("failed", "timeout", "budget_exhausted") must NOT
	// burn the 7-day cluster cooldown, while still updating last_sweep_ts and last_status.
	sig_fail := session_cluster_signature("identical_retry", "pi", "/work/repo", "claude-sonnet", context.temp_allocator)
	for bad_status in ([]string{"failed", "timeout", "budget_exhausted"}) {
		okf, ferr := synth_state_record_run(sig_fail, 4, bad_status, nil, update_sweep_ts = true, now_unix = t0 + 500)
		testing.expectf(t, okf && ferr == "", "record %s failed: %s", bad_status, ferr)
		stf, _ := synth_state_load(context.allocator)
		testing.expect_value(t, stf.last_sweep_ts, t0 + 500)
		clf := synth_state_find_cluster(&stf, sig_fail)
		testing.expect(t, clf != nil && clf.last_status == bad_status && clf.last_run_ts == 0, "transient failure must not set last_run_ts")
		el_retry, _ := synth_cluster_check_eligibility(&stf, sig_fail, 4, false, t0 + 600)
		testing.expectf(t, el_retry, "cluster must remain eligible immediately after %s", bad_status)
		synth_state_destroy(&stf, context.allocator)
	}
}
