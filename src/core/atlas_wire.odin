package core

// Typed shapes of the Atlas result payloads (Result.data) that the window and the browser client
// read: one struct per JSON object the core's writers emit, decoded with atlas_wire_decode.
//
// The writers stay hand-written (fmt.sbprintf / json_quote, next to each command); these structs
// are the read side. atlas_wire_test.odin runs the writers and checks every key and value against
// them, so a writer and its struct cannot drift apart unnoticed.
//
// Conventions (scripts/gen-atlas-wire-ts.py reads this file and writes
// web/src/app/atlas_wire.gen.ts from it; keep to one field per line):
//   - every field carries its exact wire name in a json tag;
//   - `json:"key"`: the writer always emits the key;
//   - `json:"key,omitempty"`: the writer leaves the key out in some cases (the field is then its
//     zero value here and optional in TypeScript);
//   - Maybe(T): only where a reader must tell "absent" from zero;
//   - a JSON array of strings is []string (join it where it is drawn, not here);
//   - no window state (in-flight flags, per-card drafts): that belongs to the window.
//
// Decoding is lenient about keys and strict about types: a key with no field is skipped, a missing
// key or a null leaves the zero value, a value of the wrong type fails the whole decode.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:reflect"
import "core:strings"
import jg "../jsonguard"

// Decodes one result payload into out^ (reset first). Strings and slices are allocated from
// `allocator`; err is static or allocated from context.temp_allocator.
//
// `allocator` must be a scratch allocator that is freed as a whole (context.temp_allocator, an
// arena that is reset): on an error, whatever was decoded before it is dropped, not freed field by
// field, and the Atlas_Wire_* structs have no destroy proc for a decoded value either. With a
// heap allocator both would leak.
atlas_wire_decode :: proc(data: string, out: ^$T, allocator := context.temp_allocator) -> (ok: bool, err: string) {
	out^ = {}
	// Every payload is an object; json.unmarshal would take a bare null for a zero struct.
	if !strings.has_prefix(strings.trim_left_space(data), "{") do return false, "not a JSON object"
	uerr := jg.unmarshal_string(data, out, .JSON, allocator)
	if uerr == nil do return true, ""
	out^ = {}
	return false, atlas_wire_error_text(uerr)
}

@(private = "file")
atlas_wire_error_text :: proc(uerr: json.Unmarshal_Error) -> string {
	switch e in uerr {
	case json.Unsupported_Type_Error:
		return fmt.tprintf("unexpected JSON %v for %v at offset %d", e.token.kind, e.id, e.token.pos.offset)
	case json.Unmarshal_Data_Error:
		return "invalid JSON"
	case json.Error:
		if e == .Out_Of_Memory || e == .Invalid_Allocator do return "out of memory"
		return "invalid JSON"
	}
	return "invalid JSON"
}

@(private = "file")
atlas_wire_type_ok :: proc(id: typeid, allow_maybe := true) -> bool {
	ti := runtime.type_info_base(type_info_of(id))
	#partial switch info in ti.variant {
	case runtime.Type_Info_String, runtime.Type_Info_Boolean, runtime.Type_Info_Integer, runtime.Type_Info_Float:
		return true
	case runtime.Type_Info_Struct:
		return true
	case runtime.Type_Info_Slice:
		return atlas_wire_type_ok(info.elem.id, allow_maybe = false)
	case runtime.Type_Info_Union:
		return allow_maybe && len(info.variants) == 1 && atlas_wire_type_ok(info.variants[0].id, allow_maybe = false)
	}
	return false
}

// Pure read-only reflection invariant for one Atlas_Wire_* struct type:
// every field carries a unique json tag (`key` or `key,omitempty`) matching its field name
// (`linked_case` -> `"case"`), every Maybe(T) field is omitempty, and every field type is
// in the supported wire subset. Scratch allocates only on context.temp_allocator.
@(private = "package")
atlas_wire_struct_check :: proc(id: typeid) -> bool {
	ti := runtime.type_info_base(type_info_of(id))
	if _, is_struct := ti.variant.(runtime.Type_Info_Struct); !is_struct do return false
	fields := reflect.struct_fields_zipped(id)
	if len(fields) == 0 do return false
	seen := make(map[string]bool, len(fields), context.temp_allocator)
	for f in fields {
		tag := reflect.struct_tag_get(f.tag, "json")
		if tag == "" do return false
		key := tag
		omit := false
		if comma := strings.index_byte(tag, ','); comma >= 0 {
			key = tag[:comma]
			if tag[comma:] != ",omitempty" do return false
			omit = true
		}
		if key == "" do return false
		want := f.name == "linked_case" ? "case" : f.name
		if key != want || seen[key] do return false
		seen[key] = true
		if !atlas_wire_type_ok(f.type.id) do return false
		if _, is_union := runtime.type_info_base(f.type).variant.(runtime.Type_Info_Union); is_union && !omit {
			return false
		}
	}
	return true
}

// Pure read-only structural invariant over a decoded Atlas_Wire_Overview payload.
@(private = "package")
atlas_wire_overview_check :: proc(ov: Atlas_Wire_Overview) -> bool {
	if ov.pending_mods < 0 || ov.pending_rules < 0 || ov.pending_proposals < 0 || ov.draft_skills < 0 do return false
	if ov.total_pending != ov.pending_mods + ov.pending_rules + ov.pending_proposals do return false
	if ov.review_budget.used_24h < 0 || ov.review_budget.daily_limit < 0 || ov.review_budget.sessions_24h < 0 do return false
	if ov.review_budget.remaining != max(0, ov.review_budget.daily_limit - ov.review_budget.used_24h) do return false
	if ov.synthesis_last_ts != 0 || ov.synthesis_eligible_clusters != 0 || ov.synthesis_active do return false
	if ov.paths.curator_report_md != "" do return false
	switch ov.harness_health.kind {
	case "ok", "auth", "failures", "provider":
	case:
		return false
	}
	inv := ov.curator_inventory
	if inv.skills < 0 || inv.agent_skills < 0 || inv.papercuts < 0 || inv.ts < 0 do return false
	if ov.receipts.verified_count != len(ov.receipts.items) do return false
	for r in ov.receipts.items {
		if r.case_id == "" || r.post_uses < 5 || r.verified_ts <= 0 || r.post_hits < 0 || r.baseline_hits < 0 || r.baseline_uses < 0 {
			return false
		}
	}
	for v in ov.verifying {
		if v.case_id == "" || v.applied_ts <= 0 || v.days_left < 0 do return false
	}
	return true
}

// Pure read-only structural invariant over a decoded Atlas_Wire_Proposal_List payload.
@(private = "package")
atlas_wire_proposal_list_check :: proc(pl: Atlas_Wire_Proposal_List) -> bool {
	if pl.count < 0 || pl.count < len(pl.proposals) do return false
	for p in pl.proposals {
		if p.id == "" || p.kind == "" || p.seen_sessions < 1 do return false
		if p.linked_case.case_id != "" && p.case_id != "" && p.linked_case.case_id != p.case_id do return false
		if p.linked_case.unverified_source && p.linked_case.core_stamped do return false
		if p.payload.fix_unverified_source && (p.payload.fix_core_stamped || p.payload.fix_origin_project_id != 0) do return false
	}
	return true
}

// Pure read-only structural invariant over a decoded Atlas_Wire_Cases_List payload.
@(private = "package")
atlas_wire_cases_list_check :: proc(cl: Atlas_Wire_Cases_List) -> bool {
	if cl.count < 0 || cl.total < 0 || cl.muted_count < 0 do return false
	if cl.count != len(cl.cases) || cl.count > cl.total || cl.muted_count > cl.total do return false
	inv := cl.curator_inventory
	if inv.skills < 0 || inv.agent_skills < 0 || inv.papercuts < 0 || inv.ts < 0 do return false
	if cl.receipts.verified_count != len(cl.receipts.items) do return false
	for r in cl.receipts.items {
		if r.case_id == "" || r.post_uses < 5 || r.verified_ts <= 0 || r.post_hits < 0 || r.baseline_hits < 0 || r.baseline_uses < 0 {
			return false
		}
	}
	for v in cl.verifying {
		if v.case_id == "" || v.applied_ts <= 0 || v.days_left < 0 do return false
	}
	for c in cl.cases {
		if c.case_id == "" || c.source_kind == "" || c.status == "" do return false
		if c.severity_tier < ATLAS_CASE_TIER_BREAKAGE || c.severity_tier > ATLAS_CASE_TIER_HYGIENE do return false
		if c.unverified_source && (c.core_stamped || c.origin_project_id != 0) do return false
		if c.muted && (c.severity_tier == ATLAS_CASE_TIER_BREAKAGE || c.mute_auto_lifted) do return false
		if len(c.linked_session_ids) != len(c.linked_session_cwds) do return false
		if len(c.root_session_keys) > ATLAS_CASES_MAX_ROOT_SESSIONS || len(c.evidence_refs) > ATLAS_CASES_MAX_EVIDENCE_REFS do return false
	}
	return true
}

// ---- atlas_overview (Atlas_Overview) ----

Atlas_Wire_Overview :: struct {
	pending_mods:                  int                            `json:"pending_mods"`,
	pending_rules:                 int                            `json:"pending_rules"`,
	pending_proposals:             int                            `json:"pending_proposals"`,
	draft_skills:                  int                            `json:"draft_skills"`,
	total_pending:                 int                            `json:"total_pending"`,
	review_budget:                 Atlas_Wire_Review_Budget       `json:"review_budget"`,
	review_circuit:                Atlas_Wire_Review_Circuit      `json:"review_circuit"`,
	mod_circuit:                   Atlas_Wire_Mod_Circuit         `json:"mod_circuit"`,
	memory:                        Atlas_Wire_Memory_Index        `json:"memory"`,
	north_star:                    Atlas_Wire_Overview_North_Star `json:"north_star"`,
	native_import:                 Atlas_Wire_Native_Import       `json:"native_import"`,
	synthesis_last_ts:             i64                            `json:"synthesis_last_ts"`,           // retired: always 0
	synthesis_eligible_clusters:   int                            `json:"synthesis_eligible_clusters"`, // retired: always 0
	synthesis_active:              bool                           `json:"synthesis_active"`,            // retired: always false
	routing_recommendations_count: int                            `json:"routing_recommendations_count"`,
	routing_top_recommendation:    string                         `json:"routing_top_recommendation"`,
	review_provider_error:         string                         `json:"review_provider_error,omitempty"`,
	weekly_learned:                []Atlas_Wire_Weekly_Learned    `json:"weekly_learned"`,                  // newest first
	auth_paused_model:             string                         `json:"auth_paused_model,omitempty"`,     // only while an auth pause is on
	harness_health:                Atlas_Wire_Harness_Health      `json:"harness_health"`,
	curator_inventory:             Atlas_Wire_Curator_Inventory   `json:"curator_inventory"`,
	receipts:                      Atlas_Wire_Receipts            `json:"receipts"`,
	verifying:                     []Atlas_Wire_Verifying         `json:"verifying"`,                       // soonest deadline first
	paths:                         Atlas_Wire_Overview_Paths      `json:"paths"`,
}

// Harness Health: the background model's pause, for the pinned banner.
Atlas_Wire_Harness_Health :: struct {
	paused:               bool   `json:"paused"`,
	model:                string `json:"model"`,
	auth_paused_model:    string `json:"auth_paused_model"`,
	kind:                 string `json:"kind"`,                 // "ok" | "auth" | "failures" | "provider"
	reason:               string `json:"reason"`,
	consecutive_failures: int    `json:"consecutive_failures"`,
	since_ts:             i64    `json:"since_ts"`,             // 0 when not paused
}

// Live skill and papercut counts from the weekly curator sweep.
Atlas_Wire_Curator_Inventory :: struct {
	skills:       int `json:"skills"`,
	agent_skills: int `json:"agent_skills"`,
	papercuts:    int `json:"papercuts"`,
	ts:           i64 `json:"ts"`,           // the sweep that counted them; 0 before the first
}

// Verified fixes in the last window_days: only measured wins (post_uses >= 5).
Atlas_Wire_Receipts :: struct {
	window_days:    int                  `json:"window_days"`,
	verified_count: int                  `json:"verified_count"`,
	items:          []Atlas_Wire_Receipt `json:"items"`,          // newest first
}

Atlas_Wire_Receipt :: struct {
	case_id:       string `json:"case_id"`,
	title:         string `json:"title"`,
	counter_query: string `json:"counter_query"`,
	baseline_hits: int    `json:"baseline_hits"`,
	baseline_uses: int    `json:"baseline_uses"`,
	post_hits:     int    `json:"post_hits"`,
	post_uses:     int    `json:"post_uses"`,
	verified_ts:   i64    `json:"verified_ts"`,
	summary:       string `json:"summary"`,
}

// A fix being verified, for the honest empty state.
Atlas_Wire_Verifying :: struct {
	case_id:        string `json:"case_id"`,
	title:          string `json:"title"`,
	applied_ts:     i64    `json:"applied_ts"`,
	days_left:      int    `json:"days_left"`,      // to the verdict deadline (hygiene: day 7; others: day 14)
	awaiting_sweep: bool   `json:"awaiting_sweep"`, // past the deadline, waiting for the next weekly pass
}

Atlas_Wire_Review_Budget :: struct {
	used_24h:     int `json:"used_24h"`,
	daily_limit:  int `json:"daily_limit"`,
	remaining:    int `json:"remaining"`,
	sessions_24h: int `json:"sessions_24h"`,
}

Atlas_Wire_Review_Circuit :: struct {
	tripped:              bool   `json:"tripped"`,
	undo_rate:            f64    `json:"undo_rate"`,
	total_agent_changes:  int    `json:"total_agent_changes"`,
	reverted_changes:     int    `json:"reverted_changes"`,
	dismiss_tripped:      bool   `json:"dismiss_tripped"`,
	dismiss_decided_7d:   int    `json:"dismiss_decided_7d"`,
	dismiss_dismissed_7d: int    `json:"dismiss_dismissed_7d"`,
	dismiss_rate_pct:     f64    `json:"dismiss_rate_pct"`,     // 0..100
	reason:               string `json:"reason,omitempty"`,
}

Atlas_Wire_Mod_Circuit :: struct {
	tripped:          bool `json:"tripped"`,
	undo_rate:        f64  `json:"undo_rate"`,
	total_changes:    int  `json:"total_changes"`,
	reverted_changes: int  `json:"reverted_changes"`,
}

Atlas_Wire_Memory_Index :: struct {
	indexing: bool `json:"indexing"`,
	docs:     int  `json:"docs"`,
	chunks:   int  `json:"chunks"`,
	db_bytes: i64  `json:"db_bytes"`,
}

Atlas_Wire_Overview_North_Star :: struct {
	sessions_7d:               int `json:"sessions_7d"`,
	err_streak_pct_7d:         f64 `json:"err_streak_pct_7d"`,
	retry_streak_pct_7d:       f64 `json:"retry_streak_pct_7d"`,
	interrupts_per_session_7d: f64 `json:"interrupts_per_session_7d"`,
	recall_hits_7d:            int `json:"recall_hits_7d"`,
	recall_decay_candidates:   int `json:"recall_decay_candidates"`,
}

// Also curator_report's "native_import".
Atlas_Wire_Native_Import :: struct {
	scanned_ts:      i64  `json:"scanned_ts"`,
	claude_files:    int  `json:"claude_files"`,
	codex_files:     int  `json:"codex_files"`,
	total_items:     int  `json:"total_items"`,
	new_items:       int  `json:"new_items"`,
	already_covered: int  `json:"already_covered"`,
	skipped_unsafe:  int  `json:"skipped_unsafe"`,
	scan_paused:     bool `json:"scan_paused,omitempty"`, // curator_report only
}

Atlas_Wire_Weekly_Learned :: struct {
	id:        string `json:"id"`,
	text:      string `json:"text"`,
	why:       string `json:"why"`,
	kind:      string `json:"kind"`,
	project:   string `json:"project"`,
	ts:        i64    `json:"ts"`,
	change_id: u64    `json:"change_id"`, // 0: no ledger change to undo
}

// Each is "" when the file or folder does not exist.
Atlas_Wire_Overview_Paths :: struct {
	user_md:           string `json:"user_md"`,
	memory_md:         string `json:"memory_md"`,
	forgotten_md:      string `json:"forgotten_md"`,
	review_prompt_md:  string `json:"review_prompt_md"`,
	curator_report_md: string `json:"curator_report_md"`, // retired: always "" (no report file)
	mods_dir:          string `json:"mods_dir"`,
}

// ---- proposal_list (Proposal_List) ----

Atlas_Wire_Proposal_List :: struct {
	count:     int                   `json:"count"`,     // all pending, not only the ones listed
	proposals: []Atlas_Wire_Proposal `json:"proposals"`, // newest first
}

// One pending proposal. The fields after target_locked depend on kind.
Atlas_Wire_Proposal :: struct {
	id:                    string   `json:"id"`,
	kind:                  string   `json:"kind"`,                            // memory, skill, policy, customization, subagent_profile; v2: skill_patch, rule_proposal, triggered_lesson, hygiene_cleanup, agents_md_promo, fix_brief
	case_id:               string   `json:"case_id,omitempty"`,               // the Atlas Case it came from
	signature:             string   `json:"signature"`,
	scope_key:             string   `json:"scope_key"`,
	scope_projects:        string   `json:"scope_projects"`,                  // comma-separated, as stored
	scope_harnesses:       string   `json:"scope_harnesses"`,                 // comma-separated, as stored
	scope_models:          string   `json:"scope_models"`,                    // comma-separated, as stored
	session_id:            string   `json:"session_id"`,
	summary:               string   `json:"summary"`,
	why:                   string   `json:"why"`,
	suggested_scope:       string   `json:"suggested_scope"`,
	seen_sessions:         int      `json:"seen_sessions"`,                   // at least 1
	is_pattern:            bool     `json:"is_pattern,omitempty"`,
	cluster_sig:           string   `json:"cluster_sig,omitempty"`,
	similar_to:            string   `json:"similar_to"`,
	conflict_note:         string   `json:"conflict_note"`,
	delivery:              string   `json:"delivery"`,
	target_file:           string   `json:"target_file"`,
	preview:               string   `json:"preview"`,
	capacity_note:         string   `json:"capacity_note"`,
	loaded_target_file:    string   `json:"loaded_target_file,omitempty"`,
	loaded_capacity_note:  string   `json:"loaded_capacity_note,omitempty"`,
	loaded_preview:        string   `json:"loaded_preview,omitempty"`,
	target_locked:         bool     `json:"target_locked"`,
	// kind "memory"
	mem_text:              string   `json:"mem_text,omitempty"`,
	mem_kind:              string   `json:"mem_kind,omitempty"`,
	mem_target:            string   `json:"mem_target,omitempty"`,
	mem_refs:              string   `json:"mem_refs,omitempty"`,
	supersedes_id:         string   `json:"supersedes_id,omitempty"`,
	// kind "skill"; from skill_op on only for a patch (skill_op != "")
	skill_name:            string   `json:"skill_name,omitempty"`,
	skill_description:     string   `json:"skill_description,omitempty"`,
	skill_body:            string   `json:"skill_body,omitempty"`,            // left out of a brief list
	skill_evidence:        string   `json:"skill_evidence,omitempty"`,
	skill_op:              string   `json:"skill_op,omitempty"`,
	skill_patch_text:      string   `json:"skill_patch_text,omitempty"`,
	skill_base_version:    int      `json:"skill_base_version,omitempty"`,
	skill_base_hash:       string   `json:"skill_base_hash,omitempty"`,
	current_body_hash:     string   `json:"current_body_hash,omitempty"`,
	patch_review:          string   `json:"patch_review,omitempty"`,          // echo with base_hash to approve a Case-linked patch
	patch_receipt:         string   `json:"patch_receipt,omitempty"`,         // saved change number: finish receipt only, never write
	stale:                 bool     `json:"stale,omitempty"`,                 // also kind "subagent_profile"
	skill_locked:          bool     `json:"skill_locked,omitempty"`,
	skill_created_by:      string   `json:"skill_created_by,omitempty"`,
	patch_diff:            []string `json:"patch_diff,omitempty"`,
	patch_error:           string   `json:"patch_error,omitempty"`,
	// kind "policy"
	policy_kind:           string   `json:"policy_kind,omitempty"`,
	policy_rule:           string   `json:"policy_rule,omitempty"`,
	policy_threshold:      int      `json:"policy_threshold,omitempty"`,
	check_total_sessions:  int      `json:"check_total_sessions,omitempty"`,
	check_would_fire:      int      `json:"check_would_fire,omitempty"`,
	check_enough_data:     bool     `json:"check_enough_data,omitempty"`,
	policy_shadow_mode:    bool     `json:"policy_shadow_mode,omitempty"`,
	policy_shadow_days:    int      `json:"policy_shadow_days,omitempty"`,
	check_summary:         string   `json:"check_summary,omitempty"`,
	// kind "customization"
	custom_cmd_type:       string   `json:"custom_cmd_type,omitempty"`,
	// kind "subagent_profile"
	profile_slug:          string   `json:"profile_slug,omitempty"`,
	profile_op:            string   `json:"profile_op,omitempty"`,
	profile_text:          string   `json:"profile_text,omitempty"`,          // left out of a brief list
	profile_expected_hash: string   `json:"profile_expected_hash,omitempty"`,
	profile_model:         string   `json:"profile_model,omitempty"`,
	profile_thinking:      string   `json:"profile_thinking,omitempty"`,
	// the v2 kinds (and a stored payload of a kind this core does not know)
	payload:               Atlas_Wire_Proposal_Payload `json:"payload,omitempty"`,
	linked_case:           Atlas_Wire_Proposal_Case    `json:"case,omitempty"`, // only while case_id names a Case
	created_ts:            i64      `json:"created_ts"`,
}

// A v2 proposal's payload: the fields of its kind only.
Atlas_Wire_Proposal_Payload :: struct {
	// kind "skill_patch"
	skill_name:            string   `json:"skill_name,omitempty"`,
	skill_op:              string   `json:"skill_op,omitempty"`,
	skill_patch_text:      string   `json:"skill_patch_text,omitempty"`,
	skill_base_version:    int      `json:"skill_base_version,omitempty"`,
	skill_base_hash:       string   `json:"skill_base_hash,omitempty"`,
	// kind "rule_proposal"
	rule_text:             string   `json:"rule_text,omitempty"`,
	rule_target:           string   `json:"rule_target,omitempty"`,           // e.g. "global:AGENTS.md", "project:AGENTS.md"
	rule_id:               string   `json:"rule_id,omitempty"`,
	rule_project_root:     string   `json:"rule_project_root,omitempty"`,
	rule_safety_loosening: bool     `json:"rule_safety_loosening,omitempty"`,
	// kind "triggered_lesson"
	trigger_kind:          string   `json:"trigger_kind,omitempty"`,          // err_sig, op_class, path_glob
	trigger_key:           string   `json:"trigger_key,omitempty"`,
	mem_text:              string   `json:"mem_text,omitempty"`,
	mem_kind:              string   `json:"mem_kind,omitempty"`,
	mem_refs:              string   `json:"mem_refs,omitempty"`,              // comma-separated
	project_tag:           string   `json:"project_tag,omitempty"`,
	// kind "hygiene_cleanup" (a capped card says "N of M" in its summary)
	cleanup_op:            string   `json:"cleanup_op,omitempty"`,            // dedup_merge, archive_stale, migrate_recall
	cleanup_targets:       []string `json:"cleanup_targets,omitempty"`,
	cleanup_replacement:   string   `json:"cleanup_replacement,omitempty"`,
	cleanup_preview:       string   `json:"cleanup_preview,omitempty"`,
	cleanup_items:         []string `json:"cleanup_items,omitempty"`,         // "<action>:<id>:<version>:<arg>", one per item
	// kind "agents_md_promo"
	promo_project_root:    string   `json:"promo_project_root,omitempty"`,
	promo_expected_digest: string   `json:"promo_expected_digest,omitempty"`,
	promo_diff_preview:    string   `json:"promo_diff_preview,omitempty"`,
	promo_mem_ids:         []string `json:"promo_mem_ids,omitempty"`,
	// kind "fix_brief"
	fix_target_kind:       string   `json:"fix_target_kind,omitempty"`,
	fix_target_name:       string   `json:"fix_target_name,omitempty"`,
	fix_origin_project_id: u64      `json:"fix_origin_project_id,omitempty"`, // 0 unless core-stamped
	fix_core_stamped:      bool     `json:"fix_core_stamped,omitempty"`,
	fix_unverified_source: bool     `json:"fix_unverified_source,omitempty"`,
	fix_cause:             string   `json:"fix_cause,omitempty"`,
	fix_evidence_refs:     []string `json:"fix_evidence_refs,omitempty"`,
	fix_suggested_data:    string   `json:"fix_suggested_data,omitempty"`,
}

// The Case behind a proposal, for its Inbox card.
Atlas_Wire_Proposal_Case :: struct {
	case_id:                string   `json:"case_id"`,
	links_proposal:         bool     `json:"links_proposal,omitempty"`, // this Case currently links to this proposal
	status:                 string   `json:"status"`,
	title:                  string   `json:"title"`,
	severity_tier:          int      `json:"severity_tier"`,
	friction_minutes:       f64      `json:"friction_minutes"`,
	distinct_root_sessions: int      `json:"distinct_root_sessions"`,
	distinct_projects:      int      `json:"distinct_projects"`,
	evidence_refs:          []string `json:"evidence_refs"`,          // sess_<16hex>[#turn]
	target_kind:            string   `json:"target_kind"`,
	target_name:            string   `json:"target_name"`,
	core_stamped:           bool     `json:"core_stamped"`,
	unverified_source:      bool     `json:"unverified_source"`,
	counter_query:          string   `json:"counter_query"`,
	baseline_hits:          int      `json:"baseline_hits"`,
	baseline_uses:          int      `json:"baseline_uses"`,
	baseline_rate:          f64      `json:"baseline_rate"`,
	watching:               string   `json:"watching"`,               // "<counter> (baseline: ...)"; "" without a counter
}

// ---- proposal_approve (Proposal_Approve) ----

// An approved card. A fix_brief's has no change id anywhere (nothing was changed: no undo); a
// rule_proposal held for review in Project Rules answers with Atlas_Wire_Rule_Propose instead.
Atlas_Wire_Proposal_Approve :: struct {
	approved:        bool   `json:"approved"`,          // always true
	id:              string `json:"id"`,
	kind:            string `json:"kind"`,
	case_id:         string `json:"case_id,omitempty"`, // the Atlas Case it came from
	scope_projects:  string `json:"scope_projects"`,
	scope_harnesses: string `json:"scope_harnesses"`,
	scope_models:    string `json:"scope_models"`,
	detail:          string `json:"detail"`,            // the apply's own reply as text (JSON for most kinds; hygiene_cleanup: Atlas_Wire_Hygiene_Cleanup_Result)
	warning:         string `json:"warning,omitempty"`, // applied, but Case or Inbox bookkeeping failed
}

// A hygiene_cleanup card's apply (Atlas_Wire_Proposal_Approve.detail).
Atlas_Wire_Hygiene_Cleanup_Result :: struct {
	applied:          bool     `json:"applied"`,                   // false: every item was skipped (nothing to undo)
	op:               string   `json:"op"`,                        // dedup_merge, archive_stale, migrate_recall
	archived:         int      `json:"archived"`,
	already_archived: int      `json:"already_archived"`,
	change_id:        u64      `json:"change_id,omitempty"`,       // its undo; only when applied
	skipped:          []string `json:"skipped"`,                   // one line per skipped item, and why
	skills_archived:  int      `json:"skills_archived,omitempty"`, // archive_stale only
	promoted:         int      `json:"promoted,omitempty"`,        // migrate_recall only
	promote_undo:     string   `json:"promote_undo,omitempty"`,    // migrate_recall, when it promoted
}

// rule_propose's reply; also proposal_approve's for a rule_proposal held for review in Project Rules
// (it loosens a safety rule, or the Safety Dial holds it): applied false, nothing changed yet.
Atlas_Wire_Rule_Propose :: struct {
	proposal_id:      string `json:"proposal_id"`,
	status:           string `json:"status"`,            // pending, applied, rejected
	rel_key:          string `json:"rel_key"`,
	safety_loosening: bool   `json:"safety_loosening"`,
	line_delta:       int    `json:"line_delta"`,
	applied:          bool   `json:"applied"`,
	change_id:        u64    `json:"change_id"`,         // 0 unless applied
	rule_id:          string `json:"rule_id,omitempty"`,
}

// ---- policy_list (Policy_List), policy_check (Policy_Check), policy_suggest (Policy_Suggest) ----

Atlas_Wire_Policy_List :: struct {
	count:    int                 `json:"count"`,
	policies: []Atlas_Wire_Policy `json:"policies"`,
}

Atlas_Wire_Policy :: struct {
	id:                       string `json:"id"`,
	kind:                     string `json:"kind"`,
	rule:                     string `json:"rule,omitempty"`,
	enabled:                  bool   `json:"enabled"`,
	threshold:                int    `json:"threshold"`,
	max_triggers_per_session: int    `json:"max_triggers_per_session"`,
	scope_projects:           string `json:"scope_projects"`,           // comma-separated, as stored
	scope_harnesses:          string `json:"scope_harnesses"`,          // comma-separated, as stored
	scope_models:             string `json:"scope_models"`,             // comma-separated, as stored
	shadow_mode:              bool   `json:"shadow_mode"`,
	shadow_until_ts:          i64    `json:"shadow_until_ts"`,
	why:                      string `json:"why"`,
	created_by:               string `json:"created_by"`,
	created_ts:               i64    `json:"created_ts"`,
	updated_ts:               i64    `json:"updated_ts"`,
	nudge_text:               string `json:"nudge_text"`,
	shadow_active:            bool   `json:"shadow_active"`,
	shadow_hits_7d:           int    `json:"shadow_hits_7d"`,
	shadow_summary:           string `json:"shadow_summary"`,
}

Atlas_Wire_Policy_Check :: struct {
	total_sessions: int    `json:"total_sessions"`,
	would_fire:     int    `json:"would_fire"`,
	clean_sessions: int    `json:"clean_sessions"`,
	enough_data:    bool   `json:"enough_data"`,
	summary_text:   string `json:"summary_text"`,
}

Atlas_Wire_Policy_Suggest :: struct {
	checked_clusters: int `json:"checked_clusters"`,
	staged:           int `json:"staged"`,
	already_pending:  int `json:"already_pending"`,
	skipped_rejected: int `json:"skipped_rejected"`,
	skipped_covered:  int `json:"skipped_covered"`,
}

// ---- rejection_list (Rejection_List) ----

Atlas_Wire_Rejection_List :: struct {
	count:   int                    `json:"count"`,
	entries: []Atlas_Wire_Rejection `json:"entries"`, // newest first
}

Atlas_Wire_Rejection :: struct {
	id:             string `json:"id"`,
	signature:      string `json:"signature"`,
	target_surface: string `json:"target_surface"`,
	scope_key:      string `json:"scope_key"`,
	summary:        string `json:"summary"`,
	reason:         string `json:"reason"`,
	created_ts:     i64    `json:"created_ts"`,
}

// ---- memory_search (Memory_Search), memory_open (Memory_Open) ----

Atlas_Wire_Memory_Search :: struct {
	total:    int                     `json:"total"`,
	fenced:   bool                    `json:"fenced"`,
	indexing: bool                    `json:"indexing,omitempty"`,
	partial:  bool                    `json:"partial,omitempty"`,
	note:     string                  `json:"note"`,
	hits:     []Atlas_Wire_Memory_Hit `json:"hits"`,
}

Atlas_Wire_Memory_Hit :: struct {
	id:                 string `json:"id"`,
	session_id:         string `json:"session_id,omitempty"`,
	kind:               string `json:"kind"`,                 // transcript, memory, skill
	harness:            string `json:"harness,omitempty"`,
	role:               string `json:"role,omitempty"`,
	score:              f64    `json:"score"`,
	date:               string `json:"date"`,
	project:            string `json:"project,omitempty"`,
	account:            string `json:"account,omitempty"`,
	title:              string `json:"title,omitempty"`,
	excerpt:            string `json:"excerpt"`,
	line_or_turn_start: int    `json:"line_or_turn_start"`,
	line_or_turn_end:   int    `json:"line_or_turn_end"`,
}

Atlas_Wire_Memory_Open :: struct {
	id:                 string `json:"id"`,
	kind:               string `json:"kind"`,
	harness:            string `json:"harness,omitempty"`,
	date:               string `json:"date"`,
	project:            string `json:"project,omitempty"`,
	account:            string `json:"account,omitempty"`,
	title:              string `json:"title,omitempty"`,
	line_or_turn_start: int    `json:"line_or_turn_start"`,
	line_or_turn_end:   int    `json:"line_or_turn_end"`,
	fenced:             bool   `json:"fenced"`,
	note:               string `json:"note"`,
	content:            string `json:"content"`,            // inside the memory fence markers
}

// ---- memory_list (Memory_List), memory_curate (Memory_Curate) ----

Atlas_Wire_Memory_List :: struct {
	items:        []Atlas_Wire_Memory_Item     `json:"items"`,
	total:        int                          `json:"total"`,
	has_more:     bool                         `json:"has_more"`,
	stale_cursor: bool                         `json:"stale_cursor"`,
	next_cursor:  string                       `json:"next_cursor"`,  // "" on the last page
	capacities:   Atlas_Wire_Memory_Capacities `json:"capacities"`,
}

Atlas_Wire_Memory_Item :: struct {
	id:         string   `json:"id"`,
	version:    int      `json:"version"`,
	tier:       string   `json:"tier"`,           // loaded, recall
	kind:       string   `json:"kind"`,
	source:     string   `json:"source"`,
	project:    string   `json:"project"`,
	refs:       []string `json:"refs,omitempty"`,
	locked:     bool     `json:"locked"`,
	archived:   bool     `json:"archived"`,
	date:       string   `json:"date"`,
	file:       string   `json:"file"`,           // relative to the notes root
	line:       int      `json:"line"`,
	line_chars: int      `json:"line_chars"`,
	preview:    string   `json:"preview"`,
	text:       string   `json:"text"`,
}

Atlas_Wire_Memory_Capacities :: struct {
	user_used:   int `json:"user_used"`,
	user_cap:    int `json:"user_cap"`,
	memory_used: int `json:"memory_used"`,
	memory_cap:  int `json:"memory_cap"`,
}

// The data of a failed memory_curate that did not fit (code "capacity"); Result.ok is false.
Atlas_Wire_Memory_Capacity_Error :: struct {
	code:    string `json:"code"`,
	cur:     int    `json:"cur"`,
	next:    int    `json:"next"`,
	cap:     int    `json:"cap"`,
	over_by: int    `json:"over_by"`,
}

// ---- ledger_list (Ledger_List), ledger_check (Ledger_Check) ----

Atlas_Wire_Ledger_List :: struct {
	rejected:       bool                       `json:"rejected"`,
	recovered_from: string                     `json:"recovered_from,omitempty"`,
	reject_reason:  string                     `json:"reject_reason,omitempty"`,
	entries:        []Atlas_Wire_Ledger_Entry  `json:"entries"`,
	changes:        []Atlas_Wire_Ledger_Change `json:"changes"`,                  // newest first
}

Atlas_Wire_Ledger_Entry :: struct {
	id:                 string `json:"id"`,
	kind:               string `json:"kind"`,                         // mod, skill, memory, prompt, policy
	path:               string `json:"path"`,
	hash:               string `json:"hash"`,
	status:             string `json:"status"`,
	who:                string `json:"who"`,
	why:                string `json:"why"`,
	diff_summary:       string `json:"diff_summary"`,
	prev_hash:          string `json:"prev_hash"`,
	prev_snapshot_path: string `json:"prev_snapshot_path,omitempty"`, // local callers only
	ts:                 i64    `json:"ts"`,
	change_id:          u64    `json:"change_id"`,
}

Atlas_Wire_Ledger_Change :: struct {
	change_id:        u64    `json:"change_id"`,
	entry_id:         string `json:"entry_id"`,
	kind:             string `json:"kind"`,
	action:           string `json:"action"`,
	who:              string `json:"who"`,
	why:              string `json:"why"`,
	diff_summary:     string `json:"diff_summary"`,
	ts:               i64    `json:"ts"`,
	undoable:         bool   `json:"undoable"`,
	linked_change_id: u64    `json:"linked_change_id,omitempty"`,
}

Atlas_Wire_Ledger_Check :: struct {
	ok:          bool                    `json:"ok"`,
	checked:     int                     `json:"checked"`,
	clean:       int                     `json:"clean"`,
	out_of_band: []Atlas_Wire_Ledger_Oob `json:"out_of_band"`,
}

Atlas_Wire_Ledger_Oob :: struct {
	id:            string `json:"id"`,
	kind:          string `json:"kind"`,
	expected_hash: string `json:"expected_hash"`,
	actual_hash:   string `json:"actual_hash"`,
	missing:       bool   `json:"missing"`,
}

// ---- mod_list (Mod_List) ----

Atlas_Wire_Mod_List :: struct {
	enabled: bool             `json:"enabled"`,
	paused:  bool             `json:"paused"`,
	dial:    string           `json:"dial"`,
	mods:    []Atlas_Wire_Mod `json:"mods"`,    // sorted by id
}

Atlas_Wire_Mod :: struct {
	id:                string                  `json:"id"`,
	name:              string                  `json:"name"`,
	version:           string                  `json:"version"`,
	description:       string                  `json:"description"`,
	created_by:        string                  `json:"created_by"`,
	claim:             string                  `json:"claim"`,
	metric:            string                  `json:"metric"`,
	status:            string                  `json:"status"`,
	hold:              string                  `json:"hold"`,
	hash:              string                  `json:"hash"`,
	caps:              []string                `json:"caps"`,              // approved capabilities
	pending_caps:      []string                `json:"pending_caps"`,      // the candidate's capabilities
	errors:            int                     `json:"errors"`,
	use_count:         int                     `json:"use_count"`,
	error_count_total: int                     `json:"error_count_total"`,
	total_ms:          i64                     `json:"total_ms"`,
	last_used_ts:      i64                     `json:"last_used_ts"`,
	first_seen_ts:     i64                     `json:"first_seen_ts"`,
	baseline_metric:   f64                     `json:"baseline_metric"`,
	current_metric:    f64                     `json:"current_metric"`,
	archived:          bool                    `json:"archived"`,
	last_error:        string                  `json:"last_error"`,
	host_mode:         string                  `json:"host_mode"`,
	actions:           []Atlas_Wire_Mod_Action `json:"actions"`,
}

Atlas_Wire_Mod_Action :: struct {
	action_id: string `json:"action_id"`,
	title:     string `json:"title"`,
	subtitle:  string `json:"subtitle"`,
}

// ---- instructions_get (Instructions_Get), instructions_adopt preview (Instructions_Adopt) ----

Atlas_Wire_Instructions :: struct {
	global:    Atlas_Wire_Instructions_Global    `json:"global"`,
	harnesses: Atlas_Wire_Instructions_Harnesses `json:"harnesses"`,
	agy:       Atlas_Wire_Instructions_Agy       `json:"agy"`,
}

Atlas_Wire_Instructions_Global :: struct {
	path:             string `json:"path"`,
	exists:           bool   `json:"exists"`,
	text:             string `json:"text"`,
	bytes:            int    `json:"bytes"`,
	lines:            int    `json:"lines"`,
	hash:             string `json:"hash"`,
	estimated_tokens: int    `json:"estimated_tokens"`,
}

// Keyed by harness.
Atlas_Wire_Instructions_Harnesses :: struct {
	pi:      Atlas_Wire_Harness_Instructions `json:"pi"`,
	claude:  Atlas_Wire_Harness_Instructions `json:"claude"`,
	codex:   Atlas_Wire_Harness_Instructions `json:"codex"`,
	agy:     Atlas_Wire_Harness_Instructions `json:"agy"`,
	copilot: Atlas_Wire_Harness_Instructions `json:"copilot"`,
}

Atlas_Wire_Harness_Instructions :: struct {
	mode:              string                               `json:"mode"`,              // inherit, append, replace
	override_path:     string                               `json:"override_path"`,
	override_exists:   bool                                 `json:"override_exists"`,
	override_text:     string                               `json:"override_text"`,
	override_hash:     string                               `json:"override_hash"`,
	effective_text:    string                               `json:"effective_text"`,
	effective_bytes:   int                                  `json:"effective_bytes"`,
	estimated_tokens:  int                                  `json:"estimated_tokens"`,
	truncated:         bool                                 `json:"truncated"`,
	hook_cap_warning:  bool                                 `json:"hook_cap_warning"`,
	duplicate_warning: bool                                 `json:"duplicate_warning"`,
	native_files:      []Atlas_Wire_Native_Instruction_File `json:"native_files"`,
}

Atlas_Wire_Native_Instruction_File :: struct {
	harness:              string   `json:"harness"`,
	account:              string   `json:"account"`,
	source_path:          string   `json:"source_path"`,
	filename:             string   `json:"filename"`,
	bytes:                int      `json:"bytes"`,
	digest:               string   `json:"digest"`,
	has_symlink_ancestor: bool     `json:"has_symlink_ancestor"`,
	can_archive:          bool     `json:"can_archive"`,
	read_only:            bool     `json:"read_only"`,
	linked_paths:         []string `json:"linked_paths"`,
}

Atlas_Wire_Instructions_Agy :: struct {
	read_only:    bool                                 `json:"read_only"`,
	note:         string                               `json:"note"`,
	native_files: []Atlas_Wire_Native_Instruction_File `json:"native_files"`,
}

// instructions_adopt with no expected_digest: what adopting would do.
Atlas_Wire_Instructions_Adopt_Preview :: struct {
	dry_run:              bool   `json:"dry_run"`,              // true
	source_path:          string `json:"source_path"`,
	target:               string `json:"target"`,
	dest_path:            string `json:"dest_path"`,
	harness:              string `json:"harness"`,
	account:              string `json:"account"`,
	digest:               string `json:"digest"`,
	bytes:                int    `json:"bytes"`,
	conflict:             bool   `json:"conflict"`,
	has_symlink_ancestor: bool   `json:"has_symlink_ancestor"`,
	can_archive:          bool   `json:"can_archive"`,
}

// ---- subagent_profiles_get (Subagent_Profiles_Get) ----

Atlas_Wire_Subagent_Profiles :: struct {
	agents_dir:   string                            `json:"agents_dir"`,
	profiles:     []Atlas_Wire_Subagent_Profile     `json:"profiles"`,
	archived:     []Atlas_Wire_Subagent_Profile     `json:"archived,omitempty"`, // custom profiles in agents/.archived/ (subagent_profile_archive), each with archived_ts
	custom_files: []Atlas_Wire_Subagent_Custom_File `json:"custom_files"`,
	templates:    []Atlas_Wire_Subagent_Template    `json:"templates"`,
}

Atlas_Wire_Subagent_Profile :: struct {
	role:             string                       `json:"role"`,
	slug:             string                       `json:"slug"`,
	is_builtin:       bool                         `json:"is_builtin"`,
	scope_kind:       string                       `json:"scope_kind"`,       // global, project
	project_path:     string                       `json:"project_path"`,
	title:            string                       `json:"title"`,
	description:      string                       `json:"description"`,
	read_only:        bool                         `json:"read_only"`,
	mode:             string                       `json:"mode"`,
	model:            string                       `json:"model"`,
	thinking:         string                       `json:"thinking"`,
	fallback_models:  []string                     `json:"fallback_models"`,
	cross_provider:   bool                         `json:"cross_provider"`,
	tools:            []string                     `json:"tools"`,
	exclude_tools:    []string                     `json:"exclude_tools"`,
	skills:           []string                     `json:"skills"`,
	mcp_servers:      []string                     `json:"mcp_servers"`,
	harnesses:        []string                     `json:"harnesses"`,
	projects:         []string                     `json:"projects"`,
	async:            bool                         `json:"async"`,
	timeout_ms:       int                          `json:"timeout_ms"`,
	path:             string                       `json:"path"`,
	exists:           bool                         `json:"exists"`,
	customized:       bool                         `json:"customized"`,
	text:             string                       `json:"text"`,
	default_text:     string                       `json:"default_text"`,
	hash:             string                       `json:"hash"`,
	bytes:            int                          `json:"bytes"`,
	lines:            int                          `json:"lines"`,
	estimated_tokens: int                          `json:"estimated_tokens"`,
	shadowed_by:      []Atlas_Wire_Subagent_Shadow `json:"shadowed_by"`,
	archived_ts:      i64                          `json:"archived_ts,omitempty"`, // in archived only: when it was archived (the file's mtime, unix seconds)
}

Atlas_Wire_Subagent_Shadow :: struct {
	harness:        string `json:"harness"`,
	account:        string `json:"account"`,
	source_path:    string `json:"source_path"`,
	scope_kind:     string `json:"scope_kind"`,
	pi_native_wins: bool   `json:"pi_native_wins"`,
	reason:         string `json:"reason"`,
}

Atlas_Wire_Subagent_Custom_File :: struct {
	harness:             string                       `json:"harness"`,
	name:                string                       `json:"name"`,
	path:                string                       `json:"path"`,
	scope_kind:          string                       `json:"scope_kind"`,
	project_path:        string                       `json:"project_path"`,
	account:             string                       `json:"account"`,
	format:              string                       `json:"format"`,
	can_archive:         bool                         `json:"can_archive"`,
	already_in_deckhand: bool                         `json:"already_in_deckhand"`,
	shadows:             []Atlas_Wire_Subagent_Shadow `json:"shadows"`,
	bytes:               int                          `json:"bytes"`,
	lines:               int                          `json:"lines"`,
	estimated_tokens:    int                          `json:"estimated_tokens"`,
}

Atlas_Wire_Subagent_Template :: struct {
	id:             string   `json:"id"`,
	title:          string   `json:"title"`,
	description:    string   `json:"description"`,
	mode:           string   `json:"mode"`,
	thinking:       string   `json:"thinking"`,
	cross_provider: bool     `json:"cross_provider"`,
	tools:          []string `json:"tools"`,
	skills:         []string `json:"skills"`,
	mcp_servers:    []string `json:"mcp_servers"`,
}

// ---- skills_inventory (Skills_Inventory) ----

Atlas_Wire_Skills_Inventory :: struct {
	// the first four only for a caller bound to a session (a project tab)
	scope:           string                      `json:"scope,omitempty"`,   // "session"
	project:         string                      `json:"project,omitempty"`,
	harness:         string                      `json:"harness,omitempty"`,
	via:             string                      `json:"via,omitempty"`,
	deckhand_skills: []Atlas_Wire_Deckhand_Skill `json:"deckhand_skills"`,
	native_skills:   []Atlas_Wire_Native_Skill   `json:"native_skills"`,
}

Atlas_Wire_Deckhand_Skill :: struct {
	name:                 string                    `json:"name"`,
	description:          string                    `json:"description"`,
	status:               string                    `json:"status"`,
	created_by:           string                    `json:"created_by"`,
	version:              int                       `json:"version"`,
	usage_count:          int                       `json:"usage_count"`,
	last_used_ts:         i64                       `json:"last_used_ts"`,
	locked:               bool                      `json:"locked"`,
	pinned:               bool                      `json:"pinned"`,
	allow_atlas_patches:  bool                      `json:"allow_atlas_patches"`,
	evidence:             string                    `json:"evidence"`,
	matches_project:      bool                      `json:"matches_project,omitempty"`,      // only when a project is known
	scope_harnesses:      []string                  `json:"scope_harnesses"`,
	scope_projects:       []string                  `json:"scope_projects"`,
	scope_projects_other: int                       `json:"scope_projects_other,omitempty"`, // projects withheld from a session caller
	scope_models:         []string                  `json:"scope_models"`,
	scope_invalid:        bool                      `json:"scope_invalid"`,
	path:                 string                    `json:"path"`,
	assets:               Atlas_Wire_Skill_Assets   `json:"assets"`,
	shadowed_by:          []Atlas_Wire_Skill_Shadow `json:"shadowed_by"`,
}

Atlas_Wire_Skill_Assets :: struct {
	file_count:  int  `json:"file_count"`,
	total_bytes: i64  `json:"total_bytes"`,
	has_assets:  bool `json:"has_assets"`,
	trusted:     bool `json:"trusted"`,
	dirty:       bool `json:"dirty"`,
}

Atlas_Wire_Skill_Shadow :: struct {
	harness:        string `json:"harness"`,
	account:        string `json:"account"`,
	source_path:    string `json:"source_path"`,
	pi_native_wins: bool   `json:"pi_native_wins"`,
}

Atlas_Wire_Native_Skill :: struct {
	name:                 string   `json:"name"`,
	description:          string   `json:"description"`,
	harness:              string   `json:"harness"`,
	also_codex:           bool     `json:"also_codex"`,
	account:              string   `json:"account"`,
	source_path:          string   `json:"source_path"`,
	is_symlink:           bool     `json:"is_symlink"`,
	has_symlink_ancestor: bool     `json:"has_symlink_ancestor"`,
	can_archive:          bool     `json:"can_archive"`,
	can_remove:           bool     `json:"can_remove"`,
	file_count:           int      `json:"file_count"`,
	asset_files:          []string `json:"asset_files"`,
	linked_paths:         []string `json:"linked_paths"`,
	already_in_deckhand:  bool     `json:"already_in_deckhand"`,
}

// ---- skill_adopt preview (Skill_Adopt), skills_adopt_all (Skills_Adopt_All), skills_trust_all (Skills_Trust_All) ----

// skill_adopt with no expected_digest: what adopting would do.
Atlas_Wire_Skill_Adopt_Preview :: struct {
	dry_run:              bool     `json:"dry_run"`,              // true
	source_path:          string   `json:"source_path"`,
	slug:                 string   `json:"slug"`,
	description:          string   `json:"description"`,
	harness:              string   `json:"harness"`,
	account:              string   `json:"account"`,
	digest:               string   `json:"digest"`,
	file_count:           int      `json:"file_count"`,
	asset_files:          []string `json:"asset_files"`,
	conflict:             bool     `json:"conflict"`,
	has_symlink_ancestor: bool     `json:"has_symlink_ancestor"`,
	can_archive:          bool     `json:"can_archive"`,
}

// skills_adopt_all with no expected_digest: what adopting every native skill would do.
Atlas_Wire_Skills_Adopt_All_Preview :: struct {
	dry_run: bool                               `json:"dry_run"`, // true
	digest:  string                             `json:"digest"`,
	count:   int                                `json:"count"`,
	items:   []Atlas_Wire_Skills_Adopt_All_Item `json:"items"`,
	skipped: []Atlas_Wire_Skills_Adopt_Skipped  `json:"skipped"`,
}

Atlas_Wire_Skills_Adopt_All_Item :: struct {
	slug:         string   `json:"slug"`,
	source_path:  string   `json:"source_path"`,
	harness:      string   `json:"harness"`,
	account:      string   `json:"account"`,
	digest:       string   `json:"digest"`,
	file_count:   int      `json:"file_count"`,
	can_archive:  bool     `json:"can_archive"`,
	linked_paths: []string `json:"linked_paths"`,
}

Atlas_Wire_Skills_Adopt_Skipped :: struct {
	name:        string `json:"name"`,
	source_path: string `json:"source_path"`,
	harness:     string `json:"harness"`,
	reason:      string `json:"reason"`,
}

// skills_adopt_all with the previewed digest: what was adopted.
Atlas_Wire_Skills_Adopt_All_Result :: struct {
	dry_run:       bool                              `json:"dry_run"`,       // false
	digest:        string                            `json:"digest"`,
	adopted_count: int                               `json:"adopted_count"`,
	adopted:       []Atlas_Wire_Skills_Adopted       `json:"adopted"`,
	skipped:       []Atlas_Wire_Skills_Adopt_Skipped `json:"skipped"`,
	failed:        []Atlas_Wire_Skills_Adopt_Failed  `json:"failed"`,
}

Atlas_Wire_Skills_Adopted :: struct {
	slug:             string   `json:"slug"`,
	adopt_id:         string   `json:"adopt_id"`,
	source_path:      string   `json:"source_path"`,
	dest_path:        string   `json:"dest_path"`,
	archived:         bool     `json:"archived"`,
	assets_trusted:   bool     `json:"assets_trusted"`,
	file_count:       int      `json:"file_count"`,
	removed_symlinks: []string `json:"removed_symlinks,omitempty"`,
	kept_symlinks:    []string `json:"kept_symlinks,omitempty"`,
}

Atlas_Wire_Skills_Adopt_Failed :: struct {
	slug:        string `json:"slug"`,
	source_path: string `json:"source_path"`,
	error:       string `json:"error"`,
}

Atlas_Wire_Skills_Trust_All :: struct {
	trusted_count: int                             `json:"trusted_count"`,
	trusted:       []Atlas_Wire_Skill_Trusted      `json:"trusted"`,
	failed:        []Atlas_Wire_Skill_Trust_Failed `json:"failed"`,
}

Atlas_Wire_Skill_Trusted :: struct {
	name:            string `json:"name"`,
	manifest_sha256: string `json:"manifest_sha256"`,
	file_count:      int    `json:"file_count"`,
}

Atlas_Wire_Skill_Trust_Failed :: struct {
	name:  string `json:"name"`,
	error: string `json:"error"`,
}

// ---- adoption_list (Adoption_List) ----

Atlas_Wire_Adoption_List :: struct {
	adoptions: []Atlas_Wire_Adoption `json:"adoptions"`, // newest first
}

Atlas_Wire_Adoption :: struct {
	id:               string                        `json:"id"`,
	kind:             string                        `json:"kind"`,
	harness:          string                        `json:"harness"`,
	account:          string                        `json:"account"`,
	source_path:      string                        `json:"source_path"`,
	dest_path:        string                        `json:"dest_path"`,
	archived:         bool                          `json:"archived"`,
	backup_rel:       string                        `json:"backup_rel"`,
	ts:               i64                           `json:"ts"`,
	restored:         bool                          `json:"restored"`,
	restored_ts:      i64                           `json:"restored_ts"`,
	removed_symlinks: []Atlas_Wire_Adoption_Symlink `json:"removed_symlinks,omitempty"`,
}

Atlas_Wire_Adoption_Symlink :: struct {
	link_path: string `json:"link_path"`,
	target:    string `json:"target"`,
}

// ---- rule_list (Rule_List), rule_drift_lint (Rule_Drift_Lint) ----

Atlas_Wire_Rule_List :: struct {
	proposals:      []Atlas_Wire_Rule_Proposal `json:"proposals"`,
	rules:          []Atlas_Wire_Tracked_Rule  `json:"rules"`,
	pending_count:  int                        `json:"pending_count"`,
	proposal_count: int                        `json:"proposal_count"`,
	tracked_count:  int                        `json:"tracked_count"`,
}

Atlas_Wire_Rule_Proposal :: struct {
	id:               string   `json:"id"`,
	status:           string   `json:"status"`,                    // pending, applied, rejected, pruned
	target_kind:      string   `json:"target_kind"`,               // global, project, skill_or_mod
	target_file:      string   `json:"target_file"`,
	project_id:       u64      `json:"project_id"`,
	rel_key:          string   `json:"rel_key"`,
	add_lines:        []string `json:"add_lines"`,
	remove_lines:     []string `json:"remove_lines"`,
	evidence:         string   `json:"evidence"`,
	target_friction:  string   `json:"target_friction"`,
	baseline_rate:    f64      `json:"baseline_rate"`,
	why:              string   `json:"why"`,
	who:              string   `json:"who"`,
	safety_loosening: bool     `json:"safety_loosening"`,
	line_delta:       int      `json:"line_delta"`,
	created_ts:       i64      `json:"created_ts"`,
	decided_ts:       i64      `json:"decided_ts"`,
	applied_rule_id:  string   `json:"applied_rule_id,omitempty"`,
	diff_summary:     string   `json:"diff_summary"`,
}

Atlas_Wire_Tracked_Rule :: struct {
	rule_id:            string   `json:"rule_id"`,
	proposal_id:        string   `json:"proposal_id"`,
	target_kind:        string   `json:"target_kind"`,
	target_file:        string   `json:"target_file"`,
	project_id:         u64      `json:"project_id"`,
	rel_key:            string   `json:"rel_key"`,
	lines:              []string `json:"lines"`,
	target_friction:    string   `json:"target_friction"`,
	baseline_rate:      f64      `json:"baseline_rate"`,
	current_rate:       f64      `json:"current_rate"`,
	rate_auto_measured: bool     `json:"rate_auto_measured"`,
	applied_ts:         i64      `json:"applied_ts"`,
	last_cited_ts:      i64      `json:"last_cited_ts"`,
	status:             string   `json:"status"`,
}

Atlas_Wire_Drift_Lint :: struct {
	ok:              bool                              `json:"ok"`,
	files_scanned:   int                               `json:"files_scanned"`,
	warning_count:   int                               `json:"warning_count"`,
	duplicates:      []Atlas_Wire_Drift_Pair           `json:"duplicates"`,
	contradictions:  []Atlas_Wire_Drift_Pair           `json:"contradictions"`,
	over_budget:     []Atlas_Wire_Drift_Over_Budget    `json:"over_budget"`,
	subagent_issues: []Atlas_Wire_Drift_Subagent_Issue `json:"subagent_issues"`,
}

Atlas_Wire_Drift_Pair :: struct {
	file_a: string `json:"file_a"`,
	file_b: string `json:"file_b"`,
	line_a: string `json:"line_a"`, // the line's text
	line_b: string `json:"line_b"`,
}

Atlas_Wire_Drift_Over_Budget :: struct {
	file:  string `json:"file"`,
	lines: int    `json:"lines"`,
	cap:   int    `json:"cap"`,
}

Atlas_Wire_Drift_Subagent_Issue :: struct {
	file:     string `json:"file"`,
	slug:     string `json:"slug"`,
	code:     string `json:"code"`,
	severity: string `json:"severity"`,
	message:  string `json:"message"`,
}

// ---- curator_report (Curator_Report) ----

Atlas_Wire_Curator_Report :: struct {
	generated_ts:          i64                              `json:"generated_ts"`,
	prompt_seeded:         bool                             `json:"prompt_seeded"`,
	first_run_report_only: bool                             `json:"first_run_report_only"`,
	applied_archival:      bool                             `json:"applied_archival"`,
	ledger:                Atlas_Wire_Curator_Ledger        `json:"ledger"`,
	skills_summary:        Atlas_Wire_Curator_Skills        `json:"skills_summary"`,
	mods_summary:          Atlas_Wire_Curator_Mods          `json:"mods_summary"`,
	papercuts:             Atlas_Wire_Curator_Papercuts     `json:"papercuts"`,
	friction:              Atlas_Wire_Curator_Friction      `json:"friction"`,
	prune_candidates:      []Atlas_Wire_Curator_Prune       `json:"prune_candidates"`,
	recall_decay:          Atlas_Wire_Curator_Recall_Decay  `json:"recall_decay"`,
	quarantine:            Atlas_Wire_Curator_Quarantine    `json:"quarantine"`,
	native_import:         Atlas_Wire_Native_Import         `json:"native_import"`,
	north_star:            Atlas_Wire_Curator_North_Star    `json:"north_star"`,
	routing:               Atlas_Wire_Routing               `json:"routing"`,
	promote_to_l0:         []Atlas_Wire_Curator_Promote     `json:"promote_to_l0"`,
	loaded_health:         Atlas_Wire_Curator_Loaded_Health `json:"loaded_health"`,
	search_health:         Atlas_Wire_Curator_Search_Health `json:"search_health"`,
	report_md:             string                           `json:"report_md"`,
}

// Keyed by ledger kind.
Atlas_Wire_Curator_Ledger :: struct {
	mod:    Atlas_Wire_Curator_Ledger_Stat `json:"mod"`,
	skill:  Atlas_Wire_Curator_Ledger_Stat `json:"skill"`,
	memory: Atlas_Wire_Curator_Ledger_Stat `json:"memory"`,
	prompt: Atlas_Wire_Curator_Ledger_Stat `json:"prompt"`,
	policy: Atlas_Wire_Curator_Ledger_Stat `json:"policy"`,
}

Atlas_Wire_Curator_Ledger_Stat :: struct {
	total:     int `json:"total"`,
	reverted:  int `json:"reverted"`,
	undo_rate: f64 `json:"undo_rate"`,
}

Atlas_Wire_Curator_Skills :: struct {
	total:              int                        `json:"total"`,
	stale_candidates:   int                        `json:"stale_candidates"`,
	archive_candidates: int                        `json:"archive_candidates"`,
	marked_stale:       int                        `json:"marked_stale"`,
	archived:           int                        `json:"archived"`,
	skills:             []Atlas_Wire_Curator_Skill `json:"skills"`,
}

Atlas_Wire_Curator_Skill :: struct {
	name:           string `json:"name"`,
	created_by:     string `json:"created_by"`,
	status:         string `json:"status"`,
	pinned:         bool   `json:"pinned"`,
	locked:         bool   `json:"locked"`,
	usage_count:    int    `json:"usage_count"`,
	usage_events:   int    `json:"usage_events"`,
	cost_delta_usd: f64    `json:"cost_delta_usd"`,
	idle_days:      int    `json:"idle_days"`,
	lifecycle_flag: string `json:"lifecycle_flag,omitempty"`,
}

Atlas_Wire_Curator_Mods :: struct {
	total:              int                      `json:"total"`,
	archive_candidates: int                      `json:"archive_candidates"`,
	archived:           int                      `json:"archived"`,
	mods:               []Atlas_Wire_Curator_Mod `json:"mods"`,
}

Atlas_Wire_Curator_Mod :: struct {
	id:                string `json:"id"`,
	created_by:        string `json:"created_by"`,
	status:            string `json:"status"`,
	claim:             string `json:"claim"`,
	metric:            string `json:"metric"`,
	use_count:         int    `json:"use_count"`,
	error_count:       int    `json:"error_count"`,
	total_ms:          i64    `json:"total_ms"`,
	idle_days:         int    `json:"idle_days"`,
	baseline_metric:   f64    `json:"baseline_metric"`,
	current_metric:    f64    `json:"current_metric"`,
	archive_candidate: bool   `json:"archive_candidate"`,
	archived:          bool   `json:"archived"`,
}

Atlas_Wire_Curator_Papercuts :: struct {
	total:    int                                   `json:"total"`,
	clusters: []Atlas_Wire_Curator_Papercut_Cluster `json:"clusters"`,
}

Atlas_Wire_Curator_Papercut_Cluster :: struct {
	target_kind: string `json:"target_kind"`,
	target_name: string `json:"target_name"`,
	count:       int    `json:"count"`,
}

Atlas_Wire_Curator_Friction :: struct {
	high_undo_areas:      []string `json:"high_undo_areas"`,
	papercut_hotspots:    []string `json:"papercut_hotspots"`,
	drift_warning_count:  int      `json:"drift_warning_count"`,
	drift_duplicates:     int      `json:"drift_duplicates"`,
	drift_contradictions: int      `json:"drift_contradictions"`,
	drift_over_budget:    int      `json:"drift_over_budget"`,
}

Atlas_Wire_Curator_Prune :: struct {
	rule_id:      string `json:"rule_id"`,
	rel_key:      string `json:"rel_key"`,
	reason:       string `json:"reason"`,
	days_uncited: int    `json:"days_uncited"`,
}

Atlas_Wire_Curator_Recall_Decay :: struct {
	candidates:      int                             `json:"candidates"`,
	archived:        int                             `json:"archived"`,
	skipped_reason:  string                          `json:"skipped_reason,omitempty"`,
	archival_paused: bool                            `json:"archival_paused,omitempty"`,
	deferred_files:  int                             `json:"deferred_files,omitempty"`,
	items:           []Atlas_Wire_Curator_Decay_Item `json:"items"`,
}

Atlas_Wire_Curator_Decay_Item :: struct {
	id:            string `json:"id"`,
	kind:          string `json:"kind"`,
	rel_path:      string `json:"rel_path"`,
	age_days:      int    `json:"age_days"`,
	exposures_60d: int    `json:"exposures_60d"`,
	archived:      bool   `json:"archived"`,
	change_id:     u64    `json:"change_id"`,
}

Atlas_Wire_Curator_Quarantine :: struct {
	candidates:       int                                  `json:"candidates"`,
	archived:         int                                  `json:"archived"`,
	deferred_files:   int                                  `json:"deferred_files,omitempty"`,
	window_truncated: bool                                 `json:"window_truncated,omitempty"`,
	items:            []Atlas_Wire_Curator_Quarantine_Item `json:"items"`,
}

Atlas_Wire_Curator_Quarantine_Item :: struct {
	id:               string `json:"id"`,
	kind:             string `json:"kind"`,
	rel_path:         string `json:"rel_path"`,
	exposed_count:    int    `json:"exposed_count"`,
	exposed_bad:      int    `json:"exposed_bad"`,
	exposed_bad_rate: f64    `json:"exposed_bad_rate"`,
	holdout_count:    int    `json:"holdout_count"`,
	holdout_bad:      int    `json:"holdout_bad"`,
	holdout_bad_rate: f64    `json:"holdout_bad_rate"`,
	delta:            f64    `json:"delta"`,
	z_score:          f64    `json:"z_score"`,
	archived:         bool   `json:"archived"`,
	change_id:        u64    `json:"change_id"`,
}

Atlas_Wire_Curator_North_Star :: struct {
	sessions_7d:                int                               `json:"sessions_7d"`,
	err_streak_pct_7d:          f64                               `json:"err_streak_pct_7d"`,
	retry_streak_pct_7d:        f64                               `json:"retry_streak_pct_7d"`,
	interrupts_per_session_7d:  f64                               `json:"interrupts_per_session_7d"`,
	sessions_30d:               int                               `json:"sessions_30d"`,
	err_streak_pct_30d:         f64                               `json:"err_streak_pct_30d"`,
	retry_streak_pct_30d:       f64                               `json:"retry_streak_pct_30d"`,
	interrupts_per_session_30d: f64                               `json:"interrupts_per_session_30d"`,
	recall_hits_7d:             int                               `json:"recall_hits_7d"`,
	top_recalled:               []Atlas_Wire_Curator_Top_Recalled `json:"top_recalled"`,
}

Atlas_Wire_Curator_Top_Recalled :: struct {
	id:   string `json:"id"`,
	kind: string `json:"kind"`,
	hits: int    `json:"hits"`,
}

// Routing telemetry (routing_telemetry.odin): which harness and model did best per project, and
// which provider and model per subagent role.
Atlas_Wire_Routing :: struct {
	window_days:          int                                      `json:"window_days"`,
	min_sessions:         int                                      `json:"min_sessions"`,
	qualifying_cells:     int                                      `json:"qualifying_cells"`,
	recommendations:      []Atlas_Wire_Routing_Recommendation      `json:"recommendations"`,
	role_cells:           []Atlas_Wire_Routing_Role_Cell           `json:"role_cells,omitempty"`,
	role_recommendations: []Atlas_Wire_Routing_Role_Recommendation `json:"role_recommendations,omitempty"`,
}

Atlas_Wire_Routing_Recommendation :: struct {
	project:        string `json:"project"`,
	best_harness:   string `json:"best_harness"`,
	best_model:     string `json:"best_model"`,
	best_sessions:  int    `json:"best_sessions"`,
	best_bad_rate:  f64    `json:"best_bad_rate"`,
	worst_harness:  string `json:"worst_harness"`,
	worst_model:    string `json:"worst_model"`,
	worst_sessions: int    `json:"worst_sessions"`,
	worst_bad_rate: f64    `json:"worst_bad_rate"`,
	spread:         f64    `json:"spread"`,
	z_score:        f64    `json:"z_score"`,
	summary:        string `json:"summary"`,
}

Atlas_Wire_Routing_Role_Cell :: struct {
	agent_role:      string `json:"agent_role"`,
	provider:        string `json:"provider"`,
	model:           string `json:"model"`,
	runs:            int    `json:"runs"`,
	success_rate:    f64    `json:"success_rate"`,
	error_rate:      f64    `json:"error_rate"`,
	avg_tokens:      f64    `json:"avg_tokens"`,
	avg_cost_usd:    f64    `json:"avg_cost_usd"`,
	avg_duration_ms: f64    `json:"avg_duration_ms"`,
}

Atlas_Wire_Routing_Role_Recommendation :: struct {
	agent_role:       string `json:"agent_role"`,
	best_provider:    string `json:"best_provider"`,
	best_model:       string `json:"best_model"`,
	best_runs:        int    `json:"best_runs"`,
	best_error_rate:  f64    `json:"best_error_rate"`,
	best_avg_cost:    f64    `json:"best_avg_cost"`,
	worst_provider:   string `json:"worst_provider"`,
	worst_model:      string `json:"worst_model"`,
	worst_runs:       int    `json:"worst_runs"`,
	worst_error_rate: f64    `json:"worst_error_rate"`,
	worst_avg_cost:   f64    `json:"worst_avg_cost"`,
	spread:           f64    `json:"spread"`,
	z_score:          f64    `json:"z_score"`,
	summary:          string `json:"summary"`,
}

Atlas_Wire_Curator_Promote :: struct {
	id:            string `json:"id"`,
	version:       int    `json:"version"`,
	kind:          string `json:"kind"`,
	rel_path:      string `json:"rel_path"`,
	suggested_to:  string `json:"suggested_to"`,
	hits:          int    `json:"hits"`,
	open_hits:     int    `json:"open_hits"`,
	distinct_days: int    `json:"distinct_days"`,
	last_ts:       i64    `json:"last_ts"`,
	preview:       string `json:"preview"`,
}

Atlas_Wire_Curator_Loaded_Health :: struct {
	user:   Atlas_Wire_Curator_Loaded_File `json:"user"`,
	memory: Atlas_Wire_Curator_Loaded_File `json:"memory"`,
}

Atlas_Wire_Curator_Loaded_File :: struct {
	file:            string                            `json:"file"`,
	chars:           int                               `json:"chars"`,
	cap:             int                               `json:"cap"`,
	percent:         f64                               `json:"percent"`,
	at_warn:         bool                              `json:"at_warn"`,
	entry_count:     int                               `json:"entry_count"`,
	unlocked_count:  int                               `json:"unlocked_count"`,
	oldest_unlocked: []Atlas_Wire_Curator_Loaded_Entry `json:"oldest_unlocked"`,
}

// Carries age_unknown (true) or age_days, never both.
Atlas_Wire_Curator_Loaded_Entry :: struct {
	id:          string `json:"id"`,
	version:     int    `json:"version"`,
	kind:        string `json:"kind"`,
	age_unknown: bool   `json:"age_unknown,omitempty"`,
	age_days:    int    `json:"age_days,omitempty"`,
	preview:     string `json:"preview"`,
}

Atlas_Wire_Curator_Search_Health :: struct {
	w7:  Atlas_Wire_Curator_Search_Window `json:"w7"`,
	w30: Atlas_Wire_Curator_Search_Window `json:"w30"`,
}

Atlas_Wire_Curator_Search_Window :: struct {
	searches:             int  `json:"searches"`,
	zero_hits:            int  `json:"zero_hits"`,
	zero_hit_rate:        f64  `json:"zero_hit_rate"`,
	opens:                int  `json:"opens"`,
	search_to_open_ratio: f64  `json:"search_to_open_ratio"`,
	p95_latency_ms:       i64  `json:"p95_latency_ms"`,
	window_truncated:     bool `json:"window_truncated,omitempty"`,
}

// ---- review_run (Review_Run) ----

Atlas_Wire_Review_Run :: struct {
	launched:        bool                          `json:"launched"`,
	dry_run:         bool                          `json:"dry_run"`,
	skipped:         bool                          `json:"skipped"`,
	signal_count:    int                           `json:"signal_count"`,
	tokens_used:     int                           `json:"tokens_used"`,
	busy:            bool                          `json:"busy"`,                  // always false: a busy slot queues the run (Harness v3 PR 4)
	queued:          bool                          `json:"queued,omitempty"`,      // only for an async run handed to the queue
	position:        int                           `json:"position,omitempty"`,    // 0 = running now
	skip_reason:     string                        `json:"skip_reason,omitempty"`,
	job_spec:        Atlas_Wire_Review_Job_Spec    `json:"job_spec,omitempty"`,    // absent when skipped
	budget:          Atlas_Wire_Review_Run_Budget  `json:"budget"`,
	circuit_breaker: Atlas_Wire_Review_Run_Circuit `json:"circuit_breaker"`,
}

Atlas_Wire_Review_Run_Budget :: struct {
	used_24h:    int `json:"used_24h"`,
	daily_limit: int `json:"daily_limit"`,
	remaining:   int `json:"remaining"`,
}

Atlas_Wire_Review_Job_Spec :: struct {
	model:            string `json:"model"`,
	allowed_tools:    string `json:"allowed_tools"`,
	no_shell:         bool   `json:"no_shell"`,
	no_network:       bool   `json:"no_network"`,
	estimated_tokens: int    `json:"estimated_tokens"`,
	prompt_file:      string `json:"prompt_file"`,
	digest:           string `json:"digest"`,
}

Atlas_Wire_Review_Run_Circuit :: struct {
	tripped:             bool   `json:"tripped"`,
	total_agent_changes: int    `json:"total_agent_changes"`,
	reverted_changes:    int    `json:"reverted_changes"`,
	undo_rate:           f64    `json:"undo_rate"`,
	decided_proposals:   int    `json:"decided_proposals"`,
	dismissed_proposals: int    `json:"dismissed_proposals"`,
	dismissal_rate:      f64    `json:"dismissal_rate"`,      // 0..1
	reason:              string `json:"reason,omitempty"`,
}

// ---- synthesis_run (Synthesis_Run, not dry_run) ----

// Retired: synthesis_run always refuses and no client calls it; the struct
// stays as the decoder's Maybe(T) case. What a synthesis run did: launched; busy; nothing eligible (eligible_count present and 0); or
// not started (reason says why).
Atlas_Wire_Synthesis_Run :: struct {
	launched:       bool       `json:"launched"`,
	started:        bool       `json:"started"`,
	busy:           bool       `json:"busy,omitempty"`,
	step2_llm:      bool       `json:"step2_llm,omitempty"`,
	eligible_count: Maybe(int) `json:"eligible_count,omitempty"`, // absent: not reported
	total_clusters: int        `json:"total_clusters,omitempty"`,
	cluster_sig:    string     `json:"cluster_sig,omitempty"`,
	reason:         string     `json:"reason,omitempty"`,
}

// ---- atlas_problems (Atlas_Problems) ----

Atlas_Wire_Problems :: struct {
	generated_ts:     i64                  `json:"generated_ts"`,
	window_days:      int                  `json:"window_days"`,
	normaliser_ver:   int                  `json:"normaliser_ver"`,
	state_derived:    bool                 `json:"state_derived"`,
	resolved_ignored: bool                 `json:"resolved_ignored,omitempty"`,
	indexing:         bool                 `json:"indexing,omitempty"`,
	reindexing:       bool                 `json:"reindexing,omitempty"`,
	fenced:           bool                 `json:"fenced"`,
	note:             string               `json:"note"`,
	problems:         []Atlas_Wire_Problem `json:"problems"`,
}

Atlas_Wire_Problem :: struct {
	id:            string                  `json:"id"`,
	detector:      string                  `json:"detector"`,
	title:         string                  `json:"title"`,         // inside the memory fence markers
	count:         int                     `json:"count"`,
	sessions:      int                     `json:"sessions"`,
	days:          int                     `json:"days"`,
	total_ms:      i64                     `json:"total_ms"`,
	p50_ms:        i64                     `json:"p50_ms"`,
	prev_count:    int                     `json:"prev_count"`,
	trend:         string                  `json:"trend"`,
	score:         f64                     `json:"score"`,
	status:        string                  `json:"status"`,
	first_seen_ts: i64                     `json:"first_seen_ts"`,
	last_seen_ts:  i64                     `json:"last_seen_ts"`,
	top_ops:       []Atlas_Wire_Problem_Op `json:"top_ops"`,
}

Atlas_Wire_Problem_Op :: struct {
	op:       string `json:"op"`,
	count:    int    `json:"count"`,
	total_ms: i64    `json:"total_ms"`,
}

// ---- atlas_cases_list (Atlas_Cases_List) ----

Atlas_Wire_Cases_List :: struct {
	// Transient, separate local window only. Estimated seconds per hit, not measured latency.
	observed_at:          i64                          `json:"observed_at,omitempty"`,
	observed_tick_ns:     i64                          `json:"observed_tick_ns,omitempty"`,
	step_s:               f64                          `json:"step_s,omitempty"`,
	step_fallback:        bool                         `json:"step_fallback,omitempty"`,
	count:                int                          `json:"count"`,                // rows in cases
	total:                int                          `json:"total"`,                // Cases that match the filters, muted ones included
	muted_count:          int                          `json:"muted_count"`,          // of total; listed only with include_muted
	last_curator_scan_ts: i64                          `json:"last_curator_scan_ts"`,
	curator_inventory:    Atlas_Wire_Curator_Inventory `json:"curator_inventory"`,
	receipts:             Atlas_Wire_Receipts          `json:"receipts"`,
	verifying:            []Atlas_Wire_Verifying       `json:"verifying"`,            // soonest deadline first
	cases:                []Atlas_Wire_Case            `json:"cases"`,                // tier, then friction minutes, then sessions, then last seen
}

// One Case row. The fields from dismissed_at_hits on are written only when set.
Atlas_Wire_Case :: struct {
	observed_hits:          int      `json:"observed_hits,omitempty"`,
	observed_opportunities: int      `json:"observed_opportunities,omitempty"`,
	observed_days:          int      `json:"observed_days,omitempty"`,
	case_id:                string   `json:"case_id"`,
	source_kind:            string   `json:"source_kind"`,                      // tool_problem, papercut, recurring_correction, skill_friction, hygiene, swarm_health
	severity_tier:          int      `json:"severity_tier"`,                    // 1 (breakage: never muted) .. 4 (hygiene)
	status:                 string   `json:"status"`,                           // observed, investigating, change_ready, applied, verified, no_effect, regressed, inconclusive, resolved
	title:                  string   `json:"title"`,
	summary:                string   `json:"summary"`,
	cause:                  string   `json:"cause"`,
	target_kind:            string   `json:"target_kind"`,
	target_name:            string   `json:"target_name"`,
	counter_query:          string   `json:"counter_query"`,
	normalizer_ver:         int      `json:"normalizer_ver"`,
	baseline_hits:          int      `json:"baseline_hits"`,
	baseline_uses:          int      `json:"baseline_uses"`,
	baseline_rate:          f64      `json:"baseline_rate"`,
	current_hits:           int      `json:"current_hits"`,
	current_uses:           int      `json:"current_uses"`,
	current_rate:           f64      `json:"current_rate"`,
	friction_minutes:       f64      `json:"friction_minutes"`,
	distinct_root_sessions: int      `json:"distinct_root_sessions"`,
	distinct_projects:      int      `json:"distinct_projects"`,
	root_session_keys:      []string `json:"root_session_keys"`,
	evidence_refs:          []string `json:"evidence_refs"`,                    // sess_<16hex>[#turn]
	origin_project_id:      u64      `json:"origin_project_id"`,
	core_stamped:           bool     `json:"core_stamped"`,
	unverified_source:      bool     `json:"unverified_source"`,
	what_tried:             string   `json:"what_tried"`,
	expected:               string   `json:"expected"`,
	actual:                 string   `json:"actual"`,
	suggested_fix:          string   `json:"suggested_fix"`,
	last_verdict:           string   `json:"last_verdict"`,
	linked_session_id:      string   `json:"linked_session_id"`,                // the newest of linked_session_ids
	linked_session_ids:     []string `json:"linked_session_ids,omitempty"`,     // Fix Sessions' pi session ids, newest first
	linked_session_cwds:    []string `json:"linked_session_cwds,omitempty"`,    // the folder each was opened in (same index)
	linked_proposal_id:     string   `json:"linked_proposal_id"`,
	applied_ts:             i64      `json:"applied_ts"`,
	applied_change_id:      u64      `json:"applied_change_id"`,                // 0: nothing to undo (a fix brief)
	verified_ts:            i64      `json:"verified_ts"`,
	verified_summary:       string   `json:"verified_summary"`,
	first_seen_ts:          i64      `json:"first_seen_ts"`,
	last_seen_ts:           i64      `json:"last_seen_ts"`,
	updated_ts:             i64      `json:"updated_ts"`,
	dismissed_at_hits:      int      `json:"dismissed_at_hits,omitempty"`,
	dismissed_at_sessions:  int      `json:"dismissed_at_sessions,omitempty"`,
	auto_retired_ts:        i64      `json:"auto_retired_ts,omitempty"`,
	last_confidence:        string   `json:"last_confidence,omitempty"`,        // low, medium, high
	last_finding_summary:   string   `json:"last_finding_summary,omitempty"`,
	last_investigated_ts:   i64      `json:"last_investigated_ts,omitempty"`,
	investigate_started_ts: i64      `json:"investigate_started_ts,omitempty"`, // while queued or running
	pre_investigate_status: string   `json:"pre_investigate_status,omitempty"`,
	detector_noise:         bool     `json:"detector_noise,omitempty"`,
	post_hits:              int      `json:"post_hits,omitempty"`,              // post_*: the counter over the post-apply window
	post_uses:              int      `json:"post_uses,omitempty"`,
	post_rate:              f64      `json:"post_rate,omitempty"`,
	muted:                  bool     `json:"muted"`,
	mute_expires_ts:        i64      `json:"mute_expires_ts,omitempty"`,        // only while muted
	mute_reason:            string   `json:"mute_reason,omitempty"`,
	mute_auto_lifted:       bool     `json:"mute_auto_lifted,omitempty"`,       // a mute this list lifted (the rate spiked)
	mute_lift_reason:       string   `json:"mute_lift_reason,omitempty"`,
}

// ---- atlas_case_mute (Atlas_Case_Mute), atlas_case_unmute (Atlas_Case_Unmute) ----

Atlas_Wire_Case_Mute :: struct {
	muted:                     bool   `json:"muted"`,                     // always true
	case_id:                   string `json:"case_id"`,
	rejection_id:              string `json:"rejection_id"`,
	expires_ts:                i64    `json:"expires_ts"`,
	baseline_rate_at_suppress: f64    `json:"baseline_rate_at_suppress"`,
}

Atlas_Wire_Case_Unmute :: struct {
	unmuted: bool   `json:"unmuted"`, // always true ("case is not muted" is an error)
	case_id: string `json:"case_id"`,
}

// ---- atlas_case_issue_draft (Atlas_Case_Issue_Draft) ----

// Text to copy into an issue; nothing is posted.
Atlas_Wire_Case_Issue_Draft :: struct {
	case_id: string `json:"case_id"`,
	title:   string `json:"title"`,
	body:    string `json:"body"`,    // Markdown
	posted:  bool   `json:"posted"`,  // always false
}

// ---- atlas_fix_session_preview (Atlas_Fix_Session_Preview), atlas_fix_session_open (Atlas_Fix_Session_Open) ----

// Only a core-stamped Case has a preview: an unverified one is an error ("Unverified source: ...").
Atlas_Wire_Fix_Session_Preview :: struct {
	case_id:              string                           `json:"case_id"`,
	prompt:               string                           `json:"prompt"`,               // the exact text the input is pre-filled with
	prompt_hash:          string                           `json:"prompt_hash"`,          // atlas_fix_session_open's expected_prompt_hash
	submits:              bool                             `json:"submits"`,              // always false
	core_stamped:         bool                             `json:"core_stamped"`,         // always true
	target_kind:          string                           `json:"target_kind"`,
	target_name:          string                           `json:"target_name"`,
	project_id:           u64                              `json:"project_id"`,           // the request's; 0: none asked
	suggested_project_id: u64                              `json:"suggested_project_id"`, // the remembered project; 0: the user picks
	projects:             []Atlas_Wire_Fix_Session_Project `json:"projects"`,             // the remembered one first
	isolate:              Atlas_Wire_Fix_Session_Isolate   `json:"isolate,omitempty"`,    // present when preview requested with isolate=true
}

Atlas_Wire_Fix_Session_Isolate :: struct {
	ready:           bool   `json:"ready"`,
	repo_common_dir: string `json:"repo_common_dir,omitempty"`,
	base_branch:     string `json:"base_branch,omitempty"`,
	base_sha:        string `json:"base_sha,omitempty"`,
	branch:          string `json:"branch,omitempty"`,
	destination:     string `json:"destination,omitempty"`,
	reason:          string `json:"reason,omitempty"`,
	prior_state:     string `json:"prior_state,omitempty"`,
	prior_error:     string `json:"prior_error,omitempty"`,
}

Atlas_Wire_Fix_Session_Project :: struct {
	project_id: u64    `json:"project_id"`,
	label:      string `json:"label"`,
	remembered: bool   `json:"remembered"`,
}

// The direct reply only: an open is never broadcast.
Atlas_Wire_Fix_Session_Open :: struct {
	case_id:       string `json:"case_id"`,
	project_id:    u64    `json:"project_id"`,
	session:       u64    `json:"session,omitempty"`,
	tab_id:        u64    `json:"tab_id,omitempty"`,
	pi_session_id: string `json:"pi_session_id,omitempty"`,
	prompt_hash:   string `json:"prompt_hash"`,
	submits:       bool   `json:"submits"`,                 // always false
	isolated:      bool   `json:"isolated,omitempty"`,
	worktree_path: string `json:"worktree_path,omitempty"`,
	branch:        string `json:"branch,omitempty"`,
	base_sha:      string `json:"base_sha,omitempty"`,
}

// ---- atlas_health_retry (Atlas_Health_Retry) ----

Atlas_Wire_Health_Retry :: struct {
	retried:    bool   `json:"retried"`,    // always true
	was_paused: bool   `json:"was_paused"`,
	model:      string `json:"model"`,
	kind:       string `json:"kind"`,       // before the retry: "ok" | "auth" | "failures" | "provider"
}

// ---- atlas_investigate (Atlas_Investigate) ----

// The first reply (pending): the run is queued; position 0 = running now.
Atlas_Wire_Investigate_Queued :: struct {
	problem_id: string `json:"problem_id"`,         // "" for a Case with no detector problem
	case_id:    string `json:"case_id"`,            // "" for a problem with no Case
	run_dir:    string `json:"run_dir,omitempty"`,  // absent when the request joined a queued run
	queued:     bool   `json:"queued"`,
	position:   int    `json:"position"`,
	busy:       bool   `json:"busy"`,               // always false: a busy slot queues the run
}

// The finished result.
Atlas_Wire_Investigation :: struct {
	admit_token:        u64                              `json:"admit_token,omitempty"`, // private native Fix result only
	finding:            Atlas_Wire_Investigation_Finding `json:"finding"`,
	case_id:            string                           `json:"case_id"`,
	problem_id:         string                           `json:"problem_id"`,
	routing:            Atlas_Wire_Investigation_Routing `json:"routing"`,
	finding_json_path:  string                           `json:"finding_json_path"`,
	finding_md_path:    string                           `json:"finding_md_path"`,
	run_dir:            string                           `json:"run_dir"`,
	input_tokens:       int                              `json:"input_tokens"`,
	output_tokens:      int                              `json:"output_tokens"`,
	tokens:             int                              `json:"tokens"`,
	verified_citations: int                              `json:"verified_citations"`,
	total_citations:    int                              `json:"total_citations"`,
	cost_usd:           f64                              `json:"cost_usd,omitempty"`,
}

Atlas_Wire_Investigation_Finding :: struct {
	verdict:       string                         `json:"verdict"`,       // real_problem, benign, detector_noise, cannot_tell
	summary:       string                         `json:"summary"`,
	cause:         string                         `json:"cause"`,
	confidence:    string                         `json:"confidence"`,    // low, medium, high
	evidence_refs: []Atlas_Wire_Investigation_Ref `json:"evidence_refs"`,
	fix:           Atlas_Wire_Investigation_Fix   `json:"fix"`,
}

Atlas_Wire_Investigation_Ref :: struct {
	session_id: string `json:"session_id"`,
	from_turn:  int    `json:"from_turn"`,
	to_turn:    int    `json:"to_turn"`,
	why:        string `json:"why"`,
	verified:   bool   `json:"verified"`,   // the core found the turns in what it sent
}

Atlas_Wire_Investigation_Fix :: struct {
	kind:         string `json:"kind"`,         // skill_patch, rule_proposal, triggered_lesson, fix_brief, nothing_to_do
	target:       string `json:"target"`,
	op:           string `json:"op"`,           // append_step, append_recovery or ""
	trigger_kind: string `json:"trigger_kind"`, // err_sig, op_class, path_glob or ""
	trigger_key:  string `json:"trigger_key"`,
	content:      string `json:"content"`,
}

Atlas_Wire_Investigation_Routing :: struct {
	outcome:     string `json:"outcome"`,     // recorded, detector_noise_flagged, staged, not_staged
	kind:        string `json:"kind"`,        // the staged proposal's kind
	proposal_id: string `json:"proposal_id"`,
	note:        string `json:"note"`,
}

// ---- loop_findings_list, loop_finding_get ----

Atlas_Wire_Findings_List :: struct {
	findings: []Atlas_Wire_Finding `json:"findings"`,
	reasons:  []string             `json:"reasons"`, // canonical Not this choices
}

Atlas_Wire_Finding_Filters :: struct {
	harness: string `json:"harness"`,
	role:    string `json:"role"`,
}

Atlas_Wire_Finding_Target :: struct {
	key:     string                     `json:"key"`,
	filters: Atlas_Wire_Finding_Filters `json:"filters"`,
	tools:   []string                   `json:"tools"`,
	version: int                        `json:"version"`,
}

Atlas_Wire_Fix_PR :: struct {
	number:     int    `json:"number"`,
	url:        string `json:"url"`,
	head_sha:   string `json:"head_sha"`,
	size_known: bool   `json:"size_known"`,
	additions:  int    `json:"additions"`,
	deletions:  int    `json:"deletions"`,
	ci:         string `json:"ci"`,
	ci_sha:     string `json:"ci_sha"`,
	review:     string `json:"review"`,
	review_sha: string `json:"review_sha"`,
}

Atlas_Wire_Fix_Attempt :: struct {
	n:          int                    `json:"n"`,
	revert:     bool                   `json:"revert"`,
	reverts:    string                 `json:"reverts"`,
	started_at: i64                    `json:"started_at"`,
	ended_at:   i64                    `json:"ended_at"`,
	end:        string                 `json:"end"`,
	pr:         Atlas_Wire_Fix_PR      `json:"pr"`,
	merged_sha: string                 `json:"merged_sha"`,
	merged_at:  i64                    `json:"merged_at"`,
	live:       Atlas_Wire_Fix_Live    `json:"live"`,
	outcome:    Atlas_Wire_Fix_Outcome `json:"outcome"`,
}

Atlas_Wire_Fix_Live :: struct {
	at:           i64    `json:"at"`,
	verified:     bool   `json:"verified"`,
	how:          string `json:"how"`,
	installed_at: i64    `json:"installed_at,omitempty"`,
	loaded_at:    i64    `json:"loaded_at,omitempty"`,
	exposed_at:   i64    `json:"exposed_at,omitempty"`,
	runtime_id:   string `json:"runtime_id,omitempty"`,
	commit_sha:   string `json:"commit_sha,omitempty"`,
}

Atlas_Wire_Fix_Window :: struct {
	from:          i64 `json:"from"`,
	to:            i64 `json:"to"`,
	hits:          int `json:"hits"`,
	opportunities: int `json:"opportunities"`,
	log_ms_mean:   f64 `json:"log_ms_mean,omitempty"`,
}

Atlas_Wire_Fix_Verdict :: struct {
	verdict:               string                `json:"verdict"`,
	why:                   string                `json:"why"`,
	post:                  Atlas_Wire_Fix_Window `json:"post"`,
	at:                    i64                   `json:"at"`,
	has_control:           bool                  `json:"has_control,omitempty"`,
	control_post:          Atlas_Wire_Fix_Window `json:"control_post,omitempty"`,
	adjusted_delta_per_1k: f64                   `json:"adjusted_delta_per_1k,omitempty"`,
	agent_wait_ms_delta:   i64                   `json:"agent_wait_ms_delta,omitempty"`,
	owner_time_ms_delta:   i64                   `json:"owner_time_ms_delta,omitempty"`,
}

Atlas_Wire_Fix_Outcome :: struct {
	pre:           Atlas_Wire_Fix_Window    `json:"pre"`,
	frozen_at:     i64                      `json:"frozen_at"`,
	verdicts:      []Atlas_Wire_Fix_Verdict `json:"verdicts"`,
	repro_checked: bool                     `json:"repro_checked,omitempty"`,
	repro_passed:  bool                     `json:"repro_passed,omitempty"`,
	repro_at:      i64                      `json:"repro_at,omitempty"`,
	has_control:   bool                     `json:"has_control,omitempty"`,
	control_pre:   Atlas_Wire_Fix_Window    `json:"control_pre,omitempty"`,
}

Atlas_Wire_Fix_Decision :: struct {
	kind:   string `json:"kind"`,
	reason: string `json:"reason"`,
	note:   string `json:"note"`,
	until:  i64    `json:"until"`,
	at:     i64    `json:"at"`,
}

Atlas_Wire_Finding_Event :: struct {
	at:   i64    `json:"at"`,
	what: string `json:"what"`,
	by:   string `json:"by"`,
}

Atlas_Wire_Finding :: struct {
	id:                 string                     `json:"id"`,
	v:                  u64                        `json:"v"`,
	created_at:         i64                        `json:"created_at"`,
	updated_at:         i64                        `json:"updated_at"`,
	case_id:            string                     `json:"case_id"`,
	seed:               string                     `json:"seed"`,
	title:              string                     `json:"title"`,
	cause:              string                     `json:"cause"`,
	change:             string                     `json:"change"`,
	repo:               string                     `json:"repo"`,
	target:             Atlas_Wire_Finding_Target  `json:"target"`,
	attempts:           []Atlas_Wire_Fix_Attempt   `json:"attempts"`,
	decision:           Atlas_Wire_Fix_Decision    `json:"decision"`,
	history:            []Atlas_Wire_Finding_Event `json:"history"`,
	status:             string                     `json:"status"`,
	group:              string                     `json:"group"`, // active | put_off | dismissed | done
	actions:            []string                   `json:"actions"`, // fix | stop | merge_preview | revert | later | not_this | restore | keep | untracked
	merge_ready_reason: string                     `json:"merge_ready_reason"`, // blocker for an open attempt, otherwise empty
	lane_phase:         string                     `json:"lane_phase,omitempty"`, // preparing | running | pr_open | stopped | failed | done
	lane_blocker:       string                     `json:"lane_blocker,omitempty"`,
	lane_worktree:      string                     `json:"lane_worktree,omitempty"`,
	lane_branch:        string                     `json:"lane_branch,omitempty"`,
}

// ---- loop_finding_fix, loop_finding_merge_preview, loop_finding_merge_confirm ----

Atlas_Wire_Loop_Fix_Result :: struct {
	finding_id:    string `json:"finding_id"`,
	attempt_n:     int    `json:"attempt_n,omitempty"`,
	action:        string `json:"action"`, // fix | revert | stop
	phase:         string `json:"phase"`, // preparing | running | pr_open | stopped | failed | done
	branch:        string `json:"branch,omitempty"`,
	worktree_path: string `json:"worktree_path,omitempty"`,
	pr_number:     int    `json:"pr_number,omitempty"`,
	pr_url:        string `json:"pr_url,omitempty"`,
	blocker:       string `json:"blocker,omitempty"`,
}

Atlas_Wire_Loop_Merge_Preview :: struct {
	outcome:         string   `json:"outcome"`, // preview_ready | continue_on_mac
	reason:          string   `json:"reason,omitempty"`,
	continue_on_mac: bool     `json:"continue_on_mac,omitempty"`,
	merge_token:     string   `json:"merge_token,omitempty"`, // populated ONLY when outcome == "preview_ready"
	repo:            string   `json:"repo,omitempty"`,
	pr_number:       int      `json:"pr_number,omitempty"`,
	pr_url:          string   `json:"pr_url,omitempty"`,
	diff_url:        string   `json:"diff_url,omitempty"`,
	base_ref:        string   `json:"base_ref,omitempty"`,
	base_sha:        string   `json:"base_sha,omitempty"`,
	head_sha:        string   `json:"head_sha,omitempty"`,
	additions:       int      `json:"additions,omitempty"`,
	deletions:       int      `json:"deletions,omitempty"`,
	files:           []string `json:"files,omitempty"`,
	ci_state:        string   `json:"ci_state,omitempty"`,
	review_decision: string   `json:"review_decision,omitempty"`,
	revert:          bool     `json:"revert,omitempty"`,
	reverts_sha:     string   `json:"reverts_sha,omitempty"`,
	expires_at:      i64      `json:"expires_at,omitempty"`,
}

Atlas_Wire_Loop_Merge_Confirm :: struct {
	ok:              bool   `json:"ok"`,
	status:          string `json:"status"`, // merged | refused | ambiguous
	merged_sha:      string `json:"merged_sha,omitempty"`,
	reason:          string `json:"reason,omitempty"`,
	continue_on_mac: bool   `json:"continue_on_mac,omitempty"`,
}
