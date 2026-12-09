package main

// Settings › Subagents, drawn on the shared master-detail (ui_settings_md.odin); its state,
// commands and clicks are in ui_settings_subagents.odin.
//   - The list: the filter, chips (All, Built-in, Global, Project, Native, Archived) and rows that
//     lead with the slug and carry compact badges.
//   - The detail's pinned header: the slug, the title, badges, and the item's buttons (a profile's
//     Save, Revert, Clone…, Delete… or Reset to default…; an archived one's Restore and Delete
//     permanently…; a native file's Adopt…), with their confirmations inline.
//   - Its body: the form (plain labels), the profile file and the harness preview in scroll boxes.
//   - + New subagent and Adopt all… show in the detail, in place of the selected item.

import "core:fmt"
import "core:slice"
import "core:strings"
import "core"
import clay "../build/clay-odin"

SP_SUB_FACT_LABEL_W :: 120 // a fact's label column
SP_SUB_ROW_BADGE_W :: 110 // a list row's badge, at most

sp_section_subagents :: proc(w: f32) {
	th := theme()
	atlas_res_ensure(.Subagents)
	atlas_res_ensure(.Skills)
	slot := &atlas_page.res[.Subagents]
	sp := &atlas_page.subagent_profiles
	// Esc, Cancel or another item closed the "discard" question: the switch is off
	if sp_sub.pending_switch_active && !sp_md_confirm_shown("discard") do sp_sub.pending_switch_active = false
	bar_w := min(w, px(SP_MD_MAX_W))
	atlas_scope_chip(bar_w, model = false) // profiles match by project and harness (atlas_subprof_matches_scope)

	has_global_adoptable := false
	for cf in sp.custom_files do if cf.scope_kind != "project" && !cf.already_in_deckhand do has_global_adoptable = true
	if clay.UI()({layout = {sizing = {clay.SizingFixed(bar_w), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_sub_new"), "+ New subagent", {kind = .Sub_New_Toggle}, primary = !sp_sub.new_open, active = sp_sub.new_open)
		if has_global_adoptable {
			sp_ex_btn(clay.ID("sp_sub_adopt_all"), "Adopt all…", {kind = .Sub_Adopt_All_Start}, active = sp_sub.adopt_all_open, tip = "Copy every global native subagent into Deckhand")
		}
		spacer()
		if slot.loaded && atlas_load_show_header(slot.load) {
			clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
	atlas_res_err(.Subagents, "subagent profiles", bar_w)
	if !slot.loaded {
		if slot.load.async.active do clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		return
	}

	prof_idx, nat_idx := sp_sub_ensure_selection()
	arch_idx := sp_sub_archived_idx()
	md := sp_md_begin(w, {step = sp_sub_step, filter = &sp_sub.search_field, filter_text = clay.ID("sp_sub_search_text"), filter_box = clay.ID("sp_sub_search_box"), escape = sp_sub_escape})
	if sp_md_row(md) {
		if sp_md_list(md) {
			sp_sub_list(md)
		}
		key := "none"
		if sp_sub.new_open do key = "new"
		else if sp_sub.adopt_all_open do key = "adopt-all"
		else if sp_sub.sel_key != "" do key = fmt.tprintf("%v:%s", sp_sub_sel_kind(), sp_sub.sel_key)
		if sp_md_detail(md, key) {
			if sp_sub.new_open {
				sp_sub_new_detail(md)
			} else if sp_sub.adopt_all_open {
				sp_sub_adopt_all_detail(md)
			} else if sp_sub.sel_is_native && nat_idx >= 0 {
				sp_sub_native_detail(md, nat_idx)
			} else if arch_idx >= 0 {
				sp_sub_archived_detail(md, arch_idx)
			} else if prof_idx >= 0 {
				sp_sub_profile_detail(md, prof_idx)
			} else {
				sp_md_header(md, "Subagents")
				clay.Text("Pick a subagent, or create one with + New subagent.", txt_single(th.text_muted, FONT_UI_SMALL))
			}
		}
	}
}

// ---- the list ----

@(private = "file")
sp_sub_list :: proc(md: Sp_Md) {
	th := theme()
	sp := &atlas_page.subagent_profiles
	inner := md.list_inner_w
	sbox := clay.ID("sp_sub_search_box")
	ui_hit_reg(sbox, Hit_Spage_Ex{kind = .Sub_Search_Box})
	ui_text_input({
		box_id      = sbox,
		text_id     = clay.ID("sp_sub_search_text"),
		field       = &sp_sub.search_field,
		placeholder = "Filter subagents…",
		focused     = sp_field_focused(&sp_sub.search_field),
		width       = inner,
		height      = ROW_H,
		radius      = RADIUS_SM,
		weight      = FONT_UI_SMALL,
	})
	labels: [len(Sp_Sub_Filter)]string
	fws: [len(Sp_Sub_Filter)]f32
	for fl, f in SP_SUB_FILTER_LABELS {
		labels[int(f)] = f == .Archived && len(sp.archived) > 0 ? fmt.tprintf("Archived (%d)", len(sp.archived)) : fl
		fws[int(f)] = sp_ex_btn_w(labels[int(f)])
	}
	for r in ui_flow_rows(fws[:], inner, px(SP_1)) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			for fi in r[0] ..< r[1] {
				sp_ex_btn(clay.ID("sp_sub_flt", u32(fi)), labels[fi], {kind = .Sub_Filter, idx = fi}, active = sp_sub.filter == Sp_Sub_Filter(fi))
			}
		}
	}
	if sp_md_scroll(.List) {
		items := sp_sub_visible_items()
		sel := sp_sub_visible_pos(items)
		dirty := sp_sub_sel_kind() == .Profile && sp_sub_draft_dirty()
		row_w := max(px(60), inner - px(2 * SP_2))
		for it, i in items {
			on := i == sel
			badges := make([dynamic]Sp_Md_Badge, 0, 3, context.temp_allocator)
			switch it.kind {
			case .Profile:
				p := sp.profiles[it.idx]
				append(&badges, sp_sub_scope_badge(p))
				lint_n := len(core.subagent_lint_raw_frontmatter(p.text != "" ? p.text : p.default_text, context.temp_allocator))
				if lint_n > 0 do append(&badges, Sp_Md_Badge{fmt.tprintf("%d lint", lint_n), th.error})
				else if len(p.shadowed_by) > 0 do append(&badges, Sp_Md_Badge{"Shadowed", th.waiting})
				sp_sub_row(clay.ID("sp_sub_prow", u32(it.idx)), {kind = .Sub_Select_Profile, idx = it.idx}, on, p.slug, badges[:], sp_sub_mode_model(p), p.description, row_w, dirty = on && dirty)
			case .Archived:
				p := sp.archived[it.idx]
				append(&badges, Sp_Md_Badge{p.archived_ts > 0 ? fmt.tprintf("Archived %s", sp_sub_date(p.archived_ts)) : "Archived", th.text_muted})
				sp_sub_row(clay.ID("sp_sub_arow", u32(it.idx)), {kind = .Sub_Select_Archived, idx = it.idx}, on, p.slug, badges[:], sp_sub_mode_model(p), p.description, row_w, dim = true)
			case .Native:
				cf := sp.custom_files[it.idx]
				append(&badges, Sp_Md_Badge{fmt.tprintf("Native · %s", sp_sub_harness_label(cf.harness)), th.text_secondary})
				sp_sub_row(clay.ID("sp_sub_nrow", u32(it.idx)), {kind = .Sub_Select_Native, idx = it.idx}, on, cf.name, badges[:], core.fs_display(cf.path), "", row_w)
			}
		}
		if len(items) == 0 {
			clay.Text(sp_sub.filter == .Archived ? "No archived subagents." : "No matching subagents.", txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
}

// A row: the name (a dot when it has unsaved changes) and the badges that fit beside it, then a
// muted line and the description.
@(private = "file")
sp_sub_row :: proc(rid: clay.ElementId, hit: Hit_Spage_Ex, on: bool, name: string, badges: []Sp_Md_Badge, sub, desc: string, row_w: f32, dim := false, dirty := false) {
	th := theme()
	ui_hit_reg(rid, hit)
	bg, _ := overlay(rid, on, ui_hover == Hit(hit))
	bw: f32 = 0
	n := 0
	for b in badges {
		w := min(text_w(b.text, FONT_UI_SMALL) + px(2 * (SP_1 + 2)), px(SP_SUB_ROW_BADGE_W)) + px(SP_1)
		if bw + w > row_w - px(70) do break
		bw += w
		n += 1
	}
	if clay.UI(rid)({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}, childGap = pu(2), layoutDirection = .TopToBottom},
		backgroundColor = bg,
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
	}) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			label := dirty ? fmt.tprintf("● %s", name) : name
			clay.TextDynamic(clip(label, max(px(50), row_w - bw - px(SP_1)), WEIGHT_BOLD), txt_single(dim ? th.text_secondary : th.text, WEIGHT_BOLD))
			spacer()
			for b in badges[:n] do ui_badge(b.text, b.col, max_w = px(SP_SUB_ROW_BADGE_W))
		}
		if sub != "" do clay.TextDynamic(clip(sub, row_w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
		if desc != "" do clay.TextDynamic(clip(desc, row_w, FONT_UI_SMALL), txt_single(th.text_secondary, FONT_UI_SMALL))
	}
	if on do sp_md_keep_selected(rid)
}

// ---- the detail ----

@(private = "file")
sp_sub_profile_detail :: proc(md: Sp_Md, idx: int) {
	th := theme()
	p := atlas_page.subagent_profiles.profiles[idx]
	pk := atlas_subprof_key(p, context.temp_allocator)
	slug := p.slug != "" ? p.slug : p.role
	busy := sp_sub_busy(pk)
	dirty := sp_sub_draft_dirty()
	no_change := "No changes yet"
	acts := make([dynamic]Sp_Md_Action, 0, 4, context.temp_allocator)
	append(&acts, Sp_Md_Action{id = clay.ID("sp_sub_save"), label = atlas_op_in_flight(.Subprof_Patch, pk) ? "Saving…" : "Save", hit = {kind = .Sub_Form_Save}, primary = true, disabled = !dirty || busy, tip = dirty ? "Save the changes (Enter in a field)" : no_change})
	append(&acts, Sp_Md_Action{id = clay.ID("sp_sub_revert"), label = "Revert", hit = {kind = .Sub_Form_Revert}, disabled = !dirty || busy, tip = dirty ? "Undo the changes you haven't saved" : no_change})
	append(&acts, Sp_Md_Action{id = clay.ID("sp_sub_clone"), label = "Clone…", hit = {kind = .Sub_Clone_Toggle}, active = sp_sub.clone_open, tip = "Copy it under a new slug"})
	if !p.is_builtin {
		append(&acts, Sp_Md_Action{id = clay.ID("sp_sub_reset"), label = "Delete…", hit = {kind = .Sub_Reset_Start, idx = idx}, warn = true, disabled = busy, tip = "Moves it to Archived, where you can restore it"})
	} else if p.customized {
		append(&acts, Sp_Md_Action{id = clay.ID("sp_sub_reset"), label = "Reset to default…", hit = {kind = .Sub_Reset_Start, idx = idx}, warn = true, disabled = busy, tip = "Back to Deckhand's built-in profile"})
	}
	confirm: Sp_Md_Confirm
	cp: ^Sp_Md_Confirm = &confirm
	if sp_md_confirm_shown("delete") && !p.is_builtin {
		confirm = {text = fmt.tprintf("Delete %s? It moves to Archived; you can restore it.", slug), ok_label = "Delete", ok = {kind = .Sub_Reset_Confirm, idx = idx}, busy = busy, busy_label = "Deleting…"}
	} else if sp_md_confirm_shown("reset") && p.is_builtin {
		confirm = {text = fmt.tprintf("Reset %s to Deckhand's built-in profile? Your version goes to Atlas's Change Log, where you can undo this.", slug), ok_label = "Reset", ok = {kind = .Sub_Reset_Confirm, idx = idx}, busy = busy, busy_label = "Resetting…"}
	} else if sp_md_confirm_shown("discard") && sp_sub.pending_switch_active {
		confirm = {text = fmt.tprintf("Discard your unsaved changes to %s?", slug), ok_label = "Discard", ok = {kind = .Sub_Discard_Confirm}}
	} else {
		cp = nil
	}
	sp_md_header(md, slug, sp_sub_header_badges(md, sp_sub_profile_badges(p)), acts[:], cp, subtitle = p.title != slug ? p.title : "")
	if sp_sub.clone_open do sp_sub_clone_row(md, idx)
	if sp_md_scroll(.Detail, SP_2) {
		inner := md.detail_inner_w
		// the view, and the file in an editor tab
		vws := make([dynamic]f32, 0, 4, context.temp_allocator)
		for vl in SP_SUB_VIEW_LABELS do append(&vws, sp_ex_btn_w(vl))
		append(&vws, sp_ex_btn_w("Open in editor"))
		for r in ui_flow_rows(vws[:], inner, px(SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for i in r[0] ..< r[1] {
					if i < len(Sp_Sub_View_Mode) {
						sp_ex_btn(clay.ID("sp_sub_vm", u32(i)), SP_SUB_VIEW_LABELS[Sp_Sub_View_Mode(i)], {kind = .Sub_View_Mode, idx = i}, active = sp_sub.view_mode == Sp_Sub_View_Mode(i))
					} else {
						sp_ex_btn(clay.ID("sp_sub_open"), "Open in editor", {kind = .Sub_Open_Editor, idx = idx})
					}
				}
			}
		}
		raw_md := p.text != "" ? p.text : p.default_text
		sp_sub_lint_and_shadows(p, raw_md, inner)
		switch sp_sub.view_mode {
		case .Form:
			sp_sub_form_view(p, inner)
		case .Raw:
			sp_scroll_box(clay.ID("sp_sub_md"), raw_md != "" ? raw_md : "(an empty profile)", inner)
		case .Preview:
			sp_sub_preview_view(p, raw_md, inner)
		}
	}
}

// Clone…'s slug, pinned under the header: Enter or Clone makes the copy.
@(private = "file")
sp_sub_clone_row :: proc(md: Sp_Md, idx: int) {
	th := theme()
	inner := max(px(80), md.detail_w - px(2 * SP_3))
	busy := atlas_op_in_flight(.Subprof_Clone)
	ok_lbl := busy ? "Cloning…" : "Clone"
	lbl := "Copy as"
	fw := clamp(inner - text_w(lbl, FONT_UI_SMALL) - sp_ex_btn_w(ok_lbl) - sp_ex_btn_w("Cancel") - px(3 * SP_2), px(80), px(260))
	if clay.UI(clay.ID("sp_sub_clone_row"))({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text(lbl, txt_single(th.text_muted, FONT_UI_SMALL))
		cbox := clay.ID("sp_sub_clone_box")
		ui_hit_reg(cbox, Hit_Spage_Ex{kind = .Sub_Clone_Box})
		ui_text_input({box_id = cbox, text_id = clay.ID("sp_sub_clone_text"), field = &sp_sub.clone_field, placeholder = "new-slug", focused = sp_field_focused(&sp_sub.clone_field), width = fw, height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})
		sp_ex_btn(clay.ID("sp_sub_clone_ok"), ok_lbl, {kind = .Sub_Clone_Confirm, idx = idx}, primary = true, disabled = busy)
		sp_ex_btn(clay.ID("sp_sub_clone_no"), "Cancel", {kind = .Sub_Clone_Cancel}, tip = "Esc")
	}
}

@(private = "file")
sp_sub_archived_detail :: proc(md: Sp_Md, idx: int) {
	th := theme()
	p := atlas_page.subagent_profiles.archived[idx]
	slug := p.slug != "" ? p.slug : p.role
	akey := sp_sub_archived_key(p)
	busy := sp_sub_archived_busy(akey)
	acts := []Sp_Md_Action{
		{id = clay.ID("sp_sub_restore"), label = atlas_op_in_flight(.Subprof_Unarchive, akey) ? "Restoring…" : "Restore", hit = {kind = .Sub_Restore, idx = idx}, primary = true, disabled = busy, tip = "Back to your subagents"},
		{id = clay.ID("sp_sub_purge"), label = "Delete permanently…", hit = {kind = .Sub_Purge_Start}, warn = true, disabled = busy},
	}
	confirm := Sp_Md_Confirm{text = fmt.tprintf("Permanently delete %s? This can't be undone.", slug), ok_label = "Delete permanently", ok = {kind = .Sub_Purge_Confirm, idx = idx}, busy = busy, busy_label = "Deleting…"}
	badges := make([dynamic]Sp_Md_Badge, 0, 4, context.temp_allocator)
	append(&badges, Sp_Md_Badge{p.archived_ts > 0 ? fmt.tprintf("Archived %s", sp_sub_date(p.archived_ts)) : "Archived", th.waiting})
	append(&badges, ..sp_sub_profile_badges(p))
	sp_md_header(md, slug, sp_sub_header_badges(md, badges[:]), acts, sp_md_confirm_shown("purge") ? &confirm : nil, subtitle = p.title != slug ? p.title : "")
	if sp_md_scroll(.Detail, SP_2) {
		inner := md.detail_inner_w
		nl, _ := wrap_clip("Archived: no harness gets it. Restore it to use it again.", inner, 2, FONT_UI_SMALL)
		clay.TextDynamic(nl, txt_wrap(th.text_muted, FONT_UI_SMALL))
		sp_sub_facts(sp_sub_profile_facts(p, full = true), inner)
		raw_md := p.text != "" ? p.text : p.default_text
		clay.TextDynamic(fmt.tprintf("%s.md", slug), txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_BOLD))
		sp_scroll_box(clay.ID("sp_sub_arch_md"), raw_md != "" ? raw_md : "(an empty profile)", inner)
	}
}

@(private = "file")
sp_sub_native_detail :: proc(md: Sp_Md, idx: int) {
	th := theme()
	cf := atlas_page.subagent_profiles.custom_files[idx]
	busy := atlas_op_in_flight(.Subprof_Adopt, cf.path)
	asking := sp_md_confirm_shown("adopt") && !cf.already_in_deckhand
	acts := make([dynamic]Sp_Md_Action, 0, 3, context.temp_allocator)
	append(&acts, Sp_Md_Action{id = clay.ID("sp_sub_nat_open"), label = "Open in editor", hit = {kind = .Sub_Native_Open, idx = idx}})
	append(&acts, Sp_Md_Action{id = clay.ID("sp_sub_nat_ad"), label = "Adopt…", hit = {kind = .Sub_Native_Adopt_Start, idx = idx}, primary = !asking, active = asking, disabled = cf.already_in_deckhand || busy, tip = cf.already_in_deckhand ? "Already in Deckhand" : "Copy it into Deckhand's subagents"})
	if asking && cf.can_archive {
		append(&acts, Sp_Md_Action{id = clay.ID("sp_sub_na_arch"), label = "Archive the native file", hit = {kind = .Sub_Native_Adopt_Archive}, active = sp_sub.adopt_nat_arch, tip = "Move the native file to a backup you can restore"})
	}
	what := cf.can_archive && sp_sub.adopt_nat_arch ? "The native file moves to a backup you can restore from Atlas › Activity & Audit." : "The native file stays as it is."
	confirm := Sp_Md_Confirm{text = fmt.tprintf("Adopt %s into Deckhand? Deckhand copies it into its own subagents. %s", cf.name, what), ok_label = "Adopt", ok = {kind = .Sub_Native_Adopt_Confirm, idx = idx}, ok_id = clay.ID("sp_sub_na_ok"), safe = true, busy = busy, busy_label = "Adopting…"}
	badges := make([dynamic]Sp_Md_Badge, 0, 4, context.temp_allocator)
	append(&badges, Sp_Md_Badge{fmt.tprintf("Native · %s", sp_sub_harness_label(cf.harness)), th.text_secondary})
	append(&badges, Sp_Md_Badge{cf.scope_kind == "project" ? sp_project_name(cf.project_path) : "Global", th.accent})
	if cf.already_in_deckhand do append(&badges, Sp_Md_Badge{"In Deckhand", th.done})
	if len(cf.shadows) > 0 do append(&badges, Sp_Md_Badge{"Collision", th.waiting})
	sp_md_header(md, cf.name, sp_sub_header_badges(md, badges[:]), acts[:], asking ? &confirm : nil)
	if sp_md_scroll(.Detail, SP_2) {
		inner := md.detail_inner_w
		facts := [][2]string{
			{"Harness", cf.account != "" ? fmt.tprintf("%s (%s)", sp_sub_harness_label(cf.harness), cf.account) : sp_sub_harness_label(cf.harness)},
			{"Scope", cf.scope_kind == "project" ? fmt.tprintf("Project: %s", core.fs_display(cf.project_path)) : "Global"},
			{"Format", cf.format == "toml" ? "TOML" : "Markdown"},
			{"Writable", cf.can_archive ? "Yes" : "No: read-only"},
			{"Size", sp_sub_size(cf.lines, cf.bytes, cf.estimated_tokens)},
			{"Path", core.fs_display(cf.path)},
		}
		sp_sub_facts(facts, inner)
		for sh in cf.shadows {
			sw, _ := wrap_clip(fmt.tprintf("Collides on %s (%s): %s. %s", sp_sub_harness_label(sh.harness), sh.account, core.fs_display(sh.source_path), sh.reason), inner, 3, FONT_UI_SMALL)
			clay.TextDynamic(sw, txt_wrap(th.waiting, FONT_UI_SMALL))
		}
	}
}

@(private = "file")
sp_sub_new_detail :: proc(md: Sp_Md) {
	th := theme()
	sp := &atlas_page.subagent_profiles
	creating := atlas_op_in_flight(.Subprof_Create)
	acts := []Sp_Md_Action{
		{id = clay.ID("sp_sub_new_ok"), label = creating ? "Creating…" : "Create", hit = {kind = .Sub_New_Confirm}, primary = true, disabled = creating},
		{id = clay.ID("sp_sub_new_no"), label = "Cancel", hit = {kind = .Sub_New_Cancel}, tip = "Esc"},
	}
	sp_md_header(md, "New subagent", nil, acts)
	if sp_md_scroll(.Detail, SP_2) {
		inner := md.detail_inner_w
		if len(sp.templates) > 0 {
			sp_sub_heading("Start from")
			tws := make([dynamic]f32, 0, len(sp.templates), context.temp_allocator)
			for tpl in sp.templates do append(&tws, sp_ex_btn_w(tpl.title))
			for r in ui_flow_rows(tws[:], inner, px(SP_1)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for ti in r[0] ..< r[1] {
						sp_ex_btn(clay.ID("sp_sub_tpl", u32(ti)), sp.templates[ti].title, {kind = .Sub_New_Template, idx = ti}, active = sp_sub.new_tpl_idx == ti)
					}
				}
			}
			if sp_sub.new_tpl_idx >= 0 && sp_sub.new_tpl_idx < len(sp.templates) && sp.templates[sp_sub.new_tpl_idx].description != "" {
				dl, _ := wrap_clip(sp.templates[sp_sub.new_tpl_idx].description, inner, 3, FONT_UI_SMALL)
				clay.TextDynamic(dl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
			}
		}
		sp_sub_heading("For")
		focused_proj := atlas_focused_project_root(context.temp_allocator)
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			sp_ex_btn(clay.ID("sp_sub_sc0"), "All projects", {kind = .Sub_New_Scope, idx = 0}, active = !sp_sub.new_scope_proj)
			if focused_proj != "" {
				sp_ex_btn(clay.ID("sp_sub_sc1"), fmt.tprintf("Only %s", sp_project_name(focused_proj)), {kind = .Sub_New_Scope, idx = 1}, active = sp_sub.new_scope_proj, max_w = max(px(80), inner - sp_ex_btn_w("All projects") - px(SP_1)))
			}
		}
		sp_sub_heading("Slug")
		sbox := clay.ID("sp_sub_new_slug_box")
		ui_hit_reg(sbox, Hit_Spage_Ex{kind = .Sub_New_Slug_Box})
		ui_text_input({
			box_id      = sbox,
			text_id     = clay.ID("sp_sub_new_slug_text"),
			field       = &sp_sub.new_slug_field,
			placeholder = "security-auditor",
			focused     = sp_field_focused(&sp_sub.new_slug_field),
			width       = clamp(inner, px(100), px(300)),
			height      = FIELD_H,
			radius      = RADIUS_SM,
		})
		hl, _ := wrap_clip("Lowercase letters, digits and dashes. It names the file and how agents ask for it.", inner, 2, FONT_UI_SMALL)
		clay.TextDynamic(hl, txt_wrap(th.text_muted, FONT_UI_SMALL))
		if sp_sub.new_err != "" do ui_err_line(sp_sub.new_err, inner, max_lines = 2)
	}
}

@(private = "file")
sp_sub_adopt_all_detail :: proc(md: Sp_Md) {
	th := theme()
	count := 0
	for cf in atlas_page.subagent_profiles.custom_files do if cf.scope_kind != "project" && !cf.already_in_deckhand do count += 1
	busy := atlas_op_in_flight(.Subprof_Adopt_All)
	acts := []Sp_Md_Action{
		{id = clay.ID("sp_sub_aa_ok"), label = busy ? "Adopting…" : fmt.tprintf("Adopt %d", count), hit = {kind = .Sub_Adopt_All_Confirm}, primary = true, disabled = busy || count == 0},
		{id = clay.ID("sp_sub_aa_arch"), label = "Archive the native files", hit = {kind = .Sub_Adopt_All_Archive}, active = sp_sub.adopt_all_arch, tip = "Move each native file to a backup you can restore"},
		{id = clay.ID("sp_sub_aa_no"), label = "Cancel", hit = {kind = .Sub_Adopt_All_Cancel}, tip = "Esc"},
	}
	sp_md_header(md, "Adopt native subagents", nil, acts)
	if sp_md_scroll(.Detail, SP_2) {
		inner := md.detail_inner_w
		what := sp_sub.adopt_all_arch ? "Each native file moves to a backup you can restore from Atlas › Activity & Audit; read-only ones are only copied." : "The native files stay as they are."
		al, _ := wrap_clip(fmt.tprintf("Copies the %d global native subagents below into Deckhand's own subagents. %s", count, what), inner, 4, FONT_UI_SMALL)
		clay.TextDynamic(al, txt_wrap(th.text_secondary, FONT_UI_SMALL))
		for cf in atlas_page.subagent_profiles.custom_files {
			if cf.scope_kind == "project" || cf.already_in_deckhand do continue
			clay.TextDynamic(clip(fmt.tprintf("%s · %s · %s", cf.name, sp_sub_harness_label(cf.harness), core.fs_display(cf.path)), inner, FONT_UI_SMALL), txt_single(th.text, FONT_UI_SMALL))
		}
	}
}

// ---- the profile's body ----

@(private = "file")
sp_sub_lint_and_shadows :: proc(p: core.Atlas_Wire_Subagent_Profile, raw_md: string, inner: f32) {
	th := theme()
	issues := core.subagent_lint_raw_frontmatter(raw_md, context.temp_allocator)
	if len(issues) > 0 {
		if clay.UI()(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.error, 0.10), border_col = with_alpha(th.error, 0.6))) {
			clay.TextDynamic(fmt.tprintf(len(issues) == 1 ? "%d problem in the frontmatter" : "%d problems in the frontmatter", len(issues)), txt_single(th.error, WEIGHT_BOLD))
			for iss in issues {
				il, _ := wrap_clip(fmt.tprintf("%s: %s", iss.severity, iss.message), max(px(80), inner - px(2 * SP_2)), 3, FONT_UI_SMALL)
				clay.TextDynamic(il, txt_wrap(iss.severity == "error" ? th.error : th.waiting, FONT_UI_SMALL))
			}
		}
	}
	for sh in p.shadowed_by {
		msg := sh.pi_native_wins ? fmt.tprintf("Shadowed in pi by %s", core.fs_display(sh.source_path)) : fmt.tprintf("Collides with native %s (%s): %s", sp_sub_harness_label(sh.harness), sh.account, core.fs_display(sh.source_path))
		sw, _ := wrap_clip(sh.reason != "" ? fmt.tprintf("%s. %s", msg, sh.reason) : msg, inner, 3, FONT_UI_SMALL)
		clay.TextDynamic(sw, txt_wrap(th.waiting, FONT_UI_SMALL))
	}
}

@(private = "file")
sp_sub_form_view :: proc(p: core.Atlas_Wire_Subagent_Profile, inner: f32) {
	th := theme()
	d := &sp_sub.draft
	fw := clamp(inner, px(120), px(460))

	sp_sub_facts(sp_sub_profile_facts(p, full = false), inner)
	sp_sub_heading("Description")
	dbox := clay.ID("sp_sub_desc_box")
	ui_hit_reg(dbox, Hit_Spage_Ex{kind = .Sub_Field_Desc})
	ui_text_input({box_id = dbox, text_id = clay.ID("sp_sub_desc_text"), field = &d.desc_field, placeholder = "When to hand work to this subagent", focused = sp_field_focused(&d.desc_field), width = fw, height = FIELD_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})

	// where it runs: harnesses (none = all) and projects (none = all)
	sp_sub_heading("Harnesses")
	hws: [ATLAS_HARNESS_COUNT + 1]f32
	hws[0] = sp_ex_btn_w("All")
	for hl, hi in SP_SUB_HARNESS_LABELS do hws[hi + 1] = sp_ex_btn_w(hl)
	for r in ui_flow_rows(hws[:], inner, px(SP_1)) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			for idx in r[0] ..< r[1] {
				if idx == 0 {
					sp_ex_btn(clay.ID("sp_sub_h_all"), "All", {kind = .Sub_Harness_Toggle, idx = -1}, active = len(d.harnesses) == 0)
				} else {
					hi := idx - 1
					sp_ex_btn(clay.ID("sp_sub_h", u32(hi)), SP_SUB_HARNESS_LABELS[hi], {kind = .Sub_Harness_Toggle, idx = hi}, active = atlas_subprof_has_str(d.harnesses[:], ATLAS_HARNESS_KEYS[hi]))
				}
			}
		}
	}
	proj_lbl := len(d.projects) == 0 ? "Projects: All projects ▾" : fmt.tprintf("Projects: %d selected ▾", len(d.projects))
	names := make([dynamic]string, 0, len(d.projects), context.temp_allocator)
	for pr in d.projects do append(&names, sp_project_name(pr))
	sp_sub_pick_row(clay.ID("sp_sub_proj_pick"), proj_lbl, {kind = .Sub_Projects_Pick}, len(d.projects) > 0, strings.join(names[:], ", ", context.temp_allocator), inner)

	// model
	sp_sub_heading("Model")
	{
		m_lbl := fmt.tprintf("Model: %s ▾", d.model != "" ? clip(d.model, px(160), FONT_UI_SMALL) : "Inherit")
		t_lbl := fmt.tprintf("Thinking: %s ▾", d.thinking != "" ? d.thinking : "Default")
		x_lbl := "Fall back across providers"
		rws := [3]f32{sp_ex_btn_w(m_lbl), sp_ex_btn_w(t_lbl), sp_ex_btn_w(x_lbl)}
		for r in ui_flow_rows(rws[:], inner, px(SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					switch idx {
					case 0:
						sp_ex_btn(clay.ID("sp_sub_model_btn"), m_lbl, {kind = .Sub_Model_Pick})
					case 1:
						sp_ex_btn(clay.ID("sp_sub_think_btn"), t_lbl, {kind = .Sub_Thinking_Pick})
					case 2:
						sp_ex_btn(clay.ID("sp_sub_xprov_btn"), x_lbl, {kind = .Sub_Cross_Provider_Toggle}, active = d.cross_provider, tip = "Fallback models may come from other providers")
					}
				}
			}
		}
	}
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
		clay.Text("Fallback models", txt_single(th.text_muted, FONT_UI_SMALL))
		sp_ex_btn(clay.ID("sp_sub_fb_add"), "+ Add ▾", {kind = .Sub_Fallback_Add})
	}
	for fm, fi in d.fallback_models {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			clay.TextDynamic(clip(fmt.tprintf("%d. %s", fi + 1, fm), max(px(80), inner - px(120)), FONT_MONO), txt_single(th.text_secondary, FONT_MONO))
			spacer()
			if fi > 0 do sp_ex_btn(clay.ID("sp_sub_fb_up", u32(fi)), "↑", {kind = .Sub_Fallback_Move, idx = fi, idx2 = -1}, tip = "Try it earlier")
			if fi + 1 < len(d.fallback_models) do sp_ex_btn(clay.ID("sp_sub_fb_dn", u32(fi)), "↓", {kind = .Sub_Fallback_Move, idx = fi, idx2 = 1}, tip = "Try it later")
			sp_ex_btn(clay.ID("sp_sub_fb_rm", u32(fi)), "×", {kind = .Sub_Fallback_Remove, idx = fi}, warn = true, tip = "Remove")
		}
	}

	// what it may do and use
	sp_sub_heading("Access")
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_sub_mode_w"), "Writer", {kind = .Sub_Mode_Toggle, idx = 0}, active = d.mode != "read-only", tip = "May edit files and run commands")
		sp_ex_btn(clay.ID("sp_sub_mode_r"), "Read-only", {kind = .Sub_Mode_Toggle, idx = 1}, active = d.mode == "read-only", tip = "May only read")
	}
	clay.Text("Tools", txt_single(th.text_muted, FONT_UI_SMALL))
	{
		tws := make([dynamic]f32, 0, len(SP_SUB_PORTABLE_TOOLS) + len(d.tools), context.temp_allocator)
		tlabels := make([dynamic]string, 0, len(SP_SUB_PORTABLE_TOOLS) + len(d.tools), context.temp_allocator)
		for pt in SP_SUB_PORTABLE_TOOLS {
			append(&tlabels, pt)
			append(&tws, sp_ex_btn_w(pt))
		}
		for ct in d.tools {
			if !slice.contains(SP_SUB_PORTABLE_TOOLS[:], ct) {
				l := fmt.tprintf("%s ×", ct)
				append(&tlabels, l)
				append(&tws, sp_ex_btn_w(l))
			}
		}
		for r in ui_flow_rows(tws[:], inner, px(SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					is_port := idx < len(SP_SUB_PORTABLE_TOOLS)
					on := is_port ? atlas_subprof_has_str(d.tools[:], SP_SUB_PORTABLE_TOOLS[idx]) : true
					sp_ex_btn(clay.ID("sp_sub_tool", u32(idx)), tlabels[idx], {kind = .Sub_Tool_Toggle, idx = idx}, active = on)
				}
			}
		}
	}
	sp_sub_add_row(clay.ID("sp_sub_tool_cbox"), clay.ID("sp_sub_tool_ctext"), &d.tool_custom_field, .Sub_Tool_Custom_Box, "A tool by name…", clay.ID("sp_sub_tool_cadd"), "+ Add tool", .Sub_Tool_Custom_Add, fw)
	clay.Text("Excluded tools (comma-separated)", txt_single(th.text_muted, FONT_UI_SMALL))
	exbox := clay.ID("sp_sub_excl_box")
	ui_hit_reg(exbox, Hit_Spage_Ex{kind = .Sub_Exclude_Tools_Box})
	ui_text_input({box_id = exbox, text_id = clay.ID("sp_sub_excl_text"), field = &d.exclude_field, placeholder = "bash, write", focused = sp_field_focused(&d.exclude_field), width = fw, height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})
	sk_lbl := len(d.skills) == 0 ? "Skills: None ▾" : fmt.tprintf("Skills: %d attached ▾", len(d.skills))
	sp_sub_pick_row(clay.ID("sp_sub_skills_btn"), sk_lbl, {kind = .Sub_Skills_Pick}, len(d.skills) > 0, atlas_join_csv(d.skills[:]), inner)
	mcp_lbl := len(d.mcp_servers) == 0 ? "MCP servers: All ▾" : fmt.tprintf("MCP servers: %d selected ▾", len(d.mcp_servers))
	sp_sub_pick_row(clay.ID("sp_sub_mcp_btn"), mcp_lbl, {kind = .Sub_Mcp_Pick}, len(d.mcp_servers) > 0, atlas_join_csv(d.mcp_servers[:]), inner)
	sp_sub_add_row(clay.ID("sp_sub_mcp_cbox"), clay.ID("sp_sub_mcp_ctext"), &d.mcp_custom_field, .Sub_Mcp_Custom_Box, "An MCP server by name…", clay.ID("sp_sub_mcp_cadd"), "+ Add server", .Sub_Mcp_Custom_Add, fw)

	// how it runs
	sp_sub_heading("Running")
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_sub_async"), "In the background", {kind = .Sub_Async_Toggle}, active = d.async, tip = "The agent that asks goes on working meanwhile")
		clay.Text("Timeout (ms)", txt_single(th.text_muted, FONT_UI_SMALL))
		tbox := clay.ID("sp_sub_tout_box")
		ui_hit_reg(tbox, Hit_Spage_Ex{kind = .Sub_Timeout_Box})
		ui_text_input({box_id = tbox, text_id = clay.ID("sp_sub_tout_text"), field = &d.timeout_field, placeholder = "Default", focused = sp_field_focused(&d.timeout_field), width = px(110), height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})
	}
}

@(private = "file")
sp_sub_preview_view :: proc(p: core.Atlas_Wire_Subagent_Profile, raw_md: string, inner: f32) {
	hi := clamp(sp_sub.preview_harness, 0, ATLAS_HARNESS_COUNT - 1)
	hws: [ATLAS_HARNESS_COUNT]f32
	for hl, i in SP_SUB_HARNESS_LABELS do hws[i] = sp_ex_btn_w(hl)
	for r in ui_flow_rows(hws[:], inner, px(SP_1)) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			for i in r[0] ..< r[1] {
				sp_ex_btn(clay.ID("sp_sub_prev_h", u32(i)), SP_SUB_HARNESS_LABELS[i], {kind = .Sub_Preview_Harness, idx = i}, active = hi == i)
			}
		}
	}
	rendered := core.subagent_preview_harness_export(ATLAS_HARNESS_KEYS[hi], p.slug != "" ? p.slug : p.role, raw_md, p.is_builtin, p.scope_kind, context.temp_allocator)
	sp_scroll_box(clay.ID("sp_sub_preview"), rendered, inner)
}

// ---- pieces ----

@(private = "file")
sp_sub_heading :: proc(text: string) {
	th := theme()
	gap(SP_1)
	clay.TextDynamic(text, txt_single(th.text, FONT_UI_SMALL | WEIGHT_BOLD))
}

// A picker's button, then what it holds.
@(private = "file")
sp_sub_pick_row :: proc(id: clay.ElementId, label: string, hit: Hit_Spage_Ex, active: bool, held: string, inner: f32) {
	th := theme()
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_ex_btn(id, label, hit, active = active)
		if held != "" do clay.TextDynamic(clip(held, max(px(60), inner - sp_ex_btn_w(label) - px(SP_2)), FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
	}
}

// A field and its + Add button.
@(private = "file")
sp_sub_add_row :: proc(box, text: clay.ElementId, field: ^Text_Field, box_hit: Sp_Ex_Hit_Kind, placeholder: string, btn: clay.ElementId, btn_label: string, btn_hit: Sp_Ex_Hit_Kind, fw: f32) {
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		ui_hit_reg(box, Hit_Spage_Ex{kind = box_hit})
		ui_text_input({box_id = box, text_id = text, field = field, placeholder = placeholder, focused = sp_field_focused(field), width = clamp(fw - sp_ex_btn_w(btn_label) - px(SP_2), px(90), px(260)), height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})
		sp_ex_btn(btn, btn_label, {kind = btn_hit})
	}
}

// Label and value rows; an empty value is left out. Values wrap; none is long enough to be cut.
@(private = "file")
sp_sub_facts :: proc(rows: [][2]string, inner: f32) {
	th := theme()
	lw := px(SP_SUB_FACT_LABEL_W)
	for r in rows {
		if r[1] == "" do continue
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2)}}) {
			if clay.UI()({layout = {sizing = {clay.SizingFixed(lw), clay.SizingFit()}}}) {
				clay.TextDynamic(clip(r[0], lw, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
			}
			vl, _ := wrap_clip(r[1], max(px(60), inner - lw - px(SP_2)), 8, FONT_UI_SMALL)
			clay.TextDynamic(vl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
		}
	}
}

// What the form doesn't edit (full: everything, for an archived profile).
@(private = "file")
sp_sub_profile_facts :: proc(p: core.Atlas_Wire_Subagent_Profile, full: bool) -> [][2]string {
	out := make([dynamic][2]string, 0, 20, context.temp_allocator)
	scope := "Global: every project"
	if p.scope_kind == "project" do scope = fmt.tprintf("Project: %s", core.fs_display(p.project_path))
	else if p.is_builtin do scope = p.customized ? "Built-in, customized" : "Built-in"
	append(&out, [2]string{"Scope", scope})
	if full {
		append(&out, [2]string{"Description", p.description})
		append(&out, [2]string{"Mode", p.read_only ? "Read-only" : "Writer"})
		append(&out, [2]string{"Model", p.model != "" ? p.model : "Inherit"})
		append(&out, [2]string{"Fallback models", strings.join(p.fallback_models, ", ", context.temp_allocator)})
		append(&out, [2]string{"Thinking", p.thinking != "" ? p.thinking : "Default"})
		append(&out, [2]string{"Cross-provider", p.cross_provider ? "On" : "Off"})
		hs := make([dynamic]string, 0, len(p.harnesses), context.temp_allocator)
		for h in p.harnesses do append(&hs, sp_sub_harness_label(h))
		append(&out, [2]string{"Harnesses", len(hs) > 0 ? strings.join(hs[:], ", ", context.temp_allocator) : "All harnesses"})
		ps := make([dynamic]string, 0, len(p.projects), context.temp_allocator)
		for pr in p.projects do append(&ps, sp_project_name(pr))
		append(&out, [2]string{"Projects", len(ps) > 0 ? strings.join(ps[:], ", ", context.temp_allocator) : "All projects"})
		append(&out, [2]string{"Skills", len(p.skills) > 0 ? strings.join(p.skills, ", ", context.temp_allocator) : "None"})
		append(&out, [2]string{"MCP servers", len(p.mcp_servers) > 0 ? strings.join(p.mcp_servers, ", ", context.temp_allocator) : "All"})
		append(&out, [2]string{"Tools", strings.join(p.tools, ", ", context.temp_allocator)})
		append(&out, [2]string{"Excluded tools", strings.join(p.exclude_tools, ", ", context.temp_allocator)})
		if p.async do append(&out, [2]string{"Runs", "In the background"})
		if p.timeout_ms > 0 do append(&out, [2]string{"Timeout", fmt.tprintf("%d ms", p.timeout_ms)})
	}
	append(&out, [2]string{"Size", sp_sub_size(p.lines, p.bytes, p.estimated_tokens)})
	append(&out, [2]string{"Path", p.path != "" ? core.fs_display(p.path) : ""})
	return out[:]
}

@(private = "file")
sp_sub_size :: proc(lines, bytes, tokens: int) -> string {
	return fmt.tprintf("%d %s · %s · ~%s tokens", lines, lines == 1 ? "line" : "lines", atlas_fmt_bytes(i64(bytes)), atlas_fmt_tokens(tokens))
}

@(private = "file")
sp_sub_mode_model :: proc(p: core.Atlas_Wire_Subagent_Profile) -> string {
	return fmt.tprintf("%s · %s", p.read_only ? "Read-only" : "Writer", p.model != "" ? p.model : "Inherit model")
}

// Where a profile applies: its project's name, Built-in or Customized, or Global.
@(private = "file")
sp_sub_scope_badge :: proc(p: core.Atlas_Wire_Subagent_Profile) -> Sp_Md_Badge {
	th := theme()
	if p.scope_kind == "project" do return {sp_project_name(p.project_path), th.accent}
	if p.is_builtin do return {p.customized ? "Customized" : "Built-in", p.customized ? th.accent : th.text_muted}
	return {"Global", th.accent}
}

// The header's badges, most telling first: Built-in or Custom, the scope, the model, warnings.
@(private = "file")
sp_sub_profile_badges :: proc(p: core.Atlas_Wire_Subagent_Profile) -> []Sp_Md_Badge {
	th := theme()
	out := make([dynamic]Sp_Md_Badge, 0, 5, context.temp_allocator)
	append(&out, Sp_Md_Badge{p.is_builtin ? "Built-in" : "Custom", th.text_muted})
	if p.is_builtin && p.customized do append(&out, Sp_Md_Badge{"Customized", th.accent})
	append(&out, Sp_Md_Badge{p.scope_kind == "project" ? sp_project_name(p.project_path) : "Global", th.accent})
	if p.model != "" do append(&out, Sp_Md_Badge{p.model, th.text_secondary})
	if len(p.shadowed_by) > 0 do append(&out, Sp_Md_Badge{"Shadowed", th.waiting})
	return out[:]
}

// The badges that fit the header's row beside the title (sp_md_header measures them the same way).
@(private = "file")
sp_sub_header_badges :: proc(md: Sp_Md, badges: []Sp_Md_Badge) -> []Sp_Md_Badge {
	inner := max(px(80), md.detail_w - px(2 * SP_3))
	room := inner - px(120) - (md.wide ? 0 : sp_ex_btn_w("← Back") + px(SP_2))
	used: f32 = 0
	for b, i in badges {
		used += text_w(b.text, FONT_UI_SMALL) + px(2 * (SP_1 + 2)) + px(SP_2)
		if used > room do return badges[:i]
	}
	return badges
}

sp_sub_harness_label :: proc(key: string) -> string {
	for k, i in ATLAS_HARNESS_KEYS do if k == key do return SP_SUB_HARNESS_LABELS[i]
	return key
}
