package main

// Settings › Policies & Guardrails (.Policies), a master-detail (ui_settings_md.odin): the runtime
// policies and vetted command guardrails that watch pi, Claude Code and Codex tabs. The selected
// policy's header holds Edit, Enable or Disable and Undo; Edit (and + New policy) turns the detail
// into the editor (core.Policy_Set) with Save and Cancel in the header. Check past sessions for
// loops; atlas_page.res[.Policies] & .Ledger. Also the Mods' Run check (core.Mod_Check, whose state
// lives here) and the click dispatch of both sections; the Mods section is ui_settings_mods.odin.

import "base:runtime"
import "core:fmt"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:time"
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
SP_POLICY_HARNESS_LABELS := [3]string{"pi", "Claude Code", "Codex"}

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
	search:            Text_Field, // the list's filter
	err:               string, // heap
	op:                Client_Async,
	form_sig:          string, // heap; the editor's fields as they opened (sp_pol_form_sig): another, unsaved changes
	pending_idx:       int, // the row picked while the editor has changes ("discard")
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

// The editor's fields in one string: unsaved changes when it differs from form_sig.
@(private = "file")
sp_pol_form_sig :: proc() -> string {
	return fmt.tprintf("%s|%d|%d|%v|%s|%s|%v|%s|%s|%v|%s|%s", tf_text(&sp_pol.id_field), sp_pol.kind_idx, sp_pol.rule_idx, sp_pol.enabled, tf_text(&sp_pol.threshold_field), tf_text(&sp_pol.max_trig_field), sp_pol.shadow_mode, tf_text(&sp_pol.shadow_days_field), tf_text(&sp_pol.projects_field), sp_pol.harnesses, tf_text(&sp_pol.models_field), tf_text(&sp_pol.why_field))
}

sp_pol_dirty :: proc() -> bool {return sp_pol.editing && sp_pol_form_sig() != sp_pol.form_sig}

// A row the user picked (a click, a search result): an editor with unsaved changes asks first, in
// its header (a narrow window shows it); one saving keeps the editor.
sp_pol_pick :: proc(idx: int) {
	if idx < 0 || idx >= len(atlas_page.policies) do return
	if sp_pol.editing && sp_pol.op.active do return
	if sp_pol_dirty() {
		sp_pol.pending_idx = idx
		sp_md_confirm_open("discard")
		sp_md_show_detail()
		return
	}
	sp_pol_select_idx(idx)
	sp_md_selected()
}

// A save's failure: in the editor while it shows, else a toast (it closed meanwhile).
@(private = "file")
sp_pol_fail :: proc(msg: string) {
	if sp_pol.editing do sp_sections_set_str(&sp_pol.err, msg)
	else do toast_show(msg, err = true)
	app.redraw = true
}

sp_pol_select_idx :: proc(idx: int) {
	if idx >= 0 && idx < len(atlas_page.policies) {
		sp_clear_active_field()
		sp_sections_set_str(&sp_pol.selected_id, atlas_page.policies[idx].id)
		sp_pol.editing = false
		app.redraw = true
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
	sp_sections_set_str(&sp_pol.form_sig, sp_pol_form_sig())
	sp_md_selected() // a narrow window: the editor shows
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
	sp_sections_set_str(&sp_pol.form_sig, sp_pol_form_sig())
	sp_md_selected()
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
		sp_sections_set_str(&sp_pol.err, fmt.tprintf("Max per session must be an integer between %d and %d.", core.POLICY_MAX_TRIGGERS_MIN, core.POLICY_MAX_TRIGGERS_MAX))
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

// A save's reply (sp_pol_submit, sp_pol_tick).
sp_pol_apply :: proc(r: core.Result, id: string) {
	if !r.ok {
		sp_pol_fail(r.error != "" ? r.error : "Could not save policy")
		return
	}
	if r.pending {
		sp_pol_fail("Background core reply did not finish")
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
		case .Lost:      sp_pol_fail(LOST_NOTE)
		case .Timed_Out: sp_pol_fail("Timed out saving policy")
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

// The selected policy's index (the first while none is picked; -1: no policies).
sp_pol_find_selected :: proc() -> int {
	if len(atlas_page.policies) == 0 do return -1
	for pol, i in atlas_page.policies {
		if pol.id == sp_pol.selected_id do return i
	}
	return 0
}

// The policies the list's filter keeps (their indexes; temp).
@(private = "file")
sp_pol_visible :: proc() -> []int {
	q := strings.to_lower(strings.trim_space(tf_text(&sp_pol.search)), context.temp_allocator)
	out := make([dynamic]int, 0, len(atlas_page.policies), context.temp_allocator)
	for pol, i in atlas_page.policies {
		if q != "" {
			hay := strings.to_lower(strings.join({pol.id, pol.kind, pol.rule, sp_pol_kind_label(pol.kind), pol.why, pol.scope_harnesses, pol.scope_models}, " ", context.temp_allocator), context.temp_allocator)
			if !strings.contains(hay, q) do continue
		}
		append(&out, i)
	}
	return out[:]
}

// ↑/↓ in the list: the next or previous policy the filter keeps (not while editing one).
@(private = "file")
sp_pol_step :: proc(d: int) {
	if sp_pol.editing do return
	vis := sp_pol_visible()
	if len(vis) == 0 do return
	sel := sp_pol_find_selected()
	at := -1
	for i, k in vis do if i == sel do at = k
	next := at < 0 ? (d > 0 ? 0 : len(vis) - 1) : clamp(at + d, 0, len(vis) - 1)
	sp_pol_select_idx(vis[next])
	sp_md_selected()
}

// Esc after a field and the confirmation: an open editor closes (its changes dropped); while it
// saves, Esc waits (Settings stays).
@(private = "file")
sp_pol_escape :: proc() -> bool {
	if !sp_pol.editing do return false
	if !sp_pol.op.active do sp_pol_cancel()
	return true
}

sp_pol_kind_label :: proc(kind: string) -> string {
	for k, i in SP_POLICY_KINDS do if k == kind do return SP_POLICY_KIND_LABELS[i]
	return kind
}

sp_pol_rule_label :: proc(rule: string) -> string {
	for r, i in SP_POLICY_RULES do if r == rule do return SP_POLICY_RULE_LABELS[i]
	return rule
}

// What a policy does, in one sentence.
@(private = "file")
sp_pol_what :: proc(pol: core.Atlas_Wire_Policy) -> string {
	switch pol.kind {
	case core.POLICY_KIND_ERROR_STREAK:
		return fmt.tprintf("After %d failing tool calls in a row, Deckhand sends the agent a short reminder to step back and try something else.", pol.threshold)
	case core.POLICY_KIND_EXACT_RETRY:
		return fmt.tprintf("After %d identical tool calls in a row, Deckhand sends the agent a short reminder to read the error before retrying.", pol.threshold)
	case core.POLICY_KIND_COMMAND_GUARD:
		return fmt.tprintf("Steps in when an agent runs a command this rule covers: %s.", strings.to_lower(sp_pol_rule_label(pol.rule), context.temp_allocator))
	}
	return ""
}

// "pi, Claude Code" for a stored harness list ("" = every one).
@(private = "file")
sp_pol_harness_names :: proc(csv: string) -> string {
	if strings.trim_space(csv) == "" do return "All: pi, Claude Code and Codex"
	parts := make([dynamic]string, 0, 3, context.temp_allocator)
	for part in strings.split(csv, ",", context.temp_allocator) {
		t := strings.to_lower(strings.trim_space(part), context.temp_allocator)
		if t == "" do continue
		named := t
		for hk, hi in SP_POLICY_HARNESSES do if hk == t do named = SP_POLICY_HARNESS_LABELS[hi]
		append(&parts, named)
	}
	return strings.join(parts[:], ", ", context.temp_allocator)
}

// The projects of a stored list, by name ("" = all projects).
sp_pol_project_names :: proc(csv: string) -> string {
	parts := make([dynamic]string, 0, 4, context.temp_allocator)
	for part in strings.split(csv, ",", context.temp_allocator) {
		t := strings.trim_space(part)
		if t != "" do append(&parts, sp_project_name(core.scope_canonical_project(t, context.temp_allocator)))
	}
	if len(parts) == 0 do return "All projects"
	return strings.join(parts[:], ", ", context.temp_allocator)
}

// A date: "Mar 4" this year, "Mar 4, 2025" before (0: "").
sp_day_label :: proc(ts: i64) -> string {
	if ts <= 0 do return ""
	y, mon, d := time.date(time.unix(ts, 0))
	@(static, rodata) names := [12]string{"Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"}
	now_y, _, _ := time.date(time.now())
	if y != now_y do return fmt.tprintf("%s %d, %d", names[int(mon) - 1], d, y)
	return fmt.tprintf("%s %d", names[int(mon) - 1], d)
}

// A fact of a detail: its label, then its value, wrapped (nothing when the value is "").
sp_fact_row :: proc(label, value: string, inner: f32) {
	if value == "" do return
	th := theme()
	lw := min(px(130), inner * 0.35)
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2)}}) {
		if clay.UI()({layout = {sizing = {clay.SizingFixed(lw), clay.SizingFit()}}}) {
			clay.TextDynamic(clip(label, lw, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
		}
		vl, _ := wrap_clip(value, max(px(60), inner - lw - px(SP_2)), 40, FONT_UI_SMALL)
		clay.TextDynamic(vl, txt_wrap(th.text, FONT_UI_SMALL))
	}
}

// Long text in a scroll box no taller than it needs (at most sp_scroll_box_h()).
sp_fit_scroll_box :: proc(id: clay.ElementId, text: string, w: f32) {
	inner := max(px(40), w - px(2 * SP_2 + FILES_SCROLL_THUMB + 2))
	n := len(sp_wrap_lines(text, inner, FONT_UI_SMALL))
	fkind, _ := font_id_split(FONT_UI_SMALL)
	need := f32(max(n, 1)) * max(text_line_height(fkind), 1) + px(2 * SP_1 + 4)
	sp_scroll_box(id, text, w, min(need, sp_scroll_box_h()), mono = false)
}

@(private = "file")
sp_pol_open_projects_picker :: proc(anchor: [4]f32) {
	cur := make([dynamic]string, 0, 8, context.temp_allocator)
	for part in strings.split(tf_text(&sp_pol.projects_field), ",", context.temp_allocator) {
		if t := strings.trim_space(part); t != "" do append(&cur, t)
	}
	on_apply :: proc(ids: []string, _: rawptr) {
		tf_set(&sp_pol.projects_field, strings.join(ids, ", ", context.temp_allocator))
		app.redraw = true
	}
	sp_project_picker_open(anchor, cur[:], on_apply)
}

// ---- Section 3.2: Policies & Guardrails ----

sp_section_policies :: proc(w: f32) {
	th := theme()
	atlas_res_ensure(.Policies)
	atlas_res_ensure(.Ledger)
	slot := &atlas_page.res[.Policies]

	// Toolbar (responsive flow rows)
	sug_lbl := atlas_op_in_flight(.Policy_Suggest) ? "Checking…" : "Check past sessions for loops"
	loading := slot.loaded && atlas_load_show_header(slot.load)
	{
		pws := [4]f32{sp_ex_btn_w("+ New policy"), sp_ex_btn_w(sug_lbl), sp_ex_btn_w("Refresh"), loading ? text_w("Loading…", FONT_UI_SMALL) : 0}
		for r in ui_flow_rows(pws[:loading ? 4 : 3], w, px(SP_2)) {
			if clay.UI()({layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					switch idx {
					case 0: sp_ex_btn(clay.ID("sp_pol_new"), "+ New policy", {kind = .Pol_New_Start}, primary = true, max_w = w)
					case 1: sp_ex_btn(clay.ID("sp_pol_sug"), sug_lbl, {kind = .Pol_Suggest_Run}, disabled = atlas_op_in_flight(.Policy_Suggest), max_w = w, tip = "Look through recent sessions for loops a policy would have caught")
					case 2: sp_ex_btn(clay.ID("sp_pol_ref"), "Refresh", {kind = .Pol_Refresh}, max_w = w)
					case 3: clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
					}
				}
			}
		}
	}
	atlas_res_err(.Policies, "policies", w)

	md := sp_md_begin(w, {step = sp_pol_step, filter = &sp_pol.search, filter_text = clay.ID("sp_pol_q_text"), filter_box = clay.ID("sp_pol_q_box"), escape = sp_pol_escape})
	if sp_md_row(md) {
		sel_idx := sp_pol_find_selected()
		if sp_md_list(md) {
			qbox := clay.ID("sp_pol_q_box")
			ui_hit_reg(qbox, Hit_Spage_Ex{kind = .Pol_Search_Box})
			ui_text_input({box_id = qbox, text_id = clay.ID("sp_pol_q_text"), field = &sp_pol.search, placeholder = "Filter policies…", focused = sp_field_focused(&sp_pol.search), width = md.list_inner_w, height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})
			vis := sp_pol_visible()
			clay.TextDynamic(fmt.tprintf("POLICIES (%d)", len(atlas_page.policies)), txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
			if sp_md_scroll(.List) {
				if len(atlas_page.policies) == 0 {
					empty_state("No runtime policies yet", "They watch pi, Claude Code and Codex tabs for loops and risky commands. Click + New policy, or Check past sessions for loops.", md.list_inner_w)
				} else if len(vis) == 0 {
					empty_state("No matching policies", "Clear the filter to see them all.", md.list_inner_w)
				}
				row_inner := max(px(60), md.list_inner_w - px(2 * SP_2))
				for i in vis {
					pol := atlas_page.policies[i]
					on := i == sel_idx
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
						sub := pol.rule != "" ? fmt.tprintf("%s · %s", sp_pol_kind_label(pol.kind), sp_pol_rule_label(pol.rule)) : sp_pol_kind_label(pol.kind)
						clay.TextDynamic(clip(sub, row_inner, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
					}
					if on do sp_md_keep_selected(rid)
				}
			}
		}
		key := ""
		if sp_pol.editing do key = sp_pol.is_new ? "\x00new" : fmt.tprintf("\x00edit:%s", sp_pol.selected_id)
		else if sel_idx >= 0 do key = atlas_page.policies[sel_idx].id
		if sp_md_detail(md, key) {
			if sp_pol.editing {
				saving := sp_pol.op.active
				acts := []Sp_Md_Action{
					{id = clay.ID("sp_pol_save"), label = saving ? "Saving…" : "Save", hit = {kind = .Pol_Save}, primary = true, disabled = saving},
					{id = clay.ID("sp_pol_cancel"), label = "Cancel", hit = {kind = .Pol_Cancel}, disabled = saving, tip = "Esc"},
				}
				title := sp_pol.is_new ? "New policy" : tf_text(&sp_pol.id_field)
				discard := Sp_Md_Confirm{text = sp_pol.is_new ? "Discard this new policy?" : fmt.tprintf("Discard your changes to %s?", title), ok_label = "Discard", ok = {kind = .Pol_Discard}}
				sp_md_header(md, title, {{sp_pol.is_new ? "New" : "Editing", th.accent}}, acts, sp_md_confirm_shown("discard") ? &discard : nil)
				if sp_pol.err != "" do ui_err_line(sp_pol.err, md.detail_w - px(2 * SP_3), max_lines = 3) // pinned, beside Save
				if sp_md_scroll(.Detail, SP_2) do sp_pol_editor_form(md.detail_inner_w)
			} else if sel_idx >= 0 {
				pol := atlas_page.policies[sel_idx]
				mutating := atlas_row_mutating(.Policy_Toggle, pol.id)
				undo_cid: u64 = 0
				pol_eid := fmt.tprintf("policy:%s", pol.id)
				for ch in atlas_page.led_changes {
					if ch.undoable && ch.entry_id == pol_eid {
						undo_cid = ch.change_id
						break
					}
				}
				acts := make([dynamic]Sp_Md_Action, 0, 3, context.temp_allocator)
				append(&acts, Sp_Md_Action{id = clay.ID("sp_pol_edit_btn"), label = "Edit", hit = {kind = .Pol_Edit_Start, idx = sel_idx}, primary = true})
				append(&acts, Sp_Md_Action{id = clay.ID("sp_pol_tog"), label = mutating ? "Updating…" : (pol.enabled ? "Disable" : "Enable"), hit = {kind = .Pol_Toggle_Row, idx = sel_idx}, disabled = mutating})
				if undo_cid > 0 {
					undoing := atlas_op_in_flight(.Ledger_Undo, uval = undo_cid)
					append(&acts, Sp_Md_Action{id = clay.ID("sp_pol_undo"), label = undoing ? "Undoing…" : "Undo", hit = {kind = .Pol_Undo_Row, uval = undo_cid}, disabled = undoing, tip = "Undo this policy's last change"})
				}
				badges := []Sp_Md_Badge{
					{sp_pol_kind_label(pol.kind), th.text_muted},
					{pol.enabled ? "Enabled" : "Disabled", pol.enabled ? th.done : th.text_muted},
					{pol.shadow_active ? "Shadow mode" : "", th.waiting},
				}
				sp_md_header(md, pol.id, badges, acts[:])
				if sp_md_scroll(.Detail, SP_2) do sp_pol_detail_view(pol, md.detail_inner_w)
			} else {
				sp_md_header(md, "Policies")
				if sp_md_scroll(.Detail, SP_2) {
					el, _ := wrap_clip("Pick a policy, or click + New policy. Policies watch pi, Claude Code and Codex tabs.", md.detail_inner_w, 3, FONT_UI_SMALL)
					clay.TextDynamic(el, txt_wrap(th.text_muted, FONT_UI_SMALL))
				}
			}
		}
	}
}

@(private = "file")
sp_pol_detail_view :: proc(pol: core.Atlas_Wire_Policy, inner: f32) {
	th := theme()
	if what := sp_pol_what(pol); what != "" {
		wl, _ := wrap_clip(what, inner, 4, FONT_UI_SMALL)
		clay.TextDynamic(wl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
	}
	if pol.why != "" {
		wl, _ := wrap_clip(fmt.tprintf("Why: %s", pol.why), inner, 20, FONT_UI_SMALL)
		clay.TextDynamic(wl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
	}
	shadow := "Off"
	if pol.shadow_mode do shadow = pol.shadow_until_ts > 0 ? fmt.tprintf("Until %s", sp_day_label(pol.shadow_until_ts)) : "On"
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), layoutDirection = .TopToBottom}}) {
		sp_fact_row("Kind", sp_pol_kind_label(pol.kind), inner)
		sp_fact_row("Rule", sp_pol_rule_label(pol.rule), inner)
		sp_fact_row("Threshold", fmt.tprintf("%d", pol.threshold), inner)
		sp_fact_row("Max per session", fmt.tprintf("%d", pol.max_triggers_per_session), inner)
		sp_fact_row("Harnesses", sp_pol_harness_names(pol.scope_harnesses), inner)
		sp_fact_row("Projects", sp_pol_project_names(pol.scope_projects), inner)
		sp_fact_row("Models", strings.trim_space(pol.scope_models) != "" ? pol.scope_models : "All models", inner)
		sp_fact_row("Shadow mode", shadow, inner)
		sp_fact_row("Shadow hits (7 days)", pol.shadow_mode || pol.shadow_hits_7d > 0 ? fmt.tprintf("%d", pol.shadow_hits_7d) : "", inner)
		sp_fact_row("Created by", pol.created_by, inner)
		sp_fact_row("Created", sp_day_label(pol.created_ts), inner)
		sp_fact_row("Updated", sp_day_label(pol.updated_ts), inner)
	}
	if pol.shadow_summary != "" {
		shl, _ := wrap_clip(pol.shadow_summary, inner, 6, FONT_UI_SMALL)
		clay.TextDynamic(shl, txt_wrap(th.waiting, FONT_UI_SMALL))
	}
	if pol.nudge_text != "" {
		clay.Text("What the agent is told", txt_single(th.text_muted, FONT_UI_SMALL))
		sp_fit_scroll_box(clay.ID("sp_pol_nudge"), pol.nudge_text, inner)
	}
}

// A labelled on/off switch of the editor (the click is the hit's).
@(private = "file")
sp_pol_switch :: proc(id: clay.ElementId, label: string, on: bool, hit: Hit_Spage_Ex) {
	th := theme()
	ui_hit_reg(id, hit)
	if clay.UI(id)({layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(SEGMENT_H))}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		switch_control(on)
		clay.TextDynamic(label, txt_single(th.text, FONT_UI_SMALL))
	}
}

@(private = "file")
sp_pol_editor_form :: proc(inner: f32) {
	th := theme()
	fw := clamp(inner, px(120), px(420))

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
	clay.Text("Kind", txt_single(th.text_muted, FONT_UI_SMALL))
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
		clay.Text("Rule (vetted by Deckhand)", txt_single(th.text_muted, FONT_UI_SMALL))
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

	// Enabled & Shadow mode switches
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_4), childAlignment = {y = .Center}}}) {
		sp_pol_switch(clay.ID("sp_pol_en"), "Enabled", sp_pol.enabled, {kind = .Pol_Enabled_Toggle})
		sp_pol_switch(clay.ID("sp_pol_sh"), "Shadow mode (watch only)", sp_pol.shadow_mode, {kind = .Pol_Shadow_Toggle})
	}

	// Numeric parameters (Threshold, Max per session, Shadow days)
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		nw := clamp((fw - px(2 * SP_2)) / 3, px(64), px(110))
		if clay.UI()({layout = {sizing = {clay.SizingFixed(nw), clay.SizingFit()}, childGap = pu(2), layoutDirection = .TopToBottom}}) {
			clay.Text("Threshold", txt_single(th.text_muted, FONT_UI_SMALL))
			tbox := clay.ID("sp_pol_thr_box")
			ui_hit_reg(tbox, Hit_Spage_Ex{kind = .Pol_Field_Threshold})
			ui_text_input({box_id = tbox, text_id = clay.ID("sp_pol_thr_text"), field = &sp_pol.threshold_field, placeholder = "3", focused = sp_field_focused(&sp_pol.threshold_field), width = nw, height = FIELD_H, radius = RADIUS_SM})
		}
		if clay.UI()({layout = {sizing = {clay.SizingFixed(nw), clay.SizingFit()}, childGap = pu(2), layoutDirection = .TopToBottom}}) {
			clay.Text("Max per session", txt_single(th.text_muted, FONT_UI_SMALL))
			mbox := clay.ID("sp_pol_max_box")
			ui_hit_reg(mbox, Hit_Spage_Ex{kind = .Pol_Field_Max_Triggers})
			ui_text_input({box_id = mbox, text_id = clay.ID("sp_pol_max_text"), field = &sp_pol.max_trig_field, placeholder = "3", focused = sp_field_focused(&sp_pol.max_trig_field), width = nw, height = FIELD_H, radius = RADIUS_SM})
		}
		if sp_pol.shadow_mode {
			if clay.UI()({layout = {sizing = {clay.SizingFixed(nw), clay.SizingFit()}, childGap = pu(2), layoutDirection = .TopToBottom}}) {
				clay.Text("Shadow days", txt_single(th.text_muted, FONT_UI_SMALL))
				sbox := clay.ID("sp_pol_sdays_box")
				ui_hit_reg(sbox, Hit_Spage_Ex{kind = .Pol_Field_Shadow_Days})
				sdays_ph := sp_pol.is_new ? "7" : "keep current"
				ui_text_input({box_id = sbox, text_id = clay.ID("sp_pol_sdays_text"), field = &sp_pol.shadow_days_field, placeholder = sdays_ph, focused = sp_field_focused(&sp_pol.shadow_days_field), width = nw, height = FIELD_H, radius = RADIUS_SM})
			}
		}
	}

	// Harnesses
	clay.Text("Harnesses (none picked: all three)", txt_single(th.text_muted, FONT_UI_SMALL))
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
		for _, hi in SP_POLICY_HARNESSES {
			sp_ex_btn(clay.ID("sp_pol_h", u32(hi)), SP_POLICY_HARNESS_LABELS[hi], {kind = .Pol_Harness_Toggle, idx = hi}, active = sp_pol.harnesses[hi])
		}
	}

	// Projects (the one project picker)
	clay.Text("Projects", txt_single(th.text_muted, FONT_UI_SMALL))
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_pol_proj_pick"), "Projects ▾", {kind = .Pol_Projects_Pick})
		names := sp_pol_project_names(tf_text(&sp_pol.projects_field))
		pl, _ := wrap_clip(names, max(px(60), inner - sp_ex_btn_w("Projects ▾") - px(SP_2)), 6, FONT_UI_SMALL)
		clay.TextDynamic(pl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
	}

	// Models
	clay.Text("Models (comma-separated; empty: all models)", txt_single(th.text_muted, FONT_UI_SMALL))
	modbox := clay.ID("sp_pol_mod_box")
	ui_hit_reg(modbox, Hit_Spage_Ex{kind = .Pol_Field_Models})
	ui_text_input({box_id = modbox, text_id = clay.ID("sp_pol_mod_text"), field = &sp_pol.models_field, placeholder = "e.g. sonnet, qwen", focused = sp_field_focused(&sp_pol.models_field), width = fw, height = FIELD_H, radius = RADIUS_SM})

	// Why
	clay.Text("Why", txt_single(th.text_muted, FONT_UI_SMALL))
	wbox := clay.ID("sp_pol_why_box")
	ui_hit_reg(wbox, Hit_Spage_Ex{kind = .Pol_Field_Why})
	ui_text_input({box_id = wbox, text_id = clay.ID("sp_pol_why_text"), field = &sp_pol.why_field, placeholder = "Why this policy exists", focused = sp_field_focused(&sp_pol.why_field), width = fw, height = FIELD_H, radius = RADIUS_SM})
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
		sp_pol_pick(h.idx)
	case .Pol_Discard:
		if !sp_md_confirm_shown("discard") || sp_pol.op.active do break
		sp_md_confirm_close()
		sp_pol_select_idx(sp_pol.pending_idx)
		sp_md_selected()
	case .Pol_Search_Box:
		sp_focus_field(&sp_pol.search, clay.ID("sp_pol_q_text"), clay.ID("sp_pol_q_box"))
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
		return sp_mods_click(h)
	}
	return true
}
