package main

// Settings › Extensions & Mods (.Mods), a master-detail (ui_settings_md.odin): the Lua mods
// switches (registry rows), a toolbar (Run check, Reload all, Restart without mods with its inline
// confirmation, Resume mods while paused), then the installed mods: a list with a filter, and the
// selected mod's detail with Approve or Enable, Disable, Revert, Reload and View init.lua in its
// pinned header. The mod commands are Atlas's (atlas_mods_click); Run check is sp_mod_check_run.

import "core:fmt"
import "core:strings"
import "core"
import clay "../build/clay-odin"

SP_MODS_RESTART_CONFIRM :: "mods_restart" // its inline confirmation's key (sp_md_confirm_open)

Sp_Mods_State :: struct {
	selected_id: string, // heap
	search:      Text_Field,
}

sp_mods: Sp_Mods_State

// The selected mod's index (the first while none is picked; -1: no mods).
sp_mods_find_selected :: proc() -> int {
	if len(atlas_page.mods) == 0 do return -1
	for m, i in atlas_page.mods do if m.id == sp_mods.selected_id do return i
	return 0
}

sp_mods_select_idx :: proc(idx: int) {
	if idx < 0 || idx >= len(atlas_page.mods) do return
	sp_sections_set_str(&sp_mods.selected_id, atlas_page.mods[idx].id)
	app.redraw = true
}

// The mods the list's filter keeps (their indexes; temp).
@(private = "file")
sp_mods_visible :: proc() -> []int {
	q := strings.to_lower(strings.trim_space(tf_text(&sp_mods.search)), context.temp_allocator)
	out := make([dynamic]int, 0, len(atlas_page.mods), context.temp_allocator)
	for m, i in atlas_page.mods {
		if q != "" {
			hay := strings.to_lower(strings.join({m.id, m.name, m.status, m.description}, " ", context.temp_allocator), context.temp_allocator)
			if !strings.contains(hay, q) do continue
		}
		append(&out, i)
	}
	return out[:]
}

@(private = "file")
sp_mods_step :: proc(d: int) {
	vis := sp_mods_visible()
	if len(vis) == 0 do return
	sel := sp_mods_find_selected()
	at := -1
	for i, k in vis do if i == sel do at = k
	next := at < 0 ? (d > 0 ? 0 : len(vis) - 1) : clamp(at + d, 0, len(vis) - 1)
	sp_mods_select_idx(vis[next])
	sp_md_selected()
}

@(private = "file")
sp_mod_status_col :: proc(m: core.Atlas_Wire_Mod) -> core.Rgba {
	th := theme()
	if m.status == "disabled_blame" || m.status == "error" || m.status == "out_of_band" do return th.error
	if atlas_mod_is_pending(m) do return th.waiting
	return m.status == "loaded" ? th.done : th.text_muted
}

@(private = "file")
sp_mod_status_label :: proc(m: core.Atlas_Wire_Mod) -> string {
	if m.status == "" do return "unknown"
	if atlas_mod_is_pending(m) && m.status != "pending_approval" && m.status != "out_of_band" do return fmt.tprintf("%s (update)", m.status)
	return m.status
}

sp_section_mods :: proc(w: f32) {
	th := theme()
	atlas_res_ensure(.Mods)
	atlas_res_ensure(.Overview)
	sp_mods_switches(w)

	// Toolbar: Run check, Reload all, Restart without mods (or Resume mods while they are paused)
	mods_slot := &atlas_page.res[.Mods]
	restarting := atlas_op_in_flight(.Mod_Restart_Safe)
	asking := sp_md_confirm_shown(SP_MODS_RESTART_CONFIRM)
	paused := state.settings.mods_paused
	{
		checking := atlas_op_in_flight(.Mod_Check)
		chk_lbl := checking ? "Checking…" : "Run check"
		safe_lbl := restarting ? "Stopping…" : "Restart without mods"
		third := paused ? "Resume mods" : safe_lbl
		summary := sp_pol.mod_check_done ? sp_pol.mod_check_summary : ""
		loading := mods_slot.loaded && atlas_load_show_header(mods_slot.load)
		mws := [5]f32{sp_ex_btn_w(chk_lbl), sp_ex_btn_w("Reload all"), sp_ex_btn_w(third), summary != "" ? min(w, text_w(summary, FONT_UI_SMALL) + px(2 * (SP_1 + 2))) : 0, loading ? text_w("Loading…", FONT_UI_SMALL) : 0}
		for r in ui_flow_rows(mws[:], w, px(SP_2)) {
			if clay.UI()({layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					switch idx {
					case 0: sp_ex_btn(clay.ID("sp_mod_check"), chk_lbl, {kind = .Mod_Run_Check}, disabled = checking, max_w = w, tip = "Check every mod's files against what you approved")
					case 1: sp_ex_btn(clay.ID("sp_mod_reload_all"), "Reload all", {kind = .Mod_Reload_All}, max_w = w)
					case 2:
						if paused do sp_ex_btn(clay.ID("sp_mod_resume"), "Resume mods", {kind = .Mod_Resume}, primary = true, max_w = w, tip = "Mods are paused: run them again")
						else do sp_ex_btn(clay.ID("sp_mod_safe"), safe_lbl, {kind = .Mod_Restart_Start}, warn = true, active = asking, disabled = restarting, max_w = w, tip = "Pause every mod and stop its host")
					case 3: if summary != "" do ui_badge(clip(summary, w, FONT_UI_SMALL), sp_pol.mod_check_oob == 0 ? th.done : th.waiting)
					case 4: if loading do clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
					}
				}
			}
		}
		if asking && !paused do sp_mods_restart_confirm(w, restarting)
	}
	atlas_res_err(.Mods, "mods", w)

	md := sp_md_begin(w, {step = sp_mods_step, filter = &sp_mods.search, filter_text = clay.ID("sp_mods_q_text"), filter_box = clay.ID("sp_mods_q_box")})
	if sp_md_row(md) {
		sel := sp_mods_find_selected()
		if sp_md_list(md) {
			qbox := clay.ID("sp_mods_q_box")
			ui_hit_reg(qbox, Hit_Spage_Ex{kind = .Mod_Search_Box})
			ui_text_input({box_id = qbox, text_id = clay.ID("sp_mods_q_text"), field = &sp_mods.search, placeholder = "Filter mods…", focused = sp_field_focused(&sp_mods.search), width = md.list_inner_w, height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})
			vis := sp_mods_visible()
			clay.TextDynamic(fmt.tprintf("INSTALLED LUA MODS (%d)", len(atlas_page.mods)), txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
			if sp_md_scroll(.List) {
				if len(atlas_page.mods) == 0 {
					if !mods_slot.loaded && mods_slot.load.async.active do empty_state("Loading…", "", md.list_inner_w)
					else if mods_slot.loaded || mods_slot.load.err == "" do empty_state("No Lua mods installed yet", "", md.list_inner_w)
				} else if len(vis) == 0 {
					empty_state("No matching mods", "Clear the filter to see them all.", md.list_inner_w)
				}
				row_inner := max(px(60), md.list_inner_w - px(2 * SP_2))
				for i in vis {
					m := atlas_page.mods[i]
					rid := clay.ID("sp_mod_row", u32(i))
					hit := Hit_Spage_Ex{kind = .Mod_Select, idx = i}
					ui_hit_reg(rid, hit)
					bg, _ := overlay(rid, i == sel, ui_hover == Hit(hit))
					if clay.UI(rid)({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}, childGap = pu(2), layoutDirection = .TopToBottom},
						backgroundColor = bg,
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					}) {
						status := sp_mod_status_label(m)
						sw := min(text_w(status, FONT_UI_SMALL) + px(2 * (SP_1 + 2)), row_inner * 0.5)
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							clay.TextDynamic(clip(m.name != "" ? m.name : m.id, max(px(50), row_inner - sw - px(SP_1)), WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
							spacer()
							ui_badge(status, sp_mod_status_col(m), max_w = row_inner * 0.5)
						}
						sub := fmt.tprintf("v%s · %d %s", m.version != "" ? m.version : "0", m.errors, m.errors == 1 ? "error" : "errors")
						clay.TextDynamic(clip(sub, row_inner, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
					}
					if i == sel do sp_md_keep_selected(rid)
				}
			}
		}
		if sp_md_detail(md, sel >= 0 ? atlas_page.mods[sel].id : "") {
			if sel < 0 {
				sp_md_header(md, "Lua mods")
				if sp_md_scroll(.Detail, SP_2) {
					el, _ := wrap_clip("Mods you install show here, with what each may do.", md.detail_inner_w, 2, FONT_UI_SMALL)
					clay.TextDynamic(el, txt_wrap(th.text_muted, FONT_UI_SMALL))
				}
			} else {
				m := atlas_page.mods[sel]
				busy := atlas_mod_mutating(m.id)
				a := atlas_mod_actions(m)
				acts := make([dynamic]Sp_Md_Action, 0, 5, context.temp_allocator)
				if a.approve != "" do append(&acts, Sp_Md_Action{id = clay.ID("sp_mod_ok"), label = busy ? "Updating…" : a.approve, hit = {kind = .Mod_Approve, idx = sel}, primary = true, disabled = busy, tip = a.approve == "Approve" ? "Approve this version and what it may do" : "Run this mod again"})
				if a.disable do append(&acts, Sp_Md_Action{id = clay.ID("sp_mod_dis"), label = "Disable", hit = {kind = .Mod_Disable, idx = sel}, disabled = busy})
				append(&acts, Sp_Md_Action{id = clay.ID("sp_mod_rev"), label = "Revert", hit = {kind = .Mod_Revert, idx = sel}, disabled = busy, tip = "Back to the version you last approved"})
				if a.reload do append(&acts, Sp_Md_Action{id = clay.ID("sp_mod_rel"), label = "Reload", hit = {kind = .Mod_Reload, idx = sel}, disabled = busy})
				if atlas_page.overview.paths.mods_dir != "" && m.id != "" do append(&acts, Sp_Md_Action{id = clay.ID("sp_mod_view"), label = "View init.lua", hit = {kind = .Mod_View_Code, idx = sel}})
				badges := []Sp_Md_Badge{{sp_mod_status_label(m), sp_mod_status_col(m)}, {m.version != "" ? fmt.tprintf("v%s", m.version) : "", th.text_muted}}
				sp_md_header(md, m.name != "" ? m.name : m.id, badges, acts[:])
				if sp_md_scroll(.Detail, SP_2) do sp_mod_detail_view(m, md.detail_inner_w)
			}
		}
	}
}

// The Lua mods switches (their registry rows, as page items: keyboard, search), in one compact row:
// whatever sits above the panes takes height from both, and a short window has little.
@(private = "file")
sp_mods_switches :: proc(w: f32) {
	th := theme()
	ids := [2]string{"mods_enabled", "mod_allow_hide_rows"}
	ons := [2]bool{state.settings.mods_enabled, state.settings.mod_allow_hide_rows}
	ws: [2]f32
	for id, i in ids {
		s := core.setting_by_id(id)
		if s == nil do continue
		ws[i] = px(SWITCH_W + 4 + SP_2) + text_w(core.setting_label(s), FONT_UI_SMALL)
		for b in sp_badges(s) do if b != "" do ws[i] += text_w(b, FONT_UI_SMALL) + px(2 * (SP_1 + 2) + SP_2)
	}
	for r in ui_flow_rows(ws[:], w, px(SP_4)) {
		if clay.UI()({layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, childGap = pu(SP_4), childAlignment = {y = .Center}}}) {
			for i in r[0] ..< r[1] {
				s := core.setting_by_id(ids[i])
				if s == nil do continue
				stack := ws[i] > w // too narrow for the badges beside it: under it
				if clay.UI()({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}, childGap = pu(stack ? SP_1 : SP_2), childAlignment = {y = .Center}, layoutDirection = stack ? .TopToBottom : .LeftToRight}}) {
					if clay.UI()({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
						sp_switch(sp_item({do_ = .Toggle_Setting, action = s.id}), ons[i])
						clay.TextDynamic(clip(core.setting_label(s), max(px(40), w - px(SWITCH_W + 4 + SP_2)), FONT_UI_SMALL), txt_single(th.text, FONT_UI_SMALL))
					}
					for b in sp_badges(s) do if b != "" do ui_badge(b, th.text_muted, max_w = w)
				}
			}
		}
	}
}

// The inline confirmation under the toolbar, beside Restart without mods.
@(private = "file")
sp_mods_restart_confirm :: proc(w: f32, busy: bool) {
	th := theme()
	if clay.UI(clay.ID("sp_mod_safe_confirm"))({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_2), layoutDirection = .TopToBottom},
		backgroundColor = cc(with_alpha(th.error, 0.10)),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(with_alpha(th.error, 0.6)), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		lines, _ := wrap_clip("Pause every Lua mod and stop its host now? Mods stay paused until you click Resume mods here.", w - px(2 * SP_2), 3)
		clay.TextDynamic(lines, txt_wrap(th.text))
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			sp_ex_btn(clay.ID("sp_mod_safe_ok"), busy ? "Stopping…" : "Restart without mods", {kind = .Mod_Restart_Confirm}, warn = true, disabled = busy)
			sp_ex_btn(clay.ID("sp_mod_safe_no"), "Cancel", {kind = .Md_Confirm_Cancel}, disabled = busy, tip = "Esc")
		}
	}
}

@(private = "file")
sp_mod_detail_view :: proc(m: core.Atlas_Wire_Mod, inner: f32) {
	th := theme()
	if m.description != "" {
		dl, _ := wrap_clip(m.description, inner, 20, FONT_UI_SMALL)
		clay.TextDynamic(dl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
	}
	if m.last_error != "" {
		el, _ := wrap_clip(m.last_error, inner, 20, FONT_UI_SMALL)
		clay.TextDynamic(el, txt_wrap(th.error, FONT_UI_SMALL))
	}
	// exec, held or waiting for approval: said in words, not only as a capability's name
	if warn := core.mod_cap_warning(m.pending_caps, m.caps); warn != "" {
		wl, _ := wrap_clip(warn, inner, 2, FONT_UI_SMALL)
		clay.TextDynamic(wl, txt_wrap(th.error, FONT_UI_SMALL))
	}
	caps := atlas_join_csv(m.caps)
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), layoutDirection = .TopToBottom}}) {
		sp_fact_row("Id", m.id, inner)
		sp_fact_row("May do", caps != "" ? caps : "Nothing beyond the basics", inner)
		sp_fact_row("Waiting for approval", atlas_join_csv(m.pending_caps), inner)
		sp_fact_row("Errors", fmt.tprintf("%d", m.errors), inner)
		sp_fact_row("Uses", m.use_count > 0 ? fmt.tprintf("%d", m.use_count) : "", inner)
		sp_fact_row("Last used", sp_day_label(m.last_used_ts), inner)
		sp_fact_row("First seen", sp_day_label(m.first_seen_ts), inner)
		sp_fact_row("Created by", m.created_by, inner)
		sp_fact_row("Claim", m.claim, inner)
		sp_fact_row("Metric", m.metric, inner)
		sp_fact_row("Runs in", m.host_mode, inner)
	}
}

// The .Mods controls (sp_pol_mod_click passes them on).
sp_mods_click :: proc(h: Hit_Spage_Ex) -> bool {
	#partial switch h.kind {
	case .Mod_Search_Box:
		sp_focus_field(&sp_mods.search, clay.ID("sp_mods_q_text"), clay.ID("sp_mods_q_box"))
	case .Mod_Select:
		sp_mods_select_idx(h.idx)
		sp_md_selected()
	case .Mod_Approve:   atlas_mods_click({what = .Mod_Approve, idx = h.idx})
	case .Mod_Disable:   atlas_mods_click({what = .Mod_Disable, idx = h.idx})
	case .Mod_Revert:    atlas_mods_click({what = .Mod_Revert, idx = h.idx})
	case .Mod_Reload:    atlas_mods_click({what = .Mod_Reload, idx = h.idx})
	case .Mod_View_Code: atlas_mods_click({what = .Mod_View_Code, idx = h.idx})
	case .Mod_Reload_All: atlas_mods_click({what = .Mod_Reload_All})
	case .Mod_Restart_Start:
		if !atlas_op_in_flight(.Mod_Restart_Safe) do sp_md_confirm_open(SP_MODS_RESTART_CONFIRM)
	case .Mod_Restart_Confirm:
		if !sp_md_confirm_shown(SP_MODS_RESTART_CONFIRM) do break
		sp_md_confirm_close()
		atlas_mods_restart_safe()
	case .Mod_Resume:
		ui_do_checked(core.Set_Mods_Paused{paused = false}, "Resume mods")
		atlas_overview_refresh()
	case:
		return false
	}
	return true
}
