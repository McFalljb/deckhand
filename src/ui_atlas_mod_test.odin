package main

// Focused unit tests for PR 4b: Atlas Modularization & Structural Code Reduction.
// Verifies:
// 1. Clip-scoped ui_hit_reg prevents scrolled-off Atlas buttons outside the scroll viewport from hitting.
// 2. Derived atlas_row_mutating tracks in-flight ops and clears cleanly on done / error / timeout.
// 3. Atlas_Drawer tagged union enforces mutual exclusion and frees strings with zero leaks.
// 4. Canonical "atlas_input" and all 6 legacy Atlas focus widget IDs are accepted by core & routed in focused_field().

import "base:runtime"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"
import cw "corewire"
import clay "../build/clay-odin"

// 1. Clip-scoped ui_hit_reg: buttons scrolled outside the scroll viewport MUST NOT hit,
//    while visible buttons inside the scroll viewport DO hit.
@(test)
atlas_mod_hit_reg_clip_blocks_scrolled_off_buttons :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	app.dpi = 1

	scroll_id := clay.ID("atlas_clip_test_scroll")
	btn_inside_id := clay.ID("atlas_clip_btn_in")
	btn_below_id := clay.ID("atlas_clip_btn_below")

	clay.SetLayoutDimensions({800, 600})
	ui_hit_reset()
	clay.BeginLayout()
	if clay.UI(clay.ID("atlas_clip_root"))({
		layout = {
			sizing          = {clay.SizingFixed(800), clay.SizingFixed(600)},
			layoutDirection = .TopToBottom,
		},
	}) {
		// 120px-tall scroll container clipped vertically, with 2 buttons:
		// btn_inside at y=0..40 (visible), spacer 200px, btn_below at y=240..280 (scrolled off below clip!).
		if clay.UI(scroll_id)({
			layout = {
				sizing          = {clay.SizingFixed(400), clay.SizingFixed(120)},
				layoutDirection = .TopToBottom,
			},
			clip = {vertical = true},
		}) {
			ui_hit_clip_begin(scroll_id)
			defer ui_hit_clip_end()

			ui_hit_reg(btn_inside_id, Hit_Atlas{what = .Open_Inbox})
			if clay.UI(btn_inside_id)({
				layout = {sizing = {clay.SizingFixed(200), clay.SizingFixed(40)}},
			}) {}

			if clay.UI(clay.ID("atlas_clip_spacer"))({
				layout = {sizing = {clay.SizingFixed(200), clay.SizingFixed(200)}},
			}) {}

			ui_hit_reg(btn_below_id, Hit_Atlas{what = .Review_Run})
			if clay.UI(btn_below_id)({
				layout = {sizing = {clay.SizingFixed(200), clay.SizingFixed(40)}},
			}) {}
		}
	}
	_ = clay.EndLayout(0)

	in_el := clay.GetElementData(btn_inside_id)
	out_el := clay.GetElementData(btn_below_id)
	scroll_el := clay.GetElementData(scroll_id)
	testing.expect(t, in_el.found && out_el.found && scroll_el.found, "test elements laid out")
	testing.expect(t, out_el.boundingBox.y >= scroll_el.boundingBox.y + scroll_el.boundingBox.height,
		"btn_below is positioned below the scroll container viewport")

	// Pointer over btn_inside (inside scroll viewport) -> hits Hit_Atlas{.Open_Inbox}.
	clay.SetPointerState({in_el.boundingBox.x + 20, in_el.boundingBox.y + 15}, false)
	testing.expect_value(t, ui_hit_lookup(), Hit(Hit_Atlas{what = .Open_Inbox}))

	// Pointer over btn_below's raw bounding box (outside scroll viewport!) -> MUST NOT hit!
	clay.SetPointerState({out_el.boundingBox.x + 20, out_el.boundingBox.y + 15}, false)
	testing.expect_value(t, ui_hit_lookup(), Hit(nil))

	// Non-clip container test: a container WITHOUT Clay `clip` (like atlas_mem_browse_wrap / panels)
	// still blocks hits outside its bounding box solely via ui_kit's `clip_id` check!
	nonclip_id := clay.ID("atlas_nonclip_box")
	overflow_btn_id := clay.ID("atlas_nonclip_overflow_btn")
	ui_hit_reset()
	clay.BeginLayout()
	if clay.UI(clay.ID("atlas_clip_root2"))({
		layout = {sizing = {clay.SizingFixed(800), clay.SizingFixed(600)}, layoutDirection = .TopToBottom},
	}) {
		if clay.UI(nonclip_id)({
			layout = {sizing = {clay.SizingFixed(200), clay.SizingFixed(60)}, layoutDirection = .TopToBottom},
		}) {
			ui_hit_clip_begin(nonclip_id)
			defer ui_hit_clip_end()
			if clay.UI(clay.ID("atlas_nonclip_spacer"))({
				layout = {sizing = {clay.SizingFixed(100), clay.SizingFixed(120)}},
			}) {}
			ui_hit_reg(overflow_btn_id, Hit_Atlas{what = .Mem_Rebuild})
			if clay.UI(overflow_btn_id)({
				layout = {sizing = {clay.SizingFixed(120), clay.SizingFixed(30)}},
			}) {}
		}
	}
	_ = clay.EndLayout(0)
	nc_el := clay.GetElementData(nonclip_id)
	ov_el := clay.GetElementData(overflow_btn_id)
	testing.expect(t, nc_el.found && ov_el.found, "non-clip test elements laid out")
	clay.SetPointerState({ov_el.boundingBox.x + 15, ov_el.boundingBox.y + 10}, false)
	testing.expect(t, clay.PointerOver(overflow_btn_id), "Clay itself considers non-clipped overflow child hovered")
	testing.expect(t, !clay.PointerOver(nonclip_id), "pointer is outside non-clip container bounds")
	testing.expect_value(t, ui_hit_lookup(), Hit(nil))
}

// 2. Derived atlas_row_mutating tracks active ops and clears cleanly on completion, failure, and timeout.
@(test)
atlas_mod_derived_mutating_lifecycle :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()

	saved_client := client
	saved_atlas := atlas_page
	saved_redraw := app.redraw
	saved_toast := toast
	toast = {}
	defer {
		toast_clear()
		toast = saved_toast
		atlas_page_cleanup()
		atlas_page = saved_atlas
		app.redraw = saved_redraw
		client = saved_client
	}

	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	defer {
		for k, r in client.results {
			core.result_free(r)
			delete(k, heap)
		}
		delete(client.results)
		for k in client.abandoned do delete(k, heap)
		delete(client.abandoned)
		for _, v in client.tab_facts_sent do delete(v, heap)
		delete(client.tab_facts_sent)
		delete(client.facts_sent, heap)
	}

	sock_win: cw.Sock_Transport
	sock_core: cw.Sock_Transport
	cw.sock_open(&sock_win, fds[0])
	cw.sock_open(&sock_core, fds[1])
	defer cw.sock_destroy(&sock_win)
	defer cw.sock_destroy(&sock_core)
	client.sock = &sock_win

	atlas_page = {tab = .Mods, inbox_expanded = -1}
	ma := atlas_res_reset_arena(.Mods)
	mods := make([dynamic]core.Atlas_Wire_Mod, 0, 1, ma)
	append(&mods, core.Atlas_Wire_Mod{id = strings.clone("mod-x", ma), name = strings.clone("Mod X", ma), status = strings.clone("pending_approval", ma), hash = strings.clone("h-x", ma)})
	atlas_page.mods = mods[:]
	atlas_page.res[.Mods].loaded = true

	// Initially false.
	testing.expect(t, !atlas_mod_mutating("mod-x"), "mod-x initially not mutating")

	// (a) Completion path: true while in flight, STAYS true after ok reply while Mods refresh is
	//     in flight (preventing duplicate click on stale row), then clears once Mods refresh lands!
	atlas_page_click({what = .Mod_Approve, idx = 0})
	testing.expect(t, atlas_mod_mutating("mod-x"), "mod-x mutating while approve in flight")
	testing.expect(t, !atlas_mod_mutating("other-mod"), "unrelated mod is not mutating")
	testing.expect_value(t, len(atlas_page.ops), 1)
	req1 := strings.clone(atlas_page.ops[0].async.req_id, context.temp_allocator)
	client.results[strings.clone(req1, heap)] = core.Result{ok = true}
	_ = atlas_page_tick()
	testing.expect(t, atlas_page.res[.Mods].load.async.active, "Mods refresh started after approve ok")
	testing.expect(t, atlas_mod_mutating("mod-x"), "mod-x stays mutating until Mods refresh completes")
	mods_req := strings.clone(atlas_page.res[.Mods].load.async.req_id, context.temp_allocator)
	client.results[strings.clone(mods_req, heap)] = core.Result{ok = true, data = strings.clone(`{"mods":[]}`, heap)}
	_ = atlas_page_tick()
	testing.expect(t, !atlas_mod_mutating("mod-x"), "mod-x mutating cleared once Mods refresh landed")
	// Re-seed mod-x for error and timeout checks below.
	ma2 := atlas_res_reset_arena(.Mods)
	mods2 := make([dynamic]core.Atlas_Wire_Mod, 0, 1, ma2)
	append(&mods2, core.Atlas_Wire_Mod{id = strings.clone("mod-x", ma2), name = strings.clone("Mod X", ma2), status = strings.clone("pending_approval", ma2), hash = strings.clone("h-x", ma2)})
	atlas_page.mods = mods2[:]
	atlas_page.res[.Mods].loaded = true

	// (b) Error path: true while in flight, false after error reply.
	atlas_page_click({what = .Mod_Disable, idx = 0})
	testing.expect(t, atlas_mod_mutating("mod-x"), "mod-x mutating while disable in flight")
	req2 := strings.clone(atlas_page.ops[0].async.req_id, context.temp_allocator)
	client.results[strings.clone(req2, heap)] = core.Result{ok = false, error = strings.clone("hash mismatch", heap)}
	_ = atlas_page_tick()
	testing.expect(t, !atlas_mod_mutating("mod-x"), "mod-x mutating cleared after error reply")

	// (c) Timeout path: true while in flight, false after ATLAS_ACTION_TIMEOUT elapses.
	atlas_page_click({what = .Mod_Revert, idx = 0})
	testing.expect(t, atlas_mod_mutating("mod-x"), "mod-x mutating while revert in flight")
	atlas_page.ops[0].async.sent_at = time.Tick{_nsec = time.tick_now()._nsec - i64(ATLAS_ACTION_TIMEOUT + time.Second)}
	_ = atlas_page_tick()
	testing.expect(t, !atlas_mod_mutating("mod-x"), "mod-x mutating cleared after timeout")

	client.sock = nil
}

// 3. Atlas_Drawer mutual exclusion & zero string leaks across drawer transitions.
@(test)
atlas_mod_drawer_mutual_exclusion_and_no_leaks :: proc(t: ^testing.T) {
	saved_atlas := atlas_page
	defer atlas_page = saved_atlas

	heap := runtime.heap_allocator()
	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
	defer atlas_drawer_clear()

	atlas_drawer_set(Atlas_Drawer_Inst_Adopt{
		source_path = strings.clone("/tmp/a/AGENTS.md", heap),
		dest_path   = strings.clone("/tmp/b/AGENTS.md", heap),
		target      = strings.clone("global", heap),
		harness     = strings.clone("pi", heap),
		account     = strings.clone("default", heap),
		digest      = strings.clone("dig-1", heap),
	})
	_, is_inst := atlas_page.drawer.(Atlas_Drawer_Inst_Adopt)
	testing.expect(t, is_inst, "Inst_Adopt drawer open")

	// Opening Skill_Remove replaces Inst_Adopt cleanly (mutual exclusion).
	atlas_drawer_set(Atlas_Drawer_Skill_Remove{
		kind        = strings.clone("deckhand", heap),
		name        = strings.clone("demo-skill", heap),
		source_path = strings.clone("/tmp/skills/demo-skill", heap),
	})
	_, is_inst_after := atlas_page.drawer.(Atlas_Drawer_Inst_Adopt)
	_, is_rm := atlas_page.drawer.(Atlas_Drawer_Skill_Remove)
	testing.expect(t, !is_inst_after && is_rm, "Skill_Remove replaced Inst_Adopt exclusively")

	// atlas_drawer_clear_if on a non-matching type MUST NOT clear the open drawer.
	atlas_drawer_clear_if(Atlas_Drawer_Subprof_Reset)
	_, still_rm := atlas_page.drawer.(Atlas_Drawer_Skill_Remove)
	testing.expect(t, still_rm, "clear_if non-matching variant preserves current drawer")

	// Opening Subprof_Clone replaces Skill_Remove; clear_if matching type clears it.
	atlas_drawer_set(Atlas_Drawer_Subprof_Clone{key = strings.clone("worker", heap)})
	_, is_clone := atlas_page.drawer.(Atlas_Drawer_Subprof_Clone)
	testing.expect(t, is_clone, "Subprof_Clone replaced Skill_Remove")
	atlas_drawer_clear_if(Atlas_Drawer_Subprof_Clone)
	testing.expect(t, atlas_page.drawer == nil, "clear_if matching variant cleared drawer to nil")

	// Exercise remaining variants to verify atlas_drawer_clear handles all 11 union members cleanly.
	atlas_drawer_set(Atlas_Drawer_Skill_Adopt{
		source_path = strings.clone("/tmp/sk", heap),
		slug        = strings.clone("sk", heap),
		description = strings.clone("desc", heap),
		harness     = strings.clone("claude", heap),
		account     = strings.clone("default", heap),
		digest      = strings.clone("d", heap),
		asset_files = strings.clone("a.sh", heap),
		projects    = strings.clone("/tmp/p", heap),
	})
	atlas_drawer_set(Atlas_Drawer_Skills_Adopt_All{count = 2, digest = strings.clone("d2", heap)})
	atlas_adopt_confirm_set("ad-1", "/tmp/src", "/tmp/dst", true, false)
	atlas_drawer_set(Atlas_Drawer_Subprof_New{err = strings.clone("bad slug", heap)})
	atlas_drawer_set(Atlas_Drawer_Subprof_Meta{key = strings.clone("reviewer", heap)})
	atlas_drawer_set(Atlas_Drawer_Subprof_Reset{role_key = strings.clone("researcher", heap)})
	atlas_drawer_set(Atlas_Drawer_Subprof_Adopt{source_path = strings.clone("/tmp/agent.md", heap), archive = true})
	atlas_drawer_set(Atlas_Drawer_Subprof_Adopt_All{archive = true})
	atlas_drawer_clear()
	testing.expect(t, atlas_page.drawer == nil, "final drawer cleared to nil")
}

// 4. Unified canonical "atlas_input" AND all 6 legacy Atlas focus widget IDs are accepted by core
//    and resolve cleanly through focused_field().
@(test)
atlas_mod_focus_widget_canonical_and_legacy_compat :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_state := state^
	saved_atlas := atlas_page
	defer {
		atlas_page_cleanup()
		atlas_page = saved_atlas
		state^ = saved_state
	}

	// Verify core.Set_Focus accepts canonical "atlas_input" AND all 6 legacy Atlas focus widget IDs.
	all_ids := [7]string{
		"atlas_input",
		"atlas_memory_search",
		"atlas_sr_search",
		"atlas_skill_proj_filter",
		"atlas_subprof_slug",
		"atlas_subprof_clone_slug",
		"atlas_subprof_meta_input",
	}
	for wid in all_ids {
		r := core.run_command(core.Set_Focus{widget = wid}, {kind = .UI})
		testing.expectf(t, r.ok, "core.Set_Focus rejected %q: %s", wid, r.error)
		testing.expect_value(t, state.focus_widget, wid)
	}

	// Verify focused_field() routes canonical "atlas_input" according to active tab/drawer AND
	// routes legacy IDs directly to their corresponding fields.
	hs := core.Open_Session{id = 7701, home = true, cwd = "/tmp"}
	append(&hs.tabs, core.Tab{id = 7710, title = "Memory", kind = core.Atlas_View_Tab{view = .Memory}, pinned = true})
	append(&hs.tabs, core.Tab{id = 7711, title = "Skills", kind = core.Atlas_View_Tab{view = .Skills_Rules}, pinned = true})
	hs.active_tab = 7710
	core.session_panes_init(&hs)
	append(&state.open_sessions, hs)
	state.home = 7701
	state.current_session = 7701
	state.home_open = true
	defer {
		for &s in state.open_sessions {
			delete(s.tabs)
			delete(s.panes)
			delete(s.nodes)
			delete(s.pane_mru)
		}
		clear(&state.open_sessions)
	}

	atlas_page = {tab = .Memory, mem_mode = .Search, inbox_expanded = -1}
	state.focus_widget = "atlas_input"
	f_mem, _, _ := focused_field()
	testing.expect(t, f_mem == &atlas_page.mem_field, "canonical atlas_input routes to mem_field on Memory tab")

	// Switch to Skills_Rules with no drawer -> routes to sr_field.
	state.open_sessions[0].active_tab = 7711
	state.open_sessions[0].panes[0].active = 7711
	atlas_page.tab = .Skills_Rules
	f_sr, _, _ := focused_field()
	testing.expect(t, f_sr == &atlas_page.sr_field, "canonical atlas_input routes to sr_field on Skills_Rules tab")

	// Open Subprof_New drawer -> canonical atlas_input routes to drawer_field.
	atlas_drawer_set(Atlas_Drawer_Subprof_New{})
	f_dr, _, _ := focused_field()
	testing.expect(t, f_dr == &atlas_page.drawer_field, "canonical atlas_input routes to drawer_field when drawer open")
	atlas_drawer_clear()

	// Legacy IDs continue routing cleanly.
	state.focus_widget = "atlas_memory_search"
	f_leg_mem, _, _ := focused_field()
	testing.expect(t, f_leg_mem == &atlas_page.mem_field, "legacy atlas_memory_search routes to mem_field")

	state.focus_widget = "atlas_sr_search"
	f_leg_sr, _, _ := focused_field()
	testing.expect(t, f_leg_sr == &atlas_page.sr_field, "legacy atlas_sr_search routes to sr_field")

	state.focus_widget = "atlas_subprof_slug"
	atlas_drawer_set(Atlas_Drawer_Subprof_New{})
	f_leg_sub, _, _ := focused_field()
	testing.expect(t, f_leg_sub == &atlas_page.drawer_field, "legacy atlas_subprof_slug routes to drawer_field")
	atlas_drawer_clear()

	// atlas_focus_set routes through canonical "atlas_input".
	atlas_focus_set(.Sr_Search)
	core.inbox_drain()
	testing.expect_value(t, state.focus_widget, "atlas_input")
	f_set, _, _ := focused_field()
	testing.expect(t, f_set == &atlas_page.sr_field, "atlas_focus_set(.Sr_Search) routes via atlas_input to sr_field")
	atlas_focus_clear()
	core.inbox_drain()
	testing.expect_value(t, state.focus_widget, "")
}

// 5. Mem_Open schema mismatch preserves old arena (no UAF) and late adopt preview never clobbers
//    an unrelated drawer opened by the user while the preview was in flight.
@(test)
atlas_mod_mem_open_no_uaf_and_late_preview_drawer_guard :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_atlas := atlas_page
	saved_toast := toast
	toast = {}
	defer {
		toast_clear()
		toast = saved_toast
		atlas_page_cleanup()
		atlas_page = saved_atlas
	}

	atlas_page = {tab = .Memory, inbox_expanded = -1}
	// First, load a valid memory open response into Mem_Open's arena.
	atlas_page.mem_open_seq = 1
	atlas_memory_open_apply(core.Result{ok = true, data = `{"content":"original body text"}`}, 1, "hit-1")
	testing.expect_value(t, atlas_page.mem_open_id, "hit-1")
	testing.expect_value(t, atlas_page.mem_open_body, "original body text")

	// Now a schema-mismatched response missing "content" arrives: MUST fail cleanly WITHOUT
	// freeing the old Mem_Open arena, so mem_open_id and mem_open_body remain valid!
	atlas_page.mem_open_seq = 2
	atlas_memory_open_apply(core.Result{ok = true, data = `{"id":"hit-2"}`}, 2, "hit-2")
	testing.expect_value(t, atlas_page.res[.Mem_Open].load.err, "unexpected memory response format")
	testing.expect_value(t, atlas_page.mem_open_id, "hit-1")
	testing.expect_value(t, atlas_page.mem_open_body, "original body text")

	// Late adopt preview or restore overwrite replies arriving while user is typing in
	// Subprof_New drawer MUST NOT clobber the active drawer or its input field!
	atlas_drawer_set(Atlas_Drawer_Subprof_New{})
	tf_set(&atlas_page.drawer_field, "my-custom-agent")

	atlas_inst_adopt_preview_apply(core.Result{ok = true, data = `{"source_path":"/tmp/CLAUDE.md","dest_path":"/tmp/dest.md","target":"global","harness":"claude","digest":"d1","bytes":10}`})
	_, still_subprof_1 := atlas_page.drawer.(Atlas_Drawer_Subprof_New)
	testing.expect(t, still_subprof_1, "late inst adopt preview must not replace Subprof_New drawer")
	testing.expect_value(t, tf_text(&atlas_page.drawer_field), "my-custom-agent")

	atlas_skill_adopt_preview_apply(core.Result{ok = true, data = `{"source_path":"/tmp/sk/SKILL.md","slug":"sk","harness":"claude","digest":"d2","file_count":1}`})
	_, still_subprof_2 := atlas_page.drawer.(Atlas_Drawer_Subprof_New)
	testing.expect(t, still_subprof_2, "late skill adopt preview must not replace Subprof_New drawer")
	testing.expect_value(t, tf_text(&atlas_page.drawer_field), "my-custom-agent")

	atlas_skills_adopt_all_preview_apply(core.Result{ok = true, data = `{"count":2,"digest":"d3"}`})
	_, still_subprof_3 := atlas_page.drawer.(Atlas_Drawer_Subprof_New)
	testing.expect(t, still_subprof_3, "late bulk skill adopt preview must not replace Subprof_New drawer")
	testing.expect_value(t, tf_text(&atlas_page.drawer_field), "my-custom-agent")

	toast_clear()
	atlas_adoption_restore_apply(core.Result{ok = false, error = "file already exists at source_path"}, "ad1", "/tmp/a.md", "/tmp/b.md", false, false, false)
	_, still_subprof_4 := atlas_page.drawer.(Atlas_Drawer_Subprof_New)
	testing.expect(t, still_subprof_4, "late restore overwrite error must not replace Subprof_New drawer")
	testing.expect_value(t, tf_text(&atlas_page.drawer_field), "my-custom-agent")
	testing.expect(t, toast.err && strings.contains(toast.text, "already exists at source_path"), "blocked restore overwrite surfaces error toast instead of silently dropping")
}
