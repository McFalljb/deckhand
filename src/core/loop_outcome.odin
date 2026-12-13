package core

// Loop v4 outcome verification and SQLite measurement engine (Track 2D).
//
// Enforces the outcome-v4-r2 contract in Core:
// - Pure, deterministic difference-in-differences evaluation with an explicit independent
//   observation clock `now` (never silently defaults to wall clock).
// - Strict exposure lineage (merged -> installed -> loaded -> exposed -> post.from),
//   canonical runtime identity (no silent trimming or coercion), commit binding, and
//   anti-transfer target binding (`evidence_target == finding.target.key`).
// - Matched untreated control window requirement with non-zero denominators and minimum
//   opportunity support before any definitive verdict (`worked`, `didnt_help`, `regressed`).
// - Read-only SQLite measurement over `memory-index.db` `tool_calls` using detector-matched
//   cohort scope (ai-19) and bridge deduplication, separating agent wait time from owner wait time.

import "base:runtime"
import "core:fmt"
import "core:math"
import "core:strings"
import sq "../sqlite"

LOOP_OUTCOME_MIN_OPPORTUNITIES :: 5
LOOP_WORKED_MIN_DELTA_PER_1K :: 10.0
LOOP_REGRESSED_MIN_DELTA_PER_1K :: 10.0
LOOP_SLOW_LOG_FLOOR_MS :: 50.0
LOOP_SLOW_MIN_DELTA_PER_1K :: 100.0 // ±0.10 natural-log units (~ -9.5% speedup / +10.5% slowdown)

loop_target_is_slow :: proc(key: string) -> bool {
	return strings.has_prefix(key, "slow:") && len(key) > 5
}

loop_slow_log_bounds :: proc() -> (lo, hi, span: f64) {
	lo = math.ln(LOOP_SLOW_LOG_FLOOR_MS)
	hi = math.ln(f64(TOOL_CALL_MAX_RELIABLE_DURATION_MS) + LOOP_SLOW_LOG_FLOOR_MS)
	span = hi - lo
	return
}

// Validates Fix_Window.log_ms_mean against the target class and window role.
// Non-slow windows must keep log_ms_mean == 0. Slow windows store mean ln(duration_ms + 50)
// for treated windows, 0 for centered control_pre, and mean within-op log residual for control_post.
loop_window_log_ok :: proc(w: Fix_Window, is_slow, is_control: bool, is_control_pre := false, allow_legacy_zero := false) -> bool {
	if math.is_nan(w.log_ms_mean) || math.is_inf(w.log_ms_mean, 0) do return false
	if !is_slow do return w.log_ms_mean == 0
	if w.opportunities == 0 {
		return w.log_ms_mean == 0 && w.hits == 0
	}
	if allow_legacy_zero && w.log_ms_mean == 0 do return true
	if w.hits != 0 do return false
	lo, hi, span := loop_slow_log_bounds()
	if is_control && is_control_pre {
		return w.log_ms_mean == 0
	}
	if is_control {
		return math.abs(w.log_ms_mean) <= span + 1e-9
	}
	return w.log_ms_mean >= lo - 1e-9 && w.log_ms_mean <= hi + 1e-9
}

// Canonical non-empty runtime identity: printable ASCII, no whitespace or control characters.
// No trimming or case-folding is performed anywhere; callers must pass the exact observed identity.
loop_runtime_id_ok :: proc(s: string) -> bool {
	if len(s) == 0 || len(s) > 120 do return false
	for c in transmute([]u8)s {
		if c < 0x21 || c > 0x7e do return false
	}
	return true
}

// Checks non-negative monotonic exposure stages on Fix_Live (merged_at <= installed_at <= loaded_at <= exposed_at).
// When now > 0, also rejects any timestamp beyond now.
loop_live_stages_ok :: proc(merged_at: i64, live: Fix_Live, now: i64 = 0) -> bool {
	if merged_at < 0 || live.at < 0 || live.installed_at < 0 || live.loaded_at < 0 || live.exposed_at < 0 {
		return false
	}
	if now > 0 {
		if merged_at > now || live.at > now || live.installed_at > now || live.loaded_at > now || live.exposed_at > now {
			return false
		}
	}
	if live.at == 0 {
		return live.installed_at == 0 && live.loaded_at == 0 && live.exposed_at == 0
	}
	if merged_at > 0 && live.at < merged_at do return false
	prev := merged_at
	if live.installed_at > 0 {
		if live.installed_at < prev do return false
		prev = live.installed_at
	}
	if live.loaded_at > 0 {
		if live.loaded_at < prev do return false
		prev = live.loaded_at
	}
	if live.exposed_at > 0 {
		if live.exposed_at < prev do return false
	}
	return true
}

// Checks full exposure lineage through post_from against an explicit observation clock `now`.
loop_exposure_stages_ok :: proc(merged_at: i64, live: Fix_Live, post_from, now: i64) -> bool {
	if now <= 0 || live.at <= 0 || post_from < live.at || post_from > now do return false
	if !loop_live_stages_ok(merged_at, live, now) do return false
	prev := merged_at
	if live.installed_at > 0 do prev = live.installed_at
	if live.loaded_at > 0 do prev = live.loaded_at
	if live.exposed_at > 0 do prev = live.exposed_at
	return prev <= post_from
}

// Latest valid end time for the before window: merged_at when known; otherwise, for a seed with
// a verified live date, the earliest positive live/exposure stage timestamp; else 0 (no clean baseline).
loop_pre_upper_bound :: proc(merged_at: i64, live: Fix_Live) -> i64 {
	if merged_at > 0 do return merged_at
	if !live.verified || live.at <= 0 do return 0
	end := live.at
	if live.installed_at > 0 && live.installed_at < end do end = live.installed_at
	if live.loaded_at > 0 && live.loaded_at < end do end = live.loaded_at
	if live.exposed_at > 0 && live.exposed_at < end do end = live.exposed_at
	return end
}

// Control-adjusted difference-in-differences per 1,000 eligible opportunities:
//   1000 * [(T1/N1 - T0/N0) - (C1/M1 - C0/M0)]
// Negative values indicate a control-adjusted failure-rate drop (improvement);
// positive values indicate a control-adjusted worsening (regression).
loop_outcome_diff_per_1k :: proc(pre, post, control_pre, control_post: Fix_Window) -> (diff: f64, ok: bool) {
	if pre.opportunities <= 0 || post.opportunities <= 0 ||
	   control_pre.opportunities <= 0 || control_post.opportunities <= 0 {
		return 0, false
	}
	if pre.hits < 0 || post.hits < 0 || control_pre.hits < 0 || control_post.hits < 0 {
		return 0, false
	}
	if pre.hits > pre.opportunities || post.hits > post.opportunities ||
	   control_pre.hits > control_pre.opportunities || control_post.hits > control_post.opportunities {
		return 0, false
	}
	t0 := f64(pre.hits) / f64(pre.opportunities)
	t1 := f64(post.hits) / f64(post.opportunities)
	c0 := f64(control_pre.hits) / f64(control_pre.opportunities)
	c1 := f64(control_post.hits) / f64(control_post.opportunities)
	diff = 1000.0 * ((t1 - t0) - (c1 - c0))
	if math.is_nan(diff) || math.is_inf(diff, 0) do return 0, false
	if diff == 0 do diff = 0 // normalize -0.0
	return diff, true
}

// Control-adjusted fixed-effects log-latency difference-in-differences (milli-log units):
//   1000 * [(post.log_ms_mean - pre.log_ms_mean) - (control_post.log_ms_mean - control_pre.log_ms_mean)]
// Negative values indicate a control-adjusted speedup; positive values indicate a slowdown.
loop_outcome_slow_diff_per_1k :: proc(pre, post, control_pre, control_post: Fix_Window) -> (diff: f64, ok: bool) {
	if pre.opportunities <= 0 || post.opportunities <= 0 ||
	   control_pre.opportunities <= 0 || control_post.opportunities <= 0 {
		return 0, false
	}
	if !loop_window_log_ok(pre, true, false) || !loop_window_log_ok(post, true, false) ||
	   !loop_window_log_ok(control_pre, true, true, true) || !loop_window_log_ok(control_post, true, true, false) {
		return 0, false
	}
	diff = 1000.0 * ((post.log_ms_mean - pre.log_ms_mean) - (control_post.log_ms_mean - control_pre.log_ms_mean))
	if math.is_nan(diff) || math.is_inf(diff, 0) do return 0, false
	if diff == 0 do diff = 0 // normalize -0.0
	return diff, true
}

Loop_Outcome_Input :: struct {
	finding_target_key:  string,
	merged_sha:          string,
	merged_at:           i64,
	live:                Fix_Live,
	pre:                 Fix_Window,
	post:                Fix_Window,
	control_pre:         Fix_Window,
	control_post:        Fix_Window,
	has_control:         bool,
	evidence_commit:     string,
	evidence_target:     string,
	runtime_id:          string,
	now:                 i64, // independent observation clock (> 0); never defaults to wall clock
	prior_post_to:       i64, // 0 on first verdict; prior verdict's post.to on recheck
	agent_wait_ms_delta: i64,
	owner_time_ms_delta: i64,
}

Loop_Outcome_Eval :: struct {
	valid_for_definitive: bool,
	has_diff:             bool,
	diff_per_1k:          f64,
	treated_pre_per_1k:   f64,
	treated_post_per_1k:  f64,
	control_pre_per_1k:   f64,
	control_post_per_1k:  f64,
	recommended_verdict:  string, // "worked" | "didnt_help" | "regressed" | "inconclusive"
	why:                  string,
	refusal_reason:       string, // "" when valid_for_definitive; else why definitive verdicts are blocked
}

// Pure deterministic evaluator over one pre/post treated + control comparison.
// Never reads wall-clock time; rejects now <= 0 and any future watermark.
loop_outcome_evaluate :: proc(inp: Loop_Outcome_Input, allocator := context.temp_allocator) -> (ev: Loop_Outcome_Eval) {
	fail_inconclusive :: proc(ev: ^Loop_Outcome_Eval, reason: string, allocator: runtime.Allocator) -> Loop_Outcome_Eval {
		ev.valid_for_definitive = false
		ev.recommended_verdict = strings.clone("inconclusive", allocator)
		ev.refusal_reason = strings.clone(reason, allocator)
		ev.why = strings.clone(reason, allocator)
		return ev^
	}

	is_slow := loop_target_is_slow(inp.finding_target_key)

	// Populate diagnostic rates & diff whenever all 4 cells are well-formed with non-zero denominators.
	if inp.has_control {
		if is_slow {
			if diff, ok := loop_outcome_slow_diff_per_1k(inp.pre, inp.post, inp.control_pre, inp.control_post); ok {
				ev.has_diff = true
				ev.diff_per_1k = diff
				ev.treated_pre_per_1k = 1000.0 * inp.pre.log_ms_mean
				ev.treated_post_per_1k = 1000.0 * inp.post.log_ms_mean
				ev.control_pre_per_1k = 1000.0 * inp.control_pre.log_ms_mean
				ev.control_post_per_1k = 1000.0 * inp.control_post.log_ms_mean
			}
		} else {
			if diff, ok := loop_outcome_diff_per_1k(inp.pre, inp.post, inp.control_pre, inp.control_post); ok {
				ev.has_diff = true
				ev.diff_per_1k = diff
				ev.treated_pre_per_1k = 1000.0 * f64(inp.pre.hits) / f64(inp.pre.opportunities)
				ev.treated_post_per_1k = 1000.0 * f64(inp.post.hits) / f64(inp.post.opportunities)
				ev.control_pre_per_1k = 1000.0 * f64(inp.control_pre.hits) / f64(inp.control_pre.opportunities)
				ev.control_post_per_1k = 1000.0 * f64(inp.control_post.hits) / f64(inp.control_post.opportunities)
			}
		}
	}

	// 1. Independent observation clock and future-watermark protection.
	if inp.now <= 0 {
		return fail_inconclusive(&ev, "independent observation clock required", allocator)
	}
	if inp.pre.from < 0 || inp.pre.to <= inp.pre.from || inp.pre.hits < 0 || inp.pre.opportunities < 0 || inp.pre.hits > inp.pre.opportunities ||
	   !loop_window_log_ok(inp.pre, is_slow, false) {
		return fail_inconclusive(&ev, "invalid before window", allocator)
	}
	if inp.post.from < 0 || inp.post.to <= inp.post.from || inp.post.hits < 0 || inp.post.opportunities < 0 || inp.post.hits > inp.post.opportunities ||
	   !loop_window_log_ok(inp.post, is_slow, false) {
		return fail_inconclusive(&ev, "invalid after window", allocator)
	}
	if inp.pre.to > inp.now || inp.post.to > inp.now {
		return fail_inconclusive(&ev, "future watermark beyond observation clock", allocator)
	}
	pre_end := loop_pre_upper_bound(inp.merged_at, inp.live)
	if pre_end <= 0 {
		return fail_inconclusive(&ev, "no clean before window: when it went live is not known", allocator)
	}
	if inp.pre.to > pre_end {
		return fail_inconclusive(&ev, "the before window must end before it could have been live", allocator)
	}
	if inp.pre.to > inp.post.from {
		return fail_inconclusive(&ev, "before and after windows overlap", allocator)
	}
	if inp.prior_post_to > 0 && inp.post.from < inp.prior_post_to {
		return fail_inconclusive(&ev, "the after window must follow it going live (and the last window), and be over", allocator)
	}

	// 2. Treated denominators.
	if inp.pre.opportunities <= 0 || inp.post.opportunities <= 0 {
		return fail_inconclusive(&ev, "no uses to judge by: inconclusive at most", allocator)
	}

	// 3. Exposure lineage & anti-transfer binding.
	if !loop_sha_full(inp.merged_sha) {
		return fail_inconclusive(&ev, "merged commit must be a full commit", allocator)
	}
	if !loop_sha_full(inp.evidence_commit) || inp.evidence_commit != inp.merged_sha {
		return fail_inconclusive(&ev, "evidence commit must match the merged commit", allocator)
	}
	if inp.finding_target_key == "" || inp.evidence_target != inp.finding_target_key {
		return fail_inconclusive(&ev, "evidence belongs to another issue", allocator)
	}
	if !loop_runtime_id_ok(inp.runtime_id) {
		return fail_inconclusive(&ev, "non-empty canonical runtime identity required", allocator)
	}
	if inp.live.runtime_id != "" && inp.runtime_id != inp.live.runtime_id {
		return fail_inconclusive(&ev, "runtime identity does not match live observation", allocator)
	}
	if inp.live.commit_sha != "" && inp.live.commit_sha != inp.merged_sha {
		return fail_inconclusive(&ev, "live commit does not match merged commit", allocator)
	}
	if !loop_exposure_stages_ok(inp.merged_at, inp.live, inp.post.from, inp.now) {
		return fail_inconclusive(&ev, "exposure stages are not monotonic or precede post window", allocator)
	}

	// 4. Frozen matched control and non-zero denominators.
	if !inp.has_control {
		return fail_inconclusive(&ev, "matched control window required: inconclusive at most", allocator)
	}
	if inp.control_pre.from != inp.pre.from || inp.control_pre.to != inp.pre.to {
		return fail_inconclusive(&ev, "control before window must match treated before window", allocator)
	}
	if inp.control_post.from != inp.post.from || inp.control_post.to != inp.post.to {
		return fail_inconclusive(&ev, "control after window must match treated after window", allocator)
	}
	if inp.control_pre.hits < 0 || inp.control_pre.opportunities < 0 || inp.control_pre.hits > inp.control_pre.opportunities ||
	   inp.control_post.hits < 0 || inp.control_post.opportunities < 0 || inp.control_post.hits > inp.control_post.opportunities ||
	   !loop_window_log_ok(inp.control_pre, is_slow, true, true) ||
	   !loop_window_log_ok(inp.control_post, is_slow, true, false) {
		return fail_inconclusive(&ev, "invalid control window counts", allocator)
	}
	if inp.control_pre.opportunities <= 0 || inp.control_post.opportunities <= 0 {
		return fail_inconclusive(&ev, "zero control denominator: inconclusive at most", allocator)
	}
	if !ev.has_diff {
		return fail_inconclusive(&ev, "invalid control-adjusted difference", allocator)
	}
	if inp.pre.opportunities < LOOP_OUTCOME_MIN_OPPORTUNITIES || inp.post.opportunities < LOOP_OUTCOME_MIN_OPPORTUNITIES ||
	   inp.control_pre.opportunities < LOOP_OUTCOME_MIN_OPPORTUNITIES || inp.control_post.opportunities < LOOP_OUTCOME_MIN_OPPORTUNITIES {
		return fail_inconclusive(&ev, "insufficient opportunities to judge: inconclusive at most", allocator)
	}

	// 5. Control-adjusted difference-in-differences classification.
	if is_slow {
		treated_delta := inp.post.log_ms_mean - inp.pre.log_ms_mean
		treated_dropped := treated_delta < -1e-9
		treated_rose := treated_delta > 1e-9
		pre_ms := max(0.0, math.exp(inp.pre.log_ms_mean) - LOOP_SLOW_LOG_FLOOR_MS)
		post_ms := max(0.0, math.exp(inp.post.log_ms_mean) - LOOP_SLOW_LOG_FLOOR_MS)
		ev.valid_for_definitive = true
		if ev.diff_per_1k <= -LOOP_SLOW_MIN_DELTA_PER_1K + 1e-9 && treated_dropped {
			ev.recommended_verdict = strings.clone("worked", allocator)
			ev.why = fmt.aprintf(
				"control-adjusted %.1f/1k log-ms (treated %.0fms -> %.0fms, control delta %.1f/1k)",
				ev.diff_per_1k, pre_ms, post_ms, ev.control_post_per_1k - ev.control_pre_per_1k,
				allocator = allocator,
			)
		} else if ev.diff_per_1k >= LOOP_SLOW_MIN_DELTA_PER_1K - 1e-9 && treated_rose {
			ev.recommended_verdict = strings.clone("regressed", allocator)
			ev.why = fmt.aprintf(
				"control-adjusted +%.1f/1k log-ms regression (treated %.0fms -> %.0fms, control delta %.1f/1k)",
				ev.diff_per_1k, pre_ms, post_ms, ev.control_post_per_1k - ev.control_pre_per_1k,
				allocator = allocator,
			)
		} else {
			ev.recommended_verdict = strings.clone("didnt_help", allocator)
			ev.why = fmt.aprintf(
				"no relative speedup (adjusted %.1f/1k log-ms; treated %.0fms -> %.0fms, control delta %.1f/1k)",
				ev.diff_per_1k, pre_ms, post_ms, ev.control_post_per_1k - ev.control_pre_per_1k,
				allocator = allocator,
			)
		}
		return ev
	}

	// Use i128 cross-multiplication so large counts never overflow i64, and exact i128 rational
	// comparison at the ±10.0/1k (±1/100) threshold when all 4 denominators <= 1e9.
	lhs := i128(inp.post.hits) * i128(inp.pre.opportunities)
	rhs := i128(inp.pre.hits) * i128(inp.post.opportunities)
	treated_dropped := lhs < rhs
	treated_rose := lhs > rhs

	meets_worked_delta, meets_regressed_delta: bool
	EXACT_DEN_LIMIT :: 1_000_000_000
	if inp.pre.opportunities <= EXACT_DEN_LIMIT && inp.post.opportunities <= EXACT_DEN_LIMIT &&
	   inp.control_pre.opportunities <= EXACT_DEN_LIMIT && inp.control_post.opportunities <= EXACT_DEN_LIMIT {
		dt_num := lhs - rhs
		dt_den := i128(inp.pre.opportunities) * i128(inp.post.opportunities)
		dc_num := i128(inp.control_post.hits) * i128(inp.control_pre.opportunities) -
			i128(inp.control_pre.hits) * i128(inp.control_post.opportunities)
		dc_den := i128(inp.control_pre.opportunities) * i128(inp.control_post.opportunities)
		num := dt_num * dc_den - dc_num * dt_den // |num| <= 2e36 < max(i128)
		den := dt_den * dc_den // 0 < den <= 1e36
		if num <= -den {
			meets_worked_delta = true
		} else if num < 0 {
			// 0 < -num < den <= 1e36 => (-num) * 100 < 1e38 < max(i128) (~1.70e38)
			meets_worked_delta = (-num) * 100 >= den
		}
		if num >= den {
			meets_regressed_delta = true
		} else if num > 0 {
			meets_regressed_delta = num * 100 >= den
		}
	} else {
		meets_worked_delta = ev.diff_per_1k <= -LOOP_WORKED_MIN_DELTA_PER_1K + 1e-12
		meets_regressed_delta = ev.diff_per_1k >= LOOP_REGRESSED_MIN_DELTA_PER_1K - 1e-12
	}

	ev.valid_for_definitive = true
	if meets_worked_delta && treated_dropped {
		ev.recommended_verdict = strings.clone("worked", allocator)
		ev.why = fmt.aprintf(
			"control-adjusted %.1f/1k (treated %.1f -> %.1f, control %.1f -> %.1f)",
			ev.diff_per_1k, ev.treated_pre_per_1k, ev.treated_post_per_1k, ev.control_pre_per_1k, ev.control_post_per_1k,
			allocator = allocator,
		)
	} else if meets_regressed_delta && treated_rose {
		ev.recommended_verdict = strings.clone("regressed", allocator)
		ev.why = fmt.aprintf(
			"control-adjusted +%.1f/1k regression (treated %.1f -> %.1f, control %.1f -> %.1f)",
			ev.diff_per_1k, ev.treated_pre_per_1k, ev.treated_post_per_1k, ev.control_pre_per_1k, ev.control_post_per_1k,
			allocator = allocator,
		)
	} else {
		ev.recommended_verdict = strings.clone("didnt_help", allocator)
		ev.why = fmt.aprintf(
			"no relative improvement (adjusted %.1f/1k; treated %.1f -> %.1f, control %.1f -> %.1f)",
			ev.diff_per_1k, ev.treated_pre_per_1k, ev.treated_post_per_1k, ev.control_pre_per_1k, ev.control_post_per_1k,
			allocator = allocator,
		)
	}
	return ev
}

// Single source of truth for gating a claimed verdict against the measured evidence.
// Returns refusal == "" when claimed_verdict is supported, or the exact refusal reason (uniquely
// owned in `allocator`, independent of `ev.refusal_reason`).
loop_outcome_check_verdict :: proc(inp: Loop_Outcome_Input, claimed_verdict: string, allocator := context.temp_allocator) -> (ev: Loop_Outcome_Eval, refusal: string) {
	ev = loop_outcome_evaluate(inp, allocator)
	if claimed_verdict == "inconclusive" {
		return ev, ""
	}
	if !ev.valid_for_definitive {
		return ev, strings.clone(ev.refusal_reason, allocator)
	}
	switch claimed_verdict {
	case "worked":
		if ev.recommended_verdict != "worked" {
			return ev, strings.clone("claimed worked without control-adjusted improvement", allocator)
		}
	case "regressed":
		if ev.recommended_verdict != "regressed" {
			return ev, strings.clone("claimed regressed without control-adjusted worsening", allocator)
		}
	case "didnt_help":
		if ev.recommended_verdict != "didnt_help" {
			if ev.recommended_verdict == "worked" {
				return ev, strings.clone("claimed didnt_help despite control-adjusted improvement", allocator)
			}
			return ev, strings.clone("claimed didnt_help despite control-adjusted worsening", allocator)
		}
	case:
		return ev, strings.clone("not a verdict", allocator)
	}
	return ev, ""
}

// ---- SQLite measurement reader (memory-index.db tool_calls + session_stats) ----

Loop_Outcome_Measurement :: struct {
	pre:                 Fix_Window,
	post:                Fix_Window,
	control_pre:         Fix_Window,
	control_post:        Fix_Window,
	has_control:         bool,
	diff_per_1k:         f64,
	has_diff:            bool,
	recommended_verdict: string,
	why:                 string,
	refusal_reason:      string,
	agent_wait_ms_delta: i64,
	owner_time_ms_delta: i64,
	evidence:            Fix_Verdict_Evidence,
}

@(private = "file")
loop_outcome_parse_target :: proc(key: string) -> (class: Loop_Class, needle: string, ok: bool) {
	switch {
	case strings.has_prefix(key, "err:") && len(key) > 4:
		return .Err, key[4:], true
	case strings.has_prefix(key, "poll:") && len(key) > 5:
		return .Poll, key[5:], true
	case strings.has_prefix(key, "slow:") && len(key) > 5:
		return .Slow, key[5:], true
	}
	return .Err, "", false
}

@(private = "file")
Outcome_Row :: struct {
	is_post:      bool,
	is_error:     bool,
	is_polling:   bool,
	dur_reliable: bool,
	duration_ms:  i64,
	tool:         string,
	op:           string,
	err_sig:      string,
}

// Measures treated and matched untreated control windows directly from a read-only SQLite
// `memory-index.db` snapshot (`BEGIN DEFERRED`), respecting detector-matched cohort scope (ai-19),
// bridge deduplication, target filters, and an explicit independent observation clock `now`.
// Agent wait time (`tool_calls.duration_ms`) and owner wait time (`session_stats.user_wait_ms`)
// are computed separately.
loop_outcome_measure_from_db :: proc(
	db: ^sq.DB,
	finding: Finding,
	pre_from, pre_to, post_from, post_to, now: i64,
	runtime_id: string = "",
	scope: Maybe(Memory_Scope) = nil,
	allocator := context.temp_allocator,
) -> (m: Loop_Outcome_Measurement, err: string) {
	if db == nil do return {}, strings.clone("nil database", allocator)
	if now <= 0 do return {}, strings.clone("independent observation clock required", allocator)
	if pre_from < 0 || pre_to <= pre_from do return {}, strings.clone("invalid before window", allocator)
	if post_from < 0 || post_to <= post_from do return {}, strings.clone("invalid after window", allocator)
	if pre_to > post_from do return {}, strings.clone("before and after windows overlap", allocator)
	if pre_to > now || post_to > now do return {}, strings.clone("future watermark beyond observation clock", allocator)
	if pre_to > max(i64) / 1000 || post_to > max(i64) / 1000 do return {}, strings.clone("timestamp overflow", allocator)

	class, needle, key_ok := loop_outcome_parse_target(finding.target.key)
	if !key_ok do return {}, strings.clone("unsupported target key", allocator)

	c := loop_fix_current(finding)
	frozen := c >= 0 && finding.attempts[c].outcome.frozen_at != 0
	if frozen {
		fa := finding.attempts[c]
		if pre_from != fa.outcome.pre.from || pre_to != fa.outcome.pre.to {
			return {}, strings.clone("before window does not match frozen baseline", allocator)
		}
	}

	if berr := sq.exec(db, "BEGIN DEFERRED"); berr != "" {
		return {}, fmt.aprintf("loop outcome: %s", berr, allocator = allocator)
	}
	defer sq.rollback(db)

	// Probe optional session_stats columns separately so schema-v10 DBs (no agent_role) still
	// compute owner_time_ms_delta when filters.role is empty, while role filtering fails closed.
	has_owner_wait_cols, has_agent_role := false, false
	{
		st, perr := sq.prepare(db, `SELECT
			COALESCE(SUM(CASE WHEN name IN ('source_path', 'user_wait_ms', 'date_ts') THEN 1 ELSE 0 END), 0),
			COALESCE(SUM(CASE WHEN name = 'agent_role' THEN 1 ELSE 0 END), 0)
			FROM pragma_table_info('session_stats')`)
		if perr != "" do return {}, fmt.aprintf("loop outcome: %s", perr, allocator = allocator)
		defer sq.finalize(st)
		if prc := sq.step(st); prc != sq.ROW {
			return {}, fmt.aprintf("loop outcome: session_stats probe: %s", string(sq.errmsg(db)), allocator = allocator)
		}
		has_owner_wait_cols = sq.column_int64(st, 0) == 3
		has_agent_role = sq.column_int64(st, 1) == 1
	}
	if finding.target.filters.role != "" && !has_agent_role {
		return {}, strings.clone("loop outcome: session_stats missing agent_role for role filter", allocator)
	}

	// Build detector-matched scoped CTE (`ai-19`): shadowing `sources` guarantees bridge dedup
	// only deduplicates Claude rows against in-scope Pi twins.
	binds := make([dynamic]string, 0, 12, context.temp_allocator)
	append(&binds, "", "", "", "") // ?1=pre_from_ms, ?2=pre_to_ms, ?3=post_from_ms, ?4=post_to_ms
	sb := strings.builder_make(context.temp_allocator)
	if sc, scoped := scope.?; scoped {
		_ = memory_append_sources_scope_where(&sb, &binds, sc)
	}
	if finding.target.filters.harness != "" {
		append(&binds, finding.target.filters.harness)
		fmt.sbprintf(&sb, " AND s.harness = ?%d", len(binds))
	}
	if finding.target.filters.role != "" {
		append(&binds, finding.target.filters.role)
		fmt.sbprintf(&sb, " AND EXISTS (SELECT 1 FROM session_stats ss WHERE ss.source_path = s.path AND ss.agent_role = ?%d)", len(binds))
	}
	prefix := fmt.tprintf("WITH sources AS (SELECT s.* FROM main.sources s WHERE 1%s) ", strings.to_string(sb))

	pre_from_ms, pre_to_ms := pre_from * 1000, pre_to * 1000
	post_from_ms, post_to_ms := post_from * 1000, post_to * 1000

	sql := fmt.tprintf(`%sSELECT tc.ts_ms, tc.is_error, tc.is_polling, tc.dur_reliable, tc.duration_ms,
		COALESCE(tl.val, ''), COALESCE(op.val, ''), COALESCE(es.val, '')
		FROM tool_calls tc
		JOIN sources s ON s.source_id = tc.source_id
		LEFT JOIN tool_strings tl ON tl.id = tc.tool_id
		LEFT JOIN tool_strings op ON op.id = tc.op_id
		LEFT JOIN tool_strings es ON es.id = tc.err_sig_id
		WHERE ((tc.ts_ms >= ?1 AND tc.ts_ms < ?2) OR (tc.ts_ms >= ?3 AND tc.ts_ms < ?4))
		  AND %s`, prefix, TOOL_CALLS_DEDUP_PREDICATE_SQL)
	st, perr := sq.prepare(db, sql)
	if perr != "" do return {}, fmt.aprintf("loop outcome: %s", perr, allocator = allocator)
	defer sq.finalize(st)
	sq.bind_int64(st, 1, pre_from_ms)
	sq.bind_int64(st, 2, pre_to_ms)
	sq.bind_int64(st, 3, post_from_ms)
	sq.bind_int64(st, 4, post_to_ms)
	for b, i in binds[4:] do sq.bind_text(st, i + 5, b)

	rows := make([dynamic]Outcome_Row, 0, 128, context.temp_allocator)
	rc: i32
	for rc = sq.step(st); rc == sq.ROW; rc = sq.step(st) {
		ts_ms := sq.column_int64(st, 0)
		append(&rows, Outcome_Row{
			is_post = ts_ms >= post_from_ms,
			is_error = sq.column_int64(st, 1) == 1,
			is_polling = sq.column_int64(st, 2) == 1,
			dur_reliable = sq.column_int64(st, 3) == 1,
			duration_ms = sq.column_int64(st, 4),
			tool = sq.column_text(st, 5, context.temp_allocator),
			op = sq.column_text(st, 6, context.temp_allocator),
			err_sig = sq.column_text(st, 7, context.temp_allocator),
		})
	}
	if rc != sq.DONE {
		return {}, fmt.aprintf("loop outcome: scan: %s", string(sq.errmsg(db)), allocator = allocator)
	}

	target_tools := make(map[string]bool, max(4, len(finding.target.tools)), context.temp_allocator)
	for tl in finding.target.tools do target_tools[tl] = true

	m.pre = {from = pre_from, to = pre_to}
	m.post = {from = post_from, to = post_to}
	c_pre := Fix_Window{from = pre_from, to = pre_to}
	c_post := Fix_Window{from = post_from, to = post_to}
	pre_agent_wait_ms, post_agent_wait_ms: i64

	switch class {
	case .Err:
		treated_tools := make(map[string]bool, max(4, len(finding.target.tools)), context.temp_allocator)
		if len(finding.target.tools) > 0 {
			for tl in finding.target.tools do treated_tools[tl] = true
		} else {
			for r in rows {
				if r.is_error && r.err_sig == needle && r.tool != "" {
					treated_tools[r.tool] = true
				}
			}
		}
		for r in rows {
			in_treated := treated_tools[r.tool] || (len(treated_tools) == 0 && r.is_error && r.err_sig == needle)
			if in_treated {
				tw := r.is_post ? &m.post : &m.pre
				tw.opportunities += 1
				if r.is_error && r.err_sig == needle {
					tw.hits += 1
					if r.dur_reliable && r.duration_ms >= 0 && r.duration_ms <= TOOL_CALL_MAX_RELIABLE_DURATION_MS {
						if r.is_post do post_agent_wait_ms += r.duration_ms
						else do pre_agent_wait_ms += r.duration_ms
					}
				}
			} else if r.err_sig != needle {
				cw := r.is_post ? &c_post : &c_pre
				cw.opportunities += 1
				if r.is_error && r.err_sig != "" && !loop_normal_work(r.err_sig) {
					cw.hits += 1
				}
			}
		}
	case .Poll:
		for r in rows {
			tool_ok := len(target_tools) == 0 || target_tools[r.tool]
			if r.op == needle && tool_ok {
				tw := r.is_post ? &m.post : &m.pre
				tw.opportunities += 1
				if r.is_polling {
					tw.hits += 1
					if r.dur_reliable && r.duration_ms >= 0 && r.duration_ms <= TOOL_CALL_MAX_RELIABLE_DURATION_MS {
						if r.is_post do post_agent_wait_ms += r.duration_ms
						else do pre_agent_wait_ms += r.duration_ms
					}
				}
			} else if tool_ok && r.op != "" && r.op != needle {
				cw := r.is_post ? &c_post : &c_pre
				cw.opportunities += 1
				if r.is_polling {
					cw.hits += 1
				}
			}
		}
	case .Slow:
		Slow_Ctrl_Agg :: struct {
			sum_z: f64,
			count: int,
		}
		t_pre_sum, t_post_sum: f64
		t_pre_n, t_post_n: int
		ctrl_pre := make(map[string]Slow_Ctrl_Agg, 16, context.temp_allocator)
		for r in rows {
			if !r.dur_reliable || r.is_polling || !tc_is_shell_tool(r.tool) ||
			   r.duration_ms < 0 || r.duration_ms > TOOL_CALL_MAX_RELIABLE_DURATION_MS {
				continue
			}
			tool_ok := len(target_tools) == 0 || target_tools[r.tool]
			z := math.ln(f64(r.duration_ms) + LOOP_SLOW_LOG_FLOOR_MS)
			if r.op == needle && tool_ok {
				if r.is_post {
					t_post_sum += z
					t_post_n += 1
					post_agent_wait_ms += r.duration_ms
				} else {
					t_pre_sum += z
					t_pre_n += 1
					pre_agent_wait_ms += r.duration_ms
				}
			} else if !r.is_post && tool_ok && r.op != "" && r.op != needle {
				_, agg, _, _ := map_entry(&ctrl_pre, r.op)
				agg.sum_z += z
				agg.count += 1
				c_pre.opportunities += 1
			}
		}
		m.pre.opportunities = t_pre_n
		m.pre.hits = 0
		if t_pre_n > 0 do m.pre.log_ms_mean = t_pre_sum / f64(t_pre_n)
		m.post.opportunities = t_post_n
		m.post.hits = 0
		if t_post_n > 0 do m.post.log_ms_mean = t_post_sum / f64(t_post_n)
		c_pre.hits = 0
		c_pre.log_ms_mean = 0 // exact within-op centered baseline

		ctrl_post_resid_sum: f64
		for r in rows {
			if !r.is_post || !r.dur_reliable || r.is_polling || !tc_is_shell_tool(r.tool) ||
			   r.duration_ms < 0 || r.duration_ms > TOOL_CALL_MAX_RELIABLE_DURATION_MS {
				continue
			}
			tool_ok := len(target_tools) == 0 || target_tools[r.tool]
			if !tool_ok || r.op == "" || r.op == needle do continue
			agg, has_pre := ctrl_pre[r.op]
			if !has_pre || agg.count <= 0 do continue
			z := math.ln(f64(r.duration_ms) + LOOP_SLOW_LOG_FLOOR_MS)
			ctrl_post_resid_sum += z - (agg.sum_z / f64(agg.count))
			c_post.opportunities += 1
		}
		c_post.hits = 0
		if c_post.opportunities > 0 {
			val := ctrl_post_resid_sum / f64(c_post.opportunities)
			if math.abs(val) < 1e-12 do val = 0
			c_post.log_ms_mean = val
		}
	}

	m.agent_wait_ms_delta = post_agent_wait_ms - pre_agent_wait_ms

	// Separate owner wait time from agent tool duration, excluding Claude bridge mirror sessions.
	if has_owner_wait_cols {
		osql := fmt.tprintf(`%sSELECT
			COALESCE(SUM(CASE WHEN ss.date_ts >= ?1 AND ss.date_ts < ?2 AND ss.user_wait_ms > 0 THEN ss.user_wait_ms ELSE 0 END), 0),
			COALESCE(SUM(CASE WHEN ss.date_ts >= ?3 AND ss.date_ts < ?4 AND ss.user_wait_ms > 0 THEN ss.user_wait_ms ELSE 0 END), 0)
			FROM session_stats ss
			JOIN sources s ON s.path = ss.source_path
			WHERE ((ss.date_ts >= ?1 AND ss.date_ts < ?2) OR (ss.date_ts >= ?3 AND ss.date_ts < ?4))
			  AND NOT (%s)`, prefix, TOOL_CALLS_MIRROR_SESSION_PREDICATE_SQL)
		ost, oerr := sq.prepare(db, osql)
		if oerr != "" do return {}, fmt.aprintf("loop outcome: owner wait: %s", oerr, allocator = allocator)
		defer sq.finalize(ost)
		sq.bind_int64(ost, 1, pre_from)
		sq.bind_int64(ost, 2, pre_to)
		sq.bind_int64(ost, 3, post_from)
		sq.bind_int64(ost, 4, post_to)
		for b, i in binds[4:] do sq.bind_text(ost, i + 5, b)
		if orc := sq.step(ost); orc != sq.ROW {
			return {}, fmt.aprintf("loop outcome: owner wait: %s", string(sq.errmsg(db)), allocator = allocator)
		}
		pre_owner_ms := sq.column_int64(ost, 0)
		post_owner_ms := sq.column_int64(ost, 1)
		m.owner_time_ms_delta = post_owner_ms - pre_owner_ms
	}

	// Bind evaluation to the finding's active merged fix attempt (if any) and reconcile
	// uniformly against any frozen baseline across all classes (.Err, .Poll, .Slow).
	merged_sha := ""
	merged_at: i64 = 0
	live: Fix_Live
	prior_post_to: i64 = 0
	if c >= 0 {
		a := finding.attempts[c]
		merged_sha = a.merged_sha
		merged_at = a.merged_at
		live = a.live
		if len(a.outcome.verdicts) == 1 {
			prior_post_to = a.outcome.verdicts[0].post.to
		}
		if frozen {
			m.pre = a.outcome.pre
			if a.outcome.has_control {
				m.has_control = true
				m.control_pre = a.outcome.control_pre
				m.control_post = c_post
			} else {
				m.has_control = false
				m.control_pre = {}
				m.control_post = {}
			}
		}
	}
	if !frozen {
		if c_pre.opportunities > 0 {
			m.has_control = true
			m.control_pre = c_pre
			m.control_post = c_post
		} else {
			m.has_control = false
			m.control_pre = {}
			m.control_post = {}
		}
	}

	eval := loop_outcome_evaluate(Loop_Outcome_Input{
		finding_target_key = finding.target.key,
		merged_sha = merged_sha,
		merged_at = merged_at,
		live = live,
		pre = m.pre,
		post = m.post,
		control_pre = m.control_pre,
		control_post = m.control_post,
		has_control = m.has_control,
		evidence_commit = merged_sha,
		evidence_target = finding.target.key,
		runtime_id = runtime_id,
		now = now,
		prior_post_to = prior_post_to,
		agent_wait_ms_delta = m.agent_wait_ms_delta,
		owner_time_ms_delta = m.owner_time_ms_delta,
	}, allocator)

	m.diff_per_1k = eval.diff_per_1k
	m.has_diff = eval.has_diff
	m.recommended_verdict = eval.recommended_verdict
	m.why = eval.why
	m.refusal_reason = eval.refusal_reason
	m.evidence = {
		control_post = m.control_post,
		has_control = m.has_control,
		evidence_commit = strings.clone(merged_sha, allocator),
		evidence_target = strings.clone(finding.target.key, allocator),
		runtime_id = strings.clone(runtime_id, allocator),
		agent_wait_ms_delta = m.agent_wait_ms_delta,
		owner_time_ms_delta = m.owner_time_ms_delta,
	}
	return m, ""
}
