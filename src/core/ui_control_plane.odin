package core

// The control plane's inputs to deck.view (W10: Settings, Shared Instructions, Tools, Setup
// Templates, Agent Access): what the "settings", "tools" and "agents" projections need that is
// not in State. The tool catalog, setup templates, instruction plans and D16 grants live in their
// own stores (tool_catalog.odin, setup_templates.odin, delegation.odin) and their commands change
// no State, so ui_control_plane_gather reads them into one temp snapshot and ui_view_json stays
// pure over (State, snapshot): equal inputs, equal JSON. nil (or an ungathered snapshot) projects
// empty lists.
//
// ui_control_plane_rev moves after every successful command that changes one of those stores
// (ui_control_plane_note, from run_command), and when what Atlas's lists and the jobs show moves
// on its own (a new proposal or memory sync: atlas_live_state_sync; a job's rows or its run going
// now: Jobs_Sync, Jobs_Tick), so the view streams send the views again even though
// state.version did not move. Each control-plane part has its own key and arena (Ui_Cp_Cache):
// a part is read again only when an input it actually reads moved (its own fsnap_part_moved,
// ui_control_plane_part_rev[part], ui_control_plane_input_rev[part], and only the focus/settings/
// ledger/projects inputs that part depends on); the jobs are in memory (jobs_view), read at every send.
//
// The snapshot holds what the stores hold, paths included: ui_view.odin's whitelist decides what
// a scope sees (never a path for a browser or a hub, never an account hash, never a flag).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:hash"
import "core:mem"
import "core:mem/virtual"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "../parsers"


// Bumped after a command that changed the catalog, templates, instruction plans, grants, pi
// extensions, mods or accounts, Atlas's stores or the jobs (ui_control_plane_bump).
ui_control_plane_rev: u64

Ui_Cp_Part :: enum {
	Harnesses,         // harness rows, project-harnesses.json, pi extensions/extras
	Catalog,           // tool catalog, setup templates, workspace assignments/compare
	Instructions,      // shared/project instructions, plans, evidence
	Grants,            // D16 delegation grants, groups, propose_only
	Settings_Models,   // pi models snapshot
	Settings_Skills,   // skills inventory
	Settings_Profiles, // subagent profiles inventory
	Settings_Overlays, // harness overlays list
	Settings_Plugins,  // Claude/Codex plugins & MCP servers
	Atlas_Ledger,      // Ship's Log ledger changes
	Atlas_Mods,        // Atlas Mods list
	Atlas_Proposals,   // Inbox proposals, managed review count, dismissed rejections, adoptions, notes_warning
	Atlas_Memory,      // Typed notes only. Timeline replies stay private to the requesting window.
}

Ui_Cp_Parts :: bit_set[Ui_Cp_Part; u32]

UI_CP_STORES_PARTS :: Ui_Cp_Parts{
	.Harnesses, .Catalog, .Instructions, .Grants,
	.Settings_Models, .Settings_Skills, .Settings_Profiles, .Settings_Overlays, .Settings_Plugins,
}
UI_CP_SETTINGS_PARTS :: Ui_Cp_Parts{
	.Settings_Models, .Settings_Skills, .Settings_Profiles, .Settings_Overlays, .Settings_Plugins,
}
UI_CP_ATLAS_PARTS :: Ui_Cp_Parts{
	.Atlas_Ledger, .Atlas_Mods, .Atlas_Proposals, .Atlas_Memory,
}
UI_CP_ALL_PARTS :: UI_CP_STORES_PARTS + UI_CP_ATLAS_PARTS

ui_control_plane_part_rev: [Ui_Cp_Part]u64

// The views must be sent again; parts: which part(s) the gather must read again ({}: only the
// jobs, which every send reads). Each part bump pokes only those parts in the file snapshot
// (fsnap_poke_parts, fsnap.odin), so a command's write shows without invalidating unrelated parts.
ui_control_plane_bump :: proc(parts: Ui_Cp_Parts) {
	ui_control_plane_rev += 1
	for p in parts do ui_control_plane_part_rev[p] += 1
	if parts != {} do fsnap_poke_parts(parts)
}

// What a part reads in memory moved with no command (a worker's result: pi's models; pi's version;
// Claude Code's lists; the mods breaker). Targeted to the affected part(s); any thread.
ui_control_plane_input_rev: [Ui_Cp_Part]u64
ui_control_plane_input_moved :: proc(parts: Ui_Cp_Parts = UI_CP_ALL_PARTS) {
	for p in parts do sync.atomic_add(&ui_control_plane_input_rev[p], 1)
	if platform.wake != nil do platform.wake()
}
// The last undoable change shared by the control-plane views. ledger_undo takes the whole group back.
ui_control_plane_undo: struct {
	change_id: u64,
	project_id: u64, // harnesses: 0 for the global reset
	area:      string, // "tools" | "templates" | "harnesses" | "atlas" (a literal)
}

Ui_Cp_Harness_Project :: struct {
	project_id: u64,
	account, account_source: string,
	model, thinking, flags: string,
	model_source, thinking_source, flags_source: string,
	flag_count: int,
}

Ui_Cp_Harness :: struct {
	projects:        []Ui_Cp_Harness_Project,
	codex_login:     []Codex_Login,
	flag_count:       int,
	instruction_mode: string,
	global_tools, project_tools: [Cap_Kind]int,
	account_dirs:     []string, // private lookup parallel to accounts; never projected
	id, name:        string, // the Harness enum's wire name ("pi", "claude", "codex", "agy", "copilot")
	state:           string, // its checklist row's state ("" = not checked yet)
	version:         string,
	update_command, update_note: string, // too old: how the copy there is updates, and why Deckhand cannot say or run it ("" = none)
	installed:       bool,
	pending:         bool, // the login shell is still being asked where it is: installed is not known yet
	signed_out:      bool, // Codex: `codex login status` said signed out
	accounts:        []string, // labels only: never a folder, never an account hash
	chosen:          string, // Settings default, not necessarily the next session's account
	launch_account:  string, // label selected by the actual session launch policy
	project_account: string, // configured account most recently used here, label only
	chosen_dir:      string, // private input for the scoped transcript index; never projected
	shell_account:   string, // the environment's account stays even when another is chosen
	agy_accounts:    []Agy_Account, // stable names and removal restrictions for local Settings
}

Ui_Cp_Tool :: struct {
	name, owner, origin, version: string,
	local, locked:                bool,
	found_by_harness, all:       bool,
	on, of:                      int,
	projects:                    []Ui_Cp_Assignment,
	global:                       Tool_Resolution, // the global view
	project:                      Tool_Resolution, // the focused project's (has_project)
}

Ui_Cp_Workspace :: struct {
	key:     string, // the workspace key (a project's folder: a path)
	project: u64, // the project whose folder it is (0 = none known)
	label:   string,
}

Ui_Cp_Assignment :: struct {
	ws:  int, // its Ui_Control_Plane.workspaces index (an index: the window gets it over the wire)
	set: Activation_Mode,
	on:  bool,
	why: string,
}

Ui_Cp_Cell :: struct {
	on:     bool,
	source: Resolve_Source,
}

Ui_Cp_Compare :: struct {
	id:        string,
	global_on: bool,
	differs:   bool,
	cells:     []Ui_Cp_Cell, // one per Ui_Control_Plane.workspaces
}

Ui_Cp_Link :: struct {
	link:    Template_Link,
	project: u64,
	label:   string,
	preview: Template_Preview,
}

Ui_Cp_Plan :: struct {
	plan:        Effective_Instructions,
	evidence:    string, // "fresh" | "stale" | "none"
	reason:      string,
	change_id:   u64,
	destination: string,
}

Ui_Cp_Grant :: struct {
	grant: Grant,
	state: string, // GRANT_STATE_NAMES, or "expired"
}

Ui_Cp_Overlay :: struct {
	overlay_id, owner_kind, mod_id, harness, row_id, status, min_version, install_cmd, update_cmd: string,
}

Ui_Cp_Mcp :: struct {harness, account, name, transport, origin: string}

Ui_Cp_Plugin :: struct {
	harness, account, name: string,
	enabled: bool,
}

Ui_Cp_Memory_Project :: struct {
	id: u64,
	linked: bool,
}

Ui_Cp_Settings :: struct {
	memory_projects: []Ui_Cp_Memory_Project,
	models:   []Pi_Model_Entry,
	plugins:  [dynamic]Ui_Cp_Plugin,
	mcp:      [dynamic]Ui_Cp_Mcp,
	skills:   Atlas_Wire_Skills_Inventory,
	profiles: Atlas_Wire_Subagent_Profiles,
	overlays: struct {overlays: []Ui_Cp_Overlay},
}

Ui_Control_Plane :: struct {
	memory_projects: []Ui_Cp_Memory_Project,
	models:          []Pi_Model_Entry,
	plugins:         [dynamic]Ui_Cp_Plugin,
	mcp:             [dynamic]Ui_Cp_Mcp,
	skills:          Atlas_Wire_Skills_Inventory,
	profiles:        Atlas_Wire_Subagent_Profiles,
	overlays:        struct {overlays: []Ui_Cp_Overlay},
	// Window-only, borrowed for one projection; never held in the store arenas.
	worktrees:       ^Wt_Repo,
	changes:         ^Changes_Repo,
	changes_view:    ^Changes_View, // local window's selection, never projected as diff text
	changes_count:   Maybe(int), // session checkout (not necessarily the active Changes tab)
	outline:         []Ui_Outline_Symbol,
	search:          []Ui_Search_Match,
	explorer:        bool, // local window only: use the expanded tree, not the palette index
	explorer_page:   int,
	gathered:        bool,
	harnesses:       []Ui_Cp_Harness,
	project_harnesses_invalid: bool,
	applied:         string, // path-free instruction and skill evidence for the focused project/harness
	// the focused project (the current session's) and its tab's harness; focus_project also
	// without a workspace (a window compares its own focus: ui_window_view)
	focus_project:   u64,
	project:         u64,
	workspace:       string,
	harness:         string,
	tools:           []Ui_Cp_Tool,
	assignments:     bool,
	tools_generation: u64, // immutable supervisor snapshot; 0 for uncached callers
	has_project:            bool,
	catalog_error:          string,
	managed_only_default:   bool,
	managed_only_here:      Activation_Mode,
	managed_only_effective: bool,
	workspaces:             []Ui_Cp_Workspace,
	compare:         []Ui_Cp_Compare,
	templates:       []Setup_Template,
	links:           []Ui_Cp_Link,
	templates_error: string,
	shared_path:     string, // the shared AGENTS.md ("" = no notes root)
	project_files_present: [2]bool,
	plans:           []Ui_Cp_Plan,
	unsupported:     []string, // adapters without instruction support
	grants:          []Ui_Cp_Grant,
	groups:          []Grant_Group,
	propose_only:    []string,
	grants_error:    string,
	pi_extensions:   []Pi_Optional_Extension, // the integration's optional extensions, each on or off now
	pi_extras:       u64, // pi_reload_extras() as the gather left it: a window fed by its core reads it (reload.odin's restart bar)
	undo_change:     u64, // ui_control_plane_undo's
	undo_area:       string,
	undo_project:    u64,
	// W11 automation (the "atlas" and "jobs" projections)
	atlas:           Ui_Cp_Atlas,
	jobs:            []Job_View, // jobs.odin jobs_view: each job beyond its row
}

// Atlas's stores as their own list commands answer the user here (atlas_wire.odin's shapes):
// the Inbox, the ledger, adoptions, mods and memory notes. An error is
// that list's alone (the rest still show).
Ui_Cp_Atlas :: struct {
	dismissed:       Atlas_Wire_Rejection_List,
	notes_warning:   string,
	proposals:       Atlas_Wire_Proposal_List,
	proposals_error: string,
	managed_pending: int, // skill and overlay decisions, independent of Settings
	ledger:          Atlas_Wire_Ledger_List,
	ledger_error:    string,
	adoptions:       Atlas_Wire_Adoption_List,
	adoptions_error: string,
	mods:            Atlas_Wire_Mod_List,
	mods_error:      string,
	memory:          Atlas_Wire_Memory_List,
	memory_error:    string,
}

UI_CP_LEDGER_LIMIT :: 50
UI_CP_MEMORY_LIMIT :: 50

// Called by run_command after a successful command (r: its result).
ui_control_plane_note :: proc(cmd: Command, r: Result, caller_kind: Caller_Kind = .UI) {
	library_store_note_command(cmd)
	discovery_note_command(cmd)
	#partial switch c in cmd {
	case Set_Focus:
		// a window's Settings or setup sheet, or its Refresh settings files: the harness rows look again (core_live.odin)
		if caller_kind == .UI && (c.widget == "setup" || ui_focus_widget(c.widget) == "settings") do live_hub_checked = false
	case Set_Project_Harness, Reset_Project_Harnesses:
		edit, _ := cmd.(Set_Project_Harness)
		if id := ui_cp_data_u64(r.data, `"change_id":`); id != 0 do ui_control_plane_undo = {id, edit.project_id, "harnesses"}
		ui_control_plane_bump({.Harnesses})
	case Prompt_Create:
		ui_control_plane_bump({.Catalog})
	case Catalog_Set_Activation, Catalog_Set_Activations, Catalog_Set_Policy, Setup_Template_Save, Setup_Template_Apply, Setup_Template_Sync, Setup_Template_Unlink:
		ui_control_plane_bump({.Catalog})
		_, is_catalog := cmd.(Catalog_Set_Activation)
		_, batch := cmd.(Catalog_Set_Activations)
		_, policy := cmd.(Catalog_Set_Policy)
		is_catalog = is_catalog || batch || policy
		id := ui_cp_data_u64(r.data, `"sync_change_id":`)
		if id == 0 do id = ui_cp_data_u64(r.data, `"change_id":`)
		if id != 0 do ui_control_plane_undo = {id, 0, is_catalog ? "tools" : "templates"}
	case Grant_Create, Grant_Pause, Grant_Resume, Grant_Revoke, Grant_Narrow, Grant_Undo_Group:
		ui_control_plane_bump({.Grants})
	case Ledger_Undo:
		ui_control_plane_bump(UI_CP_ALL_PARTS) // a tool or template change, or an Atlas one (the Ship's Log)
		ui_control_plane_undo = {}
	case Instruction_Plan:
		if c.apply do ui_control_plane_bump({.Instructions})
	// W11: Atlas's stores (the Inbox, memory, adoptions) and the jobs
	case Proposal_Approve:
		ui_control_plane_bump(UI_CP_ALL_PARTS) // a customization may change any store
		id := ui_cp_data_u64(r.data, `"change_id":`)
		if id == 0 do id = ui_cp_data_u64(r.data, `change_id\":`)
		if id != 0 do ui_control_plane_undo = {id, 0, "atlas"}
		else if ui_control_plane_undo.area == "atlas" do ui_control_plane_undo = {}
	case Proposal_Dismiss, Rejection_Restore:
		ui_control_plane_bump({.Atlas_Proposals})
	case Memory_Write, Remember, Memory_Curate, Memory_Rebuild:
		ui_control_plane_bump({.Atlas_Memory})
	case Adoption_Restore, Adoption_Purge:
		ui_control_plane_bump({.Catalog, .Instructions, .Settings_Skills, .Settings_Profiles, .Atlas_Proposals})
	case Set_Mods_Paused, Restart_Without_Mods, Set_Mods_Enabled:
		ui_control_plane_bump({.Atlas_Mods})
	case Job_Run_Now, Job_Stop, Jobs_Pause, Jobs_Resume, Job_Create, Job_Save, Job_Mark_Read, Job_Follow_Up, Job_Set_Enabled, Job_Delete,
	     Job_Owner_Reassign, Job_Run_Done:
		ui_control_plane_bump({})
	// the native catalog sources' and the harnesses' stores: pi extensions, mods (also Atlas's Mods), accounts
	case Mod_Check:
		// Only a UI check needs immediate drift feedback. Query polling must
		// not trigger inventory reads, and checking never changes activation.
		if caller_kind == .UI do ui_control_plane_bump({.Atlas_Mods})
	case Mod_Approve, Mod_Disable, Mod_Revert, Mod_Reload, Mod_Propose:
		ui_control_plane_bump({.Catalog, .Settings_Overlays, .Atlas_Mods, .Atlas_Proposals})
	case Skill_Write, Skill_Graduate, Skill_Set_Scope, Skill_Trust_Assets, Skill_Adopt, Skills_Adopt_All, Skills_Trust_All, Skill_Remove, Skill_Purge:
		ui_control_plane_bump({.Catalog, .Settings_Skills, .Atlas_Proposals})
	case Subagent_Profile_Set, Subagent_Profile_Create, Subagent_Profile_Clone, Subagent_Profile_Delete, Subagent_Profile_Archive,
	     Subagent_Profile_Purge, Subagent_Adopt, Subagents_Adopt_All:
		ui_control_plane_bump({.Catalog, .Settings_Profiles, .Atlas_Proposals})
	case Harness_Overlay_Set, Harness_Overlay_Approve, Harness_Overlay_Remove:
		ui_control_plane_bump({.Harnesses, .Settings_Overlays, .Atlas_Proposals})
	case Instructions_Adopt:
		ui_control_plane_bump({.Instructions, .Atlas_Proposals})
	case Rescan:
		// The core wrote discovered agy profiles to the shared list. Claude discovery
		// is process-local, so the window replica needs its own fresh folder list.
		if replica_process do claude_accounts_refresh()
		ui_control_plane_bump(UI_CP_STORES_PARTS + {.Atlas_Proposals})
	case Instructions_Set:
		ui_control_plane_bump({.Instructions})
	case Set_Harness_Model, Set_Harness_Flags:
		ui_control_plane_bump({.Harnesses})
	case Set_Pi_Extension:
		ui_control_plane_bump({.Harnesses, .Catalog})
	case Add_Claude_Account, Rename_Claude_Account, Remove_Claude_Account, Set_Claude_Account_Default:
		ui_control_plane_bump({.Harnesses, .Catalog, .Instructions, .Settings_Skills, .Settings_Profiles, .Settings_Plugins})
	case Add_Antigravity_Account, Rename_Antigravity_Account, Remove_Antigravity_Account, Set_Antigravity_Account_Default:
		ui_control_plane_bump({.Harnesses})
	}
}

// The unsigned number after key in a command's data (0: none); no JSON parse of the data.
@(private = "file")
ui_cp_data_u64 :: proc(data, key: string) -> (v: u64) {
	i := strings.index(data, key)
	if i < 0 do return 0
	for c in transmute([]u8)data[i + len(key):] {
		if c < '0' || c > '9' || v > max(u64) / 10 do break
		v = v * 10 + u64(c - '0')
	}
	return
}

// ---- Per-part control-plane cache, keys, independent arenas & invariants ----

// Two arenas per part: the last whole gather's, and the next one's until it is whole
// (fsnap.odin: a part that missed a file is dropped and its last whole arena stays).
Ui_Cp_Arenas :: struct {
	a:   [2]virtual.Arena,
	cur: int,
}

UI_CP_ARENA_MIN_BLOCK :: 64 * mem.Kilobyte

ui_cp_next :: proc(x: ^Ui_Cp_Arenas) -> ^virtual.Arena {
	next := &x.a[1 - x.cur]
	virtual.arena_destroy(next)
	return virtual.arena_init_growing(next, UI_CP_ARENA_MIN_BLOCK) == nil ? next : nil
}

ui_cp_done :: proc(x: ^Ui_Cp_Arenas, keep: bool) {
	if keep {
		virtual.arena_destroy(&x.a[x.cur])
		x.cur = 1 - x.cur
	} else do virtual.arena_destroy(&x.a[1 - x.cur])
}

ui_cp_arenas_free :: proc(x: ^Ui_Cp_Arenas) {
	for &a in x.a do virtual.arena_destroy(&a)
	x.cur = 0
}

// Per-part immutable data structs (each allocated in its own Ui_Cp_Arenas).
Ui_Cp_Harnesses_Part :: struct {
	harnesses:                 []Ui_Cp_Harness, // immutable base rows (global_tools={}, project_tools={}, instruction_mode="")
	project_harnesses_invalid: bool,
	pi_extensions:             []Pi_Optional_Extension,
	pi_extras:                 u64,
	project:                   u64,
	workspace:                 string,
	has_project:               bool,
}

Ui_Cp_Catalog_Part :: struct {
	tools:                  []Ui_Cp_Tool,
	assignments:            bool,
	catalog_error:          string,
	managed_only_default:   bool,
	managed_only_here:      Activation_Mode,
	managed_only_effective: bool,
	workspaces:             []Ui_Cp_Workspace,
	compare:                []Ui_Cp_Compare,
	templates:              []Setup_Template,
	links:                  []Ui_Cp_Link,
	templates_error:        string,
	global_tools:           [Harness][Cap_Kind]int, // merged into assembled cp.harnesses (never mutates Harnesses)
	project_tools:          [Harness][Cap_Kind]int,
}

Ui_Cp_Instructions_Part :: struct {
	shared_path:           string,
	project_files_present: [2]bool,
	plans:                 []Ui_Cp_Plan,
	unsupported:           []string,
	instruction_modes:     [Harness]string, // merged into assembled cp.harnesses (never mutates Harnesses)
}

Ui_Cp_Applied_Part :: struct {
	applied: string,
}

Ui_Cp_Grants_Part :: struct {
	grants:       []Ui_Cp_Grant,
	groups:       []Grant_Group,
	propose_only: []string,
	grants_error: string,
}

Ui_Cp_Settings_Models_Part :: struct {
	models: []Pi_Model_Entry,
}

Ui_Cp_Settings_Skills_Part :: struct {
	skills:          Atlas_Wire_Skills_Inventory,
	memory_projects: []Ui_Cp_Memory_Project,
}

Ui_Cp_Settings_Profiles_Part :: struct {
	profiles: Atlas_Wire_Subagent_Profiles,
}

Ui_Cp_Settings_Overlays_Part :: struct {
	overlays: []Ui_Cp_Overlay,
}

Ui_Cp_Settings_Plugins_Part :: struct {
	plugins: [dynamic]Ui_Cp_Plugin,
	mcp:     [dynamic]Ui_Cp_Mcp,
}

Ui_Cp_Atlas_Ledger_Part :: struct {
	ledger:       Atlas_Wire_Ledger_List,
	ledger_error: string,
}

Ui_Cp_Atlas_Mods_Part :: struct {
	mods:       Atlas_Wire_Mod_List,
	mods_error: string,
}

Ui_Cp_Atlas_Proposals_Part :: struct {
	notes_warning:   string,
	dismissed:       Atlas_Wire_Rejection_List,
	proposals:       Atlas_Wire_Proposal_List,
	proposals_error: string,
	managed_pending: int,
	adoptions:       Atlas_Wire_Adoption_List,
	adoptions_error: string,
}

Ui_Cp_Atlas_Memory_Part :: struct {
	memory:       Atlas_Wire_Memory_List,
	memory_error: string,
}

// Per-part exact input keys: each part depends ONLY on the inputs it actually reads.
Ui_Cp_Harnesses_Key :: struct {
	fsnap, rev, input, settings_gen, projects, project, accounts: u64,
}

Ui_Cp_Catalog_Key :: struct {
	fsnap, rev, input, projects, project: u64,
	harness:     string,
	assignments: bool,
}

Ui_Cp_Instructions_Key :: struct {
	fsnap, rev, input, projects, project: u64,
}

Ui_Cp_Applied_Key :: struct {
	catalog_gen, instructions_gen, project: u64,
	has_project: bool,
	harness:     string,
}

Ui_Cp_Grants_Key :: struct {
	fsnap, rev, input: u64,
}

Ui_Cp_Settings_Models_Key :: struct {
	fsnap, rev, input, models: u64,
}

Ui_Cp_Settings_Skills_Key :: struct {
	fsnap, rev, input, projects, project, memory_links: u64,
}

Ui_Cp_Settings_Profiles_Key :: struct {
	fsnap, rev, input, projects: u64,
}

Ui_Cp_Settings_Overlays_Key :: struct {
	fsnap, rev, input: u64,
}

Ui_Cp_Settings_Plugins_Key :: struct {
	fsnap, rev, input, settings_gen: u64,
}

Ui_Cp_Atlas_Ledger_Key :: struct {
	fsnap, rev, input, ledger: u64,
}

Ui_Cp_Atlas_Mods_Key :: struct {
	fsnap, rev, input, mods_flags: u64,
}

Ui_Cp_Atlas_Proposals_Key :: struct {
	fsnap, rev, input: u64,
}

Ui_Cp_Atlas_Memory_Key :: struct {
	fsnap, rev, input: u64,
}

// Composite snapshot of every part's current input key (computed in one O(P) pass).
Ui_Cp_Keys :: struct {
	moved:             u64, // global fsnap_moved() (replica worktrees/changes & miss recovery)
	harnesses:         Ui_Cp_Harnesses_Key,
	catalog:           Ui_Cp_Catalog_Key,
	instructions:      Ui_Cp_Instructions_Key,
	grants:            Ui_Cp_Grants_Key,
	settings_models:   Ui_Cp_Settings_Models_Key,
	settings_skills:   Ui_Cp_Settings_Skills_Key,
	settings_profiles: Ui_Cp_Settings_Profiles_Key,
	settings_overlays: Ui_Cp_Settings_Overlays_Key,
	settings_plugins:  Ui_Cp_Settings_Plugins_Key,
	atlas_ledger:      Ui_Cp_Atlas_Ledger_Key,
	atlas_mods:        Ui_Cp_Atlas_Mods_Key,
	atlas_proposals:   Ui_Cp_Atlas_Proposals_Key,
	atlas_memory:      Ui_Cp_Atlas_Memory_Key,
}

Ui_Cp_Slot :: struct($K, $V: typeid) {
	arenas:   Ui_Cp_Arenas,
	key:      K,
	data:     V,
	valid:    bool,
	gen:      u64, // incremented only when this slot commits a rebuild
	rebuilds: int, // total rebuilds committed for this slot
}

Ui_Cp_Cache :: struct {
	harnesses:         Ui_Cp_Slot(Ui_Cp_Harnesses_Key, Ui_Cp_Harnesses_Part),
	catalog:           Ui_Cp_Slot(Ui_Cp_Catalog_Key, Ui_Cp_Catalog_Part),
	instructions:      Ui_Cp_Slot(Ui_Cp_Instructions_Key, Ui_Cp_Instructions_Part),
	applied:           Ui_Cp_Slot(Ui_Cp_Applied_Key, Ui_Cp_Applied_Part),
	grants:            Ui_Cp_Slot(Ui_Cp_Grants_Key, Ui_Cp_Grants_Part),
	settings_models:   Ui_Cp_Slot(Ui_Cp_Settings_Models_Key, Ui_Cp_Settings_Models_Part),
	settings_skills:   Ui_Cp_Slot(Ui_Cp_Settings_Skills_Key, Ui_Cp_Settings_Skills_Part),
	settings_profiles: Ui_Cp_Slot(Ui_Cp_Settings_Profiles_Key, Ui_Cp_Settings_Profiles_Part),
	settings_overlays: Ui_Cp_Slot(Ui_Cp_Settings_Overlays_Key, Ui_Cp_Settings_Overlays_Part),
	settings_plugins:  Ui_Cp_Slot(Ui_Cp_Settings_Plugins_Key, Ui_Cp_Settings_Plugins_Part),
	atlas_ledger:      Ui_Cp_Slot(Ui_Cp_Atlas_Ledger_Key, Ui_Cp_Atlas_Ledger_Part),
	atlas_mods:        Ui_Cp_Slot(Ui_Cp_Atlas_Mods_Key, Ui_Cp_Atlas_Mods_Part),
	atlas_proposals:   Ui_Cp_Slot(Ui_Cp_Atlas_Proposals_Key, Ui_Cp_Atlas_Proposals_Part),
	atlas_memory:      Ui_Cp_Slot(Ui_Cp_Atlas_Memory_Key, Ui_Cp_Atlas_Memory_Part),
	// Assembled 5-element harnesses view: merges harnesses + catalog counts + instructions modes
	// without ever mutating the Harnesses slot's immutable arena slice.
	merged_harnesses:  [len(Harness)]Ui_Cp_Harness,
	// Miss tracking & focus loading state
	missed:            bool,
	miss_parts:        Ui_Cp_Parts,
	miss_keys:         Ui_Cp_Keys,
	focus_project:     u64,
	focus_harness:     string,
	loading:           bool,
}

@(private = "file")
ui_cp_projects_hash :: proc() -> u64 {
	h := hash.fnv64a(nil)
	for &p in state.projects {
		row := [3]u64{p.id, p.machine, u64(p.group) | (p.missing ? 1 << 32 : 0) | (p.temp ? 1 << 33 : 0)}
		h = hash.fnv64a(mem.slice_to_bytes(row[:]), h)
		h = hash.fnv64a(transmute([]u8)p.cwd, h)
		h = hash.fnv64a(transmute([]u8)p.name, h)
	}
	return h
}

@(private = "file")
ui_cp_mods_flags :: proc() -> u64 {
	flags := (replica_process ? u64(1) : 0) |
		(state.settings.mods_enabled ? u64(2) : 0) |
		(state.settings.mods_paused ? u64(4) : 0) |
		(u64(safety_dial_of(.Mods)) << 3)
	h := hash.fnv64a(mem.ptr_to_bytes(&flags))
	for &act in state.mod_actions {
		h = hash.fnv64a(transmute([]u8)act.mod_id, h)
		h = hash.fnv64a(transmute([]u8)act.action_id, h)
		h = hash.fnv64a(transmute([]u8)act.title, h)
		h = hash.fnv64a(transmute([]u8)act.subtitle, h)
	}
	return h
}

@(private = "file")
ui_cp_accounts_hash :: proc() -> u64 {
	h := hash.fnv64a(nil)
	sep := [1]u8{0}
	for harness in Harness {
		last := claude_account_last_of(harness)^
		h = hash.fnv64a(sep[:], h)
		h = hash.fnv64a(transmute([]u8)last, h)
	}
	h = hash.fnv64a(sep[:], h)
	h = hash.fnv64a(transmute([]u8)state.settings.claude_account_default, h)
	h = hash.fnv64a(sep[:], h)
	h = hash.fnv64a(transmute([]u8)state.settings.codex_account_default, h)
	for &r in state.claude_history {
		if r.account == "" do continue
		kind := u8(r.harness)
		h = hash.fnv64a(mem.ptr_to_bytes(&kind), h)
		h = hash.fnv64a(sep[:], h)
		h = hash.fnv64a(transmute([]u8)r.project, h)
		h = hash.fnv64a(sep[:], h)
		h = hash.fnv64a(transmute([]u8)r.account, h)
	}
	return h
}

@(private = "file")
ui_cp_models_hash :: proc() -> u64 {
	h := hash.fnv64a(transmute([]u8)state.settings.agent_model)
	sep := [1]u8{0}
	h = hash.fnv64a(sep[:], h)
	h = hash.fnv64a(transmute([]u8)agent_cached_model(), h)
	for &s in state.open_sessions {
		for &tab in s.tabs {
			if pt, ok := tab.kind.(Pi_Tab); ok && pt.model != "" {
				h = hash.fnv64a(sep[:], h)
				h = hash.fnv64a(transmute([]u8)pt.model, h)
				h = hash.fnv64a(sep[:], h)
				h = hash.fnv64a(transmute([]u8)pt.thinking, h)
			}
		}
	}
	return h
}

ui_cp_keys :: proc(project: u64, harness: string, assignments: bool) -> Ui_Cp_Keys {
	projects := ui_cp_projects_hash()
	sg := settings_gen
	return {
		moved = fsnap_moved(),
		harnesses = {
			fsnap        = fsnap_part_moved(.Harnesses),
			rev          = ui_control_plane_part_rev[.Harnesses],
			input        = sync.atomic_load(&ui_control_plane_input_rev[.Harnesses]),
			settings_gen = sg,
			projects     = projects,
			project      = project,
			accounts     = ui_cp_accounts_hash(),
		},
		catalog = {
			fsnap       = fsnap_part_moved(.Catalog),
			rev         = ui_control_plane_part_rev[.Catalog],
			input       = sync.atomic_load(&ui_control_plane_input_rev[.Catalog]),
			projects    = projects,
			project     = project,
			harness     = harness,
			assignments = assignments,
		},
		instructions = {
			fsnap    = fsnap_part_moved(.Instructions),
			rev      = ui_control_plane_part_rev[.Instructions],
			input    = sync.atomic_load(&ui_control_plane_input_rev[.Instructions]),
			projects = projects,
			project  = project,
		},
		grants = {
			fsnap = fsnap_part_moved(.Grants),
			rev   = ui_control_plane_part_rev[.Grants],
			input = sync.atomic_load(&ui_control_plane_input_rev[.Grants]),
		},
		settings_models = {
			fsnap  = fsnap_part_moved(.Settings_Models),
			rev    = ui_control_plane_part_rev[.Settings_Models],
			input  = sync.atomic_load(&ui_control_plane_input_rev[.Settings_Models]),
			models = ui_cp_models_hash(),
		},
		settings_skills = {
			fsnap        = fsnap_part_moved(.Settings_Skills),
			rev          = ui_control_plane_part_rev[.Settings_Skills],
			input        = sync.atomic_load(&ui_control_plane_input_rev[.Settings_Skills]),
			projects     = projects,
			project      = project,
			memory_links = memory_auth_gen,
		},
		settings_profiles = {
			fsnap    = fsnap_part_moved(.Settings_Profiles),
			rev      = ui_control_plane_part_rev[.Settings_Profiles],
			input    = sync.atomic_load(&ui_control_plane_input_rev[.Settings_Profiles]),
			projects = projects,
		},
		settings_overlays = {
			fsnap = fsnap_part_moved(.Settings_Overlays),
			rev   = ui_control_plane_part_rev[.Settings_Overlays],
			input = sync.atomic_load(&ui_control_plane_input_rev[.Settings_Overlays]),
		},
		settings_plugins = {
			fsnap        = fsnap_part_moved(.Settings_Plugins),
			rev          = ui_control_plane_part_rev[.Settings_Plugins],
			input        = sync.atomic_load(&ui_control_plane_input_rev[.Settings_Plugins]),
			settings_gen = sg,
		},
		atlas_ledger = {
			fsnap  = fsnap_part_moved(.Atlas_Ledger),
			rev    = ui_control_plane_part_rev[.Atlas_Ledger],
			input  = sync.atomic_load(&ui_control_plane_input_rev[.Atlas_Ledger]),
			ledger = ledger_generation(),
		},
		atlas_mods = {
			fsnap      = fsnap_part_moved(.Atlas_Mods),
			rev        = ui_control_plane_part_rev[.Atlas_Mods],
			input      = sync.atomic_load(&ui_control_plane_input_rev[.Atlas_Mods]),
			mods_flags = ui_cp_mods_flags(),
		},
		atlas_proposals = {
			fsnap = fsnap_part_moved(.Atlas_Proposals),
			rev   = ui_control_plane_part_rev[.Atlas_Proposals],
			input = sync.atomic_load(&ui_control_plane_input_rev[.Atlas_Proposals]),
		},
		atlas_memory = {
			fsnap = fsnap_part_moved(.Atlas_Memory),
			rev   = ui_control_plane_part_rev[.Atlas_Memory],
			input = sync.atomic_load(&ui_control_plane_input_rev[.Atlas_Memory]),
		},
	}
}

ui_cp_cache_stale :: proc(c: ^Ui_Cp_Cache, keys: Ui_Cp_Keys, wants_settings, wants_inbox: bool) -> (stale: Ui_Cp_Parts) {
	if !c.harnesses.valid || c.harnesses.key != keys.harnesses || .Harnesses in c.miss_parts do stale += {.Harnesses}
	if !c.catalog.valid || c.catalog.key != keys.catalog || .Catalog in c.miss_parts do stale += {.Catalog}
	if !c.instructions.valid || c.instructions.key != keys.instructions || .Instructions in c.miss_parts do stale += {.Instructions}
	if !c.grants.valid || c.grants.key != keys.grants || .Grants in c.miss_parts do stale += {.Grants}
	if wants_settings {
		if !c.settings_models.valid || c.settings_models.key != keys.settings_models || .Settings_Models in c.miss_parts do stale += {.Settings_Models}
		if !c.settings_profiles.valid || c.settings_profiles.key != keys.settings_profiles || .Settings_Profiles in c.miss_parts do stale += {.Settings_Profiles}
		if !c.settings_plugins.valid || c.settings_plugins.key != keys.settings_plugins || .Settings_Plugins in c.miss_parts do stale += {.Settings_Plugins}
	}
	if wants_settings || wants_inbox {
		if !c.settings_skills.valid || c.settings_skills.key != keys.settings_skills || .Settings_Skills in c.miss_parts do stale += {.Settings_Skills}
		if !c.settings_overlays.valid || c.settings_overlays.key != keys.settings_overlays || .Settings_Overlays in c.miss_parts do stale += {.Settings_Overlays}
	}
	if !c.atlas_ledger.valid || c.atlas_ledger.key != keys.atlas_ledger || .Atlas_Ledger in c.miss_parts do stale += {.Atlas_Ledger}
	if !c.atlas_mods.valid || c.atlas_mods.key != keys.atlas_mods || .Atlas_Mods in c.miss_parts do stale += {.Atlas_Mods}
	if !c.atlas_proposals.valid || c.atlas_proposals.key != keys.atlas_proposals || .Atlas_Proposals in c.miss_parts do stale += {.Atlas_Proposals}
	if !c.atlas_memory.valid || c.atlas_memory.key != keys.atlas_memory || .Atlas_Memory in c.miss_parts do stale += {.Atlas_Memory}
	return
}

ui_cp_keys_moved_since_miss :: proc(c: ^Ui_Cp_Cache, keys: Ui_Cp_Keys, stale: Ui_Cp_Parts) -> bool {
	if !c.missed do return true
	if keys.moved != c.miss_keys.moved do return true
	if stale - c.miss_parts != {} do return true
	if .Harnesses in c.miss_parts && keys.harnesses != c.miss_keys.harnesses do return true
	if .Catalog in c.miss_parts && keys.catalog != c.miss_keys.catalog do return true
	if .Instructions in c.miss_parts && keys.instructions != c.miss_keys.instructions do return true
	if .Grants in c.miss_parts && keys.grants != c.miss_keys.grants do return true
	if .Settings_Models in c.miss_parts && keys.settings_models != c.miss_keys.settings_models do return true
	if .Settings_Skills in c.miss_parts && keys.settings_skills != c.miss_keys.settings_skills do return true
	if .Settings_Profiles in c.miss_parts && keys.settings_profiles != c.miss_keys.settings_profiles do return true
	if .Settings_Overlays in c.miss_parts && keys.settings_overlays != c.miss_keys.settings_overlays do return true
	if .Settings_Plugins in c.miss_parts && keys.settings_plugins != c.miss_keys.settings_plugins do return true
	if .Atlas_Ledger in c.miss_parts && keys.atlas_ledger != c.miss_keys.atlas_ledger do return true
	if .Atlas_Mods in c.miss_parts && keys.atlas_mods != c.miss_keys.atlas_mods do return true
	if .Atlas_Proposals in c.miss_parts && keys.atlas_proposals != c.miss_keys.atlas_proposals do return true
	if .Atlas_Memory in c.miss_parts && keys.atlas_memory != c.miss_keys.atlas_memory do return true
	return false
}

// Assemble Ui_Control_Plane from the per-part cache without mutating any part's own arena data.
ui_cp_assemble :: proc(cp: ^Ui_Control_Plane, c: ^Ui_Cp_Cache, project: u64, harness: string, assignments: bool) {
	gen := cp.tools_generation
	cp^ = {
		gathered         = true,
		focus_project    = project,
		harness          = harness,
		assignments      = assignments,
		tools_generation = gen,
		pi_extras        = c.harnesses.data.pi_extras,
	}
	if !c.loading {
		if c.harnesses.valid {
			cp.project = c.harnesses.data.project
			cp.workspace = c.harnesses.data.workspace
			cp.has_project = c.harnesses.data.has_project
			cp.project_harnesses_invalid = c.harnesses.data.project_harnesses_invalid
			cp.pi_extensions = c.harnesses.data.pi_extensions
			cp.pi_extras = c.harnesses.data.pi_extras
			c.merged_harnesses = {}
			if len(c.harnesses.data.harnesses) == len(Harness) {
				for h in Harness {
					x := c.harnesses.data.harnesses[int(h)]
					if c.catalog.valid {
						x.global_tools = c.catalog.data.global_tools[h]
						x.project_tools = c.catalog.data.project_tools[h]
					}
					if c.instructions.valid {
						x.instruction_mode = c.instructions.data.instruction_modes[h]
					}
					c.merged_harnesses[int(h)] = x
				}
				cp.harnesses = c.merged_harnesses[:]
			}
		}
		if c.catalog.valid {
			cp.tools = c.catalog.data.tools
			cp.assignments = c.catalog.data.assignments
			cp.catalog_error = c.catalog.data.catalog_error
			cp.managed_only_default = c.catalog.data.managed_only_default
			cp.managed_only_here = c.catalog.data.managed_only_here
			cp.managed_only_effective = c.catalog.data.managed_only_effective
			cp.workspaces = c.catalog.data.workspaces
			cp.compare = c.catalog.data.compare
			cp.templates = c.catalog.data.templates
			cp.links = c.catalog.data.links
			cp.templates_error = c.catalog.data.templates_error
		}
		if c.instructions.valid {
			cp.shared_path = c.instructions.data.shared_path
			cp.project_files_present = c.instructions.data.project_files_present
			cp.plans = c.instructions.data.plans
			cp.unsupported = c.instructions.data.unsupported
		}
		if c.applied.valid {
			cp.applied = c.applied.data.applied
		}
		if c.grants.valid {
			cp.grants = c.grants.data.grants
			cp.groups = c.grants.data.groups
			cp.propose_only = c.grants.data.propose_only
			cp.grants_error = c.grants.data.grants_error
		}
	}
	// Settings: focus-independent parts stay visible; project-scoped skills clear on project mismatch.
	if c.settings_models.valid do cp.models = c.settings_models.data.models
	if c.settings_skills.valid && c.settings_skills.key.project == project {
		cp.skills = c.settings_skills.data.skills
		cp.memory_projects = c.settings_skills.data.memory_projects
	}
	if c.settings_profiles.valid do cp.profiles = c.settings_profiles.data.profiles
	if c.settings_overlays.valid do cp.overlays.overlays = c.settings_overlays.data.overlays
	if c.settings_plugins.valid {
		cp.plugins = c.settings_plugins.data.plugins
		cp.mcp = c.settings_plugins.data.mcp
	}
	// Atlas: focus-independent.
	if c.atlas_ledger.valid {
		cp.atlas.ledger = c.atlas_ledger.data.ledger
		cp.atlas.ledger_error = c.atlas_ledger.data.ledger_error
	}
	if c.atlas_mods.valid {
		cp.atlas.mods = c.atlas_mods.data.mods
		cp.atlas.mods_error = c.atlas_mods.data.mods_error
	}
	if c.atlas_proposals.valid {
		cp.atlas.notes_warning = c.atlas_proposals.data.notes_warning
		cp.atlas.dismissed = c.atlas_proposals.data.dismissed
		cp.atlas.proposals = c.atlas_proposals.data.proposals
		cp.atlas.proposals_error = c.atlas_proposals.data.proposals_error
		cp.atlas.managed_pending = c.atlas_proposals.data.managed_pending
		cp.atlas.adoptions = c.atlas_proposals.data.adoptions
		cp.atlas.adoptions_error = c.atlas_proposals.data.adoptions_error
	}
	if c.atlas_memory.valid {
		cp.atlas.memory = c.atlas_memory.data.memory
		cp.atlas.memory_error = c.atlas_memory.data.memory_error
	}
}

ui_cp_cache_free :: proc(c: ^Ui_Cp_Cache) {
	ui_cp_arenas_free(&c.harnesses.arenas)
	ui_cp_arenas_free(&c.catalog.arenas)
	ui_cp_arenas_free(&c.instructions.arenas)
	ui_cp_arenas_free(&c.applied.arenas)
	ui_cp_arenas_free(&c.grants.arenas)
	ui_cp_arenas_free(&c.settings_models.arenas)
	ui_cp_arenas_free(&c.settings_skills.arenas)
	ui_cp_arenas_free(&c.settings_profiles.arenas)
	ui_cp_arenas_free(&c.settings_overlays.arenas)
	ui_cp_arenas_free(&c.settings_plugins.arenas)
	ui_cp_arenas_free(&c.atlas_ledger.arenas)
	ui_cp_arenas_free(&c.atlas_mods.arenas)
	ui_cp_arenas_free(&c.atlas_proposals.arenas)
	ui_cp_arenas_free(&c.atlas_memory.arenas)
	c^ = {}
}

@(private = "file")
ui_cp_arena_owns :: proc(a: ^virtual.Arena, ptr: rawptr) -> bool {
	if ptr == nil do return true
	p := uintptr(ptr)
	for blk := a.curr_block; blk != nil; blk = blk.prev {
		lo := uintptr(blk.base)
		if p >= lo && p < lo + uintptr(blk.used) do return true
	}
	return false
}

@(private = "file")
ui_cp_slot_check :: proc(arenas: ^Ui_Cp_Arenas, valid: bool, gen: u64, rebuilds: int, name: string) -> string {
	if arenas.cur != 0 && arenas.cur != 1 do return fmt.tprintf("cp cache: %s invalid arena index %d", name, arenas.cur)
	if arenas.a[1 - arenas.cur].curr_block != nil do return fmt.tprintf("cp cache: %s inactive arena not destroyed", name)
	if valid && gen == 0 do return fmt.tprintf("cp cache: %s valid slot has gen 0", name)
	if !valid && rebuilds == 0 && arenas.a[arenas.cur].curr_block != nil do return fmt.tprintf("cp cache: %s invalid slot retains arena", name)
	return ""
}

// O(1) invariant verifier for Ui_Cp_Cache: checks arena buffer state, per-slot arena ownership,
// zero cross-part aliasing across all 14 arenas, zero mutation of immutable Harnesses base rows,
// and key/focus consistency. Returns "" when sound.
ui_cp_cache_check :: proc(c: ^Ui_Cp_Cache, cp: ^Ui_Control_Plane = nil) -> string {
	if why := ui_cp_slot_check(&c.harnesses.arenas, c.harnesses.valid, c.harnesses.gen, c.harnesses.rebuilds, "harnesses"); why != "" do return why
	if why := ui_cp_slot_check(&c.catalog.arenas, c.catalog.valid, c.catalog.gen, c.catalog.rebuilds, "catalog"); why != "" do return why
	if why := ui_cp_slot_check(&c.instructions.arenas, c.instructions.valid, c.instructions.gen, c.instructions.rebuilds, "instructions"); why != "" do return why
	if why := ui_cp_slot_check(&c.applied.arenas, c.applied.valid, c.applied.gen, c.applied.rebuilds, "applied"); why != "" do return why
	if why := ui_cp_slot_check(&c.grants.arenas, c.grants.valid, c.grants.gen, c.grants.rebuilds, "grants"); why != "" do return why
	if why := ui_cp_slot_check(&c.settings_models.arenas, c.settings_models.valid, c.settings_models.gen, c.settings_models.rebuilds, "settings_models"); why != "" do return why
	if why := ui_cp_slot_check(&c.settings_skills.arenas, c.settings_skills.valid, c.settings_skills.gen, c.settings_skills.rebuilds, "settings_skills"); why != "" do return why
	if why := ui_cp_slot_check(&c.settings_profiles.arenas, c.settings_profiles.valid, c.settings_profiles.gen, c.settings_profiles.rebuilds, "settings_profiles"); why != "" do return why
	if why := ui_cp_slot_check(&c.settings_overlays.arenas, c.settings_overlays.valid, c.settings_overlays.gen, c.settings_overlays.rebuilds, "settings_overlays"); why != "" do return why
	if why := ui_cp_slot_check(&c.settings_plugins.arenas, c.settings_plugins.valid, c.settings_plugins.gen, c.settings_plugins.rebuilds, "settings_plugins"); why != "" do return why
	if why := ui_cp_slot_check(&c.atlas_ledger.arenas, c.atlas_ledger.valid, c.atlas_ledger.gen, c.atlas_ledger.rebuilds, "atlas_ledger"); why != "" do return why
	if why := ui_cp_slot_check(&c.atlas_mods.arenas, c.atlas_mods.valid, c.atlas_mods.gen, c.atlas_mods.rebuilds, "atlas_mods"); why != "" do return why
	if why := ui_cp_slot_check(&c.atlas_proposals.arenas, c.atlas_proposals.valid, c.atlas_proposals.gen, c.atlas_proposals.rebuilds, "atlas_proposals"); why != "" do return why
	if why := ui_cp_slot_check(&c.atlas_memory.arenas, c.atlas_memory.valid, c.atlas_memory.gen, c.atlas_memory.rebuilds, "atlas_memory"); why != "" do return why

	// Zero cross-part arena aliasing: all active arena blocks are pairwise distinct.
	blocks := [14]^virtual.Memory_Block{
		c.harnesses.arenas.a[c.harnesses.arenas.cur].curr_block,
		c.catalog.arenas.a[c.catalog.arenas.cur].curr_block,
		c.instructions.arenas.a[c.instructions.arenas.cur].curr_block,
		c.applied.arenas.a[c.applied.arenas.cur].curr_block,
		c.grants.arenas.a[c.grants.arenas.cur].curr_block,
		c.settings_models.arenas.a[c.settings_models.arenas.cur].curr_block,
		c.settings_skills.arenas.a[c.settings_skills.arenas.cur].curr_block,
		c.settings_profiles.arenas.a[c.settings_profiles.arenas.cur].curr_block,
		c.settings_overlays.arenas.a[c.settings_overlays.arenas.cur].curr_block,
		c.settings_plugins.arenas.a[c.settings_plugins.arenas.cur].curr_block,
		c.atlas_ledger.arenas.a[c.atlas_ledger.arenas.cur].curr_block,
		c.atlas_mods.arenas.a[c.atlas_mods.arenas.cur].curr_block,
		c.atlas_proposals.arenas.a[c.atlas_proposals.arenas.cur].curr_block,
		c.atlas_memory.arenas.a[c.atlas_memory.arenas.cur].curr_block,
	}
	for i in 0 ..< len(blocks) {
		if blocks[i] == nil do continue
		for j in i + 1 ..< len(blocks) {
			if blocks[i] == blocks[j] do return fmt.tprintf("cp cache: slots %d and %d alias the same arena block", i, j)
		}
	}

	// Immutable harnesses invariants & arena ownership per valid slot.
	if c.harnesses.valid {
		ha := &c.harnesses.arenas.a[c.harnesses.arenas.cur]
		if len(c.harnesses.data.harnesses) != len(Harness) do return "cp cache: harnesses length mismatch"
		if !ui_cp_arena_owns(ha, raw_data(c.harnesses.data.harnesses)) do return "cp cache: harnesses slice outside harnesses arena"
		if c.harnesses.data.has_project != (c.harnesses.data.workspace != "") do return "cp cache: harnesses has_project/workspace mismatch"
		if len(c.harnesses.data.workspace) > 0 && !ui_cp_arena_owns(ha, raw_data(c.harnesses.data.workspace)) do return "cp cache: harnesses workspace outside harnesses arena"
		for h in c.harnesses.data.harnesses {
			if h.global_tools != {} || h.project_tools != {} || h.instruction_mode != "" do return "cp cache: harnesses base row mutated by another part"
			if len(h.accounts) > 0 {
				if !ui_cp_arena_owns(ha, raw_data(h.accounts)) do return "cp cache: harnesses accounts outside harnesses arena"
				for acc in h.accounts do if len(acc) > 0 && !ui_cp_arena_owns(ha, raw_data(acc)) do return "cp cache: harnesses account label outside harnesses arena"
			}
			if len(h.account_dirs) > 0 {
				if !ui_cp_arena_owns(ha, raw_data(h.account_dirs)) do return "cp cache: harnesses account_dirs outside harnesses arena"
				for ad in h.account_dirs do if len(ad) > 0 && !ui_cp_arena_owns(ha, raw_data(ad)) do return "cp cache: harnesses account_dir outside harnesses arena"
			}
			if len(h.projects) > 0 && !ui_cp_arena_owns(ha, raw_data(h.projects)) do return "cp cache: harnesses projects outside harnesses arena"
		}
	}
	if c.catalog.valid {
		ca := &c.catalog.arenas.a[c.catalog.arenas.cur]
		if len(c.catalog.data.tools) > 0 && !ui_cp_arena_owns(ca, raw_data(c.catalog.data.tools)) do return "cp cache: catalog tools outside catalog arena"
		if len(c.catalog.data.workspaces) > 0 && !ui_cp_arena_owns(ca, raw_data(c.catalog.data.workspaces)) do return "cp cache: catalog workspaces outside catalog arena"
		for w in c.catalog.data.workspaces {
			if len(w.label) > 0 && !ui_cp_arena_owns(ca, raw_data(w.label)) do return "cp cache: catalog workspace label outside catalog arena"
		}
		if len(c.catalog.data.compare) > 0 {
			if !ui_cp_arena_owns(ca, raw_data(c.catalog.data.compare)) do return "cp cache: catalog compare slice outside catalog arena"
			for cmp in c.catalog.data.compare {
				if len(cmp.cells) > 0 && !ui_cp_arena_owns(ca, raw_data(cmp.cells)) do return "cp cache: catalog compare cells outside catalog arena"
			}
		}
		if len(c.catalog.data.links) > 0 && !ui_cp_arena_owns(ca, raw_data(c.catalog.data.links)) do return "cp cache: catalog links outside catalog arena"
		for l in c.catalog.data.links {
			if len(l.label) > 0 && !ui_cp_arena_owns(ca, raw_data(l.label)) do return "cp cache: catalog link label outside catalog arena"
		}
	}
	if c.instructions.valid {
		ia := &c.instructions.arenas.a[c.instructions.arenas.cur]
		if len(c.instructions.data.shared_path) > 0 && !ui_cp_arena_owns(ia, raw_data(c.instructions.data.shared_path)) do return "cp cache: instructions shared_path outside instructions arena"
		if len(c.instructions.data.plans) > 0 && !ui_cp_arena_owns(ia, raw_data(c.instructions.data.plans)) do return "cp cache: instructions plans outside instructions arena"
		for p in c.instructions.data.plans {
			if len(p.plan.workspace) > 0 && !ui_cp_arena_owns(ia, raw_data(p.plan.workspace)) do return "cp cache: instructions plan.workspace outside instructions arena"
			if len(p.destination) > 0 && !ui_cp_arena_owns(ia, raw_data(p.destination)) do return "cp cache: instructions destination outside instructions arena"
			if len(p.plan.managed_text) > 0 && !ui_cp_arena_owns(ia, raw_data(p.plan.managed_text)) do return "cp cache: instructions managed_text outside instructions arena"
			if len(p.plan.managed_digest) > 0 && !ui_cp_arena_owns(ia, raw_data(p.plan.managed_digest)) do return "cp cache: instructions managed_digest outside instructions arena"
			if len(p.plan.layers) > 0 && !ui_cp_arena_owns(ia, raw_data(p.plan.layers)) do return "cp cache: instructions layers outside instructions arena"
			for l in p.plan.layers {
				if len(l.path) > 0 && !ui_cp_arena_owns(ia, raw_data(l.path)) do return "cp cache: instructions layer path outside instructions arena"
			}
		}
	}
	if c.applied.valid && len(c.applied.data.applied) > 0 && !ui_cp_arena_owns(&c.applied.arenas.a[c.applied.arenas.cur], raw_data(c.applied.data.applied)) do return "cp cache: applied string outside applied arena"
	if c.grants.valid && len(c.grants.data.grants) > 0 && !ui_cp_arena_owns(&c.grants.arenas.a[c.grants.arenas.cur], raw_data(c.grants.data.grants)) do return "cp cache: grants slice outside grants arena"
	if c.settings_models.valid && len(c.settings_models.data.models) > 0 {
		ma := &c.settings_models.arenas.a[c.settings_models.arenas.cur]
		if !ui_cp_arena_owns(ma, raw_data(c.settings_models.data.models)) do return "cp cache: models slice outside settings_models arena"
		for m in c.settings_models.data.models {
			if len(m.id) > 0 && !ui_cp_arena_owns(ma, raw_data(m.id)) do return "cp cache: model id outside settings_models arena"
		}
	}
	if c.settings_skills.valid {
		sa := &c.settings_skills.arenas.a[c.settings_skills.arenas.cur]
		if len(c.settings_skills.data.skills.deckhand_skills) > 0 && !ui_cp_arena_owns(sa, raw_data(c.settings_skills.data.skills.deckhand_skills)) do return "cp cache: skills slice outside settings_skills arena"
		if len(c.settings_skills.data.memory_projects) > 0 && !ui_cp_arena_owns(sa, raw_data(c.settings_skills.data.memory_projects)) do return "cp cache: memory_projects slice outside settings_skills arena"
	}
	if c.settings_profiles.valid && len(c.settings_profiles.data.profiles.profiles) > 0 && !ui_cp_arena_owns(&c.settings_profiles.arenas.a[c.settings_profiles.arenas.cur], raw_data(c.settings_profiles.data.profiles.profiles)) do return "cp cache: profiles slice outside settings_profiles arena"
	if c.settings_overlays.valid && len(c.settings_overlays.data.overlays) > 0 && !ui_cp_arena_owns(&c.settings_overlays.arenas.a[c.settings_overlays.arenas.cur], raw_data(c.settings_overlays.data.overlays)) do return "cp cache: overlays slice outside settings_overlays arena"
	if c.settings_plugins.valid && len(c.settings_plugins.data.plugins) > 0 && !ui_cp_arena_owns(&c.settings_plugins.arenas.a[c.settings_plugins.arenas.cur], raw_data(c.settings_plugins.data.plugins)) do return "cp cache: plugins slice outside settings_plugins arena"
	if c.settings_plugins.valid && len(c.settings_plugins.data.mcp) > 0 && !ui_cp_arena_owns(&c.settings_plugins.arenas.a[c.settings_plugins.arenas.cur], raw_data(c.settings_plugins.data.mcp)) do return "cp cache: mcp slice outside settings_plugins arena"
	if c.atlas_ledger.valid && len(c.atlas_ledger.data.ledger.changes) > 0 && !ui_cp_arena_owns(&c.atlas_ledger.arenas.a[c.atlas_ledger.arenas.cur], raw_data(c.atlas_ledger.data.ledger.changes)) do return "cp cache: ledger slice outside atlas_ledger arena"
	if c.atlas_mods.valid && len(c.atlas_mods.data.mods.mods) > 0 && !ui_cp_arena_owns(&c.atlas_mods.arenas.a[c.atlas_mods.arenas.cur], raw_data(c.atlas_mods.data.mods.mods)) do return "cp cache: mods slice outside atlas_mods arena"
	if c.atlas_proposals.valid && len(c.atlas_proposals.data.proposals.proposals) > 0 && !ui_cp_arena_owns(&c.atlas_proposals.arenas.a[c.atlas_proposals.arenas.cur], raw_data(c.atlas_proposals.data.proposals.proposals)) do return "cp cache: proposals slice outside atlas_proposals arena"
	if c.atlas_memory.valid && len(c.atlas_memory.data.memory.items) > 0 && !ui_cp_arena_owns(&c.atlas_memory.arenas.a[c.atlas_memory.arenas.cur], raw_data(c.atlas_memory.data.memory.items)) do return "cp cache: memory slice outside atlas_memory arena"

	// Key & focus consistency.
	if !c.missed && c.miss_parts != {} do return "cp cache: miss_parts non-empty while not missed"
	if !c.loading {
		if c.harnesses.valid && c.catalog.valid && c.harnesses.key.project != c.catalog.key.project do return "cp cache: harnesses/catalog project mismatch"
		if c.catalog.valid && c.instructions.valid && c.catalog.key.project != c.instructions.key.project do return "cp cache: catalog/instructions project mismatch"
		if c.applied.valid && (c.applied.key.catalog_gen != c.catalog.gen || c.applied.key.instructions_gen != c.instructions.gen) do return "cp cache: applied gen mismatch"
	}

	// Assembled cp checks: zero aliasing with base harnesses and accurate merge.
	if cp != nil && c.atlas_proposals.valid && cp.atlas.managed_pending != c.atlas_proposals.data.managed_pending do return "cp cache: stale managed Inbox count"
	if cp != nil && len(cp.harnesses) > 0 {
		if raw_data(cp.harnesses) != &c.merged_harnesses[0] do return "cp cache: assembled harnesses does not point to merged_harnesses"
		if len(c.harnesses.data.harnesses) > 0 && raw_data(cp.harnesses) == raw_data(c.harnesses.data.harnesses) do return "cp cache: assembled harnesses aliases base harnesses slice"
		if !c.loading && c.harnesses.valid {
			for h in Harness {
				want_g := c.catalog.valid ? c.catalog.data.global_tools[h] : {}
				want_p := c.catalog.valid ? c.catalog.data.project_tools[h] : {}
				want_m := c.instructions.valid ? c.instructions.data.instruction_modes[h] : ""
				got := cp.harnesses[int(h)]
				if got.global_tools != want_g || got.project_tools != want_p || got.instruction_mode != want_m do return "cp cache: assembled harnesses merge mismatch"
			}
		}
	}
	return ""
}

// The snapshot now (temp). Reads the stores; never writes one. atlas = false: Atlas's lists stay
// empty (the supervisor reads them apart: ui_control_plane_gather_atlas). settings = false: the
// heavy Settings/Tools disk inventory stays empty (the supervisor reads it on demand:
// ui_control_plane_gather_settings).
ui_control_plane_gather :: proc(atlas := true, settings := true) -> (cp: Ui_Control_Plane) {
	misses := fsnap_misses()
	cp.gathered = true
	project, harness := ui_control_plane_focus(&state)
	eff_project: u64
	workspace := ""
	has_project := false
	if project != 0 {
		if ws, err := catalog_workspace_key(project); err == "" && ws != "" {
			eff_project, workspace, has_project = project, ws, true
		}
	}
	hp := ui_cp_gather_harnesses(project, eff_project, workspace, has_project)
	cp.project_harnesses_invalid = hp.project_harnesses_invalid
	cp.pi_extensions, cp.pi_extras = hp.pi_extensions, hp.pi_extras
	cp.undo_change, cp.undo_area, cp.undo_project = ui_control_plane_undo.change_id, ui_control_plane_undo.area, ui_control_plane_undo.project_id
	cp.focus_project, cp.project, cp.workspace, cp.has_project, cp.harness = project, hp.project, hp.workspace, hp.has_project, harness

	cat := ui_cp_gather_catalog(eff_project, workspace, has_project, harness, ui_cp_wants_assignments())
	ins := ui_cp_gather_instructions(workspace, has_project)

	// Merge catalog tool counts and instruction modes into a fresh slice (never mutate hp.harnesses).
	merged := make([]Ui_Cp_Harness, len(hp.harnesses), context.temp_allocator)
	for h in Harness {
		x := hp.harnesses[int(h)]
		x.global_tools = cat.global_tools[h]
		x.project_tools = cat.project_tools[h]
		x.instruction_mode = ins.instruction_modes[h]
		merged[int(h)] = x
	}
	cp.harnesses = merged
	cp.tools, cp.assignments, cp.catalog_error = cat.tools, cat.assignments, cat.catalog_error
	cp.managed_only_default, cp.managed_only_here, cp.managed_only_effective = cat.managed_only_default, cat.managed_only_here, cat.managed_only_effective
	cp.workspaces, cp.compare, cp.templates, cp.links, cp.templates_error = cat.workspaces, cat.compare, cat.templates, cat.links, cat.templates_error
	cp.shared_path, cp.project_files_present, cp.plans, cp.unsupported = ins.shared_path, ins.project_files_present, ins.plans, ins.unsupported

	// a miss drops this gather (fsnap.odin): the parts after it would only read the disk again
	if fsnap_misses() != misses do return cp
	cp.applied = ui_cp_gather_applied(&cp).applied
	gp := ui_cp_gather_grants()
	cp.grants, cp.groups, cp.propose_only, cp.grants_error = gp.grants, gp.groups, gp.propose_only, gp.grants_error
	if settings do ui_cp_settings(&cp)
	if atlas do ui_cp_atlas(&cp.atlas)
	return
}

// Heavy Settings & Tool Library inventory (temp): skills, subagent profiles, harness
// overlays, plugins, MCP servers and pi models. Gathered on demand by the supervisor.
ui_control_plane_gather_settings :: proc(project: u64) -> (s: Ui_Cp_Settings) {
	tmp := Ui_Control_Plane{project = project}
	ui_cp_settings(&tmp)
	s = {
		memory_projects = tmp.memory_projects,
		models   = tmp.models,
		plugins  = tmp.plugins,
		mcp      = tmp.mcp,
		skills   = tmp.skills,
		profiles = tmp.profiles,
		overlays = tmp.overlays,
	}
	return
}

ui_cp_apply_settings :: proc(cp: ^Ui_Control_Plane, s: Ui_Cp_Settings) {
	cp.memory_projects = s.memory_projects
	cp.models   = s.models
	cp.plugins  = s.plugins
	cp.mcp      = s.mcp
	cp.skills   = s.skills
	cp.profiles = s.profiles
	cp.overlays = s.overlays
}

// Atlas's lists now (temp): what ui_control_plane_gather reads of them.
ui_control_plane_gather_atlas :: proc() -> (a: Ui_Cp_Atlas) {
	ui_cp_atlas(&a)
	return
}

// What the gather reads of the focus: the current session's project and its focused agent tab's
// harness ("" for another kind of tab). A switch between tabs that keeps both reads nothing new.
ui_control_plane_focus :: proc(s: ^State) -> (project: u64, harness: string) {
	for &os_ in s.open_sessions {
		if os_.id != s.current_session do continue
		project = os_.project_id
		if t := session_work_tab(&os_); t != nil {
			#partial switch _ in t.kind {
			case Pi_Tab, Agent_Tab:
				harness = enum_wire_name(tab_harness(t^))
			}
		}
		return
	}
	if !s.files.standalone do project = s.selected_project
	return
}

@(private = "package")
ui_cp_gather_harnesses :: proc(focus_project, project: u64, workspace: string, has_project: bool) -> (out: Ui_Cp_Harnesses_Part) {
	out.harnesses, out.project_harnesses_invalid = ui_cp_harnesses(find_project(focus_project))
	{
		frame_io_part("pi extensions")
		out.pi_extensions = pi_integration_optional(out.harnesses[int(Harness.Pi)].version)
		out.pi_extras = pi_reload_extras()
	}
	out.project = project
	out.has_project = has_project
	if has_project && workspace != "" do out.workspace = strings.clone(workspace, context.temp_allocator)
	return
}

@(private = "file")
ui_cp_harnesses :: proc(project: ^Project) -> ([]Ui_Cp_Harness, bool) {
	frame_io_part("harnesses") // frame_io.odin
	out := make([]Ui_Cp_Harness, len(Harness), context.temp_allocator)
	file, _, err := project_harness_load()
	for h in Harness {
		x := &out[int(h)]
		x.id = enum_wire_name(h)
		args := harness_default_args(h)
		count, model, thinking := harness_flag_summary(h, args)
		x.flag_count = count
		options := harness_options(h, args)
		flags := flags_join(options)
		flag_count, _, _ := harness_flag_summary(h, options)
		x.name = x.id
		for a in harness_adapters() do if a.id == x.id do x.name = a.name
		for it in state.live.checklist {
			r, ok := harness_row(it.id)
			if !ok || r.harness != h || r.kind != .Harness do continue
			x.state, x.version, x.installed = enum_wire_name(it.state), strings.clone(it.version, context.temp_allocator), it.state != .Missing
		}
		for it in harness_items {
			r := HARNESS_MANIFEST[it.row]
			if r.harness != h || r.kind != .Harness do continue
			x.state = enum_wire_name(it.state)
			x.version = strings.clone(it.version, context.temp_allocator)
			x.installed = it.state != .Missing
			if it.state == .Too_Old do x.update_command, x.update_note = strings.clone(it.command, context.temp_allocator), strings.clone(it.note, context.temp_allocator)
			break
		}
		// The local replica does not receive the hub checklist. Use the same
		// binary/manifest facts without launching a login or update command. Nor can a checklist
		// made while the login shell was asked (unchecked) say what it answered since.
		lookup := harness_lookup_state(h) // read once: an answer that comes meanwhile moves these rows again
		if x.state == "" || x.state == "unchecked" && (lookup == .Found || lookup == .Missing) {
			bin, found := harness_installed(h)
			x.installed = found
			x.state = found ? "ok" : "missing"
			if found {
				x.version = strings.clone(harness_version_of(h, bin), context.temp_allocator)
				if h == .Pi && x.version == "" do x.version = strings.clone(state.reload.pi_version, context.temp_allocator)
				for row in HARNESS_MANIFEST do if row.harness == h && row.kind == .Harness {
					min_version := harness_effective_row(row).min_version
					if x.version != "" && min_version != "" && harness_version_below(x.version, min_version) do x.state = "too_old"
					break
				}
			}
		}
		x.pending = lookup == .Asking || harness_lookup_state(h) == .Asking // (harness_installed may have asked just now)
		if h == .Codex do x.signed_out = codex_login_state() == .Signed_Out
		accts: []Claude_Account
		if h == .Agy do x.agy_accounts = agy_accounts()
		if h == .Claude || h == .Codex || h == .Agy {
			accts = claude_accounts(h)
			x.accounts = make([]string, len(accts), context.temp_allocator)
			x.account_dirs = make([]string, len(accts), context.temp_allocator)
			if h == .Codex do x.codex_login = make([]Codex_Login, len(accts), context.temp_allocator)
			for a, i in accts {
				dir := strings.clone(a.dir, context.temp_allocator)
				lbl := strings.clone(a.label, context.temp_allocator)
				x.account_dirs[i], x.accounts[i] = dir, lbl
				if a.chosen do x.chosen, x.chosen_dir = lbl, dir
				if a.default do x.shell_account = lbl
				if h == .Codex do x.codex_login[i] = codex_login_state(a.dir)
			}
		}
		rows := make([dynamic]Ui_Cp_Harness_Project, context.temp_allocator)
		for &p in state.projects {
			if p.machine != 0 || p.missing || p.cwd == "" do continue
			choice := project_harness_choice(file.choices[:], p.cwd, h)
			pick, source, history := claude_account_selection(&p, h, accts, choice.account)
			if project != nil && p.id == project.id do x.launch_account, x.project_account = pick.label, history
			if p.group != .Projects do continue
			row := Ui_Cp_Harness_Project{project_id = p.id, account = pick.label, account_source = source,
				model = model, thinking = thinking, flags = flags, flag_count = flag_count,
				model_source = model != "" ? "global" : "harness", thinking_source = thinking != "" ? "global" : "harness",
				flags_source = flags != "" ? "global" : "harness"}
			if choice.model != "" do row.model, row.model_source = choice.model, "project"
			if choice.thinking != "" do row.thinking, row.thinking_source = choice.thinking, "project"
			if choice.flags != "" {
				row.flags, row.flags_source = choice.flags, "project"
				words, _ := flags_split(row.flags)
				row.flag_count, _, _ = harness_flag_summary(h, words)
			}
			append(&rows, row)
		}
		x.projects = rows[:]
	}
	return out, err != ""
}

@(private = "package")
ui_cp_gather_catalog :: proc(project: u64, workspace: string, has_project: bool, harness: string, assignments: bool) -> (out: Ui_Cp_Catalog_Part) {
	_ = project
	frame_io_part("catalog") // frame_io.odin
	out.assignments = assignments
	// catalog_observed copies the digest under its own guard on the same mutex.
	obs, has_tab := catalog_observed(workspace, harness)
	w08_lock()
	defer w08_unlock()
	f, _, _, err := catalog_load()
	if err != "" {
		out.catalog_error = err
		return
	}
	out.managed_only_default = f.managed_only
	if has_project {
		out.managed_only_here = catalog_workspace_managed_only(&f, workspace)
		out.managed_only_effective = catalog_managed_only_effective(&f, workspace, harness)
	} else {
		out.managed_only_here = .Inherit
		out.managed_only_effective = f.managed_only
	}
	tf, _, _, terr := templates_load()
	out.templates_error = terr
	// The inspector needs local definitions only from the focused checkout.
	// Native prompt folders come strictly from the on-demand discovery cache (zero disk I/O).
	defs := catalog_defs(&f, out.assignments ? "" : workspace, global_only = !out.assignments && workspace == "", use_discovery_cache = true)
	gctx := Catalog_Context{}
	pctx := Catalog_Context{workspace, harness, ""}
	// Resolve scope once, not once per harness. The digest reuses the same
	// resolutions instead of repeating scope checks for every definition.
	active := make([dynamic]string, context.temp_allocator)
	caps := harness_caps_rows()
	rows := catalog_rows(defs, workspace)
	roots := make(map[string]string, context.temp_allocator)
	tools := make([]Ui_Cp_Tool, len(rows), context.temp_allocator)
	for &d, i in rows {
		t := &tools[i]
		t.name, t.owner, t.origin, t.version = d.name, d.owner, d.origin, d.version
		t.local, t.locked = d.project != "", d.locked
		t.global = catalog_resolve(&f, defs, gctx, d.id)
		if d.kind == "prompts" {
			_, t.found_by_harness = harness_adapter_find(d.owner)
		}
		t.all, _ = catalog_global_on(&f, &d)
		if t.local do t.all = false
		here := false
		if has_project {
			t.project = catalog_resolve(&f, defs, pctx, d.id, roots = &roots)
			if t.project.on do append(&active, d.id)
			here = t.project.on
			// A target rejected before scope evaluation can still be on for
			// another harness. Ask the resolver for the workspace choice alone.
			if t.project.source == .Unsupported || t.project.source == .External {
				here = catalog_resolve(&f, defs, {workspace = workspace}, d.id, roots = &roots).on
			}
		}
		kind, ok := cap_kind_parse(d.kind)
		if !ok || (!here && !t.global.on) do continue
		for row in caps {
			if row.kind != kind || row.ops & {.Local_Activate, .Session_Select} == {} || !catalog_targets_harness(d, row.harness) do continue
			for h in Harness do if enum_wire_name(h) == row.harness {
				if t.global.on do out.global_tools[h][kind] += 1
				if here do out.project_tools[h][kind] += 1
			}
		}
	}
	if has_project {
		digest := catalog_digest_ids(active[:], out.managed_only_effective, catalog_managed_only_tracks_default(harness) && out.managed_only_default)
		for &t in tools do catalog_runtime(&t.project, pctx, digest, obs, has_tab)
	}
	out.tools = tools
	links: []Template_Link
	if terr == "" do links = tf.links[:]
	keys := make([dynamic]string, context.temp_allocator)
	seen := make(map[string]bool, context.temp_allocator)
	if out.assignments {
		append(&keys, ..catalog_known_workspaces(&f, links))
		for k in keys do seen[k] = true
	}
	projects := make(map[string]^Project, context.temp_allocator)
	project_count := 0
	for &p in state.projects {
		if p.machine != 0 || p.missing || p.cwd == "" do continue
		key, _ := filepath.clean(p.cwd, context.temp_allocator)
		if key in projects do continue
		projects[key] = &p
		if p.temp do continue
		project_count += 1
		if !seen[key] do append(&keys, key)
	}
	bases := project_display_bases()
	if out.assignments {
		out.workspaces = make([]Ui_Cp_Workspace, len(keys), context.temp_allocator)
		for k, i in keys {
			w := &out.workspaces[i]
			w.key = k
			if p := projects[k]; p != nil do w.project, w.label = p.id, strings.clone(project_display_cached(p^, bases), context.temp_allocator)
		}
		out.compare = make([]Ui_Cp_Compare, len(rows), context.temp_allocator)
	}
	// Keep local shadows alongside their global definition, in lookup order.
	by_id := make(map[string][dynamic]Tool_Def, context.temp_allocator)
	for d in defs {
		if d.id not_in by_id do by_id[d.id] = make([dynamic]Tool_Def, 0, 1, context.temp_allocator)
		append(&by_id[d.id], d)
	}
	for &d, i in rows {
		t := &tools[i]
		t.of = project_count
		choices := by_id[d.id][:]
		if out.assignments {
			out.compare[i] = {id = d.id, global_on = t.global.on, cells = make([]Ui_Cp_Cell, len(keys), context.temp_allocator)}
			t.projects = make([]Ui_Cp_Assignment, project_count, context.temp_allocator)
		} else if len(choices) == 1 && !t.local && len(d.projects) == 0 {
			// Most shared tools have no workspace choices. Count only exceptions.
			if t.global.on do t.on = project_count
			if d.locked || t.global.source == .Restricted do continue
			for &w in f.workspaces {
				if p := projects[w.key]; p == nil || p.temp do continue
				if e, _ := catalog_entry(&w.tools, d.id); e != nil {
					r := catalog_resolve(&f, choices, {workspace = w.key}, d.id, explain = false)
					t.on += int(r.on) - int(t.global.on)
				}
			}
			continue
		}
		n := 0
		for k, j in keys {
			r := catalog_resolve(&f, choices, {workspace = k}, d.id, explain = false, roots = &roots)
			if out.assignments {
				c := &out.compare[i]
				c.cells[j] = {r.on, r.source}
				if r.on != c.global_on do c.differs = true
			}
			if proj := projects[k]; proj == nil || proj.temp do continue
			if r.on do t.on += 1
			if !out.assignments do continue
			p := &t.projects[n]
			n += 1
			p.ws, p.set, p.on = j, r.activation.workspace, r.on
			if r.source == .Restricted || r.source == .Missing {
				p.set, _ = catalog_workspace_choice(&f, k, d.id)
				p.why = r.reason
			} else if r.source == .Lock && !r.on do p.why = r.reason
		}
	}
	if terr != "" do return
	out.templates = tf.templates[:]
	out.links = make([]Ui_Cp_Link, len(tf.links), context.temp_allocator)
	for &l, i in tf.links {
		x := &out.links[i]
		x.link = l
		if p := projects[l.project_id]; p != nil do x.project, x.label = p.id, strings.clone(project_display_cached(p^, bases), context.temp_allocator)
		if t := template_find(&tf, l.template_id); t != nil do x.preview = template_preview_sync(&f, defs, t, &l)
	}
	return
}

// Compatibility wrapper for direct callers/tests that populate an uncached Ui_Control_Plane.
@(private = "package")
ui_cp_catalog :: proc(cp: ^Ui_Control_Plane) {
	cat := ui_cp_gather_catalog(cp.project, cp.workspace, cp.has_project, cp.harness, ui_cp_wants_assignments())
	cp.tools, cp.assignments, cp.catalog_error = cat.tools, cat.assignments, cat.catalog_error
	cp.managed_only_default, cp.managed_only_here, cp.managed_only_effective = cat.managed_only_default, cat.managed_only_here, cat.managed_only_effective
	cp.workspaces, cp.compare, cp.templates, cp.links, cp.templates_error = cat.workspaces, cat.compare, cat.templates, cat.links, cat.templates_error
	for &h in cp.harnesses {
		for k in Harness do if h.id == enum_wire_name(k) {
			h.global_tools = cat.global_tools[k]
			h.project_tools = cat.project_tools[k]
		}
	}
}

@(private = "package")
PROJECT_INSTRUCTION_FILES := [2]string{"AGENTS.md", "CLAUDE.md"}

@(private = "package")
ui_cp_gather_instructions :: proc(workspace: string, has_project: bool) -> (out: Ui_Cp_Instructions_Part) {
	frame_io_part("instructions") // frame_io.odin
	if has_project do for name, i in PROJECT_INSTRUCTION_FILES {
		out.project_files_present[i] = path_kind(fmt.tprintf("%s/%s", strings.trim_right(workspace, "/"), name)) == .File
	}
	// Document Service keys use the physical notes root (e.g. /private/tmp).
	// Keep the exact file below it, including when AGENTS.md doesn't exist yet.
	root := strings.trim_right(memory_notes_root_dir(context.temp_allocator), "/")
	real := root
	if root != "" do real = library_notes_real_root(root)
	if idir := rule_instructions_dir(); idir != "" {
		out.shared_path = strings.concatenate({idir, "/AGENTS.md"}, context.temp_allocator)
		if real != "" && real != root && within(out.shared_path, root) {
			out.shared_path = strings.concatenate({real, strings.trim_prefix(out.shared_path, root)}, context.temp_allocator)
		}
	}
	plans := make([dynamic]Ui_Cp_Plan, context.temp_allocator)
	skipped := make([dynamic]string, context.temp_allocator)
	w08_lock()
	ev := instruction_evidence_load()
	w08_unlock()
	project_src: Instruction_Source
	if has_project && workspace != "" {
		project_src = instruction_read_source(fmt.tprintf("%s/AGENTS.md", workspace))
	}
	// Native instructions & workspace a.native_files come strictly from the on-demand
	// discovery cache (zero disk I/O on .Sessions; populated by background worker on demand).
	cached_natives, cached_ws_files, have_ws := discovery_cached_instructions(workspace, has_project)
	for a in harness_adapters() {
		input := instruction_plan_input_cached(a, workspace, project_src, cached_natives, cached_ws_files, have_ws)
		p, perr := instruction_plan_resolve(input)
		if perr != "" {
			append(&skipped, a.id)
			continue
		}
		if real != "" && real != root do for &l in p.layers {
			if within(l.path, root) do l.path = strings.concatenate({real, strings.trim_prefix(l.path, root)}, context.temp_allocator)
		}
		for h in Harness do if enum_wire_name(h) == a.id do out.instruction_modes[h] = INSTRUCTION_OVERRIDE_MODE_NAMES[input.addition_mode]
		x := Ui_Cp_Plan{plan = p, evidence = "none", destination = instruction_plan_destination(p.harness, workspace)}
		if e, _ := instruction_evidence_find(&ev, p.harness, workspace); e != nil {
			fresh, why := instruction_evidence_check(e^)
			x.evidence = fresh && e.digest == p.managed_digest ? "fresh" : "stale"
			if fresh && e.digest != p.managed_digest do why = "the plan changed since it was applied"
			x.reason, x.change_id = why, e.change_id
		}
		append(&plans, x)
	}
	out.plans, out.unsupported = plans[:], skipped[:]
	return
}

// Compatibility wrapper for direct callers/tests that populate an uncached Ui_Control_Plane.
@(private = "package")
ui_cp_instructions :: proc(cp: ^Ui_Control_Plane) {
	ins := ui_cp_gather_instructions(cp.workspace, cp.has_project)
	cp.shared_path, cp.project_files_present, cp.plans, cp.unsupported = ins.shared_path, ins.project_files_present, ins.plans, ins.unsupported
	for &h in cp.harnesses {
		for k in Harness do if h.id == enum_wire_name(k) {
			h.instruction_mode = ins.instruction_modes[k]
		}
	}
}

@(private = "package")
ui_cp_gather_applied :: proc(cp: ^Ui_Control_Plane) -> (out: Ui_Cp_Applied_Part) {
	frame_io_part("applied")
	out.applied = uv_applied_evidence(cp)
	return
}

@(private = "package")
ui_cp_gather_grants :: proc() -> (out: Ui_Cp_Grants_Part) {
	frame_io_part("grants") // frame_io.odin
	out.grants, out.groups, out.propose_only, out.grants_error = delegation_view_snapshot()
	return
}

@(private = "package")
ui_cp_gather_atlas_ledger :: proc() -> (out: Ui_Cp_Atlas_Ledger_Part) {
	frame_io_part("atlas") // frame_io.odin
	// the changes only: never every entry's prev_snapshot, which the Ship's Log does not show
	out.ledger = ledger_list_collect(nil, UI_CP_LEDGER_LIMIT, include_entries = false, prev_snapshot = false)
	out.ledger_error = ""
	return
}

@(private = "package")
ui_cp_gather_atlas_mods :: proc() -> (out: Ui_Cp_Atlas_Mods_Part) {
	frame_io_part("atlas") // frame_io.odin
	// the mods live in the core, which sends its list (the control_plane section); a window gathering its own
	// (an older core) has none in its process
	if replica_process do out.mods_error = "Update Deckhand's core to list its mods here"
	else {
		out.mods = mod_list_collect()
		out.mods_error = ""
	}
	return
}

@(private = "package")
ui_cp_gather_atlas_proposals :: proc() -> (out: Ui_Cp_Atlas_Proposals_Part) {
	frame_io_part("atlas") // frame_io.odin
	out.notes_warning = agent_prompt_warning()
	out.dismissed, _ = rejection_list_collect()
	out.proposals, out.proposals_error = proposal_list_collect()
	// Bridge is visible without Settings. Mirror the Atlas page's reviews using only
	// managed records, never skills_inventory_collect's native discovery.
	records, err := skills_list_records()
	if err == "" && len(records) > 0 {
		manifests: map[string]Skill_Asset_Manifest
		{
			sync.guard(&skills_mu)
			manifests = skills_asset_manifests_load_locked()
		}
		for &rec in records {
			if rec.effective_status == "archived" do continue
			if rec.effective_status == "draft" do out.managed_pending += 1
			assets := skill_assets_status_locked(rec.meta.name, filepath.dir(rec.abs_path), rec.meta.created_by, manifests)
			if assets.has_assets && (!assets.trusted || assets.dirty) do out.managed_pending += 1
		}
	}
	for x in harness_overlay_list_collect() do if x.status == "pending" do out.managed_pending += 1
	out.adoptions = adoption_list_collect()
	out.adoptions_error = ""
	return
}

@(private = "package")
ui_cp_gather_atlas_memory :: proc() -> (out: Ui_Cp_Atlas_Memory_Part) {
	frame_io_part("atlas") // frame_io.odin
	out.memory, out.memory_error = memory_list_collect(limit = UI_CP_MEMORY_LIMIT)
	return
}

// Atlas's lists as this Mac's user reads them (the commands' own projections: redacted where
// they redact). Reads only.
@(private = "file")
ui_cp_atlas :: proc(a: ^Ui_Cp_Atlas) {
	p := ui_cp_gather_atlas_proposals()
	l := ui_cp_gather_atlas_ledger()
	m := ui_cp_gather_atlas_mods()
	mem_p := ui_cp_gather_atlas_memory()
	a.notes_warning = p.notes_warning
	a.dismissed = p.dismissed
	a.proposals, a.proposals_error = p.proposals, p.proposals_error
	a.managed_pending = p.managed_pending
	a.ledger, a.ledger_error = l.ledger, l.ledger_error
	a.adoptions, a.adoptions_error = p.adoptions, p.adoptions_error
	a.mods, a.mods_error = m.mods, m.mods_error
	a.memory, a.memory_error = mem_p.memory, mem_p.memory_error
}

@(private = "package")
ui_cp_gather_settings_models :: proc() -> (out: Ui_Cp_Settings_Models_Part) {
	frame_io_part("settings") // frame_io.odin
	if settings_focus(state.focus_widget) || state.focus_widget == "setup" {
		pi_models_refresh()
	}
	out.models = pi_models_snapshot()
	return
}

@(private = "package")
ui_cp_gather_settings_skills :: proc(project: u64) -> (out: Ui_Cp_Settings_Skills_Part) {
	frame_io_part("settings") // frame_io.odin
	out.skills, _ = skills_inventory_collect(Skills_Inventory{project_id = project}, Caller{kind = .UI}, use_discovery_cache = true)
	// Resolve roots in the settings gather, never in a view projection. A worktree
	// alias of a listed root must not get a second, apparently independent switch.
	if own := memory_link_root(find_project(project)); own != "" {
		linked := make(map[string]bool, context.temp_allocator)
		seen := make(map[string]bool, context.temp_allocator)
		for edge in state.settings.memory_project_links {
			if peer := memory_link_peer(edge, own); peer != "" do linked[peer] = true
		}
		projects := make([dynamic]Ui_Cp_Memory_Project, context.temp_allocator)
		for &p in state.projects {
			root := memory_link_root(&p)
			if root == "" || root == own || seen[root] do continue
			seen[root] = true
			append(&projects, Ui_Cp_Memory_Project{p.id, linked[root]})
		}
		out.memory_projects = projects[:]
	}
	return
}

@(private = "package")
ui_cp_gather_settings_profiles :: proc() -> (out: Ui_Cp_Settings_Profiles_Part) {
	frame_io_part("settings") // frame_io.odin
	out.profiles, _ = subagent_profiles_collect(Caller{kind = .UI}, use_discovery_cache = true)
	// Skills and project profiles already have physical paths. Pin the global
	// profiles to the same root as the writer, even before a built-in exists.
	// Resolve only the root: links below it must still fail the no-follow checks.
	root := memory_notes_root_dir()
	if real := library_notes_real_root(root); real != "" && real != root {
		for &x in out.profiles.profiles do if x.scope_kind == "global" && x.path != "" {
			x.path = strings.concatenate({real, strings.trim_prefix(x.path, root)}, context.temp_allocator)
		}
	}
	return
}

@(private = "package")
ui_cp_gather_settings_overlays :: proc() -> (out: Ui_Cp_Settings_Overlays_Part) {
	frame_io_part("settings") // frame_io.odin
	out.overlays = harness_overlay_list_collect()
	return
}

@(private = "package")
ui_cp_gather_settings_plugins :: proc() -> (out: Ui_Cp_Settings_Plugins_Part) {
	frame_io_part("settings") // frame_io.odin
	if settings_focus(state.focus_widget) || state.focus_widget == "setup" {
		claude_lists_want()
	}
	out.plugins.allocator, out.mcp.allocator = context.temp_allocator, context.temp_allocator
	for a in claude_accounts(.Claude) {
		name := strings.clone(a.label, context.temp_allocator)
		plugins, servers, _ := claude_lists_of(a.dir)
		for plugin in plugins do append(&out.plugins, Ui_Cp_Plugin{"claude", name, plugin.id, plugin.enabled})
		for server in servers do append(&out.mcp, Ui_Cp_Mcp{"claude", name, server.name, server.transport, claude_account_file(a.dir)})
	}
	codex_plugins, codex_mcp, have_codex := discovery_cached_codex()
	if have_codex {
		for entry in codex_plugins {
			name := strings.clone(entry.label, context.temp_allocator)
			for plugin in entry.plugins do append(&out.plugins, Ui_Cp_Plugin{"codex", name, strings.clone(plugin.name, context.temp_allocator), true})
		}
		for m in codex_mcp do append(&out.mcp, m)
	}
	return
}

// Use the same read-only inventory sources as the local user's commands. Never
// retain the account homes, MCP arguments, plugin configuration or profile bodies in a view.
@(private = "file")
ui_cp_settings :: proc(cp: ^Ui_Control_Plane) {
	cp.models = ui_cp_gather_settings_models().models
	sk := ui_cp_gather_settings_skills(cp.project)
	cp.skills, cp.memory_projects = sk.skills, sk.memory_projects
	cp.profiles = ui_cp_gather_settings_profiles().profiles
	cp.overlays.overlays = ui_cp_gather_settings_overlays().overlays
	pl := ui_cp_gather_settings_plugins()
	cp.plugins, cp.mcp = pl.plugins, pl.mcp
}

// Codex uses [mcp_servers.name] tables. Only extract valid server names;
// never the command, URL, environment, or any other configuration values.
codex_mcp_server_ids :: proc(raw: string, allocator := context.temp_allocator) -> []string {
	out := make([dynamic]string, allocator)
	seen := make(map[string]bool, context.temp_allocator)
	rest := raw
	scan: parsers.Toml_Line_State
	for row in strings.split_lines_iterator(&rest) {
		line := strings.trim_space(row)
		if scan.ml == "" && scan.depth == 0 {
			if line == "" || line[0] == '#' do continue
			if line[0] == '[' {
				if hdr, ok := parsers.toml_parse_table_header(line, context.temp_allocator); ok {
					if !hdr.is_array && len(hdr.parts) == 2 && !hdr.parts[0].quoted && hdr.parts[0].value == "mcp_servers" {
						id := hdr.parts[1].value
						if codex_profile_ok(id) && !strings.contains(id, ".") && !seen[id] {
							seen[id] = true
							append(&out, allocator == context.temp_allocator ? id : strings.clone(id, allocator))
						}
					}
				}
				continue
			}
		}
		scan = parsers.toml_scan_line_state(line, scan)
	}
	return out[:]
}

// Codex uses [mcp_servers.name] tables. Only project a valid server name;
// never the command, URL, environment, or any other configuration values.
ui_cp_codex_mcp :: proc(cp: ^Ui_Control_Plane, name, raw: string, path := "") {
	ui_cp_codex_mcp_parse(&cp.mcp, name, raw, path)
}

@(private = "package")
ui_cp_codex_mcp_parse :: proc(dst: ^[dynamic]Ui_Cp_Mcp, name, raw: string, path := "", allocator := context.temp_allocator) {
	for id in codex_mcp_server_ids(raw) {
		append(dst, Ui_Cp_Mcp{"codex", strings.clone(name, allocator), strings.clone(id, allocator), "", strings.clone(path, allocator)})
	}
}

// ---- the live control plane: what every client's views show, gathered on demand ----

Ui_Cp_Live :: struct {
	cp:            Ui_Control_Plane, // assembled control plane (pointers live in cp_cache's per-part arenas)
	cp_cache:      Ui_Cp_Cache, // independent per-part keys & arenas
	cp_waiting:    bool, // at least one due part has not gathered whole yet: the last result stays
	cp_gen:        u64, // moves when any part or undo changes (the control_plane section's key)
	gathers:       int, // gathers run (tests: a window's frame runs none)
	replica_moved: u64, // fsnap_moved() when replica_cp_fed last drew (for worktrees/Changes)
}
ui_cp_live: Ui_Cp_Live

// The Settings section is the client's own. While Settings has focus it can switch
// to the library without another command. A browser connection alone is not a view.
ui_cp_wants_assignments :: proc() -> bool {
	return settings_focus(state.focus_widget) || state.layout.left_tab == .Tools ||
		state.layout.left_tab == .Inventory || state.layout.left_tab == .Project_Settings
}

// Whether any active view shows native third-party discovery (instructions, skills, Crew,
// prompts, Codex plugins/MCP). Never true on .Sessions, .Files, .Jobs, or Atlas, even when
// a browser client is connected.
ui_cp_wants_discovery :: proc() -> bool {
	return ui_cp_wants_assignments() || state.focus_widget == "setup"
}

// Whether any active view reads the heavy Settings / Tool Library inventory (skills,
// subagent profiles, policies, harness overlays, plugins, MCP servers, models).
// A browser client on .Sessions no longer forces Settings/native discovery.
ui_cp_wants_settings :: proc() -> bool {
	return ui_cp_wants_assignments() ||
		state.focus_widget == "shortcuts" ||
		state.focus_widget == "setup"
}

// The file snapshot (fsnap.odin) moved since the parts were gathered, or a part waits for it and
// it is ready now: the window draws a frame for it (main.odin), the core's tick sends the views.
// A gather that missed waits for the next snapshot (its misses woke the thread): never due on
// every frame or tick meanwhile.
ui_cp_snapshot_due :: proc() -> bool {
	// a window fed by its core: its own snapshot answers only its worktrees and Changes (ui_window_view)
	if replica_cp_fed do return fsnap_ready() && fsnap_moved() != ui_cp_live.replica_moved
	project, harness := ui_control_plane_focus(&state)
	keys := ui_cp_keys(project, harness, ui_cp_wants_assignments())
	c := &ui_cp_live.cp_cache
	stale := ui_cp_stale(keys, ui_cp_wants_settings())
	if c.missed && !ui_cp_keys_moved_since_miss(c, keys, stale) do return false
	// (never before this process's first gather: one that does not gather, a window fed by the
	// core, would draw every frame)
	return (ui_cp_live.cp_waiting || (ui_cp_live.cp.gathered && stale != {})) && fsnap_ready()
}

// The window's control plane for a frame, with what the window adds itself (its jobs, worktrees,
// Changes): a separate core's as the state stream carried it (replica_cp), in process the core's
// own gather. A separate core without FEATURE_CONTROL_PLANE (an older one: Use previous core, a
// handover's predecessor) sends none: the window then gathers its own from its own snapshot, as
// before (a fallback kept until a later clean-up; docs/plans/state-model.md).
ui_window_view :: proc() -> (view: Ui_Control_Plane) {
	frame_io_scope("the window's frame", strict = frame_io_strict || fsnap_on) // never the disk (#635; frame_io.odin)
	fsnap_scope() // every file read here answers from the snapshot (fsnap.odin)
	if replica_cp_fed {
		view = replica_cp
		ui_cp_live.replica_moved = fsnap_moved() // the snapshot its worktrees and Changes read (ui_cp_snapshot_due)
		// a delta can bring another focus before the core's section for it (a reply flushed mid-drain):
		// its parts show empty until the section is the focus's, never the last one's under its name
		if p, h := ui_control_plane_focus(&state); p != replica_cp.focus_project || h != replica_cp.harness {
			c := &replica_cp
			view = {gathered = true, focus_project = p, harness = h, assignments = c.assignments, pi_extras = c.pi_extras, atlas = c.atlas, undo_change = c.undo_change, undo_area = c.undo_area, undo_project = c.undo_project}
		}
	} else do view = ui_cp_now()^
	view.jobs = jobs_view()
	frame_io_part("worktrees, changes")
	root := uv_files_root(&state)
	if root != "" do view.worktrees = wt_repo_for(root)
	if t := active_tab(); t != nil do if changes, ok := t.kind.(Changes_Tab); ok {
		view.changes = changes_repo(changes.root)
		changes_ask(view.changes)
	}
	return
}

// ---- the control_plane section: the core's control plane, to its window ----

FEATURE_CONTROL_PLANE :: "control_plane_v6" // the core sends a window link the control_plane section
SECTION_CONTROL_PLANE :: "control_plane"

// The window's (with a separate core): the core's control plane as the state stream last carried it
// (state_read.odin: the replica's allocator, so freed as the replica's sections are), whether its
// core sends one (its hello listed FEATURE_CONTROL_PLANE: client_core.odin), and whether the last
// section was read (else the window gathers its own). In process the window reads the core's own
// (ui_cp_now).
replica_cp: Ui_Control_Plane
replica_cp_offered: bool
replica_cp_fed: bool

// A window in another process is attached (never a hub's or a browser's link): what it shows is
// gathered here, from the snapshot as the browser's is, and the link goes dirty when it moved, so
// the section goes with this drain's delta. Between commands (inbox_drain), main thread.
ui_cp_window_tick :: proc() {
	if !window_link_window_apart() do return
	gen := ui_cp_live.cp_gen
	_ = ui_cp_now()
	if ui_cp_live.cp_gen != gen do window_link_dirty()
}

@(private = "file")
ui_cp_wire: struct {
	gen:  u64, // ui_cp_live.cp_gen when encoded (ui_cp_free frees cp, not gen: the last text stays until the next gather)
	text: string, // heap
}

// The control_plane section (state_wire.odin): the control plane as last gathered, in the stream's
// encoding of its type (STATE_WIRE_SKIPS leaves out what the window adds itself). Encoded again only
// when it moved.
ui_cp_section :: proc() -> string {
	if ui_cp_wire.text != "" && ui_cp_wire.gen == ui_cp_live.cp_gen do return ui_cp_wire.text
	b := strings.builder_make(context.temp_allocator)
	wire_write(&b, &ui_cp_live.cp, type_info_of(Ui_Control_Plane))
	delete(ui_cp_wire.text, runtime.heap_allocator())
	ui_cp_wire = {ui_cp_live.cp_gen, strings.clone(strings.to_string(b), runtime.heap_allocator())}
	return ui_cp_wire.text
}

// Why a decoded control plane can't be shown ("" = it can): what a view indexes is in range.
ui_cp_problem :: proc(cp: ^Ui_Control_Plane) -> string {
	for &t in cp.tools do for p in t.projects do if p.ws < 0 || p.ws >= len(cp.workspaces) do return "a tool's workspace is out of range"
	for &h in cp.harnesses do if len(h.account_dirs) > len(h.accounts) do return "an account folder has no label"
	return ""
}

// The window reads the control_plane section v (state_read.odin; a: the replica's allocator):
// null (or a state.full without it) is none; one it can't read is dropped, the rest of the message
// still applies. Either way the window gathers its own until a section reads again.
replica_cp_take :: proc(v: json.Value, a: runtime.Allocator) {
	@(static) logged: bool
	cp: Ui_Control_Plane
	_, null := v.(json.Null)
	ok := v != nil && !null
	if ok {
		why := wire_read(v, &cp, type_info_of(Ui_Control_Plane), a)
		if why == "" do why = ui_cp_problem(&cp)
		if why != "" {
			if !logged do fmt.eprintln("Deckhand: the core's control plane did not read, the window gathers its own:", why)
			logged = true
			wire_free(&cp, type_info_of(Ui_Control_Plane), a)
			ok = false
		}
	}
	replica_cp_set(cp, a)
	replica_cp_fed = ok
}

// The window takes the section's control plane (a: the replica's allocator).
replica_cp_set :: proc(cp: Ui_Control_Plane, a: runtime.Allocator) {
	wire_free(&replica_cp, type_info_of(Ui_Control_Plane), a)
	replica_cp = cp
	ui_tools_generation += 1 // the window's own numbering: another core's could repeat one
	replica_cp.tools_generation = ui_tools_generation
	ui_control_plane_rev += 1 // its views are projected again
}

@(private = "file")
ui_cp_commit_slot :: proc(slot: ^Ui_Cp_Slot($K, $V), key: K, val: V, ok: bool) -> bool {
	ui_cp_done(&slot.arenas, ok)
	if ok {
		slot.data = val
		slot.key = key
		slot.valid = true
		slot.gen += 1
		slot.rebuilds += 1
	}
	return ok
}

// The control plane's parts, each read again only when an input that part actually reads moved
// (Ui_Cp_Keys / Ui_Cp_Cache: per-part fsnap movement, per-part revision, per-part in-memory input,
// plus only the focus/settings/ledger/projects fields that part depends on). The heavy Settings
// sub-parts only while a view shows them. Never on a timer, never on every State change. Each due
// part gathers into its own independent double-buffered arena: whole (no miss) commits, or dropped
// while its last whole arena stays.
@(private = "package")
ui_cp_now :: proc() -> ^Ui_Control_Plane {
	frame_io_scope("the core's tick", strict = frame_io_strict || fsnap_on) // the window's frame too (ui_window_view); never the disk (#635)
	fsnap_scope()
	project, harness := ui_control_plane_focus(&state)
	// Trigger on-demand background discovery ONLY while a view showing native discovery is open.
	// Zero discovery I/O or active discovery watch roots on .Sessions, .Files, .Jobs, or Atlas.
	if ui_cp_wants_discovery() {
		ws := ""
		if project != 0 {
			if w, werr := catalog_workspace_key(project); werr == "" do ws = w
		}
		discovery_want(ws, view_driven = true)
	} else {
		discovery_note_closed()
	}
	assignments := ui_cp_wants_assignments()
	wants_settings := ui_cp_wants_settings()
	keys := ui_cp_keys(project, harness, assignments)
	c := &ui_cp_live.cp_cache
	stale := ui_cp_stale(keys, wants_settings)
	ui_cp_live.cp_waiting = stale != {}

	any_committed := false
	non_atlas_committed := false
	ran_models_refresh := false
	if ui_cp_live.cp_waiting && ui_cp_snapshot_due() {
		ui_cp_live.gathers += 1
		eff_project: u64
		workspace := ""
		has_project := false
		if project != 0 {
			if ws, err := catalog_workspace_key(project); err == "" && ws != "" {
				eff_project, workspace, has_project = project, ws, true
			}
		}
		outer_temp := context.temp_allocator
		missed_parts: Ui_Cp_Parts

		if .Harnesses in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Harnesses_Part
			next := ui_cp_next(&c.harnesses.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Harnesses)
				ws := workspace != "" ? strings.clone(workspace, context.temp_allocator) : ""
				val = ui_cp_gather_harnesses(project, eff_project, ws, has_project)
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.harnesses, keys.harnesses, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Harnesses}
		}
		if .Catalog in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Catalog_Part
			next := ui_cp_next(&c.catalog.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Catalog)
				ws := workspace != "" ? strings.clone(workspace, context.temp_allocator) : ""
				val = ui_cp_gather_catalog(eff_project, ws, has_project, harness, assignments)
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.catalog, keys.catalog, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Catalog}
		}
		if .Instructions in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Instructions_Part
			next := ui_cp_next(&c.instructions.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Instructions)
				ws := workspace != "" ? strings.clone(workspace, context.temp_allocator) : ""
				val = ui_cp_gather_instructions(ws, has_project)
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.instructions, keys.instructions, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Instructions}
		}
		if .Grants in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Grants_Part
			next := ui_cp_next(&c.grants.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Grants)
				val = ui_cp_gather_grants()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.grants, keys.grants, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Grants}
		}
		if .Settings_Models in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Settings_Models_Part
			next := ui_cp_next(&c.settings_models.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Settings_Models)
				if settings_focus(state.focus_widget) || state.focus_widget == "setup" do ran_models_refresh = true
				val = ui_cp_gather_settings_models()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.settings_models, keys.settings_models, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Settings_Models}
		}
		if .Settings_Skills in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Settings_Skills_Part
			next := ui_cp_next(&c.settings_skills.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Settings_Skills)
				val = ui_cp_gather_settings_skills(project)
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.settings_skills, keys.settings_skills, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Settings_Skills}
		}
		if .Settings_Profiles in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Settings_Profiles_Part
			next := ui_cp_next(&c.settings_profiles.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Settings_Profiles)
				val = ui_cp_gather_settings_profiles()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.settings_profiles, keys.settings_profiles, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Settings_Profiles}
		}
		if .Settings_Overlays in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Settings_Overlays_Part
			next := ui_cp_next(&c.settings_overlays.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Settings_Overlays)
				val = ui_cp_gather_settings_overlays()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.settings_overlays, keys.settings_overlays, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Settings_Overlays}
		}
		if .Settings_Plugins in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Settings_Plugins_Part
			next := ui_cp_next(&c.settings_plugins.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Settings_Plugins)
				val = ui_cp_gather_settings_plugins()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.settings_plugins, keys.settings_plugins, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Settings_Plugins}
		}
		if .Atlas_Ledger in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Atlas_Ledger_Part
			next := ui_cp_next(&c.atlas_ledger.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Atlas_Ledger)
				val = ui_cp_gather_atlas_ledger()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.atlas_ledger, keys.atlas_ledger, val, next != nil && fsnap_misses() == m0) {
				any_committed = true
			} else do missed_parts += {.Atlas_Ledger}
		}
		if .Atlas_Mods in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Atlas_Mods_Part
			next := ui_cp_next(&c.atlas_mods.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Atlas_Mods)
				val = ui_cp_gather_atlas_mods()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.atlas_mods, keys.atlas_mods, val, next != nil && fsnap_misses() == m0) {
				any_committed = true
			} else do missed_parts += {.Atlas_Mods}
		}
		if .Atlas_Proposals in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Atlas_Proposals_Part
			next := ui_cp_next(&c.atlas_proposals.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Atlas_Proposals)
				val = ui_cp_gather_atlas_proposals()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.atlas_proposals, keys.atlas_proposals, val, next != nil && fsnap_misses() == m0) {
				any_committed = true
			} else do missed_parts += {.Atlas_Proposals}
		}
		if .Atlas_Memory in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Atlas_Memory_Part
			next := ui_cp_next(&c.atlas_memory.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Atlas_Memory)
				val = ui_cp_gather_atlas_memory()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.atlas_memory, keys.atlas_memory, val, next != nil && fsnap_misses() == m0) {
				any_committed = true
			} else do missed_parts += {.Atlas_Memory}
		}

		if missed_parts != {} do fsnap_note_incomplete()
		c.missed = missed_parts != {}
		c.miss_parts = missed_parts
		c.miss_keys = keys
		ui_cp_live.cp_waiting = ui_cp_stale(keys, wants_settings) != {}
	}
	if !ran_models_refresh && (settings_focus(state.focus_widget) || state.focus_widget == "setup") {
		frame_io_part("settings")
		fsnap_part_scope(.Settings_Models)
		pi_models_refresh()
	}

	// Another project or harness not read whole yet (snapshot not ready or a miss): its focus-
	// dependent parts show empty until ready, never the previous project's under its name.
	focus_ready := c.harnesses.valid && c.harnesses.key.project == project &&
		c.catalog.valid && c.catalog.key.project == project && c.catalog.key.harness == harness &&
		c.instructions.valid && c.instructions.key.project == project
	was_loading := c.loading
	focus_changed := c.focus_project != project || c.focus_harness != harness
	c.loading = !focus_ready

	// Applied is a pure in-memory derivation over catalog + instructions + focus (zero disk I/O).
	if focus_ready {
		applied_key := Ui_Cp_Applied_Key{
			catalog_gen      = c.catalog.gen,
			instructions_gen = c.instructions.gen,
			project          = c.harnesses.data.project,
			has_project      = c.harnesses.data.has_project,
			harness          = harness,
		}
		if !c.applied.valid || c.applied.key != applied_key {
			outer_temp := context.temp_allocator
			val: Ui_Cp_Applied_Part
			next := ui_cp_next(&c.applied.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				tmp := Ui_Control_Plane{
					project       = c.harnesses.data.project,
					workspace     = c.harnesses.data.workspace,
					has_project   = c.harnesses.data.has_project,
					harness       = harness,
					plans         = c.instructions.data.plans,
					tools         = c.catalog.data.tools,
					catalog_error = c.catalog.data.catalog_error,
				}
				val = ui_cp_gather_applied(&tmp)
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.applied, applied_key, val, next != nil) {
				any_committed, non_atlas_committed = true, true
			}
		}
	}

	if any_committed || was_loading != c.loading || focus_changed || !ui_cp_live.cp.gathered {
		if non_atlas_committed || was_loading != c.loading || focus_changed || !ui_cp_live.cp.gathered {
			ui_tools_generation += 1
			ui_cp_live.cp.tools_generation = ui_tools_generation
		}
		c.focus_project, c.focus_harness = project, harness
		ui_cp_assemble(&ui_cp_live.cp, c, project, harness, assignments)
		ui_cp_live.cp_gen += 1
	}

	// in memory: as they are now
	u := &ui_control_plane_undo
	if ui_cp_live.cp.undo_change != u.change_id || ui_cp_live.cp.undo_area != u.area || ui_cp_live.cp.undo_project != u.project_id do ui_cp_live.cp_gen += 1
	ui_cp_live.cp.undo_change, ui_cp_live.cp.undo_area, ui_cp_live.cp.undo_project = u.change_id, u.area, u.project_id
	when TEST_HOOKS do if why := ui_cp_cache_check(c, &ui_cp_live.cp); why != "" do panic(why)
	return &ui_cp_live.cp
}

// Which parts must be read again (keys: current per-part keys; wants_settings: whether any active
// view displays Settings / Tool Library inventory).
ui_cp_stale :: proc(keys: Ui_Cp_Keys, wants_settings := false) -> Ui_Cp_Parts {
	// Atlas shows the Inbox badge on every section. Don't wake the rest of Settings
	// for it, or read inventory for a Home session behind another canvas.
	// Compact home also renders the Unified Atlas Inbox on cold start without
	// opening desktop Settings or full Atlas.
	inbox := state.layout.left_tab == .Sessions && (state.home_open || ui_focus_widget(state.focus_widget) == "atlas" || view_stream_compact())
	return ui_cp_cache_stale(&ui_cp_live.cp_cache, keys, wants_settings, inbox)
}

// Which Settings sub-parts must be read again now: only while a view shows them, and then only the
// sub-parts whose own inputs moved since their own last read (including while Settings was closed).
ui_cp_settings_stale :: proc(keys: Ui_Cp_Keys) -> Ui_Cp_Parts {
	return ui_cp_stale(keys, ui_cp_wants_settings()) & UI_CP_SETTINGS_PARTS
}

// The snapshot and everything its gather left in the per-part arenas, gone (the next
// gather reads the stores again).
@(private = "package")
ui_cp_free :: proc() {
	ui_cp_cache_free(&ui_cp_live.cp_cache)
	ui_cp_live.cp = {}
	ui_cp_live.cp_waiting = false
	ui_cp_live.replica_moved = 0
}

// Never reuse a generation, even after the store arenas have been freed.
@(private = "file")
ui_tools_generation: u64
