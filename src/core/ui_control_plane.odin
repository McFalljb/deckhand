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
// now: Jobs_Sync, Jobs_Tick), so the UI host supervisor sends the views again even though
// state.version did not move. The supervisor reads the parts again (Ui_Cp_Key) when the file
// snapshot (fsnap.odin) moved, a part's revision moved (ui_control_plane_part_rev: a command, a
// new proposal or memory sync; each pokes the snapshot), an in-memory input moved
// (ui_control_plane_inputs, settings_gen) or any ledger write (ledger_generation); the jobs are in
// memory (jobs_view), read at every send.
//
// The snapshot holds what the stores hold, paths included: ui_view.odin's whitelist decides what
// a scope sees (never a path for a browser or a hub, never an account hash, never a flag).

import "core:fmt"
import "core:path/filepath"
import "core:strings"
import "core:sync"


// Bumped after a command that changed the catalog, templates, instruction plans, grants, pi
// extensions, mods or accounts, Atlas's stores or the jobs (ui_control_plane_bump).
ui_control_plane_rev: u64

Ui_Cp_Part :: enum {
	Stores, // the W10 stores: catalog, templates, instruction plans, grants, pi extensions, accounts
	Atlas, // Atlas's lists: the Inbox, the ledger, adoptions, mods, memory
}
ui_control_plane_part_rev: [Ui_Cp_Part]u64

// The views must be sent again; parts: what the gather must read again ({}: only the jobs, which
// every send reads). Each part bump pokes the file snapshot: the next gather reads a pass begun
// after now (fsnap_poke, fsnap.odin), so a command's write shows, never the bytes before it.
ui_control_plane_bump :: proc(parts: bit_set[Ui_Cp_Part]) {
	ui_control_plane_rev += 1
	for p in parts do ui_control_plane_part_rev[p] += 1
	if parts != {} do fsnap_poke()
}

// What the gather reads in memory moved with no command (a worker's result: pi's models; pi's
// version; the project list; the mods breaker): every part is read again. Any thread.
ui_control_plane_inputs: u64
ui_control_plane_input_moved :: proc() {
	sync.atomic_add(&ui_control_plane_inputs, 1)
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
	installed:       bool,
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

Ui_Cp_Settings :: struct {
	models:   []Pi_Model_Entry,
	plugins:  [dynamic]Ui_Cp_Plugin,
	mcp:      [dynamic]Ui_Cp_Mcp,
	skills:   Atlas_Wire_Skills_Inventory,
	profiles: Atlas_Wire_Subagent_Profiles,
	overlays: struct {overlays: []Ui_Cp_Overlay},
}

Ui_Control_Plane :: struct {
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
	#partial switch c in cmd {
	case Set_Focus:
		// a window's Settings or setup sheet, or its Refresh settings files: the harness rows look again (core_live.odin)
		if caller_kind == .UI && (c.widget == "setup" || ui_focus_widget(c.widget) == "settings") do live_hub_checked = false
	case Set_Project_Harness, Reset_Project_Harnesses:
		edit, _ := cmd.(Set_Project_Harness)
		if id := ui_cp_data_u64(r.data, `"change_id":`); id != 0 do ui_control_plane_undo = {id, edit.project_id, "harnesses"}
		ui_control_plane_bump({.Stores})
	case Prompt_Create:
		ui_control_plane_bump({.Stores})
	case Catalog_Set_Activation, Catalog_Set_Activations, Catalog_Set_Policy, Setup_Template_Save, Setup_Template_Apply, Setup_Template_Sync, Setup_Template_Unlink:
		ui_control_plane_bump({.Stores})
		_, is_catalog := cmd.(Catalog_Set_Activation)
		_, batch := cmd.(Catalog_Set_Activations)
		_, policy := cmd.(Catalog_Set_Policy)
		is_catalog = is_catalog || batch || policy
		id := ui_cp_data_u64(r.data, `"sync_change_id":`)
		if id == 0 do id = ui_cp_data_u64(r.data, `"change_id":`)
		if id != 0 do ui_control_plane_undo = {id, 0, is_catalog ? "tools" : "templates"}
	case Grant_Create, Grant_Pause, Grant_Resume, Grant_Revoke, Grant_Narrow, Grant_Undo_Group:
		ui_control_plane_bump({.Stores})
	case Ledger_Undo:
		ui_control_plane_bump({.Stores, .Atlas}) // a tool or template change, or an Atlas one (the Ship's Log)
		ui_control_plane_undo = {}
	case Instruction_Plan:
		if c.apply do ui_control_plane_bump({.Stores})
	// W11: Atlas's stores (the Inbox, memory, adoptions) and the jobs
	case Proposal_Approve:
		ui_control_plane_bump({.Stores, .Atlas}) // a customization may change any store
		id := ui_cp_data_u64(r.data, `"change_id":`)
		if id == 0 do id = ui_cp_data_u64(r.data, `change_id\":`)
		if id != 0 do ui_control_plane_undo = {id, 0, "atlas"}
		else if ui_control_plane_undo.area == "atlas" do ui_control_plane_undo = {}
	case Proposal_Dismiss, Rejection_Restore,
	     Memory_Write, Remember, Memory_Curate, Memory_Rebuild, Adoption_Restore, Adoption_Purge, Set_Mods_Paused,
	     Restart_Without_Mods, Set_Mods_Enabled:
		ui_control_plane_bump({.Atlas})
	case Job_Run_Now, Job_Stop, Jobs_Pause, Jobs_Resume, Job_Create, Job_Save, Job_Mark_Read, Job_Set_Enabled, Job_Delete,
	     Job_Owner_Reassign, Job_Run_Done:
		ui_control_plane_bump({})
	// the native catalog sources' and the harnesses' stores: pi extensions, mods (also Atlas's Mods), accounts
	case Mod_Check:
		// Only a UI check needs immediate drift feedback. Query polling must
		// not trigger inventory reads, and checking never changes activation.
		if caller_kind == .UI do ui_control_plane_bump({.Atlas})
	case Mod_Approve, Mod_Disable, Mod_Revert, Mod_Reload, Mod_Propose:
		ui_control_plane_bump({.Stores, .Atlas})
	case Skill_Write, Skill_Graduate, Skill_Set_Scope, Skill_Trust_Assets, Skill_Adopt, Skills_Adopt_All, Skills_Trust_All, Skill_Remove, Skill_Purge,
	     Subagent_Profile_Set, Subagent_Profile_Create, Subagent_Profile_Clone, Subagent_Profile_Delete, Subagent_Profile_Archive,
	     Subagent_Profile_Purge, Subagent_Adopt, Subagents_Adopt_All, Harness_Overlay_Set, Harness_Overlay_Approve, Harness_Overlay_Remove, Instructions_Adopt:
		ui_control_plane_bump({.Stores, .Atlas})
	case Rescan:
		// The core wrote discovered agy profiles to the shared list. Claude discovery
		// is process-local, so the window replica needs its own fresh folder list.
		if replica_process do claude_accounts_refresh()
		ui_control_plane_bump({.Stores})
	case Instructions_Set, Set_Harness_Model, Set_Harness_Flags, Set_Pi_Extension, Add_Claude_Account, Rename_Claude_Account, Remove_Claude_Account, Set_Claude_Account_Default,
	     Add_Antigravity_Account, Rename_Antigravity_Account, Remove_Antigravity_Account, Set_Antigravity_Account_Default:
		ui_control_plane_bump({.Stores})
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

// The snapshot now (temp). Reads the stores; never writes one. atlas = false: Atlas's lists stay
// empty (the supervisor reads them apart: ui_control_plane_gather_atlas). settings = false: the
// heavy Settings/Tools disk inventory stays empty (the supervisor reads it on demand:
// ui_control_plane_gather_settings).
ui_control_plane_gather :: proc(atlas := true, settings := true) -> (cp: Ui_Control_Plane) {
	misses := fsnap_misses()
	cp.gathered = true
	project, harness := ui_control_plane_focus(&state)
	cp.harnesses, cp.project_harnesses_invalid = ui_cp_harnesses(find_project(project))
	{
		frame_io_part("pi extensions")
		cp.pi_extensions = pi_integration_optional(cp.harnesses[int(Harness.Pi)].version)
		cp.pi_extras = pi_reload_extras()
	}
	cp.undo_change, cp.undo_area, cp.undo_project = ui_control_plane_undo.change_id, ui_control_plane_undo.area, ui_control_plane_undo.project_id
	// the focused project and harness
	if project != 0 {
		if ws, err := catalog_workspace_key(project); err == "" && ws != "" {
			cp.project, cp.workspace, cp.has_project = project, ws, true
		}
	}
	cp.focus_project, cp.harness = project, harness
	ui_cp_catalog(&cp)
	ui_cp_instructions(&cp)
	// a miss drops this gather (fsnap.odin): the parts after it would only read the disk again
	if fsnap_misses() != misses do return cp
	{
		frame_io_part("applied")
		cp.applied = uv_applied_evidence(&cp)
	}
	ui_cp_grants(&cp)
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
			break
		}
		// The local replica does not receive the hub checklist. Use the same
		// binary/manifest facts without launching a login or update command.
		if x.state == "" {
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
		if h == .Codex do x.signed_out = codex_login_state() == .Signed_Out
		accts: []Claude_Account
		if h == .Agy do x.agy_accounts = agy_accounts()
		if h == .Claude || h == .Codex || h == .Agy {
			accts = claude_accounts(h)
			x.accounts = make([]string, len(accts), context.temp_allocator)
			x.account_dirs = make([]string, len(accts), context.temp_allocator)
			if h == .Codex do x.codex_login = make([]Codex_Login, len(accts), context.temp_allocator)
			for a, i in accts {
				x.account_dirs[i], x.accounts[i] = a.dir, a.label
				if a.chosen do x.chosen, x.chosen_dir = a.label, a.dir
				if a.default do x.shell_account = a.label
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
ui_cp_catalog :: proc(cp: ^Ui_Control_Plane) {
	frame_io_part("catalog") // frame_io.odin
	cp.assignments = ui_supervisor_wants_assignments()
	// catalog_observed copies the digest under its own guard on the same mutex.
	obs, has_tab := catalog_observed(cp.workspace, cp.harness)
	w08_lock()
	defer w08_unlock()
	f, _, _, err := catalog_load()
	if err != "" {
		cp.catalog_error = err
		return
	}
	cp.managed_only_default = f.managed_only
	if cp.has_project {
		cp.managed_only_here = catalog_workspace_managed_only(&f, cp.workspace)
		cp.managed_only_effective = catalog_managed_only_effective(&f, cp.workspace, cp.harness)
	} else {
		cp.managed_only_here = .Inherit
		cp.managed_only_effective = f.managed_only
	}
	tf, _, _, terr := templates_load()
	cp.templates_error = terr
	// The inspector needs local definitions only from the focused checkout.
	defs := catalog_defs(&f, cp.assignments ? "" : cp.workspace, global_only = !cp.assignments && cp.workspace == "")
	gctx := Catalog_Context{}
	pctx := Catalog_Context{cp.workspace, cp.harness, ""}
	// Resolve scope once, not once per harness. The digest reuses the same
	// resolutions instead of repeating scope checks for every definition.
	active := make([dynamic]string, context.temp_allocator)
	caps := harness_caps_rows()
	rows := catalog_rows(defs, cp.workspace)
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
		if cp.has_project {
			t.project = catalog_resolve(&f, defs, pctx, d.id, roots = &roots)
			if t.project.on do append(&active, d.id)
			here = t.project.on
			// A target rejected before scope evaluation can still be on for
			// another harness. Ask the resolver for the workspace choice alone.
			if t.project.source == .Unsupported || t.project.source == .External {
				here = catalog_resolve(&f, defs, {workspace = cp.workspace}, d.id, roots = &roots).on
			}
		}
		kind, ok := cap_kind_parse(d.kind)
		if !ok || (!here && !t.global.on) do continue
		for row in caps {
			if row.kind != kind || row.ops & {.Local_Activate, .Session_Select} == {} || !catalog_targets_harness(d, row.harness) do continue
			for &h in cp.harnesses do if h.id == row.harness {
				if t.global.on do h.global_tools[kind] += 1
				if here do h.project_tools[kind] += 1
			}
		}
	}
	if cp.has_project {
		digest := catalog_digest_ids(active[:], cp.managed_only_effective, cp.harness == "pi" && cp.managed_only_default)
		for &t in tools do catalog_runtime(&t.project, pctx, digest, obs, has_tab)
	}
	cp.tools = tools
	links: []Template_Link
	if terr == "" do links = tf.links[:]
	keys := make([dynamic]string, context.temp_allocator)
	seen := make(map[string]bool, context.temp_allocator)
	if cp.assignments {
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
	if cp.assignments {
		cp.workspaces = make([]Ui_Cp_Workspace, len(keys), context.temp_allocator)
		for k, i in keys {
			w := &cp.workspaces[i]
			w.key = k
			if p := projects[k]; p != nil do w.project, w.label = p.id, project_display_cached(p^, bases)
		}
		cp.compare = make([]Ui_Cp_Compare, len(rows), context.temp_allocator)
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
		if cp.assignments {
			cp.compare[i] = {id = d.id, global_on = t.global.on, cells = make([]Ui_Cp_Cell, len(keys), context.temp_allocator)}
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
			if cp.assignments {
				c := &cp.compare[i]
				c.cells[j] = {r.on, r.source}
				if r.on != c.global_on do c.differs = true
			}
			if proj := projects[k]; proj == nil || proj.temp do continue
			if r.on do t.on += 1
			if !cp.assignments do continue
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
	cp.templates = tf.templates[:]
	cp.links = make([]Ui_Cp_Link, len(tf.links), context.temp_allocator)
	for &l, i in tf.links {
		x := &cp.links[i]
		x.link = l
		if p := projects[l.project_id]; p != nil do x.project, x.label = p.id, project_display_cached(p^, bases)
		if t := template_find(&tf, l.template_id); t != nil do x.preview = template_preview_sync(&f, defs, t, &l)
	}
}

@(private = "package")
PROJECT_INSTRUCTION_FILES := [2]string{"AGENTS.md", "CLAUDE.md"}

@(private = "package")
ui_cp_instructions :: proc(cp: ^Ui_Control_Plane) {
	frame_io_part("instructions") // frame_io.odin
	if cp.has_project do for name, i in PROJECT_INSTRUCTION_FILES {
		cp.project_files_present[i] = path_kind(fmt.tprintf("%s/%s", strings.trim_right(cp.workspace, "/"), name)) == .File
	}
	// Document Service keys use the physical notes root (e.g. /private/tmp).
	// Keep the exact file below it, including when AGENTS.md doesn't exist yet.
	root := strings.trim_right(memory_notes_root_dir(context.temp_allocator), "/")
	real := root
	if root != "" do real = library_notes_real_root(root)
	if idir := rule_instructions_dir(); idir != "" {
		cp.shared_path = strings.concatenate({idir, "/AGENTS.md"}, context.temp_allocator)
		if real != "" && real != root && within(cp.shared_path, root) {
			cp.shared_path = strings.concatenate({real, strings.trim_prefix(cp.shared_path, root)}, context.temp_allocator)
		}
	}
	plans := make([dynamic]Ui_Cp_Plan, context.temp_allocator)
	skipped := make([dynamic]string, context.temp_allocator)
	w08_lock()
	ev := instruction_evidence_load()
	w08_unlock()
	// no focused project (Atlas/Home): the global files only, never every project's (each refresh)
	natives := customization_discover_native_instructions(context.temp_allocator, only_project_for_path = cp.workspace, include_projects = cp.has_project)
	for a in harness_adapters() {
		input := instruction_plan_input_with_natives(a, cp.workspace, natives[:])
		p, perr := instruction_plan_resolve(input)
		if perr != "" {
			append(&skipped, a.id)
			continue
		}
		if real != "" && real != root do for &l in p.layers {
			if within(l.path, root) do l.path = strings.concatenate({real, strings.trim_prefix(l.path, root)}, context.temp_allocator)
		}
		for &h in cp.harnesses do if h.id == a.id do h.instruction_mode = INSTRUCTION_OVERRIDE_MODE_NAMES[input.addition_mode]
		x := Ui_Cp_Plan{plan = p, evidence = "none", destination = instruction_plan_destination(p.harness, cp.workspace)}
		if e, _ := instruction_evidence_find(&ev, p.harness, cp.workspace); e != nil {
			fresh, why := instruction_evidence_check(e^)
			x.evidence = fresh && e.digest == p.managed_digest ? "fresh" : "stale"
			if fresh && e.digest != p.managed_digest do why = "the plan changed since it was applied"
			x.reason, x.change_id = why, e.change_id
		}
		append(&plans, x)
	}
	cp.plans, cp.unsupported = plans[:], skipped[:]
}

@(private = "file")
ui_cp_grants :: proc(cp: ^Ui_Control_Plane) {
	frame_io_part("grants") // frame_io.odin
	cp.grants, cp.groups, cp.propose_only, cp.grants_error = delegation_view_snapshot()
}

// Atlas's lists as this Mac's user reads them (the commands' own projections: redacted where
// they redact). Reads only.
@(private = "file")
ui_cp_atlas :: proc(a: ^Ui_Cp_Atlas) {
	frame_io_part("atlas") // frame_io.odin
	a.notes_warning = agent_prompt_warning()
	a.dismissed, _ = rejection_list_collect()
	a.proposals, a.proposals_error = proposal_list_collect()
	// the changes only: never every entry's prev_snapshot, which the Ship's Log does not show
	a.ledger = ledger_list_collect(nil, UI_CP_LEDGER_LIMIT, include_entries = false, prev_snapshot = false)
	a.ledger_error = ""
	a.adoptions = adoption_list_collect()
	a.adoptions_error = ""
	// the mods live in the core, which sends its list (ui_supervisor.odin); a window gathering its own
	// (an older core) has none in its process
	if replica_process do a.mods_error = "Update Deckhand's core to list its mods here"
	else {
		a.mods = mod_list_collect()
		a.mods_error = ""
	}
	a.memory, a.memory_error = memory_list_collect(limit = UI_CP_MEMORY_LIMIT)
}

// Use the same read-only inventory sources as the local user's commands. Never
// retain the account homes, MCP arguments, plugin configuration or profile bodies in a view.
@(private = "file")
ui_cp_settings :: proc(cp: ^Ui_Control_Plane) {
	frame_io_part("settings") // frame_io.odin
	me := Caller{kind = .UI}
	if settings_focus(state.focus_widget) || state.focus_widget == "setup" {
		claude_lists_want()
		pi_models_refresh()
	}
	cp.models = pi_models_snapshot()
	cp.skills, _ = skills_inventory_collect(Skills_Inventory{project_id = cp.project}, me)
	cp.profiles, _ = subagent_profiles_collect(me)
	// Skills and project profiles already have physical paths. Pin the global
	// profiles to the same root as the writer, even before a built-in exists.
	// Resolve only the root: links below it must still fail the no-follow checks.
	root := memory_notes_root_dir()
	if real := library_notes_real_root(root); real != "" && real != root {
		for &x in cp.profiles.profiles do if x.scope_kind == "global" && x.path != "" {
			x.path = strings.concatenate({real, strings.trim_prefix(x.path, root)}, context.temp_allocator)
		}
	}
	cp.overlays.overlays = harness_overlay_list_collect()
	cp.plugins.allocator, cp.mcp.allocator = context.temp_allocator, context.temp_allocator
	for a in claude_accounts(.Claude) {
		name := strings.clone(a.label, context.temp_allocator)
		plugins, servers, _ := claude_lists_of(a.dir)
		for plugin in plugins do append(&cp.plugins, Ui_Cp_Plugin{"claude", name, plugin.id, plugin.enabled})
		for server in servers do append(&cp.mcp, Ui_Cp_Mcp{"claude", name, server.name, server.transport, claude_account_file(a.dir)})
	}
	for a in claude_accounts(.Codex) {
		name := strings.clone(a.label, context.temp_allocator)
		for plugin in codex_plugins_of(a.dir) do append(&cp.plugins, Ui_Cp_Plugin{"codex", name, strings.clone(plugin.name, context.temp_allocator), true})
		path, _ := filepath.join({a.dir, "config.toml"}, context.temp_allocator)
		if r := fsio_read(path, {max_bytes = 1 << 20, nofollow = true, allow_cut = true, live_cred = true, refuse_agy = true}); r.err == .None && r.text != "" {
			ui_cp_codex_mcp(cp, name, r.text, path)
		}
	}
}

// Codex uses [mcp_servers.name] tables. Only extract valid server names;
// never the command, URL, environment, or any other configuration values.
codex_mcp_server_ids :: proc(raw: string, allocator := context.temp_allocator) -> []string {
	out := make([dynamic]string, allocator)
	seen := make(map[string]bool, context.temp_allocator)
	rest := raw
	scan: Toml_Line_State
	for row in strings.split_lines_iterator(&rest) {
		line := strings.trim_space(row)
		if scan.ml == "" && scan.depth == 0 {
			if line == "" || line[0] == '#' do continue
			if line[0] == '[' {
				if hdr, ok := toml_parse_table_header(line, context.temp_allocator); ok {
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
		scan = toml_scan_line_state(line, scan)
	}
	return out[:]
}

// Codex uses [mcp_servers.name] tables. Only project a valid server name;
// never the command, URL, environment, or any other configuration values.
ui_cp_codex_mcp :: proc(cp: ^Ui_Control_Plane, name, raw: string, path := "") {
	for id in codex_mcp_server_ids(raw) {
		append(&cp.mcp, Ui_Cp_Mcp{"codex", name, id, "", path})
	}
}
