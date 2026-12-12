package main

// Atlas Memory tab, Browse: the "What Atlas knows" virtualized list, its pages, curation, the
// capacity meters and the Browse layout (ui_atlas_memory.odin: the tab, search and open).

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:path/filepath"
import "core:strings"
import "core:time"
import "core"
import clay "../build/clay-odin"

// ---- Memory browser ("What Atlas knows") ----

@(private = "file")
atlas_mem_browse_reset_arena :: proc() -> runtime.Allocator {
	a := atlas_res_reset_arena(.Mem_Browse)
	atlas_page.mem_items = make([dynamic]core.Atlas_Wire_Memory_Item, 0, 64, a)
	atlas_page.mem_rows = make([dynamic]Atlas_Mem_Display_Row, 0, 70, a)
	atlas_page.mem_next_cursor = ""
	return a
}

@(private)
atlas_mem_set_forget_confirm :: proc(id: string) {
	delete(atlas_page.mem_forget_confirm_id)
	atlas_page.mem_forget_confirm_id = id != "" ? strings.clone(id) : ""
}

@(private)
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
	atlas_page.mem_restore_count = 0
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
	if reset && !preserve_pages do atlas_page.mem_restore_count = 0 // a different filter
	prev_count := max(len(atlas_page.mem_items), atlas_page.mem_restore_count)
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

@(private)
atlas_memory_selected_item :: proc() -> (item: core.Atlas_Wire_Memory_Item, ok: bool) {
	if atlas_page.mem_selected_id == "" do return {}, false
	for it in atlas_page.mem_items {
		if it.id == atlas_page.mem_selected_id do return it, true
	}
	return {}, false
}

@(private)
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

@(private)
atlas_memory_open_selected_file :: proc() {
	it, ok := atlas_memory_selected_item()
	if !ok || it.file == "" do return
	root := core.memory_notes_root_dir(context.temp_allocator)
	if root == "" do return
	atlas_open_file_path(fmt.tprintf("%s/%s", root, it.file), filepath.base(it.file), it.line)
}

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

atlas_tab_memory_browse :: proc(w: f32) {
	th := theme()
	mb_slot := &atlas_page.res[.Mem_Browse]
	atlas_mem_mode_bar(w)
	atlas_mem_remember_drawer(w)

	user_cap := atlas_page.mem_user_cap > 0 ? atlas_page.mem_user_cap : core.MEMORY_USER_CAP
	mem_cap := atlas_page.mem_memory_cap > 0 ? atlas_page.mem_memory_cap : core.MEMORY_MEMORY_CAP
	stack_meters := w < px(540)
	meter_w := stack_meters ? max(px(120), w) : max(px(120), (w - px(SP_2)) * 0.5)
	has_caps := atlas_page.mem_user_cap > 0 || atlas_page.mem_memory_cap > 0
	if has_caps && clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), layoutDirection = stack_meters ? .TopToBottom : .LeftToRight}}) {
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
	if mb_slot.loaded do atlas_page.mem_scroll = sc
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
					} else if it.tier == "recall" && has_caps {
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
