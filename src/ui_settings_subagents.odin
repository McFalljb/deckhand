package main

// Settings › Subagents: its state, selection, commands and clicks. The page itself (the shared
// master-detail, ui_settings_md.odin) is drawn in ui_settings_subagents_view.odin.
//   - Reuses atlas_page.res[.Subagents] and .Skills and atlas_op_start(.Subprof_*): no copy of the
//     profiles here.
//   - The list: Deckhand profiles, native agent files and (the Archived filter) archived profiles.
//   - The detail: a draft of the selected profile's frontmatter (all the keys core.Subagent_Profile_Set
//     takes), saved as a diff (sp_sub_build_patch); Delete… archives a custom profile
//     (subagent_profile_archive), Restore brings it back, Delete permanently… purges it.

import "base:runtime"
import "core:fmt"
import "core:path/filepath"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:time"
import "core"
import clay "../build/clay-odin"

Sp_Sub_Filter :: enum u8 {
	All,
	Builtin,
	Global,
	Project,
	Native,
	Archived,
}

SP_SUB_FILTER_LABELS := [Sp_Sub_Filter]string{
	.All      = "All",
	.Builtin  = "Built-in",
	.Global   = "Global",
	.Project  = "Project",
	.Native   = "Native",
	.Archived = "Archived",
}

Sp_Sub_View_Mode :: enum u8 {
	Form,
	Raw,
	Preview,
}

SP_SUB_VIEW_LABELS := [Sp_Sub_View_Mode]string{
	.Form    = "Form",
	.Raw     = "Profile file",
	.Preview = "Harness preview",
}

SP_SUB_PORTABLE_TOOLS := [5]string{"read", "search", "edit", "execute", "web"}
SP_SUB_HARNESS_LABELS := [ATLAS_HARNESS_COUNT]string{"pi", "Claude", "Codex", "Agy", "Copilot"}

// A row of the list: a Deckhand profile, a native agent file, or an archived profile.
Sp_Sub_Item_Kind :: enum u8 {
	Profile,
	Native,
	Archived,
}

Sp_Sub_Item :: struct {
	kind: Sp_Sub_Item_Kind,
	idx:  int, // into profiles, custom_files or archived
}

Sp_Sub_Draft :: struct {
	key:               string, // heap; matches atlas_subprof_key(p)
	role:              string, // heap
	scope:             string, // heap
	project_cwd:       string, // heap
	expected_hash:     string, // heap
	desc_field:        Text_Field,
	mode:              string, // heap ("writer" | "read-only")
	model:             string, // heap
	thinking:          string, // heap
	fallback_models:   [dynamic]string, // heap items
	cross_provider:    bool,
	tools:             [dynamic]string, // heap items
	tool_custom_field: Text_Field,
	exclude_field:     Text_Field,
	skills:            [dynamic]string, // heap items
	mcp_servers:       [dynamic]string, // heap items
	mcp_custom_field:  Text_Field,
	harnesses:         [dynamic]string, // heap items (empty = all)
	projects:          [dynamic]string, // heap items (empty = all)
	async:             bool,
	timeout_field:     Text_Field,
	dirty:             bool,
}

Sp_Sub_State :: struct {
	search_field:             Text_Field,
	filter:                   Sp_Sub_Filter,
	view_mode:                Sp_Sub_View_Mode,
	preview_harness:          int, // 0..4 into ATLAS_HARNESS_KEYS
	sel_is_native:            bool,
	sel_is_archived:          bool,
	sel_key:                  string, // heap; profile key (archived too) or native path
	draft:                    Sp_Sub_Draft,
	// Unsaved changes, another row picked: the header asks first ("discard")
	pending_switch_active:    bool,
	pending_switch_kind:      Sp_Sub_Item_Kind,
	pending_switch_idx:       int,
	// Inline drawers (Settings-local text fields routed via settings_page_field)
	new_open:                 bool,
	new_tpl_idx:              int,
	new_scope_proj:           bool,
	new_slug_field:           Text_Field,
	new_err:                  string, // heap
	clone_open:               bool,
	clone_field:              Text_Field,
	adopt_all_open:           bool,
	adopt_all_arch:           bool,
	adopt_nat_arch:           bool, // the native file's Adopt… confirmation: archive the native copy
}

sp_sub: Sp_Sub_State

@(private = "file")
sp_sub_free_str_list :: proc(list: ^[dynamic]string) {
	heap := runtime.heap_allocator()
	for s in list do delete(s, heap)
	clear(list)
}

@(private = "file")
sp_sub_set_str_list :: proc(dst: ^[dynamic]string, src: []string) {
	heap := runtime.heap_allocator()
	if dst.allocator.procedure == nil do dst.allocator = heap
	sp_sub_free_str_list(dst)
	for s in src do if s != "" do append(dst, strings.clone(s, heap))
}

@(private = "file")
sp_sub_hash_of :: proc(p: core.Atlas_Wire_Subagent_Profile) -> string {
	return p.exists ? p.hash : core.SUBAGENT_PROFILE_HASH_ABSENT
}

@(private = "file")
sp_sub_load_draft :: proc(p: core.Atlas_Wire_Subagent_Profile) {
	pk := atlas_subprof_key(p, context.temp_allocator)
	sp_sections_set_str(&sp_sub.draft.key, pk)
	sp_sections_set_str(&sp_sub.draft.role, p.role)
	sp_sections_set_str(&sp_sub.draft.scope, p.scope_kind)
	sp_sections_set_str(&sp_sub.draft.project_cwd, p.project_path)
	sp_sections_set_str(&sp_sub.draft.expected_hash, sp_sub_hash_of(p))
	tf_set(&sp_sub.draft.desc_field, p.description)
	sp_sections_set_str(&sp_sub.draft.mode, p.read_only ? "read-only" : "writer")
	sp_sections_set_str(&sp_sub.draft.model, p.model)
	sp_sections_set_str(&sp_sub.draft.thinking, p.thinking)
	sp_sub_set_str_list(&sp_sub.draft.fallback_models, p.fallback_models)
	sp_sub.draft.cross_provider = p.cross_provider
	sp_sub_set_str_list(&sp_sub.draft.tools, p.tools)
	tf_set(&sp_sub.draft.tool_custom_field, "")
	tf_set(&sp_sub.draft.exclude_field, atlas_join_csv(p.exclude_tools))
	sp_sub_set_str_list(&sp_sub.draft.skills, p.skills)
	sp_sub_set_str_list(&sp_sub.draft.mcp_servers, p.mcp_servers)
	tf_set(&sp_sub.draft.mcp_custom_field, "")
	sp_sub_set_str_list(&sp_sub.draft.harnesses, p.harnesses)
	sp_sub_set_str_list(&sp_sub.draft.projects, p.projects)
	sp_sub.draft.async = p.async
	tf_set(&sp_sub.draft.timeout_field, p.timeout_ms > 0 ? fmt.tprintf("%d", p.timeout_ms) : "")
	sp_sub.draft.dirty = false
	sp_sub.pending_switch_active = false
}

sp_sub_draft_dirty :: proc() -> bool {
	if o := sp_sub_find_loaded_profile(sp_sub.draft.key); o != nil && sp_sub_hash_of(o^) == sp_sub.draft.expected_hash {
		_, changed, err := sp_sub_build_patch(o)
		sp_sub.draft.dirty = changed || err != ""
	}
	return sp_sub.draft.dirty
}

sp_sub_select_profile_idx :: proc(idx: int, force := false) {sp_sub_select(.Profile, idx, force)}

sp_sub_select_native_idx :: proc(idx: int, force := false) {sp_sub_select(.Native, idx, force)}

sp_sub_sel_kind :: proc() -> Sp_Sub_Item_Kind {
	return sp_sub.sel_is_archived ? .Archived : (sp_sub.sel_is_native ? .Native : .Profile)
}

// The item's key: a profile's (atlas_subprof_key), archived ones too, or a native file's path.
sp_sub_item_key :: proc(it: Sp_Sub_Item) -> string {
	sp := &atlas_page.subagent_profiles
	switch it.kind {
	case .Profile:
		return atlas_subprof_key(sp.profiles[it.idx], context.temp_allocator)
	case .Native:
		return sp.custom_files[it.idx].path
	case .Archived:
		return atlas_subprof_key(sp.archived[it.idx], context.temp_allocator)
	}
	return ""
}

@(private = "file")
sp_sub_item_count :: proc(kind: Sp_Sub_Item_Kind) -> int {
	sp := &atlas_page.subagent_profiles
	switch kind {
	case .Profile:
		return len(sp.profiles)
	case .Native:
		return len(sp.custom_files)
	case .Archived:
		return len(sp.archived)
	}
	return 0
}

// Selects a row. With unsaved changes to the selected profile the header asks first ("discard"),
// unless force.
sp_sub_select :: proc(kind: Sp_Sub_Item_Kind, idx: int, force := false) {
	if idx < 0 || idx >= sp_sub_item_count(kind) do return
	key := sp_sub_item_key({kind, idx})
	if !force && sp_sub_sel_kind() == kind && sp_sub.sel_key == key do return
	if !force && sp_sub_sel_kind() == .Profile && sp_sub_draft_dirty() {
		sp_sub.pending_switch_active = true
		sp_sub.pending_switch_kind = kind
		sp_sub.pending_switch_idx = idx
		sp_md_confirm_open("discard", carry = true) // sp_sub_pick may have closed a drawer: the detail's item changes
		app.redraw = true
		return
	}
	sp_clear_active_field()
	if sp_sub.pending_switch_active do sp_md_confirm_close()
	sp_sub.pending_switch_active = false
	if kind != .Archived && sp_sub.filter == .Archived do sp_sub.filter = .All // a search hit: in the list again
	sp_sub.sel_is_native, sp_sub.sel_is_archived = kind == .Native, kind == .Archived
	sp_sections_set_str(&sp_sub.sel_key, key)
	sp_sub.clone_open = false
	if kind == .Profile {
		sp_sub_load_draft(atlas_page.subagent_profiles.profiles[idx])
	} else {
		sp_sections_set_str(&sp_sub.draft.key, "")
		sp_sub.draft.dirty = false
	}
}

// A row the user picked (a click, ↑/↓, a search result): + New subagent and Adopt all… close first
// (else the detail keeps showing them); unsaved changes ask in the detail, which a narrow window
// then shows.
sp_sub_pick :: proc(kind: Sp_Sub_Item_Kind, idx: int) {
	if sp_sub.new_open && !atlas_op_in_flight(.Subprof_Create) do sp_sub.new_open = false
	if sp_sub.adopt_all_open && !atlas_op_in_flight(.Subprof_Adopt_All) do sp_sub.adopt_all_open = false
	sp_sub_select(kind, idx)
	if sp_sub.pending_switch_active do sp_md_show_detail()
	else do sp_md_selected()
}

// The rows the list shows, in order: the filter's, the scope chip's and the search's.
sp_sub_visible_items :: proc() -> []Sp_Sub_Item {
	sp := &atlas_page.subagent_profiles
	q := strings.trim_space(tf_text(&sp_sub.search_field))
	out := make([dynamic]Sp_Sub_Item, 0, len(sp.profiles) + len(sp.custom_files), context.temp_allocator)
	if sp_sub.filter == .Archived {
		for p, i in sp.archived {
			if !atlas_subprof_matches_scope(p) do continue
			if q != "" && !atlas_search_matches(q, p.role, p.slug, p.title, p.description, p.model) do continue
			append(&out, Sp_Sub_Item{.Archived, i})
		}
		return out[:]
	}
	if sp_sub.filter != .Native {
		for p, i in sp.profiles {
			#partial switch sp_sub.filter {
			case .Builtin:
				if !p.is_builtin do continue
			case .Global:
				if p.scope_kind == "project" do continue
			case .Project:
				if p.scope_kind != "project" do continue
			}
			if !atlas_subprof_matches_scope(p) do continue
			if q != "" && !atlas_search_matches(q, p.role, p.slug, p.title, p.description, p.model) do continue
			append(&out, Sp_Sub_Item{.Profile, i})
		}
	}
	if sp_sub.filter == .All || sp_sub.filter == .Native {
		for cf, i in sp.custom_files {
			if !atlas_subprof_custom_matches_scope(cf) do continue
			if q != "" && !atlas_search_matches(q, cf.name, cf.harness, cf.path, cf.account) do continue
			append(&out, Sp_Sub_Item{.Native, i})
		}
	}
	return out[:]
}

// The selected row's place in `items` (-1: not there).
sp_sub_visible_pos :: proc(items: []Sp_Sub_Item) -> int {
	kind := sp_sub_sel_kind()
	for it, i in items do if it.kind == kind && sp_sub_item_key(it) == sp_sub.sel_key do return i
	return -1
}

// ↑/↓ in the list (Sp_Md_Keys.step).
sp_sub_step :: proc(d: int) {
	items := sp_sub_visible_items()
	if len(items) == 0 do return
	cur := sp_sub_visible_pos(items)
	next := cur < 0 ? 0 : clamp(cur + d, 0, len(items) - 1)
	sp_sub_pick(items[next].kind, items[next].idx)
}

// Esc, after the header's confirmation (Sp_Md_Keys.escape): Clone, then New, then Adopt all.
sp_sub_escape :: proc() -> bool {
	if sp_sub.clone_open {
		sp_sub.clone_open = false
	} else if sp_sub.new_open {
		sp_sub.new_open = false
	} else if sp_sub.adopt_all_open {
		sp_sub.adopt_all_open = false
	} else {
		return false
	}
	sp_clear_active_field()
	app.redraw = true
	return true
}

// The selected archived profile's index (-1: none, or not archived).
sp_sub_archived_idx :: proc() -> int {
	if !sp_sub.sel_is_archived do return -1
	for p, i in atlas_page.subagent_profiles.archived do if atlas_subprof_key(p, context.temp_allocator) == sp_sub.sel_key do return i
	return -1
}

// An archived profile's key for its in-flight guard (its active twin has the plain key).
sp_sub_archived_key :: proc(p: core.Atlas_Wire_Subagent_Profile) -> string {
	return fmt.tprintf("archived:%s", atlas_subprof_key(p, context.temp_allocator))
}

// A profile's command runs: Save, Reset, Delete.
sp_sub_busy :: proc(pk: string) -> bool {
	return atlas_subprof_mutating(pk) || atlas_op_in_flight(.Subprof_Archive, pk)
}

// An archived profile's command runs: Restore, Delete permanently.
sp_sub_archived_busy :: proc(akey: string) -> bool {
	return atlas_op_in_flight(.Subprof_Unarchive, akey) || atlas_op_in_flight(.Subprof_Purge, akey)
}

// "Mar 4" (this year) or "Mar 4, 2025".
sp_sub_date :: proc(ts: i64) -> string {
	if ts <= 0 do return ""
	y, mon, d := time.date(time.unix(ts, 0))
	@(static, rodata) names := [12]string{"Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"}
	now_y, _, _ := time.date(time.now())
	if y != now_y do return fmt.tprintf("%s %d, %d", names[int(mon) - 1], d, y)
	return fmt.tprintf("%s %d", names[int(mon) - 1], d)
}

@(private = "file")
sp_str_slices_equal :: proc(a, b: []string) -> bool {
	if len(a) != len(b) do return false
	for s, i in a do if s != b[i] do return false
	return true
}

@(private = "file")
sp_sub_find_loaded_profile :: proc(key: string) -> ^core.Atlas_Wire_Subagent_Profile {
	for &p in atlas_page.subagent_profiles.profiles {
		if atlas_subprof_key(p, context.temp_allocator) == key do return &p
	}
	return nil
}

// Called from atlas_op_apply on .Subprof_Patch success (only after core reply confirms r.ok && !r.pending).
sp_sub_patch_done :: proc(kind: Atlas_Op_Kind, r: core.Result, key, arg1, arg2: string, uval: u64, bval: bool) -> bool {
	_ = kind; _ = arg2; _ = uval; _ = bval
	if sp_sub.draft.key == key && r.data != "" {
		new_hash := core.json_path(r.data, "hash")
		if new_hash != "" && !strings.has_prefix(new_hash, "<") {
			sp_sections_set_str(&sp_sub.draft.expected_hash, new_hash)
		}
	}
	if arg1 != "" {
		toast_show(fmt.tprintf("Saved subagent %s", arg1))
		return true
	}
	return false
}

sp_sub_ensure_selection :: proc() -> (prof_idx: int, nat_idx: int) {
	profs := atlas_page.subagent_profiles.profiles
	nats := atlas_page.subagent_profiles.custom_files
	if sp_sub.sel_is_archived {
		if sp_sub_archived_idx() >= 0 do return -1, -1 // sp_sub_archived_idx
		sp_sub.sel_is_archived = false // restored or deleted: its active twin when there is one
		if sp_sub.filter == .Archived && len(atlas_page.subagent_profiles.archived) > 0 {
			sp_sub_select(.Archived, 0, force = true)
			return -1, -1
		}
	}
	if sp_sub.sel_is_native {
		for cf, i in nats do if cf.path == sp_sub.sel_key do return -1, i
		sp_sub.sel_is_native = false
	}
	for p, i in profs {
		pk := atlas_subprof_key(p, context.temp_allocator)
		if pk == sp_sub.sel_key {
			if sp_sub.draft.key != pk || (!sp_sub_draft_dirty() && sp_sub_hash_of(p) != sp_sub.draft.expected_hash) {
				sp_sub_load_draft(p)
			}
			return i, -1
		}
	}
	// gone (deleted, archived): the list's first row, within its filter
	if items := sp_sub_visible_items(); len(items) > 0 {
		it := items[0]
		sp_sub_select(it.kind, it.idx, force = true)
		#partial switch it.kind {
		case .Profile: return it.idx, -1
		case .Native:  return -1, it.idx
		}
	}
	return -1, -1
}

// Builds a diff-only core.Subagent_Profile_Set comparing the current draft against orig.
// Never populates untouched empty slices (e.g. mcp_servers = []).
sp_sub_build_patch :: proc(orig: ^core.Atlas_Wire_Subagent_Profile) -> (cmd: core.Subagent_Profile_Set, changed: bool, err: string) {
	excl := make([dynamic]string, 0, 4, context.temp_allocator)
	for part in strings.split(tf_text(&sp_sub.draft.exclude_field), ",", context.temp_allocator) {
		t := strings.trim_space(part)
		if t != "" do append(&excl, t)
	}
	tout_raw := strings.trim_space(tf_text(&sp_sub.draft.timeout_field))
	tout: u64 = 0
	if tout_raw != "" {
		parsed, ok := strconv.parse_u64(tout_raw)
		if !ok {
			return cmd, false, "The timeout must be a whole number of milliseconds"
		}
		tout = parsed
	}
	desc := strings.trim_space(tf_text(&sp_sub.draft.desc_field))
	cmd = core.Subagent_Profile_Set{
		role          = sp_sub.draft.role,
		scope         = sp_sub.draft.scope,
		project_cwd   = sp_sub.draft.project_cwd,
		expected_hash = sp_sub.draft.expected_hash,
	}
	if orig == nil || desc != strings.trim_space(orig.description) {
		cmd.description = desc
		changed = true
	}
	if orig == nil || sp_sub.draft.mode != (orig.read_only ? "read-only" : "writer") {
		cmd.mode = sp_sub.draft.mode
		changed = true
	}
	if orig == nil || sp_sub.draft.model != orig.model {
		cmd.model = sp_sub.draft.model
		changed = true
	}
	if orig == nil || sp_sub.draft.thinking != orig.thinking {
		cmd.thinking = sp_sub.draft.thinking
		changed = true
	}
	if orig == nil || !sp_str_slices_equal(sp_sub.draft.fallback_models[:], orig.fallback_models) {
		cmd.fallback_models = sp_sub.draft.fallback_models[:]
		changed = true
	}
	if orig == nil || sp_sub.draft.cross_provider != orig.cross_provider {
		cmd.cross_provider = sp_sub.draft.cross_provider
		changed = true
	}
	if orig == nil || !sp_str_slices_equal(sp_sub.draft.tools[:], orig.tools) {
		cmd.tools = sp_sub.draft.tools[:]
		changed = true
	}
	if orig == nil || !sp_str_slices_equal(excl[:], orig.exclude_tools) {
		cmd.exclude_tools = excl[:]
		changed = true
	}
	if orig == nil || !sp_str_slices_equal(sp_sub.draft.skills[:], orig.skills) {
		cmd.skills = sp_sub.draft.skills[:]
		changed = true
	}
	if orig == nil || !sp_str_slices_equal(sp_sub.draft.mcp_servers[:], orig.mcp_servers) {
		cmd.mcp_servers = sp_sub.draft.mcp_servers[:]
		changed = true
	}
	if orig == nil || !sp_str_slices_equal(sp_sub.draft.harnesses[:], orig.harnesses) {
		cmd.harnesses = sp_sub.draft.harnesses[:]
		changed = true
	}
	if orig == nil || !sp_str_slices_equal(sp_sub.draft.projects[:], orig.projects) {
		cmd.projects = sp_sub.draft.projects[:]
		changed = true
	}
	if orig == nil || sp_sub.draft.async != orig.async {
		cmd.async = sp_sub.draft.async
		changed = true
	}
	if orig == nil || int(tout) != orig.timeout_ms {
		cmd.timeout_ms = tout
		changed = true
	}
	return cmd, changed, ""
}

// Saves ONLY changed frontmatter fields from the current draft via core.Subagent_Profile_Set.
// Waits for core reply in sp_sub_patch_done before updating expected_hash or showing the Saved toast.
sp_sub_save_draft :: proc() -> bool {
	if sp_sub.draft.role == "" do return false
	pk := sp_sub.draft.key
	if atlas_subprof_mutating(pk) {
		toast_show("This profile is still being saved", err = true)
		return false
	}
	cmd, changed, err := sp_sub_build_patch(sp_sub_find_loaded_profile(pk))
	if err != "" {
		toast_show(err, err = true)
		return false
	}
	if !changed {
		toast_show("No changes to save")
		app.redraw = true
		return false
	}
	return atlas_op_start(.Subprof_Patch, cmd, key = pk, arg1 = sp_sub.draft.role)
}

// ---- Pickers for Subagent Form ----

@(private = "file")
sp_sub_open_model_picker :: proc(anchor: [4]f32) {
	core.pi_models_refresh()
	cur := sp_sub.draft.model
	is_inh := cur == "" || cur == "inherit"
	top := [1]Picker_Option{{id = "", label = "Inherit (the parent's model)", checked = is_inh}}
	opts := picker_build_pi_model_options(top = top[:], cur_model = is_inh ? "" : cur, cur_in_top = is_inh)
	on_pick :: proc(val: string, _: bool, _: [2]f32, _: rawptr) {
		sp_sections_set_str(&sp_sub.draft.model, val)
		app.redraw = true
	}
	picker_open_with({
		mode         = .Single,
		kind         = .Subprof_Model,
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

@(private = "file")
sp_sub_open_thinking_picker :: proc(anchor: [4]f32) {
	opts := make([dynamic]Picker_Option, 0, 8, context.temp_allocator)
	append(&opts, Picker_Option{id = "", label = "Default", checked = sp_sub.draft.thinking == ""})
	for lvl in ([7]string{"off", "minimal", "low", "medium", "high", "xhigh", "max"}) {
		append(&opts, Picker_Option{id = lvl, label = lvl, checked = sp_sub.draft.thinking == lvl})
	}
	on_pick :: proc(val: string, _: bool, _: [2]f32, _: rawptr) {
		sp_sections_set_str(&sp_sub.draft.thinking, val)
		app.redraw = true
	}
	picker_open_with({
		mode       = .Single,
		kind       = .Subprof_Thinking,
		cb         = {on_pick = on_pick},
		anchor     = anchor,
		searchable = false,
		min_w      = 180,
		max_w      = 260,
	}, opts[:])
}

@(private = "file")
sp_sub_open_fallback_picker :: proc(anchor: [4]f32) {
	core.pi_models_refresh()
	opts := picker_build_pi_model_options(top = nil, cur_model = "", cur_in_top = false)
	on_pick :: proc(val: string, _: bool, _: [2]f32, _: rawptr) {
		if val == "" do return
		if !atlas_subprof_has_str(sp_sub.draft.fallback_models[:], val) {
			if sp_sub.draft.fallback_models.allocator.procedure == nil do sp_sub.draft.fallback_models.allocator = runtime.heap_allocator()
			append(&sp_sub.draft.fallback_models, strings.clone(val, runtime.heap_allocator()))
			app.redraw = true
		}
	}
	picker_open_with({
		mode         = .Single,
		kind         = .Custom,
		cb           = {on_pick = on_pick},
		anchor       = anchor,
		searchable   = true,
		allow_custom = true,
		placeholder  = "Add a fallback model (provider/id)…",
		empty_text   = "No matching models",
		min_w        = 300,
		max_w        = 460,
	}, opts)
}

@(private = "file")
sp_sub_open_skills_picker :: proc(anchor: [4]f32) {
	th := theme()
	opts := make([dynamic]Picker_Option, 0, len(atlas_page.skills) + len(sp_sub.draft.skills), context.temp_allocator)
	seen := make(map[string]bool, len(atlas_page.skills) + len(sp_sub.draft.skills), context.temp_allocator)
	for sk in atlas_page.skills {
		seen[sk.name] = true
		bcol := sk.status == "active" ? th.done : (sk.status == "draft" ? th.waiting : th.text_muted)
		append(&opts, Picker_Option{
			id           = sk.name,
			label        = sk.name,
			detail       = sk.description,
			badge        = sk.status,
			badge_col    = bcol,
			search_extra = fmt.tprintf("%s %s", sk.name, sk.description),
			checked      = atlas_subprof_has_str(sp_sub.draft.skills[:], sk.name),
		})
	}
	for es in sp_sub.draft.skills {
		if seen[es] do continue
		seen[es] = true
		append(&opts, Picker_Option{id = es, label = es, badge = "attached", checked = true})
	}
	on_apply :: proc(ids: []string, _: rawptr) {
		sp_sub_set_str_list(&sp_sub.draft.skills, ids)
		app.redraw = true
	}
	picker_open_with({
		mode        = .Multi,
		kind        = .Subprof_Skills,
		cb          = {on_apply = on_apply},
		anchor      = anchor,
		searchable  = true,
		placeholder = "Search Deckhand skills…",
		empty_text  = "No Deckhand skills found",
		apply_label = "Apply",
		min_w       = 300,
		max_w       = 440,
	}, opts[:])
}

@(private = "file")
sp_sub_open_mcp_picker :: proc(anchor: [4]f32) {
	rows := sp_rows_now()
	opts := make([dynamic]Picker_Option, 0, 16, context.temp_allocator)
	seen := make(map[string]bool, 16, context.temp_allocator)
	// Discovered MCP servers from Claude MCP settings rows
	for r in rows {
		if !strings.has_prefix(r.path, core.CLAUDE_MCP_ROW) do continue
		name := strings.trim_space(r.label)
		if name == "" || seen[name] do continue
		seen[name] = true
		append(&opts, Picker_Option{
			id      = name,
			label   = name,
			detail  = r.detail,
			badge   = "discovered",
			checked = atlas_subprof_has_str(sp_sub.draft.mcp_servers[:], name),
		})
	}
	for existing in sp_sub.draft.mcp_servers {
		if seen[existing] do continue
		seen[existing] = true
		append(&opts, Picker_Option{id = existing, label = existing, badge = "configured", checked = true})
	}
	on_apply :: proc(ids: []string, _: rawptr) {
		sp_sub_set_str_list(&sp_sub.draft.mcp_servers, ids)
		app.redraw = true
	}
	picker_open_with({
		mode        = .Multi,
		kind        = .Custom,
		cb          = {on_apply = on_apply},
		anchor      = anchor,
		searchable  = true,
		placeholder = "Search MCP servers…",
		empty_text  = "No MCP servers found: add one by name below",
		apply_label = "Apply",
		min_w       = 280,
		max_w       = 420,
	}, opts[:])
}

// ---- Subagents Enter & Click handlers ----

sp_sub_enter :: proc() -> bool {
	if sp_sub.new_open && spage.active_field == &sp_sub.new_slug_field {
		sp_sub_submit_new()
		return true
	}
	if sp_sub.clone_open && spage.active_field == &sp_sub.clone_field {
		if prof_idx, _ := sp_sub_ensure_selection(); prof_idx >= 0 do sp_sub_submit_clone(prof_idx)
		return true
	}
	if spage.active_field == &sp_sub.draft.tool_custom_field {
		sp_sub_add_custom_tool()
		return true
	}
	if spage.active_field == &sp_sub.draft.mcp_custom_field {
		sp_sub_add_custom_mcp()
		return true
	}
	if spage.active_field == &sp_sub.draft.desc_field ||
	   spage.active_field == &sp_sub.draft.exclude_field ||
	   spage.active_field == &sp_sub.draft.timeout_field {
		sp_sub_save_draft()
		return true
	}
	return false
}

@(private = "file")
sp_sub_add_custom_tool :: proc() {
	t := strings.trim_space(tf_text(&sp_sub.draft.tool_custom_field))
	if t == "" do return
	if !atlas_subprof_has_str(sp_sub.draft.tools[:], t) {
		if sp_sub.draft.tools.allocator.procedure == nil do sp_sub.draft.tools.allocator = runtime.heap_allocator()
		append(&sp_sub.draft.tools, strings.clone(t, runtime.heap_allocator()))
	}
	tf_set(&sp_sub.draft.tool_custom_field, "")
}

@(private = "file")
sp_sub_add_custom_mcp :: proc() {
	t := strings.trim_space(tf_text(&sp_sub.draft.mcp_custom_field))
	if t == "" do return
	if !atlas_subprof_has_str(sp_sub.draft.mcp_servers[:], t) {
		if sp_sub.draft.mcp_servers.allocator.procedure == nil do sp_sub.draft.mcp_servers.allocator = runtime.heap_allocator()
		append(&sp_sub.draft.mcp_servers, strings.clone(t, runtime.heap_allocator()))
	}
	tf_set(&sp_sub.draft.mcp_custom_field, "")
}

@(private = "file")
sp_sub_submit_new :: proc() {
	if atlas_op_in_flight(.Subprof_Create) do return
	sp_sections_set_str(&sp_sub.new_err, "")
	slug := strings.to_lower(strings.trim_space(tf_text(&sp_sub.new_slug_field)), context.temp_allocator)
	if slug == "" {
		sp_sections_set_str(&sp_sub.new_err, "Enter a slug, such as security-auditor.")
		return
	}
	tpl_id := "blank"
	if sp_sub.new_tpl_idx >= 0 && sp_sub.new_tpl_idx < len(atlas_page.subagent_profiles.templates) {
		tpl_id = atlas_page.subagent_profiles.templates[sp_sub.new_tpl_idx].id
	}
	scope_s := "global"
	proj_cwd := ""
	if sp_sub.new_scope_proj {
		focused := atlas_focused_project_root(context.temp_allocator)
		if focused == "" {
			sp_sections_set_str(&sp_sub.new_err, "Open a session of a project first, or choose All projects.")
			return
		}
		scope_s = "project"
		proj_cwd = focused
	}
	if atlas_op_start(.Subprof_Create, core.Subagent_Profile_Create{slug = slug, template = tpl_id, scope = scope_s, project_cwd = proj_cwd}, key = slug) {
		sp_sub.new_open = false
		tf_set(&sp_sub.new_slug_field, "")
		sp_clear_active_field()
	}
}

@(private = "file")
sp_sub_submit_clone :: proc(prof_idx: int) {
	if prof_idx < 0 || prof_idx >= len(atlas_page.subagent_profiles.profiles) || atlas_op_in_flight(.Subprof_Clone) do return
	p := atlas_page.subagent_profiles.profiles[prof_idx]
	target := strings.to_lower(strings.trim_space(tf_text(&sp_sub.clone_field)), context.temp_allocator)
	if target == "" {
		toast_show("Enter a slug for the copy", err = true)
		return
	}
	if atlas_op_start(.Subprof_Clone, core.Subagent_Profile_Clone{
		source_role = p.role, target_slug = target, scope = p.scope_kind, project_cwd = p.project_path, source_scope = p.scope_kind, source_project_cwd = p.project_path,
	}, key = target) {
		sp_sub.clone_open = false
		tf_set(&sp_sub.clone_field, "")
		sp_clear_active_field()
	}
}

sp_sub_click :: proc(h: Hit_Spage_Ex) -> bool {
	heap := runtime.heap_allocator()
	#partial switch h.kind {
	case .Sub_Search_Box:
		sp_focus_field(&sp_sub.search_field, clay.ID("sp_sub_search_text"), clay.ID("sp_sub_search_box"))
	case .Sub_Filter:
		sp_sub.filter = Sp_Sub_Filter(clamp(h.idx, 0, len(Sp_Sub_Filter) - 1))
		// the detail follows the list unless it holds unsaved changes
		items := sp_sub_visible_items()
		if len(items) > 0 && sp_sub_visible_pos(items) < 0 && !sp_sub_draft_dirty() do sp_sub_select(items[0].kind, items[0].idx)
	case .Sub_Select_Profile, .Sub_Select_Native, .Sub_Select_Archived:
		kind: Sp_Sub_Item_Kind = h.kind == .Sub_Select_Profile ? .Profile : (h.kind == .Sub_Select_Native ? .Native : .Archived)
		sp_sub_pick(kind, h.idx)
	case .Sub_Discard_Confirm:
		if sp_sub.pending_switch_active {
			kind, tidx := sp_sub.pending_switch_kind, sp_sub.pending_switch_idx
			sp_sub.pending_switch_active = false
			sp_md_confirm_close()
			sp_sub_select(kind, tidx, force = true)
		}
	case .Sub_Discard_Cancel:
		sp_sub.pending_switch_active = false
		sp_md_confirm_close()
	case .Sub_View_Mode:
		sp_clear_active_field()
		sp_sub.view_mode = Sp_Sub_View_Mode(clamp(h.idx, 0, len(Sp_Sub_View_Mode) - 1))
	case .Sub_Preview_Harness:
		sp_sub.preview_harness = clamp(h.idx, 0, ATLAS_HARNESS_COUNT - 1)
	case .Sub_Field_Desc:
		sp_focus_field(&sp_sub.draft.desc_field, clay.ID("sp_sub_desc_text"), clay.ID("sp_sub_desc_box"))
	case .Sub_Mode_Toggle:
		sp_sections_set_str(&sp_sub.draft.mode, h.idx == 1 ? "read-only" : "writer")
	case .Sub_Model_Pick:
		sp_sub_open_model_picker(anchor_of(clay.ID("sp_sub_model_btn"), app.pointer))
	case .Sub_Thinking_Pick:
		sp_sub_open_thinking_picker(anchor_of(clay.ID("sp_sub_think_btn"), app.pointer))
	case .Sub_Fallback_Add:
		sp_sub_open_fallback_picker(anchor_of(clay.ID("sp_sub_fb_add"), app.pointer))
	case .Sub_Fallback_Remove:
		if h.idx >= 0 && h.idx < len(sp_sub.draft.fallback_models) {
			delete(sp_sub.draft.fallback_models[h.idx], heap)
			ordered_remove(&sp_sub.draft.fallback_models, h.idx)
		}
	case .Sub_Fallback_Move:
		j := h.idx + h.idx2
		if h.idx >= 0 && h.idx < len(sp_sub.draft.fallback_models) && j >= 0 && j < len(sp_sub.draft.fallback_models) {
			sp_sub.draft.fallback_models[h.idx], sp_sub.draft.fallback_models[j] = sp_sub.draft.fallback_models[j], sp_sub.draft.fallback_models[h.idx]
		}
	case .Sub_Cross_Provider_Toggle:
		sp_sub.draft.cross_provider = !sp_sub.draft.cross_provider
	case .Sub_Tool_Toggle:
		if h.idx < len(SP_SUB_PORTABLE_TOOLS) {
			tok := SP_SUB_PORTABLE_TOOLS[h.idx]
			found := -1
			for t, ti in sp_sub.draft.tools do if t == tok { found = ti; break }
			if found >= 0 {
				delete(sp_sub.draft.tools[found], heap)
				ordered_remove(&sp_sub.draft.tools, found)
			} else {
				if sp_sub.draft.tools.allocator.procedure == nil do sp_sub.draft.tools.allocator = heap
				append(&sp_sub.draft.tools, strings.clone(tok, heap))
			}
		} else {
			cidx := h.idx - len(SP_SUB_PORTABLE_TOOLS)
			seen := 0
			for t, ti in sp_sub.draft.tools {
				if !slice.contains(SP_SUB_PORTABLE_TOOLS[:], t) {
					if seen == cidx {
						delete(sp_sub.draft.tools[ti], heap)
						ordered_remove(&sp_sub.draft.tools, ti)
						break
					}
					seen += 1
				}
			}
		}
	case .Sub_Tool_Custom_Box:
		sp_focus_field(&sp_sub.draft.tool_custom_field, clay.ID("sp_sub_tool_ctext"), clay.ID("sp_sub_tool_cbox"))
	case .Sub_Tool_Custom_Add:
		sp_sub_add_custom_tool()
	case .Sub_Exclude_Tools_Box:
		sp_focus_field(&sp_sub.draft.exclude_field, clay.ID("sp_sub_excl_text"), clay.ID("sp_sub_excl_box"))
	case .Sub_Skills_Pick:
		sp_sub_open_skills_picker(anchor_of(clay.ID("sp_sub_skills_btn"), app.pointer))
	case .Sub_Mcp_Pick:
		sp_sub_open_mcp_picker(anchor_of(clay.ID("sp_sub_mcp_btn"), app.pointer))
	case .Sub_Mcp_Custom_Box:
		sp_focus_field(&sp_sub.draft.mcp_custom_field, clay.ID("sp_sub_mcp_ctext"), clay.ID("sp_sub_mcp_cbox"))
	case .Sub_Mcp_Custom_Add:
		sp_sub_add_custom_mcp()
	case .Sub_Harness_Toggle:
		if h.idx < 0 {
			sp_sub_free_str_list(&sp_sub.draft.harnesses)
		} else if h.idx < ATLAS_HARNESS_COUNT {
			hk := ATLAS_HARNESS_KEYS[h.idx]
			found := -1
			for x, xi in sp_sub.draft.harnesses do if x == hk { found = xi; break }
			if found >= 0 {
				delete(sp_sub.draft.harnesses[found], heap)
				ordered_remove(&sp_sub.draft.harnesses, found)
			} else {
				if sp_sub.draft.harnesses.allocator.procedure == nil do sp_sub.draft.harnesses.allocator = heap
				append(&sp_sub.draft.harnesses, strings.clone(hk, heap))
			}
		}
	case .Sub_Projects_Pick:
		on_apply :: proc(ids: []string, _: rawptr) {
			sp_sub_set_str_list(&sp_sub.draft.projects, ids)
			app.redraw = true
		}
		sp_project_picker_open(anchor_of(clay.ID("sp_sub_proj_pick"), app.pointer), sp_sub.draft.projects[:], on_apply)
	case .Sub_Async_Toggle:
		sp_sub.draft.async = !sp_sub.draft.async
	case .Sub_Timeout_Box:
		sp_focus_field(&sp_sub.draft.timeout_field, clay.ID("sp_sub_tout_text"), clay.ID("sp_sub_tout_box"))
	case .Sub_Form_Save:
		_ = sp_sub_save_draft()
	case .Sub_Form_Revert:
		sp_clear_active_field()
		if prof_idx, _ := sp_sub_ensure_selection(); prof_idx >= 0 {
			sp_sub_load_draft(atlas_page.subagent_profiles.profiles[prof_idx])
		}
	case .Sub_Open_Editor:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			atlas_subprof_edit_role(p.role, p.path, fmt.tprintf("%s.md", p.role), p.exists)
		}
	case .Sub_New_Toggle:
		sp_sub.new_open = !sp_sub.new_open
		sp_sections_set_str(&sp_sub.new_err, "")
		if sp_sub.new_open {
			sp_sub.adopt_all_open = false
			sp_md_selected()
			tf_set(&sp_sub.new_slug_field, "")
			sp_focus_field(&sp_sub.new_slug_field, clay.ID("sp_sub_new_slug_text"), clay.ID("sp_sub_new_slug_box"))
		} else {
			sp_clear_active_field()
		}
	case .Sub_New_Template:
		sp_sub.new_tpl_idx = h.idx
	case .Sub_New_Scope:
		sp_sub.new_scope_proj = h.idx == 1
	case .Sub_New_Slug_Box:
		sp_focus_field(&sp_sub.new_slug_field, clay.ID("sp_sub_new_slug_text"), clay.ID("sp_sub_new_slug_box"))
	case .Sub_New_Confirm:
		sp_sub_submit_new()
	case .Sub_New_Cancel:
		sp_sub.new_open = false
		sp_clear_active_field()
	case .Sub_Clone_Toggle:
		sp_sub.clone_open = !sp_sub.clone_open
		if sp_sub.clone_open {
			tf_set(&sp_sub.clone_field, "")
			sp_focus_field(&sp_sub.clone_field, clay.ID("sp_sub_clone_text"), clay.ID("sp_sub_clone_box"))
		} else {
			sp_clear_active_field()
		}
	case .Sub_Clone_Box:
		sp_focus_field(&sp_sub.clone_field, clay.ID("sp_sub_clone_text"), clay.ID("sp_sub_clone_box"))
	case .Sub_Clone_Confirm:
		sp_sub_submit_clone(h.idx)
	case .Sub_Clone_Cancel:
		sp_sub.clone_open = false
		sp_clear_active_field()
	case .Sub_Reset_Start:
		// Delete… (a custom profile: to Archived) or Reset to default… (a customized built-in)
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			key := atlas_page.subagent_profiles.profiles[h.idx].is_builtin ? "reset" : "delete"
			if sp_md_confirm_shown(key) do sp_md_confirm_close()
			else do sp_md_confirm_open(key)
		}
	case .Sub_Reset_Confirm:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			pk := atlas_subprof_key(p, context.temp_allocator)
			if !sp_sub_busy(pk) {
				sp_clear_active_field()
				if p.is_builtin {
					_ = atlas_op_start(.Subprof_Reset, core.Subagent_Profile_Set{role = p.role, reset = true, expected_hash = p.hash}, key = pk)
				} else {
					_ = atlas_op_start(.Subprof_Archive, core.Subagent_Profile_Archive{role = p.role, scope = p.scope_kind, project_cwd = p.project_path, expected_hash = p.hash, archived = true}, key = pk, arg1 = p.slug)
				}
				sp_md_confirm_close()
			}
		}
	case .Sub_Restore, .Sub_Purge_Confirm:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.archived) {
			p := atlas_page.subagent_profiles.archived[h.idx]
			akey := sp_sub_archived_key(p)
			if !sp_sub_archived_busy(akey) {
				if h.kind == .Sub_Restore {
					_ = atlas_op_start(.Subprof_Unarchive, core.Subagent_Profile_Archive{role = p.role, scope = p.scope_kind, project_cwd = p.project_path, expected_hash = p.hash, archived = false}, key = akey, arg1 = p.slug)
				} else {
					_ = atlas_op_start(.Subprof_Purge, core.Subagent_Profile_Purge{role = p.role, scope = p.scope_kind, project_cwd = p.project_path}, key = akey, arg1 = p.slug)
				}
				sp_md_confirm_close()
			}
		}
	case .Sub_Purge_Start:
		if sp_md_confirm_shown("purge") do sp_md_confirm_close()
		else do sp_md_confirm_open("purge")
	case .Sub_Adopt_All_Start:
		sp_sub.adopt_all_open = !sp_sub.adopt_all_open
		sp_sub.adopt_all_arch = true
		if sp_sub.adopt_all_open {
			sp_sub.new_open = false
			sp_clear_active_field()
			sp_md_selected()
		}
	case .Sub_Adopt_All_Archive:
		sp_sub.adopt_all_arch = !sp_sub.adopt_all_arch
	case .Sub_Adopt_All_Confirm:
		if !atlas_op_in_flight(.Subprof_Adopt_All) {
			_ = atlas_op_start(.Subprof_Adopt_All, core.Subagents_Adopt_All{scope = "global", archive_native = sp_sub.adopt_all_arch})
			sp_sub.adopt_all_open = false
		}
	case .Sub_Adopt_All_Cancel:
		sp_sub.adopt_all_open = false
	case .Sub_Native_Open:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.custom_files) {
			cf := atlas_page.subagent_profiles.custom_files[h.idx]
			atlas_open_file_path(cf.path, filepath.base(cf.path))
		}
	case .Sub_Native_Adopt_Start:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.custom_files) {
			if sp_md_confirm_shown("adopt") {
				sp_md_confirm_close()
			} else {
				sp_md_confirm_open("adopt")
				sp_sub.adopt_nat_arch = atlas_page.subagent_profiles.custom_files[h.idx].can_archive
			}
		}
	case .Sub_Native_Adopt_Archive:
		sp_sub.adopt_nat_arch = !sp_sub.adopt_nat_arch
	case .Sub_Native_Adopt_Confirm:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.custom_files) {
			cf := atlas_page.subagent_profiles.custom_files[h.idx]
			if !atlas_op_in_flight(.Subprof_Adopt, cf.path) {
				target_scope := (cf.scope_kind == "project" && cf.project_path != "") ? "project" : "global"
				target_proj := target_scope == "project" ? cf.project_path : ""
				_ = atlas_op_start(.Subprof_Adopt, core.Subagent_Adopt{
					source_path    = cf.path,
					archive_native = cf.can_archive && sp_sub.adopt_nat_arch,
					scope          = target_scope,
					project_cwd    = target_proj,
				}, key = cf.path)
				sp_md_confirm_close()
			}
		}
	case .Sub_Native_Adopt_Cancel:
		sp_md_confirm_close()
	case:
		return false
	}
	return true
}

// The Settings › Subagents group of Atlas_Op_Kind (ui_atlas_ops.odin's atlas_op_spec delegates here).
// A refusal toasts once, with core's text (atlas_op_apply); success toasts after the reply.
sp_sub_op_spec :: proc(kind: Atlas_Op_Kind) -> Atlas_Op_Spec {
	#partial switch kind {
	case .Subprof_Archive:
		return {fail_msg = "Could not delete the subagent profile", invalidates = {.Subagents}, refresh_on_err = true, on_done = sp_sub_archive_done}
	case .Subprof_Unarchive:
		return {fail_msg = "Could not restore the subagent profile", invalidates = {.Subagents}, refresh_on_err = true, on_done = sp_sub_archive_done}
	case .Subprof_Purge:
		return {fail_msg = "Could not delete the subagent profile permanently", invalidates = {.Subagents}, refresh_on_err = true, on_done = sp_sub_archive_done}
	}
	return {}
}

@(private = "file")
sp_sub_archive_done :: proc(kind: Atlas_Op_Kind, _: core.Result, _, slug, _: string, _: u64, _: bool) -> bool {
	#partial switch kind {
	case .Subprof_Archive:
		toast_show(fmt.tprintf("Deleted %s. It's in Archived.", slug))
	case .Subprof_Unarchive:
		toast_show(fmt.tprintf("Restored %s", slug))
	case .Subprof_Purge:
		toast_show(fmt.tprintf("Deleted %s permanently", slug))
	}
	return true
}
