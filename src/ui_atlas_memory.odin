package main

// Atlas Memory tab: Browse ("What Atlas knows" virtualized list + curate + Remember + inline Edit)
// and filtered FTS5 Search + Open + Incremental/Full Rebuild. This file: the shared types, Search,
// Open, Rebuild, the mode bar, the tab and its clicks; ui_atlas_memory_browse.odin: the browser;
// ui_atlas_memory_write.odin: + Remember and the inline Edit.

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:strconv"
import "core:strings"
import "core:time"
import "core"
import clay "../build/clay-odin"

Atlas_Mem_Mode :: enum u8 {
	Browse, // "What Atlas knows" (default)
	Search, // FTS5 search
}

Atlas_Mem_Filter :: enum u8 {
	All,
	Loaded, // "Every session"
	Recall, // "Only when relevant"
}

Atlas_Mem_Row_Kind :: enum u8 {
	Header,
	Entry,
	Load_More,
}

Atlas_Mem_Display_Row :: struct {
	kind:     Atlas_Mem_Row_Kind,
	label:    string,
	item_idx: int,
}

ATLAS_MEM_ROW_H :: f32(30)
ATLAS_MEM_DETAIL_MIN_H :: f32(120)
ATLAS_MEM_DETAIL_MAX_H :: f32(280)

@(rodata)
ATLAS_MEM_TARGETS := [3]struct{ val, label: string }{
	{"user", "User (USER.md)"},
	{"memory", "Long-term (MEMORY.md)"},
	{"recall", "Recall"},
}
@(rodata)
ATLAS_MEM_KINDS := [4]struct{ val, label: string }{
	{"fact", "Fact"},
	{"preference", "Preference"},
	{"lesson", "Lesson"},
	{"project", "Project"},
}
@(rodata)
ATLAS_MEM_SEARCH_KINDS := [4]struct{ val, label: string }{
	{"", "All"},
	{"transcript", "Transcript"},
	{"memory", "Memory"},
	{"skill", "Skill"},
}
@(rodata)
ATLAS_MEM_SEARCH_HARNESSES := [5]struct{ val, label: string }{
	{"", "All"},
	{"pi", "pi"},
	{"claude", "Claude"},
	{"codex", "Codex"},
	{"copilot", "Copilot"},
}
@(rodata)
ATLAS_MEM_SEARCH_ROLES := [4]struct{ val, label: string }{
	{"", "All"},
	{"user", "User"},
	{"assistant", "Assistant"},
	{"tool", "Tool"},
}

Atlas_Mem_Browse_Req :: struct {
	seq:            u64,
	filter:         Atlas_Mem_Filter,
	reset:          bool,
	reset_scroll:   bool,
	preserve_pages: bool,
	staged:         bool,
	target_count:   int,
	pages_fetched:  int,
	max_pages:      int,
}

Atlas_Mem_Browse_Pending :: struct {
	active:         bool,
	reset:          bool,
	reset_scroll:   bool,
	preserve_pages: bool,
	target_count:   int,
}

Atlas_Mem_Browse_Stage :: struct {
	arena:       virtual.Arena,
	arena_init:  bool,
	items:       [dynamic]core.Atlas_Wire_Memory_Item,
	total:       int,
	has_more:    bool,
	next_cursor: string,
	has_caps:    bool,
	user_used:   int,
	user_cap:    int,
	memory_used: int,
	memory_cap:  int,
}

// ---- Memory search & open ----

@(private = "file")
atlas_mem_open_reset_arena :: proc() -> runtime.Allocator {
	a := atlas_res_reset_arena(.Mem_Open)
	atlas_page.mem_open_id = ""
	atlas_page.mem_open_body = ""
	return a
}

@(private = "file")
atlas_mem_reset_arena :: proc() -> runtime.Allocator {
	a := atlas_res_reset_arena(.Mem_Search)
	atlas_page.mem_hits = make([dynamic]core.Atlas_Wire_Memory_Hit, a)
	atlas_page.mem_note = ""
	_ = atlas_mem_open_reset_arena()
	return a
}

atlas_memory_after_undo :: proc() {
	if atlas_page.mem_searched || atlas_page.res[.Mem_Search].load.async.active {
		atlas_memory_do_search_query("") // discard old hits and any open body, keep the text field
		atlas_page.mem_searched = false
	}
	slot := &atlas_page.res[.Mem_Browse]
	atlas_page.mem_restore_count = max(atlas_page.mem_restore_count, len(atlas_page.mem_items))
	atlas_load_clear(&slot.load, abandon = true)
	atlas_mem_browse_stage_discard()
	slot.loaded = false
	atlas_page.mem_items = nil
	atlas_page.mem_rows = nil
	atlas_page.mem_total = 0
	atlas_page.mem_next_cursor = ""
	atlas_page.mem_has_more = false
	atlas_page.mem_user_used, atlas_page.mem_user_cap = 0, 0
	atlas_page.mem_memory_used, atlas_page.mem_memory_cap = 0, 0
	atlas_memory_browse_refresh(reset = true, preserve_pages = true, force = true)
}

atlas_memory_do_search :: proc(force := false) {
	q := strings.trim_space(tf_text(&atlas_page.mem_field))
	atlas_memory_do_search_query(q, force)
}

atlas_memory_search_hits_visible :: proc() -> bool {
	if !atlas_page.mem_searched do return false
	l := &atlas_page.res[.Mem_Search].load
	if l.async.active || l.err != "" {
		if atlas_page.mem_search_shown_query != atlas_page.mem_search_req_query {
			return false
		}
	}
	return true
}

atlas_memory_build_search_cmd :: proc(q: string) -> core.Memory_Search {
	return core.Memory_Search{
		query        = q,
		limit        = 25,
		kind         = atlas_page.mem_s_kind,
		harness      = atlas_page.mem_s_harness,
		role         = atlas_page.mem_s_role,
		project_id   = atlas_page.mem_s_all_projects ? 0 : atlas_page.mem_s_project_id,
		all_projects = atlas_page.mem_s_all_projects,
		all_accounts = atlas_page.mem_s_all_accounts,
	}
}

@(private = "file")
atlas_memory_search_sig :: proc(q: string) -> string {
	return fmt.tprintf("%s|%s|%s|%s|%v|%d|%v",
		q, atlas_page.mem_s_kind, atlas_page.mem_s_harness, atlas_page.mem_s_role,
		atlas_page.mem_s_all_projects, atlas_page.mem_s_project_id, atlas_page.mem_s_all_accounts)
}

@(private = "file")
atlas_memory_do_search_query :: proc(q: string, force := false) {
	l := &atlas_page.res[.Mem_Search].load
	if q == "" {
		atlas_page.mem_search_seq += 1
		atlas_page.mem_open_seq += 1
		atlas_load_clear(l, abandon = true)
		atlas_load_str_set(&atlas_page.mem_search_req_query, "")
		atlas_load_str_set(&atlas_page.mem_search_shown_query, "")
		atlas_load_str_set(&atlas_page.mem_search_pending_q, "")
		atlas_load_clear(&atlas_page.res[.Mem_Open].load, abandon = true)
		atlas_load_str_set(&atlas_page.mem_open_req_id, "")
		atlas_load_str_set(&atlas_page.mem_open_err_id, "")
		_ = atlas_mem_reset_arena()
		atlas_page.mem_searched = true
		app.redraw = true
		return
	}
	sig := atlas_memory_search_sig(q)
	cmd := atlas_memory_build_search_cmd(q)
	if !client.attached || client.sock == nil {
		atlas_page.mem_search_seq += 1
		seq := atlas_page.mem_search_seq
		atlas_load_clear(l, abandon = true)
		atlas_load_str_set(&atlas_page.mem_search_req_query, sig)
		atlas_load_str_set(&atlas_page.mem_search_pending_q, "")
		atlas_page.mem_search_req_seq = seq
		r := client_run(cmd)
		atlas_memory_search_apply(r, seq, sig)
		return
	}
	if client_lost_refuse(note = false) {
		atlas_load_clear(l, abandon = false)
		atlas_load_set_err(l, LOST_NOTE)
		atlas_load_str_set(&atlas_page.mem_search_req_query, sig)
		atlas_load_str_set(&atlas_page.mem_search_pending_q, "")
		app.redraw = true
		return
	}
	if !force && l.async.active && l.async.req_id != "" && rawptr(client.sock) == l.async.sock && sig == atlas_page.mem_search_req_query {
		l.dirty = true
		atlas_load_str_set(&atlas_page.mem_search_pending_q, q)
		return
	}
	atlas_page.mem_search_seq += 1
	seq := atlas_page.mem_search_seq
	atlas_load_str_set(&atlas_page.mem_search_req_query, sig)
	atlas_load_str_set(&atlas_page.mem_search_pending_q, "")
	atlas_page.mem_search_req_seq = seq
	_, _ = atlas_load_start(l, cmd, force = true)
}

@(private = "file")
atlas_memory_search_apply :: proc(r: core.Result, seq: u64, query: string) {
	if seq != atlas_page.mem_search_seq do return
	l := &atlas_page.res[.Mem_Search].load
	if !r.ok {
		atlas_load_set_err(l, r.error != "" ? r.error : "search failed")
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(l, "background core reply did not finish")
		app.redraw = true
		return
	}
	wire: core.Atlas_Wire_Memory_Search
	ok, a := atlas_res_decode(.Mem_Search, r, &wire, "search results")
	if !ok do return

	// Drop any in-flight Memory_Open from the previous hit list.
	atlas_page.mem_open_seq += 1
	atlas_load_clear(&atlas_page.res[.Mem_Open].load, abandon = true)
	atlas_load_str_set(&atlas_page.mem_open_req_id, "")
	atlas_load_str_set(&atlas_page.mem_open_err_id, "")
	_ = atlas_mem_open_reset_arena()

	hits := make([dynamic]core.Atlas_Wire_Memory_Hit, len(wire.hits), len(wire.hits), a)
	copy(hits[:], wire.hits)
	atlas_page.mem_hits = hits
	atlas_page.mem_note = wire.note
	atlas_page.mem_searched = true
	atlas_load_str_set(&atlas_page.mem_search_shown_query, query)
	app.redraw = true
}

atlas_memory_search_poll :: proc() -> bool {
	l := &atlas_page.res[.Mem_Search].load
	status, r := client_async_poll(&l.async, ATLAS_LOAD_TIMEOUT)
	switch status {
	case .Idle:
		return false
	case .Pending:
		if l.async.active && !l.header_shown && time.tick_since(l.async.sent_at) >= ATLAS_LOAD_HEADER_DELAY {
			l.header_shown = true
			return true
		}
		return false
	case .Done:
		was_dirty := l.dirty
		req_seq := atlas_page.mem_search_req_seq
		req_q := strings.clone(atlas_page.mem_search_req_query, context.temp_allocator)
		pending_q := strings.clone(atlas_page.mem_search_pending_q, context.temp_allocator)
		l.dirty = false
		l.header_shown = false
		atlas_load_str_set(&atlas_page.mem_search_pending_q, "")
		atlas_memory_search_apply(r, req_seq, req_q)
		if was_dirty && pending_q != "" && client.sock != nil && !client.lost {
			atlas_memory_do_search_query(pending_q, force = true)
		}
		return true
	case .Lost:
		l.dirty = false
		l.header_shown = false
		atlas_load_str_set(&atlas_page.mem_search_pending_q, "")
		atlas_load_set_err(l, LOST_NOTE)
		return true
	case .Timed_Out:
		was_dirty := l.dirty
		pending_q := strings.clone(atlas_page.mem_search_pending_q, context.temp_allocator)
		l.dirty = false
		l.header_shown = false
		atlas_load_str_set(&atlas_page.mem_search_pending_q, "")
		atlas_load_set_err(l, "Timed out waiting for Deckhand's background core")
		if was_dirty && pending_q != "" && client.sock != nil && !client.lost {
			atlas_memory_do_search_query(pending_q, force = true)
		}
		return true
	}
	return false
}

atlas_memory_open_hit :: proc(idx: int) {
	if idx < 0 || idx >= len(atlas_page.mem_hits) do return
	hit_id := strings.clone(atlas_page.mem_hits[idx].id, context.temp_allocator)
	l := &atlas_page.res[.Mem_Open].load
	if l.async.active && atlas_page.mem_open_req_id != "" {
		if atlas_page.mem_open_req_id == hit_id || atlas_page.mem_open_id == hit_id {
			atlas_page.mem_open_seq += 1
			atlas_load_clear(l, abandon = true)
			atlas_load_str_set(&atlas_page.mem_open_req_id, "")
			atlas_load_str_set(&atlas_page.mem_open_err_id, "")
			app.redraw = true
			return
		}
	} else if atlas_page.mem_open_id == hit_id {
		atlas_page.mem_open_seq += 1
		atlas_load_clear(l, abandon = true)
		atlas_load_str_set(&atlas_page.mem_open_req_id, "")
		atlas_load_str_set(&atlas_page.mem_open_err_id, "")
		_ = atlas_mem_open_reset_arena()
		app.redraw = true
		return
	}
	atlas_page.mem_open_seq += 1
	seq := atlas_page.mem_open_seq
	atlas_page.mem_open_req_seq = seq
	atlas_load_str_set(&atlas_page.mem_open_req_id, hit_id)
	atlas_load_str_set(&atlas_page.mem_open_err_id, "")
	if r, ready := atlas_load_start(l, core.Memory_Open{id = hit_id, before = 3, after = 3}, force = true); ready {
		atlas_memory_open_apply(r, seq, hit_id)
	} else if l.err != "" {
		atlas_load_str_set(&atlas_page.mem_open_err_id, hit_id)
	}
}

atlas_memory_open_apply :: proc(r: core.Result, seq: u64, hit_id: string) {
	if seq != atlas_page.mem_open_seq do return
	l := &atlas_page.res[.Mem_Open].load
	if !r.ok {
		atlas_load_set_err(l, r.error != "" ? r.error : "could not open hit")
		atlas_load_str_set(&atlas_page.mem_open_err_id, hit_id)
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(l, "background core reply did not finish")
		atlas_load_str_set(&atlas_page.mem_open_err_id, hit_id)
		app.redraw = true
		return
	}
	// Validate required "content" field on a temp decode BEFORE swapping the Mem_Open arena so a
	// malformed/schema-mismatched response never frees the previous mem_open_id / mem_open_body!
	probe: core.Atlas_Wire_Memory_Open
	if atlas_decode_temp(r.data, &probe) && probe.content == "" && !strings.contains(r.data, `"content"`) {
		atlas_load_set_err(l, "unexpected memory response format")
		atlas_load_str_set(&atlas_page.mem_open_err_id, hit_id)
		app.redraw = true
		return
	}
	wire: core.Atlas_Wire_Memory_Open
	ok, oa := atlas_res_decode(.Mem_Open, r, &wire, "result")
	if !ok {
		atlas_load_str_set(&atlas_page.mem_open_err_id, hit_id)
		return
	}
	atlas_page.mem_open_id = strings.clone(hit_id, oa)
	atlas_page.mem_open_body = wire.content
	atlas_load_str_set(&atlas_page.mem_open_err_id, "")
	app.redraw = true
}

atlas_memory_open_poll :: proc() -> bool {
	l := &atlas_page.res[.Mem_Open].load
	status, r := client_async_poll(&l.async, ATLAS_LOAD_TIMEOUT)
	switch status {
	case .Idle:
		return false
	case .Pending:
		if l.async.active && !l.header_shown && time.tick_since(l.async.sent_at) >= ATLAS_LOAD_HEADER_DELAY {
			l.header_shown = true
			return true
		}
		return false
	case .Done:
		req_seq := atlas_page.mem_open_req_seq
		req_id := strings.clone(atlas_page.mem_open_req_id, context.temp_allocator)
		l.dirty = false
		l.header_shown = false
		atlas_memory_open_apply(r, req_seq, req_id)
		return true
	case .Lost:
		l.dirty = false
		l.header_shown = false
		atlas_load_set_err(l, LOST_NOTE)
		atlas_load_str_set(&atlas_page.mem_open_err_id, atlas_page.mem_open_req_id)
		return true
	case .Timed_Out:
		l.dirty = false
		l.header_shown = false
		atlas_load_set_err(l, "Timed out waiting for Deckhand's background core")
		atlas_load_str_set(&atlas_page.mem_open_err_id, atlas_page.mem_open_req_id)
		return true
	}
	return false
}

atlas_mem_rebuilding :: proc() -> bool {
	return atlas_is_indexing() || atlas_op_in_flight(.Memory_Rebuild)
}

atlas_memory_rebuild :: proc(full := false) {
	if atlas_mem_rebuilding() do return
	_ = atlas_op_start(.Memory_Rebuild, core.Memory_Rebuild{full = full, async = true}, bval = full)
	app.redraw = true
}

atlas_memory_rebuild_done :: proc(_: Atlas_Op_Kind, _: core.Result, _, _, _: string, _: u64, full: bool) -> bool {
	toast_show(full ? "Full memory index rebuild started in background…" : "Rebuilding memory index in background…")
	return true
}

@(private = "file")
atlas_mem_open_search_project_picker :: proc(anchor: [4]f32) {
	opts := make([dynamic]Picker_Option, 0, len(state.projects) + 1, context.temp_allocator)
	append(&opts, Picker_Option{
		id      = "0",
		label   = "All projects",
		checked = atlas_page.mem_s_all_projects || atlas_page.mem_s_project_id == 0,
	})
	for p in state.projects {
		if p.machine != 0 || p.group != .Projects || p.temp || p.cwd == "" do continue
		append(&opts, Picker_Option{
			id           = fmt.tprintf("%d", p.id),
			label        = core.project_display(p),
			detail       = core.fs_display(p.cwd),
			search_extra = p.cwd,
			checked      = !atlas_page.mem_s_all_projects && atlas_page.mem_s_project_id == p.id,
		})
	}
	on_pick :: proc(val: string, _: bool, _: [2]f32, _: rawptr) {
		pid, ok := strconv.parse_u64(val)
		if !ok || pid == 0 {
			atlas_page.mem_s_all_projects = true
			atlas_page.mem_s_project_id = 0
		} else {
			atlas_page.mem_s_all_projects = false
			atlas_page.mem_s_project_id = pid
		}
		if strings.trim_space(tf_text(&atlas_page.mem_field)) != "" {
			atlas_memory_do_search(force = true)
		}
		app.redraw = true
	}
	picker_open_with({
		mode        = .Single,
		kind        = .Custom,
		cb          = {on_pick = on_pick},
		anchor      = anchor,
		searchable  = true,
		placeholder = "Filter projects…",
		empty_text  = "No projects",
		min_w       = 260,
		max_w       = 420,
	}, opts[:])
}

@(private = "file")
atlas_mem_search_project_label :: proc() -> string {
	if atlas_page.mem_s_all_projects || atlas_page.mem_s_project_id == 0 do return "All projects"
	if p := core.find_project(atlas_page.mem_s_project_id); p != nil {
		return core.project_display(p^)
	}
	return "Selected project"
}

// ---- Memory UI layout ----

@(private)
atlas_mem_mode_bar :: proc(w: f32) {
	th := theme()
	mb_slot := &atlas_page.res[.Mem_Browse]
	entries_s := fmt.tprintf("%d entries", atlas_page.mem_total)
	show_loading := atlas_page.mem_mode == .Browse && mb_slot.loaded && atlas_load_show_header(mb_slot.load)
	rem_lbl := atlas_page.mem_add_open ? "Close + Remember" : "+ Remember"
	top_ws := make([dynamic]f32, 0, 6, context.temp_allocator)
	append(&top_ws, atlas_pill_w("What Atlas knows"), atlas_pill_w("Search"), atlas_pill_w(rem_lbl))
	if show_loading do append(&top_ws, text_w("Loading…", FONT_UI_SMALL))
	if atlas_page.mem_mode == .Browse do append(&top_ws, text_w(entries_s, FONT_UI_SMALL))
	append(&top_ws, atlas_pill_w("Refresh"))

	browse_filters_w := px(SP_2) + atlas_pill_w("All") + px(SP_2) + atlas_pill_w("Every session") + px(SP_2) + atlas_pill_w("Only when relevant")
	tot_top: f32 = 0
	for tw, ti in top_ws do tot_top += (ti > 0 ? px(SP_2) : 0) + tw
	if atlas_page.mem_mode == .Browse && (tot_top + px(SP_2) + browse_filters_w <= w) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			atlas_pill_btn(clay.ID("atlas_mem_mode_browse"), "What Atlas knows", {what = .Mem_Mode_Browse}, active = atlas_page.mem_mode == .Browse)
			atlas_pill_btn(clay.ID("atlas_mem_mode_search"), "Search", {what = .Mem_Mode_Search}, active = atlas_page.mem_mode == .Search)
			if clay.UI()({layout = {sizing = {clay.SizingFixed(px(SP_2)), clay.SizingFixed(1)}}}) {}
			atlas_pill_btn(clay.ID("atlas_mem_f_all"), "All", {what = .Mem_Filter_All}, active = atlas_page.mem_filter == .All)
			atlas_pill_btn(clay.ID("atlas_mem_f_loaded"), "Every session", {what = .Mem_Filter_Loaded}, active = atlas_page.mem_filter == .Loaded)
			atlas_pill_btn(clay.ID("atlas_mem_f_recall"), "Only when relevant", {what = .Mem_Filter_Recall}, active = atlas_page.mem_filter == .Recall)
			spacer()
			if show_loading do clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
			clay.TextDynamic(entries_s, txt_single(th.text_muted, FONT_UI_SMALL))
			atlas_pill_btn(clay.ID("atlas_mem_remember"), rem_lbl, {what = .Mem_Remember_Toggle}, active = atlas_page.mem_add_open)
			atlas_pill_btn(clay.ID("atlas_mem_refresh"), "Refresh", {what = .Ledger_Refresh})
		}
		return
	}

	top_rows := ui_flow_rows(top_ws[:], w, px(SP_2))
	for r in top_rows {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			for idx in r[0] ..< r[1] {
				if idx == 0 {
					atlas_pill_btn(clay.ID("atlas_mem_mode_browse"), "What Atlas knows", {what = .Mem_Mode_Browse}, active = atlas_page.mem_mode == .Browse)
				} else if idx == 1 {
					atlas_pill_btn(clay.ID("atlas_mem_mode_search"), "Search", {what = .Mem_Mode_Search}, active = atlas_page.mem_mode == .Search)
				} else if idx == 2 {
					atlas_pill_btn(clay.ID("atlas_mem_remember"), rem_lbl, {what = .Mem_Remember_Toggle}, active = atlas_page.mem_add_open)
				} else {
					if idx == 3 && len(top_rows) == 1 do spacer()
					k := idx - 3
					if show_loading {
						if k == 0 {
							clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
							continue
						}
						k -= 1
					}
					if atlas_page.mem_mode == .Browse {
						if k == 0 {
							clay.TextDynamic(entries_s, txt_single(th.text_muted, FONT_UI_SMALL))
							continue
						}
						k -= 1
					}
					atlas_pill_btn(clay.ID("atlas_mem_refresh"), "Refresh", {what = .Ledger_Refresh})
				}
			}
		}
	}
	if atlas_page.mem_mode == .Browse {
		fws := [3]f32{atlas_pill_w("All"), atlas_pill_w("Every session"), atlas_pill_w("Only when relevant")}
		for r in ui_flow_rows(fws[:], w, px(SP_2)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					switch idx {
					case 0: atlas_pill_btn(clay.ID("atlas_mem_f_all"), "All", {what = .Mem_Filter_All}, active = atlas_page.mem_filter == .All)
					case 1: atlas_pill_btn(clay.ID("atlas_mem_f_loaded"), "Every session", {what = .Mem_Filter_Loaded}, active = atlas_page.mem_filter == .Loaded)
					case 2: atlas_pill_btn(clay.ID("atlas_mem_f_recall"), "Only when relevant", {what = .Mem_Filter_Recall}, active = atlas_page.mem_filter == .Recall)
					}
				}
			}
		}
	}
}

atlas_tab_memory :: proc(w: f32) {
	th := theme()
	ov := &atlas_page.overview
	ov_slot := &atlas_page.res[.Overview]
	ms_slot := &atlas_page.res[.Mem_Search]
	mo_slot := &atlas_page.res[.Mem_Open]
	indexing := atlas_mem_rebuilding()

	atlas_mem_mode_bar(w)
	atlas_mem_remember_drawer(w)

	// Search input + Search / Rebuild Index / Full rebuild buttons (responsive wrap when narrow)
	{
		reb_lbl := indexing ? "Indexing…" : "Rebuild Index"
		full_lbl := indexing ? "Indexing…" : "Full rebuild"
		btns_w := atlas_pill_w("Search") + atlas_pill_w(reb_lbl) + atlas_pill_w(full_lbl) + px(3 * SP_2)
		stack_btns := w - btns_w < px(160)
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			box_id := clay.ID("atlas_mem_box")
			ui_hit_reg(box_id, Hit_Atlas{what = .Mem_Search_Box})
			ui_text_input({
				box_id      = box_id,
				text_id     = clay.ID("atlas_mem_text"),
				field       = &atlas_page.mem_field,
				placeholder = "Search transcripts, memory, skills…",
				focused     = atlas_input_is(.Mem_Search),
				height      = ROW_H,
				radius      = RADIUS_MD,
				weight      = FONT_UI_SMALL,
			})
			atlas_pill_btn(clay.ID("atlas_mem_go"), "Search", {what = .Mem_Search_Go}, active = true)
			if !stack_btns {
				atlas_pill_btn(clay.ID("atlas_mem_rebuild"), reb_lbl, {what = .Mem_Rebuild}, disabled = indexing)
				atlas_pill_btn(clay.ID("atlas_mem_rebuild_full"), full_lbl, {what = .Mem_Rebuild_Full}, disabled = indexing)
			}
		}
		if stack_btns {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				atlas_pill_btn(clay.ID("atlas_mem_rebuild"), reb_lbl, {what = .Mem_Rebuild}, disabled = indexing)
				atlas_pill_btn(clay.ID("atlas_mem_rebuild_full"), full_lbl, {what = .Mem_Rebuild_Full}, disabled = indexing)
			}
		}
	}

	// Filtered Memory Search controls (kind, harness, role, project scope, all accounts)
	if clay.UI(clay.ID("atlas_mem_filters"))(atlas_card_cfg(SP_2, SP_1, bg = th.bg_panel)) {
		f_inner := max(px(80), w - px(2 * SP_2))
		// Row 1: Kind
		{
			ws := [5]f32{text_w("Kind:", FONT_UI_SMALL), atlas_pill_w("All"), atlas_pill_w("Transcript"), atlas_pill_w("Memory"), atlas_pill_w("Skill")}
			for r in ui_flow_rows(ws[:], f_inner, px(SP_1)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == 0 {
							clay.Text("Kind:", txt_single(th.text_muted, FONT_UI_SMALL))
						} else {
							k := ATLAS_MEM_SEARCH_KINDS[idx - 1]
							atlas_pill_btn(clay.ID("atlas_ms_kind", u32(idx - 1)), k.label, {what = .Mem_Search_Kind, idx = idx - 1}, active = atlas_page.mem_s_kind == k.val)
						}
					}
				}
			}
		}
		// Row 2: Harness
		{
			ws := [6]f32{text_w("Harness:", FONT_UI_SMALL), atlas_pill_w("All"), atlas_pill_w("pi"), atlas_pill_w("Claude"), atlas_pill_w("Codex"), atlas_pill_w("Copilot")}
			for r in ui_flow_rows(ws[:], f_inner, px(SP_1)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == 0 {
							clay.Text("Harness:", txt_single(th.text_muted, FONT_UI_SMALL))
						} else {
							h := ATLAS_MEM_SEARCH_HARNESSES[idx - 1]
							atlas_pill_btn(clay.ID("atlas_ms_harn", u32(idx - 1)), h.label, {what = .Mem_Search_Harness, idx = idx - 1}, active = atlas_page.mem_s_harness == h.val)
						}
					}
				}
			}
		}
		// Row 3: Role + Project + All accounts
		{
			all_p_lbl := atlas_page.mem_s_all_projects ? "All projects: ON" : "All projects: OFF"
			proj_lbl := fmt.tprintf("Project: %s ▾", clip(atlas_mem_search_project_label(), px(110), FONT_UI_SMALL))
			all_a_lbl := atlas_page.mem_s_all_accounts ? "All accounts: ON" : "All accounts: OFF"
			ws := make([dynamic]f32, 0, 8, context.temp_allocator)
			append(&ws, text_w("Role:", FONT_UI_SMALL), atlas_pill_w("All"), atlas_pill_w("User"), atlas_pill_w("Assistant"), atlas_pill_w("Tool"), atlas_pill_w(all_p_lbl))
			if !atlas_page.mem_s_all_projects do append(&ws, atlas_pill_w(proj_lbl))
			acct_idx := len(ws)
			append(&ws, atlas_pill_w(all_a_lbl))
			for r in ui_flow_rows(ws[:], f_inner, px(SP_1)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == 0 {
							clay.Text("Role:", txt_single(th.text_muted, FONT_UI_SMALL))
						} else if idx <= 4 {
							rl := ATLAS_MEM_SEARCH_ROLES[idx - 1]
							atlas_pill_btn(clay.ID("atlas_ms_role", u32(idx - 1)), rl.label, {what = .Mem_Search_Role, idx = idx - 1}, active = atlas_page.mem_s_role == rl.val)
						} else if idx == 5 {
							atlas_pill_btn(clay.ID("atlas_ms_all_proj"), all_p_lbl, {what = .Mem_Search_All_Projects}, active = atlas_page.mem_s_all_projects)
						} else if idx == acct_idx {
							atlas_pill_btn(clay.ID("atlas_ms_all_acct"), all_a_lbl, {what = .Mem_Search_All_Accounts}, active = atlas_page.mem_s_all_accounts)
						} else {
							atlas_pill_btn(clay.ID("atlas_ms_proj_pick"), proj_lbl, {what = .Mem_Search_Project_Pick}, active = atlas_page.mem_s_project_id != 0)
						}
					}
				}
			}
		}
	}

	// Quick-open file chips + index stats summary
	{
		qfiles := [3]struct{ label, path: string }{
			{"USER.md", ov.paths.user_md},
			{"MEMORY.md", ov.paths.memory_md},
			{"FORGOTTEN.md", ov.paths.forgotten_md},
		}
		stats_s := clip(indexing ? "Indexing…" : ((!ov_slot.loaded && ov_slot.load.async.active) ? "Loading…" : fmt.tprintf("%d docs · %d chunks · %s", ov.memory.docs, ov.memory.chunks, atlas_fmt_bytes(ov.memory.db_bytes))), max(px(80), w * 0.45), FONT_UI_SMALL)
		qidxs := make([dynamic]int, 0, 3, context.temp_allocator)
		qws := make([dynamic]f32, 0, 4, context.temp_allocator)
		for qf, qi in qfiles {
			if qf.path == "" do continue
			append(&qidxs, qi)
			append(&qws, atlas_pill_w(qf.label))
		}
		stats_slot := len(qws)
		append(&qws, text_w(stats_s, FONT_UI_SMALL))
		qrows := ui_flow_rows(qws[:], w, px(SP_2))
		for r in qrows {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					if idx == stats_slot {
						if len(qrows) == 1 do spacer()
						clay.TextDynamic(stats_s, txt_single(indexing ? th.accent : th.text_muted, FONT_UI_SMALL))
					} else {
						qi := qidxs[idx]
						atlas_pill_btn(clay.ID("atlas_qfile", u32(qi)), qfiles[qi].label, {what = .Quick_File, idx = qi})
					}
				}
			}
		}
	}

	atlas_res_err(.Overview, "Atlas overview", w)
	hits_vis := atlas_memory_search_hits_visible()
	if hits_vis && atlas_page.mem_note != "" {
		clay.TextDynamic(clip(atlas_page.mem_note, w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
	}
	if ms_slot.load.err != "" {
		ui_err_line(fmt.tprintf("Could not search memory: %s — click Search or Refresh to retry.", ms_slot.load.err), w, max_lines = 2)
	}
	if hits_vis && atlas_load_show_header(ms_slot.load) {
		clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
	}
	if !hits_vis {
		if ms_slot.load.async.active {
			clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		} else if ms_slot.load.err != "" {
			// Error already shown above.
		} else {
			atlas_wrap_text("Type a query and press Enter or Search to search Atlas's local memory index.", w, th.text_muted, 3)
		}
		return
	}
	if len(atlas_page.mem_hits) == 0 {
		if ms_slot.load.async.active {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		} else if ms_slot.load.err != "" {
			// Error already shown above.
		} else {
			clay.Text("No matching memory hits.", txt(th.text_muted, FONT_UI_SMALL))
		}
		return
	}

	for hit, i in atlas_page.mem_hits {
		hid := clay.ID("atlas_mem_hit", u32(i))
		h_act := Hit_Atlas{what = .Mem_Hit, idx = i}
		ui_hit_reg(hid, h_act)
		open := atlas_page.mem_open_id == hit.id
		loading_this := mo_slot.load.async.active && atlas_page.mem_open_req_id == hit.id
		err_this := mo_slot.load.err != "" && atlas_page.mem_open_err_id == hit.id
		hov := atlas_hovered(h_act)
		if clay.UI(hid)(atlas_card_cfg(SP_3, SP_1, bg = open || hov ? mix(th.bg_elevated, th.text, TINT_BUTTON_HOVER) : th.bg_elevated, border_col = open ? th.accent : th.border)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				tag := hit.harness != "" ? hit.harness : hit.kind
				if tag != "" do ui_badge(tag, th.accent)
				if hit.date != "" do clay.TextDynamic(hit.date, txt_single(th.text_muted, FONT_UI_SMALL))
				spacer()
				clay.TextDynamic(open ? "▾" : "▸", txt_single(th.text_muted, FONT_UI_SMALL))
			}
			if hit.title != "" {
				clay.TextDynamic(clip(hit.title, max(px(60), w - px(2 * SP_3)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
			}
			if hit.excerpt != "" {
				atlas_wrap_text(hit.excerpt, max(px(60), w - px(2 * SP_3)), th.text_secondary, 3)
			}
			if loading_this {
				clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
			} else if err_this {
				ui_err_line(fmt.tprintf("Could not open hit: %s — click to retry.", mo_slot.load.err), max(px(60), w - px(2 * SP_3)), max_lines = 2)
			}
			if open && atlas_page.mem_open_body != "" {
				if clay.UI()({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2))},
					backgroundColor = cc(th.bg_app),
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					atlas_wrap_text(atlas_page.mem_open_body, max(px(60), w - px(2 * SP_3 + 2 * SP_2)), th.text, 18)
				}
			}
		}
	}
}

atlas_memory_click :: proc(h: Hit_Atlas) -> bool {
	#partial switch h.what {
	case .Mem_Search_Box:
		atlas_focus_set(.Mem_Search)
	case .Mem_Search_Go:
		atlas_memory_do_search(force = true)
	case .Mem_Rebuild:
		atlas_memory_rebuild(full = false)
	case .Mem_Rebuild_Full:
		atlas_memory_rebuild(full = true)
	case .Mem_Remember_Toggle:
		if atlas_page.mem_add_open do atlas_memory_add_close(clear_fields = false)
		else do atlas_memory_add_open()
	case .Mem_Remember_Text:
		atlas_focus_set(.Mem_Add_Text)
	case .Mem_Remember_Why:
		atlas_focus_set(.Mem_Add_Why)
	case .Mem_Remember_Target:
		if h.idx >= 0 && h.idx < len(ATLAS_MEM_TARGETS) do atlas_page.mem_add_target = ATLAS_MEM_TARGETS[h.idx].val
	case .Mem_Remember_Kind:
		if h.idx >= 0 && h.idx < len(ATLAS_MEM_KINDS) do atlas_page.mem_add_kind = ATLAS_MEM_KINDS[h.idx].val
	case .Mem_Remember_Project:
		atlas_mem_open_add_project_picker(anchor_of(clay.ID("atlas_mem_add_proj"), app.pointer))
	case .Mem_Remember_Save:
		atlas_memory_add_submit()
	case .Mem_Remember_Cancel:
		atlas_memory_add_close(clear_fields = false)
	case .Mem_Edit_Start:
		atlas_memory_edit_start()
	case .Mem_Edit_Text:
		atlas_focus_set(.Mem_Edit_Text)
	case .Mem_Edit_Why:
		atlas_focus_set(.Mem_Edit_Why)
	case .Mem_Edit_Save:
		atlas_memory_edit_submit()
	case .Mem_Edit_Cancel:
		atlas_memory_edit_close()
	case .Mem_Search_Kind:
		if h.idx >= 0 && h.idx < len(ATLAS_MEM_SEARCH_KINDS) {
			atlas_page.mem_s_kind = ATLAS_MEM_SEARCH_KINDS[h.idx].val
			if strings.trim_space(tf_text(&atlas_page.mem_field)) != "" do atlas_memory_do_search(force = true)
		}
	case .Mem_Search_Harness:
		if h.idx >= 0 && h.idx < len(ATLAS_MEM_SEARCH_HARNESSES) {
			atlas_page.mem_s_harness = ATLAS_MEM_SEARCH_HARNESSES[h.idx].val
			if strings.trim_space(tf_text(&atlas_page.mem_field)) != "" do atlas_memory_do_search(force = true)
		}
	case .Mem_Search_Role:
		if h.idx >= 0 && h.idx < len(ATLAS_MEM_SEARCH_ROLES) {
			atlas_page.mem_s_role = ATLAS_MEM_SEARCH_ROLES[h.idx].val
			if strings.trim_space(tf_text(&atlas_page.mem_field)) != "" do atlas_memory_do_search(force = true)
		}
	case .Mem_Search_All_Projects:
		atlas_page.mem_s_all_projects = !atlas_page.mem_s_all_projects
		if atlas_page.mem_s_all_projects do atlas_page.mem_s_project_id = 0
		if strings.trim_space(tf_text(&atlas_page.mem_field)) != "" do atlas_memory_do_search(force = true)
	case .Mem_Search_Project_Pick:
		atlas_mem_open_search_project_picker(anchor_of(clay.ID("atlas_ms_proj_pick"), app.pointer))
	case .Mem_Search_All_Accounts:
		atlas_page.mem_s_all_accounts = !atlas_page.mem_s_all_accounts
		if strings.trim_space(tf_text(&atlas_page.mem_field)) != "" do atlas_memory_do_search(force = true)
	case .Mem_Hit:
		atlas_memory_open_hit(h.idx)
	case .Mem_Mode_Browse:
		if atlas_page.mem_mode != .Browse {
			atlas_page.mem_mode = .Browse
			atlas_focus_clear()
			atlas_memory_browse_refresh(reset = true, reset_scroll = false, preserve_pages = true)
		}
	case .Mem_Mode_Search:
		if atlas_page.mem_mode != .Search {
			atlas_page.mem_mode = .Search
			// the keyboard goes to the search box: never to an Edit (or + Remember) box Search hides
			if atlas_input_focused() && !atlas_input_is(.Mem_Search) do atlas_focus_set(.Mem_Search)
		}
	case .Mem_Filter_All:
		if atlas_page.mem_filter != .All {
			atlas_page.mem_filter = .All
			atlas_memory_browse_refresh(reset = true, reset_scroll = true)
		}
	case .Mem_Filter_Loaded:
		if atlas_page.mem_filter != .Loaded {
			atlas_page.mem_filter = .Loaded
			atlas_memory_browse_refresh(reset = true, reset_scroll = true)
		}
	case .Mem_Filter_Recall:
		if atlas_page.mem_filter != .Recall {
			atlas_page.mem_filter = .Recall
			atlas_memory_browse_refresh(reset = true, reset_scroll = true)
		}
	case .Mem_Row_Select:
		if h.idx >= 0 && h.idx < len(atlas_page.mem_items) {
			atlas_mem_set_selected_id(atlas_page.mem_items[h.idx].id)
			atlas_mem_set_curate_err("")
		}
	case .Mem_Load_More:
		if atlas_page.mem_has_more {
			atlas_memory_browse_refresh(reset = false)
		}
	case .Mem_Curate_Lock:
		if it, ok := atlas_memory_selected_item(); ok {
			atlas_memory_curate(it.locked ? "unlock" : "lock")
		}
	case .Mem_Curate_Move_Memory:
		atlas_memory_curate("move", "memory")
	case .Mem_Curate_Move_User:
		atlas_memory_curate("move", "user")
	case .Mem_Curate_Move_Recall:
		atlas_memory_curate("move", "recall")
	case .Mem_Curate_Forget:
		if app.clicks >= 2 do break
		if it, ok := atlas_memory_selected_item(); ok && !it.locked && !atlas_row_mutating(.Memory_Curate, it.id) {
			if atlas_page.mem_forget_confirm_id == it.id {
				atlas_mem_set_forget_confirm("")
				atlas_memory_curate("forget")
			} else {
				atlas_mem_set_forget_confirm(it.id)
			}
		}
	case .Mem_Curate_Forget_Cancel:
		atlas_mem_set_forget_confirm("")
	case .Mem_Open_File:
		atlas_memory_open_selected_file()
	case .Quick_File:
		pths := &atlas_page.overview.paths
		paths := [3]string{pths.user_md, pths.memory_md, pths.forgotten_md}
		labels := [3]string{"USER.md", "MEMORY.md", "FORGOTTEN.md"}
		if h.idx >= 0 && h.idx < 3 do atlas_open_file_path(paths[h.idx], labels[h.idx])
	case:
		return false
	}
	return true
}
