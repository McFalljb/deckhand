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
	switch ov.harness_health.kind {
	case "ok", "auth", "failures", "provider":
	case:
		return false
	}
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
	}
	return true
}

// ---- atlas_overview (Atlas_Overview) ----

Atlas_Wire_Overview :: struct {
	pending_mods:                int                       `json:"pending_mods"`,
	pending_rules:               int                       `json:"pending_rules"`,
	pending_proposals:           int                       `json:"pending_proposals"`,
	draft_skills:                int                       `json:"draft_skills"`,
	total_pending:               int                       `json:"total_pending"`,
	review_budget:               Atlas_Wire_Review_Budget  `json:"review_budget"`,
	review_circuit:              Atlas_Wire_Review_Circuit `json:"review_circuit"`,
	mod_circuit:                 Atlas_Wire_Mod_Circuit    `json:"mod_circuit"`,
	memory:                      Atlas_Wire_Memory_Index   `json:"memory"`,
	synthesis_last_ts:           i64                       `json:"synthesis_last_ts"`,           // retired: always 0
	synthesis_eligible_clusters: int                       `json:"synthesis_eligible_clusters"`, // retired: always 0
	synthesis_active:            bool                      `json:"synthesis_active"`,            // retired: always false
	review_provider_error:       string                    `json:"review_provider_error,omitempty"`,
	auth_paused_model:           string                    `json:"auth_paused_model,omitempty"`, // only while an auth pause is on
	harness_health:              Atlas_Wire_Harness_Health `json:"harness_health"`,
	receipts:                    Atlas_Wire_Receipts       `json:"receipts"`,
	verifying:                   []Atlas_Wire_Verifying    `json:"verifying"`,                   // soonest deadline first
	paths:                       Atlas_Wire_Overview_Paths `json:"paths"`,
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

// Each is "" when the file or folder does not exist.
Atlas_Wire_Overview_Paths :: struct {
	user_md:          string `json:"user_md"`,
	memory_md:        string `json:"memory_md"`,
	forgotten_md:     string `json:"forgotten_md"`,
	review_prompt_md: string `json:"review_prompt_md"`,
	mods_dir:         string `json:"mods_dir"`,
}

// ---- proposal_list (Proposal_List) ----

Atlas_Wire_Proposal_List :: struct {
	count:     int                   `json:"count"`,     // all pending, not only the ones listed
	proposals: []Atlas_Wire_Proposal `json:"proposals"`, // newest first
}

// One pending proposal. The fields after target_locked depend on kind.
Atlas_Wire_Proposal :: struct {
	id:                    string   `json:"id"`,
	kind:                  string   `json:"kind"`, // customization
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
	similar_to:            string   `json:"similar_to"`,
	conflict_note:         string   `json:"conflict_note"`,
	delivery:              string   `json:"delivery"`,
	target_file:           string   `json:"target_file"`,
	preview:               string   `json:"preview"`,
	capacity_note:         string   `json:"capacity_note"`,
	target_locked:         bool     `json:"target_locked"`,
	custom_cmd_type:       string   `json:"custom_cmd_type,omitempty"`,
	created_ts:            i64      `json:"created_ts"`,
}

Atlas_Wire_Proposal_Approve :: struct {
	approved:        bool   `json:"approved"`,          // always true
	id:              string `json:"id"`,
	kind:            string `json:"kind"`,
	scope_projects:  string `json:"scope_projects"`,
	scope_harnesses: string `json:"scope_harnesses"`,
	scope_models:    string `json:"scope_models"`,
	detail:          string `json:"detail"`,            // the apply's own reply as text
	warning:         string `json:"warning,omitempty"`, // applied, but Inbox bookkeeping failed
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

// ---- synthesis_run (Synthesis_Run, not dry_run) ----
