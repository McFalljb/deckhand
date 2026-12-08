package main

// Unified Atlas Control Center + Dedicated Atlas Right Sidebar Health Card.
//
// Atlas is a first-class multi-tab session (home_session()) using Deckhand's standard
// top tab bar and pane/tab engine:
//   - Pinned tabs: Chat (Pi_Tab) + 6 management views (Inbox, Memory, Instructions & Skills,
//     Mods, Jobs, History & Safety as core.Atlas_View_Tab) rendered directly inside pane_layout().
//   - Dynamic tabs (files, shells, Claude/Codex, browser, changes, app) open beside the pinned
//     tabs after a subtle vertical divider and support full split-pane and ⌘W/⇧⌘T workflows.
//   - Dedicated Atlas Right Sidebar (reusing Deckhand's real right_column in ui.odin):
//       - Top: atlas_sidebar_health_card() — Atlas status + Model button + calm 1-line learning
//         status, expanding ONLY for real exceptions (breaker tripped, budget >90%, paused).
//       - Middle: Atlas's own live session panels (Subagents, Shells, Todos + mod panels).
//       - Bottom: Deckhand's standard Usage section.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:time"
import "core"
import jg "jsonguard"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

Atlas_Tab :: enum u8 {
	Chat,
	Inbox,
	Memory,
	Skills_Rules,
	Mods,
	Jobs,
	History_Safety,
}

ATLAS_TAB_LABELS := [Atlas_Tab]string {
	.Chat           = "Chat",
	.Inbox          = "Inbox",
	.Memory         = "Memory",
	.Skills_Rules   = "Instructions & Skills",
	.Mods           = "Mods",
	.Jobs           = "Jobs",
	.History_Safety = "History & Safety",
}

Atlas_Hit_Kind :: enum u8 {
	Model,
	Start,
	Notes,
	Open_Inbox,
	Open_Skills_Rules,
	Dial_Area,
	Atlas_Learns,
	Mods_Enabled,
	Prompt_Recall,
	Memory_Cross_Project,
	Mod_Allow_Hide_Rows,
	Pause_Learning,
	Pause_Mods,
	Resume_Learning,
	Resume_Mods,
	Mem_Search_Box,
	Mem_Search_Go,
	Mem_Rebuild,
	Mem_Hit,
	Mem_Mode_Browse,
	Mem_Mode_Search,
	Mem_Filter_All,
	Mem_Filter_Loaded,
	Mem_Filter_Recall,
	Mem_Row_Select,
	Mem_Load_More,
	Mem_Curate_Lock,
	Mem_Curate_Move_Memory,
	Mem_Curate_Move_User,
	Mem_Curate_Move_Recall,
	Mem_Curate_Forget,
	Mem_Curate_Forget_Cancel,
	Mem_Open_File,
	Quick_File,
	Sr_Search_Box,
	Sr_Search_Clear,
	Sr_Scope_Clear,
	Ledger_Refresh,
	Ledger_Check,
	Ledger_Undo,
	Job_New,
	Job_Run,
	Job_Open,
	Curator_Report_Open,
	Curator_Run,
	Review_Run,
	Synthesis_Run,
	Review_Model,
	Policy_Suggest,
	Proposal_Select,
	Proposal_Toggle_Details,
	Proposal_Scope_Toggle,
	Proposal_Scope_Project,
	Proposal_Scope_All,
	Proposal_Harness_Toggle,
	Proposal_Target_Loaded,
	Proposal_Target_Recall,
	Proposal_Approve,
	Proposal_Dismiss_Once,
	Proposal_Dismiss,
	Inbox_Show_More,
	Weekly_Learned_Undo,
	Policy_Toggle,
	Policy_Undo,
	Rejection_Restore,
	Mod_Reload_All,
	Mod_Restart_Safe,
	Mod_Approve,
	Mod_Disable,
	Mod_Revert,
	Mod_Reload,
	Mod_View_Code,
	Skill_Graduate,
	Skill_Open,
	Skill_Archive,
	Skill_Unarchive,
	Skill_Remove_Start,
	Native_Skill_Remove_Start,
	Skill_Remove_Toggle_Symlinks,
	Skill_Remove_Confirm,
	Skill_Remove_Cancel,
	Skill_Filter,
	Skill_Harness_Toggle,
	Skill_Scope_Toggle,
	Skill_Picker_Filter_Box,
	Skill_Picker_Filter_Clear,
	Skill_Picker_Global,
	Skill_Picker_Only_Focused,
	Skill_Picker_Toggle_Row,
	Skill_Picker_Apply,
	Skill_Picker_Cancel,
	Skill_Trust_Assets,
	Native_Skill_Open,
	Native_Skill_Adopt_Start,
	Native_Skill_Adopt_Scope_Global,
	Native_Skill_Adopt_Scope_Focused,
	Native_Skill_Adopt_Scope_Pick,
	Native_Skill_Adopt_Toggle_Archive,
	Native_Skill_Adopt_Rename,
	Native_Skill_Adopt_Confirm,
	Native_Skill_Adopt_Cancel,
	Skills_Adopt_All_Start,
	Skills_Adopt_All_Toggle_Archive,
	Skills_Adopt_All_Confirm,
	Skills_Adopt_All_Cancel,
	Skills_Trust_All,
	Inst_Edit_Global,
	Inst_Edit_Harness,
	Inst_Set_Mode,
	Inst_Preview_Toggle,
	Inst_Preview_Harness,
	Inst_Native_Open,
	Inst_Adopt_Start,
	Inst_Adopt_Set_Target,
	Inst_Adopt_Toggle_Archive,
	Inst_Adopt_Confirm,
	Inst_Adopt_Cancel,
	Subprof_Edit,
	Subprof_Preview_Toggle,
	Subprof_Reset,
	Subprof_Reset_Confirm,
	Subprof_Reset_Cancel,
	Subprof_Mode_Toggle,
	Subprof_Model_Menu,
	Subprof_Thinking_Menu,
	Subprof_Cross_Provider_Toggle,
	Subprof_Harness_Toggle,
	Subprof_Meta_Toggle,
	Subprof_Meta_Skill_Toggle,
	Subprof_Meta_Box,
	Subprof_Meta_Save,
	Subprof_Meta_Cancel,
	Subprof_Clone_Toggle,
	Subprof_Clone_Box,
	Subprof_Clone_Confirm,
	Subprof_Clone_Cancel,
	Subprof_New_Toggle,
	Subprof_New_Template,
	Subprof_New_Scope,
	Subprof_New_Box,
	Subprof_New_Confirm,
	Subprof_New_Cancel,
	Subprof_Custom_Open,
	Subprof_Custom_Adopt_Toggle,
	Subprof_Custom_Adopt_Archive,
	Subprof_Custom_Adopt_Confirm,
	Subprof_Custom_Adopt_Cancel,
	Subprof_Adopt_All_Start,
	Subprof_Adopt_All_Toggle_Archive,
	Subprof_Adopt_All_Confirm,
	Subprof_Adopt_All_Cancel,
	Adoption_Restore_Keep,
	Adoption_Restore_Remove,
	Adoption_Restore_Confirm,
	Adoption_Restore_Cancel,
	Rule_Approve,
	Rule_Reject,
	Rule_Drift_Lint,
	Rule_Prune,
}

Hit_Atlas :: struct {
	what: Atlas_Hit_Kind,
	idx:  int,
	uval: u64,
}

Atlas_Tab_Scope_Filter :: struct {
	active:       bool,
	project_root: string, // owned (canonical via core.scope_canonical_project)
	harness:      string, // owned ("pi" | "claude" | "codex" | "agy")
	model:        string, // owned
	label:        string, // owned
}

Atlas_Mem_Hit :: struct {
	id:      string,
	kind:    string,
	harness: string,
	date:    string,
	title:   string,
	excerpt: string,
}

Atlas_Mem_Mode :: enum u8 {
	Browse, // "What Atlas knows" (default)
	Search, // FTS5 search
}

Atlas_Mem_Filter :: enum u8 {
	All,
	Loaded, // "Every session"
	Recall, // "Only when relevant"
}

Atlas_Mem_Item :: struct {
	id:         string,
	version:    int,
	tier:       string, // "loaded" | "recall"
	kind:       string, // "fact" | "preference" | "lesson" | "project"
	source:     string,
	project:    string,
	locked:     bool,
	date:       string,
	file:       string, // relative: "memory/USER.md", etc.
	line:       int,
	line_chars: int,
	preview:    string,
	text:       string,
	mutating:   bool,
}

Atlas_Mem_Row_Kind :: enum u8 {
	Header,
	Entry,
	Load_More,
}

Atlas_Mem_Display_Row :: struct {
	kind:     Atlas_Mem_Row_Kind,
	label:    string,
	item_idx: int,
}

ATLAS_MEM_ROW_H :: f32(30)
ATLAS_MEM_DETAIL_H :: f32(160)

Atlas_Ledger_Change :: struct {
	change_id:    u64,
	entry_id:     string,
	kind:         string,
	action:       string,
	who:          string,
	why:          string,
	diff_summary: string,
	ts:           i64,
	undoable:     bool,
}

Atlas_Proposal_Row :: struct {
	id:                   string,
	kind:                 string, // "memory" | "skill" | "policy" | "customization" | "subagent_profile"
	signature:            string,
	scope_key:            string,
	scope_projects:       string,
	scope_harnesses:      string,
	scope_models:         string,
	session_id:           string,
	summary:              string,
	why:                  string,
	mem_text:             string,
	mem_kind:             string,
	mem_target:           string,
	supersedes_id:        string,
	suggested_scope:      string,
	seen_sessions:        int,
	similar_to:           string,
	conflict_note:        string,
	delivery:             string,
	target_file:          string,
	preview:              string,
	capacity_note:        string,
	loaded_target_file:   string,
	loaded_capacity_note: string,
	loaded_preview:       string,
	target_locked:        bool,
	skill_name:           string,
	skill_description:    string,
	skill_body:           string,
	skill_evidence:       string,
	skill_op:             string,
	skill_patch_text:     string,
	skill_base_version:   int,
	skill_base_hash:      string,
	current_body_hash:    string,
	stale:                bool,
	skill_locked:         bool,
	skill_created_by:     string,
	patch_error:          string,
	policy_kind:          string,
	policy_rule:          string,
	policy_threshold:     int,
	policy_shadow_mode:   bool,
	policy_shadow_days:   int,
	check_total_sessions: int,
	check_would_fire:     int,
	check_enough_data:    bool,
	check_summary:        string,
	custom_cmd_type:      string,
	profile_slug:         string,
	profile_op:           string,
	profile_text:         string,
	profile_model:        string,
	profile_thinking:     string,
	is_pattern:           bool,
	cluster_sig:          string,
	created_ts:           i64,
	// Local UI state for inline scope & delivery controls
	broad_projects:       bool,
	broad_harness:        bool,
	override_target:      string, // "" = default (mem_target), "loaded" = Every session, "recall" = Only when relevant
	live_check_summary:   string,
	mutating:             bool,
}

Atlas_Policy_Row :: struct {
	id:                       string,
	kind:                     string, // "error_streak_redirect" | "exact_retry_blocker" | "command_guard"
	rule:                     string, // vetted rule for command_guard ("" otherwise)
	enabled:                  bool,
	threshold:                int,
	max_triggers_per_session: int,
	scope_projects:           string,
	scope_harnesses:          string,
	scope_models:             string,
	shadow_mode:              bool,
	shadow_until_ts:          i64,
	shadow_active:            bool,
	shadow_hits_7d:           int,
	shadow_summary:           string,
	why:                      string,
	created_by:               string,
	nudge_text:               string,
	created_ts:               i64,
	updated_ts:               i64,
	matches_tab_scope:        bool,
	mutating:                 bool,
}

Atlas_Rejection_Row :: struct {
	id:             string,
	signature:      string,
	target_surface: string,
	scope_key:      string,
	summary:        string,
	reason:         string,
	created_ts:     i64,
	mutating:       bool,
}

Atlas_Mod_Row :: struct {
	id:           string,
	name:         string,
	version:      string,
	description:  string,
	claim:        string,
	metric:       string,
	status:       string,
	hold:         string,
	hash:         string,
	caps:         string,
	pending_caps: string,
	host_mode:    string,
	last_error:   string,
	errors:       int,
	mutating:     bool,
}

Atlas_Skill_Filter :: enum u8 {
	All,
	Deckhand,
	Native,
	Atlas_Learned,
	Shadowed,
	Archived,
}

ATLAS_SKILL_FILTER_LABELS := [Atlas_Skill_Filter]string {
	.All           = "All",
	.Deckhand      = "Deckhand",
	.Native        = "Native",
	.Atlas_Learned = "Atlas learned",
	.Shadowed      = "Shadowed",
	.Archived      = "Archived",
}

Atlas_Skill_Shadow :: struct {
	harness:        string,
	account:        string,
	source_path:    string,
	pi_native_wins: bool,
}

Atlas_Skill_Row :: struct {
	name:                string,
	description:         string,
	status:              string,
	created_by:          string,
	path:                string,
	scope_projects:      string,
	scope_harnesses:     string,
	scope_models:        string,
	scope_invalid:       bool,
	version:             int,
	usage_count:         int,
	locked:              bool,
	pinned:              bool,
	allow_atlas_patches: bool,
	assets_file_count:   int,
	assets_total_bytes:  int,
	assets_has_assets:   bool,
	assets_trusted:      bool,
	assets_dirty:        bool,
	shadowed_by:         []Atlas_Skill_Shadow,
	matches_tab_scope:   bool,
	mutating:            bool,
}

Atlas_Native_Skill_Row :: struct {
	name:                 string,
	description:          string,
	harness:              string,
	also_codex:           bool,
	account:              string,
	source_path:          string,
	is_symlink:           bool,
	has_symlink_ancestor: bool,
	can_archive:          bool,
	can_remove:           bool,
	already_in_deckhand:  bool,
	file_count:           int,
	asset_files:          string,
	linked_paths:         string,
	mutating:             bool,
}

Atlas_Native_Inst_File :: struct {
	harness:              string,
	account:              string,
	source_path:          string,
	filename:             string,
	digest:               string,
	bytes:                int,
	has_symlink_ancestor: bool,
	can_archive:          bool,
	read_only:            bool,
	linked_paths:         string,
}

Atlas_Skills_Adopt_All_State :: struct {
	active:         bool,
	count:          int,
	skipped_count:  int,
	digest:         string, // owned
	archive_source: bool,
}

Atlas_Harness_Inst :: struct {
	harness:           string,
	mode:              string,
	override_path:     string,
	override_text:     string,
	override_hash:     string,
	override_exists:   bool,
	effective_text:    string,
	effective_bytes:   int,
	estimated_tokens:  int,
	truncated:         bool,
	hook_cap_warning:  bool,
	duplicate_warning: bool,
	native_files:      []Atlas_Native_Inst_File,
	mutating:          bool,
}

ATLAS_HARNESS_COUNT :: 5
ATLAS_SKILL_HARNESS_STRIDE :: ATLAS_HARNESS_COUNT + 1

Atlas_Instructions_Data :: struct {
	loaded:           bool,
	global_path:      string,
	global_text:      string,
	global_hash:      string,
	global_exists:    bool,
	global_bytes:     int,
	global_lines:     int,
	global_tokens:    int,
	harnesses:        [ATLAS_HARNESS_COUNT]Atlas_Harness_Inst, // 0=pi, 1=claude, 2=codex, 3=agy, 4=copilot
	all_native_files: [dynamic]Atlas_Native_Inst_File,
}

ATLAS_SUBPROF_HARNESS_STRIDE :: 6

Atlas_Subagent_Shadow :: struct {
	harness:        string,
	account:        string,
	source_path:    string,
	scope_kind:     string,
	pi_native_wins: bool,
	reason:         string,
}

Atlas_Subagent_Profile :: struct {
	role:              string,
	slug:              string,
	is_builtin:        bool,
	scope_kind:        string, // "global" | "project"
	project_path:      string,
	title:             string,
	description:       string,
	read_only:         bool,
	mode:              string, // "writer" | "read-only"
	model:             string,
	thinking:          string,
	cross_provider:    bool,
	tools:             []string,
	exclude_tools:     []string,
	skills:            []string,
	mcp_servers:       []string,
	harnesses:         []string,
	projects:          []string,
	async:             bool,
	timeout_ms:        int,
	path:              string,
	exists:            bool,
	customized:        bool,
	text:              string,
	default_text:      string,
	hash:              string,
	bytes:             int,
	lines:             int,
	estimated_tokens:  int,
	shadowed_by:       []Atlas_Subagent_Shadow,
	mutating:          bool,
	matches_tab_scope: bool,
}

Atlas_Subagent_Custom_File :: struct {
	harness:             string,
	name:                string,
	path:                string,
	scope_kind:          string, // "global" | "project"
	project_path:        string,
	account:             string,
	format:              string, // "md" | "toml"
	can_archive:         bool,
	already_in_deckhand: bool,
	shadows:             []Atlas_Subagent_Shadow,
	bytes:               int,
	lines:               int,
	estimated_tokens:    int,
	mutating:            bool,
	matches_tab_scope:   bool,
}

Atlas_Subagent_Template :: struct {
	id:             string,
	title:          string,
	description:    string,
	mode:           string,
	thinking:       string,
	cross_provider: bool,
	tools:          []string,
	skills:         []string,
	mcp_servers:    []string,
}

Atlas_Subagent_Profiles_Data :: struct {
	loaded:       bool,
	agents_dir:   string,
	profiles:     [dynamic]Atlas_Subagent_Profile,
	custom_files: [dynamic]Atlas_Subagent_Custom_File,
	templates:    [dynamic]Atlas_Subagent_Template,
}

Atlas_Inst_Adopt_State :: struct {
	active:               bool,
	source_path:          string, // owned
	dest_path:            string, // owned
	target:               string, // owned ("global" | "pi" | "claude" | "codex" | "agy" | "copilot")
	harness:              string, // owned
	account:              string, // owned
	digest:               string, // owned
	bytes:                int,
	conflict:             bool,
	has_symlink_ancestor: bool,
	can_archive:          bool,
	archive_source:       bool,
}

Atlas_Skill_Adopt_State :: struct {
	active:               bool,
	source_path:          string, // owned
	slug:                 string, // owned
	description:          string, // owned
	harness:              string, // owned
	account:              string, // owned
	digest:               string, // owned
	asset_files:          string, // owned
	projects:             string, // owned (canonical CSV)
	file_count:           int,
	conflict:             bool,
	has_symlink_ancestor: bool,
	can_archive:          bool,
	archive_source:       bool,
}

ATLAS_SKILL_PICKER_MAX_ROWS :: 12

Atlas_Skill_Scope_Picker_Mode :: enum u8 {
	None,
	Deckhand_Skill,
	Adopt_Single,
}

Atlas_Skill_Project_Option :: struct {
	canonical:  string, // heap
	name:       string, // heap
	short_path: string, // heap
	selected:   bool,
	focused:    bool,
	open:       bool,
	pinned:     bool,
	newest_ns:  i64,
}

Atlas_Skill_Scope_Picker :: struct {
	mode:             Atlas_Skill_Scope_Picker_Mode,
	skill_name:       string,                             // heap
	expected_version: int,                                // captured on open for Deckhand_Skill CAS
	scope_invalid:    bool,                               // captured on open for invalid-scope clearing
	scope_harnesses:  string,                             // heap; captured on open for invalid-scope clearing
	applying:         bool,                               // true while Skill_Set_Scope from this picker is in flight
	selected:         [dynamic]string,                    // heap
	all_options:      [dynamic]Atlas_Skill_Project_Option, // heap
	visible:          [dynamic]Atlas_Skill_Project_Option, // heap; cached filtered/sorted rows (strings borrowed from all_options)
	visible_paths:    [dynamic]string,                    // heap; cached canonical paths matching visible
	visible_total:    int,                                // total matches before cap
	visible_dirty:    bool,                               // true when selected/all_options changed
	cached_query:     string,                             // heap; last trimmed query used to build visible
	projects_sig:     u64,                                // cheap O(1) signature of state.projects / open_sessions / pinned
	recompute_count:  int,                                // incremented on each cache recompute
	filter:           Text_Field,
}

Atlas_Skill_Remove_Confirm :: struct {
	active:           bool,
	kind:             string, // heap: "deckhand" | "native"
	name:             string, // heap
	source_path:      string, // heap
	expected_version: int,
	is_symlink:       bool,
	has_linked_paths: bool,
	cleanup_symlinks: bool,
}

Atlas_Adoption_Row :: struct {
	id:          string,
	kind:        string,
	harness:     string,
	account:     string,
	source_path: string,
	dest_path:   string,
	archived:    bool,
	restored:    bool,
	ts:          i64,
	restored_ts: i64,
}

Atlas_Adoption_Confirm_State :: struct {
	active:               bool,
	id:                   string, // owned
	source_path:          string, // owned
	dest_path:            string, // owned
	remove_deckhand_copy: bool,
	force_overwrite:      bool,
}

Atlas_Rule_Proposal_Row :: struct {
	id:               string,
	status:           string,
	target_kind:      string,
	target_file:      string,
	rel_key:          string,
	summary:          string,
	why:              string,
	evidence:         string,
	target_friction:  string,
	safety_loosening: bool,
	line_delta:       int,
	created_ts:       i64,
	mutating:         bool,
}

Atlas_Tracked_Rule_Row :: struct {
	rule_id:         string,
	target_kind:     string,
	target_file:     string,
	rel_key:         string,
	summary:         string,
	target_friction: string,
	baseline_rate:   f64,
	current_rate:    f64,
	status:          string,
	line_count:      int,
	matches_tab_scope: bool,
}

Atlas_Weekly_Learned_Row :: struct {
	id:        string,
	text:      string,
	why:       string,
	kind:      string,
	project:   string,
	ts:        i64,
	change_id: u64,
	mutating:  bool,
}

Atlas_Overview_Data :: struct {
	loaded:               bool,
	pending_mods:         int,
	pending_rules:        int,
	pending_proposals:    int,
	draft_skills:         int,
	total_pending:        int,
	budget_used_24h:      int,
	budget_daily_limit:   int,
	budget_remaining:     int,
	budget_sessions_24h:  int,
	rev_tripped:           bool,
	rev_undo_rate:         f64,
	rev_total:             int,
	rev_reverted:          int,
	rev_dismiss_tripped:   bool,
	rev_dismiss_decided:   int,
	rev_dismiss_dismissed: int,
	rev_dismiss_rate_pct:  f64,
	rev_reason:            string,
	mod_tripped:          bool,
	mod_undo_rate:        f64,
	mod_total:            int,
	mod_reverted:         int,
	mem_indexing:         bool,
	mem_docs:             int,
	mem_chunks:           int,
	mem_db_bytes:         i64,
	user_md:              string,
	memory_md:            string,
	forgotten_md:         string,
	review_prompt_md:     string,
	curator_report_md:    string,
	mods_dir:             string,
	synthesis_last_ts:    i64,
	synthesis_eligible:   int,
	synthesis_active:     bool,
	weekly_learned:       []Atlas_Weekly_Learned_Row,
}

ATLAS_LOAD_TIMEOUT :: 15 * time.Second
ATLAS_ACTION_TIMEOUT :: 30 * time.Second
ATLAS_LOAD_HEADER_DELAY :: 150 * time.Millisecond

Atlas_Inst_Adopt_Op :: enum u8 {
	None,
	Preview,
	Confirm,
}

Atlas_Skill_Adopt_Op :: enum u8 {
	None,
	Single_Preview,
	Single_Confirm,
	Bulk_Preview,
	Bulk_Confirm,
}

Atlas_Adopt_Restore_Req :: struct {
	id:                   string, // heap
	source_path:          string, // heap
	dest_path:            string, // heap
	remove_deckhand_copy: bool,
	force_overwrite:      bool,
	from_confirm:         bool,
}

Atlas_Skill_Scope_Req :: struct {
	name:         string, // heap
	label:        string, // heap
	err_fallback: string, // heap
	from_picker:  bool,
}

Atlas_Action_Poll_Status :: enum u8 {
	Idle,
	Pending,
	Done,
	Lost,
	Timed_Out,
}

Atlas_Op_Kind :: enum u8 {
	Policy_Check,
	Policy_Suggest,
	Memory_Curate,
	Ledger_Check,
	Ledger_Undo,
	Inst_Edit_Refresh,
	Inst_Edit_Create,
	Subprof_Edit_Refresh,
	Subprof_Edit_Create,
	Subprof_Reset,
	Subprof_Patch,
	Subprof_Create,
	Subprof_Clone,
	Subprof_Delete,
	Subprof_Adopt,
	Subprof_Adopt_All,
	Drift_Lint,
	Curator_Run,
	Review_Run,
	Proposal_Triage,
	Synthesis_Run,
	Weekly_Learned_Undo,
	Policy_Toggle,
	Rejection_Restore,
	Mod_Restart_Safe,
	Mod_Approve,
	Mod_Disable,
	Mod_Revert,
	Skill_Graduate,
	Skill_Archive,
	Skill_Unarchive,
	Skill_Remove,
	Skill_Trust_Assets,
	Inst_Set_Mode,
	Rule_Approve,
	Rule_Reject,
	Rule_Prune,
	Job_Open,
}

Atlas_Async_Op :: struct {
	kind:  Atlas_Op_Kind,
	async: Client_Async,
	key:   string, // heap; item id / target / proposal id for per-item in-flight guards
	arg1:  string, // heap; verb / op / label / mode
	arg2:  string, // heap; target / summary / path
	uval:  u64,    // change_id, etc.
	bval:  bool,   // refresh / next_enabled / broad_projects
}

Atlas_Async_Load :: struct {
	req_id:            string, // heap; non-empty while a separate-core request is in flight
	sent_at:           time.Tick,
	sock:              rawptr, // client.sock when sent (detects reconnect / link swap)
	loading:           bool,   // true while waiting for a separate-core reply
	dirty:             bool,   // another refresh was requested while in flight; send one follow-up on completion
	mutated_in_flight: bool,   // local row state was mutated (or marked mutating) while req_id was in flight
	header_shown:      bool,   // delayed header "Loading…" crossed ATLAS_LOAD_HEADER_DELAY
	err:               string, // heap; short error message if last load failed or timed out
}

Atlas_Mem_Browse_Req :: struct {
	seq:            u64,
	filter:         Atlas_Mem_Filter,
	reset:          bool,
	reset_scroll:   bool,
	preserve_pages: bool,
	staged:         bool,
	target_count:   int,
	pages_fetched:  int,
	max_pages:      int,
}

Atlas_Mem_Browse_Pending :: struct {
	active:         bool,
	reset:          bool,
	reset_scroll:   bool,
	preserve_pages: bool,
	target_count:   int,
}

Atlas_Mem_Browse_Stage :: struct {
	arena:       virtual.Arena,
	arena_init:  bool,
	items:       [dynamic]Atlas_Mem_Item,
	total:       int,
	has_more:    bool,
	next_cursor: string,
	has_caps:    bool,
	user_used:   int,
	user_cap:    int,
	memory_used: int,
	memory_cap:  int,
}

Atlas_Page_State :: struct {
	tab:                  Atlas_Tab, // mirrors the focused pane's Atlas view (or .Chat)
	visible_views:        bit_set[core.Atlas_View], // views visible across panes on the last sync
	pending_tab:          Atlas_Tab, // deferred Focus_Tab target while home_session materializes
	has_pending_tab:      bool,
	last_memory_sync_gen: u64,
	last_atlas_pending:   int,
	// Inbox keyboard triage state (pinned by proposal id across refreshes)
	inbox_selected:       int,
	inbox_expanded:       int, // -1 = none extra-expanded
	inbox_visible_limit:  int, // capped per-frame Clay layout (default 40)
	inbox_selected_id:    string, // owned
	inbox_expanded_id:    string, // owned
	// Skills & Rules single search box + real scope filter ("Atlas: what's applied to this tab")
	sr_field:             Text_Field,
	tab_scope_filter:     Atlas_Tab_Scope_Filter,
	// Overview cache
	ov_arena:             virtual.Arena,
	ov_arena_init:        bool,
	ov_load:              Atlas_Async_Load,
	overview:             Atlas_Overview_Data,
	// Proposals cache (Proposal_List)
	prop_arena:           virtual.Arena,
	prop_arena_init:      bool,
	prop_loaded:          bool,
	prop_load:            Atlas_Async_Load,
	proposals:            [dynamic]Atlas_Proposal_Row,
	// Runtime policies cache (Policy_List, pi only)
	pol_arena:            virtual.Arena,
	pol_arena_init:       bool,
	pol_loaded:           bool,
	pol_load:             Atlas_Async_Load,
	policies:             [dynamic]Atlas_Policy_Row,
	// Dismissed / rejected patterns cache (Rejection_List)
	rej_arena:            virtual.Arena,
	rej_arena_init:       bool,
	rej_loaded:           bool,
	rej_load:             Atlas_Async_Load,
	rejections:           [dynamic]Atlas_Rejection_Row,
	// Memory search
	mem_field:            Text_Field,
	mem_arena:            virtual.Arena,
	mem_arena_init:       bool,
	mem_open_arena:       virtual.Arena,
	mem_open_arena_init:  bool,
	mem_search_load:      Atlas_Async_Load,
	mem_search_seq:       u64,
	mem_search_req_seq:     u64,
	mem_search_req_query:   string, // heap
	mem_search_shown_query: string, // heap; query whose hits currently live in mem_hits
	mem_search_pending_q:   string, // heap
	mem_open_load:        Atlas_Async_Load,
	mem_open_seq:         u64,
	mem_open_req_seq:     u64,
	mem_open_req_id:      string, // heap
	mem_open_err_id:      string, // heap
	mem_hits:             [dynamic]Atlas_Mem_Hit,
	mem_note:             string,
	mem_open_id:          string,
	mem_open_body:        string,
	mem_searched:         bool,
	// Memory browser ("What Atlas knows", virtualized via core.files_visible)
	mem_mode:             Atlas_Mem_Mode,
	mem_filter:           Atlas_Mem_Filter,
	mem_browse_arena:     virtual.Arena,
	mem_browse_arena_init: bool,
	mem_browse_loaded:    bool,
	mem_browse_load:      Atlas_Async_Load,
	mem_browse_seq:       u64,
	mem_browse_req:       Atlas_Mem_Browse_Req,
	mem_browse_pending:   Atlas_Mem_Browse_Pending,
	mem_browse_stage:     Atlas_Mem_Browse_Stage,
	mem_items:            [dynamic]Atlas_Mem_Item,
	mem_rows:             [dynamic]Atlas_Mem_Display_Row,
	mem_total:            int,
	mem_has_more:         bool,
	mem_next_cursor:      string,
	mem_user_used:        int,
	mem_user_cap:         int,
	mem_memory_used:      int,
	mem_memory_cap:       int,
	mem_curate_err:       string, // owned
	mem_selected_id:      string, // owned
	mem_forget_confirm_id: string, // owned (two-step confirmation for Forget)
	mem_scroll:           f32,
	mem_view_h:           f32,
	mem_first:            int,
	mem_last:             int,
	// Ledger cache
	led_arena:            virtual.Arena,
	led_arena_init:       bool,
	led_loaded:           bool,
	led_load:             Atlas_Async_Load,
	led_changes:          [dynamic]Atlas_Ledger_Change,
	led_oob_count:        int,
	led_checked:          bool,
	// Jobs drawn ids
	jobs_arena:           virtual.Arena,
	jobs_arena_init:      bool,
	job_ids:              [dynamic]string,
	// Mods cache
	mods_arena:           virtual.Arena,
	mods_arena_init:      bool,
	mods_loaded:          bool,
	mods_load:            Atlas_Async_Load,
	mods:                 [dynamic]Atlas_Mod_Row,
	// Skills cache (Skills_Inventory: Deckhand + Native)
	skills_arena:         virtual.Arena,
	skills_arena_init:    bool,
	skills_loaded:        bool,
	skills_load:          Atlas_Async_Load,
	skills:               [dynamic]Atlas_Skill_Row,
	native_skills:        [dynamic]Atlas_Native_Skill_Row,
	skill_filter:         Atlas_Skill_Filter,
	skill_adopt:          Atlas_Skill_Adopt_State,
	skills_adopt_all:     Atlas_Skills_Adopt_All_State,
	skill_adopt_load:     Atlas_Async_Load,
	skill_adopt_op:       Atlas_Skill_Adopt_Op,
	skill_adopt_req_source: string, // heap
	skill_adopt_req_slug:   string, // heap
	skill_adopt_req_count:  int,
	skills_trust_all_load:  Atlas_Async_Load,
	skill_scope_load:     Atlas_Async_Load,
	skill_scope_req:      Atlas_Skill_Scope_Req,
	skill_picker:         Atlas_Skill_Scope_Picker,
	skill_remove_confirm: Atlas_Skill_Remove_Confirm,
	// Instructions cache (Instructions_Get)
	inst_arena:           virtual.Arena,
	inst_arena_init:      bool,
	inst_load:            Atlas_Async_Load,
	instructions:         Atlas_Instructions_Data,
	inst_preview_open:    bool,
	inst_preview_harness: int, // 0=pi, 1=claude, 2=codex
	inst_adopt:           Atlas_Inst_Adopt_State,
	inst_adopt_load:      Atlas_Async_Load,
	inst_adopt_op:        Atlas_Inst_Adopt_Op,
	inst_adopt_req_source: string, // heap
	inst_adopt_req_target: string, // heap
	// Subagent profiles cache (Subagent_Profiles_Get)
	subprof_arena:              virtual.Arena,
	subprof_arena_init:         bool,
	subprof_load:               Atlas_Async_Load,
	subagent_profiles:          Atlas_Subagent_Profiles_Data,
	subprof_preview_open:       bool,
	subprof_preview_idx:        int,
	subprof_reset_confirm_role: string, // heap; non-empty when inline Reset/Delete confirm is open for that key
	subprof_new_open:           bool,
	subprof_new_tpl_idx:        int,
	subprof_new_scope_project:  bool,
	subprof_new_err:            string, // heap; inline validation error in + New Subagent drawer
	subprof_new_slug_field:     Text_Field,
	subprof_clone_key:          string, // heap; atlas_subprof_key of profile being cloned (empty when closed)
	subprof_clone_slug_field:   Text_Field,
	subprof_meta_key:           string, // heap; atlas_subprof_key of profile in Skills/MCP editor (empty when closed)
	subprof_meta_field:         Text_Field,
	subprof_adopt_source:       string, // heap; source_path of native agent in Adopt drawer (empty when closed)
	subprof_adopt_archive:      bool,
	subprof_adopt_all_open:     bool,
	subprof_adopt_all_archive:  bool,
	// Adoption history cache (Adoption_List)
	adopt_arena:          virtual.Arena,
	adopt_arena_init:     bool,
	adopt_loaded:         bool,
	adopt_load:           Atlas_Async_Load,
	adoptions:            [dynamic]Atlas_Adoption_Row,
	adopt_confirm:        Atlas_Adoption_Confirm_State,
	adopt_restore_load:   Atlas_Async_Load,
	adopt_restore_req:    Atlas_Adopt_Restore_Req,
	// Rules cache
	rules_arena:          virtual.Arena,
	rules_arena_init:     bool,
	rules_loaded:         bool,
	rules_load:           Atlas_Async_Load,
	rule_proposals:       [dynamic]Atlas_Rule_Proposal_Row,
	tracked_rules:        [dynamic]Atlas_Tracked_Rule_Row,
	drift_summary:        string,
	// Non-blocking user-triggered actions (backed by Client_Async)
	ops:                  [dynamic]Atlas_Async_Op,
}

ATLAS_INBOX_PAGE_SIZE :: 40

atlas_page: Atlas_Page_State = {
	tab                 = .Chat,
	inbox_expanded      = -1,
	inbox_visible_limit = ATLAS_INBOX_PAGE_SIZE,
}

atlas_tab_to_view :: proc(tab: Atlas_Tab) -> (core.Atlas_View, bool) {
	switch tab {
	case .Chat:           return {}, false
	case .Inbox:          return .Inbox, true
	case .Memory:         return .Memory, true
	case .Skills_Rules:   return .Skills_Rules, true
	case .Mods:           return .Mods, true
	case .Jobs:           return .Jobs, true
	case .History_Safety: return .History_Safety, true
	}
	return {}, false
}

atlas_view_to_tab :: proc(v: core.Atlas_View) -> Atlas_Tab {
	switch v {
	case .Inbox:          return .Inbox
	case .Memory:         return .Memory
	case .Skills_Rules:   return .Skills_Rules
	case .Mods:           return .Mods
	case .Jobs:           return .Jobs
	case .History_Safety: return .History_Safety
	}
	return .Chat
}

atlas_scroll_id :: proc(v: core.Atlas_View) -> clay.ElementId {
	return clay.ID("atlas_tab_scroll", u32(v))
}

// True when Atlas is the active centre session and not covered by a full-centre page.
atlas_session_active :: proc() -> bool {
	cs := core.cur_view()
	return cs != nil && cs.home && !settings_page_shown() && !usage_page_shown() && !project_search_shown() && !deck_shown()
}

// The Atlas_View shown in the focused pane of the active Atlas session, if any.
atlas_active_view :: proc() -> (core.Atlas_View, bool) {
	if !atlas_session_active() do return {}, false
	cs := core.cur_view()
	if tab := core.pane_tab(cs, core.session_focused_pane(cs)); tab != nil {
		if av, is_av := tab.kind.(core.Atlas_View_Tab); is_av do return av.view, true
	}
	return {}, false
}

// True when view v is currently shown in ANY visible pane of the active Atlas session (supports split panes).
atlas_view_visible :: proc(v: core.Atlas_View) -> bool {
	if !atlas_session_active() do return false
	cs := core.cur_view()
	if cs == nil do return false
	if len(cs.panes) > 1 {
		for &p in cs.panes {
			if core.pane_zoom_hidden(cs, p.id) do continue
			if tab := core.pane_tab(cs, &p); tab != nil {
				if av, is_av := tab.kind.(core.Atlas_View_Tab); is_av && av.view == v do return true
			}
		}
		return false
	}
	if tab := core.pane_tab(cs, core.session_focused_pane(cs)); tab != nil {
		if av, is_av := tab.kind.(core.Atlas_View_Tab); is_av && av.view == v do return true
	}
	return false
}

@(private = "file")
atlas_target_tab_id :: proc(tab: Atlas_Tab) -> u64 {
	if v, is_v := atlas_tab_to_view(tab); is_v {
		if vt := core.home_view_tab(v); vt != nil do return vt.id
		return 0
	}
	if ht := core.home_tab(); ht != nil do return ht.id
	return 0
}

atlas_page_open :: proc(tab: Atlas_Tab = .Chat) {
	settings_page_off()
	usage_page_off()
	project_search_off()
	deck.on = false
	atlas_page.tab = tab
	if tab == .Inbox {
		atlas_page.inbox_visible_limit = ATLAS_INBOX_PAGE_SIZE
	}
	if state.home == 0 {
		if !client_separate() {
			r := core.run_command(core.Set_Home{open = true}, {kind = .UI})
			if !r.ok {
				atlas_page.has_pending_tab = false
				return
			}
		} else {
			ui_do(core.Set_Home{open = true})
		}
	} else if !state.home_open {
		ui_do(core.Set_Home{open = true})
	}
	if tid := atlas_target_tab_id(tab); tid != 0 {
		atlas_page.has_pending_tab = false
		ui_do(core.Focus_Tab{tid})
	} else {
		atlas_page.pending_tab = tab
		atlas_page.has_pending_tab = true
	}
	atlas_page.last_memory_sync_gen = state.memory_sync_gen
	atlas_page.last_atlas_pending = state.atlas_pending
	atlas_refresh_tab(tab)
	app.redraw = true
}

atlas_clear_tab_scope_filter :: proc() {
	f := &atlas_page.tab_scope_filter
	delete(f.project_root)
	delete(f.harness)
	delete(f.model)
	delete(f.label)
	f^ = {}
	atlas_recompute_tab_scope_matches()
	app.redraw = true
}

atlas_set_tab_scope_filter :: proc(cwd, harness, model: string) {
	atlas_clear_tab_scope_filter()
	canon := core.scope_canonical_project(cwd, context.temp_allocator)
	proj_name := canon != "" ? filepath.base(canon) : (cwd != "" ? filepath.base(cwd) : "this tab")
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, proj_name)
	if harness != "" {
		strings.write_string(&b, " · ")
		strings.write_string(&b, harness)
	}
	if model != "" {
		strings.write_string(&b, " · ")
		strings.write_string(&b, model)
	}
	atlas_page.tab_scope_filter = {
		active       = true,
		project_root = strings.clone(canon),
		harness      = strings.clone(harness),
		model        = strings.clone(model),
		label        = strings.clone(strings.to_string(b)),
	}
	atlas_recompute_tab_scope_matches()
	app.redraw = true
}

atlas_tab_scope_matches :: proc(projects_csv, harnesses_csv, models_csv: string) -> bool {
	f := &atlas_page.tab_scope_filter
	if !f.active do return true
	sc, err := core.scope_parse_csv_fields(projects_csv, harnesses_csv, models_csv, context.temp_allocator)
	if err != "" || sc.invalid do return false
	return core.scope_matches(sc, f.project_root, f.harness, f.model)
}

@(private = "file")
atlas_recompute_tab_scope_matches :: proc() {
	sf := &atlas_page.tab_scope_filter
	for &p in atlas_page.policies {
		p.matches_tab_scope = atlas_tab_scope_matches(p.scope_projects, p.scope_harnesses, p.scope_models)
	}
	for &sk in atlas_page.skills {
		if sf.active && sk.scope_invalid {
			sk.matches_tab_scope = false
		} else {
			sk.matches_tab_scope = atlas_tab_scope_matches(sk.scope_projects, sk.scope_harnesses, sk.scope_models)
		}
	}
	for &tr in atlas_page.tracked_rules {
		if sf.active && tr.target_kind == "project" {
			proj_dir := tr.target_file != "" ? filepath.dir(tr.target_file) : ""
			tr.matches_tab_scope = atlas_tab_scope_matches(proj_dir, "", "")
		} else {
			tr.matches_tab_scope = true
		}
	}
	for &sp in atlas_page.subagent_profiles.profiles {
		if !sf.active {
			sp.matches_tab_scope = true
			continue
		}
		h_ok := len(sp.harnesses) == 0 || sf.harness == ""
		if !h_ok {
			for h in sp.harnesses {
				if h == sf.harness {
					h_ok = true
					break
				}
			}
		}
		p_ok := true
		if sf.project_root != "" {
			if sp.scope_kind == "project" {
				p_ok = sp.project_path == sf.project_root
			} else if len(sp.projects) > 0 {
				p_ok = false
				for pr in sp.projects {
					if core.scope_canonical_project(pr, context.temp_allocator) == sf.project_root || pr == sf.project_root {
						p_ok = true
						break
					}
				}
			}
		}
		sp.matches_tab_scope = h_ok && p_ok
	}
	for &cf in atlas_page.subagent_profiles.custom_files {
		if !sf.active {
			cf.matches_tab_scope = true
			continue
		}
		h_ok := sf.harness == "" || cf.harness == sf.harness
		p_ok := cf.scope_kind != "project" || sf.project_root == "" || cf.project_path == sf.project_root
		cf.matches_tab_scope = h_ok && p_ok
	}
}

// Opens Atlas -> Skills & Rules filtered via core.scope_matches for the focused coding tab's
// canonical project root, harness, and model.
atlas_open_applied_to_tab :: proc() {
	tab := core.active_tab_view()
	cs := core.cur_view()
	cwd := cs != nil ? cs.cwd : ""
	harness := "pi"
	model := ""
	if tab != nil {
		#partial switch k in tab.kind {
		case core.Pi_Tab:
			harness = "pi"
			model = k.model
		case core.Claude_Tab:
			switch k.harness {
			case .Pi:     harness = "pi"
			case .Claude: harness = "claude"
			case .Codex:  harness = "codex"
			case .Agy:     harness = "agy"
			case .Copilot: harness = "copilot"
			}
		}
	}
	atlas_page_open(.Skills_Rules)
	tf_set(&atlas_page.sr_field, "")
	atlas_set_tab_scope_filter(cwd, harness, model)
	toast_show(fmt.tprintf("Showing what applies to %s", atlas_page.tab_scope_filter.label))
	app.redraw = true
}

// Called from ui_layout BEFORE clay.BeginLayout() so all state sync & refreshes happen outside layout.
atlas_page_sync :: proc() {
	if !atlas_session_active() {
		atlas_page.visible_views = {}
		if !client_separate() do atlas_page.has_pending_tab = false
		atlas_clear_atlas_focus()
		return
	}
	if atlas_page_tick() do app.redraw = true
	if atlas_page.has_pending_tab {
		if tid := atlas_target_tab_id(atlas_page.pending_tab); tid != 0 {
			atlas_page.has_pending_tab = false
			ui_do(core.Focus_Tab{tid})
		}
	}
	if av, has_av := atlas_active_view(); has_av {
		atlas_page.tab = atlas_view_to_tab(av)
	} else {
		atlas_page.tab = .Chat
	}
	// Clear Atlas field focus if the user switched away from the view owning that field.
	if state.focus_widget == "atlas_memory_search" && !atlas_view_visible(.Memory) {
		ui_do(core.Set_Focus{""})
	} else if (state.focus_widget == "atlas_sr_search" || state.focus_widget == "atlas_skill_proj_filter" || state.focus_widget == "atlas_subprof_slug" || state.focus_widget == "atlas_subprof_clone_slug" || state.focus_widget == "atlas_subprof_meta_input") && !atlas_view_visible(.Skills_Rules) {
		ui_do(core.Set_Focus{""})
	}

	cur_views: bit_set[core.Atlas_View]
	for v in core.Atlas_View do if atlas_view_visible(v) do cur_views += {v}
	newly_shown := cur_views - atlas_page.visible_views
	if .Skills_Rules not_in cur_views {
		atlas_skill_picker_clear()
		atlas_skill_remove_confirm_clear()
		atlas_subprof_reset_confirm_clear()
	}
	atlas_page.visible_views = cur_views

	if !atlas_page.overview.loaded {
		if atlas_page.ov_load.loading do return
		if atlas_page.ov_load.err == "" {
			atlas_page.last_memory_sync_gen = state.memory_sync_gen
			atlas_page.last_atlas_pending = state.atlas_pending
			atlas_overview_refresh()
			for v in cur_views do atlas_refresh_tab(atlas_view_to_tab(v), refresh_overview = false)
			return
		}
	}
	for v in newly_shown {
		if v == .Inbox do atlas_page.inbox_visible_limit = ATLAS_INBOX_PAGE_SIZE
		atlas_refresh_tab(atlas_view_to_tab(v))
	}
	if state.atlas_pending != atlas_page.last_atlas_pending {
		atlas_page.last_atlas_pending = state.atlas_pending
		atlas_overview_refresh()
		for v in cur_views do atlas_refresh_tab(atlas_view_to_tab(v), refresh_overview = false)
	}
	if state.memory_sync_gen != atlas_page.last_memory_sync_gen {
		atlas_page.last_memory_sync_gen = state.memory_sync_gen
		atlas_overview_refresh()
		if .Memory in cur_views && atlas_page.mem_mode == .Browse {
			atlas_memory_browse_refresh(reset = true, reset_scroll = false, preserve_pages = true)
		}
		if atlas_page.mem_searched && strings.trim_space(tf_text(&atlas_page.mem_field)) != "" {
			atlas_memory_do_search()
		}
	}
	if .Memory in cur_views && atlas_page.mem_mode == .Browse && !atlas_page.mem_browse_loaded && !atlas_page.mem_browse_load.loading && atlas_page.mem_browse_load.err == "" {
		atlas_memory_browse_refresh(reset = true, reset_scroll = true)
	}
}

atlas_page_close :: proc() {
	if atlas_page.inst_adopt_op == .Preview {
		atlas_inst_adopt_op_clear(abandon = true)
	}
	if atlas_page.skill_adopt_op == .Single_Preview || atlas_page.skill_adopt_op == .Bulk_Preview {
		atlas_skill_adopt_op_clear(abandon = true)
	}
	atlas_op_cancel(.Policy_Check)
	atlas_skill_picker_clear()
	atlas_skill_remove_confirm_clear()
	atlas_subprof_reset_confirm_clear()
	atlas_page.has_pending_tab = false
	if editor_bar_focused() do ui_do(core.Set_Focus{""})
	if state.home_open {
		ui_do(core.Set_Home{open = false})
	}
	app.redraw = true
}

// ---- data loading (via client_run + jsonguard) ----

@(private = "file")
atlas_ov_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.ov_arena_init do virtual.arena_destroy(&atlas_page.ov_arena)
	_ = virtual.arena_init_growing(&atlas_page.ov_arena)
	atlas_page.ov_arena_init = true
	return virtual.arena_allocator(&atlas_page.ov_arena)
}

atlas_prop_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.prop_arena_init do virtual.arena_destroy(&atlas_page.prop_arena)
	_ = virtual.arena_init_growing(&atlas_page.prop_arena)
	atlas_page.prop_arena_init = true
	a := virtual.arena_allocator(&atlas_page.prop_arena)
	atlas_page.proposals = make([dynamic]Atlas_Proposal_Row, 0, 0, a)
	return a
}

@(private = "file")
atlas_pol_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.pol_arena_init do virtual.arena_destroy(&atlas_page.pol_arena)
	_ = virtual.arena_init_growing(&atlas_page.pol_arena)
	atlas_page.pol_arena_init = true
	a := virtual.arena_allocator(&atlas_page.pol_arena)
	atlas_page.policies = make([dynamic]Atlas_Policy_Row, 0, 0, a)
	return a
}

@(private = "file")
atlas_rej_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.rej_arena_init do virtual.arena_destroy(&atlas_page.rej_arena)
	_ = virtual.arena_init_growing(&atlas_page.rej_arena)
	atlas_page.rej_arena_init = true
	a := virtual.arena_allocator(&atlas_page.rej_arena)
	atlas_page.rejections = make([dynamic]Atlas_Rejection_Row, 0, 0, a)
	return a
}

@(private = "file")
atlas_mem_open_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.mem_open_arena_init do virtual.arena_destroy(&atlas_page.mem_open_arena)
	_ = virtual.arena_init_growing(&atlas_page.mem_open_arena)
	atlas_page.mem_open_arena_init = true
	atlas_page.mem_open_id = ""
	atlas_page.mem_open_body = ""
	return virtual.arena_allocator(&atlas_page.mem_open_arena)
}

@(private = "file")
atlas_mem_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.mem_arena_init do virtual.arena_destroy(&atlas_page.mem_arena)
	_ = virtual.arena_init_growing(&atlas_page.mem_arena)
	atlas_page.mem_arena_init = true
	a := virtual.arena_allocator(&atlas_page.mem_arena)
	atlas_page.mem_hits = make([dynamic]Atlas_Mem_Hit, a)
	atlas_page.mem_note = ""
	_ = atlas_mem_open_reset_arena()
	return a
}

@(private = "file")
atlas_jobs_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.jobs_arena_init do virtual.arena_destroy(&atlas_page.jobs_arena)
	_ = virtual.arena_init_growing(&atlas_page.jobs_arena)
	atlas_page.jobs_arena_init = true
	a := virtual.arena_allocator(&atlas_page.jobs_arena)
	atlas_page.job_ids = make([dynamic]string, a)
	return a
}

@(private = "file")
atlas_clear_atlas_focus :: proc() {
	if strings.has_prefix(state.focus_widget, "atlas_") {
		ui_do(core.Set_Focus{""})
	}
}

@(private = "file")
atlas_led_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.led_arena_init do virtual.arena_destroy(&atlas_page.led_arena)
	_ = virtual.arena_init_growing(&atlas_page.led_arena)
	atlas_page.led_arena_init = true
	a := virtual.arena_allocator(&atlas_page.led_arena)
	atlas_page.led_changes = make([dynamic]Atlas_Ledger_Change, a)
	return a
}

@(private = "file")
atlas_mods_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.mods_arena_init do virtual.arena_destroy(&atlas_page.mods_arena)
	_ = virtual.arena_init_growing(&atlas_page.mods_arena)
	atlas_page.mods_arena_init = true
	a := virtual.arena_allocator(&atlas_page.mods_arena)
	atlas_page.mods = make([dynamic]Atlas_Mod_Row, 0, 0, a)
	return a
}

@(private = "file")
atlas_skills_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.skills_arena_init do virtual.arena_destroy(&atlas_page.skills_arena)
	_ = virtual.arena_init_growing(&atlas_page.skills_arena)
	atlas_page.skills_arena_init = true
	a := virtual.arena_allocator(&atlas_page.skills_arena)
	atlas_page.skills = make([dynamic]Atlas_Skill_Row, 0, 0, a)
	atlas_page.native_skills = make([dynamic]Atlas_Native_Skill_Row, 0, 0, a)
	return a
}

@(private = "file")
atlas_inst_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.inst_arena_init do virtual.arena_destroy(&atlas_page.inst_arena)
	_ = virtual.arena_init_growing(&atlas_page.inst_arena)
	atlas_page.inst_arena_init = true
	a := virtual.arena_allocator(&atlas_page.inst_arena)
	atlas_page.instructions = {}
	atlas_page.instructions.all_native_files = make([dynamic]Atlas_Native_Inst_File, 0, 0, a)
	return a
}

atlas_subprof_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.subprof_arena_init do virtual.arena_destroy(&atlas_page.subprof_arena)
	_ = virtual.arena_init_growing(&atlas_page.subprof_arena)
	atlas_page.subprof_arena_init = true
	a := virtual.arena_allocator(&atlas_page.subprof_arena)
	atlas_page.subagent_profiles = {}
	atlas_page.subagent_profiles.profiles = make([dynamic]Atlas_Subagent_Profile, 0, 8, a)
	atlas_page.subagent_profiles.custom_files = make([dynamic]Atlas_Subagent_Custom_File, 0, 4, a)
	atlas_page.subagent_profiles.templates = make([dynamic]Atlas_Subagent_Template, 0, 8, a)
	return a
}

atlas_adopt_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.adopt_arena_init do virtual.arena_destroy(&atlas_page.adopt_arena)
	_ = virtual.arena_init_growing(&atlas_page.adopt_arena)
	atlas_page.adopt_arena_init = true
	a := virtual.arena_allocator(&atlas_page.adopt_arena)
	atlas_page.adoptions = make([dynamic]Atlas_Adoption_Row, 0, 0, a)
	return a
}

atlas_inst_adopt_clear :: proc() {
	s := &atlas_page.inst_adopt
	delete(s.source_path)
	delete(s.dest_path)
	delete(s.target)
	delete(s.harness)
	delete(s.account)
	delete(s.digest)
	s^ = {}
}

atlas_skill_adopt_clear :: proc() {
	s := &atlas_page.skill_adopt
	delete(s.source_path)
	delete(s.slug)
	delete(s.description)
	delete(s.harness)
	delete(s.account)
	delete(s.digest)
	delete(s.asset_files)
	delete(s.projects)
	s^ = {}
	if atlas_page.skill_picker.mode == .Adopt_Single {
		atlas_skill_picker_clear()
	}
}

atlas_skill_picker_clear :: proc() {
	heap := runtime.heap_allocator()
	p := &atlas_page.skill_picker
	delete(p.skill_name, heap)
	delete(p.scope_harnesses, heap)
	for s in p.selected do delete(s, heap)
	delete(p.selected)
	delete(p.visible)
	for o in p.all_options {
		delete(o.canonical, heap)
		delete(o.name, heap)
		delete(o.short_path, heap)
	}
	delete(p.all_options)
	for v in p.visible_paths do delete(v, heap)
	delete(p.visible_paths)
	delete(p.cached_query, heap)
	delete(p.filter.buf)
	p^ = {}
	if state.focus_widget == "atlas_skill_proj_filter" {
		ui_do(core.Set_Focus{""})
	}
}

atlas_skill_remove_confirm_clear :: proc() {
	heap := runtime.heap_allocator()
	rc := &atlas_page.skill_remove_confirm
	delete(rc.kind, heap)
	delete(rc.name, heap)
	delete(rc.source_path, heap)
	rc^ = {}
}

atlas_subprof_reset_confirm_clear :: proc() {
	delete(atlas_page.subprof_reset_confirm_role, runtime.heap_allocator())
	atlas_page.subprof_reset_confirm_role = ""
}

atlas_subprof_reset_confirm_set :: proc(role: string) {
	role_t := strings.clone(role, context.temp_allocator)
	atlas_subprof_reset_confirm_clear()
	if role_t != "" {
		atlas_page.subprof_reset_confirm_role = strings.clone(role_t, runtime.heap_allocator())
	}
}

atlas_subprof_new_err_clear :: proc() {
	delete(atlas_page.subprof_new_err, runtime.heap_allocator())
	atlas_page.subprof_new_err = ""
}

atlas_subprof_new_err_set :: proc(msg: string) {
	msg_t := strings.clone(msg, context.temp_allocator)
	atlas_subprof_new_err_clear()
	if msg_t != "" {
		atlas_page.subprof_new_err = strings.clone(msg_t, runtime.heap_allocator())
	}
}

atlas_subprof_clone_clear :: proc() {
	delete(atlas_page.subprof_clone_key, runtime.heap_allocator())
	atlas_page.subprof_clone_key = ""
}

atlas_subprof_clone_set :: proc(key: string) {
	key_t := strings.clone(key, context.temp_allocator)
	atlas_subprof_clone_clear()
	if key_t != "" {
		atlas_page.subprof_clone_key = strings.clone(key_t, runtime.heap_allocator())
	}
}

atlas_subprof_meta_clear :: proc() {
	delete(atlas_page.subprof_meta_key, runtime.heap_allocator())
	atlas_page.subprof_meta_key = ""
}

atlas_subprof_meta_set :: proc(key: string) {
	key_t := strings.clone(key, context.temp_allocator)
	atlas_subprof_meta_clear()
	if key_t != "" {
		atlas_page.subprof_meta_key = strings.clone(key_t, runtime.heap_allocator())
	}
}

atlas_subprof_adopt_clear :: proc() {
	delete(atlas_page.subprof_adopt_source, runtime.heap_allocator())
	atlas_page.subprof_adopt_source = ""
}

atlas_subprof_adopt_set :: proc(source_path: string) {
	src_t := strings.clone(source_path, context.temp_allocator)
	atlas_subprof_adopt_clear()
	if src_t != "" {
		atlas_page.subprof_adopt_source = strings.clone(src_t, runtime.heap_allocator())
	}
}

@(private = "file")
atlas_subprof_find_by_key :: proc(key: string) -> int {
	if key == "" do return -1
	for p, i in atlas_page.subagent_profiles.profiles {
		if atlas_subprof_key(p, context.temp_allocator) == key do return i
	}
	return -1
}

@(private = "file")
atlas_subprof_find_custom_by_path :: proc(src_path: string) -> int {
	if src_path == "" do return -1
	for cf, i in atlas_page.subagent_profiles.custom_files {
		if cf.path == src_path do return i
	}
	return -1
}

atlas_skills_adopt_all_clear :: proc() {
	s := &atlas_page.skills_adopt_all
	delete(s.digest)
	s^ = {}
}

atlas_adopt_confirm_clear :: proc() {
	c := &atlas_page.adopt_confirm
	delete(c.id)
	delete(c.source_path)
	delete(c.dest_path)
	c^ = {}
}

@(private = "file")
atlas_adopt_confirm_set :: proc(id, source_path, dest_path: string, remove_copy, force_overwrite: bool) {
	id_c := strings.clone(id)
	src_c := strings.clone(source_path)
	dst_c := strings.clone(dest_path)
	atlas_adopt_confirm_clear()
	atlas_page.adopt_confirm = {
		active               = true,
		id                   = id_c,
		source_path          = src_c,
		dest_path            = dst_c,
		remove_deckhand_copy = remove_copy,
		force_overwrite      = force_overwrite,
	}
}

atlas_inst_adopt_op_clear :: proc(abandon := false) {
	atlas_load_drop(&atlas_page.inst_adopt_load, abandon = abandon)
	atlas_load_set_err(&atlas_page.inst_adopt_load, "")
	atlas_page.inst_adopt_op = .None
	atlas_load_str_set(&atlas_page.inst_adopt_req_source, "")
	atlas_load_str_set(&atlas_page.inst_adopt_req_target, "")
}

atlas_skill_adopt_op_clear :: proc(abandon := false) {
	atlas_load_drop(&atlas_page.skill_adopt_load, abandon = abandon)
	atlas_load_set_err(&atlas_page.skill_adopt_load, "")
	atlas_page.skill_adopt_op = .None
	atlas_load_str_set(&atlas_page.skill_adopt_req_source, "")
	atlas_load_str_set(&atlas_page.skill_adopt_req_slug, "")
	atlas_page.skill_adopt_req_count = 0
}

atlas_adopt_restore_op_clear :: proc(abandon := false) {
	atlas_load_drop(&atlas_page.adopt_restore_load, abandon = abandon)
	atlas_load_set_err(&atlas_page.adopt_restore_load, "")
	atlas_load_str_set(&atlas_page.adopt_restore_req.id, "")
	atlas_load_str_set(&atlas_page.adopt_restore_req.source_path, "")
	atlas_load_str_set(&atlas_page.adopt_restore_req.dest_path, "")
	atlas_page.adopt_restore_req.remove_deckhand_copy = false
	atlas_page.adopt_restore_req.force_overwrite = false
	atlas_page.adopt_restore_req.from_confirm = false
}

atlas_skill_scope_op_clear :: proc(abandon := false) {
	atlas_load_drop(&atlas_page.skill_scope_load, abandon = abandon)
	atlas_load_set_err(&atlas_page.skill_scope_load, "")
	atlas_load_str_set(&atlas_page.skill_scope_req.name, "")
	atlas_load_str_set(&atlas_page.skill_scope_req.label, "")
	atlas_load_str_set(&atlas_page.skill_scope_req.err_fallback, "")
	atlas_page.skill_scope_req.from_picker = false
}

// Returns true ONLY when `path` is an Atlas-managed file (under memory/, skills/, instructions/,
// mods/, prompts/, jobs/, or root-level Atlas files, or a path tracked by Atlas views).
// Unrelated files opened from the Files sidebar (e.g. notes/scratch.md) return false so saving
// them does not clear an in-progress adopt preview or skill picker.
atlas_is_managed_path :: proc(path: string) -> bool {
	if path == "" do return false
	rp := core.fs_real(path)
	if rp == "" do rp = path
	same_path :: proc(a, b: string) -> bool {
		if a == "" || b == "" do return false
		if a == b do return true
		rb := core.fs_real(b)
		return rb != "" && a == rb
	}
	ov := &atlas_page.overview
	for p in ([]string{ov.user_md, ov.memory_md, ov.forgotten_md, ov.review_prompt_md, ov.curator_report_md}) {
		if same_path(rp, p) do return true
	}
	if ov.mods_dir != "" {
		if md := core.fs_real(ov.mods_dir); md != "" && core.within(rp, md) do return true
	}
	if same_path(rp, atlas_page.instructions.global_path) do return true
	for h in atlas_page.instructions.harnesses {
		if same_path(rp, h.override_path) do return true
		for nf in h.native_files do if same_path(rp, nf.source_path) do return true
	}
	for nf in atlas_page.instructions.all_native_files do if same_path(rp, nf.source_path) do return true
	for sk in atlas_page.skills do if same_path(rp, sk.path) do return true
	for ns in atlas_page.native_skills do if same_path(rp, ns.source_path) do return true

	managed_subs := [?]string{"memory", "skills", "instructions", "mods", "prompts", "jobs"}
	roots := [3]string{core.notes_root(), core.home_root, core.home_files_dir()}
	for r in roots {
		if r == "" do continue
		rr := core.fs_real(r)
		if rr == "" do continue
		rr_trim := strings.trim_right(rr, "/")
		for sub in managed_subs {
			dir := strings.concatenate({rr_trim, "/", sub}, context.temp_allocator)
			if core.within(rp, dir) do return true
		}
		base := filepath.base(rp)
		is_atlas_root_file := strings.equal_fold(base, "ATLAS.md") || strings.equal_fold(base, "HEARTBEAT.md") ||
			strings.equal_fold(base, "MEMORY.md") || strings.equal_fold(base, "USER.md") || strings.equal_fold(base, "AGENTS.md")
		if is_atlas_root_file {
			parent := strings.trim_right(filepath.dir(rp), "/")
			if parent == rr_trim do return true
			atlas_sub := strings.concatenate({rr_trim, "/atlas"}, context.temp_allocator)
			if parent == atlas_sub do return true
		}
	}
	return false
}

atlas_after_file_tab_change :: proc() {
	if !(atlas_page.inst_adopt_load.loading && atlas_page.inst_adopt_op == .Confirm) {
		if atlas_page.inst_adopt_op == .Preview {
			atlas_inst_adopt_op_clear(abandon = true)
		}
		atlas_inst_adopt_clear()
	}
	if !(atlas_page.skill_adopt_load.loading && (atlas_page.skill_adopt_op == .Single_Confirm || atlas_page.skill_adopt_op == .Bulk_Confirm)) {
		if atlas_page.skill_adopt_op == .Single_Preview || atlas_page.skill_adopt_op == .Bulk_Preview {
			atlas_skill_adopt_op_clear(abandon = true)
		}
		atlas_skill_adopt_clear()
		atlas_skills_adopt_all_clear()
	}
	atlas_skill_picker_clear()
	atlas_skill_remove_confirm_clear()
	atlas_subprof_reset_confirm_clear()
	atlas_overview_refresh()
	atlas_instructions_refresh()
	atlas_subprof_refresh()
	atlas_skills_refresh()
}

@(private = "file")
atlas_skill_alt_slug :: proc(slug: string, allocator := context.temp_allocator) -> string {
	suffix := strings.has_suffix(slug, "-imported") ? "-2" : "-imported"
	max_base := 64 - len(suffix)
	base := len(slug) > max_base ? slug[:max_base] : slug
	base = strings.trim_right(base, "-_")
	if base == "" do base = "skill"
	return fmt.aprintf("%s%s", base, suffix, allocator = allocator)
}

@(private = "file")
atlas_rules_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.rules_arena_init do virtual.arena_destroy(&atlas_page.rules_arena)
	_ = virtual.arena_init_growing(&atlas_page.rules_arena)
	atlas_page.rules_arena_init = true
	a := virtual.arena_allocator(&atlas_page.rules_arena)
	atlas_page.rule_proposals = make([dynamic]Atlas_Rule_Proposal_Row, 0, 0, a)
	atlas_page.tracked_rules = make([dynamic]Atlas_Tracked_Rule_Row, 0, 0, a)
	atlas_page.drift_summary = ""
	return a
}

@(private = "file")
atlas_json_str :: proc(o: json.Object, k: string, a: runtime.Allocator) -> string {
	if sv, ok := o[k].(json.String); ok do return strings.clone(string(sv), a)
	return ""
}

@(private = "file")
atlas_json_int :: proc(o: json.Object, k: string) -> int {
	if iv, ok := o[k].(json.Integer); ok do return int(iv)
	if fv, ok := o[k].(json.Float); ok do return int(fv)
	return 0
}

@(private = "file")
atlas_json_i64 :: proc(o: json.Object, k: string) -> i64 {
	if iv, ok := o[k].(json.Integer); ok do return i64(iv)
	if fv, ok := o[k].(json.Float); ok do return i64(fv)
	return 0
}

@(private = "file")
atlas_json_f64 :: proc(o: json.Object, k: string) -> f64 {
	if fv, ok := o[k].(json.Float); ok do return f64(fv)
	if iv, ok := o[k].(json.Integer); ok do return f64(iv)
	return 0
}

@(private = "file")
atlas_json_bool :: proc(o: json.Object, k: string) -> bool {
	if bv, ok := o[k].(json.Boolean); ok do return bool(bv)
	return false
}

@(private = "file")
atlas_json_csv :: proc(val: json.Value, a: runtime.Allocator) -> string {
	arr, ok := val.(json.Array)
	if !ok || len(arr) == 0 do return ""
	b := strings.builder_make(context.temp_allocator)
	written := 0
	for item in arr {
		s, sok := item.(json.String)
		if !sok || string(s) == "" do continue
		if written > 0 do strings.write_string(&b, ", ")
		written += 1
		strings.write_string(&b, string(s))
	}
	return strings.clone(strings.to_string(b), a)
}

// ---- non-blocking separate-core load helpers (reusing client.results / client.abandoned) ----

@(private = "file")
atlas_load_drop :: proc(l: ^Atlas_Async_Load, taken := false, abandon := true) {
	heap := runtime.heap_allocator()
	if l.req_id != "" {
		if taken {
		} else if l.req_id in client.results {
			_ = client_take_result(l.req_id)
		} else if abandon && client.sock != nil && rawptr(client.sock) == l.sock && !client.lost {
			if client.abandoned == nil do client.abandoned = make(map[string]bool, heap)
			client.abandoned[strings.clone(l.req_id, heap)] = true
		}
		delete(l.req_id, heap)
		l.req_id = ""
	}
	l.sock = nil
	l.loading = false
	l.mutated_in_flight = false
	l.header_shown = false
}

@(private = "file")
atlas_load_mark_mutated :: proc(l: ^Atlas_Async_Load) {
	if l.loading && l.req_id != "" {
		l.mutated_in_flight = true
		l.dirty = true
	}
}

@(private = "file")
atlas_load_str_set :: proc(dst: ^string, val: string) {
	heap := runtime.heap_allocator()
	next := val != "" ? strings.clone(val, heap) : ""
	delete(dst^, heap)
	dst^ = next
}

@(private = "file")
atlas_load_set_err :: proc(l: ^Atlas_Async_Load, msg: string) {
	heap := runtime.heap_allocator()
	delete(l.err, heap)
	l.err = msg != "" ? strings.clone(msg, heap) : ""
}

@(private = "file")
atlas_load_clear :: proc(l: ^Atlas_Async_Load) {
	l.dirty = false
	atlas_load_drop(l, abandon = false)
	atlas_load_set_err(l, "")
}

@(private = "file")
atlas_load_show_header :: proc(l: Atlas_Async_Load) -> bool {
	return l.loading && (l.header_shown || time.tick_since(l.sent_at) >= ATLAS_LOAD_HEADER_DELAY)
}

// Sends a read-only load command using the existing client.results mechanism:
// - In-process or unattached (tests): runs synchronously via client_run and returns ready=true.
// - Separate core (client.sock != nil): dispatches non-blocking via client_send_raw (zero wait)
//   so multiple section loads do not stack CLIENT_WAIT stalls and slow replies are never abandoned
//   at 250 ms; atlas_page_tick applies the reply as soon as it arrives.
// - While a load is already in flight and force=false, marks dirty instead of abandoning/resending
//   so frequent refreshes coalesce into a single follow-up when the in-flight request completes.
@(private = "file")
atlas_load_start :: proc(l: ^Atlas_Async_Load, cmd: core.Command, force := false) -> (r: core.Result, ready: bool) {
	if !client.attached || client.sock == nil {
		l.dirty = false
		atlas_load_drop(l)
		atlas_load_set_err(l, "")
		return client_run(cmd), true
	}
	if client_lost_refuse(note = false) {
		l.dirty = false
		atlas_load_drop(l, abandon = false)
		atlas_load_set_err(l, LOST_NOTE)
		app.redraw = true
		return {}, false
	}
	if !force && l.loading && l.req_id != "" && rawptr(client.sock) == l.sock {
		l.dirty = true
		return {}, false
	}
	l.dirty = false
	atlas_load_drop(l)
	atlas_load_set_err(l, "")
	client_facts()
	id := client_next_id()
	if !client_send_raw(core.window_msg_command(cmd, id)) {
		atlas_load_set_err(l, "Could not reach Deckhand's background core")
		app.redraw = true
		return {}, false
	}
	l.req_id = strings.clone(id, runtime.heap_allocator())
	l.sent_at = time.tick_now()
	l.sock = rawptr(client.sock)
	l.loading = true
	l.header_shown = false
	app.redraw = true
	return {}, false
}

@(private = "file")
atlas_load_poll :: proc(l: ^Atlas_Async_Load, apply: proc(core.Result), retry: proc(bool)) -> bool {
	if l.req_id == "" do return false
	if l.req_id in client.results {
		r := client_take_result(l.req_id)
		was_dirty := l.dirty
		was_mutated := l.mutated_in_flight
		l.dirty = false
		atlas_load_drop(l, taken = true)
		if was_mutated && was_dirty && client.sock != nil && !client.lost {
			retry(false)
			return true
		}
		apply(r)
		if was_dirty && client.sock != nil && !client.lost {
			retry(false)
		}
		return true
	}
	if rawptr(client.sock) != l.sock || (client.sock != nil && client.lost) {
		l.dirty = false
		atlas_load_drop(l, abandon = false)
		atlas_load_set_err(l, LOST_NOTE)
		return true
	}
	if time.tick_since(l.sent_at) >= ATLAS_LOAD_TIMEOUT {
		was_dirty := l.dirty
		l.dirty = false
		atlas_load_drop(l, abandon = true)
		atlas_load_set_err(l, "Timed out waiting for Deckhand's background core")
		if was_dirty && client.sock != nil && !client.lost {
			retry(false)
		}
		return true
	}
	if l.loading && !l.header_shown && time.tick_since(l.sent_at) >= ATLAS_LOAD_HEADER_DELAY {
		l.header_shown = true
		return true
	}
	return false
}

// Dispatches a one-shot user-triggered action (adopt preview/confirm, trust-all, restore, scope):
// - In-process or unattached (tests): runs synchronously via client_run and returns ready=true.
// - Separate core (client.sock != nil): sends non-blocking via client_send_raw (zero CLIENT_WAIT stall)
//   so slow previews/mutations never time out at 250 ms; atlas_page_tick completes the action when its reply arrives.
@(private = "file")
atlas_action_start :: proc(l: ^Atlas_Async_Load, cmd: core.Command) -> (r: core.Result, ready: bool, err: string) {
	if !client.attached || client.sock == nil {
		l.dirty = false
		atlas_load_drop(l)
		atlas_load_set_err(l, "")
		return client_run(cmd), true, ""
	}
	if client_lost_refuse(note = false) {
		l.dirty = false
		atlas_load_drop(l, abandon = false)
		atlas_load_set_err(l, LOST_NOTE)
		app.redraw = true
		return {}, false, LOST_NOTE
	}
	l.dirty = false
	atlas_load_drop(l)
	atlas_load_set_err(l, "")
	client_facts()
	id := client_next_id()
	if !client_send_raw(core.window_msg_command(cmd, id)) {
		msg := "Could not reach Deckhand's background core"
		atlas_load_set_err(l, msg)
		app.redraw = true
		return {}, false, msg
	}
	l.req_id = strings.clone(id, runtime.heap_allocator())
	l.sent_at = time.tick_now()
	l.sock = rawptr(client.sock)
	l.loading = true
	l.header_shown = false
	app.redraw = true
	return {}, false, ""
}

@(private = "file")
atlas_action_poll :: proc(l: ^Atlas_Async_Load, timeout := ATLAS_ACTION_TIMEOUT) -> (status: Atlas_Action_Poll_Status, r: core.Result) {
	if l.req_id == "" do return .Idle, {}
	if l.req_id in client.results {
		res := client_take_result(l.req_id)
		l.dirty = false
		atlas_load_drop(l, taken = true)
		return .Done, res
	}
	if rawptr(client.sock) != l.sock || (client.sock != nil && client.lost) {
		l.dirty = false
		atlas_load_drop(l, abandon = false)
		atlas_load_set_err(l, LOST_NOTE)
		return .Lost, {}
	}
	if time.tick_since(l.sent_at) >= timeout {
		l.dirty = false
		atlas_load_drop(l, abandon = true)
		atlas_load_set_err(l, "Timed out waiting for Deckhand's background core")
		return .Timed_Out, {}
	}
	return .Pending, {}
}

// Per frame (main.odin) and at layout sync (atlas_page_sync): applies arrived separate-core
// replies (or records link-loss/timeout errors) without blocking the UI thread.
atlas_page_tick :: proc() -> bool {
	changed := false
	if atlas_load_poll(&atlas_page.ov_load, atlas_overview_apply, atlas_overview_refresh) do changed = true
	if atlas_load_poll(&atlas_page.prop_load, atlas_proposals_apply, atlas_proposals_refresh) do changed = true
	if atlas_load_poll(&atlas_page.rej_load, atlas_rejections_apply, atlas_rejections_refresh) do changed = true
	if atlas_load_poll(&atlas_page.mods_load, atlas_mods_apply, atlas_mods_refresh) do changed = true
	if atlas_memory_browse_poll() do changed = true
	if atlas_memory_search_poll() do changed = true
	if atlas_memory_open_poll() do changed = true
	if atlas_load_poll(&atlas_page.inst_load, atlas_instructions_apply, atlas_instructions_refresh) do changed = true
	if atlas_load_poll(&atlas_page.subprof_load, atlas_subprof_apply, atlas_subprof_refresh) do changed = true
	if atlas_load_poll(&atlas_page.skills_load, atlas_skills_apply, atlas_skills_refresh) do changed = true
	if atlas_load_poll(&atlas_page.adopt_load, atlas_adoptions_apply, atlas_adoptions_refresh) do changed = true
	if atlas_load_poll(&atlas_page.pol_load, atlas_policies_apply, atlas_policies_refresh) do changed = true
	if atlas_load_poll(&atlas_page.rules_load, atlas_rules_apply, atlas_rules_refresh) do changed = true
	if atlas_load_poll(&atlas_page.led_load, atlas_ledger_apply, atlas_ledger_refresh) do changed = true
	if atlas_inst_adopt_poll() do changed = true
	if atlas_skill_adopt_poll() do changed = true
	if atlas_skills_trust_all_poll() do changed = true
	if atlas_adopt_restore_poll() do changed = true
	if atlas_skill_scope_poll() do changed = true
	if atlas_ops_poll() do changed = true
	return changed && atlas_session_active()
}

// ---- non-blocking Atlas action runner (backed by Client_Async) ----

@(private = "file")
atlas_op_free_fields :: proc(op: ^Atlas_Async_Op, abandon := true) {
	heap := runtime.heap_allocator()
	client_async_drop(&op.async, abandon = abandon)
	delete(op.key, heap)
	delete(op.arg1, heap)
	delete(op.arg2, heap)
	op.key = ""
	op.arg1 = ""
	op.arg2 = ""
}

atlas_ops_clear :: proc(abandon := false) {
	heap := runtime.heap_allocator()
	for &op in atlas_page.ops {
		atlas_op_free_fields(&op, abandon = abandon)
	}
	delete(atlas_page.ops)
	atlas_page.ops = {}
	_ = heap
}

@(private = "file")
atlas_op_in_flight :: proc(kind: Atlas_Op_Kind, key := "", uval: u64 = 0) -> bool {
	for &op in atlas_page.ops {
		if op.kind != kind do continue
		if key != "" && op.key != key do continue
		if uval != 0 && op.uval != uval do continue
		return true
	}
	return false
}

@(private = "file")
atlas_mod_op_in_flight :: proc(id: string) -> bool {
	return atlas_op_in_flight(.Mod_Approve, id) || atlas_op_in_flight(.Mod_Disable, id) || atlas_op_in_flight(.Mod_Revert, id)
}

@(private = "file")
atlas_skill_op_in_flight :: proc(name: string) -> bool {
	return atlas_op_in_flight(.Skill_Graduate, name) ||
		atlas_op_in_flight(.Skill_Archive, name) ||
		atlas_op_in_flight(.Skill_Unarchive, name) ||
		atlas_op_in_flight(.Skill_Remove, name) ||
		atlas_op_in_flight(.Skill_Trust_Assets, name)
}

@(private = "file")
atlas_rule_op_in_flight :: proc(id: string) -> bool {
	return atlas_op_in_flight(.Rule_Approve, id) || atlas_op_in_flight(.Rule_Reject, id)
}

@(private = "file")
atlas_op_cancel :: proc(kind: Atlas_Op_Kind, key := "") {
	for i := len(atlas_page.ops) - 1; i >= 0; i -= 1 {
		op := &atlas_page.ops[i]
		if op.kind != kind do continue
		if key != "" && op.key != key do continue
		atlas_op_free_fields(op, abandon = true)
		ordered_remove(&atlas_page.ops, i)
	}
}

@(private = "file")
atlas_op_set_mutating :: proc(kind: Atlas_Op_Kind, key: string, uval: u64, arg1: string, on: bool) {
	#partial switch kind {
	case .Memory_Curate:
		for &it in atlas_page.mem_items {
			if it.id == key {
				it.mutating = on
				break
			}
		}
	case .Proposal_Triage:
		for &p in atlas_page.proposals {
			if p.id == key {
				p.mutating = on
				break
			}
		}
	case .Weekly_Learned_Undo:
		for &wl in atlas_page.overview.weekly_learned {
			if wl.id == key {
				wl.mutating = on
				break
			}
		}
	case .Ledger_Undo:
		if arg1 == "weekly" && uval > 0 {
			for &wl in atlas_page.overview.weekly_learned {
				if wl.change_id == uval {
					wl.mutating = on
					break
				}
			}
		}
	case .Policy_Toggle:
		for &p in atlas_page.policies {
			if p.id == key {
				p.mutating = on
				break
			}
		}
	case .Rejection_Restore:
		for &rej in atlas_page.rejections {
			if rej.id == key {
				rej.mutating = on
				break
			}
		}
	case .Subprof_Reset, .Subprof_Patch, .Subprof_Delete:
		for &p in atlas_page.subagent_profiles.profiles {
			if atlas_subprof_key(p, context.temp_allocator) == key || p.role == key {
				p.mutating = on
				break
			}
		}
	case .Subprof_Adopt:
		for &cf in atlas_page.subagent_profiles.custom_files {
			if cf.path == key {
				cf.mutating = on
				break
			}
		}
	case .Mod_Approve, .Mod_Disable, .Mod_Revert:
		for &m in atlas_page.mods {
			if m.id == key {
				m.mutating = on
				break
			}
		}
	case .Skill_Graduate, .Skill_Archive, .Skill_Unarchive, .Skill_Trust_Assets:
		for &sk in atlas_page.skills {
			if sk.name == key {
				sk.mutating = on
				break
			}
		}
	case .Skill_Remove:
		if arg1 == "native" {
			for &ns in atlas_page.native_skills {
				if ns.source_path == key {
					ns.mutating = on
					break
				}
			}
		} else {
			for &sk in atlas_page.skills {
				if sk.name == key {
					sk.mutating = on
					break
				}
			}
		}
	case .Inst_Set_Mode:
		for &h in atlas_page.instructions.harnesses {
			if h.harness == key {
				h.mutating = on
				break
			}
		}
	case .Rule_Approve, .Rule_Reject:
		for &p in atlas_page.rule_proposals {
			if p.id == key {
				p.mutating = on
				break
			}
		}
	}
}

@(private = "file")
atlas_op_start :: proc(kind: Atlas_Op_Kind, cmd: core.Command, key := "", arg1 := "", arg2 := "", uval: u64 = 0, bval := false, now := false) -> bool {
	heap := runtime.heap_allocator()
	key_t := strings.clone(key, context.temp_allocator)
	arg1_t := strings.clone(arg1, context.temp_allocator)
	arg2_t := strings.clone(arg2, context.temp_allocator)
	a: Client_Async
	r, ready, err := client_async_start(&a, cmd, now = now)
	if err != "" {
		atlas_op_set_mutating(kind, key_t, uval, arg1_t, false)
		if kind == .Memory_Curate {
			atlas_mem_set_curate_err(err)
		}
		if kind != .Policy_Check {
			toast_show(err, err = true)
		}
		app.redraw = true
		return false
	}
	if ready {
		return atlas_op_apply(kind, r, key_t, arg1_t, arg2_t, uval, bval)
	}
	if atlas_page.ops == nil {
		atlas_page.ops = make([dynamic]Atlas_Async_Op, 0, 4, heap)
	}
	append(&atlas_page.ops, Atlas_Async_Op{
		kind  = kind,
		async = a,
		key   = key_t != "" ? strings.clone(key_t, heap) : "",
		arg1  = arg1_t != "" ? strings.clone(arg1_t, heap) : "",
		arg2  = arg2_t != "" ? strings.clone(arg2_t, heap) : "",
		uval  = uval,
		bval  = bval,
	})
	app.redraw = true
	return true
}

@(private = "file")
atlas_ops_poll :: proc() -> bool {
	if len(atlas_page.ops) == 0 do return false
	changed := false
	i := 0
	for i < len(atlas_page.ops) {
		status, r := client_async_poll(&atlas_page.ops[i].async, ATLAS_ACTION_TIMEOUT)
		if status == .Pending {
			i += 1
			continue
		}
		op := atlas_page.ops[i]
		key_t := strings.clone(op.key, context.temp_allocator)
		arg1_t := strings.clone(op.arg1, context.temp_allocator)
		arg2_t := strings.clone(op.arg2, context.temp_allocator)
		atlas_op_free_fields(&atlas_page.ops[i], abandon = false)
		ordered_remove(&atlas_page.ops, i)
		changed = true
		switch status {
		case .Done:
			_ = atlas_op_apply(op.kind, r, key_t, arg1_t, arg2_t, op.uval, op.bval)
		case .Lost:
			atlas_op_set_mutating(op.kind, key_t, op.uval, arg1_t, false)
			if op.kind == .Memory_Curate do atlas_mem_set_curate_err(LOST_NOTE)
			if op.kind != .Policy_Check do toast_show(LOST_NOTE, err = true)
		case .Timed_Out:
			msg := "Timed out waiting for Deckhand's background core"
			atlas_op_set_mutating(op.kind, key_t, op.uval, arg1_t, false)
			if op.kind == .Memory_Curate do atlas_mem_set_curate_err(msg)
			if op.kind != .Policy_Check {
				toast_show(msg, err = true)
				atlas_refresh_all()
			}
		case .Idle, .Pending:
		}
		app.redraw = true
	}
	return changed
}

@(private = "file")
atlas_op_apply :: proc(kind: Atlas_Op_Kind, r: core.Result, key, arg1, arg2: string, uval: u64, bval: bool) -> bool {
	switch kind {
	case .Policy_Check:
		atlas_policy_check_apply(r, key, bval)
		return r.ok && !r.pending
	case .Policy_Suggest:
		atlas_policy_suggest_apply(r)
		return r.ok && !r.pending
	case .Memory_Curate:
		atlas_memory_curate_apply(r, key, arg1, arg2)
		return r.ok && !r.pending
	case .Ledger_Check:
		atlas_ledger_check_apply(r)
		return r.ok && !r.pending
	case .Ledger_Undo:
		return atlas_ledger_undo_apply(r, uval, bval, arg1 == "weekly")
	case .Inst_Edit_Refresh:
		atlas_inst_edit_refresh_apply(r, key, arg1)
		return r.ok && !r.pending
	case .Inst_Edit_Create:
		atlas_inst_edit_create_apply(r, key, arg1, arg2)
		return r.ok && !r.pending
	case .Subprof_Edit_Refresh:
		atlas_subprof_edit_refresh_apply(r, key, arg1)
		return r.ok && !r.pending
	case .Subprof_Edit_Create:
		atlas_subprof_edit_create_apply(r, key, arg1, arg2)
		return r.ok && !r.pending
	case .Subprof_Reset:
		atlas_subprof_reset_apply(r, key)
		return r.ok && !r.pending
	case .Subprof_Patch:
		atlas_subprof_patch_apply(r, key)
		return r.ok && !r.pending
	case .Subprof_Create:
		atlas_subprof_create_apply(r, key)
		return r.ok && !r.pending
	case .Subprof_Clone:
		atlas_subprof_clone_apply(r, key)
		return r.ok && !r.pending
	case .Subprof_Delete:
		atlas_subprof_delete_apply(r, key)
		return r.ok && !r.pending
	case .Subprof_Adopt:
		atlas_subprof_adopt_apply(r, key)
		return r.ok && !r.pending
	case .Subprof_Adopt_All:
		atlas_subprof_adopt_all_apply(r)
		return r.ok && !r.pending
	case .Drift_Lint:
		atlas_drift_lint_apply(r)
		return r.ok && !r.pending
	case .Curator_Run:
		atlas_curator_apply(r)
		return r.ok && !r.pending
	case .Review_Run:
		atlas_review_apply(r)
		return r.ok && !r.pending
	case .Proposal_Triage:
		return atlas_proposal_triage_apply(r, key, arg1, arg2)
	case .Synthesis_Run:
		atlas_synthesis_apply(r)
		return r.ok && !r.pending
	case .Weekly_Learned_Undo:
		if !r.ok {
			atlas_op_set_mutating(.Weekly_Learned_Undo, key, 0, "", false)
			toast_show(r.error != "" ? r.error : "Undo failed", err = true)
			return false
		}
		if r.pending {
			atlas_op_set_mutating(.Weekly_Learned_Undo, key, 0, "", false)
			toast_show("Undo did not finish", err = true)
			return false
		}
		atlas_op_set_mutating(.Weekly_Learned_Undo, key, 0, "", true)
		atlas_load_mark_mutated(&atlas_page.ov_load)
		toast_show("Reverted learned note")
		atlas_refresh_all()
		return true
	case .Policy_Toggle:
		if !r.ok {
			atlas_op_set_mutating(.Policy_Toggle, key, 0, "", false)
			toast_show(r.error != "" ? r.error : "Could not update policy", err = true)
			return false
		}
		if r.pending {
			atlas_op_set_mutating(.Policy_Toggle, key, 0, "", false)
			toast_show("Could not update policy — background core reply did not finish", err = true)
			return false
		}
		for &p in atlas_page.policies {
			if p.id == key {
				p.enabled = bval
				p.mutating = false
				break
			}
		}
		atlas_load_mark_mutated(&atlas_page.pol_load)
		toast_show(bval ? "Turned on runtime policy" : "Turned off runtime policy")
		atlas_refresh_all()
		return true
	case .Rejection_Restore:
		if !r.ok {
			atlas_op_set_mutating(.Rejection_Restore, key, 0, "", false)
			toast_show(r.error != "" ? r.error : "Could not restore dismissed item", err = true)
			return false
		}
		if r.pending {
			atlas_op_set_mutating(.Rejection_Restore, key, 0, "", false)
			toast_show("Could not restore dismissed item — background core reply did not finish", err = true)
			return false
		}
		for rej, i in atlas_page.rejections {
			if rej.id == key {
				ordered_remove(&atlas_page.rejections, i)
				break
			}
		}
		atlas_load_mark_mutated(&atlas_page.rej_load)
		toast_show("Restored — Deckhand can suggest this pattern again")
		atlas_refresh_all()
		return true
	case .Mod_Restart_Safe:
		if !r.ok {
			toast_show(r.error != "" ? r.error : "Restart without mods failed", err = true)
			return false
		}
		if r.pending {
			toast_show("Restart without mods did not finish", err = true)
			return false
		}
		atlas_load_mark_mutated(&atlas_page.mods_load)
		atlas_load_mark_mutated(&atlas_page.ov_load)
		toast_show("Mods paused & hosts stopped")
		atlas_refresh_all()
		return true
	case .Mod_Approve, .Mod_Disable, .Mod_Revert:
		fallback := kind == .Mod_Approve ? "Could not approve mod" : (kind == .Mod_Disable ? "Could not disable mod" : "Could not revert mod")
		if !r.ok {
			atlas_op_set_mutating(kind, key, 0, "", false)
			toast_show(r.error != "" ? r.error : fallback, err = true)
			return false
		}
		if r.pending {
			atlas_op_set_mutating(kind, key, 0, "", false)
			toast_show(fmt.tprintf("%s — background core reply did not finish", fallback), err = true)
			return false
		}
		atlas_op_set_mutating(kind, key, 0, "", true)
		atlas_load_mark_mutated(&atlas_page.mods_load)
		atlas_refresh_all()
		return true
	case .Skill_Graduate:
		if !r.ok {
			atlas_op_set_mutating(.Skill_Graduate, key, 0, "", false)
			toast_show(r.error != "" ? r.error : "Graduate failed", err = true)
			return false
		}
		if r.pending {
			atlas_op_set_mutating(.Skill_Graduate, key, 0, "", false)
			toast_show("Graduate did not finish", err = true)
			return false
		}
		atlas_op_set_mutating(.Skill_Graduate, key, 0, "", false)
		atlas_load_mark_mutated(&atlas_page.skills_load)
		toast_show(fmt.tprintf("Turned on skill %s", key))
		atlas_refresh_all()
		return true
	case .Skill_Archive:
		if !r.ok {
			atlas_op_set_mutating(.Skill_Archive, key, 0, "", false)
			toast_show(r.error != "" ? r.error : "Archive failed", err = true)
			return false
		}
		if r.pending {
			atlas_op_set_mutating(.Skill_Archive, key, 0, "", false)
			toast_show("Archive did not finish", err = true)
			return false
		}
		atlas_op_set_mutating(.Skill_Archive, key, 0, "", false)
		atlas_load_mark_mutated(&atlas_page.skills_load)
		toast_show(fmt.tprintf("Archived skill %s", key))
		atlas_refresh_all()
		return true
	case .Skill_Unarchive:
		if !r.ok {
			atlas_op_set_mutating(.Skill_Unarchive, key, 0, "", false)
			toast_show(r.error != "" ? r.error : "Unarchive failed", err = true)
			return false
		}
		if r.pending {
			atlas_op_set_mutating(.Skill_Unarchive, key, 0, "", false)
			toast_show("Unarchive did not finish", err = true)
			return false
		}
		atlas_op_set_mutating(.Skill_Unarchive, key, 0, "", false)
		atlas_load_mark_mutated(&atlas_page.skills_load)
		toast_show(fmt.tprintf("Unarchived skill %s", key))
		atlas_refresh_all()
		return true
	case .Skill_Remove:
		if !r.ok {
			atlas_op_set_mutating(.Skill_Remove, key, 0, arg1, false)
			toast_show(r.error != "" ? r.error : "Could not remove skill", err = true)
			atlas_skills_refresh(force = true)
			return false
		}
		if r.pending {
			atlas_op_set_mutating(.Skill_Remove, key, 0, arg1, false)
			toast_show("Could not remove skill — background core reply did not finish", err = true)
			atlas_skills_refresh(force = true)
			return false
		}
		atlas_op_set_mutating(.Skill_Remove, key, 0, arg1, false)
		if atlas_page.skill_remove_confirm.active && atlas_page.skill_remove_confirm.kind == arg1 {
			if (arg1 == "deckhand" && atlas_page.skill_remove_confirm.name == key) ||
			   (arg1 == "native" && atlas_page.skill_remove_confirm.source_path == key) {
				atlas_skill_remove_confirm_clear()
			}
		}
		if arg1 == "deckhand" && atlas_page.skill_picker.mode == .Deckhand_Skill && atlas_page.skill_picker.skill_name == key {
			atlas_skill_picker_clear()
		}
		atlas_load_mark_mutated(&atlas_page.skills_load)
		atlas_load_mark_mutated(&atlas_page.adopt_load)
		lbl := arg2 != "" ? arg2 : key
		if arg1 == "native" && bval {
			toast_show(fmt.tprintf("Removed symlink for %s (restorable in History & Safety)", lbl))
		} else {
			toast_show(fmt.tprintf("Removed skill %s (restorable in History & Safety)", lbl))
		}
		atlas_skills_refresh()
		atlas_adoptions_refresh()
		return true
	case .Skill_Trust_Assets:
		if !r.ok {
			atlas_op_set_mutating(.Skill_Trust_Assets, key, 0, "", false)
			toast_show(r.error != "" ? r.error : "Could not sync skill files", err = true)
			return false
		}
		if r.pending {
			atlas_op_set_mutating(.Skill_Trust_Assets, key, 0, "", false)
			toast_show("Could not sync skill files — background core reply did not finish", err = true)
			return false
		}
		for &sk in atlas_page.skills {
			if sk.name == key {
				sk.assets_dirty = false
				sk.assets_trusted = true
				sk.mutating = false
				break
			}
		}
		atlas_load_mark_mutated(&atlas_page.skills_load)
		toast_show(fmt.tprintf("Synced updated files for %s", key))
		atlas_skills_refresh()
		return true
	case .Inst_Set_Mode:
		if !r.ok {
			atlas_op_set_mutating(.Inst_Set_Mode, key, 0, "", false)
			toast_show(r.error != "" ? r.error : "Could not update instruction mode", err = true)
			return false
		}
		if r.pending {
			atlas_op_set_mutating(.Inst_Set_Mode, key, 0, "", false)
			toast_show("Could not update instruction mode — background core reply did not finish", err = true)
			return false
		}
		for &h in atlas_page.instructions.harnesses {
			if h.harness == key {
				if atlas_page.inst_arena_init {
					h.mode = strings.clone(arg1, virtual.arena_allocator(&atlas_page.inst_arena))
				}
				h.mutating = false
				break
			}
		}
		atlas_load_mark_mutated(&atlas_page.inst_load)
		toast_show(fmt.tprintf("%s instructions → %s", key, arg1))
		atlas_instructions_refresh()
		return true
	case .Rule_Approve, .Rule_Reject:
		reject := kind == .Rule_Reject
		fallback := reject ? "Reject failed" : "Approve failed"
		if !r.ok {
			atlas_op_set_mutating(kind, key, 0, "", false)
			toast_show(r.error != "" ? r.error : fallback, err = true)
			return false
		}
		if r.pending {
			atlas_op_set_mutating(kind, key, 0, "", false)
			toast_show(fmt.tprintf("%s — background core reply did not finish", fallback), err = true)
			return false
		}
		for &p in atlas_page.rule_proposals {
			if p.id == key {
				p.status = reject ? "rejected" : "approved"
				p.mutating = false
				break
			}
		}
		atlas_load_mark_mutated(&atlas_page.rules_load)
		toast_show(reject ? fmt.tprintf("Dismissed rule %s", key) : fmt.tprintf("Turned on rule %s", key))
		atlas_refresh_all()
		return true
	case .Rule_Prune:
		if !r.ok {
			toast_show(r.error != "" ? r.error : "Rule prune check failed", err = true)
			return false
		}
		if r.pending {
			toast_show("Rule prune check did not finish", err = true)
			return false
		}
		toast_show("Checked 90-day rule pruning candidates")
		atlas_refresh_all()
		return true
	case .Job_Open:
		if !r.ok {
			toast_show(r.error != "" ? r.error : "Could not open job note", err = true)
			return false
		}
		return true
	}
	return false
}

// Lazy active-tab refresh: always refreshes atlas_overview + ONLY the currently active tab's data,
// avoiding 8 sequential blocking client_run() IPCs on every open/sync/click.
atlas_refresh_tab :: proc(tab: Atlas_Tab, force := false, refresh_overview := true) {
	if refresh_overview do atlas_overview_refresh(force)
	switch tab {
	case .Chat, .Jobs:
		// Overview only (Jobs reads state.jobs).
	case .Memory:
		if atlas_page.mem_mode == .Browse {
			atlas_memory_browse_refresh(reset = true, reset_scroll = false, preserve_pages = true, force = force)
		} else if force && strings.trim_space(tf_text(&atlas_page.mem_field)) != "" {
			atlas_memory_do_search(force = true)
		}
	case .Inbox:
		atlas_proposals_refresh(force)
		atlas_rules_refresh(force)
		atlas_mods_refresh(force)
	case .Skills_Rules:
		atlas_instructions_refresh(force)
		atlas_subprof_refresh(force)
		atlas_skills_refresh(force)
		atlas_adoptions_refresh(force)
		atlas_policies_refresh(force)
		atlas_rules_refresh(force)
		if len(atlas_page.policies) > 0 || !atlas_page.led_loaded {
			atlas_ledger_refresh(force)
		}
	case .Mods:
		atlas_mods_refresh(force)
	case .History_Safety:
		atlas_ledger_refresh(force)
		atlas_rejections_refresh(force)
		atlas_adoptions_refresh(force)
	}
}

atlas_refresh_all :: proc(force := false) {
	atlas_refresh_tab(atlas_page.tab, force)
}

atlas_overview_refresh :: proc(force := false) {
	if r, ready := atlas_load_start(&atlas_page.ov_load, core.Atlas_Overview{}, force); ready {
		atlas_overview_apply(r)
	}
}

@(private = "package")
atlas_overview_apply :: proc(r: core.Result) {
	if !r.ok {
		atlas_load_set_err(&atlas_page.ov_load, r.error != "" ? r.error : "could not load Atlas overview")
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(&atlas_page.ov_load, "background core reply did not finish")
		app.redraw = true
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if jerr != nil {
		atlas_load_set_err(&atlas_page.ov_load, "could not parse Atlas overview")
		app.redraw = true
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		atlas_load_set_err(&atlas_page.ov_load, "unexpected Atlas overview response")
		app.redraw = true
		return
	}
	a := atlas_ov_reset_arena()
	ov := Atlas_Overview_Data{loaded = true}
	ov.pending_mods = atlas_json_int(root, "pending_mods")
	ov.pending_rules = atlas_json_int(root, "pending_rules")
	ov.pending_proposals = atlas_json_int(root, "pending_proposals")
	ov.draft_skills = atlas_json_int(root, "draft_skills")
	ov.total_pending = atlas_json_int(root, "total_pending")
	if b, ok := root["review_budget"].(json.Object); ok {
		ov.budget_used_24h = atlas_json_int(b, "used_24h")
		ov.budget_daily_limit = atlas_json_int(b, "daily_limit")
		ov.budget_remaining = atlas_json_int(b, "remaining")
		ov.budget_sessions_24h = atlas_json_int(b, "sessions_24h")
	}
	if rc, ok := root["review_circuit"].(json.Object); ok {
		ov.rev_tripped = atlas_json_bool(rc, "tripped")
		ov.rev_undo_rate = atlas_json_f64(rc, "undo_rate")
		ov.rev_total = atlas_json_int(rc, "total_agent_changes")
		ov.rev_reverted = atlas_json_int(rc, "reverted_changes")
		ov.rev_dismiss_tripped = atlas_json_bool(rc, "dismiss_tripped")
		ov.rev_dismiss_decided = atlas_json_int(rc, "dismiss_decided_7d")
		ov.rev_dismiss_dismissed = atlas_json_int(rc, "dismiss_dismissed_7d")
		ov.rev_dismiss_rate_pct = atlas_json_f64(rc, "dismiss_rate_pct")
		ov.rev_reason = atlas_json_str(rc, "reason", a)
	}
	if mc, ok := root["mod_circuit"].(json.Object); ok {
		ov.mod_tripped = atlas_json_bool(mc, "tripped")
		ov.mod_undo_rate = atlas_json_f64(mc, "undo_rate")
		ov.mod_total = atlas_json_int(mc, "total_changes")
		ov.mod_reverted = atlas_json_int(mc, "reverted_changes")
	}
	if m, ok := root["memory"].(json.Object); ok {
		ov.mem_indexing = atlas_json_bool(m, "indexing")
		ov.mem_docs = atlas_json_int(m, "docs")
		ov.mem_chunks = atlas_json_int(m, "chunks")
		ov.mem_db_bytes = atlas_json_i64(m, "db_bytes")
	}
	ov.synthesis_last_ts = atlas_json_i64(root, "synthesis_last_ts")
	ov.synthesis_eligible = atlas_json_int(root, "synthesis_eligible_clusters")
	ov.synthesis_active = atlas_json_bool(root, "synthesis_active")
	if wl_arr, ok := root["weekly_learned"].(json.Array); ok && len(wl_arr) > 0 {
		rows := make([dynamic]Atlas_Weekly_Learned_Row, 0, len(wl_arr), a)
		for item in wl_arr {
			o, ook := item.(json.Object)
			if !ook do continue
			wid := atlas_json_str(o, "id", a)
			cid := atlas_json_i64(o, "change_id")
			ucid := cid > 0 ? u64(cid) : 0
			append(&rows, Atlas_Weekly_Learned_Row{
				id        = wid,
				text      = atlas_json_str(o, "text", a),
				why       = atlas_json_str(o, "why", a),
				kind      = atlas_json_str(o, "kind", a),
				project   = atlas_json_str(o, "project", a),
				ts        = atlas_json_i64(o, "ts"),
				change_id = ucid,
				mutating  = (wid != "" && atlas_op_in_flight(.Weekly_Learned_Undo, wid)) || (ucid > 0 && atlas_op_in_flight(.Ledger_Undo, uval = ucid)),
			})
		}
		ov.weekly_learned = rows[:]
	}
	if p, ok := root["paths"].(json.Object); ok {
		ov.user_md = atlas_json_str(p, "user_md", a)
		ov.memory_md = atlas_json_str(p, "memory_md", a)
		ov.forgotten_md = atlas_json_str(p, "forgotten_md", a)
		ov.review_prompt_md = atlas_json_str(p, "review_prompt_md", a)
		ov.curator_report_md = atlas_json_str(p, "curator_report_md", a)
		ov.mods_dir = atlas_json_str(p, "mods_dir", a)
	}
	atlas_page.overview = ov
	atlas_load_set_err(&atlas_page.ov_load, "")
	app.redraw = true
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
	if r, ready := atlas_load_start(&atlas_page.prop_load, core.Proposal_List{brief = true}, force); ready {
		atlas_proposals_apply(r)
	}
}

@(private = "file")
atlas_proposals_apply :: proc(r: core.Result) {
	if !r.ok {
		atlas_load_set_err(&atlas_page.prop_load, r.error != "" ? r.error : "could not load proposals")
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(&atlas_page.prop_load, "background core reply did not finish")
		app.redraw = true
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 10)
	if jerr != nil {
		atlas_load_set_err(&atlas_page.prop_load, "could not parse proposals")
		app.redraw = true
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		atlas_load_set_err(&atlas_page.prop_load, "unexpected proposals response")
		app.redraw = true
		return
	}
	arr, aok := root["proposals"].(json.Array)
	if !aok {
		atlas_load_set_err(&atlas_page.prop_load, "unexpected proposals response")
		app.redraw = true
		return
	}

	// Preserve per-card scope/target toggles and live check summaries across background refreshes.
	Saved_Prop_UI :: struct {
		broad_projects:     bool,
		broad_harness:      bool,
		override_target:    string,
		live_check_summary: string,
	}
	saved := make(map[string]Saved_Prop_UI, len(atlas_page.proposals), context.temp_allocator)
	for old_p in atlas_page.proposals {
		if old_p.id != "" && (old_p.broad_projects || old_p.broad_harness || old_p.override_target != "" || old_p.live_check_summary != "") {
			saved[strings.clone(old_p.id, context.temp_allocator)] = {
				broad_projects     = old_p.broad_projects,
				broad_harness      = old_p.broad_harness,
				override_target    = strings.clone(old_p.override_target, context.temp_allocator),
				live_check_summary = strings.clone(old_p.live_check_summary, context.temp_allocator),
			}
		}
	}
	// Capture current selected/expanded IDs before resetting the arena (in case caller mutated indices directly).
	if atlas_page.inbox_selected_id == "" && atlas_page.inbox_selected >= 0 && atlas_page.inbox_selected < len(atlas_page.proposals) {
		atlas_page.inbox_selected_id = strings.clone(atlas_page.proposals[atlas_page.inbox_selected].id)
	}
	if atlas_page.inbox_expanded_id == "" && atlas_page.inbox_expanded >= 0 && atlas_page.inbox_expanded < len(atlas_page.proposals) {
		atlas_page.inbox_expanded_id = strings.clone(atlas_page.proposals[atlas_page.inbox_expanded].id)
	}

	a := atlas_prop_reset_arena()
	atlas_page.prop_loaded = true
	atlas_load_set_err(&atlas_page.prop_load, "")
	for item in arr {
		o, ook := item.(json.Object)
		if !ook do continue
		pid := atlas_json_str(o, "id", a)
		seen := atlas_json_int(o, "seen_sessions")
		if seen <= 0 do seen = 1
		row := Atlas_Proposal_Row {
			id                   = pid,
			kind                 = atlas_json_str(o, "kind", a),
			signature            = atlas_json_str(o, "signature", a),
			scope_key            = atlas_json_str(o, "scope_key", a),
			scope_projects       = atlas_json_str(o, "scope_projects", a),
			scope_harnesses      = atlas_json_str(o, "scope_harnesses", a),
			scope_models         = atlas_json_str(o, "scope_models", a),
			session_id           = atlas_json_str(o, "session_id", a),
			summary              = atlas_json_str(o, "summary", a),
			why                  = atlas_json_str(o, "why", a),
			mem_text             = atlas_json_str(o, "mem_text", a),
			mem_kind             = atlas_json_str(o, "mem_kind", a),
			mem_target           = atlas_json_str(o, "mem_target", a),
			supersedes_id        = atlas_json_str(o, "supersedes_id", a),
			suggested_scope      = atlas_json_str(o, "suggested_scope", a),
			seen_sessions        = seen,
			similar_to           = atlas_json_str(o, "similar_to", a),
			conflict_note        = atlas_json_str(o, "conflict_note", a),
			delivery             = atlas_json_str(o, "delivery", a),
			target_file          = atlas_json_str(o, "target_file", a),
			preview              = atlas_json_str(o, "preview", a),
			capacity_note        = atlas_json_str(o, "capacity_note", a),
			loaded_target_file   = atlas_json_str(o, "loaded_target_file", a),
			loaded_capacity_note = atlas_json_str(o, "loaded_capacity_note", a),
			loaded_preview       = atlas_json_str(o, "loaded_preview", a),
			target_locked        = atlas_json_bool(o, "target_locked"),
			skill_name           = atlas_json_str(o, "skill_name", a),
			skill_description    = atlas_json_str(o, "skill_description", a),
			skill_body           = atlas_json_str(o, "skill_body", a),
			skill_evidence       = atlas_json_str(o, "skill_evidence", a),
			skill_op             = atlas_json_str(o, "skill_op", a),
			skill_patch_text     = atlas_json_str(o, "skill_patch_text", a),
			skill_base_version   = atlas_json_int(o, "skill_base_version"),
			skill_base_hash      = atlas_json_str(o, "skill_base_hash", a),
			current_body_hash    = atlas_json_str(o, "current_body_hash", a),
			stale                = atlas_json_bool(o, "stale"),
			skill_locked         = atlas_json_bool(o, "skill_locked"),
			skill_created_by     = atlas_json_str(o, "skill_created_by", a),
			patch_error          = atlas_json_str(o, "patch_error", a),
			policy_kind          = atlas_json_str(o, "policy_kind", a),
			policy_rule          = atlas_json_str(o, "policy_rule", a),
			policy_threshold     = atlas_json_int(o, "policy_threshold"),
			policy_shadow_mode   = atlas_json_bool(o, "policy_shadow_mode"),
			policy_shadow_days   = atlas_json_int(o, "policy_shadow_days"),
			check_total_sessions = atlas_json_int(o, "check_total_sessions"),
			check_would_fire     = atlas_json_int(o, "check_would_fire"),
			check_enough_data    = atlas_json_bool(o, "check_enough_data"),
			check_summary        = atlas_json_str(o, "check_summary", a),
			custom_cmd_type      = atlas_json_str(o, "custom_cmd_type", a),
			profile_slug         = atlas_json_str(o, "profile_slug", a),
			profile_op           = atlas_json_str(o, "profile_op", a),
			profile_text         = atlas_json_str(o, "profile_text", a),
			profile_model        = atlas_json_str(o, "profile_model", a),
			profile_thinking     = atlas_json_str(o, "profile_thinking", a),
			is_pattern           = atlas_json_bool(o, "is_pattern"),
			cluster_sig          = atlas_json_str(o, "cluster_sig", a),
			created_ts           = atlas_json_i64(o, "created_ts"),
		}
		if prev, has := saved[pid]; has {
			row.broad_projects = prev.broad_projects
			row.broad_harness = prev.broad_harness
			if prev.override_target != "" {
				row.override_target = strings.clone(prev.override_target, a)
			}
			if prev.live_check_summary != "" {
				row.live_check_summary = strings.clone(prev.live_check_summary, a)
			}
		}
		if pid != "" && atlas_op_in_flight(.Proposal_Triage, pid) {
			row.mutating = true
		}
		append(&atlas_page.proposals, row)
	}

	// Re-resolve selection and expansion by proposal id (falls back to clamped index if removed).
	if len(atlas_page.proposals) == 0 {
		atlas_inbox_set_selected(0)
		atlas_inbox_set_expanded(-1)
		app.redraw = true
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
	app.redraw = true
}

atlas_policies_refresh :: proc(force := false) {
	if r, ready := atlas_load_start(&atlas_page.pol_load, core.Policy_List{}, force); ready {
		atlas_policies_apply(r)
	}
}

@(private = "file")
atlas_policies_apply :: proc(r: core.Result) {
	if !r.ok {
		atlas_load_set_err(&atlas_page.pol_load, r.error != "" ? r.error : "could not load policies")
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(&atlas_page.pol_load, "background core reply did not finish")
		app.redraw = true
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if jerr != nil {
		atlas_load_set_err(&atlas_page.pol_load, "could not parse policies")
		app.redraw = true
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		atlas_load_set_err(&atlas_page.pol_load, "unexpected policies response")
		app.redraw = true
		return
	}
	arr, aok := root["policies"].(json.Array)
	if !aok {
		atlas_load_set_err(&atlas_page.pol_load, "unexpected policies response")
		app.redraw = true
		return
	}
	a := atlas_pol_reset_arena()
	atlas_page.pol_loaded = true
	atlas_load_set_err(&atlas_page.pol_load, "")
	for item in arr {
		o, ook := item.(json.Object)
		if !ook do continue
		pid := atlas_json_str(o, "id", a)
		append(&atlas_page.policies, Atlas_Policy_Row {
			id                       = pid,
			kind                     = atlas_json_str(o, "kind", a),
			rule                     = atlas_json_str(o, "rule", a),
			enabled                  = atlas_json_bool(o, "enabled"),
			threshold                = atlas_json_int(o, "threshold"),
			max_triggers_per_session = atlas_json_int(o, "max_triggers_per_session"),
			scope_projects           = atlas_json_str(o, "scope_projects", a),
			scope_harnesses          = atlas_json_str(o, "scope_harnesses", a),
			scope_models             = atlas_json_str(o, "scope_models", a),
			shadow_mode              = atlas_json_bool(o, "shadow_mode"),
			shadow_until_ts          = atlas_json_i64(o, "shadow_until_ts"),
			shadow_active            = atlas_json_bool(o, "shadow_active"),
			shadow_hits_7d           = atlas_json_int(o, "shadow_hits_7d"),
			shadow_summary           = atlas_json_str(o, "shadow_summary", a),
			why                      = atlas_json_str(o, "why", a),
			created_by               = atlas_json_str(o, "created_by", a),
			nudge_text               = atlas_json_str(o, "nudge_text", a),
			created_ts               = atlas_json_i64(o, "created_ts"),
			updated_ts               = atlas_json_i64(o, "updated_ts"),
			mutating                 = pid != "" && atlas_op_in_flight(.Policy_Toggle, pid),
		})
	}
	atlas_recompute_tab_scope_matches()
	app.redraw = true
}

atlas_rejections_refresh :: proc(force := false) {
	if r, ready := atlas_load_start(&atlas_page.rej_load, core.Rejection_List{}, force); ready {
		atlas_rejections_apply(r)
	}
}

@(private = "file")
atlas_rejections_apply :: proc(r: core.Result) {
	if !r.ok {
		atlas_load_set_err(&atlas_page.rej_load, r.error != "" ? r.error : "could not load dismissed suggestions")
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(&atlas_page.rej_load, "background core reply did not finish")
		app.redraw = true
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if jerr != nil {
		atlas_load_set_err(&atlas_page.rej_load, "could not parse dismissed suggestions")
		app.redraw = true
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		atlas_load_set_err(&atlas_page.rej_load, "unexpected dismissed suggestions response")
		app.redraw = true
		return
	}
	arr, aok := root["entries"].(json.Array)
	if !aok {
		atlas_load_set_err(&atlas_page.rej_load, "unexpected dismissed suggestions response")
		app.redraw = true
		return
	}
	a := atlas_rej_reset_arena()
	atlas_page.rej_loaded = true
	atlas_load_set_err(&atlas_page.rej_load, "")
	for item in arr {
		o, ook := item.(json.Object)
		if !ook do continue
		rid := atlas_json_str(o, "id", a)
		append(&atlas_page.rejections, Atlas_Rejection_Row {
			id             = rid,
			signature      = atlas_json_str(o, "signature", a),
			target_surface = atlas_json_str(o, "target_surface", a),
			scope_key      = atlas_json_str(o, "scope_key", a),
			summary        = atlas_json_str(o, "summary", a),
			reason         = atlas_json_str(o, "reason", a),
			created_ts     = atlas_json_i64(o, "created_ts"),
			mutating       = rid != "" && atlas_op_in_flight(.Rejection_Restore, rid),
		})
	}
	app.redraw = true
}

atlas_proposal_set_broad_projects :: proc(idx: int, broad: bool) {
	if idx < 0 || idx >= len(atlas_page.proposals) do return
	p := &atlas_page.proposals[idx]
	if p.broad_projects == broad do return
	p.broad_projects = broad
	if p.kind == "policy" && p.policy_kind != core.POLICY_KIND_COMMAND_GUARD {
		sp := p.broad_projects ? "" : p.scope_projects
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

@(private = "file")
atlas_policy_check_apply :: proc(r: core.Result, prop_id: string, broad: bool) {
	if !r.ok || r.pending || r.data == "" do return
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if jerr != nil do return
	root, rok := v.(json.Object)
	if !rok || !atlas_page.prop_arena_init do return
	for &p in atlas_page.proposals {
		if p.id == prop_id && p.broad_projects == broad {
			p.live_check_summary = atlas_json_str(root, "summary_text", virtual.arena_allocator(&atlas_page.prop_arena))
			app.redraw = true
			break
		}
	}
}

atlas_proposal_toggle_scope :: proc(idx: int) {
	if idx < 0 || idx >= len(atlas_page.proposals) do return
	atlas_proposal_set_broad_projects(idx, !atlas_page.proposals[idx].broad_projects)
}

atlas_policy_suggest_run :: proc() {
	if atlas_op_in_flight(.Policy_Suggest) do return
	_ = atlas_op_start(.Policy_Suggest, core.Policy_Suggest{days = 30})
}

@(private = "file")
atlas_policy_suggest_apply :: proc(r: core.Result) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not check past sessions", err = true)
		return
	}
	if r.pending {
		toast_show("Could not check past sessions — background core reply did not finish", err = true)
		return
	}
	msg := "Checked past sessions for loops"
	if r.data != "" {
		v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 8)
		if jerr == nil {
			if root, rok := v.(json.Object); rok {
				staged := atlas_json_int(root, "staged")
				if staged > 0 {
					msg = fmt.tprintf("Found %d recurring loop pattern(s) — added to Inbox", staged)
				} else {
					msg = "No new recurring loop patterns found in recent pi sessions"
				}
			}
		}
	}
	toast_show(msg)
	atlas_refresh_all()
	app.redraw = true
}

atlas_memory_do_search :: proc(force := false) {
	q := strings.trim_space(tf_text(&atlas_page.mem_field))
	atlas_memory_do_search_query(q, force)
}

atlas_memory_search_hits_visible :: proc() -> bool {
	if !atlas_page.mem_searched do return false
	if atlas_page.mem_search_load.loading || atlas_page.mem_search_load.err != "" {
		if atlas_page.mem_search_shown_query != atlas_page.mem_search_req_query {
			return false
		}
	}
	return true
}

@(private = "file")
atlas_memory_do_search_query :: proc(q: string, force := false) {
	l := &atlas_page.mem_search_load
	if q == "" {
		atlas_page.mem_search_seq += 1
		atlas_page.mem_open_seq += 1
		l.dirty = false
		atlas_load_drop(l)
		atlas_load_set_err(l, "")
		atlas_load_str_set(&atlas_page.mem_search_req_query, "")
		atlas_load_str_set(&atlas_page.mem_search_shown_query, "")
		atlas_load_str_set(&atlas_page.mem_search_pending_q, "")
		atlas_page.mem_open_load.dirty = false
		atlas_load_drop(&atlas_page.mem_open_load)
		atlas_load_set_err(&atlas_page.mem_open_load, "")
		atlas_load_str_set(&atlas_page.mem_open_req_id, "")
		atlas_load_str_set(&atlas_page.mem_open_err_id, "")
		_ = atlas_mem_reset_arena()
		atlas_page.mem_searched = true
		app.redraw = true
		return
	}
	if !client.attached || client.sock == nil {
		atlas_page.mem_search_seq += 1
		seq := atlas_page.mem_search_seq
		l.dirty = false
		atlas_load_drop(l)
		atlas_load_set_err(l, "")
		atlas_load_str_set(&atlas_page.mem_search_req_query, q)
		atlas_load_str_set(&atlas_page.mem_search_pending_q, "")
		atlas_page.mem_search_req_seq = seq
		r := client_run(core.Memory_Search{query = q, limit = 25})
		atlas_memory_search_apply(r, seq, q)
		return
	}
	if client_lost_refuse(note = false) {
		l.dirty = false
		atlas_load_drop(l, abandon = false)
		atlas_load_set_err(l, LOST_NOTE)
		atlas_load_str_set(&atlas_page.mem_search_req_query, q)
		atlas_load_str_set(&atlas_page.mem_search_pending_q, "")
		app.redraw = true
		return
	}
	// Coalesce identical-query refreshes while in flight; a different query (or explicit force)
	// immediately supersedes the older in-flight query so its late reply can never overwrite newer results.
	if !force && l.loading && l.req_id != "" && rawptr(client.sock) == l.sock && q == atlas_page.mem_search_req_query {
		l.dirty = true
		atlas_load_str_set(&atlas_page.mem_search_pending_q, q)
		return
	}
	atlas_page.mem_search_seq += 1
	seq := atlas_page.mem_search_seq
	atlas_load_str_set(&atlas_page.mem_search_req_query, q)
	atlas_load_str_set(&atlas_page.mem_search_pending_q, "")
	atlas_page.mem_search_req_seq = seq
	_, _ = atlas_load_start(l, core.Memory_Search{query = q, limit = 25}, force = true)
}

@(private = "file")
atlas_memory_search_apply :: proc(r: core.Result, seq: u64, query: string) {
	if seq != atlas_page.mem_search_seq do return
	if !r.ok {
		atlas_load_set_err(&atlas_page.mem_search_load, r.error != "" ? r.error : "search failed")
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(&atlas_page.mem_search_load, "background core reply did not finish")
		app.redraw = true
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 12)
	if jerr != nil {
		atlas_load_set_err(&atlas_page.mem_search_load, "could not parse search results")
		app.redraw = true
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		atlas_load_set_err(&atlas_page.mem_search_load, "unexpected search response format")
		app.redraw = true
		return
	}
	// Drop any in-flight Memory_Open from the previous hit list before resetting the arena.
	atlas_page.mem_open_seq += 1
	atlas_page.mem_open_load.dirty = false
	atlas_load_drop(&atlas_page.mem_open_load)
	atlas_load_set_err(&atlas_page.mem_open_load, "")
	atlas_load_str_set(&atlas_page.mem_open_req_id, "")
	atlas_load_str_set(&atlas_page.mem_open_err_id, "")

	a := atlas_mem_reset_arena()
	atlas_page.mem_searched = true
	atlas_load_str_set(&atlas_page.mem_search_shown_query, query)
	atlas_load_set_err(&atlas_page.mem_search_load, "")
	atlas_page.mem_note = atlas_json_str(root, "note", a)
	if hits, hok := root["hits"].(json.Array); hok {
		for item in hits {
			o, ook := item.(json.Object)
			if !ook do continue
			append(&atlas_page.mem_hits, Atlas_Mem_Hit {
				id      = atlas_json_str(o, "id", a),
				kind    = atlas_json_str(o, "kind", a),
				harness = atlas_json_str(o, "harness", a),
				date    = atlas_json_str(o, "date", a),
				title   = atlas_json_str(o, "title", a),
				excerpt = atlas_json_str(o, "excerpt", a),
			})
		}
	}
	app.redraw = true
}

@(private = "file")
atlas_memory_search_poll :: proc() -> bool {
	l := &atlas_page.mem_search_load
	if l.req_id == "" do return false
	if l.req_id in client.results {
		r := client_take_result(l.req_id)
		was_dirty := l.dirty
		req_seq := atlas_page.mem_search_req_seq
		req_q := strings.clone(atlas_page.mem_search_req_query, context.temp_allocator)
		pending_q := strings.clone(atlas_page.mem_search_pending_q, context.temp_allocator)
		l.dirty = false
		atlas_load_str_set(&atlas_page.mem_search_pending_q, "")
		atlas_load_drop(l, taken = true)
		atlas_memory_search_apply(r, req_seq, req_q)
		if was_dirty && pending_q != "" && client.sock != nil && !client.lost {
			atlas_memory_do_search_query(pending_q, force = true)
		}
		return true
	}
	if rawptr(client.sock) != l.sock || (client.sock != nil && client.lost) {
		l.dirty = false
		atlas_load_str_set(&atlas_page.mem_search_pending_q, "")
		atlas_load_drop(l, abandon = false)
		atlas_load_set_err(l, LOST_NOTE)
		return true
	}
	if time.tick_since(l.sent_at) >= ATLAS_LOAD_TIMEOUT {
		was_dirty := l.dirty
		pending_q := strings.clone(atlas_page.mem_search_pending_q, context.temp_allocator)
		l.dirty = false
		atlas_load_str_set(&atlas_page.mem_search_pending_q, "")
		atlas_load_drop(l, abandon = true)
		atlas_load_set_err(l, "Timed out waiting for Deckhand's background core")
		if was_dirty && pending_q != "" && client.sock != nil && !client.lost {
			atlas_memory_do_search_query(pending_q, force = true)
		}
		return true
	}
	if l.loading && !l.header_shown && time.tick_since(l.sent_at) >= ATLAS_LOAD_HEADER_DELAY {
		l.header_shown = true
		return true
	}
	return false
}

atlas_memory_open_hit :: proc(idx: int) {
	if idx < 0 || idx >= len(atlas_page.mem_hits) do return
	hit_id := strings.clone(atlas_page.mem_hits[idx].id, context.temp_allocator)
	l := &atlas_page.mem_open_load
	if l.loading && atlas_page.mem_open_req_id != "" {
		// Decide toggle against the hit currently being loaded (what the user last asked for):
		// clicking the loading hit cancels it; clicking the already-open hit cancels the other
		// load and keeps the already-open hit open instead of closing everything.
		if atlas_page.mem_open_req_id == hit_id || atlas_page.mem_open_id == hit_id {
			atlas_page.mem_open_seq += 1
			l.dirty = false
			atlas_load_drop(l)
			atlas_load_set_err(l, "")
			atlas_load_str_set(&atlas_page.mem_open_req_id, "")
			atlas_load_str_set(&atlas_page.mem_open_err_id, "")
			app.redraw = true
			return
		}
	} else if atlas_page.mem_open_id == hit_id {
		atlas_page.mem_open_seq += 1
		l.dirty = false
		atlas_load_drop(l)
		atlas_load_set_err(l, "")
		atlas_load_str_set(&atlas_page.mem_open_req_id, "")
		atlas_load_str_set(&atlas_page.mem_open_err_id, "")
		_ = atlas_mem_open_reset_arena()
		app.redraw = true
		return
	}
	atlas_page.mem_open_seq += 1
	seq := atlas_page.mem_open_seq
	atlas_page.mem_open_req_seq = seq
	atlas_load_str_set(&atlas_page.mem_open_req_id, hit_id)
	atlas_load_str_set(&atlas_page.mem_open_err_id, "")
	if r, ready := atlas_load_start(l, core.Memory_Open{id = hit_id, before = 3, after = 3}, force = true); ready {
		atlas_memory_open_apply(r, seq, hit_id)
	} else if l.err != "" {
		atlas_load_str_set(&atlas_page.mem_open_err_id, hit_id)
	}
}

@(private = "file")
atlas_memory_open_apply :: proc(r: core.Result, seq: u64, hit_id: string) {
	if seq != atlas_page.mem_open_seq do return
	l := &atlas_page.mem_open_load
	if !r.ok {
		atlas_load_set_err(l, r.error != "" ? r.error : "could not open hit")
		atlas_load_str_set(&atlas_page.mem_open_err_id, hit_id)
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(l, "background core reply did not finish")
		atlas_load_str_set(&atlas_page.mem_open_err_id, hit_id)
		app.redraw = true
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 12)
	if jerr != nil {
		atlas_load_set_err(l, "could not parse result")
		atlas_load_str_set(&atlas_page.mem_open_err_id, hit_id)
		app.redraw = true
		return
	}
	if root, rok := v.(json.Object); rok {
		if body, bok := root["content"].(json.String); bok {
			oa := atlas_mem_open_reset_arena()
			atlas_page.mem_open_id = strings.clone(hit_id, oa)
			atlas_page.mem_open_body = strings.clone(string(body), oa)
			atlas_load_set_err(l, "")
			atlas_load_str_set(&atlas_page.mem_open_err_id, "")
			app.redraw = true
			return
		}
	}
	atlas_load_set_err(l, "unexpected memory response format")
	atlas_load_str_set(&atlas_page.mem_open_err_id, hit_id)
	app.redraw = true
}

@(private = "file")
atlas_memory_open_poll :: proc() -> bool {
	l := &atlas_page.mem_open_load
	if l.req_id == "" do return false
	if l.req_id in client.results {
		r := client_take_result(l.req_id)
		req_seq := atlas_page.mem_open_req_seq
		req_id := strings.clone(atlas_page.mem_open_req_id, context.temp_allocator)
		l.dirty = false
		atlas_load_drop(l, taken = true)
		atlas_memory_open_apply(r, req_seq, req_id)
		return true
	}
	if rawptr(client.sock) != l.sock || (client.sock != nil && client.lost) {
		l.dirty = false
		atlas_load_drop(l, abandon = false)
		atlas_load_set_err(l, LOST_NOTE)
		atlas_load_str_set(&atlas_page.mem_open_err_id, atlas_page.mem_open_req_id)
		return true
	}
	if time.tick_since(l.sent_at) >= ATLAS_LOAD_TIMEOUT {
		l.dirty = false
		atlas_load_drop(l, abandon = true)
		atlas_load_set_err(l, "Timed out waiting for Deckhand's background core")
		atlas_load_str_set(&atlas_page.mem_open_err_id, atlas_page.mem_open_req_id)
		return true
	}
	if l.loading && !l.header_shown && time.tick_since(l.sent_at) >= ATLAS_LOAD_HEADER_DELAY {
		l.header_shown = true
		return true
	}
	return false
}

atlas_memory_rebuild :: proc() {
	ui_do(core.Memory_Rebuild{full = false, async = true})
	toast_show("Rebuilding memory index in background…")
	app.redraw = true
}

@(private = "file")
atlas_mem_browse_reset_arena :: proc() -> runtime.Allocator {
	if atlas_page.mem_browse_arena_init do virtual.arena_destroy(&atlas_page.mem_browse_arena)
	_ = virtual.arena_init_growing(&atlas_page.mem_browse_arena)
	atlas_page.mem_browse_arena_init = true
	a := virtual.arena_allocator(&atlas_page.mem_browse_arena)
	atlas_page.mem_items = make([dynamic]Atlas_Mem_Item, 0, 64, a)
	atlas_page.mem_rows = make([dynamic]Atlas_Mem_Display_Row, 0, 70, a)
	atlas_page.mem_next_cursor = ""
	return a
}

@(private = "file")
atlas_mem_set_forget_confirm :: proc(id: string) {
	delete(atlas_page.mem_forget_confirm_id)
	atlas_page.mem_forget_confirm_id = id != "" ? strings.clone(id) : ""
}

@(private = "file")
atlas_mem_set_selected_id :: proc(id: string) {
	if id != atlas_page.mem_selected_id {
		atlas_mem_set_forget_confirm("")
	}
	delete(atlas_page.mem_selected_id)
	atlas_page.mem_selected_id = id != "" ? strings.clone(id) : ""
}

@(private = "file")
atlas_mem_set_curate_err :: proc(msg: string) {
	delete(atlas_page.mem_curate_err)
	atlas_page.mem_curate_err = msg != "" ? strings.clone(msg) : ""
}

@(private = "file")
atlas_mem_rebuild_rows :: proc() {
	if !atlas_page.mem_browse_arena_init do return
	a := virtual.arena_allocator(&atlas_page.mem_browse_arena)
	atlas_page.mem_rows = make([dynamic]Atlas_Mem_Display_Row, 0, len(atlas_page.mem_items) + 4, a)

	loaded_count := 0
	recall_count := 0
	for it in atlas_page.mem_items {
		if it.tier == "loaded" do loaded_count += 1
		else do recall_count += 1
	}

	if loaded_count > 0 {
		append(&atlas_page.mem_rows, Atlas_Mem_Display_Row{
			kind     = .Header,
			label    = fmt.aprintf("Every session (%d)", loaded_count, allocator = a),
			item_idx = -1,
		})
		for it, i in atlas_page.mem_items {
			if it.tier == "loaded" {
				append(&atlas_page.mem_rows, Atlas_Mem_Display_Row{kind = .Entry, item_idx = i})
			}
		}
	}
	if recall_count > 0 {
		append(&atlas_page.mem_rows, Atlas_Mem_Display_Row{
			kind     = .Header,
			label    = fmt.aprintf("Only when relevant (%d)", recall_count, allocator = a),
			item_idx = -1,
		})
		for it, i in atlas_page.mem_items {
			if it.tier != "loaded" {
				append(&atlas_page.mem_rows, Atlas_Mem_Display_Row{kind = .Entry, item_idx = i})
			}
		}
	}
	if atlas_page.mem_has_more {
		rem := max(0, atlas_page.mem_total - len(atlas_page.mem_items))
		append(&atlas_page.mem_rows, Atlas_Mem_Display_Row{
			kind     = .Load_More,
			label    = rem > 0 ? fmt.aprintf("Load more… (%d remaining)", rem, allocator = a) : "Load more…",
			item_idx = -1,
		})
	}
}

@(private = "file")
atlas_mem_filter_tier :: proc(f: Atlas_Mem_Filter) -> string {
	switch f {
	case .All:    return ""
	case .Loaded: return "loaded"
	case .Recall: return "recall"
	}
	return ""
}

@(private = "file")
atlas_memory_browse_reconcile_selection :: proc() {
	// Preserve selection ONLY if still present; NEVER auto-select mem_items[0] when a refresh drops the selected entry.
	if atlas_page.mem_selected_id == "" do return
	for it in atlas_page.mem_items {
		if it.id == atlas_page.mem_selected_id do return
	}
	atlas_mem_set_selected_id("")
}

@(private = "file")
atlas_mem_browse_stage_discard :: proc() {
	if atlas_page.mem_browse_stage.arena_init {
		virtual.arena_destroy(&atlas_page.mem_browse_stage.arena)
	}
	atlas_page.mem_browse_stage = {}
}

@(private = "file")
atlas_mem_browse_stage_reset :: proc() -> runtime.Allocator {
	atlas_mem_browse_stage_discard()
	_ = virtual.arena_init_growing(&atlas_page.mem_browse_stage.arena)
	atlas_page.mem_browse_stage.arena_init = true
	a := virtual.arena_allocator(&atlas_page.mem_browse_stage.arena)
	atlas_page.mem_browse_stage.items = make([dynamic]Atlas_Mem_Item, 0, 64, a)
	return a
}

@(private = "file")
atlas_mem_browse_stage_commit :: proc(reset_scroll: bool) {
	st := &atlas_page.mem_browse_stage
	if !st.arena_init do return
	// Disarm any pending Forget confirmation whenever a browse list swap lands.
	atlas_mem_set_forget_confirm("")
	if atlas_page.mem_browse_arena_init do virtual.arena_destroy(&atlas_page.mem_browse_arena)
	atlas_page.mem_browse_arena = st.arena
	atlas_page.mem_browse_arena_init = true
	atlas_page.mem_items = st.items
	atlas_page.mem_items.allocator = virtual.arena_allocator(&atlas_page.mem_browse_arena)
	atlas_page.mem_total = st.total
	atlas_page.mem_has_more = st.has_more
	atlas_page.mem_next_cursor = st.next_cursor
	if st.has_caps {
		atlas_page.mem_user_used = st.user_used
		atlas_page.mem_user_cap = st.user_cap
		atlas_page.mem_memory_used = st.memory_used
		atlas_page.mem_memory_cap = st.memory_cap
	}
	st^ = {}
	atlas_page.mem_browse_loaded = true
	atlas_load_set_err(&atlas_page.mem_browse_load, "")
	if reset_scroll do atlas_page.mem_scroll = 0
	atlas_mem_rebuild_rows()
	atlas_memory_browse_reconcile_selection()
	app.redraw = true
}

@(private = "file")
atlas_memory_browse_send_page :: proc(req: Atlas_Mem_Browse_Req, after_cursor: string) {
	tier_arg := atlas_mem_filter_tier(req.filter)
	atlas_page.mem_browse_req = req
	_, _ = atlas_load_start(&atlas_page.mem_browse_load, core.Memory_List{tier = tier_arg, after = after_cursor, limit = 100}, force = true)
}

@(private = "file")
atlas_memory_browse_apply_page :: proc(r: core.Result, req: Atlas_Mem_Browse_Req) -> (applied: bool, added: int) {
	if req.seq != atlas_page.mem_browse_seq || req.filter != atlas_page.mem_filter {
		return false, 0
	}
	if !r.ok {
		atlas_load_set_err(&atlas_page.mem_browse_load, r.error != "" ? r.error : "could not load memory entries")
		app.redraw = true
		return false, 0
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(&atlas_page.mem_browse_load, "background core reply did not finish")
		app.redraw = true
		return false, 0
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 12)
	if jerr != nil {
		atlas_load_set_err(&atlas_page.mem_browse_load, "could not parse memory list")
		app.redraw = true
		return false, 0
	}
	root, rok := v.(json.Object)
	if !rok {
		atlas_load_set_err(&atlas_page.mem_browse_load, "unexpected memory list format")
		app.redraw = true
		return false, 0
	}

	a: runtime.Allocator
	dst_items: ^[dynamic]Atlas_Mem_Item
	if req.staged {
		st := &atlas_page.mem_browse_stage
		if req.reset || !st.arena_init {
			a = atlas_mem_browse_stage_reset()
		} else {
			a = virtual.arena_allocator(&st.arena)
		}
		st.total = atlas_json_int(root, "total")
		st.has_more = atlas_json_bool(root, "has_more")
		st.next_cursor = atlas_json_str(root, "next_cursor", a)
		if caps, cok := root["capacities"].(json.Object); cok {
			st.has_caps = true
			st.user_used = atlas_json_int(caps, "user_used")
			st.user_cap = atlas_json_int(caps, "user_cap")
			st.memory_used = atlas_json_int(caps, "memory_used")
			st.memory_cap = atlas_json_int(caps, "memory_cap")
		}
		dst_items = &st.items
	} else {
		// Disarm any pending Forget confirmation whenever a browse reply lands so list shifts can never confirm the wrong entry.
		atlas_mem_set_forget_confirm("")

		if req.reset || !atlas_page.mem_browse_arena_init {
			a = atlas_mem_browse_reset_arena()
			if req.reset_scroll do atlas_page.mem_scroll = 0
		} else {
			a = virtual.arena_allocator(&atlas_page.mem_browse_arena)
		}
		atlas_page.mem_browse_loaded = true
		atlas_load_set_err(&atlas_page.mem_browse_load, "")

		atlas_page.mem_total = atlas_json_int(root, "total")
		atlas_page.mem_has_more = atlas_json_bool(root, "has_more")
		atlas_page.mem_next_cursor = atlas_json_str(root, "next_cursor", a)
		if caps, cok := root["capacities"].(json.Object); cok {
			atlas_page.mem_user_used = atlas_json_int(caps, "user_used")
			atlas_page.mem_user_cap = atlas_json_int(caps, "user_cap")
			atlas_page.mem_memory_used = atlas_json_int(caps, "memory_used")
			atlas_page.mem_memory_cap = atlas_json_int(caps, "memory_cap")
		}
		dst_items = &atlas_page.mem_items
	}

	seen := make(map[string]bool, max(16, len(dst_items^) + 100), context.temp_allocator)
	for it in dst_items^ {
		seen[it.id] = true
	}

	if items, iok := root["items"].(json.Array); iok {
		for el in items {
			o, ook := el.(json.Object)
			if !ook do continue
			id_s := atlas_json_str(o, "id", a)
			if id_s == "" || seen[id_s] do continue
			seen[id_s] = true
			append(dst_items, Atlas_Mem_Item{
				id         = id_s,
				version    = atlas_json_int(o, "version"),
				tier       = atlas_json_str(o, "tier", a),
				kind       = atlas_json_str(o, "kind", a),
				source     = atlas_json_str(o, "source", a),
				project    = atlas_json_str(o, "project", a),
				locked     = atlas_json_bool(o, "locked"),
				date       = atlas_json_str(o, "date", a),
				file       = atlas_json_str(o, "file", a),
				line       = atlas_json_int(o, "line"),
				line_chars = atlas_json_int(o, "line_chars"),
				preview    = atlas_json_str(o, "preview", a),
				text       = atlas_json_str(o, "text", a),
				mutating   = atlas_op_in_flight(.Memory_Curate, id_s),
			})
			added += 1
		}
	}

	if !req.staged {
		atlas_mem_rebuild_rows()
		app.redraw = true
	}
	return true, added
}

@(private = "file")
atlas_memory_browse_run_followup :: proc(req: Atlas_Mem_Browse_Req, pending: Atlas_Mem_Browse_Pending) {
	if pending.active {
		min_target := pending.preserve_pages ? max(pending.target_count, req.target_count) : 0
		atlas_memory_browse_refresh_with_target(
			reset = pending.reset,
			reset_scroll = pending.reset_scroll,
			preserve_pages = pending.preserve_pages,
			force = true,
			min_target = min_target,
		)
	} else {
		atlas_memory_browse_refresh_with_target(
			reset = true,
			reset_scroll = false,
			preserve_pages = true,
			force = true,
			min_target = req.target_count,
		)
	}
}

@(private = "file")
atlas_memory_browse_poll :: proc() -> bool {
	l := &atlas_page.mem_browse_load
	if l.req_id == "" do return false
	if l.req_id in client.results {
		r := client_take_result(l.req_id)
		was_dirty := l.dirty
		was_mutated := l.mutated_in_flight
		req := atlas_page.mem_browse_req
		pending := atlas_page.mem_browse_pending
		l.dirty = false
		atlas_page.mem_browse_pending = {}
		atlas_load_drop(l, taken = true)

		// Any superseded reply is discarded without touching the visible list.
		if req.seq != atlas_page.mem_browse_seq || req.filter != atlas_page.mem_filter {
			atlas_mem_browse_stage_discard()
			return true
		}

		// With staging in place, a dirty preserve chain's pages are never applied; discard staging
		// and start the coalesced follow-up immediately using max(pending.target_count, req.target_count).
		// Same when a non-staged load had a local mutation while in flight.
		if was_dirty && (req.staged || was_mutated) && client.sock != nil && !client.lost {
			atlas_mem_browse_stage_discard()
			atlas_memory_browse_run_followup(req, pending)
			return true
		}

		applied, added := atlas_memory_browse_apply_page(r, req)
		if was_dirty && client.sock != nil && !client.lost {
			atlas_mem_browse_stage_discard()
			atlas_memory_browse_run_followup(req, pending)
			return true
		}
		if req.staged {
			if !applied {
				atlas_mem_browse_stage_discard()
				return true
			}
			st := &atlas_page.mem_browse_stage
			if req.pages_fetched < req.max_pages && st.has_more && st.next_cursor != "" && added > 0 && len(st.items) < req.target_count && client.sock != nil && !client.lost {
				next_req := req
				next_req.reset = false
				next_req.pages_fetched += 1
				atlas_memory_browse_send_page(next_req, strings.clone(st.next_cursor, context.temp_allocator))
				return true
			}
			atlas_mem_browse_stage_commit(req.reset_scroll)
			return true
		}
		if applied {
			atlas_memory_browse_reconcile_selection()
		}
		return true
	}
	if rawptr(client.sock) != l.sock || (client.sock != nil && client.lost) {
		l.dirty = false
		atlas_page.mem_browse_pending = {}
		atlas_mem_browse_stage_discard()
		atlas_load_drop(l, abandon = false)
		atlas_load_set_err(l, LOST_NOTE)
		return true
	}
	if time.tick_since(l.sent_at) >= ATLAS_LOAD_TIMEOUT {
		was_dirty := l.dirty
		req := atlas_page.mem_browse_req
		pending := atlas_page.mem_browse_pending
		l.dirty = false
		atlas_page.mem_browse_pending = {}
		atlas_mem_browse_stage_discard()
		atlas_load_drop(l, abandon = true)
		atlas_load_set_err(l, "Timed out waiting for Deckhand's background core")
		if was_dirty && client.sock != nil && !client.lost {
			atlas_memory_browse_run_followup(req, pending)
		}
		return true
	}
	if l.loading && !l.header_shown && time.tick_since(l.sent_at) >= ATLAS_LOAD_HEADER_DELAY {
		l.header_shown = true
		return true
	}
	return false
}

atlas_memory_browse_refresh :: proc(reset := true, reset_scroll := false, preserve_pages := false, force := false) {
	atlas_memory_browse_refresh_with_target(reset, reset_scroll, preserve_pages, force, 0)
}

@(private = "file")
atlas_memory_browse_refresh_with_target :: proc(reset := true, reset_scroll := false, preserve_pages := false, force := false, min_target := 0) {
	if (!atlas_view_visible(.Memory) && atlas_page.tab != .Memory) || atlas_page.mem_mode != .Browse do return
	// Disarm any pending Forget confirmation whenever the list refreshes so sync shifts can never confirm the wrong entry.
	atlas_mem_set_forget_confirm("")

	l := &atlas_page.mem_browse_load
	prev_count := len(atlas_page.mem_items)
	target_count := preserve_pages && prev_count > 0 ? prev_count : 100
	if preserve_pages && min_target > target_count {
		target_count = min_target
	}
	if preserve_pages && l.loading && atlas_page.mem_browse_req.preserve_pages && atlas_page.mem_browse_req.filter == atlas_page.mem_filter {
		target_count = max(target_count, atlas_page.mem_browse_req.target_count)
	}
	eff_reset := reset || !atlas_page.mem_browse_arena_init
	staged := eff_reset && preserve_pages
	max_pages := staged ? 20 : 1
	tier_arg := atlas_mem_filter_tier(atlas_page.mem_filter)

	if !client.attached || client.sock == nil {
		l.dirty = false
		atlas_page.mem_browse_pending = {}
		atlas_mem_browse_stage_discard()
		atlas_load_drop(l)
		atlas_load_set_err(l, "")
		atlas_page.mem_browse_seq += 1
		seq := atlas_page.mem_browse_seq
		after_cursor := eff_reset ? "" : strings.clone(atlas_page.mem_next_cursor, context.temp_allocator)
		applied_any := false
		chain_ok := true
		for page in 1 ..= max_pages {
			req := Atlas_Mem_Browse_Req{
				seq            = seq,
				filter         = atlas_page.mem_filter,
				reset          = (page == 1) && eff_reset,
				reset_scroll   = reset_scroll,
				preserve_pages = preserve_pages,
				staged         = staged,
				target_count   = target_count,
				pages_fetched  = page,
				max_pages      = max_pages,
			}
			r := client_run(core.Memory_List{tier = tier_arg, after = after_cursor, limit = 100})
			applied, added := atlas_memory_browse_apply_page(r, req)
			if !applied {
				chain_ok = false
				break
			}
			applied_any = true
			has_more := staged ? atlas_page.mem_browse_stage.has_more : atlas_page.mem_has_more
			next_cur := staged ? atlas_page.mem_browse_stage.next_cursor : atlas_page.mem_next_cursor
			cur_count := staged ? len(atlas_page.mem_browse_stage.items) : len(atlas_page.mem_items)
			if !has_more || next_cur == "" || added == 0 || cur_count >= target_count {
				break
			}
			after_cursor = strings.clone(next_cur, context.temp_allocator)
		}
		if staged {
			if chain_ok && applied_any {
				atlas_mem_browse_stage_commit(reset_scroll)
			} else {
				atlas_mem_browse_stage_discard()
			}
		} else if applied_any {
			atlas_memory_browse_reconcile_selection()
		}
		return
	}

	if client_lost_refuse(note = false) {
		l.dirty = false
		atlas_page.mem_browse_pending = {}
		atlas_mem_browse_stage_discard()
		atlas_load_drop(l, abandon = false)
		atlas_load_set_err(l, LOST_NOTE)
		app.redraw = true
		return
	}

	if l.loading && l.req_id != "" && rawptr(client.sock) == l.sock {
		// Ignore load-more while any browse request is in flight (stale cursor or duplicate click).
		if !reset && !force {
			return
		}
		// Coalesce repeated same-filter resets (unless forced, filter changed, or superseding a load-more).
		in_flight_is_reset := atlas_page.mem_browse_req.reset || atlas_page.mem_browse_req.preserve_pages
		if !force && reset && in_flight_is_reset && atlas_page.mem_browse_req.filter == atlas_page.mem_filter {
			l.dirty = true
			cand_target := preserve_pages ? max(target_count, atlas_page.mem_browse_req.target_count) : 100
			if !atlas_page.mem_browse_pending.active {
				atlas_page.mem_browse_pending = {
					active         = true,
					reset          = true,
					reset_scroll   = reset_scroll,
					preserve_pages = preserve_pages,
					target_count   = cand_target,
				}
			} else {
				atlas_page.mem_browse_pending.reset = true
				atlas_page.mem_browse_pending.reset_scroll = atlas_page.mem_browse_pending.reset_scroll || reset_scroll
				atlas_page.mem_browse_pending.preserve_pages = preserve_pages
				atlas_page.mem_browse_pending.target_count = preserve_pages ? max(atlas_page.mem_browse_pending.target_count, cand_target) : 100
			}
			return
		}
	}

	// Start a fresh browse request (superseding any older load-more, filter, or staged chain).
	atlas_mem_browse_stage_discard()
	atlas_page.mem_browse_seq += 1
	atlas_page.mem_browse_pending = {}
	after_cursor := eff_reset ? "" : strings.clone(atlas_page.mem_next_cursor, context.temp_allocator)
	req := Atlas_Mem_Browse_Req{
		seq            = atlas_page.mem_browse_seq,
		filter         = atlas_page.mem_filter,
		reset          = eff_reset,
		reset_scroll   = reset_scroll,
		preserve_pages = preserve_pages,
		staged         = staged,
		target_count   = target_count,
		pages_fetched  = 1,
		max_pages      = max_pages,
	}
	atlas_memory_browse_send_page(req, after_cursor)
}

@(private = "file")
atlas_memory_selected_item_idx :: proc() -> (item: Atlas_Mem_Item, idx: int, ok: bool) {
	if atlas_page.mem_selected_id == "" do return {}, -1, false
	for it, i in atlas_page.mem_items {
		if it.id == atlas_page.mem_selected_id do return it, i, true
	}
	return {}, -1, false
}

@(private = "file")
atlas_memory_selected_item :: proc() -> (item: Atlas_Mem_Item, ok: bool) {
	it, _, found := atlas_memory_selected_item_idx()
	return it, found
}

@(private = "file")
atlas_fmt_commas :: proc(n: int) -> string {
	s := fmt.tprintf("%d", n)
	if len(s) <= 3 do return s
	b := strings.builder_make(context.temp_allocator)
	neg := s[0] == '-'
	digits := neg ? s[1:] : s
	if neg do strings.write_byte(&b, '-')
	rem := len(digits) % 3
	if rem == 0 do rem = 3
	strings.write_string(&b, digits[:rem])
	for i := rem; i < len(digits); i += 3 {
		strings.write_byte(&b, ',')
		strings.write_string(&b, digits[i:i + 3])
	}
	return strings.to_string(b)
}

@(private = "file")
atlas_memory_curate :: proc(op: string, to := "") {
	it, idx, ok := atlas_memory_selected_item_idx()
	if !ok || it.mutating || atlas_op_in_flight(.Memory_Curate, it.id) do return
	atlas_mem_set_curate_err("")
	if idx >= 0 && idx < len(atlas_page.mem_items) && atlas_page.mem_items[idx].id == it.id {
		atlas_page.mem_items[idx].mutating = true
	}
	id_t := strings.clone(it.id, context.temp_allocator)
	_ = atlas_op_start(.Memory_Curate, core.Memory_Curate{op = op, id = id_t, version = it.version, to = to}, key = id_t, arg1 = op, arg2 = to)
}

@(private = "file")
atlas_memory_curate_apply :: proc(r: core.Result, item_id, op, to: string) {
	if !r.ok {
		atlas_op_set_mutating(.Memory_Curate, item_id, 0, "", false)
		msg := r.error != "" ? r.error : "Memory update failed"
		if r.data != "" {
			if v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 6); jerr == nil {
				if o, ook := v.(json.Object); ook && atlas_json_str(o, "code", context.temp_allocator) == "capacity" {
					cur := atlas_json_int(o, "cur")
					nxt := atlas_json_int(o, "next")
					cap := atlas_json_int(o, "cap")
					over := atlas_json_int(o, "over_by")
					msg = fmt.tprintf("Not enough room (%s → %s / %s, over by %s chars) — move or forget an entry first",
						atlas_fmt_commas(cur), atlas_fmt_commas(nxt), atlas_fmt_commas(cap), atlas_fmt_commas(over))
				}
			}
		}
		atlas_mem_set_curate_err(msg)
		toast_show(msg, err = true)
		app.redraw = true
		return
	}
	if r.pending {
		atlas_op_set_mutating(.Memory_Curate, item_id, 0, "", false)
		msg := "Memory update did not finish"
		atlas_mem_set_curate_err(msg)
		toast_show(msg, err = true)
		app.redraw = true
		return
	}
	atlas_op_set_mutating(.Memory_Curate, item_id, 0, "", true)
	atlas_load_mark_mutated(&atlas_page.mem_browse_load)
	switch op {
	case "lock":    toast_show("Memory entry locked")
	case "unlock":  toast_show("Memory entry unlocked")
	case "forget":  toast_show("Memory entry forgotten")
	case "archive": toast_show("Memory entry archived")
	case "move":
		dest_lbl := to == "user" ? "User profile" : (to == "memory" ? "Long-term memory" : "Recall")
		toast_show(fmt.tprintf("Moved entry to %s", dest_lbl))
	}
	atlas_memory_browse_refresh(reset = true, reset_scroll = false, preserve_pages = true)
}

@(private = "file")
atlas_memory_open_selected_file :: proc() {
	it, ok := atlas_memory_selected_item()
	if !ok || it.file == "" do return
	root := core.memory_notes_root_dir(context.temp_allocator)
	if root == "" do return
	abs_path := fmt.tprintf("%s/%s", root, it.file)
	atlas_open_file_path(abs_path, filepath.base(it.file), it.line)
}

atlas_ledger_refresh :: proc(force := false) {
	if r, ready := atlas_load_start(&atlas_page.led_load, core.Ledger_List{limit = 50}, force); ready {
		atlas_ledger_apply(r)
	}
}

@(private = "file")
atlas_ledger_apply :: proc(r: core.Result) {
	if !r.ok {
		atlas_load_set_err(&atlas_page.led_load, r.error != "" ? r.error : "failed to load ledger")
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(&atlas_page.led_load, "background core reply did not finish")
		app.redraw = true
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 12)
	if jerr != nil {
		atlas_load_set_err(&atlas_page.led_load, "could not parse ledger")
		app.redraw = true
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		atlas_load_set_err(&atlas_page.led_load, "unexpected ledger response format")
		app.redraw = true
		return
	}
	a := atlas_led_reset_arena()
	atlas_page.led_loaded = true
	atlas_load_set_err(&atlas_page.led_load, "")
	if changes, cok := root["changes"].(json.Array); cok {
		for item in changes {
			o, ook := item.(json.Object)
			if !ook do continue
			cid: u64 = 0
			if cv, ok := o["change_id"].(json.Integer); ok && cv > 0 do cid = u64(cv)
			append(&atlas_page.led_changes, Atlas_Ledger_Change {
				change_id    = cid,
				entry_id     = atlas_json_str(o, "entry_id", a),
				kind         = atlas_json_str(o, "kind", a),
				action       = atlas_json_str(o, "action", a),
				who          = atlas_json_str(o, "who", a),
				why          = atlas_json_str(o, "why", a),
				diff_summary = atlas_json_str(o, "diff_summary", a),
				ts           = atlas_json_i64(o, "ts"),
				undoable     = atlas_json_bool(o, "undoable"),
			})
		}
	}
	app.redraw = true
}

atlas_ledger_check :: proc() {
	if atlas_op_in_flight(.Ledger_Check) do return
	_ = atlas_op_start(.Ledger_Check, core.Ledger_Check{})
}

@(private = "file")
atlas_ledger_check_apply :: proc(r: core.Result) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Integrity check failed", err = true)
		return
	}
	if r.pending {
		toast_show("Integrity check did not finish", err = true)
		return
	}
	if r.data != "" {
		v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 10)
		if jerr == nil {
			if root, rok := v.(json.Object); rok {
				checked := atlas_json_int(root, "checked")
				clean := atlas_json_int(root, "clean")
				oob := max(0, checked - clean)
				atlas_page.led_oob_count = oob
				atlas_page.led_checked = true
				if oob == 0 {
					toast_show(fmt.tprintf("Integrity OK (%d checked)", checked))
				} else {
					toast_show(fmt.tprintf("%d out-of-band edit(s) found", oob), err = true)
				}
			}
		}
	}
	atlas_ledger_refresh()
	atlas_overview_refresh()
}

atlas_ledger_undo :: proc(change_id: u64, refresh := true, from_weekly := false) -> bool {
	if change_id == 0 || atlas_op_in_flight(.Ledger_Undo, uval = change_id) do return false
	if from_weekly {
		atlas_op_set_mutating(.Ledger_Undo, "", change_id, "weekly", true)
	}
	return atlas_op_start(.Ledger_Undo, core.Ledger_Undo{change_id = change_id}, arg1 = from_weekly ? "weekly" : "", uval = change_id, bval = refresh)
}

@(private = "file")
atlas_ledger_undo_apply :: proc(r: core.Result, change_id: u64, refresh: bool, from_weekly: bool) -> bool {
	if !r.ok {
		if from_weekly do atlas_op_set_mutating(.Ledger_Undo, "", change_id, "weekly", false)
		toast_show(r.error != "" ? r.error : "Undo failed", err = true)
		return false
	}
	if r.pending {
		if from_weekly do atlas_op_set_mutating(.Ledger_Undo, "", change_id, "weekly", false)
		toast_show("Undo did not finish", err = true)
		return false
	}
	if from_weekly {
		atlas_op_set_mutating(.Ledger_Undo, "", change_id, "weekly", true)
		atlas_load_mark_mutated(&atlas_page.ov_load)
	}
	atlas_load_mark_mutated(&atlas_page.led_load)
	toast_show(fmt.tprintf("Reverted change #%d", change_id))
	if refresh do atlas_refresh_all()
	return true
}

atlas_mods_refresh :: proc(force := false) {
	if r, ready := atlas_load_start(&atlas_page.mods_load, core.Mod_List{}, force); ready {
		atlas_mods_apply(r)
	}
}

@(private = "file")
atlas_mods_apply :: proc(r: core.Result) {
	if !r.ok {
		atlas_load_set_err(&atlas_page.mods_load, r.error != "" ? r.error : "could not load mods")
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(&atlas_page.mods_load, "background core reply did not finish")
		app.redraw = true
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if jerr != nil {
		atlas_load_set_err(&atlas_page.mods_load, "could not parse mods")
		app.redraw = true
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		atlas_load_set_err(&atlas_page.mods_load, "unexpected mods response")
		app.redraw = true
		return
	}
	arr, aok := root["mods"].(json.Array)
	if !aok {
		atlas_load_set_err(&atlas_page.mods_load, "unexpected mods response")
		app.redraw = true
		return
	}
	a := atlas_mods_reset_arena()
	atlas_page.mods_loaded = true
	atlas_load_set_err(&atlas_page.mods_load, "")
	for item in arr {
		o, ook := item.(json.Object)
		if !ook do continue
		mid := atlas_json_str(o, "id", a)
		row := Atlas_Mod_Row {
			id           = mid,
			name         = atlas_json_str(o, "name", a),
			version      = atlas_json_str(o, "version", a),
			description  = atlas_json_str(o, "description", a),
			claim        = atlas_json_str(o, "claim", a),
			metric       = atlas_json_str(o, "metric", a),
			status       = atlas_json_str(o, "status", a),
			hold         = atlas_json_str(o, "hold", a),
			hash         = atlas_json_str(o, "hash", a),
			host_mode    = atlas_json_str(o, "host_mode", a),
			last_error   = atlas_json_str(o, "last_error", a),
			errors       = atlas_json_int(o, "errors"),
			caps         = atlas_json_csv(o["caps"], a),
			pending_caps = atlas_json_csv(o["pending_caps"], a),
			mutating     = mid != "" && atlas_mod_op_in_flight(mid),
		}
		append(&atlas_page.mods, row)
	}
	app.redraw = true
}

atlas_instructions_refresh :: proc(force := false) {
	if r, ready := atlas_load_start(&atlas_page.inst_load, core.Instructions_Get{}, force); ready {
		atlas_instructions_apply(r)
	}
}

@(private = "file")
atlas_instructions_apply :: proc(r: core.Result) {
	if !r.ok {
		atlas_load_set_err(&atlas_page.inst_load, r.error != "" ? r.error : "could not load instructions")
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(&atlas_page.inst_load, "background core reply did not finish")
		app.redraw = true
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 10)
	if jerr != nil {
		atlas_load_set_err(&atlas_page.inst_load, "could not parse instructions")
		app.redraw = true
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		atlas_load_set_err(&atlas_page.inst_load, "unexpected instructions response")
		app.redraw = true
		return
	}
	a := atlas_inst_reset_arena()
	inst := Atlas_Instructions_Data{
		loaded           = true,
		all_native_files = make([dynamic]Atlas_Native_Inst_File, 0, 8, a),
	}
	if g, gok := root["global"].(json.Object); gok {
		inst.global_path = atlas_json_str(g, "path", a)
		inst.global_exists = atlas_json_bool(g, "exists")
		inst.global_text = atlas_json_str(g, "text", a)
		inst.global_bytes = atlas_json_int(g, "bytes")
		inst.global_lines = atlas_json_int(g, "lines")
		inst.global_hash = atlas_json_str(g, "hash", a)
		inst.global_tokens = atlas_json_int(g, "estimated_tokens")
	}
	parse_native_files :: proc(val: json.Value, all: ^[dynamic]Atlas_Native_Inst_File, a: runtime.Allocator) -> []Atlas_Native_Inst_File {
		arr, ok := val.(json.Array)
		if !ok || len(arr) == 0 do return nil
		list := make([dynamic]Atlas_Native_Inst_File, 0, len(arr), a)
		for item in arr {
			o, ook := item.(json.Object)
			if !ook do continue
			nf := Atlas_Native_Inst_File{
				harness              = atlas_json_str(o, "harness", a),
				account              = atlas_json_str(o, "account", a),
				source_path          = atlas_json_str(o, "source_path", a),
				filename             = atlas_json_str(o, "filename", a),
				digest               = atlas_json_str(o, "digest", a),
				bytes                = atlas_json_int(o, "bytes"),
				has_symlink_ancestor = atlas_json_bool(o, "has_symlink_ancestor"),
				can_archive          = atlas_json_bool(o, "can_archive"),
				read_only            = atlas_json_bool(o, "read_only"),
				linked_paths         = atlas_json_csv(o["linked_paths"], a),
			}
			append(&list, nf)
			append(all, nf)
		}
		return list[:]
	}
	harness_keys := [ATLAS_HARNESS_COUNT]string{"pi", "claude", "codex", "agy", "copilot"}
	if hs, hok := root["harnesses"].(json.Object); hok {
		for hk, hi in harness_keys {
			ho, ok := hs[hk].(json.Object)
			if !ok {
				inst.harnesses[hi].harness = hk
				inst.harnesses[hi].mode = "inherit"
				inst.harnesses[hi].mutating = atlas_op_in_flight(.Inst_Set_Mode, hk)
				continue
			}
			inst.harnesses[hi] = Atlas_Harness_Inst{
				harness           = hk,
				mode              = atlas_json_str(ho, "mode", a),
				override_path     = atlas_json_str(ho, "override_path", a),
				override_exists   = atlas_json_bool(ho, "override_exists"),
				override_text     = atlas_json_str(ho, "override_text", a),
				override_hash     = atlas_json_str(ho, "override_hash", a),
				effective_text    = atlas_json_str(ho, "effective_text", a),
				effective_bytes   = atlas_json_int(ho, "effective_bytes"),
				estimated_tokens  = atlas_json_int(ho, "estimated_tokens"),
				truncated         = atlas_json_bool(ho, "truncated"),
				hook_cap_warning  = atlas_json_bool(ho, "hook_cap_warning"),
				duplicate_warning = atlas_json_bool(ho, "duplicate_warning"),
				native_files      = parse_native_files(ho["native_files"], &inst.all_native_files, a),
				mutating          = atlas_op_in_flight(.Inst_Set_Mode, hk),
			}
			if inst.harnesses[hi].mode == "" do inst.harnesses[hi].mode = "inherit"
		}
	}
	atlas_page.instructions = inst
	atlas_load_set_err(&atlas_page.inst_load, "")
	app.redraw = true
}

atlas_subprof_refresh :: proc(force := false) {
	atlas_subprof_reset_confirm_clear()
	if r, ready := atlas_load_start(&atlas_page.subprof_load, core.Subagent_Profiles_Get{}, force); ready {
		atlas_subprof_apply(r)
	}
}

@(private = "file")
atlas_subprof_key :: proc(p: Atlas_Subagent_Profile, allocator := context.temp_allocator) -> string {
	if p.scope_kind == "project" && p.project_path != "" {
		return fmt.aprintf("project:%s:%s", p.project_path, p.role, allocator = allocator)
	}
	return strings.clone(p.role, allocator)
}

@(private = "file")
atlas_subprof_json_str_slice :: proc(v: json.Value, a: runtime.Allocator) -> []string {
	arr, ok := v.(json.Array)
	if !ok || len(arr) == 0 do return nil
	out := make([dynamic]string, 0, len(arr), a)
	for it in arr {
		if s, sok := it.(json.String); sok && s != "" {
			append(&out, strings.clone(s, a))
		}
	}
	return out[:]
}

@(private = "file")
atlas_subprof_json_shadows :: proc(v: json.Value, a: runtime.Allocator) -> []Atlas_Subagent_Shadow {
	arr, ok := v.(json.Array)
	if !ok || len(arr) == 0 do return nil
	out := make([dynamic]Atlas_Subagent_Shadow, 0, len(arr), a)
	for it in arr {
		so, sok := it.(json.Object)
		if !sok do continue
		append(&out, Atlas_Subagent_Shadow {
			harness        = atlas_json_str(so, "harness", a),
			account        = atlas_json_str(so, "account", a),
			source_path    = atlas_json_str(so, "source_path", a),
			scope_kind     = atlas_json_str(so, "scope_kind", a),
			pi_native_wins = atlas_json_bool(so, "pi_native_wins"),
			reason         = atlas_json_str(so, "reason", a),
		})
	}
	return out[:]
}

@(private = "file")
atlas_subprof_apply :: proc(r: core.Result) {
	if !r.ok {
		atlas_load_set_err(&atlas_page.subprof_load, r.error != "" ? r.error : "could not load subagent profiles")
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(&atlas_page.subprof_load, "background core reply did not finish")
		app.redraw = true
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if jerr != nil {
		atlas_load_set_err(&atlas_page.subprof_load, "could not parse subagent profiles")
		app.redraw = true
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		atlas_load_set_err(&atlas_page.subprof_load, "unexpected subagent profiles response")
		app.redraw = true
		return
	}
	a := atlas_subprof_reset_arena()
	sp := Atlas_Subagent_Profiles_Data {
		loaded       = true,
		agents_dir   = atlas_json_str(root, "agents_dir", a),
		profiles     = make([dynamic]Atlas_Subagent_Profile, 0, 8, a),
		custom_files = make([dynamic]Atlas_Subagent_Custom_File, 0, 4, a),
		templates    = make([dynamic]Atlas_Subagent_Template, 0, 8, a),
	}
	if arr, aok := root["profiles"].(json.Array); aok {
		for item in arr {
			po, pok := item.(json.Object)
			if !pok do continue
			role := atlas_json_str(po, "role", a)
			slug := atlas_json_str(po, "slug", a)
			if slug == "" do slug = role
			scope_kind := atlas_json_str(po, "scope_kind", a)
			if scope_kind == "" do scope_kind = "global"
			proj_path := atlas_json_str(po, "project_path", a)
			ro := atlas_json_bool(po, "read_only")
			mode := atlas_json_str(po, "mode", a)
			if mode == "" do mode = ro ? "read-only" : "writer"
			prof := Atlas_Subagent_Profile {
				role              = role,
				slug              = slug,
				is_builtin        = atlas_json_bool(po, "is_builtin"),
				scope_kind        = scope_kind,
				project_path      = proj_path,
				title             = atlas_json_str(po, "title", a),
				description       = atlas_json_str(po, "description", a),
				read_only         = ro,
				mode              = mode,
				model             = atlas_json_str(po, "model", a),
				thinking          = atlas_json_str(po, "thinking", a),
				cross_provider    = atlas_json_bool(po, "cross_provider"),
				tools             = atlas_subprof_json_str_slice(po["tools"], a),
				exclude_tools     = atlas_subprof_json_str_slice(po["exclude_tools"], a),
				skills            = atlas_subprof_json_str_slice(po["skills"], a),
				mcp_servers       = atlas_subprof_json_str_slice(po["mcp_servers"], a),
				harnesses         = atlas_subprof_json_str_slice(po["harnesses"], a),
				projects          = atlas_subprof_json_str_slice(po["projects"], a),
				async             = atlas_json_bool(po, "async"),
				timeout_ms        = atlas_json_int(po, "timeout_ms"),
				path              = atlas_json_str(po, "path", a),
				exists            = atlas_json_bool(po, "exists"),
				customized        = atlas_json_bool(po, "customized"),
				text              = atlas_json_str(po, "text", a),
				default_text      = atlas_json_str(po, "default_text", a),
				hash              = atlas_json_str(po, "hash", a),
				bytes             = atlas_json_int(po, "bytes"),
				lines             = atlas_json_int(po, "lines"),
				estimated_tokens  = atlas_json_int(po, "estimated_tokens"),
				shadowed_by       = atlas_subprof_json_shadows(po["shadowed_by"], a),
				matches_tab_scope = true,
			}
			pk := atlas_subprof_key(prof, context.temp_allocator)
			prof.mutating = atlas_op_in_flight(.Subprof_Reset, pk) || atlas_op_in_flight(.Subprof_Patch, pk) || atlas_op_in_flight(.Subprof_Delete, pk)
			append(&sp.profiles, prof)
		}
	}
	if carr, cok := root["custom_files"].(json.Array); cok {
		for item in carr {
			co, ok := item.(json.Object)
			if !ok do continue
			cpath := atlas_json_str(co, "path", a)
			cscope := atlas_json_str(co, "scope_kind", a)
			if cscope == "" do cscope = "global"
			cfmt := atlas_json_str(co, "format", a)
			if cfmt == "" do cfmt = "md"
			append(&sp.custom_files, Atlas_Subagent_Custom_File {
				harness             = atlas_json_str(co, "harness", a),
				name                = atlas_json_str(co, "name", a),
				path                = cpath,
				scope_kind          = cscope,
				project_path        = atlas_json_str(co, "project_path", a),
				account             = atlas_json_str(co, "account", a),
				format              = cfmt,
				can_archive         = atlas_json_bool(co, "can_archive"),
				already_in_deckhand = atlas_json_bool(co, "already_in_deckhand"),
				shadows             = atlas_subprof_json_shadows(co["shadows"], a),
				bytes               = atlas_json_int(co, "bytes"),
				lines               = atlas_json_int(co, "lines"),
				estimated_tokens    = atlas_json_int(co, "estimated_tokens"),
				mutating            = atlas_op_in_flight(.Subprof_Adopt, cpath),
				matches_tab_scope   = true,
			})
		}
	}
	if tarr, tok := root["templates"].(json.Array); tok {
		for item in tarr {
			to, ok := item.(json.Object)
			if !ok do continue
			append(&sp.templates, Atlas_Subagent_Template {
				id             = atlas_json_str(to, "id", a),
				title          = atlas_json_str(to, "title", a),
				description    = atlas_json_str(to, "description", a),
				mode           = atlas_json_str(to, "mode", a),
				thinking       = atlas_json_str(to, "thinking", a),
				cross_provider = atlas_json_bool(to, "cross_provider"),
				tools          = atlas_subprof_json_str_slice(to["tools"], a),
				skills         = atlas_subprof_json_str_slice(to["skills"], a),
				mcp_servers    = atlas_subprof_json_str_slice(to["mcp_servers"], a),
			})
		}
	}
	atlas_page.subagent_profiles = sp
	atlas_recompute_tab_scope_matches()
	atlas_load_set_err(&atlas_page.subprof_load, "")
	app.redraw = true
}

atlas_adoptions_refresh :: proc(force := false) {
	if r, ready := atlas_load_start(&atlas_page.adopt_load, core.Adoption_List{}, force); ready {
		atlas_adoptions_apply(r)
	}
}

@(private = "file")
atlas_adoptions_apply :: proc(r: core.Result) {
	if !r.ok {
		atlas_load_set_err(&atlas_page.adopt_load, r.error != "" ? r.error : "could not load adoptions")
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(&atlas_page.adopt_load, "background core reply did not finish")
		app.redraw = true
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if jerr != nil {
		atlas_load_set_err(&atlas_page.adopt_load, "could not parse adoptions")
		app.redraw = true
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		atlas_load_set_err(&atlas_page.adopt_load, "unexpected adoptions response")
		app.redraw = true
		return
	}
	arr, aok := root["adoptions"].(json.Array)
	if !aok {
		atlas_load_set_err(&atlas_page.adopt_load, "unexpected adoptions response")
		app.redraw = true
		return
	}
	a := atlas_adopt_reset_arena()
	atlas_page.adopt_loaded = true
	atlas_load_set_err(&atlas_page.adopt_load, "")
	for item in arr {
		o, ook := item.(json.Object)
		if !ook do continue
		append(&atlas_page.adoptions, Atlas_Adoption_Row{
			id          = atlas_json_str(o, "id", a),
			kind        = atlas_json_str(o, "kind", a),
			harness     = atlas_json_str(o, "harness", a),
			account     = atlas_json_str(o, "account", a),
			source_path = atlas_json_str(o, "source_path", a),
			dest_path   = atlas_json_str(o, "dest_path", a),
			archived    = atlas_json_bool(o, "archived"),
			restored    = atlas_json_bool(o, "restored"),
			ts          = atlas_json_i64(o, "ts"),
			restored_ts = atlas_json_i64(o, "restored_ts"),
		})
	}
	app.redraw = true
}

atlas_inst_adopt_preview :: proc(source_path, target: string) {
	if source_path == "" do return
	if atlas_page.inst_adopt_load.loading && atlas_page.inst_adopt_op == .Confirm do return
	tgt := target != "" ? target : "global"
	atlas_page.inst_adopt_op = .Preview
	atlas_load_str_set(&atlas_page.inst_adopt_req_source, source_path)
	atlas_load_str_set(&atlas_page.inst_adopt_req_target, "")
	r, ready, err := atlas_action_start(&atlas_page.inst_adopt_load, core.Instructions_Adopt{
		source_path     = source_path,
		target          = tgt,
		archive_source  = false,
		expected_digest = "",
	})
	if err != "" {
		atlas_inst_adopt_op_clear(abandon = false)
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_inst_adopt_op_clear(abandon = false)
		atlas_inst_adopt_preview_apply(r)
	}
}

@(private = "file")
atlas_inst_adopt_preview_apply :: proc(r: core.Result) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not preview adoption", err = true)
		return
	}
	if r.pending || r.data == "" {
		toast_show("Could not preview adoption — background core reply did not finish", err = true)
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if jerr != nil {
		toast_show("Could not parse adoption preview", err = true)
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		toast_show("Could not parse adoption preview", err = true)
		return
	}
	atlas_inst_adopt_clear()
	can_arch := atlas_json_bool(root, "can_archive")
	atlas_page.inst_adopt = {
		active               = true,
		source_path          = strings.clone(atlas_json_str(root, "source_path", context.temp_allocator)),
		dest_path            = strings.clone(atlas_json_str(root, "dest_path", context.temp_allocator)),
		target               = strings.clone(atlas_json_str(root, "target", context.temp_allocator)),
		harness              = strings.clone(atlas_json_str(root, "harness", context.temp_allocator)),
		account              = strings.clone(atlas_json_str(root, "account", context.temp_allocator)),
		digest               = strings.clone(atlas_json_str(root, "digest", context.temp_allocator)),
		bytes                = atlas_json_int(root, "bytes"),
		conflict             = atlas_json_bool(root, "conflict"),
		has_symlink_ancestor = atlas_json_bool(root, "has_symlink_ancestor"),
		can_archive          = can_arch,
		archive_source       = can_arch,
	}
	app.redraw = true
}

atlas_inst_adopt_confirm :: proc() {
	if !atlas_page.inst_adopt.active || atlas_page.inst_adopt_load.loading do return
	ia := atlas_page.inst_adopt
	mode_arg := ""
	if ia.target != "global" {
		cur_mode := "inherit"
		for hh in atlas_page.instructions.harnesses {
			if hh.harness == ia.target && hh.mode != "" {
				cur_mode = hh.mode
				break
			}
		}
		if cur_mode == "inherit" {
			mode_arg = "append"
		}
	}
	arch := ia.can_archive && ia.archive_source
	target := strings.clone(ia.target, context.temp_allocator)
	atlas_page.inst_adopt_op = .Confirm
	atlas_load_str_set(&atlas_page.inst_adopt_req_source, "")
	atlas_load_str_set(&atlas_page.inst_adopt_req_target, target)
	r, ready, err := atlas_action_start(&atlas_page.inst_adopt_load, core.Instructions_Adopt{
		source_path      = ia.source_path,
		target           = ia.target,
		mode             = mode_arg,
		archive_source   = arch,
		cleanup_symlinks = arch,
		expected_digest  = ia.digest,
	})
	if err != "" {
		atlas_inst_adopt_op_clear(abandon = false)
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_inst_adopt_op_clear(abandon = false)
		atlas_inst_adopt_confirm_apply(r, target)
	}
}

@(private = "file")
atlas_inst_adopt_confirm_apply :: proc(r: core.Result, target: string) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not adopt instructions", err = true)
		return
	}
	if r.pending {
		toast_show("Could not adopt instructions — background core reply did not finish", err = true)
		return
	}
	toast_show(fmt.tprintf("Adopted instructions into %s", target))
	atlas_inst_adopt_clear()
	atlas_load_mark_mutated(&atlas_page.inst_load)
	atlas_load_mark_mutated(&atlas_page.adopt_load)
	atlas_refresh_all()
}

@(private = "file")
atlas_inst_adopt_poll :: proc() -> bool {
	status, r := atlas_action_poll(&atlas_page.inst_adopt_load)
	if status == .Idle || status == .Pending do return false
	op := atlas_page.inst_adopt_op
	target := strings.clone(atlas_page.inst_adopt_req_target, context.temp_allocator)
	atlas_page.inst_adopt_op = .None
	atlas_load_str_set(&atlas_page.inst_adopt_req_source, "")
	atlas_load_str_set(&atlas_page.inst_adopt_req_target, "")
	switch status {
	case .Done:
		switch op {
		case .Preview: atlas_inst_adopt_preview_apply(r)
		case .Confirm: atlas_inst_adopt_confirm_apply(r, target)
		case .None:
		}
	case .Lost:
		toast_show(LOST_NOTE, err = true)
	case .Timed_Out:
		toast_show("Timed out waiting for Deckhand's background core", err = true)
	case .Idle, .Pending:
	}
	return true
}

atlas_skill_adopt_preview :: proc(source_path: string, target_name := "") {
	if source_path == "" do return
	if atlas_page.skill_adopt_load.loading && (atlas_page.skill_adopt_op == .Single_Confirm || atlas_page.skill_adopt_op == .Bulk_Confirm) do return
	atlas_page.skill_adopt_op = .Single_Preview
	atlas_load_str_set(&atlas_page.skill_adopt_req_source, source_path)
	atlas_load_str_set(&atlas_page.skill_adopt_req_slug, "")
	atlas_page.skill_adopt_req_count = 0
	r, ready, err := atlas_action_start(&atlas_page.skill_adopt_load, core.Skill_Adopt{
		source_path     = source_path,
		name            = target_name,
		archive_source  = false,
		expected_digest = "",
	})
	if err != "" {
		atlas_skill_adopt_op_clear(abandon = false)
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_skill_adopt_op_clear(abandon = false)
		atlas_skill_adopt_preview_apply(r)
	}
}

@(private = "file")
atlas_skill_adopt_preview_apply :: proc(r: core.Result) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not preview skill adoption", err = true)
		return
	}
	if r.pending || r.data == "" {
		toast_show("Could not preview skill adoption — background core reply did not finish", err = true)
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if jerr != nil {
		toast_show("Could not parse skill adoption preview", err = true)
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		toast_show("Could not parse skill adoption preview", err = true)
		return
	}
	prev_projects := ""
	new_src := atlas_json_str(root, "source_path", context.temp_allocator)
	if atlas_page.skill_adopt.active && atlas_page.skill_adopt.source_path == new_src && atlas_page.skill_adopt.projects != "" {
		prev_projects = strings.clone(atlas_page.skill_adopt.projects, context.temp_allocator)
	}
	atlas_skill_adopt_clear()
	atlas_skills_adopt_all_clear()
	can_arch := atlas_json_bool(root, "can_archive")
	atlas_page.skill_adopt = {
		active               = true,
		source_path          = strings.clone(new_src),
		slug                 = strings.clone(atlas_json_str(root, "slug", context.temp_allocator)),
		description          = strings.clone(atlas_json_str(root, "description", context.temp_allocator)),
		harness              = strings.clone(atlas_json_str(root, "harness", context.temp_allocator)),
		account              = strings.clone(atlas_json_str(root, "account", context.temp_allocator)),
		digest               = strings.clone(atlas_json_str(root, "digest", context.temp_allocator)),
		asset_files          = strings.clone(atlas_json_csv(root["asset_files"], context.temp_allocator)),
		projects             = prev_projects != "" ? strings.clone(prev_projects) : "",
		file_count           = atlas_json_int(root, "file_count"),
		conflict             = atlas_json_bool(root, "conflict"),
		has_symlink_ancestor = atlas_json_bool(root, "has_symlink_ancestor"),
		can_archive          = can_arch,
		archive_source       = can_arch,
	}
	app.redraw = true
}

atlas_skill_adopt_confirm :: proc() {
	if !atlas_page.skill_adopt.active || atlas_page.skill_adopt_load.loading do return
	sa := atlas_page.skill_adopt
	arch := sa.can_archive && sa.archive_source
	slug := strings.clone(sa.slug, context.temp_allocator)
	atlas_page.skill_adopt_op = .Single_Confirm
	if state.focus_widget == "atlas_skill_proj_filter" {
		ui_do(core.Set_Focus{""})
	}
	atlas_load_str_set(&atlas_page.skill_adopt_req_source, "")
	atlas_load_str_set(&atlas_page.skill_adopt_req_slug, slug)
	atlas_page.skill_adopt_req_count = 0
	r, ready, err := atlas_action_start(&atlas_page.skill_adopt_load, core.Skill_Adopt{
		source_path      = sa.source_path,
		name             = sa.slug,
		projects         = sa.projects,
		archive_source   = arch,
		cleanup_symlinks = arch,
		expected_digest  = sa.digest,
	})
	if err != "" {
		atlas_skill_adopt_op_clear(abandon = false)
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_skill_adopt_op_clear(abandon = false)
		atlas_skill_adopt_confirm_apply(r, slug)
	}
}

@(private = "file")
atlas_skill_adopt_confirm_apply :: proc(r: core.Result, slug: string) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not adopt skill", err = true)
		return
	}
	if r.pending {
		toast_show("Could not adopt skill — background core reply did not finish", err = true)
		return
	}
	toast_show(fmt.tprintf("Adopted skill %s into Deckhand", slug))
	atlas_skill_adopt_clear()
	atlas_skills_adopt_all_clear()
	atlas_load_mark_mutated(&atlas_page.skills_load)
	atlas_load_mark_mutated(&atlas_page.adopt_load)
	atlas_refresh_all()
}

atlas_skills_adopt_all_preview :: proc() {
	if atlas_page.skill_adopt_load.loading {
		if atlas_page.skill_adopt_op == .Bulk_Preview || atlas_page.skill_adopt_op == .Single_Confirm || atlas_page.skill_adopt_op == .Bulk_Confirm {
			return
		}
	}
	atlas_page.skill_adopt_op = .Bulk_Preview
	atlas_load_str_set(&atlas_page.skill_adopt_req_source, "")
	atlas_load_str_set(&atlas_page.skill_adopt_req_slug, "")
	atlas_page.skill_adopt_req_count = 0
	r, ready, err := atlas_action_start(&atlas_page.skill_adopt_load, core.Skills_Adopt_All{
		archive_source   = false,
		cleanup_symlinks = false,
		expected_digest  = "",
	})
	if err != "" {
		atlas_skill_adopt_op_clear(abandon = false)
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_skill_adopt_op_clear(abandon = false)
		atlas_skills_adopt_all_preview_apply(r)
	}
}

@(private = "file")
atlas_skills_adopt_all_preview_apply :: proc(r: core.Result) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not preview bulk skill adoption", err = true)
		return
	}
	if r.pending || r.data == "" {
		toast_show("Could not preview bulk skill adoption — background core reply did not finish", err = true)
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 8)
	if jerr != nil {
		toast_show("Could not parse bulk adoption preview", err = true)
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		toast_show("Could not parse bulk adoption preview", err = true)
		return
	}
	cnt := atlas_json_int(root, "count")
	if cnt <= 0 {
		toast_show("No adoptable native skills found")
		return
	}
	skipped_cnt := 0
	if sk_arr, sok := root["skipped"].(json.Array); sok {
		skipped_cnt = len(sk_arr)
	}
	atlas_skills_adopt_all_clear()
	atlas_skill_adopt_clear()
	atlas_page.skills_adopt_all = {
		active         = true,
		count          = cnt,
		skipped_count  = skipped_cnt,
		digest         = strings.clone(atlas_json_str(root, "digest", context.temp_allocator)),
		archive_source = true,
	}
	app.redraw = true
}

atlas_skills_adopt_all_confirm :: proc() {
	if !atlas_page.skills_adopt_all.active || atlas_page.skill_adopt_load.loading do return
	ba := atlas_page.skills_adopt_all
	expected_count := ba.count
	atlas_page.skill_adopt_op = .Bulk_Confirm
	atlas_load_str_set(&atlas_page.skill_adopt_req_source, "")
	atlas_load_str_set(&atlas_page.skill_adopt_req_slug, "")
	atlas_page.skill_adopt_req_count = expected_count
	r, ready, err := atlas_action_start(&atlas_page.skill_adopt_load, core.Skills_Adopt_All{
		archive_source   = ba.archive_source,
		cleanup_symlinks = ba.archive_source,
		expected_digest  = ba.digest,
	})
	if err != "" {
		atlas_skill_adopt_op_clear(abandon = false)
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_skill_adopt_op_clear(abandon = false)
		atlas_skills_adopt_all_confirm_apply(r, expected_count)
	}
}

@(private = "file")
atlas_skills_adopt_all_confirm_apply :: proc(r: core.Result, expected_count: int) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not bulk adopt skills", err = true)
		return
	}
	if r.pending {
		toast_show("Could not bulk adopt skills — background core reply did not finish", err = true)
		return
	}
	adopted_n := expected_count
	failed_n := 0
	if r.data != "" {
		if v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 8); jerr == nil {
			if root, rok := v.(json.Object); rok {
				adopted_n = atlas_json_int(root, "adopted_count")
				if fa, fok := root["failed"].(json.Array); fok {
					failed_n = len(fa)
				}
			}
		}
	}
	if failed_n > 0 {
		if adopted_n > 0 {
			toast_show(fmt.tprintf("Adopted %d native skill(s), %d failed", adopted_n, failed_n), err = true)
		} else {
			toast_show(fmt.tprintf("Failed to adopt %d native skill(s)", failed_n), err = true)
		}
	} else {
		toast_show(fmt.tprintf("Adopted %d native skill(s) into Deckhand", adopted_n))
	}
	atlas_skills_adopt_all_clear()
	atlas_load_mark_mutated(&atlas_page.skills_load)
	atlas_load_mark_mutated(&atlas_page.adopt_load)
	atlas_refresh_all()
}

@(private = "file")
atlas_skill_adopt_poll :: proc() -> bool {
	status, r := atlas_action_poll(&atlas_page.skill_adopt_load)
	if status == .Idle || status == .Pending do return false
	op := atlas_page.skill_adopt_op
	slug := strings.clone(atlas_page.skill_adopt_req_slug, context.temp_allocator)
	expected_count := atlas_page.skill_adopt_req_count
	atlas_page.skill_adopt_op = .None
	atlas_load_str_set(&atlas_page.skill_adopt_req_source, "")
	atlas_load_str_set(&atlas_page.skill_adopt_req_slug, "")
	atlas_page.skill_adopt_req_count = 0
	switch status {
	case .Done:
		switch op {
		case .Single_Preview: atlas_skill_adopt_preview_apply(r)
		case .Single_Confirm: atlas_skill_adopt_confirm_apply(r, slug)
		case .Bulk_Preview:   atlas_skills_adopt_all_preview_apply(r)
		case .Bulk_Confirm:   atlas_skills_adopt_all_confirm_apply(r, expected_count)
		case .None:
		}
	case .Lost:
		toast_show(LOST_NOTE, err = true)
	case .Timed_Out:
		toast_show("Timed out waiting for Deckhand's background core", err = true)
	case .Idle, .Pending:
	}
	return true
}

atlas_skills_trust_all_run :: proc() {
	if atlas_page.skills_trust_all_load.loading do return
	r, ready, err := atlas_action_start(&atlas_page.skills_trust_all_load, core.Skills_Trust_All{})
	if err != "" {
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_skills_trust_all_apply(r)
	}
}

@(private = "file")
atlas_skills_trust_all_apply :: proc(r: core.Result) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not sync skill files", err = true)
		return
	}
	if r.pending {
		toast_show("Could not sync skill files — background core reply did not finish", err = true)
		return
	}
	trusted_n := 0
	failed_n := 0
	parsed := false
	if r.data != "" {
		if v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 8); jerr == nil {
			if root, rok := v.(json.Object); rok {
				trusted_n = atlas_json_int(root, "trusted_count")
				if fa, fok := root["failed"].(json.Array); fok {
					failed_n = len(fa)
				}
				parsed = true
			}
		}
	}
	if failed_n > 0 {
		if trusted_n > 0 {
			toast_show(fmt.tprintf("Synced %d skill(s), %d failed", trusted_n, failed_n), err = true)
		} else {
			toast_show(fmt.tprintf("Failed to sync %d skill(s)", failed_n), err = true)
		}
	} else if parsed && trusted_n == 0 {
		toast_show("All skill files are already synced")
	} else if parsed {
		toast_show(fmt.tprintf("Synced updated files for %d skill(s)", trusted_n))
	} else {
		toast_show("Synced updated skill files")
	}
	atlas_load_mark_mutated(&atlas_page.skills_load)
	atlas_skills_refresh()
}

@(private = "file")
atlas_skills_trust_all_poll :: proc() -> bool {
	status, r := atlas_action_poll(&atlas_page.skills_trust_all_load)
	if status == .Idle || status == .Pending do return false
	switch status {
	case .Done:
		atlas_skills_trust_all_apply(r)
	case .Lost:
		toast_show(LOST_NOTE, err = true)
	case .Timed_Out:
		toast_show("Timed out waiting for Deckhand's background core", err = true)
	case .Idle, .Pending:
	}
	return true
}

@(private = "file")
atlas_adoption_restore_start :: proc(id, source_path, dest_path: string, remove_copy, force_overwrite, from_confirm: bool) {
	if id == "" || atlas_page.adopt_restore_load.loading do return
	id_t := strings.clone(id, context.temp_allocator)
	src_t := strings.clone(source_path, context.temp_allocator)
	dst_t := strings.clone(dest_path, context.temp_allocator)
	atlas_load_str_set(&atlas_page.adopt_restore_req.id, id_t)
	atlas_load_str_set(&atlas_page.adopt_restore_req.source_path, src_t)
	atlas_load_str_set(&atlas_page.adopt_restore_req.dest_path, dst_t)
	atlas_page.adopt_restore_req.remove_deckhand_copy = remove_copy
	atlas_page.adopt_restore_req.force_overwrite = force_overwrite
	atlas_page.adopt_restore_req.from_confirm = from_confirm
	r, ready, err := atlas_action_start(&atlas_page.adopt_restore_load, core.Adoption_Restore{
		id                   = id_t,
		remove_deckhand_copy = remove_copy,
		force_overwrite      = force_overwrite,
	})
	if err != "" {
		atlas_adopt_restore_op_clear(abandon = false)
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_adopt_restore_op_clear(abandon = false)
		atlas_adoption_restore_apply(r, id_t, src_t, dst_t, remove_copy, force_overwrite, from_confirm)
	}
}

@(private = "file")
atlas_adoption_restore_apply :: proc(r: core.Result, id, source_path, dest_path: string, remove_copy, force_overwrite, from_confirm: bool) {
	if r.ok {
		if r.pending {
			toast_show("Could not restore adopted item — background core reply did not finish", err = true)
			return
		}
		base := filepath.base(source_path)
		msg := remove_copy ? fmt.tprintf("Restored %s and removed Deckhand copy", base) : (dest_path == "" ? fmt.tprintf("Restored %s", base) : fmt.tprintf("Restored original %s", base))
		if from_confirm do atlas_adopt_confirm_clear()
		toast_show(msg)
		atlas_load_mark_mutated(&atlas_page.adopt_load)
		atlas_load_mark_mutated(&atlas_page.inst_load)
		atlas_load_mark_mutated(&atlas_page.skills_load)
		atlas_refresh_all()
	} else if !force_overwrite && strings.contains(r.error, "already exists at source_path") {
		if from_confirm && atlas_page.adopt_confirm.active && atlas_page.adopt_confirm.id == id {
			atlas_page.adopt_confirm.force_overwrite = true
		} else {
			atlas_adopt_confirm_set(id, source_path, dest_path, remove_copy = remove_copy, force_overwrite = true)
		}
		app.redraw = true
	} else {
		toast_show(r.error != "" ? r.error : "Could not restore adopted item", err = true)
	}
}

@(private = "file")
atlas_adopt_restore_poll :: proc() -> bool {
	status, r := atlas_action_poll(&atlas_page.adopt_restore_load)
	if status == .Idle || status == .Pending do return false
	id := strings.clone(atlas_page.adopt_restore_req.id, context.temp_allocator)
	src := strings.clone(atlas_page.adopt_restore_req.source_path, context.temp_allocator)
	dst := strings.clone(atlas_page.adopt_restore_req.dest_path, context.temp_allocator)
	rm := atlas_page.adopt_restore_req.remove_deckhand_copy
	force_ow := atlas_page.adopt_restore_req.force_overwrite
	from_conf := atlas_page.adopt_restore_req.from_confirm
	atlas_load_str_set(&atlas_page.adopt_restore_req.id, "")
	atlas_load_str_set(&atlas_page.adopt_restore_req.source_path, "")
	atlas_load_str_set(&atlas_page.adopt_restore_req.dest_path, "")
	atlas_page.adopt_restore_req.remove_deckhand_copy = false
	atlas_page.adopt_restore_req.force_overwrite = false
	atlas_page.adopt_restore_req.from_confirm = false
	switch status {
	case .Done:
		atlas_adoption_restore_apply(r, id, src, dst, rm, force_ow, from_conf)
	case .Lost:
		toast_show(LOST_NOTE, err = true)
	case .Timed_Out:
		toast_show("Timed out waiting for Deckhand's background core", err = true)
	case .Idle, .Pending:
	}
	return true
}

atlas_inst_edit_target :: proc(target, existing_path, label: string, exists: bool) {
	if exists && existing_path != "" {
		atlas_open_file_path(existing_path, label)
		return
	}
	if atlas_op_in_flight(.Inst_Edit_Refresh, target) || atlas_op_in_flight(.Inst_Edit_Create, target) do return
	// Re-check disk via a fresh Instructions_Get AND os.exists(path) before creating
	// a missing file so an externally-created file is never truncated to empty.
	_ = atlas_op_start(.Inst_Edit_Refresh, core.Instructions_Get{}, key = target, arg1 = label)
}

@(private = "file")
atlas_inst_edit_refresh_apply :: proc(r: core.Result, target, label: string) {
	atlas_instructions_apply(r)
	if atlas_page.inst_load.err != "" || !atlas_page.instructions.loaded {
		toast_show(fmt.tprintf("Could not check %s — click Refresh and try again", label), err = true)
		return
	}
	path := ""
	now_exists := false
	if target == "global" {
		path = atlas_page.instructions.global_path
		now_exists = atlas_page.instructions.global_exists
	} else {
		for h in atlas_page.instructions.harnesses {
			if h.harness == target {
				path = h.override_path
				now_exists = h.override_exists
				break
			}
		}
	}
	if path != "" && os.exists(path) {
		now_exists = true
	}
	if now_exists {
		if path != "" do atlas_open_file_path(path, label)
		return
	}
	_ = atlas_op_start(.Inst_Edit_Create, core.Instructions_Set{target = target, text = ""}, key = target, arg1 = label, arg2 = path)
}

@(private = "file")
atlas_inst_edit_create_apply :: proc(r: core.Result, target, label, existing_path: string) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : fmt.tprintf("Could not create %s", label), err = true)
		return
	}
	if r.pending {
		toast_show(fmt.tprintf("Could not create %s — background core reply did not finish", label), err = true)
		return
	}
	path := existing_path
	if path == "" && r.data != "" {
		path = core.json_path(r.data, "path")
	}
	if target == "global" {
		atlas_page.instructions.global_exists = true
	} else {
		for &h in atlas_page.instructions.harnesses {
			if h.harness == target {
				h.override_exists = true
				break
			}
		}
	}
	atlas_load_mark_mutated(&atlas_page.inst_load)
	atlas_instructions_refresh()
	if path != "" {
		atlas_open_file_path(path, label)
	}
}

atlas_subprof_edit_role :: proc(role, existing_path, label: string, exists: bool) {
	if exists && existing_path != "" {
		atlas_open_file_path(existing_path, label)
		return
	}
	if atlas_op_in_flight(.Subprof_Edit_Refresh, role) || atlas_op_in_flight(.Subprof_Edit_Create, role) do return
	// Re-check disk via a fresh Subagent_Profiles_Get AND os.exists(path) before seeding
	// a missing file so an externally-created file is never clobbered.
	_ = atlas_op_start(.Subprof_Edit_Refresh, core.Subagent_Profiles_Get{}, key = role, arg1 = label)
}

@(private = "file")
atlas_subprof_edit_refresh_apply :: proc(r: core.Result, role, label: string) {
	atlas_subprof_apply(r)
	if atlas_page.subprof_load.err != "" || !atlas_page.subagent_profiles.loaded {
		toast_show(fmt.tprintf("Could not check %s — click Refresh and try again", label), err = true)
		return
	}
	path := ""
	def_text := ""
	now_exists := false
	for p in atlas_page.subagent_profiles.profiles {
		if p.role == role && p.scope_kind != "project" {
			path = p.path
			def_text = p.default_text
			now_exists = p.exists
			break
		}
	}
	if path != "" && os.exists(path) {
		now_exists = true
	}
	if now_exists {
		if path != "" do atlas_open_file_path(path, label)
		return
	}
	_ = atlas_op_start(.Subprof_Edit_Create, core.Subagent_Profile_Set{role = role, text = def_text}, key = role, arg1 = label, arg2 = path)
}

@(private = "file")
atlas_subprof_edit_create_apply :: proc(r: core.Result, role, label, existing_path: string) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : fmt.tprintf("Could not create %s", label), err = true)
		return
	}
	if r.pending {
		toast_show(fmt.tprintf("Could not create %s — background core reply did not finish", label), err = true)
		return
	}
	path := existing_path
	if path == "" && r.data != "" {
		path = core.json_path(r.data, "path")
	}
	for &p in atlas_page.subagent_profiles.profiles {
		if p.role == role && p.scope_kind != "project" {
			p.exists = true
			break
		}
	}
	atlas_load_mark_mutated(&atlas_page.subprof_load)
	atlas_subprof_refresh()
	if path != "" {
		atlas_open_file_path(path, label)
	}
}

@(private = "file")
atlas_subprof_reset_apply :: proc(r: core.Result, key: string) {
	atlas_op_set_mutating(.Subprof_Reset, key, 0, "", false)
	atlas_subprof_reset_confirm_clear()
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not reset subagent profile", err = true)
		atlas_load_mark_mutated(&atlas_page.subprof_load)
		atlas_subprof_refresh()
		app.redraw = true
		return
	}
	if r.pending {
		toast_show("Could not reset subagent profile — background core reply did not finish", err = true)
		atlas_load_mark_mutated(&atlas_page.subprof_load)
		atlas_subprof_refresh()
		app.redraw = true
		return
	}
	toast_show("Reset subagent profile to built-in default")
	atlas_load_mark_mutated(&atlas_page.subprof_load)
	atlas_subprof_refresh()
}

atlas_subprof_patch_from_menu :: proc(cmd: core.Subagent_Profile_Set) {
	pk := cmd.scope == "project" && cmd.project_cwd != "" ? fmt.tprintf("project:%s:%s", cmd.project_cwd, cmd.role) : cmd.role
	if atlas_op_in_flight(.Subprof_Patch, pk) do return
	atlas_op_set_mutating(.Subprof_Patch, pk, 0, "", true)
	_ = atlas_op_start(.Subprof_Patch, cmd, key = pk)
}

@(private = "file")
atlas_subprof_patch_apply :: proc(r: core.Result, key: string) {
	atlas_op_set_mutating(.Subprof_Patch, key, 0, "", false)
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not update subagent profile", err = true)
	} else if r.pending {
		toast_show("Could not update subagent profile — background core reply did not finish", err = true)
	}
	atlas_load_mark_mutated(&atlas_page.subprof_load)
	atlas_subprof_refresh()
}

atlas_subprof_new_submit :: proc() {
	if atlas_op_in_flight(.Subprof_Create) do return
	atlas_subprof_new_err_clear()
	slug := strings.to_lower(strings.trim_space(tf_text(&atlas_page.subprof_new_slug_field)), context.temp_allocator)
	if slug == "" {
		atlas_subprof_new_err_set("Enter a subagent slug (e.g. security-auditor).")
		app.redraw = true
		return
	}
	tpl_id := "blank"
	if atlas_page.subprof_new_tpl_idx >= 0 && atlas_page.subprof_new_tpl_idx < len(atlas_page.subagent_profiles.templates) {
		tpl_id = atlas_page.subagent_profiles.templates[atlas_page.subprof_new_tpl_idx].id
	}
	scope_s := "global"
	proj_cwd := ""
	if atlas_page.subprof_new_scope_project {
		focused := atlas_focused_project_root(context.temp_allocator)
		if focused == "" {
			atlas_subprof_new_err_set("No focused local project — focus a project tab or choose Global scope.")
			app.redraw = true
			return
		}
		scope_s = "project"
		proj_cwd = focused
	}
	_ = atlas_op_start(.Subprof_Create, core.Subagent_Profile_Create{
		slug        = slug,
		template    = tpl_id,
		scope       = scope_s,
		project_cwd = proj_cwd,
	}, key = slug)
}

@(private = "file")
atlas_subprof_create_apply :: proc(r: core.Result, slug: string) {
	if !r.ok {
		msg := r.error != "" ? r.error : fmt.tprintf("Could not create %s", slug)
		atlas_subprof_new_err_set(msg)
		toast_show(msg, err = true)
		return
	}
	if r.pending {
		msg := "Could not create subagent profile — background core reply did not finish"
		atlas_subprof_new_err_set(msg)
		toast_show(msg, err = true)
		return
	}
	atlas_subprof_new_err_clear()
	atlas_page.subprof_new_open = false
	tf_set(&atlas_page.subprof_new_slug_field, "")
	if state.focus_widget == "atlas_subprof_slug" do ui_do(core.Set_Focus{""})
	toast_show(fmt.tprintf("Created subagent %s.md", slug))
	atlas_load_mark_mutated(&atlas_page.subprof_load)
	atlas_subprof_refresh()
}

atlas_subprof_clone_submit :: proc() {
	idx := atlas_subprof_find_by_key(atlas_page.subprof_clone_key)
	if idx < 0 {
		atlas_subprof_clone_clear()
		if state.focus_widget == "atlas_subprof_clone_slug" do ui_do(core.Set_Focus{""})
		return
	}
	if atlas_op_in_flight(.Subprof_Clone) do return
	p := atlas_page.subagent_profiles.profiles[idx]
	target := strings.to_lower(strings.trim_space(tf_text(&atlas_page.subprof_clone_slug_field)), context.temp_allocator)
	if target == "" {
		toast_show("Enter a target slug for the cloned subagent", err = true)
		return
	}
	_ = atlas_op_start(.Subprof_Clone, core.Subagent_Profile_Clone{
		source_role        = p.role,
		target_slug        = target,
		scope              = p.scope_kind,
		project_cwd        = p.project_path,
		source_scope       = p.scope_kind,
		source_project_cwd = p.project_path,
	}, key = target)
}

@(private = "file")
atlas_subprof_clone_apply :: proc(r: core.Result, target: string) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : fmt.tprintf("Could not clone to %s", target), err = true)
		return
	}
	if r.pending {
		toast_show("Could not clone subagent profile — background core reply did not finish", err = true)
		return
	}
	atlas_subprof_clone_clear()
	tf_set(&atlas_page.subprof_clone_slug_field, "")
	if state.focus_widget == "atlas_subprof_clone_slug" do ui_do(core.Set_Focus{""})
	toast_show(fmt.tprintf("Cloned subagent to %s.md", target))
	atlas_load_mark_mutated(&atlas_page.subprof_load)
	atlas_subprof_refresh()
}

@(private = "file")
atlas_subprof_delete_apply :: proc(r: core.Result, key: string) {
	atlas_op_set_mutating(.Subprof_Delete, key, 0, "", false)
	atlas_subprof_reset_confirm_clear()
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not delete subagent profile", err = true)
	} else if r.pending {
		toast_show("Could not delete subagent profile — background core reply did not finish", err = true)
	} else {
		toast_show("Deleted subagent profile (undoable in Change Log)")
	}
	atlas_load_mark_mutated(&atlas_page.subprof_load)
	atlas_subprof_refresh()
}

atlas_subprof_meta_save :: proc() {
	idx := atlas_subprof_find_by_key(atlas_page.subprof_meta_key)
	if idx < 0 {
		atlas_subprof_meta_clear()
		if state.focus_widget == "atlas_subprof_meta_input" do ui_do(core.Set_Focus{""})
		return
	}
	p := atlas_page.subagent_profiles.profiles[idx]
	pk := atlas_subprof_key(p, context.temp_allocator)
	if atlas_op_in_flight(.Subprof_Patch, pk) do return

	raw := strings.trim_space(tf_text(&atlas_page.subprof_meta_field))
	mcps := make([dynamic]string, 0, 4, context.temp_allocator)
	if raw != "" {
		for part in strings.split(raw, ",", context.temp_allocator) {
			t := strings.trim_space(part)
			if t != "" do append(&mcps, t)
		}
	}
	atlas_subprof_meta_clear()
	if state.focus_widget == "atlas_subprof_meta_input" do ui_do(core.Set_Focus{""})
	atlas_op_set_mutating(.Subprof_Patch, pk, 0, "", true)
	_ = atlas_op_start(.Subprof_Patch, core.Subagent_Profile_Set{
		role        = p.role,
		scope       = p.scope_kind,
		project_cwd = p.project_path,
		mcp_servers = mcps[:],
	}, key = pk)
}

@(private = "file")
atlas_subprof_adopt_apply :: proc(r: core.Result, src_path: string) {
	atlas_op_set_mutating(.Subprof_Adopt, src_path, 0, "", false)
	if atlas_page.subprof_adopt_source == src_path {
		atlas_subprof_adopt_clear()
	}
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not adopt native subagent", err = true)
	} else if r.pending {
		toast_show("Could not adopt native subagent — background core reply did not finish", err = true)
	} else {
		toast_show("Adopted native subagent into Deckhand")
	}
	atlas_load_mark_mutated(&atlas_page.subprof_load)
	atlas_subprof_refresh()
	atlas_load_mark_mutated(&atlas_page.adopt_load)
	atlas_adoptions_refresh()
}

@(private = "file")
atlas_subprof_adopt_all_apply :: proc(r: core.Result) {
	atlas_page.subprof_adopt_all_open = false
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not adopt native subagents", err = true)
	} else if r.pending {
		toast_show("Could not adopt native subagents — background core reply did not finish", err = true)
	} else {
		toast_show("Adopted global native subagents into Deckhand")
	}
	atlas_load_mark_mutated(&atlas_page.subprof_load)
	atlas_subprof_refresh()
	atlas_load_mark_mutated(&atlas_page.adopt_load)
	atlas_adoptions_refresh()
}

@(private = "file")
atlas_focused_project_root :: proc(allocator := context.temp_allocator) -> string {
	if atlas_page.tab_scope_filter.active && atlas_page.tab_scope_filter.project_root != "" {
		return strings.clone(atlas_page.tab_scope_filter.project_root, allocator)
	}
	cwd := core.settings_project_cwd()
	if cwd == "" {
		if cs := core.cur_view(); cs != nil do cwd = cs.cwd
	}
	if cwd == "" && state.selected_project != 0 {
		if p := core.find_project(state.selected_project); p != nil && p.machine == 0 && p.group == .Projects && !p.temp && p.cwd != "" {
			cwd = p.cwd
		}
	}
	if cwd == "" do return ""
	return core.scope_canonical_project(cwd, allocator)
}

@(private = "file")
atlas_skill_has_harness :: proc(scope_harnesses, h: string) -> bool {
	s := strings.trim_space(scope_harnesses)
	if s == "" do return false
	for tok in strings.split_iterator(&s, ",") {
		if strings.trim_space(tok) == h do return true
	}
	return false
}

@(private = "file")
atlas_skill_scope_start :: proc(cmd: core.Skill_Set_Scope, name, label, err_fallback: string, from_picker := false) {
	if atlas_page.skill_scope_load.loading do return
	name_t := strings.clone(name, context.temp_allocator)
	lbl_t := strings.clone(label, context.temp_allocator)
	err_t := strings.clone(err_fallback, context.temp_allocator)
	atlas_load_str_set(&atlas_page.skill_scope_req.name, name_t)
	atlas_load_str_set(&atlas_page.skill_scope_req.label, lbl_t)
	atlas_load_str_set(&atlas_page.skill_scope_req.err_fallback, err_t)
	atlas_page.skill_scope_req.from_picker = from_picker
	r, ready, err := atlas_action_start(&atlas_page.skill_scope_load, cmd)
	if err != "" {
		if from_picker && atlas_page.skill_picker.mode == .Deckhand_Skill && atlas_page.skill_picker.skill_name == name_t {
			atlas_page.skill_picker.applying = false
		}
		atlas_skill_scope_op_clear(abandon = false)
		toast_show(err, err = true)
		return
	}
	if ready {
		atlas_skill_scope_op_clear(abandon = false)
		atlas_skill_scope_apply(r, name_t, lbl_t, err_t, from_picker)
	}
}

@(private = "file")
atlas_skill_scope_apply :: proc(r: core.Result, name, label, err_fallback: string, from_picker := false) {
	picker_match := from_picker && atlas_page.skill_picker.mode == .Deckhand_Skill && atlas_page.skill_picker.skill_name == name
	if !r.ok {
		if picker_match {
			atlas_page.skill_picker.applying = false
		}
		toast_show(r.error != "" ? r.error : err_fallback, err = true)
	} else if r.pending {
		if picker_match {
			atlas_page.skill_picker.applying = false
		}
		toast_show(fmt.tprintf("%s — background core reply did not finish", err_fallback), err = true)
	} else {
		if picker_match {
			atlas_skill_picker_clear()
		}
		toast_show(fmt.tprintf("%s → %s", name, label))
		atlas_load_mark_mutated(&atlas_page.skills_load)
	}
	atlas_skills_refresh()
}

@(private = "file")
atlas_skill_scope_poll :: proc() -> bool {
	status, r := atlas_action_poll(&atlas_page.skill_scope_load)
	if status == .Idle || status == .Pending do return false
	name := strings.clone(atlas_page.skill_scope_req.name, context.temp_allocator)
	lbl := strings.clone(atlas_page.skill_scope_req.label, context.temp_allocator)
	err_fb := strings.clone(atlas_page.skill_scope_req.err_fallback, context.temp_allocator)
	from_picker := atlas_page.skill_scope_req.from_picker
	atlas_load_str_set(&atlas_page.skill_scope_req.name, "")
	atlas_load_str_set(&atlas_page.skill_scope_req.label, "")
	atlas_load_str_set(&atlas_page.skill_scope_req.err_fallback, "")
	atlas_page.skill_scope_req.from_picker = false
	switch status {
	case .Done:
		atlas_skill_scope_apply(r, name, lbl, err_fb, from_picker)
	case .Lost:
		if from_picker && atlas_page.skill_picker.mode == .Deckhand_Skill && atlas_page.skill_picker.skill_name == name {
			atlas_page.skill_picker.applying = false
		}
		toast_show(LOST_NOTE, err = true)
	case .Timed_Out:
		if from_picker && atlas_page.skill_picker.mode == .Deckhand_Skill && atlas_page.skill_picker.skill_name == name {
			atlas_page.skill_picker.applying = false
		}
		toast_show("Timed out waiting for Deckhand's background core", err = true)
	case .Idle, .Pending:
	}
	return true
}

atlas_skill_toggle_harness :: proc(sk: Atlas_Skill_Row, code: int) {
	// code: 0=All, 1=pi, 2=claude, 3=codex, 4=agy, 5=copilot
	if atlas_page.skill_scope_load.loading do return
	next_h := ""
	if code == 0 {
		next_h = ""
	} else if code >= 1 && code <= ATLAS_HARNESS_COUNT {
		names := [ATLAS_HARNESS_COUNT]string{"pi", "claude", "codex", "agy", "copilot"}
		target := names[code - 1]
		is_all := strings.trim_space(sk.scope_harnesses) == ""
		if is_all {
			next_h = target
		} else {
			sel: [ATLAS_HARNESS_COUNT]bool
			for nm, i in names {
				sel[i] = atlas_skill_has_harness(sk.scope_harnesses, nm)
			}
			sel[code - 1] = !sel[code - 1]
			cnt := 0
			for b in sel do if b do cnt += 1
			if cnt == 0 || cnt == ATLAS_HARNESS_COUNT {
				next_h = ""
			} else {
				sb := strings.builder_make(context.temp_allocator)
				for nm, i in names {
					if !sel[i] do continue
					if strings.builder_len(sb) > 0 do strings.write_byte(&sb, ',')
					strings.write_string(&sb, nm)
				}
				next_h = strings.to_string(sb)
			}
		}
	}
	lbl := next_h == "" ? "All harnesses" : next_h
	atlas_skill_scope_start(core.Skill_Set_Scope{
		name             = sk.name,
		harnesses        = next_h,
		expected_version = sk.version,
	}, sk.name, lbl, "Could not update skill harnesses")
}

// Canonicalizes a project path identically to Core (resolving symlinks and mapping git worktrees
// to their main repository root via Core's bounded 4096-entry TTL cache). Called only on picker
// open/collect/toggle/apply — never per frame (visible rows are cached in skill_picker.visible).
atlas_skill_canonical_project :: proc(raw: string, allocator := context.temp_allocator) -> string {
	t := strings.trim_space(raw)
	if t == "" do return ""
	canon := core.scope_canonical_project(t, allocator)
	if canon != "" do return canon
	cleaned, _ := filepath.clean(t, context.temp_allocator)
	trimmed := strings.trim_right(cleaned, "/")
	if trimmed == "" || trimmed == "." do return ""
	return allocator == context.temp_allocator ? trimmed : strings.clone(trimmed, allocator)
}

atlas_skill_scope_pill_label :: proc(sk: Atlas_Skill_Row, allocator := context.temp_allocator) -> string {
	if sk.scope_invalid {
		return strings.clone("Scope: Invalid — Fix ▾", allocator)
	}
	s := strings.trim_space(sk.scope_projects)
	if s == "" {
		return strings.clone("Scope: Global ▾", allocator)
	}
	bases := make([dynamic]string, 0, 4, context.temp_allocator)
	for tok in strings.split_iterator(&s, ",") {
		t := strings.trim_space(tok)
		if t == "" do continue
		b := filepath.base(t)
		if b == "" || b == "/" || b == "." do b = t
		append(&bases, b)
	}
	switch len(bases) {
	case 0:
		return strings.clone("Scope: Global ▾", allocator)
	case 1:
		return fmt.aprintf("Scope: %s ▾", bases[0], allocator = allocator)
	case 2:
		return fmt.aprintf("Scope: %s, %s ▾", bases[0], bases[1], allocator = allocator)
	case:
		return fmt.aprintf("Scope: %d projects ▾", len(bases), allocator = allocator)
	}
}

atlas_skill_picker_has_selected :: proc(selected: []string, canon: string) -> bool {
	if canon == "" do return false
	for s in selected {
		if s == canon do return true
	}
	return false
}

atlas_skill_picker_selected_csv :: proc(selected: []string, allocator := context.temp_allocator) -> string {
	if len(selected) == 0 do return ""
	sb := strings.builder_make(allocator)
	for s, i in selected {
		if i > 0 do strings.write_byte(&sb, ',')
		strings.write_string(&sb, s)
	}
	return strings.to_string(sb)
}

// Collects all deduplicated canonical project options: currently selected projects first
// (keeping missing/moved/hidden assigned projects removable), plus all local projects
// (machine == 0 && group == .Projects && !temp && cwd != "") and the focused project.
atlas_skill_picker_collect_all :: proc(selected: []string, focused_proj: string, allocator := context.temp_allocator) -> [dynamic]Atlas_Skill_Project_Option {
	out := make([dynamic]Atlas_Skill_Project_Option, 0, max(16, len(selected) + 16), allocator)
	idx_by_canon := make(map[string]int, max(16, len(state.projects) + len(selected)), context.temp_allocator)

	focused := atlas_skill_canonical_project(focused_proj, context.temp_allocator)

	open_set := make(map[string]bool, max(4, len(state.open_sessions)), context.temp_allocator)
	for s in state.open_sessions {
		if s.home || s.machine != 0 do continue
		if s.cwd != "" {
			if c := atlas_skill_canonical_project(s.cwd, context.temp_allocator); c != "" {
				open_set[c] = true
			}
		}
		if s.project_id != 0 {
			if sp := core.find_project(s.project_id); sp != nil && sp.machine == 0 && sp.cwd != "" {
				if c := atlas_skill_canonical_project(sp.cwd, context.temp_allocator); c != "" {
					open_set[c] = true
				}
			}
		}
	}

	pinned_set := make(map[string]bool, max(4, len(state.sidebar.pinned_projects)), context.temp_allocator)
	for pp in state.sidebar.pinned_projects {
		if c := atlas_skill_canonical_project(pp, context.temp_allocator); c != "" {
			pinned_set[c] = true
		}
	}

	// 1. Currently selected projects (always included even if hidden or moved/missing on disk).
	for raw in selected {
		c := atlas_skill_canonical_project(raw, context.temp_allocator)
		if c == "" || (c in idx_by_canon) do continue
		nm := filepath.base(c)
		if nm == "" || nm == "/" || nm == "." do nm = c
		idx_by_canon[c] = len(out)
		append(&out, Atlas_Skill_Project_Option{
			canonical  = strings.clone(c, allocator),
			name       = strings.clone(nm, allocator),
			short_path = strings.clone(core.path_tilde(c), allocator),
			selected   = true,
			focused    = focused != "" && c == focused,
			open       = open_set[c],
			pinned     = pinned_set[c],
		})
	}

	// 2. All local projects from state.projects.
	for p in state.projects {
		if p.machine != 0 || p.group != .Projects || p.temp || p.cwd == "" do continue
		c := atlas_skill_canonical_project(p.cwd, context.temp_allocator)
		if c == "" do continue
		nm := core.project_name(p)
		if nm == "" {
			nm = filepath.base(c)
			if nm == "" || nm == "/" || nm == "." do nm = c
		}
		is_focused := focused != "" && c == focused
		is_open := open_set[c]
		is_pinned := pinned_set[c] || core.project_pinned(p) >= 0
		newest_ns := p.newest._nsec
		if idx, exists := idx_by_canon[c]; exists {
			opt := &out[idx]
			if nm != "" && opt.name != nm {
				delete(opt.name, allocator)
				opt.name = strings.clone(nm, allocator)
			}
			opt.focused = opt.focused || is_focused
			opt.open = opt.open || is_open
			opt.pinned = opt.pinned || is_pinned
			if newest_ns > opt.newest_ns do opt.newest_ns = newest_ns
		} else {
			idx_by_canon[c] = len(out)
			append(&out, Atlas_Skill_Project_Option{
				canonical  = strings.clone(c, allocator),
				name       = strings.clone(nm, allocator),
				short_path = strings.clone(core.path_tilde(c), allocator),
				selected   = false,
				focused    = is_focused,
				open       = is_open,
				pinned     = is_pinned,
				newest_ns  = newest_ns,
			})
		}
	}

	// 3. Ensure focused project itself is present even if not yet in state.projects.
	if focused != "" && !(focused in idx_by_canon) {
		nm := filepath.base(focused)
		if nm == "" || nm == "/" || nm == "." do nm = focused
		append(&out, Atlas_Skill_Project_Option{
			canonical  = strings.clone(focused, allocator),
			name       = strings.clone(nm, allocator),
			short_path = strings.clone(core.path_tilde(focused), allocator),
			selected   = false,
			focused    = true,
			open       = open_set[focused],
			pinned     = pinned_set[focused],
		})
	}

	return out
}

// Filters across all collected project options, sorts deterministically (selected first,
// then focused / open / pinned, then most recent newest, then name), and caps to max_rows.
atlas_skill_picker_filter_and_cap :: proc(
	all_opts: []Atlas_Skill_Project_Option,
	selected: []string,
	filter_q: string,
	max_rows := ATLAS_SKILL_PICKER_MAX_ROWS,
	allocator := context.temp_allocator,
) -> (visible: []Atlas_Skill_Project_Option, total_matches: int) {
	q := strings.trim_space(filter_q)
	matches := make([dynamic]Atlas_Skill_Project_Option, 0, min(len(all_opts), 64), allocator)
	for opt in all_opts {
		if q != "" && !atlas_search_matches(q, opt.name, opt.short_path, opt.canonical) {
			continue
		}
		item := opt
		item.selected = atlas_skill_picker_has_selected(selected, item.canonical)
		append(&matches, item)
	}
	total_matches = len(matches)
	if total_matches == 0 do return nil, 0

	slice.sort_by(matches[:], proc(a, b: Atlas_Skill_Project_Option) -> bool {
		if a.selected != b.selected do return a.selected
		tier :: proc(o: Atlas_Skill_Project_Option) -> int {
			if o.focused do return 0
			if o.open do return 1
			if o.pinned do return 2
			return 3
		}
		ta, tb := tier(a), tier(b)
		if ta != tb do return ta < tb
		if a.newest_ns != b.newest_ns do return a.newest_ns > b.newest_ns
		la := strings.to_lower(a.name, context.temp_allocator)
		lb := strings.to_lower(b.name, context.temp_allocator)
		if la != lb do return la < lb
		return a.canonical < b.canonical
	})

	cap_n := max_rows > 0 ? min(len(matches), max_rows) : len(matches)
	return matches[:cap_n], total_matches
}

@(private = "file")
atlas_skill_picker_init_selection_from_csv :: proc(p: ^Atlas_Skill_Scope_Picker, csv: string) {
	heap := runtime.heap_allocator()
	for s in p.selected do delete(s, heap)
	clear(&p.selected)
	s := strings.trim_space(csv)
	for tok in strings.split_iterator(&s, ",") {
		c := atlas_skill_canonical_project(tok, context.temp_allocator)
		if c == "" || atlas_skill_picker_has_selected(p.selected[:], c) do continue
		append(&p.selected, strings.clone(c, heap))
	}
}

@(private = "file")
atlas_skill_picker_projects_sig :: proc() -> u64 {
	h := u64(len(state.projects)) * 1315423911
	h ~= u64(uintptr(raw_data(state.projects)))
	h = (h << 7) | (h >> 57)
	h ~= u64(len(state.open_sessions)) * 2654435761
	h ~= u64(len(state.sidebar.pinned_projects)) * 40503
	return h
}

atlas_skill_picker_interactive :: proc() -> bool {
	p := &atlas_page.skill_picker
	if p.mode == .None do return false
	if p.mode == .Deckhand_Skill && (p.applying || atlas_page.skill_scope_load.loading) do return false
	if p.mode == .Adopt_Single && atlas_page.skill_adopt_load.loading && atlas_page.skill_adopt_op == .Single_Confirm do return false
	return true
}

atlas_skill_picker_ensure_visible :: proc() {
	heap := runtime.heap_allocator()
	p := &atlas_page.skill_picker
	if p.mode == .None do return

	sig := atlas_skill_picker_projects_sig()
	if sig != p.projects_sig {
		clear(&p.visible)
		for o in p.all_options {
			delete(o.canonical, heap)
			delete(o.name, heap)
			delete(o.short_path, heap)
		}
		delete(p.all_options)
		focused_proj := atlas_focused_project_root(context.temp_allocator)
		p.all_options = atlas_skill_picker_collect_all(p.selected[:], focused_proj, heap)
		p.projects_sig = sig
		p.visible_dirty = true
	}

	q := strings.trim_space(tf_text(&p.filter))
	if !p.visible_dirty && q == p.cached_query do return

	vis, total := atlas_skill_picker_filter_and_cap(p.all_options[:], p.selected[:], q, ATLAS_SKILL_PICKER_MAX_ROWS, context.temp_allocator)
	if p.visible == nil {
		p.visible = make([dynamic]Atlas_Skill_Project_Option, 0, ATLAS_SKILL_PICKER_MAX_ROWS, heap)
	} else {
		clear(&p.visible)
	}
	for opt in vis {
		append(&p.visible, opt)
	}
	for vp in p.visible_paths do delete(vp, heap)
	if p.visible_paths == nil {
		p.visible_paths = make([dynamic]string, 0, ATLAS_SKILL_PICKER_MAX_ROWS, heap)
	} else {
		clear(&p.visible_paths)
	}
	for opt in vis {
		append(&p.visible_paths, strings.clone(opt.canonical, heap))
	}
	p.visible_total = total
	delete(p.cached_query, heap)
	p.cached_query = q != "" ? strings.clone(q, heap) : ""
	p.visible_dirty = false
	p.recompute_count += 1
}

atlas_skill_picker_filter_enter :: proc() {
	if !atlas_skill_picker_interactive() do return
	atlas_skill_picker_ensure_visible()
	if len(atlas_page.skill_picker.visible_paths) == 1 {
		atlas_skill_picker_toggle_path(atlas_page.skill_picker.visible_paths[0])
	}
}

atlas_skill_picker_open_for_skill :: proc(sk: Atlas_Skill_Row) {
	heap := runtime.heap_allocator()
	if atlas_page.skill_picker.applying || atlas_page.skill_scope_load.loading do return
	if atlas_page.skill_picker.mode == .Deckhand_Skill && atlas_page.skill_picker.skill_name == sk.name {
		atlas_skill_picker_clear()
		app.redraw = true
		return
	}
	sname := strings.clone(sk.name, context.temp_allocator)
	sproj := strings.clone(sk.scope_projects, context.temp_allocator)
	shar := strings.clone(sk.scope_harnesses, context.temp_allocator)
	sver := sk.version
	sinv := sk.scope_invalid
	atlas_skill_picker_clear()
	p := &atlas_page.skill_picker
	p.mode = .Deckhand_Skill
	p.skill_name = strings.clone(sname, heap)
	p.expected_version = sver
	p.scope_invalid = sinv
	p.scope_harnesses = shar != "" ? strings.clone(shar, heap) : ""
	p.selected = make([dynamic]string, 0, 4, heap)
	atlas_skill_picker_init_selection_from_csv(p, sproj)
	focused_proj := atlas_focused_project_root(context.temp_allocator)
	p.all_options = atlas_skill_picker_collect_all(p.selected[:], focused_proj, heap)
	p.projects_sig = atlas_skill_picker_projects_sig()
	p.visible = make([dynamic]Atlas_Skill_Project_Option, 0, ATLAS_SKILL_PICKER_MAX_ROWS, heap)
	p.visible_paths = make([dynamic]string, 0, ATLAS_SKILL_PICKER_MAX_ROWS, heap)
	p.visible_dirty = true
	tf_set(&p.filter, "")
	atlas_skill_picker_ensure_visible()
	app.redraw = true
}

atlas_skill_picker_open_for_adopt :: proc() {
	heap := runtime.heap_allocator()
	if !atlas_page.skill_adopt.active do return
	if atlas_page.skill_adopt_load.loading && atlas_page.skill_adopt_op == .Single_Confirm do return
	if atlas_page.skill_picker.mode == .Adopt_Single {
		atlas_skill_picker_clear()
		app.redraw = true
		return
	}
	cur_proj := strings.clone(atlas_page.skill_adopt.projects, context.temp_allocator)
	atlas_skill_picker_clear()
	p := &atlas_page.skill_picker
	p.mode = .Adopt_Single
	p.selected = make([dynamic]string, 0, 4, heap)
	atlas_skill_picker_init_selection_from_csv(p, cur_proj)
	focused_proj := atlas_focused_project_root(context.temp_allocator)
	p.all_options = atlas_skill_picker_collect_all(p.selected[:], focused_proj, heap)
	p.projects_sig = atlas_skill_picker_projects_sig()
	p.visible = make([dynamic]Atlas_Skill_Project_Option, 0, ATLAS_SKILL_PICKER_MAX_ROWS, heap)
	p.visible_paths = make([dynamic]string, 0, ATLAS_SKILL_PICKER_MAX_ROWS, heap)
	p.visible_dirty = true
	tf_set(&p.filter, "")
	atlas_skill_picker_ensure_visible()
	app.redraw = true
}

@(private = "file")
atlas_skill_picker_sync_adopt_projects :: proc() {
	if atlas_page.skill_picker.mode != .Adopt_Single || !atlas_page.skill_adopt.active do return
	csv := atlas_skill_picker_selected_csv(atlas_page.skill_picker.selected[:], context.temp_allocator)
	delete(atlas_page.skill_adopt.projects)
	atlas_page.skill_adopt.projects = csv != "" ? strings.clone(csv) : ""
}

atlas_skill_picker_toggle_path :: proc(raw_path: string) {
	heap := runtime.heap_allocator()
	p := &atlas_page.skill_picker
	if !atlas_skill_picker_interactive() do return
	c := atlas_skill_canonical_project(raw_path, context.temp_allocator)
	if c == "" do return
	for s, i in p.selected {
		if s == c {
			delete(s, heap)
			ordered_remove(&p.selected, i)
			p.visible_dirty = true
			atlas_skill_picker_sync_adopt_projects()
			app.redraw = true
			return
		}
	}
	append(&p.selected, strings.clone(c, heap))
	p.visible_dirty = true
	atlas_skill_picker_sync_adopt_projects()
	app.redraw = true
}

atlas_skill_picker_set_global :: proc() {
	heap := runtime.heap_allocator()
	p := &atlas_page.skill_picker
	if !atlas_skill_picker_interactive() do return
	for s in p.selected do delete(s, heap)
	clear(&p.selected)
	p.visible_dirty = true
	atlas_skill_picker_sync_adopt_projects()
	app.redraw = true
}

atlas_skill_picker_set_only_focused :: proc() {
	heap := runtime.heap_allocator()
	p := &atlas_page.skill_picker
	if !atlas_skill_picker_interactive() do return
	focused := atlas_skill_canonical_project(atlas_focused_project_root(context.temp_allocator), context.temp_allocator)
	if focused == "" do return
	for s in p.selected do delete(s, heap)
	clear(&p.selected)
	append(&p.selected, strings.clone(focused, heap))
	p.visible_dirty = true
	atlas_skill_picker_sync_adopt_projects()
	app.redraw = true
}

atlas_skill_picker_apply_deckhand :: proc() {
	p := &atlas_page.skill_picker
	if p.mode != .Deckhand_Skill || p.applying || atlas_page.skill_scope_load.loading do return
	if p.skill_name == "" {
		atlas_skill_picker_clear()
		app.redraw = true
		return
	}
	csv := atlas_skill_picker_selected_csv(p.selected[:], context.temp_allocator)
	sname := strings.clone(p.skill_name, context.temp_allocator)
	shar := strings.clone(p.scope_harnesses, context.temp_allocator)
	lbl := "Global (all projects)"
	if len(p.selected) == 1 {
		lbl = fmt.tprintf("Only: %s", filepath.base(p.selected[0]))
	} else if len(p.selected) == 2 {
		lbl = fmt.tprintf("Only: %s, %s", filepath.base(p.selected[0]), filepath.base(p.selected[1]))
	} else if len(p.selected) >= 3 {
		lbl = fmt.tprintf("Only: %d projects", len(p.selected))
	}
	lbl_t := strings.clone(lbl, context.temp_allocator)
	cmd := core.Skill_Set_Scope{
		name             = sname,
		projects         = csv,
		expected_version = p.expected_version,
	}
	if p.scope_invalid {
		cmd.harnesses = shar
	}
	if state.focus_widget == "atlas_skill_proj_filter" {
		ui_do(core.Set_Focus{""})
	}
	p.applying = true
	app.redraw = true
	atlas_skill_scope_start(cmd, sname, lbl_t, "Could not update skill scope", from_picker = true)
}

atlas_archived_skills_count :: proc(q: string) -> int {
	n := 0
	for sk in atlas_page.skills {
		if sk.status != "archived" do continue
		if !sk.matches_tab_scope do continue
		if !atlas_search_matches(q, sk.name, sk.description, sk.status, sk.created_by, sk.scope_projects, sk.scope_harnesses, sk.scope_models) do continue
		n += 1
	}
	return n
}

@(private = "file")
atlas_skill_remove_start_deckhand :: proc(sk: Atlas_Skill_Row) {
	if sk.locked || sk.mutating || atlas_skill_op_in_flight(sk.name) do return
	heap := runtime.heap_allocator()
	if atlas_page.skill_remove_confirm.active && atlas_page.skill_remove_confirm.kind == "deckhand" && atlas_page.skill_remove_confirm.name == sk.name {
		atlas_skill_remove_confirm_clear()
		app.redraw = true
		return
	}
	sname := strings.clone(sk.name, context.temp_allocator)
	spath := strings.clone(sk.path, context.temp_allocator)
	ver := sk.version
	atlas_skill_remove_confirm_clear()
	atlas_page.skill_remove_confirm = {
		active           = true,
		kind             = strings.clone("deckhand", heap),
		name             = strings.clone(sname, heap),
		source_path      = strings.clone(spath, heap),
		expected_version = ver,
	}
	app.redraw = true
}

@(private = "file")
atlas_skill_remove_start_native :: proc(ns: Atlas_Native_Skill_Row) {
	if !ns.can_remove || ns.mutating || atlas_op_in_flight(.Skill_Remove, ns.source_path) do return
	heap := runtime.heap_allocator()
	if atlas_page.skill_remove_confirm.active && atlas_page.skill_remove_confirm.kind == "native" && atlas_page.skill_remove_confirm.source_path == ns.source_path {
		atlas_skill_remove_confirm_clear()
		app.redraw = true
		return
	}
	sname := strings.clone(ns.name, context.temp_allocator)
	spath := strings.clone(ns.source_path, context.temp_allocator)
	is_sym := ns.is_symlink
	has_links := ns.linked_paths != ""
	atlas_skill_remove_confirm_clear()
	atlas_page.skill_remove_confirm = {
		active           = true,
		kind             = strings.clone("native", heap),
		name             = strings.clone(sname, heap),
		source_path      = strings.clone(spath, heap),
		is_symlink       = is_sym,
		has_linked_paths = has_links,
		cleanup_symlinks = has_links,
	}
	app.redraw = true
}

@(private = "file")
atlas_skill_remove_confirm :: proc() {
	rc := atlas_page.skill_remove_confirm
	if !rc.active do return
	if rc.kind == "deckhand" {
		if rc.name == "" || atlas_skill_op_in_flight(rc.name) do return
		sname := strings.clone(rc.name, context.temp_allocator)
		for &sk in atlas_page.skills {
			if sk.name == sname {
				sk.mutating = true
				break
			}
		}
		_ = atlas_op_start(.Skill_Remove, core.Skill_Remove{
			kind             = "deckhand",
			name             = sname,
			expected_version = rc.expected_version,
		}, key = sname, arg1 = "deckhand", arg2 = sname)
	} else if rc.kind == "native" {
		if rc.source_path == "" || atlas_op_in_flight(.Skill_Remove, rc.source_path) do return
		spath := strings.clone(rc.source_path, context.temp_allocator)
		sname := strings.clone(rc.name, context.temp_allocator)
		clean_syms := !rc.is_symlink && rc.has_linked_paths && rc.cleanup_symlinks
		is_sym := rc.is_symlink
		for &ns in atlas_page.native_skills {
			if ns.source_path == spath {
				ns.mutating = true
				break
			}
		}
		_ = atlas_op_start(.Skill_Remove, core.Skill_Remove{
			kind             = "native",
			source_path      = spath,
			cleanup_symlinks = clean_syms,
		}, key = spath, arg1 = "native", arg2 = sname, bval = is_sym)
	}
}

atlas_skills_refresh :: proc(force := false) {
	if r, ready := atlas_load_start(&atlas_page.skills_load, core.Skills_Inventory{}, force); ready {
		atlas_skills_apply(r)
	}
}

@(private = "package")
atlas_skills_apply :: proc(r: core.Result) {
	if !r.ok {
		atlas_load_set_err(&atlas_page.skills_load, r.error != "" ? r.error : "could not load skills")
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(&atlas_page.skills_load, "background core reply did not finish")
		app.redraw = true
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 10)
	if jerr != nil {
		atlas_load_set_err(&atlas_page.skills_load, "could not parse skills inventory")
		app.redraw = true
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		atlas_load_set_err(&atlas_page.skills_load, "unexpected skills inventory response")
		app.redraw = true
		return
	}
	a := atlas_skills_reset_arena()
	atlas_page.skills_loaded = true
	atlas_load_set_err(&atlas_page.skills_load, "")
	if arr, aok := root["deckhand_skills"].(json.Array); aok {
		for item in arr {
			o, ook := item.(json.Object)
			if !ook do continue
			sname := atlas_json_str(o, "name", a)
			row := Atlas_Skill_Row {
				name                = sname,
				description         = atlas_json_str(o, "description", a),
				status              = atlas_json_str(o, "status", a),
				created_by          = atlas_json_str(o, "created_by", a),
				path                = atlas_json_str(o, "path", a),
				scope_projects      = atlas_json_csv(o["scope_projects"], a),
				scope_harnesses     = atlas_json_csv(o["scope_harnesses"], a),
				scope_models        = atlas_json_csv(o["scope_models"], a),
				scope_invalid       = atlas_json_bool(o, "scope_invalid"),
				version             = atlas_json_int(o, "version"),
				usage_count         = atlas_json_int(o, "usage_count"),
				locked              = atlas_json_bool(o, "locked"),
				pinned              = atlas_json_bool(o, "pinned"),
				allow_atlas_patches = atlas_json_bool(o, "allow_atlas_patches"),
				mutating            = sname != "" && atlas_skill_op_in_flight(sname),
			}
			if ast, astok := o["assets"].(json.Object); astok {
				row.assets_file_count = atlas_json_int(ast, "file_count")
				row.assets_total_bytes = atlas_json_int(ast, "total_bytes")
				row.assets_has_assets = atlas_json_bool(ast, "has_assets")
				row.assets_trusted = atlas_json_bool(ast, "trusted")
				row.assets_dirty = atlas_json_bool(ast, "dirty")
			}
			if sh_arr, shok := o["shadowed_by"].(json.Array); shok && len(sh_arr) > 0 {
				shs := make([dynamic]Atlas_Skill_Shadow, 0, len(sh_arr), a)
				for sh_el in sh_arr {
					sho, shook := sh_el.(json.Object)
					if !shook do continue
					append(&shs, Atlas_Skill_Shadow{
						harness        = atlas_json_str(sho, "harness", a),
						account        = atlas_json_str(sho, "account", a),
						source_path    = atlas_json_str(sho, "source_path", a),
						pi_native_wins = atlas_json_bool(sho, "pi_native_wins"),
					})
				}
				row.shadowed_by = shs[:]
			}
			append(&atlas_page.skills, row)
		}
	}
	if narr, nok := root["native_skills"].(json.Array); nok {
		for item in narr {
			o, ook := item.(json.Object)
			if !ook do continue
			src_p := atlas_json_str(o, "source_path", a)
			append(&atlas_page.native_skills, Atlas_Native_Skill_Row{
				name                 = atlas_json_str(o, "name", a),
				description          = atlas_json_str(o, "description", a),
				harness              = atlas_json_str(o, "harness", a),
				also_codex           = atlas_json_bool(o, "also_codex"),
				account              = atlas_json_str(o, "account", a),
				source_path          = src_p,
				is_symlink           = atlas_json_bool(o, "is_symlink"),
				has_symlink_ancestor = atlas_json_bool(o, "has_symlink_ancestor"),
				can_archive          = atlas_json_bool(o, "can_archive"),
				can_remove           = atlas_json_bool(o, "can_remove"),
				already_in_deckhand  = atlas_json_bool(o, "already_in_deckhand"),
				file_count           = atlas_json_int(o, "file_count"),
				asset_files          = atlas_json_csv(o["asset_files"], a),
				linked_paths         = atlas_json_csv(o["linked_paths"], a),
				mutating             = src_p != "" && atlas_op_in_flight(.Skill_Remove, src_p),
			})
		}
	}
	atlas_recompute_tab_scope_matches()
	app.redraw = true
}

atlas_rules_refresh :: proc(force := false) {
	if r, ready := atlas_load_start(&atlas_page.rules_load, core.Rule_List{}, force); ready {
		atlas_rules_apply(r)
	}
}

@(private = "file")
atlas_rules_apply :: proc(r: core.Result) {
	if !r.ok {
		atlas_load_set_err(&atlas_page.rules_load, r.error != "" ? r.error : "could not load tracked rules")
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		atlas_load_set_err(&atlas_page.rules_load, "background core reply did not finish")
		app.redraw = true
		return
	}
	v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 10)
	if jerr != nil {
		atlas_load_set_err(&atlas_page.rules_load, "could not parse tracked rules")
		app.redraw = true
		return
	}
	root, rok := v.(json.Object)
	if !rok {
		atlas_load_set_err(&atlas_page.rules_load, "unexpected tracked rules response")
		app.redraw = true
		return
	}
	a := atlas_rules_reset_arena()
	atlas_page.rules_loaded = true
	atlas_load_set_err(&atlas_page.rules_load, "")
	join_lines :: proc(val: json.Value, prefix: string, b: ^strings.Builder) {
		arr, ok := val.(json.Array)
		if !ok do return
		for item in arr {
			s, sok := item.(json.String)
			if !sok do continue
			if strings.builder_len(b^) > 0 do strings.write_string(b, "  ")
			strings.write_string(b, prefix)
			strings.write_string(b, strings.trim_space(string(s)))
		}
	}
	if props, pok := root["proposals"].(json.Array); pok {
		for item in props {
			o, ook := item.(json.Object)
			if !ook do continue
			sb := strings.builder_make(context.temp_allocator)
			join_lines(o["add_lines"], "+ ", &sb)
			join_lines(o["remove_lines"], "- ", &sb)
			rpid := atlas_json_str(o, "id", a)
			append(&atlas_page.rule_proposals, Atlas_Rule_Proposal_Row {
				id               = rpid,
				status           = atlas_json_str(o, "status", a),
				target_kind      = atlas_json_str(o, "target_kind", a),
				target_file      = atlas_json_str(o, "target_file", a),
				rel_key          = atlas_json_str(o, "rel_key", a),
				summary          = strings.clone(strings.to_string(sb), a),
				why              = atlas_json_str(o, "why", a),
				evidence         = atlas_json_str(o, "evidence", a),
				target_friction  = atlas_json_str(o, "target_friction", a),
				safety_loosening = atlas_json_bool(o, "safety_loosening"),
				line_delta       = atlas_json_int(o, "line_delta"),
				created_ts       = atlas_json_i64(o, "created_ts"),
				mutating         = rpid != "" && atlas_rule_op_in_flight(rpid),
			})
		}
	}
	if rules, rok2 := root["rules"].(json.Array); rok2 {
		for item in rules {
			o, ook := item.(json.Object)
			if !ook do continue
			sb := strings.builder_make(context.temp_allocator)
			line_cnt := 0
			if la, lok := o["lines"].(json.Array); lok {
				line_cnt = len(la)
				join_lines(o["lines"], "", &sb)
			}
			append(&atlas_page.tracked_rules, Atlas_Tracked_Rule_Row {
				rule_id         = atlas_json_str(o, "rule_id", a),
				target_kind     = atlas_json_str(o, "target_kind", a),
				target_file     = atlas_json_str(o, "target_file", a),
				rel_key         = atlas_json_str(o, "rel_key", a),
				summary         = strings.clone(strings.to_string(sb), a),
				target_friction = atlas_json_str(o, "target_friction", a),
				baseline_rate   = atlas_json_f64(o, "baseline_rate"),
				current_rate    = atlas_json_f64(o, "current_rate"),
				status          = atlas_json_str(o, "status", a),
				line_count      = line_cnt,
			})
		}
	}
	atlas_recompute_tab_scope_matches()
	app.redraw = true
}

atlas_drift_lint_run :: proc() {
	if atlas_op_in_flight(.Drift_Lint) do return
	_ = atlas_op_start(.Drift_Lint, core.Rule_Drift_Lint{})
}

@(private = "file")
atlas_drift_lint_apply :: proc(r: core.Result) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Drift lint failed", err = true)
		return
	}
	if r.pending {
		toast_show("Drift lint did not finish", err = true)
		return
	}
	if r.data != "" {
		v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 10)
		if jerr == nil {
			if root, rok := v.(json.Object); rok {
				scanned := atlas_json_int(root, "files_scanned")
				warns := atlas_json_int(root, "warning_count")
				msg := warns == 0 ? fmt.tprintf("Drift lint clean (%d files scanned)", scanned) : fmt.tprintf("Drift lint: %d warning(s) across %d files", warns, scanned)
				if atlas_page.rules_arena_init {
					atlas_page.drift_summary = strings.clone(msg, virtual.arena_allocator(&atlas_page.rules_arena))
				}
				toast_show(msg, err = warns > 0)
			}
		}
	}
	app.redraw = true
}

atlas_curator_run :: proc() {
	if atlas_op_in_flight(.Curator_Run) do return
	_ = atlas_op_start(.Curator_Run, core.Curator_Report{apply_archival = false})
}

@(private = "file")
atlas_curator_apply :: proc(r: core.Result) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Curator report failed", err = true)
		return
	}
	if r.pending {
		toast_show("Curator report did not finish", err = true)
		return
	}
	msg := "Curator report generated"
	if r.data != "" {
		v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 10)
		if jerr == nil {
			if root, rok := v.(json.Object); rok {
				if ss, sok := root["skills_summary"].(json.Object); sok {
					stale := atlas_json_int(ss, "stale_candidates")
					msg = fmt.tprintf("Curator report ready (%d stale skill candidate(s))", stale)
				}
			}
		}
	}
	toast_show(msg)
	atlas_overview_refresh()
	app.redraw = true
}

atlas_review_run :: proc() {
	if atlas_op_in_flight(.Review_Run) do return
	_ = atlas_op_start(.Review_Run, core.Review_Run{})
}

@(private = "file")
atlas_review_apply :: proc(r: core.Result) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Session review failed", err = true)
		return
	}
	if r.pending {
		toast_show("Session review did not finish", err = true)
		return
	}
	msg := "Session review complete"
	if r.data != "" {
		v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 10)
		if jerr == nil {
			if root, rok := v.(json.Object); rok {
				if atlas_json_bool(root, "skipped") {
					reason := atlas_json_str(root, "skip_reason", context.temp_allocator)
					msg = reason != "" ? fmt.tprintf("Review skipped: %s", reason) : "Review skipped"
				} else if atlas_json_bool(root, "launched") {
					msg = atlas_json_int(root, "signal_count") == 0 ? "Session review queued" : "Session review launched"
				}
			}
		}
	}
	toast_show(msg)
	atlas_refresh_all()
	app.redraw = true
}

atlas_synthesis_run :: proc() {
	if atlas_page.overview.synthesis_active || atlas_op_in_flight(.Synthesis_Run) do return
	_ = atlas_op_start(.Synthesis_Run, core.Synthesis_Run{})
}

@(private = "file")
atlas_synthesis_apply :: proc(r: core.Result) {
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Could not check patterns", err = true)
		return
	}
	if r.pending {
		toast_show("Could not check patterns — background core reply did not finish", err = true)
		return
	}
	msg := "Checked recurring session patterns"
	if r.data != "" {
		v, jerr := jg.parse_string(r.data, .JSON, true, context.temp_allocator, max_depth = 8)
		if jerr == nil {
			if root, rok := v.(json.Object); rok {
				if atlas_json_bool(root, "launched") {
					atlas_page.overview.synthesis_active = true
					atlas_load_mark_mutated(&atlas_page.ov_load)
					msg = "Checking recurring session patterns in the background"
				} else if atlas_json_bool(root, "busy") {
					msg = "A session review or pattern check is already running"
				} else if _, has_elig := root["eligible_count"]; has_elig && atlas_json_int(root, "eligible_count") == 0 {
					msg = "No new recurring pattern clusters ready yet"
				}
			}
		}
	}
	toast_show(msg)
	atlas_overview_refresh()
	atlas_proposals_refresh()
	app.redraw = true
}

// Opens a file as a standard dynamic Editor tab inside the Atlas session (never leaves Atlas).
@(private = "file")
atlas_open_file_path :: proc(path: string, label := "", line := 0) {
	if path == "" do return
	sid := state.home
	if sid == 0 {
		if !client_separate() {
			_ = core.run_command(core.Set_Home{open = true}, {kind = .UI})
			sid = state.home
		} else {
			ui_do(core.Set_Home{open = true})
		}
	}
	ui_do(core.Open_File{path = path, session = sid, line = line})
}

// ---- helpers ----

@(private = "file")
atlas_hovered :: proc(h: Hit_Atlas) -> bool {
	return ui_hover == Hit(h)
}

@(private = "file")
atlas_rel_ts :: proc(ts: i64) -> string {
	if ts <= 0 do return ""
	now := time.now()._nsec / 1_000_000_000
	diff := now - ts
	if diff < 60 do return "now"
	if diff < 3600 do return fmt.tprintf("%dm ago", diff / 60)
	if diff < 86400 do return fmt.tprintf("%dh ago", diff / 3600)
	return fmt.tprintf("%dd ago", diff / 86400)
}

@(private = "file")
atlas_fmt_bytes :: proc(n: i64) -> string {
	if n <= 0 do return "0 B"
	if n < 1024 do return fmt.tprintf("%d B", n)
	if n < 1024 * 1024 do return fmt.tprintf("%.1f KB", f64(n) / 1024.0)
	return fmt.tprintf("%.1f MB", f64(n) / (1024.0 * 1024.0))
}

@(private = "file")
atlas_fmt_tokens :: proc(n: int) -> string {
	if n >= 1000 do return fmt.tprintf("%.1fk", f64(n) / 1000.0)
	return fmt.tprintf("%d", n)
}

atlas_restarting :: proc() -> bool {
	ht := core.home_tab()
	return ht != nil && (core.restart_waiting(ht.id) || core.reload_step_is(ht, true))
}

@(private = "file")
atlas_status_text :: proc() -> (string, core.Rgba) {
	th := theme()
	ht := core.home_tab()
	switch {
	case atlas_restarting():                return "restarting…", th.text_muted
	case ht == nil || ht.status == .Exited: return "stopped", th.text_muted
	case ht.waiting:                        return "needs you", th.waiting
	case ht.agent == .Unknown:              return "starting…", th.text_muted
	case ht.agent == .Working:              return "working…", th.running
	case ht.agent == .Error:                return "error", th.error
	}
	return "ready", th.text_muted
}

atlas_pending_count :: proc() -> int {
	return state.atlas_pending
}

@(private = "file")
atlas_is_indexing :: proc() -> bool {
	return state.memory_indexing || atlas_page.overview.mem_indexing
}

@(private = "file")
atlas_mod_is_pending :: proc(m: Atlas_Mod_Row) -> bool {
	return m.status == "pending_approval" || m.pending_caps != "" || m.status == "out_of_band"
}

// Formats an Applies-to scope summary cleanly in plain English.
@(private = "file")
atlas_scope_label :: proc(projects, harnesses, models: string, pi_only := false) -> string {
	b := strings.builder_make(context.temp_allocator)
	parts := 0
	p := strings.trim_space(projects)
	if p != "" {
		// Show short folder basename(s) instead of long full paths
		first := true
		for tok in strings.split_iterator(&p, ",") {
			t := strings.trim_space(tok)
			if t == "" do continue
			if first {
				strings.write_string(&b, "Only: ")
				first = false
			} else {
				strings.write_string(&b, ", ")
			}
			strings.write_string(&b, filepath.base(t))
		}
		if !first do parts += 1
	} else {
		strings.write_string(&b, "All projects")
		parts += 1
	}
	m := strings.trim_space(models)
	if m != "" {
		if parts > 0 do strings.write_string(&b, " · ")
		strings.write_string(&b, m)
		parts += 1
	}
	h := strings.trim_space(harnesses)
	if pi_only {
		if parts > 0 do strings.write_string(&b, " · ")
		strings.write_string(&b, "pi only")
	} else if h != "" {
		if parts > 0 do strings.write_string(&b, " · ")
		strings.write_string(&b, h)
	}
	return strings.to_string(b)
}

@(private = "file")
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

@(private = "file")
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

@(private = "file")
atlas_policy_undo_change_id :: proc(policy_id: string) -> u64 {
	want := fmt.tprintf("policy:%s", policy_id)
	for ch in atlas_page.led_changes {
		if ch.undoable && ch.entry_id == want do return ch.change_id
	}
	return 0
}

@(private = "file")
atlas_search_matches :: proc(q: string, fields: ..string) -> bool {
	if q == "" do return true
	ql := strings.to_lower(q, context.temp_allocator)
	for f in fields {
		if f == "" do continue
		if strings.contains(strings.to_lower(f, context.temp_allocator), ql) do return true
	}
	return false
}

@(private = "file")
atlas_pill_btn :: proc(id: clay.ElementId, label: string, hit: Hit_Atlas, active := false, warn := false) {
	th := theme()
	hov := atlas_hovered(hit)
	bg: clay.Color
	fg: core.Rgba
	if warn {
		bg = cc(active ? th.waiting : with_alpha(th.waiting, hov ? 0.28 : 0.16))
		fg = active ? th.text_on_accent : th.waiting
	} else if active {
		bg = cc(th.accent)
		fg = th.text_on_accent
	} else {
		bg, _ = overlay(id, false, hov)
		if !hov do bg = cc(mix(th.bg_panel, th.text, TINT_BUTTON))
		fg = hov ? th.text : th.text_secondary
	}
	if clay.UI(id)({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(TAB_H - 4))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {x = .Center, y = .Center}},
		backgroundColor = bg,
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
	}) {
		clay.TextDynamic(label, txt_single(fg, FONT_UI_SMALL))
	}
}

@(private = "file")
atlas_updating_label :: proc() {
	th := theme()
	if clay.UI()({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(TAB_H - 4))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {x = .Center, y = .Center}},
		backgroundColor = cc(mix(th.bg_panel, th.text, TINT_BUTTON)),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
	}) {
		clay.Text("Updating…", txt(th.text_muted, FONT_UI_SMALL))
	}
}

@(private = "file")
atlas_badge :: proc(label: string, col: core.Rgba) {
	if clay.UI()({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(18))}, padding = {pu(SP_1 + 2), pu(SP_1 + 2), 0, 0}, childAlignment = {y = .Center}},
		backgroundColor = cc(with_alpha(col, 0.16)),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
	}) {
		clay.TextDynamic(label, txt_single(col, FONT_UI_SMALL))
	}
}

@(private = "file")
atlas_pill_w :: proc(label: string) -> f32 {
	return text_w(label, FONT_UI_SMALL) + px(2 * SP_2)
}

@(private = "file")
atlas_badge_w :: proc(label: string) -> f32 {
	return text_w(label, FONT_UI_SMALL) + px(2 * (SP_1 + 2))
}

@(private = "file")
atlas_wrap_text :: proc(text: string, w: f32, col: core.Rgba, max_lines := 4, font: u16 = FONT_UI_SMALL) {
	wrapped, _ := wrap_clip(text, max(px(40), w), max_lines, font)
	clay.TextDynamic(wrapped, txt_wrap(col, font))
}

@(private = "file")
atlas_meter_bar :: proc(pct: f32, col: core.Rgba) {
	th := theme()
	frac := clamp(pct, 0, 1)
	if clay.UI()({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(5))}, layoutDirection = .LeftToRight},
		backgroundColor = cc(mix(th.bg_panel, th.text, 0.10)),
		cornerRadius = clay.CornerRadiusAll(px(3)),
	}) {
		if frac > 0.005 {
			if clay.UI()({
				layout = {sizing = {clay.SizingPercent(frac), clay.SizingGrow()}},
				backgroundColor = cc(col),
				cornerRadius = clay.CornerRadiusAll(px(3)),
			}) {}
		}
	}
}

// ---- dedicated Atlas right sidebar card (called from right_column in ui.odin) ----
// Calm 1-line status ("Learning on · N waiting" or "Learning off"), expanding ONLY
// for real exceptions (breaker tripped, budget >90%, or learning/mods paused).

atlas_review_provider_err :: proc() -> string {
	if !state.settings.atlas_learns || state.settings.review_model == "" do return ""
	return state.review_provider_error
}

atlas_sidebar_health_card :: proc(w: f32) {
	th := theme()
	ov := &atlas_page.overview
	inner := max(px(80), w - px(2 * SP_2))
	pending := atlas_pending_count()

	limit := ov.budget_daily_limit > 0 ? ov.budget_daily_limit : 50_000
	used := ov.budget_used_24h
	bfrac := f32(used) / f32(max(limit, 1))
	prov_err := atlas_review_provider_err()
	tripped := ov.rev_tripped || ov.mod_tripped
	paused := state.settings.learning_paused || state.settings.mods_paused
	budget_high := bfrac >= 0.90
	has_exception := tripped || paused || budget_high || prov_err != ""

	border_col := (tripped || prov_err != "") ? th.error : (paused || budget_high || pending > 0 ? with_alpha(th.waiting, 0.65) : th.border)

	if clay.UI(clay.ID("atlas_health_card"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(border_col), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
	}) {
		// Compact Atlas status + Model selector row (keeps Model 1 click away without a duplicate centre header)
		status, scol := atlas_status_text()
		ht := core.home_tab()
		if clay.UI(clay.ID("atlas_sb_status"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_1), 0, 0, 0}, childGap = pu(SP_1), childAlignment = {y = .Center}},
		}) {
			if ht != nil && ht.agent == .Working {
				status_mark_el({dot = .Running, progress = -1})
			} else {
				dot(scol)
			}
			clay.TextDynamic(clip(fmt.tprintf("%s · %s", core.agent_name(), status), max(px(36), inner - px(SP_1 + DOT + SP_1 + SP_1) - atlas_pill_w("Model")), FONT_UI_SMALL), txt_single(th.text_secondary, FONT_UI_SMALL))
			spacer()
			atlas_pill_btn(clay.ID("atlas_model"), "Model", {what = .Model})
		}

		// Compact 1-line learning status row (clickable badge opens Inbox)
		status_s: string
		if !state.settings.atlas_learns {
			status_s = pending > 0 ? fmt.tprintf("Learning off · %d waiting", pending) : "Learning off"
		} else if pending > 0 {
			status_s = fmt.tprintf("Learning on · %d waiting", pending)
		} else {
			status_s = "Learning on · All clear"
		}
		bid := clay.ID("atlas_sb_pending")
		hov := atlas_hovered({what = .Open_Inbox})
		if clay.UI(bid)({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_1), pu(SP_1), pu(2), pu(2)}, childGap = pu(SP_1), childAlignment = {y = .Center}},
			backgroundColor = hov ? cc(mix(th.bg_elevated, th.text, TINT_BUTTON)) : clay.Color{},
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		}) {
			fg := pending > 0 ? th.waiting : (state.settings.atlas_learns ? th.text_secondary : th.text_muted)
			inbox_r := pending > 0 ? text_w("Inbox ›", FONT_UI_SMALL) + px(SP_1) : 0
			clay.TextDynamic(clip(status_s, max(px(36), inner - px(2 * SP_1) - inbox_r), FONT_UI_SMALL), txt_single(fg, pending > 0 ? FONT_UI_SMALL | FONT_BOLD : FONT_UI_SMALL))
			spacer()
			if pending > 0 {
				clay.Text("Inbox ›", txt_single(th.waiting, FONT_UI_SMALL))
			}
		}

		// Expand ONLY for real exceptions
		if has_exception {
			if ov.rev_tripped {
				atlas_wrap_text("Learning paused: undo breaker tripped", inner, th.error, 2)
			} else if state.settings.learning_paused {
				atlas_wrap_text("Learning paused — resume in History & Safety", inner, th.waiting, 2)
			}
			if ov.mod_tripped {
				atlas_wrap_text("Mods paused: undo breaker tripped", inner, th.error, 2)
			} else if state.settings.mods_paused {
				atlas_wrap_text("Mods paused — resume in History & Safety", inner, th.waiting, 2)
			}
			if prov_err != "" {
				atlas_wrap_text(prov_err, inner, th.error, 2)
			}
			if budget_high {
				atlas_wrap_text(fmt.tprintf("Daily review budget: %s / %s", atlas_fmt_tokens(used), atlas_fmt_tokens(limit)), inner, th.waiting, 2)
			}
		}
	}
}

// ---- pane-hosted Atlas views and Chat empty state ----

// Rendered inside pane_layout()'s "terminal" box when Atlas Chat is not running or restarting.
atlas_chat_empty_layout :: proc() {
	th := theme()
	ht := core.home_tab()
	pw := pane_width()
	if atlas_restarting() {
		ui_placeholder(fmt.tprintf("Restarting %s…", core.agent_name()), "Stopping the old process and starting a fresh one", pw)
	} else if ht != nil && ht.status == .Running {
		ui_placeholder(fmt.tprintf("Starting %s…", core.agent_name()), "Atlas is starting in the background", pw)
	} else {
		icon(.File_Agent, th.accent, 28)
		ui_placeholder(fmt.tprintf("%s is not running", core.agent_name()), "Start Atlas to chat, search memory, and manage your workspace", pw)
		start_id := clay.ID("atlas_start_btn")
		shov := atlas_hovered({what = .Start})
		if clay.UI(start_id)({
			layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(ROW_H + 2))}, padding = {pu(SP_4), pu(SP_4), 0, 0}, childAlignment = {x = .Center, y = .Center}},
			backgroundColor = cc(shov ? mix(th.accent, th.text_on_accent, 0.12) : th.accent),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		}) {
			clay.TextDynamic(fmt.tprintf("Start %s", core.agent_name()), txt_single(th.text_on_accent, WEIGHT_BOLD))
		}
	}
}

// Rendered directly inside pane_layout()'s "pane_body" for any core.Atlas_View_Tab.
// Uses per-view scroll container IDs so two different Atlas views can sit side-by-side in split panes.
atlas_view_pane_layout :: proc(view: core.Atlas_View, avail_w: f32) {
	th := theme()
	content_w := max(px(120), avail_w - px(2 * SP_4))
	if clay.UI(clay.ID("atlas_view_pane", u32(view)))({
		layout = {sizing = {clay.SizingGrow({max = avail_w}), clay.SizingGrow()}, layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_app),
	}) {
		if view == .Memory && atlas_page.mem_mode == .Browse {
			if clay.UI(clay.ID("atlas_mem_browse_wrap"))({
				layout = {sizing = {clay.SizingGrow({max = avail_w}), clay.SizingGrow()}, padding = clay.PaddingAll(pu(SP_4)), childGap = pu(SP_2), layoutDirection = .TopToBottom},
			}) {
				atlas_tab_memory_browse(content_w)
			}
		} else {
			if clay.UI(atlas_scroll_id(view))({
				layout = {sizing = {clay.SizingGrow({max = avail_w}), clay.SizingGrow()}, padding = clay.PaddingAll(pu(SP_4)), childGap = pu(SP_3), layoutDirection = .TopToBottom},
				clip = {vertical = true, childOffset = clay.GetScrollOffset()},
			}) {
				switch view {
				case .Inbox:          atlas_tab_inbox(content_w)
				case .Memory:         atlas_tab_memory(content_w)
				case .Skills_Rules:   atlas_tab_skills_rules(content_w)
				case .Mods:           atlas_tab_mods(content_w)
				case .Jobs:           atlas_tab_jobs(content_w)
				case .History_Safety: atlas_tab_history_safety(content_w)
				}
			}
		}
	}
}

atlas_notes_warning :: proc(avail_w: f32) {
	msg := core.agent_prompt_warning()
	if msg == "" do return
	th := theme()
	label := "Set up Deckhand…"
	bw := text_w(label, FONT_UI_SMALL) + px(2 * SP_2)
	if clay.UI(clay.ID("atlas_notes_line"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(ROW_H))}, padding = {pu(SP_3), pu(SP_2), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
		backgroundColor = cc(with_alpha(th.waiting, 0.12)),
		border = {color = cc(th.border), width = {bottom = pu(core.BORDER_W)}},
	}) {
		clay.TextDynamic(clip(msg, max(px(40), avail_w - px(2 * SP_3 + SP_2) - bw), FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
		spacer()
		atlas_pill_btn(clay.ID("atlas_notes"), label, {what = .Notes})
	}
}

// ---- Tab 2: Inbox (Calm, Decision-Ready Cards) ----

@(private = "file")
atlas_prop_is_loaded :: proc(p: Atlas_Proposal_Row) -> bool {
	if p.override_target == "loaded" do return true
	if p.override_target == "recall" do return false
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

atlas_prop_effective_file :: proc(p: Atlas_Proposal_Row) -> string {
	// When no local override is active, trust core's exact target_file directly.
	if p.override_target == "" && p.target_file != "" {
		return p.target_file
	}
	if p.kind == "memory" {
		raw := p.override_target != "" ? p.override_target : p.mem_target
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
atlas_prop_effective_delivery :: proc(p: Atlas_Proposal_Row) -> string {
	if !p.broad_projects && !p.broad_harness && p.override_target == "" && p.delivery != "" {
		return p.delivery
	}
	eff_projects := p.broad_projects ? "" : p.scope_projects
	eff_harnesses := p.broad_harness ? "" : p.scope_harnesses
	switch p.kind {
	case "memory":
		scope_s := atlas_prop_scope_phrase(eff_projects, eff_harnesses, p.scope_models, pi_only = false)
		if atlas_prop_is_loaded(p) {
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

@(private = "file")
atlas_proposal_card :: proc(p: Atlas_Proposal_Row, i: int, w: f32, selected: bool, expanded: bool) {
	th := theme()
	inner_w := max(px(80), w - px(2 * SP_3))

	// Show a compact kind pill only for rarer kinds (Skill, pi policy); memory notes stay clean plain text.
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

	if clay.UI(clay.ID("atlas_prop", u32(i)))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_3)), childGap = pu(SP_2), layoutDirection = .TopToBottom},
		backgroundColor = cc(selected ? mix(th.bg_elevated, th.accent, 0.06) : th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(border_col), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
	}) {
		// 1. Title + optional Pattern / rarer-kind pill + relative age
		if clay.UI(clay.ID("atlas_prop_hdr", u32(i)))({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			if p.is_pattern {
				atlas_badge("Pattern", th.accent)
			}
			if rare_pill != "" {
				atlas_badge(rare_pill, rare_col)
			}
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

		// 2. Why + recurrence line ("… · came up in N sessions")
		why_line := p.why
		if p.seen_sessions > 1 {
			if why_line != "" {
				why_line = fmt.tprintf("%s · came up in %d sessions", why_line, p.seen_sessions)
			} else {
				why_line = fmt.tprintf("Came up in %d sessions", p.seen_sessions)
			}
		}
		if why_line != "" {
			why_w, _ := wrap_clip(why_line, inner_w, expanded ? 6 : 2, FONT_UI_SMALL)
			clay.TextDynamic(why_w, {textColor = cc(th.text_secondary), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
		}

		// 3. Consequence line (plain-English delivery sentence)
		delivery_s := atlas_prop_effective_delivery(p)
		if delivery_s != "" {
			del_w, _ := wrap_clip(delivery_s, inner_w, expanded ? 4 : 2, FONT_UI_SMALL)
			clay.TextDynamic(del_w, {textColor = cc(th.text), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
		}

		// 3b. Ownership & stale notes for additive skill edits
		if is_skill_patch {
			if p.skill_created_by == "user" {
				clay.Text("You wrote this skill", txt(th.waiting, FONT_UI_SMALL))
			}
			if !patch_disabled && p.stale {
				atlas_wrap_text("Skill updated since proposed — showing fresh diff against current body.", inner_w, th.waiting, 2)
			}
		}

		// 4. Inline warning / replaces line (visible even when collapsed so user is never blind)
		is_loaded := p.kind == "memory" && atlas_prop_is_loaded(p)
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

		// Expanded details behind Enter (or clicking header / "Enter for details")
		if expanded {
			eff_file := atlas_prop_effective_file(p)
			eff_cap := is_loaded ? (p.loaded_capacity_note != "" ? p.loaded_capacity_note : p.capacity_note) : ""

			// 1. Diff & file readout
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
				if is_skill_patch {
					file_hdr = fmt.tprintf("Additive edit to %s:", eff_file)
				} else {
					file_hdr = fmt.tprintf("Draft skill added to %s:", eff_file)
				}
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
				cap_w, _ := wrap_clip(eff_cap, inner_w, 2, FONT_UI_SMALL)
				clay.TextDynamic(cap_w, {textColor = cc(cap_full ? th.waiting : th.text_muted), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
			}

			// Preview box (- old / + new when Loaded supersede; strictly + lines when Recall/add)
			prev_s := ""
			if p.kind == "memory" {
				if is_loaded {
					prev_s = p.loaded_preview != "" ? p.loaded_preview : p.preview
				} else {
					// Strip any "- " lines when effective target is Recall ("Only when relevant").
					raw_prev := p.preview
					if raw_prev != "" {
						pb := strings.builder_make(context.temp_allocator)
						rem := raw_prev
						for ln in strings.split_lines_iterator(&rem) {
							if strings.has_prefix(ln, "- ") do continue
							if strings.builder_len(pb) > 0 do strings.write_byte(&pb, '\n')
							strings.write_string(&pb, ln)
						}
						prev_s = strings.to_string(pb)
					}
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
						wrapped, _ := wrap_clip(ln, max(px(60), inner_w - px(2 * SP_2)), max_vis, FONT_UI_SMALL)
						clay.TextDynamic(wrapped, {textColor = cc(col), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
					}
				}
			}

			// Policy check summary (if policy)
			if p.kind == "policy" {
				chk := p.live_check_summary != "" ? p.live_check_summary : p.check_summary
				if chk == "" do chk = "Not enough recent sessions to check yet."
				chk_w, _ := wrap_clip(fmt.tprintf("Past sessions: %s", chk), inner_w, 3, FONT_UI_SMALL)
				clay.TextDynamic(chk_w, {textColor = cc(th.text_muted), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
			}

			// 2. Reassurance line
			atlas_wrap_text("Starts with each agent's next session. Undo in History & Safety.", inner_w, th.text_muted, 2)

			// 3. Plain-English controls
			if p.kind == "memory" {
				// When agents see it: (•) Every session vs ( ) Only when relevant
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

			// Where: Only <project> vs All projects (plus optional Agent narrow toggle) — not shown for in-place skill edits or subagent profiles.
			if !is_skill_patch && p.kind != "subagent_profile" && p.kind != "customization" {
				if p.scope_projects != "" {
					proj_lbl := atlas_prop_short_projects(p.scope_projects)
					p_only := clip(!p.broad_projects ? fmt.tprintf("• Only %s", proj_lbl) : fmt.tprintf("Only %s", proj_lbl), max(px(60), inner_w - px(2 * SP_2)), FONT_UI_SMALL)
					p_all := p.broad_projects ? "• All projects" : "All projects"
					show_sug := p.suggested_scope == "global" && !p.broad_projects
					ws_arr := [4]f32{text_w("Where:", FONT_UI_SMALL), atlas_pill_w(p_only), atlas_pill_w(p_all), text_w("(suggested: All projects)", FONT_UI_SMALL)}
					n_ws := show_sug ? 4 : 3
					for r in ui_flow_rows(ws_arr[:n_ws], inner_w, px(SP_2)) {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
							for idx in r[0] ..< r[1] {
								switch idx {
								case 0: clay.Text("Where:", txt_single(th.text_secondary, FONT_UI_SMALL))
								case 1: atlas_pill_btn(clay.ID("atlas_prop_sc_proj", u32(i)), p_only, {what = .Proposal_Scope_Project, idx = i}, active = !p.broad_projects)
								case 2: atlas_pill_btn(clay.ID("atlas_prop_sc_all", u32(i)), p_all, {what = .Proposal_Scope_All, idx = i}, active = p.broad_projects)
								case 3: clay.Text("(suggested: All projects)", txt_single(th.text_muted, FONT_UI_SMALL))
								}
							}
						}
					}
				} else {
					clay.Text("Where: All projects", txt_single(th.text_secondary, FONT_UI_SMALL))
				}

				if p.kind != "policy" && p.scope_harnesses != "" {
					hlbl := clip(p.broad_harness ? fmt.tprintf("All agents (narrow to %s)", p.scope_harnesses) : fmt.tprintf("Only %s (broaden to all)", p.scope_harnesses), max(px(60), inner_w - px(2 * SP_2)), FONT_UI_SMALL)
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

			// 4. Full exception details (conflict_note & similar_to — no duplicated prefixes)
			if eff_conflict != "" {
				cw, _ := wrap_clip(atlas_warn_line(eff_conflict), inner_w, 6, FONT_UI_SMALL)
				clay.TextDynamic(cw, {textColor = cc(p.target_locked ? th.error : th.waiting), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
			}
			if p.similar_to != "" {
				sw, _ := wrap_clip(atlas_warn_line(p.similar_to), inner_w, 6, FONT_UI_SMALL)
				clay.TextDynamic(sw, {textColor = cc(th.waiting), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
			}
		}

		// 5. Action row: [Turn on A] [Dismiss D] [Not now X]  ...  Enter for details
		det_lbl := expanded ? "Enter to hide details" : "Enter for details"
		det_w := text_w(det_lbl, FONT_UI_SMALL) + px(2 * SP_1)
		act_ws := make([dynamic]f32, 0, 4, context.temp_allocator)
		if p.mutating {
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
						det_hov := atlas_hovered({what = .Proposal_Toggle_Details, idx = i})
						if clay.UI(det_id)({
							layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(TAB_H - 4))}, padding = {pu(SP_1), pu(SP_1), 0, 0}, childAlignment = {y = .Center}},
							backgroundColor = det_hov ? cc(mix(th.bg_elevated, th.text, TINT_BUTTON)) : clay.Color{},
							cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
						}) {
							clay.TextDynamic(det_lbl, txt_single(det_hov ? th.text : th.text_muted, FONT_UI_SMALL))
						}
					} else if p.mutating {
						atlas_updating_label()
					} else {
						switch idx {
						case 0:
							if patch_disabled {
								if clay.UI()({
									layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(TAB_H - 4))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
									backgroundColor = cc(th.bg_app),
									cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
									border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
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

@(private = "file")
atlas_tab_inbox :: proc(w: f32) {
	th := theme()
	ov := &atlas_page.overview

	pending_props := len(atlas_page.proposals)
	pending_mods := 0
	for m in atlas_page.mods do if atlas_mod_is_pending(m) do pending_mods += 1
	pending_rules := 0
	for p in atlas_page.rule_proposals do if p.status == "pending" do pending_rules += 1
	total_queue := pending_props + pending_mods + pending_rules

	// Header row
	inbox_any_initial_loading := (!atlas_page.prop_loaded && atlas_page.prop_load.loading) ||
		(!atlas_page.rules_loaded && atlas_page.rules_load.loading) ||
		(!atlas_page.mods_loaded && atlas_page.mods_load.loading)
	inbox_any_initial_err := (!atlas_page.prop_loaded && atlas_page.prop_load.err != "") ||
		(!atlas_page.rules_loaded && atlas_page.rules_load.err != "") ||
		(!atlas_page.mods_loaded && atlas_page.mods_load.err != "")
	inbox_header_loading := (atlas_page.prop_loaded && atlas_load_show_header(atlas_page.prop_load)) ||
		(atlas_page.rules_loaded && atlas_load_show_header(atlas_page.rules_load)) ||
		(atlas_page.mods_loaded && atlas_load_show_header(atlas_page.mods_load)) ||
		(ov.loaded && atlas_load_show_header(atlas_page.ov_load))
	{
		synth_lbl := (ov.synthesis_active || atlas_op_in_flight(.Synthesis_Run)) ? "Checking patterns…" : "Check patterns"
		rev_lbl := atlas_op_in_flight(.Review_Run) ? "Reviewing…" : "Review now"
		hdr_left_w := text_w("Inbox", WEIGHT_BOLD)
		if total_queue > 0 do hdr_left_w += px(SP_2) + atlas_badge_w(fmt.tprintf("%d waiting", total_queue))
		if (total_queue > 0 || !inbox_any_initial_loading) && inbox_header_loading do hdr_left_w += px(SP_2) + text_w("Loading…", FONT_UI_SMALL)
		hdr_right_w := atlas_pill_w("Refresh")
		if state.settings.atlas_learns do hdr_right_w += atlas_pill_w(synth_lbl) + atlas_pill_w(rev_lbl) + px(2 * SP_2)
		if hdr_left_w + hdr_right_w + px(SP_2) <= w {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.Text("Inbox", txt_single(th.text, WEIGHT_BOLD))
				if total_queue > 0 {
					atlas_badge(fmt.tprintf("%d waiting", total_queue), th.waiting)
				}
				if (total_queue > 0 || !inbox_any_initial_loading) && inbox_header_loading {
					clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
				}
				spacer()
				if state.settings.atlas_learns {
					atlas_pill_btn(clay.ID("atlas_inb_synth"), synth_lbl, {what = .Synthesis_Run})
					atlas_pill_btn(clay.ID("atlas_inb_review"), rev_lbl, {what = .Review_Run})
				}
				atlas_pill_btn(clay.ID("atlas_inbox_refresh"), "Refresh", {what = .Ledger_Refresh})
			}
		} else {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.Text("Inbox", txt_single(th.text, WEIGHT_BOLD))
				if total_queue > 0 {
					atlas_badge(fmt.tprintf("%d waiting", total_queue), th.waiting)
				}
				if (total_queue > 0 || !inbox_any_initial_loading) && inbox_header_loading {
					clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
				}
			}
			bws := make([dynamic]f32, 0, 3, context.temp_allocator)
			if state.settings.atlas_learns {
				append(&bws, atlas_pill_w(synth_lbl), atlas_pill_w(rev_lbl))
			}
			append(&bws, atlas_pill_w("Refresh"))
			for r in ui_flow_rows(bws[:], w, px(SP_2)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if state.settings.atlas_learns {
							switch idx {
							case 0: atlas_pill_btn(clay.ID("atlas_inb_synth"), synth_lbl, {what = .Synthesis_Run})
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
	if atlas_page.ov_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load Atlas overview: %s — click Refresh to retry.", atlas_page.ov_load.err), w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
	}
	if atlas_page.prop_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load proposals: %s — click Refresh to retry.", atlas_page.prop_load.err), w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
	}
	if atlas_page.rules_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load tracked rules: %s — click Refresh to retry.", atlas_page.rules_load.err), w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
	}
	if atlas_page.mods_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load mods: %s — click Refresh to retry.", atlas_page.mods_load.err), w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
	}

	// Exception banner ONLY when a circuit breaker tripped or learning/mods is paused
	if ov.rev_tripped || state.settings.learning_paused {
		if clay.UI(clay.ID("atlas_inb_exc_learn"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_2), childAlignment = {y = .Center}},
			backgroundColor = cc(with_alpha(th.error, 0.12)),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(th.error), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			rev_undo_tripped := ov.rev_total >= 5 && ov.rev_undo_rate > 0.30
			msg: string
			if rev_undo_tripped {
				msg = fmt.tprintf("Learning paused automatically: %d of %d recent changes were undone.", ov.rev_reverted, ov.rev_total)
			} else if ov.rev_dismiss_tripped {
				msg = fmt.tprintf("Learning paused automatically: %d of %d recent Inbox proposals were dismissed.", ov.rev_dismiss_dismissed, ov.rev_dismiss_decided)
			} else if ov.rev_tripped {
				msg = fmt.tprintf("Learning paused automatically: %d of %d recent changes were undone.", ov.rev_reverted, ov.rev_total)
			} else {
				msg = "Atlas learning is paused."
			}
			clay.TextDynamic(clip(msg, max(px(80), w - px(160)), FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
			spacer()
			atlas_pill_btn(clay.ID("atlas_inb_res_learn"), "Resume Learning", {what = .Resume_Learning}, active = true, warn = true)
		}
	}
	if ov.mod_tripped || state.settings.mods_paused {
		if clay.UI(clay.ID("atlas_inb_exc_mods"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_2), childAlignment = {y = .Center}},
			backgroundColor = cc(with_alpha(th.error, 0.12)),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(th.error), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			msg := ov.mod_tripped ? fmt.tprintf("Lua mods paused automatically: %d of %d recent changes were undone.", ov.mod_reverted, ov.mod_total) : "Lua mods are paused."
			clay.TextDynamic(clip(msg, max(px(80), w - px(160)), FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
			spacer()
			atlas_pill_btn(clay.ID("atlas_inb_res_mods"), "Resume Mods", {what = .Resume_Mods}, active = true, warn = true)
		}
	}

	// Calm empty state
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
			border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			if !state.settings.atlas_learns {
				clay.Text("Atlas learns is off", txt(th.text, WEIGHT_BOLD))
				expl, _ := wrap_clip("When turned on, Deckhand watches your pi, Claude Code, and Codex sessions locally and sends a redacted summary to your chosen review model after a session ends. Nothing changes how your agents behave without your say-so here in the Inbox (unless you set a Safety Dial to Free), and every change has one-click Undo.", max(px(160), w - px(2 * SP_4)), 5, FONT_UI_SMALL)
				clay.TextDynamic(expl, {textColor = cc(th.text_secondary), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
				atlas_pill_btn(clay.ID("atlas_inb_enable"), "Turn on Atlas learns", {what = .Atlas_Learns}, active = true)
			} else {
				empty_title := ov.budget_sessions_24h > 0 ? fmt.tprintf("Reviewed %d %s today · nothing waiting", ov.budget_sessions_24h, ov.budget_sessions_24h == 1 ? "session" : "sessions") : "Nothing waiting for review."
				atlas_wrap_text(empty_title, w - px(2 * SP_4), th.text, 2, WEIGHT_BOLD)
				atlas_wrap_text("Suggestions for memory notes, skills, project rules, and pi safety checks will appear here for your approval.", w - px(2 * SP_4), th.text_muted, 3)
			}
		}
		atlas_weekly_learned_section(w)
		return
	}

	// 1. Staged proposals (memory notes, skills, pi safety checks) — capped to 40 visible cards per page for 120 FPS Clay layout.
	vis_limit := max(ATLAS_INBOX_PAGE_SIZE, atlas_page.inbox_visible_limit)
	vis_props := min(len(atlas_page.proposals), vis_limit)
	for i in 0 ..< vis_props {
		p := atlas_page.proposals[i]
		atlas_proposal_card(p, i, w, i == atlas_page.inbox_selected, i == atlas_page.inbox_expanded)
	}
	if len(atlas_page.proposals) > vis_props {
		rem := len(atlas_page.proposals) - vis_props
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {0, 0, pu(SP_1), pu(SP_1)}, childAlignment = {x = .Center, y = .Center}}}) {
			atlas_pill_btn(clay.ID("atlas_inb_more"), fmt.tprintf("Show more (%d remaining)", rem), {what = .Inbox_Show_More})
		}
	}

	// 2. Pending Instruction Rules
	if pending_rules > 0 {
		clay.Text("Project Rules", txt(th.text_secondary, WEIGHT_BOLD))
		for p, i in atlas_page.rule_proposals {
			if p.status != "pending" do continue
			atlas_rule_proposal_card(p, i, w, "inb")
		}
	}

	// 3. Pending Lua Mods
	if pending_mods > 0 {
		clay.Text("Lua Mods", txt(th.text_secondary, WEIGHT_BOLD))
		for m, i in atlas_page.mods {
			if !atlas_mod_is_pending(m) do continue
			atlas_mod_card(m, i, w, "inb")
		}
	}

	// 4. Weekly auto-learned Recall digest with 1-click Undo
	atlas_weekly_learned_section(w)
}

@(private = "file")
atlas_weekly_learned_section :: proc(w: f32) {
	ov := &atlas_page.overview
	if len(ov.weekly_learned) == 0 do return
	th := theme()
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {0, 0, pu(SP_2), 0}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Learned this week", txt(th.text_secondary, WEIGHT_BOLD))
		atlas_badge(fmt.tprintf("%d", len(ov.weekly_learned)), th.accent)
		clay.Text("Recall notes auto-saved from your typed lessons", txt(th.text_muted, FONT_UI_SMALL))
	}
	for wl, i in ov.weekly_learned {
		if clay.UI(clay.ID("atlas_wl", u32(i)))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
			backgroundColor = cc(th.bg_elevated),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				atlas_badge(wl.kind != "" ? wl.kind : "lesson", th.accent)
				if wl.project != "" {
					atlas_badge(wl.project, th.text_muted)
				}
				clay.TextDynamic(clip(wl.text, max(px(80), w - px(240)), FONT_UI_SMALL), txt(th.text, FONT_UI_SMALL))
				spacer()
				if wl.ts > 0 {
					clay.TextDynamic(atlas_rel_ts(wl.ts), txt_single(th.text_muted, FONT_UI_SMALL))
				}
				if wl.id != "" || wl.change_id > 0 {
					atlas_pill_btn(clay.ID("atlas_wl_undo", u32(i)), wl.mutating ? "Updating…" : "Undo", {what = .Weekly_Learned_Undo, idx = i}, active = !wl.mutating)
				}
			}
			if wl.why != "" {
				clay.TextDynamic(clip(wl.why, max(px(80), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
			}
		}
	}
}

// ---- Tab 3: Memory ----

@(private = "file")
atlas_mem_cap_meter :: proc(label: string, used, cap: int, meter_w: f32) {
	th := theme()
	c := cap > 0 ? cap : 1
	pct := clamp(f32(used) / f32(c), 0, 1)
	bar_col := pct >= 0.9 ? th.error : (pct >= 0.75 ? th.waiting : th.accent)
	inner_w := max(px(40), meter_w - px(2 * SP_2))
	cnt_s := fmt.tprintf("%s / %s", atlas_fmt_commas(used), atlas_fmt_commas(cap))
	cnt_w := min(text_w(cnt_s, FONT_UI_SMALL), inner_w * 0.45)
	lbl_w := max(px(24), inner_w - cnt_w - px(SP_2))
	if clay.UI()({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}, childGap = pu(SP_1), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
	}) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			clay.TextDynamic(clip(label, lbl_w, FONT_UI_SMALL), txt_single(th.text, FONT_UI_SMALL))
			spacer()
			clay.TextDynamic(clip(cnt_s, cnt_w, FONT_UI_SMALL), txt_single(pct >= 0.9 ? th.error : th.text_muted, FONT_UI_SMALL))
		}
		bar_w := max(px(40), meter_w - px(2 * SP_2))
		fill_w := bar_w * pct
		if clay.UI()({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(4))}},
			backgroundColor = cc(th.bg_app),
			cornerRadius = clay.CornerRadiusAll(px(2)),
		}) {
			if fill_w > 0.5 {
				if clay.UI()({
					layout = {sizing = {clay.SizingFixed(fill_w), clay.SizingGrow()}},
					backgroundColor = cc(bar_col),
					cornerRadius = clay.CornerRadiusAll(px(2)),
				}) {}
			}
		}
	}
}

@(private = "file")
atlas_mem_mode_bar :: proc(w: f32) {
	th := theme()
	entries_s := fmt.tprintf("%d entries", atlas_page.mem_total)
	show_loading := atlas_page.mem_mode == .Browse && atlas_page.mem_browse_loaded && atlas_load_show_header(atlas_page.mem_browse_load)
	top_ws := make([dynamic]f32, 0, 5, context.temp_allocator)
	append(&top_ws, atlas_pill_w("What Atlas knows"), atlas_pill_w("Search"))
	if show_loading do append(&top_ws, text_w("Loading…", FONT_UI_SMALL))
	if atlas_page.mem_mode == .Browse do append(&top_ws, text_w(entries_s, FONT_UI_SMALL))
	append(&top_ws, atlas_pill_w("Refresh"))

	// Check if everything (modes + browse filters + right side) fits cleanly on one row.
	browse_filters_w := px(SP_2) + atlas_pill_w("All") + px(SP_2) + atlas_pill_w("Every session") + px(SP_2) + atlas_pill_w("Only when relevant")
	tot_top: f32 = 0
	for tw, ti in top_ws {
		tot_top += (ti > 0 ? px(SP_2) : 0) + tw
	}
	one_row := atlas_page.mem_mode == .Browse && (tot_top + px(SP_2) + browse_filters_w <= w)

	if one_row {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			atlas_pill_btn(clay.ID("atlas_mem_mode_browse"), "What Atlas knows", {what = .Mem_Mode_Browse}, active = atlas_page.mem_mode == .Browse)
			atlas_pill_btn(clay.ID("atlas_mem_mode_search"), "Search", {what = .Mem_Mode_Search}, active = atlas_page.mem_mode == .Search)
			if clay.UI()({layout = {sizing = {clay.SizingFixed(px(SP_2)), clay.SizingFixed(1)}}}) {}
			atlas_pill_btn(clay.ID("atlas_mem_f_all"), "All", {what = .Mem_Filter_All}, active = atlas_page.mem_filter == .All)
			atlas_pill_btn(clay.ID("atlas_mem_f_loaded"), "Every session", {what = .Mem_Filter_Loaded}, active = atlas_page.mem_filter == .Loaded)
			atlas_pill_btn(clay.ID("atlas_mem_f_recall"), "Only when relevant", {what = .Mem_Filter_Recall}, active = atlas_page.mem_filter == .Recall)
			spacer()
			if show_loading do clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
			clay.TextDynamic(entries_s, txt_single(th.text_muted, FONT_UI_SMALL))
			atlas_pill_btn(clay.ID("atlas_mem_refresh"), "Refresh", {what = .Ledger_Refresh})
		}
		return
	}

	top_rows := ui_flow_rows(top_ws[:], w, px(SP_2))
	for r in top_rows {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			for idx in r[0] ..< r[1] {
				if idx == 0 {
					atlas_pill_btn(clay.ID("atlas_mem_mode_browse"), "What Atlas knows", {what = .Mem_Mode_Browse}, active = atlas_page.mem_mode == .Browse)
				} else if idx == 1 {
					atlas_pill_btn(clay.ID("atlas_mem_mode_search"), "Search", {what = .Mem_Mode_Search}, active = atlas_page.mem_mode == .Search)
				} else {
					if idx == 2 && len(top_rows) == 1 do spacer()
					k := idx - 2
					if show_loading {
						if k == 0 {
							clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
							continue
						}
						k -= 1
					}
					if atlas_page.mem_mode == .Browse {
						if k == 0 {
							clay.TextDynamic(entries_s, txt_single(th.text_muted, FONT_UI_SMALL))
							continue
						}
						k -= 1
					}
					atlas_pill_btn(clay.ID("atlas_mem_refresh"), "Refresh", {what = .Ledger_Refresh})
				}
			}
		}
	}
	if atlas_page.mem_mode == .Browse {
		fws := [3]f32{atlas_pill_w("All"), atlas_pill_w("Every session"), atlas_pill_w("Only when relevant")}
		for r in ui_flow_rows(fws[:], w, px(SP_2)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					switch idx {
					case 0: atlas_pill_btn(clay.ID("atlas_mem_f_all"), "All", {what = .Mem_Filter_All}, active = atlas_page.mem_filter == .All)
					case 1: atlas_pill_btn(clay.ID("atlas_mem_f_loaded"), "Every session", {what = .Mem_Filter_Loaded}, active = atlas_page.mem_filter == .Loaded)
					case 2: atlas_pill_btn(clay.ID("atlas_mem_f_recall"), "Only when relevant", {what = .Mem_Filter_Recall}, active = atlas_page.mem_filter == .Recall)
					}
				}
			}
		}
	}
}

@(private = "file")
atlas_tab_memory_browse :: proc(w: f32) {
	th := theme()
	atlas_mem_mode_bar(w)

	// Compact capacity meters for User profile (1,500) and Long-term memory (4,000)
	user_cap := atlas_page.mem_user_cap > 0 ? atlas_page.mem_user_cap : core.MEMORY_USER_CAP
	mem_cap := atlas_page.mem_memory_cap > 0 ? atlas_page.mem_memory_cap : core.MEMORY_MEMORY_CAP
	stack_meters := w < px(540)
	meter_w := stack_meters ? max(px(120), w) : max(px(120), (w - px(SP_2)) * 0.5)
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), layoutDirection = stack_meters ? .TopToBottom : .LeftToRight}}) {
		atlas_mem_cap_meter("User profile (USER.md)", atlas_page.mem_user_used, user_cap, meter_w)
		atlas_mem_cap_meter("Long-term memory (MEMORY.md)", atlas_page.mem_memory_used, mem_cap, meter_w)
	}

	if atlas_page.ov_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load Atlas overview: %s — click Refresh to retry.", atlas_page.ov_load.err), w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
	}
	if atlas_page.mem_browse_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load memory entries: %s — click Refresh to retry.", atlas_page.mem_browse_load.err), w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
	}

	// Virtualized fixed-height single-line list (uses core.files_visible so 5,000 rows render <= 40 elements)
	rows := atlas_page.mem_rows[:]
	n := len(rows)
	if d := clay.GetElementData(clay.ID("atlas_mem_list")); d.found && d.boundingBox.height > 1 {
		atlas_page.mem_view_h = d.boundingBox.height / app.dpi
	}
	if atlas_page.mem_view_h <= 0 do atlas_page.mem_view_h = 360

	first, last, sc := core.files_visible(n, atlas_page.mem_scroll, atlas_page.mem_view_h, ATLAS_MEM_ROW_H)
	atlas_page.mem_scroll = sc
	atlas_page.mem_first = first
	atlas_page.mem_last = last
	offset := sc - f32(first) * ATLAS_MEM_ROW_H
	total_h := f32(n) * ATLAS_MEM_ROW_H
	overflow := total_h > atlas_page.mem_view_h
	row_w := overflow ? max(px(80), w - px(FILES_SCROLL_THUMB + 6)) : w

	if clay.UI(clay.ID("atlas_mem_list"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, childGap = pu(2)},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
	}) {
		if clay.UI(clay.ID("atlas_mem_rows"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom},
			clip = {vertical = true, childOffset = {0, -px(offset)}},
		}) {
			if n == 0 {
				if !atlas_page.mem_browse_loaded && atlas_page.mem_browse_load.loading {
					if clay.UI()({
						layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, padding = clay.PaddingAll(pu(SP_4)), childAlignment = {x = .Center, y = .Center}},
					}) {
						clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
					}
				} else if !atlas_page.mem_browse_loaded && atlas_page.mem_browse_load.err != "" {
					// Error already shown above; do not show empty-state copy.
				} else {
					if clay.UI()({
						layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, padding = clay.PaddingAll(pu(SP_4)), childAlignment = {x = .Center, y = .Center}},
					}) {
						atlas_wrap_text("No memory entries yet. Atlas will show what it remembers here.", row_w - px(2 * SP_4), th.text_muted, 3)
					}
				}
			}
			for k in first ..< last {
				slot := k - first
				row := rows[k]
				rid := clay.ID("atlas_mem_row", u32(slot))
				switch row.kind {
				case .Header:
					if clay.UI(rid)({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(ATLAS_MEM_ROW_H))}, padding = {pu(SP_3), pu(SP_3), 0, 0}, childAlignment = {y = .Center}},
						backgroundColor = cc(th.bg_panel),
					}) {
						clay.TextDynamic(row.label, txt_single(th.text_secondary, WEIGHT_BOLD))
					}
				case .Load_More:
					hov := atlas_hovered({what = .Mem_Load_More})
					lm_lbl := (atlas_page.mem_browse_load.loading && !atlas_page.mem_browse_req.reset && !atlas_page.mem_browse_req.staged) ? "Loading more…" : row.label
					if clay.UI(rid)({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(ATLAS_MEM_ROW_H))}, padding = {pu(SP_3), pu(SP_3), 0, 0}, childAlignment = {x = .Center, y = .Center}},
						backgroundColor = cc(hov ? mix(th.bg_elevated, th.text, TINT_BUTTON_HOVER) : th.bg_elevated),
					}) {
						clay.TextDynamic(lm_lbl, txt_single(th.accent, FONT_UI_SMALL))
					}
				case .Entry:
					it := atlas_page.mem_items[row.item_idx]
					selected := it.id == atlas_page.mem_selected_id
					hov := atlas_hovered({what = .Mem_Row_Select, idx = row.item_idx})
					bg := selected ? mix(th.bg_elevated, th.accent, 0.16) : (hov ? mix(th.bg_elevated, th.text, TINT_BUTTON_HOVER) : th.bg_elevated)
					if clay.UI(rid)({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(ATLAS_MEM_ROW_H))}, padding = {pu(SP_3), pu(SP_3), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
						backgroundColor = cc(bg),
					}) {
						atlas_badge(it.kind != "" ? it.kind : "fact", it.tier == "loaded" ? th.accent : th.text_muted)
						if it.locked {
							atlas_badge("locked", th.waiting)
						}
						txt_w := max(px(60), row_w - px(250))
						clay.TextDynamic(clip(it.preview, txt_w, FONT_UI_SMALL), txt(selected ? th.text : th.text_secondary, FONT_UI_SMALL))
						spacer()
						if it.project != "" {
							clay.TextDynamic(clip(it.project, px(90), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
						}
						clay.TextDynamic(it.source, txt_single(th.text_muted, FONT_UI_SMALL))
					}
				}
			}
		}
		if overflow {
			h := max(atlas_page.mem_view_h * atlas_page.mem_view_h / total_h, 24)
			y := (atlas_page.mem_view_h - h) * sc / max(total_h - atlas_page.mem_view_h, 1)
			if clay.UI()({layout = {sizing = {clay.SizingFixed(px(FILES_SCROLL_THUMB)), clay.SizingGrow()}, layoutDirection = .TopToBottom}}) {
				gap(y)
				if clay.UI(clay.ID("atlas_mem_thumb"))({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(h))}},
					backgroundColor = cc(with_alpha(th.text_muted, 0.6)),
					cornerRadius = clay.CornerRadiusAll(px(FILES_SCROLL_THUMB / 2)),
				}) {}
			}
		}
	}

	// Bottom detail pane for the selected row (never expands rows inline; fits cleanly when buttons wrap)
	if clay.UI(clay.ID("atlas_mem_detail"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit({min = px(ATLAS_MEM_DETAIL_H)})}, padding = clay.PaddingAll(pu(SP_3)), childGap = pu(SP_2), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_panel),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
	}) {
		it, has_sel := atlas_memory_selected_item()
		if !has_sel {
			atlas_wrap_text("Select a memory entry above to inspect or manage it.", w - px(2 * SP_3), th.text_muted, 2)
		} else {
			inner_w := max(px(80), w - px(2 * SP_3))
			kind_lbl := it.kind != "" ? it.kind : "fact"
			src_lbl := fmt.tprintf("src:%s", it.source != "" ? it.source : "agent")
			proj_lbl := it.project != "" ? clip(it.project, max(px(60), inner_w * 0.35), FONT_UI_SMALL) : ""
			loc_s := clip(fmt.tprintf("%s:%d · v%d · %d chars", it.file, it.line, it.version, it.line_chars), max(px(80), inner_w * 0.45), FONT_UI_SMALL)
			hdr_ws := make([dynamic]f32, 0, 5, context.temp_allocator)
			append(&hdr_ws, atlas_badge_w(kind_lbl), atlas_badge_w(src_lbl))
			if proj_lbl != "" do append(&hdr_ws, atlas_badge_w(proj_lbl))
			if it.locked do append(&hdr_ws, atlas_badge_w("locked"))
			loc_idx := len(hdr_ws)
			append(&hdr_ws, text_w(loc_s, FONT_UI_SMALL))
			hdr_rows := ui_flow_rows(hdr_ws[:], inner_w, px(SP_2))
			for r in hdr_rows {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == 0 {
							atlas_badge(kind_lbl, it.tier == "loaded" ? th.accent : th.text_muted)
						} else if idx == 1 {
							atlas_badge(src_lbl, th.text_muted)
						} else if idx == loc_idx {
							if len(hdr_rows) == 1 do spacer()
							clay.TextDynamic(loc_s, txt_single(th.text_muted, FONT_UI_SMALL))
						} else {
							k := idx - 2
							if proj_lbl != "" {
								if k == 0 {
									atlas_badge(proj_lbl, th.text_muted)
									continue
								}
								k -= 1
							}
							if it.locked do atlas_badge("locked", th.waiting)
						}
					}
				}
			}

			body_wrapped, _ := wrap_clip(it.text, inner_w, 2, FONT_UI_SMALL)
			clay.TextDynamic(body_wrapped, {textColor = cc(th.text), fontId = FONT_UI_SMALL, wrapMode = .Newlines})

			if atlas_page.mem_curate_err != "" {
				atlas_wrap_text(atlas_page.mem_curate_err, inner_w, th.error, 2)
			} else if it.tier == "recall" {
				next_mem := atlas_page.mem_memory_used + it.line_chars
				next_u := atlas_page.mem_user_used + it.line_chars
				cap_preview := fmt.tprintf("Move capacity: Long-term %s → %s / %s · User %s → %s / %s",
					atlas_fmt_commas(atlas_page.mem_memory_used), atlas_fmt_commas(next_mem), atlas_fmt_commas(mem_cap),
					atlas_fmt_commas(atlas_page.mem_user_used), atlas_fmt_commas(next_u), atlas_fmt_commas(user_cap))
				atlas_wrap_text(cap_preview, inner_w, th.text_muted, 2)
			}

			// Action bar: wraps cleanly via ui_flow_rows at narrow widths.
			Mem_Act :: struct {
				id:     clay.ElementId,
				label:  string,
				hit:    Hit_Atlas,
				active: bool,
				warn:   bool,
				is_upd: bool,
			}
			acts := make([dynamic]Mem_Act, 0, 6, context.temp_allocator)
			if it.mutating {
				append(&acts, Mem_Act{label = "Updating…", is_upd = true})
			} else {
				append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_lock"), label = it.locked ? "Unlock" : "Lock", hit = {what = .Mem_Curate_Lock}, active = it.locked})
				if it.tier == "recall" {
					next_mem := atlas_page.mem_memory_used + it.line_chars
					next_u := atlas_page.mem_user_used + it.line_chars
					append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_move_mem"), label = "Move to Long-term", hit = {what = .Mem_Curate_Move_Memory}, warn = next_mem > mem_cap})
					append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_move_user"), label = "Move to User", hit = {what = .Mem_Curate_Move_User}, warn = next_u > user_cap})
				} else {
					append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_move_recall"), label = "Move to Recall", hit = {what = .Mem_Curate_Move_Recall}})
				}
				if !it.locked {
					confirm_armed := atlas_page.mem_forget_confirm_id == it.id && it.id != ""
					if confirm_armed {
						append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_forget"), label = "Confirm forget?", hit = {what = .Mem_Curate_Forget}, active = true, warn = true})
						append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_forget_cancel"), label = "Cancel", hit = {what = .Mem_Curate_Forget_Cancel}})
					} else {
						append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_forget"), label = "Forget", hit = {what = .Mem_Curate_Forget}, warn = true})
					}
				}
			}
			open_idx := len(acts)
			append(&acts, Mem_Act{id = clay.ID("atlas_mem_act_open"), label = "Open in file", hit = {what = .Mem_Open_File}})
			aws := make([]f32, len(acts), context.temp_allocator)
			for a, ai in acts do aws[ai] = atlas_pill_w(a.label)
			act_rows := ui_flow_rows(aws, inner_w, px(SP_2))
			for r in act_rows {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == open_idx && len(act_rows) == 1 do spacer()
						a := acts[idx]
						if a.is_upd {
							atlas_updating_label()
						} else {
							atlas_pill_btn(a.id, a.label, a.hit, active = a.active, warn = a.warn)
						}
					}
				}
			}
		}
	}
}

@(private = "file")
atlas_tab_memory :: proc(w: f32) {
	th := theme()
	ov := &atlas_page.overview
	indexing := atlas_is_indexing()

	atlas_mem_mode_bar(w)

	// Full-width search bar + Search + Rebuild Index
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		focused := state.focus_widget == "atlas_memory_search"
		ui_text_input({
			box_id      = clay.ID("atlas_mem_box"),
			text_id     = clay.ID("atlas_mem_text"),
			field       = &atlas_page.mem_field,
			placeholder = "Search transcripts, memory, skills…",
			focused     = focused,
			height      = ROW_H,
			radius      = RADIUS_MD,
			weight      = FONT_UI_SMALL,
		})
		atlas_pill_btn(clay.ID("atlas_mem_go"), "Search", {what = .Mem_Search_Go}, active = true)
		atlas_pill_btn(clay.ID("atlas_mem_rebuild"), indexing ? "Indexing…" : "Rebuild Index", {what = .Mem_Rebuild}, active = indexing)
	}

	// Quick-open file chips + index stats summary (opens inside Atlas file tabs!)
	{
		qfiles := [4]struct{ label, path: string }{
			{"USER.md", ov.user_md},
			{"MEMORY.md", ov.memory_md},
			{"FORGOTTEN.md", ov.forgotten_md},
			{"prompts/review.md", ov.review_prompt_md},
		}
		stats_s := clip(indexing ? "Indexing…" : ((!ov.loaded && atlas_page.ov_load.loading) ? "Loading…" : fmt.tprintf("%d docs · %d chunks · %s", ov.mem_docs, ov.mem_chunks, atlas_fmt_bytes(ov.mem_db_bytes))), max(px(80), w * 0.45), FONT_UI_SMALL)
		qidxs := make([dynamic]int, 0, 4, context.temp_allocator)
		qws := make([dynamic]f32, 0, 5, context.temp_allocator)
		for qf, qi in qfiles {
			if qf.path == "" do continue
			append(&qidxs, qi)
			append(&qws, atlas_pill_w(qf.label))
		}
		stats_slot := len(qws)
		append(&qws, text_w(stats_s, FONT_UI_SMALL))
		qrows := ui_flow_rows(qws[:], w, px(SP_2))
		for r in qrows {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					if idx == stats_slot {
						if len(qrows) == 1 do spacer()
						clay.TextDynamic(stats_s, txt_single(indexing ? th.accent : th.text_muted, FONT_UI_SMALL))
					} else {
						qi := qidxs[idx]
						atlas_pill_btn(clay.ID("atlas_qfile", u32(qi)), qfiles[qi].label, {what = .Quick_File, idx = qi})
					}
				}
			}
		}
	}

	if atlas_page.ov_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load Atlas overview: %s — click Refresh to retry.", atlas_page.ov_load.err), w, FONT_UI_SMALL), txt_single(th.error, FONT_UI_SMALL))
	}
	hits_vis := atlas_memory_search_hits_visible()
	if hits_vis && atlas_page.mem_note != "" {
		clay.TextDynamic(clip(atlas_page.mem_note, w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
	}
	if atlas_page.mem_search_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not search memory: %s — click Search or Refresh to retry.", atlas_page.mem_search_load.err), w, FONT_UI_SMALL), txt_single(th.error, FONT_UI_SMALL))
	}
	if hits_vis && atlas_load_show_header(atlas_page.mem_search_load) {
		clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
	}
	if !hits_vis {
		if atlas_page.mem_search_load.loading {
			clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		} else if atlas_page.mem_search_load.err != "" {
			// Error already shown above; do not show stale hits or empty-state copy.
		} else {
			atlas_wrap_text("Type a query and press Enter or Search to search Atlas's local memory index.", w, th.text_muted, 3)
		}
		return
	}
	if len(atlas_page.mem_hits) == 0 {
		if atlas_page.mem_search_load.loading {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		} else if atlas_page.mem_search_load.err != "" {
			// Error already shown above; do not show empty-state copy.
		} else {
			clay.Text("No matching memory hits.", txt(th.text_muted, FONT_UI_SMALL))
		}
		return
	}

	for hit, i in atlas_page.mem_hits {
		hid := clay.ID("atlas_mem_hit", u32(i))
		open := atlas_page.mem_open_id == hit.id
		loading_this := atlas_page.mem_open_load.loading && atlas_page.mem_open_req_id == hit.id
		err_this := atlas_page.mem_open_load.err != "" && atlas_page.mem_open_err_id == hit.id
		hov := atlas_hovered({what = .Mem_Hit, idx = i})
		if clay.UI(hid)({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_3)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
			backgroundColor = cc(open || hov ? mix(th.bg_elevated, th.text, TINT_BUTTON_HOVER) : th.bg_elevated),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(open ? th.accent : th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				tag := hit.harness != "" ? hit.harness : hit.kind
				if tag != "" do atlas_badge(tag, th.accent)
				if hit.date != "" do clay.TextDynamic(hit.date, txt_single(th.text_muted, FONT_UI_SMALL))
				spacer()
				clay.TextDynamic(open ? "▾" : "▸", txt_single(th.text_muted, FONT_UI_SMALL))
			}
			if hit.title != "" {
				clay.TextDynamic(clip(hit.title, max(px(60), w - px(2 * SP_3)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
			}
			if hit.excerpt != "" {
				ex, _ := wrap_clip(hit.excerpt, max(px(60), w - px(2 * SP_3)), 3, FONT_UI_SMALL)
				clay.TextDynamic(ex, {textColor = cc(th.text_secondary), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
			}
			if loading_this {
				clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
			} else if err_this {
				clay.TextDynamic(clip(fmt.tprintf("Could not open hit: %s — click to retry.", atlas_page.mem_open_load.err), max(px(60), w - px(2 * SP_3)), FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
			}
			if open && atlas_page.mem_open_body != "" {
				body, _ := wrap_clip(atlas_page.mem_open_body, max(px(60), w - px(2 * SP_3 + 2 * SP_2)), 18, FONT_UI_SMALL)
				if clay.UI()({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2))},
					backgroundColor = cc(th.bg_app),
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					clay.TextDynamic(body, {textColor = cc(th.text), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
				}
			}
		}
	}
}

// ---- Tab 4: Skills & Rules (Applied: Runtime Policies, Skills, and Rules) ----

@(private = "file")
atlas_policy_card :: proc(p: Atlas_Policy_Row, i: int, w: f32) {
	th := theme()
	inner_w := max(px(80), w - px(2 * SP_2))
	scol := p.enabled ? th.done : th.text_muted
	h_disp := p.scope_harnesses != "" ? p.scope_harnesses : "All harnesses"
	scope_txt := atlas_scope_label(p.scope_projects, h_disp, p.scope_models, pi_only = (p.scope_harnesses == "pi"))
	undo_cid := atlas_policy_undo_change_id(p.id)
	kind_badge := p.kind == core.POLICY_KIND_COMMAND_GUARD ? "Command guardrail" : (p.scope_harnesses == "pi" ? "Runtime policy (pi)" : "Runtime policy")

	if clay.UI(clay.ID("atlas_pol", u32(i)))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
	}) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			atlas_badge(kind_badge, th.waiting)
			clay.TextDynamic(clip(atlas_policy_title(p.kind, p.rule), max(px(60), inner_w - px(260)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
			atlas_badge(p.enabled ? "On" : "Off", scol)
			if p.shadow_active {
				atlas_badge("Shadow", th.accent)
			}
			spacer()
			meta := p.kind == core.POLICY_KIND_COMMAND_GUARD ? fmt.tprintf("cap %d/tab", p.max_triggers_per_session) : fmt.tprintf("After %d× · cap %d/tab", p.threshold, p.max_triggers_per_session)
			clay.TextDynamic(meta, txt_single(th.text_muted, FONT_UI_SMALL))
		}
		clay.TextDynamic(clip(fmt.tprintf("Applies to: %s", scope_txt), inner_w, FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
		if p.shadow_summary != "" {
			clay.TextDynamic(clip(fmt.tprintf("Shadow (7d): %s", p.shadow_summary), inner_w, FONT_UI_SMALL), txt(th.accent, FONT_UI_SMALL))
		}
		what_txt, _ := wrap_clip(atlas_policy_what_changes(p.kind, p.threshold, p.rule, p.shadow_active), inner_w, 2, FONT_UI_SMALL)
		clay.TextDynamic(what_txt, {textColor = cc(th.text_muted), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			tog_lbl := p.mutating ? "Updating…" : (p.enabled ? "Turn off" : "Turn on")
			atlas_pill_btn(clay.ID("atlas_pol_tog", u32(i)), tog_lbl, {what = .Policy_Toggle, idx = i}, active = !p.enabled && !p.mutating)
			if undo_cid > 0 {
				atlas_pill_btn(clay.ID("atlas_pol_undo", u32(i)), "Undo", {what = .Policy_Undo, uval = undo_cid})
			}
		}
	}
}

@(private = "file")
atlas_skill_picker_layout :: proc(w: f32, focused_proj: string, for_adopt: bool) {
	th := theme()
	p := &atlas_page.skill_picker
	inner_w := max(px(80), w - px(2 * SP_2))
	q := strings.trim_space(tf_text(&p.filter))
	focused := state.focus_widget == "atlas_skill_proj_filter"
	interactive := atlas_skill_picker_interactive()

	atlas_skill_picker_ensure_visible()
	visible := p.visible[:]
	total_matches := p.visible_total

	if clay.UI(clay.ID("atlas_sk_picker"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_field),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		border = {color = cc(with_alpha(th.accent, 0.55)), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
	}) {
		// Quick scope pills row
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			is_global := len(p.selected) == 0
			atlas_pill_btn(clay.ID("atlas_sk_pick_global"), "Global (all projects)", {what = .Skill_Picker_Global}, active = is_global && interactive)
			if focused_proj != "" {
				is_only_f := len(p.selected) == 1 && p.selected[0] == focused_proj
				atlas_pill_btn(clay.ID("atlas_sk_pick_focused"), clip(fmt.tprintf("Only %s", filepath.base(focused_proj)), max(px(80), inner_w * 0.4), FONT_UI_SMALL), {what = .Skill_Picker_Only_Focused}, active = is_only_f && interactive)
			}
			spacer()
			sel_lbl := is_global ? "All projects" : (len(p.selected) == 1 ? "1 project selected" : fmt.tprintf("%d projects selected", len(p.selected)))
			clay.TextDynamic(sel_lbl, txt_single(th.text_muted, FONT_UI_SMALL))
		}

		// Filter box + Clear pill
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			ui_text_input({
				box_id      = clay.ID("atlas_sk_proj_box"),
				text_id     = clay.ID("atlas_sk_proj_text"),
				field       = &p.filter,
				placeholder = "Filter projects by name or path…",
				focused     = focused,
				height      = ROW_H - 4,
				radius      = RADIUS_SM,
				bg          = th.bg_elevated,
				weight      = FONT_UI_SMALL,
			})
			if q != "" && interactive {
				atlas_pill_btn(clay.ID("atlas_sk_proj_clear"), "Clear", {what = .Skill_Picker_Filter_Clear})
			}
		}

		// Project checklist rows (capped at ATLAS_SKILL_PICKER_MAX_ROWS)
		if len(visible) == 0 {
			clay.Text(len(p.all_options) == 0 ? "No local projects found yet." : "No matching projects.", txt_single(th.text_muted, FONT_UI_SMALL))
		} else {
			for opt, ri in visible {
				hov := interactive && atlas_hovered({what = .Skill_Picker_Toggle_Row, idx = ri})
				bg := opt.selected ? with_alpha(th.accent, hov ? 0.18 : 0.11) : (hov ? mix(th.bg_elevated, th.text, TINT_BUTTON) : th.bg_elevated)
				if clay.UI(clay.ID("atlas_sk_pick_row", u32(ri)))({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}, childGap = pu(SP_1), childAlignment = {y = .Center}},
					backgroundColor = cc(bg),
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					box_lbl := opt.selected ? "☑" : "☐"
					clay.TextDynamic(box_lbl, txt_single(opt.selected ? th.accent : th.text_muted, FONT_UI_SMALL))
					clay.TextDynamic(clip(opt.name, max(px(80), inner_w * 0.35), opt.selected ? WEIGHT_BOLD : FONT_UI_SMALL), txt(interactive ? th.text : th.text_muted, opt.selected ? WEIGHT_BOLD : FONT_UI_SMALL))
					if opt.focused {
						atlas_badge("focused", th.accent)
					} else if opt.open {
						atlas_badge("open", th.done)
					}
					spacer()
					clay.TextDynamic(clip(opt.short_path, max(px(60), inner_w * 0.45), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
				}
			}
		}

		if total_matches > len(visible) {
			atlas_wrap_text(fmt.tprintf("Showing %d of %d matching projects — type to narrow", len(visible), total_matches), inner_w, th.text_muted, 2)
		}

		// Footer actions
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			spacer()
			if for_adopt {
				atlas_pill_btn(clay.ID("atlas_sk_pick_cancel"), "Done", {what = .Skill_Picker_Cancel}, active = interactive)
			} else {
				applying := p.applying || atlas_page.skill_scope_load.loading
				atlas_pill_btn(clay.ID("atlas_sk_pick_cancel"), "Cancel", {what = .Skill_Picker_Cancel})
				atlas_pill_btn(clay.ID("atlas_sk_pick_apply"), applying ? "Applying…" : "Apply", {what = .Skill_Picker_Apply}, active = !applying)
			}
		}
	}
}

@(private = "file")
atlas_skill_card :: proc(sk: Atlas_Skill_Row, i: int, w: f32, ns: string, focused_proj := "") {
	th := theme()
	inner_w := max(px(60), w - px(2 * SP_2))
	is_draft := sk.status == "draft"
	is_archived := sk.status == "archived"
	is_stale := sk.status == "stale"
	scol := is_draft ? th.waiting : (is_stale ? th.waiting : (sk.status == "active" ? th.done : th.text_muted))
	origin_lbl := sk.created_by == "user" ? "User" : "Atlas"
	origin_col := sk.created_by == "user" ? th.accent : th.text_muted
	scope_txt := atlas_scope_label(sk.scope_projects, sk.scope_harnesses, sk.scope_models)
	is_dirty := !is_archived && sk.assets_dirty
	picker_open_here := ns == "sr" && !is_archived && atlas_page.skill_picker.mode == .Deckhand_Skill && atlas_page.skill_picker.skill_name == sk.name
	rm_confirm_here := atlas_page.skill_remove_confirm.active && atlas_page.skill_remove_confirm.kind == "deckhand" && atlas_page.skill_remove_confirm.name == sk.name
	if clay.UI(clay.ID(fmt.tprintf("atlas_%s_sk", ns), u32(i)))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(is_draft || len(sk.shadowed_by) > 0 || is_dirty || sk.scope_invalid ? with_alpha(th.waiting, 0.7) : th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
	}) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			clay.TextDynamic(clip(sk.name, max(px(60), w - px(260)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
			atlas_badge(origin_lbl, origin_col)
			atlas_badge(sk.status != "" ? sk.status : "draft", scol)
			if sk.assets_has_assets {
				fc_lbl := sk.assets_file_count == 1 ? "1 file" : fmt.tprintf("%d files", sk.assets_file_count)
				atlas_badge(fc_lbl, is_dirty ? th.waiting : th.text_muted)
			}
			spacer()
			clay.TextDynamic(fmt.tprintf("Used %d× · v%d", sk.usage_count, sk.version), txt_single(th.text_muted, FONT_UI_SMALL))
		}
		if sk.description != "" {
			desc, _ := wrap_clip(sk.description, inner_w, 2, FONT_UI_SMALL)
			clay.TextDynamic(desc, {textColor = cc(th.text_secondary), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
		}

		// Harness toggle pills + always-clickable Scope picker pill (shown on Instructions & Skills tab)
		if ns == "sr" && !is_archived {
			all_h := strings.trim_space(sk.scope_harnesses) == ""
			sc_lbl := clip(atlas_skill_scope_pill_label(sk, context.temp_allocator), max(px(80), inner_w * 0.45), FONT_UI_SMALL)
			h_lbls := [6]string{"All", "pi", "Claude", "Codex", "Antigravity", "Copilot"}
			h_keys := [6]string{"", "pi", "claude", "codex", "agy", "copilot"}
			hws := [8]f32{
				text_w("Harnesses:", FONT_UI_SMALL),
				atlas_pill_w(h_lbls[0]), atlas_pill_w(h_lbls[1]), atlas_pill_w(h_lbls[2]),
				atlas_pill_w(h_lbls[3]), atlas_pill_w(h_lbls[4]), atlas_pill_w(h_lbls[5]),
				atlas_pill_w(sc_lbl),
			}
			hrows := ui_flow_rows(hws[:], inner_w, px(SP_1))
			for r in hrows {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == 0 {
							clay.Text("Harnesses:", txt_single(th.text_muted, FONT_UI_SMALL))
						} else if idx == 7 {
							if len(hrows) == 1 do spacer()
							atlas_pill_btn(clay.ID("atlas_sr_sk_scope", u32(i)), sc_lbl, {what = .Skill_Scope_Toggle, idx = i}, active = picker_open_here, warn = sk.scope_invalid && !picker_open_here)
						} else {
							hi := idx - 1
							act := hi == 0 ? all_h : (!all_h && atlas_skill_has_harness(sk.scope_harnesses, h_keys[hi]))
							atlas_pill_btn(clay.ID("atlas_sr_sk_har", u32(i * ATLAS_SKILL_HARNESS_STRIDE + hi)), h_lbls[hi], {what = .Skill_Harness_Toggle, idx = i, uval = u64(hi)}, active = act)
						}
					}
				}
			}
			if picker_open_here {
				atlas_skill_picker_layout(inner_w, focused_proj, for_adopt = false)
			}
		} else {
			clay.TextDynamic(clip(fmt.tprintf("Applies to: %s", scope_txt), inner_w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
		}

		// Shadowed warning banner
		if len(sk.shadowed_by) > 0 {
			for sh in sk.shadowed_by {
				msg := sh.pi_native_wins ? fmt.tprintf("Shadowed in pi by %s — archive native copy or rename", sh.source_path) : fmt.tprintf("Also exists natively in %s (%s): %s", sh.harness, sh.account, sh.source_path)
				if clay.UI()({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}},
					backgroundColor = cc(with_alpha(th.waiting, 0.14)),
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					w_txt, _ := wrap_clip(msg, max(px(60), inner_w - px(2 * SP_2)), 2, FONT_UI_SMALL)
					clay.TextDynamic(w_txt, {textColor = cc(th.waiting), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
				}
			}
		}

		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			if is_draft {
				atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_sk_grad", ns), u32(i)), sk.mutating ? "Updating…" : "Turn on", {what = .Skill_Graduate, idx = i}, active = !sk.mutating)
			}
			if is_archived {
				atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_sk_unarch", ns), u32(i)), sk.mutating ? "Updating…" : "Unarchive", {what = .Skill_Unarchive, idx = i}, active = !sk.mutating)
			}
			if ns == "sr" && sk.assets_has_assets && is_dirty {
				atlas_pill_btn(clay.ID("atlas_sr_sk_trust", u32(i)), sk.mutating ? "Updating…" : "Sync updated files", {what = .Skill_Trust_Assets, idx = i}, active = !sk.mutating, warn = !sk.mutating)
			}
			if sk.path != "" {
				atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_sk_open", ns), u32(i)), "Edit SKILL.md", {what = .Skill_Open, idx = i})
			}
			if !is_archived && !sk.locked {
				atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_sk_arch", ns), u32(i)), sk.mutating ? "Updating…" : "Archive", {what = .Skill_Archive, idx = i})
			}
			if !sk.locked {
				atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_sk_rm", ns), u32(i)), "Remove…", {what = .Skill_Remove_Start, idx = i}, active = rm_confirm_here)
			}
		}

		// Inline reversible Remove confirmation
		if rm_confirm_here {
			if clay.UI(clay.ID("atlas_sk_rm_confirm"))({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
				backgroundColor = cc(with_alpha(th.waiting, 0.12)),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				border = {color = cc(with_alpha(th.waiting, 0.7)), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
			}) {
				msg, _ := wrap_clip(fmt.tprintf("Move skills/%s/ to a reversible backup (restorable in History & Safety) and remove its harness exports?", sk.name), max(px(60), inner_w - px(2 * SP_2)), 3, FONT_UI_SMALL)
				clay.TextDynamic(msg, {textColor = cc(th.text), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					spacer()
					atlas_pill_btn(clay.ID("atlas_sk_rm_no"), "Cancel", {what = .Skill_Remove_Cancel})
					atlas_pill_btn(clay.ID("atlas_sk_rm_ok"), sk.mutating ? "Removing…" : "Confirm Remove", {what = .Skill_Remove_Confirm}, active = !sk.mutating, warn = !sk.mutating)
				}
			}
		}
	}
}

@(private = "file")
atlas_native_skill_card :: proc(ns: Atlas_Native_Skill_Row, i: int, w: f32) {
	th := theme()
	inner_w := max(px(60), w - px(2 * SP_2))
	rc := &atlas_page.skill_remove_confirm
	rm_confirm_here := rc.active && rc.kind == "native" && rc.source_path == ns.source_path
	if clay.UI(clay.ID("atlas_nsk", u32(i)))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
	}) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			clay.TextDynamic(clip(ns.name, max(px(60), w - px(300)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
			atlas_badge(fmt.tprintf("Native · %s (%s)", ns.harness, ns.account), th.text_secondary)
			if ns.file_count > 0 {
				atlas_badge(ns.file_count == 1 ? "+1 file" : fmt.tprintf("+%d files", ns.file_count), th.text_muted)
			}
			if ns.has_symlink_ancestor || ns.is_symlink {
				atlas_badge("Symlink", th.waiting)
			}
			if ns.already_in_deckhand {
				atlas_badge("Already in Deckhand", th.accent)
			}
			spacer()
		}
		if ns.description != "" {
			desc, _ := wrap_clip(ns.description, inner_w, 2, FONT_UI_SMALL)
			clay.TextDynamic(desc, {textColor = cc(th.text_secondary), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
		}
		clay.TextDynamic(clip(ns.source_path, inner_w, FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
		if ns.linked_paths != "" {
			clay.TextDynamic(clip(fmt.tprintf("also symlinked at %s", ns.linked_paths), inner_w, FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
		}
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			atlas_pill_btn(clay.ID("atlas_nsk_open", u32(i)), "Open SKILL.md", {what = .Native_Skill_Open, idx = i})
			prev_this := atlas_page.skill_adopt_load.loading && atlas_page.skill_adopt_op == .Single_Preview && atlas_page.skill_adopt_req_source == ns.source_path
			atlas_pill_btn(clay.ID("atlas_nsk_adopt", u32(i)), prev_this ? "Previewing…" : "Adopt…", {what = .Native_Skill_Adopt_Start, idx = i}, active = !ns.already_in_deckhand && !prev_this)
			if ns.can_remove {
				rm_lbl := ns.is_symlink ? "Remove link…" : "Remove…"
				atlas_pill_btn(clay.ID("atlas_nsk_rm", u32(i)), rm_lbl, {what = .Native_Skill_Remove_Start, idx = i}, active = rm_confirm_here)
			}
		}

		// Inline reversible Remove confirmation for writable native skill
		if rm_confirm_here {
			if clay.UI(clay.ID("atlas_sk_rm_confirm"))({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
				backgroundColor = cc(with_alpha(th.waiting, 0.12)),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				border = {color = cc(with_alpha(th.waiting, 0.7)), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
			}) {
				body_msg := fmt.tprintf("Move %s to a reversible backup (restorable in History & Safety)?", ns.source_path)
				if ns.is_symlink {
					body_msg = fmt.tprintf("Unlink only the symlink %s? The target folder will not be touched, and you can recreate the symlink in History & Safety.", ns.source_path)
				}
				msg, _ := wrap_clip(body_msg, max(px(60), inner_w - px(2 * SP_2)), 3, FONT_UI_SMALL)
				clay.TextDynamic(msg, {textColor = cc(th.text), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					if !ns.is_symlink && ns.linked_paths != "" {
						sym_lbl := rc.cleanup_symlinks ? "☑ Also unlink alias symlinks" : "☐ Also unlink alias symlinks"
						atlas_pill_btn(clay.ID("atlas_sk_rm_sym"), sym_lbl, {what = .Skill_Remove_Toggle_Symlinks}, active = rc.cleanup_symlinks)
					}
					spacer()
					atlas_pill_btn(clay.ID("atlas_sk_rm_no"), "Cancel", {what = .Skill_Remove_Cancel})
					atlas_pill_btn(clay.ID("atlas_sk_rm_ok"), ns.mutating ? "Removing…" : "Confirm Remove", {what = .Skill_Remove_Confirm}, active = !ns.mutating, warn = !ns.mutating)
				}
			}
		}
	}
}

@(private = "file")
atlas_subprof_harness_label :: proc(h: string) -> string {
	switch h {
	case "pi":      return "pi"
	case "claude":  return "Claude"
	case "agy":     return "Agy"
	case "copilot": return "Copilot"
	case "codex":   return "Codex"
	}
	return h
}

@(private = "file")
atlas_subprof_has_str :: proc(list: []string, val: string) -> bool {
	for s in list {
		if s == val do return true
	}
	return false
}

@(private = "file")
atlas_subagent_profiles_card :: proc(inner_w: f32, q, focused_proj: string) {
	th := theme()
	sp := &atlas_page.subagent_profiles
	card_w := max(px(80), inner_w - px(2 * SP_2))

	if clay.UI(clay.ID("atlas_subprof_card"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_2), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
	}) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			clay.Text("Subagent Profiles", txt(th.text, WEIGHT_BOLD))
			atlas_badge("5 Harnesses", th.accent)
			if sp.loaded && atlas_load_show_header(atlas_page.subprof_load) {
				clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
			}
			spacer()
			atlas_pill_btn(clay.ID("atlas_subprof_new_btn"), atlas_page.subprof_new_open ? "Close" : "+ New Subagent", {what = .Subprof_New_Toggle}, active = atlas_page.subprof_new_open)
		}
		clay.Text("Single-file Markdown subagent profiles with YAML frontmatter under instructions/agents/ and <project>/.deckhand/agents/.", {textColor = cc(th.text_muted), fontId = FONT_UI_SMALL, wrapMode = .Words})

		if atlas_page.subprof_load.err != "" {
			clay.TextDynamic(clip(fmt.tprintf("Could not load subagent profiles: %s — click Refresh to retry.", atlas_page.subprof_load.err), card_w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
		}
		if !sp.loaded {
			if atlas_page.subprof_load.loading {
				clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
			}
			return
		}

		// Inline "+ New Subagent" creation drawer with starter templates
		if atlas_page.subprof_new_open {
			if clay.UI(clay.ID("atlas_subprof_new_drawer"))({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
				backgroundColor = cc(with_alpha(th.accent, 0.08)),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				border = {color = cc(with_alpha(th.accent, 0.55)), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
			}) {
				clay.Text("Create Subagent Profile", txt(th.text, WEIGHT_BOLD))
				// Starter template selector rows (max 4 pills per row for narrow widths)
				if len(sp.templates) > 0 {
					clay.Text("Template:", txt(th.text_muted, FONT_UI_SMALL))
					for row_start := 0; row_start < len(sp.templates); row_start += 4 {
						row_end := min(len(sp.templates), row_start + 4)
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							for ti in row_start ..< row_end {
								tpl := sp.templates[ti]
								atlas_pill_btn(clay.ID("atlas_subprof_new_tpl", u32(ti)), tpl.title, {what = .Subprof_New_Template, idx = ti}, active = atlas_page.subprof_new_tpl_idx == ti)
							}
						}
					}
					if atlas_page.subprof_new_tpl_idx >= 0 && atlas_page.subprof_new_tpl_idx < len(sp.templates) {
						t_desc, _ := wrap_clip(sp.templates[atlas_page.subprof_new_tpl_idx].description, max(px(80), card_w - px(2 * SP_2)), 2, FONT_UI_SMALL)
						clay.TextDynamic(t_desc, {textColor = cc(th.text_secondary), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
					}
				}
				// Target scope pills
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					clay.Text("Scope:", txt(th.text_muted, FONT_UI_SMALL))
					atlas_pill_btn(clay.ID("atlas_subprof_new_sc", 0), "Global", {what = .Subprof_New_Scope, idx = 0}, active = !atlas_page.subprof_new_scope_project)
					if focused_proj != "" {
						atlas_pill_btn(clay.ID("atlas_subprof_new_sc", 1), clip(fmt.tprintf("Project: %s", filepath.base(focused_proj)), max(px(80), card_w * 0.4), FONT_UI_SMALL), {what = .Subprof_New_Scope, idx = 1}, active = atlas_page.subprof_new_scope_project)
					}
				}
				// Slug input + Create / Cancel
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					s_focused := state.focus_widget == "atlas_subprof_slug"
					ui_text_input({
						box_id      = clay.ID("atlas_subprof_slug_box"),
						text_id     = clay.ID("atlas_subprof_slug_text"),
						field       = &atlas_page.subprof_new_slug_field,
						placeholder = "slug (e.g. security-auditor)…",
						focused     = s_focused,
						height      = ROW_H,
						radius      = RADIUS_SM,
						weight      = FONT_UI_SMALL,
					})
					creating := atlas_op_in_flight(.Subprof_Create)
					atlas_pill_btn(clay.ID("atlas_subprof_new_cancel"), "Cancel", {what = .Subprof_New_Cancel})
					atlas_pill_btn(clay.ID("atlas_subprof_new_ok"), creating ? "Creating…" : "Create", {what = .Subprof_New_Confirm}, active = !creating)
				}
				if atlas_page.subprof_new_err != "" {
					err_w, _ := wrap_clip(atlas_page.subprof_new_err, max(px(80), card_w - px(2 * SP_2)), 2, FONT_UI_SMALL)
					clay.TextDynamic(err_w, {textColor = cc(th.error), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
				}
			}
		}

		// Deckhand-managed profiles (built-in + custom global + project-scoped)
		sub_card_w := max(px(80), card_w - px(2 * SP_2))
		for p, si in sp.profiles {
			if !p.matches_tab_scope do continue
			if !atlas_search_matches(q, p.role, p.slug, p.title, p.description, p.path, p.model, p.project_path) do continue
			pk := atlas_subprof_key(p, context.temp_allocator)
			prev_open := atlas_page.subprof_preview_open && atlas_page.subprof_preview_idx == si
			reset_confirm_here := atlas_page.subprof_reset_confirm_role != "" && (atlas_page.subprof_reset_confirm_role == pk || atlas_page.subprof_reset_confirm_role == p.role)
			clone_open_here := atlas_page.subprof_clone_key != "" && atlas_page.subprof_clone_key == pk
			meta_open_here := atlas_page.subprof_meta_key != "" && atlas_page.subprof_meta_key == pk
			has_shadow := len(p.shadowed_by) > 0

			if clay.UI(clay.ID("atlas_subprof_item", u32(si)))({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
				backgroundColor = cc(th.bg_field),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				border = {color = cc(has_shadow ? with_alpha(th.waiting, 0.7) : th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
			}) {
				// Row 1: Title, scope badge, customized badge, stats
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					clay.TextDynamic(clip(p.title != "" ? p.title : p.role, max(px(60), sub_card_w - px(320)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
					if p.scope_kind == "project" && p.project_path != "" {
						atlas_badge(clip(fmt.tprintf("Project: %s", filepath.base(p.project_path)), px(120), FONT_UI_SMALL), th.accent)
					} else if !p.is_builtin {
						atlas_badge("Custom", th.accent)
					}
					if p.is_builtin {
						if p.customized {
							atlas_badge("Customized", th.accent)
						} else {
							atlas_badge("Default", th.text_muted)
						}
					}
					spacer()
					stats := fmt.tprintf("%d lines · %s · ~%s tok", p.lines, atlas_fmt_bytes(i64(p.bytes)), atlas_fmt_tokens(p.estimated_tokens))
					clay.TextDynamic(stats, txt_single(th.text_muted, FONT_UI_SMALL))
				}

				// Row 2: Inline frontmatter controls — Mode toggle, Model picker, Thinking picker, Cross-provider toggle
				{
					mode_lbl := p.read_only ? "Read-only" : "Writer"
					mod_disp := p.model != "" ? p.model : "Inherit"
					mod_lbl := fmt.tprintf("Model: %s ▾", clip(mod_disp, max(px(60), sub_card_w * 0.25), FONT_UI_SMALL))
					th_disp := p.thinking != "" ? p.thinking : "default"
					th_lbl := fmt.tprintf("Think: %s ▾", th_disp)
					xp_lbl := p.cross_provider ? "Cross-provider: On" : "Cross-provider: Off"
					r2ws := [4]f32{atlas_pill_w(mode_lbl), atlas_pill_w(mod_lbl), atlas_pill_w(th_lbl), atlas_pill_w(xp_lbl)}
					for r in ui_flow_rows(r2ws[:], sub_card_w, px(SP_1)) {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							for idx in r[0] ..< r[1] {
								switch idx {
								case 0: atlas_pill_btn(clay.ID("atlas_subprof_mode", u32(si)), mode_lbl, {what = .Subprof_Mode_Toggle, idx = si}, active = !p.read_only)
								case 1: atlas_pill_btn(clay.ID("atlas_subprof_model", u32(si)), mod_lbl, {what = .Subprof_Model_Menu, idx = si}, active = p.model != "")
								case 2: atlas_pill_btn(clay.ID("atlas_subprof_think", u32(si)), th_lbl, {what = .Subprof_Thinking_Menu, idx = si}, active = p.thinking != "")
								case 3: atlas_pill_btn(clay.ID("atlas_subprof_xprov", u32(si)), xp_lbl, {what = .Subprof_Cross_Provider_Toggle, idx = si}, active = p.cross_provider)
								}
							}
						}
					}
				}

				// Row 3: Harness scope pills
				{
					all_h := len(p.harnesses) == 0
					sh_lbls := [6]string{"All", "pi", "Claude", "Agy", "Copilot", "Codex"}
					sh_keys := [6]string{"", "pi", "claude", "agy", "copilot", "codex"}
					r3ws := [7]f32{
						text_w("Harnesses:", FONT_UI_SMALL),
						atlas_pill_w(sh_lbls[0]), atlas_pill_w(sh_lbls[1]), atlas_pill_w(sh_lbls[2]),
						atlas_pill_w(sh_lbls[3]), atlas_pill_w(sh_lbls[4]), atlas_pill_w(sh_lbls[5]),
					}
					for r in ui_flow_rows(r3ws[:], sub_card_w, px(SP_1)) {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							for idx in r[0] ..< r[1] {
								if idx == 0 {
									clay.Text("Harnesses:", txt_single(th.text_muted, FONT_UI_SMALL))
								} else {
									hi := idx - 1
									act := hi == 0 ? all_h : (!all_h && atlas_subprof_has_str(p.harnesses, sh_keys[hi]))
									atlas_pill_btn(clay.ID("atlas_subprof_har", u32(si * ATLAS_SUBPROF_HARNESS_STRIDE + hi)), sh_lbls[hi], {what = .Subprof_Harness_Toggle, idx = si, uval = u64(hi)}, active = act)
								}
							}
						}
					}
				}

				// Row 4: Skills & MCP summary chips + inline toggle
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					sk_s := len(p.skills) > 0 ? strings.join(p.skills, ", ", context.temp_allocator) : "none"
					mcp_s := len(p.mcp_servers) > 0 ? strings.join(p.mcp_servers, ", ", context.temp_allocator) : "all"
					meta_line := fmt.tprintf("Skills: %s · MCP: %s", sk_s, mcp_s)
					clay.TextDynamic(clip(meta_line, max(px(80), sub_card_w - px(130)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
					spacer()
					atlas_pill_btn(clay.ID("atlas_subprof_meta_tog", u32(si)), meta_open_here ? "Close" : "Skills / MCP", {what = .Subprof_Meta_Toggle, idx = si}, active = meta_open_here)
				}

				if meta_open_here {
					if clay.UI(clay.ID("atlas_subprof_meta_drawer"))({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_1)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
						backgroundColor = cc(th.bg_elevated),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					}) {
						if len(atlas_page.skills) > 0 {
							clay.Text("Toggle Deckhand skills:", txt_single(th.text_muted, FONT_UI_SMALL))
							max_sk := min(len(atlas_page.skills), 12)
							sk_lbls := make([]string, max_sk, context.temp_allocator)
							sk_ws := make([]f32, max_sk, context.temp_allocator)
							for ski in 0 ..< max_sk {
								sk_lbls[ski] = clip(atlas_page.skills[ski].name, px(120), FONT_UI_SMALL)
								sk_ws[ski] = atlas_pill_w(sk_lbls[ski])
							}
							for r in ui_flow_rows(sk_ws, max(px(80), sub_card_w - px(2 * SP_1)), px(SP_1)) {
								if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
									for ski in r[0] ..< r[1] {
										on := atlas_subprof_has_str(p.skills, atlas_page.skills[ski].name)
										atlas_pill_btn(clay.ID("atlas_subprof_mskill", u32(ski)), sk_lbls[ski], {what = .Subprof_Meta_Skill_Toggle, idx = si, uval = u64(ski)}, active = on)
									}
								}
							}
						}
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							clay.Text("MCP servers:", txt_single(th.text_muted, FONT_UI_SMALL))
							m_foc := state.focus_widget == "atlas_subprof_meta_input"
							ui_text_input({
								box_id      = clay.ID("atlas_subprof_meta_box"),
								text_id     = clay.ID("atlas_subprof_meta_text"),
								field       = &atlas_page.subprof_meta_field,
								placeholder = "comma-separated (e.g. blender)",
								focused     = m_foc,
								height      = ROW_H,
								radius      = RADIUS_SM,
								weight      = FONT_UI_SMALL,
							})
							atlas_pill_btn(clay.ID("atlas_subprof_meta_cancel"), "Cancel", {what = .Subprof_Meta_Cancel})
							atlas_pill_btn(clay.ID("atlas_subprof_meta_save"), "Save MCP", {what = .Subprof_Meta_Save}, active = true)
						}
					}
				}

				// Shadowing warning banner
				if has_shadow {
					for sh in p.shadowed_by {
						msg := sh.pi_native_wins ? fmt.tprintf("Shadowed in pi by %s — adopt & archive native copy", core.path_tilde(sh.source_path)) : fmt.tprintf("Collides with native %s agent: %s", atlas_subprof_harness_label(sh.harness), core.path_tilde(sh.source_path))
						if clay.UI()({
							layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}},
							backgroundColor = cc(with_alpha(th.waiting, 0.14)),
							cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
						}) {
							w_txt, _ := wrap_clip(msg, max(px(60), sub_card_w - px(2 * SP_2)), 2, FONT_UI_SMALL)
							clay.TextDynamic(w_txt, {textColor = cc(th.waiting), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
						}
					}
				}

				// Row 5: Action buttons
				if p.mutating {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
						atlas_updating_label()
					}
				} else {
					edit_lbl := fmt.tprintf("Edit %s.md", clip(p.slug, px(120), FONT_UI_SMALL))
					prev_lbl := prev_open ? "Hide" : "Preview"
					has_reset := !p.is_builtin || p.exists || p.customized
					reset_lbl := p.is_builtin ? "Reset" : "Delete"
					r5ws := [4]f32{atlas_pill_w(edit_lbl), atlas_pill_w("Clone"), atlas_pill_w(prev_lbl), atlas_pill_w(reset_lbl)}
					n_r5 := has_reset ? 4 : 3
					for r in ui_flow_rows(r5ws[:n_r5], sub_card_w, px(SP_1)) {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							for idx in r[0] ..< r[1] {
								switch idx {
								case 0: atlas_pill_btn(clay.ID("atlas_subprof_edit", u32(si)), edit_lbl, {what = .Subprof_Edit, idx = si})
								case 1: atlas_pill_btn(clay.ID("atlas_subprof_clone", u32(si)), "Clone", {what = .Subprof_Clone_Toggle, idx = si}, active = clone_open_here)
								case 2: atlas_pill_btn(clay.ID("atlas_subprof_prev", u32(si)), prev_lbl, {what = .Subprof_Preview_Toggle, idx = si}, active = prev_open)
								case 3: atlas_pill_btn(clay.ID("atlas_subprof_reset", u32(si)), reset_lbl, {what = .Subprof_Reset, idx = si}, active = reset_confirm_here)
								}
							}
						}
					}
				}

				// Inline Clone bar
				if clone_open_here {
					if clay.UI(clay.ID("atlas_subprof_clone_bar"))({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}},
					}) {
						c_foc := state.focus_widget == "atlas_subprof_clone_slug"
						ui_text_input({
							box_id      = clay.ID("atlas_subprof_clone_box"),
							text_id     = clay.ID("atlas_subprof_clone_text"),
							field       = &atlas_page.subprof_clone_slug_field,
							placeholder = "new slug…",
							focused     = c_foc,
							height      = ROW_H,
							radius      = RADIUS_SM,
							bg          = th.bg_elevated,
							weight      = FONT_UI_SMALL,
						})
						cloning := atlas_op_in_flight(.Subprof_Clone)
						atlas_pill_btn(clay.ID("atlas_subprof_clone_no"), "Cancel", {what = .Subprof_Clone_Cancel})
						atlas_pill_btn(clay.ID("atlas_subprof_clone_ok"), cloning ? "Cloning…" : "Confirm Clone", {what = .Subprof_Clone_Confirm}, active = !cloning)
					}
				}

				// Inline Reset / Delete confirmation banner
				if reset_confirm_here {
					if clay.UI(clay.ID("atlas_subprof_reset_confirm"))({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
						backgroundColor = cc(with_alpha(th.waiting, 0.12)),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
						border = {color = cc(with_alpha(th.waiting, 0.7)), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
					}) {
						body_msg := p.is_builtin ? fmt.tprintf("Delete %s.md and revert to the built-in default? A snapshot is saved in History & Safety → Change Log for undo.", p.role) : fmt.tprintf("Delete custom subagent %s.md? A snapshot is saved in History & Safety → Change Log for undo.", p.slug)
						msg, _ := wrap_clip(body_msg, max(px(60), sub_card_w - px(2 * SP_2)), 3, FONT_UI_SMALL)
						clay.TextDynamic(msg, {textColor = cc(th.text), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							spacer()
							atlas_pill_btn(clay.ID("atlas_subprof_reset_no"), "Cancel", {what = .Subprof_Reset_Cancel})
							ok_lbl := p.is_builtin ? (p.mutating ? "Resetting…" : "Confirm Reset") : (p.mutating ? "Deleting…" : "Confirm Delete")
							atlas_pill_btn(clay.ID("atlas_subprof_reset_ok"), ok_lbl, {what = .Subprof_Reset_Confirm}, active = !p.mutating, warn = !p.mutating)
						}
					}
				}

				if prev_open {
					atlas_wrap_text("Applies: Next turn in pi · Next start/restart in Claude Code, Agy, Copilot & Codex", sub_card_w, th.text_muted, 2)
					preview_cut := core.cut_utf8(p.text, 1200)
					if len(p.text) > len(preview_cut) {
						preview_cut = fmt.tprintf("%s\n… (%s total)", preview_cut, atlas_fmt_bytes(i64(len(p.text))))
					}
					prev_w, _ := wrap_clip(preview_cut, max(px(60), sub_card_w - px(2 * SP_2)), 14, FONT_MONO)
					if clay.UI()({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2))},
						backgroundColor = cc(th.bg_elevated),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					}) {
						clay.TextDynamic(prev_w, {textColor = cc(th.text_secondary), fontId = FONT_MONO, wrapMode = .Newlines})
					}
				}
			}
		}

		// Discovered Native Agents across all 5 harnesses (global + registered projects)
		visible_native := 0
		global_adoptable := 0
		global_skipped := 0
		project_native := 0
		for cf in sp.custom_files {
			if cf.scope_kind == "global" {
				if !cf.already_in_deckhand {
					global_adoptable += 1
				} else {
					global_skipped += 1
				}
			} else if cf.scope_kind == "project" {
				project_native += 1
			}
			if !cf.matches_tab_scope do continue
			if !atlas_search_matches(q, cf.harness, cf.name, cf.path, cf.account, cf.project_path) do continue
			visible_native += 1
		}
		if visible_native > 0 {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {top = pu(SP_1)}, childGap = pu(SP_1), layoutDirection = .TopToBottom}}) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					clay.Text("Discovered Native Agents", txt(th.text_secondary, WEIGHT_BOLD))
					atlas_badge(fmt.tprintf("%d", visible_native), th.text_muted)
					spacer()
					if global_adoptable > 0 {
						adopting_all := atlas_op_in_flight(.Subprof_Adopt_All)
						atlas_pill_btn(clay.ID("atlas_subprof_adopt_all"), adopting_all ? "Adopting…" : "Adopt All…", {what = .Subprof_Adopt_All_Start}, active = atlas_page.subprof_adopt_all_open && !adopting_all)
					}
				}
				if atlas_page.subprof_adopt_all_open {
					if clay.UI(clay.ID("atlas_subprof_adopt_all_card"))({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
						backgroundColor = cc(with_alpha(th.accent, 0.08)),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
						border = {color = cc(with_alpha(th.accent, 0.65)), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
					}) {
						a_title := global_adoptable == 1 ? "Adopt 1 Global Native Agent into Deckhand" : fmt.tprintf("Adopt %d Global Native Agents into Deckhand", global_adoptable)
						clay.TextDynamic(clip(a_title, sub_card_w, WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
						note_s := "Read-only sources are copied safely without archiving. Archived copies are reversible in History."
						if project_native > 0 && global_skipped > 0 {
							note_s = fmt.tprintf("%d global already in Deckhand (skipped) · %d project-scoped left untouched (adopt individually into each project). Read-only sources are copied without archiving.", global_skipped, project_native)
						} else if project_native > 0 {
							note_s = fmt.tprintf("%d project-scoped native agent(s) left untouched — adopt those individually into their own project. Read-only sources are copied without archiving.", project_native)
						} else if global_skipped > 0 {
							note_s = fmt.tprintf("%d global native agent(s) already in Deckhand (skipped). Read-only sources are copied without archiving.", global_skipped)
						}
						note_w, _ := wrap_clip(note_s, max(px(80), sub_card_w - px(2 * SP_2)), 3, FONT_UI_SMALL)
						clay.TextDynamic(note_w, {textColor = cc(th.text_secondary), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
							arch_lbl := atlas_page.subprof_adopt_all_archive ? "☑ Archive native copies" : "☐ Archive native copies"
							atlas_pill_btn(clay.ID("atlas_subprof_adopt_all_arch"), arch_lbl, {what = .Subprof_Adopt_All_Toggle_Archive}, active = atlas_page.subprof_adopt_all_archive)
							spacer()
							adopting_all := atlas_op_in_flight(.Subprof_Adopt_All)
							atlas_pill_btn(clay.ID("atlas_subprof_adopt_all_no"), "Cancel", {what = .Subprof_Adopt_All_Cancel})
							if global_adoptable > 0 {
								atlas_pill_btn(clay.ID("atlas_subprof_adopt_all_ok"), adopting_all ? "Adopting…" : "Confirm Adopt All", {what = .Subprof_Adopt_All_Confirm}, active = !adopting_all)
							}
						}
					}
				}
				for cf, ci in sp.custom_files {
					if !cf.matches_tab_scope do continue
					if !atlas_search_matches(q, cf.harness, cf.name, cf.path, cf.account, cf.project_path) do continue
					adopt_open_here := atlas_page.subprof_adopt_source != "" && atlas_page.subprof_adopt_source == cf.path
					has_coll := len(cf.shadows) > 0
					if clay.UI(clay.ID("atlas_subprof_native_item", u32(ci)))({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
						backgroundColor = cc(th.bg_field),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
						border = {color = cc(has_coll ? with_alpha(th.waiting, 0.7) : th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
					}) {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							atlas_badge(atlas_subprof_harness_label(cf.harness), th.text_muted)
							if cf.scope_kind == "project" && cf.project_path != "" {
								atlas_badge(clip(filepath.base(cf.project_path), px(90), FONT_UI_SMALL), th.text_muted)
							} else {
								atlas_badge("Global", th.text_muted)
							}
							if cf.format == "toml" {
								atlas_badge("TOML", th.text_muted)
							}
							clay.TextDynamic(clip(cf.name, max(px(50), sub_card_w - px(360)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
							if has_coll {
								atlas_badge("Collision", th.waiting)
							}
							spacer()
							cstats := fmt.tprintf("%d lines · %s · ~%s tok", cf.lines, atlas_fmt_bytes(i64(cf.bytes)), atlas_fmt_tokens(cf.estimated_tokens))
							clay.TextDynamic(cstats, txt_single(th.text_muted, FONT_UI_SMALL))
						}
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							clay.TextDynamic(clip(core.path_tilde(cf.path), max(px(80), sub_card_w - px(160)), FONT_MONO), txt(th.text_muted, FONT_MONO))
							spacer()
							if cf.mutating {
								atlas_updating_label()
							} else {
								atlas_pill_btn(clay.ID("atlas_subprof_custom_adopt", u32(ci)), "Adopt…", {what = .Subprof_Custom_Adopt_Toggle, idx = ci}, active = adopt_open_here)
								atlas_pill_btn(clay.ID("atlas_subprof_custom_open", u32(ci)), "Open", {what = .Subprof_Custom_Open, idx = ci})
							}
						}
						if adopt_open_here {
							if clay.UI(clay.ID("atlas_subprof_adopt_drawer"))({
								layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_1)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
								backgroundColor = cc(with_alpha(th.accent, 0.08)),
								cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
							}) {
								dest_hint := (cf.scope_kind == "project" && cf.project_path != "") ? fmt.tprintf("Target: %s/.deckhand/agents/", filepath.base(cf.project_path)) : "Target: global instructions/agents/"
								clay.TextDynamic(clip(dest_hint, max(px(80), sub_card_w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
								if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
									if cf.can_archive {
										albl := atlas_page.subprof_adopt_archive ? "☑ Archive native copy" : "☐ Archive native copy"
										atlas_pill_btn(clay.ID("atlas_subprof_adopt_arch"), albl, {what = .Subprof_Custom_Adopt_Archive}, active = atlas_page.subprof_adopt_archive)
									} else {
										clay.Text("Read-only source (copy-only)", txt(th.text_muted, FONT_UI_SMALL))
									}
									spacer()
									atlas_pill_btn(clay.ID("atlas_subprof_adopt_no"), "Cancel", {what = .Subprof_Custom_Adopt_Cancel})
									atlas_pill_btn(clay.ID("atlas_subprof_adopt_ok"), "Confirm Adopt", {what = .Subprof_Custom_Adopt_Confirm}, active = true)
								}
							}
						}
					}
				}
			}
		}
	}
}

@(private = "file")
atlas_instructions_section :: proc(w: f32, q: string) {
	th := theme()
	inst := &atlas_page.instructions
	inner_w := max(px(80), w - px(2 * SP_2))

	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Instructions", txt(th.text, WEIGHT_BOLD))
		if inst.loaded && atlas_load_show_header(atlas_page.inst_load) {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		}
		spacer()
		atlas_pill_btn(clay.ID("atlas_inst_prev_tog"), atlas_page.inst_preview_open ? "Hide Effective Preview" : "Effective Preview", {what = .Inst_Preview_Toggle}, active = atlas_page.inst_preview_open)
	}
	if atlas_page.inst_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load instructions: %s — click Refresh to retry.", atlas_page.inst_load.err), inner_w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
	}
	if !inst.loaded && (atlas_page.inst_load.loading || atlas_page.inst_load.err != "") {
		if atlas_page.inst_load.loading {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		}
		return
	}

	// Global Instructions (AGENTS.md) card
	if clay.UI(clay.ID("atlas_inst_global"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
	}) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			clay.Text("Global Instructions (AGENTS.md)", txt(th.text, WEIGHT_BOLD))
			atlas_badge("All harnesses", th.accent)
			spacer()
			meta := inst.global_exists ? fmt.tprintf("%d lines · %s · ~%s tokens", inst.global_lines, atlas_fmt_bytes(i64(inst.global_bytes)), atlas_fmt_tokens(inst.global_tokens)) : "Not created yet"
			clay.TextDynamic(meta, txt_single(th.text_muted, FONT_UI_SMALL))
			atlas_pill_btn(clay.ID("atlas_inst_edit_global"), "Edit AGENTS.md", {what = .Inst_Edit_Global}, active = true)
		}
		clay.Text("Shared baseline instructions sent to pi, Claude Code, and Codex. Repo AGENTS.md / CLAUDE.md files layer on top.", {textColor = cc(th.text_muted), fontId = FONT_UI_SMALL, wrapMode = .Words})
	}

	// Per-Harness Override rows (pi, Claude Code, Codex) + read-only Antigravity row
	if clay.UI(clay.ID("atlas_inst_overrides"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_2), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
	}) {
		clay.Text("Per-Harness Overrides", txt(th.text, WEIGHT_BOLD))
		h_labels := [ATLAS_HARNESS_COUNT]string{"pi", "Claude Code", "Codex", "Antigravity", "Copilot"}
		h_files := [ATLAS_HARNESS_COUNT]string{"pi.md", "CLAUDE.md", "codex.md", "agy.md", "copilot.md"}
		mode_keys := [3]string{"inherit", "append", "replace"}
		mode_lbls := [3]string{"Inherit", "Append", "Replace"}

		for hi in 0 ..< ATLAS_HARNESS_COUNT {
			h := inst.harnesses[hi]
			cur_mode := h.mode != "" ? h.mode : "inherit"
			show_edit := cur_mode == "append" || cur_mode == "replace"
			edit_lbl := fmt.tprintf("Edit %s", h_files[hi])
			// Build flow items: left side (label + badges) and right side (modes + edit).
			Ov_Kind :: enum { Label, Badge_Replace, Badge_Hook, Badge_Dup, Updating, Mode0, Mode1, Mode2, Edit }
			kinds := make([dynamic]Ov_Kind, 0, 9, context.temp_allocator)
			ws := make([dynamic]f32, 0, 9, context.temp_allocator)
			append(&kinds, Ov_Kind.Label); append(&ws, text_w(h_labels[hi], WEIGHT_BOLD))
			if cur_mode == "replace" {
				append(&kinds, Ov_Kind.Badge_Replace); append(&ws, atlas_badge_w("Replaces Global"))
			}
			if h.hook_cap_warning {
				append(&kinds, Ov_Kind.Badge_Hook); append(&ws, atlas_badge_w("Near hook cap"))
			}
			if h.duplicate_warning {
				append(&kinds, Ov_Kind.Badge_Dup); append(&ws, atlas_badge_w("Native file also loaded"))
			}
			ctrl_start := len(kinds)
			if h.mutating {
				append(&kinds, Ov_Kind.Updating); append(&ws, atlas_pill_w("Updating…"))
			} else {
				append(&kinds, Ov_Kind.Mode0); append(&ws, atlas_pill_w(mode_lbls[0]))
				append(&kinds, Ov_Kind.Mode1); append(&ws, atlas_pill_w(mode_lbls[1]))
				append(&kinds, Ov_Kind.Mode2); append(&ws, atlas_pill_w(mode_lbls[2]))
			}
			if show_edit {
				append(&kinds, Ov_Kind.Edit); append(&ws, atlas_pill_w(edit_lbl))
			}
			ov_rows := ui_flow_rows(ws[:], inner_w, px(SP_1))
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), layoutDirection = .TopToBottom}}) {
				for r in ov_rows {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
						for idx in r[0] ..< r[1] {
							if idx == ctrl_start && len(ov_rows) == 1 do spacer()
							switch kinds[idx] {
							case .Label:         clay.TextDynamic(h_labels[hi], txt_single(th.text, WEIGHT_BOLD))
							case .Badge_Replace: atlas_badge("Replaces Global", th.accent)
							case .Badge_Hook:    atlas_badge("Near hook cap", th.waiting)
							case .Badge_Dup:     atlas_badge("Native file also loaded", th.waiting)
							case .Updating:      atlas_updating_label()
							case .Mode0:         atlas_pill_btn(clay.ID("atlas_inst_mode", u32(hi * 4 + 0)), mode_lbls[0], {what = .Inst_Set_Mode, idx = hi * 4 + 0}, active = cur_mode == mode_keys[0])
							case .Mode1:         atlas_pill_btn(clay.ID("atlas_inst_mode", u32(hi * 4 + 1)), mode_lbls[1], {what = .Inst_Set_Mode, idx = hi * 4 + 1}, active = cur_mode == mode_keys[1])
							case .Mode2:         atlas_pill_btn(clay.ID("atlas_inst_mode", u32(hi * 4 + 2)), mode_lbls[2], {what = .Inst_Set_Mode, idx = hi * 4 + 2}, active = cur_mode == mode_keys[2])
							case .Edit:          atlas_pill_btn(clay.ID("atlas_inst_edit_h", u32(hi)), edit_lbl, {what = .Inst_Edit_Harness, idx = hi})
							}
						}
					}
				}
			}
		}
	}

	// Effective Preview panel (toggleable)
	if atlas_page.inst_preview_open {
		pi_idx := clamp(atlas_page.inst_preview_harness, 0, ATLAS_HARNESS_COUNT - 1)
		ph := inst.harnesses[pi_idx]
		if clay.UI(clay.ID("atlas_inst_preview"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
			backgroundColor = cc(th.bg_elevated),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(ph.hook_cap_warning ? with_alpha(th.waiting, 0.7) : th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			p_lbls := [ATLAS_HARNESS_COUNT]string{"pi", "Claude", "Codex", "Antigravity", "Copilot"}
			stat_s := fmt.tprintf("%s · ~%s tokens", atlas_fmt_bytes(i64(ph.effective_bytes)), atlas_fmt_tokens(ph.estimated_tokens))
			pws := [ATLAS_HARNESS_COUNT + 2]f32{
				text_w("Effective Preview", WEIGHT_BOLD),
				atlas_pill_w(p_lbls[0]), atlas_pill_w(p_lbls[1]), atlas_pill_w(p_lbls[2]), atlas_pill_w(p_lbls[3]), atlas_pill_w(p_lbls[4]),
				text_w(stat_s, FONT_UI_SMALL),
			}
			prows := ui_flow_rows(pws[:], inner_w, px(SP_1))
			for r in prows {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == 0 {
							clay.Text("Effective Preview", txt_single(th.text, WEIGHT_BOLD))
						} else if idx == ATLAS_HARNESS_COUNT + 1 {
							if len(prows) == 1 do spacer()
							clay.TextDynamic(stat_s, txt_single(ph.hook_cap_warning ? th.waiting : th.text_muted, FONT_UI_SMALL))
						} else {
							hi := idx - 1
							atlas_pill_btn(clay.ID("atlas_inst_prev_h", u32(hi)), p_lbls[hi], {what = .Inst_Preview_Harness, idx = hi}, active = pi_idx == hi)
						}
					}
				}
			}
			atlas_wrap_text("Applies: Next turn in pi · Next start/resume in Claude, Codex, Antigravity & Copilot", inner_w, th.text_muted, 2)
			if ph.hook_cap_warning {
				wmsg := ph.truncated ? "Effective instructions exceed the harness hook budget and will be trimmed at SessionStart." : "Effective instructions are nearing the harness hook budget — consider shortening."
				atlas_wrap_text(wmsg, inner_w, th.waiting, 2)
			}
			if ph.effective_text == "" {
				atlas_wrap_text("No effective Deckhand instructions for this harness yet.", inner_w, th.text_muted, 2)
			} else {
				preview_cut := core.cut_utf8(ph.effective_text, 1200)
				if len(ph.effective_text) > len(preview_cut) {
					preview_cut = fmt.tprintf("%s\n… (%s total)", preview_cut, atlas_fmt_bytes(i64(len(ph.effective_text))))
				}
				prev_w, _ := wrap_clip(preview_cut, max(px(60), inner_w - px(2 * SP_2)), 14, FONT_MONO)
				if clay.UI()({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2))},
					backgroundColor = cc(th.bg_field),
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					clay.TextDynamic(prev_w, {textColor = cc(th.text_secondary), fontId = FONT_MONO, wrapMode = .Newlines})
				}
			}
		}
	}

	// Discovered Native Instruction Files (from pi, claude, codex, agy — keyed per account)
	if len(inst.all_native_files) > 0 {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			clay.Text("Discovered Native Instruction Files", txt(th.text_secondary, WEIGHT_BOLD))
			atlas_badge(fmt.tprintf("%d", len(inst.all_native_files)), th.text_muted)
		}
		for nf, ni in inst.all_native_files {
			if !atlas_search_matches(q, nf.harness, nf.account, nf.source_path, nf.filename) do continue
			dup := false
			for h in inst.harnesses {
				if h.harness == nf.harness && h.duplicate_warning {
					dup = true
					break
				}
			}
			if clay.UI(clay.ID("atlas_inst_nat", u32(ni)))({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
				backgroundColor = cc(th.bg_elevated),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
				border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
			}) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					atlas_badge(fmt.tprintf("%s · %s", nf.harness, nf.account), th.text_secondary)
					clay.TextDynamic(clip(nf.source_path, max(px(60), w - px(340)), FONT_UI_SMALL), txt(th.text, FONT_UI_SMALL))
					if nf.has_symlink_ancestor {
						atlas_badge("Symlink", th.waiting)
					}
					if dup {
						atlas_badge("Duplicate", th.waiting)
					}
					spacer()
					clay.TextDynamic(atlas_fmt_bytes(i64(nf.bytes)), txt_single(th.text_muted, FONT_UI_SMALL))
					atlas_pill_btn(clay.ID("atlas_inst_nat_open", u32(ni)), "Open", {what = .Inst_Native_Open, idx = ni})
					prev_this := atlas_page.inst_adopt_load.loading && atlas_page.inst_adopt_op == .Preview && atlas_page.inst_adopt_req_source == nf.source_path
					atlas_pill_btn(clay.ID("atlas_inst_nat_adopt", u32(ni)), prev_this ? "Previewing…" : "Adopt…", {what = .Inst_Adopt_Start, idx = ni}, active = !prev_this)
				}
				if nf.linked_paths != "" {
					clay.TextDynamic(clip(fmt.tprintf("also symlinked at %s", nf.linked_paths), inner_w, FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
				}
			}
		}
	}

	// Inline Instruction Adopt confirmation banner
	if atlas_page.inst_adopt.active {
		ia := &atlas_page.inst_adopt
		if clay.UI(clay.ID("atlas_inst_adopt_card"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
			backgroundColor = cc(with_alpha(th.accent, 0.08)),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(with_alpha(th.accent, 0.65)), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.Text("Adopt Native Instructions into Deckhand", txt(th.text, WEIGHT_BOLD))
				spacer()
				clay.TextDynamic(atlas_fmt_bytes(i64(ia.bytes)), txt_single(th.text_muted, FONT_UI_SMALL))
			}
			clay.TextDynamic(clip(fmt.tprintf("From: %s (%s · %s)", ia.source_path, ia.harness, ia.account), inner_w, FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
			clay.TextDynamic(clip(fmt.tprintf("Into: %s", ia.dest_path), inner_w, FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				clay.Text("Target:", txt(th.text_muted, FONT_UI_SMALL))
				atlas_pill_btn(clay.ID("atlas_inst_adopt_tgt", 0), "Global (AGENTS.md)", {what = .Inst_Adopt_Set_Target, idx = 0}, active = ia.target == "global")
				if ia.harness == "pi" || ia.harness == "claude" || ia.harness == "codex" || ia.harness == "agy" || ia.harness == "copilot" {
					atlas_pill_btn(clay.ID("atlas_inst_adopt_tgt", 1), fmt.tprintf("%s override", ia.harness), {what = .Inst_Adopt_Set_Target, idx = 1}, active = ia.target == ia.harness)
				}
			}
			if ia.conflict {
				atlas_wrap_text("Target file already has content — confirming will overwrite it (undoable in History & Safety).", inner_w, th.waiting, 2)
			}
			{
				busy_conf := atlas_page.inst_adopt_load.loading && atlas_page.inst_adopt_op == .Confirm
				busy_prev := atlas_page.inst_adopt_load.loading && atlas_page.inst_adopt_op == .Preview
				ok_lbl := busy_conf ? "Adopting…" : (busy_prev ? "Previewing…" : "Confirm Adopt")
				if !ia.can_archive {
					why := ia.has_symlink_ancestor ? "Archive disabled: inside a symlinked folder (copy-only)" : "Archive disabled: source is read-only (copy-only)"
					atlas_wrap_text(why, inner_w, th.text_muted, 2)
				}
				arch_lbl := ia.archive_source ? "☑ Archive native copy (recommended)" : "☐ Archive native copy"
				ws := make([dynamic]f32, 0, 3, context.temp_allocator)
				if ia.can_archive do append(&ws, atlas_pill_w(arch_lbl))
				btn_start := len(ws)
				append(&ws, atlas_pill_w("Cancel"), atlas_pill_w(ok_lbl))
				rows := ui_flow_rows(ws[:], inner_w, px(SP_2))
				for r in rows {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
						for idx in r[0] ..< r[1] {
							if idx == btn_start && len(rows) == 1 do spacer()
							if ia.can_archive && idx == 0 {
								atlas_pill_btn(clay.ID("atlas_inst_adopt_arch"), arch_lbl, {what = .Inst_Adopt_Toggle_Archive}, active = ia.archive_source)
							} else if idx == btn_start {
								atlas_pill_btn(clay.ID("atlas_inst_adopt_no"), "Cancel", {what = .Inst_Adopt_Cancel})
							} else {
								atlas_pill_btn(clay.ID("atlas_inst_adopt_ok"), ok_lbl, {what = .Inst_Adopt_Confirm}, active = !busy_conf && !busy_prev)
							}
						}
					}
				}
			}
		}
	}
}

@(private = "file")
atlas_rule_proposal_card :: proc(p: Atlas_Rule_Proposal_Row, i: int, w: f32, ns: string) {
	th := theme()
	inner_w := max(px(60), w - px(2 * SP_2))
	cap_n := p.target_kind == "project" ? 200 : 150
	if clay.UI(clay.ID(fmt.tprintf("atlas_%s_rp", ns), u32(i)))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(p.safety_loosening ? th.error : with_alpha(th.waiting, 0.75)), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
	}) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			atlas_badge(p.target_kind == "project" ? "Project rule" : "Global rule", th.accent)
			clay.TextDynamic(clip(p.rel_key != "" ? p.rel_key : p.target_file, max(px(60), w - px(220)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
			if p.safety_loosening do atlas_badge("safety loosening", th.error)
			spacer()
			clay.TextDynamic(fmt.tprintf("%+d lines (cap %d)", p.line_delta, cap_n), txt_single(th.text_muted, FONT_UI_SMALL))
		}
		clay.TextDynamic(clip(fmt.tprintf("Applies to: %s", p.target_kind == "project" ? (p.rel_key != "" ? p.rel_key : "This project") : "All projects"), inner_w, FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
		if p.summary != "" {
			s_txt, _ := wrap_clip(fmt.tprintf("What changes: %s", p.summary), inner_w, 3, FONT_UI_SMALL)
			clay.TextDynamic(s_txt, {textColor = cc(th.text), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
		}
		rationale := p.why != "" ? p.why : p.evidence
		if rationale != "" {
			r_txt, _ := wrap_clip(fmt.tprintf("Why: %s", rationale), inner_w, 4, FONT_UI_SMALL)
			clay.TextDynamic(r_txt, {textColor = cc(th.text_muted), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
		}
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			if p.mutating {
				atlas_updating_label()
			} else {
				atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_rp_ok", ns), u32(i)), "Turn on", {what = .Rule_Approve, idx = i}, active = true)
				atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_rp_no", ns), u32(i)), "Reject", {what = .Rule_Reject, idx = i})
			}
		}
	}
}

@(private = "file")
atlas_tab_skills_rules :: proc(w: f32) {
	th := theme()
	q := strings.trim_space(tf_text(&atlas_page.sr_field))
	sf := &atlas_page.tab_scope_filter
	inner_w := max(px(80), w - px(2 * SP_2))
	focused_proj := atlas_focused_project_root(context.temp_allocator)

	// Single clean Search bar + Refresh button
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		focused := state.focus_widget == "atlas_sr_search"
		ui_text_input({
			box_id      = clay.ID("atlas_sr_box"),
			text_id     = clay.ID("atlas_sr_text"),
			field       = &atlas_page.sr_field,
			placeholder = "Search instructions, skills, rules, and policies…",
			focused     = focused,
			height      = ROW_H,
			radius      = RADIUS_MD,
			weight      = FONT_UI_SMALL,
		})
		if q != "" {
			atlas_pill_btn(clay.ID("atlas_sr_clear"), "Clear", {what = .Sr_Search_Clear})
		}
		atlas_pill_btn(clay.ID("atlas_sr_refresh"), "Refresh", {what = .Ledger_Refresh})
	}

	// Active tab-scope filter chip ("Atlas: what's applied to this tab")
	if sf.active {
		if clay.UI(clay.ID("atlas_sr_scope_chip"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_2), childAlignment = {y = .Center}},
			backgroundColor = cc(with_alpha(th.accent, 0.10)),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(with_alpha(th.accent, 0.45)), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			clay.TextDynamic(clip(fmt.tprintf("Applied to: %s", sf.label), max(px(80), w - px(100)), FONT_UI_SMALL), txt(th.text, FONT_UI_SMALL))
			spacer()
			atlas_pill_btn(clay.ID("atlas_sr_scope_clear"), "Clear", {what = .Sr_Scope_Clear})
		}
	}

	// Section 1: Instructions (Global + Per-Harness Overrides + Effective Preview + Native Discovery)
	atlas_instructions_section(w, q)

	// Subagent Profiles card (peer of Instructions so a failed instructions_get never hides it)
	atlas_subagent_profiles_card(inner_w, q, focused_proj)

	// Tracked Atlas Rules & Hygiene (right below Instructions)
	{
		lint_lbl := atlas_op_in_flight(.Drift_Lint) ? "Linting…" : "Run Drift Lint"
		prune_lbl := atlas_op_in_flight(.Rule_Prune) ? "Checking…" : "Check Pruning"
		show_ld := atlas_page.rules_loaded && atlas_load_show_header(atlas_page.rules_load)
		tws := make([dynamic]f32, 0, 4, context.temp_allocator)
		append(&tws, text_w("Tracked Atlas Rules & Hygiene", WEIGHT_BOLD))
		if show_ld do append(&tws, text_w("Loading…", FONT_UI_SMALL))
		btn_idx := len(tws)
		append(&tws, atlas_pill_w(lint_lbl), atlas_pill_w(prune_lbl))
		trows := ui_flow_rows(tws[:], w, px(SP_2))
		for r in trows {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					if idx == btn_idx && len(trows) == 1 do spacer()
					if idx == 0 {
						clay.Text("Tracked Atlas Rules & Hygiene", txt_single(th.text, WEIGHT_BOLD))
					} else if show_ld && idx == 1 {
						clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
					} else if idx == btn_idx {
						atlas_pill_btn(clay.ID("atlas_rule_lint"), lint_lbl, {what = .Rule_Drift_Lint})
					} else {
						atlas_pill_btn(clay.ID("atlas_rule_prune"), prune_lbl, {what = .Rule_Prune})
					}
				}
			}
		}
	}
	if atlas_page.rules_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load tracked rules: %s — click Refresh to retry.", atlas_page.rules_load.err), inner_w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
	}
	if atlas_page.drift_summary != "" {
		clay.TextDynamic(clip(atlas_page.drift_summary, w, FONT_UI_SMALL), txt(th.accent, FONT_UI_SMALL))
	}

	shown_rules := 0
	for tr, i in atlas_page.tracked_rules {
		if !tr.matches_tab_scope do continue
		if !atlas_search_matches(q, tr.rule_id, tr.target_kind, tr.rel_key, tr.target_file, tr.summary, tr.status) do continue
		shown_rules += 1
		cap_n := tr.target_kind == "project" ? 200 : 150
		scol := tr.status == "active" ? th.done : th.text_muted
		if clay.UI(clay.ID("atlas_trule", u32(i)))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
			backgroundColor = cc(th.bg_elevated),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				atlas_badge(tr.target_kind != "" ? tr.target_kind : "global", th.accent)
				clay.TextDynamic(clip(tr.rel_key != "" ? tr.rel_key : tr.target_file, max(px(60), w - px(220)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
				atlas_badge(tr.status != "" ? tr.status : "active", scol)
				spacer()
				clay.TextDynamic(fmt.tprintf("%d / %d lines", tr.line_count, cap_n), txt_single(th.text_muted, FONT_UI_SMALL))
			}
			clay.TextDynamic(clip(fmt.tprintf("Applies to: %s", tr.target_kind == "project" ? (tr.rel_key != "" ? tr.rel_key : "Project") : "All projects"), inner_w, FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
			if tr.summary != "" {
				s_txt, _ := wrap_clip(tr.summary, inner_w, 2, FONT_UI_SMALL)
				clay.TextDynamic(s_txt, {textColor = cc(th.text_secondary), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
			}
			impact_s := "Tracking"
			if tr.baseline_rate > 0 && tr.current_rate < tr.baseline_rate {
				impact_s = "Fewer retries so far"
			} else if tr.baseline_rate > 0 && tr.current_rate >= tr.baseline_rate {
				impact_s = "No clear change yet"
			}
			clay.TextDynamic(clip(impact_s, inner_w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
	if shown_rules == 0 {
		if !atlas_page.rules_loaded && atlas_page.rules_load.loading {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		} else if !atlas_page.rules_loaded && atlas_page.rules_load.err != "" {
			// Error already shown above; do not show empty-state copy.
		} else {
			msg := len(atlas_page.tracked_rules) == 0 ? "No tracked Atlas rules yet." : "No instruction rules match this filter."
			atlas_wrap_text(msg, w, th.text_muted, 3)
		}
	}

	// Section 2: Unified Skills Library (Deckhand + Native + Atlas learned + Shadowed)
	dh_all_slugs := make(map[string]bool, len(atlas_page.skills), context.temp_allocator)
	for sk in atlas_page.skills {
		sl := strings.to_lower(strings.trim_space(sk.name), context.temp_allocator)
		if sl != "" do dh_all_slugs[sl] = true
	}
	seen_adopt_slugs := make(map[string]bool, len(atlas_page.native_skills), context.temp_allocator)
	adoptable_native_n := 0
	for ns in atlas_page.native_skills {
		if ns.already_in_deckhand do continue
		sl := strings.to_lower(strings.trim_space(ns.name), context.temp_allocator)
		if !core.skill_name_ok(sl) || dh_all_slugs[sl] || seen_adopt_slugs[sl] do continue
		seen_adopt_slugs[sl] = true
		adoptable_native_n += 1
	}
	dirty_assets_n := 0
	for sk in atlas_page.skills {
		if sk.status != "archived" && sk.assets_dirty {
			dirty_assets_n += 1
		}
	}
	archived_sk_n := atlas_archived_skills_count(q)
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
		clay.Text("Skills", txt(th.text, WEIGHT_BOLD))
		if atlas_page.skills_loaded && atlas_load_show_header(atlas_page.skills_load) {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		}
		if adoptable_native_n > 0 {
			bulk_prev := atlas_page.skill_adopt_load.loading && atlas_page.skill_adopt_op == .Bulk_Preview
			atlas_pill_btn(clay.ID("atlas_sk_adopt_all"), bulk_prev ? "Previewing…" : fmt.tprintf("Adopt all native (%d)…", adoptable_native_n), {what = .Skills_Adopt_All_Start}, active = atlas_page.skills_adopt_all.active && !bulk_prev)
		}
		if dirty_assets_n > 0 {
			syncing_all := atlas_page.skills_trust_all_load.loading
			atlas_pill_btn(clay.ID("atlas_sk_trust_all"), syncing_all ? "Syncing…" : fmt.tprintf("Sync all updated files (%d)", dirty_assets_n), {what = .Skills_Trust_All}, active = !syncing_all)
		}
		spacer()
		for flt in Atlas_Skill_Filter {
			flbl := (flt == .Archived && archived_sk_n > 0) ? fmt.tprintf("Archived (%d)", archived_sk_n) : ATLAS_SKILL_FILTER_LABELS[flt]
			atlas_pill_btn(clay.ID("atlas_sk_filter", u32(flt)), flbl, {what = .Skill_Filter, idx = int(flt)}, active = atlas_page.skill_filter == flt)
		}
	}
	if atlas_page.skills_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load skills: %s — click Refresh to retry.", atlas_page.skills_load.err), inner_w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
	}

	// Inline Bulk Adopt All confirmation banner
	if atlas_page.skills_adopt_all.active {
		ba := &atlas_page.skills_adopt_all
		if clay.UI(clay.ID("atlas_sk_adopt_all_card"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
			backgroundColor = cc(with_alpha(th.accent, 0.08)),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(with_alpha(th.accent, 0.65)), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			title := ba.count == 1 ? "Adopt 1 Native Skill into Deckhand" : fmt.tprintf("Adopt %d Native Skills into Deckhand", ba.count)
			clay.TextDynamic(clip(title, inner_w, WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
			if ba.skipped_count > 0 {
				atlas_wrap_text(fmt.tprintf("%d skipped (already in Deckhand or duplicate slug). Symlinked skills are copied safely without archiving.", ba.skipped_count), inner_w, th.text_secondary, 3)
			} else {
				atlas_wrap_text("Symlinked skills are copied safely without archiving. Archived copies are reversible in History.", inner_w, th.text_secondary, 3)
			}
			{
				arch_lbl := ba.archive_source ? "☑ Archive native copies & clean symlinks" : "☐ Archive native copies & clean symlinks"
				bulk_conf := atlas_page.skill_adopt_load.loading && atlas_page.skill_adopt_op == .Bulk_Confirm
				ok_lbl := bulk_conf ? "Adopting…" : "Confirm Adopt All"
				bws := [3]f32{atlas_pill_w(arch_lbl), atlas_pill_w("Cancel"), atlas_pill_w(ok_lbl)}
				brows := ui_flow_rows(bws[:], inner_w, px(SP_2))
				for r in brows {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
						for idx in r[0] ..< r[1] {
							if idx == 1 && len(brows) == 1 do spacer()
							switch idx {
							case 0: atlas_pill_btn(clay.ID("atlas_sk_adopt_all_arch"), arch_lbl, {what = .Skills_Adopt_All_Toggle_Archive}, active = ba.archive_source)
							case 1: atlas_pill_btn(clay.ID("atlas_sk_adopt_all_no"), "Cancel", {what = .Skills_Adopt_All_Cancel})
							case 2: atlas_pill_btn(clay.ID("atlas_sk_adopt_all_ok"), ok_lbl, {what = .Skills_Adopt_All_Confirm}, active = !bulk_conf)
							}
						}
					}
				}
			}
		}
	}

	// Inline Skill Adopt confirmation banner
	if atlas_page.skill_adopt.active {
		sa := &atlas_page.skill_adopt
		if clay.UI(clay.ID("atlas_sk_adopt_card"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
			backgroundColor = cc(with_alpha(th.accent, 0.08)),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(with_alpha(th.accent, 0.65)), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.TextDynamic(clip(fmt.tprintf("Adopt Native Skill “%s” into Deckhand", sa.slug), max(px(80), inner_w - px(120)), WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
				if sa.file_count > 0 {
					atlas_badge(sa.file_count == 1 ? "+1 sibling file" : fmt.tprintf("+%d sibling files", sa.file_count), th.text_secondary)
				}
				spacer()
			}
			clay.TextDynamic(clip(fmt.tprintf("From: %s (%s · %s)", sa.source_path, sa.harness, sa.account), inner_w, FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
			if sa.asset_files != "" {
				clay.TextDynamic(clip(fmt.tprintf("Sibling files: %s", sa.asset_files), inner_w, FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
			}
			if sa.conflict {
				alt := atlas_skill_alt_slug(sa.slug, context.temp_allocator)
				atlas_wrap_text(fmt.tprintf("A Deckhand skill named “%s” already exists at skills/%s/. Adopt under a new name instead:", sa.slug, sa.slug), inner_w, th.waiting, 3)
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					atlas_pill_btn(clay.ID("atlas_sk_adopt_rename"), clip(fmt.tprintf("Adopt as %s", alt), max(px(80), inner_w - atlas_pill_w("Cancel") - px(SP_2)), FONT_UI_SMALL), {what = .Native_Skill_Adopt_Rename}, active = true)
					spacer()
					atlas_pill_btn(clay.ID("atlas_sk_adopt_no"), "Cancel", {what = .Native_Skill_Adopt_Cancel})
				}
			} else {
				// Target project scope selector for adopted skill
				adopt_picker_open := atlas_page.skill_picker.mode == .Adopt_Single
				is_sa_global := strings.trim_space(sa.projects) == ""
				is_sa_focused := focused_proj != "" && strings.trim_space(sa.projects) == focused_proj
				is_sa_custom := !is_sa_global && !is_sa_focused
				{
					foc_lbl := focused_proj != "" ? clip(fmt.tprintf("Only %s", filepath.base(focused_proj)), max(px(80), inner_w * 0.35), FONT_UI_SMALL) : ""
					pick_lbl := "Choose projects…"
					if is_sa_custom {
						n_sel := strings.count(sa.projects, ",") + 1
						pick_lbl = n_sel == 1 ? fmt.tprintf("Only %s ▾", filepath.base(sa.projects)) : fmt.tprintf("%d projects ▾", n_sel)
					}
					sws := make([dynamic]f32, 0, 4, context.temp_allocator)
					append(&sws, text_w("Scope:", FONT_UI_SMALL), atlas_pill_w("Global"))
					if focused_proj != "" do append(&sws, atlas_pill_w(foc_lbl))
					append(&sws, atlas_pill_w(pick_lbl))
					for r in ui_flow_rows(sws[:], inner_w, px(SP_1)) {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							for idx in r[0] ..< r[1] {
								if idx == 0 {
									clay.Text("Scope:", txt_single(th.text_muted, FONT_UI_SMALL))
								} else if idx == 1 {
									atlas_pill_btn(clay.ID("atlas_sk_adopt_sc_global"), "Global", {what = .Native_Skill_Adopt_Scope_Global}, active = is_sa_global && !adopt_picker_open)
								} else if focused_proj != "" && idx == 2 {
									atlas_pill_btn(clay.ID("atlas_sk_adopt_sc_focused"), foc_lbl, {what = .Native_Skill_Adopt_Scope_Focused}, active = is_sa_focused && !adopt_picker_open)
								} else {
									atlas_pill_btn(clay.ID("atlas_sk_adopt_sc_pick"), pick_lbl, {what = .Native_Skill_Adopt_Scope_Pick}, active = adopt_picker_open || is_sa_custom)
								}
							}
						}
					}
				}
				if adopt_picker_open {
					atlas_skill_picker_layout(inner_w, focused_proj, for_adopt = true)
				}
				{
					sk_conf := atlas_page.skill_adopt_load.loading && atlas_page.skill_adopt_op == .Single_Confirm
					sk_prev := atlas_page.skill_adopt_load.loading && atlas_page.skill_adopt_op == .Single_Preview
					ok_lbl := sk_conf ? "Adopting…" : (sk_prev ? "Previewing…" : "Confirm Adopt")
					if !sa.can_archive {
						why := sa.has_symlink_ancestor ? "Archive disabled: inside a symlinked folder (copy-only)" : "Archive disabled: source is read-only (copy-only)"
						atlas_wrap_text(why, inner_w, th.text_muted, 2)
					}
					arch_lbl := sa.archive_source ? "☑ Archive native copy (recommended)" : "☐ Archive native copy"
					ws := make([dynamic]f32, 0, 3, context.temp_allocator)
					if sa.can_archive do append(&ws, atlas_pill_w(arch_lbl))
					btn_start := len(ws)
					append(&ws, atlas_pill_w("Cancel"), atlas_pill_w(ok_lbl))
					rows := ui_flow_rows(ws[:], inner_w, px(SP_2))
					for r in rows {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
							for idx in r[0] ..< r[1] {
								if idx == btn_start && len(rows) == 1 do spacer()
								if sa.can_archive && idx == 0 {
									atlas_pill_btn(clay.ID("atlas_sk_adopt_arch"), arch_lbl, {what = .Native_Skill_Adopt_Toggle_Archive}, active = sa.archive_source)
								} else if idx == btn_start {
									atlas_pill_btn(clay.ID("atlas_sk_adopt_no"), "Cancel", {what = .Native_Skill_Adopt_Cancel})
								} else {
									atlas_pill_btn(clay.ID("atlas_sk_adopt_ok"), ok_lbl, {what = .Native_Skill_Adopt_Confirm}, active = !sk_conf && !sk_prev)
								}
							}
						}
					}
				}
			}
		}
	}

	show_deckhand := atlas_page.skill_filter != .Native
	show_native := atlas_page.skill_filter == .All || atlas_page.skill_filter == .Native

	shown_sk := 0
	if show_deckhand {
		for sk, i in atlas_page.skills {
			is_arch := sk.status == "archived"
			if atlas_page.skill_filter == .Archived {
				if !is_arch do continue
			} else {
				if is_arch do continue
			}
			if !sk.matches_tab_scope do continue
			if atlas_page.skill_filter == .Atlas_Learned && sk.created_by == "user" do continue
			if atlas_page.skill_filter == .Shadowed && len(sk.shadowed_by) == 0 do continue
			if !atlas_search_matches(q, sk.name, sk.description, sk.status, sk.created_by, sk.scope_projects, sk.scope_harnesses, sk.scope_models) do continue
			atlas_skill_card(sk, i, w, "sr", focused_proj)
			shown_sk += 1
		}
	}
	if show_native {
		for ns, ni in atlas_page.native_skills {
			if sf.active && sf.harness != "" {
				matches_h := ns.harness == sf.harness || ((sf.harness == "codex" || sf.harness == "agy" || sf.harness == "copilot") && ns.also_codex)
				if !matches_h do continue
			}
			if !atlas_search_matches(q, ns.name, ns.description, ns.harness, ns.account, ns.source_path) do continue
			atlas_native_skill_card(ns, ni, w)
			shown_sk += 1
		}
	}
	if shown_sk == 0 {
		if !atlas_page.skills_loaded && atlas_page.skills_load.loading {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		} else if !atlas_page.skills_loaded && atlas_page.skills_load.err != "" {
			// Error already shown above; do not show empty-state copy.
		} else {
			msg := (len(atlas_page.skills) == 0 && len(atlas_page.native_skills) == 0) ? "No Deckhand or native skills found yet." : "No skills match this filter."
			atlas_wrap_text(msg, w, th.text_muted, 3)
		}
	}

	// Section 3: Runtime Policies & Guardrails
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Runtime Policies & Guardrails", txt(th.text, WEIGHT_BOLD))
		if atlas_page.pol_loaded && atlas_load_show_header(atlas_page.pol_load) {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		}
		spacer()
		atlas_pill_btn(clay.ID("atlas_sr_suggest"), atlas_op_in_flight(.Policy_Suggest) ? "Checking…" : "Check past sessions for loops", {what = .Policy_Suggest})
	}
	if atlas_page.pol_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load policies: %s — click Refresh to retry.", atlas_page.pol_load.err), inner_w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
	}
	shown_pol := 0
	for p, i in atlas_page.policies {
		if !p.matches_tab_scope do continue
		if !atlas_search_matches(q, p.id, p.kind, p.rule, atlas_policy_title(p.kind, p.rule), p.scope_projects, p.scope_harnesses, p.scope_models, p.shadow_summary, p.why) do continue
		atlas_policy_card(p, i, w)
		shown_pol += 1
	}
	if shown_pol == 0 {
		if !atlas_page.pol_loaded && atlas_page.pol_load.loading {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		} else if !atlas_page.pol_loaded && atlas_page.pol_load.err != "" {
			// Error already shown above; do not show empty-state copy.
		} else {
			msg := len(atlas_page.policies) == 0 ? "No runtime policies or guardrails active yet. Check past sessions to detect recurring loops or prose-rule violations." : "No runtime policies match this filter."
			clay.TextDynamic(msg, {textColor = cc(th.text_muted), fontId = FONT_UI_SMALL, wrapMode = .Words})
		}
	}
}

// ---- Tab 5: Mods (strictly Lua mods only) ----

@(private = "file")
atlas_mod_card :: proc(m: Atlas_Mod_Row, i: int, w: f32, ns: string) {
	th := theme()
	has_pending := atlas_mod_is_pending(m)
	blamed := m.status == "disabled_blame" || m.status == "error" || m.status == "out_of_band"
	bcol := blamed ? th.error : (has_pending ? th.waiting : th.border)
	scol := blamed ? th.error : (has_pending ? th.waiting : (m.status == "loaded" ? th.done : th.text_muted))
	if clay.UI(clay.ID(fmt.tprintf("atlas_%s_mod", ns), u32(i)))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(bcol), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
	}) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			title := m.name != "" ? m.name : m.id
			clay.TextDynamic(clip(title, max(px(60), w - px(180)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
			status_label := has_pending && m.status != "pending_approval" && m.status != "out_of_band" ? fmt.tprintf("%s (update)", m.status) : m.status
			atlas_badge(status_label != "" ? status_label : "unknown", scol)
			spacer()
			ver_s := fmt.tprintf("v%s · %d err", m.version != "" ? m.version : "0", m.errors)
			clay.TextDynamic(ver_s, txt_single(th.text_muted, FONT_UI_SMALL))
		}
		caps_s := has_pending && m.pending_caps != "" ? m.pending_caps : m.caps
		if caps_s != "" {
			clay.TextDynamic(clip(fmt.tprintf("Capabilities: %s", caps_s), max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
		}
		if m.claim != "" || m.metric != "" {
			cm := m.claim != "" && m.metric != "" ? fmt.tprintf("Claim: %s · Metric: %s", m.claim, m.metric) : (m.claim != "" ? m.claim : m.metric)
			clay.TextDynamic(clip(cm, max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
		}
		if m.last_error != "" {
			clay.TextDynamic(clip(m.last_error, max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
		}
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			if atlas_page.overview.mods_dir != "" && m.id != "" {
				atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_mview", ns), u32(i)), "View init.lua", {what = .Mod_View_Code, idx = i})
			}
			if m.mutating {
				atlas_updating_label()
			} else {
				if has_pending {
					atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_mok", ns), u32(i)), "Approve", {what = .Mod_Approve, idx = i}, active = true)
				} else if (m.status == "disabled" || m.status == "disabled_blame") && m.hash != "" {
					atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_mok", ns), u32(i)), "Enable", {what = .Mod_Approve, idx = i}, active = true)
				}
				if m.status != "disabled" && m.status != "disabled_blame" {
					atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_mdis", ns), u32(i)), "Disable", {what = .Mod_Disable, idx = i})
				}
				atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_mrev", ns), u32(i)), "Revert", {what = .Mod_Revert, idx = i})
				if m.status == "loaded" {
					atlas_pill_btn(clay.ID(fmt.tprintf("atlas_%s_mrel", ns), u32(i)), "Reload", {what = .Mod_Reload, idx = i})
				}
			}
		}
	}
}

@(private = "file")
atlas_tab_mods :: proc(w: f32) {
	th := theme()
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Lua Mods", txt(th.text, WEIGHT_BOLD))
		if atlas_page.mods_loaded && atlas_load_show_header(atlas_page.mods_load) {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		}
		spacer()
		atlas_pill_btn(clay.ID("atlas_mod_reload_all"), "Reload all", {what = .Mod_Reload_All})
		atlas_pill_btn(clay.ID("atlas_mod_refresh"), "Refresh", {what = .Ledger_Refresh})
		atlas_pill_btn(clay.ID("atlas_mod_safe"), atlas_op_in_flight(.Mod_Restart_Safe) ? "Stopping…" : "Restart without mods", {what = .Mod_Restart_Safe}, warn = true)
	}
	if atlas_page.ov_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load Atlas overview: %s — click Refresh to retry.", atlas_page.ov_load.err), w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
	}
	if atlas_page.mods_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load mods: %s — click Refresh to retry.", atlas_page.mods_load.err), w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
	}
	if len(atlas_page.mods) == 0 {
		if !atlas_page.mods_loaded && atlas_page.mods_load.loading {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		} else if !atlas_page.mods_loaded && atlas_page.mods_load.err != "" {
			// Error already shown above; do not show empty-state copy.
		} else {
			clay.Text("No Lua mods installed yet.", txt(th.text_muted, FONT_UI_SMALL))
		}
		return
	}
	for m, i in atlas_page.mods {
		atlas_mod_card(m, i, w, "tab")
	}
}

// ---- Tab 6: Jobs ----

@(private = "file")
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

@(private = "file")
atlas_tab_jobs :: proc(w: f32) {
	th := theme()
	atlas_jobs_sync_ids()
	ov := &atlas_page.overview

	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Scheduled Jobs", txt(th.text, WEIGHT_BOLD))
		if (!ov.loaded && atlas_page.ov_load.loading) || (ov.loaded && atlas_load_show_header(atlas_page.ov_load)) {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		}
		spacer()
		atlas_pill_btn(clay.ID("atlas_job_refresh"), "Refresh", {what = .Ledger_Refresh})
		atlas_pill_btn(clay.ID("atlas_job_new"), "New job…", {what = .Job_New}, active = true)
	}
	if atlas_page.ov_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load Atlas overview: %s — click Refresh to retry.", atlas_page.ov_load.err), w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
	}
	if len(state.jobs) == 0 {
		atlas_wrap_text("No scheduled jobs yet. Create a job to run Atlas or coding agents on a schedule.", w, th.text_muted, 3)
		return
	}
	for j, i in state.jobs {
		is_curator := j.id == "atlas-weekly-curator"
		if clay.UI(clay.ID("atlas_job", u32(i)))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
			backgroundColor = cc(th.bg_elevated),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(is_curator ? with_alpha(th.accent, 0.7) : th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				name := j.name != "" ? j.name : j.id
				clay.TextDynamic(clip(name, max(px(60), w - px(240)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
				if is_curator do atlas_badge("weekly curator", th.accent)
				spacer()
				if is_curator && ov.curator_report_md != "" {
					atlas_pill_btn(clay.ID("atlas_job_curator_open"), "Open latest report", {what = .Curator_Report_Open})
				}
				atlas_pill_btn(clay.ID("atlas_job_open", u32(i)), "Open", {what = .Job_Open, idx = i})
				atlas_pill_btn(clay.ID("atlas_job_run", u32(i)), "Run Now", {what = .Job_Run, idx = i}, active = true)
			}
			sub := j.paused ? "paused" : (j.schedule != "" ? j.schedule : "manual")
			if j.last_headline != "" do sub = fmt.tprintf("%s · %s", sub, j.last_headline)
			clay.TextDynamic(clip(sub, max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
		}
	}
}

// ---- Tab 7: History & Safety (Single home for Dials, Budget, Breaker, Dismissed, Change Log) ----

@(private = "file")
atlas_tab_history_safety :: proc(w: f32) {
	th := theme()
	ov := &atlas_page.overview

	// Safety Controls & Meters Card
	if clay.UI(clay.ID("atlas_safety_card"))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_3)), childGap = pu(SP_2), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc((ov.rev_tripped || ov.mod_tripped) ? th.error : th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
	}) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			clay.Text("Master Switches & Learning Toggles", txt(th.text, WEIGHT_BOLD))
			if (!ov.loaded && atlas_page.ov_load.loading) || (ov.loaded && atlas_load_show_header(atlas_page.ov_load)) {
				clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
			}
		}
		if atlas_page.ov_load.err != "" {
			clay.TextDynamic(clip(fmt.tprintf("Could not load Atlas overview: %s — click Refresh to retry.", atlas_page.ov_load.err), max(px(80), w - px(2 * SP_3)), FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
		}
		if w >= px(760) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				atlas_pill_btn(clay.ID("atlas_sw_learns"), state.settings.atlas_learns ? "Atlas learns: ON" : "Atlas learns: OFF", {what = .Atlas_Learns}, active = state.settings.atlas_learns)
				atlas_pill_btn(clay.ID("atlas_sw_mods"), state.settings.mods_enabled ? "Mods: ON" : "Mods: OFF", {what = .Mods_Enabled}, active = state.settings.mods_enabled)
				atlas_pill_btn(clay.ID("atlas_sw_recall"), state.settings.prompt_recall_enabled ? "Only-when-relevant notes: ON" : "Only-when-relevant notes: OFF", {what = .Prompt_Recall}, active = state.settings.prompt_recall_enabled)
				atlas_pill_btn(clay.ID("atlas_sw_cross_proj"), state.settings.memory_cross_project ? "Cross-project search: ON" : "Cross-project search: OFF", {what = .Memory_Cross_Project}, active = state.settings.memory_cross_project)
				atlas_pill_btn(clay.ID("atlas_sw_hide_rows"), state.settings.mod_allow_hide_rows ? "Mod hide rows: ON" : "Mod hide rows: OFF", {what = .Mod_Allow_Hide_Rows}, active = state.settings.mod_allow_hide_rows)
			}
		} else if w >= px(560) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				atlas_pill_btn(clay.ID("atlas_sw_learns"), state.settings.atlas_learns ? "Atlas learns: ON" : "Atlas learns: OFF", {what = .Atlas_Learns}, active = state.settings.atlas_learns)
				atlas_pill_btn(clay.ID("atlas_sw_mods"), state.settings.mods_enabled ? "Mods: ON" : "Mods: OFF", {what = .Mods_Enabled}, active = state.settings.mods_enabled)
				atlas_pill_btn(clay.ID("atlas_sw_recall"), state.settings.prompt_recall_enabled ? "Only-when-relevant notes: ON" : "Only-when-relevant notes: OFF", {what = .Prompt_Recall}, active = state.settings.prompt_recall_enabled)
				atlas_pill_btn(clay.ID("atlas_sw_hide_rows"), state.settings.mod_allow_hide_rows ? "Mod hide rows: ON" : "Mod hide rows: OFF", {what = .Mod_Allow_Hide_Rows}, active = state.settings.mod_allow_hide_rows)
			}
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				atlas_pill_btn(clay.ID("atlas_sw_cross_proj"), state.settings.memory_cross_project ? "Cross-project search: ON" : "Cross-project search: OFF", {what = .Memory_Cross_Project}, active = state.settings.memory_cross_project)
			}
		} else {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				atlas_pill_btn(clay.ID("atlas_sw_learns"), state.settings.atlas_learns ? "Atlas learns: ON" : "Atlas learns: OFF", {what = .Atlas_Learns}, active = state.settings.atlas_learns)
				atlas_pill_btn(clay.ID("atlas_sw_mods"), state.settings.mods_enabled ? "Mods: ON" : "Mods: OFF", {what = .Mods_Enabled}, active = state.settings.mods_enabled)
			}
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				atlas_pill_btn(clay.ID("atlas_sw_recall"), state.settings.prompt_recall_enabled ? "Only-when-relevant notes: ON" : "Only-when-relevant notes: OFF", {what = .Prompt_Recall}, active = state.settings.prompt_recall_enabled)
				atlas_pill_btn(clay.ID("atlas_sw_hide_rows"), state.settings.mod_allow_hide_rows ? "Mod hide rows: ON" : "Mod hide rows: OFF", {what = .Mod_Allow_Hide_Rows}, active = state.settings.mod_allow_hide_rows)
			}
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				atlas_pill_btn(clay.ID("atlas_sw_cross_proj"), state.settings.memory_cross_project ? "Cross-project search: ON" : "Cross-project search: OFF", {what = .Memory_Cross_Project}, active = state.settings.memory_cross_project)
			}
		}

		clay.Text("Safety Dials", txt(th.text, WEIGHT_BOLD))
		areas := [3]struct{ area: core.Safety_Area, label: string }{
			{.Mods, "Mods"},
			{.Atlas_Memory, "Atlas Memory"},
			{.Atlas_Skills, "Atlas Skills"},
		}
		for ar in areas {
			cur := core.safety_dial_of(ar.area)
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.TextDynamic(ar.label, txt_single(th.text_secondary, FONT_UI_SMALL))
				spacer()
				levels := [3]struct{ level: core.Safety_Dial, label: string }{
					{.Strict, "Strict"},
					{.Balanced, "Balanced"},
					{.Free, "Free"},
				}
				for lv in levels {
					code := int(ar.area) * 4 + int(lv.level)
					atlas_pill_btn(clay.ID("atlas_adial", u32(code)), lv.label, {what = .Dial_Area, idx = code}, active = cur == lv.level)
				}
			}
		}

		// Review Model picker row
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			clay.Text("Review model", txt(th.text_secondary, FONT_UI_SMALL))
			spacer()
			rm := state.settings.review_model != "" ? state.settings.review_model : "Pick a review model"
			atlas_pill_btn(clay.ID("atlas_review_model"), fmt.tprintf("%s ▾", clip(rm, max(px(80), w * 0.45), FONT_UI_SMALL)), {what = .Review_Model})
		}
		if prov_err := atlas_review_provider_err(); prov_err != "" {
			clay.TextDynamic(clip(prov_err, max(px(80), w - px(2 * SP_3)), FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
		}

		// 24h Review Token Budget (single home)
		limit := ov.budget_daily_limit > 0 ? ov.budget_daily_limit : 50_000
		used := ov.budget_used_24h
		bfrac := f32(used) / f32(max(limit, 1))
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), layoutDirection = .TopToBottom}}) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.Text("24h Review Token Budget", txt(th.text_secondary, FONT_UI_SMALL))
				spacer()
				clay.TextDynamic(fmt.tprintf("%s / %s tokens (%s left)", atlas_fmt_tokens(used), atlas_fmt_tokens(limit), atlas_fmt_tokens(ov.budget_remaining)), txt_single(bfrac >= 0.9 ? th.waiting : th.text_muted, FONT_UI_SMALL))
			}
			atlas_meter_bar(bfrac, bfrac >= 0.9 ? th.waiting : th.accent)
		}

		// 7d Undo Rate (30% breaker) or Inbox Dismiss Rate (75% breaker)
		worst_rate := max(ov.rev_undo_rate, ov.mod_undo_rate)
		rev_undo_tripped := ov.rev_total >= 5 && ov.rev_undo_rate > 0.30
		undo_tripped := rev_undo_tripped || ov.mod_tripped || (ov.rev_tripped && !ov.rev_dismiss_tripped)
		show_dismiss := ov.rev_dismiss_tripped && !undo_tripped
		if show_dismiss {
			dpct_i := int(ov.rev_dismiss_rate_pct + 0.5)
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), layoutDirection = .TopToBottom}}) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					clay.Text("7-day Inbox Dismiss Rate (75% auto-pause)", txt(th.text_secondary, FONT_UI_SMALL))
					spacer()
					d_txt := fmt.tprintf("%d%% (%d/%d) — paused", dpct_i, ov.rev_dismiss_dismissed, ov.rev_dismiss_decided)
					clay.TextDynamic(d_txt, txt_single(th.error, FONT_UI_SMALL))
				}
				atlas_meter_bar(f32(ov.rev_dismiss_rate_pct / 75.0), th.error)
			}
		} else {
			tripped := undo_tripped
			pct_i := int(worst_rate * 100.0 + 0.5)
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), layoutDirection = .TopToBottom}}) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					clay.Text("7-day Undo Rate (30% auto-pause)", txt(th.text_secondary, FONT_UI_SMALL))
					spacer()
					u_txt := tripped ? fmt.tprintf("%d%% — paused", pct_i) : fmt.tprintf("%d%% / 30%%", pct_i)
					clay.TextDynamic(u_txt, txt_single(tripped ? th.error : (pct_i >= 20 ? th.waiting : th.text_muted), FONT_UI_SMALL))
				}
				atlas_meter_bar(f32(worst_rate / 0.30), tripped ? th.error : (pct_i >= 20 ? th.waiting : th.done))
			}
		}

		// Emergency Pauses + Manual Review / Curator triggers
		{
			lp := state.settings.learning_paused || ov.rev_tripped
			mp := state.settings.mods_paused || ov.mod_tripped
			l_lbl := lp ? "Resume Learning" : "Pause Learning"
			m_lbl := mp ? "Resume Mods" : "Pause Mods"
			r_lbl := atlas_op_in_flight(.Review_Run) ? "Reviewing…" : "Review last session now"
			c_lbl := atlas_op_in_flight(.Curator_Run) ? "Running…" : "Run Curator report"
			has_rep := ov.curator_report_md != ""
			hsws := make([dynamic]f32, 0, 5, context.temp_allocator)
			append(&hsws, atlas_pill_w(l_lbl), atlas_pill_w(m_lbl), atlas_pill_w(r_lbl), atlas_pill_w(c_lbl))
			if has_rep do append(&hsws, atlas_pill_w("Open latest report"))
			hsrows := ui_flow_rows(hsws[:], max(px(80), w - px(2 * SP_3)), px(SP_2))
			for r in hsrows {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					for idx in r[0] ..< r[1] {
						if idx == 2 && len(hsrows) == 1 do spacer()
						switch idx {
						case 0: atlas_pill_btn(clay.ID("atlas_card_pl"), l_lbl, {what = .Pause_Learning}, active = lp, warn = lp)
						case 1: atlas_pill_btn(clay.ID("atlas_card_pm"), m_lbl, {what = .Pause_Mods}, active = mp, warn = mp)
						case 2: atlas_pill_btn(clay.ID("atlas_hs_review"), r_lbl, {what = .Review_Run})
						case 3: atlas_pill_btn(clay.ID("atlas_hs_curator_run"), c_lbl, {what = .Curator_Run})
						case 4: atlas_pill_btn(clay.ID("atlas_hs_curator_open"), "Open latest report", {what = .Curator_Report_Open})
						}
					}
				}
			}
		}
	}

	// Adopted & Removed Files & Skills (Adoption_List + Adoption_Restore)
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Adopted & Removed Files & Skills", txt(th.text, WEIGHT_BOLD))
		if len(atlas_page.adoptions) > 0 {
			atlas_badge(fmt.tprintf("%d", len(atlas_page.adoptions)), th.text_muted)
		}
		if atlas_page.adopt_loaded && atlas_load_show_header(atlas_page.adopt_load) {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		}
	}
	if atlas_page.adopt_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load adoptions: %s — click Refresh to retry.", atlas_page.adopt_load.err), w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
	}
	if atlas_page.adopt_confirm.active {
		ac := &atlas_page.adopt_confirm
		c_inner := max(px(80), w - px(2 * SP_2))
		if clay.UI(clay.ID("atlas_ad_confirm_card"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
			backgroundColor = cc(with_alpha(th.waiting, 0.12)),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(with_alpha(th.waiting, 0.75)), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			if ac.force_overwrite {
				clay.Text("Overwrite Existing File on Disk?", txt(th.waiting, WEIGHT_BOLD))
				w_msg, _ := wrap_clip(fmt.tprintf("%s already exists on disk — overwrite it with the archived backup?", ac.source_path), c_inner, 3, FONT_UI_SMALL)
				clay.TextDynamic(w_msg, {textColor = cc(th.text), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
				if ac.remove_deckhand_copy && ac.dest_path != "" {
					d_msg, _ := wrap_clip(fmt.tprintf("Will also permanently delete Deckhand copy: %s", ac.dest_path), c_inner, 2, FONT_UI_SMALL)
					clay.TextDynamic(d_msg, {textColor = cc(th.text_secondary), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
				}
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					spacer()
					restoring := atlas_page.adopt_restore_load.loading
					atlas_pill_btn(clay.ID("atlas_ad_conf_no"), "Cancel", {what = .Adoption_Restore_Cancel})
					atlas_pill_btn(clay.ID("atlas_ad_conf_ok"), restoring ? "Restoring…" : "Overwrite & Restore", {what = .Adoption_Restore_Confirm}, active = !restoring, warn = !restoring)
				}
			} else {
				clay.Text("Confirm Restore & Remove Deckhand Copy", txt(th.waiting, WEIGHT_BOLD))
				d_msg, _ := wrap_clip(fmt.tprintf("Permanently delete %s and restore %s?", ac.dest_path, ac.source_path), c_inner, 3, FONT_UI_SMALL)
				clay.TextDynamic(d_msg, {textColor = cc(th.text), fontId = FONT_UI_SMALL, wrapMode = .Newlines})
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					spacer()
					restoring := atlas_page.adopt_restore_load.loading
					atlas_pill_btn(clay.ID("atlas_ad_conf_no"), "Cancel", {what = .Adoption_Restore_Cancel})
					atlas_pill_btn(clay.ID("atlas_ad_conf_ok"), restoring ? "Restoring…" : "Confirm Restore & Remove", {what = .Adoption_Restore_Confirm}, active = !restoring, warn = !restoring)
				}
			}
		}
	}
	if len(atlas_page.adoptions) == 0 {
		if !atlas_page.adopt_loaded && atlas_page.adopt_load.loading {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		} else if !atlas_page.adopt_loaded && atlas_page.adopt_load.err != "" {
			// Error already shown above; do not show empty-state copy.
		} else {
			clay.Text("No archived or removed files or skills. Adopting with “Archive native copy” or removing a skill saves a reversible backup here.", {textColor = cc(th.text_muted), fontId = FONT_UI_SMALL, wrapMode = .Words})
		}
	} else {
		for ad, i in atlas_page.adoptions {
			is_removed := ad.kind == "skill_removed" || ad.kind == "native_skill_removed"
			kind_lbl := ad.kind == "skill_removed" ? "removed skill" : (ad.kind == "native_skill_removed" ? "removed native" : (ad.kind != "" ? ad.kind : "adoption"))
			scol := ad.restored ? th.text_muted : (is_removed ? th.waiting : (ad.archived ? th.done : th.text_muted))
			st_lbl := ad.restored ? "Restored" : (is_removed ? "Removed" : (ad.archived ? "Archived" : "Copied"))
			if clay.UI(clay.ID("atlas_ad", u32(i)))({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
				backgroundColor = cc(th.bg_elevated),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
				border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
			}) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					atlas_badge(kind_lbl, th.accent)
					atlas_badge(fmt.tprintf("%s · %s", ad.harness, ad.account), th.text_secondary)
					atlas_badge(st_lbl, scol)
					spacer()
					if ad.ts > 0 do clay.TextDynamic(atlas_rel_ts(ad.ts), txt_single(th.text_muted, FONT_UI_SMALL))
				}
				clay.TextDynamic(clip(ad.source_path, max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text, FONT_UI_SMALL))
				if ad.dest_path != "" {
					clay.TextDynamic(clip(fmt.tprintf("→ %s", ad.dest_path), max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
				}
				if ad.archived && !ad.restored {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
						rest_this := atlas_page.adopt_restore_load.loading && atlas_page.adopt_restore_req.id == ad.id
						if ad.dest_path == "" {
							atlas_pill_btn(clay.ID("atlas_ad_rest_keep", u32(i)), rest_this ? "Restoring…" : "Restore", {what = .Adoption_Restore_Keep, idx = i}, active = !rest_this)
						} else {
							atlas_pill_btn(clay.ID("atlas_ad_rest_keep", u32(i)), rest_this ? "Restoring…" : "Restore original", {what = .Adoption_Restore_Keep, idx = i}, active = !rest_this)
							atlas_pill_btn(clay.ID("atlas_ad_rest_rm", u32(i)), "Restore & remove Deckhand copy", {what = .Adoption_Restore_Remove, idx = i})
						}
					}
				}
			}
		}
	}

	// Dismissed patterns list (Rejection_List + Rejection_Restore)
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Dismissed Suggestions", txt(th.text, WEIGHT_BOLD))
		if len(atlas_page.rejections) > 0 {
			atlas_badge(fmt.tprintf("%d", len(atlas_page.rejections)), th.text_muted)
		}
		if atlas_page.rej_loaded && atlas_load_show_header(atlas_page.rej_load) {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		}
	}
	if atlas_page.rej_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load dismissed suggestions: %s — click Refresh to retry.", atlas_page.rej_load.err), w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
	}
	if len(atlas_page.rejections) == 0 {
		if !atlas_page.rej_loaded && atlas_page.rej_load.loading {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		} else if !atlas_page.rej_loaded && atlas_page.rej_load.err != "" {
			// Error already shown above; do not show empty-state copy.
		} else {
			atlas_wrap_text("Nothing hidden. Suggestions you dismiss appear here and can be restored anytime.", w, th.text_muted, 3)
		}
	} else {
		for rej, i in atlas_page.rejections {
			if clay.UI(clay.ID("atlas_rej", u32(i)))({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
				backgroundColor = cc(th.bg_elevated),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
				border = {color = cc(th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
			}) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					atlas_badge(rej.target_surface != "" ? rej.target_surface : "suggestion", th.text_muted)
					clay.TextDynamic(clip(rej.summary != "" ? rej.summary : rej.signature, max(px(60), w - px(200)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
					spacer()
					if rej.created_ts > 0 do clay.TextDynamic(atlas_rel_ts(rej.created_ts), txt_single(th.text_muted, FONT_UI_SMALL))
					atlas_pill_btn(clay.ID("atlas_rej_rest", u32(i)), rej.mutating ? "Updating…" : "Restore", {what = .Rejection_Restore, idx = i})
				}
				if rej.reason != "" {
					clay.TextDynamic(clip(fmt.tprintf("Reason: %s", rej.reason), max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
				}
			}
		}
	}

	// Change Log header
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.Text("Change Log", txt(th.text, WEIGHT_BOLD))
		if atlas_page.led_checked {
			badge_col := atlas_page.led_oob_count == 0 ? th.done : th.waiting
			badge_txt := atlas_page.led_oob_count == 0 ? "Clean" : fmt.tprintf("%d OOB", atlas_page.led_oob_count)
			atlas_badge(badge_txt, badge_col)
		}
		if atlas_page.led_loaded && atlas_load_show_header(atlas_page.led_load) {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		}
		spacer()
		atlas_pill_btn(clay.ID("atlas_led_check"), atlas_op_in_flight(.Ledger_Check) ? "Checking…" : "Check Integrity", {what = .Ledger_Check})
		atlas_pill_btn(clay.ID("atlas_led_refresh"), "Refresh", {what = .Ledger_Refresh})
	}

	if atlas_page.led_load.err != "" {
		clay.TextDynamic(clip(fmt.tprintf("Could not load change log: %s — click Refresh to retry.", atlas_page.led_load.err), w, FONT_UI_SMALL), txt(th.error, FONT_UI_SMALL))
	}
	if len(atlas_page.led_changes) == 0 {
		if !atlas_page.led_loaded && atlas_page.led_load.loading {
			clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
		} else if !atlas_page.led_loaded && atlas_page.led_load.err != "" {
			// Error already shown above; do not show empty-state copy.
		} else {
			clay.Text("No recorded changes yet. Edits to memory, skills, policies, prompts, and mods will appear here with one-click Undo.", {textColor = cc(th.text_muted), fontId = FONT_UI_SMALL, wrapMode = .Words})
		}
		return
	}

	for ch, i in atlas_page.led_changes {
		oob := ch.action == "out_of_band"
		reverted := ch.action == "reverted"
		if clay.UI(clay.ID("atlas_chg", u32(i)))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
			backgroundColor = cc(th.bg_elevated),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(oob ? th.waiting : th.border), width = {pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), pu(core.BORDER_W), 0}},
		}) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				tag_col := oob ? th.waiting : (reverted ? th.text_muted : th.accent)
				atlas_badge(oob ? "out of band" : ch.kind, tag_col)
				clay.TextDynamic(clip(ch.entry_id, max(px(60), w - px(180)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
				spacer()
				clay.TextDynamic(atlas_rel_ts(ch.ts), txt_single(th.text_muted, FONT_UI_SMALL))
				if ch.undoable {
					undoing := atlas_op_in_flight(.Ledger_Undo, uval = ch.change_id)
					atlas_pill_btn(clay.ID("atlas_undo", u32(i)), undoing ? "Undoing…" : "Undo", {what = .Ledger_Undo, uval = ch.change_id}, active = !undoing)
				}
			}
			meta := fmt.tprintf("#%d · %s · %s", ch.change_id, ch.action, ch.who)
			clay.TextDynamic(clip(meta, max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
			if ch.why != "" {
				clay.TextDynamic(clip(ch.why, max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
			}
			if ch.diff_summary != "" {
				clay.TextDynamic(clip(ch.diff_summary, max(px(60), w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
			}
		}
	}
}

// ---- Inbox triage helpers (used by keyboard shortcuts and ⌘K palette) ----

atlas_inbox_triage :: proc(verb: string) -> bool {
	if len(atlas_page.proposals) == 0 do return false
	idx := clamp(atlas_page.inbox_selected, 0, len(atlas_page.proposals) - 1)
	p := atlas_page.proposals[idx]
	if p.mutating || atlas_op_in_flight(.Proposal_Triage, p.id) {
		toast_show("Already updating this item…")
		return true
	}
	pid := strings.clone(p.id, context.temp_allocator)
	label := strings.clone(p.summary != "" ? p.summary : p.id, context.temp_allocator)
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
		sp := p.broad_projects ? "*" : ""
		sh := p.broad_harness ? "*" : ""
		tgt := p.kind == "memory" ? p.override_target : ""
		bhash := ""
		if p.kind == "skill" && p.skill_op != "" {
			bhash = p.current_body_hash != "" ? p.current_body_hash : p.skill_base_hash
		}
		atlas_page.proposals[idx].mutating = true
		_ = atlas_op_start(.Proposal_Triage, core.Proposal_Approve{
			id              = pid,
			scope_projects  = sp,
			scope_harnesses = sh,
			target          = tgt,
			base_hash       = bhash,
		}, key = pid, arg1 = "approve", arg2 = label)
		return true
	case "dismiss_once":
		atlas_page.proposals[idx].mutating = true
		_ = atlas_op_start(.Proposal_Triage, core.Proposal_Dismiss{id = pid, remember = false}, key = pid, arg1 = "dismiss_once", arg2 = label)
		return true
	case "dismiss":
		atlas_page.proposals[idx].mutating = true
		_ = atlas_op_start(.Proposal_Triage, core.Proposal_Dismiss{id = pid, remember = true}, key = pid, arg1 = "dismiss", arg2 = label)
		return true
	}
	return false
}

@(private = "file")
atlas_proposal_triage_apply :: proc(r: core.Result, prop_id, verb, label: string) -> bool {
	cur_idx := -1
	for row, i in atlas_page.proposals {
		if row.id == prop_id {
			cur_idx = i
			break
		}
	}
	err_fb := verb == "approve" ? "Could not turn on suggestion" : "Could not dismiss suggestion"
	if !r.ok {
		if cur_idx >= 0 do atlas_page.proposals[cur_idx].mutating = false
		toast_show(r.error != "" ? r.error : err_fb, err = true)
		app.redraw = true
		return false
	}
	if r.pending {
		if cur_idx >= 0 do atlas_page.proposals[cur_idx].mutating = false
		toast_show(fmt.tprintf("%s — background core reply did not finish", err_fb), err = true)
		app.redraw = true
		return false
	}
	switch verb {
	case "approve":
		toast_show(fmt.tprintf("Turned on: %s (undo anytime in History & Safety)", label != "" ? label : prop_id))
	case "dismiss_once":
		toast_show("Dismissed from Inbox")
	case "dismiss":
		toast_show("Hidden — you can restore it in History & Safety → Dismissed")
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
	atlas_load_mark_mutated(&atlas_page.prop_load)
	atlas_refresh_all()
	app.redraw = true
	return true
}

// ---- hit testing, click, tips, events ----

atlas_page_hit :: proc() -> Hit {
	cs := core.cur_view()
	if cs == nil || !cs.home do return nil
	// Right sidebar Atlas Health card (visible even when Settings/Usage/Deck covers centre)
	if clay.PointerOver(clay.ID("atlas_sb_pending")) do return Hit_Atlas{what = .Open_Inbox}
	if clay.PointerOver(clay.ID("atlas_model")) do return Hit_Atlas{what = .Model}
	if !atlas_session_active() do return nil

	if clay.PointerOver(clay.ID("atlas_start_btn")) do return Hit_Atlas{what = .Start}
	if clay.PointerOver(clay.ID("atlas_notes")) do return Hit_Atlas{what = .Notes}

	for v in core.Atlas_View {
		if !atlas_view_visible(v) do continue
		if h := atlas_view_hit(v); h != nil do return h
	}
	return nil
}

@(private = "file")
atlas_view_hit :: proc(v: core.Atlas_View) -> Hit {
	switch v {
	case .Inbox:
		if clay.PointerOver(clay.ID("atlas_inbox_refresh")) do return Hit_Atlas{what = .Ledger_Refresh}
		if clay.PointerOver(clay.ID("atlas_inb_res_learn")) do return Hit_Atlas{what = .Resume_Learning}
		if clay.PointerOver(clay.ID("atlas_inb_res_mods")) do return Hit_Atlas{what = .Resume_Mods}
		if clay.PointerOver(clay.ID("atlas_inb_enable")) do return Hit_Atlas{what = .Atlas_Learns}
		if !atlas_page.overview.synthesis_active && !atlas_op_in_flight(.Synthesis_Run) && clay.PointerOver(clay.ID("atlas_inb_synth")) do return Hit_Atlas{what = .Synthesis_Run}
		if clay.PointerOver(clay.ID("atlas_inb_review")) do return Hit_Atlas{what = .Review_Run}
		if clay.PointerOver(clay.ID("atlas_inb_more")) do return Hit_Atlas{what = .Inbox_Show_More}
		vis_props := min(len(atlas_page.proposals), max(ATLAS_INBOX_PAGE_SIZE, atlas_page.inbox_visible_limit))
		for i in 0 ..< vis_props {
			if clay.PointerOver(clay.ID("atlas_prop_ok", u32(i))) do return Hit_Atlas{what = .Proposal_Approve, idx = i}
			if clay.PointerOver(clay.ID("atlas_prop_dismiss", u32(i))) do return Hit_Atlas{what = .Proposal_Dismiss, idx = i}
			if clay.PointerOver(clay.ID("atlas_prop_not_now", u32(i))) do return Hit_Atlas{what = .Proposal_Dismiss_Once, idx = i}
			if clay.PointerOver(clay.ID("atlas_prop_det", u32(i))) do return Hit_Atlas{what = .Proposal_Toggle_Details, idx = i}
			if clay.PointerOver(clay.ID("atlas_prop_tgt_loaded", u32(i))) do return Hit_Atlas{what = .Proposal_Target_Loaded, idx = i}
			if clay.PointerOver(clay.ID("atlas_prop_tgt_recall", u32(i))) do return Hit_Atlas{what = .Proposal_Target_Recall, idx = i}
			if clay.PointerOver(clay.ID("atlas_prop_sc_proj", u32(i))) do return Hit_Atlas{what = .Proposal_Scope_Project, idx = i}
			if clay.PointerOver(clay.ID("atlas_prop_sc_all", u32(i))) do return Hit_Atlas{what = .Proposal_Scope_All, idx = i}
			if clay.PointerOver(clay.ID("atlas_prop_har", u32(i))) do return Hit_Atlas{what = .Proposal_Harness_Toggle, idx = i}
			if clay.PointerOver(clay.ID("atlas_prop_hdr", u32(i))) do return Hit_Atlas{what = .Proposal_Toggle_Details, idx = i}
			if clay.PointerOver(clay.ID("atlas_prop", u32(i))) do return Hit_Atlas{what = .Proposal_Select, idx = i}
		}
		for wl, i in atlas_page.overview.weekly_learned {
			if (wl.id != "" || wl.change_id > 0) && clay.PointerOver(clay.ID("atlas_wl_undo", u32(i))) {
				return Hit_Atlas{what = .Weekly_Learned_Undo, idx = i}
			}
		}
		if h := atlas_mods_hit("inb"); h != nil do return h
		if h := atlas_rules_hit("inb"); h != nil do return h
		if h := atlas_skills_hit("inb"); h != nil do return h
	case .Memory:
		if clay.PointerOver(clay.ID("atlas_mem_mode_browse")) do return Hit_Atlas{what = .Mem_Mode_Browse}
		if clay.PointerOver(clay.ID("atlas_mem_mode_search")) do return Hit_Atlas{what = .Mem_Mode_Search}
		if clay.PointerOver(clay.ID("atlas_mem_refresh")) do return Hit_Atlas{what = .Ledger_Refresh}
		if atlas_page.mem_mode == .Browse {
			if clay.PointerOver(clay.ID("atlas_mem_f_all")) do return Hit_Atlas{what = .Mem_Filter_All}
			if clay.PointerOver(clay.ID("atlas_mem_f_loaded")) do return Hit_Atlas{what = .Mem_Filter_Loaded}
			if clay.PointerOver(clay.ID("atlas_mem_f_recall")) do return Hit_Atlas{what = .Mem_Filter_Recall}
			if clay.PointerOver(clay.ID("atlas_mem_act_lock")) do return Hit_Atlas{what = .Mem_Curate_Lock}
			if clay.PointerOver(clay.ID("atlas_mem_act_move_mem")) do return Hit_Atlas{what = .Mem_Curate_Move_Memory}
			if clay.PointerOver(clay.ID("atlas_mem_act_move_user")) do return Hit_Atlas{what = .Mem_Curate_Move_User}
			if clay.PointerOver(clay.ID("atlas_mem_act_move_recall")) do return Hit_Atlas{what = .Mem_Curate_Move_Recall}
			if clay.PointerOver(clay.ID("atlas_mem_act_forget")) do return Hit_Atlas{what = .Mem_Curate_Forget}
			if clay.PointerOver(clay.ID("atlas_mem_act_forget_cancel")) do return Hit_Atlas{what = .Mem_Curate_Forget_Cancel}
			if clay.PointerOver(clay.ID("atlas_mem_act_open")) do return Hit_Atlas{what = .Mem_Open_File}
			n := len(atlas_page.mem_rows)
			lo := clamp(atlas_page.mem_first, 0, n)
			hi := clamp(atlas_page.mem_last, lo, n)
			for k in lo ..< hi {
				slot := k - lo
				if clay.PointerOver(clay.ID("atlas_mem_row", u32(slot))) {
					row := atlas_page.mem_rows[k]
					if row.kind == .Entry do return Hit_Atlas{what = .Mem_Row_Select, idx = row.item_idx}
					if row.kind == .Load_More do return Hit_Atlas{what = .Mem_Load_More}
				}
			}
		} else {
			if clay.PointerOver(clay.ID("atlas_mem_box")) do return Hit_Atlas{what = .Mem_Search_Box}
			if clay.PointerOver(clay.ID("atlas_mem_go")) do return Hit_Atlas{what = .Mem_Search_Go}
			if clay.PointerOver(clay.ID("atlas_mem_rebuild")) do return Hit_Atlas{what = .Mem_Rebuild}
			for i in 0 ..< 4 {
				if clay.PointerOver(clay.ID("atlas_qfile", u32(i))) do return Hit_Atlas{what = .Quick_File, idx = i}
			}
			if atlas_memory_search_hits_visible() {
				for i in 0 ..< len(atlas_page.mem_hits) {
					if clay.PointerOver(clay.ID("atlas_mem_hit", u32(i))) do return Hit_Atlas{what = .Mem_Hit, idx = i}
				}
			}
		}
	case .Skills_Rules:
		if clay.PointerOver(clay.ID("atlas_sr_box")) do return Hit_Atlas{what = .Sr_Search_Box}
		if clay.PointerOver(clay.ID("atlas_sr_clear")) do return Hit_Atlas{what = .Sr_Search_Clear}
		if clay.PointerOver(clay.ID("atlas_sr_scope_clear")) do return Hit_Atlas{what = .Sr_Scope_Clear}
		if clay.PointerOver(clay.ID("atlas_sr_refresh")) do return Hit_Atlas{what = .Ledger_Refresh}
		if clay.PointerOver(clay.ID("atlas_sr_suggest")) do return Hit_Atlas{what = .Policy_Suggest}
		if clay.PointerOver(clay.ID("atlas_rule_lint")) do return Hit_Atlas{what = .Rule_Drift_Lint}
		if clay.PointerOver(clay.ID("atlas_rule_prune")) do return Hit_Atlas{what = .Rule_Prune}
		// Instructions controls
		if clay.PointerOver(clay.ID("atlas_inst_edit_global")) do return Hit_Atlas{what = .Inst_Edit_Global}
		if clay.PointerOver(clay.ID("atlas_inst_prev_tog")) do return Hit_Atlas{what = .Inst_Preview_Toggle}
		for hi in 0 ..< ATLAS_HARNESS_COUNT {
			if clay.PointerOver(clay.ID("atlas_inst_edit_h", u32(hi))) do return Hit_Atlas{what = .Inst_Edit_Harness, idx = hi}
			if clay.PointerOver(clay.ID("atlas_inst_prev_h", u32(hi))) do return Hit_Atlas{what = .Inst_Preview_Harness, idx = hi}
			for mi in 0 ..< 3 {
				code := hi * 4 + mi
				if clay.PointerOver(clay.ID("atlas_inst_mode", u32(code))) do return Hit_Atlas{what = .Inst_Set_Mode, idx = code}
			}
		}
		for ni in 0 ..< len(atlas_page.instructions.all_native_files) {
			if clay.PointerOver(clay.ID("atlas_inst_nat_open", u32(ni))) do return Hit_Atlas{what = .Inst_Native_Open, idx = ni}
			if clay.PointerOver(clay.ID("atlas_inst_nat_adopt", u32(ni))) do return Hit_Atlas{what = .Inst_Adopt_Start, idx = ni}
		}
		if atlas_page.inst_adopt.active {
			if clay.PointerOver(clay.ID("atlas_inst_adopt_tgt", 0)) do return Hit_Atlas{what = .Inst_Adopt_Set_Target, idx = 0}
			if clay.PointerOver(clay.ID("atlas_inst_adopt_tgt", 1)) do return Hit_Atlas{what = .Inst_Adopt_Set_Target, idx = 1}
			if clay.PointerOver(clay.ID("atlas_inst_adopt_arch")) do return Hit_Atlas{what = .Inst_Adopt_Toggle_Archive}
			if clay.PointerOver(clay.ID("atlas_inst_adopt_ok")) do return Hit_Atlas{what = .Inst_Adopt_Confirm}
			if clay.PointerOver(clay.ID("atlas_inst_adopt_no")) do return Hit_Atlas{what = .Inst_Adopt_Cancel}
		}
		// Subagent Profiles controls
		if clay.PointerOver(clay.ID("atlas_subprof_new_btn")) do return Hit_Atlas{what = .Subprof_New_Toggle}
		if atlas_page.subprof_new_open {
			for ti in 0 ..< len(atlas_page.subagent_profiles.templates) {
				if clay.PointerOver(clay.ID("atlas_subprof_new_tpl", u32(ti))) do return Hit_Atlas{what = .Subprof_New_Template, idx = ti}
			}
			if clay.PointerOver(clay.ID("atlas_subprof_new_sc", 0)) do return Hit_Atlas{what = .Subprof_New_Scope, idx = 0}
			if clay.PointerOver(clay.ID("atlas_subprof_new_sc", 1)) do return Hit_Atlas{what = .Subprof_New_Scope, idx = 1}
			if clay.PointerOver(clay.ID("atlas_subprof_slug_box")) do return Hit_Atlas{what = .Subprof_New_Box}
			if clay.PointerOver(clay.ID("atlas_subprof_new_ok")) do return Hit_Atlas{what = .Subprof_New_Confirm}
			if clay.PointerOver(clay.ID("atlas_subprof_new_cancel")) do return Hit_Atlas{what = .Subprof_New_Cancel}
		}
		for si in 0 ..< len(atlas_page.subagent_profiles.profiles) {
			if clay.PointerOver(clay.ID("atlas_subprof_mode", u32(si))) do return Hit_Atlas{what = .Subprof_Mode_Toggle, idx = si}
			if clay.PointerOver(clay.ID("atlas_subprof_model", u32(si))) do return Hit_Atlas{what = .Subprof_Model_Menu, idx = si}
			if clay.PointerOver(clay.ID("atlas_subprof_think", u32(si))) do return Hit_Atlas{what = .Subprof_Thinking_Menu, idx = si}
			if clay.PointerOver(clay.ID("atlas_subprof_xprov", u32(si))) do return Hit_Atlas{what = .Subprof_Cross_Provider_Toggle, idx = si}
			for hi in 0 ..< ATLAS_SUBPROF_HARNESS_STRIDE {
				if clay.PointerOver(clay.ID("atlas_subprof_har", u32(si * ATLAS_SUBPROF_HARNESS_STRIDE + hi))) do return Hit_Atlas{what = .Subprof_Harness_Toggle, idx = si, uval = u64(hi)}
			}
			if clay.PointerOver(clay.ID("atlas_subprof_meta_tog", u32(si))) do return Hit_Atlas{what = .Subprof_Meta_Toggle, idx = si}
			if clay.PointerOver(clay.ID("atlas_subprof_edit", u32(si))) do return Hit_Atlas{what = .Subprof_Edit, idx = si}
			if clay.PointerOver(clay.ID("atlas_subprof_clone", u32(si))) do return Hit_Atlas{what = .Subprof_Clone_Toggle, idx = si}
			if clay.PointerOver(clay.ID("atlas_subprof_prev", u32(si))) do return Hit_Atlas{what = .Subprof_Preview_Toggle, idx = si}
			if clay.PointerOver(clay.ID("atlas_subprof_reset", u32(si))) do return Hit_Atlas{what = .Subprof_Reset, idx = si}
		}
		if atlas_page.subprof_meta_key != "" {
			if midx := atlas_subprof_find_by_key(atlas_page.subprof_meta_key); midx >= 0 {
				max_sk := min(len(atlas_page.skills), 12)
				for ski in 0 ..< max_sk {
					if clay.PointerOver(clay.ID("atlas_subprof_mskill", u32(ski))) do return Hit_Atlas{what = .Subprof_Meta_Skill_Toggle, idx = midx, uval = u64(ski)}
				}
			}
			if clay.PointerOver(clay.ID("atlas_subprof_meta_box")) do return Hit_Atlas{what = .Subprof_Meta_Box}
			if clay.PointerOver(clay.ID("atlas_subprof_meta_save")) do return Hit_Atlas{what = .Subprof_Meta_Save}
			if clay.PointerOver(clay.ID("atlas_subprof_meta_cancel")) do return Hit_Atlas{what = .Subprof_Meta_Cancel}
		}
		if atlas_page.subprof_clone_key != "" {
			if clay.PointerOver(clay.ID("atlas_subprof_clone_box")) do return Hit_Atlas{what = .Subprof_Clone_Box}
			if clay.PointerOver(clay.ID("atlas_subprof_clone_ok")) do return Hit_Atlas{what = .Subprof_Clone_Confirm}
			if clay.PointerOver(clay.ID("atlas_subprof_clone_no")) do return Hit_Atlas{what = .Subprof_Clone_Cancel}
		}
		if atlas_page.subprof_reset_confirm_role != "" {
			if clay.PointerOver(clay.ID("atlas_subprof_reset_ok")) do return Hit_Atlas{what = .Subprof_Reset_Confirm}
			if clay.PointerOver(clay.ID("atlas_subprof_reset_no")) do return Hit_Atlas{what = .Subprof_Reset_Cancel}
		}
		if clay.PointerOver(clay.ID("atlas_subprof_adopt_all")) do return Hit_Atlas{what = .Subprof_Adopt_All_Start}
		if atlas_page.subprof_adopt_all_open {
			if clay.PointerOver(clay.ID("atlas_subprof_adopt_all_arch")) do return Hit_Atlas{what = .Subprof_Adopt_All_Toggle_Archive}
			if clay.PointerOver(clay.ID("atlas_subprof_adopt_all_ok")) do return Hit_Atlas{what = .Subprof_Adopt_All_Confirm}
			if clay.PointerOver(clay.ID("atlas_subprof_adopt_all_no")) do return Hit_Atlas{what = .Subprof_Adopt_All_Cancel}
		}
		for ci in 0 ..< len(atlas_page.subagent_profiles.custom_files) {
			if clay.PointerOver(clay.ID("atlas_subprof_custom_adopt", u32(ci))) do return Hit_Atlas{what = .Subprof_Custom_Adopt_Toggle, idx = ci}
			if clay.PointerOver(clay.ID("atlas_subprof_custom_open", u32(ci))) do return Hit_Atlas{what = .Subprof_Custom_Open, idx = ci}
		}
		if atlas_page.subprof_adopt_source != "" {
			if clay.PointerOver(clay.ID("atlas_subprof_adopt_arch")) do return Hit_Atlas{what = .Subprof_Custom_Adopt_Archive}
			if clay.PointerOver(clay.ID("atlas_subprof_adopt_ok")) do return Hit_Atlas{what = .Subprof_Custom_Adopt_Confirm}
			if clay.PointerOver(clay.ID("atlas_subprof_adopt_no")) do return Hit_Atlas{what = .Subprof_Custom_Adopt_Cancel}
		}
		// Unified Skills filter + bulk adopt/trust + native skills + inline skill adopt
		if clay.PointerOver(clay.ID("atlas_sk_adopt_all")) do return Hit_Atlas{what = .Skills_Adopt_All_Start}
		if clay.PointerOver(clay.ID("atlas_sk_trust_all")) do return Hit_Atlas{what = .Skills_Trust_All}
		for flt in Atlas_Skill_Filter {
			if clay.PointerOver(clay.ID("atlas_sk_filter", u32(flt))) do return Hit_Atlas{what = .Skill_Filter, idx = int(flt)}
		}
		if atlas_page.skills_adopt_all.active {
			if clay.PointerOver(clay.ID("atlas_sk_adopt_all_arch")) do return Hit_Atlas{what = .Skills_Adopt_All_Toggle_Archive}
			if clay.PointerOver(clay.ID("atlas_sk_adopt_all_ok")) do return Hit_Atlas{what = .Skills_Adopt_All_Confirm}
			if clay.PointerOver(clay.ID("atlas_sk_adopt_all_no")) do return Hit_Atlas{what = .Skills_Adopt_All_Cancel}
		}
		if atlas_page.skill_adopt.active {
			if clay.PointerOver(clay.ID("atlas_sk_adopt_sc_global")) do return Hit_Atlas{what = .Native_Skill_Adopt_Scope_Global}
			if clay.PointerOver(clay.ID("atlas_sk_adopt_sc_focused")) do return Hit_Atlas{what = .Native_Skill_Adopt_Scope_Focused}
			if clay.PointerOver(clay.ID("atlas_sk_adopt_sc_pick")) do return Hit_Atlas{what = .Native_Skill_Adopt_Scope_Pick}
			if clay.PointerOver(clay.ID("atlas_sk_adopt_arch")) do return Hit_Atlas{what = .Native_Skill_Adopt_Toggle_Archive}
			if clay.PointerOver(clay.ID("atlas_sk_adopt_rename")) do return Hit_Atlas{what = .Native_Skill_Adopt_Rename}
			if clay.PointerOver(clay.ID("atlas_sk_adopt_ok")) do return Hit_Atlas{what = .Native_Skill_Adopt_Confirm}
			if clay.PointerOver(clay.ID("atlas_sk_adopt_no")) do return Hit_Atlas{what = .Native_Skill_Adopt_Cancel}
		}
		if atlas_page.skill_picker.mode != .None {
			if clay.PointerOver(clay.ID("atlas_sk_proj_box")) do return Hit_Atlas{what = .Skill_Picker_Filter_Box}
			if clay.PointerOver(clay.ID("atlas_sk_proj_clear")) do return Hit_Atlas{what = .Skill_Picker_Filter_Clear}
			if clay.PointerOver(clay.ID("atlas_sk_pick_global")) do return Hit_Atlas{what = .Skill_Picker_Global}
			if clay.PointerOver(clay.ID("atlas_sk_pick_focused")) do return Hit_Atlas{what = .Skill_Picker_Only_Focused}
			if clay.PointerOver(clay.ID("atlas_sk_pick_apply")) do return Hit_Atlas{what = .Skill_Picker_Apply}
			if clay.PointerOver(clay.ID("atlas_sk_pick_cancel")) do return Hit_Atlas{what = .Skill_Picker_Cancel}
			for ri in 0 ..< len(atlas_page.skill_picker.visible_paths) {
				if clay.PointerOver(clay.ID("atlas_sk_pick_row", u32(ri))) do return Hit_Atlas{what = .Skill_Picker_Toggle_Row, idx = ri}
			}
		}
		if atlas_page.skill_remove_confirm.active {
			if clay.PointerOver(clay.ID("atlas_sk_rm_sym")) do return Hit_Atlas{what = .Skill_Remove_Toggle_Symlinks}
			if clay.PointerOver(clay.ID("atlas_sk_rm_ok")) do return Hit_Atlas{what = .Skill_Remove_Confirm}
			if clay.PointerOver(clay.ID("atlas_sk_rm_no")) do return Hit_Atlas{what = .Skill_Remove_Cancel}
		}
		for ni in 0 ..< len(atlas_page.native_skills) {
			if clay.PointerOver(clay.ID("atlas_nsk_open", u32(ni))) do return Hit_Atlas{what = .Native_Skill_Open, idx = ni}
			if clay.PointerOver(clay.ID("atlas_nsk_adopt", u32(ni))) do return Hit_Atlas{what = .Native_Skill_Adopt_Start, idx = ni}
			if clay.PointerOver(clay.ID("atlas_nsk_rm", u32(ni))) do return Hit_Atlas{what = .Native_Skill_Remove_Start, idx = ni}
		}
		for p, i in atlas_page.policies {
			if clay.PointerOver(clay.ID("atlas_pol_tog", u32(i))) do return Hit_Atlas{what = .Policy_Toggle, idx = i}
			if undo_cid := atlas_policy_undo_change_id(p.id); undo_cid > 0 && clay.PointerOver(clay.ID("atlas_pol_undo", u32(i))) {
				return Hit_Atlas{what = .Policy_Undo, uval = undo_cid}
			}
		}
		if h := atlas_skills_hit("sr"); h != nil do return h
		if h := atlas_rules_hit("sr"); h != nil do return h
	case .Mods:
		if clay.PointerOver(clay.ID("atlas_mod_reload_all")) do return Hit_Atlas{what = .Mod_Reload_All}
		if clay.PointerOver(clay.ID("atlas_mod_refresh")) do return Hit_Atlas{what = .Ledger_Refresh}
		if clay.PointerOver(clay.ID("atlas_mod_safe")) do return Hit_Atlas{what = .Mod_Restart_Safe}
		if h := atlas_mods_hit("tab"); h != nil do return h
	case .Jobs:
		if clay.PointerOver(clay.ID("atlas_job_refresh")) do return Hit_Atlas{what = .Ledger_Refresh}
		if clay.PointerOver(clay.ID("atlas_job_new")) do return Hit_Atlas{what = .Job_New}
		if clay.PointerOver(clay.ID("atlas_job_curator_open")) do return Hit_Atlas{what = .Curator_Report_Open}
		for i in 0 ..< len(atlas_page.job_ids) {
			if clay.PointerOver(clay.ID("atlas_job_open", u32(i))) do return Hit_Atlas{what = .Job_Open, idx = i}
			if clay.PointerOver(clay.ID("atlas_job_run", u32(i))) do return Hit_Atlas{what = .Job_Run, idx = i}
		}
	case .History_Safety:
		if clay.PointerOver(clay.ID("atlas_sw_learns")) do return Hit_Atlas{what = .Atlas_Learns}
		if clay.PointerOver(clay.ID("atlas_sw_mods")) do return Hit_Atlas{what = .Mods_Enabled}
		if clay.PointerOver(clay.ID("atlas_sw_recall")) do return Hit_Atlas{what = .Prompt_Recall}
		if clay.PointerOver(clay.ID("atlas_sw_cross_proj")) do return Hit_Atlas{what = .Memory_Cross_Project}
		if clay.PointerOver(clay.ID("atlas_sw_hide_rows")) do return Hit_Atlas{what = .Mod_Allow_Hide_Rows}
		if clay.PointerOver(clay.ID("atlas_card_pl")) do return Hit_Atlas{what = .Pause_Learning}
		if clay.PointerOver(clay.ID("atlas_card_pm")) do return Hit_Atlas{what = .Pause_Mods}
		if clay.PointerOver(clay.ID("atlas_review_model")) do return Hit_Atlas{what = .Review_Model}
		if clay.PointerOver(clay.ID("atlas_hs_review")) do return Hit_Atlas{what = .Review_Run}
		if clay.PointerOver(clay.ID("atlas_hs_curator_run")) do return Hit_Atlas{what = .Curator_Run}
		if clay.PointerOver(clay.ID("atlas_hs_curator_open")) do return Hit_Atlas{what = .Curator_Report_Open}
		for ar in core.Safety_Area {
			for lv in core.Safety_Dial {
				code := int(ar) * 4 + int(lv)
				if clay.PointerOver(clay.ID("atlas_adial", u32(code))) do return Hit_Atlas{what = .Dial_Area, idx = code}
			}
		}
		if atlas_page.adopt_confirm.active {
			if clay.PointerOver(clay.ID("atlas_ad_conf_ok")) do return Hit_Atlas{what = .Adoption_Restore_Confirm}
			if clay.PointerOver(clay.ID("atlas_ad_conf_no")) do return Hit_Atlas{what = .Adoption_Restore_Cancel}
		}
		for ad, i in atlas_page.adoptions {
			if ad.archived && !ad.restored {
				if clay.PointerOver(clay.ID("atlas_ad_rest_keep", u32(i))) do return Hit_Atlas{what = .Adoption_Restore_Keep, idx = i}
				if ad.dest_path != "" && clay.PointerOver(clay.ID("atlas_ad_rest_rm", u32(i))) do return Hit_Atlas{what = .Adoption_Restore_Remove, idx = i}
			}
		}
		for i in 0 ..< len(atlas_page.rejections) {
			if clay.PointerOver(clay.ID("atlas_rej_rest", u32(i))) do return Hit_Atlas{what = .Rejection_Restore, idx = i}
		}
		if clay.PointerOver(clay.ID("atlas_led_check")) do return Hit_Atlas{what = .Ledger_Check}
		if clay.PointerOver(clay.ID("atlas_led_refresh")) do return Hit_Atlas{what = .Ledger_Refresh}
		for ch, i in atlas_page.led_changes {
			if ch.undoable && clay.PointerOver(clay.ID("atlas_undo", u32(i))) do return Hit_Atlas{what = .Ledger_Undo, uval = ch.change_id}
		}
	}
	return nil
}

@(private = "file")
atlas_mods_hit :: proc(ns: string) -> Hit {
	for i in 0 ..< len(atlas_page.mods) {
		if clay.PointerOver(clay.ID(fmt.tprintf("atlas_%s_mview", ns), u32(i))) do return Hit_Atlas{what = .Mod_View_Code, idx = i}
		if clay.PointerOver(clay.ID(fmt.tprintf("atlas_%s_mok", ns), u32(i))) do return Hit_Atlas{what = .Mod_Approve, idx = i}
		if clay.PointerOver(clay.ID(fmt.tprintf("atlas_%s_mdis", ns), u32(i))) do return Hit_Atlas{what = .Mod_Disable, idx = i}
		if clay.PointerOver(clay.ID(fmt.tprintf("atlas_%s_mrev", ns), u32(i))) do return Hit_Atlas{what = .Mod_Revert, idx = i}
		if clay.PointerOver(clay.ID(fmt.tprintf("atlas_%s_mrel", ns), u32(i))) do return Hit_Atlas{what = .Mod_Reload, idx = i}
	}
	return nil
}

@(private = "file")
atlas_skills_hit :: proc(ns: string) -> Hit {
	for i in 0 ..< len(atlas_page.skills) {
		if clay.PointerOver(clay.ID(fmt.tprintf("atlas_%s_sk_grad", ns), u32(i))) do return Hit_Atlas{what = .Skill_Graduate, idx = i}
		if clay.PointerOver(clay.ID(fmt.tprintf("atlas_%s_sk_unarch", ns), u32(i))) do return Hit_Atlas{what = .Skill_Unarchive, idx = i}
		if clay.PointerOver(clay.ID(fmt.tprintf("atlas_%s_sk_open", ns), u32(i))) do return Hit_Atlas{what = .Skill_Open, idx = i}
		if clay.PointerOver(clay.ID(fmt.tprintf("atlas_%s_sk_arch", ns), u32(i))) do return Hit_Atlas{what = .Skill_Archive, idx = i}
		if clay.PointerOver(clay.ID(fmt.tprintf("atlas_%s_sk_rm", ns), u32(i))) do return Hit_Atlas{what = .Skill_Remove_Start, idx = i}
		if ns == "sr" {
			if clay.PointerOver(clay.ID("atlas_sr_sk_trust", u32(i))) do return Hit_Atlas{what = .Skill_Trust_Assets, idx = i}
			if clay.PointerOver(clay.ID("atlas_sr_sk_scope", u32(i))) do return Hit_Atlas{what = .Skill_Scope_Toggle, idx = i}
			for code in 0 ..< ATLAS_SKILL_HARNESS_STRIDE {
				if clay.PointerOver(clay.ID("atlas_sr_sk_har", u32(i * ATLAS_SKILL_HARNESS_STRIDE + code))) do return Hit_Atlas{what = .Skill_Harness_Toggle, idx = i, uval = u64(code)}
			}
		}
	}
	return nil
}

@(private = "file")
atlas_rules_hit :: proc(ns: string) -> Hit {
	for i in 0 ..< len(atlas_page.rule_proposals) {
		if clay.PointerOver(clay.ID(fmt.tprintf("atlas_%s_rp_ok", ns), u32(i))) do return Hit_Atlas{what = .Rule_Approve, idx = i}
		if clay.PointerOver(clay.ID(fmt.tprintf("atlas_%s_rp_no", ns), u32(i))) do return Hit_Atlas{what = .Rule_Reject, idx = i}
	}
	return nil
}

atlas_page_click :: proc(h: Hit_Atlas) {
	switch h.what {
	case .Open_Inbox:
		atlas_page_open(.Inbox)
	case .Open_Skills_Rules:
		atlas_page_open(.Skills_Rules)
	case .Model:
		if ht := core.home_tab(); ht != nil do ui_do(core.Focus_Tab{ht.id})
		action_run("agent_model")
	case .Start:
		if !atlas_restarting() do ui_do(core.Start_Home{})
	case .Notes:
		action_run("setup")
	case .Dial_Area:
		area := core.Safety_Area(h.idx / 4)
		lvl := core.Safety_Dial(h.idx % 4)
		ui_do(core.Set_Safety_Dial{area = area, level = lvl})
	case .Atlas_Learns:
		ui_do(core.Set_Atlas_Learns{on = !state.settings.atlas_learns})
	case .Mods_Enabled:
		ui_do(core.Set_Mods_Enabled{on = !state.settings.mods_enabled})
	case .Prompt_Recall:
		ui_do(core.Set_Prompt_Recall{on = !state.settings.prompt_recall_enabled})
	case .Memory_Cross_Project:
		ui_do(core.Set_Memory_Cross_Project{on = !state.settings.memory_cross_project})
	case .Mod_Allow_Hide_Rows:
		ui_do(core.Set_Mod_Allow_Hide_Rows{on = !state.settings.mod_allow_hide_rows})
	case .Pause_Learning:
		should_resume := state.settings.learning_paused || atlas_page.overview.rev_tripped
		ui_do(core.Set_Learning_Paused{paused = !should_resume})
		atlas_overview_refresh()
	case .Pause_Mods:
		should_resume := state.settings.mods_paused || atlas_page.overview.mod_tripped
		ui_do(core.Set_Mods_Paused{paused = !should_resume})
		atlas_overview_refresh()
	case .Resume_Learning:
		ui_do(core.Set_Learning_Paused{paused = false})
		atlas_overview_refresh()
	case .Resume_Mods:
		ui_do(core.Set_Mods_Paused{paused = false})
		atlas_overview_refresh()
	case .Mem_Search_Box:
		ui_do(core.Set_Focus{"atlas_memory_search"})
	case .Mem_Search_Go:
		atlas_memory_do_search(force = true)
	case .Mem_Rebuild:
		atlas_memory_rebuild()
	case .Mem_Hit:
		atlas_memory_open_hit(h.idx)
	case .Mem_Mode_Browse:
		if atlas_page.mem_mode != .Browse {
			atlas_page.mem_mode = .Browse
			atlas_clear_atlas_focus()
			atlas_memory_browse_refresh(reset = true, reset_scroll = false, preserve_pages = true)
		}
	case .Mem_Mode_Search:
		if atlas_page.mem_mode != .Search {
			atlas_page.mem_mode = .Search
		}
	case .Mem_Filter_All:
		if atlas_page.mem_filter != .All {
			atlas_page.mem_filter = .All
			atlas_memory_browse_refresh(reset = true, reset_scroll = true)
		}
	case .Mem_Filter_Loaded:
		if atlas_page.mem_filter != .Loaded {
			atlas_page.mem_filter = .Loaded
			atlas_memory_browse_refresh(reset = true, reset_scroll = true)
		}
	case .Mem_Filter_Recall:
		if atlas_page.mem_filter != .Recall {
			atlas_page.mem_filter = .Recall
			atlas_memory_browse_refresh(reset = true, reset_scroll = true)
		}
	case .Mem_Row_Select:
		if h.idx >= 0 && h.idx < len(atlas_page.mem_items) {
			atlas_mem_set_selected_id(atlas_page.mem_items[h.idx].id)
			atlas_mem_set_curate_err("")
		}
	case .Mem_Load_More:
		if atlas_page.mem_has_more {
			atlas_memory_browse_refresh(reset = false)
		}
	case .Mem_Curate_Lock:
		if it, ok := atlas_memory_selected_item(); ok {
			atlas_memory_curate(it.locked ? "unlock" : "lock")
		}
	case .Mem_Curate_Move_Memory:
		atlas_memory_curate("move", "memory")
	case .Mem_Curate_Move_User:
		atlas_memory_curate("move", "user")
	case .Mem_Curate_Move_Recall:
		atlas_memory_curate("move", "recall")
	case .Mem_Curate_Forget:
		if app.clicks >= 2 do break // ignore accidental double-click on Forget
		if it, ok := atlas_memory_selected_item(); ok && !it.locked && !it.mutating {
			if atlas_page.mem_forget_confirm_id == it.id {
				atlas_mem_set_forget_confirm("")
				atlas_memory_curate("forget")
			} else {
				atlas_mem_set_forget_confirm(it.id)
			}
		}
	case .Mem_Curate_Forget_Cancel:
		atlas_mem_set_forget_confirm("")
	case .Mem_Open_File:
		atlas_memory_open_selected_file()
	case .Quick_File:
		ov := &atlas_page.overview
		paths := [4]string{ov.user_md, ov.memory_md, ov.forgotten_md, ov.review_prompt_md}
		labels := [4]string{"USER.md", "MEMORY.md", "FORGOTTEN.md", "review.md"}
		if h.idx >= 0 && h.idx < 4 do atlas_open_file_path(paths[h.idx], labels[h.idx])
	case .Sr_Search_Box:
		ui_do(core.Set_Focus{"atlas_sr_search"})
	case .Sr_Search_Clear:
		tf_set(&atlas_page.sr_field, "")
		if state.focus_widget == "atlas_sr_search" do ui_do(core.Set_Focus{""})
	case .Sr_Scope_Clear:
		atlas_clear_tab_scope_filter()
	case .Ledger_Refresh:
		atlas_refresh_all(force = true)
	case .Ledger_Check:
		atlas_ledger_check()
	case .Ledger_Undo:
		atlas_ledger_undo(h.uval)
	case .Job_New:
		ui_do(core.Job_Sheet{open = true})
	case .Job_Run:
		if h.idx >= 0 && h.idx < len(atlas_page.job_ids) {
			ui_do(core.Job_Run_Now{job = atlas_page.job_ids[h.idx]})
		}
	case .Job_Open:
		if h.idx >= 0 && h.idx < len(atlas_page.job_ids) {
			if atlas_op_in_flight(.Job_Open) do break
			jid := strings.clone(atlas_page.job_ids[h.idx], context.temp_allocator)
			_ = atlas_op_start(.Job_Open, core.Job_Open{job = jid, what = "note"}, key = jid, now = true)
		}
	case .Curator_Report_Open:
		atlas_open_file_path(atlas_page.overview.curator_report_md, "curator-latest.md")
	case .Curator_Run:
		atlas_curator_run()
	case .Review_Run:
		atlas_review_run()
	case .Synthesis_Run:
		atlas_synthesis_run()
	case .Review_Model:
		core.pi_models_refresh()
		menu_open_anchor(Menu_Review_Model{}, anchor_of(clay.ID("atlas_review_model"), app.pointer))
	case .Policy_Suggest:
		atlas_policy_suggest_run()
	case .Proposal_Select:
		if h.idx >= 0 && h.idx < len(atlas_page.proposals) {
			atlas_inbox_set_selected(h.idx)
		}
	case .Proposal_Toggle_Details:
		if h.idx >= 0 && h.idx < len(atlas_page.proposals) {
			atlas_inbox_set_selected(h.idx)
			atlas_inbox_set_expanded(atlas_page.inbox_expanded == h.idx ? -1 : h.idx)
		}
	case .Proposal_Scope_Toggle:
		atlas_proposal_toggle_scope(h.idx)
	case .Proposal_Scope_Project:
		atlas_proposal_set_broad_projects(h.idx, false)
	case .Proposal_Scope_All:
		atlas_proposal_set_broad_projects(h.idx, true)
	case .Proposal_Harness_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.proposals) {
			atlas_page.proposals[h.idx].broad_harness = !atlas_page.proposals[h.idx].broad_harness
		}
	case .Proposal_Target_Loaded:
		if h.idx >= 0 && h.idx < len(atlas_page.proposals) {
			p := &atlas_page.proposals[h.idx]
			// Preserve explicit "user"/"memory"/"loaded" default instead of forcing "loaded" retargeting.
			if p.mem_target == "user" || p.mem_target == "memory" || p.mem_target == "loaded" {
				p.override_target = ""
			} else {
				p.override_target = "loaded"
			}
		}
	case .Proposal_Target_Recall:
		if h.idx >= 0 && h.idx < len(atlas_page.proposals) {
			p := &atlas_page.proposals[h.idx]
			if p.mem_target == "recall" || p.mem_target == "" {
				p.override_target = ""
			} else {
				p.override_target = "recall"
			}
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
		app.redraw = true
	case .Weekly_Learned_Undo:
		if h.idx >= 0 && h.idx < len(atlas_page.overview.weekly_learned) {
			wl := atlas_page.overview.weekly_learned[h.idx]
			if wl.mutating do break
			if wl.id != "" {
				if atlas_op_in_flight(.Weekly_Learned_Undo, wl.id) do break
				wid := strings.clone(wl.id, context.temp_allocator)
				atlas_page.overview.weekly_learned[h.idx].mutating = true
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
			if p.mutating || atlas_op_in_flight(.Policy_Toggle, p.id) do break
			pid := strings.clone(p.id, context.temp_allocator)
			next_en := !p.enabled
			atlas_page.policies[h.idx].mutating = true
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
	case .Rejection_Restore:
		if h.idx >= 0 && h.idx < len(atlas_page.rejections) {
			rej := atlas_page.rejections[h.idx]
			if rej.mutating || atlas_op_in_flight(.Rejection_Restore, rej.id) do break
			rid := strings.clone(rej.id, context.temp_allocator)
			atlas_page.rejections[h.idx].mutating = true
			_ = atlas_op_start(.Rejection_Restore, core.Rejection_Restore{id = rid}, key = rid)
		}
	case .Mod_Reload_All:
		ui_do(core.Mod_Reload{})
		atlas_mods_refresh()
		atlas_overview_refresh()
	case .Mod_Restart_Safe:
		if atlas_op_in_flight(.Mod_Restart_Safe) do break
		_ = atlas_op_start(.Mod_Restart_Safe, core.Restart_Without_Mods{})
	case .Mod_Approve:
		if h.idx >= 0 && h.idx < len(atlas_page.mods) {
			m := atlas_page.mods[h.idx]
			if m.mutating || atlas_mod_op_in_flight(m.id) do break
			mid := strings.clone(m.id, context.temp_allocator)
			atlas_page.mods[h.idx].mutating = true
			_ = atlas_op_start(.Mod_Approve, core.Mod_Approve{id = mid, hash = m.hash}, key = mid)
		}
	case .Mod_Disable:
		if h.idx >= 0 && h.idx < len(atlas_page.mods) {
			m := atlas_page.mods[h.idx]
			if m.mutating || atlas_mod_op_in_flight(m.id) do break
			mid := strings.clone(m.id, context.temp_allocator)
			atlas_page.mods[h.idx].mutating = true
			_ = atlas_op_start(.Mod_Disable, core.Mod_Disable{id = mid}, key = mid)
		}
	case .Mod_Revert:
		if h.idx >= 0 && h.idx < len(atlas_page.mods) {
			m := atlas_page.mods[h.idx]
			if m.mutating || atlas_mod_op_in_flight(m.id) do break
			mid := strings.clone(m.id, context.temp_allocator)
			atlas_page.mods[h.idx].mutating = true
			_ = atlas_op_start(.Mod_Revert, core.Mod_Revert{id = mid}, key = mid)
		}
	case .Mod_Reload:
		if h.idx >= 0 && h.idx < len(atlas_page.mods) {
			ui_do(core.Mod_Reload{id = atlas_page.mods[h.idx].id})
			atlas_mods_refresh()
			atlas_overview_refresh()
		}
	case .Mod_View_Code:
		if h.idx >= 0 && h.idx < len(atlas_page.mods) && atlas_page.overview.mods_dir != "" {
			id := atlas_page.mods[h.idx].id
			atlas_open_file_path(fmt.tprintf("%s/%s/init.lua", atlas_page.overview.mods_dir, id), fmt.tprintf("%s/init.lua", id))
		}
	case .Skill_Graduate:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			if sk.mutating || atlas_skill_op_in_flight(sk.name) do break
			sname := strings.clone(sk.name, context.temp_allocator)
			atlas_page.skills[h.idx].mutating = true
			_ = atlas_op_start(.Skill_Graduate, core.Skill_Graduate{name = sname, expected_version = sk.version}, key = sname)
		}
	case .Skill_Open:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			if sk.path != "" {
				full := sk.path
				if !strings.has_prefix(full, "/") {
					root := core.memory_notes_root_dir(context.temp_allocator)
					if root != "" do full = fmt.tprintf("%s/%s", root, full)
				}
				atlas_open_file_path(full, fmt.tprintf("%s/SKILL.md", sk.name))
			}
		}
	case .Skill_Archive:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			if sk.mutating || atlas_skill_op_in_flight(sk.name) do break
			sname := strings.clone(sk.name, context.temp_allocator)
			atlas_page.skills[h.idx].mutating = true
			_ = atlas_op_start(.Skill_Archive, core.Skill_Write{op = "archive", name = sname, expected_version = sk.version}, key = sname)
		}
	case .Skill_Unarchive:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			if sk.mutating || sk.status != "archived" || atlas_skill_op_in_flight(sk.name) do break
			sname := strings.clone(sk.name, context.temp_allocator)
			atlas_page.skills[h.idx].mutating = true
			_ = atlas_op_start(.Skill_Unarchive, core.Skill_Write{op = "unarchive", name = sname, expected_version = sk.version}, key = sname)
		}
	case .Skill_Remove_Start:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			atlas_skill_remove_start_deckhand(atlas_page.skills[h.idx])
		}
	case .Native_Skill_Remove_Start:
		if h.idx >= 0 && h.idx < len(atlas_page.native_skills) {
			atlas_skill_remove_start_native(atlas_page.native_skills[h.idx])
		}
	case .Skill_Remove_Toggle_Symlinks:
		if atlas_page.skill_remove_confirm.active && atlas_page.skill_remove_confirm.kind == "native" && !atlas_page.skill_remove_confirm.is_symlink && atlas_page.skill_remove_confirm.has_linked_paths {
			atlas_page.skill_remove_confirm.cleanup_symlinks = !atlas_page.skill_remove_confirm.cleanup_symlinks
			app.redraw = true
		}
	case .Skill_Remove_Confirm:
		atlas_skill_remove_confirm()
	case .Skill_Remove_Cancel:
		atlas_skill_remove_confirm_clear()
		app.redraw = true
	case .Skill_Filter:
		if h.idx >= 0 && h.idx < len(Atlas_Skill_Filter) {
			atlas_page.skill_filter = Atlas_Skill_Filter(h.idx)
			app.redraw = true
		}
	case .Skill_Harness_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			atlas_skill_toggle_harness(atlas_page.skills[h.idx], int(h.uval))
		}
	case .Skill_Scope_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			atlas_skill_picker_open_for_skill(atlas_page.skills[h.idx])
		}
	case .Skill_Picker_Filter_Box:
		if atlas_skill_picker_interactive() do ui_do(core.Set_Focus{"atlas_skill_proj_filter"})
	case .Skill_Picker_Filter_Clear:
		if atlas_skill_picker_interactive() {
			tf_set(&atlas_page.skill_picker.filter, "")
			if state.focus_widget == "atlas_skill_proj_filter" do ui_do(core.Set_Focus{""})
		}
	case .Skill_Picker_Global:
		atlas_skill_picker_set_global()
	case .Skill_Picker_Only_Focused:
		atlas_skill_picker_set_only_focused()
	case .Skill_Picker_Toggle_Row:
		if atlas_skill_picker_interactive() && h.idx >= 0 && h.idx < len(atlas_page.skill_picker.visible_paths) {
			atlas_skill_picker_toggle_path(atlas_page.skill_picker.visible_paths[h.idx])
		}
	case .Skill_Picker_Apply:
		atlas_skill_picker_apply_deckhand()
	case .Skill_Picker_Cancel:
		if atlas_skill_picker_interactive() {
			atlas_skill_picker_clear()
			app.redraw = true
		}
	case .Skill_Trust_Assets:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			if sk.mutating || !sk.assets_dirty || atlas_skill_op_in_flight(sk.name) do break
			sname := strings.clone(sk.name, context.temp_allocator)
			atlas_page.skills[h.idx].mutating = true
			_ = atlas_op_start(.Skill_Trust_Assets, core.Skill_Trust_Assets{name = sname}, key = sname)
		}
	case .Native_Skill_Open:
		if h.idx >= 0 && h.idx < len(atlas_page.native_skills) {
			ns := atlas_page.native_skills[h.idx]
			if ns.source_path != "" {
				atlas_open_file_path(fmt.tprintf("%s/SKILL.md", strings.trim_right(ns.source_path, "/")), fmt.tprintf("%s/SKILL.md", ns.name))
			}
		}
	case .Native_Skill_Adopt_Start:
		if h.idx >= 0 && h.idx < len(atlas_page.native_skills) {
			atlas_skill_adopt_preview(atlas_page.native_skills[h.idx].source_path)
		}
	case .Native_Skill_Adopt_Scope_Global:
		if atlas_page.skill_adopt.active && !(atlas_page.skill_adopt_load.loading && atlas_page.skill_adopt_op == .Single_Confirm) {
			delete(atlas_page.skill_adopt.projects)
			atlas_page.skill_adopt.projects = ""
			if atlas_page.skill_picker.mode == .Adopt_Single do atlas_skill_picker_clear()
			app.redraw = true
		}
	case .Native_Skill_Adopt_Scope_Focused:
		if atlas_page.skill_adopt.active && !(atlas_page.skill_adopt_load.loading && atlas_page.skill_adopt_op == .Single_Confirm) {
			if fp := atlas_focused_project_root(context.temp_allocator); fp != "" {
				delete(atlas_page.skill_adopt.projects)
				atlas_page.skill_adopt.projects = strings.clone(fp)
				if atlas_page.skill_picker.mode == .Adopt_Single do atlas_skill_picker_clear()
				app.redraw = true
			}
		}
	case .Native_Skill_Adopt_Scope_Pick:
		if atlas_page.skill_adopt.active && !(atlas_page.skill_adopt_load.loading && atlas_page.skill_adopt_op == .Single_Confirm) {
			atlas_skill_picker_open_for_adopt()
		}
	case .Native_Skill_Adopt_Toggle_Archive:
		if atlas_page.skill_adopt.active && atlas_page.skill_adopt.can_archive && !(atlas_page.skill_adopt_load.loading && atlas_page.skill_adopt_op == .Single_Confirm) {
			atlas_page.skill_adopt.archive_source = !atlas_page.skill_adopt.archive_source
			app.redraw = true
		}
	case .Native_Skill_Adopt_Rename:
		if atlas_page.skill_adopt.active && !(atlas_page.skill_adopt_load.loading && (atlas_page.skill_adopt_op == .Single_Confirm || atlas_page.skill_adopt_op == .Bulk_Confirm)) {
			src := strings.clone(atlas_page.skill_adopt.source_path, context.temp_allocator)
			alt := atlas_skill_alt_slug(atlas_page.skill_adopt.slug, context.temp_allocator)
			atlas_skill_adopt_preview(src, alt)
		}
	case .Native_Skill_Adopt_Confirm:
		atlas_skill_adopt_confirm()
	case .Native_Skill_Adopt_Cancel:
		if atlas_page.skill_adopt_load.loading && (atlas_page.skill_adopt_op == .Single_Confirm || atlas_page.skill_adopt_op == .Bulk_Confirm) do break
		if atlas_page.skill_adopt_op == .Single_Preview {
			atlas_skill_adopt_op_clear(abandon = true)
		}
		atlas_skill_adopt_clear()
		app.redraw = true
	case .Skills_Adopt_All_Start:
		atlas_skills_adopt_all_preview()
	case .Skills_Adopt_All_Toggle_Archive:
		if atlas_page.skills_adopt_all.active && !(atlas_page.skill_adopt_load.loading && atlas_page.skill_adopt_op == .Bulk_Confirm) {
			atlas_page.skills_adopt_all.archive_source = !atlas_page.skills_adopt_all.archive_source
			app.redraw = true
		}
	case .Skills_Adopt_All_Confirm:
		atlas_skills_adopt_all_confirm()
	case .Skills_Adopt_All_Cancel:
		if atlas_page.skill_adopt_load.loading && (atlas_page.skill_adopt_op == .Single_Confirm || atlas_page.skill_adopt_op == .Bulk_Confirm) do break
		if atlas_page.skill_adopt_op == .Bulk_Preview {
			atlas_skill_adopt_op_clear(abandon = true)
		}
		atlas_skills_adopt_all_clear()
		app.redraw = true
	case .Skills_Trust_All:
		atlas_skills_trust_all_run()
	case .Inst_Edit_Global:
		inst := &atlas_page.instructions
		atlas_inst_edit_target("global", inst.global_path, "AGENTS.md", inst.global_exists)
	case .Inst_Edit_Harness:
		if h.idx >= 0 && h.idx < ATLAS_HARNESS_COUNT {
			targets := [ATLAS_HARNESS_COUNT]string{"pi", "claude", "codex", "agy", "copilot"}
			labels := [ATLAS_HARNESS_COUNT]string{"pi.md", "CLAUDE.md", "codex.md", "agy.md", "copilot.md"}
			hh := atlas_page.instructions.harnesses[h.idx]
			atlas_inst_edit_target(targets[h.idx], hh.override_path, labels[h.idx], hh.override_exists)
		}
	case .Inst_Set_Mode:
		hi := h.idx / 4
		mi := h.idx % 4
		if hi >= 0 && hi < ATLAS_HARNESS_COUNT && mi >= 0 && mi < 3 {
			targets := [ATLAS_HARNESS_COUNT]string{"pi", "claude", "codex", "agy", "copilot"}
			modes := [3]string{"inherit", "append", "replace"}
			if atlas_page.instructions.harnesses[hi].mutating || atlas_op_in_flight(.Inst_Set_Mode, targets[hi]) do break
			if atlas_page.instructions.harnesses[hi].mode == modes[mi] do break
			atlas_page.instructions.harnesses[hi].mutating = true
			_ = atlas_op_start(.Inst_Set_Mode, core.Instructions_Set{target = targets[hi], mode = modes[mi]}, key = targets[hi], arg1 = modes[mi])
		}
	case .Inst_Preview_Toggle:
		atlas_page.inst_preview_open = !atlas_page.inst_preview_open
		app.redraw = true
	case .Inst_Preview_Harness:
		if h.idx >= 0 && h.idx < ATLAS_HARNESS_COUNT {
			atlas_page.inst_preview_harness = h.idx
			app.redraw = true
		}
	case .Inst_Native_Open:
		if h.idx >= 0 && h.idx < len(atlas_page.instructions.all_native_files) {
			nf := atlas_page.instructions.all_native_files[h.idx]
			atlas_open_file_path(nf.source_path, nf.filename != "" ? nf.filename : filepath.base(nf.source_path))
		}
	case .Inst_Adopt_Start:
		if h.idx >= 0 && h.idx < len(atlas_page.instructions.all_native_files) {
			nf := atlas_page.instructions.all_native_files[h.idx]
			atlas_inst_adopt_preview(nf.source_path, "global")
		}
	case .Inst_Adopt_Set_Target:
		if atlas_page.inst_adopt.active && !(atlas_page.inst_adopt_load.loading && atlas_page.inst_adopt_op == .Confirm) {
			src := strings.clone(atlas_page.inst_adopt.source_path, context.temp_allocator)
			tgt := h.idx == 0 ? "global" : strings.clone(atlas_page.inst_adopt.harness, context.temp_allocator)
			if tgt == "global" || tgt == "pi" || tgt == "claude" || tgt == "codex" || tgt == "agy" || tgt == "copilot" {
				atlas_inst_adopt_preview(src, tgt)
			}
		}
	case .Inst_Adopt_Toggle_Archive:
		if atlas_page.inst_adopt.active && atlas_page.inst_adopt.can_archive && !(atlas_page.inst_adopt_load.loading && atlas_page.inst_adopt_op == .Confirm) {
			atlas_page.inst_adopt.archive_source = !atlas_page.inst_adopt.archive_source
			app.redraw = true
		}
	case .Inst_Adopt_Confirm:
		atlas_inst_adopt_confirm()
	case .Inst_Adopt_Cancel:
		if atlas_page.inst_adopt_load.loading && atlas_page.inst_adopt_op == .Confirm do break
		if atlas_page.inst_adopt_op == .Preview {
			atlas_inst_adopt_op_clear(abandon = true)
		}
		atlas_inst_adopt_clear()
		app.redraw = true
	case .Subprof_New_Toggle:
		atlas_page.subprof_new_open = !atlas_page.subprof_new_open
		atlas_subprof_new_err_clear()
		if atlas_page.subprof_new_open {
			atlas_page.subprof_new_tpl_idx = 0
			atlas_page.subprof_new_scope_project = false
			tf_set(&atlas_page.subprof_new_slug_field, "")
			ui_do(core.Set_Focus{"atlas_subprof_slug"})
		} else if state.focus_widget == "atlas_subprof_slug" {
			ui_do(core.Set_Focus{""})
		}
		app.redraw = true
	case .Subprof_New_Template:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.templates) {
			atlas_page.subprof_new_tpl_idx = h.idx
			atlas_subprof_new_err_clear()
			tpl := atlas_page.subagent_profiles.templates[h.idx]
			if strings.trim_space(tf_text(&atlas_page.subprof_new_slug_field)) == "" && tpl.id != "blank" && tpl.id != "worker" {
				tf_set(&atlas_page.subprof_new_slug_field, tpl.id)
			}
			app.redraw = true
		}
	case .Subprof_New_Scope:
		atlas_page.subprof_new_scope_project = (h.idx == 1)
		atlas_subprof_new_err_clear()
		app.redraw = true
	case .Subprof_New_Box:
		ui_do(core.Set_Focus{"atlas_subprof_slug"})
	case .Subprof_New_Confirm:
		atlas_subprof_new_submit()
	case .Subprof_New_Cancel:
		atlas_page.subprof_new_open = false
		atlas_subprof_new_err_clear()
		tf_set(&atlas_page.subprof_new_slug_field, "")
		if state.focus_widget == "atlas_subprof_slug" do ui_do(core.Set_Focus{""})
		app.redraw = true
	case .Subprof_Mode_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := &atlas_page.subagent_profiles.profiles[h.idx]
			pk := atlas_subprof_key(p^, context.temp_allocator)
			if p.mutating || atlas_op_in_flight(.Subprof_Patch, pk) do break
			next_mode := p.read_only ? "writer" : "read-only"
			p.mutating = true
			_ = atlas_op_start(.Subprof_Patch, core.Subagent_Profile_Set{
				role        = p.role,
				scope       = p.scope_kind,
				project_cwd = p.project_path,
				mode        = string(next_mode),
			}, key = pk)
		}
	case .Subprof_Model_Menu:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			core.pi_models_refresh()
			menu_open_anchor(Menu_Subprof_Model{role = p.role, scope = p.scope_kind, project_cwd = p.project_path, current = p.model}, anchor_of(clay.ID("atlas_subprof_model", u32(h.idx)), app.pointer))
		}
	case .Subprof_Thinking_Menu:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			menu_open_anchor(Menu_Subprof_Thinking{role = p.role, scope = p.scope_kind, project_cwd = p.project_path, current = p.thinking}, anchor_of(clay.ID("atlas_subprof_think", u32(h.idx)), app.pointer))
		}
	case .Subprof_Cross_Provider_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := &atlas_page.subagent_profiles.profiles[h.idx]
			pk := atlas_subprof_key(p^, context.temp_allocator)
			if p.mutating || atlas_op_in_flight(.Subprof_Patch, pk) do break
			p.mutating = true
			_ = atlas_op_start(.Subprof_Patch, core.Subagent_Profile_Set{
				role           = p.role,
				scope          = p.scope_kind,
				project_cwd    = p.project_path,
				cross_provider = !p.cross_provider,
			}, key = pk)
		}
	case .Subprof_Harness_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := &atlas_page.subagent_profiles.profiles[h.idx]
			pk := atlas_subprof_key(p^, context.temp_allocator)
			if p.mutating || atlas_op_in_flight(.Subprof_Patch, pk) do break
			next_h := make([dynamic]string, 0, 5, context.temp_allocator)
			if h.uval != 0 {
				h_keys := [5]string{"pi", "claude", "agy", "copilot", "codex"}
				if int(h.uval - 1) >= 0 && int(h.uval - 1) < len(h_keys) {
					target_h := h_keys[h.uval - 1]
					if len(p.harnesses) == 0 {
						append(&next_h, target_h)
					} else {
						had := false
						for eh in p.harnesses {
							if eh == target_h {
								had = true
							} else {
								append(&next_h, eh)
							}
						}
						if !had do append(&next_h, target_h)
						if len(next_h) >= 5 do clear(&next_h) // all 5 -> All (empty)
					}
				}
			}
			p.mutating = true
			_ = atlas_op_start(.Subprof_Patch, core.Subagent_Profile_Set{
				role        = p.role,
				scope       = p.scope_kind,
				project_cwd = p.project_path,
				harnesses   = next_h[:],
			}, key = pk)
		}
	case .Subprof_Meta_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			pk := atlas_subprof_key(p, context.temp_allocator)
			if atlas_page.subprof_meta_key == pk {
				atlas_subprof_meta_clear()
				if state.focus_widget == "atlas_subprof_meta_input" do ui_do(core.Set_Focus{""})
			} else {
				atlas_subprof_meta_set(pk)
				tf_set(&atlas_page.subprof_meta_field, strings.join(p.mcp_servers, ", ", context.temp_allocator))
			}
			app.redraw = true
		}
	case .Subprof_Meta_Skill_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) && int(h.uval) >= 0 && int(h.uval) < len(atlas_page.skills) {
			p := &atlas_page.subagent_profiles.profiles[h.idx]
			pk := atlas_subprof_key(p^, context.temp_allocator)
			if p.mutating || atlas_op_in_flight(.Subprof_Patch, pk) do break
			sk_name := atlas_page.skills[h.uval].name
			next_sk := make([dynamic]string, 0, len(p.skills) + 1, context.temp_allocator)
			had := false
			for es in p.skills {
				if es == sk_name {
					had = true
				} else {
					append(&next_sk, es)
				}
			}
			if !had do append(&next_sk, sk_name)
			p.mutating = true
			_ = atlas_op_start(.Subprof_Patch, core.Subagent_Profile_Set{
				role        = p.role,
				scope       = p.scope_kind,
				project_cwd = p.project_path,
				skills      = next_sk[:],
			}, key = pk)
		}
	case .Subprof_Meta_Box:
		ui_do(core.Set_Focus{"atlas_subprof_meta_input"})
	case .Subprof_Meta_Save:
		atlas_subprof_meta_save()
	case .Subprof_Meta_Cancel:
		atlas_subprof_meta_clear()
		if state.focus_widget == "atlas_subprof_meta_input" do ui_do(core.Set_Focus{""})
		app.redraw = true
	case .Subprof_Edit:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			atlas_subprof_edit_role(p.role, p.path, fmt.tprintf("%s.md", p.slug), p.exists)
		}
	case .Subprof_Clone_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			pk := atlas_subprof_key(p, context.temp_allocator)
			if atlas_page.subprof_clone_key == pk {
				atlas_subprof_clone_clear()
				if state.focus_widget == "atlas_subprof_clone_slug" do ui_do(core.Set_Focus{""})
			} else {
				atlas_subprof_clone_set(pk)
				tf_set(&atlas_page.subprof_clone_slug_field, fmt.tprintf("%s-copy", p.slug))
				ui_do(core.Set_Focus{"atlas_subprof_clone_slug"})
			}
			app.redraw = true
		}
	case .Subprof_Clone_Box:
		ui_do(core.Set_Focus{"atlas_subprof_clone_slug"})
	case .Subprof_Clone_Confirm:
		atlas_subprof_clone_submit()
	case .Subprof_Clone_Cancel:
		atlas_subprof_clone_clear()
		if state.focus_widget == "atlas_subprof_clone_slug" do ui_do(core.Set_Focus{""})
		app.redraw = true
	case .Subprof_Preview_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			if atlas_page.subprof_preview_open && atlas_page.subprof_preview_idx == h.idx {
				atlas_page.subprof_preview_open = false
			} else {
				atlas_page.subprof_preview_open = true
				atlas_page.subprof_preview_idx = h.idx
			}
			app.redraw = true
		}
	case .Subprof_Reset:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := &atlas_page.subagent_profiles.profiles[h.idx]
			pk := atlas_subprof_key(p^, context.temp_allocator)
			if p.mutating || atlas_op_in_flight(.Subprof_Reset, pk) || atlas_op_in_flight(.Subprof_Delete, pk) do break
			if atlas_page.subprof_reset_confirm_role == pk || atlas_page.subprof_reset_confirm_role == p.role {
				atlas_subprof_reset_confirm_clear()
			} else {
				atlas_subprof_reset_confirm_set(pk)
			}
			app.redraw = true
		}
	case .Subprof_Reset_Confirm:
		rkey := atlas_page.subprof_reset_confirm_role
		if rkey != "" {
			for &p in atlas_page.subagent_profiles.profiles {
				pk := atlas_subprof_key(p, context.temp_allocator)
				if pk != rkey && p.role != rkey do continue
				if p.mutating || atlas_op_in_flight(.Subprof_Reset, pk) || atlas_op_in_flight(.Subprof_Delete, pk) do break
				p.mutating = true
				if p.is_builtin {
					_ = atlas_op_start(.Subprof_Reset, core.Subagent_Profile_Set{role = p.role, reset = true, expected_hash = p.hash}, key = pk)
				} else {
					_ = atlas_op_start(.Subprof_Delete, core.Subagent_Profile_Delete{role = p.role, scope = p.scope_kind, project_cwd = p.project_path, expected_hash = p.hash}, key = pk)
				}
				break
			}
		}
	case .Subprof_Reset_Cancel:
		atlas_subprof_reset_confirm_clear()
		app.redraw = true
	case .Subprof_Custom_Open:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.custom_files) {
			cf := atlas_page.subagent_profiles.custom_files[h.idx]
			ext := cf.format == "toml" ? "toml" : "md"
			atlas_open_file_path(cf.path, fmt.tprintf("%s.%s", cf.name, ext))
		}
	case .Subprof_Custom_Adopt_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.custom_files) {
			cf := atlas_page.subagent_profiles.custom_files[h.idx]
			if atlas_page.subprof_adopt_source == cf.path {
				atlas_subprof_adopt_clear()
			} else {
				atlas_subprof_adopt_set(cf.path)
				atlas_page.subprof_adopt_archive = cf.can_archive
			}
			app.redraw = true
		}
	case .Subprof_Custom_Adopt_Archive:
		atlas_page.subprof_adopt_archive = !atlas_page.subprof_adopt_archive
		app.redraw = true
	case .Subprof_Custom_Adopt_Confirm:
		ci := atlas_subprof_find_custom_by_path(atlas_page.subprof_adopt_source)
		if ci < 0 {
			atlas_subprof_adopt_clear()
			app.redraw = true
			break
		}
		cf := &atlas_page.subagent_profiles.custom_files[ci]
		if cf.mutating || atlas_op_in_flight(.Subprof_Adopt, cf.path) do break
		cf.mutating = true
		target_scope := (cf.scope_kind == "project" && cf.project_path != "") ? "project" : "global"
		target_proj := target_scope == "project" ? cf.project_path : ""
		_ = atlas_op_start(.Subprof_Adopt, core.Subagent_Adopt{
			source_path    = cf.path,
			archive_native = cf.can_archive && atlas_page.subprof_adopt_archive,
			scope          = target_scope,
			project_cwd    = target_proj,
		}, key = cf.path)
	case .Subprof_Custom_Adopt_Cancel:
		atlas_subprof_adopt_clear()
		app.redraw = true
	case .Subprof_Adopt_All_Start:
		if atlas_op_in_flight(.Subprof_Adopt_All) do break
		atlas_page.subprof_adopt_all_open = !atlas_page.subprof_adopt_all_open
		if atlas_page.subprof_adopt_all_open {
			atlas_page.subprof_adopt_all_archive = true
		}
		app.redraw = true
	case .Subprof_Adopt_All_Toggle_Archive:
		atlas_page.subprof_adopt_all_archive = !atlas_page.subprof_adopt_all_archive
		app.redraw = true
	case .Subprof_Adopt_All_Confirm:
		if atlas_op_in_flight(.Subprof_Adopt_All) do break
		_ = atlas_op_start(.Subprof_Adopt_All, core.Subagents_Adopt_All{
			scope          = "global",
			archive_native = atlas_page.subprof_adopt_all_archive,
		})
	case .Subprof_Adopt_All_Cancel:
		atlas_page.subprof_adopt_all_open = false
		app.redraw = true
	case .Adoption_Restore_Keep:
		if atlas_page.adopt_restore_load.loading do break
		if h.idx >= 0 && h.idx < len(atlas_page.adoptions) {
			ad := atlas_page.adoptions[h.idx]
			atlas_adopt_confirm_clear()
			atlas_adoption_restore_start(ad.id, ad.source_path, ad.dest_path, remove_copy = false, force_overwrite = false, from_confirm = false)
		}
	case .Adoption_Restore_Remove:
		if atlas_page.adopt_restore_load.loading do break
		if h.idx >= 0 && h.idx < len(atlas_page.adoptions) {
			ad := atlas_page.adoptions[h.idx]
			atlas_adopt_confirm_set(ad.id, ad.source_path, ad.dest_path, remove_copy = true, force_overwrite = false)
			app.redraw = true
		}
	case .Adoption_Restore_Confirm:
		if atlas_page.adopt_confirm.active && !atlas_page.adopt_restore_load.loading {
			ac := atlas_page.adopt_confirm
			atlas_adoption_restore_start(ac.id, ac.source_path, ac.dest_path, ac.remove_deckhand_copy, ac.force_overwrite, from_confirm = true)
		}
	case .Adoption_Restore_Cancel:
		if atlas_page.adopt_restore_load.loading do break
		atlas_adopt_confirm_clear()
		app.redraw = true
	case .Rule_Approve:
		if h.idx >= 0 && h.idx < len(atlas_page.rule_proposals) {
			p := atlas_page.rule_proposals[h.idx]
			if p.mutating || p.status != "pending" || atlas_rule_op_in_flight(p.id) do break
			pid := strings.clone(p.id, context.temp_allocator)
			atlas_page.rule_proposals[h.idx].mutating = true
			_ = atlas_op_start(.Rule_Approve, core.Rule_Approve{proposal_id = pid, reject = false}, key = pid)
		}
	case .Rule_Reject:
		if h.idx >= 0 && h.idx < len(atlas_page.rule_proposals) {
			p := atlas_page.rule_proposals[h.idx]
			if p.mutating || p.status != "pending" || atlas_rule_op_in_flight(p.id) do break
			pid := strings.clone(p.id, context.temp_allocator)
			atlas_page.rule_proposals[h.idx].mutating = true
			_ = atlas_op_start(.Rule_Reject, core.Rule_Approve{proposal_id = pid, reject = true}, key = pid)
		}
	case .Rule_Drift_Lint:
		atlas_drift_lint_run()
	case .Rule_Prune:
		if atlas_op_in_flight(.Rule_Prune) do break
		_ = atlas_op_start(.Rule_Prune, core.Rule_Prune{min_age_days = 90})
	}
	app.redraw = true
}

atlas_page_tip :: proc(h: Hit_Atlas) -> (label, keys: string) {
	#partial switch h.what {
	case .Model:             return "Change the model: pi's model selector", "⌃L"
	case .Start:             return "Start Atlas", ""
	case .Open_Inbox:        return "Open Atlas Inbox (pending approvals)", ""
	case .Pause_Learning:    return (state.settings.learning_paused || atlas_page.overview.rev_tripped) ? "Resume Atlas learning" : "Emergency pause all Atlas learning", ""
	case .Pause_Mods:        return (state.settings.mods_paused || atlas_page.overview.mod_tripped) ? "Resume Lua mods" : "Emergency pause all Lua mods", ""
	case .Mod_Restart_Safe:  return "Pause all mods and stop running mod hosts", ""
	case .Notes:             return "Set up Deckhand's main folder", ""
	}
	return "", ""
}

atlas_page_event :: proc(e: ^sapp.Event) -> bool {
	if !atlas_session_active() do return false

	// Memory / Skills & Rules search & project-scope filter Enter / Escape handling
	if (state.focus_widget == "atlas_memory_search" || state.focus_widget == "atlas_sr_search" || state.focus_widget == "atlas_skill_proj_filter" || state.focus_widget == "atlas_subprof_slug" || state.focus_widget == "atlas_subprof_clone_slug" || state.focus_widget == "atlas_subprof_meta_input") && e.type == .KEY_DOWN {
		if e.key_code == .ENTER || e.key_code == .KP_ENTER {
			if state.focus_widget == "atlas_memory_search" {
				atlas_memory_do_search(force = true)
			} else if state.focus_widget == "atlas_skill_proj_filter" {
				atlas_skill_picker_filter_enter()
			} else if state.focus_widget == "atlas_subprof_slug" {
				atlas_subprof_new_submit()
			} else if state.focus_widget == "atlas_subprof_clone_slug" {
				atlas_subprof_clone_submit()
			} else if state.focus_widget == "atlas_subprof_meta_input" {
				atlas_subprof_meta_save()
			}
			return true
		}
		if e.key_code == .ESCAPE {
			ui_do(core.Set_Focus{""})
			return true
		}
	}

	// Wheel scroll over any visible Atlas view pane (works across split panes even when unfocused)
	if e.type == .MOUSE_SCROLL && !over_overlay() {
		if atlas_view_visible(.Memory) && atlas_page.mem_mode == .Browse && inside(clay.ID("atlas_mem_list"), e.mouse_x, e.mouse_y) {
			atlas_page.mem_scroll -= e.scroll_y * SCROLL_STEP
			_, _, atlas_page.mem_scroll = core.files_visible(len(atlas_page.mem_rows), atlas_page.mem_scroll, atlas_page.mem_view_h, ATLAS_MEM_ROW_H)
			app.redraw = true
			return true
		}
		for v in core.Atlas_View {
			if !atlas_view_visible(v) do continue
			if inside(atlas_scroll_id(v), e.mouse_x, e.mouse_y) {
				chrome_scroll_event(e)
				app.redraw = true
				return true
			}
		}
	}

	// Keyboard handling ONLY when the focused pane shows an Atlas_View_Tab (never on Chat/Shell/Editor/Claude/Browser).
	av, has_av := atlas_active_view()
	if !has_av do return false

	// Never eat keyboard/paste events when a non-Atlas widget (e.g. Files sidebar, sidebar filter) has focus.
	if state.focus_widget != "" && !strings.has_prefix(state.focus_widget, "atlas_") do return false

	if atlas_page.skill_picker.mode != .None && state.focus_widget == "" && e.type == .KEY_DOWN && e.key_code == .ESCAPE {
		if atlas_skill_picker_interactive() {
			atlas_skill_picker_clear()
			app.redraw = true
		}
		return true
	}

	// Inbox keyboard triage when no text field has focus and no modifiers are held
	if av == .Inbox && state.focus_widget == "" && !over_overlay() && e.type == .KEY_DOWN {
		no_mod := (e.modifiers & (sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL | sapp.MODIFIER_ALT)) == 0
		if no_mod && len(atlas_page.proposals) > 0 {
			#partial switch e.key_code {
			case .UP, .K:
				atlas_inbox_set_selected(max(0, atlas_page.inbox_selected - 1))
				app.redraw = true
				return true
			case .DOWN, .J:
				atlas_inbox_set_selected(min(len(atlas_page.proposals) - 1, atlas_page.inbox_selected + 1))
				app.redraw = true
				return true
			case .ENTER, .KP_ENTER:
				if e.key_repeat do return true
				atlas_inbox_set_expanded(atlas_page.inbox_expanded == atlas_page.inbox_selected ? -1 : atlas_page.inbox_selected)
				app.redraw = true
				return true
			case .A:
				if e.key_repeat do return true
				return atlas_inbox_triage("approve")
			case .X:
				if e.key_repeat do return true
				return atlas_inbox_triage("dismiss_once")
			case .D:
				if e.key_repeat do return true
				if (e.modifiers & sapp.MODIFIER_SHIFT) != 0 {
					return atlas_inbox_triage("dismiss_once")
				}
				return atlas_inbox_triage("dismiss")
			}
		}
	}

	// Escape in an Atlas view clears inline pickers/overlays/filters/focus — does NOT leave Atlas.
	if e.type == .KEY_DOWN && e.key_code == .ESCAPE && state.focus_widget == "" && !over_overlay() {
		cleared := false
		if atlas_page.inst_adopt.active {
			if atlas_page.inst_adopt_op == .Preview do atlas_inst_adopt_op_clear(abandon = true)
			atlas_inst_adopt_clear()
			cleared = true
		}
		if atlas_page.skill_adopt.active {
			if atlas_page.skill_adopt_op == .Single_Preview do atlas_skill_adopt_op_clear(abandon = true)
			atlas_skill_adopt_clear()
			cleared = true
		}
		if atlas_page.skills_adopt_all.active {
			if atlas_page.skill_adopt_op == .Bulk_Preview do atlas_skill_adopt_op_clear(abandon = true)
			atlas_skills_adopt_all_clear()
			cleared = true
		}
		if atlas_page.skill_remove_confirm.active {
			atlas_skill_remove_confirm_clear()
			cleared = true
		}
		if atlas_page.subprof_reset_confirm_role != "" {
			atlas_subprof_reset_confirm_clear()
			cleared = true
		}
		if atlas_page.subprof_new_open {
			atlas_page.subprof_new_open = false
			atlas_subprof_new_err_clear()
			cleared = true
		}
		if atlas_page.subprof_clone_key != "" {
			atlas_subprof_clone_clear()
			cleared = true
		}
		if atlas_page.subprof_meta_key != "" {
			atlas_subprof_meta_clear()
			cleared = true
		}
		if atlas_page.subprof_adopt_source != "" {
			atlas_subprof_adopt_clear()
			cleared = true
		}
		if atlas_page.subprof_adopt_all_open {
			atlas_page.subprof_adopt_all_open = false
			cleared = true
		}
		if atlas_page.adopt_confirm.active {
			atlas_adopt_confirm_clear()
			cleared = true
		}
		if av == .Skills_Rules && atlas_page.tab_scope_filter.active {
			atlas_clear_tab_scope_filter()
			cleared = true
		}
		if cleared do app.redraw = true
		return true
	}

	// On Atlas management views, consume non-Super keyboard events and paste so they stay local.
	if (e.type == .KEY_DOWN || e.type == .KEY_UP || e.type == .CHAR || e.type == .CLIPBOARD_PASTED) && !over_overlay() {
		if e.type == .CLIPBOARD_PASTED || (e.modifiers & sapp.MODIFIER_SUPER) == 0 {
			return true
		}
	}
	return false
}
