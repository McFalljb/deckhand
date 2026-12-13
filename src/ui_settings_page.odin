package main

// The Settings page (⌘,, the gear's Settings…, View › Settings, the palette):
// Unified 4-Group / 12-Page Settings IA (+ dynamic This Project section) with Global Settings
// Search across core.SETTINGS, config files, list rows, Subagents, Skills, Policies, and Mods.
//
// Modular layout:
//   - ui_settings_page.odin: shell, 4-group nav, global search, shared cards/rows, Appearance,
//     Notifications, Machines & Web Access, This Project, Hit_Spage & Hit_Spage_Ex dispatch.
//   - ui_settings_sections.odin: Sessions/Folders/Safety Prompts, Harnesses/Accounts/Overlays,
//     Atlas & Learning, Automation & Jobs.
//   - ui_settings_instructions.odin: Instructions + Propose repo AGENTS.md.
//   - ui_settings_subagents.odin: Master-Detail Subagents (all 15 YAML keys, Form/Raw/Preview).
//   - ui_settings_skills.odin: Master-Detail Skills (+ New Skill, governance, scopes, lint/verify).
//   - ui_settings_policies_mods.odin: Policies & Guardrails CRUD (and the Mods' Run check and clicks).
//   - ui_settings_mods.odin: Extensions & Mods.
//   - ui_settings_md.odin: the master-detail layout they share, sp_ex_btn; ui_project_picker.odin.

import "base:runtime"
import "core:fmt"
import "core:math"
import "core:mem/virtual"
import "core:path/filepath"
import "core:strings"
import "core:time"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

Hit_Spage :: distinct int // an item of the last layout (spage.items); SP_HIT_SEARCH: the search box

SP_HIT_SEARCH :: -2
SP_NAV_W :: 216 // the section list, at most
SP_NAV_MIN :: 112
SP_CARD_W :: 720 // form cards, at most
SP_WIDE :: 520 // narrower cards put a row's controls under its label
SP_FILES_MAX :: 60 // file hits shown in a search

// Layout-registered interactive controls on extended Settings pages (via ui_hit_reg).
Sp_Ex_Hit_Kind :: enum u8 {
	None,
	// Global search jumps to live authoring entities
	Search_Jump_Subagent,
	Search_Jump_Skill,
	Search_Jump_Native_Skill,
	Search_Jump_Policy,
	Search_Jump_Mod,
	// Navigation & deep links
	Nav_Section,
	Open_Atlas_Ops,
	// Multi-field edit inputs (Machine Add, Agy Add, etc.)
	Edit_Inline_Box,
	Edit_Machine_Target,
	Edit_Machine_Name,
	// Sessions & Safety Prompts
	Confirm_Policy_Caller,
	Confirm_Policy_Set,
	Confirm_Policy_Auto_Confirm,
	Confirm_Policy_Auto_Cancel,
	Close_Confirm_Cycle,
	// Harnesses & Accounts
	Agy_Add_Open,
	Agy_Add_Browse,
	Agy_Add_Field_Dir,
	Agy_Add_Field_Name,
	Agy_Add_Field_Project,
	Agy_Add_Field_Location,
	Agy_Add_Method,
	Agy_Add_Save,
	Agy_Add_Cancel,
	Overlay_Refresh,
	Overlay_Approve,
	Overlay_Reject,
	Overlay_Remove,
	// Atlas & Learning
	Atlas_Dial_Set,
	Atlas_Budget_Preset,
	Atlas_Budget_Edit,
	Atlas_Budget_Field,
	Atlas_Budget_Save,
	Atlas_Budget_Cancel,
	Atlas_Retention_Set,
	// Automation & Jobs
	Job_Limit_Preset,
	Job_Limit_Edit_Toggle,
	Job_Limit_Field,
	Job_Limit_Save,
	Job_Limit_Cancel,
	// Instructions + Propose repo AGENTS.md
	Inst_Propose_Preview,
	Inst_Propose_Apply,
	Inst_Propose_Cancel,
	Inst_Propose_Project_Pick,
	Inst_Repo_Open,
	// Subagents Master-Detail
	Sub_Search_Box,
	Sub_Filter,
	Sub_Select_Profile,
	Sub_Select_Native,
	Sub_View_Mode,
	Sub_Preview_Harness,
	Sub_Open_Editor,
	Sub_Model_Pick, // the header's quick model control (idx: the profile)
	Sub_Thinking_Pick, // and its thinking level
	Sub_New_Toggle,
	Sub_New_Template,
	Sub_New_Scope,
	Sub_New_Slug_Box,
	Sub_New_Confirm,
	Sub_New_Cancel,
	Sub_Clone_Toggle,
	Sub_Clone_Box,
	Sub_Clone_Confirm,
	Sub_Clone_Cancel,
	Sub_Reset_Start,
	Sub_Reset_Confirm,
	Sub_Adopt_All_Start,
	Sub_Adopt_All_Archive,
	Sub_Adopt_All_Confirm,
	Sub_Adopt_All_Cancel,
	Sub_Native_Open,
	Sub_Native_Adopt_Start,
	Sub_Native_Adopt_Archive,
	Sub_Native_Adopt_Confirm,
	Sub_Native_Adopt_Cancel,
	Sub_Select_Archived, // an archived profile's row
	Sub_Restore, // its Restore
	Sub_Purge_Start, // its Delete permanently…
	Sub_Purge_Confirm,
	// Skills Master-Detail
	Skill_Search_Box,
	Skill_Filter,
	Skill_Select_Deckhand,
	Skill_Select_Native,
	Skill_View_Mode,
	Skill_New_Toggle,
	Skill_New_Name_Box,
	Skill_New_Desc_Box,
	Skill_New_Harness_Toggle,
	Skill_New_Projects_Pick,
	Skill_New_Save,
	Skill_New_Cancel,
	Skill_Lock_Toggle,
	Skill_Pin_Click,
	Skill_Allow_Patches_Toggle,
	Skill_Harness_Toggle,
	Skill_Projects_Pick,
	Skill_Lint_Run,
	Skill_Verify_Run,
	Skill_Verify_Exec,
	Skill_Open_Editor,
	Skill_Problem_Open, // idx: atlas_page.skill_problems
	Skill_Trust_Assets,
	Skill_Graduate,
	Skill_Archive,
	Skill_Unarchive,
	Skill_Native_Open,
	Skill_Native_Adopt_Start,
	Skill_Native_Remove_Start,
	Skill_Adopt_All_Start,
	Skill_Trust_All,
	Skill_Delete_Start, // Delete… (a Deckhand skill): its confirmation; ok is Skill_Archive
	Skill_Purge_Start, // Delete permanently… (an archived skill)
	Skill_Purge,
	Skill_Native_Delete, // the native Delete…'s ok (Skill_Native_Remove_Start opens it)
	Skill_Select_Removed, // a removed skill's backup (Archived)
	Skill_Removed_Restore,
	Skill_Removed_Purge_Start,
	Skill_Removed_Purge,
	Skill_Adopt_Confirm,
	Skill_Adopt_Cancel,
	Skill_Adopt_Archive_Toggle,
	Skill_Adopt_Rename,
	Skill_Adopt_All_Confirm,
	Skill_Adopt_All_Cancel,
	Skill_Adopt_All_Archive_Toggle,
	// Policies & Guardrails
	Pol_Select,
	Pol_New_Start,
	Pol_Edit_Start,
	Pol_Cancel,
	Pol_Field_Id,
	Pol_Kind_Pick,
	Pol_Rule_Pick,
	Pol_Enabled_Toggle,
	Pol_Field_Threshold,
	Pol_Field_Max_Triggers,
	Pol_Shadow_Toggle,
	Pol_Field_Shadow_Days,
	Pol_Projects_Pick,
	Pol_Field_Projects,
	Pol_Harness_Toggle,
	Pol_Field_Models,
	Pol_Field_Why,
	Pol_Save,
	Pol_Toggle_Row,
	Pol_Undo_Row,
	Pol_Suggest_Run,
	Pol_Refresh,
	Pol_Search_Box,
	Pol_Discard, // "Discard your changes?" (a row picked while the editor has changes): its Discard
	// Extensions & Mods
	Mod_Run_Check,
	Mod_Search_Box,
	Mod_Select,
	Mod_Approve,
	Mod_Disable,
	Mod_Revert,
	Mod_Reload,
	Mod_View_Code,
	Mod_Reload_All,
	Mod_Restart_Start,
	Mod_Restart_Confirm,
	Mod_Resume,
	// the master-detail layout (ui_settings_md.odin)
	Md_Back,
	Md_Confirm_Cancel,
	// Folders (Remove missing projects), overlay confirmations, Instructions links (ui_settings_sections.odin, ui_settings_instructions.odin)
	Folders_Forget_Start,
	Folders_Forget_Confirm,
	Overlay_Confirm,
	Inst_Open_Rules,
	Inst_Open_Backups,
}

Hit_Spage_Ex :: struct {
	kind: Sp_Ex_Hit_Kind,
	idx:  int,
	idx2: int,
	uval: u64,
}

// What an item does when clicked, or chosen with Enter or Space.
Sp_Do :: enum u8 {
	Nav, // show a section
	Action, // run an action (actions.odin): the setting's own
	Grid, // a cell of the notifications grid (pop_run: as the gear's)
	Pi_Ext, // a pi extension's switch (Set_Pi_Extension)
	Row, // a Settings row's own button (settings_row_op)
	Row_Remove,
	Row_Default,
	Row_Reset,
	Row_Reveal,
	Rename, // a machine's Rename… (the page's field)
	Open, // a file: in an editor tab behind the page (settings_open_file)
	Create, // a missing file: made on this click, then opened
	Folder, // a folder: its files, in the search
	More, // a card's "All files…"
	Edit_Save,
	Edit_Cancel,
	// Direct setting toggles / buttons not backed by an actions.odin entry
	Toggle_Setting,
	Edit_Setting,
}

Sp_Item :: struct {
	do_:     Sp_Do,
	section: core.Setting_Section,
	action:  string, // .Action; .More: card key; .Toggle_Setting/.Edit_Setting: setting id
	path:    string, // a row's or a file's; .Pi_Ext: the extension
	pop:     Pop_Item, // .Grid
	tip:     string, // .Nav: its name (and note) when cut short, else "" (settings_page_tip)
}

Sp_Edit_Kind :: enum u8 {
	None,
	Add_Machine,
	Rename_Machine,
	Rename_Account,
	Web_Listen, // web access's listen address
	Review_Model, // Atlas end-of-session review runner model
	Investigator_Model, // Atlas on-demand problem investigator model
	Harness_Flags, // a harness's Default flags (target: its wire name; ui_flags.odin)
	Agent_Name, // Atlas display name (Set_Agent_Name)
	Pi_Path, // custom pi binary path for scheduled jobs (Set_Pi_Path)
	// a file row's menu (right click; settings_page_context): as the old Settings tab's name field
	New_File, // target: the folder
	New_Folder,
	Rename_File, // target: the path
}

SP_DETACHED_EDITS_MAX :: 16

Sp_Detached_Edit :: struct {
	op:           Client_Async,
	kind:         Sp_Edit_Kind,
	pending_path: string, // heap; for .New_File to open on success
	back:         bool, // machine_add_back for .Add_Machine
}

Spage :: struct {
	on:      bool, // shows while no session is (settings_page_shown)
	section: core.Setting_Section,
	search:  Text_Field,
	sel:     int, // the keyboard's item (-1: none, the field's)
	scroll:  bool, // sel moved: into view after the next layout
	top:     bool, // from the top at the next layout (opened, another section)
	query:   string, // the last layout's search (owned): a new one starts the keyboard over
	items:   [dynamic]Sp_Item, // the last layout's, in order (hits, keys)
	arena:   virtual.Arena, // their strings
	more:    map[string]bool, // the cards showing all their files (owned keys)
	// Active text input on extended authoring pages (when non-nil, overrides search/edit in settings_page_field)
	active_field:     ^Text_Field,
	active_text_id:   clay.ElementId,
	active_box_id:    clay.ElementId,
	active_field_gen: u64,
	layout_gen:       u64,
	edit:    struct {
		kind:         Sp_Edit_Kind,
		target:       string, // the row's path (owned)
		field:        Text_Field,
		name_field:   Text_Field, // optional display name (Add_Machine)
		err:          string, // why the last try failed (owned)
		op:           Client_Async, // in-flight separate-core commit
		pending_kind: Sp_Edit_Kind, // kind of in-flight commit
		pending_path: string, // heap; for .New_File to open on success
	},
	detached_edits: [dynamic]Sp_Detached_Edit, // in-flight edits detached on navigation/close so replies are never silently dropped
	open_op: Client_Async, // in-flight Show_No_Session on separate core
	file_open: Sp_File_Open, // a file opened from the page, its open in flight (settings_open_file)
	last_memory_sync_gen: u64, // tracks state.memory_sync_gen for Settings Atlas resource invalidation/refresh
	// a card shown on purpose (settings_page_open_card): scrolled into view, its border lit a while
	card:      string, // its title ("" = none; a literal)
	card_at:   time.Tick, // when it was asked for
	card_find: int, // layouts left to find it in (it may first show a frame later)
	card_moved: bool, // the page was scrolled to it: a search then starts from the top
	// layout state
	first_row: bool, // the next row is its card's first (no line above it)
	card_w:    f32, // the form cards' width
	body_w:    f32, // full available body width (for master-detail authoring pages)
}

spage: Spage

// Whether the page shows: opened, and no session on screen.
settings_page_shown :: proc() -> bool {return spage.on && core.cur_view() == nil}

// Opens the page (or moves to a section of it), with the keyboard in its search box.
settings_page_open :: proc {
	settings_page_open_here,
	settings_page_open_at,
}

settings_page_open_here :: proc() {sp_open(nil)}
settings_page_open_at :: proc(section: core.Setting_Section) {sp_open(section)}

SP_CARD_LIT :: 3 * time.Second // a card asked for keeps its lit border this long

// Opens the page at a section with one of its cards (its title, a literal: "Claude Code") scrolled
// into view and its border lit for SP_CARD_LIT (the Claude hooks bar's Show settings).
settings_page_open_card :: proc(section: core.Setting_Section, card: string) {
	sp_open(section)
	spage.card, spage.card_at, spage.card_find, spage.card_moved = card, time.tick_now(), 3, false
}

// Whether the card asked for is lit now.
@(private = "file")
sp_card_lit :: proc(title: string) -> bool {
	return spage.card != "" && title == spage.card && time.tick_since(spage.card_at) < SP_CARD_LIT && spage.query == ""
}

// The card asked for into view (its top under the page's top edge), once its layout is there.
@(private = "file")
sp_card_scroll :: proc() {
	if spage.card_find <= 0 do return
	sc := clay.GetScrollContainerData(clay.ID("spbody"))
	body, it := clay.GetElementData(clay.ID("spbody")), clay.GetElementData(clay.ID("sp_card_focus"))
	if !sc.found || !body.found || !it.found {
		spage.card_find -= 1
		app.redraw = true
		return
	}
	spage.card_find = 0
	b, r := body.boundingBox, it.boundingBox
	top := b.y + px(SP_4)
	if r.y != top {
		sc.scrollPosition.y += top - r.y
		if sc.scrollPosition.y > 0 do sc.scrollPosition.y = 0
		spage.card_moved = true
		app.redraw = true
	}
}

sp_focus_field :: proc(f: ^Text_Field, text_id, box_id: clay.ElementId) {
	spage.active_field = f
	spage.active_text_id = text_id
	spage.active_box_id = box_id
	spage.active_field_gen = spage.layout_gen
	spage.sel = -1
	if state.focus_widget != "settings_page" do ui_do(core.Set_Focus{"settings_page"})
	app.redraw = true
}

sp_clear_active_field :: proc() {
	spage.active_field = nil
	spage.active_text_id = {}
	spage.active_box_id = {}
}

// Returns true when spage.active_field points to a hidden/unmounted input (closed drawer,
// switched view mode, switched section, or element absent from the latest Clay layout).
sp_active_field_stale :: proc() -> bool {
	f := spage.active_field
	if f == nil do return false
	if f == &spage.edit.field || f == &spage.edit.name_field {
		if spage.edit.kind != .Add_Machine do return true
	} else if f == &sp_agy_add.dir_field || f == &sp_agy_add.name_field || f == &sp_agy_add.project_field || f == &sp_agy_add.location_field {
		if spage.section != .Agents || !sp_agy_add.open do return true
	} else if f == &sp_atlas_budget.field {
		if spage.section != .Atlas || !sp_atlas_budget.editing do return true
	} else if f == &sp_job_limit_edit.field {
		if spage.section != .Jobs || !sp_job_limit_edit.open do return true
	} else if f == &sp_sub.search_field {
		if spage.section != .Subagents do return true
	} else if f == &sp_sub.new_slug_field {
		if spage.section != .Subagents || !sp_sub.new_open do return true
	} else if f == &sp_sub.clone_field {
		if spage.section != .Subagents || !sp_sub.clone_open do return true
	} else if f == &sp_skill.search_field {
		if spage.section != .Skills do return true
	} else if f == &sp_skill.new_name_field || f == &sp_skill.new_desc_field {
		if spage.section != .Skills || !sp_skill.new_open do return true
	} else if f == &sp_pol.id_field || f == &sp_pol.threshold_field || f == &sp_pol.max_trig_field || f == &sp_pol.shadow_days_field || f == &sp_pol.projects_field || f == &sp_pol.models_field || f == &sp_pol.why_field {
		if spage.section != .Policies || !sp_pol.editing do return true
		if f == &sp_pol.id_field && !sp_pol.is_new do return true
		if f == &sp_pol.shadow_days_field && !sp_pol.shadow_mode do return true
	}
	// If at least one layout frame has run since sp_focus_field, also verify the box was actually laid out.
	if spage.layout_gen > spage.active_field_gen && spage.active_box_id.id != 0 && !clay.GetElementData(spage.active_box_id).found {
		return true
	}
	return false
}

sp_field_focused :: proc(f: ^Text_Field) -> bool {
	return state.focus_widget == "settings_page" && spage.active_field == f
}

SP_SYNC_GEN_RESOURCES :: bit_set[Atlas_Resource]{.Overview, .Instructions, .Subagents, .Skills, .Adoptions, .Policies, .Ledger, .Mods}
SP_SEARCH_RESOURCES :: bit_set[Atlas_Resource]{.Subagents, .Skills, .Policies, .Mods}

@(private = "file")
sp_search_active :: proc() -> bool {
	return spage.query != "" || strings.trim_space(tf_text(&spage.search)) != ""
}

@(private = "file")
sp_clear_search :: proc() {
	tf_set(&spage.search, "")
	sp_sections_set_str(&spage.query, "")
}

@(private = "file")
sp_section_atlas_resources :: proc(sec: core.Setting_Section) -> bit_set[Atlas_Resource] {
	#partial switch sec {
	case .Instructions: return {.Instructions}
	case .Subagents:    return {.Subagents, .Skills}
	case .Skills:       return {.Skills, .Adoptions}
	case .Atlas:        return {.Overview}
	case .Policies:     return {.Policies, .Ledger}
	case .Mods:         return {.Mods, .Overview}
	}
	return {}
}

@(private = "file")
sp_visible_atlas_resources :: proc(sec: core.Setting_Section) -> bit_set[Atlas_Resource] {
	res := sp_section_atlas_resources(sec)
	if sp_search_active() {
		res += SP_SEARCH_RESOURCES
	}
	return res
}

@(private = "file")
sp_load_in_flight_live :: proc(l: Atlas_Async_Load) -> bool {
	return l.async.active && l.async.req_id != "" && client.attached && client.sock != nil && rawptr(client.sock) == l.async.sock && !client.lost
}

@(private = "file")
sp_refresh_atlas_set :: proc(set: bit_set[Atlas_Resource], force := false) {
	for res in set {
		slot := &atlas_page.res[res]
		if !force && sp_load_in_flight_live(slot.load) do continue
		atlas_res_refresh(res, force)
	}
}

@(private = "file")
sp_refresh_section_resources :: proc(sec: core.Setting_Section, force := false) {
	if sec == .Agents {
		sp_overlays_refresh()
		return
	}
	sp_refresh_atlas_set(sp_section_atlas_resources(sec), force)
}

@(private = "file")
sp_refresh_open_resources :: proc(sec: core.Setting_Section, force := false) {
	if sec == .Agents {
		sp_overlays_refresh()
	}
	sp_refresh_atlas_set(sp_visible_atlas_resources(sec), force)
}

// Invalidates loaded/in-flight Settings Atlas resources (preserving rendered data) so reopening,
// switching sections, or Global Settings Search re-fetches fresh data from Core.
settings_invalidate_atlas_resources :: proc() {
	atlas_res_invalidate(SP_SYNC_GEN_RESOURCES, refresh = false)
}

// Reacts to state.memory_sync_gen advances: refreshes currently visible Settings Atlas resources
// in place (keeping existing rendered data visible) and invalidates hidden loaded resources
// without dispatching background RPCs while Settings is closed.
settings_sync_memory_gen :: proc() {
	if state.memory_sync_gen == spage.last_memory_sync_gen do return
	spage.last_memory_sync_gen = state.memory_sync_gen
	vis: bit_set[Atlas_Resource]
	if settings_page_shown() {
		vis = sp_visible_atlas_resources(spage.section)
	}
	if vis != {} {
		atlas_res_invalidate(vis, refresh = true)
	}
	if hidden := SP_SYNC_GEN_RESOURCES - vis; hidden != {} {
		atlas_res_invalidate(hidden, refresh = false)
	}
}

@(private = "file")
sp_sync_gen_for_open :: proc(sec: core.Setting_Section) {
	if state.memory_sync_gen == spage.last_memory_sync_gen do return
	spage.last_memory_sync_gen = state.memory_sync_gen
	vis := settings_page_shown() ? sp_visible_atlas_resources(sec) : sp_section_atlas_resources(sec)
	for res in vis {
		atlas_load_mark_mutated(&atlas_page.res[res].load)
	}
	if hidden := SP_SYNC_GEN_RESOURCES - vis; hidden != {} {
		atlas_res_invalidate(hidden, refresh = false)
	}
}

@(private = "file")
sp_open :: proc(section: Maybe(core.Setting_Section)) {
	if !settings_page_shown() {
		atlas_clear_tab_scope_filter() // only "Atlas: what's applied to this tab" sets it, after opening
		opened_now := false
		if core.cur_view() != nil {
			r, ready, err := client_async_start(&spage.open_op, core.Show_No_Session{})
			if err != "" {
				toast_show(err, true)
				app.redraw = true
				return
			}
			if ready {
				if !r.ok {
					toast_show(r.error != "" ? r.error : "Could not open Settings", true)
					app.redraw = true
					return
				}
				opened_now = true
			}
		} else {
			client_async_drop(&spage.open_op)
			opened_now = true
		}
		ui_hover = nil
		deck.on = false
		usage_page_off()
		project_search_off()
		spage.sel = -1 // the page as it was left: its section, selection and scroll (spbody's and the panes': chrome_scroll.odin)
		sp_clear_active_field()
		if opened_now do spage.on = true
	}
	peek_close()
	spage.card, spage.card_find, spage.card_moved = "", 0, false
	if sec, ok := section.?; ok && sec != spage.section {
		spage.section = sec
		spage.top = true
		sp_clear_active_field()
		sp_clear_search()
	}
	if spage.on {
		sp_sync_gen_for_open(spage.section)
		sp_refresh_open_resources(spage.section)
		if state.focus_widget != "settings_page" do ui_do(core.Set_Focus{"settings_page"})
	}
	app.redraw = true
}

// The palette's "Refresh settings files" (actions.odin): the page, after its prepare.
settings_page_open_default :: proc() {
	settings_page_open()
}

// Off without going anywhere (the Deck view opening in its place).
settings_page_off :: proc() {
	spage.on = false
	if atlas_page.tab_scope_filter.active do atlas_clear_tab_scope_filter()
	client_async_drop(&spage.open_op)
	sp_clear_active_field()
	sp_edit_end()
}

// Esc, ⌘, again: back to the session it was opened from, if it is still open; else the empty centre.
settings_page_close :: proc() {
	back := deck_under()
	settings_page_off()
	if state.focus_widget == "settings_page" do ui_do(core.Set_Focus{""})
	if back != 0 do ui_do(core.Focus_Session{session = back})
	app.redraw = true
}

// Each layout, first: a session shown (by any way) ends it; the keyboard leaves its field when it
// does not show.
settings_page_sync :: proc() {
	if spage.on && core.cur_view() != nil do settings_page_off()
	core.settings_watch = settings_page_shown()
	if !settings_page_shown() && !spage.open_op.active && state.focus_widget == "settings_page" && client.focus_wait == "" do ui_do(core.Set_Focus{""})
	settings_sync_memory_gen()
}

// The focused field (ui.odin focused_field): active authoring field, else add/rename edit field, else search.
settings_page_field :: proc() -> (f: ^Text_Field, text_id, box_id: clay.ElementId) {
	if sp_active_field_stale() do sp_clear_active_field()
	if spage.active_field != nil do return spage.active_field, spage.active_text_id, spage.active_box_id
	if spage.edit.kind != .None do return &spage.edit.field, clay.ID("sp_edit_text"), clay.ID("sp_edit_box")
	return &spage.search, clay.ID("sp_search_text"), clay.ID("sp_search_box")
}

// ---- the add and rename fields ----

sp_edit_begin :: proc(kind: Sp_Edit_Kind, target, text: string) {
	sp_edit_end()
	sp_clear_active_field()
	spage.edit.kind = kind
	spage.edit.target = strings.clone(target)
	tf_set(&spage.edit.field, text)
	tf_select_all(&spage.edit.field)
	tf_set(&spage.edit.name_field, "")
	spage.sel = -1
	if state.focus_widget != "settings_page" do ui_do(core.Set_Focus{"settings_page"})
	app.redraw = true
}

@(private = "file")
sp_edit_done_toast :: proc(kind: Sp_Edit_Kind) -> string {
	switch kind {
	case .Add_Machine:        return "Machine added"
	case .Rename_Machine:     return "Machine renamed"
	case .Rename_Account:     return "Account renamed"
	case .Web_Listen:         return "Listen address updated"
	case .Review_Model:       return "Review model updated"
	case .Investigator_Model: return "Investigator model updated"
	case .Harness_Flags:      return "Default flags updated"
	case .Agent_Name:         return "Atlas name updated"
	case .Pi_Path:            return "pi path updated"
	case .New_File:           return "File created"
	case .New_Folder:         return "Folder created"
	case .Rename_File:        return "Renamed"
	case .None:
	}
	return "Saved"
}

@(private = "file")
sp_detached_free :: proc(d: ^Sp_Detached_Edit, abandon := true) {
	client_async_drop(&d.op, abandon = abandon)
	delete(d.pending_path, runtime.heap_allocator())
	d.pending_path = ""
	d.kind = .None
	d.back = false
}

sp_edit_end :: proc() {
	if spage.active_field == &spage.edit.field || spage.active_field == &spage.edit.name_field {
		sp_clear_active_field()
	}
	if spage.edit.op.active {
		if len(spage.detached_edits) >= SP_DETACHED_EDITS_MAX {
			sp_detached_free(&spage.detached_edits[0], abandon = true)
			ordered_remove(&spage.detached_edits, 0)
		}
		back := machine_add_back && spage.edit.pending_kind == .Add_Machine
		if back do machine_add_back = false
		append(&spage.detached_edits, Sp_Detached_Edit{
			op           = spage.edit.op,
			kind         = spage.edit.pending_kind,
			pending_path = spage.edit.pending_path,
			back         = back,
		})
		spage.edit.op = {}
		spage.edit.pending_path = ""
		spage.edit.pending_kind = .None
	} else {
		client_async_drop(&spage.edit.op)
		delete(spage.edit.pending_path, runtime.heap_allocator())
		spage.edit.pending_path = ""
		spage.edit.pending_kind = .None
	}
	spage.edit.kind = .None
	delete(spage.edit.target)
	delete(spage.edit.err)
	spage.edit.target, spage.edit.err = "", ""
	app.redraw = true
}

@(private = "file")
sp_edit_set_err :: proc(msg: string) {
	delete(spage.edit.err)
	spage.edit.err = msg != "" ? strings.clone(msg) : ""
	app.redraw = true
}

@(private = "file")
sp_edit_apply :: proc(kind: Sp_Edit_Kind, r: core.Result, new_file_path: string) {
	if r.pending || r.error == "needs_confirmation" || r.error == core.CLAUDE_MISSING {
		sp_edit_end()
		return
	}
	if !r.ok {
		sp_edit_set_err(r.error != "" ? r.error : "Action failed")
		return
	}
	if kind == .New_File && new_file_path != "" {
		path_t := strings.clone(new_file_path, context.temp_allocator)
		sp_edit_end()
		settings_open_file(path_t)
		return
	}
	back := machine_add_back && kind == .Add_Machine
	machine_add_back = false
	sp_edit_end()
	if back do settings_page_close()
}

sp_edit_commit :: proc() {
	if spage.edit.kind == .None do return
	if spage.edit.op.active do return
	name := strings.trim_space(tf_text(&spage.edit.field))
	cmd: core.Command
	has_cmd := false
	new_file_path := ""
	switch spage.edit.kind {
	case .None:
		return
	case .Add_Machine:
		m_name := strings.trim_space(tf_text(&spage.edit.name_field))
		cmd, has_cmd = core.Machine_Add{name = m_name, target = name}, true
	case .Rename_Machine:
		if name != "" {
			if no, ok := core.machine_row_no(spage.edit.target); ok {
				cmd, has_cmd = core.Machine_Rename{no = no, name = name}, true
			}
		}
	case .Web_Listen:
		cmd, has_cmd = core.Set_Web_Listen{address = name}, true
	case .Review_Model:
		cmd, has_cmd = core.Set_Review_Model{model = name}, true
	case .Investigator_Model:
		cmd, has_cmd = core.Set_Investigator_Model{model = name}, true
	case .Harness_Flags:
		if h, ok := flags_edit_harness(spage.edit.target); ok {
			cmd, has_cmd = core.Set_Harness_Flags{harness = h, flags = name}, true
		}
	case .Agent_Name:
		cmd, has_cmd = core.Set_Agent_Name{name = name}, true
	case .Pi_Path:
		cmd, has_cmd = core.Set_Pi_Path{path = name}, true
	case .Rename_Account:
		if name != "" {
			if strings.has_prefix(spage.edit.target, core.AGY_ACCOUNT_ROW) {
				cmd, has_cmd = core.Rename_Antigravity_Account{account = spage.edit.target[len(core.AGY_ACCOUNT_ROW):], label = name}, true
			} else if strings.has_prefix(spage.edit.target, core.CODEX_ACCOUNT_ROW) {
				cmd, has_cmd = core.Rename_Claude_Account{account = spage.edit.target[len(core.CODEX_ACCOUNT_ROW):], label = name, harness = .Codex}, true
			} else {
				cmd, has_cmd = core.Rename_Claude_Account{account = spage.edit.target[len(core.CLAUDE_ACCOUNT_ROW):], label = name, harness = .Claude}, true
			}
		}
	case .New_File, .New_Folder, .Rename_File:
		if err := files_name_error(name); err != "" {
			sp_edit_set_err(err)
			return
		}
		if spage.edit.kind == .Rename_File && name == filepath.base(spage.edit.target) do break
		dir := spage.edit.kind == .Rename_File ? filepath.dir(spage.edit.target) : spage.edit.target
		path := strings.concatenate({dir, "/", name}, context.temp_allocator)
		#partial switch spage.edit.kind {
		case .New_File:
			cmd, has_cmd = core.Create_File{path = path}, true
			new_file_path = path
		case .New_Folder:
			cmd, has_cmd = core.Create_Dir{path = path}, true
		case .Rename_File:
			cmd, has_cmd = core.Rename_Path{from = spage.edit.target, to = path}, true
		}
	}
	if !has_cmd {
		sp_edit_apply(spage.edit.kind, {ok = true}, "")
		return
	}
	sp_edit_set_err("")
	confirm_bar_note_local_dispatch()
	r, ready, err := client_async_start(&spage.edit.op, cmd)
	if err != "" {
		sp_edit_set_err(err)
		return
	}
	if ready {
		sp_edit_apply(spage.edit.kind, r, new_file_path)
		return
	}
	spage.edit.pending_kind = spage.edit.kind
	heap := runtime.heap_allocator()
	delete(spage.edit.pending_path, heap)
	spage.edit.pending_path = new_file_path != "" ? strings.clone(new_file_path, heap) : ""
	app.redraw = true
}

// Polls in-flight separate-core Settings page requests AND shared Atlas resources while Settings is open.
settings_page_tick :: proc(timeout := CLIENT_ASYNC_DEFAULT_TIMEOUT) -> bool {
	changed := sp_file_open_tick(timeout)
	if status, r := client_async_poll(&spage.open_op, timeout); status != .Idle && status != .Pending {
		changed = true
		#partial switch status {
		case .Done:
			if r.ok {
				if core.cur_view() == nil {
					spage.on = true
					sp_sync_gen_for_open(spage.section)
					sp_refresh_open_resources(spage.section)
					if state.focus_widget != "settings_page" do ui_do(core.Set_Focus{"settings_page"})
				}
			} else {
				toast_show(r.error != "" ? r.error : "Could not open Settings", true)
			}
		case .Lost:
			toast_show(LOST_NOTE, true)
		case .Timed_Out:
			toast_show("Timed out waiting for Deckhand's background core", true)
		}
		// it did not open: no "Applied to" filter is left behind (atlas_open_applied_to_tab)
		if !(status == .Done && r.ok) && atlas_page.tab_scope_filter.active do atlas_clear_tab_scope_filter()
	}
	if status, r := client_async_poll(&spage.edit.op, timeout); status != .Idle && status != .Pending {
		changed = true
		heap := runtime.heap_allocator()
		kind := spage.edit.pending_kind
		path_t := spage.edit.pending_path != "" ? strings.clone(spage.edit.pending_path, context.temp_allocator) : ""
		delete(spage.edit.pending_path, heap)
		spage.edit.pending_path = ""
		spage.edit.pending_kind = .None
		#partial switch status {
		case .Done:
			sp_edit_apply(kind, r, path_t)
		case .Lost:
			sp_edit_set_err(LOST_NOTE)
			toast_show(LOST_NOTE, true)
		case .Timed_Out:
			msg := "Timed out waiting for Deckhand's background core"
			sp_edit_set_err(msg)
			toast_show(msg, true)
		}
	}
	for i := len(spage.detached_edits) - 1; i >= 0; i -= 1 {
		status, r := client_async_poll(&spage.detached_edits[i].op, timeout)
		if status == .Idle || status == .Pending do continue
		changed = true
		kind := spage.detached_edits[i].kind
		back := spage.detached_edits[i].back
		path_t := spage.detached_edits[i].pending_path != "" ? strings.clone(spage.detached_edits[i].pending_path, context.temp_allocator) : ""
		sp_detached_free(&spage.detached_edits[i], abandon = false)
		ordered_remove(&spage.detached_edits, i)
		#partial switch status {
		case .Done:
			if r.pending || r.error == "needs_confirmation" || r.error == core.CLAUDE_MISSING {
				// handled by confirm bar / missing-agent prompt
			} else if !r.ok {
				toast_show(r.error != "" ? r.error : "Action failed", true)
			} else if kind == .New_File && path_t != "" {
				if settings_page_shown() && state.current_session == 0 {
					settings_open_file(path_t)
				} else {
					toast_show(fmt.tprintf("Created %s", filepath.base(path_t)))
				}
			} else {
				toast_show(sp_edit_done_toast(kind))
				if back && settings_page_shown() do settings_page_close()
			}
		case .Lost:
			toast_show(LOST_NOTE, true)
		case .Timed_Out:
			toast_show("Timed out waiting for Deckhand's background core", true)
		}
	}
	for kind in Atlas_Op_Kind {
		if len(atlas_page.ops) == 0 do break
		if atlas_op_is_settings(kind) && atlas_ops_poll(timeout, kind) do changed = true
	}
	// Run check is available again once Mod_Check replies, before its forced reload finishes.
	if sp_pol.mod_check_await_mods && !atlas_page.res[.Mods].load.async.active {
		sp_mod_check_finalize()
		changed = true
	}
	if settings_page_shown() && atlas_page_tick() do changed = true
	return changed
}

settings_page_async_clear :: proc(abandon := false) {
	client_async_drop(&spage.open_op, abandon = abandon)
	sp_file_open_clear(abandon = abandon)
	client_async_drop(&spage.edit.op, abandon = abandon)
	delete(spage.edit.pending_path, runtime.heap_allocator())
	spage.edit.pending_path = ""
	spage.edit.pending_kind = .None
	for &d in spage.detached_edits do sp_detached_free(&d, abandon = abandon)
	clear(&spage.detached_edits)
	atlas_ops_clear(abandon, settings_only = true)
	sp_pol.mod_check_await_mods = false
	sp_mod_check_clear_oob_ids()
}

// ---- items ----

sp_item :: proc(it: Sp_Item) -> int {
	a := virtual.arena_allocator(&spage.arena)
	x := it
	x.action = strings.clone(it.action, a)
	x.path = strings.clone(it.path, a)
	append(&spage.items, x)
	return len(spage.items) - 1
}

sp_id :: proc(k: int) -> clay.ElementId {return clay.ID("spi", u32(k))}

sp_hovered :: proc(k: int) -> bool {return ui_hover == Hit(Hit_Spage(k))}

// The keyboard's ring: the accent around the selected control.
sp_ring :: proc(k: int) -> clay.BorderElementConfig {
	if k != spage.sel do return {}
	return {color = cc(theme().accent), width = clay.BorderOutside(pu(FOCUS_RING_W))}
}

settings_page_hit :: proc() -> Hit {
	if !settings_page_shown() do return nil
	if clay.PointerOver(clay.ID("sp_search_box")) do return Hit_Spage(SP_HIT_SEARCH)
	for _, k in spage.items do if clay.PointerOver(sp_id(k)) do return Hit_Spage(k)
	return nil
}

settings_page_click :: proc(k: int) {
	if state.focus_widget != "settings_page" do ui_do(core.Set_Focus{"settings_page"})
	spage.sel = -1
	if k == SP_HIT_SEARCH {
		sp_clear_active_field()
		sp_edit_end()
		return
	}
	sp_run(k)
}

// Central click dispatch for Hit_Spage_Ex (layout-registered controls across Settings subpages).
settings_ex_click :: proc(h: Hit_Spage_Ex) {
	if !settings_page_shown() do return
	if state.focus_widget != "settings_page" do ui_do(core.Set_Focus{"settings_page"})
	spage.sel = -1
	app.redraw = true
	#partial switch h.kind {
	case .Search_Jump_Subagent:
		sp_clear_search()
		sp_clear_active_field()
		spage.section, spage.top = .Subagents, true
		sp_md_frame_begin(.Subagents) // now: a section switch would close a question below
		sp_sub_pick(.Profile, h.idx) // narrow: the detail shows
		sp_refresh_section_resources(.Subagents)
		return
	case .Search_Jump_Skill:
		sp_clear_search()
		sp_clear_active_field()
		spage.section, spage.top = .Skills, true
		sp_md_frame_begin(.Skills) // now: a section switch would close a question below
		if h.idx >= 0 && h.idx < len(atlas_page.skills) do sp_skill_pick({.Deckhand, h.idx})
		sp_refresh_section_resources(.Skills)
		return
	case .Search_Jump_Native_Skill:
		sp_clear_search()
		sp_clear_active_field()
		spage.section, spage.top = .Skills, true
		sp_md_frame_begin(.Skills)
		if h.idx >= 0 && h.idx < len(atlas_page.native_skills) do sp_skill_pick({.Native, h.idx})
		sp_refresh_section_resources(.Skills)
		return
	case .Search_Jump_Policy:
		sp_clear_search()
		sp_clear_active_field()
		spage.section, spage.top = .Policies, true
		sp_md_frame_begin(.Policies)
		sp_pol_pick(h.idx)
		sp_refresh_section_resources(.Policies)
		return
	case .Search_Jump_Mod:
		sp_clear_search()
		sp_clear_active_field()
		spage.section, spage.top = .Mods, true
		if h.idx >= 0 && h.idx < len(atlas_page.mods) {
			sp_mods_select_idx(h.idx)
			sp_md_jump(.Mods)
		}
		sp_refresh_section_resources(.Mods)
		return
	case .Nav_Section:
		sp_edit_end()
		sp_clear_active_field()
		spage.section = core.Setting_Section(h.idx)
		spage.top = true
		sp_clear_search()
		sp_refresh_section_resources(spage.section)
		return
	case .Open_Atlas_Ops:
		settings_page_off()
		atlas_page_open(.Inbox)
		return
	case .Edit_Inline_Box:
		sp_clear_active_field()
		return
	case .Edit_Machine_Target:
		sp_focus_field(&spage.edit.field, clay.ID("sp_edit_text"), clay.ID("sp_edit_box"))
		return
	case .Edit_Machine_Name:
		sp_focus_field(&spage.edit.name_field, clay.ID("sp_mach_name_text"), clay.ID("sp_mach_name_box"))
		return
	}
	if sp_md_click(h) do return
	if sp_sections_click(h) do return
	if sp_inst_click(h) do return
	if sp_sub_click(h) do return
	if sp_skill_click(h) do return
	if sp_pol_mod_click(h) do return
}

@(private = "file")
sp_toggle_setting :: proc(id: string) {
	switch id {
	case "atlas_learns":
		ui_do_checked(core.Set_Atlas_Learns{on = !state.settings.atlas_learns}, "Atlas learns")
	case "review_enabled":
		ui_do_checked(core.Set_Review_Enabled{on = state.settings.review_disabled}, "Session reviews")
	case "prompt_recall_enabled":
		ui_do_checked(core.Set_Prompt_Recall{on = !state.settings.prompt_recall_enabled}, "Prompt recall")
	case "atlas_auto_investigate": // the switch follows the core's setting (state), never this click
		ui_do_checked(core.Set_Atlas_Auto_Investigate{on = !state.settings.atlas_auto_investigate}, "Auto-investigate")
	case "mods_enabled":
		ui_do_checked(core.Set_Mods_Enabled{on = !state.settings.mods_enabled}, "Lua mods")
	case "mod_allow_hide_rows":
		ui_do_checked(core.Set_Mod_Allow_Hide_Rows{on = !state.settings.mod_allow_hide_rows}, "Mods hide rows")
	case "jobs_paused":
		if state.settings.jobs_paused {
			ui_do_checked(core.Jobs_Resume{}, "Resume all jobs")
		} else {
			ui_do_checked(core.Jobs_Pause{}, "Pause all jobs")
		}
	}
}

@(private = "file")
sp_edit_setting :: proc(id: string, item_k := -1) {
	switch id {
	case "agent_name":
		sp_edit_begin(.Agent_Name, "", state.settings.agent_name)
	case "pi_path":
		sp_edit_begin(.Pi_Path, "", state.settings.pi_path)
	case "review_model":
		anchor := item_k >= 0 ? anchor_of(sp_id(item_k), app.pointer) : anchor_of(clay.ID("spbody"), app.pointer)
		sp_open_atlas_model_picker(true, anchor)
	case "investigator_model":
		anchor := item_k >= 0 ? anchor_of(sp_id(item_k), app.pointer) : anchor_of(clay.ID("spbody"), app.pointer)
		sp_open_atlas_model_picker(false, anchor)
	case "confirm_policy", "confirm_close":
		spage.section, spage.top = .Sessions, true
		tf_set(&spage.search, "")
	case "job_limits":
		spage.section, spage.top = .Jobs, true
		tf_set(&spage.search, "")
	case "dial_mods", "dial_atlas_memory", "dial_atlas_skills", "review_daily_token_budget", "memory_fts_retention_days":
		spage.section, spage.top = .Atlas, true
		tf_set(&spage.search, "")
		sp_refresh_section_resources(.Atlas)
	}
}

// Runs an item: what its control does.
@(private = "file")
sp_run :: proc(k: int) {
	if k < 0 || k >= len(spage.items) do return
	it := spage.items[k]
	app.redraw = true
	switch it.do_ {
	case .Nav:
		sp_edit_end()
		sp_clear_active_field()
		spage.section, spage.top = it.section, true
		tf_set(&spage.search, "")
		sp_refresh_section_resources(it.section)
	case .Action:         action_run(it.action)
	case .Grid:           pop_run(it.pop)
	case .Pi_Ext:         ui_do_checked(core.Set_Pi_Extension{name = it.path, on = !core.pi_extension_on(it.path)}, "Extension")
	case .Row:            settings_row_op(it.path, .Button)
	case .Row_Remove:     settings_row_op(it.path, .Remove)
	case .Row_Default:    settings_row_op(it.path, .Default)
	case .Row_Reset:      settings_row_op(it.path, .Reset)
	case .Row_Reveal:     settings_row_op(it.path, .Reveal)
	case .Rename:
		if no, ok := core.machine_row_no(it.path); ok do for m in state.machines do if m.no == no do sp_edit_begin(.Rename_Machine, it.path, m.name)
	case .Open:           settings_open_file(it.path)
	case .Create:         settings_open_file(it.path, create = true)
	case .Folder:
		tf_set(&spage.search, fmt.tprintf("%s/", core.fs_display(it.path)))
		tf_end(&spage.search, false)
		spage.top = true
	case .More:
		if it.action in spage.more {
			key, _ := delete_key(&spage.more, it.action)
			delete(key)
		} else do spage.more[strings.clone(it.action)] = true
	case .Edit_Save:      sp_edit_commit()
	case .Edit_Cancel:    if !spage.edit.op.active do sp_edit_end()
	case .Toggle_Setting: sp_toggle_setting(it.action)
	case .Edit_Setting:   sp_edit_setting(it.action, k)
	}
}

// ---- a file opened from the page, behind it ----

// settings_open_file's open, in flight until its reply (settings_page_tick), a separate core's late or not.
Sp_File_Open :: struct {
	op:      Client_Async,
	path:    string, // heap
	created: bool, // a missing row's Create made it first
}

// Every Open in editor and Open file of Settings and Atlas, and a file row, while the page shows:
// the file opens in an editor tab behind the page (open_file background), so the page keeps its
// section, selection and scroll; once the open's reply has the tab, a toast names the file and
// the session, with Show to go there (a new one replaces it). The session: the one the page was
// opened over (settings_page_session); with none, the core opens it in Atlas's, started quietly
// for it. An absolute path only (or ~/…): a relative one would be read from the session's folder.
// create: a missing row's file is made first.
settings_open_file :: proc(path: string, line := 0, create := false) {
	if path == "" do return
	if !strings.has_prefix(path, "/") && !strings.has_prefix(path, "~/") {
		toast_show(fmt.tprintf("Could not open %s: not a full path", path), true)
		return
	}
	sp_file_open_clear() // one at a time: a newer click wins
	if create && !core.settings_create(path, open = false) do return // why: over the tree (sf_error)
	fo := &spage.file_open
	fo.path, fo.created = strings.clone(path, runtime.heap_allocator()), create
	r, ready, err := client_async_start(&fo.op, core.Open_File{path = path, session = settings_page_session(), line = line, background = true})
	if err != "" {
		sp_file_open_reply({error = err})
		return
	}
	if ready do sp_file_open_reply(r)
}

// The open's reply: its toast, with Show; a failure says why (a file Create made: that it is there).
@(private = "file")
sp_file_open_reply :: proc(r: core.Result) {
	fo := &spage.file_open
	path := strings.clone(fo.path, context.temp_allocator)
	created := fo.created
	sp_file_open_clear(abandon = false)
	switch {
	case r.ok:
		sp_opened_toast(path, r.created_id)
	case created:
		toast_show(fmt.tprintf("Created %s, but could not open it: %s", filepath.base(path), r.error != "" ? r.error : "no session to open it in"), true)
	case r.error == core.ATLAS_NEEDS_PI: // the core said so in a toast already (home_start)
	case:
		toast_show(r.error != "" ? r.error : fmt.tprintf("Could not open %s", filepath.base(path)), true)
	}
}

@(private = "file")
sp_file_open_tick :: proc(timeout: time.Duration) -> bool {
	if spage.file_open.path == "" do return false
	status, r := client_async_poll(&spage.file_open.op, timeout)
	#partial switch status {
	case .Done:      sp_file_open_reply(r)
	case .Lost:      sp_file_open_reply({error = LOST_NOTE})
	case .Timed_Out: sp_file_open_reply({error = "Timed out waiting for Deckhand's background core"})
	case:            return false
	}
	return true
}

sp_file_open_clear :: proc(abandon := true) {
	fo := &spage.file_open
	client_async_drop(&fo.op, abandon = abandon)
	delete(fo.path, runtime.heap_allocator())
	fo^ = {}
}

// "Opened SKILL.md in Atlas", Show: the tab (its session made current, which ends the page).
@(private = "file")
sp_opened_toast :: proc(path: string, tab: u64) {
	in_s, _, _ := find_tab(tab) // the session it opened in: the page's, Atlas's, or a Files session
	name := "its session"
	if in_s != nil do name = in_s.home ? core.agent_name() : core.open_session_title(in_s)
	text := fmt.tprintf("Opened %s in %s", filepath.base(path), name)
	if tab == 0 {
		toast_show(text)
		return
	}
	toast_show_action(text, "Show", proc(tab: u64) {ui_do(core.Focus_Tab{tab_id = tab})}, tab)
}

// ---- keys ----

settings_page_key :: proc(e: ^sapp.Event) -> bool {
	if !settings_page_shown() do return false
	if sp_active_field_stale() do sp_clear_active_field()
	shift := e.modifiers & sapp.MODIFIER_SHIFT != 0
	editing := (spage.edit.kind != .None || spage.active_field != nil) && state.focus_widget == "settings_page"
	#partial switch e.key_code {
	case .ESCAPE:
		// a field, then (the section showing) its confirmation, drawer, narrow detail, then the search, then back
		switch {
		case spage.active_field != nil:
			sp_clear_active_field()
		case spage.query == "" && sp_md_escape(spage.section):
		case spage.edit.kind != .None:
			if !spage.edit.op.active do sp_edit_end()
		case tf_text(&spage.search) != "":
			tf_set(&spage.search, "")
			spage.sel, spage.top = -1, true
		case: settings_page_close()
		}
	case .TAB:
		if spage.active_field != nil {
			sp_clear_active_field()
		}
		sp_step(shift ? -1 : 1)
	case .DOWN:
		if (!editing || sp_md_filter_has_keys()) && sp_md_step(1) {
		} else if editing {
			return false
		} else {
			sp_step(1)
		}
	case .UP:
		if (!editing || sp_md_filter_has_keys()) && sp_md_step(-1) {
		} else if editing {
			return false
		} else {
			sp_step(-1)
		}
	case .LEFT, .RIGHT:
		if spage.sel < 0 do return false
		sp_step(e.key_code == .LEFT ? -1 : 1)
	case .ENTER, .KP_ENTER:
		if spage.active_field != nil {
			if spage.edit.kind == .Add_Machine && (spage.active_field == &spage.edit.field || spage.active_field == &spage.edit.name_field) {
				sp_edit_commit()
			} else if !sp_active_field_enter() {
				sp_clear_active_field()
			}
		} else if editing && spage.sel < 0 do sp_edit_commit()
		else if spage.sel >= 0 do sp_run(spage.sel)
	case .SPACE:
		if spage.sel < 0 do return false
		sp_run(spage.sel)
	case:
		return false
	}
	app.key_taken = true
	app.redraw = true
	return true
}

@(private = "file")
sp_active_field_enter :: proc() -> bool {
	if sp_sections_enter() do return true
	if sp_sub_enter() do return true
	if sp_skill_enter() do return true
	if sp_pol_enter() do return true
	return false
}

@(private = "file")
sp_step :: proc(d: int) {
	n := len(spage.items)
	if n == 0 do return
	if spage.sel < 0 do spage.sel = d > 0 ? 0 : n - 1
	else do spage.sel = (spage.sel + d + n) % n
	spage.scroll = true
}

settings_page_event :: proc(e: ^sapp.Event) -> bool {
	if !settings_page_shown() do return false
	#partial switch e.type {
	case .KEY_DOWN:
		if state.focus_widget != "" do return false
		mods := e.modifiers & (sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL | sapp.MODIFIER_ALT | sapp.MODIFIER_SHIFT)
		if e.key_code == .F && mods == sapp.MODIFIER_SUPER && spage.query == "" && sp_md_focus_filter() { // ⌘F: the list's filter
			app.key_taken, app.redraw = true, true
			return true
		}
		if e.modifiers & (sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL | sapp.MODIFIER_ALT) != 0 do return false
		return settings_page_key(e)
	case .CHAR:
		if state.focus_widget != "" || app.key_taken do return false
		if e.char_code >= 0x20 && e.char_code != 0x7f {
			if r, ok := utf16_unit(&app_surrogate, e.char_code); ok {
				tf_insert(&spage.search, utf8_string(r))
				ui_do(core.Set_Focus{"settings_page"})
				app.redraw = true
			}
			return true
		}
	case .MOUSE_SCROLL:
		if !inside(clay.ID("spage"), e.mouse_x, e.mouse_y) do return false
		chrome_scroll_event(e)
		app.redraw = true
		return true
	}
	return false
}

// ---- layout ----

@(private = "file")
sp_nav_note :: proc(sec: core.Setting_Section, rows: []core.Settings_File_Row) -> string {
	n := 0
	#partial switch sec {
	case .Agents:
		for r in rows do if r.group == "agents" && r.button == "Update…" do n += 1
		if n > 0 do return n == 1 ? "1 update" : fmt.tprintf("%d updates", n)
	case .Machines:
		for r in rows do if strings.has_prefix(r.path, core.MACHINE_ROW) {
			switch r.button {
			case "Log in…", "Try again", "Retry", "Keep running…", "Install…", "Update": n += 1
			}
		}
		if n > 0 do return fmt.tprintf("%d %s you", n, n == 1 ? "needs" : "need")
	case .Jobs:
		if state.settings.jobs_paused do return "Paused"
	}
	return ""
}

SP_SECTION_WHY := [core.Setting_Section]string {
	.Appearance    = "How Deckhand looks, plus updates, setup and shortcuts.",
	.Sessions      = "How sessions start and close, where folders live, and when Deckhand asks before acting.",
	.Notifications = "What reaches you from sessions you are not looking at.",
	.Agents        = "The coding agents on this Mac, their accounts and the flags new tabs start with.",
	.Instructions  = "What every agent is told, for all projects and per harness.",
	.Subagents     = "The helper agents your harnesses hand work to, and what each one may do.",
	.Skills        = "Know-how your agents load when a task calls for it, and where each skill applies.",
	.Atlas         = "How Atlas learns from your sessions, which models it uses and what it may spend.",
	.Policies      = "Rules that step in when an agent loops or runs a risky command.",
	.Jobs          = "When scheduled jobs run, and the limits that stop a runaway one.",
	.Mods          = "Lua mods that extend Deckhand, and what each one may do.",
	.Machines      = "Other Macs this window reaches over SSH, and browsers paired with this one.",
	.Project       = "This project's own files. Deckhand opens them for you to edit, and makes a missing one only when you click Create.",
}

Sp_Rows :: struct {
	arena:     virtual.Arena,
	rows:      []core.Settings_File_Row,
	project:   string,
	gen:       u64,
	state_gen: u64,
	at:        time.Tick,
	built:     bool,
	builds:    int,
}
sp_rows: Sp_Rows

sp_rows_now :: proc() -> []core.Settings_File_Row {
	if core.app_frames_called == 0 do return core.settings_file_rows()
	project := core.settings_project_cwd()
	if sp_rows.built && sp_rows.gen == core.settings_gen && sp_rows.state_gen == client.state_gen && sp_rows.project == project && time.tick_since(sp_rows.at) < core.EDITOR_POLL {
		return sp_rows.rows
	}
	virtual.arena_destroy(&sp_rows.arena)
	_ = virtual.arena_init_growing(&sp_rows.arena)
	a := virtual.arena_allocator(&sp_rows.arena)
	{
		context.temp_allocator = a
		sp_rows.rows = core.settings_file_rows()
	}
	sp_rows.project = strings.clone(project, a)
	sp_rows.gen, sp_rows.state_gen, sp_rows.at, sp_rows.built = core.settings_gen, client.state_gen, time.tick_now(), true
	sp_rows.builds += 1
	return sp_rows.rows
}

// The sections laid out at the body's width (capped at SP_MD_MAX_W), not the cards'.
@(private = "file")
sp_section_wide :: proc(sec: core.Setting_Section) -> bool {
	return sec == .Subagents || sec == .Skills || sec == .Policies || sec == .Mods || sp_section_is_master_detail(sec)
}

settings_page_layout :: proc() {
	th := theme()
	spage.layout_gen += 1
	virtual.arena_destroy(&spage.arena)
	_ = virtual.arena_init_growing(&spage.arena)
	if spage.items.allocator.procedure == nil do spage.items.allocator = runtime.heap_allocator()
	clear(&spage.items)
	sp_md_frame_begin(spage.section)
	sp_scroll_to()
	if spage.top {
		spage.top = false
		if sc := clay.GetScrollContainerData(clay.ID("spbody")); sc.found do sc.scrollPosition^ = {}
	}
	sp_card_scroll()
	query := strings.trim_space(tf_text(&spage.search))
	if query != spage.query {
		sp_sections_set_str(&spage.query, query)
		spage.sel = -1
		if spage.card_moved {
			spage.card, spage.card_find, spage.card_moved = "", 0, false
			spage.top = true
			app.redraw = true
		}
	}
	if query != "" {
		// Ensure live authoring entities are loaded and fresh so Global Settings Search finds them.
		for res in SP_SEARCH_RESOURCES do atlas_res_ensure(res)
	}
	rows := sp_rows_now()
	project := core.settings_project_cwd()
	if spage.section == .Project && project == "" do spage.section = .Appearance
	total := centre_width()
	nav_w := clamp(total * 0.28, px(SP_NAV_MIN), px(SP_NAV_W))
	body_pad_x := total < px(520) ? f32(SP_3) : f32(SP_6)
	avail_body := max(px(200), total - nav_w - px(2 * body_pad_x))
	spage.body_w = min(avail_body, px(SP_MD_MAX_W))
	spage.card_w = clamp(avail_body, px(200), px(SP_CARD_W))
	// a master-detail section fills the body's height, its panes scroll on their own (ui_settings_md.odin)
	// (not a scroll then: Clay shrinks the panes to fit; the next section starts at the top)
	md_body := query == "" && sp_section_is_master_detail(spage.section)
	if md_body do chrome_scroll_forget(clay.ID("spbody"))
	nav_row_h := sp_nav_row_h(project != "")

	if clay.UI(clay.ID("spage"))({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}}, backgroundColor = cc(th.bg_app)}) {
		// 4-group left nav rail (vertically scrollable so small windows never clip items)
		if clay.UI(clay.ID("spnav"))({
			layout = {sizing = {clay.SizingFixed(nav_w), clay.SizingGrow()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(2), layoutDirection = .TopToBottom},
			backgroundColor = cc(th.bg_sidebar),
			border = {color = cc(th.border), width = {right = pu(core.BORDER_W)}},
			clip = {vertical = true, childOffset = clay.GetScrollOffset()},
		}) {
			room := nav_w - px(2 * SP_2 + 2 * SP_2)
			for grp in core.Setting_Group {
				if grp != .Workspace do gap(SP_1)
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(2), pu(2)}}}) {
					gname := strings.to_upper(core.SETTING_GROUP_NAMES[grp], context.temp_allocator)
					clay.TextDynamic(clip(gname, room, FONT_UI_SMALL | WEIGHT_HEADER), txt(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
				}
				for sec in core.Setting_Section {
					if sec == .Project || core.SETTING_SECTION_GROUP[sec] != grp do continue
					sp_nav(sec, core.SETTING_SECTION_NAMES[sec], sp_nav_note(sec, rows), room, nav_row_h)
				}
			}
			if project != "" {
				gap(SP_1)
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(core.BORDER_W))}}, backgroundColor = cc(th.border)}) {}
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), 0}}}) {
					clay.TextDynamic(clip(strings.to_upper(core.SETTING_SECTION_NAMES[.Project], context.temp_allocator), room, FONT_UI_SMALL | WEIGHT_HEADER), txt(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
				}
				sp_nav(.Project, filepath.base(project), "", room, nav_row_h)
			}
		}

		// Right scrollable content column (sticky search + active section or global results)
		if clay.UI(clay.ID("spbody"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, padding = {pu(body_pad_x), pu(body_pad_x), pu(SP_4), pu(md_body ? SP_4 : SP_6)}, childGap = pu(SP_4), layoutDirection = .TopToBottom},
			clip = md_body ? {} : {vertical = true, childOffset = clay.GetScrollOffset()},
		}) {
			ui_hit_clip_begin(clay.ID("spbody"))
			defer ui_hit_clip_end()
			sp_search_box()
			if core.sf_error != "" {
				lines, _ := wrap_clip(core.sf_error, spage.card_w, 3)
				cfg := txt(th.error)
				cfg.wrapMode = .Newlines
				clay.TextDynamic(lines, cfg)
			}
			sp_file_edit()
			if query != "" do sp_results(query, rows)
			else do sp_section(spage.section, rows, project)
		}
	}
}

// The nav's rows are shorter when the window is too short for all of them (from the last layout's
// list: as tall as with full rows, so it never flips back and forth); the list still scrolls.
@(private = "file")
sp_nav_row_h :: proc(has_project: bool) -> f32 {
	full := px(POPOVER_ROW_H)
	sc := clay.GetScrollContainerData(clay.ID("spnav"))
	if !sc.found || sc.contentDimensions.height <= 0 do return full
	n := f32(len(core.Setting_Section) - (has_project ? 0 : 1))
	shown := clay.GetElementData(sp_id(0))
	cur := shown.found && shown.boundingBox.height > 0 ? shown.boundingBox.height : full
	need := sc.contentDimensions.height + n * (full - cur)
	view := sc.scrollContainerDimensions.height
	if need <= view do return full
	return max(px(SEGMENT_H), full - (need - view) / n)
}

@(private = "file")
sp_nav :: proc(sec: core.Setting_Section, label, note: string, room: f32, row_h: f32) {
	th := theme()
	k := sp_item({do_ = .Nav, section = sec})
	id := sp_id(k)
	on := sec == spage.section && spage.query == ""
	bg, em := overlay(id, on, sp_hovered(k))
	if clay.UI(id)({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(math.floor(row_h))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
		backgroundColor = bg,
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		border = sp_ring(k),
	}) {
		nw := note != "" ? min(text_w(note, FONT_UI_SMALL), room * 0.45) : 0
		shown := clip(label, room - nw - (nw > 0 ? px(SP_2) : 0))
		shown_note := note != "" ? clip(note, nw, FONT_UI_SMALL) : ""
		// cut short (clip draws an ellipsis): the tooltip names it whole
		if shown_note != note do spage.items[k].tip = fmt.aprintf("%s · %s", label, note, allocator = virtual.arena_allocator(&spage.arena))
		else if shown != label do spage.items[k].tip = strings.clone(label, virtual.arena_allocator(&spage.arena))
		clay.TextDynamic(shown, txt_single(on ? th.text : mix(th.text_secondary, th.text, em)))
		if note != "" {
			spacer()
			clay.TextDynamic(shown_note, txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
}

@(private = "file")
sp_search_box :: proc() {
	th := theme()
	focused := state.focus_widget == "settings_page" && spage.edit.kind == .None && spage.active_field == nil
	sw := sp_section_wide(spage.section) && spage.query == "" ? spage.body_w : spage.card_w
	if clay.UI(clay.ID("sp_search_box"))({
		layout = {sizing = {clay.SizingFixed(sw), clay.SizingFixed(px(FIELD_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
		backgroundColor = cc(th.bg_field),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(focused ? th.accent : th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		icon(.Search, th.text_muted, ICON_SIZE_SM)
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}, clip = {horizontal = true}}) {
			ph_room := max(px(40), sw - px(2 * SP_2 + ICON_SIZE_SM + SP_2 + 6))
			ph := text_w("Search settings, subagents, skills, policies, mods…") <= ph_room ? "Search settings, subagents, skills, policies, mods…" : clip("Search settings…", ph_room)
			field_text(clay.ID("sp_search_text"), &spage.search, ph)
		}
	}
}

// ---- sections ----

sp_heading :: proc(title, why: string, width: f32 = 0) {
	th := theme()
	w := width > 0 ? width : spage.card_w
	if clay.UI()({layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, childGap = pu(SP_1), layoutDirection = .TopToBottom}}) {
		clay.TextDynamic(clip(title, w, WEIGHT_HEADER), txt(th.text, WEIGHT_HEADER))
		if why != "" {
			lines, _ := wrap_clip(why, w, 3, FONT_UI_SMALL)
			cfg := txt(th.text_muted, FONT_UI_SMALL)
			cfg.wrapMode = .Newlines
			clay.TextDynamic(lines, cfg)
		}
	}
}

@(private = "file")
sp_section :: proc(sec: core.Setting_Section, rows: []core.Settings_File_Row, project: string) {
	title := core.SETTING_SECTION_NAMES[sec]
	if sec == .Project do title = fmt.tprintf("%s · %s", title, filepath.base(project))
	hdr_w := sp_section_wide(sec) ? spage.body_w : spage.card_w
	sp_heading(title, SP_SECTION_WHY[sec], hdr_w)
	if sp_md_demo != nil && sec == sp_md_demo_section { // a test's (settings_md_test.odin)
		sp_md_demo(spage.body_w)
		return
	}
	switch sec {
	case .Appearance:
		if sp_card("Appearance") {
			for id in ([]string{"appearance", "look", "text_size", "term_text", "reduce_motion", "dim_panes"}) do sp_setting(core.setting_by_id(id), rows)
		}
		if sp_card("Deckhand") {
			for id in ([]string{"update_checks", "setup", "shortcuts", "control_token"}) do sp_setting(core.setting_by_id(id), rows)
		}
	case .Sessions:
		sp_section_sessions(rows)
	case .Notifications:
		grid := core.setting_by_id("notify_grid")
		if sp_card(grid.label, core.setting_this_mac_only(grid) ? core.SETTING_THIS_MAC_BADGE : "") do sp_grid()
		if sp_card("") {
			sp_setting(core.setting_by_id("bell_dock"), rows)
			sp_setting(core.setting_by_id("agent_notify"), rows)
		}
	case .Agents:
		sp_section_agents(rows)
	case .Instructions:
		sp_section_instructions(spage.card_w)
	case .Subagents:
		sp_section_subagents(spage.body_w)
	case .Skills:
		sp_section_skills(spage.body_w)
	case .Atlas:
		sp_section_atlas(rows)
	case .Policies:
		sp_section_policies(spage.body_w)
	case .Jobs:
		sp_section_jobs(rows)
	case .Mods:
		sp_section_mods(spage.body_w)
	case .Machines:
		if sp_card("") {
			sp_setting(core.setting_by_id("remote_machines"), rows)
			if state.settings.remote_machines {
				sp_setting(core.setting_by_id("machines"), rows)
				sp_setting(core.setting_by_id("machine_add"), rows)
			}
		}
		if sp_card("") do sp_setting(core.setting_by_id("machines_reachable"), rows)
		if sp_card("Web access") {
			for id in ([]string{"web_access", "web_listen", "web_pair", "web_devices"}) do sp_setting(core.setting_by_id(id), rows)
		}
	case .Project:
		for card in ([]string{"pi", "Claude Code"}) {
			has := false
			for r in rows do if sec2, c, ok := core.settings_group_section(r.group); ok && sec2 == .Project && c == card do has = true
			if !has do continue
			if sp_card(card) do sp_files(rows, .Project, card, links = false)
		}
		if pd := fmt.tprintf("%s/.pi", project); core.path_kind(pd) == .Dir {
			if sp_card("") {
				k := sp_item({do_ = .Folder, path = pd})
				sp_file_row(k, ".pi/", "every file in it, in the search", false)
			}
		}
	}
}

sp_has_status :: proc(card: string, rows: []core.Settings_File_Row) -> bool {
	for r in rows do if r.group == "agents" {
		if s := core.setting_for_row(r.path); s != nil && s.card == card do return true
	}
	return false
}

sp_note :: proc(text: string, width: f32 = 0) {
	th := theme()
	w := width > 0 ? width : spage.card_w
	lines, _ := wrap_clip(text, w, 3)
	cfg := txt(th.text_muted)
	cfg.wrapMode = .Newlines
	clay.TextDynamic(lines, cfg)
}

// ---- Global Settings Search (settings + files + rows + Subagents + Skills + Policies + Mods) ----

Sp_Live_Search_Kind :: enum u8 {
	Subagent,
	Skill,
	Native_Skill,
	Policy,
	Mod,
}

Sp_Live_Hit :: struct {
	kind:    Sp_Live_Search_Kind,
	section: core.Setting_Section,
	idx:     int,
	title:   string,
	detail:  string,
	badge:   string,
}

sp_live_search_matches :: proc(query: string, allocator := context.temp_allocator) -> []Sp_Live_Hit {
	words := strings.fields(query, context.temp_allocator)
	if len(words) == 0 do return nil
	out := make([dynamic]Sp_Live_Hit, 0, 16, allocator)
	all_match :: proc(words: []string, fields: []string) -> bool {
		for w in words {
			lw := strings.to_lower(w, context.temp_allocator)
			hit := false
			for f in fields {
				if f != "" && strings.contains(strings.to_lower(f, context.temp_allocator), lw) {
					hit = true
					break
				}
			}
			if !hit do return false
		}
		return true
	}
	for p, i in atlas_page.subagent_profiles.profiles {
		if all_match(words, {p.slug, p.role, p.title, p.description, p.model, "subagent"}) {
			det := p.description != "" ? p.description : fmt.tprintf("%s · %s", p.mode, p.model != "" ? p.model : "Inherit")
			append(&out, Sp_Live_Hit{kind = .Subagent, section = .Subagents, idx = i, title = p.slug != "" ? p.slug : p.role, detail = det, badge = p.is_builtin ? "Built-in" : p.scope_kind})
		}
	}
	for sk, i in atlas_page.skills {
		if all_match(words, {sk.name, sk.description, sk.status, sk.evidence, "skill"}) {
			append(&out, Sp_Live_Hit{kind = .Skill, section = .Skills, idx = i, title = sk.name, detail = sk.description, badge = sk.status})
		}
	}
	for ns, i in atlas_page.native_skills {
		if all_match(words, {ns.name, ns.description, ns.harness, "native skill"}) {
			append(&out, Sp_Live_Hit{kind = .Native_Skill, section = .Skills, idx = i, title = ns.name, detail = ns.description, badge = fmt.tprintf("Native · %s", ns.harness)})
		}
	}
	for pol, i in atlas_page.policies {
		if all_match(words, {pol.id, pol.kind, pol.rule, pol.why, pol.scope_harnesses, "policy guardrail"}) {
			det := pol.rule != "" ? fmt.tprintf("%s · %s", pol.kind, pol.rule) : pol.kind
			if pol.why != "" do det = fmt.tprintf("%s — %s", det, pol.why)
			append(&out, Sp_Live_Hit{kind = .Policy, section = .Policies, idx = i, title = pol.id, detail = det, badge = pol.enabled ? "Enabled" : "Disabled"})
		}
	}
	for m, i in atlas_page.mods {
		if all_match(words, {m.id, m.name, m.description, m.claim, m.status, "mod extension lua"}) {
			title := m.name != "" ? m.name : m.id
			det := m.description != "" ? m.description : (m.claim != "" ? m.claim : m.id)
			append(&out, Sp_Live_Hit{kind = .Mod, section = .Mods, idx = i, title = title, detail = det, badge = m.status})
		}
	}
	return out[:]
}

@(private = "file")
sp_results :: proc(query: string, rows: []core.Settings_File_Row) {
	hits := core.settings_search(query, rows, deep = true)
	live := sp_live_search_matches(query)
	if len(hits) == 0 && len(live) == 0 {
		sp_note("No setting, subagent, skill, policy, mod or file matches. Esc clears the search.")
		return
	}
	files := 0
	for sec in core.Setting_Section {
		n := 0
		for h in hits do if h.section == sec do n += 1
		ln := 0
		for lh in live do if lh.section == sec do ln += 1
		if n == 0 && ln == 0 do continue
		sp_heading(sec == .Project ? fmt.tprintf("%s · %s", core.SETTING_SECTION_NAMES[sec], filepath.base(core.settings_project_cwd())) : core.SETTING_SECTION_NAMES[sec], "")
		if sp_card("") {
			for lh, li in live do if lh.section == sec {
				hk: Sp_Ex_Hit_Kind
				switch lh.kind {
				case .Subagent:     hk = .Search_Jump_Subagent
				case .Skill:        hk = .Search_Jump_Skill
				case .Native_Skill: hk = .Search_Jump_Native_Skill
				case .Policy:       hk = .Search_Jump_Policy
				case .Mod:          hk = .Search_Jump_Mod
				}
				if sp_row(lh.title, lh.detail, lh.badge != "" ? []string{lh.badge} : nil) {
					sp_ex_btn(clay.ID("sp_live_hit", u32(li)), "Open →", {kind = hk, idx = lh.idx})
				}
			}
			for h in hits do if h.section == sec {
				switch h.kind {
				case .Setting:
					sp_setting(h.setting, rows)
				case .Row:
					whole := false
					for x in hits do if x.kind == .Setting && x.setting == h.setting do whole = true
					if !whole do sp_list_row(h.row)
				case .File:
					files += 1
					if files <= SP_FILES_MAX do sp_file(h.row)
				}
			}
		}
	}
	if files > SP_FILES_MAX do sp_note(fmt.tprintf("%d more files: type more of the name", files - SP_FILES_MAX))
}

// ---- cards, rows, and extended controls ----

@(private = "file")
sp_close :: proc() {clay._CloseElement()}

@(private = "file")
sp_close2 :: proc() {
	clay._CloseElement()
	clay._CloseElement()
}

// A card: a titled box of rows (deferred close).
@(deferred_none = sp_close)
sp_card :: proc(title: string, badge := "", width: f32 = 0) -> bool {
	th := theme()
	w := width > 0 ? width : spage.card_w
	lit := sp_card_lit(title)
	if lit do clay._OpenElementWithId(clay.ID("sp_card_focus"))
	else do clay._OpenElement()
	if lit do app.redraw = true
	else if spage.card != "" && title == spage.card {
		spage.card = ""
		app.redraw = true
	}
	clay.ConfigureOpenElement({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_sidebar),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD + 2)),
		border = {color = cc(lit ? th.accent : th.border), width = clay.BorderOutside(pu(lit ? 2 * core.BORDER_W : core.BORDER_W))},
	})
	if title != "" {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), pu(SP_2), 0}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			bw := badge != "" ? text_w(badge, FONT_UI_SMALL) + px(2 * SP_1) + px(SP_2) : 0
			clay.TextDynamic(clip(strings.to_upper(title, context.temp_allocator), w - px(2 * SP_3) - bw, FONT_UI_SMALL | WEIGHT_HEADER), txt(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
			if badge != "" do sp_badge(badge, true)
		}
	}
	spage.first_row = true
	return true
}

sp_badge :: proc(text: string, lock: bool) {
	th := theme()
	col := lock ? th.accent : th.waiting
	if clay.UI()({
		layout = {sizing = {clay.SizingFit(), clay.SizingFit()}, padding = {pu(SP_1), pu(SP_1), pu(1), pu(1)}},
		backgroundColor = cc(mix(th.bg_sidebar, col, 0.2)),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM - 1)),
	}) {
		clay.TextDynamic(text, txt_single(col, FONT_UI_SMALL))
	}
}

sp_narrow :: proc() -> bool {return spage.card_w < px(SP_WIDE)}

@(deferred_none = sp_close2)
sp_row :: proc(label, hint: string, badges: []string = nil, mono_hint := false, dim := false, stack := false, controls_w: f32 = 0) -> bool {
	th := theme()
	room := max(spage.card_w - px(2 * SP_3), px(120))
	badge_w: f32 = 0
	for b in badges do if b != "" do badge_w += text_w(b, FONT_UI_SMALL) + px(2 * SP_1 + SP_2)
	need_right := controls_w + badge_w
	narrow := stack || sp_narrow() || (need_right > 0 && need_right > room * 0.45 - px(SP_3))
	label_room := narrow ? room : room * 0.55
	clay._OpenElement()
	clay.ConfigureOpenElement({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit({min = px(44)})}, padding = {pu(SP_3), pu(SP_3), pu(SP_2), pu(SP_2)}, childGap = pu(narrow ? SP_2 : SP_3), childAlignment = {y = .Center}, layoutDirection = narrow ? .TopToBottom : .LeftToRight},
		border = {color = cc(th.border), width = {top = spage.first_row ? 0 : pu(core.BORDER_W)}},
	})
	spage.first_row = false
	if clay.UI()({layout = {sizing = {narrow ? clay.SizingGrow() : clay.SizingFixed(label_room), clay.SizingFit()}, childGap = pu(2), layoutDirection = .TopToBottom}}) {
		lines, _ := wrap_clip(label, label_room, 2)
		cfg := txt(dim ? th.text_muted : th.text)
		cfg.wrapMode = .Newlines
		clay.TextDynamic(lines, cfg)
		if hint != "" {
			w := mono_hint ? FONT_MONO : FONT_UI_SMALL
			hl, _ := wrap_clip(hint, label_room, 2, w)
			hc := txt(th.text_muted, w)
			hc.wrapMode = .Newlines
			clay.TextDynamic(hl, hc)
		}
	}
	clay._OpenElement()
	down := narrow && controls_w > room
	clay.ConfigureOpenElement({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {x = narrow ? .Left : .Right, y = .Center}, layoutDirection = down ? .TopToBottom : .LeftToRight}})
	for b in badges do if b != "" do sp_badge(b, b == core.SETTING_THIS_MAC_BADGE)
	return true
}

sp_button :: proc(k: int, label: string, primary := false, disabled := false) {
	th := theme()
	id := sp_id(k)
	h := disabled ? f32(0) : fade(id, 0, sp_hovered(k) ? 1 : 0, DUR_HOVER)
	bg := disabled ? cc(mix(th.bg_elevated, th.text, TINT_BUTTON * 0.5)) : (primary ? cc(mix(th.accent, th.text, h * TINT_PRIMARY_HOVER)) : cc(mix(th.bg_elevated, th.text, TINT_BUTTON + h * (TINT_BUTTON_HOVER - TINT_BUTTON))))
	fg := disabled ? with_alpha(th.text_muted, DISABLED_ALPHA + 0.2) : (primary ? th.text_on_accent : th.text_secondary)
	if clay.UI(id)({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(SEGMENT_H))}, padding = {pu(SP_2 + 2), pu(SP_2 + 2), 0, 0}, childAlignment = {y = .Center}},
		backgroundColor = bg,
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = sp_ring(k),
	}) {
		clay.TextDynamic(clip(label, spage.card_w * 0.4, FONT_UI_SMALL), txt(fg, FONT_UI_SMALL))
	}
}

sp_switch :: proc(k: int, on: bool) {
	if clay.UI(sp_id(k))({layout = {padding = clay.PaddingAll(pu(2))}, cornerRadius = clay.CornerRadiusAll(px(SWITCH_H / 2 + 2)), border = sp_ring(k)}) {
		switch_control(on)
	}
}

@(private = "file")
sp_segments :: proc(s: ^core.Setting, chosen: int) {
	th := theme()
	if clay.UI()({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(SEGMENT_H))}, padding = clay.PaddingAll(pu(2)), childGap = pu(2), childAlignment = {y = .Center}},
		backgroundColor = cc(th.bg_field),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
	}) {
		for c, i in s.choices {
			k := sp_item({do_ = .Action, action = c.action})
			id := sp_id(k)
			on := i == chosen
			bg, em := overlay(id, false, sp_hovered(k))
			if on do bg = cc(mix(th.bg_elevated, th.text, TINT_SEGMENT))
			if clay.UI(id)({
				layout = {sizing = {clay.SizingFit(), clay.SizingGrow()}, padding = {pu(SEGMENT_PAD), pu(SEGMENT_PAD), 0, 0}, childAlignment = {y = .Center}},
				backgroundColor = bg,
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				border = sp_ring(k),
			}) {
				clay.TextDynamic(c.name, txt_single(on ? th.text : mix(th.text_muted, th.text_secondary, em), FONT_UI_SMALL))
			}
		}
	}
}

@(private = "file")
sp_switch_on :: proc(s: ^core.Setting) -> bool {
	if s.action != "" {
		if a := action_by_id(s.action); a != nil && a.checked != nil do return a.checked()
	}
	st := &state.settings
	switch s.id {
	case "bell_dock":               return !st.bell_dock_off
	case "agent_notify":            return !st.notify_off
	case "claude_skip_permissions": return st.claude_skip_permissions
	case "codex_full_access":       return st.codex_full_access
	case "claude_usage_statusline": return !st.claude_usage_statusline_off
	case "claude_usage_background": return !st.claude_usage_background_off
	case "machines_reachable":      return st.machines_reachable
	case "web_access":              return st.web_access
	case "atlas_learns":            return st.atlas_learns
	case "review_enabled":          return !st.review_disabled
	case "prompt_recall_enabled":   return st.prompt_recall_enabled
	case "atlas_auto_investigate":  return st.atlas_auto_investigate
	case "mods_enabled":            return st.mods_enabled
	case "mod_allow_hide_rows":     return st.mod_allow_hide_rows
	case "jobs_paused":             return st.jobs_paused
	case "update_checks":           return !core.update_view().checks_off
	}
	if s.ext != "" do return core.pi_extension_on(s.ext)
	return false
}

// A Button setting's button and live hint.
@(private = "package")
sp_button_text :: proc(s: ^core.Setting) -> (button, hint: string) {
	hint = s.hint
	switch s.id {
	case "chats_dir":          return "Change…", action_detail("chats_dir")
	case "agent_name":         return "Rename…", core.agent_name()
	case "atlas_model":        return "Change…", action_detail("agent_model")
	case "review_model":
		if state.settings.review_model == "" do return "Choose…", "Not set (reviews paused)"
		if state.review_provider_error != "" do return "Choose…", fmt.tprintf("%s — %s", state.settings.review_model, state.review_provider_error)
		return "Choose…", state.settings.review_model
	case "investigator_model": return "Choose…", state.settings.investigator_model != "" ? state.settings.investigator_model : "Not set"
	case "machine_add":        return "Add…", s.hint
	case "web_listen":         return "Change…", fmt.tprintf("%s · %s", core.web_listen_address(), s.hint)
	case "claude_default_flags":  return "Change…", flags_default_hint(.Claude)
	case "codex_default_flags":   return "Change…", flags_default_hint(.Codex)
	case "agy_default_flags":     return "Change…", flags_default_hint(.Agy)
	case "copilot_default_flags": return "Change…", flags_default_hint(.Copilot)
	case "pi_default_flags":      return "Change…", flags_default_hint(.Pi)
	case "pi_path":               return "Change…", state.settings.pi_path != "" ? state.settings.pi_path : "pi on PATH (default)"
	case "web_pair":           return "Pair…", web_pair_hint(s.hint)
	case "setup":              return "Set up…", s.hint
	case "shortcuts":          return "Show ⌘/", s.hint
	case "control_token":      return "Copy", s.hint
	case "jobs":               return "Open", s.hint
	case "refresh_shell_env":  return "Refresh", s.hint
	case "rescan":             return "Rescan", s.hint
	case "reload_all_pi":      return "Reload", s.hint
	case "restart_all_claude": return "Restart…", s.hint
	case "confirm_policy", "confirm_close", "job_limits", "dial_mods", "dial_atlas_memory", "dial_atlas_skills", "review_daily_token_budget", "memory_fts_retention_days":
		return "Configure →", s.hint
	}
	return "Open", hint
}

@(private = "file")
action_detail :: proc(id: string) -> string {
	a := action_by_id(id)
	return a != nil && a.detail != nil ? a.detail() : ""
}

sp_badges :: proc(s: ^core.Setting) -> []string {
	out := make([]string, 2, context.temp_allocator)
	out[0] = core.SETTING_APPLIES_BADGES[s.applies]
	out[1] = core.setting_this_mac_only(s) ? core.SETTING_THIS_MAC_BADGE : ""
	return out
}

sp_setting :: proc(s: ^core.Setting, rows: []core.Settings_File_Row) {
	if s == nil do return
	th := theme()
	label := strings.trim_suffix(core.setting_label(s), "…")
	switch s.kind {
	case .Switch:
		k: int
		if s.ext != "" {
			found := false
			for e in core.pi_integration_optional() do if e.name == s.ext do found = true
			if !found do return
			k = sp_item({do_ = .Pi_Ext, path = s.ext})
		} else if s.action != "" {
			k = sp_item({do_ = .Action, action = s.action})
		} else if s.row != "" {
			k = sp_item({do_ = .Row, path = s.row})
		} else {
			k = sp_item({do_ = .Toggle_Setting, action = s.id})
		}
		if sp_row(label, s.hint, sp_badges(s)) do sp_switch(k, sp_switch_on(s))
	case .Choice:
		chosen := 0
		switch s.id {
		case "appearance": chosen = int(state.settings.appearance)
		case "look":       chosen = int(state.settings.theme)
		case "text_size":
			for size, i in TEXT_SIZE_ORDER do if size == state.settings.text_size do chosen = i
		}
		hint := s.hint
		if s.id == "look" do hint = fmt.tprintf("%s · %s", s.choices[int(state.settings.theme)].name, s.hint)
		cw: f32 = 0
		if s.id == "look" {
			cw = f32(len(core.Theme_Id)) * px(SWATCH + 4 + SP_2)
		} else {
			for c in s.choices do cw += text_w(c.name, FONT_UI_SMALL) + px(2 * SEGMENT_PAD + 2)
			cw += px(6)
		}
		if sp_row(label, hint, sp_badges(s), controls_w = cw) {
			if s.id == "look" do sp_swatches(s)
			else do sp_segments(s, chosen)
		}
	case .Stepper:
		cw := text_w("−", FONT_UI_SMALL) + text_w("+", FONT_UI_SMALL) + text_w("14 pt", FONT_MONO) + px(4 * (SP_2 + 2) + 3 * SP_2)
		if state.settings.term_text_pt != 0 do cw += text_w("Actual size", FONT_UI_SMALL) + px(2 * (SP_2 + 2) + SP_2)
		if sp_row(label, s.hint, sp_badges(s), controls_w = cw) {
			sp_button(sp_item({do_ = .Action, action = "text_smaller"}), "−")
			clay.TextDynamic(fmt.tprintf("%d pt", int(term_text_pt())), txt_single(th.text_secondary, FONT_MONO))
			sp_button(sp_item({do_ = .Action, action = "text_bigger"}), "+")
			if state.settings.term_text_pt != 0 do sp_button(sp_item({do_ = .Action, action = "text_reset"}), "Actual size")
		}
	case .Grid:
		sp_grid()
	case .Button:
		if (s.id == "reload_all_pi" || s.id == "restart_all_claude") && !action_ok(s.action) do return
		if s.id == "web_pair" && !state.settings.web_access do return
		if s.id == "main_folder" {
			for r in rows do if r.path == core.FOLDER_MAIN_ROW do sp_list_row(r)
			return
		}
		if s.id == "review_model" {
			sp_atlas_model_picker_row(label, s, true)
			return
		}
		if s.id == "investigator_model" {
			sp_atlas_model_picker_row(label, s, false)
			return
		}
		btn, hint := sp_button_text(s)
		k: int
		if s.id == "machine_add" || strings.has_prefix(s.id, "web_") {
			k = sp_item({do_ = .Row, path = s.row})
		} else if s.action != "" {
			k = sp_item({do_ = .Action, action = s.action})
		} else {
			k = sp_item({do_ = .Edit_Setting, action = s.id})
		}
		cw := text_w(btn, FONT_UI_SMALL) + px(2 * (SP_2 + 2))
		if s.id == "chats_dir" && action_ok("chats_dir_default") do cw += text_w("Default", FONT_UI_SMALL) + px(2 * (SP_2 + 2) + SP_2)
		if s.id == "update_checks" do cw += text_w("Check now", FONT_UI_SMALL) + px(2 * (SP_2 + 2) + SP_2)
		hide_badges := strings.has_prefix(s.id, "web_") || strings.has_suffix(s.id, "_default_flags") || s.id == "agent_name" || s.id == "pi_path"
		if sp_row(label, hint, hide_badges ? nil : sp_badges(s), mono_hint = s.id == "chats_dir" || s.id == "pi_path", controls_w = cw) {
			sp_button(k, btn)
			if s.id == "chats_dir" && action_ok("chats_dir_default") do sp_button(sp_item({do_ = .Action, action = "chats_dir_default"}), "Default")
			if s.id == "update_checks" do sp_button(sp_item({do_ = .Action, action = "check_updates"}), "Check now")
		}
		if s.id == "machine_add" && spage.edit.kind == .Add_Machine do sp_machine_add_row()
		if s.id == "web_listen" && spage.edit.kind == .Web_Listen do sp_edit_row("Listen address", core.WEB_LISTEN_DEFAULT)
		if s.id == "agent_name" && spage.edit.kind == .Agent_Name do sp_edit_row("Atlas display name (empty = Atlas)", "Atlas")
		if s.id == "pi_path" && spage.edit.kind == .Pi_Path do sp_edit_row("pi executable path (empty = PATH)", "/opt/homebrew/bin/pi")
		if strings.has_suffix(s.id, "_default_flags") && spage.edit.kind == .Harness_Flags && strings.has_prefix(s.id, strings.concatenate({spage.edit.target, "_"}, context.temp_allocator)) do sp_edit_row("Default flags", "--model opus")
		if s.id == "web_pair" && web_pair_open() do if sp_row(fmt.tprintf("Code: %s", web_pair.code), fmt.tprintf("Open http://%s/ in the browser and type it. It works once, for 2 minutes.", web_pair_address())) {}
	case .Status:
		has := false
		for r in rows do if r.group == "agents" && core.setting_for_row(r.path) == s {
			has = true
			sp_list_row(r)
		}
		if !has do if sp_row(label, "Not checked yet") {}
	case .List:
		switch s.id {
		case "machines":
			for r in rows do if strings.has_prefix(r.path, core.MACHINE_ROW) || strings.has_prefix(r.path, core.MACHINE_CHECK_ROW) do sp_list_row(r)
		case "web_devices":
			if !state.settings.web_access do break
			n := 0
			for r in rows do if strings.has_prefix(r.path, core.WEB_DEVICE_ROW) {
				sp_list_row(r)
				n += 1
			}
			if n == 0 do if sp_row("No paired browsers", "") {}
		case "claude_accounts":
			for r in rows do if r.group == "claude-accounts" do sp_list_row(r)
		case "claude_plugins", "claude_mcp":
			used := false
			for r in rows do if r.group == "claude" || strings.has_prefix(r.group, "claude:") do used = true
			if !used do break
			n := 0
			for r in rows do if strings.has_prefix(r.path, s.row) do n += 1
			if sp_row(label, n == 0 ? fmt.tprintf("None · %s", s.hint) : s.hint) {}
			for r in rows do if strings.has_prefix(r.path, s.row) do sp_list_row(r)
		case "codex_accounts":
			for r in rows do if r.group == "codex-accounts" do sp_list_row(r)
		case "agy_accounts":
			for r in rows do if r.group == "agy-accounts" do sp_list_row(r)
			sp_agy_add_form()
		case "codex_plugins":
			used := false
			for r in rows do if r.group == "codex" || strings.has_prefix(r.group, "codex:") do used = true
			if !used do break
			n := 0
			for r in rows do if strings.has_prefix(r.path, s.row) do n += 1
			if sp_row(label, n == 0 ? fmt.tprintf("None · %s", s.hint) : s.hint) {}
			for r in rows do if strings.has_prefix(r.path, s.row) do sp_list_row(r)
		case "subfolders":
			for r in rows do if r.group == "folders" && r.path != core.FOLDER_MAIN_ROW do sp_list_row(r)
		}
	}
}

sp_list_row :: proc(r: core.Settings_File_Row) {
	if !core.settings_setting_row(r.path) {
		sp_file(r)
		return
	}
	label := strings.trim_space(r.label)
	if r.path == core.WEB_ACCESS_ROW || r.path == core.WEB_LISTEN_ROW || r.path == core.WEB_PAIR_ROW do return
	if r.path == core.MACHINE_REACH_ROW || r.path == core.CLAUDE_FLAGS_ROW || r.path == core.MACHINE_SSH_ROW || strings.has_prefix(r.path, core.PI_EXT_ROW) || r.path == core.ATLAS_MODEL_ROW {
		if s := core.setting_for_row(r.path); s != nil do sp_setting(s, nil)
		return
	}
	if r.path == core.CLAUDE_FLAGS_HEAD_ROW || r.path == core.CLAUDE_FLAGS_WARN_ROW do return
	names := make([dynamic]string, context.temp_allocator)
	if r.reveal do append(&names, "Reveal")
	if r.reset do append(&names, "Reset")
	if r.make_default do append(&names, "Make default")
	if _, ok := core.machine_row_no(r.path); ok do append(&names, "Rename…")
	if r.remove do append(&names, "Remove…")
	if r.button != "" do append(&names, r.button)
	cw: f32
	for n in names do cw += text_w(n, FONT_UI_SMALL) + px(2 * (SP_2 + 2) + SP_2)
	folder := strings.has_prefix(r.path, "deckhand:folder:")
	if sp_row(label, r.detail, mono_hint = folder, stack = len(names) >= 2, controls_w = cw) {
		if r.reveal do sp_button(sp_item({do_ = .Row_Reveal, path = r.path}), "Reveal")
		if r.reset do sp_button(sp_item({do_ = .Row_Reset, path = r.path}), "Reset")
		if r.make_default do sp_button(sp_item({do_ = .Row_Default, path = r.path}), "Make default")
		if _, ok := core.machine_row_no(r.path); ok do sp_button(sp_item({do_ = .Rename, path = r.path}), "Rename…")
		if r.remove do sp_button(sp_item({do_ = .Row_Remove, path = r.path}), "Remove…")
		if r.button != "" do sp_button(sp_item({do_ = .Row, path = r.path}), r.button, primary = r.button == "Log in…" || r.button == "Update…")
	}
	if spage.edit.kind != .None && spage.edit.target == r.path {
		sp_edit_row(spage.edit.kind == .Rename_Account ? "Rename the account" : "Rename the machine", "")
	}
}

sp_edit_row :: proc(title, placeholder: string) {
	room := max(spage.card_w - px(2 * SP_3), px(120))
	save_lbl := spage.edit.op.active ? "Saving…" : "Save"
	btns_w := text_w(save_lbl, FONT_UI_SMALL) + text_w("Cancel", FONT_UI_SMALL) + px(4 * (SP_2 + 2) + 2 * SP_2)
	field_w := clamp(room - btns_w, px(80), px(320))
	if sp_row(title, spage.edit.err, stack = true, controls_w = field_w + btns_w) {
		ebox := clay.ID("sp_edit_box")
		ui_hit_reg(ebox, Hit_Spage_Ex{kind = .Edit_Inline_Box})
		ui_text_input({
			box_id      = ebox,
			text_id     = clay.ID("sp_edit_text"),
			field       = &spage.edit.field,
			placeholder = placeholder,
			focused     = state.focus_widget == "settings_page" && spage.active_field == nil,
			width       = field_w,
			height      = FIELD_H,
			radius      = RADIUS_MD,
		})
		sp_button(sp_item({do_ = .Edit_Save}), save_lbl, primary = true, disabled = spage.edit.op.active)
		sp_button(sp_item({do_ = .Edit_Cancel}), "Cancel", disabled = spage.edit.op.active)
	}
}

// Upgraded Add Machine inline form exposing SSH target and optional Display Name.
@(private = "file")
sp_machine_add_row :: proc() {
	th := theme()
	room := max(spage.card_w - px(2 * SP_3), px(120))
	save_lbl := spage.edit.op.active ? "Adding…" : "Add machine"
	if clay.UI()({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), pu(SP_2), pu(SP_2)}, childGap = pu(SP_2), layoutDirection = .TopToBottom},
		border = {color = cc(th.border), width = {top = pu(core.BORDER_W)}},
	}) {
		clay.Text("Add a remote machine", txt_single(th.text, WEIGHT_BOLD))
		if spage.edit.err != "" do ui_err_line(spage.edit.err, room, max_lines = 2)
		fw := clamp(room, px(120), px(420))
		// Target (required)
		tbox := clay.ID("sp_edit_box")
		ui_hit_reg(tbox, Hit_Spage_Ex{kind = .Edit_Machine_Target})
		clay.Text("SSH target (required)", txt_single(th.text_muted, FONT_UI_SMALL))
		ui_text_input({
			box_id      = tbox,
			text_id     = clay.ID("sp_edit_text"),
			field       = &spage.edit.field,
			placeholder = "user@host or ~/.ssh/config host",
			focused     = state.focus_widget == "settings_page" && (spage.active_field == nil || spage.active_field == &spage.edit.field),
			width       = fw,
			height      = FIELD_H,
			radius      = RADIUS_MD,
		})
		// Display Name (optional)
		nbox := clay.ID("sp_mach_name_box")
		ui_hit_reg(nbox, Hit_Spage_Ex{kind = .Edit_Machine_Name})
		clay.Text("Display name (optional)", txt_single(th.text_muted, FONT_UI_SMALL))
		ui_text_input({
			box_id      = nbox,
			text_id     = clay.ID("sp_mach_name_text"),
			field       = &spage.edit.name_field,
			placeholder = "e.g. build-box (defaults to host)",
			focused     = sp_field_focused(&spage.edit.name_field),
			width       = fw,
			height      = FIELD_H,
			radius      = RADIUS_MD,
		})
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			sp_button(sp_item({do_ = .Edit_Save}), save_lbl, primary = true, disabled = spage.edit.op.active)
			sp_button(sp_item({do_ = .Edit_Cancel}), "Cancel", disabled = spage.edit.op.active)
		}
	}
}

@(private = "file")
sp_file_edit :: proc() {
	title: string
	#partial switch spage.edit.kind {
	case .New_File:    title = fmt.tprintf("New file in %s", core.fs_display(spage.edit.target))
	case .New_Folder:  title = fmt.tprintf("New folder in %s", core.fs_display(spage.edit.target))
	case .Rename_File: title = fmt.tprintf("Rename %s", filepath.base(spage.edit.target))
	case: return
	}
	if sp_card("") do sp_edit_row(title, "name")
}

settings_page_tip :: proc(k: int) -> string {
	if k < 0 || k >= len(spage.items) do return ""
	it := spage.items[k]
	#partial switch it.do_ {
	case .Grid: return bell_grid_tip(it.pop)
	case .Nav:  return it.tip
	}
	return ""
}

settings_page_context :: proc(k: int, at: [2]f32) {
	if k < 0 || k >= len(spage.items) do return
	it := spage.items[k]
	#partial switch it.do_ {
	case .Open, .Folder, .Create: menu_open(Menu_Files{path = it.path, page = true}, at)
	}
}

settings_page_session :: proc() -> u64 {
	if s := core.find_session(deck_under()); s != nil && s.machine == 0 && !s.home do return s.id
	return 0
}

settings_page_file_step :: proc(path: string, step: core.Files_Step) -> (copied: bool) {
	#partial switch step {
	case .New_File, .New_Folder:
		dir := core.path_kind(path) == .Dir ? path : filepath.dir(path)
		sp_edit_begin(step == .New_File ? .New_File : .New_Folder, dir, "")
	case .Rename:
		name := filepath.base(path)
		sp_edit_begin(.Rename_File, path, name)
		if dot := strings.last_index_byte(name, '.'); dot > 0 do spage.edit.field.cursor, spage.edit.field.anchor = dot, 0
	case .Copy_Path:
		if path == "" || win_os.set_clipboard == nil do return false
		win_os.set_clipboard(path)
		return true
	}
	return false
}

@(private = "file")
sp_swatches :: proc(s: ^core.Setting) {
	th := theme()
	light := core.theme_is_light()
	for look in core.Theme_Id {
		k := sp_item({do_ = .Action, action = s.choices[int(look)].action})
		lt := light ? &THEMES_LIGHT[look] : &THEMES[look]
		on := state.settings.theme == look
		ring := on ? th.accent : (sp_hovered(k) || spage.sel == k ? th.text_muted : th.border)
		if clay.UI(sp_id(k))({
			layout = {sizing = {clay.SizingFixed(px(SWATCH + 4)), clay.SizingFixed(px(SWATCH + 4))}, padding = clay.PaddingAll(pu(2)), childAlignment = {x = .Center, y = .Center}},
			backgroundColor = cc(ring),
			cornerRadius = clay.CornerRadiusAll(px(SWATCH / 2 + 2)),
			border = sp_ring(k),
		}) {
			if clay.UI()({
				layout = {sizing = {clay.SizingFixed(px(SWATCH)), clay.SizingFixed(px(SWATCH))}, childAlignment = {x = .Center, y = .Center}},
				backgroundColor = cc(lt.bg_app),
				cornerRadius = clay.CornerRadiusAll(px(SWATCH / 2)),
			}) {
				if clay.UI()({
					layout = {sizing = {clay.SizingFixed(px(SWATCH / 2 - 2)), clay.SizingFixed(px(SWATCH / 2 - 2))}},
					backgroundColor = cc(lt.accent),
					cornerRadius = clay.CornerRadiusAll(px(SWATCH / 4 - 1)),
				}) {}
			}
		}
	}
}

@(private = "file")
sp_grid :: proc() {
	th := theme()
	pad := px(2 * (SP_1 + 2))
	bw := max(px(SWITCH_W + 2 * SP_1), text_w("Bell", FONT_UI_SMALL))
	mw := text_w("macOS", FONT_UI_SMALL)
	for n in core.OS_WHEN_NAMES do mw = max(mw, text_w(n, FONT_UI_SMALL) + pad)
	sw := text_w("Sound", FONT_UI_SMALL)
	for n in core.BELL_SOUND_LABELS do sw = max(sw, text_w(n, FONT_UI_SMALL) + pad)
	grid_inner := max(spage.card_w - px(2 * SP_3), px(120))
	gaps := px(3 * SP_2)
	min_lw := min(px(72), grid_inner * 0.30)
	if bw + mw + sw + gaps + min_lw > grid_inner {
		avail_cols := max(grid_inner - gaps - min_lw - bw, px(48))
		scale := avail_cols / max(mw + sw, px(1))
		mw = max(px(24), mw * scale)
		sw = max(px(24), sw * scale)
	}
	lw := max(grid_inner - bw - mw - sw - gaps, px(24))
	line :: proc() -> clay.ElementDeclaration {
		return {layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(POPOVER_ROW_H))}, padding = {pu(SP_3), pu(SP_3), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}}}
	}
	cell :: proc(w: f32, text: string) {
		if clay.UI()({layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, childAlignment = {x = .Center}}}) {
			clay.TextDynamic(text, txt_single(theme().text_muted, FONT_UI_SMALL))
		}
	}
	if clay.UI()(line()) {
		if clay.UI()({layout = {sizing = {clay.SizingFixed(max(lw, 0)), clay.SizingFit()}}}) {}
		cell(bw, "Bell")
		cell(mw, "macOS")
		cell(sw, "Sound")
	}
	for g in BELL_GRID_ORDER {
		if clay.UI()(line()) {
			if clay.UI()({layout = {sizing = {clay.SizingFixed(max(lw, 0)), clay.SizingFit()}}}) {
				clay.TextDynamic(clip(BELL_GRID_LABELS[g], max(lw, 0)), txt(th.text))
			}
			k := sp_item({do_ = .Grid, pop = Pop_Item(int(Pop_Item.Bell_Finished) + int(g))})
			if clay.UI()({layout = {sizing = {clay.SizingFixed(bw), clay.SizingFit()}, childAlignment = {x = .Center}}}) {
				sp_switch(k, g not_in state.settings.bell_off)
			}
			w := core.bell_os_when(state.settings, g)
			sp_chip(sp_item({do_ = .Grid, pop = Pop_Item(int(Pop_Item.Os_Finished) + int(g))}), core.OS_WHEN_NAMES[w], w != .Never, mw)
			so := core.bell_sound_of(state.settings, g)
			sp_chip(sp_item({do_ = .Grid, pop = Pop_Item(int(Pop_Item.Sound_Finished) + int(g))}), core.BELL_SOUND_LABELS[so], so != .None, sw)
		}
	}
	gap(SP_2)
}

@(private = "file")
sp_chip :: proc(k: int, text: string, on: bool, w: f32) {
	th := theme()
	id := sp_id(k)
	bg, em := overlay(id, false, sp_hovered(k))
	if on do bg = cc(mix(th.bg_sidebar, th.accent, 0.22 + 0.14 * em))
	border := clay.BorderElementConfig{color = cc(on ? with_alpha(th.accent, 0.6) : th.border), width = clay.BorderOutside(pu(core.BORDER_W))}
	if k == spage.sel do border = sp_ring(k)
	if clay.UI(id)({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFixed(px(CHIP_SMALL_H))}, padding = {pu(2), pu(2), 0, 0}, childAlignment = {x = .Center, y = .Center}},
		backgroundColor = bg,
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		border = border,
		clip = {horizontal = true},
	}) {
		clay.TextDynamic(clip(text, max(w - px(4), px(12)), FONT_UI_SMALL), txt_single(on ? th.text : mix(th.text_muted, th.text_secondary, em), FONT_UI_SMALL))
	}
}

// ---- files ----

sp_files :: proc(rows: []core.Settings_File_Row, sec: core.Setting_Section, card: string, links := true) {
	th := theme()
	common, rare: [dynamic]core.Settings_File_Row
	common.allocator, rare.allocator = context.temp_allocator, context.temp_allocator
	for r in rows {
		if core.settings_setting_row(r.path) do continue
		s, c, ok := core.settings_group_section(r.group)
		if !ok || s != sec || c != card do continue
		if core.settings_file_rare(r) do append(&rare, r)
		else do append(&common, r)
	}
	if len(common) + len(rare) == 0 do return
	if links {
		if clay.UI()({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_3), pu(SP_3), pu(SP_2), pu(2)}},
			border = {color = cc(th.border), width = {top = spage.first_row ? 0 : pu(core.BORDER_W)}},
		}) {
			clay.TextDynamic("Advanced: open the file", txt_single(th.text_muted, FONT_UI_SMALL))
		}
		spage.first_row = true
	}
	for r in common do sp_file(r)
	key := fmt.tprintf("%v/%s", sec, card)
	if len(rare) > 0 {
		open := key in spage.more
		k := sp_item({do_ = .More, action = key})
		sp_file_row(k, open ? "Fewer files" : fmt.tprintf("All files… (%d more)", len(rare)), "", false, link = true)
		if open do for r in rare do sp_file(r)
	}
	gap(SP_1)
}

sp_file :: proc(r: core.Settings_File_Row) {
	if !r.exists && r.create {
		k := sp_item({do_ = .Create, path = r.path})
		sp_file_row(k, r.label, fmt.tprintf("%s · missing", r.detail), true, button = "Create")
		return
	}
	if r.kind == .Folder {
		sp_file_row(sp_item({do_ = .Folder, path = r.path}), fmt.tprintf("%s/", r.label), r.detail, false)
		return
	}
	sp_file_row(sp_item({do_ = .Open, path = r.path}), r.label, r.detail, false)
}

@(private = "file")
sp_file_row :: proc(k: int, name, detail: string, missing: bool, button := "", link := false) {
	th := theme()
	id := sp_id(k)
	bg, em := overlay(id, false, button == "" && sp_hovered(k))
	room := spage.card_w - px(2 * SP_3 + 2 * SP_2)
	bwid := button != "" ? text_w(button, FONT_UI_SMALL) + px(2 * (SP_2 + 2) + SP_2) : 0
	nw := min(text_w(name, FONT_MONO), (room - bwid) * 0.6)
	row_id := button != "" ? clay.ID("spfile", u32(k)) : id
	if clay.UI(row_id)({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(FILES_ROW_H + 4))}, padding = {pu(SP_3), pu(SP_3), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
		backgroundColor = button != "" ? clay.Color{} : bg,
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		border = button != "" ? clay.BorderElementConfig{} : sp_ring(k),
	}) {
		col := link ? th.accent : (missing ? th.text_muted : mix(th.accent, th.text, 0.25 * em))
		clay.TextDynamic(clip(name, nw, FONT_MONO), txt(col, FONT_MONO))
		if detail != "" do clay.TextDynamic(clip(detail, room - bwid - nw - px(SP_2), FONT_UI_SMALL), txt(th.text_muted, FONT_UI_SMALL))
		if button != "" {
			spacer()
			sp_button(k, button)
		}
	}
}

// A scene's "spi @KEY" (autotest.odin script_index), preserving legacy aliases Folders -> Sessions, Deckhand -> Appearance.
settings_page_slot :: proc(key: string) -> int {
	mapped := key
	if key == "Folders" do mapped = "Sessions"
	else if key == "Deckhand" do mapped = "Appearance"
	for it, k in spage.items {
		switch {
		case it.do_ == .Nav: if fmt.tprint(it.section) == mapped do return k
		case it.do_ == .Grid: if POP_ACTIONS[it.pop] == key do return k
		case it.action == key: return k
		case it.path != "" && strings.has_suffix(it.path, key): return k
		}
	}
	return -1
}

@(private = "file")
sp_scroll_to :: proc() {
	if !spage.scroll || spage.sel < 0 do return
	spage.scroll = false
	sc := clay.GetScrollContainerData(clay.ID("spbody"))
	body, it := clay.GetElementData(clay.ID("spbody")), clay.GetElementData(sp_id(spage.sel))
	if !sc.found || !body.found || !it.found do return
	b, r := body.boundingBox, it.boundingBox
	top, bottom := b.y + px(SP_4), b.y + b.height - px(SP_6)
	if r.y < top do sc.scrollPosition.y += top - r.y
	else if r.y + r.height > bottom do sc.scrollPosition.y -= r.y + r.height - bottom
	else do return
	app.redraw = true
}

settings_page_web_listen_edit :: proc() {
	sp_edit_begin(.Web_Listen, core.WEB_LISTEN_ROW, state.settings.web_listen)
}

settings_page_review_model_edit :: proc() {
	settings_page_open(.Atlas)
	sp_edit_setting("review_model")
}

settings_page_investigator_model_edit :: proc() {
	settings_page_open(.Atlas)
	sp_edit_setting("investigator_model")
}
