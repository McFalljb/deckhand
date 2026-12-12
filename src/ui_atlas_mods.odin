package main

// Atlas Mods tab & pending mod review cards.

import "core:fmt"
import "core:strings"
import "core"
import clay "../build/clay-odin"

atlas_mods_refresh :: proc(force := false) {
	atlas_res_refresh(.Mods, force)
}

atlas_mods_apply :: proc(r: core.Result) {
	wire: core.Atlas_Wire_Mod_List
	if ok, _ := atlas_res_decode(.Mods, r, &wire, "mods"); ok {
		atlas_page.mods = wire.mods
	}
}

atlas_mod_is_pending :: proc(m: core.Atlas_Wire_Mod) -> bool {
	return m.status == "pending_approval" || len(m.pending_caps) > 0 || m.status == "out_of_band"
}

// What a mod's buttons offer: Approve (a pending change) or Enable (a disabled mod with an approved
// hash), Disable (not disabled yet), Reload (loaded); Revert always.
Atlas_Mod_Actions :: struct {
	approve: string, // "Approve", "Enable" or "" (none)
	disable: bool,
	reload:  bool,
}

atlas_mod_actions :: proc(m: core.Atlas_Wire_Mod) -> Atlas_Mod_Actions {
	a: Atlas_Mod_Actions
	disabled := m.status == "disabled" || m.status == "disabled_blame"
	if atlas_mod_is_pending(m) do a.approve = "Approve"
	else if disabled && m.hash != "" do a.approve = "Enable"
	a.disable = !disabled
	a.reload = m.status == "loaded"
	return a
}

// Restart without mods (core.Restart_Without_Mods): every mod paused, their hosts stopped. Settings
// asks first, inline beside its button (sp_section_mods); this runs it once confirmed.
atlas_mods_restart_safe :: proc() {
	if atlas_op_in_flight(.Mod_Restart_Safe) do return
	_ = atlas_op_start(.Mod_Restart_Safe, core.Restart_Without_Mods{})
}

atlas_mod_card :: proc(m: core.Atlas_Wire_Mod, i: int, w: f32, ns: string) {
	th := theme()
	mutating := atlas_mod_mutating(m.id)
	has_pending := atlas_mod_is_pending(m)
	blamed := m.status == "disabled_blame" || m.status == "error" || m.status == "out_of_band"
	bcol := blamed ? th.error : (has_pending ? th.waiting : th.border)
	scol := blamed ? th.error : (has_pending ? th.waiting : (m.status == "loaded" ? th.done : th.text_muted))
	if clay.UI(clay.ID(fmt.tprintf("atlas_%s_mod", ns), u32(i)))(atlas_card_cfg(SP_2, SP_1, border_col = bcol)) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			title := m.name != "" ? m.name : m.id
			clay.TextDynamic(clip(title, max(px(60), w - px(180)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
			status_label := has_pending && m.status != "pending_approval" && m.status != "out_of_band" ? fmt.tprintf("%s (update)", m.status) : m.status
			ui_badge(status_label != "" ? status_label : "unknown", scol)
			spacer()
			ver_s := fmt.tprintf("v%s · %d err", m.version != "" ? m.version : "0", m.errors)
			clay.TextDynamic(ver_s, txt_single(th.text_muted, FONT_UI_SMALL))
		}
		caps_s := atlas_join_csv(has_pending && len(m.pending_caps) > 0 ? m.pending_caps : m.caps)
		if caps_s != "" {
			clay.TextDynamic(clip(fmt.tprintf("Capabilities: %s", caps_s), max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
		}
		if warn := core.mod_cap_warning(m.pending_caps, m.caps); warn != "" {
			clay.TextDynamic(clip(warn, max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
		}
		if m.claim != "" || m.metric != "" {
			cm := m.claim != "" && m.metric != "" ? fmt.tprintf("Claim: %s · Metric: %s", m.claim, m.metric) : (m.claim != "" ? m.claim : m.metric)
			clay.TextDynamic(clip(cm, max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
		}
		if m.last_error != "" {
			clay.TextDynamic(clip(m.last_error, max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
		}
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			if atlas_page.overview.paths.mods_dir != "" && m.id != "" {
				atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_mview", ns), u32(i)), "View init.lua", {what = .Mod_View_Code, idx = i})
			}
			if mutating {
				atlas_updating_label()
			} else {
				acts := atlas_mod_actions(m)
				if acts.approve != "" {
					atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_mok", ns), u32(i)), acts.approve, {what = .Mod_Approve, idx = i}, active = true)
				}
				if acts.disable {
					atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_mdis", ns), u32(i)), "Disable", {what = .Mod_Disable, idx = i})
				}
				atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_mrev", ns), u32(i)), "Revert", {what = .Mod_Revert, idx = i})
				if acts.reload {
					atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_mrel", ns), u32(i)), "Reload", {what = .Mod_Reload, idx = i})
				}
			}
		}
	}
}

atlas_mod_disable_done :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	wire: struct {warning: string}
	if !atlas_decode_temp(r.data, &wire) || wire.warning == "" do return false
	toast_show(wire.warning, err = true)
	return true
}

atlas_mods_click :: proc(h: Hit_Atlas) -> bool {
	#partial switch h.what {
	case .Mod_Reload_All:
		ui_do_checked(core.Mod_Reload{}, "Reload mods")
		atlas_mods_refresh()
		atlas_overview_refresh()
	case .Mod_Restart_Safe:
		atlas_mods_restart_safe()
	case .Mod_Approve:
		if h.idx >= 0 && h.idx < len(atlas_page.mods) {
			m := atlas_page.mods[h.idx]
			mid := strings.clone(m.id, context.temp_allocator)
			_ = atlas_op_start(.Mod_Approve, core.Mod_Approve{id = mid, hash = m.hash}, key = mid)
		}
	case .Mod_Disable:
		if h.idx >= 0 && h.idx < len(atlas_page.mods) {
			m := atlas_page.mods[h.idx]
			mid := strings.clone(m.id, context.temp_allocator)
			_ = atlas_op_start(.Mod_Disable, core.Mod_Disable{id = mid}, key = mid)
		}
	case .Mod_Revert:
		if h.idx >= 0 && h.idx < len(atlas_page.mods) {
			m := atlas_page.mods[h.idx]
			mid := strings.clone(m.id, context.temp_allocator)
			_ = atlas_op_start(.Mod_Revert, core.Mod_Revert{id = mid}, key = mid)
		}
	case .Mod_Reload:
		if h.idx >= 0 && h.idx < len(atlas_page.mods) {
			ui_do_checked(core.Mod_Reload{id = atlas_page.mods[h.idx].id}, "Reload mod")
			atlas_mods_refresh()
			atlas_overview_refresh()
		}
	case .Mod_View_Code:
		if h.idx >= 0 && h.idx < len(atlas_page.mods) && atlas_page.overview.paths.mods_dir != "" {
			id := atlas_page.mods[h.idx].id
			atlas_open_file_path(fmt.tprintf("%s/%s/init.lua", atlas_page.overview.paths.mods_dir, id), fmt.tprintf("%s/init.lua", id))
		}
	case:
		return false
	}
	return true
}
