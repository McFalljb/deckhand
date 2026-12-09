package main

// Settings -> Skills Master-Detail page:
//   - Reuses atlas_page.res[.Skills] & atlas_skill_* ops/drawers (adopt, bulk adopt, trust-all, remove).
//   - Left pane: searchable list with filter chips
//     All | Deckhand | Native | Atlas Learned | Shadowed | Stale | Archived,
//     plus + New Skill, Adopt All Native…, and Sync Updated (N).
//   - Right pane: Form | Raw SKILL.md toggle (responsive single-column fallback when narrow),
//     exposing ALL Skill capabilities:
//       - + New Skill drawer (core.Skill_Write{op = "add"})
//       - Lock / Unlock toggle (core.Skill_Write{op = "update", locked / unlock})
//       - Pin toggle / button (core.Skill_Graduate{pinned = true})
//       - allow_atlas_patches toggle (core.Skill_Set_Scope)
//       - scope_models editor (core.Skill_Write{op = "update", scope_models = ...})
//       - last_used & evidence metadata display
//       - Verify / Lint actions (core.Skill_Lint & core.Skill_Verify static + confirm-gated checks)
//       - Searchable project multi-picker (no cap), 5-harness toggles, native adopt, Archive/Unarchive,
//         and confirm-gated Remove.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core"
import clay "../build/clay-odin"

Sp_Skill_Filter :: enum u8 {
	All,
	Deckhand,
	Native,
	Atlas_Learned,
	Shadowed,
	Stale,
	Archived,
}

SP_SKILL_FILTER_LABELS := [Sp_Skill_Filter]string{
	.All           = "All",
	.Deckhand      = "Deckhand",
	.Native        = "Native",
	.Atlas_Learned = "Atlas Learned",
	.Shadowed      = "Shadowed",
	.Stale         = "Stale",
	.Archived      = "Archived",
}

Sp_Skill_View_Mode :: enum u8 {
	Form,
	Raw,
}

Sp_Wire_Skill_Lint :: struct {
	ok:     bool     `json:"ok"`,
	issues: []string `json:"issues"`,
}

Sp_Wire_Skill_Verify :: struct {
	ok:               bool       `json:"ok"`,
	name:             string     `json:"name"`,
	status:           string     `json:"status"`,
	lint_ok:          bool       `json:"lint_ok"`,
	commands_found:   []string   `json:"commands_found"`,
	commands_missing: []string   `json:"commands_missing"`,
	checks_digest:    string     `json:"checks_digest"`,
	verified:         bool       `json:"verified"`,
	summary:          string     `json:"summary"`,
	lint_issues:      []string   `json:"lint_issues"`,
}

Sp_Skill_State :: struct {
	search_field:      Text_Field,
	filter:            Sp_Skill_Filter,
	view_mode:         Sp_Skill_View_Mode,
	sel_is_native:     bool,
	sel_key:           string, // heap; skill name or native source_path
	// Per-selected skill scope_models field
	models_for_skill:  string, // heap
	models_field:      Text_Field,
	// + New Skill drawer
	new_open:          bool,
	new_name_field:    Text_Field,
	new_desc_field:    Text_Field,
	new_body_field:    Text_Field,
	body_caret_shown:  string, // temp (current layout)
	body_caret_at:     int,
	new_models_field:  Text_Field,
	new_projects_csv:  string, // heap
	new_harnesses:     [ATLAS_HARNESS_COUNT]bool,
	new_err:           string, // heap
	new_op:            Client_Async,
	// Lock / scope_models update async
	write_op:          Client_Async,
	write_label:       string, // heap
	// Verify / Lint async & latest result
	verify_op:         Client_Async,
	verify_for_skill:  string, // heap
	verify_is_lint:    bool,
	verify_ok:         bool,
	verify_summary:    string, // heap
	verify_digest:     string, // heap
	verify_issues:     [dynamic]string, // heap items
	verify_has_result: bool,
}

sp_skill: Sp_Skill_State

SP_NEW_SKILL_STARTER_BODY :: "1. Run `git status` and verify the workspace is clean.\n2. Run `./build.sh test` and check exit 0.\n\n## Error Recovery\n- Test failure: inspect the first failing assertion and re-run."

sp_skill_select_deckhand_idx :: proc(idx: int) {
	if idx < 0 || idx >= len(atlas_page.skills) do return
	sp_clear_active_field()
	sk := atlas_page.skills[idx]
	sp_skill.sel_is_native = false
	sp_sections_set_str(&sp_skill.sel_key, sk.name)
	sp_skill_sync_models_field(sk)
	if sp_skill.verify_for_skill != sk.name do sp_skill_clear_verify()
}

sp_skill_select_native_idx :: proc(idx: int) {
	if idx < 0 || idx >= len(atlas_page.native_skills) do return
	sp_clear_active_field()
	ns := atlas_page.native_skills[idx]
	sp_skill.sel_is_native = true
	sp_sections_set_str(&sp_skill.sel_key, ns.source_path)
}

@(private = "file")
sp_skill_sync_models_field :: proc(sk: core.Atlas_Wire_Deckhand_Skill) {
	sp_sections_set_str(&sp_skill.models_for_skill, sk.name)
	tf_set(&sp_skill.models_field, atlas_join_csv(sk.scope_models))
}

@(private = "file")
sp_skill_clear_verify :: proc() {
	heap := runtime.heap_allocator()
	sp_skill.verify_has_result = false
	sp_skill.verify_ok = false
	sp_sections_set_str(&sp_skill.verify_for_skill, "")
	sp_sections_set_str(&sp_skill.verify_summary, "")
	sp_sections_set_str(&sp_skill.verify_digest, "")
	for s in sp_skill.verify_issues do delete(s, heap)
	clear(&sp_skill.verify_issues)
}

@(private = "file")
sp_skill_ensure_selection :: proc() -> (dh_idx: int, nat_idx: int) {
	if sp_skill.sel_is_native {
		for ns, i in atlas_page.native_skills do if ns.source_path == sp_skill.sel_key do return -1, i
		sp_skill.sel_is_native = false
	}
	for sk, i in atlas_page.skills {
		if sk.name == sp_skill.sel_key {
			if sp_skill.models_for_skill != sk.name do sp_skill_sync_models_field(sk)
			return i, -1
		}
	}
	if len(atlas_page.skills) > 0 {
		sp_skill_select_deckhand_idx(0)
		return 0, -1
	}
	if len(atlas_page.native_skills) > 0 {
		sp_skill_select_native_idx(0)
		return -1, 0
	}
	return -1, -1
}

// ---- Async ops for + New Skill, Lock/Unlock, scope_models, Verify/Lint ----

sp_skill_new_open :: proc() {
	sp_skill.new_open = true
	sp_skill.new_body_field.multiline = true
	tf_set(&sp_skill.new_name_field, "")
	tf_set(&sp_skill.new_desc_field, "")
	tf_set(&sp_skill.new_body_field, SP_NEW_SKILL_STARTER_BODY)
	tf_end(&sp_skill.new_body_field, false)
	tf_set(&sp_skill.new_models_field, "")
	sp_sections_set_str(&sp_skill.new_projects_csv, "")
	sp_skill.new_harnesses = {}
	sp_sections_set_str(&sp_skill.new_err, "")
	sp_focus_field(&sp_skill.new_name_field, clay.ID("sp_sk_new_name_text"), clay.ID("sp_sk_new_name_box"))
	app.redraw = true
}

sp_skill_new_submit :: proc() {
	if sp_skill.new_op.active do return
	name := strings.to_lower(strings.trim_space(tf_text(&sp_skill.new_name_field)), context.temp_allocator)
	desc := strings.trim_space(tf_text(&sp_skill.new_desc_field))
	body := strings.trim_space(tf_text(&sp_skill.new_body_field))
	models := strings.trim_space(tf_text(&sp_skill.new_models_field))
	if name == "" {
		sp_sections_set_str(&sp_skill.new_err, "Skill slug is required (e.g. deploy-check).")
		app.redraw = true
		return
	}
	if desc == "" {
		sp_sections_set_str(&sp_skill.new_err, "Description is required.")
		app.redraw = true
		return
	}
	if body == "" do body = SP_NEW_SKILL_STARTER_BODY
	hp := make([dynamic]string, 0, ATLAS_HARNESS_COUNT, context.temp_allocator)
	for hk, hi in ATLAS_HARNESS_KEYS do if sp_skill.new_harnesses[hi] do append(&hp, hk)
	sh := strings.join(hp[:], ",", context.temp_allocator)
	sp_sections_set_str(&sp_skill.new_err, "")
	cmd := core.Skill_Write{
		op              = "add",
		name            = name,
		description     = desc,
		body            = body,
		scope_projects  = sp_skill.new_projects_csv,
		scope_harnesses = sh,
		scope_models    = models,
	}
	r, ready, err := client_async_start(&sp_skill.new_op, cmd)
	if err != "" {
		sp_sections_set_str(&sp_skill.new_err, err)
		app.redraw = true
		return
	}
	if ready do sp_skill_new_apply(r, name)
	app.redraw = true
}

@(private = "file")
sp_skill_new_apply :: proc(r: core.Result, name: string) {
	if !r.ok {
		sp_sections_set_str(&sp_skill.new_err, r.error != "" ? r.error : "Could not create skill")
		app.redraw = true
		return
	}
	if r.pending {
		sp_sections_set_str(&sp_skill.new_err, "Background core reply did not finish")
		app.redraw = true
		return
	}
	sp_skill.new_open = false
	sp_sections_set_str(&sp_skill.new_err, "")
	if name != "" {
		sp_skill.sel_is_native = false
		sp_sections_set_str(&sp_skill.sel_key, name)
	}
	sp_clear_active_field()
	toast_show(fmt.tprintf("Created skill %s", name))
	atlas_res_invalidate({.Skills}, refresh = true)
	app.redraw = true
}

@(private = "file")
sp_skill_write_start :: proc(cmd: core.Command, ok_msg: string) {
	if sp_skill.write_op.active do return
	sp_sections_set_str(&sp_skill.write_label, ok_msg)
	r, ready, err := client_async_start(&sp_skill.write_op, cmd)
	if err != "" {
		sp_sections_set_str(&sp_skill.write_label, "")
		toast_show(err, err = true)
		return
	}
	if ready do sp_skill_write_apply(r, ok_msg)
	app.redraw = true
}

@(private = "file")
sp_skill_write_apply :: proc(r: core.Result, ok_msg: string) {
	sp_sections_set_str(&sp_skill.write_label, "")
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Skill update failed", err = true)
		return
	}
	if r.pending {
		toast_show("Skill update did not finish", err = true)
		return
	}
	toast_show(ok_msg != "" ? ok_msg : "Skill updated")
	atlas_res_invalidate({.Skills}, refresh = true)
	app.redraw = true
}

@(private = "file")
sp_skill_read_raw_file :: proc(path: string, allocator := context.temp_allocator) -> string {
	if path == "" || !os.exists(path) do return ""
	data, err := os.read_entire_file(path, allocator)
	if err != nil do return ""
	return string(data)
}

sp_skill_run_lint :: proc(sk: core.Atlas_Wire_Deckhand_Skill) {
	if sp_skill.verify_op.active do return
	raw := sp_skill_read_raw_file(sk.path, context.temp_allocator)
	if raw == "" {
		toast_show("Could not read SKILL.md for linting", err = true)
		return
	}
	sp_skill_clear_verify()
	sp_sections_set_str(&sp_skill.verify_for_skill, sk.name)
	sp_skill.verify_is_lint = true
	r, ready, err := client_async_start(&sp_skill.verify_op, core.Skill_Lint{content = raw})
	if err != "" {
		toast_show(err, err = true)
		return
	}
	if ready do sp_skill_verify_apply(r, true)
	app.redraw = true
}

sp_skill_run_verify :: proc(sk: core.Atlas_Wire_Deckhand_Skill, run_checks: bool) {
	if sp_skill.verify_op.active do return
	proj := atlas_focused_project_root(context.temp_allocator)
	if run_checks && proj == "" {
		toast_show("Focus a local git project before running skill verification checks", err = true)
		return
	}
	digest := run_checks ? strings.clone(sp_skill.verify_digest, context.temp_allocator) : ""
	sp_sections_set_str(&sp_skill.verify_for_skill, sk.name)
	sp_skill.verify_is_lint = false
	r, ready, err := client_async_start(&sp_skill.verify_op, core.Skill_Verify{
		name           = sk.name,
		project_root   = proj,
		run_checks     = run_checks,
		confirm_digest = digest,
	})
	if err != "" {
		toast_show(err, err = true)
		return
	}
	if ready do sp_skill_verify_apply(r, false)
	app.redraw = true
}

sp_skill_verify_apply :: proc(r: core.Result, is_lint: bool) {
	heap := runtime.heap_allocator()
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Skill verification failed", err = true)
		return
	}
	for s in sp_skill.verify_issues do delete(s, heap)
	clear(&sp_skill.verify_issues)
	if is_lint {
		wire: Sp_Wire_Skill_Lint
		if ok, _ := core.atlas_wire_decode(r.data, &wire, context.temp_allocator); ok {
			sp_skill.verify_has_result = true
			sp_skill.verify_ok = wire.ok
			sp_sections_set_str(&sp_skill.verify_summary, wire.ok ? "Lint passed (0 issues)" : fmt.tprintf("Lint found %d issue(s)", len(wire.issues)))
			for iss in wire.issues do append(&sp_skill.verify_issues, strings.clone(iss, heap))
		} else {
			sp_skill.verify_has_result = true
			sp_skill.verify_ok = false
			sp_sections_set_str(&sp_skill.verify_summary, "Could not parse skill lint response")
			toast_show("Could not parse skill lint response", err = true)
		}
	} else {
		wire: Sp_Wire_Skill_Verify
		if ok, _ := core.atlas_wire_decode(r.data, &wire, context.temp_allocator); ok {
			sp_skill.verify_has_result = true
			sp_skill.verify_ok = wire.verified
			sp_sections_set_str(&sp_skill.verify_summary, wire.summary != "" ? wire.summary : (wire.verified ? "Verified" : "Verification failed"))
			sp_sections_set_str(&sp_skill.verify_digest, wire.checks_digest)
			for iss in wire.lint_issues do append(&sp_skill.verify_issues, strings.clone(iss, heap))
			for cm in wire.commands_missing do append(&sp_skill.verify_issues, strings.clone(fmt.tprintf("Missing command: %s", cm), heap))
		} else {
			sp_skill.verify_has_result = true
			sp_skill.verify_ok = false
			sp_sections_set_str(&sp_skill.verify_summary, "Could not parse skill verification response")
			toast_show("Could not parse skill verification response", err = true)
		}
	}
	app.redraw = true
}

sp_skill_tick :: proc(timeout := CLIENT_ASYNC_DEFAULT_TIMEOUT) -> bool {
	changed := false
	if status, r := client_async_poll(&sp_skill.new_op, timeout); status != .Idle && status != .Pending {
		changed = true
		#partial switch status {
		case .Done:      sp_skill_new_apply(r, strings.to_lower(strings.trim_space(tf_text(&sp_skill.new_name_field)), context.temp_allocator))
		case .Lost:      sp_sections_set_str(&sp_skill.new_err, LOST_NOTE)
		case .Timed_Out: sp_sections_set_str(&sp_skill.new_err, "Timed out creating skill")
		}
	}
	if status, r := client_async_poll(&sp_skill.write_op, timeout); status != .Idle && status != .Pending {
		changed = true
		lbl := strings.clone(sp_skill.write_label, context.temp_allocator)
		#partial switch status {
		case .Done:      sp_skill_write_apply(r, lbl)
		case .Lost:      toast_show(LOST_NOTE, err = true)
		case .Timed_Out: toast_show("Timed out updating skill", err = true)
		}
	}
	if status, r := client_async_poll(&sp_skill.verify_op, timeout); status != .Idle && status != .Pending {
		changed = true
		is_lint := sp_skill.verify_is_lint
		#partial switch status {
		case .Done:      sp_skill_verify_apply(r, is_lint)
		case .Lost:      toast_show(LOST_NOTE, err = true)
		case .Timed_Out: toast_show("Timed out verifying skill", err = true)
		}
	}
	return changed
}

sp_skill_async_clear :: proc(abandon := false) {
	client_async_drop(&sp_skill.new_op, abandon = abandon)
	client_async_drop(&sp_skill.write_op, abandon = abandon)
	client_async_drop(&sp_skill.verify_op, abandon = abandon)
}

@(private = "file")
sp_skill_open_new_projects_picker :: proc(anchor: [4]f32) {
	cur_set := make(map[string]bool, 8, context.temp_allocator)
	for part in strings.split(sp_skill.new_projects_csv, ",", context.temp_allocator) {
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
		sp_sections_set_str(&sp_skill.new_projects_csv, strings.join(ids, ",", context.temp_allocator))
		app.redraw = true
	}
	picker_open_with({
		mode            = .Multi,
		kind            = .Custom,
		cb              = {on_apply = on_apply},
		anchor          = anchor,
		searchable      = true,
		empty_means_all = true,
		empty_all_label = "Global (all projects)",
		placeholder     = "Filter projects…",
		empty_text      = "No local projects found",
		apply_label     = "Apply",
		min_w           = 280,
		max_w           = 440,
	}, opts[:])
}

// ---- Section 2.4: Skills Master-Detail Layout ----

sp_section_skills :: proc(w: f32) {
	th := theme()
	atlas_res_ensure(.Skills)
	slot := &atlas_page.res[.Skills]
	atlas_scope_chip(w)

	dirty_n := 0
	for sk in atlas_page.skills do if sk.status != "archived" && sk.assets.dirty do dirty_n += 1
	adoptable_n := 0
	for ns in atlas_page.native_skills do if !ns.already_in_deckhand do adoptable_n += 1

	// Header action bar
	if clay.UI()({layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_sk_new"), sp_skill.new_open ? "Close" : "+ New Skill", {kind = .Skill_New_Toggle}, primary = !sp_skill.new_open, active = sp_skill.new_open)
		if adoptable_n > 0 {
			sp_ex_btn(clay.ID("sp_sk_adopt_all"), fmt.tprintf("Adopt All Native (%d)…", adoptable_n), {kind = .Skill_Adopt_All_Start})
		}
		if dirty_n > 0 {
			sp_ex_btn(clay.ID("sp_sk_trust_all"), fmt.tprintf("Sync Updated (%d)", dirty_n), {kind = .Skill_Trust_All}, warn = true)
		}
		spacer()
		if slot.loaded && atlas_load_show_header(slot.load) {
			clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
	atlas_res_err(.Skills, "skills", w)

	// Shared Atlas skill drawers (Adopt single, Adopt all, Confirm Remove) when open
	sp_skill_shared_drawers(w)
	// Inline + New Skill drawer
	if sp_skill.new_open do sp_skill_new_drawer(w)

	if !slot.loaded {
		if slot.load.async.active do clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		return
	}

	dh_idx, nat_idx := sp_skill_ensure_selection()
	wide := w >= px(640)
	left_w := wide ? clamp(w * 0.35, px(210), px(285)) : w
	right_w := wide ? max(px(280), w - left_w - px(SP_3)) : w

	if clay.UI()({
		layout = {
			sizing          = {clay.SizingFixed(w), clay.SizingFit()},
			childGap        = pu(SP_3),
			layoutDirection = wide ? .LeftToRight : .TopToBottom,
		},
	}) {
		sp_skill_master_list(left_w, dh_idx, nat_idx)
		sp_skill_detail_pane(right_w, dh_idx, nat_idx)
	}
}

@(private = "file")
sp_skill_shared_drawers :: proc(w: f32) {
	th := theme()
	inner := max(px(120), w - px(2 * SP_3))
	if sa, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); ok {
		if clay.UI()(atlas_card_cfg(SP_3, SP_2, bg = with_alpha(th.accent, 0.08), border_col = with_alpha(th.accent, 0.6))) {
			clay.TextDynamic(fmt.tprintf("Adopt Native Skill: %s", sa.slug), txt_single(th.text, WEIGHT_BOLD))
			sl, _ := wrap_clip(fmt.tprintf("From: %s (%s · %s)", core.fs_display(sa.source_path), sa.harness, sa.account), inner, 2, FONT_UI_SMALL)
			clay.TextDynamic(sl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
			if sa.conflict {
				cl, _ := wrap_clip("A Deckhand skill with this slug already exists.", inner, 2, FONT_UI_SMALL)
				clay.TextDynamic(cl, txt_wrap(th.waiting, FONT_UI_SMALL))
			}
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				if sa.can_archive {
					atlas_pill_btn(clay.ID("sp_sk_ad_arch"), sa.archive_source ? "☑ Archive native copy" : "☐ Archive native copy", {what = .Native_Skill_Adopt_Toggle_Archive}, active = sa.archive_source)
				}
				if sa.conflict {
					atlas_pill_btn(clay.ID("sp_sk_ad_ren"), "Use alternate slug", {what = .Native_Skill_Adopt_Rename})
				}
				spacer()
				busy := atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Single_Confirm
				atlas_pill_btn(clay.ID("sp_sk_ad_no"), "Cancel", {what = .Native_Skill_Adopt_Cancel})
				atlas_pill_btn(clay.ID("sp_sk_ad_ok"), busy ? "Adopting…" : "Confirm Adopt", {what = .Native_Skill_Adopt_Confirm}, active = !busy)
			}
		}
	} else if aa, ok := atlas_page.drawer.(Atlas_Drawer_Skills_Adopt_All); ok {
		if clay.UI()(atlas_card_cfg(SP_3, SP_2, bg = with_alpha(th.accent, 0.08), border_col = with_alpha(th.accent, 0.6))) {
			clay.TextDynamic(fmt.tprintf("Adopt %d Native Skill(s) into Deckhand", aa.count), txt_single(th.text, WEIGHT_BOLD))
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				atlas_pill_btn(clay.ID("sp_sk_aa_arch"), aa.archive_source ? "☑ Archive native copies" : "☐ Archive native copies", {what = .Skills_Adopt_All_Toggle_Archive}, active = aa.archive_source)
				spacer()
				busy := atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Bulk_Confirm
				atlas_pill_btn(clay.ID("sp_sk_aa_no"), "Cancel", {what = .Skills_Adopt_All_Cancel})
				atlas_pill_btn(clay.ID("sp_sk_aa_ok"), busy ? "Adopting…" : "Confirm Adopt All", {what = .Skills_Adopt_All_Confirm}, active = !busy && aa.count > 0)
			}
		}
	} else if rm, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Remove); ok {
		if clay.UI()(atlas_card_cfg(SP_3, SP_2, bg = with_alpha(th.error, 0.10), border_col = with_alpha(th.error, 0.65))) {
			clay.TextDynamic(fmt.tprintf("Remove skill %s?", rm.name), txt_single(th.error, WEIGHT_BOLD))
			rl, _ := wrap_clip("Creates a reversible backup under History & Safety before removing.", inner, 2, FONT_UI_SMALL)
			clay.TextDynamic(rl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				if rm.has_linked_paths {
					atlas_pill_btn(clay.ID("sp_sk_rm_sym"), rm.cleanup_symlinks ? "☑ Clean linked symlinks" : "☐ Clean linked symlinks", {what = .Skill_Remove_Toggle_Symlinks}, active = rm.cleanup_symlinks)
				}
				spacer()
				atlas_pill_btn(clay.ID("sp_sk_rm_no"), "Cancel", {what = .Skill_Remove_Cancel})
				atlas_pill_btn(clay.ID("sp_sk_rm_ok"), "Confirm Remove", {what = .Skill_Remove_Confirm}, warn = true)
			}
		}
	}
}

@(private = "file")
sp_skill_new_drawer :: proc(w: f32) {
	th := theme()
	inner := max(px(120), w - px(2 * SP_3))
	fw := clamp(inner, px(120), px(460))
	if clay.UI(clay.ID("sp_sk_new_drawer"))(atlas_card_cfg(SP_3, SP_2, bg = with_alpha(th.accent, 0.08), border_col = with_alpha(th.accent, 0.55))) {
		clay.Text("Create New Deckhand Skill", txt_single(th.text, WEIGHT_BOLD))
		if sp_skill.new_err != "" do ui_err_line(sp_skill.new_err, inner, max_lines = 2)

		clay.TextDynamic(clip("Slug (lowercase letters, digits, - or _)", inner, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
		nbox := clay.ID("sp_sk_new_name_box")
		ui_hit_reg(nbox, Hit_Spage_Ex{kind = .Skill_New_Name_Box})
		ui_text_input({box_id = nbox, text_id = clay.ID("sp_sk_new_name_text"), field = &sp_skill.new_name_field, placeholder = "e.g. deploy-check", focused = sp_field_focused(&sp_skill.new_name_field), width = fw, height = FIELD_H, radius = RADIUS_SM})

		clay.Text("Description", txt_single(th.text_muted, FONT_UI_SMALL))
		dbox := clay.ID("sp_sk_new_desc_box")
		ui_hit_reg(dbox, Hit_Spage_Ex{kind = .Skill_New_Desc_Box})
		ui_text_input({box_id = dbox, text_id = clay.ID("sp_sk_new_desc_text"), field = &sp_skill.new_desc_field, placeholder = "When and how agents should use this skill", focused = sp_field_focused(&sp_skill.new_desc_field), width = fw, height = FIELD_H, radius = RADIUS_SM})

		clay.TextDynamic(clip("Body (Markdown · Enter adds newline)", inner, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
		bbox := clay.ID("sp_sk_new_body_box")
		ui_hit_reg(bbox, Hit_Spage_Ex{kind = .Skill_New_Body_Box})
		body_focused := sp_field_focused(&sp_skill.new_body_field)
		body_hov := ui_hover == Hit(Hit_Spage_Ex{kind = .Skill_New_Body_Box})
		sp_skill.new_body_field.multiline = true
		body_inner_w := max(px(80), fw - px(2 * SP_2))
		sp_skill.body_caret_shown = ""
		if clay.UI(bbox)({
			layout = {sizing = {clay.SizingFixed(fw), clay.SizingFit({min = px(112)})}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}, childAlignment = {y = .Top}},
			backgroundColor = cc(th.bg_field),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
			border = {color = cc(body_focused ? th.accent : mix(th.border, th.text_muted, body_hov ? 0.5 : 0)), width = clay.BorderOutside(pu(body_focused ? FOCUS_RING_W : core.BORDER_W))},
		}) {
			s := tf_text(&sp_skill.new_body_field)
			if s == "" && !body_focused {
				clay.TextDynamic(wrap_long_tokens("1. Run check…\n2. Verify output…\n\n## Error Recovery", body_inner_w, FONT_UI_SMALL), txt_wrap(th.text_muted, FONT_UI_SMALL, .Words))
			} else {
				shown := s
				if body_focused {
					combined := strings.concatenate({s[:sp_skill.new_body_field.cursor], ime.marked, "▏", s[sp_skill.new_body_field.cursor:]}, context.temp_allocator)
					raw_caret := sp_skill.new_body_field.cursor + clamp(ime.caret, 0, len(ime.marked))
					shown, sp_skill.body_caret_at = wrap_long_tokens_with_offset(combined, raw_caret, body_inner_w, FONT_MONO)
					sp_skill.body_caret_shown = shown
				} else {
					shown = wrap_long_tokens(s, body_inner_w, FONT_MONO)
				}
				if clay.UI(clay.ID("sp_sk_new_body_text"))({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {
					clay.TextDynamic(shown, txt_wrap(th.text, FONT_MONO, .Words))
				}
			}
		}

		clay.Text("Harnesses (none = all 5)", txt_single(th.text_muted, FONT_UI_SMALL))
		hws: [ATLAS_HARNESS_COUNT]f32
		for hl, hi in SP_SUB_HARNESS_LABELS do hws[hi] = sp_ex_btn_w(hl)
		for r in ui_flow_rows(hws[:], inner, px(SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for hi in r[0] ..< r[1] {
					sp_ex_btn(clay.ID("sp_sk_nh", u32(hi)), SP_SUB_HARNESS_LABELS[hi], {kind = .Skill_New_Harness_Toggle, idx = hi}, active = sp_skill.new_harnesses[hi])
				}
			}
		}

		proj_lbl := sp_skill.new_projects_csv == "" ? "Projects: Global (all) ▾" : fmt.tprintf("Projects: %s ▾", clip(sp_skill.new_projects_csv, px(180), FONT_UI_SMALL))
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			sp_ex_btn(clay.ID("sp_sk_nproj"), proj_lbl, {kind = .Skill_New_Projects_Pick}, active = sp_skill.new_projects_csv != "")
			mbox := clay.ID("sp_sk_new_mod_box")
			ui_hit_reg(mbox, Hit_Spage_Ex{kind = .Skill_New_Models_Box})
			ui_text_input({box_id = mbox, text_id = clay.ID("sp_sk_new_mod_text"), field = &sp_skill.new_models_field, placeholder = "Models CSV (optional)", focused = sp_field_focused(&sp_skill.new_models_field), width = clamp(fw - sp_ex_btn_w(proj_lbl) - px(SP_2), px(90), px(220)), height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})
		}

		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			sp_ex_btn(clay.ID("sp_sk_new_save"), sp_skill.new_op.active ? "Creating…" : "Create Skill", {kind = .Skill_New_Save}, primary = true, disabled = sp_skill.new_op.active)
			sp_ex_btn(clay.ID("sp_sk_new_cancel"), "Cancel", {kind = .Skill_New_Cancel}, disabled = sp_skill.new_op.active)
		}
	}
}

sp_skill_matches_filter :: proc(sk: core.Atlas_Wire_Deckhand_Skill, filter: Sp_Skill_Filter, q: string) -> bool {
	switch filter {
	case .All, .Deckhand:
		if sk.status == "archived" do return false
	case .Atlas_Learned:
		if sk.status == "archived" || sk.created_by != "agent" do return false
	case .Shadowed:
		if sk.status == "archived" || len(sk.shadowed_by) == 0 do return false
	case .Stale:
		if sk.status != "stale" do return false
	case .Archived:
		if sk.status != "archived" do return false
	case .Native:
		return false
	}
	return q == "" || atlas_search_matches(q, sk.name, sk.description, sk.evidence, sk.status)
}

@(private = "file")
sp_skill_master_list :: proc(w: f32, sel_dh_idx, sel_nat_idx: int) {
	th := theme()
	inner := max(px(100), w - px(2 * SP_2))
	q := strings.trim_space(tf_text(&sp_skill.search_field))

	if clay.UI(clay.ID("sp_sk_list"))({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_2), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_sidebar),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		sbox := clay.ID("sp_sk_search_box")
		ui_hit_reg(sbox, Hit_Spage_Ex{kind = .Skill_Search_Box})
		ui_text_input({
			box_id      = sbox,
			text_id     = clay.ID("sp_sk_search_text"),
			field       = &sp_skill.search_field,
			placeholder = "Filter skills…",
			focused     = sp_field_focused(&sp_skill.search_field),
			width       = inner,
			height      = ROW_H,
			radius      = RADIUS_SM,
			weight      = FONT_UI_SMALL,
		})

		// Filter chips: All | Deckhand | Native | Atlas Learned | Shadowed | Stale | Archived
		fws: [len(Sp_Skill_Filter)]f32
		for fl, fi in SP_SKILL_FILTER_LABELS do fws[fi] = sp_ex_btn_w(fl)
		for r in ui_flow_rows(fws[:], inner, px(SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for fi in r[0] ..< r[1] {
					sp_ex_btn(clay.ID("sp_sk_flt", u32(fi)), SP_SKILL_FILTER_LABELS[Sp_Skill_Filter(fi)], {kind = .Skill_Filter, idx = fi}, active = sp_skill.filter == Sp_Skill_Filter(fi))
				}
			}
		}

		row_w := max(px(60), inner - px(2 * SP_2))
		shown := 0
		if sp_skill.filter != .Native {
			for sk, i in atlas_page.skills {
				if !sp_skill_matches_filter(sk, sp_skill.filter, q) || !atlas_skill_matches_scope(sk) do continue
				shown += 1
				on := !sp_skill.sel_is_native && i == sel_dh_idx
				rid := clay.ID("sp_sk_drow", u32(i))
				hit := Hit_Spage_Ex{kind = .Skill_Select_Deckhand, idx = i}
				ui_hit_reg(rid, hit)
				bg, _ := overlay(rid, on, ui_hover == Hit(hit))
				if clay.UI(rid)({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}, childGap = pu(2), layoutDirection = .TopToBottom},
					backgroundColor = bg,
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
						clay.TextDynamic(clip(sk.name, max(px(50), row_w - px(74)), WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
						spacer()
						scol := sk.status == "active" ? th.done : (sk.status == "stale" || sk.status == "draft" ? th.waiting : th.text_muted)
						ui_badge(sk.status != "" ? sk.status : "active", scol)
					}
					if sk.description != "" {
						clay.TextDynamic(clip(sk.description, row_w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
					}
				}
			}
		}
		if sp_skill.filter == .All || sp_skill.filter == .Native {
			for ns, i in atlas_page.native_skills {
				if !atlas_native_skill_matches_scope(ns) do continue
				if q != "" && !atlas_search_matches(q, ns.name, ns.description, ns.harness, ns.source_path) do continue
				shown += 1
				on := sp_skill.sel_is_native && i == sel_nat_idx
				rid := clay.ID("sp_sk_nrow", u32(i))
				hit := Hit_Spage_Ex{kind = .Skill_Select_Native, idx = i}
				ui_hit_reg(rid, hit)
				bg, _ := overlay(rid, on, ui_hover == Hit(hit))
				if clay.UI(rid)({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}, childGap = pu(2), layoutDirection = .TopToBottom},
					backgroundColor = bg,
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
						clay.TextDynamic(clip(ns.name, max(px(50), row_w - px(74)), WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
						spacer()
						ui_badge(fmt.tprintf("Native · %s", ns.harness), th.text_secondary)
					}
					clay.TextDynamic(clip(core.fs_display(ns.source_path), row_w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
				}
			}
		}
		if shown == 0 {
			clay.Text("No matching skills.", txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
}

@(private = "file")
sp_skill_detail_pane :: proc(w: f32, dh_idx, nat_idx: int) {
	th := theme()
	inner := max(px(140), w - px(2 * SP_3))
	if clay.UI(clay.ID("sp_sk_detail"))({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_3)), childGap = pu(SP_2), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_sidebar),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		if sp_skill.sel_is_native && nat_idx >= 0 && nat_idx < len(atlas_page.native_skills) {
			sp_skill_native_detail(atlas_page.native_skills[nat_idx], nat_idx, inner)
			return
		}
		if dh_idx < 0 || dh_idx >= len(atlas_page.skills) {
			el, _ := wrap_clip("Select a skill or click + New Skill to create one.", inner, 2, FONT_UI_SMALL)
			clay.TextDynamic(el, txt_wrap(th.text_muted, FONT_UI_SMALL))
			return
		}
		sk := atlas_page.skills[dh_idx]
		mutating := atlas_skill_mutating(sk.name) || sp_skill.write_op.active

		// Header: name + badges
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			clay.TextDynamic(clip(sk.name, max(px(80), inner - px(180)), WEIGHT_HEADER), txt_single(th.text, WEIGHT_HEADER))
			scol := sk.status == "active" ? th.done : (sk.status == "stale" || sk.status == "draft" ? th.waiting : th.text_muted)
			ui_badge(sk.status != "" ? sk.status : "active", scol)
			if sk.created_by == "agent" do ui_badge("Atlas learned", th.accent)
			if sk.locked do ui_badge("Locked", th.accent)
			if sk.pinned do ui_badge("Pinned", th.done)
			spacer()
			clay.TextDynamic(fmt.tprintf("v%d", sk.version), txt_single(th.text_muted, FONT_UI_SMALL))
		}

		// Form | Raw SKILL.md toggle + Open in Editor
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			sp_ex_btn(clay.ID("sp_sk_vm0"), "Form", {kind = .Skill_View_Mode, idx = 0}, active = sp_skill.view_mode == .Form)
			sp_ex_btn(clay.ID("sp_sk_vm1"), "Raw SKILL.md", {kind = .Skill_View_Mode, idx = 1}, active = sp_skill.view_mode == .Raw)
			spacer()
			sp_ex_btn(clay.ID("sp_sk_open"), "Edit SKILL.md", {kind = .Skill_Open_Editor, idx = dh_idx})
		}

		if sp_skill.view_mode == .Raw {
			raw := sp_skill_read_raw_file(sk.path, context.temp_allocator)
			if clay.UI()({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2))},
				backgroundColor = cc(th.bg_field),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
			}) {
				cut := core.cut_utf8(raw != "" ? raw : "(could not read SKILL.md)", 3500)
				rl, _ := wrap_clip(cut, max(px(80), inner - px(2 * SP_2)), 40, FONT_MONO)
				clay.TextDynamic(rl, txt_wrap(th.text_secondary, FONT_MONO))
			}
			return
		}

		// Description, last_used & evidence metadata
		if sk.description != "" {
			dl, _ := wrap_clip(sk.description, inner, 3, FONT_UI_SMALL)
			clay.TextDynamic(dl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
		}
		last_s := sk.last_used_ts > 0 ? atlas_rel_ts(sk.last_used_ts) : "Never"
		meta := fmt.tprintf("Uses: %d · Last used: %s · Source: %s", sk.usage_count, last_s, sk.created_by != "" ? sk.created_by : "user")
		clay.TextDynamic(clip(meta, inner, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
		if sk.evidence != "" {
			evl, _ := wrap_clip(fmt.tprintf("Evidence: %s", sk.evidence), inner, 3, FONT_UI_SMALL)
			clay.TextDynamic(evl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
		}
		if len(sk.shadowed_by) > 0 {
			for sh in sk.shadowed_by {
				sw, _ := wrap_clip(fmt.tprintf("Shadowed on %s (%s): %s", sh.harness, sh.account, core.fs_display(sh.source_path)), inner, 2, FONT_UI_SMALL)
				clay.TextDynamic(sw, txt_wrap(th.waiting, FONT_UI_SMALL))
			}
		}

		// Governance controls: Lock/Unlock, Pin, Allow Atlas Patches, Graduate
		gap(SP_1)
		clay.Text("GOVERNANCE", txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
		{
			lock_lbl := sk.locked ? "Unlock" : "Lock"
			pin_lbl := sk.pinned ? "Pinned ✓" : "Pin"
			patch_lbl := sk.allow_atlas_patches ? "Allow Atlas patches: ON" : "Allow Atlas patches: OFF"
			gws := make([dynamic]f32, 0, 4, context.temp_allocator)
			append(&gws, sp_ex_btn_w(lock_lbl), sp_ex_btn_w(pin_lbl), sp_ex_btn_w(patch_lbl))
			show_grad := sk.status == "draft" || sk.status == "stale"
			if show_grad do append(&gws, sp_ex_btn_w("Turn on"))
			for r in ui_flow_rows(gws[:], inner, px(SP_1)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						switch idx {
						case 0: sp_ex_btn(clay.ID("sp_sk_lock"), lock_lbl, {kind = .Skill_Lock_Toggle, idx = dh_idx}, active = sk.locked, disabled = mutating)
						case 1: sp_ex_btn(clay.ID("sp_sk_pin"), pin_lbl, {kind = .Skill_Pin_Click, idx = dh_idx}, active = sk.pinned, disabled = mutating || sk.pinned || sk.status == "archived", tip = sk.pinned ? "Pinned: exempt from stale/archival decay" : "Pin and keep active")
						case 2: sp_ex_btn(clay.ID("sp_sk_patch"), patch_lbl, {kind = .Skill_Allow_Patches_Toggle, idx = dh_idx}, active = sk.allow_atlas_patches, disabled = mutating)
						case 3: sp_ex_btn(clay.ID("sp_sk_grad"), "Turn on", {kind = .Skill_Graduate, idx = dh_idx}, primary = true, disabled = mutating)
						}
					}
				}
			}
		}

		// Scope controls: Harnesses (5), Projects (searchable multi-picker, no cap), Models (scope_models)
		gap(SP_1)
		clay.Text("SCOPE (HARNESSES · PROJECTS · MODELS)", txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
		{
			hws: [ATLAS_HARNESS_COUNT + 1]f32
			hws[0] = sp_ex_btn_w("All")
			for hl, hi in SP_SUB_HARNESS_LABELS do hws[hi + 1] = sp_ex_btn_w(hl)
			for r in ui_flow_rows(hws[:], inner, px(SP_1)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == 0 {
							sp_ex_btn(clay.ID("sp_sk_hall"), "All", {kind = .Skill_Harness_Toggle, idx = dh_idx, idx2 = -1}, active = len(sk.scope_harnesses) == 0, disabled = mutating)
						} else {
							hi := idx - 1
							on := atlas_subprof_has_str(sk.scope_harnesses, ATLAS_HARNESS_KEYS[hi])
							sp_ex_btn(clay.ID("sp_sk_h", u32(hi)), SP_SUB_HARNESS_LABELS[hi], {kind = .Skill_Harness_Toggle, idx = dh_idx, idx2 = hi}, active = on, disabled = mutating)
						}
					}
				}
			}
		}
		proj_lbl := len(sk.scope_projects) == 0 ? "Projects: Global (all) ▾" : fmt.tprintf("Projects: %d selected ▾", len(sk.scope_projects))
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			sp_ex_btn(clay.ID("sp_sk_proj_btn"), proj_lbl, {kind = .Skill_Projects_Pick, idx = dh_idx}, active = len(sk.scope_projects) > 0, disabled = mutating)
			if len(sk.scope_projects) > 0 {
				clay.TextDynamic(clip(atlas_join_csv(sk.scope_projects), max(px(60), inner - sp_ex_btn_w(proj_lbl) - px(SP_2)), FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
			}
		}
		// scope_models editor
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			mbox := clay.ID("sp_sk_mod_box")
			ui_hit_reg(mbox, Hit_Spage_Ex{kind = .Skill_Models_Box})
			ui_text_input({box_id = mbox, text_id = clay.ID("sp_sk_mod_text"), field = &sp_skill.models_field, placeholder = "scope_models CSV (empty or * = all)", focused = sp_field_focused(&sp_skill.models_field), width = clamp(inner - px(120), px(90), px(300)), height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})
			sp_ex_btn(clay.ID("sp_sk_mod_save"), "Save models", {kind = .Skill_Models_Save, idx = dh_idx}, disabled = mutating)
		}

		// Verify / Lint
		gap(SP_1)
		clay.Text("VERIFY & LINT", txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			vbusy := sp_skill.verify_op.active
			sp_ex_btn(clay.ID("sp_sk_lint"), vbusy && sp_skill.verify_is_lint ? "Linting…" : "Lint SKILL.md", {kind = .Skill_Lint_Run, idx = dh_idx}, disabled = vbusy)
			sp_ex_btn(clay.ID("sp_sk_ver"), vbusy && !sp_skill.verify_is_lint ? "Verifying…" : "Verify (Static)", {kind = .Skill_Verify_Run, idx = dh_idx}, disabled = vbusy)
			if sp_skill.verify_has_result && sp_skill.verify_for_skill == sk.name && sp_skill.verify_digest != "" {
				sp_ex_btn(clay.ID("sp_sk_vexec"), "Run Checks", {kind = .Skill_Verify_Exec, idx = dh_idx}, primary = true, disabled = vbusy)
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

		// Lifecycle footer: Sync Updated Files, Archive/Unarchive, confirm-gated Remove…
		gap(SP_1)
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			if sk.assets.dirty {
				sp_ex_btn(clay.ID("sp_sk_trust"), "Sync Updated Files", {kind = .Skill_Trust_Assets, idx = dh_idx}, primary = true, disabled = mutating)
			}
			if sk.status == "archived" {
				sp_ex_btn(clay.ID("sp_sk_unarch"), "Unarchive", {kind = .Skill_Unarchive, idx = dh_idx}, disabled = mutating)
			} else {
				sp_ex_btn(clay.ID("sp_sk_arch"), "Archive", {kind = .Skill_Archive, idx = dh_idx}, disabled = mutating)
			}
			sp_ex_btn(clay.ID("sp_sk_rm"), "Remove…", {kind = .Skill_Remove_Start, idx = dh_idx}, warn = true, disabled = mutating)
		}
	}
}

@(private = "file")
sp_skill_native_detail :: proc(ns: core.Atlas_Wire_Native_Skill, idx: int, inner: f32) {
	th := theme()
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.TextDynamic(clip(ns.name, max(px(80), inner - px(140)), WEIGHT_HEADER), txt_single(th.text, WEIGHT_HEADER))
		ui_badge(fmt.tprintf("Native · %s", ns.harness), th.text_secondary)
		if ns.already_in_deckhand do ui_badge("Adopted", th.done)
	}
	if ns.description != "" {
		dl, _ := wrap_clip(ns.description, inner, 3, FONT_UI_SMALL)
		clay.TextDynamic(dl, txt_wrap(th.text_secondary, FONT_UI_SMALL))
	}
	pl, _ := wrap_clip(fmt.tprintf("Path: %s · %d file(s)", core.fs_display(ns.source_path), ns.file_count), inner, 2, FONT_MONO)
	clay.TextDynamic(pl, txt_wrap(th.text_muted, FONT_MONO))
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_sk_nopen"), "Open SKILL.md", {kind = .Skill_Native_Open, idx = idx})
		if !ns.already_in_deckhand {
			sp_ex_btn(clay.ID("sp_sk_nadopt"), "Adopt…", {kind = .Skill_Native_Adopt_Start, idx = idx}, primary = true)
		}
		if ns.can_remove {
			sp_ex_btn(clay.ID("sp_sk_nrm"), "Remove…", {kind = .Skill_Native_Remove_Start, idx = idx}, warn = true)
		}
	}
}

// ---- Skills Enter & Click handlers ----

sp_skill_body_caret_rect :: proc(cmds: clay.ClayArray(clay.RenderCommand)) -> ([4]f32, bool) {
	if !sp_skill.new_open || sp_skill.body_caret_shown == "" do return {}, false
	return multiline_caret_rect(cmds, sp_skill.body_caret_shown, sp_skill.body_caret_at)
}

sp_skill_enter :: proc() -> bool {
	if sp_skill.new_open && (spage.active_field == &sp_skill.new_name_field ||
	   spage.active_field == &sp_skill.new_desc_field ||
	   spage.active_field == &sp_skill.new_models_field) {
		sp_skill_new_submit()
		return true
	}
	if spage.active_field == &sp_skill.models_field {
		if dh_idx, _ := sp_skill_ensure_selection(); dh_idx >= 0 do sp_skill_save_models(dh_idx)
		return true
	}
	return false
}

@(private = "file")
sp_skill_save_models :: proc(dh_idx: int) {
	if dh_idx < 0 || dh_idx >= len(atlas_page.skills) do return
	sk := atlas_page.skills[dh_idx]
	raw := strings.trim_space(tf_text(&sp_skill.models_field))
	sm := raw != "" ? raw : "*"
	sp_skill_write_start(core.Skill_Write{
		op               = "update",
		name             = sk.name,
		expected_version = sk.version,
		scope_models     = sm,
	}, fmt.tprintf("Updated models scope for %s", sk.name))
}

sp_skill_click :: proc(h: Hit_Spage_Ex) -> bool {
	#partial switch h.kind {
	case .Skill_Search_Box:
		sp_focus_field(&sp_skill.search_field, clay.ID("sp_sk_search_text"), clay.ID("sp_sk_search_box"))
	case .Skill_Filter:
		sp_clear_active_field()
		sp_skill.filter = Sp_Skill_Filter(clamp(h.idx, 0, len(Sp_Skill_Filter) - 1))
	case .Skill_Select_Deckhand:
		sp_skill_select_deckhand_idx(h.idx)
	case .Skill_Select_Native:
		sp_skill_select_native_idx(h.idx)
	case .Skill_View_Mode:
		sp_clear_active_field()
		sp_skill.view_mode = Sp_Skill_View_Mode(clamp(h.idx, 0, 1))
	case .Skill_New_Toggle:
		if sp_skill.new_open {
			sp_skill.new_open = false
			sp_clear_active_field()
		} else {
			sp_skill_new_open()
		}
	case .Skill_New_Name_Box:
		sp_focus_field(&sp_skill.new_name_field, clay.ID("sp_sk_new_name_text"), clay.ID("sp_sk_new_name_box"))
	case .Skill_New_Desc_Box:
		sp_focus_field(&sp_skill.new_desc_field, clay.ID("sp_sk_new_desc_text"), clay.ID("sp_sk_new_desc_box"))
	case .Skill_New_Body_Box:
		sp_focus_field(&sp_skill.new_body_field, clay.ID("sp_sk_new_body_text"), clay.ID("sp_sk_new_body_box"))
	case .Skill_New_Models_Box:
		sp_focus_field(&sp_skill.new_models_field, clay.ID("sp_sk_new_mod_text"), clay.ID("sp_sk_new_mod_box"))
	case .Skill_New_Harness_Toggle:
		if h.idx >= 0 && h.idx < ATLAS_HARNESS_COUNT do sp_skill.new_harnesses[h.idx] = !sp_skill.new_harnesses[h.idx]
	case .Skill_New_Projects_Pick:
		sp_skill_open_new_projects_picker(anchor_of(clay.ID("sp_sk_nproj"), app.pointer))
	case .Skill_New_Save:
		sp_skill_new_submit()
	case .Skill_New_Cancel:
		if !sp_skill.new_op.active {
			sp_skill.new_open = false
			sp_clear_active_field()
		}
	case .Skill_Lock_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			sp_skill_write_start(core.Skill_Write{
				op               = "update",
				name             = sk.name,
				expected_version = sk.version,
				locked           = !sk.locked,
				unlock           = sk.locked,
			}, sk.locked ? fmt.tprintf("Unlocked skill %s", sk.name) : fmt.tprintf("Locked skill %s", sk.name))
		}
	case .Skill_Pin_Click:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			if !sk.pinned && sk.status != "archived" {
				sp_skill_write_start(core.Skill_Graduate{
					name             = sk.name,
					expected_version = sk.version,
					pinned           = true,
				}, fmt.tprintf("Pinned skill %s", sk.name))
			}
		}
	case .Skill_Allow_Patches_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			next := !sk.allow_atlas_patches
			sp_skill_write_start(core.Skill_Set_Scope{
				name                = sk.name,
				allow_atlas_patches = next,
				expected_version    = sk.version,
			}, next ? fmt.tprintf("Enabled Atlas patches for %s", sk.name) : fmt.tprintf("Disabled Atlas patches for %s", sk.name))
		}
	case .Skill_Harness_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			next_h := ""
			if h.idx2 >= 0 && h.idx2 < ATLAS_HARNESS_COUNT {
				hk := ATLAS_HARNESS_KEYS[h.idx2]
				cur := make([dynamic]string, 0, ATLAS_HARNESS_COUNT, context.temp_allocator)
				had := false
				for x in sk.scope_harnesses {
					if x == hk do had = true
					else do append(&cur, x)
				}
				if !had do append(&cur, hk)
				next_h = strings.join(cur[:], ",", context.temp_allocator)
			}
			sp_skill_write_start(core.Skill_Set_Scope{
				name             = sk.name,
				harnesses        = next_h,
				expected_version = sk.version,
			}, fmt.tprintf("Updated harnesses for %s", sk.name))
		}
	case .Skill_Projects_Pick:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			atlas_skill_picker_open_for_skill(atlas_page.skills[h.idx], anchor_of(clay.ID("sp_sk_proj_btn"), app.pointer))
		}
	case .Skill_Models_Box:
		sp_focus_field(&sp_skill.models_field, clay.ID("sp_sk_mod_text"), clay.ID("sp_sk_mod_box"))
	case .Skill_Models_Save:
		sp_skill_save_models(h.idx)
	case .Skill_Lint_Run:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) do sp_skill_run_lint(atlas_page.skills[h.idx])
	case .Skill_Verify_Run:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) do sp_skill_run_verify(atlas_page.skills[h.idx], run_checks = false)
	case .Skill_Verify_Exec:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) do sp_skill_run_verify(atlas_page.skills[h.idx], run_checks = true)
	case .Skill_Open_Editor:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			atlas_open_file_path(sk.path, fmt.tprintf("%s/SKILL.md", sk.name))
		}
	case .Skill_Trust_Assets:
		atlas_page_click(Hit_Atlas{what = .Skill_Trust_Assets, idx = h.idx})
	case .Skill_Graduate:
		atlas_page_click(Hit_Atlas{what = .Skill_Graduate, idx = h.idx})
	case .Skill_Archive:
		atlas_page_click(Hit_Atlas{what = .Skill_Archive, idx = h.idx})
	case .Skill_Unarchive:
		atlas_page_click(Hit_Atlas{what = .Skill_Unarchive, idx = h.idx})
	case .Skill_Remove_Start:
		atlas_page_click(Hit_Atlas{what = .Skill_Remove_Start, idx = h.idx})
	case .Skill_Native_Open:
		atlas_page_click(Hit_Atlas{what = .Native_Skill_Open, idx = h.idx})
	case .Skill_Native_Adopt_Start:
		atlas_page_click(Hit_Atlas{what = .Native_Skill_Adopt_Start, idx = h.idx})
	case .Skill_Native_Remove_Start:
		atlas_page_click(Hit_Atlas{what = .Native_Skill_Remove_Start, idx = h.idx})
	case .Skill_Adopt_All_Start:
		atlas_page_click(Hit_Atlas{what = .Skills_Adopt_All_Start})
	case .Skill_Trust_All:
		atlas_page_click(Hit_Atlas{what = .Skills_Trust_All})
	case:
		return false
	}
	return true
}

// The Settings › Skills group of Atlas_Op_Kind (ui_atlas_ops.odin's atlas_op_spec delegates here).
sp_skill_op_spec :: proc(kind: Atlas_Op_Kind) -> Atlas_Op_Spec {
	#partial switch kind {
	case .Skill_Purge:
		return {fail_msg = "Could not delete the skill permanently", invalidates = {.Skills}, refresh_on_err = true}
	case .Skill_Removed_Restore:
		return {fail_msg = "Could not restore the skill", invalidates = {.Skills, .Adoptions}, refresh_on_err = true}
	case .Adoption_Purge:
		return {fail_msg = "Could not delete the backup permanently", invalidates = {.Adoptions}, refresh_on_err = true}
	}
	return {}
}
