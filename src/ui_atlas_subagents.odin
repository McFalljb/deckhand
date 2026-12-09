package main

// Atlas Subagent Profiles card: built-in + custom profiles, native agent discovery/adoption,
// floating pickers (model, thinking, skills), and inline authoring drawers.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core"
import clay "../build/clay-odin"

ATLAS_SUBPROF_HARNESS_STRIDE :: 6

atlas_subprof_reset_arena :: proc() -> runtime.Allocator {
	a := atlas_res_reset_arena(.Subagents)
	atlas_page.subagent_profiles = {}
	return a
}

atlas_subprof_refresh :: proc(force := false) {
	atlas_res_refresh(.Subagents, force)
}

atlas_subprof_key :: proc(p: core.Atlas_Wire_Subagent_Profile, allocator := context.temp_allocator) -> string {
	if p.scope_kind == "project" && p.project_path != "" {
		return fmt.aprintf("project:%s:%s", p.project_path, p.role, allocator = allocator)
	}
	return strings.clone(p.role, allocator)
}

@(private = "file")
atlas_subprof_find_by_key :: proc(key: string) -> int {
	if key == "" do return -1
	for p, i in atlas_page.subagent_profiles.profiles {
		if atlas_subprof_key(p, context.temp_allocator) == key do return i
	}
	return -1
}

atlas_subprof_apply :: proc(r: core.Result) {
	wire: core.Atlas_Wire_Subagent_Profiles
	if ok, _ := atlas_res_decode(.Subagents, r, &wire, "subagent profiles"); !ok do return
	for &p in wire.profiles {
		if p.slug == "" do p.slug = p.role
		if p.scope_kind == "" do p.scope_kind = "global"
		if p.mode == "" do p.mode = p.read_only ? "read-only" : "writer"
	}
	for &cf in wire.custom_files {
		if cf.scope_kind == "" do cf.scope_kind = "global"
		if cf.format == "" do cf.format = "md"
	}
	atlas_page.subagent_profiles = wire
}

atlas_subprof_matches_scope :: proc(sp: core.Atlas_Wire_Subagent_Profile) -> bool {
	sf := &atlas_page.tab_scope_filter
	if !sf.active do return true
	h_ok := len(sp.harnesses) == 0 || sf.harness == "" || atlas_subprof_has_str(sp.harnesses, sf.harness)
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
	return h_ok && p_ok
}

atlas_subprof_custom_matches_scope :: proc(cf: core.Atlas_Wire_Subagent_Custom_File) -> bool {
	sf := &atlas_page.tab_scope_filter
	if !sf.active do return true
	h_ok := sf.harness == "" || cf.harness == sf.harness
	p_ok := cf.scope_kind != "project" || sf.project_root == "" || cf.project_path == sf.project_root
	return h_ok && p_ok
}

// ---- Subagent profile ops & drawer helpers ----

atlas_subprof_new_err_set :: proc(msg: string) {
	d, ok := &atlas_page.drawer.(Atlas_Drawer_Subprof_New)
	if !ok do return
	atlas_load_str_set(&d.err, msg)
}

atlas_subprof_edit_role :: proc(role, existing_path, label: string, exists: bool) {
	if exists && existing_path != "" {
		atlas_open_file_path(existing_path, label)
		return
	}
	if atlas_op_in_flight(.Subprof_Edit_Refresh, role) || atlas_op_in_flight(.Subprof_Edit_Create, role) do return
	_ = atlas_op_start(.Subprof_Edit_Refresh, core.Subagent_Profiles_Get{}, key = role, arg1 = label)
}

atlas_subprof_edit_refresh_raw :: proc(r: core.Result, role, label, _: string, _: u64, _: bool) -> bool {
	atlas_subprof_apply(r)
	slot := &atlas_page.res[.Subagents]
	if slot.load.err != "" || !slot.loaded {
		toast_show(fmt.tprintf("Could not check %s — click Refresh and try again", label), err = true)
		return false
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
	if path != "" && os.exists(path) do now_exists = true
	if now_exists {
		if path != "" do atlas_open_file_path(path, label)
		return true
	}
	_ = atlas_op_start(.Subprof_Edit_Create, core.Subagent_Profile_Set{role = role, text = def_text}, key = role, arg1 = label, arg2 = path)
	return true
}

atlas_subprof_edit_create_fail :: proc(_: Atlas_Op_Kind, r: core.Result, _, label, _: string, _: u64, _: bool) -> bool {
	if !r.ok {
		toast_show(r.error != "" ? r.error : fmt.tprintf("Could not create %s", label), err = true)
	} else {
		toast_show(fmt.tprintf("Could not create %s — background core reply did not finish", label), err = true)
	}
	return true
}

atlas_subprof_edit_create_done :: proc(_: Atlas_Op_Kind, r: core.Result, role, label, existing_path: string, _: u64, _: bool) -> bool {
	path := existing_path
	if path == "" && r.data != "" do path = core.json_path(r.data, "path")
	for &p in atlas_page.subagent_profiles.profiles {
		if p.role == role && p.scope_kind != "project" {
			p.exists = true
			break
		}
	}
	if path != "" do atlas_open_file_path(path, label)
	return true
}

atlas_subprof_reset_done :: proc(_: Atlas_Op_Kind, _: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	atlas_drawer_clear_if(Atlas_Drawer_Subprof_Reset)
	return false
}

atlas_subprof_reset_fail :: proc(_: Atlas_Op_Kind, _: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	atlas_drawer_clear_if(Atlas_Drawer_Subprof_Reset)
	return false
}

atlas_subprof_patch_from_menu :: proc(cmd: core.Subagent_Profile_Set) {
	pk := cmd.scope == "project" && cmd.project_cwd != "" ? fmt.tprintf("project:%s:%s", cmd.project_cwd, cmd.role) : cmd.role
	if atlas_op_in_flight(.Subprof_Patch, pk) do return
	_ = atlas_op_start(.Subprof_Patch, cmd, key = pk)
}

atlas_subprof_new_submit :: proc() {
	d, ok := atlas_page.drawer.(Atlas_Drawer_Subprof_New)
	if !ok || atlas_op_in_flight(.Subprof_Create) do return
	atlas_subprof_new_err_set("")
	slug := strings.to_lower(strings.trim_space(tf_text(&atlas_page.drawer_field)), context.temp_allocator)
	if slug == "" {
		atlas_subprof_new_err_set("Enter a subagent slug (e.g. security-auditor).")
		app.redraw = true
		return
	}
	tpl_id := "blank"
	if d.tpl_idx >= 0 && d.tpl_idx < len(atlas_page.subagent_profiles.templates) {
		tpl_id = atlas_page.subagent_profiles.templates[d.tpl_idx].id
	}
	scope_s := "global"
	proj_cwd := ""
	if d.scope_project {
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

atlas_subprof_create_fail :: proc(_: Atlas_Op_Kind, r: core.Result, slug, _, _: string, _: u64, _: bool) -> bool {
	msg := !r.ok ? (r.error != "" ? r.error : fmt.tprintf("Could not create %s", slug)) : "Could not create subagent profile — background core reply did not finish"
	atlas_subprof_new_err_set(msg)
	toast_show(msg, err = true)
	return true
}

atlas_subprof_create_done :: proc(_: Atlas_Op_Kind, _: core.Result, slug, _, _: string, _: u64, _: bool) -> bool {
	atlas_drawer_clear_if(Atlas_Drawer_Subprof_New)
	toast_show(fmt.tprintf("Created subagent %s.md", slug))
	return true
}

atlas_subprof_clone_submit :: proc() {
	d, ok := atlas_page.drawer.(Atlas_Drawer_Subprof_Clone)
	if !ok do return
	idx := atlas_subprof_find_by_key(d.key)
	if idx < 0 {
		atlas_drawer_clear()
		return
	}
	if atlas_op_in_flight(.Subprof_Clone) do return
	p := atlas_page.subagent_profiles.profiles[idx]
	target := strings.to_lower(strings.trim_space(tf_text(&atlas_page.drawer_field)), context.temp_allocator)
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

atlas_subprof_clone_fail :: proc(_: Atlas_Op_Kind, r: core.Result, target, _, _: string, _: u64, _: bool) -> bool {
	if !r.ok {
		toast_show(r.error != "" ? r.error : fmt.tprintf("Could not clone to %s", target), err = true)
		return true
	}
	return false
}

atlas_subprof_clone_done :: proc(_: Atlas_Op_Kind, _: core.Result, target, _, _: string, _: u64, _: bool) -> bool {
	atlas_drawer_clear_if(Atlas_Drawer_Subprof_Clone)
	toast_show(fmt.tprintf("Cloned subagent to %s.md", target))
	return true
}

atlas_subprof_meta_save :: proc() {
	d, ok := atlas_page.drawer.(Atlas_Drawer_Subprof_Meta)
	if !ok do return
	idx := atlas_subprof_find_by_key(d.key)
	if idx < 0 {
		atlas_drawer_clear()
		return
	}
	p := atlas_page.subagent_profiles.profiles[idx]
	pk := atlas_subprof_key(p, context.temp_allocator)
	if atlas_op_in_flight(.Subprof_Patch, pk) do return

	raw := strings.trim_space(tf_text(&atlas_page.drawer_field))
	mcps := make([dynamic]string, 0, 4, context.temp_allocator)
	if raw != "" {
		for part in strings.split(raw, ",", context.temp_allocator) {
			t := strings.trim_space(part)
			if t != "" do append(&mcps, t)
		}
	}
	atlas_drawer_clear()
	_ = atlas_op_start(.Subprof_Patch, core.Subagent_Profile_Set{
		role        = p.role,
		scope       = p.scope_kind,
		project_cwd = p.project_path,
		mcp_servers = mcps[:],
	}, key = pk)
}

atlas_subprof_adopt_done :: proc(_: Atlas_Op_Kind, _: core.Result, src_path, _, _: string, _: u64, _: bool) -> bool {
	if d, ok := atlas_page.drawer.(Atlas_Drawer_Subprof_Adopt); ok && d.source_path == src_path {
		atlas_drawer_clear()
	}
	return false
}

atlas_subprof_adopt_fail :: proc(_: Atlas_Op_Kind, _: core.Result, src_path, _, _: string, _: u64, _: bool) -> bool {
	if d, ok := atlas_page.drawer.(Atlas_Drawer_Subprof_Adopt); ok && d.source_path == src_path {
		atlas_drawer_clear()
	}
	return false
}

atlas_subprof_adopt_all_done :: proc(_: Atlas_Op_Kind, _: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	atlas_drawer_clear_if(Atlas_Drawer_Subprof_Adopt_All)
	return false
}

atlas_subprof_adopt_all_fail :: proc(_: Atlas_Op_Kind, _: core.Result, _, _, _: string, _: u64, _: bool) -> bool {
	atlas_drawer_clear_if(Atlas_Drawer_Subprof_Adopt_All)
	return false
}

// ---- Floating pickers for subagent model / thinking / skills ----

@(private = "file")
Atlas_Subprof_Picker_Ctx :: struct {
	role:          string,
	scope:         string,
	project_cwd:   string,
	expected_hash: string,
}

@(private = "file")
atlas_subprof_picker_ctx_new :: proc(role, scope, project_cwd, expected_hash: string) -> ^Atlas_Subprof_Picker_Ctx {
	heap := runtime.heap_allocator()
	ctx := new(Atlas_Subprof_Picker_Ctx, heap)
	ctx.role = role != "" ? strings.clone(role, heap) : ""
	ctx.scope = scope != "" ? strings.clone(scope, heap) : ""
	ctx.project_cwd = project_cwd != "" ? strings.clone(project_cwd, heap) : ""
	ctx.expected_hash = expected_hash != "" ? strings.clone(expected_hash, heap) : ""
	return ctx
}

@(private = "file")
atlas_subprof_picker_ctx_free :: proc(ud: rawptr) {
	if ud == nil do return
	heap := runtime.heap_allocator()
	ctx := (^Atlas_Subprof_Picker_Ctx)(ud)
	delete(ctx.role, heap)
	delete(ctx.scope, heap)
	delete(ctx.project_cwd, heap)
	delete(ctx.expected_hash, heap)
	free(ctx, heap)
}

atlas_subprof_open_skills_picker :: proc(si: int, anchor: [4]f32) {
	if si < 0 || si >= len(atlas_page.subagent_profiles.profiles) do return
	th := theme()
	p := atlas_page.subagent_profiles.profiles[si]
	opts := make([dynamic]Picker_Option, 0, len(atlas_page.skills) + len(p.skills), context.temp_allocator)
	seen := make(map[string]bool, len(atlas_page.skills) + len(p.skills), context.temp_allocator)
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
			checked      = atlas_subprof_has_str(p.skills, sk.name),
		})
	}
	for es in p.skills {
		if seen[es] do continue
		seen[es] = true
		append(&opts, Picker_Option{id = es, label = es, badge = "attached", checked = true})
	}
	expected_hash := p.exists ? p.hash : core.SUBAGENT_PROFILE_HASH_ABSENT
	on_apply :: proc(selected_ids: []string, ud: rawptr) {
		ctx := (^Atlas_Subprof_Picker_Ctx)(ud)
		atlas_subprof_apply_skills_picker(ctx.role, ctx.scope, ctx.project_cwd, ctx.expected_hash, selected_ids)
	}
	picker_open_with({
		mode        = .Multi,
		kind        = .Subprof_Skills,
		cb          = {user_data = atlas_subprof_picker_ctx_new(p.role, p.scope_kind, p.project_path, expected_hash), on_apply = on_apply, on_close = atlas_subprof_picker_ctx_free},
		anchor      = anchor,
		searchable  = true,
		placeholder = "Search Deckhand skills…",
		empty_text  = len(opts) == 0 ? "No Deckhand skills found." : "No matching skills.",
		apply_label = "Apply",
		min_w       = 300,
		max_w       = 440,
	}, opts[:])
}

atlas_subprof_apply_skills_picker :: proc(role, scope, project_cwd, expected_hash: string, skills: []string) {
	target_idx := -1
	for p, i in atlas_page.subagent_profiles.profiles {
		if p.role == role && p.scope_kind == scope && p.project_path == project_cwd {
			target_idx = i
			break
		}
	}
	if target_idx < 0 do return
	p := atlas_page.subagent_profiles.profiles[target_idx]
	pk := atlas_subprof_key(p, context.temp_allocator)
	if atlas_subprof_mutating(pk) {
		toast_show("Profile update already in progress", err = true)
		return
	}
	_ = atlas_op_start(.Subprof_Patch, core.Subagent_Profile_Set{
		role          = role,
		scope         = scope,
		project_cwd   = project_cwd,
		skills        = skills,
		expected_hash = expected_hash,
	}, key = pk)
}

// ---- Subagent Profiles layout ----

atlas_subprof_has_str :: proc(list: []string, val: string) -> bool {
	for s in list do if s == val do return true
	return false
}
