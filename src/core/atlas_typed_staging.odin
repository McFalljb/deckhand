package core

// One typed Inbox staging path shared by the Per-Case Investigator and explicit /learn
// (`review_run`). Every rule is enforced here in Odin; the
// model only suggests. Nothing is ever applied: each accepted fix stages exactly one v2 typed
// proposal (`skill_patch`, `rule_proposal`, `triggered_lesson`, `fix_brief`), or, for /learn
// only, a `subagent_profile` proposal. Callers do their own verdict / confidence / citation
// gating and Odin-side duplicate checks first.

import "core:fmt"
import "core:strings"

Atlas_Typed_Fix :: struct {
	kind, target, op, trigger_kind, trigger_key, content: string,
	summary, cause, why:                                   string,
	refs:                                                  []string, // Odin-verified L2 citations
	// Investigator: the Case the fix is for (target constraints, linkage, fix_brief provenance).
	has_case:                                              bool,
	case_snap:                                             Atlas_Case,
	evidence_text:                                         string, // a skill_patch target must appear here when the Case has no skill target
	// /learn: skill_patch targets limited to the skills surfaced in the reviewed session.
	allowed_skills:                                        []string,
	restrict_skills:                                       bool,
	allow_subagent_profile:                                bool,
	profile_model, profile_thinking:                       string,
	project_root:                                          string, // single canonical project of the evidence ("" = several / none)
	session_id:                                            string,
	label:                                                 string, // provenance for rule evidence ("Atlas Investigator" | "Atlas /learn")
}

// Line-by-line semantic duplicate check of a candidate against Loaded, Recall (all sources),
// the repo AGENTS.md and rejected-proposals.json. Returns a note when it duplicates.
@(private = "package")
atlas_typed_dedup_hit :: proc(cand: string, inv: Review_Inventory_Snapshot, project_root: string) -> string {
	if strings.trim_space(cand) == "" do return ""
	check_raw :: proc(cand, raw, where_: string) -> string {
		it := raw
		for line in strings.split_lines_iterator(&it) {
			t := strings.trim_space(line)
			if t == "" do continue
			text := t
			if e, ok := memory_parse_entry_line(t); ok && e.text != "" do text = e.text
			else if strings.has_prefix(text, "- ") do text = text[2:]
			text = scope_strip_inline_tags(text, context.temp_allocator)
			if semantic_dedup_is_duplicate(cand, text) do return fmt.tprintf("duplicates an existing %s entry", where_)
		}
		return ""
	}
	if h := check_raw(cand, inv.user_raw, "Loaded (USER.md)"); h != "" do return h
	if h := check_raw(cand, inv.mem_raw, "Loaded (MEMORY.md)"); h != "" do return h
	for raw in inv.recall_raw do if h := check_raw(cand, raw, "Recall"); h != "" do return h
	if project_root != "" {
		if txt, ok := review_read_text_bounded(fmt.tprintf("%s/AGENTS.md", project_root), 256 * 1024, true, context.temp_allocator); ok {
			if h := check_raw(cand, txt, "repo AGENTS.md"); h != "" do return h
		}
	}
	if rej, rerr := rejection_recent_summaries(0, context.temp_allocator); rerr == "" {
		for item in rej do if semantic_dedup_is_duplicate(cand, item) do return "duplicates a rejected proposal"
	}
	return ""
}

@(private = "package")
atlas_stage_typed_fix :: proc(f: Atlas_Typed_Fix) -> Investigate_Route {
	not_staged :: proc(note: string) -> Investigate_Route { return {outcome = "not_staged", note = note} }
	if !atlas_learning_active() do return not_staged("Atlas learning is off or paused")
	cs := f.case_snap
	case_id := f.has_case ? cs.case_id : ""
	summary := cut_utf8(redact_secrets(memory_clean_single_line(f.summary)), 200)
	why := cut_utf8(redact_secrets(memory_clean_single_line(f.why != "" ? f.why : f.cause)), 240)
	content := strings.trim_space(f.content)
	if summary == "" do summary = cut_utf8(redact_secrets(memory_clean_single_line(content)), 200)
	refs_csv := strings.join(f.refs, ",", context.temp_allocator)

	stage :: proc(p: Pending_Proposal, cand: string) -> Investigate_Route {
		if blocked, reason, rerr := rejection_is_blocked_any_scope(p.signature, p.kind, cand); blocked || rerr != "" {
			return {outcome = "not_staged", note = rerr != "" ? fmt.tprintf("rejection check failed: %s", rerr) : (reason != "" ? reason : "suppressed by a previous rejection")}
		}
		id, already, serr := pending_proposals_stage(p, context.temp_allocator)
		if serr != "" do return {outcome = "not_staged", note = serr}
		return {outcome = "staged", kind = p.kind, proposal_id = id, note = already ? "already pending" : ""}
	}

	switch f.kind {
	case "skill_patch":
		name := strings.trim_space(f.target)
		op := f.op
		if !skill_name_ok(name) do return not_staged("invalid skill name")
		if op != "append_step" && op != "append_recovery" do return not_staged("skill_patch op must be append_step or append_recovery")
		if f.restrict_skills {
			surfaced := false
			for sk in f.allowed_skills do if sk == name { surfaced = true; break }
			if !surfaced do return not_staged(fmt.tprintf("skill %q was not surfaced or used in this session", name))
		} else if f.has_case {
			if cs.target_kind == "skill" && cs.target_name != "" && name != cs.target_name do return not_staged("skill_patch must target the Case's skill")
			if cs.target_kind != "skill" && !strings.contains(f.evidence_text, name) do return not_staged("the patched skill does not appear in the evidence")
		} else {
			return not_staged("skill_patch needs a Case or a surfaced skill")
		}
		recs, rerr := skills_list_records(context.temp_allocator)
		if rerr != "" do return not_staged(rerr)
		rec: Skill_Record
		found := false
		for sr in recs do if sr.meta.name == name { rec, found = sr, true; break }
		if !found do return not_staged("skill not found")
		if rec.meta.status == "archived" || rec.effective_status == "archived" do return not_staged("skill is archived")
		if rec.meta.locked do return not_staged("skill is locked")
		if !rec.meta.allow_atlas_patches do return not_staged("skill does not allow Atlas patches")
		if rec.meta.scope.invalid do return not_staged("skill has invalid scope frontmatter")
		if _, _, perr := skill_patch_project(rec.body, op, content, context.temp_allocator); perr != "" do return not_staged(perr)
		// base_version and the base hash always come from Odin's live skill snapshot, never the model.
		return stage(Pending_Proposal{
			kind = "skill_patch", case_id = case_id, session_id = f.session_id,
			signature = proposal_skill_patch_signature(name, op, content, context.temp_allocator),
			summary = cut_utf8(fmt.tprintf("Edit %s (%s): %s", name, op == "append_recovery" ? "add recovery" : "add step", summary), 200), why = why,
			skill_name = name, skill_op = op, skill_patch_text = content,
			skill_base_version = rec.meta.version, skill_base_hash = rec.body_hash, skill_evidence = refs_csv,
		}, fmt.tprintf("%s/%s: %s", name, op, content))

	case "rule_proposal":
		// Strictly through instruction_rules.odin rule_propose (line budgets, 5/week agent cap,
		// write scans, safety-loosening highlight); never agents_md_propose.
		tgt := strings.to_lower(strings.trim_space(f.target), context.temp_allocator)
		if col := strings.index_byte(tgt, ':'); col > 0 do tgt = tgt[:col]
		if tgt == "" || tgt == "agents.md" do tgt = "global"
		if tgt != "global" && tgt != "project" do return not_staged("rule_proposal target must be global or project")
		pid: u64 = 0
		if tgt == "project" {
			if f.has_case do pid = cs.origin_project_id
			if pid == 0 && f.project_root != "" do pid = atlas_find_registered_project_id(f.project_root)
			if pid == 0 do return not_staged("no registered project for a project rule")
		}
		lines := make([dynamic]string, 0, 4, context.temp_allocator)
		rem := content
		for ln in strings.split_lines_iterator(&rem) {
			t := strings.trim_space(ln)
			if t != "" do append(&lines, t)
		}
		if len(lines) == 0 do return not_staged("rule_proposal has no lines")
		rule_target := fmt.tprintf("%s:AGENTS.md", tgt)
		rule_text := strings.join(lines[:], "\n", context.temp_allocator)
		// A project rule's signature names its project, so repo A's proposal never joins repo B's
		// card. Global signatures are unchanged; a project card staged before this (signature
		// without the project) still matches when its pending rule is for the same project, and
		// an exact rejection recorded under that older signature still applies.
		legacy_sig := proposal_rule_signature(rule_target, rule_text, context.temp_allocator)
		sig := tgt == "project" ? proposal_rule_signature(fmt.tprintf("project:%d:AGENTS.md", pid), rule_text, context.temp_allocator) : legacy_sig
		for rs in ([]string{sig, legacy_sig}) {
			if blocked, reason, rerr := rejection_is_blocked_any_scope(rs, "rule_proposal", rule_text); blocked || rerr != "" {
				return not_staged(rerr != "" ? fmt.tprintf("rejection check failed: %s", rerr) : (reason != "" ? reason : "suppressed by a previous rejection"))
			}
			if sig == legacy_sig do break
		}
		// Dedup before rule_propose_apply (which has no duplicate check and counts toward the
		// 5/week agent cap): an identical Inbox card or pending rule is never proposed again.
		if snap, serr := pending_proposals_snapshot(context.temp_allocator); serr == "" {
			for p in snap {
				if p.kind != "rule_proposal" do continue
				same := p.signature == sig
				if !same && sig != legacy_sig && p.signature == legacy_sig {
					rp_old, found, _ := rule_proposal_lookup(p.rule_id, context.temp_allocator)
					same = found && rp_old.project_id == pid
				}
				if same do return {outcome = "staged", kind = p.kind, proposal_id = p.id, note = "already pending"}
			}
		} else {
			return not_staged(serr)
		}
		if _, dup := rule_find_pending_duplicate(tgt, "AGENTS.md", pid, lines[:]); dup do return not_staged("an identical instruction rule proposal is already pending")
		friction := case_id != "" ? case_id : (f.session_id != "" ? fmt.tprintf("session %s", f.session_id) : "atlas learn")
		rp, _ := rule_propose_apply(Rule_Propose{
			target_kind = tgt, target_file = "AGENTS.md", project_id = pid, add_lines = lines[:],
			evidence = cut_utf8(fmt.tprintf("%s (%s): %s [%s]", f.label != "" ? f.label : "Atlas", friction, summary, refs_csv), 600),
			target_friction = friction, why = why,
		}, Caller{kind = .Control})
		if !rp.ok do return not_staged(rp.error)
		rule_id := json_path(rp.data, "proposal_id")
		loosening := strings.contains(rp.data, `"safety_loosening":true`)
		rt := stage(Pending_Proposal{
			kind = "rule_proposal", case_id = case_id, session_id = f.session_id, signature = sig, summary = summary, why = why,
			rule_text = rule_text, rule_target = rule_target, rule_id = rule_id,
			rule_project_root = tgt == "project" ? f.project_root : "", rule_safety_loosening = loosening,
		}, rule_text)
		// Never leave a rule without its own new Inbox card.
		if rt.outcome != "staged" || rt.note == "already pending" do rule_withdraw_pending(rule_id)
		return rt

	case "triggered_lesson":
		tk, _ := memory_normalize_trigger_kind(f.trigger_kind)
		key := strings.trim_space(f.trigger_key)
		text := cut_utf8(memory_clean_single_line(content), 400)
		if verr := proposal_validate_triggered_lesson(tk, key, text); verr != "" do return not_staged(verr)
		return stage(Pending_Proposal{
			kind = "triggered_lesson", case_id = case_id, session_id = f.session_id,
			signature = proposal_triggered_lesson_signature(tk, key, text, context.temp_allocator),
			summary = summary, why = why, mem_text = text, mem_kind = "lesson", mem_target = "recall",
			mem_refs = strings.join(f.refs[:min(len(f.refs), MEMORY_REFS_MAX_RECALL)], ",", context.temp_allocator),
			trigger_kind = tk, trigger_key = key, scope_projects = f.project_root, scope_key = proposal_scope_key(f.project_root, "", ""),
		}, fmt.tprintf("%s=%s: %s", tk, key, text))

	case "fix_brief":
		// Stage only: a fix brief never executes anything. It needs a cause and >= 1 verified citation.
		// Every model-written field is sanitized, redacted, write-scanned and capped here, so both
		// producers (Investigator, /learn) get the same treatment.
		clean_fb :: proc(s: string, max_bytes: int) -> string {
			return cut_utf8(redact_secrets(mod_sanitize_markdown(strings.trim_space(s), INVESTIGATE_FINDING_MAX_BYTES, context.temp_allocator)), max_bytes)
		}
		if len(f.refs) == 0 do return not_staged("fix_brief needs at least one verified citation")
		fb_cause := clean_fb(f.cause, 1200)
		if fb_cause == "" do return not_staged("fix_brief needs a cause")
		tk := f.has_case && cs.target_kind != "" ? cs.target_kind : "target"
		tn := f.has_case && cs.target_name != "" ? cs.target_name : cut_utf8(redact_secrets(memory_clean_single_line(f.target)), 120)
		if tn == "" do return not_staged("fix_brief needs a target")
		fb_data := clean_fb(content, INVESTIGATE_FIX_CONTENT_MAX)
		for fld in ([]string{fb_cause, fb_data, tn}) {
			if fld == "" do continue
			if serr := memory_scan_write_text_opts(fld, INVESTIGATE_FINDING_MAX_BYTES, allow_tabs = true); serr != "" do return not_staged(fmt.tprintf("fix_brief %s", serr))
		}
		erefs := make([dynamic]string, 0, len(f.refs), context.temp_allocator)
		for x in f.refs do append(&erefs, x)
		stamped := f.has_case && cs.core_stamped && !cs.unverified_source
		return stage(Pending_Proposal{
			kind = "fix_brief", case_id = case_id, session_id = f.session_id,
			// One card per Case (Investigator) or per fix target (/learn), whichever session proposed it.
			signature = proposal_fix_brief_signature(case_id != "" ? case_id : "learn", tk, tn, context.temp_allocator),
			summary = summary, why = why, fix_target_kind = tk, fix_target_name = tn,
			fix_origin_project_id = stamped ? cs.origin_project_id : 0, fix_core_stamped = stamped, fix_unverified_source = !stamped,
			fix_cause = fb_cause, fix_evidence_refs = erefs, fix_suggested_data = fb_data,
		}, fmt.tprintf("%s/%s: %s", tk, tn, summary))

	case "subagent_profile":
		// /learn only (its sole producer): staged for approval, never written directly; pins the
		// current on-disk hash so approval refuses if the profile changed meanwhile.
		if !f.allow_subagent_profile do return not_staged("subagent_profile is not allowed here")
		op := strings.to_lower(strings.trim_space(f.op), context.temp_allocator)
		if op == "" do op = "append_guidance"
		ptxt := strings.trim_space(redact_secrets(content))
		pmodel := strings.trim_space(f.profile_model)
		pthink := strings.trim_space(f.profile_thinking)
		slug, is_builtin, exists, _, _, cur_hash, rerr := subagent_profile_read_current(strings.trim_space(f.target), context.temp_allocator)
		if rerr != "" do return not_staged(rerr)
		if !is_builtin && !exists do return not_staged(fmt.tprintf("subagent profile %q does not exist", slug))
		if op != "append_guidance" && op != "replace_text" && op != "set_metadata" do return not_staged("unsupported subagent_profile op (must be append_guidance, replace_text, or set_metadata)")
		if ptxt == "" && pmodel == "" && pthink == "" do return not_staged("subagent_profile proposal must specify text, model, or thinking")
		if (op == "append_guidance" && len(ptxt) > 4096) || len(ptxt) > SUBAGENT_PROFILE_MAX_BYTES do return not_staged("subagent_profile proposal text exceeds size limit")
		if ptxt != "" && subagent_proposal_text_has_frontmatter(ptxt) do return not_staged("subagent_profile proposal text must not contain YAML frontmatter")
		if ptxt != "" {
			if serr := customization_scan_user_text(ptxt); serr != "" do return not_staged(serr)
		}
		sig := proposal_subagent_profile_signature(slug, op, ptxt, pmodel, pthink, context.temp_allocator)
		return stage(Pending_Proposal{
			kind = "subagent_profile", session_id = f.session_id, signature = sig,
			summary = cut_utf8(redact_secrets(fmt.tprintf("Improve %s subagent profile (%s)", slug, op == "replace_text" ? "rewrite" : (op == "set_metadata" ? "routing" : "guidance"))), 200),
			why = why, profile_slug = slug, profile_op = op, profile_text = ptxt,
			profile_expected_hash = exists ? cur_hash : SUBAGENT_PROFILE_HASH_ABSENT, profile_model = pmodel, profile_thinking = pthink,
		}, fmt.tprintf("%s/%s: %s", slug, op, ptxt != "" ? ptxt : fmt.tprintf("model=%s thinking=%s", pmodel, pthink)))
	}
	return not_staged("invalid fix kind")
}
