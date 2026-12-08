package main

// Settings -> Policies & Guardrails (.Policies) and Extensions & Mods (.Mods):
//   - .Policies: Master-detail list of runtime policies & vetted command guardrails + full
//     + New Policy / Edit Policy form calling core.Policy_Set, enable/disable toggle, undo,
//     and Check past sessions for loops (reusing atlas_page.res[.Policies] & .Ledger).
//   - .Mods: Global switches (mods_enabled, mod_allow_hide_rows), Reload all, Restart without mods,
//     Run Check (core.Mod_Check), and installed Lua mods list reusing atlas_mod_card / atlas_mods_click.

import "base:runtime"
import "core:fmt"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core"
import clay "../build/clay-odin"

SP_POLICY_KINDS := [3]string{
	core.POLICY_KIND_ERROR_STREAK,
	core.POLICY_KIND_EXACT_RETRY,
	core.POLICY_KIND_COMMAND_GUARD,
}
SP_POLICY_KIND_LABELS := [3]string{
	"Error streak redirect",
	"Exact retry blocker",
	"Command guardrail",
}

SP_POLICY_RULES := [3]string{
	core.POLICY_RULE_PREFER_RG,
	core.POLICY_RULE_PREFER_FD,
	core.POLICY_RULE_TESTS_BEFORE_PUSH,
}
SP_POLICY_RULE_LABELS := [3]string{
	"Prefer rg over grep",
	"Prefer fd over find",
	"Require tests before push",
}

SP_POLICY_HARNESSES := [3]string{"pi", "claude", "codex"}

Sp_Policy_Editor_State :: struct {
	selected_id:       string, // heap
	editing:           bool,
	is_new:            bool,
	id_field:          Text_Field,
	kind_idx:          int,
	rule_idx:          int,
	enabled:           bool,
	threshold_field:   Text_Field,
	max_trig_field:    Text_Field,
	shadow_mode:       bool,
	orig_shadow_mode:  bool,
	shadow_days_field: Text_Field,
	projects_field:    Text_Field,
	harnesses:         [3]bool, // pi, claude, codex (all false = all harnesses)
	models_field:      Text_Field,
	why_field:         Text_Field,
	err:               string, // heap
	op:                Client_Async,
	// Mod_Check async state
	mod_check_op:          Client_Async,
	mod_check_summary:     string, // heap
	mod_check_oob:         int,
	mod_check_ledger_oob:  int,
	mod_check_oob_mod_ids: [dynamic]string, // heap; "mod:<id>" entries from ledger check
	mod_check_checked:     int,
	mod_check_await_mods:  bool,
	mod_check_done:        bool,
}

sp_pol: Sp_Policy_Editor_State

sp_pol_select_idx :: proc(idx: int) {
	if idx >= 0 && idx < len(atlas_page.policies) {
		sp_clear_active_field()
		sp_sections_set_str(&sp_pol.selected_id, atlas_page.policies[idx].id)
		sp_pol.editing = false
	}
}

sp_pol_start_new :: proc() {
	sp_pol.editing = true
	sp_pol.is_new = true
	tf_set(&sp_pol.id_field, "")
	sp_pol.kind_idx = 0
	sp_pol.rule_idx = 0
	sp_pol.enabled = true
	tf_set(&sp_pol.threshold_field, "3")
	tf_set(&sp_pol.max_trig_field, "3")
	sp_pol.shadow_mode = false
	sp_pol.orig_shadow_mode = false
	tf_set(&sp_pol.shadow_days_field, "7")
	tf_set(&sp_pol.projects_field, "")
	sp_pol.harnesses = {}
	tf_set(&sp_pol.models_field, "")
	tf_set(&sp_pol.why_field, "")
	sp_sections_set_str(&sp_pol.err, "")
	sp_focus_field(&sp_pol.id_field, clay.ID("sp_pol_id_text"), clay.ID("sp_pol_id_box"))
	app.redraw = true
}

sp_pol_start_edit :: proc(pol: core.Atlas_Wire_Policy) {
	sp_pol.editing = true
	sp_pol.is_new = false
	sp_sections_set_str(&sp_pol.selected_id, pol.id)
	tf_set(&sp_pol.id_field, pol.id)
	sp_pol.kind_idx = 0
	for k, i in SP_POLICY_KINDS do if k == pol.kind do sp_pol.kind_idx = i
	sp_pol.rule_idx = 0
	for r, i in SP_POLICY_RULES do if r == pol.rule do sp_pol.rule_idx = i
	sp_pol.enabled = pol.enabled
	tf_set(&sp_pol.threshold_field, fmt.tprintf("%d", pol.threshold > 0 ? pol.threshold : 3))
	tf_set(&sp_pol.max_trig_field, fmt.tprintf("%d", pol.max_triggers_per_session > 0 ? pol.max_triggers_per_session : 3))
	sp_pol.shadow_mode = pol.shadow_mode
	sp_pol.orig_shadow_mode = pol.shadow_mode
	// Leave empty when editing so an existing shadow deadline (or already-enforcing policy) is preserved (shadow_days = 0).
	tf_set(&sp_pol.shadow_days_field, "")
	tf_set(&sp_pol.projects_field, pol.scope_projects)
	sp_pol.harnesses = {}
	if pol.scope_harnesses != "" {
		for part in strings.split(pol.scope_harnesses, ",", context.temp_allocator) {
			t := strings.to_lower(strings.trim_space(part), context.temp_allocator)
			for hk, hi in SP_POLICY_HARNESSES do if hk == t do sp_pol.harnesses[hi] = true
		}
	}
	tf_set(&sp_pol.models_field, pol.scope_models)
	tf_set(&sp_pol.why_field, pol.why)
	sp_sections_set_str(&sp_pol.err, "")
	sp_focus_field(&sp_pol.why_field, clay.ID("sp_pol_why_text"), clay.ID("sp_pol_why_box"))
	app.redraw = true
}

sp_pol_cancel :: proc() {
	if sp_pol.op.active do return
	sp_pol.editing = false
	sp_sections_set_str(&sp_pol.err, "")
	sp_clear_active_field()
	app.redraw = true
}

sp_pol_submit :: proc() {
	if sp_pol.op.active do return
	id := strings.trim_space(tf_text(&sp_pol.id_field))
	if id == "" {
		sp_sections_set_str(&sp_pol.err, "Policy ID is required (lowercase letters, digits, - or _).")
		app.redraw = true
		return
	}
	if sp_pol.is_new {
		for existing in atlas_page.policies {
			if strings.equal_fold(existing.id, id) {
				sp_sections_set_str(&sp_pol.err, fmt.tprintf("Policy %q already exists — select it to edit instead.", existing.id))
				app.redraw = true
				return
			}
		}
	}
	kind := SP_POLICY_KINDS[clamp(sp_pol.kind_idx, 0, len(SP_POLICY_KINDS) - 1)]
	rule := kind == core.POLICY_KIND_COMMAND_GUARD ? SP_POLICY_RULES[clamp(sp_pol.rule_idx, 0, len(SP_POLICY_RULES) - 1)] : ""

	// Strictly validate threshold against core bounds (never silently fall back to defaults).
	thr_lo, thr_hi := core.POLICY_ERR_STREAK_MIN, core.POLICY_ERR_STREAK_MAX
	if kind == core.POLICY_KIND_EXACT_RETRY {
		thr_lo, thr_hi = core.POLICY_EXACT_RETRY_MIN, core.POLICY_EXACT_RETRY_MAX
	} else if kind == core.POLICY_KIND_COMMAND_GUARD {
		thr_lo, thr_hi = core.POLICY_COMMAND_GUARD_MIN, core.POLICY_COMMAND_GUARD_MAX
	}
	thr_raw := strings.trim_space(tf_text(&sp_pol.threshold_field))
	thresh, tok := strconv.parse_int(thr_raw)
	if !tok || thresh < thr_lo || thresh > thr_hi {
		sp_sections_set_str(&sp_pol.err, fmt.tprintf("Threshold must be an integer between %d and %d.", thr_lo, thr_hi))
		app.redraw = true
		return
	}

	max_raw := strings.trim_space(tf_text(&sp_pol.max_trig_field))
	max_t, mok := strconv.parse_int(max_raw)
	if !mok || max_t < core.POLICY_MAX_TRIGGERS_MIN || max_t > core.POLICY_MAX_TRIGGERS_MAX {
		sp_sections_set_str(&sp_pol.err, fmt.tprintf("Max triggers/session must be an integer between %d and %d.", core.POLICY_MAX_TRIGGERS_MIN, core.POLICY_MAX_TRIGGERS_MAX))
		app.redraw = true
		return
	}

	sdays := 0
	if sp_pol.shadow_mode {
		sdays_raw := strings.trim_space(tf_text(&sp_pol.shadow_days_field))
		if sdays_raw == "" {
			// Preserve existing deadline on edit (shadow_days = 0); apply default 7d when newly enabling shadow mode.
			sdays = (sp_pol.is_new || !sp_pol.orig_shadow_mode) ? core.POLICY_SHADOW_DEFAULT_DAYS : 0
		} else {
			parsed_days, sok := strconv.parse_int(sdays_raw)
			if !sok || parsed_days < 0 || parsed_days > core.POLICY_SHADOW_MAX_DAYS {
				sp_sections_set_str(&sp_pol.err, fmt.tprintf("Shadow days must be an integer between 0 and %d.", core.POLICY_SHADOW_MAX_DAYS))
				app.redraw = true
				return
			}
			sdays = parsed_days
		}
	}

	hparts := make([dynamic]string, 0, 3, context.temp_allocator)
	for hk, hi in SP_POLICY_HARNESSES {
		if sp_pol.harnesses[hi] do append(&hparts, hk)
	}
	sh := strings.join(hparts[:], ",", context.temp_allocator)
	sp := strings.trim_space(tf_text(&sp_pol.projects_field))
	sm := strings.trim_space(tf_text(&sp_pol.models_field))
	why := strings.trim_space(tf_text(&sp_pol.why_field))

	sp_sections_set_str(&sp_pol.err, "")
	cmd := core.Policy_Set{
		id                       = id,
		kind                     = kind,
		rule                     = rule,
		enabled                  = sp_pol.enabled,
		threshold                = thresh,
		max_triggers_per_session = max_t,
		shadow_mode              = sp_pol.shadow_mode,
		shadow_days              = sdays,
		scope_projects           = sp,
		scope_harnesses          = sh,
		scope_models             = sm,
		why                      = why,
	}
	r, ready, err := client_async_start(&sp_pol.op, cmd)
	if err != "" {
		sp_sections_set_str(&sp_pol.err, err)
		app.redraw = true
		return
	}
	if ready do sp_pol_apply(r, id)
	app.redraw = true
}

@(private = "file")
sp_pol_apply :: proc(r: core.Result, id: string) {
	if !r.ok {
		sp_sections_set_str(&sp_pol.err, r.error != "" ? r.error : "Could not save policy")
		app.redraw = true
		return
	}
	if r.pending {
		sp_sections_set_str(&sp_pol.err, "Background core reply did not finish")
		app.redraw = true
		return
	}
	sp_pol.editing = false
	sp_sections_set_str(&sp_pol.err, "")
	if id != "" do sp_sections_set_str(&sp_pol.selected_id, id)
	sp_clear_active_field()
	toast_show("Policy saved")
	atlas_res_invalidate({.Policies, .Ledger}, refresh = true)
	app.redraw = true
}

sp_mod_check_run :: proc() {
	if sp_pol.mod_check_op.active do return
	r, ready, err := client_async_start(&sp_pol.mod_check_op, core.Mod_Check{})
	if err != "" {
		toast_show(err, err = true)
		return
	}
	if ready do sp_mod_check_apply(r)
	app.redraw = true
}

@(private = "file")
sp_mod_check_clear_oob_ids :: proc() {
	heap := runtime.heap_allocator()
	for s in sp_pol.mod_check_oob_mod_ids do delete(s, heap)
	clear(&sp_pol.mod_check_oob_mod_ids)
}

sp_mod_check_finalize :: proc() {
	sp_pol.mod_check_await_mods = false
	drift_count := len(sp_pol.mod_check_oob_mod_ids)
	for m in atlas_page.mods {
		if m.status != "out_of_band" do continue
		lid := fmt.tprintf("mod:%s", m.id)
		if !slice.contains(sp_pol.mod_check_oob_mod_ids[:], lid) {
			drift_count += 1
		}
	}
	total := sp_pol.mod_check_ledger_oob + drift_count
	sp_pol.mod_check_oob = total
	sp_pol.mod_check_done = true
	msg: string
	if total == 0 {
		msg = fmt.tprintf("Mods clean (%d checked)", max(sp_pol.mod_check_checked, len(atlas_page.mods)))
	} else if drift_count > 0 && sp_pol.mod_check_ledger_oob > 0 {
		msg = fmt.tprintf("%d drifted mod(s) · %d out-of-band edit(s)", drift_count, sp_pol.mod_check_ledger_oob)
	} else if drift_count > 0 {
		msg = fmt.tprintf("%d approved mod(s) drifted on disk", drift_count)
	} else {
		msg = fmt.tprintf("%d out-of-band edit(s)", sp_pol.mod_check_ledger_oob)
	}
	sp_sections_set_str(&sp_pol.mod_check_summary, msg)
	toast_show(msg, err = total > 0)
	app.redraw = true
}

sp_mod_check_apply :: proc(r: core.Result) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Mod integrity check failed", err = true)
		return
	}
	sp_mod_check_clear_oob_ids()
	wire: core.Atlas_Wire_Ledger_Check
	if atlas_decode_temp(r.data, &wire) {
		heap := runtime.heap_allocator()
		if sp_pol.mod_check_oob_mod_ids.allocator.procedure == nil {
			sp_pol.mod_check_oob_mod_ids.allocator = heap
		}
		non_mod := 0
		for oob in wire.out_of_band {
			if oob.kind == "mod" {
				if !slice.contains(sp_pol.mod_check_oob_mod_ids[:], oob.id) {
					append(&sp_pol.mod_check_oob_mod_ids, strings.clone(oob.id, heap))
				}
			} else {
				non_mod += 1
			}
		}
		sp_pol.mod_check_ledger_oob = non_mod
		sp_pol.mod_check_checked = wire.checked
	} else {
		sp_pol.mod_check_ledger_oob = 0
		sp_pol.mod_check_checked = 0
	}
	// Refresh .Mods so newly computed per-mod `drift` flags are included before finalizing the summary.
	sp_pol.mod_check_await_mods = true
	atlas_res_refresh(.Mods, force = true)
	if !atlas_page.res[.Mods].load.async.active {
		sp_mod_check_finalize()
	}
	app.redraw = true
}

sp_pol_tick :: proc(timeout := CLIENT_ASYNC_DEFAULT_TIMEOUT) -> bool {
	changed := false
	if status, r := client_async_poll(&sp_pol.op, timeout); status != .Idle && status != .Pending {
		changed = true
		#partial switch status {
		case .Done:      sp_pol_apply(r, strings.trim_space(tf_text(&sp_pol.id_field)))
		case .Lost:      sp_sections_set_str(&sp_pol.err, LOST_NOTE)
		case .Timed_Out: sp_sections_set_str(&sp_pol.err, "Timed out saving policy")
		}
	}
	if status, r := client_async_poll(&sp_pol.mod_check_op, timeout); status != .Idle && status != .Pending {
		changed = true
		#partial switch status {
		case .Done:      sp_mod_check_apply(r)
		case .Lost:      toast_show(LOST_NOTE, err = true)
		case .Timed_Out: toast_show("Timed out checking mods", err = true)
		}
	}
	if sp_pol.mod_check_await_mods && !atlas_page.res[.Mods].load.async.active {
		changed = true
		sp_mod_check_finalize()
	}
	return changed
}

sp_pol_async_clear :: proc(abandon := false) {
	client_async_drop(&sp_pol.op, abandon = abandon)
	client_async_drop(&sp_pol.mod_check_op, abandon = abandon)
	sp_pol.mod_check_await_mods = false
	sp_mod_check_clear_oob_ids()
}

@(private = "file")
sp_pol_find_selected :: proc() -> int {
	if len(atlas_page.policies) == 0 do return -1
	for pol, i in atlas_page.policies {
		if pol.id == sp_pol.selected_id do return i
	}
	return 0
}

@(private = "file")
sp_pol_open_projects_picker :: proc(anchor: [4]f32) {
	cur_csv := tf_text(&sp_pol.projects_field)
	cur_set := make(map[string]bool, 8, context.temp_allocator)
	for part in strings.split(cur_csv, ",", context.temp_allocator) {
		t := strings.trim_space(part)
		if t != "" do cur_set[core.scope_canonical_project(t, context.temp_allocator)] = true
	}
	opts := make([dynamic]Picker_Option, 0, len(state.projects), context.temp_allocator)
	seen := make(map[string]bool, len(state.projects), context.temp_allocator)
	for p in state.projects {
		if p.machine != 0 || p.group != .Projects || p.temp || p.cwd == "" do continue
		canon := core.scope_canonical_project(p.cwd, context.temp_allocator)
		if canon == "" || seen[canon] do continue
		seen[canon] = true
		append(&opts, Picker_Option{id = canon, label = core.project_name(p), detail = core.fs_display(canon), checked = cur_set[canon]})
	}
	on_apply :: proc(ids: []string, _: rawptr) {
		tf_set(&sp_pol.projects_field, strings.join(ids, ", ", context.temp_allocator))
		app.redraw = true
	}
	picker_open_with({
		mode            = .Multi,
		kind            = .Custom,
		cb              = {on_apply = on_apply},
		anchor          = anchor,
		searchable      = true,
		empty_means_all = true,
		empty_all_label = "All projects",
		placeholder     = "Filter projects…",
		empty_text      = "No local projects found",
		apply_label     = "Apply",
		min_w           = 280,
		max_w           = 440,
	}, opts[:])
}

// ---- Section 3.2: Policies & Guardrails ----

sp_section_policies :: proc(w: f32) {
	th := theme()
	atlas_res_ensure(.Policies)
	atlas_res_ensure(.Ledger)
	slot := &atlas_page.res[.Policies]

	// Top action toolbar (responsive flow rows)
	sug_lbl := atlas_op_in_flight(.Policy_Suggest) ? "Checking…" : "Check past sessions for loops"
	{
		pws := [3]f32{sp_ex_btn_w("+ New Policy"), sp_ex_btn_w(sug_lbl), sp_ex_btn_w("Refresh")}
		for r in ui_flow_rows(pws[:], w, px(SP_2)) {
			if clay.UI()({layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					switch idx {
					case 0: sp_ex_btn(clay.ID("sp_pol_new"), "+ New Policy", {kind = .Pol_New_Start}, primary = true, max_w = w)
					case 1: sp_ex_btn(clay.ID("sp_pol_sug"), sug_lbl, {kind = .Pol_Suggest_Run}, disabled = atlas_op_in_flight(.Policy_Suggest), max_w = w)
					case 2: sp_ex_btn(clay.ID("sp_pol_ref"), "Refresh", {kind = .Pol_Refresh}, max_w = w)
					}
				}
			}
		}
		if slot.loaded && atlas_load_show_header(slot.load) {
			clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
	atlas_res_err(.Policies, "policies", w)

	wide := w >= px(640)
	left_w := wide ? clamp(w * 0.36, px(200), px(280)) : w
	right_w := wide ? max(px(260), w - left_w - px(SP_3)) : w

	if clay.UI()({
		layout = {
			sizing          = {clay.SizingFixed(w), clay.SizingFit()},
			childGap        = pu(SP_3),
			layoutDirection = wide ? .LeftToRight : .TopToBottom,
		},
	}) {
		// Master list
		if clay.UI(clay.ID("sp_pol_list"))({
			layout = {sizing = {clay.SizingFixed(left_w), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
			backgroundColor = cc(th.bg_sidebar),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
		}) {
			clay.TextDynamic(fmt.tprintf("POLICIES (%d)", len(atlas_page.policies)), txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
			if len(atlas_page.policies) == 0 {
				lines, _ := wrap_clip("No runtime policies yet. Click + New Policy or Check past sessions for loops.", max(px(80), left_w - px(2 * SP_2)), 3, FONT_UI_SMALL)
				clay.TextDynamic(lines, txt_wrap(th.text_muted, FONT_UI_SMALL))
			}
			sel_idx := sp_pol_find_selected()
			row_inner := max(px(60), left_w - px(4 * SP_2))
			for pol, i in atlas_page.policies {
				on := !sp_pol.editing && i == sel_idx
				rid := clay.ID("sp_pol_row", u32(i))
				hit := Hit_Spage_Ex{kind = .Pol_Select, idx = i}
				ui_hit_reg(rid, hit)
				bg, _ := overlay(rid, on, ui_hover == Hit(hit))
				if clay.UI(rid)({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}, childGap = pu(2), layoutDirection = .TopToBottom},
					backgroundColor = bg,
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
						clay.TextDynamic(clip(pol.id, max(px(50), row_inner - px(70)), WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
						spacer()
						ui_badge(pol.enabled ? (pol.shadow_active ? "Shadow" : "On") : "Off", pol.enabled ? (pol.shadow_active ? th.waiting : th.done) : th.text_muted)
					}
					sub := pol.rule != "" ? fmt.tprintf("%s · %s", pol.kind, pol.rule) : pol.kind
					clay.TextDynamic(clip(sub, row_inner, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
				}
			}
		}

		// Detail / Editor pane
		if clay.UI(clay.ID("sp_pol_detail"))({
			layout = {sizing = {clay.SizingFixed(right_w), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_3)), childGap = pu(SP_2), layoutDirection = .TopToBottom},
			backgroundColor = cc(th.bg_sidebar),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
		}) {
			inner := max(px(120), right_w - px(2 * SP_3))
			if sp_pol.editing {
				sp_pol_editor_form(inner)
			} else if sel := sp_pol_find_selected(); sel >= 0 && sel < len(atlas_page.policies) {
				sp_pol_detail_view(atlas_page.policies[sel], sel, inner)
			} else {
				el, _ := wrap_clip("Select a policy or click + New Policy to create one.", inner, 2, FONT_UI_SMALL)
				clay.TextDynamic(el, txt_wrap(th.text_muted, FONT_UI_SMALL))
			}
		}
	}
}

@(private = "file")
sp_pol_detail_view :: proc(pol: core.Atlas_Wire_Policy, idx: int, inner: f32) {
	th := theme()
	mutating := atlas_row_mutating(.Policy_Toggle, pol.id)
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.TextDynamic(clip(pol.id, max(px(80), inner - px(160)), WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
		ui_badge(pol.enabled ? "Enabled" : "Disabled", pol.enabled ? th.done : th.text_muted)
		if pol.shadow_active do ui_badge("Shadow mode", th.waiting)
		spacer()
		sp_ex_btn(clay.ID("sp_pol_edit_btn"), "Edit", {kind = .Pol_Edit_Start, idx = idx}, primary = true)
	}
	meta := ""
	if pol.rule != "" {
		meta = fmt.tprintf("Kind: %s · Rule: %s · Threshold: %d · Max/session: %d", pol.kind, pol.rule, pol.threshold, pol.max_triggers_per_session)
	} else {
		meta = fmt.tprintf("Kind: %s · Threshold: %d · Max/session: %d", pol.kind, pol.threshold, pol.max_triggers_per_session)
	}
	ml, _ := wrap_clip(meta, inner, 3, FONT_UI_SMALL)
	clay.TextDynamic(ml, txt_wrap(th.text_secondary, FONT_UI_SMALL))

	scopes := fmt.tprintf("Harnesses: %s · Projects: %s · Models: %s",
		pol.scope_harnesses != "" ? pol.scope_harnesses : "All",
		pol.scope_projects != "" ? pol.scope_projects : "All",
		pol.scope_models != "" ? pol.scope_models : "All")
	sl, _ := wrap_clip(scopes, inner, 3, FONT_UI_SMALL)
	clay.TextDynamic(sl, txt_wrap(th.text_muted, FONT_UI_SMALL))

	if pol.why != "" {
		wl, _ := wrap_clip(fmt.tprintf("Why: %s", pol.why), inner, 3, FONT_UI_SMALL)
		clay.TextDynamic(wl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
	}
	if pol.nudge_text != "" {
		if clay.UI()({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2))},
			backgroundColor = cc(th.bg_field),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		}) {
			nl, _ := wrap_clip(pol.nudge_text, max(px(80), inner - px(2 * SP_2)), 5, FONT_UI_SMALL)
			clay.TextDynamic(nl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
		}
	}
	if pol.shadow_summary != "" {
		shl, _ := wrap_clip(pol.shadow_summary, inner, 2, FONT_UI_SMALL)
		clay.TextDynamic(shl, txt_wrap(th.waiting, FONT_UI_SMALL))
	}

	// Actions: Enable/Disable + Undo
	undo_cid: u64 = 0
	pol_eid := fmt.tprintf("policy:%s", pol.id)
	for ch in atlas_page.led_changes {
		if ch.undoable && ch.entry_id == pol_eid {
			undo_cid = ch.change_id
			break
		}
	}
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		tog_lbl := mutating ? "Updating…" : (pol.enabled ? "Disable" : "Enable")
		sp_ex_btn(clay.ID("sp_pol_tog"), tog_lbl, {kind = .Pol_Toggle_Row, idx = idx}, disabled = mutating)
		if undo_cid > 0 {
			undoing := atlas_op_in_flight(.Ledger_Undo, uval = undo_cid)
			sp_ex_btn(clay.ID("sp_pol_undo"), undoing ? "Undoing…" : "Undo last change", {kind = .Pol_Undo_Row, uval = undo_cid}, disabled = undoing)
		}
	}
}

@(private = "file")
sp_pol_editor_form :: proc(inner: f32) {
	th := theme()
	fw := clamp(inner, px(120), px(420))
	clay.Text(sp_pol.is_new ? "Create Runtime Policy" : "Edit Runtime Policy", txt_single(th.text, WEIGHT_BOLD))
	if sp_pol.err != "" do ui_err_line(sp_pol.err, inner, max_lines = 3)

	// Policy ID
	clay.Text("Policy ID", txt_single(th.text_muted, FONT_UI_SMALL))
	if sp_pol.is_new {
		id_box := clay.ID("sp_pol_id_box")
		ui_hit_reg(id_box, Hit_Spage_Ex{kind = .Pol_Field_Id})
		ui_text_input({
			box_id      = id_box,
			text_id     = clay.ID("sp_pol_id_text"),
			field       = &sp_pol.id_field,
			placeholder = "e.g. prefer-rg-guard",
			focused     = sp_field_focused(&sp_pol.id_field),
			width       = fw,
			height      = FIELD_H,
			radius      = RADIUS_MD,
		})
	} else {
		clay.TextDynamic(clip(tf_text(&sp_pol.id_field), inner, FONT_MONO), txt_single(th.text, FONT_MONO))
	}

	// Kind
	clay.Text("Policy kind", txt_single(th.text_muted, FONT_UI_SMALL))
	kws: [3]f32
	for kl, i in SP_POLICY_KIND_LABELS do kws[i] = sp_ex_btn_w(kl)
	for r in ui_flow_rows(kws[:], inner, px(SP_1)) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			for i in r[0] ..< r[1] {
				sp_ex_btn(clay.ID("sp_pol_kind", u32(i)), SP_POLICY_KIND_LABELS[i], {kind = .Pol_Kind_Pick, idx = i}, active = sp_pol.kind_idx == i)
			}
		}
	}

	// Rule (when command_guard)
	if SP_POLICY_KINDS[clamp(sp_pol.kind_idx, 0, len(SP_POLICY_KINDS) - 1)] == core.POLICY_KIND_COMMAND_GUARD {
		clay.Text("Command guardrail rule (Deckhand-vetted)", txt_single(th.text_muted, FONT_UI_SMALL))
		rws: [3]f32
		for rl, i in SP_POLICY_RULE_LABELS do rws[i] = sp_ex_btn_w(rl)
		for r in ui_flow_rows(rws[:], inner, px(SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for i in r[0] ..< r[1] {
					sp_ex_btn(clay.ID("sp_pol_rule", u32(i)), SP_POLICY_RULE_LABELS[i], {kind = .Pol_Rule_Pick, idx = i}, active = sp_pol.rule_idx == i)
				}
			}
		}
	}

	// Enabled & Shadow mode toggles
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_pol_en"), sp_pol.enabled ? "Enabled: ON" : "Enabled: OFF", {kind = .Pol_Enabled_Toggle}, active = sp_pol.enabled)
		sp_ex_btn(clay.ID("sp_pol_sh"), sp_pol.shadow_mode ? "Shadow mode: ON" : "Shadow mode: OFF", {kind = .Pol_Shadow_Toggle}, active = sp_pol.shadow_mode)
	}

	// Numeric parameters (Threshold, Max triggers/session, Shadow days)
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		nw := clamp((fw - px(2 * SP_2)) / 3, px(64), px(110))
		if clay.UI()({layout = {sizing = {clay.SizingFixed(nw), clay.SizingFit()}, childGap = pu(2), layoutDirection = .TopToBottom}}) {
			clay.Text("Threshold", txt_single(th.text_muted, FONT_UI_SMALL))
			tbox := clay.ID("sp_pol_thr_box")
			ui_hit_reg(tbox, Hit_Spage_Ex{kind = .Pol_Field_Threshold})
			ui_text_input({box_id = tbox, text_id = clay.ID("sp_pol_thr_text"), field = &sp_pol.threshold_field, placeholder = "3", focused = sp_field_focused(&sp_pol.threshold_field), width = nw, height = FIELD_H, radius = RADIUS_SM})
		}
		if clay.UI()({layout = {sizing = {clay.SizingFixed(nw), clay.SizingFit()}, childGap = pu(2), layoutDirection = .TopToBottom}}) {
			clay.Text("Max / session", txt_single(th.text_muted, FONT_UI_SMALL))
			mbox := clay.ID("sp_pol_max_box")
			ui_hit_reg(mbox, Hit_Spage_Ex{kind = .Pol_Field_Max_Triggers})
			ui_text_input({box_id = mbox, text_id = clay.ID("sp_pol_max_text"), field = &sp_pol.max_trig_field, placeholder = "3", focused = sp_field_focused(&sp_pol.max_trig_field), width = nw, height = FIELD_H, radius = RADIUS_SM})
		}
		if sp_pol.shadow_mode {
			if clay.UI()({layout = {sizing = {clay.SizingFixed(nw), clay.SizingFit()}, childGap = pu(2), layoutDirection = .TopToBottom}}) {
				clay.Text("Shadow days", txt_single(th.text_muted, FONT_UI_SMALL))
				sbox := clay.ID("sp_pol_sdays_box")
				ui_hit_reg(sbox, Hit_Spage_Ex{kind = .Pol_Field_Shadow_Days})
				sdays_ph := sp_pol.is_new ? "7" : "keep current (0)"
				ui_text_input({box_id = sbox, text_id = clay.ID("sp_pol_sdays_text"), field = &sp_pol.shadow_days_field, placeholder = sdays_ph, focused = sp_field_focused(&sp_pol.shadow_days_field), width = nw, height = FIELD_H, radius = RADIUS_SM})
			}
		}
	}

	// Scope Harnesses
	clay.Text("Harnesses (none selected = all)", txt_single(th.text_muted, FONT_UI_SMALL))
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
		for hk, hi in SP_POLICY_HARNESSES {
			sp_ex_btn(clay.ID("sp_pol_h", u32(hi)), hk, {kind = .Pol_Harness_Toggle, idx = hi}, active = sp_pol.harnesses[hi])
		}
	}

	// Scope Projects (picker + CSV field)
	clay.Text("Projects scope (empty = all projects)", txt_single(th.text_muted, FONT_UI_SMALL))
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		pbox := clay.ID("sp_pol_proj_box")
		ui_hit_reg(pbox, Hit_Spage_Ex{kind = .Pol_Field_Projects})
		ui_text_input({
			box_id      = pbox,
			text_id     = clay.ID("sp_pol_proj_text"),
			field       = &sp_pol.projects_field,
			placeholder = "Comma-separated project paths",
			focused     = sp_field_focused(&sp_pol.projects_field),
			width       = max(px(80), fw - sp_ex_btn_w("Pick…") - px(SP_2)),
			height      = FIELD_H,
			radius      = RADIUS_SM,
		})
		sp_ex_btn(clay.ID("sp_pol_proj_pick"), "Pick…", {kind = .Pol_Projects_Pick})
	}

	// Scope Models
	clay.Text("Models scope (optional CSV)", txt_single(th.text_muted, FONT_UI_SMALL))
	modbox := clay.ID("sp_pol_mod_box")
	ui_hit_reg(modbox, Hit_Spage_Ex{kind = .Pol_Field_Models})
	ui_text_input({box_id = modbox, text_id = clay.ID("sp_pol_mod_text"), field = &sp_pol.models_field, placeholder = "e.g. sonnet, qwen (empty = all)", focused = sp_field_focused(&sp_pol.models_field), width = fw, height = FIELD_H, radius = RADIUS_SM})

	// Why
	clay.Text("Reason / note (why)", txt_single(th.text_muted, FONT_UI_SMALL))
	wbox := clay.ID("sp_pol_why_box")
	ui_hit_reg(wbox, Hit_Spage_Ex{kind = .Pol_Field_Why})
	ui_text_input({box_id = wbox, text_id = clay.ID("sp_pol_why_text"), field = &sp_pol.why_field, placeholder = "Why this policy exists", focused = sp_field_focused(&sp_pol.why_field), width = fw, height = FIELD_H, radius = RADIUS_SM})

	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_pol_save"), sp_pol.op.active ? "Saving…" : "Save Policy", {kind = .Pol_Save}, primary = true, disabled = sp_pol.op.active)
		sp_ex_btn(clay.ID("sp_pol_cancel"), "Cancel", {kind = .Pol_Cancel}, disabled = sp_pol.op.active)
	}
}

// ---- Section 3.4: Extensions & Mods ----

sp_section_mods :: proc(w: f32) {
	th := theme()
	atlas_res_ensure(.Mods)
	atlas_res_ensure(.Overview)
	rows := sp_rows_now()

	// Global mod switches card
	if sp_card("Global switches", width = w) {
		sp_setting(core.setting_by_id("mods_enabled"), rows)
		sp_setting(core.setting_by_id("mod_allow_hide_rows"), rows)
	}

	// Toolbar + Run Check (Mod_Check) — responsive flow rows
	mods_slot := &atlas_page.res[.Mods]
	{
		chk_lbl := sp_pol.mod_check_op.active ? "Checking…" : "Run Check"
		safe_lbl := atlas_op_in_flight(.Mod_Restart_Safe) ? "Stopping…" : "Restart without mods"
		title_s := clip("Installed Lua Mods", w, WEIGHT_BOLD)
		mws := [4]f32{text_w(title_s, WEIGHT_BOLD), sp_ex_btn_w(chk_lbl), atlas_pill_w("Reload all"), atlas_pill_w(safe_lbl)}
		mrows := ui_flow_rows(mws[:], w, px(SP_2))
		for r in mrows {
			if clay.UI()({layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					if idx == 1 && len(mrows) == 1 do spacer()
					switch idx {
					case 0: clay.TextDynamic(title_s, txt_single(th.text, WEIGHT_BOLD))
					case 1: sp_ex_btn(clay.ID("sp_mod_check"), chk_lbl, {kind = .Mod_Run_Check}, disabled = sp_pol.mod_check_op.active, max_w = w)
					case 2: atlas_pill_btn(clay.ID("sp_mod_reload_all"), "Reload all", {what = .Mod_Reload_All})
					case 3: atlas_pill_btn(clay.ID("sp_mod_safe"), safe_lbl, {what = .Mod_Restart_Safe}, warn = true)
					}
				}
			}
		}
		if sp_pol.mod_check_done && sp_pol.mod_check_summary != "" {
			ui_badge(clip(sp_pol.mod_check_summary, w, FONT_UI_SMALL), sp_pol.mod_check_oob == 0 ? th.done : th.waiting)
		}
		if mods_slot.loaded && atlas_load_show_header(mods_slot.load) {
			clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
	atlas_res_err(.Mods, "mods", w)
	if len(atlas_page.mods) == 0 {
		if !mods_slot.loaded && mods_slot.load.async.active {
			clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		} else if !mods_slot.loaded && mods_slot.load.err != "" {
			// Error shown above
		} else {
			clay.Text("No Lua mods installed yet.", txt_single(th.text_muted, FONT_UI_SMALL))
		}
		return
	}
	if clay.UI()({layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, childGap = pu(SP_2), layoutDirection = .TopToBottom}}) {
		for m, i in atlas_page.mods {
			atlas_mod_card(m, i, w, "sp")
		}
	}
}

// ---- Click & Enter dispatch for Policies & Mods ----

sp_pol_enter :: proc() -> bool {
	if sp_pol.editing && (spage.active_field == &sp_pol.id_field ||
	   spage.active_field == &sp_pol.threshold_field ||
	   spage.active_field == &sp_pol.max_trig_field ||
	   spage.active_field == &sp_pol.shadow_days_field ||
	   spage.active_field == &sp_pol.projects_field ||
	   spage.active_field == &sp_pol.models_field ||
	   spage.active_field == &sp_pol.why_field) {
		sp_pol_submit()
		return true
	}
	return false
}

sp_pol_mod_click :: proc(h: Hit_Spage_Ex) -> bool {
	#partial switch h.kind {
	case .Pol_Select:
		sp_pol_select_idx(h.idx)
	case .Pol_New_Start:
		sp_pol_start_new()
	case .Pol_Edit_Start:
		if h.idx >= 0 && h.idx < len(atlas_page.policies) do sp_pol_start_edit(atlas_page.policies[h.idx])
	case .Pol_Cancel:
		sp_pol_cancel()
	case .Pol_Field_Id:
		sp_focus_field(&sp_pol.id_field, clay.ID("sp_pol_id_text"), clay.ID("sp_pol_id_box"))
	case .Pol_Kind_Pick:
		sp_pol.kind_idx = clamp(h.idx, 0, len(SP_POLICY_KINDS) - 1)
		if SP_POLICY_KINDS[sp_pol.kind_idx] == core.POLICY_KIND_COMMAND_GUARD {
			tf_set(&sp_pol.threshold_field, "1")
		} else if strings.trim_space(tf_text(&sp_pol.threshold_field)) == "1" {
			tf_set(&sp_pol.threshold_field, "3")
		}
	case .Pol_Rule_Pick:
		sp_pol.rule_idx = clamp(h.idx, 0, len(SP_POLICY_RULES) - 1)
	case .Pol_Enabled_Toggle:
		sp_pol.enabled = !sp_pol.enabled
	case .Pol_Shadow_Toggle:
		sp_pol.shadow_mode = !sp_pol.shadow_mode
	case .Pol_Field_Threshold:
		sp_focus_field(&sp_pol.threshold_field, clay.ID("sp_pol_thr_text"), clay.ID("sp_pol_thr_box"))
	case .Pol_Field_Max_Triggers:
		sp_focus_field(&sp_pol.max_trig_field, clay.ID("sp_pol_max_text"), clay.ID("sp_pol_max_box"))
	case .Pol_Field_Shadow_Days:
		sp_focus_field(&sp_pol.shadow_days_field, clay.ID("sp_pol_sdays_text"), clay.ID("sp_pol_sdays_box"))
	case .Pol_Projects_Pick:
		sp_pol_open_projects_picker(anchor_of(clay.ID("sp_pol_proj_pick"), app.pointer))
	case .Pol_Field_Projects:
		sp_focus_field(&sp_pol.projects_field, clay.ID("sp_pol_proj_text"), clay.ID("sp_pol_proj_box"))
	case .Pol_Harness_Toggle:
		if h.idx >= 0 && h.idx < len(SP_POLICY_HARNESSES) do sp_pol.harnesses[h.idx] = !sp_pol.harnesses[h.idx]
	case .Pol_Field_Models:
		sp_focus_field(&sp_pol.models_field, clay.ID("sp_pol_mod_text"), clay.ID("sp_pol_mod_box"))
	case .Pol_Field_Why:
		sp_focus_field(&sp_pol.why_field, clay.ID("sp_pol_why_text"), clay.ID("sp_pol_why_box"))
	case .Pol_Save:
		sp_pol_submit()
	case .Pol_Toggle_Row:
		if h.idx >= 0 && h.idx < len(atlas_page.policies) {
			pol := atlas_page.policies[h.idx]
			if atlas_row_mutating(.Policy_Toggle, pol.id) do break
			pid := strings.clone(pol.id, context.temp_allocator)
			next_en := !pol.enabled
			_ = atlas_op_start(.Policy_Toggle, core.Policy_Set{
				id                       = pid,
				kind                     = pol.kind,
				rule                     = pol.rule,
				enabled                  = next_en,
				threshold                = pol.threshold,
				max_triggers_per_session = pol.max_triggers_per_session,
				scope_projects           = pol.scope_projects,
				scope_harnesses          = pol.scope_harnesses,
				scope_models             = pol.scope_models,
				shadow_mode              = pol.shadow_mode,
				why                      = pol.why,
			}, key = pid, bval = next_en)
		}
	case .Pol_Undo_Row:
		_ = atlas_ledger_undo(h.uval)
	case .Pol_Suggest_Run:
		if !atlas_op_in_flight(.Policy_Suggest) {
			_ = atlas_op_start(.Policy_Suggest, core.Policy_Suggest{days = 14})
		}
	case .Pol_Refresh:
		atlas_res_refresh(.Policies, force = true)
		atlas_res_refresh(.Ledger, force = true)
	case .Mod_Run_Check:
		sp_mod_check_run()
	case:
		return false
	}
	return true
}
