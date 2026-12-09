package main

// Settings -> Subagents Master-Detail page:
//   - Reuses atlas_page.res[.Subagents] & .Skills and atlas_op_start(.Subprof_*) — zero state duplication!
//   - Left pane: searchable/filterable list (All | Built-in | Global | Project | Native) with
//     status/shadow/lint badges, + New Subagent, and Adopt All… (2-step preview).
//   - Right pane: Form | Raw .md | Harness Preview 3-way toggle (responsive single-column fallback
//     when narrow), exposing ALL 15 YAML frontmatter keys supported by core.Subagent_Profile_Set,
//     live frontmatter diagnostics via core.subagent_lint_raw_frontmatter, and 5-harness export
//     preview via core.subagent_preview_harness_export.

import "base:runtime"
import "core:fmt"
import "core:path/filepath"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core"
import clay "../build/clay-odin"

Sp_Sub_Filter :: enum u8 {
	All,
	Builtin,
	Global,
	Project,
	Native,
}

SP_SUB_FILTER_LABELS := [Sp_Sub_Filter]string{
	.All     = "All",
	.Builtin = "Built-in",
	.Global  = "Global",
	.Project = "Project",
	.Native  = "Native",
}

Sp_Sub_View_Mode :: enum u8 {
	Form,
	Raw,
	Preview,
}

SP_SUB_VIEW_LABELS := [Sp_Sub_View_Mode]string{
	.Form    = "Form",
	.Raw     = "Raw .md",
	.Preview = "Harness Preview",
}

SP_SUB_PORTABLE_TOOLS := [5]string{"read", "search", "edit", "execute", "web"}
SP_SUB_HARNESS_LABELS := [ATLAS_HARNESS_COUNT]string{"pi", "Claude", "Codex", "Agy", "Copilot"}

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
	sel_key:                  string, // heap; profile key or native path
	draft:                    Sp_Sub_Draft,
	// Dirty-switch confirmation prompt
	pending_switch_active:    bool,
	pending_switch_is_native: bool,
	pending_switch_idx:       int,
	// Inline drawers (Settings-local text fields routed via settings_page_field)
	new_open:                 bool,
	new_tpl_idx:              int,
	new_scope_proj:           bool,
	new_slug_field:           Text_Field,
	new_err:                  string, // heap
	clone_open:               bool,
	clone_field:              Text_Field,
	reset_confirm:            bool,
	adopt_all_open:           bool,
	adopt_all_arch:           bool,
	adopt_nat_open:           bool,
	adopt_nat_arch:           bool,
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

sp_sub_select_profile_idx :: proc(idx: int, force := false) {
	if idx < 0 || idx >= len(atlas_page.subagent_profiles.profiles) do return
	p := atlas_page.subagent_profiles.profiles[idx]
	pk := atlas_subprof_key(p, context.temp_allocator)
	if !force && !sp_sub.sel_is_native && sp_sub.sel_key == pk do return
	if !force && !sp_sub.sel_is_native && sp_sub_draft_dirty() {
		sp_sub.pending_switch_active = true
		sp_sub.pending_switch_is_native = false
		sp_sub.pending_switch_idx = idx
		app.redraw = true
		return
	}
	sp_clear_active_field()
	sp_sub.pending_switch_active = false
	sp_sub.sel_is_native = false
	sp_sections_set_str(&sp_sub.sel_key, pk)
	sp_sub.clone_open = false
	sp_sub.reset_confirm = false
	sp_sub.adopt_nat_open = false
	sp_sub_load_draft(p)
}

sp_sub_select_native_idx :: proc(idx: int, force := false) {
	if idx < 0 || idx >= len(atlas_page.subagent_profiles.custom_files) do return
	path := atlas_page.subagent_profiles.custom_files[idx].path
	if !force && sp_sub.sel_is_native && sp_sub.sel_key == path do return
	if !force && !sp_sub.sel_is_native && sp_sub_draft_dirty() {
		sp_sub.pending_switch_active = true
		sp_sub.pending_switch_is_native = true
		sp_sub.pending_switch_idx = idx
		app.redraw = true
		return
	}
	sp_clear_active_field()
	sp_sub.pending_switch_active = false
	sp_sub.sel_is_native = true
	sp_sections_set_str(&sp_sub.sel_key, path)
	sp_sections_set_str(&sp_sub.draft.key, "")
	sp_sub.draft.dirty = false
	sp_sub.adopt_nat_open = false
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
	if len(profs) > 0 {
		sp_sub_select_profile_idx(0, force = true)
		return 0, -1
	}
	if len(nats) > 0 {
		sp_sub.sel_is_native = true
		sp_sections_set_str(&sp_sub.sel_key, nats[0].path)
		return -1, 0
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
			return cmd, false, "timeoutMs must be a non-negative integer (milliseconds)"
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
		toast_show("Profile update already in progress", err = true)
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
	top := [1]Picker_Option{{id = "", label = "Inherit (parent default)", checked = is_inh}}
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
		placeholder  = "Add fallback model (provider/id)…",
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
		empty_text  = "No discovered MCP servers (use custom input below)",
		apply_label = "Apply",
		min_w       = 280,
		max_w       = 420,
	}, opts[:])
}

@(private = "file")
sp_sub_open_projects_picker :: proc(anchor: [4]f32) {
	opts := make([dynamic]Picker_Option, 0, len(state.projects) + len(sp_sub.draft.projects), context.temp_allocator)
	seen := make(map[string]bool, len(state.projects) + len(sp_sub.draft.projects), context.temp_allocator)
	for p in state.projects {
		if p.machine != 0 || p.group != .Projects || p.temp || p.cwd == "" do continue
		canon := core.scope_canonical_project(p.cwd, context.temp_allocator)
		if canon == "" || seen[canon] do continue
		seen[canon] = true
		append(&opts, Picker_Option{
			id      = canon,
			label   = core.project_name(p),
			detail  = core.fs_display(canon),
			checked = atlas_subprof_has_str(sp_sub.draft.projects[:], canon),
		})
	}
	for ep in sp_sub.draft.projects {
		if seen[ep] do continue
		seen[ep] = true
		append(&opts, Picker_Option{id = ep, label = filepath.base(ep), detail = core.fs_display(ep), checked = true})
	}
	on_apply :: proc(ids: []string, _: rawptr) {
		sp_sub_set_str_list(&sp_sub.draft.projects, ids)
		app.redraw = true
	}
	picker_open_with({
		mode            = .Multi,
		kind            = .Custom,
		cb              = {on_apply = on_apply},
		anchor          = anchor,
		searchable      = true,
		empty_means_all = true,
		empty_all_label = "All projects",
		placeholder     = "Search projects…",
		empty_text      = "No local projects found",
		apply_label     = "Apply",
		min_w           = 300,
		max_w           = 440,
	}, opts[:])
}

// ---- Section 2.3: Subagents Master-Detail Layout ----

sp_section_subagents :: proc(w: f32) {
	th := theme()
	atlas_res_ensure(.Subagents)
	atlas_res_ensure(.Skills)
	slot := &atlas_page.res[.Subagents]
	sp := &atlas_page.subagent_profiles
	atlas_scope_chip(w, model = false) // profiles match by project and harness (atlas_subprof_matches_scope)

	// Header action strip
	has_global_adoptable := false
	for cf in sp.custom_files do if cf.scope_kind != "project" && !cf.already_in_deckhand do has_global_adoptable = true
	if clay.UI()({layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_sub_new"), sp_sub.new_open ? "Close" : "+ New Subagent", {kind = .Sub_New_Toggle}, primary = !sp_sub.new_open, active = sp_sub.new_open)
		if has_global_adoptable {
			sp_ex_btn(clay.ID("sp_sub_adopt_all"), "Adopt All…", {kind = .Sub_Adopt_All_Start}, active = sp_sub.adopt_all_open)
		}
		spacer()
		if slot.loaded && atlas_load_show_header(slot.load) {
			clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
	atlas_res_err(.Subagents, "subagent profiles", w)

	// Inline + New Subagent drawer
	if sp_sub.new_open do sp_sub_new_drawer(w)
	// Inline Adopt All confirmation drawer
	if sp_sub.adopt_all_open do sp_sub_adopt_all_drawer(w)

	if !slot.loaded {
		if slot.load.async.active do clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
		return
	}

	prof_idx, nat_idx := sp_sub_ensure_selection()
	wide := w >= px(640)
	left_w := wide ? clamp(w * 0.34, px(210), px(280)) : w
	right_w := wide ? max(px(280), w - left_w - px(SP_3)) : w

	if clay.UI()({
		layout = {
			sizing          = {clay.SizingFixed(w), clay.SizingFit()},
			childGap        = pu(SP_3),
			layoutDirection = wide ? .LeftToRight : .TopToBottom,
		},
	}) {
		sp_sub_master_list(left_w, prof_idx, nat_idx)
		sp_sub_detail_pane(right_w, prof_idx, nat_idx)
	}
}

@(private = "file")
sp_sub_new_drawer :: proc(w: f32) {
	th := theme()
	sp := &atlas_page.subagent_profiles
	inner := max(px(120), w - px(2 * SP_3))
	focused_proj := atlas_focused_project_root(context.temp_allocator)
	if clay.UI(clay.ID("sp_sub_new_drawer"))(atlas_card_cfg(SP_3, SP_2, bg = with_alpha(th.accent, 0.08), border_col = with_alpha(th.accent, 0.55))) {
		clay.Text("Create Subagent Profile", txt_single(th.text, WEIGHT_BOLD))
		if len(sp.templates) > 0 {
			tws := make([dynamic]f32, 0, len(sp.templates), context.temp_allocator)
			for tpl in sp.templates do append(&tws, sp_ex_btn_w(tpl.title))
			for r in ui_flow_rows(tws[:], inner, px(SP_1)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for ti in r[0] ..< r[1] {
						sp_ex_btn(clay.ID("sp_sub_tpl", u32(ti)), sp.templates[ti].title, {kind = .Sub_New_Template, idx = ti}, active = sp_sub.new_tpl_idx == ti)
					}
				}
			}
		}
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			clay.Text("Scope:", txt_single(th.text_muted, FONT_UI_SMALL))
			sp_ex_btn(clay.ID("sp_sub_sc0"), "Global", {kind = .Sub_New_Scope, idx = 0}, active = !sp_sub.new_scope_proj)
			if focused_proj != "" {
				sp_ex_btn(clay.ID("sp_sub_sc1"), fmt.tprintf("Project: %s", filepath.base(focused_proj)), {kind = .Sub_New_Scope, idx = 1}, active = sp_sub.new_scope_proj)
			}
		}
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			sbox := clay.ID("sp_sub_new_slug_box")
			ui_hit_reg(sbox, Hit_Spage_Ex{kind = .Sub_New_Slug_Box})
			ui_text_input({
				box_id      = sbox,
				text_id     = clay.ID("sp_sub_new_slug_text"),
				field       = &sp_sub.new_slug_field,
				placeholder = "slug (e.g. security-auditor)…",
				focused     = sp_field_focused(&sp_sub.new_slug_field),
				width       = clamp(inner - px(160), px(100), px(300)),
				height      = FIELD_H,
				radius      = RADIUS_SM,
			})
			creating := atlas_op_in_flight(.Subprof_Create)
			sp_ex_btn(clay.ID("sp_sub_new_ok"), creating ? "Creating…" : "Create", {kind = .Sub_New_Confirm}, primary = true, disabled = creating)
			sp_ex_btn(clay.ID("sp_sub_new_no"), "Cancel", {kind = .Sub_New_Cancel})
		}
		if sp_sub.new_err != "" do ui_err_line(sp_sub.new_err, inner, max_lines = 2)
	}
}

@(private = "file")
sp_sub_adopt_all_drawer :: proc(w: f32) {
	th := theme()
	inner := max(px(120), w - px(2 * SP_3))
	count := 0
	for cf in atlas_page.subagent_profiles.custom_files do if cf.scope_kind != "project" && !cf.already_in_deckhand do count += 1
	if clay.UI(clay.ID("sp_sub_adopt_all_drawer"))(atlas_card_cfg(SP_3, SP_2, bg = with_alpha(th.accent, 0.08), border_col = with_alpha(th.accent, 0.55))) {
		clay.TextDynamic(fmt.tprintf("Adopt %d Global Native Subagent(s) into Deckhand", count), txt_single(th.text, WEIGHT_BOLD))
		al, _ := wrap_clip("Imports global native agent definitions into Deckhand's unified instructions/agents/ directory.", inner, 2, FONT_UI_SMALL)
		clay.TextDynamic(al, txt_wrap(th.text_secondary, FONT_UI_SMALL))
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			sp_ex_btn(clay.ID("sp_sub_aa_arch"), sp_sub.adopt_all_arch ? "☑ Archive native copies" : "☐ Archive native copies", {kind = .Sub_Adopt_All_Archive}, active = sp_sub.adopt_all_arch)
			spacer()
			busy := atlas_op_in_flight(.Subprof_Adopt_All)
			sp_ex_btn(clay.ID("sp_sub_aa_no"), "Cancel", {kind = .Sub_Adopt_All_Cancel})
			sp_ex_btn(clay.ID("sp_sub_aa_ok"), busy ? "Adopting…" : "Confirm Adopt All", {kind = .Sub_Adopt_All_Confirm}, primary = true, disabled = busy || count == 0)
		}
	}
}

@(private = "file")
sp_sub_master_list :: proc(w: f32, sel_prof_idx, sel_nat_idx: int) {
	th := theme()
	sp := &atlas_page.subagent_profiles
	inner := max(px(100), w - px(2 * SP_2))
	q := strings.trim_space(tf_text(&sp_sub.search_field))

	if clay.UI(clay.ID("sp_sub_list"))({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2)), childGap = pu(SP_2), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_sidebar),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		// Search input
		sbox := clay.ID("sp_sub_search_box")
		ui_hit_reg(sbox, Hit_Spage_Ex{kind = .Sub_Search_Box})
		ui_text_input({
			box_id      = sbox,
			text_id     = clay.ID("sp_sub_search_text"),
			field       = &sp_sub.search_field,
			placeholder = "Filter subagents…",
			focused     = sp_field_focused(&sp_sub.search_field),
			width       = inner,
			height      = ROW_H,
			radius      = RADIUS_SM,
			weight      = FONT_UI_SMALL,
		})

		// Filter chips
		fws: [5]f32
		for fl, fi in SP_SUB_FILTER_LABELS do fws[fi] = sp_ex_btn_w(fl)
		for r in ui_flow_rows(fws[:], inner, px(SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for fi in r[0] ..< r[1] {
					sp_ex_btn(clay.ID("sp_sub_flt", u32(fi)), SP_SUB_FILTER_LABELS[Sp_Sub_Filter(fi)], {kind = .Sub_Filter, idx = fi}, active = sp_sub.filter == Sp_Sub_Filter(fi))
				}
			}
		}

		// Deckhand profiles
		row_w := max(px(60), inner - px(2 * SP_2))
		shown := 0
		if sp_sub.filter != .Native {
			for p, i in sp.profiles {
				switch sp_sub.filter {
				case .Builtin: if !p.is_builtin do continue
				case .Global:  if p.scope_kind == "project" do continue
				case .Project: if p.scope_kind != "project" do continue
				case .All, .Native:
				}
				if !atlas_subprof_matches_scope(p) do continue
				if q != "" && !atlas_search_matches(q, p.role, p.slug, p.title, p.description, p.model) do continue
				shown += 1
				on := !sp_sub.sel_is_native && i == sel_prof_idx
				rid := clay.ID("sp_sub_prow", u32(i))
				hit := Hit_Spage_Ex{kind = .Sub_Select_Profile, idx = i}
				ui_hit_reg(rid, hit)
				bg, _ := overlay(rid, on, ui_hover == Hit(hit))
				raw := p.text != "" ? p.text : p.default_text
				lint_n := len(core.subagent_lint_raw_frontmatter(raw, context.temp_allocator))
				if clay.UI(rid)({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}, childGap = pu(2), layoutDirection = .TopToBottom},
					backgroundColor = bg,
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
						clay.TextDynamic(clip(p.slug != "" ? p.slug : p.role, max(px(50), row_w - px(70)), WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
						spacer()
						if lint_n > 0 do ui_badge(fmt.tprintf("%d lint", lint_n), th.error)
						else if len(p.shadowed_by) > 0 do ui_badge("Shadow", th.waiting)
						else if p.scope_kind == "project" do ui_badge("Project", th.accent)
						else if p.is_builtin do ui_badge(p.customized ? "Custom" : "Default", p.customized ? th.accent : th.text_muted)
						else do ui_badge("Global", th.accent)
					}
					sub := p.model != "" ? fmt.tprintf("%s · %s", p.mode, p.model) : fmt.tprintf("%s · Inherit", p.mode)
					clay.TextDynamic(clip(sub, row_w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
				}
			}
		}
		// Native subagent files
		if sp_sub.filter == .All || sp_sub.filter == .Native {
			for cf, i in sp.custom_files {
				if !atlas_subprof_custom_matches_scope(cf) do continue
				if q != "" && !atlas_search_matches(q, cf.name, cf.harness, cf.path, cf.account) do continue
				shown += 1
				on := sp_sub.sel_is_native && i == sel_nat_idx
				rid := clay.ID("sp_sub_nrow", u32(i))
				hit := Hit_Spage_Ex{kind = .Sub_Select_Native, idx = i}
				ui_hit_reg(rid, hit)
				bg, _ := overlay(rid, on, ui_hover == Hit(hit))
				if clay.UI(rid)({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}, childGap = pu(2), layoutDirection = .TopToBottom},
					backgroundColor = bg,
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
				}) {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
						clay.TextDynamic(clip(cf.name, max(px(50), row_w - px(70)), WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
						spacer()
						ui_badge(fmt.tprintf("Native · %s", cf.harness), th.text_secondary)
					}
					clay.TextDynamic(clip(core.fs_display(cf.path), row_w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
				}
			}
		}
		if shown == 0 {
			clay.Text("No matching subagents.", txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
}

@(private = "file")
sp_sub_detail_pane :: proc(w: f32, prof_idx, nat_idx: int) {
	th := theme()
	inner := max(px(140), w - px(2 * SP_3))
	if clay.UI(clay.ID("sp_sub_detail"))({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_3)), childGap = pu(SP_2), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_sidebar),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
	}) {
		if sp_sub.sel_is_native && nat_idx >= 0 && nat_idx < len(atlas_page.subagent_profiles.custom_files) {
			sp_sub_native_detail(atlas_page.subagent_profiles.custom_files[nat_idx], nat_idx, inner)
			return
		}
		if prof_idx < 0 || prof_idx >= len(atlas_page.subagent_profiles.profiles) {
			clay.Text("Select a subagent profile or create a new one.", txt_single(th.text_muted, FONT_UI_SMALL))
			return
		}
		p := atlas_page.subagent_profiles.profiles[prof_idx]
		pk := atlas_subprof_key(p, context.temp_allocator)
		mutating := atlas_subprof_mutating(pk)

		// Dirty-switch confirmation banner
		if sp_sub.pending_switch_active {
			if clay.UI()(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.waiting, 0.12), border_col = with_alpha(th.waiting, 0.65))) {
				msg := fmt.tprintf("Discard unsaved changes to %s?", sp_sub.draft.role != "" ? sp_sub.draft.role : p.role)
				ml, _ := wrap_clip(msg, max(px(80), inner - px(2 * SP_2)), 2, FONT_UI_SMALL)
				clay.TextDynamic(ml, txt_wrap(th.text, FONT_UI_SMALL))
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					sp_ex_btn(clay.ID("sp_sub_disc_ok"), "Discard", {kind = .Sub_Discard_Confirm}, warn = true)
					sp_ex_btn(clay.ID("sp_sub_disc_no"), "Keep editing", {kind = .Sub_Discard_Cancel})
				}
			}
		}

		// Detail header: slug + badges + stats (flow-safe for narrow centres)
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			clay.TextDynamic(clip(p.slug != "" ? p.slug : p.role, max(px(60), inner - px(80)), WEIGHT_HEADER), txt_single(th.text, WEIGHT_HEADER))
			if p.is_builtin do ui_badge(p.customized ? "Customized" : "Built-in", p.customized ? th.accent : th.text_muted)
			else if p.scope_kind == "project" do ui_badge("Project", th.accent)
			else do ui_badge("Global", th.accent)
		}
		clay.TextDynamic(clip(fmt.tprintf("%d lines · %s · ~%s tok", p.lines, atlas_fmt_bytes(i64(p.bytes)), atlas_fmt_tokens(p.estimated_tokens)), inner, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))

		// 3-way View Mode toggle + Action buttons
		{
			acts := make([dynamic]f32, 0, 8, context.temp_allocator)
			for vl in SP_SUB_VIEW_LABELS do append(&acts, sp_ex_btn_w(vl))
			append(&acts, sp_ex_btn_w("Open in Editor"), sp_ex_btn_w("Clone…"))
			can_reset := (p.is_builtin && p.customized) || !p.is_builtin
			reset_lbl := p.is_builtin ? "Reset…" : "Delete…"
			if can_reset do append(&acts, sp_ex_btn_w(reset_lbl))
			for r in ui_flow_rows(acts[:], inner, px(SP_1)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					for i in r[0] ..< r[1] {
						switch i {
						case 0, 1, 2:
							sp_ex_btn(clay.ID("sp_sub_vm", u32(i)), SP_SUB_VIEW_LABELS[Sp_Sub_View_Mode(i)], {kind = .Sub_View_Mode, idx = i}, active = sp_sub.view_mode == Sp_Sub_View_Mode(i))
						case 3:
							sp_ex_btn(clay.ID("sp_sub_open"), "Open in Editor", {kind = .Sub_Open_Editor, idx = prof_idx})
						case 4:
							sp_ex_btn(clay.ID("sp_sub_clone"), "Clone…", {kind = .Sub_Clone_Toggle}, active = sp_sub.clone_open)
						case 5:
							sp_ex_btn(clay.ID("sp_sub_reset"), reset_lbl, {kind = .Sub_Reset_Start}, warn = true, disabled = mutating)
						}
					}
				}
			}
		}

		// Inline Clone drawer
		if sp_sub.clone_open {
			if clay.UI()(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.accent, 0.08), border_col = with_alpha(th.accent, 0.55))) {
				clay.Text("Clone profile to new slug", txt_single(th.text, WEIGHT_BOLD))
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					cbox := clay.ID("sp_sub_clone_box")
					ui_hit_reg(cbox, Hit_Spage_Ex{kind = .Sub_Clone_Box})
					ui_text_input({box_id = cbox, text_id = clay.ID("sp_sub_clone_text"), field = &sp_sub.clone_field, placeholder = "new-slug", focused = sp_field_focused(&sp_sub.clone_field), width = clamp(inner - px(160), px(90), px(240)), height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})
					busy := atlas_op_in_flight(.Subprof_Clone)
					sp_ex_btn(clay.ID("sp_sub_clone_ok"), busy ? "Cloning…" : "Clone", {kind = .Sub_Clone_Confirm, idx = prof_idx}, primary = true, disabled = busy)
					sp_ex_btn(clay.ID("sp_sub_clone_no"), "Cancel", {kind = .Sub_Clone_Cancel})
				}
			}
		}

		// Inline confirm-gated Reset / Delete banner
		if sp_sub.reset_confirm {
			if clay.UI()(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.error, 0.10), border_col = with_alpha(th.error, 0.6))) {
				msg := p.is_builtin ? fmt.tprintf("Reset %s.md back to Deckhand's built-in default?", p.role) : fmt.tprintf("Delete custom subagent %s.md? (Undoable in Change Log)", p.role)
				ml, _ := wrap_clip(msg, max(px(80), inner - px(2 * SP_2)), 2, FONT_UI_SMALL)
				clay.TextDynamic(ml, txt_wrap(th.text, FONT_UI_SMALL))
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					sp_ex_btn(clay.ID("sp_sub_rst_ok"), p.is_builtin ? "Confirm Reset" : "Confirm Delete", {kind = .Sub_Reset_Confirm, idx = prof_idx}, warn = true, disabled = mutating)
					sp_ex_btn(clay.ID("sp_sub_rst_no"), "Cancel", {kind = .Sub_Reset_Cancel})
				}
			}
		}

		// Live frontmatter lint diagnostics via core.subagent_lint_raw_frontmatter
		raw_md := p.text != "" ? p.text : p.default_text
		lint_issues := core.subagent_lint_raw_frontmatter(raw_md, context.temp_allocator)
		if len(lint_issues) > 0 {
			if clay.UI()(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.error, 0.10), border_col = with_alpha(th.error, 0.6))) {
				clay.TextDynamic(fmt.tprintf("Frontmatter Lint (%d issue(s))", len(lint_issues)), txt_single(th.error, WEIGHT_BOLD))
				for iss in lint_issues {
					il, _ := wrap_clip(fmt.tprintf("[%s] %s", iss.severity, iss.message), max(px(80), inner - px(2 * SP_2)), 3, FONT_UI_SMALL)
					clay.TextDynamic(il, txt_wrap(iss.severity == "error" ? th.error : th.waiting, FONT_UI_SMALL))
				}
			}
		}

		// Shadow warnings
		if len(p.shadowed_by) > 0 {
			for sh in p.shadowed_by {
				sw, _ := wrap_clip(fmt.tprintf("Shadowed on %s (%s): %s — %s", sh.harness, sh.account, core.fs_display(sh.source_path), sh.reason), inner, 2, FONT_UI_SMALL)
				clay.TextDynamic(sw, txt_wrap(th.waiting, FONT_UI_SMALL))
			}
		}

		// View Body: Form | Raw .md | Harness Preview
		switch sp_sub.view_mode {
		case .Form:
			sp_sub_form_view(p, inner, mutating)
		case .Raw:
			sp_sub_raw_view(raw_md, inner)
		case .Preview:
			sp_sub_preview_view(p, raw_md, inner)
		}
	}
}

@(private = "file")
sp_sub_form_view :: proc(p: core.Atlas_Wire_Subagent_Profile, inner: f32, mutating: bool) {
	th := theme()
	d := &sp_sub.draft
	fw := clamp(inner, px(120), px(460))

	// 1) Identity & Scope: name (slug), description, projects, harnesses
	clay.Text("1. IDENTITY & SCOPE", txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
	clay.TextDynamic(fmt.tprintf("name: %s", p.slug != "" ? p.slug : p.role), txt_single(th.text_secondary, FONT_MONO))
	clay.Text("description", txt_single(th.text_muted, FONT_UI_SMALL))
	dbox := clay.ID("sp_sub_desc_box")
	ui_hit_reg(dbox, Hit_Spage_Ex{kind = .Sub_Field_Desc})
	ui_text_input({box_id = dbox, text_id = clay.ID("sp_sub_desc_text"), field = &d.desc_field, placeholder = "Short description of when to use this subagent", focused = sp_field_focused(&d.desc_field), width = fw, height = FIELD_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})

	// harnesses (All / pi / Claude / Codex / Agy / Copilot)
	clay.TextDynamic(clip("harnesses (none = all 5 harnesses)", inner, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
	hws: [ATLAS_HARNESS_COUNT + 1]f32
	hws[0] = sp_ex_btn_w("All")
	for hl, hi in SP_SUB_HARNESS_LABELS do hws[hi + 1] = sp_ex_btn_w(hl)
	for r in ui_flow_rows(hws[:], inner, px(SP_1)) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			for idx in r[0] ..< r[1] {
				if idx == 0 {
					sp_ex_btn(clay.ID("sp_sub_h_all"), "All", {kind = .Sub_Harness_Toggle, idx = -1}, active = len(d.harnesses) == 0)
				} else {
					hi := idx - 1
					on := atlas_subprof_has_str(d.harnesses[:], ATLAS_HARNESS_KEYS[hi])
					sp_ex_btn(clay.ID("sp_sub_h", u32(hi)), SP_SUB_HARNESS_LABELS[hi], {kind = .Sub_Harness_Toggle, idx = hi}, active = on)
				}
			}
		}
	}

	// projects allowlist (searchable multi-picker, no cap)
	proj_lbl := len(d.projects) == 0 ? "Projects: All projects ▾" : fmt.tprintf("Projects: %d selected ▾", len(d.projects))
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_sub_proj_pick"), proj_lbl, {kind = .Sub_Projects_Pick}, active = len(d.projects) > 0)
		if len(d.projects) > 0 {
			clay.TextDynamic(clip(atlas_join_csv(d.projects[:]), max(px(60), inner - sp_ex_btn_w(proj_lbl) - px(SP_2)), FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}

	// 2) Model & Routing: model, thinking, crossProvider, fallbackModels
	gap(SP_1)
	clay.Text("2. MODEL & ROUTING", txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
	{
		m_lbl := fmt.tprintf("model: %s ▾", d.model != "" ? clip(d.model, px(160), FONT_UI_SMALL) : "Inherit")
		t_lbl := fmt.tprintf("thinking: %s ▾", d.thinking != "" ? d.thinking : "default")
		x_lbl := d.cross_provider ? "crossProvider: ON" : "crossProvider: OFF"
		rws := [3]f32{sp_ex_btn_w(m_lbl), sp_ex_btn_w(t_lbl), sp_ex_btn_w(x_lbl)}
		for r in ui_flow_rows(rws[:], inner, px(SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					switch idx {
					case 0: sp_ex_btn(clay.ID("sp_sub_model_btn"), m_lbl, {kind = .Sub_Model_Pick})
					case 1: sp_ex_btn(clay.ID("sp_sub_think_btn"), t_lbl, {kind = .Sub_Thinking_Pick})
					case 2: sp_ex_btn(clay.ID("sp_sub_xprov_btn"), x_lbl, {kind = .Sub_Cross_Provider_Toggle}, active = d.cross_provider)
					}
				}
			}
		}
	}
	// fallbackModels ordered list
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
		clay.Text("fallbackModels", txt_single(th.text_muted, FONT_UI_SMALL))
		sp_ex_btn(clay.ID("sp_sub_fb_add"), "+ Add fallback model ▾", {kind = .Sub_Fallback_Add})
	}
	if len(d.fallback_models) > 0 {
		for fm, fi in d.fallback_models {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				clay.TextDynamic(clip(fmt.tprintf("%d. %s", fi + 1, fm), max(px(80), inner - px(120)), FONT_MONO), txt_single(th.text_secondary, FONT_MONO))
				spacer()
				if fi > 0 do sp_ex_btn(clay.ID("sp_sub_fb_up", u32(fi)), "↑", {kind = .Sub_Fallback_Move, idx = fi, idx2 = -1})
				if fi + 1 < len(d.fallback_models) do sp_ex_btn(clay.ID("sp_sub_fb_dn", u32(fi)), "↓", {kind = .Sub_Fallback_Move, idx = fi, idx2 = 1})
				sp_ex_btn(clay.ID("sp_sub_fb_rm", u32(fi)), "×", {kind = .Sub_Fallback_Remove, idx = fi}, warn = true)
			}
		}
	}

	// 3) Capabilities: mode, tools, excludeTools, skills, mcpServers
	gap(SP_1)
	clay.Text("3. CAPABILITIES", txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
		clay.Text("mode:", txt_single(th.text_muted, FONT_UI_SMALL))
		sp_ex_btn(clay.ID("sp_sub_mode_w"), "writer", {kind = .Sub_Mode_Toggle, idx = 0}, active = d.mode != "read-only")
		sp_ex_btn(clay.ID("sp_sub_mode_r"), "read-only", {kind = .Sub_Mode_Toggle, idx = 1}, active = d.mode == "read-only")
	}
	// Portable tool chips + custom tool entry
	clay.Text("tools (portable categories + custom tools)", txt_single(th.text_muted, FONT_UI_SMALL))
	{
		tws := make([dynamic]f32, 0, len(SP_SUB_PORTABLE_TOOLS) + len(d.tools), context.temp_allocator)
		tlabels := make([dynamic]string, 0, len(SP_SUB_PORTABLE_TOOLS) + len(d.tools), context.temp_allocator)
		for pt in SP_SUB_PORTABLE_TOOLS {
			append(&tlabels, pt); append(&tws, sp_ex_btn_w(pt))
		}
		for ct in d.tools {
			if !slice.contains(SP_SUB_PORTABLE_TOOLS[:], ct) {
				append(&tlabels, fmt.tprintf("%s ×", ct)); append(&tws, sp_ex_btn_w(fmt.tprintf("%s ×", ct)))
			}
		}
		for r in ui_flow_rows(tws[:], inner, px(SP_1)) {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
				for idx in r[0] ..< r[1] {
					is_port := idx < len(SP_SUB_PORTABLE_TOOLS)
					on := is_port ? atlas_subprof_has_str(d.tools[:], SP_SUB_PORTABLE_TOOLS[idx]) : true
					sp_ex_btn(clay.ID("sp_sub_tool", u32(idx)), tlabels[idx], {kind = .Sub_Tool_Toggle, idx = idx}, active = on)
				}
			}
		}
	}
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		tcbox := clay.ID("sp_sub_tool_cbox")
		ui_hit_reg(tcbox, Hit_Spage_Ex{kind = .Sub_Tool_Custom_Box})
		ui_text_input({box_id = tcbox, text_id = clay.ID("sp_sub_tool_ctext"), field = &d.tool_custom_field, placeholder = "Add custom tool name…", focused = sp_field_focused(&d.tool_custom_field), width = clamp(fw - px(90), px(90), px(260)), height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})
		sp_ex_btn(clay.ID("sp_sub_tool_cadd"), "+ Add tool", {kind = .Sub_Tool_Custom_Add})
	}
	// excludeTools
	clay.Text("excludeTools (comma-separated)", txt_single(th.text_muted, FONT_UI_SMALL))
	exbox := clay.ID("sp_sub_excl_box")
	ui_hit_reg(exbox, Hit_Spage_Ex{kind = .Sub_Exclude_Tools_Box})
	ui_text_input({box_id = exbox, text_id = clay.ID("sp_sub_excl_text"), field = &d.exclude_field, placeholder = "e.g. bash, write", focused = sp_field_focused(&d.exclude_field), width = fw, height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})

	// skills multi-picker (no 12-cap)
	sk_lbl := len(d.skills) == 0 ? "skills: None ▾" : fmt.tprintf("skills: %d attached ▾", len(d.skills))
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_sub_skills_btn"), sk_lbl, {kind = .Sub_Skills_Pick}, active = len(d.skills) > 0)
		if len(d.skills) > 0 {
			clay.TextDynamic(clip(atlas_join_csv(d.skills[:]), max(px(60), inner - sp_ex_btn_w(sk_lbl) - px(SP_2)), FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
	// mcpServers discovered multi-picker + custom entry
	mcp_lbl := len(d.mcp_servers) == 0 ? "mcpServers: None ▾" : fmt.tprintf("mcpServers: %d selected ▾", len(d.mcp_servers))
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_sub_mcp_btn"), mcp_lbl, {kind = .Sub_Mcp_Pick}, active = len(d.mcp_servers) > 0)
		if len(d.mcp_servers) > 0 {
			clay.TextDynamic(clip(atlas_join_csv(d.mcp_servers[:]), max(px(60), inner - sp_ex_btn_w(mcp_lbl) - px(SP_2)), FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		mcbox := clay.ID("sp_sub_mcp_cbox")
		ui_hit_reg(mcbox, Hit_Spage_Ex{kind = .Sub_Mcp_Custom_Box})
		ui_text_input({box_id = mcbox, text_id = clay.ID("sp_sub_mcp_ctext"), field = &d.mcp_custom_field, placeholder = "Add custom MCP server…", focused = sp_field_focused(&d.mcp_custom_field), width = clamp(fw - px(90), px(90), px(260)), height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})
		sp_ex_btn(clay.ID("sp_sub_mcp_cadd"), "+ Add MCP", {kind = .Sub_Mcp_Custom_Add})
	}

	// 4) Execution: async, timeoutMs
	gap(SP_1)
	clay.Text("4. EXECUTION", txt_single(th.text_muted, FONT_UI_SMALL | WEIGHT_HEADER))
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_sub_async"), d.async ? "async: ON" : "async: OFF", {kind = .Sub_Async_Toggle}, active = d.async)
		clay.Text("timeoutMs:", txt_single(th.text_muted, FONT_UI_SMALL))
		tbox := clay.ID("sp_sub_tout_box")
		ui_hit_reg(tbox, Hit_Spage_Ex{kind = .Sub_Timeout_Box})
		ui_text_input({box_id = tbox, text_id = clay.ID("sp_sub_tout_text"), field = &d.timeout_field, placeholder = "0 (default)", focused = sp_field_focused(&d.timeout_field), width = px(110), height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})
	}

	// Save / Revert bar
	gap(SP_1)
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_sub_save"), mutating ? "Saving…" : "Save Changes", {kind = .Sub_Form_Save}, primary = true, disabled = mutating)
		sp_ex_btn(clay.ID("sp_sub_revert"), "Revert Form", {kind = .Sub_Form_Revert}, disabled = mutating)
	}
}

@(private = "file")
sp_sub_raw_view :: proc(raw_md: string, inner: f32) {
	th := theme()
	if clay.UI()({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2))},
		backgroundColor = cc(th.bg_field),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
	}) {
		cut := core.cut_utf8(raw_md, 3500)
		lines, _ := wrap_clip(cut != "" ? cut : "(empty profile)", max(px(80), inner - px(2 * SP_2)), 40, FONT_MONO)
		clay.TextDynamic(lines, txt_wrap(th.text_secondary, FONT_MONO))
	}
}

@(private = "file")
sp_sub_preview_view :: proc(p: core.Atlas_Wire_Subagent_Profile, raw_md: string, inner: f32) {
	th := theme()
	hi := clamp(sp_sub.preview_harness, 0, ATLAS_HARNESS_COUNT - 1)
	hws: [ATLAS_HARNESS_COUNT]f32
	for hl, i in SP_SUB_HARNESS_LABELS do hws[i] = sp_ex_btn_w(hl)
	for r in ui_flow_rows(hws[:], inner, px(SP_1)) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
			for i in r[0] ..< r[1] {
				sp_ex_btn(clay.ID("sp_sub_prev_h", u32(i)), SP_SUB_HARNESS_LABELS[i], {kind = .Sub_Preview_Harness, idx = i}, active = hi == i)
			}
		}
	}
	rendered := core.subagent_preview_harness_export(ATLAS_HARNESS_KEYS[hi], p.slug != "" ? p.slug : p.role, raw_md, p.is_builtin, p.scope_kind, context.temp_allocator)
	if clay.UI()({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2))},
		backgroundColor = cc(th.bg_field),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
	}) {
		cut := core.cut_utf8(rendered, 3500)
		lines, _ := wrap_clip(cut, max(px(80), inner - px(2 * SP_2)), 40, FONT_MONO)
		clay.TextDynamic(lines, txt_wrap(th.text_secondary, FONT_MONO))
	}
}

@(private = "file")
sp_sub_native_detail :: proc(cf: core.Atlas_Wire_Subagent_Custom_File, idx: int, inner: f32) {
	th := theme()
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		clay.TextDynamic(clip(cf.name, max(px(80), inner - px(140)), WEIGHT_HEADER), txt_single(th.text, WEIGHT_HEADER))
		ui_badge(fmt.tprintf("Native · %s", cf.harness), th.text_secondary)
		spacer()
		clay.TextDynamic(fmt.tprintf("%d lines · %s", cf.lines, atlas_fmt_bytes(i64(cf.bytes))), txt_single(th.text_muted, FONT_UI_SMALL))
	}
	pl, _ := wrap_clip(core.fs_display(cf.path), inner, 2, FONT_MONO)
	clay.TextDynamic(pl, txt_wrap(th.text_muted, FONT_MONO))
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
		sp_ex_btn(clay.ID("sp_sub_nat_open"), "Open in Editor", {kind = .Sub_Native_Open, idx = idx})
		if !cf.already_in_deckhand {
			sp_ex_btn(clay.ID("sp_sub_nat_ad"), "Adopt into Deckhand…", {kind = .Sub_Native_Adopt_Start, idx = idx}, primary = true, active = sp_sub.adopt_nat_open)
		} else {
			ui_badge("Already in Deckhand", th.done)
		}
	}
	if sp_sub.adopt_nat_open {
		if clay.UI()(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.accent, 0.08), border_col = with_alpha(th.accent, 0.55))) {
			clay.Text("Confirm Adopt Native Subagent", txt_single(th.text, WEIGHT_BOLD))
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				if cf.can_archive {
					sp_ex_btn(clay.ID("sp_sub_na_arch"), sp_sub.adopt_nat_arch ? "☑ Archive native copy" : "☐ Archive native copy", {kind = .Sub_Native_Adopt_Archive}, active = sp_sub.adopt_nat_arch)
				}
				spacer()
				busy := atlas_op_in_flight(.Subprof_Adopt, cf.path)
				sp_ex_btn(clay.ID("sp_sub_na_no"), "Cancel", {kind = .Sub_Native_Adopt_Cancel})
				sp_ex_btn(clay.ID("sp_sub_na_ok"), busy ? "Adopting…" : "Confirm Adopt", {kind = .Sub_Native_Adopt_Confirm, idx = idx}, primary = true, disabled = busy)
			}
		}
	}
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
		sp_sections_set_str(&sp_sub.new_err, "Enter a subagent slug (e.g. security-auditor).")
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
			sp_sections_set_str(&sp_sub.new_err, "No focused local project — choose Global scope.")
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
		toast_show("Enter a target slug for the cloned subagent", err = true)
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
	case .Sub_Select_Profile:
		sp_sub_select_profile_idx(h.idx)
	case .Sub_Select_Native:
		sp_sub_select_native_idx(h.idx)
	case .Sub_Discard_Confirm:
		if sp_sub.pending_switch_active {
			is_nat := sp_sub.pending_switch_is_native
			tidx := sp_sub.pending_switch_idx
			sp_sub.pending_switch_active = false
			if is_nat do sp_sub_select_native_idx(tidx, force = true)
			else do sp_sub_select_profile_idx(tidx, force = true)
		}
	case .Sub_Discard_Cancel:
		sp_sub.pending_switch_active = false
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
		sp_sub_open_projects_picker(anchor_of(clay.ID("sp_sub_proj_pick"), app.pointer))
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
		sp_sub.reset_confirm = !sp_sub.reset_confirm
	case .Sub_Reset_Confirm:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			pk := atlas_subprof_key(p, context.temp_allocator)
			if !atlas_subprof_mutating(pk) {
				sp_clear_active_field()
				if p.is_builtin {
					_ = atlas_op_start(.Subprof_Reset, core.Subagent_Profile_Set{role = p.role, reset = true, expected_hash = p.hash}, key = pk)
				} else {
					_ = atlas_op_start(.Subprof_Delete, core.Subagent_Profile_Delete{role = p.role, scope = p.scope_kind, project_cwd = p.project_path, expected_hash = p.hash}, key = pk)
				}
				sp_sub.reset_confirm = false
			}
		}
	case .Sub_Reset_Cancel:
		sp_sub.reset_confirm = false
	case .Sub_Adopt_All_Start:
		sp_sub.adopt_all_open = !sp_sub.adopt_all_open
		sp_sub.adopt_all_arch = true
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
			sp_sub.adopt_nat_open = !sp_sub.adopt_nat_open
			sp_sub.adopt_nat_arch = atlas_page.subagent_profiles.custom_files[h.idx].can_archive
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
				sp_sub.adopt_nat_open = false
			}
		}
	case .Sub_Native_Adopt_Cancel:
		sp_sub.adopt_nat_open = false
	case:
		return false
	}
	return true
}

// The Settings › Subagents group of Atlas_Op_Kind (ui_atlas_ops.odin's atlas_op_spec delegates here).
sp_sub_op_spec :: proc(kind: Atlas_Op_Kind) -> Atlas_Op_Spec {
	#partial switch kind {
	case .Subprof_Archive:
		return {fail_msg = "Could not delete the subagent profile", invalidates = {.Subagents}, refresh_on_err = true}
	case .Subprof_Unarchive:
		return {fail_msg = "Could not restore the subagent profile", invalidates = {.Subagents}, refresh_on_err = true}
	case .Subprof_Purge:
		return {fail_msg = "Could not delete the subagent profile permanently", invalidates = {.Subagents}, refresh_on_err = true}
	}
	return {}
}
