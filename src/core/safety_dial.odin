package core

import "core:fmt"
import "core:time"

// Shared Safety Dial, master switches, and emergency pause controls (#191 item 6 / #192 Step 4).
//
// Stored in State.settings so they replicate automatically to the window and paired web clients
// (state_wire.odin) and persist in workspace.json (persist.odin) with backward-compatible
// defaults (.Balanced for all dials, false for master switches and pauses).
//
// Agent access (D16) no longer reads the dials as authority: delegation.odin reads them once, an
// explicit Strict becoming "agents only propose here"; Balanced and Free grant nothing new.
//
// Security invariant:
// - set_safety_dial, set_atlas_learns, and set_mods_enabled are strictly .User_Here (only the
//   local user at this Mac; never agents, control, scripts, mods, hubs, or paired web browsers).
// - set_learning_paused and set_mods_paused are .User (local user and paired web/phone; never
//   agents, control, scripts, mods, or tabs).

Safety_Dial :: enum u8 {
	Balanced, // default (zero value): safe, backward-compatible default
	Strict,
	Free,
}

SAFETY_DIAL_NAMES := [Safety_Dial]string {
	.Balanced = "balanced",
	.Strict   = "strict",
	.Free     = "free",
}

Safety_Area :: enum u8 {
	Mods,
	Atlas_Memory,
	Atlas_Skills,
}

SAFETY_AREA_NAMES := [Safety_Area]string {
	.Mods         = "mods",
	.Atlas_Memory = "atlas_memory",
	.Atlas_Skills = "atlas_skills",
}

Set_Safety_Dial :: struct {
	area:  Safety_Area `cmd:"names=safety_area"`,
	level: Safety_Dial `cmd:"names=safety_dial"`,
}

Set_Atlas_Learns :: struct {
	on: bool,
}

Set_Mods_Enabled :: struct {
	on: bool,
}

Set_Learning_Paused :: struct {
	paused: bool,
}

Set_Mods_Paused :: struct {
	paused: bool,
}

Set_Prompt_Recall :: struct {
	on: bool,
}

Set_Memory_Cross_Project :: struct {
	on: bool,
}

safety_dial_of :: proc(area: Safety_Area) -> Safety_Dial {
	switch area {
	case .Mods:         return state.settings.dial_mods
	case .Atlas_Memory: return state.settings.dial_atlas_memory
	case .Atlas_Skills: return state.settings.dial_atlas_skills
	}
	return .Balanced
}

atlas_learning_active :: proc() -> bool {
	return state.settings.atlas_learns && !state.settings.learning_paused
}

mods_active :: proc() -> bool {
	return state.settings.mods_enabled && !state.settings.mods_paused
}

apply_set_safety_dial :: proc(c: Set_Safety_Dial) -> (Result, bool) {
	switch c.area {
	case .Mods:
		if state.settings.dial_mods == c.level do return {ok = true}, false
		state.settings.dial_mods = c.level
	case .Atlas_Memory:
		if state.settings.dial_atlas_memory == c.level do return {ok = true}, false
		state.settings.dial_atlas_memory = c.level
	case .Atlas_Skills:
		if state.settings.dial_atlas_skills == c.level do return {ok = true}, false
		state.settings.dial_atlas_skills = c.level
	case:
		return fail("unknown safety dial area"), false
	}
	return {ok = true}, true
}

apply_set_atlas_learns :: proc(c: Set_Atlas_Learns) -> (Result, bool) {
	if !c.on do atlas_runner_stop_learning_runs()
	if state.settings.atlas_learns == c.on do return {ok = true}, false
	// Both edges revoke held workers and offers, even between two window flushes.
	if core_separate do atlas_case_reject()
	state.settings.atlas_learns = c.on
	return {ok = true}, true
}

apply_set_mods_enabled :: proc(c: Set_Mods_Enabled) -> (Result, bool) {
	if state.settings.mods_enabled == c.on do return {ok = true}, false
	state.settings.mods_enabled = c.on
	if !c.on {
		mod_host_pause_all()
	} else if !state.settings.mods_paused {
		mod_host_resume()
	}
	return {ok = true}, true
}

apply_set_learning_paused :: proc(c: Set_Learning_Paused, caller: Caller) -> (Result, bool) {
	if !c.paused && caller.kind != .Internal && (caller_from_hub(caller) || caller_from_web(caller)) {
		return fail("only the local user can resume learning"), false
	}
	if c.paused {
		atlas_runner_stop_learning_runs()
		if state.settings.learning_paused do return {ok = true}, false
		if core_separate do atlas_case_reject()
		state.settings.learning_paused = true
		return {ok = true}, true
	}
	// Resuming must clear a tripped undo circuit breaker even if learning_paused was still false.
	was_paused := state.settings.learning_paused
	cb_tripped := review_check_circuit_breaker(apply_pause = false).tripped
	if !was_paused && !cb_tripped do return {ok = true}, false
	if core_separate && was_paused do atlas_case_reject()
	state.settings.learning_paused = false
	now_unix := time.now()._nsec / 1_000_000_000
	latest := ledger_latest_change_ts()
	state.settings.learning_resumed_ts = max(state.settings.learning_resumed_ts, max(now_unix, latest + 1))
	return {ok = true}, true
}

apply_set_mods_paused :: proc(c: Set_Mods_Paused, caller: Caller) -> (Result, bool) {
	if !c.paused && caller.kind != .Internal && (caller_from_hub(caller) || caller_from_web(caller)) {
		return fail("only the local user can resume mods"), false
	}
	if c.paused {
		if state.settings.mods_paused do return {ok = true}, false
		state.settings.mods_paused = true
		mod_host_pause_all()
		return {ok = true}, true
	}
	was_paused := state.settings.mods_paused
	cb_tripped := mod_check_circuit_breaker(apply_pause = false).tripped
	if !was_paused && !cb_tripped do return {ok = true}, false
	state.settings.mods_paused = false
	now_unix := time.now()._nsec / 1_000_000_000
	latest := ledger_latest_change_ts()
	state.settings.mods_resumed_ts = max(state.settings.mods_resumed_ts, max(now_unix, latest + 1))
	if state.settings.mods_enabled {
		mod_host_resume()
	}
	return {ok = true}, true
}

apply_set_prompt_recall :: proc(c: Set_Prompt_Recall) -> (Result, bool) {
	if state.settings.prompt_recall_enabled == c.on do return {ok = true}, false
	state.settings.prompt_recall_enabled = c.on
	return {ok = true}, true
}

apply_set_memory_cross_project :: proc(c: Set_Memory_Cross_Project) -> (Result, bool) {
	if state.settings.memory_cross_project == c.on do return {ok = true}, false
	state.settings.memory_cross_project = c.on
	return {ok = true}, true
}

// ---- learning undo circuit breaker (>30% weekly undo rate) ----

REVIEW_CIRCUIT_BREAKER_MIN_CHANGES :: 5
REVIEW_CIRCUIT_BREAKER_UNDO_RATIO :: 0.30

Review_Circuit_Status :: struct {
	tripped:             bool,
	total_agent_changes: int,
	reverted_changes:    int,
	undo_rate:           f64,
	dismiss_tripped:     bool,
	decided_proposals:   int,
	dismissed_proposals: int,
	dismissal_rate:      f64,
	reason:              string,
}

// Pure read-only structural invariant over Review_Circuit_Status.
@(private = "package")
review_circuit_status_check :: proc(st: Review_Circuit_Status) -> string {
	if st.total_agent_changes < 0 || st.reverted_changes < 0 || st.reverted_changes > st.total_agent_changes {
		return "invalid agent undo counts"
	}
	if st.undo_rate < 0 || st.undo_rate > 1.0 || (st.total_agent_changes == 0 && st.undo_rate != 0) {
		return "invalid undo rate"
	}
	if st.decided_proposals < 0 || st.dismissed_proposals < 0 || st.dismissed_proposals > st.decided_proposals {
		return "invalid proposal decision counts"
	}
	if st.dismissal_rate < 0 || st.dismissal_rate > 1.0 || (st.decided_proposals == 0 && st.dismissal_rate != 0) {
		return "invalid dismissal rate"
	}
	undo_tripped := st.total_agent_changes >= REVIEW_CIRCUIT_BREAKER_MIN_CHANGES && st.undo_rate > REVIEW_CIRCUIT_BREAKER_UNDO_RATIO
	if st.tripped != (undo_tripped || st.dismiss_tripped) do return "circuit breaker tripped flag mismatch"
	if st.tripped && st.reason == "" do return "tripped circuit breaker missing reason"
	if !st.tripped && st.reason != "" do return "untripped circuit breaker has reason"
	return ""
}

// Inspects the shared ledger's .Memory, .Skill, and .Policy changes since max(now - 7d, learning_resumed_ts)
// (excluding user/baseline/papercuts). Trips and auto-pauses learning
// (state.settings.learning_paused = true) when total_agent_changes >= 5 AND undo_rate > 30%.
review_check_circuit_breaker :: proc(apply_pause := true) -> (st: Review_Circuit_Status) {
	now := time.now()._nsec / 1_000_000_000
	window_start := max(now - 7 * 86400, state.settings.learning_resumed_ts)
	total, reverted := ledger_recent_agent_undo_stats(window_start)
	st.total_agent_changes = total
	st.reverted_changes = reverted
	if total > 0 {
		st.undo_rate = f64(reverted) / f64(total)
	}
	undo_tripped := total >= REVIEW_CIRCUIT_BREAKER_MIN_CHANGES && st.undo_rate > REVIEW_CIRCUIT_BREAKER_UNDO_RATIO

	if undo_tripped {
		st.tripped = true
		st.reason = fmt.tprintf("Undo rate exceeded 30%% over last 7 days (%d/%d agent changes undone)", reverted, total)
		if apply_pause {
			was_paused := state.settings.learning_paused
			// Same stop path as a user pause: no queued Atlas run may send transcripts afterwards.
			atlas_runner_stop_learning_runs()
			state.settings.learning_paused = true
			if !was_paused {
				if core_separate do atlas_case_reject()
				persist.gen += 1
				window_state_changed()
				pct := int(st.undo_rate * 100.0 + 0.5)
				notify_atlas_warning(
					"atlas-review-circuit-breaker",
					"Atlas learning paused (high undo rate)",
					fmt.tprintf("%d of %d agent changes (%d%%) undone in the last 7 days (>30%%). Resume in Atlas Settings or via set_learning_paused(false).",
						reverted, total, pct),
				)
			}
		}
	}
	return st
}
