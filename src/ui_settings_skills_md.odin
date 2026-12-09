package main

// Settings › Skills, laid out on the master-detail layout (ui_settings_md.odin; the state and
// commands are ui_settings_skills.odin): the bar (+ New skill, Adopt all native, Sync updated
// files) above the list (filter, chips, rows with compact badges) and the detail. The detail's
// pinned header holds the item's name, badges and actions (Save, Delete…, Restore, Delete
// permanently…) and their confirmations; below it the description and body (a scroll box, or a
// field while edited), the facts, governance, scope, verify and lint. + New skill and Adopt all
// native show in the detail too, in place of the selected item.

import "core:fmt"
import "core:strings"
import "core:time"
import "core"
import clay "../build/clay-odin"

sp_section_skills :: proc(w: f32) {
	th := theme()
	atlas_res_ensure(.Skills)
	atlas_res_ensure(.Adoptions)
	slot := &atlas_page.res[.Skills]
	sp_skill.body_caret_shown = ""
	atlas_scope_chip(w)

	dirty_n := 0
	for sk in atlas_page.skills do if sk.status != "archived" && sk.assets.dirty do dirty_n += 1
	adoptable_n := 0
	for ns in atlas_page.native_skills do if !ns.already_in_deckhand do adoptable_n += 1

	if clay.UI()({layout = {sizing = {clay.SizingFixed(min(w, px(SP_MD_MAX_W))), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_sk_new"), "+ New skill", {kind = .Skill_New_Toggle}, primary = !sp_skill.new_open, active = sp_skill.new_open)
		if adoptable_n > 0 do sp_ex_btn(clay.ID("sp_sk_adopt_all"), fmt.tprintf("Adopt all native (%d)…", adoptable_n), {kind = .Skill_Adopt_All_Start})
		if dirty_n > 0 do sp_ex_btn(clay.ID("sp_sk_trust_all"), fmt.tprintf("Sync updated files (%d)", dirty_n), {kind = .Skill_Trust_All}, warn = true, tip = "Their files changed since they were last synced to your harnesses")
		spacer()
		if slot.loaded && atlas_load_show_header(slot.load) do clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
	}
	atlas_res_err(.Skills, "skills", w)
	if !slot.loaded {
		if slot.load.async.active do clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		return
	}

	rows := sp_skill_rows()
	cur, has := sp_skill_ensure_selection(rows)
	md := sp_md_begin(w, {step = sp_skill_step, filter = &sp_skill.search_field, filter_text = clay.ID("sp_sk_search_text"), filter_box = clay.ID("sp_sk_search_box"), escape = sp_skill_escape})
	if sp_md_row(md) {
		if sp_md_list(md) {
			sp_skill_list(md, rows, cur, has)
		}
		adopt_all, showing_all := atlas_page.drawer.(Atlas_Drawer_Skills_Adopt_All)
		key := ""
		switch {
		case sp_skill.new_open: key = "+new"
		case showing_all:       key = "+adopt-all"
		case has:               key = fmt.tprintf("%v:%s", cur.kind, sp_skill.sel_key)
		}
		if sp_md_detail(md, key) {
			switch {
			case sp_skill.new_open:
				sp_skill_new_detail(md)
			case showing_all:
				sp_skill_adopt_all_detail(md, adopt_all)
			case !has:
				discard, asking := sp_skill_discard_confirm()
				sp_md_header(md, "Skills", confirm = asking ? &discard : nil)
				if sp_md_scroll(.Detail) {
					el, _ := wrap_clip("Select a skill, or make one with + New skill.", md.detail_inner_w, 2, FONT_UI_SMALL)
					clay.TextDynamic(el, txt_wrap(th.text_muted, FONT_UI_SMALL))
				}
			case cur.kind == .Deckhand:
				sp_skill_dh_detail(md, cur.idx)
			case cur.kind == .Native:
				sp_skill_native_detail(md, cur.idx)
			case cur.kind == .Removed:
				sp_skill_removed_detail(md, cur.idx)
			}
		}
	}
}

// ---- the list ----

@(private = "file")
sp_skill_group :: proc(r: Sp_Skill_Row) -> string {
	switch r.kind {
	case .Deckhand: return sp_skill.filter == .Archived ? "Archived" : "Deckhand skills"
	case .Removed:  return "Removed"
	case .Native:   return "Native skills"
	}
	return ""
}

@(private = "file")
sp_skill_list :: proc(md: Sp_Md, rows: []Sp_Skill_Row, cur: Sp_Skill_Row, has: bool) {
	th := theme()
	inner := md.list_inner_w
	sbox := clay.ID("sp_sk_search_box")
	ui_hit_reg(sbox, Hit_Spage_Ex{kind = .Skill_Search_Box})
	ui_text_input({box_id = sbox, text_id = clay.ID("sp_sk_search_text"), field = &sp_skill.search_field, placeholder = "Filter skills…", focused = sp_field_focused(&sp_skill.search_field), width = inner, height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})
	fws: [len(Sp_Skill_Filter)]f32
	for fl, fi in SP_SKILL_FILTER_LABELS do fws[fi] = sp_ex_btn_w(fl)
	for r in ui_flow_rows(fws[:], inner, px(SP_1)) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			for fi in r[0] ..< r[1] {
				sp_ex_btn(clay.ID("sp_sk_flt", u32(fi)), SP_SKILL_FILTER_LABELS[Sp_Skill_Filter(fi)], {kind = .Skill_Filter, idx = fi}, active = sp_skill.filter == Sp_Skill_Filter(fi))
			}
		}
	}
	if sp_md_scroll(.List) {
		groups := 0
		last := ""
		for r in rows do if g := sp_skill_group(r); g != last {
			groups += 1
			last = g
		}
		last = ""
		row_w := max(px(60), inner - px(2 * SP_2))
		for r in rows {
			if g := sp_skill_group(r); g != last {
				last = g
				if groups > 1 {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), 0}}}) {
						clay.TextDynamic(strings.to_upper(g, context.temp_allocator), txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
					}
				}
			}
			on := has && r == cur
			switch r.kind {
			case .Deckhand: sp_skill_dh_row(r.idx, on, row_w)
			case .Removed:  sp_skill_removed_row(r.idx, on, row_w)
			case .Native:   sp_skill_native_row(r.idx, on, row_w)
			}
		}
		if len(rows) == 0 {
			msg := sp_skill.filter == .Archived ? "No archived skills." : (len(atlas_page.skills) + len(atlas_page.native_skills) == 0 ? "No Deckhand or native skills yet." : "No matching skills.")
			clay.TextDynamic(msg, txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
}

// A row: its name (and a dot while its edits are unsaved) with its status, then compact badges,
// then a muted line.
@(private = "file")
sp_skill_row :: proc(rid: clay.ElementId, hit: Hit_Spage_Ex, on: bool, row_w: f32, name: string, dot: bool, status: Sp_Md_Badge, badges: []Sp_Md_Badge, meta: string) {
	th := theme()
	ui_hit_reg(rid, hit)
	bg, _ := overlay(rid, on, ui_hover == Hit(hit))
	if clay.UI(rid)({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}, childGap = pu(2), layoutDirection = .TopToBottom},
		backgroundColor = bg,
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
	}) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			sw := status.text != "" ? text_w(status.text, FONT_UI_SMALL) + px(2 * (SP_1 + 2)) + px(SP_1) : 0
			dw := dot ? text_w("● ", WEIGHT_BOLD) : 0
			if dot do clay.Text("●", txt_single(th.accent, WEIGHT_BOLD))
			clay.TextDynamic(clip(name, max(px(40), row_w - sw - dw), WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
			spacer()
			ui_badge(status.text, status.col)
		}
		if len(badges) > 0 {
			ws := make([]f32, len(badges), context.temp_allocator)
			for b, i in badges do ws[i] = text_w(b.text, FONT_UI_SMALL) + px(2 * (SP_1 + 2))
			for fr in ui_flow_rows(ws, row_w, px(SP_1)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1)}}) {
					for b in badges[fr[0]:fr[1]] do ui_badge(b.text, b.col, max_w = row_w)
				}
			}
		}
		if meta != "" do clay.TextDynamic(clip(meta, row_w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
	}
	if on do sp_md_keep_selected(rid)
}

@(private = "file")
sp_skill_dh_row :: proc(idx: int, on: bool, row_w: f32) {
	th := theme()
	sk := atlas_page.skills[idx]
	archived := sk.status == "archived"
	status := sk.status == "active" || sk.status == "" ? Sp_Md_Badge{} : sp_skill_status_badge(sk.status)
	badges := make([dynamic]Sp_Md_Badge, 0, 6, context.temp_allocator)
	if sk.created_by == "agent" do append(&badges, Sp_Md_Badge{"Atlas learned", th.accent})
	if sk.locked do append(&badges, Sp_Md_Badge{"Locked", th.accent})
	if sk.pinned do append(&badges, Sp_Md_Badge{"Pinned", th.done})
	if !archived && len(sk.shadowed_by) > 0 do append(&badges, Sp_Md_Badge{"Shadowed", th.waiting})
	if !archived && sk.assets.dirty do append(&badges, Sp_Md_Badge{"Needs sync", th.waiting})
	if sk.scope_invalid do append(&badges, Sp_Md_Badge{"Scope unreadable", th.error})
	meta := fmt.tprintf("%s · %s", sp_skill_uses(sk), sp_skill_harnesses(sk.scope_harnesses))
	if len(sk.scope_projects) > 0 do meta = fmt.tprintf("%s · Only: %s", meta, sp_skill_projects(sk.scope_projects, sk.scope_projects_other))
	dot := sk.name == sp_skill.edit_name && sp_skill_dirty()
	sp_skill_row(clay.ID("sp_sk_drow", u32(idx)), {kind = .Skill_Select_Deckhand, idx = idx}, on, row_w, sk.name, dot, status, badges[:], meta)
}

@(private = "file")
sp_skill_removed_row :: proc(idx: int, on: bool, row_w: f32) {
	ad := atlas_page.adoptions[idx]
	badges := []Sp_Md_Badge{sp_skill_origin_badge(ad), {fmt.tprintf("Removed %s", sp_skill_date(ad.ts)), theme().text_muted}}
	sp_skill_row(clay.ID("sp_sk_rrow", u32(idx)), {kind = .Skill_Select_Removed, idx = idx}, on, row_w, sp_skill_removed_name(ad), false, {}, badges, core.fs_display(ad.source_path))
}

@(private = "file")
sp_skill_native_row :: proc(idx: int, on: bool, row_w: f32) {
	th := theme()
	ns := atlas_page.native_skills[idx]
	badges := make([dynamic]Sp_Md_Badge, 0, 2, context.temp_allocator)
	if ns.already_in_deckhand do append(&badges, Sp_Md_Badge{"Already in Deckhand", th.waiting})
	if ns.is_symlink do append(&badges, Sp_Md_Badge{"Link", th.text_muted})
	sp_skill_row(clay.ID("sp_sk_nrow", u32(idx)), {kind = .Skill_Select_Native, idx = idx}, on, row_w, ns.name, false, {fmt.tprintf("Native · %s", sp_skill_harness_label(ns.harness)), th.text_secondary}, badges[:], core.fs_display(ns.source_path))
}

// ---- a Deckhand skill ----

// Delete… for a Deckhand skill: off while it is locked ("Unlock to delete").
sp_skill_delete_action :: proc(sk: core.Atlas_Wire_Deckhand_Skill, idx: int) -> Sp_Md_Action {
	return {
		id       = clay.ID("sp_sk_del"),
		label    = "Delete…",
		hit      = {kind = .Skill_Delete_Start, idx = idx},
		warn     = true,
		disabled = sk.locked || sp_skill_busy(sk.name),
		tip      = sk.locked ? "Unlock to delete" : "It moves to Archived; you can restore it",
	}
}

@(private = "file")
sp_skill_dh_detail :: proc(md: Sp_Md, idx: int) {
	th := theme()
	sk := atlas_page.skills[idx]
	archived := sk.status == "archived"
	busy := sp_skill_busy(sk.name)
	badges := make([dynamic]Sp_Md_Badge, 0, 6, context.temp_allocator)
	append(&badges, sp_skill_status_badge(sk.status))
	append(&badges, sk.created_by == "agent" ? Sp_Md_Badge{"Atlas learned", th.accent} : Sp_Md_Badge{"Deckhand", th.text_secondary})
	if sk.locked do append(&badges, Sp_Md_Badge{"Locked", th.accent})
	if !archived && sk.assets.dirty do append(&badges, Sp_Md_Badge{"Needs sync", th.waiting})
	if !archived && len(sk.shadowed_by) > 0 do append(&badges, Sp_Md_Badge{"Shadowed", th.waiting})

	actions := make([dynamic]Sp_Md_Action, 0, 6, context.temp_allocator)
	lock := Sp_Md_Action{id = clay.ID("sp_sk_lock"), label = sk.locked ? "Unlock" : "Lock", hit = {kind = .Skill_Lock_Toggle, idx = idx}, active = sk.locked, disabled = busy, tip = sk.locked ? "Let Atlas change it again" : "Atlas can't change or delete a locked skill"}
	confirm: Sp_Md_Confirm
	shown := false
	if archived {
		append(&actions, Sp_Md_Action{id = clay.ID("sp_sk_restore"), label = "Restore", hit = {kind = .Skill_Unarchive, idx = idx}, primary = true, disabled = busy, tip = "Agents load it again"})
		append(&actions, lock)
		append(&actions, Sp_Md_Action{id = clay.ID("sp_sk_purge"), label = "Delete permanently…", hit = {kind = .Skill_Purge_Start, idx = idx}, warn = true, disabled = sk.locked || busy, tip = sk.locked ? "Unlock to delete" : "Its folder is deleted for good"})
		if sp_md_confirm_shown("purge") {
			confirm = {text = fmt.tprintf("Permanently delete %s? This can't be undone.", sk.name), ok_label = "Delete permanently", ok = {kind = .Skill_Purge, idx = idx}, busy = atlas_op_in_flight(.Skill_Purge, sk.name), busy_label = "Deleting…"}
			shown = true
		} else {
			confirm, shown = sp_skill_discard_confirm()
		}
	} else {
		dirty := sk.name == sp_skill.edit_name && sp_skill_dirty()
		empty := strings.trim_space(tf_text(&sp_skill.desc_field)) == "" || strings.trim_space(tf_text(&sp_skill.body_field)) == ""
		save_tip := !dirty ? "Nothing to save" : (empty ? "A skill needs a description and a body" : "Save the description and body (Enter in the description)")
		append(&actions, Sp_Md_Action{id = clay.ID("sp_sk_save"), label = sp_skill.write_op.active ? "Saving…" : "Save", hit = {kind = .Skill_Save, idx = idx}, primary = true, disabled = !dirty || empty || busy, tip = save_tip})
		if dirty do append(&actions, Sp_Md_Action{id = clay.ID("sp_sk_revert"), label = "Revert", hit = {kind = .Skill_Revert, idx = idx}, disabled = busy})
		if sk.assets.dirty do append(&actions, Sp_Md_Action{id = clay.ID("sp_sk_trust"), label = "Sync updated files", hit = {kind = .Skill_Trust_Assets, idx = idx}, disabled = busy, tip = "Its files changed since they were last synced to your harnesses"})
		append(&actions, lock)
		append(&actions, sp_skill_delete_action(sk, idx))
		if sp_md_confirm_shown("delete") {
			confirm = {text = fmt.tprintf("Delete %s? It moves to Archived; you can restore it.", sk.name), ok_label = "Delete", ok = {kind = .Skill_Archive, idx = idx}, busy = atlas_op_in_flight(.Skill_Archive, sk.name), busy_label = "Deleting…"}
			shown = true
		} else {
			confirm, shown = sp_skill_discard_confirm()
		}
	}
	sp_md_header(md, sk.name, badges[:], actions[:], shown ? &confirm : nil)

	sp_md_scroll(.Detail, SP_2) // to the end of the proc
	inner := md.detail_inner_w
	fw := min(inner, px(560))
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_sk_vm0"), "Form", {kind = .Skill_View_Mode, idx = 0}, active = sp_skill.view_mode == .Form)
		sp_ex_btn(clay.ID("sp_sk_vm1"), "Raw SKILL.md", {kind = .Skill_View_Mode, idx = 1}, active = sp_skill.view_mode == .Raw)
		spacer()
		sp_ex_btn(clay.ID("sp_sk_open"), "Edit SKILL.md", {kind = .Skill_Open_Editor, idx = idx}, tip = "Open the file in an editor tab")
	}
	if sp_skill.view_mode == .Raw {
		raw := sp_skill_file(sk.path)
		sp_scroll_box(clay.ID("sp_sk_raw"), raw != "" ? raw : "(could not read SKILL.md)", inner)
		return
	}
	if sk.scope_invalid do sp_skill_warn("Its scope can't be read: pick its harnesses and projects again, and save its models, to fix it.", inner)
	if !archived && sk.assets.dirty do sp_skill_warn("Its files changed since they were last synced to your harnesses: Sync updated files.", inner)
	for sh in sk.shadowed_by {
		msg := sh.pi_native_wins ? fmt.tprintf("Shadowed in pi: the native skill at %s loads first.", core.fs_display(sh.source_path)) : fmt.tprintf("Shadowed on %s (%s) by %s.", sp_skill_harness_label(sh.harness), sh.account, core.fs_display(sh.source_path))
		sp_skill_warn(msg, inner)
	}

	sp_skill_label("DESCRIPTION")
	if archived {
		dl, _ := wrap_clip(sk.description, inner, 4, FONT_UI_SMALL)
		clay.TextDynamic(dl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
	} else {
		dbox := clay.ID("sp_sk_desc_box")
		ui_hit_reg(dbox, Hit_Spage_Ex{kind = .Skill_Desc_Box})
		ui_text_input({box_id = dbox, text_id = clay.ID("sp_sk_desc_text"), field = &sp_skill.desc_field, placeholder = "When and how agents should use this skill", focused = sp_field_focused(&sp_skill.desc_field), width = fw, height = FIELD_H, radius = RADIUS_SM})
	}
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_skill_label("BODY")
		spacer()
		if !archived do sp_ex_btn(clay.ID("sp_sk_body_edit"), sp_skill.body_editing ? "Done" : "Edit body", {kind = .Skill_Body_Edit}, active = sp_skill.body_editing, tip = sp_skill.body_editing ? "Back to reading it (Esc); Save keeps your changes" : "Edit the body here")
	}
	if sp_skill.body_editing && !archived {
		sp_skill_body_input(clay.ID("sp_sk_body_box"), clay.ID("sp_sk_body_text"), &sp_skill.body_field, inner, .Skill_Body_Box)
	} else {
		body := tf_text(&sp_skill.body_field)
		sp_scroll_box(clay.ID("sp_sk_body"), body != "" ? body : "(no body)", inner)
	}

	sp_skill_label("ABOUT")
	sp_skill_fact("Created by", sk.created_by == "agent" ? "Atlas" : "You", inner)
	sp_skill_fact("Status", sp_skill_status_badge(sk.status).text, inner)
	sp_skill_fact("Version", fmt.tprintf("v%d", sk.version), inner)
	sp_skill_fact("Uses", sp_skill_uses(sk), inner)
	sp_skill_fact("Harnesses", sp_skill_harnesses(sk.scope_harnesses), inner)
	sp_skill_fact("Projects", sp_skill_projects(sk.scope_projects, sk.scope_projects_other), inner)
	sp_skill_fact("Models", len(sk.scope_models) > 0 ? atlas_join_csv(sk.scope_models, ", ") : "All models", inner)
	sp_skill_fact("Locked", sk.locked ? "Yes: Atlas can't change it" : "No", inner)
	sp_skill_fact("Pinned", sk.pinned ? "Yes: it never goes stale" : "No", inner)
	sp_skill_fact("Atlas patches", sk.allow_atlas_patches ? "Allowed" : "Not allowed", inner)
	if sk.assets.has_assets {
		sp_skill_fact("Files", fmt.tprintf("%d %s · %s · %s", sk.assets.file_count, sk.assets.file_count == 1 ? "file" : "files", atlas_fmt_bytes(sk.assets.total_bytes), sk.assets.trusted ? "trusted" : "not trusted"), inner)
	}
	if !archived && sk.assets.dirty do sp_skill_fact("Needs sync", "Yes: its files changed since the last sync", inner)
	sp_skill_fact("Evidence", sk.evidence, inner)
	sp_skill_fact("Path", core.fs_display(sk.path), inner, mono = true)
	if archived do return

	sp_skill_label("GOVERNANCE")
	{
		pin_lbl := sk.pinned ? "Pinned" : "Pin"
		gws := make([dynamic]f32, 0, 3, context.temp_allocator)
		append(&gws, sp_ex_btn_w(pin_lbl), sp_ex_btn_w("Allow Atlas patches"))
		show_grad := sk.status == "draft" || sk.status == "stale"
		if show_grad do append(&gws, sp_ex_btn_w("Activate"))
		for r in ui_flow_rows(gws[:], inner, px(SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for i in r[0] ..< r[1] {
					switch i {
					case 0: sp_ex_btn(clay.ID("sp_sk_pin"), pin_lbl, {kind = .Skill_Pin_Click, idx = idx}, active = sk.pinned, disabled = busy || sk.pinned, tip = sk.pinned ? "Pinned: it never goes stale or gets archived by itself" : "Keep it active: it never goes stale")
					case 1: sp_ex_btn(clay.ID("sp_sk_patch"), "Allow Atlas patches", {kind = .Skill_Allow_Patches_Toggle, idx = idx}, active = sk.allow_atlas_patches, disabled = busy, tip = sk.allow_atlas_patches ? "On: Atlas may suggest changes to it" : "Off: Atlas leaves it alone")
					case 2: sp_ex_btn(clay.ID("sp_sk_grad"), "Activate", {kind = .Skill_Graduate, idx = idx}, primary = true, disabled = busy, tip = "Agents load it")
					}
				}
			}
		}
	}

	sp_skill_label("SCOPE")
	{
		hws: [ATLAS_HARNESS_COUNT + 1]f32
		hws[0] = sp_ex_btn_w("All")
		for hl, hi in SP_SUB_HARNESS_LABELS do hws[hi + 1] = sp_ex_btn_w(hl)
		for r in ui_flow_rows(hws[:], inner, px(SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for i in r[0] ..< r[1] {
					if i == 0 {
						sp_ex_btn(clay.ID("sp_sk_hall"), "All", {kind = .Skill_Harness_Toggle, idx = idx, idx2 = -1}, active = len(sk.scope_harnesses) == 0, disabled = busy)
					} else {
						hi := i - 1
						sp_ex_btn(clay.ID("sp_sk_h", u32(hi)), SP_SUB_HARNESS_LABELS[hi], {kind = .Skill_Harness_Toggle, idx = idx, idx2 = hi}, active = atlas_subprof_has_str(sk.scope_harnesses, ATLAS_HARNESS_KEYS[hi]), disabled = busy)
					}
				}
			}
		}
	}
	sp_ex_btn(clay.ID("sp_sk_proj_btn"), sp_skill_projects_label(sk.scope_projects), {kind = .Skill_Projects_Pick, idx = idx}, active = len(sk.scope_projects) > 0, disabled = busy, max_w = inner)
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		mbox := clay.ID("sp_sk_mod_box")
		ui_hit_reg(mbox, Hit_Spage_Ex{kind = .Skill_Models_Box})
		ui_text_input({box_id = mbox, text_id = clay.ID("sp_sk_mod_text"), field = &sp_skill.models_field, placeholder = "Models, comma-separated (empty: all)", focused = sp_field_focused(&sp_skill.models_field), width = clamp(inner - sp_ex_btn_w("Save models") - px(SP_2), px(90), px(300)), height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})
		sp_ex_btn(clay.ID("sp_sk_mod_save"), "Save models", {kind = .Skill_Models_Save, idx = idx}, disabled = busy)
	}

	sp_skill_label("VERIFY & LINT")
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		vbusy := sp_skill.verify_op.active
		sp_ex_btn(clay.ID("sp_sk_lint"), vbusy && sp_skill.verify_is_lint ? "Linting…" : "Lint SKILL.md", {kind = .Skill_Lint_Run, idx = idx}, disabled = vbusy)
		sp_ex_btn(clay.ID("sp_sk_ver"), vbusy && !sp_skill.verify_is_lint ? "Verifying…" : "Verify", {kind = .Skill_Verify_Run, idx = idx}, disabled = vbusy, tip = "Check the commands it names exist, without running them")
		if sp_skill.verify_has_result && sp_skill.verify_for_skill == sk.name && sp_skill.verify_digest != "" {
			sp_ex_btn(clay.ID("sp_sk_vexec"), "Run checks", {kind = .Skill_Verify_Exec, idx = idx}, primary = true, disabled = vbusy)
		}
	}
	if sp_skill.verify_has_result && sp_skill.verify_for_skill == sk.name {
		if clay.UI()(atlas_card_cfg(SP_2, SP_1, bg = th.bg_field, border_col = sp_skill.verify_ok ? with_alpha(th.done, 0.55) : with_alpha(th.error, 0.55))) {
			sl, _ := wrap_clip(sp_skill.verify_summary, max(px(80), inner - px(2 * SP_2)), 2, FONT_UI_SMALL)
			clay.TextDynamic(sl, txt_wrap(sp_skill.verify_ok ? th.done : th.error, FONT_UI_SMALL))
			for iss in sp_skill.verify_issues {
				il, _ := wrap_clip(fmt.tprintf("• %s", iss), max(px(80), inner - px(2 * SP_2)), 2, FONT_UI_SMALL)
				clay.TextDynamic(il, txt_wrap(th.waiting, FONT_UI_SMALL))
			}
		}
	}
}

// ---- a native skill ----

@(private = "file")
sp_skill_native_detail :: proc(md: Sp_Md, idx: int) {
	th := theme()
	ns := atlas_page.native_skills[idx]
	badges := make([dynamic]Sp_Md_Badge, 0, 3, context.temp_allocator)
	append(&badges, Sp_Md_Badge{fmt.tprintf("Native · %s", sp_skill_harness_label(ns.harness)), th.text_secondary})
	if ns.already_in_deckhand do append(&badges, Sp_Md_Badge{"Already in Deckhand", th.waiting})
	if ns.is_symlink do append(&badges, Sp_Md_Badge{"Link", th.text_muted})
	removing := atlas_row_mutating(.Skill_Remove, ns.source_path)
	actions := make([dynamic]Sp_Md_Action, 0, 3, context.temp_allocator)
	if !ns.already_in_deckhand do append(&actions, Sp_Md_Action{id = clay.ID("sp_sk_nadopt"), label = "Adopt…", hit = {kind = .Skill_Native_Adopt_Start, idx = idx}, primary = true, disabled = removing, tip = "Copy it into Deckhand"})
	append(&actions, Sp_Md_Action{id = clay.ID("sp_sk_nopen"), label = "Open SKILL.md", hit = {kind = .Skill_Native_Open, idx = idx}})
	if ns.can_remove do append(&actions, Sp_Md_Action{id = clay.ID("sp_sk_ndel"), label = "Delete…", hit = {kind = .Skill_Native_Remove_Start, idx = idx}, warn = true, disabled = removing, tip = "It moves to Archived; you can restore it"})
	confirm, shown := sp_skill_discard_confirm()
	if ns.can_remove && sp_md_confirm_shown("delete") {
		shown = true
		text := fmt.tprintf("Delete %s? It moves to Archived; you can restore it.", ns.name)
		if ns.is_symlink do text = fmt.tprintf("Delete the link %s? Only the link goes, not the folder it points to. It moves to Archived; you can restore it.", ns.name)
		else if n := len(ns.linked_paths); n > 0 do text = fmt.tprintf("%s The %d %s to it go too, and come back with it.", text, n, n == 1 ? "link" : "links")
		confirm = {text = text, ok_label = "Delete", ok = {kind = .Skill_Native_Delete, idx = idx}, busy = removing, busy_label = "Deleting…"}
	}
	sp_md_header(md, ns.name, badges[:], actions[:], shown ? &confirm : nil)

	sp_md_scroll(.Detail, SP_2) // to the end of the proc
	inner := md.detail_inner_w
	if sa, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); ok && sa.source_path == ns.source_path do sp_skill_adopt_panel(sa, inner)
	if ns.description != "" {
		dl, _ := wrap_clip(ns.description, inner, 4, FONT_UI_SMALL)
		clay.TextDynamic(dl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
	}
	sp_skill_label("ABOUT")
	sp_skill_fact("Harness", ns.also_codex ? fmt.tprintf("%s (Codex reads it too)", sp_skill_harness_label(ns.harness)) : sp_skill_harness_label(ns.harness), inner)
	sp_skill_fact("Account", ns.account, inner)
	sp_skill_fact("Files", ns.file_count > 0 ? fmt.tprintf("%d %s", ns.file_count, ns.file_count == 1 ? "file" : "files") : "", inner)
	sp_skill_fact("Path", core.fs_display(ns.source_path), inner, mono = true)
	if len(ns.linked_paths) > 0 {
		links := make([dynamic]string, 0, len(ns.linked_paths), context.temp_allocator)
		for l in ns.linked_paths do append(&links, core.fs_display(l))
		sp_skill_fact("Linked at", strings.join(links[:], "\n", context.temp_allocator), inner, mono = true)
	}
	sp_skill_label("SKILL.MD")
	raw := sp_skill_file(fmt.tprintf("%s/SKILL.md", strings.trim_right(ns.source_path, "/")))
	sp_scroll_box(clay.ID("sp_sk_nraw"), raw != "" ? raw : "(could not read SKILL.md)", inner)
}

// The single Adopt… drawer, in its native skill's detail.
@(private = "file")
sp_skill_adopt_panel :: proc(sa: Atlas_Drawer_Skill_Adopt, inner: f32) {
	th := theme()
	busy := atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Single_Confirm
	if clay.UI(clay.ID("sp_sk_adopt_panel"))(atlas_card_cfg(SP_2, SP_2, bg = with_alpha(th.accent, 0.08), border_col = with_alpha(th.accent, 0.6))) {
		w := inner - px(2 * SP_2)
		tl, _ := wrap_clip(fmt.tprintf("Adopt as %s: Deckhand gets its own copy, for every harness you pick.", sa.slug), w, 2, FONT_UI_SMALL)
		clay.TextDynamic(tl, txt_wrap(th.text, FONT_UI_SMALL))
		if sa.conflict {
			cl, _ := wrap_clip("Deckhand already has a skill with this name.", w, 2, FONT_UI_SMALL)
			clay.TextDynamic(cl, txt_wrap(th.waiting, FONT_UI_SMALL))
		}
		Btn :: struct {
			id:      clay.ElementId,
			label:   string,
			hit:     Hit_Spage_Ex,
			primary: bool,
			active:  bool,
			tip:     string,
		}
		btns := make([dynamic]Btn, 0, 4, context.temp_allocator)
		if sa.can_archive do append(&btns, Btn{clay.ID("sp_sk_ad_arch"), "Archive the native copy", {kind = .Skill_Adopt_Archive_Toggle}, false, sa.archive_source, "Move the original into Deckhand's backups"})
		if sa.conflict do append(&btns, Btn{clay.ID("sp_sk_ad_ren"), fmt.tprintf("Adopt as %s", atlas_skill_alt_slug(sa.slug)), {kind = .Skill_Adopt_Rename}, false, false, ""})
		append(&btns, Btn{clay.ID("sp_sk_ad_no"), "Cancel", {kind = .Skill_Adopt_Cancel}, false, false, "Esc"})
		append(&btns, Btn{clay.ID("sp_sk_ad_ok"), busy ? "Adopting…" : "Adopt", {kind = .Skill_Adopt_Confirm}, true, false, ""})
		ws := make([]f32, len(btns), context.temp_allocator)
		for b, i in btns do ws[i] = sp_ex_btn_w(b.label)
		for r in ui_flow_rows(ws, w, px(SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for b in btns[r[0]:r[1]] do sp_ex_btn(b.id, b.label, b.hit, primary = b.primary, active = b.active, disabled = busy, tip = b.tip)
			}
		}
	}
}

// ---- a removed skill's backup ----

@(private = "file")
sp_skill_removed_detail :: proc(md: Sp_Md, idx: int) {
	th := theme()
	ad := atlas_page.adoptions[idx]
	name := sp_skill_removed_name(ad)
	busy := sp_skill_removed_busy(ad.id)
	badges := []Sp_Md_Badge{sp_skill_origin_badge(ad), {fmt.tprintf("Removed %s", sp_skill_date(ad.ts)), th.text_muted}}
	actions := []Sp_Md_Action{
		{id = clay.ID("sp_sk_rrestore"), label = atlas_op_in_flight(.Skill_Removed_Restore, ad.id) ? "Restoring…" : "Restore", hit = {kind = .Skill_Removed_Restore, idx = idx}, primary = true, disabled = busy, tip = "Back where it was"},
		{id = clay.ID("sp_sk_rpurge"), label = "Delete permanently…", hit = {kind = .Skill_Removed_Purge_Start, idx = idx}, warn = true, disabled = busy, tip = "Its backup is deleted for good"},
	}
	confirm := Sp_Md_Confirm{text = fmt.tprintf("Permanently delete %s? This can't be undone.", name), ok_label = "Delete permanently", ok = {kind = .Skill_Removed_Purge, idx = idx}, busy = atlas_op_in_flight(.Adoption_Purge, ad.id), busy_label = "Deleting…"}
	discard, asking := sp_skill_discard_confirm()
	sp_md_header(md, name, badges, actions, sp_md_confirm_shown("purge") ? &confirm : (asking ? &discard : nil))
	sp_md_scroll(.Detail, SP_2) // to the end of the proc
	inner := md.detail_inner_w
	tl, _ := wrap_clip("Removed from its folder and kept in Deckhand's backups until you delete it permanently.", inner, 3, FONT_UI_SMALL)
	clay.TextDynamic(tl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
	sp_skill_label("ABOUT")
	origin := ad.kind == "native_skill_removed" ? fmt.tprintf("Native · %s (%s)", sp_skill_harness_label(ad.harness), ad.account) : "Deckhand"
	sp_skill_fact("Origin", origin, inner)
	sp_skill_fact("Removed", sp_skill_date(ad.ts), inner)
	sp_skill_fact("Was at", core.fs_display(ad.source_path), inner, mono = true)
	sp_skill_fact("Backup", ad.id, inner, mono = true)
}

// ---- + New skill, Adopt all native (in the detail) ----

@(private = "file")
sp_skill_new_detail :: proc(md: Sp_Md) {
	th := theme()
	busy := sp_skill.new_op.active
	actions := []Sp_Md_Action{
		{id = clay.ID("sp_sk_new_save"), label = busy ? "Creating…" : "Create skill", hit = {kind = .Skill_New_Save}, primary = true, disabled = busy},
		{id = clay.ID("sp_sk_new_cancel"), label = "Cancel", hit = {kind = .Skill_New_Cancel}, disabled = busy, tip = "Esc"},
	}
	discard, asking := sp_skill_discard_confirm()
	sp_md_header(md, "New skill", nil, actions, asking ? &discard : nil)
	sp_md_scroll(.Detail, SP_2) // to the end of the proc
	inner := md.detail_inner_w
	fw := min(inner, px(560))
	if sp_skill.new_err != "" do ui_err_line(sp_skill.new_err, inner, max_lines = 2)

	clay.TextDynamic(clip("Name (lowercase letters, digits, - or _)", inner, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
	nbox := clay.ID("sp_sk_new_name_box")
	ui_hit_reg(nbox, Hit_Spage_Ex{kind = .Skill_New_Name_Box})
	ui_text_input({box_id = nbox, text_id = clay.ID("sp_sk_new_name_text"), field = &sp_skill.new_name_field, placeholder = "for example deploy-check", focused = sp_field_focused(&sp_skill.new_name_field), width = fw, height = FIELD_H, radius = RADIUS_SM})

	clay.Text("Description", txt_single(th.text_muted, FONT_UI_SMALL))
	dbox := clay.ID("sp_sk_new_desc_box")
	ui_hit_reg(dbox, Hit_Spage_Ex{kind = .Skill_New_Desc_Box})
	ui_text_input({box_id = dbox, text_id = clay.ID("sp_sk_new_desc_text"), field = &sp_skill.new_desc_field, placeholder = "When and how agents should use this skill", focused = sp_field_focused(&sp_skill.new_desc_field), width = fw, height = FIELD_H, radius = RADIUS_SM})

	clay.TextDynamic(clip("Body (Markdown · Enter adds a line)", inner, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
	sp_skill_body_input(clay.ID("sp_sk_new_body_box"), clay.ID("sp_sk_new_body_text"), &sp_skill.new_body_field, fw, .Skill_New_Body_Box)

	clay.Text("Harnesses (none: all)", txt_single(th.text_muted, FONT_UI_SMALL))
	hws: [ATLAS_HARNESS_COUNT]f32
	for hl, hi in SP_SUB_HARNESS_LABELS do hws[hi] = sp_ex_btn_w(hl)
	for r in ui_flow_rows(hws[:], inner, px(SP_1)) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			for hi in r[0] ..< r[1] {
				sp_ex_btn(clay.ID("sp_sk_nh", u32(hi)), SP_SUB_HARNESS_LABELS[hi], {kind = .Skill_New_Harness_Toggle, idx = hi}, active = sp_skill.new_harnesses[hi])
			}
		}
	}
	projs := make([dynamic]string, 0, 4, context.temp_allocator)
	for part in strings.split(sp_skill.new_projects_csv, ",", context.temp_allocator) do if t := strings.trim_space(part); t != "" do append(&projs, t)
	sp_ex_btn(clay.ID("sp_sk_nproj"), sp_skill_projects_label(projs[:]), {kind = .Skill_New_Projects_Pick}, active = len(projs) > 0, max_w = inner)
	mbox := clay.ID("sp_sk_new_mod_box")
	ui_hit_reg(mbox, Hit_Spage_Ex{kind = .Skill_New_Models_Box})
	ui_text_input({box_id = mbox, text_id = clay.ID("sp_sk_new_mod_text"), field = &sp_skill.new_models_field, placeholder = "Models, comma-separated (empty: all)", focused = sp_field_focused(&sp_skill.new_models_field), width = min(fw, px(300)), height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})
}

@(private = "file")
sp_skill_adopt_all_detail :: proc(md: Sp_Md, aa: Atlas_Drawer_Skills_Adopt_All) {
	th := theme()
	busy := atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Bulk_Confirm
	actions := []Sp_Md_Action{
		{id = clay.ID("sp_sk_aa_ok"), label = busy ? "Adopting…" : "Adopt all", hit = {kind = .Skill_Adopt_All_Confirm}, primary = true, disabled = busy || aa.count == 0},
		{id = clay.ID("sp_sk_aa_no"), label = "Cancel", hit = {kind = .Skill_Adopt_All_Cancel}, disabled = busy, tip = "Esc"},
	}
	discard, asking := sp_skill_discard_confirm()
	sp_md_header(md, fmt.tprintf("Adopt %d native %s", aa.count, aa.count == 1 ? "skill" : "skills"), nil, actions, asking ? &discard : nil)
	sp_md_scroll(.Detail, SP_2) // to the end of the proc
	tl, _ := wrap_clip("Deckhand gets its own copy of each native skill it doesn't have yet.", md.detail_inner_w, 3, FONT_UI_SMALL)
	clay.TextDynamic(tl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
	sp_ex_btn(clay.ID("sp_sk_aa_arch"), "Archive the native copies", {kind = .Skill_Adopt_All_Archive_Toggle}, active = aa.archive_source, disabled = busy, tip = "Move the originals into Deckhand's backups (links stay copy-only)")
}

// ---- pieces ----

// "Discard your changes to <skill>?", while sp_skill_pick asks it: every detail draws it, whichever
// shows (false: not asked).
@(private = "file")
sp_skill_discard_confirm :: proc() -> (Sp_Md_Confirm, bool) {
	if !sp_md_confirm_shown("discard") do return {}, false
	return {text = fmt.tprintf("Discard your changes to %s?", sp_skill.edit_name), ok_label = "Discard", ok = {kind = .Skill_Discard}}, true
}

// A multi-line field for a skill's body: a box as tall as a scroll box (sp_scroll_box_h) that
// scrolls on its own and keeps the caret in view whenever it moves (typing, Enter, a paste, ↑/↓),
// in the box and in the detail. Its text is broken into lines here (sp_wrap_lines), so the caret's
// line is known exactly, and only the lines in view are drawn, as in sp_scroll_box.
@(private = "file")
sp_skill_body_input :: proc(box, text_id: clay.ElementId, f: ^Text_Field, w: f32, kind: Sp_Ex_Hit_Kind) {
	th := theme()
	ui_hit_reg(box, Hit_Spage_Ex{kind = kind})
	focused := sp_field_focused(f)
	hov := ui_hover == Hit(Hit_Spage_Ex{kind = kind})
	f.multiline = true
	bh := sp_scroll_box_h()
	clip_id := clay.ID("sp_sk_body_clip", u32(kind))
	inner := max(px(40), w - px(2 * SP_2 + FILES_SCROLL_THUMB + 2))
	fkind, _ := font_id_split(FONT_MONO)
	lh := max(text_line_height(fkind), 1)

	// the lines, joined in `shown`; the caret's line and column
	s := tf_text(f)
	text, raw_caret := s, -1
	if focused {
		text = strings.concatenate({s[:f.cursor], ime.marked, "▏", s[f.cursor:]}, context.temp_allocator)
		raw_caret = f.cursor + clamp(ime.caret, 0, len(ime.marked))
	}
	lines := sp_wrap_lines(text, inner, FONT_MONO) // slices of text
	starts := make([]int, len(lines), context.temp_allocator) // each line's offset in shown
	caret_line, caret_col := -1, 0
	b := strings.builder_make(context.temp_allocator)
	base := uintptr(raw_data(text))
	for ln, i in lines {
		if i > 0 do strings.write_byte(&b, '\n')
		starts[i] = strings.builder_len(b)
		strings.write_string(&b, ln)
		if p := uintptr(raw_data(ln)); raw_caret >= 0 && p >= base && int(p - base) <= raw_caret {
			caret_line, caret_col = i, min(raw_caret - int(p - base), len(ln))
		}
	}
	shown := strings.to_string(b)

	// the caret moved: into view in the box (exactly: its line's place is known), then in the detail
	if focused {
		seen := [4]int{int(uintptr(f)), f.cursor, len(f.buf), len(ime.marked)}
		if seen != sp_skill.body_seen {
			sp_skill.body_seen = seen
			sp_skill.body_follow = 2 // Clay's boxes are the last layout's: once more on the next
		}
	} else if sp_skill.body_seen[0] == int(uintptr(f)) {
		sp_skill.body_seen = {}
	}
	if focused && sp_skill.body_follow > 0 && caret_line >= 0 {
		sc := clay.GetScrollContainerData(clip_id)
		cd := clay.GetElementData(clip_id)
		if sc.found && sc.scrollPosition != nil && cd.found {
			sp_skill.body_follow -= 1
			view := sc.scrollContainerDimensions.height
			y := f32(caret_line) * lh
			pos := sc.scrollPosition.y
			if y - lh < -pos do pos = -(y - lh)
			else if y + 2 * lh > -pos + view do pos = -(y + 2 * lh - view)
			pos = clamp(pos, min(view - f32(len(lines)) * lh, 0), 0)
			moved := abs(pos - sc.scrollPosition.y) > 0.5
			sc.scrollPosition.y = pos
			r := clay.BoundingBox{cd.boundingBox.x, cd.boundingBox.y + pos + y - lh, cd.boundingBox.width, 3 * lh}
			if scroll_keep_rect_visible(sp_md_scroll_id(.Detail), r) do moved = true
			if moved do sp_skill.body_follow = max(sp_skill.body_follow, 1)
			app.redraw = true
		}
	}

	if clay.UI(box)({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFixed(bh)}, padding = {pu(SP_2), pu(2), pu(SP_1), pu(SP_1)}, childGap = pu(2)},
		backgroundColor = cc(th.bg_field),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		border = {color = cc(focused ? th.accent : mix(th.border, th.text_muted, hov ? 0.5 : 0)), width = clay.BorderOutside(pu(focused ? FOCUS_RING_W : core.BORDER_W))},
	}) {
		if clay.UI(clip_id)({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom}, clip = {vertical = true, childOffset = clay.GetScrollOffset()}}) {
			if s == "" && !focused {
				clay.TextDynamic(wrap_long_tokens("1. Run check…\n2. Verify output…\n\n## Error Recovery", inner, FONT_UI_SMALL), txt_wrap(th.text_muted, FONT_UI_SMALL, .Words))
			} else {
				off := -clay.GetScrollOffset().y
				first := clamp(int(off / lh) - 2, 0, len(lines))
				last := clamp(first + int(bh / lh) + 4, first, len(lines))
				if first > 0 do if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(f32(first) * lh)}}}) {}
				if clay.UI(text_id)({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {
					if last > first do clay.TextDynamic(shown[starts[first]:starts[last - 1] + len(lines[last - 1])], txt_wrap(th.text, FONT_MONO))
				}
				if last < len(lines) do if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(f32(len(lines) - last) * lh)}}}) {}
			}
		}
		scroll_thumb_clay(clip_id, bh)
	}
	if focused && caret_line >= 0 {
		sp_skill.body_caret_shown = shown
		sp_skill.body_caret_at = starts[caret_line] + caret_col
	}
}

@(private = "file")
sp_skill_label :: proc(text: string) {
	gap(SP_1)
	clay.TextDynamic(text, txt_single(theme().text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
}

@(private = "file")
sp_skill_warn :: proc(text: string, inner: f32) {
	wl, _ := wrap_clip(text, inner, 3, FONT_UI_SMALL)
	clay.TextDynamic(wl, txt_wrap(theme().waiting, FONT_UI_SMALL))
}

// A fact: its label, then its value (wrapped, up to 6 lines); nothing when the value is "".
@(private = "file")
sp_skill_fact :: proc(label, value: string, inner: f32, mono := false) {
	if value == "" do return
	th := theme()
	lw := min(px(96), inner * 0.35)
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2)}}) {
		if clay.UI()({layout = {sizing = {clay.SizingFixed(lw), clay.SizingFit()}}}) {
			clay.TextDynamic(clip(label, lw, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
		}
		font: u16 = mono ? FONT_MONO : FONT_UI_SMALL
		lines, _ := wrap_clip(value, max(px(40), inner - lw - px(SP_2)), 6, font)
		clay.TextDynamic(lines, txt_wrap(th.text_secondary, font))
	}
}

sp_skill_status_badge :: proc(status: string) -> Sp_Md_Badge {
	th := theme()
	switch status {
	case "", "active": return {"Active", th.done}
	case "draft":      return {"Draft", th.waiting}
	case "stale":      return {"Stale", th.waiting}
	case "archived":   return {"Archived", th.text_muted}
	}
	return {status, th.text_muted}
}

@(private = "file")
sp_skill_origin_badge :: proc(ad: core.Atlas_Wire_Adoption) -> Sp_Md_Badge {
	th := theme()
	return ad.kind == "native_skill_removed" ? {"Native", th.text_secondary} : {"Deckhand", th.accent}
}

// "Claude" for "claude" (SP_SUB_HARNESS_LABELS), else as given.
@(private = "file")
sp_skill_harness_label :: proc(key: string) -> string {
	for k, i in ATLAS_HARNESS_KEYS do if k == key do return SP_SUB_HARNESS_LABELS[i]
	return key
}

@(private = "file")
sp_skill_harnesses :: proc(keys: []string) -> string {
	if len(keys) == 0 do return "All harnesses"
	out := make([dynamic]string, 0, len(keys), context.temp_allocator)
	for k in keys do append(&out, sp_skill_harness_label(k))
	return strings.join(out[:], ", ", context.temp_allocator)
}

@(private = "file")
sp_skill_projects :: proc(projects: []string, other: int) -> string {
	if len(projects) == 0 && other == 0 do return "All projects"
	out := make([dynamic]string, 0, len(projects), context.temp_allocator)
	for p in projects do append(&out, sp_project_name(p))
	s := strings.join(out[:], ", ", context.temp_allocator)
	if other > 0 do s = fmt.tprintf("%s (+%d more)", s, other)
	return s
}

@(private = "file")
sp_skill_uses :: proc(sk: core.Atlas_Wire_Deckhand_Skill) -> string {
	uses := fmt.tprintf("%d %s", sk.usage_count, sk.usage_count == 1 ? "use" : "uses")
	if sk.last_used_ts <= 0 do return fmt.tprintf("%s · never used", uses)
	return fmt.tprintf("%s · last %s", uses, atlas_rel_ts(sk.last_used_ts))
}

// "Dec 9", or "Dec 9, 2025" in another year.
@(private = "file")
sp_skill_date :: proc(ts: i64) -> string {
	if ts <= 0 do return ""
	@(static, rodata) names := [12]string{"Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"}
	y, mon, d := time.date(time.unix(ts, 0))
	now_y, _, _ := time.date(time.now())
	if y != now_y do return fmt.tprintf("%s %d, %d", names[int(mon) - 1], d, y)
	return fmt.tprintf("%s %d", names[int(mon) - 1], d)
}
