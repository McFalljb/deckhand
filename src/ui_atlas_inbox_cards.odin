package main

// The Atlas Inbox's one card shape, for every proposal kind (memory, skill, policy, customization,
// subagent_profile; skill_patch, rule_proposal, triggered_lesson, fix_brief, hygiene_cleanup,
// agents_md_promo):
//   header   kind · target · "N min across M sessions (K repos)" · age
//   title, then the cause or why, then the kind's body (diff, rule, lesson, cleanup items, …)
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
	case "memory":           return "Memory note", th.accent
	case "skill":            return p.skill_op != "" ? "Skill edit" : "Skill", p.skill_op != "" ? th.accent : th.done
	case "policy":
		if p.policy_kind == core.POLICY_KIND_COMMAND_GUARD do return p.policy_shadow_mode ? "Guardrail (shadow)" : "Guardrail", th.waiting
		return "Runtime policy", th.waiting
	case "customization":    return "Customization", th.accent
	case "subagent_profile": return "Subagent profile", th.accent
	case "skill_patch":      return "Skill patch", th.accent
	case "rule_proposal":    return "Rule", th.accent
	case "triggered_lesson": return "Triggered lesson", th.done
	case "fix_brief":        return "Fix brief", th.waiting
	case "hygiene_cleanup":  return "Hygiene cleanup", th.text_secondary
	case "agents_md_promo":  return "AGENTS.md promotion", th.accent
	}
	return p.kind != "" ? p.kind : "Suggestion", th.text_secondary
}

// What the card changes: a skill, a file, a target the fix is for.
atlas_card_target :: proc(p: core.Atlas_Wire_Proposal) -> string {
	pl := p.payload
	switch p.kind {
	case "skill_patch":
		name := p.skill_name != "" ? p.skill_name : pl.skill_name
		if p.case_id != "" && (p.stale || p.patch_receipt != "") do return name
		v := p.skill_base_version > 0 ? p.skill_base_version : pl.skill_base_version
		return v > 0 ? fmt.tprintf("%s (v%d → v%d)", name, v, v + 1) : name // a patch bumps the version by one
	case "rule_proposal":
		file := pl.rule_target
		kind := "global"
		if c := strings.index_byte(file, ':'); c >= 0 do kind, file = file[:c], file[c + 1:]
		if file == "" do file = "AGENTS.md"
		if kind == "project" && pl.rule_project_root != "" do return fmt.tprintf("%s/%s", filepath.base(pl.rule_project_root), file)
		return fmt.tprintf("%s %s", kind, file)
	case "triggered_lesson":
		return pl.project_tag != "" ? pl.project_tag : "all projects"
	case "fix_brief":
		if pl.fix_target_name != "" do return pl.fix_target_name
		return pl.fix_target_kind
	case "hygiene_cleanup":
		switch pl.cleanup_op {
		case "dedup_merge":    return "duplicate notes"
		case "archive_stale":  return "unused notes and skills"
		case "migrate_recall": return "Recall notes"
		}
		return "memory"
	case "agents_md_promo":
		return pl.promo_project_root != "" ? fmt.tprintf("%s/AGENTS.md", filepath.base(pl.promo_project_root)) : "AGENTS.md"
	case "memory":
		return atlas_prop_effective_file(p)
	case "skill":
		return p.skill_name
	case "subagent_profile":
		return p.profile_slug
	case "customization":
		return p.custom_cmd_type
	case "policy":
		return atlas_prop_short_projects(p.scope_projects)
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
	if p.patch_receipt != "" do return "Finish receipt"
	switch p.kind {
	case "skill_patch":      return "Apply patch"
	case "triggered_lesson": return "Save lesson"
	case "hygiene_cleanup":  return "Clean up"
	case "rule_proposal", "fix_brief", "agents_md_promo": return "Approve"
	}
	return "Turn on"
}

// What Approve does, in one sentence (the older kinds say it in their delivery line instead: "").
atlas_card_approve_what :: proc(p: core.Atlas_Wire_Proposal) -> string {
	if p.patch_receipt != "" do return ""
	pl := p.payload
	switch p.kind {
	case "skill_patch":
		return fmt.tprintf("Apply patch adds these lines to %s. Undo it in Activity & Audit.", p.skill_name != "" ? p.skill_name : pl.skill_name)
	case "rule_proposal":
		if pl.rule_safety_loosening do return "Approve moves it to Project Rules for a final yes, because it loosens a safety rule."
		return "Approve adds it right away when the Safety Dial is Free; otherwise it moves to Project Rules for a final yes."
	case "triggered_lesson":
		return "Save lesson adds it to Recall: agents see it only when it matches. Undo it in Activity & Audit."
	case "fix_brief":
		if p.delivery != "" do return p.delivery // the core's, which already ends with "Approve once it is fixed: …"
		return "Approve once it is fixed: Deckhand verifies it over 7-14 days and may reopen it."
	case "hygiene_cleanup":
		return "Clean up applies every item that is still as listed (edited, locked or pinned ones are skipped). One Undo in Activity & Audit restores them."
	case "agents_md_promo":
		return "Approve adds these lessons to the project's AGENTS.md if the file has not changed. Undo it in Activity & Audit."
	}
	return ""
}

DISMISS_WHAT :: "Dismiss: never suggest it again · Not now: hide it; it may come back"

// A triggered lesson's body heading (the browser's words for an error signature).
@(private = "file")
atlas_card_trigger_heading :: proc(kind, key: string) -> string {
	k := strings.trim_space(key)
	what := "an error"
	switch kind {
	case "op_class":  what = "a command"
	case "path_glob": what = "a file"
	}
	return k != "" ? fmt.tprintf("Shown when %s matches %s:", what, k) : fmt.tprintf("Shown when %s matches:", what)
}

// The refs a card cites: its Case's, else the fix brief's own, else a note's.
atlas_card_refs :: proc(p: core.Atlas_Wire_Proposal) -> []string {
	if len(p.linked_case.evidence_refs) > 0 do return p.linked_case.evidence_refs
	if len(p.payload.fix_evidence_refs) > 0 do return p.payload.fix_evidence_refs
	if p.payload.mem_refs != "" do return atlas_evidence_split_csv(p.payload.mem_refs)
	if p.mem_refs != "" do return atlas_evidence_split_csv(p.mem_refs)
	return nil
}

// One cleanup item ("<action>:<id>:<version>:<arg>") in words; "" for the card's own markers.
atlas_cleanup_item_text :: proc(item: string) -> string {
	parts := strings.split_n(item, ":", 4, context.temp_allocator)
	if len(parts) != 4 do return item
	action, id, arg := parts[0], parts[1], parts[3]
	switch action {
	case "file":
		return arg != "" ? fmt.tprintf("In %s:", arg) : "" // a heading for the notes that follow (dedup)
	case "keep":
		return fmt.tprintf("Keep note ^%s (the copy that stays)", id)
	case "archive":
		switch {
		case arg == "":                                                 return fmt.tprintf("Archive note ^%s", id)
		case strings.contains(arg, "/") || strings.has_suffix(arg, ".md"): return fmt.tprintf("Archive note ^%s (%s)", id, arg)
		}
		return fmt.tprintf("Archive note ^%s (a copy of ^%s)", id, arg) // dedup: arg is the note that stays
	case "promote":
		file := arg == "user" ? "USER.md" : (arg == "memory" ? "MEMORY.md" : arg)
		return file != "" ? fmt.tprintf("Move note ^%s to %s (read every session)", id, file) : fmt.tprintf("Move note ^%s to every session", id)
	case "skill":
		return fmt.tprintf("Archive unused skill %s", id)
	}
	return fmt.tprintf("%s %s", action, id)
}

// ---- the card ----

atlas_proposal_card :: proc(p: core.Atlas_Wire_Proposal, i: int, w: f32, selected: bool, expanded: bool) {
	th := theme()
	inner_w := max(px(80), w - px(2 * SP_3))
	mutating := atlas_row_mutating(.Proposal_Triage, p.id)
	pl := p.payload

	patch_reason := atlas_patch_unavailable(p, selected)
	patch_disabled := patch_reason != ""
	has_warn := p.conflict_note != "" || p.similar_to != "" || p.target_locked || p.skill_locked || p.stale || p.patch_error != ""
	border_col := selected ? th.accent : (has_warn ? with_alpha(th.waiting, 0.75) : th.border)

	card_id := clay.ID("atlas_prop", u32(i))
	ui_hit_reg(card_id, atlas_proposal_hit(.Proposal_Select, i))
	if clay.UI(card_id)(atlas_card_cfg(SP_3, SP_2, bg = selected ? mix(th.bg_elevated, th.accent, 0.06) : th.bg_elevated, border_col = border_col)) {
		atlas_card_header(p, i, inner_w)

		title := atlas_card_title(p)
		atlas_wrap_text(title, inner_w, th.text, expanded ? 4 : 2, WEIGHT_BOLD)

		cause := p.kind == "fix_brief" && pl.fix_cause != "" ? fmt.tprintf("Cause: %s", pl.fix_cause) : p.why
		if cause != "" && cause != title do atlas_wrap_text(cause, inner_w, th.text_secondary, expanded ? 6 : 2)
		if p.linked_case.unverified_source { // the Case join, not fix_unverified_source: the core sets that on every unstamped brief
			atlas_wrap_text("Unverified source: Deckhand did not stamp this report itself. Check the evidence before you act on it.", inner_w, th.waiting, 3)
		}

		if atlas_is_linked_patch(p) && p.patch_review != "" {
			if p.skill_base_hash != "" do atlas_wrap_text(fmt.tprintf("Reviewed base: v%d · %s", p.skill_base_version, core.cut_utf8(p.skill_base_hash, 12)), inner_w, th.text_secondary, 2)
			atlas_wrap_text(fmt.tprintf("Keeps skill scope: projects: %s · harnesses: %s · models: %s",
				p.scope_projects != "" ? p.scope_projects : "all", p.scope_harnesses != "" ? p.scope_harnesses : "all",
				p.scope_models != "" ? p.scope_models : "all"), inner_w, th.text_secondary, expanded ? ATLAS_CARD_BODY_MAX : 4)
		}
		if p.patch_receipt != "" {
			atlas_wrap_text(fmt.tprintf("Saved change #%s. Finish receipt updates the Case and clears this card without editing the skill again.", p.patch_receipt), inner_w, th.text, 4)
		} else if atlas_card_is_v2(p.kind) {
			atlas_card_v2_body(p, inner_w, expanded)
		} else {
			atlas_card_legacy_body(p, i, inner_w, expanded)
		}

		if refs := atlas_card_refs(p); len(refs) > 0 {
			atlas_evidence_chips(p.id, refs, inner_w, "atlas_ev_inb", u32(i))
			atlas_evidence_panel(p.id, inner_w)
		}
		if p.linked_case.watching != "" {
			atlas_wrap_text(fmt.tprintf("Watching: %s", p.linked_case.watching), inner_w, th.text_muted, 2)
		}

		if patch_disabled && atlas_is_linked_patch(p) {
			if p.kind == "skill" || (p.patch_error == "" && !p.skill_locked) do atlas_wrap_text(patch_reason, inner_w, th.waiting, 4)
		} else if what := atlas_card_approve_what(p); what != "" {
			atlas_wrap_text(what, inner_w, th.text, 3)
		}
		atlas_wrap_text(DISMISS_WHAT, inner_w, th.text_muted, 2)
		atlas_card_actions(p, i, inner_w, expanded, mutating, patch_disabled)
	}
}

atlas_card_is_v2 :: proc(kind: string) -> bool {
	switch kind {
	case "skill_patch", "rule_proposal", "triggered_lesson", "fix_brief", "hygiene_cleanup", "agents_md_promo":
		return true
	}
	return false
}

atlas_card_title :: proc(p: core.Atlas_Wire_Proposal) -> string {
	if p.summary != "" do return p.summary
	switch p.kind {
	case "policy":           return atlas_policy_title(p.policy_kind, p.policy_rule)
	case "skill":            if p.skill_name != "" do return p.skill_name
	case "memory":           if p.mem_text != "" do return p.mem_text
	case "customization":    return p.custom_cmd_type != "" ? p.custom_cmd_type : "Customization change"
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
	badge_w := ui_badge_w(badge, max_w = px(140))
	age_w := age != "" ? text_w(age, FONT_UI_SMALL) + px(SP_2) : 0
	room := max(px(40), w - badge_w - px(SP_2) - age_w)
	line := target
	if cost != "" do line = target != "" ? fmt.tprintf("%s · %s", target, cost) : cost
	cost_below := cost != "" && text_w(line, FONT_UI_SMALL) > room
	if cost_below do line = target
	hdr_id := clay.ID("atlas_prop_hdr", u32(i))
	ui_hit_reg(hdr_id, atlas_proposal_hit(.Proposal_Toggle_Details, i))
	if clay.UI(hdr_id)({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		ui_badge(badge, badge_col, max_w = px(140))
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

@(private = "file")
atlas_card_prefixed :: proc(text, prefix: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	rem := strings.trim_space(text)
	for ln in strings.split_lines_iterator(&rem) {
		if strings.builder_len(b) > 0 do strings.write_byte(&b, '\n')
		strings.write_string(&b, prefix)
		strings.write_string(&b, ln)
	}
	return strings.to_string(b)
}

// The new kinds' bodies, from the card's payload.
@(private = "file")
atlas_card_v2_body :: proc(p: core.Atlas_Wire_Proposal, w: f32, expanded: bool) {
	th := theme()
	pl := p.payload
	lines := expanded ? ATLAS_CARD_BODY_MAX : ATLAS_CARD_BODY_LINES
	small :: proc(s: string, w: f32, col: core.Rgba) {atlas_wrap_text(s, w, col, 2)}
	switch p.kind {
	case "skill_patch":
		if p.skill_created_by == "user" do small("You wrote this skill.", w, th.waiting)
		if p.skill_locked do small("⚠ This skill is locked: unlock it before applying the patch.", w, th.error)
		if p.patch_error != "" {
			atlas_wrap_text(atlas_warn_line(p.patch_error), w, th.error, 4) // the patch cannot apply: no diff to show
		} else {
			if p.stale do small("The skill changed since this was proposed: the diff is against its current text.", w, th.waiting)
			diff := strings.join(p.patch_diff, "\n", context.temp_allocator)
			if diff == "" do diff = atlas_card_prefixed(p.skill_patch_text != "" ? p.skill_patch_text : pl.skill_patch_text, "+ ")
			atlas_card_diff_box(diff, w, lines)
		}
	case "rule_proposal":
		if p.stale {
			why := p.conflict_note != "" ? p.conflict_note : p.delivery // the pending rule is gone or already decided
			small(atlas_warn_line(why != "" ? why : "This rule proposal is no longer pending."), w, th.error)
		}
		if pl.rule_safety_loosening do small("⚠ Loosens a safety rule", w, th.waiting)
		atlas_card_diff_box(atlas_card_prefixed(pl.rule_text, "+ "), w, lines)
	case "triggered_lesson":
		small(atlas_card_trigger_heading(pl.trigger_kind, pl.trigger_key), w, th.text_secondary)
		atlas_card_diff_box(atlas_card_prefixed(pl.mem_text, "+ "), w, lines)
	case "fix_brief":
		if pl.fix_suggested_data != "" {
			small("Suggested fix (from the investigation, not verified):", w, th.text_secondary)
			atlas_card_diff_box(pl.fix_suggested_data, w, expanded ? ATLAS_CARD_BODY_MAX : 3)
		}
	case "hygiene_cleanup":
		if pl.cleanup_preview != "" do atlas_wrap_text(pl.cleanup_preview, w, th.text_secondary, expanded ? 6 : 2)
		b := strings.builder_make(context.temp_allocator)
		for it in pl.cleanup_items {
			s := atlas_cleanup_item_text(it)
			if s == "" do continue
			if strings.builder_len(b) > 0 do strings.write_byte(&b, '\n')
			if strings.has_prefix(it, "file:") do strings.write_string(&b, s)
			else do fmt.sbprintf(&b, "• %s", s)
		}
		atlas_card_diff_box(strings.to_string(b), w, expanded ? ATLAS_CARD_BODY_MAX : 4)
	case "agents_md_promo":
		atlas_card_diff_box(pl.promo_diff_preview, w, lines)
	}
}

// The older kinds' details (Enter): the file and its diff, When agents see it, Where, Agent.
@(private = "file")
atlas_card_legacy_body :: proc(p: core.Atlas_Wire_Proposal, i: int, inner_w: f32, expanded: bool) {
	th := theme()
	ui := atlas_prop_ui_get(p.id)
	is_skill_patch := p.kind == "skill" && p.skill_op != ""
	patch_disabled := is_skill_patch && (p.skill_locked || p.patch_error != "" || p.current_body_hash == "")

	if delivery_s := atlas_prop_effective_delivery(p, ui); delivery_s != "" {
		atlas_wrap_text(delivery_s, inner_w, th.text, expanded ? 4 : 2)
	}
	if is_skill_patch {
		if p.skill_created_by == "user" do clay.Text("You wrote this skill", txt(th.waiting, FONT_UI_SMALL))
		if !patch_disabled && p.stale do atlas_wrap_text("Skill updated since proposed — showing fresh diff against current body.", inner_w, th.waiting, 2)
	}

	is_loaded := p.kind == "memory" && atlas_prop_is_loaded(p, ui)
	eff_conflict := p.conflict_note
	if is_loaded && p.supersedes_id != "" && p.target_locked && !strings.contains(eff_conflict, "is locked and cannot be replaced") {
		lw := fmt.tprintf("Target note ^%s is locked and cannot be replaced — unlock it in %s first.", p.supersedes_id, atlas_prop_effective_file(p))
		eff_conflict = eff_conflict != "" ? fmt.tprintf("%s %s", eff_conflict, lw) : lw
	}
	if !expanded {
		if eff_conflict != "" {
			atlas_wrap_text(atlas_warn_line(eff_conflict), inner_w, p.target_locked ? th.error : th.waiting, 2)
		} else if p.similar_to != "" {
			atlas_wrap_text(atlas_warn_line(p.similar_to), inner_w, th.waiting, 2)
		} else if is_loaded && p.supersedes_id != "" {
			atlas_wrap_text(fmt.tprintf("Replaces an existing note in %s", atlas_prop_effective_file(p)), inner_w, th.accent, 2)
		}
		return
	}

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
	if file_hdr != "" do atlas_wrap_text(file_hdr, inner_w, th.text_secondary, 2)
	if p.kind == "memory" && !is_loaded && p.supersedes_id != "" {
		atlas_wrap_text("Adds a note shown when relevant (existing note stays unchanged).", inner_w, th.text_muted, 2)
	}
	if eff_cap != "" do atlas_wrap_text(eff_cap, inner_w, strings.contains(eff_cap, "is full") ? th.waiting : th.text_muted, 2)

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
	atlas_card_diff_box(prev_s, inner_w, p.kind == "customization" ? 4096 : 12)

	if p.kind == "policy" {
		chk := ui.live_check_summary != "" ? ui.live_check_summary : p.check_summary
		if chk == "" do chk = "Not enough recent sessions to check yet."
		atlas_wrap_text(fmt.tprintf("Past sessions: %s", chk), inner_w, th.text_muted, 3)
	}
	atlas_wrap_text("Starts with each agent's next session. Undo in Activity & Audit.", inner_w, th.text_muted, 2)

	if p.kind == "memory" {
		l1 := is_loaded ? "• Every session" : "Every session"
		l2 := !is_loaded ? "• Only when relevant" : "Only when relevant"
		ws := [3]f32{text_w("When agents see it:", FONT_UI_SMALL), atlas_pill_w(l1), atlas_pill_w(l2)}
		for r in ui_flow_rows(ws[:], inner_w, px(SP_2)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					switch idx {
					case 0: clay.Text("When agents see it:", txt_single(th.text_secondary, FONT_UI_SMALL))
					case 1: atlas_pill_btn(clay.ID("atlas_prop_tgt_loaded", u32(i)), l1, atlas_proposal_hit(.Proposal_Target_Loaded, i), active = is_loaded)
					case 2: atlas_pill_btn(clay.ID("atlas_prop_tgt_recall", u32(i)), l2, atlas_proposal_hit(.Proposal_Target_Recall, i), active = !is_loaded)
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
		if p.kind != "policy" && p.scope_harnesses != "" {
			hlbl := clip(ui.broad_harness ? fmt.tprintf("All agents (narrow to %s)", p.scope_harnesses) : fmt.tprintf("Only %s (broaden to all)", p.scope_harnesses), max(px(60), inner_w - px(2 * SP_2)), FONT_UI_SMALL)
			hws := [2]f32{text_w("Agent:", FONT_UI_SMALL), atlas_pill_w(hlbl)}
			for r in ui_flow_rows(hws[:], inner_w, px(SP_2)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == 0 {
							clay.Text("Agent:", txt_single(th.text_secondary, FONT_UI_SMALL))
						} else {
							atlas_pill_btn(clay.ID("atlas_prop_har", u32(i)), hlbl, atlas_proposal_hit(.Proposal_Harness_Toggle, i))
						}
					}
				}
			}
		}
	}
	if eff_conflict != "" do atlas_wrap_text(atlas_warn_line(eff_conflict), inner_w, p.target_locked ? th.error : th.waiting, 6)
	if p.similar_to != "" do atlas_wrap_text(atlas_warn_line(p.similar_to), inner_w, th.waiting, 6)
}

// Approve (A), Dismiss (D), Not now (X), and the details toggle (Enter).
@(private = "file")
atlas_card_actions :: proc(p: core.Atlas_Wire_Proposal, i: int, inner_w: f32, expanded, mutating, patch_disabled: bool) {
	th := theme()
	checking := (atlas_cases.inbox_case != "" && atlas_page.inbox_selected < 0) || atlas_inbox_decisions_blocked()
	ok_lbl := fmt.tprintf("%s  A", atlas_card_approve_label(p))
	off_lbl := fmt.tprintf("%s (unavailable)", atlas_card_approve_label(p))
	det_lbl := expanded ? "Enter to hide details" : "Enter for details"
	det_w := text_w(det_lbl, FONT_UI_SMALL) + px(2 * SP_1)
	act_ws := make([dynamic]f32, 0, 4, context.temp_allocator)
	if mutating {
		append(&act_ws, atlas_pill_w("Updating…"))
	} else {
		append(&act_ws, atlas_pill_w(patch_disabled ? off_lbl : ok_lbl))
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
					switch idx {
					case 0:
						if patch_disabled {
							if clay.UI()({
								layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(TAB_H - 4))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
								backgroundColor = cc(th.bg_app),
								cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
								border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
							}) {
								clay.TextDynamic(off_lbl, txt_single(th.text_muted, FONT_UI_SMALL))
							}
						} else {
							atlas_pill_btn(clay.ID("atlas_prop_ok", u32(i)), ok_lbl, atlas_proposal_hit(.Proposal_Approve, i), active = true, disabled = checking)
						}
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

// " (5d left)", " (due today)" or " (awaiting the weekly check)": the soonest fix still counting.
atlas_verifying_left :: proc(items: []core.Atlas_Wire_Verifying) -> string {
	soonest := -1
	for v in items {
		if v.awaiting_sweep do continue
		if soonest < 0 || v.days_left < soonest do soonest = v.days_left
	}
	if soonest < 0 do return len(items) > 0 ? " (awaiting the weekly check)" : ""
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
		status := v.awaiting_sweep ? "awaiting the weekly check" : (v.days_left <= 0 ? "due today" : fmt.tprintf("%dd left", v.days_left))
		title := v.title != "" ? v.title : v.case_id
		atlas_wrap_text(fmt.tprintf("• %s · %s", title, status), w, v.awaiting_sweep ? th.text_muted : th.text_secondary, 2)
	}
	if s24 := ov.review_budget.sessions_24h; s24 > 0 {
		atlas_wrap_text(fmt.tprintf("Reviewed %d %s today.", s24, s24 == 1 ? "session" : "sessions"), w, th.text_muted, 1)
	}
}

// ---- what an Approve's reply says ----

// The toast for proposal_approve's reply: a fix brief has no undo; a cleanup whose items were all
// skipped says "Nothing left to clean" (not an error); a rule held for review says where it went.
atlas_inbox_approve_message :: proc(data, label: string) -> string {
	pa: core.Atlas_Wire_Proposal_Approve
	if atlas_decode_temp(data, &pa) && pa.approved {
		if pa.kind == "skill_patch" || pa.kind == "skill" {
			if pa.warning != "" do return pa.warning
			if pa.case_id != "" do return "Skill change recorded on the Case. Check Activity & Audit for Undo."
		}
		msg: string
		switch pa.kind {
		case "fix_brief":
			msg = "Marked as fixed: Deckhand verifies it over the next 7-14 days and may reopen it"
		case "hygiene_cleanup":
			msg = atlas_cleanup_message(pa.detail)
		case "skill_patch":
			msg = fmt.tprintf("Patch applied: %s (undo in Activity & Audit)", label)
		case "triggered_lesson":
			msg = fmt.tprintf("Lesson saved: %s (undo in Activity & Audit)", label)
		case:
			msg = fmt.tprintf("Turned on: %s (undo in Activity & Audit)", label)
		}
		if pa.warning != "" do msg = fmt.tprintf("%s · %s", msg, pa.warning)
		return msg
	}
	rp: core.Atlas_Wire_Rule_Propose
	if atlas_decode_temp(data, &rp) && rp.proposal_id != "" {
		if rp.applied do return fmt.tprintf("Rule added: %s (undo in Activity & Audit)", label)
		if rp.safety_loosening do return "Moved to Project Rules for a final yes: it loosens a safety rule"
		return "Moved to Project Rules for a final yes"
	}
	return fmt.tprintf("Turned on: %s (undo in Activity & Audit)", label)
}

atlas_cleanup_message :: proc(detail: string) -> string {
	hc: core.Atlas_Wire_Hygiene_Cleanup_Result
	if !atlas_decode_temp(detail, &hc) do return "Cleanup done (undo in Activity & Audit)"
	skipped := ""
	if n := len(hc.skipped); n > 0 {
		first := core.one_line(hc.skipped[0], context.temp_allocator)
		skipped = n == 1 ? fmt.tprintf("skipped %s", first) : fmt.tprintf("skipped %s and %d more", first, n - 1)
	}
	if !hc.applied {
		if skipped != "" do return fmt.tprintf("Nothing left to clean: %s", skipped)
		return "Nothing left to clean: these items were already gone"
	}
	done := hc.archived + hc.skills_archived + hc.promoted
	msg := fmt.tprintf("Cleaned up %d %s", done, done == 1 ? "item" : "items")
	if skipped != "" do msg = fmt.tprintf("%s · %s", msg, skipped)
	if hc.change_id > 0 do msg = fmt.tprintf("%s (undo in Activity & Audit)", msg)
	return msg
}
