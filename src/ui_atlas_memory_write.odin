package main

// Atlas Memory tab, writing: + Remember (Memory_Write op="add"), the inline Edit (op="update"),
// their project picker and the Remember drawer (ui_atlas_memory.odin: the tab, search and open).

import "core:fmt"
import "core:path/filepath"
import "core:strings"
import "core"
import clay "../build/clay-odin"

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

@(private)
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

@(private)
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
