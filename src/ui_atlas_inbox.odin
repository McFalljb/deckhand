package main

// Atlas Inbox tab (proposals, keyboard triage, weekly learned, policies).

import "base:runtime"
import "core:fmt"
import "core:path/filepath"
import "core:strings"
import "core"
import clay "../build/clay-odin"

// Local UI-only state per pending proposal (keyed by proposal id in atlas_page.prop_ui).
Atlas_Proposal_UI :: struct {
	broad_projects:     bool,
	broad_harness:      bool,
	override_target:    string, // static literals: "" | "loaded" | "recall"
	live_check_summary: string, // heap
}

atlas_prop_ui_get :: proc(id: string) -> Atlas_Proposal_UI {
	if id == "" || atlas_page.prop_ui == nil do return {}
	return atlas_page.prop_ui[id]
}

atlas_prop_ui_set :: proc(id: string, ui: Atlas_Proposal_UI) {
	if id == "" do return
	heap := runtime.heap_allocator()
	if atlas_page.prop_ui == nil do atlas_page.prop_ui = make(map[string]Atlas_Proposal_UI, 8, heap)
	if old, exists := atlas_page.prop_ui[id]; exists {
		if old.live_check_summary != ui.live_check_summary {
			delete(old.live_check_summary, heap)
		}
		atlas_page.prop_ui[id] = ui
		return
	}
	atlas_page.prop_ui[strings.clone(id, heap)] = ui
}

atlas_prop_ui_clear :: proc() {
	if atlas_page.prop_ui == nil do return
	heap := runtime.heap_allocator()
	for k, v in atlas_page.prop_ui {
		delete(v.live_check_summary, heap)
		delete(k, heap)
	}
	delete(atlas_page.prop_ui)
	atlas_page.prop_ui = nil
}

@(private = "file")
atlas_prop_ui_prune :: proc() {
	if atlas_page.prop_ui == nil do return
	heap := runtime.heap_allocator()
	keep := make(map[string]bool, len(atlas_page.proposals), context.temp_allocator)
	for p in atlas_page.proposals do if p.id != "" do keep[p.id] = true
	drop := make([dynamic]string, 0, len(atlas_page.prop_ui), context.temp_allocator)
	for k in atlas_page.prop_ui {
		if !keep[k] do append(&drop, k)
	}
	for k in drop {
		if v, ok := atlas_page.prop_ui[k]; ok {
			delete(v.live_check_summary, heap)
		}
		key_stored, _ := delete_key(&atlas_page.prop_ui, k)
		delete(key_stored, heap)
	}
}

atlas_prop_reset_arena :: proc() -> runtime.Allocator {
	a := atlas_res_reset_arena(.Proposals)
	atlas_page.proposals = make([dynamic]core.Atlas_Wire_Proposal, 0, 0, a)
	return a
}

atlas_inbox_set_selected :: proc(idx: int) {
	if idx < 0 || len(atlas_page.proposals) == 0 {
		atlas_page.inbox_selected = idx < 0 ? -1 : 0
		delete(atlas_page.inbox_selected_id)
		atlas_page.inbox_selected_id = ""
		atlas_load_str_set(&atlas_page.inbox_selected_case, "")
		return
	}
	c := clamp(idx, 0, len(atlas_page.proposals) - 1)
	atlas_page.inbox_selected = c
	if c >= max(ATLAS_INBOX_PAGE_SIZE, atlas_page.inbox_visible_limit) {
		atlas_page.inbox_visible_limit = ((c / ATLAS_INBOX_PAGE_SIZE) + 1) * ATLAS_INBOX_PAGE_SIZE
	}
	id := atlas_page.proposals[c].id
	if atlas_page.inbox_selected_id != id {
		atlas_load_str_set(&atlas_page.inbox_selected_case, "")
		delete(atlas_page.inbox_selected_id)
		atlas_page.inbox_selected_id = strings.clone(id)
	}
}

atlas_inbox_set_expanded :: proc(idx: int) {
	if idx < 0 || idx >= len(atlas_page.proposals) {
		atlas_page.inbox_expanded = -1
		delete(atlas_page.inbox_expanded_id)
		atlas_page.inbox_expanded_id = ""
		return
	}
	atlas_page.inbox_expanded = idx
	id := atlas_page.proposals[idx].id
	if atlas_page.inbox_expanded_id != id {
		delete(atlas_page.inbox_expanded_id)
		atlas_page.inbox_expanded_id = strings.clone(id)
	}
}

// A failed jump or a vanished selection must not silently hand its decisions to another card.
atlas_inbox_disarm :: proc() {
	atlas_inbox_set_selected(-1)
	atlas_inbox_set_expanded(-1)
	atlas_page.inbox_revision += 1
}

// A pre-Undo or pre-reconnect reply must not restore a decision target. Keep edits by ID.
atlas_inbox_invalidate :: proc() {
	if atlas_cases.inbox_case != "" do atlas_case_inbox_clear()
	else do atlas_inbox_disarm()
	slot := &atlas_page.res[.Proposals]
	interrupted := slot.loaded || slot.load.async.active || slot.load.err != ""
	atlas_load_clear(&slot.load, abandon = true)
	if interrupted do atlas_load_set_err(&slot.load, "Refresh Inbox to check pending proposals.")
	slot.loaded = false
	atlas_page.proposals = nil
}

atlas_inbox_undo_pending :: proc() -> bool {
	return atlas_op_in_flight(.Ledger_Undo) || atlas_op_in_flight(.Ledger_Bulk_Undo)
}

atlas_inbox_decisions_blocked :: proc() -> bool {
	cs, ps := &atlas_page.res[.Cases], &atlas_page.res[.Proposals]
	if client.lost || atlas_inbox_undo_pending() || ps.load.err != "" do return true
	return atlas_page.inbox_selected_case != "" && (ps.load.async.active || cs.load.async.active || cs.load.err != "")
}

// Require both ends of the same live join, even when either list has been replaced.
atlas_inbox_case_index :: proc(case_id, proposal_id: string) -> int {
	found := false
	for c in atlas_cases.list.cases {
		if c.case_id != case_id do continue
		if found || c.status != "change_ready" || c.linked_proposal_id != proposal_id do return -1
		found = true
	}
	if !found do return -1
	idx := -1
	for p, i in atlas_page.proposals {
		if p.id != proposal_id do continue
		if idx >= 0 || p.case_id != case_id do return -1
		if p.linked_case.case_id != case_id || p.linked_case.status != "change_ready" || !p.linked_case.links_proposal do return -1
		idx = i
	}
	return idx
}

// Layout has now included the selected page. Keep the heading visible even for a very tall card.
atlas_inbox_reveal :: proc() -> (moved: bool) {
	if atlas_cases.inbox_case == "" || atlas_cases.inbox_focus.active || atlas_page.res[.Cases].load.async.active || atlas_page.res[.Proposals].load.async.active do return false
	revealed := false
	defer if !moved do atlas_case_inbox_clear(revealed)
	if av, ok := atlas_active_view(); !ok || av != .Inbox || atlas_inbox_decisions_blocked() do return false
	i := atlas_page.inbox_selected
	if i < 0 || i >= len(atlas_page.proposals) || i != atlas_page.inbox_expanded do return false
	p := atlas_page.proposals[i]
	if p.id != atlas_cases.inbox_proposal || p.case_id != atlas_cases.inbox_case do return false
	sid := atlas_scroll_id(.Inbox)
	view := clay.GetElementData(sid)
	scroll := clay.GetScrollContainerData(sid)
	if !view.found || !scroll.found || scroll.scrollPosition == nil do return false
	row := clay.GetElementData(clay.ID("atlas_prop", u32(i)))
	header := clay.GetElementData(clay.ID("atlas_prop_hdr", u32(i)))
	if !row.found || !header.found do return false
	clip, box, hdr := view.boundingBox, row.boundingBox, header.boundingBox
	// Scroll changes the next frame, not this one. Never ask a small pane to fit an
	// oversized rectangle, and never treat a failed scroll as proof of visibility.
	pad := px(SP_4)
	box.height = min(box.height, px(160), clip.height - 2 * pad)
	if hdr.width <= 0 || hdr.height <= 0 || hdr.y + hdr.height > box.y + box.height do return false
	if scroll_keep_rect_visible(sid, box, pad) {
		atlas_page.inbox_revision += 1 // reject hits from before the scroll
		return true
	}
	revealed = hdr.y >= clip.y && hdr.y + hdr.height <= clip.y + clip.height
	return false
}

atlas_proposals_refresh :: proc(force := false) {
	atlas_res_refresh(.Proposals, force)
}

atlas_proposals_apply :: proc(r: core.Result) {
	// Capture current selected/expanded IDs before swapping the arena (in case caller mutated indices directly).
	if atlas_page.inbox_selected_id == "" && atlas_page.inbox_selected >= 0 && atlas_page.inbox_selected < len(atlas_page.proposals) {
		atlas_page.inbox_selected_id = strings.clone(atlas_page.proposals[atlas_page.inbox_selected].id)
	}
	if atlas_page.inbox_expanded_id == "" && atlas_page.inbox_expanded >= 0 && atlas_page.inbox_expanded < len(atlas_page.proposals) {
		atlas_page.inbox_expanded_id = strings.clone(atlas_page.proposals[atlas_page.inbox_expanded].id)
	}

	// The successful decoder destroys the old arena. A list refresh may keep the
	// decision target only if this exact linked review is still in the same row.
	old_idx := atlas_page.inbox_selected
	linked := false
	pin, base := "", ""
	if old_idx >= 0 && old_idx < len(atlas_page.proposals) {
		old := atlas_page.proposals[old_idx]
		linked = atlas_is_linked_patch(old)
		if linked {
			pin = strings.clone(old.patch_review, context.temp_allocator)
			base = strings.clone(old.current_body_hash, context.temp_allocator)
		}
	}
	wire: core.Atlas_Wire_Proposal_List
	ok, a := atlas_res_decode(.Proposals, r, &wire, "proposals")
	if !ok do return

	list := make([dynamic]core.Atlas_Wire_Proposal, len(wire.proposals), len(wire.proposals), a)
	for row, i in wire.proposals {
		p := row
		if p.seen_sessions <= 0 do p.seen_sessions = 1
		list[i] = p
	}
	atlas_page.proposals = list
	atlas_page.inbox_revision += 1
	atlas_prop_ui_prune()
	if atlas_page.inbox_selected < 0 do return // a reload must not silently re-arm a failed jump
	for p, i in list {
		if p.id != atlas_page.inbox_selected_id && !(atlas_page.inbox_selected_id == "" && i == 0) do continue
		if !linked && !atlas_is_linked_patch(p) do continue
		if !linked || !atlas_is_linked_patch(p) || i != old_idx || pin == "" || p.patch_review != pin || p.current_body_hash != base {
			if atlas_cases.inbox_case != "" do atlas_case_inbox_clear()
			else do atlas_inbox_disarm()
			return
		}
	}

	if atlas_page.inbox_selected_case != "" {
		idx := atlas_inbox_case_index(atlas_page.inbox_selected_case, atlas_page.inbox_selected_id)
		if idx < 0 {
			atlas_inbox_disarm()
			return
		}
		atlas_inbox_set_selected(idx)
	} else if atlas_page.inbox_selected_id != "" {
		found := -1
		for row, i in atlas_page.proposals {
			if row.id == atlas_page.inbox_selected_id {
				found = i
				break
			}
		}
		if found < 0 {
			atlas_inbox_disarm()
			return
		}
		atlas_inbox_set_selected(found)
	} else {
		atlas_inbox_set_selected(atlas_page.inbox_selected)
	}

	found_exp := -1
	if atlas_page.inbox_expanded_id != "" {
		for row, i in atlas_page.proposals {
			if row.id == atlas_page.inbox_expanded_id {
				found_exp = i
				break
			}
		}
	}
	atlas_inbox_set_expanded(found_exp)
}

atlas_policies_refresh :: proc(force := false) {
	atlas_res_refresh(.Policies, force)
}

atlas_policies_apply :: proc(r: core.Result) {
	wire: core.Atlas_Wire_Policy_List
	ok, a := atlas_res_decode(.Policies, r, &wire, "policies")
	if !ok do return
	list := make([dynamic]core.Atlas_Wire_Policy, len(wire.policies), len(wire.policies), a)
	copy(list[:], wire.policies)
	atlas_page.policies = list
}

atlas_proposal_set_broad_projects :: proc(idx: int, broad: bool) {
	if idx < 0 || idx >= len(atlas_page.proposals) do return
	p := atlas_page.proposals[idx]
	ui := atlas_prop_ui_get(p.id)
	if ui.broad_projects == broad do return
	ui.broad_projects = broad
	atlas_prop_ui_set(p.id, ui)
	if p.kind == "policy" && p.policy_kind != core.POLICY_KIND_COMMAND_GUARD {
		sp := broad ? "" : p.scope_projects
		pid := strings.clone(p.id, context.temp_allocator)
		atlas_op_cancel(.Policy_Check, pid)
		_ = atlas_op_start(.Policy_Check, core.Policy_Check{
			kind            = p.policy_kind,
			threshold       = p.policy_threshold,
			scope_projects  = sp,
			scope_harnesses = p.scope_harnesses,
			scope_models    = p.scope_models,
			days            = 30,
		}, key = pid, bval = broad)
	}
	app.redraw = true
}

atlas_policy_check_done :: proc(_: Atlas_Op_Kind, r: core.Result, prop_id, _, _: string, _: u64, broad: bool) -> bool {
	wire: core.Atlas_Wire_Policy_Check
	if !atlas_decode_temp(r.data, &wire) do return true
	for p in atlas_page.proposals {
		if p.id != prop_id do continue
		ui := atlas_prop_ui_get(p.id)
		if ui.broad_projects == broad {
			ui.live_check_summary = wire.summary_text != "" ? strings.clone(wire.summary_text, runtime.heap_allocator()) : ""
			atlas_prop_ui_set(p.id, ui)
			app.redraw = true
		}
		break
	}
	return true
}

atlas_policy_suggest_run :: proc() {
	if atlas_op_in_flight(.Policy_Suggest) do return
	_ = atlas_op_start(.Policy_Suggest, core.Policy_Suggest{days = 30})
}

atlas_policy_suggest_done :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	msg := "Checked past sessions for loops"
	wire: core.Atlas_Wire_Policy_Suggest
	if atlas_decode_temp(r.data, &wire) {
		if wire.staged > 0 {
			msg = fmt.tprintf("Found %d recurring loop pattern(s) — added to Inbox", wire.staged)
		} else {
			msg = "No new recurring loop patterns found in recent pi sessions"
		}
	}
	toast_show(msg)
	return true
}

atlas_policy_toggle_done :: proc(_: Atlas_Op_Kind, _: core.Result, key, _, _: string, _: u64, next_en: bool) -> bool {
	for &p in atlas_page.policies {
		if p.id == key {
			p.enabled = next_en
			break
		}
	}
	toast_show(next_en ? "Turned on runtime policy" : "Turned off runtime policy")
	return true
}

atlas_review_run :: proc() {
	if atlas_op_in_flight(.Review_Run) do return
	_ = atlas_op_start(.Review_Run, core.Review_Run{})
}

atlas_review_done :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	msg := "Session review complete"
	wire: core.Atlas_Wire_Review_Run
	if atlas_decode_temp(r.data, &wire) {
		if wire.skipped {
			msg = wire.skip_reason != "" ? fmt.tprintf("Review skipped: %s", wire.skip_reason) : "Review skipped"
		} else if wire.launched {
			msg = wire.signal_count == 0 ? "Session review queued" : "Session review launched"
		}
	}
	toast_show(msg)
	return true
}

// ---- Proposal formatting & policy helpers ----

atlas_policy_title :: proc(kind: string, rule := "") -> string {
	switch kind {
	case core.POLICY_KIND_ERROR_STREAK: return "Redirect repeated failing tool calls"
	case core.POLICY_KIND_EXACT_RETRY:  return "Break identical retry loops"
	case core.POLICY_KIND_COMMAND_GUARD:
		switch rule {
		case core.POLICY_RULE_PREFER_RG:         return "Prefer rg over grep"
		case core.POLICY_RULE_PREFER_FD:         return "Prefer fd over find"
		case core.POLICY_RULE_TESTS_BEFORE_PUSH: return "Run tests before git push"
		case core.POLICY_RULE_NO_FOREGROUND_SLEEP: return "No long foreground sleep"
		}
		return "Command guardrail"
	}
	return kind != "" ? kind : "Runtime policy"
}

atlas_policy_what_changes :: proc(kind: string, threshold: int, rule := "", shadow_active := false) -> string {
	switch kind {
	case core.POLICY_KIND_ERROR_STREAK:
		return fmt.tprintf("After %d failing tool calls in a row, Deckhand sends a short reminder to step back and try a different approach.", threshold)
	case core.POLICY_KIND_EXACT_RETRY:
		return fmt.tprintf("After %d identical tool calls in a row, Deckhand sends a short reminder to inspect the error before retrying.", threshold)
	case core.POLICY_KIND_COMMAND_GUARD:
		base := core.policy_vetted_nudge_text(kind, rule)
		if base == "" do base = "Checks shell commands against a fixed Deckhand guardrail rule."
		if shadow_active {
			return fmt.tprintf("Shadow mode (logs hits without nudging): %s", base)
		}
		return base
	}
	return fmt.tprintf("Triggers after %d consecutive events.", threshold)
}

atlas_prop_is_loaded :: proc(p: core.Atlas_Wire_Proposal, ui: Atlas_Proposal_UI) -> bool {
	if ui.override_target == "loaded" do return true
	if ui.override_target == "recall" do return false
	return p.mem_target == "user" || p.mem_target == "memory" || p.mem_target == "loaded"
}

atlas_prop_short_projects :: proc(projects: string) -> string {
	p := strings.trim_space(projects)
	if p == "" do return ""
	b := strings.builder_make(context.temp_allocator)
	first := true
	for tok in strings.split_iterator(&p, ",") {
		t := strings.trim_space(tok)
		if t == "" do continue
		if !first do strings.write_string(&b, ", ")
		first = false
		strings.write_string(&b, filepath.base(t))
	}
	return strings.to_string(b)
}

atlas_prop_scope_phrase :: proc(projects, harnesses, models: string, pi_only := false) -> string {
	proj_s := atlas_prop_short_projects(projects)
	proj_part := proj_s != "" ? fmt.tprintf("in %s", proj_s) : "in all projects"
	har := strings.trim_space(harnesses)
	mod := strings.trim_space(models)
	if pi_only {
		if mod != "" do return fmt.tprintf("for %s %s", mod, proj_part)
		return proj_part
	}
	if har != "" && mod != "" do return fmt.tprintf("for %s (%s) %s", har, mod, proj_part)
	if har != "" do return fmt.tprintf("for %s %s", har, proj_part)
	if mod != "" do return fmt.tprintf("for %s %s", mod, proj_part)
	return proj_part
}

atlas_prop_effective_file :: proc(p: core.Atlas_Wire_Proposal) -> string {
	ui := atlas_prop_ui_get(p.id)
	if ui.override_target == "" && p.target_file != "" {
		return p.target_file
	}
	if p.kind == "memory" {
		raw := ui.override_target != "" ? ui.override_target : p.mem_target
		switch raw {
		case "user":
			return "USER.md"
		case "memory":
			return "MEMORY.md"
		case "loaded":
			if p.loaded_target_file != "" do return p.loaded_target_file
			return p.mem_kind == "preference" ? "USER.md" : "MEMORY.md"
		case:
			k := p.mem_kind != "" ? p.mem_kind : "fact"
			return fmt.tprintf("recall/%s.md", k)
		}
	}
	if p.kind == "skill" {
		slug := p.skill_name != "" ? p.skill_name : "draft-skill"
		return fmt.tprintf("skills/%s/SKILL.md", slug)
	}
	if p.kind == "policy" && p.policy_kind == core.POLICY_KIND_COMMAND_GUARD {
		return p.policy_shadow_mode ? "guardrail (shadow)" : "guardrail"
	}
	if p.kind == "subagent_profile" {
		slug := p.profile_slug != "" ? p.profile_slug : "worker"
		return fmt.tprintf("instructions/agents/%s.md", slug)
	}
	return "runtime policy"
}

atlas_warn_line :: proc(msg: string) -> string {
	if msg == "" do return ""
	if strings.has_prefix(msg, "⚠") do return msg
	return fmt.tprintf("⚠ %s", msg)
}

atlas_prop_effective_delivery :: proc(p: core.Atlas_Wire_Proposal, ui: Atlas_Proposal_UI) -> string {
	if atlas_is_linked_patch(p) do return p.delivery
	if !ui.broad_projects && !ui.broad_harness && ui.override_target == "" && p.delivery != "" {
		return p.delivery
	}
	eff_projects := ui.broad_projects ? "" : p.scope_projects
	eff_harnesses := ui.broad_harness ? "" : p.scope_harnesses
	switch p.kind {
	case "memory":
		scope_s := atlas_prop_scope_phrase(eff_projects, eff_harnesses, p.scope_models, pi_only = false)
		if atlas_prop_is_loaded(p, ui) {
			f := atlas_prop_effective_file(p)
			if p.supersedes_id != "" {
				return fmt.tprintf("If you turn this on: replaces an existing note in %s so every agent reads this version at the start of each session, %s.", f, scope_s)
			}
			return fmt.tprintf("If you turn this on: every agent reads this note at the start of each session, %s.", scope_s)
		}
		return fmt.tprintf("If you turn this on: agents see this note automatically when a prompt matches it, %s.", scope_s)
	case "skill":
		slug := p.skill_name != "" ? p.skill_name : "draft-skill"
		if eff_projects != "" || eff_harnesses != "" || p.scope_models != "" {
			scope_s := atlas_prop_scope_phrase(eff_projects, eff_harnesses, p.scope_models, pi_only = false)
			return fmt.tprintf("If you turn this on: adds a draft skill (%s) that agents can load when relevant, %s.", slug, scope_s)
		}
		return fmt.tprintf("If you turn this on: adds a draft skill (%s) that agents can load when relevant.", slug)
	case "policy":
		if p.policy_kind == core.POLICY_KIND_COMMAND_GUARD {
			disp_h := eff_harnesses != "" ? eff_harnesses : "claude"
			scope_s := atlas_prop_scope_phrase(eff_projects, "", p.scope_models, pi_only = false)
			if p.policy_shadow_mode {
				return fmt.tprintf("If you turn this on: adds a shadow guardrail (%s) %s.", disp_h, scope_s)
			}
			return fmt.tprintf("If you turn this on: adds a guardrail (%s) %s.", disp_h, scope_s)
		}
		scope_s := atlas_prop_scope_phrase(eff_projects, "pi", p.scope_models, pi_only = true)
		return fmt.tprintf("If you turn this on: adds a pi safety check %s.", scope_s)
	}
	return p.delivery
}

atlas_tab_inbox :: proc(w: f32) {
	th := theme()
	ov := &atlas_page.overview
	prop_slot := &atlas_page.res[.Proposals]
	rules_slot := &atlas_page.res[.Rules]
	mods_slot := &atlas_page.res[.Mods]
	ov_slot := &atlas_page.res[.Overview]

	pending_props := len(atlas_page.proposals)
	pending_mods := 0
	for m in atlas_page.mods do if atlas_mod_is_pending(m) do pending_mods += 1
	pending_rules := 0
	for p in atlas_page.rule_proposals do if p.status == "pending" do pending_rules += 1
	total_queue := pending_props + pending_mods + pending_rules

	inbox_any_initial_loading := (!prop_slot.loaded && prop_slot.load.async.active) ||
		(!rules_slot.loaded && rules_slot.load.async.active) ||
		(!mods_slot.loaded && mods_slot.load.async.active) ||
		(!ov_slot.loaded && ov_slot.load.async.active) // the verifying list: not "Nothing needs you" before it
	inbox_any_initial_err := (!prop_slot.loaded && prop_slot.load.err != "") ||
		(!rules_slot.loaded && rules_slot.load.err != "") ||
		(!mods_slot.loaded && mods_slot.load.err != "")
	inbox_header_loading := (prop_slot.loaded && atlas_load_show_header(prop_slot.load)) ||
		(rules_slot.loaded && atlas_load_show_header(rules_slot.load)) ||
		(mods_slot.loaded && atlas_load_show_header(mods_slot.load)) ||
		(ov_slot.loaded && atlas_load_show_header(ov_slot.load))
	{
		rev_lbl := atlas_op_in_flight(.Review_Run) ? "Reviewing…" : "Review now"
		hdr_left_w := text_w("Inbox", WEIGHT_BOLD)
		if total_queue > 0 do hdr_left_w += px(SP_2) + ui_badge_w(fmt.tprintf("%d waiting", total_queue))
		if (total_queue > 0 || !inbox_any_initial_loading) && inbox_header_loading do hdr_left_w += px(SP_2) + text_w("Loading…", FONT_UI_SMALL)
		hdr_right_w := atlas_pill_w("Refresh")
		if state.settings.atlas_learns do hdr_right_w += atlas_pill_w(rev_lbl) + px(SP_2)
		if hdr_left_w + hdr_right_w + px(SP_2) <= w {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.Text("Inbox", txt_single(th.text, WEIGHT_BOLD))
				if total_queue > 0 do ui_badge(fmt.tprintf("%d waiting", total_queue), th.waiting)
				if (total_queue > 0 || !inbox_any_initial_loading) && inbox_header_loading {
					clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
				}
				spacer()
				if state.settings.atlas_learns {
					atlas_pill_btn(clay.ID("atlas_inb_review"), rev_lbl, {what = .Review_Run})
				}
				atlas_pill_btn(clay.ID("atlas_inbox_refresh"), "Refresh", {what = .Ledger_Refresh})
			}
		} else {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.Text("Inbox", txt_single(th.text, WEIGHT_BOLD))
				if total_queue > 0 do ui_badge(fmt.tprintf("%d waiting", total_queue), th.waiting)
				if (total_queue > 0 || !inbox_any_initial_loading) && inbox_header_loading {
					clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
				}
			}
			bws := make([dynamic]f32, 0, 2, context.temp_allocator)
			if state.settings.atlas_learns do append(&bws, atlas_pill_w(rev_lbl))
			append(&bws, atlas_pill_w("Refresh"))
			for r in ui_flow_rows(bws[:], w, px(SP_2)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if state.settings.atlas_learns {
							switch idx {
							case 0: atlas_pill_btn(clay.ID("atlas_inb_review"), rev_lbl, {what = .Review_Run})
							case 1: atlas_pill_btn(clay.ID("atlas_inbox_refresh"), "Refresh", {what = .Ledger_Refresh})
							}
						} else {
							atlas_pill_btn(clay.ID("atlas_inbox_refresh"), "Refresh", {what = .Ledger_Refresh})
						}
					}
				}
			}
		}
		if atlas_cases.inbox_case != "" && atlas_page.inbox_selected < 0 {
			atlas_wrap_text("Checking the linked proposal…", w, th.text_muted, 2)
		} else if pending_props > 0 {
			atlas_wrap_text("↑/↓ select · Enter details · A Approve · D Dismiss · X Not now", w, th.text_muted, 2)
		}
	}
	atlas_res_err(.Overview, "Atlas overview", w)
	atlas_res_err(.Proposals, "proposals", w)
	atlas_res_err(.Rules, "tracked rules", w)
	atlas_res_err(.Mods, "mods", w)

	// Exception banners
	rc := &ov.review_circuit
	if rc.tripped || state.settings.learning_paused {
		if clay.UI(clay.ID("atlas_inb_exc_learn"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_2), childAlignment = {y = .Center}},
			backgroundColor = cc(with_alpha(th.error, 0.12)),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(th.error), width = clay.BorderOutside(pu(core.BORDER_W))},
		}) {
			rev_undo_tripped := rc.total_agent_changes >= 5 && rc.undo_rate > 0.30
			msg: string
			if rev_undo_tripped {
				msg = fmt.tprintf("Learning paused automatically: %d of %d recent changes were undone.", rc.reverted_changes, rc.total_agent_changes)
			} else if rc.dismiss_tripped {
				msg = fmt.tprintf("Learning paused automatically: %d of %d recent Inbox proposals were dismissed.", rc.dismiss_dismissed_7d, rc.dismiss_decided_7d)
			} else if rc.tripped {
				msg = fmt.tprintf("Learning paused automatically: %d of %d recent changes were undone.", rc.reverted_changes, rc.total_agent_changes)
			} else {
				msg = "Atlas learning is paused."
			}
			clay.TextDynamic(clip(msg, max(px(80), w - px(160)), FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
			spacer()
			atlas_pill_btn(clay.ID("atlas_inb_res_learn"), "Resume Learning", {what = .Resume_Learning}, active = true, warn = true)
		}
	}
	if ov.mod_circuit.tripped || state.settings.mods_paused {
		if clay.UI(clay.ID("atlas_inb_exc_mods"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_2), childAlignment = {y = .Center}},
			backgroundColor = cc(with_alpha(th.error, 0.12)),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(th.error), width = clay.BorderOutside(pu(core.BORDER_W))},
		}) {
			msg := ov.mod_circuit.tripped ? fmt.tprintf("Lua mods paused automatically: %d of %d recent changes were undone.", ov.mod_circuit.reverted_changes, ov.mod_circuit.total_changes) : "Lua mods are paused."
			clay.TextDynamic(clip(msg, max(px(80), w - px(160)), FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
			spacer()
			atlas_pill_btn(clay.ID("atlas_inb_res_mods"), "Resume Mods", {what = .Resume_Mods}, active = true, warn = true)
		}
	}

	if total_queue == 0 {
		if inbox_any_initial_loading {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
			atlas_weekly_learned_section(w)
			return
		}
		// a failed load (above): not "Nothing needs you", which it cannot know
		if inbox_any_initial_err || (state.settings.atlas_learns && (prop_slot.load.err != "" || ov_slot.load.err != "")) {
			atlas_weekly_learned_section(w)
			return
		}
		if clay.UI(clay.ID("atlas_inbox_empty"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_4)), childGap = pu(SP_2), layoutDirection = .TopToBottom, childAlignment = {x = .Center, y = .Center}},
			backgroundColor = cc(th.bg_elevated),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
		}) {
			if !state.settings.atlas_learns {
				clay.Text("Atlas learns is off", txt(th.text, WEIGHT_BOLD))
				atlas_wrap_text("When turned on, Deckhand watches your pi, Claude Code, and Codex sessions locally and sends a redacted summary to your chosen review model after a session ends. Nothing changes how your agents behave without your say-so here in the Inbox (unless you set a Safety Dial to Free), and every change has one-click Undo.", max(px(160), w - px(2 * SP_4)), th.text_secondary, 5)
				atlas_pill_btn(clay.ID("atlas_inb_enable"), "Turn on Atlas learns", {what = .Atlas_Learns}, active = true)
			} else {
				atlas_inbox_empty_learning_on(w - px(2 * SP_4)) // ui_atlas_inbox_cards.odin
			}
		}
		atlas_weekly_learned_section(w)
		return
	}

	vis_limit := max(ATLAS_INBOX_PAGE_SIZE, atlas_page.inbox_visible_limit)
	vis_props := min(len(atlas_page.proposals), vis_limit)
	for i in 0 ..< vis_props {
		atlas_proposal_card(atlas_page.proposals[i], i, w, i == atlas_page.inbox_selected, i == atlas_page.inbox_expanded)
	}
	if len(atlas_page.proposals) > vis_props {
		rem := len(atlas_page.proposals) - vis_props
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {0, 0, pu(SP_1), pu(SP_1)}, childAlignment = {x = .Center, y = .Center}}}) {
			atlas_pill_btn(clay.ID("atlas_inb_more"), fmt.tprintf("Show more (%d remaining)", rem), {what = .Inbox_Show_More})
		}
	}

	if pending_rules > 0 {
		clay.Text("Project Rules", txt(th.text_secondary, WEIGHT_BOLD))
		for p, i in atlas_page.rule_proposals {
			if p.status != "pending" do continue
			atlas_rule_proposal_card(p, i, w, "inb")
		}
	}

	if pending_mods > 0 {
		clay.Text("Lua Mods", txt(th.text_secondary, WEIGHT_BOLD))
		for m, i in atlas_page.mods {
			if !atlas_mod_is_pending(m) do continue
			atlas_mod_card(m, i, w, "inb")
		}
	}

	atlas_weekly_learned_section(w)
}

@(private = "file")
atlas_weekly_learned_section :: proc(w: f32) {
	ov := &atlas_page.overview
	if len(ov.weekly_learned) == 0 do return
	th := theme()
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {0, 0, pu(SP_2), 0}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Learned this week", txt(th.text_secondary, WEIGHT_BOLD))
		ui_badge(fmt.tprintf("%d", len(ov.weekly_learned)), th.accent)
		clay.Text("Recall notes auto-saved from your typed lessons", txt(th.text_muted, FONT_UI_SMALL))
	}
	for wl, i in ov.weekly_learned {
		mutating := atlas_weekly_mutating(wl.id, wl.change_id)
		if clay.UI(clay.ID("atlas_wl", u32(i)))(atlas_card_cfg(SP_2, SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				ui_badge(wl.kind != "" ? wl.kind : "lesson", th.accent)
				if wl.project != "" do ui_badge(wl.project, th.text_muted)
				clay.TextDynamic(clip(wl.text, max(px(80), w - px(240)), FONT_UI_SMALL), txt(th.text, FONT_UI_SMALL))
				spacer()
				if wl.ts > 0 do clay.TextDynamic(atlas_rel_ts(wl.ts), txt_single(th.text_muted, FONT_UI_SMALL))
				if wl.id != "" || wl.change_id > 0 {
					atlas_pill_btn(clay.ID("atlas_wl_undo", u32(i)), mutating ? "Updating…" : "Undo", {what = .Weekly_Learned_Undo, idx = i}, active = !mutating)
				}
			}
			if wl.why != "" {
				clay.TextDynamic(clip(wl.why, max(px(80), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
			}
		}
	}
}

// ---- Inbox triage ----

atlas_is_linked_patch :: proc(p: core.Atlas_Wire_Proposal) -> bool {
	return (p.kind == "skill_patch" || (p.kind == "skill" && p.skill_op != "")) && (p.case_id != "" || p.linked_case.case_id != "")
}

// One gate for the displayed action, direct hits, keyboard and palette. Older
// cores know only the body hash; never send a linked approval to them.
atlas_patch_unavailable :: proc(p: core.Atlas_Wire_Proposal, selected: bool) -> string {
	if p.kind != "skill_patch" && !(p.kind == "skill" && p.skill_op != "") do return ""
	if p.skill_locked do return fmt.tprintf("Skill %q is locked — unlock it before applying this edit", p.skill_name)
	if p.patch_error != "" do return p.patch_error
	if p.current_body_hash == "" do return "Target skill is missing or archived"
	if atlas_is_linked_patch(p) {
		if p.patch_review == "" || p.stale do return "Refresh Inbox or update the core to review this linked patch."
		if atlas_page.res[.Proposals].load.async.active do return "Refreshing Inbox…"
		if !selected do return "Select this patch to review it before applying."
	}
	return ""
}

atlas_inbox_triage :: proc(verb: string) -> bool {
	if atlas_cases.inbox_case != "" || atlas_inbox_decisions_blocked() do return true // keyboard and palette
	if len(atlas_page.proposals) == 0 do return false
	idx := atlas_page.inbox_selected
	if idx < 0 || idx >= len(atlas_page.proposals) {
		toast_show("Select a proposal first")
		return true
	}
	p := atlas_page.proposals[idx]
	if atlas_row_mutating(.Proposal_Triage, p.id) {
		toast_show("Already updating this item…")
		return true
	}
	pid := strings.clone(p.id, context.temp_allocator)
	label := strings.clone(p.summary != "" ? p.summary : p.id, context.temp_allocator)
	ui := atlas_prop_ui_get(p.id)
	linked := atlas_is_linked_patch(p)
	switch verb {
	case "approve":
		if reason := atlas_patch_unavailable(p, atlas_page.inbox_selected_id == p.id); reason != "" {
			toast_show(reason, err = true)
			return true
		}
		sp := !linked && ui.broad_projects ? "*" : ""
		sh := !linked && ui.broad_harness ? "*" : ""
		tgt := p.kind == "memory" ? ui.override_target : ""
		_ = atlas_op_start(.Proposal_Triage, core.Proposal_Approve{
			id              = pid,
			scope_projects  = sp,
			scope_harnesses = sh,
			target          = tgt,
			base_hash       = p.current_body_hash,
			patch_review    = p.patch_review,
		}, key = pid, arg1 = "approve", arg2 = label, uval = atlas_page.inbox_revision, bval = linked)
		return true
	case "dismiss_once":
		_ = atlas_op_start(.Proposal_Triage, core.Proposal_Dismiss{id = pid, remember = false}, key = pid, arg1 = "dismiss_once", arg2 = label, uval = atlas_page.inbox_revision, bval = linked)
		return true
	case "dismiss":
		_ = atlas_op_start(.Proposal_Triage, core.Proposal_Dismiss{id = pid, remember = true}, key = pid, arg1 = "dismiss", arg2 = label, uval = atlas_page.inbox_revision, bval = linked)
		return true
	}
	return false
}

atlas_proposal_triage_fail :: proc(_: Atlas_Op_Kind, r: core.Result, prop_id, verb, _: string, _: u64, linked: bool) -> bool {
	if linked && atlas_page.inbox_selected_id == prop_id do atlas_inbox_disarm()
	err_fb := verb == "approve" ? "Could not turn on suggestion" : "Could not dismiss suggestion"
	if !r.ok {
		toast_show(r.error != "" ? r.error : err_fb, err = true)
	} else {
		toast_show(fmt.tprintf("%s — background core reply did not finish", err_fb), err = true)
	}
	return true
}

atlas_proposal_triage_done :: proc(_: Atlas_Op_Kind, r: core.Result, prop_id, verb, label: string, revision: u64, linked: bool) -> bool {
	switch verb {
	case "approve":
		toast_show(atlas_inbox_approve_message(r.data, label != "" ? label : prop_id))
		pa: core.Atlas_Wire_Proposal_Approve
		if linked && (!atlas_decode_temp(r.data, &pa) || pa.warning != "") {
			if atlas_page.inbox_selected_id == prop_id do atlas_inbox_disarm()
			return true // wait for the authoritative reload; the card may still exist
		}
	case "dismiss_once":
		toast_show("Dismissed from Inbox")
	case "dismiss":
		toast_show("Hidden — you can restore it in Activity & Audit → Dismissed")
	}
	if atlas_ev.owner == prop_id do atlas_evidence_close() // its card is gone
	cur_idx := -1
	for row, i in atlas_page.proposals {
		if row.id == prop_id {
			cur_idx = i
			break
		}
	}
	if cur_idx >= 0 {
		was_selected := atlas_page.inbox_selected == cur_idx || (atlas_page.inbox_selected_id != "" && atlas_page.inbox_selected_id == prop_id)
		if revision != atlas_page.inbox_revision && (linked || atlas_is_linked_patch(atlas_page.proposals[cur_idx])) {
			if was_selected do atlas_inbox_disarm()
			return true
		}
		was_expanded := atlas_page.inbox_expanded == cur_idx || (atlas_page.inbox_expanded_id != "" && atlas_page.inbox_expanded_id == prop_id)
		ordered_remove(&atlas_page.proposals, cur_idx)
		atlas_page.inbox_revision += 1
		if was_expanded {
			atlas_inbox_set_expanded(-1)
		} else if atlas_page.inbox_expanded > cur_idx {
			atlas_inbox_set_expanded(atlas_page.inbox_expanded - 1)
		}
		if was_selected {
			next := min(cur_idx, len(atlas_page.proposals) - 1)
			if linked || (next >= 0 && atlas_is_linked_patch(atlas_page.proposals[next])) do atlas_inbox_disarm()
			else do atlas_inbox_set_selected(cur_idx)
		} else if atlas_page.inbox_selected > cur_idx {
			if atlas_is_linked_patch(atlas_page.proposals[atlas_page.inbox_selected - 1]) do atlas_inbox_disarm()
			else do atlas_inbox_set_selected(atlas_page.inbox_selected - 1)
		}
	}
	return true
}

// ---- Inbox click handler ----

atlas_proposal_hit :: proc(what: Atlas_Hit_Kind, idx: int) -> Hit_Atlas {
	return {what = what, idx = idx, uval = atlas_page.inbox_revision}
}

atlas_inbox_click :: proc(h: Hit_Atlas) -> bool {
	// Check the drawn list before selecting or acting. Only deliberate selection supersedes a jump.
	if h.what >= .Proposal_Select && h.what <= .Proposal_Dismiss {
		if h.uval != atlas_page.inbox_revision || h.idx < 0 || h.idx >= len(atlas_page.proposals) do return true
		if atlas_inbox_decisions_blocked() do return true
		if atlas_cases.inbox_case != "" {
			if h.what != .Proposal_Select && h.what != .Proposal_Toggle_Details do return true
			atlas_case_inbox_clear()
		}
	}
	#partial switch h.what {
	case .Proposal_Select:
		if h.idx >= 0 && h.idx < len(atlas_page.proposals) do atlas_inbox_set_selected(h.idx)
	case .Proposal_Toggle_Details:
		if h.idx >= 0 && h.idx < len(atlas_page.proposals) {
			atlas_inbox_set_selected(h.idx)
			atlas_inbox_set_expanded(atlas_page.inbox_expanded == h.idx ? -1 : h.idx)
		}
	case .Proposal_Scope_Project:
		atlas_proposal_set_broad_projects(h.idx, false)
	case .Proposal_Scope_All:
		atlas_proposal_set_broad_projects(h.idx, true)
	case .Proposal_Harness_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.proposals) {
			pid := atlas_page.proposals[h.idx].id
			ui := atlas_prop_ui_get(pid)
			ui.broad_harness = !ui.broad_harness
			atlas_prop_ui_set(pid, ui)
		}
	case .Proposal_Target_Loaded:
		if h.idx >= 0 && h.idx < len(atlas_page.proposals) {
			p := atlas_page.proposals[h.idx]
			ui := atlas_prop_ui_get(p.id)
			ui.override_target = (p.mem_target == "user" || p.mem_target == "memory" || p.mem_target == "loaded") ? "" : "loaded"
			atlas_prop_ui_set(p.id, ui)
		}
	case .Proposal_Target_Recall:
		if h.idx >= 0 && h.idx < len(atlas_page.proposals) {
			p := atlas_page.proposals[h.idx]
			ui := atlas_prop_ui_get(p.id)
			ui.override_target = (p.mem_target == "recall" || p.mem_target == "") ? "" : "recall"
			atlas_prop_ui_set(p.id, ui)
		}
	case .Proposal_Approve:
		if h.idx >= 0 && h.idx < len(atlas_page.proposals) {
			if atlas_patch_unavailable(atlas_page.proposals[h.idx], atlas_page.inbox_selected == h.idx) != "" do return true
			atlas_inbox_set_selected(h.idx)
			_ = atlas_inbox_triage("approve")
		}
	case .Proposal_Dismiss_Once:
		if h.idx >= 0 && h.idx < len(atlas_page.proposals) {
			atlas_inbox_set_selected(h.idx)
			_ = atlas_inbox_triage("dismiss_once")
		}
	case .Proposal_Dismiss:
		if h.idx >= 0 && h.idx < len(atlas_page.proposals) {
			atlas_inbox_set_selected(h.idx)
			_ = atlas_inbox_triage("dismiss")
		}
	case .Inbox_Show_More:
		atlas_page.inbox_visible_limit = max(ATLAS_INBOX_PAGE_SIZE, atlas_page.inbox_visible_limit) + ATLAS_INBOX_PAGE_SIZE
	case .Weekly_Learned_Undo:
		if h.idx >= 0 && h.idx < len(atlas_page.overview.weekly_learned) {
			wl := atlas_page.overview.weekly_learned[h.idx]
			if atlas_weekly_mutating(wl.id, wl.change_id) do break
			if wl.id != "" {
				wid := strings.clone(wl.id, context.temp_allocator)
				_ = atlas_op_start(.Weekly_Learned_Undo, core.Memory_Write{
					op      = "archive",
					target  = "recall",
					kind    = wl.kind != "" ? wl.kind : "lesson",
					id      = wid,
					version = 1,
					why     = "Reverted from Learned this week",
				}, key = wid)
			} else if wl.change_id > 0 {
				_ = atlas_ledger_undo(wl.change_id, from_weekly = true)
			}
		}
	case .Policy_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.policies) {
			p := atlas_page.policies[h.idx]
			if atlas_row_mutating(.Policy_Toggle, p.id) do break
			pid := strings.clone(p.id, context.temp_allocator)
			next_en := !p.enabled
			_ = atlas_op_start(.Policy_Toggle, core.Policy_Set{
				id                       = pid,
				kind                     = p.kind,
				rule                     = p.rule,
				enabled                  = next_en,
				threshold                = p.threshold,
				max_triggers_per_session = p.max_triggers_per_session,
				scope_projects           = p.scope_projects,
				scope_harnesses          = p.scope_harnesses,
				scope_models             = p.scope_models,
				shadow_mode              = p.shadow_mode,
				why                      = p.why,
			}, key = pid, bval = next_en)
		}
	case:
		return false
	}
	return true
}
