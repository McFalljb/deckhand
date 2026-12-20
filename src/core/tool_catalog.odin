package core

// The tool catalog and resolver (Release-Plan §07, W08): one definition list for Skills,
// Subagents, Prompts, Extensions, Mods and MCP, one activation policy (a global default plus a
// workspace Inherit / On / Off) and one resolver that every consumer (Tools, Context, setup
// templates, Atlas, agents through catalog_list) reads. The effective instruction planner is
// here too (instruction_plan_resolve): the same "explain origin, applicability, observed
// revision and next action" for instruction layers.
//
// Resolution order (catalog_resolve), first match wins:
//   1. definition: unknown id, or a local definition of another workspace → Missing
//   2. target: an unknown harness, a harness the definition does not list, or a harness whose
//      matrix row (harness_caps.odin) cannot activate the kind → Unsupported; an externally
//      managed kind → External (informational, never a toggle)
//   3. restrictions: unreadable restriction data (fail closed), a project or model outside the
//      definition's scope (scope_matches), a required review not approved → Restricted
//   4. lock: the definition's own global default; workspaces and templates cannot change it
//   5. workspace activation On / Off (origin "user", or "template:<id>" when a setup template
//      wrote it) → Workspace / Template
//   6. the global default (the catalog's global On / Off, else the definition's default)
// Steps 1-4 run before any preference: overrides and templates never bypass them.
//
// Storage: <data_dir>/tool-catalog.json (CATALOG_VERSION), written only through the ledger
// (ledger_commit_files: atomic, backed up, undoable with ledger_undo, refused over intervening
// or out-of-band edits). An unreadable or newer file is never overwritten and fails closed:
// nothing resolves from it. Workspaces are keyed by the project's folder until W07's stable
// workspace ids. Runtime: a tab's applied revision is the resolution digest it reported
// (catalog_note_applied); without one a tool is Configured, and a harness without the evidence
// operation stays Unknown.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:strconv"
import "core:sync"
import "core:time"
import jg "../jsonguard"

CATALOG_FILE :: "tool-catalog.json"
CATALOG_VERSION :: 1
CATALOG_ID_MAX :: 128
CATALOG_MAX_DEFS :: 1024
CATALOG_MAX_WORKSPACES :: 512
INSTRUCTION_PLANS_DIR :: "instruction-plans"
INSTRUCTION_EVIDENCE_FILE :: "evidence.json"

Activation_Mode :: enum u8 {
	Inherit,
	On,
	Off,
}

ACTIVATION_MODE_NAMES := [Activation_Mode]string {
	.Inherit = "inherit",
	.On      = "on",
	.Off     = "off",
}

activation_mode_parse :: proc(s: string) -> (Activation_Mode, bool) {
	for name, m in ACTIVATION_MODE_NAMES do if s == name do return m, true
	return .Inherit, false
}

Tool_Runtime_State :: enum u8 {
	Unknown,
	Configured,
	Confirmed_Loaded,
	Pending_Reload,
	Restart_Required,
	Externally_Managed,
	Unavailable,
}

TOOL_RUNTIME_STATE_NAMES := [Tool_Runtime_State]string {
	.Unknown            = "unknown",
	.Configured         = "configured",
	.Confirmed_Loaded   = "confirmed_loaded",
	.Pending_Reload     = "pending_reload",
	.Restart_Required   = "restart_required",
	.Externally_Managed = "externally_managed",
	.Unavailable        = "unavailable",
}

// A definition. Enumerations are strings on disk, parsed fail-closed (an unknown kind or review
// state makes the definition invalid, never a default).
Tool_Def :: struct {
	id:              string,
	name:            string,
	kind:            string, // CAP_KIND_NAMES
	owner:           string, // "user", "agent", "deckhand"
	origin:          string, // where the definition lives (a path or a source name)
	version:         string,
	project:         string, // "" = global; else a local definition of this workspace only
	harnesses:       [dynamic]string, // supported targets; empty = any adapter that can activate the kind
	projects:        [dynamic]string, // restriction (scope_matches); empty = any
	models:          [dynamic]string, // restriction; empty = any
	review_required: bool,
	review:          string, // "approved" | "needs_review" | "rejected"
	locked:          bool,
	default_on:      bool,
	invalid:         bool, // restriction data that could not be read: blocked everywhere
	shadows_bundled:   bool   `json:"-"`, // runtime-only: native/global prompt shadows a bundled ("deckhand") prompt
	managed_shadow_id: string `json:"-"`, // runtime-only: managed prompt id ("prompt:<name>") that shadows this bundled prompt when active
}

// One stored workspace choice. origin: "user" or "template:<template id>".
Catalog_Entry :: struct {
	id:     string,
	mode:   string, // "on" | "off" (Inherit = no entry)
	origin: string,
}

Catalog_Workspace :: struct {
	key:          string,
	managed_only: string, // "" (inherit library default) | "on" | "off"
	tools:        [dynamic]Catalog_Entry,
}

Catalog_File :: struct {
	v:            int,
	managed_only: bool,
	defs:         [dynamic]Tool_Def,
	globals:      [dynamic]Catalog_Entry,
	workspaces:   [dynamic]Catalog_Workspace,
}

// A tool's activation as the resolver sees it in one workspace.
Tool_Activation :: struct {
	global:    Activation_Mode, // the catalog's global choice (Inherit = the definition's default)
	workspace: Activation_Mode,
	origin:    string,
}

Resolve_Source :: enum u8 {
	Missing,
	Unsupported,
	External,
	Restricted,
	Lock,
	Workspace,
	Template,
	Global,
}

RESOLVE_SOURCE_NAMES := [Resolve_Source]string {
	.Missing     = "missing",
	.Unsupported = "unsupported",
	.External    = "external",
	.Restricted  = "restricted",
	.Lock        = "lock",
	.Workspace   = "workspace",
	.Template    = "template",
	.Global      = "global",
}

Resolve_Step :: struct {
	step:    string,
	outcome: string,
}

Catalog_Context :: struct {
	workspace: string, // "" = the global view
	harness:   string, // "" = harness-agnostic
	model:     string,
}

Tool_Resolution :: struct {
	id:          string,
	kind:        string,
	on:          bool,
	source:      Resolve_Source,
	native:      bool,
	reason:      string,
	activation:  Tool_Activation,
	runtime:     Tool_Runtime_State,
	apply:       Cap_Apply,
	next_action: string,
	steps:       [dynamic]Resolve_Step,
}

// ---- store ----

@(private = "file")
catalog_store: struct {
	mu:           sync.Mutex, // one read-modify-write of the catalog and templates at a time
	dir_override: string, // heap (tests)
	observed:     map[u64]Catalog_Observation, // heap: running tab -> applied selection
}

// Tests: false leaves out the shared skills source (hermetic definitions).
catalog_skill_source := true
// Tests: false leaves out the other native sources (catalog_native_defs: hermetic definitions).
catalog_native_sources := true

catalog_dir :: proc(allocator := context.temp_allocator) -> string {
	if catalog_store.dir_override != "" do return strings.clone(catalog_store.dir_override, allocator)
	if home_root != "" do return strings.clone(strings.trim_right(home_root, "/"), allocator)
	return strings.trim_right(data_dir(allocator), "/")
}

catalog_file_path :: proc() -> string {
	d := catalog_dir()
	return d == "" ? "" : fmt.tprintf("%s/%s", d, CATALOG_FILE)
}

// Tests: points the catalog, setup templates and instruction plans at dir ("" = the data dir)
// and forgets every runtime observation.
w08_reset :: proc(dir_override := "") {
	h := runtime.heap_allocator()
	{
		sync.guard(&catalog_store.mu)
		delete(catalog_store.dir_override, h)
		catalog_store.dir_override = strings.clone(strings.trim_right(dir_override, "/"), h)
		for _, v in catalog_store.observed {
			delete(v.key, h)
			delete(v.digest, h)
		}
		clear(&catalog_store.observed)
	}
	library_store_reset()
	discovery_reset()
}

w08_lock :: proc() {sync.lock(&catalog_store.mu)}
w08_unlock :: proc() {sync.unlock(&catalog_store.mu)}

Catalog_Observation :: struct {key, digest: string}

// Keep observations per running tab. Two different revisions at once are
// not proof that every tab is current. A failed launch never gets here.
catalog_note_applied :: proc(workspace, harness, digest: string, tab_id: u64 = 0) {
	h := runtime.heap_allocator()
	sync.guard(&catalog_store.mu)
	if old, found := catalog_store.observed[tab_id]; found {
		delete_key(&catalog_store.observed, tab_id)
		delete(old.key, h)
		delete(old.digest, h)
	} else if digest == "" do return
	if digest != "" {
		if catalog_store.observed == nil do catalog_store.observed = make(map[u64]Catalog_Observation, h)
		catalog_store.observed[tab_id] = {fmt.aprintf("%s\x00%s", workspace, harness, allocator = h), strings.clone(digest, h)}
	}
	ui_control_plane_bump({.Catalog})
}

@(private)
catalog_observed :: proc(workspace, harness: string) -> (string, bool) {
	sync.guard(&catalog_store.mu)
	key := fmt.tprintf("%s\x00%s", workspace, harness)
	digest := ""
	for _, v in catalog_store.observed {
		if v.key != key do continue
		if digest != "" && digest != v.digest do return "", true
		digest = v.digest
	}
	return strings.clone(digest, context.temp_allocator), digest != ""
}

// A file of ours, read whole (temp). Missing: exists false, no error.
w08_read :: proc(path: string) -> (text: string, exists: bool, err: string) {
	return memory_read_text_nofollow(path)
}

// Loads the catalog from disk (used by library_store on cold/fresh loads).
@(private = "package")
catalog_load_disk :: proc(path: string, allocator := context.temp_allocator) -> (f: Catalog_File, text: string, exists: bool, err: string) {
	if path == "" do return {}, "", false, "no data directory"
	raw: string
	raw, exists, err = w08_read(path)
	if allocator != context.temp_allocator {
		text = strings.clone(raw, allocator)
		err = strings.clone(err, allocator)
	} else {
		text = raw
	}
	f.v = CATALOG_VERSION
	if err != "" || !exists do return
	// Reject explicit JSON null or wrong types for managed_only on root and workspaces
	// before struct unmarshaling, which would otherwise silently zero them to false / "".
	if val, perr := jg.parse_string(raw, allocator = context.temp_allocator); perr != nil {
		return {}, text, true, "tool-catalog.json is unreadable (left as it is)"
	} else if root, rok := val.(json.Object); !rok {
		return {}, text, true, "tool-catalog.json is unreadable (left as it is)"
	} else {
		if mo, has_mo := root["managed_only"]; has_mo {
			if _, bok := mo.(json.Boolean); !bok {
				return {}, text, true, "tool-catalog.json has invalid managed_only (left as it is)"
			}
		}
		if ws_val, has_ws := root["workspaces"]; has_ws {
			if ws_arr, aok := ws_val.(json.Array); aok {
				for elem in ws_arr {
					if wobj, wok := elem.(json.Object); wok {
						if wmo, has_wmo := wobj["managed_only"]; has_wmo {
							if _, sok := wmo.(json.String); !sok {
								return {}, text, true, "tool-catalog.json has invalid workspace managed_only (left as it is)"
							}
						}
					}
				}
			}
		}
	}
	if jg.unmarshal_string(raw, &f, allocator = allocator) != nil do return {}, text, true, "tool-catalog.json is unreadable (left as it is)"
	if f.v > CATALOG_VERSION do return {}, text, true, "tool-catalog.json is from a newer Deckhand"
	if len(f.defs) > CATALOG_MAX_DEFS || len(f.workspaces) > CATALOG_MAX_WORKSPACES do return {}, text, true, "tool-catalog.json is over its limits"
	// A shared skill's id belongs to the skills source (its lock, scope and review gate): a catalog
	// definition may never shadow one.
	for d in f.defs do if strings.has_prefix(d.id, "skill:") do return {}, text, true, fmt.aprintf("tool-catalog.json defines %q: skill: ids are the shared skills' (left as it is)", d.id, allocator = allocator)
	for w in f.workspaces do if !catalog_managed_only_valid(w.managed_only) {
		return {}, text, true, fmt.aprintf("tool-catalog.json has invalid managed_only %q for workspace %q (left as it is)", w.managed_only, w.key, allocator = allocator)
	}
	return
}

// Loads the catalog (temp). An unreadable or newer file is an error: callers fail closed.
// Warm reads come from library_store with zero disk I/O; mutators pass fresh = true.
catalog_load :: proc(fresh := false) -> (f: Catalog_File, text: string, exists: bool, err: string) {
	return library_catalog_load(fresh = fresh, allocator = context.temp_allocator)
}

w08_encode :: proc(v: $T) -> string {
	out, merr := json.marshal(v, {}, context.temp_allocator)
	if merr != nil do return ""
	return strings.concatenate({string(out), "\n"}, context.temp_allocator)
}

// One file write for w08_commit.
W08_Write :: struct {
	id:     string, // ledger entry id
	path:   string,
	before: string,
	exists: bool,
	after:  string,
	seed_empty: bool,
}

// Writes the changed files as one ledger group (one Undo restores them all, and refuses over a
// later change). Returns the change id of the first written file (0: nothing changed).
w08_commit :: proc(writes: []W08_Write, who, why, summary: string) -> (u64, string) {
	edits := make([dynamic]Ledger_File_Edit, context.temp_allocator)
	for w in writes {
		if w.exists && w.before == w.after do continue
		append(&edits, Ledger_File_Edit{
			root = filepath.dir(w.path), before = w.before, exists = w.exists, after = w.after, seed_empty = w.seed_empty,
			baseline_why = "initial pre-write snapshot",
			item = {id = w.id, kind = .Policy, path = w.path, who = who, why = why, diff_summary = summary},
		})
	}
	if len(edits) == 0 do return 0, ""
	if len(edits) > 1 do for &e in edits do e.item.link_group = true
	cid, cerr := ledger_commit_files(edits[:])
	if cerr == "" do library_store_note_w08_writes(writes)
	return cid, cerr
}

// ---- definitions ----

catalog_id_ok :: proc(id: string) -> bool {
	if len(id) == 0 || len(id) > CATALOG_ID_MAX do return false
	for c in transmute([]u8)id {
		ok := c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '-' || c == '_' || c == '.' || c == ':' || c == '/' || c == '@'
		if !ok do return false
	}
	return true
}

@(private = "package")
cap_kind_parse :: proc(s: string) -> (Cap_Kind, bool) {
	for name, k in CAP_KIND_NAMES do if s == name do return k, true
	return .Skills, false
}

// Every definition (temp): the catalog's own first, then the shared skills (skills.odin, their
// scope as restrictions). A duplicate id keeps the first.
catalog_defs :: proc(f: ^Catalog_File, only_workspace := "", global_only := false, use_discovery_cache := false, only_prompt_harness := "") -> []Tool_Def {
	out := make([dynamic]Tool_Def, 0, len(f.defs), context.temp_allocator)
	seen := make(map[string]bool, context.temp_allocator)
	for d in f.defs {
		if seen[d.id] do continue
		seen[d.id] = true
		append(&out, d)
	}
	if catalog_skill_source {
		records, _ := skills_list_records(context.temp_allocator)
		for r in records {
			if r.problem != "" || r.effective_status == "archived" do continue
			id := fmt.tprintf("skill:%s", r.meta.name)
			if seen[id] do continue
			seen[id] = true
			d := Tool_Def{id = id, name = r.meta.name, kind = "skills", owner = r.meta.created_by, origin = r.rel_path, version = fmt.tprintf("%d", r.meta.version)}
			d.locked = r.meta.locked
			d.invalid = r.meta.scope.invalid
			d.default_on = r.effective_status == "active"
			d.review_required = r.meta.created_by == "agent"
			d.review = r.effective_status == "active" ? "approved" : "needs_review"
			d.harnesses = make([dynamic]string, context.temp_allocator)
			d.projects = make([dynamic]string, context.temp_allocator)
			d.models = make([dynamic]string, context.temp_allocator)
			append(&d.harnesses, ..r.meta.scope.harnesses)
			append(&d.projects, ..r.meta.scope.projects)
			append(&d.models, ..r.meta.scope.models)
			append(&out, d)
		}
	}
	if catalog_native_sources do for d in catalog_native_defs(only_workspace, global_only, use_discovery_cache = use_discovery_cache, only_prompt_harness = only_prompt_harness) {
		key := d.project == "" ? d.id : fmt.tprintf("%s\x00%s", d.project, d.id)
		if seen[key] do continue
		seen[key] = true
		append(&out, d)
	}
	return out[:]
}


// One row per id; a same-named local file wins only in its workspace.
catalog_rows :: proc(defs: []Tool_Def, ws: string) -> []Tool_Def {
	rows := make([dynamic]Tool_Def, 0, len(defs), context.temp_allocator)
	index := make(map[string]int, context.temp_allocator)
	for d in defs {
		if i, seen := index[d.id]; seen {
			if d.project == ws || (d.project == "" && rows[i].project != ws) do rows[i] = d
			continue
		}
		index[d.id] = len(rows)
		append(&rows, d)
	}
	return rows[:]
}

catalog_def_find :: proc(defs: []Tool_Def, id: string, workspace := "") -> (^Tool_Def, bool) {
	fallback: ^Tool_Def
	for &d in defs do if d.id == id {
		if d.project == workspace do return &d, true
		if fallback == nil || d.project == "" do fallback = &d
	}
	return fallback, fallback != nil
}

catalog_workspace :: proc(f: ^Catalog_File, key: string, create := false) -> ^Catalog_Workspace {
	for &w in f.workspaces do if w.key == key do return &w
	if !create do return nil
	if f.workspaces.allocator.procedure == nil do f.workspaces.allocator = context.temp_allocator
	append(&f.workspaces, Catalog_Workspace{key = key, tools = make([dynamic]Catalog_Entry, context.temp_allocator)})
	return &f.workspaces[len(f.workspaces) - 1]
}

catalog_entry :: proc(list: ^[dynamic]Catalog_Entry, id: string) -> (^Catalog_Entry, int) {
	for &e, i in list do if e.id == id do return &e, i
	return nil, -1
}

// Sets (or with Inherit removes) one choice in a list of entries.
catalog_put :: proc(list: ^[dynamic]Catalog_Entry, id: string, mode: Activation_Mode, origin: string) {
	e, i := catalog_entry(list, id)
	if mode == .Inherit {
		if i >= 0 do ordered_remove(list, i)
		return
	}
	if e == nil {
		if list.allocator.procedure == nil do list.allocator = context.temp_allocator
		append(list, Catalog_Entry{id = id})
		e = &list[len(list) - 1]
	}
	e.mode = ACTIVATION_MODE_NAMES[mode]
	e.origin = origin
}

// The definition's global default with the catalog's global choice applied. An unreadable global
// choice is Off, never the default (as an unreadable workspace choice is).
catalog_global_on :: proc(f: ^Catalog_File, d: ^Tool_Def) -> (on: bool, mode: Activation_Mode) {
	on = d.default_on
	if e, _ := catalog_entry(&f.globals, d.id); e != nil {
		m, ok := activation_mode_parse(e.mode)
		if !ok do m = .Off
		if m != .Inherit {
			mode = m
			on = m == .On
		}
	}
	return
}

// Valid workspace managed_only values on disk: "" (inherit), "on" or "off".
catalog_managed_only_valid :: proc(s: string) -> bool {
	return s == "" || s == "on" || s == "off"
}

// Stored workspace override for "Only what Deckhand assigns" (.Inherit when absent/"").
catalog_workspace_managed_only :: proc(f: ^Catalog_File, workspace: string) -> Activation_Mode {
	if workspace != "" do if ws := catalog_workspace(f, workspace); ws != nil {
		switch ws.managed_only {
		case "on":  return .On
		case "off": return .Off
		}
	}
	return .Inherit
}

// Effective "Only what Deckhand assigns" policy for a workspace and optional harness.
// Global-only harnesses (e.g. Antigravity's shared profile) follow the library default across projects.
catalog_managed_only_effective :: proc(f: ^Catalog_File, workspace: string, harness := "") -> bool {
	if harness != "" {
		if a, ok := harness_adapter_find(harness); ok && a.global_only do return f.managed_only
	}
	switch catalog_workspace_managed_only(f, workspace) {
	case .On:      return true
	case .Off:     return false
	case .Inherit: return f.managed_only
	}
	return f.managed_only
}

// A restriction can stop resolution before preferences are read. The library
// still needs the stored choice, distinct from whether it takes effect.
catalog_workspace_choice :: proc(f: ^Catalog_File, workspace, id: string) -> (Activation_Mode, string) {
	if workspace != "" do if ws := catalog_workspace(f, workspace); ws != nil {
		if e, _ := catalog_entry(&ws.tools, id); e != nil {
			m, ok := activation_mode_parse(e.mode)
			return ok ? m : .Off, e.origin // unreadable choice: off, never on
		}
	}
	return .Inherit, ""
}

// ---- the resolver ----

catalog_targets_harness :: proc(d: Tool_Def, harness: string) -> bool {
	for h in d.harnesses do if strings.to_lower(strings.trim_space(h), context.temp_allocator) == harness do return true
	return len(d.harnesses) == 0
}

catalog_resolve :: proc(f: ^Catalog_File, defs: []Tool_Def, ctx: Catalog_Context, id: string, explain := true, roots: ^map[string]string = nil) -> (r: Tool_Resolution) {
	r.id = id
	if explain do r.steps = make([dynamic]Resolve_Step, 0, 6, context.temp_allocator)
	step :: proc(r: ^Tool_Resolution, s, outcome: string) {if cap(r.steps) > 0 do append(&r.steps, Resolve_Step{s, outcome})}
	stop :: proc(r: ^Tool_Resolution, src: Resolve_Source, reason: string) {
		r.on, r.source, r.reason = false, src, reason
		r.runtime = src == .External ? .Externally_Managed : .Unavailable
	}
	d, found := catalog_def_find(defs, id, ctx.workspace)
	if !found {
		step(&r, "definition", "not in the catalog")
		stop(&r, .Missing, "not in the catalog")
		return
	}
	r.kind = d.kind
	r.native = d.kind == "prompts" && d.owner == ctx.harness
	if d.project != "" && d.project != ctx.workspace {
		step(&r, "definition", "local to another workspace")
		stop(&r, .Missing, "a local definition of another workspace")
		return
	}
	step(&r, "definition", d.project != "" ? "local to this workspace" : "global")
	kind, kind_ok := cap_kind_parse(d.kind)
	row: Harness_Capability_Row
	if ctx.harness != "" {
		if _, ok := harness_adapter_find(ctx.harness); !ok {
			step(&r, "target", "unknown harness")
			stop(&r, .Unsupported, "unknown harness")
			return
		}
		if !kind_ok {
			step(&r, "target", "unknown kind")
			stop(&r, .Restricted, "unknown tool kind (fail closed)")
			return
		}
		if !catalog_targets_harness(d^, ctx.harness) {
			step(&r, "target", "not a supported target")
			stop(&r, .Unsupported, fmt.tprintf("not supported on %s", ctx.harness))
			return
		}
		row, _ = harness_caps_row(ctx.harness, kind)
		r.apply = row.apply
		if .Externally_Managed in row.ops {
			step(&r, "target", "externally managed")
			stop(&r, .External, fmt.tprintf("%s manages %s itself", ctx.harness, d.kind))
			return
		}
		if row.ops & {.Local_Activate, .Session_Select} == {} {
			step(&r, "target", "harness cannot activate this kind")
			stop(&r, .Unsupported, fmt.tprintf("%s cannot turn %s on or off", ctx.harness, d.kind))
			return
		}
		if required := catalog_required_extension(d, ctx.harness); required != "" && required != id {
			if _, present := catalog_def_find(defs, required); present && !catalog_resolve(f, defs, ctx, required, roots = roots).on {
				step(&r, "target", "registration extension off")
				stop(&r, .Restricted, fmt.tprintf("requires %s", required))
				return
			}
		}
		step(&r, "target", "supported")
	}
	if d.invalid || !kind_ok {
		step(&r, "restriction", "unreadable (fail closed)")
		stop(&r, .Restricted, "restriction data could not be read (fail closed)")
		return
	}
	if len(d.projects) > 0 || len(d.models) > 0 {
		// An axis that cannot be checked here (no workspace, no model) fails closed.
		switch {
		case len(d.projects) > 0 && ctx.workspace == "":
			step(&r, "restriction", "project-restricted")
			stop(&r, .Restricted, "restricted to some projects")
			return
		case len(d.models) > 0 && strings.trim_space(ctx.model) == "":
			step(&r, "restriction", "model unknown")
			stop(&r, .Restricted, "restricted to some models; the model is not known")
			return
		case !scope_matches(Artifact_Scope{projects = d.projects[:], models = d.models[:]}, ctx.workspace, "", ctx.model, roots):
			step(&r, "restriction", "outside the scope")
			stop(&r, .Restricted, "outside its project or model scope")
			return
		}
	}
	if d.review_required && d.review != "approved" {
		step(&r, "restriction", "review required")
		stop(&r, .Restricted, d.review == "rejected" ? "rejected in review" : "needs review")
		return
	}
	if d.managed_shadow_id != "" && d.managed_shadow_id != id {
		if sd, present := catalog_def_find(defs, d.managed_shadow_id, ctx.workspace); present && sd.managed_shadow_id == "" {
			if catalog_resolve(f, defs, ctx, d.managed_shadow_id, explain = false, roots = roots).on {
				step(&r, "restriction", fmt.tprintf("shadowed by %s", d.managed_shadow_id))
				stop(&r, .Restricted, fmt.tprintf("shadowed by active managed prompt %s", d.managed_shadow_id))
				return
			}
		}
	}
	step(&r, "restriction", "none")
	global_on, global_mode := catalog_global_on(f, d)
	r.activation.global = global_mode
	r.activation.workspace, r.activation.origin = catalog_workspace_choice(f, ctx.workspace, id)
	if d.locked {
		step(&r, "lock", "locked to the global default")
		r.on, r.source, r.reason = global_on, .Lock, "locked"
	} else if r.activation.workspace != .Inherit {
		from_template := strings.has_prefix(r.activation.origin, "template:")
		step(&r, from_template ? "template" : "workspace", ACTIVATION_MODE_NAMES[r.activation.workspace])
		r.on = r.activation.workspace == .On
		r.source = from_template ? .Template : .Workspace
		r.reason = from_template ? r.activation.origin : "this workspace's choice"
	} else {
		step(&r, "global", global_on ? "on" : "off")
		r.on, r.source = global_on, .Global
		r.reason = global_mode != .Inherit ? "the global choice" : "the definition's default"
	}
	r.runtime = .Configured
	return
}

catalog_managed_only_tracks_default :: proc(harness: string) -> bool {
	a, ok := harness_adapter_find(harness)
	return ok && a.managed_only_tracks_default
}

// The digest a tab applies: the tools on in one workspace for one harness, plus effective isolation policy.
catalog_digest :: proc(f: ^Catalog_File, defs: []Tool_Def, ctx: Catalog_Context) -> string {
	ids := make([dynamic]string, context.temp_allocator)
	for d in catalog_rows(defs, ctx.workspace) {
		r := catalog_resolve(f, defs, ctx, d.id)
		if r.on do append(&ids, d.id)
	}
	return catalog_digest_ids(ids[:], catalog_managed_only_effective(f, ctx.workspace, ctx.harness), catalog_managed_only_tracks_default(ctx.harness) && f.managed_only)
}

catalog_digest_ids :: proc(ids: []string, managed_only := false, managed_only_default := false) -> string {
	slice.sort(ids)
	joined := strings.join(ids, "\n", context.temp_allocator)
	if !managed_only && !managed_only_default do return customization_sha256_hex(joined)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, joined)
	if managed_only do strings.write_string(&b, "\n\x00managed_only=1")
	if managed_only_default do strings.write_string(&b, "\n\x00managed_only_default=1")
	return customization_sha256_hex(strings.to_string(b))
}

// Runtime state and next action for a resolution (after catalog_resolve). obs: the digest a
// running tab applied ("" with has_tab false = no running tab).
catalog_runtime :: proc(r: ^Tool_Resolution, ctx: Catalog_Context, digest: string, obs: string, has_tab: bool) {
	if r.runtime == .Externally_Managed || r.runtime == .Unavailable {
		r.next_action = r.runtime == .Externally_Managed ? "change it in the harness's own settings" : ""
		return
	}
	if ctx.harness == "" do return
	kind, _ := cap_kind_parse(r.kind)
	row, _ := harness_caps_row(ctx.harness, kind)
	switch {
	case !has_tab:
		r.runtime = .Configured
		r.next_action = fmt.tprintf("applies: %s", CAP_APPLY_NAMES[row.apply])
	case .Evidence not_in row.ops:
		r.runtime = .Unknown
		r.next_action = "the harness does not report what it loaded"
	case obs == digest && !r.on:
		r.runtime = .Configured
	case obs == digest && (kind == .Instructions || r.native):
		r.runtime = .Unknown // launching never proves the harness read a native file
	case obs == digest:
		r.runtime = .Confirmed_Loaded
	case .Restart in row.ops:
		// The observed digest describes launch arguments, not reloadable file contents.
		r.runtime = .Restart_Required
		r.next_action = "restart the tab on its conversation"
	case .Reload in row.ops:
		r.runtime = .Pending_Reload
		r.next_action = "reload the tab"
	case:
		r.runtime = .Unknown
		r.next_action = "start a new session"
	}
}

catalog_write_resolution :: proc(b: ^strings.Builder, r: Tool_Resolution) {
	strings.write_string(b, `{"id":`); json_quote(b, r.id)
	strings.write_string(b, `,"kind":`); json_quote(b, r.kind)
	fmt.sbprintf(b, `,"on":%v,"source":`, r.on)
	json_quote(b, RESOLVE_SOURCE_NAMES[r.source])
	strings.write_string(b, `,"reason":`); json_quote(b, r.reason)
	strings.write_string(b, `,"global":`); json_quote(b, ACTIVATION_MODE_NAMES[r.activation.global])
	strings.write_string(b, `,"workspace":`); json_quote(b, ACTIVATION_MODE_NAMES[r.activation.workspace])
	strings.write_string(b, `,"origin":`); json_quote(b, r.activation.origin)
	strings.write_string(b, `,"runtime":`); json_quote(b, TOOL_RUNTIME_STATE_NAMES[r.runtime])
	strings.write_string(b, `,"apply":`); json_quote(b, CAP_APPLY_NAMES[r.apply])
	strings.write_string(b, `,"next_action":`); json_quote(b, r.next_action)
	strings.write_string(b, `,"steps":[`)
	for s, i in r.steps {
		if i > 0 do strings.write_byte(b, ',')
		strings.write_string(b, `{"step":`); json_quote(b, s.step)
		strings.write_string(b, `,"outcome":`); json_quote(b, s.outcome)
		strings.write_byte(b, '}')
	}
	strings.write_string(b, "]}")
}

// Every workspace the catalog or a template link knows (sorted).
catalog_known_workspaces :: proc(f: ^Catalog_File, links: []Template_Link) -> []string {
	set := make(map[string]bool, context.temp_allocator)
	for w in f.workspaces do set[w.key] = true
	for l in links do set[l.project_id] = true
	out := make([dynamic]string, 0, len(set), context.temp_allocator)
	for k in set do append(&out, k)
	slice.sort(out[:])
	return out[:]
}

// Each tool's resolution in each workspace ("" first: the global view); differs: not the same
// in all of them.
catalog_compare_workspaces :: proc(b: ^strings.Builder, f: ^Catalog_File, defs: []Tool_Def, workspaces: []string, harness, model: string, paths: bool) {
	strings.write_string(b, `{"workspaces":[""`)
	for w in workspaces {
		strings.write_byte(b, ',')
		json_quote(b, uv_label(w, paths))
	}
	strings.write_string(b, `],"tools":[`)
	for d, i in catalog_rows(defs, "") {
		if i > 0 do strings.write_byte(b, ',')
		strings.write_string(b, `{"id":`); json_quote(b, d.id)
		strings.write_string(b, `,"in":[`)
		first := catalog_resolve(f, defs, {"", harness, model}, d.id)
		differs := false
		for w, j in workspaces {
			r := catalog_resolve(f, defs, {w, harness, model}, d.id)
			if r.on != first.on do differs = true
			if j > 0 do strings.write_byte(b, ',')
			fmt.sbprintf(b, `{{"on":%v,"source":`, r.on)
			json_quote(b, RESOLVE_SOURCE_NAMES[r.source])
			strings.write_byte(b, '}')
		}
		fmt.sbprintf(b, `],"global_on":%v,"differs":%v}}`, first.on, differs)
	}
	strings.write_string(b, "]}")
}

// One tool traced through the global view and every known workspace: each resolution with its steps.
catalog_trace_tool :: proc(b: ^strings.Builder, f: ^Catalog_File, defs: []Tool_Def, workspaces: []string, id, harness, model: string, paths: bool) {
	strings.write_string(b, `{"id":`); json_quote(b, id)
	strings.write_string(b, `,"in":[`)
	all := make([dynamic]string, 0, len(workspaces) + 1, context.temp_allocator)
	append(&all, "")
	append(&all, ..workspaces)
	for w, i in all {
		if i > 0 do strings.write_byte(b, ',')
		strings.write_string(b, `{"workspace":`); json_quote(b, uv_label(w, paths))
		strings.write_string(b, `,"resolution":`)
		catalog_write_resolution(b, catalog_resolve(f, defs, {w, harness, model}, id))
		strings.write_byte(b, '}')
	}
	strings.write_string(b, "]}")
}

// The workspace key of a project (this machine's only): its folder.
catalog_workspace_key :: proc(project_id: u64) -> (string, string) {
	if project_id == 0 do return "", ""
	p := find_project(project_id)
	if p == nil do return "", "unknown project"
	if p.machine != 0 do return "", "another machine's project"
	if p.cwd == "" do return "", "the project has no folder"
	clean, _ := filepath.clean(p.cwd, context.temp_allocator)
	return clean, ""
}

// ---- catalog_list, catalog_set_activation ----

Catalog_List :: struct {
	project_id: u64    `cmd:"omit"`,
	harness:    string `cmd:"omit,red=bytes"`,
	model:      string `cmd:"omit,red=bytes"`,
	kind:       string `cmd:"omit,red=bytes"`,
	trace:      string `cmd:"omit,red=bytes"`, // one tool id: its resolution in every workspace
	compare:    bool   `cmd:"omit"`, // every tool in every workspace
}

Catalog_Set_Activation :: struct {
	project_id: u64    `cmd:"omit"`, // 0 = the global default
	tool_id:    string `cmd:"red=bytes"`,
	mode:       string `cmd:"red=bytes"`, // inherit | on | off
	confirm:    string `cmd:"omit,red=token"`,
}

Catalog_Set_Policy :: struct {
	project_id:   u64    `cmd:"omit"`, // 0 = library default; else one project's override
	managed_only: string `cmd:"red=bytes"`, // library (project_id 0): on | off; project: inherit | on | off
	confirm:      string `cmd:"omit,red=token"`,
}

// A project tab (skills_resolve_caller_scope) sees its own project only: another project_id is
// refused, definitions local or scoped to other projects are withheld, and trace and compare
// cover its own workspace. The local user, Atlas and the Home tab see every workspace.
catalog_list_apply :: proc(c: Catalog_List, caller: Caller) -> (Result, bool) {
	sc, sc_err := skills_resolve_caller_scope(caller, c.project_id, "project tabs can only list the catalog for their own project")
	if sc_err != "" do return fail(sc_err), false
	project_id := c.project_id
	if sc.scoped do project_id = sc.session.project_id
	ws, werr := catalog_workspace_key(project_id)
	if werr != "" do return fail(werr), false
	harness := strings.to_lower(strings.trim_space(c.harness), context.temp_allocator)
	if harness != "" {
		if _, ok := harness_adapter_find(harness); !ok do return fail("unknown harness"), false
	}
	obs, has_tab := catalog_observed(ws, harness)
	w08_lock()
	defer w08_unlock()
	f, _, _, err := catalog_load()
	if err != "" do return fail(err), false
	tf, _, _, terr := templates_load()
	if terr != "" do return fail(terr), false
	defs := catalog_defs(&f)
	paths := !caller.web && !caller.hub
	ctx := Catalog_Context{ws, harness, strings.trim_space(c.model)}
	digest := catalog_digest(&f, defs, ctx)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"workspace":`); json_quote(&b, uv_label(ws, paths))
	strings.write_string(&b, `,"harness":`); json_quote(&b, harness)
	strings.write_string(&b, `,"digest":`); json_quote(&b, digest)
	fmt.sbprintf(&b, `,"managed_only_default":%v,"managed_only_here":`, f.managed_only)
	json_quote(&b, ACTIVATION_MODE_NAMES[catalog_workspace_managed_only(&f, ws)])
	fmt.sbprintf(&b, `,"managed_only_effective":%v`, catalog_managed_only_effective(&f, ws, harness))
	fmt.sbprintf(&b, `,"tab_observed":%v,"tools":[`, has_tab)
	n := 0
	if sc.scoped {
		mine := make([dynamic]Tool_Def, 0, len(defs), context.temp_allocator)
		for d in defs {
			if d.project != "" && d.project != ws do continue
			if len(d.projects) > 0 && (ws == "" || !scope_matches(Artifact_Scope{projects = d.projects[:]}, ws, "", "")) do continue
			append(&mine, d)
		}
		defs = mine[:]
	}
	for d in catalog_rows(defs, ws) {
		if c.kind != "" && d.kind != c.kind do continue
		r := catalog_resolve(&f, defs, ctx, d.id)
		catalog_runtime(&r, ctx, digest, obs, has_tab)
		if n > 0 do strings.write_byte(&b, ',')
		n += 1
		strings.write_string(&b, `{"name":`); json_quote(&b, d.name)
		strings.write_string(&b, `,"owner":`); json_quote(&b, d.owner)
		strings.write_string(&b, `,"origin":`); json_quote(&b, uv_label(d.origin, paths))
		strings.write_string(&b, `,"version":`); json_quote(&b, d.version)
		fmt.sbprintf(&b, `,"local":%v,"locked":%v,"resolution":`, d.project != "", d.locked)
		catalog_write_resolution(&b, r)
		strings.write_byte(&b, '}')
	}
	strings.write_byte(&b, ']')
	known := catalog_known_workspaces(&f, tf.links[:])
	if sc.scoped {
		only := make([dynamic]string, 0, 1, context.temp_allocator)
		if ws != "" do append(&only, ws)
		known = only[:]
	}
	if c.trace != "" {
		strings.write_string(&b, `,"trace":`)
		catalog_trace_tool(&b, &f, defs, known, c.trace, harness, ctx.model, paths)
	}
	if c.compare {
		strings.write_string(&b, `,"compare":`)
		catalog_compare_workspaces(&b, &f, defs, known, harness, ctx.model, paths)
	}
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

Catalog_Set_Activations :: struct {
	changes: []string `cmd:"red=len:count"`,
	confirm: string   `cmd:"omit,red=token"`,
}

catalog_set_activations_apply :: proc(c: Catalog_Set_Activations, caller: Caller) -> (Result, bool) {
	if len(c.changes) == 0 do return fail("changes is empty"), false
	changes := make([]Catalog_Set_Activation, len(c.changes), context.temp_allocator)
	for text, i in c.changes {
		project, _, rest := strings.partition(text, "/")
		id, _, mode := strings.partition(rest, "=")
		pid, ok := strconv.parse_u64(project, 10)
		if !ok || fmt.tprintf("%d", pid) != project || !catalog_id_ok(id) do return fail("expected project_id/tool_id=mode"), false
		changes[i] = {project_id = pid, tool_id = id, mode = mode}
	}
	return catalog_change_apply(changes, caller, true)
}

// Mutate only the uncommitted copy; even the last change may refuse.
catalog_change :: proc(f: ^Catalog_File, tf: ^Templates_File, defs: []Tool_Def, c: Catalog_Set_Activation) -> string {
	mode, mok := activation_mode_parse(c.mode)
	if !mok do return "mode must be inherit, on or off"
	ws, werr := catalog_workspace_key(c.project_id)
	if werr != "" do return werr
	d, found := catalog_def_find(defs, c.tool_id, ws)
	if !found do return "unknown tool"
	if ws == "" {
		if d.project != "" do return "a project-local tool has no library default"
		catalog_put(&f.globals, d.id, mode, "user")
		// A choice matching the new default follows future changes, unless
		// it overrides a template. Never erase the template's own selection.
		on, _ := catalog_global_on(f, d)
		for &w in f.workspaces {
			e, _ := catalog_entry(&w.tools, d.id)
			if e == nil || e.origin != "user" || e.mode != (on ? "on" : "off") do continue
			if link := template_link_find(tf, w.key); link != nil {
				if over, _ := catalog_selection_find(link.overrides[:], d.id); over != nil do continue
			}
			catalog_put(&w.tools, d.id, .Inherit, "user")
		}
	} else {
		if d.locked do return "locked: workspaces cannot change this tool"
		if d.project != "" && d.project != ws do return "a local definition of another workspace"
		w := catalog_workspace(f, ws, create = true)
		link := template_link_find(tf, ws)
		tpl := link != nil ? template_find(tf, link.template_id) : nil
		tsel := tpl != nil ? template_selection(tpl, link) : nil
		if sel, _ := catalog_selection_find(tsel, d.id); sel != nil {
			// A choice over a template's selection is a local override; Inherit drops the
			// override and takes the template's value again.
			if mode == .Inherit {
				catalog_selection_put(&link.overrides, d.id, .Inherit)
				tm, _ := activation_mode_parse(sel.mode)
				catalog_put(&w.tools, d.id, tm, fmt.tprintf("template:%s", tpl.id))
			} else {
				catalog_selection_put(&link.overrides, d.id, mode)
				catalog_put(&w.tools, d.id, mode, "user")
			}
		} else {
			on, _ := catalog_global_on(f, d)
			if (mode == .On) == on do mode = .Inherit
			catalog_put(&w.tools, d.id, mode, "user")
		}
		if len(w.tools) == 0 && w.managed_only == "" {
			for x, i in f.workspaces do if x.key == ws {ordered_remove(&f.workspaces, i); break}
		}
	}
	return ""
}

// Canonical store invariant for user choices. Template pins (including a
// user's explicit override of one) intentionally survive default changes.
catalog_check :: proc(f: ^Catalog_File, tf: ^Templates_File, defs: []Tool_Def) -> bool {
	seen := make(map[string]bool, context.temp_allocator)
	for d in defs {
		key := fmt.tprintf("%s\x00%s", d.project, d.id)
		if seen[key] do return false
		seen[key] = true
	}
	clear(&seen)
	for e in f.globals {
		if seen[e.id] do return false
		seen[e.id] = true
	}
	keys := make(map[string]bool, context.temp_allocator)
	for w in f.workspaces {
		if keys[w.key] do return false
		if !catalog_managed_only_valid(w.managed_only) do return false
		keys[w.key] = true
		clear(&seen)
		for e in w.tools {
			if seen[e.id] do return false
			seen[e.id] = true
			d, ok := catalog_def_find(defs, e.id, w.key)
			if !ok do continue // retained choice for a missing definition
			if d.locked do return false
			if on, _ := catalog_global_on(f, d); e.mode == (on ? "on" : "off") && e.origin == "user" {
				link := template_link_find(tf, w.key)
				if link == nil do return false
				if over, _ := catalog_selection_find(link.overrides[:], d.id); over == nil do return false
			}
		}
	}
	return true
}

catalog_change_apply :: proc(changes: []Catalog_Set_Activation, caller: Caller, batch: bool) -> (Result, bool) {
	if !customization_caller_may_mutate(caller) do return fail("only the local user can change tool activation"), false
	w08_lock()
	defer w08_unlock()
	f, before, exists, err := catalog_load(fresh = true)
	if err != "" do return fail(err), false
	tf, tbefore, texists, terr := templates_load(fresh = true)
	if terr != "" do return fail(terr), false
	defs := catalog_defs(&f)
	// Resolve project choices against the final library default regardless of checklist order.
	for global in ([2]bool{true, false}) do for c in changes {
		if (c.project_id == 0) != global do continue
		if why := catalog_change(&f, &tf, defs, c); why != "" do return fail(why), false
	}
	if len(f.workspaces) > CATALOG_MAX_WORKSPACES do return fail("too many workspaces"), false
	who := customization_ledger_who(caller)
	c := changes[0]
	ws, _ := catalog_workspace_key(c.project_id)
	summary := batch ? fmt.tprintf("%d tool assignments", len(changes)) : ws == "" ? fmt.tprintf("global %s: %s", c.tool_id, c.mode) : fmt.tprintf("%s in %s: %s", c.tool_id, ws, c.mode)
	// A first batch needs an undo target. Seed only its ledger snapshot,
	// never a file when opening the library. Don't create a template store.
	if batch && !exists do before = w08_encode(Catalog_File{v = CATALOG_VERSION})
	writes := []W08_Write{
		{id = "setup:catalog", path = catalog_file_path(), before = before, exists = exists, after = w08_encode(f), seed_empty = batch && !exists},
		{id = "setup:templates", path = templates_file_path(), before = tbefore, exists = texists, after = w08_encode(tf)},
	}
	if !texists do writes = writes[:1]
	cid, cerr := w08_commit(writes, who, "tool activation", summary)
	if cerr != "" do return fail(cerr), false
	when ODIN_TEST do assert(catalog_check(&f, &tf, defs))
	if batch do return {ok = true, data = fmt.tprintf(`{{"change_id":%d}}`, cid)}, false
	r := catalog_resolve(&f, defs, {ws, "", ""}, c.tool_id)
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"change_id":%d,"workspace":`, cid)
	json_quote(&b, ws)
	strings.write_string(&b, `,"resolution":`)
	catalog_write_resolution(&b, r)
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

catalog_set_policy_apply :: proc(c: Catalog_Set_Policy, caller: Caller) -> (Result, bool) {
	if !customization_caller_may_mutate(caller) do return fail("only the local user can change tool policy"), false
	mode, mok := activation_mode_parse(c.managed_only)
	if !mok do return fail("managed_only must be inherit, on or off"), false
	ws, werr := catalog_workspace_key(c.project_id)
	if werr != "" do return fail(werr), false
	if ws == "" && mode == .Inherit do return fail("library default must be on or off"), false
	w08_lock()
	defer w08_unlock()
	f, before, exists, err := catalog_load(fresh = true)
	if err != "" do return fail(err), false
	if ws == "" {
		f.managed_only = mode == .On
	} else {
		if mode == .Inherit {
			if w := catalog_workspace(&f, ws); w != nil {
				w.managed_only = ""
				if len(w.tools) == 0 {
					for x, i in f.workspaces do if x.key == ws {ordered_remove(&f.workspaces, i); break}
				}
			}
		} else {
			w := catalog_workspace(&f, ws, create = true)
			w.managed_only = ACTIVATION_MODE_NAMES[mode]
		}
	}
	if len(f.workspaces) > CATALOG_MAX_WORKSPACES do return fail("too many workspaces"), false
	who := customization_ledger_who(caller)
	summary := ws == "" ? fmt.tprintf("library managed_only: %s", c.managed_only) : fmt.tprintf("managed_only in %s: %s", ws, c.managed_only)
	if !exists do before = w08_encode(Catalog_File{v = CATALOG_VERSION})
	writes := []W08_Write{
		{id = "setup:catalog", path = catalog_file_path(), before = before, exists = exists, after = w08_encode(f), seed_empty = !exists},
	}
	cid, cerr := w08_commit(writes, who, "tool policy", summary)
	if cerr != "" do return fail(cerr), false
	when ODIN_TEST {
		tf, _, _, terr := templates_load(fresh = true)
		if terr == "" do assert(catalog_check(&f, &tf, catalog_defs(&f)))
	}
	here := catalog_workspace_managed_only(&f, ws)
	effective := catalog_managed_only_effective(&f, ws)
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"change_id":%d,"workspace":`, cid)
	json_quote(&b, ws)
	fmt.sbprintf(&b, `,"managed_only_default":%v,"managed_only_here":`, f.managed_only)
	json_quote(&b, ACTIVATION_MODE_NAMES[here])
	fmt.sbprintf(&b, `,"managed_only_effective":%v}}`, effective)
	return {ok = true, data = strings.to_string(b)}, false
}

// ---- the effective instruction planner ----

Instruction_Source :: struct {
	path:   string,
	text:   string,
	exists: bool,
}

Instruction_Plan_Input :: struct {
	harness:       string,
	workspace:     string,
	shared:        Instruction_Source,
	project:       Instruction_Source,
	addition:      Instruction_Source,
	addition_mode: Instruction_Override_Mode,
	natives:       []Instruction_Source,
}

Instruction_Delivery :: enum u8 {
	Excluded,
	Managed, // in the text Deckhand delivers
	Native, // the harness reads the file itself
}

INSTRUCTION_DELIVERY_NAMES := [Instruction_Delivery]string {
	.Excluded = "excluded",
	.Managed  = "managed",
	.Native   = "native",
}

Instruction_Layer :: struct {
	kind:     Instruction_Layer_Kind,
	path:     string,
	digest:   string, // "" = missing
	bytes:    int,
	delivery: Instruction_Delivery,
	reason:   string,
}

Effective_Instructions :: struct {
	harness:        string,
	workspace:      string,
	apply:          Cap_Apply,
	layers:         [dynamic]Instruction_Layer,
	conflicts:      [dynamic]string,
	managed_text:   string,
	managed_digest: string,
}

// The layers one harness gets, in its adapter's order; temp. Duplicates are delivered once: a
// managed layer whose text a native file already carries is excluded (no double instructions).
instruction_plan_resolve :: proc(input: Instruction_Plan_Input) -> (plan: Effective_Instructions, err: string) {
	a, ok := harness_adapter_find(input.harness)
	if !ok do return {}, "unknown harness"
	row, _ := harness_caps_row(a.id, .Instructions)
	if .Inspect not_in row.ops do return {}, "the harness has no instruction support"
	plan.harness, plan.workspace, plan.apply = a.id, input.workspace, row.apply
	plan.layers = make([dynamic]Instruction_Layer, context.temp_allocator)
	plan.conflicts = make([dynamic]string, context.temp_allocator)
	native_digests := make(map[string]string, context.temp_allocator) // digest -> path
	for n in input.natives do if n.exists && strings.trim_space(n.text) != "" do native_digests[customization_sha256_hex(n.text)] = n.path
	layer :: proc(kind: Instruction_Layer_Kind, s: Instruction_Source) -> Instruction_Layer {
		l := Instruction_Layer{kind = kind, path = s.path, bytes = len(s.text)}
		if s.exists do l.digest = customization_sha256_hex(s.text)
		return l
	}
	managed := make([dynamic]string, context.temp_allocator)
	managed_digests := make(map[string]string, context.temp_allocator)
	add_managed :: proc(plan: ^Effective_Instructions, l: ^Instruction_Layer, text: string, natives, seen: ^map[string]string, out: ^[dynamic]string) {
		if p, dup := natives[l.digest]; dup {
			l.delivery, l.reason = .Excluded, fmt.tprintf("the harness already reads the same text in %s", p)
			append(&plan.conflicts, fmt.tprintf("duplicate: %s and %s", l.path, p))
			return
		}
		if p, dup := seen[l.digest]; dup {
			l.delivery, l.reason = .Excluded, fmt.tprintf("same text as %s", p)
			return
		}
		seen[l.digest] = l.path
		l.delivery = .Managed
		append(out, text)
	}
	for kind in a.instruction_order {
		switch kind {
		case .Shared:
			l := layer(.Shared, input.shared)
			switch {
			case !input.shared.exists || strings.trim_space(input.shared.text) == "":
				l.reason = "no shared instructions"
			case input.addition_mode == .Replace:
				l.reason = "replaced by the harness addition"
			case:
				add_managed(&plan, &l, input.shared.text, &native_digests, &managed_digests, &managed)
			}
			append(&plan.layers, l)
		case .Project:
			l := layer(.Project, input.project)
			switch {
			case !input.project.exists || strings.trim_space(input.project.text) == "":
				l.reason = "no project instructions"
			case a.project_native != "" && filepath.base(input.project.path) == a.project_native:
				l.delivery, l.reason = .Native, "the harness reads it itself"
				managed_digests[l.digest] = l.path
			case:
				add_managed(&plan, &l, input.project.text, &native_digests, &managed_digests, &managed)
			}
			append(&plan.layers, l)
		case .Harness_Addition:
			l := layer(.Harness_Addition, input.addition)
			switch {
			case input.addition_mode == .Inherit:
				l.reason = "inherit: no harness addition"
			case !input.addition.exists || strings.trim_space(input.addition.text) == "":
				l.reason = "the addition file is missing or empty"
				if input.addition_mode == .Replace do append(&plan.conflicts, "replace mode with no addition: the harness gets no shared rules")
			case:
				add_managed(&plan, &l, input.addition.text, &native_digests, &managed_digests, &managed)
				l.reason = INSTRUCTION_OVERRIDE_MODE_NAMES[input.addition_mode]
			}
			append(&plan.layers, l)
		case .Native_Unmanaged:
			for n in input.natives {
				if !n.exists do continue
				l := layer(.Native_Unmanaged, n)
				l.delivery, l.reason = .Native, "unmanaged: the harness reads it itself"
				append(&plan.layers, l)
			}
			if input.addition_mode == .Replace && len(native_digests) > 0 {
				append(&plan.conflicts, "replace mode: native files still load beside the harness addition")
			}
		}
	}
	plan.managed_text = strings.join(managed[:], "\n", context.temp_allocator)
	plan.managed_digest = customization_sha256_hex(plan.managed_text)
	return
}

@(private = "package")
instruction_read_source :: proc(path: string) -> Instruction_Source {
	if path == "" do return {}
	if src, managed := library_instructions_read_if_managed(path); managed do return src
	text, exists, err := w08_read(path)
	if err != "" do return {path = path}
	return {path = path, text = text, exists = exists}
}

// The real sources of one harness in a workspace ("" = no project).
instruction_plan_input :: proc(a: Harness_Adapter, workspace: string) -> Instruction_Plan_Input {
	natives: []Native_Instruction_File
	if a.builtin {
		found := customization_discover_native_instructions(context.temp_allocator, only_project_for_path = workspace, include_projects = workspace != "")
		natives = found[:]
	}
	return instruction_plan_input_with_natives(a, workspace, natives)
}

@(private = "package")
instruction_plan_input_cached :: proc(
	a: Harness_Adapter,
	workspace: string,
	project_src: Instruction_Source,
	cached_natives: []Discovery_Native_Instruction,
	cached_ws_files: []Discovery_Workspace_Native_File,
	have_ws_files: bool,
) -> Instruction_Plan_Input {
	input := Instruction_Plan_Input{harness = a.id, workspace = workspace}
	idir := rule_instructions_dir()
	if idir != "" {
		shared_tf, idir_ok, idir_symlink := library_instructions_file("AGENTS.md")
		if !idir_symlink {
			if idir_ok {
				if shared_tf.err == "" {
					input.shared = {path = shared_tf.path, text = shared_tf.text, exists = shared_tf.exists}
				} else {
					input.shared = {path = shared_tf.path}
				}
				file := a.addition_file != "" ? a.addition_file : fmt.tprintf("%s.md", a.id)
				add_tf, add_ok, add_sym := library_instructions_file(file)
				if !add_sym {
					if add_ok {
						if add_tf.err == "" {
							input.addition = {path = add_tf.path, text = add_tf.text, exists = add_tf.exists}
						} else {
							input.addition = {path = add_tf.path}
						}
					} else {
						input.addition = {path = fmt.tprintf("%s/%s", idir, file)}
					}
				}
				if a.builtin {
					input.addition_mode = instruction_override_mode(a.id)
				} else if input.addition.exists && strings.trim_space(input.addition.text) != "" {
					input.addition_mode = .Append
				}
			} else {
				input.shared = {path = fmt.tprintf("%s/AGENTS.md", idir)}
				file := a.addition_file != "" ? a.addition_file : fmt.tprintf("%s.md", a.id)
				input.addition = {path = fmt.tprintf("%s/%s", idir, file)}
			}
		}
	}
	natives := make([dynamic]Instruction_Source, context.temp_allocator)
	if workspace != "" {
		input.project = project_src
		if have_ws_files {
			for wf in cached_ws_files {
				if wf.harness == a.id do append(&natives, wf.source)
			}
		} else {
			for rel in a.native_files do append(&natives, Instruction_Source{path = fmt.tprintf("%s/%s", workspace, rel)})
		}
	}
	if a.builtin {
		for nf in cached_natives {
			if nf.info.harness != a.id do continue
			if nf.source.exists do append(&natives, nf.source)
		}
	}
	input.natives = natives[:]
	return input
}

@(private = "package")
instruction_plan_input_with_natives :: proc(a: Harness_Adapter, workspace: string, native_instructions: []Native_Instruction_File) -> Instruction_Plan_Input {
	input := Instruction_Plan_Input{harness = a.id, workspace = workspace}
	idir := rule_instructions_dir()
	if idir != "" {
		shared_tf, idir_ok, idir_symlink := library_instructions_file("AGENTS.md")
		if !idir_symlink {
			if idir_ok {
				if shared_tf.err == "" {
					input.shared = {path = shared_tf.path, text = shared_tf.text, exists = shared_tf.exists}
				} else {
					input.shared = {path = shared_tf.path}
				}
				file := a.addition_file != "" ? a.addition_file : fmt.tprintf("%s.md", a.id)
				add_tf, add_ok, add_sym := library_instructions_file(file)
				if !add_sym {
					if add_ok {
						if add_tf.err == "" {
							input.addition = {path = add_tf.path, text = add_tf.text, exists = add_tf.exists}
						} else {
							input.addition = {path = add_tf.path}
						}
					} else {
						input.addition = {path = fmt.tprintf("%s/%s", idir, file)}
					}
				}
				if a.builtin {
					input.addition_mode = instruction_override_mode(a.id)
				} else if input.addition.exists && strings.trim_space(input.addition.text) != "" {
					input.addition_mode = .Append
				}
			} else {
				input.shared = {path = fmt.tprintf("%s/AGENTS.md", idir)}
				file := a.addition_file != "" ? a.addition_file : fmt.tprintf("%s.md", a.id)
				input.addition = {path = fmt.tprintf("%s/%s", idir, file)}
			}
		}
	}
	natives := make([dynamic]Instruction_Source, context.temp_allocator)
	if workspace != "" {
		input.project = instruction_read_source(fmt.tprintf("%s/AGENTS.md", workspace))
		// An absent one is kept too (exists false): evidence records it, so creating it later
		// makes the evidence stale. The planner skips sources that do not exist.
		for rel in a.native_files do append(&natives, instruction_read_source(fmt.tprintf("%s/%s", workspace, rel)))
	}
	if a.builtin {
		for nf in native_instructions {
			if nf.harness != a.id do continue
			s := instruction_read_source(nf.source_path)
			if s.exists do append(&natives, s)
		}
	}
	input.natives = natives[:]
	return input
}

// Per-target apply evidence: what was written where, from which sources.
Instruction_Evidence_Source :: struct {
	path:   string,
	digest: string, // "" = missing
}

Instruction_Evidence :: struct {
	harness:     string,
	workspace:   string,
	destination: string,
	digest:      string,
	change_id:   u64,
	status:      string, // "applied" | "unchanged" | "failed"
	error:       string,
	ts:          i64,
	sources:     [dynamic]Instruction_Evidence_Source,
}

Instruction_Evidence_File :: struct {
	v:       int,
	targets: [dynamic]Instruction_Evidence,
}

instruction_plans_dir :: proc() -> string {
	d := catalog_dir()
	return d == "" ? "" : fmt.tprintf("%s/%s", d, INSTRUCTION_PLANS_DIR)
}

// Where a harness's effective managed instructions for a workspace are materialized.
instruction_plan_destination :: proc(harness, workspace: string) -> string {
	name := workspace == "" ? "global" : customization_sha256_hex(workspace)[:16]
	return fmt.tprintf("%s/%s/%s.md", instruction_plans_dir(), harness, name)
}

@(private = "package")
instruction_evidence_load_disk :: proc(path: string, allocator := context.temp_allocator) -> Instruction_Evidence_File {
	f := Instruction_Evidence_File{v = 1}
	text, exists, err := w08_read(path)
	if err != "" || !exists do return f
	if jg.unmarshal_string(text, &f, allocator = allocator) != nil do return {v = 1}
	return f
}

instruction_evidence_load :: proc(fresh := false) -> Instruction_Evidence_File {
	return library_evidence_load(fresh = fresh, allocator = context.temp_allocator)
}

instruction_evidence_find :: proc(f: ^Instruction_Evidence_File, harness, workspace: string) -> (^Instruction_Evidence, int) {
	for &e, i in f.targets do if e.harness == harness && e.workspace == workspace do return &e, i
	return nil, -1
}

// Whether evidence still holds: every source and the destination as they were when applied.
// A file changed on disk (by anyone) makes it stale at once.
instruction_evidence_check :: proc(e: Instruction_Evidence) -> (fresh: bool, reason: string) {
	if e.status == "failed" do return false, fmt.tprintf("the last apply failed: %s", e.error)
	for s in e.sources {
		cur := instruction_read_source(s.path)
		d := cur.exists ? customization_sha256_hex(cur.text) : ""
		if d != s.digest do return false, fmt.tprintf("%s changed on disk", s.path)
	}
	cur := instruction_read_source(e.destination)
	if !cur.exists || customization_sha256_hex(cur.text) != e.digest do return false, fmt.tprintf("%s changed on disk", e.destination)
	return true, ""
}

// Writes each plan's managed text to its destination (atomic, backed up and undoable through the
// ledger: ledger_undo with the target's change_id), verifies it and records per-target evidence.
// One target failing leaves the others applied (partial); each says what happened. save_err: the
// evidence could not be recorded (the writes stand; the reply is partial).
instruction_plan_apply :: proc(plans: []Effective_Instructions, inputs: []Instruction_Plan_Input, who: string) -> (applied: []Instruction_Evidence, save_err: string) {
	out := make([dynamic]Instruction_Evidence, 0, len(plans), context.temp_allocator)
	ev := instruction_evidence_load(fresh = true)
	if ev.targets == nil do ev.targets = make([dynamic]Instruction_Evidence, context.temp_allocator)
	for p, i in plans {
		e := Instruction_Evidence{harness = p.harness, workspace = p.workspace, destination = instruction_plan_destination(p.harness, p.workspace), digest = p.managed_digest, ts = time.now()._nsec / 1_000_000_000}
		e.sources = make([dynamic]Instruction_Evidence_Source, context.temp_allocator)
		in_ := inputs[i]
		for s in ([]Instruction_Source{in_.shared, in_.project, in_.addition}) {
			if s.path == "" do continue
			append(&e.sources, Instruction_Evidence_Source{s.path, s.exists ? customization_sha256_hex(s.text) : ""})
		}
		for s in in_.natives do append(&e.sources, Instruction_Evidence_Source{s.path, s.exists ? customization_sha256_hex(s.text) : ""})
		dir := filepath.dir(e.destination)
		if _, derr := memory_ensure_dir_nofollow(dir); derr != "" {
			e.status, e.error = "failed", derr
		} else {
			before, exists, rerr := w08_read(e.destination)
			switch {
			case rerr != "":
				e.status, e.error = "failed", rerr
			case exists && before == p.managed_text:
				e.status = "unchanged"
			case:
				cid, cerr := w08_commit([]W08_Write{{id = fmt.tprintf("instruction-plan:%s:%s", p.harness, filepath.stem(e.destination)), path = e.destination, before = before, exists = exists, after = p.managed_text}}, who, "effective instructions", fmt.tprintf("%s instructions for %s (%d bytes)", p.harness, p.workspace == "" ? "global" : p.workspace, len(p.managed_text)))
				if cerr != "" {
					e.status, e.error = "failed", cerr
				} else {
					e.change_id, e.status = cid, "applied"
					// verify the destination holds exactly what was planned
					got, gexists, _ := w08_read(e.destination)
					if !gexists || customization_sha256_hex(got) != p.managed_digest do e.status, e.error = "failed", "destination does not hold the planned text"
				}
			}
		}
		if old, j := instruction_evidence_find(&ev, e.harness, e.workspace); old != nil {
			if e.status == "unchanged" do e.change_id = old.change_id
			ev.targets[j] = e
		} else {
			append(&ev.targets, e)
		}
		append(&out, e)
	}
	save_err = json_store_save(fmt.tprintf("%s/%s", instruction_plans_dir(), INSTRUCTION_EVIDENCE_FILE), ev)
	library_store_invalidate({.Evidence})
	return out[:], save_err
}

// ---- instruction_plan ----

Instruction_Plan :: struct {
	project_id: u64    `cmd:"omit"`,
	harness:    string `cmd:"omit,red=bytes"`, // "" = every adapter
	apply:      bool   `cmd:"omit"`, // write each plan's managed text (else: preview only)
	confirm:    string `cmd:"omit,red=token"`,
}

instruction_plan_apply_cmd :: proc(c: Instruction_Plan, caller: Caller) -> (Result, bool) {
	ws, werr := catalog_workspace_key(c.project_id)
	if werr != "" do return fail(werr), false
	want := strings.to_lower(strings.trim_space(c.harness), context.temp_allocator)
	if want != "" {
		if _, ok := harness_adapter_find(want); !ok do return fail("unknown harness"), false
	}
	if c.apply && !customization_caller_may_mutate(caller) do return fail("only the local user or a local agent can apply instructions"), false
	confirm_changed := false
	if c.apply && ((caller.kind != .UI && caller.kind != .Internal) || c.confirm != "") {
		what := want != "" ? fmt.tprintf("apply managed %s instructions?", want) : "apply managed instructions?"
		gr, go_on, ch := confirm_gate(c, .Fs_Write, caller, c.confirm, what)
		if !go_on do return gr, ch
		confirm_changed = ch
	}
	plans := make([dynamic]Effective_Instructions, context.temp_allocator)
	inputs := make([dynamic]Instruction_Plan_Input, context.temp_allocator)
	skipped := make([dynamic]string, context.temp_allocator)
	for a in harness_adapters() {
		if want != "" && a.id != want do continue
		input := instruction_plan_input(a, ws)
		p, perr := instruction_plan_resolve(input)
		if perr != "" {
			append(&skipped, a.id)
			continue
		}
		append(&plans, p)
		append(&inputs, input)
	}
	w08_lock()
	defer w08_unlock()
	applied: []Instruction_Evidence
	evidence_err: string
	if c.apply do applied, evidence_err = instruction_plan_apply(plans[:], inputs[:], customization_ledger_who(caller))
	ev := instruction_evidence_load()
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"workspace":`); json_quote(&b, ws)
	strings.write_string(&b, `,"plans":[`)
	for p, i in plans {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"harness":`); json_quote(&b, p.harness)
		strings.write_string(&b, `,"apply":`); json_quote(&b, CAP_APPLY_NAMES[p.apply])
		strings.write_string(&b, `,"layers":[`)
		for l, j in p.layers {
			if j > 0 do strings.write_byte(&b, ',')
			strings.write_string(&b, `{"kind":`); json_quote(&b, INSTRUCTION_LAYER_KIND_NAMES[l.kind])
			strings.write_string(&b, `,"path":`); json_quote(&b, l.path)
			strings.write_string(&b, `,"digest":`); json_quote(&b, l.digest)
			fmt.sbprintf(&b, `,"bytes":%d,"delivery":`, l.bytes)
			json_quote(&b, INSTRUCTION_DELIVERY_NAMES[l.delivery])
			strings.write_string(&b, `,"reason":`); json_quote(&b, l.reason)
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, `],"conflicts":[`)
		for x, j in p.conflicts {
			if j > 0 do strings.write_byte(&b, ',')
			json_quote(&b, x)
		}
		strings.write_string(&b, `],"managed_text":`); json_quote(&b, p.managed_text)
		strings.write_string(&b, `,"managed_digest":`); json_quote(&b, p.managed_digest)
		strings.write_string(&b, `,"destination":`); json_quote(&b, instruction_plan_destination(p.harness, ws))
		strings.write_string(&b, `,"evidence":`)
		if e, _ := instruction_evidence_find(&ev, p.harness, ws); e == nil {
			strings.write_string(&b, `{"status":"none"}`)
		} else {
			fresh, why := instruction_evidence_check(e^)
			strings.write_string(&b, `{"status":`); json_quote(&b, fresh && e.digest == p.managed_digest ? "fresh" : "stale")
			if fresh && e.digest != p.managed_digest do why = "the plan changed since it was applied"
			strings.write_string(&b, `,"reason":`); json_quote(&b, why)
			fmt.sbprintf(&b, `,"change_id":%d,"applied":`, e.change_id)
			json_quote(&b, e.status)
			strings.write_byte(&b, '}')
		}
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, `],"unsupported":[`)
	for s, i in skipped {
		if i > 0 do strings.write_byte(&b, ',')
		json_quote(&b, s)
	}
	strings.write_byte(&b, ']')
	if c.apply {
		partial := evidence_err != ""
		if partial {
			strings.write_string(&b, `,"evidence_error":`)
			json_quote(&b, evidence_err)
		}
		strings.write_string(&b, `,"targets":[`)
		for e, i in applied {
			if e.status == "failed" do partial = true
			if i > 0 do strings.write_byte(&b, ',')
			strings.write_string(&b, `{"harness":`); json_quote(&b, e.harness)
			strings.write_string(&b, `,"destination":`); json_quote(&b, e.destination)
			strings.write_string(&b, `,"status":`); json_quote(&b, e.status)
			strings.write_string(&b, `,"error":`); json_quote(&b, e.error)
			fmt.sbprintf(&b, `,"change_id":%d}}`, e.change_id)
		}
		fmt.sbprintf(&b, `],"partial":%v`, partial)
	}
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, confirm_changed
}
