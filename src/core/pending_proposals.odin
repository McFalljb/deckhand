package core

// Pending Review Proposal Inbox Queue.
//
// Persistent bounded store at <data_dir>/metrics/pending-proposals.json
// (0600, O_NOFOLLOW, atomic rename, jsonguard, max 200 entries), with an in-memory
// mutex-guarded cached count `pending_proposals_count_fast()` (ZERO disk I/O on
// core_tick) and startup hydrate `pending_proposals_refresh()`.
//
// In Balanced and Strict modes, end-of-session review proposals (memory notes & skills)
// are staged here (deduped by signature + kind + scope_key) instead of auto-applying.
// Local users approve (`proposal_approve`, optionally editing scope) or dismiss
// (`proposal_dismiss`, optionally remembering the rejection in rejected-proposals.json).

import "base:runtime"
import "core:crypto"
import "core:crypto/sha2"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:path/filepath"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:time"

// ---- commands ----

Proposal_List :: struct {
	brief: bool `cmd:"omit"`,
	limit: int  `cmd:"omit,nonneg,max=200"`,
}

Proposal_Approve :: struct {
	id:              string,
	scope_projects:  string `cmd:"omit,red=bytes"`,
	scope_harnesses: string `cmd:"omit"`,
	scope_models:    string `cmd:"omit"`,
	target:          string `cmd:"omit"`, // "", "recall", "loaded", "user", "memory"
	base_hash:       string `cmd:"omit"`, // SHA-256 hash pin for additive skill patch approval
	patch_review:    string `cmd:"omit,log=bytes,full"`, // echo proposal_list for a Case-linked skill patch
}

Proposal_Dismiss :: struct {
	id:       string,
	remember: bool   `cmd:"omit"`,
	reason:   string `cmd:"omit,red=bytes"`,
}

// ---- constants & types ----

PENDING_PROPOSALS_MAX_ENTRIES :: 200
PENDING_PROPOSALS_MAX_BYTES :: 2 * 1024 * 1024
PENDING_PROPOSAL_CUSTOM_CMD_MAX_BYTES :: 64 * 1024

Pending_Proposal :: struct {
	id:                   string,
	kind:                 string, // v1: "memory" | "skill" | "policy" | "customization" | "subagent_profile"; v2: "skill_patch" | "rule_proposal" | "triggered_lesson" | "hygiene_cleanup" | "agents_md_promo" | "fix_brief"
	case_id:              string, // optional linked Atlas_Case ID (case_<tag>_<12hex>)
	signature:            string,
	scope_key:            string,
	scope_projects:       string, // CSV (narrowest default: canonical project_root)
	scope_harnesses:      string, // CSV (e.g. "pi")
	scope_models:         string, // CSV (e.g. normalized model)
	session_id:           string,
	project_tag:          string,
	summary:              string,
	why:                  string,
	// kind == "memory" | "triggered_lesson"
	mem_text:             string,
	mem_kind:             string,
	mem_target:           string, // "recall" | "user" | "memory" (default "recall")
	mem_refs:             string, // optional comma-separated verifiable L2 citations (sess_<16hex>[#...])
	supersedes_id:        string, // optional existing mem_... id to supersede
	// review metadata (all kinds)
	suggested_scope:      string, // "global" | "project" | "" (advisory hint only)
	seen_sessions:        int,    // defaults to 1; bumped on distinct-session consolidation
	seen_session_ids:     string, // compact CSV of up to 16 seen session IDs (prevents same-session double counting)
	similar_to:           string, // core-computed same-polarity overlap warning
	conflict_note:        string, // core-computed opposite-polarity warning
	// kind == "skill" | "skill_patch"
	skill_name:           string,
	skill_description:    string,
	skill_body:           string,
	skill_evidence:       string,
	skill_op:             string, // "" for new-skill add, "append_step" | "append_recovery" for additive skill edit
	skill_patch_text:     string,
	skill_base_version:   int,
	skill_base_hash:      string, // SHA-256 hex of trimmed base body
	patch_attempt:        string, // private; a spent review, never permission to write again
	// kind == "policy"
	policy_kind:          string,
	policy_rule:          string,
	policy_threshold:     int,
	policy_shadow_mode:   bool,
	policy_shadow_days:   int,
	check_total_sessions: int,
	check_would_fire:     int,
	check_enough_data:    bool,
	check_summary:        string,
	// kind == "customization" (safety-dial-gated agent customization request)
	custom_cmd_type:      string,
	custom_cmd_json:      string,
	// kind == "subagent_profile" (Atlas-proposed update to <notes_root>/instructions/agents/<slug>.md)
	profile_slug:          string,
	profile_op:            string, // "append_guidance" | "replace_text" | "set_metadata"
	profile_text:          string,
	profile_expected_hash: string,
	profile_model:         string,
	profile_thinking:      string,
	// v2 kind == "rule_proposal"
	rule_text:             string,
	rule_target:           string, // e.g. "global:AGENTS.md" | "project:AGENTS.md"
	rule_id:               string, // optional staged instruction-rules.json proposal_id
	rule_project_root:     string,
	rule_safety_loosening: bool,
	// v2 kind == "triggered_lesson"
	trigger_kind:          string, // "err_sig" | "op_class" | "path_glob"
	trigger_key:           string, // exact non-generic key
	// v2 kind == "hygiene_cleanup"
	cleanup_op:            string, // "dedup_merge" | "archive_stale" | "migrate_recall"
	cleanup_targets:       [dynamic]string,
	cleanup_replacement:   string,
	cleanup_preview:       string,
	cleanup_items:         [dynamic]string, // PR 6 additive per-item actions "<action>:<id>:<version>:<arg>" (curator_sweep.odin)
	// v2 kind == "agents_md_promo"
	promo_project_root:    string,
	promo_expected_digest: string,
	promo_diff_preview:    string,
	promo_mem_ids:         [dynamic]string,
	// v2 kind == "fix_brief"
	fix_target_kind:       string,
	fix_target_name:       string,
	fix_origin_project_id: u64,
	fix_core_stamped:      bool,
	fix_unverified_source: bool,
	fix_cause:             string,
	fix_evidence_refs:     [dynamic]string,
	fix_suggested_data:    string,
	// Forward-compatible preservation of unknown future v2 payload JSON on round-trip
	raw_payload_json:      string,
	// pattern synthesis origin metadata
	is_pattern:           bool,
	cluster_sig:          string,
	created_ts:           i64,
}

@(private = "file")
Pending_Proposals_Cache :: struct {
	meta:    Learning_Store_Cache,
	entries: [dynamic]Pending_Proposal,
}

@(private = "file")
pending_proposals_mu: sync.Mutex
@(private = "file")
pending_patch_decisions: [dynamic]string // ids borrowed until approval/dismissal returns; under pending_proposals_mu
@(private = "file")
pending_proposals_count_cached: int
@(private = "file")
pending_proposals_cache: Pending_Proposals_Cache
@(private = "file")
pending_proposals_disk_reads: int // test-observable counter
@(private = "file")
pending_proposals_disk_writes: int // test-observable counter

@(private = "package")
pending_proposals_io_counts_for_test :: proc() -> (reads, writes: int) {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	return pending_proposals_disk_reads, pending_proposals_disk_writes
}

@(private = "package")
pending_proposals_reset_cache_for_test :: proc() {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	pending_proposals_cache.meta.valid = false
	pending_proposals_disk_reads = 0
	pending_proposals_disk_writes = 0
}

@(private = "package")
pending_proposals_reset_count_for_test :: proc() {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	pending_proposals_count_cached = 0
	pending_proposals_cache.meta.valid = false
	pending_proposals_disk_reads = 0
	pending_proposals_disk_writes = 0
}

// Pure read-only structural invariants over staged/loaded pending proposals, cache state,
// and Case-linked skill patch bindings (zero disk I/O, zero state mutation, temp_allocator scratch only).
@(private = "package")
pending_proposals_store_check :: proc(
	entries: []Pending_Proposal,
	check_known_kinds := false,
	check_unique_ids := true,
	strict_normalized := true,
	canaries: []string = nil,
) -> string {
	if len(entries) > PENDING_PROPOSALS_MAX_ENTRIES do return "pending proposals exceed max entries"
	seen_ids := make(map[string]bool, len(entries), context.temp_allocator)
	for p, i in entries {
		if p.id == "" || p.kind == "" || p.signature == "" {
			return "proposal missing required id, kind, or signature"
		}
		if check_known_kinds && !proposal_is_known_kind(p.kind) {
			return "unknown proposal kind"
		}
		if check_unique_ids {
			if seen_ids[p.id] do return "duplicate proposal id"
			seen_ids[p.id] = true
		}
		if p.seen_sessions < 1 do return "proposal seen_sessions must be >= 1"
		if p.created_ts < 0 do return "proposal created_ts must be >= 0"
		if len(p.custom_cmd_json) > PENDING_PROPOSAL_CUSTOM_CMD_MAX_BYTES {
			return "customization payload exceeds byte limit"
		}
		if p.kind == "memory" && p.mem_target == "" {
			return "memory proposal missing mem_target"
		}
		if (p.kind == "memory" || p.kind == "triggered_lesson") && p.mem_refs != "" {
			ref_count := 0
			rem := p.mem_refs
			for tok in strings.split_iterator(&rem, ",") {
				t := strings.trim_space(tok)
				if t == "" do continue
				if !memory_ref_ok(t) do return "proposal contains invalid mem_ref"
				ref_count += 1
				if ref_count > MEMORY_REFS_MAX_RECALL do return "proposal mem_refs exceed cap"
			}
		}
		switch p.kind {
		case "triggered_lesson":
			if _, ok := memory_normalize_trigger_kind(p.trigger_kind); !ok {
				return "triggered_lesson has invalid trigger_kind"
			}
			if !memory_trigger_valid(p.trigger_kind, strings.trim_space(p.trigger_key)) {
				return "triggered_lesson has invalid or generic trigger_key"
			}
		case "rule_proposal":
			if strict_normalized && proposal_rule_text_loosens_safety(p.rule_text) && !p.rule_safety_loosening {
				return "rule_proposal safety_loosening flag mismatch"
			}
		case "subagent_profile":
			if subagent_proposal_text_has_frontmatter(p.profile_text) {
				return "subagent_profile text contains YAML frontmatter"
			}
		case "hygiene_cleanup":
			if len(p.cleanup_targets) > 64 || len(p.cleanup_items) > 128 {
				return "hygiene_cleanup targets or items exceed cap"
			}
		case "agents_md_promo":
			if len(p.promo_mem_ids) > 64 {
				return "agents_md_promo mem_ids exceed cap"
			}
		case "fix_brief":
			if p.fix_core_stamped && p.fix_unverified_source {
				return "fix_brief cannot be both core_stamped and unverified_source"
			}
			if p.fix_unverified_source && p.fix_origin_project_id != 0 {
				return "unverified fix_brief must have zero origin_project_id"
			}
			if strict_normalized && !p.fix_core_stamped && p.fix_origin_project_id != 0 {
				return "unstamped fix_brief must have zero origin_project_id"
			}
			if len(p.fix_evidence_refs) > ATLAS_CASES_MAX_EVIDENCE_REFS {
				return "fix_brief evidence_refs exceed cap"
			}
			for fr in p.fix_evidence_refs {
				if !memory_ref_ok(fr) do return "fix_brief contains invalid evidence_ref"
			}
		}
		if proposal_is_skill_patch(p) {
			if _, conflict := proposal_patch_match(p, entries, i); conflict {
				return "conflicting skill patches in pending store"
			}
			if p.patch_attempt != "" && p.patch_attempt != "invalid" {
				parts := strings.split(p.patch_attempt, ":", context.temp_allocator)
				if len(parts) != 3 do return "malformed patch_attempt format"
				if cid, ok := strconv.parse_u64(parts[0]); !ok || cid == 0 {
					return "patch_attempt has invalid change_id"
				}
				if len(parts[1]) != 64 || len(parts[2]) != 64 {
					return "patch_attempt has invalid hash length"
				}
			}
		}
		for c in canaries {
			if c == "" do continue
			for fld in ([8]string{
				p.summary,
				p.why,
				p.mem_text,
				p.cleanup_replacement,
				p.cleanup_preview,
				p.rule_text,
				p.fix_cause,
				p.fix_suggested_data,
			}) {
				if strings.contains(fld, c) do return "proposal leaked canary"
			}
		}
	}
	return ""
}

@(private = "package")
pending_proposals_cache_check :: proc(strict_normalized := false) -> string {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	if len(pending_patch_decisions) != 0 do return "dangling pending patch decision reservation"
	if pending_proposals_count_cached < 0 || pending_proposals_count_cached > PENDING_PROPOSALS_MAX_ENTRIES {
		return "cached proposal count out of bounds"
	}
	if pending_proposals_cache.meta.valid {
		if pending_proposals_count_cached != len(pending_proposals_cache.entries) {
			return "cached proposal count disagrees with cache entries"
		}
		return pending_proposals_store_check(pending_proposals_cache.entries[:], strict_normalized = strict_normalized)
	}
	return ""
}

@(private = "package")
pending_proposals_patch_binding_check :: proc(entries: []Pending_Proposal, cases: []Atlas_Case) -> string {
	if why := pending_proposals_store_check(entries); why != "" do return why
	seen_links := make(map[string]bool, len(cases), context.temp_allocator)
	for c in cases {
		if c.linked_proposal_id == "" do continue
		if seen_links[c.linked_proposal_id] do return "duplicate linked_proposal_id across cases"
		seen_links[c.linked_proposal_id] = true
	}
	for p in entries {
		if !proposal_is_skill_patch(p) || p.case_id == "" do continue
		for c in cases {
			if c.linked_proposal_id == p.id && c.case_id != p.case_id {
				return "case linked_proposal_id mismatches proposal case_id"
			}
			if c.case_id == p.case_id {
				if c.source_kind == "skill_friction" && c.target_kind != "skill" {
					return "skill_friction case must target skill"
				}
				if c.target_kind == "skill" && c.target_name != "" && p.skill_name != "" && c.target_name != p.skill_name {
					return "case target_name mismatches skill patch skill_name"
				}
			}
		}
	}
	return ""
}

@(private = "file")
pending_proposal_clone :: proc(p: Pending_Proposal, a: runtime.Allocator) -> Pending_Proposal {
	out := p
	out.id = strings.clone(p.id, a)
	out.kind = strings.clone(p.kind, a)
	out.case_id = strings.clone(p.case_id, a)
	out.signature = strings.clone(p.signature, a)
	out.scope_key = strings.clone(p.scope_key, a)
	out.scope_projects = strings.clone(p.scope_projects, a)
	out.scope_harnesses = strings.clone(p.scope_harnesses, a)
	out.scope_models = strings.clone(p.scope_models, a)
	out.session_id = strings.clone(p.session_id, a)
	out.project_tag = strings.clone(p.project_tag, a)
	out.summary = strings.clone(p.summary, a)
	out.why = strings.clone(p.why, a)
	out.mem_text = strings.clone(p.mem_text, a)
	out.mem_kind = strings.clone(p.mem_kind, a)
	out.mem_target = strings.clone(p.mem_target, a)
	out.mem_refs = strings.clone(p.mem_refs, a)
	out.supersedes_id = strings.clone(p.supersedes_id, a)
	out.suggested_scope = strings.clone(p.suggested_scope, a)
	out.seen_session_ids = strings.clone(p.seen_session_ids, a)
	out.similar_to = strings.clone(p.similar_to, a)
	out.conflict_note = strings.clone(p.conflict_note, a)
	out.skill_name = strings.clone(p.skill_name, a)
	out.skill_description = strings.clone(p.skill_description, a)
	out.skill_body = strings.clone(p.skill_body, a)
	out.skill_evidence = strings.clone(p.skill_evidence, a)
	out.skill_op = strings.clone(p.skill_op, a)
	out.skill_patch_text = strings.clone(p.skill_patch_text, a)
	out.skill_base_hash = strings.clone(p.skill_base_hash, a)
	out.patch_attempt = strings.clone(p.patch_attempt, a)
	out.policy_kind = strings.clone(p.policy_kind, a)
	out.policy_rule = strings.clone(p.policy_rule, a)
	out.check_summary = strings.clone(p.check_summary, a)
	out.custom_cmd_type = strings.clone(p.custom_cmd_type, a)
	out.custom_cmd_json = strings.clone(p.custom_cmd_json, a)
	out.profile_slug = strings.clone(p.profile_slug, a)
	out.profile_op = strings.clone(p.profile_op, a)
	out.profile_text = strings.clone(p.profile_text, a)
	out.profile_expected_hash = strings.clone(p.profile_expected_hash, a)
	out.profile_model = strings.clone(p.profile_model, a)
	out.profile_thinking = strings.clone(p.profile_thinking, a)
	out.rule_text = strings.clone(p.rule_text, a)
	out.rule_target = strings.clone(p.rule_target, a)
	out.rule_id = strings.clone(p.rule_id, a)
	out.rule_project_root = strings.clone(p.rule_project_root, a)
	out.trigger_kind = strings.clone(p.trigger_kind, a)
	out.trigger_key = strings.clone(p.trigger_key, a)
	out.cleanup_op = strings.clone(p.cleanup_op, a)
	out.cleanup_targets = make([dynamic]string, 0, len(p.cleanup_targets), a)
	for ct in p.cleanup_targets do append(&out.cleanup_targets, strings.clone(ct, a))
	out.cleanup_replacement = strings.clone(p.cleanup_replacement, a)
	out.cleanup_preview = strings.clone(p.cleanup_preview, a)
	out.cleanup_items = make([dynamic]string, 0, len(p.cleanup_items), a)
	for ci in p.cleanup_items do append(&out.cleanup_items, strings.clone(ci, a))
	out.promo_project_root = strings.clone(p.promo_project_root, a)
	out.promo_expected_digest = strings.clone(p.promo_expected_digest, a)
	out.promo_diff_preview = strings.clone(p.promo_diff_preview, a)
	out.promo_mem_ids = make([dynamic]string, 0, len(p.promo_mem_ids), a)
	for mid in p.promo_mem_ids do append(&out.promo_mem_ids, strings.clone(mid, a))
	out.fix_target_kind = strings.clone(p.fix_target_kind, a)
	out.fix_target_name = strings.clone(p.fix_target_name, a)
	out.fix_cause = strings.clone(p.fix_cause, a)
	out.fix_evidence_refs = make([dynamic]string, 0, len(p.fix_evidence_refs), a)
	for fr in p.fix_evidence_refs do append(&out.fix_evidence_refs, strings.clone(fr, a))
	out.fix_suggested_data = strings.clone(p.fix_suggested_data, a)
	out.raw_payload_json = strings.clone(p.raw_payload_json, a)
	out.cluster_sig = strings.clone(p.cluster_sig, a)
	return out
}

@(private = "file")
pending_proposals_cache_store_locked :: proc(file: Learning_Store_File, src: []Pending_Proposal) {
	ca := learning_store_cache_reset(&pending_proposals_cache.meta, file)
	pending_proposals_cache.entries = make([dynamic]Pending_Proposal, 0, len(src), ca)
	for p in src {
		append(&pending_proposals_cache.entries, pending_proposal_clone(p, ca))
	}
	pending_proposals_cache.meta.valid = true
}

// Fast in-memory count of pending review proposals (ZERO disk I/O — safe for core_tick).
pending_proposals_count_fast :: proc() -> int {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	return pending_proposals_count_cached
}

// Reloads pending-proposals.json (updating the cached count) and returns the count.
// Called at startup (main.odin, serve.odin) and by atlas_overview.
pending_proposals_refresh :: proc() -> int {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	entries, err := pending_proposals_load_locked(context.temp_allocator)
	if err != "" do return pending_proposals_count_cached
	pending_proposals_count_cached = len(entries)
	return pending_proposals_count_cached
}

// Returns a snapshot of currently pending proposals (uses mtime-validated cache).
@(private = "package")
pending_proposals_snapshot :: proc(allocator := context.temp_allocator) -> (entries: [dynamic]Pending_Proposal, err: string) {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	return pending_proposals_load_locked(allocator)
}

// ---- deterministic signatures & scope keys ----

@(private = "file")
proposal_norm_text :: proc(s: string) -> string {
	low := strings.to_lower(strings.trim_space(s), context.temp_allocator)
	if low == "" do return ""
	b := strings.builder_make(context.temp_allocator)
	in_ws := false
	for i in 0 ..< len(low) {
		ch := low[i]
		if ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n' {
			if !in_ws && strings.builder_len(b) > 0 {
				strings.write_byte(&b, ' ')
				in_ws = true
			}
		} else {
			strings.write_byte(&b, ch)
			in_ws = false
		}
	}
	return strings.trim_space(strings.to_string(b))
}

@(private = "package")
proposal_hash_hex16 :: proc(parts: []string, allocator := context.temp_allocator) -> string {
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	sep := [1]u8{0}
	for p, i in parts {
		if i > 0 do sha2.update(&ctx, sep[:])
		sha2.update(&ctx, transmute([]u8)p)
	}
	digest: [32]u8
	sha2.final(&ctx, digest[:])
	hex_chars := "0123456789abcdef"
	buf: [16]u8
	for i in 0 ..< 8 {
		buf[i * 2] = hex_chars[digest[i] >> 4]
		buf[i * 2 + 1] = hex_chars[digest[i] & 0x0f]
	}
	return strings.clone(string(buf[:]), allocator)
}

// Deterministic core-computed signature for a memory proposal.
proposal_memory_signature :: proc(mem_kind, mem_text: string, allocator := context.temp_allocator) -> string {
	k := strings.to_lower(strings.trim_space(mem_kind), context.temp_allocator)
	if k == "" do k = "lesson"
	t := proposal_norm_text(mem_text)
	h := proposal_hash_hex16({"memory", k, t}, context.temp_allocator)
	return fmt.aprintf("mem_%s", h, allocator = allocator)
}

// Deterministic core-computed signature for a skill proposal (keyed on canonical skill slug).
proposal_skill_signature :: proc(skill_name, skill_description: string, allocator := context.temp_allocator) -> string {
	n := strings.to_lower(strings.trim_space(skill_name), context.temp_allocator)
	key_part := n != "" ? n : proposal_norm_text(skill_description)
	h := proposal_hash_hex16({"skill", key_part}, context.temp_allocator)
	return fmt.aprintf("skl_%s", h, allocator = allocator)
}

// Deterministic core-computed signature for an additive skill patch proposal (distinct per slug + op + normalized text).
proposal_skill_patch_signature :: proc(slug, op, text: string, allocator := context.temp_allocator) -> string {
	s := strings.to_lower(strings.trim_space(slug), context.temp_allocator)
	o := strings.to_lower(strings.trim_space(op), context.temp_allocator)
	t := proposal_norm_text(text)
	h := proposal_hash_hex16({"skill_patch", s, o, t}, context.temp_allocator)
	return fmt.aprintf("skp_%s", h, allocator = allocator)
}

// Deterministic core-computed signature for a subagent_profile proposal.
proposal_subagent_profile_signature :: proc(slug, op, text, model, thinking: string, allocator := context.temp_allocator) -> string {
	s := strings.to_lower(strings.trim_space(slug), context.temp_allocator)
	o := strings.to_lower(strings.trim_space(op), context.temp_allocator)
	t := proposal_norm_text(text)
	m := strings.to_lower(strings.trim_space(model), context.temp_allocator)
	th := strings.to_lower(strings.trim_space(thinking), context.temp_allocator)
	h := proposal_hash_hex16({"subagent_profile", s, o, t, m, th}, context.temp_allocator)
	return fmt.aprintf("subp_%s", h, allocator = allocator)
}

proposal_is_v2_kind :: proc(kind: string) -> bool {
	switch kind {
	case "skill_patch", "rule_proposal", "triggered_lesson", "hygiene_cleanup", "agents_md_promo", "fix_brief":
		return true
	}
	return false
}

proposal_is_known_kind :: proc(kind: string) -> bool {
	switch kind {
	case "memory", "skill", "policy", "customization", "subagent_profile":
		return true
	}
	return proposal_is_v2_kind(kind)
}

// A v2 patch is still a patch without an op. Only a legacy skill with an empty
// op is a new skill; leave malformed ops to patch validation.
@(private = "file")
proposal_is_skill_patch :: proc(p: Pending_Proposal) -> bool {
	return p.kind == "skill_patch" || (p.kind == "skill" && p.skill_op != "")
}

@(private = "file")
proposal_counts_for_quality :: proc(kind: string) -> bool {
	switch kind {
	case "memory", "skill", "skill_patch", "rule_proposal", "triggered_lesson", "hygiene_cleanup", "agents_md_promo", "fix_brief":
		return true
	}
	return false
}

// Validates a v2 triggered_lesson payload with the ONE trigger contract shared with Recall's
// on-disk `trigger:<kind>=<key>` header (memory_trigger_valid: err_sig | op_class | path_glob,
// safe printable ASCII key of 2..MEMORY_TRIGGER_KEY_MAX bytes, never a bare generic token) plus
// the write scan on the lesson text.
proposal_validate_triggered_lesson :: proc(trigger_kind, trigger_key, mem_text: string) -> string {
	if _, ok := memory_normalize_trigger_kind(trigger_kind); !ok {
		return "triggered_lesson trigger_kind must be err_sig, op_class, or path_glob"
	}
	key := strings.trim_space(trigger_key)
	if !memory_trigger_valid(trigger_kind, key) {
		return fmt.tprintf("triggered_lesson trigger_key %q is invalid or too generic (2..%d safe ASCII bytes, not a bare generic token)", cut_utf8(key, 64), MEMORY_TRIGGER_KEY_MAX)
	}
	if strings.trim_space(mem_text) == "" do return "triggered_lesson mem_text is empty"
	if serr := memory_scan_write_text(mem_text); serr != "" {
		return fmt.tprintf("triggered_lesson mem_text rejected: %s", serr)
	}
	return ""
}

proposal_rule_signature :: proc(rule_target, rule_text: string, allocator := context.temp_allocator) -> string {
	t := strings.to_lower(strings.trim_space(rule_target), context.temp_allocator)
	b := proposal_norm_text(rule_text)
	h := proposal_hash_hex16({"rule_proposal", t, b}, context.temp_allocator)
	return fmt.aprintf("rul_%s", h, allocator = allocator)
}

proposal_triggered_lesson_signature :: proc(trigger_kind, trigger_key, mem_text: string, allocator := context.temp_allocator) -> string {
	tk := strings.to_lower(strings.trim_space(trigger_kind), context.temp_allocator)
	k := strings.to_lower(strings.trim_space(trigger_key), context.temp_allocator)
	t := proposal_norm_text(mem_text)
	h := proposal_hash_hex16({"triggered_lesson", tk, k, t}, context.temp_allocator)
	return fmt.aprintf("trg_%s", h, allocator = allocator)
}

proposal_hygiene_signature :: proc(cleanup_op: string, targets: []string, allocator := context.temp_allocator) -> string {
	op := strings.to_lower(strings.trim_space(cleanup_op), context.temp_allocator)
	sorted := make([dynamic]string, 0, len(targets), context.temp_allocator)
	for tgt in targets do append(&sorted, strings.trim_space(tgt))
	slice.sort(sorted[:])
	h := proposal_hash_hex16({"hygiene_cleanup", op, strings.join(sorted[:], ",", context.temp_allocator)}, context.temp_allocator)
	return fmt.aprintf("hyg_%s", h, allocator = allocator)
}

proposal_agents_md_promo_signature :: proc(project_root, digest: string, allocator := context.temp_allocator) -> string {
	pr := scope_canonical_project(project_root, context.temp_allocator)
	h := proposal_hash_hex16({"agents_md_promo", pr, strings.trim_space(digest)}, context.temp_allocator)
	return fmt.aprintf("amd_%s", h, allocator = allocator)
}

proposal_fix_brief_signature :: proc(case_id, target_kind, target_name: string, allocator := context.temp_allocator) -> string {
	cid := strings.trim_space(case_id)
	tk := strings.to_lower(strings.trim_space(target_kind), context.temp_allocator)
	tn := strings.to_lower(strings.trim_space(target_name), context.temp_allocator)
	h := proposal_hash_hex16({"fix_brief", cid, tk, tn}, context.temp_allocator)
	return fmt.aprintf("fix_%s", h, allocator = allocator)
}

// Deterministic canonical scope key from (scope_projects, scope_harnesses, scope_models) CSVs.
// Returns "" when all three axes are empty/global.
proposal_scope_key :: proc(scope_projects, scope_harnesses, scope_models: string, allocator := context.temp_allocator) -> string {
	sc, err := scope_parse_csv_fields(scope_projects, scope_harnesses, scope_models, context.temp_allocator)
	if err != "" || sc.invalid {
		return fmt.aprintf("raw:%s|%s|%s", strings.trim_space(scope_projects), strings.trim_space(scope_harnesses), strings.trim_space(scope_models), allocator = allocator)
	}
	if len(sc.projects) == 0 && len(sc.harnesses) == 0 && len(sc.models) == 0 {
		return ""
	}
	ps := make([dynamic]string, 0, len(sc.projects), context.temp_allocator)
	for p in sc.projects do append(&ps, scope_canonical_project(p, context.temp_allocator))
	slice.sort(ps[:])

	hs := make([dynamic]string, 0, len(sc.harnesses), context.temp_allocator)
	for h in sc.harnesses do append(&hs, scope_normalize_harness(h))
	slice.sort(hs[:])

	ms := make([dynamic]string, 0, len(sc.models), context.temp_allocator)
	for m in sc.models do append(&ms, scope_normalize_model(m, context.temp_allocator))
	slice.sort(ms[:])

	return fmt.aprintf(
		"p=%s|h=%s|m=%s",
		strings.join(ps[:], ",", context.temp_allocator),
		strings.join(hs[:], ",", context.temp_allocator),
		strings.join(ms[:], ",", context.temp_allocator),
		allocator = allocator,
	)
}

// Formats an inline `[scope: ...]` tag from validated scope CSVs, or "" if global.
@(private = "package")
proposal_format_inline_scope :: proc(scope_projects, scope_harnesses, scope_models: string) -> string {
	sc, err := scope_parse_csv_fields(scope_projects, scope_harnesses, scope_models, context.temp_allocator)
	if err != "" || sc.invalid do return ""
	if len(sc.projects) == 0 && len(sc.harnesses) == 0 && len(sc.models) == 0 do return ""
	parts := make([dynamic]string, 0, 3, context.temp_allocator)
	if len(sc.projects) > 0 {
		append(&parts, fmt.tprintf("projects=%s", strings.join(sc.projects, ", ", context.temp_allocator)))
	}
	if len(sc.harnesses) > 0 {
		append(&parts, fmt.tprintf("harnesses=%s", strings.join(sc.harnesses, ", ", context.temp_allocator)))
	}
	if len(sc.models) > 0 {
		append(&parts, fmt.tprintf("models=%s", strings.join(sc.models, ", ", context.temp_allocator)))
	}
	return fmt.tprintf("[scope: %s]", strings.join(parts[:], "; ", context.temp_allocator))
}

// ---- path, ID & persistence ----

pending_proposals_path :: proc(allocator := context.temp_allocator) -> string {
	mdir := skills_metrics_dir(context.temp_allocator)
	if mdir == "" do return ""
	return fmt.aprintf("%s/pending-proposals.json", mdir, allocator = allocator)
}

@(private = "file")
pending_proposal_gen_id :: proc(allocator := context.temp_allocator) -> string {
	rnd: [4]u8
	crypto.rand_bytes(rnd[:])
	return fmt.aprintf("prop_%s", string(hex.encode(rnd[:], context.temp_allocator)), allocator = allocator)
}

@(private = "file")
pending_proposals_load_locked :: proc(allocator := context.temp_allocator, fresh := false) -> (entries: [dynamic]Pending_Proposal, err: string) {
	entries = make([dynamic]Pending_Proposal, allocator)
	path := pending_proposals_path(context.temp_allocator)
	if path == "" do return entries, "metrics directory unavailable"

	file, is_sym := learning_store_stat(path)
	if !fresh && !is_sym && pending_proposals_cache.meta.valid && pending_proposals_cache.meta.file == file {
		for p in pending_proposals_cache.entries {
			append(&entries, pending_proposal_clone(p, allocator))
		}
		pending_proposals_count_cached = len(entries)
		return entries, ""
	}

	pending_proposals_disk_reads += 1
	root, empty, rerr := learning_store_read(path, "pending-proposals.json", PENDING_PROPOSALS_MAX_BYTES)
	if rerr != "" do return entries, rerr
	if empty {
		pending_proposals_count_cached = 0
		pending_proposals_cache_store_locked(file, entries[:])
		return entries, ""
	}
	arr, aok := root["proposals"].(json.Array)
	if !aok do return entries, "pending-proposals.json missing proposals array"

	for item in arr {
		if len(entries) >= PENDING_PROPOSALS_MAX_ENTRIES do break
		o, ok := item.(json.Object)
		if !ok do continue
		id, _ := o["id"].(json.String)
		kind, _ := o["kind"].(json.String)
		sig, _ := o["signature"].(json.String)
		if id == "" || kind == "" || sig == "" do continue
		str_of :: proc(o: json.Object, k: string, alloc: runtime.Allocator) -> string {
			if s, ok := o[k].(json.String); ok do return strings.clone(string(s), alloc)
			return ""
		}
		int_of :: proc(o: json.Object, k: string) -> int {
			#partial switch tv in o[k] {
			case json.Integer: return int(tv)
			case json.Float:   return int(tv)
			}
			return 0
		}
		bool_of :: proc(o: json.Object, k: string) -> bool {
			if b, ok := o[k].(json.Boolean); ok do return bool(b)
			return false
		}
		u64_of :: proc(o: json.Object, k: string) -> u64 {
			#partial switch tv in o[k] {
			case json.Integer: return tv > 0 ? u64(tv) : 0
			case json.Float:   return tv > 0 ? u64(tv) : 0
			}
			return 0
		}
		str_arr_of :: proc(o: json.Object, k: string, alloc: runtime.Allocator, validate_ref := false, max_n := 64) -> [dynamic]string {
			out := make([dynamic]string, alloc)
			if arr, ok := o[k].(json.Array); ok {
				for v in arr {
					if len(out) >= max_n do break
					if s, sok := v.(json.String); sok {
						t := strings.trim_space(string(s))
						if t == "" do continue
						if validate_ref && !memory_ref_ok(t) do continue
						append(&out, strings.clone(t, alloc))
					}
				}
			}
			return out
		}
		cts: i64 = 0
		#partial switch tv in o["created_ts"] {
		case json.Integer: cts = i64(tv)
		case json.Float:   cts = i64(tv)
		}
		mem_target := str_of(o, "mem_target", allocator)
		if string(kind) == "memory" && mem_target == "" {
			mem_target = strings.clone("recall", allocator)
		}
		seen_sessions := int_of(o, "seen_sessions")
		if seen_sessions <= 0 do seen_sessions = 1
		sess_id := str_of(o, "session_id", allocator)
		seen_sids := str_of(o, "seen_session_ids", allocator)
		if seen_sids == "" && sess_id != "" {
			seen_sids = strings.clone(sess_id, allocator)
		}

		np := Pending_Proposal{
			id                    = strings.clone(string(id), allocator),
			kind                  = strings.clone(string(kind), allocator),
			case_id               = str_of(o, "case_id", allocator),
			signature             = strings.clone(string(sig), allocator),
			scope_key             = str_of(o, "scope_key", allocator),
			scope_projects        = str_of(o, "scope_projects", allocator),
			scope_harnesses       = str_of(o, "scope_harnesses", allocator),
			scope_models          = str_of(o, "scope_models", allocator),
			session_id            = sess_id,
			project_tag           = str_of(o, "project_tag", allocator),
			summary               = str_of(o, "summary", allocator),
			why                   = str_of(o, "why", allocator),
			mem_text              = str_of(o, "mem_text", allocator),
			mem_kind              = str_of(o, "mem_kind", allocator),
			mem_target            = mem_target,
			mem_refs              = memory_clean_refs_csv(str_of(o, "mem_refs", context.temp_allocator), MEMORY_REFS_MAX_RECALL, allocator),
			supersedes_id         = str_of(o, "supersedes_id", allocator),
			suggested_scope       = str_of(o, "suggested_scope", allocator),
			seen_sessions         = seen_sessions,
			seen_session_ids      = seen_sids,
			similar_to            = str_of(o, "similar_to", allocator),
			conflict_note         = str_of(o, "conflict_note", allocator),
			skill_name            = str_of(o, "skill_name", allocator),
			skill_description     = str_of(o, "skill_description", allocator),
			skill_body            = str_of(o, "skill_body", allocator),
			skill_evidence        = str_of(o, "skill_evidence", allocator),
			skill_op              = str_of(o, "skill_op", allocator),
			skill_patch_text      = str_of(o, "skill_patch_text", allocator),
			skill_base_version    = int_of(o, "skill_base_version"),
			skill_base_hash       = str_of(o, "skill_base_hash", allocator),
			patch_attempt         = str_of(o, "patch_attempt", allocator),
			policy_kind           = str_of(o, "policy_kind", allocator),
			policy_rule           = str_of(o, "policy_rule", allocator),
			policy_threshold      = int_of(o, "policy_threshold"),
			policy_shadow_mode    = bool_of(o, "policy_shadow_mode"),
			policy_shadow_days    = int_of(o, "policy_shadow_days"),
			check_total_sessions  = int_of(o, "check_total_sessions"),
			check_would_fire      = int_of(o, "check_would_fire"),
			check_enough_data     = bool_of(o, "check_enough_data"),
			check_summary         = str_of(o, "check_summary", allocator),
			custom_cmd_type       = str_of(o, "custom_cmd_type", allocator),
			custom_cmd_json       = str_of(o, "custom_cmd_json", allocator),
			profile_slug          = str_of(o, "profile_slug", allocator),
			profile_op            = str_of(o, "profile_op", allocator),
			profile_text          = str_of(o, "profile_text", allocator),
			profile_expected_hash = str_of(o, "profile_expected_hash", allocator),
			profile_model         = str_of(o, "profile_model", allocator),
			profile_thinking      = str_of(o, "profile_thinking", allocator),
			cleanup_targets       = make([dynamic]string, allocator),
			cleanup_items         = make([dynamic]string, allocator),
			promo_mem_ids         = make([dynamic]string, allocator),
			fix_evidence_refs     = make([dynamic]string, allocator),
			is_pattern            = bool_of(o, "is_pattern"),
			cluster_sig           = str_of(o, "cluster_sig", allocator),
			created_ts            = cts,
		}

		if _, present := o["patch_attempt"]; present && np.patch_attempt == "" {
			np.patch_attempt = "invalid" // a malformed attempt must not become a new decision
		}
		// Parse v2 typed payload object (and preserve unknown future v2 kinds cleanly on round-trip).
		if pv, has_payload := o["payload"]; has_payload {
			if po, pok := pv.(json.Object); pok {
				switch np.kind {
				case "skill_patch":
					if s := str_of(po, "skill_name", allocator); s != "" do np.skill_name = s
					if s := str_of(po, "skill_op", allocator); s != "" do np.skill_op = s
					if s := str_of(po, "skill_patch_text", allocator); s != "" do np.skill_patch_text = s
					if iv := int_of(po, "skill_base_version"); iv > 0 do np.skill_base_version = iv
					if s := str_of(po, "skill_base_hash", allocator); s != "" do np.skill_base_hash = s
				case "rule_proposal":
					np.rule_text = str_of(po, "rule_text", allocator)
					np.rule_target = str_of(po, "rule_target", allocator)
					np.rule_id = str_of(po, "rule_id", allocator)
					np.rule_project_root = str_of(po, "rule_project_root", allocator)
					np.rule_safety_loosening = bool_of(po, "rule_safety_loosening")
				case "triggered_lesson":
					np.trigger_kind = str_of(po, "trigger_kind", allocator)
					np.trigger_key = str_of(po, "trigger_key", allocator)
					if s := str_of(po, "mem_text", allocator); s != "" do np.mem_text = s
					if s := str_of(po, "mem_kind", allocator); s != "" do np.mem_kind = s
					if s := str_of(po, "mem_refs", context.temp_allocator); s != "" {
						np.mem_refs = memory_clean_refs_csv(s, MEMORY_REFS_MAX_RECALL, allocator)
					}
					if s := str_of(po, "project_tag", allocator); s != "" do np.project_tag = s
				case "hygiene_cleanup":
					np.cleanup_op = str_of(po, "cleanup_op", allocator)
					np.cleanup_targets = str_arr_of(po, "cleanup_targets", allocator, false, 64)
					np.cleanup_replacement = str_of(po, "cleanup_replacement", allocator)
					np.cleanup_preview = str_of(po, "cleanup_preview", allocator)
					np.cleanup_items = str_arr_of(po, "cleanup_items", allocator, false, 128)
				case "agents_md_promo":
					np.promo_project_root = str_of(po, "promo_project_root", allocator)
					np.promo_expected_digest = str_of(po, "promo_expected_digest", allocator)
					np.promo_diff_preview = str_of(po, "promo_diff_preview", allocator)
					np.promo_mem_ids = str_arr_of(po, "promo_mem_ids", allocator, false, 64)
				case "fix_brief":
					np.fix_target_kind = str_of(po, "fix_target_kind", allocator)
					np.fix_target_name = str_of(po, "fix_target_name", allocator)
					np.fix_origin_project_id = u64_of(po, "fix_origin_project_id")
					np.fix_core_stamped = bool_of(po, "fix_core_stamped")
					np.fix_unverified_source = bool_of(po, "fix_unverified_source")
					if np.fix_unverified_source {
						np.fix_core_stamped = false
						np.fix_origin_project_id = 0
					}
					np.fix_cause = str_of(po, "fix_cause", allocator)
					np.fix_evidence_refs = str_arr_of(po, "fix_evidence_refs", allocator, true, ATLAS_CASES_MAX_EVIDENCE_REFS)
					np.fix_suggested_data = str_of(po, "fix_suggested_data", allocator)
				case:
					if !proposal_is_known_kind(np.kind) {
						if raw_b, merr := json.marshal(pv, {}, context.temp_allocator); merr == nil {
							np.raw_payload_json = strings.clone(string(raw_b), allocator)
						}
					}
				}
			} else if !proposal_is_known_kind(np.kind) {
				if raw_b, merr := json.marshal(pv, {}, context.temp_allocator); merr == nil {
					np.raw_payload_json = strings.clone(string(raw_b), allocator)
				}
			}
		}
		append(&entries, np)
	}
	pending_proposals_count_cached = len(entries)
	pending_proposals_cache_store_locked(file, entries[:])
	return entries, ""
}

@(private = "file")
proposal_rule_text_loosens_safety :: proc(rule_text: string) -> bool {
	rem := strings.trim_space(rule_text)
	if rem == "" do return false
	lines := make([dynamic]string, 0, 4, context.temp_allocator)
	for ln in strings.split_lines_iterator(&rem) {
		t := strings.trim_space(ln)
		if t != "" do append(&lines, t)
	}
	return rule_detect_safety_loosening(nil, lines[:])
}

@(private = "file")
pending_proposal_write_v2_payload :: proc(b: ^strings.Builder, p: Pending_Proposal) -> bool {
	switch p.kind {
	case "skill_patch":
		strings.write_string(b, `{"skill_name":`); json_quote(b, p.skill_name)
		strings.write_string(b, `,"skill_op":`); json_quote(b, p.skill_op)
		strings.write_string(b, `,"skill_patch_text":`); json_quote(b, p.skill_patch_text)
		fmt.sbprintf(b, `,"skill_base_version":%d`, p.skill_base_version)
		strings.write_string(b, `,"skill_base_hash":`); json_quote(b, p.skill_base_hash)
		strings.write_byte(b, '}')
		return true
	case "rule_proposal":
		eff_loosening := p.rule_safety_loosening || proposal_rule_text_loosens_safety(p.rule_text)
		strings.write_string(b, `{"rule_text":`); json_quote(b, p.rule_text)
		strings.write_string(b, `,"rule_target":`); json_quote(b, p.rule_target)
		strings.write_string(b, `,"rule_id":`); json_quote(b, p.rule_id)
		strings.write_string(b, `,"rule_project_root":`); json_quote(b, p.rule_project_root)
		fmt.sbprintf(b, `,"rule_safety_loosening":%v}`, eff_loosening)
		return true
	case "triggered_lesson":
		strings.write_string(b, `{"trigger_kind":`); json_quote(b, p.trigger_kind)
		strings.write_string(b, `,"trigger_key":`); json_quote(b, p.trigger_key)
		strings.write_string(b, `,"mem_text":`); json_quote(b, p.mem_text)
		strings.write_string(b, `,"mem_kind":`); json_quote(b, p.mem_kind != "" ? p.mem_kind : "lesson")
		strings.write_string(b, `,"mem_refs":`); json_quote(b, memory_clean_refs_csv(p.mem_refs, MEMORY_REFS_MAX_RECALL, context.temp_allocator))
		strings.write_string(b, `,"project_tag":`); json_quote(b, p.project_tag)
		strings.write_byte(b, '}')
		return true
	case "hygiene_cleanup":
		strings.write_string(b, `{"cleanup_op":`); json_quote(b, p.cleanup_op)
		strings.write_string(b, `,"cleanup_targets":[`)
		for ct, i in p.cleanup_targets {
			if i > 0 do strings.write_byte(b, ',')
			json_quote(b, ct)
		}
		strings.write_string(b, `],"cleanup_replacement":`); json_quote(b, redact_secrets(p.cleanup_replacement))
		strings.write_string(b, `,"cleanup_preview":`); json_quote(b, redact_secrets(p.cleanup_preview))
		if len(p.cleanup_items) > 0 {
			strings.write_string(b, `,"cleanup_items":[`)
			for ci, i in p.cleanup_items {
				if i > 0 do strings.write_byte(b, ',')
				json_quote(b, ci)
			}
			strings.write_byte(b, ']')
		}
		strings.write_byte(b, '}')
		return true
	case "agents_md_promo":
		strings.write_string(b, `{"promo_project_root":`); json_quote(b, p.promo_project_root)
		strings.write_string(b, `,"promo_expected_digest":`); json_quote(b, p.promo_expected_digest)
		strings.write_string(b, `,"promo_diff_preview":`); json_quote(b, p.promo_diff_preview)
		strings.write_string(b, `,"promo_mem_ids":[`)
		for mid, i in p.promo_mem_ids {
			if i > 0 do strings.write_byte(b, ',')
			json_quote(b, mid)
		}
		strings.write_string(b, `]}`)
		return true
	case "fix_brief":
		strings.write_string(b, `{"fix_target_kind":`); json_quote(b, p.fix_target_kind)
		strings.write_string(b, `,"fix_target_name":`); json_quote(b, p.fix_target_name)
		eff_pid := p.fix_core_stamped && !p.fix_unverified_source ? p.fix_origin_project_id : 0
		eff_stamped := p.fix_core_stamped && !p.fix_unverified_source
		fmt.sbprintf(b, `,"fix_origin_project_id":%d,"fix_core_stamped":%v,"fix_unverified_source":%v`,
			eff_pid, eff_stamped, !eff_stamped)
		strings.write_string(b, `,"fix_cause":`); json_quote(b, p.fix_cause)
		strings.write_string(b, `,"fix_evidence_refs":[`)
		wrefs := 0
		for fr in p.fix_evidence_refs {
			if !memory_ref_ok(fr) do continue
			if wrefs > 0 do strings.write_byte(b, ',')
			json_quote(b, fr)
			wrefs += 1
			if wrefs >= ATLAS_CASES_MAX_EVIDENCE_REFS do break
		}
		strings.write_string(b, `],"fix_suggested_data":`); json_quote(b, p.fix_suggested_data)
		strings.write_byte(b, '}')
		return true
	}
	if p.raw_payload_json != "" {
		strings.write_string(b, p.raw_payload_json)
		return true
	}
	return false
}

@(private = "file")
pending_proposal_serialize_one :: proc(b: ^strings.Builder, p: Pending_Proposal) {
	strings.write_string(b, `{"id":`); json_quote(b, p.id)
	strings.write_string(b, `,"kind":`); json_quote(b, p.kind)
	if p.case_id != "" {
		strings.write_string(b, `,"case_id":`); json_quote(b, p.case_id)
	}
	if p.patch_attempt != "" {
		strings.write_string(b, `,"patch_attempt":`); json_quote(b, p.patch_attempt)
	}
	strings.write_string(b, `,"signature":`); json_quote(b, p.signature)
	strings.write_string(b, `,"scope_key":`); json_quote(b, p.scope_key)
	strings.write_string(b, `,"scope_projects":`); json_quote(b, p.scope_projects)
	strings.write_string(b, `,"scope_harnesses":`); json_quote(b, p.scope_harnesses)
	strings.write_string(b, `,"scope_models":`); json_quote(b, p.scope_models)
	strings.write_string(b, `,"session_id":`); json_quote(b, p.session_id)
	strings.write_string(b, `,"project_tag":`); json_quote(b, p.project_tag)
	strings.write_string(b, `,"summary":`); json_quote(b, p.summary)
	strings.write_string(b, `,"why":`); json_quote(b, p.why)
	strings.write_string(b, `,"mem_text":`); json_quote(b, p.mem_text)
	strings.write_string(b, `,"mem_kind":`); json_quote(b, p.mem_kind)
	mem_tgt := p.mem_target
	if p.kind == "memory" && mem_tgt == "" do mem_tgt = "recall"
	strings.write_string(b, `,"mem_target":`); json_quote(b, mem_tgt)
	if p.mem_refs != "" {
		clean_refs := memory_clean_refs_csv(p.mem_refs, MEMORY_REFS_MAX_RECALL, context.temp_allocator)
		if clean_refs != "" {
			strings.write_string(b, `,"mem_refs":`); json_quote(b, clean_refs)
		}
	}
	strings.write_string(b, `,"supersedes_id":`); json_quote(b, p.supersedes_id)
	strings.write_string(b, `,"suggested_scope":`); json_quote(b, p.suggested_scope)
	seen := p.seen_sessions > 0 ? p.seen_sessions : 1
	fmt.sbprintf(b, `,"seen_sessions":%d`, seen)
	seen_sids := p.seen_session_ids != "" ? p.seen_session_ids : p.session_id
	strings.write_string(b, `,"seen_session_ids":`); json_quote(b, seen_sids)
	strings.write_string(b, `,"similar_to":`); json_quote(b, p.similar_to)
	strings.write_string(b, `,"conflict_note":`); json_quote(b, p.conflict_note)
	strings.write_string(b, `,"skill_name":`); json_quote(b, p.skill_name)
	strings.write_string(b, `,"skill_description":`); json_quote(b, p.skill_description)
	strings.write_string(b, `,"skill_body":`); json_quote(b, p.skill_body)
	strings.write_string(b, `,"skill_evidence":`); json_quote(b, p.skill_evidence)
	if p.skill_op != "" {
		strings.write_string(b, `,"skill_op":`); json_quote(b, p.skill_op)
		strings.write_string(b, `,"skill_patch_text":`); json_quote(b, p.skill_patch_text)
		fmt.sbprintf(b, `,"skill_base_version":%d`, p.skill_base_version)
		strings.write_string(b, `,"skill_base_hash":`); json_quote(b, p.skill_base_hash)
	}
	strings.write_string(b, `,"policy_kind":`); json_quote(b, p.policy_kind)
	if p.policy_rule != "" {
		strings.write_string(b, `,"policy_rule":`); json_quote(b, p.policy_rule)
	}
	fmt.sbprintf(b, `,"policy_threshold":%d,"check_total_sessions":%d,"check_would_fire":%d,"check_enough_data":%v`, p.policy_threshold, p.check_total_sessions, p.check_would_fire, p.check_enough_data)
	if p.policy_shadow_mode {
		strings.write_string(b, `,"policy_shadow_mode":true`)
	}
	if p.policy_shadow_days > 0 {
		fmt.sbprintf(b, `,"policy_shadow_days":%d`, p.policy_shadow_days)
	}
	strings.write_string(b, `,"check_summary":`); json_quote(b, p.check_summary)
	if p.custom_cmd_type != "" {
		strings.write_string(b, `,"custom_cmd_type":`); json_quote(b, p.custom_cmd_type)
		strings.write_string(b, `,"custom_cmd_json":`); json_quote(b, p.custom_cmd_json)
	}
	if p.kind == "subagent_profile" || p.profile_slug != "" {
		strings.write_string(b, `,"profile_slug":`); json_quote(b, p.profile_slug)
		strings.write_string(b, `,"profile_op":`); json_quote(b, p.profile_op)
		strings.write_string(b, `,"profile_text":`); json_quote(b, p.profile_text)
		strings.write_string(b, `,"profile_expected_hash":`); json_quote(b, p.profile_expected_hash)
		if p.profile_model != "" {
			strings.write_string(b, `,"profile_model":`); json_quote(b, p.profile_model)
		}
		if p.profile_thinking != "" {
			strings.write_string(b, `,"profile_thinking":`); json_quote(b, p.profile_thinking)
		}
	}
	fmt.sbprintf(b, `,"is_pattern":%v`, p.is_pattern)
	strings.write_string(b, `,"cluster_sig":`); json_quote(b, p.cluster_sig)
	if proposal_is_v2_kind(p.kind) || p.raw_payload_json != "" {
		strings.write_string(b, `,"payload":`)
		_ = pending_proposal_write_v2_payload(b, p)
	}
	fmt.sbprintf(b, `,"created_ts":%d}`, p.created_ts)
}

@(private = "file")
pending_proposals_save_locked :: proc(entries: []Pending_Proposal) -> (ok: bool, err: string) {
	path := pending_proposals_path(context.temp_allocator)
	if path == "" do return false, "metrics directory unavailable"
	dir := filepath.dir(path)
	real_dir, derr := memory_ensure_dir_nofollow(dir)
	if derr != "" do return false, derr

	start := len(entries) > PENDING_PROPOSALS_MAX_ENTRIES ? len(entries) - PENDING_PROPOSALS_MAX_ENTRIES : 0
	cand := entries[start:]
	serialized := make([]string, len(cand), context.temp_allocator)
	for p, i in cand {
		eb := strings.builder_make(context.temp_allocator)
		pending_proposal_serialize_one(&eb, p)
		serialized[i] = strings.to_string(eb)
	}

	// Enforce PENDING_PROPOSALS_MAX_BYTES by dropping oldest proposals first so
	// pending-proposals.json can never exceed the load limit.
	header :: `{"version":2,"proposals":[`
	footer :: "]}\n"
	total_bytes := len(header) + len(footer)
	keep_rel := len(serialized)
	for i := len(serialized) - 1; i >= 0; i -= 1 {
		add := len(serialized[i]) + (keep_rel < len(serialized) ? 1 : 0)
		if total_bytes + add > PENDING_PROPOSALS_MAX_BYTES {
			break
		}
		total_bytes += add
		keep_rel = i
	}
	keep_from := start + keep_rel
	kept := len(entries) - keep_from
	for p in entries[:keep_from] {
		if p.patch_attempt != "" || slice.contains(pending_patch_decisions[:], p.id) do return false, "Inbox full: a patch decision is pending"
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, header)
	for i in keep_rel ..< len(serialized) {
		if i > keep_rel do strings.write_byte(&b, ',')
		strings.write_string(&b, serialized[i])
	}
	strings.write_string(&b, footer)
	wok, werr := learning_store_write(&pending_proposals_cache.meta, real_dir, path, strings.to_string(b))
	if wok {
		pending_proposals_disk_writes += 1
		pending_proposals_count_cached = kept
		file, _ := learning_store_stat(path)
		pending_proposals_cache_store_locked(file, entries[keep_from:])
	}
	return wok, werr
}

PENDING_PROPOSAL_MAX_SEEN_SESSION_IDS :: 16

@(private = "file")
proposal_seen_session_add :: proc(csv, sid: string, allocator := context.temp_allocator) -> (next_csv: string, added: bool) {
	s := strings.trim_space(sid)
	if s == "" do return csv, false
	ids := make([dynamic]string, 0, PENDING_PROPOSAL_MAX_SEEN_SESSION_IDS, context.temp_allocator)
	if csv != "" {
		for part in strings.split(csv, ",", context.temp_allocator) {
			t := strings.trim_space(part)
			if t == "" do continue
			if t == s do return csv, false
			append(&ids, t)
		}
	}
	if len(ids) >= PENDING_PROPOSAL_MAX_SEEN_SESSION_IDS {
		ordered_remove(&ids, 0)
	}
	append(&ids, s)
	return strings.join(ids[:], ",", allocator), true
}

Pending_Proposal_Stage_Result :: struct {
	id:              string,
	already_pending: bool,
	err:             string,
}

@(private = "package")
PATCH_BASE_CHANGED :: "Skill changed. Check Activity & Audit, choose Not now, then investigate again for a fresh patch."

@(private = "file")
PATCH_CONFLICT :: "A matching skill edit is already waiting. Review the existing card or choose Not now before investigating again."

@(private = "file")
proposal_card_bytes :: proc(p: Pending_Proposal) -> string {
	b := strings.builder_make(context.temp_allocator)
	pending_proposal_serialize_one(&b, p)
	return strings.to_string(b)
}

// A legacy edit and a typed patch can name the same addition. Don't split ownership
// across Cases or /learn, even with a different stored signature or scope key.
@(private = "file")
proposal_patch_match :: proc(p: Pending_Proposal, entries: []Pending_Proposal, current := -1) -> (match: int, conflict: bool) {
	match = -1
	sig := proposal_skill_patch_signature(p.skill_name, p.skill_op, p.skill_patch_text)
	for other, i in entries {
		if i == current do continue
		if p.id != "" && other.id == p.id && current >= 0 do return -1, true
		if !proposal_is_skill_patch(other) || (p.case_id == "" && other.case_id == "") do continue
		if p.signature != other.signature {
			if strings.trim_space(p.skill_name) != strings.trim_space(other.skill_name) || strings.trim_space(p.skill_op) != strings.trim_space(other.skill_op) do continue
			if sig != proposal_skill_patch_signature(other.skill_name, other.skill_op, other.skill_patch_text) do continue
		}
		if current >= 0 || match >= 0 || p.case_id != other.case_id do return -1, true
		candidate := p
		candidate.id, candidate.created_ts = other.id, other.created_ts
		if candidate.seen_sessions <= 0 do candidate.seen_sessions = 1
		if candidate.seen_session_ids == "" do candidate.seen_session_ids = candidate.session_id
		if proposal_card_bytes(candidate) != proposal_card_bytes(other) do return -1, true
		match = i
	}
	return match, false
}

@(private = "file")
pending_proposals_stage_one_locked :: proc(
	entries: ^[dynamic]Pending_Proposal,
	p: Pending_Proposal,
	allocator := context.temp_allocator,
) -> (staged_id: string, already_pending: bool, dirty: bool, err: string) {
	if !proposal_is_known_kind(p.kind) {
		return "", false, false, "invalid proposal kind"
	}
	if p.signature == "" {
		return "", false, false, "proposal signature is required"
	}
	if p.kind == "triggered_lesson" {
		if verr := proposal_validate_triggered_lesson(p.trigger_kind, p.trigger_key, p.mem_text); verr != "" {
			return "", false, false, verr
		}
	}
	if len(p.custom_cmd_json) > PENDING_PROPOSAL_CUSTOM_CMD_MAX_BYTES {
		return "", false, false, fmt.tprintf("customization command payload exceeds %d-byte limit", PENDING_PROPOSAL_CUSTOM_CMD_MAX_BYTES)
	}

	if proposal_is_skill_patch(p) {
		match, conflict := proposal_patch_match(p, entries[:])
		if conflict do return "", false, false, PATCH_CONFLICT
		if match >= 0 do return strings.clone(entries^[match].id, allocator), true, false, ""
	}
	for &existing in entries^ {
		if existing.signature != p.signature || existing.kind != p.kind do continue
		same_scope := existing.scope_key == p.scope_key
		if p.kind == "triggered_lesson" {
			// Decisions update only the card's Case. Keep the empty rejection key used by the
			// curator, but consolidate by the scope approval actually uses. Never trust a stale key.
			if existing.case_id != p.case_id do continue
			key := proposal_scope_key(p.scope_projects, p.scope_harnesses, p.scope_models)
			same_scope = (p.scope_key == "" || p.scope_key == key) &&
			             (existing.scope_key == "" || existing.scope_key == key) &&
			             proposal_scope_key(existing.scope_projects, existing.scope_harnesses, existing.scope_models) == key
		}
		if same_scope {
			// Memory-like cards (incl. a re-proposed triggered lesson) consolidate sessions and citations.
			if p.kind == "memory" || p.kind == "triggered_lesson" {
				if p.session_id != "" {
					base_ids := existing.seen_session_ids != "" ? existing.seen_session_ids : existing.session_id
					if next_ids, added := proposal_seen_session_add(base_ids, p.session_id, context.temp_allocator); added {
						if existing.seen_sessions <= 0 do existing.seen_sessions = 1
						existing.seen_sessions += 1
						existing.seen_session_ids = next_ids
						dirty = true
					}
				}
				if p.mem_refs != "" {
					if merged_refs, refs_changed := memory_merge_refs_csv(existing.mem_refs, p.mem_refs, MEMORY_REFS_MAX_RECALL, context.temp_allocator); refs_changed {
						existing.mem_refs = merged_refs
						dirty = true
					}
				}
			}
			return strings.clone(existing.id, allocator), true, dirty, ""
		}
	}

	// Consolidate same-surface, same-scope, same-polarity near-duplicate pending memory proposals
	// (shared >= 3 meaningful body tokens AND Jaccard >= 0.55), incrementing seen_sessions only
	// for distinct session_ids instead of creating a duplicate card.
	if p.kind == "memory" && strings.trim_space(p.mem_text) != "" {
		p_pol, p_tokens := review_extract_polarity_and_tokens(p.mem_text, context.temp_allocator)
		if len(p_tokens) >= 3 {
			for &existing in entries^ {
				if existing.kind != "memory" || existing.scope_key != p.scope_key || strings.trim_space(existing.mem_text) == "" do continue
				e_pol, e_tokens := review_extract_polarity_and_tokens(existing.mem_text, context.temp_allocator)
				if p_pol != e_pol do continue
				shared, jacc := rule_token_overlap(p_tokens, e_tokens)
				if shared >= 3 && jacc >= 0.55 {
					if p.session_id != "" {
						base_ids := existing.seen_session_ids != "" ? existing.seen_session_ids : existing.session_id
						if next_ids, added := proposal_seen_session_add(base_ids, p.session_id, context.temp_allocator); added {
							if existing.seen_sessions <= 0 do existing.seen_sessions = 1
							existing.seen_sessions += 1
							existing.seen_session_ids = next_ids
							dirty = true
						}
					} else {
						if existing.seen_sessions <= 0 do existing.seen_sessions = 1
						existing.seen_sessions += 1
						dirty = true
					}
					if p.mem_refs != "" {
						if merged_refs, refs_changed := memory_merge_refs_csv(existing.mem_refs, p.mem_refs, MEMORY_REFS_MAX_RECALL, context.temp_allocator); refs_changed {
							existing.mem_refs = merged_refs
							dirty = true
						}
					}
					return strings.clone(existing.id, allocator), true, dirty, ""
				}
			}
		}
	}

	np := p
	if np.id == "" do np.id = pending_proposal_gen_id(context.temp_allocator)
	if np.created_ts <= 0 do np.created_ts = time.time_to_unix(time.now())
	if np.seen_sessions <= 0 do np.seen_sessions = 1
	if np.seen_session_ids == "" && np.session_id != "" do np.seen_session_ids = np.session_id
	if np.kind == "memory" {
		if np.mem_target == "" do np.mem_target = "recall"
		if np.mem_refs != "" do np.mem_refs = memory_clean_refs_csv(np.mem_refs, MEMORY_REFS_MAX_RECALL, context.temp_allocator)
	}
	if np.kind == "triggered_lesson" {
		if np.mem_kind == "" do np.mem_kind = "lesson"
		if np.mem_refs != "" do np.mem_refs = memory_clean_refs_csv(np.mem_refs, MEMORY_REFS_MAX_RECALL, context.temp_allocator)
	}
	if np.kind == "rule_proposal" {
		if proposal_rule_text_loosens_safety(np.rule_text) {
			np.rule_safety_loosening = true
		}
	}
	if np.kind == "hygiene_cleanup" {
		if np.cleanup_replacement != "" do np.cleanup_replacement = redact_secrets(np.cleanup_replacement)
		if np.cleanup_preview != "" do np.cleanup_preview = redact_secrets(np.cleanup_preview)
	}
	if np.kind == "fix_brief" {
		if np.fix_unverified_source || !np.fix_core_stamped {
			np.fix_core_stamped = false
			np.fix_unverified_source = true
			np.fix_origin_project_id = 0
		}
		clean_refs := make([dynamic]string, 0, min(len(np.fix_evidence_refs), ATLAS_CASES_MAX_EVIDENCE_REFS), context.temp_allocator)
		for fr in np.fix_evidence_refs {
			if memory_ref_ok(fr) && len(clean_refs) < ATLAS_CASES_MAX_EVIDENCE_REFS {
				append(&clean_refs, fr)
			}
		}
		np.fix_evidence_refs = clean_refs
	}
	if np.kind == "subagent_profile" {
		if subagent_proposal_text_has_frontmatter(np.profile_text) {
			return "", false, false, "subagent_profile proposal text must not contain YAML frontmatter"
		}
		if np.profile_expected_hash == "" {
			_, _, ex, _, _, cur_h, rerr := subagent_profile_read_current(np.profile_slug, context.temp_allocator)
			if rerr == "" {
				np.profile_expected_hash = ex ? cur_h : SUBAGENT_PROFILE_HASH_ABSENT
			}
		}
	}
	append(entries, np)
	return strings.clone(np.id, allocator), false, true, ""
}

// Stages a review proposal into pending-proposals.json (deduping by signature + kind + scope_key).
// Updates the in-memory cached count and syncs state.atlas_pending.
pending_proposals_stage :: proc(p: Pending_Proposal, allocator := context.temp_allocator) -> (staged_id: string, already_pending: bool, err: string) {
	if !proposal_is_known_kind(p.kind) {
		return "", false, "invalid proposal kind"
	}
	if p.signature == "" {
		return "", false, "proposal signature is required"
	}
	if p.kind == "triggered_lesson" {
		if verr := proposal_validate_triggered_lesson(p.trigger_kind, p.trigger_key, p.mem_text); verr != "" {
			return "", false, verr
		}
	}
	if len(p.custom_cmd_json) > PENDING_PROPOSAL_CUSTOM_CMD_MAX_BYTES {
		return "", false, fmt.tprintf("customization command payload exceeds %d-byte limit", PENDING_PROPOSAL_CUSTOM_CMD_MAX_BYTES)
	}

	sync.lock(&pending_proposals_mu)
	entries, lerr := pending_proposals_load_locked(fresh = proposal_is_skill_patch(p))
	if lerr != "" {
		sync.unlock(&pending_proposals_mu)
		return "", false, lerr
	}

	id, already, dirty, serr := pending_proposals_stage_one_locked(&entries, p, allocator)
	if serr != "" {
		sync.unlock(&pending_proposals_mu)
		return "", false, serr
	}
	if dirty {
		wok, werr := pending_proposals_save_locked(entries[:])
		sync.unlock(&pending_proposals_mu)
		if !wok do return "", false, werr
		if !already do atlas_live_state_sync()
		return id, already, ""
	}
	sync.unlock(&pending_proposals_mu)
	return id, already, ""
}

// Stages N review proposals in a single load + single atomic write (zero N-write amplification).
// `live_sync = false` is for memory_sync_worker callers (the weekly curator sweep): it skips the
// core-thread-only atlas_live_state_sync(); core_tick picks up the cached count on its next tick.
pending_proposals_stage_batch :: proc(proposals: []Pending_Proposal, allocator := context.temp_allocator, live_sync := true) -> (results: []Pending_Proposal_Stage_Result, err: string) {
	out := make([]Pending_Proposal_Stage_Result, len(proposals), allocator)
	if len(proposals) == 0 do return out, ""

	patches := false
	for p in proposals do if proposal_is_skill_patch(p) {patches = true; break}
	sync.lock(&pending_proposals_mu)
	entries, lerr := pending_proposals_load_locked(fresh = patches)
	if lerr != "" {
		sync.unlock(&pending_proposals_mu)
		return nil, lerr
	}

	any_dirty := false
	any_new := false
	for p, i in proposals {
		id, already, dirty, serr := pending_proposals_stage_one_locked(&entries, p, allocator)
		out[i] = Pending_Proposal_Stage_Result{
			id              = id,
			already_pending = already,
			err             = serr != "" ? strings.clone(serr, allocator) : "",
		}
		if dirty do any_dirty = true
		if serr == "" && !already do any_new = true
	}

	if any_dirty {
		wok, werr := pending_proposals_save_locked(entries[:])
		sync.unlock(&pending_proposals_mu)
		if !wok do return nil, werr
		if any_new && live_sync do atlas_live_state_sync()
		return out, ""
	}
	sync.unlock(&pending_proposals_mu)
	return out, ""
}

// ---- presentation helpers for proposal_list ----

@(private = "file")
proposal_fmt_commas :: proc(n: int) -> string {
	if n < 1000 && n > -1000 do return fmt.tprintf("%d", n)
	neg := n < 0
	v := neg ? -n : n
	raw := fmt.tprintf("%d", v)
	b := strings.builder_make(context.temp_allocator)
	if neg do strings.write_byte(&b, '-')
	rem := len(raw) % 3
	for i in 0 ..< len(raw) {
		if i > 0 && (i - rem) % 3 == 0 {
			strings.write_byte(&b, ',')
		}
		strings.write_byte(&b, raw[i])
	}
	return strings.to_string(b)
}

@(private = "file")
proposal_scope_phrase :: proc(scope_projects, scope_harnesses, scope_models: string, pi_only := false) -> string {
	projs := strings.builder_make(context.temp_allocator)
	p_raw := strings.trim_space(scope_projects)
	if p_raw != "" {
		first := true
		for tok in strings.split_iterator(&p_raw, ",") {
			t := strings.trim_space(tok)
			if t == "" do continue
			if !first do strings.write_string(&projs, ", ")
			first = false
			strings.write_string(&projs, filepath.base(t))
		}
	}
	proj_s := strings.to_string(projs)
	proj_part := proj_s != "" ? fmt.tprintf("in %s", proj_s) : "in all projects"

	har := strings.trim_space(scope_harnesses)
	mod := strings.trim_space(scope_models)
	if pi_only {
		if mod != "" do return fmt.tprintf("for %s %s", mod, proj_part)
		return proj_part
	}
	if har != "" && mod != "" {
		return fmt.tprintf("for %s (%s) %s", har, mod, proj_part)
	}
	if har != "" {
		return fmt.tprintf("for %s %s", har, proj_part)
	}
	if mod != "" {
		return fmt.tprintf("for %s %s", mod, proj_part)
	}
	return proj_part
}

@(private = "file")
proposal_effective_mem_target :: proc(mem_target, mem_kind: string) -> string {
	raw := strings.to_lower(strings.trim_space(mem_target), context.temp_allocator)
	switch raw {
	case "loaded":
		return mem_kind == "preference" ? "user" : "memory"
	case "user", "memory", "recall":
		return raw
	}
	return "recall"
}

@(private = "file")
Proposal_Presentation :: struct {
	delivery:             string,
	target_file:          string,
	preview:              string,
	capacity_note:        string,
	loaded_target_file:   string,
	loaded_capacity_note: string,
	loaded_preview:       string,
	target_locked:        bool,
	conflict_note:        string,
	// Additive skill patch live state (recomputed via skill_patch_project against skills_snapshot)
	current_body_hash:     string,
	patch_scope:           Artifact_Scope,
	stale:                 bool,
	skill_locked:          bool,
	skill_created_by:      string,
	patch_diff:            []string,
	patch_error:           string,
	rule_safety_loosening: bool,
}

@(private = "file")
proposal_compute_presentation :: proc(p: Pending_Proposal, snap: ^Memory_Loaded_Snapshot, skills_snap: []Skill_Record) -> (out: Proposal_Presentation) {
	out.conflict_note = p.conflict_note

	switch p.kind {
	case "memory":
		eff_target := proposal_effective_mem_target(p.mem_target, p.mem_kind)
		loaded_target := (eff_target == "user" || eff_target == "memory") ? eff_target : (p.mem_kind == "preference" ? "user" : "memory")
		out.loaded_target_file = loaded_target == "user" ? "USER.md" : "MEMORY.md"

		scope_phrase := proposal_scope_phrase(p.scope_projects, p.scope_harnesses, p.scope_models, pi_only = false)
		clean_text := scope_strip_inline_tags(p.mem_text, context.temp_allocator)
		if clean_text == "" do clean_text = strings.trim_space(p.mem_text)

		// Compute exact projected text & project tag matching proposal_approve_apply.
		final_text := clean_text
		if inline_tag := proposal_format_inline_scope(p.scope_projects, p.scope_harnesses, p.scope_models); inline_tag != "" {
			final_text = fmt.tprintf("%s %s", final_text, inline_tag)
		}
		proj_tag := p.project_tag
		if p.scope_projects != "" {
			first_proj := p.scope_projects
			if comma := strings.index_byte(first_proj, ','); comma >= 0 {
				first_proj = strings.trim_space(first_proj[:comma])
			}
			proj_tag = memory_sanitize_tag(memory_project_label(first_proj))
		}

		// Always compute Loaded projection from the cached snapshot so switching a Recall card
		// to "Every session" in the UI immediately has accurate file, capacity, supersede, and lock info.
		cur_chars, next_chars, cap_chars, old_text, old_target, old_found, old_locked := memory_preview_loaded_from_snapshot(
			snap, loaded_target, p.mem_kind, final_text, proj_tag, p.supersedes_id, context.temp_allocator,
		)
		out.target_locked = old_locked
		if p.supersedes_id != "" {
			if old_found {
				out.loaded_preview = fmt.tprintf("- %s\n+ %s", old_text, clean_text)
			} else {
				out.loaded_preview = fmt.tprintf("- (previous note ^%s was already removed or archived)\n+ %s", p.supersedes_id, clean_text)
			}
		} else {
			out.loaded_preview = fmt.tprintf("+ %s", clean_text)
		}

		if cap_chars > 0 {
			cur_s := proposal_fmt_commas(cur_chars)
			next_s := proposal_fmt_commas(next_chars)
			cap_s := proposal_fmt_commas(cap_chars)
			if next_chars > cap_chars {
				out.loaded_capacity_note = fmt.tprintf("%s is full (%s → %s of %s characters) — switch to Only when relevant or shorten an existing note.", out.loaded_target_file, cur_s, next_s, cap_s)
			} else {
				out.loaded_capacity_note = fmt.tprintf("%s: %s → %s of %s characters", out.loaded_target_file, cur_s, next_s, cap_s)
			}
		}

		if eff_target == "user" || eff_target == "memory" {
			out.target_file = out.loaded_target_file
			out.preview = out.loaded_preview
			out.capacity_note = out.loaded_capacity_note
			if p.supersedes_id != "" {
				out.delivery = fmt.tprintf("If you turn this on: replaces an existing note in %s so every agent reads this version at the start of each session, %s.", out.target_file, scope_phrase)
			} else {
				out.delivery = fmt.tprintf("If you turn this on: every agent reads this note at the start of each session, %s.", scope_phrase)
			}
			if old_locked {
				lock_warn := fmt.tprintf("Target note ^%s is locked and cannot be replaced — unlock it in %s first.", p.supersedes_id, out.target_file)
				if out.conflict_note == "" {
					out.conflict_note = lock_warn
				} else if !strings.contains(out.conflict_note, "is locked and cannot be replaced") {
					out.conflict_note = fmt.tprintf("%s %s", out.conflict_note, lock_warn)
				}
			}
			if old_found && old_target != "" && old_target != loaded_target {
				old_file := old_target == "user" ? "USER.md" : "MEMORY.md"
				xf_warn := fmt.tprintf("Cannot replace ^%s: entry is in %s, not %s.", p.supersedes_id, old_file, out.target_file)
				if out.conflict_note == "" {
					out.conflict_note = xf_warn
				} else if !strings.contains(out.conflict_note, "Cannot replace ^") {
					out.conflict_note = fmt.tprintf("%s %s", out.conflict_note, xf_warn)
				}
			}
		} else {
			// Default target is Recall ("Only when relevant"): NEVER claim replacement or emit "- old" diff.
			k := "fact"
			if vk, vok := memory_valid_kind(p.mem_kind); vok {
				k = vk
			}
			out.target_file = fmt.tprintf("recall/%s.md", k)
			out.delivery = fmt.tprintf("If you turn this on: agents see this note automatically when a prompt matches it, %s.", scope_phrase)
			out.preview = fmt.tprintf("+ %s", clean_text)
			out.capacity_note = ""
		}

	case "skill", "skill_patch":
		v2_patch := p.kind == "skill_patch"
		slug := strings.trim_space(p.skill_name)
		if slug == "" do slug = v2_patch ? "skill" : "draft-skill"
		out.target_file = fmt.tprintf("skills/%s/SKILL.md", slug)
		if proposal_is_skill_patch(p) {
			// Additive skill patch: look up current skill in warm skills_snapshot (0 disk reads)
			// and recompute diff via skill_patch_project so preview bytes == applied bytes.
			found := false
			rec: Skill_Record
			for sr in skills_snap {
				if sr.meta.name == slug {
					rec = sr
					found = true
					break
				}
			}
			op_label := p.skill_op == "append_recovery" ? "appends an error recovery bullet to" : "appends a numbered step to"
			ver := found ? rec.meta.version : p.skill_base_version
			out.delivery = fmt.tprintf("If you turn this on: %s %s (v%d).", op_label, slug, ver)
			if !found {
				out.stale = true
				out.patch_error = fmt.tprintf("Target skill %q no longer exists.", slug)
				out.conflict_note = out.patch_error
			} else if rec.meta.status == "archived" || rec.effective_status == "archived" {
				out.stale = true
				out.skill_locked = rec.meta.locked
				out.skill_created_by = rec.meta.created_by
				out.patch_error = fmt.tprintf("Target skill %q is archived and cannot be patched.", slug)
				out.conflict_note = out.patch_error
			} else {
				out.current_body_hash = rec.body_hash
				out.patch_scope = rec.meta.scope
				out.skill_locked = rec.meta.locked
				out.skill_created_by = rec.meta.created_by
				out.target_locked = rec.meta.locked
				hash_changed := p.skill_base_hash != "" && rec.body_hash != p.skill_base_hash
				out.stale = hash_changed || rec.meta.locked || (p.case_id != "" && rec.meta.version != p.skill_base_version)
				// Only legacy skill edits add a lock warning to the conflict note.
				if !v2_patch && rec.meta.locked {
					lock_msg := fmt.tprintf("Target skill %q is locked — unlock it before applying this edit.", slug)
					if out.conflict_note == "" {
						out.conflict_note = lock_msg
					} else if !strings.contains(out.conflict_note, "is locked") {
						out.conflict_note = fmt.tprintf("%s %s", out.conflict_note, lock_msg)
					}
				}
				if p.patch_attempt != "" {
					out.delivery = ""
					break // receipt only; never project another addition
				}
				if p.case_id != "" {
					if rec.meta.scope.invalid || !rec.meta.allow_atlas_patches {
						out.patch_error = "Check skill scope and Atlas patch permissions before applying."
					} else if rec.body_hash != p.skill_base_hash || rec.meta.version != p.skill_base_version {
						out.patch_error = PATCH_BASE_CHANGED
					}
					if out.patch_error != "" {
						out.stale = true
						break
					}
				}
				_, diff_lines, perr := skill_patch_project(rec.body, p.skill_op, p.skill_patch_text)
				if perr != "" {
					out.stale = true
					out.patch_error = perr
					if out.conflict_note == "" {
						out.conflict_note = fmt.tprintf("Cannot apply edit to current skill: %s", perr)
					}
				} else {
					out.patch_diff = diff_lines
					out.preview = strings.join(diff_lines, "\n", context.temp_allocator)
				}
			}
			break
		}
		if strings.trim_space(p.scope_projects) != "" || strings.trim_space(p.scope_harnesses) != "" || strings.trim_space(p.scope_models) != "" {
			scope_phrase := proposal_scope_phrase(p.scope_projects, p.scope_harnesses, p.scope_models, pi_only = false)
			out.delivery = fmt.tprintf("If you turn this on: adds a draft skill (%s) that agents can load when relevant, %s.", slug, scope_phrase)
		} else {
			out.delivery = fmt.tprintf("If you turn this on: adds a draft skill (%s) that agents can load when relevant.", slug)
		}
		pb := strings.builder_make(context.temp_allocator)
		desc := strings.trim_space(p.skill_description)
		if desc != "" {
			fmt.sbprintf(&pb, "+ %s: %s", slug, desc)
		} else {
			fmt.sbprintf(&pb, "+ %s", slug)
		}
		body := strings.trim_space(p.skill_body)
		if body != "" {
			added_lines := 0
			total_bytes := 0
			for raw_line in strings.split_lines_iterator(&body) {
				ln := strings.trim_space(raw_line)
				if ln == "" do continue
				if added_lines >= 4 || total_bytes >= 240 do break
				if len(ln) > 100 do ln = fmt.tprintf("%s…", cut_utf8(ln, 97))
				strings.write_byte(&pb, '\n')
				strings.write_string(&pb, ln)
				added_lines += 1
				total_bytes += len(ln)
			}
		}
		out.preview = strings.to_string(pb)

	case "policy":
		if p.policy_kind == POLICY_KIND_COMMAND_GUARD {
			disp_h := strings.trim_space(p.scope_harnesses)
			if disp_h == "" do disp_h = "claude"
			scope_phrase := proposal_scope_phrase(p.scope_projects, "", p.scope_models, pi_only = false)
			if p.policy_shadow_mode {
				sd := p.policy_shadow_days > 0 ? p.policy_shadow_days : POLICY_SHADOW_DEFAULT_DAYS
				out.target_file = fmt.tprintf("guardrail (%s, %dd shadow)", disp_h, sd)
				out.delivery = fmt.tprintf("If you turn this on: adds a shadow guardrail (%s) %s.", disp_h, scope_phrase)
			} else {
				out.target_file = fmt.tprintf("guardrail (%s)", disp_h)
				out.delivery = fmt.tprintf("If you turn this on: adds a guardrail (%s) %s.", disp_h, scope_phrase)
			}
			nudge := policy_vetted_nudge_text(POLICY_KIND_COMMAND_GUARD, p.policy_rule)
			if nudge != "" {
				if p.policy_shadow_mode {
					sd := p.policy_shadow_days > 0 ? p.policy_shadow_days : POLICY_SHADOW_DEFAULT_DAYS
					out.preview = fmt.tprintf("+ %s\nStarts in %d-day shadow mode (logs matching calls without nudging).", nudge, sd)
				} else {
					out.preview = fmt.tprintf("+ %s", nudge)
				}
			} else {
				lbl := strings.trim_space(p.summary)
				if lbl == "" do lbl = "Evaluates shell commands against a vetted Deckhand guardrail."
				out.preview = fmt.tprintf("+ %s", lbl)
			}
		} else {
			scope_phrase := proposal_scope_phrase(p.scope_projects, "pi", p.scope_models, pi_only = true)
			out.target_file = "pi policy"
			out.delivery = fmt.tprintf("If you turn this on: adds a pi safety check %s.", scope_phrase)
			thr := p.policy_threshold > 0 ? p.policy_threshold : 3
			switch p.policy_kind {
			case POLICY_KIND_ERROR_STREAK:
				out.preview = fmt.tprintf("+ After %d failing tool calls in a row, remind pi to step back and try a different approach.", thr)
			case POLICY_KIND_EXACT_RETRY:
				out.preview = fmt.tprintf("+ After %d identical tool calls in a row, remind pi to inspect the error before retrying.", thr)
			case:
				lbl := strings.trim_space(p.summary)
				if lbl == "" do lbl = fmt.tprintf("Triggers after %d consecutive events in a pi tab.", thr)
				out.preview = fmt.tprintf("+ %s", lbl)
			}
		}

	case "customization":
		out.target_file = p.custom_cmd_type != "" ? p.custom_cmd_type : "customization"
		out.delivery = "If you turn this on: applies this agent-requested customization change on your Mac."
		pb := strings.builder_make(context.temp_allocator)
		short_hash :: proc(h: string) -> string {
			t := strings.trim_space(h)
			if len(t) > 12 do return t[:12]
			return t
		}
		target_inst_file :: proc(t: string) -> string {
			switch strings.to_lower(strings.trim_space(t), context.temp_allocator) {
			case "global":  return "instructions/AGENTS.md"
			case "pi":      return "instructions/pi.md"
			case "claude":  return "instructions/CLAUDE.md"
			case "codex":   return "instructions/codex.md"
			case "agy":     return "instructions/agy.md"
			case "copilot": return "instructions/copilot.md"
			}
			return t != "" ? fmt.tprintf("instructions/%s", t) : "instructions"
		}
		parsed_cmd, perr := parse_command(p.custom_cmd_json, context.temp_allocator)
		if perr != "" {
			lbl := strings.trim_space(p.summary)
			if lbl == "" do lbl = out.target_file
			out.preview = fmt.tprintf("+ %s\n(payload parse error: %s)", lbl, perr)
			break
		}
		#partial switch cc in parsed_cmd {
		case Instructions_Set:
			tf := target_inst_file(cc.target)
			out.target_file = tf
			fmt.sbprintf(&pb, "Target: %s", tf)
			if m := strings.trim_space(cc.mode); m != "" {
				fmt.sbprintf(&pb, "\nMode: %s", m)
			}
			if txt, has_txt := cc.text.?; has_txt {
				fmt.sbprintf(&pb, "\nContent (%d bytes):", len(txt))
				trimmed := strings.trim_space(txt)
				if trimmed == "" {
					strings.write_string(&pb, "\n+ (empty)")
				} else {
					rem := trimmed
					for raw_line in strings.split_lines_iterator(&rem) {
						strings.write_string(&pb, "\n+ ")
						strings.write_string(&pb, raw_line)
					}
				}
			}
		case Instructions_Adopt:
			tf := target_inst_file(cc.target)
			out.target_file = tf
			fmt.sbprintf(&pb, "Source: %s\nTarget: %s", cc.source_path, tf)
			if m := strings.trim_space(cc.mode); m != "" {
				fmt.sbprintf(&pb, "\nMode: %s", m)
			}
			fmt.sbprintf(&pb, "\nArchive source: %v · Cleanup symlinks: %v", cc.archive_source, cc.cleanup_symlinks)
		case Skill_Adopt:
			slug := strings.trim_space(cc.name)
			clean_src, _ := filepath.clean(strings.trim_space(cc.source_path), context.temp_allocator)
			src_dir := strings.equal_fold(filepath.base(clean_src), "SKILL.md") ? filepath.dir(clean_src) : clean_src
			if slug == "" && src_dir != "" {
				slug = strings.to_lower(filepath.base(src_dir), context.temp_allocator)
			}
			out.target_file = slug != "" ? fmt.tprintf("skills/%s/SKILL.md", slug) : "skills/"
			fmt.sbprintf(&pb, "Source: %s\nTarget skill: %s", cc.source_path, slug != "" ? slug : "(auto)")
			if h := strings.trim_space(cc.harnesses); h != "" {
				fmt.sbprintf(&pb, "\nHarnesses: %s", h)
			}
			if pr := strings.trim_space(cc.projects); pr != "" {
				fmt.sbprintf(&pb, "\nProjects: %s", pr)
			}
			fmt.sbprintf(&pb, "\nArchive source: %v · Cleanup symlinks: %v", cc.archive_source, cc.cleanup_symlinks)
			if src_dir != "" && strings.has_prefix(src_dir, "/") && !customization_path_has_dotdot(src_dir) &&
			   !customization_is_agy_profile_path(src_dir) && !settings_credential_name(src_dir) && !settings_credential(src_dir) {
				if real_s := strings.trim_right(fs_real(src_dir), "/"); real_s != "" &&
				   !customization_is_agy_profile_path(real_s) && !settings_credential_name(real_s) && !settings_credential(real_s) {
					if scan, serr := skill_scan_assets(real_s, context.temp_allocator); serr == "" {
						fmt.sbprintf(&pb, "\nSibling files: %d", len(scan.files))
						if len(scan.files) > 0 {
							strings.write_string(&pb, " (")
							lim := min(len(scan.files), 8)
							for i in 0 ..< lim {
								if i > 0 do strings.write_string(&pb, ", ")
								strings.write_string(&pb, scan.files[i].rel_path)
							}
							if len(scan.files) > lim {
								fmt.sbprintf(&pb, ", +%d more", len(scan.files) - lim)
							}
							strings.write_byte(&pb, ')')
						}
					}
				}
			}
		case Skills_Adopt_All:
			out.target_file = "skills/* (bulk adopt)"
			dh_slugs := make(map[string]bool, len(skills_snap), context.temp_allocator)
			for sr in skills_snap {
				dh_slugs[sr.meta.name] = true
			}
			excluded := make(map[string]bool, 8, context.temp_allocator)
			if ex_raw := strings.trim_space(cc.exclude_slugs); ex_raw != "" {
				for tok in strings.split(ex_raw, ",", context.temp_allocator) {
					t := strings.to_lower(strings.trim_space(tok), context.temp_allocator)
					if t != "" do excluded[t] = true
				}
			}
			natives := customization_discover_native_skills(context.temp_allocator)
			slugs := make([dynamic]string, 0, len(natives), context.temp_allocator)
			seen_sl := make(map[string]bool, len(natives), context.temp_allocator)
			for ns in natives {
				sl := strings.to_lower(strings.trim_space(ns.name), context.temp_allocator)
				if !skill_name_ok(sl) || dh_slugs[sl] || excluded[sl] || seen_sl[sl] do continue
				seen_sl[sl] = true
				append(&slugs, sl)
			}
			slice.sort(slugs[:])
			fmt.sbprintf(&pb, "Skills to adopt: %d", len(slugs))
			fmt.sbprintf(&pb, "\nArchive source: %v · Cleanup symlinks: %v", cc.archive_source, cc.cleanup_symlinks)
			if h := strings.trim_space(cc.harnesses); h != "" {
				fmt.sbprintf(&pb, "\nHarnesses: %s", h)
			}
			if ex := strings.trim_space(cc.exclude_slugs); ex != "" {
				fmt.sbprintf(&pb, "\nExclude: %s", ex)
			}
			if len(slugs) > 0 {
				strings.write_string(&pb, "\nSlugs: ")
				lim := min(len(slugs), 12)
				for i in 0 ..< lim {
					if i > 0 do strings.write_string(&pb, ", ")
					strings.write_string(&pb, slugs[i])
				}
				if len(slugs) > lim {
					fmt.sbprintf(&pb, ", +%d more", len(slugs) - lim)
				}
			}
		case Skill_Set_Scope:
			out.target_file = fmt.tprintf("skills/%s/SKILL.md", cc.name)
			fmt.sbprintf(&pb, "Skill: %s", cc.name)
			if hv, has_h := cc.harnesses.?; has_h {
				fmt.sbprintf(&pb, "\nHarnesses: %s", strings.trim_space(hv) != "" ? hv : "all")
			}
			if pv, has_p := cc.projects.?; has_p {
				fmt.sbprintf(&pb, "\nProjects: %s", strings.trim_space(pv) != "" ? pv : "global")
			}
			if av, has_a := cc.allow_atlas_patches.?; has_a {
				fmt.sbprintf(&pb, "\nAllow Atlas patches: %v", av)
			}
		case Skill_Trust_Assets:
			out.target_file = fmt.tprintf("skills/%s/", cc.name)
			fmt.sbprintf(&pb, "Trust assets for skill: %s", cc.name)
			if sh := short_hash(cc.expected_manifest_sha256); sh != "" {
				fmt.sbprintf(&pb, "\nPinned manifest SHA-256: %s…", sh)
			}
		case Skills_Trust_All:
			out.target_file = "skills/* (asset trust)"
			sync.lock(&skills_mu)
			manifests := skills_asset_manifests_load_locked(context.temp_allocator)
			cur_digest, dirty_items := skills_trust_all_compute_digest_locked(skills_snap, manifests, context.temp_allocator)
			sync.unlock(&skills_mu)
			fmt.sbprintf(&pb, "Trust assets for %d dirty skill(s)", len(dirty_items))
			if sh := short_hash(cc.expected_digest); sh != "" {
				fmt.sbprintf(&pb, "\nPinned batch digest: %s…", sh)
				if cur_digest != strings.trim_space(cc.expected_digest) {
					strings.write_string(&pb, " (CHANGED — approval will refuse)")
				}
			}
			if len(dirty_items) > 0 {
				strings.write_string(&pb, "\nSkills: ")
				lim := min(len(dirty_items), 12)
				for i in 0 ..< lim {
					if i > 0 do strings.write_string(&pb, ", ")
					fmt.sbprintf(&pb, "%s (%s…)", dirty_items[i].slug, short_hash(dirty_items[i].manifest_sha256))
				}
				if len(dirty_items) > lim {
					fmt.sbprintf(&pb, ", +%d more", len(dirty_items) - lim)
				}
			}
		case:
			lbl := strings.trim_space(p.summary)
			if lbl == "" do lbl = out.target_file
			fmt.sbprintf(&pb, "+ %s", lbl)
		}
		out.preview = strings.to_string(pb)

	case "subagent_profile":
		slug, is_builtin, exists, _, _, cur_hash, rerr := subagent_profile_read_current(p.profile_slug, context.temp_allocator)
		disp_slug := slug != "" ? slug : strings.trim_space(p.profile_slug)
		if disp_slug == "" do disp_slug = "worker"
		out.target_file = fmt.tprintf("instructions/agents/%s.md", disp_slug)
		op := strings.trim_space(p.profile_op)
		if op == "" do op = "append_guidance"
		op_phrase := op == "replace_text" ? "replaces" : (op == "set_metadata" ? "updates metadata on" : "appends guidance to")
		out.delivery = fmt.tprintf("If you turn this on: %s the %s subagent profile (instructions/agents/%s.md).", op_phrase, disp_slug, disp_slug)
		if rerr != "" {
			out.stale = true
			if out.conflict_note == "" do out.conflict_note = rerr
		} else if !is_builtin && !exists {
			out.stale = true
			if out.conflict_note == "" do out.conflict_note = fmt.tprintf("Custom subagent profile %q no longer exists on disk.", disp_slug)
		} else if p.profile_expected_hash == SUBAGENT_PROFILE_HASH_ABSENT && exists {
			out.stale = true
			out.conflict_note = fmt.tprintf("Subagent profile %q was created on disk since this proposal was staged.", disp_slug)
		} else if p.profile_expected_hash != "" && p.profile_expected_hash != SUBAGENT_PROFILE_HASH_ABSENT && cur_hash != p.profile_expected_hash {
			out.stale = true
			out.conflict_note = fmt.tprintf("Subagent profile %q changed on disk since this proposal was created.", disp_slug)
		}
		pb := strings.builder_make(context.temp_allocator)
		if p.profile_model != "" {
			fmt.sbprintf(&pb, "+ model: %s", p.profile_model)
		}
		if p.profile_thinking != "" {
			if strings.builder_len(pb) > 0 do strings.write_byte(&pb, '\n')
			fmt.sbprintf(&pb, "+ thinking: %s", p.profile_thinking)
		}
		if txt := strings.trim_space(p.profile_text); txt != "" {
			rem := txt
			added := 0
			for raw_line in strings.split_lines_iterator(&rem) {
				if added >= 8 do break
				if strings.builder_len(pb) > 0 do strings.write_byte(&pb, '\n')
				strings.write_string(&pb, "+ ")
				strings.write_string(&pb, raw_line)
				added += 1
			}
		}
		out.preview = strings.to_string(pb)

	case "rule_proposal":
		rid := strings.trim_space(p.rule_id)
		if rid != "" {
			rp, found, lerr := rule_proposal_lookup(rid, context.temp_allocator)
			if lerr != "" || !found {
				out.target_file = strings.trim_space(p.rule_target) != "" ? strings.trim_space(p.rule_target) : "global:AGENTS.md"
				out.delivery = fmt.tprintf("Pending rule proposal %s is no longer available.", rid)
				out.stale = true
				out.conflict_note = fmt.tprintf("Referenced pending rule proposal %q no longer exists.", rid)
				out.preview = ""
			} else if rp.status != "pending" {
				tgt := rp.rel_key != "" ? rp.rel_key : fmt.tprintf("%s:%s", rp.target_kind, rp.target_file)
				out.target_file = tgt
				out.delivery = fmt.tprintf("Rule proposal %s is already %s.", rp.id, rp.status)
				out.stale = true
				out.conflict_note = fmt.tprintf("Referenced rule proposal %q is already %s.", rp.id, rp.status)
				out.preview = ""
			} else {
				tgt := rp.rel_key != "" ? rp.rel_key : fmt.tprintf("%s:%s", rp.target_kind, rp.target_file)
				out.target_file = tgt
				out.delivery = fmt.tprintf("If you turn this on: approves pending instruction rule %s for %s.", rp.id, tgt)
				is_loosening := rule_detect_safety_loosening(rp.remove_lines, rp.add_lines) || rp.safety_loosening
				out.rule_safety_loosening = is_loosening
				if is_loosening && out.conflict_note == "" {
					out.conflict_note = "Warning: this rule proposal loosens or modifies a safety constraint."
				}
				pb := strings.builder_make(context.temp_allocator)
				for ln in rp.remove_lines {
					if strings.builder_len(pb) > 0 do strings.write_byte(&pb, '\n')
					strings.write_string(&pb, "- ")
					strings.write_string(&pb, ln)
				}
				for ln in rp.add_lines {
					if strings.builder_len(pb) > 0 do strings.write_byte(&pb, '\n')
					strings.write_string(&pb, "+ ")
					strings.write_string(&pb, ln)
				}
				out.preview = strings.to_string(pb)
			}
		} else {
			tgt := strings.trim_space(p.rule_target)
			if tgt == "" do tgt = "global:AGENTS.md"
			out.target_file = tgt
			out.delivery = fmt.tprintf("If you turn this on: adds an instruction rule to %s via instruction_rules.", tgt)
			// Deterministically compute safety-loosening in Odin from rule_text (never trusting caller flag alone).
			is_loosening := proposal_rule_text_loosens_safety(p.rule_text) || p.rule_safety_loosening
			out.rule_safety_loosening = is_loosening
			if is_loosening && out.conflict_note == "" {
				out.conflict_note = "Warning: this rule proposal loosens or modifies a safety constraint."
			}
			pb := strings.builder_make(context.temp_allocator)
			rem := strings.trim_space(p.rule_text)
			for ln in strings.split_lines_iterator(&rem) {
				if strings.builder_len(pb) > 0 do strings.write_byte(&pb, '\n')
				strings.write_string(&pb, "+ ")
				strings.write_string(&pb, ln)
			}
			out.preview = strings.to_string(pb)
		}

	case "triggered_lesson":
		out.target_file = fmt.tprintf("recall/%s.md", p.mem_kind != "" ? p.mem_kind : "lesson")
		out.delivery = fmt.tprintf("If you turn this on: delivers this recovery hint on %s=%s.", p.trigger_kind, p.trigger_key)
		out.preview = fmt.tprintf("+ [trigger:%s=%s] %s", p.trigger_kind, p.trigger_key, strings.trim_space(p.mem_text))

	case "hygiene_cleanup":
		op := p.cleanup_op != "" ? p.cleanup_op : "cleanup"
		out.target_file = fmt.tprintf("memory hygiene (%s)", op)
		out.delivery = fmt.tprintf("If you turn this on: runs %s across %d target(s) with Ledger undo.", op, len(p.cleanup_targets))
		if len(p.cleanup_items) > 0 {
			// Curator cards: count every action by kind (cleanup_targets holds archive ids only).
			n_archive, n_promote, n_skill := 0, 0, 0
			for ci in p.cleanup_items {
				switch {
				case strings.has_prefix(ci, "archive:"): n_archive += 1
				case strings.has_prefix(ci, "promote:"): n_promote += 1
				case strings.has_prefix(ci, "skill:"):   n_skill += 1
				}
			}
			db := strings.builder_make(context.temp_allocator)
			fmt.sbprintf(&db, "If you turn this on: %s archives %d note(s) into ARCHIVE.md", op, n_archive)
			if n_skill > 0 do fmt.sbprintf(&db, ", archives %d unused skill(s)", n_skill)
			strings.write_string(&db, " with Ledger undo")
			if n_promote > 0 do fmt.sbprintf(&db, "; promotes %d note(s) to Loaded (move back to undo)", n_promote)
			strings.write_string(&db, ".")
			out.delivery = strings.to_string(db)
		}
		// Always ground card presentation in real cleanup_targets & redacted cleanup_replacement.
		pb := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&pb, "Operation: %s (%d target(s))", op, len(p.cleanup_targets))
		if len(p.cleanup_targets) > 0 {
			strings.write_string(&pb, "\nTargets: ")
			show_n := min(len(p.cleanup_targets), 12)
			for i in 0 ..< show_n {
				if i > 0 do strings.write_string(&pb, ", ")
				strings.write_string(&pb, redact_secrets(memory_clean_single_line(p.cleanup_targets[i])))
			}
			if len(p.cleanup_targets) > show_n {
				fmt.sbprintf(&pb, " (+%d more)", len(p.cleanup_targets) - show_n)
			}
		}
		if rep := strings.trim_space(p.cleanup_replacement); rep != "" {
			fmt.sbprintf(&pb, "\nReplacement: %s", redact_secrets(memory_clean_single_line(rep)))
		}
		if prev := strings.trim_space(p.cleanup_preview); prev != "" {
			fmt.sbprintf(&pb, "\nNote: %s", redact_secrets(memory_clean_single_line(prev)))
		}
		out.preview = strings.to_string(pb)

	case "agents_md_promo":
		out.target_file = "AGENTS.md"
		out.delivery = fmt.tprintf("If you turn this on: promotes %d approved lesson(s) into repo AGENTS.md with Ledger undo.", len(p.promo_mem_ids))
		out.preview = p.promo_diff_preview != "" ? p.promo_diff_preview : p.summary

	case "fix_brief":
		out.target_file = p.fix_target_name != "" ? fmt.tprintf("%s/%s", p.fix_target_kind, p.fix_target_name) : "fix_brief"
		if p.fix_core_stamped && !p.fix_unverified_source {
			out.delivery = "Fix Brief ready: open a pre-filled Fix Session (never auto-submitted). Approve once it is fixed: Deckhand verifies it over 7-14 days and may reopen it."
		} else {
			// fix_unverified_source is set for every unstamped brief (a detector Case's or /learn's too),
			// so the card says only that there is no Fix Session; the Case join says whether the
			// source itself is unverified.
			out.delivery = "No Fix Session for this brief (only a papercut Deckhand stamped from a project tab gets one): fix it by hand. Approve once it is fixed: Deckhand verifies it over 7-14 days and may reopen it."
		}
		pb := strings.builder_make(context.temp_allocator)
		if p.fix_cause != "" do fmt.sbprintf(&pb, "Cause: %s", p.fix_cause)
		if p.fix_suggested_data != "" {
			if strings.builder_len(pb) > 0 do strings.write_byte(&pb, '\n')
			fmt.sbprintf(&pb, "Suggested: %s", p.fix_suggested_data)
		}
		out.preview = strings.to_string(pb)
	}
	return
}

// A proposal's linked Case as its Inbox card shows it: measured cost, clickable sess_#turn
// citations and what the weekly verification watches (`watching`: the counter and its baseline).
@(private = "file")
proposal_write_case_card :: proc(b: ^strings.Builder, c: Atlas_Case, proposal_id: string) {
	strings.write_string(b, `{"case_id":`); json_quote(b, c.case_id)
	// The Case ID can recur. Prove the backlink without disclosing another proposal's ID.
	if proposal_id != "" && c.linked_proposal_id == proposal_id do strings.write_string(b, `,"links_proposal":true`)
	strings.write_string(b, `,"status":`); json_quote(b, c.status)
	strings.write_string(b, `,"title":`); json_quote(b, c.title)
	fmt.sbprintf(b, `,"severity_tier":%d,"friction_minutes":%.2f,"distinct_root_sessions":%d,"distinct_projects":%d`,
		c.severity_tier, c.friction_minutes, c.distinct_root_sessions, c.distinct_projects)
	strings.write_string(b, `,"evidence_refs":[`)
	for r, i in c.evidence_refs {
		if i > 0 do strings.write_byte(b, ',')
		json_quote(b, r)
	}
	strings.write_string(b, `],"target_kind":`); json_quote(b, c.target_kind)
	strings.write_string(b, `,"target_name":`); json_quote(b, c.target_name)
	fmt.sbprintf(b, `,"core_stamped":%v,"unverified_source":%v`, c.core_stamped && !c.unverified_source, c.unverified_source)
	strings.write_string(b, `,"counter_query":`); json_quote(b, c.counter_query)
	fmt.sbprintf(b, `,"baseline_hits":%d,"baseline_uses":%d,"baseline_rate":%.4f`, c.baseline_hits, c.baseline_uses, c.baseline_rate)
	watching := ""
	if c.counter_query != "" {
		switch {
		case c.baseline_uses > 0:
			watching = fmt.tprintf("%s (baseline: %d in %d runs)", c.counter_query, c.baseline_hits, c.baseline_uses)
		case c.distinct_root_sessions > 0:
			watching = fmt.tprintf("%s (baseline: %d session%s)", c.counter_query, c.distinct_root_sessions, c.distinct_root_sessions == 1 ? "" : "s")
		case:
			watching = c.counter_query
		}
	}
	strings.write_string(b, `,"watching":`); json_quote(b, watching)
	strings.write_byte(b, '}')
}

@(private = "file")
PATCH_INTERRUPTED :: "Interrupted patch: cannot verify the saved change. Check the skill and Activity & Audit before choosing Not now."

// The stable part survives recording this receipt; the review also pins the prior
// apply cycle. Evidence counts and a temporary investigation may advance.
@(private = "file")
proposal_patch_review :: proc(p: Pending_Proposal, cases: []Atlas_Case, scope: Artifact_Scope, saved: Ledger_Entry = {}) -> (pin, stable: string, recorded: bool) {
	if p.case_id == "" || p.id == "" || p.skill_base_hash == "" || p.skill_base_version < 1 || scope.invalid || !skill_name_ok(p.skill_name) do return "", "", false
	owner: Atlas_Case
	for c in cases {
		if c.case_id != p.case_id && c.linked_proposal_id != p.id do continue
		if owner.case_id != "" || c.case_id != p.case_id || c.linked_proposal_id != p.id do return "", "", false
		recorded = saved.change_id != 0 && c.status == "applied" && c.applied_change_id == saved.change_id && c.applied_ts == saved.ts
		if !recorded && c.status != "change_ready" && !(c.status == "investigating" && c.pre_investigate_status == "change_ready") do return "", "", false
		// Non-skill Cases can also patch skills cited in their evidence.
		if c.source_kind == "skill_friction" && c.target_kind != "skill" do return "", "", false
		if c.target_kind == "skill" && c.target_name != p.skill_name do return "", "", false
		owner = c
	}
	if owner.case_id == "" do return "", "", false
	card := p
	card.patch_attempt = ""
	b := strings.builder_make(context.temp_allocator)
	pending_proposal_serialize_one(&b, card)
	fmt.sbprintf(&b, "|%q|%q|%q|%d|", owner.source_kind, owner.target_kind, owner.target_name, owner.first_seen_ts)
	scope_format_lines(&b, scope)
	stable = skill_body_sha256(strings.to_string(b))
	pin = skill_body_sha256(fmt.tprintf("%s:%d:%d", stable, owner.applied_ts, owner.applied_change_id))
	return
}

@(private = "package")
Proposal_Patch_Review :: struct {
	card:       Pending_Proposal,
	pin:        string,
	scope:      Artifact_Scope,
	change_id:  u64,
	receipted:  bool,
	warning:    string,
}

@(private = "file")
proposal_patch_attempt :: proc(cid: u64, pin, stable, identity: string) -> string {
	seal := skill_body_sha256(fmt.tprintf("%s:%s:%s", pin, stable, identity))
	return fmt.tprintf("%d:%s:%s", cid, pin, seal)
}

// Only the planner's exact final singleton can complete an interrupted review.
// The changed pin authorizes receipt/cleanup only, even if the old bytes return.
@(private = "file")
proposal_patch_receipt :: proc(p: Pending_Proposal, cases: []Atlas_Case, scope: Artifact_Scope, d: ^Ledger_Data) -> (string, Ledger_Entry, bool) {
	parts := strings.split(p.patch_attempt, ":", context.temp_allocator)
	if len(parts) != 3 || !skill_name_ok(p.skill_name) do return "", {}, false
	cid, ok := strconv.parse_u64(parts[0])
	if !ok || cid == 0 do return "", {}, false
	e, identity := ledger_patch_identity(d, cid)
	if identity == "" || e.id != fmt.tprintf("skill:%s", p.skill_name) || e.path != fs_real_resolve(skill_file_path(p.skill_name)) do return "", {}, false
	pin, stable, recorded := proposal_patch_review(p, cases, scope, e)
	if stable == "" || (!recorded && parts[1] != pin) || p.patch_attempt != proposal_patch_attempt(cid, parts[1], stable, identity) do return "", {}, false
	target, err := ledger_capture_target(e.path)
	if err != "" || target.digest != e.hash do return "", {}, false
	return skill_body_sha256(fmt.tprintf("receipt:%s:%v", p.patch_attempt, recorded)), e, recorded
}

// The full project paths bind the pin but never leave the core on this card.
@(private = "file")
proposal_patch_scope :: proc(scope: Artifact_Scope) -> (projects, harnesses, models: string) {
	labels := make([]string, len(scope.projects), context.temp_allocator)
	for path, i in scope.projects do labels[i] = filepath.base(path)
	return strings.join(labels, ",", context.temp_allocator), strings.join(scope.harnesses, ",", context.temp_allocator), strings.join(scope.models, ",", context.temp_allocator)
}

// Reserve the decision through exact cleanup, including the interval outside
// producer locks. An id alone isn't a revision, nor is cached mtime/size.
@(private = "file")
proposal_begin_decision :: proc(id: string, approving: bool) -> (card: Pending_Proposal, err: string) {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	if slice.contains(pending_patch_decisions[:], id) do return {}, "Patch decision already in progress"
	entries, lerr := pending_proposals_load_locked(fresh = true)
	if lerr != "" do return {}, lerr
	idx := -1
	for p, i in entries do if p.id == id {
		if idx >= 0 do return {}, "ambiguous proposal id"
		idx = i
	}
	if idx < 0 do return {}, "proposal id not found"
	card = entries[idx]
	if approving && card.patch_attempt != "" && (!proposal_is_skill_patch(card) || card.case_id == "") do return {}, PATCH_INTERRUPTED
	if proposal_is_skill_patch(card) {
		if approving {
			if _, conflict := proposal_patch_match(card, entries[:], idx); conflict do return {}, PATCH_CONFLICT
		}
		if len(pending_patch_decisions) == 0 do pending_patch_decisions = make([dynamic]string, runtime.heap_allocator())
		append(&pending_patch_decisions, card.id)
	}
	return card, ""
}

@(private = "file")
proposal_end_patch_decision :: proc(id: string) {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	for key, i in pending_patch_decisions do if key == id {
		unordered_remove(&pending_patch_decisions, i)
		if len(pending_patch_decisions) == 0 {
			delete(pending_patch_decisions)
			pending_patch_decisions = nil
		}
		break
	}
}

// A replacement must survive cleanup even if it arrived after the Case save.
@(private = "file")
proposal_exact_card_locked :: proc(card: Pending_Proposal, removing := false) -> ([dynamic]Pending_Proposal, int, string) {
	entries, err := pending_proposals_load_locked(fresh = true)
	if err != "" do return nil, -1, err
	idx := -1
	for p, i in entries do if p.id == card.id {
		if idx >= 0 || proposal_card_bytes(p) != proposal_card_bytes(card) do return nil, -1, "Proposal changed. Refresh Inbox."
		idx = i
	}
	if idx < 0 do return nil, -1, "Proposal gone. Refresh Inbox."
	if !removing {
		if _, conflict := proposal_patch_match(card, entries[:], idx); conflict do return nil, -1, PATCH_CONFLICT
	}
	return entries, idx, ""
}

@(private = "file")
proposal_remove_card :: proc(card: Pending_Proposal) -> string {
	sync.guard(&pending_proposals_mu)
	entries, idx, err := proposal_exact_card_locked(card, removing = true)
	if err != "" do return err
	ordered_remove(&entries, idx)
	_, err = pending_proposals_save_locked(entries[:])
	return err
}

// Under skills_mu. Lock producers before ledger admission. The admission ends
// before the caller refreshes usage, the index, harnesses or live state.
@(private = "package")
proposal_commit_patch :: proc(review: ^Proposal_Patch_Review, edit: Ledger_File_Edit = {}) -> (u64, string) {
	sync.guard(&pending_proposals_mu)
	entries, idx, err := proposal_exact_card_locked(review.card)
	if err != "" do return 0, err
	sync.guard(&atlas_cases_mu)
	store, cerr := atlas_cases_store_load_locked(fresh = true)
	if cerr != "" do return 0, cerr
	d, why := ledger_begin_admission()
	defer ledger_end_admission()
	if why != "" do return 0, why
	recovering := review.card.patch_attempt != ""
	written_cid: u64
	if !recovering {
		pin, stable, _ := proposal_patch_review(review.card, store.cases[:], review.scope)
		if pin == "" || pin != review.pin do return 0, "Patch, skill scope or Case changed. Refresh Inbox and review again."
		plan, perr := ledger_plan_files(&d, []Ledger_File_Edit{edit})
		if perr != "" do return 0, perr
		cid := plan.edit.entries[0].change_id
		_, identity := ledger_patch_identity(&d, cid)
		if identity == "" do return 0, "Could not identify the planned skill change"
		review.card.patch_attempt = proposal_patch_attempt(cid, pin, stable, identity)
		entries[idx] = review.card
		if ok, werr := pending_proposals_save_locked(entries[:]); !ok do return 0, werr
		if !ledger_sync_dir(pending_proposals_path()) do return 0, PATCH_INTERRUPTED
		if _, _, stale := proposal_exact_card_locked(review.card); stale != "" do return 0, stale
		store, cerr = atlas_cases_store_load_locked(fresh = true)
		if current, _, _ := proposal_patch_review(review.card, store.cases[:], review.scope); cerr != "" || current != pin do return 0, PATCH_INTERRUPTED
		if failure := ledger_execute_files(plan); failure != "" do return 0, fmt.tprintf("%s %s", PATCH_INTERRUPTED, failure)
		written_cid = cid
		// A successful write is not a Case receipt. Recheck both owners on disk.
		store, cerr = atlas_cases_store_load_locked(fresh = true)
		if cerr != "" do return written_cid, ""
		if current, _, _ := proposal_patch_review(review.card, store.cases[:], review.scope); current != pin do return written_cid, ""
	}
	cold := ledger_patch_disk()
	pin, saved, recorded := proposal_patch_receipt(review.card, store.cases[:], review.scope, &cold)
	if pin == "" || (recovering && pin != review.pin) {
		if !recovering do return written_cid, ""
		return 0, PATCH_INTERRUPTED
	}
	if _, _, stale := proposal_exact_card_locked(review.card); stale != "" {
		if !recovering do return written_cid, ""
		return 0, stale
	}
	if !ledger_sync_dir(saved.path) || !ledger_sync_dir(ledger_file_path()) {
		if !recovering do return written_cid, ""
		return 0, PATCH_INTERRUPTED
	}
	if !recorded {
		ok, _ := atlas_cases_mark_applied_locked(&store, review.card.case_id, saved.change_id, review.card.id, saved.ts, retain = true)
		if !ok do return saved.change_id, ""
	}
	// Confirm the durable receipt before letting the caller remove this card.
	if ledger_sync_dir(atlas_cases_path()) {
		if confirmed, err := atlas_cases_store_load_locked(fresh = true); err == "" {
			_, _, review.receipted = proposal_patch_review(review.card, confirmed.cases[:], review.scope, saved)
		}
	}
	return saved.change_id, ""
}

// ---- command handlers ----

proposal_list_apply :: proc(c: Proposal_List, caller: Caller) -> (Result, bool) {
	sync.lock(&pending_proposals_mu)
	entries, lerr := pending_proposals_load_locked(context.temp_allocator)
	sync.unlock(&pending_proposals_mu)
	if lerr != "" do return fail(lerr), false

	// Read USER.md / MEMORY.md ONCE under memory_write_mu for all proposals.
	mem_snap := memory_loaded_snapshot_read(context.temp_allocator)

	// Load skills snapshot ONCE (0 disk reads warm) if any skill patch or bulk customization proposal is present.
	skills_snap: []Skill_Record
	need_skills_snap := false
	for p in entries {
		if proposal_is_skill_patch(p) ||
		   (p.kind == "customization" && (p.custom_cmd_type == "skills_adopt_all" || p.custom_cmd_type == "skills_trust_all")) {
			need_skills_snap = true
			break
		}
	}
	if need_skills_snap {
		if recs, serr := skills_list_records(context.temp_allocator); serr == "" {
			skills_snap = recs[:]
		}
	}

	max_out := c.limit > 0 ? min(c.limit, PENDING_PROPOSALS_MAX_ENTRIES) : PENDING_PROPOSALS_MAX_ENTRIES

	// The linked Cases, once, for each card's cost, citations and counter.
	linked := make(map[string]Atlas_Case, 8, context.temp_allocator)
	cases: []Atlas_Case
	for p in entries {
		if p.case_id == "" do continue
		all_cases, _ := atlas_cases_list("", "", context.temp_allocator)
		cases = all_cases[:]
		for ac in cases do linked[ac.case_id] = ac
		break
	}

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"count":%d,"proposals":[`, len(entries))
	written := 0
	ledger: Ledger_Data
	for p in entries do if p.patch_attempt != "" { ledger = ledger_patch_disk(); break }
	#reverse for p, idx in entries {
		if written >= max_out do break
		if written > 0 do strings.write_byte(&b, ',')
		written += 1
		pres := proposal_compute_presentation(p, &mem_snap, skills_snap)
		patch_review := ""
		receipt: Ledger_Entry
		projects, harnesses, models, scope_key := p.scope_projects, p.scope_harnesses, p.scope_models, p.scope_key
		if proposal_is_skill_patch(p) {
			if p.case_id != "" {
				projects, harnesses, models = proposal_patch_scope(pres.patch_scope)
				scope_key = ""
			}
			if _, conflict := proposal_patch_match(p, entries[:], idx); conflict {
				pres.patch_error = PATCH_CONFLICT
			} else if p.patch_attempt != "" {
				if pres.current_body_hash != "" {
					patch_review, receipt, _ = proposal_patch_receipt(p, cases, pres.patch_scope, &ledger)
				}
				pres.stale = false
				if patch_review == "" do pres.patch_error = PATCH_INTERRUPTED
			} else if p.case_id != "" && pres.patch_error == "" && !pres.skill_locked {
				patch_review, _, _ = proposal_patch_review(p, cases, pres.patch_scope)
				if patch_review == "" do pres.patch_error = "This Case no longer has this patch waiting for review. Refresh Cases."
			}
			if pres.patch_error != "" {
				if p.case_id != "" do pres.delivery = ""
				pres.stale = true
				pres.preview, pres.patch_diff = "", nil
			}
		}
		strings.write_string(&b, `{"id":`); json_quote(&b, p.id)
		strings.write_string(&b, `,"kind":`); json_quote(&b, p.kind)
		if p.case_id != "" {
			strings.write_string(&b, `,"case_id":`); json_quote(&b, p.case_id)
		}
		strings.write_string(&b, `,"signature":`); json_quote(&b, p.signature)
		strings.write_string(&b, `,"scope_key":`); json_quote(&b, scope_key)
		strings.write_string(&b, `,"scope_projects":`); json_quote(&b, projects)
		strings.write_string(&b, `,"scope_harnesses":`); json_quote(&b, harnesses)
		strings.write_string(&b, `,"scope_models":`); json_quote(&b, models)
		strings.write_string(&b, `,"session_id":`); json_quote(&b, p.session_id)
		strings.write_string(&b, `,"summary":`); json_quote(&b, p.summary)
		strings.write_string(&b, `,"why":`); json_quote(&b, p.why)
		strings.write_string(&b, `,"suggested_scope":`); json_quote(&b, p.suggested_scope)
		seen := p.seen_sessions > 0 ? p.seen_sessions : 1
		fmt.sbprintf(&b, `,"seen_sessions":%d`, seen)
		if p.is_pattern {
			strings.write_string(&b, `,"is_pattern":true`)
		}
		if p.cluster_sig != "" {
			strings.write_string(&b, `,"cluster_sig":`); json_quote(&b, p.cluster_sig)
		}
		strings.write_string(&b, `,"similar_to":`); json_quote(&b, p.similar_to)
		strings.write_string(&b, `,"conflict_note":`); json_quote(&b, pres.conflict_note)
		strings.write_string(&b, `,"delivery":`); json_quote(&b, pres.delivery)
		strings.write_string(&b, `,"target_file":`); json_quote(&b, pres.target_file)
		strings.write_string(&b, `,"preview":`); json_quote(&b, pres.preview)
		strings.write_string(&b, `,"capacity_note":`); json_quote(&b, pres.capacity_note)
		if pres.loaded_target_file != "" {
			strings.write_string(&b, `,"loaded_target_file":`); json_quote(&b, pres.loaded_target_file)
		}
		if pres.loaded_capacity_note != "" {
			strings.write_string(&b, `,"loaded_capacity_note":`); json_quote(&b, pres.loaded_capacity_note)
		}
		if pres.loaded_preview != "" {
			strings.write_string(&b, `,"loaded_preview":`); json_quote(&b, pres.loaded_preview)
		}
		fmt.sbprintf(&b, `,"target_locked":%v`, pres.target_locked)
		is_skill_patch := proposal_is_skill_patch(p)
		if p.kind == "memory" {
			strings.write_string(&b, `,"mem_text":`); json_quote(&b, p.mem_text)
			strings.write_string(&b, `,"mem_kind":`); json_quote(&b, p.mem_kind)
			mem_tgt := p.mem_target != "" ? p.mem_target : "recall"
			strings.write_string(&b, `,"mem_target":`); json_quote(&b, mem_tgt)
			if p.mem_refs != "" {
				strings.write_string(&b, `,"mem_refs":`); json_quote(&b, p.mem_refs)
			}
			strings.write_string(&b, `,"supersedes_id":`); json_quote(&b, p.supersedes_id)
		} else if p.kind == "skill" || is_skill_patch {
			strings.write_string(&b, `,"skill_name":`); json_quote(&b, p.skill_name)
			if p.kind == "skill" {
				strings.write_string(&b, `,"skill_description":`); json_quote(&b, p.skill_description)
				if !c.brief {
					strings.write_string(&b, `,"skill_body":`); json_quote(&b, p.skill_body)
				}
				strings.write_string(&b, `,"skill_evidence":`); json_quote(&b, p.skill_evidence)
			}
			if is_skill_patch {
				strings.write_string(&b, `,"skill_op":`); json_quote(&b, p.skill_op)
				strings.write_string(&b, `,"skill_patch_text":`); json_quote(&b, p.skill_patch_text)
				fmt.sbprintf(&b, `,"skill_base_version":%d`, p.skill_base_version)
				strings.write_string(&b, `,"skill_base_hash":`); json_quote(&b, p.skill_base_hash)
				strings.write_string(&b, `,"current_body_hash":`); json_quote(&b, pres.current_body_hash)
				if patch_review != "" {
					strings.write_string(&b, `,"patch_review":`); json_quote(&b, patch_review)
					if receipt.change_id > 0 do fmt.sbprintf(&b, `,"patch_receipt":"%d"`, receipt.change_id)
				}
				fmt.sbprintf(&b, `,"stale":%v,"skill_locked":%v`, pres.stale, pres.skill_locked)
				strings.write_string(&b, `,"skill_created_by":`); json_quote(&b, pres.skill_created_by)
				strings.write_string(&b, `,"patch_diff":[`)
				for dl, di in pres.patch_diff {
					if di > 0 do strings.write_byte(&b, ',')
					json_quote(&b, dl)
				}
				strings.write_byte(&b, ']')
				if pres.patch_error != "" {
					strings.write_string(&b, `,"patch_error":`); json_quote(&b, pres.patch_error)
				}
			}
		} else if p.kind == "policy" {
			strings.write_string(&b, `,"policy_kind":`); json_quote(&b, p.policy_kind)
			if p.policy_rule != "" {
				strings.write_string(&b, `,"policy_rule":`); json_quote(&b, p.policy_rule)
			}
			fmt.sbprintf(&b, `,"policy_threshold":%d,"check_total_sessions":%d,"check_would_fire":%d,"check_enough_data":%v`, p.policy_threshold, p.check_total_sessions, p.check_would_fire, p.check_enough_data)
			if p.policy_shadow_mode {
				strings.write_string(&b, `,"policy_shadow_mode":true`)
			}
			if p.policy_shadow_days > 0 {
				fmt.sbprintf(&b, `,"policy_shadow_days":%d`, p.policy_shadow_days)
			}
			strings.write_string(&b, `,"check_summary":`); json_quote(&b, p.check_summary)
		} else if p.kind == "customization" {
			strings.write_string(&b, `,"custom_cmd_type":`); json_quote(&b, p.custom_cmd_type)
		} else if p.kind == "subagent_profile" {
			strings.write_string(&b, `,"profile_slug":`); json_quote(&b, p.profile_slug)
			strings.write_string(&b, `,"profile_op":`); json_quote(&b, p.profile_op != "" ? p.profile_op : "append_guidance")
			if !c.brief {
				strings.write_string(&b, `,"profile_text":`); json_quote(&b, p.profile_text)
			}
			strings.write_string(&b, `,"profile_expected_hash":`); json_quote(&b, p.profile_expected_hash)
			if p.profile_model != "" {
				strings.write_string(&b, `,"profile_model":`); json_quote(&b, p.profile_model)
			}
			if p.profile_thinking != "" {
				strings.write_string(&b, `,"profile_thinking":`); json_quote(&b, p.profile_thinking)
			}
			fmt.sbprintf(&b, `,"stale":%v`, pres.stale)
		} else if p.kind == "rule_proposal" {
			fmt.sbprintf(&b, `,"stale":%v`, pres.stale)
		}
		if proposal_is_v2_kind(p.kind) || p.raw_payload_json != "" {
			p_emit := p
			if p.kind == "rule_proposal" && pres.rule_safety_loosening {
				p_emit.rule_safety_loosening = true
			}
			strings.write_string(&b, `,"payload":`)
			_ = pending_proposal_write_v2_payload(&b, p_emit)
		}
		if lc, ok := linked[p.case_id]; ok && p.case_id != "" {
			strings.write_string(&b, `,"case":`)
			proposal_write_case_card(&b, lc, p.id)
		}
		fmt.sbprintf(&b, `,"created_ts":%d}`, p.created_ts)
	}
	strings.write_string(&b, `]}`)
	return {ok = true, data = strings.to_string(b)}, false
}

@(private = "file")
proposal_resolve_override_axis :: proc(axis, override_raw, default_raw: string) -> (val: string, err: string) {
	ov := strings.trim_space(override_raw)
	if ov == "" {
		return strings.trim_space(default_raw), ""
	}
	if scope_is_clear_token(ov) {
		return "", ""
	}
	items, _, perr := scope_parse_update_axis(axis, ov, context.temp_allocator)
	if perr != "" do return "", perr
	return strings.join(items, ", ", context.temp_allocator), ""
}

proposal_approve_apply :: proc(c: Proposal_Approve, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("proposal_approve requires the local user"), false
	}
	id := strings.trim_space(c.id)
	if id == "" do return fail("id is required"), false

	p, lerr := proposal_begin_decision(id, true)
	if lerr != "" do return fail(lerr), false
	defer if proposal_is_skill_patch(p) do proposal_end_patch_decision(id)
	linked_patch := proposal_is_skill_patch(p) && p.case_id != ""
	receipt_only := p.patch_attempt != ""
	if linked_patch != (c.patch_review != "") || (linked_patch && strings.trim_space(c.base_hash) == "") {
		return fail("Patch review is stale or missing. Refresh Inbox and review again on this Mac."), false
	}
	if linked_patch && (c.scope_projects != "" || c.scope_harnesses != "" || c.scope_models != "" || c.target != "") {
		return fail("A linked skill patch retains the skill's scope and target"), false
	}
	review: ^Proposal_Patch_Review

	eff_projects, e1 := proposal_resolve_override_axis("scope_projects", c.scope_projects, p.scope_projects)
	if e1 != "" do return fail(e1), false
	eff_harnesses, e2 := proposal_resolve_override_axis("scope_harnesses", c.scope_harnesses, p.scope_harnesses)
	if e2 != "" do return fail(e2), false
	eff_models, e3 := proposal_resolve_override_axis("scope_models", c.scope_models, p.scope_models)
	if e3 != "" do return fail(e3), false

	// Validate optional target override.
	req_target := strings.to_lower(strings.trim_space(c.target), context.temp_allocator)
	switch req_target {
	case "", "recall", "loaded", "user", "memory":
	case:
		return fail("target must be recall, loaded, user, or memory"), false
	}

	// Validate final combined scope (fail closed).
	if _, serr := scope_parse_csv_fields(eff_projects, eff_harnesses, eff_models, context.temp_allocator); serr != "" {
		return fail(serr), false
	}

	apply_res: Result
	if p.kind == "memory" {
		// Always strip any embedded [scope: ...] tag so an agent proposal can never override
		// the user's chosen scope.
		final_text := scope_strip_inline_tags(p.mem_text, context.temp_allocator)
		if final_text == "" do return fail("proposal memory text is empty"), false
		if inline_tag := proposal_format_inline_scope(eff_projects, eff_harnesses, eff_models); inline_tag != "" {
			final_text = fmt.tprintf("%s %s", final_text, inline_tag)
		}
		proj_tag := ""
		if eff_projects != "" {
			first_proj := eff_projects
			if comma := strings.index_byte(first_proj, ','); comma >= 0 {
				first_proj = strings.trim_space(first_proj[:comma])
			}
			proj_tag = memory_sanitize_tag(memory_project_label(first_proj))
		}

		// Resolve effective target: user override > proposal mem_target > "recall".
		raw_target := req_target != "" ? req_target : strings.to_lower(strings.trim_space(p.mem_target), context.temp_allocator)
		eff_target := "recall"
		switch raw_target {
		case "loaded":
			eff_target = p.mem_kind == "preference" ? "user" : "memory"
		case "user", "memory", "recall":
			eff_target = raw_target
		case "", "default":
			eff_target = "recall"
		}

		eff_refs := memory_clean_refs_csv(p.mem_refs, memory_refs_cap_for_target(eff_target), context.temp_allocator)
		if eff_target == "user" || eff_target == "memory" {
			if p.supersedes_id != "" {
				ver, entry_target, entry_locked, found, lerr := memory_lookup_entry_version(p.supersedes_id)
				if lerr != "" do return fail(lerr), false
				if !found {
					return fail(fmt.tprintf("cannot supersede ^%s: target memory entry no longer exists", p.supersedes_id)), false
				}
				if entry_locked {
					return fail(fmt.tprintf("refused: target entry ^%s is locked", p.supersedes_id)), false
				}
				if entry_target != eff_target {
					return fail(fmt.tprintf("refused: cannot supersede ^%s in %s when approving to %s", p.supersedes_id, entry_target, eff_target)), false
				}
				apply_res, _ = memory_write_apply(Memory_Write{
					op      = "supersede",
					id      = p.supersedes_id,
					version = ver,
					text    = final_text,
					tier    = "loaded",
					target  = eff_target,
					kind    = p.mem_kind,
					why     = p.why,
					source  = "user_approved",
					project = proj_tag,
					refs    = eff_refs,
				}, caller, ledger_who = "atlas", no_overflow_reroute = true)
			} else {
				apply_res, _ = memory_write_apply(Memory_Write{
					op      = "add",
					text    = final_text,
					tier    = "loaded",
					target  = eff_target,
					kind    = p.mem_kind,
					why     = p.why,
					source  = "user_approved",
					project = proj_tag,
					refs    = eff_refs,
				}, caller, ledger_who = "atlas", no_overflow_reroute = true)
			}
		} else {
			apply_res, _ = memory_write_apply(Memory_Write{
				op      = "add",
				text    = final_text,
				tier    = "recall",
				target  = "recall",
				kind    = p.mem_kind,
				why     = p.why,
				source  = "user_approved",
				project = proj_tag,
				refs    = eff_refs,
			}, caller, ledger_who = "atlas")
		}
	} else if proposal_is_skill_patch(p) {
		pin_hash := strings.trim_space(c.base_hash)
		if pin_hash == "" do pin_hash = p.skill_base_hash
		if linked_patch {
			review = new(Proposal_Patch_Review, context.temp_allocator)
			review^ = {card = p, pin = c.patch_review}
		}
		apply_res = skill_patch_approve(p.skill_name, p.skill_op, p.skill_patch_text, pin_hash, p.why, review = review)
	} else if p.kind == "skill" {
		apply_res, _ = skill_write_apply(Skill_Write{
			op              = "add",
			name            = p.skill_name,
			description     = p.skill_description,
			body            = p.skill_body,
			evidence        = p.skill_evidence,
			why             = p.why,
			scope_projects  = eff_projects,
			scope_harnesses = eff_harnesses,
			scope_models    = eff_models,
		}, caller, agent_proposed = true)
	} else if p.kind == "policy" {
		norm_h, herr := policy_validate_harnesses(eff_harnesses, context.temp_allocator)
		if herr != "" {
			return fail(herr), false
		}
		if norm_h == "" {
			norm_h = p.policy_kind == POLICY_KIND_COMMAND_GUARD ? "claude" : "pi"
		}
		eff_harnesses = norm_h
		pol_id := p.signature
		if !policy_id_valid(pol_id) {
			sig_kind := p.policy_kind == POLICY_KIND_COMMAND_GUARD && p.policy_rule != "" ? fmt.tprintf("%s:%s", p.policy_kind, p.policy_rule) : p.policy_kind
			pol_id = proposal_policy_signature(sig_kind, proposal_scope_key(eff_projects, eff_harnesses, eff_models, context.temp_allocator), context.temp_allocator)
		}
		saved, perr := policy_set_internal(
			id               = pol_id,
			kind             = p.policy_kind,
			enabled          = true,
			raw_threshold    = p.policy_threshold,
			raw_max_triggers = POLICY_DEFAULT_MAX_TRIGGERS,
			scope_projects   = eff_projects,
			scope_harnesses  = eff_harnesses,
			scope_models     = eff_models,
			why              = p.why,
			who              = "atlas-policy",
			allocator        = context.temp_allocator,
			rule             = p.policy_rule,
			shadow_mode      = p.policy_shadow_mode,
			shadow_days      = p.policy_shadow_days,
		)
		if perr != "" {
			apply_res = fail(perr)
		} else {
			apply_res = {ok = true, data = fmt.tprintf("enabled policy %s (%s, threshold=%d)", saved.id, saved.kind, saved.threshold)}
		}
	} else if p.kind == "customization" {
		// Strictly allowlist only the 7 customization mutation commands.
		switch p.custom_cmd_type {
		case "instructions_set", "instructions_adopt", "skill_set_scope",
		     "skill_trust_assets", "skill_adopt", "skills_adopt_all", "skills_trust_all":
		case:
			return fail("unsupported customization command in proposal"), false
		}
		if strings.trim_space(p.custom_cmd_json) == "" {
			return fail("customization proposal is missing command payload"), false
		}
		parsed_cmd, perr := parse_command(p.custom_cmd_json, context.temp_allocator)
		if perr != "" {
			return fail(fmt.tprintf("invalid customization proposal payload: %s", perr)), false
		}
		if command_type(parsed_cmd) != p.custom_cmd_type {
			return fail("customization proposal command type mismatch"), false
		}
		internal_caller := Caller{kind = .Internal}
		#partial switch cc in parsed_cmd {
		case Instructions_Set:
			apply_res, _ = instructions_set_apply(cc, internal_caller)
		case Instructions_Adopt:
			apply_res, _ = instructions_adopt_apply(cc, internal_caller)
		case Skill_Set_Scope:
			apply_res, _ = skill_set_scope_apply(cc, internal_caller)
		case Skill_Trust_Assets:
			apply_res, _ = skill_trust_assets_apply(cc, internal_caller)
		case Skill_Adopt:
			apply_res, _ = skill_adopt_apply(cc, internal_caller)
		case Skills_Adopt_All:
			apply_res, _ = skills_adopt_all_apply(cc, internal_caller)
		case Skills_Trust_All:
			apply_res, _ = skills_trust_all_apply(cc, internal_caller)
		case:
			return fail("unsupported customization command in proposal"), false
		}
	} else if p.kind == "subagent_profile" {
		slug, is_builtin, exists, raw_text, eff_base, _, rerr := subagent_profile_read_current(p.profile_slug, context.temp_allocator)
		if rerr != "" do return fail(rerr), false
		if !is_builtin && !exists {
			return fail("role must be worker, reviewer, researcher, simplifier, or an existing custom profile"), false
		}
		op := strings.to_lower(strings.trim_space(p.profile_op), context.temp_allocator)
		if op == "" do op = "append_guidance"

		// Security: reject YAML frontmatter injection in profile_text for EVERY op.
		if subagent_proposal_text_has_frontmatter(p.profile_text) {
			return fail("subagent_profile proposal text must not contain YAML frontmatter"), false
		}

		pin_hash := strings.trim_space(c.base_hash)
		if pin_hash == "" do pin_hash = strings.trim_space(p.profile_expected_hash)
		if pin_hash == SUBAGENT_PROFILE_HASH_ABSENT && exists {
			return fail("subagent profile was created on disk since this proposal was staged (expected_hash mismatch)"), false
		}

		cmd := Subagent_Profile_Set{
			role          = slug,
			expected_hash = pin_hash,
		}
		if m := strings.trim_space(p.profile_model); m != "" {
			cmd.model = m
		}
		if th := strings.trim_space(p.profile_thinking); th != "" {
			cmd.thinking = th
		}

		fm_prefix, existing_body, has_existing_fm := subagent_split_raw_frontmatter(exists ? raw_text : "")
		ptxt := strings.trim_space(p.profile_text)
		switch op {
		case "append_guidance":
			if ptxt != "" {
				if has_existing_fm {
					// Preserve existing frontmatter verbatim and append only to body.
					body_trimmed := strings.trim_right_space(existing_body)
					fm_hdr := strings.has_suffix(fm_prefix, "\n") ? fm_prefix : fmt.tprintf("%s\n", fm_prefix)
					if body_trimmed != "" {
						cmd.text = fmt.tprintf("%s%s\n\n%s\n", fm_hdr, body_trimmed, ptxt)
					} else {
						cmd.text = fmt.tprintf("%s\n%s\n", fm_hdr, ptxt)
					}
				} else {
					base_trimmed := strings.trim_right_space(eff_base)
					if base_trimmed != "" {
						cmd.text = fmt.tprintf("%s\n\n%s\n", base_trimmed, ptxt)
					} else {
						cmd.text = fmt.tprintf("%s\n", ptxt)
					}
				}
			}
		case "replace_text":
			if ptxt == "" do return fail("subagent_profile replace_text proposal is missing profile_text"), false
			if has_existing_fm {
				// Preserve existing frontmatter verbatim and replace only body.
				fm_hdr := strings.has_suffix(fm_prefix, "\n") ? fm_prefix : fmt.tprintf("%s\n", fm_prefix)
				cmd.text = fmt.tprintf("%s\n%s\n", fm_hdr, ptxt)
			} else {
				cmd.text = fmt.tprintf("%s\n", ptxt)
			}
		case "set_metadata":
			if cmd.model == nil && cmd.thinking == nil {
				return fail("subagent_profile set_metadata proposal has no metadata changes"), false
			}
		case:
			return fail("unsupported subagent_profile op"), false
		}
		apply_res, _ = subagent_profile_set_apply_ex(cmd, caller, ledger_who = "atlas", ledger_why = p.why)
	} else if p.kind == "rule_proposal" {
		if strings.trim_space(p.rule_id) != "" {
			apply_res, _ = rule_approve_apply(Rule_Approve{proposal_id = p.rule_id}, caller)
		} else {
			// Route strictly through instruction_rules.odin (enforcing 200L cap, 5/week cap, safety scans).
			tk := "global"
			tf := "AGENTS.md"
			raw_tgt := strings.trim_space(p.rule_target)
			if col := strings.index_byte(raw_tgt, ':'); col > 0 {
				tk = strings.to_lower(strings.trim_space(raw_tgt[:col]), context.temp_allocator)
				tf = strings.trim_space(raw_tgt[col + 1:])
			} else if raw_tgt != "" {
				tf = raw_tgt
			}
			if tf == "" do tf = "AGENTS.md"
			pid: u64 = 0
			if tk == "project" && strings.trim_space(p.rule_project_root) != "" {
				pid = atlas_find_registered_project_id(p.rule_project_root)
			}
			lines := make([dynamic]string, 0, 4, context.temp_allocator)
			rem := strings.trim_space(p.rule_text)
			for ln in strings.split_lines_iterator(&rem) {
				t := strings.trim_space(ln)
				if t != "" do append(&lines, t)
			}
			rp_res, _ := rule_propose_apply(Rule_Propose{
				target_kind     = tk,
				target_file     = tf,
				project_id      = pid,
				add_lines       = lines[:],
				evidence        = p.why != "" ? p.why : (p.summary != "" ? p.summary : "Atlas Inbox rule proposal"),
				target_friction = p.case_id != "" ? p.case_id : p.signature,
				why             = p.why,
			}, caller)
			if !rp_res.ok {
				apply_res = rp_res
			} else if strings.contains(rp_res.data, `"applied":false`) {
				// Held pending in instruction-rules.json (safety-loosening, skill_or_mod, or Safety Dial):
				// DO NOT auto-invoke rule_approve_apply and DO NOT mark the linked Case "applied"!
				// Remove from Inbox pending queue (now tracked in Rules UI) and return rp_res cleanly.
				_ = proposal_remove_card(p)
				atlas_live_state_sync()
				return {ok = true, data = rp_res.data}, false
			} else {
				apply_res = rp_res
			}
		}
	} else if p.kind == "triggered_lesson" {
		if verr := proposal_validate_triggered_lesson(p.trigger_kind, p.trigger_key, p.mem_text); verr != "" {
			return fail(verr), false
		}
		clean_text := scope_strip_inline_tags(p.mem_text, context.temp_allocator)
		if clean_text == "" do return fail("triggered_lesson mem_text is empty"), false
		canon_tk, _ := memory_normalize_trigger_kind(p.trigger_kind)
		final_text := clean_text
		if inline_tag := proposal_format_inline_scope(eff_projects, eff_harnesses, eff_models); inline_tag != "" {
			final_text = fmt.tprintf("%s %s", final_text, inline_tag)
		}
		proj_tag := p.project_tag
		if eff_projects != "" {
			first_proj := eff_projects
			if comma := strings.index_byte(first_proj, ','); comma >= 0 {
				first_proj = strings.trim_space(first_proj[:comma])
			}
			proj_tag = memory_sanitize_tag(memory_project_label(first_proj))
		}
		eff_refs := memory_clean_refs_csv(p.mem_refs, MEMORY_REFS_MAX_RECALL, context.temp_allocator)
		apply_res, _ = memory_write_apply(Memory_Write{
			op      = "add",
			text    = final_text,
			tier    = "recall",
			target  = "recall",
			kind    = p.mem_kind != "" ? p.mem_kind : "lesson",
			why     = p.why,
			source  = "user_approved",
			project = proj_tag,
			refs    = eff_refs,
		}, caller, ledger_who = "atlas", trigger_kind = canon_tk, trigger_key = strings.trim_space(p.trigger_key))
	} else if p.kind == "hygiene_cleanup" {
		// Curator-owned cleanup (curator_sweep.odin): supersedes into ARCHIVE.md with paired Ledger undo,
		// never touches FORGOTTEN.md or locked/pinned entries, and never mints user-approved survivors.
		apply_res = curator_hygiene_cleanup_approve(p, caller)
	} else if p.kind == "agents_md_promo" {
		apply_res, _ = agents_md_propose_apply(Agents_Md_Propose{
			project_root    = p.promo_project_root,
			apply           = true,
			expected_digest = p.promo_expected_digest,
		}, caller)
	} else if p.kind == "fix_brief" {
		// Safety invariant: approving/resolving a fix_brief NEVER auto-executes shell or agent commands.
		apply_res = {ok = true, data = fmt.tprintf(`{{"acknowledged":true,"target":%q,"commands_executed":0}}`,
			p.fix_target_name != "" ? fmt.tprintf("%s/%s", p.fix_target_kind, p.fix_target_name) : "fix_brief")}
	} else {
		return fail("unsupported proposal kind"), false
	}

	if !apply_res.ok {
		return fail(apply_res.error), false
	}

	// Update linked Atlas Case in atlas-cases.json when a case_id-linked proposal succeeds.
	warning := ""
	receipted := false
	if linked_patch {
		eff_projects, eff_harnesses, eff_models = proposal_patch_scope(review.scope)
		receipted, warning = review.receipted, review.warning
		p = review.card
		if !receipted {
			warning = fmt.tprintf("Skill saved (change #%d), but Case not updated. Refresh Inbox and check Activity & Audit.", review.change_id)
		}
	} else if p.case_id != "" {
		if p.kind == "fix_brief" {
			// "I fixed it": verify like any apply (baseline, then the 7-14 day verdict; a fix that
			// did not work reopens). Change id 0: nothing was changed here, so no undo is offered.
			// The watermark keeps the same card from coming back without a new report or session.
			_, _ = atlas_cases_mark_applied(p.case_id, 0, p.id, stamp_watermark = true)
		} else if p.kind == "hygiene_cleanup" && strings.has_prefix(apply_res.data, `{"applied":false`) {
			// Every curator item was skipped: nothing to verify or undo. Back to observed (CAS on this
			// card's link) so a later weekly pass re-stages only items that are still valid.
			moved, _ := atlas_cases_transition(p.case_id, Atlas_Case_Transition{to = "observed", from = {"change_ready"}, expect_linked = true, linked_from = p.id})
			if !moved {
				// Being investigated: clear the link so the investigation's end restores observed.
				_, _ = atlas_cases_transition(p.case_id, Atlas_Case_Transition{to = "investigating", from = {"investigating"}, expect_linked = true, linked_from = p.id})
			}
		} else {
			cid := proposal_extract_json_u64(apply_res.data, "change_id")
			_, _ = atlas_cases_mark_applied(p.case_id, cid, p.id)
		}
	}

	// A linked card stays in Inbox until its Case receipt is durable.
	if !linked_patch || receipted {
		if err := proposal_remove_card(p); err != "" {
			warning = "Applied, but Inbox cleanup failed. Refresh Inbox before deciding again."
		}
	}

	atlas_live_state_sync()
	if !receipt_only && proposal_counts_for_quality(p.kind) {
		_, _ = review_quality_record_decision(true, p.kind)
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"approved":true,"id":`); json_quote(&b, p.id)
	strings.write_string(&b, `,"kind":`); json_quote(&b, p.kind)
	if p.case_id != "" && (!linked_patch || receipted) {
		strings.write_string(&b, `,"case_id":`); json_quote(&b, p.case_id)
	}
	strings.write_string(&b, `,"scope_projects":`); json_quote(&b, eff_projects)
	strings.write_string(&b, `,"scope_harnesses":`); json_quote(&b, eff_harnesses)
	strings.write_string(&b, `,"scope_models":`); json_quote(&b, eff_models)
	strings.write_string(&b, `,"detail":`); json_quote(&b, apply_res.data)
	if warning != "" {
		strings.write_string(&b, `,"warning":`); json_quote(&b, warning)
	}
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

@(private = "package")
proposal_extract_json_u64 :: proc(raw, key: string) -> u64 {
	pat := fmt.tprintf(`"%s":`, key)
	idx := strings.index(raw, pat)
	if idx < 0 do return 0
	rest := strings.trim_left(raw[idx + len(pat):], " \t")
	end := 0
	for end < len(rest) && rest[end] >= '0' && rest[end] <= '9' {
		end += 1
	}
	if end == 0 do return 0
	v, ok := strconv.parse_u64(rest[:end])
	return ok ? v : 0
}

proposal_dismiss_apply :: proc(c: Proposal_Dismiss, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("proposal_dismiss requires the local user"), false
	}
	id := strings.trim_space(c.id)
	if id == "" do return fail("id is required"), false

	removed, err := proposal_begin_decision(id, false)
	if err != "" do return fail(err), false
	defer if proposal_is_skill_patch(removed) do proposal_end_patch_decision(id)

	rej_id := ""
	if c.remember {
		rej_surface := removed.kind
		rej_summary := removed.summary
		if proposal_is_skill_patch(removed) {
			rej_surface = "skill_patch"
			pt := removed.skill_patch_text != "" ? removed.skill_patch_text : removed.summary
			rej_summary = fmt.tprintf("%s/%s: %s", removed.skill_name, removed.skill_op, pt)
		}
		re, rok, rerr := rejection_record(removed.signature, rej_surface, removed.scope_key, rej_summary, c.reason, context.temp_allocator)
		if !rok {
			return fail(fmt.tprintf("failed to record rejection: %s", rerr)), false
		}
		rej_id = re.id
	}

	if err := proposal_remove_card(removed); err != "" do return fail(err), false

	if removed.case_id != "" {
		_, _ = atlas_cases_on_proposal_dismissed(removed.case_id, removed.id)
	}

	atlas_live_state_sync()

	if c.remember && proposal_counts_for_quality(removed.kind) {
		_, _ = review_quality_record_decision(false, removed.kind)
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"dismissed":true,"id":`); json_quote(&b, removed.id)
	fmt.sbprintf(&b, `,"remembered":%v`, c.remember)
	if rej_id != "" {
		strings.write_string(&b, `,"rejection_id":`); json_quote(&b, rej_id)
	}
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}
