package main

// Atlas Inbox tab (proposals, keyboard triage, weekly learned, policies) + current Atlas Jobs tab.

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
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
	if len(atlas_page.proposals) == 0 {
		atlas_page.inbox_selected = 0
		delete(atlas_page.inbox_selected_id)
		atlas_page.inbox_selected_id = ""
		return
	}
	c := clamp(idx, 0, len(atlas_page.proposals) - 1)
	atlas_page.inbox_selected = c
	if c >= max(ATLAS_INBOX_PAGE_SIZE, atlas_page.inbox_visible_limit) {
		atlas_page.inbox_visible_limit = ((c / ATLAS_INBOX_PAGE_SIZE) + 1) * ATLAS_INBOX_PAGE_SIZE
	}
	id := atlas_page.proposals[c].id
	if atlas_page.inbox_selected_id != id {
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
	atlas_prop_ui_prune()

	if len(atlas_page.proposals) == 0 {
		atlas_inbox_set_selected(0)
		atlas_inbox_set_expanded(-1)
		return
	}
	found_sel := -1
	if atlas_page.inbox_selected_id != "" {
		for row, i in atlas_page.proposals {
			if row.id == atlas_page.inbox_selected_id {
				found_sel = i
				break
			}
		}
	}
	if found_sel >= 0 {
		atlas_inbox_set_selected(found_sel)
	} else {
		atlas_inbox_set_selected(clamp(atlas_page.inbox_selected, 0, len(atlas_page.proposals) - 1))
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

atlas_policy_matches_scope :: proc(p: core.Atlas_Wire_Policy) -> bool {
	return atlas_tab_scope_matches(p.scope_projects, p.scope_harnesses, p.scope_models)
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

atlas_proposal_toggle_scope :: proc(idx: int) {
	if idx < 0 || idx >= len(atlas_page.proposals) do return
	ui := atlas_prop_ui_get(atlas_page.proposals[idx].id)
	atlas_proposal_set_broad_projects(idx, !ui.broad_projects)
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

atlas_synthesis_run :: proc() {
	if atlas_page.overview.synthesis_active || atlas_op_in_flight(.Synthesis_Run) do return
	_ = atlas_op_start(.Synthesis_Run, core.Synthesis_Run{})
}

atlas_synthesis_done :: proc(_: Atlas_Op_Kind, r: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	msg := "Checked recurring session patterns"
	wire: core.Atlas_Wire_Synthesis_Run
	if atlas_decode_temp(r.data, &wire) {
		if wire.launched {
			atlas_page.overview.synthesis_active = true
			msg = "Checking recurring session patterns in the background"
		} else if wire.busy {
			msg = "A session review or pattern check is already running"
		} else if elig, has_elig := wire.eligible_count.?; has_elig && elig == 0 {
			msg = "No new recurring pattern clusters ready yet"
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

atlas_policy_undo_change_id :: proc(policy_id: string) -> u64 {
	want := fmt.tprintf("policy:%s", policy_id)
	for ch in atlas_page.led_changes {
		if ch.undoable && ch.entry_id == want do return ch.change_id
	}
	return 0
}

@(private = "file")
atlas_prop_is_loaded :: proc(p: core.Atlas_Wire_Proposal, ui: Atlas_Proposal_UI) -> bool {
	if ui.override_target == "loaded" do return true
	if ui.override_target == "recall" do return false
	return p.mem_target == "user" || p.mem_target == "memory" || p.mem_target == "loaded"
}

@(private = "file")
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

@(private = "file")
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
	return "pi policy"
}

@(private = "file")
atlas_warn_line :: proc(msg: string) -> string {
	if msg == "" do return ""
	if strings.has_prefix(msg, "⚠") do return msg
	return fmt.tprintf("⚠ %s", msg)
}

@(private = "file")
atlas_prop_effective_delivery :: proc(p: core.Atlas_Wire_Proposal, ui: Atlas_Proposal_UI) -> string {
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

// ---- Inbox rendering ----

@(private = "file")
atlas_proposal_card :: proc(p: core.Atlas_Wire_Proposal, i: int, w: f32, selected: bool, expanded: bool) {
	th := theme()
	inner_w := max(px(80), w - px(2 * SP_3))
	ui := atlas_prop_ui_get(p.id)
	mutating := atlas_row_mutating(.Proposal_Triage, p.id)

	rare_pill := ""
	rare_col := th.accent
	title := p.summary
	switch p.kind {
	case "policy":
		if p.policy_kind == core.POLICY_KIND_COMMAND_GUARD {
			rare_pill = p.policy_shadow_mode ? "Guardrail (shadow)" : "Guardrail"
		} else {
			rare_pill = "pi policy"
		}
		rare_col = th.waiting
		if title == "" do title = atlas_policy_title(p.policy_kind, p.policy_rule)
	case "skill":
		if p.skill_op != "" {
			rare_pill = "Skill edit"
			rare_col = th.accent
		} else {
			rare_pill = "Skill"
			rare_col = th.done
		}
		if title == "" do title = p.skill_name
	case "memory":
		if title == "" do title = p.mem_text
	case "customization":
		rare_pill = "CUSTOMIZATION"
		rare_col = th.accent
		if title == "" do title = p.custom_cmd_type != "" ? p.custom_cmd_type : "Customization change"
	case "subagent_profile":
		rare_pill = "Subagent profile"
		rare_col = th.accent
		if title == "" do title = p.profile_slug != "" ? fmt.tprintf("Update %s profile", p.profile_slug) : "Subagent profile update"
	}
	if title == "" do title = p.id

	is_skill_patch := p.kind == "skill" && p.skill_op != ""
	patch_disabled := is_skill_patch && (p.skill_locked || p.patch_error != "" || p.current_body_hash == "")
	has_warn := p.conflict_note != "" || p.similar_to != "" || p.target_locked || p.skill_locked || p.stale || p.patch_error != ""
	border_col := selected ? th.accent : (has_warn ? with_alpha(th.waiting, 0.75) : th.border)

	card_id := clay.ID("atlas_prop", u32(i))
	ui_hit_reg(card_id, Hit_Atlas{what = .Proposal_Select, idx = i})
	if clay.UI(card_id)(atlas_card_cfg(SP_3, SP_2, bg = selected ? mix(th.bg_elevated, th.accent, 0.06) : th.bg_elevated, border_col = border_col)) {
		hdr_id := clay.ID("atlas_prop_hdr", u32(i))
		ui_hit_reg(hdr_id, Hit_Atlas{what = .Proposal_Toggle_Details, idx = i})
		if clay.UI(hdr_id)({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			if p.is_pattern do ui_badge("Pattern", th.accent)
			if rare_pill != "" do ui_badge(rare_pill, rare_col)
			badge_reserve: f32 = 70
			if p.is_pattern do badge_reserve += 70
			if rare_pill != "" do badge_reserve += 70
			title_max := max(px(60), inner_w - px(badge_reserve))
			clay.TextDynamic(clip(title, title_max, WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
			spacer()
			if p.created_ts > 0 {
				clay.TextDynamic(atlas_rel_ts(p.created_ts), txt_single(th.text_muted, FONT_UI_SMALL))
			}
		}

		why_line := p.why
		if p.seen_sessions > 1 {
			if why_line != "" {
				why_line = fmt.tprintf("%s · came up in %d sessions", why_line, p.seen_sessions)
			} else {
				why_line = fmt.tprintf("Came up in %d sessions", p.seen_sessions)
			}
		}
		if why_line != "" {
			atlas_wrap_text(why_line, inner_w, th.text_secondary, expanded ? 6 : 2)
		}

		if delivery_s := atlas_prop_effective_delivery(p, ui); delivery_s != "" {
			atlas_wrap_text(delivery_s, inner_w, th.text, expanded ? 4 : 2)
		}

		if is_skill_patch {
			if p.skill_created_by == "user" {
				clay.Text("You wrote this skill", txt(th.waiting, FONT_UI_SMALL))
			}
			if !patch_disabled && p.stale {
				atlas_wrap_text("Skill updated since proposed — showing fresh diff against current body.", inner_w, th.waiting, 2)
			}
		}

		is_loaded := p.kind == "memory" && atlas_prop_is_loaded(p, ui)
		eff_conflict := p.conflict_note
		if is_loaded && p.supersedes_id != "" && p.target_locked && !strings.contains(eff_conflict, "is locked and cannot be replaced") {
			lw := fmt.tprintf("Target note ^%s is locked and cannot be replaced — unlock it in %s first.", p.supersedes_id, atlas_prop_effective_file(p))
			eff_conflict = eff_conflict != "" ? fmt.tprintf("%s %s", eff_conflict, lw) : lw
		}
		if !expanded {
			if eff_conflict != "" {
				clay.TextDynamic(clip(atlas_warn_line(eff_conflict), inner_w, FONT_UI_SMALL), txt(p.target_locked ? th.error : th.waiting, FONT_UI_SMALL))
			} else if p.similar_to != "" {
				clay.TextDynamic(clip(atlas_warn_line(p.similar_to), inner_w, FONT_UI_SMALL), txt(th.waiting, FONT_UI_SMALL))
			} else if is_loaded && p.supersedes_id != "" {
				clay.TextDynamic(clip(fmt.tprintf("Replaces an existing note in %s", atlas_prop_effective_file(p)), inner_w, FONT_UI_SMALL), txt(th.accent, FONT_UI_SMALL))
			}
		}

		if expanded {
			eff_file := atlas_prop_effective_file(p)
			eff_cap := is_loaded ? (p.loaded_capacity_note != "" ? p.loaded_capacity_note : p.capacity_note) : ""

			file_hdr := ""
			switch p.kind {
			case "memory":
				if is_loaded && p.supersedes_id != "" {
					file_hdr = fmt.tprintf("Text replacing note in %s:", eff_file)
				} else if is_loaded {
					file_hdr = fmt.tprintf("Text added to %s:", eff_file)
				} else {
					file_hdr = fmt.tprintf("Text added to %s (only shown when relevant):", eff_file)
				}
			case "skill":
				file_hdr = is_skill_patch ? fmt.tprintf("Additive edit to %s:", eff_file) : fmt.tprintf("Draft skill added to %s:", eff_file)
			case "policy":
				file_hdr = "Safety check added for pi:"
			case "customization":
				file_hdr = eff_file != "" ? fmt.tprintf("Customization change (%s):", eff_file) : "Customization change:"
			case "subagent_profile":
				file_hdr = eff_file != "" ? fmt.tprintf("Subagent profile update (%s):", eff_file) : "Subagent profile update:"
			}
			if file_hdr != "" {
				clay.TextDynamic(clip(file_hdr, inner_w, FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
			}
			if p.kind == "memory" && !is_loaded && p.supersedes_id != "" {
				atlas_wrap_text("Adds a note shown when relevant (existing note stays unchanged).", inner_w, th.text_muted, 2)
			}
			if eff_cap != "" {
				cap_full := strings.contains(eff_cap, "is full")
				atlas_wrap_text(eff_cap, inner_w, cap_full ? th.waiting : th.text_muted, 2)
			}

			prev_s := ""
			if p.kind == "memory" {
				if is_loaded {
					prev_s = p.loaded_preview != "" ? p.loaded_preview : p.preview
				} else if p.preview != "" {
					pb := strings.builder_make(context.temp_allocator)
					rem := p.preview
					for ln in strings.split_lines_iterator(&rem) {
						if strings.has_prefix(ln, "- ") do continue
						if strings.builder_len(pb) > 0 do strings.write_byte(&pb, '\n')
						strings.write_string(&pb, ln)
					}
					prev_s = strings.to_string(pb)
				}
			} else {
				prev_s = p.preview
			}
			if prev_s == "" {
				switch p.kind {
				case "memory": prev_s = p.mem_text != "" ? fmt.tprintf("+ %s", p.mem_text) : ""
				case "skill":  prev_s = p.skill_description != "" ? fmt.tprintf("+ %s: %s", p.skill_name, p.skill_description) : p.skill_body
				case "policy": prev_s = fmt.tprintf("+ %s", atlas_policy_what_changes(p.policy_kind, p.policy_threshold, p.policy_rule, p.policy_shadow_mode))
				}
			}
			if prev_s != "" {
				if clay.UI()({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(2), layoutDirection = .TopToBottom},
					backgroundColor = cc(th.bg_app),
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					rem := prev_s
					line_n := 0
					max_lines := p.kind == "customization" ? 4096 : 12
					for ln in strings.split_lines_iterator(&rem) {
						if line_n >= max_lines do break
						line_n += 1
						col := th.text_secondary
						if strings.has_prefix(ln, "+ ") do col = th.done
						else if strings.has_prefix(ln, "- ") do col = th.error
						max_vis := p.kind == "customization" ? 2000 : (strings.has_prefix(ln, "+ ") ? 8 : 4)
						atlas_wrap_text(ln, max(px(60), inner_w - px(2 * SP_2)), col, max_vis)
					}
				}
			}

			if p.kind == "policy" {
				chk := ui.live_check_summary != "" ? ui.live_check_summary : p.check_summary
				if chk == "" do chk = "Not enough recent sessions to check yet."
				atlas_wrap_text(fmt.tprintf("Past sessions: %s", chk), inner_w, th.text_muted, 3)
			}

			atlas_wrap_text("Starts with each agent's next session. Undo in History & Safety.", inner_w, th.text_muted, 2)

			if p.kind == "memory" {
				l1 := is_loaded ? "• Every session" : "Every session"
				l2 := !is_loaded ? "• Only when relevant" : "Only when relevant"
				ws := [3]f32{text_w("When agents see it:", FONT_UI_SMALL), atlas_pill_w(l1), atlas_pill_w(l2)}
				for r in ui_flow_rows(ws[:], inner_w, px(SP_2)) {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
						for idx in r[0] ..< r[1] {
							switch idx {
							case 0: clay.Text("When agents see it:", txt_single(th.text_secondary, FONT_UI_SMALL))
							case 1: atlas_pill_btn(clay.ID("atlas_prop_tgt_loaded", u32(i)), l1, {what = .Proposal_Target_Loaded, idx = i}, active = is_loaded)
							case 2: atlas_pill_btn(clay.ID("atlas_prop_tgt_recall", u32(i)), l2, {what = .Proposal_Target_Recall, idx = i}, active = !is_loaded)
							}
						}
					}
				}
			}

			if !is_skill_patch && p.kind != "subagent_profile" && p.kind != "customization" {
				if p.scope_projects != "" {
					proj_lbl := atlas_prop_short_projects(p.scope_projects)
					p_only := clip(!ui.broad_projects ? fmt.tprintf("• Only %s", proj_lbl) : fmt.tprintf("Only %s", proj_lbl), max(px(60), inner_w - px(2 * SP_2)), FONT_UI_SMALL)
					p_all := ui.broad_projects ? "• All projects" : "All projects"
					show_sug := p.suggested_scope == "global" && !ui.broad_projects
					ws_arr := [4]f32{text_w("Where:", FONT_UI_SMALL), atlas_pill_w(p_only), atlas_pill_w(p_all), text_w("(suggested: All projects)", FONT_UI_SMALL)}
					n_ws := show_sug ? 4 : 3
					for r in ui_flow_rows(ws_arr[:n_ws], inner_w, px(SP_2)) {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
							for idx in r[0] ..< r[1] {
								switch idx {
								case 0: clay.Text("Where:", txt_single(th.text_secondary, FONT_UI_SMALL))
								case 1: atlas_pill_btn(clay.ID("atlas_prop_sc_proj", u32(i)), p_only, {what = .Proposal_Scope_Project, idx = i}, active = !ui.broad_projects)
								case 2: atlas_pill_btn(clay.ID("atlas_prop_sc_all", u32(i)), p_all, {what = .Proposal_Scope_All, idx = i}, active = ui.broad_projects)
								case 3: clay.Text("(suggested: All projects)", txt_single(th.text_muted, FONT_UI_SMALL))
								}
							}
						}
					}
				} else {
					clay.Text("Where: All projects", txt_single(th.text_secondary, FONT_UI_SMALL))
				}

				if p.kind != "policy" && p.scope_harnesses != "" {
					hlbl := clip(ui.broad_harness ? fmt.tprintf("All agents (narrow to %s)", p.scope_harnesses) : fmt.tprintf("Only %s (broaden to all)", p.scope_harnesses), max(px(60), inner_w - px(2 * SP_2)), FONT_UI_SMALL)
					hws := [2]f32{text_w("Agent:", FONT_UI_SMALL), atlas_pill_w(hlbl)}
					for r in ui_flow_rows(hws[:], inner_w, px(SP_2)) {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
							for idx in r[0] ..< r[1] {
								if idx == 0 {
									clay.Text("Agent:", txt_single(th.text_secondary, FONT_UI_SMALL))
								} else {
									atlas_pill_btn(clay.ID("atlas_prop_har", u32(i)), hlbl, {what = .Proposal_Harness_Toggle, idx = i})
								}
							}
						}
					}
				}
			}

			if eff_conflict != "" {
				atlas_wrap_text(atlas_warn_line(eff_conflict), inner_w, p.target_locked ? th.error : th.waiting, 6)
			}
			if p.similar_to != "" {
				atlas_wrap_text(atlas_warn_line(p.similar_to), inner_w, th.waiting, 6)
			}
		}

		// Action row
		det_lbl := expanded ? "Enter to hide details" : "Enter for details"
		det_w := text_w(det_lbl, FONT_UI_SMALL) + px(2 * SP_1)
		act_ws := make([dynamic]f32, 0, 4, context.temp_allocator)
		if mutating {
			append(&act_ws, atlas_pill_w("Updating…"))
		} else {
			append(&act_ws, atlas_pill_w(patch_disabled ? "Turn on (unavailable)" : "Turn on  A"))
			append(&act_ws, atlas_pill_w("Dismiss  D"))
			append(&act_ws, atlas_pill_w("Not now  X"))
		}
		append(&act_ws, det_w)
		det_idx := len(act_ws) - 1
		act_rows := ui_flow_rows(act_ws[:], inner_w, px(SP_2))
		for r in act_rows {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					if idx == det_idx {
						if len(act_rows) == 1 do spacer()
						det_id := clay.ID("atlas_prop_det", u32(i))
						det_hit := Hit_Atlas{what = .Proposal_Toggle_Details, idx = i}
						ui_hit_reg(det_id, det_hit)
						det_hov := atlas_hovered(det_hit)
						if clay.UI(det_id)({
							layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(TAB_H - 4))}, padding = {pu(SP_1), pu(SP_1), 0, 0}, childAlignment = {y = .Center}},
							backgroundColor = det_hov ? cc(mix(th.bg_elevated, th.text, TINT_BUTTON)) : clay.Color{},
							cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
						}) {
							clay.TextDynamic(det_lbl, txt_single(det_hov ? th.text : th.text_muted, FONT_UI_SMALL))
						}
					} else if mutating {
						atlas_updating_label()
					} else {
						switch idx {
						case 0:
							if patch_disabled {
								if clay.UI()({
									layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(TAB_H - 4))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
									backgroundColor = cc(th.bg_app),
									cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
									border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
								}) {
									clay.Text("Turn on (unavailable)", txt_single(th.text_muted, FONT_UI_SMALL))
								}
							} else {
								atlas_pill_btn(clay.ID("atlas_prop_ok", u32(i)), "Turn on  A", {what = .Proposal_Approve, idx = i}, active = true)
							}
						case 1:
							atlas_pill_btn(clay.ID("atlas_prop_dismiss", u32(i)), "Dismiss  D", {what = .Proposal_Dismiss, idx = i})
						case 2:
							atlas_pill_btn(clay.ID("atlas_prop_not_now", u32(i)), "Not now  X", {what = .Proposal_Dismiss_Once, idx = i})
						}
					}
				}
			}
		}
	}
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
		(!mods_slot.loaded && mods_slot.load.async.active)
	inbox_any_initial_err := (!prop_slot.loaded && prop_slot.load.err != "") ||
		(!rules_slot.loaded && rules_slot.load.err != "") ||
		(!mods_slot.loaded && mods_slot.load.err != "")
	inbox_header_loading := (prop_slot.loaded && atlas_load_show_header(prop_slot.load)) ||
		(rules_slot.loaded && atlas_load_show_header(rules_slot.load)) ||
		(mods_slot.loaded && atlas_load_show_header(mods_slot.load)) ||
		(ov_slot.loaded && atlas_load_show_header(ov_slot.load))
	{
		synth_lbl := (ov.synthesis_active || atlas_op_in_flight(.Synthesis_Run)) ? "Checking patterns…" : "Check patterns"
		rev_lbl := atlas_op_in_flight(.Review_Run) ? "Reviewing…" : "Review now"
		hdr_left_w := text_w("Inbox", WEIGHT_BOLD)
		if total_queue > 0 do hdr_left_w += px(SP_2) + ui_badge_w(fmt.tprintf("%d waiting", total_queue))
		if (total_queue > 0 || !inbox_any_initial_loading) && inbox_header_loading do hdr_left_w += px(SP_2) + text_w("Loading…", FONT_UI_SMALL)
		hdr_right_w := atlas_pill_w("Refresh")
		if state.settings.atlas_learns do hdr_right_w += atlas_pill_w(synth_lbl) + atlas_pill_w(rev_lbl) + px(2 * SP_2)
		if hdr_left_w + hdr_right_w + px(SP_2) <= w {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.Text("Inbox", txt_single(th.text, WEIGHT_BOLD))
				if total_queue > 0 do ui_badge(fmt.tprintf("%d waiting", total_queue), th.waiting)
				if (total_queue > 0 || !inbox_any_initial_loading) && inbox_header_loading {
					clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
				}
				spacer()
				if state.settings.atlas_learns {
					atlas_pill_btn(clay.ID("atlas_inb_synth"), synth_lbl, {what = .Synthesis_Run}, disabled = ov.synthesis_active || atlas_op_in_flight(.Synthesis_Run))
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
			bws := make([dynamic]f32, 0, 3, context.temp_allocator)
			if state.settings.atlas_learns do append(&bws, atlas_pill_w(synth_lbl), atlas_pill_w(rev_lbl))
			append(&bws, atlas_pill_w("Refresh"))
			for r in ui_flow_rows(bws[:], w, px(SP_2)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if state.settings.atlas_learns {
							switch idx {
							case 0: atlas_pill_btn(clay.ID("atlas_inb_synth"), synth_lbl, {what = .Synthesis_Run}, disabled = ov.synthesis_active || atlas_op_in_flight(.Synthesis_Run))
							case 1: atlas_pill_btn(clay.ID("atlas_inb_review"), rev_lbl, {what = .Review_Run})
							case 2: atlas_pill_btn(clay.ID("atlas_inbox_refresh"), "Refresh", {what = .Ledger_Refresh})
							}
						} else {
							atlas_pill_btn(clay.ID("atlas_inbox_refresh"), "Refresh", {what = .Ledger_Refresh})
						}
					}
				}
			}
		}
		if pending_props > 0 {
			atlas_wrap_text("↑/↓ select · Enter details · A Turn on · D Dismiss · X Not now", w, th.text_muted, 2)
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
		if inbox_any_initial_err {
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
				s24 := ov.review_budget.sessions_24h
				empty_title := s24 > 0 ? fmt.tprintf("Reviewed %d %s today · nothing waiting", s24, s24 == 1 ? "session" : "sessions") : "Nothing waiting for review."
				atlas_wrap_text(empty_title, w - px(2 * SP_4), th.text, 2, WEIGHT_BOLD)
				atlas_wrap_text("Suggestions for memory notes, skills, project rules, and pi safety checks will appear here for your approval.", w - px(2 * SP_4), th.text_muted, 3)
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

atlas_policy_card :: proc(p: core.Atlas_Wire_Policy, i: int, w: f32) {
	th := theme()
	inner_w := max(px(80), w - px(2 * SP_2))
	mutating := atlas_row_mutating(.Policy_Toggle, p.id)
	scol := p.enabled ? th.done : th.text_muted
	h_disp := p.scope_harnesses != "" ? p.scope_harnesses : "All harnesses"
	scope_txt := atlas_scope_label(p.scope_projects, h_disp, p.scope_models, pi_only = (p.scope_harnesses == "pi"))
	undo_cid := atlas_policy_undo_change_id(p.id)
	kind_badge := p.kind == core.POLICY_KIND_COMMAND_GUARD ? "Command guardrail" : (p.scope_harnesses == "pi" ? "Runtime policy (pi)" : "Runtime policy")

	if clay.UI(clay.ID("atlas_pol", u32(i)))(atlas_card_cfg(SP_2, SP_1)) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			ui_badge(kind_badge, th.waiting)
			clay.TextDynamic(clip(atlas_policy_title(p.kind, p.rule), max(px(60), inner_w - px(260)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
			ui_badge(p.enabled ? "On" : "Off", scol)
			if p.shadow_active do ui_badge("Shadow", th.accent)
			spacer()
			meta := p.kind == core.POLICY_KIND_COMMAND_GUARD ? fmt.tprintf("cap %d/tab", p.max_triggers_per_session) : fmt.tprintf("After %d× · cap %d/tab", p.threshold, p.max_triggers_per_session)
			clay.TextDynamic(meta, txt_single(th.text_muted, FONT_UI_SMALL))
		}
		clay.TextDynamic(clip(fmt.tprintf("Applies to: %s", scope_txt), inner_w, FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
		if p.shadow_summary != "" {
			clay.TextDynamic(clip(fmt.tprintf("Shadow (7d): %s", p.shadow_summary), inner_w, FONT_UI_SMALL), txt(th.accent, FONT_UI_SMALL))
		}
		atlas_wrap_text(atlas_policy_what_changes(p.kind, p.threshold, p.rule, p.shadow_active), inner_w, th.text_muted, 2)
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			tog_lbl := mutating ? "Updating…" : (p.enabled ? "Turn off" : "Turn on")
			atlas_pill_btn(clay.ID("atlas_pol_tog", u32(i)), tog_lbl, {what = .Policy_Toggle, idx = i}, active = !p.enabled && !mutating)
			if undo_cid > 0 {
				atlas_pill_btn(clay.ID("atlas_pol_undo", u32(i)), "Undo", {what = .Policy_Undo, uval = undo_cid})
			}
		}
	}
}

// ---- Inbox triage ----

atlas_inbox_triage :: proc(verb: string) -> bool {
	if len(atlas_page.proposals) == 0 do return false
	idx := clamp(atlas_page.inbox_selected, 0, len(atlas_page.proposals) - 1)
	p := atlas_page.proposals[idx]
	if atlas_row_mutating(.Proposal_Triage, p.id) {
		toast_show("Already updating this item…")
		return true
	}
	pid := strings.clone(p.id, context.temp_allocator)
	label := strings.clone(p.summary != "" ? p.summary : p.id, context.temp_allocator)
	ui := atlas_prop_ui_get(p.id)
	switch verb {
	case "approve":
		if p.kind == "skill" && p.skill_op != "" {
			if p.skill_locked {
				toast_show(fmt.tprintf("Skill %q is locked — unlock it before applying this edit", p.skill_name), err = true)
				return true
			}
			if p.patch_error != "" || p.current_body_hash == "" {
				toast_show(p.patch_error != "" ? p.patch_error : "Target skill is missing or archived", err = true)
				return true
			}
		}
		sp := ui.broad_projects ? "*" : ""
		sh := ui.broad_harness ? "*" : ""
		tgt := p.kind == "memory" ? ui.override_target : ""
		bhash := ""
		if p.kind == "skill" && p.skill_op != "" {
			bhash = p.current_body_hash != "" ? p.current_body_hash : p.skill_base_hash
		}
		_ = atlas_op_start(.Proposal_Triage, core.Proposal_Approve{
			id              = pid,
			scope_projects  = sp,
			scope_harnesses = sh,
			target          = tgt,
			base_hash       = bhash,
		}, key = pid, arg1 = "approve", arg2 = label)
		return true
	case "dismiss_once":
		_ = atlas_op_start(.Proposal_Triage, core.Proposal_Dismiss{id = pid, remember = false}, key = pid, arg1 = "dismiss_once", arg2 = label)
		return true
	case "dismiss":
		_ = atlas_op_start(.Proposal_Triage, core.Proposal_Dismiss{id = pid, remember = true}, key = pid, arg1 = "dismiss", arg2 = label)
		return true
	}
	return false
}

atlas_proposal_triage_fail :: proc(_: Atlas_Op_Kind, r: core.Result, _, verb, _: string, _: u64, _: bool) -> bool {
	err_fb := verb == "approve" ? "Could not turn on suggestion" : "Could not dismiss suggestion"
	if !r.ok {
		toast_show(r.error != "" ? r.error : err_fb, err = true)
	} else {
		toast_show(fmt.tprintf("%s — background core reply did not finish", err_fb), err = true)
	}
	return true
}

atlas_proposal_triage_done :: proc(_: Atlas_Op_Kind, _: core.Result, prop_id, verb, label: string, _: u64, _: bool) -> bool {
	switch verb {
	case "approve":
		toast_show(fmt.tprintf("Turned on: %s (undo anytime in History & Safety)", label != "" ? label : prop_id))
	case "dismiss_once":
		toast_show("Dismissed from Inbox")
	case "dismiss":
		toast_show("Hidden — you can restore it in History & Safety → Dismissed")
	}
	cur_idx := -1
	for row, i in atlas_page.proposals {
		if row.id == prop_id {
			cur_idx = i
			break
		}
	}
	if cur_idx >= 0 {
		was_selected := atlas_page.inbox_selected == cur_idx || (atlas_page.inbox_selected_id != "" && atlas_page.inbox_selected_id == prop_id)
		was_expanded := atlas_page.inbox_expanded == cur_idx || (atlas_page.inbox_expanded_id != "" && atlas_page.inbox_expanded_id == prop_id)
		ordered_remove(&atlas_page.proposals, cur_idx)
		if was_expanded {
			atlas_inbox_set_expanded(-1)
		} else if atlas_page.inbox_expanded > cur_idx {
			atlas_inbox_set_expanded(atlas_page.inbox_expanded - 1)
		}
		if was_selected {
			atlas_inbox_set_selected(cur_idx)
		} else if atlas_page.inbox_selected > cur_idx {
			atlas_inbox_set_selected(atlas_page.inbox_selected - 1)
		}
	}
	return true
}

// ---- Current Atlas Jobs tab (kept intact for PR 4b; PR 6 removes it) ----

@(private = "file")
atlas_jobs_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.jobs_arena_init do virtual.arena_destroy(&atlas_page.jobs_arena)
	_ = virtual.arena_init_growing(&atlas_page.jobs_arena)
	atlas_page.jobs_arena_init = true
	a := virtual.arena_allocator(&atlas_page.jobs_arena)
	atlas_page.job_ids = make([dynamic]string, a)
	return a
}

atlas_jobs_sync_ids :: proc() {
	if atlas_page.jobs_arena_init && len(atlas_page.job_ids) == len(state.jobs) {
		same := true
		for j, i in state.jobs {
			if atlas_page.job_ids[i] != j.id {
				same = false
				break
			}
		}
		if same do return
	}
	ja := atlas_jobs_reset_arena()
	for j in state.jobs {
		append(&atlas_page.job_ids, strings.clone(j.id, ja))
	}
}

atlas_tab_jobs :: proc(w: f32) {
	th := theme()
	atlas_jobs_sync_ids()
	ov := &atlas_page.overview
	ov_slot := &atlas_page.res[.Overview]

	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Scheduled Jobs", txt(th.text, WEIGHT_BOLD))
		if (!ov_slot.loaded && ov_slot.load.async.active) || (ov_slot.loaded && atlas_load_show_header(ov_slot.load)) {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		}
		spacer()
		atlas_pill_btn(clay.ID("atlas_job_refresh"), "Refresh", {what = .Ledger_Refresh})
		atlas_pill_btn(clay.ID("atlas_job_new"), "New job…", {what = .Job_New}, active = true)
	}
	atlas_res_err(.Overview, "Atlas overview", w)
	if len(state.jobs) == 0 {
		atlas_wrap_text("No scheduled jobs yet. Create a job to run Atlas or coding agents on a schedule.", w, th.text_muted, 3)
		return
	}
	for j, i in state.jobs {
		is_curator := j.id == "atlas-weekly-curator"
		can_run, _ := job_run_now_state(j)
		if clay.UI(clay.ID("atlas_job", u32(i)))(atlas_card_cfg(SP_2, SP_1, border_col = is_curator ? with_alpha(th.accent, 0.7) : th.border)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				name := j.name != "" ? j.name : j.id
				clay.TextDynamic(clip(name, max(px(60), w - px(240)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
				if is_curator do ui_badge("weekly curator", th.accent)
				spacer()
				if is_curator && ov.paths.curator_report_md != "" {
					atlas_pill_btn(clay.ID("atlas_job_curator_open"), "Open latest report", {what = .Curator_Report_Open})
				}
				atlas_pill_btn(clay.ID("atlas_job_open", u32(i)), "Open", {what = .Job_Open, idx = i})
				atlas_pill_btn(clay.ID("atlas_job_run", u32(i)), "Run Now", {what = .Job_Run, idx = i}, active = can_run, disabled = !can_run)
			}
			sub := j.paused ? "paused" : (j.schedule != "" ? j.schedule : "manual")
			if j.last_headline != "" do sub = fmt.tprintf("%s · %s", sub, j.last_headline)
			clay.TextDynamic(clip(sub, max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
		}
	}
}

// ---- Inbox & Jobs click handler ----

atlas_inbox_click :: proc(h: Hit_Atlas) -> bool {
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
				_ = atlas_ledger_undo(wl.change_id, refresh = true, from_weekly = true)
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
	case .Policy_Undo:
		_ = atlas_ledger_undo(h.uval)
	case .Job_New:
		ui_do(core.Job_Sheet{open = true})
	case .Job_Run:
		if h.idx >= 0 && h.idx < len(atlas_page.job_ids) {
			jid := atlas_page.job_ids[h.idx]
			if h.idx < len(state.jobs) && state.jobs[h.idx].id == jid {
				if ok, _ := job_run_now_state(state.jobs[h.idx]); !ok do return true
			} else {
				for j in state.jobs do if j.id == jid {
					if ok, _ := job_run_now_state(j); !ok do return true
					break
				}
			}
			ui_do_checked(core.Job_Run_Now{job = jid}, "Run now")
		}
	case .Job_Open:
		if h.idx >= 0 && h.idx < len(atlas_page.job_ids) {
			if atlas_op_in_flight(.Job_Open) do break
			jid := strings.clone(atlas_page.job_ids[h.idx], context.temp_allocator)
			_ = atlas_op_start(.Job_Open, core.Job_Open{job = jid, what = "note"}, key = jid, now = true)
		}
	case:
		return false
	}
	return true
}
