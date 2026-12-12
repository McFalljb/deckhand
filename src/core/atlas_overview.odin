package core

// Atlas Control Center overview & live state sync.
//
// - atlas_live_state_sync(): called from core_tick_body(); updates state.atlas_pending and
//   state.memory_indexing strictly from in-memory counters (ZERO disk I/O).
// - Atlas_Overview (command type "atlas_overview", who = .User, read-only, q3 = true):
//   returns a single compact JSON snapshot of pending approval counts, 24h review token budget,
//   7-day review & mod undo circuit breakers, memory index stats, and existing quick-open paths.

import "core:fmt"
import "core:os"
import "core:strings"
import "core:time"

Atlas_Overview :: struct {}

// Syncs state.atlas_pending, state.memory_indexing, state.memory_sync_gen,
// state.review_provider_error, and state.auth_paused_model from in-memory state only (zero disk I/O).
atlas_live_state_sync :: proc() {
	pending := mod_pending_count_fast() + rule_pending_count_fast() + pending_proposals_count_fast()
	indexing := memory_sync_is_running()
	sync_gen := memory_sync_completed_gen()
	hh := atlas_health_snapshot(context.temp_allocator)
	rev_err := hh.paused ? hh.reason : ""
	apm := hh.auth_paused_model
	if state.atlas_pending != pending || state.memory_indexing != indexing || state.memory_sync_gen != sync_gen || state.review_provider_error != rev_err || state.auth_paused_model != apm {
		state.atlas_pending = pending
		state.memory_indexing = indexing
		state.memory_sync_gen = sync_gen
		delete(state.review_provider_error)
		state.review_provider_error = rev_err != "" ? strings.clone(rev_err) : ""
		delete(state.auth_paused_model)
		state.auth_paused_model = apm != "" ? strings.clone(apm) : ""
		window_state_changed()
	}
}

@(private = "file")
existing_path :: proc(p: string) -> string {
	if p == "" || !os.exists(p) do return ""
	return p
}

atlas_overview_apply :: proc(c: Atlas_Overview, caller: Caller) -> (Result, bool) {
	pending_mods := mod_pending_count_refresh()
	pending_rules := rule_pending_count_refresh()
	pending_proposals := pending_proposals_refresh()
	_ = atlas_cases_refresh()
	draft_skills := skill_draft_count()
	total_pending := pending_mods + pending_rules + pending_proposals

	// Keep live state fields in sync whenever overview is queried.
	indexing, docs, chunks, db_bytes := memory_index_stats_read()
	if state.atlas_pending != total_pending || state.memory_indexing != indexing {
		state.atlas_pending = total_pending
		state.memory_indexing = indexing
		window_state_changed()
	}

	budget_used, _ := review_budget_used_24h()
	budget_sessions := review_budget_sessions_24h()
	budget_limit := review_daily_budget()
	budget_rem := max(0, budget_limit - budget_used)

	rev_cb := review_check_circuit_breaker(apply_pause = false)
	mod_cb := mod_check_circuit_breaker(apply_pause = false)
	learned, _ := weekly_learned_list(context.temp_allocator)

	notes_root := memory_notes_root_dir(context.temp_allocator)
	user_md := ""
	memory_md := ""
	forgotten_md := ""
	review_prompt_md := ""
	// The markdown curator report is gone: `curator_report_md` stays in the JSON (grow-only) but is
	// always "" so a stale curator-latest.md is never presented as current. Live counts are in
	// `curator_inventory` (with the ts of the weekly pass that computed them).
	curator_report_md := ""
	if notes_root != "" {
		user_md = existing_path(fmt.tprintf("%s/memory/USER.md", notes_root))
		memory_md = existing_path(fmt.tprintf("%s/memory/MEMORY.md", notes_root))
		forgotten_md = existing_path(fmt.tprintf("%s/memory/FORGOTTEN.md", notes_root))
		review_prompt_md = existing_path(review_prompt_path(context.temp_allocator))
	}
	mods_dir := existing_path(mod_mods_dir(context.temp_allocator))

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"pending_mods":%d,"pending_rules":%d,"pending_proposals":%d,"draft_skills":%d,"total_pending":%d`,
		pending_mods, pending_rules, pending_proposals, draft_skills, total_pending)
	fmt.sbprintf(&b, `,"review_budget":{{"used_24h":%d,"daily_limit":%d,"remaining":%d,"sessions_24h":%d}}`,
		budget_used, budget_limit, budget_rem, budget_sessions)
	fmt.sbprintf(&b, `,"review_circuit":{{"tripped":%v,"undo_rate":%.4f,"total_agent_changes":%d,"reverted_changes":%d,"dismiss_tripped":%v,"dismiss_decided_7d":%d,"dismiss_dismissed_7d":%d,"dismiss_rate_pct":%.2f`,
		rev_cb.tripped, rev_cb.undo_rate, rev_cb.total_agent_changes, rev_cb.reverted_changes,
		rev_cb.dismiss_tripped, rev_cb.decided_proposals, rev_cb.dismissed_proposals, rev_cb.dismissal_rate * 100.0)
	if rev_cb.reason != "" {
		strings.write_string(&b, `,"reason":`)
		json_quote(&b, rev_cb.reason)
	}
	strings.write_byte(&b, '}')
	fmt.sbprintf(&b, `,"mod_circuit":{{"tripped":%v,"undo_rate":%.4f,"total_changes":%d,"reverted_changes":%d}}`,
		mod_cb.tripped, mod_cb.undo_rate, mod_cb.total_agent_changes, mod_cb.reverted_changes)
	fmt.sbprintf(&b, `,"memory":{{"indexing":%v,"docs":%d,"chunks":%d,"db_bytes":%d}}`,
		indexing, docs, chunks, db_bytes)
	// The curator's north-star metrics, the native-memory import and routing telemetry were removed
	// (loop v4 X2), as was pattern synthesis: their fields stay on the wire, always zero.
	strings.write_string(&b, `,"north_star":{"sessions_7d":0,"err_streak_pct_7d":0.00,"retry_streak_pct_7d":0.00,"interrupts_per_session_7d":0.0000,"recall_hits_7d":0,"recall_decay_candidates":0}`)
	strings.write_string(&b, `,"native_import":{"scanned_ts":0,"claude_files":0,"codex_files":0,"total_items":0,"new_items":0,"already_covered":0,"skipped_unsafe":0}`)
	strings.write_string(&b, `,"synthesis_last_ts":0,"synthesis_eligible_clusters":0,"synthesis_active":false`)
	strings.write_string(&b, `,"routing_recommendations_count":0,"routing_top_recommendation":""`)
	hh := atlas_health_snapshot(context.temp_allocator)
	if hh.paused && hh.reason != "" {
		strings.write_string(&b, `,"review_provider_error":`)
		json_quote(&b, hh.reason)
	}
	if hh.auth_paused_model != "" {
		strings.write_string(&b, `,"auth_paused_model":`)
		json_quote(&b, hh.auth_paused_model)
	}
	fmt.sbprintf(&b, `,"harness_health":{{"paused":%v,"model":`, hh.paused)
	json_quote(&b, hh.model)
	strings.write_string(&b, `,"auth_paused_model":`)
	json_quote(&b, hh.auth_paused_model)
	strings.write_string(&b, `,"kind":`)
	json_quote(&b, hh.kind)
	strings.write_string(&b, `,"reason":`)
	json_quote(&b, hh.reason)
	fmt.sbprintf(&b, `,"consecutive_failures":%d,"since_ts":%d}}`, hh.consecutive_failures, hh.since_ts)
	strings.write_string(&b, `,"weekly_learned":[`)
	wl_written := 0
	#reverse for wl in learned {
		if wl_written > 0 do strings.write_byte(&b, ',')
		wl_written += 1
		strings.write_string(&b, `{"id":`); json_quote(&b, wl.id)
		strings.write_string(&b, `,"text":`); json_quote(&b, wl.text)
		strings.write_string(&b, `,"why":`); json_quote(&b, wl.why)
		strings.write_string(&b, `,"kind":`); json_quote(&b, wl.kind)
		strings.write_string(&b, `,"project":`); json_quote(&b, wl.project)
		fmt.sbprintf(&b, `,"ts":%d,"change_id":%d}}`, wl.ts, wl.change_id)
	}
	strings.write_byte(&b, ']')
	inv, _ := atlas_cases_curator_inventory()
	strings.write_string(&b, `,"curator_inventory":`)
	atlas_cases_write_inventory_json(&b, inv)
	all_cases, _ := atlas_cases_list("", "", context.temp_allocator)
	strings.write_string(&b, `,"receipts":`)
	atlas_cases_write_receipts_json(&b, all_cases[:], time.time_to_unix(time.now()))
	strings.write_string(&b, `,"verifying":`)
	atlas_cases_write_verifying_json(&b, all_cases[:], time.time_to_unix(time.now()))
	strings.write_string(&b, `,"paths":{"user_md":`)
	json_quote(&b, user_md)
	strings.write_string(&b, `,"memory_md":`)
	json_quote(&b, memory_md)
	strings.write_string(&b, `,"forgotten_md":`)
	json_quote(&b, forgotten_md)
	strings.write_string(&b, `,"review_prompt_md":`)
	json_quote(&b, review_prompt_md)
	strings.write_string(&b, `,"curator_report_md":`)
	json_quote(&b, curator_report_md)
	strings.write_string(&b, `,"mods_dir":`)
	json_quote(&b, mods_dir)
	strings.write_string(&b, "}}")
	return {ok = true, data = strings.to_string(b)}, false
}
