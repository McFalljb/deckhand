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
	testing.expect(t, m3.pre.hits == 0 && m3.pre.opportunities == 10 && math.abs(m3.pre.log_ms_mean - math.ln(30_050.0)) < 1e-9)
	testing.expect(t, m3.post.hits == 0 && m3.post.opportunities == 10 && math.abs(m3.post.log_ms_mean - math.ln(10_050.0)) < 1e-9)
	testing.expect(t, m3.has_control && m3.control_pre.hits == 0 && m3.control_pre.opportunities == 10 && m3.control_pre.log_ms_mean == 0)
	testing.expect(t, m3.control_post.hits == 0 && m3.control_post.opportunities == 10 && math.abs(m3.control_post.log_ms_mean) < 1e-9)
	want_s3_diff := 1000.0 * (math.ln(10_050.0) - math.ln(30_050.0))
	testing.expect(t, m3.has_diff && math.abs(m3.diff_per_1k - want_s3_diff) < 1e-6)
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

// 4. R1 math, boundary, symmetry, pre-bound, and allocator-ownership tests (Findings 6, 8, 11, 12, 13).
@(test)
loop_outcome_r1_math_and_symmetry :: proc(t: ^testing.T) {
	lo_setup_store(t)
	M := lo_sha("a")
	base := lo_base_input(M, "err:r1:math")

	// Finding 6: i128 cross-multiplication prevents i64 overflow on large counts (2e9/4e9 -> 3e9/4e9).
	{
		big_reg := base
		big_reg.pre.hits = 2_000_000_000; big_reg.pre.opportunities = 4_000_000_000
		big_reg.post.hits = 3_000_000_000; big_reg.post.opportunities = 4_000_000_000
		big_reg.control_pre.hits = 10; big_reg.control_pre.opportunities = 20
		big_reg.control_post.hits = 10; big_reg.control_post.opportunities = 20
		ev := loop_outcome_evaluate(big_reg)
		testing.expect(t, ev.valid_for_definitive && math.abs(ev.diff_per_1k - 250.0) < 1e-6)
		testing.expect_value(t, ev.recommended_verdict, "regressed")

		big_win := big_reg
		big_win.pre.hits = 3_000_000_000; big_win.post.hits = 2_000_000_000
		ev_w := loop_outcome_evaluate(big_win)
		testing.expect(t, ev_w.valid_for_definitive && math.abs(ev_w.diff_per_1k - -250.0) < 1e-6)
		testing.expect_value(t, ev_w.recommended_verdict, "worked")
	}

	// Finding 11: Exact ±10.0/1k rational boundary without IEEE 754 drift (3/100 -> 2/100 and 2/100 -> 3/100).
	{
		exact_win := base
		exact_win.pre.hits = 3; exact_win.pre.opportunities = 100
		exact_win.post.hits = 2; exact_win.post.opportunities = 100
		exact_win.control_pre.hits = 0; exact_win.control_pre.opportunities = 100
		exact_win.control_post.hits = 0; exact_win.control_post.opportunities = 100
		testing.expect_value(t, loop_outcome_evaluate(exact_win).recommended_verdict, "worked")

		exact_reg := exact_win
		exact_reg.pre.hits = 2; exact_reg.post.hits = 3
		testing.expect_value(t, loop_outcome_evaluate(exact_reg).recommended_verdict, "regressed")

		// Just inside ±10/1k: 3/101 -> 2/101 (-9.90099/1k) and 2/101 -> 3/101 (+9.90099/1k) -> didnt_help.
		near_win := exact_win
		near_win.pre.opportunities = 101; near_win.post.opportunities = 101
		near_win.control_pre.opportunities = 101; near_win.control_post.opportunities = 101
		testing.expect_value(t, loop_outcome_evaluate(near_win).recommended_verdict, "didnt_help")

		near_reg := near_win
		near_reg.pre.hits = 2; near_reg.post.hits = 3
		testing.expect_value(t, loop_outcome_evaluate(near_reg).recommended_verdict, "didnt_help")
	}

	// Finding 12: Strict didnt_help vs regressed symmetry (claiming didnt_help on regression MUST fail).
	{
		reg := base
		reg.pre.hits = 28; reg.post.hits = 42
		reg.control_pre.hits = 14; reg.control_post.hits = 14
		ev, ref := loop_outcome_check_verdict(reg, "didnt_help")
		testing.expect_value(t, ev.recommended_verdict, "regressed")
		testing.expectf(t, ref != "", "claiming didnt_help on clear regression must be refused")

		S := lo_sha("f")
		id := lo_measuring_finding(t, "err:r1:reg_sym", S, 28, 56, 14, 56)
		post := Fix_Window{from = LO_EXPOSE, to = LO_POST_END, hits = 42, opportunities = 56}
		ev_in := Fix_Verdict_Evidence{
			control_post = {from = LO_EXPOSE, to = LO_POST_END, hits = 14, opportunities = 56},
			has_control = true,
			evidence_commit = S,
			evidence_target = "err:r1:reg_sym",
			runtime_id = "host1",
		}
		testing.expect(t, loop_fix_verdict(id, lo_v(id), "didnt_help", "trying to downgrade regression", post, "core", ev_in) != "")
		testing.expect_value(t, lo_status(id), Fix_Status.Measuring)
		testing.expect_value(t, loop_findings_check(), "")
	}

	// Finding 8: merged_at == 0 pre.to bounding in loop_outcome_evaluate.
	{
		seed_in := base
		seed_in.merged_at = 0
		seed_in.live.verified = true
		seed_in.live.installed_at = LO_INSTALL
		seed_in.live.loaded_at = LO_LOAD
		seed_in.live.exposed_at = LO_EXPOSE
		seed_in.live.at = LO_EXPOSE
		seed_in.pre.to = LO_INSTALL + 1
		seed_in.control_pre.to = LO_INSTALL + 1
		ev_bad := loop_outcome_evaluate(seed_in)
		testing.expect(t, !ev_bad.valid_for_definitive && ev_bad.recommended_verdict == "inconclusive")

		seed_in.pre.to = LO_INSTALL
		seed_in.control_pre.to = LO_INSTALL
		ev_ok := loop_outcome_evaluate(seed_in)
		testing.expect(t, ev_ok.valid_for_definitive && ev_ok.recommended_verdict == "worked")

		// Unverified sighting with merged_at == 0 has no clean pre window.
		seed_unv := seed_in
		seed_unv.live.verified = false
		ev_unv := loop_outcome_evaluate(seed_unv)
		testing.expect(t, !ev_unv.valid_for_definitive && ev_unv.recommended_verdict == "inconclusive")
	}

	// Finding 13: Non-temp context.allocator ownership (freeing ev.refusal_reason & refusal independently, and err).
	{
		bad := base
		bad.has_control = false
		bad.control_pre = {}
		bad.control_post = {}
		ev, refusal := loop_outcome_check_verdict(bad, "worked", context.allocator)
		testing.expect(t, refusal != "" && ev.refusal_reason != "")
		delete(ev.recommended_verdict, context.allocator)
		delete(ev.why, context.allocator)
		delete(ev.refusal_reason, context.allocator)
		delete(refusal, context.allocator)

		// Early error returns from loop_outcome_measure_from_db must also be heap-owned in allocator.
		_, err_nil := loop_outcome_measure_from_db(nil, {}, 0, 10, 20, 30, 40, "host1", nil, context.allocator)
		testing.expect(t, err_nil != "")
		delete(err_nil, context.allocator)
	}
}

// 5. R1 DB measurement edge cases (Findings 1, 2, 3, 4, 5, 10, 14) using real read-only SQLite handles.
@(test)
loop_outcome_r1_db_edge_cases :: proc(t: ^testing.T) {
	lo_setup_store(t)
	db_dir := tk_dir(t, "loopor1")
	db_path := fmt.tprintf("%s/memory-index.db", db_dir)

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
	add_src :: proc(db: ^sq.DB, sid: i64, harness, account, role, project: string, date_ts, user_wait_ms: i64) {
		path := fmt.tprintf("/t/%d.jsonl", sid)
		st, _ := sq.prepare_any(db, `INSERT INTO sources(path, source_id, kind, harness, account_id, account_label, project_path,
			canonical_project, project_root, session_id, parent_session_id, is_subagent, tool_calls_ver, title, mtime_ns, size, updated_at)
			VALUES (?1, ?2, 'transcript', ?3, ?4, '', ?5, ?5, ?5, ?6, '', 0, 3, 't', 1, 1, 1)`)
		sq.bind_text(st, 1, path)
		sq.bind_int64(st, 2, sid)
		sq.bind_text(st, 3, harness)
		sq.bind_text(st, 4, account)
		sq.bind_text(st, 5, project)
		sq.bind_text(st, 6, fmt.tprintf("sess_%d", sid))
		sq.step(st)
		sq.finalize(st)

		ss, _ := sq.prepare_any(db, `INSERT INTO session_stats(source_path, session_id, harness, account_id, project_root, date_ts, user_wait_ms, agent_role)
			VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)`)
		sq.bind_text(ss, 1, path)
		sq.bind_text(ss, 2, fmt.tprintf("sess_%d", sid))
		sq.bind_text(ss, 3, harness)
		sq.bind_text(ss, 4, account)
		sq.bind_text(ss, 5, project)
		sq.bind_int64(ss, 6, date_ts)
		sq.bind_int64(ss, 7, user_wait_ms)
		sq.bind_text(ss, 8, role)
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
	recheck_from, recheck_to := LO_POST_END, LO_RECHECK_END
	pre_ts := pre_from + 100
	post_ts := post_from + 100
	recheck_ts := recheck_from + 100

	// Populate via read-write handle, then close and reopen with sq.open_readonly_wal!
	{
		wdb, oerr := memory_open_db(db_path)
		if !testing.expectf(t, oerr == "" && wdb != nil, "memory_open_db: %s", oerr) do return
		defer sq.close(wdb)
		strs := make(map[string]i64, 64, context.temp_allocator)

		// (A) Bridge mirror user_wait_ms dedup + project-scoped bridge dedup + bad durations:
		// Project /projA: Pi pre (user_wait=50_000), Pi post (user_wait=20_000), Claude mirror post (user_wait=77_000, mirrored bridge call)
		// Project /projB: Pi post with bridge_hash=8888, Claude post in /projA with bridge_hash=8888 (out-of-project Pi twin MUST NOT suppress /projA Claude!)
		add_src(wdb, 1, "pi", "", "mirror_role", "/projA", pre_ts, 50_000)
		add_src(wdb, 2, "pi", "", "mirror_role", "/projA", post_ts, 20_000)
		add_src(wdb, 3, "claude", "acct_default", "mirror_role", "/projA", post_ts, 77_000)
		add_src(wdb, 4, "pi", "", "mirror_role", "/projB", post_ts, 99_000)
		add_src(wdb, 5, "claude", "acct_default", "mirror_role", "/projA", post_ts, 5_000)

		for i in 0 ..< 10 {
			add_call(wdb, &strs, 1, pre_ts + i64(i), "read", "read", i < 6 ? "read:mir" : "", i < 6, false, true, i < 6 ? 1000 : 100)
			add_call(wdb, &strs, 1, pre_ts + 50 + i64(i), "edit", "edit", i < 3 ? "edit:c" : "", i < 3, false, true, 100)
			// Pi post: call 0 has bridge twin 7777 on Claude source 3
			add_call(wdb, &strs, 2, post_ts + i64(i), "read", "read", i < 2 ? "read:mir" : "", i < 2, false, true, i < 2 ? 1000 : 100, i == 0 ? 7777 : 0, i == 0)
			add_call(wdb, &strs, 2, post_ts + 50 + i64(i), "edit", "edit", i < 3 ? "edit:c" : "", i < 3, false, true, 100)
		}
		// Claude mirror session 3: its bridge call matches Pi source 2 in /projA -> both call and session user_wait_ms (77_000) must be excluded!
		add_call(wdb, &strs, 3, post_ts, "read", "read", "read:mir", true, false, true, 1000, 7777, true)
		// Out-of-project Pi twin in /projB (hash 8888) vs in-project Claude session 5 in /projA (hash 8888): NOT suppressed under /projA scope!
		add_call(wdb, &strs, 4, post_ts, "read", "read", "read:mir", true, false, true, 1000, 8888, true)
		add_call(wdb, &strs, 5, post_ts + 20, "read", "read", "read:mir", true, false, true, 1000, 8888, true)
		// Unreliable, negative, and over-cap durations on treated hits must NOT pollute agent_wait_ms_delta.
		add_call(wdb, &strs, 2, post_ts + 30, "read", "read", "read:mir", true, false, false, 999_999)
		add_call(wdb, &strs, 2, post_ts + 31, "read", "read", "read:mir", true, false, true, -5)
		add_call(wdb, &strs, 2, post_ts + 32, "read", "read", "read:mir", true, false, true, TOOL_CALL_MAX_RELIABLE_DURATION_MS + 1)

		// (B) .Poll with mixed non-shell tools (`read`/`edit`): must NOT pollute control when target.tools = {"bash"}.
		add_src(wdb, 10, "pi", "", "poll_mix", "/projA", pre_ts, 0)
		add_src(wdb, 11, "pi", "", "poll_mix", "/projA", post_ts, 0)
		for i in 0 ..< 10 {
			add_call(wdb, &strs, 10, pre_ts + i64(i), "bash", "bash:sleep", "", false, i < 6, true, 100)
			add_call(wdb, &strs, 10, pre_ts + 20 + i64(i), "bash", "bash:wait", "", false, i < 2, true, 100)
			add_call(wdb, &strs, 11, post_ts + i64(i), "bash", "bash:sleep", "", false, i < 2, true, 100)
			add_call(wdb, &strs, 11, post_ts + 20 + i64(i), "bash", "bash:wait", "", false, i < 2, true, 100)
		}
		for i in 0 ..< 50 {
			add_call(wdb, &strs, 10, pre_ts + 100 + i64(i), "read", "read:file", "", false, false, true, 10)
			add_call(wdb, &strs, 11, post_ts + 100 + i64(i), "edit", "edit:file", "", false, false, true, 10)
		}

		// (C) .Err empty target.tools with 0 pre errors + 10 post errors on `read`.
		add_src(wdb, 12, "pi", "", "err_empty_tools", "/projA", pre_ts, 0)
		add_src(wdb, 13, "pi", "", "err_empty_tools", "/projA", post_ts, 0)
		for i in 0 ..< 50 {
			add_call(wdb, &strs, 12, pre_ts + i64(i), "read", "read", "", false, false, true, 10)
			add_call(wdb, &strs, 12, pre_ts + 100 + i64(i), "edit", "edit", "", false, false, true, 10)
			add_call(wdb, &strs, 13, post_ts + i64(i), "read", "read", i < 10 ? "read:late_boom" : "", i < 10, false, true, 10)
			add_call(wdb, &strs, 13, post_ts + 100 + i64(i), "edit", "edit", "", false, false, true, 10)
		}

		// (D) .Slow sub-scenarios (isolated by role) under fixed-effects log-latency DiD:
		// D1: constant-baseline speedup ([30_000]*10 -> [5_000]*10, control [20_000]*10 -> [20_000]*10) -> worked
		// D2: constant-baseline 10x regression ([30_000]*10 -> [300_000]*10, control flat) -> regressed
		// D3: 1 ms downward jitter ([20_000]*10 -> [19_999]*5 + [20_000]*5) -> didnt_help
		// D4: 1 ms upward jitter ([20_000]*10 -> [20_001]*10) -> didnt_help
		// D5: control op-mix shift (bash:git 100ms 5->15, bash:test 20_000ms 5->5, plus unpaired bash:only_post 25_000ms 0->8) -> 0/1k control drift, control_post.opportunities == 20
		// D6: proportional placebo global slowdown (treated 5s->20s, control 5s->20s) -> 0/1k didnt_help
		// D7: proportional placebo global speedup (treated 20s->5s, control 20s->5s) -> 0/1k didnt_help
		add_src(wdb, 20, "pi", "", "slow_speedup", "/projA", pre_ts, 0)
		add_src(wdb, 21, "pi", "", "slow_speedup", "/projA", post_ts, 0)
		add_src(wdb, 22, "pi", "", "slow_regress", "/projA", pre_ts, 0)
		add_src(wdb, 23, "pi", "", "slow_regress", "/projA", post_ts, 0)
		add_src(wdb, 24, "pi", "", "slow_jit_dn", "/projA", pre_ts, 0)
		add_src(wdb, 25, "pi", "", "slow_jit_dn", "/projA", post_ts, 0)
		add_src(wdb, 26, "pi", "", "slow_jit_up", "/projA", pre_ts, 0)
		add_src(wdb, 27, "pi", "", "slow_jit_up", "/projA", post_ts, 0)
		add_src(wdb, 28, "pi", "", "slow_mix", "/projA", pre_ts, 0)
		add_src(wdb, 29, "pi", "", "slow_mix", "/projA", post_ts, 0)
		add_src(wdb, 30, "pi", "", "slow_pl_slow", "/projA", pre_ts, 0)
		add_src(wdb, 31, "pi", "", "slow_pl_slow", "/projA", post_ts, 0)
		add_src(wdb, 32, "pi", "", "slow_pl_fast", "/projA", pre_ts, 0)
		add_src(wdb, 33, "pi", "", "slow_pl_fast", "/projA", post_ts, 0)

		for i in 0 ..< 10 {
			add_call(wdb, &strs, 20, pre_ts + i64(i), "bash", "bash:build", "", false, false, true, 30_000)
			add_call(wdb, &strs, 20, pre_ts + 50 + i64(i), "bash", "bash:test", "", false, false, true, 20_000)
			add_call(wdb, &strs, 21, post_ts + i64(i), "bash", "bash:build", "", false, false, true, 5_000)
			add_call(wdb, &strs, 21, post_ts + 50 + i64(i), "bash", "bash:test", "", false, false, true, 20_000)

			add_call(wdb, &strs, 22, pre_ts + i64(i), "bash", "bash:build", "", false, false, true, 30_000)
			add_call(wdb, &strs, 22, pre_ts + 50 + i64(i), "bash", "bash:test", "", false, false, true, 20_000)
			add_call(wdb, &strs, 23, post_ts + i64(i), "bash", "bash:build", "", false, false, true, 300_000)
			add_call(wdb, &strs, 23, post_ts + 50 + i64(i), "bash", "bash:test", "", false, false, true, 20_000)
			// Unreliable / negative / over-cap durations must be ignored in .Slow.
			if i == 0 {
				add_call(wdb, &strs, 23, post_ts + 90, "bash", "bash:build", "", false, false, false, 1)
				add_call(wdb, &strs, 23, post_ts + 91, "bash", "bash:build", "", false, false, true, -10)
				add_call(wdb, &strs, 23, post_ts + 92, "bash", "bash:build", "", false, false, true, TOOL_CALL_MAX_RELIABLE_DURATION_MS + 1)
			}

			add_call(wdb, &strs, 24, pre_ts + i64(i), "bash", "bash:build", "", false, false, true, 20_000)
			add_call(wdb, &strs, 24, pre_ts + 50 + i64(i), "bash", "bash:test", "", false, false, true, 20_000)
			add_call(wdb, &strs, 25, post_ts + i64(i), "bash", "bash:build", "", false, false, true, i < 5 ? 19_999 : 20_000)
			add_call(wdb, &strs, 25, post_ts + 50 + i64(i), "bash", "bash:test", "", false, false, true, 20_000)

			add_call(wdb, &strs, 26, pre_ts + i64(i), "bash", "bash:build", "", false, false, true, 20_000)
			add_call(wdb, &strs, 26, pre_ts + 50 + i64(i), "bash", "bash:test", "", false, false, true, 20_000)
			add_call(wdb, &strs, 27, post_ts + i64(i), "bash", "bash:build", "", false, false, true, 20_001)
			add_call(wdb, &strs, 27, post_ts + 50 + i64(i), "bash", "bash:test", "", false, false, true, 20_000)

			add_call(wdb, &strs, 28, pre_ts + i64(i), "bash", "bash:build", "", false, false, true, 20_000)
			add_call(wdb, &strs, 29, post_ts + i64(i), "bash", "bash:build", "", false, false, true, 20_000)

			add_call(wdb, &strs, 30, pre_ts + i64(i), "bash", "bash:build", "", false, false, true, 5_000)
			add_call(wdb, &strs, 30, pre_ts + 50 + i64(i), "bash", "bash:test", "", false, false, true, 5_000)
			add_call(wdb, &strs, 31, post_ts + i64(i), "bash", "bash:build", "", false, false, true, 20_000)
			add_call(wdb, &strs, 31, post_ts + 50 + i64(i), "bash", "bash:test", "", false, false, true, 20_000)

			add_call(wdb, &strs, 32, pre_ts + i64(i), "bash", "bash:build", "", false, false, true, 20_000)
			add_call(wdb, &strs, 32, pre_ts + 50 + i64(i), "bash", "bash:test", "", false, false, true, 20_000)
			add_call(wdb, &strs, 33, post_ts + i64(i), "bash", "bash:build", "", false, false, true, 5_000)
			add_call(wdb, &strs, 33, post_ts + 50 + i64(i), "bash", "bash:test", "", false, false, true, 5_000)
		}
		// Control op-mix shift in slow_mix (28/29): bash:git 100ms 5->15, bash:test 20_000ms 5->5, unpaired bash:only_post 25_000ms 0->8.
		for i in 0 ..< 5 {
			add_call(wdb, &strs, 28, pre_ts + 50 + i64(i), "bash", "bash:git", "", false, false, true, 100)
			add_call(wdb, &strs, 28, pre_ts + 70 + i64(i), "bash", "bash:test", "", false, false, true, 20_000)
			add_call(wdb, &strs, 29, post_ts + 70 + i64(i), "bash", "bash:test", "", false, false, true, 20_000)
		}
		for i in 0 ..< 15 {
			add_call(wdb, &strs, 29, post_ts + 50 + i64(i), "bash", "bash:git", "", false, false, true, 100)
		}
		for i in 0 ..< 8 {
			add_call(wdb, &strs, 29, post_ts + 90 + i64(i), "bash", "bash:only_post", "", false, false, true, 25_000)
		}

		// (E) Recheck when baseline was frozen WITHOUT control, then post/recheck gains control rows (Finding 10).
		add_src(wdb, 40, "pi", "", "recheck_noctrl", "/projA", pre_ts, 0)
		add_src(wdb, 41, "pi", "", "recheck_noctrl", "/projA", post_ts, 0)
		add_src(wdb, 42, "pi", "", "recheck_noctrl", "/projA", recheck_ts, 0)
		for i in 0 ..< 10 {
			add_call(wdb, &strs, 40, pre_ts + i64(i), "read", "read", "read:rc", true, false, true, 100)
			add_call(wdb, &strs, 41, post_ts + i64(i), "read", "read", "", false, false, true, 100)
			add_call(wdb, &strs, 41, post_ts + 50 + i64(i), "edit", "edit", "", false, false, true, 100) // c_post only (c_pre == 0!)
			add_call(wdb, &strs, 42, recheck_ts + i64(i), "read", "read", "", false, false, true, 100)
			add_call(wdb, &strs, 42, recheck_ts + 50 + i64(i), "edit", "edit", "", false, false, true, 100)
		}
	}

	// Open with a REAL read-only SQLite connection!
	ro_db, ro_err := sq.open_readonly_wal(db_path)
	if !testing.expectf(t, ro_err == "" && ro_db != nil, "open_readonly_wal: %s", ro_err) do return
	defer sq.close(ro_db)

	seed_live :: proc(t: ^testing.T, key, sha, role: string, tools: []string) -> string {
		id, err := loop_fix_seed({
			title = fmt.tprintf("r1 %s", key),
			target = {key = key, filters = {role = role}, tools = tools},
			merged_sha = sha,
			merged_at = LO_MERGE,
			live_at = LO_EXPOSE,
			how = "deployed",
			installed_at = LO_INSTALL,
			loaded_at = LO_LOAD,
			exposed_at = LO_EXPOSE,
			runtime_id = "host1",
		})
		testing.expectf(t, err == "", "seed %s: %s", key, err)
		return id
	}

	// Verify (A): Bridge mirror user_wait_ms dedup + project-scoped bridge dedup + bad-duration exclusion.
	{
		id := seed_live(t, "err:read:mir", lo_sha("1"), "mirror_role", {"read"})
		projA_scope := Memory_Scope{project_path = "/projA", claude_account = "acct_default", allow_pi = true}
		m, err := loop_outcome_measure_from_db(ro_db, lo_get(id), pre_from, pre_to, post_from, post_to, LO_OBS_NOW, "host1", projA_scope)
		testing.expect_value(t, err, "")
		// Owner wait: pre = 50_000 (src 1), post = 20_000 (src 2) + 5_000 (src 5, non-mirror in /projA) = 25_000 -> delta = -25_000!
		// Claude mirror src 3 (77_000) MUST be excluded; out-of-project src 4 (99_000) MUST be excluded!
		testing.expect_value(t, m.owner_time_ms_delta, i64(-25_000))
		// Treated post: 10 from Pi src 2 (2 hits) + 1 from Claude src 5 (1 hit, not suppressed by /projB Pi) + 3 bad-dur hits = 14 opps, 6 hits.
		// Agent wait: pre = 6*1000 = 6000; post = 2*1000 (Pi) + 1*1000 (Claude src 5) = 3000 (3 bad-dur hits excluded!) -> delta = -3000.
		testing.expect_value(t, m.post.opportunities, 14)
		testing.expect_value(t, m.post.hits, 6)
		testing.expect_value(t, m.agent_wait_ms_delta, i64(-3_000))

		// Verify non-temp context.allocator ownership on a successful measurement return (all strings uniquely owned).
		m_heap, err_heap := loop_outcome_measure_from_db(ro_db, lo_get(id), pre_from, pre_to, post_from, post_to, LO_OBS_NOW, "host1", projA_scope, context.allocator)
		testing.expect_value(t, err_heap, "")
		delete(m_heap.recommended_verdict, context.allocator)
		delete(m_heap.why, context.allocator)
		delete(m_heap.refusal_reason, context.allocator)
		delete(m_heap.evidence.evidence_commit, context.allocator)
		delete(m_heap.evidence.evidence_target, context.allocator)
		delete(m_heap.evidence.runtime_id, context.allocator)
	}

	// Verify (B): .Poll control excludes non-target tools (`read`/`edit`).
	{
		id := seed_live(t, "poll:bash:sleep", lo_sha("2"), "poll_mix", {"bash"})
		m, err := loop_outcome_measure_from_db(ro_db, lo_get(id), pre_from, pre_to, post_from, post_to, LO_OBS_NOW, "host1")
		testing.expect_value(t, err, "")
		testing.expect(t, m.pre.hits == 6 && m.pre.opportunities == 10 && m.post.hits == 2 && m.post.opportunities == 10)
		// Control MUST be ONLY the 10 bash:wait calls (not 60 with read/edit)!
		testing.expect(t, m.has_control && m.control_pre.hits == 2 && m.control_pre.opportunities == 10)
		testing.expect(t, m.control_post.hits == 2 && m.control_post.opportunities == 10)
		testing.expect_value(t, m.recommended_verdict, "worked")
	}

	// Verify (C): .Err with empty target.tools and 0 pre hits + 10 post hits infers treated_tools from BOTH pre & post!
	{
		id := seed_live(t, "err:read:late_boom", lo_sha("3"), "err_empty_tools", nil)
		m, err := loop_outcome_measure_from_db(ro_db, lo_get(id), pre_from, pre_to, post_from, post_to, LO_OBS_NOW, "host1")
		testing.expect_value(t, err, "")
		testing.expect(t, m.pre.hits == 0 && m.pre.opportunities == 50)
		testing.expect(t, m.post.hits == 10 && m.post.opportunities == 50)
		testing.expect(t, m.has_control && m.control_pre.hits == 0 && m.control_pre.opportunities == 50)
		testing.expect(t, m.control_post.hits == 0 && m.control_post.opportunities == 50)
		testing.expect(t, m.has_diff && math.abs(m.diff_per_1k - 200.0) < 1e-9)
		testing.expect_value(t, m.recommended_verdict, "regressed")
	}

	// Verify (D): All 7 .Slow cases (speedup, 10x regression, 1ms down/up jitter, control op-mix shift, proportional slow/fast placebos).
	Slow_Case :: struct {
		role, sha, want_verdict: string,
		want_diff:               f64,
		want_ctrl_post_opps:     int,
	}
	for sc in ([]Slow_Case{
		{"slow_speedup", lo_sha("4"), "worked",     1000.0 * (math.ln(5_050.0) - math.ln(30_050.0)),            10},
		{"slow_regress", lo_sha("5"), "regressed",  1000.0 * (math.ln(300_050.0) - math.ln(30_050.0)),          10},
		{"slow_jit_dn",  lo_sha("6"), "didnt_help", 500.0 * (math.ln(20_049.0) - math.ln(20_050.0)),            10},
		{"slow_jit_up",  lo_sha("7"), "didnt_help", 1000.0 * (math.ln(20_051.0) - math.ln(20_050.0)),           10},
		{"slow_mix",     lo_sha("8"), "didnt_help", 0.0,                                                         20},
		{"slow_pl_slow", lo_sha("9"), "didnt_help", 0.0,                                                         10},
		{"slow_pl_fast", lo_sha("a"), "didnt_help", 0.0,                                                         10},
	}) {
		id := seed_live(t, fmt.tprintf("slow:bash:build"), sc.sha, sc.role, {"bash"})
		m, err := loop_outcome_measure_from_db(ro_db, lo_get(id), pre_from, pre_to, post_from, post_to, LO_OBS_NOW, "host1")
		testing.expectf(t, err == "", "%s: %s", sc.role, err)
		testing.expectf(t, m.pre.hits == 0 && m.post.hits == 0 && m.control_pre.hits == 0 && m.control_post.hits == 0,
			"%s: slow windows must keep hits == 0", sc.role)
		testing.expectf(t, m.control_pre.opportunities == 10 && m.control_post.opportunities == sc.want_ctrl_post_opps,
			"%s: ctrl opps=%d->%d want 10->%d", sc.role, m.control_pre.opportunities, m.control_post.opportunities, sc.want_ctrl_post_opps)
		testing.expectf(t, m.has_control && m.has_diff && math.abs(m.diff_per_1k - sc.want_diff) < 1e-6,
			"%s: diff=%.6f want=%.6f (log_mean T %.4f->%.4f, C %.4f->%.4f)",
			sc.role, m.diff_per_1k, sc.want_diff, m.pre.log_ms_mean, m.post.log_ms_mean, m.control_pre.log_ms_mean, m.control_post.log_ms_mean)
		testing.expectf(t, m.recommended_verdict == sc.want_verdict, "%s: verdict=%q want=%q", sc.role, m.recommended_verdict, sc.want_verdict)
		// Dismiss so the next slow_case can open a finding on the same target key cleanly if needed.
		testing.expect_value(t, loop_fix_decide(id, lo_v(id), "untracked", "", "", 0, "core"), "")
	}

	// Verify (E): c_pre == 0 with c_post > 0 keeps has_control == false; recheck transitions cleanly to Inconclusive_Final.
	{
		id := seed_live(t, "err:read:rc", lo_sha("b"), "recheck_noctrl", {"read"})
		m1, err1 := loop_outcome_measure_from_db(ro_db, lo_get(id), pre_from, pre_to, post_from, post_to, LO_OBS_NOW, "host1")
		testing.expect_value(t, err1, "")
		testing.expect(t, !m1.has_control && m1.control_pre == {} && m1.control_post == {} && !m1.evidence.has_control && m1.evidence.control_post == {})
		testing.expect_value(t, m1.recommended_verdict, "inconclusive")
		testing.expect_value(t, loop_fix_baseline(id, lo_v(id), m1.pre, "core", m1.control_pre, m1.has_control), "")
		testing.expect_value(t, loop_fix_verdict(id, lo_v(id), m1.recommended_verdict, m1.why, m1.post, "core", m1.evidence), "")
		testing.expect_value(t, lo_status(id), Fix_Status.Inconclusive)

		// Recheck window where control rows exist in both post & recheck: since baseline was frozen WITHOUT control,
		// m2.has_control and m2.evidence.has_control MUST both stay false so loop_fix_verdict transitions cleanly to Inconclusive_Final!
		m2, err2 := loop_outcome_measure_from_db(ro_db, lo_get(id), pre_from, pre_to, recheck_from, recheck_to, LO_OBS_NOW, "host1")
		testing.expect_value(t, err2, "")
		testing.expect(t, !m2.has_control && m2.control_pre == {} && m2.control_post == {} && !m2.evidence.has_control && m2.evidence.control_post == {})
		testing.expect_value(t, m2.recommended_verdict, "inconclusive")
		testing.expect_value(t, loop_fix_verdict(id, lo_v(id), m2.recommended_verdict, m2.why, m2.post, "core", m2.evidence), "")
		testing.expect_value(t, lo_status(id), Fix_Status.Inconclusive_Final)
		testing.expect_value(t, loop_findings_check(), "")
	}

	// Verify (F): Schema-v10 session_stats (no agent_role), missing session_stats, and missing tool_calls table (Findings 3 & 14).
	{
		// F1: Schema-v10 session_stats (has source_path, date_ts, user_wait_ms; NO agent_role), read via sq.open_readonly.
		v10_path := fmt.tprintf("%s/v10.db", db_dir)
		{
			v10_w, v10_err := sq.open_readwrite(v10_path)
			testing.expect_value(t, v10_err, "")
			defer sq.close(v10_w)
			testing.expect_value(t, sq.exec(v10_w, `
				CREATE TABLE sources (path TEXT PRIMARY KEY, source_id INTEGER, kind TEXT, harness TEXT, account_id TEXT, project_path TEXT, canonical_project TEXT);
				CREATE TABLE tool_strings (id INTEGER PRIMARY KEY, val TEXT UNIQUE);
				CREATE TABLE tool_calls (id INTEGER PRIMARY KEY, source_id INTEGER, ts_ms INTEGER, call_id_hash INTEGER, is_bridge_id INTEGER, tool_id INTEGER, op_id INTEGER, is_error INTEGER, is_benign_err INTEGER, err_sig_id INTEGER, duration_ms INTEGER, dur_reliable INTEGER, is_polling INTEGER);
				CREATE TABLE session_stats (source_path TEXT PRIMARY KEY, date_ts INTEGER, user_wait_ms INTEGER);
				INSERT INTO sources VALUES ('/v10/1', 1, 'transcript', 'pi', '', '/p', '/p'), ('/v10/2', 2, 'transcript', 'pi', '', '/p', '/p');
				INSERT INTO session_stats VALUES ('/v10/1', 1797580900, 40000), ('/v10/2', 1800604900, 15000);
			`), "")
		}
		v10_db, v10_ro_err := sq.open_readonly(v10_path)
		testing.expect_value(t, v10_ro_err, "")
		defer sq.close(v10_db)
		f_norole := Finding{target = {key = "err:read:v10", tools = {"read"}}}
		mv10, err_v10 := loop_outcome_measure_from_db(v10_db, f_norole, pre_from, pre_to, post_from, post_to, LO_OBS_NOW, "host1")
		testing.expect_value(t, err_v10, "")
		testing.expect_value(t, mv10.owner_time_ms_delta, i64(-25_000))

		f_withrole := Finding{target = {key = "err:read:v10", filters = {role = "worker"}, tools = {"read"}}}
		_, err_v10_role := loop_outcome_measure_from_db(v10_db, f_withrole, pre_from, pre_to, post_from, post_to, LO_OBS_NOW, "host1", nil, context.allocator)
		testing.expect(t, err_v10_role != "")
		delete(err_v10_role, context.allocator)

		// F2: DB without session_stats at all -> role filter errors, no role succeeds with 0 owner delta.
		noss_path := fmt.tprintf("%s/noss.db", db_dir)
		noss_db, noss_err := sq.open_readwrite(noss_path)
		testing.expect_value(t, noss_err, "")
		defer sq.close(noss_db)
		testing.expect_value(t, sq.exec(noss_db, `
			CREATE TABLE sources (path TEXT PRIMARY KEY, source_id INTEGER, kind TEXT, harness TEXT, account_id TEXT, project_path TEXT, canonical_project TEXT);
			CREATE TABLE tool_strings (id INTEGER PRIMARY KEY, val TEXT UNIQUE);
			CREATE TABLE tool_calls (id INTEGER PRIMARY KEY, source_id INTEGER, ts_ms INTEGER, call_id_hash INTEGER, is_bridge_id INTEGER, tool_id INTEGER, op_id INTEGER, is_error INTEGER, is_benign_err INTEGER, err_sig_id INTEGER, duration_ms INTEGER, dur_reliable INTEGER, is_polling INTEGER);
		`), "")
		mnoss, err_noss := loop_outcome_measure_from_db(noss_db, f_norole, pre_from, pre_to, post_from, post_to, LO_OBS_NOW, "host1")
		testing.expect_value(t, err_noss, "")
		testing.expect_value(t, mnoss.owner_time_ms_delta, i64(0))
		_, err_noss_role := loop_outcome_measure_from_db(noss_db, f_withrole, pre_from, pre_to, post_from, post_to, LO_OBS_NOW, "host1")
		testing.expect(t, err_noss_role != "")

		// F3: DB missing tool_calls table -> explicit error.
		notc_path := fmt.tprintf("%s/notc.db", db_dir)
		notc_db, notc_err := sq.open_readwrite(notc_path)
		testing.expect_value(t, notc_err, "")
		defer sq.close(notc_db)
		_, err_notc := loop_outcome_measure_from_db(notc_db, f_norole, pre_from, pre_to, post_from, post_to, LO_OBS_NOW, "host1", nil, context.allocator)
		testing.expect(t, err_notc != "")
		delete(err_notc, context.allocator)
	}
}

// 6. R2 Simplifier pivot: .Slow fixed-effects log-latency DiD (non-saturation, 40%-tail, full two-window
// recheck matrix) and universal frozen-baseline reconciliation across all classes.
@(test)
loop_outcome_r2_slow_recheck_and_frozen_reconciliation :: proc(t: ^testing.T) {
	lo_setup_store(t)
	db_dir := tk_dir(t, "loopor2")
	db_path := fmt.tprintf("%s/memory-index.db", db_dir)

	wdb, oerr := memory_open_db(db_path)
	if !testing.expectf(t, oerr == "" && wdb != nil, "memory_open_db: %s", oerr) do return
	defer sq.close(wdb)

	strs := make(map[string]i64, 64, context.temp_allocator)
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
	add_src :: proc(db: ^sq.DB, sid: i64, role: string, date_ts: i64) {
		path := fmt.tprintf("/r2/%d.jsonl", sid)
		st, _ := sq.prepare_any(db, `INSERT INTO sources(path, source_id, kind, harness, account_id, account_label, project_path,
			canonical_project, project_root, session_id, parent_session_id, is_subagent, tool_calls_ver, title, mtime_ns, size, updated_at)
			VALUES (?1, ?2, 'transcript', 'pi', '', '', '/p', '/p', '/p', ?3, '', 0, 3, 't', 1, 1, 1)`)
		sq.bind_text(st, 1, path)
		sq.bind_int64(st, 2, sid)
		sq.bind_text(st, 3, fmt.tprintf("r2_%d", sid))
		sq.step(st)
		sq.finalize(st)

		ss, _ := sq.prepare_any(db, `INSERT INTO session_stats(source_path, session_id, harness, account_id, project_root, date_ts, user_wait_ms, agent_role)
			VALUES (?1, ?2, 'pi', '', '/p', ?3, 0, ?4)`)
		sq.bind_text(ss, 1, path)
		sq.bind_text(ss, 2, fmt.tprintf("r2_%d", sid))
		sq.bind_int64(ss, 3, date_ts)
		sq.bind_text(ss, 4, role)
		sq.step(ss)
		sq.finalize(ss)
	}
	add_call :: proc(db: ^sq.DB, strs: ^map[string]i64, sid, ts_s: i64, tool, op, err_sig: string, is_err: bool, dur_ms: i64) {
		st, _ := sq.prepare_any(db, `INSERT INTO tool_calls(source_id, ts_ms, call_id_hash, is_bridge_id, tool_id, op_id,
			is_error, is_benign_err, err_sig_id, duration_ms, dur_reliable, is_polling) VALUES (?1, ?2, 0, 0, ?3, ?4, ?5, 0, ?6, ?7, 1, 0)`)
		defer sq.finalize(st)
		sq.bind_int64(st, 1, sid)
		sq.bind_int64(st, 2, ts_s * 1000)
		sq.bind_int64(st, 3, intern(db, strs, tool))
		sq.bind_int64(st, 4, intern(db, strs, op))
		sq.bind_int64(st, 5, is_err ? 1 : 0)
		sq.bind_int64(st, 6, intern(db, strs, err_sig))
		sq.bind_int64(st, 7, dur_ms)
		sq.step(st)
	}
	seed_live :: proc(t: ^testing.T, key, sha, role: string, tools: []string) -> string {
		id, err := loop_fix_seed({
			title = fmt.tprintf("r2 %s %s", role, key),
			target = {key = key, filters = {role = role}, tools = tools},
			merged_sha = sha,
			merged_at = LO_MERGE,
			live_at = LO_EXPOSE,
			how = "deployed",
			installed_at = LO_INSTALL,
			loaded_at = LO_LOAD,
			exposed_at = LO_EXPOSE,
			runtime_id = "host1",
		})
		testing.expectf(t, err == "", "seed %s: %s", role, err)
		return id
	}

	pre_from, pre_to := LO_MERGE - LO_WIN, LO_MERGE
	post1_from, post1_to := LO_EXPOSE, LO_POST_END
	post2_from, post2_to := LO_POST_END, LO_RECHECK_END
	pre_ts := pre_from + 100
	post1_ts := post1_from + 100
	post2_ts := post2_from + 100

	// 1. .Slow 40%-tail improvement: [10s]*6 + [60s]*4 -> [10s]*10, control flat [20s]*10 -> [20s]*10 => worked.
	{
		add_src(wdb, 1, "r2_tail", pre_ts)
		add_src(wdb, 2, "r2_tail", post1_ts)
		for i in 0 ..< 10 {
			add_call(wdb, &strs, 1, pre_ts + i64(i), "bash", "bash:build", "", false, i < 6 ? 10_000 : 60_000)
			add_call(wdb, &strs, 1, pre_ts + 50 + i64(i), "bash", "bash:test", "", false, 20_000)
			add_call(wdb, &strs, 2, post1_ts + i64(i), "bash", "bash:build", "", false, 10_000)
			add_call(wdb, &strs, 2, post1_ts + 50 + i64(i), "bash", "bash:test", "", false, 20_000)
		}
		id := seed_live(t, "slow:bash:build", lo_sha("1"), "r2_tail", {"bash"})
		m, err := loop_outcome_measure_from_db(wdb, lo_get(id), pre_from, pre_to, post1_from, post1_to, LO_OBS_NOW, "host1")
		testing.expect_value(t, err, "")
		testing.expect_value(t, m.recommended_verdict, "worked")
		testing.expect(t, m.has_diff && m.diff_per_1k < -500.0)
		testing.expect_value(t, loop_fix_baseline(id, lo_v(id), m.pre, "core", m.control_pre, m.has_control), "")
		testing.expect_value(t, loop_fix_verdict(id, lo_v(id), m.recommended_verdict, m.why, m.post, "core", m.evidence), "")
		testing.expect_value(t, lo_status(id), Fix_Status.Worked)
	}

	// 2. .Slow non-saturation: treated 30s -> 300s (10x regression) behind mild control drift 20s -> 24s (+20%) => regressed!
	{
		add_src(wdb, 3, "r2_nonsat", pre_ts)
		add_src(wdb, 4, "r2_nonsat", post1_ts)
		for i in 0 ..< 10 {
			add_call(wdb, &strs, 3, pre_ts + i64(i), "bash", "bash:build", "", false, 30_000)
			add_call(wdb, &strs, 3, pre_ts + 50 + i64(i), "bash", "bash:test", "", false, 20_000)
			add_call(wdb, &strs, 4, post1_ts + i64(i), "bash", "bash:build", "", false, 300_000)
			add_call(wdb, &strs, 4, post1_ts + 50 + i64(i), "bash", "bash:test", "", false, 24_000)
		}
		id := seed_live(t, "slow:bash:build", lo_sha("2"), "r2_nonsat", {"bash"})
		m, err := loop_outcome_measure_from_db(wdb, lo_get(id), pre_from, pre_to, post1_from, post1_to, LO_OBS_NOW, "host1")
		testing.expect_value(t, err, "")
		testing.expect_value(t, m.recommended_verdict, "regressed")
		testing.expect(t, m.has_diff && m.diff_per_1k > 2000.0)
		testing.expect_value(t, loop_fix_baseline(id, lo_v(id), m.pre, "core", m.control_pre, m.has_control), "")
		testing.expect_value(t, loop_fix_verdict(id, lo_v(id), m.recommended_verdict, m.why, m.post, "core", m.evidence), "")
		testing.expect_value(t, lo_status(id), Fix_Status.Regressed)
		testing.expect_value(t, loop_fix_decide(id, lo_v(id), "keep", "", "", 0, "core"), "")
	}

	// 3. .Slow full two-window recheck matrix (loop_fix_baseline + inconclusive post1 + post2 verdict):
	//    (a) sparse post1 (2 @ 5s) -> post2 no-op (10 @ 30s) => didnt_help AND "worked" refused!
	//    (b) sparse post1 (2 @ 30s) -> post2 6x speedup (10 @ 5s) => worked!
	//    (c) sparse post1 (2 @ 5s) -> post2 10x regression (10 @ 300s) => regressed!
	//    (d) sparse post1 with 0 control rows preserves has_control == true into post2 => worked!
	Recheck_Slow_Case :: struct {
		role, sha:            string,
		post1_dur, post2_dur: i64,
		post1_ctrl_n:         int,
		want_verdict:         string,
		want_status:          Fix_Status,
	}
	sid_next: i64 = 10
	for rc in ([]Recheck_Slow_Case{
		{"r2_rc_noop",    lo_sha("3"),  5_000,  30_000, 10, "didnt_help", .Didnt_Help},
		{"r2_rc_speedup", lo_sha("4"), 30_000,   5_000, 10, "worked",     .Worked},
		{"r2_rc_regress", lo_sha("5"),  5_000, 300_000, 10, "regressed",  .Regressed},
		{"r2_rc_noctrl1", lo_sha("6"),  5_000,   5_000,  0, "worked",     .Worked},
	}) {
		s_pre, s_p1, s_p2 := sid_next, sid_next + 1, sid_next + 2
		sid_next += 3
		add_src(wdb, s_pre, rc.role, pre_ts)
		add_src(wdb, s_p1, rc.role, post1_ts)
		add_src(wdb, s_p2, rc.role, post2_ts)
		for i in 0 ..< 10 {
			add_call(wdb, &strs, s_pre, pre_ts + i64(i), "bash", "bash:build", "", false, 30_000)
			add_call(wdb, &strs, s_pre, pre_ts + 50 + i64(i), "bash", "bash:test", "", false, 20_000)
			add_call(wdb, &strs, s_p2, post2_ts + i64(i), "bash", "bash:build", "", false, rc.post2_dur)
			add_call(wdb, &strs, s_p2, post2_ts + 50 + i64(i), "bash", "bash:test", "", false, 20_000)
		}
		for i in 0 ..< 2 {
			add_call(wdb, &strs, s_p1, post1_ts + i64(i), "bash", "bash:build", "", false, rc.post1_dur)
		}
		for i in 0 ..< rc.post1_ctrl_n {
			add_call(wdb, &strs, s_p1, post1_ts + 50 + i64(i), "bash", "bash:test", "", false, 20_000)
		}

		id := seed_live(t, "slow:bash:build", rc.sha, rc.role, {"bash"})
		m1, err1 := loop_outcome_measure_from_db(wdb, lo_get(id), pre_from, pre_to, post1_from, post1_to, LO_OBS_NOW, "host1")
		testing.expectf(t, err1 == "", "%s post1: %s", rc.role, err1)
		testing.expectf(t, m1.has_control, "%s post1 must preserve has_control == true from pre control rows", rc.role)
		testing.expectf(t, m1.recommended_verdict == "inconclusive", "%s post1: got %q", rc.role, m1.recommended_verdict)
		testing.expect_value(t, loop_fix_baseline(id, lo_v(id), m1.pre, "core", m1.control_pre, m1.has_control), "")
		testing.expect_value(t, loop_fix_verdict(id, lo_v(id), m1.recommended_verdict, m1.why, m1.post, "core", m1.evidence), "")
		testing.expect_value(t, lo_status(id), Fix_Status.Inconclusive)

		m2, err2 := loop_outcome_measure_from_db(wdb, lo_get(id), pre_from, pre_to, post2_from, post2_to, LO_OBS_NOW, "host1")
		testing.expectf(t, err2 == "", "%s post2: %s", rc.role, err2)
		testing.expectf(t, m2.has_control && m2.recommended_verdict == rc.want_verdict,
			"%s post2: has_control=%v verdict=%q want=%q diff=%.3f", rc.role, m2.has_control, m2.recommended_verdict, rc.want_verdict, m2.diff_per_1k)
		if rc.want_verdict == "didnt_help" {
			testing.expectf(t, loop_fix_verdict(id, lo_v(id), "worked", "false win", m2.post, "core", m2.evidence) != "",
				"%s: claiming worked on no-op recheck MUST be refused", rc.role)
		}
		testing.expectf(t, loop_fix_verdict(id, lo_v(id), m2.recommended_verdict, m2.why, m2.post, "core", m2.evidence) == "",
			"%s post2 verdict refused", rc.role)
		testing.expect_value(t, lo_status(id), rc.want_status)
		if rc.want_status != .Worked {
			testing.expect_value(t, loop_fix_decide(id, lo_v(id), "keep", "", "", 0, "core"), "")
		}
		testing.expect_value(t, loop_findings_check(), "")
	}

	// 4. Universal frozen-baseline reconciliation:
	//    (a) mismatched pre_from/pre_to when frozen_at != 0 returns explicit error;
	//    (b) late-indexed pre rows added AFTER loop_fix_baseline do NOT mutate m.pre / m.control_pre on recheck;
	//    (c) .Err empty target.tools where post2 introduces a new tool keeps frozen m.pre & m.control_pre intact.
	{
		s_pre, s_p1, s_p2 := sid_next, sid_next + 1, sid_next + 2
		sid_next += 3
		add_src(wdb, s_pre, "r2_frozen", pre_ts)
		add_src(wdb, s_p1, "r2_frozen", post1_ts)
		add_src(wdb, s_p2, "r2_frozen", post2_ts)
		for i in 0 ..< 20 {
			add_call(wdb, &strs, s_pre, pre_ts + i64(i), "read", "read", i < 10 ? "read:late_idx" : "", i < 10, 100)
			add_call(wdb, &strs, s_pre, pre_ts + 50 + i64(i), "edit", "edit", i < 4 ? "edit:ctrl" : "", i < 4, 100)
			add_call(wdb, &strs, s_p2, post2_ts + i64(i), "read", "read", i < 2 ? "read:late_idx" : "", i < 2, 100)
			add_call(wdb, &strs, s_p2, post2_ts + 50 + i64(i), "edit", "edit", i < 4 ? "edit:ctrl" : "", i < 4, 100)
		}
		// Sparse post1 (2 treated calls -> inconclusive)
		for i in 0 ..< 2 {
			add_call(wdb, &strs, s_p1, post1_ts + i64(i), "read", "read", "", false, 100)
			add_call(wdb, &strs, s_p1, post1_ts + 50 + i64(i), "edit", "edit", "", false, 100)
		}
		id := seed_live(t, "err:read:late_idx", lo_sha("7"), "r2_frozen", nil) // empty target.tools!
		m1, err1 := loop_outcome_measure_from_db(wdb, lo_get(id), pre_from, pre_to, post1_from, post1_to, LO_OBS_NOW, "host1")
		testing.expect_value(t, err1, "")
		testing.expect(t, m1.pre.hits == 10 && m1.pre.opportunities == 20 && m1.has_control && m1.control_pre.hits == 4 && m1.control_pre.opportunities == 20)
		testing.expect_value(t, loop_fix_baseline(id, lo_v(id), m1.pre, "core", m1.control_pre, m1.has_control), "")
		testing.expect_value(t, loop_fix_verdict(id, lo_v(id), m1.recommended_verdict, m1.why, m1.post, "core", m1.evidence), "")

		// (a) Mismatched pre_from / pre_to MUST return explicit error!
		_, bad_pre_err := loop_outcome_measure_from_db(wdb, lo_get(id), pre_from + 1, pre_to, post2_from, post2_to, LO_OBS_NOW, "host1", nil, context.allocator)
		testing.expect_value(t, bad_pre_err, "before window does not match frozen baseline")
		delete(bad_pre_err, context.allocator)

		// (b) Insert late-indexed pre rows AND (c) a new tool `grep` hitting `read:late_idx` in post2:
		//     frozen m.pre (10/20) and m.control_pre (4/20) MUST be preserved identically!
		for i in 0 ..< 30 {
			add_call(wdb, &strs, s_pre, pre_ts + 200 + i64(i), "read", "read", "", false, 100)
			add_call(wdb, &strs, s_pre, pre_ts + 300 + i64(i), "grep", "grep", "", false, 100)
		}
		add_call(wdb, &strs, s_p2, post2_ts + 200, "grep", "grep", "read:late_idx", true, 100)

		m2, err2 := loop_outcome_measure_from_db(wdb, lo_get(id), pre_from, pre_to, post2_from, post2_to, LO_OBS_NOW, "host1")
		testing.expect_value(t, err2, "")
		testing.expect(t, m2.pre == m1.pre)
		testing.expect(t, m2.has_control && m2.control_pre == m1.control_pre)
		testing.expect_value(t, m2.recommended_verdict, "worked")
		testing.expect_value(t, loop_fix_verdict(id, lo_v(id), m2.recommended_verdict, m2.why, m2.post, "core", m2.evidence), "")
		testing.expect_value(t, lo_status(id), Fix_Status.Worked)
		testing.expect_value(t, loop_findings_check(), "")

		// (d) Baseline frozen WITHOUT control, then late-indexed pre control rows arrive before recheck:
		//     m2.has_control, m2.control_pre, m2.control_post, and m2.evidence.has_control MUST all remain false/zero!
		s2_pre, s2_p1, s2_p2 := sid_next, sid_next + 1, sid_next + 2
		sid_next += 3
		add_src(wdb, s2_pre, "r2_frozen_noctrl", pre_ts)
		add_src(wdb, s2_p1, "r2_frozen_noctrl", post1_ts)
		add_src(wdb, s2_p2, "r2_frozen_noctrl", post2_ts)
		for i in 0 ..< 10 {
			add_call(wdb, &strs, s2_pre, pre_ts + i64(i), "read", "read", "read:late_nc", true, 100)
			add_call(wdb, &strs, s2_p1, post1_ts + i64(i), "read", "read", "", false, 100)
			add_call(wdb, &strs, s2_p2, post2_ts + i64(i), "read", "read", "", false, 100)
			add_call(wdb, &strs, s2_p2, post2_ts + 50 + i64(i), "edit", "edit", "", false, 100)
		}
		id_nc := seed_live(t, "err:read:late_nc", lo_sha("8"), "r2_frozen_noctrl", {"read"})
		mnc1, enc1 := loop_outcome_measure_from_db(wdb, lo_get(id_nc), pre_from, pre_to, post1_from, post1_to, LO_OBS_NOW, "host1")
		testing.expect_value(t, enc1, "")
		testing.expect(t, !mnc1.has_control && mnc1.control_pre == {} && mnc1.control_post == {})
		testing.expect_value(t, loop_fix_baseline(id_nc, lo_v(id_nc), mnc1.pre, "core", mnc1.control_pre, mnc1.has_control), "")
		testing.expect_value(t, loop_fix_verdict(id_nc, lo_v(id_nc), mnc1.recommended_verdict, mnc1.why, mnc1.post, "core", mnc1.evidence), "")
		// Now insert late-indexed pre control rows into DB!
		for i in 0 ..< 10 {
			add_call(wdb, &strs, s2_pre, pre_ts + 50 + i64(i), "edit", "edit", "", false, 100)
		}
		mnc2, enc2 := loop_outcome_measure_from_db(wdb, lo_get(id_nc), pre_from, pre_to, post2_from, post2_to, LO_OBS_NOW, "host1")
		testing.expect_value(t, enc2, "")
		testing.expect(t, !mnc2.has_control && mnc2.control_pre == {} && mnc2.control_post == {} && !mnc2.evidence.has_control && mnc2.evidence.control_post == {})
		testing.expect_value(t, mnc2.recommended_verdict, "inconclusive")
		testing.expect_value(t, loop_fix_verdict(id_nc, lo_v(id_nc), mnc2.recommended_verdict, mnc2.why, mnc2.post, "core", mnc2.evidence), "")
		testing.expect_value(t, lo_status(id_nc), Fix_Status.Inconclusive_Final)
		testing.expect_value(t, loop_findings_check(), "")
	}
}

// 7. Algebraic invariants & validation bounds for fixed-effects log-latency DiD (loop_outcome_slow_diff_per_1k & loop_window_log_ok).
@(test)
loop_outcome_slow_log_invariants :: proc(t: ^testing.T) {
	lo_setup_store(t)
	lo, hi, span := loop_slow_log_bounds()
	mk_t :: proc(mean: f64, opps := 10) -> Fix_Window {
		return {from = 0, to = 100, hits = 0, opportunities = opps, log_ms_mean = mean}
	}
	mk_c :: proc(mean: f64, opps := 10) -> Fix_Window {
		return {from = 0, to = 100, hits = 0, opportunities = opps, log_ms_mean = mean}
	}

	// Proportional scale invariance & uniform shift cancellation:
	// Scaling all durations (ms + 50) by factor k shifts both pre and post by ln(k) -> cancels in (post - pre).
	// Adding a uniform post shift c to both treated post and control post cancels in DiD.
	t_pre := mk_t(math.ln(10_050.0))
	t_post := mk_t(math.ln(5_050.0))
	c_pre := mk_c(0.0)
	c_post := mk_c(0.15)
	d0, ok0 := loop_outcome_slow_diff_per_1k(t_pre, t_post, c_pre, c_post)
	testing.expect(t, ok0)

	// Scale pre & post together by 2.5x:
	shift := math.ln(2.5)
	d_scaled, ok_scaled := loop_outcome_slow_diff_per_1k(mk_t(t_pre.log_ms_mean + shift), mk_t(t_post.log_ms_mean + shift), c_pre, c_post)
	testing.expect(t, ok_scaled && math.abs(d_scaled - d0) < 1e-9)

	// Uniform post shift (+0.4 on both treated post and control post):
	d_shift, ok_shift := loop_outcome_slow_diff_per_1k(t_pre, mk_t(t_post.log_ms_mean + 0.4), c_pre, mk_c(c_post.log_ms_mean + 0.4))
	testing.expect(t, ok_shift && math.abs(d_shift - d0) < 1e-9)

	// Anti-symmetry: swapping pre <-> post and negating control_post.log_ms_mean negates diff_per_1k!
	d_rev, ok_rev := loop_outcome_slow_diff_per_1k(t_post, t_pre, c_pre, mk_c(-c_post.log_ms_mean))
	testing.expect(t, ok_rev && math.abs(d_rev + d0) < 1e-9)

	// Exact ±100.0/1k (±0.10 log-ms) threshold in loop_outcome_evaluate:
	M := lo_sha("e")
	sbase := lo_base_input(M, "slow:bash:build")
	sbase.pre = {from = LO_MERGE - LO_WIN, to = LO_MERGE, hits = 0, opportunities = 10, log_ms_mean = 8.0}
	sbase.post = {from = LO_EXPOSE, to = LO_POST_END, hits = 0, opportunities = 10, log_ms_mean = 7.9}
	sbase.control_pre = {from = LO_MERGE - LO_WIN, to = LO_MERGE, hits = 0, opportunities = 10, log_ms_mean = 0.0}
	sbase.control_post = {from = LO_EXPOSE, to = LO_POST_END, hits = 0, opportunities = 10, log_ms_mean = 0.0}
	testing.expect_value(t, loop_outcome_evaluate(sbase).recommended_verdict, "worked")

	s_near_win := sbase
	s_near_win.post.log_ms_mean = 7.901 // -99/1k -> didnt_help
	testing.expect_value(t, loop_outcome_evaluate(s_near_win).recommended_verdict, "didnt_help")

	s_reg := sbase
	s_reg.post.log_ms_mean = 8.1 // +100/1k -> regressed
	testing.expect_value(t, loop_outcome_evaluate(s_reg).recommended_verdict, "regressed")

	s_near_reg := sbase
	s_near_reg.post.log_ms_mean = 8.099 // +99/1k -> didnt_help
	testing.expect_value(t, loop_outcome_evaluate(s_near_reg).recommended_verdict, "didnt_help")

	// Bounds, NaN, Inf, non-zero hits, non-zero control_pre, and non-slow rejection:
	nan_v := math.nan_f64()
	inf_v := math.inf_f64(1)
	testing.expect(t, !loop_window_log_ok(mk_t(nan_v), true, false))
	testing.expect(t, !loop_window_log_ok(mk_t(inf_v), true, false))
	testing.expect(t, !loop_window_log_ok(mk_t(lo - 0.1), true, false))
	testing.expect(t, !loop_window_log_ok(mk_t(hi + 0.1), true, false))
	testing.expect(t, loop_window_log_ok(mk_t(lo), true, false))
	testing.expect(t, loop_window_log_ok(mk_t(hi), true, false))
	testing.expect(t, !loop_window_log_ok({opportunities = 10, hits = 1, log_ms_mean = 8.0}, true, false))
	testing.expect(t, !loop_window_log_ok(mk_c(0.1), true, true, true)) // control_pre must be 0
	testing.expect(t, !loop_window_log_ok(mk_c(span + 0.1), true, true, false))
	testing.expect(t, loop_window_log_ok(mk_c(-span), true, true, false))
	testing.expect(t, !loop_window_log_ok(mk_t(8.0), false, false)) // non-slow must have log_ms_mean == 0
	testing.expect(t, loop_window_log_ok({opportunities = 10, hits = 4, log_ms_mean = 0}, true, false, false, true)) // legacy slow allowed

	// slow_diff_per_1k rejects invalid cells:
	_, ok_bad1 := loop_outcome_slow_diff_per_1k(mk_t(nan_v), t_post, c_pre, c_post)
	_, ok_bad2 := loop_outcome_slow_diff_per_1k(t_pre, t_post, mk_c(0.2), c_post)
	_, ok_bad3 := loop_outcome_slow_diff_per_1k(t_pre, t_post, c_pre, mk_c(span + 1.0))
	_, ok_bad4 := loop_outcome_slow_diff_per_1k({opportunities = 10, hits = 1, log_ms_mean = 8.0}, t_post, c_pre, c_post)
	testing.expect(t, !ok_bad1 && !ok_bad2 && !ok_bad3 && !ok_bad4)

	// Non-slow evaluate rejects forged log_ms_mean:
	err_in := lo_base_input(M, "err:forged:log")
	err_in.pre.log_ms_mean = 8.0
	ev_forged := loop_outcome_evaluate(err_in)
	testing.expect(t, !ev_forged.valid_for_definitive && ev_forged.recommended_verdict == "inconclusive")
}
