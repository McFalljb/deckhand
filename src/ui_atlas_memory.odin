package main

// Atlas Memory tab: Browse ("What Atlas knows" virtualized list + curate + Remember + inline Edit)
// and filtered FTS5 Search + Open + Incremental/Full Rebuild.

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:path/filepath"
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

// ---- + Remember (Memory_Write op="add") & inline Edit (Memory_Write op="update") ----

atlas_memory_add_open :: proc() {
	atlas_page.mem_add_open = true
	if atlas_page.mem_add_target == "" do atlas_page.mem_add_target = "memory"
	if atlas_page.mem_add_kind == "" do atlas_page.mem_add_kind = "fact"
	atlas_load_str_set(&atlas_page.mem_add_err, "")
	atlas_focus_set(.Mem_Add_Text)
	app.redraw = true
}

atlas_memory_add_close :: proc(clear_fields := false) {
	atlas_page.mem_add_open = false
	atlas_load_str_set(&atlas_page.mem_add_err, "")
	if clear_fields {
		tf_set(&atlas_page.mem_add_text, "")
		tf_set(&atlas_page.mem_add_why, "")
		atlas_load_str_set(&atlas_page.mem_add_project, "")
	}
	if atlas_input_is(.Mem_Add_Text) || atlas_input_is(.Mem_Add_Why) {
		atlas_focus_clear()
	}
	app.redraw = true
}

atlas_memory_add_submit :: proc() {
	if atlas_op_in_flight(.Memory_Write_Add) do return
	text := strings.trim_space(tf_text(&atlas_page.mem_add_text))
	if text == "" {
		atlas_load_str_set(&atlas_page.mem_add_err, "Enter a note to remember")
		app.redraw = true
		return
	}
	why := strings.trim_space(tf_text(&atlas_page.mem_add_why))
	target := atlas_page.mem_add_target != "" ? atlas_page.mem_add_target : "memory"
	kind := atlas_page.mem_add_kind != "" ? atlas_page.mem_add_kind : "fact"
	proj := strings.trim_space(atlas_page.mem_add_project)
	atlas_load_str_set(&atlas_page.mem_add_err, "")
	_ = atlas_op_start(.Memory_Write_Add, core.Memory_Write{
		op      = "add",
		text    = text,
		target  = target,
		kind    = kind,
		project = proj,
		why     = why,
	})
}

atlas_memory_add_done :: proc(_: Atlas_Op_Kind, _: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	atlas_memory_add_close(clear_fields = true)
	toast_show("Memory entry saved")
	return true
}

atlas_memory_add_fail :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	msg := !r.ok ? (r.error != "" ? r.error : "Could not save memory entry") : "Memory save did not finish"
	atlas_load_str_set(&atlas_page.mem_add_err, msg)
	app.redraw = true
	return true // inline error shown in + Remember drawer; preserve typed text
}

atlas_memory_edit_start :: proc() {
	it, ok := atlas_memory_selected_item()
	if !ok || it.locked || atlas_row_mutating(.Memory_Curate, it.id) || atlas_row_mutating(.Memory_Write_Update, it.id) do return
	atlas_page.mem_edit_open = true
	atlas_load_str_set(&atlas_page.mem_edit_id, it.id)
	atlas_page.mem_edit_version = it.version
	tf_set(&atlas_page.mem_edit_text, it.text)
	tf_set(&atlas_page.mem_edit_why, "")
	atlas_load_str_set(&atlas_page.mem_edit_err, "")
	atlas_mem_set_forget_confirm("")
	atlas_focus_set(.Mem_Edit_Text)
	app.redraw = true
}

atlas_memory_edit_close :: proc() {
	atlas_page.mem_edit_open = false
	atlas_load_str_set(&atlas_page.mem_edit_id, "")
	atlas_page.mem_edit_version = 0
	tf_set(&atlas_page.mem_edit_text, "")
	tf_set(&atlas_page.mem_edit_why, "")
	atlas_load_str_set(&atlas_page.mem_edit_err, "")
	if atlas_input_is(.Mem_Edit_Text) || atlas_input_is(.Mem_Edit_Why) {
		atlas_focus_clear()
	}
	app.redraw = true
}

atlas_memory_edit_submit :: proc() {
	if !atlas_page.mem_edit_open || atlas_page.mem_edit_id == "" do return
	id_t := strings.clone(atlas_page.mem_edit_id, context.temp_allocator)
	if atlas_row_mutating(.Memory_Write_Update, id_t) do return
	text := strings.trim_space(tf_text(&atlas_page.mem_edit_text))
	if text == "" {
		atlas_load_str_set(&atlas_page.mem_edit_err, "Memory text cannot be empty")
		app.redraw = true
		return
	}
	why := strings.trim_space(tf_text(&atlas_page.mem_edit_why))
	atlas_load_str_set(&atlas_page.mem_edit_err, "")
	_ = atlas_op_start(.Memory_Write_Update, core.Memory_Write{
		op      = "update",
		id      = id_t,
		version = atlas_page.mem_edit_version,
		text    = text,
		why     = why,
	}, key = id_t)
}

atlas_memory_edit_done :: proc(_: Atlas_Op_Kind, _: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	atlas_memory_edit_close()
	toast_show("Memory entry updated")
	return true
}

atlas_memory_edit_fail :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	msg := !r.ok ? (r.error != "" ? r.error : "Could not update memory entry") : "Memory update did not finish"
	atlas_load_str_set(&atlas_page.mem_edit_err, msg)
	app.redraw = true
	return true // inline error shown in Edit dock; preserve typed edits
}

@(private = "file")
atlas_mem_open_add_project_picker :: proc(anchor: [4]f32) {
	opts := make([dynamic]Picker_Option, 0, len(state.projects) + 1, context.temp_allocator)
	append(&opts, Picker_Option{
		id      = "",
		label   = "Global (no project)",
		checked = atlas_page.mem_add_project == "",
	})
	for p in state.projects {
		if p.machine != 0 || p.group != .Projects || p.temp || p.cwd == "" do continue
		lbl := core.project_display(p)
		val := filepath.base(p.cwd)
		append(&opts, Picker_Option{
			id           = val,
			label        = lbl,
			detail       = core.fs_display(p.cwd),
			search_extra = p.cwd,
			checked      = atlas_page.mem_add_project == val || atlas_page.mem_add_project == p.cwd,
		})
	}
	on_pick :: proc(val: string, _: bool, _: [2]f32, _: rawptr) {
		atlas_load_str_set(&atlas_page.mem_add_project, val)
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

// ---- Memory browser ("What Atlas knows") ----

@(private = "file")
atlas_mem_browse_reset_arena :: proc() -> runtime.Allocator {
	a := atlas_res_reset_arena(.Mem_Browse)
	atlas_page.mem_items = make([dynamic]core.Atlas_Wire_Memory_Item, 0, 64, a)
	atlas_page.mem_rows = make([dynamic]Atlas_Mem_Display_Row, 0, 70, a)
	atlas_page.mem_next_cursor = ""
	return a
}

@(private = "file")
atlas_mem_set_forget_confirm :: proc(id: string) {
	delete(atlas_page.mem_forget_confirm_id)
	atlas_page.mem_forget_confirm_id = id != "" ? strings.clone(id) : ""
}

@(private = "file")
atlas_mem_set_selected_id :: proc(id: string) {
	if id != atlas_page.mem_selected_id {
		atlas_mem_set_forget_confirm("")
		if atlas_page.mem_edit_open do atlas_memory_edit_close()
	}
	delete(atlas_page.mem_selected_id)
	atlas_page.mem_selected_id = id != "" ? strings.clone(id) : ""
}

atlas_mem_set_curate_err :: proc(msg: string) {
	delete(atlas_page.mem_curate_err)
	atlas_page.mem_curate_err = msg != "" ? strings.clone(msg) : ""
}

@(private = "file")
atlas_mem_rebuild_rows :: proc() {
	slot := &atlas_page.res[.Mem_Browse]
	if !slot.arena_init do return
	a := virtual.arena_allocator(&slot.arena)
	atlas_page.mem_rows = make([dynamic]Atlas_Mem_Display_Row, 0, len(atlas_page.mem_items) + 4, a)

	loaded_count := 0
	recall_count := 0
	for it in atlas_page.mem_items {
		if it.tier == "loaded" do loaded_count += 1
		else do recall_count += 1
	}

	if loaded_count > 0 {
		append(&atlas_page.mem_rows, Atlas_Mem_Display_Row{
			kind     = .Header,
			label    = fmt.aprintf("Every session (%d)", loaded_count, allocator = a),
			item_idx = -1,
		})
		for it, i in atlas_page.mem_items {
			if it.tier == "loaded" {
				append(&atlas_page.mem_rows, Atlas_Mem_Display_Row{kind = .Entry, item_idx = i})
			}
		}
	}
	if recall_count > 0 {
		append(&atlas_page.mem_rows, Atlas_Mem_Display_Row{
			kind     = .Header,
			label    = fmt.aprintf("Only when relevant (%d)", recall_count, allocator = a),
			item_idx = -1,
		})
		for it, i in atlas_page.mem_items {
			if it.tier != "loaded" {
				append(&atlas_page.mem_rows, Atlas_Mem_Display_Row{kind = .Entry, item_idx = i})
			}
		}
	}
	if atlas_page.mem_has_more {
		rem := max(0, atlas_page.mem_total - len(atlas_page.mem_items))
		append(&atlas_page.mem_rows, Atlas_Mem_Display_Row{
			kind     = .Load_More,
			label    = rem > 0 ? fmt.aprintf("Load more… (%d remaining)", rem, allocator = a) : "Load more…",
			item_idx = -1,
		})
	}
}

@(private = "file")
atlas_mem_filter_tier :: proc(f: Atlas_Mem_Filter) -> string {
	switch f {
	case .All:    return ""
	case .Loaded: return "loaded"
	case .Recall: return "recall"
	}
	return ""
}

@(private = "file")
atlas_memory_browse_reconcile_selection :: proc() {
	if atlas_page.mem_selected_id == "" do return
	for it in atlas_page.mem_items {
		if it.id == atlas_page.mem_selected_id do return
	}
	atlas_mem_set_selected_id("")
}

atlas_mem_browse_stage_discard :: proc() {
	if atlas_page.mem_browse_stage.arena_init {
		virtual.arena_destroy(&atlas_page.mem_browse_stage.arena)
	}
	atlas_page.mem_browse_stage = {}
}

@(private = "file")
atlas_mem_browse_stage_reset :: proc() -> runtime.Allocator {
	atlas_mem_browse_stage_discard()
	_ = virtual.arena_init_growing(&atlas_page.mem_browse_stage.arena)
	atlas_page.mem_browse_stage.arena_init = true
	a := virtual.arena_allocator(&atlas_page.mem_browse_stage.arena)
	atlas_page.mem_browse_stage.items = make([dynamic]core.Atlas_Wire_Memory_Item, 0, 64, a)
	return a
}

@(private = "file")
atlas_mem_browse_stage_commit :: proc(reset_scroll: bool) {
	st := &atlas_page.mem_browse_stage
	if !st.arena_init do return
	slot := &atlas_page.res[.Mem_Browse]
	atlas_mem_set_forget_confirm("")
	if slot.arena_init do virtual.arena_destroy(&slot.arena)
	slot.arena = st.arena
	slot.arena_init = true
	atlas_page.mem_items = st.items
	atlas_page.mem_items.allocator = virtual.arena_allocator(&slot.arena)
	atlas_page.mem_total = st.total
	atlas_page.mem_has_more = st.has_more
	atlas_page.mem_next_cursor = st.next_cursor
	if st.has_caps {
		atlas_page.mem_user_used = st.user_used
		atlas_page.mem_user_cap = st.user_cap
		atlas_page.mem_memory_used = st.memory_used
		atlas_page.mem_memory_cap = st.memory_cap
	}
	st^ = {}
	slot.loaded = true
	atlas_load_set_err(&slot.load, "")
	if reset_scroll do atlas_page.mem_scroll = 0
	atlas_mem_rebuild_rows()
	atlas_memory_browse_reconcile_selection()
	app.redraw = true
}

@(private = "file")
atlas_memory_browse_send_page :: proc(req: Atlas_Mem_Browse_Req, after_cursor: string) {
	tier_arg := atlas_mem_filter_tier(req.filter)
	atlas_page.mem_browse_req = req
	_, _ = atlas_load_start(&atlas_page.res[.Mem_Browse].load, core.Memory_List{tier = tier_arg, after = after_cursor, limit = 100}, force = true)
}

@(private = "file")
atlas_memory_browse_apply_page :: proc(r: core.Result, req: Atlas_Mem_Browse_Req) -> (applied: bool, added: int) {
	if req.seq != atlas_page.mem_browse_seq || req.filter != atlas_page.mem_filter {
		return false, 0
	}
	slot := &atlas_page.res[.Mem_Browse]
	if !r.ok {
		atlas_load_set_err(&slot.load, r.error != "" ? r.error : "could not load memory entries")
		app.redraw = true
		return false, 0
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(&slot.load, "background core reply did not finish")
		app.redraw = true
		return false, 0
	}

	// Validate & decode into temp first so bad JSON never resets existing browse arena.
	wire_check: core.Atlas_Wire_Memory_List
	if ok, _ := core.atlas_wire_decode(r.data, &wire_check, context.temp_allocator); !ok {
		atlas_load_set_err(&slot.load, "could not parse memory list")
		app.redraw = true
		return false, 0
	}

	a: runtime.Allocator
	dst_items: ^[dynamic]core.Atlas_Wire_Memory_Item
	if req.staged {
		st := &atlas_page.mem_browse_stage
		a = (req.reset || !st.arena_init) ? atlas_mem_browse_stage_reset() : virtual.arena_allocator(&st.arena)
		dst_items = &st.items
	} else {
		atlas_mem_set_forget_confirm("")
		if req.reset || !slot.arena_init {
			a = atlas_mem_browse_reset_arena()
			if req.reset_scroll do atlas_page.mem_scroll = 0
		} else {
			a = virtual.arena_allocator(&slot.arena)
		}
		slot.loaded = true
		atlas_load_set_err(&slot.load, "")
		dst_items = &atlas_page.mem_items
	}

	wire: core.Atlas_Wire_Memory_List
	_, _ = core.atlas_wire_decode(r.data, &wire, a)

	has_caps := wire.capacities != {}
	if req.staged {
		st := &atlas_page.mem_browse_stage
		st.total = wire.total
		st.has_more = wire.has_more
		st.next_cursor = wire.next_cursor
		if has_caps {
			st.has_caps = true
			st.user_used = wire.capacities.user_used
			st.user_cap = wire.capacities.user_cap
			st.memory_used = wire.capacities.memory_used
			st.memory_cap = wire.capacities.memory_cap
		}
	} else {
		atlas_page.mem_total = wire.total
		atlas_page.mem_has_more = wire.has_more
		atlas_page.mem_next_cursor = wire.next_cursor
		if has_caps {
			atlas_page.mem_user_used = wire.capacities.user_used
			atlas_page.mem_user_cap = wire.capacities.user_cap
			atlas_page.mem_memory_used = wire.capacities.memory_used
			atlas_page.mem_memory_cap = wire.capacities.memory_cap
		}
	}

	seen := make(map[string]bool, max(16, len(dst_items^) + len(wire.items)), context.temp_allocator)
	for it in dst_items^ do seen[it.id] = true

	for it in wire.items {
		if it.id == "" || seen[it.id] do continue
		seen[it.id] = true
		append(dst_items, it)
		added += 1
	}

	if !req.staged {
		atlas_mem_rebuild_rows()
		app.redraw = true
	}
	return true, added
}

@(private = "file")
atlas_memory_browse_run_followup :: proc(req: Atlas_Mem_Browse_Req, pending: Atlas_Mem_Browse_Pending) {
	if pending.active {
		min_target := pending.preserve_pages ? max(pending.target_count, req.target_count) : 0
		atlas_memory_browse_refresh_with_target(
			reset = pending.reset,
			reset_scroll = pending.reset_scroll,
			preserve_pages = pending.preserve_pages,
			force = true,
			min_target = min_target,
		)
	} else {
		atlas_memory_browse_refresh_with_target(
			reset = true,
			reset_scroll = false,
			preserve_pages = true,
			force = true,
			min_target = req.target_count,
		)
	}
}

atlas_memory_browse_poll :: proc() -> bool {
	l := &atlas_page.res[.Mem_Browse].load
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
		was_mutated := l.mutated
		req := atlas_page.mem_browse_req
		pending := atlas_page.mem_browse_pending
		l.dirty = false
		l.mutated = false
		l.header_shown = false
		atlas_page.mem_browse_pending = {}

		if req.seq != atlas_page.mem_browse_seq || req.filter != atlas_page.mem_filter {
			atlas_mem_browse_stage_discard()
			return true
		}
		if was_dirty && (req.staged || was_mutated) && client.sock != nil && !client.lost {
			atlas_mem_browse_stage_discard()
			atlas_memory_browse_run_followup(req, pending)
			return true
		}

		applied, added := atlas_memory_browse_apply_page(r, req)
		if was_dirty && client.sock != nil && !client.lost {
			atlas_mem_browse_stage_discard()
			atlas_memory_browse_run_followup(req, pending)
			return true
		}
		if req.staged {
			if !applied {
				atlas_mem_browse_stage_discard()
				return true
			}
			st := &atlas_page.mem_browse_stage
			if req.pages_fetched < req.max_pages && st.has_more && st.next_cursor != "" && added > 0 && len(st.items) < req.target_count && client.sock != nil && !client.lost {
				next_req := req
				next_req.reset = false
				next_req.pages_fetched += 1
				atlas_memory_browse_send_page(next_req, strings.clone(st.next_cursor, context.temp_allocator))
				return true
			}
			atlas_mem_browse_stage_commit(req.reset_scroll)
			return true
		}
		if applied {
			atlas_memory_browse_reconcile_selection()
		}
		return true
	case .Lost:
		l.dirty = false
		l.mutated = false
		l.header_shown = false
		atlas_page.mem_browse_pending = {}
		atlas_mem_browse_stage_discard()
		atlas_load_set_err(l, LOST_NOTE)
		return true
	case .Timed_Out:
		was_dirty := l.dirty
		req := atlas_page.mem_browse_req
		pending := atlas_page.mem_browse_pending
		l.dirty = false
		l.mutated = false
		l.header_shown = false
		atlas_page.mem_browse_pending = {}
		atlas_mem_browse_stage_discard()
		atlas_load_set_err(l, "Timed out waiting for Deckhand's background core")
		if was_dirty && client.sock != nil && !client.lost {
			atlas_memory_browse_run_followup(req, pending)
		}
		return true
	}
	return false
}

atlas_memory_browse_refresh :: proc(reset := true, reset_scroll := false, preserve_pages := false, force := false) {
	atlas_memory_browse_refresh_with_target(reset, reset_scroll, preserve_pages, force, 0)
}

@(private = "file")
atlas_memory_browse_refresh_with_target :: proc(reset := true, reset_scroll := false, preserve_pages := false, force := false, min_target := 0) {
	if (!atlas_view_visible(.Memory) && atlas_page.tab != .Memory) || atlas_page.mem_mode != .Browse do return
	atlas_mem_set_forget_confirm("")

	slot := &atlas_page.res[.Mem_Browse]
	l := &slot.load
	prev_count := len(atlas_page.mem_items)
	target_count := preserve_pages && prev_count > 0 ? prev_count : 100
	if preserve_pages && min_target > target_count {
		target_count = min_target
	}
	if preserve_pages && l.async.active && atlas_page.mem_browse_req.preserve_pages && atlas_page.mem_browse_req.filter == atlas_page.mem_filter {
		target_count = max(target_count, atlas_page.mem_browse_req.target_count)
	}
	eff_reset := reset || !slot.arena_init
	staged := eff_reset && preserve_pages
	max_pages := staged ? 20 : 1
	tier_arg := atlas_mem_filter_tier(atlas_page.mem_filter)

	if !client.attached || client.sock == nil {
		atlas_page.mem_browse_pending = {}
		atlas_mem_browse_stage_discard()
		atlas_load_clear(l, abandon = true)
		atlas_page.mem_browse_seq += 1
		seq := atlas_page.mem_browse_seq
		after_cursor := eff_reset ? "" : strings.clone(atlas_page.mem_next_cursor, context.temp_allocator)
		applied_any := false
		chain_ok := true
		for page in 1 ..= max_pages {
			req := Atlas_Mem_Browse_Req{
				seq            = seq,
				filter         = atlas_page.mem_filter,
				reset          = (page == 1) && eff_reset,
				reset_scroll   = reset_scroll,
				preserve_pages = preserve_pages,
				staged         = staged,
				target_count   = target_count,
				pages_fetched  = page,
				max_pages      = max_pages,
			}
			r := client_run(core.Memory_List{tier = tier_arg, after = after_cursor, limit = 100})
			applied, added := atlas_memory_browse_apply_page(r, req)
			if !applied {
				chain_ok = false
				break
			}
			applied_any = true
			has_more := staged ? atlas_page.mem_browse_stage.has_more : atlas_page.mem_has_more
			next_cur := staged ? atlas_page.mem_browse_stage.next_cursor : atlas_page.mem_next_cursor
			cur_count := staged ? len(atlas_page.mem_browse_stage.items) : len(atlas_page.mem_items)
			if !has_more || next_cur == "" || added == 0 || cur_count >= target_count {
				break
			}
			after_cursor = strings.clone(next_cur, context.temp_allocator)
		}
		if staged {
			if chain_ok && applied_any {
				atlas_mem_browse_stage_commit(reset_scroll)
			} else {
				atlas_mem_browse_stage_discard()
			}
		} else if applied_any {
			atlas_memory_browse_reconcile_selection()
		}
		return
	}

	if client_lost_refuse(note = false) {
		atlas_page.mem_browse_pending = {}
		atlas_mem_browse_stage_discard()
		atlas_load_clear(l, abandon = false)
		atlas_load_set_err(l, LOST_NOTE)
		app.redraw = true
		return
	}

	if l.async.active && l.async.req_id != "" && rawptr(client.sock) == l.async.sock {
		if !reset && !force do return
		in_flight_is_reset := atlas_page.mem_browse_req.reset || atlas_page.mem_browse_req.preserve_pages
		if !force && reset && in_flight_is_reset && atlas_page.mem_browse_req.filter == atlas_page.mem_filter {
			l.dirty = true
			cand_target := preserve_pages ? max(target_count, atlas_page.mem_browse_req.target_count) : 100
			if !atlas_page.mem_browse_pending.active {
				atlas_page.mem_browse_pending = {
					active         = true,
					reset          = true,
					reset_scroll   = reset_scroll,
					preserve_pages = preserve_pages,
					target_count   = cand_target,
				}
			} else {
				atlas_page.mem_browse_pending.reset = true
				atlas_page.mem_browse_pending.reset_scroll = atlas_page.mem_browse_pending.reset_scroll || reset_scroll
				atlas_page.mem_browse_pending.preserve_pages = preserve_pages
				atlas_page.mem_browse_pending.target_count = preserve_pages ? max(atlas_page.mem_browse_pending.target_count, cand_target) : 100
			}
			return
		}
	}

	atlas_mem_browse_stage_discard()
	atlas_page.mem_browse_seq += 1
	atlas_page.mem_browse_pending = {}
	after_cursor := eff_reset ? "" : strings.clone(atlas_page.mem_next_cursor, context.temp_allocator)
	req := Atlas_Mem_Browse_Req{
		seq            = atlas_page.mem_browse_seq,
		filter         = atlas_page.mem_filter,
		reset          = eff_reset,
		reset_scroll   = reset_scroll,
		preserve_pages = preserve_pages,
		staged         = staged,
		target_count   = target_count,
		pages_fetched  = 1,
		max_pages      = max_pages,
	}
	atlas_memory_browse_send_page(req, after_cursor)
}

@(private = "file")
atlas_memory_selected_item :: proc() -> (item: core.Atlas_Wire_Memory_Item, ok: bool) {
	if atlas_page.mem_selected_id == "" do return {}, false
	for it in atlas_page.mem_items {
		if it.id == atlas_page.mem_selected_id do return it, true
	}
	return {}, false
}

@(private = "file")
atlas_memory_curate :: proc(op: string, to := "") {
	it, ok := atlas_memory_selected_item()
	if !ok || atlas_row_mutating(.Memory_Curate, it.id) do return
	atlas_mem_set_curate_err("")
	id_t := strings.clone(it.id, context.temp_allocator)
	_ = atlas_op_start(.Memory_Curate, core.Memory_Curate{op = op, id = id_t, version = it.version, to = to}, key = id_t, arg1 = op, arg2 = to)
}

atlas_memory_curate_fail :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	msg: string
	if !r.ok {
		msg = r.error != "" ? r.error : "Memory update failed"
		cap_err: core.Atlas_Wire_Memory_Capacity_Error
		if atlas_decode_temp(r.data, &cap_err) && cap_err.code == "capacity" {
			msg = fmt.tprintf("Not enough room (%s → %s / %s, over by %s chars) — move or forget an entry first",
				atlas_fmt_commas(cap_err.cur), atlas_fmt_commas(cap_err.next), atlas_fmt_commas(cap_err.cap), atlas_fmt_commas(cap_err.over_by))
		}
	} else {
		msg = "Memory update did not finish"
	}
	atlas_mem_set_curate_err(msg)
	toast_show(msg, err = true)
	return true
}

atlas_memory_curate_done :: proc(_: Atlas_Op_Kind, _: core.Result, _, op, to: string, _: u64, _: bool) -> bool {
	switch op {
	case "lock":    toast_show("Memory entry locked")
	case "unlock":  toast_show("Memory entry unlocked")
	case "forget":  toast_show("Memory entry forgotten")
	case "archive": toast_show("Memory entry archived")
	case "move":
		dest_lbl := to == "user" ? "User profile" : (to == "memory" ? "Long-term memory" : "Recall")
		toast_show(fmt.tprintf("Moved entry to %s", dest_lbl))
	}
	return true
}

@(private = "file")
atlas_memory_open_selected_file :: proc() {
	it, ok := atlas_memory_selected_item()
	if !ok || it.file == "" do return
	root := core.memory_notes_root_dir(context.temp_allocator)
	if root == "" do return
	atlas_open_file_path(fmt.tprintf("%s/%s", root, it.file), filepath.base(it.file), it.line)
}

// ---- Memory UI layout ----

@(private = "file")
atlas_mem_cap_meter :: proc(label: string, used, cap: int, meter_w: f32) {
	th := theme()
	c := cap > 0 ? cap : 1
	pct := clamp(f32(used) / f32(c), 0, 1)
	bar_col := pct >= 0.9 ? th.error : (pct >= 0.75 ? th.waiting : th.accent)
	inner_w := max(px(40), meter_w - px(2 * SP_2))
	cnt_s := fmt.tprintf("%s / %s", atlas_fmt_commas(used), atlas_fmt_commas(cap))
	cnt_w := min(text_w(cnt_s, FONT_UI_SMALL), inner_w * 0.45)
	lbl_w := max(px(24), inner_w - cnt_w - px(SP_2))
	if clay.UI()({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}, childGap = pu(SP_1), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			clay.TextDynamic(clip(label, lbl_w, FONT_UI_SMALL), txt_single(th.text, FONT_UI_SMALL))
			spacer()
			clay.TextDynamic(clip(cnt_s, cnt_w, FONT_UI_SMALL), txt_single(pct >= 0.9 ? th.error : th.text_muted, FONT_UI_SMALL))
		}
		atlas_meter_bar(pct, bar_col)
	}
}

@(private = "file")
atlas_mem_remember_drawer :: proc(w: f32) {
	if !atlas_page.mem_add_open do return
	th := theme()
	inner_w := max(px(120), w - px(2 * SP_3))
	saving := atlas_op_in_flight(.Memory_Write_Add)
	if clay.UI(clay.ID("atlas_mem_add_card"))(atlas_card_cfg(SP_3, SP_2, bg = with_alpha(th.accent, 0.06), border_col = with_alpha(th.accent, 0.55))) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			clay.Text("Remember a New Note", txt_single(th.text, WEIGHT_BOLD))
			spacer()
			atlas_pill_btn(clay.ID("atlas_mem_add_cancel"), "Cancel", {what = .Mem_Remember_Cancel}, disabled = saving)
			atlas_pill_btn(clay.ID("atlas_mem_add_save"), saving ? "Saving…" : "Save", {what = .Mem_Remember_Save}, active = !saving, disabled = saving)
		}
		// Note text input
		tbox := clay.ID("atlas_mem_add_text_b")
		ui_hit_reg(tbox, Hit_Atlas{what = .Mem_Remember_Text})
		ui_text_input({
			box_id      = tbox,
			text_id     = clay.ID("atlas_mem_add_text_t"),
			field       = &atlas_page.mem_add_text,
			placeholder = "What should Atlas remember? (fact, preference, lesson…)",
			focused     = atlas_input_is(.Mem_Add_Text),
			width       = inner_w,
			height      = ROW_H,
			radius      = RADIUS_MD,
			weight      = FONT_UI_SMALL,
		})
		// Target chips
		{
			tws := [4]f32{text_w("Target:", FONT_UI_SMALL), atlas_pill_w(ATLAS_MEM_TARGETS[0].label), atlas_pill_w(ATLAS_MEM_TARGETS[1].label), atlas_pill_w(ATLAS_MEM_TARGETS[2].label)}
			for r in ui_flow_rows(tws[:], inner_w, px(SP_1)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == 0 {
							clay.Text("Target:", txt_single(th.text_muted, FONT_UI_SMALL))
						} else {
							t := ATLAS_MEM_TARGETS[idx - 1]
							atlas_pill_btn(clay.ID("atlas_mem_add_tgt", u32(idx - 1)), t.label, {what = .Mem_Remember_Target, idx = idx - 1}, active = atlas_page.mem_add_target == t.val, disabled = saving)
						}
					}
				}
			}
		}
		// Kind chips + Project picker
		{
			proj_lbl := atlas_page.mem_add_project != "" ? fmt.tprintf("Project: %s ▾", clip(atlas_page.mem_add_project, px(120), FONT_UI_SMALL)) : "Project: Global ▾"
			kws := [6]f32{
				text_w("Kind:", FONT_UI_SMALL),
				atlas_pill_w(ATLAS_MEM_KINDS[0].label),
				atlas_pill_w(ATLAS_MEM_KINDS[1].label),
				atlas_pill_w(ATLAS_MEM_KINDS[2].label),
				atlas_pill_w(ATLAS_MEM_KINDS[3].label),
				atlas_pill_w(proj_lbl),
			}
			for r in ui_flow_rows(kws[:], inner_w, px(SP_1)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == 0 {
							clay.Text("Kind:", txt_single(th.text_muted, FONT_UI_SMALL))
						} else if idx <= 4 {
							k := ATLAS_MEM_KINDS[idx - 1]
							atlas_pill_btn(clay.ID("atlas_mem_add_kind", u32(idx - 1)), k.label, {what = .Mem_Remember_Kind, idx = idx - 1}, active = atlas_page.mem_add_kind == k.val, disabled = saving)
						} else {
							atlas_pill_btn(clay.ID("atlas_mem_add_proj"), proj_lbl, {what = .Mem_Remember_Project}, active = atlas_page.mem_add_project != "", disabled = saving)
						}
					}
				}
			}
		}
		// Optional Why input
		wbox := clay.ID("atlas_mem_add_why_b")
		ui_hit_reg(wbox, Hit_Atlas{what = .Mem_Remember_Why})
		ui_text_input({
			box_id      = wbox,
			text_id     = clay.ID("atlas_mem_add_why_t"),
			field       = &atlas_page.mem_add_why,
			placeholder = "Why (optional context or audit note)…",
			focused     = atlas_input_is(.Mem_Add_Why),
			width       = inner_w,
			height      = ROW_H,
			radius      = RADIUS_MD,
			weight      = FONT_UI_SMALL,
		})
		if atlas_page.mem_add_err != "" {
			ui_err_line(atlas_page.mem_add_err, inner_w, max_lines = 2)
		}
	}
}

@(private = "file")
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

atlas_tab_memory_browse :: proc(w: f32) {
	th := theme()
	mb_slot := &atlas_page.res[.Mem_Browse]
	atlas_mem_mode_bar(w)
	atlas_mem_remember_drawer(w)

	user_cap := atlas_page.mem_user_cap > 0 ? atlas_page.mem_user_cap : core.MEMORY_USER_CAP
	mem_cap := atlas_page.mem_memory_cap > 0 ? atlas_page.mem_memory_cap : core.MEMORY_MEMORY_CAP
	stack_meters := w < px(540)
	meter_w := stack_meters ? max(px(120), w) : max(px(120), (w - px(SP_2)) * 0.5)
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), layoutDirection = stack_meters ? .TopToBottom : .LeftToRight}}) {
		atlas_mem_cap_meter("User profile (USER.md)", atlas_page.mem_user_used, user_cap, meter_w)
		atlas_mem_cap_meter("Long-term memory (MEMORY.md)", atlas_page.mem_memory_used, mem_cap, meter_w)
	}

	atlas_res_err(.Overview, "Atlas overview", w)
	atlas_res_err(.Mem_Browse, "memory entries", w)

	rows := atlas_page.mem_rows[:]
	n := len(rows)
	if d := clay.GetElementData(clay.ID("atlas_mem_list")); d.found && d.boundingBox.height > 1 {
		atlas_page.mem_view_h = d.boundingBox.height / app.dpi
	}
	if atlas_page.mem_view_h <= 0 do atlas_page.mem_view_h = 360

	first, last, sc := core.files_visible(n, atlas_page.mem_scroll, atlas_page.mem_view_h, ATLAS_MEM_ROW_H)
	atlas_page.mem_scroll = sc
	atlas_page.mem_first = first
	atlas_page.mem_last = last
	offset := sc - f32(first) * ATLAS_MEM_ROW_H
	total_h := f32(n) * ATLAS_MEM_ROW_H
	overflow := total_h > atlas_page.mem_view_h
	row_w := overflow ? max(px(80), w - px(FILES_SCROLL_THUMB + 6)) : w

	if clay.UI(clay.ID("atlas_mem_list"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, childGap = pu(2)},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		rows_clip := clay.ID("atlas_mem_rows")
		if clay.UI(rows_clip)({
			layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom},
			clip = {vertical = true, childOffset = {0, -px(offset)}},
		}) {
			ui_hit_clip_begin(rows_clip)
			defer ui_hit_clip_end()
			if n == 0 {
				if !mb_slot.loaded && mb_slot.load.async.active {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, padding = clay.PaddingAll(pu(SP_4)), childAlignment = {x = .Center, y = .Center}}}) {
						clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
					}
				} else if !mb_slot.loaded && mb_slot.load.err != "" {
					// Error already shown above.
				} else {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, padding = clay.PaddingAll(pu(SP_4)), childAlignment = {x = .Center, y = .Center}}}) {
						atlas_wrap_text("No memory entries yet. Atlas will show what it remembers here.", row_w - px(2 * SP_4), th.text_muted, 3)
					}
				}
			}
			for k in first ..< last {
				slot := k - first
				row := rows[k]
				rid := clay.ID("atlas_mem_row", u32(slot))
				switch row.kind {
				case .Header:
					if clay.UI(rid)({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(ATLAS_MEM_ROW_H))}, padding = {pu(SP_3), pu(SP_3), 0, 0}, childAlignment = {y = .Center}},
						backgroundColor = cc(th.bg_panel),
					}) {
						clay.TextDynamic(row.label, txt_single(th.text_secondary, WEIGHT_BOLD))
					}
				case .Load_More:
					hit := Hit_Atlas{what = .Mem_Load_More}
					ui_hit_reg(rid, hit)
					hov := atlas_hovered(hit)
					lm_lbl := (mb_slot.load.async.active && !atlas_page.mem_browse_req.reset && !atlas_page.mem_browse_req.staged) ? "Loading more…" : row.label
					if clay.UI(rid)({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(ATLAS_MEM_ROW_H))}, padding = {pu(SP_3), pu(SP_3), 0, 0}, childAlignment = {x = .Center, y = .Center}},
						backgroundColor = cc(hov ? mix(th.bg_elevated, th.text, TINT_BUTTON_HOVER) : th.bg_elevated),
					}) {
						clay.TextDynamic(lm_lbl, txt_single(th.accent, FONT_UI_SMALL))
					}
				case .Entry:
					it := atlas_page.mem_items[row.item_idx]
					hit := Hit_Atlas{what = .Mem_Row_Select, idx = row.item_idx}
					ui_hit_reg(rid, hit)
					selected := it.id == atlas_page.mem_selected_id
					hov := atlas_hovered(hit)
					bg := selected ? mix(th.bg_elevated, th.accent, 0.16) : (hov ? mix(th.bg_elevated, th.text, TINT_BUTTON_HOVER) : th.bg_elevated)
					if clay.UI(rid)({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(ATLAS_MEM_ROW_H))}, padding = {pu(SP_3), pu(SP_3), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
						backgroundColor = cc(bg),
					}) {
						ui_badge(it.kind != "" ? it.kind : "fact", it.tier == "loaded" ? th.accent : th.text_muted)
						if it.locked do ui_badge("locked", th.waiting)
						txt_w := max(px(60), row_w - px(250))
						clay.TextDynamic(clip(it.preview, txt_w, FONT_UI_SMALL), txt(selected ? th.text : th.text_secondary, FONT_UI_SMALL))
						spacer()
						if it.project != "" {
							clay.TextDynamic(clip(it.project, px(90), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
						}
						clay.TextDynamic(it.source, txt_single(th.text_muted, FONT_UI_SMALL))
					}
				}
			}
		}
		if overflow {
			h := max(atlas_page.mem_view_h * atlas_page.mem_view_h / total_h, 24)
			y := (atlas_page.mem_view_h - h) * sc / max(total_h - atlas_page.mem_view_h, 1)
			if clay.UI()({layout = {sizing = {clay.SizingFixed(px(FILES_SCROLL_THUMB)), clay.SizingGrow()}, layoutDirection = .TopToBottom}}) {
				gap(y)
				if clay.UI(clay.ID("atlas_mem_thumb"))({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(h))}},
					backgroundColor = cc(with_alpha(th.text_muted, 0.6)),
					cornerRadius = clay.CornerRadiusAll(px(FILES_SCROLL_THUMB / 2)),
				}) {}
			}
		}
	}

	// Bottom detail dock (auto-height, bounded & vertically scrollable — fixes cramped fixed 160px & horizontal gap bug)
	detail_max_h := px(ATLAS_MEM_DETAIL_MAX_H)
	if clay.UI(clay.ID("atlas_mem_detail"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit({min = px(ATLAS_MEM_DETAIL_MIN_H), max = detail_max_h})}, padding = clay.PaddingAll(pu(SP_3)), childGap = pu(2)},
		backgroundColor = cc(th.bg_panel),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		it, has_sel := atlas_memory_selected_item()
		detail_scroll_id := clay.ID("atlas_mem_detail_scroll")
		inner_w := max(px(80), w - px(2 * SP_3 + FILES_SCROLL_THUMB + 4))
		if clay.UI(detail_scroll_id)({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit({max = max(px(64), detail_max_h - px(2 * SP_3))})}, childGap = pu(SP_2), layoutDirection = .TopToBottom},
			clip = {vertical = true, childOffset = clay.GetScrollOffset()},
		}) {
			ui_hit_clip_begin(detail_scroll_id)
			defer ui_hit_clip_end()
			if !has_sel {
				atlas_wrap_text("Select a memory entry above to inspect, edit, or manage it.", inner_w, th.text_muted, 2)
			} else {
				mutating := atlas_row_mutating(.Memory_Curate, it.id) || atlas_row_mutating(.Memory_Write_Update, it.id)
				editing := atlas_page.mem_edit_open && atlas_page.mem_edit_id == it.id
				kind_lbl := it.kind != "" ? it.kind : "fact"
				src_lbl := fmt.tprintf("src:%s", it.source != "" ? it.source : "agent")
				proj_lbl := it.project != "" ? clip(it.project, max(px(60), inner_w * 0.35), FONT_UI_SMALL) : ""
				loc_s := clip(fmt.tprintf("%s:%d · v%d · %d chars", it.file, it.line, it.version, it.line_chars), max(px(80), inner_w * 0.45), FONT_UI_SMALL)
				hdr_ws := make([dynamic]f32, 0, 5, context.temp_allocator)
				append(&hdr_ws, ui_badge_w(kind_lbl), ui_badge_w(src_lbl))
				if proj_lbl != "" do append(&hdr_ws, ui_badge_w(proj_lbl))
				if it.locked do append(&hdr_ws, ui_badge_w("locked"))
				loc_idx := len(hdr_ws)
				append(&hdr_ws, text_w(loc_s, FONT_UI_SMALL))
				hdr_rows := ui_flow_rows(hdr_ws[:], inner_w, px(SP_2))
				for r in hdr_rows {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
						for idx in r[0] ..< r[1] {
							if idx == 0 {
								ui_badge(kind_lbl, it.tier == "loaded" ? th.accent : th.text_muted)
							} else if idx == 1 {
								ui_badge(src_lbl, th.text_muted)
							} else if idx == loc_idx {
								if len(hdr_rows) == 1 do spacer()
								clay.TextDynamic(loc_s, txt_single(th.text_muted, FONT_UI_SMALL))
							} else {
								k := idx - 2
								if proj_lbl != "" {
									if k == 0 {
										ui_badge(proj_lbl, th.text_muted)
										continue
									}
									k -= 1
								}
								if it.locked do ui_badge("locked", th.waiting)
							}
						}
					}
				}

				if editing {
					saving := atlas_row_mutating(.Memory_Write_Update, it.id)
					ebox := clay.ID("atlas_mem_edit_text_b")
					ui_hit_reg(ebox, Hit_Atlas{what = .Mem_Edit_Text})
					ui_text_input({
						box_id      = ebox,
						text_id     = clay.ID("atlas_mem_edit_text_t"),
						field       = &atlas_page.mem_edit_text,
						placeholder = "Memory entry text…",
						focused     = atlas_input_is(.Mem_Edit_Text),
						width       = inner_w,
						height      = ROW_H,
						radius      = RADIUS_MD,
						weight      = FONT_UI_SMALL,
					})
					wbox := clay.ID("atlas_mem_edit_why_b")
					ui_hit_reg(wbox, Hit_Atlas{what = .Mem_Edit_Why})
					ui_text_input({
						box_id      = wbox,
						text_id     = clay.ID("atlas_mem_edit_why_t"),
						field       = &atlas_page.mem_edit_why,
						placeholder = "Why (optional reason for edit)…",
						focused     = atlas_input_is(.Mem_Edit_Why),
						width       = inner_w,
						height      = ROW_H,
						radius      = RADIUS_MD,
						weight      = FONT_UI_SMALL,
					})
					if atlas_page.mem_edit_err != "" {
						ui_err_line(atlas_page.mem_edit_err, inner_w, max_lines = 2)
					}
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
						spacer()
						atlas_pill_btn(clay.ID("atlas_mem_edit_cancel"), "Cancel", {what = .Mem_Edit_Cancel}, disabled = saving)
						atlas_pill_btn(clay.ID("atlas_mem_edit_save"), saving ? "Saving…" : "Save", {what = .Mem_Edit_Save}, active = !saving, disabled = saving)
					}
				} else {
					atlas_wrap_text(it.text, inner_w, th.text, 6)

					if atlas_page.mem_curate_err != "" {
						atlas_wrap_text(atlas_page.mem_curate_err, inner_w, th.error, 2)
					} else if it.tier == "recall" {
						next_mem := atlas_page.mem_memory_used + it.line_chars
						next_u := atlas_page.mem_user_used + it.line_chars
						cap_preview := fmt.tprintf("Move capacity: Long-term %s → %s / %s · User %s → %s / %s",
							atlas_fmt_commas(atlas_page.mem_memory_used), atlas_fmt_commas(next_mem), atlas_fmt_commas(mem_cap),
							atlas_fmt_commas(atlas_page.mem_user_used), atlas_fmt_commas(next_u), atlas_fmt_commas(user_cap))
						atlas_wrap_text(cap_preview, inner_w, th.text_muted, 2)
					}

					Mem_Act :: struct {
						id:     clay.ElementId,
						label:  string,
						hit:    Hit_Atlas,
						active: bool,
						warn:   bool,
						is_upd: bool,
					}
					acts := make([dynamic]Mem_Act, 0, 7, context.temp_allocator)
					if mutating {
						append(&acts, Mem_Act{label = "Updating…", is_upd = true})
					} else {
						if !it.locked {
							append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_edit"), label = "Edit", hit = {what = .Mem_Edit_Start}})
						}
						append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_lock"), label = it.locked ? "Unlock" : "Lock", hit = {what = .Mem_Curate_Lock}, active = it.locked})
						if it.tier == "recall" {
							next_mem := atlas_page.mem_memory_used + it.line_chars
							next_u := atlas_page.mem_user_used + it.line_chars
							append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_move_mem"), label = "Move to Long-term", hit = {what = .Mem_Curate_Move_Memory}, warn = next_mem > mem_cap})
							append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_move_user"), label = "Move to User", hit = {what = .Mem_Curate_Move_User}, warn = next_u > user_cap})
						} else {
							append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_move_recall"), label = "Move to Recall", hit = {what = .Mem_Curate_Move_Recall}})
						}
						if !it.locked {
							confirm_armed := atlas_page.mem_forget_confirm_id == it.id && it.id != ""
							if confirm_armed {
								append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_forget"), label = "Confirm forget?", hit = {what = .Mem_Curate_Forget}, active = true, warn = true})
								append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_forget_cancel"), label = "Cancel", hit = {what = .Mem_Curate_Forget_Cancel}})
							} else {
								append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_forget"), label = "Forget", hit = {what = .Mem_Curate_Forget}, warn = true})
							}
						}
					}
					open_idx := len(acts)
					append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_open"), label = "Open in file", hit = {what = .Mem_Open_File}})
					aws := make([]f32, len(acts), context.temp_allocator)
					for a, ai in acts do aws[ai] = atlas_pill_w(a.label)
					act_rows := ui_flow_rows(aws, inner_w, px(SP_2))
					for r in act_rows {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
							for idx in r[0] ..< r[1] {
								if idx == open_idx && len(act_rows) == 1 do spacer()
								a := acts[idx]
								if a.is_upd do atlas_updating_label()
								else do atlas_pill_btn(a.id, a.label, a.hit, active = a.active, warn = a.warn)
							}
						}
					}
				}
			}
		}
		scroll_thumb_clay(detail_scroll_id, max(px(64), detail_max_h - px(2 * SP_3)))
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
		qfiles := [4]struct{ label, path: string }{
			{"USER.md", ov.paths.user_md},
			{"MEMORY.md", ov.paths.memory_md},
			{"FORGOTTEN.md", ov.paths.forgotten_md},
			{"prompts/review.md", ov.paths.review_prompt_md},
		}
		stats_s := clip(indexing ? "Indexing…" : ((!ov_slot.loaded && ov_slot.load.async.active) ? "Loading…" : fmt.tprintf("%d docs · %d chunks · %s", ov.memory.docs, ov.memory.chunks, atlas_fmt_bytes(ov.memory.db_bytes))), max(px(80), w * 0.45), FONT_UI_SMALL)
		qidxs := make([dynamic]int, 0, 4, context.temp_allocator)
		qws := make([dynamic]f32, 0, 5, context.temp_allocator)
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
		paths := [4]string{pths.user_md, pths.memory_md, pths.forgotten_md, pths.review_prompt_md}
		labels := [4]string{"USER.md", "MEMORY.md", "FORGOTTEN.md", "review.md"}
		if h.idx >= 0 && h.idx < 4 do atlas_open_file_path(paths[h.idx], labels[h.idx])
	case:
		return false
	}
	return true
}
