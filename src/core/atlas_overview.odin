package core

// Atlas Control Center overview & live state sync.
//
// - atlas_live_state_sync(): called from core_tick_body(); updates state.atlas_pending and
//   state.memory_indexing strictly from in-memory counters (ZERO disk I/O).

import "core:fmt"
import "core:os"
import "core:strings"

Atlas_Overview :: struct {}

atlas_live_state_sync :: proc() {
	pending := mod_pending_count_fast() + pending_proposals_count_fast()
	indexing := memory_sync_is_running()
	sync_gen := memory_sync_completed_gen()
	if state.atlas_pending != pending || state.memory_indexing != indexing || state.memory_sync_gen != sync_gen {
		// a proposal or mod came or went, or a memory sync finished: bump only the affected Atlas part(s)
		parts: Ui_Cp_Parts
		if state.atlas_pending != pending do parts += {.Atlas_Proposals, .Atlas_Mods}
		if state.memory_sync_gen != sync_gen do parts += {.Atlas_Memory}
		if parts != {} do ui_control_plane_bump(parts)
		state.atlas_pending = pending
		state.memory_indexing = indexing
		state.memory_sync_gen = sync_gen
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
	pending_proposals := pending_proposals_refresh()
	draft_skills := skill_draft_count()
	total_pending := pending_mods + pending_proposals

	// Keep live state fields in sync whenever overview is queried.
	indexing, docs, chunks, db_bytes := memory_index_stats_read()
	if state.atlas_pending != total_pending || state.memory_indexing != indexing {
		if state.atlas_pending != total_pending do ui_control_plane_bump({.Atlas_Proposals, .Atlas_Mods})
		state.atlas_pending = total_pending
		state.memory_indexing = indexing
		window_state_changed()
	}

	mod_cb := mod_check_circuit_breaker(apply_pause = false)

	notes_root := memory_notes_root_dir(context.temp_allocator)
	user_md := ""
	memory_md := ""
	forgotten_md := ""
	if notes_root != "" {
		user_md = existing_path(fmt.tprintf("%s/memory/USER.md", notes_root))
		memory_md = existing_path(fmt.tprintf("%s/memory/MEMORY.md", notes_root))
		forgotten_md = existing_path(fmt.tprintf("%s/memory/FORGOTTEN.md", notes_root))
	}
	mods_dir := existing_path(mod_mods_dir(context.temp_allocator))

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"pending_mods":%d,"pending_proposals":%d,"draft_skills":%d,"total_pending":%d`,
		pending_mods, pending_proposals, draft_skills, total_pending)
	fmt.sbprintf(&b, `,"mod_circuit":{{"tripped":%v,"undo_rate":%.4f,"total_changes":%d,"reverted_changes":%d}}`,
		mod_cb.tripped, mod_cb.undo_rate, mod_cb.total_agent_changes, mod_cb.reverted_changes)
	fmt.sbprintf(&b, `,"memory":{{"indexing":%v,"docs":%d,"chunks":%d,"db_bytes":%d}}`,
		indexing, docs, chunks, db_bytes)
	strings.write_string(&b, `,"paths":{"user_md":`)
	json_quote(&b, user_md)
	strings.write_string(&b, `,"memory_md":`)
	json_quote(&b, memory_md)
	strings.write_string(&b, `,"forgotten_md":`)
	json_quote(&b, forgotten_md)
	strings.write_string(&b, `,"mods_dir":`)
	json_quote(&b, mods_dir)
	strings.write_string(&b, "}}")
	return {ok = true, data = strings.to_string(b)}, false
}
