package main

// Atlas async infrastructure:
//   - Atlas_Async_Load built directly on Client_Async (client_async.odin)
//   - Atlas_Resource table driving refresh, arena reset, wire decode, invalidation, and poll
//   - Atlas_Op_Spec table driving non-blocking Atlas actions with derived row mutating state
//   - Atlas_Drawer tagged union unifying all mutually-exclusive inline drawers & confirmations

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:strings"
import "core:sync"
import "core:time"
import "core"

ATLAS_LOAD_TIMEOUT :: 15 * time.Second
ATLAS_ACTION_TIMEOUT :: 30 * time.Second
ATLAS_LOAD_HEADER_DELAY :: 150 * time.Millisecond

Atlas_Async_Load :: struct {
	async:        Client_Async,
	dirty:        bool,   // another refresh was requested while in flight; send one follow-up on completion
	mutated:      bool,   // local row state was mutated while in flight
	header_shown: bool,   // delayed header "Loading…" crossed ATLAS_LOAD_HEADER_DELAY
	err:          string, // heap; short error message if last load failed or timed out
}

Atlas_Resource :: enum u8 {
	Overview,
	Proposals,
	Policies,
	Rejections,
	Mods,
	Instructions,
	Subagents,
	Skills,
	Adoptions,
	Rules,
	Ledger,
	Problems,
	Curator,
	Problem_Occurrences,
	Mem_Browse,
	Mem_Search,
	Mem_Open,
	Findings,
	Cases, // atlas_cases_list include_muted (ui_atlas_cases.odin)
}

ATLAS_STANDARD_RESOURCES :: [15]Atlas_Resource{
	.Overview,
	.Proposals,
	.Rejections,
	.Mods,
	.Instructions,
	.Subagents,
	.Skills,
	.Adoptions,
	.Policies,
	.Rules,
	.Ledger,
	.Problems,
	.Curator,
	.Cases,
	.Findings,
}

Atlas_Resource_Slot :: struct {
	arena:      virtual.Arena,
	arena_init: bool,
	loaded:     bool,
	load:       Atlas_Async_Load,
}

Atlas_Resource_Spec :: struct {
	make_cmd: proc() -> core.Command,
	apply:    proc(r: core.Result),
	label:    string,
}

Atlas_Op_Kind :: enum u8 {
	Policy_Check,
	Policy_Suggest,
	Memory_Curate,
	Memory_Write_Add,
	Memory_Write_Update,
	Memory_Rebuild,
	Ledger_Check,
	Ledger_Undo,
	Ledger_Bulk_Undo,
	Inst_Edit_Refresh,
	Inst_Edit_Create,
	Subprof_Edit_Refresh,
	Subprof_Edit_Create,
	Subprof_Reset,
	Subprof_Patch,
	Subprof_Create,
	Subprof_Clone,
	Subprof_Delete,
	Subprof_Adopt,
	Subprof_Adopt_All,
	Drift_Lint,
	Curator_Run,
	Review_Run,
	Proposal_Triage,
	Weekly_Learned_Undo,
	Policy_Toggle,
	Rejection_Restore,
	Mod_Restart_Safe,
	Mod_Approve,
	Mod_Disable,
	Mod_Revert,
	Skill_Graduate,
	Skill_Archive,
	Skill_Unarchive,
	Skill_Remove,
	Skill_Trust_Assets,
	Skills_Trust_All,
	Skill_Scope,
	Skill_Adopt_Preview,
	Skill_Adopt_Confirm,
	Skills_Adopt_All_Preview,
	Skills_Adopt_All_Confirm,
	Inst_Adopt_Preview,
	Inst_Adopt_Confirm,
	Inst_Set_Mode,
	Rule_Approve,
	Rule_Reject,
	Rule_Prune,
	Health_Retry, // the Harness Health banner's Retry (ui_atlas_banner.odin)
	// Cases & Findings (ui_atlas_cases.odin, ui_atlas_fix_session.odin: atlas_cases_op_spec)
	Finding_Decide,
	Finding_Fix,
	Finding_Stop,
	Finding_Merge_Preview,
	Finding_Merge_Confirm,
	Finding_Revert,
	Case_Mute,
	Case_Unmute,
	Case_Issue_Draft,
	Fix_Session_Preview,
	Fix_Session_Open,
	// Settings › Skills (ui_settings_skills.odin: sp_skill_op_spec)
	Skill_Purge,
	Skill_Removed_Restore, // adoption_restore of a removed skill's backup
	Adoption_Purge,
	// Settings › Subagents (ui_settings_subagents.odin: sp_sub_op_spec)
	Subprof_Archive,
	Subprof_Unarchive,
	Subprof_Purge,
	// Settings › Sessions, Folders & Safety (ui_settings_sections.odin: sp_sections_op_spec)
	Projects_Forget_Missing,
	// Single-flight section actions owned by settings_page_tick, in reply order.
	Agy_Add,
	Overlay_Load,
	Overlay_Mutate,
	Inst_Propose,
	Skill_New,
	Skill_Write,
	Skill_Verify,
	Policy_Save,
	Mod_Check,
}

Atlas_Async_Op :: struct {
	kind:          Atlas_Op_Kind,
	async:         Client_Async,
	pending_req:   u64,       // non-zero when Core replied pending=true and we await Finished_Event
	pending_since: time.Tick,
	pending_sock:  rawptr,
	await_res:     bit_set[Atlas_Resource], // non-empty after ok reply while follow-up resource refresh is in flight
	key:           string, // heap; item id / target / proposal id for per-item in-flight guards
	arg1:          string, // heap; verb / op / label / mode
	arg2:          string, // heap; target / summary / path
	uval:          u64,    // change_id / finding version, etc.
	bval:          bool,   // refresh / next_enabled / broad_projects
}

// Operations on the same non-empty row key interlock, including during a refresh hold.
// None leaves admission to the caller (e.g. single-flight, supersession or a Settings guard).
Atlas_Op_Row :: enum u8 {None, Mod, Skill, Rule, Subprof, Finding}

Atlas_Op_Spec :: struct {
	fail_msg:           string,
	ok_msg:             string,
	invalidates:        bit_set[Atlas_Resource],
	refresh_all:        bool,
	refresh_on_err:     bool,
	hold_until_refresh: bool, // keep derived mutating true after ok reply until invalidated resource refresh lands
	awaits_pending:     bool, // true when Core may answer pending=true and finish via Finished_Event
	silent_err:         bool,
	row:                Atlas_Op_Row,
	settings_timeout:   string, // Settings actions deliver transport errors to on_raw like failed replies
	// Optional hooks:
	//   on_raw: takes full ownership of applying r (including !r.ok / r.pending)
	//   on_done: runs on r.ok && !r.pending; returns true if it already toasted (suppresses ok_msg)
	//   on_fail: runs on !r.ok || r.pending; returns true if it already toasted (suppresses default error toast)
	//   on_timeout: replaces the default timeout error and refresh
	on_timeout: proc(kind: Atlas_Op_Kind),
	on_raw:     proc(r: core.Result, key, arg1, arg2: string, uval: u64, bval: bool) -> bool,
	on_done:    proc(kind: Atlas_Op_Kind, r: core.Result, key, arg1, arg2: string, uval: u64, bval: bool) -> bool,
	on_fail:    proc(kind: Atlas_Op_Kind, r: core.Result, key, arg1, arg2: string, uval: u64, bval: bool) -> bool,
}

// ---- Unified inline drawers (at most one inline confirm/authoring drawer open at a time) ----

Atlas_Drawer_Inst_Adopt :: struct {
	source_path:          string, // heap
	dest_path:            string, // heap
	target:               string, // heap ("global" | "pi" | "claude" | "codex" | "agy" | "copilot")
	harness:              string, // heap
	account:              string, // heap
	digest:               string, // heap
	bytes:                int,
	conflict:             bool,
	has_symlink_ancestor: bool,
	can_archive:          bool,
	archive_source:       bool,
}

Atlas_Drawer_Skill_Adopt :: struct {
	source_path:          string, // heap
	slug:                 string, // heap
	description:          string, // heap
	harness:              string, // heap
	account:              string, // heap
	digest:               string, // heap
	asset_files:          string, // heap
	projects:             string, // heap (canonical CSV)
	file_count:           int,
	conflict:             bool,
	has_symlink_ancestor: bool,
	can_archive:          bool,
	archive_source:       bool,
}

Atlas_Drawer_Skills_Adopt_All :: struct {
	count:          int,
	skipped_count:  int,
	digest:         string, // heap
	archive_source: bool,
}

Atlas_Drawer_Skill_Remove :: struct {
	kind:             string, // heap: "deckhand" | "native"
	name:             string, // heap
	source_path:      string, // heap
	expected_version: int,
	is_symlink:       bool,
	has_linked_paths: bool,
	cleanup_symlinks: bool,
}

Atlas_Drawer_Adopt_Restore :: struct {
	id:                   string, // heap
	source_path:          string, // heap
	dest_path:            string, // heap
	remove_deckhand_copy: bool,
	force_overwrite:      bool,
}

Atlas_Drawer_Subprof_Reset :: struct {
	role_key: string, // heap
}

Atlas_Drawer_Subprof_Adopt :: struct {
	source_path: string, // heap
	archive:     bool,
}

Atlas_Drawer_Subprof_Adopt_All :: struct {
	archive: bool,
}

Atlas_Drawer_Ledger_Bulk_Undo :: struct {
	window_label: string, // static literal e.g. "Last 1h"
	since_ts:     i64,
}

Atlas_Drawer :: union {
	Atlas_Drawer_Inst_Adopt,
	Atlas_Drawer_Skill_Adopt,
	Atlas_Drawer_Skills_Adopt_All,
	Atlas_Drawer_Skill_Remove,
	Atlas_Drawer_Adopt_Restore,
	Atlas_Drawer_Subprof_Reset,
	Atlas_Drawer_Subprof_Adopt,
	Atlas_Drawer_Subprof_Adopt_All,
	Atlas_Drawer_Ledger_Bulk_Undo,
	Atlas_Drawer_Case_Issue,
	Atlas_Drawer_Fix_Session,
}

// ---- Atlas_Drawer lifecycle ----

// Restore has two independent owners: the visible confirmation and the in-flight request.
atlas_adopt_restore_clone :: proc(item: Atlas_Drawer_Adopt_Restore) -> Atlas_Drawer_Adopt_Restore {
	heap := runtime.heap_allocator()
	next := item
	next.id = strings.clone(item.id, heap)
	next.source_path = strings.clone(item.source_path, heap)
	next.dest_path = strings.clone(item.dest_path, heap)
	return next
}

atlas_adopt_restore_free :: proc(item: Atlas_Drawer_Adopt_Restore) {
	heap := runtime.heap_allocator()
	delete(item.id, heap)
	delete(item.source_path, heap)
	delete(item.dest_path, heap)
}

atlas_drawer_clear :: proc() {
	heap := runtime.heap_allocator()
	switch &d in atlas_page.drawer {
	case Atlas_Drawer_Inst_Adopt:
		delete(d.source_path, heap)
		delete(d.dest_path, heap)
		delete(d.target, heap)
		delete(d.harness, heap)
		delete(d.account, heap)
		delete(d.digest, heap)
	case Atlas_Drawer_Skill_Adopt:
		delete(d.source_path, heap)
		delete(d.slug, heap)
		delete(d.description, heap)
		delete(d.harness, heap)
		delete(d.account, heap)
		delete(d.digest, heap)
		delete(d.asset_files, heap)
		delete(d.projects, heap)
		if atlas_page.skill_picker.mode == .Adopt_Single {
			atlas_skill_picker_clear()
		}
	case Atlas_Drawer_Skills_Adopt_All:
		delete(d.digest, heap)
	case Atlas_Drawer_Skill_Remove:
		delete(d.kind, heap)
		delete(d.name, heap)
		delete(d.source_path, heap)
	case Atlas_Drawer_Adopt_Restore:
		atlas_adopt_restore_free(d)
	case Atlas_Drawer_Subprof_Reset:
		delete(d.role_key, heap)
	case Atlas_Drawer_Subprof_Adopt:
		delete(d.source_path, heap)
	case Atlas_Drawer_Subprof_Adopt_All, Atlas_Drawer_Ledger_Bulk_Undo:
	case Atlas_Drawer_Case_Issue:
		delete(d.case_id, heap)
		delete(d.title, heap)
		delete(d.body, heap)
	case Atlas_Drawer_Fix_Session:
		delete(d.case_id, heap)
		atlas_fix_reset()
	}
	atlas_page.drawer = nil
}

atlas_drawer_clear_if :: proc($T: typeid) {
	if _, ok := atlas_page.drawer.(T); ok do atlas_drawer_clear()
}

// Returns true when no drawer is open or the currently open drawer already has type T.
// Prevents late async preview/overwrite replies from clobbering an unrelated drawer the user opened.
atlas_drawer_can_replace :: proc($T: typeid) -> bool {
	if atlas_page.drawer == nil do return true
	_, ok := atlas_page.drawer.(T)
	return ok
}

// Replaces any open inline drawer cleanly (freeing old heap strings first).
// Callers passing slices/strings borrowed from the previous drawer must clone to temp_allocator first.
atlas_drawer_set :: proc(next: Atlas_Drawer) {
	atlas_drawer_clear()
	atlas_page.drawer = next
}

// ---- Atlas_Async_Load helpers (built directly on Client_Async) ----

atlas_load_str_set :: proc(dst: ^string, val: string) {
	heap := runtime.heap_allocator()
	next := val != "" ? strings.clone(val, heap) : ""
	delete(dst^, heap)
	dst^ = next
}

atlas_load_set_err :: proc(l: ^Atlas_Async_Load, msg: string) {
	atlas_load_str_set(&l.err, msg)
}

atlas_load_clear :: proc(l: ^Atlas_Async_Load, abandon := false) {
	client_async_drop(&l.async, abandon = abandon)
	l.dirty = false
	l.mutated = false
	l.header_shown = false
	atlas_load_set_err(l, "")
}

atlas_load_mark_mutated :: proc(l: ^Atlas_Async_Load) {
	if l.async.active && l.async.req_id != "" {
		l.mutated = true
		l.dirty = true
	}
}

atlas_load_show_header :: proc(l: Atlas_Async_Load) -> bool {
	return l.async.active && (l.header_shown || time.tick_since(l.async.sent_at) >= ATLAS_LOAD_HEADER_DELAY)
}

// Dispatches a read-only Atlas load command via client_async_start with dirty coalescing.
atlas_load_start :: proc(l: ^Atlas_Async_Load, cmd: core.Command, force := false, case_watch: i64 = 0) -> (r: core.Result, ready: bool) {
	if !client.attached || client.sock == nil {
		l.dirty = false
		l.mutated = false
		l.header_shown = false
		atlas_load_set_err(l, "")
		res, is_ready, _ := client_async_start(&l.async, cmd)
		return res, is_ready
	}
	if !force && l.async.active && l.async.req_id != "" && rawptr(client.sock) == l.async.sock && !client.lost {
		l.dirty = true
		return {}, false
	}
	l.dirty = false
	l.mutated = false
	l.header_shown = false
	atlas_load_set_err(l, "")
	res, is_ready, err := client_async_start(&l.async, cmd, case_watch = case_watch)
	if err != "" {
		atlas_load_set_err(l, err)
		return {}, false
	}
	return res, is_ready
}

// ---- Atlas_Resource table & typed wire decode ----

atlas_res_spec :: proc(res: Atlas_Resource) -> Atlas_Resource_Spec {
	#partial switch res {
	case .Overview:     return {proc() -> core.Command {return core.Atlas_Overview{}}, atlas_overview_apply, "Atlas overview"}
	case .Proposals:    return {proc() -> core.Command {return core.Proposal_List{brief = true}}, atlas_proposals_apply, "proposals"}
	case .Policies:     return {proc() -> core.Command {return core.Policy_List{}}, atlas_policies_apply, "policies"}
	case .Rejections:   return {proc() -> core.Command {return core.Rejection_List{}}, atlas_rejections_apply, "dismissed suggestions"}
	case .Mods:         return {proc() -> core.Command {return core.Mod_List{}}, atlas_mods_apply, "mods"}
	case .Instructions: return {proc() -> core.Command {return core.Instructions_Get{}}, atlas_instructions_apply, "instructions"}
	case .Subagents:    return {proc() -> core.Command {return core.Subagent_Profiles_Get{}}, atlas_subprof_apply, "subagent profiles"}
	case .Skills:       return {proc() -> core.Command {return core.Skills_Inventory{}}, atlas_skills_apply, "skills"}
	case .Adoptions:    return {proc() -> core.Command {return core.Adoption_List{}}, atlas_adoptions_apply, "adoptions"}
	case .Rules:        return {proc() -> core.Command {return core.Rule_List{}}, atlas_rules_apply, "tracked rules"}
	case .Ledger:       return {proc() -> core.Command {return core.Ledger_List{kind = atlas_page.led_kind_filter, limit = 50}}, atlas_ledger_apply, "change log"}
	case .Problems:     return {atlas_problems_make_cmd, atlas_problems_apply, "problems"}
	case .Curator:      return {} // never loaded on its own: Curator_Report records a run; Run Curator Report's reply fills it (atlas_curator_res_apply)
	case .Findings:     return {proc() -> core.Command {return core.Loop_Findings_List{include_closed = true}}, atlas_findings_apply, "findings"}
	case .Cases:        return {proc() -> core.Command {return core.Atlas_Cases_List{include_muted = true, evidence = atlas_cases.want_evidence}}, atlas_cases_apply, "cases"}
	}
	return {}
}

atlas_res_reset_arena :: proc(res: Atlas_Resource) -> runtime.Allocator {
	slot := &atlas_page.res[res]
	if slot.arena_init do virtual.arena_destroy(&slot.arena)
	_ = virtual.arena_init_growing(&slot.arena)
	slot.arena_init = true
	return virtual.arena_allocator(&slot.arena)
}

// Decodes a core.Result into a typed core.Atlas_Wire_* struct allocated from a fresh arena,
// swapping it into atlas_page.res[res] ONLY on success so a parse error never clobbers valid cache.
atlas_res_decode :: proc(res: Atlas_Resource, r: core.Result, out: ^$T, fail_what: string) -> (ok: bool, a: runtime.Allocator) {
	slot := &atlas_page.res[res]
	if !r.ok {
		atlas_load_set_err(&slot.load, r.error != "" ? r.error : fmt.tprintf("could not load %s", fail_what))
		app.redraw = true
		return false, {}
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(&slot.load, "background core reply did not finish")
		app.redraw = true
		return false, {}
	}
	next_arena: virtual.Arena
	_ = virtual.arena_init_growing(&next_arena)
	na := virtual.arena_allocator(&next_arena)
	decoded_ok, _ := core.atlas_wire_decode(r.data, out, na)
	if !decoded_ok {
		virtual.arena_destroy(&next_arena)
		atlas_load_set_err(&slot.load, fmt.tprintf("could not parse %s", fail_what))
		app.redraw = true
		return false, {}
	}
	atlas_res_install(slot, next_arena)
	return true, virtual.arena_allocator(&slot.arena)
}

atlas_res_install :: proc(slot: ^Atlas_Resource_Slot, next_arena: virtual.Arena) {
	if slot.arena_init do virtual.arena_destroy(&slot.arena)
	slot.arena = next_arena
	slot.arena_init = true
	slot.loaded = true
	atlas_load_set_err(&slot.load, "")
	app.redraw = true
}

// Decodes an action Result payload into context.temp_allocator using core.atlas_wire_decode.
atlas_decode_temp :: proc(data: string, out: ^$T) -> bool {
	if data == "" do return false
	ok, _ := core.atlas_wire_decode(data, out, context.temp_allocator)
	return ok
}

atlas_res_ensure :: proc(res: Atlas_Resource) {
	slot := &atlas_page.res[res]
	if !slot.loaded && !slot.load.async.active && slot.load.err == "" {
		atlas_res_refresh(res)
	}
}

atlas_res_refresh :: proc(res: Atlas_Resource, force := false, evidence := false) {
	if res == .Subagents {
		atlas_drawer_clear_if(Atlas_Drawer_Subprof_Reset)
	}
	spec := atlas_res_spec(res)
	if spec.make_cmd == nil || spec.apply == nil do return
	load := &atlas_page.res[res].load
	watch: i64
	if res == .Cases {
		atlas_cases.want_evidence = client_separate() && !client.lost && !core.atlas_case_fallback_active() && (evidence || atlas_cases.want_evidence)
		if atlas_cases.want_evidence && atlas_cases_watch_visible() {
			client.next += 1
			watch = i64(client.next)
		}
	}
	r, ready := atlas_load_start(load, spec.make_cmd(), force, case_watch = watch)
	if res == .Cases && !load.dirty {
		atlas_cases.asked_evidence, atlas_cases.want_evidence = atlas_cases.want_evidence, false
		// A normal read sent later is authoritative over an outstanding private one.
		atlas_cases_watch_cancel()
		if watch > 0 && load.async.active && atlas_cases_watch_visible() {
			atlas_cases.watch = {id = watch, link = load.async.sock, learning = core.atlas_learning_active()}
		}
	}
	if ready do spec.apply(r)
}

atlas_res_invalidate :: proc(set: bit_set[Atlas_Resource], refresh := false, force := false) {
	for res in Atlas_Resource {
		if res not_in set do continue
		atlas_load_mark_mutated(&atlas_page.res[res].load)
		if refresh {
			if res == .Mem_Browse {
				atlas_memory_browse_refresh(reset = true, reset_scroll = false, preserve_pages = true, force = force)
			} else {
				atlas_res_refresh(res, force)
			}
		}
	}
}

atlas_res_poll_all :: proc() -> bool {
	changed := false
	for res in ATLAS_STANDARD_RESOURCES {
		slot := &atlas_page.res[res]
		if !slot.load.async.active do continue
		spec := atlas_res_spec(res)
		status, r := client_async_poll(&slot.load.async, ATLAS_LOAD_TIMEOUT)
		switch status {
		case .Idle:
		case .Pending:
			if !slot.load.header_shown && time.tick_since(slot.load.async.sent_at) >= ATLAS_LOAD_HEADER_DELAY {
				slot.load.header_shown = true
				changed = true
			}
		case .Done:
			was_dirty := slot.load.dirty
			was_mutated := slot.load.mutated
			slot.load.dirty = false
			slot.load.mutated = false
			slot.load.header_shown = false
			changed = true
			if was_mutated && was_dirty && client.sock != nil && !client.lost {
				atlas_res_refresh(res, false)
				continue
			}
			spec.apply(r)
			if was_dirty && client.sock != nil && !client.lost {
				atlas_res_refresh(res, false)
			}
		case .Lost:
			slot.load.dirty = false
			slot.load.mutated = false
			slot.load.header_shown = false
			atlas_load_set_err(&slot.load, LOST_NOTE)
			changed = true
		case .Timed_Out:
			was_dirty := slot.load.dirty
			slot.load.dirty = false
			slot.load.mutated = false
			slot.load.header_shown = false
			atlas_load_set_err(&slot.load, "Timed out waiting for Deckhand's background core")
			changed = true
			if was_dirty && client.sock != nil && !client.lost {
				atlas_res_refresh(res, false)
			}
		}
	}
	return changed
}

// Lazy tab refresh: refreshes overview + the tab's resources, deduplicating within one sweep.
@(private = "file")
atlas_refresh_tab_seen :: proc(tab: Atlas_Tab, seen: ^bit_set[Atlas_Resource], force := false, refresh_overview := true, opening := false) {
	refresh_once :: proc(seen: ^bit_set[Atlas_Resource], res: Atlas_Resource, force := false, evidence := false) {
		if res in seen^ do return
		seen^ += {res}
		atlas_res_refresh(res, force, evidence = evidence)
	}
	if refresh_overview do refresh_once(seen, .Overview, force)
	switch tab {
	case .Chat, .Jobs:
		// Overview only (Jobs reads state.jobs).
	case .Memory:
		if atlas_page.mem_mode == .Browse {
			atlas_memory_browse_refresh(reset = true, reset_scroll = false, preserve_pages = true, force = force)
		} else if force && strings.trim_space(tf_text(&atlas_page.mem_field)) != "" {
			atlas_memory_do_search(force = true)
		}
	case .Inbox:
		for res in ([3]Atlas_Resource{.Proposals, .Rules, .Mods}) do refresh_once(seen, res, force)
	case .Skills_Rules:
		for res in ([6]Atlas_Resource{.Instructions, .Subagents, .Skills, .Adoptions, .Policies, .Rules}) do refresh_once(seen, res, force)
		if len(atlas_page.policies) > 0 || !atlas_page.res[.Ledger].loaded {
			refresh_once(seen, .Ledger, force)
		}
	case .Mods:
		refresh_once(seen, .Mods, force)
	case .History_Safety:
		for res in ([3]Atlas_Resource{.Ledger, .Rejections, .Adoptions}) do refresh_once(seen, res, force)
	case .Insights:
		// Not the curator report (only its buttons run it); routing shows the overview's summary until then.
		// After Undo, atlas_cases_apply reloads the open detector even if it completes inline.
		recovering := atlas_cases.invalidated
		refresh_once(seen, .Cases, force, evidence = opening)
		refresh_once(seen, .Findings, force)
		refresh_once(seen, .Rules, force)
		if !recovering && atlas_cases_details_detector() != "" do refresh_once(seen, .Problems, force)
	}
}

atlas_refresh_tab :: proc(tab: Atlas_Tab, force := false, refresh_overview := true, opening := false) {
	seen: bit_set[Atlas_Resource]
	atlas_refresh_tab_seen(tab, &seen, force, refresh_overview, opening)
}

atlas_refresh_all :: proc(force := false) {
	seen: bit_set[Atlas_Resource]
	atlas_refresh_tab_seen(atlas_page.tab, &seen, force)
	for v in atlas_page.visible_views {
		tab := atlas_view_to_tab(v)
		if tab != atlas_page.tab do atlas_refresh_tab_seen(tab, &seen, force, refresh_overview = false)
	}
}

atlas_overview_refresh :: proc(force := false) {
	atlas_res_refresh(.Overview, force)
}

@(private = "package")
atlas_overview_apply :: proc(r: core.Result) {
	ov: core.Atlas_Wire_Overview
	if ok, _ := atlas_res_decode(.Overview, r, &ov, "Atlas overview"); ok {
		atlas_page.overview = ov
	}
}

// Per frame (main.odin) and at layout sync (atlas_page_sync): applies arrived separate-core
// replies (or records link-loss/timeout errors) without blocking the UI thread.
atlas_page_tick :: proc() -> bool {
	atlas_cases_watch_check()
	changed := false
	if atlas_res_poll_all() do changed = true
	if atlas_memory_browse_poll() do changed = true
	if atlas_memory_search_poll() do changed = true
	if atlas_memory_open_poll() do changed = true
	if atlas_problem_occ_poll() do changed = true
	if atlas_cases_tick() do changed = true
	if atlas_adopt_restore_poll() do changed = true
	if atlas_ops_poll() do changed = true
	if atlas_cases_watch_tick() do changed = true
	if atlas_evidence_poll() do changed = true
	return changed && (atlas_session_active() || settings_page_shown())
}

// ---- Non-blocking Atlas action runner (backed by Client_Async + Atlas_Op_Spec) ----

// Private Finished_Event queue for long_running Atlas ops that answer pending=true.
@(private = "file")
atlas_ops_finished_mu: sync.Mutex
@(private = "file")
atlas_ops_finished: [dynamic]core.Finished_Event

@(private = "file")
atlas_ops_finished_wipe_free :: proc(f: core.Finished_Event) {
	if f.result.data != "" do core.trust_wipe(transmute([]u8)f.result.data)
	if f.result.error != "" do core.trust_wipe(transmute([]u8)f.result.error)
	if f.result.confirm_token != "" do core.trust_wipe(transmute([]u8)f.result.confirm_token)
	core.result_free(f.result)
}

@(private = "file")
atlas_ops_awaits_req :: proc(req_id: u64) -> bool {
	if req_id == 0 do return false
	for &op in atlas_page.ops {
		if !atlas_op_spec(op.kind).awaits_pending do continue
		if op.pending_req == req_id do return true
		if op.pending_req == 0 && op.async.req_id != "" {
			if rid, ok := client.pending[op.async.req_id]; ok && rid == req_id do return true
		}
	}
	return false
}

atlas_ops_on_event :: proc(ev: core.Event) {
	f, ok := ev.(core.Finished_Event)
	if !ok || f.request_id == 0 do return
	if !atlas_ops_awaits_req(f.request_id) do return
	heap := runtime.heap_allocator()
	sync.lock(&atlas_ops_finished_mu)
	defer sync.unlock(&atlas_ops_finished_mu)
	for cur in atlas_ops_finished {
		if cur.request_id == f.request_id do return
	}
	if len(atlas_ops_finished) >= 32 {
		atlas_ops_finished_wipe_free(atlas_ops_finished[0])
		ordered_remove(&atlas_ops_finished, 0)
	}
	if atlas_ops_finished.allocator.procedure == nil {
		atlas_ops_finished = make([dynamic]core.Finished_Event, 0, 4, heap)
	}
	append(&atlas_ops_finished, core.Finished_Event{
		request_id = f.request_id,
		result     = core.result_clone(f.result, heap),
		private    = f.private,
	})
	app.redraw = true
}

@(private = "file")
atlas_ops_finished_take :: proc(req_id: u64) -> (res: core.Result, ok: bool) {
	if req_id == 0 do return {}, false
	sync.lock(&atlas_ops_finished_mu)
	defer sync.unlock(&atlas_ops_finished_mu)
	for f, i in atlas_ops_finished {
		if f.request_id != req_id do continue
		res = core.result_clone(f.result, context.temp_allocator)
		atlas_ops_finished_wipe_free(f)
		ordered_remove(&atlas_ops_finished, i)
		return res, true
	}
	return {}, false
}

@(private = "file")
atlas_ops_finished_drop :: proc(req_id: u64) {
	if req_id == 0 do return
	sync.lock(&atlas_ops_finished_mu)
	defer sync.unlock(&atlas_ops_finished_mu)
	for i := len(atlas_ops_finished) - 1; i >= 0; i -= 1 {
		if atlas_ops_finished[i].request_id != req_id do continue
		atlas_ops_finished_wipe_free(atlas_ops_finished[i])
		ordered_remove(&atlas_ops_finished, i)
	}
}

atlas_ops_finished_clear :: proc() {
	sync.lock(&atlas_ops_finished_mu)
	defer sync.unlock(&atlas_ops_finished_mu)
	for f in atlas_ops_finished do atlas_ops_finished_wipe_free(f)
	delete(atlas_ops_finished)
	atlas_ops_finished = {}
}

@(private = "file")
atlas_op_free_fields :: proc(op: ^Atlas_Async_Op, abandon := true) {
	heap := runtime.heap_allocator()
	client_async_drop(&op.async, abandon = abandon)
	if op.pending_req != 0 do atlas_ops_finished_drop(op.pending_req)
	op.pending_req = 0
	op.pending_since = {}
	op.pending_sock = nil
	delete(op.key, heap)
	delete(op.arg1, heap)
	delete(op.arg2, heap)
	op.key = ""
	op.arg1 = ""
	op.arg2 = ""
}

// Single declarative source of truth for Settings section actions (polled by settings_page_tick,
// skipped by atlas_page_tick, cleared by settings_only, and single-flight in atlas_op_start).
atlas_op_is_settings :: proc(kind: Atlas_Op_Kind) -> bool {
	return atlas_op_spec(kind).settings_timeout != ""
}

atlas_ops_clear :: proc(abandon := false, settings_only := false) {
	for i := len(atlas_page.ops) - 1; i >= 0; i -= 1 {
		op := &atlas_page.ops[i]
		if settings_only && !atlas_op_is_settings(op.kind) do continue
		atlas_op_free_fields(op, abandon = abandon)
		ordered_remove(&atlas_page.ops, i)
	}
	if len(atlas_page.ops) == 0 {
		delete(atlas_page.ops)
		atlas_page.ops = {}
		if !settings_only do atlas_ops_finished_clear()
	}
}

atlas_op_in_flight :: proc(kind: Atlas_Op_Kind, key := "", uval: u64 = 0, bval: Maybe(bool) = nil) -> bool {
	for &op in atlas_page.ops {
		if op.kind != kind do continue
		if key != "" && op.key != key do continue
		if uval != 0 && op.uval != uval do continue
		if bval != nil && bval != op.bval do continue
		return true
	}
	return false
}

// Derived row mutating state — single source of truth computed directly from atlas_page.ops.
atlas_row_mutating :: proc(kind: Atlas_Op_Kind, key := "", uval: u64 = 0) -> bool {
	return atlas_op_in_flight(kind, key, uval)
}

@(private = "file")
atlas_group_mutating :: proc(row: Atlas_Op_Row, key: string) -> bool {
	if row == .None || key == "" do return false
	for &op in atlas_page.ops {
		if op.key == key && atlas_op_spec(op.kind).row == row do return true
	}
	return false
}

atlas_mod_mutating :: proc(id: string) -> bool {
	return atlas_group_mutating(.Mod, id)
}

atlas_skill_mutating :: proc(name: string) -> bool {
	return atlas_group_mutating(.Skill, name)
}

atlas_rule_mutating :: proc(id: string) -> bool {
	return atlas_group_mutating(.Rule, id)
}

atlas_subprof_mutating :: proc(pk: string) -> bool {
	return atlas_group_mutating(.Subprof, pk)
}

atlas_finding_mutating :: proc(id: string) -> bool {
	return atlas_group_mutating(.Finding, id)
}

atlas_weekly_mutating :: proc(id: string, change_id: u64) -> bool {
	return (id != "" && atlas_op_in_flight(.Weekly_Learned_Undo, id)) || (change_id > 0 && atlas_op_in_flight(.Ledger_Undo, uval = change_id))
}

atlas_op_cancel :: proc(kind: Atlas_Op_Kind, key := "") {
	for i := len(atlas_page.ops) - 1; i >= 0; i -= 1 {
		op := &atlas_page.ops[i]
		if op.kind != kind do continue
		if key != "" && op.key != key do continue
		atlas_op_free_fields(op, abandon = true)
		ordered_remove(&atlas_page.ops, i)
	}
}

@(private = "file")
atlas_op_spec :: proc(kind: Atlas_Op_Kind) -> Atlas_Op_Spec {
	switch kind {
	case .Policy_Check:
		return {silent_err = true, on_done = atlas_policy_check_done}
	case .Policy_Suggest:
		return {fail_msg = "Could not check past sessions", refresh_all = true, on_done = atlas_policy_suggest_done}
	case .Memory_Curate:
		return {fail_msg = "Memory update failed", invalidates = {.Mem_Browse}, hold_until_refresh = true, on_done = atlas_memory_curate_done, on_fail = atlas_memory_curate_fail}
	case .Memory_Write_Add:
		return {fail_msg = "Could not save memory entry", invalidates = {.Mem_Browse, .Overview}, on_done = atlas_memory_add_done, on_fail = atlas_memory_add_fail}
	case .Memory_Write_Update:
		return {fail_msg = "Could not update memory entry", invalidates = {.Mem_Browse, .Overview}, hold_until_refresh = true, on_done = atlas_memory_edit_done, on_fail = atlas_memory_edit_fail}
	case .Memory_Rebuild:
		return {fail_msg = "Could not rebuild memory index", invalidates = {.Overview}, on_done = atlas_memory_rebuild_done}
	case .Ledger_Check:
		return {fail_msg = "Integrity check failed", invalidates = {.Ledger, .Overview}, on_done = atlas_ledger_check_done}
	case .Ledger_Undo:
		return {fail_msg = "Undo failed", on_done = atlas_ledger_undo_done}
	case .Ledger_Bulk_Undo:
		return {fail_msg = "Bulk undo failed", on_done = atlas_ledger_bulk_undo_done}
	case .Inst_Edit_Refresh:
		return {on_raw = atlas_inst_edit_refresh_raw}
	case .Inst_Edit_Create:
		return {fail_msg = "Could not create instructions", invalidates = {.Instructions}, on_done = atlas_inst_edit_create_done, on_fail = atlas_inst_edit_create_fail}
	case .Subprof_Edit_Refresh:
		return {on_raw = atlas_subprof_edit_refresh_raw}
	case .Subprof_Edit_Create:
		return {fail_msg = "Could not create subagent profile", invalidates = {.Subagents}, on_done = atlas_subprof_edit_create_done, on_fail = atlas_subprof_edit_create_fail}
	case .Subprof_Reset:
		return {row = .Subprof, fail_msg = "Could not reset subagent profile", ok_msg = "Reset subagent profile to built-in default", invalidates = {.Subagents}, refresh_on_err = true, on_done = atlas_subprof_reset_done, on_fail = atlas_subprof_reset_fail}
	case .Subprof_Patch:
		return {row = .Subprof, fail_msg = "Could not update subagent profile", invalidates = {.Subagents}, refresh_on_err = true, on_done = sp_sub_patch_done, on_fail = sp_sub_patch_fail}
	case .Subprof_Create:
		return {fail_msg = "Could not create subagent profile", invalidates = {.Subagents}, on_done = atlas_subprof_create_done, on_fail = atlas_subprof_create_fail}
	case .Subprof_Clone:
		return {fail_msg = "Could not clone subagent profile", invalidates = {.Subagents}, on_done = atlas_subprof_clone_done, on_fail = atlas_subprof_clone_fail}
	case .Subprof_Delete:
		return {row = .Subprof, fail_msg = "Could not delete subagent profile", ok_msg = "Deleted subagent profile (undoable in Change Log)", invalidates = {.Subagents}, refresh_on_err = true, on_done = atlas_subprof_reset_done, on_fail = atlas_subprof_reset_fail}
	case .Subprof_Adopt:
		return {fail_msg = "Could not adopt native subagent", ok_msg = "Adopted native subagent into Deckhand", invalidates = {.Subagents, .Adoptions}, refresh_on_err = true, on_done = atlas_subprof_adopt_done, on_fail = atlas_subprof_adopt_fail}
	case .Subprof_Adopt_All:
		return {fail_msg = "Could not adopt native subagents", ok_msg = "Adopted global native subagents into Deckhand", invalidates = {.Subagents, .Adoptions}, refresh_on_err = true, on_done = atlas_subprof_adopt_all_done, on_fail = atlas_subprof_adopt_all_fail}
	case .Drift_Lint:
		return {fail_msg = "Drift lint failed", on_done = atlas_drift_lint_done}
	case .Curator_Run:
		return {fail_msg = "Curator report failed", invalidates = {.Overview}, on_done = atlas_curator_done}
	case .Review_Run:
		return {fail_msg = "Session review failed", refresh_all = true, on_done = atlas_review_done}
	case .Proposal_Triage:
		return {fail_msg = "Could not update suggestion", invalidates = {.Proposals}, refresh_all = true, on_done = atlas_proposal_triage_done, on_fail = atlas_proposal_triage_fail}
	case .Weekly_Learned_Undo:
		return {fail_msg = "Undo failed", ok_msg = "Reverted learned note", invalidates = {.Overview}, refresh_all = true, hold_until_refresh = true}
	case .Policy_Toggle:
		return {fail_msg = "Could not update policy", invalidates = {.Policies}, refresh_all = true, on_done = atlas_policy_toggle_done}
	case .Rejection_Restore:
		return {fail_msg = "Could not restore dismissed item", ok_msg = "Restored — Deckhand can suggest this pattern again", invalidates = {.Rejections}, refresh_all = true, on_done = atlas_rejection_restore_done}
	case .Mod_Restart_Safe:
		return {fail_msg = "Restart without mods failed", ok_msg = "Mods paused & hosts stopped", invalidates = {.Mods, .Overview}, refresh_all = true}
	case .Mod_Approve:
		return {row = .Mod, fail_msg = "Could not approve mod", invalidates = {.Mods}, refresh_all = true, hold_until_refresh = true}
	case .Mod_Disable:
		return {row = .Mod, fail_msg = "Could not disable mod", invalidates = {.Mods}, refresh_all = true, hold_until_refresh = true, on_done = atlas_mod_disable_done}
	case .Mod_Revert:
		return {row = .Mod, fail_msg = "Could not revert mod", invalidates = {.Mods}, refresh_all = true, hold_until_refresh = true}
	case .Skill_Graduate:
		return {row = .Skill, fail_msg = "Graduate failed", invalidates = {.Skills}, refresh_all = true, on_done = atlas_skill_status_done}
	case .Skill_Archive:
		return {row = .Skill, fail_msg = "Archive failed", invalidates = {.Skills}, refresh_all = true, on_done = atlas_skill_status_done}
	case .Skill_Unarchive:
		return {row = .Skill, fail_msg = "Unarchive failed", invalidates = {.Skills}, refresh_all = true, on_done = atlas_skill_status_done}
	case .Skill_Remove:
		return {row = .Skill, fail_msg = "Could not remove skill", invalidates = {.Skills, .Adoptions}, on_done = atlas_skill_remove_done, on_fail = atlas_skill_remove_fail}
	case .Skill_Trust_Assets:
		return {row = .Skill, fail_msg = "Could not sync skill files", invalidates = {.Skills}, on_done = atlas_skill_trust_done}
	case .Skills_Trust_All:
		return {fail_msg = "Could not sync skill files", invalidates = {.Skills}, on_done = atlas_skills_trust_all_done, on_timeout = atlas_background_timeout}
	case .Skill_Scope:
		return {on_raw = atlas_skill_scope_apply, on_timeout = atlas_skill_scope_timeout}
	case .Skill_Adopt_Preview:
		return {fail_msg = "Could not preview skill adoption", on_done = atlas_adopt_preview_done, on_timeout = atlas_adopt_preview_timeout}
	case .Skill_Adopt_Confirm:
		return {fail_msg = "Could not adopt skill", on_done = atlas_skill_adopt_done, on_timeout = atlas_background_timeout}
	case .Skills_Adopt_All_Preview:
		return {fail_msg = "Could not preview bulk skill adoption", on_done = atlas_adopt_preview_done, on_timeout = atlas_adopt_preview_timeout}
	case .Skills_Adopt_All_Confirm:
		return {fail_msg = "Could not bulk adopt skills", on_done = atlas_skills_adopt_all_done, on_timeout = atlas_background_timeout}
	case .Inst_Adopt_Preview:
		return {fail_msg = "Could not preview adoption", on_done = atlas_adopt_preview_done, on_timeout = atlas_adopt_preview_timeout}
	case .Inst_Adopt_Confirm:
		return {fail_msg = "Could not adopt instructions", on_done = atlas_inst_adopt_done, on_timeout = atlas_background_timeout}
	case .Inst_Set_Mode:
		return {fail_msg = "Could not update instruction mode", invalidates = {.Instructions}, on_done = atlas_inst_set_mode_done}
	case .Rule_Approve:
		return {row = .Rule, fail_msg = "Approve failed", invalidates = {.Rules}, refresh_all = true, on_done = atlas_rule_decision_done}
	case .Rule_Reject:
		return {row = .Rule, fail_msg = "Reject failed", invalidates = {.Rules}, refresh_all = true, on_done = atlas_rule_decision_done}
	case .Rule_Prune:
		return {fail_msg = "Could not queue pruning proposals", refresh_all = true, on_done = atlas_rule_prune_done}
	case .Health_Retry:
		return {fail_msg = "Could not retry the Atlas model", invalidates = {.Overview}, refresh_on_err = true, on_done = atlas_health_retry_done}
	case .Finding_Decide:
		return {row = .Finding, fail_msg = "Could not record the decision", invalidates = {.Findings}, refresh_on_err = true, hold_until_refresh = true}
	case .Finding_Fix, .Finding_Stop, .Finding_Merge_Preview, .Finding_Merge_Confirm, .Finding_Revert:
		return atlas_cases_op_spec(kind)
	case .Case_Mute, .Case_Unmute, .Case_Issue_Draft, .Fix_Session_Preview, .Fix_Session_Open:
		return atlas_cases_op_spec(kind)
	case .Skill_Purge, .Skill_Removed_Restore, .Adoption_Purge:
		return sp_skill_op_spec(kind)
	case .Subprof_Archive, .Subprof_Unarchive, .Subprof_Purge:
		return sp_sub_op_spec(kind)
	case .Projects_Forget_Missing:
		return sp_sections_op_spec(kind)
	case .Agy_Add:
		return {on_raw = sp_agy_add_apply, settings_timeout = "Timed out waiting for background core"}
	case .Overlay_Load:
		return {on_raw = sp_overlays_apply, settings_timeout = "Timed out loading overlays"}
	case .Overlay_Mutate:
		return {on_raw = sp_overlay_mutate_apply, settings_timeout = "Timed out updating overlay"}
	case .Inst_Propose:
		return {on_raw = sp_inst_propose_apply_result, settings_timeout = "Timed out waiting for background core"}
	case .Skill_New:
		return {on_raw = sp_skill_new_apply, settings_timeout = "Timed out creating skill"}
	case .Skill_Write:
		return {on_raw = sp_skill_write_apply, settings_timeout = "Timed out updating skill"}
	case .Skill_Verify:
		return {on_raw = sp_skill_verify_apply, settings_timeout = "Timed out verifying skill"}
	case .Policy_Save:
		return {on_raw = sp_pol_apply, settings_timeout = "Timed out saving policy"}
	case .Mod_Check:
		return {on_raw = sp_mod_check_apply, settings_timeout = "Timed out checking mods"}
	}
	return {}
}

@(private = "file")
atlas_adopt_preview_done :: proc(kind: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	if r.data == "" {
		toast_show(fmt.tprintf("%s — background core reply did not finish", atlas_op_spec(kind).fail_msg), err = true)
		return true
	}
	#partial switch kind {
	case .Inst_Adopt_Preview:       atlas_inst_adopt_preview_apply(r)
	case .Skill_Adopt_Preview:      atlas_skill_adopt_preview_apply(r)
	case .Skills_Adopt_All_Preview: atlas_skills_adopt_all_preview_apply(r)
	}
	return false
}

@(private = "file")
atlas_adopt_preview_timeout :: proc(_: Atlas_Op_Kind) {
	toast_show("Timed out loading preview", err = true)
}

@(private = "file")
atlas_background_timeout :: proc(kind: Atlas_Op_Kind) {
	#partial switch kind {
	case .Inst_Adopt_Confirm:
		atlas_drawer_clear_if(Atlas_Drawer_Inst_Adopt)
	case .Skill_Adopt_Confirm, .Skills_Adopt_All_Confirm:
		atlas_drawer_clear_if(Atlas_Drawer_Skill_Adopt)
		atlas_drawer_clear_if(Atlas_Drawer_Skills_Adopt_All)
	case .Skills_Trust_All:
	}
	toast_show("Still running in the background — refreshing")
	atlas_refresh_all()
}

atlas_op_start :: proc(kind: Atlas_Op_Kind, cmd: core.Command, key := "", arg1 := "", arg2 := "", uval: u64 = 0, bval := false, now := false) -> bool {
	spec := atlas_op_spec(kind)
	// Native removal checks only other removals by source path, not skills by name.
	if kind == .Skill_Remove && arg1 == "native" {
		if atlas_op_in_flight(kind, key) do return false
	} else if len(atlas_page.ops) > 0 {
		if atlas_op_is_settings(kind) && atlas_op_in_flight(kind) do return false
		if atlas_group_mutating(spec.row, key) do return false
	}
	heap := runtime.heap_allocator()
	key_t := strings.clone(key, context.temp_allocator)
	arg1_t := strings.clone(arg1, context.temp_allocator)
	arg2_t := strings.clone(arg2, context.temp_allocator)
	a: Client_Async
	inproc_req_id: u64
	r, ready, err := client_async_start(&a, cmd, now = now, out_req_id = &inproc_req_id)
	if err != "" {
		if kind == .Policy_Save { // dispatch failed: always inline, unlike a late reply
			atlas_load_str_set(&sp_pol.err, err)
			return false
		}
		if atlas_op_is_settings(kind) {
			return atlas_op_apply(kind, {error = err}, key_t, arg1_t, arg2_t, uval, bval)
		}
		if kind == .Memory_Curate {
			atlas_mem_set_curate_err(err)
		} else if kind == .Memory_Write_Add {
			atlas_load_str_set(&atlas_page.mem_add_err, err)
		} else if kind == .Memory_Write_Update {
			atlas_load_str_set(&atlas_page.mem_edit_err, err)
		}
		if !spec.silent_err {
			toast_show(err, err = true)
		}
		app.redraw = true
		return false
	}
	if kind == .Ledger_Undo || kind == .Ledger_Bulk_Undo {
		atlas_cases_watch_discard()
		atlas_cases_revoke_evidence()
	} else if .Cases in spec.invalidates {
		atlas_cases_watch_discard()
		atlas_cases.list.observed_tick_ns = 0
	}
	if ready {
		if r.ok && r.pending && inproc_req_id != 0 && spec.awaits_pending {
			if atlas_page.ops == nil {
				atlas_page.ops = make([dynamic]Atlas_Async_Op, 0, 4, heap)
			}
			append(&atlas_page.ops, Atlas_Async_Op{
				kind          = kind,
				pending_req   = inproc_req_id,
				pending_since = time.tick_now(),
				pending_sock  = rawptr(client.sock),
				key           = key_t != "" ? strings.clone(key_t, heap) : "",
				arg1          = arg1_t != "" ? strings.clone(arg1_t, heap) : "",
				arg2          = arg2_t != "" ? strings.clone(arg2_t, heap) : "",
				uval          = uval,
				bval          = bval,
			})
			app.redraw = true
			return true
		}
		return atlas_op_apply(kind, r, key_t, arg1_t, arg2_t, uval, bval)
	}
	if atlas_page.ops == nil {
		atlas_page.ops = make([dynamic]Atlas_Async_Op, 0, 4, heap)
	}
	append(&atlas_page.ops, Atlas_Async_Op{
		kind  = kind,
		async = a,
		key   = key_t != "" ? strings.clone(key_t, heap) : "",
		arg1  = arg1_t != "" ? strings.clone(arg1_t, heap) : "",
		arg2  = arg2_t != "" ? strings.clone(arg2_t, heap) : "",
		uval  = uval,
		bval  = bval,
	})
	app.redraw = true
	return true
}

// Settings polls its section actions even when hidden, with its own timeout. Don't
// poll them a second time from atlas_page_tick (or time out a just-started reload).
atlas_ops_poll :: proc(timeout := ATLAS_ACTION_TIMEOUT, section: Maybe(Atlas_Op_Kind) = nil) -> bool {
	if len(atlas_page.ops) == 0 do return false
	changed := false
	i := 0
	for i < len(atlas_page.ops) {
		kind := atlas_page.ops[i].kind
		if section != nil ? section != kind : atlas_op_is_settings(kind) {
			i += 1
			continue
		}
		// Completed op held only while its invalidated resource refresh is still in flight.
		if atlas_page.ops[i].await_res != {} {
			still_waiting := false
			for res in Atlas_Resource {
				if res in atlas_page.ops[i].await_res && atlas_page.res[res].load.async.active {
					still_waiting = true
					break
				}
			}
			if !still_waiting {
				atlas_op_free_fields(&atlas_page.ops[i], abandon = false)
				ordered_remove(&atlas_page.ops, i)
				changed = true
				app.redraw = true
				continue
			}
			i += 1
			continue
		}
		status: Client_Async_Status
		r: core.Result
		if atlas_page.ops[i].pending_req != 0 {
			if fin, got := atlas_ops_finished_take(atlas_page.ops[i].pending_req); got {
				status = .Done
				r = fin
			} else if rawptr(client.sock) != atlas_page.ops[i].pending_sock || (client.sock != nil && client.lost) {
				status = .Lost
			} else if time.tick_since(atlas_page.ops[i].pending_since) >= timeout {
				status = .Timed_Out
			} else {
				i += 1
				continue
			}
		} else {
			rid := client.pending[atlas_page.ops[i].async.req_id] or_else 0
			sock := atlas_page.ops[i].async.sock
			status, r = client_async_poll(&atlas_page.ops[i].async, timeout)
			if status == .Pending {
				i += 1
				continue
			}
			if status == .Done && r.ok && r.pending && rid != 0 && atlas_op_spec(atlas_page.ops[i].kind).awaits_pending {
				atlas_page.ops[i].pending_req = rid
				atlas_page.ops[i].pending_since = time.tick_now()
				atlas_page.ops[i].pending_sock = sock
				changed = true
				app.redraw = true
				i += 1
				continue
			}
		}
		op := atlas_page.ops[i]
		key_t := strings.clone(op.key, context.temp_allocator)
		arg1_t := strings.clone(op.arg1, context.temp_allocator)
		arg2_t := strings.clone(op.arg2, context.temp_allocator)
		atlas_op_free_fields(&atlas_page.ops[i], abandon = false)
		ordered_remove(&atlas_page.ops, i)
		changed = true
		spec := atlas_op_spec(op.kind)
		if .Cases in spec.invalidates do atlas_cases_action_result(status, r)
		if spec.settings_timeout != "" && (status == .Lost || status == .Timed_Out) {
			r = {error = status == .Lost ? LOST_NOTE : spec.settings_timeout}
			status = .Done
		}
		switch status {
		case .Done:
			ok := atlas_op_apply(op.kind, r, key_t, arg1_t, arg2_t, op.uval, op.bval)
			// Hold derived mutating state until the invalidated resource refresh lands for ops
			// whose rows remain visible on stale data until reload (Mod_*, Weekly_Learned_Undo,
			// weekly Ledger_Undo, Memory_Curate).
			hold := spec.hold_until_refresh || (op.kind == .Ledger_Undo && arg1_t == "weekly")
			if ok && hold {
				wait := spec.invalidates
				if op.kind == .Ledger_Undo && arg1_t == "weekly" do wait += {.Overview}
				active_wait: bit_set[Atlas_Resource]
				for res in Atlas_Resource {
					if res in wait && atlas_page.res[res].load.async.active {
						active_wait += {res}
					}
				}
				if active_wait != {} {
					heap := runtime.heap_allocator()
					append(&atlas_page.ops, Atlas_Async_Op{
						kind      = op.kind,
						await_res = active_wait,
						key       = key_t != "" ? strings.clone(key_t, heap) : "",
						arg1      = arg1_t != "" ? strings.clone(arg1_t, heap) : "",
						arg2      = arg2_t != "" ? strings.clone(arg2_t, heap) : "",
						uval      = op.uval,
						bval      = op.bval,
					})
				}
			}
		case .Lost:
			if op.kind == .Ledger_Undo || op.kind == .Ledger_Bulk_Undo do atlas_ledger_undo_refresh()
			if op.kind == .Memory_Curate do atlas_mem_set_curate_err(LOST_NOTE)
			else if op.kind == .Memory_Write_Add do atlas_load_str_set(&atlas_page.mem_add_err, LOST_NOTE)
			else if op.kind == .Memory_Write_Update do atlas_load_str_set(&atlas_page.mem_edit_err, LOST_NOTE)
			else if op.kind == .Fix_Session_Preview || op.kind == .Fix_Session_Open do atlas_fix_set_note(key_t, LOST_NOTE, err = true)
			else if op.kind == .Finding_Merge_Preview || op.kind == .Finding_Merge_Confirm do atlas_findings_merge_preview_clear()
			else if op.kind == .Proposal_Triage && op.bval && atlas_page.inbox_selected_id == key_t do atlas_inbox_disarm()
			if !spec.silent_err do toast_show(LOST_NOTE, err = true)
		case .Timed_Out:
			if spec.on_timeout != nil {
				spec.on_timeout(op.kind)
				break
			}
			msg := "Timed out waiting for Deckhand's background core"
			if op.kind == .Memory_Curate do atlas_mem_set_curate_err(msg)
			else if op.kind == .Memory_Write_Add do atlas_load_str_set(&atlas_page.mem_add_err, msg)
			else if op.kind == .Memory_Write_Update do atlas_load_str_set(&atlas_page.mem_edit_err, msg)
			else if op.kind == .Fix_Session_Preview || op.kind == .Fix_Session_Open do atlas_fix_set_note(key_t, msg, err = true)
			else if op.kind == .Finding_Merge_Preview || op.kind == .Finding_Merge_Confirm do atlas_findings_merge_preview_clear()
			else if op.kind == .Proposal_Triage && op.bval && atlas_page.inbox_selected_id == key_t do atlas_inbox_disarm()
			if !spec.silent_err {
				toast_show(msg, err = true)
				if op.kind == .Ledger_Undo || op.kind == .Ledger_Bulk_Undo do atlas_ledger_undo_refresh()
				else {
					if spec.invalidates != {} do atlas_res_invalidate(spec.invalidates, refresh = false)
					atlas_refresh_all()
				}
			}
		case .Idle, .Pending:
		}
		app.redraw = true
	}
	return changed
}

atlas_op_apply :: proc(kind: Atlas_Op_Kind, r: core.Result, key, arg1, arg2: string, uval: u64, bval: bool) -> bool {
	spec := atlas_op_spec(kind)
	if kind == .Ledger_Undo || kind == .Ledger_Bulk_Undo do atlas_ledger_undo_refresh()
	if spec.on_raw != nil {
		return spec.on_raw(r, key, arg1, arg2, uval, bval)
	}
	if !r.ok || r.pending {
		handled := spec.on_fail != nil && spec.on_fail(kind, r, key, arg1, arg2, uval, bval)
		if !handled && !spec.silent_err {
			fb := spec.fail_msg != "" ? spec.fail_msg : "Action failed"
			if !r.ok && spec.refresh_on_err && strings.contains(r.error, "expected_hash mismatch") {
				// an edit made since the list was read: the list reloads (refresh_on_err), the user tries again
				name := sp_sub_file_for_key(key)
				toast_show(fmt.tprintf("%s changed on disk; reloaded, try again", name != "" ? name : "The file"), err = true)
			} else if !r.ok {
				toast_show(r.error != "" ? r.error : fb, err = true)
			} else {
				toast_show(fmt.tprintf("%s — background core reply did not finish", fb), err = true)
			}
		}
		if spec.refresh_on_err {
			atlas_res_invalidate(spec.invalidates, refresh = true, force = kind == .Skill_Remove)
		}
		app.redraw = true
		return false
	}

	toasted := spec.on_done != nil && spec.on_done(kind, r, key, arg1, arg2, uval, bval)
	if !toasted && spec.ok_msg != "" {
		toast_show(spec.ok_msg)
	}
	if spec.refresh_all {
		if settings_page_shown() {
			atlas_res_invalidate(spec.invalidates, refresh = true)
			atlas_overview_refresh()
		} else {
			atlas_res_invalidate(spec.invalidates, refresh = false)
			atlas_refresh_all()
		}
	} else if spec.invalidates != {} {
		atlas_res_invalidate(spec.invalidates, refresh = true)
	}
	app.redraw = true
	return true
}

// ---- Full cleanup helper (used by tests to reset Atlas state with zero leaks) ----

atlas_page_cleanup :: proc() {
	heap := runtime.heap_allocator()
	atlas_ops_clear()
	atlas_evidence_cleanup()
	atlas_drawer_clear()
	atlas_skill_picker_clear()
	atlas_clear_tab_scope_filter()
	atlas_prop_ui_clear()
	atlas_adopt_restore_op_clear(abandon = false)
	for res in Atlas_Resource {
		slot := &atlas_page.res[res]
		if slot.arena_init do virtual.arena_destroy(&slot.arena)
		atlas_load_clear(&slot.load, abandon = false)
		slot^ = {}
	}
	atlas_mem_browse_stage_discard()
	atlas_insights_cleanup()
	atlas_cases_cleanup()
	delete(atlas_page.inbox_selected_id)
	delete(atlas_page.inbox_selected_case, heap)
	delete(atlas_page.inbox_expanded_id)
	delete(atlas_page.mem_search_req_query, heap)
	delete(atlas_page.mem_search_shown_query, heap)
	delete(atlas_page.mem_search_pending_q, heap)
	delete(atlas_page.mem_open_req_id, heap)
	delete(atlas_page.mem_open_err_id, heap)
	delete(atlas_page.mem_curate_err)
	delete(atlas_page.mem_selected_id)
	delete(atlas_page.mem_forget_confirm_id)
	delete(atlas_page.mem_add_project, heap)
	delete(atlas_page.mem_add_err, heap)
	delete(atlas_page.mem_edit_id, heap)
	delete(atlas_page.mem_edit_err, heap)
	delete(atlas_page.mem_field.buf)
	delete(atlas_page.mem_add_text.buf)
	delete(atlas_page.mem_add_why.buf)
	delete(atlas_page.mem_edit_text.buf)
	delete(atlas_page.mem_edit_why.buf)
	delete(atlas_page.sr_field.buf)
	atlas_page = {
		tab                 = .Chat,
		inbox_expanded      = -1,
		inbox_visible_limit = ATLAS_INBOX_PAGE_SIZE,
		prune_min_age_days  = 90,
		mem_s_all_projects  = true,
		mem_s_all_accounts  = true,
		mem_add_target      = "memory",
		mem_add_kind        = "fact",
	}
}
