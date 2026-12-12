package core

import "core:time"

// Shared Safety Dial, master switches, and emergency pause controls (#191 item 6 / #192 Step 4).
//
// Stored in State.settings so they replicate automatically to the window and paired web clients
// (state_wire.odin) and persist in workspace.json (persist.odin) with backward-compatible
// defaults (.Balanced for all dials, false for master switches and pauses).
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
		review_quality_set_auto_paused(false)
		return {ok = true}, true
	}
	// Resuming must clear a tripped undo or dismissal circuit breaker even if
	// learning_paused was still false (for example, when Inbox dismissals crossed
	// the threshold before a review_run applied learning_paused = true).
	was_paused := state.settings.learning_paused
	cb_tripped := review_check_circuit_breaker(apply_pause = false).tripped
	if !was_paused && !cb_tripped do return {ok = true}, false
	if core_separate && was_paused do atlas_case_reject()
	state.settings.learning_paused = false
	now_unix := time.now()._nsec / 1_000_000_000
	latest_q, _, _ := review_quality_reset_store(now_unix)
	latest := max(ledger_latest_change_ts(), latest_q)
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
