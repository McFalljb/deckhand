package main

// The Atlas Inbox's one card shape, for active proposal kinds (fix_brief, policy, customization)
// and any persisted retired legacy cards loaded from disk (dismiss-only):
//   header   kind · target · "N min across M sessions (K repos)" · age
//   title, then the cause or why, then the kind's body
//   Evidence chips (sess_…#turn: the Evidence panel, ui_atlas_evidence.odin)
//   "Watching: <counter> (baseline …)"
//   what each button does, then the buttons.
// Plus the honest empty state, and what an Approve's reply says (atlas_inbox_approve_message).

import "core:fmt"
import "core:math"
import "core:path/filepath"
import "core:strings"
import "core"
import clay "../build/clay-odin"

ATLAS_CARD_BODY_LINES :: 6 // a collapsed card's body lines (Enter shows the rest, up to ATLAS_CARD_BODY_MAX)
ATLAS_CARD_BODY_MAX :: 40
ATLAS_EMPTY_VERIFYING_MAX :: 5

// ---- what a card says about its kind ----

atlas_card_badge :: proc(p: core.Atlas_Wire_Proposal) -> (label: string, col: core.Rgba) {
	th := theme()
	switch p.kind {
	case "policy":
		if p.policy_kind == core.POLICY_KIND_COMMAND_GUARD do return p.policy_shadow_mode ? "Guardrail (shadow)" : "Guardrail", th.waiting
		return "Runtime policy", th.waiting
	case "customization":    return "Customization", th.accent
	case "fix_brief":        return "Fix brief", th.waiting
	case "memory":           return "Memory note (retired)", th.text_secondary
	case "skill":            return "Skill (retired)", th.text_secondary
	case "subagent_profile": return "Subagent profile (retired)", th.text_secondary
	case "skill_patch":      return "Skill patch (retired)", th.text_secondary
	case "rule_proposal":    return "Rule (retired)", th.text_secondary
	case "triggered_lesson": return "Triggered lesson (retired)", th.text_secondary
	case "hygiene_cleanup":  return "Hygiene cleanup (retired)", th.text_secondary
	case "agents_md_promo":  return "AGENTS.md promotion (retired)", th.text_secondary
	}
	return p.kind != "" ? p.kind : "Suggestion", th.text_secondary
}

// What the card changes: a file, a target the fix is for.
atlas_card_target :: proc(p: core.Atlas_Wire_Proposal) -> string {
	pl := p.payload
	switch p.kind {
	case "fix_brief":
		if pl.fix_target_name != "" do return pl.fix_target_name
		return pl.fix_target_kind
	case "customization":
		return p.custom_cmd_type
	case "policy":
		return atlas_prop_short_projects(p.scope_projects)
	case "skill_patch", "skill":
		return p.skill_name != "" ? p.skill_name : pl.skill_name
	case "rule_proposal":
		file := pl.rule_target
		kind := "global"
		if c := strings.index_byte(file, ':'); c >= 0 do kind, file = file[:c], file[c + 1:]
		if file == "" do file = "AGENTS.md"
		if kind == "project" && pl.rule_project_root != "" do return fmt.tprintf("%s/%s", filepath.base(pl.rule_project_root), file)
		return fmt.tprintf("%s %s", kind, file)
	case "triggered_lesson":
		return pl.project_tag != "" ? pl.project_tag : "all projects"
	case "hygiene_cleanup":
		return "memory"
	case "agents_md_promo":
		return pl.promo_project_root != "" ? fmt.tprintf("%s/AGENTS.md", filepath.base(pl.promo_project_root)) : "AGENTS.md"
	case "memory":
		return atlas_prop_effective_file(p)
	case "subagent_profile":
		return p.profile_slug
	}
	return p.linked_case.target_name
}

// "38 min across 2 sessions (2 repos)" from the card's Case; without one, how often it came up.
atlas_card_cost :: proc(p: core.Atlas_Wire_Proposal) -> string {
	c := p.linked_case
	if c.case_id == "" {
		return p.seen_sessions > 1 ? fmt.tprintf("came up in %d sessions", p.seen_sessions) : ""
	}
	mins := ""
	if c.friction_minutes >= 1 {
		mins = fmt.tprintf("%d min", int(math.round(c.friction_minutes)))
	} else if c.friction_minutes > 0 {
		mins = "under 1 min"
	}
	sess := ""
	if c.distinct_root_sessions > 0 do sess = fmt.tprintf("%d %s", c.distinct_root_sessions, c.distinct_root_sessions == 1 ? "session" : "sessions")
	repos := c.distinct_projects > 1 ? fmt.tprintf(" (%d repos)", c.distinct_projects) : ""
	switch {
	case mins != "" && sess != "": return fmt.tprintf("%s across %s%s", mins, sess, repos)
	case mins != "":               return mins
	case sess != "":               return fmt.tprintf("seen in %s%s", sess, repos)
	}
	return ""
}

// The Approve button's label (A key).
atlas_card_approve_label :: proc(p: core.Atlas_Wire_Proposal) -> string {
	if p.kind == "fix_brief" do return "Approve"
	return "Turn on"
}

// What Approve does, in one sentence (policy & customization say it in their delivery line instead: "").
atlas_card_approve_what :: proc(p: core.Atlas_Wire_Proposal) -> string {
	if core.proposal_is_retired_kind(p.kind) {
		return p.delivery != "" ? p.delivery : core.PROPOSAL_RETIRED_DELIVERY
	}
	if p.kind == "fix_brief" {
		if p.delivery != "" do return p.delivery
		return "Approve once it is fixed: Deckhand verifies it over 7-14 days and may reopen it."
	}
	return ""
}

DISMISS_WHAT :: "Dismiss: never suggest it again · Not now: hide it; it may come back"

// The refs a card cites: its Case's, else the fix brief's own, else a note's.
atlas_card_refs :: proc(p: core.Atlas_Wire_Proposal) -> []string {
	if len(p.linked_case.evidence_refs) > 0 do return p.linked_case.evidence_refs
	if len(p.payload.fix_evidence_refs) > 0 do return p.payload.fix_evidence_refs
	if p.payload.mem_refs != "" do return atlas_evidence_split_csv(p.payload.mem_refs)
	if p.mem_refs != "" do return atlas_evidence_split_csv(p.mem_refs)
	return nil
}

// ---- the card ----

atlas_proposal_card :: proc(p: core.Atlas_Wire_Proposal, i: int, w: f32, selected: bool, expanded: bool) {
	th := theme()
	inner_w := max(px(80), w - px(2 * SP_3))
	mutating := atlas_row_mutating(.Proposal_Triage, p.id)
	pl := p.payload
	retired := core.proposal_is_retired_kind(p.kind)

	has_warn := !retired && (p.conflict_note != "" || p.similar_to != "" || p.target_locked || p.stale)
	border_col := selected ? th.accent : (has_warn ? with_alpha(th.waiting, 0.75) : th.border)

	card_id := clay.ID("atlas_prop", u32(i))
	ui_hit_reg(card_id, atlas_proposal_hit(.Proposal_Select, i))
	if clay.UI(card_id)(atlas_card_cfg(SP_3, SP_2, bg = selected ? mix(th.bg_elevated, th.accent, 0.06) : th.bg_elevated, border_col = border_col)) {
		atlas_card_header(p, i, inner_w)

		title := atlas_card_title(p)
		atlas_wrap_text(title, inner_w, th.text, expanded ? 4 : 2, WEIGHT_BOLD)

		cause := p.kind == "fix_brief" && pl.fix_cause != "" ? fmt.tprintf("Cause: %s", pl.fix_cause) : p.why
		if cause != "" && cause != title do atlas_wrap_text(cause, inner_w, th.text_secondary, expanded ? 6 : 2)
		if p.linked_case.unverified_source {
			atlas_wrap_text("Unverified source: Deckhand did not stamp this report itself. Check the evidence before you act on it.", inner_w, th.waiting, 3)
		}

		if retired {
			// Persisted legacy card: dismiss-only notice (no legacy approval chrome).
		} else if p.kind == "fix_brief" {
			if pl.fix_suggested_data != "" {
				atlas_wrap_text("Suggested fix (from the investigation, not verified):", inner_w, th.text_secondary, 2)
				atlas_card_diff_box(pl.fix_suggested_data, inner_w, expanded ? ATLAS_CARD_BODY_MAX : 3)
			}
		} else {
			atlas_card_active_body(p, i, inner_w, expanded)
		}

		if refs := atlas_card_refs(p); len(refs) > 0 {
			atlas_evidence_chips(p.id, refs, inner_w, "atlas_ev_inb", u32(i))
			atlas_evidence_panel(p.id, inner_w)
		}
		if p.linked_case.watching != "" {
			atlas_wrap_text(fmt.tprintf("Watching: %s", p.linked_case.watching), inner_w, th.text_muted, 2)
		}

		if what := atlas_card_approve_what(p); what != "" {
			atlas_wrap_text(what, inner_w, retired ? th.text_secondary : th.text, 3)
		}
		atlas_wrap_text(DISMISS_WHAT, inner_w, th.text_muted, 2)
		atlas_card_actions(p, i, inner_w, expanded, mutating, retired)
	}
}

atlas_card_title :: proc(p: core.Atlas_Wire_Proposal) -> string {
	if p.summary != "" do return p.summary
	switch p.kind {
	case "policy":           return atlas_policy_title(p.policy_kind, p.policy_rule)
	case "customization":    return p.custom_cmd_type != "" ? p.custom_cmd_type : "Customization change"
	case "skill", "skill_patch": if p.skill_name != "" do return p.skill_name
	case "memory":           if p.mem_text != "" do return p.mem_text
	case "subagent_profile": return p.profile_slug != "" ? fmt.tprintf("Update %s profile", p.profile_slug) : "Subagent profile update"
	}
	if p.linked_case.title != "" do return p.linked_case.title
	return p.id
}

// kind · target · cost, then the age at the right; the cost wraps under when the line is too narrow.
@(private = "file")
atlas_card_header :: proc(p: core.Atlas_Wire_Proposal, i: int, w: f32) {
	th := theme()
	badge, badge_col := atlas_card_badge(p)
	target := atlas_card_target(p)
	cost := atlas_card_cost(p)
	age := p.created_ts > 0 ? atlas_rel_ts(p.created_ts) : ""
	badge_w := ui_badge_w(badge, max_w = px(180))
	age_w := age != "" ? text_w(age, FONT_UI_SMALL) + px(SP_2) : 0
	room := max(px(40), w - badge_w - px(SP_2) - age_w)
	line := target
	if cost != "" do line = target != "" ? fmt.tprintf("%s · %s", target, cost) : cost
	cost_below := cost != "" && text_w(line, FONT_UI_SMALL) > room
	if cost_below do line = target
	hdr_id := clay.ID("atlas_prop_hdr", u32(i))
	ui_hit_reg(hdr_id, atlas_proposal_hit(.Proposal_Toggle_Details, i))
	if clay.UI(hdr_id)({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		ui_badge(badge, badge_col, max_w = px(180))
		if line != "" do clay.TextDynamic(clip(line, room, FONT_UI_SMALL), txt_single(th.text_secondary, FONT_UI_SMALL))
		spacer()
		if age != "" do clay.TextDynamic(age, txt_single(th.text_muted, FONT_UI_SMALL))
	}
	if cost_below do atlas_wrap_text(cost, w, th.text_secondary, 2)
}

// Diff-style lines: "+ " green, "- " red, the rest secondary; at most max_lines, then "+N more lines".
@(private = "file")
atlas_card_diff_box :: proc(text: string, w: f32, max_lines: int) {
	if strings.trim_space(text) == "" do return
	th := theme()
	if clay.UI()({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(2), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_app),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
	}) {
		lw := max(px(60), w - px(2 * SP_2))
		total := strings.count(text, "\n") + 1
		rem := text
		n := 0
		for ln in strings.split_lines_iterator(&rem) {
			if n >= max_lines do break
			n += 1
			col := th.text_secondary
			if strings.has_prefix(ln, "+ ") do col = th.done
			else if strings.has_prefix(ln, "- ") do col = th.error
			atlas_wrap_text(ln != "" ? ln : " ", lw, col, 8)
		}
		if total > n do clay.TextDynamic(fmt.tprintf("+%d more %s", total - n, total - n == 1 ? "line" : "lines"), txt_single(th.text_muted, FONT_UI_SMALL))
	}
}

// Policy & customization card details (Enter): preview, scope controls, warnings.
@(private = "file")
atlas_card_active_body :: proc(p: core.Atlas_Wire_Proposal, i: int, inner_w: f32, expanded: bool) {
	th := theme()
	ui := atlas_prop_ui_get(p.id)

	if delivery_s := atlas_prop_effective_delivery(p, ui); delivery_s != "" {
		atlas_wrap_text(delivery_s, inner_w, th.text, expanded ? 4 : 2)
	}
	if !expanded {
		if p.conflict_note != "" {
			atlas_wrap_text(atlas_warn_line(p.conflict_note), inner_w, p.target_locked ? th.error : th.waiting, 2)
		} else if p.similar_to != "" {
			atlas_wrap_text(atlas_warn_line(p.similar_to), inner_w, th.waiting, 2)
		}
		return
	}

	eff_file := atlas_prop_effective_file(p)
	file_hdr := ""
	switch p.kind {
	case "policy":
		file_hdr = "Safety check added for pi:"
	case "customization":
		file_hdr = eff_file != "" ? fmt.tprintf("Customization change (%s):", eff_file) : "Customization change:"
	}
	if file_hdr != "" do atlas_wrap_text(file_hdr, inner_w, th.text_secondary, 2)

	prev_s := p.preview
	if prev_s == "" && p.kind == "policy" {
		prev_s = fmt.tprintf("+ %s", atlas_policy_what_changes(p.policy_kind, p.policy_threshold, p.policy_rule, p.policy_shadow_mode))
	}
	atlas_card_diff_box(prev_s, inner_w, p.kind == "customization" ? 4096 : 12)

	if p.kind == "policy" {
		chk := ui.live_check_summary != "" ? ui.live_check_summary : p.check_summary
		if chk == "" do chk = "Not enough recent sessions to check yet."
		atlas_wrap_text(fmt.tprintf("Past sessions: %s", chk), inner_w, th.text_muted, 3)
	}
	atlas_wrap_text("Starts with each agent's next session. Undo in Activity & Audit.", inner_w, th.text_muted, 2)

	if p.kind != "customization" {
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
						case 1: atlas_pill_btn(clay.ID("atlas_prop_sc_proj", u32(i)), p_only, atlas_proposal_hit(.Proposal_Scope_Project, i), active = !ui.broad_projects)
						case 2: atlas_pill_btn(clay.ID("atlas_prop_sc_all", u32(i)), p_all, atlas_proposal_hit(.Proposal_Scope_All, i), active = ui.broad_projects)
						case 3: clay.Text("(suggested: All projects)", txt_single(th.text_muted, FONT_UI_SMALL))
						}
					}
				}
			}
		} else {
			clay.Text("Where: All projects", txt_single(th.text_secondary, FONT_UI_SMALL))
		}
	}
	if p.conflict_note != "" do atlas_wrap_text(atlas_warn_line(p.conflict_note), inner_w, p.target_locked ? th.error : th.waiting, 6)
	if p.similar_to != "" do atlas_wrap_text(atlas_warn_line(p.similar_to), inner_w, th.waiting, 6)
}

// Approve (A), Dismiss (D), Not now (X), and the details toggle (Enter).
@(private = "file")
atlas_card_actions :: proc(p: core.Atlas_Wire_Proposal, i: int, inner_w: f32, expanded, mutating, retired: bool) {
	th := theme()
	checking := (atlas_cases.inbox_case != "" && atlas_page.inbox_selected < 0) || atlas_inbox_decisions_blocked()
	ok_lbl := fmt.tprintf("%s  A", atlas_card_approve_label(p))
	det_lbl := expanded ? "Enter to hide details" : "Enter for details"
	det_w := text_w(det_lbl, FONT_UI_SMALL) + px(2 * SP_1)
	act_ws := make([dynamic]f32, 0, 4, context.temp_allocator)
	if mutating {
		append(&act_ws, atlas_pill_w("Updating…"))
	} else {
		if !retired do append(&act_ws, atlas_pill_w(ok_lbl))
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
					det_hit := atlas_proposal_hit(.Proposal_Toggle_Details, i)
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
					btn := retired ? idx + 1 : idx
					switch btn {
					case 0:
						atlas_pill_btn(clay.ID("atlas_prop_ok", u32(i)), ok_lbl, atlas_proposal_hit(.Proposal_Approve, i), active = true, disabled = checking)
					case 1:
						atlas_pill_btn(clay.ID("atlas_prop_dismiss", u32(i)), "Dismiss  D", atlas_proposal_hit(.Proposal_Dismiss, i), disabled = checking)
					case 2:
						atlas_pill_btn(clay.ID("atlas_prop_not_now", u32(i)), "Not now  X", atlas_proposal_hit(.Proposal_Dismiss_Once, i), disabled = checking)
					}
				}
			}
		}
	}
}

// ---- the honest empty state ----

// " (5d left)", " (due today)" or " (awaiting next sync)": the soonest fix still counting.
atlas_verifying_left :: proc(items: []core.Atlas_Wire_Verifying) -> string {
	soonest := -1
	for v in items {
		if v.awaiting_sweep do continue
		if soonest < 0 || v.days_left < soonest do soonest = v.days_left
	}
	if soonest < 0 do return len(items) > 0 ? " (awaiting next sync)" : ""
	if soonest <= 0 do return " (due today)"
	return fmt.tprintf(" (%dd left)", soonest)
}

atlas_inbox_empty_title :: proc(items: []core.Atlas_Wire_Verifying) -> string {
	if len(items) == 0 do return "Nothing needs you"
	return fmt.tprintf("Nothing needs you · %d %s being verified%s", len(items), len(items) == 1 ? "fix" : "fixes", atlas_verifying_left(items))
}

// Learning on and nothing waiting: what is being verified, and nothing else.
atlas_inbox_empty_learning_on :: proc(w: f32) {
	th := theme()
	ov := &atlas_page.overview
	atlas_wrap_text(atlas_inbox_empty_title(ov.verifying), w, th.text, 2, WEIGHT_BOLD)
	for v, k in ov.verifying {
		if k >= ATLAS_EMPTY_VERIFYING_MAX {
			clay.TextDynamic(fmt.tprintf("+%d more", len(ov.verifying) - k), txt_single(th.text_muted, FONT_UI_SMALL))
			break
		}
		status := v.awaiting_sweep ? "awaiting next sync" : (v.days_left <= 0 ? "due today" : fmt.tprintf("%dd left", v.days_left))
		title := v.title != "" ? v.title : v.case_id
		atlas_wrap_text(fmt.tprintf("• %s · %s", title, status), w, v.awaiting_sweep ? th.text_muted : th.text_secondary, 2)
	}
	if s24 := ov.review_budget.sessions_24h; s24 > 0 {
		atlas_wrap_text(fmt.tprintf("Reviewed %d %s today.", s24, s24 == 1 ? "session" : "sessions"), w, th.text_muted, 1)
	}
}

// ---- what an Approve's reply says ----

atlas_inbox_approve_message :: proc(data, label: string) -> string {
	pa: core.Atlas_Wire_Proposal_Approve
	if atlas_decode_temp(data, &pa) && pa.approved {
		msg: string
		switch pa.kind {
		case "fix_brief":
			msg = "Marked as fixed: Deckhand verifies it over the next 7-14 days and may reopen it"
		case:
			msg = fmt.tprintf("Turned on: %s (undo in Activity & Audit)", label)
		}
		if pa.warning != "" do msg = fmt.tprintf("%s · %s", msg, pa.warning)
		return msg
	}
	return fmt.tprintf("Turned on: %s (undo in Activity & Audit)", label)
}
