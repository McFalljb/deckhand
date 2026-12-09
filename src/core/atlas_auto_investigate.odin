package core

// Opt-in background auto-investigation (Self-Improving Harness v3, PR 4). Off by default
// (`settings.atlas_auto_investigate`, switched only by this Mac's user) and without UI. It is
// propose-only: a launch is one ordinary Investigator run (priority 3 on the shared Atlas runner,
// behind on-demand investigations and /learn) whose finding can only stage an Inbox proposal.
// A launch needs ALL of: learning active, Harness Health not paused for the investigator model,
// no auto-investigation in the rolling 24h, daily budget headroom, and an eligible Case (a
// core-stamped papercut Case or a tier-1 Harness / MCP Breakage Case that is not muted, not
// change_ready / applied / investigating / closed, and seen again since its last investigation).

import "core:fmt"
import "core:strings"
import "core:time"

Set_Atlas_Auto_Investigate :: struct {
	on: bool,
}

ATLAS_AUTO_INVESTIGATE_CHECK_S :: 300 // core-thread eligibility check at most every 5 minutes

@(private = "file")
atlas_auto_last_check_s: i64
@(private = "file")
atlas_auto_last_launch_s: i64 // in-memory guard on top of the persisted per-day budget count

apply_set_atlas_auto_investigate :: proc(c: Set_Atlas_Auto_Investigate) -> (Result, bool) {
	if !c.on {
		// Turning it off cancels auto runs still waiting in the queue (a run an on-demand request
		// joined was promoted to on-demand priority and keeps going).
		atlas_runner_cancel_where(proc(r: ^Review_Async_Run) -> bool { return r.priority == .Auto_Investigate })
	}
	if state.settings.atlas_auto_investigate == c.on do return {ok = true}, false
	state.settings.atlas_auto_investigate = c.on
	return {ok = true}, true
}

// Releases the in-memory once-a-day guard when the auto run spent nothing (evicted, cancelled,
// refused at dequeue, no evidence, failed reservation or spawn). Core thread only.
@(private = "package")
atlas_auto_investigate_release_guard :: proc() {
	atlas_auto_last_launch_s = 0
}

atlas_auto_investigate_reset_for_test :: proc() {
	atlas_auto_last_check_s = 0
	atlas_auto_last_launch_s = 0
}

@(private = "package")
atlas_auto_investigate_case_eligible :: proc(cs: Atlas_Case) -> bool {
	papercut := cs.source_kind == "papercut" && cs.core_stamped && !cs.unverified_source
	breakage := cs.severity_tier == ATLAS_CASE_TIER_BREAKAGE
	if !papercut && !breakage do return false
	if !atlas_case_is_open_status(cs.status) do return false
	if cs.status == "change_ready" || cs.status == "applied" || cs.status == "investigating" do return false
	// New evidence since the last investigation: last_seen_ts is the newest actual occurrence /
	// report (updated_ts also moves with total tool-call counts, so it is not evidence).
	if cs.last_investigated_ts > 0 && cs.last_seen_ts <= cs.last_investigated_ts do return false
	muted, _, _, _, merr := rejection_case_is_muted(cs.case_id, cs.current_rate, severity_tier = cs.severity_tier, read_only = true)
	return merr == "" && !muted
}

// Returns the Case to auto-investigate now, or ok=false with the reason nothing may launch.
@(private = "package")
atlas_auto_investigate_pick :: proc(now_s: i64) -> (pick: Atlas_Case, ok: bool, reason: string) {
	if !state.settings.atlas_auto_investigate do return {}, false, "auto-investigation is off"
	if !atlas_learning_active() do return {}, false, "Atlas learning is off or paused"
	model := investigator_effective_model()
	if model == "" do return {}, false, "no investigator model"
	if atlas_health_is_paused_for(model) do return {}, false, "Harness Health is paused for the investigator model"
	if atlas_auto_last_launch_s > 0 && now_s - atlas_auto_last_launch_s < 24 * 3600 do return {}, false, "an auto-investigation already launched in the last 24h"
	if review_budget_auto_investigations_24h(review_budget_path()) >= ATLAS_AUTO_INVESTIGATE_PER_DAY do return {}, false, "an auto-investigation already ran in the last 24h"
	used, berr := review_budget_used_24h()
	if berr != "" do return {}, false, fmt.tprintf("review budget error: %s", berr)
	if used + INVESTIGATE_PROMPT_MAX_BYTES / 4 + ATLAS_AUTO_INVESTIGATE_HEADROOM_TOKENS > review_daily_budget() do return {}, false, "not enough daily budget headroom"
	cases, lerr := atlas_cases_list("", "", context.temp_allocator)
	if lerr != "" do return {}, false, lerr
	for cs in cases {
		if !atlas_auto_investigate_case_eligible(cs) do continue
		// Most severe tier first, then the most recently changed Case.
		if !ok || cs.severity_tier < pick.severity_tier || (cs.severity_tier == pick.severity_tier && cs.updated_ts > pick.updated_ts) {
			pick, ok = cs, true
		}
	}
	if !ok do return {}, false, "no eligible Case"
	return pick, true, ""
}

// Core-thread tick (from review_idle_tick): launches at most one auto-investigation when every
// condition holds. Returns the launched case_id ("" when nothing launched).
@(private = "package")
atlas_auto_investigate_tick :: proc(now_s: i64 = 0, force := false) -> string {
	if !state.settings.atlas_auto_investigate do return ""
	now := now_s != 0 ? now_s : time.now()._nsec / 1_000_000_000
	if !force && atlas_auto_last_check_s != 0 && now - atlas_auto_last_check_s < ATLAS_AUTO_INVESTIGATE_CHECK_S do return ""
	atlas_auto_last_check_s = now
	cs, ok, _ := atlas_auto_investigate_pick(now)
	if !ok || investigate_preflight() != "" do return ""
	queue_key := fmt.tprintf("investigate:%s", cs.case_id)
	if _, queued := atlas_runner_position(queue_key); queued do return ""
	det, pid := "", ""
	if d, k, pk_ok := investigate_case_problem_key(cs); pk_ok {
		det = d
		pid = atlas_problem_id(d, k, context.temp_allocator)
	}
	sc, serr := memory_resolve_search_scope(Caller{kind = .Internal}, Memory_Search{all_accounts = true})
	if serr != "" do return ""
	r, _, berr := investigate_build_run(cs, true, pid, det, sc, true)
	if berr != "" do return ""
	if began, _ := atlas_cases_begin_investigation(cs.case_id); !began {
		atlas_runner_finalize_unstarted(r, "case refused", emit = false)
		return ""
	}
	// Set before submitting: a run refused or finalized during submit releases the guard itself.
	atlas_auto_last_launch_s = now
	if _, _, qerr := atlas_runner_submit(r, .Auto_Investigate, queue_key, 0); qerr != "" {
		atlas_auto_last_launch_s = 0
		_, _ = atlas_cases_end_investigation(cs.case_id, "", "", "", "")
		return ""
	}
	return strings.clone(cs.case_id, context.temp_allocator)
}
