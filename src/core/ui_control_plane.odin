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
// (ui_control_plane_note, from run_command), so the UI host supervisor sends the views again
// even though state.version did not move.
//
// The snapshot holds what the stores hold, paths included: ui_view.odin's whitelist decides what
// a scope sees (never a path for a browser or a hub, never an account hash, never a flag).

import "core:path/filepath"
import "core:strings"


// Bumped after a command that changed the catalog, templates, instruction plans, grants, pi
// extensions, mods or accounts.
ui_control_plane_rev: u64
// The last tool activation or setup template change (its ledger change: ledger_undo takes the
// whole group back), for the Tools and Templates Undo.
ui_control_plane_undo: struct {
	change_id: u64,
	area:      string, // "tools" | "templates" (a literal)
}

Ui_Cp_Harness :: struct {
	id, name:        string, // the Harness enum's wire name ("pi", "claude", "codex", "agy", "copilot")
	state:           string, // its checklist row's state ("" = not checked yet)
	version:         string,
	installed:       bool,
	signed_out:      bool, // Codex: `codex login status` said signed out
	accounts:        []string, // labels only: never a folder, never an account hash
	chosen:          string, // the label of the account new tabs start with ("" = none)
}

Ui_Cp_Tool :: struct {
	name, owner, origin, version: string,
	local, locked:                bool,
	global:                       Tool_Resolution, // the global view
	project:                      Tool_Resolution, // the focused project's (has_project)
}

Ui_Cp_Workspace :: struct {
	key:     string, // the workspace key (a project's folder: a path)
	project: u64, // the project whose folder it is (0 = none known)
	label:   string,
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

Ui_Control_Plane :: struct {
	gathered:        bool,
	harnesses:       []Ui_Cp_Harness,
	// the focused project (the current session's) and its tab's harness
	project:         u64,
	workspace:       string,
	harness:         string,
	tools:           []Ui_Cp_Tool,
	has_project:     bool,
	catalog_error:   string,
	workspaces:      []Ui_Cp_Workspace,
	compare:         []Ui_Cp_Compare,
	templates:       []Setup_Template,
	links:           []Ui_Cp_Link,
	templates_error: string,
	shared_path:     string, // the shared AGENTS.md ("" = no notes root)
	plans:           []Ui_Cp_Plan,
	unsupported:     []string, // adapters without instruction support
	grants:          []Ui_Cp_Grant,
	groups:          []Grant_Group,
	propose_only:    []string,
	grants_error:    string,
	pi_extensions:   []Pi_Optional_Extension, // the integration's optional extensions, each on or off now
	undo_change:     u64, // ui_control_plane_undo's
	undo_area:       string,
}

// Called by run_command after a successful command (r: its result).
ui_control_plane_note :: proc(cmd: Command, r: Result) {
	#partial switch c in cmd {
	case Catalog_Set_Activation, Setup_Template_Save, Setup_Template_Apply, Setup_Template_Sync, Setup_Template_Unlink:
		ui_control_plane_rev += 1
		_, is_catalog := cmd.(Catalog_Set_Activation)
		id := ui_cp_data_u64(r.data, `"sync_change_id":`)
		if id == 0 do id = ui_cp_data_u64(r.data, `"change_id":`)
		if id != 0 do ui_control_plane_undo = {id, is_catalog ? "tools" : "templates"}
	case Grant_Create, Grant_Pause, Grant_Resume, Grant_Revoke, Grant_Narrow, Grant_Undo_Group, Ledger_Undo:
		ui_control_plane_rev += 1
		if _, is := cmd.(Ledger_Undo); is do ui_control_plane_undo = {}
	case Instruction_Plan:
		if c.apply do ui_control_plane_rev += 1
	// the native catalog sources' and the harnesses' stores: pi extensions, mods, accounts
	case Set_Pi_Extension, Mod_Approve, Mod_Disable, Mod_Revert, Mod_Reload, Mod_Propose,
	     Add_Claude_Account, Rename_Claude_Account, Remove_Claude_Account, Set_Claude_Account_Default,
	     Add_Antigravity_Account, Rename_Antigravity_Account, Remove_Antigravity_Account, Set_Antigravity_Account_Default:
		ui_control_plane_rev += 1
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

// The snapshot now (temp). Reads the stores; never writes one.
ui_control_plane_gather :: proc() -> (cp: Ui_Control_Plane) {
	cp.gathered = true
	cp.harnesses = ui_cp_harnesses()
	cp.pi_extensions = pi_integration_optional()
	cp.undo_change, cp.undo_area = ui_control_plane_undo.change_id, ui_control_plane_undo.area
	// the focused project and harness
	project, harness := ui_control_plane_focus(&state)
	if project != 0 {
		if ws, err := catalog_workspace_key(project); err == "" && ws != "" {
			cp.project, cp.workspace, cp.has_project = project, ws, true
		}
	}
	cp.harness = harness
	ui_cp_catalog(&cp)
	ui_cp_instructions(&cp)
	ui_cp_grants(&cp)
	return
}

// What the gather reads of the focus: the current session's project and its focused agent tab's
// harness ("" for another kind of tab). A switch between tabs that keeps both reads nothing new.
ui_control_plane_focus :: proc(s: ^State) -> (project: u64, harness: string) {
	for &os_ in s.open_sessions {
		if os_.id != s.current_session do continue
		project = os_.project_id
		if t := session_focused_tab(&os_); t != nil {
			#partial switch _ in t.kind {
			case Pi_Tab, Claude_Tab:
				harness = enum_wire_name(tab_harness(t^))
			}
		}
		return
	}
	return
}

@(private = "file")
ui_cp_harnesses :: proc() -> []Ui_Cp_Harness {
	out := make([]Ui_Cp_Harness, len(Harness), context.temp_allocator)
	for h in Harness {
		x := &out[int(h)]
		x.id = enum_wire_name(h)
		x.name = x.id
		for a in harness_adapters() do if a.id == x.id do x.name = a.name
		for it in harness_items {
			r := HARNESS_MANIFEST[it.row]
			if r.harness != h || r.kind != .Harness do continue
			x.state = enum_wire_name(it.state)
			x.version = strings.clone(it.version, context.temp_allocator)
			x.installed = it.state != .Missing
			break
		}
		if h == .Codex do x.signed_out = codex_login_state() == .Signed_Out
		if h == .Claude || h == .Codex || h == .Agy {
			accts := claude_accounts(h)
			labels := make([]string, len(accts), context.temp_allocator)
			for a, i in accts {
				labels[i] = strings.clone(a.label, context.temp_allocator)
				if a.chosen do x.chosen = labels[i]
			}
			x.accounts = labels
		}
	}
	return out
}

// The project and label of a workspace key (this machine's projects whose folder it is).
@(private = "file")
ui_cp_project_of :: proc(key: string) -> (u64, string) {
	for &p in state.projects {
		if p.machine != 0 || p.cwd == "" do continue
		clean, _ := filepath.clean(p.cwd, context.temp_allocator)
		if clean == key do return p.id, p.label != "" ? p.label : p.name
	}
	return 0, ""
}

@(private = "file")
ui_cp_catalog :: proc(cp: ^Ui_Control_Plane) {
	w08_lock()
	defer w08_unlock()
	f, _, _, err := catalog_load()
	if err != "" {
		cp.catalog_error = err
		return
	}
	tf, _, _, terr := templates_load()
	cp.templates_error = terr
	defs := catalog_defs(&f)
	gctx := Catalog_Context{}
	pctx := Catalog_Context{cp.workspace, cp.harness, ""}
	obs, has_tab := catalog_observed(cp.workspace, cp.harness)
	digest := cp.has_project ? catalog_digest(&f, defs, pctx) : ""
	tools := make([]Ui_Cp_Tool, len(defs), context.temp_allocator)
	for d, i in defs {
		t := &tools[i]
		t.name, t.owner, t.origin, t.version = d.name, d.owner, d.origin, d.version
		t.local, t.locked = d.project != "", d.locked
		t.global = catalog_resolve(&f, defs, gctx, d.id)
		if cp.has_project {
			t.project = catalog_resolve(&f, defs, pctx, d.id)
			catalog_runtime(&t.project, pctx, digest, obs, has_tab)
		}
	}
	cp.tools = tools
	links: []Template_Link
	if terr == "" do links = tf.links[:]
	known := catalog_known_workspaces(&f, links)
	cp.workspaces = make([]Ui_Cp_Workspace, len(known), context.temp_allocator)
	for k, i in known {
		id, label := ui_cp_project_of(k)
		cp.workspaces[i] = {key = k, project = id, label = label}
	}
	cp.compare = make([]Ui_Cp_Compare, len(defs), context.temp_allocator)
	for d, i in defs {
		c := &cp.compare[i]
		c.id = d.id
		c.global_on = tools[i].global.on
		c.cells = make([]Ui_Cp_Cell, len(known), context.temp_allocator)
		for k, j in known {
			r := catalog_resolve(&f, defs, {k, cp.harness, ""}, d.id)
			c.cells[j] = {r.on, r.source}
			if r.on != c.global_on do c.differs = true
		}
	}
	if terr != "" do return
	cp.templates = tf.templates[:]
	cp.links = make([]Ui_Cp_Link, len(tf.links), context.temp_allocator)
	for &l, i in tf.links {
		x := &cp.links[i]
		x.link = l
		x.project, x.label = ui_cp_project_of(l.project_id)
		if t := template_find(&tf, l.template_id); t != nil do x.preview = template_preview_sync(&f, defs, t, &l)
	}
}

@(private = "file")
ui_cp_instructions :: proc(cp: ^Ui_Control_Plane) {
	if idir := rule_instructions_dir(); idir != "" do cp.shared_path = strings.concatenate({idir, "/AGENTS.md"}, context.temp_allocator)
	plans := make([dynamic]Ui_Cp_Plan, context.temp_allocator)
	skipped := make([dynamic]string, context.temp_allocator)
	w08_lock()
	ev := instruction_evidence_load()
	w08_unlock()
	for a in harness_adapters() {
		input := instruction_plan_input(a, cp.workspace)
		p, perr := instruction_plan_resolve(input)
		if perr != "" {
			append(&skipped, a.id)
			continue
		}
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
	cp.grants, cp.groups, cp.propose_only, cp.grants_error = delegation_view_snapshot()
}
