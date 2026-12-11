package main

// Subagent profiles' shared ops (Settings › Subagents draws them, ui_settings_subagents*.odin):
// the list's resource and scope match, Open in editor (a built-in profile's file made first), and
// the replies of create, clone, reset, adopt and adopt all.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core"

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

atlas_subprof_apply :: proc(r: core.Result) {
	wire: core.Atlas_Wire_Subagent_Profiles
	if ok, _ := atlas_res_decode(.Subagents, r, &wire, "subagent profiles"); !ok do return
	core.pi_models_refresh() // the rows' lint checks a model against pi's list (at most every 5 minutes)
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

atlas_subprof_create_fail :: proc(_: Atlas_Op_Kind, r: core.Result, slug, _, _: string, _: u64, _: bool) -> bool {
	msg := !r.ok ? (r.error != "" ? r.error : fmt.tprintf("Could not create %s", slug)) : "Could not create subagent profile — background core reply did not finish"
	toast_show(msg, err = true)
	return true
}

atlas_subprof_create_done :: proc(_: Atlas_Op_Kind, r: core.Result, slug, _, _: string, _: u64, _: bool) -> bool {
	if !atlas_subprof_made_open(r) do toast_show(fmt.tprintf("Created subagent %s.md", slug))
	return true
}

// A profile just made (+ New subagent, Clone; the reply's data: its slug, scope and path): picked
// once the list has it (sp_sub_ensure_selection) and its file opened, as + New skill's SKILL.md
// is (settings_open_file: behind the page, its toast saying so). False: no path to open.
@(private = "file")
atlas_subprof_made_open :: proc(r: core.Result) -> bool {
	made: struct {
		slug:         string `json:"slug"`,
		scope_kind:   string `json:"scope_kind"`,
		project_path: string `json:"project_path"`,
		path:         string `json:"path"`,
	}
	if ok, _ := core.atlas_wire_decode(r.data, &made, context.temp_allocator); !ok || made.path == "" do return false
	key := atlas_subprof_key({role = made.slug, scope_kind = made.scope_kind, project_path = made.project_path}, context.temp_allocator)
	sp_sections_set_str(&sp_sub.pending_key, key)
	atlas_open_file_path(made.path)
	return true
}

atlas_subprof_clone_fail :: proc(_: Atlas_Op_Kind, r: core.Result, target, _, _: string, _: u64, _: bool) -> bool {
	if !r.ok {
		toast_show(r.error != "" ? r.error : fmt.tprintf("Could not clone to %s", target), err = true)
		return true
	}
	return false
}

atlas_subprof_clone_done :: proc(_: Atlas_Op_Kind, r: core.Result, target, _, _: string, _: u64, _: bool) -> bool {
	if !atlas_subprof_made_open(r) do toast_show(fmt.tprintf("Cloned subagent to %s.md", target))
	return true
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

// ---- Subagent Profiles layout ----

atlas_subprof_has_str :: proc(list: []string, val: string) -> bool {
	for s in list do if s == val do return true
	return false
}
