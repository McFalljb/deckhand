package core

// W08 harness services (harness_caps.odin, tool_catalog.odin, setup_templates.odin): the
// capability matrix invariant, the resolver against a reference twin over every small
// combination, fail-closed refusals that leave the files as they were, instruction plans and
// stale evidence after an external edit, live-synced templates with local overrides and grouped,
// conflict-aware undo, and an invented harness adapter working through the same generic paths.

import "core:encoding/json"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import jg "../jsonguard"

@(private = "file")
W8_Env :: struct {
	using ir: IR_Env,
	proj_b:   string,
	proj_c:   string,
	home_dir: string,
}

@(private = "file")
w8_begin :: proc(t: ^testing.T, tag: string) -> W8_Env {
	e := W8_Env{ir = ir_env_begin(t, tag)}
	e.proj_b = fmt.tprintf("%s/proj-b", e.root)
	e.proj_c = fmt.tprintf("%s/proj-c", e.root)
	e.home_dir = fmt.tprintf("%s/home", e.root)
	for d in ([]string{e.proj_b, e.proj_c, e.home_dir, fmt.tprintf("%s/instructions", e.notes)}) do os.make_directory_all(d)
	append(&state.projects, Project{id = 43, name = "b", cwd = e.proj_b})
	append(&state.projects, Project{id = 44, name = "c", cwd = e.proj_c})
	w08_reset(e.data_root)
	catalog_skill_source = false
	catalog_native_sources = false
	customization_home_override = e.home_dir
	testing.cleanup(t, proc(p: rawptr) {
		customization_home_override = ""
		catalog_skill_source = true
		catalog_native_sources = true
		w08_reset()
	}, nil)
	return e
}

@(private = "file")
w8_def :: proc(id, kind: string, default_on := false) -> Tool_Def {
	return {id = id, name = id, kind = kind, owner = "user", origin = "test", review = "approved", default_on = default_on}
}

// Writes the catalog's definitions directly (as a user-created catalog file would hold them).
@(private = "file")
w8_seed_catalog :: proc(t: ^testing.T, defs: []Tool_Def) {
	f := Catalog_File{v = CATALOG_VERSION}
	f.defs = make([dynamic]Tool_Def, context.temp_allocator)
	append(&f.defs, ..defs)
	testing.expect(t, tk_write(catalog_file_path(), w08_encode(f)))
}

@(private = "file")
w8_obj :: proc(t: ^testing.T, r: Result, loc := #caller_location) -> json.Object {
	testing.expectf(t, r.ok, "command failed: %s", r.error, loc = loc)
	if !r.ok do return nil
	v, err := jg.parse_string(r.data, allocator = context.temp_allocator)
	testing.expectf(t, err == nil, "bad JSON %v: %s", err, r.data, loc = loc)
	o, _ := v.(json.Object)
	return o
}

@(private = "file")
w8_find :: proc(arr: json.Value, key, val: string) -> json.Object {
	a, _ := arr.(json.Array)
	for x in a {
		o, _ := x.(json.Object)
		if s, _ := o[key].(json.String); s == val do return o
	}
	return nil
}

@(private = "file")
w8_str :: proc(o: json.Object, key: string) -> string {
	s, _ := o[key].(json.String)
	return s
}

// A tool's resolution in catalog_list.
@(private = "file")
w8_res :: proc(t: ^testing.T, project: u64, harness, id: string, loc := #caller_location) -> json.Object {
	o := w8_obj(t, run_command(Catalog_List{project_id = project, harness = harness}, {kind = .UI}), loc)
	tool := w8_find(o["tools"], "name", id)
	testing.expectf(t, tool != nil, "%s not listed", id, loc = loc)
	r, _ := tool["resolution"].(json.Object)
	return r
}

@(private = "file")
w8_bool :: proc(o: json.Object, key: string) -> bool {
	b, _ := o[key].(json.Boolean)
	return bool(b)
}

@(private = "file")
w8_num :: proc(o: json.Object, key: string) -> int {
	f, _ := o[key].(json.Float)
	return int(f)
}

@(private = "file")
w8_read :: proc(path: string) -> string {
	b, _ := os.read_entire_file(path, context.temp_allocator)
	return string(b)
}

@(private = "file")
w8_templates_check :: proc(t: ^testing.T, loc := #caller_location) {
	tf, _, _, err := templates_load()
	testing.expect_value(t, err, "", loc = loc)
	testing.expect_value(t, setup_templates_check(&tf), "", loc = loc)
}

@(test)
w08_harness_caps_matrix_invariants :: proc(t: ^testing.T) {
	testing.expect_value(t, harness_caps_check(), "")
	// one row per kind for every built-in adapter (5 x 7)
	for a in HARNESS_ADAPTERS_BUILTIN {
		for k in Cap_Kind {
			_, ok := harness_caps_row(a.id, k)
			testing.expectf(t, ok, "%s has no %v row", a.id, k)
		}
		mods, _ := harness_caps_row(a.id, .Mods)
		testing.expectf(t, mods.ops == {}, "%s: mods are not agent tools", a.id)
	}
	// Claude user MCP is informational: externally managed, never a toggle.
	mcp, _ := harness_caps_row("claude", .MCP)
	testing.expect(t, .Externally_Managed in mcp.ops && mcp.ops & {.Local_Activate, .Session_Select, .Edit, .Create} == {} && mcp.apply == .None)
	// The invariant refuses a fake toggle, timing without the operation, and a mod "tool".
	bad := []Harness_Capability_Row{
		{harness = "x", kind = .MCP, ops = {.Inspect, .Externally_Managed, .Local_Activate}},
		{harness = "x", kind = .Skills, ops = {.Inspect, .Local_Activate}, apply = .Reload},
		{harness = "x", kind = .Mods, ops = {.Inspect}},
		{harness = "x", kind = .Skills, ops = {.Local_Activate}, apply = .Live},
		{harness = "x", kind = .Skills, ops = {.Inspect, .Local_Activate}, apply = .None},
	}
	for r in bad do testing.expectf(t, harness_caps_row_problem(r) != "", "accepted %v", r)
	// Registration refuses a built-in id, a bad id, a row the invariant refuses; leaves nothing behind.
	before := len(harness_adapters())
	testing.expect(t, harness_adapter_register({id = "pi"}, nil) != "")
	testing.expect(t, harness_adapter_register({id = "Bad Id"}, nil) != "")
	testing.expect(t, harness_adapter_register({id = "w8x"}, bad[:1]) != "")
	testing.expect_value(t, len(harness_adapters()), before)
	testing.expect_value(t, harness_caps_check(), "")
}

// The reference twin of the resolver's precedence (tool_catalog.odin header).
@(private = "file")
w8_ref :: proc(default_on: bool, global, ws: Activation_Mode, template, locked: bool, restriction, harness_case: int) -> (bool, Resolve_Source) {
	switch harness_case {
	case 2: return false, .External
	case 3, 4: return false, .Unsupported
	}
	if restriction != 0 do return false, .Restricted
	g := global == .Inherit ? default_on : global == .On
	if locked do return g, .Lock
	if ws != .Inherit do return ws == .On, template ? .Template : .Workspace
	return g, .Global
}

@(test)
w08_resolver_precedence_truth_table :: proc(t: ^testing.T) {
	root := tk_dir(t, "w8tt")
	ws := fmt.tprintf("%s/ws", root)
	other := fmt.tprintf("%s/other", root)
	os.make_directory_all(ws)
	os.make_directory_all(other)
	HARNESS := [5]struct {harness, kind: string}{{"", "skills"}, {"pi", "skills"}, {"claude", "mcp"}, {"codex", "prompts"}, {"nosuch", "skills"}}
	hits: [Resolve_Source]int
	n := 0
	for default_on in ([]bool{false, true}) do for global in Activation_Mode do for wsm in Activation_Mode do for template in ([]bool{false, true}) do for locked in ([]bool{false, true}) do for restriction in 0 ..< 5 do for hc in 0 ..< 5 {
		d := w8_def("tool:x", HARNESS[hc].kind, default_on)
		d.locked = locked
		switch restriction {
		case 1: d.review_required, d.review = true, "needs_review"
		case 2: d.invalid = true
		case 3: d.projects = make([dynamic]string, context.temp_allocator); append(&d.projects, other)
		case 4: d.models = make([dynamic]string, context.temp_allocator); append(&d.models, "haiku")
		}
		f := Catalog_File{v = 1}
		f.globals = make([dynamic]Catalog_Entry, context.temp_allocator)
		f.workspaces = make([dynamic]Catalog_Workspace, context.temp_allocator)
		catalog_put(&f.globals, d.id, global, "user")
		w := catalog_workspace(&f, ws, create = true)
		catalog_put(&w.tools, d.id, wsm, template ? "template:t1" : "user")
		defs := []Tool_Def{d}
		r := catalog_resolve(&f, defs, {ws, HARNESS[hc].harness, ""}, d.id)
		want_on, want_src := w8_ref(default_on, global, wsm, template, locked, restriction, hc)
		if r.on != want_on || r.source != want_src {
			testing.expectf(t, false, "default=%v global=%v ws=%v template=%v locked=%v restriction=%d harness=%v: got %v/%v want %v/%v (%s)", default_on, global, wsm, template, locked, restriction, HARNESS[hc], r.on, r.source, want_on, want_src, r.reason)
		}
		// always: a blocked tool is never on, whatever the preferences say
		if r.source <= .Restricted do testing.expect(t, !r.on)
		hits[r.source] += 1
		n += 1
	}
	testing.expect_value(t, n, 2 * 3 * 3 * 2 * 2 * 5 * 5)
	for src in Resolve_Source do if src != .Missing do testing.expectf(t, hits[src] > 0, "%v never hit", src)
	// a project inside the scope and a matching model pass; a local definition stays local
	d := w8_def("tool:y", "skills", true)
	d.projects = make([dynamic]string, context.temp_allocator)
	append(&d.projects, ws)
	d.models = make([dynamic]string, context.temp_allocator)
	append(&d.models, "haiku")
	f := Catalog_File{v = 1}
	testing.expect_value(t, catalog_resolve(&f, []Tool_Def{d}, {ws, "pi", "anthropic/claude-haiku-4-5"}, d.id).source, Resolve_Source.Global)
	testing.expect_value(t, catalog_resolve(&f, []Tool_Def{d}, {other, "pi", "anthropic/claude-haiku-4-5"}, d.id).source, Resolve_Source.Restricted)
	l := w8_def("tool:local", "skills", true)
	l.project = ws
	testing.expect_value(t, catalog_resolve(&f, []Tool_Def{l}, {ws, "pi", ""}, l.id).source, Resolve_Source.Global)
	testing.expect_value(t, catalog_resolve(&f, []Tool_Def{l}, {other, "pi", ""}, l.id).source, Resolve_Source.Missing)
	testing.expect_value(t, catalog_resolve(&f, []Tool_Def{l}, {ws, "pi", ""}, "tool:none").source, Resolve_Source.Missing)
}

@(test)
w08_catalog_fail_closed_refusals_and_undo :: proc(t: ^testing.T) {
	e := w8_begin(t, "w8cat")
	locked := w8_def("sk:locked", "skills", true)
	locked.locked = true
	review := w8_def("sk:review", "skills")
	review.review_required, review.review = true, "needs_review"
	w8_seed_catalog(t, []Tool_Def{locked, review, w8_def("sk:a", "skills"), w8_def("sk:on", "skills", true), w8_def("prompt:p", "prompts", true)})
	ui := Caller{kind = .UI}
	path := catalog_file_path()
	seeded := w8_read(path)

	// A lock refuses a workspace change and leaves the file as it was.
	r := run_command(Catalog_Set_Activation{project_id = 42, tool_id = "sk:locked", mode = "off"}, ui)
	testing.expect(t, !r.ok && strings.contains(r.error, "locked"), r.error)
	testing.expect_value(t, w8_read(path), seeded)
	// Unknown tool, bad mode, web caller: refused, unchanged.
	testing.expect(t, !run_command(Catalog_Set_Activation{project_id = 42, tool_id = "sk:nope", mode = "on"}, ui).ok)
	testing.expect(t, !run_command(Catalog_Set_Activation{project_id = 42, tool_id = "sk:a", mode = "maybe"}, ui).ok)
	testing.expect_value(t, w8_read(path), seeded)

	// A preference over a restriction is kept but never bypasses it (fail closed).
	r = run_command(Catalog_Set_Activation{project_id = 42, tool_id = "sk:review", mode = "on"}, ui)
	testing.expect(t, r.ok, r.error)
	res := w8_res(t, 42, "pi", "sk:review")
	testing.expect(t, w8_bool(res, "on") == false && w8_str(res, "source") == "restricted", fmt.tprint(res))

	// Workspace On, then undo restores the exact previous file.
	before := w8_read(path)
	// ... and its ledger change reaches the Ship's Log now: the supervisor's Atlas lists, just read,
	// are stale (no timer)
	saved_sup := ui_cp_live
	defer ui_cp_live = saved_sup
	ui_cp_live = {}
	keys := ui_cp_keys(42, "pi", false)
	ui_cp_live.cp_cache.atlas_ledger.valid, ui_cp_live.cp_cache.atlas_ledger.key, ui_cp_live.cp_cache.atlas_ledger.gen = true, keys.atlas_ledger, 1
	stale := ui_cp_stale(keys)
	testing.expect(t, .Atlas_Ledger not_in stale, "just read: Atlas's Ship's Log is fresh")
	r = run_command(Catalog_Set_Activation{project_id = 42, tool_id = "sk:a", mode = "on"}, ui)
	keys.atlas_ledger.ledger = ledger_generation() // the ledger alone, the rest as they were
	stale = ui_cp_stale(keys)
	testing.expect(t, .Atlas_Ledger in stale, "a tool activation's ledger change: the Ship's Log is read again now")
	o := w8_obj(t, r)
	cid := u64(w8_num(o, "change_id"))
	res = w8_res(t, 42, "pi", "sk:a")
	testing.expect(t, w8_bool(res, "on") == true && w8_str(res, "source") == "workspace", fmt.tprint(res))
	testing.expect(t, w8_bool(w8_res(t, 43, "pi", "sk:a"), "on") == false)
	u := run_command(Ledger_Undo{change_id = cid}, ui)
	testing.expect(t, u.ok, u.error)
	testing.expect_value(t, w8_read(path), before)
	// Re-adding a tool whose global default is on stores Inherit, not a pinned On.
	r = run_command(Catalog_Set_Activation{project_id = 42, tool_id = "sk:on", mode = "off"}, ui)
	testing.expect(t, r.ok)
	r = run_command(Catalog_Set_Activation{project_id = 42, tool_id = "sk:on", mode = "on"}, ui)
	res = w8_res(t, 42, "pi", "sk:on")
	testing.expect(t, w8_str(res, "source") == "global" && w8_bool(res, "on") == true, fmt.tprint(res))

	// Runtime: no tab = configured; a tab on an older digest = restart (pi); the same = loaded.
	testing.expect_value(t, w8_str(res, "runtime"), "configured")
	catalog_note_applied(e.proj_dir, "pi", "old")
	testing.expect_value(t, w8_str(w8_res(t, 42, "pi", "sk:on"), "runtime"), "restart_required")
	lo := w8_obj(t, run_command(Catalog_List{project_id = 42, harness = "pi"}, ui))
	catalog_note_applied(e.proj_dir, "pi", w8_str(lo, "digest"))
	testing.expect_value(t, w8_str(w8_res(t, 42, "pi", "sk:on"), "runtime"), "confirmed_loaded")
	catalog_note_applied(e.proj_dir, "claude", "old")
	testing.expect_value(t, w8_str(w8_res(t, 42, "claude", "prompt:p"), "runtime"), "restart_required")
	// Claude applies skills by itself and reports nothing: Unknown stays unknown.
	testing.expect_value(t, w8_str(w8_res(t, 42, "claude", "sk:on"), "runtime"), "unknown")

	// trace and compare name every workspace
	tr := w8_obj(t, run_command(Catalog_List{trace = "sk:on", compare = true}, ui))
	trace, _ := tr["trace"].(json.Object)
	testing.expect(t, w8_find(trace["in"], "workspace", e.proj_dir) != nil, fmt.tprint(tr))

	// An unreadable catalog fails closed: every command refuses, nothing is overwritten.
	testing.expect(t, tk_write(path, "{broken"))
	testing.expect(t, !run_command(Catalog_List{project_id = 42}, ui).ok)
	testing.expect(t, !run_command(Catalog_Set_Activation{project_id = 42, tool_id = "sk:a", mode = "on"}, ui).ok)
	testing.expect_value(t, w8_read(path), "{broken")
}

@(test)
w08_instruction_plan_layers_and_stale_evidence :: proc(t: ^testing.T) {
	// Pure: each adapter's own order; native project file not duplicated; replace drops shared.
	shared := Instruction_Source{"/n/AGENTS.md", "shared rules\n", true}
	project := Instruction_Source{"/p/AGENTS.md", "project rules\n", true}
	add := Instruction_Source{"/n/CLAUDE.md", "claude only\n", true}
	pi, perr := instruction_plan_resolve({harness = "pi", workspace = "/p", shared = shared, project = project})
	testing.expect_value(t, perr, "")
	testing.expect_value(t, pi.managed_text, "shared rules\n")
	for l in pi.layers do if l.kind == .Project do testing.expect_value(t, l.delivery, Instruction_Delivery.Native)
	cl, _ := instruction_plan_resolve({harness = "claude", workspace = "/p", shared = shared, project = project, addition = add, addition_mode = .Append})
	testing.expect_value(t, cl.managed_text, "shared rules\n\nproject rules\n\nclaude only\n")
	// Editing the Claude addition does not change pi.
	add2 := add
	add2.text = "claude changed\n"
	cl2, _ := instruction_plan_resolve({harness = "claude", workspace = "/p", shared = shared, project = project, addition = add2, addition_mode = .Append})
	pi2, _ := instruction_plan_resolve({harness = "pi", workspace = "/p", shared = shared, project = project, addition = add2, addition_mode = .Inherit})
	testing.expect(t, cl2.managed_digest != cl.managed_digest && pi2.managed_digest == pi.managed_digest)
	rep, _ := instruction_plan_resolve({harness = "claude", shared = shared, addition = add, addition_mode = .Replace, natives = []Instruction_Source{{"/h/CLAUDE.md", "native\n", true}}})
	testing.expect_value(t, rep.managed_text, "claude only\n")
	testing.expect(t, len(rep.conflicts) > 0)
	dup, _ := instruction_plan_resolve({harness = "claude", shared = shared, natives = []Instruction_Source{{"/h/CLAUDE.md", "shared rules\n", true}}})
	testing.expect_value(t, dup.managed_text, "")
	_, uerr := instruction_plan_resolve({harness = "nosuch"})
	testing.expect(t, uerr != "")

	// Real files through the command: apply, evidence fresh; an external edit makes it stale at once.
	e := w8_begin(t, "w8ins")
	ui := Caller{kind = .UI}
	idir := fmt.tprintf("%s/instructions", e.notes)
	testing.expect(t, tk_write(fmt.tprintf("%s/AGENTS.md", idir), "global rules\n"))
	testing.expect(t, tk_write(fmt.tprintf("%s/CLAUDE.md", idir), "claude addition\n"))
	native := fmt.tprintf("%s/CLAUDE.md", e.proj_dir)
	testing.expect(t, tk_write(native, "project claude native\n"))
	o := w8_obj(t, run_command(Instruction_Plan{project_id = 42, harness = "claude", apply = true}, ui))
	testing.expect(t, w8_bool(o, "partial") == false, fmt.tprint(o))
	target := w8_find(o["targets"], "harness", "claude")
	testing.expect_value(t, w8_str(target, "status"), "applied")
	dest := w8_str(target, "destination")
	testing.expect_value(t, w8_read(dest), "global rules\n\nclaude addition\n")
	cid := u64(w8_num(target, "change_id"))
	plan_ev :: proc(t: ^testing.T) -> json.Object {
		o := w8_obj(t, run_command(Instruction_Plan{project_id = 42, harness = "claude"}, {kind = .UI}))
		p := w8_find(o["plans"], "harness", "claude")
		ev, _ := p["evidence"].(json.Object)
		return ev
	}
	testing.expect_value(t, w8_str(plan_ev(t), "status"), "fresh")
	testing.expect(t, tk_write(native, "edited outside Deckhand\n"))
	ev := plan_ev(t)
	testing.expect(t, w8_str(ev, "status") == "stale" && strings.contains(w8_str(ev, "reason"), native), fmt.tprint(ev))
	testing.expect(t, tk_write(native, "project claude native\n"))
	testing.expect_value(t, w8_str(plan_ev(t), "status"), "fresh")
	testing.expect(t, tk_write(dest, "tampered\n"))
	testing.expect_value(t, w8_str(plan_ev(t), "status"), "stale")
	// The destination was changed after apply: undo refuses rather than overwrite it.
	testing.expect(t, !run_command(Ledger_Undo{change_id = cid}, ui).ok)
	testing.expect_value(t, w8_read(dest), "tampered\n")

	// Partial application per target: one destination unwritable, the others still applied.
	pi_dest := instruction_plan_destination("pi", e.proj_dir)
	os.make_directory_all(pi_dest) // a folder where the file goes
	o = w8_obj(t, run_command(Instruction_Plan{project_id = 42, apply = true}, ui))
	testing.expect(t, w8_bool(o, "partial") == true, fmt.tprint(o))
	testing.expect_value(t, w8_str(w8_find(o["targets"], "harness", "pi"), "status"), "failed")
	testing.expect_value(t, w8_str(w8_find(o["targets"], "harness", "codex"), "status"), "applied")
}

@(test)
w08_template_live_sync_overrides_and_grouped_undo :: proc(t: ^testing.T) {
	e := w8_begin(t, "w8tpl")
	ui := Caller{kind = .UI}
	review := w8_def("sk:r", "skills")
	review.review_required, review.review = true, "needs_review"
	w8_seed_catalog(t, []Tool_Def{w8_def("sk:a", "skills"), w8_def("sk:b", "skills"), w8_def("prompt:c", "prompts"), review, w8_def("mcp:x", "mcp")})
	cpath, tpath := catalog_file_path(), templates_file_path()

	// References only: a malformed or secret-looking selection is refused.
	testing.expect(t, !run_command(Setup_Template_Save{name = "Bad", harness = "claude", selections = []string{"token=sk-secret"}}, ui).ok)
	testing.expect(t, !run_command(Setup_Template_Save{name = "Bad", harness = "nosuch"}, ui).ok)

	o := w8_obj(t, run_command(Setup_Template_Save{name = "Review setup", harness = "claude", selections = []string{"sk:a=on", "sk:b=off", "sk:r=on", "sk:gone=on", "mcp:x=on"}}, ui))
	id := w8_str(o, "id")
	testing.expect_value(t, id, "review-setup")
	for p in ([]u64{42, 43}) {
		testing.expect(t, run_command(Setup_Template_Apply{template_id = id, project_id = p}, ui).ok)
	}
	ap := w8_obj(t, run_command(Setup_Template_Apply{template_id = id, project_id = 44, mode = "pinned"}, ui))
	pv, _ := ap["preview"].(json.Object)
	want := [?][2]string{{"sk:a", "applies"}, {"sk:b", "applies"}, {"sk:r", "blocked"}, {"sk:gone", "missing"}, {"mcp:x", "unmanaged"}}
	for kv in want do testing.expectf(t, w8_str(w8_find(pv["items"], "id", kv[0]), "status") == kv[1], "%s: %v", kv[0], pv)
	w8_templates_check(t)

	// A local override in project 42.
	testing.expect(t, run_command(Catalog_Set_Activation{project_id = 42, tool_id = "sk:a", mode = "off"}, ui).ok)
	// Edit (rev 2) without sync: the preview says what would happen, nothing moves.
	cat_before_edit := w8_read(cpath)
	o = w8_obj(t, run_command(Setup_Template_Save{id = id, name = "Review setup", harness = "claude", selections = []string{"sk:a=on", "sk:b=on", "prompt:c=on"}}, ui))
	testing.expect(t, w8_num(o, "rev") == 2 && w8_num(o, "sync_change_id") == 0, fmt.tprint(o))
	testing.expect_value(t, w8_str(w8_find(w8_find(o["previews"], "project_id", e.proj_dir)["items"], "id", "sk:a"), "status"), "overridden_locally")
	testing.expect_value(t, w8_read(cpath), cat_before_edit)

	cat_pre, tpl_pre := w8_read(cpath), w8_read(tpath)
	s := w8_obj(t, run_command(Setup_Template_Sync{template_id = id}, ui))
	sync_cid := u64(w8_num(s, "change_id"))
	testing.expect(t, sync_cid > 0 && w8_num(s, "synced") == 2, fmt.tprint(s))
	w8_templates_check(t)
	// Live B follows; A keeps its override; pinned C stays at rev 1.
	on :: proc(t: ^testing.T, p: u64, id: string) -> bool {return w8_bool(w8_res(t, p, "claude", id), "on") == true}
	testing.expect(t, on(t, 43, "sk:a") && on(t, 43, "sk:b") && on(t, 43, "prompt:c"))
	testing.expect(t, !on(t, 42, "sk:a") && on(t, 42, "sk:b") && on(t, 42, "prompt:c"))
	testing.expect(t, on(t, 44, "sk:a") && !on(t, 44, "sk:b") && !on(t, 44, "prompt:c"))
	testing.expect_value(t, w8_str(w8_res(t, 43, "claude", "sk:b"), "source"), "template")

	// One undo restores every project and the links exactly (one group over both files).
	u := run_command(Ledger_Undo{change_id = sync_cid}, ui)
	testing.expect(t, u.ok, u.error)
	testing.expect_value(t, w8_read(cpath), cat_pre)
	testing.expect_value(t, w8_read(tpath), tpl_pre)
	w8_templates_check(t)
	testing.expect(t, !on(t, 43, "prompt:c"))

	// A later edit makes the sync's undo refuse (conflict-aware), and nothing moves.
	s = w8_obj(t, run_command(Setup_Template_Sync{template_id = id}, ui))
	sync_cid = u64(w8_num(s, "change_id"))
	testing.expect(t, run_command(Catalog_Set_Activation{project_id = 43, tool_id = "sk:b", mode = "off"}, ui).ok)
	mid_c, mid_t := w8_read(cpath), w8_read(tpath)
	testing.expect(t, !run_command(Ledger_Undo{change_id = sync_cid}, ui).ok)
	testing.expect(t, w8_read(cpath) == mid_c && w8_read(tpath) == mid_t)
	// The override made after the sync is kept by the next sync.
	s = w8_obj(t, run_command(Setup_Template_Sync{template_id = id}, ui))
	testing.expect(t, !on(t, 43, "sk:b"))

	// An out-of-band edit of the catalog after a sync: undo refuses and keeps the edit.
	s = w8_obj(t, run_command(Setup_Template_Sync{template_id = id}, ui))
	sync_cid = u64(w8_num(s, "change_id"))
	edited := strings.concatenate({w8_read(cpath), " "}, context.temp_allocator)
	testing.expect(t, tk_write(cpath, edited))
	testing.expect(t, !run_command(Ledger_Undo{change_id = sync_cid}, ui).ok)
	testing.expect_value(t, w8_read(cpath), edited)

	// Unknown keys (a credential smuggled into the file) are never written back.
	tp := w8_read(tpath)
	testing.expect(t, tk_write(tpath, strings.concatenate({`{"credentials":"sk-secret",`, tp[1:]}, context.temp_allocator)))
	testing.expect(t, run_command(Setup_Template_Save{id = id, name = "Review setup", harness = "claude", selections = []string{"sk:a=on"}}, ui).ok)
	testing.expect(t, !strings.contains(w8_read(tpath), "sk-secret"))

	// Unlink keeps the project's activations as its own.
	testing.expect(t, run_command(Setup_Template_Unlink{project_id = 43}, ui).ok)
	testing.expect_value(t, w8_str(w8_res(t, 43, "claude", "sk:a"), "source"), "workspace")
	w8_templates_check(t)
}

// Release-Preflight §4: an invented local harness with terminals, instructions and one tool kind
// (prompts), no runtime acknowledgement and no reload, through setup, Context, Tools, templates,
// instructions and recovery with no harness-specific code.
@(test)
w08_unfamiliar_fixture_adapter_proof :: proc(t: ^testing.T) {
	ID :: "fixturebox"
	// No branch names it, and the generic services name no harness at all.
	for src in ([]string{#load("harness_caps.odin", string), #load("tool_catalog.odin", string), #load("setup_templates.odin", string)}) {
		testing.expect(t, !strings.contains(src, ID))
	}
	for src in ([]string{#load("tool_catalog.odin", string), #load("setup_templates.odin", string)}) {
		for h in ([]string{`"pi"`, `"claude"`, `"codex"`, `"agy"`, `"copilot"`}) do testing.expectf(t, !strings.contains(src, h), "a generic service names %s", h)
	}
	e := w8_begin(t, "w8fx")
	ui := Caller{kind = .UI}
	reg :: proc() -> string {
		return harness_adapter_register(
			{id = ID, name = "Fixture Box", terminals = true, instruction_order = []Instruction_Layer_Kind{.Shared, .Project, .Harness_Addition, .Native_Unmanaged}, native_files = []string{"FIXTURE.md"}},
			[]Harness_Capability_Row{
				{harness = ID, kind = .Instructions, ops = {.Inspect, .Edit, .Local_Activate}, apply = .Next_Launch},
				{harness = ID, kind = .Prompts, ops = {.Inspect, .Create, .Edit, .Local_Activate, .Session_Select}, apply = .Next_Launch},
			},
		)
	}
	testing.expect_value(t, reg(), "")
	defer harness_adapter_unregister(ID)
	testing.expect_value(t, harness_caps_check(), "")

	// Setup: the same projection, the same keys as a built-in adapter.
	keys :: proc(o: json.Object) -> string {
		ks := make([dynamic]string, context.temp_allocator)
		for k in o do append(&ks, k)
		slice_sort_strings(ks[:])
		return strings.join(ks[:], ",", context.temp_allocator)
	}
	fx := w8_obj(t, run_command(Harness_Capabilities{harness = ID}, ui))
	pi := w8_obj(t, run_command(Harness_Capabilities{harness = "pi"}, ui))
	fa, _ := fx["adapters"].(json.Array)
	pa, _ := pi["adapters"].(json.Array)
	testing.expect(t, len(fa) == 1 && len(pa) == 1)
	testing.expect_value(t, keys(fa[0].(json.Object)), keys(pa[0].(json.Object)))
	testing.expect_value(t, keys(w8_find(fa[0].(json.Object)["rows"], "kind", "prompts")), keys(w8_find(pa[0].(json.Object)["rows"], "kind", "prompts")))

	// Tools and Context: prompts resolve; skills are unsupported; Unknown stays unknown.
	w8_seed_catalog(t, []Tool_Def{w8_def("prompt:c", "prompts", true), w8_def("sk:a", "skills", true)})
	r := w8_res(t, 42, ID, "prompt:c")
	testing.expect(t, w8_bool(r, "on") == true && w8_str(r, "runtime") == "configured" && w8_str(r, "apply") == "next_launch", fmt.tprint(r))
	testing.expect_value(t, w8_str(w8_res(t, 42, ID, "sk:a"), "source"), "unsupported")
	lo := w8_obj(t, run_command(Catalog_List{project_id = 42, harness = ID}, ui))
	catalog_note_applied(e.proj_dir, ID, w8_str(lo, "digest")) // even the same digest is no evidence
	testing.expect_value(t, w8_str(w8_res(t, 42, ID, "prompt:c"), "runtime"), "unknown")
	testing.expect(t, run_command(Catalog_Set_Activation{project_id = 42, tool_id = "prompt:c", mode = "off"}, ui).ok)
	testing.expect(t, w8_bool(w8_res(t, 42, ID, "prompt:c"), "on") == false)

	// Templates.
	o := w8_obj(t, run_command(Setup_Template_Save{name = "Fixture", harness = ID, selections = []string{"prompt:c=on", "sk:a=on"}}, ui))
	tid := w8_str(o, "id")
	ap := w8_obj(t, run_command(Setup_Template_Apply{template_id = tid, project_id = 43}, ui))
	pv, _ := ap["preview"].(json.Object)
	testing.expect_value(t, w8_str(w8_find(pv["items"], "id", "prompt:c"), "status"), "applies")
	testing.expect_value(t, w8_str(w8_find(pv["items"], "id", "sk:a"), "status"), "blocked")
	testing.expect_value(t, w8_str(w8_res(t, 43, ID, "prompt:c"), "source"), "template")

	// Instructions: its own order, its native file, evidence invalidated by an external edit.
	testing.expect(t, tk_write(fmt.tprintf("%s/instructions/AGENTS.md", e.notes), "global\n"))
	testing.expect(t, tk_write(fmt.tprintf("%s/instructions/%s.md", e.notes, ID), "fixture addition\n"))
	native := fmt.tprintf("%s/FIXTURE.md", e.proj_dir)
	testing.expect(t, tk_write(native, "fixture native\n"))
	ip := w8_obj(t, run_command(Instruction_Plan{project_id = 42, harness = ID, apply = true}, ui))
	plan := w8_find(ip["plans"], "harness", ID)
	testing.expect_value(t, w8_str(plan, "managed_text"), "global\n\nfixture addition\n")
	testing.expect(t, w8_find(plan["layers"], "path", native) != nil)
	testing.expect_value(t, w8_str(w8_find(ip["targets"], "harness", ID), "status"), "applied")
	testing.expect(t, tk_write(native, "changed\n"))
	ip = w8_obj(t, run_command(Instruction_Plan{project_id = 42, harness = ID}, ui))
	ev, _ := w8_find(ip["plans"], "harness", ID)["evidence"].(json.Object)
	testing.expect_value(t, w8_str(ev, "status"), "stale")

	// Recovery: the adapter goes away — refusals and blocked items, nothing written or lost —
	// then comes back and everything resolves again.
	testing.expect(t, harness_adapter_unregister(ID))
	cat := w8_read(catalog_file_path())
	testing.expect(t, !run_command(Catalog_List{project_id = 42, harness = ID}, ui).ok)
	sp := w8_obj(t, run_command(Setup_Template_Sync{template_id = tid, preview = true}, ui))
	testing.expect_value(t, w8_str(w8_find(w8_find(sp["previews"], "project_id", e.proj_b)["items"], "id", "prompt:c"), "status"), "blocked")
	testing.expect_value(t, w8_read(catalog_file_path()), cat)
	testing.expect_value(t, reg(), "")
	testing.expect_value(t, w8_str(w8_res(t, 43, ID, "prompt:c"), "source"), "template")
	testing.expect_value(t, harness_caps_check(), "")
}

// catalog_list is the skill commands' kind of read: denied to mods, and a project tab sees its own
// project only (another project_id refused; trace and compare over its own workspace; definitions
// local to or scoped to another project withheld). The local user sees everything.
@(test)
w08_catalog_list_caller_scope :: proc(t: ^testing.T) {
	e := w8_begin(t, "w8scope")
	ui := Caller{kind = .UI}
	local_b := w8_def("prompt:b-local", "prompts", true)
	local_b.project = e.proj_b
	local_b.origin = fmt.tprintf("%s/private/ship.md", e.proj_b)
	only_b := w8_def("sk:only-b", "skills", true)
	only_b.projects = make([dynamic]string, context.temp_allocator)
	append(&only_b.projects, e.proj_b)
	w8_seed_catalog(t, []Tool_Def{w8_def("sk:a", "skills"), local_b, only_b})
	testing.expect(t, run_command(Catalog_Set_Activation{project_id = 43, tool_id = "sk:a", mode = "on"}, ui).ok)

	before := w8_read(catalog_file_path())
	testing.expect(t, !run_command(Catalog_Set_Activations{changes = {"0/prompt:b-local=off"}}, ui).ok)
	testing.expect_value(t, w8_read(catalog_file_path()), before)
	for caller in ([]Caller{ui, {kind = .UI, web = true}, {kind = .UI, hub = true}}) {
		paths := !caller.web && !caller.hub
		list := run_command(Catalog_List{project_id = 43, compare = true, trace = "sk:a"}, caller)
		data := w8_obj(t, list)
		testing.expect_value(t, strings.contains(list.data, e.root), paths)
		testing.expect_value(t, w8_str(w8_find(data["tools"], "name", local_b.id), "origin"), paths ? local_b.origin : "ship.md")
	}

	_, mod_ok := mod_cap_for_command("catalog_list", .Query)
	testing.expect(t, !mod_ok, "catalog_list is denied to mods")
	denied := false
	for d in MOD_DENIED_COMMANDS do if d == "catalog_list" do denied = true
	testing.expect(t, denied)

	tabs := make([dynamic]Tab, 0, 1, context.temp_allocator)
	append(&tabs, Tab{id = 801, kind = Pi_Tab{}})
	cs_with_sessions(t, 0, []Open_Session{{id = 501, project_id = 42, cwd = e.proj_dir, agent = .Pi, tabs = tabs}})
	tab := Caller{kind = .Panel, tab_id = 801}
	r := run_command(Catalog_List{project_id = 43, compare = true}, tab)
	testing.expect(t, !r.ok && strings.contains(r.error, "own project"), r.error)
	r = run_command(Catalog_List{compare = true, trace = "sk:a"}, tab)
	o := w8_obj(t, r)
	testing.expect_value(t, w8_str(o, "workspace"), e.proj_dir)
	for leak in ([]string{e.proj_b, "prompt:b-local", "sk:only-b"}) do testing.expectf(t, !strings.contains(r.data, leak), "a project tab saw %q: %s", leak, r.data)
	testing.expect(t, w8_find(o["tools"], "name", "sk:a") != nil)
	// the same reply for its own project_id
	testing.expect_value(t, run_command(Catalog_List{project_id = 42, compare = true, trace = "sk:a"}, tab).data, r.data)

	u := run_command(Catalog_List{compare = true, trace = "sk:a"}, ui)
	testing.expect(t, u.ok && strings.contains(u.data, e.proj_b) && strings.contains(u.data, "sk:only-b"), u.data)
}

// A Live sync never overwrites a choice the project made itself, in or out of the template's
// selections; re-applying pinned moves the pin to the template's current revision.
@(test)
w08_template_keeps_local_choices_and_repins :: proc(t: ^testing.T) {
	e := w8_begin(t, "w8keep")
	ui := Caller{kind = .UI}
	// Off must be a genuine override, not an Off default that inherits.
	w8_seed_catalog(t, []Tool_Def{w8_def("sk:a", "skills"), w8_def("sk:b", "skills", true), w8_def("prompt:c", "prompts", true)})
	testing.expect(t, run_command(Catalog_Set_Activation{project_id = 44, tool_id = "sk:b", mode = "off"}, ui).ok)
	o := w8_obj(t, run_command(Setup_Template_Save{name = "Keep", harness = "claude", selections = []string{"sk:a=on"}}, ui))
	id := w8_str(o, "id")
	// project 43 chose prompt:c off before it linked; project 42 chooses sk:b off after
	testing.expect(t, run_command(Catalog_Set_Activation{project_id = 43, tool_id = "prompt:c", mode = "off"}, ui).ok)
	testing.expect(t, run_command(Setup_Template_Apply{template_id = id, project_id = 42}, ui).ok)
	testing.expect(t, run_command(Setup_Template_Apply{template_id = id, project_id = 43}, ui).ok)
	testing.expect(t, run_command(Setup_Template_Apply{template_id = id, project_id = 44, mode = "pinned"}, ui).ok)
	testing.expect(t, run_command(Catalog_Set_Activation{project_id = 42, tool_id = "sk:b", mode = "off"}, ui).ok)

	o = w8_obj(t, run_command(Setup_Template_Save{id = id, name = "Keep", harness = "claude", selections = []string{"sk:a=on", "sk:b=on", "prompt:c=on"}, sync = true}, ui))
	testing.expect(t, w8_num(o, "sync_change_id") > 0, fmt.tprint(o))
	p42 := w8_find(o["previews"], "project_id", e.proj_dir)
	p43 := w8_find(o["previews"], "project_id", e.proj_b)
	testing.expect_value(t, w8_str(w8_find(p42["items"], "id", "sk:b"), "status"), "overridden_locally")
	testing.expect_value(t, w8_str(w8_find(p43["items"], "id", "prompt:c"), "status"), "overridden_locally")
	b42 := w8_res(t, 42, "claude", "sk:b")
	testing.expect(t, w8_bool(b42, "on") == false && w8_str(b42, "source") == "workspace", fmt.tprint(b42))
	c43 := w8_res(t, 43, "claude", "prompt:c")
	testing.expect(t, w8_bool(c43, "on") == false && w8_str(c43, "source") == "workspace", fmt.tprint(c43))
	testing.expect(t, w8_bool(w8_res(t, 42, "claude", "prompt:c"), "on") == true)
	// the template drops sk:b again: the project's own off stays
	testing.expect(t, run_command(Setup_Template_Save{id = id, name = "Keep", harness = "claude", selections = []string{"sk:a=on"}, sync = true}, ui).ok)
	testing.expect_value(t, w8_str(w8_res(t, 42, "claude", "sk:b"), "source"), "workspace")
	testing.expect(t, w8_bool(w8_res(t, 42, "claude", "sk:b"), "on") == false)
	w8_templates_check(t)

	// 44 is pinned at rev 1; re-applying pinned pins the current revision (3)
	testing.expect(t, !w8_bool(w8_res(t, 44, "claude", "sk:b"), "on"))
	ap := w8_obj(t, run_command(Setup_Template_Apply{template_id = id, project_id = 44, mode = "pinned"}, ui))
	pv, _ := ap["preview"].(json.Object)
	testing.expect_value(t, w8_num(pv, "rev"), 3)
	tf, _, _, _ := templates_load()
	testing.expect_value(t, template_link_find(&tf, e.proj_c).pinned_rev, 3)
	w8_templates_check(t)
}

// Instruction evidence: a native file absent at apply time that appears later makes it stale; a
// failed evidence save is reported (partial), never claimed as success.
@(test)
w08_instruction_evidence_absent_native_and_save_error :: proc(t: ^testing.T) {
	e := w8_begin(t, "w8abs")
	ui := Caller{kind = .UI}
	testing.expect(t, tk_write(fmt.tprintf("%s/instructions/AGENTS.md", e.notes), "global rules\n"))
	o := w8_obj(t, run_command(Instruction_Plan{project_id = 42, harness = "claude", apply = true}, ui))
	testing.expect(t, w8_bool(o, "partial") == false, fmt.tprint(o))
	ev_status :: proc(t: ^testing.T) -> string {
		o := w8_obj(t, run_command(Instruction_Plan{project_id = 42, harness = "claude"}, {kind = .UI}))
		ev, _ := w8_find(o["plans"], "harness", "claude")["evidence"].(json.Object)
		return w8_str(ev, "status")
	}
	testing.expect_value(t, ev_status(t), "fresh")
	testing.expect(t, tk_write(fmt.tprintf("%s/CLAUDE.md", e.proj_dir), "new native layer\n"))
	testing.expect_value(t, ev_status(t), "stale")

	// evidence.json cannot be written (a folder in its place): the reply says so
	ev_path := fmt.tprintf("%s/%s", instruction_plans_dir(), INSTRUCTION_EVIDENCE_FILE)
	testing.expect(t, os.remove(ev_path) == nil)
	testing.expect(t, os.make_directory_all(ev_path) == nil)
	testing.expect(t, tk_write(fmt.tprintf("%s/instructions/AGENTS.md", e.notes), "changed rules\n"))
	o = w8_obj(t, run_command(Instruction_Plan{project_id = 42, harness = "claude", apply = true}, ui))
	testing.expect(t, w8_bool(o, "partial") == true && w8_str(o, "evidence_error") != "", fmt.tprint(o))
}

// Unreadable or shadowing catalog data fails closed: an unreadable global choice is off (as an
// unreadable workspace choice is), and a catalog definition may not take a shared skill's id.
@(test)
w08_catalog_global_mode_and_skill_shadow_fail_closed :: proc(t: ^testing.T) {
	w8_begin(t, "w8shadow")
	ui := Caller{kind = .UI}
	f := Catalog_File{v = CATALOG_VERSION}
	f.defs = make([dynamic]Tool_Def, context.temp_allocator)
	append(&f.defs, w8_def("tool:x", "prompts", true))
	f.globals = make([dynamic]Catalog_Entry, context.temp_allocator)
	append(&f.globals, Catalog_Entry{id = "tool:x", mode = "OFF", origin = "user"})
	testing.expect(t, tk_write(catalog_file_path(), w08_encode(f)))
	r := w8_res(t, 0, "", "tool:x")
	testing.expect(t, w8_bool(r, "on") == false, fmt.tprint(r))
	r = w8_res(t, 42, "", "tool:x")
	testing.expect(t, w8_bool(r, "on") == false, fmt.tprint(r))

	append(&f.defs, w8_def("skill:foo", "skills", true))
	path := catalog_file_path()
	testing.expect(t, tk_write(path, w08_encode(f)))
	seeded := w8_read(path)
	l := run_command(Catalog_List{project_id = 42}, ui)
	testing.expect(t, !l.ok && strings.contains(l.error, "skill:"), l.error)
	testing.expect(t, !run_command(Catalog_Set_Activation{project_id = 42, tool_id = "tool:x", mode = "on"}, ui).ok)
	testing.expect_value(t, w8_read(path), seeded)
}

@(private = "file")
slice_sort_strings :: proc(s: []string) {
	for i in 1 ..< len(s) {
		for j := i; j > 0 && s[j] < s[j - 1]; j -= 1 do s[j], s[j - 1] = s[j - 1], s[j]
	}
}

@(test)
agent_setup_wire :: proc(t: ^testing.T) {
	e := w8_begin(t, "agentwire")
	ui := Caller{kind = .UI}
	locked := w8_def("sk:lock", "skills", true)
	locked.locked = true
	w8_seed_catalog(t, []Tool_Def{w8_def("sk:a", "skills", true), locked})
	before := w8_read(catalog_file_path())
	batch, err := parse_command(`{"type":"catalog_set_activations","changes":["42/sk:a=on","0/sk:a=off","43/sk:a=off"]}`, context.temp_allocator)
	testing.expect_value(t, err, "")
	prompt, perr := parse_command(`{"type":"prompt_create","harness":"pi","scope":"project","project_id":42,"name":"ship"}`, context.temp_allocator)
	testing.expect_value(t, perr, "")
	if err != "" || perr != "" do return
	for denied in ([]Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}, {kind = .Mod}}) {
		for c in ([]Command{batch, prompt}) do testing.expect(t, !run_command(c, denied).ok)
	}
	for invalid in ([]string{"42/sk:lock=off", "42/missing=on", "44/sk:a=yes", "invalid", "99/sk:a=on"}) {
		c, _ := parse_command(fmt.tprintf(`{{"type":"catalog_set_activations","changes":["0/sk:a=off","%s"]}}`, invalid), context.temp_allocator)
		testing.expect(t, !run_command(c, ui).ok)
	}
	testing.expect_value(t, w8_read(catalog_file_path()), before)
	o := w8_obj(t, run_command(batch, ui))
	testing.expect(t, w8_bool(w8_res(t, 42, "pi", "sk:a"), "on"))
	testing.expect(t, !w8_bool(w8_res(t, 43, "pi", "sk:a"), "on"))
	testing.expect(t, !w8_bool(w8_res(t, 44, "pi", "sk:a"), "on"))
	testing.expect_value(t, w8_str(w8_res(t, 43, "pi", "sk:a"), "workspace"), "inherit")
	testing.expect(t, run_command(Ledger_Undo{change_id = u64(w8_num(o, "change_id"))}, ui).ok)
	testing.expect_value(t, w8_read(catalog_file_path()), before)
	catalog_native_sources = true
	path := fmt.tprintf("%s/.deckhand/prompts/ship.md", e.proj_dir)
	native_pi_path := fmt.tprintf("%s/.pi/prompts/ship.md", e.proj_dir)
	testing.expect(t, !os.exists(path))
	p := w8_obj(t, run_command(prompt, ui))
	testing.expect(t, os.exists(path) && w8_read(path) == "")
	testing.expect(t, !os.exists(native_pi_path))
	testing.expect(t, w8_num(p, "change_id") > 0 && w8_str(p, "path") == path)
	testing.expect(t, strings.contains(run_command(Ledger_List{}, ui).data, path))
	testing.expect(t, tk_write(path, "untouched"))
	testing.expect(t, !run_command(prompt, ui).ok)
	testing.expect_value(t, w8_read(path), "untouched")
	testing.expect(t, strings.contains(run_command(Catalog_List{project_id = 42}, ui).data, `"prompt:ship"`))
	testing.expect(t, !run_command(Prompt_Create{harness = "pi", scope = "global", name = "../x"}, ui).ok)
	testing.expect(t, !run_command(Prompt_Create{harness = "codex", scope = "global", name = "test"}, ui).ok)
	testing.expect(t, !run_command(Prompt_Create{harness = "pi", scope = "project", name = "x"}, ui).ok)
}

@(test)
agent_setup_sources :: proc(t: ^testing.T) {
	e := w8_begin(t, "agentsources")
	ui := Caller{kind = .UI}
	catalog_native_sources = true
	for dir in ([]string{fmt.tprintf("%s/instructions/agents", e.notes), fmt.tprintf("%s/.deckhand/agents", e.proj_dir), fmt.tprintf("%s/.deckhand/agents", e.proj_b)}) {
		os.make_directory_all(dir)
		testing.expect(t, tk_write(fmt.tprintf("%s/custom.md", dir), "---\nharnesses: [pi]\n---\nReview."))
	}
	// Managed global and project prompts go to Deckhand's library/project folders (shared across pi & Claude).
	testing.expect(t, run_command(Prompt_Create{project_id = 0, harness = "pi", scope = "global", name = "ship"}, ui).ok)
	testing.expect(t, !run_command(Prompt_Create{project_id = 0, harness = "claude", scope = "global", name = "ship"}, ui).ok)
	testing.expect(t, run_command(Prompt_Create{project_id = 42, harness = "claude", scope = "project", name = "ship"}, ui).ok)
	testing.expect(t, !run_command(Prompt_Create{project_id = 42, harness = "pi", scope = "project", name = "ship"}, ui).ok)
	// Native harness prompt files remain read-only discovery (found_by_harness = true).
	testing.expect(t, tk_write(fmt.tprintf("%s/.pi/agent/prompts/native-pi.md", e.home_dir), "Native pi."))
	testing.expect(t, tk_write(fmt.tprintf("%s/.claude/commands/native-cl.md", e.home_dir), "Native claude."))
	state.layout.left_tab = .Tools
	discovery_run_sync_for_test(e.proj_dir)
	cp := Ui_Control_Plane{has_project = true, workspace = e.proj_dir, harness = "pi", project = 42}
	ui_cp_catalog(&cp)
	found := 0
	for x in cp.tools {
		switch x.global.id {
		case "prompt:ship":
			testing.expect(t, !x.found_by_harness && x.owner == "user" && x.local && strings.has_prefix(x.origin, e.proj_dir))
		case "prompt:pi:native-pi":
			testing.expect(t, x.found_by_harness && x.owner == "pi" && !x.local)
		case "prompt:claude:native-cl":
			testing.expect(t, x.found_by_harness && x.owner == "claude" && !x.local)
		case "subagent:custom": testing.expect(t, x.all && x.of == 3 && x.on == 3)
		case "profile:project:custom": testing.expect(t, !x.all && x.of == 3 && x.on == 2)
		case: continue
		}
		found += 1
	}
	testing.expect_value(t, found, 5)
	// A path that reappears between scans must wait for rediscovery before
	// its project-local prompts and profiles enter the library again.
	find_project(42).missing = true
	for d in catalog_native_defs() do testing.expect(t, d.project != e.proj_dir, d.id)
	find_project(42).missing = false
	testing.expect(t, !os.exists(catalog_file_path()))
	r := w8_obj(t, run_command(Catalog_Set_Activations{changes = {"42/profile:project:custom=off", "43/subagent:custom=off", "42/prompt:ship=off"}}, ui))
	ui_cp_catalog(&cp)
	for x in cp.tools {
		if x.global.id == "profile:project:custom" do testing.expect(t, !x.project.on && x.on == 1)
		if x.global.id == "subagent:custom" do testing.expect(t, x.project.on && x.on == 2)
		if x.global.id == "prompt:ship" do testing.expect(t, !x.project.on && x.on == 2)
	}
	u := run_command(Ledger_Undo{change_id = u64(w8_num(r, "change_id"))}, ui)
	testing.expect(t, u.ok, u.error)
	testing.expect_value(t, w8_read(catalog_file_path()), w08_encode(Catalog_File{v = CATALOG_VERSION}))
}

// The checklist reports the stored choice even if a file limit prevents it
// taking effect. A harness mismatch affects the focused resolution, not the list.
@(test)
agent_setup_project_view :: proc(t: ^testing.T) {
	e := w8_begin(t, "agentview")
	append(&state.projects, Project{id = 45, name = "~/private/Dock", cwd = fmt.tprintf("%s/dock", e.root)})
	append(&state.projects, Project{id = 46, machine = 1, cwd = "/remote/project"})
	d := w8_def("prompt:claude:ship", "prompts")
	d.origin = fmt.tprintf("%s/commands/ship.md", e.home_dir)
	d.harnesses = make([dynamic]string, context.temp_allocator)
	append(&d.harnesses, "claude")
	d.projects = make([dynamic]string, context.temp_allocator)
	append(&d.projects, e.proj_dir, e.proj_b, e.proj_c)
	w8_seed_catalog(t, []Tool_Def{d, w8_def("sk:a", "skills", true)})
	r := run_command(Catalog_Set_Activations{changes = {"42/prompt:claude:ship=on", "43/prompt:claude:ship=off", "45/prompt:claude:ship=on"}}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	state.layout.left_tab = .Tools
	testing.expect(t, discovery_flush_for_test(), "Prompt_Create discovery settled")
	cp := Ui_Control_Plane{has_project = true, workspace = e.proj_dir, harness = "pi", project = 42}
	ui_cp_catalog(&cp)
	s := state
	s.docs = make([dynamic]Doc_Row, context.temp_allocator)
	append(&s.docs, Doc_Row{id = 17, path = d.origin, dirty = true})
	for web in ([]bool{false, true}) {
		text, _ := ui_view_json(&s, "tools", {web = web}, &cp)
		if web do testing.expect(t, !strings.contains(text, e.root) && !strings.contains(text, "~/private/"))
		view := w8_obj(t, {ok = true, data = text})
		items := view["catalog"].(json.Object)["items"]
		prompt := w8_find(items, "id", d.id)
		if web {
			testing.expect(t, "doc" not_in prompt && "dirty" not_in prompt)
		} else {
			testing.expect(t, w8_num(prompt, "doc") == 17 && w8_bool(prompt, "dirty"))
		}
		testing.expect(t, !w8_bool(prompt["here"].(json.Object), "on"))
		assign := prompt["assign"].(json.Object)
		testing.expect(t, !w8_bool(assign, "all") && w8_num(assign, "on") == 1 && w8_num(assign, "of") == 4)
		projects, _ := assign["projects"].(json.Array)
		testing.expect_value(t, len(projects), 4)
		sets := []string{"on", "inherit", "inherit", "on"}
		for label, i in ([]string{"demo", "b", "c", web ? "Dock" : "~/private/Dock"}) {
			p := w8_find(assign["projects"], "label", label)
			testing.expect_value(t, w8_num(p, "ws"), 42+i)
			testing.expect_value(t, w8_str(p, "set"), sets[i])
			testing.expect(t, "on" in p && w8_bool(p, "on") == (i == 0))
			testing.expect(t, "why" in p && (w8_str(p, "why") != "") == (i == 3))
		}
		skill := w8_find(items, "id", "sk:a")
		testing.expect(t, "doc" not_in skill && "dirty" not_in skill)
		inherited := w8_find(skill["assign"].(json.Object)["projects"], "label", "c")
		testing.expect(t, w8_str(inherited, "set") == "inherit" && w8_bool(inherited, "on"))
	}
}

@(test)
agent_setup_exhaustive :: proc(t: ^testing.T) {
	context.allocator = context.temp_allocator
	e := w8_begin(t, "agentsteps")
	defs := []Tool_Def{w8_def("a", "skills", true), w8_def("b", "skills")}
	tf := Templates_File{}
	for sequence in 0 ..< 18*18*18 {
		f := Catalog_File{}
		defaults := [2]bool{true, false}
		overrides: [2][2]Activation_Mode
		steps := sequence
		for _ in 0 ..< 3 {
			p, i, mode := steps%3, steps/3%2, Activation_Mode(steps/6%3)
			steps /= 18
			why := catalog_change(&f, &tf, defs, {project_id = p == 2 ? 0 : u64(42+p), tool_id = defs[i].id, mode = ACTIVATION_MODE_NAMES[mode]})
			testing.expect_value(t, why, "")
			if !testing.expect(t, catalog_check(&f, &tf, defs)) do return
			if p == 2 {
				defaults[i] = mode == .Inherit ? defs[i].default_on : mode == .On
			} else do overrides[p][i] = mode
			for ws, j in ([]string{e.proj_dir, e.proj_b}) do for d, k in defs {
				if (overrides[j][k] == .On) == defaults[k] do overrides[j][k] = .Inherit
				want := overrides[j][k] == .Inherit ? defaults[k] : overrides[j][k] == .On
				r := catalog_resolve(&f, defs, {workspace = ws}, d.id)
				if !testing.expect(t, r.on == want && r.activation.workspace == overrides[j][k]) do return
			}
		}
	}
}

// Resolving the assignment matrix should walk each distinct project path
// once per snapshot, not retain a new filesystem walk for every matrix cell.
@(test)
agent_setup_scoped_projection :: proc(t: ^testing.T) {
	e := w8_begin(t, "scope-cost")
	for i in 3..<50 {
		cwd := fmt.tprintf("%s/project-%d", e.root, i)
		os.make_directory_all(cwd)
		append(&state.projects, Project{id = u64(42+i), cwd = cwd})
	}
	defs := make([]Tool_Def, 24, context.temp_allocator)
	for &d, i in defs {
		d = w8_def(fmt.tprintf("sk:limited-%d", i), "skills", true)
		d.projects = make([dynamic]string, context.temp_allocator)
		append(&d.projects, e.proj_dir, e.proj_b)
	}
	w8_seed_catalog(t, defs)
	state.layout.left_tab = .Tools
	cp := Ui_Control_Plane{has_project = true, workspace = e.proj_dir, harness = "pi", project = 42}
	scratch: virtual.Arena
	_ = virtual.arena_init_growing(&scratch)
	defer virtual.arena_destroy(&scratch)
	{
		context.temp_allocator = virtual.arena_allocator(&scratch)
		start := thread_cpu_now()
		ui_cp_catalog(&cp)
		fmt.printfln("scoped tools 24x50: %v, %d bytes", thread_cpu_since(start), scratch.total_used)
	}
	testing.expect_value(t, len(cp.tools), len(defs))
	for x in cp.tools {
		testing.expect(t, x.on == 2 && x.of == 50 && x.project.on && !x.global.on)
		for p in x.projects do testing.expect_value(t, p.on, cp.workspaces[p.ws].key == e.proj_dir || cp.workspaces[p.ws].key == e.proj_b)
	}
	testing.expectf(t, scratch.total_used < 3 * 1024 * 1024, "scoped tools retained %d bytes", scratch.total_used)
}

// Same desk, before and after opening the assignment matrix. Include the
// native directory sources and the full selector (JSON plus delivery hash).
@(test)
agent_setup_projection :: proc(t: ^testing.T) {
	e := w8_begin(t, "assignment-cost")
	catalog_native_sources = true
	for i in 3 ..< 50 {
		cwd := fmt.tprintf("%s/project-%d", e.root, i)
		os.make_directory_all(cwd)
		append(&state.projects, Project{id = u64(42+i), name = fmt.tprintf("Project %d", i), cwd = cwd})
	}
	defs := make([]Tool_Def, 100-len(catalog_rows(catalog_native_defs(), e.proj_dir)), context.temp_allocator)
	for &d, i in defs do d = w8_def(fmt.tprintf("sk:item-%d", i), "skills", true)
	w8_seed_catalog(t, defs)
	cache: Ui_View_Cache
	defer ui_view_cache_free(&cache)
	for open in ([]bool{false, true}) {
		state.layout.left_tab = open ? .Tools : .Sessions
		cp: Ui_Control_Plane
		gather, serialize: time.Duration
		text: string
		for _ in 0 ..< 5 {
			cp = {has_project = true, workspace = e.proj_dir, harness = "pi", project = 42}
			start := thread_cpu_now()
			ui_cp_catalog(&cp)
			gather += thread_cpu_since(start)
			start = thread_cpu_now()
			text, _ = ui_view_json(&state, "tools", {}, &cp)
			serialize += thread_cpu_since(start)
		}
		fmt.printf("tools 100x50 open=%v gather=%v bytes=%d serialize=%v\n", open, gather/5, len(text), serialize/5)
		testing.expect_value(t, len(cp.tools), 100)
		view := w8_obj(t, {ok = true, data = text})
		item := w8_find(view["catalog"].(json.Object)["items"], "id", "sk:item-0")
		assign := item["assign"].(json.Object)
		testing.expect(t, "actions" in view && "project" in view && "here" in item)
		testing.expect(t, w8_bool(assign, "all") && w8_num(assign, "on") == 50 && w8_num(assign, "of") == 50)
		testing.expect_value(t, "projects" in assign, open)
		testing.expect_value(t, "compare" in view, open)
		testing.expect_value(t, len(cp.compare), open ? 100 : 0)
		cp.tools_generation = open ? 2 : 1
		for _ in 0 ..< 2 {
			cached, _ := ui_view_json(&state, "tools", {cache = &cache}, &cp)
			testing.expect(t, cached == text)
		}
		start := thread_cpu_now()
		for _ in 0 ..< 100 do ui_view_json(&state, "tools", {cache = &cache, timed = true}, &cp)
		fmt.printf("tools open=%v cached=%v\n", open, thread_cpu_since(start)/100)
	}
}

@(test)
agent_setup_cascade :: proc(t: ^testing.T) {
	context.allocator = context.temp_allocator
	_ = w8_begin(t, "assignment-cascade")
	ui := Caller{kind = .UI}
	w8_seed_catalog(t, []Tool_Def{w8_def("sk:a", "skills")})
	tpl := w8_obj(t, run_command(Setup_Template_Save{name = "A", harness = "pi", selections = {"sk:a=off"}}, ui))
	for project in ([]u64{43, 44}) do testing.expect(t, run_command(Setup_Template_Apply{template_id = w8_str(tpl, "id"), project_id = project}, ui).ok)
	for mode in ([]string{"on", "off"}) {
		for project in ([]u64{42, 43, 0}) {
			r := run_command(Catalog_Set_Activation{project_id = project, tool_id = "sk:a", mode = mode}, ui)
			testing.expect(t, r.ok, r.error)
			f, _, _, _ := catalog_load()
			tf, _, _, _ := templates_load()
			testing.expect(t, catalog_check(&f, &tf, catalog_defs(&f)))
		}
		for source, j in ([]string{"global", "workspace", "template"}) do testing.expect_value(t, w8_str(w8_res(t, u64(42+j), "pi", "sk:a"), "source"), source)
	}
}

@(test)
agent_setup_project_instructions :: proc(t: ^testing.T) {
	e := w8_begin(t, "agent-instructions")
	state.selected_project = 42
	for present in ([]bool{false, true}) {
		if present do testing.expect(t, tk_write(fmt.tprintf("%s/CLAUDE.md", e.proj_dir), ""))
		cp := ui_control_plane_gather(atlas = false, settings = false)
		text, _ := ui_view_json(&state, "tools", {}, &cp)
		view := w8_obj(t, {ok = true, data = text})
		file := w8_find(view["instructions"].(json.Object)["project_files"], "name", "CLAUDE.md")
		testing.expect(t, "present" in file && w8_bool(file, "present") == present)
	}
}

// Contract (#635): with no focused project (Atlas/Home) the control plane reads only global
// instruction files, never a registered project's; Copilot without a project reads none of
// them, and the window gathers this on every refresh. A focused project gets exactly the global
// files plus its own (as before the fix), and the window's gather and instruction_plan agree.
@(test)
agent_setup_instructions_no_project :: proc(t: ^testing.T) {
	e := w8_begin(t, "instructions-no-project")
	global := fmt.tprintf("%s/.copilot/copilot-instructions.md", e.home_dir)
	testing.expect(t, tk_write(global, "# global\n"))
	projects := [?]struct {id: u64, dir: string}{{42, e.proj_dir}, {43, e.proj_b}, {44, e.proj_c}}
	own :: proc(dir: string) -> [2]string {
		return {fmt.tprintf("%s/.github/copilot-instructions.md", dir), fmt.tprintf("%s/.github/instructions/style.instructions.md", dir)}
	}
	for p in projects do for f, i in own(p.dir) do testing.expect(t, tk_write(f, fmt.tprintf("# %d %d\n", p.id, i)))
	for focus in ([]u64{0, 42, 43, 44}) {
		state.selected_project = focus
		ws := ""
		for p in projects do if p.id == focus do ws = p.dir
		discovery_run_sync_for_test(ws)
		cp := ui_control_plane_gather(atlas = false, settings = false)
		testing.expect_value(t, cp.has_project, focus != 0)
		gathered := make(map[string]bool)
		for p in cp.plans do if p.plan.harness == "copilot" do for l in p.plan.layers {
			if l.kind == .Native_Unmanaged do gathered[l.path] = true
		}
		commanded := make(map[string]bool)
		r := w8_obj(t, run_command(Instruction_Plan{project_id = focus, harness = "copilot"}, {kind = .UI}))
		for p in r["plans"].(json.Array) do for l in p.(json.Object)["layers"].(json.Array) {
			if w8_str(l.(json.Object), "kind") == "native_unmanaged" do commanded[w8_str(l.(json.Object), "path")] = true
		}
		want := make(map[string]bool)
		want[global] = true
		for p in projects do if p.id == focus do for f in own(p.dir) do want[f] = true
		for got in ([]map[string]bool{gathered, commanded}) {
			testing.expectf(t, len(got) == len(want), "focus %d: %d native files, want %d: %v", focus, len(got), len(want), got)
			for f in want do testing.expectf(t, got[f], "focus %d: %s missing", focus, f)
		}
	}
}

@(test)
agent_setup_prompt_copy :: proc(t: ^testing.T) {
	e := w8_begin(t, "promptcopy")
	pi := fmt.tprintf("%s/pi", e.root)
	old := pi_integration_override
	pi_integration_override = pi
	defer pi_integration_override = old
	assert(tk_write(fmt.tprintf("%s/extensions.json", pi), `{}`))
	body :: "---\ndescription: Review\n---\nAssess the change.\n"
	assert(tk_write(fmt.tprintf("%s/prompts/review.md", pi), body))
	// Atlas's protected <notes_root>/prompts/review.md must remain untouched.
	atlas_review := fmt.tprintf("%s/prompts/review.md", e.notes)
	assert(tk_write(atlas_review, "Atlas review prompt"))
	ui := Caller{kind = .UI}
	path := fmt.tprintf("%s/instructions/prompts/review.md", e.notes)
	native_pi := fmt.tprintf("%s/.pi/agent/prompts/review.md", e.home_dir)
	for from in ([]string{"skill:review", "prompt:pi:other", "prompt:claude:review", "prompt:pi:review"}) {
		cmd, err := parse_command(fmt.tprintf(`{{"type":"prompt_create","harness":"pi","scope":"global","name":"review","from":%q}}`, from), context.temp_allocator)
		if !testing.expect_value(t, err, "") do return
		if from != "prompt:pi:review" {
			testing.expect(t, !run_command(cmd, ui).ok && !os.exists(path))
			continue
		}
		for denied in ([]Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}, {kind = .Mod}}) do testing.expect(t, !run_command(cmd, denied).ok && !os.exists(path))
		receipt := w8_obj(t, run_command(cmd, ui))
		testing.expect_value(t, w8_str(receipt, "path"), path)
		testing.expect(t, w8_num(receipt, "change_id") > 0)
		testing.expect_value(t, w8_read(path), body)
		testing.expect(t, !os.exists(native_pi))
		testing.expect_value(t, w8_read(atlas_review), "Atlas review prompt")
		assert(tk_write(path, "my copy"))
		testing.expect(t, !run_command(cmd, ui).ok)
		testing.expect_value(t, w8_read(path), "my copy")
	}
}

@(test)
library_prompts_contract :: proc(t: ^testing.T) {
	e := w8_begin(t, "libprompts")
	ui := Caller{kind = .UI}
	catalog_native_sources = true
	pi := fmt.tprintf("%s/pi-int", e.root)
	old_pi := pi_integration_override
	pi_integration_override = pi
	pi_integration_forget()
	defer {
		pi_integration_override = old_pi
		pi_integration_forget()
	}
	testing.expect(t, tk_write(fmt.tprintf("%s/extensions.json", pi), `{}`))
	testing.expect(t, tk_write(fmt.tprintf("%s/prompts/review.md", pi), "Bundled review.\n"))
	atlas_review := fmt.tprintf("%s/prompts/review.md", e.notes)
	testing.expect(t, tk_write(atlas_review, "Atlas protected review.\n"))

	// 1. Create global and project prompts in Deckhand's library/project folders (never harness dirs or <notes>/prompts/).
	g_res := w8_obj(t, run_command(Prompt_Create{harness = "pi", scope = "global", name = "deploy"}, ui))
	p_res := w8_obj(t, run_command(Prompt_Create{harness = "claude", scope = "project", project_id = 42, name = "local-only"}, ui))
	g_path := fmt.tprintf("%s/instructions/prompts/deploy.md", e.notes)
	p_path := fmt.tprintf("%s/.deckhand/prompts/local-only.md", e.proj_dir)
	testing.expect_value(t, w8_str(g_res, "path"), g_path)
	testing.expect_value(t, w8_str(p_res, "path"), p_path)
	testing.expect(t, tk_write(g_path, "Global deploy.\n"))
	testing.expect(t, tk_write(p_path, "Project local.\n"))
	testing.expect(t, !os.exists(fmt.tprintf("%s/.pi/agent/prompts/deploy.md", e.home_dir)))
	testing.expect(t, !os.exists(fmt.tprintf("%s/.claude/commands/deploy.md", e.home_dir)))
	testing.expect(t, !os.exists(fmt.tprintf("%s/.claude/commands/local-only.md", e.proj_dir)))
	testing.expect_value(t, w8_read(atlas_review), "Atlas protected review.\n")

	// Native prompts stay read-only discovery with found_by_harness = true.
	testing.expect(t, tk_write(fmt.tprintf("%s/.pi/agent/prompts/nat-pi.md", e.home_dir), "Native pi.\n"))
	testing.expect(t, tk_write(fmt.tprintf("%s/.claude/commands/nat-cl.md", e.home_dir), "Native claude.\n"))

	// 2. Ownership & per-project toggling via catalog_resolve.
	f, _, _, lerr := catalog_load()
	testing.expect_value(t, lerr, "")
	defs := catalog_defs(&f)
	for h in ([]string{"pi", "claude"}) {
		r_glob := catalog_resolve(&f, defs, {e.proj_dir, h, ""}, "prompt:deploy")
		r_loc_a := catalog_resolve(&f, defs, {e.proj_dir, h, ""}, "prompt:local-only")
		r_loc_b := catalog_resolve(&f, defs, {e.proj_b, h, ""}, "prompt:local-only")
		testing.expect(t, r_glob.on && !r_glob.native)
		testing.expect(t, r_loc_a.on && !r_loc_a.native)
		testing.expect(t, !r_loc_b.on && r_loc_b.source == .Missing)
	}
	r_nat_pi := catalog_resolve(&f, defs, {e.proj_dir, "pi", ""}, "prompt:pi:nat-pi")
	r_nat_cl := catalog_resolve(&f, defs, {e.proj_dir, "claude", ""}, "prompt:claude:nat-cl")
	testing.expect(t, r_nat_pi.on && r_nat_pi.native)
	testing.expect(t, r_nat_cl.on && r_nat_cl.native)

	// Toggle global prompt OFF in project 42 only.
	testing.expect(t, run_command(Catalog_Set_Activations{changes = {"42/prompt:deploy=off"}}, ui).ok)

	// 3. Pi launch delivery receives ONLY active library/project prompts for each workspace.
	pi_a_tools := catalog_launch("pi", e.proj_dir, project_id = 42)
	pi_b_tools := catalog_launch("pi", e.proj_b, project_id = 43)
	pi_a := prompts_launch_files_for("pi", e.proj_dir, &pi_a_tools)
	pi_b := prompts_launch_files_for("pi", e.proj_b, &pi_b_tools)
	testing.expect_value(t, len(pi_a), 1)
	if len(pi_a) == 1 do testing.expect_value(t, pi_a[0].path, p_path)
	testing.expect_value(t, len(pi_b), 1)
	if len(pi_b) == 1 do testing.expect_value(t, pi_b[0].path, g_path)

	// 4. Claude Code staged plugin dir receives ONLY active prompts under <staged>/commands/<name>.md.
	bundled := fmt.tprintf("%s/bundled-claude", e.root)
	testing.expect(t, tk_write(fmt.tprintf("%s/.claude-plugin/plugin.json", bundled), `{"name":"deckhand"}`))
	testing.expect(t, tk_write(fmt.tprintf("%s/hooks/hooks.json", bundled), `{}`))
	testing.expect(t, tk_write(fmt.tprintf("%s/skills/deckhand/SKILL.md", bundled), "skill\n"))
	testing.expect(t, tk_write(fmt.tprintf("%s/bin/deckhand", bundled), "#!/bin/sh\n"))
	testing.expect(t, tk_write(fmt.tprintf("%s/bin/pi-desk", bundled), "#!/bin/sh\n"))

	cl_a_tools := catalog_launch("claude", e.proj_dir, project_id = 42)
	cl_b_tools := catalog_launch("claude", e.proj_b, project_id = 43)
	staged_a := claude_staged_plugin_dir(bundled, 0, context.temp_allocator, e.proj_dir, &cl_a_tools)
	staged_b := claude_staged_plugin_dir(bundled, 0, context.temp_allocator, e.proj_b, &cl_b_tools)
	testing.expect(t, staged_a != staged_b)
	testing.expect(t, !os.exists(fmt.tprintf("%s/commands/deploy.md", staged_a)))
	testing.expect_value(t, w8_read(fmt.tprintf("%s/commands/local-only.md", staged_a)), "Project local.\n")
	testing.expect_value(t, w8_read(fmt.tprintf("%s/commands/deploy.md", staged_b)), "Global deploy.\n")
	testing.expect(t, !os.exists(fmt.tprintf("%s/commands/local-only.md", staged_b)))

	// 5. Project-only prompt shadows bundled pi prompt ONLY while active in that project;
	//    toggling the project prompt off leaves bundled prompt:pi:review active (matching catalog_resolve).
	//    Global library review.md replaces bundled prompt:pi:review in both catalog_resolve and catalog_launch.
	testing.expect(t, !catalog_launch("pi", e.proj_dir, project_id = 42).off["prompt:pi:review"])
	testing.expect(t, !catalog_launch("pi", e.proj_b, project_id = 43).off["prompt:pi:review"])
	testing.expect(t, run_command(Prompt_Create{harness = "pi", scope = "project", project_id = 42, name = "review"}, ui).ok)
	testing.expect(t, catalog_launch("pi", e.proj_dir, project_id = 42).off["prompt:pi:review"])
	testing.expect(t, !catalog_launch("pi", e.proj_b, project_id = 43).off["prompt:pi:review"])
	testing.expect(t, run_command(Catalog_Set_Activations{changes = {"42/prompt:review=off"}}, ui).ok)
	{
		f2, _, _, err2 := catalog_load()
		testing.expect_value(t, err2, "")
		defs2 := catalog_defs(&f2)
		testing.expect(t, catalog_resolve(&f2, defs2, {e.proj_dir, "pi", ""}, "prompt:pi:review").on)
		testing.expect(t, !catalog_resolve(&f2, defs2, {e.proj_dir, "pi", ""}, "prompt:review").on)
	}
	testing.expect(t, !catalog_launch("pi", e.proj_dir, project_id = 42).off["prompt:pi:review"])
	testing.expect(t, catalog_launch("pi", e.proj_dir, project_id = 42).off["prompt:review"])
	testing.expect(t, !catalog_launch("pi", e.proj_b, project_id = 43).off["prompt:pi:review"])

	// 6. Symlink safety: symlinked prompt files or directories are refused by discovery, creation, and staging.
	outside := fmt.tprintf("%s/outside.md", e.root)
	testing.expect(t, tk_write(outside, "Secret outside.\n"))
	sym_file := fmt.tprintf("%s/instructions/prompts/evil.md", e.notes)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(outside, context.temp_allocator), strings.clone_to_cstring(sym_file, context.temp_allocator)) == .OK)
	testing.expect(t, !run_command(Prompt_Create{harness = "pi", scope = "global", name = "evil"}, ui).ok)
	cl_b_tools2 := catalog_launch("claude", e.proj_b, project_id = 43)
	staged_b2 := claude_staged_plugin_dir(bundled, 0, context.temp_allocator, e.proj_b, &cl_b_tools2)
	testing.expect(t, !os.exists(fmt.tprintf("%s/commands/evil.md", staged_b2)))
	for pf in prompts_launch_files_for("pi", e.proj_b, &pi_b_tools) {
		testing.expect(t, pf.name != "evil")
	}
	os.remove(sym_file)

	// Symlinked <project>/.deckhand/prompts directory is refused cleanly.
	sym_target_dir := fmt.tprintf("%s/elsewhere-prompts", e.root)
	os.make_directory_all(sym_target_dir)
	testing.expect(t, tk_write(fmt.tprintf("%s/hijack.md", sym_target_dir), "Hijack.\n"))
	os.make_directory_all(fmt.tprintf("%s/.deckhand", e.proj_c))
	testing.expect(t, posix.symlink(strings.clone_to_cstring(sym_target_dir, context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/.deckhand/prompts", e.proj_c), context.temp_allocator)) == .OK)
	testing.expect(t, !run_command(Prompt_Create{harness = "pi", scope = "project", project_id = 44, name = "fresh"}, ui).ok)
	pi_c_tools := catalog_launch("pi", e.proj_c, project_id = 44)
	for pf in prompts_launch_files_for("pi", e.proj_c, &pi_c_tools) {
		testing.expect(t, pf.name != "hijack")
	}
}

@(test)
library_prompts_review_regressions :: proc(t: ^testing.T) {
	e := w8_begin(t, "libprompts-rev")
	ui := Caller{kind = .UI}
	catalog_native_sources = true

	bundled := fmt.tprintf("%s/bundled-claude", e.root)
	testing.expect(t, tk_write(fmt.tprintf("%s/.claude-plugin/plugin.json", bundled), `{"name":"deckhand"}`))
	testing.expect(t, tk_write(fmt.tprintf("%s/hooks/hooks.json", bundled), `{}`))
	testing.expect(t, tk_write(fmt.tprintf("%s/skills/deckhand/SKILL.md", bundled), "skill\n"))
	testing.expect(t, tk_write(fmt.tprintf("%s/bin/deckhand", bundled), "#!/bin/sh\n"))
	testing.expect(t, tk_write(fmt.tprintf("%s/bin/pi-desk", bundled), "#!/bin/sh\n"))

	// Seed a valid library prompt.
	testing.expect(t, run_command(Prompt_Create{harness = "pi", scope = "global", name = "deploy"}, ui).ok)
	deploy_path := fmt.tprintf("%s/instructions/prompts/deploy.md", e.notes)
	testing.expect(t, tk_write(deploy_path, "Global deploy.\n"))

	// ---- Oversized (>PROMPT_MAX_BYTES) prompts refused consistently (never truncated) ----
	huge_path := fmt.tprintf("%s/instructions/prompts/huge.md", e.notes)
	exact_path := fmt.tprintf("%s/instructions/prompts/exact.md", e.notes)
	huge_body := strings.repeat("A", PROMPT_MAX_BYTES + 256, context.temp_allocator)
	exact_body := strings.repeat("B", PROMPT_MAX_BYTES, context.temp_allocator)
	testing.expect(t, tk_write(huge_path, huge_body))
	testing.expect(t, tk_write(exact_path, exact_body))
	{
		pi_tools := catalog_launch("pi", e.proj_b, project_id = 43)
		pi_files := prompts_launch_files_for("pi", e.proj_b, &pi_tools)
		saw_huge, saw_exact := false, false
		for pf in pi_files {
			if pf.name == "huge" do saw_huge = true
			if pf.name == "exact" do saw_exact = true
		}
		testing.expect(t, !saw_huge, "pi must skip oversized (>256 KiB) prompt")
		testing.expect(t, saw_exact, "pi must accept prompt at exact 256 KiB cap")

		cl_tools := catalog_launch("claude", e.proj_b, project_id = 43)
		staged := claude_staged_plugin_dir(bundled, 0, context.temp_allocator, e.proj_b, &cl_tools)
		testing.expect(t, !os.exists(fmt.tprintf("%s/commands/huge.md", staged)), "Claude must never stage truncated oversized prompt")
		testing.expect_value(t, len(w8_read(fmt.tprintf("%s/commands/exact.md", staged))), PROMPT_MAX_BYTES)
	}
	os.remove(huge_path)
	os.remove(exact_path)

	// ---- Property 1: Logical path pinning (pre-open ancestor symlink swap & post-pin FD isolation) ----
	{
		proj_prompts := fmt.tprintf("%s/.deckhand/prompts", e.proj_c)
		proj_moved := fmt.tprintf("%s/proj-c.moved", e.root)
		decoy_proj := fmt.tprintf("%s/decoy-proj", e.root)
		testing.expect(t, tk_write(fmt.tprintf("%s/owned.md", proj_prompts), "Project C original.\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/.deckhand/prompts/owned.md", decoy_proj), "DECOY LEAK\n"))
		defer {
			if memory_is_symlink_path(e.proj_c) {
				_ = posix.unlink(strings.clone_to_cstring(e.proj_c, context.temp_allocator))
			}
			if os.is_dir(proj_moved) && !os.exists(e.proj_c) {
				_ = posix.rename(strings.clone_to_cstring(proj_moved, context.temp_allocator), strings.clone_to_cstring(e.proj_c, context.temp_allocator))
			}
		}

		// Positive unswapped control: component walk pins FD and reads original content.
		ctrl_fd, ctrl_real, ctrl_ok := open_verified_dir_fd(proj_prompts)
		testing.expect(t, ctrl_ok, "positive control: valid project prompts dir must open")
		if ctrl_ok {
			ctrl_map := make(map[string]Managed_Prompt_File, 4, context.temp_allocator)
			prompts_collect_managed_dir_fd(ctrl_fd, ctrl_real, e.proj_c, true, &ctrl_map)
			posix.close(ctrl_fd)
			testing.expect_value(t, ctrl_map["owned"].body, "Project C original.\n")
		}

		// Pre-open swap (1): replace a parent ancestor ABOVE the registered workspace with a symlink
		// to a decoy tree so a broken fs_real_resolve-based pre-canonicalizer would be caught.
		{
			parent_dir := fmt.tprintf("%s/parent-slot", e.root)
			nested_ws := fmt.tprintf("%s/nested-ws", parent_dir)
			nested_prompts := fmt.tprintf("%s/.deckhand/prompts", nested_ws)
			parent_moved := fmt.tprintf("%s/parent-slot-moved", e.root)
			parent_decoy := fmt.tprintf("%s/parent-slot-decoy", e.root)
			decoy_nested_prompts := fmt.tprintf("%s/nested-ws/.deckhand/prompts", parent_decoy)
			testing.expect(t, os.make_directory_all(nested_prompts) == nil)
			testing.expect(t, os.make_directory_all(decoy_nested_prompts) == nil)
			testing.expect(t, tk_write(fmt.tprintf("%s/owned.md", nested_prompts), "Nested original.\n"))
			testing.expect(t, tk_write(fmt.tprintf("%s/owned.md", decoy_nested_prompts), "ANCESTOR DECOY LEAK\n"))
			append(&state.projects, Project{id = 45, name = "Nested", cwd = nested_ws})
			defer {
				pop(&state.projects)
				if memory_is_symlink_path(parent_dir) {
					_ = posix.unlink(strings.clone_to_cstring(parent_dir, context.temp_allocator))
				}
				if os.is_dir(parent_moved) && !os.exists(parent_dir) {
					_ = posix.rename(strings.clone_to_cstring(parent_moved, context.temp_allocator), strings.clone_to_cstring(parent_dir, context.temp_allocator))
				}
			}
			cparent := strings.clone_to_cstring(parent_dir, context.temp_allocator)
			cpmvd := strings.clone_to_cstring(parent_moved, context.temp_allocator)
			cpdecoy := strings.clone_to_cstring(parent_decoy, context.temp_allocator)
			testing.expect(t, posix.rename(cparent, cpmvd) == 0, "move parent ancestor aside")
			testing.expect(t, posix.symlink(cpdecoy, cparent) == .OK, "symlink parent ancestor to decoy")
			testing.expect(t, !memory_is_symlink_path(nested_ws), "workspace leaf itself is not a symlink")
			testing.expect(t, memory_is_symlink_path(parent_dir), "parent ancestor above workspace is a symlink")

			anc_fd, _, anc_ok := open_verified_dir_fd(nested_prompts)
			if anc_fd >= 0 do posix.close(anc_fd)
			testing.expect(t, !anc_ok, "open_verified_dir_fd must fail closed when a parent ancestor above workspace is a symlink")
			n_tools := catalog_launch("claude", nested_ws, project_id = 45)
			for pf in prompts_launch_files_for("pi", nested_ws, &n_tools) {
				testing.expect(t, pf.name != "owned", "pi launch must not load decoy prompt via symlinked ancestor above workspace")
			}
			for rc in prompts_export_claude_commands(nested_ws, context.temp_allocator, &n_tools) {
				testing.expect(t, !strings.contains(rc.data, "ANCESTOR DECOY LEAK"), "Claude staging must not leak decoy via symlinked ancestor above workspace")
			}
		}

		// Pre-open swap (2): replace the workspace directory itself with a symlink to populated decoy.
		cproj := strings.clone_to_cstring(e.proj_c, context.temp_allocator)
		cmvd := strings.clone_to_cstring(proj_moved, context.temp_allocator)
		cdecoy := strings.clone_to_cstring(decoy_proj, context.temp_allocator)
		testing.expect(t, posix.rename(cproj, cmvd) == 0, "move workspace aside")
		testing.expect(t, posix.symlink(cdecoy, cproj) == .OK, "symlink workspace to decoy")
		testing.expect(t, memory_is_symlink_path(e.proj_c), "workspace swap must have succeeded")

		bad_fd, _, bad_ok := open_verified_dir_fd(proj_prompts)
		if bad_fd >= 0 do posix.close(bad_fd)
		testing.expect(t, !bad_ok, "open_verified_dir_fd must fail closed when workspace ancestor is a symlink")

		c_tools := catalog_launch("claude", e.proj_c, project_id = 44)
		for pf in prompts_launch_files_for("pi", e.proj_c, &c_tools) {
			testing.expect(t, pf.name != "owned", "pi launch must not load decoy prompt via symlinked workspace")
		}
		for rc in prompts_export_claude_commands(e.proj_c, context.temp_allocator, &c_tools) {
			testing.expect(t, !strings.contains(rc.data, "DECOY LEAK"), "Claude staging must not leak decoy prompt")
		}

		// Restore workspace and verify post-pin FD isolation when ancestor is swapped AFTER pinning.
		testing.expect(t, posix.unlink(cproj) == .OK)
		testing.expect(t, posix.rename(cmvd, cproj) == 0)
		pin_fd, pin_real, pin_ok := open_verified_dir_fd(proj_prompts)
		testing.expect(t, pin_ok, "re-pinning restored workspace must succeed")
		if pin_ok {
			testing.expect(t, posix.rename(cproj, cmvd) == 0)
			testing.expect(t, posix.symlink(cdecoy, cproj) == .OK)
			testing.expect(t, memory_is_symlink_path(e.proj_c))
			post_map := make(map[string]Managed_Prompt_File, 4, context.temp_allocator)
			prompts_collect_managed_dir_fd(pin_fd, pin_real, e.proj_c, true, &post_map)
			posix.close(pin_fd)
			for _, pf in post_map {
				testing.expect(t, !strings.contains(pf.body, "DECOY LEAK"), "post-pin FD read must never read decoy")
			}
			testing.expect(t, posix.unlink(cproj) == .OK)
			testing.expect(t, posix.rename(cmvd, cproj) == 0)
		}
	}

	// ---- Property 2: Publish-never-repair cache corruption sweep + FD-relative cleanup ----
	{
		cl_tools := catalog_launch("claude", e.proj_b, project_id = 43)
		outside := fmt.tprintf("%s/secret-outside.md", e.root)
		testing.expect(t, tk_write(outside, "OUTSIDE SENTINEL\n"))
		evil_cmds := fmt.tprintf("%s/evil-cmds", e.root)
		testing.expect(t, tk_write(fmt.tprintf("%s/deploy.md", evil_cmds), "EVIL TAMPER\n"))

		Corruption :: enum {
			Symlinked_Command,
			Deleted_Command,
			Symlinked_Commands_Dir,
			Extra_Command_File,
			Occupied_Compromised_Target,
		}
		for kind in Corruption {
			staged1 := claude_staged_plugin_dir(bundled, 0, context.temp_allocator, e.proj_b, &cl_tools)
			staged_cmd := fmt.tprintf("%s/commands/deploy.md", staged1)
			testing.expect_value(t, w8_read(staged_cmd), "Global deploy.\n")
			injected := fmt.tprintf("%s/commands/injected.md", staged1)

			switch kind {
			case .Symlinked_Command:
				os.remove(staged_cmd)
				testing.expect(t, posix.symlink(strings.clone_to_cstring(outside, context.temp_allocator), strings.clone_to_cstring(staged_cmd, context.temp_allocator)) == .OK)
			case .Deleted_Command:
				os.remove(staged_cmd)
			case .Symlinked_Commands_Dir:
				os.remove(staged_cmd)
				os.remove(fmt.tprintf("%s/commands", staged1))
				testing.expect(t, posix.symlink(strings.clone_to_cstring(evil_cmds, context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/commands", staged1), context.temp_allocator)) == .OK)
			case .Extra_Command_File:
				testing.expect(t, tk_write(injected, "INJECTED\n"))
			case .Occupied_Compromised_Target:
				remove_tree(staged1)
				testing.expect(t, posix.symlink(strings.clone_to_cstring(evil_cmds, context.temp_allocator), strings.clone_to_cstring(staged1, context.temp_allocator)) == .OK)
			}

			published := claude_staged_plugin_dir(bundled, 0, context.temp_allocator, e.proj_b, &cl_tools)
			testing.expect(t, published != staged1 && published != bundled, "must publish clean stage under fresh basename rather than repairing")
			pub_cmd := fmt.tprintf("%s/commands/deploy.md", published)
			testing.expect(t, !memory_is_symlink_path(pub_cmd) && os.is_file(pub_cmd))
			testing.expect_value(t, w8_read(pub_cmd), "Global deploy.\n")
			testing.expect(t, !os.exists(fmt.tprintf("%s/commands/injected.md", published)))

			// Compromised destination must be left untouched during publication, and outside sentinels survive.
			switch kind {
			case .Symlinked_Command:
				testing.expect(t, memory_is_symlink_path(staged_cmd), "compromised target symlinked command left untouched")
			case .Deleted_Command:
				testing.expect(t, !os.exists(staged_cmd), "compromised target deleted command left untouched")
			case .Symlinked_Commands_Dir:
				testing.expect(t, memory_is_symlink_path(fmt.tprintf("%s/commands", staged1)), "compromised target commands symlink left untouched")
			case .Extra_Command_File:
				testing.expect(t, os.exists(injected), "compromised target extra file left untouched")
			case .Occupied_Compromised_Target:
				testing.expect(t, memory_is_symlink_path(staged1), "occupied symlink target_dir left untouched")
			}
			testing.expect_value(t, w8_read(outside), "OUTSIDE SENTINEL\n")
			testing.expect_value(t, w8_read(fmt.tprintf("%s/deploy.md", evil_cmds)), "EVIL TAMPER\n")

			// Reset staged1 slot for next corruption kind.
			if memory_is_symlink_path(staged1) {
				_ = posix.unlink(strings.clone_to_cstring(staged1, context.temp_allocator))
			} else {
				remove_tree(staged1)
			}
		}

		// FD-relative cleanup (`remove_entry_at` / `remove_below`) against a symlink-replaced parent.
		clean_parent := fmt.tprintf("%s/clean-parent", e.root)
		clean_moved := fmt.tprintf("%s/clean-parent.moved", e.root)
		decoy_parent := fmt.tprintf("%s/decoy-parent", e.root)
		testing.expect(t, tk_write(fmt.tprintf("%s/victim/sub/leaf.txt", clean_parent), "delete me\n"))
		testing.expect(t, posix.symlink(strings.clone_to_cstring(outside, context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/victim/escape_link", clean_parent), context.temp_allocator)) == .OK)
		testing.expect(t, tk_write(fmt.tprintf("%s/victim/keep.txt", decoy_parent), "DECOY MUST SURVIVE\n"))

		pfd, _, pok := open_verified_dir_fd(clean_parent)
		testing.expect(t, pok, "pin clean_parent FD")
		if pok {
			cp := strings.clone_to_cstring(clean_parent, context.temp_allocator)
			cm := strings.clone_to_cstring(clean_moved, context.temp_allocator)
			cd := strings.clone_to_cstring(decoy_parent, context.temp_allocator)
			testing.expect(t, posix.rename(cp, cm) == 0)
			testing.expect(t, posix.symlink(cd, cp) == .OK)
			testing.expect(t, memory_is_symlink_path(clean_parent))

			fsio_remove_tree_at(pfd, "victim")
			posix.close(pfd)

			testing.expect(t, !os.exists(fmt.tprintf("%s/victim", clean_moved)), "pinned parent's victim tree must be removed")
			testing.expect_value(t, w8_read(fmt.tprintf("%s/victim/keep.txt", decoy_parent)), "DECOY MUST SURVIVE\n")
			testing.expect_value(t, w8_read(outside), "OUTSIDE SENTINEL\n")
		}
	}

	// ---- Property 3: Single-source shadowing sweep (catalog_resolve == catalog_launch == catalog_digest) ----
	pi_dir := fmt.tprintf("%s/pi-int", e.root)
	old_pi := pi_integration_override
	pi_integration_override = pi_dir
	pi_integration_forget()
	defer {
		pi_integration_override = old_pi
		pi_integration_forget()
	}
	testing.expect(t, tk_write(fmt.tprintf("%s/extensions.json", pi_dir), `{}`))
	testing.expect(t, tk_write(fmt.tprintf("%s/prompts/review.md", pi_dir), "Bundled review.\n"))

	assert_shadow_agreement :: proc(t: ^testing.T, label, ws: string, pid: u64, expect_managed_on, expect_bundled_on, expect_bundled_missing: bool) {
		f, _, _, err := catalog_load()
		testing.expect_value(t, err, "")
		defs := catalog_defs(&f, ws)
		ctx := Catalog_Context{ws, "pi", ""}
		r_m := catalog_resolve(&f, defs, ctx, "prompt:review")
		r_b := catalog_resolve(&f, defs, ctx, "prompt:pi:review")
		testing.expectf(t, r_m.on == expect_managed_on, "%s: prompt:review resolve.on=%v want %v", label, r_m.on, expect_managed_on)
		testing.expectf(t, r_b.on == expect_bundled_on, "%s: prompt:pi:review resolve.on=%v want %v", label, r_b.on, expect_bundled_on)
		if expect_bundled_missing {
			testing.expect_value(t, r_b.source, Resolve_Source.Missing)
		} else if !expect_bundled_on {
			testing.expect_value(t, r_b.source, Resolve_Source.Restricted)
		}

		// Independently construct expected active ID set and compare digests + launch.
		expected_ids := make([dynamic]string, 0, len(defs), context.temp_allocator)
		for d in catalog_rows(defs, ws) {
			if d.id == "prompt:review" {
				if expect_managed_on do append(&expected_ids, d.id)
			} else if d.id == "prompt:pi:review" {
				if expect_bundled_on do append(&expected_ids, d.id)
			} else if catalog_resolve(&f, defs, ctx, d.id).on {
				append(&expected_ids, d.id)
			}
		}
		expected_digest := catalog_digest_ids(expected_ids[:])
		got_digest := catalog_digest(&f, defs, ctx)
		launch := catalog_launch("pi", ws, project_id = pid)
		testing.expectf(t, got_digest == expected_digest, "%s: catalog_digest mismatch", label)
		testing.expectf(t, launch.digest == expected_digest, "%s: catalog_launch.digest mismatch", label)
		testing.expectf(t, launch.off["prompt:pi:review"] == !expect_bundled_on, "%s: launch.off[prompt:pi:review]=%v want %v", label, launch.off["prompt:pi:review"], !expect_bundled_on)
		testing.expectf(t, launch.off["prompt:review"] == (!expect_managed_on && r_m.source >= .Lock), "%s: launch.off[prompt:review] mismatch", label)
	}

	// 3.0. Oversized project review.md (> PROMPT_MAX_BYTES) is skipped at discovery too so it cannot
	// suppress bundled prompt:pi:review in catalog_resolve/catalog_digest while delivery rejects it.
	{
		huge_path := fmt.tprintf("%s/.deckhand/prompts/review.md", e.proj_dir)
		huge := make([]u8, PROMPT_MAX_BYTES + 1, context.temp_allocator)
		for &b in huge do b = 'x'
		testing.expect(t, tk_write(huge_path, string(huge)))
		assert_shadow_agreement(t, "oversized project review skipped (proj A)", e.proj_dir, 42, expect_managed_on = false, expect_bundled_on = true, expect_bundled_missing = false)
		_ = os.remove(huge_path)
	}

	// 3a. Project-only review.md ON in project A, unrelated in project B.
	testing.expect(t, run_command(Prompt_Create{harness = "pi", scope = "project", project_id = 42, name = "review"}, ui).ok)
	assert_shadow_agreement(t, "project-only ON (proj A)", e.proj_dir, 42, expect_managed_on = true, expect_bundled_on = false, expect_bundled_missing = false)
	assert_shadow_agreement(t, "project-only ON (unrelated proj B)", e.proj_b, 43, expect_managed_on = false, expect_bundled_on = true, expect_bundled_missing = false)

	// 3b. Project-only review.md OFF in project A -> bundled prompt:pi:review active again in both resolve & launch.
	testing.expect(t, run_command(Catalog_Set_Activations{changes = {"42/prompt:review=off"}}, ui).ok)
	assert_shadow_agreement(t, "project-only OFF (proj A)", e.proj_dir, 42, expect_managed_on = false, expect_bundled_on = true, expect_bundled_missing = false)
	assert_shadow_agreement(t, "project-only OFF (unrelated proj B)", e.proj_b, 43, expect_managed_on = false, expect_bundled_on = true, expect_bundled_missing = false)

	// 3c. Global replacement: bundled prompt:pi:review omitted at discovery and suppressed at launch everywhere.
	testing.expect(t, run_command(Prompt_Create{harness = "pi", scope = "global", name = "review", from = "prompt:pi:review"}, ui).ok)
	assert_shadow_agreement(t, "global replacement + proj A OFF", e.proj_dir, 42, expect_managed_on = false, expect_bundled_on = false, expect_bundled_missing = true)
	assert_shadow_agreement(t, "global replacement + proj B ON", e.proj_b, 43, expect_managed_on = true, expect_bundled_on = false, expect_bundled_missing = true)
	testing.expect(t, run_command(Catalog_Set_Activations{changes = {"42/prompt:review=on"}}, ui).ok)
	assert_shadow_agreement(t, "global replacement + proj A ON", e.proj_dir, 42, expect_managed_on = true, expect_bundled_on = false, expect_bundled_missing = true)

	// ---- P1 #5: Worktree/checkout B belonging to project A watches A's .deckhand/prompts, not B's ----
	tk_env(t, "DECKHAND_CMD", "true")
	tk_env(t, "DECKHAND_CLAUDE_BIN", "/nonexistent")
	wt_b := fmt.tprintf("%s/worktree-b", e.root)
	os.make_directory_all(fmt.tprintf("%s/.deckhand/prompts", wt_b))
	os.make_directory_all(fmt.tprintf("%s/.deckhand/prompts", e.proj_dir))
	os.make_directory_all(fmt.tprintf("%s/.deckhand/prompts", e.proj_b))

	reload_watch_reset()
	claude_reload_watch_reset()
	defer {
		reload_watch_reset()
		claude_reload_watch_reset()
	}

	s1_tabs := make([dynamic]Tab, 0, 2, context.temp_allocator)
	append(&s1_tabs, Tab{id = 501, kind = Pi_Tab{}, status = .Running, cwd = wt_b})
	append(&s1_tabs, Tab{id = 502, kind = Agent_Tab{harness = .Claude}, status = .Running, cwd = wt_b})
	s2_tabs := make([dynamic]Tab, 0, 2, context.temp_allocator)
	append(&s2_tabs, Tab{id = 503, kind = Pi_Tab{}, status = .Running, cwd = e.proj_b})
	append(&s2_tabs, Tab{id = 504, kind = Agent_Tab{harness = .Claude}, status = .Running, cwd = e.proj_b})

	old_sessions := state.open_sessions
	sessions := make([dynamic]Open_Session, 0, 2, context.temp_allocator)
	append(&sessions, Open_Session{id = 601, project_id = 42, cwd = wt_b, tabs = s1_tabs})
	append(&sessions, Open_Session{id = 602, project_id = 43, cwd = e.proj_b, tabs = s2_tabs})
	state.open_sessions = sessions
	defer {
		// Free any heap strings/arrays allocated by reload_apply / claude_reload_apply on state.reload.
		for &s in state.open_sessions do for &tb in s.tabs {
			delete(tb.reload.version)
			delete(tb.reload.note)
		}
		for p in state.reload.changed do delete(p)
		delete(state.reload.changed)
		state.reload.changed = nil
		for p in state.reload.claude.changed do delete(p)
		delete(state.reload.claude.changed)
		state.reload.claude.changed = nil
		delete(state.reload.claude.version)
		delete(state.reload.claude.ident)
		state.reload.claude.version, state.reload.claude.ident = "", ""
		state.open_sessions = old_sessions
	}

	// Establish baseline watchers.
	reload_poll()
	_ = reload_flush(time.tick_add(time.tick_now(), 2 * RELOAD_DEBOUNCE))
	claude_reload_poll_now(.Claude)
	state.open_sessions[0].tabs[0].reload.stale = false
	state.open_sessions[0].tabs[1].reload.stale = false
	state.open_sessions[1].tabs[0].reload.stale = false
	state.open_sessions[1].tabs[1].reload.stale = false

	pi_srcs := reload_sources_for_test()
	cl_srcs := claude_reload_sources_for_test(.Claude)
	proj_a_prompts_key := fmt.tprintf("%s/.deckhand/prompts/", e.proj_dir)
	wt_b_prompts_key := fmt.tprintf("%s/.deckhand/prompts/", wt_b)
	testing.expect(t, proj_a_prompts_key in pi_srcs, "pi watcher must watch owning project A's .deckhand/prompts")
	testing.expect(t, wt_b_prompts_key not_in pi_srcs, "pi watcher must NOT watch worktree checkout B's .deckhand/prompts")
	testing.expect(t, proj_a_prompts_key in cl_srcs, "Claude watcher must watch owning project A's .deckhand/prompts")
	testing.expect(t, wt_b_prompts_key not_in cl_srcs, "Claude watcher must NOT watch worktree checkout B's .deckhand/prompts")

	// Writing into checkout B's .deckhand/prompts must NOT mark project A's worktree tabs stale.
	wt_wrong := fmt.tprintf("%s/.deckhand/prompts/wrong.md", wt_b)
	testing.expect(t, tk_write(wt_wrong, "Ignored.\n"))
	reload_fs_event(wt_wrong)
	_ = reload_flush(time.tick_add(time.tick_now(), 2 * RELOAD_DEBOUNCE))
	claude_reload_poll_now(.Claude)
	testing.expect(t, !state.open_sessions[0].tabs[0].reload.stale, "checkout B prompt must not stale pi tab owned by A")
	testing.expect(t, !state.open_sessions[0].tabs[1].reload.stale, "checkout B prompt must not stale Claude tab owned by A")

	// Writing into owning project A's .deckhand/prompts MUST mark project A's worktree-B tabs stale,
	// while leaving project B's tabs untouched.
	proj_a_prompt := fmt.tprintf("%s/.deckhand/prompts/owned.md", e.proj_dir)
	testing.expect(t, tk_write(proj_a_prompt, "Owned by A.\n"))
	reload_fs_event(proj_a_prompt)
	_ = reload_flush(time.tick_add(time.tick_now(), 2 * RELOAD_DEBOUNCE))
	claude_reload_poll_now(.Claude)
	testing.expect(t, state.open_sessions[0].tabs[0].reload.stale, "owning project A prompt must stale pi tab in worktree B")
	testing.expect(t, state.open_sessions[0].tabs[1].reload.stale, "owning project A prompt must stale Claude tab in worktree B")
	testing.expect(t, !state.open_sessions[1].tabs[0].reload.stale, "project A prompt must not stale project B pi tab")
	testing.expect(t, !state.open_sessions[1].tabs[1].reload.stale, "project A prompt must not stale project B Claude tab")

	// Editor save path for Claude also targets worktree-B tab via owning workspace scope.
	state.open_sessions[0].tabs[1].reload.stale = false
	state.open_sessions[1].tabs[1].reload.stale = false
	claude_reload_note_save(proj_a_prompt)
	_ = claude_reload_flush(time.tick_add(time.tick_now(), 2 * RELOAD_DEBOUNCE), .Claude)
	testing.expect(t, state.open_sessions[0].tabs[1].reload.stale, "claude_reload_note_save on A's prompt must stale worktree-B tab")
	testing.expect(t, !state.open_sessions[1].tabs[1].reload.stale, "claude_reload_note_save on A's prompt must not stale project B tab")
}

// Exercise the public commands, including the wire names consumed by Settings.
@(test)
project_harness_settings :: proc(t: ^testing.T) {
	e := w8_begin(t, "project-harness")
	tk_env(t, "HOME", e.home_dir)
	tk_env(t, "PATH", "/usr/bin:/bin")
	ui := Caller{kind = .UI}
	web := Caller{kind = .UI, web = true}
	cmd, err := parse_command(`{"type":"set_project_harness","project_id":43,"harness":"pi","field":"model","value":"private-model"}`, context.temp_allocator)
	testing.expect_value(t, err, "")
	if err != "" do return
	testing.expect(t, !run_command(cmd, web).ok)
	r := run_command(cmd, ui)
	cid := u64(w8_num(w8_obj(t, r), "change_id"))
	testing.expectf(t, r.ok && cid > 0, "no undo id: %s %s", r.error, r.data)
	path := fmt.tprintf("%s/project-harnesses.json", e.data_root)
	before := w8_read(path)
	for invalid in ([]Set_Project_Harness{{43, .Pi, "flags", "--model nested", ""}, {43, .Pi, "flags", "--session stolen", ""}, {43, .Pi, "account", "Work", ""}, {43, .Claude, "account", "unknown", ""}, {43, .Pi, "thinking", "not-a-level", ""}, {0, .Pi, "model", "other", ""}}) {
		testing.expect(t, !run_command(invalid, ui).ok)
		testing.expect_value(t, w8_read(path), before)
	}
	for undo in ([]bool{false, true}) {
		if undo {
			testing.expect(t, !run_command(Ledger_Undo{change_id = cid}, web).ok)
			testing.expect(t, !run_command(Ledger_Undo{id = PROJECT_HARNESS_LEDGER}, {kind = .UI, hub = true}).ok)
			testing.expect_value(t, w8_read(path), before)
			u := run_command(Ledger_Undo{change_id = cid}, ui)
			testing.expect(t, u.ok, u.error)
		}
		cp := ui_control_plane_gather(atlas = false, settings = false)
		for browser in ([]bool{false, true}) {
			text, _ := ui_view_json(&state, "settings", {web = browser}, &cp)
			testing.expect_value(t, json_path(text, "undo.change_id"), undo ? "0" : fmt.tprint(cid))
			testing.expect_value(t, json_path(text, "undo.area"), undo ? "" : "harnesses")
			if !undo do testing.expect_value(t, json_path(text, "undo.project_id"), "43")
			testing.expect_value(t, strings.count(text, `"model_source":"project"`), undo ? 0 : 1)
			testing.expect_value(t, strings.contains(text, "private-model"), !browser && !undo)
		}
	}
	testing.expect(t, run_command(Set_Harness_Flags{.Pi, "--offline --model global:low"}, ui).ok)
	for c in ([]Set_Project_Harness{{43, .Pi, "flags", "--provider private-provider", ""}, {43, .Pi, "thinking", "high", ""}}) do testing.expect(t, run_command(c, ui).ok)
	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}}) {
		cp := ui_control_plane_gather(atlas = false, settings = false)
		text, _ := ui_view_json(&state, "settings", scope, &cp)
		testing.expect_value(t, strings.contains(text, "private-provider"), !scope.web && !scope.hub)
		testing.expect_value(t, strings.count(text, `"flags_source":"project"`), 1)
	}
	saved := w8_read(path)
	bulk := run_command(Ledger_Undo{since_ts = 1}, ui)
	testing.expect(t, bulk.ok && w8_read(path) == saved, bulk.data)
	for step in 0..<3 {
		if step == 1 do testing.expect(t, run_command(Set_Project_Harness{43, .Pi, "thinking", "", ""}, ui).ok)
		if step == 2 do testing.expect(t, run_command(Set_Project_Harness{43, .Pi, "all", "", ""}, ui).ok)
		args := harness_with_defaults(.Pi, nil, project_harness_for(e.proj_b, .Pi))
		_, model, level := harness_flag_summary(.Pi, args)
		testing.expect_value(t, model, "global")
		testing.expect_value(t, level, step == 0 ? "high" : "low")
		testing.expect_value(t, flags_join(harness_options(.Pi, args)), step == 2 ? "--offline" : "--provider private-provider")
	}
}

@(test)
harness_model_round_trip :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	ui := Caller{kind = .UI}
	other := [Harness]string{.Pi = "--offline", .Claude = `--add-dir '/a b'`, .Codex = "--search", .Agy = "--sandbox", .Copilot = "--no-auto-update"}
	old := [Harness]string{.Pi = "--model old:low", .Claude = "--model=old --effort low", .Codex = `-c model=old -c model_reasoning_effort=low`, .Agy = "--model old --effort=low", .Copilot = "--model old --reasoning-effort low"}
	for h in Harness {
		for model in ([]string{"new-model", ""}) do for thinking in ([]string{"high", ""}) {
			line := fmt.tprintf("%s %s", old[h], other[h])
			testing.expect(t, run_command(Set_Harness_Flags{harness = h, flags = line}, ui).ok)
			text := fmt.tprintf(`{{"type":"set_harness_model","harness":%q,"model":%q,"thinking":%q}}`, enum_wire_name(h), model, thinking)
			cmd, err := parse_command(text, context.temp_allocator)
			testing.expect_value(t, err, "")
			if err != "" do return
			testing.expect(t, !run_command(cmd, {kind = .UI, web = true}).ok)
			testing.expect(t, !run_command(Set_Harness_Model{harness = h, model = "--help", thinking = "high"}, ui).ok)
			testing.expect_value(t, state.settings.harness_flags[h], line)
			r := run_command(cmd, ui)
			testing.expectf(t, r.ok, "%s: %s", text, r.error)
			args := harness_default_args(h)
			_, m, level := harness_flag_summary(h, args)
			testing.expect_value(t, m, model)
			testing.expect_value(t, level, thinking)
			testing.expect(t, strings.contains(flags_join(args), other[h]))
		}
	}
}

@(test)
project_harness_account_lifetime :: proc(t: ^testing.T) {
	e := w8_begin(t, "project-harness-accounts")
	tk_env(t, "HOME", e.home_dir)
	tk_env(t, "PATH", "/usr/bin:/bin")
	ui := Caller{kind = .UI}
	path := fmt.tprintf("%s/project-harnesses.json", e.data_root)
	for h in ([]Harness{.Codex, .Agy}) {
		other := tk_dir(t, "other-account")
		add: Command = Add_Claude_Account{dir = other, label = "Work", harness = h}
		if h == .Agy do add = Add_Antigravity_Account{dir = other, label = "Work"}
		if !testing.expect(t, run_command(add, ui).ok) do continue
		testing.expect(t, run_command(Set_Project_Harness{43, h, "account", "Work", ""}, ui).ok)
		os.remove_all(other)
		claude_accounts_gen += 1
		agy_accounts_gen += 1
		r := run_command(New_Claude_Session{project_id = 43, harness = h}, ui)
		testing.expectf(t, !r.ok && json_path(r.data, "code") == "project_account_unavailable" && len(state.open_sessions) == 0, "%v: %s", h, r.error)
	}
	add := Add_Claude_Account{dir = tk_dir(t, "claude-other"), label = "Work", harness = .Claude}
	set := Set_Project_Harness{44, .Claude, "account", "Work", ""}
	remove := Remove_Claude_Account{account = "Work", harness = .Claude}
	testing.expect(t, run_command(add, ui).ok && run_command(set, ui).ok)
	clear := run_command(Set_Project_Harness{44, .Claude, "account", "", ""}, ui)
	cid := u64(w8_num(w8_obj(t, clear), "change_id"))
	testing.expect(t, run_command(remove, ui).ok)
	saved := w8_read(path)
	testing.expect(t, !run_command(Ledger_Undo{change_id = cid}, ui).ok && w8_read(path) == saved, "undo cannot resurrect a removed account")
	testing.expect(t, run_command(add, ui).ok && run_command(Ledger_Undo{change_id = cid}, ui).ok)
	testing.expect_value(t, project_harness_for(e.proj_c, .Claude).account, add.dir)
	p := find_project(44)
	p.group = .Chats
	testing.expect_value(t, project_harness_removal_refusal(.Claude, add.dir), "")
	p.group = .Projects
	os.remove_all(e.proj_c)
	testing.expect(t, run_command(Projects_Forget_Missing{cwds = {e.proj_c}}, ui).ok && find_project(44) == nil)
	testing.expect(t, !strings.contains(w8_read(path), e.proj_c) && strings.contains(w8_read(path), e.proj_b))
	r := run_command(remove, ui)
	testing.expect(t, r.ok, r.error)
}

@(test)
project_harness_bypass_confirmation :: proc(t: ^testing.T) {
	e := w8_begin(t, "project-harness-bypass")
	ui := Caller{kind = .UI}
	path := fmt.tprintf("%s/project-harnesses.json", e.data_root)
	for c in ([]Set_Project_Harness{
		{43, .Claude, "flags", "--dangerously-skip-permissions", ""},
		{43, .Claude, "flags", "--permission-mode bypassPermissions", ""},
		{43, .Claude, "flags", "--permission-mode=bypassPermissions", ""},
		{43, .Codex, "flags", "--dangerously-bypass-approvals-and-sandbox", ""},
		{43, .Copilot, "flags", "--yolo", ""}, {43, .Copilot, "flags", "--allow-all", ""},
		{43, .Agy, "flags", "--dangerously-skip-permissions", ""},
		{43, .Agy, "flags", "--dangerously-skip-permissions=true", ""},
	}) {
		before := w8_read(path)
		r := run_command(c, ui)
		if !testing.expectf(t, !r.ok && r.error == "needs_confirmation" && r.confirm_token != "" && len(state.pending_confirmations) == 1 && w8_read(path) == before, "%s: %s", c.value, r.error) do continue
		if c.harness == .Claude do testing.expect_value(t, r.confirm_summary, CLAUDE_SKIP_CONFIRM)
		altered := c
		altered.confirm = r.confirm_token
		altered.value = fmt.tprintf("%s %s", c.value, c.value)
		testing.expect(t, !run_command(altered, ui).ok && w8_read(path) == before)
		for pid in ([]int{44, 43}) {
			cmd, why := parse_command(fmt.tprintf(`{{"type":"set_project_harness","project_id":%d,"harness":%q,"field":"flags","value":%q,"confirm":%q}}`, pid, enum_wire_name(c.harness), c.value, r.confirm_token), context.temp_allocator)
			testing.expect_value(t, why, "")
			testing.expect(t, !run_command(cmd, {kind = .UI, web = true}).ok)
			testing.expect_value(t, run_command(cmd, ui).ok, pid == 43)
			if pid != 43 do testing.expect_value(t, w8_read(path), before)
		}
		choice := project_harness_for(e.proj_b, c.harness)
		testing.expect(t, choice.flags == c.value && len(state.pending_confirmations) == 0)
		testing.expect_value(t, len(harness_with_defaults(c.harness, nil, choice, false)), 0)
	}
}

@(test)
w08_managed_only_policy_and_authority :: proc(t: ^testing.T) {
	e := w8_begin(t, "managed-only-policy")
	ui := Caller{kind = .UI}
	w8_seed_catalog(t, []Tool_Def{w8_def("sk:a", "skills", true)})

	// 1. Backward compatibility: absent managed_only defaults to false / inherit everywhere.
	f0, _, _, err0 := catalog_load()
	testing.expect_value(t, err0, "")
	testing.expect_value(t, f0.managed_only, false)
	testing.expect_value(t, catalog_workspace_managed_only(&f0, e.proj_dir), Activation_Mode.Inherit)
	testing.expect_value(t, catalog_managed_only_effective(&f0, e.proj_dir, "pi"), false)
	base_digest := catalog_launch("pi", e.proj_dir).digest
	testing.expect(t, !catalog_launch("pi", e.proj_dir).managed_only)

	// 2. Authority: local user only; mod, panel, tab_host, control, none, web and hub are refused.
	before_bytes := w8_read(catalog_file_path())
	for bad_caller in ([]Caller{
		{kind = .None},
		{kind = .Mod, mod_id = "m1"},
		{kind = .Panel, tab_id = 1},
		{kind = .Tab_Host},
		{kind = .Control},
		{kind = .UI, web = true},
		{kind = .UI, hub = true},
	}) {
		r := run_command(Catalog_Set_Policy{project_id = 0, managed_only = "on"}, bad_caller)
		testing.expectf(t, !r.ok, "caller %v must be refused", bad_caller)
	}
	testing.expect_value(t, w8_read(catalog_file_path()), before_bytes)

	// 3. Invalid inputs refuse and leave catalog untouched.
	for bad in ([]Catalog_Set_Policy{
		{project_id = 0, managed_only = "inherit"},
		{project_id = 0, managed_only = "true"},
		{project_id = 42, managed_only = "maybe"},
		{project_id = 9999, managed_only = "on"},
	}) {
		r := run_command(bad, ui)
		testing.expectf(t, !r.ok, "invalid policy %v must be refused", bad)
	}
	testing.expect_value(t, w8_read(catalog_file_path()), before_bytes)

	// 4. Project override "on" with library default off: affects project 42, not project 43 or global_only agy.
	r_on := w8_obj(t, run_command(Catalog_Set_Policy{project_id = 42, managed_only = "on"}, ui))
	testing.expect(t, !w8_bool(r_on, "managed_only_default") && w8_str(r_on, "managed_only_here") == "on" && w8_bool(r_on, "managed_only_effective"))
	cid_on := u64(w8_num(r_on, "change_id"))
	testing.expect(t, cid_on > 0)
	// Warm library_store read preserves managed_only on both file and workspace.
	f1, _, _, err1 := catalog_load()
	testing.expect_value(t, err1, "")
	testing.expect(t, !f1.managed_only && catalog_workspace_managed_only(&f1, e.proj_dir) == .On)
	l42 := catalog_launch("pi", e.proj_dir, project_id = 42)
	l43 := catalog_launch("pi", e.proj_b, project_id = 43)
	lagy := catalog_launch("agy", e.proj_dir, project_id = 42)
	testing.expect(t, l42.managed_only && !l42.managed_only_default && l42.digest != base_digest)
	testing.expect(t, !l43.managed_only && l43.digest == base_digest)
	testing.expect(t, !lagy.managed_only, "global_only harness follows library default")

	// 5. Toggling a tool activation does not drop workspace managed_only override.
	testing.expect(t, run_command(Catalog_Set_Activation{project_id = 42, tool_id = "sk:a", mode = "off"}, ui).ok)
	testing.expect(t, run_command(Catalog_Set_Activation{project_id = 42, tool_id = "sk:a", mode = "inherit"}, ui).ok)
	testing.expect(t, catalog_launch("pi", e.proj_dir, project_id = 42).managed_only, "workspace managed_only survives empty tool overrides")

	// 6. Library default "on" + project 43 explicit "off" + project 42 "inherit".
	//    Pi's launch digest must also change when library default flips even while a project
	//    has an explicit "on" or "off" override (because DECKHAND_AGY_MANAGED_ONLY follows library default).
	d_pi_42_pinned_on_lib_off := catalog_launch("pi", e.proj_dir, project_id = 42).digest
	testing.expect(t, run_command(Catalog_Set_Policy{project_id = 43, managed_only = "off"}, ui).ok)
	d_pi_43_pinned_off_lib_off := catalog_launch("pi", e.proj_b, project_id = 43).digest
	testing.expect_value(t, d_pi_43_pinned_off_lib_off, base_digest)
	r_lib := w8_obj(t, run_command(Catalog_Set_Policy{project_id = 0, managed_only = "on"}, ui))
	testing.expect(t, w8_bool(r_lib, "managed_only_default") && w8_bool(r_lib, "managed_only_effective"))
	d_pi_42_pinned_on_lib_on := catalog_launch("pi", e.proj_dir, project_id = 42).digest
	d_pi_43_pinned_off_lib_on := catalog_launch("pi", e.proj_b, project_id = 43).digest
	testing.expect(t, d_pi_42_pinned_on_lib_on != d_pi_42_pinned_on_lib_off, "pi digest must change on library default flip while project is pinned on")
	testing.expect(t, d_pi_43_pinned_off_lib_on != d_pi_43_pinned_off_lib_off, "pi digest must change on library default flip while project is pinned off")
	testing.expect(t, d_pi_42_pinned_on_lib_on != d_pi_43_pinned_off_lib_on, "pinned on vs pinned off stay distinct")
	r_off := w8_obj(t, run_command(Catalog_Set_Policy{project_id = 43, managed_only = "off"}, ui))
	testing.expect(t, w8_bool(r_off, "managed_only_default") && w8_str(r_off, "managed_only_here") == "off" && !w8_bool(r_off, "managed_only_effective"))
	r_inh := w8_obj(t, run_command(Catalog_Set_Policy{project_id = 42, managed_only = "inherit"}, ui))
	testing.expect(t, w8_bool(r_inh, "managed_only_default") && w8_str(r_inh, "managed_only_here") == "inherit" && w8_bool(r_inh, "managed_only_effective"))
	testing.expect(t, catalog_launch("pi", e.proj_dir, project_id = 42).managed_only)
	testing.expect(t, !catalog_launch("pi", e.proj_b, project_id = 43).managed_only)
	testing.expect(t, catalog_launch("agy", e.proj_b, project_id = 43).managed_only, "global_only harness follows library default even when project is off")
	// catalog_list digest must agree with catalog_launch for pi when library default is on and project is pinned off.
	cl_dig := w8_obj(t, run_command(Catalog_List{project_id = 43, harness = "pi"}, ui))
	testing.expect_value(t, w8_str(cl_dig, "digest"), d_pi_43_pinned_off_lib_on)

	// 7. catalog_list and deck.view("tools") project managed_only fields and per-adapter isolation notes.
	cl := w8_obj(t, run_command(Catalog_List{project_id = 43, harness = "pi"}, ui))
	testing.expect(t, w8_bool(cl, "managed_only_default") && w8_str(cl, "managed_only_here") == "off" && !w8_bool(cl, "managed_only_effective"))
	state.selected_project = 43
	cp := ui_control_plane_gather(atlas = false, settings = false)
	testing.expect(t, cp.managed_only_default && cp.managed_only_here == .Off && !cp.managed_only_effective)
	tools_text, _ := ui_view_json(&state, "tools", {}, &cp)
	view := w8_obj(t, {ok = true, data = tools_text})
	cat := view["catalog"].(json.Object)
	testing.expect(t, w8_bool(cat, "managed_only_default") && w8_str(cat, "managed_only_here") == "off" && !w8_bool(cat, "managed_only_effective"))
	for hid in ([]string{"pi", "claude", "codex", "agy", "copilot"}) {
		ad := w8_find(view["adapters"], "id", hid)
		testing.expectf(t, w8_str(ad, "isolation_support") != "" && w8_str(ad, "isolation_note") != "", "adapter %s isolation metadata missing", hid)
	}

	// 8. Undo restores previous policy state.
	cid_inh := u64(w8_num(r_inh, "change_id"))
	testing.expect(t, cid_inh > 0 && run_command(Ledger_Undo{change_id = cid_inh}, ui).ok)
	f_undone, _, _, _ := catalog_load(fresh = true)
	testing.expect_value(t, catalog_workspace_managed_only(&f_undone, e.proj_dir), Activation_Mode.On)

	// 9. Corrupt managed_only on disk (invalid string, explicit JSON null, or wrong type on root/workspace)
	//    fails closed and refuses writes without modifying the file.
	for bad_json in ([]string{
		fmt.tprintf(`{{"v":1,"managed_only":false,"workspaces":[{{"key":%q,"managed_only":"invalid","tools":[]}}]}}`, e.proj_dir),
		`{"v":1,"managed_only":null,"workspaces":[]}`,
		`{"v":1,"managed_only":"on","workspaces":[]}`,
		fmt.tprintf(`{{"v":1,"managed_only":false,"workspaces":[{{"key":%q,"managed_only":null,"tools":[]}}]}}`, e.proj_dir),
		fmt.tprintf(`{{"v":1,"managed_only":false,"workspaces":[{{"key":%q,"managed_only":true,"tools":[]}}]}}`, e.proj_dir),
	}) {
		testing.expect(t, tk_write(catalog_file_path(), bad_json))
		_, _, _, perr := catalog_load(fresh = true)
		testing.expectf(t, perr != "", "malformed managed_only must fail closed: %s", bad_json)
		testing.expectf(t, !run_command(Catalog_Set_Policy{project_id = 0, managed_only = "off"}, ui).ok, "write must be refused on malformed catalog: %s", bad_json)
		testing.expect_value(t, w8_read(catalog_file_path()), bad_json)
	}
}

@(test)
project_harness_bypass_control_free_and_undo :: proc(t: ^testing.T) {
	e := w8_begin(t, "project-harness-control-free")
	ui := Caller{kind = .UI}
	ctl := Caller{kind = .Control}
	path := fmt.tprintf("%s/project-harnesses.json", e.data_root)

	// Switch to Free: all 5 control confirmation classes are Auto, yet permission-weakening flags
	// MUST still force explicit human confirmation (never auto-run, never self-confirmed).
	testing.expect(t, run_command(Set_Permission_Level{level = .Free}, ui).ok)
	for c in ([]Set_Project_Harness{
		// Codex equivalent full-access, approval-bypass, and -c config overrides
		{43, .Codex, "flags", "--dangerously-bypass-approvals-and-sandbox", ""},
		{43, .Codex, "flags", "--sandbox danger-full-access", ""},
		{43, .Codex, "flags", "--sandbox=danger-full-access", ""},
		{43, .Codex, "flags", "-s danger-full-access", ""},
		{43, .Codex, "flags", "-sdanger-full-access", ""},
		{43, .Codex, "flags", "-s=danger-full-access", ""},
		{43, .Codex, "flags", "--ask-for-approval never", ""},
		{43, .Codex, "flags", "--ask-for-approval=never", ""},
		{43, .Codex, "flags", "-a never", ""},
		{43, .Codex, "flags", "-anever", ""},
		{43, .Codex, "flags", "-a on-failure", ""},
		{43, .Codex, "flags", "--approve-for-me", ""},
		{43, .Codex, "flags", "-c sandbox_mode=danger-full-access", ""},
		{43, .Codex, "flags", `--config sandbox_mode="danger-full-access"`, ""},
		{43, .Codex, "flags", "-csandbox_mode=danger-full-access", ""},
		{43, .Codex, "flags", "--config=sandbox_mode=danger-full-access", ""},
		{43, .Codex, "flags", "-c approval_policy=never", ""},
		{43, .Codex, "flags", `--config=approval_policy="never"`, ""},
		{43, .Codex, "flags", "-c approval_policy=on-failure", ""},
		{43, .Codex, "flags", "-c sandbox_workspace_write.network_access=true", ""},
		// Claude equivalent bypass / auto / tool-allow / settings overrides
		{43, .Claude, "flags", "--dangerously-skip-permissions", ""},
		{43, .Claude, "flags", "--allow-dangerously-skip-permissions", ""},
		{43, .Claude, "flags", "--permission-mode bypassPermissions", ""},
		{43, .Claude, "flags", "--permission-mode=bypassPermissions", ""},
		{43, .Claude, "flags", "--permission-mode auto", ""},
		{43, .Claude, "flags", "--permission-mode=auto", ""},
		{43, .Claude, "flags", "--allowedTools Bash", ""},
		{43, .Claude, "flags", `--settings {"permissions":{"defaultMode":"bypassPermissions"}}`, ""},
		// Copilot & Agy equivalents
		{43, .Copilot, "flags", "--yolo", ""},
		{43, .Copilot, "flags", "--no-sandbox", ""},
		{43, .Copilot, "flags", "--allow-tool shell", ""},
		{43, .Agy, "flags", "--mode auto", ""},
	}) {
		before := w8_read(path)
		r := run_command(c, ctl)
		if !testing.expectf(t, !r.ok && r.error == "needs_confirmation" && r.confirm_by_user && r.confirm_token == "" && w8_read(path) == before, "%v %q must force human confirmation under Free (got ok=%v err=%q)", c.harness, c.value, r.ok, r.error) {
			for len(state.pending_confirmations) > 0 do pending_confirmation_remove(0)
			continue
		}
		if testing.expect_value(t, len(state.pending_confirmations), 1) {
			tok := state.pending_confirmations[0].token
			self := c
			self.confirm = tok
			testing.expectf(t, !run_command(self, ctl).ok && w8_read(path) == before, "%v %q: control must not self-confirm", c.harness, c.value)
			pending_confirmation_remove(0)
		}
	}

	// Non-weakening flags still auto-run under Free for .Control.
	for safe in ([]Set_Project_Harness{
		{43, .Codex, "flags", "--strict-config", ""},
		{43, .Codex, "flags", "-s read-only", ""},
		{43, .Claude, "flags", "--verbose", ""},
	}) {
		r := run_command(safe, ctl)
		testing.expectf(t, r.ok, "%v %q should auto-run under Free: %s", safe.harness, safe.value, r.error)
	}

	// Regression: Atlas CANNOT resurrect previously revoked Claude or Codex bypass flags via ledger_undo
	// under Strict, Balanced, or Free (neither by change_id, entry id, nor since_ts).
	apply_ui_bypass :: proc(t: ^testing.T, c: Set_Project_Harness) {
		ui := Caller{kind = .UI}
		r := run_command(c, ui)
		testing.expect(t, !r.ok && r.error == "needs_confirmation" && r.confirm_token != "")
		confirmed := c
		confirmed.confirm = r.confirm_token
		testing.expect(t, run_command(confirmed, ui).ok)
	}
	apply_ui_bypass(t, {43, .Claude, "flags", "--dangerously-skip-permissions", ""})
	apply_ui_bypass(t, {43, .Codex, "flags", "-c sandbox_mode=danger-full-access", ""})
	rev_claude := w8_obj(t, run_command(Set_Project_Harness{43, .Claude, "flags", "", ""}, ui))
	cid_claude := u64(w8_num(rev_claude, "change_id"))
	rev_codex := w8_obj(t, run_command(Set_Project_Harness{43, .Codex, "flags", "", ""}, ui))
	cid_codex := u64(w8_num(rev_codex, "change_id"))
	testing.expect(t, cid_claude > 0 && cid_codex > 0)
	revoked_bytes := w8_read(path)

	for lvl in ([]Permission_Level{.Strict, .Balanced, .Free}) {
		testing.expect(t, run_command(Set_Permission_Level{level = lvl}, ui).ok)
		for bad in ([]Ledger_Undo{{change_id = cid_codex}, {change_id = cid_claude}, {id = PROJECT_HARNESS_LEDGER}}) {
			r := run_command(bad, ctl)
			testing.expectf(t, !r.ok && r.error != "needs_confirmation", "%v %v must refuse without parking: %s", lvl, bad, r.error)
			testing.expect_value(t, len(state.pending_confirmations), 0)
			testing.expect_value(t, w8_read(path), revoked_bytes)
		}
		// Bulk since_ts skips PROJECT_HARNESS_LEDGER.
		_ = run_command(Ledger_Undo{since_ts = 1}, ctl)
		for len(state.pending_confirmations) > 0 do pending_confirmation_remove(0)
		testing.expect_value(t, w8_read(path), revoked_bytes)
		testing.expect_value(t, project_harness_for(e.proj_b, .Claude).flags, "")
		testing.expect_value(t, project_harness_for(e.proj_b, .Codex).flags, "")
	}

	// Local UI can still undo its own project-harness change directly.
	testing.expect(t, run_command(Ledger_Undo{change_id = cid_codex}, ui).ok)
	testing.expect_value(t, project_harness_for(e.proj_b, .Codex).flags, "-c sandbox_mode=danger-full-access")
}

@(test)
w08_template_save_sync_control_confirmation :: proc(t: ^testing.T) {
	e := w8_begin(t, "w8tpl-sync-ctl")
	ui := Caller{kind = .UI}
	ctl := Caller{kind = .Control}
	w8_seed_catalog(t, []Tool_Def{w8_def("sk:a", "skills"), w8_def("sk:b", "skills")})
	cpath, tpath := catalog_file_path(), templates_file_path()

	o := w8_obj(t, run_command(Setup_Template_Save{name = "Team", harness = "claude", selections = []string{"sk:a=on"}}, ui))
	id := w8_str(o, "id")
	testing.expect(t, run_command(Setup_Template_Apply{template_id = id, project_id = 42}, ui).ok)

	// Under Balanced: save without sync auto-runs (Library_Write = Auto).
	testing.expect(t, run_command(Set_Permission_Level{level = .Balanced}, ui).ok)
	testing.expect(t, run_command(Setup_Template_Save{id = id, name = "Team", harness = "claude", selections = []string{"sk:a=on", "sk:b=off"}, sync = false}, ctl).ok)

	// Under Balanced: save WITH sync=true MUST ask (Fs_Write = Ask) BEFORE saving or syncing anything.
	cat_before, tpl_before := w8_read(cpath), w8_read(tpath)
	cmd_sync := Setup_Template_Save{id = id, name = "Team", harness = "claude", selections = []string{"sk:a=on", "sk:b=on"}, sync = true}
	r_ask := run_command(cmd_sync, ctl)
	testing.expectf(t, !r_ask.ok && r_ask.error == "needs_confirmation" && r_ask.confirm_by_user, "Balanced must park save+sync: %s", r_ask.error)
	testing.expectf(t, strings.contains(r_ask.confirm_summary, "and sync linked projects"), "summary must mention sync: %s", r_ask.confirm_summary)
	testing.expect_value(t, w8_read(tpath), tpl_before)
	testing.expect_value(t, w8_read(cpath), cat_before)
	if testing.expect_value(t, len(state.pending_confirmations), 1) {
		tok := state.pending_confirmations[0].token
		cmd_self := cmd_sync
		cmd_self.confirm = tok
		testing.expect(t, !run_command(cmd_self, ctl).ok)
		testing.expect_value(t, w8_read(tpath), tpl_before)
		testing.expect_value(t, w8_read(cpath), cat_before)

		r_ok := w8_obj(t, run_command(cmd_self, ui))
		testing.expect(t, w8_num(r_ok, "sync_change_id") > 0 && w8_bool(w8_res(t, 42, "claude", "sk:b"), "on"))
		testing.expect_value(t, len(state.pending_confirmations), 0)
	}

	// Custom policy: Library_Write = Ask, Fs_Write = Auto -> save+sync still asks (stricter of both).
	testing.expect(t, run_command(Set_Confirm_Policy{caller = .Control, class = .Fs_Write, mode = .Auto}, ui).ok)
	testing.expect(t, run_command(Set_Confirm_Policy{caller = .Control, class = .Library_Write, mode = .Ask}, ui).ok)
	cat_before, tpl_before = w8_read(cpath), w8_read(tpath)
	r_lib := run_command(Setup_Template_Save{id = id, name = "Team", harness = "claude", selections = []string{"sk:a=off", "sk:b=on"}, sync = true}, ctl)
	testing.expectf(t, !r_lib.ok && r_lib.error == "needs_confirmation", "Library_Write=Ask must gate save+sync: %s", r_lib.error)
	testing.expect_value(t, w8_read(tpath), tpl_before)
	testing.expect_value(t, w8_read(cpath), cat_before)
	for len(state.pending_confirmations) > 0 do pending_confirmation_remove(0)

	// Under Free: both Auto -> save+sync auto-runs.
	testing.expect(t, run_command(Set_Permission_Level{level = .Free}, ui).ok)
	r_free := w8_obj(t, run_command(Setup_Template_Save{id = id, name = "Team", harness = "claude", selections = []string{"sk:a=off", "sk:b=on"}, sync = true}, ctl))
	testing.expect(t, w8_num(r_free, "sync_change_id") > 0 && !w8_bool(w8_res(t, 42, "claude", "sk:a"), "on"))
}
