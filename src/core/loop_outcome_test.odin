package core

// Track 2D verification for loop_outcome.odin + store-enforced verdict gating in loop_findings.odin.
// Covers:
// - Exact difference-in-differences arithmetic & algebraic invariances across a small domain sweep.
// - Every adversarial case from outcome-v4-r2 (placebo, cross-issue transfer, wrong commit,
//   canonical runtime identity, independent observation clock & future watermarks, monotonic
//   exposure stages, missing/zero/sparse controls, sole recheck -> Inconclusive_Final, genuine
//   benefit & genuine regression) tested through BOTH loop_outcome_evaluate and the real store.
// - End-to-end read-only SQLite measurement (loop_outcome_measure_from_db) across err/poll/slow,
//   ai-19 detector-matched cohort scoping, bridge deduplication, harness/role filters, and
//   strict separation of agent_wait_ms_delta vs owner_time_ms_delta.

import "core:fmt"
import "core:math"
import "core:os"
import "core:strings"
import "core:testing"
import sq "../sqlite"

@(private = "file")
LO_MERGE :: i64(1_800_000_000)
@(private = "file")
LO_DAY :: i64(86_400)
@(private = "file")
LO_WIN :: i64(28 * 86_400)
@(private = "file")
LO_INSTALL :: LO_MERGE + LO_DAY
@(private = "file")
LO_LOAD :: LO_MERGE + 2 * LO_DAY
@(private = "file")
LO_EXPOSE :: LO_MERGE + 7 * LO_DAY
@(private = "file")
LO_POST_END :: LO_EXPOSE + LO_WIN
@(private = "file")
LO_RECHECK_END :: LO_POST_END + LO_WIN
@(private = "file")
LO_OBS_NOW :: i64(1_805_500_000)

@(private = "file")
lo_sha :: proc(c: string) -> string {
	return strings.repeat(c, 40, context.temp_allocator)
}

@(private = "file")
lo_get :: proc(id: string) -> Finding {
	f, _ := loop_finding_get(id)
	return f
}

@(private = "file")
lo_v :: proc(id: string) -> u64 {
	return lo_get(id).v
}

@(private = "file")
lo_status :: proc(id: string) -> Fix_Status {
	return loop_fix_status(lo_get(id))
}

@(private = "file")
lo_add :: proc(t: ^testing.T, key: string) -> string {
	h: u64 = 14695981039346656037
	for c in transmute([]u8)key do h = (h ~ u64(c)) * 1099511628211
	id, err := loop_finding_add({
		case_id = fmt.tprintf("case_lo_%012x", h & 0xffffffffffff),
		title = fmt.tprintf("problem %s", key),
		change = "fix recurring failure",
		target = {key = key, tools = {"read"}},
	})
	testing.expectf(t, err == "", "add %s: %s", key, err)
	return id
}

@(private = "file")
lo_pr :: proc(number: int, head: string) -> Fix_PR {
	return {
		number = number,
		url = fmt.tprintf("https://github.com/o/r/pull/%d", number),
		head_sha = head,
		size_known = true,
		additions = 10,
		ci = "success",
		ci_sha = head,
		review = "approve",
		review_sha = head,
	}
}

@(private = "file")
lo_merged :: proc(id, sha: string, at: i64) -> string {
	f := lo_get(id)
	return loop_fix_merged(id, f.v, f.attempts[len(f.attempts) - 1].pr.head_sha, sha, at, "core")
}

@(private = "file")
lo_setup_store :: proc(t: ^testing.T) -> string {
	dir := tk_dir(t, "loopo")
	tk_home(t, dir)
	loop_store_reset_for_test()
	testing.cleanup(t, proc(_: rawptr) {
		loop_store_reset_for_test()
		loop_now_for_test = 0
	}, nil)
	loop_now_for_test = LO_OBS_NOW
	return loop_findings_path()
}

// Seeds a live finding with full monotonic exposure lineage and frozen pre + control_pre windows.
@(private = "file")
lo_measuring_finding :: proc(
	t: ^testing.T,
	key, sha: string,
	pre_hits, pre_opp, cpre_hits, cpre_opp: int,
	with_control := true,
	runtime_id := "host1",
) -> string {
	id, err := loop_fix_seed({
		title = fmt.tprintf("fix %s", key),
		target = {key = key, tools = {"read"}},
		merged_sha = sha,
		merged_at = LO_MERGE,
		live_at = LO_EXPOSE,
		how = "deployed route",
		installed_at = LO_INSTALL,
		loaded_at = LO_LOAD,
		exposed_at = LO_EXPOSE,
		runtime_id = runtime_id,
	})
	testing.expectf(t, err == "", "seed %s: %s", key, err)
	f, _ := loop_finding_get(id)
	pre := Fix_Window{from = LO_MERGE - LO_WIN, to = LO_MERGE, hits = pre_hits, opportunities = pre_opp}
	cpre := with_control ? Fix_Window{from = LO_MERGE - LO_WIN, to = LO_MERGE, hits = cpre_hits, opportunities = cpre_opp} : Fix_Window{}
	testing.expect_value(t, loop_fix_baseline(id, f.v, pre, "core", cpre, with_control), "")
	return id
}

@(private = "file")
lo_base_input :: proc(sha, target: string) -> Loop_Outcome_Input {
	return {
		finding_target_key = target,
		merged_sha = sha,
		merged_at = LO_MERGE,
		live = {
			at = LO_EXPOSE,
			verified = true,
			how = "deployed route",
			installed_at = LO_INSTALL,
			loaded_at = LO_LOAD,
			exposed_at = LO_EXPOSE,
			runtime_id = "host1",
			commit_sha = sha,
		},
		pre = {from = LO_MERGE - LO_WIN, to = LO_MERGE, hits = 28, opportunities = 56},
		post = {from = LO_EXPOSE, to = LO_POST_END, hits = 14, opportunities = 56},
		control_pre = {from = LO_MERGE - LO_WIN, to = LO_MERGE, hits = 14, opportunities = 56},
		control_post = {from = LO_EXPOSE, to = LO_POST_END, hits = 14, opportunities = 56},
		has_control = true,
		evidence_commit = sha,
		evidence_target = target,
		runtime_id = "host1",
		now = LO_OBS_NOW,
	}
}

// 1. Difference-in-differences exact values (outcome-v4-r2 table) + algebraic invariants over a sweep.
@(test)
loop_outcome_diff_and_invariants :: proc(t: ^testing.T) {
	Case :: struct {
		name:         string,
		t0h, t0n:     int,
		t1h, t1n:     int,
		c0h, c0n:     int,
		c1h, c1n:     int,
		want_ok:      bool,
		want_diff:    f64,
	}
	cases := []Case{
		{"benefit",      28, 56, 14, 56, 14, 56, 14, 56, true, -250.0},
		{"placebo",      28, 56, 14, 56, 14, 56,  0, 56, true,    0.0},
		{"regression",   28, 56, 42, 56, 14, 56, 14, 56, true,  250.0},
		{"mix_neutral",  28, 56, 35, 84, 14, 56, 14, 84, true,    0.0},
		{"zero_pre",      0,  0, 14, 56,  0,  0, 14, 56, false,   0.0},
		{"zero_post",    28, 56,  0,  0, 14, 56,  0,  0, false,   0.0},
		{"zero_ctrl",    28, 56, 14, 56, 14, 56,  0,  0, false,   0.0},
		{"hits_gt_opp",  57, 56, 14, 56, 14, 56, 14, 56, false,   0.0},
		{"neg_hits",     -1, 56, 14, 56, 14, 56, 14, 56, false,   0.0},
	}
	for c in cases {
		d, ok := loop_outcome_diff_per_1k(
			{hits = c.t0h, opportunities = c.t0n},
			{hits = c.t1h, opportunities = c.t1n},
			{hits = c.c0h, opportunities = c.c0n},
			{hits = c.c1h, opportunities = c.c1n},
		)
		testing.expectf(t, ok == c.want_ok, "%s: ok=%v want=%v", c.name, ok, c.want_ok)
		if c.want_ok {
			testing.expectf(t, math.abs(d - c.want_diff) < 1e-9, "%s: diff=%v want=%v", c.name, d, c.want_diff)
		}
	}

	// Small-domain algebraic sweep: scale invariance, pre<->post anti-symmetry, and uniform-shift cancellation.
	checked := 0
	for n in ([]int{5, 8, 20}) {
		for t0 in 0 ..= n {
			for t1 in 0 ..= n {
				for c0 in 0 ..= n {
					for c1 in 0 ..= n {
						w_t0 := Fix_Window{hits = t0, opportunities = n}
						w_t1 := Fix_Window{hits = t1, opportunities = n}
						w_c0 := Fix_Window{hits = c0, opportunities = n}
						w_c1 := Fix_Window{hits = c1, opportunities = n}
						d, ok := loop_outcome_diff_per_1k(w_t0, w_t1, w_c0, w_c1)
						testing.expect(t, ok && d >= -2000.0 && d <= 2000.0)
						// Scale invariance (x3)
						d_scaled, ok_s := loop_outcome_diff_per_1k(
							{hits = t0 * 3, opportunities = n * 3},
							{hits = t1 * 3, opportunities = n * 3},
							{hits = c0 * 3, opportunities = n * 3},
							{hits = c1 * 3, opportunities = n * 3},
						)
						testing.expect(t, ok_s && math.abs(d - d_scaled) < 1e-9)
						// Pre/post swap anti-symmetry
						d_swap, ok_sw := loop_outcome_diff_per_1k(w_t1, w_t0, w_c1, w_c0)
						testing.expect(t, ok_sw && math.abs(d + d_swap) < 1e-9)
						// Equal additive shift to T1 and C1 cancels out
						if t1 + 1 <= n && c1 + 1 <= n {
							d_shift, ok_sh := loop_outcome_diff_per_1k(w_t0, {hits = t1 + 1, opportunities = n}, w_c0, {hits = c1 + 1, opportunities = n})
							testing.expect(t, ok_sh && math.abs(d - d_shift) < 1e-9)
						}
						checked += 1
					}
				}
			}
		}
	}
	testing.expect(t, checked > 1000)
}

// 2. Complete outcome-v4-r2 adversarial matrix against BOTH loop_outcome_evaluate and the real Core store.
@(test)
loop_outcome_r2_adversarial_matrix :: proc(t: ^testing.T) {
	path := lo_setup_store(t)
	M := lo_sha("a")
	OTHER_SHA := lo_sha("b")

	// ---- Pure evaluator checks (clock, runtime, exposure, transfer, control, placebo, benefit, regression) ----
	{
		base := lo_base_input(M, "err:synthetic:order")
		ev := loop_outcome_evaluate(base)
		testing.expect(t, ev.valid_for_definitive && ev.has_diff && math.abs(ev.diff_per_1k - -250.0) < 1e-9 && ev.recommended_verdict == "worked")

		// Independent clock required (never silently defaults to wall clock).
		bad := base; bad.now = 0
		ev = loop_outcome_evaluate(bad)
		testing.expect(t, !ev.valid_for_definitive && ev.recommended_verdict == "inconclusive" && ev.refusal_reason == "independent observation clock required")
		bad = base; bad.now = -10
		ev = loop_outcome_evaluate(bad)
		testing.expect(t, !ev.valid_for_definitive && ev.refusal_reason == "independent observation clock required")

		// Future watermark (1 second before post closes, matching outcome-v4-r2 1803023999 vs 1803024000).
		bad = base; bad.now = LO_POST_END - 1
		ev = loop_outcome_evaluate(bad)
		testing.expect(t, !ev.valid_for_definitive && ev.refusal_reason == "future watermark beyond observation clock")

		// Unmonotonic exposure stages.
		for stage in ([]string{"installed_before_merge", "loaded_before_installed", "exposed_before_loaded", "exposed_after_post"}) {
			s := base
			switch stage {
			case "installed_before_merge":  s.live.installed_at = LO_MERGE - 1
			case "loaded_before_installed": s.live.loaded_at = LO_INSTALL - 1
			case "exposed_before_loaded":   s.live.exposed_at = LO_LOAD - 1
			case "exposed_after_post":      s.live.exposed_at = LO_EXPOSE + 1
			}
			ev = loop_outcome_evaluate(s)
			testing.expectf(t, !ev.valid_for_definitive && ev.recommended_verdict == "inconclusive", "%s should refuse", stage)
		}

		// Runtime identity matrix (no trimming, no coercion, case-sensitive match against live).
		for rt in ([]string{"", " ", " host1", "host1 ", "HOST1", "host-control", "host2", "host\t1", "host\n1"}) {
			s := base
			s.runtime_id = rt
			ev = loop_outcome_evaluate(s)
			testing.expectf(t, !ev.valid_for_definitive && ev.recommended_verdict == "inconclusive", "runtime %q must be refused", rt)
		}

		// Discordant case: treated flat (14/56 -> 14/56) while control doubled (14/56 -> 28/56) -> diff = -250, but treated did NOT drop!
		disc := base
		disc.pre.hits = 14; disc.post.hits = 14
		disc.control_pre.hits = 14; disc.control_post.hits = 28
		ev_d, ref_w := loop_outcome_check_verdict(disc, "worked")
		testing.expect(t, ev_d.has_diff && math.abs(ev_d.diff_per_1k - -250.0) < 1e-9 && ref_w != "" && ev_d.recommended_verdict == "didnt_help")
		_, ref_dh := loop_outcome_check_verdict(disc, "didnt_help")
		testing.expect_value(t, ref_dh, "")
	}

	// ---- Real store enforcement tests ----
	hits := make(map[string]int, 32, context.temp_allocator)
	expect_refused :: proc(t: ^testing.T, path, id: string, err: string, label: string, hits: ^map[string]int, before_v: u64, before_file: string) {
		testing.expectf(t, err != "", "%s: expected refusal, got accepted", label)
		f, _ := loop_finding_get(id)
		testing.expectf(t, f.v == before_v, "%s: version mutated on refusal", label)
		after_file, _ := os.read_entire_file(path, context.temp_allocator)
		testing.expectf(t, string(after_file) == before_file, "%s: file mutated on refusal", label)
		testing.expect_value(t, loop_findings_check(), "")
		hits[label] += 1
	}

	// A. Placebo (T: 28/56 -> 14/56, C: 14/56 -> 0/56, diff = 0): "worked" & "regressed" REFUSED, "didnt_help" ACCEPTED.
	{
		id := lo_measuring_finding(t, "err:placebo", M, 28, 56, 14, 56)
		post := Fix_Window{from = LO_EXPOSE, to = LO_POST_END, hits = 14, opportunities = 56}
		cpost := Fix_Window{from = LO_EXPOSE, to = LO_POST_END, hits = 0, opportunities = 56}
		ev := Fix_Verdict_Evidence{
			control_post = cpost, has_control = true,
			evidence_commit = M, evidence_target = "err:placebo", runtime_id = "host1",
		}
		v := lo_v(id)
		snap, _ := os.read_entire_file(path, context.temp_allocator)
		expect_refused(t, path, id, loop_fix_verdict(id, v, "worked", "placebo claim", post, "core", ev), "placebo_worked", &hits, v, string(snap))
		expect_refused(t, path, id, loop_fix_verdict(id, v, "regressed", "wrong", post, "core", ev), "placebo_regressed", &hits, v, string(snap))

		// Cross-issue transfer, wrong commit, bad runtime, future watermark, missing control, zero control: ALL REFUSED!
		good_cpost := Fix_Window{from = LO_EXPOSE, to = LO_POST_END, hits = 14, opportunities = 56}
		good_ev := Fix_Verdict_Evidence{
			control_post = good_cpost, has_control = true,
			evidence_commit = M, evidence_target = "err:placebo", runtime_id = "host1",
		}
		bad := good_ev; bad.evidence_target = "err:another-problem"
		expect_refused(t, path, id, loop_fix_verdict(id, v, "worked", "", post, "core", bad), "cross_issue_transfer", &hits, v, string(snap))

		bad = good_ev; bad.evidence_commit = OTHER_SHA
		expect_refused(t, path, id, loop_fix_verdict(id, v, "worked", "", post, "core", bad), "wrong_commit", &hits, v, string(snap))

		for rt in ([]string{"", " ", " host1", "host1 ", "HOST1", "host-control"}) {
			bad = good_ev; bad.runtime_id = rt
			expect_refused(t, path, id, loop_fix_verdict(id, v, "worked", "", post, "core", bad), "bad_runtime", &hits, v, string(snap))
		}

		bad = good_ev; bad.has_control = false; bad.control_post = {}
		expect_refused(t, path, id, loop_fix_verdict(id, v, "worked", "", post, "core", bad), "missing_control", &hits, v, string(snap))

		bad = good_ev; bad.control_post = {from = LO_EXPOSE, to = LO_POST_END, hits = 0, opportunities = 0}
		expect_refused(t, path, id, loop_fix_verdict(id, v, "worked", "", post, "core", bad), "zero_control_denom", &hits, v, string(snap))

		future_post := Fix_Window{from = LO_EXPOSE, to = LO_OBS_NOW + 1, hits = 14, opportunities = 56}
		bad = good_ev; bad.control_post = {from = LO_EXPOSE, to = LO_OBS_NOW + 1, hits = 14, opportunities = 56}
		expect_refused(t, path, id, loop_fix_verdict(id, v, "worked", "", future_post, "core", bad), "future_watermark", &hits, v, string(snap))

		// Placebo claiming didnt_help IS accepted with exact adjusted_delta_per_1k == 0.
		testing.expect_value(t, loop_fix_verdict(id, v, "didnt_help", "control dropped identically", post, "core", ev), "")
		f := lo_get(id)
		testing.expect_value(t, loop_fix_status(f), Fix_Status.Didnt_Help)
		testing.expect(t, math.abs(f.attempts[0].outcome.verdicts[0].adjusted_delta_per_1k) < 1e-9)
		testing.expect_value(t, loop_findings_check(), "")
	}

	// B. Genuine benefit (T: 28/56 -> 14/56, C: 14/56 -> 14/56, diff = -250): "worked" ACCEPTED, "didnt_help" REFUSED!
	{
		S := lo_sha("c")
		id := lo_measuring_finding(t, "err:benefit", S, 28, 56, 14, 56)
		post := Fix_Window{from = LO_EXPOSE, to = LO_POST_END, hits = 14, opportunities = 56}
		ev := Fix_Verdict_Evidence{
			control_post = {from = LO_EXPOSE, to = LO_POST_END, hits = 14, opportunities = 56},
			has_control = true,
			evidence_commit = S,
			evidence_target = "err:benefit",
			runtime_id = "host1",
			agent_wait_ms_delta = -42_000,
			owner_time_ms_delta = -15_000,
		}
		v := lo_v(id)
		snap, _ := os.read_entire_file(path, context.temp_allocator)
		expect_refused(t, path, id, loop_fix_verdict(id, v, "didnt_help", "", post, "core", ev), "benefit_didnt_help", &hits, v, string(snap))
		expect_refused(t, path, id, loop_fix_verdict(id, v, "regressed", "", post, "core", ev), "benefit_regressed", &hits, v, string(snap))

		testing.expect_value(t, loop_fix_verdict(id, v, "worked", "verified -250/1k", post, "core", ev), "")
		loop_store_reset_for_test()
		f := lo_get(id)
		testing.expect_value(t, loop_fix_status(f), Fix_Status.Worked)
		testing.expect(t, loop_finding_done(f))
		fv := f.attempts[0].outcome.verdicts[0]
		testing.expect(t, math.abs(fv.adjusted_delta_per_1k - -250.0) < 1e-9)
		testing.expect_value(t, fv.agent_wait_ms_delta, i64(-42_000))
		testing.expect_value(t, fv.owner_time_ms_delta, i64(-15_000))
		testing.expect_value(t, fv.evidence_commit, S)
		testing.expect_value(t, fv.evidence_target, "err:benefit")
		testing.expect_value(t, fv.runtime_id, "host1")
		testing.expect_value(t, loop_findings_check(), "")
	}

	// C. Genuine regression (T: 28/56 -> 42/56, C: 14/56 -> 14/56, diff = +250): "regressed" ACCEPTED, "worked" REFUSED!
	{
		S := lo_sha("d")
		id := lo_measuring_finding(t, "err:regression", S, 28, 56, 14, 56)
		post := Fix_Window{from = LO_EXPOSE, to = LO_POST_END, hits = 42, opportunities = 56}
		ev := Fix_Verdict_Evidence{
			control_post = {from = LO_EXPOSE, to = LO_POST_END, hits = 14, opportunities = 56},
			has_control = true,
			evidence_commit = S,
			evidence_target = "err:regression",
			runtime_id = "host1",
		}
		v := lo_v(id)
		snap, _ := os.read_entire_file(path, context.temp_allocator)
		expect_refused(t, path, id, loop_fix_verdict(id, v, "worked", "", post, "core", ev), "regression_worked", &hits, v, string(snap))

		testing.expect_value(t, loop_fix_verdict(id, v, "regressed", "verified +250/1k regression", post, "core", ev), "")
		loop_store_reset_for_test()
		f := lo_get(id)
		testing.expect_value(t, loop_fix_status(f), Fix_Status.Regressed)
		testing.expect(t, loop_finding_open(f) && !loop_finding_done(f))
		testing.expect(t, math.abs(f.attempts[0].outcome.verdicts[0].adjusted_delta_per_1k - 250.0) < 1e-9)
		testing.expect_value(t, loop_findings_check(), "")
		// Regressed finding allows revert start!
		testing.expect_value(t, loop_fix_start(id, f.v, true, "user (mac)"), "")
		testing.expect_value(t, lo_status(id), Fix_Status.Reverting)
		testing.expect_value(t, loop_fix_end(id, lo_v(id), "stopped", "user (mac)"), "")
		testing.expect_value(t, lo_status(id), Fix_Status.Regressed)
	}

	// D. Sparse / zero-post -> inconclusive -> sole recheck -> inconclusive_final (3rd verdict refused, never a win!).
	{
		S := lo_sha("e")
		id := lo_measuring_finding(t, "err:sparse", S, 28, 56, 14, 56)
		sparse_post := Fix_Window{from = LO_EXPOSE, to = LO_POST_END, hits = 0, opportunities = 1}
		sparse_ev := Fix_Verdict_Evidence{
			control_post = {from = LO_EXPOSE, to = LO_POST_END, hits = 0, opportunities = 1},
			has_control = true,
			evidence_commit = S,
			evidence_target = "err:sparse",
			runtime_id = "host1",
		}
		v := lo_v(id)
		snap, _ := os.read_entire_file(path, context.temp_allocator)
		expect_refused(t, path, id, loop_fix_verdict(id, v, "worked", "", sparse_post, "core", sparse_ev), "sparse_worked", &hits, v, string(snap))
		expect_refused(t, path, id, loop_fix_verdict(id, v, "regressed", "", sparse_post, "core", sparse_ev), "sparse_regressed", &hits, v, string(snap))

		// First inconclusive accepted.
		testing.expect_value(t, loop_fix_verdict(id, v, "inconclusive", "sparse exposure (1 use)", sparse_post, "core", sparse_ev), "")
		testing.expect_value(t, lo_status(id), Fix_Status.Inconclusive)

		// Second (sole recheck) with zero post uses -> Inconclusive_Final.
		recheck_post := Fix_Window{from = LO_POST_END, to = LO_RECHECK_END, hits = 0, opportunities = 0}
		v = lo_v(id)
		snap, _ = os.read_entire_file(path, context.temp_allocator)
		expect_refused(t, path, id, loop_fix_verdict(id, v, "worked", "", recheck_post, "core"), "recheck_zero_worked", &hits, v, string(snap))
		testing.expect_value(t, loop_fix_verdict(id, v, "inconclusive", "zero post uses on recheck", recheck_post, "core"), "")
		testing.expect_value(t, lo_status(id), Fix_Status.Inconclusive_Final)
		testing.expect(t, loop_finding_done(lo_get(id)) && lo_status(id) != .Worked)

		// 3rd verdict refused!
		v = lo_v(id)
		snap, _ = os.read_entire_file(path, context.temp_allocator)
		expect_refused(t, path, id, loop_fix_verdict(id, v, "inconclusive", "", {from = LO_RECHECK_END, to = LO_OBS_NOW}, "core"), "third_verdict", &hits, v, string(snap))
	}

	// E. Unmonotonic exposure rejected at loop_fix_observed and loop_fix_seed!
	{
		_, seed_err := loop_fix_seed({
			title = "bad exposure seed",
			target = {key = "err:bad_seed_exp"},
			merged_sha = lo_sha("1"),
			merged_at = LO_MERGE,
			live_at = LO_EXPOSE,
			installed_at = LO_MERGE - 1,
		})
		testing.expect_value(t, seed_err, "exposure stages are not monotonic")

		loop_now_for_test = LO_MERGE
		id := lo_add(t, "err:bad_obs_exp")
		testing.expect_value(t, loop_fix_start(id, lo_v(id), false, "core"), "")
		testing.expect_value(t, loop_fix_pr(id, lo_v(id), lo_pr(77, lo_sha("2")), "core"), "")
		S := lo_sha("3")
		testing.expect_value(t, lo_merged(id, S, LO_MERGE), "")
		loop_now_for_test = LO_OBS_NOW
		testing.expect_value(t, loop_fix_observed(id, lo_v(id), S, LO_EXPOSE, "obs", "core", {installed_at = LO_MERGE - 1, runtime_id = "host1"}), "exposure stages are not monotonic")
		testing.expect_value(t, loop_fix_observed(id, lo_v(id), S, LO_EXPOSE, "obs", "core", {installed_at = LO_INSTALL, loaded_at = LO_INSTALL - 1, runtime_id = "host1"}), "exposure stages are not monotonic")
		testing.expect_value(t, loop_fix_observed(id, lo_v(id), S, LO_EXPOSE, "obs", "core", {runtime_id = " host1"}), "invalid runtime identity")
		testing.expect_value(t, loop_findings_check(), "")
	}

	// Sometimes witnesses: every refusal class actually fired.
	for k in ([]string{
		"placebo_worked", "placebo_regressed", "cross_issue_transfer", "wrong_commit", "bad_runtime",
		"missing_control", "zero_control_denom", "future_watermark", "benefit_didnt_help", "benefit_regressed",
		"regression_worked", "sparse_worked", "sparse_regressed", "recheck_zero_worked", "third_verdict",
	}) {
		testing.expectf(t, hits[k] > 0, "witness %s never reached", k)
	}
}

// 3. End-to-end DB-backed measurement (loop_outcome_measure_from_db) over a real temp SQLite memory.db
// feeding directly into loop_fix_baseline + loop_fix_verdict.
@(test)
loop_outcome_measure_from_db_end_to_end :: proc(t: ^testing.T) {
	lo_setup_store(t)
	db_dir := tk_dir(t, "loopodb")
	db_path := fmt.tprintf("%s/memory-index.db", db_dir)

	db, oerr := memory_open_db(db_path)
	if !testing.expectf(t, oerr == "" && db != nil, "memory_open_db: %s", oerr) do return
	defer sq.close(db)

	strs := make(map[string]i64, 32, context.temp_allocator)
	intern :: proc(db: ^sq.DB, strs: ^map[string]i64, s: string) -> i64 {
		if s == "" do return 0
		if id, ok := strs[s]; ok do return id
		ins, _ := sq.prepare_any(db, "INSERT OR IGNORE INTO tool_strings(val) VALUES (?1)")
		sq.bind_text(ins, 1, s)
		sq.step(ins)
		sq.finalize(ins)
		sel, _ := sq.prepare(db, "SELECT id FROM tool_strings WHERE val = ?1")
		defer sq.finalize(sel)
		sq.bind_text(sel, 1, s)
		sq.step(sel)
		id := sq.column_int64(sel, 0)
		strs[strings.clone(s, context.temp_allocator)] = id
		return id
	}
	add_src :: proc(db: ^sq.DB, sid: i64, harness, account, role: string, date_ts, user_wait_ms: i64) {
		path := fmt.tprintf("/t/%d.jsonl", sid)
		st, _ := sq.prepare_any(db, `INSERT INTO sources(path, source_id, kind, harness, account_id, account_label, project_path,
			canonical_project, project_root, session_id, parent_session_id, is_subagent, tool_calls_ver, title, mtime_ns, size, updated_at)
			VALUES (?1, ?2, 'transcript', ?3, ?4, '', '/p', '/p', '/p', ?5, '', 0, 3, 't', 1, 1, 1)`)
		sq.bind_text(st, 1, path)
		sq.bind_int64(st, 2, sid)
		sq.bind_text(st, 3, harness)
		sq.bind_text(st, 4, account)
		sq.bind_text(st, 5, fmt.tprintf("sess_%d", sid))
		sq.step(st)
		sq.finalize(st)

		ss, _ := sq.prepare_any(db, `INSERT INTO session_stats(source_path, session_id, harness, account_id, project_root, date_ts, user_wait_ms, agent_role)
			VALUES (?1, ?2, ?3, ?4, '/p', ?5, ?6, ?7)`)
		sq.bind_text(ss, 1, path)
		sq.bind_text(ss, 2, fmt.tprintf("sess_%d", sid))
		sq.bind_text(ss, 3, harness)
		sq.bind_text(ss, 4, account)
		sq.bind_int64(ss, 5, date_ts)
		sq.bind_int64(ss, 6, user_wait_ms)
		sq.bind_text(ss, 7, role)
		sq.step(ss)
		sq.finalize(ss)
	}
	add_call :: proc(
		db: ^sq.DB, strs: ^map[string]i64,
		sid, ts_s: i64, tool, op, err_sig: string,
		is_err, is_poll, dur_rel: bool, dur_ms: i64,
		bridge_hash: i64 = 0, is_bridge := false,
	) {
		st, _ := sq.prepare_any(db, `INSERT INTO tool_calls(source_id, ts_ms, call_id_hash, is_bridge_id, tool_id, op_id,
			is_error, is_benign_err, err_sig_id, duration_ms, dur_reliable, is_polling) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9, ?10, ?11)`)
		defer sq.finalize(st)
		sq.bind_int64(st, 1, sid)
		sq.bind_int64(st, 2, ts_s * 1000)
		sq.bind_int64(st, 3, bridge_hash)
		sq.bind_int64(st, 4, is_bridge ? 1 : 0)
		sq.bind_int64(st, 5, intern(db, strs, tool))
		sq.bind_int64(st, 6, intern(db, strs, op))
		sq.bind_int64(st, 7, is_err ? 1 : 0)
		sq.bind_int64(st, 8, intern(db, strs, err_sig))
		sq.bind_int64(st, 9, dur_ms)
		sq.bind_int64(st, 10, dur_rel ? 1 : 0)
		sq.bind_int64(st, 11, is_poll ? 1 : 0)
		sq.step(st)
	}

	pre_from, pre_to := LO_MERGE - LO_WIN, LO_MERGE
	post_from, post_to := LO_EXPOSE, LO_POST_END
	pre_ts := pre_from + 100
	post_ts := post_from + 100

	// Sources:
	// 1 = pi pre (worker, owner wait = 50_000 ms)
	// 2 = pi post (worker, owner wait = 20_000 ms) -> owner_time_ms_delta = -30_000 ms
	// 3 = claude default-acct post (worker, bridge duplicate of a pi post call)
	// 4 = claude OTHER-acct post (out-of-scope under ai-19 default-account scope!)
	add_src(db, 1, "pi", "", "worker", pre_ts, 50_000)
	add_src(db, 2, "pi", "", "worker", post_ts, 20_000)
	add_src(db, 3, "claude", "acct_default", "worker", post_ts, 0)
	add_src(db, 4, "claude", "acct_other", "worker", post_ts, 999_999)

	// ---- Populate Scenario 1: err:read:enoent (treated `read` 28/56 -> 14/56, control `edit` 14/56 -> 14/56, diff = -250) ----
	for i in 0 ..< 56 {
		is_e := i < 28
		add_call(db, &strs, 1, pre_ts + i64(i), "read", "read", is_e ? "read:enoent" : "", is_e, false, true, is_e ? 1000 : 100)
	}
	for i in 0 ..< 56 {
		is_e := i < 14
		add_call(db, &strs, 1, pre_ts + 100 + i64(i), "edit", "edit", is_e ? "edit:stale" : "", is_e, false, true, 100)
	}
	for i in 0 ..< 56 {
		is_e := i < 14
		// First call has a Claude bridge twin on source 3; dedup must NOT double-count it!
		add_call(db, &strs, 2, post_ts + i64(i), "read", "read", is_e ? "read:enoent" : "", is_e, false, true, is_e ? 1000 : 100, i == 0 ? 7777 : 0, i == 0)
	}
	add_call(db, &strs, 3, post_ts, "read", "read", "read:enoent", true, false, true, 1000, 7777, true) // bridge duplicate of pi call 0
	// Out-of-scope account noise (must be ignored by ai-19 scope!)
	for i in 0 ..< 20 {
		add_call(db, &strs, 4, post_ts + i64(i), "read", "read", "read:enoent", true, false, true, 5000)
	}
	for i in 0 ..< 56 {
		is_e := i < 14
		add_call(db, &strs, 2, post_ts + 100 + i64(i), "edit", "edit", is_e ? "edit:stale" : "", is_e, false, true, 100)
	}

	// Seed a live finding for err:read:enoent and measure with detector-matched scope (default claude + pi).
	S1 := lo_sha("1")
	id1, err1 := loop_fix_seed({
		title = "fix read enoent",
		target = {key = "err:read:enoent", filters = {role = "worker"}, tools = {"read"}},
		merged_sha = S1,
		merged_at = LO_MERGE,
		live_at = LO_EXPOSE,
		how = "deployed",
		installed_at = LO_INSTALL,
		loaded_at = LO_LOAD,
		exposed_at = LO_EXPOSE,
		runtime_id = "host1",
	})
	testing.expect_value(t, err1, "")
	f1 := lo_get(id1)
	ai19_scope := Memory_Scope{claude_account = "acct_default", allow_pi = true}

	// Guard checks on clock & future watermarks in DB reader.
	_, cerr := loop_outcome_measure_from_db(db, f1, pre_from, pre_to, post_from, post_to, 0, "host1", ai19_scope)
	testing.expect_value(t, cerr, "independent observation clock required")
	_, cerr = loop_outcome_measure_from_db(db, f1, pre_from, pre_to, post_from, post_to, post_to - 1, "host1", ai19_scope)
	testing.expect_value(t, cerr, "future watermark beyond observation clock")

	m1, merr1 := loop_outcome_measure_from_db(db, f1, pre_from, pre_to, post_from, post_to, LO_OBS_NOW, "host1", ai19_scope)
	testing.expect_value(t, merr1, "")
	testing.expect(t, m1.pre.hits == 28 && m1.pre.opportunities == 56)
	testing.expect(t, m1.post.hits == 14 && m1.post.opportunities == 56) // bridge twin & out-of-scope account excluded!
	testing.expect(t, m1.has_control && m1.control_pre.hits == 14 && m1.control_pre.opportunities == 56)
	testing.expect(t, m1.control_post.hits == 14 && m1.control_post.opportunities == 56)
	testing.expect(t, m1.has_diff && math.abs(m1.diff_per_1k - -250.0) < 1e-9)
	testing.expect_value(t, m1.recommended_verdict, "worked")
	// Agent wait (28*1000 -> 14*1000 = -14_000 ms) is strictly separate from owner wait (50_000 -> 20_000 = -30_000 ms)!
	testing.expect_value(t, m1.agent_wait_ms_delta, i64(-14_000))
	testing.expect_value(t, m1.owner_time_ms_delta, i64(-30_000))

	// Feed DB measurement directly into loop_fix_baseline + loop_fix_verdict!
	testing.expect_value(t, loop_fix_baseline(id1, lo_v(id1), m1.pre, "core", m1.control_pre, m1.has_control), "")
	testing.expect_value(t, loop_fix_verdict(id1, lo_v(id1), m1.recommended_verdict, m1.why, m1.post, "core", m1.evidence), "")
	f1 = lo_get(id1)
	testing.expect_value(t, loop_fix_status(f1), Fix_Status.Worked)
	testing.expect(t, math.abs(f1.attempts[0].outcome.verdicts[0].adjusted_delta_per_1k - -250.0) < 1e-9)
	testing.expect_value(t, f1.attempts[0].outcome.verdicts[0].agent_wait_ms_delta, i64(-14_000))
	testing.expect_value(t, f1.attempts[0].outcome.verdicts[0].owner_time_ms_delta, i64(-30_000))
	testing.expect_value(t, loop_findings_check(), "")

	// ---- Scenario 2: poll:bash:sleep regression (treated 10/20 -> 16/20, control bash:wait 5/20 -> 5/20, diff = +300) ----
	add_src(db, 5, "pi", "", "poll_role", pre_ts, 0)
	add_src(db, 6, "pi", "", "poll_role", post_ts, 0)
	for i in 0 ..< 20 {
		add_call(db, &strs, 5, pre_ts + i64(i), "bash", "bash:sleep", "", false, i < 10, true, 500)
		add_call(db, &strs, 5, pre_ts + 50 + i64(i), "bash", "bash:wait", "", false, i < 5, true, 500)
		add_call(db, &strs, 6, post_ts + i64(i), "bash", "bash:sleep", "", false, i < 16, true, 500)
		add_call(db, &strs, 6, post_ts + 50 + i64(i), "bash", "bash:wait", "", false, i < 5, true, 500)
	}
	S2 := lo_sha("2")
	id2, err2 := loop_fix_seed({
		title = "fix bash sleep poll",
		target = {key = "poll:bash:sleep", filters = {harness = "pi", role = "poll_role"}, tools = {"bash"}},
		merged_sha = S2,
		merged_at = LO_MERGE,
		live_at = LO_EXPOSE,
		how = "deployed",
		runtime_id = "host1",
	})
	testing.expect_value(t, err2, "")
	m2, merr2 := loop_outcome_measure_from_db(db, lo_get(id2), pre_from, pre_to, post_from, post_to, LO_OBS_NOW, "host1", ai19_scope)
	testing.expect_value(t, merr2, "")
	testing.expect(t, m2.pre.hits == 10 && m2.pre.opportunities == 20 && m2.post.hits == 16 && m2.post.opportunities == 20)
	testing.expect(t, m2.has_control && m2.control_pre.hits == 5 && m2.control_pre.opportunities == 20 && m2.control_post.hits == 5 && m2.control_post.opportunities == 20)
	testing.expect(t, m2.has_diff && math.abs(m2.diff_per_1k - 300.0) < 1e-9)
	testing.expect_value(t, m2.recommended_verdict, "regressed")
	testing.expect_value(t, loop_fix_baseline(id2, lo_v(id2), m2.pre, "core", m2.control_pre, m2.has_control), "")
	// Trying to claim "worked" on a DB-measured regression MUST be refused!
	testing.expect(t, loop_fix_verdict(id2, lo_v(id2), "worked", "", m2.post, "core", m2.evidence) != "")
	testing.expect_value(t, loop_fix_verdict(id2, lo_v(id2), m2.recommended_verdict, m2.why, m2.post, "core", m2.evidence), "")
	testing.expect_value(t, lo_status(id2), Fix_Status.Regressed)
	testing.expect_value(t, loop_findings_check(), "")

	// ---- Scenario 3: slow:bash:build genuine benefit (pre 30s -> post 10s, control bash:test flat 20s) ----
	add_src(db, 7, "pi", "", "slow_role", pre_ts, 0)
	add_src(db, 8, "pi", "", "slow_role", post_ts, 0)
	for i in 0 ..< 10 {
		add_call(db, &strs, 7, pre_ts + i64(i), "bash", "bash:build", "", false, false, true, 30_000)
		add_call(db, &strs, 7, pre_ts + 50 + i64(i), "bash", "bash:test", "", false, false, true, 20_000)
		add_call(db, &strs, 8, post_ts + i64(i), "bash", "bash:build", "", false, false, true, 10_000)
		add_call(db, &strs, 8, post_ts + 50 + i64(i), "bash", "bash:test", "", false, false, true, 20_000)
	}
	S3 := lo_sha("3")
	id3, err3 := loop_fix_seed({
		title = "speed up bash build",
		target = {key = "slow:bash:build", filters = {harness = "pi", role = "slow_role"}, tools = {"bash"}},
		merged_sha = S3,
		merged_at = LO_MERGE,
		live_at = LO_EXPOSE,
		how = "deployed",
		runtime_id = "host1",
	})
	testing.expect_value(t, err3, "")
	m3, merr3 := loop_outcome_measure_from_db(db, lo_get(id3), pre_from, pre_to, post_from, post_to, LO_OBS_NOW, "host1", ai19_scope)
	testing.expect_value(t, merr3, "")
	testing.expect(t, m3.pre.hits == 10 && m3.pre.opportunities == 10 && m3.post.hits == 0 && m3.post.opportunities == 10)
	testing.expect(t, m3.has_control && m3.control_pre.hits == 10 && m3.control_pre.opportunities == 10 && m3.control_post.hits == 10 && m3.control_post.opportunities == 10)
	testing.expect(t, m3.has_diff && math.abs(m3.diff_per_1k - -1000.0) < 1e-9)
	testing.expect_value(t, m3.recommended_verdict, "worked")
	testing.expect_value(t, m3.agent_wait_ms_delta, i64(-200_000))
	testing.expect_value(t, loop_fix_baseline(id3, lo_v(id3), m3.pre, "core", m3.control_pre, m3.has_control), "")
	testing.expect_value(t, loop_fix_verdict(id3, lo_v(id3), m3.recommended_verdict, m3.why, m3.post, "core", m3.evidence), "")
	testing.expect_value(t, lo_status(id3), Fix_Status.Worked)
	testing.expect_value(t, loop_findings_check(), "")

	// ---- Scenario 4: no control rows -> has_control == false, inconclusive only ----
	add_src(db, 9, "pi", "", "solo_role", pre_ts, 0)
	add_src(db, 10, "pi", "", "solo_role", post_ts, 0)
	for i in 0 ..< 10 {
		add_call(db, &strs, 9, pre_ts + i64(i), "read", "read", "read:solo", true, false, true, 100)
		add_call(db, &strs, 10, post_ts + i64(i), "read", "read", "", false, false, true, 100)
	}
	S4 := lo_sha("4")
	id4, err4 := loop_fix_seed({
		title = "solo no control",
		target = {key = "err:read:solo", filters = {role = "solo_role"}, tools = {"read"}},
		merged_sha = S4,
		merged_at = LO_MERGE,
		live_at = LO_EXPOSE,
		how = "deployed",
		runtime_id = "host1",
	})
	testing.expect_value(t, err4, "")
	m4, merr4 := loop_outcome_measure_from_db(db, lo_get(id4), pre_from, pre_to, post_from, post_to, LO_OBS_NOW, "host1", ai19_scope)
	testing.expect_value(t, merr4, "")
	testing.expect(t, !m4.has_control && m4.control_pre == {} && m4.control_post == {})
	testing.expect_value(t, m4.recommended_verdict, "inconclusive")
	testing.expect_value(t, loop_fix_baseline(id4, lo_v(id4), m4.pre, "core", m4.control_pre, m4.has_control), "")
	testing.expect(t, loop_fix_verdict(id4, lo_v(id4), "worked", "", m4.post, "core", m4.evidence) != "")
	testing.expect_value(t, loop_fix_verdict(id4, lo_v(id4), m4.recommended_verdict, m4.why, m4.post, "core", m4.evidence), "")
	testing.expect_value(t, lo_status(id4), Fix_Status.Inconclusive)
	testing.expect_value(t, loop_findings_check(), "")

	// ---- Scenario 5: DB-backed placebo (treated 28/56 -> 14/56, control 14/56 -> 0/56, diff = 0) ----
	add_src(db, 11, "pi", "", "placebo_role", pre_ts, 0)
	add_src(db, 12, "pi", "", "placebo_role", post_ts, 0)
	for i in 0 ..< 56 {
		add_call(db, &strs, 11, pre_ts + i64(i), "read", "read", i < 28 ? "read:placebo" : "", i < 28, false, true, 100)
		add_call(db, &strs, 11, pre_ts + 100 + i64(i), "edit", "edit", i < 14 ? "edit:ctrl" : "", i < 14, false, true, 100)
		add_call(db, &strs, 12, post_ts + i64(i), "read", "read", i < 14 ? "read:placebo" : "", i < 14, false, true, 100)
		add_call(db, &strs, 12, post_ts + 100 + i64(i), "edit", "edit", "", false, false, true, 100)
	}
	S5 := lo_sha("5")
	id5, err5 := loop_fix_seed({
		title = "db placebo check",
		target = {key = "err:read:placebo", filters = {role = "placebo_role"}, tools = {"read"}},
		merged_sha = S5,
		merged_at = LO_MERGE,
		live_at = LO_EXPOSE,
		how = "deployed",
		runtime_id = "host1",
	})
	testing.expect_value(t, err5, "")
	m5, merr5 := loop_outcome_measure_from_db(db, lo_get(id5), pre_from, pre_to, post_from, post_to, LO_OBS_NOW, "host1", ai19_scope)
	testing.expect_value(t, merr5, "")
	testing.expect(t, m5.has_control && m5.has_diff && math.abs(m5.diff_per_1k) < 1e-9)
	testing.expect_value(t, m5.recommended_verdict, "didnt_help")
	testing.expect_value(t, loop_fix_baseline(id5, lo_v(id5), m5.pre, "core", m5.control_pre, m5.has_control), "")
	testing.expect_value(t, loop_fix_verdict(id5, lo_v(id5), "worked", "invalid placebo", m5.post, "core", m5.evidence), "claimed worked without control-adjusted improvement")
	testing.expect_value(t, loop_fix_verdict(id5, lo_v(id5), m5.recommended_verdict, m5.why, m5.post, "core", m5.evidence), "")
	testing.expect_value(t, lo_status(id5), Fix_Status.Didnt_Help)
	testing.expect_value(t, loop_findings_check(), "")
}
