package main

// Atlas Activity & Audit tab: live safety meters, emergency pauses, Settings deep-link,
// adopted/removed backups, dismissed suggestions, and Change Log (with kind filter & bulk Undo since…).

import "base:runtime"
import "core:fmt"
import "core:path/filepath"
import "core:strings"
import "core:time"
import "core"
import clay "../build/clay-odin"

// The Change Log's kind chips: each val is a kind ledger_list takes (core.ledger_kind_parse; "" =
// all). Rules are recorded as prompt changes.
@(rodata)
ATLAS_LEDGER_KINDS := [6]struct{ val, label: string }{
	{"", "All"},
	{"memory", "memory"},
	{"prompt", "rules & prompts"},
	{"skill", "skill"},
	{"policy", "policy"},
	{"mod", "mod"},
}

@(rodata)
ATLAS_BULK_UNDO_WINDOWS := [3]struct{ label: string, secs: i64 }{
	{"Last 1h", 3600},
	{"Last 24h", 86400},
	{"Last 7d", 7 * 86400},
}

Atlas_Adopt_Restore_Req :: struct {
	id:                   string, // heap
	source_path:          string, // heap
	dest_path:            string, // heap
	remove_deckhand_copy: bool,
	force_overwrite:      bool,
	from_confirm:         bool,
}

// ---- Ledger, Rejections, Adoptions, Curator ----

atlas_ledger_apply :: proc(r: core.Result) {
	wire: core.Atlas_Wire_Ledger_List
	if ok, _ := atlas_res_decode(.Ledger, r, &wire, "ledger"); ok {
		atlas_page.led_changes = wire.changes
		atlas_page.led_list_stale = false
	}
}

atlas_ledger_check :: proc() {
	if atlas_op_in_flight(.Ledger_Check) do return
	_ = atlas_op_start(.Ledger_Check, core.Ledger_Check{})
}

atlas_ledger_check_done :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	wire: core.Atlas_Wire_Ledger_Check
	if atlas_decode_temp(r.data, &wire) {
		oob := max(0, wire.checked - wire.clean)
		atlas_page.led_oob_count = oob
		atlas_page.led_checked = true
		if oob == 0 {
			toast_show(fmt.tprintf("Integrity OK (%d checked)", wire.checked))
		} else {
			toast_show(fmt.tprintf("%d out-of-band edit(s) found", oob), err = true)
		}
	}
	return true
}

atlas_ledger_undo :: proc(change_id: u64, from_weekly := false) -> bool {
	if change_id == 0 || atlas_op_in_flight(.Ledger_Undo, uval = change_id) do return false
	return atlas_op_start(.Ledger_Undo, core.Ledger_Undo{change_id = change_id}, arg1 = from_weekly ? "weekly" : "", uval = change_id)
}

// A restore can precede a failed ledger commit. Drop claims that cannot survive a failed
// reread, and supersede pre-Undo requests even if the user has moved to another view.
atlas_ledger_undo_refresh :: proc() {
	atlas_page.overview.receipts = {}
	atlas_page.overview.verifying = nil
	atlas_page.overview.weekly_learned = nil
	// Once the list is gone its timestamps can no longer validate a draft or preview.
	atlas_drawer_clear_if(Atlas_Drawer_Case_Issue)
	if !atlas_op_in_flight(.Fix_Session_Open) do atlas_drawer_clear_if(Atlas_Drawer_Fix_Session)
	atlas_cases.list = {}
	atlas_page.res[.Cases].loaded = false
	atlas_page.led_changes = nil
	atlas_page.res[.Ledger].loaded = false
	atlas_page.led_checked = false

	// Keep the active tab's usual refresh, including Overview. Memory handles its own
	// refresh so a draft search is never submitted by an Undo.
	if atlas_page.tab == .Memory {
		atlas_overview_refresh(force = true)
	} else {
		atlas_refresh_all(force = true)
	}
	if atlas_page.tab != .Insights do atlas_res_refresh(.Cases, force = true)
	if atlas_page.tab != .History_Safety && atlas_page.tab != .Skills_Rules do atlas_res_refresh(.Ledger, force = true)
	if settings_page_shown() && atlas_page.tab != .Skills_Rules do atlas_res_refresh(.Policies, force = true)
	atlas_memory_after_undo()
}

atlas_ledger_undo_done :: proc(_: Atlas_Op_Kind, _: core.Result, _, _, _: string, change_id: u64, _: bool) -> bool {
	toast_show(fmt.tprintf("Reverted change #%d", change_id))
	return true
}

// The reply's counts: nothing undone says so; refused restores are counted.
atlas_ledger_bulk_undo_done :: proc(_: Atlas_Op_Kind, r: core.Result, _, arg1, _: string, _: u64, _: bool) -> bool {
	atlas_drawer_clear_if(Atlas_Drawer_Ledger_Bulk_Undo)
	lbl := arg1 != "" ? arg1 : "selected window"
	wire: struct {
		undone:  int,
		skipped: []string,
	}
	_ = atlas_decode_temp(r.data, &wire)
	skipped := len(wire.skipped) > 0 ? fmt.tprintf(", %d skipped", len(wire.skipped)) : ""
	if wire.undone == 0 {
		toast_show(fmt.tprintf("Nothing to undo in %s%s", lbl, skipped))
	} else {
		toast_show(fmt.tprintf("Undid %d change%s (%s)%s", wire.undone, wire.undone == 1 ? "" : "s", lbl, skipped))
	}
	return true
}

@(private = "file")
atlas_fmt_local_ts :: proc(unix_s: i64) -> string {
	if unix_s <= 0 do return ""
	c, _ := core.unix_to_local(unix_s)
	return fmt.tprintf("%04d-%02d-%02d %02d:%02d", c.year, c.month, c.day, c.hour, c.minute)
}

atlas_rejections_refresh :: proc(force := false) {
	atlas_res_refresh(.Rejections, force)
}

atlas_rejections_apply :: proc(r: core.Result) {
	wire: core.Atlas_Wire_Rejection_List
	ok, a := atlas_res_decode(.Rejections, r, &wire, "dismissed suggestions")
	if !ok do return
	list := make([dynamic]core.Atlas_Wire_Rejection, len(wire.entries), len(wire.entries), a)
	copy(list[:], wire.entries)
	atlas_page.rejections = list
}

atlas_rejection_restore_done :: proc(_: Atlas_Op_Kind, _: core.Result, key, _, _: string, _: u64, _: bool) -> bool {
	for rej, i in atlas_page.rejections {
		if rej.id == key {
			ordered_remove(&atlas_page.rejections, i)
			break
		}
	}
	return false
}

atlas_adoptions_refresh :: proc(force := false) {
	atlas_res_refresh(.Adoptions, force)
}

atlas_adoptions_apply :: proc(r: core.Result) {
	wire: core.Atlas_Wire_Adoption_List
	if ok, _ := atlas_res_decode(.Adoptions, r, &wire, "adoptions"); ok {
		atlas_page.adoptions = wire.adoptions
	}
}

atlas_curator_run :: proc() {
	if atlas_op_in_flight(.Curator_Run) do return
	_ = atlas_op_start(.Curator_Run, core.Curator_Report{apply_archival = false})
}

atlas_curator_done :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	atlas_curator_res_apply(r) // the routing table is this report's
	msg := "Curator report generated"
	wire: core.Atlas_Wire_Curator_Report
	if atlas_decode_temp(r.data, &wire) {
		msg = fmt.tprintf("Curator report ready (%d stale skill candidate(s))", wire.skills_summary.stale_candidates)
	}
	toast_show(msg)
	return true
}

// ---- Adoption restore async flow (Client_Async + Atlas_Drawer_Adopt_Restore) ----

atlas_adopt_confirm_set :: proc(id, source_path, dest_path: string, remove_copy, force_overwrite: bool) {
	heap := runtime.heap_allocator()
	id_t := strings.clone(id, context.temp_allocator)
	src_t := strings.clone(source_path, context.temp_allocator)
	dst_t := strings.clone(dest_path, context.temp_allocator)
	atlas_drawer_set(Atlas_Drawer_Adopt_Restore{
		id                   = strings.clone(id_t, heap),
		source_path          = strings.clone(src_t, heap),
		dest_path            = strings.clone(dst_t, heap),
		remove_deckhand_copy = remove_copy,
		force_overwrite      = force_overwrite,
	})
}

atlas_adopt_restore_op_clear :: proc(abandon := false) {
	client_async_drop(&atlas_page.adopt_restore_async, abandon = abandon)
	atlas_load_str_set(&atlas_page.adopt_restore_req.id, "")
	atlas_load_str_set(&atlas_page.adopt_restore_req.source_path, "")
	atlas_load_str_set(&atlas_page.adopt_restore_req.dest_path, "")
	atlas_page.adopt_restore_req.remove_deckhand_copy = false
	atlas_page.adopt_restore_req.force_overwrite = false
	atlas_page.adopt_restore_req.from_confirm = false
}

@(private = "file")
atlas_adoption_restore_start :: proc(id, source_path, dest_path: string, remove_copy, force_overwrite, from_confirm: bool) {
	if id == "" || atlas_page.adopt_restore_async.active do return
	id_t := strings.clone(id, context.temp_allocator)
	src_t := strings.clone(source_path, context.temp_allocator)
	dst_t := strings.clone(dest_path, context.temp_allocator)
	atlas_load_str_set(&atlas_page.adopt_restore_req.id, id_t)
	atlas_load_str_set(&atlas_page.adopt_restore_req.source_path, src_t)
	atlas_load_str_set(&atlas_page.adopt_restore_req.dest_path, dst_t)
	atlas_page.adopt_restore_req.remove_deckhand_copy = remove_copy
	atlas_page.adopt_restore_req.force_overwrite = force_overwrite
	atlas_page.adopt_restore_req.from_confirm = from_confirm
	r, ready, err := client_async_start(&atlas_page.adopt_restore_async, core.Adoption_Restore{
		id                   = id_t,
		remove_deckhand_copy = remove_copy,
		force_overwrite      = force_overwrite,
	})
	if err != "" {
		atlas_adopt_restore_op_clear(abandon = false)
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_adopt_restore_op_clear(abandon = false)
		atlas_adoption_restore_apply(r, id_t, src_t, dst_t, remove_copy, force_overwrite, from_confirm)
	}
}

atlas_adoption_restore_apply :: proc(r: core.Result, id, source_path, dest_path: string, remove_copy, force_overwrite, from_confirm: bool) {
	if r.ok {
		if r.pending {
			toast_show("Could not restore adopted item — background core reply did not finish", err = true)
			return
		}
		base := filepath.base(source_path)
		msg := remove_copy ? fmt.tprintf("Restored %s and removed Deckhand copy", base) : (dest_path == "" ? fmt.tprintf("Restored %s", base) : fmt.tprintf("Restored original %s", base))
		if from_confirm do atlas_drawer_clear_if(Atlas_Drawer_Adopt_Restore)
		toast_show(msg)
		atlas_res_invalidate({.Adoptions, .Instructions, .Skills})
		atlas_refresh_all()
	} else if !force_overwrite && strings.contains(r.error, "already exists at source_path") {
		if ac, ok := &atlas_page.drawer.(Atlas_Drawer_Adopt_Restore); from_confirm && ok && ac.id == id {
			ac.force_overwrite = true
		} else if atlas_drawer_can_replace(Atlas_Drawer_Adopt_Restore) {
			atlas_adopt_confirm_set(id, source_path, dest_path, remove_copy = remove_copy, force_overwrite = true)
		} else {
			toast_show(r.error, err = true)
		}
		app.redraw = true
	} else {
		toast_show(r.error != "" ? r.error : "Could not restore adopted item", err = true)
	}
}

atlas_adopt_restore_poll :: proc() -> bool {
	status, r := client_async_poll(&atlas_page.adopt_restore_async, ATLAS_ACTION_TIMEOUT)
	if status == .Idle || status == .Pending do return false
	id := strings.clone(atlas_page.adopt_restore_req.id, context.temp_allocator)
	src := strings.clone(atlas_page.adopt_restore_req.source_path, context.temp_allocator)
	dst := strings.clone(atlas_page.adopt_restore_req.dest_path, context.temp_allocator)
	rm := atlas_page.adopt_restore_req.remove_deckhand_copy
	force_ow := atlas_page.adopt_restore_req.force_overwrite
	from_conf := atlas_page.adopt_restore_req.from_confirm
	atlas_adopt_restore_op_clear(abandon = false)
	#partial switch status {
	case .Done:
		atlas_adoption_restore_apply(r, id, src, dst, rm, force_ow, from_conf)
	case .Lost:
		toast_show(LOST_NOTE, err = true)
	case .Timed_Out:
		atlas_drawer_clear_if(Atlas_Drawer_Adopt_Restore)
		toast_show("Still running in the background — refreshing")
		atlas_refresh_all()
	}
	return true
}

// ---- Activity & Audit tab layout ----

atlas_tab_history_safety :: proc(w: f32) {
	th := theme()
	ov := &atlas_page.overview
	ov_slot := &atlas_page.res[.Overview]
	rc := &ov.review_circuit
	mc := &ov.mod_circuit
	bud := &ov.review_budget

	// Live Safety Meters & Emergency Controls Card (static config lives in Settings → Atlas & Learning)
	if clay.UI(clay.ID("atlas_safety_card"))(atlas_card_cfg(SP_3, SP_2, border_col = (rc.tripped || mc.tripped) ? th.error : th.border)) {
		card_inner := max(px(80), w - px(2 * SP_3))
		{
			btn_lbl := "Configure in Settings →"
			show_ld := (!ov_slot.loaded && ov_slot.load.async.active) || (ov_slot.loaded && atlas_load_show_header(ov_slot.load))
			hws := make([dynamic]f32, 0, 3, context.temp_allocator)
			append(&hws, text_w("Live Safety Meters & Emergency Controls", WEIGHT_BOLD))
			if show_ld do append(&hws, text_w("Loading…", FONT_UI_SMALL))
			btn_idx := len(hws)
			append(&hws, atlas_pill_w(btn_lbl))
			hrows := ui_flow_rows(hws[:], card_inner, px(SP_2))
			for r in hrows {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == btn_idx && len(hrows) == 1 do spacer()
						if idx == 0 {
							clay.Text("Live Safety Meters & Emergency Controls", txt_single(th.text, WEIGHT_BOLD))
						} else if show_ld && idx == 1 {
							clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
						} else {
							atlas_pill_btn(clay.ID("atlas_act_settings"), btn_lbl, {what = .Open_Atlas_Settings})
						}
					}
				}
			}
		}
		atlas_wrap_text("Configure learning toggles, review & investigator models, safety dials, and budgets in Settings → Atlas & Learning.", card_inner, th.text_muted, 2)
		atlas_res_err(.Overview, "Atlas overview", card_inner)

		if prov_err := atlas_review_provider_err(); prov_err != "" {
			ui_err_line(prov_err, card_inner, max_lines = 2)
		}

		// 24h Review Token Budget (with link to edit cap in Settings)
		limit := bud.daily_limit > 0 ? bud.daily_limit : 50_000
		used := bud.used_24h
		bfrac := f32(used) / f32(max(limit, 1))
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), layoutDirection = .TopToBottom}}) {
			bud_s := fmt.tprintf("%s / %s tokens (%s left)", atlas_fmt_tokens(used), atlas_fmt_tokens(limit), atlas_fmt_tokens(bud.remaining))
			edit_w := atlas_pill_w("Edit cap →")
			rw := min(text_w(bud_s, FONT_UI_SMALL), max(px(40), card_inner * 0.45))
			lw := max(px(40), card_inner - rw - edit_w - px(2 * SP_2))
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.TextDynamic(clip("24h Review Token Budget", lw, FONT_UI_SMALL), txt_single(th.text_secondary, FONT_UI_SMALL))
				spacer()
				clay.TextDynamic(clip(bud_s, rw, FONT_UI_SMALL), txt_single(bfrac >= 0.9 ? th.waiting : th.text_muted, FONT_UI_SMALL))
				atlas_pill_btn(clay.ID("atlas_act_edit_cap"), "Edit cap →", {what = .Open_Atlas_Settings})
			}
			atlas_meter_bar(bfrac, bfrac >= 0.9 ? th.waiting : th.accent)
		}

		// 7d Undo Rate (30% breaker) or Inbox Dismiss Rate (75% breaker)
		worst_rate := max(rc.undo_rate, mc.undo_rate)
		rev_undo_tripped := rc.total_agent_changes >= 5 && rc.undo_rate > 0.30
		undo_tripped := rev_undo_tripped || mc.tripped || (rc.tripped && !rc.dismiss_tripped)
		if rc.dismiss_tripped && !undo_tripped {
			dpct_i := int(rc.dismiss_rate_pct + 0.5)
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), layoutDirection = .TopToBottom}}) {
				d_txt := fmt.tprintf("%d%% (%d/%d) — paused", dpct_i, rc.dismiss_dismissed_7d, rc.dismiss_decided_7d)
				rw := min(text_w(d_txt, FONT_UI_SMALL), card_inner * 0.45)
				lw := max(px(40), card_inner - rw - px(SP_2))
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					clay.TextDynamic(clip("7-day Inbox Dismiss Rate (75% auto-pause)", lw, FONT_UI_SMALL), txt_single(th.text_secondary, FONT_UI_SMALL))
					spacer()
					clay.TextDynamic(clip(d_txt, rw, FONT_UI_SMALL), txt_single(th.error, FONT_UI_SMALL))
				}
				atlas_meter_bar(f32(rc.dismiss_rate_pct / 75.0), th.error)
			}
		} else {
			pct_i := int(worst_rate * 100.0 + 0.5)
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), layoutDirection = .TopToBottom}}) {
				u_txt := undo_tripped ? fmt.tprintf("%d%% — paused", pct_i) : fmt.tprintf("%d%% / 30%%", pct_i)
				rw := min(text_w(u_txt, FONT_UI_SMALL), card_inner * 0.45)
				lw := max(px(40), card_inner - rw - px(SP_2))
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					clay.TextDynamic(clip("7-day Undo Rate (30% auto-pause)", lw, FONT_UI_SMALL), txt_single(th.text_secondary, FONT_UI_SMALL))
					spacer()
					clay.TextDynamic(clip(u_txt, rw, FONT_UI_SMALL), txt_single(undo_tripped ? th.error : (pct_i >= 20 ? th.waiting : th.text_muted), FONT_UI_SMALL))
				}
				atlas_meter_bar(f32(worst_rate / 0.30), undo_tripped ? th.error : (pct_i >= 20 ? th.waiting : th.done))
			}
		}

		// Emergency Pauses + Review last session trigger (wrapped via ui_flow_rows)
		{
			lp := state.settings.learning_paused || rc.tripped
			mp := state.settings.mods_paused || mc.tripped
			l_lbl := lp ? "Resume Learning" : "Pause Learning"
			m_lbl := mp ? "Resume Mods" : "Pause Mods"
			r_lbl := atlas_op_in_flight(.Review_Run) ? "Reviewing…" : "Review last session now"
			hsws := [3]f32{atlas_pill_w(l_lbl), atlas_pill_w(m_lbl), atlas_pill_w(r_lbl)}
			hsrows := ui_flow_rows(hsws[:], card_inner, px(SP_2))
			for r in hsrows {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == 2 && len(hsrows) == 1 do spacer()
						switch idx {
						case 0: atlas_pill_btn(clay.ID("atlas_card_pl"), l_lbl, {what = .Pause_Learning}, active = lp, warn = lp)
						case 1: atlas_pill_btn(clay.ID("atlas_card_pm"), m_lbl, {what = .Pause_Mods}, active = mp, warn = mp)
						case 2: atlas_pill_btn(clay.ID("atlas_hs_review"), r_lbl, {what = .Review_Run}, disabled = atlas_op_in_flight(.Review_Run))
						}
					}
				}
			}
		}
	}

	// Adopted & Removed Files & Skills
	ad_slot := &atlas_page.res[.Adoptions]
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Adopted & Removed Files & Skills", txt(th.text, WEIGHT_BOLD))
		if len(atlas_page.adoptions) > 0 do ui_badge(fmt.tprintf("%d", len(atlas_page.adoptions)), th.text_muted)
		if ad_slot.loaded && atlas_load_show_header(ad_slot.load) do clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
	}
	atlas_res_err(.Adoptions, "adoptions", w)
	if ac, ok := atlas_page.drawer.(Atlas_Drawer_Adopt_Restore); ok {
		c_inner := max(px(80), w - px(2 * SP_2))
		if clay.UI(clay.ID("atlas_ad_confirm_card"))(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.waiting, 0.12), border_col = with_alpha(th.waiting, 0.75))) {
			restoring := atlas_page.adopt_restore_async.active
			if ac.force_overwrite {
				clay.Text("Overwrite Existing File on Disk?", txt(th.waiting, WEIGHT_BOLD))
				atlas_wrap_text(fmt.tprintf("%s already exists on disk — overwrite it with the archived backup?", ac.source_path), c_inner, th.text, 3)
				if ac.remove_deckhand_copy && ac.dest_path != "" {
					atlas_wrap_text(fmt.tprintf("Will also permanently delete Deckhand copy: %s", ac.dest_path), c_inner, th.text_secondary, 2)
				}
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					spacer()
					atlas_pill_btn(clay.ID("atlas_ad_conf_no"), "Cancel", {what = .Adoption_Restore_Cancel})
					atlas_pill_btn(clay.ID("atlas_ad_conf_ok"), restoring ? "Restoring…" : "Overwrite & Restore", {what = .Adoption_Restore_Confirm}, active = !restoring, warn = !restoring)
				}
			} else {
				clay.Text("Confirm Restore & Remove Deckhand Copy", txt(th.waiting, WEIGHT_BOLD))
				atlas_wrap_text(fmt.tprintf("Permanently delete %s and restore %s?", ac.dest_path, ac.source_path), c_inner, th.text, 3)
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					spacer()
					atlas_pill_btn(clay.ID("atlas_ad_conf_no"), "Cancel", {what = .Adoption_Restore_Cancel})
					atlas_pill_btn(clay.ID("atlas_ad_conf_ok"), restoring ? "Restoring…" : "Confirm Restore & Remove", {what = .Adoption_Restore_Confirm}, active = !restoring, warn = !restoring)
				}
			}
		}
	}
	if len(atlas_page.adoptions) == 0 {
		if !ad_slot.loaded && ad_slot.load.async.active {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		} else if !ad_slot.loaded && ad_slot.load.err != "" {
			// Error already shown above.
		} else {
			clay.Text("No archived or removed files or skills. Adopting with “Archive native copy” or removing a skill saves a reversible backup here.", {textColor = cc(th.text_muted), fontId = FONT_UI_SMALL, wrapMode = .Words})
		}
	} else {
		for ad, i in atlas_page.adoptions {
			is_removed := ad.kind == "skill_removed" || ad.kind == "native_skill_removed"
			kind_lbl := ad.kind == "skill_removed" ? "removed skill" : (ad.kind == "native_skill_removed" ? "removed native" : (ad.kind != "" ? ad.kind : "adoption"))
			scol := ad.restored ? th.text_muted : (is_removed ? th.waiting : (ad.archived ? th.done : th.text_muted))
			st_lbl := ad.restored ? "Restored" : (is_removed ? "Removed" : (ad.archived ? "Archived" : "Copied"))
			if clay.UI(clay.ID("atlas_ad", u32(i)))(atlas_card_cfg(SP_2, SP_1)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					ui_badge(kind_lbl, th.accent)
					ui_badge(fmt.tprintf("%s · %s", ad.harness, ad.account), th.text_secondary)
					ui_badge(st_lbl, scol)
					spacer()
					if ad.ts > 0 do clay.TextDynamic(atlas_rel_ts(ad.ts), txt_single(th.text_muted, FONT_UI_SMALL))
				}
				clay.TextDynamic(clip(ad.source_path, max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text, FONT_UI_SMALL))
				if ad.dest_path != "" {
					clay.TextDynamic(clip(fmt.tprintf("→ %s", ad.dest_path), max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
				}
				if ad.archived && !ad.restored {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
						rest_this := atlas_page.adopt_restore_async.active && atlas_page.adopt_restore_req.id == ad.id
						if ad.dest_path == "" {
							atlas_pill_btn(clay.ID("atlas_ad_rest_keep", u32(i)), rest_this ? "Restoring…" : "Restore", {what = .Adoption_Restore_Keep, idx = i}, active = !rest_this)
						} else {
							atlas_pill_btn(clay.ID("atlas_ad_rest_keep", u32(i)), rest_this ? "Restoring…" : "Restore original", {what = .Adoption_Restore_Keep, idx = i}, active = !rest_this)
							atlas_pill_btn(clay.ID("atlas_ad_rest_rm", u32(i)), "Restore & remove Deckhand copy", {what = .Adoption_Restore_Remove, idx = i})
						}
					}
				}
			}
		}
	}

	// Dismissed patterns list
	rej_slot := &atlas_page.res[.Rejections]
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Dismissed Suggestions", txt(th.text, WEIGHT_BOLD))
		if len(atlas_page.rejections) > 0 do ui_badge(fmt.tprintf("%d", len(atlas_page.rejections)), th.text_muted)
		if rej_slot.loaded && atlas_load_show_header(rej_slot.load) do clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
	}
	atlas_res_err(.Rejections, "dismissed suggestions", w)
	if len(atlas_page.rejections) == 0 {
		if !rej_slot.loaded && rej_slot.load.async.active {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		} else if !rej_slot.loaded && rej_slot.load.err != "" {
			// Error already shown above.
		} else {
			atlas_wrap_text("Nothing hidden. Suggestions you dismiss appear here and can be restored anytime.", w, th.text_muted, 3)
		}
	} else {
		for rej, i in atlas_page.rejections {
			mutating := atlas_row_mutating(.Rejection_Restore, rej.id)
			if clay.UI(clay.ID("atlas_rej", u32(i)))(atlas_card_cfg(SP_2, SP_1)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					ui_badge(rej.target_surface != "" ? rej.target_surface : "suggestion", th.text_muted)
					clay.TextDynamic(clip(rej.summary != "" ? rej.summary : rej.signature, max(px(60), w - px(200)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
					spacer()
					if rej.created_ts > 0 do clay.TextDynamic(atlas_rel_ts(rej.created_ts), txt_single(th.text_muted, FONT_UI_SMALL))
					atlas_pill_btn(clay.ID("atlas_rej_rest", u32(i)), mutating ? "Updating…" : "Restore", {what = .Rejection_Restore, idx = i})
				}
				if rej.reason != "" {
					clay.TextDynamic(clip(fmt.tprintf("Reason: %s", rej.reason), max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
				}
			}
		}
	}

	// Change Log (Ledger) with kind filter chips & confirm-gated Undo since… bulk rollback
	led_slot := &atlas_page.res[.Ledger]
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Change Log", txt(th.text, WEIGHT_BOLD))
		if atlas_page.led_checked {
			ui_badge(atlas_page.led_oob_count == 0 ? "Clean" : fmt.tprintf("%d OOB", atlas_page.led_oob_count), atlas_page.led_oob_count == 0 ? th.done : th.waiting)
		}
		if led_slot.loaded && atlas_load_show_header(led_slot.load) do clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		spacer()
		atlas_pill_btn(clay.ID("atlas_led_check"), atlas_op_in_flight(.Ledger_Check) ? "Checking…" : "Check Integrity", {what = .Ledger_Check})
		atlas_pill_btn(clay.ID("atlas_led_refresh"), "Refresh", {what = .Ledger_Refresh})
	}
	// Kind filter chips + Undo since… presets
	{
		k_ws: [len(ATLAS_LEDGER_KINDS) + 1]f32
		k_ws[0] = text_w("Filter:", FONT_UI_SMALL)
		for k, ki in ATLAS_LEDGER_KINDS do k_ws[ki + 1] = atlas_pill_w(k.label)
		for r in ui_flow_rows(k_ws[:], w, px(SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					if idx == 0 {
						clay.Text("Filter:", txt_single(th.text_muted, FONT_UI_SMALL))
					} else {
						k := ATLAS_LEDGER_KINDS[idx - 1]
						atlas_pill_btn(clay.ID("atlas_led_kind", u32(idx - 1)), k.label, {what = .Ledger_Kind_Filter, idx = idx - 1}, active = atlas_page.led_kind_filter == k.val)
					}
				}
			}
		}
		bulk_busy := atlas_op_in_flight(.Ledger_Bulk_Undo)
		uws: [len(ATLAS_BULK_UNDO_WINDOWS) + 1]f32
		uws[0] = text_w("Undo since:", FONT_UI_SMALL)
		for bw, bi in ATLAS_BULK_UNDO_WINDOWS do uws[bi + 1] = atlas_pill_w(bw.label)
		for r in ui_flow_rows(uws[:], w, px(SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					if idx == 0 {
						clay.Text("Undo since:", txt_single(th.text_muted, FONT_UI_SMALL))
					} else {
						bw := ATLAS_BULK_UNDO_WINDOWS[idx - 1]
						atlas_pill_btn(clay.ID("atlas_led_bulk", u32(idx - 1)), bw.label, {what = .Ledger_Bulk_Undo_Pick, idx = idx - 1}, warn = true, disabled = bulk_busy)
					}
				}
			}
		}
	}
	if bu, open := atlas_page.drawer.(Atlas_Drawer_Ledger_Bulk_Undo); open {
		undoing := atlas_op_in_flight(.Ledger_Bulk_Undo)
		c_inner := max(px(80), w - px(2 * SP_2))
		if clay.UI(clay.ID("atlas_led_bulk_confirm"))(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.waiting, 0.12), border_col = with_alpha(th.waiting, 0.75))) {
			clay.Text("Confirm Bulk Undo", txt_single(th.waiting, WEIGHT_BOLD))
			atlas_wrap_text(fmt.tprintf("Undo every tracked change since %s (%s)? This includes your own edits to instructions, policies, skills and subagent profiles, and can't be redone.", atlas_fmt_local_ts(bu.since_ts), bu.window_label), c_inner, th.text, 4)
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				spacer()
				atlas_pill_btn(clay.ID("atlas_led_bulk_no"), "Cancel", {what = .Ledger_Bulk_Undo_Cancel}, disabled = undoing)
				atlas_pill_btn(clay.ID("atlas_led_bulk_ok"), undoing ? "Undoing…" : "Confirm Undo", {what = .Ledger_Bulk_Undo_Confirm}, active = !undoing, warn = !undoing, disabled = undoing)
			}
		}
	}
	atlas_res_err(.Ledger, "change log", w)
	if len(atlas_page.led_changes) == 0 {
		if (!led_slot.loaded || atlas_page.led_list_stale) && led_slot.load.async.active {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		} else if led_slot.loaded && led_slot.load.err == "" && !atlas_page.led_list_stale {
			// only a list that loaded is empty (a failure's error shows above; a new filter's list is on its way)
			clay.Text("No recorded changes yet. Edits to memory, skills, policies, prompts, and mods will appear here with one-click Undo.", {textColor = cc(th.text_muted), fontId = FONT_UI_SMALL, wrapMode = .Words})
		}
		return
	}

	for ch, i in atlas_page.led_changes {
		oob := ch.action == "out_of_band"
		reverted := ch.action == "reverted"
		if clay.UI(clay.ID("atlas_chg", u32(i)))(atlas_card_cfg(SP_2, SP_1, border_col = oob ? th.waiting : th.border)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				tag_col := oob ? th.waiting : (reverted ? th.text_muted : th.accent)
				ui_badge(oob ? "out of band" : ch.kind, tag_col)
				clay.TextDynamic(clip(ch.entry_id, max(px(60), w - px(180)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
				spacer()
				clay.TextDynamic(atlas_rel_ts(ch.ts), txt_single(th.text_muted, FONT_UI_SMALL))
				if ch.undoable {
					undoing := atlas_op_in_flight(.Ledger_Undo, uval = ch.change_id)
					atlas_pill_btn(clay.ID("atlas_undo", u32(i)), undoing ? "Undoing…" : "Undo", {what = .Ledger_Undo, uval = ch.change_id}, active = !undoing)
				}
			}
			meta := fmt.tprintf("#%d · %s · %s", ch.change_id, ch.action, ch.who)
			clay.TextDynamic(clip(meta, max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
			if ch.why != "" do clay.TextDynamic(clip(ch.why, max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
			if ch.diff_summary != "" do clay.TextDynamic(clip(ch.diff_summary, max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
		}
	}
}

atlas_history_click :: proc(h: Hit_Atlas) -> bool {
	#partial switch h.what {
	case .Atlas_Learns:
		ui_do_checked(core.Set_Atlas_Learns{on = !state.settings.atlas_learns}, "Atlas learns")
	case .Pause_Learning:
		should_resume := state.settings.learning_paused || atlas_page.overview.review_circuit.tripped
		ui_do_checked(core.Set_Learning_Paused{paused = !should_resume}, should_resume ? "Resume learning" : "Pause learning")
		atlas_overview_refresh()
	case .Pause_Mods:
		should_resume := state.settings.mods_paused || atlas_page.overview.mod_circuit.tripped
		ui_do_checked(core.Set_Mods_Paused{paused = !should_resume}, should_resume ? "Resume mods" : "Pause mods")
		atlas_overview_refresh()
	case .Resume_Learning:
		ui_do_checked(core.Set_Learning_Paused{paused = false}, "Resume learning")
		atlas_overview_refresh()
	case .Resume_Mods:
		ui_do_checked(core.Set_Mods_Paused{paused = false}, "Resume mods")
		atlas_overview_refresh()
	case .Ledger_Check:
		atlas_ledger_check()
	case .Ledger_Undo:
		_ = atlas_ledger_undo(h.uval)
	case .Ledger_Kind_Filter:
		if h.idx >= 0 && h.idx < len(ATLAS_LEDGER_KINDS) {
			atlas_page.led_kind_filter = ATLAS_LEDGER_KINDS[h.idx].val
			atlas_page.led_changes = nil // the other filter's rows never stand in for these (a failure shows its error)
			atlas_page.led_list_stale = true
			atlas_res_refresh(.Ledger, force = true)
		}
	case .Ledger_Bulk_Undo_Pick:
		if h.idx >= 0 && h.idx < len(ATLAS_BULK_UNDO_WINDOWS) && !atlas_op_in_flight(.Ledger_Bulk_Undo) {
			bw := ATLAS_BULK_UNDO_WINDOWS[h.idx]
			now_s := time.now()._nsec / 1_000_000_000
			since_ts := max(i64(1), now_s - bw.secs)
			atlas_drawer_set(Atlas_Drawer_Ledger_Bulk_Undo{window_label = bw.label, since_ts = since_ts})
		}
	case .Ledger_Bulk_Undo_Confirm:
		if bu, ok := atlas_page.drawer.(Atlas_Drawer_Ledger_Bulk_Undo); ok && !atlas_op_in_flight(.Ledger_Bulk_Undo) {
			_ = atlas_op_start(.Ledger_Bulk_Undo, core.Ledger_Undo{since_ts = bu.since_ts}, arg1 = bu.window_label)
		}
	case .Ledger_Bulk_Undo_Cancel:
		if atlas_op_in_flight(.Ledger_Bulk_Undo) do break
		atlas_drawer_clear_if(Atlas_Drawer_Ledger_Bulk_Undo)
	case .Rejection_Restore:
		if h.idx >= 0 && h.idx < len(atlas_page.rejections) {
			rej := atlas_page.rejections[h.idx]
			if atlas_row_mutating(.Rejection_Restore, rej.id) do break
			rid := strings.clone(rej.id, context.temp_allocator)
			_ = atlas_op_start(.Rejection_Restore, core.Rejection_Restore{id = rid}, key = rid)
		}
	case .Adoption_Restore_Keep:
		if atlas_page.adopt_restore_async.active do break
		if h.idx >= 0 && h.idx < len(atlas_page.adoptions) {
			ad := atlas_page.adoptions[h.idx]
			atlas_drawer_clear_if(Atlas_Drawer_Adopt_Restore)
			atlas_adoption_restore_start(ad.id, ad.source_path, ad.dest_path, remove_copy = false, force_overwrite = false, from_confirm = false)
		}
	case .Adoption_Restore_Remove:
		if atlas_page.adopt_restore_async.active do break
		if h.idx >= 0 && h.idx < len(atlas_page.adoptions) {
			ad := atlas_page.adoptions[h.idx]
			atlas_adopt_confirm_set(ad.id, ad.source_path, ad.dest_path, remove_copy = true, force_overwrite = false)
		}
	case .Adoption_Restore_Confirm:
		if ac, ok := atlas_page.drawer.(Atlas_Drawer_Adopt_Restore); ok && !atlas_page.adopt_restore_async.active {
			atlas_adoption_restore_start(ac.id, ac.source_path, ac.dest_path, ac.remove_deckhand_copy, ac.force_overwrite, from_confirm = true)
		}
	case .Adoption_Restore_Cancel:
		if atlas_page.adopt_restore_async.active do break
		atlas_drawer_clear_if(Atlas_Drawer_Adopt_Restore)
	case:
		return false
	}
	return true
}
