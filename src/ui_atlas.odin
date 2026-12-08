package main

// Unified Atlas Control Center + Dedicated Atlas Right Sidebar Health Card.
//
// Atlas is a first-class multi-tab session (home_session()) using Deckhand's standard
// top tab bar and pane/tab engine:
//   - Pinned tabs (5 total): Chat (Pi_Tab) + 4 live operational views (Inbox, Memory,
//     Insights & Problems, Activity & Audit as core.Atlas_View_Tab) rendered directly inside
//     pane_layout(). Static configuration & authoring live in Settings (⌘,).
//   - Dynamic tabs (files, shells, Claude/Codex, browser, changes, app) open beside the pinned
//     tabs and support full split-pane and ⌘W/⇧⌘T workflows.
//   - Dedicated Atlas Right Sidebar (reusing Deckhand's real right_column in ui.odin):
//       - Top: atlas_sidebar_health_card() — Atlas status + Model button + calm 1-line learning
//         status + Settings → Atlas & Learning deep-link, expanding ONLY for real exceptions.
//
// Tab implementations live in sibling files:
//   ui_atlas_ops.odin, ui_atlas_inbox.odin, ui_atlas_memory.odin, ui_atlas_insights.odin,
//   ui_atlas_history.odin, ui_atlas_mods.odin, ui_atlas_instructions.odin,
//   ui_atlas_skills.odin, ui_atlas_subagents.odin.

import "base:runtime"
import "core:fmt"
import "core:path/filepath"
import "core:strings"
import "core:time"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

ATLAS_CONTENT_MAX_W :: f32(960)

Atlas_Tab :: enum u8 {
	Chat,
	Inbox,
	Memory,
	Skills_Rules,
	Mods,
	Jobs,
	History_Safety,
	Insights,
}

ATLAS_TAB_LABELS := [Atlas_Tab]string{
	.Chat           = "Chat",
	.Inbox          = "Inbox",
	.Memory         = "Memory",
	.Skills_Rules   = "Instructions & Skills",
	.Mods           = "Mods",
	.Jobs           = "Jobs",
	.History_Safety = "Activity & Audit",
	.Insights       = "Insights & Problems",
}

Atlas_Hit_Kind :: enum u8 {
	Model,
	Start,
	Notes,
	Open_Inbox,
	Open_Skills_Rules,
	Open_Atlas_Settings,
	Open_Policies, // the nudge bar's Why?: Settings → Policies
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
	Mem_Rebuild_Full,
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
	Mem_Remember_Toggle,
	Mem_Remember_Text,
	Mem_Remember_Why,
	Mem_Remember_Target,
	Mem_Remember_Kind,
	Mem_Remember_Project,
	Mem_Remember_Save,
	Mem_Remember_Cancel,
	Mem_Edit_Start,
	Mem_Edit_Text,
	Mem_Edit_Why,
	Mem_Edit_Save,
	Mem_Edit_Cancel,
	Mem_Search_Kind,
	Mem_Search_Harness,
	Mem_Search_Role,
	Mem_Search_All_Projects,
	Mem_Search_Project_Pick,
	Mem_Search_All_Accounts,
	Quick_File,
	Sr_Search_Box,
	Sr_Search_Clear,
	Sr_Scope_Clear,
	Ledger_Refresh,
	Ledger_Check,
	Ledger_Undo,
	Ledger_Kind_Filter,
	Ledger_Bulk_Undo_Pick,
	Ledger_Bulk_Undo_Confirm,
	Ledger_Bulk_Undo_Cancel,
	Curator_Report_Open,
	Curator_Run,
	Curator_Archive_Start,
	Curator_Archive_Confirm,
	Curator_Archive_Cancel,
	Prob_Days,
	Prob_Detector_Pick,
	Prob_Project_Pick,
	Prob_All_Accounts,
	Prob_Include_Resolved,
	Prob_Refresh,
	Prob_Occ_Toggle,
	Prob_Occ_More,
	Prob_Investigate,
	Prob_Open_Finding,
	Rule_Open_File,
	Rule_Prune_Days,
	Review_Run,
	Synthesis_Run,
	Review_Model,
	Policy_Suggest,
	Proposal_Select,
	Proposal_Toggle_Details,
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
	Subprof_Skills_Picker,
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

// Which Atlas text input is focused under canonical focus_widget == "atlas_input".
Atlas_Input_Kind :: enum u8 {
	None,
	Mem_Search,
	Mem_Add_Text,
	Mem_Add_Why,
	Mem_Edit_Text,
	Mem_Edit_Why,
	Sr_Search,
	Subprof_New_Slug,
	Subprof_Clone_Slug,
	Subprof_Meta_Input,
}

Atlas_Tab_Scope_Filter :: struct {
	active:       bool,
	project_root: string, // heap (canonical via core.scope_canonical_project)
	harness:      string, // heap ("pi" | "claude" | "codex" | "agy" | "copilot")
	model:        string, // heap
	label:        string, // heap
}

Atlas_Page_State :: struct {
	tab:                  Atlas_Tab, // mirrors the focused pane's Atlas view (or .Chat)
	visible_views:        bit_set[core.Atlas_View],
	pending_tab:          Atlas_Tab,
	has_pending_tab:      bool,
	last_memory_sync_gen: u64,
	last_atlas_pending:   int,
	focus_input:          Atlas_Input_Kind,

	// Resource slots (arenas, loaded flags, async loads) for all 14 Atlas data resources
	res: [Atlas_Resource]Atlas_Resource_Slot,

	// Unified inline drawer + shared drawer text field
	drawer:       Atlas_Drawer,
	drawer_field: Text_Field,

	// Overview
	overview: core.Atlas_Wire_Overview,

	// Inbox & proposals
	inbox_selected:      int,
	inbox_expanded:      int, // -1 = none
	inbox_visible_limit: int,
	inbox_selected_id:   string, // heap
	inbox_expanded_id:   string, // heap
	proposals:           [dynamic]core.Atlas_Wire_Proposal,
	prop_ui:             map[string]Atlas_Proposal_UI, // heap-keyed per-proposal local UI overrides

	// Policies, Rejections, Mods, Adoptions, Rules, Ledger
	policies:       [dynamic]core.Atlas_Wire_Policy,
	rejections:     [dynamic]core.Atlas_Wire_Rejection,
	mods:           []core.Atlas_Wire_Mod,
	adoptions:      []core.Atlas_Wire_Adoption,
	rule_proposals: [dynamic]core.Atlas_Wire_Rule_Proposal,
	tracked_rules:  []core.Atlas_Wire_Tracked_Rule,
	drift_summary:  string, // in res[.Rules].arena
	led_changes:    []core.Atlas_Wire_Ledger_Change,
	led_oob_count:  int,
	led_checked:    bool,
	led_kind_filter: string, // static literal: "" | "memory" | "rule" | "skill" | "policy" | "mod" | "adoption"

	// Insights & Problems state
	problems:             core.Atlas_Wire_Problems,
	prob_days:            int,    // 7 | 14 | 30 (default 14)
	prob_detector:        string, // static literal or "" (All)
	prob_project_id:      u64,    // 0 = All projects
	prob_all_accounts:    bool,
	prob_include_resolved: bool,
	prob_occ_id:          string, // heap; expanded problem id
	prob_occ_seq:         u64,
	prob_occ_req_seq:     u64,
	prob_occ_req_id:      string, // heap
	prob_occ_req_append:  bool,
	prob_occ_total:       int,
	prob_occ_items:       [dynamic]Atlas_Wire_Problem_Occurrence,
	prob_findings:        map[string]Atlas_Investigate_Note, // heap-keyed by problem_id
	curator:              core.Atlas_Wire_Curator_Report,
	prune_min_age_days:   int, // 30 | 60 | 90 | 180 (default 90)

	// Skills & Rules search + tab scope filter
	sr_field:         Text_Field,
	tab_scope_filter: Atlas_Tab_Scope_Filter,

	// Memory search & open (+ search filters)
	mem_field:              Text_Field,
	mem_search_seq:         u64,
	mem_search_req_seq:     u64,
	mem_search_req_query:   string, // heap (includes filter signature)
	mem_search_shown_query: string, // heap
	mem_search_pending_q:   string, // heap
	mem_s_kind:             string, // static: "" | "transcript" | "memory" | "skill"
	mem_s_harness:          string, // static: "" | "pi" | "claude" | "codex" | "copilot"
	mem_s_role:             string, // static: "" | "user" | "assistant" | "tool"
	mem_s_all_projects:     bool,
	mem_s_project_id:       u64,
	mem_s_all_accounts:     bool,
	mem_open_seq:           u64,
	mem_open_req_seq:       u64,
	mem_open_req_id:        string, // heap
	mem_open_err_id:        string, // heap
	mem_hits:               [dynamic]core.Atlas_Wire_Memory_Hit,
	mem_note:               string,
	mem_open_id:            string,
	mem_open_body:          string,
	mem_searched:           bool,

	// Memory + Remember inline drawer & inline Edit dock state
	mem_add_open:     bool,
	mem_add_text:     Text_Field,
	mem_add_why:      Text_Field,
	mem_add_target:   string, // static: "user" | "memory" | "recall"
	mem_add_kind:     string, // static: "fact" | "preference" | "lesson" | "project"
	mem_add_project:  string, // heap
	mem_add_err:      string, // heap
	mem_edit_open:    bool,
	mem_edit_id:      string, // heap
	mem_edit_version: int,
	mem_edit_text:    Text_Field,
	mem_edit_why:     Text_Field,
	mem_edit_err:     string, // heap

	// Memory browser ("What Atlas knows", virtualized via core.files_visible)
	mem_mode:              Atlas_Mem_Mode,
	mem_filter:            Atlas_Mem_Filter,
	mem_browse_seq:        u64,
	mem_browse_req:        Atlas_Mem_Browse_Req,
	mem_browse_pending:    Atlas_Mem_Browse_Pending,
	mem_browse_stage:      Atlas_Mem_Browse_Stage,
	mem_items:             [dynamic]core.Atlas_Wire_Memory_Item,
	mem_rows:              [dynamic]Atlas_Mem_Display_Row,
	mem_total:             int,
	mem_has_more:          bool,
	mem_next_cursor:       string,
	mem_user_used:         int,
	mem_user_cap:          int,
	mem_memory_used:       int,
	mem_memory_cap:        int,
	mem_curate_err:        string, // heap
	mem_selected_id:       string, // heap
	mem_forget_confirm_id: string, // heap
	mem_scroll:            f32,
	mem_view_h:            f32,
	mem_first:             int,
	mem_last:              int,

	// Instructions
	instructions:          core.Atlas_Wire_Instructions,
	inst_all_native_files: [dynamic]core.Atlas_Wire_Native_Instruction_File, // in res[.Instructions].arena
	inst_preview_open:     bool,
	inst_preview_harness:  int,
	inst_adopt_async:      Client_Async,
	inst_adopt_op:         Atlas_Inst_Adopt_Op,
	inst_adopt_req_source: string, // heap
	inst_adopt_req_target: string, // heap

	// Subagent profiles
	subagent_profiles:    core.Atlas_Wire_Subagent_Profiles,
	subprof_preview_open: bool,
	subprof_preview_idx:  int,

	// Skills
	skills:                 [dynamic]core.Atlas_Wire_Deckhand_Skill,
	native_skills:          [dynamic]core.Atlas_Wire_Native_Skill,
	skill_filter:           Atlas_Skill_Filter,
	skill_adopt_async:      Client_Async,
	skill_adopt_op:         Atlas_Skill_Adopt_Op,
	skill_adopt_req_source: string, // heap
	skill_adopt_req_slug:   string, // heap
	skill_adopt_req_count:  int,
	skills_trust_all_async: Client_Async,
	skill_scope_async:      Client_Async,
	skill_scope_req:        Atlas_Skill_Scope_Req,
	skill_picker:           Atlas_Skill_Scope_Picker,

	// Adoption restore one-shot action
	adopt_restore_async: Client_Async,
	adopt_restore_req:   Atlas_Adopt_Restore_Req,

	// Non-blocking user-triggered actions (backed by Client_Async)
	ops: [dynamic]Atlas_Async_Op,
}

ATLAS_INBOX_PAGE_SIZE :: 40

atlas_page: Atlas_Page_State = {
	tab                 = .Chat,
	inbox_expanded      = -1,
	inbox_visible_limit = ATLAS_INBOX_PAGE_SIZE,
	prob_days           = 14,
	prob_all_accounts   = true,
	prune_min_age_days  = 90,
	mem_s_all_projects  = true,
	mem_s_all_accounts  = true,
	mem_add_target      = "memory",
	mem_add_kind        = "fact",
}

// ---- Unified focus widget ("atlas_input") with legacy ID backwards compatibility ----

atlas_focus_set :: proc(kind: Atlas_Input_Kind) {
	atlas_page.focus_input = kind
	ui_do(core.Set_Focus{kind == .None ? "" : "atlas_input"})
}

atlas_focus_clear :: proc() {
	atlas_page.focus_input = .None
	if strings.has_prefix(state.focus_widget, "atlas_") {
		ui_do(core.Set_Focus{""})
	}
}

atlas_clear_atlas_focus :: proc() {
	atlas_focus_clear()
}

atlas_active_input_kind :: proc() -> Atlas_Input_Kind {
	switch state.focus_widget {
	case "atlas_input":
		if atlas_page.focus_input != .None do return atlas_page.focus_input
		#partial switch _ in atlas_page.drawer {
		case Atlas_Drawer_Subprof_New:   return .Subprof_New_Slug
		case Atlas_Drawer_Subprof_Clone: return .Subprof_Clone_Slug
		case Atlas_Drawer_Subprof_Meta:  return .Subprof_Meta_Input
		}
		if av, ok := atlas_active_view(); ok {
			#partial switch av {
			case .Memory:       return .Mem_Search
			case .Skills_Rules: return .Sr_Search
			}
		}
		return .None
	case "atlas_memory_search":      return .Mem_Search
	case "atlas_sr_search":          return .Sr_Search
	case "atlas_subprof_slug":       return .Subprof_New_Slug
	case "atlas_subprof_clone_slug": return .Subprof_Clone_Slug
	case "atlas_subprof_meta_input": return .Subprof_Meta_Input
	}
	return .None
}

atlas_input_focused :: proc() -> bool {
	return atlas_active_input_kind() != .None
}

atlas_input_is :: proc(kind: Atlas_Input_Kind) -> bool {
	return kind != .None && atlas_active_input_kind() == kind
}

atlas_focused_field :: proc() -> (f: ^Text_Field, text_id, box_id: clay.ElementId) {
	switch atlas_active_input_kind() {
	case .None:               return nil, {}, {}
	case .Mem_Search:         return &atlas_page.mem_field, clay.ID("atlas_mem_text"), clay.ID("atlas_mem_box")
	case .Mem_Add_Text:       return &atlas_page.mem_add_text, clay.ID("atlas_mem_add_text_t"), clay.ID("atlas_mem_add_text_b")
	case .Mem_Add_Why:        return &atlas_page.mem_add_why, clay.ID("atlas_mem_add_why_t"), clay.ID("atlas_mem_add_why_b")
	case .Mem_Edit_Text:      return &atlas_page.mem_edit_text, clay.ID("atlas_mem_edit_text_t"), clay.ID("atlas_mem_edit_text_b")
	case .Mem_Edit_Why:       return &atlas_page.mem_edit_why, clay.ID("atlas_mem_edit_why_t"), clay.ID("atlas_mem_edit_why_b")
	case .Sr_Search:          return &atlas_page.sr_field, clay.ID("atlas_sr_text"), clay.ID("atlas_sr_box")
	case .Subprof_New_Slug:   return &atlas_page.drawer_field, clay.ID("atlas_subprof_slug_text"), clay.ID("atlas_subprof_slug_box")
	case .Subprof_Clone_Slug: return &atlas_page.drawer_field, clay.ID("atlas_subprof_clone_text"), clay.ID("atlas_subprof_clone_box")
	case .Subprof_Meta_Input: return &atlas_page.drawer_field, clay.ID("atlas_subprof_meta_text"), clay.ID("atlas_subprof_meta_box")
	}
	return nil, {}, {}
}

atlas_input_submit :: proc() {
	switch atlas_active_input_kind() {
	case .Mem_Search:         atlas_memory_do_search(force = true)
	case .Mem_Add_Text, .Mem_Add_Why:
		atlas_memory_add_submit()
	case .Mem_Edit_Text, .Mem_Edit_Why:
		atlas_memory_edit_submit()
	case .Subprof_New_Slug:   atlas_subprof_new_submit()
	case .Subprof_Clone_Slug: atlas_subprof_clone_submit()
	case .Subprof_Meta_Input: atlas_subprof_meta_save()
	case .None, .Sr_Search:
	}
}

// ---- Tab / view bridging & lifecycle ----

atlas_tab_to_view :: proc(tab: Atlas_Tab) -> (core.Atlas_View, bool) {
	switch tab {
	case .Chat:           return {}, false
	case .Inbox:          return .Inbox, true
	case .Memory:         return .Memory, true
	case .Skills_Rules:   return .Skills_Rules, true
	case .Mods:           return .Mods, true
	case .Jobs:           return .Jobs, true
	case .History_Safety: return .History_Safety, true
	case .Insights:       return .Insights, true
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
	case .Insights:       return .Insights
	}
	return .Chat
}

atlas_scroll_id :: proc(v: core.Atlas_View) -> clay.ElementId {
	return clay.ID("atlas_tab_scroll", u32(v))
}

atlas_session_active :: proc() -> bool {
	cs := core.cur_view()
	return cs != nil && cs.home && !settings_page_shown() && !usage_page_shown() && !project_search_shown() && !deck_shown()
}

atlas_active_view :: proc() -> (core.Atlas_View, bool) {
	if !atlas_session_active() do return {}, false
	cs := core.cur_view()
	if tab := core.pane_tab(cs, core.session_focused_pane(cs)); tab != nil {
		if av, is_av := tab.kind.(core.Atlas_View_Tab); is_av do return av.view, true
	}
	return {}, false
}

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
	// Legacy Atlas tabs migrated to Settings / Left Sidebar Jobs redirect gracefully.
	#partial switch tab {
	case .Skills_Rules:
		settings_page_open(.Subagents)
		return
	case .Mods:
		settings_page_open(.Mods)
		return
	case .Jobs:
		settings_page_off()
		usage_page_off()
		ui_do(core.Set_Left_Tab{tab = .Jobs})
		return
	}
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

// ---- Tab scope filter ("Atlas: what's applied to this tab") ----

atlas_clear_tab_scope_filter :: proc() {
	f := &atlas_page.tab_scope_filter
	delete(f.project_root)
	delete(f.harness)
	delete(f.model)
	delete(f.label)
	f^ = {}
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
	app.redraw = true
}

atlas_tab_scope_matches :: proc(projects_csv, harnesses_csv, models_csv: string) -> bool {
	f := &atlas_page.tab_scope_filter
	if !f.active do return true
	sc, err := core.scope_parse_csv_fields(projects_csv, harnesses_csv, models_csv, context.temp_allocator)
	if err != "" || sc.invalid do return false
	return core.scope_matches(sc, f.project_root, f.harness, f.model)
}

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
			case .Pi:      harness = "pi"
			case .Claude:  harness = "claude"
			case .Codex:   harness = "codex"
			case .Agy:     harness = "agy"
			case .Copilot: harness = "copilot"
			}
		}
	}
	settings_page_open(.Instructions) // a fresh open clears an earlier filter (sp_open)
	atlas_set_tab_scope_filter(cwd, harness, model)
	toast_show(fmt.tprintf("Settings: showing what applies to %s", atlas_page.tab_scope_filter.label))
	app.redraw = true
}

// A native skill's harness against the filter (Codex-format skills count for Antigravity and Copilot too).
atlas_native_skill_matches_scope :: proc(ns: core.Atlas_Wire_Native_Skill) -> bool {
	sf := &atlas_page.tab_scope_filter
	if !sf.active || sf.harness == "" do return true
	return ns.harness == sf.harness || ((sf.harness == "codex" || sf.harness == "agy" || sf.harness == "copilot") && ns.also_codex)
}

// "Applied to: X [Clear]" at the top of the Settings pages that apply the filter (Instructions,
// Subagents, Skills); nothing when it is off.
atlas_scope_chip :: proc(w: f32) {
	sf := &atlas_page.tab_scope_filter
	if !sf.active do return
	th := theme()
	if clay.UI(clay.ID("atlas_sr_scope_chip"))({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_2), childAlignment = {y = .Center}},
		backgroundColor = cc(with_alpha(th.accent, 0.10)),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(with_alpha(th.accent, 0.45)), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		room := max(px(40), w - px(3 * SP_2) - atlas_pill_w("Clear"))
		clay.TextDynamic(clip(fmt.tprintf("Applied to: %s", sf.label), room, FONT_UI_SMALL), txt_single(th.text, FONT_UI_SMALL))
		spacer()
		atlas_pill_btn(clay.ID("atlas_sr_scope_clear"), "Clear", {what = .Sr_Scope_Clear})
	}
}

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

// Called from ui_layout BEFORE clay.BeginLayout() so all state sync & refreshes happen outside layout.
atlas_page_sync :: proc() {
	if !atlas_session_active() {
		atlas_page.visible_views = {}
		if !client_separate() do atlas_page.has_pending_tab = false
		atlas_focus_clear()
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
	fk := atlas_active_input_kind()
	is_mem_fk := fk == .Mem_Search || fk == .Mem_Add_Text || fk == .Mem_Add_Why || fk == .Mem_Edit_Text || fk == .Mem_Edit_Why
	if is_mem_fk && !atlas_view_visible(.Memory) {
		atlas_focus_clear()
	} else if fk != .None && !is_mem_fk && !atlas_view_visible(.Skills_Rules) {
		atlas_focus_clear()
	}

	cur_views: bit_set[core.Atlas_View]
	for v in core.Atlas_View do if atlas_view_visible(v) do cur_views += {v}
	newly_shown := cur_views - atlas_page.visible_views
	if .Skills_Rules not_in cur_views {
		atlas_skill_picker_clear()
		atlas_drawer_clear_if(Atlas_Drawer_Skill_Remove)
		atlas_drawer_clear_if(Atlas_Drawer_Subprof_Reset)
	}
	atlas_page.visible_views = cur_views

	ov_slot := &atlas_page.res[.Overview]
	if !ov_slot.loaded {
		if ov_slot.load.async.active do return
		if ov_slot.load.err == "" {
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
	mb_slot := &atlas_page.res[.Mem_Browse]
	if .Memory in cur_views && atlas_page.mem_mode == .Browse && !mb_slot.loaded && !mb_slot.load.async.active && mb_slot.load.err == "" {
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
	atlas_drawer_clear_if(Atlas_Drawer_Skill_Remove)
	atlas_drawer_clear_if(Atlas_Drawer_Subprof_Reset)
	atlas_page.has_pending_tab = false
	if editor_bar_focused() do ui_do(core.Set_Focus{""})
	if state.home_open {
		ui_do(core.Set_Home{open = false})
	}
	app.redraw = true
}

// Returns true ONLY when `path` is an Atlas-managed file so saving unrelated files never clears pickers/drawers.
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
	pths := &atlas_page.overview.paths
	for p in ([5]string{pths.user_md, pths.memory_md, pths.forgotten_md, pths.review_prompt_md, pths.curator_report_md}) {
		if same_path(rp, p) do return true
	}
	if pths.mods_dir != "" {
		if md := core.fs_real(pths.mods_dir); md != "" && core.within(rp, md) do return true
	}
	if same_path(rp, atlas_page.instructions.global.path) do return true
	for hi in 0 ..< ATLAS_HARNESS_COUNT {
		h := atlas_inst_harness(hi)
		if same_path(rp, h.override_path) do return true
		for nf in h.native_files do if same_path(rp, nf.source_path) do return true
	}
	for nf in atlas_page.inst_all_native_files do if same_path(rp, nf.source_path) do return true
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
	keep_inst := atlas_page.inst_adopt_async.active && atlas_page.inst_adopt_op == .Confirm
	keep_skill := atlas_page.skill_adopt_async.active && (atlas_page.skill_adopt_op == .Single_Confirm || atlas_page.skill_adopt_op == .Bulk_Confirm)
	if !keep_inst && atlas_page.inst_adopt_op == .Preview {
		atlas_inst_adopt_op_clear(abandon = true)
	}
	if !keep_skill && (atlas_page.skill_adopt_op == .Single_Preview || atlas_page.skill_adopt_op == .Bulk_Preview) {
		atlas_skill_adopt_op_clear(abandon = true)
	}
	switch _ in atlas_page.drawer {
	case Atlas_Drawer_Inst_Adopt:
		if !keep_inst do atlas_drawer_clear()
	case Atlas_Drawer_Skill_Adopt, Atlas_Drawer_Skills_Adopt_All:
		if !keep_skill do atlas_drawer_clear()
	case Atlas_Drawer_Skill_Remove, Atlas_Drawer_Subprof_Reset:
		atlas_drawer_clear()
	case Atlas_Drawer_Adopt_Restore, Atlas_Drawer_Subprof_New, Atlas_Drawer_Subprof_Clone,
	     Atlas_Drawer_Subprof_Meta, Atlas_Drawer_Subprof_Adopt, Atlas_Drawer_Subprof_Adopt_All,
	     Atlas_Drawer_Curator_Archive, Atlas_Drawer_Ledger_Bulk_Undo:
	}
	atlas_skill_picker_clear()
	for res in ([4]Atlas_Resource{.Overview, .Instructions, .Subagents, .Skills}) do atlas_res_refresh(res)
}

atlas_open_file_path :: proc(path: string, label := "", line := 0) {
	if path == "" do return
	if settings_page_shown() {
		if s := settings_page_session(); s != 0 {
			ui_do(core.Focus_Session{session = s})
			ui_do(core.Open_File{path = path, session = s, line = line})
			return
		}
	}
	sid := state.home
	if sid == 0 {
		if !client_separate() {
			_ = core.run_command(core.Set_Home{open = true}, {kind = .UI})
			sid = state.home
		} else {
			ui_do(core.Set_Home{open = true})
		}
	}
	if settings_page_shown() && sid != 0 do ui_do(core.Focus_Session{session = sid})
	ui_do(core.Open_File{path = path, session = sid, line = line})
}

// ---- Shared formatting & UI draw helpers ----

atlas_hovered :: proc(h: Hit_Atlas) -> bool {
	return ui_hover == Hit(h)
}

atlas_join_csv :: proc(items: []string, sep := ", ", allocator := context.temp_allocator) -> string {
	if len(items) == 0 do return ""
	b := strings.builder_make(allocator)
	written := 0
	for s in items {
		if s == "" do continue
		if written > 0 do strings.write_string(&b, sep)
		written += 1
		strings.write_string(&b, s)
	}
	return strings.to_string(b)
}

atlas_rel_ts :: proc(ts: i64) -> string {
	if ts <= 0 do return ""
	now := time.now()._nsec / 1_000_000_000
	diff := now - ts
	if diff < 60 do return "now"
	if diff < 3600 do return fmt.tprintf("%dm ago", diff / 60)
	if diff < 86400 do return fmt.tprintf("%dh ago", diff / 3600)
	return fmt.tprintf("%dd ago", diff / 86400)
}

atlas_fmt_bytes :: proc(n: i64) -> string {
	if n <= 0 do return "0 B"
	if n < 1024 do return fmt.tprintf("%d B", n)
	if n < 1024 * 1024 do return fmt.tprintf("%.1f KB", f64(n) / 1024.0)
	return fmt.tprintf("%.1f MB", f64(n) / (1024.0 * 1024.0))
}

atlas_fmt_tokens :: proc(n: int) -> string {
	if n >= 1000 do return fmt.tprintf("%.1fk", f64(n) / 1000.0)
	return fmt.tprintf("%d", n)
}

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

atlas_restarting :: proc() -> bool {
	ht := core.home_tab()
	return ht != nil && (core.restart_waiting(ht.id) || core.reload_step_is(ht, true))
}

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

atlas_is_indexing :: proc() -> bool {
	return state.memory_indexing || atlas_page.overview.memory.indexing
}

atlas_scope_label :: proc(projects, harnesses, models: string, pi_only := false) -> string {
	b := strings.builder_make(context.temp_allocator)
	parts := 0
	p := strings.trim_space(projects)
	if p != "" {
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

atlas_search_matches :: proc(q: string, fields: ..string) -> bool {
	if q == "" do return true
	ql := strings.to_lower(q, context.temp_allocator)
	for f in fields {
		if f == "" do continue
		if strings.contains(strings.to_lower(f, context.temp_allocator), ql) do return true
	}
	return false
}

// Registers Hit_Atlas at layout time via ui_hit_reg (respecting any active clip scope).
atlas_pill_btn :: proc(id: clay.ElementId, label: string, hit: Hit_Atlas, active := false, warn := false, disabled := false) {
	th := theme()
	ui_hit_reg(id, hit)
	hov := !disabled && atlas_hovered(hit)
	bg: clay.Color
	fg: core.Rgba
	if disabled {
		bg = cc(mix(th.bg_panel, th.text, TINT_BUTTON * 0.5))
		fg = with_alpha(th.text_muted, DISABLED_ALPHA + 0.2)
	} else if warn {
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

atlas_pill_w :: proc(label: string) -> f32 {
	return text_w(label, FONT_UI_SMALL) + px(2 * SP_2)
}

atlas_wrap_text :: proc(text: string, w: f32, col: core.Rgba, max_lines := 4, font: u16 = FONT_UI_SMALL) {
	wrapped, _ := wrap_clip(text, max(px(40), w), max_lines, font)
	clay.TextDynamic(wrapped, txt_wrap(col, font))
}

atlas_card_cfg :: proc(pad: f32 = SP_2, gap_v: f32 = SP_1, bg: core.Rgba = {}, border_col: core.Rgba = {}) -> clay.ElementDeclaration {
	th := theme()
	return ui_card_cfg(pad = pad, gap_v = gap_v, bg = bg != {} ? bg : th.bg_elevated, border_col = border_col)
}

atlas_res_err :: proc(res: Atlas_Resource, what: string, w: f32) {
	err := atlas_page.res[res].load.err
	if err == "" do return
	ui_err_line(fmt.tprintf("Could not load %s: %s — click Refresh to retry.", what, err), w, max_lines = 2)
}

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

// ---- Dedicated Atlas right sidebar health card ----

atlas_review_provider_err :: proc() -> string {
	if !state.settings.atlas_learns || state.settings.review_model == "" do return ""
	return state.review_provider_error
}

atlas_sidebar_health_card :: proc(w: f32) {
	th := theme()
	ov := &atlas_page.overview
	inner := max(px(80), w - px(2 * SP_2))
	pending := atlas_pending_count()

	ui_hit_clip_begin(clay.ID("panels"))
	defer ui_hit_clip_end()

	limit := ov.review_budget.daily_limit > 0 ? ov.review_budget.daily_limit : 50_000
	used := ov.review_budget.used_24h
	bfrac := f32(used) / f32(max(limit, 1))
	prov_err := atlas_review_provider_err()
	tripped := ov.review_circuit.tripped || ov.mod_circuit.tripped
	paused := state.settings.learning_paused || state.settings.mods_paused
	budget_high := bfrac >= 0.90
	has_exception := tripped || paused || budget_high || prov_err != ""

	border_col := (tripped || prov_err != "") ? th.error : (paused || budget_high || pending > 0 ? with_alpha(th.waiting, 0.65) : th.border)

	if clay.UI(clay.ID("atlas_health_card"))(atlas_card_cfg(SP_2, SP_1, border_col = border_col)) {
		status, scol := atlas_status_text()
		ht := core.home_tab()
		model_btn_w := atlas_pill_w("Model")
		if clay.UI(clay.ID("atlas_sb_status"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_1), 0, 0, 0}, childGap = pu(SP_1), childAlignment = {y = .Center}},
		}) {
			if ht != nil && ht.agent == .Working {
				status_mark_el({dot = .Running, progress = -1})
			} else {
				dot(scol)
			}
			mark_w := (ht != nil && ht.agent == .Working) ? px(MARK) : px(DOT)
			status_room := max(px(24), inner - px(SP_1) - mark_w - px(2 * SP_1) - model_btn_w)
			clay.TextDynamic(clip(fmt.tprintf("%s · %s", core.agent_name(), status), status_room, FONT_UI_SMALL), txt_single(th.text_secondary, FONT_UI_SMALL))
			spacer()
			atlas_pill_btn(clay.ID("atlas_model"), "Model", {what = .Model})
		}

		status_s: string
		if !state.settings.atlas_learns {
			status_s = pending > 0 ? fmt.tprintf("Learning off · %d waiting", pending) : "Learning off"
		} else if pending > 0 {
			status_s = fmt.tprintf("Learning on · %d waiting", pending)
		} else {
			status_s = "Learning on · All clear"
		}
		bid := clay.ID("atlas_sb_pending")
		ui_hit_reg(bid, Hit_Atlas{what = .Open_Inbox})
		hov := atlas_hovered({what = .Open_Inbox})
		if clay.UI(bid)({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_1), pu(SP_1), pu(2), pu(2)}, childGap = pu(SP_1), childAlignment = {y = .Center}},
			backgroundColor = hov ? cc(mix(th.bg_elevated, th.text, TINT_BUTTON)) : clay.Color{},
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		}) {
			fg := pending > 0 ? th.waiting : (state.settings.atlas_learns ? th.text_secondary : th.text_muted)
			inbox_r := pending > 0 ? text_w("Inbox ›", FONT_UI_SMALL) + px(2 * SP_1) : 0
			clay.TextDynamic(clip(status_s, max(px(24), inner - px(2 * SP_1) - inbox_r), FONT_UI_SMALL), txt_single(fg, pending > 0 ? FONT_UI_SMALL | FONT_BOLD : FONT_UI_SMALL))
			spacer()
			if pending > 0 {
				clay.Text("Inbox ›", txt_single(th.waiting, FONT_UI_SMALL))
			}
		}

		if has_exception {
			if ov.review_circuit.tripped {
				atlas_wrap_text("Learning paused: undo breaker tripped", inner, th.error, 2)
			} else if state.settings.learning_paused {
				atlas_wrap_text("Learning paused — resume in Activity & Audit", inner, th.waiting, 2)
			}
			if ov.mod_circuit.tripped {
				atlas_wrap_text("Mods paused: undo breaker tripped", inner, th.error, 2)
			} else if state.settings.mods_paused {
				atlas_wrap_text("Mods paused — resume in Activity & Audit", inner, th.waiting, 2)
			}
			if prov_err != "" {
				atlas_wrap_text(prov_err, inner, th.error, 2)
			}
			if budget_high {
				atlas_wrap_text(fmt.tprintf("Daily review budget: %s / %s", atlas_fmt_tokens(used), atlas_fmt_tokens(limit)), inner, th.waiting, 2)
			}
		}

		// Deep-link straight to Settings → Atlas & Learning
		sid := clay.ID("atlas_sb_settings")
		ui_hit_reg(sid, Hit_Atlas{what = .Open_Atlas_Settings}, tip = "Open Settings → Atlas & Learning")
		shov := atlas_hovered({what = .Open_Atlas_Settings})
		if clay.UI(sid)({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_1), pu(SP_1), pu(2), pu(2)}, childGap = pu(SP_1), childAlignment = {y = .Center}},
			backgroundColor = shov ? cc(mix(th.bg_elevated, th.text, TINT_BUTTON)) : clay.Color{},
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		}) {
			clay.TextDynamic(clip("Atlas & Learning Settings", max(px(24), inner - px(2 * SP_1) - text_w("›", FONT_UI_SMALL) - px(SP_1)), FONT_UI_SMALL), txt_single(shov ? th.text : th.text_muted, FONT_UI_SMALL))
			spacer()
			clay.Text("›", txt_single(shov ? th.text : th.text_muted, FONT_UI_SMALL))
		}
	}
}

// ---- Pane-hosted Atlas views and Chat empty state ----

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
		ui_hit_reg(start_id, Hit_Atlas{what = .Start})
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
// Applies a centered max-width (ATLAS_CONTENT_MAX_W = 960pt) and wraps all view controls in a clip scope
// so scrolled-off elements outside the scroll container never hit.
atlas_view_pane_layout :: proc(view: core.Atlas_View, avail_w: f32) {
	th := theme()
	inner_avail := max(px(120), avail_w - px(2 * SP_4))
	content_w := min(inner_avail, px(ATLAS_CONTENT_MAX_W))
	if clay.UI(clay.ID("atlas_view_pane", u32(view)))({
		layout = {sizing = {clay.SizingGrow({max = avail_w}), clay.SizingGrow()}, layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_app),
	}) {
		if view == .Memory && atlas_page.mem_mode == .Browse {
			wrap_id := clay.ID("atlas_mem_browse_wrap")
			if clay.UI(wrap_id)({
				layout = {sizing = {clay.SizingGrow({max = avail_w}), clay.SizingGrow()}, padding = clay.PaddingAll(pu(SP_4)), layoutDirection = .TopToBottom, childAlignment = {x = .Center}},
			}) {
				ui_hit_clip_begin(wrap_id)
				defer ui_hit_clip_end()
				if clay.UI(clay.ID("atlas_content_col", u32(view)))({
					layout = {sizing = {clay.SizingFixed(content_w), clay.SizingGrow()}, childGap = pu(SP_2), layoutDirection = .TopToBottom},
				}) {
					atlas_tab_memory_browse(content_w)
				}
			}
		} else {
			sid := atlas_scroll_id(view)
			if clay.UI(sid)({
				layout = {sizing = {clay.SizingGrow({max = avail_w}), clay.SizingGrow()}, padding = clay.PaddingAll(pu(SP_4)), layoutDirection = .TopToBottom, childAlignment = {x = .Center}},
				clip = {vertical = true, childOffset = clay.GetScrollOffset()},
			}) {
				ui_hit_clip_begin(sid)
				defer ui_hit_clip_end()
				if clay.UI(clay.ID("atlas_content_col", u32(view)))({
					layout = {sizing = {clay.SizingFixed(content_w), clay.SizingFit()}, childGap = pu(SP_3), layoutDirection = .TopToBottom},
				}) {
					switch view {
					case .Inbox:          atlas_tab_inbox(content_w)
					case .Memory:         atlas_tab_memory(content_w)
					case .Insights:       atlas_tab_insights(content_w)
					case .History_Safety: atlas_tab_history_safety(content_w)
					case .Skills_Rules, .Mods, .Jobs:
						atlas_tab_legacy_redirect(view, content_w)
					}
				}
			}
		}
	}
}

@(private = "file")
atlas_tab_legacy_redirect :: proc(view: core.Atlas_View, w: f32) {
	th := theme()
	msg := "This configuration surface now lives in Settings."
	btn_lbl := "Open Settings →"
	hit := Hit_Atlas{what = .Open_Atlas_Settings}
	if view == .Skills_Rules {
		msg = "Instructions, Subagents, Skills, and Policies now live in Settings."
		btn_lbl = "Open Settings → Subagents"
		hit = {what = .Open_Skills_Rules}
	} else if view == .Mods {
		msg = "Extensions & Mods configuration now lives in Settings."
		btn_lbl = "Open Settings → Extensions & Mods"
	} else if view == .Jobs {
		msg = "Scheduled Jobs live in the Left Sidebar → Jobs tab."
		btn_lbl = "Open Jobs"
	}
	if clay.UI()(atlas_card_cfg(SP_3, SP_2)) {
		clay.TextDynamic(core.atlas_view_title(view), txt_single(th.text, WEIGHT_BOLD))
		atlas_wrap_text(msg, max(px(80), w - px(2 * SP_3)), th.text_secondary, 3)
		atlas_pill_btn(clay.ID("atlas_legacy_go", u32(view)), btn_lbl, hit, active = true)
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

atlas_open_review_model_picker :: proc(anchor: [4]f32) {
	core.pi_models_refresh()
	cur := state.settings.review_model
	am := core.agent_model()
	top := make([dynamic]Picker_Option, 0, 2, context.temp_allocator)
	append(&top, Picker_Option{
		id      = "",
		label   = "Not set (reviews paused)",
		checked = cur == "",
	})
	if am != "" {
		append(&top, Picker_Option{
			id           = am,
			label        = fmt.tprintf("Atlas's model (%s)", am),
			search_extra = am,
			checked      = cur == am,
		})
	}
	am_base, _ := core.agent_model_split(am)
	bottom := [1]Picker_Option{{
		id    = "__settings_review_model__",
		label = "Custom model in Settings…",
		group = "Other",
	}}
	opts := picker_build_pi_model_options(
		top        = top[:],
		cur_model  = cur,
		bottom     = bottom[:],
		skip_a     = am,
		skip_b     = am_base,
		cur_in_top = cur == "" || cur == am,
	)
	on_pick :: proc(val: string, is_custom: bool, _: [2]f32, _: rawptr) {
		if !is_custom && val == "__settings_review_model__" {
			action_run("review_model", "Custom model in Settings…")
		} else {
			ui_do_checked(core.Set_Review_Model{model = val}, "Review model")
		}
	}
	picker_open_with({
		mode         = .Single,
		kind         = .Review_Model,
		cb           = {on_pick = on_pick},
		anchor       = anchor,
		searchable   = true,
		allow_custom = true,
		placeholder  = "Search models (provider/id)…",
		empty_text   = "No matching models",
		min_w        = 300,
		max_w        = 460,
	}, opts)
}

// ---- Top-level click, tips, and event dispatch ----

atlas_page_click :: proc(h: Hit_Atlas) {
	#partial switch h.what {
	case .Open_Inbox:
		atlas_page_open(.Inbox)
	case .Open_Skills_Rules:
		settings_page_open(.Subagents)
	case .Open_Atlas_Settings:
		settings_page_open(.Atlas)
	case .Open_Policies:
		settings_page_open(.Policies)
	case .Model:
		if ht := core.home_tab(); ht != nil do ui_do(core.Focus_Tab{ht.id})
		action_run("agent_model")
	case .Start:
		if !atlas_restarting() do ui_do(core.Start_Home{})
	case .Notes:
		action_run("setup")
	case .Ledger_Refresh:
		atlas_refresh_all(force = true)
	case .Sr_Search_Box:
		atlas_focus_set(.Sr_Search)
	case .Sr_Search_Clear:
		tf_set(&atlas_page.sr_field, "")
		if atlas_input_is(.Sr_Search) do atlas_focus_clear()
	case .Sr_Scope_Clear:
		atlas_clear_tab_scope_filter()
	case .Curator_Report_Open:
		atlas_open_file_path(atlas_page.overview.paths.curator_report_md, "curator-latest.md")
	case .Curator_Run:
		atlas_curator_run()
	case .Review_Run:
		atlas_review_run()
	case .Synthesis_Run:
		atlas_synthesis_run()
	case .Review_Model:
		atlas_open_review_model_picker(anchor_of(clay.ID("atlas_review_model"), app.pointer))
	case .Policy_Suggest:
		atlas_policy_suggest_run()
	case:
		if !atlas_inbox_click(h) &&
		   !atlas_memory_click(h) &&
		   !atlas_insights_click(h) &&
		   !atlas_history_click(h) &&
		   !atlas_mods_click(h) &&
		   !atlas_instructions_click(h) &&
		   !atlas_skills_click(h) {
			_ = atlas_subagents_click(h)
		}
	}
	app.redraw = true
}

atlas_page_tip :: proc(h: Hit_Atlas) -> (label, keys: string) {
	#partial switch h.what {
	case .Model:            return "Change the model: pi's model selector", "⌃L"
	case .Start:            return "Start Atlas", ""
	case .Open_Inbox:          return "Open Atlas Inbox (pending approvals)", ""
	case .Open_Atlas_Settings: return "Open Settings → Atlas & Learning", ""
	case .Open_Policies:       return "Open Settings → Policies (why Deckhand nudged)", ""
	case .Pause_Learning:      return (state.settings.learning_paused || atlas_page.overview.review_circuit.tripped) ? "Resume Atlas learning" : "Emergency pause all Atlas learning", ""
	case .Pause_Mods:          return (state.settings.mods_paused || atlas_page.overview.mod_circuit.tripped) ? "Resume Lua mods" : "Emergency pause all Lua mods", ""
	case .Mod_Restart_Safe:    return "Pause all mods and stop running mod hosts", ""
	case .Notes:               return "Set up Deckhand's main folder", ""
	case .Mem_Rebuild:         return atlas_mem_rebuilding() ? "Memory index rebuild is already running" : "Incremental rebuild of the Atlas memory search index", ""
	case .Mem_Rebuild_Full:    return atlas_mem_rebuilding() ? "Memory index rebuild is already running" : "Full rebuild of the Atlas memory search index from scratch", ""
	}
	return "", ""
}

atlas_page_event :: proc(e: ^sapp.Event) -> bool {
	if !atlas_session_active() do return false

	// Focused Atlas text field Enter / Escape handling
	if atlas_input_focused() && e.type == .KEY_DOWN {
		if e.key_code == .ENTER || e.key_code == .KP_ENTER {
			atlas_input_submit()
			return true
		}
		if e.key_code == .ESCAPE {
			atlas_focus_clear()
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
		if atlas_view_visible(.Memory) && atlas_page.mem_mode == .Browse && inside(clay.ID("atlas_mem_detail_scroll"), e.mouse_x, e.mouse_y) {
			chrome_scroll_event(e)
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

	// Keyboard handling ONLY when the focused pane shows an Atlas_View_Tab
	av, has_av := atlas_active_view()
	if !has_av do return false

	// Never eat keyboard/paste events when a non-Atlas widget (e.g. Files sidebar, sidebar filter) has focus.
	if state.focus_widget != "" && !strings.has_prefix(state.focus_widget, "atlas_") do return false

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

	// Escape in an Atlas view clears inline drawers/filters — does NOT leave Atlas.
	if e.type == .KEY_DOWN && e.key_code == .ESCAPE && state.focus_widget == "" && !over_overlay() {
		cleared := false
		if atlas_page.drawer != nil {
			can_clear := true
			switch _ in atlas_page.drawer {
			case Atlas_Drawer_Inst_Adopt:
				if atlas_page.inst_adopt_async.active && atlas_page.inst_adopt_op == .Confirm do can_clear = false
				else if atlas_page.inst_adopt_op == .Preview do atlas_inst_adopt_op_clear(abandon = true)
			case Atlas_Drawer_Skill_Adopt:
				if atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Single_Confirm do can_clear = false
				else if atlas_page.skill_adopt_op == .Single_Preview do atlas_skill_adopt_op_clear(abandon = true)
			case Atlas_Drawer_Skills_Adopt_All:
				if atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Bulk_Confirm do can_clear = false
				else if atlas_page.skill_adopt_op == .Bulk_Preview do atlas_skill_adopt_op_clear(abandon = true)
			case Atlas_Drawer_Adopt_Restore:
				if atlas_page.adopt_restore_async.active do can_clear = false
			case Atlas_Drawer_Skill_Remove, Atlas_Drawer_Subprof_Reset, Atlas_Drawer_Subprof_New,
			     Atlas_Drawer_Subprof_Clone, Atlas_Drawer_Subprof_Meta, Atlas_Drawer_Subprof_Adopt,
			     Atlas_Drawer_Subprof_Adopt_All, Atlas_Drawer_Curator_Archive, Atlas_Drawer_Ledger_Bulk_Undo:
			}
			if can_clear {
				atlas_drawer_clear()
				cleared = true
			}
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
